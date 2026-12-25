//! JSON-line IPC backend and camera session orchestration.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::beauty::BeautySettings;
use crate::braun_client::{self, BraunSession};
use crate::braun_proto::{self, Reply, Request};
use crate::enc_sys::Codec;
use crate::recorder::Recorder;
use crate::shm_ring::FrameRing;
use crate::stock::{LiveEffects, LiveStockProcessor};

type Subscribers = Arc<Mutex<Vec<(u64, Arc<Mutex<UnixStream>>)>>>;

#[derive(Default, Clone, Debug)]
pub struct PreviewState {
    pub width: u32,
    pub height: u32,
    pub ready: bool,
}

pub struct Backend {
    ring: Arc<FrameRing>,
    subscribers: Subscribers,
    connection_seq: AtomicU64,
    camera: Mutex<Option<ActiveCamera>>,
    next_shot: AtomicU32,
    stock: crate::stock::StockDetector,
}

struct ActiveCamera {
    id: String,
    send_socket: Arc<OwnedFd>,
    stop: Arc<AtomicBool>,
    join: JoinHandle<()>,
    preview: Arc<Mutex<PreviewState>>,
    effects: Arc<Mutex<LiveEffects>>,
    shot_jobs: Arc<Mutex<HashMap<u32, ShotJob>>>,
    recorder: Arc<Mutex<Option<Recorder>>>,
    lens: Arc<AtomicBool>,
    /// Braun renders front previews mirrored; keep that native camera
    /// convention by default. Disabling `mirrorFront` flips front frames,
    /// photos and focus coordinates to canonical sensor orientation.
    front: bool,
    mirror_front: Arc<AtomicBool>,
    /// Last manual/EV/WB controls plus the requested still shot mode.
    controls: Mutex<crate::braun_proto::Controls>,
}

struct ShotJob {
    path: PathBuf,
    beauty: Option<BeautySettings>,
    bokeh: bool,
    stock_filter: Option<u32>,
    filter_strength: u32,
    flip_horizontal: bool,
}

struct OpenedInfo {
    id: String,
    width: u32,
    height: u32,
    lens: bool,
    facing: String,
    ring: String,
}

/// Latest copied frame waiting for the optional preview-effect worker. At
/// most one job is kept: a newer frame replaces an older unprocessed one so
/// enabling beauty/bokeh can never build a latency backlog.
struct PendingFrame {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}

type EffectQueue = Arc<(Mutex<Option<PendingFrame>>, std::sync::Condvar)>;
type EffectBuffers = Arc<Mutex<Vec<Vec<u8>>>>;

fn acquire_bgra(pool: &EffectBuffers, frame: &[u8]) -> Vec<u8> {
    let mut buf = pool
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .pop()
        .unwrap_or_default();
    buf.clear();
    buf.extend_from_slice(frame);
    buf
}

fn recycle_bgra(pool: &EffectBuffers, mut buf: Vec<u8>) {
    let mut pool = pool.lock().unwrap_or_else(|p| p.into_inner());
    if pool.len() < 3 {
        buf.clear();
        pool.push(buf);
    }
}

fn mark_preview_ready(
    preview: &Mutex<PreviewState>,
    subscribers: &Subscribers,
    ring: &FrameRing,
    width: u32,
    height: u32,
    sequence: u64,
) {
    let changed = {
        let mut state = preview.lock().unwrap_or_else(|p| p.into_inner());
        let changed = !state.ready || state.width != width || state.height != height;
        state.width = width;
        state.height = height;
        state.ready = true;
        changed
    };
    if changed {
        emit_to(
            subscribers,
            "preview.frame",
            json!({
                "sequence": sequence,
                "width": width,
                "height": height,
                "path": ring.path(),
            }),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn process_effect_frame(
    job: PendingFrame,
    ring: &FrameRing,
    preview: &Mutex<PreviewState>,
    subscribers: &Subscribers,
    effects: &Mutex<LiveEffects>,
    recorder: &Mutex<Option<Recorder>>,
    front: bool,
    mirror_front: &AtomicBool,
    live_stock: &mut LiveStockProcessor,
    buffers: &EffectBuffers,
    stop: &AtomicBool,
) {
    let effects_snapshot = effects.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let unmirror = front && !mirror_front.load(Ordering::Relaxed);
    let mut processed = job.bgra;
    if unmirror {
        flip_bgra_horizontal(&mut processed, job.width as usize, job.height as usize);
    }
    if effects_snapshot.active() {
        let _ = live_stock.apply_bgra(
            job.width as usize,
            job.height as usize,
            &mut processed,
            &effects_snapshot,
        );
    } else {
        live_stock.stop_beauty();
    }
    let mut consumed_by_recorder = false;
    let recording = recorder
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .is_some();
    match ring.publish(job.width, job.height, &processed) {
        Ok(seq) => {
            mark_preview_ready(preview, subscribers, ring, job.width, job.height, seq);
            if recording {
                if let Some(rec) = recorder
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .as_ref()
                {
                    rec.try_push_owned(
                        job.width as usize,
                        job.height as usize,
                        std::mem::take(&mut processed),
                    );
                    consumed_by_recorder = true;
                }
            }
        }
        Err(error) => {
            emit_to(
                subscribers,
                "camera.failed",
                json!({"id": "", "error": format!("frame publish: {error}")}),
            );
            stop.store(true, Ordering::SeqCst);
        }
    }
    if !consumed_by_recorder {
        recycle_bgra(buffers, processed);
    }
}

impl Backend {
    pub fn new(ring: Arc<FrameRing>) -> Arc<Self> {
        Arc::new(Self {
            ring,
            subscribers: Arc::new(Mutex::new(Vec::new())),
            connection_seq: AtomicU64::new(1),
            camera: Mutex::new(None),
            next_shot: AtomicU32::new(1),
            stock: crate::stock::StockDetector::new(),
        })
    }

    pub fn ring_path(&self) -> &str {
        self.ring.path()
    }

    pub fn serve(self: &Arc<Self>, listener: UnixListener) {
        let backend = self.clone();
        thread::Builder::new()
            .name("duxcamera-ipc".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { break };
                    let Ok(writer_stream) = stream.try_clone() else {
                        continue;
                    };
                    let writer = Arc::new(Mutex::new(writer_stream));
                    let id = backend
                        .connection_seq
                        .fetch_add(1, Ordering::Relaxed);
                    backend
                        .subscribers
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .push((id, writer.clone()));
                    let backend_conn = backend.clone();
                    let writer_conn = writer.clone();
                    thread::spawn(move || {
                        backend_conn.handle_connection(stream, writer_conn, id);
                    });
                }
            })
            .expect("spawn IPC accept thread");
    }

    fn handle_connection(
        &self,
        stream: UnixStream,
        writer: Arc<Mutex<UnixStream>>,
        id: u64,
    ) {
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => break,
            }
            if line.trim().is_empty() {
                continue;
            }
            let response = match serde_json::from_str::<Value>(&line) {
                Ok(request) => {
                    let req_id = request.get("id").cloned().unwrap_or(Value::Null);
                    let method = request
                        .get("method")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let params = request.get("params").cloned().unwrap_or(Value::Null);
                    match self.dispatch(method, &params) {
                        Ok(result) => json!({"id": req_id, "result": result}),
                        Err(error) => json!({"id": req_id, "error": error}),
                    }
                }
                Err(error) => json!({"id": null, "error": format!("invalid JSON: {error}")}),
            };
            write_json_line(&writer, &response);
        }
        self.subscribers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|(conn_id, _)| *conn_id != id);
    }

    fn dispatch(&self, method: &str, params: &Value) -> Result<Value, String> {
        match method {
            "version" => Ok(json!({
                "version": env!("CARGO_PKG_VERSION"),
                "protocol": 1,
                "backend": "rust",
            })),
            "subscribe" => Ok(json!({"ok": true})),
            "camera.list" => {
                let cameras = braun_client::cameras()?;
                serde_json::to_value(cameras).map_err(|e| e.to_string())
            }
            "camera.open" => {
                let id = param_str(params, "id").ok_or_else(|| "missing camera id".to_string())?;
                let mirror_front = params
                    .get("mirror_front")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let info = self.open_camera(&id, mirror_front)?;
                Ok(json!({
                    "id": info.id,
                    "sensor_width": info.width,
                    "sensor_height": info.height,
                    "lens": info.lens,
                    "facing": info.facing,
                    "mirrored": info.facing == "front",
                    "frame_ring": info.ring,
                }))
            }
            "camera.close" => {
                self.close_camera()?;
                Ok(json!({"ok": true}))
            }
            "camera.focus" => {
                let x = param_f32(params, "x").ok_or_else(|| "missing x".to_string())?;
                let y = param_f32(params, "y").ok_or_else(|| "missing y".to_string())?;
                let (x, y) = normalize_focus_roi(x, y);
                let (lens, front, mirror_front) = {
                    let guard = self.camera.lock().unwrap_or_else(|p| p.into_inner());
                    let Some(active) = guard.as_ref() else {
                        return Err("no camera is open".into());
                    };
                    (
                        active.lens.load(Ordering::Relaxed),
                        active.front,
                        active.mirror_front.load(Ordering::Relaxed),
                    )
                };
                if !lens {
                    return Ok(focus_result(false, x, y));
                }
                // Braun Focus is in its rendered preview coordinates. When
                // mirrorFront=false the UI frame is horizontally flipped.
                let braun_x = if front && !mirror_front { 1.0 - x } else { x };
                self.send_request(&Request::Focus(braun_x, y), &[])?;
                Ok(focus_result(true, x, y))
            }
            "camera.mirror" => {
                let mirror_front = params
                    .get("mirror_front")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let guard = self.camera.lock().unwrap_or_else(|p| p.into_inner());
                let Some(active) = guard.as_ref() else {
                    return Err("no camera is open".into());
                };
                active
                    .mirror_front
                    .store(mirror_front, Ordering::Relaxed);
                Ok(json!({
                    "ok": true,
                    "mirror_front": mirror_front,
                    "front": active.front,
                }))
            }
            "camera.zoom" => {
                let zoom = param_f32(params, "zoom").unwrap_or(1.0).max(1.0);
                self.send_request(&Request::Zoom(zoom), &[])?;
                Ok(json!({"ok": true, "zoom": zoom}))
            }
            "camera.controls" => {
                let manual = params
                    .get("manual")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let ev = param_f32(params, "ev").unwrap_or(0.0).clamp(-3.0, 3.0);
                let exposure_us = param_f32(params, "exposure_us").unwrap_or(0.0).max(0.0);
                let gain = param_f32(params, "gain").unwrap_or(0.0).max(0.0);
                let wb_ct = param_f32(params, "wb_ct").unwrap_or(0.0).max(0.0);
                let shoot_mode = parse_shoot_mode(params).unwrap_or(0);
                let controls = crate::braun_proto::Controls {
                    manual,
                    ev,
                    exposure_us,
                    gain,
                    wb_ct,
                    shoot_mode,
                };
                {
                    let guard = self.camera.lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(active) = guard.as_ref() {
                        *active.controls.lock().unwrap_or_else(|p| p.into_inner()) = controls;
                    }
                }
                self.send_request(&Request::Controls(controls), &[])?;
                Ok(json!({
                    "ok": true,
                    "manual": manual,
                    "ev": ev,
                    "exposure_us": exposure_us,
                    "gain": gain,
                    "wb_ct": wb_ct,
                    "shoot_mode": shoot_mode,
                }))
            }
            "camera.shoot" => self.shoot(params),
            "camera.effects" => {
                let guard = self.camera.lock().unwrap_or_else(|p| p.into_inner());
                let Some(active) = guard.as_ref() else {
                    return Err("no camera is open".into());
                };
                let current = active
                    .effects
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                let next = parse_live_effects(params, &current);
                *active.effects.lock().unwrap_or_else(|p| p.into_inner()) = next.clone();
                let (bst_ok, bst_note) = crate::stock::bst_available();
                Ok(json!({
                    "ok": true,
                    "stock_filter": next.stock_filter,
                    "filter_strength": next.filter_strength,
                    "bokeh": next.bokeh,
                    "beauty": next.beauty.is_some(),
                    "denoise": next.denoise,
                    "bst_available": bst_ok,
                    "note": bst_note,
                }))
            }
            "recording.start" => self.recording_start(params),
            "recording.stop" => self.recording_stop(),
            "algo.status" => {
                let (loaded, note) = self.stock.available();
                let (bst_available, bst_note) = crate::stock::bst_available();
                Ok(json!({
                    "beauty_preview": "stock Meishe (clean-room fallback)",
                    "stock_libraries": {
                        "loaded": loaded,
                        "direct_load_probed": true,
                        "hdr_engine": "arcsoft-hdrd",
                        "wired": loaded,
                        "note": note,
                    },
                    "bst": {
                        "available": bst_available,
                        "engines": ["scene", "bokeh", "filter", "faces"],
                        "photo_scope": "still_filter_and_bokeh",
                        "preview_scope": "live_filter_and_bokeh",
                        "video_scope": "live_filter_and_bokeh",
                        "note": bst_note,
                    },
                }))
            }
            "algo.detect_hdr" => {
                let (width, height, bgra) = self.ring.snapshot_scaled(800)?;
                let mut result = self.stock.detect_hdr(width, height, &bgra)?;
                if let Some(obj) = result.as_object_mut() {
                    obj.insert("engine".into(), json!("arcsoft-hdrd"));
                    obj.insert("frame_width".into(), json!(width));
                    obj.insert("frame_height".into(), json!(height));
                    obj.insert("mojito".into(), crate::mojito::hdrd_params(false));
                }
                Ok(result)
            }
            "algo.detect_scene" => {
                let (width, height, bgra) = self.ring.snapshot_scaled(800)?;
                let mut result = crate::stock::bst_scene_bgra(width, height, &bgra)?;
                if let Some(obj) = result.as_object_mut() {
                    obj.insert("frame_width".into(), json!(width));
                    obj.insert("frame_height".into(), json!(height));
                }
                Ok(result)
            }
            "algo.mojito" => {
                let hdr_class = params
                    .get("hdr_class")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let hdr_score = param_f32(params, "hdr_score").unwrap_or(0.0) as f64;
                let scene_id = params
                    .get("scene_id")
                    .and_then(Value::as_i64)
                    .unwrap_or(-1);
                let iso = param_f32(params, "iso").unwrap_or(800.0);
                let front = params
                    .get("front")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                Ok(crate::mojito::decision(hdr_class, hdr_score, scene_id, iso, front))
            }
            "algo.detect_faces" => {
                let (width, height, bgra) = self.ring.snapshot_scaled(800)?;
                crate::stock::bst_detect_faces_bgra(width, height, &bgra)
            }
            "ui.show" => Ok(json!({"ok": true})),
            "ui.quit" => {
                // The QML side calls Qt.quit() after this response. Never
                // call process::exit() from a backend thread while the Qt
                // render thread is still alive: it bypasses QCoreApplication
                // teardown and crashes the Quickshell runtime on exit.
                if let Err(error) = self.close_camera() {
                    eprintln!("duxcamera: close camera on quit: {error}");
                }
                Ok(json!({"ok": true}))
            }
            other => Err(format!("unknown method: {other}")),
        }
    }

    fn open_camera(&self, id: &str, mirror_front: bool) -> Result<OpenedInfo, String> {
        self.close_camera()?;
        let facing = braun_client::cameras()
            .ok()
            .and_then(|list| list.into_iter().find(|camera| camera.id == id))
            .map(|camera| camera.facing)
            .unwrap_or_default();
        let front = facing == "front";
        let session = braun_client::open_camera(id)?;
        let dup_fd = unsafe { libc::dup(session.raw_fd()) };
        if dup_fd < 0 {
            return Err(format!("dup Braun socket: {}", std::io::Error::last_os_error()));
        }
        let send_socket = Arc::new(unsafe { OwnedFd::from_raw_fd(dup_fd) });
        let stop = Arc::new(AtomicBool::new(false));
        let preview = Arc::new(Mutex::new(PreviewState::default()));
        let effects = Arc::new(Mutex::new(LiveEffects {
            filter_strength: 10,
            ..LiveEffects::default()
        }));
        let shot_jobs = Arc::new(Mutex::new(HashMap::new()));
        let recorder = Arc::new(Mutex::new(None::<Recorder>));
        let lens_state = Arc::new(AtomicBool::new(false));
        let mirror_state = Arc::new(AtomicBool::new(mirror_front));
        let subscribers = self.subscribers.clone();
        let ring = self.ring.clone();
        let (opened_tx, opened_rx) = mpsc::channel::<Result<OpenedInfo, String>>();
        self.ring.reset();
        let id_owned = id.to_string();
        let camera_id_for_thread = id_owned.clone();
        let preview_thread = preview.clone();
        let effects_thread = effects.clone();
        let shots_thread = shot_jobs.clone();
        let recorder_thread = recorder.clone();
        let lens_thread = lens_state.clone();
        let mirror_thread = mirror_state.clone();
        let stop_thread = stop.clone();
        let join = thread::Builder::new()
            .name(format!("braun-{id}"))
            .spawn(move || {
                let result = camera_thread(
                    camera_id_for_thread,
                    session,
                    stop_thread,
                    subscribers,
                    ring,
                    preview_thread,
                    effects_thread,
                    shots_thread,
                    recorder_thread,
                    lens_thread,
                    facing.clone(),
                    mirror_thread,
                    opened_tx,
                );
                let _ = result;
            })
            .map_err(|e| format!("spawn camera thread: {e}"))?;
        let active = ActiveCamera {
            id: id_owned,
            send_socket,
            stop,
            join,
            preview,
            effects,
            shot_jobs,
            recorder,
            lens: lens_state,
            front,
            mirror_front: mirror_state,
            controls: Mutex::new(crate::braun_proto::Controls::default()),
        };
        *self.camera.lock().unwrap_or_else(|p| p.into_inner()) = Some(active);
        match opened_rx.recv_timeout(Duration::from_secs(8)) {
            Ok(Ok(info)) => Ok(info),
            Ok(Err(error)) => {
                let _ = self.close_camera();
                Err(error)
            }
            Err(_) => {
                let _ = self.close_camera();
                Err("timed out opening camera".into())
            }
        }
    }

    fn close_camera(&self) -> Result<(), String> {
        let active = {
            let mut guard = self.camera.lock().unwrap_or_else(|p| p.into_inner());
            guard.take()
        };
        let Some(active) = active else {
            return Ok(());
        };
        active.stop.store(true, Ordering::SeqCst);
        let _ = braun_proto::send(
            active.send_socket.as_raw_fd(),
            &Request::Close.encode(),
            &[],
        );
        if let Some(rec) = active
            .recorder
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            let dropped = rec.dropped_frames();
            let effects_snapshot = active
                .effects
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            match rec.stop() {
                Ok(summary) => {
                    emit_to(
                        &self.subscribers,
                        "recording.saved",
                        recording_json(&summary, dropped, Some(&effects_snapshot)),
                    );
                }
                Err(error) => {
                    emit_to(
                        &self.subscribers,
                        "recording.failed",
                        json!({"error": error}),
                    );
                }
            }
        }
        let _ = active.join.join();
        Ok(())
    }

    fn send_request(&self, request: &Request, fds: &[i32]) -> Result<(), String> {
        let guard = self.camera.lock().unwrap_or_else(|p| p.into_inner());
        let Some(active) = guard.as_ref() else {
            return Err("no camera is open".into());
        };
        braun_proto::send(active.send_socket.as_raw_fd(), &request.encode(), fds)
            .map_err(|e| format!("send Braun request: {e}"))
    }

    fn shoot(&self, params: &Value) -> Result<Value, String> {
        let guard = self.camera.lock().unwrap_or_else(|p| p.into_inner());
        let Some(active) = guard.as_ref() else {
            return Err("no camera is open".into());
        };
        let path = match param_str(params, "path") {
            Some(path) if !path.is_empty() => PathBuf::from(path),
            _ => default_photo_path(),
        };
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("create {}: {e}", parent.display()))?;
            }
        }
        let file = File::create(&path).map_err(|e| format!("create {}: {e}", path.display()))?;
        let shot = self.next_shot.fetch_add(1, Ordering::Relaxed);
        let beauty = params.get("beauty").and_then(BeautySettings::from_json);
        let beauty_baked = beauty.is_some();
        let bokeh = params
            .get("bokeh")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let stock_filter = params
            .get("stock_filter")
            .and_then(Value::as_i64)
            .filter(|value| *value >= 0)
            .map(|value| value.min(7) as u32);
        let filter_strength = param_usize(params, "filter_strength")
            .unwrap_or(10)
            .min(100) as u32;
        active
            .shot_jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(
                shot,
                ShotJob {
                    path: path.clone(),
                    beauty,
                    bokeh,
                    stock_filter,
                    filter_strength,
                    flip_horizontal: active.front
                        && !active.mirror_front.load(Ordering::Relaxed),
                },
            );
        let shoot_mode = parse_shoot_mode(params);
        let controls = {
            let mut current = active.controls.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(mode) = shoot_mode {
                current.shoot_mode = mode;
            }
            *current
        };
        if shoot_mode.is_some() {
            braun_proto::send(
                active.send_socket.as_raw_fd(),
                &Request::Controls(controls).encode(),
                &[],
            )
            .map_err(|e| format!("send Controls: {e}"))?;
        }
        braun_proto::send(
            active.send_socket.as_raw_fd(),
            &Request::Shoot(shot, None).encode(),
            &[file.as_raw_fd()],
        )
        .map_err(|e| format!("send Shoot: {e}"))?;
        drop(file);
        Ok(json!({
            "shot": shot,
            "path": path.to_string_lossy(),
            "beauty": beauty_baked,
            "bokeh": bokeh,
            "stock_filter": stock_filter,
        }))
    }

    fn recording_start(&self, params: &Value) -> Result<Value, String> {
        let guard = self.camera.lock().unwrap_or_else(|p| p.into_inner());
        let Some(active) = guard.as_ref() else {
            return Err("no camera is open".into());
        };
        if active
            .recorder
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
        {
            return Err("recording already in progress".into());
        }
        let preview = active
            .preview
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if !preview.ready || preview.width == 0 || preview.height == 0 {
            return Err("preview is not ready yet".into());
        }
        let codec = param_str(params, "codec")
            .and_then(|value| Codec::parse(&value))
            .unwrap_or(Codec::H264);
        let fps = param_usize(params, "fps").unwrap_or(30).clamp(1, 120);
        let bitrate = param_usize(params, "bitrate").unwrap_or(8_000_000);
        let gop = param_usize(params, "gop").unwrap_or(fps * 2);
        let audio = params
            .get("audio")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let beauty = params.get("beauty").and_then(BeautySettings::from_json);
        let beauty_active = beauty.is_some();
        let current_effects = active
            .effects
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let effects = parse_live_effects(params, &current_effects);
        *active.effects.lock().unwrap_or_else(|p| p.into_inner()) = effects.clone();
        let path = match param_str(params, "path") {
            Some(path) if !path.is_empty() => PathBuf::from(path),
            _ => default_video_path(),
        };
        // Beauty is already applied in the live preview/video pipeline
        // (LiveEffects); keep the Recorder hook empty to avoid baking twice.
        let _ = beauty;
        let recorder = Recorder::start(path.clone(), codec, fps, bitrate, gop, audio, None);
        let path_string = recorder.path.clone();
        let rec_codec = recorder.codec.as_str().to_string();
        *active.recorder.lock().unwrap_or_else(|p| p.into_inner()) = Some(recorder);
        let data = json!({
            "path": path_string,
            "codec": rec_codec,
            "fps": fps,
            "bitrate": bitrate,
            "gop": gop,
            "width": preview.width & !1,
            "height": preview.height & !1,
            "device": crate::recorder::encoder_device(),
            "audio": audio,
            "beauty": beauty_active,
            "stock_filter": effects.stock_filter,
            "bokeh": effects.bokeh,
        });
        emit_to(&self.subscribers, "recording.started", data.clone());
        Ok(data)
    }

    fn recording_stop(&self) -> Result<Value, String> {
        let guard = self.camera.lock().unwrap_or_else(|p| p.into_inner());
        let Some(active) = guard.as_ref() else {
            return Err("no camera is open".into());
        };
        let recorder = active
            .recorder
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        let Some(recorder) = recorder else {
            return Err("no recording in progress".into());
        };
        let dropped = recorder.dropped_frames();
        let effects_snapshot = active
            .effects
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        match recorder.stop() {
            Ok(mut summary) => {
                if effects_snapshot.beauty.is_some() {
                    summary.beauty_baked = true;
                }
                let result = recording_json(&summary, dropped, Some(&effects_snapshot));
                emit_to(&self.subscribers, "recording.saved", result.clone());
                Ok(result)
            }
            Err(error) => {
                emit_to(
                    &self.subscribers,
                    "recording.failed",
                    json!({"error": error}),
                );
                Err(error)
            }
        }
    }
}

fn parse_shoot_mode(params: &Value) -> Option<u8> {
    if let Some(mode) = params.get("shoot_mode") {
        if let Some(text) = mode.as_str() {
            return match text.to_ascii_lowercase().as_str() {
                "hdr" => Some(1),
                "night" => Some(2),
                "auto" => Some(0),
                _ => None,
            };
        }
        return mode.as_i64().map(|value| value.clamp(0, 2) as u8);
    }
    if params.get("night").and_then(Value::as_bool) == Some(true) {
        return Some(2);
    }
    if params.get("hdr").and_then(Value::as_bool) == Some(true) {
        return Some(1);
    }
    None
}

/// Focus requests carry a normalized point of the preview (0..1 across and
/// down), like Braun's `Focus(x, y)`. Clamp mis-mapped taps instead of
/// sending out-of-range coordinates to the scan ROI.
fn normalize_focus_roi(x: f32, y: f32) -> (f32, f32) {
    (
        if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.5 },
        if y.is_finite() { y.clamp(0.0, 1.0) } else { 0.5 },
    )
}

/// Braun has no completion reply for a contrast sweep; the backend only
/// reports whether the request was forwarded to a lens camera or the
/// camera is fixed-focus. The UI shows a scan state for `lens: true` and
/// never claims a successful lock.
fn focus_result(lens: bool, x: f32, y: f32) -> Value {
    json!({
        "ok": true,
        "lens": lens,
        "fixed_focus": !lens,
        "x": x,
        "y": y,
    })
}

fn parse_live_effects(params: &Value, current: &LiveEffects) -> LiveEffects {
    let stock_filter = match params.get("stock_filter") {
        Some(value) => value
            .as_i64()
            .filter(|number| *number >= 0)
            .map(|number| number.min(7) as u32),
        None => current.stock_filter,
    };
    let filter_strength = params
        .get("filter_strength")
        .and_then(Value::as_u64)
        .map(|value| value.clamp(1, 100) as u32)
        .unwrap_or_else(|| current.filter_strength.clamp(1, 100));
    let bokeh = params
        .get("bokeh")
        .and_then(Value::as_bool)
        .unwrap_or(current.bokeh);
    let beauty = match params.get("beauty") {
        Some(value) => BeautySettings::from_json(value),
        None => current.beauty.clone(),
    };
    let denoise = params
        .get("denoise")
        .and_then(Value::as_bool)
        .unwrap_or(current.denoise);
    LiveEffects {
        stock_filter,
        filter_strength: if filter_strength == 0 { 10 } else { filter_strength },
        bokeh,
        beauty,
        denoise,
    }
}

fn recording_json(
    summary: &crate::mp4::Mp4Summary,
    dropped: u64,
    effects: Option<&LiveEffects>,
) -> Value {
    json!({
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
        "stock_filter": effects.and_then(|e| e.stock_filter),
        "bokeh": effects.map(|e| e.bokeh).unwrap_or(false),
    })
}

fn camera_thread(
    id: String,
    mut session: BraunSession,
    stop: Arc<AtomicBool>,
    subscribers: Subscribers,
    ring: Arc<FrameRing>,
    preview: Arc<Mutex<PreviewState>>,
    effects: Arc<Mutex<LiveEffects>>,
    shot_jobs: Arc<Mutex<HashMap<u32, ShotJob>>>,
    recorder: Arc<Mutex<Option<Recorder>>>,
    lens: Arc<AtomicBool>,
    facing: String,
    mirror_front: Arc<AtomicBool>,
    opened_tx: mpsc::Sender<Result<OpenedInfo, String>>,
) {
    let front = facing == "front";
    let mut opened = false;
    let mut result_sent = false;
    let pending: EffectQueue = Arc::new((Mutex::new(None), std::sync::Condvar::new()));
    let live_stock = Arc::new(Mutex::new(LiveStockProcessor::new()));
    let effect_buffers: EffectBuffers = Arc::new(Mutex::new(Vec::new()));
    let effect_join = {
        let pending = pending.clone();
        let stop_effect = stop.clone();
        let ring = ring.clone();
        let preview = preview.clone();
        let subscribers = subscribers.clone();
        let effects = effects.clone();
        let recorder = recorder.clone();
        let mirror_front = mirror_front.clone();
        let live_stock = live_stock.clone();
        let effect_buffers = effect_buffers.clone();
        thread::Builder::new()
            .name("duxcamera-preview-effect".into())
            .spawn(move || {
                loop {
                    let job = {
                        let (lock, cv) = &*pending;
                        let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
                        loop {
                            if let Some(job) = guard.take() {
                                break Some(job);
                            }
                            if stop_effect.load(Ordering::SeqCst) {
                                break None;
                            }
                            let (next, _) = cv
                                .wait_timeout(guard, Duration::from_millis(50))
                                .unwrap_or_else(|p| p.into_inner());
                            guard = next;
                        }
                    };
                    let Some(job) = job else {
                        break;
                    };
                    let mut stock = live_stock.lock().unwrap_or_else(|p| p.into_inner());
                    process_effect_frame(
                        job,
                        &ring,
                        &preview,
                        &subscribers,
                        &effects,
                        &recorder,
                        front,
                        &mirror_front,
                        &mut stock,
                        &effect_buffers,
                        &stop_effect,
                    );
                }
            })
            .ok()
    };
    let mut newest: Option<(u32, u32, u32, u64)> = None;
    'outer: loop {
        if stop.load(Ordering::SeqCst) {
            if !result_sent {
                let _ = opened_tx.send(Err("camera open cancelled".into()));
            }
            break;
        }
        // Drain every reply already queued. Only the newest frame is kept;
        // older hardware slots are released immediately so Braun can refill
        // them instead of building a FIFO latency backlog.
        let mut read_any = false;
        'inner: loop {
            match session.next(false) {
                Ok(Some(reply)) => {
                    read_any = true;
                    match reply {
                        Reply::Frame {
                            slot,
                            width,
                            height,
                            sequence,
                        } if opened => {
                            if let Some((old_slot, _, _, _)) =
                                newest.replace((slot, width, height, sequence))
                            {
                                let _ = session.send(&Request::Release(old_slot), &[]);
                            }
                        }
                        Reply::Frame { slot, .. } => {
                            let _ = session.send(&Request::Release(slot), &[]);
                        }
                        Reply::Opened {
                            width,
                            height,
                            lens: lens_available,
                            ..
                        } if !opened => {
                            opened = true;
                            result_sent = true;
                            lens.store(lens_available, Ordering::Relaxed);
                            let info = OpenedInfo {
                                id: id.clone(),
                                width,
                                height,
                                lens: lens_available,
                                facing: facing.clone(),
                                ring: ring.path().to_string(),
                            };
                            let _ = opened_tx.send(Ok(info));
                            emit_to(
                                &subscribers,
                                "camera.opened",
                                json!({
                                    "id": id,
                                    "width": width,
                                    "height": height,
                                    "lens": lens_available,
                                    "facing": facing,
                                    "mirror_front": mirror_front.load(Ordering::Relaxed),
                                    "frame_ring": ring.path(),
                                }),
                            );
                        }
                        Reply::Failed(0, error) if !opened => {
                            result_sent = true;
                            let _ = opened_tx.send(Err(error));
                            stop.store(true, Ordering::SeqCst);
                            break 'outer;
                        }
                        _ if !opened => {}
                        other => {
                            if !handle_reply(
                                &mut session,
                                other,
                                &stop,
                                &subscribers,
                                &shot_jobs,
                            ) {
                                break 'outer;
                            }
                        }
                    }
                }
                Ok(None) => break 'inner,
                Err(error) => {
                    if !result_sent {
                        let _ = opened_tx.send(Err(error.to_string()));
                    } else {
                        emit_to(
                            &subscribers,
                            "camera.failed",
                            json!({"id": id, "error": error.to_string()}),
                        );
                    }
                    stop.store(true, Ordering::SeqCst);
                    break 'outer;
                }
            }
        }
        if let Some((slot, width, height, _sequence)) = newest.take() {
            let Some(frame) = session.frame(slot, width, height) else {
                let _ = session.send(&Request::Release(slot), &[]);
                if !read_any {
                    let _ = session.poll(30);
                }
                continue;
            };
            let effects_active = effects
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .active();
            let unmirror = front && !mirror_front.load(Ordering::Relaxed);
            if effects_active || unmirror {
                let bgra = acquire_bgra(&effect_buffers, frame);
                let _ = session.send(&Request::Release(slot), &[]);
                let (lock, cv) = &*pending;
                let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(old) = guard.take() {
                    recycle_bgra(&effect_buffers, old.bgra);
                }
                *guard = Some(PendingFrame {
                    width,
                    height,
                    bgra,
                });
                drop(guard);
                cv.notify_one();
            } else {
                live_stock
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .stop_beauty();
                let recording = recorder
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .is_some();
                let publish = ring.publish(width, height, frame);
                match publish {
                    Ok(seq) => {
                        mark_preview_ready(
                            &preview,
                            &subscribers,
                            &ring,
                            width,
                            height,
                            seq,
                        );
                        if recording {
                            if let Some(rec) = recorder
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .as_ref()
                            {
                                rec.try_push_slice(width as usize, height as usize, frame);
                            }
                        }
                        let _ = session.send(&Request::Release(slot), &[]);
                    }
                    Err(error) => {
                        let _ = session.send(&Request::Release(slot), &[]);
                        emit_to(
                            &subscribers,
                            "camera.failed",
                            json!({"id": "", "error": format!("frame publish: {error}")}),
                        );
                        stop.store(true, Ordering::SeqCst);
                        break;
                    }
                }
            }
        }
        if !read_any {
            let _ = session.poll(30);
        }
    }
    stop.store(true, Ordering::SeqCst);
    {
        let (lock, cv) = &*pending;
        lock.lock().unwrap_or_else(|p| p.into_inner()).take();
        cv.notify_all();
    }
    if let Some(join) = effect_join {
        let _ = join.join();
    }
    emit_to(&subscribers, "camera.closed", json!({"id": id}));
}

#[allow(clippy::too_many_arguments)]
fn handle_reply(
    session: &mut BraunSession,
    reply: Reply,
    stop: &AtomicBool,
    subscribers: &Subscribers,
    shot_jobs: &Mutex<HashMap<u32, ShotJob>>,
) -> bool {
    match reply {
        Reply::Opened { .. } => true,
        Reply::Frame { slot, .. } => {
            let _ = session.send(&Request::Release(slot), &[]);
            true
        }
        Reply::Captured(shot) => {
            emit_to(subscribers, "photo.captured", json!({"shot": shot}));
            true
        }
        Reply::Focused { x, y, position } => {
            emit_to(
                subscribers,
                "camera.focus.done",
                json!({"x": x, "y": y, "position": position}),
            );
            true
        }
        Reply::Saved(shot) => {
            let job = shot_jobs
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&shot);
            let Some(job) = job else {
                emit_to(
                    subscribers,
                    "photo.saved",
                    json!({"shot": shot, "path": "", "beauty": false}),
                );
                return true;
            };
            let ShotJob {
                path,
                beauty,
                bokeh,
                stock_filter,
                filter_strength,
                flip_horizontal,
            } = job;
            let path_string = path.to_string_lossy().into_owned();
            let beauty_baked = beauty.is_some();
            let subs = subscribers.clone();
            let join = thread::Builder::new()
                .name("duxcamera-photo-beauty".into())
                .spawn(move || {
                    if flip_horizontal {
                        if let Err(error) = crate::beauty::flip_jpeg_file(&path_string) {
                            emit_to(
                                &subs,
                                "photo.failed",
                                json!({"shot": shot, "error": error}),
                            );
                            return;
                        }
                    }
                    if let Some(settings) = beauty.as_ref() {
                        let mut applied = false;
                        // Natural front/photo beauty uses stock Meishe in
                        // memory (no temp files) when libs/assets are ready;
                        // warm/zrdy looks and unavailable stock libs fall back
                        // to the clean-room shader bake.
                        if settings.filter_mode == 0
                            && crate::meishe::MeisheClient::available()
                        {
                            match std::fs::read(&path_string) {
                                Ok(bytes) => {
                                    let client = crate::meishe::MeisheClient::new();
                                    match client.process_jpeg(
                                        &bytes,
                                        settings.smooth,
                                        settings.whiten,
                                        settings.rosy,
                                        settings.warp(),
                                    ) {
                                        Ok(out) => match std::fs::write(&path_string, out) {
                                            Ok(()) => applied = true,
                                            Err(error) => eprintln!(
                                                "duxcamera photo stock Meishe write failed: {error}"
                                            ),
                                        },
                                        Err(error) => eprintln!(
                                            "duxcamera photo stock Meishe beauty failed: {error}"
                                        ),
                                    }
                                    client.stop();
                                }
                                Err(error) => eprintln!(
                                    "duxcamera photo stock Meishe read failed: {error}"
                                ),
                            }
                        }
                        let needs_warp_fallback = !applied;
                        if !applied {
                            if let Err(error) = settings.apply_jpeg_file(&path_string) {
                                emit_to(
                                    &subs,
                                    "photo.failed",
                                    json!({"shot": shot, "error": error}),
                                );
                                return;
                            }
                            applied = true;
                        }
                        if needs_warp_fallback
                            && (settings.eye_size > 0.001
                                || settings.face_width > 0.001
                                || settings.hairline > 0.001
                                || settings.forehead > 0.001
                                || settings.jaw > 0.001
                                || settings.matte > 0.001)
                        {
                            match std::fs::read(&path_string) {
                                Ok(mut bytes) => {
                                    if let Err(error) = crate::face_track::warp_jpeg(
                                        &mut bytes,
                                        settings.eye_size,
                                        settings.face_width,
                                        settings.hairline,
                                        settings.forehead,
                                        settings.jaw,
                                        settings.matte,
                                    ) {
                                        emit_to(
                                            &subs,
                                            "photo.failed",
                                            json!({"shot": shot, "error": error.to_string()}),
                                        );
                                        return;
                                    }
                                    if let Err(error) = std::fs::write(&path_string, bytes) {
                                        emit_to(
                                            &subs,
                                            "photo.failed",
                                            json!({"shot": shot, "error": error.to_string()}),
                                        );
                                        return;
                                    }
                                }
                                Err(error) => {
                                    emit_to(
                                        &subs,
                                        "photo.failed",
                                        json!({"shot": shot, "error": error.to_string()}),
                                    );
                                    return;
                                }
                            }
                        }
                    }
                    let stock_outcome = if bokeh || stock_filter.is_some() {
                        crate::stock::process_photo_stock(
                            Path::new(&path_string),
                            bokeh,
                            stock_filter,
                            filter_strength,
                        )
                    } else {
                        crate::stock::StockPhotoOutcome::default()
                    };
                    emit_to(
                        &subs,
                        "photo.saved",
                        json!({
                            "shot": shot,
                            "path": path_string,
                            "beauty": beauty_baked,
                            "bokeh": stock_outcome.bokeh_applied,
                            "bokeh_face": stock_outcome.bokeh_face_found,
                            "stock_filter": stock_filter,
                            "stock_filter_applied": stock_outcome.filter_applied,
                            "warnings": stock_outcome.errors,
                        }),
                    );
                    notify_gallery(PathBuf::from(&path_string));
                });
            if join.is_err() {
                emit_to(
                    subscribers,
                    "photo.failed",
                    json!({"shot": shot, "error": "spawn beauty worker failed"}),
                );
            }
            true
        }
        Reply::Failed(shot, error) => {
            if shot == 0 {
                emit_to(
                    subscribers,
                    "camera.failed",
                    json!({"id": "", "error": error}),
                );
                stop.store(true, Ordering::SeqCst);
                false
            } else {
                shot_jobs
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&shot);
                emit_to(
                    subscribers,
                    "photo.failed",
                    json!({"shot": shot, "error": error}),
                );
                true
            }
        }
    }
}

fn notify_gallery(path: PathBuf) {
    thread::spawn(move || {
        // Dux Gallery rescans when it is already running. If it is not,
        // Pictures/DuxCamera will be picked up on the next start/scan.
        let _ = path;
        if let Ok(mut child) = std::process::Command::new("dgallery")
            .args(["ipc", "library.scan"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            let _ = child.wait();
        }
    });
}

fn flip_bgra_horizontal(buf: &mut [u8], width: usize, height: usize) {
    if width < 2 || height == 0 || buf.len() < width * height * 4 {
        return;
    }
    let stride = width * 4;
    for y in 0..height {
        let row = &mut buf[y * stride..(y + 1) * stride];
        for x in 0..width / 2 {
            let left = x * 4;
            let right = (width - 1 - x) * 4;
            for c in 0..4 {
                row.swap(left + c, right + c);
            }
        }
    }
}

fn emit_to(subscribers: &Subscribers, event: &str, data: Value) {
    let line = match serde_json::to_string(&json!({"event": event, "data": data})) {
        Ok(line) => line + "\n",
        Err(_) => return,
    };
    let targets: Vec<Arc<Mutex<UnixStream>>> = subscribers
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .map(|(_, stream)| stream.clone())
        .collect();
    for stream in targets {
        let mut guard = stream.lock().unwrap_or_else(|p| p.into_inner());
        let _ = guard.write_all(line.as_bytes());
        let _ = guard.flush();
    }
}

fn write_json_line(stream: &Arc<Mutex<UnixStream>>, value: &Value) {
    if let Ok(mut line) = serde_json::to_string(value) {
        line.push('\n');
        let mut guard = stream.lock().unwrap_or_else(|p| p.into_inner());
        let _ = guard.write_all(line.as_bytes());
        let _ = guard.flush();
    }
}

fn param_str(params: &Value, key: &str) -> Option<String> {
    params.get(key).and_then(Value::as_str).map(str::to_string)
}

fn param_f32(params: &Value, key: &str) -> Option<f32> {
    params.get(key).and_then(Value::as_f64).map(|v| v as f32)
}

fn param_usize(params: &Value, key: &str) -> Option<usize> {
    params
        .get(key)
        .and_then(|value| value.as_u64())
        .map(|v| v as usize)
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/home/kidult226"))
}

fn pictures_dir() -> PathBuf {
    match std::env::var_os("XDG_PICTURES_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => home_dir().join("Pictures"),
    }
}

fn videos_dir() -> PathBuf {
    match std::env::var_os("XDG_VIDEOS_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => home_dir().join("Videos"),
    }
}

fn unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn default_photo_path() -> PathBuf {
    pictures_dir()
        .join("DuxCamera")
        .join(format!("IMG_{}.jpg", unix_timestamp()))
}

pub fn default_video_path() -> PathBuf {
    videos_dir()
        .join("DuxCamera")
        .join(format!("VID_{}.mp4", unix_timestamp()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_roi_is_clamped_normalized() {
        assert_eq!(normalize_focus_roi(0.25, 0.75), (0.25, 0.75));
        assert_eq!(normalize_focus_roi(-2.0, 3.0), (0.0, 1.0));
        assert_eq!(normalize_focus_roi(f32::NAN, f32::INFINITY), (0.5, 0.5));
    }

    #[test]
    fn fixed_focus_is_only_reported_without_a_lens() {
        let fixed = focus_result(false, 0.5, 0.5);
        assert_eq!(fixed["fixed_focus"], json!(true));
        assert_eq!(fixed["lens"], json!(false));
        let lens = focus_result(true, 0.25, 0.5);
        assert_eq!(lens["fixed_focus"], json!(false));
        assert_eq!(lens["lens"], json!(true));
        assert_eq!(lens["x"], json!(0.25));
        assert_eq!(lens["y"], json!(0.5));
    }

    #[test]
    fn live_effects_keep_denoise_separate_from_beauty() {
        let current = LiveEffects::default();
        let next = parse_live_effects(
            &json!({
                "denoise": true,
                "beauty": {"enabled": false, "smooth": 45, "whiten": 30, "rosy": 25, "filter": "natural"}
            }),
            &current,
        );
        assert!(next.denoise);
        assert!(next.beauty.is_none(), "disabled beauty must not be applied");
        assert!(next.active(), "denoise alone stays active");
    }
}
