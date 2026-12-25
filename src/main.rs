mod audio;
mod beauty;
mod face_haar;
mod face_track;
mod backend;
mod stock;
mod meishe;
mod mojito;
mod braun_client;
mod braun_proto;
mod enc_sys;
mod mp4;
mod nv12;
mod recorder;
mod shm_ring;

use std::ffi::{c_char, c_int, c_void, CString};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::backend::{default_photo_path, Backend};
use crate::braun_client::BraunSession;
use crate::braun_proto::{Reply, Request};
use crate::enc_sys::{Codec, HardwareEncoder, PacketCallback};
use crate::nv12::bgra_to_nv12;
use crate::recorder::Recorder;
use crate::shm_ring::FrameRing;

const RUNTIME_SONAME: &str = "libdux-qt-runtime.so.0";
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let code = match args.get(1).map(String::as_str) {
        None | Some("run") => cmd_run(&args),
        Some("qs") => run_runtime_args(&args[1..]),
        Some("backend") => cmd_backend(&args[2..]),
        Some("ipc") => cmd_ipc(&args[2..]),
        Some("list") => cmd_list(),
        Some("stock-prepare") => cmd_stock_prepare(&args[2..]),
        Some("photo") => cmd_photo(&args[2..]),
        Some("record") => cmd_record(&args[2..]),
        Some("enc-test") => cmd_enc_test(&args[2..]),
        Some("--version") | Some("-V") => {
            println!("duxcamera {APP_VERSION}");
            0
        }
        Some("--help") | Some("-h") | Some("help") => {
            usage();
            0
        }
        Some(other) => {
            eprintln!("duxcamera: unknown command {other}");
            usage();
            2
        }
    };
    std::process::exit(code);
}

fn usage() {
    eprintln!(
        "usage: duxcamera [run [-c QML_DIR]]\n\
         \x20      duxcamera backend [--socket PATH]\n\
         \x20      duxcamera ipc [--socket PATH] METHOD [key=value ...]\n\
         \x20      duxcamera list\n\
         \x20      duxcamera stock-prepare SRC_DIR [DEST_DIR]\n\
         \x20      duxcamera photo CAMERA OUTPUT.jpg\n\
         \x20      duxcamera record CAMERA OUTPUT.mp4 [--seconds N] [--codec h264|hevc]\n\
         \x20      duxcamera enc-test OUTPUT.h264 [--frames N]\n\
         \n\
         Hardware video encode uses the Iris V4L2 encoder (/dev/video16).\n\
         Camera frames and photos come from the installed Braun service."
    );
}

fn cmd_stock_prepare(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("usage: duxcamera stock-prepare SRC_DIR [DEST_DIR]");
        return 2;
    }
    match stock::prepare(&args[0], args.get(1).map(String::as_str)) {
        Ok(result) => {
            println!("{}", serde_json::to_string_pretty(&result).unwrap_or_default());
            0
        }
        Err(error) => {
            eprintln!("duxcamera stock-prepare: {error}");
            1
        }
    }
}

fn cmd_run(args: &[String]) -> i32 {
    let qml_dir = match resolve_qml_dir(args) {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("duxcamera: {error}");
            return 1;
        }
    };
    let ring = match FrameRing::create() {
        Ok(ring) => Arc::new(ring),
        Err(error) => {
            eprintln!("duxcamera: create frame ring: {error}");
            return 1;
        }
    };
    let ring_path = ring.path().to_string();
    let backend = Backend::new(ring.clone());
    let socket_path = runtime_socket_path();
    let _ = std::fs::remove_file(&socket_path);
    let listener = match UnixListener::bind(&socket_path) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("duxcamera: bind {}: {error}", socket_path.display());
            return 1;
        }
    };
    backend.serve(listener);
    std::env::set_var("DUXCAMERA_SOCKET", &socket_path);
    std::env::set_var("QS_APP_ID", "dev.kidult.camera");
    if std::env::var_os("QT_QPA_PLATFORMTHEME").is_none() {
        std::env::set_var("QT_QPA_PLATFORMTHEME", "gtk3");
    }
    if std::env::var_os("QT_QPA_PLATFORMTHEME_QT6").is_none() {
        std::env::set_var("QT_QPA_PLATFORMTHEME_QT6", "gtk3");
    }
    if std::env::var_os("QT_QPA_PLATFORM").is_none() {
        std::env::set_var("QT_QPA_PLATFORM", "wayland;xcb");
    }
    if std::env::var_os("QTRUNTIME_PID").is_none() {
        std::env::set_var("QTRUNTIME_PID", std::process::id().to_string());
    }
    let qml = qml_dir.to_string_lossy().into_owned();
    let plugin_dir = qml_dir.join("Plugins");
    let plugin_dir_str = plugin_dir.to_string_lossy().into_owned();
    let import_path = match std::env::var("QML2_IMPORT_PATH") {
        Ok(existing) if !existing.is_empty() => format!("{plugin_dir_str}:{existing}"),
        _ => plugin_dir_str.clone(),
    };
    std::env::set_var("QML2_IMPORT_PATH", &import_path);
    std::env::set_var("QML_IMPORT_PATH", &import_path);
    let runtime_args = vec![
        "duxcamera".to_string(),
        "-p".to_string(),
        qml,
    ];
    let code = run_runtime_args(&runtime_args);
    drop(backend);
    // The IPC accept thread holds another Arc<Backend>/FrameRing reference;
    // process exit skips its Drop, so unlink the SHM ring explicitly here.
    let _ = std::fs::remove_file(&ring_path);
    let _ = std::fs::remove_file(&socket_path);
    code
}

fn run_runtime_args(args: &[String]) -> i32 {
    let c_strings: Vec<CString> = args
        .iter()
        .map(|arg| CString::new(arg.as_str()).unwrap_or_else(|_| CString::new("").unwrap()))
        .collect();
    let mut ptrs: Vec<*mut c_char> = c_strings
        .iter()
        .map(|arg| arg.as_ptr() as *mut c_char)
        .collect();
    ptrs.push(std::ptr::null_mut());
    let library = match unsafe { libloading::Library::new(RUNTIME_SONAME) } {
        Ok(lib) => lib,
        Err(error) => {
            eprintln!("duxcamera: load {RUNTIME_SONAME}: {error}");
            return 127;
        }
    };
    let main_fn: libloading::Symbol<unsafe extern "C" fn(c_int, *mut *mut c_char) -> c_int> =
        match unsafe { library.get(b"dqr_main\0") } {
            Ok(symbol) => symbol,
            Err(error) => {
                eprintln!("duxcamera: resolve dqr_main: {error}");
                return 127;
            }
        };
    let code = unsafe {
        main_fn(
            (ptrs.len() - 1) as c_int,
            ptrs.as_mut_ptr(),
        )
    };
    let _ = &library;
    code
}

fn resolve_qml_dir(args: &[String]) -> Result<PathBuf, String> {
    let mut custom: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-c" | "--config" | "-p" => {
                if i + 1 < args.len() {
                    custom = Some(args[i + 1].clone());
                    i += 2;
                    continue;
                }
            }
            value if custom.is_none() && i > 1 => {
                if !value.starts_with('-') && value != "run" {
                    custom = Some(value.to_string());
                }
            }
            _ => {}
        }
        i += 1;
    }
    if let Some(dir) = custom.or_else(|| std::env::var("DUXCAMERA_SHELL_DIR").ok()) {
        let path = PathBuf::from(dir);
        if path.join("shell.qml").is_file() {
            return std::fs::canonicalize(path).map_err(|e| e.to_string());
        }
        return Err(format!("{} has no shell.qml", path.display()));
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("../share/dux-camera/quickshell"));
            candidates.push(parent.join("share/dux-camera/quickshell"));
        }
    }
    candidates.push(PathBuf::from("/usr/share/dux-camera/quickshell"));
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("quickshell"));
    }
    for candidate in candidates {
        if candidate.join("shell.qml").is_file() {
            return std::fs::canonicalize(&candidate).map_err(|e| e.to_string());
        }
    }
    Err("cannot locate quickshell/ UI; pass -c DIR or set DUXCAMERA_SHELL_DIR".into())
}

fn runtime_socket_path() -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
    PathBuf::from(runtime).join(format!("duxcamera-{}.sock", std::process::id()))
}

fn cmd_backend(args: &[String]) -> i32 {
    let socket = socket_arg(args).unwrap_or_else(|| {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
        PathBuf::from(runtime).join("duxcamera-backend.sock")
    });
    let ring = match FrameRing::create() {
        Ok(ring) => Arc::new(ring),
        Err(error) => {
            eprintln!("duxcamera: frame ring: {error}");
            return 1;
        }
    };
    let backend = Backend::new(ring);
    let _ = std::fs::remove_file(&socket);
    let listener = match UnixListener::bind(&socket) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("duxcamera: bind {}: {error}", socket.display());
            return 1;
        }
    };
    backend.serve(listener);
    println!(
        "{}",
        json!({"ready": true, "socket": socket, "ring": backend.ring_path()})
    );
    loop {
        thread::sleep(Duration::from_secs(3600));
    }
}

fn cmd_ipc(args: &[String]) -> i32 {
    let mut socket: Option<PathBuf> = None;
    let mut rest: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--socket" && i + 1 < args.len() {
            socket = Some(PathBuf::from(&args[i + 1]));
            i += 2;
        } else {
            rest.push(args[i].clone());
            i += 1;
        }
    }
    if rest.is_empty() {
        eprintln!("usage: duxcamera ipc [--socket PATH] METHOD [key=value ...]");
        return 2;
    }
    let socket = socket.unwrap_or_else(|| {
        std::env::var_os("DUXCAMERA_SOCKET")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let runtime = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
                PathBuf::from(runtime).join("duxcamera-backend.sock")
            })
    });
    let method = rest[0].clone();
    let mut params = serde_json::Map::new();
    for arg in &rest[1..] {
        let Some((key, raw)) = arg.split_once('=') else {
            eprintln!("duxcamera: expected key=value, got {arg}");
            return 2;
        };
        let value = serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_string()));
        params.insert(key.to_string(), value);
    }
    let request = json!({
        "id": 1,
        "method": method,
        "params": if params.is_empty() { Value::Null } else { Value::Object(params) },
    });
    let mut stream = match UnixStream::connect(&socket) {
        Ok(stream) => stream,
        Err(error) => {
            eprintln!("duxcamera: connect {}: {error}", socket.display());
            return 1;
        }
    };
    let mut line = match serde_json::to_string(&request) {
        Ok(line) => line,
        Err(error) => {
            eprintln!("duxcamera: encode request: {error}");
            return 1;
        }
    };
    line.push('\n');
    if let Err(error) = stream.write_all(line.as_bytes()) {
        eprintln!("duxcamera: write request: {error}");
        return 1;
    }
    let mut response = String::new();
    let mut reader = BufReader::new(stream);
    if let Err(error) = reader.read_line(&mut response) {
        eprintln!("duxcamera: read response: {error}");
        return 1;
    }
    let value: Value = match serde_json::from_str(&response) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("duxcamera: invalid response: {error}");
            return 1;
        }
    };
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        eprintln!("{error}");
        return 1;
    }
    println!(
        "{}",
        serde_json::to_string_pretty(value.get("result").unwrap_or(&value)).unwrap()
    );
    0
}

fn cmd_list() -> i32 {
    match braun_client::cameras() {
        Ok(cameras) => {
            println!("{}", serde_json::to_string_pretty(&cameras).unwrap());
            0
        }
        Err(error) => {
            eprintln!("duxcamera: {error}");
            1
        }
    }
}

fn socket_arg(args: &[String]) -> Option<PathBuf> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--socket" && i + 1 < args.len() {
            return Some(PathBuf::from(&args[i + 1]));
        }
        i += 1;
    }
    None
}

fn cmd_photo(args: &[String]) -> i32 {
    if args.len() < 2 {
        eprintln!("usage: duxcamera photo CAMERA OUTPUT.jpg");
        return 2;
    }
    let camera = &args[0];
    let output = PathBuf::from(&args[1]);
    match take_photo(camera, &output) {
        Ok(value) => {
            println!("{}", serde_json::to_string_pretty(&value).unwrap());
            0
        }
        Err(error) => {
            eprintln!("duxcamera: {error}");
            1
        }
    }
}

fn take_photo(camera: &str, output: &Path) -> Result<Value, String> {
    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create parent: {e}"))?;
        }
    }
    let file = File::create(output).map_err(|e| format!("create {}: {e}", output.display()))?;
    let mut session = braun_client::open_camera(camera)?;
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut opened = false;
    let mut frames = 0u64;
    let mut sent = false;
    let mut captured = false;
    let shot = 1u32;
    loop {
        if Instant::now() > deadline {
            return Err("timed out waiting for photo".into());
        }
        let _ = session.poll(30);
        while let Some(reply) = session.next(false).map_err(|e| e.to_string())? {
            match reply {
                Reply::Opened { .. } => opened = true,
                Reply::Frame { slot, width, height, .. } => {
                    let _ = (width, height);
                    let _ = session.send(&Request::Release(slot), &[]);
                    frames += 1;
                    if opened && !sent && frames >= 45 {
                        session
                            .send(&Request::Shoot(shot, None), &[file.as_raw_fd()])
                            .map_err(|e| format!("Shoot: {e}"))?;
                        sent = true;
                    }
                }
                Reply::Captured(_) => captured = true,
                Reply::Saved(id) if id == shot => {
                    session.send(&Request::Close, &[]).ok();
                    return Ok(json!({
                        "camera": camera,
                        "path": output.to_string_lossy(),
                        "bytes": std::fs::metadata(output).map(|m| m.len()).unwrap_or(0),
                        "frames_before_shot": frames,
                        "captured": captured,
                    }));
                }
                Reply::Failed(id, error) if id == shot => {
                    return Err(format!("photo failed: {error}"));
                }
                Reply::Failed(0, error) => return Err(format!("camera failed: {error}")),
                _ => {}
            }
        }
        if opened && !sent && frames >= 45 {
            session
                .send(&Request::Shoot(shot, None), &[file.as_raw_fd()])
                .map_err(|e| format!("Shoot: {e}"))?;
            sent = true;
        }
    }
}

fn cmd_record(args: &[String]) -> i32 {
    if args.len() < 2 {
        eprintln!("usage: duxcamera record CAMERA OUTPUT.mp4 [--seconds N] [--codec h264|hevc] [--no-audio]");
        return 2;
    }
    let camera = &args[0];
    let output = PathBuf::from(&args[1]);
    let seconds = flag_f32(args, "--seconds").unwrap_or(3.0).max(0.5);
    let codec = flag_str(args, "--codec")
        .and_then(|v| Codec::parse(&v))
        .unwrap_or(Codec::H264);
    let fps = flag_usize(args, "--fps").unwrap_or(30);
    let bitrate = flag_usize(args, "--bitrate").unwrap_or(8_000_000);
    let warmup = flag_usize(args, "--warmup").unwrap_or(15);
    let audio = !args.iter().any(|arg| arg == "--no-audio");
    match record_camera(camera, &output, codec, fps, bitrate, seconds, warmup, audio) {
        Ok(value) => {
            println!("{}", serde_json::to_string_pretty(&value).unwrap());
            0
        }
        Err(error) => {
            eprintln!("duxcamera: {error}");
            1
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn record_camera(
    camera: &str,
    output: &Path,
    codec: Codec,
    fps: usize,
    bitrate: usize,
    seconds: f32,
    warmup: usize,
    audio: bool,
) -> Result<Value, String> {
    let mut session = braun_client::open_camera(camera)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut opened = false;
    let mut frames_seen = 0usize;
    let mut recorder: Option<Recorder> = None;
    let mut recording_start: Option<Instant> = None;
    let mut dims = (0u32, 0u32);
    let mut recorder_dropped = 0u64;
    loop {
        if Instant::now() > deadline && recorder.is_none() {
            return Err("timed out waiting for camera preview".into());
        }
        let _ = session.poll(20);
        while let Some(reply) = session.next(false).map_err(|e| e.to_string())? {
            match reply {
                Reply::Opened { width, height, .. } => {
                    opened = true;
                    dims = (width, height);
                }
                Reply::Frame { slot, width, height, .. } => {
                    if !opened {
                        let _ = session.send(&Request::Release(slot), &[]);
                        continue;
                    }
                    let Some(frame) = session.frame(slot, width, height) else {
                        let _ = session.send(&Request::Release(slot), &[]);
                        continue;
                    };
                    let copy = if frames_seen >= warmup {
                        Some(frame.to_vec())
                    } else {
                        None
                    };
                    let _ = session.send(&Request::Release(slot), &[]);
                    frames_seen += 1;
                    if frames_seen == warmup + 1 && copy.is_some() {
                        let rec = Recorder::start(
                            output.to_path_buf(),
                            codec,
                            fps,
                            bitrate,
                            fps,
                            audio,
                            None,
                        );
                        recorder = Some(rec);
                        recording_start = Some(Instant::now());
                    }
                    if let (Some(rec), Some(data)) = (recorder.as_ref(), copy) {
                        rec.try_push_owned(width as usize, height as usize, data);
                    }
                }
                Reply::Failed(0, error) => return Err(format!("camera failed: {error}")),
                _ => {}
            }
        }
        if let (Some(rec), Some(start)) = (recorder.as_ref(), recording_start) {
            if start.elapsed().as_secs_f32() >= seconds {
                recorder_dropped = rec.dropped_frames();
                break;
            }
        }
        if Instant::now() > deadline + Duration::from_secs(60) {
            return Err("timed out during recording".into());
        }
    }
    let Some(rec) = recorder.take() else {
        return Err("recording did not start".into());
    };
    let dropped = recorder_dropped.max(rec.dropped_frames());
    let summary = rec.stop()?;
    let _ = session.send(&Request::Close, &[]);
    Ok(json!({
        "camera": camera,
        "path": summary.path,
        "bytes": summary.bytes,
        "samples": summary.samples,
        "keyframes": summary.keyframes,
        "width": summary.width,
        "height": summary.height,
        "fps": summary.fps,
        "codec": summary.codec,
        "duration_ms": summary.duration_ms,
        "audio": summary.audio.as_ref().map(|a| json!({
            "codec": a.codec,
            "sample_rate": a.sample_rate,
            "channels": a.channels,
            "frames": a.frames,
            "duration_ms": a.duration_ms,
            "start_offset_ms": a.start_offset_ms,
        })),
        "audio_error": summary.audio_error,
        "beauty": summary.beauty_baked,
        "dropped": dropped,
        "sensor": {"width": dims.0, "height": dims.1},
        "hardware_encoder": crate::recorder::encoder_device(),
    }))
}

fn cmd_enc_test(args: &[String]) -> i32 {
    let Some(output) = args.first() else {
        eprintln!("usage: duxcamera enc-test OUTPUT.h264 [--frames N]");
        return 2;
    };
    let frames = flag_usize(args, "--frames").unwrap_or(30);
    let codec = flag_str(args, "--codec")
        .and_then(|v| Codec::parse(&v))
        .unwrap_or(Codec::H264);
    let width = 640usize;
    let height = 480usize;
    let device = crate::recorder::encoder_device();
    let mut encoder =
        match HardwareEncoder::open(&device, width, height, codec, 30, 4_000_000, 30) {
            Ok(encoder) => encoder,
            Err(error) => {
                eprintln!("duxcamera: {error}");
                return 1;
            }
        };
    let mut file = match File::create(output) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("duxcamera: create {output}: {error}");
            return 1;
        }
    };
    let mut sink = RawSink {
        file: &mut file,
        bytes: 0,
        packets: 0,
        error: None,
    };
    for frame in 0..frames {
        let nv12 = test_pattern_nv12(width, height, frame);
        if let Err(error) = encoder.push(
            &nv12,
            &mut sink as *mut RawSink<'_> as *mut c_void,
            raw_packet_callback,
        ) {
            eprintln!("duxcamera: {error}");
            return 1;
        }
        if let Some(error) = &sink.error {
            eprintln!("duxcamera: {error}");
            return 1;
        }
    }
    if let Err(error) = encoder.finish(
        &mut sink as *mut RawSink<'_> as *mut c_void,
        raw_packet_callback,
    ) {
        eprintln!("duxcamera: {error}");
        return 1;
    }
    if let Some(error) = &sink.error {
        eprintln!("duxcamera: {error}");
        return 1;
    }
    let bytes = sink.bytes;
    let packets = sink.packets;
    drop(sink);
    let _ = file.flush();
    drop(encoder);
    println!(
        "{}",
        json!({
            "path": output,
            "codec": codec.as_str(),
            "device": device,
            "width": width,
            "height": height,
            "frames": frames,
            "packets": packets,
            "bytes": bytes,
        })
    );
    0
}

struct RawSink<'a> {
    file: &'a mut File,
    bytes: u64,
    packets: u64,
    error: Option<String>,
}

unsafe extern "C" fn raw_packet_callback(ctx: *mut c_void, data: *const u8, len: usize) {
    let sink = unsafe { &mut *(ctx as *mut RawSink<'_>) };
    if sink.error.is_some() || data.is_null() || len == 0 {
        return;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, len) };
    if let Err(error) = sink.file.write_all(bytes) {
        sink.error = Some(format!("write bitstream: {error}"));
        return;
    }
    sink.bytes += len as u64;
    sink.packets += 1;
}

fn test_pattern_nv12(width: usize, height: usize, frame: usize) -> Vec<u8> {
    let y_len = width * height;
    let mut out = vec![16u8; y_len + width * height / 2];
    for y in 0..height {
        for x in 0..width {
            let base = (x * 255 / width + y * 120 / height + frame * 4) % 220;
            out[y * width + x] = (16 + base as u8) as u8;
        }
    }
    let bar_x = (frame * 13) % width.saturating_sub(64).max(1);
    for y in 48..192 {
        for x in bar_x..(bar_x + 64).min(width) {
            out[y * width + x] = 220;
        }
    }
    for uv in out[y_len..].iter_mut() {
        *uv = 128;
    }
    out
}

fn flag_usize(args: &[String], name: &str) -> Option<usize> {
    flag_str(args, name).and_then(|value| value.parse().ok())
}

fn flag_f32(args: &[String], name: &str) -> Option<f32> {
    flag_str(args, name).and_then(|value| value.parse().ok())
}

fn flag_str(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|index| args.get(index + 1).cloned())
}
