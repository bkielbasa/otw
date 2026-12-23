//! A face made bold where the font has no bold of its own (#1763).
//!
//! GetGlyphOutline(GGO_NATIVE) gives such a face's outline widened, not
//! the outline twice a pixel apart. Measured (scripts/windows-oracle/fontink.c round
//! `cleartype1766`, Windows Server 2025 and 2022, run 51411068667, with
//! only selawk.ttf of Selawik's files): GGO_NATIVE of Selawik at weight
//! 600 and 700 is the outline at 400 with every point on a stretch of the
//! contour that runs down the page (its ink to the left: a stem's right
//! side, a bowl's right half outside and left half inside) a pixel to the
//! right, at -16 and at -32 alike ('l' 83..165 64ths becomes 83..229;
//! 'H' 178 and 633 become 242 and 697, 94 and 549 stay); the points of a
//! flat top or bottom stay. The one exception the round shows: a point
//! moving towards the next point of the contour, which stays and lies on
//! its row (the counter of 'o' closing at its bottom), moves five eighths
//! of the way there instead (252 to 284 at -16, 504 to 567 at -32).
//!
//! The widths are a pixel wider (`Font::bold`). The smoothed pixels are
//! not the widened outline's but the regular glyph's levels, each pixel
//! also given its left neighbour's (`ttscan::Levels::bolder`): every level
//! of GGO_GRAY8_BITMAP of 'l', 'H' and 'o' at eight heights from -9 to
//! -32, and every pixel of "Firefox Browser 80%" in lfQuality 4 at -13
//! (`smooth_tests.rs`), as Windows'. What drew Selawik at 600 unlike
//! Windows was the face: GDI takes the regular face at 600, not the
//! nearer Selawik Bold (`find_in`). Replayed by `bold_tests.rs`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The outline (64ths of a pixel, y up the page) emboldened by `by`
/// 64ths along the baseline, as Windows does.
pub fn emboldened(contours: &[Vec<(i32, i32, bool)>], by: i32) -> Vec<Vec<(i32, i32, bool)>> {
    contours
        .iter()
        .map(|contour| {
            let n = contour.len();
            // Whether each point moves: an edge to or from it runs down.
            let moves: Vec<bool> = (0..n)
                .map(|i| {
                    let (prev, point, next) = (contour[(i + n - 1) % n], contour[i], contour[(i + 1) % n]);
                    point.1 < prev.1 || next.1 < point.1
                })
                .collect();
            (0..n)
                .map(|i| {
                    let (x, y, on) = contour[i];
                    if !moves[i] {
                        return (x, y, on);
                    }
                    let next = contour[(i + 1) % n];
                    let shift = if !moves[(i + 1) % n] && next.1 == y && next.0 > x && next.0 - x < by * 8 / 5 {
                        // Five eighths of the way to it, rounded.
                        ((next.0 - x) * 5 + 4) / 8
                    } else {
                        by
                    };
                    (x + shift, y, on)
                })
                .collect()
        })
        .collect()
}

/// `emboldened` of an outline in pixels (y up), through 64ths.
pub fn emboldened_pixels(contours: &[Vec<(f32, f32, bool)>]) -> Vec<Vec<(f32, f32, bool)>> {
    let sixty_fourths: Vec<Vec<(i32, i32, bool)>> = contours.iter().map(|c| c.iter().map(|&(x, y, on)| ((x * 64.0).round() as i32, (y * 64.0).round() as i32, on)).collect()).collect();
    emboldened(&sixty_fourths, 64).into_iter().map(|c| c.into_iter().map(|(x, y, on)| (x as f32 / 64.0, y as f32 / 64.0, on)).collect()).collect()
}

#[cfg(test)]
#[path = "bold_tests.rs"]
mod tests;
