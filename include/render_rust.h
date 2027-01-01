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

// Returns 1 if compiled for Android 13+ AMediaCodec hardware support, else 0.
int32_t render_rust_has_android_mediacodec(void);

// Returns static null-terminated semantic version string (e.g. "0.1.0").
const char* render_rust_version(void);

#ifdef __cplusplus
}
#endif

#endif // RENDER_RUST_H
