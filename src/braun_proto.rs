//! Wire protocol between a camera client and the Braun camera service.
//!
//! This is a minimal, MIT-licensed reimplementation of the session protocol
//! described in `phonewave/services/camera/braun` (source: denialwm/phonewave).
//! One SOCK_SEQPACKET message per packet, little-endian, optional SCM_RIGHTS
//! descriptors beside the message.

use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Controls {
    pub manual: bool,
    pub ev: f32,
    pub exposure_us: f32,
    pub gain: f32,
    pub wb_ct: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Open(String),
    Close,
    Focus(f32, f32),
    Zoom(f32),
    Shoot(u32),
    Release(u32),
    Controls(Controls),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Opened {
        width: u32,
        height: u32,
        lens: bool,
        slots: u32,
        slot_bytes: u32,
    },
    Frame {
        slot: u32,
        width: u32,
        height: u32,
        sequence: u64,
    },
    Captured(u32),
    Saved(u32),
    /// Braun's contrast focus sweep finished at `position` (motor units)
    /// around the normalized preview point (x, y).
    Focused {
        x: f32,
        y: f32,
        position: u32,
    },
    Failed(u32, String),
}

pub const MAX_FDS: usize = 3;
const MAX_MESSAGE: usize = 4096;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_at_checked(N)?;
        self.0 = rest;
        head.try_into().ok()
    }
    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_le_bytes)
    }
    fn f32(&mut self) -> Option<f32> {
        self.take().map(f32::from_le_bytes)
    }
    fn rest(&mut self) -> String {
        String::from_utf8_lossy(std::mem::take(&mut self.0)).into_owned()
    }
}

impl Request {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Request::Open(id) => {
                out.push(1);
                out.extend_from_slice(id.as_bytes());
            }
            Request::Close => out.push(2),
            Request::Focus(x, y) => {
                out.push(3);
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
            }
            Request::Zoom(zoom) => {
                out.push(4);
                out.extend_from_slice(&zoom.to_le_bytes());
            }
            Request::Shoot(shot) => {
                out.push(5);
                out.extend_from_slice(&shot.to_le_bytes());
            }
            Request::Release(slot) => {
                out.push(6);
                out.extend_from_slice(&slot.to_le_bytes());
            }
            Request::Controls(c) => {
                out.push(7);
                out.push(c.manual as u8);
                out.extend_from_slice(&c.ev.to_le_bytes());
                out.extend_from_slice(&c.exposure_us.to_le_bytes());
                out.extend_from_slice(&c.gain.to_le_bytes());
                out.extend_from_slice(&c.wb_ct.to_le_bytes());
            }
        }
        out
    }
}

impl Reply {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (&kind, rest) = bytes.split_first()?;
        let mut reader = Reader(rest);
        Some(match kind {
            1 => Reply::Opened {
                width: reader.u32()?,
                height: reader.u32()?,
                lens: reader.take::<1>()?[0] != 0,
                slots: reader.u32()?,
                slot_bytes: reader.u32()?,
            },
            2 => Reply::Frame {
                slot: reader.u32()?,
                width: reader.u32()?,
                height: reader.u32()?,
                sequence: reader.u64()?,
            },
            3 => Reply::Captured(reader.u32()?),
            4 => Reply::Saved(reader.u32()?),
            5 => Reply::Failed(reader.u32()?, reader.rest()),
            8 => Reply::Focused {
                x: reader.f32()?,
                y: reader.f32()?,
                position: reader.u32()?,
            },
            _ => return None,
        })
    }
}

#[repr(C, align(8))]
struct Control([u8; 64]);

pub fn send(socket: RawFd, bytes: &[u8], fds: &[RawFd]) -> io::Result<()> {
    if fds.len() > MAX_FDS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "too many descriptors",
        ));
    }
    let mut iov = libc::iovec {
        iov_base: bytes.as_ptr() as *mut libc::c_void,
        iov_len: bytes.len(),
    };
    let mut control = Control([0; 64]);
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut iov;
    message.msg_iovlen = 1;
    if !fds.is_empty() {
        let size = std::mem::size_of_val(fds) as u32;
        unsafe {
            message.msg_control = control.0.as_mut_ptr().cast();
            message.msg_controllen = libc::CMSG_SPACE(size) as _;
            let header = libc::CMSG_FIRSTHDR(&message);
            (*header).cmsg_level = libc::SOL_SOCKET;
            (*header).cmsg_type = libc::SCM_RIGHTS;
            (*header).cmsg_len = libc::CMSG_LEN(size) as _;
            let data = libc::CMSG_DATA(header).cast::<RawFd>();
            for (index, fd) in fds.iter().enumerate() {
                data.add(index).write_unaligned(*fd);
            }
        }
    }
    loop {
        let sent = unsafe { libc::sendmsg(socket, &message, libc::MSG_NOSIGNAL) };
        if sent >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

pub fn recv(
    socket: RawFd,
    wait: bool,
) -> io::Result<Option<(Vec<u8>, Vec<OwnedFd>)>> {
    let mut bytes = vec![0u8; MAX_MESSAGE];
    let mut iov = libc::iovec {
        iov_base: bytes.as_mut_ptr().cast(),
        iov_len: bytes.len(),
    };
    let mut control = Control([0; 64]);
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut iov;
    message.msg_iovlen = 1;
    message.msg_control = control.0.as_mut_ptr().cast();
    message.msg_controllen = control.0.len() as _;
    let flags = libc::MSG_CMSG_CLOEXEC | if wait { 0 } else { libc::MSG_DONTWAIT };
    let length = loop {
        let length = unsafe { libc::recvmsg(socket, &mut message, flags) };
        if length >= 0 {
            break length as usize;
        }
        let error = io::Error::last_os_error();
        match error.kind() {
            io::ErrorKind::Interrupted => continue,
            io::ErrorKind::WouldBlock if !wait => return Ok(None),
            _ => return Err(error),
        }
    };
    let mut fds = Vec::new();
    unsafe {
        let mut header = libc::CMSG_FIRSTHDR(&message);
        while !header.is_null() {
            if (*header).cmsg_level == libc::SOL_SOCKET
                && (*header).cmsg_type == libc::SCM_RIGHTS
            {
                let data = libc::CMSG_DATA(header).cast::<RawFd>();
                let count =
                    ((*header).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / size_of::<RawFd>();
                for index in 0..count {
                    fds.push(OwnedFd::from_raw_fd(data.add(index).read_unaligned()));
                }
            }
            header = libc::CMSG_NXTHDR(&message, header);
        }
    }
    if length == 0 && fds.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "Braun session closed",
        ));
    }
    bytes.truncate(length);
    Ok(Some((bytes, fds)))
}

/// Shared memory mapping of Braun's preview slots.
pub struct Shared {
    data: *mut u8,
    length: usize,
    _fd: OwnedFd,
}

unsafe impl Send for Shared {}

impl Shared {
    pub fn open(fd: OwnedFd, length: usize) -> io::Result<Self> {
        if length == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "empty shared preview",
            ));
        }
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                length,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            data: ptr.cast(),
            length,
            _fd: fd,
        })
    }

    pub fn read(&self, offset: usize, length: usize) -> Option<&[u8]> {
        let end = offset.checked_add(length)?;
        if end > self.length {
            return None;
        }
        Some(unsafe { std::slice::from_raw_parts(self.data.add(offset), length) })
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.data.cast(), self.length);
        }
    }
}

pub fn pollee_fd(fd: BorrowedFd<'_>) -> RawFd {
    fd.as_raw_fd()
}
