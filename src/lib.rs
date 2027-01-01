//! RenderRust: Pure-Rust GOP-parallel H.264 (AVC Constrained Baseline) to faststart `.mp4` renderer.
//! Designed for Android 13+ (API 33+) with C-ABI exports and optional AMediaCodec hardware bridge.

pub mod android_mediacodec;
pub mod bitstream;
pub mod cavlc;
pub mod h264;
pub mod mp4;
pub mod render;

use h264::{encode_sequence_parallel, EncoderConfig, Preset, Yuv420Frame};
use mp4::mux_avcc_mp4;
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
    Ok(mux_avcc_mp4(cfg.width, cfg.height, cfg.fps_num, cfg.fps_den, &sps, &pps, &samples))
}

/// Encode tightly-packed RGBA8888 frames into a BT.709 faststart `.mp4` byte buffer.
pub fn encode_rgba_to_mp4(raw_rgba: &[u8], cfg: &EncoderConfig) -> Result<Vec<u8>, String> {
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
    Ok(mux_avcc_mp4(cfg.width, cfg.height, cfg.fps_num, cfg.fps_den, &sps, &pps, &samples))
}

/// C-ABI entry point: encode tightly-packed YUV420p frames to a faststart `.mp4` file.
/// Returns 0 on success, negative error code on failure.
///
/// # Safety
/// `yuv_ptr` must be valid for `yuv_len` bytes, and `out_path` must be a valid UTF-8 C string.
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

/// C-ABI entry point: encode tightly-packed RGBA8888 frames (BT.709) to a faststart `.mp4` file.
/// Returns 0 on success, negative error code on failure.
///
/// # Safety
/// `rgba_ptr` must be valid for `rgba_len` bytes, and `out_path` must be a valid UTF-8 C string.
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
        // 3 frames of 32x32 YUV420p raw pixels = 3 * 1536 = 4608 bytes + headers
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
}
