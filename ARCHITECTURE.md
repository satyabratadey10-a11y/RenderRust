# RenderRust Architecture

## Pipeline Overview

```text
RGBA8888 (optional) ─► Fixed-point BT.709 YUV420p ─► GOP Splitter (std::thread::scope)
                                                           │
                                    ┌──────────────────────┼──────────────────────┐
                                    ▼                      ▼                      ▼
                              GOP Worker 0           GOP Worker 1           GOP Worker N
                           (I_16x16 / P_Skip /     (reusable buffers,     (zero shared locks,
                            P_L0_16x16 / I_PCM)     exact recon loop)      bit-exact EPB NAL)
                                    └──────────────────────┼──────────────────────┘
                                                           ▼
WAV Tracks ─► Multi-track Mixer (src/audio.rs) ─► AAC-LC Encoder (src/aac.rs)
   │          (resample, pan, fade, limiter)      (512-pt FFT MDCT, HCB_ESC)
   ▼                                                       │
AudioTrack Preview                                         ▼
(Android 13+)                         Interleaved Faststart ISO BMFF MP4 Muxer
                                      (ftyp → moov [avcC + colr + mp4a/esds/edts] → mdat)
                                      (also supports zero-reencode H.264 remux from MP4)
```

## Key Design Decisions

1. **Constrained Baseline Profile (`profile_idc = 66`, `constraint_set1_flag = 1`)**
   - Universal hardware and software decode compatibility across Android 13+ `MediaPlayer`/`ExoPlayer`, iOS, Chrome, Safari, VLC, and FFmpeg.
   - `pic_order_cnt_type = 2`, `frame_mbs_only_flag = 1`, `max_num_ref_frames = 1`, `deblocking_filter_control_present_flag = 1` with `disable_deblocking_filter_idc = 1` so encoder reconstruction matches decoder output bit-for-bit.

2. **Exact Spec-Compliant Prediction & Transform**
   - **`I_16x16` Luma**: DC, Vertical, Horizontal, and Plane prediction modes.
   - **`Intra_Chroma_DC` (§8.3.4.1)**: Per-4×4-quadrant DC prediction so vertical chroma gradients never drift across macroblocks.
   - **`P_L0_16x16` & `P_Skip` (§8.4.1.3.1)**: Tracks `mb_ref` (`-1` Intra / `0` Inter L0) for exact median MV prediction and skip vector derivation.
   - **Transforms & Quantization**: 4×4 integer core DCT/IDCT, 4×4 luma DC Hadamard, 2×2 chroma DC Hadamard, H.264 `MF`/`V` tables, and full reconstruction loop into `ref_frame` (O(1) buffer swap per frame).
   - **Entropy Coding**: Full H.264 CAVLC (Tables 9-5, 9-7, 9-8, 9-9(a), 9-10) plus extended level escapes and `0x000003` emulation prevention.

3. **Zero-Allocation Hot Loop & GOP Parallelism**
   - Each worker thread owns one reusable `GopEncoder` (`recon`, `ref_frame`, `nz_*`, `mv_*`, `mb_ref`, `BitWriter`).
   - GOPs are completely independent (each begins with an IDR frame), enabling near-linear multi-core scaling with zero lock contention and instant seeking via `stss`.

4. **Multi-Track Audio Mixer & Pure-Rust AAC-LC Encoder (`src/audio.rs`, `src/aac.rs`)**
   - Supports 8/16/24/32-bit PCM, IEEE float, and extensible WAV inputs with automatic linear resampling, mono↔stereo conversion, timeline delay, trim, volume/dB, linear fade in/out, equal-power stereo pan, looping, mute/solo, and soft-knee `tanh` limiting.
   - Encodes ISO/IEC 14496-3 **AAC-LC (`mp4a`, objectType 2)** using an exact 512-point radix-2 FFT MDCT (`2^26` amplitude alignment with FFmpeg/ISO float dequant+IMDCT), complete Table A.12 Codebook 11 (`HCB_ESC`), mono (`ID_SCE`) and stereo (`ID_CPE`, `common_window=1`), and optional 7-byte ADTS framing.

5. **Interleaved Faststart MP4 Container & Zero-Reencode Remuxer (`src/mp4.rs`)**
   - Writes `ftyp` (`isom`, `iso2`, `avc1`, `mp41`) and `moov` (video `avc1`/`avcC` + BT.709 `colr`, optional audio `mp4a`/`esds` + `edts`/`elst` 1024-sample priming edit list) **before** `mdat`.
   - Interleaves audio and video chunks chronologically inside `mdat` and patches `stco` offsets in place.
   - `extract_avc_video_track` + `remux_mp4_with_audio` parse `stco`/`co64`, `stsc`, `stsz`, `stts`, and `stss` to copy compressed H.264 packets untouched while adding/replacing mixed AAC-LC audio.

6. **Android 13+ Native Bridge**
   - `src/lib.rs` exports a C-ABI (`include/render_rust.h`) wrapped by `android/src/main/cpp/render_rust_jni.c`.
   - `src/android_mediacodec.rs` links directly against `libmediandk.so` when compiled for `target_os = "android"`, while `RenderRust.kt` exposes `Engine.HARDWARE_MEDIACODEC` (with automatic fallback to `Engine.RUST_SW`) alongside `RenderRustAudioPlayer.kt` (`AudioTrack` streaming preview).
