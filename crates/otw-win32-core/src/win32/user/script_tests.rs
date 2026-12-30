//! Tests of window regions, scripted input and idle waits.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::message_tests::Sparse;

// ── SetWindowRgn (#259) ──

#[test]
fn a_window_region_shapes_hit_testing_drawing_and_what_shows() {
    use crate::kernel::pe::ImportName;
    const TOP: u32 = 0x200;
    const CHILD: u32 = 0x300;
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(GuestWindow { hwnd: TOP, x: 100, y: 50, width: 40, height: 30, style: WS_POPUP, visible: true, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: CHILD, parent: TOP, width: 40, height: 30, style: WS_CHILD, visible: true, ..Default::default() });
    }
    let mut memory = Sparse(Default::default(), 1);
    let user = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).unwrap().value;
    let gdi = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value;
    let words = |memory: &mut Sparse, at: u32| -> Vec<i32> { memory.read_bytes(at, 16).unwrap().chunks_exact(4).map(|b| i32::from_le_bytes(b.try_into().unwrap())).collect() };

    // No region yet: ERROR.
    let none = gdi(&mut memory, "CreateRectRgn", &[0, 0, 0, 0]);
    assert_eq!(user(&mut memory, "GetWindowRgn", &[TOP, none]), 0);
    assert_eq!(user(&mut memory, "GetWindowRgnBox", &[TOP, 0x100]), 0);
    let ellipse = gdi(&mut memory, "CreateEllipticRgn", &[0, 0, 40, 30]);
    assert_eq!(user(&mut memory, "SetWindowRgn", &[TOP, ellipse, 1]), 1);
    // The system owns the region now: it is gone from the program's
    // handles. bRedraw: the window is painted again.
    assert_eq!(gdi(&mut memory, "DeleteObject", &[ellipse]), 0, "already the system's");
    assert!(ctx.shared.borrow().gui.window(TOP).is_some_and(|w| w.nc_dirty));
    // Window coordinates: its box is the ellipse's, not moved to (100, 50).
    assert_eq!(user(&mut memory, "GetWindowRgnBox", &[TOP, 0x100]), 3, "COMPLEXREGION");
    assert_eq!(words(&mut memory, 0x100), [0, 0, 39, 29]);
    // GetWindowRgn copies it into the program's region.
    let copy = gdi(&mut memory, "CreateRectRgn", &[0, 0, 0, 0]);
    assert_eq!(user(&mut memory, "GetWindowRgn", &[TOP, copy]), 3);
    assert_eq!(gdi(&mut memory, "PtInRegion", &[copy, 0, 0]), 0);
    assert_eq!(gdi(&mut memory, "PtInRegion", &[copy, 20, 15]), 1);
    gdi(&mut memory, "OffsetRgn", &[copy, 5, 5]);
    user(&mut memory, "GetWindowRgnBox", &[TOP, 0x100]);
    assert_eq!(words(&mut memory, 0x100), [0, 0, 39, 29], "a copy");

    // The mouse: a corner outside the ellipse is the desktop's.
    {
        let shared = ctx.shared.borrow();
        assert_eq!(top_level_at(&shared.gui, 100, 50), None);
        assert_eq!(top_level_at(&shared.gui, 120, 65), Some(TOP));
    }
    assert_eq!(user(&mut memory, "WindowFromPoint", &[100, 50]), DESKTOP_HWND);
    // Drawing: the window's DCs are clipped to it.
    {
        let shared = ctx.shared.borrow();
        let (_, _, _, clip) = dc_geometry(&shared.gui, TOP, false).unwrap();
        assert!(!clip.contains(0, 0) && clip.contains(20, 15) && !clip.contains(39, 15));
        // What shows on the screen: the ellipse, at the window's place.
        let rects = shown_rects(shared.gui.window(TOP).unwrap(), 40, 30);
        let shows = |x: i32, y: i32| rects.iter().any(|r| r.contains(x, y));
        assert!(!shows(100, 50) && shows(120, 65) && !shows(139, 65) && shows(100, 65));
    }

    // A child's region, in the child's coordinates: outside it the
    // mouse goes to the parent, and the child's drawing stops there.
    let square = gdi(&mut memory, "CreateRectRgn", &[0, 0, 12, 12]);
    assert_eq!(user(&mut memory, "SetWindowRgn", &[CHILD, square, 0]), 1);
    {
        let shared = ctx.shared.borrow();
        assert_eq!(child_at(&shared.gui, TOP, 110, 60), CHILD);
        assert_eq!(child_at(&shared.gui, TOP, 125, 65), TOP);
        let (_, _, _, clip) = dc_geometry(&shared.gui, CHILD, true).unwrap();
        assert!(clip.contains(10, 10) && !clip.contains(12, 10) && !clip.contains(1, 1), "the child's square within the parent's ellipse");
    }

    // A null region: the whole rectangle again.
    assert_eq!(user(&mut memory, "SetWindowRgn", &[TOP, 0, 1]), 1);
    assert_eq!(user(&mut memory, "GetWindowRgnBox", &[TOP, 0x100]), 0);
    assert_eq!(top_level_at(&ctx.shared.borrow().gui, 100, 50), Some(TOP));
    assert_eq!(shown_rects(ctx.shared.borrow().gui.window(TOP).unwrap(), 40, 30), [Rect::new(100, 50, 140, 80)]);
    // Not a window, or not a region: FALSE, and the region stays the
    // program's.
    let other = gdi(&mut memory, "CreateRectRgn", &[0, 0, 5, 5]);
    assert_eq!(user(&mut memory, "SetWindowRgn", &[0x999, other, 1]), 0);
    assert_eq!(user(&mut memory, "SetWindowRgn", &[TOP, copy + 0x1000, 1]), 0);
    assert_eq!(gdi(&mut memory, "DeleteObject", &[other]), 1);
}

/// #408: NotepadNext's Save As dialog came more than the script's
/// fixed 4 s after Ctrl+S on a busy host; the file name went into the
/// document, the script ran out with NotepadNext still open, and the
/// run never ended. The step `f` waits for the window itself: by
/// class, or by how its title starts.
#[test]
fn the_foreground_step_waits_for_the_window_it_names() {
    // Not there yet: it stays, with a tenth of a second less.
    assert_eq!(foreground_step("f #32770", Some(("Qt653QWindowIcon", "New 1 - Notepad Next"))), Look::Again("f #32770 29.9".into()));
    assert_eq!(foreground_step("f #32770 5", None), Look::Again("f #32770 4.9".into()));
    // There: the script goes on. Classes as Windows compares them,
    // titles by how they start: NotepadNext's title once saved, not
    // its title with changes ("*" first), nor its "Save File - Notepad
    // Next" box.
    assert_eq!(foreground_step("f #32770 4.9", Some(("#32770", "Save As"))), Look::Done);
    assert_eq!(foreground_step("f qt653qwindowicon", Some(("Qt653QWindowIcon", ""))), Look::Done);
    let saved = "C:\\Users\\admin\\Documents\\keys.txt - Notepad Next";
    assert_eq!(foreground_step("f C:\\Users", Some(("Qt653QWindowIcon", saved))), Look::Done);
    assert_eq!(foreground_step("f C:\\Users", Some(("Qt653QWindowIcon", &format!("*{saved}")))), Look::Again("f C:\\Users 29.9".into()));
    assert_eq!(foreground_step("f *C:\\Users", Some(("Qt653QWindowIcon", &format!("*{saved}")))), Look::Done);
    assert_eq!(foreground_step("f Save", Some(("Qt653QWindowIcon", "Save File - Notepad Next"))), Look::Done);
    assert_eq!(foreground_step("f Notepad", Some(("Qt653QWindowIcon", "Save File - Notepad Next"))), Look::Again("f Notepad 29.9".into()));
    assert_eq!(foreground_step("f save", Some(("#32770", "Save As"))), Look::Again("f save 29.9".into()), "titles match case and all");
    // Out of time: the script goes on as written (the run fails, it
    // does not hang on the step).
    assert_eq!(foreground_step("f #32770 0.0", Some(("Qt653QWindowIcon", ""))), Look::OutOfTime);
    assert_eq!(foreground_step("f #32770 0.05", None), Look::Again("f #32770 0.0".into()));
    // A step that names nothing matches nothing.
    assert_eq!(foreground_step("f", Some(("", ""))), Look::Again("f  29.9".into()));
}

/// The step, fed from a program's script: while the window is not in
/// the foreground nothing after it is fed, and it looks again in a
/// tenth of a second, as a timed wait (`t`) that every way of waiting
/// for messages already honours.
#[test]
fn a_foreground_step_holds_back_the_keys_after_it() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.script = Some(["f NoSuchWindowClass408 5", "k 13"].map(String::from).into());
    let before = std::time::Instant::now();
    assert!(feed_script(&ctx));
    let shared = ctx.shared.borrow();
    assert_eq!(shared.gui.script, Some(["f NoSuchWindowClass408 4.9", "k 13"].map(String::from).into()));
    assert!(shared.gui.input.is_empty(), "no key fed");
    let until = shared.gui.script_until.expect("a timed wait");
    assert!(until >= before + std::time::Duration::from_millis(FOREGROUND_POLL_MS) && until <= std::time::Instant::now() + std::time::Duration::from_millis(FOREGROUND_POLL_MS));
}

/// #644: a script clicks a dialog's controls by their id (`m #id x
/// y`), wherever the dialog's font put them: IrfanView's Print
/// Preview (style and frame as it makes it, at 0, 0, its client 3, 21
/// in) has its left margin's up-down (0x406) at 96, 330 in it, which
/// clicks tuned to another font's layout missed. A control of another
/// top-level window with the same id is not it; a hidden one comes
/// after a visible one; no such control, no point.
#[test]
fn a_scripted_move_finds_a_control_by_its_id() {
    let mut gui = GuiState::default();
    let dialog = GuestWindow { hwnd: 0x1012, class: "#32770".into(), style: 0x80c8_0ac0, ex_style: 1, width: 645, height: 567, visible: true, ..Default::default() };
    let child = |hwnd: u32, parent: u32, id: u32, x: i32, y: i32, visible: bool| GuestWindow {
        hwnd,
        parent,
        id,
        x,
        y,
        width: 16,
        height: 20,
        style: WS_CHILD,
        visible,
        class: "msctls_updown32".into(),
        ..Default::default()
    };
    let other = GuestWindow { hwnd: 0x2000, class: "Other".into(), x: 300, y: 200, width: 200, height: 100, visible: true, ..Default::default() };
    gui.windows.extend([dialog, other, child(0x2002, 0x2000, 0x406, 5, 5, true), child(0x103a, 0x1012, 0x406, 96, 330, true), child(0x103e, 0x1012, 0x407, 96, 354, true)]);
    assert_eq!(client_screen_origin(&gui, 0x1012), (8, 8 + CAPTION_HEIGHT));
    assert_eq!(control_point(&gui, 0x1012, 0x406, 8, 4), Some((112, 342 + CAPTION_HEIGHT)));
    assert_eq!(control_point(&gui, 0x1012, 0x407, 8, 4), Some((112, 366 + CAPTION_HEIGHT)));
    assert_eq!(control_point(&gui, 0x2000, 0x406, 0, 0), Some((305, 205)), "the other window's");
    assert_eq!(control_point(&gui, 0x1012, 0x405, 8, 4), None);
    assert_eq!(control_point(&gui, 0x1000, 0x406, 8, 4), None, "not a window there is");
    // Moved (a dialog laid out in a wider font): the point moves too.
    gui.window_mut(0x103a).unwrap().x = 112;
    assert_eq!(control_point(&gui, 0x1012, 0x406, 8, 4), Some((128, 342 + CAPTION_HEIGHT)));
    // A hidden control with the id comes after the visible one.
    gui.windows.insert(2, child(0x1050, 0x1012, 0x407, 400, 400, false));
    assert_eq!(control_point(&gui, 0x1012, 0x407, 8, 4), Some((112, 366 + CAPTION_HEIGHT)));
    gui.window_mut(0x103e).unwrap().visible = false;
    assert!(control_point(&gui, 0x1012, 0x407, 8, 4).is_some(), "a hidden one when only hidden ones are");
}

/// The step fed from a script: a control there is not moves nothing,
/// and the script goes on.
#[test]
fn a_scripted_move_to_no_control_moves_nothing() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.script = Some(["m #0x7fff 8 4", "k 13"].map(String::from).into());
    assert!(feed_script(&ctx));
    let shared = ctx.shared.borrow();
    assert!(shared.gui.input.is_empty(), "no move fed");
    assert_eq!(shared.gui.script, Some(["k 13"].map(String::from).into()));
}

/// #492: a button step is where the script's pointer is: the last
/// pointer event still queued, past keys, else the cursor.
#[test]
fn the_script_pointer_is_its_last_queued_pointer_event() {
    let mut gui = GuiState::default();
    gui.cursor = (5, 6);
    assert_eq!(script_pointer(&gui), (5, 6), "nothing queued: the cursor");
    gui.input.push_back(RawInput::Move { x: 630, y: 70 });
    gui.input.push_back(RawInput::Key { vk: 27, down: true, ch: None, origin: None, given: None });
    assert_eq!(script_pointer(&gui), (630, 70), "a key after the move does not move it");
    gui.input.push_back(RawInput::Button { x: 7, y: 8, button: 0, down: true });
    assert_eq!(script_pointer(&gui), (7, 8));
    gui.input.push_back(RawInput::Wheel { x: 9, y: 10, delta: 120, horizontal: false });
    assert_eq!(script_pointer(&gui), (9, 10));
}

/// #2955: GIMP's canvas is scrolled and zoomed by the wheel: `mw` turns
/// it where the script's pointer is.
#[test]
fn a_scripted_wheel_turns_where_the_pointer_is() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.script = Some(["m 30 41", "mw -240", "mw 120 h"].map(String::from).into());
    for _ in 0..3 {
        assert!(feed_script(&ctx));
    }
    let shared = ctx.shared.borrow();
    let queued: Vec<RawInput> = shared.gui.input.iter().copied().skip(1).collect();
    assert_eq!(
        queued,
        [
            RawInput::Wheel { x: 30, y: 41, delta: -240, horizontal: false },
            RawInput::Wheel { x: 30, y: 41, delta: 120, horizontal: true },
        ]
    );
}

/// #492: the script runs ahead of the program. ILSpy's File menu
/// opened on the click's down at 30, 41 while its up was still
/// queued; the script went on to the toolbar's magnifier (`m 630 70;
/// d; u`). The program took the old up meanwhile, which put the
/// cursor back at 30, 41, and the click read from the cursor went
/// there: the File menu again, never the search pane. The click goes
/// where the script moved.
#[test]
fn a_scripted_click_goes_where_the_script_moved_while_the_program_lags() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.script = Some(["m 30 41", "d", "u", "m 630 70", "d", "u"].map(String::from).into());
    for _ in 0..4 {
        assert!(feed_script(&ctx));
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        // The program takes the first move and the down, then, after
        // the script moved on, the up: the cursor where that up was.
        shared.gui.input.pop_front();
        shared.gui.input.pop_front();
        assert_eq!(shared.gui.input.pop_front(), Some(RawInput::Button { x: 30, y: 41, button: 0, down: false }));
        shared.gui.cursor = (30, 41);
    }
    assert!(feed_script(&ctx));
    assert!(feed_script(&ctx));
    let shared = ctx.shared.borrow();
    let queued: Vec<RawInput> = shared.gui.input.iter().copied().collect();
    assert_eq!(
        queued,
        [RawInput::Move { x: 630, y: 70 }, RawInput::Button { x: 630, y: 70, button: 0, down: true }, RawInput::Button { x: 630, y: 70, button: 0, down: false }]
    );
}

/// #476: the screen steps' syntax: a rectangle, what is counted in it
/// and how many, and the seconds (60 if not given).
#[test]
fn screen_steps_parse() {
    let rect = [60, 150, 210, 13];
    assert_eq!(parse_screen_wait("c 60 150 210 13 1500"), Some(ScreenWait { rect, test: ScreenTest::Changed, min: 1500, seconds: 60.0 }));
    assert_eq!(parse_screen_wait("c 60 150 210 13 1500 300"), Some(ScreenWait { rect, test: ScreenTest::Changed, min: 1500, seconds: 300.0 }));
    assert_eq!(parse_screen_wait("p 60 150 210 13 3399FF 1000 2.5"), Some(ScreenWait { rect, test: ScreenTest::Colour(0x3399FF), min: 1000, seconds: 2.5 }));
    assert_eq!(parse_screen_wait("p 60 150 210 13 #007acc 400"), Some(ScreenWait { rect, test: ScreenTest::Colour(0x007ACC), min: 400, seconds: 60.0 }));
    assert_eq!(parse_screen_wait("p 60 150 210 13 <300 800"), Some(ScreenWait { rect, test: ScreenTest::Darker(300), min: 800, seconds: 60.0 }));
    assert_eq!(parse_screen_wait("p -5 0 10 10 0 1").map(|w| w.rect), Some([-5, 0, 10, 10]));
    for bad in ["c", "c 1 2 3", "c 1 2 3 4", "c 1 2 3 x 5", "c 1 2 3 4 5 6 7", "p 1 2 3 4 3399FF", "p 1 2 3 4 blue 5", "p 1 2 3 4 <x 5", "t 5", "w 1 2 3 4 5"] {
        assert_eq!(parse_screen_wait(bad), None, "{bad}");
    }
}

/// A 4 by 3 screen of `colour` with pixels `(x, y, colour)` set.
fn screen_with(colour: u32, set: &[(i32, i32, u32)]) -> Surface {
    let mut screen = Surface::new(4, 3, 24);
    screen.pixels.fill(colour);
    for &(x, y, c) in set {
        screen.pixels[(y * 4 + x) as usize] = c;
    }
    screen
}

/// What the steps count: changed pixels against the mark, pixels of a
/// colour (the alpha byte ignored), darker ones; only inside both the
/// rectangle and the screen, and with no mark (or a smaller one)
/// everything counts as changed.
#[test]
fn screen_steps_count_the_pixels_of_their_rectangle() {
    let mark = screen_with(0xFFFFFF, &[]);
    let screen = screen_with(0xFFFFFF, &[(0, 0, 0x3399FF), (1, 1, 0xFF3399FF), (2, 1, 0x101010), (3, 2, 0x3399FF)]);
    let wait = |command: &str| parse_screen_wait(command).unwrap();
    assert_eq!(screen_count(&wait("c 0 0 4 3 1"), &screen, Some(&mark)), 4);
    assert_eq!(screen_count(&wait("c 0 0 2 2 1"), &screen, Some(&mark)), 2, "inside the rectangle only");
    assert_eq!(screen_count(&wait("c -10 -10 100 100 1"), &screen, Some(&mark)), 4, "inside the screen only");
    assert_eq!(screen_count(&wait("c 0 0 4 3 1"), &screen, None), 12, "no mark: all of it");
    let mut small = Surface::new(2, 2, 24);
    small.pixels.fill(0xFFFFFF);
    assert_eq!(screen_count(&wait("c 0 0 4 3 1"), &screen, Some(&small)), 2 + 8, "past the mark: changed");
    assert_eq!(screen_count(&wait("p 0 0 4 3 3399FF 1"), &screen, None), 3);
    assert_eq!(screen_count(&wait("p 0 0 4 3 <300 1"), &screen, None), 1, "the dark one");
    assert_eq!(screen_count(&wait("p 0 0 4 3 <600 1"), &screen, None), 4, "the blue ones too");
    assert_eq!(screen_count(&wait("p 4 3 10 10 3399FF 1"), &screen, None), 0, "off the screen");
}

/// One look: done when enough pixels pass; else the step again with
/// a look's time less; out of time, the script goes on.
#[test]
fn a_screen_step_waits_until_enough_pixels_pass() {
    let mark = screen_with(0xFFFFFF, &[]);
    let drawn = screen_with(0xFFFFFF, &[(0, 0, 0), (1, 0, 0)]);
    assert_eq!(screen_step("c 0 0 4 3 2 5", &drawn, Some(&mark)), Look::Done);
    assert_eq!(screen_step("c 0 0 4 3 3 5", &drawn, Some(&mark)), Look::Again("c 0 0 4 3 3 4.75".into()));
    assert_eq!(screen_step("c 0 0 4 3 3", &mark, Some(&mark)), Look::Again("c 0 0 4 3 3 59.75".into()));
    assert_eq!(screen_step("p 0 0 4 3 000000 3 0.1", &drawn, None), Look::Again("p 0 0 4 3 000000 3 0.00".into()));
    assert_eq!(screen_step("p 0 0 4 3 000000 3 0.00", &drawn, None), Look::OutOfTime, "out of time");
    assert_eq!(screen_step("p 0 0 4 3 <10 2 1", &drawn, None), Look::Done);
    assert_eq!(screen_step("c 0 0", &drawn, None), Look::Done, "not a step: skipped");
}

/// The steps fed from a program's script: while the screen does not
/// pass, nothing after them is fed and they look again as a timed wait
/// (`t`) that every way of waiting for messages honours; `s` marks the
/// screen a `c` step compares with. A program with no windows shows
/// the teal desktop.
#[test]
fn screen_steps_hold_back_the_input_after_them() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.screen = (4, 3);
    ctx.shared.borrow_mut().gui.script = Some(["p 0 0 4 3 FF0000 1 5", "k 13"].map(String::from).into());
    let before = std::time::Instant::now();
    assert!(feed_script(&ctx));
    {
        let shared = ctx.shared.borrow();
        assert_eq!(shared.gui.script, Some(["p 0 0 4 3 FF0000 1 4.75", "k 13"].map(String::from).into()));
        assert!(shared.gui.input.is_empty(), "no key fed");
        let until = shared.gui.script_until.expect("a timed wait");
        assert!(until >= before + std::time::Duration::from_millis(SCREEN_POLL_MS));
    }
    // The desktop's colour passes at once; the key comes next.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.screen = (4, 3);
    ctx.shared.borrow_mut().gui.script = Some(["s", "c 0 0 4 3 1 5", "p 0 0 4 3 008080 12 5", "k 13"].map(String::from).into());
    assert!(feed_script(&ctx));
    assert_eq!(ctx.shared.borrow().gui.script_mark.as_ref().map(|m| (m.width, m.height)), Some((4, 3)), "s without a path: the mark");
    assert!(feed_script(&ctx));
    assert_eq!(ctx.shared.borrow().gui.script.as_ref().and_then(|s| s.front().cloned()).as_deref(), Some("c 0 0 4 3 1 4.75"), "nothing changed since the mark");
    // The screen changes (a mark of another colour stands for it).
    ctx.shared.borrow_mut().gui.script_mark = Some(screen_with(0xFFFFFF, &[]));
    ctx.shared.borrow_mut().gui.script_until = None;
    assert!(feed_script(&ctx));
    assert!(feed_script(&ctx));
    assert!(feed_script(&ctx));
    let shared = ctx.shared.borrow();
    assert!(shared.gui.script.as_ref().is_some_and(|s| s.is_empty()), "{:?}", shared.gui.script);
    assert_eq!(shared.gui.input.len(), 2, "the key, down and up");
}

/// #745: a step out of time lets the script go on as written, each
/// later step waiting out its own deadline (ILSpy's test held a job
/// slot for its whole hour); with `OTW_INPUT_FAIL_FAST` the script
/// ends there: only its screenshots (taken at once, for the test's
/// checks to fail on, in order) and its `q` are left.
#[test]
fn a_step_out_of_time_ends_the_script_when_asked() {
    let written = || -> std::collections::VecDeque<String> {
        ["m 100 207", "d", "u", "p 25 95 55 15 007ACC 400 300", "s /tmp/active.ppm", "k 40", "f Save 30", "c 0 0 4 3 10 300", "s", "s /tmp/last.ppm", "q", "t 5"].map(String::from).into()
    };
    let mut script = written();
    assert_eq!(drop_after_out_of_time(&mut script), 8);
    assert_eq!(script, std::collections::VecDeque::from(["s /tmp/active.ppm", "s", "s /tmp/last.ppm", "q"].map(String::from)));
    // Through the step's own handling: off, nothing changes.
    let mut gui = GuiState::default();
    gui.script = Some(written());
    out_of_time(&mut gui, "p 0 0 4 3 FF0000 1 0.00", false, None);
    assert_eq!(gui.script, Some(written()), "the script goes on as written");
    out_of_time(&mut gui, "p 0 0 4 3 FF0000 1 0.00", true, None);
    assert_eq!(gui.script, Some(["s /tmp/active.ppm", "s", "s /tmp/last.ppm", "q"].map(String::from).into()));
    // A script with nothing to keep ends.
    let mut gui = GuiState::default();
    gui.script = Some(["k 13", "t 600"].map(String::from).into());
    out_of_time(&mut gui, "f Save 0.0", true, None);
    assert_eq!(gui.script, Some(std::collections::VecDeque::new()));
}

/// #758: a test whose program ends only through the script's last keys
/// (WPF's window closed with Escape) names a file
/// (`OTW_INPUT_FAIL_FILE`): the step that ended the script is written
/// there, so the test fails at once with it rather than waiting out
/// its own deadline for the program's end. A step out of time without
/// fail-fast, or a script that went well, writes nothing.
#[test]
fn the_step_that_ended_a_script_is_written_to_the_fail_file() {
    let folder = std::env::temp_dir().join(format!("otw-failfile-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("failed.txt");
    let path = file.to_str().unwrap();
    let mut gui = GuiState::default();
    gui.script = Some(["k 32", "c 220 214 16 16 30 300", "s /tmp/x.ppm", "k 27", "t 30"].map(String::from).into());
    out_of_time(&mut gui, "p 40 40 400 260 FF0000 4800 0.00", false, Some(path));
    assert!(!file.exists(), "the script goes on: nothing to tell");
    out_of_time(&mut gui, "p 40 40 400 260 FF0000 4800 0.00", true, Some(path));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "p 40 40 400 260 FF0000 4800 0.00\n");
    assert_eq!(gui.script, Some(["s /tmp/x.ppm"].map(String::from).into()), "Escape and the wait dropped");
    let _ = std::fs::remove_dir_all(&folder);
}

/// Fed from a program's script without the option (the default), a
/// screen step out of time goes on with the next step.
#[test]
fn a_screen_step_out_of_time_goes_on_by_default() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.screen = (4, 3);
    ctx.shared.borrow_mut().gui.script = Some(["p 0 0 4 3 FF0000 1 0", "k 13", "s"].map(String::from).into());
    assert!(feed_script(&ctx));
    assert_eq!(ctx.shared.borrow().gui.script, Some(["k 13", "s"].map(String::from).into()));
}

/// #415: the thread feeding the script loops in `feed_script` for the
/// whole of a timed step (`t n`), and it did so holding the process's
/// lock. A thread on a CPU of its own (OTW_PARALLEL_THREADS=1) could
/// make no call meanwhile: Notepad++'s NSIS installing thread made one
/// call per step of the script, five seconds each, and setup ran out
/// of script before it had installed. Now another thread takes the
/// lock while the step lasts.
#[test]
fn a_timed_script_step_waits_without_the_process_lock() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.script = Some(["k 13"].map(String::from).into());
    ctx.shared.borrow_mut().gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(30));
    let (lock, hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "GetMessageW");
    let took = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let other = {
        let took = took.clone();
        std::thread::spawn(move || {
            // The installing thread's next call.
            lock.acquire();
            took.store(true, std::sync::atomic::Ordering::SeqCst);
            lock.release();
        })
    };
    let started = std::time::Instant::now();
    while !took.load(std::sync::atomic::Ordering::SeqCst) && started.elapsed() < std::time::Duration::from_secs(10) {
        assert!(feed_script(&ctx), "the step is still under way");
    }
    assert!(took.load(std::sync::atomic::Ordering::SeqCst), "the other thread never got the lock during the timed step");
    assert!(crate::kernel::lock::holding(), "the feeding thread has the lock back");
    assert!(ctx.shared.borrow().gui.input.is_empty(), "the key after the step is not fed yet");
    drop(hold);
    other.join().unwrap();
}

#[test]
fn the_foreground_window_is_looked_up_among_the_top_level_windows() {
    use crate::win32::kobj::{Kernel, TopLevel};
    let mut k = Kernel::default();
    assert_eq!(k.foreground_top_level(), None);
    k.add_top_level(TopLevel { hwnd: 0x1010, pid: 1, class: "#32770".into(), title: "Save As".into(), message_only: false, owned: false });
    k.set_foreground(1, 0x1010);
    assert_eq!(k.foreground_top_level(), Some(("#32770".into(), "Save As".into())));
    k.set_top_level_title(0x1010, "Open");
    assert_eq!(k.foreground_top_level(), Some(("#32770".into(), "Open".into())));
    k.set_foreground(1, 0x2020);
    assert_eq!(k.foreground_top_level(), None);
}

#[test]
fn idle_rounds_add_up_across_waits_until_the_limit() {
    // #412: NotepadNext's caret timer ends its wait every 500 ms; the
    // rounds of the waits add up all the same.
    let mut gui = GuiState::default();
    assert_eq!(idle_round(&mut gui, 1, None), IdleRound::Wait, "no OTW_IDLE_EXIT: never");
    assert_eq!(gui.wait_idle_rounds, 0);
    for _ in 0..59 {
        assert_eq!(idle_round(&mut gui, 1, Some(60)), IdleRound::Wait);
    }
    assert!(!gui.quit);
    // The 60th: WM_QUIT for the waiting thread, counted as an idle exit.
    assert_eq!(idle_round(&mut gui, 7, Some(60)), IdleRound::Quit);
    assert!(gui.quit && gui.quit_thread == 7 && gui.quit_code == 0);
    assert_eq!((gui.idle_exits, gui.wait_idle_rounds), (1, 0));
    assert_eq!(idle_round(&mut gui, 7, Some(1)), IdleRound::Quit);
    // The third time, after two WM_QUITs it did not end on (a window
    // with unsaved changes asks first), the process ends.
    gui.quit = false;
    assert_eq!(idle_round(&mut gui, 7, Some(1)), IdleRound::End);
    assert!(!gui.quit);
    assert_eq!(gui.idle_exits, 3);
}

#[test]
fn input_makes_the_program_not_idle() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.wait_idle_rounds = 59;
    ctx.shared.borrow_mut().gui.input.push_back(RawInput::Move { x: 1, y: 2 });
    assert!(take_input(&ctx).is_some());
    assert_eq!(ctx.shared.borrow().gui.wait_idle_rounds, 0);
}

/// A process of its own (the script goes through the kernel objects
/// every test shares), 64-bit, its thread 1 with a window shown and
/// its script played to the end.
fn shown_x64_program() -> ApiContext {
    let ctx = ApiContext::default();
    let mut shared = ctx.shared.borrow_mut();
    shared.pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    shared.x64 = true;
    shared.gui.script = Some(Default::default());
    shared.gui.windows.push(GuestWindow { hwnd: 0x100c, thread: 1, visible: true, ..Default::default() });
    drop(shared);
    ctx
}

/// qBittorrent closes to the tray: told WM_QUIT, Qt asks its window to
/// close and it hides instead (#1906). Its thread waiting for messages
/// still counts, so the next Quit (which it takes, its window hidden) and
/// the end after it come; another thread's wait does not.
#[test]
fn a_thread_told_to_quit_that_hid_its_window_still_counts() {
    let memory = Sparse(Default::default(), 1);
    let ctx = shown_x64_program();
    ctx.shared.borrow_mut().gui.windows[0].visible = false;
    assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0), "hidden before any Quit: a background program");
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows[0].visible = true;
        assert_eq!(idle_round(&mut shared.gui, 1, Some(1)), IdleRound::Quit);
        shared.gui.windows[0].visible = false;
    }
    assert!(idle_wait_counts(&ctx, &memory, 1, true, 0));
    assert!(!idle_wait_counts(&ctx, &memory, 2, true, 0));
    assert!(!idle_wait_counts(&ctx, &memory, 1, true, 1), "a wait for handles waits for them");
    let mut shared = ctx.shared.borrow_mut();
    assert_eq!(idle_round(&mut shared.gui, 1, Some(1)), IdleRound::Quit);
    assert_eq!(idle_round(&mut shared.gui, 1, Some(1)), IdleRound::End);
}

#[test]
fn which_waits_for_messages_count_as_idle() {
    let memory = Sparse(Default::default(), 1);
    let ctx = shown_x64_program();
    // Qt's: endless, no handles, a window shown, the script done.
    assert!(idle_wait_counts(&ctx, &memory, 1, true, 0));
    // A wait with a timeout expects something then; one for handles
    // waits for them (a process, an event another thread sets).
    assert!(!idle_wait_counts(&ctx, &memory, 1, false, 0));
    assert!(!idle_wait_counts(&ctx, &memory, 1, true, 1));
    // A thread without a window shown (another thread's window; a
    // hidden one; a child window only): a background program.
    assert!(!idle_wait_counts(&ctx, &memory, 2, true, 0));
    ctx.shared.borrow_mut().gui.windows[0].visible = false;
    assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0));
    ctx.shared.borrow_mut().gui.windows[0].visible = true;
    ctx.shared.borrow_mut().gui.windows[0].parent = 0x1000;
    assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0));
    ctx.shared.borrow_mut().gui.windows[0].parent = 0;
    // A 32-bit program (its script is not fed in this wait), a helper.
    ctx.shared.borrow_mut().x64 = false;
    assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0));
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().helper = true;
    assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0));
    ctx.shared.borrow_mut().helper = false;
    // Script still to play (a timed step under way, a step, input not
    // yet taken): not idle, and what was counted is forgotten.
    ctx.shared.borrow_mut().gui.wait_idle_rounds = 5;
    ctx.shared.borrow_mut().gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(30));
    assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0));
    assert_eq!(ctx.shared.borrow().gui.wait_idle_rounds, 0);
    ctx.shared.borrow_mut().gui.script_until = None;
    ctx.shared.borrow_mut().gui.script = Some(["k 13".to_string()].into());
    assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0));
    ctx.shared.borrow_mut().gui.script = Some(Default::default());
    ctx.shared.borrow_mut().gui.input.push_back(RawInput::Move { x: 1, y: 2 });
    assert!(!idle_wait_counts(&ctx, &memory, 1, true, 0));
    ctx.shared.borrow_mut().gui.input.clear();
    assert!(idle_wait_counts(&ctx, &memory, 1, true, 0));
}

/// #2004: a script that starts with a timed wait starts at the program's
/// first look for a message, busy or not (7-Zip's benchmark never goes
/// idle); one that starts otherwise waits for the program to be idle.
#[test]
fn a_script_starting_with_a_timed_wait_is_told_apart() {
    for (script, timed) in [("t 10; s /tmp/a.ppm", true), (" ; t 1.5;q", true), ("t", false), ("tx 1", false), ("m 1 2; t 3", false), ("f Add 30; t 1", false), ("", false)] {
        assert_eq!(starts_with_timed_wait(script), timed, "{script:?}");
    }
}
