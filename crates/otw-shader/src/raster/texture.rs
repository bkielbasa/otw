//! Texture filtering shared by OpenGL and Direct3D: texel addressing
//! (repeat, mirror, clamp, border) and nearest or bilinear filtering of a
//! 2D image whose texels the caller fetches.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// What happens to coordinates outside [0, 1].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Address {
    Wrap,
    Mirror,
    Clamp,
    /// Outside, the border colour.
    Border,
    /// Mirrored once, then clamped.
    MirrorOnce,
}

impl Address {
    /// Direct3D's D3D11_TEXTURE_ADDRESS_MODE (1 wrap .. 5 mirror once).
    pub fn from_d3d(mode: u32) -> Address {
        match mode {
            2 => Address::Mirror,
            3 => Address::Clamp,
            4 => Address::Border,
            5 => Address::MirrorOnce,
            _ => Address::Wrap,
        }
    }

    /// OpenGL's GL_REPEAT, GL_CLAMP, GL_CLAMP_TO_EDGE, GL_CLAMP_TO_BORDER,
    /// GL_MIRRORED_REPEAT.
    pub fn from_gl(mode: u32) -> Address {
        match mode {
            0x2900 | 0x812F => Address::Clamp,
            0x812D => Address::Border,
            0x8370 => Address::Mirror,
            _ => Address::Wrap,
        }
    }
}

/// Texel `i` of `size` under the addressing mode; None for the border.
pub fn address(i: i32, size: i32, mode: Address) -> Option<i32> {
    if size <= 0 {
        return None;
    }
    Some(match mode {
        Address::Wrap => i.rem_euclid(size),
        Address::Clamp => i.clamp(0, size - 1),
        Address::Border => {
            if i < 0 || i >= size {
                return None;
            }
            i
        }
        Address::Mirror => {
            let period = i.rem_euclid(2 * size);
            if period < size {
                period
            } else {
                2 * size - 1 - period
            }
        }
        Address::MirrorOnce => {
            let i = if i < 0 { -1 - i } else { i };
            i.clamp(0, size - 1)
        }
    })
}

/// How a sampler filters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sampler {
    pub linear: bool,
    pub address_u: Address,
    pub address_v: Address,
    pub border: [f32; 4],
}

impl Default for Sampler {
    fn default() -> Self {
        Self { linear: true, address_u: Address::Wrap, address_v: Address::Wrap, border: [0.0; 4] }
    }
}

/// Sample a `width` x `height` image at normalized (u, v); `fetch` reads
/// texel (x, y). Generic over `fetch`, so that a caller's texel read is
/// compiled into the filter's loop (#1799: through `dyn`, the four reads
/// of a bilinear sample were four calls that could not be inlined).
#[inline]
pub fn sample_2d<F: Fn(i32, i32) -> [f32; 4] + ?Sized>(sampler: &Sampler, width: i32, height: i32, u: f32, v: f32, fetch: &F) -> [f32; 4] {
    if width <= 0 || height <= 0 || !u.is_finite() || !v.is_finite() {
        return sampler.border;
    }
    let texel = |x: i32, y: i32| match (address(x, width, sampler.address_u), address(y, height, sampler.address_v)) {
        (Some(x), Some(y)) => fetch(x, y),
        _ => sampler.border,
    };
    let (x, y) = (u * width as f32, v * height as f32);
    if !sampler.linear {
        return texel(x.floor() as i32, y.floor() as i32);
    }
    let (x, y) = (x - 0.5, y - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (x0, y0) = (x0 as i32, y0 as i32);
    let (a, b, c, d) = (texel(x0, y0), texel(x0 + 1, y0), texel(x0, y0 + 1), texel(x0 + 1, y0 + 1));
    let mut out = [0.0; 4];
    for i in 0..4 {
        let top = a[i] + (b[i] - a[i]) * fx;
        let bottom = c[i] + (d[i] - c[i]) * fx;
        out[i] = top + (bottom - top) * fy;
    }
    out
}

/// The 2x2 texels a bilinear sample of a `width` x `height` image at
/// (u, v) reads, as Direct3D's gather returns them: (x0, y1), (x1, y1),
/// (x1, y0), (x0, y0), addressed by the sampler (the border colour
/// outside).
pub fn gather_2d<F: Fn(i32, i32) -> [f32; 4] + ?Sized>(sampler: &Sampler, width: i32, height: i32, u: f32, v: f32, fetch: &F) -> [[f32; 4]; 4] {
    if width <= 0 || height <= 0 || !u.is_finite() || !v.is_finite() {
        return [sampler.border; 4];
    }
    let texel = |x: i32, y: i32| match (address(x, width, sampler.address_u), address(y, height, sampler.address_v)) {
        (Some(x), Some(y)) => fetch(x, y),
        _ => sampler.border,
    };
    let (x0, y0) = ((u * width as f32 - 0.5).floor() as i32, (v * height as f32 - 0.5).floor() as i32);
    [texel(x0, y0 + 1), texel(x0 + 1, y0 + 1), texel(x0 + 1, y0), texel(x0, y0)]
}

/// The texture coordinate of a cube map direction: face and (u, v).
pub fn cube_face(x: f32, y: f32, z: f32) -> (u32, f32, f32) {
    let (ax, ay, az) = (x.abs(), y.abs(), z.abs());
    let (face, sc, tc, ma) = if ax >= ay && ax >= az {
        if x >= 0.0 { (0, -z, -y, ax) } else { (1, z, -y, ax) }
    } else if ay >= az {
        if y >= 0.0 { (2, x, z, ay) } else { (3, x, -z, ay) }
    } else if z >= 0.0 {
        (4, x, -y, az)
    } else {
        (5, -x, -y, az)
    };
    let ma = if ma == 0.0 { 1.0 } else { ma };
    (face, (sc / ma + 1.0) * 0.5, (tc / ma + 1.0) * 0.5)
}

/// The level of detail from a coordinate's screen-space derivatives,
/// for a view of `dimension` (its SRV D3D11_SRV_DIMENSION) whose first
/// level is `size` texels: log2 of the longer of the two footprints, in
/// texels (-inf without derivatives).
pub fn implicit_lod(dimension: u32, ddx: [f32; 4], ddy: [f32; 4], size: (u32, u32, u32), coord: [f32; 4]) -> f32 {
    let (w, h, d) = (size.0 as f32, size.1 as f32, size.2 as f32);
    let length = |v: [f32; 4]| -> f32 {
        match dimension {
            // 1D (array): u only.
            2 | 3 => (v[0] * w).abs(),
            // 3D: u, v and w.
            8 => ((v[0] * w).powi(2) + (v[1] * h).powi(2) + (v[2] * d).powi(2)).sqrt(),
            // Cube: the direction's change over the face (its coordinates
            // are direction / major axis, halved).
            9 | 10 => {
                let major = coord[0].abs().max(coord[1].abs()).max(coord[2].abs()).max(f32::MIN_POSITIVE);
                (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() * w / (2.0 * major)
            }
            _ => ((v[0] * w).powi(2) + (v[1] * h).powi(2)).sqrt(),
        }
    };
    let rho = length(ddx).max(length(ddy));
    if rho.is_nan() { 0.0 } else { rho.log2() }
}
