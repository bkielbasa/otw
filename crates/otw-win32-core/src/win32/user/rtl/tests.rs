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
    let (ink, ink_ltr) = (inked(PARENT, 115..276), inked(PLAIN, 24..185));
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
    // (As Windows Server 2022 and 2025 answer, #828: run 50311576625 of
    // the MIRROR guest. 2 and 4 are taken and read back, 8 and above fail
    // with ERROR_INVALID_PARAMETER and change nothing.)
    assert_eq!(set_process_layout(&mut layout, 2), Ok(()));
    assert_eq!(layout.0, 2);
    assert_eq!(with_process_layout(0, 0, "Static", layout), 0, "2 mirrors nothing");
    assert_eq!(set_process_layout(&mut layout, 4), Ok(()));
    assert_eq!(set_process_layout(&mut layout, 8), Err(87));
    assert_eq!(set_process_layout(&mut layout, 0x8000_0000), Err(87));
    assert_eq!(layout.0, 4, "kept");
    assert_eq!(set_process_layout(&mut layout, LAYOUT_RTL), Ok(()));
    assert_eq!(with_process_layout(0, 0, "Static", layout), WS_EX_LAYOUTRTL);
    assert_eq!(with_process_layout(0, 0x1234, "Static", layout), 0, "an owned window: not");
    assert_eq!(with_process_layout(0, 0, "#32770", layout), 0, "a dialog (a property sheet, a message box): not");
    assert_eq!(with_process_layout(0, 0, "Static", ProcessLayout(0)), 0);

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
    assert_eq!(call(&ctx, &mut memory, "SetProcessDefaultLayout", &[8]), 0);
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

/// #821, #828: an edit is never mirrored. The styles Windows Server 2022
/// and 2025 give the edits of a WS_EX_LAYOUTRTL window (runs 50310332519
/// and 50311576625 of the MIRROR guest).
#[test]
fn an_edit_turns_its_right_to_left_styles_round_instead_of_being_mirrored() {
    const ES_RIGHT: u32 = 0x2;
    const ES_CENTER: u32 = 0x1;
    // A plain one: ES_RIGHT, WS_EX_RIGHT | WS_EX_RTLREADING | WS_EX_LEFTSCROLLBAR.
    assert_eq!(edit_styles(0x5000_0080, WS_EX_LAYOUTRTL | 0x200), (0x5000_0082, 0x7200));
    assert_eq!(edit_styles(0x4000_0000, WS_EX_LAYOUTRTL), (0x4000_0002, 0x7000));
    // ES_RIGHT: left-aligned on the screen's left... its ES_RIGHT taken off.
    assert_eq!(edit_styles(0x4000_0000 | ES_RIGHT, WS_EX_LAYOUTRTL), (0x4000_0000, 0x7000));
    assert_eq!(edit_styles(0x4000_0000 | ES_CENTER, WS_EX_LAYOUTRTL), (0x4000_0001, 0x7000));
    // WS_EX_RIGHT | WS_EX_RTLREADING: those off, WS_EX_LEFTSCROLLBAR on.
    assert_eq!(edit_styles(0x4000_0000, WS_EX_LAYOUTRTL | 0x3000), (0x4000_0002, 0x4000));
    // Not in a mirrored window: as given.
    assert_eq!(edit_styles(0x4000_0000, 0x200), (0x4000_0000, 0x200));
}

/// #821: a mirrored window's own horizontal scroll bar runs from its
/// right (Windows: the arrow at the screen's right is SB_LINELEFT; run
/// 50310332519).
#[test]
fn a_mirrored_windows_horizontal_scroll_bar_runs_from_its_right() {
    assert_eq!(along_bar(false, 100, 300, 105), 5, "the left arrow");
    assert_eq!(along_bar(true, 100, 300, 105), 194, "a mirrored bar's end");
    assert_eq!(along_bar(true, 100, 300, 299), 0, "its start, at the right");
    assert_eq!(along_bar(true, 100, 300, 100), 199);
}

/// #822, as Windows (run 50310332519 of the MIRROR guest): a child at x
/// 10, 80 wide, of a 400 wide mirrored window is told WINDOWPOS.x 310 by
/// WM_WINDOWPOSCHANGED and, with a border of 1, 311 by WM_MOVE: device
/// units from the parent's left edge. Moved to 20: 300 and 301.
#[test]
fn wm_move_and_wm_windowposchanged_say_a_mirrored_parents_child_in_device_units() {
    let mut gui = GuiState::default();
    const WS_BORDER: u32 = 0x0080_0000;
    gui.windows.push(GuestWindow { hwnd: PARENT, x: 100, y: 100, width: 400, height: 300, style: WS_POPUP | WS_VISIBLE, ex_style: WS_EX_LAYOUTRTL, visible: true, ..Default::default() });
    gui.windows.push(GuestWindow { hwnd: BUTTON, parent: PARENT, x: 10, y: 10, width: 80, height: 24, style: WS_CHILD | WS_VISIBLE | WS_BORDER, ex_style: WS_EX_LAYOUTRTL, visible: true, ..Default::default() });
    gui.windows.push(GuestWindow { hwnd: PLAIN, x: 500, y: 100, width: 400, height: 300, style: WS_POPUP | WS_VISIBLE, visible: true, ..Default::default() });
    gui.windows.push(GuestWindow { hwnd: PLAIN_BUTTON, parent: PLAIN, x: 10, y: 10, width: 80, height: 24, style: WS_CHILD | WS_VISIBLE | WS_BORDER, visible: true, ..Default::default() });
    let child = |gui: &GuiState, hwnd: u32| gui.window(hwnd).cloned().unwrap();
    assert_eq!(device_left(&gui, &child(&gui, BUTTON)), 310);
    assert_eq!(super::super::client_move_point(&gui, BUTTON), Some((311, 11)));
    assert!(in_mirrored_parent(&gui, &child(&gui, BUTTON)));
    gui.window_mut(BUTTON).unwrap().x = 20;
    assert_eq!(device_left(&gui, &child(&gui, BUTTON)), 300);
    assert_eq!(super::super::client_move_point(&gui, BUTTON), Some((301, 11)));
    // Narrower from the same x: its device left edge moves (WM_MOVE
    // follows a resize with SWP_NOMOVE).
    gui.window_mut(BUTTON).unwrap().width = 90;
    assert_eq!(device_left(&gui, &child(&gui, BUTTON)), 290);
    // An unmirrored parent's child, and a top-level window: their x.
    assert_eq!(device_left(&gui, &child(&gui, PLAIN_BUTTON)), 10);
    assert!(!in_mirrored_parent(&gui, &child(&gui, PLAIN_BUTTON)));
    assert_eq!(device_left(&gui, &child(&gui, PARENT)), 100);
}

/// #822, as Windows (run 50310332519): a click at the screen's (150, 370)
/// on a mirrored window whose client area is at 100..500, 100.. is
/// WM_LBUTTONDOWN with lParam (350, 270), and WH_MOUSE's, WH_MOUSE_LL's
/// and WH_GETMESSAGE's MSG.pt points are (150, 370): the screen's.
#[test]
fn a_mouse_hooks_point_is_the_screens_and_the_messages_lparam_mirrored() {
    use crate::win32::{inputhook, GuestMessage, RawInput};
    let mut gui = GuiState::default();
    gui.windows.push(GuestWindow { hwnd: PARENT, x: 100, y: 100, width: 400, height: 300, style: WS_POPUP | WS_VISIBLE, ex_style: WS_EX_LAYOUTRTL, visible: true, ..Default::default() });
    let message = inputhook::raw_message(&gui, PARENT, &RawInput::Button { x: 150, y: 370, button: 0, down: true }).unwrap();
    assert_eq!((message.message, message.lparam), (0x0201, super::super::make_long(350, 270)));
    assert_eq!(inputhook::message_point(&gui, message), (150, 370));
    // A non-client message's lParam is the screen's already.
    let nc = GuestMessage { hwnd: PARENT, message: 0x00A1, wparam: 2, lparam: super::super::make_long(150, 105) };
    assert_eq!(inputhook::message_point(&gui, nc), (150, 105));
}

/// #821: a mirrored window's client area is painted mirrored, so the
/// built-in and common controls, which lay themselves out from x = 0 and
/// draw through the painter, are drawn from their right edge. As
/// Windows (run 50310332519 of the MIRROR guest): a list view's first
/// column, a tab control's first tab, a toolbar's first button, a status
/// bar's first part and a tree's root are at the screen's right of a
/// WS_EX_LAYOUTRTL window, while their rectangles (LVM_GETITEMRECT,
/// TCM_GETITEMRECT, ...) read as in an unmirrored one.
#[test]
fn a_mirrored_windows_painter_draws_the_mirror_image_and_text_left_to_right() {
    use crate::win32::gfx::{Region, Surface};
    const W: i32 = 100;
    let changed = |surface: &Surface, blank: &Surface, y: i32| -> Vec<i32> { (0..W).filter(|&x| surface.pixels[(y * W + x) as usize] != blank.pixels[(y * W + x) as usize]).collect() };
    let blank = Surface::new(W, 20, 32);
    let paint = |mirror: Option<i32>, draw: &dyn Fn(&mut super::super::Painter<'_>)| {
        let mut surface = Surface::new(W, 20, 32);
        let mut p = super::super::Painter { surface: &mut surface, clip: Region::from_rect(Rect::new(0, 0, W, 20)), ox: 0, oy: 0, mirror, zoom: Default::default() };
        draw(&mut p);
        surface
    };
    // A rectangle [10, 30) is the pixels [70, 90); a pixel at 0 the last.
    let filled = paint(Some(W), &|p| p.fill(Rect::new(10, 0, 30, 1), 0xFF0000));
    assert_eq!(changed(&filled, &blank, 0), (70..90).collect::<Vec<_>>());
    let dot = paint(Some(W), &|p| p.pixel(0, 0, 0xFF0000));
    assert_eq!(changed(&dot, &blank, 0), [99]);
    // Text is not reflected: the unmirrored picture, where its mirror
    // image is.
    let face = crate::win32::gfx::pick_face(16, false);
    let width = super::super::text_width_in(face, b"Hi");
    let plain = paint(None, &|p| {
        p.text_in(face, 10, 2, b"Hi", 0xFF0000);
    });
    let mirrored = paint(Some(W), &|p| {
        p.text_in(face, 10, 2, b"Hi", 0xFF0000);
    });
    let shift = (W - 10 - width) - 10;
    for y in 0..20 {
        let moved: Vec<i32> = changed(&plain, &blank, y).iter().map(|x| x + shift).collect();
        assert_eq!(changed(&mirrored, &blank, y), moved, "row {y}");
    }
    assert!((0..20).any(|y| !changed(&plain, &blank, y).is_empty()));
    // What a control clips to, and where it puts something it draws
    // itself unreflected (an image).
    let p = super::super::Painter { surface: &mut Surface::new(W, 20, 32), clip: Region::from_rect(Rect::new(0, 0, W, 20)), ox: 5, oy: 3, mirror: Some(W), zoom: Default::default() };
    assert_eq!(edges(p.device(Rect::new(10, 0, 30, 4))), (75, 3, 95, 7));
    assert_eq!(p.place(10, 16), 74);
    let ltr = super::super::Painter { surface: &mut Surface::new(W, 20, 32), clip: Region::from_rect(Rect::new(0, 0, W, 20)), ox: 5, oy: 3, mirror: None, zoom: Default::default() };
    assert_eq!(edges(ltr.device(Rect::new(10, 0, 30, 4))), (15, 3, 35, 7));
    assert_eq!(ltr.place(10, 16), 10);
}

/// The MIRROR guest's "a child keeps its place from the parent's right
/// edge" (#822; Windows Server 2022 and 2025, run 50310332519): a child
/// at x 10, 90 wide, of a mirrored window at 100, 400 wide, is at
/// 400..490 on the screen; the parent made 420 wide with SWP_NOMOVE, the
/// child is at 420..510, its own x unchanged (so no WM_MOVE tells it).
#[test]
fn a_mirrored_parents_child_keeps_its_place_from_the_right_edge_when_the_parent_is_resized() {
    let mut gui = GuiState::default();
    gui.windows.push(GuestWindow { hwnd: PARENT, x: 100, y: 100, width: 400, height: 300, style: WS_POPUP | WS_VISIBLE, ex_style: WS_EX_LAYOUTRTL, visible: true, ..Default::default() });
    gui.windows.push(GuestWindow { hwnd: BUTTON, parent: PARENT, x: 10, y: 10, width: 90, height: 24, style: WS_CHILD | WS_VISIBLE, ex_style: WS_EX_LAYOUTRTL, visible: true, ..Default::default() });
    let across = |gui: &GuiState| {
        let rect = window_screen_rect(gui, BUTTON);
        (rect.left, rect.right)
    };
    assert_eq!(across(&gui), (400, 490));
    gui.window_mut(PARENT).unwrap().width = 420;
    assert_eq!(across(&gui), (420, 510));
    assert_eq!(gui.window(BUTTON).unwrap().x, 10);
    // Back to 400 wide, at 90: it moves with the parent.
    let parent = gui.window_mut(PARENT).unwrap();
    (parent.x, parent.width) = (90, 400);
    assert_eq!(across(&gui), (390, 480));
}
