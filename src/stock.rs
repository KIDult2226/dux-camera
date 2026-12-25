//! Persistent helper process that runs the stock ArcSoft HDR detector
//! (`libarcsoft_hdr_detection.so`) on request. The helper is launched with
//! the clean-room bionic/version shim in its environment; the proprietary
//! libraries stay in the user's private stock directory and are never
//! packaged or committed.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Mutex, OnceLock};
use std::thread;

use serde_json::{json, Value};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_path(ext: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "duxcamera-stock-{}-{}.{}",
        std::process::id(),
        seq,
        ext
    ))
}

fn run_bst_json(mode: &str, args: &[String], extra_env: &[(&str, &str)]) -> Result<Value, String> {
    let helper = bst_helper_path().ok_or_else(|| "duxcamera-bst helper 未安装".to_string())?;
    let root = StockDetector::root();
    let libs = StockDetector::libs_dir(&root);
    let shims = StockDetector::shims_dir(&root);
    let assets = bst_assets_dir();
    let library_path = format!(
        "{}:{}{}",
        shims.display(),
        libs.display(),
        std::env::var("LD_LIBRARY_PATH")
            .map(|v| format!(":{v}"))
            .unwrap_or_default()
    );
    let preload = format!("{}/liblog.so:/usr/lib/libm.so.6", shims.display());
    let mut command = Command::new(&helper);
    command
        .arg(mode)
        .arg("--lib-dir")
        .arg(&libs)
        .arg("--assets-dir")
        .arg(&assets)
        .args(args)
        .env("LD_LIBRARY_PATH", library_path)
        .env("LD_PRELOAD", preload)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (key, value) in extra_env {
        command.env(key, value);
    }
    let output = command
        .output()
        .map_err(|e| format!("spawn {}: {e}", helper.display()))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("");
    if let Ok(value) = serde_json::from_str::<Value>(line.trim()) {
        return Ok(value);
    }
    Err(format!(
        "duxcamera-bst {mode} 无有效响应（exit {:?}）：{}",
        output.status.code(),
        stdout.trim()
    ))
}

pub fn bst_helper_path() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("DUXCAMERA_BST_HELPER") {
        let path = PathBuf::from(value);
        if path.exists() {
            return Some(path);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("duxcamera-bst");
            if sibling.exists() {
                return Some(sibling);
            }
        }
    }
    let packaged = PathBuf::from("/usr/lib/dux-camera/duxcamera-bst");
    packaged.exists().then_some(packaged)
}

pub fn bst_assets_dir() -> PathBuf {
    if let Some(value) = std::env::var_os("DUXCAMERA_STOCK_ASSETS") {
        if !value.is_empty() {
            return PathBuf::from(value);
        }
    }
    StockDetector::root().join("assets")
}

const BST_LIBS: [&str; 5] = [
    "libBSTFilter.so",
    "libBSTSingleAIBokeh.so",
    "libbst_singlebokeh.so",
    "libBSTDSLR.so",
    "libbst_ai_scene_jni.so",
];

pub fn bst_available() -> (bool, String) {
    let root = StockDetector::root();
    let libs = StockDetector::libs_dir(&root);
    let assets = bst_assets_dir();
    if bst_helper_path().is_none() {
        return (false, "duxcamera-bst helper 未安装".into());
    }
    for name in BST_LIBS {
        if !libs.join(name).is_file() {
            return (false, format!("缺少 BST 库：{}", libs.join(name).display()));
        }
    }
    let required_assets = [
        "bst/filter/bst_filter_config.cfg",
        "bstsinglebokeh/bst_aibokeh.cfg",
        "bstsinglebokeh/BSTAI_still",
        "bstai/control_param_DSLR_test_encode.txt",
        "face.xml",
    ];
    for name in required_assets {
        if !assets.join(name).is_file() {
            return (false, format!("缺少 BST 资源：{}", assets.join(name).display()));
        }
    }
    let shims = StockDetector::shims_dir(&root);
    if !shims.join("liblog.so").is_file() {
        return (false, format!("兼容 shim 未准备：{}", shims.display()));
    }
    (true, "BST AI 场景、单摄虚化、原厂滤镜已接线（预览/拍照/录像）".into())
}

struct SceneWorker {
    child: Child,
    stdin: std::process::ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
}

impl Drop for SceneWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl SceneWorker {
    fn spawn() -> Result<Self, String> {
        let helper = bst_helper_path().ok_or_else(|| "duxcamera-bst helper 未安装".to_string())?;
        let root = StockDetector::root();
        let libs = StockDetector::libs_dir(&root);
        let shims = StockDetector::shims_dir(&root);
        let assets = bst_assets_dir();
        let library_path = format!(
            "{}:{}{}",
            shims.display(),
            libs.display(),
            std::env::var("LD_LIBRARY_PATH")
                .map(|v| format!(":{v}"))
                .unwrap_or_default()
        );
        let preload = format!("{}/liblog.so:/usr/lib/libm.so.6", shims.display());
        let mut child = Command::new(&helper)
            .arg("serve-scene")
            .arg("--lib-dir")
            .arg(&libs)
            .arg("--assets-dir")
            .arg(&assets)
            .arg("--init-entries")
            .arg("safe")
            .env("LD_LIBRARY_PATH", library_path)
            .env("LD_PRELOAD", preload)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn {} serve-scene: {e}", helper.display()))?;
        let stdin = child.stdin.take().ok_or("scene helper stdin unavailable")?;
        let stdout = child.stdout.take().ok_or("scene helper stdout unavailable")?;
        let mut stdout = BufReader::new(stdout);
        let mut line = String::new();
        stdout
            .read_line(&mut line)
            .map_err(|e| format!("scene helper ready read: {e}"))?;
        let ready: Value = serde_json::from_str(line.trim())
            .map_err(|e| format!("scene helper ready json: {e} ({line:?})"))?;
        if ready.get("ready").and_then(Value::as_bool) != Some(true) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("scene helper 初始化失败: {line}"));
        }
        Ok(Self {
            child,
            stdin,
            stdout,
        })
    }

    fn detect(&mut self, width: u32, height: u32, nv12: &[u8]) -> Result<i32, String> {
        let need = width as usize * height as usize * 3 / 2;
        if width == 0 || height == 0 || nv12.len() < need {
            return Err("invalid scene frame".into());
        }
        self.stdin
            .write_all(&width.to_le_bytes())
            .and_then(|_| self.stdin.write_all(&height.to_le_bytes()))
            .and_then(|_| self.stdin.write_all(&nv12[..need]))
            .and_then(|_| self.stdin.flush())
            .map_err(|e| format!("scene helper write: {e}"))?;
        let mut response = [0u8; 16];
        self.stdout
            .read_exact(&mut response)
            .map_err(|e| format!("scene helper response: {e}"))?;
        let ret = i32::from_le_bytes(response[0..4].try_into().unwrap());
        let scene = i32::from_le_bytes(response[4..8].try_into().unwrap());
        let rw = u32::from_le_bytes(response[8..12].try_into().unwrap());
        let rh = u32::from_le_bytes(response[12..16].try_into().unwrap());
        if ret != 0 {
            return Err(format!("BST 场景检测失败：ret={ret}"));
        }
        if rw != width || rh != height {
            return Err(format!("scene helper dimensions {rw}x{rh} != {width}x{height}"));
        }
        Ok(scene)
    }
}

fn scene_worker() -> &'static Mutex<Option<SceneWorker>> {
    static WORKER: OnceLock<Mutex<Option<SceneWorker>>> = OnceLock::new();
    WORKER.get_or_init(|| Mutex::new(None))
}

fn detect_scene_nv12(width: u32, height: u32, nv12: &[u8]) -> Result<i32, String> {
    let mut guard = scene_worker()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.is_none() {
        *guard = Some(SceneWorker::spawn()?);
    }
    let result = guard
        .as_mut()
        .expect("scene helper spawned")
        .detect(width, height, nv12);
    if result.is_err() {
        guard.take();
    }
    result
}

pub fn bst_scene_bgra(width: u32, height: u32, bgra: &[u8]) -> Result<Value, String> {
    if width == 0 || height == 0 || bgra.len() < width as usize * height as usize * 4 {
        return Err("invalid preview frame".into());
    }
    // The stock DSLR scene graph is tuned for the 800x600 preview stream;
    // larger stills are downscaled before NV12 conversion.
    let (scene_w, scene_h, owned) = if width > 800 || height > 600 {
        let w = width as usize;
        let h = height as usize;
        let scale = (800.0 / w as f32).min(600.0 / h as f32);
        let tw = ((w as f32 * scale) as usize).max(2) & !1;
        let th = ((h as f32 * scale) as usize).max(2) & !1;
        let mut scaled = vec![0u8; tw * th * 4];
        for y in 0..th {
            let sy = (y * h / th).min(h - 1);
            for x in 0..tw {
                let sx = (x * w / tw).min(w - 1);
                let src = (sy * w + sx) * 4;
                let dst = (y * tw + x) * 4;
                scaled[dst..dst + 4].copy_from_slice(&bgra[src..src + 4]);
            }
        }
        (tw as u32, th as u32, Some(scaled))
    } else {
        (width, height, None)
    };
    let source = owned.as_deref().unwrap_or(bgra);
    let (w, h, nv12) =
        crate::nv12::bgra_to_nv12(source, scene_w as usize, scene_h as usize);
    if w == 0 || h == 0 {
        return Err("invalid preview frame".into());
    }
    let scene = detect_scene_nv12(w as u32, h as u32, &nv12)? as i64;
    let scene_label = match scene {
        0 => "日出日落",
        1 => "蓝天",
        2 => "花朵",
        3 => "风景",
        4 => "植物",
        5 => "动物",
        6 => "食物",
        7 => "文档扫描",
        8 => "夜景",
        9 => "人像",
        10 => "微距",
        _ => "未识别",
    };
    Ok(json!({
        "engine": "bst-ai-scene",
        "scene": scene,
        "scene_label": scene_label,
        "width": w,
        "height": h,
    }))
}

pub fn bst_detect_faces_bgra(width: u32, height: u32, bgra: &[u8]) -> Result<Value, String> {
    if width == 0 || height == 0 || bgra.len() < width as usize * height as usize * 4 {
        return Err("invalid preview frame".into());
    }
    let (detect_w, detect_h, owned) = if width > 800 || height > 600 {
        let w = width as usize;
        let h = height as usize;
        let scale = (800.0 / w as f32).min(600.0 / h as f32);
        let tw = ((w as f32 * scale) as usize).max(2) & !1;
        let th = ((h as f32 * scale) as usize).max(2) & !1;
        let mut scaled = vec![0u8; tw * th * 4];
        for y in 0..th {
            let sy = (y * h / th).min(h - 1);
            for x in 0..tw {
                let sx = (x * w / tw).min(w - 1);
                let src = (sy * w + sx) * 4;
                let dst = (y * tw + x) * 4;
                scaled[dst..dst + 4].copy_from_slice(&bgra[src..src + 4]);
            }
        }
        (tw as u32, th as u32, Some(scaled))
    } else {
        (width, height, None)
    };
    let source = owned.as_deref().unwrap_or(bgra);
    let (w, h, nv12) =
        crate::nv12::bgra_to_nv12(source, detect_w as usize, detect_h as usize);
    if w == 0 || h == 0 {
        return Err("invalid preview frame".into());
    }
    let mut faces = Vec::new();
    for (x, y, fw, fh) in detect_faces_nv12(w as u32, h as u32, &nv12)? {
        if let Some(face) = normalize_face_rect(
            x as f64,
            y as f64,
            fw as f64,
            fh as f64,
            w as f64,
            h as f64,
        ) {
            faces.push(face);
        }
    }
    Ok(json!({
        "engine": "stock-face-haar",
        "count": faces.len(),
        "faces": faces,
        "frame_width": width,
        "frame_height": height,
    }))
}

/// Clamp a Haar pixel rectangle into the frame and return the normalized
/// `x/y/w/h` box the QML overlay maps onto the preview frame.
fn normalize_face_rect(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    frame_w: f64,
    frame_h: f64,
) -> Option<Value> {
    if !frame_w.is_finite()
        || !frame_h.is_finite()
        || frame_w <= 0.0
        || frame_h <= 0.0
        || !x.is_finite()
        || !y.is_finite()
        || !w.is_finite()
        || !h.is_finite()
        || w <= 0.0
        || h <= 0.0
    {
        return None;
    }
    let x0 = x.clamp(0.0, frame_w);
    let y0 = y.clamp(0.0, frame_h);
    let x1 = (x + w).clamp(x0, frame_w);
    let y1 = (y + h).clamp(y0, frame_h);
    let nw = (x1 - x0) / frame_w;
    let nh = (y1 - y0) / frame_h;
    if nw <= 0.0 || nh <= 0.0 {
        return None;
    }
    Some(json!({
        "x": x0 / frame_w,
        "y": y0 / frame_h,
        "w": nw,
        "h": nh,
    }))
}

struct FaceWorker {
    child: Child,
    stdin: std::process::ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
}

impl Drop for FaceWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl FaceWorker {
    fn spawn() -> Result<Self, String> {
        let helper = bst_helper_path().ok_or_else(|| "duxcamera-bst helper 未安装".to_string())?;
        let cascade = bst_assets_dir().join("face.xml");
        if !cascade.is_file() {
            return Err(format!("缺少人脸级联：{}", cascade.display()));
        }
        let root = StockDetector::root();
        let libs = StockDetector::libs_dir(&root);
        let shims = StockDetector::shims_dir(&root);
        let assets = bst_assets_dir();
        let library_path = format!(
            "{}:{}{}",
            shims.display(),
            libs.display(),
            std::env::var("LD_LIBRARY_PATH")
                .map(|v| format!(":{v}"))
                .unwrap_or_default()
        );
        let preload = format!("{}/liblog.so:/usr/lib/libm.so.6", shims.display());
        let mut child = Command::new(&helper)
            .arg("serve-faces")
            .arg("--lib-dir")
            .arg(&libs)
            .arg("--assets-dir")
            .arg(&assets)
            .arg("--face-cascade")
            .arg(&cascade)
            .env("LD_LIBRARY_PATH", library_path)
            .env("LD_PRELOAD", preload)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn {} serve-faces: {e}", helper.display()))?;
        let stdin = child.stdin.take().ok_or("faces helper stdin unavailable")?;
        let stdout = child.stdout.take().ok_or("faces helper stdout unavailable")?;
        Ok(Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
        })
    }

    fn detect(
        &mut self,
        width: u32,
        height: u32,
        nv12: &[u8],
    ) -> Result<Vec<(i32, i32, i32, i32)>, String> {
        let need = width as usize * height as usize * 3 / 2;
        if width == 0 || height == 0 || nv12.len() < need {
            return Err("invalid face frame".into());
        }
        self.stdin
            .write_all(&width.to_le_bytes())
            .and_then(|_| self.stdin.write_all(&height.to_le_bytes()))
            .and_then(|_| self.stdin.write_all(&nv12[..need]))
            .and_then(|_| self.stdin.flush())
            .map_err(|e| format!("faces helper write: {e}"))?;
        let mut count_bytes = [0u8; 4];
        self.stdout
            .read_exact(&mut count_bytes)
            .map_err(|e| format!("faces helper response: {e}"))?;
        let count = u32::from_le_bytes(count_bytes) as usize;
        if count > 64 {
            return Err(format!("faces helper returned {count} faces"));
        }
        let mut bytes = vec![0u8; count * 16];
        if count > 0 {
            self.stdout
                .read_exact(&mut bytes)
                .map_err(|e| format!("faces helper payload: {e}"))?;
        }
        let mut faces = Vec::with_capacity(count);
        for chunk in bytes.chunks_exact(16) {
            faces.push((
                i32::from_le_bytes(chunk[0..4].try_into().unwrap()),
                i32::from_le_bytes(chunk[4..8].try_into().unwrap()),
                i32::from_le_bytes(chunk[8..12].try_into().unwrap()),
                i32::from_le_bytes(chunk[12..16].try_into().unwrap()),
            ));
        }
        Ok(faces)
    }
}

fn face_worker() -> &'static Mutex<Option<FaceWorker>> {
    static WORKER: OnceLock<Mutex<Option<FaceWorker>>> = OnceLock::new();
    WORKER.get_or_init(|| Mutex::new(None))
}

/// Run the persistent Haar face worker on an NV12 frame. Keeping the helper
/// and parsed cascade alive avoids a process spawn + XML parse every poll.
fn detect_faces_nv12(
    width: u32,
    height: u32,
    nv12: &[u8],
) -> Result<Vec<(i32, i32, i32, i32)>, String> {
    let mut guard = face_worker()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.is_none() {
        *guard = Some(FaceWorker::spawn()?);
    }
    let result = guard.as_mut().expect("faces worker spawned").detect(width, height, nv12);
    if result.is_err() {
        *guard = None;
    }
    result
}

pub fn bst_filter_nv12(
    input: &Path,
    output: &Path,
    width: usize,
    height: usize,
    filter_no: u32,
    strength: u32,
    run_mode: u32,
) -> Result<Value, String> {
    let args = vec![
        "--width".into(),
        width.to_string(),
        "--height".into(),
        height.to_string(),
        "--input".into(),
        input.to_string_lossy().into_owned(),
        "--output".into(),
        output.to_string_lossy().into_owned(),
        "--frame-type".into(),
        run_mode.to_string(),
        "--camera-id".into(),
        "0".into(),
        "--sensor-id".into(),
        "0".into(),
        "--filter-no".into(),
        filter_no.to_string(),
        "--strength".into(),
        strength.min(100).to_string(),
    ];
    let value = run_bst_json("filter", &args, &[("DUXCAMERA_BST_NO_OMP", "1")])?;
    let ok = value.get("ok").and_then(Value::as_bool) == Some(true);
    let ret = value.get("ret").and_then(Value::as_i64).unwrap_or(-1);
    if !ok || ret != 0 {
        return Err(format!(
            "BST 滤镜失败：{}",
            value.get("error").and_then(Value::as_str).unwrap_or("process ret != 0")
        ));
    }
    Ok(value)
}

pub fn bst_bokeh_nv12(
    input: &Path,
    output: &Path,
    width: usize,
    height: usize,
    blur_level: u32,
) -> Result<Value, String> {
    let args = vec![
        "--width".into(),
        width.to_string(),
        "--height".into(),
        height.to_string(),
        "--input".into(),
        input.to_string_lossy().into_owned(),
        "--output".into(),
        output.to_string_lossy().into_owned(),
        "--frame-type".into(),
        "1".into(),
        "--camera-id".into(),
        "0".into(),
        "--blur-level".into(),
        blur_level.min(100).to_string(),
        "--face-cascade".into(),
        bst_assets_dir().join("face.xml").to_string_lossy().into_owned(),
        "--init-entries".into(),
        "safe".into(),
    ];
    run_bst_json("bokeh", &args, &[])
}

#[derive(Default)]
pub struct StockPhotoOutcome {
    pub filter_applied: bool,
    pub bokeh_applied: bool,
    pub bokeh_face_found: bool,
    pub errors: Vec<String>,
}

pub fn process_photo_stock(
    path: &Path,
    bokeh: bool,
    filter_no: Option<u32>,
    filter_strength: u32,
) -> StockPhotoOutcome {
    let mut outcome = StockPhotoOutcome::default();
    if !bokeh && filter_no.is_none() {
        return outcome;
    }
    let input = temp_path("nv12");
    let work = temp_path("nv12");
    let bokeh_out = temp_path("nv12");
    let path_string = path.to_string_lossy().into_owned();
    let input_string = input.to_string_lossy().into_owned();
    let work_string = work.to_string_lossy().into_owned();
    let bokeh_string = bokeh_out.to_string_lossy().into_owned();
    let result = (|| -> Result<(), String> {
        let (width, height) =
            crate::beauty::jpeg_to_nv12_file(&path_string, &input_string)?;
        let mut current = input.clone();
        let mut current_string = input_string.clone();
        // Run face detection/bokeh on the original still first: the stock
        // filter can shift tone enough to create Haar false positives.
        if bokeh {
            match bst_bokeh_nv12(&current, &bokeh_out, width, height, 50) {
                Ok(value) => {
                    let ret = value.get("ret").and_then(Value::as_i64).unwrap_or(-1);
                    let faces = value.get("faces").and_then(Value::as_i64).unwrap_or(0);
                    if ret == 0 && faces > 0 {
                        outcome.bokeh_applied = true;
                        outcome.bokeh_face_found = true;
                        current = bokeh_out.clone();
                        current_string = bokeh_string.clone();
                    } else if ret == 0 {
                        outcome.errors.push("BST 虚化未检测到有效人脸，保留原图".into());
                    } else if ret == -100 {
                        outcome.errors.push("BST 虚化未检测到人脸，保留原图".into());
                    } else {
                        outcome.errors.push(format!("BST 虚化返回 {ret}"));
                    }
                }
                Err(error) => outcome.errors.push(error),
            }
        }
        if let Some(filter_no) = filter_no {
            match bst_filter_nv12(
                &current,
                &work,
                width,
                height,
                filter_no,
                filter_strength,
                1,
            ) {
                Ok(_) => {
                    outcome.filter_applied = true;
                    current = work.clone();
                    current_string = work_string.clone();
                }
                Err(error) => outcome.errors.push(error),
            }
        }
        if outcome.filter_applied || outcome.bokeh_applied {
            crate::beauty::nv12_to_jpeg_file(&current_string, width, height, &path_string, 95)?;
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&input);
    let _ = std::fs::remove_file(&work);
    let _ = std::fs::remove_file(&bokeh_out);
    if let Err(error) = result {
        outcome.errors.push(error);
    }
    outcome
}

#[derive(Clone, Debug, Default)]
pub struct LiveEffects {
    pub stock_filter: Option<u32>,
    pub filter_strength: u32,
    pub bokeh: bool,
    pub beauty: Option<crate::beauty::BeautySettings>,
    pub denoise: bool,
}

impl LiveEffects {
    pub fn active(&self) -> bool {
        self.denoise || self.stock_filter.is_some() || self.bokeh || self.beauty.is_some()
    }
}

struct BstWorker {
    child: Child,
    stdin: std::process::ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
}

impl Drop for BstWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl BstWorker {
    fn spawn(mode: &str, args: &[String], extra_env: &[(&str, &str)]) -> Result<Self, String> {
        let (ok, note) = bst_available();
        if !ok {
            return Err(note);
        }
        let helper = bst_helper_path().ok_or_else(|| "duxcamera-bst helper 未安装".to_string())?;
        let root = StockDetector::root();
        let libs = StockDetector::libs_dir(&root);
        let shims = StockDetector::shims_dir(&root);
        let assets = bst_assets_dir();
        let library_path = format!(
            "{}:{}{}",
            shims.display(),
            libs.display(),
            std::env::var("LD_LIBRARY_PATH")
                .map(|v| format!(":{v}"))
                .unwrap_or_default()
        );
        let preload = format!("{}/liblog.so:/usr/lib/libm.so.6", shims.display());
        let mut command = Command::new(&helper);
        command
            .arg(mode)
            .arg("--lib-dir")
            .arg(&libs)
            .arg("--assets-dir")
            .arg(&assets)
            .args(args)
            .env("LD_LIBRARY_PATH", library_path)
            .env("LD_PRELOAD", preload)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (key, value) in extra_env {
            command.env(key, value);
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("spawn {} {mode}: {e}", helper.display()))?;
        let stdin = child.stdin.take().ok_or("BST helper stdin unavailable")?;
        let stdout = child.stdout.take().ok_or("BST helper stdout unavailable")?;
        let mut stdout = BufReader::new(stdout);
        let mut line = String::new();
        stdout
            .read_line(&mut line)
            .map_err(|e| format!("BST helper ready read: {e}"))?;
        let ready: Value = serde_json::from_str(line.trim())
            .map_err(|e| format!("BST helper ready json: {e} ({line:?})"))?;
        if ready.get("ready").and_then(Value::as_bool) != Some(true) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("BST helper {mode} 初始化失败: {line}"));
        }
        Ok(Self {
            child,
            stdin,
            stdout,
        })
    }

    fn filter_frame(
        &mut self,
        nv12: &mut [u8],
        width: u32,
        height: u32,
        filter_no: u32,
        strength: u32,
    ) -> Result<bool, String> {
        let mut header = [0u8; 16];
        header[0..4].copy_from_slice(&width.to_le_bytes());
        header[4..8].copy_from_slice(&height.to_le_bytes());
        header[8..12].copy_from_slice(&filter_no.to_le_bytes());
        header[12..16].copy_from_slice(&strength.to_le_bytes());
        self.stdin
            .write_all(&header)
            .and_then(|_| self.stdin.write_all(nv12))
            .and_then(|_| self.stdin.flush())
            .map_err(|e| format!("BST filter write: {e}"))?;
        let mut response = [0u8; 8];
        self.stdout
            .read_exact(&mut response)
            .map_err(|e| format!("BST filter response: {e}"))?;
        let ret = i32::from_le_bytes(response[0..4].try_into().unwrap());
        let len = u32::from_le_bytes(response[4..8].try_into().unwrap()) as usize;
        if ret == 0 {
            if len != nv12.len() {
                return Err(format!(
                    "BST filter response length {len} != {}",
                    nv12.len()
                ));
            }
            self.stdout
                .read_exact(nv12)
                .map_err(|e| format!("BST filter output: {e}"))?;
            Ok(true)
        } else {
            if len > 0 {
                let mut discard = vec![0u8; len];
                let _ = self.stdout.read_exact(&mut discard);
            }
            Ok(false)
        }
    }

    fn bokeh_frame(
        &mut self,
        nv12: &mut [u8],
        width: u32,
        height: u32,
        blur: u32,
        rotation: u32,
    ) -> Result<bool, String> {
        let mut header = [0u8; 16];
        header[0..4].copy_from_slice(&width.to_le_bytes());
        header[4..8].copy_from_slice(&height.to_le_bytes());
        header[8..12].copy_from_slice(&blur.to_le_bytes());
        header[12..16].copy_from_slice(&rotation.to_le_bytes());
        self.stdin
            .write_all(&header)
            .and_then(|_| self.stdin.write_all(nv12))
            .and_then(|_| self.stdin.flush())
            .map_err(|e| format!("BST bokeh write: {e}"))?;
        let mut response = [0u8; 12];
        self.stdout
            .read_exact(&mut response)
            .map_err(|e| format!("BST bokeh response: {e}"))?;
        let ret = i32::from_le_bytes(response[0..4].try_into().unwrap());
        let faces = i32::from_le_bytes(response[4..8].try_into().unwrap());
        let len = u32::from_le_bytes(response[8..12].try_into().unwrap()) as usize;
        if ret == 0 && faces > 0 {
            if len != nv12.len() {
                return Err(format!(
                    "BST bokeh response length {len} != {}",
                    nv12.len()
                ));
            }
            self.stdout
                .read_exact(nv12)
                .map_err(|e| format!("BST bokeh output: {e}"))?;
            Ok(true)
        } else {
            if len > 0 {
                let mut discard = vec![0u8; len];
                let _ = self.stdout.read_exact(&mut discard);
            }
            if ret == -100 || ret == 0 {
                Ok(false)
            } else {
                Err(format!("BST bokeh ret={ret} faces={faces}"))
            }
        }
    }
}

pub struct LiveStockProcessor {
    filter: Option<BstWorker>,
    bokeh: Option<BstWorker>,
    /// The first mode switch that requests bokeh must not block the camera
    /// thread while serve-bokeh loads its model and cascade; spawn it on a
    /// helper thread and start filtering once ready.
    bokeh_spawn: Option<Receiver<Result<BstWorker, String>>>,
    filter_error: Option<String>,
    bokeh_error: Option<String>,
    meishe: Option<crate::meishe::MeisheClient>,
    meishe_error: Option<String>,
    nv12_buf: Vec<u8>,
}

impl Default for LiveStockProcessor {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveStockProcessor {
    pub fn new() -> Self {
        Self {
            filter: None,
            bokeh: None,
            bokeh_spawn: None,
            filter_error: None,
            bokeh_error: None,
            meishe: None,
            meishe_error: None,
            nv12_buf: Vec::new(),
        }
    }

    /// Stop the stock beauty helper as soon as beauty is disabled; the
    /// helper owns an EGL context and stock model memory, so leaving it
    /// alive while only the camera is open wastes memory.
    pub fn stop_beauty(&mut self) {
        if let Some(client) = self.meishe.take() {
            client.stop();
        }
    }

    pub fn apply_bgra(
        &mut self,
        width: usize,
        height: usize,
        bgra: &mut [u8],
        effects: &LiveEffects,
    ) -> bool {
        let filter_no = effects.stock_filter.map(|value| value.min(7));
        let strength = effects.filter_strength.clamp(1, 100);
        if filter_no.is_none() {
            self.filter = None;
            self.filter_error = None;
        }
        if !effects.bokeh {
            self.bokeh = None;
            self.bokeh_spawn = None;
            self.bokeh_error = None;
        }
        let beauty_active = effects.beauty.is_some();
        if !beauty_active {
            self.stop_beauty();
        }
        if !effects.denoise && filter_no.is_none() && !effects.bokeh && !beauty_active {
            return false;
        }
        if width < 2
            || height < 2
            || width & 1 != 0
            || height & 1 != 0
            || bgra.len() < width * height * 4
        {
            return false;
        }
        let mut changed = false;
        if effects.denoise {
            crate::beauty::denoise_bgra(bgra, width, height);
            changed = true;
        }
        if let Some(beauty) = effects.beauty.as_ref() {
            let mut applied = false;
            // Natural front beauty uses the stock Meishe helper when the
            // private stock libs/assets are prepared; explicit warm/zrdy
            // looks keep the clean-room path because Meishe helper currently
            // only accepts smooth/whiten/rosy.
            if beauty.filter_mode == 0 {
                if self.meishe.is_none() && self.meishe_error.is_none() {
                    if crate::meishe::MeisheClient::available() {
                        self.meishe = Some(crate::meishe::MeisheClient::new());
                    } else {
                        self.meishe_error = Some("stock Meishe libs/assets not prepared".into());
                    }
                }
                if let Some(client) = self.meishe.as_ref() {
                    match client.process_bgra(
                        bgra,
                        width,
                        height,
                        beauty.smooth,
                        beauty.whiten,
                        beauty.rosy,
                        beauty.warp(),
                    ) {
                        Ok(()) => applied = true,
                        Err(error) => {
                            eprintln!("duxcamera live Meishe beauty unavailable: {error}");
                            self.meishe = None;
                            self.meishe_error = Some(error);
                        }
                    }
                }
            }
            if !applied {
                beauty.apply_bgra(bgra, width, height);
            }
            if crate::face_track::apply_warp(
                bgra,
                width,
                height,
                beauty.eye_size,
                beauty.face_width,
                beauty.hairline,
                beauty.forehead,
                beauty.jaw,
                beauty.matte,
            ) {
                changed = true;
            }
            changed = true;
        }
        if filter_no.is_none() && !effects.bokeh {
            return changed;
        }
        if effects.bokeh && self.bokeh.is_none() && self.bokeh_error.is_none() {
            if let Some(rx) = self.bokeh_spawn.as_ref() {
                match rx.try_recv() {
                    Ok(Ok(worker)) => {
                        self.bokeh = Some(worker);
                        self.bokeh_spawn = None;
                    }
                    Ok(Err(error)) => {
                        eprintln!("duxcamera live bokeh unavailable: {error}");
                        self.bokeh_error = Some(error);
                        self.bokeh_spawn = None;
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => {
                        let error = "bokeh helper spawn thread exited".to_string();
                        eprintln!("duxcamera live bokeh unavailable: {error}");
                        self.bokeh_error = Some(error);
                        self.bokeh_spawn = None;
                    }
                }
            } else {
                let args = vec![
                    "--frame-type".into(),
                    "1".into(),
                    "--camera-id".into(),
                    "0".into(),
                    "--face-cascade".into(),
                    bst_assets_dir()
                        .join("face.xml")
                        .to_string_lossy()
                        .into_owned(),
                    "--init-entries".into(),
                    "safe".into(),
                ];
                let (tx, rx) = mpsc::channel();
                let spawned = thread::Builder::new()
                    .name("duxcamera-bokeh-spawn".into())
                    .spawn(move || {
                        let _ = tx.send(BstWorker::spawn("serve-bokeh", &args, &[]));
                    });
                match spawned {
                    Ok(_) => self.bokeh_spawn = Some(rx),
                    Err(error) => {
                        let error = format!("spawn bokeh helper thread: {error}");
                        eprintln!("duxcamera live bokeh unavailable: {error}");
                        self.bokeh_error = Some(error);
                    }
                }
            }
        }
        // Wait for the bokeh worker off the camera thread while still
        // applying filters; skip NV12 conversion entirely when neither is
        // active yet.
        if filter_no.is_none() && self.bokeh.is_none() {
            return changed;
        }
        let (w, h) = crate::nv12::bgra_to_nv12_into(bgra, width, height, &mut self.nv12_buf);
        if w != width || h != height {
            return changed;
        }
        let mut changed_stock = false;
        if effects.bokeh {
            let mut failure = None;
            if let Some(worker) = self.bokeh.as_mut() {
                match worker.bokeh_frame(&mut self.nv12_buf, width as u32, height as u32, 50, 0) {
                    Ok(applied) => {
                        if applied {
                            changed_stock = true;
                        }
                    }
                    Err(error) => failure = Some(error),
                }
            }
            if let Some(error) = failure {
                eprintln!("duxcamera live bokeh: {error}");
                self.bokeh = None;
                self.bokeh_error = Some(error);
            }
        }
        if let Some(filter_no) = filter_no {
            if self.filter.is_none() && self.filter_error.is_none() {
                let args = vec![
                    "--frame-type".into(),
                    "0".into(),
                    "--camera-id".into(),
                    "0".into(),
                    "--sensor-id".into(),
                    "0".into(),
                    "--arg".into(),
                    "0".into(),
                ];
                match BstWorker::spawn(
                    "serve-filter",
                    &args,
                    &[("DUXCAMERA_BST_NO_OMP", "1")],
                ) {
                    Ok(worker) => self.filter = Some(worker),
                    Err(error) => {
                        eprintln!("duxcamera live filter unavailable: {error}");
                        self.filter_error = Some(error);
                    }
                }
            }
            let mut failure = None;
            if let Some(worker) = self.filter.as_mut() {
                match worker.filter_frame(
                    &mut self.nv12_buf,
                    width as u32,
                    height as u32,
                    filter_no,
                    strength,
                ) {
                    Ok(applied) => {
                        if applied {
                            changed_stock = true;
                        }
                    }
                    Err(error) => failure = Some(error),
                }
            }
            if let Some(error) = failure {
                eprintln!("duxcamera live filter: {error}");
                self.filter = None;
                self.filter_error = Some(error);
            }
        }
        if changed_stock {
            crate::nv12::nv12_to_bgra_into(&self.nv12_buf, width, height, bgra);
        }
        changed || changed_stock
    }
}

struct Helper {
    child: Child,
    stdin: std::process::ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct StockDetector {
    helper: Mutex<Option<Helper>>,
}

impl StockDetector {
    pub fn new() -> Self {
        Self {
            helper: Mutex::new(None),
        }
    }

    fn root() -> PathBuf {
        if let Some(value) = std::env::var_os("DUXCAMERA_STOCK_DIR") {
            if !value.is_empty() {
                return PathBuf::from(value);
            }
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/home/kidult226"));
        home.join(".local/share/dux-camera/stock")
    }

    fn libs_dir(root: &PathBuf) -> PathBuf {
        std::env::var_os("DUXCAMERA_STOCK_LIBS")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("libs"))
    }

    fn shims_dir(root: &PathBuf) -> PathBuf {
        if let Some(value) = std::env::var_os("DUXCAMERA_STOCK_SHIMS") {
            if !value.is_empty() {
                return PathBuf::from(value);
            }
        }
        let packaged = PathBuf::from("/usr/lib/dux-camera/stock-shims");
        if packaged.join("liblog.so").exists() {
            return packaged;
        }
        root.join("shims")
    }

    fn helper_path() -> Option<PathBuf> {
        if let Some(value) = std::env::var_os("DUXCAMERA_STOCK_HELPER") {
            let path = PathBuf::from(value);
            if path.exists() {
                return Some(path);
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let sibling = dir.join("duxcamera-stock");
                if sibling.exists() {
                    return Some(sibling);
                }
            }
        }
        let packaged = PathBuf::from("/usr/lib/dux-camera/duxcamera-stock");
        packaged.exists().then_some(packaged)
    }

    pub fn available(&self) -> (bool, String) {
        let root = Self::root();
        let libs = Self::libs_dir(&root);
        let shims = Self::shims_dir(&root);
        let helper = Self::helper_path();
        let lib = libs.join("libarcsoft_hdr_detection.so");
        let base = libs.join("libmpbase.so");
        let shim_ok = shims.join("liblog.so").exists()
            && shims.join("libc.so").exists()
            && shims.join("libm.so").exists()
            && shims.join("libdl.so").exists();
        if helper.is_none() {
            return (false, "duxcamera-stock helper 未安装".into());
        }
        if !lib.exists() || !base.exists() {
            return (
                false,
                format!("原厂算法库未准备：{} 缺少 ArcSoft HDRD/libmpbase", libs.display()),
            );
        }
        if !shim_ok {
            return (false, format!("兼容 shim 未准备：{}", shims.display()));
        }
        let (bst_ok, bst_note) = bst_available();
        let note = if bst_ok {
            format!("ArcSoft HDRD（HDR 场景）已接线；{bst_note}")
        } else {
            format!("ArcSoft HDRD（HDR 场景）已接线；BST 未就绪：{bst_note}")
        };
        (true, note)
    }

    fn spawn(&self) -> Result<Helper, String> {
        let root = Self::root();
        let libs = Self::libs_dir(&root);
        let shims = Self::shims_dir(&root);
        let helper_path =
            Self::helper_path().ok_or_else(|| "duxcamera-stock helper 未安装".to_string())?;
        let lib = libs.join("libarcsoft_hdr_detection.so");
        if !lib.exists() {
            return Err(format!("缺少 {}", lib.display()));
        }
        let library_path = format!(
            "{}:{}{}",
            shims.display(),
            libs.display(),
            std::env::var("LD_LIBRARY_PATH")
                .map(|v| format!(":{v}"))
                .unwrap_or_default()
        );
        let preload = format!("{}/liblog.so:/usr/lib/libm.so.6", shims.display());
        let mut child = Command::new(&helper_path)
            .arg("--lib")
            .arg(&lib)
            .env("LD_LIBRARY_PATH", library_path)
            .env("LD_PRELOAD", preload)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn {}: {e}", helper_path.display()))?;
        let stdin = child.stdin.take().ok_or("helper stdin unavailable")?;
        let stdout = child.stdout.take().ok_or("helper stdout unavailable")?;
        let mut stdout = BufReader::new(stdout);
        let mut line = String::new();
        stdout
            .read_line(&mut line)
            .map_err(|e| format!("helper ready read: {e}"))?;
        let ready: Value = serde_json::from_str(line.trim())
            .map_err(|e| format!("helper ready json: {e} ({line:?})"))?;
        if ready.get("ready").and_then(Value::as_bool) != Some(true) {
            return Err(format!("ArcSoft HDRD 初始化失败: {line}"));
        }
        Ok(Helper {
            child,
            stdin,
            stdout,
        })
    }

    pub fn detect_hdr(&self, width: u32, height: u32, bgra: &[u8]) -> Result<Value, String> {
        if bgra.len() < width as usize * height as usize * 4 {
            return Err("frame buffer too small".into());
        }
        let mut guard = self.helper.lock().unwrap_or_else(|p| p.into_inner());
        if guard.is_none() {
            *guard = Some(self.spawn()?);
        }
        let helper = guard.as_mut().expect("helper spawned");
        let result = (|| -> Result<Value, String> {
            let len = bgra.len() as u32;
            helper
                .stdin
                .write_all(&width.to_le_bytes())
                .and_then(|_| helper.stdin.write_all(&height.to_le_bytes()))
                .and_then(|_| helper.stdin.write_all(&len.to_le_bytes()))
                .and_then(|_| helper.stdin.write_all(bgra))
                .and_then(|_| helper.stdin.flush())
                .map_err(|e| format!("helper write: {e}"))?;
            let mut line = String::new();
            helper
                .stdout
                .read_line(&mut line)
                .map_err(|e| format!("helper read: {e}"))?;
            if line.trim().is_empty() {
                return Err("helper exited without reply".into());
            }
            let value: Value = serde_json::from_str(line.trim())
                .map_err(|e| format!("helper json: {e} ({line:?})"))?;
            if let Some(error) = value.get("error").and_then(Value::as_str) {
                return Err(error.to_string());
            }
            Ok(value)
        })();
        if result.is_err() {
            let _ = guard.take();
        }
        result
    }
}


fn rd_u16(data: &[u8], off: usize) -> Result<u16, String> {
    data.get(off..off + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| "ELF truncated".into())
}
fn rd_u32(data: &[u8], off: usize) -> Result<u32, String> {
    data.get(off..off + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "ELF truncated".into())
}
fn rd_u64(data: &[u8], off: usize) -> Result<u64, String> {
    data.get(off..off + 8)
        .map(|b| u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
        .ok_or_else(|| "ELF truncated".into())
}

/// Clear Android bionic symbol-version references and skip static C++
/// initializers in a private copy of a stock ELF64 library.
fn patch_stock_elf(data: &mut [u8], skip_init: bool) -> Result<(), String> {
    if data.len() < 0x40 || &data[0..4] != b"\x7fELF" || data[4] != 2 || data[5] != 1 {
        return Err("not ELF64 little-endian".into());
    }
    let shoff = rd_u64(data, 0x28)? as usize;
    let shentsize = rd_u16(data, 0x3a)? as usize;
    let shnum = rd_u16(data, 0x3c)? as usize;
    let shstrndx = rd_u16(data, 0x3e)? as usize;
    if shnum == 0 || shstrndx >= shnum || shoff.checked_add(shnum * shentsize).map_or(true, |end| end > data.len()) {
        return Err("bad ELF section table".into());
    }
    let mut sections = Vec::with_capacity(shnum);
    for i in 0..shnum {
        let off = shoff + i * shentsize;
        let name = rd_u32(data, off)? as usize;
        let sh_offset = rd_u64(data, off + 0x18)? as usize;
        let sh_size = rd_u64(data, off + 0x20)? as usize;
        sections.push((name, sh_offset, sh_size));
    }
    let (_, str_off, str_size) = sections[shstrndx];
    let names = data
        .get(str_off..str_off.saturating_add(str_size))
        .ok_or("bad section string table")?
        .to_vec();
    let name_of = |idx: usize| -> String {
        if idx >= names.len() {
            return String::new();
        }
        let end = names[idx..].iter().position(|&b| b == 0).unwrap_or(names.len() - idx);
        String::from_utf8_lossy(&names[idx..idx + end]).into_owned()
    };
    let mut seen_version = false;
    let mut seen_dynamic = false;
    for &(name_idx, off, size) in &sections {
        match name_of(name_idx).as_str() {
            ".gnu.version" => {
                seen_version = true;
                let count = size / 2;
                if off + count * 2 > data.len() {
                    return Err("bad .gnu.version section".into());
                }
                for j in 1..count {
                    data[off + j * 2] = 1;
                    data[off + j * 2 + 1] = 0;
                }
            }
            ".dynamic" => {
                seen_dynamic = true;
                if off + size > data.len() {
                    return Err("bad .dynamic section".into());
                }
                let mut p = off;
                while p + 16 <= off + size {
                    let tag = rd_u64(data, p)?;
                    if tag == 0 {
                        break;
                    }
                    if tag == 27 && skip_init {
                        // DT_INIT_ARRAYSZ: skip bionic C++ static constructors.
                        data[p + 8..p + 16].fill(0);
                    }
                    p += 16;
                }
            }
            _ => {}
        }
    }
    if !seen_version && !seen_dynamic {
        return Err("no .gnu.version or .dynamic section".into());
    }
    Ok(())
}

fn copy_dir_all(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|e| format!("create {}: {e}", dst.display()))?;
    let entries = std::fs::read_dir(src).map_err(|e| format!("read {}: {e}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("read {}: {e}", src.display()))?;
        let path = entry.path();
        let name = entry.file_name();
        let target = dst.join(&name);
        if path.is_dir() {
            copy_dir_all(&path, &target)?;
        } else if path.is_file() {
            std::fs::copy(&path, &target)
                .map_err(|e| format!("copy {} -> {}: {e}", path.display(), target.display()))?;
        }
    }
    Ok(())
}

pub fn prepare(source_dir: &str, dest_dir: Option<&str>) -> Result<Value, String> {
    let src_root = PathBuf::from(source_dir);
    let mut lib_candidates = vec![
        src_root.clone(),
        src_root.join("lib/arm64-v8a"),
        src_root.join("lib64"),
        src_root.join("libs"),
    ];
    if src_root.join("assets").is_dir() {
        lib_candidates.push(src_root.join("lib/arm64-v8a"));
    }
    let find_lib = |name: &str| -> Option<PathBuf> {
        lib_candidates
            .iter()
            .map(|d| d.join(name))
            .find(|p| p.is_file())
    };
    let mut lib_names: Vec<&str> = vec![
        "libarcsoft_hdr_detection.so",
        "libmpbase.so",
        "libNvEffectSdkCore.so",
    ];
    lib_names.extend(BST_LIBS.iter().copied());
    let mut lib_paths = Vec::new();
    let mut missing = Vec::new();
    for name in &lib_names {
        match find_lib(name) {
            Some(path) => lib_paths.push(((*name).to_string(), path)),
            None => missing.push(*name),
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "未找到原厂算法库 {:?}（搜索 {} 下 lib/arm64-v8a、lib64、libs）",
            missing,
            src_root.display()
        ));
    }

    let mut asset_candidates = Vec::new();
    if let Some(value) = std::env::var_os("DUXCAMERA_STOCK_ASSETS_SRC") {
        if !value.is_empty() {
            asset_candidates.push(PathBuf::from(value));
        }
    }
    asset_candidates.push(src_root.join("assets"));
    if let Some(parent) = src_root.parent() {
        asset_candidates.push(parent.join("assets"));
        if let Some(grand) = parent.parent() {
            asset_candidates.push(grand.join("assets"));
        }
    }
    asset_candidates.push(src_root.clone());
    let assets_src = asset_candidates
        .into_iter()
        .find(|dir| dir.join("bst/filter/bst_filter_config.cfg").is_file())
        .ok_or_else(|| {
            format!(
                "未找到原厂算法资源（需要 assets/bst/filter/bst_filter_config.cfg，在 {} 附近）",
                src_root.display()
            )
        })?;

    let dest = match dest_dir {
        Some(path) if !path.is_empty() => PathBuf::from(path),
        _ => StockDetector::root(),
    };
    let libs = dest.join("libs");
    let assets = dest.join("assets");
    std::fs::create_dir_all(&libs).map_err(|e| format!("create {}: {e}", libs.display()))?;
    std::fs::create_dir_all(&assets).map_err(|e| format!("create {}: {e}", assets.display()))?;
    let mut files = Vec::new();
    for (name, src) in &lib_paths {
        let mut bytes = std::fs::read(src).map_err(|e| format!("read {}: {e}", src.display()))?;
        // Meishe's libc++ static constructors must run; skipping them breaks
        // its locale/container initialization. Other stock libs still skip
        // bionic-specific constructors.
        let skip_init = name != "libNvEffectSdkCore.so";
        patch_stock_elf(&mut bytes, skip_init)
            .map_err(|e| format!("{}: {e}", src.display()))?;
        let out = libs.join(name);
        std::fs::write(&out, &bytes).map_err(|e| format!("write {}: {e}", out.display()))?;
        files.push(format!("libs/{name}"));
    }
    for dir in ["bst", "bstai", "bstsinglebokeh", "bstdc"] {
        let from = assets_src.join(dir);
        if from.is_dir() {
            copy_dir_all(&from, &assets.join(dir))?;
            files.push(format!("assets/{dir}/"));
        }
    }
    for name in [
        "BSTSWAD_AI",
        "BSTSWAD_Calib.bin",
        "BSTSWADParamList.cfg",
        "bst_filter_config.cfg",
        "face.xml",
        "com_zui_camera.lic",
        "ms_face106_v3.0.0.model",
        "warm.mslut",
        "zrDY.mslut",
    ] {
        let from = if assets_src.join(name).is_file() {
            assets_src.join(name)
        } else {
            assets_src.join("bstdc").join(name)
        };
        if from.is_file() {
            std::fs::copy(&from, assets.join(name))
                .map_err(|e| format!("copy {}: {e}", from.display()))?;
            files.push(format!("assets/{name}"));
        }
    }
    // Stock Meishe face/beauty package assets live outside the APK in
    // /system/etc/camera/pandora/meisheEffect. Stage them when a firmware
    // tree or an explicit path is supplied; they are private and optional.
    let mut meishe_dirs = Vec::new();
    if let Some(value) = std::env::var_os("DUXCAMERA_MEISHE_EFFECT_SRC") {
        if !value.is_empty() {
            meishe_dirs.push(PathBuf::from(value));
        }
    }
    meishe_dirs.extend([
        assets_src.join("meisheEffect"),
        assets_src.join("pandora/meisheEffect"),
        assets_src.join("etc/camera/pandora/meisheEffect"),
        assets_src.join("system/etc/camera/pandora/meisheEffect"),
        src_root.join("meisheEffect"),
        src_root.join("etc/camera/pandora/meisheEffect"),
        src_root.join("system/etc/camera/pandora/meisheEffect"),
    ]);
    if let Some(dir) = meishe_dirs.into_iter().find(|p| p.is_dir()) {
        copy_dir_all(&dir, &assets.join("meisheEffect"))?;
        files.push("assets/meisheEffect/".to_string());
        for name in [
            "FA59C257-6E6C-4C4A-B24E-67DF37FA2470.1.warp",
            "FA59C257-6E6C-4C4A-B24E-67DF37FA2470.lic",
            "32505-1499-f9d644f6-0649-40ee-bf55-cd5fb2bb30c5.lic",
        ] {
            let from = dir.join(name);
            if from.is_file() {
                std::fs::copy(&from, assets.join(name))
                    .map_err(|e| format!("copy {}: {e}", from.display()))?;
                files.push(format!("assets/{name}"));
            }
        }
    }
    Ok(json!({
        "ok": true,
        "source": src_root.to_string_lossy(),
        "assets_source": assets_src.to_string_lossy(),
        "dest": dest.to_string_lossy(),
        "files": files,
        "note": "cleared .gnu.version and zeroed DT_INIT_ARRAYSZ on private copies; BST assets staged"
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_face_rects_for_preview_overlay() {
        let face = normalize_face_rect(100.0, 50.0, 200.0, 150.0, 800.0, 600.0).unwrap();
        assert!((face["x"].as_f64().unwrap() - 0.125).abs() < 1e-9);
        assert!((face["y"].as_f64().unwrap() - (50.0 / 600.0)).abs() < 1e-9);
        assert!((face["w"].as_f64().unwrap() - 0.25).abs() < 1e-9);
        assert!((face["h"].as_f64().unwrap() - 0.25).abs() < 1e-9);

        // Boxes that run past the frame are clipped so the overlay never maps
        // a face outside the preview surface.
        let clipped = normalize_face_rect(700.0, 550.0, 300.0, 300.0, 800.0, 600.0).unwrap();
        assert_eq!(clipped["x"], json!(0.875));
        assert_eq!(clipped["w"], json!(0.125));
        assert_eq!(clipped["h"], json!(50.0 / 600.0));

        assert!(normalize_face_rect(-300.0, 10.0, 100.0, 100.0, 800.0, 600.0).is_none());
        assert!(normalize_face_rect(0.0, 0.0, 0.0, 10.0, 800.0, 600.0).is_none());
    }

    #[test]
    fn detects_public_face_fixture_and_reports_no_face() {
        let Ok(path) = std::env::var("DUXCAMERA_TEST_FACE_BGRA") else {
            return;
        };
        let width: u32 = std::env::var("DUXCAMERA_TEST_FACE_WIDTH")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(512);
        let height: u32 = std::env::var("DUXCAMERA_TEST_FACE_HEIGHT")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(512);
        let bgra = std::fs::read(&path).unwrap();
        assert_eq!(bgra.len(), width as usize * height as usize * 4);

        let first = bst_detect_faces_bgra(width, height, &bgra).unwrap();
        let faces = first["faces"].as_array().unwrap();
        assert!(!faces.is_empty(), "public fixture must produce at least one face box");
        for face in faces {
            let x = face["x"].as_f64().unwrap();
            let y = face["y"].as_f64().unwrap();
            let w = face["w"].as_f64().unwrap();
            let h = face["h"].as_f64().unwrap();
            assert!((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y));
            assert!(w > 0.0 && h > 0.0);
            assert!(x + w <= 1.0 + 1e-9 && y + h <= 1.0 + 1e-9);
        }
        // A second call reuses the persistent helper and must agree.
        let second = bst_detect_faces_bgra(width, height, &bgra).unwrap();
        assert_eq!(first["count"], second["count"]);

        // A flat frame must report zero faces (no-face is not a pass).
        let blank = vec![128u8; width as usize * height as usize * 4];
        let none = bst_detect_faces_bgra(width, height, &blank).unwrap();
        assert_eq!(none["count"], json!(0));
        assert!(none["faces"].as_array().unwrap().is_empty());
    }
}
