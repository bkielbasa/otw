//! Draws shaded in bands of rows on several processors (#2140,
//! `context::bands`): pixel for pixel the picture (and depth) one thread
//! draws, for programs with derivatives, discards and mip levels, with
//! the depth and alpha tests, blending and a scissor on odd rows; egui's
//! frame with a dialog over it; the draws that stay on one thread; and
//! what an egui frame with heavy overdraw costs (`gl_bands_bench`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::bands::{cut, ALWAYS_BANDS, LAST_BANDS, NO_BANDS};
use super::context::*;
use super::shading::{spans::NO_SPANS, ShadedVertex, FRAGMENT_AT_A_TIME, QUADS};
use super::tests_egui::{draw_frame, egui_context, egui_frame, rect, Settings, EGUI_FS};
use super::tests_quads::{context, mipmapped, use_program, PROGRAMS};

/// How a draw is split: on one thread, or in bands of a few rows each.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Split {
    One,
    Bands,
}

fn split(how: Split) {
    NO_BANDS.with(|b| b.set(how == Split::One));
    ALWAYS_BANDS.with(|b| b.set(how == Split::Bands));
}

fn unsplit() {
    NO_BANDS.with(|b| b.set(false));
    ALWAYS_BANDS.with(|b| b.set(false));
}

/// `fs` over overlapping triangles at different depths into a 45x37
/// window: blended, depth- and alpha-tested, scissored to odd rows. The
/// colour and depth buffers, the quads run, and the bands of the last
/// draw.
fn draw(fs: &str, how: Split) -> (Vec<u32>, Vec<f32>, (u32, u32, u32), usize) {
    let (c, quads, bands) = draw_with(fs, how, &|_| {});
    (c.color, c.depth, quads, bands)
}

/// `draw` in the state `state` changes: the context after it.
fn draw_with(fs: &str, how: Split, state: &dyn Fn(&mut Context)) -> (Context, (u32, u32, u32), usize) {
    let (w, h) = (45, 37);
    split(how);
    QUADS.with(|n| n.set((0, 0, 0)));
    let mut c = context(w, h);
    mipmapped(&mut c, 32, 0x2703);
    c.command(Cmd::Enable(GL_TEXTURE_2D, true));
    use_program(&mut c, fs);
    state(&mut c);
    c.command(Cmd::ClearDepth(1.0));
    c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT));
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    c.command(Cmd::DepthFunc(0x0203)); // GL_LEQUAL
    c.command(Cmd::Enable(GL_ALPHA_TEST, true));
    c.command(Cmd::AlphaFunc(0x0204, 0.05)); // GL_GREATER
    c.command(Cmd::Enable(GL_BLEND, true));
    c.command(Cmd::BlendFunc(0x0302, 0x0303, 1, 0x0303));
    c.command(Cmd::Enable(GL_SCISSOR_TEST, true));
    c.command(Cmd::Scissor([3, 5, 39, 27]));
    let (wf, hf) = (w as f32, h as f32);
    let corners = [
        (0.37, 0.61, 0.3, 0.0, 0.0),
        (wf * 0.83, 1.29, -0.2, 1.0, 0.13),
        (wf * 0.41, hf * 0.93, 0.5, 0.31, 1.0),
        (wf * 0.95, hf * 0.11, -0.6, 0.9, 0.2),
        (wf * 0.09, hf * 0.97, 0.8, 0.0, 0.8),
        (wf * 0.53, hf * 0.71, 0.1, 0.6, 0.6),
        (wf * 0.1, hf * 0.2, 0.0, 0.2, 0.9),
        (wf * 0.9, hf * 0.3, 0.0, 0.8, 0.1),
        (wf * 0.5, hf * 0.99, 0.0, 0.4, 0.4),
        // A corner past the far plane: the triangle is clipped into a
        // polygon (every band takes it).
        (wf * 0.2, hf * 0.5, 1.6, 0.1, 0.7),
        (wf * 0.98, hf * 0.45, -0.3, 0.7, 0.3),
        (wf * 0.6, hf * 0.02, 0.2, 0.5, 0.9),
    ];
    c.command(Cmd::Begin(GL_TRIANGLES));
    for (i, &(x, y, z, s, t)) in corners.iter().enumerate() {
        c.command(Cmd::Color([s, t, (i % 3) as f32 * 0.5, 0.3 + (i % 4) as f32 * 0.2]));
        c.command(Cmd::TexCoord([s, t, s * t, 1.0]));
        c.command(Cmd::Vertex([x, y, z, 1.0]));
    }
    c.command(Cmd::End);
    let bands = LAST_BANDS.with(core::cell::Cell::get);
    unsplit();
    (c, QUADS.with(core::cell::Cell::get), bands)
}

#[test]
fn every_sample_of_a_draw_in_bands_is_as_one_thread_draws_it() {
    // PrusaSlicer's window has four samples a pixel (#2979).
    let to_coverage: &dyn Fn(&mut Context) = &|c| {
        c.set_window_samples(4);
        c.command(Cmd::Enable(GL_SAMPLE_ALPHA_TO_COVERAGE, true));
        c.command(Cmd::Enable(GL_SAMPLE_ALPHA_TO_ONE, true));
    };
    let masked: &dyn Fn(&mut Context) = &|c| {
        c.set_window_samples(4);
        c.command(Cmd::Enable(GL_SAMPLE_MASK, true));
        c.sample_mask = 0b1010;
    };
    let states: [(&str, &dyn Fn(&mut Context)); 4] = [("two", &|c| c.set_window_samples(2)), ("four", &|c| c.set_window_samples(4)), ("alpha to coverage", to_coverage), ("a mask", masked)];
    for (name, state) in states {
        for (i, (fs, _)) in PROGRAMS.iter().enumerate() {
            let ((bands, quads, n), (one, one_quads, none)) = (draw_with(fs, Split::Bands, state), draw_with(fs, Split::One, state));
            assert!(n >= 3 && none == 0, "{name}, program {i}: {n} bands");
            assert!(bands.color == one.color && bands.depth == one.depth, "{name}, program {i}: the first sample");
            let planes = bands.sample_buffers.as_ref().unwrap();
            assert!(!planes.planes.is_empty() && planes.planes[0].color.iter().filter(|&&p| p != 0).count() > 100, "{name}, program {i}");
            assert!(bands.sample_buffers == one.sample_buffers, "{name}, program {i}: the others");
            assert_eq!(quads, one_quads, "{name}, program {i}");
        }
    }
}

#[test]
fn a_draw_in_bands_is_the_picture_one_thread_draws() {
    for (i, (fs, _)) in PROGRAMS.iter().enumerate() {
        let (color, depth, quads, bands) = draw(fs, Split::Bands);
        let (one_color, one_depth, one_quads, none) = draw(fs, Split::One);
        assert!(bands >= 3, "program {i}: {bands} bands");
        assert_eq!(none, 0, "program {i}");
        assert!(quads.0 > 50, "program {i}: {quads:?} quads");
        let drawn = color.iter().filter(|&&p| p != 0).count();
        assert!(drawn > 300, "program {i}: {drawn} pixels drawn");
        let differ = color.iter().zip(&one_color).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "program {i} ({fs}): {differ} pixels differ");
        assert_eq!(depth, one_depth, "program {i}: depth");
        // The same quads, helper lanes and pixel lanes.
        assert_eq!(quads, one_quads, "program {i}");
    }
}

#[test]
fn many_small_triangles_on_few_pixels_draw_as_one_after_another() {
    // As PrusaSlicer's preview (#2979): 2,000 triangles of about a pixel,
    // over each other at different depths, back faces culled, in a corner
    // of 24 by 24 pixels of the window; not asked to be split.
    let draw = |one: bool, samples: u32| {
        if one {
            split(Split::One);
        }
        let mut c = context(64, 64);
        c.set_window_samples(samples);
        use_program(&mut c, "void main() { gl_FragColor = vec4(gl_Color.rgb * gl_FragCoord.z, 1.0); }");
        c.command(Cmd::ClearDepth(1.0));
        c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT));
        c.command(Cmd::Enable(GL_DEPTH_TEST, true));
        c.command(Cmd::Enable(GL_CULL_FACE, true));
        c.command(Cmd::Begin(GL_TRIANGLES));
        for i in 0..6000u32 {
            let (n, corner) = (i / 3, i % 3);
            let (x, y) = ((n * 37 % 211) as f32 * 0.107, (n * 53 % 199) as f32 * 0.113);
            // Every other one turned the other way.
            let (dx, dy) = [(0.0, 0.0), (1.9, 0.3), (0.4, 1.7)][if n % 2 == 0 { corner } else { 2 - corner } as usize];
            c.command(Cmd::Color([(n % 7) as f32 / 6.0, (n % 5) as f32 / 4.0, corner as f32 / 2.0, 1.0]));
            c.command(Cmd::Vertex([x + dx, y + dy, (n % 97) as f32 / 97.0 - 0.5, 1.0]));
        }
        c.command(Cmd::End);
        unsplit();
        (c.color, c.depth, c.sample_buffers)
    };
    for samples in [1, 4] {
        let few = draw(false, samples);
        assert!(few.0.iter().filter(|&&p| p & 0xFF_FFFF != 0).count() > 300);
        assert!(few == draw(true, samples), "{samples} samples");
    }
}

#[test]
fn bands_end_on_pairs_of_rows_and_cover_the_rows() {
    for (y0, y1, rows) in [(0, 652, 20), (3, 27, 8), (5, 6, 8), (1, 100, 0), (0, 37, 9), (7, 8000, 33)] {
        let bands = cut(y0, y1, rows);
        assert_eq!(bands.first().map(|b| b.0), Some(y0), "{y0}..{y1}");
        assert_eq!(bands.last().map(|b| b.1), Some(y1), "{y0}..{y1}");
        for pair in bands.windows(2) {
            assert_eq!(pair[0].1, pair[1].0);
            assert_eq!(pair[0].1 % 2, 0, "{y0}..{y1}: {bands:?}");
        }
        assert!(bands.iter().all(|b| b.1 > b.0));
        assert!(bands[..bands.len() - 1].iter().all(|b| b.1 - b.0 >= 7), "{bands:?}");
    }
}

#[test]
fn lines_and_points_stay_on_one_thread() {
    // A band takes triangles only.
    for mode in [GL_LINES, GL_POINTS] {
        split(Split::Bands);
        let mut c = context(40, 40);
        use_program(&mut c, PROGRAMS[5].0);
        c.command(Cmd::Begin(mode));
        for (x, y) in [(1.0, 1.0), (39.0, 30.0), (5.0, 38.0), (30.0, 2.0)] {
            c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
        }
        c.command(Cmd::End);
        assert_eq!(LAST_BANDS.with(core::cell::Cell::get), 0, "mode {mode}");
        unsplit();
        assert!(c.color.iter().any(|&p| p != 0));
    }
}

/// egui's frame with a modal dialog over it, as the Craft programs draw
/// one (#2140): the window dimmed, the dialog's soft shadow in rings of
/// low alpha, its panel, rows of text on it. Most pixels get 4 to 7
/// fragments.
fn dialog_frame(c: &Context, w: u32, h: u32, glyphs: usize) -> Vec<(Vec<ShadedVertex>, [i32; 4])> {
    let mut meshes = egui_frame(c, w, h, glyphs);
    let (wf, hf) = (w as f32, h as f32);
    let white = (0.0, 0.0, 0.0, 0.0);
    let mut m = Vec::new();
    rect(c, &mut m, (0.0, 0.0, wf, hf), white, [0x8000_0000; 4]);
    let (x0, y0, x1, y1) = (wf * 0.2, hf * 0.15, wf * 0.8, hf * 0.85);
    for k in (1..=12).rev() {
        let d = k as f32 * 2.5;
        rect(c, &mut m, (x0 - d, y0 - d + 4.0, x1 + d, y1 + d + 4.0), white, [0x1000_0000; 4]);
    }
    rect(c, &mut m, (x0, y0, x1, y1), white, [0xFF2A_2A2A; 4]);
    for g in 0..glyphs / 3 {
        let per_row = ((x1 - x0 - 40.0) / 7.5) as usize;
        let (x, y) = (x0 + 20.0 + (g % per_row) as f32 * 7.5 + 0.25, y0 + 30.0 + (g / per_row) as f32 * 16.0 + 0.6);
        if y + 13.0 > y1 {
            break;
        }
        let (u, v) = ((g * 7 % 240) as f32 / 256.0, (g * 13 % 112) as f32 / 128.0);
        rect(c, &mut m, (x, y, x + 7.0, y + 13.0), (u, v, u + 7.0 / 256.0, v + 13.0 / 128.0), [0xFFD0_D0D0; 4]);
    }
    meshes.push((m, [0, 0, w as i32, h as i32]));
    meshes
}

/// The dialog frame into a `w` x `h` window: a fragment at a time
/// (`before`), or a quad at a time split as `how` says.
fn dialog_picture(fs: &str, s: Settings, w: u32, h: u32, glyphs: usize, before: bool, how: Split) -> Vec<u32> {
    FRAGMENT_AT_A_TIME.with(|f| f.set(before));
    split(how);
    let mut c = egui_context(w, h, fs, before, s);
    let meshes = dialog_frame(&c, w, h, glyphs);
    draw_frame(&mut c, &meshes);
    unsplit();
    FRAGMENT_AT_A_TIME.with(|f| f.set(false));
    c.color
}

#[test]
fn an_egui_dialog_frame_is_the_same_in_bands() {
    let (w, h) = (150, 110);
    for dithering in [true, false] {
        let s = Settings { dithering, ..Settings::default() };
        let bands = dialog_picture(EGUI_FS, s, w, h, 240, false, Split::Bands);
        let one = dialog_picture(EGUI_FS, s, w, h, 240, false, Split::One);
        let before = dialog_picture(EGUI_FS, s, w, h, 240, true, Split::One);
        assert!(bands.iter().filter(|&&p| p != 0).count() > 12_000);
        assert_eq!(bands.iter().zip(&one).filter(|(a, b)| a != b).count(), 0, "{s:?}: bands against one thread");
        assert_eq!(bands.iter().zip(&before).filter(|(a, b)| a != b).count(), 0, "{s:?}: bands against a fragment at a time");
    }
}

#[test]
fn a_draw_of_a_few_thousand_pixels_is_split_when_there_are_processors() {
    // TextureCraft's dialog: panels and rows of text of 5k to 60k pixels
    // each (#2052).
    if crate::platform::parallel::threads() <= 1 {
        return;
    }
    unsplit();
    for (w, h, split) in [(90, 60, true), (60, 60, false)] {
        let mut c = context(w, h);
        use_program(&mut c, PROGRAMS[5].0);
        c.command(Cmd::Begin(GL_TRIANGLES));
        for (x, y) in [(0.0, 0.0), (w as f32, 0.0), (0.0, h as f32), (w as f32, 0.0), (w as f32, h as f32), (0.0, h as f32)] {
            c.command(Cmd::Vertex([x, y, 0.0, 1.0]));
        }
        c.command(Cmd::End);
        let bands = LAST_BANDS.with(core::cell::Cell::get);
        assert_eq!(bands > 0, split, "{w}x{h}: {bands} bands");
    }
}

#[test]
fn the_premultiplied_blend_is_the_general_ones_pixel_for_pixel() {
    use super::context::bands::{blended, PREMULTIPLIED};
    let values = [0.0, -0.0, 1.0e-9, 0.001, 0.25, 0.5, 0.501_960_8, 0.75, 0.999, 1.0, f32::NAN];
    let dsts = [0x0000_0000, 0xFFFF_FFFF, 0x8040_20FF, 0x00FF_0080, 0x7F7F_7F7F, 0x0102_0304, 0xFE01_80C0];
    let mut checked = 0;
    for &r in &values {
        for &g in &values[..5] {
            for &b in &values {
                for &a in &values {
                    // Clamped as the merge clamps a shaded colour.
                    let color = [r, g, b, a].map(|c: f32| c.clamp(0.0, 1.0));
                    for &dst in &dsts {
                        let general = blended(&PREMULTIPLIED, false, color, dst, [0.0; 4]);
                        let fast = blended(&PREMULTIPLIED, true, color, dst, [0.0; 4]);
                        assert_eq!(fast, general, "{color:?} over {dst:#010x}");
                        checked += 1;
                    }
                }
            }
        }
    }
    assert!(checked > 20_000);
    // A colour of zeros leaves the pixel as it was, every byte of it.
    for dst in (0..=255u32).map(|v| v * 0x0101_0101 ^ 0x00FF_00FF) {
        assert_eq!(blended(&PREMULTIPLIED, true, [0.0; 4], dst, [0.0; 4]), dst);
    }
}

/// egui's frames at the Craft programs' window size, on one thread and
/// in bands (`cargo test --profile profiling gl_bands_bench -- --ignored
/// --nocapture`; OTW_TRACE_GL_FRAMES=1 for the counts): the home screen,
/// the same with a dialog over it, and that in many smaller draws.
#[test]
#[ignore = "a benchmark: `cargo test --profile profiling gl_bands_bench -- --ignored --nocapture`"]
fn gl_bands_bench() {
    let (w, h) = (1024, 652);
    eprintln!("{} threads", crate::platform::parallel::threads());
    // Each frame a quad at a time on one thread and in bands (as before
    // `shading::spans`), and as draws go now, in turns: the host's other
    // work is spread over all of them alike.
    let ways = [("one thread, quads", Split::One, true), ("bands, quads", Split::Bands, true), ("now", Split::Bands, false)];
    for scene in ["home", "dialog", "rows"] {
        let mut best: Vec<Option<(f64, String, Vec<u32>)>> = vec![None; ways.len()];
        for _round in 0..5 {
            for (k, &(_, how, quads)) in ways.iter().enumerate() {
                NO_BANDS.with(|b| b.set(how == Split::One));
                NO_SPANS.with(|b| b.set(quads));
                let mut c = egui_context(w, h, EGUI_FS, false, Settings::default());
                let meshes = match scene {
                    "home" => egui_frame(&c, w, h, 3000),
                    "dialog" => dialog_frame(&c, w, h, 3000),
                    // Its triangles in about 40 draws (TextureCraft's: 55).
                    _ => dialog_frame(&c, w, h, 3000)
                        .into_iter()
                        .flat_map(|(m, scissor)| m.chunks((m.len() / 12).next_multiple_of(6).max(6)).map(|m| (m.to_vec(), scissor)).collect::<Vec<_>>())
                        .collect(),
                };
                let _ = super::profile::take();
                let started = std::time::Instant::now();
                draw_frame(&mut c, &meshes);
                let ms = started.elapsed().as_secs_f64() * 1e3;
                let line = super::profile::take();
                if best[k].as_ref().is_none_or(|b| ms < b.0) {
                    best[k] = Some((ms, line, c.color.clone()));
                }
            }
        }
        unsplit();
        NO_SPANS.with(|b| b.set(false));
        for (k, (name, ..)) in ways.iter().enumerate() {
            let (ms, line, picture) = best[k].as_ref().unwrap();
            eprintln!("{scene:6} {name:17} {ms:7.1} ms{line}");
            assert!(Some(picture) == best[0].as_ref().map(|b| &b.2), "{name} drew another picture");
        }
    }
}
