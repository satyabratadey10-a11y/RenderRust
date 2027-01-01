//! Fast, drift-free, multi-threaded GOP-parallel pure-Rust H.264 (AVC Constrained Baseline) encoder.
//! Supports I_16x16 (DC/V/H/Plane), P_Skip, P_L0_16x16 (diamond ME), and I_PCM (lossless).

use crate::bitstream::BitWriter;
use crate::cavlc::write_cavlc_block;
use crate::mp4::EncodedSample;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// Maximum speed: fast DC/V/H intra, zero/small-radius ME, P_Skip early exit.
    Ultrafast,
    /// Fast balanced mode: 4-mode intra, diamond ME radius 4.
    Fast,
    /// Higher quality / compression: 4-mode intra, diamond ME radius 8.
    Quality,
    /// Bit-exact lossless via I_PCM macroblocks (infinite PSNR, 1.0 SSIM).
    Lossless,
}

#[derive(Clone, Copy, Debug)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub qp: u8,
    pub gop_size: usize,
    pub threads: usize,
    pub preset: Preset,
}

impl EncoderConfig {
    pub fn new(width: u32, height: u32, fps_num: u32, fps_den: u32) -> Self {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        Self {
            width,
            height,
            fps_num,
            fps_den,
            qp: 20,
            gop_size: 15,
            threads,
            preset: Preset::Fast,
        }
    }
}

pub struct Yuv420Frame {
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

impl Yuv420Frame {
    pub fn new(padded_w: usize, padded_h: usize) -> Self {
        let luma = padded_w * padded_h;
        let chroma = (padded_w / 2) * (padded_h / 2);
        Self {
            y: vec![16u8; luma],
            u: vec![128u8; chroma],
            v: vec![128u8; chroma],
        }
    }

    /// Construct a padded YUV420p frame from tightly-packed source planes (edge-replicated padding).
    pub fn from_packed(
        src_y: &[u8],
        src_u: &[u8],
        src_v: &[u8],
        w: usize,
        h: usize,
        pw: usize,
        ph: usize,
    ) -> Self {
        let cw = w / 2;
        let ch = h / 2;
        let pcw = pw / 2;
        let pch = ph / 2;

        let mut y = vec![0u8; pw * ph];
        for r in 0..h {
            y[r * pw..r * pw + w].copy_from_slice(&src_y[r * w..r * w + w]);
            if pw > w {
                let last = src_y[r * w + w - 1];
                y[r * pw + w..r * pw + pw].fill(last);
            }
        }
        for r in h..ph {
            let src_row = (h - 1) * pw;
            y.copy_within(src_row..src_row + pw, r * pw);
        }

        let mut u = vec![0u8; pcw * pch];
        let mut v = vec![0u8; pcw * pch];
        for r in 0..ch {
            u[r * pcw..r * pcw + cw].copy_from_slice(&src_u[r * cw..r * cw + cw]);
            v[r * pcw..r * pcw + cw].copy_from_slice(&src_v[r * cw..r * cw + cw]);
            if pcw > cw {
                let lu = src_u[r * cw + cw - 1];
                let lv = src_v[r * cw + cw - 1];
                u[r * pcw + cw..r * pcw + pcw].fill(lu);
                v[r * pcw + cw..r * pcw + pcw].fill(lv);
            }
        }
        for r in ch..pch {
            let src_row = (ch - 1) * pcw;
            u.copy_within(src_row..src_row + pcw, r * pcw);
            v.copy_within(src_row..src_row + pcw, r * pcw);
        }

        Self { y, u, v }
    }
}

// H.264 standard 4x4 zig-zag scan order
const ZIGZAG4: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];

// 4x4 sub-block top-left offsets (x, y) within a 16x16 MB in H.264 8x8-hierarchical scan order
const BLK_XY: [(usize, usize); 16] = [
    (0, 0), (4, 0), (0, 4), (4, 4),
    (8, 0), (12, 0), (8, 4), (12, 4),
    (0, 8), (4, 8), (0, 12), (4, 12),
    (8, 8), (12, 8), (8, 12), (12, 12),
];

// Maps 4x4 block index (0..16) to (bx, by) in 4x4 grid (0..4, 0..4)
const BLK_GRID: [(usize, usize); 16] = [
    (0, 0), (1, 0), (0, 1), (1, 1),
    (2, 0), (3, 0), (2, 1), (3, 1),
    (0, 2), (1, 2), (0, 3), (1, 3),
    (2, 2), (3, 2), (2, 3), (3, 3),
];

// Maps (by*4 + bx) -> H.264 block index (0..16)
const GRID_TO_BLK: [usize; 16] = [
    0, 1, 4, 5,
    2, 3, 6, 7,
    8, 9, 12, 13,
    10, 11, 14, 15,
];

// H.264 standard quantization MF[qp % 6][row_type] (pos: 0=even, 1=odd, 2=mixed)
const QUANT_MF: [[i32; 3]; 6] = [
    [13107, 5243, 8066],
    [11916, 4660, 7490],
    [10082, 4194, 6554],
    [9362, 3647, 5825],
    [8192, 3355, 5243],
    [7282, 2893, 4559],
];

// H.264 standard dequantization V[qp % 6][row_type]
const DEQUANT_V: [[i32; 3]; 6] = [
    [10, 16, 13],
    [11, 18, 14],
    [13, 20, 16],
    [14, 23, 18],
    [16, 25, 20],
    [18, 29, 23],
];

// Index into QUANT_MF / DEQUANT_V for a 4x4 raster position (0..16)
const POS_TYPE: [usize; 16] = [
    0, 2, 0, 2,
    2, 1, 2, 1,
    0, 2, 0, 2,
    2, 1, 2, 1,
];

// H.264 Table 9-4: coded_block_pattern (cbp 0..48) -> codeNum for Inter macroblocks
const CBP_INTER_CODENUM: [u32; 48] = [
    0, 16, 1, 2, 4, 8, 32, 3, 5, 10, 12, 15, 47, 7, 11, 13,
    14, 6, 9, 31, 35, 37, 42, 44, 33, 34, 36, 40, 39, 43, 45, 46,
    17, 18, 20, 24, 19, 21, 26, 28, 23, 27, 29, 30, 22, 25, 38, 41,
];

#[inline]
fn build_cbp_inter_map() -> [u32; 48] {
    let mut map = [0u32; 48];
    for (code_num, &cbp) in CBP_INTER_CODENUM.iter().enumerate() {
        map[cbp as usize] = code_num as u32;
    }
    map
}

#[inline]
fn pick_level_idc(mb_w: u32, mb_h: u32, fps: u32) -> u8 {
    let mb_count = mb_w * mb_h;
    let mb_per_sec = mb_count * fps;
    if mb_count <= 1620 && mb_per_sec <= 40500 {
        30
    } else if mb_count <= 3600 && mb_per_sec <= 108000 {
        31
    } else if mb_count <= 8192 && mb_per_sec <= 245760 {
        40
    } else if mb_count <= 8704 && mb_per_sec <= 522240 {
        42
    } else {
        51
    }
}

pub fn build_sps_nal(cfg: &EncoderConfig) -> Vec<u8> {
    let mb_w = (cfg.width + 15) / 16;
    let mb_h = (cfg.height + 15) / 16;
    let pw = mb_w * 16;
    let ph = mb_h * 16;
    let fps = (cfg.fps_num / cfg.fps_den.max(1)).max(1);
    let level_idc = pick_level_idc(mb_w, mb_h, fps);

    let mut bw = BitWriter::with_capacity(64);
    bw.write_bits(66, 8); // profile_idc: Baseline
    bw.write_bits(0xC0, 8); // constraint_set0=1, constraint_set1=1 (Constrained Baseline)
    bw.write_bits(level_idc as u32, 8);
    bw.write_ue(0); // seq_parameter_set_id
    bw.write_ue(0); // log2_max_frame_num_minus4 (max_frame_num = 16)
    bw.write_ue(2); // pic_order_cnt_type = 2
    bw.write_ue(1); // max_num_ref_frames = 1
    bw.write_bit(0); // gaps_in_frame_num_value_allowed_flag
    bw.write_ue(mb_w - 1);
    bw.write_ue(mb_h - 1);
    bw.write_bit(1); // frame_mbs_only_flag
    bw.write_bit(1); // direct_8x8_inference_flag

    if pw != cfg.width || ph != cfg.height {
        bw.write_bit(1); // frame_cropping_flag
        bw.write_ue(0);
        bw.write_ue((pw - cfg.width) / 2);
        bw.write_ue(0);
        bw.write_ue((ph - cfg.height) / 2);
    } else {
        bw.write_bit(0);
    }

    // VUI parameters for accurate BT.709 color & timing on Android 13+
    bw.write_bit(1); // vui_parameters_present_flag
    bw.write_bit(0); // aspect_ratio_info_present_flag
    bw.write_bit(0); // overscan_info_present_flag
    bw.write_bit(1); // video_signal_type_present_flag
    bw.write_bits(5, 3); // video_format = unspecified
    bw.write_bit(0); // video_full_range_flag = limited (BT.709 studio)
    bw.write_bit(1); // colour_description_present_flag
    bw.write_bits(1, 8); // colour_primaries = BT.709
    bw.write_bits(1, 8); // transfer_characteristics = BT.709
    bw.write_bits(1, 8); // matrix_coefficients = BT.709
    bw.write_bit(0); // chroma_loc_info_present_flag
    bw.write_bit(1); // timing_info_present_flag
    bw.write_bits(cfg.fps_den.max(1), 32); // num_units_in_tick
    bw.write_bits(cfg.fps_num.saturating_mul(2), 32); // time_scale
    bw.write_bit(1); // fixed_frame_rate_flag
    bw.write_bit(0); // nal_hrd_parameters_present_flag
    bw.write_bit(0); // vcl_hrd_parameters_present_flag
    bw.write_bit(0); // pic_struct_present_flag
    bw.write_bit(0); // bitstream_restriction_flag

    bw.write_rbsp_trailing();
    BitWriter::build_raw_nal(0x67, &bw.bytes)
}

pub fn build_pps_nal() -> Vec<u8> {
    let mut bw = BitWriter::with_capacity(16);
    bw.write_ue(0); // pic_parameter_set_id
    bw.write_ue(0); // seq_parameter_set_id
    bw.write_bit(0); // entropy_coding_mode_flag = CAVLC
    bw.write_bit(0); // bottom_field_pic_order_in_frame_present_flag
    bw.write_ue(0); // num_slice_groups_minus1
    bw.write_ue(0); // num_ref_idx_l0_default_active_minus1
    bw.write_ue(0); // num_ref_idx_l1_default_active_minus1
    bw.write_bit(0); // weighted_pred_flag
    bw.write_bits(0, 2); // weighted_bipred_idc
    bw.write_se(0); // pic_init_qp_minus26
    bw.write_se(0); // pic_init_qs_minus26
    bw.write_se(0); // chroma_qp_index_offset
    bw.write_bit(1); // deblocking_filter_control_present_flag
    bw.write_bit(0); // constrained_intra_pred_flag
    bw.write_bit(0); // redundant_pic_cnt_present_flag
    bw.write_rbsp_trailing();
    BitWriter::build_raw_nal(0x68, &bw.bytes)
}

#[inline]
fn clip_u8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// Forward 4x4 H.264 integer core DCT transform.
#[inline]
fn fdct4x4(inp: &[i32; 16], out: &mut [i32; 16]) {
    let mut tmp = [0i32; 16];
    // Horizontal
    for i in 0..4 {
        let r = i * 4;
        let s03 = inp[r] + inp[r + 3];
        let d03 = inp[r] - inp[r + 3];
        let s12 = inp[r + 1] + inp[r + 2];
        let d12 = inp[r + 1] - inp[r + 2];
        tmp[r] = s03 + s12;
        tmp[r + 1] = (d03 << 1) + d12;
        tmp[r + 2] = s03 - s12;
        tmp[r + 3] = d03 - (d12 << 1);
    }
    // Vertical
    for j in 0..4 {
        let s03 = tmp[j] + tmp[12 + j];
        let d03 = tmp[j] - tmp[12 + j];
        let s12 = tmp[4 + j] + tmp[8 + j];
        let d12 = tmp[4 + j] - tmp[8 + j];
        out[j] = s03 + s12;
        out[4 + j] = (d03 << 1) + d12;
        out[8 + j] = s03 - s12;
        out[12 + j] = d03 - (d12 << 1);
    }
}

/// Inverse 4x4 H.264 integer core DCT transform (adds rounding +32 and shifts >> 6).
#[inline]
fn idct4x4(inp: &[i32; 16], out: &mut [i32; 16]) {
    let mut tmp = [0i32; 16];
    // Horizontal
    for i in 0..4 {
        let r = i * 4;
        let z0 = inp[r] + inp[r + 2];
        let z1 = inp[r] - inp[r + 2];
        let z2 = (inp[r + 1] >> 1) - inp[r + 3];
        let z3 = inp[r + 1] + (inp[r + 3] >> 1);
        tmp[r] = z0 + z3;
        tmp[r + 1] = z1 + z2;
        tmp[r + 2] = z1 - z2;
        tmp[r + 3] = z0 - z3;
    }
    // Vertical
    for j in 0..4 {
        let z0 = tmp[j] + tmp[8 + j];
        let z1 = tmp[j] - tmp[8 + j];
        let z2 = (tmp[4 + j] >> 1) - tmp[12 + j];
        let z3 = tmp[4 + j] + (tmp[12 + j] >> 1);
        out[j] = (z0 + z3 + 32) >> 6;
        out[4 + j] = (z1 + z2 + 32) >> 6;
        out[8 + j] = (z1 - z2 + 32) >> 6;
        out[12 + j] = (z0 - z3 + 32) >> 6;
    }
}

/// Forward 4x4 Hadamard transform for I_16x16 luma DC.
#[inline]
fn fhadamard4x4(inp: &[i32; 16], out: &mut [i32; 16]) {
    let mut tmp = [0i32; 16];
    for i in 0..4 {
        let r = i * 4;
        let s03 = inp[r] + inp[r + 3];
        let d03 = inp[r] - inp[r + 3];
        let s12 = inp[r + 1] + inp[r + 2];
        let d12 = inp[r + 1] - inp[r + 2];
        tmp[r] = s03 + s12;
        tmp[r + 1] = d03 + d12;
        tmp[r + 2] = s03 - s12;
        tmp[r + 3] = d03 - d12;
    }
    for j in 0..4 {
        let s03 = tmp[j] + tmp[12 + j];
        let d03 = tmp[j] - tmp[12 + j];
        let s12 = tmp[4 + j] + tmp[8 + j];
        let d12 = tmp[4 + j] - tmp[8 + j];
        out[j] = (s03 + s12) >> 1;
        out[4 + j] = (d03 + d12) >> 1;
        out[8 + j] = (s03 - s12) >> 1;
        out[12 + j] = (d03 - d12) >> 1;
    }
}

/// Inverse 4x4 Hadamard transform for I_16x16 luma DC.
#[inline]
fn ihadamard4x4_exact(inp: &[i32; 16], out: &mut [i32; 16]) {
    let mut tmp = [0i32; 16];
    for i in 0..4 {
        let r = i * 4;
        let s02 = inp[r] + inp[r + 2];
        let d02 = inp[r] - inp[r + 2];
        let s13 = inp[r + 1] + inp[r + 3];
        let d13 = inp[r + 1] - inp[r + 3];
        tmp[r] = s02 + s13;
        tmp[r + 1] = d02 + d13;
        tmp[r + 2] = d02 - d13;
        tmp[r + 3] = s02 - s13;
    }
    for j in 0..4 {
        let s02 = tmp[j] + tmp[8 + j];
        let d02 = tmp[j] - tmp[8 + j];
        let s13 = tmp[4 + j] + tmp[12 + j];
        let d13 = tmp[4 + j] - tmp[12 + j];
        out[j] = s02 + s13;
        out[4 + j] = d02 + d13;
        out[8 + j] = d02 - d13;
        out[12 + j] = s02 - s13;
    }
}

#[inline]
fn fhadamard2x2(inp: &[i32; 4], out: &mut [i32; 4]) {
    let s01 = inp[0] + inp[1];
    let d01 = inp[0] - inp[1];
    let s23 = inp[2] + inp[3];
    let d23 = inp[2] - inp[3];
    out[0] = s01 + s23;
    out[1] = d01 + d23;
    out[2] = s01 - s23;
    out[3] = d01 - d23;
}

/// Forward Intra 16x16 prediction modes: 0=Vert, 1=Horiz, 2=DC, 3=Plane.
fn predict_intra16(
    plane: &[u8],
    stride: usize,
    x0: usize,
    y0: usize,
    size: usize,
    mode: u8,
    pred: &mut [u8],
) {
    let avail_t = y0 > 0;
    let avail_l = x0 > 0;
    let top_row = if avail_t { (y0 - 1) * stride + x0 } else { 0 };

    match mode {
        0 => {
            // Vertical
            let src = &plane[top_row..top_row + size];
            for r in 0..size {
                pred[r * size..r * size + size].copy_from_slice(src);
            }
        }
        1 => {
            // Horizontal
            for r in 0..size {
                let lv = plane[(y0 + r) * stride + x0 - 1];
                pred[r * size..r * size + size].fill(lv);
            }
        }
        2 => {
            if size == 8 {
                // Exact H.264 Section 8.3.4.1: Chroma DC predicts each 4x4 sub-block independently!
                let sum_t0: u32 = if avail_t {
                    (0..4).map(|i| plane[top_row + i] as u32).sum()
                } else {
                    0
                };
                let sum_t1: u32 = if avail_t {
                    (4..8).map(|i| plane[top_row + i] as u32).sum()
                } else {
                    0
                };
                let sum_l0: u32 = if avail_l {
                    (0..4).map(|i| plane[(y0 + i) * stride + x0 - 1] as u32).sum()
                } else {
                    0
                };
                let sum_l1: u32 = if avail_l {
                    (4..8).map(|i| plane[(y0 + i) * stride + x0 - 1] as u32).sum()
                } else {
                    0
                };

                let (dc00, dc10, dc01, dc11): (u8, u8, u8, u8) = if avail_t && avail_l {
                    (
                        ((sum_t0 + sum_l0 + 4) >> 3) as u8,
                        ((sum_t1 + 2) >> 2) as u8,
                        ((sum_l1 + 2) >> 2) as u8,
                        ((sum_t1 + sum_l1 + 4) >> 3) as u8,
                    )
                } else if avail_t {
                    let a = ((sum_t0 + 2) >> 2) as u8;
                    let b = ((sum_t1 + 2) >> 2) as u8;
                    (a, b, a, b)
                } else if avail_l {
                    let a = ((sum_l0 + 2) >> 2) as u8;
                    let b = ((sum_l1 + 2) >> 2) as u8;
                    (a, a, b, b)
                } else {
                    (128, 128, 128, 128)
                };

                for r in 0..4 {
                    pred[r * 8..r * 8 + 4].fill(dc00);
                    pred[r * 8 + 4..r * 8 + 8].fill(dc10);
                }
                for r in 4..8 {
                    pred[r * 8..r * 8 + 4].fill(dc01);
                    pred[r * 8 + 4..r * 8 + 8].fill(dc11);
                }
            } else {
                // Luma I_16x16 DC (single value for full 16x16)
                let dc: u8 = if avail_t && avail_l {
                    let mut sum = 16u32;
                    for i in 0..16 {
                        sum += plane[top_row + i] as u32 + plane[(y0 + i) * stride + x0 - 1] as u32;
                    }
                    (sum >> 5) as u8
                } else if avail_t {
                    let mut sum = 8u32;
                    for i in 0..16 {
                        sum += plane[top_row + i] as u32;
                    }
                    (sum >> 4) as u8
                } else if avail_l {
                    let mut sum = 8u32;
                    for i in 0..16 {
                        sum += plane[(y0 + i) * stride + x0 - 1] as u32;
                    }
                    (sum >> 4) as u8
                } else {
                    128
                };
                pred[..size * size].fill(dc);
            }
        }
        _ => {
            // Plane (exact H.264 Section 8.3.3.4 / 8.3.4.4)
            let half = size / 2;
            let mut h_acc = 0i32;
            let mut v_acc = 0i32;
            for i in 0..half {
                let k = i + 1;
                let tr = plane[top_row + half + i] as i32;
                let tl = if half - 1 >= k {
                    plane[top_row + (half - 1 - k)] as i32
                } else {
                    plane[(y0 - 1) * stride + x0 - 1] as i32
                };
                h_acc += (k as i32) * (tr - tl);

                let bl = plane[(y0 + half + i) * stride + x0 - 1] as i32;
                let ul = if half - 1 >= k {
                    plane[(y0 + half - 1 - k) * stride + x0 - 1] as i32
                } else {
                    plane[(y0 - 1) * stride + x0 - 1] as i32
                };
                v_acc += (k as i32) * (bl - ul);
            }
            let a = 16
                * (plane[top_row + size - 1] as i32
                    + plane[(y0 + size - 1) * stride + x0 - 1] as i32);
            let (b, c) = if size == 16 {
                ((5 * h_acc + 32) >> 6, (5 * v_acc + 32) >> 6)
            } else {
                ((17 * h_acc + 16) >> 5, (17 * v_acc + 16) >> 5)
            };
            let half_i = half as i32;
            for r in 0..size {
                for col in 0..size {
                    let val = (a + b * (col as i32 - half_i + 1) + c * (r as i32 - half_i + 1) + 16) >> 5;
                    pred[r * size + col] = clip_u8(val);
                }
            }
        }
    }
}

#[inline]
fn sad_block(src: &[u8], sstride: usize, sx: usize, sy: usize, pred: &[u8], size: usize) -> u32 {
    let mut sad = 0u32;
    for r in 0..size {
        let srow = &src[(sy + r) * sstride + sx..];
        let prow = &pred[r * size..];
        for c in 0..size {
            sad += (srow[c] as i32 - prow[c] as i32).unsigned_abs();
        }
    }
    sad
}

#[inline]
fn sad_ref(
    src: &[u8],
    sstride: usize,
    sx: usize,
    sy: usize,
    ref_p: &[u8],
    rx: i32,
    ry: i32,
    w: i32,
    h: i32,
    size: usize,
) -> u32 {
    if rx >= 0 && ry >= 0 && rx + size as i32 <= w && ry + size as i32 <= h {
        let ux = rx as usize;
        let uy = ry as usize;
        let mut sad = 0u32;
        if size == 16 {
            for r in 0..16 {
                let srow = &src[(sy + r) * sstride + sx..(sy + r) * sstride + sx + 16];
                let rrow = &ref_p[(uy + r) * sstride + ux..(uy + r) * sstride + ux + 16];
                let mut rs = 0u32;
                for c in 0..16 {
                    rs += (srow[c] as i32 - rrow[c] as i32).unsigned_abs();
                }
                sad += rs;
            }
            return sad;
        }
        for r in 0..size {
            let srow = &src[(sy + r) * sstride + sx..(sy + r) * sstride + sx + size];
            let rrow = &ref_p[(uy + r) * sstride + ux..(uy + r) * sstride + ux + size];
            for c in 0..size {
                sad += (srow[c] as i32 - rrow[c] as i32).unsigned_abs();
            }
        }
        return sad;
    }
    let mut sad = 0u32;
    for r in 0..size {
        let py = (ry + r as i32).clamp(0, h - 1) as usize;
        let srow = &src[(sy + r) * sstride + sx..];
        let rrow = &ref_p[py * sstride..];
        for c in 0..size {
            let px = (rx + c as i32).clamp(0, w - 1) as usize;
            sad += (srow[c] as i32 - rrow[px] as i32).unsigned_abs();
        }
    }
    sad
}

#[inline]
fn copy_ref_block(
    ref_p: &[u8],
    stride: usize,
    rx: i32,
    ry: i32,
    w: i32,
    h: i32,
    size: usize,
    dst: &mut [u8],
) {
    if rx >= 0 && ry >= 0 && rx + size as i32 <= w && ry + size as i32 <= h {
        let ux = rx as usize;
        let uy = ry as usize;
        for r in 0..size {
            dst[r * size..r * size + size]
                .copy_from_slice(&ref_p[(uy + r) * stride + ux..(uy + r) * stride + ux + size]);
        }
    } else {
        for r in 0..size {
            let py = (ry + r as i32).clamp(0, h - 1) as usize;
            for c in 0..size {
                let px = (rx + c as i32).clamp(0, w - 1) as usize;
                dst[r * size + c] = ref_p[py * stride + px];
            }
        }
    }
}

/// Choose best Intra prediction mode and fill `pred`.
/// Note: H.264 chroma mode order is 0=DC, 1=Horiz, 2=Vert, 3=Plane!
fn choose_intra_mode(
    src: &[u8],
    recon: &[u8],
    stride: usize,
    x0: usize,
    y0: usize,
    size: usize,
    is_chroma: bool,
    preset: Preset,
    pred_out: &mut [u8],
) -> u8 {
    let avail_t = y0 > 0;
    let avail_l = x0 > 0;
    let mut best_mode = 2u8; // DC in luma numbering
    let mut best_sad = u32::MAX;
    let mut tmp = [0u8; 256];

    let max_modes = if preset == Preset::Ultrafast {
        &[2u8, 0, 1][..]
    } else {
        &[2u8, 0, 1, 3][..]
    };

    for &m in max_modes {
        if m == 0 && !avail_t {
            continue;
        }
        if m == 1 && !avail_l {
            continue;
        }
        if m == 3 && (!avail_t || !avail_l) {
            continue;
        }
        predict_intra16(recon, stride, x0, y0, size, m, &mut tmp[..size * size]);
        let sad = sad_block(src, stride, x0, y0, &tmp[..size * size], size);
        if sad < best_sad {
            best_sad = sad;
            best_mode = m;
            pred_out[..size * size].copy_from_slice(&tmp[..size * size]);
        }
    }

    if is_chroma {
        // Map luma numbering (0=V, 1=H, 2=DC, 3=P) -> chroma numbering (0=DC, 1=H, 2=V, 3=P)
        match best_mode {
            2 => 0,
            1 => 1,
            0 => 2,
            _ => 3,
        }
    } else {
        best_mode
    }
}

#[inline]
fn median3(a: i16, b: i16, c: i16) -> i16 {
    a.max(b).min(a.min(b).max(c))
}

#[inline]
fn quantize_coef(val: i32, mf: i32, f: i32, qbits: u32) -> i32 {
    if val >= 0 {
        (val * mf + f) >> qbits
    } else {
        -(((-val) * mf + f) >> qbits)
    }
}

#[inline]
fn qp_chroma_from_luma(qp: u8) -> u8 {
    // H.264 Table 8-15 for chroma_qp_index_offset = 0
    const TABLE: [u8; 52] = [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19,
        20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 29, 30, 31, 32, 32, 33, 34, 34,
        35, 35, 36, 36, 37, 37, 37, 38, 38, 38, 39, 39, 39, 39,
    ];
    TABLE[qp.min(51) as usize]
}

/// Reusable per-worker encoder state (zero heap allocation inside frame/MB loops!).
struct GopEncoder {
    pw: usize,
    ph: usize,
    pcw: usize,
    pch: usize,
    mb_w: usize,
    mb_h: usize,
    recon: Yuv420Frame,
    ref_frame: Yuv420Frame,
    nz_y: Vec<u8>,   // [mb_h * 4][mb_w * 4]
    nz_u: Vec<u8>,   // [mb_h * 2][mb_w * 2]
    nz_v: Vec<u8>,   // [mb_h * 2][mb_w * 2]
    mv_x: Vec<i16>,  // [mb_h * mb_w] in quarter-pel (always multiples of 4 here)
    mv_y: Vec<i16>,
    mb_ref: Vec<i8>,
    bw: BitWriter,
    cbp_map: [u32; 48],
}

impl GopEncoder {
    fn new(pw: usize, ph: usize) -> Self {
        let mb_w = pw / 16;
        let mb_h = ph / 16;
        let mb_count = mb_w * mb_h;
        Self {
            pw,
            ph,
            pcw: pw / 2,
            pch: ph / 2,
            mb_w,
            mb_h,
            recon: Yuv420Frame::new(pw, ph),
            ref_frame: Yuv420Frame::new(pw, ph),
            nz_y: vec![0u8; mb_count * 16],
            nz_u: vec![0u8; mb_count * 4],
            nz_v: vec![0u8; mb_count * 4],
            mv_x: vec![0i16; mb_count],
            mv_y: vec![0i16; mb_count],
            mb_ref: vec![-1i8; mb_count],
            bw: BitWriter::with_capacity(pw * ph / 2 + 4096),
            cbp_map: build_cbp_inter_map(),
        }
    }

    #[inline]
    fn get_nc_luma(&self, mb_x: usize, mb_y: usize, blk: usize) -> i32 {
        let (bx, by) = BLK_GRID[blk];
        let gx = mb_x * 4 + bx;
        let gy = mb_y * 4 + by;
        let stride = self.mb_w * 4;
        let avail_l = gx > 0;
        let avail_t = gy > 0;
        if avail_l && avail_t {
            let nl = self.nz_y[gy * stride + gx - 1] as i32;
            let nt = self.nz_y[(gy - 1) * stride + gx] as i32;
            (nl + nt + 1) >> 1
        } else if avail_l {
            self.nz_y[gy * stride + gx - 1] as i32
        } else if avail_t {
            self.nz_y[(gy - 1) * stride + gx] as i32
        } else {
            0
        }
    }

    #[inline]
    fn get_nc_chroma(&self, nz: &[u8], mb_x: usize, mb_y: usize, cb: usize) -> i32 {
        let gx = mb_x * 2 + (cb & 1);
        let gy = mb_y * 2 + (cb >> 1);
        let stride = self.mb_w * 2;
        let avail_l = gx > 0;
        let avail_t = gy > 0;
        if avail_l && avail_t {
            (nz[gy * stride + gx - 1] as i32 + nz[(gy - 1) * stride + gx] as i32 + 1) >> 1
        } else if avail_l {
            nz[gy * stride + gx - 1] as i32
        } else if avail_t {
            nz[(gy - 1) * stride + gx] as i32
        } else {
            0
        }
    }

    #[inline]
    fn set_nz_luma(&mut self, mb_x: usize, mb_y: usize, blk: usize, v: u8) {
        let (bx, by) = BLK_GRID[blk];
        let stride = self.mb_w * 4;
        self.nz_y[(mb_y * 4 + by) * stride + mb_x * 4 + bx] = v;
    }

    #[inline]
    fn set_nz_chroma_u(&mut self, mb_x: usize, mb_y: usize, cb: usize, v: u8) {
        let stride = self.mb_w * 2;
        self.nz_u[(mb_y * 2 + (cb >> 1)) * stride + mb_x * 2 + (cb & 1)] = v;
    }

    #[inline]
    fn set_nz_chroma_v(&mut self, mb_x: usize, mb_y: usize, cb: usize, v: u8) {
        let stride = self.mb_w * 2;
        self.nz_v[(mb_y * 2 + (cb >> 1)) * stride + mb_x * 2 + (cb & 1)] = v;
    }

    #[inline]
    fn predict_mvp(&self, mb_x: usize, mb_y: usize) -> (i16, i16) {
        let w = self.mb_w;
        let has_a = mb_x > 0;
        let has_b = mb_y > 0;
        let has_c = mb_y > 0 && mb_x + 1 < w;
        let has_d = mb_y > 0 && mb_x > 0;

        let idx_a = if has_a { Some(mb_y * w + mb_x - 1) } else { None };
        let idx_b = if has_b { Some((mb_y - 1) * w + mb_x) } else { None };
        let idx_c = if has_c {
            Some((mb_y - 1) * w + mb_x + 1)
        } else if has_d {
            Some((mb_y - 1) * w + mb_x - 1)
        } else {
            None
        };

        let ra = idx_a.map(|i| self.mb_ref[i]).unwrap_or(-1);
        let rb = idx_b.map(|i| self.mb_ref[i]).unwrap_or(-1);
        let rc = idx_c.map(|i| self.mb_ref[i]).unwrap_or(-1);

        let (ax, ay) = idx_a.filter(|&i| self.mb_ref[i] == 0).map(|i| (self.mv_x[i], self.mv_y[i])).unwrap_or((0, 0));
        let (bx, by) = idx_b.filter(|&i| self.mb_ref[i] == 0).map(|i| (self.mv_x[i], self.mv_y[i])).unwrap_or((0, 0));
        let (cx, cy) = idx_c.filter(|&i| self.mb_ref[i] == 0).map(|i| (self.mv_x[i], self.mv_y[i])).unwrap_or((0, 0));

        // H.264 8.4.1.3.1: if B and C are unavailable (out of picture) and A is available, use A.
        if has_a && !has_b && !has_c && !has_d {
            return (ax, ay);
        }

        // If exactly one neighbor has ref_idx == 0, return that neighbor's MV directly!
        let n_match = (ra == 0) as u8 + (rb == 0) as u8 + (rc == 0) as u8;
        if n_match == 1 {
            if ra == 0 {
                return (ax, ay);
            } else if rb == 0 {
                return (bx, by);
            } else {
                return (cx, cy);
            }
        }

        (median3(ax, bx, cx), median3(ay, by, cy))
    }

    #[inline]
    fn predict_mv_skip(&self, mb_x: usize, mb_y: usize) -> (i16, i16) {
        if mb_x == 0 || mb_y == 0 {
            return (0, 0);
        }
        let w = self.mb_w;
        let ia = mb_y * w + mb_x - 1;
        let ib = (mb_y - 1) * w + mb_x;
        if (self.mb_ref[ia] == 0 && self.mv_x[ia] == 0 && self.mv_y[ia] == 0)
            || (self.mb_ref[ib] == 0 && self.mv_x[ib] == 0 && self.mv_y[ib] == 0)
        {
            return (0, 0);
        }
        self.predict_mvp(mb_x, mb_y)
    }

    fn write_ipcm_mb(&mut self, src: &Yuv420Frame, mb_x: usize, mb_y: usize, is_p_slice: bool) {
        let x0 = mb_x * 16;
        let y0 = mb_y * 16;
        let cx0 = mb_x * 8;
        let cy0 = mb_y * 8;

        // mb_type = 25 (I-slice) or 30 (P-slice)
        self.bw.write_ue(if is_p_slice { 30 } else { 25 });
        self.bw.align_zero();

        for r in 0..16 {
            let row = (y0 + r) * self.pw + x0;
            self.bw.write_raw_bytes(&src.y[row..row + 16]);
            self.recon.y[row..row + 16].copy_from_slice(&src.y[row..row + 16]);
        }
        for r in 0..8 {
            let row = (cy0 + r) * self.pcw + cx0;
            self.bw.write_raw_bytes(&src.u[row..row + 8]);
            self.recon.u[row..row + 8].copy_from_slice(&src.u[row..row + 8]);
        }
        for r in 0..8 {
            let row = (cy0 + r) * self.pcw + cx0;
            self.bw.write_raw_bytes(&src.v[row..row + 8]);
            self.recon.v[row..row + 8].copy_from_slice(&src.v[row..row + 8]);
        }

        // H.264 spec: nC for I_PCM blocks is 16
        for b in 0..16 {
            self.set_nz_luma(mb_x, mb_y, b, 16);
        }
        for c in 0..4 {
            self.set_nz_chroma_u(mb_x, mb_y, c, 16);
            self.set_nz_chroma_v(mb_x, mb_y, c, 16);
        }
        let mb_idx = mb_y * self.mb_w + mb_x;
        self.mv_x[mb_idx] = 0;
        self.mv_y[mb_idx] = 0;
    }

    fn write_intra16_mb(
        &mut self,
        src: &Yuv420Frame,
        mb_x: usize,
        mb_y: usize,
        qp: u8,
        preset: Preset,
        is_p_slice: bool,
    ) {
        let x0 = mb_x * 16;
        let y0 = mb_y * 16;
        let cx0 = mb_x * 8;
        let cy0 = mb_y * 8;

        let mut pred_y = [0u8; 256];
        let mut pred_u = [0u8; 64];
        let mut pred_v = [0u8; 64];

        let luma_mode = choose_intra_mode(
            &src.y,
            &self.recon.y,
            self.pw,
            x0,
            y0,
            16,
            false,
            preset,
            &mut pred_y,
        );
        let chroma_mode = choose_intra_mode(
            &src.u,
            &self.recon.u,
            self.pcw,
            cx0,
            cy0,
            8,
            true,
            preset,
            &mut pred_u,
        );
        // Apply same chroma_mode to Cr (H.264 uses single intra_chroma_pred_mode for both Cb and Cr)
        let chroma_luma_dir = match chroma_mode {
            0 => 2,
            1 => 1,
            2 => 0,
            _ => 3,
        };
        predict_intra16(
            &self.recon.v,
            self.pcw,
            cx0,
            cy0,
            8,
            chroma_luma_dir,
            &mut pred_v,
        );

        let qp_div = (qp / 6) as u32;
        let qp_mod = (qp % 6) as usize;
        let qbits = 15 + qp_div;
        let bias = (1i32 << qbits) / 3;

        let qpc = qp_chroma_from_luma(qp);
        let qpc_div = (qpc / 6) as u32;
        let qpc_mod = (qpc % 6) as usize;
        let qbitsc = 15 + qpc_div;
        let biasc = (1i32 << qbitsc) / 3;

        // Forward DCT + quantize luma 16 blocks
        let mut luma_dc_raw = [0i32; 16];
        let mut luma_ac_q = [[0i32; 15]; 16];
        let mut has_luma_ac = false;
        let mut luma_ac_dq = [[0i32; 16]; 16];

        for blk in 0..16 {
            let (ox, oy) = BLK_XY[blk];
            let (bx, by) = BLK_GRID[blk];
            let mut res = [0i32; 16];
            for r in 0..4 {
                let sy = (y0 + oy + r) * self.pw + x0 + ox;
                let pr = (oy + r) * 16 + ox;
                for c in 0..4 {
                    res[r * 4 + c] = src.y[sy + c] as i32 - pred_y[pr + c] as i32;
                }
            }
            let mut tr = [0i32; 16];
            fdct4x4(&res, &mut tr);
            // Store DC in raster (by*4 + bx) order for 4x4 Hadamard!
            luma_dc_raw[by * 4 + bx] = tr[0];

            for k in 1..16 {
                let pos = ZIGZAG4[k];
                let q = quantize_coef(tr[pos], QUANT_MF[qp_mod][POS_TYPE[pos]], bias, qbits);
                luma_ac_q[blk][k - 1] = q;
                if q != 0 {
                    has_luma_ac = true;
                    luma_ac_dq[blk][pos] = (q * DEQUANT_V[qp_mod][POS_TYPE[pos]]) << qp_div;
                }
            }
        }

        // Luma DC Hadamard + quant + dequant + inverse Hadamard
        let mut luma_dc_h = [0i32; 16];
        fhadamard4x4(&luma_dc_raw, &mut luma_dc_h);
        let mut luma_dc_zz = [0i32; 16];
        let mut luma_dc_qh = [0i32; 16];
        let qbits_dc = qbits + 1;
        let bias_dc = (1i32 << qbits_dc) / 3;
        let mf_dc = QUANT_MF[qp_mod][0];
        for k in 0..16 {
            let pos = ZIGZAG4[k];
            let q = quantize_coef(luma_dc_h[pos], mf_dc, bias_dc, qbits_dc);
            luma_dc_zz[k] = q;
            luma_dc_qh[pos] = q;
        }
        let mut luma_dc_ih = [0i32; 16];
        ihadamard4x4_exact(&luma_dc_qh, &mut luma_dc_ih);
        let v_dc = DEQUANT_V[qp_mod][0];
        for blk in 0..16 {
            let (bx, by) = BLK_GRID[blk];
            let c = luma_dc_ih[by * 4 + bx];
            let d = if qp >= 36 {
                (c * v_dc) << (qp_div - 2)
            } else {
                // (c * v_dc * 16 + (1 << (5 - qp_div))) >> (6 - qp_div)
                let sh = 6 - qp_div;
                (c * (v_dc << 4) + (1i32 << (sh - 1))) >> sh
            };
            luma_ac_dq[blk][0] = d;
        }

        // Reconstruct luma into self.recon.y
        for blk in 0..16 {
            let (ox, oy) = BLK_XY[blk];
            let mut irec = [0i32; 16];
            idct4x4(&luma_ac_dq[blk], &mut irec);
            for r in 0..4 {
                let dy = (y0 + oy + r) * self.pw + x0 + ox;
                let pr = (oy + r) * 16 + ox;
                for c in 0..4 {
                    self.recon.y[dy + c] = clip_u8(pred_y[pr + c] as i32 + irec[r * 4 + c]);
                }
            }
        }

        // Chroma helper for Cb/Cr
        let (cb_dc_q, cb_ac_q, cb_has_dc, cb_has_ac) = self.transform_chroma_intra(
            &src.u, &pred_u, cx0, cy0, qpc_mod, qpc_div, qbitsc, biasc, true,
        );
        let (cr_dc_q, cr_ac_q, cr_has_dc, cr_has_ac) = self.transform_chroma_intra(
            &src.v, &pred_v, cx0, cy0, qpc_mod, qpc_div, qbitsc, biasc, false,
        );

        let has_chroma_dc = cb_has_dc || cr_has_dc;
        let has_chroma_ac = cb_has_ac || cr_has_ac;
        let cbp_chroma: u32 = if has_chroma_ac {
            2
        } else if has_chroma_dc {
            1
        } else {
            0
        };
        let cbp_luma_flag: u32 = if has_luma_ac { 12 } else { 0 };
        let mb_type = (if is_p_slice { 5 } else { 0 }) + 1 + luma_mode as u32 + 4 * cbp_chroma + cbp_luma_flag;

        self.bw.write_ue(mb_type);
        self.bw.write_ue(chroma_mode as u32);
        self.bw.write_se(0); // mb_qp_delta

        // Luma DC (4x4, maxNumCoeff=16, nC from block 0)
        let nc0 = self.get_nc_luma(mb_x, mb_y, 0);
        write_cavlc_block(&mut self.bw, &luma_dc_zz, 16, nc0);

        // Luma AC (16 blocks x 15 coeffs)
        if has_luma_ac {
            for blk in 0..16 {
                let nc = self.get_nc_luma(mb_x, mb_y, blk);
                let nz = write_cavlc_block(&mut self.bw, &luma_ac_q[blk], 15, nc);
                self.set_nz_luma(mb_x, mb_y, blk, nz);
            }
        } else {
            for blk in 0..16 {
                self.set_nz_luma(mb_x, mb_y, blk, 0);
            }
        }

        // Chroma DC (Cb then Cr)
        if cbp_chroma >= 1 {
            write_cavlc_block(&mut self.bw, &cb_dc_q, 4, -1);
            write_cavlc_block(&mut self.bw, &cr_dc_q, 4, -1);
        }

        // Chroma AC (Cb 4 blocks, then Cr 4 blocks)
        if cbp_chroma == 2 {
            for cb in 0..4 {
                let nc = self.get_nc_chroma(&self.nz_u, mb_x, mb_y, cb);
                let nz = write_cavlc_block(&mut self.bw, &cb_ac_q[cb], 15, nc);
                self.set_nz_chroma_u(mb_x, mb_y, cb, nz);
            }
            for cb in 0..4 {
                let nc = self.get_nc_chroma(&self.nz_v, mb_x, mb_y, cb);
                let nz = write_cavlc_block(&mut self.bw, &cr_ac_q[cb], 15, nc);
                self.set_nz_chroma_v(mb_x, mb_y, cb, nz);
            }
        } else {
            for cb in 0..4 {
                self.set_nz_chroma_u(mb_x, mb_y, cb, 0);
                self.set_nz_chroma_v(mb_x, mb_y, cb, 0);
            }
        }

        let mb_idx = mb_y * self.mb_w + mb_x;
        self.mv_x[mb_idx] = 0;
        self.mv_y[mb_idx] = 0;
    }

    #[allow(clippy::too_many_arguments)]
    fn transform_chroma_intra(
        &mut self,
        src_plane: &[u8],
        pred: &[u8; 64],
        cx0: usize,
        cy0: usize,
        qpc_mod: usize,
        qpc_div: u32,
        qbitsc: u32,
        biasc: i32,
        is_u: bool,
    ) -> ([i32; 4], [[i32; 15]; 4], bool, bool) {
        let mut dc_raw = [0i32; 4];
        let mut ac_q = [[0i32; 15]; 4];
        let mut ac_dq = [[0i32; 16]; 4];
        let mut has_ac = false;

        for cb in 0..4 {
            let ox = (cb & 1) * 4;
            let oy = (cb >> 1) * 4;
            let mut res = [0i32; 16];
            for r in 0..4 {
                let sy = (cy0 + oy + r) * self.pcw + cx0 + ox;
                let pr = (oy + r) * 8 + ox;
                for c in 0..4 {
                    res[r * 4 + c] = src_plane[sy + c] as i32 - pred[pr + c] as i32;
                }
            }
            let mut tr = [0i32; 16];
            fdct4x4(&res, &mut tr);
            dc_raw[cb] = tr[0];

            for k in 1..16 {
                let pos = ZIGZAG4[k];
                let q = quantize_coef(tr[pos], QUANT_MF[qpc_mod][POS_TYPE[pos]], biasc, qbitsc);
                ac_q[cb][k - 1] = q;
                if q != 0 {
                    has_ac = true;
                    ac_dq[cb][pos] = (q * DEQUANT_V[qpc_mod][POS_TYPE[pos]]) << qpc_div;
                }
            }
        }

        let mut dc_h = [0i32; 4];
        fhadamard2x2(&dc_raw, &mut dc_h);
        let mut dc_q = [0i32; 4];
        let mut has_dc = false;
        let qbits_cdc = qbitsc + 1;
        let bias_cdc = (1i32 << qbits_cdc) / 3;
        let mf_dc = QUANT_MF[qpc_mod][0];
        for k in 0..4 {
            let q = quantize_coef(dc_h[k], mf_dc, bias_cdc, qbits_cdc);
            dc_q[k] = q;
            if q != 0 {
                has_dc = true;
            }
        }
        let mut dc_ih = [0i32; 4];
        fhadamard2x2(&dc_q, &mut dc_ih);
        let v_dc = DEQUANT_V[qpc_mod][0];
        let dst = if is_u {
            &mut self.recon.u
        } else {
            &mut self.recon.v
        };
        for cb in 0..4 {
            let d = (dc_ih[cb] * (v_dc << 4) * (1i32 << qpc_div)) >> 5;
            ac_dq[cb][0] = d;
            let ox = (cb & 1) * 4;
            let oy = (cb >> 1) * 4;
            let mut irec = [0i32; 16];
            idct4x4(&ac_dq[cb], &mut irec);
            for r in 0..4 {
                let dy = (cy0 + oy + r) * self.pcw + cx0 + ox;
                let pr = (oy + r) * 8 + ox;
                for c in 0..4 {
                    dst[dy + c] = clip_u8(pred[pr + c] as i32 + irec[r * 4 + c]);
                }
            }
        }

        (dc_q, ac_q, has_dc, has_ac)
    }

    fn search_mv(&self, src: &Yuv420Frame, mb_x: usize, mb_y: usize, preset: Preset) -> (i32, i32, u32) {
        let x0 = (mb_x * 16) as i32;
        let y0 = (mb_y * 16) as i32;
        let w = self.pw as i32;
        let h = self.ph as i32;

        let (mvpx_q, mvpy_q) = self.predict_mvp(mb_x, mb_y);
        let mut best_x = 0i32;
        let mut best_y = 0i32;
        let mut best_sad = sad_ref(&src.y, self.pw, x0 as usize, y0 as usize, &self.ref_frame.y, x0, y0, w, h, 16);

        // Fast exit for static/near-static regions!
        let early_sad = if preset == Preset::Ultrafast { 320 } else { 128 };
        if best_sad <= early_sad {
            return (0, 0, best_sad);
        }

        // Check even-aligned predicted MV candidate
        let px = ((mvpx_q as i32) / 4) & !1;
        let py = ((mvpy_q as i32) / 4) & !1;
        if px != 0 || py != 0 {
            let s = sad_ref(&src.y, self.pw, x0 as usize, y0 as usize, &self.ref_frame.y, x0 + px, y0 + py, w, h, 16);
            if s < best_sad {
                best_sad = s;
                best_x = px;
                best_y = py;
                if best_sad <= early_sad {
                    return (best_x, best_y, best_sad);
                }
            }
        }

        let max_steps = match preset {
            Preset::Ultrafast => 1,
            Preset::Fast => 3,
            Preset::Quality => 6,
            Preset::Lossless => 0,
        };
        let range = match preset {
            Preset::Ultrafast => 4,
            Preset::Fast => 8,
            Preset::Quality => 16,
            Preset::Lossless => 0,
        };

        // Even-pel Diamond Search (matches chroma integer alignment with zero wasted ±1 checks)
        let dirs: [(i32, i32); 4] = [(0, -2), (0, 2), (-2, 0), (2, 0)];
        for _ in 0..max_steps {
            let cx = best_x;
            let cy = best_y;
            let mut improved = false;
            for &(dx, dy) in &dirs {
                let nx = cx + dx;
                let ny = cy + dy;
                if nx.abs() > range || ny.abs() > range {
                    continue;
                }
                let s = sad_ref(&src.y, self.pw, x0 as usize, y0 as usize, &self.ref_frame.y, x0 + nx, y0 + ny, w, h, 16);
                if s + 8 < best_sad {
                    best_sad = s;
                    best_x = nx;
                    best_y = ny;
                    improved = true;
                }
            }
            if !improved || best_sad <= early_sad {
                break;
            }
        }

        (best_x, best_y, best_sad)
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_inter_mb(
        &mut self,
        src: &Yuv420Frame,
        mb_x: usize,
        mb_y: usize,
        mv_x: i32,
        mv_y: i32,
        qp: u8,
        skip_run: &mut u32,
    ) {
        let x0 = mb_x * 16;
        let y0 = mb_y * 16;
        let cx0 = mb_x * 8;
        let cy0 = mb_y * 8;

        let mut pred_y = [0u8; 256];
        let mut pred_u = [0u8; 64];
        let mut pred_v = [0u8; 64];

        copy_ref_block(
            &self.ref_frame.y, self.pw, x0 as i32 + mv_x, y0 as i32 + mv_y,
            self.pw as i32, self.ph as i32, 16, &mut pred_y,
        );
        // Chroma MV is half of luma MV (here integer-pel luma -> half-pel chroma truncated cleanly if even;
        // use exact integer-pel aligned chroma MV so zero subpel filter mismatch!).
        let cmv_x = mv_x >> 1;
        let cmv_y = mv_y >> 1;
        copy_ref_block(
            &self.ref_frame.u, self.pcw, cx0 as i32 + cmv_x, cy0 as i32 + cmv_y,
            self.pcw as i32, self.pch as i32, 8, &mut pred_u,
        );
        copy_ref_block(
            &self.ref_frame.v, self.pcw, cx0 as i32 + cmv_x, cy0 as i32 + cmv_y,
            self.pcw as i32, self.pch as i32, 8, &mut pred_v,
        );

        let qp_div = (qp / 6) as u32;
        let qp_mod = (qp % 6) as usize;
        let qbits = 15 + qp_div;
        let bias = (1i32 << qbits) / 6;

        let qpc = qp_chroma_from_luma(qp);
        let qpc_div = (qpc / 6) as u32;
        let qpc_mod = (qpc % 6) as usize;
        let qbitsc = 15 + qpc_div;
        let biasc = (1i32 << qbitsc) / 6;

        // Transform & quantize 16 luma 4x4 blocks (all 16 coeffs, NO Hadamard for Inter!)
        let mut luma_q = [[0i32; 16]; 16];
        let mut luma_dq = [[0i32; 16]; 16];
        let mut luma_nz = [false; 16];
        let mut cbp_luma = 0u8;

        for blk in 0..16 {
            let (ox, oy) = BLK_XY[blk];
            let mut res = [0i32; 16];
            for r in 0..4 {
                let sy = (y0 + oy + r) * self.pw + x0 + ox;
                let pr = (oy + r) * 16 + ox;
                for c in 0..4 {
                    res[r * 4 + c] = src.y[sy + c] as i32 - pred_y[pr + c] as i32;
                }
            }
            let mut tr = [0i32; 16];
            fdct4x4(&res, &mut tr);
            let mut any = false;
            for k in 0..16 {
                let pos = ZIGZAG4[k];
                let q = quantize_coef(tr[pos], QUANT_MF[qp_mod][POS_TYPE[pos]], bias, qbits);
                luma_q[blk][k] = q;
                if q != 0 {
                    any = true;
                    luma_dq[blk][pos] = (q * DEQUANT_V[qp_mod][POS_TYPE[pos]]) << qp_div;
                }
            }
            if any {
                luma_nz[blk] = true;
                cbp_luma |= 1 << (blk >> 2);
            }
        }

        // Chroma Cb/Cr
        let (cb_dc_q, cb_ac_q, cb_dq, cb_has_dc, cb_has_ac) =
            self.transform_chroma_inter(&src.u, &pred_u, cx0, cy0, qpc_mod, qpc_div, qbitsc, biasc);
        let (cr_dc_q, cr_ac_q, cr_dq, cr_has_dc, cr_has_ac) =
            self.transform_chroma_inter(&src.v, &pred_v, cx0, cy0, qpc_mod, qpc_div, qbitsc, biasc);

        let cbp_chroma: u8 = if cb_has_ac || cr_has_ac {
            2
        } else if cb_has_dc || cr_has_dc {
            1
        } else {
            0
        };
        let cbp = cbp_luma | (cbp_chroma << 4);

        let (sk_x, sk_y) = self.predict_mv_skip(mb_x, mb_y);
        let mv_xq = (mv_x * 4) as i16;
        let mv_yq = (mv_y * 4) as i16;

        // Check exact P_Skip condition!
        if cbp == 0 && mv_xq == sk_x && mv_yq == sk_y {
            *skip_run += 1;
            // Reconstruct exact predicted pixels
            for r in 0..16 {
                let dy = (y0 + r) * self.pw + x0;
                self.recon.y[dy..dy + 16].copy_from_slice(&pred_y[r * 16..r * 16 + 16]);
            }
            for r in 0..8 {
                let dy = (cy0 + r) * self.pcw + cx0;
                self.recon.u[dy..dy + 8].copy_from_slice(&pred_u[r * 8..r * 8 + 8]);
                self.recon.v[dy..dy + 8].copy_from_slice(&pred_v[r * 8..r * 8 + 8]);
            }
            for blk in 0..16 {
                self.set_nz_luma(mb_x, mb_y, blk, 0);
            }
            for cb in 0..4 {
                self.set_nz_chroma_u(mb_x, mb_y, cb, 0);
                self.set_nz_chroma_v(mb_x, mb_y, cb, 0);
            }
            let mb_idx = mb_y * self.mb_w + mb_x;
            self.mv_x[mb_idx] = sk_x;
            self.mv_y[mb_idx] = sk_y;
            self.mb_ref[mb_idx] = 0;
            return;
        }

        // Flush pending P_Skip run
        self.bw.write_ue(*skip_run);
        *skip_run = 0;

        // Write P_L0_16x16 (mb_type = 0)
        self.bw.write_ue(0);
        let (mvpx, mvpy) = self.predict_mvp(mb_x, mb_y);
        self.bw.write_se((mv_xq - mvpx) as i32);
        self.bw.write_se((mv_yq - mvpy) as i32);

        self.bw.write_ue(self.cbp_map[cbp as usize]);
        if cbp != 0 {
            self.bw.write_se(0); // mb_qp_delta
        }

        // Luma blocks (4x4, maxNumCoeff=16)
        for blk in 0..16 {
            let group = blk >> 2;
            if (cbp_luma & (1 << group)) != 0 {
                let nc = self.get_nc_luma(mb_x, mb_y, blk);
                let nz = write_cavlc_block(&mut self.bw, &luma_q[blk], 16, nc);
                self.set_nz_luma(mb_x, mb_y, blk, nz);
            } else {
                self.set_nz_luma(mb_x, mb_y, blk, 0);
            }
        }

        // Chroma DC & AC
        if cbp_chroma >= 1 {
            write_cavlc_block(&mut self.bw, &cb_dc_q, 4, -1);
            write_cavlc_block(&mut self.bw, &cr_dc_q, 4, -1);
        }
        if cbp_chroma == 2 {
            for cb in 0..4 {
                let nc = self.get_nc_chroma(&self.nz_u, mb_x, mb_y, cb);
                let nz = write_cavlc_block(&mut self.bw, &cb_ac_q[cb], 15, nc);
                self.set_nz_chroma_u(mb_x, mb_y, cb, nz);
            }
            for cb in 0..4 {
                let nc = self.get_nc_chroma(&self.nz_v, mb_x, mb_y, cb);
                let nz = write_cavlc_block(&mut self.bw, &cr_ac_q[cb], 15, nc);
                self.set_nz_chroma_v(mb_x, mb_y, cb, nz);
            }
        } else {
            for cb in 0..4 {
                self.set_nz_chroma_u(mb_x, mb_y, cb, 0);
                self.set_nz_chroma_v(mb_x, mb_y, cb, 0);
            }
        }

        // Reconstruct luma
        for blk in 0..16 {
            let (ox, oy) = BLK_XY[blk];
            if luma_nz[blk] {
                let mut irec = [0i32; 16];
                idct4x4(&luma_dq[blk], &mut irec);
                for r in 0..4 {
                    let dy = (y0 + oy + r) * self.pw + x0 + ox;
                    let pr = (oy + r) * 16 + ox;
                    for c in 0..4 {
                        self.recon.y[dy + c] = clip_u8(pred_y[pr + c] as i32 + irec[r * 4 + c]);
                    }
                }
            } else {
                for r in 0..4 {
                    let dy = (y0 + oy + r) * self.pw + x0 + ox;
                    let pr = (oy + r) * 16 + ox;
                    self.recon.y[dy..dy + 4].copy_from_slice(&pred_y[pr..pr + 4]);
                }
            }
        }

        // Reconstruct chroma Cb / Cr
        for cb in 0..4 {
            let ox = (cb & 1) * 4;
            let oy = (cb >> 1) * 4;
            let mut irec_u = [0i32; 16];
            let mut irec_v = [0i32; 16];
            idct4x4(&cb_dq[cb], &mut irec_u);
            idct4x4(&cr_dq[cb], &mut irec_v);
            for r in 0..4 {
                let dy = (cy0 + oy + r) * self.pcw + cx0 + ox;
                let pr = (oy + r) * 8 + ox;
                for c in 0..4 {
                    self.recon.u[dy + c] = clip_u8(pred_u[pr + c] as i32 + irec_u[r * 4 + c]);
                    self.recon.v[dy + c] = clip_u8(pred_v[pr + c] as i32 + irec_v[r * 4 + c]);
                }
            }
        }

        let mb_idx = mb_y * self.mb_w + mb_x;
        self.mv_x[mb_idx] = mv_xq;
        self.mv_y[mb_idx] = mv_yq;
        self.mb_ref[mb_idx] = 0;
    }

    #[allow(clippy::too_many_arguments)]
    fn transform_chroma_inter(
        &self,
        src_plane: &[u8],
        pred: &[u8; 64],
        cx0: usize,
        cy0: usize,
        qpc_mod: usize,
        qpc_div: u32,
        qbitsc: u32,
        biasc: i32,
    ) -> ([i32; 4], [[i32; 15]; 4], [[i32; 16]; 4], bool, bool) {
        let mut dc_raw = [0i32; 4];
        let mut ac_q = [[0i32; 15]; 4];
        let mut dq = [[0i32; 16]; 4];
        let mut has_ac = false;

        for cb in 0..4 {
            let ox = (cb & 1) * 4;
            let oy = (cb >> 1) * 4;
            let mut res = [0i32; 16];
            for r in 0..4 {
                let sy = (cy0 + oy + r) * self.pcw + cx0 + ox;
                let pr = (oy + r) * 8 + ox;
                for c in 0..4 {
                    res[r * 4 + c] = src_plane[sy + c] as i32 - pred[pr + c] as i32;
                }
            }
            let mut tr = [0i32; 16];
            fdct4x4(&res, &mut tr);
            dc_raw[cb] = tr[0];

            for k in 1..16 {
                let pos = ZIGZAG4[k];
                let q = quantize_coef(tr[pos], QUANT_MF[qpc_mod][POS_TYPE[pos]], biasc, qbitsc);
                ac_q[cb][k - 1] = q;
                if q != 0 {
                    has_ac = true;
                    dq[cb][pos] = (q * DEQUANT_V[qpc_mod][POS_TYPE[pos]]) << qpc_div;
                }
            }
        }

        let mut dc_h = [0i32; 4];
        fhadamard2x2(&dc_raw, &mut dc_h);
        let mut dc_q = [0i32; 4];
        let mut has_dc = false;
        let qbits_cdc = qbitsc + 1;
        let bias_cdc = (1i32 << qbits_cdc) / 6;
        let mf_dc = QUANT_MF[qpc_mod][0];
        for k in 0..4 {
            let q = quantize_coef(dc_h[k], mf_dc, bias_cdc, qbits_cdc);
            dc_q[k] = q;
            if q != 0 {
                has_dc = true;
            }
        }
        let mut dc_ih = [0i32; 4];
        fhadamard2x2(&dc_q, &mut dc_ih);
        let v_dc = DEQUANT_V[qpc_mod][0];
        for cb in 0..4 {
            dq[cb][0] = (dc_ih[cb] * (v_dc << 4) * (1i32 << qpc_div)) >> 5;
        }

        (dc_q, ac_q, dq, has_dc, has_ac)
    }

    fn encode_frame(
        &mut self,
        src: &Yuv420Frame,
        is_idr: bool,
        frame_num: u32,
        idr_id: u32,
        qp: u8,
        preset: Preset,
    ) -> EncodedSample {
        self.bw.clear();
        self.nz_y.fill(0);
        self.nz_u.fill(0);
        self.nz_v.fill(0);
        self.mb_ref.fill(-1);

        // Slice header
        self.bw.write_ue(0); // first_mb_in_slice
        self.bw.write_ue(if is_idr { 7 } else { 5 }); // slice_type: 7=all-I, 5=all-P
        self.bw.write_ue(0); // pic_parameter_set_id
        self.bw.write_bits(frame_num & 0xF, 4); // frame_num (log2_max_frame_num_minus4 = 0)

        if is_idr {
            self.bw.write_ue(idr_id); // idr_pic_id
            // dec_ref_pic_marking for IDR
            self.bw.write_bit(0); // no_output_of_prior_pics_flag
            self.bw.write_bit(0); // long_term_reference_flag
        } else {
            self.bw.write_bit(0); // num_ref_idx_active_override_flag
            self.bw.write_bit(0); // ref_pic_list_modification_flag_l0
            self.bw.write_bit(0); // adaptive_ref_pic_marking_mode_flag
        }

        self.bw.write_se(qp as i32 - 26); // slice_qp_delta
        self.bw.write_ue(1); // disable_deblocking_filter_idc = 1 (fast & exact recon match!)

        let mut skip_run = 0u32;

        if preset == Preset::Lossless {
            for mb_y in 0..self.mb_h {
                for mb_x in 0..self.mb_w {
                    if !is_idr {
                        self.bw.write_ue(0); // skip_run = 0
                    }
                    self.write_ipcm_mb(src, mb_x, mb_y, !is_idr);
                }
            }
        } else if is_idr {
            for mb_y in 0..self.mb_h {
                for mb_x in 0..self.mb_w {
                    self.write_intra16_mb(src, mb_x, mb_y, qp, preset, false);
                }
            }
        } else {
            for mb_y in 0..self.mb_h {
                for mb_x in 0..self.mb_w {
                    // Use even luma MVs so chroma MV = luma_mv/2 is exact integer-pel!
                    // (Avoids sub-pel interpolation error and keeps encoder blazingly fast!)
                    let (mut mx, mut my, sad) = self.search_mv(src, mb_x, mb_y, preset);
                    // Force even MV for exact integer chroma alignment
                    mx &= !1;
                    my &= !1;
                    // Re-check static (0,0) vs intra scene-cut threshold
                    let intra_thresh = match preset {
                        Preset::Ultrafast => 6500,
                        Preset::Fast => 5500,
                        Preset::Quality => 4500,
                        Preset::Lossless => 0,
                    };
                    if sad > intra_thresh {
                        self.bw.write_ue(skip_run);
                        skip_run = 0;
                        self.write_intra16_mb(src, mb_x, mb_y, qp, preset, true);
                    } else {
                        self.encode_inter_mb(src, mb_x, mb_y, mx, my, qp, &mut skip_run);
                    }
                }
            }
            if skip_run > 0 {
                self.bw.write_ue(skip_run);
            }
        }

        self.bw.write_rbsp_trailing();

        // Swap recon <-> ref_frame for next P-frame (O(1) pointer swap!)
        std::mem::swap(&mut self.recon, &mut self.ref_frame);

        let nal_hdr = if is_idr { 0x65 } else { 0x41 };
        let mut avcc = Vec::with_capacity(self.bw.bytes.len() + 32);
        BitWriter::push_nal_from_rbsp(&mut avcc, nal_hdr, &self.bw.bytes);

        EncodedSample {
            data: avcc,
            is_sync: is_idr,
        }
    }
}

/// Encode a sequence of padded YUV420p frames in parallel across GOPs.
pub fn encode_sequence_parallel(
    cfg: &EncoderConfig,
    frames: &[Yuv420Frame],
) -> (Vec<u8>, Vec<u8>, Vec<EncodedSample>) {
    let sps = build_sps_nal(cfg);
    let pps = build_pps_nal();
    if frames.is_empty() {
        return (sps, pps, Vec::new());
    }

    let pw = ((cfg.width + 15) / 16 * 16) as usize;
    let ph = ((cfg.height + 15) / 16 * 16) as usize;
    let gop_size = cfg.gop_size.max(1);
    let num_gops = (frames.len() + gop_size - 1) / gop_size;
    let num_threads = cfg.threads.max(1).min(num_gops);

    let mut gop_results: Vec<Vec<EncodedSample>> = (0..num_gops).map(|_| Vec::new()).collect();

    if num_threads <= 1 {
        let mut enc = GopEncoder::new(pw, ph);
        for (g, out) in gop_results.iter_mut().enumerate() {
            let start = g * gop_size;
            let end = (start + gop_size).min(frames.len());
            out.reserve(end - start);
            for i in start..end {
                let is_idr = i == start;
                let fn_num = if is_idr { 0 } else { (i - start) as u32 };
                out.push(enc.encode_frame(&frames[i], is_idr, fn_num, g as u32, cfg.qp, cfg.preset));
            }
        }
    } else {
        // Assign GOPs evenly across worker threads with reusable GopEncoder per thread
        let mut chunks: Vec<(usize, &mut [Vec<EncodedSample>])> = Vec::with_capacity(num_threads);
        let base = num_gops / num_threads;
        let rem = num_gops % num_threads;
        let mut rest = &mut gop_results[..];
        let mut offset = 0usize;
        for t in 0..num_threads {
            let count = base + if t < rem { 1 } else { 0 };
            let (head, tail) = rest.split_at_mut(count);
            chunks.push((offset, head));
            rest = tail;
            offset += count;
        }

        std::thread::scope(|s| {
            for (g_offset, slice) in chunks {
                s.spawn(move || {
                    let mut enc = GopEncoder::new(pw, ph);
                    for (local_g, out) in slice.iter_mut().enumerate() {
                        let g = g_offset + local_g;
                        let start = g * gop_size;
                        let end = (start + gop_size).min(frames.len());
                        out.reserve(end - start);
                        for i in start..end {
                            let is_idr = i == start;
                            let fn_num = if is_idr { 0 } else { (i - start) as u32 };
                            out.push(enc.encode_frame(
                                &frames[i],
                                is_idr,
                                fn_num,
                                g as u32,
                                cfg.qp,
                                cfg.preset,
                            ));
                        }
                    }
                });
            }
        });
    }

    let mut samples = Vec::with_capacity(frames.len());
    for mut g in gop_results {
        samples.append(&mut g);
    }

    let _ = GRID_TO_BLK;
    (sps, pps, samples)
}
