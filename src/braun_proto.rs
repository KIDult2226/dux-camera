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
    /// 0 auto, 1 HDR (3-frame), 2 night (16-frame); optional trailing byte
    /// for older braun compatibility.
    pub shoot_mode: u8,
}

/// Per-session system beauty override. This request is consumed by the
/// system camera broker; it is never forwarded to hardware braun.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeautyConfig {
    pub enabled: bool,
    pub smooth: f32,
    pub whiten: f32,
    pub rosy: f32,
    pub warmth: f32,
    pub saturation: f32,
    pub mode: u8,
    /// Stock Meishe Beauty extended controls (0..1); trailing optional
    /// fields preserve compatibility with older clients.
    pub eye_size: f32,
    pub face_width: f32,
    pub hairline: f32,
    pub forehead: f32,
    pub jaw: f32,
    pub matte: f32,
}

impl Default for BeautyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            smooth: 0.0,
            whiten: 0.0,
            rosy: 0.0,
            warmth: 0.0,
            saturation: 1.0,
            mode: 0,
            eye_size: 0.0,
            face_width: 0.0,
            hairline: 0.0,
            forehead: 0.0,
            jaw: 0.0,
            matte: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Open(String),
    Close,
    Focus(f32, f32),
    Zoom(f32),
    Shoot(u32, Option<(u32, u32)>),
    Release(u32),
    Controls(Controls),
    Configure(BeautyConfig),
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
            Request::Shoot(shot, size) => {
                out.push(5);
                out.extend_from_slice(&shot.to_le_bytes());
                if let Some((width, height)) = size {
                    out.extend_from_slice(&width.to_le_bytes());
                    out.extend_from_slice(&height.to_le_bytes());
                }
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
                out.push(c.shoot_mode);
            }
            Request::Configure(c) => {
                out.push(8);
                out.push(c.enabled as u8);
                out.extend_from_slice(&c.smooth.to_le_bytes());
                out.extend_from_slice(&c.whiten.to_le_bytes());
                out.extend_from_slice(&c.rosy.to_le_bytes());
                out.extend_from_slice(&c.warmth.to_le_bytes());
                out.extend_from_slice(&c.saturation.to_le_bytes());
                out.push(c.mode);
                out.extend_from_slice(&c.eye_size.to_le_bytes());
                out.extend_from_slice(&c.face_width.to_le_bytes());
                out.extend_from_slice(&c.hairline.to_le_bytes());
                out.extend_from_slice(&c.forehead.to_le_bytes());
                out.extend_from_slice(&c.jaw.to_le_bytes());
                out.extend_from_slice(&c.matte.to_le_bytes());
            }
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (&kind, rest) = bytes.split_first()?;
        let mut reader = Reader(rest);
        Some(match kind {
            1 => Request::Open(reader.rest()),
            2 => Request::Close,
            3 => Request::Focus(reader.f32()?, reader.f32()?),
            4 => Request::Zoom(reader.f32()?),
            5 => {
                let shot = reader.u32()?;
                let size = reader.u32().zip(reader.u32());
                Request::Shoot(shot, size.filter(|&(w, h)| w > 0 && h > 0))
            }
            6 => Request::Release(reader.u32()?),
            7 => Request::Controls(Controls {
                manual: reader.take::<1>()?[0] != 0,
                ev: reader.f32()?,
                exposure_us: reader.f32()?,
                gain: reader.f32()?,
                wb_ct: reader.f32()?,
                shoot_mode: reader.take::<1>().map_or(0, |b| b[0]),
            }),
            8 => Request::Configure(BeautyConfig {
                enabled: reader.take::<1>()?[0] != 0,
                smooth: reader.f32()?,
                whiten: reader.f32()?,
                rosy: reader.f32()?,
                warmth: reader.f32()?,
                saturation: reader.f32()?,
                mode: reader.take::<1>()?[0],
                eye_size: reader.f32().unwrap_or(0.0),
                face_width: reader.f32().unwrap_or(0.0),
                hairline: reader.f32().unwrap_or(0.0),
                forehead: reader.f32().unwrap_or(0.0),
                jaw: reader.f32().unwrap_or(0.0),
                matte: reader.f32().unwrap_or(0.0),
            }),
            _ => return None,
        })
    }
}

impl Reply {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Reply::Opened {
                width,
                height,
                lens,
                slots,
                slot_bytes,
            } => {
                out.push(1);
                out.extend_from_slice(&width.to_le_bytes());
                out.extend_from_slice(&height.to_le_bytes());
                out.push(*lens as u8);
                out.extend_from_slice(&slots.to_le_bytes());
                out.extend_from_slice(&slot_bytes.to_le_bytes());
            }
            Reply::Frame {
                slot,
                width,
                height,
                sequence,
            } => {
                out.push(2);
                out.extend_from_slice(&slot.to_le_bytes());
                out.extend_from_slice(&width.to_le_bytes());
                out.extend_from_slice(&height.to_le_bytes());
                out.extend_from_slice(&sequence.to_le_bytes());
            }
            Reply::Captured(shot) => {
                out.push(3);
                out.extend_from_slice(&shot.to_le_bytes());
            }
            Reply::Saved(shot) => {
                out.push(4);
                out.extend_from_slice(&shot.to_le_bytes());
            }
            Reply::Focused { x, y, position } => {
                out.push(8);
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
                out.extend_from_slice(&position.to_le_bytes());
            }
            Reply::Failed(shot, text) => {
                out.push(5);
                out.extend_from_slice(&shot.to_le_bytes());
                let mut end = text.len().min(MAX_MESSAGE - 8);
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                out.extend_from_slice(&text.as_bytes()[..end]);
            }
        }
        out
    }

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

/// Sends a reply without descriptors if the socket has room, never blocking
/// the caller. Preview frames use this so one slow client cannot stall the
/// broker's single hardware reader thread.
pub fn try_send(socket: RawFd, bytes: &[u8]) -> io::Result<()> {
    let mut iov = libc::iovec {
        iov_base: bytes.as_ptr() as *mut libc::c_void,
        iov_len: bytes.len(),
    };
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut iov;
    message.msg_iovlen = 1;
    loop {
        let sent = unsafe {
            libc::sendmsg(socket, &message, libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT)
        };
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
// Shared mappings are read/written under the owning broker/client locks.
// The hardware frame mapping is only read by the single hardware reader
// while the slot is held; each client mapping is only written while that
// client's `inner` lock is held. An `Arc<Shared>` lets the hardware thread
// read a slot after dropping BrokerState's mutex without copying it first.
unsafe impl Sync for Shared {}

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

    pub fn raw_fd(&self) -> RawFd {
        self._fd.as_raw_fd()
    }

    pub fn write(&self, offset: usize, data: &[u8]) -> bool {
        let Some(end) = offset.checked_add(data.len()) else {
            return false;
        };
        if end > self.length {
            return false;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), self.data.add(offset), data.len());
        }
        true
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

/// Creates a connected SOCK_SEQPACKET pair, the transport Braun's session
/// protocol uses.
pub fn pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [-1i32; 2];
    let rc = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}
