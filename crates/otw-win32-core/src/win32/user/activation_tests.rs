//! Tests of activation by clicks and calls, and the order of showing and destroying.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::windowpos_tests::{OrderProgram, PROGRAM_PROC, Program};
use super::minimize_tests::FRAME_WINDOW;
use super::keyboard_tests::take_all;

/// A program of an owner "A" (0x10), a popup "P" (0x20) and P's
/// child (0x30), their procedure DefWindowProc: what #895's
/// measurement printed of each message, in its words. P answers
/// WM_MOUSEACTIVATE with `answer` when it has one.
struct ClickProgram<'a> {
    ctx: &'a ApiContext,
    memory: crate::win32::nt6::testing::Sparse,
    said: Vec<String>,
    answer: Option<u32>,
}

fn click_name(hwnd: u32) -> &'static str {
    match hwnd {
        0x10 => "A",
        0x20 => "P",
        0x30 => "P's child",
        _ => "another",
    }
}

impl GuestMemory for ClickProgram<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROGRAM_PROC);
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        let (ctx, name) = (self.ctx, click_name(hwnd));
        match msg {
            WM_MOUSEACTIVATE => {
                let (result, how) = match self.answer.filter(|_| hwnd == 0x20) {
                    Some(answer) => (answer, "answered"),
                    None => (def_window_proc(ctx, self, hwnd, msg, wparam, lparam), "DefWindowProc answers"),
                };
                self.said.push(format!("{name}: WM_MOUSEACTIVATE hit {} message {:04x}, {how} {result}", lo(lparam), hi(lparam)));
                return Some(result);
            }
            WM_NCACTIVATE => self.said.push(format!("{name}: WM_NCACTIVATE {wparam}")),
            WM_ACTIVATE => self.said.push(format!("{name}: WM_ACTIVATE {} (minimized {}) other \"{}\"", wparam & 0xFFFF, wparam >> 16, click_name(lparam))),
            WM_KILLFOCUS => self.said.push(format!("{name}: WM_KILLFOCUS")),
            WM_SETFOCUS => self.said.push(format!("{name}: WM_SETFOCUS")),
            WM_PARENTNOTIFY => self.said.push(format!("{name}: WM_PARENTNOTIFY {:04x}", wparam & 0xFFFF)),
            _ => {}
        }
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

impl ClickProgram<'_> {
    /// The messages waiting, from `min` to `max`, taken.
    pub(super) fn take(&mut self, min: u32, max: u32) {
        let ctx = self.ctx;
        for _ in 0..8 {
            let Some(m) = fetch_message(ctx, self, 0, min, max, true, false) else { break };
            let name = click_name(m.hwnd);
            match m.message {
                WM_LBUTTONDOWN => self.said.push(format!("{name}: WM_LBUTTONDOWN")),
                WM_LBUTTONUP => self.said.push(format!("{name}: WM_LBUTTONUP")),
                WM_RBUTTONDOWN => self.said.push(format!("{name}: WM_RBUTTONDOWN")),
                WM_RBUTTONUP => self.said.push(format!("{name}: WM_RBUTTONUP")),
                WM_KEYDOWN => self.said.push(format!("{name}: WM_KEYDOWN {:02X}", m.wparam)),
                WM_KEYUP => self.said.push(format!("{name}: WM_KEYUP {:02X}", m.wparam)),
                _ => {}
            }
        }
    }

    /// A click of `button` at (x, y) on the screen.
    pub(super) fn click(&mut self, x: i32, y: i32, button: u8) {
        let ctx = self.ctx;
        for down in [true, false] {
            route_input(ctx, self, RawInput::Button { x, y, button, down });
            self.take(WM_LBUTTONDOWN, WM_RBUTTONUP);
        }
    }

    /// The key X, pressed and let go.
    pub(super) fn key(&mut self) {
        let ctx = self.ctx;
        for down in [true, false] {
            route_input(ctx, self, RawInput::Key { vk: 0x58, down, ch: down.then_some(0x78), origin: None, given: None });
            self.take(WM_KEYDOWN, WM_KEYUP);
        }
    }

    /// The active window, the one with the focus and the foreground
    /// one (the active one: there is one desktop).
    pub(super) fn active(&mut self) {
        let (active, focus) = {
            let shared = self.ctx.shared.borrow();
            (shared.gui.active_hwnd, shared.gui.focus_hwnd)
        };
        self.said.push(format!("(active \"{0}\", focus \"{1}\", foreground \"{0}\")", click_name(active), click_name(focus)));
    }
}

/// The owner A (WS_OVERLAPPEDWINDOW, 250 x 150 at 100,100, active,
/// with the focus) and a hidden P of `style` and `ex_style`, 120 x 80
/// at 400,120, `owned` by A or by nobody, with a child with `child`.
fn click_program(ctx: &ApiContext, style: u32, ex_style: u32, owned: bool, child: bool) -> ClickProgram<'_> {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.screen = (1024, 768);
    let window = |hwnd: u32, style: u32, x: i32, y: i32, width: i32, height: i32| GuestWindow { hwnd, class: "Wrap897".into(), style, wndproc: PROGRAM_PROC, x, y, width, height, ..Default::default() };
    shared.gui.windows.push(GuestWindow { visible: true, ..window(0x10, FRAME_WINDOW | WS_VISIBLE, 100, 100, 250, 150) });
    shared.gui.windows.push(GuestWindow { ex_style, owner: if owned { 0x10 } else { 0 }, ..window(0x20, style, 400, 120, 120, 80) });
    if child {
        shared.gui.windows.push(GuestWindow { parent: 0x20, visible: true, ..window(0x30, WS_CHILD | WS_VISIBLE, 10, 10, 50, 30) });
    }
    shared.gui.active_hwnd = 0x10;
    shared.gui.focus_hwnd = 0x10;
    ClickProgram { ctx, memory: crate::win32::nt6::testing::Sparse::new(4), said: Vec::new(), answer: None }
}

/// The lines of #895's measurement under `title`, without the
/// window positions (the owner's follow its popup's here as they
/// do not on Windows) and WM_CHAR (TranslateMessage's).
fn oracle_895(title: &str) -> Vec<&'static str> {
    const ORACLE: &str = include_str!("../testdata/wrap897-windows.txt");
    let mut lines = ORACLE.lines().skip_while(|l| !l.starts_with(title));
    assert!(lines.next().is_some(), "no section {title:?}");
    lines.take_while(|l| l.starts_with("  ")).map(|l| l.trim()).filter(|l| !l.contains("WM_WINDOWPOS") && !l.contains("WM_CHAR")).collect()
}

/// #895 (Windows Server 2022 and 2025, windows-oracle run
/// 50468784227 of scripts/windows-oracle/wrap897.c): a click into a
/// window with WS_EX_NOACTIVATE whose procedure is DefWindowProc
/// activates it, as it does one without the style. DefWindowProc
/// answers WM_MOUSEACTIVATE with MA_ACTIVATE; the active window gets
/// WM_NCACTIVATE 0 and WM_ACTIVATE 0, the popup WM_NCACTIVATE 1 and
/// WM_ACTIVATE 2, the focus goes over, the popup gets the button,
/// and the keys after that. So for a popup owned or not, a tool
/// window or not, topmost, one with a caption, and for a click on
/// its child (the child is asked, its parent told first and asked
/// by DefWindowProc). A press on the active window itself asks
/// nothing (the right click that follows); the next click into the
/// owner activates that. Shown with SW_SHOWNA the popup is not
/// active; SW_SHOW activates it, WS_EX_NOACTIVATE or not.
#[test]
fn a_click_into_a_window_that_does_not_activate_activates_it() {
    const NOACTIVATE: u32 = 0x0800_0000;
    const TOOL: u32 = 0x80;
    const BORDER: u32 = 0x0080_0000;
    for (title, style, ex_style, owned, child, show) in [
        (" WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, owned by A (style", WS_POPUP | BORDER, NOACTIVATE | TOOL, true, false, 8),
        (" WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE, owned by A (style", WS_POPUP | BORDER, NOACTIVATE, true, false, 8),
        (" WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, not owned (style", WS_POPUP | BORDER, NOACTIVATE | TOOL, false, false, 8),
        (" WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST, not owned (style", WS_POPUP | BORDER, NOACTIVATE | TOOL | WS_EX_TOPMOST, false, false, 8),
        (" WS_POPUP | WS_BORDER, WS_EX_TOOLWINDOW (no WS_EX_NOACTIVATE), owned by A (style", WS_POPUP | BORDER, TOOL, true, false, 8),
        (" WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, owned by A, the click on a child of it (style", WS_POPUP | BORDER, NOACTIVATE | TOOL, true, true, 8),
        (" WS_OVERLAPPEDWINDOW, WS_EX_NOACTIVATE, not owned (style", FRAME_WINDOW, NOACTIVATE, false, false, 8),
        (" WS_POPUP | WS_BORDER, WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, owned by A, shown with SW_SHOW (style", WS_POPUP | BORDER, NOACTIVATE | TOOL, true, false, 5),
    ] {
        let windows = oracle_895(title);
        let end = windows.iter().position(|l| *l == "(a left click in A's client area)").unwrap();
        let end = end + windows[end..].iter().position(|l| l.starts_with("(active")).unwrap();
        let ctx = ApiContext::default();
        let mut program = click_program(&ctx, style, ex_style, owned, child);
        program.said.push("(it is shown)".into());
        show_window(&ctx, &mut program, 0x20, show);
        program.active();
        // (In the popup's client area, on its child when it has one.)
        let at = if child { (425, 140) } else { (450, 160) };
        program.said.push("(a left click in it)".into());
        program.click(at.0, at.1, 0);
        program.active();
        program.said.push("(the key X)".into());
        program.key();
        program.said.push("(a right click in it)".into());
        program.click(at.0, at.1, 1);
        program.active();
        program.said.push("(a left click in A's client area)".into());
        program.click(150, 200, 0);
        program.active();
        assert_eq!(program.said, windows[..=end], "{title}");
    }
}

/// #895 (the same run): what the window's own answer to
/// WM_MOUSEACTIVATE does, with WS_EX_NOACTIVATE and without alike.
/// MA_ACTIVATE (1): activated, and it gets the button.
/// MA_ACTIVATEANDEAT (2): activated, the press is not given to it
/// (the release is). MA_NOACTIVATE (3): not activated, it gets the
/// button, and the keys stay with the active window.
/// MA_NOACTIVATEANDEAT (4): neither.
#[test]
fn a_windows_answer_to_wm_mouseactivate_decides_the_activation_and_the_press() {
    for answer in 1..=4 {
        for (title, ex_style) in [("WS_EX_NOACTIVATE", 0x0800_0080), ("without WS_EX_NOACTIVATE", 0x80)] {
            let windows = oracle_895(&format!(" answer {answer}, {title}:"));
            let ctx = ApiContext::default();
            let mut program = click_program(&ctx, WS_POPUP | 0x0080_0000, ex_style, true, false);
            program.answer = Some(answer);
            show_window(&ctx, &mut program, 0x20, 8);
            program.click(450, 160, 0);
            program.active();
            program.key();
            assert_eq!(program.said, windows, "answer {answer}, {title}");
            let activated = answer < 3;
            assert_eq!(ctx.shared.borrow().gui.active_hwnd, if activated { 0x20 } else { 0x10 });
            assert_eq!(program.said.contains(&"P: WM_LBUTTONDOWN".to_string()), answer % 2 == 1, "eaten by 2 and 4");
        }
    }
}

/// "the window" 0x10 (a WS_POPUP, on show, active, with the focus)
/// and a hidden window 0x20 of `style` (a child of 0x10 with
/// WS_CHILD), and the program.
pub(super) fn order_program(ctx: &ApiContext, style: u32) -> OrderProgram<'_> {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.screen = (1024, 768);
    // (Active: so it was activated, and is given the activation back.)
    shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "MirrorProbe".into(), style: WS_POPUP, wndproc: PROGRAM_PROC, visible: true, x: 100, y: 100, width: 400, height: 300, props: vec![(ACTIVATED_PROP.into(), 1)], ..Default::default() });
    let parent = if style & WS_CHILD != 0 { 0x10 } else { 0 };
    shared.gui.windows.push(GuestWindow { hwnd: 0x20, class: "MirrorProbe".into(), style, parent, wndproc: PROGRAM_PROC, x: 520, y: 100, width: 200, height: 100, ..Default::default() });
    shared.gui.active_hwnd = 0x10;
    shared.gui.focus_hwnd = 0x10;
    OrderProgram { ctx, memory: crate::win32::nt6::testing::Sparse::new(4), seen: Vec::new() }
}

/// theme1080b (#1080, Windows Server 2022 and 2025): SetWindowTheme
/// on a shown top-level window, maximized as LibreOffice's, changes
/// its frame (WM_THEMECHANGED, WM_WINDOWPOSCHANGING,
/// WM_WINDOWPOSCHANGED) and nothing else: no WM_SIZE (the client area
/// is as large as it was: SWP_NOCLIENTSIZE) and no WM_PAINT after it.
/// LibreOffice calls it while it paints; a WM_SIZE or a repaint there
/// made it paint again for ever. A SWP_FRAMECHANGED that does move
/// the client area still says so and repaints it.
#[test]
fn a_frame_change_that_leaves_the_client_area_sends_no_size_and_no_paint() {
    const FRAME_WINDOW: u32 = 0x00CF_0000;
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, FRAME_WINDOW);
    {
        let mut shared = ctx.shared.borrow_mut();
        let w = shared.gui.window_mut(0x20).unwrap();
        w.visible = true;
        w.maximized = true;
    }
    // (Maximized: told its size once.)
    set_window_pos(&ctx, &mut program, 0x20, 0, -8, -8, 1040, 744, 0x14);
    assert_eq!(program.seen.last(), Some(&(0x20, WM_SIZE, 2)));
    program.seen.clear();
    ctx.shared.borrow_mut().gui.window_mut(0x20).unwrap().update = Default::default();
    assert_eq!(crate::win32::uxtheme::set_window_theme(&ctx, &mut program, 0x20, Some("Explorer".into()), None), 0);
    assert_eq!(program.seen, [(0x20, WM_WINDOWPOSCHANGING, 0x37), (0x20, WM_WINDOWPOSCHANGED, 0x1837)]);
    assert!(ctx.shared.borrow().gui.window(0x20).unwrap().update.is_empty(), "no WM_PAINT to come");
    program.seen.clear();
    assert_eq!(crate::win32::uxtheme::set_window_theme(&ctx, &mut program, 0x20, None, None), 0);
    assert_eq!(program.seen, [(0x20, WM_WINDOWPOSCHANGING, 0x37), (0x20, WM_WINDOWPOSCHANGED, 0x1837)], "again");
    // Its caption taken away, then SWP_FRAMECHANGED: the client area
    // grew; WM_SIZE (SIZE_MAXIMIZED) and a repaint.
    program.seen.clear();
    ctx.shared.borrow_mut().gui.window_mut(0x20).unwrap().style &= !0x00C0_0000;
    set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 0, 0, 0x37);
    assert_eq!(program.seen.last(), Some(&(0x20, WM_SIZE, 2)));
    assert!(!ctx.shared.borrow().gui.window(0x20).unwrap().update.is_empty(), "repainted");
}

/// #860 (Windows Server 2022 and 2025, the MIRROR guest's probes,
/// run 50366315121): ShowWindow(SW_SHOW) of a hidden top-level
/// window sends WM_SHOWWINDOW, WM_WINDOWPOSCHANGING 0x0043, the
/// active window its WM_NCACTIVATE and WM_ACTIVATE 0, then the window
/// a second WM_WINDOWPOSCHANGING 0x0003, WM_NCACTIVATE and
/// WM_ACTIVATE 1, the focus, and WM_WINDOWPOSCHANGED 0x1847; an
/// overlapped one then its first WM_SIZE and WM_MOVE, a WS_POPUP one
/// none (it got them as it was made). (The probes of #860 printed the
/// flags' low word; the bits above it are #2330's, `vis2303_tests`.)
#[test]
fn a_shown_top_level_window_is_activated_before_its_window_pos_changed() {
    for (style, sized) in [(0, true), (FRAME_WINDOW, true), (WS_POPUP, false), (WS_POPUP | WS_CAPTION, false)] {
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, style);
        show_window(&ctx, &mut program, 0x20, 5);
        let mut expected = vec![
            (0x20, WM_SHOWWINDOW, 1),
            (0x20, WM_WINDOWPOSCHANGING, 0x43),
            (0x10, WM_NCACTIVATE, 0),
            (0x10, WM_ACTIVATE, 0),
            (0x20, WM_WINDOWPOSCHANGING, 0x3),
            (0x20, WM_NCACTIVATE, 1),
            (0x20, WM_ACTIVATE, 1),
            (0x10, WM_KILLFOCUS, 0x20),
            (0x20, WM_SETFOCUS, 0x10),
            (0x20, WM_WINDOWPOSCHANGED, 0x1000_1847),
        ];
        if sized {
            expected.extend([(0x20, WM_SIZE, 0), (0x20, WM_MOVE, 0)]);
        }
        assert_eq!(program.seen, expected, "style {style:#x}");
        // Hidden while active: 0x0083 and 0x1887, its WM_NCACTIVATE
        // and WM_ACTIVATE 0, and the window activated in its place
        // gets WM_WINDOWPOSCHANGING 0x0003 and WM_WINDOWPOSCHANGED
        // 0x1803 before its own.
        program.seen.clear();
        show_window(&ctx, &mut program, 0x20, 0);
        assert_eq!(
            program.seen,
            [
                (0x20, WM_SHOWWINDOW, 0),
                (0x20, WM_WINDOWPOSCHANGING, 0x83),
                (0x20, WM_WINDOWPOSCHANGED, 0x2000_1887),
                (0x20, WM_NCACTIVATE, 0),
                (0x20, WM_ACTIVATE, 0),
                (0x10, WM_WINDOWPOSCHANGING, 0x3),
                (0x10, WM_WINDOWPOSCHANGED, 0x1803),
                (0x10, WM_NCACTIVATE, 1),
                (0x10, WM_ACTIVATE, 1),
                (0x20, WM_KILLFOCUS, 0x10),
                (0x10, WM_SETFOCUS, 0x20),
            ],
            "style {style:#x}"
        );
        // Shown again: above the window activated in its place, so
        // WM_WINDOWPOSCHANGED says 0x1843; no WM_SIZE or WM_MOVE.
        program.seen.clear();
        show_window(&ctx, &mut program, 0x20, 5);
        assert_eq!(program.seen.last(), Some(&(0x20, WM_WINDOWPOSCHANGED, 0x1000_1843)), "style {style:#x}");
        assert!(!program.seen.iter().any(|m| matches!(m.1, WM_SIZE | WM_MOVE)), "style {style:#x}");
    }
}

/// #860 (run 50366315121): SW_SHOWNA shows without activating:
/// 0x0053 and 0x1857, then an overlapped window's first WM_SIZE and
/// WM_MOVE; hidden (it is not the active window) 0x0097 and 0x1897;
/// ShowWindow(SW_SHOW) then activates it and sends no size or move.
#[test]
fn show_na_shows_without_activating() {
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, FRAME_WINDOW);
    show_window(&ctx, &mut program, 0x20, 8);
    assert_eq!(program.seen, [(0x20, WM_SHOWWINDOW, 1), (0x20, WM_WINDOWPOSCHANGING, 0x53), (0x20, WM_WINDOWPOSCHANGED, 0x1000_1857), (0x20, WM_SIZE, 0), (0x20, WM_MOVE, 0)]);
    program.seen.clear();
    show_window(&ctx, &mut program, 0x20, 0);
    assert_eq!(program.seen, [(0x20, WM_SHOWWINDOW, 0), (0x20, WM_WINDOWPOSCHANGING, 0x97), (0x20, WM_WINDOWPOSCHANGED, 0x2000_1897)]);
    program.seen.clear();
    show_window(&ctx, &mut program, 0x20, 5);
    assert_eq!(program.seen.last(), Some(&(0x20, WM_WINDOWPOSCHANGED, 0x1000_1847)), "it was above the active window already");
    assert!(!program.seen.iter().any(|m| matches!(m.1, WM_SIZE | WM_MOVE)));
}

/// #2330 (vis2303.c, run 51860926788): SW_SHOWNA puts a window under the
/// active one above it (0x1853) and leaves it unactivated;
/// SW_SHOWNOACTIVATE leaves it where it is (0x0057, 0x1857). A topmost
/// window stays above both.
#[test]
fn show_na_raises_a_window_and_show_no_activate_does_not() {
    for (cmd, changing, changed, order) in [(8, 0x53, 0x1000_1853, [0x10, 0x20, 0x30]), (4, 0x57, 0x1000_1857, [0x20, 0x10, 0x30])] {
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, WS_POPUP);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.swap(0, 1);
            shared.gui.windows.push(GuestWindow { hwnd: 0x30, class: "Topmost".into(), style: WS_POPUP, ex_style: WS_EX_TOPMOST, visible: true, width: 10, height: 10, ..Default::default() });
        }
        show_window(&ctx, &mut program, 0x20, cmd);
        assert_eq!(program.seen, [(0x20, WM_SHOWWINDOW, 1), (0x20, WM_WINDOWPOSCHANGING, changing), (0x20, WM_WINDOWPOSCHANGED, changed)], "{cmd}");
        let shared = ctx.shared.borrow();
        assert_eq!(shared.gui.windows.iter().map(|w| w.hwnd).collect::<Vec<_>>(), order, "{cmd}");
        assert_eq!(shared.gui.active_hwnd, 0x10, "{cmd}");
    }
}

/// #2330 (vis2303.c, `setredraw hidden` and `setwindowlong`): SW_SHOW of
/// a window on show and not active answers that it was and does nothing:
/// no message and no activation.
#[test]
fn sw_show_of_a_window_on_show_does_not_activate_it() {
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, WS_POPUP);
    ctx.shared.borrow_mut().gui.window_mut(0x20).unwrap().visible = true;
    assert!(show_window(&ctx, &mut program, 0x20, 5));
    assert_eq!(program.seen, []);
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0x10);
}

/// #860 (run 50366315121): SetWindowPos's SWP_SHOWWINDOW sends no
/// WM_SHOWWINDOW, WM_SIZE or WM_MOVE (0x0057 and 0x1857 alone); the
/// window's first ShowWindow would still send its size and move.
#[test]
fn set_window_pos_shows_without_show_window_or_a_size() {
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, FRAME_WINDOW);
    set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 0, 0, 0x57);
    assert_eq!(program.seen, [(0x20, WM_WINDOWPOSCHANGING, 0x57), (0x20, WM_WINDOWPOSCHANGED, 0x1000_1857)]);
    assert!(ctx.shared.borrow().gui.window(0x20).unwrap().visible);
}

/// #860 (run 50366315121): a window's first WM_SIZE and WM_MOVE come
/// as it is made for a child and a WS_POPUP window, when ShowWindow
/// first shows it for an overlapped one.
#[test]
fn the_first_size_and_move_come_at_creation_or_at_the_first_show() {
    assert!(sized_when_made(WS_CHILD));
    assert!(sized_when_made(WS_POPUP));
    assert!(sized_when_made(WS_POPUP | WS_CAPTION));
    assert!(!sized_when_made(0), "WS_OVERLAPPED");
    assert!(!sized_when_made(FRAME_WINDOW));
}

/// #860 (run 50366315121): DestroyWindow hides a window on show
/// before WM_DESTROY and says so: a child gets WM_SHOWWINDOW 0, then
/// WM_WINDOWPOSCHANGING 0x0097 and WM_WINDOWPOSCHANGED 0x1897 (after
/// its parent's WM_PARENTNOTIFY); a hidden one goes without them.
#[test]
fn destroy_window_hides_a_shown_child_first() {
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, WS_CHILD);
    ctx.shared.borrow_mut().gui.window_mut(0x20).unwrap().visible = true;
    destroy_window(&ctx, &mut program, 0x20);
    assert_eq!(
        program.seen,
        [(0x10, WM_PARENTNOTIFY, WM_DESTROY), (0x20, WM_SHOWWINDOW, 0), (0x20, WM_WINDOWPOSCHANGING, 0x97), (0x20, WM_WINDOWPOSCHANGED, 0x1897), (0x20, WM_DESTROY, 0), (0x20, WM_NCDESTROY, 0)]
    );
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, WS_CHILD);
    destroy_window(&ctx, &mut program, 0x20);
    assert_eq!(program.seen, [(0x10, WM_PARENTNOTIFY, WM_DESTROY), (0x20, WM_DESTROY, 0), (0x20, WM_NCDESTROY, 0)]);
}

/// #860 (run 50366315121): the children of a window being destroyed
/// are not told they are hidden (the window is, by then): WM_DESTROY
/// alone, after their parent's.
#[test]
fn the_children_of_a_destroyed_window_are_not_told_they_are_hidden() {
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, FRAME_WINDOW);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.window_mut(0x20).unwrap().visible = true;
        shared.gui.windows.push(GuestWindow { hwnd: 0x30, class: "MirrorProbe".into(), style: WS_CHILD, parent: 0x20, wndproc: PROGRAM_PROC, visible: true, x: 10, y: 10, width: 80, height: 24, ..Default::default() });
    }
    destroy_window(&ctx, &mut program, 0x20);
    let child: Vec<u32> = program.seen.iter().filter(|m| m.0 == 0x30).map(|m| m.1).collect();
    assert_eq!(child, [WM_DESTROY, WM_NCDESTROY]);
    let top: Vec<(u32, u32)> = program.seen.iter().filter(|m| m.0 == 0x20 && matches!(m.1, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED)).map(|m| (m.1, m.2)).collect();
    assert_eq!(top, [(WM_WINDOWPOSCHANGING, 0x97), (WM_WINDOWPOSCHANGED, 0x2000_1897)]);
}

/// #860 (run 50366315121): a hidden top-level window that is the
/// active one already (a modeless dialog made hidden) is shown with
/// 0x0057 and 0x1857 and no activation.
#[test]
fn a_hidden_active_window_is_shown_without_activation() {
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, WS_POPUP | WS_CAPTION);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.active_hwnd = 0x20;
        shared.gui.windows.swap(0, 1);
    }
    show_window(&ctx, &mut program, 0x20, 5);
    assert_eq!(program.seen, [(0x20, WM_SHOWWINDOW, 1), (0x20, WM_WINDOWPOSCHANGING, 0x57), (0x20, WM_WINDOWPOSCHANGED, 0x1000_1857)]);
    // It is above the other window from then on.
    assert_eq!(ctx.shared.borrow().gui.windows.last().map(|w| w.hwnd), Some(0x20));
}

/// #860 (run 50366315121): DestroyWindow of the active top-level
/// window: WM_WINDOWPOSCHANGING 0x0097 and WM_WINDOWPOSCHANGED 0x1897
/// (no WM_SHOWWINDOW), then the activation goes on (its
/// WM_NCACTIVATE and WM_ACTIVATE 0; the other window's
/// WM_WINDOWPOSCHANGING 0x0003, WM_WINDOWPOSCHANGED 0x1803,
/// WM_NCACTIVATE and WM_ACTIVATE 1; the focus), and only then
/// WM_DESTROY and WM_NCDESTROY.
#[test]
fn destroy_window_hides_the_active_window_and_passes_the_activation_on_first() {
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, FRAME_WINDOW);
    show_window(&ctx, &mut program, 0x20, 5);
    program.seen.clear();
    destroy_window(&ctx, &mut program, 0x20);
    assert_eq!(
        program.seen,
        [
            (0x20, WM_WINDOWPOSCHANGING, 0x97),
            (0x20, WM_WINDOWPOSCHANGED, 0x2000_1897),
            (0x20, WM_NCACTIVATE, 0),
            (0x20, WM_ACTIVATE, 0),
            (0x10, WM_WINDOWPOSCHANGING, 0x3),
            (0x10, WM_WINDOWPOSCHANGED, 0x1803),
            (0x10, WM_NCACTIVATE, 1),
            (0x10, WM_ACTIVATE, 1),
            (0x20, WM_KILLFOCUS, 0x10),
            (0x10, WM_SETFOCUS, 0x20),
            (0x20, WM_DESTROY, 0),
            (0x20, WM_NCDESTROY, 0),
        ]
    );
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0x10);
}

/// The lines of one section of the #882 measurement (testdata/
/// frame883-windows.txt, windows-oracle run 50393678413): those
/// between the line `title` and the next line that is not a message.
fn oracle_882(title: &str) -> Vec<&'static str> {
    const ORACLE: &str = include_str!("../testdata/frame883-windows.txt");
    let mut lines = ORACLE.lines().skip_while(|l| l.trim_start() != title);
    assert!(lines.next().is_some(), "no section {title:?}");
    lines.take_while(|l| l.starts_with("  ")).map(|l| l.trim()).filter(|l| !l.starts_with('(')).collect()
}

/// #882: DestroyWindow sends WM_DESTROY to the window and then to
/// every window inside it (a parent before its children, the child
/// made last first), then WM_NCDESTROY to each, children before
/// parents; the windows inside are not told they are hidden and their
/// parents get no WM_PARENTNOTIFY. Windows: T, H, C, G then H, G, C,
/// T for T with a child C (which has a child G) and a hidden child H
/// made after C.
#[test]
fn a_destroyed_windows_children_get_wm_destroy_first_and_wm_ncdestroy_after() {
    let windows = oracle_882("(C and G made again) a WS_POPUP owned by T (O) made visible, then DestroyWindow(T):");
    let tail: Vec<&str> = windows.iter().copied().skip_while(|l| *l != "T: WM_DESTROY").collect();
    assert_eq!(tail, ["T: WM_DESTROY", "H: WM_DESTROY", "C: WM_DESTROY", "G: WM_DESTROY", "H: WM_NCDESTROY", "G: WM_NCDESTROY", "C: WM_NCDESTROY", "T: WM_NCDESTROY"]);
    let (t, c, h, g) = (0x20, 0x30, 0x40, 0x50);
    let family = |ctx: &ApiContext| {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.window_mut(t).unwrap().visible = true;
        let child = |hwnd: u32, parent: u32, visible: bool| GuestWindow { hwnd, class: "MirrorProbe".into(), style: WS_CHILD, parent, wndproc: PROGRAM_PROC, visible, x: 10, y: 10, width: 80, height: 24, ..Default::default() };
        shared.gui.windows.extend([child(c, t, true), child(h, t, false), child(g, c, true)]);
    };
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, FRAME_WINDOW);
    family(&ctx);
    destroy_window(&ctx, &mut program, t);
    let ends: Vec<(u32, u32)> = program.seen.iter().filter(|m| matches!(m.1, WM_DESTROY | WM_NCDESTROY | WM_PARENTNOTIFY | WM_SHOWWINDOW)).map(|m| (m.0, m.1)).collect();
    assert_eq!(ends, [(t, WM_DESTROY), (h, WM_DESTROY), (c, WM_DESTROY), (g, WM_DESTROY), (h, WM_NCDESTROY), (g, WM_NCDESTROY), (c, WM_NCDESTROY), (t, WM_NCDESTROY)]);
    assert!(!program.seen.iter().any(|m| [c, h, g].contains(&m.0) && matches!(m.1, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED)), "the children are not told they are hidden");
    assert!(ctx.shared.borrow().gui.windows.iter().all(|w| w.hwnd == 0x10), "all four are gone");
    // A child destroyed by itself: its parent is told first, it is
    // hidden, then it and its own child go the same way.
    assert_eq!(
        oracle_882("(G made again) DestroyWindow(C):")[..8],
        ["T: WM_PARENTNOTIFY 0002", "C: WM_SHOWWINDOW 0", "C: WM_WINDOWPOSCHANGING flags 0097", "C: WM_WINDOWPOSCHANGED flags 1897", "C: WM_DESTROY", "G: WM_DESTROY", "G: WM_NCDESTROY", "C: WM_NCDESTROY"]
    );
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, FRAME_WINDOW);
    family(&ctx);
    destroy_window(&ctx, &mut program, c);
    assert_eq!(
        program.seen,
        [(t, WM_PARENTNOTIFY, WM_DESTROY), (c, WM_SHOWWINDOW, 0), (c, WM_WINDOWPOSCHANGING, 0x97), (c, WM_WINDOWPOSCHANGED, 0x1897), (c, WM_DESTROY, 0), (g, WM_DESTROY, 0), (g, WM_NCDESTROY, 0), (c, WM_NCDESTROY, 0)]
    );
}

/// #882: a child inside a hidden window gets WM_SHOWWINDOW alone when
/// it is shown or hidden (ShowWindow, or made WS_VISIBLE), no
/// WM_WINDOWPOSCHANGING or WM_WINDOWPOSCHANGED; and a window nobody
/// sees that is moved has SWP_NOREDRAW added in its
/// WM_WINDOWPOSCHANGED (0x001c for a MoveWindow's 0x0014).
#[test]
fn a_child_in_a_hidden_window_is_shown_with_wm_showwindow_alone_and_moved_with_noredraw() {
    assert_eq!(oracle_882("ShowWindow(C, SW_SHOW) in the hidden T:"), ["C: WM_SHOWWINDOW 1"]);
    assert_eq!(oracle_882("ShowWindow(C, SW_HIDE):"), ["C: WM_SHOWWINDOW 0"]);
    for section in ["a hidden WS_OVERLAPPEDWINDOW (T), MoveWindow to 110,300, 260 x 150:", "MoveWindow of the visible child of the hidden T:"] {
        let lines = oracle_882(section);
        assert_eq!(lines[lines.len() - 2..].iter().map(|l| &l[3..]).collect::<Vec<_>>(), ["WM_WINDOWPOSCHANGING flags 0014", "WM_WINDOWPOSCHANGED flags 001c"], "{section}");
    }
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, FRAME_WINDOW);
    let (t, c) = (0x20, 0x30);
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: c, class: "MirrorProbe".into(), style: WS_CHILD, parent: t, wndproc: PROGRAM_PROC, x: 10, y: 10, width: 80, height: 24, ..Default::default() });
    let pos = |program: &OrderProgram| program.seen.iter().filter(|m| matches!(m.1, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED | WM_SHOWWINDOW)).copied().collect::<Vec<_>>();
    // The hidden top-level window, moved and sized.
    set_window_pos(&ctx, &mut program, t, 0, 110, 300, 260, 150, 0x14);
    assert_eq!(pos(&program), [(t, WM_WINDOWPOSCHANGING, 0x14), (t, WM_WINDOWPOSCHANGED, 0x1c)]);
    program.seen.clear();
    // Its hidden child, moved and sized.
    set_window_pos(&ctx, &mut program, c, 0, 12, 10, 90, 24, 0x14);
    assert_eq!(pos(&program), [(c, WM_WINDOWPOSCHANGING, 0x14), (c, WM_WINDOWPOSCHANGED, 0x1c)]);
    program.seen.clear();
    // The child shown in the hidden window, moved, and hidden.
    show_window(&ctx, &mut program, c, 5);
    assert_eq!(program.seen, [(c, WM_SHOWWINDOW, 1)]);
    assert!(ctx.shared.borrow().gui.window(c).unwrap().visible);
    program.seen.clear();
    set_window_pos(&ctx, &mut program, c, 0, 10, 10, 80, 24, 0x14);
    assert_eq!(pos(&program), [(c, WM_WINDOWPOSCHANGING, 0x14), (c, WM_WINDOWPOSCHANGED, 0x1c)]);
    program.seen.clear();
    show_window(&ctx, &mut program, c, 0);
    assert_eq!(program.seen, [(c, WM_SHOWWINDOW, 0)]);
    program.seen.clear();
    // In a window on show it is told as before, and moved without
    // SWP_NOREDRAW.
    ctx.shared.borrow_mut().gui.window_mut(t).unwrap().visible = true;
    show_window(&ctx, &mut program, c, 5);
    assert_eq!(program.seen, [(c, WM_SHOWWINDOW, 1), (c, WM_WINDOWPOSCHANGING, 0x57), (c, WM_WINDOWPOSCHANGED, 0x1857)]);
    program.seen.clear();
    set_window_pos(&ctx, &mut program, c, 0, 12, 10, 90, 24, 0x14);
    assert_eq!(pos(&program), [(c, WM_WINDOWPOSCHANGING, 0x14), (c, WM_WINDOWPOSCHANGED, 0x14)]);
}

/// #882: SetActiveWindow, SetForegroundWindow, SetFocus of a window in
/// another top-level window and a click activate alike: the active
/// window's WM_NCACTIVATE and WM_ACTIVATE 0, then the new one's
/// WM_WINDOWPOSCHANGING 0x0003, WM_WINDOWPOSCHANGED 0x1803 (if it
/// came above another window), WM_NCACTIVATE, WM_ACTIVATE, and the
/// focus.
#[test]
fn an_activation_by_a_call_tells_the_window_its_place_first() {
    let want = ["A: WM_NCACTIVATE 0", "A: WM_ACTIVATE 0 (minimized 0) other \"B\"", "B: WM_WINDOWPOSCHANGING flags 0003", "B: WM_WINDOWPOSCHANGED flags 1803", "B: WM_NCACTIVATE 1", "B: WM_ACTIVATE 1 (minimized 0) other \"A\"", "A: WM_KILLFOCUS", "B: WM_SETFOCUS"];
    assert_eq!(oracle_882("SetActiveWindow(B):"), want);
    let swapped = ["B: WM_NCACTIVATE 0", "B: WM_ACTIVATE 0 (minimized 0) other \"A\"", "A: WM_WINDOWPOSCHANGING flags 0003", "A: WM_WINDOWPOSCHANGED flags 1803", "A: WM_NCACTIVATE 1", "A: WM_ACTIVATE 1 (minimized 0) other \"B\"", "B: WM_KILLFOCUS", "A: WM_SETFOCUS"];
    assert_eq!(oracle_882("SetForegroundWindow(A):"), swapped);
    assert_eq!(oracle_882("SetActiveWindow(B) again:"), [""; 0]);
    let (a, b) = (0x10, 0x20);
    let expected = |changed: bool| {
        let mut all = vec![(a, WM_NCACTIVATE, 0), (a, WM_ACTIVATE, 0), (b, WM_WINDOWPOSCHANGING, 0x3), (b, WM_WINDOWPOSCHANGED, 0x1803), (b, WM_NCACTIVATE, 1), (b, WM_ACTIVATE, 1), (a, WM_KILLFOCUS, b), (b, WM_SETFOCUS, a)];
        if !changed {
            all.remove(3);
        }
        all
    };
    for name in ["SetActiveWindow", "SetForegroundWindow", "SetFocus"] {
        let ctx = ApiContext::default();
        let mut program = order_program(&ctx, FRAME_WINDOW);
        {
            // B on show, behind A.
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.window_mut(b).unwrap().visible = true;
            shared.gui.windows.swap(0, 1);
        }
        dispatch(&ctx, &mut program, &ImportName::ByName(name.into()), &[b], 0).unwrap();
        assert_eq!(program.seen, expected(true), "{name}");
        assert_eq!(ctx.shared.borrow().gui.windows.last().map(|w| w.hwnd), Some(b), "{name}: in front");
        program.seen.clear();
        dispatch(&ctx, &mut program, &ImportName::ByName(name.into()), &[b], 0).unwrap();
        assert_eq!(program.seen, [], "{name} again");
    }
    // In front already (SetWindowPos(HWND_TOP, SWP_NOACTIVATE) before
    // SetFocus(B's child) on Windows): no WM_WINDOWPOSCHANGED.
    let lines = oracle_882("SetFocus(B's child):");
    assert_eq!(lines[2..4], ["B: WM_WINDOWPOSCHANGING flags 0003", "B: WM_NCACTIVATE 1"]);
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, FRAME_WINDOW);
    ctx.shared.borrow_mut().gui.window_mut(b).unwrap().visible = true;
    activate(&ctx, &mut program, b, 1);
    assert_eq!(program.seen, expected(false));
}

/// #882: a modeless dialog made hidden is activated as it is made
/// (its first control takes the focus): WM_WINDOWPOSCHANGING 0x0003
/// and no WM_WINDOWPOSCHANGED, hidden as it is; ShowWindow then shows
/// it as a child is shown, 0x0057 and 0x1857, with no activation.
#[test]
fn a_hidden_windows_control_taking_the_focus_activates_it_hidden() {
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, WS_POPUP | WS_CAPTION);
    let (dialog, control) = (0x20, 0x30);
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: control, class: "MirrorProbe".into(), style: WS_CHILD, parent: dialog, wndproc: PROGRAM_PROC, visible: true, x: 10, y: 10, width: 80, height: 24, ..Default::default() });
    set_focus(&ctx, &mut program, control);
    let of_dialog: Vec<(u32, u32)> = program.seen.iter().filter(|m| m.0 == dialog && matches!(m.1, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED | WM_NCACTIVATE | WM_ACTIVATE)).map(|m| (m.1, m.2)).collect();
    assert_eq!(of_dialog, [(WM_WINDOWPOSCHANGING, 0x3), (WM_NCACTIVATE, 1), (WM_ACTIVATE, 1)]);
    assert_eq!((ctx.shared.borrow().gui.active_hwnd, ctx.shared.borrow().gui.focus_hwnd), (dialog, control));
    program.seen.clear();
    show_window(&ctx, &mut program, dialog, 5);
    assert_eq!(program.seen, [(dialog, WM_SHOWWINDOW, 1), (dialog, WM_WINDOWPOSCHANGING, 0x57), (dialog, WM_WINDOWPOSCHANGED, 0x1000_1857)]);
}

/// #882: a press on a child tells the child's parent first
/// (WM_PARENTNOTIFY with the button's message), then asks the child
/// (WM_MOUSEACTIVATE, which DefWindowProc passes to the parent), in
/// the active window too; in another window it then activates it
/// (WM_ACTIVATE 2: by a click).
#[test]
fn a_press_tells_the_parent_asks_for_the_activation_and_activates() {
    assert_eq!(
        oracle_882("a click in A's child again (A is active):"),
        ["A: WM_PARENTNOTIFY 0201", "A's child: WM_MOUSEACTIVATE hit 1 message 0201", "A: WM_MOUSEACTIVATE hit 1 message 0201", "A's child: WM_LBUTTONDOWN", "A's child: WM_LBUTTONUP"]
    );
    let lines = oracle_882("a click in A's child:");
    assert_eq!(lines[..3], ["A: WM_PARENTNOTIFY 0201", "A's child: WM_MOUSEACTIVATE hit 1 message 0201", "A: WM_MOUSEACTIVATE hit 1 message 0201"]);
    assert_eq!(lines[3..11], ["B: WM_NCACTIVATE 0", "B: WM_ACTIVATE 0 (minimized 0) other \"A\"", "A: WM_WINDOWPOSCHANGING flags 0003", "A: WM_WINDOWPOSCHANGED flags 1803", "A: WM_NCACTIVATE 1", "A: WM_ACTIVATE 2 (minimized 0) other \"B\"", "B: WM_KILLFOCUS", "A: WM_SETFOCUS"]);
    // B (0x10, active, 100,100 400 x 300) and A (0x20 at 520,100,
    // 200 x 100, behind it) with a child at 10,10, 80 x 24.
    let ctx = ApiContext::default();
    let mut program = Program::default();
    let (b, a, child) = (0x10, 0x20, 0x30);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        let window = |hwnd: u32, parent: u32, style: u32, x: i32, y: i32, width: i32, height: i32| GuestWindow { hwnd, parent, style, wndproc: PROGRAM_PROC, visible: true, x, y, width, height, ..Default::default() };
        shared.gui.windows.extend([window(a, 0, WS_POPUP, 520, 100, 200, 100), window(child, a, WS_CHILD, 10, 10, 80, 24), window(b, 0, WS_POPUP, 100, 100, 400, 300)]);
        shared.gui.active_hwnd = b;
        shared.gui.focus_hwnd = b;
    }
    let press = RawInput::Button { x: 540, y: 115, button: 0, down: true };
    assert!(route_input(&ctx, &mut program, press));
    let sent: Vec<(u32, u32, u32)> = program.sent.iter().filter(|m| !matches!(m.1, WM_NCHITTEST | WM_SETCURSOR | WM_GETTEXT)).map(|&(hwnd, message, wparam, _)| (hwnd, message, wparam & 0xFFFF)).collect();
    let place = program.sent.iter().find(|m| m.1 == WM_PARENTNOTIFY).map(|m| (lo(m.3), hi(m.3)));
    assert_eq!(place, Some((20, 15)), "the pointer's place in the parent");
    assert_eq!(
        sent,
        [
            (a, WM_PARENTNOTIFY, WM_LBUTTONDOWN),
            (child, WM_MOUSEACTIVATE, a),
            (b, WM_NCACTIVATE, 0),
            (b, WM_ACTIVATE, 0),
            (a, WM_WINDOWPOSCHANGING, 0),
            (a, WM_WINDOWPOSCHANGED, 0),
            (a, WM_NCACTIVATE, 1),
            (a, WM_ACTIVATE, 2),
            (b, WM_KILLFOCUS, a),
            (a, WM_SETFOCUS, b),
        ]
    );
    // Again, A active now: the two alone.
    program.sent.clear();
    assert!(route_input(&ctx, &mut program, RawInput::Button { x: 540, y: 115, button: 0, down: false }));
    take_all(&ctx, &mut program);
    program.sent.clear();
    assert!(route_input(&ctx, &mut program, press));
    let sent: Vec<(u32, u32)> = program.sent.iter().filter(|m| !matches!(m.1, WM_NCHITTEST | WM_SETCURSOR)).map(|&(hwnd, message, ..)| (hwnd, message)).collect();
    assert_eq!(sent, [(a, WM_PARENTNOTIFY), (child, WM_MOUSEACTIVATE)]);
}

/// #860 (run 50366315121): a window on show with an owned popup on
/// show: the owner is hidden (and told) before its popup is
/// destroyed, and gets WM_DESTROY after the popup's WM_NCDESTROY.
#[test]
fn an_owner_is_hidden_before_its_popup_is_destroyed() {
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, WS_POPUP);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.window_mut(0x20).unwrap().visible = true;
        shared.gui.windows.push(GuestWindow { hwnd: 0x30, class: "MirrorProbe".into(), style: WS_POPUP, owner: 0x20, wndproc: PROGRAM_PROC, visible: true, x: 540, y: 120, width: 100, height: 50, ..Default::default() });
    }
    destroy_window(&ctx, &mut program, 0x20);
    let of = |hwnd: u32| program.seen.iter().filter(|m| m.0 == hwnd || m.0 == 0x30).map(|m| (m.0, m.1)).filter(|m| matches!(m.1, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED | WM_DESTROY | WM_NCDESTROY)).collect::<Vec<_>>();
    assert_eq!(
        of(0x20),
        [
            (0x20, WM_WINDOWPOSCHANGING),
            (0x20, WM_WINDOWPOSCHANGED),
            (0x30, WM_WINDOWPOSCHANGING),
            (0x30, WM_WINDOWPOSCHANGED),
            (0x30, WM_DESTROY),
            (0x30, WM_NCDESTROY),
            (0x20, WM_DESTROY),
            (0x20, WM_NCDESTROY),
        ]
    );
}

/// #1812: a program of top-level popups `hwnds` (shown, the procedure
/// DefWindowProc's), `owned` owned by the first; none active yet.
pub(super) fn history_program<'a>(ctx: &'a ApiContext, hwnds: &[u32], owned: &[u32]) -> OrderProgram<'a> {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.screen = (1024, 768);
    for (i, &hwnd) in hwnds.iter().enumerate() {
        let owner = if owned.contains(&hwnd) { hwnds[0] } else { 0 };
        let at = 40 * i as i32;
        shared.gui.windows.push(GuestWindow { hwnd, class: "History".into(), style: WS_POPUP | WS_CAPTION, owner, wndproc: PROGRAM_PROC, visible: true, x: at, y: at, width: 300, height: 200, ..Default::default() });
    }
    drop(shared);
    OrderProgram { ctx, memory: crate::win32::nt6::testing::Sparse::new(4), seen: Vec::new() }
}

/// #1812, as measured on Windows (sendmsg.c `after`, notes/after1812.md:
/// history-owner-destroy, history-owner-hide): the active window that is
/// destroyed or hidden hands the activation to the window active before
/// it, not to its owner when another was active since; with nothing
/// remembered, to the window on top as before.
#[test]
fn the_window_active_before_gets_the_activation_not_the_owner() {
    for hide in [false, true] {
        let ctx = ApiContext::default();
        let (a1, a2, p) = (0x10, 0x20, 0x30);
        let mut program = history_program(&ctx, &[a1, a2, p], &[p]);
        for hwnd in [a1, a2, p] {
            activate(&ctx, &mut program, hwnd, 1);
        }
        // (The order on screen put the owner over A2: it decides nothing.)
        {
            let mut shared = ctx.shared.borrow_mut();
            let at = shared.gui.windows.iter().position(|w| w.hwnd == a1).unwrap();
            let owner = shared.gui.windows.remove(at);
            let below_p = shared.gui.windows.len() - 1;
            shared.gui.windows.insert(below_p, owner);
        }
        if hide {
            show_window(&ctx, &mut program, p, 0);
        } else {
            destroy_window(&ctx, &mut program, p);
        }
        assert_eq!(ctx.shared.borrow().gui.active_hwnd, a2, "hidden: {hide}");
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, a2, "the focus goes with it (DefWindowProc's WM_ACTIVATE)");
        assert_eq!(crate::win32::foreground::current().hwnd, a2);
    }
}

/// #1812: the window that had the foreground goes, and the window active
/// before it was another process's (App Center, then its helper's
/// window): that process is asked to activate it, and does (its next
/// look at its messages), unless it can no longer be activated (hidden,
/// disabled, minimized: measured history-before-*), when the one before
/// it is asked. This process's window active earlier than that other
/// one stays as it is.
#[test]
fn another_processs_window_active_before_gets_the_foreground_back() {
    let ctx = ApiContext::default();
    let me = ctx.shared.borrow().pid;
    let other = super::screen_tests::another_process();
    let them = other.shared.borrow().pid;
    let (theirs, earlier) = (0x50, 0x60);
    {
        let mut shared = other.shared.borrow_mut();
        for hwnd in [earlier, theirs] {
            shared.gui.windows.push(GuestWindow { hwnd, class: "Theirs".into(), style: WS_POPUP | WS_CAPTION, visible: true, width: 300, height: 200, ..Default::default() });
        }
    }
    let (mine_before, mine) = (0x10, 0x20);
    let mut program = history_program(&ctx, &[mine_before, mine], &[]);
    activate(&ctx, &mut program, mine_before, 1);
    crate::win32::kobj::with(|k| {
        k.set_foreground(them, earlier);
        k.set_foreground(them, theirs);
    });
    // The user picks this program's second window.
    crate::win32::foreground::set_by_user(me, mine);
    activate(&ctx, &mut program, mine, 1);
    destroy_window(&ctx, &mut program, mine);
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0, "not this program's earlier window");
    assert_eq!(crate::win32::foreground::current().hwnd, 0, "until the other takes it");
    assert!(crate::win32::xmsg::take(&other));
    assert_eq!(other.shared.borrow().gui.pending_activate, Some(theirs));
    // Its window minimized meanwhile: it hands on to the one before.
    other.shared.borrow_mut().gui.pending_activate = None;
    other.shared.borrow_mut().gui.window_mut(theirs).unwrap().minimized = true;
    crate::win32::kobj::with(|k| crate::win32::xmsg::queue_activate(k, them, theirs, crate::win32::foreground::HAND_ON));
    crate::win32::xmsg::take(&other);
    assert_eq!(other.shared.borrow().gui.pending_activate, None);
    crate::win32::xmsg::take(&other);
    assert_eq!(other.shared.borrow().gui.pending_activate, Some(earlier), "the one active before it");
    super::screen_tests::end_process(&other);
}

/// #1812: the process with the foreground ends (its windows not destroyed
/// first): the window active before, of another process, is activated
/// by its process (measured: other-exit, focus-exit); one that ends in
/// the background hands nothing on.
#[test]
fn the_foreground_process_ending_hands_the_foreground_back() {
    let ctx = ApiContext::default();
    let me = ctx.shared.borrow().pid;
    let mut program = history_program(&ctx, &[0x10], &[]);
    activate(&ctx, &mut program, 0x10, 1);
    let helper = super::screen_tests::another_process();
    let them = helper.shared.borrow().pid;
    crate::win32::kobj::with(|k| k.set_foreground(them, 0x70));
    ctx.shared.borrow_mut().gui.pending_activate = None;
    super::screen_tests::end_process(&helper);
    assert!(crate::win32::xmsg::take(&ctx));
    assert_eq!(ctx.shared.borrow().gui.pending_activate, Some(0x10));
    // Taken: this program has the foreground again.
    crate::win32::foreground::set_by_user(me, 0x10);
    let background = super::screen_tests::another_process();
    let bg = background.shared.borrow().pid;
    crate::win32::kobj::with(|k| k.set_foreground(bg, 0x80));
    crate::win32::foreground::set_by_user(me, 0x10);
    ctx.shared.borrow_mut().gui.pending_activate = None;
    super::screen_tests::end_process(&background);
    crate::win32::xmsg::take(&ctx);
    assert_eq!(ctx.shared.borrow().gui.pending_activate, None, "nothing handed on");
    assert_eq!(crate::win32::foreground::current().hwnd, 0x10);
}

/// #2058: a window of OTW's shell (Task Manager) had the foreground over
/// a program's (Firefox) and closed: as when any foreground window is
/// destroyed (measured: sendmsg.c `after`), the window that had it before
/// gets it, its process asked; one minimized (or hidden, disabled)
/// meanwhile hands on to the one before it. Nothing when a program took
/// the foreground meanwhile, or none that had it still runs.
#[test]
fn a_shell_window_closing_hands_the_foreground_back_to_the_program_under_it() {
    let _ctx = ApiContext::default();
    let other = super::screen_tests::another_process();
    let them = other.shared.borrow().pid;
    let (earlier, theirs) = (0x50, 0x60);
    {
        let mut shared = other.shared.borrow_mut();
        for hwnd in [earlier, theirs] {
            shared.gui.windows.push(GuestWindow { hwnd, class: "MozillaWindowClass".into(), style: WS_POPUP | WS_CAPTION, visible: true, width: 300, height: 200, ..Default::default() });
        }
    }
    crate::win32::kobj::with(|k| {
        k.set_foreground(them, earlier);
        k.set_foreground(them, theirs);
    });
    // Ctrl+Shift+Esc: the shell has the foreground, then Alt+F4.
    crate::win32::foreground::set_by_user(0, 0);
    assert!(crate::win32::foreground::shell_window_gone());
    assert!(crate::win32::xmsg::take(&other));
    assert_eq!(other.shared.borrow().gui.pending_activate, Some(theirs), "the window in use before it");
    // Its window minimized while the shell's was up: the one before it.
    other.shared.borrow_mut().gui.pending_activate = None;
    other.shared.borrow_mut().gui.window_mut(theirs).unwrap().minimized = true;
    assert!(crate::win32::foreground::shell_window_gone());
    crate::win32::xmsg::take(&other);
    crate::win32::xmsg::take(&other);
    assert_eq!(other.shared.borrow().gui.pending_activate, Some(earlier));
    // A program took the foreground meanwhile: it keeps it.
    other.shared.borrow_mut().gui.pending_activate = None;
    crate::win32::foreground::set_by_user(them, earlier);
    assert!(!crate::win32::foreground::shell_window_gone());
    // None of those that had it runs: nothing (the desktop keeps it).
    crate::win32::foreground::set_by_user(0, 0);
    super::screen_tests::end_process(&other);
    assert!(!crate::win32::foreground::shell_window_gone());
}

/// #2718, #1846: if `Foreground::recent` no longer holds the open window
/// (e.g. evicted by later temporary windows that closed), `shell_window_gone`
/// still hands the foreground to the top previously-activated window in Z
/// order, while passing over never-activated or minimized windows.
#[test]
fn shell_window_gone_falls_back_to_the_top_activated_window_in_z_order() {
    let _ctx = ApiContext::default();
    let other = super::screen_tests::another_process();
    let (setup_win, never_active) = (0x50, 0x60);
    {
        let mut shared = other.shared.borrow_mut();
        shared.gui.windows.push(GuestWindow {
            hwnd: setup_win,
            class: "TForm".into(),
            style: WS_POPUP | WS_CAPTION,
            visible: true,
            width: 300,
            height: 200,
            props: vec![(crate::win32::user::ACTIVATED_PROP.into(), 1)],
            ..Default::default()
        });
        shared.gui.windows.push(GuestWindow {
            hwnd: never_active,
            class: "TForm".into(),
            style: WS_POPUP | WS_CAPTION,
            visible: true,
            width: 300,
            height: 200,
            ..Default::default()
        });
        crate::win32::zorder::publish_state(&mut shared);
    }
    crate::win32::kobj::with(|k| k.foreground.recent = [(0, 0); crate::win32::foreground::RECENT]);
    crate::win32::foreground::set_by_user(0, 0);
    assert!(crate::win32::foreground::shell_window_gone());
    assert!(crate::win32::xmsg::take(&other));
    assert_eq!(other.shared.borrow().gui.pending_activate, Some(setup_win), "activated window, not the never-activated one above it");
    // Minimized: nothing is brought back (#698).
    {
        let mut shared = other.shared.borrow_mut();
        shared.gui.pending_activate = None;
        shared.gui.window_mut(setup_win).unwrap().minimized = true;
        crate::win32::zorder::publish_state(&mut shared);
    }
    assert!(!crate::win32::foreground::shell_window_gone());
    super::screen_tests::end_process(&other);
}

/// The Z order of this program's windows set to `top_first` (the first
/// on top), as the probe's `arrange` does.
fn stack(ctx: &ApiContext, top_first: &[u32]) {
    let mut shared = ctx.shared.borrow_mut();
    for &hwnd in top_first.iter().rev() {
        let at = shared.gui.windows.iter().position(|w| w.hwnd == hwnd).unwrap();
        let window = shared.gui.windows.remove(at);
        shared.gui.windows.push(window);
    }
}

/// #1832, as measured on Windows (sendmsg.c `after`, notes/
/// sendmsg-1812.md: history-z-minimize, owned-minimize, other-minimize):
/// the active window minimized hands the activation to the next window in
/// Z order that can take it, not to the one active before it (as a
/// destroyed one does), a window never activated too, an owned window's
/// owner first though another is above it.
#[test]
fn a_minimized_window_hands_the_activation_on_in_z_order_owner_first() {
    // The Z order, not the order they were active in: B* A1 A2, active A1
    // A2 B.
    let ctx = ApiContext::default();
    let (a1, a2, b) = (0x10, 0x20, 0x30);
    let mut program = history_program(&ctx, &[a1, a2, b], &[]);
    for hwnd in [a1, a2, b] {
        activate(&ctx, &mut program, hwnd, 1);
    }
    stack(&ctx, &[b, a1, a2]);
    show_window(&ctx, &mut program, b, 6);
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, a1, "the next in Z order");
    assert_eq!(crate::win32::foreground::current().hwnd, a1);
    // A window never activated (shown with SW_SHOWNOACTIVATE) right below.
    let ctx = ApiContext::default();
    let mut program = history_program(&ctx, &[a1, a2, b], &[]);
    for hwnd in [a1, b] {
        activate(&ctx, &mut program, hwnd, 1);
    }
    stack(&ctx, &[b, a2, a1]);
    show_window(&ctx, &mut program, b, 6);
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, a2, "never activated, next in Z order");
    // The owner first: P(owner A1)* A2 A1.
    let ctx = ApiContext::default();
    let p = 0x40;
    let mut program = history_program(&ctx, &[a1, a2, p], &[p]);
    for hwnd in [a1, a2, p] {
        activate(&ctx, &mut program, hwnd, 1);
    }
    stack(&ctx, &[p, a2, a1]);
    show_window(&ctx, &mut program, p, 6);
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, a1, "its owner, though A2 is above it");
    // Minimized windows, hidden ones and the minimized window's own popups
    // are passed over.
    let ctx = ApiContext::default();
    let (c, owned) = (0x50, 0x60);
    let mut program = history_program(&ctx, &[a1, a2, c, owned, b], &[]);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.window_mut(owned).unwrap().owner = b;
        shared.gui.window_mut(a2).unwrap().minimized = true;
        shared.gui.window_mut(c).unwrap().visible = false;
    }
    activate(&ctx, &mut program, b, 1);
    stack(&ctx, &[owned, b, a2, c, a1]);
    show_window(&ctx, &mut program, b, 6);
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, a1);
}

/// #1832: the last window of the program minimized. The program that had
/// the foreground before it is asked to activate its top window in Z
/// order (other-minimize: the probe's A2, above A1, never activated),
/// not the one it had active; when nothing is left anywhere, nothing is
/// active and the desktop has the foreground.
#[test]
fn the_last_window_minimized_hands_the_foreground_to_the_program_below_or_the_desktop() {
    let ctx = ApiContext::default();
    let me = ctx.shared.borrow().pid;
    let other = super::screen_tests::another_process();
    let them = other.shared.borrow().pid;
    let (theirs, above) = (0x50, 0x60);
    {
        let mut shared = other.shared.borrow_mut();
        for hwnd in [theirs, above] {
            shared.gui.windows.push(GuestWindow { hwnd, class: "Theirs".into(), style: WS_POPUP | WS_CAPTION, visible: true, width: 300, height: 200, ..Default::default() });
        }
    }
    let mine = 0x10;
    let mut program = history_program(&ctx, &[mine], &[]);
    crate::win32::kobj::with(|k| k.set_foreground(them, theirs));
    crate::win32::foreground::set_by_user(me, mine);
    activate(&ctx, &mut program, mine, 1);
    show_window(&ctx, &mut program, mine, 6);
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0, "deactivated");
    assert_eq!(crate::win32::foreground::current().hwnd, 0, "until the other takes it");
    assert!(crate::win32::xmsg::take(&other));
    assert_eq!(other.shared.borrow().gui.pending_activate, Some(above), "its top window in Z order");
    // That program has nothing left to activate: the one before it is
    // asked (here: none, the desktop keeps it).
    other.shared.borrow_mut().gui.pending_activate = None;
    for hwnd in [theirs, above] {
        other.shared.borrow_mut().gui.window_mut(hwnd).unwrap().minimized = true;
    }
    crate::win32::kobj::with(|k| crate::win32::xmsg::queue_activate(k, them, theirs, crate::win32::foreground::HAND_ON_TOP));
    crate::win32::xmsg::take(&other);
    assert_eq!(other.shared.borrow().gui.pending_activate, None);
    assert!(!crate::win32::xmsg::take(&ctx), "nobody before it");
    super::screen_tests::end_process(&other);
    // Alone: nothing is active, the desktop has the foreground.
    let ctx = ApiContext::default();
    let me = ctx.shared.borrow().pid;
    let mut program = history_program(&ctx, &[mine], &[]);
    crate::win32::foreground::set_by_user(me, mine);
    activate(&ctx, &mut program, mine, 1);
    show_window(&ctx, &mut program, mine, 2);
    assert_eq!((ctx.shared.borrow().gui.active_hwnd, ctx.shared.borrow().gui.focus_hwnd), (0, 0));
    assert_eq!(crate::win32::foreground::current().hwnd, 0);
}

/// #1832 (measured, sendmsg.c `after`, notes/sendmsg-1812.md: the
/// probe's windows shown with SW_SHOWNOACTIVATE were passed over, the
/// runner's console window active before them got it): a window
/// destroyed or hidden with nothing remembered to hand on to passes over
/// windows that were never active, even right below it.
#[test]
fn a_window_never_activated_is_not_given_the_activation_when_the_active_one_goes() {
    let ctx = ApiContext::default();
    let (a1, never, b) = (0x10, 0x20, 0x30);
    let mut program = history_program(&ctx, &[a1, never, b], &[]);
    for hwnd in [a1, b] {
        activate(&ctx, &mut program, hwnd, 1);
    }
    stack(&ctx, &[b, never, a1]);
    {
        let shared = ctx.shared.borrow();
        assert_eq!(other_window(&shared.gui, b, 0), Some(a1));
        assert!(!was_activated(shared.gui.window(never).unwrap()));
        assert!(was_activated(shared.gui.window(a1).unwrap()));
    }
    // (With the kernel's memory of the foreground forgotten, too.)
    let me = ctx.shared.borrow().pid;
    crate::win32::kobj::with(|k| k.foreground.recent = [(0, 0); crate::win32::foreground::RECENT]);
    crate::win32::foreground::set_by_user(me, b);
    destroy_window(&ctx, &mut program, b);
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, a1);
    let ctx = ApiContext::default();
    let mut program = history_program(&ctx, &[never, b], &[]);
    activate(&ctx, &mut program, b, 1);
    crate::win32::kobj::with(|k| k.foreground.recent = [(0, 0); crate::win32::foreground::RECENT]);
    show_window(&ctx, &mut program, b, 0);
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0, "none that was active: none");
}

/// #1846: the program's last window minimized hands the foreground to the
/// next window in the desktop's Z order, of whichever program, not to the
/// program that had the foreground before (measured: other-minimize, the
/// next in Z order). Here B had it before, C was brought over B since.
#[test]
fn the_last_window_minimized_hands_on_to_the_next_program_in_the_desktops_z_order() {
    let ctx = ApiContext::default();
    let me = ctx.shared.borrow().pid;
    let program_of = |hwnds: &[u32]| {
        let other = super::screen_tests::another_process();
        for &hwnd in hwnds {
            other.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd, class: "Theirs".into(), style: WS_POPUP | WS_CAPTION, visible: true, width: 300, height: 200, ..Default::default() });
        }
        crate::win32::zorder::publish(&other);
        other
    };
    let (b, c) = (program_of(&[0x50]), program_of(&[0x60, 0x61]));
    let (b_pid, c_pid) = (b.shared.borrow().pid, c.shared.borrow().pid);
    crate::win32::kobj::with(|k| k.set_foreground(b_pid, 0x50));
    crate::win32::zorder::raise(c_pid);
    let mine = 0x10;
    let mut program = history_program(&ctx, &[mine], &[]);
    crate::win32::foreground::set_by_user(me, mine);
    activate(&ctx, &mut program, mine, 1);
    show_window(&ctx, &mut program, mine, 6);
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0);
    assert!(!crate::win32::xmsg::take(&b), "not the one that had the foreground before");
    assert!(crate::win32::xmsg::take(&c));
    assert_eq!(c.shared.borrow().gui.pending_activate, Some(0x61), "its top window");
    // C's windows minimized too: B's is next.
    c.shared.borrow_mut().gui.pending_activate = None;
    for hwnd in [0x60, 0x61] {
        c.shared.borrow_mut().gui.window_mut(hwnd).unwrap().minimized = true;
    }
    crate::win32::zorder::publish(&c);
    ctx.shared.borrow_mut().gui.window_mut(mine).unwrap().minimized = false;
    crate::win32::foreground::set_by_user(me, mine);
    activate(&ctx, &mut program, mine, 1);
    show_window(&ctx, &mut program, mine, 6);
    assert!(crate::win32::xmsg::take(&b));
    assert_eq!(b.shared.borrow().gui.pending_activate, Some(0x50));
    for other in [&b, &c] {
        super::screen_tests::end_process(other);
    }
}

/// #1861: a program asked to activate its top window (the window above it
/// was minimized) that has none that can be hands on to the next program
/// in the desktop's Z order, as Windows takes the next window in Z order,
/// not to the program that had the foreground last.
#[test]
fn a_program_with_no_window_to_activate_hands_on_down_the_desktops_z_order() {
    let program_of = |hwnd: u32| {
        let other = super::screen_tests::another_process();
        other.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd, class: "Theirs".into(), style: WS_POPUP | WS_CAPTION, visible: true, width: 300, height: 200, ..Default::default() });
        crate::win32::zorder::publish(&other);
        other
    };
    let (d, c, b) = (program_of(0x70), program_of(0x60), program_of(0x50));
    let pid_of = |ctx: &ApiContext| ctx.shared.borrow().pid;
    // D had the foreground last; C and B were brought over it since.
    crate::win32::kobj::with(|k| k.set_foreground(pid_of(&d), 0x70));
    crate::win32::zorder::raise(pid_of(&c));
    crate::win32::zorder::raise(pid_of(&b));
    crate::win32::kobj::with(|k| k.foreground.hwnd = 0);
    // B's window can no longer be activated (not told yet).
    b.shared.borrow_mut().gui.window_mut(0x50).unwrap().disabled = true;
    crate::win32::kobj::with(|k| crate::win32::xmsg::queue_activate(k, pid_of(&b), 0, crate::win32::foreground::HAND_ON_TOP));
    assert!(crate::win32::xmsg::take(&b));
    assert_eq!(b.shared.borrow().gui.pending_activate, None);
    assert!(!crate::win32::xmsg::take(&d), "not the one that had the foreground last");
    assert!(crate::win32::xmsg::take(&c));
    assert_eq!(c.shared.borrow().gui.pending_activate, Some(0x60), "the next in Z order");
    for other in [&b, &c, &d] {
        super::screen_tests::end_process(other);
    }
}
