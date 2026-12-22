//! Hardware-encoded video recording worker.
//!
//! Preview frames arrive from Braun as BGRA, are converted to NV12, pushed
//! through the V4L2 Iris encoder (`/dev/video16`), and muxed straight into
//! an MP4 file. No ffmpeg/gstreamer process and no software codec is used.

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};
use std::thread::{self, JoinHandle};

use crate::enc_sys::{Codec, HardwareEncoder};
use crate::mp4::{Mp4Summary, Mp4Writer};
use crate::nv12::bgra_to_nv12;

enum Message {
    Frame { width: usize, height: usize, bgra: Vec<u8> },
    Stop,
}

pub struct Recorder {
    tx: Option<SyncSender<Message>>,
    join: Option<JoinHandle<Result<Mp4Summary, String>>>,
    dropped: Arc<AtomicU64>,
    pub codec: Codec,
    pub fps: usize,
    pub path: String,
    stopped: AtomicBool,
}

struct Sink<'a> {
    writer: &'a mut Mp4Writer,
    error: Option<String>,
}

unsafe extern "C" fn packet_callback(ctx: *mut c_void, data: *const u8, len: usize) {
    let sink = unsafe { &mut *(ctx as *mut Sink<'_>) };
    if sink.error.is_some() || len == 0 || data.is_null() {
        return;
    }
    let packet = unsafe { std::slice::from_raw_parts(data, len) };
    if let Err(error) = sink.writer.push_packet(packet) {
        sink.error = Some(error);
    }
}

impl Recorder {
    pub fn start(
        path: PathBuf,
        codec: Codec,
        fps: usize,
        bitrate: usize,
        gop: usize,
    ) -> Self {
        let (tx, rx) = sync_channel::<Message>(3);
        let dropped = Arc::new(AtomicU64::new(0));
        let path_string = path.to_string_lossy().into_owned();
        let join = thread::Builder::new()
            .name("duxcamera-encoder".into())
            .spawn(move || worker(rx, path, codec, fps, bitrate, gop))
            .expect("spawn hardware recorder thread");
        Self {
            tx: Some(tx),
            join: Some(join),
            dropped,
            codec,
            fps,
            path: path_string,
            stopped: AtomicBool::new(false),
        }
    }

    /// Non-blocking handoff: if the encoder worker is behind, the newest
    /// frame is dropped instead of stalling Braun's preview loop.
    pub fn try_push(&self, width: usize, height: usize, bgra: Vec<u8>) {
        let Some(tx) = &self.tx else { return };
        match tx.try_send(Message::Frame {
            width,
            height,
            bgra,
        }) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            Err(TrySendError::Disconnected(_)) => {}
        }
    }

    pub fn dropped_frames(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    pub fn stop(mut self) -> Result<Mp4Summary, String> {
        self.stop_inner()
    }

    fn stop_inner(&mut self) -> Result<Mp4Summary, String> {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return Err("recorder already stopped".into());
        }
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Message::Stop);
        }
        if let Some(join) = self.join.take() {
            match join.join() {
                Ok(result) => result,
                Err(_) => Err("recorder thread panicked".into()),
            }
        } else {
            Err("recorder was not running".into())
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if !self.stopped.swap(true, Ordering::SeqCst) {
            if let Some(tx) = self.tx.take() {
                let _ = tx.send(Message::Stop);
            }
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        }
    }
}

fn worker(
    rx: Receiver<Message>,
    path: PathBuf,
    codec: Codec,
    fps: usize,
    bitrate: usize,
    gop: usize,
) -> Result<Mp4Summary, String> {
    let mut encoder: Option<HardwareEncoder> = None;
    let mut writer: Option<Mp4Writer> = None;
    let mut frames = 0usize;
    let mut error: Option<String> = None;

    while let Ok(message) = rx.recv() {
        match message {
            Message::Stop => break,
            Message::Frame {
                width,
                height,
                bgra,
            } => {
                if error.is_some() {
                    continue;
                }
                if encoder.is_none() {
                    let (even_w, even_h, _) = bgra_to_nv12(&bgra, width, height);
                    if even_w < 128 || even_h < 128 {
                        error = Some(format!(
                            "preview size {width}x{height} is too small for hardware encode"
                        ));
                        continue;
                    }
                    match Mp4Writer::new(&path, codec, even_w, even_h, fps) {
                        Ok(w) => writer = Some(w),
                        Err(e) => {
                            error = Some(e);
                            continue;
                        }
                    }
                    let device = encoder_device();
                    match HardwareEncoder::open(
                        &device,
                        even_w,
                        even_h,
                        codec,
                        fps,
                        bitrate,
                        gop,
                    ) {
                        Ok(enc) => encoder = Some(enc),
                        Err(e) => {
                            error = Some(e);
                            continue;
                        }
                    }
                }
                let (nw, nh, nv12) = bgra_to_nv12(&bgra, width, height);
                let enc = encoder.as_mut().expect("encoder initialized");
                if nw != enc.width || nh != enc.height {
                    error = Some(format!(
                        "frame size changed during recording: {}x{} -> {nw}x{nh}",
                        enc.width, enc.height
                    ));
                    continue;
                }
                let Some(writer_ref) = writer.as_mut() else {
                    error = Some("MP4 writer missing".into());
                    continue;
                };
                let mut sink = Sink {
                    writer: writer_ref,
                    error: None,
                };
                if let Err(e) = enc.push(
                    &nv12,
                    &mut sink as *mut Sink<'_> as *mut c_void,
                    packet_callback,
                ) {
                    error = Some(e);
                    continue;
                }
                if let Some(e) = sink.error {
                    error = Some(e);
                    continue;
                }
                frames += 1;
            }
        }
    }

    if let Some(e) = error {
        return Err(e);
    }
    if frames == 0 {
        return Err("recording stopped before any video frame was encoded".into());
    }
    let Some(mut encoder) = encoder else {
        return Err("encoder was not initialized".into());
    };
    let Some(mut writer) = writer else {
        return Err("MP4 writer was not initialized".into());
    };
    {
        let mut sink = Sink {
            writer: &mut writer,
            error: None,
        };
        if let Err(e) = encoder.finish(
            &mut sink as *mut Sink<'_> as *mut c_void,
            packet_callback,
        ) {
            return Err(e);
        }
        if let Some(e) = sink.error {
            return Err(e);
        }
    }
    drop(encoder);
    let summary = writer.finish()?;
    Ok(summary)
}

pub fn encoder_device() -> String {
    // Keep the device overrideable for tests/other kernels without changing
    // the default Y900 Iris encoder node.
    match std::env::var("DUXCAMERA_ENCODER_DEVICE") {
        Ok(value) if !value.is_empty() => value,
        _ => "/dev/video16".to_string(),
    }
}
