//! Client for the stock Meishe beauty helper process.
//!
//! The helper owns the private libNvEffectSdkCore.so copy, its EGL context
//! and the built-in "Beauty" effect. Frames cross a binary pipe as NV21,
//! which is the exact format the stock capture path uses.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;

use crate::beauty;
use crate::nv12;

const MAGIC: u32 = 0x4d534845;

/// Extended stock Meishe Beauty controls (0..1). Legacy callers pass
/// `Default` (all off), keeping the previous Strength/Whitening/Reddening
/// behavior unchanged.
#[derive(Clone, Copy, Debug, Default)]
pub struct MeisheWarp {
    pub eye_size: f32,
    pub face_width: f32,
    pub hairline: f32,
    pub forehead: f32,
    pub jaw: f32,
    pub matte: f32,
}

fn pad_nv21_width(src: &[u8], w: usize, h: usize, pw: usize, dst: &mut Vec<u8>) {
    let y_len = w * h;
    let py_len = pw * h;
    let pneed = py_len + py_len / 2;
    if dst.len() != pneed {
        dst.resize(pneed, 0);
    }
    for y in 0..h {
        let srow = &src[y * w..y * w + w];
        let drow = &mut dst[y * pw..y * pw + pw];
        drow[..w].copy_from_slice(srow);
        let fill = srow[w - 1];
        drow[w..pw].fill(fill);
    }
    let uv_h = h / 2;
    let suv = &src[y_len..];
    let duv = &mut dst[py_len..];
    for y in 0..uv_h {
        let srow = &suv[y * w..y * w + w];
        let drow = &mut duv[y * pw..y * pw + pw];
        drow[..w].copy_from_slice(srow);
        let v_fill = srow[w - 2];
        let u_fill = srow[w - 1];
        for x in (w..pw).step_by(2) {
            drow[x] = v_fill;
            drow[x + 1] = u_fill;
        }
    }
}

fn unpad_nv21_width(src: &[u8], pw: usize, h: usize, w: usize, dst: &mut Vec<u8>) {
    let y_len = w * h;
    let py_len = pw * h;
    let need = y_len + y_len / 2;
    if dst.len() != need {
        dst.resize(need, 0);
    }
    for y in 0..h {
        let srow = &src[y * pw..y * pw + w];
        let drow = &mut dst[y * w..y * w + w];
        drow.copy_from_slice(srow);
    }
    let uv_h = h / 2;
    let suv = &src[py_len..];
    let duv = &mut dst[y_len..];
    for y in 0..uv_h {
        let srow = &suv[y * pw..y * pw + w];
        let drow = &mut duv[y * w..y * w + w];
        drow.copy_from_slice(srow);
    }
}

struct Helper {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    /// Reused BT.601 NV21 conversion buffer; the helper and broker both run
    /// one frame at a time so one scratch buffer avoids per-frame allocation
    /// and zero-fill of ~3-8 MiB.
    nv21: Vec<u8>,
    /// Reused 4-byte-aligned scratch buffer when `width % 4 != 0` (stock
    /// `libNvEffectSdkCore.so` pads NV21 row pitch to 4 bytes).
    padded_nv21: Vec<u8>,
}

impl Helper {
    fn process_nv21(
        &mut self,
        width: usize,
        height: usize,
        nv21: &mut Vec<u8>,
        smooth: f32,
        whiten: f32,
        rosy: f32,
        warp: MeisheWarp,
    ) -> Result<(), String> {
        if width < 2 || height < 2 || width > 8192 || height > 8192 {
            return Err("invalid Meishe frame dimensions".into());
        }
        let w = width & !1;
        let h = height & !1;
        let need = w * h * 3 / 2;
        if nv21.len() < need {
            return Err("short NV21 frame".into());
        }
        let pw = (w + 3) & !3;
        let pneed = pw * h * 3 / 2;
        let send_buf: &[u8] = if pw == w {
            &nv21[..need]
        } else {
            pad_nv21_width(nv21, w, h, pw, &mut self.padded_nv21);
            &self.padded_nv21[..pneed]
        };
        let mut header = [0u8; 52];
        header[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        header[4..8].copy_from_slice(&(pw as u32).to_le_bytes());
        header[8..12].copy_from_slice(&(h as u32).to_le_bytes());
        header[12..16].copy_from_slice(&(pneed as u32).to_le_bytes());
        header[16..20].copy_from_slice(&smooth.clamp(0.0, 1.0).to_le_bytes());
        header[20..24].copy_from_slice(&whiten.clamp(0.0, 1.0).to_le_bytes());
        header[24..28].copy_from_slice(&rosy.clamp(0.0, 1.0).to_le_bytes());
        header[28..32].copy_from_slice(&warp.eye_size.clamp(0.0, 1.0).to_le_bytes());
        header[32..36].copy_from_slice(&warp.face_width.clamp(0.0, 1.0).to_le_bytes());
        header[36..40].copy_from_slice(&warp.hairline.clamp(0.0, 1.0).to_le_bytes());
        header[40..44].copy_from_slice(&warp.forehead.clamp(0.0, 1.0).to_le_bytes());
        header[44..48].copy_from_slice(&warp.jaw.clamp(0.0, 1.0).to_le_bytes());
        header[48..52].copy_from_slice(&warp.matte.clamp(0.0, 1.0).to_le_bytes());
        self.stdin
            .write_all(&header)
            .and_then(|_| self.stdin.write_all(send_buf))
            .and_then(|_| self.stdin.flush())
            .map_err(|e| format!("Meishe helper write: {e}"))?;
        let mut rh = [0u8; 8];
        self.stdout
            .read_exact(&mut rh)
            .map_err(|e| format!("Meishe helper response: {e}"))?;
        let status = u32::from_le_bytes(rh[0..4].try_into().unwrap());
        let len = u32::from_le_bytes(rh[4..8].try_into().unwrap()) as usize;
        if len > 64 * 1024 * 1024 {
            return Err("Meishe helper reply too large".into());
        }
        if status != 0 {
            let mut payload = vec![0u8; len];
            self.stdout
                .read_exact(&mut payload)
                .map_err(|e| format!("Meishe helper payload: {e}"))?;
            return Err(format!(
                "Meishe helper: {}",
                String::from_utf8_lossy(&payload).trim()
            ));
        }
        if len != pneed {
            return Err(format!("Meishe helper returned {len} bytes, expected {pneed}"));
        }
        if pw == w {
            nv21.resize(need, 0);
            self.stdout
                .read_exact(&mut nv21[..need])
                .map_err(|e| format!("Meishe helper payload: {e}"))?;
        } else {
            self.padded_nv21.resize(pneed, 0);
            self.stdout
                .read_exact(&mut self.padded_nv21[..pneed])
                .map_err(|e| format!("Meishe helper payload: {e}"))?;
            unpad_nv21_width(&self.padded_nv21, pw, h, w, nv21);
        }
        Ok(())
    }

    fn process_bgra(
        &mut self,
        bgra: &mut [u8],
        width: usize,
        height: usize,
        smooth: f32,
        whiten: f32,
        rosy: f32,
        warp: MeisheWarp,
    ) -> Result<(), String> {
        if width < 2 || height < 2 || bgra.len() < width * height * 4 {
            return Err("invalid BGRA frame for Meishe".into());
        }
        let mut nv21 = std::mem::take(&mut self.nv21);
        let (w, h) = nv12::bgra_to_nv21_bt601_into(bgra, width, height, &mut nv21);
        let result = if w < 2 || h < 2 {
            Err("invalid Meishe crop".into())
        } else {
            match self.process_nv21(w, h, &mut nv21, smooth, whiten, rosy, warp) {
                Ok(()) => {
                    nv12::nv21_to_bgra_bt601_into(&nv21, w, h, bgra);
                    Ok(())
                }
                Err(error) => Err(error),
            }
        };
        self.nv21 = nv21;
        result
    }
}

pub struct MeisheClient {
    helper: Mutex<Option<Helper>>,
}

impl MeisheClient {
    pub fn new() -> Self {
        Self {
            helper: Mutex::new(None),
        }
    }

    fn locate() -> Result<(PathBuf, PathBuf, PathBuf, PathBuf), String> {
        let helper = std::env::var_os("DUXCAMERA_MEISHE_HELPER")
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(|d| d.join("duxcamera-meishe")))
                    .filter(|p| p.is_file())
            })
            .unwrap_or_else(|| PathBuf::from("/usr/lib/dux-camera/duxcamera-meishe"));
        if !helper.is_file() {
            return Err(format!("Meishe helper missing: {}", helper.display()));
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
        let root = roots
            .into_iter()
            .find(|r| {
                r.join("libs/libNvEffectSdkCore.so").is_file()
                    && r.join("assets/com_zui_camera.lic").is_file()
                    && r.join("assets/ms_face106_v3.0.0.model").is_file()
                    && r.join("assets/warm.mslut").is_file()
                    && r.join("assets/zrDY.mslut").is_file()
            })
            .ok_or_else(|| "Meishe stock libs/assets not prepared (run duxcamera stock-prepare)".to_string())?;
        let libs = root.join("libs");
        let shims = std::env::var_os("DUXCAMERA_STOCK_SHIMS")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| {
                let packaged = PathBuf::from("/usr/lib/dux-camera/stock-shims");
                packaged.join("liblog.so").is_file().then_some(packaged)
            })
            .unwrap_or_else(|| root.join("shims"));
        if !shims.join("liblog.so").is_file() {
            return Err(format!("stock shim missing: {}", shims.display()));
        }
        Ok((helper, root, libs, shims))
    }

    pub fn available() -> bool {
        Self::locate().is_ok()
    }

    fn spawn() -> Result<Helper, String> {
        let (helper, root, libs, shims) = Self::locate()?;
        let assets = root.join("assets");
        let library_path = format!(
            "{}:{}{}",
            shims.display(),
            libs.display(),
            std::env::var("LD_LIBRARY_PATH")
                .map(|v| format!(":{v}"))
                .unwrap_or_default()
        );
        let preload = format!("{}/liblog.so:/usr/lib/libm.so.6", shims.display());
        let home = std::env::var_os("DUXCAMERA_MEISHE_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp/y900-camera-meishe-home"));
        let _ = fs::create_dir_all(&home);
        let mut child = Command::new(&helper)
            .env("LD_LIBRARY_PATH", library_path)
            .env("LD_PRELOAD", preload)
            .env("EGL_PLATFORM", "surfaceless")
            .env("DUXCAMERA_STOCK_LIBS", &libs)
            .env("DUXCAMERA_STOCK_ASSETS", &assets)
            .env("DUXCAMERA_MEISHE_HOME", &home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn {}: {e}", helper.display()))?;
        let stdin = child.stdin.take().ok_or("Meishe helper stdin unavailable")?;
        let stdout = child.stdout.take().ok_or("Meishe helper stdout unavailable")?;
        let mut stdout = BufReader::new(stdout);
        let mut line = String::new();
        stdout
            .read_line(&mut line)
            .map_err(|e| format!("Meishe helper ready read: {e}"))?;
        let value: serde_json::Value = serde_json::from_str(line.trim())
            .map_err(|e| format!("Meishe helper ready json: {e} ({line:?})"))?;
        if value.get("ready").and_then(|v| v.as_bool()) != Some(true) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "Meishe helper init failed: {}",
                value
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown error")
            ));
        }
        Ok(Helper {
            child,
            stdin,
            stdout,
            nv21: Vec::new(),
            padded_nv21: Vec::new(),
        })
    }

    fn with_helper<F, R>(&self, f: F) -> Result<R, String>
    where
        F: FnOnce(&mut Helper) -> Result<R, String>,
    {
        let mut guard = self.helper.lock().unwrap_or_else(|p| p.into_inner());
        if guard.is_none() {
            *guard = Some(Self::spawn()?);
        }
        let result = {
            let helper = guard.as_mut().expect("helper present");
            f(helper)
        };
        if result.is_err() {
            if let Some(mut helper) = guard.take() {
                let _ = helper.child.kill();
                let _ = helper.child.wait();
            }
        }
        result
    }

    pub fn stop(&self) {
        let mut guard = self.helper.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(mut helper) = guard.take() {
            let _ = helper.child.kill();
            let _ = helper.child.wait();
        }
    }

    pub fn process_nv21(
        &self,
        width: usize,
        height: usize,
        nv21: &mut Vec<u8>,
        smooth: f32,
        whiten: f32,
        rosy: f32,
        warp: MeisheWarp,
    ) -> Result<(), String> {
        self.with_helper(|helper| {
            helper.process_nv21(width, height, nv21, smooth, whiten, rosy, warp)
        })
    }

    pub fn process_bgra(
        &self,
        bgra: &mut [u8],
        width: usize,
        height: usize,
        smooth: f32,
        whiten: f32,
        rosy: f32,
        warp: MeisheWarp,
    ) -> Result<(), String> {
        self.with_helper(|helper| {
            helper.process_bgra(bgra, width, height, smooth, whiten, rosy, warp)
        })
    }

    pub fn process_jpeg(
        &self,
        bytes: &[u8],
        smooth: f32,
        whiten: f32,
        rosy: f32,
        warp: MeisheWarp,
    ) -> Result<Vec<u8>, String> {
        let (w, h, mut nv21) = beauty::jpeg_to_nv21_mem(bytes)?;
        self.process_nv21(w, h, &mut nv21, smooth, whiten, rosy, warp)?;
        if warp.eye_size > 0.001
            || warp.face_width > 0.001
            || warp.hairline > 0.001
            || warp.forehead > 0.001
            || warp.jaw > 0.001
            || warp.matte > 0.001
        {
            let mut bgra = vec![0u8; w * h * 4];
            nv12::nv21_to_bgra_bt601_into(&nv21, w, h, &mut bgra);
            crate::face_track::apply_warp(
                &mut bgra,
                w,
                h,
                warp.eye_size,
                warp.face_width,
                warp.hairline,
                warp.forehead,
                warp.jaw,
                warp.matte,
            );
            let mut warped = Vec::new();
            nv12::bgra_to_nv21_bt601_into(&bgra, w, h, &mut warped);
            nv21 = warped;
        }
        beauty::nv21_to_jpeg_mem(&nv21, w, h, 95)
    }
}

impl Drop for MeisheClient {
    fn drop(&mut self) {
        self.stop();
    }
}

#[allow(dead_code)]
fn _path_exists(path: &Path) -> bool {
    path.exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pad_unpad_nv21_width_1402x1040_roundtrip() {
        let w = 1402usize;
        let h = 1040usize;
        let pw = (w + 3) & !3;
        assert_eq!(pw, 1404);
        assert_eq!((1400usize + 3) & !3, 1400);
        assert_eq!((1632usize + 3) & !3, 1632);

        let y_len = w * h;
        let need = y_len + y_len / 2;
        let mut src = vec![0u8; need];
        for y in 0..h {
            for x in 0..w {
                src[y * w + x] = ((x + y * 3) & 0xff) as u8;
            }
        }
        for y in 0..(h / 2) {
            for x in (0..w).step_by(2) {
                src[y_len + y * w + x] = ((x + y + 10) & 0xff) as u8;
                src[y_len + y * w + x + 1] = ((x + y + 200) & 0xff) as u8;
            }
        }

        let mut padded = Vec::new();
        pad_nv21_width(&src, w, h, pw, &mut padded);
        assert_eq!(padded.len(), pw * h * 3 / 2);
        // Verify replicated right edge matches last Y pixel and last (V, U) pair.
        assert_eq!(padded[w], src[w - 1]);
        assert_eq!(padded[w + 1], src[w - 1]);
        let py_len = pw * h;
        assert_eq!(padded[py_len + w], src[y_len + w - 2]);
        assert_eq!(padded[py_len + w + 1], src[y_len + w - 1]);

        let mut roundtrip = Vec::new();
        unpad_nv21_width(&padded, pw, h, w, &mut roundtrip);
        assert_eq!(roundtrip, src);
    }
}
