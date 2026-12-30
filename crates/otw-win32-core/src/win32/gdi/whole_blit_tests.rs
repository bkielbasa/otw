//! A window's whole picture put into it again costs the desktop what
//! changed in it (#1785). Firefox's software renderer keeps the window's
//! picture in a DIB section and copies all of it into the window with one
//! BitBlt a frame (measured: 0, 0, the client area's size, SRCCOPY, for a
//! spinner and for a page that scrolls alike); the desktop copied, composed
//! and compared the whole window for each. Counted here in pixels.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::test_support::{gdi, section_dc, Reads};
use super::*;

const TOP: u32 = 0x1_0010;
const HEADER: u32 = 0x9000;
const SRCCOPY: u32 = 0x00CC_0020;
const SIZE: (u32, u32) = (1920, 1080);
const WHOLE: u64 = 1920 * 1080;

struct Browser {
    ctx: ApiContext,
    memory: Reads,
    window: u32,
    /// The memory DC with the window's picture, and its bits.
    picture: u32,
    bits: u32,
    copies: SurfaceCopies,
    now_us: u64,
}

impl Browser {
    /// A window 1920 x 1080 and its picture in a top-down 32-bit section,
    /// each pixel its own, in the window and copied by the desktop once.
    fn new() -> Self {
        let ctx = ApiContext::default();
        let window = {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: TOP, width: SIZE.0 as i32, height: SIZE.1 as i32, style: 0x8000_0000, visible: true, ..Default::default() });
            crate::win32::user::ensure_surface(&mut shared, TOP);
            shared.gdi.new_dc(DcTarget::Window { hwnd: TOP, client: true, paint: None })
        };
        let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(8), 0);
        let pixels: Vec<u32> = (0..SIZE.0 * SIZE.1).map(|i| 0xFF00_0000 | (i.wrapping_mul(0x9E37_79B1) >> 8)).collect();
        let (picture, bits) = section_dc(&ctx, &mut memory, SIZE.0, &pixels, HEADER);
        let mut b = Browser { ctx, memory, window, picture, bits, copies: SurfaceCopies::default(), now_us: 1_000_000 };
        b.present();
        assert_eq!(b.frame(), (Changed::All, WHOLE));
        b
    }

    /// The whole picture into the window, as Firefox does each frame.
    fn present(&mut self) {
        assert_eq!(gdi(&self.ctx, &mut self.memory, "BitBlt", &[self.window, 0, 0, SIZE.0, SIZE.1, self.picture, 0, 0, SRCCOPY]), 1);
    }

    /// The program draws other pixels in `rect` of its picture.
    fn animate(&mut self, rect: Rect) {
        for y in rect.top..rect.bottom {
            let at = self.bits + (y as u32 * SIZE.0 + rect.left as u32) * 4;
            let row = self.memory.read_bytes(at, rect.width() as usize * 4).unwrap();
            let other: Vec<u8> = row.chunks_exact(4).flat_map(|p| [p[0] ^ 1, p[1] ^ 1, p[2] ^ 1, p[3]]).collect();
            self.memory.write_bytes(at, &other).unwrap();
        }
    }

    /// The desktop's look at the window, 33 ms after the last one: what
    /// changed in its copy, and how many pixels it copied.
    fn frame(&mut self) -> (Changed, u64) {
        self.now_us += 33_000;
        let shared = self.ctx.shared.borrow();
        let surface = &shared.gdi.surfaces[&TOP];
        let changed = self.copies.update(1, TOP, &shared.gdi.drawn_parts, shared.gui.drawn(), self.now_us, surface, &Region::from_rect(surface.bounds()));
        (changed, self.copies.take_pixels())
    }

    /// The window, and the desktop's copy of it, are the picture.
    fn assert_shown(&mut self) {
        let bits = self.memory.read_bytes(self.bits, (WHOLE * 4) as usize).unwrap();
        let picture: Vec<u32> = bits.chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0])).collect();
        let shared = self.ctx.shared.borrow();
        assert!(shared.gdi.surfaces[&TOP].pixels == picture, "the window is the picture");
        assert!(self.copies.get(1, TOP).unwrap().pixels == picture, "the desktop's copy is the picture");
    }
}

#[test]
fn a_whole_picture_put_again_costs_what_changed_in_it() {
    let mut b = Browser::new();
    // Nothing changed (a quarter of Firefox's frames of a spinner):
    // nothing copied, and the desktop is not asked for a frame.
    let drawn = b.ctx.shared.borrow().gui.drawn();
    b.ctx.shared.borrow().gui.shown.take_changed();
    b.present();
    assert_eq!(b.frame(), (Changed::Nothing, 0));
    assert_eq!(b.ctx.shared.borrow().gui.drawn(), drawn, "the count of changes");
    assert!(!b.ctx.shared.borrow().gui.shown.take_changed(), "no frame asked for");
    // A spinner 64 x 64, ten frames: its pixels (it lies on the copy's
    // blocks of 64; one that does not is a block wider at each side).
    let spinner = Rect::sized(192, 200, 64, 64);
    for _ in 0..10 {
        b.animate(spinner);
        b.present();
        assert_eq!(b.frame(), (Changed::Part(Region::from_rect(spinner)), 64 * 64), "of {WHOLE}");
        b.assert_shown();
    }
    b.animate(Rect::sized(100, 300, 64, 10));
    b.present();
    assert_eq!(b.frame(), (Changed::Part(Region::from_rect(Rect::new(64, 300, 192, 310))), 128 * 10));
    b.assert_shown();
    // A page scrolled: all of it, as before.
    b.animate(Rect::sized(0, 0, 1920, 1080));
    b.present();
    assert_eq!(b.frame(), (Changed::Part(Region::from_rect(Rect::sized(0, 0, 1920, 1080))), WHOLE));
    b.assert_shown();
}

#[test]
fn so_does_one_put_with_the_dib_calls() {
    let mut b = Browser::new();
    let spinner = Rect::sized(640, 128, 64, 64);
    let (w, h) = SIZE;
    for call in ["StretchDIBits", "SetDIBitsToDevice"] {
        b.animate(spinner);
        let lines = match call {
            "StretchDIBits" => gdi(&b.ctx, &mut b.memory, call, &[b.window, 0, 0, w, h, 0, 0, w, h, b.bits, HEADER, 0, SRCCOPY]),
            _ => gdi(&b.ctx, &mut b.memory, call, &[b.window, 0, 0, w, h, 0, 0, 0, h, b.bits, HEADER, 0]),
        };
        assert_eq!(lines, h, "{call}");
        assert_eq!(b.frame(), (Changed::Part(Region::from_rect(spinner)), 64 * 64), "{call}");
        b.assert_shown();
    }
}

#[test]
fn a_copy_that_is_not_straight_says_where_it_reached_as_before() {
    let mut b = Browser::new();
    // Stretched, and through another raster operation: all it reached.
    gdi(&b.ctx, &mut b.memory, "StretchBlt", &[b.window, 0, 0, 200, 100, b.picture, 0, 0, 100, 50, SRCCOPY]);
    assert_eq!(b.frame(), (Changed::Part(Region::from_rect(Rect::sized(0, 0, 200, 100))), 200 * 100));
    gdi(&b.ctx, &mut b.memory, "BitBlt", &[b.window, 10, 20, 300, 40, b.picture, 0, 0, 0x0066_0046]);
    assert_eq!(b.frame(), (Changed::Part(Region::from_rect(Rect::sized(10, 20, 300, 40))), 300 * 40));
}
