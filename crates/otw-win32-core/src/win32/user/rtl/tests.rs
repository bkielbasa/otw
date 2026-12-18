//! Mirrored windows (#811): what the MIRROR guest saw of a
//! WS_EX_LAYOUTRTL window (its children from its right edge, the click
//! on them, MapWindowPoints, ClientToScreen and ScreenToClient, the
//! non-client area mirrored, SetProcessDefaultLayout), pinned on OTW
//! alone.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{
    caption_buttons, child_at, client_size, nc_hit_test, nc_insets, paint_nc, window_screen_rect, HTCLIENT, HTCLOSE, HTSYSMENU, HTVSCROLL, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
    WS_VISIBLE,
};
use super::*;
use crate::{
    kernel::pe::ImportName,
    win32::{nt6::testing::Sparse, ApiContext, GuestMemory},
};

const PARENT: u32 = 0x1_0010;
const BUTTON: u32 = 0x1_0020;
const PLAIN: u32 = 0x1_0030;
const PLAIN_BUTTON: u32 = 0x1_0040;

fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

/// The guest's form, frameless: a mirrored 300 x 200 popup at (100, 50)
/// with a button at x = 10, y = 10, 80 x 24 (inherited WS_EX_LAYOUTRTL);
/// and the same, left to right, at (500, 50).
fn form(gui: &mut GuiState) {
    let popup = |hwnd: u32, x: i32, ex_style: u32| GuestWindow { hwnd, x, y: 50, width: 300, height: 200, style: WS_POPUP | WS_VISIBLE, ex_style, visible: true, ..Default::default() };
    let button = |hwnd: u32, parent: u32, ex_style: u32| GuestWindow { hwnd, parent, x: 10, y: 10, width: 80, height: 24, style: WS_CHILD | WS_VISIBLE, ex_style, visible: true, ..Default::default() };
    gui.windows.extend([popup(PARENT, 100, WS_EX_LAYOUTRTL), button(BUTTON, PARENT, WS_EX_LAYOUTRTL), popup(PLAIN, 500, 0), button(PLAIN_BUTTON, PLAIN, 0)]);
}

fn edges(rect: Rect) -> (i32, i32, i32, i32) {
    (rect.left, rect.top, rect.right, rect.bottom)
}

#[test]
fn a_mirrored_parents_child_is_placed_from_its_right_edge_and_hit_there() {
    let mut gui = GuiState::default();
    form(&mut gui);
    // GetWindowRect: x = 10 from the right, 80 wide: [300 - 90, 300 - 10).
    assert_eq!(edges(window_screen_rect(&gui, BUTTON)), (100 + 210, 60, 100 + 290, 84));
    assert_eq!(edges(window_screen_rect(&gui, PLAIN_BUTTON)), (510, 60, 590, 84), "left to right as before");
    // The click on it finds it (WindowFromPoint), not at the left.
    assert_eq!(child_at(&gui, PARENT, 350, 70), BUTTON);
    assert_eq!(child_at(&gui, PARENT, 120, 70), PARENT);
    assert_eq!(child_at(&gui, PLAIN, 550, 70), PLAIN_BUTTON);
    // A parent made wider keeps it at its right edge.
    gui.window_mut(PARENT).unwrap().width = 400;
    assert_eq!(edges(window_screen_rect(&gui, BUTTON)), (100 + 310, 60, 100 + 390, 84));
    // The child's DC is mirrored in its own width, at its own place.
    assert_eq!(super::super::origin_in_top(&gui, BUTTON), Some((PARENT, 310, 10)));
}

#[test]
fn map_window_points_mirrors_x_and_swaps_a_rects_left_and_right() {
    let mut gui = GuiState::default();
    form(&mut gui);
    // The guest's GetWindowRect then MapWindowPoints(NULL, form, rect, 2):
    // the rectangle it gave CreateWindowEx.
    let rect = window_screen_rect(&gui, BUTTON);
    let mut points = [(rect.left, rect.top), (rect.right, rect.bottom)];
    let result = map_points(&gui, 0, PARENT, &mut points);
    assert_eq!(points, [(10, 10), (90, 34)]);
    // x' = -(x + dx): dx = -400 (the client area's right edge), dy = -50.
    assert_eq!(result, make_long(-400, -50));
    // One point: mirrored, not swapped.
    let mut one = [(rect.left, rect.top)];
    map_points(&gui, 0, PARENT, &mut one);
    assert_eq!(one, [(90, 10)]);
    // Both mirrored (the button's client to the form's): no sign, no swap.
    let mut both = [(0, 0), (80, 24)];
    assert_eq!(map_points(&gui, BUTTON, PARENT, &mut both), make_long(10, 10));
    assert_eq!(both, [(10, 10), (90, 34)], "the button's right edge is the form's x 10");
    // The other way round, and to a left-to-right window.
    let mut back = [(10, 10), (90, 34)];
    map_points(&gui, PARENT, 0, &mut back);
    assert_eq!(back, [(310, 60), (390, 84)]);
    let mut across = [(0, 0)];
    map_points(&gui, PARENT, PLAIN, &mut across);
    assert_eq!(across, [(400 - 500, 0)]);
    // Unmirrored windows as before: an offset.
    let mut plain = [(0, 0), (80, 24)];
    assert_eq!(map_points(&gui, PLAIN_BUTTON, PLAIN, &mut plain), make_long(10, 10));
    assert_eq!(plain, [(10, 10), (90, 34)]);
}

#[test]
fn client_to_screen_and_back_grow_x_to_the_left_and_mouse_messages_say_so() {
    let mut gui = GuiState::default();
    form(&mut gui);
    assert_eq!(client_to_screen(&gui, PARENT, 0, 0), (400, 50), "the client area's right edge");
    assert_eq!(client_to_screen(&gui, PARENT, 20, 5), (380, 55));
    // The guest's click at (120, 180) on the form: WM_LBUTTONDOWN's x is
    // 280 (from the right edge).
    assert_eq!(screen_to_client(&gui, PARENT, 120, 180), (280, 130));
    assert_eq!(screen_to_client(&gui, PLAIN, 520, 180), (20, 130));
    // The click on the button: its own client x from its right edge.
    assert_eq!(screen_to_client(&gui, BUTTON, 350, 70), (40, 10));
    assert_eq!(client_map(&gui, 0), ClientMap { x: 0, y: 0, sign: 1 });
}

#[test]
fn the_apis_map_points_in_guest_memory() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    form(&mut ctx.shared.borrow_mut().gui);
    for (at, value) in [(0x100, 310), (0x104, 60), (0x108, 390), (0x10C, 84)] {
        memory.write_u32(at, value).unwrap();
    }
    let result = call(&ctx, &mut memory, "MapWindowPoints", &[0, PARENT, 0x100, 2]);
    assert_eq!(result, make_long(-400, -50));
    let read = |memory: &mut Sparse, at: u32| memory.read_u32(at).unwrap() as i32;
    assert_eq!([read(&mut memory, 0x100), read(&mut memory, 0x104), read(&mut memory, 0x108), read(&mut memory, 0x10C)], [10, 10, 90, 34]);
    memory.write_u32(0x200, 20).unwrap();
    memory.write_u32(0x204, 5).unwrap();
    assert_eq!(call(&ctx, &mut memory, "ClientToScreen", &[PARENT, 0x200]), 1);
    assert_eq!((read(&mut memory, 0x200), read(&mut memory, 0x204)), (380, 55));
    call(&ctx, &mut memory, "ScreenToClient", &[PARENT, 0x200]);
    assert_eq!((read(&mut memory, 0x200), read(&mut memory, 0x204)), (20, 5));
}

#[test]
fn invalidate_rect_is_in_a_mirrored_windows_own_coordinates() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    form(&mut ctx.shared.borrow_mut().gui);
    for (at, value) in [(0x100, 0), (0x104, 0), (0x108, 10), (0x10C, 10)] {
        memory.write_u32(at, value).unwrap();
    }
    call(&ctx, &mut memory, "ValidateRect", &[PARENT, 0]);
    call(&ctx, &mut memory, "InvalidateRect", &[PARENT, 0x100, 0]);
    // Its update region is on the surface: logical [0, 10) at the right.
    let update = ctx.shared.borrow().gui.window(PARENT).unwrap().update.bounds();
    assert_eq!(edges(update), (290, 0, 300, 10));
    // GetUpdateRect says it as the program put it.
    call(&ctx, &mut memory, "GetUpdateRect", &[PARENT, 0x200, 0]);
    let rect: Vec<i32> = (0..4).map(|i| memory.read_u32(0x200 + i * 4).unwrap() as i32).collect();
    assert_eq!(rect, [0, 0, 10, 10]);
    // The button, at the right, is invalidated with what covers it.
    call(&ctx, &mut memory, "ValidateRect", &[BUTTON, 0]);
    for (at, value) in [(0x100, 15), (0x104, 15), (0x108, 20), (0x10C, 20)] {
        memory.write_u32(at, value).unwrap();
    }
    call(&ctx, &mut memory, "InvalidateRect", &[PARENT, 0x100, 0]);
    assert!(!ctx.shared.borrow().gui.window(BUTTON).unwrap().update.is_empty(), "logical 15 is on the button (10..90)");
}

/// An overlapped window with a vertical scroll bar, mirrored or not.
fn overlapped(hwnd: u32, ex_style: u32) -> GuestWindow {
    let style = WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_VSCROLL | WS_VISIBLE;
    GuestWindow { hwnd, title: "Mirrored".into(), width: 300, height: 200, style, ex_style, visible: true, scroll: [(0, 100, 0, 10); 2], ..Default::default() }
}

#[test]
fn the_non_client_area_is_mirrored() {
    let (rtl, ltr) = (overlapped(PARENT, WS_EX_LAYOUTRTL), overlapped(PLAIN, 0));
    // The caption buttons at the left, the close button leftmost.
    let (close, max, min) = caption_buttons(&rtl);
    let (close_ltr, _, _) = caption_buttons(&ltr);
    let (close, max, min) = (close.unwrap(), max.unwrap(), min.unwrap());
    assert_eq!((close.left, close.right), (300 - close_ltr.unwrap().right, 300 - close_ltr.unwrap().left));
    assert!(close.right <= max.left && max.right <= min.left, "close, maximize, minimize from the left");
    let (cx, cy) = (close.left + 3, close.top + 3);
    assert_eq!(nc_hit_test(&rtl, cx, cy), HTCLOSE);
    assert_ne!(nc_hit_test(&ltr, cx, cy), HTCLOSE);
    // The icon (the window menu) at the right.
    assert_eq!(nc_hit_test(&rtl, 300 - 10, cy), HTSYSMENU);
    assert_eq!(nc_hit_test(&ltr, 10, cy), HTSYSMENU);
    assert_ne!(nc_hit_test(&rtl, 10, cy), HTSYSMENU);
    // The vertical scroll bar at the left; the client area as wide.
    let (l, t, r, _) = nc_insets(&rtl);
    let (l2, _, r2, _) = nc_insets(&ltr);
    assert_eq!((l, r), (r2, l2));
    assert_eq!(client_size(&rtl), client_size(&ltr));
    assert_eq!(nc_hit_test(&rtl, l - 3, t + 20), HTVSCROLL);
    assert_eq!(nc_hit_test(&rtl, 300 - r - 3, t + 20), HTCLIENT);
    assert_eq!(nc_hit_test(&ltr, 300 - r2 + 3, t + 20), HTVSCROLL);
    let (vertical, _, _) = scroll_bar_rects(&rtl, rtl.style);
    assert_eq!(vertical.unwrap().right, l);
}

#[test]
fn a_mirrored_windows_frame_is_painted_mirrored_its_title_right_aligned() {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(overlapped(PARENT, WS_EX_LAYOUTRTL));
        shared.gui.windows.push(overlapped(PLAIN, 0));
        for hwnd in [PARENT, PLAIN] {
            super::super::ensure_surface(&mut shared, hwnd);
            paint_nc(&mut shared, hwnd);
        }
    }
    let shared = ctx.shared.borrow();
    let pixel = |hwnd: u32, x: i32, y: i32| shared.gdi.surfaces.get(&hwnd).unwrap().get(x, y);
    // The close button's picture, moved (not reflected) to the left.
    let (close, _, _) = caption_buttons(shared.gui.window(PARENT).unwrap());
    let (close_ltr, _, _) = caption_buttons(shared.gui.window(PLAIN).unwrap());
    let (close, close_ltr) = (close.unwrap(), close_ltr.unwrap());
    for y in close.top..close.bottom {
        for i in 0..close.width() {
            assert_eq!(pixel(PARENT, close.left + i, y), pixel(PLAIN, close_ltr.left + i, y), "close button at +{i}, {y}");
        }
    }
    // The title: its ink in the caption's right half, beside the icon
    // (between the buttons and the icon), the plain one's at the left.
    let inked = |hwnd: u32, xs: std::ops::Range<i32>| -> Vec<i32> {
        let caption_colour = pixel(hwnd, 150, close.top + 1);
        xs.filter(|&x| (close.top..close.bottom).any(|y| pixel(hwnd, x, y) != caption_colour)).collect()
    };
    let (ink, ink_ltr) = (inked(PARENT, 90..276), inked(PLAIN, 22..210));
    assert!(!ink_ltr.is_empty() && *ink_ltr.first().unwrap() < 60, "the plain title at the left: {ink_ltr:?}");
    assert!(!ink.is_empty() && *ink.first().unwrap() > 150, "the mirrored title at the right: {ink:?}");
    // The scroll bar at the left: the mirrored window's column at its
    // left is the plain one's at its right.
    let (l, t, _, _) = nc_insets(shared.gui.window(PARENT).unwrap());
    let (_, _, r2, _) = nc_insets(shared.gui.window(PLAIN).unwrap());
    let y = t + 30;
    assert_eq!(pixel(PARENT, l - 8, y), pixel(PLAIN, 300 - r2 + 8, y));
    assert_ne!(pixel(PARENT, l - 8, y), pixel(PLAIN, l - 8, y));
}

#[test]
fn set_process_default_layout_mirrors_the_windows_made_with_no_parent() {
    let mut layout = ProcessLayout::default();
    assert_eq!(set_process_layout(&mut layout, 2), Err(87), "only 0 or LAYOUT_RTL");
    assert_eq!(set_process_layout(&mut layout, LAYOUT_RTL), Ok(()));
    assert_eq!(with_process_layout(0, 0, layout), WS_EX_LAYOUTRTL);
    assert_eq!(with_process_layout(0, 0x1234, layout), 0, "an owned window: not");
    assert_eq!(with_process_layout(0, 0, ProcessLayout(0)), 0);

    // Through USER32: GetProcessDefaultLayout says it, CreateWindowEx
    // follows it (the Static class's procedure a built-in one).
    const STATIC_PROC: u32 = 0x7F00_0200;
    let ctx = ApiContext {
        procs: std::rc::Rc::new([(STATIC_PROC, "OTW_StaticProc".to_string())].into_iter().collect()),
        builtin: std::rc::Rc::new([("OTW_StaticProc".to_string(), STATIC_PROC)].into_iter().collect()),
        ..ApiContext::default()
    };
    let mut memory = Sparse::new(4);
    assert_eq!(call(&ctx, &mut memory, "GetProcessDefaultLayout", &[0x100]), 1);
    assert_eq!(memory.read_u32(0x100), Some(0));
    assert_eq!(call(&ctx, &mut memory, "SetProcessDefaultLayout", &[3]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 87);
    assert_eq!(call(&ctx, &mut memory, "SetProcessDefaultLayout", &[LAYOUT_RTL]), 1);
    assert_eq!(call(&ctx, &mut memory, "GetProcessDefaultLayout", &[0x100]), 1);
    assert_eq!(memory.read_u32(0x100), Some(LAYOUT_RTL));
    let made = |ctx: &ApiContext, memory: &mut Sparse, parent: u32| {
        let params = super::super::CreateParams { class: "Static".into(), style: WS_POPUP, width: 20, height: 20, parent, ..Default::default() };
        let hwnd = super::super::create_window(ctx, memory, params);
        ctx.shared.borrow().gui.window(hwnd).map(|w| w.ex_style & WS_EX_LAYOUTRTL)
    };
    let top = made(&ctx, &mut memory, 0);
    assert_eq!(top, Some(WS_EX_LAYOUTRTL), "{:?}", ctx.shared.borrow().gui.windows.iter().map(|w| (w.hwnd, w.class.clone())).collect::<Vec<_>>());
    let owner = ctx.shared.borrow().gui.windows.last().unwrap().hwnd;
    assert_eq!(made(&ctx, &mut memory, owner), Some(0), "an owned window is not mirrored");
    assert_eq!(call(&ctx, &mut memory, "SetProcessDefaultLayout", &[0]), 1);
    assert_eq!(made(&ctx, &mut memory, 0), Some(0));
}
