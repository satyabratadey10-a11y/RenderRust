//! Faststart ISO BMFF (.mp4) muxer for AVCC (H.264) video streams.
//! Compatible with Android 13+ MediaPlayer/ExoPlayer, Chrome, Safari, VLC, and FFmpeg 8.x.

pub struct EncodedSample {
    pub data: Vec<u8>,
    pub is_sync: bool,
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

/// Build a complete faststart MP4 file (ftyp + moov + mdat) in memory.
pub fn mux_avcc_mp4(
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    sps_nal: &[u8],
    pps_nal: &[u8],
    samples: &[EncodedSample],
) -> Vec<u8> {
    let timescale = fps_num.saturating_mul(1000).max(1000);
    let sample_delta = (timescale as u64 * fps_den as u64 / fps_num.max(1) as u64) as u32;
    let total_duration = sample_delta as u64 * samples.len() as u64;
    let mdat_payload_len: usize = samples.iter().map(|s| s.data.len()).sum();

    let mut out = Vec::with_capacity(2048 + samples.len() * 16 + mdat_payload_len);

    // ftyp box (isom, iso2, avc1, mp41)
    let ftyp = begin_box(&mut out, b"ftyp");
    out.extend_from_slice(b"isom");
    put_u32(&mut out, 0x0000_0200);
    out.extend_from_slice(b"isom");
    out.extend_from_slice(b"iso2");
    out.extend_from_slice(b"avc1");
    out.extend_from_slice(b"mp41");
    end_box(&mut out, ftyp);

    // First build moov with dummy chunk offsets, so we know exact mdat payload offset for faststart!
    let moov_start = out.len();
    let stco_patch_pos: usize;
    let mut sync_indices = Vec::new();
    for (i, s) in samples.iter().enumerate() {
        if s.is_sync {
            sync_indices.push((i + 1) as u32);
        }
    }
    if sync_indices.is_empty() && !samples.is_empty() {
        sync_indices.push(1);
    }

    let moov = begin_box(&mut out, b"moov");
    {
        // mvhd (version 0)
        let mvhd = begin_box(&mut out, b"mvhd");
        put_u32(&mut out, 0); // version + flags
        put_u32(&mut out, 0); // creation_time
        put_u32(&mut out, 0); // modification_time
        put_u32(&mut out, timescale);
        put_u32(&mut out, total_duration.min(u32::MAX as u64) as u32);
        put_u32(&mut out, 0x0001_0000); // rate 1.0
        put_u16(&mut out, 0x0100); // volume 1.0
        out.extend_from_slice(&[0u8; 10]); // reserved
        // unity matrix
        let matrix: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
        for m in matrix {
            put_u32(&mut out, m);
        }
        out.extend_from_slice(&[0u8; 24]); // pre_defined
        put_u32(&mut out, 2); // next_track_id
        end_box(&mut out, mvhd);

        // trak
        let trak = begin_box(&mut out, b"trak");
        {
            // tkhd (version 0)
            let tkhd = begin_box(&mut out, b"tkhd");
            put_u32(&mut out, 0x0000_0003); // enabled + in_movie
            put_u32(&mut out, 0); // creation
            put_u32(&mut out, 0); // modification
            put_u32(&mut out, 1); // track_id
            put_u32(&mut out, 0); // reserved
            put_u32(&mut out, total_duration.min(u32::MAX as u64) as u32);
            put_u64(&mut out, 0); // reserved
            put_u16(&mut out, 0); // layer
            put_u16(&mut out, 0); // alternate_group
            put_u16(&mut out, 0); // volume
            put_u16(&mut out, 0); // reserved
            for m in matrix {
                put_u32(&mut out, m);
            }
            put_u32(&mut out, width << 16);
            put_u32(&mut out, height << 16);
            end_box(&mut out, tkhd);

            // mdia
            let mdia = begin_box(&mut out, b"mdia");
            {
                // mdhd
                let mdhd = begin_box(&mut out, b"mdhd");
                put_u32(&mut out, 0); // version + flags
                put_u32(&mut out, 0);
                put_u32(&mut out, 0);
                put_u32(&mut out, timescale);
                put_u32(&mut out, total_duration.min(u32::MAX as u64) as u32);
                put_u16(&mut out, 0x55C4); // language 'und'
                put_u16(&mut out, 0);
                end_box(&mut out, mdhd);

                // hdlr
                let hdlr = begin_box(&mut out, b"hdlr");
                put_u32(&mut out, 0);
                put_u32(&mut out, 0); // pre_defined
                out.extend_from_slice(b"vide");
                out.extend_from_slice(&[0u8; 12]);
                out.extend_from_slice(b"VideoHandler\0");
                end_box(&mut out, hdlr);

                // minf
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
                    put_u32(&mut out, 0x0000_0001); // self-contained
                    end_box(&mut out, url);
                    end_box(&mut out, dref);
                    end_box(&mut out, dinf);

                    let stbl = begin_box(&mut out, b"stbl");
                    {
                        // stsd
                        let stsd = begin_box(&mut out, b"stsd");
                        put_u32(&mut out, 0);
                        put_u32(&mut out, 1);
                        let avc1 = begin_box(&mut out, b"avc1");
                        out.extend_from_slice(&[0u8; 6]); // reserved
                        put_u16(&mut out, 1); // data_reference_index
                        out.extend_from_slice(&[0u8; 16]); // pre_defined + reserved
                        put_u16(&mut out, width as u16);
                        put_u16(&mut out, height as u16);
                        put_u32(&mut out, 0x0048_0000); // horiz res 72 dpi
                        put_u32(&mut out, 0x0048_0000); // vert res 72 dpi
                        put_u32(&mut out, 0); // reserved
                        put_u16(&mut out, 1); // frame_count
                        out.extend_from_slice(&[0u8; 32]); // compressorname
                        put_u16(&mut out, 0x0018); // depth 24
                        put_u16(&mut out, 0xFFFF); // pre_defined -1

                        // avcC
                        let avcc = begin_box(&mut out, b"avcC");
                        out.push(1); // configurationVersion
                        let prof = sps_nal.get(1).copied().unwrap_or(66);
                        let compat = sps_nal.get(2).copied().unwrap_or(0xC0);
                        let level = sps_nal.get(3).copied().unwrap_or(31);
                        out.push(prof);
                        out.push(compat);
                        out.push(level);
                        out.push(0xFF); // 6 reserved 1s + lengthSizeMinusOne=3 (4-byte NAL len)
                        out.push(0xE1); // 3 reserved 1s + numOfSPS=1
                        put_u16(&mut out, sps_nal.len() as u16);
                        out.extend_from_slice(sps_nal);
                        out.push(1); // numOfPPS=1
                        put_u16(&mut out, pps_nal.len() as u16);
                        out.extend_from_slice(pps_nal);
                        end_box(&mut out, avcc);

                        // colr (nclx BT.709 limited range — crisp accurate colors on Android 13+)
                        let colr = begin_box(&mut out, b"colr");
                        out.extend_from_slice(b"nclx");
                        put_u16(&mut out, 1); // BT.709 primaries
                        put_u16(&mut out, 1); // BT.709 transfer
                        put_u16(&mut out, 1); // BT.709 matrix
                        out.push(0x00); // limited range
                        end_box(&mut out, colr);

                        end_box(&mut out, avc1);
                        end_box(&mut out, stsd);

                        // stts (all samples same delta)
                        let stts = begin_box(&mut out, b"stts");
                        put_u32(&mut out, 0);
                        put_u32(&mut out, 1);
                        put_u32(&mut out, samples.len() as u32);
                        put_u32(&mut out, sample_delta);
                        end_box(&mut out, stts);

                        // stss (sync sample / keyframe table)
                        let stss = begin_box(&mut out, b"stss");
                        put_u32(&mut out, 0);
                        put_u32(&mut out, sync_indices.len() as u32);
                        for idx in &sync_indices {
                            put_u32(&mut out, *idx);
                        }
                        end_box(&mut out, stss);

                        // stsc (1 sample per chunk -> simple & universally supported)
                        let stsc = begin_box(&mut out, b"stsc");
                        put_u32(&mut out, 0);
                        put_u32(&mut out, 1);
                        put_u32(&mut out, 1); // first_chunk
                        put_u32(&mut out, 1); // samples_per_chunk
                        put_u32(&mut out, 1); // sample_desc_index
                        end_box(&mut out, stsc);

                        // stsz
                        let stsz = begin_box(&mut out, b"stsz");
                        put_u32(&mut out, 0);
                        put_u32(&mut out, 0); // variable sample size
                        put_u32(&mut out, samples.len() as u32);
                        for s in samples {
                            put_u32(&mut out, s.data.len() as u32);
                        }
                        end_box(&mut out, stsz);

                        // stco (patched below once moov size is known!)
                        let stco = begin_box(&mut out, b"stco");
                        put_u32(&mut out, 0);
                        put_u32(&mut out, samples.len() as u32);
                        stco_patch_pos = out.len();
                        for _ in samples {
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
    end_box(&mut out, moov);

    let _ = moov_start;
    let mdat_pos = out.len();
    // mdat header is 8 bytes (or 16 bytes if >4GB; we use 8-byte standard)
    let mdat_data_offset = mdat_pos + 8;

    // Patch stco chunk offsets in place
    let mut cursor = mdat_data_offset as u32;
    for (i, s) in samples.iter().enumerate() {
        let off = stco_patch_pos + i * 4;
        out[off..off + 4].copy_from_slice(&cursor.to_be_bytes());
        cursor = cursor.wrapping_add(s.data.len() as u32);
    }

    // Write mdat
    put_u32(&mut out, (8 + mdat_payload_len) as u32);
    out.extend_from_slice(b"mdat");
    for s in samples {
        out.extend_from_slice(&s.data);
    }

    out
}
