//! Minimal OpenCV old-style Haar cascade evaluator for the stock `face.xml`
//! (stump-based 20x20 gentle adaboost frontal face detector).
//!
//! Only the subset needed by this XML is implemented: 20x20 windows, 2- or
//! 3-rectangle upright HAAR features, stump weak classifiers and variance
//! normalization matching `HaarEvaluator::setWindow` / `predictOrderedStump`.

use std::fs;
use std::path::Path;

#[derive(Clone, Copy)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    weight: f32,
}

#[derive(Clone)]
struct Feature {
    rects: Vec<Rect>,
}

#[derive(Clone, Copy)]
struct Weak {
    feature: usize,
    threshold: f32,
    left: f32,
    right: f32,
}

struct Stage {
    threshold: f32,
    weaks: Vec<Weak>,
}

pub struct Cascade {
    width: i32,
    height: i32,
    features: Vec<Feature>,
    stages: Vec<Stage>,
}

#[derive(Clone, Debug)]
pub struct FaceBox {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

fn find<'a>(hay: &'a str, needle: &str, from: usize) -> Option<(usize, usize)> {
    let rel = hay[from..].find(needle)?;
    let start = from + rel;
    Some((start, start + needle.len()))
}

fn between<'a>(hay: &'a str, start_tag: &str, end_tag: &str, from: usize) -> Option<(&'a str, usize)> {
    let (_, start) = find(hay, start_tag, from)?;
    let (end, after) = find(hay, end_tag, start)?;
    Some((&hay[start..end], after))
}

fn parse_tag_text<'a>(hay: &'a str, tag: &str, from: usize) -> Option<(&'a str, usize)> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    between(hay, &open, &close, from)
}

fn parse_f32_tokens(text: &str) -> Result<Vec<f32>, String> {
    text.split_whitespace()
        .map(|t| t.parse::<f32>().map_err(|_| format!("bad float {t:?}")))
        .collect()
}

impl Cascade {
    pub fn load(path: &Path) -> Result<Self, String> {
        let xml = fs::read_to_string(path)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        let cascade_start = xml.find("<cascade").ok_or("face.xml: no <cascade>")?;
        let cascade_end = xml[cascade_start..]
            .find("</cascade>")
            .map(|p| cascade_start + p)
            .unwrap_or(xml.len());
        let c = &xml[cascade_start..cascade_end];
        let width = parse_tag_text(c, "width", 0)
            .and_then(|(t, _)| t.trim().parse::<i32>().ok())
            .ok_or("face.xml: no width")?;
        let height = parse_tag_text(c, "height", 0)
            .and_then(|(t, _)| t.trim().parse::<i32>().ok())
            .ok_or("face.xml: no height")?;

        let features_start = c.find("<features>").ok_or("face.xml: no features")?;
        let features_end = c[features_start..]
            .find("</features>")
            .map(|p| features_start + p)
            .ok_or("face.xml: bad features")?;
        let mut features = Vec::new();
        let mut pos = features_start;
        while let Some((rects_rel, _)) = find(c, "<rects>", pos) {
            if rects_rel >= features_end {
                break;
            }
            let rects_end = c[rects_rel..]
                .find("</rects>")
                .map(|p| rects_rel + p)
                .ok_or("face.xml: bad rects")?;
            let block = &c[rects_rel..rects_end];
            let mut rects = Vec::new();
            let mut rpos = 0;
            while let Some((rs, re)) = find(block, "<_>", rpos) {
                let rend = block[re..]
                    .find("</_>")
                    .map(|p| re + p)
                    .ok_or("face.xml: bad rect entry")?;
                let toks = parse_f32_tokens(&block[re..rend])?;
                if toks.len() >= 5 {
                    rects.push(Rect {
                        x: toks[0] as i32,
                        y: toks[1] as i32,
                        w: toks[2] as i32,
                        h: toks[3] as i32,
                        weight: toks[4],
                    });
                }
                rpos = rend + 4;
                let _ = rs;
            }
            if !rects.is_empty() {
                features.push(Feature { rects });
            }
            pos = rects_end + 8;
        }

        let stages_start = c.find("<stages>").ok_or("face.xml: no stages")?;
        let stages_end = c[stages_start..]
            .find("</stages>")
            .map(|p| stages_start + p)
            .ok_or("face.xml: bad stages")?;
        let mut stages = Vec::new();
        let mut spos = stages_start;
        while let Some((th_rel, th_after)) = find(c, "<stageThreshold>", spos) {
            if th_rel >= stages_end {
                break;
            }
            let th_end = c[th_after..]
                .find("</stageThreshold>")
                .map(|p| th_after + p)
                .ok_or("face.xml: bad stage threshold")?;
            let threshold: f32 = c[th_after..th_end]
                .trim()
                .parse()
                .map_err(|_| "face.xml: bad stage threshold value")?;
            let (weak_block, weak_after) =
                between(c, "<weakClassifiers>", "</weakClassifiers>", th_end)
                    .ok_or("face.xml: no weakClassifiers")?;
            let mut weaks = Vec::new();
            let mut wpos = 0;
            while let Some((ins_rel, _)) = find(weak_block, "<internalNodes>", wpos) {
                let ins_end = weak_block[ins_rel..]
                    .find("</internalNodes>")
                    .map(|p| ins_rel + p)
                    .ok_or("face.xml: bad internalNodes")?;
                let ins_start = ins_rel + "<internalNodes>".len();
                let ins = parse_f32_tokens(&weak_block[ins_start..ins_end])?;
                let (leaf_block, _leaf_end) = parse_tag_text(weak_block, "leafValues", ins_end)
                    .ok_or("face.xml: no leafValues")?;
                let leaf = parse_f32_tokens(leaf_block)?;
                if ins.len() >= 4 && leaf.len() >= 2 {
                    weaks.push(Weak {
                        feature: ins[2] as usize,
                        threshold: ins[3],
                        left: leaf[0],
                        right: leaf[1],
                    });
                }
                wpos = ins_end + 15;
            }
            stages.push(Stage { threshold, weaks });
            spos = weak_after;
        }
        if features.is_empty() || stages.is_empty() {
            return Err(format!(
                "face.xml: parsed {} features, {} stages",
                features.len(),
                stages.len()
            ));
        }
        Ok(Cascade {
            width,
            height,
            features,
            stages,
        })
    }

    fn rect_sum(ii: &[i64], stride: usize, x: usize, y: usize, w: usize, h: usize) -> i64 {
        let x1 = x + w;
        let y1 = y + h;
        ii[y1 * stride + x1] - ii[y * stride + x1] - ii[y1 * stride + x] + ii[y * stride + x]
    }

    fn eval_window(
        &self,
        ii: &[i64],
        sqii: &[i64],
        stride: usize,
        x: usize,
        y: usize,
    ) -> Option<f32> {
        let w = self.width as usize;
        let h = self.height as usize;
        if w < 3 || h < 3 {
            return None;
        }
        let nx = x + 1;
        let ny = y + 1;
        let nw = w - 2;
        let nh = h - 2;
        let sum = Self::rect_sum(ii, stride, nx, ny, nw, nh);
        let sq = Self::rect_sum(sqii, stride, nx, ny, nw, nh);
        let area = (nw * nh) as f64;
        let nf = area * (sq as f64) - (sum as f64) * (sum as f64);
        if nf <= 0.0 {
            return None;
        }
        let inv_norm = 1.0 / nf.sqrt();
        // OpenCV rejects low-variance windows: area / stddev > 0.1 (stddev < 10).
        if area * inv_norm > 0.1 {
            return None;
        }
        let mut final_score = 0.0f32;
        for stage in &self.stages {
            let mut total = 0.0f32;
            for weak in &stage.weaks {
                let feature = self.features.get(weak.feature)?;
                let mut raw = 0.0f32;
                for rect in &feature.rects {
                    let rx = x as i32 + rect.x;
                    let ry = y as i32 + rect.y;
                    if rx < 0 || ry < 0 {
                        return None;
                    }
                    let rsum = Self::rect_sum(
                        ii,
                        stride,
                        rx as usize,
                        ry as usize,
                        rect.w as usize,
                        rect.h as usize,
                    );
                    raw += rect.weight * rsum as f32;
                }
                let value = raw * inv_norm as f32;
                total += if value < weak.threshold {
                    weak.left
                } else {
                    weak.right
                };
            }
            if total < stage.threshold {
                return None;
            }
            final_score = total;
        }
        Some(final_score)
    }
}

fn resize_gray(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    let mut out = vec![0u8; dw * dh];
    for y in 0..dh {
        let fy = ((y as f32 + 0.5) * sh as f32 / dh as f32 - 0.5).max(0.0);
        let y0 = (fy as usize).min(sh - 1);
        let y1 = (y0 + 1).min(sh - 1);
        let wy = fy - y0 as f32;
        for x in 0..dw {
            let fx = ((x as f32 + 0.5) * sw as f32 / dw as f32 - 0.5).max(0.0);
            let x0 = (fx as usize).min(sw - 1);
            let x1 = (x0 + 1).min(sw - 1);
            let wx = fx - x0 as f32;
            let p00 = src[y0 * sw + x0] as f32;
            let p01 = src[y0 * sw + x1] as f32;
            let p10 = src[y1 * sw + x0] as f32;
            let p11 = src[y1 * sw + x1] as f32;
            let v = p00 * (1.0 - wx) * (1.0 - wy)
                + p01 * wx * (1.0 - wy)
                + p10 * (1.0 - wx) * wy
                + p11 * wx * wy;
            out[y * dw + x] = v.clamp(0.0, 255.0) as u8;
        }
    }
    out
}

pub fn detect_y(cascade: &Cascade, y: &[u8], width: usize, height: usize) -> Vec<FaceBox> {
    if width == 0 || height == 0 || y.len() < width * height {
        return Vec::new();
    }
    let win_w = cascade.width as usize;
    let win_h = cascade.height as usize;
    if win_w == 0 || win_h == 0 || width < win_w || height < win_h {
        return Vec::new();
    }
    // Work on <=480px long edge first: 1600x1200 becomes 480x360, fast enough
    // for the photo post-processing path while keeping faces >= ~60px in the
    // original image detectable.
    let max_dim = 480.0f32;
    let base_scale = (max_dim / width.max(height) as f32).min(1.0);
    let bw = ((width as f32 * base_scale).round() as usize).max(win_w);
    let bh = ((height as f32 * base_scale).round() as usize).max(win_h);
    let base = resize_gray(y, width, height, bw, bh);

    let mut candidates: Vec<(f32, FaceBox)> = Vec::new();
    let mut scale = 1.0f32;
    let min_scale = (win_w as f32 / bw as f32).max(win_h as f32 / bh as f32);
    while scale >= min_scale && scale > 0.0 {
        let sw = ((bw as f32 * scale).round() as usize).max(win_w);
        let sh = ((bh as f32 * scale).round() as usize).max(win_h);
        if sw < win_w || sh < win_h {
            break;
        }
        let gray = if sw == bw && sh == bh {
            base.clone()
        } else {
            resize_gray(&base, bw, bh, sw, sh)
        };
        let stride = sw + 1;
        let mut ii = vec![0i64; stride * (sh + 1)];
        let mut sqii = vec![0i64; stride * (sh + 1)];
        for yy in 0..sh {
            let mut row_sum = 0i64;
            let mut row_sq = 0i64;
            for xx in 0..sw {
                let v = gray[yy * sw + xx] as i64;
                row_sum += v;
                row_sq += v * v;
                let idx = (yy + 1) * stride + (xx + 1);
                ii[idx] = ii[yy * stride + (xx + 1)] + row_sum;
                sqii[idx] = sqii[yy * stride + (xx + 1)] + row_sq;
            }
        }
        let step = 2usize;
        let max_x = sw.saturating_sub(win_w);
        let max_y = sh.saturating_sub(win_h);
        let mut y0 = 0usize;
        while y0 <= max_y {
            let mut x0 = 0usize;
            while x0 <= max_x {
                if let Some(score) = cascade.eval_window(&ii, &sqii, stride, x0, y0) {
                    let sx = x0 as f32 / scale / base_scale;
                    let sy = y0 as f32 / scale / base_scale;
                    let ww = win_w as f32 / scale / base_scale;
                    let hh = win_h as f32 / scale / base_scale;
                    candidates.push((
                        score,
                        FaceBox {
                            x: sx.round() as i32,
                            y: sy.round() as i32,
                            w: ww.round() as i32,
                            h: hh.round() as i32,
                        },
                    ));
                }
                x0 += step;
            }
            y0 += step;
        }
        scale /= 1.15;
        if sw == win_w || sh == win_h {
            break;
        }
    }
    // Group overlapping scale/window hits and keep groups supported by at
    // least two windows; this filters isolated low-confidence stump hits.
    candidates.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let overlap_ratio = |a: &FaceBox, b: &FaceBox| -> f64 {
        let ix1 = a.x.max(b.x);
        let iy1 = a.y.max(b.y);
        let ix2 = (a.x + a.w).min(b.x + b.w);
        let iy2 = (a.y + a.h).min(b.y + b.h);
        let iw = (ix2 - ix1).max(0) as f64;
        let ih = (iy2 - iy1).max(0) as f64;
        let inter = iw * ih;
        let aa = a.w as f64 * a.h as f64;
        let ba = b.w as f64 * b.h as f64;
        let union = aa + ba - inter;
        let iou = if union > 0.0 { inter / union } else { 0.0 };
        let min_area = aa.min(ba);
        let cover = if min_area > 0.0 { inter / min_area } else { 0.0 };
        iou.max(cover * 0.5)
    };
    let mut selected: Vec<FaceBox> = Vec::new();
    let mut used = vec![false; candidates.len()];
    for i in 0..candidates.len() {
        if used[i] {
            continue;
        }
        let mut members = vec![i];
        for j in (i + 1)..candidates.len() {
            if !used[j] && overlap_ratio(&candidates[i].1, &candidates[j].1) > 0.3 {
                members.push(j);
            }
        }
        for &m in &members {
            used[m] = true;
        }
        if members.len() < 2 {
            continue;
        }
        selected.push(candidates[i].1.clone());
        if selected.len() >= 8 {
            break;
        }
    }
    selected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_astronaut_face() {
        let xml = match std::env::var("DUX_FACE_XML") {
            Ok(v) => v,
            Err(_) => return,
        };
        let img = match std::env::var("DUX_FACE_Y") {
            Ok(v) => v,
            Err(_) => return,
        };
        let cascade = Cascade::load(Path::new(&xml)).unwrap();
        let y = fs::read(&img).unwrap();
        let w: usize = std::env::var("DUX_FACE_W").ok().and_then(|v| v.parse().ok()).unwrap_or(512);
        let h: usize = std::env::var("DUX_FACE_H").ok().and_then(|v| v.parse().ok()).unwrap_or(512);
        let faces = detect_y(&cascade, &y, w, h);
        eprintln!("faces: {faces:?}");
        if w == 512 && h == 512 {
            assert!(!faces.is_empty());
            assert!(faces.iter().any(|f| (f.x - 176).abs() < 30 && (f.y - 65).abs() < 30));
        }
    }
}
