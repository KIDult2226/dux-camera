//! System-wide camera broker for Y900.
//!
//! Hardware `braun` is the only client of the camera hardware; this broker
//! owns one hardware session and multiplexes it to every camera client:
//! Droidloom's Camera2 HAL and Dux Camera speak the ordinary Braun session
//! protocol through the system-bus name `org.braun`, while native Linux /
//! V4L2 consumers read the broker's virtual devices. Front previews and
//! photos receive the configured system beauty profile before they reach a
//! client; a session may override it with the broker-only Configure request.

#[path = "../braun_client.rs"]
mod braun_client;
#[path = "../braun_proto.rs"]
mod braun_proto;
#[path = "../beauty.rs"]
mod beauty;
#[path = "../face_haar.rs"]
mod face_haar;
#[path = "../face_track.rs"]
mod face_track;
#[path = "../nv12.rs"]
mod nv12;
#[path = "../meishe.rs"]
mod meishe;

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CString};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use zbus::zvariant::{OwnedFd as ZOwnedFd, OwnedValue, Value};
use zbus::{fdo, interface};

use crate::braun_proto::{BeautyConfig, Reply, Request, Shared};

const OBJECT_PATH: &str = "/org/braun";
const INTERFACE: &str = "org.braun.Camera1";
const SYSTEM_PATH: &str = "/org/y900/camera";
const SYSTEM_INTERFACE: &str = "org.y900.Camera1";

#[derive(Clone, Copy, Debug, PartialEq)]
struct SystemBeauty {
    enabled: bool,
    smooth: f32,
    whiten: f32,
    rosy: f32,
    warmth: f32,
    saturation: f32,
    mode: u8,
    eye_size: f32,
    face_width: f32,
    hairline: f32,
    forehead: f32,
    jaw: f32,
    matte: f32,
}

impl Default for SystemBeauty {
    fn default() -> Self {
        Self {
            enabled: true,
            smooth: 0.45,
            whiten: 0.30,
            rosy: 0.25,
            warmth: 0.0,
            saturation: 1.0,
            mode: 0,
            eye_size: 0.0,
            face_width: 0.0,
            hairline: 0.0,
            forehead: 0.0,
            jaw: 0.0,
            matte: 0.0,
        }
    }
}

impl SystemBeauty {
    fn from_config(cfg: BeautyConfig) -> Self {
        Self {
            enabled: cfg.enabled,
            smooth: cfg.smooth.clamp(0.0, 1.0),
            whiten: cfg.whiten.clamp(0.0, 1.0),
            rosy: cfg.rosy.clamp(0.0, 1.0),
            warmth: cfg.warmth.clamp(-1.0, 1.0),
            saturation: cfg.saturation.clamp(0.0, 2.0),
            mode: cfg.mode,
            eye_size: cfg.eye_size.clamp(0.0, 1.0),
            face_width: cfg.face_width.clamp(0.0, 1.0),
            hairline: cfg.hairline.clamp(0.0, 1.0),
            forehead: cfg.forehead.clamp(0.0, 1.0),
            jaw: cfg.jaw.clamp(0.0, 1.0),
            matte: cfg.matte.clamp(0.0, 1.0),
        }
    }

    fn to_config(self) -> BeautyConfig {
        BeautyConfig {
            enabled: self.enabled,
            smooth: self.smooth,
            whiten: self.whiten,
            rosy: self.rosy,
            warmth: self.warmth,
            saturation: self.saturation,
            mode: self.mode,
            eye_size: self.eye_size,
            face_width: self.face_width,
            hairline: self.hairline,
            forehead: self.forehead,
            jaw: self.jaw,
            matte: self.matte,
        }
    }

    fn active(self) -> bool {
        self.enabled
            && (self.smooth > 0.001
                || self.whiten > 0.001
                || self.rosy > 0.001
                || self.mode != 0
                || self.eye_size > 0.001
                || self.face_width > 0.001
                || self.hairline > 0.001
                || self.forehead > 0.001
                || self.jaw > 0.001
                || self.matte > 0.001)
    }

    fn key(self) -> ((bool, u32, u32, u32, u32, u32, u8), (u32, u32, u32, u32, u32, u32)) {
        (
            (
                self.enabled,
                self.smooth.to_bits(),
                self.whiten.to_bits(),
                self.rosy.to_bits(),
                self.warmth.to_bits(),
                self.saturation.to_bits(),
                self.mode,
            ),
            (
                self.eye_size.to_bits(),
                self.face_width.to_bits(),
                self.hairline.to_bits(),
                self.forehead.to_bits(),
                self.jaw.to_bits(),
                self.matte.to_bits(),
            ),
        )
    }

    fn warp(self) -> meishe::MeisheWarp {
        meishe::MeisheWarp {
            eye_size: self.eye_size,
            face_width: self.face_width,
            hairline: self.hairline,
            forehead: self.forehead,
            jaw: self.jaw,
            matte: self.matte,
        }
    }

    fn clean_room_active(self) -> bool {
        self.enabled
            && (self.smooth > 0.001
                || self.whiten > 0.001
                || self.rosy > 0.001
                || self.mode != 0)
    }

    fn from_json(value: &serde_json::Value) -> Option<Self> {
        if !value.is_object() {
            return None;
        }
        let number = |key: &str, default: f32| {
            value
                .get(key)
                .and_then(serde_json::Value::as_f64)
                .map(|v| v as f32)
                .unwrap_or(default)
        };
        Some(Self {
            enabled: value
                .get("enabled")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
            smooth: number("smooth", 45.0).clamp(0.0, 100.0) / 100.0,
            whiten: number("whiten", 30.0).clamp(0.0, 100.0) / 100.0,
            rosy: number("rosy", 25.0).clamp(0.0, 100.0) / 100.0,
            warmth: number("warmth", 0.0).clamp(-1.0, 1.0),
            saturation: number("saturation", 1.0).clamp(0.0, 2.0),
            mode: value
                .get("mode")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0) as u8,
            eye_size: number("eye_size", 0.0).clamp(0.0, 100.0) / 100.0,
            face_width: number("face_width", 0.0).clamp(0.0, 100.0) / 100.0,
            hairline: number("hairline", 0.0).clamp(0.0, 100.0) / 100.0,
            forehead: number("forehead", 0.0).clamp(0.0, 100.0) / 100.0,
            jaw: number("jaw", 0.0).clamp(0.0, 100.0) / 100.0,
            matte: number("matte", 0.0).clamp(0.0, 100.0) / 100.0,
        })
    }

    fn to_json(self) -> serde_json::Value {
        serde_json::json!({
            "enabled": self.enabled,
            "smooth": (self.smooth * 100.0).round(),
            "whiten": (self.whiten * 100.0).round(),
            "rosy": (self.rosy * 100.0).round(),
            "warmth": self.warmth,
            "saturation": self.saturation,
            "mode": self.mode,
            "eye_size": (self.eye_size * 100.0).round(),
            "face_width": (self.face_width * 100.0).round(),
            "hairline": (self.hairline * 100.0).round(),
            "forehead": (self.forehead * 100.0).round(),
            "jaw": (self.jaw * 100.0).round(),
            "matte": (self.matte * 100.0).round(),
        })
    }

    fn apply_bgra(self, bgra: &mut [u8], width: usize, height: usize) {
        if !self.clean_room_active() || width < 2 || height < 2 || bgra.len() < width * height * 4 {
            return;
        }
        beauty::denoise_bgra(bgra, width, height);
        let settings = beauty::BeautySettings {
            smooth: self.smooth,
            whiten: self.whiten,
            rosy: self.rosy,
            warmth: self.warmth,
            saturation: self.saturation,
            filter_mode: self.mode,
            active: true,
            eye_size: 0.0,
            face_width: 0.0,
            hairline: 0.0,
            forehead: 0.0,
            jaw: 0.0,
            matte: 0.0,
        };
        settings.apply_bgra(bgra, width, height);
    }

    fn apply_jpeg(self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        if !self.active() {
            return Ok(bytes.to_vec());
        }
        let seq = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "y900-camera-broker-{}-{}.jpg",
            std::process::id(),
            seq
        ));
        let path_string = path.to_string_lossy().into_owned();
        {
            let mut file = File::create(&path).map_err(|e| format!("create photo temp: {e}"))?;
            file.write_all(bytes)
                .map_err(|e| format!("write photo temp: {e}"))?;
        }
        let settings = beauty::BeautySettings {
            smooth: self.smooth,
            whiten: self.whiten,
            rosy: self.rosy,
            warmth: self.warmth,
            saturation: self.saturation,
            filter_mode: self.mode,
            active: true,
            eye_size: 0.0,
            face_width: 0.0,
            hairline: 0.0,
            forehead: 0.0,
            jaw: 0.0,
            matte: 0.0,
        };
        let result = settings.apply_jpeg_file(&path_string);
        let out = if result.is_ok() {
            let mut data = Vec::new();
            let read = File::open(&path).and_then(|mut f| f.read_to_end(&mut data));
            read.map(|_| data).map_err(|e| format!("read photo temp: {e}"))
        } else {
            Err(result.unwrap_err())
        };
        let _ = std::fs::remove_file(&path);
        out
    }
}

static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

struct Hardware {
    fd: OwnedFd,
    send_lock: Mutex<()>,
}

impl Hardware {
    fn connect(bus_name: &str) -> Result<Self, String> {
        let fd = braun_client::connect_fd(bus_name)?;
        Ok(Self {
            fd,
            send_lock: Mutex::new(()),
        })
    }

    /// Opt-in experimental hardware backend: spawn a provider speaking the
    /// Braun session protocol over an inherited SOCK_SEQPACKET fd (`--fd 3`).
    fn spawn(cmd: &str) -> Result<Self, String> {
        let (ours, theirs) = crate::braun_proto::pair()
            .map_err(|e| format!("FD hardware socketpair: {e}"))?;
        let exec_fd = theirs.as_raw_fd();
        let mut command = Command::new(cmd);
        command.arg("--fd").arg("3");
        unsafe {
            command.pre_exec(move || {
                if libc::dup2(exec_fd, 3) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::fcntl(3, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("spawn FD hardware provider {cmd}: {e}"))?;
        drop(theirs);
        let _ = thread::Builder::new()
            .name("broker-fd-hw-wait".into())
            .spawn(move || {
                let _ = child.wait();
            });
        Ok(Self {
            fd: ours,
            send_lock: Mutex::new(()),
        })
    }

    fn send(&self, request: &Request, fds: &[RawFd]) -> Result<(), String> {
        let _guard = self.send_lock.lock().unwrap_or_else(|p| p.into_inner());
        braun_proto::send(self.fd.as_raw_fd(), &request.encode(), fds)
            .map_err(|e| format!("hardware braun send: {e}"))
    }
}

struct Stream {
    id: String,
    width: u32,
    height: u32,
    lens: bool,
    slots: u32,
    slot_bytes: u32,
    front: bool,
    shared: Arc<Shared>,
}

struct PhotoJob {
    client: Weak<Client>,
    client_shot: u32,
    client_fd: OwnedFd,
    hw_fd: OwnedFd,
    front: bool,
}

struct BrokerState {
    cameras: Vec<braun_client::CameraInfo>,
    stream: Option<Stream>,
    pending_open: Option<String>,
    pending_error: Option<String>,
    clients: Vec<Arc<Client>>,
    photos: HashMap<u32, PhotoJob>,
    focus_client: Option<u64>,
}

struct ClientSlots {
    shared: Shared,
    slots: u32,
    slot_bytes: usize,
    busy: Vec<bool>,
}

struct ClientInner {
    camera: Option<String>,
    slots: Option<ClientSlots>,
    beauty: Option<BeautyConfig>,
}

struct Client {
    id: u64,
    fd: OwnedFd,
    write_lock: Mutex<()>,
    inner: Mutex<ClientInner>,
    /// Dux sends Request::Configure before Open and understands the Focused
    /// reply (kind 8); Droidloom's minimal Braun decoder does not, and
    /// treats an unknown reply as the end of the receive wait.
    expects_focus_reply: AtomicBool,
}

impl Client {
    fn send(&self, reply: &Reply, fds: &[RawFd]) -> bool {
        let _guard = self.write_lock.lock().unwrap_or_else(|p| p.into_inner());
        braun_proto::send(self.fd.as_raw_fd(), &reply.encode(), fds).is_ok()
    }

    /// Non-blocking frame delivery: a client whose socket is full misses
    /// this frame instead of stalling the shared hardware reader.
    fn try_send(&self, reply: &Reply) -> bool {
        let bytes = reply.encode();
        let _guard = self.write_lock.lock().unwrap_or_else(|p| p.into_inner());
        braun_proto::try_send(self.fd.as_raw_fd(), &bytes).is_ok()
    }
}

struct BeautyJob {
    stream_id: String,
    width: u32,
    height: u32,
    sequence: u64,
    raw: Vec<u8>,
    targets: Vec<(Arc<Client>, SystemBeauty)>,
}

/// Runs the expensive stock Meishe pass off the hardware reader thread.
/// Latest frame wins: an older pending job is replaced instead of building
/// latency, and its raw buffer is recycled.
struct BeautyWorker {
    pending: Mutex<Option<BeautyJob>>,
    cv: Condvar,
    free: Mutex<Vec<Vec<u8>>>,
    meishe: Arc<meishe::MeisheClient>,
}

impl BeautyWorker {
    fn spawn(meishe: Arc<meishe::MeisheClient>) -> Result<Arc<Self>, String> {
        let worker = Arc::new(Self {
            pending: Mutex::new(None),
            cv: Condvar::new(),
            free: Mutex::new(Vec::new()),
            meishe,
        });
        let thread_worker = worker.clone();
        thread::Builder::new()
            .name("broker-beauty".into())
            .spawn(move || thread_worker.run())
            .map_err(|e| format!("spawn beauty worker: {e}"))?;
        Ok(worker)
    }

    fn take_buffer(&self, length: usize) -> Vec<u8> {
        let mut buf = self
            .free
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pop()
            .unwrap_or_default();
        if buf.len() != length {
            buf.clear();
            buf.resize(length, 0);
        }
        buf
    }

    fn recycle(&self, mut buf: Vec<u8>) {
        let mut free = self.free.lock().unwrap_or_else(|p| p.into_inner());
        if free.len() < 2 && buf.capacity() > 0 {
            buf.clear();
            free.push(buf);
        }
    }

    fn submit(&self, job: BeautyJob) {
        let old = {
            let mut guard = self.pending.lock().unwrap_or_else(|p| p.into_inner());
            guard.replace(job)
        };
        self.cv.notify_one();
        if let Some(old) = old {
            // A newer frame superseded this job; its clients miss this one
            // preview frame, matching latest-only preview semantics.
            self.recycle(old.raw);
        }
    }

    fn run(self: Arc<Self>) {
        face_track::warmup();
        loop {
            let job = {
                let (lock, cv) = (&self.pending, &self.cv);
                let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
                loop {
                    if let Some(job) = guard.take() {
                        break job;
                    }
                    guard = cv.wait(guard).unwrap_or_else(|p| p.into_inner());
                }
            };
            let BeautyJob {
                stream_id,
                width,
                height,
                sequence,
                raw,
                targets,
            } = job;
            type BeautyKey = ((bool, u32, u32, u32, u32, u32, u8), (u32, u32, u32, u32, u32, u32));
            let mut variants: HashMap<BeautyKey, Arc<Vec<u8>>> = HashMap::new();
            let first_profile = targets.first().map(|(_, profile)| profile);
            let one_profile = first_profile.is_some_and(|first| {
                targets
                    .iter()
                    .all(|(_, profile)| profile.key() == first.key())
            });
            if one_profile {
                // Single profile (the common single-app case): process the
                // hardware buffer in place instead of cloning ~8 MiB.
                let profile = first_profile.expect("non-empty targets");
                let (smooth, whiten, rosy) = (profile.smooth, profile.whiten, profile.rosy);
                let warp = profile.warp();
                let mut processed = raw;
                if let Err(error) = self.meishe.process_bgra(
                    &mut processed,
                    width as usize,
                    height as usize,
                    smooth,
                    whiten,
                    rosy,
                    warp,
                ) {
                    log_meishe_fallback(&error);
                    profile.apply_bgra(&mut processed, width as usize, height as usize);
                }
                face_track::apply_warp(
                    &mut processed,
                    width as usize,
                    height as usize,
                    profile.eye_size,
                    profile.face_width,
                    profile.hairline,
                    profile.forehead,
                    profile.jaw,
                    profile.matte,
                );
                for (client, _) in targets {
                    deliver_preview(
                        &client,
                        &stream_id,
                        processed.as_slice(),
                        width,
                        height,
                        sequence,
                    );
                }
                self.recycle(processed);
                continue;
            }
            for (client, profile) in targets {
                let key = profile.key();
                let processed = if let Some(existing) = variants.get(&key) {
                    existing.clone()
                } else {
                    let mut copy = raw.clone();
                    if let Err(error) = self.meishe.process_bgra(
                        &mut copy,
                        width as usize,
                        height as usize,
                        profile.smooth,
                        profile.whiten,
                        profile.rosy,
                        profile.warp(),
                    ) {
                        log_meishe_fallback(&error);
                        profile.apply_bgra(&mut copy, width as usize, height as usize);
                    }
                    face_track::apply_warp(
                        &mut copy,
                        width as usize,
                        height as usize,
                        profile.eye_size,
                        profile.face_width,
                        profile.hairline,
                        profile.forehead,
                        profile.jaw,
                        profile.matte,
                    );
                    let bytes = Arc::new(copy);
                    variants.insert(key, bytes.clone());
                    bytes
                };
                deliver_preview(
                    &client,
                    &stream_id,
                    processed.as_slice(),
                    width,
                    height,
                    sequence,
                );
            }
            self.recycle(raw);
        }
    }
}

fn deliver_preview(
    client: &Client,
    stream_id: &str,
    data: &[u8],
    width: u32,
    height: u32,
    sequence: u64,
) {
    let slot_index = {
        let mut inner = client.inner.lock().unwrap_or_else(|p| p.into_inner());
        if inner.camera.as_deref() != Some(stream_id) {
            return;
        }
        let Some(slots) = inner.slots.as_mut() else {
            return;
        };
        let Some(slot_index) = slots.busy.iter().position(|busy| !busy) else {
            return;
        };
        slots.busy[slot_index] = true;
        let offset = slot_index * slots.slot_bytes;
        if !slots.shared.write(offset, data) {
            slots.busy[slot_index] = false;
            return;
        }
        slot_index
    };
    let frame_reply = Reply::Frame {
        slot: slot_index as u32,
        width,
        height,
        sequence,
    };
    if !client.try_send(&frame_reply) {
        // The client's socket is full; release the slot so a later frame can
        // reuse it instead of stalling the hardware reader.
        let mut inner = client.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(slots) = inner.slots.as_mut() {
            if let Some(busy) = slots.busy.get_mut(slot_index) {
                *busy = false;
            }
        }
    }
}

struct Broker {
    hw_name: String,
    hw: Hardware,
    state: Mutex<BrokerState>,
    cv: Condvar,
    config: Mutex<SystemBeauty>,
    config_path: PathBuf,
    meishe: Arc<meishe::MeisheClient>,
    beauty: Arc<BeautyWorker>,
    next_client: AtomicU64,
    next_shot: AtomicU32,
}

fn memfd(name: &str, length: usize) -> Result<OwnedFd, String> {
    let c_name = CString::new(name).map_err(|_| "invalid memfd name".to_string())?;
    let fd = unsafe { libc::syscall(libc::SYS_memfd_create, c_name.as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(format!(
            "memfd_create({name}): {}",
            std::io::Error::last_os_error()
        ));
    }
    let fd = fd as i32;
    if unsafe { libc::ftruncate(fd, length as libc::off_t) } != 0 {
        let err = std::io::Error::last_os_error();
        unsafe { libc::close(fd) };
        return Err(format!("ftruncate({name}): {err}"));
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn beauty_from_override(override_cfg: Option<BeautyConfig>, global: SystemBeauty) -> SystemBeauty {
    match override_cfg {
        Some(cfg) => SystemBeauty::from_config(cfg),
        None => global,
    }
}

static MEISHE_FALLBACK_LOGGED: AtomicBool = AtomicBool::new(false);

fn log_meishe_fallback(error: &str) {
    if !MEISHE_FALLBACK_LOGGED.swap(true, Ordering::Relaxed) {
        eprintln!("y900-camera-broker: stock Meishe beauty unavailable, using clean-room fallback: {error}");
    }
}

fn fd_cameras() -> Vec<braun_client::CameraInfo> {
    vec![
        braun_client::CameraInfo {
            id: "sc820acs".into(),
            name: "Y900 FD 前摄".into(),
            facing: "front".into(),
            role: "front".into(),
            zoom: None,
            width: 1632,
            height: 1224,
            lens: false,
            tuned: true,
        },
        braun_client::CameraInfo {
            id: "ov13b10".into(),
            name: "Y900 FD 后主摄".into(),
            facing: "back".into(),
            role: "main".into(),
            zoom: None,
            width: 1402,
            height: 1040,
            lens: true,
            tuned: true,
        },
        braun_client::CameraInfo {
            id: "ov02b10".into(),
            name: "Y900 FD 后微距".into(),
            facing: "back".into(),
            role: "aux".into(),
            zoom: None,
            width: 800,
            height: 600,
            lens: false,
            tuned: true,
        },
    ]
}

impl Broker {
    fn new() -> Result<Arc<Self>, String> {
        let fd_cmd = std::env::var("Y900_BROKER_HW_CMD")
            .ok()
            .filter(|value| !value.is_empty());
        let hw_name = if fd_cmd.is_some() {
            "y900-fd-hw".to_string()
        } else {
            std::env::var("Y900_BROKER_HW_BUS").unwrap_or_else(|_| "org.braun.hw".into())
        };
        let (hw, cameras) = if let Some(cmd) = fd_cmd {
            (Hardware::spawn(&cmd)?, fd_cameras())
        } else {
            let hw = Hardware::connect(&hw_name)?;
            let cameras = braun_client::cameras_from(&hw_name).unwrap_or_default();
            (hw, cameras)
        };
        let config_path = std::env::var("Y900_CAMERA_CONFIG")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/var/lib/y900-camera/config.json"));
        let config = std::fs::read_to_string(&config_path)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|value| SystemBeauty::from_json(&value))
            .unwrap_or_default();
        let meishe = Arc::new(meishe::MeisheClient::new());
        let beauty = BeautyWorker::spawn(meishe.clone())?;
        let broker = Arc::new(Self {
            hw_name,
            hw,
            state: Mutex::new(BrokerState {
                cameras,
                stream: None,
                pending_open: None,
                pending_error: None,
                clients: Vec::new(),
                photos: HashMap::new(),
                focus_client: None,
            }),
            cv: Condvar::new(),
            config: Mutex::new(config),
            config_path,
            meishe,
            beauty,
            next_client: AtomicU64::new(1),
            next_shot: AtomicU32::new(1),
        });
        let reader = broker.clone();
        thread::Builder::new()
            .name("broker-hw-reader".into())
            .spawn(move || reader.hardware_reader())
            .map_err(|e| format!("spawn hardware reader: {e}"))?;
        let v4l2 = broker.clone();
        thread::Builder::new()
            .name("broker-v4l2-loop".into())
            .spawn(move || v4l2.v4l2_loop())
            .map_err(|e| format!("spawn v4l2 loop: {e}"))?;
        Ok(broker)
    }

    fn next_client_id(&self) -> u64 {
        self.next_client.fetch_add(1, Ordering::Relaxed)
    }

    fn next_shot_id(&self) -> u32 {
        self.next_shot.fetch_add(1, Ordering::Relaxed).max(1)
    }

    fn config_json(&self) -> String {
        self.config
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .to_json()
            .to_string()
    }

    fn set_beauty_json(&self, text: &str) -> Result<String, String> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("invalid beauty JSON: {e}"))?;
        let config = SystemBeauty::from_json(&value).ok_or("beauty JSON must be an object")?;
        *self.config.lock().unwrap_or_else(|p| p.into_inner()) = config;
        self.save_config();
        Ok(config.to_json().to_string())
    }

    fn save_config(&self) {
        if let Some(parent) = self.config_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let json = self
            .config
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .to_json()
            .to_string();
        let tmp = self.config_path.with_extension("json.tmp");
        if let Ok(mut file) = File::create(&tmp) {
            let _ = file.write_all(json.as_bytes());
            let _ = file.write_all(b"\n");
            let _ = std::fs::rename(&tmp, &self.config_path);
        }
    }

    fn hardware_reader(self: Arc<Self>) {
        loop {
            let (bytes, fds) = match braun_proto::recv(self.hw.fd.as_raw_fd(), true) {
                Ok(Some(pair)) => pair,
                Ok(None) => continue,
                Err(error) => {
                    eprintln!("y900-camera-broker: hardware session closed: {error}");
                    self.fail_all("hardware braun disappeared");
                    return;
                }
            };
            let Some(reply) = Reply::decode(&bytes) else {
                continue;
            };
            match reply {
                Reply::Opened {
                    width,
                    height,
                    lens,
                    slots,
                    slot_bytes,
                } => self.on_opened(width, height, lens, slots, slot_bytes, fds),
                Reply::Frame {
                    slot,
                    width,
                    height,
                    sequence,
                } => self.on_frame(slot, width, height, sequence),
                Reply::Captured(shot) => self.on_captured(shot),
                Reply::Saved(shot) => self.on_saved(shot),
                Reply::Failed(shot, error) => self.on_failed(shot, &error),
                Reply::Focused { x, y, position } => self.on_focused(x, y, position),
            }
        }
    }

    fn front_for(&self, id: &str) -> bool {
        let guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(camera) = guard.cameras.iter().find(|c| c.id == id) {
            return camera.facing == "front";
        }
        drop(guard);
        id.contains("sc820acs")
            || id.contains("front")
            || braun_client::cameras_from(&self.hw_name)
                .ok()
                .and_then(|mut list| list.drain(..).find(|c| c.id == id))
                .is_some_and(|camera| camera.facing == "front")
    }

    fn on_opened(
        &self,
        width: u32,
        height: u32,
        lens: bool,
        slots: u32,
        slot_bytes: u32,
        fds: Vec<OwnedFd>,
    ) {
        let Some(fd) = fds.into_iter().next() else {
            self.fail_pending("hardware Opened had no frame memfd");
            return;
        };
        let length = slots as usize * slot_bytes as usize;
        let shared = match Shared::open(fd, length) {
            Ok(shared) => shared,
            Err(error) => {
                self.fail_pending(&format!("map hardware frames: {error}"));
                return;
            }
        };
        let (id, old_clients) = {
            let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let id = guard
                .pending_open
                .take()
                .unwrap_or_else(|| "unknown".into());
            let old = std::mem::take(&mut guard.clients);
            guard.pending_error = None;
            let front = guard
                .cameras
                .iter()
                .find(|camera| camera.id == id)
                .map(|camera| camera.facing == "front")
                .unwrap_or_else(|| id.contains("sc820acs"));
            guard.stream = Some(Stream {
                id: id.clone(),
                width,
                height,
                lens,
                slots,
                slot_bytes,
                front,
                shared: Arc::new(shared),
            });
            self.cv.notify_all();
            (id, old)
        };
        for client in old_clients {
            {
                let mut inner = client.inner.lock().unwrap_or_else(|p| p.into_inner());
                inner.camera = None;
                inner.slots = None;
            }
            client.send(&Reply::Failed(0, "camera switched by another client".into()), &[]);
        }
        eprintln!(
            "y900-camera-broker: opened {id} {width}x{height} lens={lens} front={}",
            self.front_for(&id)
        );
    }

    fn fail_pending(&self, message: &str) {
        let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
        guard.pending_open = None;
        guard.pending_error = Some(message.to_string());
        self.cv.notify_all();
    }

    fn fail_all(&self, message: &str) {
        let clients = {
            let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
            guard.pending_open = None;
            guard.pending_error = None;
            guard.stream = None;
            self.cv.notify_all();
            std::mem::take(&mut guard.clients)
        };
        for client in clients {
            {
                let mut inner = client.inner.lock().unwrap_or_else(|p| p.into_inner());
                inner.camera = None;
                inner.slots = None;
            }
            client.send(&Reply::Failed(0, message.to_string()), &[]);
        }
    }

    fn request_open(&self, client: &Arc<Client>, id: &str) -> Result<(u32, u32, bool, u32, u32), String> {
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if let Some(stream) = guard.stream.as_ref() {
                if stream.id == id {
                    let info = (
                        stream.width,
                        stream.height,
                        stream.lens,
                        stream.slots,
                        stream.slot_bytes,
                    );
                    drop(guard);
                    self.install_slots(client, id, info.3, info.4)?;
                    return Ok(info);
                }
            }
            if let Some(error) = guard.pending_error.take() {
                return Err(error);
            }
            if let Some(pending) = guard.pending_open.clone() {
                if pending == id {
                    let remaining = deadline
                        .saturating_duration_since(std::time::Instant::now());
                    if remaining.is_zero() {
                        return Err("timed out opening camera".into());
                    }
                    let (next, wait) = self
                        .cv
                        .wait_timeout(guard, remaining)
                        .unwrap_or_else(|p| p.into_inner());
                    guard = next;
                    if wait.timed_out() {
                        return Err("timed out opening camera".into());
                    }
                    continue;
                }
                // Another camera open is in flight: wait for it to settle,
                // then switch if needed.
                let remaining = deadline
                    .saturating_duration_since(std::time::Instant::now());
                if remaining.is_zero() {
                    return Err("camera busy switching".into());
                }
                let (next, wait) = self
                    .cv
                    .wait_timeout(guard, remaining)
                    .unwrap_or_else(|p| p.into_inner());
                guard = next;
                if wait.timed_out() {
                    return Err("camera busy switching".into());
                }
                continue;
            }
            guard.pending_open = Some(id.to_string());
            guard.pending_error = None;
            drop(guard);
            if let Err(error) = self.hw.send(&Request::Open(id.to_string()), &[]) {
                let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
                guard.pending_open = None;
                guard.pending_error = Some(error.clone());
                self.cv.notify_all();
                return Err(error);
            }
            guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
        }
    }

    fn attach_client(&self, client: &Arc<Client>) {
        let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let Some(stream) = guard.stream.as_ref() else {
            return;
        };
        let camera = {
            let inner = client.inner.lock().unwrap_or_else(|p| p.into_inner());
            inner.camera.clone()
        };
        if camera.as_deref() == Some(stream.id.as_str())
            && !guard.clients.iter().any(|c| c.id == client.id)
        {
            guard.clients.push(client.clone());
        }
    }

    fn install_slots(
        &self,
        client: &Arc<Client>,
        id: &str,
        slots: u32,
        slot_bytes: u32,
    ) -> Result<(), String> {
        let length = slots as usize * slot_bytes as usize;
        let fd = memfd("y900-camera-slots", length)?;
        let shared = Shared::open(fd, length).map_err(|e| format!("map client slots: {e}"))?;
        let mut inner = client.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.camera = Some(id.to_string());
        inner.slots = Some(ClientSlots {
            shared,
            slots,
            slot_bytes: slot_bytes as usize,
            busy: vec![false; slots as usize],
        });
        Ok(())
    }

    fn cleanup_client(&self, client: &Arc<Client>) {
        {
            let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
            guard.clients.retain(|c| c.id != client.id);
        }
        let camera = {
            let mut inner = client.inner.lock().unwrap_or_else(|p| p.into_inner());
            inner.camera.take()
        };
        let Some(camera) = camera else {
            return;
        };
        let close = {
            let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let same_stream = guard
                .stream
                .as_ref()
                .is_some_and(|stream| stream.id == camera);
            if guard.clients.is_empty() && same_stream && guard.pending_open.is_none() {
                guard.stream = None;
                true
            } else {
                false
            }
        };
        if close {
            let _ = self.hw.send(&Request::Close, &[]);
            self.meishe.stop();
        }
    }

    fn on_frame(&self, slot: u32, width: u32, height: u32, sequence: u64) {
        // Keep the hardware slot pinned until raw fan-out has copied from its
        // mapping, then release it immediately. The mapping Arc stays alive
        // even if the stream is replaced while this frame is being delivered.
        let (shared, slot_bytes, front, stream_id) = {
            let guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let Some(stream) = guard.stream.as_ref() else {
                drop(guard);
                let _ = self.hw.send(&Request::Release(slot), &[]);
                return;
            };
            let length = width as usize * height as usize * 4;
            if slot >= stream.slots || length > stream.slot_bytes as usize {
                drop(guard);
                let _ = self.hw.send(&Request::Release(slot), &[]);
                return;
            }
            (
                stream.shared.clone(),
                stream.slot_bytes as usize,
                stream.front,
                stream.id.clone(),
            )
        };
        let length = width as usize * height as usize * 4;
        let offset = slot as usize * slot_bytes;
        let Some(bytes) = shared.read(offset, length) else {
            let _ = self.hw.send(&Request::Release(slot), &[]);
            return;
        };
        let clients: Vec<Arc<Client>> = {
            let guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
            guard
                .clients
                .iter()
                .filter(|client| {
                    let inner = client.inner.lock().unwrap_or_else(|p| p.into_inner());
                    inner.camera.as_deref() == Some(stream_id.as_str())
                })
                .cloned()
                .collect()
        };
        if clients.is_empty() {
            let _ = self.hw.send(&Request::Release(slot), &[]);
            return;
        }
        let global = *self.config.lock().unwrap_or_else(|p| p.into_inner());
        let mut beauty_targets: Vec<(Arc<Client>, SystemBeauty)> = Vec::new();
        for client in clients {
            let profile = {
                let inner = client.inner.lock().unwrap_or_else(|p| p.into_inner());
                if front {
                    beauty_from_override(inner.beauty, global)
                } else {
                    SystemBeauty {
                        enabled: false,
                        ..SystemBeauty::default()
                    }
                }
            };
            if profile.active() {
                beauty_targets.push((client, profile));
            } else {
                // Raw path: one copy from the hardware mapping into the
                // client's SHM slot; no intermediate raw_scratch copy.
                deliver_preview(&client, &stream_id, bytes, width, height, sequence);
            }
        }
        if !beauty_targets.is_empty() {
            let mut raw = self.beauty.take_buffer(length);
            raw.copy_from_slice(bytes);
            self.beauty.submit(BeautyJob {
                stream_id,
                width,
                height,
                sequence,
                raw,
                targets: beauty_targets,
            });
        }
        let _ = self.hw.send(&Request::Release(slot), &[]);
    }

    fn on_captured(&self, shot: u32) {
        let client = {
            let guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
            guard
                .photos
                .get(&shot)
                .and_then(|job| job.client.upgrade())
                .map(|client| (client, guard.photos.get(&shot).map(|j| j.client_shot).unwrap_or(shot)))
        };
        if let Some((client, client_shot)) = client {
            client.send(&Reply::Captured(client_shot), &[]);
        }
    }

    fn on_saved(self: &Arc<Self>, shot: u32) {
        let job = {
            let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
            guard.photos.remove(&shot)
        };
        let Some(job) = job else {
            return;
        };
        let Some(client) = job.client.upgrade() else {
            return;
        };
        // Photo write-out and optional Meishe processing can take hundreds
        // of milliseconds; keep the hardware reader thread free for preview.
        let broker = self.clone();
        let _ = thread::Builder::new()
            .name("broker-photo-save".into())
            .spawn(move || broker.finish_saved(job, client));
    }

    fn finish_saved(&self, job: PhotoJob, client: Arc<Client>) {
        let PhotoJob {
            client_shot,
            client_fd,
            hw_fd,
            front,
            ..
        } = job;
        let bytes = match read_photo_jpeg(File::from(hw_fd)) {
            Ok(bytes) => bytes,
            Err(error) => {
                client.send(
                    &Reply::Failed(client_shot, format!("read photo: {error}")),
                    &[],
                );
                return;
            }
        };
        let global = *self.config.lock().unwrap_or_else(|p| p.into_inner());
        let profile = if front {
            let inner = client.inner.lock().unwrap_or_else(|p| p.into_inner());
            beauty_from_override(inner.beauty, global)
        } else {
            SystemBeauty {
                enabled: false,
                ..SystemBeauty::default()
            }
        };
        let output = if profile.active() {
            match self
                .meishe
                .process_jpeg(
                    &bytes,
                    profile.smooth,
                    profile.whiten,
                    profile.rosy,
                    profile.warp(),
                )
            {
                Ok(output) => output,
                Err(meishe_error) => {
                    log_meishe_fallback(&meishe_error);
                    match profile.apply_jpeg(&bytes) {
                        Ok(mut output) => {
                            if let Err(error) = face_track::warp_jpeg(
                                &mut output,
                                profile.eye_size,
                                profile.face_width,
                                profile.hairline,
                                profile.forehead,
                                profile.jaw,
                                profile.matte,
                            ) {
                                client.send(&Reply::Failed(client_shot, error), &[]);
                                return;
                            }
                            output
                        }
                        Err(error) => {
                            client.send(&Reply::Failed(client_shot, error), &[]);
                            return;
                        }
                    }
                }
            }
        } else {
            bytes
        };
        if let Err(error) = write_fd(client_fd.as_raw_fd(), &output) {
            client.send(&Reply::Failed(client_shot, error), &[]);
            return;
        }
        client.send(&Reply::Saved(client_shot), &[]);
    }

    fn on_failed(&self, shot: u32, error: &str) {
        if shot == 0 {
            let pending = {
                let guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
                guard.pending_open.is_some()
            };
            if pending {
                self.fail_pending(error);
            } else {
                self.fail_all(error);
            }
            return;
        }
        let job = {
            let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
            guard.photos.remove(&shot)
        };
        if let Some(job) = job {
            if let Some(client) = job.client.upgrade() {
                client.send(&Reply::Failed(job.client_shot, error.to_string()), &[]);
            }
        }
    }

    fn on_focused(&self, x: f32, y: f32, position: u32) {
        let client = {
            let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let target = guard.focus_client.take();
            target.and_then(|id| guard.clients.iter().find(|c| c.id == id).cloned())
        };
        if let Some(client) = client {
            client.send(&Reply::Focused { x, y, position }, &[]);
        }
    }

    fn start_client_session(self: &Arc<Self>, server: OwnedFd) {
        let broker = self.clone();
        let id = broker.next_client_id();
        let _ = thread::Builder::new()
            .name("broker-client".into())
            .spawn(move || {
                let client = Arc::new(Client {
                    id,
                    fd: server,
                    write_lock: Mutex::new(()),
                    inner: Mutex::new(ClientInner {
                        camera: None,
                        slots: None,
                        beauty: None,
                    }),
                    expects_focus_reply: AtomicBool::new(false),
                });
                broker.handle_client(client);
            });
    }

    fn internal_session(self: &Arc<Self>) -> Result<OwnedFd, String> {
        let (broker_end, client_end) =
            braun_proto::pair().map_err(|e| format!("socketpair: {e}"))?;
        self.start_client_session(broker_end);
        Ok(client_end)
    }

    fn v4l2_loop(self: Arc<Self>) {
        let device = std::env::var("Y900_V4L2_DEVICE").unwrap_or_else(|_| "/dev/video42".into());
        let camera = std::env::var("Y900_V4L2_CAMERA").unwrap_or_else(|_| "sc820acs".into());
        let out_w: usize = std::env::var("Y900_V4L2_WIDTH")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1280);
        let out_h: usize = std::env::var("Y900_V4L2_HEIGHT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(720);
        let v4l2_name = Path::new(&device)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "video42".into());
        let sysfs = PathBuf::from("/sys/devices/virtual/video4linux").join(v4l2_name);
        let c_device = match CString::new(device.clone()) {
            Ok(path) => path,
            Err(_) => return,
        };
        let mut fd: c_int = -1;
        let mut worker: Option<(Arc<AtomicBool>, JoinHandle<()>)> = None;
        let mut last_worker_exit: Option<Instant> = None;
        loop {
            if fd < 0 {
                let opened = unsafe {
                    dx_v4l2_writer_open(c_device.as_ptr(), out_w as c_int, out_h as c_int)
                };
                if opened >= 0 {
                    let mut black = vec![16u8; out_w * out_h * 2];
                    for px in black.chunks_exact_mut(4) {
                        px[0] = 16;
                        px[1] = 128;
                        px[2] = 16;
                        px[3] = 128;
                    }
                    let rc = unsafe {
                        dx_v4l2_writer_write(opened, black.as_ptr().cast(), black.len() as c_int)
                    };
                    if rc == 0 {
                        fd = opened;
                        eprintln!("y900-camera-broker: v4l2 writer ready on {device} {out_w}x{out_h} YUYV");
                    } else {
                        eprintln!("y900-camera-broker: v4l2 prime write failed: {rc}");
                        unsafe { libc::close(opened) };
                    }
                }
            }
            if fd >= 0 {
                if let Some((_, join)) = worker.as_ref() {
                    if join.is_finished() {
                        if let Some((_, join)) = worker.take() {
                            let _ = join.join();
                        }
                        last_worker_exit = Some(Instant::now());
                    }
                }
                let streaming = sysfs_attr(&sysfs, "capture_streaming").unwrap_or(0);
                let want = streaming > 0;
                if !want {
                    if let Some((stop, join)) = worker.take() {
                        stop.store(true, Ordering::Relaxed);
                        let _ = join.join();
                        last_worker_exit = Some(Instant::now());
                    }
                } else if worker.is_none()
                    && last_worker_exit.is_none_or(|at| at.elapsed() >= Duration::from_secs(2))
                {
                    let stop = Arc::new(AtomicBool::new(false));
                    let broker = self.clone();
                    let stop_worker = stop.clone();
                    let camera_worker = camera.clone();
                    let joined = thread::Builder::new()
                        .name("broker-v4l2".into())
                        .spawn(move || {
                            broker.v4l2_worker(fd, out_w, out_h, &camera_worker, stop_worker);
                        });
                    if let Ok(join) = joined {
                        worker = Some((stop, join));
                    }
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn v4l2_worker(
        self: &Arc<Self>,
        v4l2_fd: c_int,
        out_w: usize,
        out_h: usize,
        camera: &str,
        stop: Arc<AtomicBool>,
    ) {
        let session = match self.internal_session() {
            Ok(fd) => fd,
            Err(error) => {
                eprintln!("y900-camera-broker: v4l2 session failed: {error}");
                return;
            }
        };
        let session_fd = session.as_raw_fd();
        if let Err(error) = braun_proto::send(
            session_fd,
            &Request::Open(camera.to_string()).encode(),
            &[],
        ) {
            eprintln!("y900-camera-broker: v4l2 open request failed: {error}");
            return;
        }
        let mut shared: Option<(Shared, usize)> = None;
        let mut src_w = 0usize;
        let mut src_h = 0usize;
        let mut cols: Vec<(usize, u32)> = Vec::new();
        let mut rows: Vec<(usize, u32)> = Vec::new();
        let mut out_frame: Vec<u8> = Vec::new();
        while !stop.load(Ordering::Relaxed) {
            let mut pfd = libc::pollfd {
                fd: session_fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let rc = unsafe { libc::poll(&mut pfd, 1, 20) };
            if rc <= 0 {
                continue;
            }
            let reply = match braun_proto::recv(session_fd, false) {
                Ok(Some((bytes, fds))) => (Reply::decode(&bytes), fds),
                Ok(None) => continue,
                Err(_) => break,
            };
            let (Some(reply), fds) = reply else {
                continue;
            };
            match reply {
                Reply::Opened {
                    slots,
                    slot_bytes,
                    ..
                } => {
                    let Some(frame_fd) = fds.into_iter().next() else {
                        break;
                    };
                    let length = slots as usize * slot_bytes as usize;
                    if let Ok(mapping) = Shared::open(frame_fd, length) {
                        shared = Some((mapping, slot_bytes as usize));
                        out_frame = vec![0u8; out_w * out_h * 2];
                    } else {
                        break;
                    }
                }
                Reply::Frame {
                    slot,
                    width,
                    height,
                    ..
                } => {
                    let Some((mapping, slot_bytes)) = shared.as_ref() else {
                        let _ = braun_proto::send(
                            session_fd,
                            &Request::Release(slot).encode(),
                            &[],
                        );
                        continue;
                    };
                    let fw = width as usize;
                    let fh = height as usize;
                    if fw != src_w || fh != src_h || cols.is_empty() {
                        src_w = fw;
                        src_h = fh;
                        let target_aspect = out_w as f32 / out_h as f32;
                        let source_aspect = src_w as f32 / src_h as f32;
                        let (left, top, seen_x, seen_y) = if source_aspect > target_aspect {
                            let seen = (src_h as f32 * target_aspect) as usize;
                            ((src_w - seen) / 2, 0, seen, src_h)
                        } else {
                            let seen = (src_w as f32 / target_aspect) as usize;
                            (0, (src_h - seen) / 2, src_w, seen)
                        };
                        cols = axis_samples(out_w, left, seen_x, src_w);
                        rows = axis_samples(out_h, top, seen_y, src_h);
                    }
                    let length = fw * fh * 4;
                    let converted = if length <= *slot_bytes {
                        mapping
                            .read(slot as usize * slot_bytes, length)
                            .is_some_and(|frame| {
                                bgra_to_yuy2_into(
                                    frame,
                                    src_w,
                                    src_h,
                                    out_w,
                                    out_h,
                                    &cols,
                                    &rows,
                                    &mut out_frame,
                                );
                                true
                            })
                    } else {
                        false
                    };
                    let _ = braun_proto::send(
                        session_fd,
                        &Request::Release(slot).encode(),
                        &[],
                    );
                    if converted {
                        let rc = unsafe {
                            dx_v4l2_writer_write(
                                v4l2_fd,
                                out_frame.as_ptr().cast(),
                                out_frame.len() as c_int,
                            )
                        };
                        if rc != 0 {
                            std::thread::sleep(Duration::from_millis(20));
                        }
                    }
                }
                Reply::Failed(0, error) => {
                    eprintln!("y900-camera-broker: v4l2 camera failed: {error}");
                    break;
                }
                _ => {}
            }
        }
        let _ = braun_proto::send(session_fd, &Request::Close.encode(), &[]);
        drop(session);
    }

    fn handle_client(self: Arc<Self>, client: Arc<Client>) {
        loop {
            let (bytes, fds) = match braun_proto::recv(client.fd.as_raw_fd(), true) {
                Ok(Some(pair)) => pair,
                Ok(None) => continue,
                Err(_) => break,
            };
            let Some(request) = Request::decode(&bytes) else {
                continue;
            };
            match request {
                Request::Open(id) => match self.request_open(&client, &id) {
                    Ok((width, height, lens, slots, slot_bytes)) => {
                        let reply = Reply::Opened {
                            width,
                            height,
                            lens,
                            slots,
                            slot_bytes,
                        };
                        let fd = {
                            let inner = client.inner.lock().unwrap_or_else(|p| p.into_inner());
                            inner.slots.as_ref().map(|slots| slots.shared.raw_fd())
                        };
                        let sent = match fd {
                            Some(fd) => client.send(&reply, &[fd]),
                            None => client.send(&reply, &[]),
                        };
                        if !sent {
                            break;
                        }
                        self.attach_client(&client);
                    }
                    Err(error) => {
                        client.send(&Reply::Failed(0, error), &[]);
                    }
                },
                Request::Close => {
                    self.cleanup_client(&client);
                }
                Request::Focus(x, y) => {
                    {
                        let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
                        guard.focus_client = client
                            .expects_focus_reply
                            .load(Ordering::Relaxed)
                            .then_some(client.id);
                    }
                    let _ = self.hw.send(&Request::Focus(x, y), &[]);
                }
                Request::Zoom(zoom) => {
                    let _ = self.hw.send(&Request::Zoom(zoom), &[]);
                }
                Request::Shoot(shot, size) => {
                    let Some(client_fd) = fds.into_iter().next() else {
                        client.send(&Reply::Failed(shot, "Shoot carried no JPEG fd".into()), &[]);
                        continue;
                    };
                    let hw_shot = self.next_shot_id();
                    let length = 32 * 1024 * 1024usize;
                    let hw_fd = match memfd("y900-photo", length) {
                        Ok(fd) => fd,
                        Err(error) => {
                            client.send(&Reply::Failed(shot, error), &[]);
                            continue;
                        }
                    };
                    let request = Request::Shoot(hw_shot, size);
                    if let Err(error) = self.hw.send(&request, &[hw_fd.as_raw_fd()]) {
                        client.send(&Reply::Failed(shot, error), &[]);
                        continue;
                    }
                    let front = {
                        let guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
                        guard
                            .stream
                            .as_ref()
                            .map(|stream| stream.front)
                            .unwrap_or(false)
                    };
                    let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
                    guard.photos.insert(
                        hw_shot,
                        PhotoJob {
                            client: Arc::downgrade(&client),
                            client_shot: shot,
                            client_fd,
                            hw_fd,
                            front,
                        },
                    );
                }
                Request::Release(slot) => {
                    let mut inner = client.inner.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(slots) = inner.slots.as_mut() {
                        if let Some(busy) = slots.busy.get_mut(slot as usize) {
                            *busy = false;
                        }
                    }
                }
                Request::Controls(controls) => {
                    let _ = self.hw.send(&Request::Controls(controls), &[]);
                }
                Request::Configure(beauty) => {
                    client.expects_focus_reply.store(true, Ordering::Relaxed);
                    let mut inner = client.inner.lock().unwrap_or_else(|p| p.into_inner());
                    inner.beauty = Some(beauty);
                }
            }
        }
        self.cleanup_client(&client);
    }
}

/// Reads Braun's photo memfd only until the JPEG EOI marker. The memfd is a
/// fixed 32 MiB slot; most of it is zero padding after the JPEG.
fn read_photo_jpeg(mut file: File) -> std::io::Result<Vec<u8>> {
    // The fd passed to hardware shares its open file description, so its
    // offset is wherever Braun finished writing. Always start at the JPEG
    // header instead of the zero padding after it.
    file.seek(SeekFrom::Start(0))?;
    let mut out = Vec::with_capacity(4 * 1024 * 1024);
    let mut chunk = vec![0u8; 64 * 1024];
    let mut scan_from = 0usize;
    loop {
        let read = file.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        out.extend_from_slice(&chunk[..read]);
        let start = scan_from.saturating_sub(1);
        if let Some(pos) = out[start..].windows(2).rposition(|window| window == [0xff, 0xd9]) {
            out.truncate(start + pos + 2);
            break;
        }
        scan_from = out.len();
        if out.len() >= 32 * 1024 * 1024 {
            break;
        }
    }
    Ok(out)
}

fn write_fd(fd: RawFd, data: &[u8]) -> Result<(), String> {
    if unsafe { libc::ftruncate(fd, data.len() as libc::off_t) } != 0 {
        return Err(format!(
            "truncate photo fd: {}",
            std::io::Error::last_os_error()
        ));
    }
    if unsafe { libc::lseek(fd, 0, libc::SEEK_SET) } < 0 {
        return Err(format!("seek photo fd: {}", std::io::Error::last_os_error()));
    }
    let mut written = 0usize;
    while written < data.len() {
        let n = unsafe {
            libc::write(
                fd,
                data[written..].as_ptr().cast::<libc::c_void>(),
                data.len() - written,
            )
        };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(format!("write photo fd: {err}"));
        }
        written += n as usize;
    }
    Ok(())
}

extern "C" {
    fn dx_v4l2_writer_open(path: *const c_char, width: c_int, height: c_int) -> c_int;
    fn dx_v4l2_writer_write(fd: c_int, data: *const c_void, length: c_int) -> c_int;
}

fn sysfs_attr(path: &Path, name: &str) -> Option<u32> {
    std::fs::read_to_string(path.join(name))
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok())
}

fn axis_samples(out_len: usize, src_start: usize, src_len: usize, limit: usize) -> Vec<(usize, u32)> {
    let scale = src_len as f32 / out_len as f32;
    (0..out_len)
        .map(|index| {
            let at = ((index as f32 + 0.5) * scale - 0.5).max(0.0);
            let whole = at.floor();
            let first = (src_start + whole as usize).min(limit.saturating_sub(1));
            let weight = ((at - whole) * 256.0) as u32;
            (first, weight)
        })
        .collect()
}

fn v4l2_workers(max_rows: usize) -> usize {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    (*CORES.get_or_init(|| {
        std::thread::available_parallelism()
            .map_or(1, |count| count.get())
            .clamp(1, 4)
    }))
    .min(max_rows.max(1))
}

fn bgra_to_yuy2_into(
    bgra: &[u8],
    sw: usize,
    sh: usize,
    dw: usize,
    dh: usize,
    cols: &[(usize, u32)],
    rows: &[(usize, u32)],
    out: &mut [u8],
) {
    let need = dw * dh * 2;
    if out.len() < need {
        return;
    }
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 || bgra.len() < sw * sh * 4 {
        out[..need].fill(0);
        return;
    }
    let workers = v4l2_workers(dh.max(1));
    let chunk = dh.div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        for (index, out_chunk) in out[..need].chunks_mut(chunk * dw * 2).enumerate() {
            let y0 = index * chunk;
            scope.spawn(move || {
                for (local_y, row) in out_chunk.chunks_mut(dw * 2).enumerate() {
                    let y = y0 + local_y;
                    let (sy0, wy) = rows[y];
                    let sy1 = (sy0 + 1).min(sh - 1);
                    let row0 = sy0 * sw * 4;
                    let row1 = sy1 * sw * 4;
                    let iwy = wy as i32;
                    let wy_inv = 256 - iwy;
                    let sample = |x: usize| -> (i32, i32, i32) {
                        let (sx0, wx) = cols[x];
                        let sx1 = (sx0 + 1).min(sw - 1);
                        let i00 = row0 + sx0 * 4;
                        let i10 = row0 + sx1 * 4;
                        let i01 = row1 + sx0 * 4;
                        let i11 = row1 + sx1 * 4;
                        let iwx = wx as i32;
                        let wx_inv = 256 - iwx;
                        let mut rgb = [0i32; 3];
                        for (ch, channel) in rgb.iter_mut().enumerate() {
                            let idx = 2 - ch; // BGRA: blue first
                            let top = bgra[i00 + idx] as i32 * wx_inv
                                + bgra[i10 + idx] as i32 * iwx;
                            let bottom = bgra[i01 + idx] as i32 * wx_inv
                                + bgra[i11 + idx] as i32 * iwx;
                            *channel = (top * wy_inv + bottom * iwy + (1 << 15)) >> 16;
                        }
                        (rgb[0], rgb[1], rgb[2])
                    };
                    for x in (0..dw).step_by(2) {
                        let (r0, g0, b0) = sample(x);
                        if x + 1 >= dw {
                            let y0 = ((77 * r0 + 150 * g0 + 29 * b0 + 128) >> 8)
                                .clamp(0, 255) as u8;
                            let at = x * 2;
                            row[at] = y0;
                            row[at + 1] = 128;
                            continue;
                        }
                        let (r1, g1, b1) = sample(x + 1);
                        let y0 = ((77 * r0 + 150 * g0 + 29 * b0 + 128) >> 8)
                            .clamp(0, 255) as u8;
                        let y1 = ((77 * r1 + 150 * g1 + 29 * b1 + 128) >> 8)
                            .clamp(0, 255) as u8;
                        let r = (r0 + r1) / 2;
                        let g = (g0 + g1) / 2;
                        let b = (b0 + b1) / 2;
                        let u = (((-43 * r - 85 * g + 128 * b + 128) >> 8) + 128)
                            .clamp(0, 255) as u8;
                        let v = (((128 * r - 107 * g - 21 * b + 128) >> 8) + 128)
                            .clamp(0, 255) as u8;
                        let at = x * 2;
                        row[at] = y0;
                        row[at + 1] = u;
                        row[at + 2] = y1;
                        row[at + 3] = v;
                    }
                }
            });
        }
    });
}

fn owned(value: impl Into<Value<'static>>) -> OwnedValue {
    value
        .into()
        .try_to_owned()
        .expect("no descriptors in camera description")
}

struct BraunService {
    broker: Arc<Broker>,
}

#[interface(name = "org.braun.Camera1")]
impl BraunService {
    async fn connect(&self) -> fdo::Result<ZOwnedFd> {
        let (server, client) =
            braun_proto::pair().map_err(|error| fdo::Error::Failed(error.to_string()))?;
        self.broker.clone().start_client_session(client);
        Ok(server.into())
    }

    #[zbus(property)]
    fn cameras(&self) -> Vec<HashMap<String, OwnedValue>> {
        let cameras = self
            .broker
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .cameras
            .clone();
        cameras
            .into_iter()
            .map(|camera| {
                let mut description = HashMap::from([
                    ("id".to_string(), owned(camera.id)),
                    ("name".to_string(), owned(camera.name)),
                    ("facing".to_string(), owned(camera.facing)),
                    ("role".to_string(), owned(camera.role)),
                    ("width".to_string(), owned(camera.width)),
                    ("height".to_string(), owned(camera.height)),
                    ("lens".to_string(), owned(camera.lens)),
                    ("tuned".to_string(), owned(camera.tuned)),
                ]);
                if let Some(zoom) = camera.zoom {
                    description.insert("zoom".to_string(), owned(f64::from(zoom)));
                }
                description
            })
            .collect()
    }
}

struct SystemService {
    broker: Arc<Broker>,
}

#[interface(name = "org.y900.Camera1")]
impl SystemService {
    fn set_beauty(&self, config: String) -> fdo::Result<String> {
        self.broker
            .set_beauty_json(&config)
            .map_err(|error| fdo::Error::Failed(error))
    }

    fn get_beauty(&self) -> String {
        self.broker.config_json()
    }

    fn status(&self) -> String {
        let guard = self.broker.state.lock().unwrap_or_else(|p| p.into_inner());
        serde_json::json!({
            "hardware_bus": self.broker.hw_name,
            "stream": guard.stream.as_ref().map(|stream| serde_json::json!({
                "id": stream.id,
                "width": stream.width,
                "height": stream.height,
                "front": stream.front,
            })),
            "clients": guard.clients.len(),
            "beauty": self.broker.config.lock().unwrap_or_else(|p| p.into_inner()).to_json(),
        })
        .to_string()
    }
}

fn main() {
    let bus_name =
        std::env::var("Y900_BROKER_BUS_NAME").unwrap_or_else(|_| "org.braun".to_string());
    let broker = match Broker::new() {
        Ok(broker) => broker,
        Err(error) => {
            eprintln!("y900-camera-broker: {error}");
            std::process::exit(1);
        }
    };
    let braun_service = BraunService {
        broker: broker.clone(),
    };
    let system_service = SystemService {
        broker: broker.clone(),
    };
    let _connection = match zbus::blocking::connection::Builder::system()
        .and_then(|builder| builder.serve_at(OBJECT_PATH, braun_service))
        .and_then(|builder| builder.serve_at(SYSTEM_PATH, system_service))
        .and_then(|builder| builder.name(bus_name.clone()))
        .and_then(|builder| builder.build())
    {
        Ok(connection) => connection,
        Err(error) => {
            eprintln!("y900-camera-broker: D-Bus: {error}");
            std::process::exit(1);
        }
    };
    eprintln!("y900-camera-broker: serving {bus_name} (hardware {})", broker.hw_name);
    loop {
        thread::park_timeout(Duration::from_secs(3600));
    }
}
