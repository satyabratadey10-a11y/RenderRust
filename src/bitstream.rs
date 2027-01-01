//! Bitstream writer with automatic H.264 emulation prevention (0x000003).

#[derive(Default)]
pub struct BitWriter {
    pub bytes: Vec<u8>,
    acc: u64,
    bits: u32,
}

impl BitWriter {
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(cap),
            acc: 0,
            bits: 0,
        }
    }

    #[inline]
    pub fn clear(&mut self) {
        self.bytes.clear();
        self.acc = 0;
        self.bits = 0;
    }

    #[inline]
    pub fn write_bits(&mut self, val: u32, n: u32) {
        debug_assert!(n <= 32);
        if n == 0 {
            return;
        }
        let mask = if n == 32 { u32::MAX } else { (1u32 << n) - 1 };
        self.acc = (self.acc << n) | ((val & mask) as u64);
        self.bits += n;
        while self.bits >= 8 {
            self.bits -= 8;
            self.bytes.push((self.acc >> self.bits) as u8);
        }
        if self.bits == 0 {
            self.acc = 0;
        } else {
            self.acc &= (1u64 << self.bits) - 1;
        }
    }

    #[inline]
    pub fn write_bit(&mut self, bit: u32) {
        self.write_bits(bit & 1, 1);
    }

    /// Unsigned Exp-Golomb code ue(v) per H.264 Section 9.1.
    #[inline]
    pub fn write_ue(&mut self, v: u32) {
        let code_num = v.wrapping_add(1);
        let len = 32 - code_num.leading_zeros();
        let leading_zeros = len - 1;
        if leading_zeros > 0 {
            self.write_bits(0, leading_zeros);
        }
        self.write_bits(code_num, len);
    }

    /// Signed Exp-Golomb code se(v) per H.264 Section 9.1.1.
    #[inline]
    pub fn write_se(&mut self, v: i32) {
        let code_num = if v <= 0 {
            (-v as u32).wrapping_mul(2)
        } else {
            (v as u32).wrapping_mul(2).wrapping_sub(1)
        };
        self.write_ue(code_num);
    }

    /// Align to byte boundary with zero bits (for I_PCM).
    #[inline]
    pub fn align_zero(&mut self) {
        if self.bits > 0 {
            let rem = 8 - self.bits;
            self.write_bits(0, rem);
        }
    }

    #[inline]
    pub fn write_byte_aligned(&mut self, b: u8) {
        debug_assert_eq!(self.bits, 0);
        self.bytes.push(b);
    }

    /// Write raw bytes (must be byte aligned).
    #[inline]
    pub fn write_raw_bytes(&mut self, src: &[u8]) {
        debug_assert_eq!(self.bits, 0);
        self.bytes.extend_from_slice(src);
    }

    /// RBSP trailing bits: 1 followed by zeros to byte boundary.
    #[inline]
    pub fn write_rbsp_trailing(&mut self) {
        self.write_bit(1);
        self.align_zero();
    }

    /// Wrap RBSP payload in a NAL unit with header byte and emulation prevention bytes.
    pub fn push_nal_from_rbsp(out: &mut Vec<u8>, nal_header: u8, rbsp: &[u8]) {
        // Reserve room: header + rbsp + worst-case EPB expansion + 4-byte AVCC prefix
        out.reserve(4 + 1 + rbsp.len() + rbsp.len() / 32 + 16);
        let len_pos = out.len();
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.push(nal_header);

        let mut zeros = 0u32;
        for &b in rbsp {
            if zeros >= 2 && b <= 3 {
                out.push(0x03);
                zeros = 0;
            }
            out.push(b);
            if b == 0 {
                zeros += 1;
            } else {
                zeros = 0;
            }
        }

        let nal_len = (out.len() - len_pos - 4) as u32;
        out[len_pos..len_pos + 4].copy_from_slice(&nal_len.to_be_bytes());
    }

    /// Build a single raw NAL unit (without 4-byte AVCC length prefix), with EPB.
    pub fn build_raw_nal(nal_header: u8, rbsp: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(1 + rbsp.len() + 8);
        out.push(nal_header);
        let mut zeros = 0u32;
        for &b in rbsp {
            if zeros >= 2 && b <= 3 {
                out.push(0x03);
                zeros = 0;
            }
            out.push(b);
            if b == 0 {
                zeros += 1;
            } else {
                zeros = 0;
            }
        }
        out
    }
}
