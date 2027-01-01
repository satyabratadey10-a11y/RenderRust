//! Faststart ISO BMFF (.mp4) A/V muxer & video-track remuxer.
//! Supports:
//!   - Video-only H.264 (`avc1`/`avcC` + BT.709 `colr`)
//!   - Full Audio + Video (`avc1` + `mp4a` AAC-LC/`esds` with interleaved `mdat` chunks & faststart `moov`)
//!   - Zero-reencode MP4 remuxing (`-c:v copy` + replace/add mixed AAC-LC audio track)

use crate::aac::EncodedAacStream;

pub struct EncodedSample {
    pub data: Vec<u8>,
    pub is_sync: bool,
}

#[derive(Clone, Debug)]
pub struct VideoTrackInfo {
    pub width: u32,
    pub height: u32,
    pub timescale: u32,
    pub sample_delta: u32,
    pub sps_nal: Vec<u8>,
    pub pps_nal: Vec<u8>,
    pub samples: Vec<Vec<u8>>,
    pub sync_indices: Vec<u32>, // 1-based
}

#[inline]
fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

#[inline]
fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

#[inline]
fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn begin_box(out: &mut Vec<u8>, fourcc: &[u8; 4]) -> usize {
    let pos = out.len();
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(fourcc);
    pos
}

fn end_box(out: &mut Vec<u8>, pos: usize) {
    let size = (out.len() - pos) as u32;
    out[pos..pos + 4].copy_from_slice(&size.to_be_bytes());
}

/// Write ISO/IEC 14496-1 `esds` box containing `AudioSpecificConfig` for AAC-LC (`mp4a`).
fn write_esds_box(out: &mut Vec<u8>, audio: &EncodedAacStream) {
    let asc = &audio.audio_specific_config;
    // DecoderSpecificInfo (tag 0x05, len 2)
    let dsi_len = 2usize + asc.len();
    // DecoderConfigDescriptor (tag 0x04, 13 fixed bytes + dsi)
    let dcd_payload = 13usize + dsi_len;
    let dcd_len = 2usize + dcd_payload;
    // ES_Descriptor (tag 0x03, 3 fixed bytes + dcd + SLConfigDescriptor 3 bytes)
    let es_payload = 3usize + dcd_len + 3usize;

    let esds = begin_box(out, b"esds");
    put_u32(out, 0); // version + flags

    // ES_Descriptor (tag 0x03)
    out.push(0x03);
    out.push(es_payload as u8);
    put_u16(out, 2); // ES_ID = 2
    out.push(0x00); // flags

    // DecoderConfigDescriptor (tag 0x04)
    out.push(0x04);
    out.push(dcd_payload as u8);
    out.push(0x40); // objectTypeIndication = MPEG-4 Audio (0x40)
    out.push(0x15); // streamType = audio (0x05 << 2) | reserved(1)
    // bufferSizeDB (24-bit)
    out.push(0x00);
    out.push(0x18);
    out.push(0x00);
    put_u32(out, audio.max_bitrate.max(audio.avg_bitrate).max(64_000));
    put_u32(out, audio.avg_bitrate.max(32_000));

    // DecoderSpecificInfo (tag 0x05)
    out.push(0x05);
    out.push(asc.len() as u8);
    out.extend_from_slice(asc);

    // SLConfigDescriptor (tag 0x06)
    out.push(0x06);
    out.push(0x01);
    out.push(0x02); // predefined = MP4

    end_box(out, esds);
}

/// Backward-compatible video-only faststart MP4 muxer.
pub fn mux_avcc_mp4(
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    sps_nal: &[u8],
    pps_nal: &[u8],
    samples: &[EncodedSample],
) -> Vec<u8> {
    mux_av_mp4(width, height, fps_num, fps_den, sps_nal, pps_nal, samples, None)
}

/// Full Audio + Video faststart ISO BMFF `.mp4` muxer with interleaved `mdat` chunks.
pub fn mux_av_mp4(
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    sps_nal: &[u8],
    pps_nal: &[u8],
    video_samples: &[EncodedSample],
    audio: Option<&EncodedAacStream>,
) -> Vec<u8> {
    let v_timescale = fps_num.saturating_mul(1000).max(1000);
    let v_delta = (v_timescale as u64 * fps_den.max(1) as u64 / fps_num.max(1) as u64) as u32;
    let mut sync_indices = Vec::new();
    for (i, s) in video_samples.iter().enumerate() {
        if s.is_sync {
            sync_indices.push((i + 1) as u32);
        }
    }
    if sync_indices.is_empty() && !video_samples.is_empty() {
        sync_indices.push(1);
    }

    let v_slices: Vec<&[u8]> = video_samples.iter().map(|s| s.data.as_slice()).collect();
    mux_av_slices(
        width,
        height,
        v_timescale,
        v_delta,
        sps_nal,
        pps_nal,
        &v_slices,
        &sync_indices,
        audio,
    )
}

/// Core interleaved A/V faststart MP4 muxer working on raw AVCC video packet slices.
#[allow(clippy::too_many_arguments)]
pub fn mux_av_slices(
    width: u32,
    height: u32,
    v_timescale: u32,
    v_sample_delta: u32,
    sps_nal: &[u8],
    pps_nal: &[u8],
    video_samples: &[&[u8]],
    sync_indices: &[u32],
    audio: Option<&EncodedAacStream>,
) -> Vec<u8> {
    let movie_timescale = 1000u32;
    let v_total_dur = v_sample_delta as u64 * video_samples.len() as u64;
    let v_dur_ms = if v_timescale > 0 {
        (v_total_dur * movie_timescale as u64) / v_timescale as u64
    } else {
        0
    };

    let (a_dur_ms, a_total_dur) = if let Some(a) = audio {
        let samples_total = a.frames.len() as u64 * 1024;
        let d_ms = if a.sample_rate > 0 {
            (samples_total * movie_timescale as u64) / a.sample_rate as u64
        } else {
            0
        };
        (d_ms, samples_total)
    } else {
        (0, 0)
    };

    let movie_dur_ms = v_dur_ms.max(a_dur_ms);
    let v_payload: usize = video_samples.iter().map(|s| s.len()).sum();
    let a_payload: usize = audio.map(|a| a.frames.iter().map(|f| f.len()).sum()).unwrap_or(0);
    let mdat_payload_len = v_payload + a_payload;

    let mut out = Vec::with_capacity(
        4096 + video_samples.len() * 16 + audio.map(|a| a.frames.len() * 16).unwrap_or(0) + mdat_payload_len,
    );

    // ftyp box
    let ftyp = begin_box(&mut out, b"ftyp");
    out.extend_from_slice(b"isom");
    put_u32(&mut out, 0x0000_0200);
    out.extend_from_slice(b"isom");
    out.extend_from_slice(b"iso2");
    out.extend_from_slice(b"avc1");
    out.extend_from_slice(b"mp41");
    end_box(&mut out, ftyp);

    let matrix: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
    let v_stco_patch_pos: usize;
    let mut a_stco_patch_pos = 0usize;

    let moov = begin_box(&mut out, b"moov");
    {
        // mvhd
        let mvhd = begin_box(&mut out, b"mvhd");
        put_u32(&mut out, 0);
        put_u32(&mut out, 0);
        put_u32(&mut out, 0);
        put_u32(&mut out, movie_timescale);
        put_u32(&mut out, movie_dur_ms.min(u32::MAX as u64) as u32);
        put_u32(&mut out, 0x0001_0000);
        put_u16(&mut out, 0x0100);
        out.extend_from_slice(&[0u8; 10]);
        for m in matrix {
            put_u32(&mut out, m);
        }
        out.extend_from_slice(&[0u8; 24]);
        put_u32(&mut out, if audio.is_some() { 3 } else { 2 });
        end_box(&mut out, mvhd);

        // Video Track (track_id = 1)
        let trak = begin_box(&mut out, b"trak");
        {
            let tkhd = begin_box(&mut out, b"tkhd");
            put_u32(&mut out, 0x0000_0003);
            put_u32(&mut out, 0);
            put_u32(&mut out, 0);
            put_u32(&mut out, 1);
            put_u32(&mut out, 0);
            put_u32(&mut out, v_dur_ms.min(u32::MAX as u64) as u32);
            put_u64(&mut out, 0);
            put_u16(&mut out, 0);
            put_u16(&mut out, 0);
            put_u16(&mut out, 0);
            put_u16(&mut out, 0);
            for m in matrix {
                put_u32(&mut out, m);
            }
            put_u32(&mut out, width << 16);
            put_u32(&mut out, height << 16);
            end_box(&mut out, tkhd);

            let mdia = begin_box(&mut out, b"mdia");
            {
                let mdhd = begin_box(&mut out, b"mdhd");
                put_u32(&mut out, 0);
                put_u32(&mut out, 0);
                put_u32(&mut out, 0);
                put_u32(&mut out, v_timescale);
                put_u32(&mut out, v_total_dur.min(u32::MAX as u64) as u32);
                put_u16(&mut out, 0x55C4);
                put_u16(&mut out, 0);
                end_box(&mut out, mdhd);

                let hdlr = begin_box(&mut out, b"hdlr");
                put_u32(&mut out, 0);
                put_u32(&mut out, 0);
                out.extend_from_slice(b"vide");
                out.extend_from_slice(&[0u8; 12]);
                out.extend_from_slice(b"VideoHandler\0");
                end_box(&mut out, hdlr);

                let minf = begin_box(&mut out, b"minf");
                {
                    let vmhd = begin_box(&mut out, b"vmhd");
                    put_u32(&mut out, 0x0000_0001);
                    out.extend_from_slice(&[0u8; 8]);
                    end_box(&mut out, vmhd);

                    let dinf = begin_box(&mut out, b"dinf");
                    let dref = begin_box(&mut out, b"dref");
                    put_u32(&mut out, 0);
                    put_u32(&mut out, 1);
                    let url = begin_box(&mut out, b"url ");
                    put_u32(&mut out, 0x0000_0001);
                    end_box(&mut out, url);
                    end_box(&mut out, dref);
                    end_box(&mut out, dinf);

                    let stbl = begin_box(&mut out, b"stbl");
                    {
                        let stsd = begin_box(&mut out, b"stsd");
                        put_u32(&mut out, 0);
                        put_u32(&mut out, 1);
                        let avc1 = begin_box(&mut out, b"avc1");
                        out.extend_from_slice(&[0u8; 6]);
                        put_u16(&mut out, 1);
                        out.extend_from_slice(&[0u8; 16]);
                        put_u16(&mut out, width as u16);
                        put_u16(&mut out, height as u16);
                        put_u32(&mut out, 0x0048_0000);
                        put_u32(&mut out, 0x0048_0000);
                        put_u32(&mut out, 0);
                        put_u16(&mut out, 1);
                        out.extend_from_slice(&[0u8; 32]);
                        put_u16(&mut out, 0x0018);
                        put_u16(&mut out, 0xFFFF);

                        let avcc = begin_box(&mut out, b"avcC");
                        out.push(1);
                        out.push(sps_nal.get(1).copied().unwrap_or(66));
                        out.push(sps_nal.get(2).copied().unwrap_or(0xC0));
                        out.push(sps_nal.get(3).copied().unwrap_or(31));
                        out.push(0xFF);
                        out.push(0xE1);
                        put_u16(&mut out, sps_nal.len() as u16);
                        out.extend_from_slice(sps_nal);
                        out.push(1);
                        put_u16(&mut out, pps_nal.len() as u16);
                        out.extend_from_slice(pps_nal);
                        end_box(&mut out, avcc);

                        let colr = begin_box(&mut out, b"colr");
                        out.extend_from_slice(b"nclx");
                        put_u16(&mut out, 1);
                        put_u16(&mut out, 1);
                        put_u16(&mut out, 1);
                        out.push(0x00);
                        end_box(&mut out, colr);

                        end_box(&mut out, avc1);
                        end_box(&mut out, stsd);

                        let stts = begin_box(&mut out, b"stts");
                        put_u32(&mut out, 0);
                        put_u32(&mut out, 1);
                        put_u32(&mut out, video_samples.len() as u32);
                        put_u32(&mut out, v_sample_delta);
                        end_box(&mut out, stts);

                        let stss = begin_box(&mut out, b"stss");
                        put_u32(&mut out, 0);
                        put_u32(&mut out, sync_indices.len() as u32);
                        for idx in sync_indices {
                            put_u32(&mut out, *idx);
                        }
                        end_box(&mut out, stss);

                        let stsc = begin_box(&mut out, b"stsc");
                        put_u32(&mut out, 0);
                        put_u32(&mut out, 1);
                        put_u32(&mut out, 1);
                        put_u32(&mut out, 1);
                        put_u32(&mut out, 1);
                        end_box(&mut out, stsc);

                        let stsz = begin_box(&mut out, b"stsz");
                        put_u32(&mut out, 0);
                        put_u32(&mut out, 0);
                        put_u32(&mut out, video_samples.len() as u32);
                        for s in video_samples {
                            put_u32(&mut out, s.len() as u32);
                        }
                        end_box(&mut out, stsz);

                        let stco = begin_box(&mut out, b"stco");
                        put_u32(&mut out, 0);
                        put_u32(&mut out, video_samples.len() as u32);
                        v_stco_patch_pos = out.len();
                        for _ in video_samples {
                            put_u32(&mut out, 0);
                        }
                        end_box(&mut out, stco);
                    }
                    end_box(&mut out, stbl);
                }
                end_box(&mut out, minf);
            }
            end_box(&mut out, mdia);
        }
        end_box(&mut out, trak);

        // Optional Audio Track (track_id = 2, AAC-LC `mp4a`)
        if let Some(a) = audio {
            let trak = begin_box(&mut out, b"trak");
            {
                let tkhd = begin_box(&mut out, b"tkhd");
                put_u32(&mut out, 0x0000_0003);
                put_u32(&mut out, 0);
                put_u32(&mut out, 0);
                put_u32(&mut out, 2); // track_id = 2
                put_u32(&mut out, 0);
                put_u32(&mut out, a_dur_ms.min(u32::MAX as u64) as u32);
                put_u64(&mut out, 0);
                put_u16(&mut out, 0);
                put_u16(&mut out, 0);
                put_u16(&mut out, 0x0100); // audio volume 1.0
                put_u16(&mut out, 0);
                for m in matrix {
                    put_u32(&mut out, m);
                }
                put_u32(&mut out, 0);
                put_u32(&mut out, 0);
                end_box(&mut out, tkhd);

                // Edit list skipping AAC priming samples for tight A/V sync
                if a.priming_samples > 0 && a_total_dur > a.priming_samples as u64 {
                    let edts = begin_box(&mut out, b"edts");
                    let elst = begin_box(&mut out, b"elst");
                    put_u32(&mut out, 0);
                    put_u32(&mut out, 1);
                    let seg_dur = ((a_total_dur - a.priming_samples as u64) * movie_timescale as u64)
                        / a.sample_rate.max(1) as u64;
                    put_u32(&mut out, seg_dur.min(u32::MAX as u64) as u32);
                    put_u32(&mut out, a.priming_samples);
                    put_u16(&mut out, 1); // media_rate_integer
                    put_u16(&mut out, 0); // media_rate_fraction
                    end_box(&mut out, elst);
                    end_box(&mut out, edts);
                }

                let mdia = begin_box(&mut out, b"mdia");
                {
                    let mdhd = begin_box(&mut out, b"mdhd");
                    put_u32(&mut out, 0);
                    put_u32(&mut out, 0);
                    put_u32(&mut out, 0);
                    put_u32(&mut out, a.sample_rate);
                    put_u32(&mut out, a_total_dur.min(u32::MAX as u64) as u32);
                    put_u16(&mut out, 0x55C4); // 'und'
                    put_u16(&mut out, 0);
                    end_box(&mut out, mdhd);

                    let hdlr = begin_box(&mut out, b"hdlr");
                    put_u32(&mut out, 0);
                    put_u32(&mut out, 0);
                    out.extend_from_slice(b"soun");
                    out.extend_from_slice(&[0u8; 12]);
                    out.extend_from_slice(b"SoundHandler\0");
                    end_box(&mut out, hdlr);

                    let minf = begin_box(&mut out, b"minf");
                    {
                        let smhd = begin_box(&mut out, b"smhd");
                        put_u32(&mut out, 0);
                        put_u16(&mut out, 0); // balance
                        put_u16(&mut out, 0);
                        end_box(&mut out, smhd);

                        let dinf = begin_box(&mut out, b"dinf");
                        let dref = begin_box(&mut out, b"dref");
                        put_u32(&mut out, 0);
                        put_u32(&mut out, 1);
                        let url = begin_box(&mut out, b"url ");
                        put_u32(&mut out, 0x0000_0001);
                        end_box(&mut out, url);
                        end_box(&mut out, dref);
                        end_box(&mut out, dinf);

                        let stbl = begin_box(&mut out, b"stbl");
                        {
                            let stsd = begin_box(&mut out, b"stsd");
                            put_u32(&mut out, 0);
                            put_u32(&mut out, 1);

                            let mp4a = begin_box(&mut out, b"mp4a");
                            out.extend_from_slice(&[0u8; 6]);
                            put_u16(&mut out, 1); // data_reference_index
                            out.extend_from_slice(&[0u8; 8]); // reserved
                            put_u16(&mut out, a.channels);
                            put_u16(&mut out, 16); // sampleSize
                            put_u32(&mut out, 0); // pre_defined + reserved
                            put_u32(&mut out, a.sample_rate << 16); // fixed 16.16 sample rate

                            write_esds_box(&mut out, a);
                            end_box(&mut out, mp4a);
                            end_box(&mut out, stsd);

                            let stts = begin_box(&mut out, b"stts");
                            put_u32(&mut out, 0);
                            put_u32(&mut out, 1);
                            put_u32(&mut out, a.frames.len() as u32);
                            put_u32(&mut out, 1024); // AAC-LC samples per frame
                            end_box(&mut out, stts);

                            let stsc = begin_box(&mut out, b"stsc");
                            put_u32(&mut out, 0);
                            put_u32(&mut out, 1);
                            put_u32(&mut out, 1);
                            put_u32(&mut out, 1);
                            put_u32(&mut out, 1);
                            end_box(&mut out, stsc);

                            let stsz = begin_box(&mut out, b"stsz");
                            put_u32(&mut out, 0);
                            put_u32(&mut out, 0);
                            put_u32(&mut out, a.frames.len() as u32);
                            for f in &a.frames {
                                put_u32(&mut out, f.len() as u32);
                            }
                            end_box(&mut out, stsz);

                            let stco = begin_box(&mut out, b"stco");
                            put_u32(&mut out, 0);
                            put_u32(&mut out, a.frames.len() as u32);
                            a_stco_patch_pos = out.len();
                            for _ in &a.frames {
                                put_u32(&mut out, 0);
                            }
                            end_box(&mut out, stco);
                        }
                        end_box(&mut out, stbl);
                    }
                    end_box(&mut out, minf);
                }
                end_box(&mut out, mdia);
            }
            end_box(&mut out, trak);
        }
    }
    end_box(&mut out, moov);

    // Interleave video & audio chronologically inside `mdat` (smooth streaming & seeking!)
    let mdat_data_offset = out.len() + 8;
    put_u32(&mut out, (8 + mdat_payload_len) as u32);
    out.extend_from_slice(b"mdat");

    let mut vi = 0usize;
    let mut ai = 0usize;
    let a_len = audio.map(|a| a.frames.len()).unwrap_or(0);
    let mut cursor = mdat_data_offset as u32;

    while vi < video_samples.len() || ai < a_len {
        let take_video = if vi >= video_samples.len() {
            false
        } else if ai >= a_len {
            true
        } else {
            let a_sr = audio.unwrap().sample_rate.max(1) as u128;
            let v_ts_us = vi as u128 * v_sample_delta as u128 * 1_000_000 / v_timescale.max(1) as u128;
            let a_ts_us = ai as u128 * 1024 * 1_000_000 / a_sr;
            v_ts_us <= a_ts_us
        };

        if take_video {
            let off = v_stco_patch_pos + vi * 4;
            out[off..off + 4].copy_from_slice(&cursor.to_be_bytes());
            let pkt = video_samples[vi];
            out.extend_from_slice(pkt);
            cursor = cursor.wrapping_add(pkt.len() as u32);
            vi += 1;
        } else if let Some(a) = audio {
            let off = a_stco_patch_pos + ai * 4;
            out[off..off + 4].copy_from_slice(&cursor.to_be_bytes());
            let pkt = &a.frames[ai];
            out.extend_from_slice(pkt);
            cursor = cursor.wrapping_add(pkt.len() as u32);
            ai += 1;
        }
    }

    out
}

// ---------------------------------------------------------------------------
// Pure-Rust MP4 Video Track Demuxer (for `-c:v copy` audio muxing / replacing!)
// ---------------------------------------------------------------------------

fn read_u32_be(d: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([d[off], d[off + 1], d[off + 2], d[off + 3]])
}

fn read_u16_be(d: &[u8], off: usize) -> u16 {
    u16::from_be_bytes([d[off], d[off + 1]])
}

fn read_u64_be(d: &[u8], off: usize) -> u64 {
    u64::from_be_bytes([
        d[off], d[off + 1], d[off + 2], d[off + 3], d[off + 4], d[off + 5], d[off + 6], d[off + 7],
    ])
}

/// Iterate direct child boxes `(fourcc, payload_slice)` of an ISO BMFF container slice.
fn iter_boxes(data: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        let size32 = read_u32_be(data, pos) as u64;
        let fourcc = [data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]];
        let (hdr, total) = if size32 == 1 {
            if pos + 16 > data.len() {
                break;
            }
            (16usize, read_u64_be(data, pos + 8) as usize)
        } else if size32 == 0 {
            (8usize, data.len() - pos)
        } else {
            (8usize, size32 as usize)
        };
        if total < hdr || pos + total > data.len() {
            break;
        }
        out.push((fourcc, &data[pos + hdr..pos + total]));
        pos += total;
    }
    out
}

fn find_box<'a>(data: &'a [u8], target: &[u8; 4]) -> Option<&'a [u8]> {
    iter_boxes(data).into_iter().find(|(t, _)| t == target).map(|(_, p)| p)
}

/// Extract the H.264 (`avc1`) video track from an existing `.mp4` for zero-reencode audio remuxing.
pub fn extract_avc_video_track(mp4_bytes: &[u8]) -> Result<VideoTrackInfo, String> {
    let moov = find_box(mp4_bytes, b"moov").ok_or_else(|| "MP4 missing moov box".to_string())?;
    for (tag, trak) in iter_boxes(moov) {
        if &tag != b"trak" {
            continue;
        }
        let Some(mdia) = find_box(trak, b"mdia") else { continue };
        let Some(hdlr) = find_box(mdia, b"hdlr") else { continue };
        if hdlr.len() < 12 || &hdlr[8..12] != b"vide" {
            continue;
        }
        let mdhd = find_box(mdia, b"mdhd").ok_or("vide track missing mdhd")?;
        let timescale = if mdhd[0] == 1 {
            read_u32_be(mdhd, 20)
        } else {
            read_u32_be(mdhd, 12)
        };
        let minf = find_box(mdia, b"minf").ok_or("vide track missing minf")?;
        let stbl = find_box(minf, b"stbl").ok_or("vide track missing stbl")?;
        let stsd = find_box(stbl, b"stsd").ok_or("vide track missing stsd")?;
        if stsd.len() < 16 {
            return Err("truncated stsd".into());
        }
        let avc1 = find_box(&stsd[8..], b"avc1").ok_or("video track is not avc1 (H.264)")?;
        if avc1.len() < 78 {
            return Err("truncated avc1 box".into());
        }
        let width = read_u16_be(avc1, 24) as u32;
        let height = read_u16_be(avc1, 26) as u32;
        let avcc = find_box(&avc1[78..], b"avcC").ok_or("avc1 missing avcC")?;
        if avcc.len() < 9 {
            return Err("truncated avcC".into());
        }
        let sps_count = (avcc[5] & 0x1F) as usize;
        if sps_count == 0 {
            return Err("avcC has 0 SPS".into());
        }
        let mut p = 6usize;
        let sps_len = read_u16_be(avcc, p) as usize;
        p += 2;
        let sps_nal = avcc[p..p + sps_len].to_vec();
        p += sps_len;
        let pps_count = avcc[p] as usize;
        p += 1;
        if pps_count == 0 {
            return Err("avcC has 0 PPS".into());
        }
        let pps_len = read_u16_be(avcc, p) as usize;
        p += 2;
        let pps_nal = avcc[p..p + pps_len].to_vec();

        // stts (use first entry delta)
        let stts = find_box(stbl, b"stts").ok_or("missing stts")?;
        let sample_delta = if stts.len() >= 16 {
            read_u32_be(stts, 12)
        } else {
            1000
        };

        // stsz
        let stsz = find_box(stbl, b"stsz").ok_or("missing stsz")?;
        let const_sz = read_u32_be(stsz, 4);
        let sample_count = read_u32_be(stsz, 8) as usize;
        let mut sizes = Vec::with_capacity(sample_count);
        if const_sz != 0 {
            sizes.resize(sample_count, const_sz as usize);
        } else {
            for i in 0..sample_count {
                sizes.push(read_u32_be(stsz, 12 + i * 4) as usize);
            }
        }

        // stco or co64
        let chunk_offsets: Vec<u64> = if let Some(stco) = find_box(stbl, b"stco") {
            let cnt = read_u32_be(stco, 4) as usize;
            (0..cnt).map(|i| read_u32_be(stco, 8 + i * 4) as u64).collect()
        } else if let Some(co64) = find_box(stbl, b"co64") {
            let cnt = read_u32_be(co64, 4) as usize;
            (0..cnt).map(|i| read_u64_be(co64, 8 + i * 8)).collect()
        } else {
            return Err("missing stco/co64".into());
        };

        // stsc (maps chunks -> sample counts)
        let stsc = find_box(stbl, b"stsc").ok_or("missing stsc")?;
        let stsc_cnt = read_u32_be(stsc, 4) as usize;
        let mut stsc_entries = Vec::with_capacity(stsc_cnt);
        for i in 0..stsc_cnt {
            let base = 8 + i * 12;
            stsc_entries.push((read_u32_be(stsc, base) as usize, read_u32_be(stsc, base + 4) as usize));
        }

        // Walk chunks to extract raw sample bytes
        let mut samples = Vec::with_capacity(sample_count);
        let mut si = 0usize;
        for (ci, &coff) in chunk_offsets.iter().enumerate() {
            let chunk_num = ci + 1;
            let mut spc = 1usize;
            for (ei, &(first_chunk, s_per_c)) in stsc_entries.iter().enumerate() {
                if chunk_num >= first_chunk {
                    let next_fc = stsc_entries.get(ei + 1).map(|e| e.0).unwrap_or(usize::MAX);
                    if chunk_num < next_fc {
                        spc = s_per_c;
                        break;
                    }
                }
            }
            let mut pos = coff as usize;
            for _ in 0..spc {
                if si >= sample_count {
                    break;
                }
                let sz = sizes[si];
                if pos + sz > mp4_bytes.len() {
                    return Err("sample offset exceeds MP4 file length".into());
                }
                samples.push(mp4_bytes[pos..pos + sz].to_vec());
                pos += sz;
                si += 1;
            }
        }

        // stss (optional sync samples)
        let sync_indices: Vec<u32> = if let Some(stss) = find_box(stbl, b"stss") {
            let cnt = read_u32_be(stss, 4) as usize;
            (0..cnt).map(|i| read_u32_be(stss, 8 + i * 4)).collect()
        } else {
            vec![1]
        };

        return Ok(VideoTrackInfo {
            width,
            height,
            timescale,
            sample_delta,
            sps_nal,
            pps_nal,
            samples,
            sync_indices,
        });
    }

    Err("MP4 does not contain a video track".into())
}

/// Zero-reencode remux: copy H.264 video packets from an existing `.mp4` and mux a new AAC-LC audio track!
pub fn remux_mp4_with_audio(mp4_bytes: &[u8], audio: &EncodedAacStream) -> Result<Vec<u8>, String> {
    let v = extract_avc_video_track(mp4_bytes)?;
    let refs: Vec<&[u8]> = v.samples.iter().map(|s| s.as_slice()).collect();
    Ok(mux_av_slices(
        v.width,
        v.height,
        v.timescale,
        v.sample_delta,
        &v.sps_nal,
        &v.pps_nal,
        &refs,
        &v.sync_indices,
        Some(audio),
    ))
}
