//! Minimal ISO BMFF (MP4) writer for H.264/HEVC hardware encoder streams.
//!
//! Samples are streamed straight to `mdat`; only per-sample metadata (size,
//! offset, keyframe flag) is kept in memory. `moov` is written at the end so
//! memory use stays flat regardless of recording length.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::enc_sys::Codec;

#[derive(Clone, Debug)]
struct Sample {
    offset: u64,
    size: u32,
    keyframe: bool,
}

#[derive(Clone, Debug)]
pub struct Mp4Summary {
    pub path: String,
    pub bytes: u64,
    pub samples: usize,
    pub keyframes: usize,
    pub keyframes_per_sec: u32,
    pub width: usize,
    pub height: usize,
    pub fps: usize,
    pub codec: String,
    pub duration_ms: u64,
    pub audio: Option<AudioSummary>,
    pub audio_error: Option<String>,
    pub beauty_baked: bool,
}

#[derive(Clone, Debug)]
pub struct AudioConfig {
    pub sample_rate: u32,
    pub channels: u16,
    pub bitrate: u32,
    pub frame_samples: u32,
    pub asc: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct AudioSummary {
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub frames: usize,
    pub duration_ms: u64,
    pub start_offset_ms: u64,
}

struct AudioTrack {
    config: AudioConfig,
    data_start: u64,
    sizes: Vec<u32>,
    start_offset_ms: u32,
}

pub struct Mp4Writer {
    path: PathBuf,
    file: File,
    codec: Codec,
    width: usize,
    height: usize,
    fps: usize,
    mdat_start: u64,
    data_start: u64,
    samples: Vec<Sample>,
    audio: Option<AudioTrack>,
    vps: Vec<Vec<u8>>,
    sps: Vec<Vec<u8>>,
    pps: Vec<Vec<u8>>,
    finished: bool,
}

impl Mp4Writer {
    pub fn new(
        path: impl AsRef<Path>,
        codec: Codec,
        width: usize,
        height: usize,
        fps: usize,
    ) -> Result<Self, String> {
        if width == 0 || height == 0 || fps == 0 {
            return Err("invalid MP4 dimensions or fps".into());
        }
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("create output directory {}: {e}", parent.display()))?;
            }
        }
        let mut file =
            File::create(&path).map_err(|e| format!("create {}: {e}", path.display()))?;
        let mut ftyp = Vec::new();
        box_(&mut ftyp, b"ftyp", &{
            let mut payload = Vec::new();
            payload.extend_from_slice(b"isom");
            payload.extend_from_slice(&0x200u32.to_be_bytes());
            payload.extend_from_slice(b"isom");
            payload.extend_from_slice(b"iso2");
            payload.extend_from_slice(b"avc1");
            payload.extend_from_slice(b"mp41");
            payload
        });
        file.write_all(&ftyp)
            .map_err(|e| format!("write ftyp: {e}"))?;
        let mdat_start = file
            .stream_position()
            .map_err(|e| format!("mdat position: {e}"))?;
        file.write_all(&[0u8; 8])
            .map_err(|e| format!("write mdat header: {e}"))?;
        let data_start = mdat_start + 8;
        Ok(Self {
            path,
            file,
            codec,
            width,
            height,
            fps,
            mdat_start,
            data_start,
            samples: Vec::new(),
            audio: None,
            vps: Vec::new(),
            sps: Vec::new(),
            pps: Vec::new(),
            finished: false,
        })
    }

    /// Append a contiguous AAC audio track after the video samples. Called
    /// once just before `finish`; encoded packets are buffered by the caller.
    pub fn attach_audio(
        &mut self,
        config: AudioConfig,
        packets: &[Vec<u8>],
        start_offset_ms: u32,
    ) -> Result<bool, String> {
        if self.finished {
            return Err("MP4 writer already finished".into());
        }
        if self.audio.is_some() {
            return Err("audio track already attached".into());
        }
        let valid: Vec<&[u8]> = packets.iter().filter(|p| !p.is_empty()).map(|p| p.as_slice()).collect();
        if valid.is_empty() {
            return Ok(false);
        }
        if config.sample_rate == 0 || config.channels == 0 || config.frame_samples == 0 {
            return Err("invalid audio config".into());
        }
        let data_start = self
            .file
            .stream_position()
            .map_err(|e| format!("audio position: {e}"))?;
        let mut sizes = Vec::with_capacity(valid.len());
        for packet in valid {
            if packet.len() > u32::MAX as usize {
                return Err("AAC packet too large".into());
            }
            self.file
                .write_all(packet)
                .map_err(|e| format!("write audio sample: {e}"))?;
            sizes.push(packet.len() as u32);
        }
        self.audio = Some(AudioTrack {
            config,
            data_start,
            sizes,
            // Keep edit-list offset sane for odd capture stalls.
            start_offset_ms: start_offset_ms.min(60_000),
        });
        Ok(true)
    }

    /// Push one Annex B access unit. Returns true if it produced a video
    /// sample, false if it only carried parameter sets / AUD.
    pub fn push_packet(&mut self, packet: &[u8]) -> Result<bool, String> {
        if self.finished {
            return Err("MP4 writer already finished".into());
        }
        let nals = split_annex_b(packet);
        let mut payload = Vec::with_capacity(packet.len());
        let mut keyframe = false;
        match self.codec {
            Codec::H264 => {
                for nal in nals {
                    if nal.is_empty() {
                        continue;
                    }
                    let nal_type = nal[0] & 0x1f;
                    match nal_type {
                        7 => self.sps = vec![nal.to_vec()],
                        8 => self.pps = vec![nal.to_vec()],
                        9 => {}
                        _ => {
                            if nal_type == 5 {
                                keyframe = true;
                            }
                            if nal.len() > u32::MAX as usize {
                                return Err("H264 NAL too large".into());
                            }
                            payload.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                            payload.extend_from_slice(nal);
                        }
                    }
                }
            }
            Codec::Hevc => {
                for nal in nals {
                    if nal.is_empty() {
                        continue;
                    }
                    let nal_type = (nal[0] >> 1) & 0x3f;
                    match nal_type {
                        32 => self.vps = vec![nal.to_vec()],
                        33 => self.sps = vec![nal.to_vec()],
                        34 => self.pps = vec![nal.to_vec()],
                        35 => {}
                        _ => {
                            if (16..=21).contains(&nal_type) {
                                keyframe = true;
                            }
                            if nal.len() > u32::MAX as usize {
                                return Err("HEVC NAL too large".into());
                            }
                            payload.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                            payload.extend_from_slice(nal);
                        }
                    }
                }
            }
        }
        if payload.is_empty() {
            return Ok(false);
        }
        let offset = self
            .file
            .stream_position()
            .map_err(|e| format!("sample position: {e}"))?;
        self.file
            .write_all(&payload)
            .map_err(|e| format!("write sample: {e}"))?;
        self.samples.push(Sample {
            offset,
            size: payload.len() as u32,
            keyframe,
        });
        Ok(true)
    }

    pub fn finish(mut self) -> Result<Mp4Summary, String> {
        if self.samples.is_empty() {
            return Err("no encoded samples were written".into());
        }
        if self.sps.is_empty() || self.pps.is_empty() {
            return Err("encoder did not emit SPS/PPS".into());
        }
        if self.codec == Codec::Hevc && self.vps.is_empty() {
            return Err("HEVC encoder did not emit VPS".into());
        }
        let end = self
            .file
            .stream_position()
            .map_err(|e| format!("finish position: {e}"))?;
        let mdat_size = end - self.mdat_start;
        if mdat_size > u32::MAX as u64 || self.data_start > u32::MAX as u64 {
            return Err("MP4 exceeds 4 GiB mdat limit".into());
        }
        self.file
            .seek(SeekFrom::Start(self.mdat_start))
            .map_err(|e| format!("seek mdat: {e}"))?;
        self.file
            .write_all(&(mdat_size as u32).to_be_bytes())
            .map_err(|e| format!("patch mdat size: {e}"))?;
        self.file
            .write_all(b"mdat")
            .map_err(|e| format!("patch mdat type: {e}"))?;
        self.file
            .seek(SeekFrom::Start(end))
            .map_err(|e| format!("seek end: {e}"))?;
        let moov = self.build_moov()?;
        self.file
            .write_all(&moov)
            .map_err(|e| format!("write moov: {e}"))?;
        self.file
            .flush()
            .map_err(|e| format!("flush MP4: {e}"))?;
        let final_end = self
            .file
            .stream_position()
            .map_err(|e| format!("final position: {e}"))?;
        let keyframes = self.samples.iter().filter(|s| s.keyframe).count();
        let duration_ms = (self.samples.len() as u64 * 1000) / self.fps as u64;
        let audio = self.audio.as_ref().map(|track| {
            let frames = track.sizes.len();
            let duration_ms = (frames as u64 * track.config.frame_samples as u64 * 1000
                / track.config.sample_rate as u64)
                .max(1);
            AudioSummary {
                codec: "aac-lc".to_string(),
                sample_rate: track.config.sample_rate,
                channels: track.config.channels,
                frames,
                duration_ms,
                start_offset_ms: track.start_offset_ms as u64,
            }
        });
        self.finished = true;
        Ok(Mp4Summary {
            path: self.path.to_string_lossy().into_owned(),
            bytes: final_end,
            samples: self.samples.len(),
            keyframes,
            keyframes_per_sec: 1,
            width: self.width,
            height: self.height,
            fps: self.fps,
            codec: self.codec.as_str().to_string(),
            duration_ms,
            audio,
            audio_error: None,
            beauty_baked: false,
        })
    }

    fn build_moov(&self) -> Result<Vec<u8>, String> {
        let sample_count = self.samples.len() as u32;
        let movie_timescale = 1000u32;
        let duration_ms =
            ((self.samples.len() as u64 * 1000) / self.fps as u64).min(u32::MAX as u64) as u32;
        let audio_duration_ms = self
            .audio
            .as_ref()
            .map(|track| {
                let media = (track.sizes.len() as u64 * track.config.frame_samples as u64 * 1000
                    / track.config.sample_rate as u64)
                    .max(1);
                (track.start_offset_ms as u64 + media).min(u32::MAX as u64) as u32
            })
            .unwrap_or(0);
        let movie_duration_ms = duration_ms.max(audio_duration_ms);
        let audio_present = self.audio.as_ref().is_some_and(|t| !t.sizes.is_empty());
        let media_timescale = (self.fps as u32) * 1000;
        let sample_delta = 1000u32;
        let media_duration =
            (sample_count as u64 * sample_delta as u64).min(u32::MAX as u64) as u32;

        let mut mvhd = Vec::new();
        full_box(&mut mvhd, b"mvhd", 0, 0, {
            let mut p = Vec::new();
            p.extend_from_slice(&0u32.to_be_bytes()); // creation
            p.extend_from_slice(&0u32.to_be_bytes()); // modification
            p.extend_from_slice(&movie_timescale.to_be_bytes());
            p.extend_from_slice(&movie_duration_ms.to_be_bytes());
            p.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // rate
            p.extend_from_slice(&0x0100u16.to_be_bytes()); // volume
            p.extend_from_slice(&[0u8; 10]);
            for v in [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
                p.extend_from_slice(&v.to_be_bytes());
            }
            p.extend_from_slice(&[0u8; 24]);
            p.extend_from_slice(&(if audio_present { 3u32 } else { 2u32 }).to_be_bytes());
            p
        });

        let mut tkhd = Vec::new();
        full_box(&mut tkhd, b"tkhd", 0, 3, {
            let mut p = Vec::new();
            p.extend_from_slice(&0u32.to_be_bytes());
            p.extend_from_slice(&0u32.to_be_bytes());
            p.extend_from_slice(&1u32.to_be_bytes()); // track ID
            p.extend_from_slice(&0u32.to_be_bytes());
            p.extend_from_slice(&duration_ms.to_be_bytes());
            p.extend_from_slice(&[0u8; 8]);
            p.extend_from_slice(&0u16.to_be_bytes()); // layer
            p.extend_from_slice(&0u16.to_be_bytes()); // alternate group
            p.extend_from_slice(&0u16.to_be_bytes()); // volume
            p.extend_from_slice(&0u16.to_be_bytes()); // reserved
            for v in [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
                p.extend_from_slice(&v.to_be_bytes());
            }
            p.extend_from_slice(&((self.width as u32) << 16).to_be_bytes());
            p.extend_from_slice(&((self.height as u32) << 16).to_be_bytes());
            p
        });

        let mut mdhd = Vec::new();
        full_box(&mut mdhd, b"mdhd", 0, 0, {
            let mut p = Vec::new();
            p.extend_from_slice(&0u32.to_be_bytes());
            p.extend_from_slice(&0u32.to_be_bytes());
            p.extend_from_slice(&media_timescale.to_be_bytes());
            p.extend_from_slice(&media_duration.to_be_bytes());
            p.extend_from_slice(&0x55c4u16.to_be_bytes()); // und
            p.extend_from_slice(&0u16.to_be_bytes());
            p
        });

        let mut hdlr = Vec::new();
        full_box(&mut hdlr, b"hdlr", 0, 0, {
            let mut p = Vec::new();
            p.extend_from_slice(&0u32.to_be_bytes());
            p.extend_from_slice(b"vide");
            p.extend_from_slice(&[0u8; 12]);
            p.extend_from_slice(b"VideoHandler\0");
            p
        });

        let mut vmhd = Vec::new();
        full_box(&mut vmhd, b"vmhd", 0, 1, {
            let mut p = Vec::new();
            p.extend_from_slice(&0u16.to_be_bytes());
            p.extend_from_slice(&[0u8; 6]);
            p
        });

        let mut url = Vec::new();
        full_box(&mut url, b"url ", 0, 1, Vec::new());
        let mut dref = Vec::new();
        full_box(&mut dref, b"dref", 0, 0, {
            let mut p = Vec::new();
            p.extend_from_slice(&1u32.to_be_bytes());
            p.extend_from_slice(&url);
            p
        });
        let mut dinf = Vec::new();
        box_(&mut dinf, b"dinf", &dref);

        let config_box = match self.codec {
            Codec::H264 => build_avcc(&self.sps[0], &self.pps[0])?,
            Codec::Hevc => {
                let sps = parse_hevc_sps(&self.sps[0]).unwrap_or_else(|_| HevcSps::main_fallback());
                build_hvcc(
                    &sps,
                    &self.vps[0],
                    &self.sps[0],
                    &self.pps[0],
                )
            }
        };
        let entry_type: &[u8; 4] = match self.codec {
            Codec::H264 => b"avc1",
            Codec::Hevc => b"hvc1",
        };
        let sample_entry = build_visual_sample_entry(
            entry_type,
            self.width,
            self.height,
            &config_box,
        );
        let mut stsd = Vec::new();
        full_box(&mut stsd, b"stsd", 0, 0, {
            let mut p = Vec::new();
            p.extend_from_slice(&1u32.to_be_bytes());
            p.extend_from_slice(&sample_entry);
            p
        });

        let mut stts = Vec::new();
        full_box(&mut stts, b"stts", 0, 0, {
            let mut p = Vec::new();
            p.extend_from_slice(&1u32.to_be_bytes());
            p.extend_from_slice(&sample_count.to_be_bytes());
            p.extend_from_slice(&sample_delta.to_be_bytes());
            p
        });

        let sync: Vec<u32> = {
            let mut v: Vec<u32> = self
                .samples
                .iter()
                .enumerate()
                .filter(|(_, s)| s.keyframe)
                .map(|(i, _)| (i + 1) as u32)
                .collect();
            if v.is_empty() {
                v.push(1);
            }
            v
        };
        let mut stss = Vec::new();
        full_box(&mut stss, b"stss", 0, 0, {
            let mut p = Vec::new();
            p.extend_from_slice(&(sync.len() as u32).to_be_bytes());
            for entry in &sync {
                p.extend_from_slice(&entry.to_be_bytes());
            }
            p
        });

        let mut stsc = Vec::new();
        full_box(&mut stsc, b"stsc", 0, 0, {
            let mut p = Vec::new();
            p.extend_from_slice(&1u32.to_be_bytes());
            p.extend_from_slice(&1u32.to_be_bytes());
            p.extend_from_slice(&sample_count.to_be_bytes());
            p.extend_from_slice(&1u32.to_be_bytes());
            p
        });

        let mut stsz = Vec::new();
        full_box(&mut stsz, b"stsz", 0, 0, {
            let mut p = Vec::new();
            p.extend_from_slice(&0u32.to_be_bytes());
            p.extend_from_slice(&sample_count.to_be_bytes());
            for sample in &self.samples {
                p.extend_from_slice(&sample.size.to_be_bytes());
            }
            p
        });

        let mut stco = Vec::new();
        full_box(&mut stco, b"stco", 0, 0, {
            let mut p = Vec::new();
            p.extend_from_slice(&1u32.to_be_bytes());
            p.extend_from_slice(&(self.data_start as u32).to_be_bytes());
            p
        });

        let mut stbl = Vec::new();
        stbl.extend_from_slice(&stsd);
        stbl.extend_from_slice(&stts);
        stbl.extend_from_slice(&stss);
        stbl.extend_from_slice(&stsc);
        stbl.extend_from_slice(&stsz);
        stbl.extend_from_slice(&stco);
        let mut stbl_box = Vec::new();
        box_(&mut stbl_box, b"stbl", &stbl);

        let mut minf_payload = Vec::new();
        minf_payload.extend_from_slice(&vmhd);
        minf_payload.extend_from_slice(&dinf);
        minf_payload.extend_from_slice(&stbl_box);
        let mut minf = Vec::new();
        box_(&mut minf, b"minf", &minf_payload);

        let mut mdia_payload = Vec::new();
        mdia_payload.extend_from_slice(&mdhd);
        mdia_payload.extend_from_slice(&hdlr);
        mdia_payload.extend_from_slice(&minf);
        let mut mdia = Vec::new();
        box_(&mut mdia, b"mdia", &mdia_payload);

        let mut trak_payload = Vec::new();
        trak_payload.extend_from_slice(&tkhd);
        trak_payload.extend_from_slice(&mdia);
        let mut trak = Vec::new();
        box_(&mut trak, b"trak", &trak_payload);

        let mut moov_payload = Vec::new();
        moov_payload.extend_from_slice(&mvhd);
        moov_payload.extend_from_slice(&trak);
        if let Some(audio) = &self.audio {
            if !audio.sizes.is_empty() {
                moov_payload.extend_from_slice(&build_audio_trak(audio, audio_duration_ms)?);
            }
        }
        let mut moov = Vec::new();
        box_(&mut moov, b"moov", &moov_payload);
        Ok(moov)
    }
}

fn build_audio_trak(track: &AudioTrack, duration_ms: u32) -> Result<Vec<u8>, String> {
    let frames = track.sizes.len() as u32;
    if frames == 0 {
        return Err("empty audio track".into());
    }
    let media_duration = (frames as u64)
        .saturating_mul(track.config.frame_samples as u64)
        .min(u32::MAX as u64) as u32;
    let edit_media_duration_ms = ((media_duration as u64 * 1000)
        / track.config.sample_rate as u64)
        .max(1) as u32;
    if track.data_start > u32::MAX as u64 {
        return Err("MP4 audio offset exceeds 32-bit stco".into());
    }
    let mut tkhd = Vec::new();
    full_box(&mut tkhd, b"tkhd", 0, 3, {
        let mut p = Vec::new();
        p.extend_from_slice(&0u32.to_be_bytes());
        p.extend_from_slice(&0u32.to_be_bytes());
        p.extend_from_slice(&2u32.to_be_bytes()); // track ID
        p.extend_from_slice(&0u32.to_be_bytes());
        p.extend_from_slice(&duration_ms.to_be_bytes());
        p.extend_from_slice(&[0u8; 8]);
        p.extend_from_slice(&0u16.to_be_bytes());
        p.extend_from_slice(&0u16.to_be_bytes());
        p.extend_from_slice(&0x0100u16.to_be_bytes()); // volume
        p.extend_from_slice(&0u16.to_be_bytes());
        for v in [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
            p.extend_from_slice(&v.to_be_bytes());
        }
        p.extend_from_slice(&0u32.to_be_bytes());
        p.extend_from_slice(&0u32.to_be_bytes());
        p
    });
    let mut mdhd = Vec::new();
    full_box(&mut mdhd, b"mdhd", 0, 0, {
        let mut p = Vec::new();
        p.extend_from_slice(&0u32.to_be_bytes());
        p.extend_from_slice(&0u32.to_be_bytes());
        p.extend_from_slice(&track.config.sample_rate.to_be_bytes());
        p.extend_from_slice(&media_duration.to_be_bytes());
        p.extend_from_slice(&0x55c4u16.to_be_bytes());
        p.extend_from_slice(&0u16.to_be_bytes());
        p
    });
    let mut hdlr = Vec::new();
    full_box(&mut hdlr, b"hdlr", 0, 0, {
        let mut p = Vec::new();
        p.extend_from_slice(&0u32.to_be_bytes());
        p.extend_from_slice(b"soun");
        p.extend_from_slice(&[0u8; 12]);
        p.extend_from_slice(b"SoundHandler\0");
        p
    });
    let mut smhd = Vec::new();
    full_box(&mut smhd, b"smhd", 0, 0, {
        let mut p = Vec::new();
        p.extend_from_slice(&0u16.to_be_bytes());
        p.extend_from_slice(&0u16.to_be_bytes());
        p
    });
    let mut url = Vec::new();
    full_box(&mut url, b"url ", 0, 1, Vec::new());
    let mut dref = Vec::new();
    full_box(&mut dref, b"dref", 0, 0, {
        let mut p = Vec::new();
        p.extend_from_slice(&1u32.to_be_bytes());
        p.extend_from_slice(&url);
        p
    });
    let mut dinf = Vec::new();
    box_(&mut dinf, b"dinf", &dref);
    let sample_entry = build_audio_sample_entry(&track.config);
    let mut stsd = Vec::new();
    full_box(&mut stsd, b"stsd", 0, 0, {
        let mut p = Vec::new();
        p.extend_from_slice(&1u32.to_be_bytes());
        p.extend_from_slice(&sample_entry);
        p
    });
    let mut stts = Vec::new();
    full_box(&mut stts, b"stts", 0, 0, {
        let mut p = Vec::new();
        p.extend_from_slice(&1u32.to_be_bytes());
        p.extend_from_slice(&frames.to_be_bytes());
        p.extend_from_slice(&track.config.frame_samples.to_be_bytes());
        p
    });
    let mut stsc = Vec::new();
    full_box(&mut stsc, b"stsc", 0, 0, {
        let mut p = Vec::new();
        p.extend_from_slice(&1u32.to_be_bytes());
        p.extend_from_slice(&1u32.to_be_bytes());
        p.extend_from_slice(&frames.to_be_bytes());
        p.extend_from_slice(&1u32.to_be_bytes());
        p
    });
    let mut stsz = Vec::new();
    full_box(&mut stsz, b"stsz", 0, 0, {
        let mut p = Vec::new();
        p.extend_from_slice(&0u32.to_be_bytes());
        p.extend_from_slice(&frames.to_be_bytes());
        for size in &track.sizes {
            p.extend_from_slice(&size.to_be_bytes());
        }
        p
    });
    let mut stco = Vec::new();
    full_box(&mut stco, b"stco", 0, 0, {
        let mut p = Vec::new();
        p.extend_from_slice(&1u32.to_be_bytes());
        p.extend_from_slice(&(track.data_start as u32).to_be_bytes());
        p
    });
    let mut stbl = Vec::new();
    stbl.extend_from_slice(&stsd);
    stbl.extend_from_slice(&stts);
    stbl.extend_from_slice(&stsc);
    stbl.extend_from_slice(&stsz);
    stbl.extend_from_slice(&stco);
    let mut stbl_box = Vec::new();
    box_(&mut stbl_box, b"stbl", &stbl);
    let mut minf_payload = Vec::new();
    minf_payload.extend_from_slice(&smhd);
    minf_payload.extend_from_slice(&dinf);
    minf_payload.extend_from_slice(&stbl_box);
    let mut minf = Vec::new();
    box_(&mut minf, b"minf", &minf_payload);
    let mut mdia_payload = Vec::new();
    mdia_payload.extend_from_slice(&mdhd);
    mdia_payload.extend_from_slice(&hdlr);
    mdia_payload.extend_from_slice(&minf);
    let mut mdia = Vec::new();
    box_(&mut mdia, b"mdia", &mdia_payload);
    let mut trak_payload = Vec::new();
    trak_payload.extend_from_slice(&tkhd);
    if track.start_offset_ms > 0 {
        // Delay audio by the measured capture-start latency (movie timescale
        // is 1 ms): empty edit, then the whole audio media.
        let mut elst_payload = Vec::new();
        elst_payload.extend_from_slice(&2u32.to_be_bytes());
        elst_payload.extend_from_slice(&track.start_offset_ms.to_be_bytes());
        elst_payload.extend_from_slice(&(-1i32).to_be_bytes());
        elst_payload.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        elst_payload.extend_from_slice(&edit_media_duration_ms.to_be_bytes());
        elst_payload.extend_from_slice(&0u32.to_be_bytes());
        elst_payload.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        let mut elst = Vec::new();
        full_box(&mut elst, b"elst", 0, 0, elst_payload);
        let mut trak_edts = Vec::new();
        box_(&mut trak_edts, b"edts", &elst);
        trak_payload.extend_from_slice(&trak_edts);
    }
    trak_payload.extend_from_slice(&mdia);
    let mut trak = Vec::new();
    box_(&mut trak, b"trak", &trak_payload);
    Ok(trak)
}

fn build_audio_sample_entry(config: &AudioConfig) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&[0u8; 6]);
    payload.extend_from_slice(&1u16.to_be_bytes()); // data reference index
    payload.extend_from_slice(&[0u8; 8]); // reserved
    payload.extend_from_slice(&config.channels.to_be_bytes());
    payload.extend_from_slice(&16u16.to_be_bytes()); // sample size
    payload.extend_from_slice(&0u16.to_be_bytes());
    payload.extend_from_slice(&0u16.to_be_bytes());
    payload.extend_from_slice(&(config.sample_rate << 16).to_be_bytes());
    payload.extend_from_slice(&build_esds(config));
    let mut out = Vec::new();
    box_(&mut out, b"mp4a", &payload);
    out
}

fn build_esds(config: &AudioConfig) -> Vec<u8> {
    let asc: &[u8] = if config.asc.is_empty() {
        &[0x11, 0x90]
    } else {
        &config.asc
    };
    let mut dsi = Vec::new();
    dsi.push(0x05);
    dsi.push(asc.len() as u8);
    dsi.extend_from_slice(asc);

    let mut dcd_body = Vec::new();
    dcd_body.push(0x40); // MPEG-4 Audio
    dcd_body.push(0x15); // audio stream
    dcd_body.extend_from_slice(&[0u8; 3]); // bufferSizeDB
    dcd_body.extend_from_slice(&config.bitrate.to_be_bytes());
    dcd_body.extend_from_slice(&config.bitrate.to_be_bytes());
    dcd_body.extend_from_slice(&dsi);
    let mut dcd = Vec::new();
    dcd.push(0x04);
    dcd.push(dcd_body.len() as u8);
    dcd.extend_from_slice(&dcd_body);

    let sl = [0x06u8, 0x01, 0x02];
    let mut es_body = Vec::new();
    es_body.extend_from_slice(&2u16.to_be_bytes()); // ES_ID
    es_body.push(0); // flags
    es_body.extend_from_slice(&dcd);
    es_body.extend_from_slice(&sl);
    let mut es = Vec::new();
    es.push(0x03);
    es.push(es_body.len() as u8);
    es.extend_from_slice(&es_body);

    let mut out = Vec::new();
    full_box(&mut out, b"esds", 0, 0, es);
    out
}

fn box_(out: &mut Vec<u8>, typ: &[u8; 4], payload: &[u8]) {
    let size = (payload.len() + 8) as u32;
    out.extend_from_slice(&size.to_be_bytes());
    out.extend_from_slice(typ);
    out.extend_from_slice(payload);
}

fn full_box(out: &mut Vec<u8>, typ: &[u8; 4], version: u8, flags: u32, payload: Vec<u8>) {
    let mut all = Vec::with_capacity(payload.len() + 4);
    all.push(version);
    all.extend_from_slice(&[(flags >> 16) as u8, (flags >> 8) as u8, flags as u8]);
    all.extend_from_slice(&payload);
    box_(out, typ, &all);
}

fn build_visual_sample_entry(
    typ: &[u8; 4],
    width: usize,
    height: usize,
    config: &[u8],
) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&[0u8; 6]);
    payload.extend_from_slice(&1u16.to_be_bytes()); // data reference index
    payload.extend_from_slice(&[0u8; 16]); // pre_defined/reserved/pre_defined[3]
    payload.extend_from_slice(&(width as u16).to_be_bytes());
    payload.extend_from_slice(&(height as u16).to_be_bytes());
    payload.extend_from_slice(&0x0048_0000u32.to_be_bytes());
    payload.extend_from_slice(&0x0048_0000u32.to_be_bytes());
    payload.extend_from_slice(&0u32.to_be_bytes());
    payload.extend_from_slice(&1u16.to_be_bytes());
    payload.extend_from_slice(&[0u8; 32]);
    payload.extend_from_slice(&0x0018u16.to_be_bytes());
    payload.extend_from_slice(&0xffffu16.to_be_bytes());
    payload.extend_from_slice(config);
    let mut out = Vec::new();
    box_(&mut out, typ, &payload);
    out
}

fn build_avcc(sps: &[u8], pps: &[u8]) -> Result<Vec<u8>, String> {
    if sps.len() < 4 {
        return Err("H264 SPS too short".into());
    }
    let mut payload = Vec::new();
    payload.push(1);
    payload.push(sps[1]);
    payload.push(sps[2]);
    payload.push(sps[3]);
    payload.push(0xff);
    payload.push(0xe1);
    payload.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    payload.extend_from_slice(sps);
    payload.push(1);
    payload.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    payload.extend_from_slice(pps);
    let mut out = Vec::new();
    box_(&mut out, b"avcC", &payload);
    Ok(out)
}

#[derive(Clone, Debug)]
struct HevcSps {
    profile_space: u8,
    tier: u8,
    profile_idc: u8,
    compat: u32,
    constraint: [u8; 6],
    level_idc: u8,
    chroma_format_idc: u8,
    bit_depth_luma_minus8: u8,
    bit_depth_chroma_minus8: u8,
}

impl HevcSps {
    fn main_fallback() -> Self {
        Self {
            profile_space: 0,
            tier: 0,
            profile_idc: 1,
            compat: 0x6000_0000,
            constraint: [0; 6],
            level_idc: 120,
            chroma_format_idc: 1,
            bit_depth_luma_minus8: 0,
            bit_depth_chroma_minus8: 0,
        }
    }
}

fn build_hvcc(sps: &HevcSps, vps: &[u8], sps_nal: &[u8], pps: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.push(1);
    payload.push((sps.profile_space << 6) | (sps.tier << 5) | (sps.profile_idc & 0x1f));
    payload.extend_from_slice(&sps.compat.to_be_bytes());
    payload.extend_from_slice(&sps.constraint);
    payload.push(sps.level_idc);
    payload.extend_from_slice(&0xf000u16.to_be_bytes());
    payload.push(0xfc);
    payload.push(0xfc | (sps.chroma_format_idc & 0x03));
    payload.push(0xf8 | (sps.bit_depth_luma_minus8 & 0x07));
    payload.push(0xf8 | (sps.bit_depth_chroma_minus8 & 0x07));
    payload.extend_from_slice(&0u16.to_be_bytes());
    payload.push(0x0f); // 1 temporal layer, temporalIdNested=1, 4-byte NAL length
    let arrays: [(u8, &[u8]); 3] = [(32, vps), (33, sps_nal), (34, pps)];
    payload.push(arrays.len() as u8);
    for (ty, data) in arrays {
        payload.push(0x80 | (ty & 0x3f));
        payload.extend_from_slice(&1u16.to_be_bytes());
        payload.extend_from_slice(&(data.len() as u16).to_be_bytes());
        payload.extend_from_slice(data);
    }
    let mut out = Vec::new();
    box_(&mut out, b"hvcC", &payload);
    out
}

fn parse_hevc_sps(nal: &[u8]) -> Result<HevcSps, String> {
    if nal.len() < 4 {
        return Err("HEVC SPS too short".into());
    }
    let rbsp = unescape_rbsp(&nal[2..]);
    let mut br = BitReader::new(&rbsp);
    let _sps_video_parameter_set_id = br.bits(4)?;
    let max_sub_layers_minus1 = br.bits(3)?;
    let _temporal_id_nesting = br.bits(1)?;
    let profile_space = br.bits(2)? as u8;
    let tier = br.bits(1)? as u8;
    let profile_idc = br.bits(5)? as u8;
    let compat = br.bits(32)?;
    let mut constraint = [0u8; 6];
    for b in &mut constraint {
        *b = br.bits(8)? as u8;
    }
    let level_idc = br.bits(8)? as u8;
    let mut sub_profile = [false; 8];
    let mut sub_level = [false; 8];
    if max_sub_layers_minus1 > 0 {
        for i in 0..max_sub_layers_minus1 as usize {
            sub_profile[i] = br.bits(1)? != 0;
            sub_level[i] = br.bits(1)? != 0;
        }
        for _ in (max_sub_layers_minus1 as usize)..8 {
            let _ = br.bits(2)?;
        }
        for i in 0..max_sub_layers_minus1 as usize {
            if sub_profile[i] {
                let _ = br.bits(88)?; // skip sub-layer profile_tier_level bits
            }
            if sub_level[i] {
                let _ = br.bits(8)?;
            }
        }
    }
    let _sps_seq_parameter_set_id = br.ue()?;
    let chroma_format_idc = br.ue()? as u8;
    if chroma_format_idc == 3 {
        let _ = br.bits(1)?;
    }
    let _pic_width = br.ue()?;
    let _pic_height = br.ue()?;
    let conformance = br.bits(1)? != 0;
    if conformance {
        for _ in 0..4 {
            let _ = br.ue()?;
        }
    }
    let bit_depth_luma_minus8 = br.ue()? as u8;
    let bit_depth_chroma_minus8 = br.ue()? as u8;
    Ok(HevcSps {
        profile_space,
        tier,
        profile_idc,
        compat,
        constraint,
        level_idc,
        chroma_format_idc,
        bit_depth_luma_minus8,
        bit_depth_chroma_minus8,
    })
}

fn unescape_rbsp(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut zeros = 0usize;
    for &b in data {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        out.push(b);
        if b == 0 {
            zeros += 1;
        } else {
            zeros = 0;
        }
    }
    out
}

struct BitReader<'a> {
    data: &'a [u8],
    bit: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, bit: 0 }
    }

    fn bits(&mut self, count: u32) -> Result<u32, String> {
        if count > 32 {
            return Err("bit read too wide".into());
        }
        let mut value = 0u32;
        for _ in 0..count {
            let byte = self
                .data
                .get(self.bit / 8)
                .ok_or_else(|| "truncated RBSP".to_string())?;
            let b = (byte >> (7 - (self.bit % 8))) & 1;
            value = (value << 1) | b as u32;
            self.bit += 1;
        }
        Ok(value)
    }

    fn ue(&mut self) -> Result<u32, String> {
        let mut zeros = 0u32;
        while self.bits(1)? == 0 {
            zeros += 1;
            if zeros > 31 {
                return Err("invalid Exp-Golomb code".into());
            }
        }
        let suffix = if zeros == 0 {
            0
        } else {
            self.bits(zeros)?
        };
        Ok(((1u32 << zeros) - 1) + suffix)
    }
}

/// Split an Annex B byte stream into NAL units (start codes removed).
pub fn split_annex_b(data: &[u8]) -> Vec<&[u8]> {
    let mut starts: Vec<(usize, usize)> = Vec::new(); // (start code pos, nal start)
    let mut i = 0usize;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 {
            if data[i + 2] == 1 {
                starts.push((i, i + 3));
                i += 3;
                continue;
            }
            if i + 4 <= data.len() && data[i + 2] == 0 && data[i + 3] == 1 {
                starts.push((i, i + 4));
                i += 4;
                continue;
            }
        }
        i += 1;
    }
    if starts.is_empty() {
        let trimmed = trim_zeros(data);
        return if trimmed.is_empty() {
            Vec::new()
        } else {
            vec![trimmed]
        };
    }
    let mut nals = Vec::with_capacity(starts.len());
    for index in 0..starts.len() {
        let nal_start = starts[index].1;
        let nal_end = if index + 1 < starts.len() {
            starts[index + 1].0
        } else {
            data.len()
        };
        if nal_start <= nal_end && nal_end <= data.len() {
            let nal = trim_trailing_zeros(&data[nal_start..nal_end]);
            if !nal.is_empty() {
                nals.push(nal);
            }
        }
    }
    nals
}

fn trim_zeros(data: &[u8]) -> &[u8] {
    let mut start = 0;
    while start < data.len() && data[start] == 0 {
        start += 1;
    }
    trim_trailing_zeros(&data[start..])
}

fn trim_trailing_zeros(data: &[u8]) -> &[u8] {
    let mut end = data.len();
    while end > 0 && data[end - 1] == 0 {
        end -= 1;
    }
    &data[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annex_b_splits_3_and_4_byte_start_codes() {
        let data = [
            0, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 1, 0x68, 4, 5, 0, 0, 0, 1, 0x65, 6,
        ];
        let nals = split_annex_b(&data);
        assert_eq!(nals.len(), 3);
        assert_eq!(nals[0], [0x67, 1, 2, 3]);
        assert_eq!(nals[1], [0x68, 4, 5]);
        assert_eq!(nals[2], [0x65, 6]);
    }

    #[test]
    fn bit_reader_exp_golomb() {
        let mut r = BitReader::new(&[0b0010_0100]);
        assert_eq!(r.ue().unwrap(), 3); // '00100' -> 3
        assert_eq!(r.ue().unwrap(), 0); // '1' -> 0
    }
}
