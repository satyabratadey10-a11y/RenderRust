# RenderRust

[![Build Android AAR](https://github.com/satyabratadey10-a11y/RenderRust/actions/workflows/build-aar.yml/badge.svg)](https://github.com/satyabratadey10-a11y/RenderRust/actions/workflows/build-aar.yml)
[![Rust CI](https://github.com/satyabratadey10-a11y/RenderRust/actions/workflows/ci.yml/badge.svg)](https://github.com/satyabratadey10-a11y/RenderRust/actions/workflows/ci.yml)
[![JitPack](https://jitpack.io/v/satyabratadey10-a11y/RenderRust.svg)](https://jitpack.io/#satyabratadey10-a11y/RenderRust)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**RenderRust** is a zero-dependency, GOP-parallel **pure-Rust H.264 (AVC Constrained Baseline) + AAC-LC (`mp4a`) audio mixer, muxer, zero-reencode remuxer & faststart `.mp4`** renderer designed for **Android 13+ (API 33+)**, with an optional hardware **`MediaCodec`** fast path, real-time `AudioTrack` preview player, and automatic software fallback.

---

## Install in Android (`build.gradle.kts`)

RenderRust is published as an Android `.aar` via **JitPack** (`jitpack.io`).

> **Note:** Google's official Jetpack repository (`dl.google.com/dl/android/maven2`) only hosts Google-maintained AndroidX libraries and does not accept third-party uploads. **JitPack** is the standard GitHub-backed Maven repository for one-line Gradle dependencies.

**1. Add JitPack once in `settings.gradle.kts`:**

```kotlin
dependencyResolutionManagement {
    repositories {
        google()
        mavenCentral()
        maven { url = uri("https://jitpack.io") }
    }
}
```

**2. Add one line in `app/build.gradle.kts`:**

```kotlin
dependencies {
    implementation("com.github.satyabratadey10-a11y:RenderRust:v0.2.1")
}
```

Requirements: `minSdk = 33` (Android 13+), ABIs: `arm64-v8a` and `x86_64`.

---

## Kotlin Usage

```kotlin
import com.renderrust.RenderRust
import com.renderrust.RenderRustAudioPlayer
import java.io.File

// 1. Encode tightly-packed YUV420p frames using pure-Rust GOP-parallel H.264
val yuvResult = RenderRust.encodeYuv420p(
    yuvData = yuvFrames,
    outFile = File(context.cacheDir, "output_sw.mp4"),
    options = RenderRust.Options(
        width = 1280,
        height = 720,
        fps = 30,
        qp = 20,
        gopSize = 15,
        preset = RenderRust.Preset.FAST,
        engine = RenderRust.Engine.RUST_SW,
    ),
)

// 2. Or use Android 13+ hardware MediaCodec with automatic fallback to RUST_SW
val hwResult = RenderRust.encodeYuv420p(
    yuvData = yuvFrames,
    outFile = File(context.cacheDir, "output_hw.mp4"),
    options = RenderRust.Options(
        width = 1920,
        height = 1080,
        fps = 30,
        engine = RenderRust.Engine.HARDWARE_MEDIACODEC,
        bitrateBps = 10_000_000,
    ),
)

// 3. Multi-track audio mixing, real-time preview, zero-reencode remux & A/V export
val tracks = listOf(
    RenderRust.AudioTrackConfig(File(context.filesDir, "bgm.wav"), volume = 0.6f, fadeInMs = 200, loop = true),
    RenderRust.AudioTrackConfig(File(context.filesDir, "vo.wav"), startMs = 300, pan = 0.1f),
)
val audioOpts = RenderRust.AudioMixOptions(sampleRate = 48_000, channels = 2, audioBitrateBps = 192_000)

val player = RenderRustAudioPlayer()
player.loadTracks(tracks, File(context.cacheDir, "preview.wav"), audioOpts)
player.play(loop = true)

RenderRust.muxAudioIntoMp4(
    videoMp4 = File(context.cacheDir, "output_hw.mp4"),
    audioTracks = tracks,
    outMp4File = File(context.cacheDir, "final_av.mp4"),
    audioOptions = audioOpts,
)
```

See [AUDIO.md](AUDIO.md) for single-pass `encodeYuv420pWithAudio`, `mixAudioToWav`, and full track filter options.

---

## Key Features

- **100% standards-compliant `.mp4` (`avc1`/`avcC` + BT.709 `colr` + `mp4a`/`esds` + `edts`/`elst`)**: Interleaved faststart layout (`moov` before `mdat`) verified zero-error & zero-warning by **FFmpeg 8.1.4**.
- **Pure-Rust Multi-Track Audio Mixer (`src/audio.rs`)**: WAV reader (8/16/24/32-bit PCM, IEEE float, extensible), delay, trim, volume/dB, equal-power stereo pan, fade in/out, loop, mute/solo, resampling, channel conversion, and soft-knee `tanh` limiter.
- **Pure-Rust AAC-LC Encoder & Zero-Reencode Remuxer (`src/aac.rs`, `src/mp4.rs`)**: Exact 512-pt FFT MDCT, Table A.12 Codebook 11, **0-sample A/V sync lag**, **43.3 dB SNR** / `0.999977` correlation, and bit-identical H.264 video copy remuxing (`~23 ms`).
- **Android 13+ Live Audio Preview (`RenderRustAudioPlayer.kt`)**: Low-latency `AudioTrack` playback with seek, loop, pause/stop, and volume control.
- **Zero external Rust dependencies**: Pure safe Rust H.264 encoder (`I_16x16` DC/V/H/Plane, per-4×4-quadrant chroma DC per §8.3.4.1, exact `mb_ref` MV prediction per §8.4.1.3.1, `P_Skip`, `P_L0_16x16` diamond ME, exact CAVLC) + `Preset.LOSSLESS` (`I_PCM`, **∞ dB PSNR**, **1.0000 SSIM**).
- **Automated `.aar` Releases**: Every push compiles `arm64-v8a` & `x86_64` `.so` libraries (API 33+) and assembles `RenderRust.aar` in GitHub Actions. Tagging `v*.*.*` publishes a GitHub Release that **JitPack** serves immediately.

---

## Benchmark Summary vs FFmpeg 8.1.4 (60 frames @ 30fps, 4-core Xeon)

| Resolution | Encoder / Preset | Wall (ms) | FPS | vs `x264 med` | PSNR Avg | SSIM | Size (MB) |
|---|---|---:|---:|---:|---:|---:|---:|
| 720p | **RenderRust `Ultrafast` (QP 22)** | **711.4** | **84.3** | **3.15×** | 41.73 dB | 0.9546 | 6.69 |
| 720p | **RenderRust `Fast` (QP 20)** | **784.0** | **76.5** | **2.86×** | **43.67 dB** | **0.9696** | 7.17 |
| 720p | **RenderRust `Quality` (QP 16)** | **868.6** | **69.1** | **2.58×** | **47.62 dB** | **0.9870** | 11.49 |
| 720p | **RenderRust `Lossless` (`I_PCM`)** | 763.7 | 78.6 | 2.93× | **∞ dB** | **1.0000** | 79.52 |
| 720p | FFmpeg 8.1.4 `libx264` veryfast | 747.9 | 80.2 | 2.99× | 41.47 dB | 0.9575 | 1.49 |
| 720p | FFmpeg 8.1.4 `libx264` medium | 2239.8 | 26.8 | 1.00× | 42.19 dB | 0.9589 | 1.24 |
| 1080p | **RenderRust `Quality` (QP 16)** | **1748.4** | **34.3** | **2.58×** | **47.76 dB** | **0.9871** | 25.45 |
| 1080p | FFmpeg 8.1.4 `libopenh264` (6M) | 1461.5 | 41.1 | 3.08× | 37.48 dB | 0.9191 | 1.42 |
| 1080p | FFmpeg 8.1.4 `libx264` medium | 4504.6 | 13.3 | 1.00× | 42.52 dB | 0.9605 | 2.75 |

**Audio (v0.2.0, verified against FFmpeg 8.1.4):** 2-track 44.1k+48k mix in **6.75 ms**, zero-reencode stereo AAC-LC remux in **23.13 ms** (**0-sample lag**, `corr=0.999977`, **43.32 dB SNR**, bit-identical video MD5), and full 720p60 A/V render in **832.2 ms** (**72.1 fps**).

See [BENCHMARKS.md](BENCHMARKS.md) for full video benchmark results (including **Blood 0.0.30** comparison) and [AUDIO.md](AUDIO.md) for audio verification metrics.

---

## CLI Build & Run

```bash
RUSTFLAGS="-C target-cpu=native" cargo build --release
./target/release/render-rust gen-input --out input.yuv --width 1280 --height 720 --frames 60
./target/release/render-rust encode --in input.yuv --out out.mp4 --width 1280 --height 720 --fps 30 --qp 20 --preset fast
./target/release/render-rust render --out scene_av.mp4 --width 1280 --height 720 --frames 60 --fps 30 --qp 20 --preset fast --with-test-audio
./target/release/render-rust mix --track a.wav:vol=0.7:loop --track b.wav:start=400:fadein=50 --out mixed.wav --audio-rate 48000 --channels 2
./target/release/render-rust mux --video out.mp4 --track mixed.wav --out out_av.mp4 --audio-rate 48000 --audio-bitrate 192000 --shortest
```

## Documentation

- [AUDIO.md](AUDIO.md) — Multi-track WAV mixing, AAC-LC encoder, zero-reencode remuxing, and live playback preview
- [ANDROID.md](ANDROID.md) — Detailed Android 13+ integration, coroutines, audio player, R8, and MediaCodec notes
- [ARCHITECTURE.md](ARCHITECTURE.md) — H.264/AAC bitstream, CAVLC, GOP parallelism, interleaved MP4 faststart, and JNI design
- [BENCHMARKS.md](BENCHMARKS.md) — Full reproducible benchmark report vs FFmpeg 8.1.4 & Blood 0.0.30
- [SKILL.md](SKILL.md) — AI coding agent instructions for building, releasing, and integrating RenderRust
- [LICENSE](LICENSE) — MIT License
