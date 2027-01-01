use render_rust::aac::encode_aac_lc;
use render_rust::audio::{
    mix_tracks, parse_track_spec, write_wav_pcm16_file, AudioBuffer, AudioTrackSpec, MixConfig,
};
use render_rust::h264::{encode_sequence_parallel, EncoderConfig, Preset, Yuv420Frame};
use render_rust::mp4::mux_av_mp4;
use render_rust::remux_mp4_with_audio_tracks;
use render_rust::render::{render_scene_yuv420p, write_packed_yuv420p};
use std::time::Instant;

fn parse_preset(s: &str) -> Preset {
    match s {
        "ultrafast" => Preset::Ultrafast,
        "fast" => Preset::Fast,
        "quality" => Preset::Quality,
        "lossless" => Preset::Lossless,
        _ => Preset::Fast,
    }
}

fn usage() {
    eprintln!(
        "RenderRust v{} — Pure-Rust H.264 + AAC-LC MP4 Renderer & Audio Mixer (Android 13+ ready)\n\
         Usage:\n\
           render-rust encode --in input.yuv --out output.mp4 --width W --height H [--fps 30] [--qp 20] [--gop 15] [--preset ultrafast|fast|quality|lossless] [--threads N] [--track a.wav[:vol=1:start=0:fadein=0:fadeout=0:pan=0:loop]] [--audio-rate 48000] [--audio-bitrate 192000] [--shortest]\n\
           render-rust render --out output.mp4 --width W --height H --frames N [--fps 30] [--qp 20] [--gop 15] [--preset ...] [--track a.wav[:...]] [--with-test-audio]\n\
           render-rust mix --track a.wav[:...] [--track b.wav[:...]] --out mixed.wav [--audio-rate 48000] [--channels 2] [--duration-ms N] [--master-gain 1.0]\n\
           render-rust mux --video in.mp4 --track a.wav[:...] [--track b.wav[:...]] --out out_av.mp4 [--audio-rate 48000] [--audio-bitrate 192000] [--shortest]\n\
           render-rust gen-input --out input.yuv --width W --height H --frames N",
        env!("CARGO_PKG_VERSION")
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        usage();
        std::process::exit(1);
    }

    let cmd = args[0].as_str();
    let mut in_path = String::new();
    let mut video_path = String::new();
    let mut out_path = String::new();
    let mut width = 1280u32;
    let mut height = 720u32;
    let mut fps = 30u32;
    let mut qp = 20u8;
    let mut gop = 15usize;
    let mut frames_n = 60usize;
    let mut preset = Preset::Fast;
    let mut threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let mut track_specs: Vec<String> = Vec::new();
    let mut audio_rate = 48_000u32;
    let mut audio_channels = 2u16;
    let mut audio_bitrate = 192_000u32;
    let mut duration_ms: Option<u64> = None;
    let mut master_gain = 1.0f32;
    let mut shortest = false;
    let mut with_test_audio = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--in" => { i += 1; in_path = args[i].clone(); }
            "--video" => { i += 1; video_path = args[i].clone(); }
            "--out" => { i += 1; out_path = args[i].clone(); }
            "--width" => { i += 1; width = args[i].parse().expect("valid width"); }
            "--height" => { i += 1; height = args[i].parse().expect("valid height"); }
            "--fps" => { i += 1; fps = args[i].parse().expect("valid fps"); }
            "--qp" => { i += 1; qp = args[i].parse::<u8>().expect("valid qp").min(51); }
            "--gop" => { i += 1; gop = args[i].parse::<usize>().expect("valid gop").max(1); }
            "--frames" => { i += 1; frames_n = args[i].parse().expect("valid frames"); }
            "--preset" => { i += 1; preset = parse_preset(&args[i]); }
            "--threads" => { i += 1; threads = args[i].parse::<usize>().expect("valid threads").max(1); }
            "--track" => { i += 1; track_specs.push(args[i].clone()); }
            "--audio-rate" => { i += 1; audio_rate = args[i].parse().expect("valid audio rate"); }
            "--channels" => { i += 1; audio_channels = args[i].parse().expect("valid channels"); }
            "--audio-bitrate" => { i += 1; audio_bitrate = args[i].parse().expect("valid bitrate"); }
            "--duration-ms" => { i += 1; duration_ms = Some(args[i].parse().expect("valid duration-ms")); }
            "--master-gain" => { i += 1; master_gain = args[i].parse().expect("valid master-gain"); }
            "--shortest" => { shortest = true; }
            "--with-test-audio" => { with_test_audio = true; }
            "-h" | "--help" => { usage(); return; }
            _ => {
                eprintln!("Unknown arg: {}", args[i]);
                usage();
                std::process::exit(1);
            }
        }
        i += 1;
    }

    let load_tracks = |specs: &[String], test_dur_ms: u64| -> Vec<AudioTrackSpec> {
        let mut tracks: Vec<AudioTrackSpec> = specs
            .iter()
            .map(|s| parse_track_spec(s).expect("valid track spec"))
            .collect();
        if with_test_audio && tracks.is_empty() {
            let chord = AudioBuffer::generate_chord(audio_rate, audio_channels, test_dur_ms, &[440.0, 554.37, 659.25], 0.6);
            let mut t = AudioTrackSpec::new(chord);
            t.fade_in_ms = 80;
            t.fade_out_ms = 120;
            tracks.push(t);
        }
        tracks
    };

    let pw = ((width + 15) / 16 * 16) as usize;
    let ph = ((height + 15) / 16 * 16) as usize;

    match cmd {
        "gen-input" => {
            let y_sz = (width * height) as usize;
            let uv_sz = y_sz / 4;
            let mut raw = Vec::with_capacity(frames_n * (y_sz + 2 * uv_sz));
            for f in 0..frames_n {
                let yuv = render_scene_yuv420p(f, width as usize, height as usize, pw, ph);
                write_packed_yuv420p(&yuv, width as usize, height as usize, pw, &mut raw);
            }
            std::fs::write(&out_path, &raw).expect("write raw yuv");
            println!("Generated {} frames {}x{} ({} bytes) -> {}", frames_n, width, height, raw.len(), out_path);
        }
        "mix" => {
            let t0 = Instant::now();
            let tracks = load_tracks(&track_specs, duration_ms.unwrap_or(2000));
            let mix_cfg = MixConfig {
                sample_rate: audio_rate,
                channels: audio_channels,
                duration_ms,
                master_gain,
                enable_limiter: true,
            };
            let mixed = mix_tracks(&tracks, &mix_cfg);
            write_wav_pcm16_file(&out_path, &mixed).expect("write mixed wav");
            println!(
                "Mixed {} track(s) -> {} ({}Hz, {}ch, {}ms) in {:.2}ms",
                tracks.len(), out_path, mixed.sample_rate, mixed.channels, mixed.duration_ms(),
                t0.elapsed().as_secs_f64() * 1000.0
            );
        }
        "mux" => {
            let t0 = Instant::now();
            let mp4_in = std::fs::read(&video_path).expect("read input mp4");
            let tracks = load_tracks(&track_specs, 2000);
            let mix_cfg = MixConfig {
                sample_rate: audio_rate,
                channels: audio_channels,
                duration_ms,
                master_gain,
                enable_limiter: true,
            };
            let out_bytes = remux_mp4_with_audio_tracks(&mp4_in, &tracks, &mix_cfg, audio_bitrate, shortest)
                .expect("remux mp4 with audio");
            let out_len = out_bytes.len();
            std::fs::write(&out_path, &out_bytes).expect("write output mp4");
            println!(
                "Remuxed {} + {} audio track(s) -> {} ({} bytes, zero video re-encode) in {:.2}ms",
                video_path, tracks.len(), out_path, out_len, t0.elapsed().as_secs_f64() * 1000.0
            );
        }
        "encode" => {
            let t_total = Instant::now();
            let raw = std::fs::read(&in_path).expect("read input yuv");
            let w = width as usize;
            let h = height as usize;
            let y_sz = w * h;
            let uv_sz = (w / 2) * (h / 2);
            let frame_sz = y_sz + 2 * uv_sz;
            let nframes = raw.len() / frame_sz;
            let mut frames = Vec::with_capacity(nframes);
            for f in 0..nframes {
                let base = f * frame_sz;
                frames.push(Yuv420Frame::from_packed(
                    &raw[base..base + y_sz],
                    &raw[base + y_sz..base + y_sz + uv_sz],
                    &raw[base + y_sz + uv_sz..base + frame_sz],
                    w, h, pw, ph,
                ));
            }
            let t_enc = Instant::now();
            let v_dur_ms = (nframes as u64 * 1000) / fps.max(1) as u64;
            let tracks = load_tracks(&track_specs, v_dur_ms);
            let aac_opt = if tracks.is_empty() {
                None
            } else {
                let mix_cfg = MixConfig {
                    sample_rate: audio_rate,
                    channels: audio_channels,
                    duration_ms: if shortest { Some(v_dur_ms) } else { duration_ms },
                    master_gain,
                    enable_limiter: true,
                };
                let mixed = mix_tracks(&tracks, &mix_cfg);
                Some(encode_aac_lc(&mixed, audio_bitrate))
            };
            let cfg = EncoderConfig {
                width, height, fps_num: fps, fps_den: 1, qp, gop_size: gop, threads, preset,
            };
            let (sps, pps, samples) = encode_sequence_parallel(&cfg, &frames);
            let mp4 = mux_av_mp4(width, height, fps, 1, &sps, &pps, &samples, aac_opt.as_ref());
            let enc_ms = t_enc.elapsed().as_secs_f64() * 1000.0;
            std::fs::write(&out_path, &mp4).expect("write output mp4");
            let total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
            let fps_enc = nframes as f64 / (enc_ms / 1000.0).max(1e-9);
            println!(
                "Encoded {} frames {}x{} preset={:?} qp={} gop={} threads={} audio_tracks={} -> {} ({} bytes) encode={:.2}ms ({:.1} fps) total={:.2}ms",
                nframes, width, height, preset, qp, gop, threads, tracks.len(), out_path, mp4.len(), enc_ms, fps_enc, total_ms
            );
        }
        "render" => {
            let t_total = Instant::now();
            let mut frames: Vec<Yuv420Frame> = (0..frames_n)
                .map(|_| Yuv420Frame::new(pw, ph))
                .collect();
            let nthreads = threads.min(frames_n.max(1));
            let chunk = (frames_n + nthreads - 1) / nthreads;
            std::thread::scope(|s| {
                let mut rest = &mut frames[..];
                let mut offset = 0usize;
                while !rest.is_empty() {
                    let take = chunk.min(rest.len());
                    let (head, tail) = rest.split_at_mut(take);
                    let start = offset;
                    s.spawn(move || {
                        for (k, slot) in head.iter_mut().enumerate() {
                            *slot = render_scene_yuv420p(start + k, width as usize, height as usize, pw, ph);
                        }
                    });
                    offset += take;
                    rest = tail;
                }
            });
            let render_ms = t_total.elapsed().as_secs_f64() * 1000.0;
            let t_enc = Instant::now();
            let v_dur_ms = (frames_n as u64 * 1000) / fps.max(1) as u64;
            let tracks = load_tracks(&track_specs, v_dur_ms);
            let aac_opt = if tracks.is_empty() {
                None
            } else {
                let mix_cfg = MixConfig {
                    sample_rate: audio_rate,
                    channels: audio_channels,
                    duration_ms: if shortest { Some(v_dur_ms) } else { duration_ms },
                    master_gain,
                    enable_limiter: true,
                };
                let mixed = mix_tracks(&tracks, &mix_cfg);
                Some(encode_aac_lc(&mixed, audio_bitrate))
            };
            let cfg = EncoderConfig {
                width, height, fps_num: fps, fps_den: 1, qp, gop_size: gop, threads, preset,
            };
            let (sps, pps, samples) = encode_sequence_parallel(&cfg, &frames);
            let mp4 = mux_av_mp4(width, height, fps, 1, &sps, &pps, &samples, aac_opt.as_ref());
            let enc_ms = t_enc.elapsed().as_secs_f64() * 1000.0;
            std::fs::write(&out_path, &mp4).expect("write output mp4");
            let total_ms = t_total.elapsed().as_secs_f64() * 1000.0;
            println!(
                "Rendered {} frames {}x{} preset={:?} qp={} audio_tracks={} -> {} ({} bytes) gen={:.2}ms enc={:.2}ms total={:.2}ms ({:.1} fps)",
                frames_n, width, height, preset, qp, tracks.len(), out_path, mp4.len(), render_ms, enc_ms, total_ms,
                frames_n as f64 / (total_ms / 1000.0).max(1e-9)
            );
        }
        _ => {
            usage();
            std::process::exit(1);
        }
    }
}
