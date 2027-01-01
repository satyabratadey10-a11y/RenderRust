#ifndef RENDER_RUST_H
#define RENDER_RUST_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// preset_id: 0 = Ultrafast, 1 = Fast, 2 = Quality, 3 = Lossless (I_PCM)
// Returns 0 on success, negative error code on failure.
int32_t render_rust_encode_yuv420p_file(
    const uint8_t* yuv_ptr,
    size_t yuv_len,
    uint32_t width,
    uint32_t height,
    uint32_t fps,
    uint8_t qp,
    uint32_t gop_size,
    uint32_t preset_id,
    uint32_t threads,
    const char* out_path
);

// Encode tightly-packed RGBA8888 frames (BT.709 conversion + H.264) to MP4 file.
int32_t render_rust_encode_rgba_file(
    const uint8_t* rgba_ptr,
    size_t rgba_len,
    uint32_t width,
    uint32_t height,
    uint32_t fps,
    uint8_t qp,
    uint32_t gop_size,
    uint32_t preset_id,
    uint32_t threads,
    const char* out_path
);

// Mix newline-separated WAV track specs into a 16-bit PCM WAV file.
// Track spec format:
//   path.wav[:vol=1.0:db=0:start=0:trim_start=0:trim_end=5000:fadein=200:fadeout=500:pan=0:loop:mute:solo]
int32_t render_rust_mix_audio_to_wav(
    const char* track_specs_newline,
    uint32_t sample_rate,
    uint16_t channels,
    uint64_t duration_ms,
    float master_gain,
    uint8_t enable_limiter,
    const char* out_wav_path
);

// Zero-reencode MP4 remux: copy H.264 video track from in_mp4_path and add/replace
// mixed AAC-LC audio track into a faststart output MP4.
int32_t render_rust_remux_mp4_with_wav(
    const char* in_mp4_path,
    const char* track_specs_newline,
    uint32_t sample_rate,
    uint16_t channels,
    uint32_t audio_bitrate_bps,
    uint8_t shortest,
    const char* out_mp4_path
);

// Encode YUV420p video + mix & encode AAC-LC audio in a single pass into faststart MP4.
int32_t render_rust_encode_yuv420p_with_wav(
    const uint8_t* yuv_ptr,
    size_t yuv_len,
    uint32_t width,
    uint32_t height,
    uint32_t fps,
    uint8_t qp,
    uint32_t gop_size,
    uint32_t preset_id,
    uint32_t threads,
    const char* track_specs_newline,
    uint32_t sample_rate,
    uint16_t channels,
    uint32_t audio_bitrate_bps,
    uint8_t shortest,
    const char* out_path
);

// Returns 1 if compiled for Android 13+ AMediaCodec hardware support, else 0.
int32_t render_rust_has_android_mediacodec(void);

// Returns static null-terminated semantic version string (e.g. "0.2.0").
const char* render_rust_version(void);

#ifdef __cplusplus
}
#endif

#endif // RENDER_RUST_H
