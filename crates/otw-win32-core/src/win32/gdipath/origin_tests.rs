//! A DC's scale, stretch, flip and turn do not depend on where its
//! origins are (#1396): every place that reads them takes the linear part
//! of the world transform and the mapping from the extents and the
//! transform's coefficients ([`vector_to_device`]), never from two
//! device points' difference, whose large or fractional origin would eat
//! the low bits (a scale of 2/3 read at the viewport origin (40, 10)
//! came out a hair over 2/3, and MS Sans Serif's "Ab cd" placed 13 12 3
//! 11 12 where Windows has 14 12 6 10 12). Each test asserts the answer
//! at the origin 0 at a set of origins.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::gdi::{mirror::LAYOUT_RTL, LogFont};

/// Viewport origins, window origins and world translations (the last
/// two fractional) a DC is put at.
const ORIGINS: [((i32, i32), (i32, i32), (f32, f32)); 6] = [
    ((40, 10), (0, 0), (0.0, 0.0)),
    ((-3000, 7), (0, 0), (0.0, 0.0)),
    ((100_000, 100_000), (0, 0), (0.0, 0.0)),
    ((0, 0), (-77, 12_345), (0.0, 0.0)),
    ((0, 0), (0, 0), (0.3, -7.77)),
    ((40, 10), (3, -5), (1234.5678, 0.0625)),
];

/// DCs that scale (MM_ANISOTROPIC by its extents, a world transform in
/// GM_ADVANCED), stretch, flip, turn, and are mirrored.
fn dcs() -> Vec<DcAttrs> {
    let make = |window: (i32, i32), viewport: (i32, i32), world: [f32; 4], advanced: bool, layout: u32| {
        let mut a = DcAttrs { map_mode: 8, window_ext: window, viewport_ext: viewport, advanced, layout, layout_width: 300, ..DcAttrs::default() };
        a.world[..4].copy_from_slice(&world);
        a
    };
    let id = [1.0, 0.0, 0.0, 1.0];
    let (s, c) = (30f32.to_radians().sin(), 30f32.to_radians().cos());
    vec![
        make((3, 3), (2, 2), id, false, 0),
        make((2, 2), (3, 3), id, false, 0),
        make((7, 11), (5, -3), id, false, 0),
        make((1, 1), (1, 1), [1.45, 0.0, 0.0, 1.45], true, 0),
        make((3, 3), (2, 2), [2.0, 0.0, 0.0, -2.0], true, 0),
        make((1, 1), (1, 1), [c, s, -s, c], true, 0),
        make((5, 7), (3, 2), [0.7, 0.0, 0.0, 1.3], true, 0),
        make((3, 3), (2, 2), id, false, LAYOUT_RTL),
    ]
}

/// `dc` with its origins and translation from [`ORIGINS`].
fn moved(dc: &DcAttrs, (viewport, window, (dx, dy)): ((i32, i32), (i32, i32), (f32, f32))) -> DcAttrs {
    let mut a = dc.clone();
    (a.viewport_org, a.window_org, a.world[4], a.world[5]) = (viewport, window, dx, dy);
    a
}

/// Every DC at every origin, with the same DC at the origin 0.
fn each(mut check: impl FnMut(&DcAttrs, &DcAttrs, String)) {
    for (k, dc) in dcs().iter().enumerate() {
        for origin in ORIGINS {
            check(dc, &moved(dc, origin), format!("dc {k} at {origin:?}"));
        }
    }
}

#[test]
fn the_linear_part_is_the_same_at_every_origin() {
    each(|zero, at, what| {
        assert_eq!(linear(at), linear(zero), "{what}");
        assert_eq!(vector_to_device(at, 3.5, -2.25), vector_to_device(zero, 3.5, -2.25), "{what}");
    });
    // The scale of 2/3 is the nearest float to 2/3, not a hair over.
    let d3 = moved(&dcs()[0], ORIGINS[0]);
    assert_eq!(linear(&d3), [2.0f32 / 3.0, 0.0, 0.0, 2.0 / 3.0]);
    // A mirrored DC negates x, and only x.
    assert_eq!(linear(&dcs()[7]), [-2.0f32 / 3.0, 0.0, 0.0, 2.0 / 3.0]);
}

#[test]
fn a_raster_fonts_size_on_the_device_is_the_same_at_every_origin() {
    let font = LogFont {
        height: 0,
        width: 0,
        escapement: 0,
        weight: 400,
        italic: false,
        underline: false,
        strike: false,
        charset: 0,
        pitch: 0,
        quality: 0,
        orientation: 0,
        out_precision: 0,
        clip_precision: 0,
        face: b"MS Sans Serif".to_vec(),
    };
    each(|zero, at, what| {
        let (a, b) = (font.clone().on_device(at), font.clone().on_device(zero));
        assert_eq!((a.font, a.across, a.up), (b.font, b.across, b.up), "{what}");
        let (a, b) = (font.clone().on_dc(at), font.clone().on_dc(zero));
        assert_eq!(a, b, "{what}");
    });
}

#[test]
fn a_truetype_fonts_scale_stretch_and_flip_are_the_same_at_every_origin() {
    use crate::win32::ttfont::{device_flip, device_scale, device_stretched};
    each(|zero, at, what| {
        assert_eq!(device_scale(at), device_scale(zero), "{what}");
        assert_eq!(device_stretched(at), device_stretched(zero), "{what}");
        assert_eq!(device_flip(at), device_flip(zero), "{what}");
        assert_eq!(turns(at), turns(zero), "{what}");
        assert_eq!(box_axes(at), box_axes(zero), "{what}");
    });
}

#[test]
fn a_pens_device_width_is_the_same_at_every_origin() {
    each(|zero, at, what| {
        for width in [1, 2, 3, 7, 9, 16] {
            assert_eq!(at.pen_size(width), zero.pen_size(width), "{what} width {width}");
            assert_eq!(at.pen_radius(width), zero.pen_radius(width), "{what} width {width}");
            assert_eq!(inside_moves(at, width), inside_moves(zero, width), "{what} width {width}");
        }
    });
}

#[test]
fn an_inside_frames_box_moves_the_same_at_every_origin() {
    let device_box = [(10.25, 20.5), (70.0, 61.75)];
    each(|zero, at, what| {
        for inset in [0.5, 1.5, 3.5, 4.5] {
            assert_eq!(inset_box(at, device_box, inset), inset_box(zero, device_box, inset), "{what} inset {inset}");
            for clockwise in [false, true] {
                assert_eq!(inside_offsets(at, inset, 40.0, 30.0, clockwise), inside_offsets(zero, inset, 40.0, 30.0, clockwise), "{what} inset {inset}");
            }
        }
    });
}

#[test]
fn a_round_rects_corners_are_sized_the_same_at_every_origin() {
    // Corners of 4 at 2/3 are 2.67 pixels, more than two: with the window
    // origin at 2 the device points (0,0) and (4,4) were -1 and 1 apart,
    // two pixels, and made a Rectangle.
    let d3 = &dcs()[0];
    for origin in [((0, 0), (0, 0), (0.0, 0.0)), ((0, 0), (2, 2), (0.0, 0.0)), ((40, 10), (1, 1), (0.0, 0.0))] {
        let at = moved(d3, origin);
        assert!(shape_path(&at, "RoundRect", &[0, 0, 30, 30, 4, 4], Frame::Pen).is_some(), "{origin:?}");
        assert!(shape_path(&at, "RoundRect", &[0, 0, 30, 30, 3, 3], Frame::Pen).is_none(), "{origin:?}");
    }
}
