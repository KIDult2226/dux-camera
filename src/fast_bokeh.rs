//! Real-time live-view portrait blur for the `serve-bokeh` helper.
//!
//! The stock `BSTAI_still` model works for photos (~125-250 ms/frame), but
//! at live preview/recording rates it blocks the camera pipeline far below
//! 30 fps. Live portrait mode therefore keeps the stock Haar face boxes and
//! applies a bounded, separable background blur outside the face ellipses so
//! preview and hardware recording stay responsive. Photo capture still uses
//! the full stock bokeh model through the helper's `bokeh` subcommand.

use std::fs::File;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use super::face_haar::{self, FaceBox};
use super::{optional_i32, read_exact_or_eof, u32_le_at, Args};

struct Scratch {
    width: usize,
    height: usize,
    y_h: Vec<u8>,
    y_b: Vec<u8>,
    uv_h: Vec<u8>,
    uv_b: Vec<u8>,
    mask: Vec<u8>,
    sums_u: Vec<u32>,
    sums_v: Vec<u32>,
}

impl Scratch {
    fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            y_h: Vec::new(),
            y_b: Vec::new(),
            uv_h: Vec::new(),
            uv_b: Vec::new(),
            mask: Vec::new(),
            sums_u: Vec::new(),
            sums_v: Vec::new(),
        }
    }

    fn ensure(&mut self, width: usize, height: usize) {
        let y_size = width * height;
        let uv_size = width * height / 2;
        if self.width != width || self.height != height {
            self.width = width;
            self.height = height;
            self.y_h.resize(y_size, 0);
            self.y_b.resize(y_size, 0);
            self.uv_h.resize(uv_size, 0);
            self.uv_b.resize(uv_size, 0);
            self.mask.resize(y_size, 255);
            let uv_w = width / 2;
            self.sums_u.resize(width.max(uv_w), 0);
            self.sums_v.resize(uv_w, 0);
        }
    }
}

fn blur_y_horizontal(src: &[u8], dst: &mut [u8], width: usize, height: usize, radius: usize) {
    let win = (2 * radius + 1) as u32;
    let r = radius;
    for y in 0..height {
        let row = &src[y * width..(y + 1) * width];
        let out = &mut dst[y * width..(y + 1) * width];
        let mut sum = row[0] as u32 * (r as u32 + 1);
        for i in 1..=r {
            sum += row[i] as u32;
        }
        out[0] = (sum / win) as u8;
        for x in 1..width {
            let left = x.saturating_sub(r + 1);
            let right = (x + r).min(width - 1);
            sum = sum - row[left] as u32 + row[right] as u32;
            out[x] = (sum / win) as u8;
        }
    }
}

fn blur_y_vertical(
    src: &[u8],
    dst: &mut [u8],
    width: usize,
    height: usize,
    radius: usize,
    sums: &mut [u32],
) {
    let win = (2 * radius + 1) as u32;
    let r = radius;
    for x in 0..width {
        let mut sum = src[x] as u32 * (r as u32 + 1);
        for yy in 1..=r {
            sum += src[yy * width + x] as u32;
        }
        sums[x] = sum;
        dst[x] = (sum / win) as u8;
    }
    for y in 1..height {
        let up = y.saturating_sub(r + 1);
        let down = (y + r).min(height - 1);
        let row_up = &src[up * width..(up + 1) * width];
        let row_down = &src[down * width..(down + 1) * width];
        let out = &mut dst[y * width..(y + 1) * width];
        for x in 0..width {
            let sum = sums[x] - row_up[x] as u32 + row_down[x] as u32;
            sums[x] = sum;
            out[x] = (sum / win) as u8;
        }
    }
}

fn blur_uv_horizontal(
    src: &[u8],
    dst: &mut [u8],
    width: usize,
    height: usize,
    radius: usize,
) {
    let win = (2 * radius + 1) as u32;
    let r = radius;
    for y in 0..height {
        let row = &src[y * width * 2..(y + 1) * width * 2];
        let out = &mut dst[y * width * 2..(y + 1) * width * 2];
        let mut su = row[0] as u32 * (r as u32 + 1);
        let mut sv = row[1] as u32 * (r as u32 + 1);
        for i in 1..=r {
            su += row[i * 2] as u32;
            sv += row[i * 2 + 1] as u32;
        }
        out[0] = (su / win) as u8;
        out[1] = (sv / win) as u8;
        for x in 1..width {
            let left = x.saturating_sub(r + 1);
            let right = (x + r).min(width - 1);
            su = su - row[left * 2] as u32 + row[right * 2] as u32;
            sv = sv - row[left * 2 + 1] as u32 + row[right * 2 + 1] as u32;
            out[x * 2] = (su / win) as u8;
            out[x * 2 + 1] = (sv / win) as u8;
        }
    }
}

fn blur_uv_vertical(
    src: &[u8],
    dst: &mut [u8],
    width: usize,
    height: usize,
    radius: usize,
    sums_u: &mut [u32],
    sums_v: &mut [u32],
) {
    let win = (2 * radius + 1) as u32;
    let r = radius;
    for x in 0..width {
        let mut su = src[x * 2] as u32 * (r as u32 + 1);
        let mut sv = src[x * 2 + 1] as u32 * (r as u32 + 1);
        for yy in 1..=r {
            su += src[yy * width * 2 + x * 2] as u32;
            sv += src[yy * width * 2 + x * 2 + 1] as u32;
        }
        sums_u[x] = su;
        sums_v[x] = sv;
        dst[x * 2] = (su / win) as u8;
        dst[x * 2 + 1] = (sv / win) as u8;
    }
    for y in 1..height {
        let up = y.saturating_sub(r + 1);
        let down = (y + r).min(height - 1);
        let row_up = &src[up * width * 2..(up + 1) * width * 2];
        let row_down = &src[down * width * 2..(down + 1) * width * 2];
        let out = &mut dst[y * width * 2..(y + 1) * width * 2];
        for x in 0..width {
            let su = sums_u[x] - row_up[x * 2] as u32 + row_down[x * 2] as u32;
            let sv = sums_v[x] - row_up[x * 2 + 1] as u32 + row_down[x * 2 + 1] as u32;
            sums_u[x] = su;
            sums_v[x] = sv;
            out[x * 2] = (su / win) as u8;
            out[x * 2 + 1] = (sv / win) as u8;
        }
    }
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn fill_face_mask(mask: &mut [u8], width: usize, height: usize, faces: &[FaceBox]) {
    mask.fill(255);
    let w = width as f32;
    let h = height as f32;
    for face in faces.iter().take(8) {
        let fx = (face.x.max(0) as f32).min(w);
        let fy = (face.y.max(0) as f32).min(h);
        let fw = (face.w.max(0) as f32).min(w - fx);
        let fh = (face.h.max(0) as f32).min(h - fy);
        if fw < 8.0 || fh < 8.0 {
            continue;
        }
        // Slightly wider than the Haar box so ears/hair stay sharp; the
        // feather band blends into the blurred background.
        let rx = fw * 0.62;
        let ry = fh * 0.74;
        let cx = fx + fw * 0.5;
        let cy = fy + fh * 0.5;
        let outer = 1.28f32;
        let outer2 = outer * outer;
        let x0 = ((cx - rx * outer).floor() as isize).clamp(0, width as isize) as usize;
        let x1 = ((cx + rx * outer).ceil() as isize).clamp(0, width as isize) as usize;
        let y0 = ((cy - ry * outer).floor() as isize).clamp(0, height as isize) as usize;
        let y1 = ((cy + ry * outer).ceil() as isize).clamp(0, height as isize) as usize;
        for y in y0..y1 {
            let dy = (y as f32 + 0.5 - cy) / ry;
            let dy2 = dy * dy;
            if dy2 >= outer2 {
                continue;
            }
            let row = &mut mask[y * width + x0..y * width + x1];
            for (i, slot) in row.iter_mut().enumerate() {
                let x = x0 + i;
                let dx = (x as f32 + 0.5 - cx) / rx;
                let f = dx * dx + dy2;
                let m = if f <= 1.0 {
                    0.0
                } else if f >= outer2 {
                    continue;
                } else {
                    smoothstep((f.sqrt() - 1.0) / (outer - 1.0))
                };
                let mv = (m * 255.0) as u8;
                if mv < *slot {
                    *slot = mv;
                }
            }
        }
    }
}

fn apply_live_bokeh(
    frame: &mut [u8],
    width: usize,
    height: usize,
    faces: &[FaceBox],
    blur_level: i32,
    scratch: &mut Scratch,
) -> bool {
    if faces.is_empty() || width < 16 || height < 16 || width % 2 != 0 || height % 2 != 0 {
        return false;
    }
    let y_size = width * height;
    let uv_size = y_size / 2;
    if frame.len() < y_size + uv_size {
        return false;
    }
    scratch.ensure(width, height);
    let uv_w = width / 2;
    let uv_h = height / 2;
    let level = blur_level.clamp(1, 100) as f32 / 100.0;
    let radius = ((width.min(height) as f32 * level / 30.0) as usize)
        .clamp(4, 32)
        .min(width / 3)
        .min(height / 3);
    fill_face_mask(&mut scratch.mask, width, height, faces);
    blur_y_horizontal(
        &frame[..y_size],
        &mut scratch.y_h,
        width,
        height,
        radius,
    );
    blur_y_vertical(
        &scratch.y_h,
        &mut scratch.y_b,
        width,
        height,
        radius,
        &mut scratch.sums_u[..width],
    );
    blur_uv_horizontal(
        &frame[y_size..y_size + uv_size],
        &mut scratch.uv_h,
        uv_w,
        uv_h,
        radius.min(uv_w.saturating_sub(1) / 2).max(1),
    );
    blur_uv_vertical(
        &scratch.uv_h,
        &mut scratch.uv_b,
        uv_w,
        uv_h,
        radius.min(uv_w.saturating_sub(1) / 2).max(1),
        &mut scratch.sums_u[..uv_w],
        &mut scratch.sums_v[..uv_w],
    );
    for i in 0..y_size {
        let m = scratch.mask[i] as u32;
        let orig = frame[i] as u32;
        let blur = scratch.y_b[i] as u32;
        frame[i] = ((orig * (255 - m) + blur * m + 127) / 255) as u8;
    }
    let uv_start = y_size;
    for y in 0..uv_h {
        let mask_row0 = (y * 2) * width;
        let mask_row1 = (y * 2 + 1) * width;
        for x in 0..uv_w {
            let m = (scratch.mask[mask_row0 + x * 2] as u32
                + scratch.mask[mask_row0 + x * 2 + 1] as u32
                + scratch.mask[mask_row1 + x * 2] as u32
                + scratch.mask[mask_row1 + x * 2 + 1] as u32
                + 2)
                / 4;
            let idx = uv_start + (y * uv_w + x) * 2;
            for c in 0..2 {
                let orig = frame[idx + c] as u32;
                let blur = scratch.uv_b[(y * uv_w + x) * 2 + c] as u32;
                frame[idx + c] = ((orig * (255 - m) + blur * m + 127) / 255) as u8;
            }
        }
    }
    true
}

struct Detector {
    tx: Sender<(Vec<u8>, usize, usize)>,
    rx: Receiver<Vec<FaceBox>>,
    width: usize,
    height: usize,
}

impl Detector {
    fn spawn(cascade: face_haar::Cascade) -> Self {
        let (tx, job_rx) = mpsc::channel::<(Vec<u8>, usize, usize)>();
        let (res_tx, rx) = mpsc::channel::<Vec<FaceBox>>();
        let _ = thread::Builder::new()
            .name("fast-bokeh-faces".into())
            .spawn(move || {
                while let Ok((y, width, height)) = job_rx.recv() {
                    let faces = face_haar::detect_y(&cascade, &y, width, height);
                    if res_tx.send(faces).is_err() {
                        break;
                    }
                }
            });
        Self {
            tx,
            rx,
            width: 0,
            height: 0,
        }
    }
}

pub fn serve(args: &Args, mut stdout: File) -> Result<(), String> {
    let assets_dir = args
        .map
        .get("assets-dir")
        .map(PathBuf::from)
        .ok_or_else(|| "missing --assets-dir".to_string())?;
    let cascade_path = args
        .map
        .get("face-cascade")
        .map(PathBuf::from)
        .unwrap_or_else(|| assets_dir.join("face.xml"));
    let _ = optional_i32(args, "blur-level", 50);
    stdout
        .write_all(b"{\"ready\":true,\"mode\":\"bokeh-live\",\"frame_type\":1}\n")
        .and_then(|_| stdout.flush())
        .map_err(|e| format!("write ready: {e}"))?;
    let mut stdin = io::stdin().lock();
    let mut cached_faces: Vec<FaceBox> = Vec::new();
    let mut empty_streak = 0u32;
    let mut detector: Option<Detector> = None;
    let mut frame_no: u64 = 0;
    let mut frame = Vec::new();
    let mut scratch = Scratch::new();
    loop {
        let mut header = [0u8; 16];
        if !read_exact_or_eof(&mut stdin, &mut header)
            .map_err(|e| format!("read header: {e}"))?
        {
            break;
        }
        let width = u32_le_at(&header, 0) as usize;
        let height = u32_le_at(&header, 4) as usize;
        let blur = u32_le_at(&header, 8) as i32;
        let frame_len = width.saturating_mul(height).saturating_mul(3) / 2;
        if width == 0 || height == 0 || width > 8192 || height > 4096 {
            return Err(format!("bad frame size {width}x{height}"));
        }
        if frame.len() != frame_len {
            frame.resize(frame_len, 0);
        }
        read_exact_or_eof(&mut stdin, &mut frame).map_err(|e| format!("read frame: {e}"))?;
        let need_detector = detector
            .as_ref()
            .map(|d| d.width != width || d.height != height)
            .unwrap_or(true);
        if need_detector {
            // First frame (or a resolution change): detect once so the
            // initial frame already knows the face boxes, then hand the Haar
            // search to a background thread so live frames never block on it.
            drop(detector.take());
            let cascade_loaded =
                face_haar::Cascade::load(&cascade_path).map_err(|e| e.to_string())?;
            cached_faces = face_haar::detect_y(
                &cascade_loaded,
                &frame[..width * height],
                width,
                height,
            );
            let mut d = Detector::spawn(cascade_loaded);
            d.width = width;
            d.height = height;
            detector = Some(d);
            empty_streak = 0;
        } else if let Some(d) = detector.as_mut() {
            while let Ok(faces) = d.rx.try_recv() {
                if !faces.is_empty() {
                    cached_faces = faces;
                    empty_streak = 0;
                } else if !cached_faces.is_empty() {
                    empty_streak += 1;
                    if empty_streak >= 6 {
                        cached_faces.clear();
                    }
                }
            }
            // ~0.4 s at 30 fps: boxes stay fresh without per-frame Haar cost.
            if frame_no % 12 == 0 {
                let _ = d.tx.send((
                    frame[..width * height].to_vec(),
                    width,
                    height,
                ));
            }
        }
        frame_no += 1;
        let face_num = cached_faces.len().min(8) as i32;
        let (ret, out_len): (i32, u32) = if face_num == 0 {
            (-100, 0u32)
        } else if apply_live_bokeh(
            &mut frame,
            width,
            height,
            &cached_faces,
            blur,
            &mut scratch,
        ) {
            (0, frame_len as u32)
        } else {
            (-101, 0u32)
        };
        let mut response = [0u8; 12];
        response[0..4].copy_from_slice(&ret.to_le_bytes());
        response[4..8].copy_from_slice(&face_num.to_le_bytes());
        response[8..12].copy_from_slice(&out_len.to_le_bytes());
        stdout
            .write_all(&response)
            .and_then(|_| {
                if out_len > 0 {
                    stdout.write_all(&frame)
                } else {
                    Ok(())
                }
            })
            .and_then(|_| stdout.flush())
            .map_err(|e| format!("write response: {e}"))?;
    }
    Ok(())
}
