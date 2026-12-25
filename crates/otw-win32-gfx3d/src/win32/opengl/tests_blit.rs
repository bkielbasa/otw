//! glBlitFramebuffer from packed colours copied texel for texel
//! (`Context::blit_packed`, #2052): wgpu's OpenGL backend presents every
//! frame with a blit of the whole window, upside down. The same picture as
//! a blit that reads each pixel through `read_framebuffer_pixel`, for
//! textures, renderbuffers and the window as the source, flipped, mirrored,
//! scaled and partly outside.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::context::*;
use super::framebuffer::GENERAL_BLIT;
use super::objects::Attachment;
use crate::win32::raster::{pack_argb, unpack_argb};

/// A texel for each place, every channel and alpha varied.
fn texel(i: u32) -> u32 {
    i.wrapping_mul(0x9E37_79B9) ^ (i << 7)
}

fn texture(c: &mut Context, name: u32, w: u32, h: u32) {
    c.command(Cmd::BindTexture(name));
    c.command(Cmd::TexParameter(0x2801, [0x2600 as f32, 0.0, 0.0, 0.0])); // MIN_FILTER: NEAREST
    c.command(Cmd::TexParameter(0x2800, [0x2600 as f32, 0.0, 0.0, 0.0]));
    c.command(Cmd::TexImage(0, w, h, (0..w * h).map(texel).collect()));
}

/// Where a test's blit reads from.
#[derive(Clone, Copy, Debug)]
enum Source {
    /// A framebuffer object's texture, into the window.
    Texture,
    /// A framebuffer object's RGBA8 renderbuffer, into the window.
    Renderbuffer,
    /// The window, into a framebuffer object's texture.
    Window,
    /// The window into itself (read and draw framebuffer the same).
    Same,
}

/// A 37x23 window and a 29x17 source set up for `source`, then a blit of
/// `src` to `dst`: the draw framebuffer's colours after it.
fn blit(source: Source, src: [i32; 4], dst: [i32; 4], general: bool) -> Vec<u32> {
    let (w, h) = (37, 23);
    let mut c = Context::new(w, h);
    // The window: a picture of its own.
    for (i, p) in c.color.iter_mut().enumerate() {
        *p = texel(i as u32 + 1000);
    }
    c.objects.framebuffers.entry(1).or_default();
    match source {
        Source::Texture | Source::Window => {
            texture(&mut c, 5, 29, 17);
            c.attach(1, 0x8CE0, Attachment::Texture(5, 0));
        }
        Source::Renderbuffer => {
            c.objects.renderbuffers.entry(3).or_default();
            c.renderbuffer = 3;
            c.renderbuffer_storage(0x8058, 29, 17); // GL_RGBA8
            c.attach(1, 0x8CE0, Attachment::Renderbuffer(3));
            // Its picture: drawn into it while it is bound.
            c.bind_draw_framebuffer(1);
            for (i, p) in c.color.iter_mut().enumerate() {
                *p = texel(i as u32 + 77);
            }
            c.bind_draw_framebuffer(0);
        }
        Source::Same => {}
    }
    match source {
        Source::Texture | Source::Renderbuffer => c.read_framebuffer = 1,
        Source::Window => {
            c.bind_draw_framebuffer(1);
            c.read_framebuffer = 0;
        }
        Source::Same => {}
    }
    GENERAL_BLIT.with(|g| g.set(general));
    c.blit(src, dst, GL_COLOR_BUFFER_BIT);
    GENERAL_BLIT.with(|g| g.set(false));
    c.color
}

#[test]
fn a_packed_colour_unpacked_and_packed_again_is_itself() {
    for shift in [0, 8, 16, 24] {
        for v in 0..=255u32 {
            let c = (v << shift) | (0x5A5A_5A5A & !(0xFF << shift));
            assert_eq!(pack_argb(unpack_argb(c)), c, "{c:#010x}");
        }
    }
}

#[test]
fn blits_from_packed_colours_are_the_picture_reading_each_pixel_gives() {
    let blits: [([i32; 4], [i32; 4]); 9] = [
        // As wgpu presents: the whole source upside down, the same size.
        ([0, 0, 29, 17], [0, 17, 29, 0]),
        ([0, 17, 29, 0], [0, 0, 29, 17]),
        // Straight, mirrored across, both.
        ([0, 0, 29, 17], [3, 2, 32, 19]),
        ([29, 0, 0, 17], [0, 0, 29, 17]),
        ([29, 17, 0, 0], [5, 3, 34, 20]),
        // Scaled up and down.
        ([2, 1, 15, 9], [0, 0, 37, 23]),
        ([0, 0, 29, 17], [4, 4, 13, 9]),
        // Partly outside the source and the destination.
        ([-5, -3, 33, 20], [-2, 6, 40, 30]),
        ([10, 10, 60, 50], [30, 18, 45, 26]),
    ];
    for source in [Source::Texture, Source::Renderbuffer, Source::Window, Source::Same] {
        for (src, dst) in blits {
            let fast = blit(source, src, dst, false);
            let general = blit(source, src, dst, true);
            let differ = fast.iter().zip(&general).filter(|(a, b)| a != b).count();
            assert_eq!(differ, 0, "{source:?} {src:?} -> {dst:?}: {differ} pixels differ");
        }
        // Something was copied.
        let before = blit(source, [0, 0, 0, 0], [0, 0, 1, 1], false);
        let after = blit(source, [0, 0, 29, 17], [0, 17, 29, 0], false);
        assert!(before.iter().zip(&after).filter(|(a, b)| a != b).count() > 300, "{source:?}");
    }
}

#[test]
fn a_blit_upside_down_puts_the_sources_bottom_row_at_the_windows_top() {
    // The texture's rows run from the bottom; the window's from the top.
    let color = blit(Source::Texture, [0, 0, 29, 17], [0, 23, 29, 6], false);
    // Window row 0 (its top) is the texture's row 0 (its bottom).
    assert_eq!(&color[..29], &(0..29).map(texel).collect::<Vec<_>>()[..]);
    // Past the copy, the window's own picture.
    assert_eq!(color[29], texel(1029));
}
