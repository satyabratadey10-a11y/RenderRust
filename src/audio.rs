//! Pure-Rust multi-track audio mixing, resampling, WAV I/O, and real-time PCM rendering.
//! Zero external dependencies — supports FFmpeg-style adelay, atrim, volume, afade, pan, loop,
//! mute/solo, sample-rate conversion, channel mapping, and soft-knee master limiting.

use std::f32::consts::PI;

/// Interleaved floating-point PCM audio buffer (`samples` in roughly `-1.0..=1.0`).
#[derive(Clone, Debug)]
pub struct AudioBuffer {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

impl AudioBuffer {
    pub fn new(sample_rate: u32, channels: u16, frames: usize) -> Self {
        Self {
            sample_rate,
            channels: channels.max(1),
            samples: vec![0.0f32; frames * channels.max(1) as usize],
        }
    }

    pub fn silence(sample_rate: u32, channels: u16, duration_ms: u64) -> Self {
        let frames = (sample_rate as u64 * duration_ms / 1000) as usize;
        Self::new(sample_rate, channels, frames)
    }

    #[inline]
    pub fn frame_count(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / self.channels as usize
        }
    }

    pub fn duration_ms(&self) -> u64 {
        if self.sample_rate == 0 {
            0
        } else {
            (self.frame_count() as u64 * 1000) / self.sample_rate as u64
        }
    }

    /// Construct from interleaved little-endian 16-bit signed PCM bytes.
    pub fn from_pcm16_le(bytes: &[u8], sample_rate: u32, channels: u16) -> Result<Self, String> {
        let ch = channels.max(1) as usize;
        if bytes.len() % (2 * ch) != 0 {
            return Err(format!(
                "PCM16 byte length {} not aligned to {} channels",
                bytes.len(),
                ch
            ));
        }
        let mut samples = Vec::with_capacity(bytes.len() / 2);
        for chunk in bytes.chunks_exact(2) {
            let v = i16::from_le_bytes([chunk[0], chunk[1]]);
            samples.push(v as f32 / 32768.0);
        }
        Ok(Self {
            sample_rate,
            channels: ch as u16,
            samples,
        })
    }

    /// Export to interleaved little-endian 16-bit signed PCM bytes (with clamp).
    pub fn to_pcm16_le(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.samples.len() * 2);
        for &s in &self.samples {
            let q = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            out.extend_from_slice(&q.to_le_bytes());
        }
        out
    }

    /// Convert to stereo (`channels == 2`) without changing sample rate.
    pub fn to_stereo(&self) -> Self {
        if self.channels == 2 {
            return self.clone();
        }
        let nf = self.frame_count();
        let ch = self.channels as usize;
        let mut out = Vec::with_capacity(nf * 2);
        if ch == 1 {
            for &s in &self.samples {
                out.push(s);
                out.push(s);
            }
        } else {
            // Downmix multi-channel (e.g. 5.1) evenly into L/R
            for f in 0..nf {
                let base = f * ch;
                let mut l = 0.0f32;
                let mut r = 0.0f32;
                for c in 0..ch {
                    let s = self.samples[base + c];
                    if c == 0 {
                        l += s;
                    } else if c == 1 {
                        r += s;
                    } else if c % 2 == 0 {
                        l += s * 0.5;
                    } else {
                        r += s * 0.5;
                    }
                }
                let norm = (ch as f32 / 2.0).max(1.0).sqrt();
                out.push(l / norm);
                out.push(r / norm);
            }
        }
        Self {
            sample_rate: self.sample_rate,
            channels: 2,
            samples: out,
        }
    }

    /// Convert to mono (`channels == 1`).
    pub fn to_mono(&self) -> Self {
        if self.channels == 1 {
            return self.clone();
        }
        let nf = self.frame_count();
        let ch = self.channels as usize;
        let inv = 1.0 / ch as f32;
        let mut out = Vec::with_capacity(nf);
        for f in 0..nf {
            let base = f * ch;
            let mut sum = 0.0f32;
            for c in 0..ch {
                sum += self.samples[base + c];
            }
            out.push(sum * inv);
        }
        Self {
            sample_rate: self.sample_rate,
            channels: 1,
            samples: out,
        }
    }

    /// High-quality linear-interpolated sample-rate conversion.
    pub fn resample(&self, target_rate: u32) -> Self {
        if self.sample_rate == target_rate || self.sample_rate == 0 || target_rate == 0 {
            return self.clone();
        }
        let ch = self.channels as usize;
        let src_frames = self.frame_count();
        if src_frames == 0 {
            return Self::new(target_rate, self.channels, 0);
        }
        let dst_frames =
            ((src_frames as u64 * target_rate as u64) + (self.sample_rate as u64 / 2))
                / self.sample_rate as u64;
        let dst_frames = dst_frames.max(1) as usize;
        let ratio = self.sample_rate as f64 / target_rate as f64;
        let mut out = Vec::with_capacity(dst_frames * ch);
        let last = src_frames - 1;

        for i in 0..dst_frames {
            let pos = i as f64 * ratio;
            let idx = (pos as usize).min(last);
            let next = (idx + 1).min(last);
            let frac = (pos - idx as f64) as f32;
            let b0 = idx * ch;
            let b1 = next * ch;
            for c in 0..ch {
                let s0 = self.samples[b0 + c];
                let s1 = self.samples[b1 + c];
                out.push(s0 + (s1 - s0) * frac);
            }
        }

        Self {
            sample_rate: target_rate,
            channels: self.channels,
            samples: out,
        }
    }

    /// Generate a deterministic stereo musical chord (useful for testing & demo A/V exports).
    pub fn generate_chord(sample_rate: u32, channels: u16, duration_ms: u64, freqs: &[f32], amp: f32) -> Self {
        let nf = (sample_rate as u64 * duration_ms / 1000) as usize;
        let ch = channels.max(1) as usize;
        let mut samples = Vec::with_capacity(nf * ch);
        let norm = (freqs.len().max(1) as f32).recip();
        let sr = sample_rate as f32;
        for i in 0..nf {
            let t = i as f32 / sr;
            // Gentle attack/release envelope
            let env = (t * 20.0).min(1.0) * (((duration_ms as f32 / 1000.0 - t) * 20.0).clamp(0.0, 1.0));
            let mut l = 0.0f32;
            let mut r = 0.0f32;
            for (k, &f) in freqs.iter().enumerate() {
                let v = (2.0 * PI * f * t).sin() * norm * amp * env;
                if ch >= 2 {
                    let spread = if k % 2 == 0 { 0.8 } else { 0.2 };
                    l += v * (0.5 + 0.5 * spread);
                    r += v * (1.0 - 0.5 * spread);
                } else {
                    l += v;
                }
            }
            if ch == 1 {
                samples.push(l);
            } else {
                samples.push(l);
                samples.push(r);
                for _ in 2..ch {
                    samples.push((l + r) * 0.5);
                }
            }
        }
        Self {
            sample_rate,
            channels: ch as u16,
            samples,
        }
    }
}

/// Read a WAV file from bytes (PCM 8/16/24/32-bit int and IEEE 32-bit float).
pub fn read_wav_bytes(data: &[u8]) -> Result<AudioBuffer, String> {
    if data.len() < 44 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err("invalid WAV header (missing RIFF/WAVE)".into());
    }
    let mut pos = 12usize;
    let mut audio_format = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits_per_sample = 0u16;
    let mut raw_data: Option<&[u8]> = None;

    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]) as usize;
        pos += 8;
        let end = pos.saturating_add(size).min(data.len());
        if id == b"fmt " && end - pos >= 16 {
            audio_format = u16::from_le_bytes([data[pos], data[pos + 1]]);
            channels = u16::from_le_bytes([data[pos + 2], data[pos + 3]]);
            sample_rate = u32::from_le_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]);
            bits_per_sample = u16::from_le_bytes([data[pos + 14], data[pos + 15]]);
            // WAVE_FORMAT_EXTENSIBLE (0xFFFE): read SubFormat GUID first u16
            if audio_format == 0xFFFE && end - pos >= 26 {
                audio_format = u16::from_le_bytes([data[pos + 24], data[pos + 25]]);
            }
        } else if id == b"data" {
            raw_data = Some(&data[pos..end]);
        }
        // Chunks are 2-byte aligned in RIFF
        pos = end + (size & 1);
    }

    let payload = raw_data.ok_or_else(|| "WAV missing data chunk".to_string())?;
    if channels == 0 || sample_rate == 0 {
        return Err("WAV missing valid fmt chunk".into());
    }

    let mut samples = Vec::new();
    match (audio_format, bits_per_sample) {
        (1, 8) => {
            samples.reserve(payload.len());
            for &b in payload {
                samples.push((b as f32 - 128.0) / 128.0);
            }
        }
        (1, 16) => {
            samples.reserve(payload.len() / 2);
            for c in payload.chunks_exact(2) {
                samples.push(i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0);
            }
        }
        (1, 24) => {
            samples.reserve(payload.len() / 3);
            for c in payload.chunks_exact(3) {
                let raw = ((c[0] as i32) << 8) | ((c[1] as i32) << 16) | ((c[2] as i32) << 24);
                samples.push((raw >> 8) as f32 / 8_388_608.0);
            }
        }
        (1, 32) => {
            samples.reserve(payload.len() / 4);
            for c in payload.chunks_exact(4) {
                samples.push(i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32 / 2_147_483_648.0);
            }
        }
        (3, 32) => {
            samples.reserve(payload.len() / 4);
            for c in payload.chunks_exact(4) {
                samples.push(f32::from_le_bytes([c[0], c[1], c[2], c[3]]));
            }
        }
        _ => {
            return Err(format!(
                "unsupported WAV format={} bits_per_sample={}",
                audio_format, bits_per_sample
            ));
        }
    }

    Ok(AudioBuffer {
        sample_rate,
        channels,
        samples,
    })
}

pub fn read_wav_file(path: &str) -> Result<AudioBuffer, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("failed to read WAV '{}': {}", path, e))?;
    read_wav_bytes(&bytes)
}

/// Encode an `AudioBuffer` as standard 16-bit PCM WAV bytes.
pub fn write_wav_pcm16_bytes(buf: &AudioBuffer) -> Vec<u8> {
    let pcm = buf.to_pcm16_le();
    let ch = buf.channels.max(1);
    let sr = buf.sample_rate.max(1);
    let byte_rate = sr * ch as u32 * 2;
    let block_align = ch * 2;
    let data_len = pcm.len() as u32;
    let riff_len = 36u32.saturating_add(data_len);

    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&ch.to_le_bytes());
    out.extend_from_slice(&sr.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&pcm);
    out
}

pub fn write_wav_pcm16_file(path: &str, buf: &AudioBuffer) -> Result<(), String> {
    let bytes = write_wav_pcm16_bytes(buf);
    std::fs::write(path, bytes).map_err(|e| format!("failed to write WAV '{}': {}", path, e))
}

/// Per-track mixing parameters mirroring FFmpeg `adelay`/`atrim`/`volume`/`afade`/`pan`.
#[derive(Clone, Debug)]
pub struct AudioTrackSpec {
    pub buffer: AudioBuffer,
    /// Timeline start offset in milliseconds (`adelay`).
    pub start_ms: u64,
    /// Trim start within source buffer in milliseconds (`atrim=start=...`).
    pub trim_start_ms: u64,
    /// Optional trim end within source buffer in milliseconds (`atrim=end=...`).
    pub trim_end_ms: Option<u64>,
    /// Linear gain multiplier (`1.0` = unity, `0.5` = -6 dB, `2.0` = +6 dB).
    pub volume: f32,
    /// Stereo pan (`-1.0` = full left, `0.0` = center, `+1.0` = full right).
    pub pan: f32,
    /// Fade-in duration in milliseconds (`afade=t=in`).
    pub fade_in_ms: u64,
    /// Fade-out duration in milliseconds (`afade=t=out`).
    pub fade_out_ms: u64,
    /// Repeat track seamlessly to fill target mix duration.
    pub looping: bool,
    pub muted: bool,
    pub solo: bool,
}

impl AudioTrackSpec {
    pub fn new(buffer: AudioBuffer) -> Self {
        Self {
            buffer,
            start_ms: 0,
            trim_start_ms: 0,
            trim_end_ms: None,
            volume: 1.0,
            pan: 0.0,
            fade_in_ms: 0,
            fade_out_ms: 0,
            looping: false,
            muted: false,
            solo: false,
        }
    }

    pub fn volume_from_db(db: f32) -> f32 {
        10.0f32.powf(db / 20.0)
    }
}

/// Configuration for the master mixing bus.
#[derive(Clone, Copy, Debug)]
pub struct MixConfig {
    pub sample_rate: u32,
    pub channels: u16,
    /// Optional fixed duration in ms. When `None`, auto-computed from the longest active track.
    pub duration_ms: Option<u64>,
    pub master_gain: f32,
    /// Smooth soft-knee tanh limiter preventing clipping when summing hot tracks.
    pub enable_limiter: bool,
}

impl Default for MixConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
            duration_ms: None,
            master_gain: 1.0,
            enable_limiter: true,
        }
    }
}

#[inline]
fn soft_limit(x: f32) -> f32 {
    let a = x.abs();
    if a <= 0.9 {
        x
    } else {
        let sign = x.signum();
        let excess = (a - 0.9) / 0.1;
        sign * (0.9 + 0.1 * excess.tanh())
    }
}

/// Mix multiple audio tracks with delay, trim, volume, fade, equal-power pan, loop, solo/mute,
/// automatic resampling, and optional soft-knee master limiting.
pub fn mix_tracks(tracks: &[AudioTrackSpec], cfg: &MixConfig) -> AudioBuffer {
    let target_sr = cfg.sample_rate.max(8_000);
    let target_ch = if cfg.channels == 1 { 1u16 } else { 2u16 };
    let any_solo = tracks.iter().any(|t| t.solo);

    // Prepare resampled & channel-matched buffers + compute auto duration
    struct Prepared {
        buf: AudioBuffer,
        start_frame: usize,
        trim_start: usize,
        trim_end: usize,
        volume: f32,
        gain_l: f32,
        gain_r: f32,
        fade_in_frames: usize,
        fade_out_frames: usize,
        looping: bool,
    }

    let mut prepared = Vec::with_capacity(tracks.len());
    let mut auto_end_frames = 0usize;

    for t in tracks {
        if t.muted || (any_solo && !t.solo) || t.volume <= 0.0 {
            continue;
        }
        let ch_matched = if target_ch == 2 {
            t.buffer.to_stereo()
        } else {
            t.buffer.to_mono()
        };
        let rs = ch_matched.resample(target_sr);
        let src_len = rs.frame_count();
        if src_len == 0 {
            continue;
        }
        let trim_start = ((t.trim_start_ms as u128 * target_sr as u128) / 1000) as usize;
        let trim_end = t
            .trim_end_ms
            .map(|ms| ((ms as u128 * target_sr as u128) / 1000) as usize)
            .unwrap_or(src_len)
            .min(src_len);
        if trim_start >= trim_end {
            continue;
        }
        let start_frame = ((t.start_ms as u128 * target_sr as u128) / 1000) as usize;
        let clip_len = trim_end - trim_start;
        auto_end_frames = auto_end_frames.max(start_frame + clip_len);

        // Equal-power stereo pan law
        let p = t.pan.clamp(-1.0, 1.0);
        let angle = (p + 1.0) * 0.25 * PI;
        let gain_l = angle.cos() * std::f32::consts::SQRT_2;
        let gain_r = angle.sin() * std::f32::consts::SQRT_2;

        prepared.push(Prepared {
            buf: rs,
            start_frame,
            trim_start,
            trim_end,
            volume: t.volume,
            gain_l,
            gain_r,
            fade_in_frames: ((t.fade_in_ms as u128 * target_sr as u128) / 1000) as usize,
            fade_out_frames: ((t.fade_out_ms as u128 * target_sr as u128) / 1000) as usize,
            looping: t.looping,
        });
    }

    let total_frames = match cfg.duration_ms {
        Some(ms) => ((ms as u128 * target_sr as u128) / 1000) as usize,
        None => auto_end_frames,
    };

    let mut out = AudioBuffer::new(target_sr, target_ch, total_frames);
    if total_frames == 0 || prepared.is_empty() {
        return out;
    }

    let ch = target_ch as usize;
    for p in &prepared {
        if p.start_frame >= total_frames {
            continue;
        }
        let clip_len = p.trim_end - p.trim_start;
        let active_len = if p.looping {
            total_frames - p.start_frame
        } else {
            clip_len.min(total_frames - p.start_frame)
        };

        for rel in 0..active_len {
            let src_f = p.trim_start + (rel % clip_len);
            let mut env = p.volume;
            if p.fade_in_frames > 0 && rel < p.fade_in_frames {
                env *= rel as f32 / p.fade_in_frames as f32;
            }
            if p.fade_out_frames > 0 && rel + p.fade_out_frames > active_len {
                let rem = active_len - rel;
                env *= rem as f32 / p.fade_out_frames as f32;
            }
            let dst_base = (p.start_frame + rel) * ch;
            let src_base = src_f * ch;
            if ch == 2 {
                out.samples[dst_base] += p.buf.samples[src_base] * env * p.gain_l;
                out.samples[dst_base + 1] += p.buf.samples[src_base + 1] * env * p.gain_r;
            } else {
                out.samples[dst_base] += p.buf.samples[src_base] * env;
            }
        }
    }

    let mg = cfg.master_gain;
    if cfg.enable_limiter {
        for s in &mut out.samples {
            *s = soft_limit(*s * mg);
        }
    } else if (mg - 1.0).abs() > 1e-6 {
        for s in &mut out.samples {
            *s = (*s * mg).clamp(-1.0, 1.0);
        }
    }

    out
}

/// Parse an FFmpeg-friendly track specification string:
/// `"path.wav[:vol=1.0:start=0:trim_start=0:trim_end=5000:fadein=200:fadeout=500:pan=-0.2:loop:mute]"`
pub fn parse_track_spec(spec: &str) -> Result<AudioTrackSpec, String> {
    let mut parts = spec.split(':');
    let path = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "track spec missing file path".to_string())?;
    let buf = read_wav_file(path)?;
    let mut track = AudioTrackSpec::new(buf);

    for opt in parts {
        if opt.is_empty() {
            continue;
        }
        if opt == "loop" {
            track.looping = true;
            continue;
        }
        if opt == "mute" {
            track.muted = true;
            continue;
        }
        if opt == "solo" {
            track.solo = true;
            continue;
        }
        let (k, v) = opt
            .split_once('=')
            .ok_or_else(|| format!("invalid track option '{}'", opt))?;
        match k {
            "vol" | "volume" => track.volume = v.parse().map_err(|_| format!("bad volume '{}'", v))?,
            "db" => {
                let db: f32 = v.parse().map_err(|_| format!("bad dB '{}'", v))?;
                track.volume = AudioTrackSpec::volume_from_db(db);
            }
            "start" | "delay" => track.start_ms = v.parse().map_err(|_| format!("bad start '{}'", v))?,
            "trim_start" => track.trim_start_ms = v.parse().map_err(|_| format!("bad trim_start '{}'", v))?,
            "trim_end" => track.trim_end_ms = Some(v.parse().map_err(|_| format!("bad trim_end '{}'", v))?),
            "fadein" => track.fade_in_ms = v.parse().map_err(|_| format!("bad fadein '{}'", v))?,
            "fadeout" => track.fade_out_ms = v.parse().map_err(|_| format!("bad fadeout '{}'", v))?,
            "pan" => track.pan = v.parse().map_err(|_| format!("bad pan '{}'", v))?,
            _ => return Err(format!("unknown track option '{}'", k)),
        }
    }

    Ok(track)
}
