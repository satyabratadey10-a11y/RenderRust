//! Fast BT.709 RGBA->YUV420p conversion and procedural video frame renderer
//! (simulates Android 13+ video editing / compositing / color grading pipeline).

use crate::h264::Yuv420Frame;

/// Fixed-point BT.709 limited-range RGBA (or RGB) to padded YUV420p conversion.
/// Y  = 16  + ( 47*R + 157*G +  16*B + 128) >> 8
/// Cb = 128 + (-26*R -  87*G + 112*B + 128) >> 8
/// Cr = 128 + (112*R - 102*G -  10*B + 128) >> 8
pub fn rgba_to_yuv420p_bt709(rgba: &[u8], w: usize, h: usize, pw: usize, ph: usize) -> Yuv420Frame {
    let pcw = pw / 2;
    let mut frame = Yuv420Frame::new(pw, ph);

    for r in 0..h {
        let src_row = &rgba[r * w * 4..(r + 1) * w * 4];
        let y_row = &mut frame.y[r * pw..r * pw + w];
        for c in 0..w {
            let p = c * 4;
            let rv = src_row[p] as i32;
            let gv = src_row[p + 1] as i32;
            let bv = src_row[p + 2] as i32;
            y_row[c] = (16 + ((47 * rv + 157 * gv + 16 * bv + 128) >> 8)).clamp(16, 235) as u8;
        }
        if pw > w {
            let last = y_row[w - 1];
            frame.y[r * pw + w..r * pw + pw].fill(last);
        }
    }
    for r in h..ph {
        let src = (h - 1) * pw;
        frame.y.copy_within(src..src + pw, r * pw);
    }

    let cw = w / 2;
    let ch = h / 2;
    for cr in 0..ch {
        let r0 = cr * 2;
        let r1 = r0 + 1;
        let row0 = &rgba[r0 * w * 4..(r0 + 1) * w * 4];
        let row1 = &rgba[r1 * w * 4..(r1 + 1) * w * 4];
        let u_row = &mut frame.u[cr * pcw..cr * pcw + cw];
        let v_row = &mut frame.v[cr * pcw..cr * pcw + cw];
        for cc in 0..cw {
            let p0 = cc * 8;
            let rv = (row0[p0] as i32 + row0[p0 + 4] as i32 + row1[p0] as i32 + row1[p0 + 4] as i32 + 2) >> 2;
            let gv = (row0[p0 + 1] as i32 + row0[p0 + 5] as i32 + row1[p0 + 1] as i32 + row1[p0 + 5] as i32 + 2) >> 2;
            let bv = (row0[p0 + 2] as i32 + row0[p0 + 6] as i32 + row1[p0 + 2] as i32 + row1[p0 + 6] as i32 + 2) >> 2;
            u_row[cc] = (128 + ((-26 * rv - 87 * gv + 112 * bv + 128) >> 8)).clamp(16, 240) as u8;
            v_row[cc] = (128 + ((112 * rv - 102 * gv - 10 * bv + 128) >> 8)).clamp(16, 240) as u8;
        }
        if pcw > cw {
            let lu = u_row[cw - 1];
            let lv = v_row[cw - 1];
            frame.u[cr * pcw + cw..cr * pcw + pcw].fill(lu);
            frame.v[cr * pcw + cw..cr * pcw + pcw].fill(lv);
        }
    }
    let pch = ph / 2;
    for cr in ch..pch {
        let src = (ch - 1) * pcw;
        frame.u.copy_within(src..src + pcw, cr * pcw);
        frame.v.copy_within(src..src + pcw, cr * pcw);
    }

    frame
}

/// Render a rich, deterministic synthetic video frame directly in YUV420p (gradient sky,
/// moving geometric card, crisp checkerboard strip, animated color bars, subtle grain).
/// Used for both apples-to-apples test clip generation and end-to-end rendering benchmarks.
pub fn render_scene_yuv420p(frame_idx: usize, w: usize, h: usize, pw: usize, ph: usize) -> Yuv420Frame {
    let mut frame = Yuv420Frame::new(pw, ph);
    let t = frame_idx as i32;

    // Moving card coordinates
    let card_w = (w / 4) as i32;
    let card_h = (h / 3) as i32;
    let max_x = (w as i32 - card_w).max(1);
    let max_y = (h as i32 - card_h).max(1);
    let card_x = ((t * 11 + 40) % max_x) as usize;
    let card_y = ((t * 7 + 60) % max_y) as usize;

    let cw = w / 2;
    let ch = h / 2;
    let pcw = pw / 2;
    let bar_h = h / 8;

    // Luma plane
    for r in 0..h {
        let y_row = &mut frame.y[r * pw..r * pw + w];
        let in_bar = r >= h - bar_h;
        let in_card_y = r >= card_y && r < card_y + card_h as usize;
        let grad_y = (r * 140 / h.max(1)) as i32;
        let wave_y = ((r as i32 + t * 4) & 31) - 16;

        for c in 0..w {
            let val: i32;
            if in_bar {
                // SMPTE-like animated color bars at bottom
                let bar = ((c + (t as usize * 6)) * 7 / w.max(1)) % 7;
                val = match bar {
                    0 => 220,
                    1 => 195,
                    2 => 165,
                    3 => 135,
                    4 => 105,
                    5 => 75,
                    _ => 42,
                };
            } else if in_card_y && c >= card_x && c < card_x + card_w as usize {
                // Sharp crisp geometric card with internal diagonal & checkerboard edge
                let lx = c - card_x;
                let ly = r - card_y;
                if lx < 4 || ly < 4 || lx + 4 >= card_w as usize || ly + 4 >= card_h as usize {
                    val = 235;
                } else if ((lx / 16) + (ly / 16)) & 1 == 0 {
                    val = 190 - (lx * 40 / card_w.max(1) as usize) as i32;
                } else {
                    val = 70 + (ly * 50 / card_h.max(1) as usize) as i32;
                }
            } else {
                // Smooth gradient + subtle diagonal motion band
                let grad_x = (c * 80 / w.max(1)) as i32;
                let stripe = if ((c as i32 - r as i32 + t * 5) & 63) < 12 { 18 } else { 0 };
                let grain = ((((c as u32).wrapping_mul(1103515245)
                    ^ (r as u32).wrapping_mul(2654435761)
                    ^ (t as u32).wrapping_mul(1597334677)) >> 28) as i32) - 8;
                val = 28 + grad_y + (grad_x >> 1) + (wave_y >> 2) + stripe + (grain >> 1);
            }
            y_row[c] = val.clamp(16, 235) as u8;
        }
        if pw > w {
            let last = y_row[w - 1];
            frame.y[r * pw + w..r * pw + pw].fill(last);
        }
    }
    for r in h..ph {
        let src = (h - 1) * pw;
        frame.y.copy_within(src..src + pw, r * pw);
    }

    // Chroma planes (Cb/Cr)
    for cr in 0..ch {
        let r = cr * 2;
        let u_row = &mut frame.u[cr * pcw..cr * pcw + cw];
        let v_row = &mut frame.v[cr * pcw..cr * pcw + cw];
        let in_bar = r >= h - bar_h;
        let in_card_y = r >= card_y && r < card_y + card_h as usize;

        for cc in 0..cw {
            let c = cc * 2;
            let (u, v): (i32, i32) = if in_bar {
                let bar = ((c + (t as usize * 6)) * 7 / w.max(1)) % 7;
                match bar {
                    0 => (128, 128),
                    1 => (44, 142),
                    2 => (156, 44),
                    3 => (72, 58),
                    4 => (184, 198),
                    5 => (100, 212),
                    _ => (212, 114),
                }
            } else if in_card_y && c >= card_x && c < card_x + card_w as usize {
                let lx = (c - card_x) as i32;
                (170 - (lx * 60 / card_w.max(1)), 96 + (lx * 70 / card_w.max(1)))
            } else {
                let u0 = 96 + ((c as i32 + t * 2) % 96) / 2;
                let v0 = 104 + ((r as i32 + t * 3) % 96) / 2;
                (u0, v0)
            };
            u_row[cc] = u.clamp(16, 240) as u8;
            v_row[cc] = v.clamp(16, 240) as u8;
        }
        if pcw > cw {
            let lu = u_row[cw - 1];
            let lv = v_row[cw - 1];
            frame.u[cr * pcw + cw..cr * pcw + pcw].fill(lu);
            frame.v[cr * pcw + cw..cr * pcw + pcw].fill(lv);
        }
    }
    let pch = ph / 2;
    for cr in ch..pch {
        let src = (ch - 1) * pcw;
        frame.u.copy_within(src..src + pcw, cr * pcw);
        frame.v.copy_within(src..src + pcw, cr * pcw);
    }

    frame
}

/// Write tightly-packed raw YUV420p frame to a byte vector.
pub fn write_packed_yuv420p(frame: &Yuv420Frame, w: usize, h: usize, pw: usize, out: &mut Vec<u8>) {
    let cw = w / 2;
    let ch = h / 2;
    let pcw = pw / 2;
    for r in 0..h {
        out.extend_from_slice(&frame.y[r * pw..r * pw + w]);
    }
    for r in 0..ch {
        out.extend_from_slice(&frame.u[r * pcw..r * pcw + cw]);
    }
    for r in 0..ch {
        out.extend_from_slice(&frame.v[r * pcw..r * pcw + cw]);
    }
}

/// Render a procedural RGBA frame buffer (for RGBA->YUV420p+encode end-to-end benchmarks).
pub fn render_scene_rgba(frame_idx: usize, w: usize, h: usize, rgba: &mut [u8]) {
    let t = frame_idx as i32;
    let card_w = (w / 4) as i32;
    let card_h = (h / 3) as i32;
    let max_x = (w as i32 - card_w).max(1);
    let max_y = (h as i32 - card_h).max(1);
    let card_x = ((t * 11 + 40) % max_x) as usize;
    let card_y = ((t * 7 + 60) % max_y) as usize;

    for r in 0..h {
        let row = &mut rgba[r * w * 4..(r + 1) * w * 4];
        let in_card_y = r >= card_y && r < card_y + card_h as usize;
        let g_base = (r * 190 / h.max(1)) as i32;
        for c in 0..w {
            let p = c * 4;
            if in_card_y && c >= card_x && c < card_x + card_w as usize {
                let lx = c - card_x;
                let ly = r - card_y;
                if ((lx / 16) + (ly / 16)) & 1 == 0 {
                    row[p] = 240;
                    row[p + 1] = (140 + (lx * 80 / card_w.max(1) as usize)) as u8;
                    row[p + 2] = 60;
                } else {
                    row[p] = 40;
                    row[p + 1] = 190;
                    row[p + 2] = (170 + (ly * 70 / card_h.max(1) as usize)) as u8;
                }
            } else {
                let r_base = ((c as i32 + t * 4) * 200 / w.max(1) as i32) & 255;
                let b_base = (255 - g_base + ((t * 3) & 63)).clamp(0, 255);
                row[p] = r_base.clamp(0, 255) as u8;
                row[p + 1] = g_base.clamp(0, 255) as u8;
                row[p + 2] = b_base as u8;
            }
            row[p + 3] = 255;
        }
    }
}
