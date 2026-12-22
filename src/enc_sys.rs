//! Rust bindings for the minimal V4L2 stateful M2M Iris encoder (native/iris_enc.c).

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr;

#[repr(C)]
struct DxEnc {
    _private: [u8; 0],
}

pub type PacketCallback =
    unsafe extern "C" fn(ctx: *mut c_void, data: *const u8, len: usize);

extern "C" {
    fn dx_enc_open(
        device: *const c_char,
        width: c_int,
        height: c_int,
        codec: c_int,
        fps: c_int,
        bitrate: c_int,
        gop: c_int,
        err: *mut c_char,
        errlen: usize,
    ) -> *mut DxEnc;
    fn dx_enc_push(
        enc: *mut DxEnc,
        nv12: *const u8,
        len: usize,
        cb: PacketCallback,
        ctx: *mut c_void,
        err: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn dx_enc_finish(
        enc: *mut DxEnc,
        cb: PacketCallback,
        ctx: *mut c_void,
        err: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn dx_enc_close(enc: *mut DxEnc);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
}

impl Codec {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "h264" | "avc" | "avc1" => Some(Codec::H264),
            "hevc" | "h265" | "hvc1" | "hevc1" => Some(Codec::Hevc),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Codec::H264 => "h264",
            Codec::Hevc => "hevc",
        }
    }

    fn as_c_int(self) -> c_int {
        match self {
            Codec::H264 => 0,
            Codec::Hevc => 1,
        }
    }
}

pub struct HardwareEncoder {
    raw: *mut DxEnc,
    pub width: usize,
    pub height: usize,
    pub codec: Codec,
}

impl HardwareEncoder {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        device: &str,
        width: usize,
        height: usize,
        codec: Codec,
        fps: usize,
        bitrate: usize,
        gop: usize,
    ) -> Result<Self, String> {
        let c_device = CString::new(device).map_err(|_| "invalid encoder device".to_string())?;
        let mut err = [0 as c_char; 256];
        let raw = unsafe {
            dx_enc_open(
                c_device.as_ptr(),
                width as c_int,
                height as c_int,
                codec.as_c_int(),
                fps as c_int,
                bitrate as c_int,
                gop as c_int,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if raw.is_null() {
            let text = unsafe { CStr::from_ptr(err.as_ptr()) }
                .to_string_lossy()
                .into_owned();
            return Err(format!("hardware encoder open {device}: {text}"));
        }
        Ok(Self {
            raw,
            width,
            height,
            codec,
        })
    }

    pub fn push(
        &mut self,
        nv12: &[u8],
        ctx: *mut c_void,
        cb: PacketCallback,
    ) -> Result<(), String> {
        let mut err = [0 as c_char; 256];
        let ret = unsafe {
            dx_enc_push(
                self.raw,
                nv12.as_ptr(),
                nv12.len(),
                cb,
                ctx,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if ret < 0 {
            let text = unsafe { CStr::from_ptr(err.as_ptr()) }
                .to_string_lossy()
                .into_owned();
            return Err(format!("hardware encoder push: {text}"));
        }
        Ok(())
    }

    pub fn finish(&mut self, ctx: *mut c_void, cb: PacketCallback) -> Result<(), String> {
        let mut err = [0 as c_char; 256];
        let ret = unsafe {
            dx_enc_finish(self.raw, cb, ctx, err.as_mut_ptr(), err.len())
        };
        if ret < 0 {
            let text = unsafe { CStr::from_ptr(err.as_ptr()) }
                .to_string_lossy()
                .into_owned();
            return Err(format!("hardware encoder finish: {text}"));
        }
        Ok(())
    }
}

impl Drop for HardwareEncoder {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { dx_enc_close(self.raw) };
            self.raw = ptr::null_mut();
        }
    }
}
