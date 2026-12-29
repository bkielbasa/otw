//! DXGI formats: how big an element is, and how texels and vertex
//! attributes are read into shader values and written back.
//!
//! A shader sees four 32-bit components: floats (UNORM, SNORM, FLOAT,
//! SRGB formats, converted) or integers (UINT, SINT), as bits.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

mod srgb8;

pub const R32G32B32A32_TYPELESS: u32 = 1;
pub const R32G32B32A32_FLOAT: u32 = 2;
pub const R32G32B32A32_UINT: u32 = 3;
pub const R32G32B32A32_SINT: u32 = 4;
pub const R32G32B32_FLOAT: u32 = 6;
pub const R32G32B32_UINT: u32 = 7;
pub const R32G32B32_SINT: u32 = 8;
pub const R16G16B16A16_FLOAT: u32 = 10;
pub const R16G16B16A16_UNORM: u32 = 11;
pub const R16G16B16A16_UINT: u32 = 12;
pub const R16G16B16A16_SNORM: u32 = 13;
pub const R16G16B16A16_SINT: u32 = 14;
pub const R32G32_FLOAT: u32 = 16;
pub const R32G32_UINT: u32 = 17;
pub const R32G32_SINT: u32 = 18;
pub const R10G10B10A2_UNORM: u32 = 24;
pub const R10G10B10A2_UINT: u32 = 25;
pub const R8G8B8A8_TYPELESS: u32 = 27;
pub const R8G8B8A8_UNORM: u32 = 28;
pub const R8G8B8A8_UNORM_SRGB: u32 = 29;
pub const R8G8B8A8_UINT: u32 = 30;
pub const R8G8B8A8_SNORM: u32 = 31;
pub const R8G8B8A8_SINT: u32 = 32;
pub const R16G16_TYPELESS: u32 = 33;
pub const R16G16_FLOAT: u32 = 34;
pub const R16G16_UNORM: u32 = 35;
pub const R16G16_UINT: u32 = 36;
pub const R16G16_SNORM: u32 = 37;
pub const R16G16_SINT: u32 = 38;
pub const R32_TYPELESS: u32 = 39;
pub const D32_FLOAT: u32 = 40;
pub const R32_FLOAT: u32 = 41;
pub const R32_UINT: u32 = 42;
pub const R32_SINT: u32 = 43;
pub const R24G8_TYPELESS: u32 = 44;
pub const D24_UNORM_S8_UINT: u32 = 45;
pub const R24_UNORM_X8_TYPELESS: u32 = 46;
pub const X24_TYPELESS_G8_UINT: u32 = 47;
pub const R8G8_TYPELESS: u32 = 48;
pub const R8G8_UNORM: u32 = 49;
pub const R8G8_UINT: u32 = 50;
pub const R8G8_SNORM: u32 = 51;
pub const R8G8_SINT: u32 = 52;
pub const R16_TYPELESS: u32 = 53;
pub const R16_FLOAT: u32 = 54;
pub const D16_UNORM: u32 = 55;
pub const R16_UNORM: u32 = 56;
pub const R16_UINT: u32 = 57;
pub const R16_SNORM: u32 = 58;
pub const R16_SINT: u32 = 59;
pub const R8_TYPELESS: u32 = 60;
pub const R8_UNORM: u32 = 61;
pub const R8_UINT: u32 = 62;
pub const R8_SNORM: u32 = 63;
pub const R8_SINT: u32 = 64;
pub const A8_UNORM: u32 = 65;
pub const B5G6R5_UNORM: u32 = 85;
pub const B5G5R5A1_UNORM: u32 = 86;
pub const B8G8R8A8_UNORM: u32 = 87;
pub const B8G8R8X8_UNORM: u32 = 88;
pub const B8G8R8A8_TYPELESS: u32 = 90;
pub const B8G8R8A8_UNORM_SRGB: u32 = 91;
pub const B8G8R8X8_TYPELESS: u32 = 92;
pub const B8G8R8X8_UNORM_SRGB: u32 = 93;
pub const B4G4R4A4_UNORM: u32 = 115;

/// How a format's channels are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Float,
    Half,
    Unorm,
    Snorm,
    Uint,
    Sint,
    Srgb,
}

/// A format's layout: bytes per element, channels (bits each) in the
/// order stored, and which shader component each is (0 r .. 3 a).
#[derive(Clone, Copy, Debug)]
struct Layout {
    size: u32,
    kind: Kind,
    bits: &'static [u32],
    order: &'static [usize],
}

const RGBA: &[usize] = &[0, 1, 2, 3];
const BGRA: &[usize] = &[2, 1, 0, 3];

fn layout(format: u32) -> Option<Layout> {
    use Kind::*;
    let l = |size, kind, bits, order| Some(Layout { size, kind, bits, order });
    match format {
        R32G32B32A32_TYPELESS | R32G32B32A32_FLOAT => l(16, Float, &[32, 32, 32, 32], RGBA),
        R32G32B32A32_UINT => l(16, Uint, &[32, 32, 32, 32], RGBA),
        R32G32B32A32_SINT => l(16, Sint, &[32, 32, 32, 32], RGBA),
        5 | R32G32B32_FLOAT => l(12, Float, &[32, 32, 32], RGBA),
        R32G32B32_UINT => l(12, Uint, &[32, 32, 32], RGBA),
        R32G32B32_SINT => l(12, Sint, &[32, 32, 32], RGBA),
        9 | R16G16B16A16_FLOAT => l(8, Half, &[16, 16, 16, 16], RGBA),
        R16G16B16A16_UNORM => l(8, Unorm, &[16, 16, 16, 16], RGBA),
        R16G16B16A16_UINT => l(8, Uint, &[16, 16, 16, 16], RGBA),
        R16G16B16A16_SNORM => l(8, Snorm, &[16, 16, 16, 16], RGBA),
        R16G16B16A16_SINT => l(8, Sint, &[16, 16, 16, 16], RGBA),
        15 | R32G32_FLOAT => l(8, Float, &[32, 32], RGBA),
        R32G32_UINT => l(8, Uint, &[32, 32], RGBA),
        R32G32_SINT => l(8, Sint, &[32, 32], RGBA),
        23 | R10G10B10A2_UNORM => l(4, Unorm, &[10, 10, 10, 2], RGBA),
        R10G10B10A2_UINT => l(4, Uint, &[10, 10, 10, 2], RGBA),
        R8G8B8A8_TYPELESS | R8G8B8A8_UNORM => l(4, Unorm, &[8, 8, 8, 8], RGBA),
        R8G8B8A8_UNORM_SRGB => l(4, Srgb, &[8, 8, 8, 8], RGBA),
        R8G8B8A8_UINT => l(4, Uint, &[8, 8, 8, 8], RGBA),
        R8G8B8A8_SNORM => l(4, Snorm, &[8, 8, 8, 8], RGBA),
        R8G8B8A8_SINT => l(4, Sint, &[8, 8, 8, 8], RGBA),
        R16G16_TYPELESS | R16G16_FLOAT => l(4, Half, &[16, 16], RGBA),
        R16G16_UNORM => l(4, Unorm, &[16, 16], RGBA),
        R16G16_UINT => l(4, Uint, &[16, 16], RGBA),
        R16G16_SNORM => l(4, Snorm, &[16, 16], RGBA),
        R16G16_SINT => l(4, Sint, &[16, 16], RGBA),
        R32_TYPELESS | D32_FLOAT | R32_FLOAT => l(4, Float, &[32], RGBA),
        R32_UINT => l(4, Uint, &[32], RGBA),
        R32_SINT => l(4, Sint, &[32], RGBA),
        // Depth in the low 24 bits, stencil in the high 8.
        R24G8_TYPELESS | D24_UNORM_S8_UINT | R24_UNORM_X8_TYPELESS => l(4, Unorm, &[24], RGBA),
        X24_TYPELESS_G8_UINT => l(4, Uint, &[24, 8], &[3, 1]),
        R8G8_TYPELESS | R8G8_UNORM => l(2, Unorm, &[8, 8], RGBA),
        R8G8_UINT => l(2, Uint, &[8, 8], RGBA),
        R8G8_SNORM => l(2, Snorm, &[8, 8], RGBA),
        R8G8_SINT => l(2, Sint, &[8, 8], RGBA),
        R16_TYPELESS | R16_FLOAT => l(2, Half, &[16], RGBA),
        D16_UNORM | R16_UNORM => l(2, Unorm, &[16], RGBA),
        R16_UINT => l(2, Uint, &[16], RGBA),
        R16_SNORM => l(2, Snorm, &[16], RGBA),
        R16_SINT => l(2, Sint, &[16], RGBA),
        R8_TYPELESS | R8_UNORM => l(1, Unorm, &[8], RGBA),
        R8_UINT => l(1, Uint, &[8], RGBA),
        R8_SNORM => l(1, Snorm, &[8], RGBA),
        R8_SINT => l(1, Sint, &[8], RGBA),
        A8_UNORM => l(1, Unorm, &[8], &[3]),
        B5G6R5_UNORM => l(2, Unorm, &[5, 6, 5], &[2, 1, 0]),
        B5G5R5A1_UNORM => l(2, Unorm, &[5, 5, 5, 1], BGRA),
        B4G4R4A4_UNORM => l(2, Unorm, &[4, 4, 4, 4], BGRA),
        B8G8R8A8_UNORM | B8G8R8A8_TYPELESS => l(4, Unorm, &[8, 8, 8, 8], BGRA),
        B8G8R8X8_UNORM | B8G8R8X8_TYPELESS => l(4, Unorm, &[8, 8, 8], &[2, 1, 0]),
        B8G8R8A8_UNORM_SRGB => l(4, Srgb, &[8, 8, 8, 8], BGRA),
        B8G8R8X8_UNORM_SRGB => l(4, Srgb, &[8, 8, 8], &[2, 1, 0]),
        _ => None,
    }
}

/// The step of a depth buffer of `format` that Direct3D's DepthBias
/// counts: the smallest value above 0 of a UNORM depth, 1/(2^n - 1);
/// None for a floating-point depth, whose step depends on the depth.
pub fn depth_bias_unit(format: u32) -> Option<f32> {
    let l = layout(format)?;
    (l.kind == Kind::Unorm).then(|| 1.0 / ((1u64 << l.bits[0]) - 1) as f32)
}

/// Bytes per element (texel or vertex attribute); None for formats OTW
/// does not know, and for block-compressed ones (see `bc::block_bytes`).
pub fn size(format: u32) -> Option<u32> {
    layout(format).map(|l| l.size)
}

/// Whether OTW knows the format: an element layout, or a block-compressed
/// format it decodes (`bc`).
pub fn is_known(format: u32) -> bool {
    layout(format).is_some() || super::bc::is_compressed(format)
}

/// Whether shaders see the format as integers.
pub fn is_integer(format: u32) -> bool {
    layout(format).is_some_and(|l| matches!(l.kind, Kind::Uint | Kind::Sint))
}

pub fn half_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) as u32) << 31;
    let exponent = ((h >> 10) & 0x1F) as u32;
    let mantissa = (h & 0x3FF) as u32;
    let bits = match exponent {
        0 if mantissa == 0 => sign,
        0 => {
            // Subnormal: normalize.
            let mut e = 127 - 15 + 1;
            let mut m = mantissa;
            while m & 0x400 == 0 {
                m <<= 1;
                e -= 1;
            }
            sign | (e << 23) | ((m & 0x3FF) << 13)
        }
        0x1F => sign | 0x7F80_0000 | (mantissa << 13),
        _ => sign | ((exponent + 127 - 15) << 23) | (mantissa << 13),
    };
    f32::from_bits(bits)
}

pub fn f32_to_half(f: f32) -> u16 {
    let bits = f.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xFF) as i32;
    let mantissa = bits & 0x7F_FFFF;
    if exponent == 0xFF {
        return sign | 0x7C00 | if mantissa != 0 { 0x200 } else { 0 };
    }
    let e = exponent - 127 + 15;
    if e >= 0x1F {
        return sign | 0x7C00;
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        let m = (mantissa | 0x80_0000) >> (1 - e);
        return sign | ((m + 0x1000) >> 13) as u16;
    }
    let rounded = ((e as u32) << 10 | (mantissa >> 13)) + ((mantissa >> 12) & 1);
    sign | rounded as u16
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// The formats of 8-bit UNORM channels that drawing reads and writes for
/// nearly every pixel (#1799: the render targets, textures and clip masks
/// of WebRender): where each byte's channel goes (0 r .. 3 a), and how
/// many bytes there are. Their conversions below are the ones `layout`'s
/// loop does for them, without the loop: the same values, bit for bit.
#[inline]
fn unorm8(format: u32) -> Option<(&'static [usize], usize)> {
    match format {
        R8G8B8A8_TYPELESS | R8G8B8A8_UNORM => Some((RGBA, 4)),
        B8G8R8A8_UNORM | B8G8R8A8_TYPELESS => Some((BGRA, 4)),
        R8_TYPELESS | R8_UNORM => Some((RGBA, 1)),
        _ => None,
    }
}

/// `read` of an `unorm8` format, as floats.
#[inline]
fn read_unorm8(order: &[usize], n: usize, bytes: &[u8]) -> [f32; 4] {
    let mut out = [0.0, 0.0, 0.0, 1.0];
    for i in 0..n {
        out[order[i]] = bytes[i] as f32 / 255.0;
    }
    out
}

/// `write` of an `unorm8` format, from floats.
#[inline]
fn write_unorm8(order: &[usize], n: usize, value: [f32; 4], out: &mut [u8]) {
    for i in 0..n {
        let f = value[order[i]];
        out[i] = ((f64::from(f.clamp(0.0, 1.0)) * 255.0 + 0.5) as u32).min(255) as u8;
    }
}

/// An element as the shader sees it: four components as bits (missing
/// ones 0, alpha 1 — 1.0 or integer 1).
pub fn read(format: u32, bytes: &[u8]) -> [u32; 4] {
    if let Some((order, n)) = unorm8(format) {
        if bytes.len() >= n {
            return read_unorm8(order, n, bytes).map(f32::to_bits);
        }
    }
    if let Some(order) = srgb8::order(format).filter(|_| bytes.len() >= 4) {
        return srgb8::read(order, bytes).map(f32::to_bits);
    }
    read_by_layout(format, bytes)
}

/// `read` through the format's layout, for every format: the reference
/// the `unorm8` conversions are tested against.
fn read_by_layout(format: u32, bytes: &[u8]) -> [u32; 4] {
    let Some(l) = layout(format) else { return [0; 4] };
    let integer = matches!(l.kind, Kind::Uint | Kind::Sint);
    let mut out = [0, 0, 0, if integer { 1 } else { 1.0f32.to_bits() }];
    let mut word = [0u8; 16];
    let n = bytes.len().min(l.size as usize).min(16);
    word[..n].copy_from_slice(&bytes[..n]);
    let mut bit = 0u32;
    for (i, &bits) in l.bits.iter().enumerate() {
        let raw: u32 = if bits == 32 {
            let at = (bit / 8) as usize;
            u32::from_le_bytes([word[at], word[at + 1], word[at + 2], word[at + 3]])
        } else {
            let packed = u64::from_le_bytes([word[0], word[1], word[2], word[3], word[4], word[5], word[6], word[7]]);
            ((packed >> bit) & ((1u64 << bits) - 1)) as u32
        };
        let max = if bits == 32 { u32::MAX as f32 } else { ((1u64 << bits) - 1) as f32 };
        let value = match l.kind {
            Kind::Float => raw,
            Kind::Half => half_to_f32(raw as u16).to_bits(),
            Kind::Unorm => (raw as f32 / max).to_bits(),
            Kind::Srgb => {
                let c = raw as f32 / max;
                (if l.order[i] == 3 { c } else { srgb_to_linear(c) }).to_bits()
            }
            Kind::Snorm => {
                let signed = ((raw << (32 - bits)) as i32) >> (32 - bits);
                let half = ((1u64 << (bits - 1)) - 1) as f32;
                (signed as f32 / half).max(-1.0).to_bits()
            }
            Kind::Uint => raw,
            Kind::Sint => (((raw << (32 - bits)) as i32) >> (32 - bits)) as u32,
        };
        out[l.order[i]] = value;
        bit += bits;
    }
    out
}

/// As floats (integer formats converted).
pub fn read_f32(format: u32, bytes: &[u8]) -> [f32; 4] {
    if let Some((order, n)) = unorm8(format) {
        if bytes.len() >= n {
            return read_unorm8(order, n, bytes);
        }
    }
    if let Some(order) = srgb8::order(format).filter(|_| bytes.len() >= 4) {
        return srgb8::read(order, bytes);
    }
    let raw = read(format, bytes);
    match layout(format).map(|l| l.kind) {
        Some(Kind::Uint) => raw.map(|v| v as f32),
        Some(Kind::Sint) => raw.map(|v| v as i32 as f32),
        _ => raw.map(f32::from_bits),
    }
}

/// Write shader values (bits, floats for float formats) as an element.
pub fn write(format: u32, value: [u32; 4], out: &mut [u8]) {
    if let Some((order, n)) = unorm8(format) {
        if out.len() >= n {
            return write_unorm8(order, n, value.map(f32::from_bits), out);
        }
    }
    if let Some(order) = srgb8::order(format).filter(|_| out.len() >= 4) {
        return srgb8::write(order, value.map(f32::from_bits), out);
    }
    write_by_layout(format, value, out)
}

/// `write` through the format's layout (see `read_by_layout`).
fn write_by_layout(format: u32, value: [u32; 4], out: &mut [u8]) {
    let Some(l) = layout(format) else { return };
    let mut packed: u128 = 0;
    let mut bit = 0u32;
    for (i, &bits) in l.bits.iter().enumerate() {
        let v = value[l.order[i]];
        let max = if bits == 32 { u32::MAX as f32 } else { ((1u64 << bits) - 1) as f32 };
        let max_exact = if bits == 32 { u32::MAX } else { ((1u64 << bits) - 1) as u32 };
        let f = f32::from_bits(v);
        let raw: u32 = match l.kind {
            Kind::Float => v,
            Kind::Half => u32::from(f32_to_half(f)),
            // In f64: 24 and 32 bits are past an f32's precision (1.0
            // would round up past the channel's maximum).
            Kind::Unorm => (f64::from(f.clamp(0.0, 1.0)) * f64::from(max) + 0.5) as u32,
            Kind::Srgb => {
                let c = if l.order[i] == 3 { f } else { linear_to_srgb(f.clamp(0.0, 1.0)) };
                (f64::from(c.clamp(0.0, 1.0)) * f64::from(max) + 0.5) as u32
            }
            Kind::Snorm => {
                let half = ((1u64 << (bits - 1)) - 1) as f32;
                let s = (f.clamp(-1.0, 1.0) * half).round() as i32;
                (s as u32) & if bits == 32 { u32::MAX } else { (1u32 << bits) - 1 }
            }
            Kind::Uint | Kind::Sint => {
                if bits == 32 {
                    v
                } else {
                    v & ((1u32 << bits) - 1)
                }
            }
        };
        let raw = if matches!(l.kind, Kind::Unorm | Kind::Srgb) { raw.min(max_exact) } else { raw };
        packed |= (raw as u128) << bit;
        bit += bits;
    }
    let size = (l.size as usize).min(out.len());
    // A format with unused bits (X8) keeps them at 0xFF for alpha-like
    // padding of B8G8R8X8.
    if matches!(format, B8G8R8X8_UNORM | B8G8R8X8_TYPELESS | B8G8R8X8_UNORM_SRGB) {
        packed |= 0xFF << 24;
    }
    // D24S8: depth only; the stencil byte is kept.
    if matches!(format, R24G8_TYPELESS | D24_UNORM_S8_UINT | R24_UNORM_X8_TYPELESS) {
        let stencil = out.get(3).copied().unwrap_or(0) as u128;
        packed |= stencil << 24;
    }
    out[..size].copy_from_slice(&packed.to_le_bytes()[..size]);
}

/// Write integers into an element's channels as they are, each masked to
/// its channel's bits whatever the format's kind
/// (ClearUnorderedAccessViewUint).
pub fn write_raw(format: u32, value: [u32; 4], out: &mut [u8]) {
    let Some(l) = layout(format) else { return };
    let mut packed: u128 = 0;
    let mut bit = 0u32;
    for (i, &bits) in l.bits.iter().enumerate() {
        let mask = if bits == 32 { u32::MAX } else { (1u32 << bits) - 1 };
        packed |= u128::from(value[l.order[i]] & mask) << bit;
        bit += bits;
    }
    let size = (l.size as usize).min(out.len());
    out[..size].copy_from_slice(&packed.to_le_bytes()[..size]);
}

/// Write floats (a colour) as an element.
pub fn write_f32(format: u32, value: [f32; 4], out: &mut [u8]) {
    if let Some((order, n)) = unorm8(format) {
        if out.len() >= n {
            return write_unorm8(order, n, value, out);
        }
    }
    let bits = match layout(format).map(|l| l.kind) {
        Some(Kind::Uint) => value.map(|v| v.max(0.0) as u32),
        Some(Kind::Sint) => value.map(|v| v as i32 as u32),
        _ => value.map(f32::to_bits),
    };
    write(format, bits, out);
}

/// The depth a depth format holds, in [0, 1].
pub fn read_depth(format: u32, bytes: &[u8]) -> f32 {
    f32::from_bits(read(format, bytes)[0])
}

pub fn write_depth(format: u32, depth: f32, out: &mut [u8]) {
    write(format, [depth.to_bits(), 0, 0, 0], out);
}

/// D24S8's stencil byte.
pub fn read_stencil(format: u32, bytes: &[u8]) -> u8 {
    if matches!(format, D24_UNORM_S8_UINT | R24G8_TYPELESS) {
        bytes.get(3).copied().unwrap_or(0)
    } else {
        0
    }
}

pub fn write_stencil(format: u32, stencil: u8, out: &mut [u8]) {
    if matches!(format, D24_UNORM_S8_UINT | R24G8_TYPELESS) && out.len() >= 4 {
        out[3] = stencil;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Floats a colour can be: the steps of every byte and the halves
    /// between them, past both ends, the infinities, NaN, signed zero,
    /// subnormals, and a spread of other bit patterns.
    fn colour_floats() -> Vec<f32> {
        let mut values: Vec<f32> = (0..=512).map(|i| i as f32 / 510.0).collect();
        values.extend((0..=255).map(|i| (i as f32 + 0.5) / 255.0));
        values.extend([-0.0, -1.0, 1.5, 2.0, 1e30, -1e30, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, f32::MIN_POSITIVE, 1e-45, 0.999_999_9, 1.000_000_1]);
        let mut x = 0x1234_5678u32;
        for _ in 0..4096 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            values.push(f32::from_bits(x));
        }
        values
    }

    #[test]
    fn the_8_bit_unorm_conversions_are_the_layouts_bit_for_bit() {
        // #1799: RGBA8, BGRA8 and R8 skip the layout's loop; every byte
        // reads as the loop reads it, every float writes as it writes.
        let formats = [R8G8B8A8_UNORM, R8G8B8A8_TYPELESS, B8G8R8A8_UNORM, B8G8R8A8_TYPELESS, R8_UNORM, R8_TYPELESS];
        for format in formats {
            for byte in 0..=255u8 {
                let bytes = [byte, byte.wrapping_mul(7), 255 - byte, byte ^ 0x5A];
                assert_eq!(read(format, &bytes), read_by_layout(format, &bytes), "{format} {bytes:?}");
                assert_eq!(read_f32(format, &bytes).map(f32::to_bits), read_by_layout(format, &bytes), "{format} {bytes:?}");
            }
            let floats = colour_floats();
            for (i, &f) in floats.iter().enumerate() {
                let value = [f, floats[(i * 7 + 1) % floats.len()], floats[(i * 13 + 2) % floats.len()], floats[(i * 31 + 3) % floats.len()]];
                let (mut fast, mut fast_f32, mut plain) = ([0xEEu8; 4], [0xEEu8; 4], [0xEEu8; 4]);
                write(format, value.map(f32::to_bits), &mut fast);
                write_f32(format, value, &mut fast_f32);
                write_by_layout(format, value.map(f32::to_bits), &mut plain);
                assert_eq!(fast, plain, "{format} {value:?}");
                assert_eq!(fast_f32, plain, "{format} {value:?}");
            }
        }
        // Too short an element goes the layout's way (zeros past its end).
        assert_eq!(read(R8G8B8A8_UNORM, &[255, 255]), read_by_layout(R8G8B8A8_UNORM, &[255, 255]));
    }

    #[test]
    fn unorm_colours_round_trip_in_rgba_and_bgra_order() {
        let mut bytes = [0u8; 4];
        write_f32(R8G8B8A8_UNORM, [1.0, 0.5, 0.0, 1.0], &mut bytes);
        assert_eq!(bytes, [255, 128, 0, 255]);
        write_f32(B8G8R8A8_UNORM, [1.0, 0.5, 0.0, 1.0], &mut bytes);
        assert_eq!(bytes, [0, 128, 255, 255]);
        let back = read_f32(B8G8R8A8_UNORM, &bytes);
        assert_eq!(back[0], 1.0);
        assert!((back[1] - 128.0 / 255.0).abs() < 1e-6);
        assert_eq!(back[2], 0.0);
    }

    #[test]
    fn missing_components_read_as_zero_and_alpha_one() {
        let bytes = 7.5f32.to_le_bytes();
        assert_eq!(read_f32(R32_FLOAT, &bytes), [7.5, 0.0, 0.0, 1.0]);
        let mut two = [0u8; 8];
        two[..4].copy_from_slice(&1.0f32.to_le_bytes());
        two[4..].copy_from_slice(&2.0f32.to_le_bytes());
        assert_eq!(read_f32(R32G32_FLOAT, &two), [1.0, 2.0, 0.0, 1.0]);
        assert_eq!(read(R32_UINT, &5u32.to_le_bytes()), [5, 0, 0, 1]);
    }

    #[test]
    fn integers_and_signed_normalized() {
        assert_eq!(read(R8G8B8A8_SINT, &[0xFF, 1, 0x80, 0]), [u32::MAX, 1, (-128i32) as u32, 0]);
        let snorm = read_f32(R8G8_SNORM, &[0x81, 0x7F]);
        assert_eq!(snorm[0], -1.0);
        assert_eq!(snorm[1], 1.0);
        let mut out = [0u8; 2];
        write(R16_UINT, [0x1_2345, 0, 0, 0], &mut out);
        assert_eq!(u16::from_le_bytes(out), 0x2345);
    }

    #[test]
    fn half_floats() {
        for v in [0.0f32, 1.0, -2.5, 0.5, 65504.0, 1.0e-5] {
            let back = half_to_f32(f32_to_half(v));
            assert!((back - v).abs() <= v.abs() * 1e-3 + 1e-7, "{v} -> {back}");
        }
        assert_eq!(f32_to_half(1.0), 0x3C00);
        assert!(half_to_f32(0x7C00).is_infinite());
    }

    #[test]
    fn packed_formats() {
        // R10G10B10A2: r in the low bits.
        let v = 1023u32 | (512 << 10) | (3 << 30);
        let c = read_f32(R10G10B10A2_UNORM, &v.to_le_bytes());
        assert_eq!(c[0], 1.0);
        assert!((c[1] - 512.0 / 1023.0).abs() < 1e-6);
        assert_eq!(c[2], 0.0);
        assert_eq!(c[3], 1.0);
        // B5G6R5: blue in the low bits.
        let c = read_f32(B5G6R5_UNORM, &0xF800u16.to_le_bytes());
        assert_eq!(c, [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn depth_and_stencil_share_d24s8() {
        let mut texel = [0u8; 4];
        write_stencil(D24_UNORM_S8_UINT, 0x5A, &mut texel);
        write_depth(D24_UNORM_S8_UINT, 1.0, &mut texel);
        assert_eq!(texel, [0xFF, 0xFF, 0xFF, 0x5A]);
        assert_eq!(read_depth(D24_UNORM_S8_UINT, &texel), 1.0);
        assert_eq!(read_stencil(D24_UNORM_S8_UINT, &texel), 0x5A);
        let mut d = [0u8; 4];
        write_depth(D32_FLOAT, 0.25, &mut d);
        assert_eq!(read_depth(D32_FLOAT, &d), 0.25);
    }

    #[test]
    fn srgb_is_linear_to_shaders() {
        let c = read_f32(R8G8B8A8_UNORM_SRGB, &[188, 0, 255, 128]);
        assert!((c[0] - 0.5).abs() < 0.01, "{c:?}");
        assert_eq!(c[2], 1.0);
        assert!((c[3] - 128.0 / 255.0).abs() < 1e-6);
        let mut out = [0u8; 4];
        write_f32(R8G8B8A8_UNORM_SRGB, [0.5, 0.0, 1.0, 1.0], &mut out);
        assert_eq!(out[0], 188);
    }
}
