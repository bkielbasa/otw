//! A frame shown again unchanged is not shaded again (#542): VLC's
//! redisplay of its last picture (glClear, the planes uploaded again, one
//! draw, SwapBuffers) through opengl32's calls, and each change that must
//! have it shaded as before.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use super::replay::{class, words_hash, Class, Physical};
use super::tests_video::{i420_context, vlc_quad};
use crate::win32::GuestMemory;

const W: u32 = 48;
const H: u32 = 34;
/// VLC's quad in the program's memory: position, then texture
/// coordinates, interleaved.
const QUAD: u32 = 0x0040_0000;
const PLANE: u32 = 0x0050_0000;
const OUT: u32 = 0x0060_0000;
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// A program's VLC output: an I420 frame drawn by VLC's shaders.
struct Vlc {
    ctx: crate::win32::ApiContext,
    memory: crate::win32::nt6::testing::Sparse,
    thread: u32,
}

impl Vlc {
    fn new(w: u32, h: u32) -> Vlc {
        let (ctx, memory) = crate::win32::nt6::testing::x64();
        let thread = memory.current_thread();
        let mut c = i420_context(w, h, false);
        let p = c.objects.programs.get(&c.program).unwrap();
        let locations = ["VertexPosition", "MultiTexCoord0", "MultiTexCoord1", "MultiTexCoord2"].map(|n| p.attrib_location(n) as usize);
        for (i, location) in locations.into_iter().enumerate() {
            c.default_vao.attribs[location] =
                super::objects::Attrib { enabled: true, size: 2, kind: 0x1406, stride: 16, pointer: u64::from(QUAD + if i == 0 { 0 } else { 8 }), ..Default::default() };
        }
        super::api::make_current(&ctx, thread, c);
        let mut vlc = Vlc { ctx, memory, thread };
        vlc.quad(1.0);
        vlc
    }

    /// The quad over the window, its corners scaled by `scale` (1: all of
    /// it).
    fn quad(&mut self, scale: f32) {
        let quad = [(-1.0f32, -1.0f32, 0.0f32, 0.0f32), (1.0, -1.0, 1.0, 0.0), (-1.0, 1.0, 0.0, 1.0), (1.0, 1.0, 1.0, 1.0)];
        let bytes: Vec<u8> = quad.iter().flat_map(|&(x, y, s, t)| [x * scale, y * scale, s, t].into_iter().flat_map(f32::to_le_bytes)).collect();
        self.memory.write_bytes(QUAD, &bytes).unwrap();
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        super::api::call(&self.ctx, &mut self.memory, name, args, false).map_or(0, |o| u64::from(o.value))
    }

    fn with<R>(&self, f: impl FnOnce(&mut Context) -> R) -> R {
        super::api::with_current(&self.ctx, self.thread, |c, _| f(c)).unwrap()
    }

    fn clear(&mut self, rgba: [f32; 4]) {
        let args = rgba.map(|v| u64::from(v.to_bits()));
        self.call("glClearColor", &args);
        self.call("glClear", &[u64::from(GL_COLOR_BUFFER_BIT)]);
    }

    fn draw(&mut self) {
        self.call("glDrawArrays", &[u64::from(GL_TRIANGLE_STRIP), 0, 4]);
    }

    /// Plane `unit` (texture `unit + 1`) uploaded again as luminance
    /// bytes, `poke` changing them first.
    fn upload(&mut self, unit: u32, poke: impl FnOnce(&mut Vec<u8>)) {
        let (w, h) = if unit == 0 { (self.size().0, self.size().1) } else { (self.size().0 / 2, self.size().1 / 2) };
        let mut bytes: Vec<u8> = (0..w * h).map(|i| (16 + (i * 37 + unit * 11) % 220) as u8).collect();
        poke(&mut bytes);
        self.memory.write_bytes(PLANE, &bytes).unwrap();
        self.call("glPixelStorei", &[0x0CF5, 1]); // GL_UNPACK_ALIGNMENT
        self.call("glActiveTexture", &[u64::from(0x84C0 + unit)]);
        self.call("glBindTexture", &[0x0DE1, u64::from(unit + 1)]);
        self.call("glTexSubImage2D", &[0x0DE1, 0, 0, 0, u64::from(w), u64::from(h), 0x1909, 0x1401, u64::from(PLANE)]);
        self.call("glActiveTexture", &[0x84C0]);
    }

    fn uploads(&mut self) {
        for unit in 0..3 {
            self.upload(unit, |_| {});
        }
    }

    fn swap(&mut self) {
        self.call("SwapBuffers", &[0]);
    }

    /// VLC's frame: clear, the planes, the quad, the swap.
    fn frame(&mut self) {
        self.clear(BLACK);
        self.uploads();
        self.draw();
        self.swap();
    }

    fn size(&self) -> (u32, u32) {
        self.with(|c| (c.width, c.height))
    }

    fn shaded(&self) -> (u64, u64) {
        self.with(|c| (c.replay.shaded, c.replay.skipped))
    }

    fn pixels(&self) -> Vec<u32> {
        self.with(|c| c.color.clone())
    }

    fn uniform(&mut self, name: &str, values: [f32; 4]) {
        let at = self.with(|c| c.objects.programs.get(&c.program).unwrap().uniform_location(name));
        let mut args = vec![at as u32 as u64];
        args.extend(values.map(|v| u64::from(v.to_bits())));
        self.call("glUniform4f", &args);
    }
}

#[test]
fn a_frame_shown_again_unchanged_is_not_shaded_and_shows_the_same_pixels() {
    let mut vlc = Vlc::new(W, H);
    vlc.frame();
    assert_eq!(vlc.shaded(), (1, 0));
    let first = vlc.pixels();
    assert!(first.iter().any(|&p| p != first[0]), "a picture");
    // VLC redisplays its last picture: the same planes uploaded again,
    // the same draw.
    for n in 1..4 {
        vlc.frame();
        assert_eq!(vlc.shaded(), (1, n), "frame {n}: not shaded");
        assert_eq!(vlc.pixels(), first);
    }
    // Without the uploads too.
    vlc.clear(BLACK);
    vlc.draw();
    vlc.swap();
    assert_eq!(vlc.shaded(), (1, 4));
    assert_eq!(vlc.pixels(), first);
}

/// The pixels of a frame drawn once, in a context where `change` was made
/// before anything (nothing to compare with: shaded).
fn fresh(change: &dyn Fn(&mut Vlc)) -> Vec<u32> {
    let mut vlc = Vlc::new(W, H);
    change(&mut vlc);
    vlc.frame();
    assert_eq!(vlc.shaded(), (1, 0));
    vlc.pixels()
}

#[test]
fn each_change_to_a_frame_has_it_shaded_again() {
    let changes: Vec<(&str, Box<dyn Fn(&mut Vlc)>)> = vec![
        ("a uniform", Box::new(|v: &mut Vlc| v.uniform("FillColor", [1.0, 0.5, 1.0, 1.0]))),
        ("a vertex", Box::new(|v: &mut Vlc| v.memory.write_bytes(QUAD, &(-0.5f32).to_le_bytes()).unwrap())),
        ("the viewport", Box::new(|v: &mut Vlc| {
            v.call("glViewport", &[2, 3, 30, 20]);
        })),
        // GL_ZERO, GL_ONE: the clear's colour stays.
        ("blending", Box::new(|v: &mut Vlc| {
            v.call("glEnable", &[u64::from(GL_BLEND)]);
            v.call("glBlendFunc", &[0, 1]);
        })),
        ("a texture parameter", Box::new(|v: &mut Vlc| {
            v.call("glActiveTexture", &[0x84C1]);
            v.call("glTexParameteri", &[0x0DE1, 0x2800, 0x2600]);
            v.call("glActiveTexture", &[0x84C0]);
        })),
    ];
    for (what, change) in &changes {
        let want = fresh(&**change);
        let mut vlc = Vlc::new(W, H);
        vlc.frame();
        let before = vlc.pixels();
        change(&mut vlc);
        vlc.frame();
        assert_eq!(vlc.shaded(), (2, 0), "{what}: shaded again");
        assert_eq!(vlc.pixels(), want, "{what}: the pixels a fresh draw makes");
        assert_ne!(vlc.pixels(), before, "{what}: and they changed");
        // Shown again as it is now: not shaded.
        change(&mut vlc);
        vlc.frame();
        assert_eq!(vlc.shaded(), (2, 1), "{what}: then the same again");
        assert_eq!(vlc.pixels(), want);
    }
}

#[test]
fn one_texel_changed_has_the_frame_shaded_again() {
    for unit in 0..3 {
        let poke = move |v: &mut Vlc| v.upload(unit, |b| {
            let at = b.len() / 2 + 3;
            b[at] ^= 0x40;
        });
        let want = {
            let mut vlc = Vlc::new(W, H);
            vlc.clear(BLACK);
            vlc.uploads();
            poke(&mut vlc);
            vlc.draw();
            vlc.pixels()
        };
        let mut vlc = Vlc::new(W, H);
        vlc.frame();
        let before = vlc.pixels();
        vlc.clear(BLACK);
        vlc.uploads();
        poke(&mut vlc);
        vlc.draw();
        vlc.swap();
        assert_eq!(vlc.shaded(), (2, 0), "plane {unit}");
        assert_eq!(vlc.pixels(), want);
        assert_ne!(vlc.pixels(), before, "plane {unit}: a pixel changed");
    }
}

#[test]
fn a_texture_changed_by_any_path_has_the_frame_shaded_again() {
    // The texels are hashed when the draw is made, so a texture drawn into
    // (a framebuffer object's) or changed some other way counts as an
    // upload does.
    let mut vlc = Vlc::new(W, H);
    vlc.frame();
    let before = vlc.pixels();
    vlc.with(|c| c.textures.get_mut(&1).unwrap().texels[5] ^= 0x00FF_FFFF);
    vlc.clear(BLACK);
    vlc.draw();
    vlc.swap();
    assert_eq!(vlc.shaded(), (2, 0));
    assert_ne!(vlc.pixels()[(H - 1) as usize * W as usize + 5], before[(H - 1) as usize * W as usize + 5], "texel 5 of the bottom row");
}

#[test]
fn another_clear_colour_is_cleared_and_shaded() {
    // A quad over part of the window: the clear shows around it.
    let mut vlc = Vlc::new(W, H);
    vlc.quad(0.5);
    vlc.frame();
    vlc.clear([0.0, 0.0, 1.0, 1.0]);
    vlc.draw();
    vlc.swap();
    assert_eq!(vlc.shaded(), (2, 0));
    let pixels = vlc.pixels();
    assert_eq!(pixels[0], 0xFF00_00FF, "the new colour around the quad");
    // A clear and no draw: the swap shows the clear (it was left pending
    // after a frame drawn the same way).
    vlc.frame();
    vlc.frame();
    assert_eq!(vlc.shaded(), (3, 1));
    vlc.clear(BLACK);
    vlc.swap();
    assert!(vlc.pixels().iter().all(|&p| p == 0xFF00_0000), "only the clear");
}

#[test]
fn a_read_of_the_pixels_between_the_clear_and_the_draw_sees_the_clear() {
    let mut vlc = Vlc::new(W, H);
    vlc.frame();
    let drawn = vlc.pixels();
    vlc.clear([1.0, 0.0, 0.0, 1.0]);
    vlc.frame();
    // The frame again: the clear left pending...
    vlc.clear(BLACK);
    vlc.uploads();
    // ...is done for glReadPixels (GL_BGRA, GL_UNSIGNED_BYTE).
    vlc.memory.write_bytes(OUT, &[0xAB; 4]).unwrap();
    vlc.call("glReadPixels", &[3, 4, 1, 1, 0x80E1, 0x1401, u64::from(OUT)]);
    assert_eq!(vlc.memory.read_bytes(OUT, 4).unwrap(), [0, 0, 0, 255], "black, not the picture");
    vlc.draw();
    vlc.swap();
    assert_eq!(vlc.shaded(), (3, 0), "drawn on the clear");
    assert_eq!(vlc.pixels(), drawn);
    // glCopyTexSubImage2D of the window into a texture likewise.
    vlc.clear(BLACK);
    vlc.call("glBindTexture", &[0x0DE1, 9]);
    vlc.call("glTexImage2D", &[0x0DE1, 0, 0x1908, 4, 4, 0, 0x1908, 0x1401, 0]);
    vlc.call("glCopyTexSubImage2D", &[0x0DE1, 0, 0, 0, 0, 0, 4, 4]);
    let copied = vlc.with(|c| c.textures[&9].texels[0]);
    assert_eq!(copied, 0xFF00_0000);
    vlc.call("glBindTexture", &[0x0DE1, 1]);
    vlc.draw();
    vlc.swap();
    assert_eq!(vlc.pixels(), drawn);
}

#[test]
fn drawing_on_the_last_frame_without_a_clear_draws_on_it() {
    // A program that clears once and then draws each frame over the last:
    // the old pixels are an input, so nothing is taken as already there.
    let small = |v: &mut Vlc, x: f32| v.memory.write_bytes(QUAD, &x.to_le_bytes()).unwrap();
    let mut vlc = Vlc::new(W, H);
    let mut reference = i420_context(W, H, false);
    reference.command(Cmd::ClearColor(BLACK));
    reference.command(Cmd::Clear(GL_COLOR_BUFFER_BIT));
    // (The planes i420_context made: not uploaded again, as the
    // reference has them.)
    vlc.clear(BLACK);
    for (n, x) in [0.5f32, -0.5, 0.5, 0.5].into_iter().enumerate() {
        small(&mut vlc, x);
        vlc.draw();
        vlc.swap();
        let mut quad = vlc_quad(&reference);
        let p = reference.objects.programs.get(&reference.program).unwrap();
        let pos = p.attrib_location("VertexPosition") as usize;
        quad[0].generic[pos][0] = x.to_bits();
        reference.draw_program(GL_TRIANGLE_STRIP, &quad);
        assert_eq!(vlc.pixels(), reference.color, "frame {n}");
    }
    assert_eq!(vlc.shaded(), (4, 0), "every draw shaded");
}

#[test]
fn a_draw_after_the_one_found_there_is_drawn_on_it() {
    // Two draws a frame (a picture and its subtitle): the first is found
    // there, the second drawn over it as before.
    let mut vlc = Vlc::new(W, H);
    let two = |v: &mut Vlc| {
        v.clear(BLACK);
        v.memory.write_bytes(QUAD, &(-1.0f32).to_le_bytes()).unwrap();
        v.draw();
        v.call("glEnable", &[u64::from(GL_BLEND)]);
        v.call("glBlendFunc", &[1, 1]);
        v.memory.write_bytes(QUAD, &(0.0f32).to_le_bytes()).unwrap();
        v.draw();
        v.call("glDisable", &[u64::from(GL_BLEND)]);
        v.swap();
    };
    two(&mut vlc);
    let want = vlc.pixels();
    // The second frame names nothing (two draws): shaded; and so on.
    two(&mut vlc);
    two(&mut vlc);
    assert_eq!(vlc.pixels(), want);
    let (shaded, skipped) = vlc.shaded();
    assert_eq!(shaded + skipped, 6);
    assert_eq!(skipped, 0, "a frame of two draws is not named");
}

#[test]
fn a_resized_window_is_shaded_again() {
    let mut vlc = Vlc::new(W, H);
    vlc.frame();
    vlc.frame();
    assert_eq!(vlc.shaded(), (1, 1));
    vlc.with(|c| c.resize(W + 8, H - 6));
    vlc.call("glViewport", &[0, 0, u64::from(W + 8), u64::from(H - 6)]);
    vlc.clear(BLACK);
    vlc.draw();
    vlc.swap();
    assert_eq!(vlc.shaded(), (2, 1), "shaded at the new size");
    let p = vlc.pixels();
    assert_eq!(p.len(), ((W + 8) * (H - 6)) as usize);
    assert!(p.iter().all(|&px| px != 0), "all of it drawn");
    vlc.frame();
    assert_eq!(vlc.shaded(), (2, 2), "and then not again");
    assert_eq!(vlc.pixels(), p);
}

#[test]
fn a_clear_of_part_of_the_window_is_not_left_pending() {
    // A scissored clear, a clear with a channel masked: cleared at once,
    // and the draw after it shaded.
    let mut vlc = Vlc::new(W, H);
    vlc.frame();
    vlc.call("glEnable", &[u64::from(GL_SCISSOR_TEST)]);
    vlc.call("glScissor", &[0, 0, 10, 10]);
    vlc.clear(BLACK);
    vlc.call("glDisable", &[u64::from(GL_SCISSOR_TEST)]);
    assert!(vlc.with(|c| c.replay.pending.is_none() && matches!(c.replay.physical, Physical::Unknown)));
    vlc.draw();
    vlc.swap();
    vlc.call("glColorMask", &[1, 0, 1, 1]);
    vlc.clear(BLACK);
    vlc.call("glColorMask", &[1, 1, 1, 1]);
    vlc.draw();
    vlc.swap();
    assert_eq!(vlc.shaded(), (3, 0));
    // A clear of the depth buffer too: done at once, the colour left
    // pending.
    vlc.frame();
    vlc.with(|c| c.depth.iter_mut().for_each(|d| *d = 0.5));
    vlc.call("glClearColor", &BLACK.map(|v| u64::from(v.to_bits())));
    vlc.call("glClear", &[u64::from(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT)]);
    assert!(vlc.with(|c| c.replay.pending.is_some() && c.depth.iter().all(|&d| d == 1.0)));
}

#[test]
fn anything_else_between_the_clear_and_the_draw_does_the_clear() {
    // glDrawPixels (not a call known to leave the pixels alone) after the
    // clear: the clear is done first, and the draw shaded on it.
    let mut vlc = Vlc::new(W, H);
    vlc.frame();
    let drawn = vlc.pixels();
    vlc.clear(BLACK);
    assert!(vlc.with(|c| c.replay.pending.is_some()), "left pending");
    vlc.call("glBindFramebuffer", &[0x8D40, 0]);
    assert!(vlc.with(|c| c.replay.pending.is_none() && c.color.iter().all(|&p| p == 0xFF00_0000)), "done");
    vlc.draw();
    vlc.swap();
    assert_eq!(vlc.shaded(), (2, 0));
    assert_eq!(vlc.pixels(), drawn);
}

#[test]
fn calls_are_sorted_by_what_they_do_to_the_window() {
    for name in ["glUniform4fv", "glTexSubImage2D", "glBindTexture", "glUseProgram", "glViewport", "glGetError", "glEnable", "glClearColor", "glVertexAttribPointer", "wglMakeCurrent", "SwapBuffers"] {
        assert_eq!(class(name), Class::Harmless, "{name}");
    }
    for name in ["glDrawArrays", "glDrawElements", "glDrawRangeElements", "glDrawArraysInstanced", "glMultiDrawElements"] {
        assert_eq!(class(name), Class::Draw, "{name}");
    }
    for name in ["glReadPixels", "glCopyTexImage2D", "glCopyTexSubImage2D"] {
        assert_eq!(class(name), Class::Reads, "{name}");
    }
    for name in ["glDrawPixels", "glDrawBuffer", "glBindFramebuffer", "glBlitFramebuffer", "glCallList", "glBegin", "glAccum", "glBitmap", "glCopyPixels", "glClearBufferfv", "gluBuild2DMipmaps"] {
        assert_eq!(class(name), Class::Other, "{name}");
    }
    assert_eq!(class("glClear"), Class::Clear);
}

#[test]
fn a_word_changed_anywhere_changes_the_hash() {
    // Big enough to be hashed in parts on the draw helpers (the last
    // one short).
    let words: Vec<u32> = (0..1_100_000u32).map(|i| i.wrapping_mul(2_654_435_761)).collect();
    let whole = words_hash(&words);
    assert_eq!(words_hash(&words), whole);
    for at in [0, 1, 7, 8, 262_143, 262_144, 1_099_999] {
        let mut changed = words.clone();
        changed[at] ^= 1 << (at % 32);
        assert_ne!(words_hash(&changed), whole, "word {at}");
    }
    assert_ne!(words_hash(&words[..words.len() - 1]), whole, "one fewer");
    assert_ne!(words_hash(&[1, 2]), words_hash(&[2, 1]));
}

#[test]
fn a_window_smaller_than_the_picture_is_named_too() {
    // VLC shows its 1920x1080 planes in a 999x562 window: textures five
    // times the pixels drawn, still hashed (#542).
    let mut vlc = Vlc::new(384, 270);
    vlc.with(|c| c.resize(160, 90));
    vlc.call("glViewport", &[0, 0, 160, 90]);
    vlc.frame();
    let first = vlc.pixels();
    vlc.frame();
    assert_eq!(vlc.shaded(), (1, 1));
    assert_eq!(vlc.pixels(), first);
}
