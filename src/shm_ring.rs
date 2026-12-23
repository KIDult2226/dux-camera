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
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAGIC: u64 = 0x314d41435855445f; // "DXCAMR1" little endian-ish marker
pub const HEADER_SIZE: usize = 4096;
pub const RING_BYTES: usize = 8 * 1024 * 1024;
const OFF_SEQ: usize = 8;
const OFF_WIDTH: usize = 16;
const OFF_HEIGHT: usize = 20;
const OFF_STRIDE: usize = 24;
const OFF_FORMAT: usize = 28;
const OFF_TS: usize = 32;

pub struct FrameRing {
    path: String,
    file: File,
    data: *mut u8,
    len: usize,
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
        }
    }

    /// Copies a BGRA frame into the ring atomically for readers using the
    /// sequence counter. Returns the published sequence number.
    pub fn publish(&self, width: u32, height: u32, bgra: &[u8]) -> io::Result<u64> {
        let stride = width as usize * 4;
        let need = stride * height as usize;
        if bgra.len() < need || need > RING_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "frame {}x{} ({} bytes) does not fit ring {}",
                    width, height, need, RING_BYTES
                ),
            ));
        }
        let seq = unsafe { &*self.data.add(OFF_SEQ).cast::<AtomicU64>() };
        let old = seq.load(Ordering::Relaxed);
        let odd = old.wrapping_add(1) | 1;
        seq.store(odd, Ordering::Release);
        unsafe {
            ptr::write(self.data.add(OFF_WIDTH).cast::<u32>(), width);
            ptr::write(self.data.add(OFF_HEIGHT).cast::<u32>(), height);
            ptr::write(self.data.add(OFF_STRIDE).cast::<u32>(), stride as u32);
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            ptr::write(self.data.add(OFF_TS).cast::<u64>(), ts);
            ptr::copy_nonoverlapping(bgra.as_ptr(), self.data.add(HEADER_SIZE), need);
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
                if width == 0
                    || height == 0
                    || stride < width * 4
                    || stride.saturating_mul(height) > RING_BYTES
                {
                    std::thread::yield_now();
                    continue;
                }
                let mut copy = vec![0u8; stride * height];
                ptr::copy_nonoverlapping(self.data.add(HEADER_SIZE), copy.as_mut_ptr(), copy.len());
                if seq_ptr.load(Ordering::Acquire) != before {
                    continue;
                }
                // Tighten rows to width*4 for consumers that expect packed BGRA.
                if stride as u32 != (width * 4) as u32 {
                    let mut packed = Vec::with_capacity(width * height * 4);
                    for row in 0..height {
                        packed.extend_from_slice(&copy[row * stride..row * stride + width * 4]);
                    }
                    return Ok((width as u32, height as u32, packed));
                }
                return Ok((width as u32, height as u32, copy));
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
