//! CPU beauty bake that mirrors `quickshell/Common/Shaders/beauty.frag`.
//! JPEG files are decoded/encoded with libjpeg-turbo; video BGRA frames are
//! filtered in place before NV12 conversion and Iris encoding.

use std::ffi::{c_char, c_int, c_void, CString};

extern "C" {
    fn dx_flip_jpeg_file(
        path: *const c_char,
        err: *mut c_char,
        err_len: usize,
    ) -> c_int;
    fn dx_beauty_bgra(
        bgra: *mut u8,
        width: c_int,
        height: c_int,
        smooth: f32,
        whiten: f32,
        rosy: f32,
        warmth: f32,
        saturation: f32,
        mode: c_int,
    );
    fn dx_denoise_bgra(bgra: *mut u8, width: c_int, height: c_int);
    fn dx_beauty_shape_bgra(
        bgra: *mut u8,
        width: c_int,
        height: c_int,
        face_x: c_int,
        face_y: c_int,
        face_w: c_int,
        face_h: c_int,
        eye_size: f32,
        face_width: f32,
        hairline: f32,
        forehead: f32,
        jaw: f32,
        matte: f32,
    );
    fn dx_beauty_jpeg_file(
        path: *const c_char,
        smooth: f32,
        whiten: f32,
        rosy: f32,
        warmth: f32,
        saturation: f32,
        mode: c_int,
        err: *mut c_char,
        err_len: usize,
    ) -> c_int;
    fn dx_jpeg_to_nv12_file(
        src: *const c_char,
        dst: *const c_char,
        out_width: *mut c_int,
        out_height: *mut c_int,
        err: *mut c_char,
        err_len: usize,
    ) -> c_int;
    fn dx_nv12_to_jpeg_file(
        src: *const c_char,
        width: c_int,
        height: c_int,
        dst: *const c_char,
        quality: c_int,
        err: *mut c_char,
        err_len: usize,
    ) -> c_int;
    fn dx_jpeg_to_nv21_file(
        src: *const c_char,
        dst: *const c_char,
        out_width: *mut c_int,
        out_height: *mut c_int,
        err: *mut c_char,
        err_len: usize,
    ) -> c_int;
    fn dx_nv21_to_jpeg_file(
        src: *const c_char,
        width: c_int,
        height: c_int,
        dst: *const c_char,
        quality: c_int,
        err: *mut c_char,
        err_len: usize,
    ) -> c_int;
    fn dx_jpeg_to_nv21_mem(
        jpg: *const u8,
        jpg_len: usize,
        out_nv21: *mut *mut u8,
        out_len: *mut usize,
        out_width: *mut c_int,
        out_height: *mut c_int,
        err: *mut c_char,
        err_len: usize,
    ) -> c_int;
    fn dx_nv21_to_jpeg_mem(
        nv21: *const u8,
        nv21_len: usize,
        width: c_int,
        height: c_int,
        quality: c_int,
        out_jpeg: *mut *mut u8,
        out_len: *mut usize,
        err: *mut c_char,
        err_len: usize,
    ) -> c_int;
    fn dx_free_buffer(ptr: *mut c_void);
}

fn c_error(err: &[c_char; 256]) -> String {
    let bytes: Vec<u8> = err
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).trim().to_string()
}

pub fn flip_jpeg_file(path: &str) -> Result<(), String> {
    let c_path = CString::new(path).map_err(|_| "invalid JPEG path".to_string())?;
    let mut err = [0 as c_char; 256];
    let rc = unsafe { dx_flip_jpeg_file(c_path.as_ptr(), err.as_mut_ptr(), err.len()) };
    if rc != 0 {
        return Err(format!("flip_jpeg: {}", c_error(&err)));
    }
    Ok(())
}

pub fn jpeg_to_nv12_file(src: &str, dst: &str) -> Result<(usize, usize), String> {
    let c_src = CString::new(src).map_err(|_| "invalid source path".to_string())?;
    let c_dst = CString::new(dst).map_err(|_| "invalid destination path".to_string())?;
    let mut width: c_int = 0;
    let mut height: c_int = 0;
    let mut err = [0 as c_char; 256];
    let rc = unsafe {
        dx_jpeg_to_nv12_file(
            c_src.as_ptr(),
            c_dst.as_ptr(),
            &mut width,
            &mut height,
            err.as_mut_ptr(),
            err.len(),
        )
    };
    if rc != 0 {
        return Err(format!("jpeg_to_nv12: {}", c_error(&err)));
    }
    if width <= 0 || height <= 0 {
        return Err("jpeg_to_nv12: invalid dimensions".into());
    }
    Ok((width as usize, height as usize))
}

pub fn nv12_to_jpeg_file(src: &str, width: usize, height: usize, dst: &str, quality: i32) -> Result<(), String> {
    let c_src = CString::new(src).map_err(|_| "invalid source path".to_string())?;
    let c_dst = CString::new(dst).map_err(|_| "invalid destination path".to_string())?;
    let mut err = [0 as c_char; 256];
    let rc = unsafe {
        dx_nv12_to_jpeg_file(
            c_src.as_ptr(),
            width as c_int,
            height as c_int,
            c_dst.as_ptr(),
            quality as c_int,
            err.as_mut_ptr(),
            err.len(),
        )
    };
    if rc != 0 {
        return Err(format!("nv12_to_jpeg: {}", c_error(&err)));
    }
    Ok(())
}

pub fn jpeg_to_nv21_file(src: &str, dst: &str) -> Result<(usize, usize), String> {
    let c_src = CString::new(src).map_err(|_| "invalid JPEG path".to_string())?;
    let c_dst = CString::new(dst).map_err(|_| "invalid NV21 path".to_string())?;
    let mut width: c_int = 0;
    let mut height: c_int = 0;
    let mut err = [0 as c_char; 256];
    let rc = unsafe {
        dx_jpeg_to_nv21_file(
            c_src.as_ptr(),
            c_dst.as_ptr(),
            &mut width,
            &mut height,
            err.as_mut_ptr(),
            err.len(),
        )
    };
    if rc != 0 {
        return Err(format!("jpeg_to_nv21: {}", c_error(&err)));
    }
    if width <= 0 || height <= 0 {
        return Err("jpeg_to_nv21: invalid dimensions".into());
    }
    Ok((width as usize, height as usize))
}

pub fn jpeg_to_nv21_mem(jpg: &[u8]) -> Result<(usize, usize, Vec<u8>), String> {
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut len = 0usize;
    let mut width: c_int = 0;
    let mut height: c_int = 0;
    let mut err = [0 as c_char; 256];
    let rc = unsafe {
        dx_jpeg_to_nv21_mem(
            jpg.as_ptr(),
            jpg.len(),
            &mut ptr,
            &mut len,
            &mut width,
            &mut height,
            err.as_mut_ptr(),
            err.len(),
        )
    };
    if rc != 0 || ptr.is_null() {
        if !ptr.is_null() {
            unsafe { dx_free_buffer(ptr.cast()) };
        }
        return Err(format!("jpeg_to_nv21_mem: {}", c_error(&err)));
    }
    let out = unsafe { std::slice::from_raw_parts(ptr, len).to_vec() };
    unsafe { dx_free_buffer(ptr.cast()) };
    if width < 2 || height < 2 {
        return Err("jpeg_to_nv21_mem: invalid dimensions".into());
    }
    Ok((width as usize, height as usize, out))
}

pub fn nv21_to_jpeg_mem(
    nv21: &[u8],
    width: usize,
    height: usize,
    quality: i32,
) -> Result<Vec<u8>, String> {
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut len = 0usize;
    let mut err = [0 as c_char; 256];
    let rc = unsafe {
        dx_nv21_to_jpeg_mem(
            nv21.as_ptr(),
            nv21.len(),
            width as c_int,
            height as c_int,
            quality as c_int,
            &mut ptr,
            &mut len,
            err.as_mut_ptr(),
            err.len(),
        )
    };
    if rc != 0 || ptr.is_null() {
        if !ptr.is_null() {
            unsafe { dx_free_buffer(ptr.cast()) };
        }
        return Err(format!("nv21_to_jpeg_mem: {}", c_error(&err)));
    }
    let out = unsafe { std::slice::from_raw_parts(ptr, len).to_vec() };
    unsafe { dx_free_buffer(ptr.cast()) };
    Ok(out)
}

pub fn nv21_to_jpeg_file(
    src: &str,
    width: usize,
    height: usize,
    dst: &str,
    quality: i32,
) -> Result<(), String> {
    let c_src = CString::new(src).map_err(|_| "invalid NV21 path".to_string())?;
    let c_dst = CString::new(dst).map_err(|_| "invalid JPEG path".to_string())?;
    let mut err = [0 as c_char; 256];
    let rc = unsafe {
        dx_nv21_to_jpeg_file(
            c_src.as_ptr(),
            width as c_int,
            height as c_int,
            c_dst.as_ptr(),
            quality as c_int,
            err.as_mut_ptr(),
            err.len(),
        )
    };
    if rc != 0 {
        return Err(format!("nv21_to_jpeg: {}", c_error(&err)));
    }
    Ok(())
}


/// Applies the clean-room facial shape / matte fallback. The stock Meishe
/// engine shipped in this firmware has no face-detection plugin, so its
/// advanced beauty parameters are unavailable; these effects use the Haar
/// face box from `face_track` instead.
#[allow(clippy::too_many_arguments)]
pub fn shape_bgra(
    bgra: &mut [u8],
    width: usize,
    height: usize,
    face: Option<(i32, i32, i32, i32)>,
    eye_size: f32,
    face_width: f32,
    hairline: f32,
    forehead: f32,
    jaw: f32,
    matte: f32,
) -> bool {
    let active = eye_size > 0.001
        || face_width > 0.001
        || hairline > 0.001
        || forehead > 0.001
        || jaw > 0.001
        || matte > 0.001;
    if !active || width < 2 || height < 2 || bgra.len() < width * height * 4 {
        return false;
    }
    let (fx, fy, fw, fh) = face.unwrap_or((0, 0, 0, 0));
    unsafe {
        dx_beauty_shape_bgra(
            bgra.as_mut_ptr(),
            width as c_int,
            height as c_int,
            fx as c_int,
            fy as c_int,
            fw as c_int,
            fh as c_int,
            eye_size.clamp(0.0, 1.0),
            face_width.clamp(0.0, 1.0),
            hairline.clamp(0.0, 1.0),
            forehead.clamp(0.0, 1.0),
            jaw.clamp(0.0, 1.0),
            matte.clamp(0.0, 1.0),
        );
    }
    true
}

pub fn denoise_bgra(bgra: &mut [u8], width: usize, height: usize) {
    if width < 2 || height < 2 || bgra.len() < width * height * 4 {
        return;
    }
    unsafe {
        dx_denoise_bgra(bgra.as_mut_ptr(), width as c_int, height as c_int);
    }
}

#[derive(Clone, Debug)]
pub struct BeautySettings {
    pub smooth: f32,
    pub whiten: f32,
    pub rosy: f32,
    pub warmth: f32,
    pub saturation: f32,
    pub filter_mode: u8,
    pub active: bool,
    pub eye_size: f32,
    pub face_width: f32,
    pub hairline: f32,
    pub forehead: f32,
    pub jaw: f32,
    pub matte: f32,
}

impl BeautySettings {
    pub fn from_json(value: &serde_json::Value) -> Option<Self> {
        if value.is_null() {
            return None;
        }
        let enabled = value
            .get("enabled")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        if !enabled {
            return None;
        }
        let smooth = value
            .get("smooth")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0) as f32
            / 100.0;
        let whiten = value
            .get("whiten")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0) as f32
            / 100.0;
        let rosy = value
            .get("rosy")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0) as f32
            / 100.0;
        let percent = |key: &str| {
            value
                .get(key)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0) as f32
                / 100.0
        };
        let eye_size = percent("eye_size").clamp(0.0, 1.0);
        let face_width = percent("face_width").clamp(0.0, 1.0);
        let hairline = percent("hairline").clamp(0.0, 1.0);
        let forehead = percent("forehead").clamp(0.0, 1.0);
        let jaw = percent("jaw").clamp(0.0, 1.0);
        let matte = percent("matte").clamp(0.0, 1.0);
        let filter = value
            .get("filter")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("natural");
        // "natural" (and unknown names) must be neutral: skin-mask
        // smooth/whiten/rosy only, without a global warm cast or saturation
        // shift. Only the explicit warm/zrdy looks add a full-frame look.
        let (filter_mode, warmth, saturation) = match filter {
            "warm" => (1u8, 0.6f32, 1.02f32),
            "zrdy" => (2u8, 0.25f32, 1.02f32),
            _ => (0u8, 0.0f32, 1.0f32),
        };
        let active = smooth > 0.001
            || whiten > 0.001
            || rosy > 0.001
            || filter_mode != 0
            || eye_size > 0.001
            || face_width > 0.001
            || hairline > 0.001
            || forehead > 0.001
            || jaw > 0.001
            || matte > 0.001;
        if !active {
            return None;
        }
        Some(Self {
            smooth: smooth.clamp(0.0, 1.0),
            whiten: whiten.clamp(0.0, 1.0),
            rosy: rosy.clamp(0.0, 1.0),
            warmth,
            saturation,
            filter_mode,
            active: true,
            eye_size,
            face_width,
            hairline,
            forehead,
            jaw,
            matte,
        })
    }

    pub fn warp(&self) -> crate::meishe::MeisheWarp {
        crate::meishe::MeisheWarp {
            eye_size: self.eye_size,
            face_width: self.face_width,
            hairline: self.hairline,
            forehead: self.forehead,
            jaw: self.jaw,
            matte: self.matte,
        }
    }

    pub fn apply_bgra(&self, bgra: &mut [u8], width: usize, height: usize) {
        if !self.active || width == 0 || height == 0 || bgra.len() < width * height * 4 {
            return;
        }
        unsafe {
            dx_beauty_bgra(
                bgra.as_mut_ptr(),
                width as c_int,
                height as c_int,
                self.smooth,
                self.whiten,
                self.rosy,
                self.warmth,
                self.saturation,
                self.filter_mode as c_int,
            );
        }
    }

    pub fn apply_jpeg_file(&self, path: &str) -> Result<(), String> {
        if !self.active {
            return Ok(());
        }
        let c_path = CString::new(path).map_err(|_| "invalid path".to_string())?;
        let mut err = [0 as c_char; 256];
        let rc = unsafe {
            dx_beauty_jpeg_file(
                c_path.as_ptr(),
                self.smooth,
                self.whiten,
                self.rosy,
                self.warmth,
                self.saturation,
                self.filter_mode as c_int,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if rc == 0 {
            return Ok(());
        }
        let bytes: Vec<u8> = err
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect();
        Err(format!("beauty jpeg: {}", String::from_utf8_lossy(&bytes).trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fill(w: usize, h: usize, b: u8, g: u8, r: u8) -> Vec<u8> {
        let mut out = vec![0u8; w * h * 4];
        for px in out.chunks_exact_mut(4) {
            px.copy_from_slice(&[b, g, r, 255]);
        }
        out
    }

    fn luma(px: &[u8]) -> i32 {
        (54 * px[2] as i32 + 183 * px[1] as i32 + 19 * px[0] as i32) >> 8
    }

    fn luma_variance(buf: &[u8]) -> f64 {
        let values: Vec<f64> = buf.chunks_exact(4).map(|px| luma(px) as f64).collect();
        let mean = values.iter().sum::<f64>() / values.len() as f64;
        values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64
    }

    #[test]
    fn natural_filter_is_color_neutral_outside_skin() {
        let settings = BeautySettings::from_json(&json!({
            "enabled": true,
            "smooth": 45,
            "whiten": 30,
            "rosy": 25,
            "filter": "natural"
        }))
        .expect("natural beauty active");
        assert_eq!(settings.filter_mode, 0);
        assert_eq!(settings.warmth, 0.0);
        assert_eq!(settings.saturation, 1.0);

        let (w, h) = (16, 8);
        let mut frame = fill(w, h, 200, 80, 20);
        for px in frame.chunks_exact_mut(4).enumerate() {
            if px.0 % w >= w / 2 {
                px.1.copy_from_slice(&[120, 150, 200, 255]);
            }
        }
        let before = frame.clone();
        settings.apply_bgra(&mut frame, w, h);
        for y in 0..h {
            for x in 0..w / 2 {
                let i = (y * w + x) * 4;
                assert_eq!(
                    &frame[i..i + 4],
                    &before[i..i + 4],
                    "non-skin pixel ({x},{y}) changed by natural beauty"
                );
            }
        }
        let changed_skin = (0..h).any(|y| {
            let i = (y * w + w * 3 / 4) * 4;
            frame[i..i + 4] != before[i..i + 4]
        });
        assert!(changed_skin, "skin-masked beauty must remain visible");
    }

    #[test]
    fn natural_filter_has_no_global_warm_or_saturation_shift() {
        let settings = BeautySettings {
            smooth: 0.45,
            whiten: 0.3,
            rosy: 0.25,
            warmth: 0.0,
            saturation: 1.0,
            filter_mode: 0,
            active: true,
            eye_size: 0.0,
            face_width: 0.0,
            hairline: 0.0,
            forehead: 0.0,
            jaw: 0.0,
            matte: 0.0,
        };
        for &(b, g, r) in &[(200u8, 80u8, 20u8), (40, 180, 40), (128, 128, 128)] {
            let (w, h) = (8, 8);
            let mut frame = fill(w, h, b, g, r);
            let before = frame.clone();
            settings.apply_bgra(&mut frame, w, h);
            assert_eq!(frame, before, "neutral look changed non-skin color ({b},{g},{r})");
        }
    }

    #[test]
    fn explicit_filters_and_disable_path_stay_intact() {
        let warm = BeautySettings::from_json(&json!({
            "enabled": true,
            "smooth": 0,
            "whiten": 0,
            "rosy": 0,
            "filter": "warm"
        }))
        .expect("warm filter active");
        assert_eq!(warm.filter_mode, 1);
        assert!(warm.warmth > 0.5);
        assert!(warm.saturation > 1.0);

        assert!(BeautySettings::from_json(&json!({
            "enabled": false,
            "smooth": 45,
            "whiten": 30,
            "rosy": 25,
            "filter": "natural"
        }))
        .is_none());
        assert!(BeautySettings::from_json(&json!({
            "enabled": true,
            "smooth": 0,
            "whiten": 0,
            "rosy": 0,
            "filter": "natural"
        }))
        .is_none());
    }

    #[test]
    fn denoise_reduces_luma_noise_and_preserves_chroma() {
        let (w, h) = (16, 16);
        let mut frame = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let noise = if (x + y) % 2 == 0 { 9u8 } else { 0u8 };
                let i = (y * w + x) * 4;
                frame[i..i + 4].copy_from_slice(&[
                    60 + noise,
                    80 + noise,
                    120 + noise,
                    255,
                ]);
            }
        }
        let before = frame.clone();
        let before_var = luma_variance(&before);
        denoise_bgra(&mut frame, w, h);
        let after_var = luma_variance(&frame);
        assert!(
            after_var < before_var * 0.5,
            "luma noise not reduced: {before_var} -> {after_var}"
        );
        for (old, new) in before.chunks_exact(4).zip(frame.chunks_exact(4)) {
            assert_eq!(
                old[2] as i32 - old[1] as i32,
                new[2] as i32 - new[1] as i32,
                "luma-only denoise must keep R-G unchanged"
            );
            assert_eq!(
                old[0] as i32 - old[1] as i32,
                new[0] as i32 - new[1] as i32,
                "luma-only denoise must keep B-G unchanged"
            );
        }
    }

    #[test]
    fn denoise_keeps_high_contrast_texture_detail() {
        let (w, h) = (16, 16);
        let mut frame = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let v = if (x + y) % 2 == 0 { 80u8 } else { 160u8 };
                let i = (y * w + x) * 4;
                frame[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let before: Vec<i32> = frame.chunks_exact(4).map(luma).collect();
        let before_contrast = before.iter().max().unwrap() - before.iter().min().unwrap();
        denoise_bgra(&mut frame, w, h);
        let after: Vec<i32> = frame.chunks_exact(4).map(luma).collect();
        let after_contrast = after.iter().max().unwrap() - after.iter().min().unwrap();
        assert_eq!(before_contrast, 80);
        assert!(
            after_contrast >= 24,
            "denoise flattened texture contrast: {before_contrast} -> {after_contrast}"
        );
        assert!(
            after_contrast < before_contrast,
            "denoise must reduce luma noise contrast"
        );
        // A flat area is already noise-free and must stay exactly unchanged.
        let mut flat = fill(8, 8, 90, 110, 130);
        let original = flat.clone();
        denoise_bgra(&mut flat, 8, 8);
        assert_eq!(flat, original, "denoise changed a flat area");
    }

    #[test]
    fn denoise_does_not_bleed_color_across_edges() {
        let (w, h) = (16, 8);
        let mut frame = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                if x < w / 2 {
                    frame[i..i + 4].copy_from_slice(&[80, 80, 140, 255]);
                } else {
                    frame[i..i + 4].copy_from_slice(&[140, 80, 80, 255]);
                }
            }
        }
        let before = frame.clone();
        denoise_bgra(&mut frame, w, h);
        for (old, new) in before.chunks_exact(4).zip(frame.chunks_exact(4)) {
            assert_eq!(
                old[2] as i32 - old[1] as i32,
                new[2] as i32 - new[1] as i32,
                "red/blue edge bled chroma"
            );
            assert_eq!(
                old[0] as i32 - old[1] as i32,
                new[0] as i32 - new[1] as i32,
                "blue/red edge bled chroma"
            );
        }
    }

    #[test]
    fn jpeg_nv21_memory_roundtrip() {
        let (w, h) = (16, 12);
        let mut nv21 = vec![0u8; w * h * 3 / 2];
        for y in 0..h {
            for x in 0..w {
                nv21[y * w + x] = (40 + x * 10 + y * 4) as u8;
            }
        }
        for i in 0..(w * h / 2) {
            nv21[w * h + i] = 128;
        }
        let jpg = nv21_to_jpeg_mem(&nv21, w, h, 90).expect("encode nv21 to jpeg");
        assert!(jpg.len() > 200 && jpg[0] == 0xff && jpg[1] == 0xd8);
        let (rw, rh, back) = jpeg_to_nv21_mem(&jpg).expect("decode jpeg to nv21");
        assert_eq!((rw, rh), (w, h));
        assert_eq!(back.len(), nv21.len());
        assert!(back.iter().any(|&v| v != 0));
    }
    #[test]
    fn shape_bgra_geometry_and_matte_change_pixels() {
        let (w, h) = (64usize, 64usize);
        let mut frame = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let v = if (x / 4 + y / 4) % 2 == 0 { 80u8 } else { 180u8 };
                frame[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let before = frame.clone();
        assert!(shape_bgra(
            &mut frame, w, h, Some((12, 8, 40, 48)), 1.0, 1.0, 0.5, 0.0, 0.5, 0.0,
        ));
        assert_ne!(frame, before, "geometry warp must move pixels");
        assert_eq!(frame[0..4], before[0..4], "warp must not touch the corner");
        // Bright skin-like colour should be matted down; neutral grey must
        // stay untouched by the highlight-only matte pass.
        let mut skin = fill(16, 16, 120, 170, 220);
        let skin_before = skin.clone();
        assert!(shape_bgra(
            &mut skin, 16, 16, None, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ));
        assert_ne!(skin, skin_before, "matte must reduce skin highlights");
        let mut grey = fill(16, 16, 200, 200, 200);
        let grey_before = grey.clone();
        let _ = shape_bgra(
            &mut grey, 16, 16, None, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        );
        assert_eq!(grey, grey_before, "matte must leave neutral grey alone");
    }

}
