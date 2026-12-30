//! What a picture drawn in a window costs the desktop's copy of it
//! (#2525), in pixels: Firefox's software renderer puts the 64 x 64 around
//! a small animation into its window with one StretchDIBits a frame, and
//! that many pixels are copied for it, not the window's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::drawn_parts::{DrawnParts, KEPT};
use super::test_support::{gdi, Reads};
use super::*;

const TOP: u32 = 0x1_0010;
const OTHER: u32 = 0x1_0030;
const BITS: u32 = 0x10_0000;
const INFO: u32 = 0x9000;
const SRCCOPY: u32 = 0x00CC_0020;

struct Program {
    ctx: ApiContext,
    memory: Reads,
    dc: u32,
    copies: SurfaceCopies,
    now_us: u64,
}

impl Program {
    /// Two windows, the first 1920 x 1080, copied by the desktop once.
    fn new() -> Self {
        let ctx = ApiContext::default();
        let dc = {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: TOP, width: 1920, height: 1080, style: 0x8000_0000, visible: true, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: OTHER, width: 300, height: 200, style: 0x8000_0000, visible: true, ..Default::default() });
            crate::win32::user::ensure_surface(&mut shared, TOP);
            crate::win32::user::ensure_surface(&mut shared, OTHER);
            shared.gdi.new_dc(DcTarget::Window { hwnd: TOP, client: true, paint: None })
        };
        let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(8), 0);
        // A 64 x 64 bottom-up BI_RGB picture of 32 bits, each pixel its own.
        let mut info = Vec::new();
        for (value, size) in [(40u32, 4), (64, 4), (64, 4), (1, 2), (32, 2), (0, 4), (0, 4), (0, 4), (0, 4), (0, 4), (0, 4)] {
            info.extend_from_slice(&value.to_le_bytes()[..size]);
        }
        memory.write_bytes(INFO, &info).unwrap();
        let bits: Vec<u8> = (0..64 * 64u32).flat_map(|i| (0x11_0000 + i).to_le_bytes()).collect();
        memory.write_bytes(BITS, &bits).unwrap();
        let mut p = Program { ctx, memory, dc, copies: SurfaceCopies::default(), now_us: 1_000_000 };
        assert_eq!(p.frame(), [Changed::All, Changed::All]);
        assert_eq!(p.copies.take_pixels(), 1920 * 1080 + 300 * 200);
        p
    }

    /// The picture at (x, y), as Firefox asks for it: from its last row
    /// up, the heights negative (for the one at y 201: 264, -64 from 65,
    /// -64).
    fn picture(&mut self, x: i32, y: i32) {
        let up = -64i32 as u32;
        assert_eq!(gdi(&self.ctx, &mut self.memory, "StretchDIBits", &[self.dc, x as u32, (y + 63) as u32, 64, up, 0, 65, 64, up, BITS, INFO, 0, SRCCOPY]), 64);
    }

    /// The desktop's look at both windows, 33 ms after the last one.
    fn frame(&mut self) -> [Changed; 2] {
        self.now_us += 33_000;
        let shared = self.ctx.shared.borrow();
        [TOP, OTHER].map(|hwnd| {
            let surface = &shared.gdi.surfaces[&hwnd];
            self.copies.update(1, hwnd, &shared.gdi.drawn_parts, shared.gui.drawn(), self.now_us, surface, &Region::from_rect(surface.bounds()))
        })
    }

    fn assert_copied(&self) {
        let shared = self.ctx.shared.borrow();
        for hwnd in [TOP, OTHER] {
            assert!(self.copies.get(1, hwnd).unwrap().pixels == shared.gdi.surfaces[&hwnd].pixels, "the copy is the surface");
        }
    }
}

#[test]
fn a_64_by_64_picture_costs_a_copy_of_64_by_64_pixels() {
    let mut p = Program::new();
    for frame in 0..10 {
        p.picture(192 + frame, 200);
        let [top, other] = p.frame();
        assert_eq!(top, Changed::Part(Region::from_rect(Rect::sized(192 + frame, 200, 64, 64))));
        assert_eq!(other, Changed::Part(Region::empty()), "the other window: nothing");
        assert_eq!(p.copies.take_pixels(), 64 * 64, "of {}", 1920 * 1080);
        p.assert_copied();
    }
    // Nothing drawn: nothing copied.
    assert_eq!(p.frame(), [Changed::Nothing, Changed::Nothing]);
    assert_eq!(p.copies.take_pixels(), 0);
}

#[test]
fn pictures_between_two_looks_are_copied_once_and_clipped_to_the_window() {
    let mut p = Program::new();
    // Twice the same place, and one over the corner.
    p.picture(100, 100);
    p.picture(100, 100);
    p.picture(1920 - 10, 1080 - 20);
    assert!(matches!(p.frame()[0], Changed::Part(_)));
    assert_eq!(p.copies.take_pixels(), 64 * 64 + 10 * 20);
    p.assert_copied();
    // Wholly outside: nothing of it, and no frame for it (#1785).
    p.picture(3000, 100);
    assert_eq!(p.frame()[0], Changed::Nothing);
    assert_eq!(p.copies.take_pixels(), 0);
}

#[test]
fn bit_blt_and_set_dibits_to_device_say_where_they_drew_too() {
    let mut p = Program::new();
    let source = gdi(&p.ctx, &mut p.memory, "CreateCompatibleDC", &[0]);
    let bitmap = gdi(&p.ctx, &mut p.memory, "CreateBitmap", &[50, 40, 1, 32, 0]);
    gdi(&p.ctx, &mut p.memory, "SelectObject", &[source, bitmap]);
    p.frame();
    p.copies.take_pixels();
    gdi(&p.ctx, &mut p.memory, "BitBlt", &[p.dc, 700, 300, 50, 40, source, 0, 0, SRCCOPY]);
    p.frame();
    assert_eq!(p.copies.take_pixels(), 50 * 40);
    gdi(&p.ctx, &mut p.memory, "StretchBlt", &[p.dc, 700, 300, 100, 60, source, 0, 0, 50, 40, SRCCOPY]);
    p.frame();
    assert_eq!(p.copies.take_pixels(), 100 * 60);
    gdi(&p.ctx, &mut p.memory, "SetDIBitsToDevice", &[p.dc, 5, 6, 64, 64, 0, 0, 0, 64, BITS, INFO, 0]);
    p.frame();
    assert_eq!(p.copies.take_pixels(), 64 * 64);
    p.assert_copied();
}

#[test]
fn any_other_drawing_has_all_of_the_window_copied() {
    let mut p = Program::new();
    let all = 1920 * 1080 + 300 * 200;
    // Before a picture, and after one.
    for before in [true, false] {
        if !before {
            p.picture(10, 10);
        }
        gdi(&p.ctx, &mut p.memory, "PatBlt", &[p.dc, 900, 900, 4, 4, 0x42]);
        if before {
            p.picture(10, 10);
        }
        assert_eq!(p.frame(), [Changed::All, Changed::All]);
        assert_eq!(p.copies.take_pixels(), all);
        p.assert_copied();
    }
    // So has a copy a second old, however it was kept up to date.
    let mut whole = 0;
    for _ in 0..60 {
        p.picture(10, 10);
        whole += u32::from(p.frame()[0] == Changed::All);
    }
    assert_eq!(whole, 1, "in 60 frames of 33 ms");
}

#[test]
fn the_parts_since_a_count_are_known_only_when_every_change_was_noted() {
    let rect = |x: i32| Rect::sized(x, 0, 10, 10);
    let mut parts = DrawnParts::default();
    assert_eq!(parts.since(1, 5, 5), Some(Region::empty()));
    assert_eq!(parts.since(1, 5, 6), None, "a change nobody noted");
    parts.note(6, 1, rect(0));
    parts.note(7, 2, rect(20));
    parts.note(8, 1, rect(40));
    assert_eq!(parts.since(1, 5, 8).unwrap().bounds(), Rect::new(0, 0, 50, 10));
    assert_eq!(parts.since(1, 6, 8), Some(Region::from_rect(rect(40))));
    assert_eq!(parts.since(2, 7, 8), Some(Region::empty()));
    assert_eq!(parts.since(1, 4, 8), None, "from before the first");
    // 9 went by unnoted.
    parts.note(10, 1, rect(60));
    assert_eq!(parts.since(1, 8, 10), None);
    assert_eq!(parts.since(1, 9, 10), Some(Region::from_rect(rect(60))));
    assert_eq!(parts.since(1, 10, 11), None);
    assert_eq!(parts.since(1, 11, 10), None, "a count that went back");
    // Only the last ones are kept.
    for count in 11..=10 + KEPT as u64 {
        parts.note(count, 1, rect(0));
    }
    assert_eq!(parts.since(1, 10, 10 + KEPT as u64), Some(Region::from_rect(rect(0))));
    assert_eq!(parts.since(1, 9, 10 + KEPT as u64), None);
}
