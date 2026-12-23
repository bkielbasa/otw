//! Smooth edges for the window's round shapes (#1756). GDI's RoundRect
//! and Ellipse draw hard, stair-stepped edges, on Windows as on OTW: a
//! 9-pixel corner of a coloured tile on the dark background shows each
//! step. The painter draws a rounded rectangle's straight parts with
//! FillRect and its corners (and a round dot whole) from a disc of these
//! coverages, AlphaBlended in the fill colour.

/// How much of each pixel a disc of `diameter` pixels covers, row by row
/// from the top-left of its `diameter` x `diameter` square: 0 (outside)
/// to 255 (inside), from 8 x 8 samples a pixel. A rounded rectangle's
/// corner of radius r is a quarter of the disc of diameter 2r.
pub fn disc_coverage(diameter: i32) -> Vec<u8> {
    const SAMPLES: i32 = 8;
    let d = diameter.max(0);
    let r = d as f32 / 2.0;
    let mut out = Vec::with_capacity((d * d) as usize);
    for y in 0..d {
        for x in 0..d {
            let mut inside = 0;
            for j in 0..SAMPLES {
                for i in 0..SAMPLES {
                    let sx = x as f32 + (i as f32 + 0.5) / SAMPLES as f32 - r;
                    let sy = y as f32 + (j as f32 + 0.5) / SAMPLES as f32 - r;
                    if sx * sx + sy * sy <= r * r {
                        inside += 1;
                    }
                }
            }
            out.push(((inside * 255 + SAMPLES * SAMPLES / 2) / (SAMPLES * SAMPLES)) as u8);
        }
    }
    out
}

/// A colour (`COLORREF`) at `alpha` (0 to 255) as a premultiplied BGRA
/// pixel of a 32-bit DIB, what AlphaBlend with AC_SRC_ALPHA takes.
pub fn premultiplied(color: u32, alpha: u8) -> u32 {
    let a = u32::from(alpha);
    let ch = |shift: u32| (((color >> shift) & 0xFF) * a + 127) / 255;
    // COLORREF is 0x00BBGGRR; a DIB pixel 0xAARRGGBB.
    a << 24 | ch(0) << 16 | ch(8) << 8 | ch(16)
}

#[cfg(test)]
#[path = "shape_tests.rs"]
mod tests;
