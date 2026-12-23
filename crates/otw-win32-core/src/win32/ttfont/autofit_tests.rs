//! The light fit (#1766).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::*;
use super::*;

fn segoe(weight: i32, height: i32, quality: u8) -> Option<Font> {
    let lf = LogFont { height, width: 0, escapement: 0, weight, italic: false, underline: false, strike: false, charset: 1, pitch: 0, quality, orientation: 0, out_precision: 0, clip_precision: 0, face: b"Segoe UI".to_vec() };
    Font::realize_in(fonts::db(), &State::default(), &lf).filter(|f| f.face.family == "Selawik")
}

/// A rectangle from (l, b) to (r, t), clockwise as TrueType's outer
/// contours run (y up).
fn rect(l: f64, b: f64, r: f64, t: f64) -> Vec<(f64, f64, bool)> {
    vec![(l, b, true), (l, t, true), (r, t, true), (r, b, true)]
}

#[test]
fn a_coordinate_moves_as_the_fitted_ones_around_it() {
    let anchors = ordered(vec![(4.0, 5.0), (1.0, 1.0), (2.0, 1.5), (3.0, 1.2)]);
    // (3.0 would fold back under 2.0's 1.5: left out.)
    assert_eq!(anchors, [(1.0, 1.0), (2.0, 1.5), (4.0, 5.0)]);
    assert_eq!([mapped(&anchors, 0.5), mapped(&anchors, 1.5), mapped(&anchors, 3.0), mapped(&anchors, 6.0)], [0.5, 1.25, 3.25, 7.0]);
    assert_eq!(mapped(&[], 2.5), 2.5);
}

/// A stem keeps the face's width at the size, rounded to the grid, and
/// lands on it about its centre: a pixel (1.3 to 2.6 becomes 1 to 2), or
/// with ClearType a third (4 subpixels, from 1 1/3).
#[test]
fn a_vertical_stem_goes_to_the_grid() {
    let zones = Zones { blues: vec![(0.0, 0.0)], stem: 1.3, bar: 1.0 };
    let stem: Contours = vec![rect(1.3, 0.0, 2.6, 8.0)];
    let xs = |c: &Contours| {
        let mut v: Vec<f64> = c[0].iter().map(|p| p.0).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        v.iter().map(|x| (x * 1e6).round() / 1e6).collect::<Vec<f64>>()
    };
    assert_eq!(xs(&fit(&stem, &zones, 1.0, 1.0)), [1.0, 2.0]);
    let third = xs(&fit(&stem, &zones, 1.0, 1.0 / 3.0));
    assert!((third[0] - 4.0 / 3.0).abs() < 1e-6 && (third[1] - 8.0 / 3.0).abs() < 1e-6, "{third:?}");
    // A stem far from the face's width keeps its own, rounded.
    let wide: Contours = vec![rect(1.3, 0.0, 4.4, 8.0)];
    assert_eq!(xs(&fit(&wide, &Zones { blues: vec![(0.0, 0.0)], stem: 1.3, bar: 1.0 }, 1.0, 1.0)), [1.0, 4.0]);
}

/// The x-height and the baseline go to whole rows, an overshoot under
/// half a pixel onto its row, and a bowl's top a whole row thick under it.
#[test]
fn zones_and_horizontal_stems_go_to_rows() {
    // x-height 7.7, round letters 0.2 over it and under the baseline.
    let zones = Zones { blues: vec![(0.0, -0.2), (7.7, 7.9)], stem: 1.3, bar: 1.2 };
    // A bar 7.9 down to 6.7 (in the zone at its top), one 3.2 to 4.4 (on
    // its own), and a base -0.2 to 1.0.
    let shapes: Contours = vec![rect(0.0, 6.7, 5.0, 7.9), rect(0.0, 3.2, 5.0, 4.4), rect(0.0, -0.2, 5.0, 1.0)];
    let fitted = fit(&shapes, &zones, 1.0, 1.0);
    let ys = |c: &Vec<(f64, f64, bool)>| {
        let mut v: Vec<f64> = c.iter().map(|p| p.1).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        v.iter().map(|x| (x * 1e6).round() / 1e6).collect::<Vec<f64>>()
    };
    assert_eq!(ys(&fitted[0]), [7.0, 8.0]);
    assert_eq!(ys(&fitted[1]), [3.0, 4.0]);
    assert_eq!(ys(&fitted[2]), [0.0, 1.0]);
}

/// OTW's Segoe UI at the App Center's sizes: every vertical stem of the
/// fitted lowercase stands on a pixel's edge (a third's with ClearType)
/// and the straight stems are all one width; the advances, TEXTMETRIC
/// and GetGlyphOutline's boxes are those of the unfitted font.
#[test]
fn selawik_standing_in_for_segoe_ui_has_even_stems() {
    let Some(probe) = segoe(400, -15, 4) else {
        eprintln!("skipping: Selawik is not in the fonts folder");
        return;
    };
    assert!(probe.fit);
    for height in [-13, -15, -16] {
        for (quality, grid) in [(4u8, 1.0), (5, 1.0 / 3.0)] {
            let font = segoe(400, height, quality).unwrap();
            let mut plain = font.clone();
            plain.fit = false;
            let ppem = font.fit_em().unwrap();
            let mut widths = Vec::new();
            for c in "lnmhu".chars() {
                let glyph = font.glyph(c as u32);
                let contours = font.whole_em_outline(glyph).unwrap();
                let fitted = fitted(&font.data, glyph, ppem, quality == 5, &contours);
                for (l, r) in stems(&edges(&fitted, true, 0.4), true, 3.0) {
                    // (A curve's near-upright side within a tenth of the grid.)
                    let on = |v: f64| ((v / grid) - (v / grid).round()).abs() < 0.1;
                    assert!(on(l) && on(r), "{c} at {height}, lfQuality {quality}: a stem from {l} to {r}");
                    widths.push(((r - l) / grid).round() as i32);
                }
                assert_eq!(font.advance(glyph), plain.advance(glyph));
                let (a, b) = (font.glyph_metrics(glyph, None, false), plain.glyph_metrics(glyph, None, false));
                assert_eq!((a.black, a.origin, a.increment), (b.black, b.origin, b.increment), "{c}");
            }
            let first = widths.iter().copied().filter(|&w| w <= 2 * (if quality == 5 { 3 } else { 1 })).min().unwrap();
            let straight = widths.iter().filter(|&&w| w <= first + 1).all(|&w| w == first);
            assert!(straight, "{height} {quality}: {widths:?}");
            assert_eq!(font.text_metrics().height, plain.text_metrics().height);
        }
    }
    // Selawik by its own name, and a face with programs, are not fitted.
    let lf = |name: &[u8]| LogFont { height: -15, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 1, pitch: 0, quality: 4, orientation: 0, out_precision: 0, clip_precision: 0, face: name.to_vec() };
    assert!(!Font::realize_in(fonts::db(), &State::default(), &lf(b"Selawik")).unwrap().fit);
    assert!(!Font::realize_in(fonts::db(), &State::default(), &lf(b"Arial")).unwrap().fit);
}
