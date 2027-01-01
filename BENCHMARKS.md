# Benchmarks: RenderRust vs Blood 0.0.30 vs FFmpeg 8.1.4

**Test Environment**
- **CPU**: Intel(R) Xeon(R) CPU @ 2.00 GHz (4 cores)
- **FFmpeg**: `n8.1.4-54-gc9f829d653-20261231` (static GPL x86_64)
- **Rust**: `rustc 1.100.0` (`RUSTFLAGS="-C target-cpu=native"`, `opt-level = 3`, `lto = "fat"`)
- **Blood**: `blood 0.0.30` (`BLOOD_CPU=native`, `--release --opt 3 --lto full`)
- **Methodology**: Identical raw `yuv420p` inputs (`60 frames @ 30fps`), **1 warmup + 3 timed trials** (median reported). Exact PSNR computed from decoded raw YUV vs source YUV; SSIM computed via FFmpeg 8.1.4 `ssim` filter; all outputs verified with `ffprobe`.
- **Reproduce**: `python3 bench/run_benchmark.py` (raw JSON in [`bench/results.json`](bench/results.json)).

## 720p HD (`1280×720`, 60 frames @ 30fps)

| Engine / Preset | Wall (ms) | Enc-only (ms) | FPS | vs `x264 med` | Size (MB) | PSNR Avg | SSIM |
|---|---:|---:|---:|---:|---:|---:|---:|
| FFmpeg 8.1.4 `mpeg4` (q=4) | 309.5 | — | 193.9 | 7.24× | 2.74 | 41.66 dB | 0.9546 |
| FFmpeg 8.1.4 `libx264` ultrafast (CRF 22) | 333.7 | — | 179.8 | 6.71× | 2.63 | 42.17 dB | 0.9562 |
| FFmpeg 8.1.4 `libopenh264` (6 Mbps) | 702.5 | — | 85.4 | 3.19× | 1.43 | 40.92 dB | 0.9497 |
| **RenderRust `Ultrafast` (QP 22)** | **711.4** | 505.0 | **84.3** | **3.15×** | 6.69 | 41.73 dB | 0.9546 |
| FFmpeg 8.1.4 `libx264` veryfast (CRF 22) | 747.9 | — | 80.2 | 2.99× | 1.49 | 41.47 dB | 0.9575 |
| Blood 0.0.30 `Lossless` (`I_PCM`) | 755.4 | 238.6 | 79.4 | 2.97× | 79.52 | ∞ dB | 1.0000 |
| **RenderRust `Lossless` (`I_PCM`)** | 763.7 | **228.1** | 78.6 | 2.93× | 79.52 | **∞ dB** | **1.0000** |
| **RenderRust `Fast` (QP 20)** | **784.0** | 634.5 | **76.5** | **2.86×** | 7.17 | **43.67 dB** | **0.9696** |
| **RenderRust `Quality` (QP 16)** | **868.6** | 649.1 | **69.1** | **2.58×** | 11.49 | **47.62 dB** | **0.9870** |
| Blood 0.0.30 `Ultrafast` (QP 22) | 1067.5 | 794.9 | 56.2 | 2.10× | 6.69 | 41.73 dB | 0.9546 |
| Blood 0.0.30 `Quality` (QP 16) | 1163.1 | 988.6 | 51.6 | 1.93× | 11.49 | 47.62 dB | 0.9870 |
| Blood 0.0.30 `Fast` (QP 20) | 1163.2 | 1116.0 | 51.6 | 1.93× | 7.17 | 43.67 dB | 0.9696 |
| FFmpeg 8.1.4 `libx264` medium (CRF 22) | 2239.8 | — | 26.8 | 1.00× | 1.24 | 42.19 dB | 0.9589 |
| FFmpeg 8.1.4 `libx264` slow (CRF 22) | 3512.9 | — | 17.1 | 0.64× | 1.23 | 42.27 dB | 0.9598 |

## 1080p Full HD (`1920×1080`, 60 frames @ 30fps)

| Engine / Preset | Wall (ms) | Enc-only (ms) | FPS | vs `x264 med` | Size (MB) | PSNR Avg | SSIM |
|---|---:|---:|---:|---:|---:|---:|---:|
| FFmpeg 8.1.4 `mpeg4` (q=4) | 491.8 | — | 122.0 | 9.16× | 5.85 | 41.76 dB | 0.9550 |
| FFmpeg 8.1.4 `libx264` ultrafast (CRF 22) | 673.2 | — | 89.1 | 6.69× | 6.63 | 42.71 dB | 0.9592 |
| **RenderRust `Lossless` (`I_PCM`)** | **949.2** | **338.0** | **63.2** | **4.75×** | 180.23 | **∞ dB** | **1.0000** |
| Blood 0.0.30 `Lossless` (`I_PCM`) | 1062.1 | 491.4 | 56.5 | 4.24× | 180.23 | ∞ dB | 1.0000 |
| FFmpeg 8.1.4 `libx264` veryfast (CRF 22) | 1402.5 | — | 42.8 | 3.21× | 3.12 | 41.64 dB | 0.9584 |
| FFmpeg 8.1.4 `libopenh264` (6 Mbps) | 1461.5 | — | 41.1 | 3.08× | 1.42 | 37.48 dB | 0.9191 |
| **RenderRust `Ultrafast` (QP 22)** | 1706.6 | 1238.8 | 35.2 | **2.64×** | 14.97 | 41.78 dB | 0.9548 |
| **RenderRust `Quality` (QP 16)** | **1748.4** | 1379.2 | **34.3** | **2.58×** | 25.45 | **47.76 dB** | **0.9871** |
| **RenderRust `Fast` (QP 20)** | 1854.3 | 1092.7 | 32.4 | **2.43×** | 15.76 | **43.79 dB** | **0.9700** |
| Blood 0.0.30 `Ultrafast` (QP 22) | 2373.5 | 1936.6 | 25.3 | 1.90× | 14.97 | 41.78 dB | 0.9548 |
| Blood 0.0.30 `Fast` (QP 20) | 2377.8 | 1974.9 | 25.2 | 1.89× | 15.76 | 43.79 dB | 0.9700 |
| Blood 0.0.30 `Quality` (QP 16) | 2743.5 | 2443.6 | 21.9 | 1.64× | 25.45 | 47.76 dB | 0.9871 |
| FFmpeg 8.1.4 `libx264` medium (CRF 22) | 4504.6 | — | 13.3 | 1.00× | 2.75 | 42.52 dB | 0.9605 |
| FFmpeg 8.1.4 `libx264` slow (CRF 22) | 7054.9 | — | 8.5 | 0.64× | 2.74 | 42.61 dB | 0.9614 |

## End-to-End 720p Procedural Render + Encode (60 frames @ 30fps)

| Pipeline | Wall (ms) | FPS |
|---|---:|---:|
| FFmpeg 8.1.4 `testsrc2 + eq + libx264 veryfast` | 479.2 | 125.2 |
| **RenderRust `render` (Fast, QP 20)** | **740.1** | **81.1** |
| FFmpeg 8.1.4 `testsrc2 + eq + libx264 medium` | 887.7 | 67.6 |
| Blood 0.0.30 `render` (Fast, QP 20) | 1128.9 | 53.2 |

## Honest Trade-Offs

- **Compression ratio (file size)**: `libx264` produces ~4–6× smaller files at comparable PSNR thanks to CABAC, B-frames, sub-pel ME, deblocking, and hand-tuned AVX2/NEON assembly.
- **Peak raw x86_64 FPS**: `libx264 ultrafast` and `mpeg4` lead in raw throughput on x86_64.
- **Rust vs Blood**: RenderRust is **1.28×–1.57× faster** than the Blood 0.0.30 port across lossy presets with byte-for-byte identical outputs.
- **On Android 13+**: Use `Engine.HARDWARE_MEDIACODEC` for optimal battery, speed, and file size, with `Engine.RUST_SW` as the deterministic pure-Rust fallback.
