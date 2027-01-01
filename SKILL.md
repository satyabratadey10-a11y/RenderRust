---
name: render-rust
description: Build, test, release, and integrate RenderRust (pure-Rust GOP-parallel H.264 to faststart MP4 video renderer AAR) in Android 13+ (API 33+) apps via JitPack.
---

# RenderRust Agent Skill

Use this skill when modifying, benchmarking, releasing, or integrating the **RenderRust** repository (`https://github.com/satyabratadey10-a11y/RenderRust`).

## Repository Map

- `src/bitstream.rs` — H.264 `BitWriter` (`ue(v)`, `se(v)`, `0x000003` emulation prevention).
- `src/cavlc.rs` — Exact ITU-T H.264 CAVLC tables (9-5, 9-7, 9-8, 9-9(a), 9-10) and block encoder.
- `src/h264.rs` — Drift-free GOP-parallel Constrained Baseline encoder (`I_16x16`, `P_Skip`, `P_L0_16x16`, `I_PCM`).
- `src/mp4.rs` — Faststart ISO BMFF `.mp4` muxer (`ftyp` + `moov` with `avcC` & BT.709 `colr` + `mdat`).
- `src/render.rs` — Fixed-point BT.709 `RGBA -> YUV420p` conversion and deterministic scene generator.
- `src/android_mediacodec.rs` — Android 13+ (`target_os = "android"`) `libmediandk.so` hardware bridge.
- `src/lib.rs` & `include/render_rust.h` — Public Rust API and C-ABI (`render_rust_encode_yuv420p_file`, `render_rust_encode_rgba_file`, `render_rust_has_android_mediacodec`, `render_rust_version`).
- `android/` — Android library Gradle module (`minSdk = 33`, `compileSdk = 35`, `maven-publish` for JitPack).
- `.github/workflows/build-aar.yml` — Automated `cargo-ndk` + Gradle `.aar` builder + GitHub Release uploader.
- `jitpack.yml` — JitPack build config (downloads prebuilt release `.aar` or builds from source via NDK 27).

## Common Workflows

### 1. Local test & CLI verification
```bash
cargo test
RUSTFLAGS="-C target-cpu=native" cargo build --release
./target/release/render-rust render --out /tmp/test.mp4 --width 640 --height 360 --frames 30 --fps 30 --qp 20 --preset fast
ffprobe -v error -show_entries stream=codec_name,profile,pix_fmt,width,height,nb_frames /tmp/test.mp4
```

### 2. Cross-compile Android `.so` locally (requires Android NDK 27)
```bash
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-ndk
cargo ndk -t arm64-v8a -t x86_64 --platform 33 -o android/src/main/jniLibs build --release --lib
gradle :android:assembleRelease --no-daemon
```

### 3. Publish a new AAR release to GitHub Releases & JitPack
1. Bump `version` in `Cargo.toml` and `VERSION_NAME` in `gradle.properties`.
2. Commit and push to `main`.
3. Create and push a semver tag:
   ```bash
   git tag v0.1.1
   git push origin v0.1.1
   ```
4. GitHub Actions (`build-aar.yml`) compiles `arm64-v8a` + `x86_64` `.so`, builds `RenderRust.aar`, and uploads it to the GitHub Release.
5. JitPack automatically serves `implementation("com.github.satyabratadey10-a11y:RenderRust:v0.1.1")` on first request.

### 4. H.264 Spec Invariants (Do NOT break)
- **Chroma DC intra prediction (§8.3.4.1)** MUST predict each 4×4 sub-block independently when `size == 8`.
- **MV prediction (§8.4.1.3.1)** MUST track `mb_ref == -1` for Intra macroblocks so `mvp` and `P_Skip` match FFmpeg/Android decoders exactly.
- **Chroma MV alignment**: Luma MVs are masked `& !1` so `cmv = mv >> 1` stays exact integer-pel (no sub-pel mismatch).
- **Deblocking**: `disable_deblocking_filter_idc = 1` keeps encoder reconstructed reference frames bit-identical to decoder output.
- **Faststart**: Always keep `moov` before `mdat` and patch `stco` offsets in place.

## Android App Integration Checklist
- Ensure app has `minSdk = 33` or higher.
- Add `maven { url = uri("https://jitpack.io") }` in `settings.gradle.kts`.
- Add `implementation("com.github.satyabratadey10-a11y:RenderRust:<tag>")` in `app/build.gradle.kts`.
- Always invoke `RenderRust.encodeYuv420p` / `encodeRgba` on a background dispatcher (e.g., `Dispatchers.Default`).
- `consumer-rules.pro` is bundled automatically inside the `.aar` to protect JNI entry points under R8/ProGuard.
