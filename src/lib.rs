//! RenderRust: Pure-Rust GOP-parallel H.264 (AVC Constrained Baseline) + AAC-LC (`mp4a`)
//! to faststart `.mp4` video/audio renderer, multi-track mixer, and zero-reencode remuxer.
//! Designed for Android 13+ (API 33+) with C-ABI exports and optional AMediaCodec hardware bridge.

pub mod aac;
pub mod android_mediacodec;
pub mod audio;
pub mod bitstream;
pub mod cavlc;
pub mod h264;
pub mod mp4;
pub mod render;

use aac::{encode_aac_lc, EncodedAacStream};
use audio::{mix_tracks, parse_track_spec, write_wav_pcm16_file, AudioTrackSpec, MixConfig};
use h264::{encode_sequence_parallel, EncoderConfig, Preset, Yuv420Frame};
use mp4::{extract_avc_video_track, mux_av_mp4, mux_av_slices};
use render::rgba_to_yuv420p_bt709;
use std::ffi::CStr;
use std::os::raw::{c_char, c_int};

fn preset_from_id(id: u32) -> Preset {
    match id {
        0 => Preset::Ultrafast,
        1 => Preset::Fast,
        2 => Preset::Quality,
        3 => Preset::Lossless,
        _ => Preset::Fast,
    }
}

/// Encode raw tightly-packed YUV420p frames into a complete faststart `.mp4` byte buffer.
pub fn encode_yuv420p_to_mp4(raw: &[u8], cfg: &EncoderConfig) -> Result<Vec<u8>, String> {
    encode_yuv420p_with_audio_to_mp4(raw, cfg, None)
}

/// Encode raw YUV420p frames + optional AAC-LC audio stream into an interleaved faststart `.mp4`.
pub fn encode_yuv420p_with_audio_to_mp4(
    raw: &[u8],
    cfg: &EncoderConfig,
    audio: Option<&EncodedAacStream>,
) -> Result<Vec<u8>, String> {
    let w = cfg.width as usize;
    let h = cfg.height as usize;
    if w < 16 || h < 16 || (w & 1) != 0 || (h & 1) != 0 {
        return Err(format!("dimensions must be even and >= 16x16, got {}x{}", w, h));
    }
    let y_sz = w * h;
    let uv_sz = (w / 2) * (h / 2);
    let frame_sz = y_sz + 2 * uv_sz;
    if raw.len() < frame_sz || raw.len() % frame_sz != 0 {
        return Err(format!(
            "raw buffer size {} is not a multiple of frame size {}",
            raw.len(),
            frame_sz
        ));
    }
    let nframes = raw.len() / frame_sz;
    let pw = (w + 15) / 16 * 16;
    let ph = (h + 15) / 16 * 16;

    let mut frames = Vec::with_capacity(nframes);
    for i in 0..nframes {
        let base = i * frame_sz;
        let y = &raw[base..base + y_sz];
        let u = &raw[base + y_sz..base + y_sz + uv_sz];
        let v = &raw[base + y_sz + uv_sz..base + frame_sz];
        frames.push(Yuv420Frame::from_packed(y, u, v, w, h, pw, ph));
    }

    let (sps, pps, samples) = encode_sequence_parallel(cfg, &frames);
    Ok(mux_av_mp4(
        cfg.width,
        cfg.height,
        cfg.fps_num,
        cfg.fps_den,
        &sps,
        &pps,
        &samples,
        audio,
    ))
}

/// Encode tightly-packed RGBA8888 frames into a BT.709 faststart `.mp4` byte buffer.
pub fn encode_rgba_to_mp4(raw_rgba: &[u8], cfg: &EncoderConfig) -> Result<Vec<u8>, String> {
    encode_rgba_with_audio_to_mp4(raw_rgba, cfg, None)
}

/// Encode tightly-packed RGBA8888 frames + optional AAC-LC audio stream into an interleaved faststart `.mp4`.
pub fn encode_rgba_with_audio_to_mp4(
    raw_rgba: &[u8],
    cfg: &EncoderConfig,
    audio: Option<&EncodedAacStream>,
) -> Result<Vec<u8>, String> {
    let w = cfg.width as usize;
    let h = cfg.height as usize;
    if w < 16 || h < 16 || (w & 1) != 0 || (h & 1) != 0 {
        return Err(format!("dimensions must be even and >= 16x16, got {}x{}", w, h));
    }
    let frame_sz = w * h * 4;
    if raw_rgba.len() < frame_sz || raw_rgba.len() % frame_sz != 0 {
        return Err(format!(
            "RGBA buffer size {} is not a multiple of frame size {}",
            raw_rgba.len(),
            frame_sz
        ));
    }
    let nframes = raw_rgba.len() / frame_sz;
    let pw = (w + 15) / 16 * 16;
    let ph = (h + 15) / 16 * 16;

    let mut frames = Vec::with_capacity(nframes);
    for i in 0..nframes {
        let start = i * frame_sz;
        frames.push(rgba_to_yuv420p_bt709(&raw_rgba[start..start + frame_sz], w, h, pw, ph));
    }

    let (sps, pps, samples) = encode_sequence_parallel(cfg, &frames);
    Ok(mux_av_mp4(
        cfg.width,
        cfg.height,
        cfg.fps_num,
        cfg.fps_den,
        &sps,
        &pps,
        &samples,
        audio,
    ))
}

/// Zero-reencode remux: copy H.264 video from an existing `.mp4` and add/replace audio
/// by mixing the given tracks and encoding to AAC-LC (`mp4a`).
pub fn remux_mp4_with_audio_tracks(
    input_mp4: &[u8],
    tracks: &[AudioTrackSpec],
    mix_cfg: &MixConfig,
    audio_bitrate_bps: u32,
    shortest: bool,
) -> Result<Vec<u8>, String> {
    let v = extract_avc_video_track(input_mp4)?;
    let mut cfg = *mix_cfg;
    if shortest && v.timescale > 0 {
        let v_dur_ms = (v.samples.len() as u64 * v.sample_delta as u64 * 1000) / v.timescale as u64;
        cfg.duration_ms = Some(v_dur_ms);
    }
    let mixed = mix_tracks(tracks, &cfg);
    let aac = encode_aac_lc(&mixed, audio_bitrate_bps);
    let refs: Vec<&[u8]> = v.samples.iter().map(|s| s.as_slice()).collect();
    Ok(mux_av_slices(
        v.width,
        v.height,
        v.timescale,
        v.sample_delta,
        &v.sps_nal,
        &v.pps_nal,
        &refs,
        &v.sync_indices,
        Some(&aac),
    ))
}

unsafe fn parse_c_track_specs(track_specs: *const c_char) -> Result<Vec<AudioTrackSpec>, c_int> {
    if track_specs.is_null() {
        return Err(-1);
    }
    let s = CStr::from_ptr(track_specs).to_str().map_err(|_| -2)?;
    let mut out = Vec::new();
    for line in s.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        out.push(parse_track_spec(trimmed).map_err(|_| -5)?);
    }
    if out.is_empty() {
        return Err(-5);
    }
    Ok(out)
}

/// C-ABI: encode tightly-packed YUV420p frames to a faststart `.mp4` file.
#[no_mangle]
pub unsafe extern "C" fn render_rust_encode_yuv420p_file(
    yuv_ptr: *const u8,
    yuv_len: usize,
    width: u32,
    height: u32,
    fps: u32,
    qp: u8,
    gop_size: u32,
    preset_id: u32,
    threads: u32,
    out_path: *const c_char,
) -> c_int {
    if yuv_ptr.is_null() || out_path.is_null() {
        return -1;
    }
    let path_str = match CStr::from_ptr(out_path).to_str() {
        Ok(s) => s,
        Err(_) => return -2,
    };
    let mut cfg = EncoderConfig::new(width, height, fps.max(1), 1);
    cfg.qp = qp.min(51);
    cfg.gop_size = gop_size.max(1) as usize;
    cfg.preset = preset_from_id(preset_id);
    if threads > 0 {
        cfg.threads = threads as usize;
    }
    let raw = std::slice::from_raw_parts(yuv_ptr, yuv_len);
    match encode_yuv420p_to_mp4(raw, &cfg) {
        Ok(mp4_bytes) => match std::fs::write(path_str, mp4_bytes) {
            Ok(_) => 0,
            Err(_) => -4,
        },
        Err(_) => -3,
    }
}

/// C-ABI: encode tightly-packed RGBA8888 frames (BT.709) to a faststart `.mp4` file.
#[no_mangle]
pub unsafe extern "C" fn render_rust_encode_rgba_file(
    rgba_ptr: *const u8,
    rgba_len: usize,
    width: u32,
    height: u32,
    fps: u32,
    qp: u8,
    gop_size: u32,
    preset_id: u32,
    threads: u32,
    out_path: *const c_char,
) -> c_int {
    if rgba_ptr.is_null() || out_path.is_null() {
        return -1;
    }
    let path_str = match CStr::from_ptr(out_path).to_str() {
        Ok(s) => s,
        Err(_) => return -2,
    };
    let mut cfg = EncoderConfig::new(width, height, fps.max(1), 1);
    cfg.qp = qp.min(51);
    cfg.gop_size = gop_size.max(1) as usize;
    cfg.preset = preset_from_id(preset_id);
    if threads > 0 {
        cfg.threads = threads as usize;
    }
    let raw = std::slice::from_raw_parts(rgba_ptr, rgba_len);
    match encode_rgba_to_mp4(raw, &cfg) {
        Ok(mp4_bytes) => match std::fs::write(path_str, mp4_bytes) {
            Ok(_) => 0,
            Err(_) => -4,
        },
        Err(_) => -3,
    }
}

/// C-ABI: mix one or more newline-separated WAV track specs into a single 16-bit PCM WAV file.
/// Spec format per line: `path.wav[:vol=1.0:db=0:start=0:trim_start=0:trim_end=5000:fadein=200:fadeout=500:pan=0:loop:mute:solo]`
#[no_mangle]
pub unsafe extern "C" fn render_rust_mix_audio_to_wav(
    track_specs_newline: *const c_char,
    sample_rate: u32,
    channels: u16,
    duration_ms: u64,
    master_gain: f32,
    enable_limiter: u8,
    out_wav_path: *const c_char,
) -> c_int {
    if out_wav_path.is_null() {
        return -1;
    }
    let out_path = match CStr::from_ptr(out_wav_path).to_str() {
        Ok(s) => s,
        Err(_) => return -2,
    };
    let tracks = match parse_c_track_specs(track_specs_newline) {
        Ok(t) => t,
        Err(code) => return code,
    };
    let cfg = MixConfig {
        sample_rate: if sample_rate == 0 { 48_000 } else { sample_rate },
        channels: if channels == 1 { 1 } else { 2 },
        duration_ms: if duration_ms == 0 { None } else { Some(duration_ms) },
        master_gain: if master_gain <= 0.0 { 1.0 } else { master_gain },
        enable_limiter: enable_limiter != 0,
    };
    let mixed = mix_tracks(&tracks, &cfg);
    match write_wav_pcm16_file(out_path, &mixed) {
        Ok(_) => 0,
        Err(_) => -4,
    }
}

/// C-ABI: zero-reencode MP4 remux — copy H.264 video track from `in_mp4_path` and mux mixed AAC-LC audio.
#[no_mangle]
pub unsafe extern "C" fn render_rust_remux_mp4_with_wav(
    in_mp4_path: *const c_char,
    track_specs_newline: *const c_char,
    sample_rate: u32,
    channels: u16,
    audio_bitrate_bps: u32,
    shortest: u8,
    out_mp4_path: *const c_char,
) -> c_int {
    if in_mp4_path.is_null() || out_mp4_path.is_null() {
        return -1;
    }
    let in_path = match CStr::from_ptr(in_mp4_path).to_str() {
        Ok(s) => s,
        Err(_) => return -2,
    };
    let out_path = match CStr::from_ptr(out_mp4_path).to_str() {
        Ok(s) => s,
        Err(_) => return -2,
    };
    let tracks = match parse_c_track_specs(track_specs_newline) {
        Ok(t) => t,
        Err(code) => return code,
    };
    let mp4_in = match std::fs::read(in_path) {
        Ok(b) => b,
        Err(_) => return -4,
    };
    let mix_cfg = MixConfig {
        sample_rate: if sample_rate == 0 { 48_000 } else { sample_rate },
        channels: if channels == 1 { 1 } else { 2 },
        duration_ms: None,
        master_gain: 1.0,
        enable_limiter: true,
    };
    match remux_mp4_with_audio_tracks(
        &mp4_in,
        &tracks,
        &mix_cfg,
        if audio_bitrate_bps == 0 { 192_000 } else { audio_bitrate_bps },
        shortest != 0,
    ) {
        Ok(bytes) => match std::fs::write(out_path, bytes) {
            Ok(_) => 0,
            Err(_) => -4,
        },
        Err(_) => -6,
    }
}

/// C-ABI: encode YUV420p video + mix/encode AAC-LC audio track specs in one pass into faststart `.mp4`.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn render_rust_encode_yuv420p_with_wav(
    yuv_ptr: *const u8,
    yuv_len: usize,
    width: u32,
    height: u32,
    fps: u32,
    qp: u8,
    gop_size: u32,
    preset_id: u32,
    threads: u32,
    track_specs_newline: *const c_char,
    sample_rate: u32,
    channels: u16,
    audio_bitrate_bps: u32,
    shortest: u8,
    out_path: *const c_char,
) -> c_int {
    if yuv_ptr.is_null() || out_path.is_null() {
        return -1;
    }
    let path_str = match CStr::from_ptr(out_path).to_str() {
        Ok(s) => s,
        Err(_) => return -2,
    };
    let tracks = match parse_c_track_specs(track_specs_newline) {
        Ok(t) => t,
        Err(code) => return code,
    };
    let mut cfg = EncoderConfig::new(width, height, fps.max(1), 1);
    cfg.qp = qp.min(51);
    cfg.gop_size = gop_size.max(1) as usize;
    cfg.preset = preset_from_id(preset_id);
    if threads > 0 {
        cfg.threads = threads as usize;
    }
    let frame_sz = width as usize * height as usize * 3 / 2;
    let nframes = if frame_sz > 0 { yuv_len / frame_sz } else { 0 };
    let v_dur_ms = (nframes as u64 * 1000) / fps.max(1) as u64;
    let mix_cfg = MixConfig {
        sample_rate: if sample_rate == 0 { 48_000 } else { sample_rate },
        channels: if channels == 1 { 1 } else { 2 },
        duration_ms: if shortest != 0 { Some(v_dur_ms) } else { None },
        master_gain: 1.0,
        enable_limiter: true,
    };
    let mixed = mix_tracks(&tracks, &mix_cfg);
    let aac = encode_aac_lc(&mixed, if audio_bitrate_bps == 0 { 192_000 } else { audio_bitrate_bps });
    let raw = std::slice::from_raw_parts(yuv_ptr, yuv_len);
    match encode_yuv420p_with_audio_to_mp4(raw, &cfg, Some(&aac)) {
        Ok(mp4_bytes) => match std::fs::write(path_str, mp4_bytes) {
            Ok(_) => 0,
            Err(_) => -4,
        },
        Err(_) => -3,
    }
}

/// C-ABI entry point returning whether the Android 13+ AMediaCodec backend is compiled in.
#[no_mangle]
pub extern "C" fn render_rust_has_android_mediacodec() -> c_int {
    if android_mediacodec::hardware_encoder_supported() {
        1
    } else {
        0
    }
}

/// C-ABI entry point returning a null-terminated static version string.
#[no_mangle]
pub extern "C" fn render_rust_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr() as *const c_char
}

#[cfg(test)]
mod tests {
    use super::*;
    use audio::{read_wav_bytes, write_wav_pcm16_bytes, AudioBuffer};
    use render::{render_scene_rgba, render_scene_yuv420p, write_packed_yuv420p};

    #[test]
    fn test_mp4_header_and_faststart_layout() {
        let w = 64u32;
        let h = 64u32;
        let mut raw = Vec::new();
        for f in 0..4 {
            let yuv = render_scene_yuv420p(f, w as usize, h as usize, w as usize, h as usize);
            write_packed_yuv420p(&yuv, w as usize, h as usize, w as usize, &mut raw);
        }
        let cfg = EncoderConfig {
            width: w,
            height: h,
            fps_num: 30,
            fps_den: 1,
            qp: 20,
            gop_size: 2,
            threads: 2,
            preset: Preset::Fast,
        };
        let mp4 = encode_yuv420p_to_mp4(&raw, &cfg).expect("encode mp4");
        assert!(mp4.len() > 256);
        assert_eq!(&mp4[4..8], b"ftyp");
        let moov_pos = mp4.windows(4).position(|x| x == b"moov").expect("moov box");
        let mdat_pos = mp4.windows(4).position(|x| x == b"mdat").expect("mdat box");
        assert!(moov_pos < mdat_pos, "expected faststart moov before mdat");
        assert!(mp4.windows(4).any(|x| x == b"avcC"), "expected avcC box");
        assert!(mp4.windows(4).any(|x| x == b"colr"), "expected BT.709 colr box");
    }

    #[test]
    fn test_lossless_ipcm_encodes_all_frames() {
        let w = 32u32;
        let h = 32u32;
        let mut raw = Vec::new();
        for f in 0..3 {
            let yuv = render_scene_yuv420p(f, w as usize, h as usize, w as usize, h as usize);
            write_packed_yuv420p(&yuv, w as usize, h as usize, w as usize, &mut raw);
        }
        let cfg = EncoderConfig {
            width: w,
            height: h,
            fps_num: 30,
            fps_den: 1,
            qp: 20,
            gop_size: 3,
            threads: 1,
            preset: Preset::Lossless,
        };
        let mp4 = encode_yuv420p_to_mp4(&raw, &cfg).expect("encode lossless");
        assert!(mp4.len() > 4608);
    }

    #[test]
    fn test_rgba_bt709_pipeline() {
        let w = 64u32;
        let h = 64u32;
        let frame_sz = (w * h * 4) as usize;
        let mut rgba = vec![0u8; frame_sz * 2];
        render_scene_rgba(0, w as usize, h as usize, &mut rgba[..frame_sz]);
        render_scene_rgba(1, w as usize, h as usize, &mut rgba[frame_sz..]);
        let cfg = EncoderConfig::new(w, h, 30, 1);
        let mp4 = encode_rgba_to_mp4(&rgba, &cfg).expect("encode rgba");
        assert_eq!(&mp4[4..8], b"ftyp");
    }

    #[test]
    fn test_rejects_invalid_dimensions() {
        let cfg = EncoderConfig::new(15, 16, 30, 1);
        assert!(encode_yuv420p_to_mp4(&vec![0u8; 4096], &cfg).is_err());
    }

    #[test]
    fn test_wav_roundtrip_and_multitrack_mix() {
        let t1 = AudioBuffer::generate_chord(44100, 1, 500, &[440.0], 0.8);
        let wav_bytes = write_wav_pcm16_bytes(&t1);
        let parsed = read_wav_bytes(&wav_bytes).expect("read wav");
        assert_eq!(parsed.sample_rate, 44100);
        assert_eq!(parsed.channels, 1);
        assert_eq!(parsed.frame_count(), t1.frame_count());

        let t2 = AudioBuffer::generate_chord(48000, 2, 1000, &[523.25, 659.25], 0.6);
        let mut s1 = AudioTrackSpec::new(parsed);
        s1.start_ms = 250;
        s1.fade_in_ms = 50;
        s1.pan = -0.3;
        let mut s2 = AudioTrackSpec::new(t2);
        s2.volume = 0.7;
        s2.fade_out_ms = 100;

        let mixed = mix_tracks(
            &[s1, s2],
            &MixConfig {
                sample_rate: 48000,
                channels: 2,
                duration_ms: Some(1000),
                master_gain: 1.0,
                enable_limiter: true,
            },
        );
        assert_eq!(mixed.sample_rate, 48000);
        assert_eq!(mixed.channels, 2);
        assert_eq!(mixed.frame_count(), 48000);
        let peak = mixed.samples.iter().map(|x| x.abs()).fold(0.0f32, f32::max);
        assert!(peak > 0.1 && peak <= 1.0, "unexpected mixed peak {}", peak);
    }

    #[test]
    fn test_av_mp4_mux_and_zero_reencode_remux() {
        let w = 64u32;
        let h = 64u32;
        let mut raw = Vec::new();
        for f in 0..15 {
            let yuv = render_scene_yuv420p(f, w as usize, h as usize, w as usize, h as usize);
            write_packed_yuv420p(&yuv, w as usize, h as usize, w as usize, &mut raw);
        }
        let cfg = EncoderConfig {
            width: w,
            height: h,
            fps_num: 30,
            fps_den: 1,
            qp: 20,
            gop_size: 15,
            threads: 2,
            preset: Preset::Fast,
        };
        let video_only = encode_yuv420p_to_mp4(&raw, &cfg).expect("video only");
        let audio_buf = AudioBuffer::generate_chord(48000, 2, 500, &[440.0, 660.0], 0.5);
        let remuxed = remux_mp4_with_audio_tracks(
            &video_only,
            &[AudioTrackSpec::new(audio_buf)],
            &MixConfig::default(),
            192_000,
            true,
        )
        .expect("remux");
        assert!(remuxed.windows(4).any(|x| x == b"mp4a"), "expected mp4a box");
        assert!(remuxed.windows(4).any(|x| x == b"esds"), "expected esds box");
        assert!(remuxed.windows(4).any(|x| x == b"soun"), "expected soun handler");
        let moov = remuxed.windows(4).position(|x| x == b"moov").unwrap();
        let mdat = remuxed.windows(4).position(|x| x == b"mdat").unwrap();
        assert!(moov < mdat, "faststart moov must precede mdat");
    }
}
