//! Block-compressed texture formats (BC1-BC7): 4x4 texel blocks of 8 or
//! 16 bytes, decoded to RGBA floats as a sampler sees them.
//!
//! BC1 (DXT1): two RGB565 endpoints and 2-bit indices; four colours, or
//! three and transparent black when the first endpoint is not the larger.
//! BC2 (DXT3): explicit 4-bit alpha, then a BC1 block (always four
//! colours). BC3 (DXT5): an interpolated alpha block (as BC4), then a BC1
//! block. BC4: one channel, two 8-bit endpoints and 3-bit indices (8 or 6
//! values). BC5: two BC4 blocks, red and green. BC7: eight modes of one to
//! three subsets (partitions from the tables below), 4- to 8-bit
//! endpoints with P-bits, 2- to 4-bit indices, separate alpha indices and
//! channel rotation (modes 4 and 5). BC6H: half-float RGB (HDR), unsigned
//! or signed, fourteen modes of one or two subsets whose endpoints are a
//! base and deltas from it (see `bc6h`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub const BC1_TYPELESS: u32 = 70;
pub const BC1_UNORM: u32 = 71;
pub const BC1_UNORM_SRGB: u32 = 72;
pub const BC2_TYPELESS: u32 = 73;
pub const BC2_UNORM: u32 = 74;
pub const BC2_UNORM_SRGB: u32 = 75;
pub const BC3_TYPELESS: u32 = 76;
pub const BC3_UNORM: u32 = 77;
pub const BC3_UNORM_SRGB: u32 = 78;
pub const BC4_TYPELESS: u32 = 79;
pub const BC4_UNORM: u32 = 80;
pub const BC4_SNORM: u32 = 81;
pub const BC5_TYPELESS: u32 = 82;
pub const BC5_UNORM: u32 = 83;
pub const BC5_SNORM: u32 = 84;
pub const BC6H_TYPELESS: u32 = 94;
pub const BC6H_UF16: u32 = 95;
pub const BC6H_SF16: u32 = 96;
pub const BC7_TYPELESS: u32 = 97;
pub const BC7_UNORM: u32 = 98;
pub const BC7_UNORM_SRGB: u32 = 99;

/// A block's texels, row by row (texel `x + 4 * y`).
pub type Block = [[f32; 4]; 16];

/// Bytes per 4x4 block of a block-compressed format; None for others.
pub fn block_bytes(format: u32) -> Option<usize> {
    match format {
        BC1_TYPELESS..=BC1_UNORM_SRGB | BC4_TYPELESS..=BC4_SNORM => Some(8),
        BC2_TYPELESS..=BC3_UNORM_SRGB | BC5_TYPELESS..=BC5_SNORM | BC6H_TYPELESS..=BC7_UNORM_SRGB => Some(16),
        _ => None,
    }
}

pub fn is_compressed(format: u32) -> bool {
    block_bytes(format).is_some()
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Decode one block of `format` (`bytes` at least `block_bytes` long).
pub fn decode(format: u32, bytes: &[u8]) -> Block {
    let mut out = [[0.0f32; 4]; 16];
    let Some(size) = block_bytes(format) else { return out };
    let Some(b) = bytes.get(..size) else { return out };
    match format {
        BC1_TYPELESS..=BC1_UNORM_SRGB => out = colour(b, true),
        BC2_TYPELESS..=BC2_UNORM_SRGB => {
            out = colour(&b[8..], false);
            let alpha = u64::from_le_bytes(b[..8].try_into().unwrap_or([0; 8]));
            for (i, texel) in out.iter_mut().enumerate() {
                texel[3] = ((alpha >> (4 * i)) & 0xF) as f32 / 15.0;
            }
        }
        BC3_TYPELESS..=BC3_UNORM_SRGB => {
            out = colour(&b[8..], false);
            let alpha = channel(&b[..8], false);
            for (texel, a) in out.iter_mut().zip(alpha) {
                texel[3] = a;
            }
        }
        BC4_TYPELESS..=BC4_SNORM => {
            for (texel, r) in out.iter_mut().zip(channel(b, format == BC4_SNORM)) {
                *texel = [r, 0.0, 0.0, 1.0];
            }
        }
        BC5_TYPELESS..=BC5_SNORM => {
            let signed = format == BC5_SNORM;
            let (r, g) = (channel(&b[..8], signed), channel(&b[8..], signed));
            for i in 0..16 {
                out[i] = [r[i], g[i], 0.0, 1.0];
            }
        }
        BC6H_TYPELESS..=BC6H_SF16 => out = bc6h(b, format == BC6H_SF16),
        _ => out = bc7(b),
    }
    if matches!(format, BC1_UNORM_SRGB | BC2_UNORM_SRGB | BC3_UNORM_SRGB | BC7_UNORM_SRGB) {
        for texel in &mut out {
            for c in &mut texel[..3] {
                *c = srgb_to_linear(*c);
            }
        }
    }
    out
}

/// The most texels an image of blocks is decoded to: 16 Mi (256 MiB of
/// floats). A texture's blocks take an eighth of a texel's floats or less,
/// so its size may be a decoded one many times the heap (#351).
pub const DECODED_TEXELS_LARGEST: usize = 16 << 20;

/// A whole `width` x `height` (x `depth`) image of blocks, as RGBA
/// texels row by row (`(z * height + y) * width + x`); none past
/// [`DECODED_TEXELS_LARGEST`].
pub fn decode_image(format: u32, data: &[u8], width: u32, height: u32, depth: u32) -> Vec<[f32; 4]> {
    let (w, h, d) = (width.max(1) as usize, height.max(1) as usize, depth.max(1) as usize);
    if w.saturating_mul(h).saturating_mul(d) > DECODED_TEXELS_LARGEST {
        return Vec::new();
    }
    let mut out = vec![[0.0f32; 4]; w * h * d];
    let Some(size) = block_bytes(format) else { return out };
    let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
    for z in 0..d {
        for by in 0..bh {
            for bx in 0..bw {
                let at = ((z * bh + by) * bw + bx) * size;
                let Some(bytes) = data.get(at..at + size) else { continue };
                let block = decode(format, bytes);
                for y in 0..4 {
                    for x in 0..4 {
                        let (px, py) = (bx * 4 + x, by * 4 + y);
                        if px < w && py < h {
                            out[(z * h + py) * w + px] = block[x + 4 * y];
                        }
                    }
                }
            }
        }
    }
    out
}

fn rgb565(v: u16) -> [f32; 3] {
    [f32::from((v >> 11) & 31) / 31.0, f32::from((v >> 5) & 63) / 63.0, f32::from(v & 31) / 31.0]
}

/// The colour half of BC1/2/3: `three` lets BC1's three-colour mode in
/// (BC2 and BC3 always have four colours).
fn colour(b: &[u8], three: bool) -> Block {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let (e0, e1) = (rgb565(c0), rgb565(c1));
    let mix = |a: f32, wa: f32, c: f32, wc: f32, sum: f32| (a * wa + c * wc) / sum;
    let mut palette = [[0.0f32; 4]; 4];
    palette[0] = [e0[0], e0[1], e0[2], 1.0];
    palette[1] = [e1[0], e1[1], e1[2], 1.0];
    if c0 > c1 || !three {
        for i in 0..3 {
            palette[2][i] = mix(e0[i], 2.0, e1[i], 1.0, 3.0);
            palette[3][i] = mix(e0[i], 1.0, e1[i], 2.0, 3.0);
        }
        palette[2][3] = 1.0;
        palette[3][3] = 1.0;
    } else {
        for i in 0..3 {
            palette[2][i] = mix(e0[i], 1.0, e1[i], 1.0, 2.0);
        }
        palette[2][3] = 1.0;
        // palette[3]: transparent black.
    }
    let indices = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    core::array::from_fn(|i| palette[((indices >> (2 * i)) & 3) as usize])
}

/// A BC4 block (and BC3's alpha, BC5's halves): one channel.
fn channel(b: &[u8], signed: bool) -> [f32; 16] {
    let (e0, e1) = if signed {
        ((f32::from(b[0] as i8) / 127.0).max(-1.0), (f32::from(b[1] as i8) / 127.0).max(-1.0))
    } else {
        (f32::from(b[0]) / 255.0, f32::from(b[1]) / 255.0)
    };
    let eight = if signed { (b[0] as i8) > (b[1] as i8) } else { b[0] > b[1] };
    let mut palette = [0.0f32; 8];
    palette[0] = e0;
    palette[1] = e1;
    if eight {
        for i in 1..7 {
            palette[i + 1] = (e0 * (7 - i) as f32 + e1 * i as f32) / 7.0;
        }
    } else {
        for i in 1..5 {
            palette[i + 1] = (e0 * (5 - i) as f32 + e1 * i as f32) / 5.0;
        }
        palette[6] = if signed { -1.0 } else { 0.0 };
        palette[7] = 1.0;
    }
    let mut bits = 0u64;
    for (i, &byte) in b[2..8].iter().enumerate() {
        bits |= u64::from(byte) << (8 * i);
    }
    core::array::from_fn(|i| palette[((bits >> (3 * i)) & 7) as usize])
}

// ── BC7 ─────────────────────────────────────────────────────────────────

/// Subset of each texel in the 64 two-subset partitions (bit i: texel i).
const PARTITIONS2: [u16; 64] = [
    0xCCCC, 0x8888, 0xEEEE, 0xECC8, 0xC880, 0xFEEC, 0xFEC8, 0xEC80, 0xC800, 0xFFEC, 0xFE80, 0xE800, 0xFFE8, 0xFF00, 0xFFF0, 0xF000,
    0xF710, 0x008E, 0x7100, 0x08CE, 0x008C, 0x7310, 0x3100, 0x8CCE, 0x088C, 0x3110, 0x6666, 0x366C, 0x17E8, 0x0FF0, 0x718E, 0x399C,
    0xAAAA, 0xF0F0, 0x5A5A, 0x33CC, 0x3C3C, 0x55AA, 0x9696, 0xA55A, 0x73CE, 0x13C8, 0x324C, 0x3BDC, 0x6996, 0xC33C, 0x9966, 0x0660,
    0x0272, 0x04E4, 0x4E40, 0x2720, 0xC936, 0x936C, 0x39C6, 0x639C, 0x9336, 0x9CC6, 0x817E, 0xE718, 0xCCF0, 0x0FCC, 0x7744, 0xEE22,
];

/// The 64 three-subset partitions: two bits per texel (bits 2i, 2i+1).
const PARTITIONS3: [u32; 64] = [
    0xAA685050, 0x6A5A5040, 0x5A5A4200, 0x5450A0A8, 0xA5A50000, 0xA0A05050, 0x5555A0A0, 0x5A5A5050, 0xAA550000, 0xAA555500, 0xAAAA5500,
    0x90909090, 0x94949494, 0xA4A4A4A4, 0xA9A59450, 0x2A0A4250, 0xA5945040, 0x0A425054, 0xA5A5A500, 0x55A0A0A0, 0xA8A85454, 0x6A6A4040,
    0xA4A45000, 0x1A1A0500, 0x0050A4A4, 0xAAA59090, 0x14696914, 0x69691400, 0xA08585A0, 0xAA821414, 0x50A4A450, 0x6A5A0200, 0xA9A58000,
    0x5090A0A8, 0xA8A09050, 0x24242424, 0x00AA5500, 0x24924924, 0x24499224, 0x50A50A50, 0x500AA550, 0xAAAA4444, 0x66660000, 0xA5A0A5A0,
    0x50A050A0, 0x69286928, 0x44AAAA44, 0x66666600, 0xAA444444, 0x54A854A8, 0x95809580, 0x96969600, 0xA85454A8, 0x80959580, 0xAA141414,
    0x96960000, 0xAAAA1414, 0xA05050A0, 0xA0A5A5A0, 0x96000000, 0x40804080, 0xA9A8A9A8, 0xAAAAAA44, 0x2A4A5254,
];

/// The anchor texel of subset 1 of the two-subset partitions.
const ANCHOR2: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8, 2, 2, 8, 8, 2, 2, 15, 15, 6, 8, 2, 8,
    15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2, 2, 15, 15, 15, 15, 15, 2, 2, 15,
];

/// The anchor texels of subsets 1 and 2 of the three-subset partitions.
const ANCHOR3: [[u8; 64]; 2] = [
    [
        3, 3, 15, 15, 8, 3, 15, 15, 8, 8, 6, 6, 6, 5, 3, 3, 3, 3, 8, 15, 3, 3, 6, 10, 5, 8, 8, 6, 8, 5, 15, 15, 8, 15, 3, 5, 6, 10, 8, 15,
        15, 3, 15, 5, 15, 15, 15, 15, 3, 15, 5, 5, 5, 8, 5, 10, 5, 10, 8, 13, 15, 12, 3, 3,
    ],
    [
        15, 8, 8, 3, 15, 15, 3, 8, 15, 15, 15, 15, 15, 15, 15, 8, 15, 8, 15, 3, 15, 8, 15, 8, 3, 15, 6, 10, 15, 15, 10, 8, 15, 3, 15, 10, 10,
        8, 9, 10, 6, 15, 8, 15, 3, 6, 6, 8, 15, 3, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 3, 15, 15, 8,
    ],
];

const WEIGHTS2: [u32; 4] = [0, 21, 43, 64];
const WEIGHTS3: [u32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];
const WEIGHTS4: [u32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

/// A BC7 mode: subsets, partition bits, rotation bits, index-selection
/// bits, colour and alpha bits per endpoint channel, P-bits per endpoint
/// or per subset, and the two index sizes.
struct Mode {
    subsets: usize,
    partition_bits: u32,
    rotation_bits: u32,
    selection_bits: u32,
    colour_bits: u32,
    alpha_bits: u32,
    endpoint_p: bool,
    shared_p: bool,
    index_bits: u32,
    index2_bits: u32,
}

const MODES: [Mode; 8] = [
    Mode { subsets: 3, partition_bits: 4, rotation_bits: 0, selection_bits: 0, colour_bits: 4, alpha_bits: 0, endpoint_p: true, shared_p: false, index_bits: 3, index2_bits: 0 },
    Mode { subsets: 2, partition_bits: 6, rotation_bits: 0, selection_bits: 0, colour_bits: 6, alpha_bits: 0, endpoint_p: false, shared_p: true, index_bits: 3, index2_bits: 0 },
    Mode { subsets: 3, partition_bits: 6, rotation_bits: 0, selection_bits: 0, colour_bits: 5, alpha_bits: 0, endpoint_p: false, shared_p: false, index_bits: 2, index2_bits: 0 },
    Mode { subsets: 2, partition_bits: 6, rotation_bits: 0, selection_bits: 0, colour_bits: 7, alpha_bits: 0, endpoint_p: true, shared_p: false, index_bits: 2, index2_bits: 0 },
    Mode { subsets: 1, partition_bits: 0, rotation_bits: 2, selection_bits: 1, colour_bits: 5, alpha_bits: 6, endpoint_p: false, shared_p: false, index_bits: 2, index2_bits: 3 },
    Mode { subsets: 1, partition_bits: 0, rotation_bits: 2, selection_bits: 0, colour_bits: 7, alpha_bits: 8, endpoint_p: false, shared_p: false, index_bits: 2, index2_bits: 2 },
    Mode { subsets: 1, partition_bits: 0, rotation_bits: 0, selection_bits: 0, colour_bits: 7, alpha_bits: 7, endpoint_p: true, shared_p: false, index_bits: 4, index2_bits: 0 },
    Mode { subsets: 2, partition_bits: 6, rotation_bits: 0, selection_bits: 0, colour_bits: 5, alpha_bits: 5, endpoint_p: true, shared_p: false, index_bits: 2, index2_bits: 0 },
];

/// Reads a block's bits, least significant first.
struct Bits {
    value: u128,
    at: u32,
}

impl Bits {
    fn take(&mut self, count: u32) -> u32 {
        if count == 0 {
            return 0;
        }
        let v = ((self.value >> self.at) & ((1u128 << count) - 1)) as u32;
        self.at += count;
        v
    }
}

/// An endpoint channel of `bits` bits widened to 8.
fn widen(value: u32, bits: u32) -> u32 {
    if bits >= 8 {
        return value & 0xFF;
    }
    let v = value << (8 - bits);
    v | (v >> bits)
}

fn interpolate(e0: u32, e1: u32, index: u32, bits: u32) -> u32 {
    let w = match bits {
        2 => WEIGHTS2[index as usize & 3],
        3 => WEIGHTS3[index as usize & 7],
        _ => WEIGHTS4[index as usize & 15],
    };
    ((64 - w) * e0 + w * e1 + 32) >> 6
}

/// Decode a BC7 block (16 bytes) as 8-bit channels.
pub fn bc7_bytes(b: &[u8]) -> [[u8; 4]; 16] {
    let mut bits = Bits { value: u128::from_le_bytes(b[..16].try_into().unwrap_or([0; 16])), at: 0 };
    let Some(mode_number) = (0..8).find(|&m| b[0] & (1 << m) != 0) else {
        // A reserved mode: transparent black.
        return [[0; 4]; 16];
    };
    bits.at = mode_number + 1;
    let mode = &MODES[mode_number as usize];
    let partition = bits.take(mode.partition_bits) as usize;
    let rotation = bits.take(mode.rotation_bits);
    let selection = bits.take(mode.selection_bits);
    // Endpoints: [subset * 2 + end][channel], colour then alpha.
    let mut endpoints = [[0u32; 4]; 6];
    let count = mode.subsets * 2;
    for channel in 0..3 {
        for e in endpoints.iter_mut().take(count) {
            e[channel] = bits.take(mode.colour_bits);
        }
    }
    for e in endpoints.iter_mut().take(count) {
        e[3] = bits.take(mode.alpha_bits);
    }
    let (mut colour_bits, mut alpha_bits) = (mode.colour_bits, mode.alpha_bits);
    if mode.endpoint_p || mode.shared_p {
        let mut p = [0u32; 6];
        if mode.endpoint_p {
            for slot in p.iter_mut().take(count) {
                *slot = bits.take(1);
            }
        } else {
            for subset in 0..mode.subsets {
                let shared = bits.take(1);
                p[subset * 2] = shared;
                p[subset * 2 + 1] = shared;
            }
        }
        for (e, p) in endpoints.iter_mut().zip(p).take(count) {
            for (channel, value) in e.iter_mut().enumerate() {
                if channel < 3 || mode.alpha_bits > 0 {
                    *value = (*value << 1) | p;
                }
            }
        }
        colour_bits += 1;
        if mode.alpha_bits > 0 {
            alpha_bits += 1;
        }
    }
    for e in endpoints.iter_mut().take(count) {
        for channel in 0..3 {
            e[channel] = widen(e[channel], colour_bits);
        }
        e[3] = if mode.alpha_bits > 0 { widen(e[3], alpha_bits) } else { 255 };
    }
    // Each texel's subset, and whether it anchors its subset (its index
    // then has one bit less).
    let subset_of = |texel: usize| -> usize {
        match mode.subsets {
            2 => ((PARTITIONS2[partition] >> texel) & 1) as usize,
            3 => ((PARTITIONS3[partition] >> (2 * texel)) & 3) as usize,
            _ => 0,
        }
    };
    let anchor = |texel: usize| -> bool {
        texel == 0
            || match mode.subsets {
                2 => texel == ANCHOR2[partition] as usize,
                3 => texel == ANCHOR3[0][partition] as usize || texel == ANCHOR3[1][partition] as usize,
                _ => false,
            }
    };
    let mut primary = [0u32; 16];
    for (texel, index) in primary.iter_mut().enumerate() {
        *index = bits.take(if anchor(texel) { mode.index_bits - 1 } else { mode.index_bits });
    }
    let mut secondary = [0u32; 16];
    if mode.index2_bits > 0 {
        for (texel, index) in secondary.iter_mut().enumerate() {
            *index = bits.take(if texel == 0 { mode.index2_bits - 1 } else { mode.index2_bits });
        }
    }
    core::array::from_fn(|texel| {
        let subset = subset_of(texel);
        let (e0, e1) = (endpoints[subset * 2], endpoints[subset * 2 + 1]);
        let mut out = [0u32; 4];
        if mode.index2_bits > 0 {
            // Colour and alpha from separate indices (mode 4's selection
            // bit swaps which set is which).
            let (colour_index, colour_size, alpha_index, alpha_size) = if selection == 1 {
                (secondary[texel], mode.index2_bits, primary[texel], mode.index_bits)
            } else {
                (primary[texel], mode.index_bits, secondary[texel], mode.index2_bits)
            };
            for c in 0..3 {
                out[c] = interpolate(e0[c], e1[c], colour_index, colour_size);
            }
            out[3] = interpolate(e0[3], e1[3], alpha_index, alpha_size);
        } else {
            for c in 0..4 {
                out[c] = interpolate(e0[c], e1[c], primary[texel], mode.index_bits);
            }
        }
        match rotation {
            1 => out.swap(0, 3),
            2 => out.swap(1, 3),
            3 => out.swap(2, 3),
            _ => {}
        }
        out.map(|v| v.min(255) as u8)
    })
}

fn bc7(b: &[u8]) -> Block {
    bc7_bytes(b).map(|t| t.map(|v| f32::from(v) / 255.0))
}

// ── BC6H ────────────────────────────────────────────────────────────────

/// A BC6H mode: its mode bits' value, endpoint bits, delta bits per
/// channel (R, G, B), whether the other endpoints are deltas from the
/// first, two subsets or one, and where the header's bits go.
///
/// The layout is Direct3D's table, a field per run of bits in the order
/// they are stored: `rw9:0` is the ten low bits of endpoint w's red,
/// stored lowest first; `rw10:15` (a reversed range) stores bit 15 first.
/// w and x are subset 0's endpoints, y and z subset 1's; d is the
/// partition.
struct Bc6Mode {
    bits: u32,
    precision: u32,
    delta: [u32; 3],
    transformed: bool,
    two: bool,
    layout: &'static str,
}

#[rustfmt::skip]
const BC6_MODES: [Bc6Mode; 14] = [
    Bc6Mode { bits: 0b00, precision: 10, delta: [5, 5, 5], transformed: true, two: true,
        layout: "gy4 by4 bz4 rw9:0 gw9:0 bw9:0 rx4:0 gz4 gy3:0 gx4:0 bz0 gz3:0 bx4:0 bz1 by3:0 ry4:0 bz2 rz4:0 bz3 d4:0" },
    Bc6Mode { bits: 0b01, precision: 7, delta: [6, 6, 6], transformed: true, two: true,
        layout: "gy5 gz4 gz5 rw6:0 bz0 bz1 by4 gw6:0 by5 bz2 gy4 bw6:0 bz3 bz5 bz4 rx5:0 gy3:0 gx5:0 gz3:0 bx5:0 by3:0 ry5:0 rz5:0 d4:0" },
    Bc6Mode { bits: 0b00010, precision: 11, delta: [5, 4, 4], transformed: true, two: true,
        layout: "rw9:0 gw9:0 bw9:0 rx4:0 rw10 gy3:0 gx3:0 gw10 bz0 gz3:0 bx3:0 bw10 bz1 by3:0 ry4:0 bz2 rz4:0 bz3 d4:0" },
    Bc6Mode { bits: 0b00110, precision: 11, delta: [4, 5, 4], transformed: true, two: true,
        layout: "rw9:0 gw9:0 bw9:0 rx3:0 rw10 gz4 gy3:0 gx4:0 gw10 gz3:0 bx3:0 bw10 bz1 by3:0 ry3:0 bz0 bz2 rz3:0 gy4 bz3 d4:0" },
    Bc6Mode { bits: 0b01010, precision: 11, delta: [4, 4, 5], transformed: true, two: true,
        layout: "rw9:0 gw9:0 bw9:0 rx3:0 rw10 by4 gy3:0 gx3:0 gw10 bz0 gz3:0 bx4:0 bw10 by3:0 ry3:0 bz1 bz2 rz3:0 bz4 bz3 d4:0" },
    Bc6Mode { bits: 0b01110, precision: 9, delta: [5, 5, 5], transformed: true, two: true,
        layout: "rw8:0 by4 gw8:0 gy4 bw8:0 bz4 rx4:0 gz4 gy3:0 gx4:0 bz0 gz3:0 bx4:0 bz1 by3:0 ry4:0 bz2 rz4:0 bz3 d4:0" },
    Bc6Mode { bits: 0b10010, precision: 8, delta: [6, 5, 5], transformed: true, two: true,
        layout: "rw7:0 gz4 by4 gw7:0 bz2 gy4 bw7:0 bz3 bz4 rx5:0 gy3:0 gx4:0 bz0 gz3:0 bx4:0 bz1 by3:0 ry5:0 rz5:0 d4:0" },
    Bc6Mode { bits: 0b10110, precision: 8, delta: [5, 6, 5], transformed: true, two: true,
        layout: "rw7:0 bz0 by4 gw7:0 gy5 gy4 bw7:0 gz5 bz4 rx4:0 gz4 gy3:0 gx5:0 gz3:0 bx4:0 bz1 by3:0 ry4:0 bz2 rz4:0 bz3 d4:0" },
    Bc6Mode { bits: 0b11010, precision: 8, delta: [5, 5, 6], transformed: true, two: true,
        layout: "rw7:0 bz1 by4 gw7:0 by5 gy4 bw7:0 bz5 bz4 rx4:0 gz4 gy3:0 gx4:0 bz0 gz3:0 bx5:0 by3:0 ry4:0 bz2 rz4:0 bz3 d4:0" },
    Bc6Mode { bits: 0b11110, precision: 6, delta: [6, 6, 6], transformed: false, two: true,
        layout: "rw5:0 gz4 bz0 bz1 by4 gw5:0 gy5 by5 bz2 gy4 bw5:0 gz5 bz3 bz5 bz4 rx5:0 gy3:0 gx5:0 gz3:0 bx5:0 by3:0 ry5:0 rz5:0 d4:0" },
    Bc6Mode { bits: 0b00011, precision: 10, delta: [10, 10, 10], transformed: false, two: false,
        layout: "rw9:0 gw9:0 bw9:0 rx9:0 gx9:0 bx9:0" },
    Bc6Mode { bits: 0b00111, precision: 11, delta: [9, 9, 9], transformed: true, two: false,
        layout: "rw9:0 gw9:0 bw9:0 rx8:0 rw10 gx8:0 gw10 bx8:0 bw10" },
    Bc6Mode { bits: 0b01011, precision: 12, delta: [8, 8, 8], transformed: true, two: false,
        layout: "rw9:0 gw9:0 bw9:0 rx7:0 rw10:11 gx7:0 gw10:11 bx7:0 bw10:11" },
    Bc6Mode { bits: 0b01111, precision: 16, delta: [4, 4, 4], transformed: true, two: false,
        layout: "rw9:0 gw9:0 bw9:0 rx3:0 rw10:15 gx3:0 gw10:15 bx3:0 bw10:15" },
];

fn sign_extend(value: u32, bits: u32) -> i32 {
    if bits == 0 || bits >= 32 {
        return value as i32;
    }
    let shift = 32 - bits;
    ((value << shift) as i32) >> shift
}

/// An endpoint of `bits` bits widened to 16 bits (unsigned) or 15 bits
/// and a sign.
fn bc6_unquantize(value: i32, bits: u32, signed: bool) -> i32 {
    if !signed {
        if bits >= 15 || value == 0 {
            value
        } else if value == (1 << bits) - 1 {
            0xFFFF
        } else {
            ((value << 16) + 0x8000) >> bits
        }
    } else {
        if bits >= 16 {
            return value;
        }
        let (negative, magnitude) = (value < 0, value.abs());
        let unquantized = if magnitude == 0 {
            0
        } else if magnitude >= (1 << (bits - 1)) - 1 {
            0x7FFF
        } else {
            ((magnitude << 15) + 0x4000) >> (bits - 1)
        };
        if negative { -unquantized } else { unquantized }
    }
}

/// An interpolated value as a half's bits: the 16-bit range scaled by
/// 31/64 (unsigned), or 15 bits by 31/32 and a sign.
fn bc6_finish(value: i32, signed: bool) -> u16 {
    if !signed {
        ((value * 31) >> 6) as u16
    } else if value < 0 {
        0x8000 | ((((-value) * 31) >> 5) as u16)
    } else {
        ((value * 31) >> 5) as u16
    }
}

/// The mode of a BC6H block; None for the four reserved ones.
fn bc6_mode(value: u128) -> Option<&'static Bc6Mode> {
    let low = (value & 0x1F) as u32;
    if low & 2 == 0 {
        BC6_MODES.iter().find(|m| m.bits == low & 3)
    } else {
        BC6_MODES.iter().find(|m| m.bits == low)
    }
}

/// Decode a BC6H block (16 bytes) as halves' bits, RGB per texel (a
/// reserved mode is black).
pub fn bc6h_halves(b: &[u8], signed: bool) -> [[u16; 3]; 16] {
    let value = u128::from_le_bytes(b[..16].try_into().unwrap_or([0; 16]));
    let Some(mode) = bc6_mode(value) else { return [[0; 3]; 16] };
    let mut bits = Bits { value, at: if mode.bits < 2 { 2 } else { 5 } };
    // The endpoints' fields as stored, [w, x, y, z][channel], and the
    // partition.
    let mut e = [[0u32; 3]; 4];
    let mut partition = 0u32;
    for token in mode.layout.split(' ') {
        let t = token.as_bytes();
        let (target, rest) = if t[0] == b'd' {
            (None, &token[1..])
        } else {
            let channel = match t[0] {
                b'r' => 0,
                b'g' => 1,
                _ => 2,
            };
            (Some((usize::from(t[1] - b'w'), channel)), &token[2..])
        };
        let (first, last) = match rest.split_once(':') {
            Some((a, b)) => (a.parse::<u32>().unwrap_or(0), b.parse::<u32>().unwrap_or(0)),
            None => {
                let a = rest.parse::<u32>().unwrap_or(0);
                (a, a)
            }
        };
        // Stored from `last` towards `first`.
        let mut bit = last;
        loop {
            let v = bits.take(1);
            match target {
                Some((endpoint, channel)) => e[endpoint][channel] |= v << bit,
                None => partition |= v << bit,
            }
            if bit == first {
                break;
            }
            if first > last { bit += 1 } else { bit -= 1 }
        }
    }
    let endpoints = if mode.two { 4 } else { 2 };
    let mask = |bits: u32| if bits >= 32 { u32::MAX } else { (1u32 << bits) - 1 };
    // The endpoints at the mode's precision, the others no longer deltas.
    let mut v = [[0i32; 3]; 4];
    for c in 0..3 {
        v[0][c] = if signed { sign_extend(e[0][c], mode.precision) } else { e[0][c] as i32 };
        for n in 1..endpoints {
            v[n][c] = if mode.transformed {
                let delta = sign_extend(e[n][c], mode.delta[c]);
                let sum = (e[0][c] as i32).wrapping_add(delta) as u32 & mask(mode.precision);
                if signed { sign_extend(sum, mode.precision) } else { sum as i32 }
            } else if signed {
                sign_extend(e[n][c], mode.precision)
            } else {
                e[n][c] as i32
            };
        }
    }
    let unquantized: [[i32; 3]; 4] = core::array::from_fn(|n| core::array::from_fn(|c| bc6_unquantize(v[n][c], mode.precision, signed)));
    let (index_bits, weights): (u32, &[u32]) = if mode.two { (3, &WEIGHTS3) } else { (4, &WEIGHTS4) };
    let partition = (partition & 31) as usize;
    core::array::from_fn(|texel| {
        let anchor = texel == 0 || (mode.two && texel == ANCHOR2[partition] as usize);
        let index = bits.take(if anchor { index_bits - 1 } else { index_bits });
        let subset = if mode.two { ((PARTITIONS2[partition] >> texel) & 1) as usize } else { 0 };
        let (a, z) = (unquantized[subset * 2], unquantized[subset * 2 + 1]);
        let w = weights[index as usize] as i32;
        core::array::from_fn(|c| bc6_finish(((64 - w) * a[c] + w * z[c] + 32) >> 6, signed))
    })
}

fn bc6h(b: &[u8], signed: bool) -> Block {
    bc6h_halves(b, signed).map(|t| {
        let [r, g, b] = t.map(super::format::half_to_f32);
        [r, g, b, 1.0]
    })
}

#[cfg(test)]
mod tests;
