//! CPU beauty bake that mirrors `quickshell/Common/Shaders/beauty.frag`.
//! JPEG files are decoded/encoded with libjpeg-turbo; video BGRA frames are
//! filtered in place before NV12 conversion and Iris encoding.

use std::ffi::{c_char, c_int, CString};

extern "C" {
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
}

fn c_error(err: &[c_char; 256]) -> String {
    let bytes: Vec<u8> = err
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).trim().to_string()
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
        let filter = value
            .get("filter")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("natural");
        let (filter_mode, warmth) = match filter {
            "warm" => (1u8, 0.6f32),
            "zrdy" => (2u8, 0.25f32),
            _ => (0u8, 0.18f32),
        };
        let active = smooth > 0.001 || whiten > 0.001 || rosy > 0.001 || filter_mode != 0;
        if !active {
            return None;
        }
        Some(Self {
            smooth: smooth.clamp(0.0, 1.0),
            whiten: whiten.clamp(0.0, 1.0),
            rosy: rosy.clamp(0.0, 1.0),
            warmth,
            saturation: 1.02,
            filter_mode,
            active: true,
        })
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
