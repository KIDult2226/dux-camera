//! Persistent helper that calls the stock ArcSoft HDR scene detector.
//!
//! Protocol: first line JSON `{"ready":true,"engine":"arcsoft-hdrd"}`.
//! Then repeated binary requests: `u32 width, u32 height, u32 len` (LE)
//! followed by `len` bytes of BGRA. Replies are one JSON line per frame.

use std::ffi::{c_int, c_void, CString};
use std::io::{self, Read, Write};

extern "C" {
    fn dlopen(filename: *const std::os::raw::c_char, flag: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const std::os::raw::c_char) -> *mut c_void;
    fn dlerror() -> *const std::os::raw::c_char;
}

const RTLD_NOW: c_int = 2;
const RTLD_GLOBAL: c_int = 0x100;

type ArcInit = unsafe extern "C" fn(*mut *mut c_void, c_int) -> c_int;
type ArcProcess = unsafe extern "C" fn(
    *mut c_void,
    *mut HdrdParam,
    c_int,
    *mut [u32; 2],
    *mut c_int,
) -> c_int;
type ArcUninit = unsafe extern "C" fn(*mut *mut c_void) -> c_int;

#[repr(C)]
struct HdrdParam {
    format: u32,
    width: u32,
    height: u32,
    reserved0: u32,
    plane1: *const u8,
    plane2: *const u8,
    reserved1: u64,
    reserved2: u64,
    stride: u32,
    stride2: u32,
    rest: [u32; 16],
}

fn read_exact_or_eof<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<bool> {
    let mut done = 0;
    while done < buf.len() {
        match r.read(&mut buf[done..]) {
            Ok(0) if done == 0 => return Ok(false),
            Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "short read")),
            Ok(n) => done += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

fn bgra_to_nv12_planes(bgra: &[u8], width: usize, height: usize) -> (Vec<u8>, Vec<u8>) {
    let mut y = vec![16u8; width * height];
    let uv_w = width / 2;
    let uv_h = height / 2;
    let mut uv = vec![128u8; uv_w * uv_h * 2];
    for row in 0..height {
        for col in 0..width {
            let i = (row * width + col) * 4;
            let b = bgra[i] as i32;
            let g = bgra[i + 1] as i32;
            let r = bgra[i + 2] as i32;
            let luma = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
            y[row * width + col] = luma.clamp(0, 255) as u8;
            if row % 2 == 0 && col % 2 == 0 {
                let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
                let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
                let uvi = ((row / 2) * uv_w + (col / 2)) * 2;
                uv[uvi] = u.clamp(0, 255) as u8;
                uv[uvi + 1] = v.clamp(0, 255) as u8;
            }
        }
    }
    (y, uv)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut lib = std::env::var("DUXCAMERA_STOCK_HDR_LIB").unwrap_or_default();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--lib" && i + 1 < args.len() {
            lib = args[i + 1].clone();
            i += 2;
        } else if args[i] == "--version" {
            println!("duxcamera-stock 0.1.0");
            return;
        } else {
            i += 1;
        }
    }
    if lib.is_empty() {
        eprintln!("usage: duxcamera-stock --lib LIBARCSOFT_HDR_DETECTION.so");
        std::process::exit(2);
    }
    let c_lib = match CString::new(lib.clone()) {
        Ok(v) => v,
        Err(_) => {
            eprintln!("invalid library path");
            std::process::exit(2);
        }
    };
    let so = unsafe { dlopen(c_lib.as_ptr(), RTLD_NOW | RTLD_GLOBAL) };
    if so.is_null() {
        let msg = unsafe {
            let p = dlerror();
            if p.is_null() {
                "dlopen failed".to_string()
            } else {
                std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        };
        println!("{{\"ready\":false,\"error\":{}}}", json_escape(&msg));
        return;
    }
    let init = unsafe { dlsym(so, b"ARC_HDRD_Init\0".as_ptr().cast()) };
    let process = unsafe { dlsym(so, b"ARC_HDRD_Process\0".as_ptr().cast()) };
    let uninit = unsafe { dlsym(so, b"ARC_HDRD_Uninit\0".as_ptr().cast()) };
    if init.is_null() || process.is_null() || uninit.is_null() {
        println!("{{\"ready\":false,\"error\":\"missing ARC_HDRD_* symbols\"}}");
        return;
    }
    let init: ArcInit = unsafe { std::mem::transmute(init) };
    let process: ArcProcess = unsafe { std::mem::transmute(process) };
    let uninit: ArcUninit = unsafe { std::mem::transmute(uninit) };
    let mut handle: *mut c_void = std::ptr::null_mut();
    let rc = unsafe { init(&mut handle, 0) };
    if rc != 0 || handle.is_null() {
        println!("{{\"ready\":false,\"error\":\"ARC_HDRD_Init returned {rc}\"}}");
        return;
    }
    println!("{{\"ready\":true,\"engine\":\"arcsoft-hdrd\",\"init\":{rc}}}");
    let _ = io::stdout().flush();

    let stdin = io::stdin();
    let mut input = stdin.lock();
    let stdout = io::stdout();
    let mut output = stdout.lock();
    loop {
        let mut hdr = [0u8; 12];
        match read_exact_or_eof(&mut input, &mut hdr) {
            Ok(false) => break,
            Ok(true) => {}
            Err(_) => break,
        }
        let width = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
        let height = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let len = u32::from_le_bytes(hdr[8..12].try_into().unwrap()) as usize;
        if width < 2 || height < 2 || width > 8192 || height > 8192 || len > 256 * 1024 * 1024 {
            let _ = writeln!(output, "{{\"error\":\"invalid frame header\"}}");
            let _ = output.flush();
            break;
        }
        let mut bgra = vec![0u8; len];
        if read_exact_or_eof(&mut input, &mut bgra).unwrap_or(false) == false {
            break;
        }
        let need = width as usize * height as usize * 4;
        if len < need {
            let _ = writeln!(output, "{{\"error\":\"short BGRA buffer\"}}");
            let _ = output.flush();
            continue;
        }
        let w = (width & !1) as usize;
        let h = (height & !1) as usize;
        let (y, uv) = bgra_to_nv12_planes(&bgra[..need], w, h);
        let y_mean = if y.is_empty() {
            0.0
        } else {
            y.iter().map(|&v| v as f64).sum::<f64>() / y.len() as f64
        };
        let mut param = HdrdParam {
            format: 0x802,
            width: w as u32,
            height: h as u32,
            reserved0: 0,
            plane1: y.as_ptr(),
            plane2: uv.as_ptr(),
            reserved1: 0,
            reserved2: 0,
            stride: w as u32,
            stride2: w as u32,
            rest: [0; 16],
        };
        let mut out = [0u32; 2];
        let mut class: c_int = -1;
        let ret = unsafe { process(handle, &mut param, 0, &mut out, &mut class) };
        let score = f32::from_bits(out[0]);
        let score2 = f32::from_bits(out[1]);
        let _ = writeln!(
            output,
            "{{\"ret\":{},\"score\":{:.6},\"score2\":{:.6},\"class\":{},\"y_mean\":{:.2},\"width\":{},\"height\":{}}}",
            ret,
            score,
            score2,
            class,
            y_mean,
            w,
            h
        );
        let _ = output.flush();
    }
    let _ = unsafe { uninit(&mut handle) };
    // Skipped stock constructors leave C++ destructors/atexit state invalid;
    // bypass libc exit handlers in the isolated helper process.
    unsafe { libc::_exit(0) };
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
