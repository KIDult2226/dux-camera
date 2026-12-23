//! Native audio capture (PulseAudio/PipeWire-pulse) and AAC-LC encoding via
//! libfdk-aac. Both calls are synchronous C APIs wrapped in safe Rust types.

use std::ffi::c_void;
use std::os::raw::{c_char, c_int};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
pub const CHANNEL_COUNT: usize = 2;
pub const BITRATE: u32 = 128_000;
pub const OUT_CAP: usize = 8192;

extern "C" {
    fn dx_pulse_open(
        sample_rate: c_int,
        channels: c_int,
        err: *mut c_char,
        err_len: usize,
    ) -> *mut c_void;
    fn dx_pulse_read(ctx: *mut c_void, buf: *mut c_void, bytes: usize, err: *mut c_char, err_len: usize) -> c_int;
    fn dx_pulse_close(ctx: *mut c_void);

    fn dx_aac_open(
        sample_rate: c_int,
        channels: c_int,
        bitrate: c_int,
        err: *mut c_char,
        err_len: usize,
    ) -> *mut c_void;
    fn dx_aac_frame_length(ctx: *mut c_void) -> c_int;
    fn dx_aac_encode(
        ctx: *mut c_void,
        pcm: *const i16,
        samples_per_ch: c_int,
        out: *mut u8,
        out_cap: c_int,
        err: *mut c_char,
        err_len: usize,
    ) -> c_int;
    fn dx_aac_flush(
        ctx: *mut c_void,
        out: *mut u8,
        out_cap: c_int,
        err: *mut c_char,
        err_len: usize,
    ) -> c_int;
    fn dx_aac_close(ctx: *mut c_void);
}

fn err_string(buf: &[c_char]) -> String {
    let bytes: Vec<u8> = buf.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
    String::from_utf8_lossy(&bytes).trim().to_string()
}

pub struct AudioCapture {
    handle: *mut c_void,
}

// The handle is only used by the single audio capture thread.
unsafe impl Send for AudioCapture {}

impl AudioCapture {
    pub fn open() -> Result<Self, String> {
        let mut err = [0 as c_char; 256];
        let handle = unsafe {
            dx_pulse_open(
                SAMPLE_RATE as c_int,
                CHANNEL_COUNT as c_int,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if handle.is_null() {
            return Err(format!("audio capture open: {}", err_string(&err)));
        }
        Ok(Self { handle })
    }

    /// Read exactly `pcm.len()` interleaved stereo samples.
    pub fn read(&mut self, pcm: &mut [i16]) -> Result<(), String> {
        let mut err = [0 as c_char; 256];
        let bytes = pcm.len() * std::mem::size_of::<i16>();
        let rc = unsafe {
            dx_pulse_read(
                self.handle,
                pcm.as_mut_ptr() as *mut c_void,
                bytes,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if rc < 0 {
            return Err(format!("audio capture read: {}", err_string(&err)));
        }
        Ok(())
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        unsafe { dx_pulse_close(self.handle) };
    }
}

pub struct AacEncoder {
    handle: *mut c_void,
    pub frame_length: usize,
    pub channels: usize,
}

unsafe impl Send for AacEncoder {}

impl AacEncoder {
    pub fn open(sample_rate: u32, channels: u16, bitrate: u32) -> Result<Self, String> {
        let mut err = [0 as c_char; 256];
        let handle = unsafe {
            dx_aac_open(
                sample_rate as c_int,
                channels as c_int,
                bitrate as c_int,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if handle.is_null() {
            return Err(format!("aac encoder open: {}", err_string(&err)));
        }
        let frame_length = unsafe { dx_aac_frame_length(handle) } as usize;
        if frame_length == 0 {
            unsafe { dx_aac_close(handle) };
            return Err("aac encoder returned zero frame length".into());
        }
        Ok(Self {
            handle,
            frame_length,
            channels: channels as usize,
        })
    }

    pub fn encode(&mut self, pcm: &[i16], out: &mut [u8]) -> Result<usize, String> {
        let samples_per_ch = pcm.len() / self.channels;
        let mut err = [0 as c_char; 256];
        let n = unsafe {
            dx_aac_encode(
                self.handle,
                pcm.as_ptr(),
                samples_per_ch as c_int,
                out.as_mut_ptr(),
                out.len() as c_int,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if n < 0 {
            return Err(format!("aac encode: {}", err_string(&err)));
        }
        Ok(n as usize)
    }

    pub fn flush(&mut self, out: &mut [u8]) -> Result<usize, String> {
        let mut err = [0 as c_char; 256];
        let n = unsafe {
            dx_aac_flush(
                self.handle,
                out.as_mut_ptr(),
                out.len() as c_int,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if n < 0 {
            return Err(format!("aac flush: {}", err_string(&err)));
        }
        Ok(n as usize)
    }
}

impl Drop for AacEncoder {
    fn drop(&mut self) {
        unsafe { dx_aac_close(self.handle) };
    }
}
