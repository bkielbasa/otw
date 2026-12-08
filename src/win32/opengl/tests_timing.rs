//! Rasterizer timings (#199): single-sampled triangles, smooth and
//! depth-tested through the fixed function (what multisampling must
//! leave as fast as it was), and the same into a 4x framebuffer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;

fn draw_scene(c: &mut Context, n: u32) {
    for i in 0..n {
        let t = i as f32 * 0.37;
        c.command(Cmd::Begin(GL_TRIANGLES));
        for k in 0..3 {
            let a = t + k as f32 * 2.1;
            c.command(Cmd::Color([0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin(), 0.5, 1.0]));
            c.command(Cmd::Vertex([512.0 + 600.0 * a.cos(), 384.0 + 500.0 * a.sin(), (i % 7) as f32 * 0.1 - 0.3, 1.0]));
        }
        c.command(Cmd::End);
    }
}

/// The best of 7 runs of 100 big triangles at 1024x768.
fn time_scene(c: &mut Context) -> std::time::Duration {
    c.command(Cmd::MatrixMode(GL_PROJECTION));
    c.command(Cmd::MultMatrix(ortho(0.0, 1024.0, 0.0, 768.0, -1.0, 1.0)));
    c.command(Cmd::MatrixMode(GL_MODELVIEW));
    c.command(Cmd::Enable(GL_DEPTH_TEST, true));
    draw_scene(c, 20);
    let mut best = std::time::Duration::MAX;
    for _ in 0..7 {
        c.command(Cmd::Clear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT));
        let started = std::time::Instant::now();
        draw_scene(c, 100);
        best = best.min(started.elapsed());
    }
    best
}

#[test]
#[ignore = "a timing"]
fn timing_of_single_sampled_triangles() {
    let mut c = Context::new(1024, 768);
    eprintln!("TIMING single-sampled: 100 big triangles at 1024x768, best of 7: {:?}", time_scene(&mut c));
}
