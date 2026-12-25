//! Hardware-encoded video recording worker.
//!
//! Preview frames arrive from Braun as BGRA, are converted to NV12, pushed
//! through the auto-detected Iris V4L2 encoder (sysfs name
//! `qcom-iris-encoder`; override with DUXCAMERA_ENCODER_DEVICE), and muxed straight into
//! an MP4 file. No ffmpeg/gstreamer process and no software codec is used.

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::mpsc::{self, sync_channel, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::audio::{self, AacEncoder, AudioCapture};
use crate::beauty::BeautySettings;
use crate::enc_sys::{Codec, HardwareEncoder};
use crate::mp4::{AudioConfig, Mp4Summary, Mp4Writer};
use crate::nv12::bgra_to_nv12_into;

enum Message {
    Frame { width: usize, height: usize, bgra: Vec<u8> },
    Stop,
}

enum AudioEvent {
    Packet(Vec<u8>),
    Error(String),
}

struct AudioWorker {
    stop: Arc<AtomicBool>,
    rx: Receiver<AudioEvent>,
    done_rx: Receiver<()>,
    join: Option<JoinHandle<()>>,
    start_offset_ms: Arc<AtomicU64>,
}

impl AudioWorker {
    fn start(video_start: Instant) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let stop_thread = stop.clone();
        let start_offset_ms = Arc::new(AtomicU64::new(0));
        let offset_thread = start_offset_ms.clone();
        let join = thread::Builder::new()
            .name("duxcamera-audio".into())
            .spawn(move || {
                let result = audio_thread(stop_thread, tx.clone(), video_start, offset_thread);
                if let Err(error) = result {
                    let _ = tx.send(AudioEvent::Error(error));
                }
                let _ = done_tx.send(());
            })
            .ok();
        Self {
            stop,
            rx,
            done_rx,
            join,
            start_offset_ms,
        }
    }

    fn stop_and_collect(mut self) -> (Vec<Vec<u8>>, Option<String>, u32) {
        self.stop.store(true, Ordering::SeqCst);
        let done = self.done_rx.recv_timeout(Duration::from_millis(700)).is_ok();
        let mut packets = Vec::new();
        let mut error = None;
        while let Ok(event) = self.rx.try_recv() {
            match event {
                AudioEvent::Packet(packet) if !packet.is_empty() => packets.push(packet),
                AudioEvent::Packet(_) => {}
                AudioEvent::Error(message) => {
                    if error.is_none() {
                        error = Some(message);
                    }
                }
            }
        }
        if done {
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        } else {
            if error.is_none() {
                error = Some("audio capture did not stop in time".into());
            }
            // Detach: the capture read returns within one 21 ms frame and exits.
            self.join.take();
        }
        let offset = self.start_offset_ms.load(Ordering::Relaxed).min(u32::MAX as u64) as u32;
        (packets, error, offset)
    }
}

impl Drop for AudioWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn audio_thread(
    stop: Arc<AtomicBool>,
    tx: Sender<AudioEvent>,
    video_start: Instant,
    start_offset_ms: Arc<AtomicU64>,
) -> Result<(), String> {
    let mut capture = AudioCapture::open()?;
    // The record stream starts capturing inside `open`; whatever time elapsed
    // from the first video frame to here is the audio track's edit-list delay.
    let offset_ms = video_start.elapsed().as_millis().min(u32::MAX as u128) as u64;
    start_offset_ms.store(offset_ms, Ordering::Relaxed);
    let mut encoder = AacEncoder::open(audio::SAMPLE_RATE, audio::CHANNELS, audio::BITRATE)?;
    let frame_len = encoder.frame_length;
    let mut pcm = vec![0i16; frame_len * encoder.channels];
    let mut out = vec![0u8; audio::OUT_CAP];
    while !stop.load(Ordering::Relaxed) {
        capture.read(&mut pcm)?;
        let n = encoder.encode(&pcm, &mut out)?;
        if n > 0 {
            let _ = tx.send(AudioEvent::Packet(out[..n].to_vec()));
        }
    }
    loop {
        let n = encoder.flush(&mut out)?;
        if n == 0 {
            break;
        }
        let _ = tx.send(AudioEvent::Packet(out[..n].to_vec()));
    }
    Ok(())
}

pub struct Recorder {
    tx: Option<SyncSender<Message>>,
    join: Option<JoinHandle<Result<Mp4Summary, String>>>,
    dropped: Arc<AtomicU64>,
    buffers: Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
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

fn encode_nv12(encoder: &mut HardwareEncoder, writer: &mut Mp4Writer, nv12: &[u8]) -> Result<(), String> {
    let mut sink = Sink {
        writer,
        error: None,
    };
    encoder.push(
        nv12,
        &mut sink as *mut Sink<'_> as *mut c_void,
        packet_callback,
    )?;
    if let Some(error) = sink.error {
        return Err(error);
    }
    Ok(())
}

impl Recorder {
    pub fn start(
        path: PathBuf,
        codec: Codec,
        fps: usize,
        bitrate: usize,
        gop: usize,
        audio: bool,
        beauty: Option<BeautySettings>,
    ) -> Self {
        let (tx, rx) = sync_channel::<Message>(3);
        let dropped = Arc::new(AtomicU64::new(0));
        let buffers = Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
        let worker_buffers = buffers.clone();
        let path_string = path.to_string_lossy().into_owned();
        let join = thread::Builder::new()
            .name("duxcamera-encoder".into())
            .spawn(move || worker(rx, worker_buffers, path, codec, fps, bitrate, gop, audio, beauty))
            .expect("spawn hardware recorder thread");
        Self {
            tx: Some(tx),
            join: Some(join),
            dropped,
            buffers,
            codec,
            fps,
            path: path_string,
            stopped: AtomicBool::new(false),
        }
    }

    fn recycle(&self, mut buf: Vec<u8>) {
        let mut pool = self.buffers.lock().unwrap_or_else(|p| p.into_inner());
        if pool.len() < 3 {
            buf.clear();
            pool.push(buf);
        }
    }

    /// Non-blocking handoff with a reusable buffer: one copy from the camera
    /// slot into a pooled buffer; the encoder worker recycles it after NV12
    /// conversion. If the worker is behind, the newest frame is dropped
    /// instead of stalling Braun's preview loop.
    pub fn try_push_slice(&self, width: usize, height: usize, bgra: &[u8]) {
        let Some(tx) = &self.tx else { return };
        let need = width.saturating_mul(height).saturating_mul(4);
        if bgra.len() < need || need == 0 {
            return;
        }
        let mut buf = self
            .buffers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pop()
            .unwrap_or_default();
        buf.clear();
        buf.extend_from_slice(&bgra[..need]);
        match tx.try_send(Message::Frame {
            width,
            height,
            bgra: buf,
        }) {
            Ok(()) => {}
            Err(TrySendError::Full(Message::Frame { bgra, .. })) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                self.recycle(bgra);
            }
            Err(TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
            Err(TrySendError::Disconnected(_)) => {}
        }
    }

    /// Non-blocking handoff when the caller already owns the BGRA buffer
    /// (the effects worker owns its processed frame).
    pub fn try_push_owned(&self, width: usize, height: usize, bgra: Vec<u8>) {
        let Some(tx) = &self.tx else { return };
        match tx.try_send(Message::Frame {
            width,
            height,
            bgra,
        }) {
            Ok(()) => {}
            Err(TrySendError::Full(Message::Frame { bgra, .. })) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                self.recycle(bgra);
            }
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
    buffers: Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
    path: PathBuf,
    codec: Codec,
    fps: usize,
    bitrate: usize,
    gop: usize,
    audio: bool,
    beauty: Option<BeautySettings>,
) -> Result<Mp4Summary, String> {
    let beauty_active = beauty.is_some();
    let mut encoder: Option<HardwareEncoder> = None;
    let mut writer: Option<Mp4Writer> = None;
    let mut audio_worker: Option<AudioWorker> = None;
    let mut video_start: Option<Instant> = None;
    let mut frames = 0usize;
    let mut encoded_total: u64 = 0;
    let mut nv12 = Vec::new();
    let mut last_nv12 = Vec::new();
    let mut has_last_nv12 = false;
    let mut error: Option<String> = None;

    while let Ok(message) = rx.recv() {
        match message {
            Message::Stop => break,
            Message::Frame {
                width,
                height,
                mut bgra,
            } => {
                if error.is_some() {
                    continue;
                }
                let frame_start = *video_start.get_or_insert_with(Instant::now);
                if encoder.is_none() {
                    let even_w = width & !1;
                    let even_h = height & !1;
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
                        Ok(enc) => {
                            encoder = Some(enc);
                            if audio {
                                audio_worker = Some(AudioWorker::start(frame_start));
                            }
                        }
                        Err(e) => {
                            error = Some(e);
                            continue;
                        }
                    }
                }
                if let Some(settings) = beauty.as_ref() {
                    settings.apply_bgra(&mut bgra, width, height);
                }
                let (nw, nh) = bgra_to_nv12_into(&bgra, width, height, &mut nv12);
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
                // If preview processing (stock bokeh is ~100 ms at 800x600)
                // holds back camera frames, repeat the previous frame before
                // encoding the new one, keeping the MP4 duration aligned with
                // wall-clock time and the AAC edit list. Normally this loop
                // does not run.
                let target = ((frame_start.elapsed().as_secs_f64() * fps as f64).floor() as u64) + 1;
                if has_last_nv12 {
                    let max_duplicates = (fps as u64 * 2).max(1);
                    let mut duplicates = 0u64;
                    while encoded_total + 1 < target && duplicates < max_duplicates {
                        if let Err(e) = encode_nv12(enc, writer_ref, &last_nv12) {
                            error = Some(e);
                            break;
                        }
                        encoded_total += 1;
                        duplicates += 1;
                    }
                }
                if error.is_some() {
                    continue;
                }
                if let Err(e) = encode_nv12(enc, writer_ref, &nv12) {
                    error = Some(e);
                    continue;
                }
                encoded_total += 1;
                std::mem::swap(&mut last_nv12, &mut nv12);
                has_last_nv12 = true;
                frames += 1;
                let mut pool = buffers.lock().unwrap_or_else(|p| p.into_inner());
                if pool.len() < 3 {
                    let mut recycled = bgra;
                    recycled.clear();
                    pool.push(recycled);
                }
            }
        }
    }

    let (audio_packets, mut audio_error, audio_start_offset_ms) = match audio_worker.take() {
        Some(worker) => worker.stop_and_collect(),
        None => (Vec::new(), None, 0),
    };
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
    if audio && !audio_packets.is_empty() {
        let config = AudioConfig {
            sample_rate: audio::SAMPLE_RATE,
            channels: audio::CHANNELS,
            bitrate: audio::BITRATE,
            frame_samples: 1024,
            asc: vec![0x11, 0x90],
        };
        match writer.attach_audio(config, &audio_packets, audio_start_offset_ms) {
            Ok(_) => {}
            Err(e) => {
                if audio_error.is_none() {
                    audio_error = Some(format!("attach audio track: {e}"));
                }
            }
        }
    } else if audio && audio_error.is_none() {
        audio_error = Some("no audio packets captured".into());
    }
    let mut summary = writer.finish()?;
    summary.audio_error = audio_error;
    summary.beauty_baked = beauty_active;
    Ok(summary)
}

pub fn encoder_device() -> String {
    // Keep the device overrideable for tests/other kernels without changing
    // the default Y900 Iris encoder node.  IFE980 FD adds extra VFE video
    // nodes, so /dev/videoN numbers are not stable across kernel configs:
    // find the encoder by its sysfs name instead of hardcoding /dev/video16.
    if let Ok(value) = std::env::var("DUXCAMERA_ENCODER_DEVICE") {
        if !value.is_empty() {
            return value;
        }
    }
    let mut candidates = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/sys/class/video4linux") {
        for entry in entries.flatten() {
            let dev_name = entry.file_name();
            let name_path = entry.path().join("name");
            if let Ok(name) = std::fs::read_to_string(name_path) {
                if name.trim() == "qcom-iris-encoder" {
                    candidates.push(format!("/dev/{}", dev_name.to_string_lossy()));
                }
            }
        }
    }
    candidates.sort_by_key(|path| {
        path.rsplit("video")
            .next()
            .and_then(|n| n.parse::<u32>().ok())
            .unwrap_or(u32::MAX)
    });
    candidates
        .into_iter()
        .next()
        .unwrap_or_else(|| "/dev/video16".to_string())
}
