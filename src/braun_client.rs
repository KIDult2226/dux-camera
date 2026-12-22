//! Client for the existing Braun camera service over D-Bus.

use std::collections::HashMap;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::time::Duration;

use serde::Serialize;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedFd as ZOwnedFd, OwnedValue};

use crate::braun_proto::{self, Reply, Request, Shared};

const BUS_NAME: &str = "org.braun";
const OBJECT_PATH: &str = "/org/braun";
const INTERFACE: &str = "org.braun.Camera1";

#[derive(Clone, Debug, Serialize)]
pub struct CameraInfo {
    pub id: String,
    pub name: String,
    pub facing: String,
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f32>,
    pub width: u32,
    pub height: u32,
    pub lens: bool,
    pub tuned: bool,
}

fn proxy() -> Result<Proxy<'static>, String> {
    let connection = Connection::system().map_err(|e| format!("D-Bus system bus: {e}"))?;
    Proxy::new_owned(connection, BUS_NAME, OBJECT_PATH, INTERFACE)
        .map_err(|e| format!("Braun D-Bus proxy: {e}"))
}

pub fn cameras() -> Result<Vec<CameraInfo>, String> {
    let cameras: Vec<HashMap<String, OwnedValue>> = proxy()?
        .get_property("Cameras")
        .map_err(|e| format!("Braun Cameras property: {e}"))?;
    Ok(cameras
        .into_iter()
        .map(|camera| {
            let text = |key: &str| {
                camera
                    .get(key)
                    .and_then(|value| String::try_from(value.try_clone().ok()?).ok())
                    .unwrap_or_default()
            };
            let number = |key: &str| {
                camera
                    .get(key)
                    .and_then(|value| u32::try_from(value).ok())
                    .unwrap_or(0)
            };
            let flag = |key: &str| {
                camera
                    .get(key)
                    .and_then(|value| bool::try_from(value).ok())
                    .unwrap_or(false)
            };
            CameraInfo {
                id: text("id"),
                name: text("name"),
                facing: text("facing"),
                role: text("role"),
                zoom: camera
                    .get("zoom")
                    .and_then(|value| f64::try_from(value).ok())
                    .map(|zoom| zoom as f32),
                width: number("width"),
                height: number("height"),
                lens: flag("lens"),
                tuned: flag("tuned"),
            }
        })
        .collect())
}

pub struct BraunSession {
    socket: OwnedFd,
    shared: Option<(Shared, usize)>,
}

impl BraunSession {
    pub fn connect() -> Result<Self, String> {
        let socket: ZOwnedFd = proxy()?
            .call("Connect", &())
            .map_err(|e| format!("Braun Connect: {e}"))?;
        Ok(Self {
            socket: socket.into(),
            shared: None,
        })
    }

    pub fn raw_fd(&self) -> i32 {
        self.socket.as_raw_fd()
    }

    pub fn fd(&self) -> &OwnedFd {
        &self.socket
    }

    pub fn send(&self, request: &Request, fds: &[i32]) -> io::Result<()> {
        braun_proto::send(self.socket.as_raw_fd(), &request.encode(), fds)
    }

    pub fn poll(&self, timeout_ms: i32) -> io::Result<()> {
        let mut pfd = libc::pollfd {
            fd: self.socket.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ret = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if ret < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                return Ok(());
            }
            return Err(err);
        }
        Ok(())
    }

    pub fn next(&mut self, wait: bool) -> io::Result<Option<Reply>> {
        loop {
            let Some((bytes, fds)) = braun_proto::recv(self.socket.as_raw_fd(), wait)? else {
                return Ok(None);
            };
            let Some(reply) = Reply::decode(&bytes) else {
                continue;
            };
            if let Reply::Opened {
                slots, slot_bytes, ..
            } = reply
            {
                let Some(fd) = fds.into_iter().next() else {
                    return Err(io::Error::other("Braun Opened without frame memfd"));
                };
                let slot_bytes = slot_bytes as usize;
                let shared = Shared::open(fd, slots as usize * slot_bytes)?;
                self.shared = Some((shared, slot_bytes));
            }
            return Ok(Some(reply));
        }
    }

    pub fn frame(&self, slot: u32, width: u32, height: u32) -> Option<&[u8]> {
        let (shared, slot_bytes) = self.shared.as_ref()?;
        let length = width as usize * height as usize * 4;
        if length > *slot_bytes {
            return None;
        }
        shared.read(slot as usize * slot_bytes, length)
    }
}

pub fn open_camera(id: &str) -> Result<BraunSession, String> {
    let session = BraunSession::connect()?;
    session
        .send(&Request::Open(id.to_string()), &[])
        .map_err(|e| format!("Braun Open({id}): {e}"))?;
    Ok(session)
}
