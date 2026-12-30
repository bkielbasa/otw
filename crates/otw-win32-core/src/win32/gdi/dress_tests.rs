#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::gdi::{present_layer, shoot_window_at, show_hosted, DcTarget};
use crate::win32::see_through::Glass;
use crate::win32::{ApiContext, GuestWindow, SharedState};

#[test]
fn the_box_of_what_differs_is_the_smallest() {
    let (w, h) = (9usize, 7usize);
    let old = vec![5u32; w * h];
    assert_eq!(changed_box(&old, &old, w), None);
    assert_eq!(changed_box(&[], &[], w), None);
    assert_eq!(changed_box(&old, &old, 0), None);
    let changed = |at: &[(usize, usize)]| {
        let mut new = old.clone();
        for &(x, y) in at {
            new[y * w + x] = 6;
        }
        changed_box(&old, &new, w)
    };
    // Every pixel alone, and every two.
    for a in 0..w * h {
        let (ax, ay) = (a % w, a / w);
        assert_eq!(changed(&[(ax, ay)]), Some(Rect::sized(ax as i32, ay as i32, 1, 1)));
        for b in a + 1..w * h {
            let (bx, by) = (b % w, b / w);
            let want = Rect::new(ax.min(bx) as i32, ay as i32, ax.max(bx) as i32 + 1, by as i32 + 1);
            assert_eq!(changed(&[(ax, ay), (bx, by)]), Some(want));
        }
    }
}

#[test]
fn a_layer_remembers_what_its_last_frames_changed() {
    let mut layer = LayerChanges::default();
    layer.frame(Rect::sized(0, 0, 100, 100));
    let first = layer.now();
    assert_eq!(layer.since(first), Some(Region::empty()));
    layer.frame(Rect::sized(10, 10, 5, 5));
    layer.frame(Rect::sized(50, 60, 5, 5));
    assert_eq!(layer.since(first).unwrap().bounds(), Rect::new(10, 10, 55, 65));
    // More frames than it keeps: it does not know.
    for _ in 0..KEPT {
        layer.frame(Rect::sized(1, 1, 1, 1));
    }
    assert_eq!(layer.since(first), None);
    // A layer made anew has shown other frames: nothing is known of it.
    let before = layer.now();
    let mut again = LayerChanges::default();
    for _ in 0..3 {
        again.frame(Rect::sized(1, 1, 1, 1));
        assert_eq!(again.since(before), None);
    }
}

const TOP: u32 = 0x1_0010;
const CHILD: u32 = 0x1_0020;

/// An 1100x800 window with a 1024x768 child at (20, 10).
fn window(shared: &mut SharedState) {
    shared.gui.windows.push(GuestWindow { hwnd: TOP, width: 1100, height: 800, style: 0x8000_0000, visible: true, ..Default::default() });
    shared.gui.windows.push(GuestWindow { hwnd: CHILD, parent: TOP, x: 20, y: 10, width: 1024, height: 768, style: 0x4000_0000, visible: true, ..Default::default() });
    crate::win32::user::ensure_surface(shared, TOP);
}

fn dress(shared: &SharedState) -> Dress {
    shoot_window_at(shared, TOP, 0).unwrap().dress()
}

#[test]
fn a_gl_picture_that_changed_little_is_a_little_change_of_its_window() {
    let ctx = ApiContext::default();
    let mut memory = crate::win32::nt6::testing::Sparse::new(8);
    let dc = {
        let mut shared = ctx.shared.borrow_mut();
        window(&mut shared);
        shared.gdi.new_dc(DcTarget::Window { hwnd: CHILD, client: true, paint: None })
    };
    let (w, h) = (1024usize, 768usize);
    let mut frame = vec![0x11_2233u32; w * h];
    let bare = dress(&ctx.shared.borrow());
    let mut present = |frame: &[u32]| {
        present_layer(&ctx, &mut memory, dc, w as i32, h as i32, frame).unwrap();
        dress(&ctx.shared.borrow())
    };
    let first = present(&frame);
    let whole = Rect::sized(20, 10, 1024, 768);
    assert_eq!(first.changed_since(&bare).unwrap().bounds(), whole, "it came");
    assert_eq!(bare.changed_since(&first).unwrap().bounds(), whole, "it went");
    // The same picture again; 80 pixels square of it; two frames between
    // two looks; the alpha byte, which does not show.
    let same = present(&frame);
    assert!(same.changed_since(&first).unwrap().is_empty());
    let spin = |frame: &mut [u32], x: usize, y: usize| {
        for row in y..y + 80 {
            frame[row * w + x..row * w + x + 80].iter_mut().for_each(|p| *p ^= 0xFF);
        }
    };
    spin(&mut frame, 100, 200);
    let one = present(&frame);
    assert_eq!(one.changed_since(&same).unwrap().rects, [Rect::sized(120, 210, 80, 80)]);
    spin(&mut frame, 900, 600);
    present(&frame);
    frame.iter_mut().for_each(|p| *p |= 0xFF00_0000);
    let three = present(&frame);
    assert_eq!(three.changed_since(&one).unwrap().rects, [Rect::sized(920, 610, 80, 80)]);
    assert_eq!(three.changed_since(&same).unwrap().rects.len(), 2, "both");
    assert!(three.changed_since(&three).unwrap().is_empty());
}

#[test]
fn another_process_s_frame_changes_its_own_part_and_all_when_it_moves() {
    let mut shared = SharedState::default();
    window(&mut shared);
    let (w, h) = (200, 100);
    let mut frame = vec![0xFF00_0000u32; (w * h) as usize];
    let show = |shared: &mut SharedState, frame: &[u32], x: i32| {
        show_hosted(shared, TOP, CHILD, 0x9_0000, x, 5, Region::from_rect(Rect::new(0, 0, 1100, 800)), w, h, frame, true);
        dress(shared)
    };
    let first = show(&mut shared, &frame, 5);
    frame[(7 * w + 9) as usize] = 0xFF12_3456;
    let dot = show(&mut shared, &frame, 5);
    assert_eq!(dot.changed_since(&first).unwrap().rects, [Rect::sized(5 + 9, 5 + 7, 1, 1)]);
    // Moved: where it was and is.
    let moved = show(&mut shared, &frame, 50);
    assert_eq!(moved.changed_since(&dot).unwrap().bounds(), Rect::new(5, 5, 50 + w, 5 + h));
    // One pixel no longer opaque: it is composed another way, all of it.
    frame[0] = 0x8000_0000;
    let translucent = show(&mut shared, &frame, 50);
    assert_eq!(translucent.changed_since(&moved).unwrap().bounds(), Rect::sized(50, 5, w, h));
}

#[test]
fn a_window_that_turns_see_through_changes_whole() {
    let mut shared = SharedState::default();
    window(&mut shared);
    let before = dress(&shared);
    assert!(before.changed_since(&Dress::default()).unwrap().is_empty());
    shared.gui.windows[0].glass = Some(Glass::Sheet);
    let after = dress(&shared);
    assert!(after.changed_since(&before).is_none() && before.changed_since(&after).is_none());
    assert!(after.changed_since(&dress(&shared)).unwrap().is_empty(), "as it was: glass alone is no change");
}
