//! Double-buffer-free seqlock frame ring shared between the Rust backend and
//! the C++ QML preview item via `/dev/shm`.
//!
//! Layout (little endian):
//!   0x00 u64 magic "DUXCAMR1"
//!   0x08 u64 sequence (odd while writing, even after publish)
//!   0x10 u32 width
//!   0x14 u32 height
//!   0x18 u32 stride (bytes per row, BGRA)
//!   0x1c u32 format (1 = BGRA8888)
//!   0x20 u64 timestamp_ns
//!   0x1000 pixel data

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::ptr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAGIC: u64 = 0x314d41435855445f; // "DXCAMR1" little endian-ish marker
pub const HEADER_SIZE: usize = 4096;
/// Three presentation slots let the QML preview wrap the mmap directly
/// without copying into a QImage buffer: the writer rotates to the next slot
/// while Qt uploads the current one from the render thread.
pub const RING_SLOTS: usize = 3;
pub const RING_SLOT_BYTES: usize = 8 * 1024 * 1024;
pub const RING_BYTES: usize = RING_SLOTS * RING_SLOT_BYTES;
const OFF_SEQ: usize = 8;
const OFF_WIDTH: usize = 16;
const OFF_HEIGHT: usize = 20;
const OFF_STRIDE: usize = 24;
const OFF_FORMAT: usize = 28;
const OFF_TS: usize = 32;
const OFF_SLOT: usize = 40;

pub struct FrameRing {
    path: String,
    file: File,
    data: *mut u8,
    len: usize,
    next_slot: AtomicU32,
}

unsafe impl Send for FrameRing {}
unsafe impl Sync for FrameRing {}

impl FrameRing {
    pub fn create() -> io::Result<Self> {
        let path = format!("/dev/shm/duxcamera-{}.frame", std::process::id());
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)?;
        let len = HEADER_SIZE + RING_BYTES;
        file.set_len(len as u64)?;
        let ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let ring = Self {
            path,
            file,
            data: ptr.cast(),
            len,
            next_slot: AtomicU32::new(0),
        };
        unsafe {
            ptr::write_bytes(ring.data, 0, HEADER_SIZE);
            ptr::write(ring.data.cast::<u64>(), MAGIC);
            ptr::write(ring.data.add(OFF_FORMAT).cast::<u32>(), 1);
        }
        Ok(ring)
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn file(&self) -> &File {
        &self.file
    }

    pub fn reset(&self) {
        unsafe {
            let seq = &*self.data.add(OFF_SEQ).cast::<AtomicU64>();
            seq.store(0, Ordering::Release);
            ptr::write_bytes(self.data, 0, HEADER_SIZE);
            ptr::write(self.data.cast::<u64>(), MAGIC);
            ptr::write(self.data.add(OFF_FORMAT).cast::<u32>(), 1);
            self.next_slot.store(0, Ordering::Relaxed);
        }
    }

    /// Copies a BGRA frame into the next ring slot atomically for readers
    /// using the sequence counter. Returns the published sequence number.
    pub fn publish(&self, width: u32, height: u32, bgra: &[u8]) -> io::Result<u64> {
        let stride = width as usize * 4;
        let need = stride * height as usize;
        if bgra.len() < need || need > RING_SLOT_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "frame {}x{} ({} bytes) does not fit ring slot {}",
                    width, height, need, RING_SLOT_BYTES
                ),
            ));
        }
        let slot = self.next_slot.fetch_add(1, Ordering::Relaxed) % RING_SLOTS as u32;
        let seq = unsafe { &*self.data.add(OFF_SEQ).cast::<AtomicU64>() };
        let old = seq.load(Ordering::Relaxed);
        let odd = old.wrapping_add(1) | 1;
        seq.store(odd, Ordering::Release);
        unsafe {
            ptr::write(self.data.add(OFF_WIDTH).cast::<u32>(), width);
            ptr::write(self.data.add(OFF_HEIGHT).cast::<u32>(), height);
            ptr::write(self.data.add(OFF_STRIDE).cast::<u32>(), stride as u32);
            ptr::write(self.data.add(OFF_SLOT).cast::<u32>(), slot);
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            ptr::write(self.data.add(OFF_TS).cast::<u64>(), ts);
            ptr::copy_nonoverlapping(
                bgra.as_ptr(),
                self.data.add(HEADER_SIZE + slot as usize * RING_SLOT_BYTES),
                need,
            );
        }
        let even = odd.wrapping_add(1);
        seq.store(even, Ordering::Release);
        Ok(even)
    }

    pub fn _touch_file(&self) -> io::Result<()> {
        let _ = self.file.write_at(&[0u8; 0], 0)?;
        Ok(())
    }

    /// Copy the latest published frame out of the ring using the sequence
    /// counter as a seqlock. Used for on-demand stock-algorithm inspection.
    pub fn snapshot(&self) -> Result<(u32, u32, Vec<u8>), String> {
        self.snapshot_scaled(0)
    }

    /// Downscale a latest frame directly from the mmap into a smaller BGRA
    /// buffer without first copying the full preview frame. `max_width == 0`
    /// returns the full-resolution frame. Used by face/scene/HDR detectors.
    pub fn snapshot_scaled(&self, max_width: usize) -> Result<(u32, u32, Vec<u8>), String> {
        unsafe {
            let seq_ptr = &*self.data.add(OFF_SEQ).cast::<AtomicU64>();
            for _ in 0..32 {
                let before = seq_ptr.load(Ordering::Acquire);
                if before == 0 || before & 1 != 0 {
                    std::thread::yield_now();
                    continue;
                }
                let width = ptr::read(self.data.add(OFF_WIDTH).cast::<u32>()) as usize;
                let height = ptr::read(self.data.add(OFF_HEIGHT).cast::<u32>()) as usize;
                let stride = ptr::read(self.data.add(OFF_STRIDE).cast::<u32>()) as usize;
                let slot = ptr::read(self.data.add(OFF_SLOT).cast::<u32>()) as usize;
                if width == 0
                    || height == 0
                    || stride < width * 4
                    || slot >= RING_SLOTS
                    || stride.saturating_mul(height) > RING_SLOT_BYTES
                {
                    std::thread::yield_now();
                    continue;
                }
                let pixels = self.data.add(HEADER_SIZE + slot * RING_SLOT_BYTES);
                let (out_w, out_h, mut out) = if max_width == 0 || width <= max_width {
                    let mut copy = vec![0u8; width * height * 4];
                    for y in 0..height {
                        ptr::copy_nonoverlapping(
                            pixels.add(y * stride),
                            copy.as_mut_ptr().add(y * width * 4),
                            width * 4,
                        );
                    }
                    (width, height, copy)
                } else {
                    let step = width.div_ceil(max_width).max(1);
                    let out_w = width.div_ceil(step);
                    let out_h = height.div_ceil(step);
                    let mut copy = vec![0u8; out_w * out_h * 4];
                    for y in 0..out_h {
                        let src_row = y * step * stride;
                        let dst_row = y * out_w * 4;
                        for x in 0..out_w {
                            let src = src_row + x * step * 4;
                            let dst = dst_row + x * 4;
                            ptr::copy_nonoverlapping(pixels.add(src), copy.as_mut_ptr().add(dst), 4);
                        }
                    }
                    (out_w, out_h, copy)
                };
                if seq_ptr.load(Ordering::Acquire) != before {
                    out.clear();
                    continue;
                }
                return Ok((out_w as u32, out_h as u32, out));
            }
        }
        Err("no published preview frame in ring".into())
    }

    pub fn len(&self) -> usize {
        self.len
    }
}

impl Drop for FrameRing {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.data.cast(), self.len);
        }
        let _ = std::fs::remove_file(&self.path);
    }
}
