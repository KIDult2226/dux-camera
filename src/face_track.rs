//! Optional Haar face-box tracker + clean-room beauty warp dispatcher.
//! Shared by the Dux camera backend and the system camera broker; when the
//! firmware has no stock face-detection plugin this still gives the
//! extended front-camera controls a real, deterministic effect.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::face_haar::{self, Cascade, FaceBox};

struct Tracker {
    cascade: Option<Cascade>,
    last: Option<FaceBox>,
    last_scan: Instant,
    last_width: usize,
    last_height: usize,
}

static TRACKER: OnceLock<Mutex<Tracker>> = OnceLock::new();

fn assets_root() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("DUXCAMERA_STOCK_ASSETS") {
        if !value.is_empty() {
            let p = PathBuf::from(value);
            if p.join("face.xml").is_file() {
                return Some(p);
            }
        }
    }
    let mut roots = Vec::new();
    if let Some(value) = std::env::var_os("DUXCAMERA_STOCK_DIR") {
        if !value.is_empty() {
            roots.push(PathBuf::from(value));
        }
    }
    roots.push(PathBuf::from("/var/lib/y900-camera/stock"));
    roots.push(PathBuf::from("/home/kidult226/.local/share/dux-camera/stock"));
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(PathBuf::from(home).join(".local/share/dux-camera/stock"));
    }
    for root in roots {
        let p = root.join("assets");
        if p.join("face.xml").is_file() {
            return Some(p);
        }
    }
    None
}

pub fn warmup() {
    let _ = tracker();
}

fn tracker() -> &'static Mutex<Tracker> {
    TRACKER.get_or_init(|| {
        let cascade = assets_root()
            .map(|root| root.join("face.xml"))
            .and_then(|path| Cascade::load(&path).ok());
        Mutex::new(Tracker {
            cascade,
            last: None,
            last_scan: Instant::now() - Duration::from_secs(10),
            last_width: 0,
            last_height: 0,
        })
    })
}

fn gray_small(bgra: &[u8], width: usize, height: usize, step: usize) -> (usize, usize, Vec<u8>) {
    let sw = (width / step).max(1);
    let sh = (height / step).max(1);
    let mut out = vec![0u8; sw * sh];
    for y in 0..sh {
        let sy = (y * step).min(height - 1);
        let row = &bgra[sy * width * 4..];
        for x in 0..sw {
            let sx = (x * step).min(width - 1);
            let px = &row[sx * 4..sx * 4 + 4];
            out[y * sw + x] = ((54 * px[2] as u32 + 183 * px[1] as u32 + 19 * px[0] as u32) >> 8) as u8;
        }
    }
    (sw, sh, out)
}

/// Returns the largest detected face box in full-frame BGRA pixel coords.
/// Scans are throttled because the frame loop may run at 30 fps.
pub fn detect_face(
    bgra: &[u8],
    width: usize,
    height: usize,
    force: bool,
) -> Option<(i32, i32, i32, i32)> {
    if width < 40 || height < 40 || bgra.len() < width * height * 4 {
        return None;
    }
    let mut t = tracker().lock().unwrap_or_else(|p| p.into_inner());
    if t.cascade.is_none() {
        return None;
    }
    let now = Instant::now();
    if !force
        && t.last_width == width
        && t.last_height == height
        && now.duration_since(t.last_scan) < Duration::from_millis(280)
    {
        return t.last.as_ref().map(|b| (b.x, b.y, b.w, b.h));
    }
    let step = ((width + 319) / 320).max(1);
    let (sw, sh, gray) = gray_small(bgra, width, height, step);
    let faces = t
        .cascade
        .as_ref()
        .map(|cascade| face_haar::detect_y(cascade, &gray, sw, sh))
        .unwrap_or_default();
    let best = faces.into_iter().max_by_key(|f| f.w as i64 * f.h as i64);
    let mapped = best.map(|f| FaceBox {
        x: f.x * step as i32,
        y: f.y * step as i32,
        w: f.w * step as i32,
        h: f.h * step as i32,
    });
    t.last_scan = now;
    t.last_width = width;
    t.last_height = height;
    t.last = mapped.clone();
    mapped.map(|b| (b.x, b.y, b.w, b.h))
}

#[allow(clippy::too_many_arguments)]
pub fn apply_warp(
    bgra: &mut [u8],
    width: usize,
    height: usize,
    eye_size: f32,
    face_width: f32,
    hairline: f32,
    forehead: f32,
    jaw: f32,
    matte: f32,
) -> bool {
    let geometry = eye_size > 0.001
        || face_width > 0.001
        || hairline > 0.001
        || forehead > 0.001
        || jaw > 0.001;
    let face = if geometry {
        detect_face(bgra, width, height, false)
    } else {
        None
    };
    if geometry && face.is_none() && matte <= 0.001 {
        return false;
    }
    crate::beauty::shape_bgra(
        bgra, width, height, face, eye_size, face_width, hairline, forehead, jaw, matte,
    )
}

/// Applies the same warp fallback to an in-memory JPEG (broker photo path).
#[allow(clippy::too_many_arguments)]
pub fn warp_jpeg(
    bytes: &mut Vec<u8>,
    eye_size: f32,
    face_width: f32,
    hairline: f32,
    forehead: f32,
    jaw: f32,
    matte: f32,
) -> Result<(), String> {
    let active = eye_size > 0.001
        || face_width > 0.001
        || hairline > 0.001
        || forehead > 0.001
        || jaw > 0.001
        || matte > 0.001;
    if !active {
        return Ok(());
    }
    let (w, h, nv21) = crate::beauty::jpeg_to_nv21_mem(bytes)?;
    let mut bgra = vec![0u8; w * h * 4];
    crate::nv12::nv21_to_bgra_bt601_into(&nv21, w, h, &mut bgra);
    if !apply_warp(
        &mut bgra, w, h, eye_size, face_width, hairline, forehead, jaw, matte,
    ) {
        return Ok(());
    }
    let mut warped_nv21 = Vec::new();
    crate::nv12::bgra_to_nv21_bt601_into(&bgra, w, h, &mut warped_nv21);
    let encoded = crate::beauty::nv21_to_jpeg_mem(&warped_nv21, w, h, 95)?;
    *bytes = encoded;
    Ok(())
}
