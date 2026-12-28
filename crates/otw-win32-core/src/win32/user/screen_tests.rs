//! Tests of windows of other processes, the caret and what shows on screen.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::message_tests::{PROGRESS_PROC, Sparse};

/// #557, #558: WinForms makes its ComboBox of a superclass of
/// COMBOBOX (`WindowsForms10.COMBOBOX.app...`, the combo's procedure)
/// with WS_VSCROLL for its drop-down list. The window is a combo box
/// all the same: closed to its field's height, and no scroll bar of
/// its own (the field keeps its whole width and the point right of it
/// is no HTVSCROLL).
#[test]
fn a_superclassed_combo_box_is_a_combo_box_and_shows_no_scroll_bar() {
    const COMBO_PROC: u32 = 0x7F00_0100;
    let ctx = ApiContext {
        procs: std::rc::Rc::new([(COMBO_PROC, "OTW_ComboBoxProc".to_string())].into_iter().collect()),
        builtin: std::rc::Rc::new([("OTW_ComboBoxProc".to_string(), COMBO_PROC)].into_iter().collect()),
        ..ApiContext::default()
    };
    let class = "WindowsForms10.COMBOBOX.app.0.141b42a_r8_ad1";
    ctx.shared.borrow_mut().gui.classes.push(crate::win32::GuestClass { name: class.into(), wndproc: COMBO_PROC, atom: 0xC124, ..Default::default() });
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x20, class: "Form".into(), width: 500, height: 400, visible: true, ..Default::default() });
    let mut memory = Sparse::default();
    // WS_VSCROLL | CBS_HASSTRINGS | CBS_AUTOHSCROLL | CBS_DROPDOWNLIST.
    let style = WS_CHILD | WS_VSCROLL | 0x200 | 0x40 | 3;
    let hwnd = create_window(&ctx, &mut memory, CreateParams { class: class.into(), style, parent: 0x20, width: 220, height: 106, ..CreateParams::default() });
    assert_ne!(hwnd, 0);
    let window = ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
    assert!(window.combo, "a combo box");
    // Its field in the System font until WM_SETFONT (#569).
    assert_eq!(window.height, crate::win32::gfx::system_face().height + 8, "closed to its field");
    assert_eq!(nc_insets(&window).2, 0, "no scroll bar right of the field");
    assert_ne!(nc_hit_test(&window, window.width - 2, 10), HTVSCROLL);
    // A plain window of a class of its own with WS_VSCROLL keeps its bar.
    let plain = GuestWindow { class: "Mine".into(), style: WS_CHILD | WS_VSCROLL, width: 220, height: 106, ..Default::default() };
    assert_eq!(nc_insets(&plain).2, SCROLL_SIZE);
}

/// A process that registered `class` (its procedure the progress
/// bar's, built in) and made a window of it with `style`, `parent` and
/// `title` on its first thread.
pub(super) fn process_with_window(class: &str, style: u32, parent: u32, title: &str) -> (ApiContext, u32) {
    let pid = crate::win32::kobj::with(|k| k.new_pid(1, false));
    let ctx = ApiContext {
        procs: std::rc::Rc::new([(PROGRESS_PROC, "OTW_ProgressProc".to_string())].into_iter().collect()),
        builtin: std::rc::Rc::new([("OTW_ProgressProc".to_string(), PROGRESS_PROC)].into_iter().collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().pid = pid;
    ctx.shared.borrow_mut().gui.classes.push(crate::win32::GuestClass { name: class.into(), wndproc: PROGRESS_PROC, atom: 0xC123, ..Default::default() });
    let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
    let params = CreateParams { class: class.into(), title: title.as_bytes().to_vec(), style, parent, width: 10, height: 10, ..CreateParams::default() };
    let hwnd = create_window(&ctx, &mut memory, params);
    assert_ne!(hwnd, 0);
    (ctx, hwnd)
}

pub(super) fn another_process() -> ApiContext {
    let asker = ApiContext::default();
    asker.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(1, false));
    asker
}

pub(super) fn end_process(ctx: &ApiContext) {
    let pid = ctx.shared.borrow().pid;
    crate::win32::kobj::with(|k| k.end(pid, 0));
}

#[test]
fn a_window_of_another_process_made_our_child_shows_what_it_draws_in_ours() {
    // Firefox's GPU process sizes its drawing by the browser window
    // (GetClientRect of another process's window), and the browser
    // process makes the GPU process's compositor window a child of its
    // own (SetParent across processes): the frames drawn for that
    // window go into the browser window (#206).
    let (browser, browser_hwnd) = process_with_window("OTW_Browser_206", WS_POPUP | WS_VISIBLE, 0, "Browser");
    let (gpu, compositor) = process_with_window("OTW_Compositor_206", WS_POPUP | WS_VISIBLE, 0, "");
    let browser_pid = browser.shared.borrow().pid;
    browser.shared.borrow_mut().gdi.surfaces.insert(browser_hwnd, crate::win32::gfx::Surface::new(10, 10, 32));
    let mut gpu_memory = Sparse(Default::default(), crate::win32::tid::first_thread(gpu.shared.borrow().pid));
    let mut browser_memory = Sparse(Default::default(), crate::win32::tid::first_thread(browser_pid));
    let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    // The browser process publishes its top-level windows when it
    // looks for messages.
    crate::win32::xmsg::take(&browser);
    assert_eq!(call(&gpu, &mut gpu_memory, "GetClientRect", &[browser_hwnd, 0x5000]), 1);
    assert_eq!(read_rect(&mut gpu_memory, 0x5000), Some(Rect::new(0, 0, 10, 10)));
    assert_eq!(call(&gpu, &mut gpu_memory, "IsWindowVisible", &[browser_hwnd]), 1);
    // The browser process takes the compositor window in.
    assert_ne!(call(&browser, &mut browser_memory, "SetParent", &[compositor, browser_hwnd]), 0);
    assert_eq!(crate::win32::embed::route(&gpu, compositor), Some((browser_pid, browser_hwnd, 0, 0)));
    // A frame drawn for it shows over the browser window once the
    // browser process looks for messages.
    let frame = crate::win32::embed::Frame { target: browser_hwnd, source: compositor, x: 2, y: 3, width: 2, height: 1, pixels: vec![0x123456, 0x654321], alpha: false };
    crate::win32::embed::post(browser_pid, frame);
    browser.shared.borrow_mut().gui.take_dirty();
    crate::win32::xmsg::take(&browser);
    assert!(browser.shared.borrow().gui.is_dirty(), "the desktop draws it");
    let shown = shown_on_screen(&browser, browser_hwnd);
    assert_eq!(shown[3 * 10 + 2], 0x123456);
    assert_eq!(shown[3 * 10 + 3], 0x654321);
    // Given back (SetParent to the desktop): it draws for itself
    // again, and its last frame goes from the browser window.
    call(&browser, &mut browser_memory, "SetParent", &[compositor, 0]);
    assert_eq!(crate::win32::embed::route(&gpu, compositor), None);
    crate::win32::xmsg::take(&browser);
    assert!(browser.shared.borrow().gdi.layers.is_empty());
    assert_eq!(shown_on_screen(&browser, browser_hwnd)[3 * 10 + 2], 0);
    end_process(&gpu);
    end_process(&browser);
}

/// Top-level window `top` as the desktop shows it: its surface with
/// its layer over it, 0RGB.
fn shown_on_screen(ctx: &ApiContext, top: u32) -> Vec<u32> {
    let shared = ctx.shared.borrow();
    let size = shared.gdi.surfaces.get(&top).map(|s| (s.width, s.height)).unwrap();
    let mut screen = crate::win32::gfx::Surface::new(size.0, size.1, 32);
    if let Some(shot) = crate::win32::gdi::compose_window(&shared, top, &mut screen, 0, 0, true) {
        shot.draw_on(&mut screen, 0, 0, &crate::win32::gfx::Region::empty());
    }
    screen.pixels.iter().map(|p| p & 0xFF_FFFF).collect()
}

#[test]
fn a_windows_size_is_never_more_than_32767() {
    // #350: SetWindowPos and MoveWindow kept any i32 the program gave
    // as the window's size, and its surface followed.
    let (ctx, hwnd) = process_with_window("OTW_Big_350", WS_POPUP, 0, "");
    let pid = ctx.shared.borrow().pid;
    let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    call(&mut memory, "SetWindowPos", &[hwnd, 0, 0, 0, 0x7FFF_FFFF, 0x7FFF_FFFF, 0x0014]);
    let window = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height));
    assert_eq!(window, Some((WINDOW_SIZE_LARGEST, WINDOW_SIZE_LARGEST)));
    call(&mut memory, "MoveWindow", &[hwnd, 0, 0, 0x10_0000, 200, 0]);
    let window = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.width, w.height));
    assert_eq!(window, Some((WINDOW_SIZE_LARGEST, 200)));
}

#[test]
fn another_process_sees_a_popup_sized_and_shown_before_its_owner_looks_for_messages() {
    // Issue #266: Firefox's browser process makes a popup panel, sizes
    // and shows it, and the GPU process draws its first frame at once,
    // sizing its compositor window by the popup's client area
    // (GetClientRect of the browser's window). OTW told other
    // processes about a window only when its own process next looked
    // for messages: GetClientRect failed, the compositor window stayed
    // 1x1, the panel's only frame was composed into it, and the panel
    // stayed black.
    let (browser, popup) = process_with_window("OTW_Panel_266", WS_POPUP, 0, "");
    let browser_pid = browser.shared.borrow().pid;
    let mut browser_memory = Sparse(Default::default(), crate::win32::tid::first_thread(browser_pid));
    let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    let gpu = another_process();
    let mut gpu_memory = Sparse(Default::default(), crate::win32::tid::first_thread(gpu.shared.borrow().pid));
    // SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW
    call(&browser, &mut browser_memory, "SetWindowPos", &[popup, 0, 916, 80, 373, 133, 0x0054]);
    assert_eq!(call(&gpu, &mut gpu_memory, "GetClientRect", &[popup, 0x5000]), 1);
    assert_eq!(read_rect(&mut gpu_memory, 0x5000), Some(Rect::new(0, 0, 373, 133)));
    assert_eq!(call(&gpu, &mut gpu_memory, "IsWindowVisible", &[popup]), 1);
    // Hidden again: told at once too.
    call(&browser, &mut browser_memory, "ShowWindow", &[popup, 0]);
    assert_eq!(call(&gpu, &mut gpu_memory, "IsWindowVisible", &[popup]), 0);
    end_process(&gpu);
    end_process(&browser);
}

#[test]
fn a_frame_from_another_process_stays_over_a_popup_that_paints_itself_black() {
    // Issue #266: Firefox's GPU process draws each popup panel in a
    // compositor window that the browser makes a child of the popup.
    // The popup's WM_PAINT fills its client area black (on Windows,
    // a transparent window's black is see-through, and the child's
    // DirectComposition content is above it anyway). OTW copied the
    // GPU process's frame into the popup's surface, so that fill drew
    // over it; the panel is static and no frame came again: a black
    // panel for good. A frame that came before the popup was shown
    // was clipped away, too.
    let (browser, popup) = process_with_window("OTW_Popup_266", WS_POPUP, 0, "");
    let (gpu, compositor) = process_with_window("OTW_Compositor_266", WS_POPUP, 0, "");
    let browser_pid = browser.shared.borrow().pid;
    let mut browser_memory = Sparse(Default::default(), crate::win32::tid::first_thread(browser_pid));
    let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    assert_ne!(call(&browser, &mut browser_memory, "SetParent", &[compositor, popup]), 0);
    // The panel's frame comes while the popup is still hidden.
    let frame = crate::win32::embed::Frame { target: popup, source: compositor, x: 0, y: 0, width: 10, height: 10, pixels: vec![0xFF_FFFF; 100], alpha: false };
    crate::win32::embed::post(browser_pid, frame);
    crate::win32::xmsg::take(&browser);
    // Then it shows, and paints itself black.
    call(&browser, &mut browser_memory, "ShowWindow", &[popup, 4]);
    let hdc = call(&browser, &mut browser_memory, "GetDC", &[popup]);
    let _ = browser_memory.write_bytes(0x6000, &[0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0]);
    // (COLOR_WINDOWTEXT + 1: black.)
    call(&browser, &mut browser_memory, "FillRect", &[hdc, 0x6000, 9]);
    assert_eq!(browser.shared.borrow().gdi.surfaces[&popup].pixels[0] & 0xFF_FFFF, 0, "drawn on the popup");
    call(&browser, &mut browser_memory, "ReleaseDC", &[popup, hdc]);
    crate::win32::xmsg::take(&browser);
    let shown = shown_on_screen(&browser, popup);
    assert_eq!(shown[0], 0xFF_FFFF, "the panel, not the black under it");
    assert_eq!(shown[99], 0xFF_FFFF);
    // A shaped popup (SetWindowRgn, #259): the panel stops at the
    // region like anything else the popup shows.
    browser.shared.borrow_mut().gui.window_mut(popup).unwrap().region = Some(crate::win32::gfx::Region::from_rect(Rect::new(0, 0, 5, 10)));
    let shown = shown_on_screen(&browser, popup);
    assert_eq!(shown[4], 0xFF_FFFF, "inside the region");
    assert_eq!(shown[5], 0, "outside it");
    // The GPU process ends: its window goes, and the panel with it.
    end_process(&gpu);
    crate::win32::xmsg::take(&browser);
    assert!(browser.shared.borrow().gdi.layers.is_empty());
    end_process(&browser);
}

/// #630: a visible top-level window of 40 by 30 pixels, its client
/// area white, and a child of it.
fn caret_scene() -> (ApiContext, Sparse, u32, u32) {
    let (ctx, top) = process_with_window("OTW_Caret_630", WS_POPUP | WS_VISIBLE, 0, "");
    let pid = ctx.shared.borrow().pid;
    let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
    let params = CreateParams { class: "OTW_Caret_630".into(), style: WS_CHILD | WS_VISIBLE, parent: top, x: 20, y: 10, width: 10, height: 10, ..CreateParams::default() };
    let child = create_window(&ctx, &mut memory, params);
    {
        let mut shared = ctx.shared.borrow_mut();
        let window = shared.gui.window_mut(top).unwrap();
        (window.width, window.height) = (40, 30);
        let mut surface = crate::win32::gfx::Surface::new(40, 30, 24);
        surface.pixels.fill(0xFF_FFFF);
        shared.gdi.surfaces.insert(top, surface);
    }
    (ctx, memory, top, child)
}

/// Window `top` composed at (0, 0) of a black screen at `now_us`.
fn composed_at(ctx: &ApiContext, top: u32, now_us: u64) -> (Vec<u32>, Option<u64>) {
    let shared = ctx.shared.borrow();
    let surface = &shared.gdi.surfaces[&top];
    let mut screen = crate::win32::gfx::Surface::new(40, 30, 24);
    let shot = crate::win32::gdi::shoot_window_at(&shared, top, now_us).unwrap();
    let due = shot.caret_due();
    shot.compose(surface, &mut screen, 0, 0, true);
    (screen.pixels, due)
}

/// #630: a program that draws no caret of its own (a terminal, a
/// custom editor) shows the system caret: an XOR of its rectangle at
/// its place in the window's client area, on for GetCaretBlinkTime
/// milliseconds from ShowCaret or SetCaretPos, then off as long.
#[test]
fn the_system_caret_blinks_as_an_xor_of_its_rectangle() {
    let (ctx, mut memory, top, _) = caret_scene();
    let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
    assert_eq!(call("SetCaretPos", &[1, 1]), 0, "no caret yet");
    call("CreateCaret", &[top, 0, 2, 10]);
    call("SetCaretPos", &[5, 6]);
    let at = |pixels: &[u32], x: i32, y: i32| pixels[(y * 40 + x) as usize];
    let since = ctx.shared.borrow().gui.caret_since;
    let (pixels, due) = composed_at(&ctx, top, since);
    assert_eq!((at(&pixels, 5, 6), due), (0xFF_FFFF, None), "hidden until ShowCaret");
    call("ShowCaret", &[top]);
    let since = ctx.shared.borrow().gui.caret_since;
    let blink = u64::from(crate::win32::caret::BLINK_MS) * 1000;
    for period in 0..4u64 {
        for now in [since + period * blink, since + (period + 1) * blink - 1] {
            let (pixels, due) = composed_at(&ctx, top, now);
            let on = period % 2 == 0;
            let caret = if on { 0 } else { 0xFF_FFFF };
            assert_eq!(at(&pixels, 5, 6), caret, "period {period}");
            assert_eq!(at(&pixels, 6, 15), caret, "its bottom right pixel");
            assert_eq!(at(&pixels, 7, 6), 0xFF_FFFF, "2 pixels wide");
            assert_eq!(at(&pixels, 5, 16), 0xFF_FFFF, "10 tall");
            assert_eq!(pixels.iter().filter(|&&p| p == 0).count(), if on { 20 } else { 0 });
            assert_eq!(due, Some(since + (period + 1) * blink));
        }
    }
    // Moved: on again from then, at its new place.
    let (pixels, _) = composed_at(&ctx, top, since + blink);
    assert_eq!(at(&pixels, 5, 6), 0xFF_FFFF, "off");
    call("SetCaretPos", &[30, 2]);
    let moved = ctx.shared.borrow().gui.caret_since;
    let (pixels, _) = composed_at(&ctx, top, moved);
    assert_eq!((at(&pixels, 5, 6), at(&pixels, 30, 2)), (0xFF_FFFF, 0));
    // HideCaret: none; the surface itself never has it.
    call("HideCaret", &[top]);
    assert_eq!(composed_at(&ctx, top, moved).0.iter().filter(|&&p| p == 0).count(), 0);
    assert!(ctx.shared.borrow().gdi.surfaces[&top].pixels.iter().all(|&p| p == 0xFF_FFFF));
    // SetCaretBlinkTime(INFINITE): always on.
    call("ShowCaret", &[top]);
    let modern = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::modern::dispatch(ctx, memory, name, args).unwrap().value;
    assert_eq!(modern(&ctx, &mut memory, "GetCaretBlinkTime", &[]), 530);
    modern(&ctx, &mut memory, "SetCaretBlinkTime", &[u32::MAX]);
    let (pixels, due) = composed_at(&ctx, top, moved + 7 * blink);
    assert_eq!((at(&pixels, 30, 2), due), (0, None));
}

/// #655: GetCaretBlinkTime starts from the user's CursorBlinkRate
/// (Control Panel\Desktop, a REG_SZ of milliseconds, -1 for none) and
/// the system caret blinks at it; SetCaretBlinkTime is system-wide:
/// another program's GetCaretBlinkTime and caret follow it, until
/// log-off, when the user's rate counts again (it is not saved).
#[test]
fn the_caret_blinks_at_the_users_rate_and_set_caret_blink_time_is_everyones() {
    let (ctx, mut memory, top, _) = caret_scene();
    let (other, mut other_memory, other_top, _) = caret_scene();
    crate::win32::registry::set_current_user(&["HKEY_USERS".into(), "S-1-5-21-655-655-655-1001".into()]);
    let desktop = "HKEY_CURRENT_USER\\Control Panel\\Desktop";
    let modern = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::modern::dispatch(ctx, memory, name, args).unwrap().value;
    assert_eq!(modern(&ctx, &mut memory, "GetCaretBlinkTime", &[]), 530, "Windows' default without one");
    crate::win32::registry::set_string(desktop, "CursorBlinkRate", b"300");
    assert_eq!(modern(&ctx, &mut memory, "GetCaretBlinkTime", &[]), 300);
    let shown = |ctx: &ApiContext, memory: &mut Sparse, top: u32| {
        for (name, args) in [("CreateCaret", vec![top, 0, 2, 10]), ("SetCaretPos", vec![5, 6]), ("ShowCaret", vec![top])] {
            dispatch(ctx, memory, &ImportName::ByName(name.into()), &args, 0).unwrap();
        }
        ctx.shared.borrow().gui.caret_since
    };
    let since = shown(&ctx, &mut memory, top);
    assert_eq!(composed_at(&ctx, top, since).1, Some(since + 300_000), "its caret blinks at the user's rate");
    let other_since = shown(&other, &mut other_memory, other_top);
    // Another program sets it: every caret, every program's answer.
    assert_eq!(modern(&other, &mut other_memory, "SetCaretBlinkTime", &[800]), 1);
    assert_eq!(modern(&ctx, &mut memory, "GetCaretBlinkTime", &[]), 800);
    assert_eq!(composed_at(&ctx, top, since).1, Some(since + 800_000));
    let (pixels, due) = composed_at(&ctx, top, since + 500_000);
    assert_eq!((pixels[6 * 40 + 5], due), (0, Some(since + 800_000)), "still on at 500 ms");
    let other_since_now = other.shared.borrow().gui.caret_since;
    assert!(other_since_now >= other_since);
    assert_eq!(composed_at(&other, other_top, other_since_now).1, Some(other_since_now + 800_000));
    // The user's rate changed meanwhile: what was set this session wins.
    crate::win32::registry::set_string(desktop, "CursorBlinkRate", b"-1");
    assert_eq!(modern(&ctx, &mut memory, "GetCaretBlinkTime", &[]), 800);
    // Log-off (and on): the user's rate again, -1 none.
    crate::win32::security::store::end_session();
    assert_eq!(modern(&ctx, &mut memory, "GetCaretBlinkTime", &[]), u32::MAX);
    crate::win32::registry::delete_value(desktop, "CursorBlinkRate");
    assert_eq!(modern(&ctx, &mut memory, "GetCaretBlinkTime", &[]), 530);
}

/// #630: CreateCaret with a bitmap XORs the bitmap (its size, not the
/// width and height asked for); `(HBITMAP)1` is a grey caret; a
/// child's caret is in its own client area and clipped to it.
#[test]
fn a_bitmap_or_grey_caret_and_a_childs_caret() {
    let (ctx, mut memory, top, child) = caret_scene();
    let mut bitmap = crate::win32::gfx::Surface::new(3, 2, 24);
    bitmap.pixels.copy_from_slice(&[0xFF_FFFF, 0, 0x00_FF00, 0, 0xFF_FFFF, 0]);
    let handle = ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: bitmap, dib: None }));
    let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
    call("CreateCaret", &[top, handle, 9, 9]);
    call("SetCaretPos", &[1, 1]);
    call("ShowCaret", &[0]);
    let at = |pixels: &[u32], x: i32, y: i32| pixels[(y * 40 + x) as usize];
    let since = ctx.shared.borrow().gui.caret_since;
    let (pixels, _) = composed_at(&ctx, top, since);
    assert_eq!([at(&pixels, 1, 1), at(&pixels, 2, 1), at(&pixels, 3, 1)], [0, 0xFF_FFFF, 0xFF_00FF]);
    assert_eq!([at(&pixels, 1, 2), at(&pixels, 2, 2), at(&pixels, 3, 2)], [0xFF_FFFF, 0, 0xFF_FFFF]);
    assert_eq!(at(&pixels, 4, 1), 0xFF_FFFF, "the bitmap's 3 pixels wide, not 9");
    assert_eq!(at(&pixels, 1, 3), 0xFF_FFFF);
    call("CreateCaret", &[top, 1, 2, 2]);
    call("ShowCaret", &[0]);
    let since = ctx.shared.borrow().gui.caret_since;
    assert_eq!(at(&composed_at(&ctx, top, since).0, 0, 0), 0x7F_7F7F, "grey");
    // The child's caret: at (20, 10) of the top-level window, cut at
    // the child's edge.
    call("CreateCaret", &[child, 0, 4, 20]);
    call("SetCaretPos", &[8, 0]);
    call("ShowCaret", &[child]);
    let since = ctx.shared.borrow().gui.caret_since;
    let (pixels, _) = composed_at(&ctx, top, since);
    assert_eq!((at(&pixels, 28, 10), at(&pixels, 29, 19)), (0, 0));
    assert_eq!((at(&pixels, 30, 10), at(&pixels, 28, 20), at(&pixels, 0, 0)), (0xFF_FFFF, 0xFF_FFFF, 0xFF_FFFF));
    assert_eq!(pixels.iter().filter(|&&p| p == 0).count(), 2 * 10);
}

/// #630: Windows hides the caret while its window paints (BeginPaint
/// to EndPaint), and destroys it with its window.
#[test]
fn the_caret_hides_while_its_window_paints_and_goes_with_it() {
    let (ctx, mut memory, top, child) = caret_scene();
    let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
    call("CreateCaret", &[child, 0, 1, 5]);
    call("ShowCaret", &[child]);
    let shown = || ctx.shared.borrow().gui.caret.5;
    let hdc = call("BeginPaint", &[top, 0x7000]);
    assert!(shown(), "another window painting");
    call("EndPaint", &[top, 0x7000]);
    let hdc_child = call("BeginPaint", &[child, 0x7100]);
    assert_ne!(hdc_child, 0);
    assert!(!shown(), "hidden while its window paints");
    let since = ctx.shared.borrow().gui.caret_since;
    assert!(composed_at(&ctx, top, since).0.iter().all(|&p| p != 0));
    call("EndPaint", &[child, 0x7100]);
    assert!(shown(), "shown again after");
    // Hidden by the program as well: EndPaint does not show it.
    call("BeginPaint", &[child, 0x7100]);
    call("HideCaret", &[child]);
    call("EndPaint", &[child, 0x7100]);
    assert!(!shown());
    call("ShowCaret", &[child]);
    assert!(shown());
    let _ = hdc;
    // Destroying the window (its parent) ends the caret.
    call("DestroyWindow", &[top]);
    assert_eq!(ctx.shared.borrow().gui.caret.0, 0);
    assert_eq!(call("ShowCaret", &[0]), 0);
}

/// #646: programs that draw their own caret keep a system caret only
/// to tell IMEs and screen readers where the insertion point is, and
/// show one caret, their own. Scintilla (Notepad++) creates it from an
/// all-black monochrome bitmap (CreateBitmap(1, h, 1, 1, zeros)) and
/// shows it when it draws with GDI: an XOR with black changes nothing,
/// in either phase of its blink.
#[test]
fn scintillas_black_bitmap_caret_shows_nothing() {
    let (ctx, mut memory, top, _) = caret_scene();
    // Its bits: zeros (the memory is zero where nothing was written).
    let bitmap = crate::win32::dispatch_with_memory(&ctx, &mut memory, "GDI32.dll", &ImportName::ByName("CreateBitmap".into()), &[1, 15, 1, 1, 0x5000], 0).unwrap().value;
    assert_ne!(bitmap, 0);
    let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
    call("CreateCaret", &[top, bitmap, 1, 15]);
    call("ShowCaret", &[top]);
    call("SetCaretPos", &[6, 2]);
    assert!(ctx.shared.borrow().gui.caret.5, "shown, as Scintilla shows it");
    let since = ctx.shared.borrow().gui.caret_since;
    let blink = u64::from(crate::win32::caret::BLINK_MS) * 1000;
    for now in [since, since + blink, since + 2 * blink + 7] {
        let (pixels, _) = composed_at(&ctx, top, now);
        assert!(pixels.iter().all(|&p| p == 0xFF_FFFF), "nothing drawn at {now}: the program's own caret is the only one");
    }
}

/// #646: Qt and Firefox create the system caret and move it with
/// their insertion point (IME windows and screen readers follow it)
/// but never ShowCaret it: nothing is drawn, and no frame is asked for
/// its blink.
#[test]
fn a_caret_created_and_moved_but_never_shown_draws_nothing() {
    let (ctx, mut memory, top, _) = caret_scene();
    let mut call = |name: &str, args: &[u32]| dispatch(&ctx, &mut memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
    call("CreateCaret", &[top, 0, 1, 16]);
    for x in [4, 9, 14] {
        assert_eq!(call("SetCaretPos", &[x, 3]), 1);
    }
    let since = ctx.shared.borrow().gui.caret_since;
    let blink = u64::from(crate::win32::caret::BLINK_MS) * 1000;
    for now in [since, since + blink] {
        let (pixels, due) = composed_at(&ctx, top, now);
        assert!(pixels.iter().all(|&p| p == 0xFF_FFFF));
        assert_eq!(due, None, "no blink to compose frames for");
    }
    // Where it is still tells (GetCaretPos, the caret's GUI thread info).
    let (hwnd, x, y, ..) = ctx.shared.borrow().gui.caret;
    assert_eq!((hwnd, x, y), (top, 14, 3));
}

/// Top-level window `top` composed at (0, 0) of a screen of its size
/// filled with `behind`, as the desktop does (its layer drawn too).
fn composed_over(ctx: &ApiContext, top: u32, behind: u32) -> Vec<u32> {
    let shared = ctx.shared.borrow();
    let size = shared.gdi.surfaces.get(&top).map(|s| (s.width, s.height)).unwrap();
    let mut screen = crate::win32::gfx::Surface::new(size.0, size.1, 24);
    screen.pixels.fill(behind);
    if let Some(shot) = crate::win32::gdi::compose_window(&shared, top, &mut screen, 0, 0, true) {
        shot.draw_on(&mut screen, 0, 0, &crate::win32::gfx::Region::empty());
    }
    screen.pixels
}

#[test]
fn a_glass_popup_shows_what_is_behind_its_transparent_corners() {
    // Issue #288: Firefox's popups (the app menu, panels) extend the
    // DWM frame over their whole client area (margins -1, a sheet of
    // glass), paint it black, and the GPU process composes the
    // panel into a premultiplied DirectComposition swap chain on a
    // child compositor window. Its rounded corners and shadow margin
    // have alpha 0 (or a little): on Windows they show what is behind
    // the popup; OTW showed them black.
    let (browser, popup) = process_with_window("OTW_Popup_288", WS_POPUP, 0, "");
    let (gpu, compositor) = process_with_window("OTW_Compositor_288", WS_POPUP, 0, "");
    browser.shared.borrow_mut().x64 = true;
    let browser_pid = browser.shared.borrow().pid;
    let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(browser_pid));
    let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    let dwm = |m: &mut Sparse, margin: i32| {
        let _ = m.write_bytes(0x6100, &[margin.to_le_bytes(); 4].concat());
        crate::win32::nt6::display::call(&browser, m, "DwmExtendFrameIntoClientArea", &[u64::from(popup), 0x6100]).unwrap()
    };
    assert_eq!(dwm(&mut m, -1), 0, "S_OK");
    assert!(crate::win32::gdi::see_through(&browser.shared.borrow(), popup));
    assert!(browser.shared.borrow().gdi.surfaces[&popup].alpha, "its surface keeps alpha, as the DWM's redirection surface");
    assert_ne!(call(&browser, &mut m, "SetParent", &[compositor, popup]), 0);
    call(&browser, &mut m, "ShowWindow", &[popup, 4]);
    // WM_PAINT: black (COLOR_WINDOWTEXT + 1), alpha 0 as GDI draws.
    let hdc = call(&browser, &mut m, "GetDC", &[popup]);
    let _ = m.write_bytes(0x6000, &[0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0]);
    call(&browser, &mut m, "FillRect", &[hdc, 0x6000, 9]);
    call(&browser, &mut m, "ReleaseDC", &[popup, hdc]);
    // The panel: the top row transparent (a corner), the second a
    // shadow at alpha 0x40, the rest an opaque light grey.
    let mut pixels = vec![0xFFF0_F0F0u32; 100];
    pixels[..10].fill(0);
    pixels[10..20].fill(0x4000_0000);
    let frame = crate::win32::embed::Frame { target: popup, source: compositor, x: 0, y: 0, width: 10, height: 10, pixels, alpha: true };
    crate::win32::embed::post(browser_pid, frame);
    crate::win32::xmsg::take(&browser);
    // Over a blue-grey page (0x20, 0x60, 0xA0).
    let shown = composed_over(&browser, popup, 0x2060A0);
    assert_eq!(shown[0], 0x2060A0, "the corner: what is behind");
    // The shadow: behind at (255 - 0x40) / 255: 0x18, 0x48, 0x78.
    assert_eq!(shown[10], 0x184878);
    assert_eq!(shown[99], 0xF0F0F0, "the panel");
    // No glass (margins 0): an opaque window again, its corner black.
    assert_eq!(dwm(&mut m, 0), 0);
    assert!(!browser.shared.borrow().gdi.surfaces[&popup].alpha);
    let shown = composed_over(&browser, popup, 0x2060A0);
    assert_eq!((shown[0], shown[99]), (0, 0xF0F0F0));
    end_process(&gpu);
    end_process(&browser);
}

#[test]
fn layered_windows_blend_at_their_alpha_key_and_per_pixel_alpha() {
    // Issue #288: WS_EX_LAYERED windows. SetLayeredWindowAttributes:
    // the whole window at one alpha, one colour not shown at all.
    // UpdateLayeredWindow: a picture from a 32-bit DIB section with
    // an alpha per pixel (premultiplied, AC_SRC_ALPHA).
    let (ctx, hwnd) = process_with_window("OTW_Layered_288", WS_POPUP, 0, "");
    let pid = ctx.shared.borrow().pid;
    let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
    let api = |m: &mut Sparse, dll: &str, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, m, dll, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    api(&mut m, "USER32.dll", "SetWindowLongW", &[hwnd, (-20i32) as u32, crate::win32::see_through::WS_EX_LAYERED]);
    api(&mut m, "USER32.dll", "ShowWindow", &[hwnd, 4]);
    // White, with one magenta pixel at (0, 0).
    let hdc = api(&mut m, "USER32.dll", "GetDC", &[hwnd]);
    let _ = m.write_bytes(0x6000, &[0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0]);
    let white = api(&mut m, "GDI32.dll", "GetStockObject", &[0]);
    api(&mut m, "USER32.dll", "FillRect", &[hdc, 0x6000, white]);
    api(&mut m, "GDI32.dll", "SetPixel", &[hdc, 0, 0, 0x00FF_00FF]);
    api(&mut m, "USER32.dll", "ReleaseDC", &[hwnd, hdc]);
    // (Given the style while hidden: nothing of it shows until it asks,
    // #2120, pop2120.c `hidden-set`.)
    assert_eq!(composed_over(&ctx, hwnd, 0x000010)[..2], [0x000010, 0x000010], "what is behind until it asks");
    // LWA_ALPHA | LWA_COLORKEY: half, magenta not shown.
    assert_eq!(api(&mut m, "USER32.dll", "SetLayeredWindowAttributes", &[hwnd, 0x00FF_00FF, 128, 3]), 1);
    assert_eq!(api(&mut m, "USER32.dll", "GetLayeredWindowAttributes", &[hwnd, 0x6100, 0x6104, 0x6108]), 1);
    assert_eq!((m.read_u32(0x6100), m.read_bytes(0x6104, 1).unwrap()[0], m.read_u32(0x6108)), (Some(0x00FF_00FF), 128, Some(3)));
    assert_eq!(composed_over(&ctx, hwnd, 0x000010)[..2], [0x000010, 0x808088]);
    // UpdateLayeredWindow from a top-down 10x10 32-bit DIB section:
    // (0, 0) half-transparent red, (1, 0) opaque green, the rest
    // transparent.
    let header: Vec<u8> = [40u32, 10, (-10i32) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    let _ = m.write_bytes(0x7000, &header);
    let source = api(&mut m, "GDI32.dll", "CreateCompatibleDC", &[0]);
    let section = api(&mut m, "GDI32.dll", "CreateDIBSection", &[source, 0x7000, 0, 0x7100, 0, 0]);
    assert_ne!(section, 0);
    let bits = m.read_u32(0x7100).unwrap();
    let mut picture = vec![0u32; 100];
    picture[0] = 0x8080_0000;
    picture[1] = 0xFF00_FF00;
    let _ = m.write_bytes(bits, &picture.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>());
    api(&mut m, "GDI32.dll", "SelectObject", &[source, section]);
    // SIZE 10x10, source point (0, 0), BLENDFUNCTION {AC_SRC_OVER, 0,
    // 255, AC_SRC_ALPHA}, ULW_ALPHA.
    let _ = m.write_bytes(0x7200, &[10, 0, 0, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 1]);
    assert_eq!(api(&mut m, "USER32.dll", "UpdateLayeredWindow", &[hwnd, 0, 0, 0x7200, source, 0x7208, 0, 0x7210, 2]), 1);
    let shown = composed_over(&ctx, hwnd, 0x0000FF);
    // Red 0x80, and blue behind at 127/255.
    assert_eq!(shown[..3], [0x80007F, 0x00FF00, 0x0000FF]);
    // ULW_OPAQUE: the picture as it is.
    let _ = m.write_bytes(0x7210, &[0, 0, 255, 0]);
    api(&mut m, "USER32.dll", "UpdateLayeredWindow", &[hwnd, 0, 0, 0, 0, 0, 0, 0x7210, 4]);
    assert_eq!(composed_over(&ctx, hwnd, 0x0000FF)[..3], [0x800000, 0x00FF00, 0]);
    end_process(&ctx);
}

#[test]
fn another_thread_presents_a_dib_section_into_a_window_with_bitblt() {
    // #462, #58: WPF draws a window's content on its render thread
    // (wpfgfx's software renderer), not the thread that made the
    // window, into a 32-bit DIB section whose fourth byte it leaves
    // 0, and presents it with GetDC and BitBlt (SRCCOPY). The window
    // then shows those pixels, opaque, and nothing of what is behind.
    let (ctx, hwnd) = process_with_window("OTW_Presented_462", WS_POPUP, 0, "");
    let pid = ctx.shared.borrow().pid;
    let mut ui = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
    let mut render = Sparse(Default::default(), crate::win32::tid::new_thread(pid));
    let api = |m: &mut Sparse, dll: &str, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, m, dll, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    api(&mut ui, "USER32.dll", "ShowWindow", &[hwnd, 5]);
    let header: Vec<u8> = [40u32, 10, (-10i32) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    let _ = render.write_bytes(0x7000, &header);
    let source = api(&mut render, "GDI32.dll", "CreateCompatibleDC", &[0]);
    let section = api(&mut render, "GDI32.dll", "CreateDIBSection", &[source, 0x7000, 0, 0x7100, 0, 0]);
    assert_ne!(section, 0);
    let bits = render.read_u32(0x7100).unwrap();
    // A white canvas, a red rectangle's corner, a blue and a lime
    // pixel: 0x00RRGGBB, the fourth byte 0.
    let mut picture = vec![0x00FF_FFFFu32; 100];
    picture[0] = 0x00FF_0000;
    picture[1] = 0x0000_00FF;
    picture[12] = 0x0000_FF00;
    let _ = render.write_bytes(bits, &picture.iter().flat_map(|p| p.to_le_bytes()).collect::<Vec<u8>>());
    api(&mut render, "GDI32.dll", "SelectObject", &[source, section]);
    let hdc = api(&mut render, "USER32.dll", "GetDC", &[hwnd]);
    assert_ne!(hdc, 0, "a DC of another thread's window");
    assert_eq!(api(&mut render, "GDI32.dll", "BitBlt", &[hdc, 0, 0, 10, 10, source, 0, 0, 0x00CC_0020]), 1);
    assert_eq!(api(&mut render, "USER32.dll", "ReleaseDC", &[hwnd, hdc]), 1);
    let shown = composed_over(&ctx, hwnd, 0x008080);
    assert_eq!(shown, picture, "the section's pixels, none of the desktop behind");
    // The next frame over it: one pixel changed (the label's digit),
    // the rest as it was.
    picture[55] = 0;
    let _ = render.write_bytes(bits + 55 * 4, &[0, 0, 0, 0]);
    let hdc = api(&mut render, "USER32.dll", "GetDC", &[hwnd]);
    assert_eq!(api(&mut render, "GDI32.dll", "BitBlt", &[hdc, 5, 5, 1, 1, source, 5, 5, 0x00CC_0020]), 1);
    api(&mut render, "USER32.dll", "ReleaseDC", &[hwnd, hdc]);
    assert_eq!(composed_over(&ctx, hwnd, 0x008080), picture);
    end_process(&ctx);
}

#[test]
fn a_popup_shown_without_activating_leaves_the_keys_with_the_window_under_it() {
    // #58: a WPF menu or drop-down (ILSpy's File menu) is a window of
    // its own, an owned WS_POPUP with WS_EX_NOACTIVATE that WPF shows
    // with SW_SHOWNA. The main window stays active and keeps the
    // focus, so Escape goes to it (WPF closes the menu from there).
    let (ctx, main) = process_with_window("OTW_MenuOwner_58", WS_POPUP, 0, "");
    let pid = ctx.shared.borrow().pid;
    let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
    let api = |m: &mut Sparse, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, m, "USER32.dll", &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    api(&mut m, "MoveWindow", &[main, 10, 10, 200, 100, 0]);
    api(&mut m, "ShowWindow", &[main, 5]);
    api(&mut m, "SetFocus", &[main]);
    assert_eq!((api(&mut m, "GetActiveWindow", &[]), api(&mut m, "GetFocus", &[])), (main, main));
    const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
    const WS_EX_TOOLWINDOW: u32 = 0x80;
    let params = CreateParams { ex_style: WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class: "OTW_MenuOwner_58".into(), style: WS_POPUP, parent: main, x: 15, y: 30, width: 60, height: 50, ..CreateParams::default() };
    let popup = create_window(&ctx, &mut m, params);
    assert_ne!(popup, 0);
    api(&mut m, "ShowWindow", &[popup, 8]);
    assert_eq!(api(&mut m, "IsWindowVisible", &[popup]), 1);
    assert_eq!((api(&mut m, "GetActiveWindow", &[]), api(&mut m, "GetFocus", &[])), (main, main), "SW_SHOWNA: still the main window's");
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.push_input(RawInput::Key { vk: 0x1B, down: true, ch: None, origin: None, given: None });
        shared.gui.push_input(RawInput::Key { vk: 0x1B, down: false, ch: None, origin: None, given: None });
    }
    // (The windows' WM_PAINT, never answered here, is left waiting.)
    let mut taken = Vec::new();
    for _ in 0..4 {
        let Some(message) = fetch_message(&ctx, &mut m, 0, WM_KEYDOWN, WM_KEYUP, true, false) else { break };
        taken.push((message.hwnd, message.message, message.wparam));
    }
    assert_eq!(taken, [(main, WM_KEYDOWN, 0x1B), (main, WM_KEYUP, 0x1B)]);
    end_process(&ctx);
}

#[test]
fn the_mouse_goes_through_a_layered_window_where_it_shows_nothing() {
    // Issue #337: "the areas of the window that are color-keyed or
    // whose alpha value is zero will let the mouse messages through".
    // A layered window over another of the same program, both at
    // (100, 100), 10x10.
    let (ctx, back) = process_with_window("OTW_Holes_337", WS_POPUP, 0, "");
    let pid = ctx.shared.borrow().pid;
    let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
    let params = CreateParams { class: "OTW_Holes_337".into(), style: WS_POPUP, ex_style: crate::win32::see_through::WS_EX_LAYERED, width: 10, height: 10, ..CreateParams::default() };
    let front = create_window(&ctx, &mut m, params);
    let api = |m: &mut Sparse, dll: &str, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, m, dll, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    for hwnd in [back, front] {
        // SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW
        api(&mut m, "USER32.dll", "SetWindowPos", &[hwnd, 0, 100, 100, 10, 10, 0x54]);
    }
    let at = |x: i32, y: i32| top_level_at(&ctx.shared.borrow().gui, x, y);
    let paint = |m: &mut Sparse, x: u32, colour: u32| {
        let hdc = api(m, "USER32.dll", "GetDC", &[front]);
        api(m, "GDI32.dll", "SetPixel", &[hdc, x, 0, colour]);
        api(m, "USER32.dll", "ReleaseDC", &[front, hdc]);
    };
    let hdc = api(&mut m, "USER32.dll", "GetDC", &[front]);
    let _ = m.write_bytes(0x6000, &[0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0]);
    let white = api(&mut m, "GDI32.dll", "GetStockObject", &[0]);
    api(&mut m, "USER32.dll", "FillRect", &[hdc, 0x6000, white]);
    api(&mut m, "USER32.dll", "ReleaseDC", &[front, hdc]);
    paint(&mut m, 0, 0x00FF_00FF);
    assert_eq!(at(100, 100), Some(front), "not layered yet: hit everywhere");
    // Magenta is its colour key.
    api(&mut m, "USER32.dll", "SetLayeredWindowAttributes", &[front, 0x00FF_00FF, 255, 1]);
    assert_eq!(at(100, 100), Some(back), "the key: through to the window behind");
    assert_eq!(at(101, 100), Some(front));
    assert_eq!(api(&mut m, "USER32.dll", "WindowFromPoint", &[100, 100]), back);
    // It paints (1, 0) magenta too: found when it lets the DC go.
    paint(&mut m, 1, 0x00FF_00FF);
    assert_eq!(at(101, 100), Some(back));
    // The desktop's view between frames agrees.
    let view = crate::win32::published::View::of(&ctx.shared.borrow().gui, false);
    let through: Vec<bool> = view.through.iter().map(|t| t.at(1, 0)).collect();
    assert_eq!(through, [false, true], "the back window, the layered one");
    // WS_EX_TRANSPARENT: through everywhere.
    api(&mut m, "USER32.dll", "SetWindowLongW", &[front, (-20i32) as u32, crate::win32::see_through::WS_EX_LAYERED | crate::win32::see_through::WS_EX_TRANSPARENT]);
    assert_eq!(at(105, 105), Some(back));
    end_process(&ctx);
}

#[test]
fn a_translucent_frame_from_another_process_goes_over_its_opaque_window() {
    // Issue #338: the DWM composes a child's DirectComposition visual
    // over its parent's own pixels, in any window: where the picture
    // has alpha 0 the parent's drawing shows, not black.
    let (browser, window) = process_with_window("OTW_Opaque_338", WS_POPUP, 0, "");
    let (gpu, compositor) = process_with_window("OTW_Compositor_338", WS_POPUP, 0, "");
    let pid = browser.shared.borrow().pid;
    let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
    let api = |m: &mut Sparse, dll: &str, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&browser, m, dll, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap();
    assert_ne!(api(&mut m, "USER32.dll", "SetParent", &[compositor, window]), 0);
    api(&mut m, "USER32.dll", "ShowWindow", &[window, 4]);
    let hdc = api(&mut m, "USER32.dll", "GetDC", &[window]);
    let _ = m.write_bytes(0x6000, &[0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0]);
    let white = api(&mut m, "GDI32.dll", "GetStockObject", &[0]);
    api(&mut m, "USER32.dll", "FillRect", &[hdc, 0x6000, white]);
    api(&mut m, "USER32.dll", "ReleaseDC", &[window, hdc]);
    let post = |pixels: Vec<u32>| {
        let frame = crate::win32::embed::Frame { target: window, source: compositor, x: 0, y: 0, width: 10, height: 10, pixels, alpha: true };
        crate::win32::embed::post(pid, frame);
        crate::win32::xmsg::take(&browser);
    };
    // Transparent, half-transparent black, then opaque green.
    let mut pixels = vec![0xFF00_FF00u32; 100];
    pixels[0] = 0;
    pixels[1] = 0x8000_0000;
    post(pixels);
    let shown = composed_over(&browser, window, 0x2060A0);
    // (White at 127/255: 0x7F.)
    assert_eq!(shown[..3], [0xFF_FFFF, 0x7F_7F7F, 0x00_FF00], "the window's white under the picture, not black or what is behind");
    // All opaque: copied as before.
    post(vec![0xFF12_3456; 100]);
    assert!(!browser.shared.borrow().gdi.layers[&window].translucent);
    assert_eq!(composed_over(&browser, window, 0x2060A0)[0], 0x12_3456);
    end_process(&gpu);
    end_process(&browser);
}

#[test]
fn positive_dwm_margins_make_bands_of_glass() {
    // Issue #338: margins of their own size extend the frame into the
    // client area in bands; a popup's band shows what is behind it.
    let (ctx, popup) = process_with_window("OTW_Bands_338", WS_POPUP, 0, "");
    ctx.shared.borrow_mut().x64 = true;
    let pid = ctx.shared.borrow().pid;
    let mut m = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
    // MARGINS: left 0, right 0, top 2, bottom 0.
    let _ = m.write_bytes(0x6100, &[0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(crate::win32::nt6::display::call(&ctx, &mut m, "DwmExtendFrameIntoClientArea", &[u64::from(popup), 0x6100]), Some(0));
    let glass = ctx.shared.borrow().gui.window(popup).unwrap().glass;
    assert_eq!(glass, Some(crate::win32::see_through::Glass::Margins { left: 0, right: 0, top: 2, bottom: 0 }));
    assert!(ctx.shared.borrow().gdi.surfaces[&popup].alpha);
    // GDI's black everywhere (alpha 0): the top two rows show what is
    // behind, the rest is black.
    dispatch(&ctx, &mut m, &ImportName::ByName("ShowWindow".into()), &[popup, 4], 0);
    let hdc = dispatch(&ctx, &mut m, &ImportName::ByName("GetDC".into()), &[popup], 0).unwrap().value;
    let _ = m.write_bytes(0x6000, &[0, 0, 0, 0, 0, 0, 0, 0, 10, 0, 0, 0, 10, 0, 0, 0]);
    dispatch(&ctx, &mut m, &ImportName::ByName("FillRect".into()), &[hdc, 0x6000, 9], 0);
    let shown = composed_over(&ctx, popup, 0x2060A0);
    assert_eq!((shown[0], shown[19], shown[20], shown[99]), (0x2060A0, 0x2060A0, 0, 0));
    end_process(&ctx);
}
