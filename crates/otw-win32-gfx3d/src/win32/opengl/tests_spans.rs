//! Triangles shaded many pixels at a time (`shading::spans`, #2140):
//! pixel for pixel the pictures the quads draw and the ones a fragment at
//! a time does: egui's frames, blends of every kind, clip rectangles,
//! clear and opaque texels, triangles' edges; and the draws that stay
//! with the quads.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::bands::{blended, ALWAYS_BANDS, NO_BANDS, PREMULTIPLIED};
use super::context::*;
use super::shading::spans::{premultiplied, NO_SPANS, SPAN_DRAWS};
use super::shading::{ShadedVertex, FRAGMENT_AT_A_TIME, NO_PLAIN};
use super::tests_egui::{draw_frame, egui_context, egui_frame, egui_linear_fs, rect, vertex, Settings, EGUI_FS};

/// How a frame is shaded.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// Many pixels at a time, on one thread or in bands.
    Spans,
    SpansInBands,
    Quads,
    Fragments,
}

/// `draw` into a context of egui's (`fs`, `s`) of `w` x `h`: the picture
/// and how many of its draws were shaded many pixels at a time.
fn picture(way: Way, fs: &str, s: Settings, (w, h): (u32, u32), draw: &dyn Fn(&mut Context)) -> (Vec<u32>, u32) {
    let set = |on: bool| {
        FRAGMENT_AT_A_TIME.with(|f| f.set(on && way == Way::Fragments));
        NO_SPANS.with(|f| f.set(on && matches!(way, Way::Quads | Way::Fragments)));
        NO_BANDS.with(|f| f.set(on && matches!(way, Way::Quads | Way::Fragments)));
        ALWAYS_BANDS.with(|f| f.set(on && way == Way::SpansInBands));
    };
    set(true);
    SPAN_DRAWS.with(|n| n.set(0));
    let mut c = egui_context(w, h, fs, way == Way::Fragments, s);
    // Something to blend with, its alpha too.
    c.color = (0..w * h).map(|i| i.wrapping_mul(2_654_435_761)).collect();
    draw(&mut c);
    set(false);
    (c.color, SPAN_DRAWS.with(core::cell::Cell::get))
}

/// Every way draws the same; `wide` draws are shaded many pixels at a
/// time. The picture.
fn same(name: &str, fs: &str, s: Settings, size: (u32, u32), wide: u32, draw: &dyn Fn(&mut Context)) -> Vec<u32> {
    let (expected, none) = picture(Way::Fragments, fs, s, size, draw);
    assert_eq!(none, 0);
    for way in [Way::Quads, Way::Spans, Way::SpansInBands] {
        let (picture, draws) = picture(way, fs, s, size, draw);
        let differ = picture.iter().zip(&expected).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "{name}, {way:?}: {differ} pixels differ");
        assert_eq!(draws, if way == Way::Quads { 0 } else { wide }, "{name}, {way:?}");
    }
    expected
}

#[test]
fn eguis_frames_are_the_quads_pictures() {
    let (w, h) = (150, 110);
    let mut settings = vec![Settings::default(), Settings { dithering: false, ..Settings::default() }];
    settings.extend([(0x2600, 0x812F), (0x2601, 0x2901), (0x2601, 0x8370), (0x2601, 0x812D)].map(|(filter, wrap)| Settings { filter, wrap, ..Settings::default() }));
    for fs in [EGUI_FS.to_string(), egui_linear_fs()] {
        for &s in &settings {
            same(&format!("{s:?}"), &fs, s, (w, h), 4, &|c| {
                let meshes = egui_frame(c, w, h, 240);
                draw_frame(c, &meshes);
            });
        }
    }
    // Its own filtering fetches texels: with the quads as before.
    let own = Settings { predictable: Some(0), ..Settings::default() };
    same("own filtering", EGUI_FS, own, (w, h), 0, &|c| {
        let meshes = egui_frame(c, w, h, 60);
        draw_frame(c, &meshes);
    });
}

#[test]
fn textures_that_are_not_plain_are_sampled_as_before() {
    let (w, h) = (90, 70);
    let frame = |c: &mut Context| {
        let meshes = egui_frame(c, w, h, 60);
        draw_frame(c, &meshes);
    };
    let plain = same("plain", EGUI_FS, Settings::default(), (w, h), 4, &frame);
    NO_PLAIN.with(|n| n.set(true));
    let through = picture(Way::Spans, EGUI_FS, Settings::default(), (w, h), &frame);
    NO_PLAIN.with(|n| n.set(false));
    assert_eq!(through, (plain, 4));
}

/// Triangles at uneven places, one over another, small, thin, sharing
/// edges, wound both ways, one past the window (clipped); tinted from
/// opaque to clear, over the atlas's opaque, partly clear and clear texels.
fn uneven(c: &Context, w: u32, h: u32) -> Vec<ShadedVertex> {
    let (wf, hf) = (w as f32, h as f32);
    let mut m = Vec::new();
    rect(c, &mut m, (3.25, 2.5, wf * 0.8, hf * 0.7), (0.0, 0.0, 0.0, 0.0), [0xFF20_4060; 4]);
    rect(c, &mut m, (wf * 0.2, hf * 0.3, wf - 1.5, hf - 0.5), (0.1, 0.1, 0.4, 0.7), [0xFFFF_FFFF, 0x8040_8020, 0x0000_0000, 0x4040_4040]);
    let corners = [(0.37, 0.61), (0.83, 0.04), (0.41, 0.93), (0.95, 0.11), (0.09, 0.97), (0.53, 0.71), (0.1, 0.2), (0.9, 0.21), (0.5, 0.205), (0.4, 0.5), (1.3, 0.45), (0.6, -0.2)];
    for (i, &(x, y)) in corners.iter().enumerate() {
        m.push(vertex(c, (x * wf, y * hf), (x, y * 0.5), [0xFF10_80F0, 0x7F7F_7F7F, 0x2000_1020][i % 3]));
    }
    for k in 0..40 {
        // A fan of slivers around a point, each sharing its sides.
        let turn = |k: i32| (k as f32 * core::f32::consts::TAU / 40.0).sin_cos();
        let ((s0, c0), (s1, c1)) = (turn(k), turn(k + 1));
        let centre = (wf * 0.6 + 0.5, hf * 0.5 + 0.5);
        for (dx, dy) in [(0.0, 0.0), (c0, s0), (c1, s1)] {
            m.push(vertex(c, (centre.0 + dx * hf * 0.3, centre.1 + dy * hf * 0.3), (0.0, 0.0), 0x6060_3020));
        }
    }
    m
}

#[test]
fn every_blend_is_the_one_a_fragment_gets() {
    let size = (61, 47);
    // GL's source and destination factors, colour then alpha.
    let blends = [
        (1, 0x0303, 0x0305, 1),
        (1, 0x0303, 1, 0x0305),
        (0x0302, 0x0303, 1, 0x0303),
        (1, 1, 1, 1),
        (0x0306, 0, 0x0304, 0),
        (0x0307, 0x0301, 0, 0x0302),
        (0x8001, 0x8002, 0x8003, 0x8004),
        (0x0308, 1, 1, 0),
    ];
    let mut pictures: Vec<Vec<u32>> = Vec::new();
    for (sc, dc, sa, da) in blends {
        pictures.push(same(&format!("{sc:#x} {dc:#x} {sa:#x} {da:#x}"), EGUI_FS, Settings::default(), size, 1, &|c| {
            c.command(Cmd::BlendFunc(sc, dc, sa, da));
            let m = uneven(c, size.0, size.1);
            c.draw_program(GL_TRIANGLES, &m);
        }));
    }
    pictures.push(same("not blended", EGUI_FS, Settings::default(), size, 1, &|c| {
        c.command(Cmd::Enable(GL_BLEND, false));
        let m = uneven(c, size.0, size.1);
        c.draw_program(GL_TRIANGLES, &m);
    }));
    for (i, a) in pictures.iter().enumerate() {
        assert!(pictures[i + 1..].iter().all(|b| a != b), "blend {i} drew as another");
    }
}

#[test]
fn clip_rectangles_cut_rows_anywhere() {
    let size = (75, 43);
    for scissor in [[0, 0, 75, 43], [3, 5, 39, 27], [7, 11, 32, 9], [40, 1, 33, 40], [10, 10, 1, 33], [0, 21, 75, 1], [20, 20, 0, 10], [-5, -5, 30, 30]] {
        // (An empty rectangle draws nothing, whichever way is asked for.)
        same(&format!("{scissor:?}"), EGUI_FS, Settings::default(), size, 1, &|c| {
            c.command(Cmd::Enable(GL_SCISSOR_TEST, true));
            c.command(Cmd::Scissor(scissor));
            let m = uneven(c, size.0, size.1);
            c.draw_program(GL_TRIANGLES, &m);
        });
    }
}

#[test]
fn draws_with_depth_or_alpha_tests_stay_with_the_quads() {
    let size = (61, 47);
    for (name, state) in [("depth", GL_DEPTH_TEST), ("alpha", GL_ALPHA_TEST)] {
        same(name, EGUI_FS, Settings::default(), size, 0, &|c| {
            c.command(Cmd::AlphaFunc(0x0204, 0.3));
            c.command(Cmd::DepthFunc(0x0203));
            c.command(Cmd::Enable(state, true));
            let m = uneven(c, size.0, size.1);
            c.draw_program(GL_TRIANGLES, &m);
        });
    }
}

#[test]
fn a_row_of_premultiplied_colours_blends_as_each_pixel_does() {
    let values = [0.0, -0.0, 1.0e-9, 0.001, 0.25, 0.5, 0.501_960_8, 0.75, 0.999, 1.0, 1.7, -3.0, f32::INFINITY, f32::NAN];
    // Every pair of an alpha and a byte below it, in rows of 14.
    for under in 0..=255u32 {
        for &a in &values {
            let color = |l: usize| [values[l], values[(l * 5 + 3) % values.len()], a * values[l], a];
            let columns: [Vec<u32>; 4] = core::array::from_fn(|c| (0..values.len()).map(|l| color(l)[c].to_bits()).collect());
            let below = |l: usize| under << 24 | (under ^ 0xFF) << 16 | (under * 7 + l as u32 & 0xFF) << 8 | under;
            let mut row: Vec<u32> = (0..values.len()).map(below).collect();
            premultiplied(columns.each_ref().map(|c| c.as_slice()), &mut row);
            for (l, &pixel) in row.iter().enumerate() {
                let one = blended(&PREMULTIPLIED, false, color(l).map(|c| c.clamp(0.0, 1.0)), below(l), [0.0; 4]);
                assert_eq!(pixel, one, "{:?} over {:#010x}", color(l), below(l));
            }
        }
    }
}
