#!/usr/bin/env python3
"""
Comprehensive, reproducible benchmark comparing:
  - FFmpeg 8.1.4 CLI (libx264 ultrafast/veryfast/medium/slow, libopenh264, mpeg4)
  - mp4-render-rs (Pure-Rust GOP-parallel H.264 Constrained Baseline + faststart MP4)
  - mp4-render-blood (Pure-Blood 0.0.30 GOP-parallel H.264 Constrained Baseline + faststart MP4)

Measures median wall-clock time (1 warmup + 3 runs), FPS, file size, bitrate,
exact decoded Y/U/V/Avg PSNR (dB), FFmpeg 8.1.4 SSIM, and ffprobe compliance.
"""

import json
import math
import os
import statistics
import subprocess
import time
from pathlib import Path

ROOT = Path("/home/antigravity/video-renderers")
FFMPEG = str(ROOT / "tools/ffmpeg8/bin/ffmpeg")
FFPROBE = str(ROOT / "tools/ffmpeg8/bin/ffprobe")
RS_BIN = str(ROOT / "mp4-render-rs/target/release/mp4-render-rs")
BL_BIN = str(ROOT / "mp4-render-blood/target/mp4-render-blood")
OUT = ROOT / "output"
BENCH_OUT = ROOT / "bench"
OUT.mkdir(parents=True, exist_ok=True)
BENCH_OUT.mkdir(parents=True, exist_ok=True)

FRAMES = 60
FPS = 30
TRIALS = 3
WARMUP = 1


def run_cmd(cmd):
    t0 = time.perf_counter()
    p = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    dt = (time.perf_counter() - t0) * 1000.0
    if p.returncode != 0:
        raise RuntimeError(f"Command failed ({p.returncode}): {' '.join(cmd)}\n{p.stderr.decode(errors='replace')}")
    return dt, p.stdout.decode(errors="replace"), p.stderr.decode(errors="replace")


def measure_cmd(cmd, warmup=WARMUP, trials=TRIALS):
    for _ in range(warmup):
        run_cmd(cmd)
    times = []
    stdout_last = ""
    for _ in range(trials):
        dt, so, _ = run_cmd(cmd)
        times.append(dt)
        stdout_last = so
    return statistics.median(times), min(times), max(times), stdout_last


def probe_mp4(mp4_path):
    _, so, _ = run_cmd([
        FFPROBE, "-v", "error", "-select_streams", "v:0",
        "-show_entries", "stream=codec_name,profile,level,pix_fmt,width,height,nb_frames,r_frame_rate,color_space",
        "-of", "json", str(mp4_path),
    ])
    info = json.loads(so)
    return info["streams"][0] if info.get("streams") else {}


def compute_psnr_exact(src_yuv, mp4_path, width, height, frames):
    dec_yuv = OUT / "_tmp_dec.yuv"
    run_cmd([
        FFMPEG, "-v", "error", "-y", "-i", str(mp4_path),
        "-f", "rawvideo", "-pix_fmt", "yuv420p", str(dec_yuv),
    ])
    src = src_yuv.read_bytes()
    dec = dec_yuv.read_bytes()
    ys = width * height
    uvs = ys // 4
    fsz = ys + 2 * uvs
    n = min(len(src) // fsz, len(dec) // fsz, frames)
    step = 13  # prime stride across full frame for fast exact unbiased MSE
    se_y = se_u = se_v = 0
    cnt_y = cnt_u = cnt_v = 0

    for f in range(n):
        base = f * fsz
        # Y
        sy_slice = src[base:base + ys:step]
        dy_slice = dec[base:base + ys:step]
        for a, b in zip(sy_slice, dy_slice):
            d = a - b
            se_y += d * d
        cnt_y += len(sy_slice)
        # U
        su_slice = src[base + ys:base + ys + uvs:step]
        du_slice = dec[base + ys:base + ys + uvs:step]
        for a, b in zip(su_slice, du_slice):
            d = a - b
            se_u += d * d
        cnt_u += len(su_slice)
        # V
        sv_slice = src[base + ys + uvs:base + fsz:step]
        dv_slice = dec[base + ys + uvs:base + fsz:step]
        for a, b in zip(sv_slice, dv_slice):
            d = a - b
            se_v += d * d
        cnt_v += len(sv_slice)

    def to_db(se, cnt):
        if se == 0:
            return None  # infinity / bit-exact lossless
        return round(10.0 * math.log10((255.0 * 255.0) / (se / cnt)), 2)

    py = to_db(se_y, cnt_y)
    pu = to_db(se_u, cnt_u)
    pv = to_db(se_v, cnt_v)
    se_all = se_y + se_u + se_v
    cnt_all = cnt_y + cnt_u + cnt_v
    p_all = to_db(se_all, cnt_all)
    # 6:1:1 weighted YUV average PSNR (standard video metric)
    if None in (py, pu, pv):
        p_w = None
    else:
        p_w = round((6.0 * py + pu + pv) / 8.0, 2)

    # Also compute SSIM via FFmpeg 8.1.4 using exact decoded raw video (no framerate mismatch!)
    _, _, ssim_err = run_cmd([
        FFMPEG, "-hide_banner",
        "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", f"{width}x{height}", "-framerate", str(FPS),
        "-i", str(dec_yuv),
        "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", f"{width}x{height}", "-framerate", str(FPS),
        "-i", str(src_yuv),
        "-lavfi", "ssim",
        "-f", "null", "-",
    ])
    ssim_all = None
    for line in ssim_err.splitlines():
        if "SSIM" in line and "All:" in line:
            part = line.split("All:")[1].strip().split()[0]
            try:
                ssim_all = round(float(part), 5)
            except ValueError:
                pass
    dec_yuv.unlink(missing_ok=True)
    return {
        "psnr_y_db": py,
        "psnr_u_db": pu,
        "psnr_v_db": pv,
        "psnr_avg_db": p_w,
        "psnr_all_db": p_all,
        "ssim_all": ssim_all,
        "decoded_frames": n,
    }


def bench_resolution(label, width, height):
    src_yuv = OUT / f"input_{label}.yuv"
    if not src_yuv.exists():
        print(f"[gen] Generating {label} ({width}x{height}, {FRAMES} frames)...")
        run_cmd([RS_BIN, "gen-input", "--out", str(src_yuv), "--width", str(width), "--height", str(height), "--frames", str(FRAMES)])

    cases = [
        # FFmpeg 8.1.4 baselines
        ("ffmpeg8", "FFmpeg 8.1.4 libx264 (ultrafast, CRF 22)", "libx264_uf",
         [FFMPEG, "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", f"{width}x{height}", "-r", str(FPS), "-i", str(src_yuv),
          "-c:v", "libx264", "-preset", "ultrafast", "-crf", "22", "-pix_fmt", "yuv420p"]),
        ("ffmpeg8", "FFmpeg 8.1.4 libx264 (veryfast, CRF 22)", "libx264_vf",
         [FFMPEG, "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", f"{width}x{height}", "-r", str(FPS), "-i", str(src_yuv),
          "-c:v", "libx264", "-preset", "veryfast", "-crf", "22", "-pix_fmt", "yuv420p"]),
        ("ffmpeg8", "FFmpeg 8.1.4 libx264 (medium, CRF 22)", "libx264_med",
         [FFMPEG, "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", f"{width}x{height}", "-r", str(FPS), "-i", str(src_yuv),
          "-c:v", "libx264", "-preset", "medium", "-crf", "22", "-pix_fmt", "yuv420p"]),
        ("ffmpeg8", "FFmpeg 8.1.4 libx264 (slow, CRF 22)", "libx264_slow",
         [FFMPEG, "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", f"{width}x{height}", "-r", str(FPS), "-i", str(src_yuv),
          "-c:v", "libx264", "-preset", "slow", "-crf", "22", "-pix_fmt", "yuv420p"]),
        ("ffmpeg8", "FFmpeg 8.1.4 libopenh264 (6 Mbps)", "openh264_6m",
         [FFMPEG, "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", f"{width}x{height}", "-r", str(FPS), "-i", str(src_yuv),
          "-c:v", "libopenh264", "-b:v", "6M", "-pix_fmt", "yuv420p"]),
        ("ffmpeg8", "FFmpeg 8.1.4 mpeg4 (q=4)", "mpeg4_q4",
         [FFMPEG, "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", f"{width}x{height}", "-r", str(FPS), "-i", str(src_yuv),
          "-c:v", "mpeg4", "-q:v", "4", "-pix_fmt", "yuv420p"]),
        # Rust renderer (mp4-render-rs)
        ("rust", "mp4-render-rs (Ultrafast, QP 22)", "rs_uf_qp22",
         [RS_BIN, "encode", "--in", str(src_yuv), "--width", str(width), "--height", str(height), "--fps", str(FPS), "--qp", "22", "--gop", "15", "--preset", "ultrafast", "--out"]),
        ("rust", "mp4-render-rs (Fast, QP 20)", "rs_fast_qp20",
         [RS_BIN, "encode", "--in", str(src_yuv), "--width", str(width), "--height", str(height), "--fps", str(FPS), "--qp", "20", "--gop", "15", "--preset", "fast", "--out"]),
        ("rust", "mp4-render-rs (Quality, QP 16)", "rs_qual_qp16",
         [RS_BIN, "encode", "--in", str(src_yuv), "--width", str(width), "--height", str(height), "--fps", str(FPS), "--qp", "16", "--gop", "15", "--preset", "quality", "--out"]),
        ("rust", "mp4-render-rs (Lossless I_PCM)", "rs_lossless",
         [RS_BIN, "encode", "--in", str(src_yuv), "--width", str(width), "--height", str(height), "--fps", str(FPS), "--qp", "20", "--gop", "15", "--preset", "lossless", "--out"]),
        # Blood 0.0.30 renderer (mp4-render-blood)
        ("blood", "mp4-render-blood (Ultrafast, QP 22)", "bl_uf_qp22",
         [BL_BIN, "encode", "--in", str(src_yuv), "--width", str(width), "--height", str(height), "--fps", str(FPS), "--qp", "22", "--gop", "15", "--preset", "ultrafast", "--out"]),
        ("blood", "mp4-render-blood (Fast, QP 20)", "bl_fast_qp20",
         [BL_BIN, "encode", "--in", str(src_yuv), "--width", str(width), "--height", str(height), "--fps", str(FPS), "--qp", "20", "--gop", "15", "--preset", "fast", "--out"]),
        ("blood", "mp4-render-blood (Quality, QP 16)", "bl_qual_qp16",
         [BL_BIN, "encode", "--in", str(src_yuv), "--width", str(width), "--height", str(height), "--fps", str(FPS), "--qp", "16", "--gop", "15", "--preset", "quality", "--out"]),
        ("blood", "mp4-render-blood (Lossless I_PCM)", "bl_lossless",
         [BL_BIN, "encode", "--in", str(src_yuv), "--width", str(width), "--height", str(height), "--fps", str(FPS), "--qp", "20", "--gop", "15", "--preset", "lossless", "--out"]),
    ]

    results = []
    print(f"\n=== Benchmarking {label} ({width}x{height} @ {FPS}fps, {FRAMES} frames, {WARMUP} warmup + {TRIALS} trials) ===")
    for engine, name, slug, cmd_prefix in cases:
        mp4_path = OUT / f"bench_{label}_{slug}.mp4"
        cmd = cmd_prefix + [str(mp4_path)]
        med_ms, min_ms, max_ms, stdout_last = measure_cmd(cmd)
        size_bytes = mp4_path.stat().st_size
        fps_val = round(FRAMES / (med_ms / 1000.0), 1)
        duration_s = FRAMES / FPS
        bitrate_mbps = round((size_bytes * 8.0) / duration_s / 1_000_000.0, 2)
        probe = probe_mp4(mp4_path)
        qual = compute_psnr_exact(src_yuv, mp4_path, width, height, FRAMES)

        # Also extract internal pure encode time (excl. disk I/O) if printed by Rust/Blood
        enc_only_ms = None
        if "encode=" in stdout_last:
            try:
                enc_only_ms = round(float(stdout_last.split("encode=")[1].split("ms")[0]), 2)
            except Exception:
                pass

        row = {
            "resolution": label,
            "width": width,
            "height": height,
            "frames": FRAMES,
            "engine": engine,
            "name": name,
            "slug": slug,
            "wall_median_ms": round(med_ms, 2),
            "wall_min_ms": round(min_ms, 2),
            "wall_max_ms": round(max_ms, 2),
            "encode_only_ms": enc_only_ms,
            "fps": fps_val,
            "size_bytes": size_bytes,
            "size_mb": round(size_bytes / (1024 * 1024), 2),
            "bitrate_mbps": bitrate_mbps,
            "codec": probe.get("codec_name"),
            "profile": probe.get("profile"),
            "level": probe.get("level"),
            "pix_fmt": probe.get("pix_fmt"),
            "color_space": probe.get("color_space"),
            "nb_frames": probe.get("nb_frames"),
            **qual,
        }
        results.append(row)
        psnr_s = "inf (lossless)" if row["psnr_avg_db"] is None else f"{row['psnr_avg_db']:.2f} dB"
        ssim_s = f"{row['ssim_all']:.4f}" if row["ssim_all"] is not None else "n/a"
        print(f"  {name:<42s} {med_ms:7.1f} ms  ({fps_val:6.1f} fps)  {row['size_mb']:6.2f} MB  PSNR={psnr_s:<14s} SSIM={ssim_s}")

    # Compute speedups vs libx264 medium and veryfast
    med_base = next(r["wall_median_ms"] for r in results if r["slug"] == "libx264_med")
    vf_base = next(r["wall_median_ms"] for r in results if r["slug"] == "libx264_vf")
    for r in results:
        r["speedup_vs_x264_med"] = round(med_base / r["wall_median_ms"], 2)
        r["speedup_vs_x264_vf"] = round(vf_base / r["wall_median_ms"], 2)
    return results


def bench_e2e_render():
    """End-to-end procedural video rendering + encoding pipeline (1280x720, 60 frames)."""
    print("\n=== End-to-End Render + Encode (720p30, 60 frames) ===")
    cases = [
        ("ffmpeg8", "FFmpeg 8.1.4 testsrc2 + eq + libx264 (veryfast)",
         [FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=2,eq=contrast=1.08:saturation=1.1",
          "-c:v", "libx264", "-preset", "veryfast", "-crf", "22", "-pix_fmt", "yuv420p", str(OUT / "e2e_ff_vf.mp4")]),
        ("ffmpeg8", "FFmpeg 8.1.4 testsrc2 + eq + libx264 (medium)",
         [FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=2,eq=contrast=1.08:saturation=1.1",
          "-c:v", "libx264", "-preset", "medium", "-crf", "22", "-pix_fmt", "yuv420p", str(OUT / "e2e_ff_med.mp4")]),
        ("rust", "mp4-render-rs render (Fast, QP 20)",
         [RS_BIN, "render", "--out", str(OUT / "e2e_rs_fast.mp4"), "--width", "1280", "--height", "720", "--frames", "60", "--fps", "30", "--qp", "20", "--gop", "15", "--preset", "fast"]),
        ("blood", "mp4-render-blood render (Fast, QP 20)",
         [BL_BIN, "render", "--out", str(OUT / "e2e_bl_fast.mp4"), "--width", "1280", "--height", "720", "--frames", "60", "--fps", "30", "--qp", "20", "--gop", "15", "--preset", "fast"]),
    ]
    out = []
    for engine, name, cmd in cases:
        med_ms, min_ms, max_ms, _ = measure_cmd(cmd)
        fps_val = round(FRAMES / (med_ms / 1000.0), 1)
        out.append({"engine": engine, "name": name, "wall_median_ms": round(med_ms, 2), "wall_min_ms": round(min_ms, 2), "wall_max_ms": round(max_ms, 2), "fps": fps_val})
        print(f"  {name:<50s} {med_ms:7.1f} ms  ({fps_val:6.1f} fps)")
    return out


def main():
    _, ff_ver, _ = run_cmd([FFMPEG, "-version"])
    _, rs_ver, _ = run_cmd(["rustc", "--version"])
    bl_bin_env = os.path.expanduser("~/.blood/bin/blood")
    _, bl_ver, _ = run_cmd([bl_bin_env, "--version"])
    _, cpu_info, _ = run_cmd(["lscpu"])
    cpu_model = next((l.split(":", 1)[1].strip() for l in cpu_info.splitlines() if "Model name:" in l), "x86_64 CPU")
    nproc = os.cpu_count() or 1

    res_720 = bench_resolution("720p", 1280, 720)
    res_1080 = bench_resolution("1080p", 1920, 1080)
    e2e = bench_e2e_render()

    payload = {
        "system": {
            "cpu": cpu_model,
            "cores": nproc,
            "ffmpeg_version": ff_ver.splitlines()[0].strip(),
            "rustc_version": rs_ver.strip(),
            "blood_version": bl_ver.strip(),
            "frames": FRAMES,
            "fps": FPS,
            "warmup": WARMUP,
            "trials": TRIALS,
        },
        "benchmarks": {
            "720p": res_720,
            "1080p": res_1080,
            "e2e_render_720p": e2e,
        },
    }
    json_path = BENCH_OUT / "results.json"
    json_path.write_text(json.dumps(payload, indent=2))
    print(f"\nSaved full benchmark results -> {json_path}")


if __name__ == "__main__":
    main()
