# Android 13+ (API 33+) Integration Guide

## 1. Gradle Setup (JitPack)

In `settings.gradle.kts`:

```kotlin
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
        maven { url = uri("https://jitpack.io") }
    }
}
```

In your app module's `build.gradle.kts`:

```kotlin
android {
    defaultConfig {
        minSdk = 33 // Android 13+
    }
}

dependencies {
    implementation("com.github.satyabratadey10-a11y:RenderRust:v0.2.1")
}
```

## 2. Running Off the Main Thread

Video encoding is CPU-intensive. Always call `RenderRust` on `Dispatchers.Default` (or an executor thread):

```kotlin
import com.renderrust.RenderRust
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File

suspend fun exportMp4(yuvFrames: ByteArray, outFile: File): Result<File> =
    withContext(Dispatchers.Default) {
        RenderRust.encodeYuv420p(
            yuvData = yuvFrames,
            outFile = outFile,
            options = RenderRust.Options(
                width = 1920,
                height = 1080,
                fps = 30,
                qp = 20,
                gopSize = 15,
                preset = RenderRust.Preset.FAST,
                engine = RenderRust.Engine.HARDWARE_MEDIACODEC,
                bitrateBps = 10_000_000,
            ),
        )
    }
```

## 3. Engine & Preset Selection

| Option | Behavior | Best For |
|---|---|---|
| `Engine.HARDWARE_MEDIACODEC` | Uses Android 13+ hardware `MediaCodec` (`video/avc`, BT.709) with automatic fallback to `RUST_SW` | Production mobile exports (lowest battery & smallest file size) |
| `Engine.RUST_SW` | Pure-Rust GOP-parallel H.264 encoder | Deterministic output, custom QP control, lossless `I_PCM` |
| `Preset.ULTRAFAST` | Fast 3-mode intra, tight diamond ME | Live preview / fastest SW encode |
| `Preset.FAST` | Balanced 4-mode intra, radius-8 ME | General SW video exports |
| `Preset.QUALITY` | Full 4-mode intra, radius-16 ME | High-PSNR exports (`47.7+ dB` at QP 16) |
| `Preset.LOSSLESS` | Bit-exact `I_PCM` macroblocks | Archival / verification (`∞ dB PSNR`, `1.0000 SSIM`) |

## 4. Input Buffer Formats

- **`encodeYuv420p`**: Tightly-packed planar `YUV420p` (`I420`), `width * height * 3 / 2` bytes per frame (`width` and `height` must be even and `>= 16`).
- **`encodeRgba`**: Tightly-packed `RGBA8888`, `width * height * 4` bytes per frame. Converted internally using fixed-point **BT.709 limited-range** coefficients.

## 5. Audio Mixing, AAC-LC Remuxing & Live Playback

- **`RenderRust.mixAudioToWav(tracks, outWavFile, audioOptions)`**: Mixes multiple WAV tracks (delay, trim, volume, fade in/out, stereo pan, loop, mute/solo, resampling, soft-knee limiter) into 16-bit PCM WAV.
- **`RenderRust.muxAudioIntoMp4(videoMp4, audioTracks, outMp4File, audioOptions)`**: Zero-reencode H.264 video copy + mixed AAC-LC audio mux into a faststart `.mp4`.
- **`RenderRust.encodeYuv420pWithAudio(yuvData, audioTracks, outFile, options, audioOptions)`**: Single-pass video encode + audio mix & AAC-LC mux.
- **`RenderRustAudioPlayer`**: Wraps Android `AudioTrack` for real-time preview (`loadTracks`, `loadWav`, `play(loop)`, `pause`, `stop`, `seekTo`, `setVolume`, `durationMs`, `positionMs`, `release`). Always call `release()` when leaving the screen.

See [AUDIO.md](AUDIO.md) for full Kotlin snippets and verified FFmpeg 8.1.4 metrics.

## 6. R8 / ProGuard & ABIs

- **Bundled ABIs**: `arm64-v8a` (physical Android 13+ phones/tablets) and `x86_64` (Android Studio emulators).
- **R8/ProGuard**: `consumer-rules.pro` is automatically packaged inside the `.aar` and keeps `com.renderrust.RenderRust` and all JNI signatures intact.
- **No extra permissions required** when writing to app-private directories (`context.cacheDir`, `context.filesDir`, `context.getExternalFilesDir(...)`).
