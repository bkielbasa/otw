//! Who is told the mouse capture moved (#940), held against Windows:
//! scripts/windows-oracle/user940.c on Windows Server 2025 (run
//! 50496517569), kept as testdata/user940-windows.txt. [`Logged`] is
//! that program's window procedure again (its `logged`): it prints the
//! same lines for the same messages and hands each to DefWindowProc, and
//! the tests compare a part of the file with what it printed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestWindow;

pub(super) const ORACLE: &str = include_str!("../testdata/user940-windows.txt");

pub(super) const PROC: u32 = 0x0040_1000;
/// (Not 0x10, which is the desktop's handle: a window of that handle
/// has its client area at the screen's corner, #998.)
pub(super) const TOP: u32 = 0x110;
pub(super) const A: u32 = 0x20;
pub(super) const B: u32 = 0x30;
const TEXT: u32 = 0x3000;

/// The probe's names of the windows.
pub(super) fn who(hwnd: u32) -> String {
    match hwnd {
        0 => "none".into(),
        TOP => "the window".into(),
        A => "A".into(),
        B => "B".into(),
        other => format!("{other:#x}"),
    }
}

/// The probe's program: its windows' procedure prints what `logged`
/// prints there, and its WM_GETMINMAXINFO answers as its `mode` says
/// (user940.c: 0 DefWindowProc's, 1 ptMinTrackSize 300 x 250, 2
/// ptMaxSize 500 x 400 at 50,60, 3 ptMaxPosition 10,20, 4
/// ptMaxTrackSize 300 x 200, 5 ptMinTrackSize 1200 x 900, 6 ptMaxSize
/// 2000 x 1500 at -30,-40).
pub(super) struct Logged<'a> {
    pub ctx: &'a ApiContext,
    pub memory: Sparse,
    pub lines: Vec<String>,
    pub mode: u32,
    /// user940.c's `994` sections (#994): WM_NCLBUTTONDOWN,
    /// WM_SYSCOMMAND, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE, WM_MOVING, WM_MOVE,
    /// every WM_SIZING and the wheel printed too.
    pub all: bool,
    /// Its `edit_rects`: WM_SIZING's left edge snapped to 50s and bottom
    /// to 40s, WM_MOVING's top kept at 150 or below.
    pub edit_rects: bool,
    /// probe999.c's `outline` (#1011): at each message it prints there,
    /// the outline on the screen (`outline_shown`).
    pub outlines: Option<Vec<String>>,
}

/// The move/size loop's outline on the screen as probe999.c prints it:
/// "none", or "outline L T R B width W W W W", the box of the inverted
/// pixels and how wide its left, top, right and bottom bands are.
pub(super) fn outline_shown(ctx: &ApiContext) -> String {
    let shared = ctx.shared.borrow();
    let ink = &shared.gdi.ink;
    let Some(r) = ink.bounds() else { return "none".into() };
    let (mx, my) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let run = |x: i32, y: i32, dx: i32, dy: i32| (0..).take_while(|i| ink.has(x + i * dx, y + i * dy)).count();
    format!("outline {} {} {} {} width {} {} {} {}", r.left, r.top, r.right, r.bottom, run(r.left, my, 1, 0), run(mx, r.top, 0, 1), run(r.right - 1, my, -1, 0), run(mx, r.bottom - 1, 0, -1))
}

impl GuestMemory for Logged<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn has_host(&self) -> bool {
        true
    }
    fn pump(&mut self, _block: bool) {
        panic!("waited for input that will not come");
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROC);
        let ctx = self.ctx;
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        let me = who(hwnd);
        let capture = || who(ctx.shared.borrow().gui.capture);
        let ints = |memory: &mut Sparse, n: usize| -> Vec<i32> { (0..n as u32).map(|i| memory.read_u32(lparam + 4 * i).unwrap_or(0) as i32).collect() };
        let rect = |memory: &mut Sparse| -> Rect { crate::win32::gdi::read_rect(memory, lparam).unwrap_or_default() };
        let shown = |r: Rect| format!("{} {} {} {}", r.left, r.top, r.right, r.bottom);
        if hwnd == TOP && self.outlines.is_some() {
            let name = match msg {
                WM_ENTERSIZEMOVE => Some("WM_ENTERSIZEMOVE".to_string()),
                WM_CAPTURECHANGED => Some("WM_CAPTURECHANGED".to_string()),
                WM_WINDOWPOSCHANGING if self.memory.read_u32(lparam + 24).unwrap_or(0) & 0x3 != 0x3 => Some("WM_WINDOWPOSCHANGING".to_string()),
                WM_MOVING => Some(format!("WM_MOVING {}", shown(rect(&mut self.memory)))),
                WM_SIZING => Some(format!("WM_SIZING {}", shown(rect(&mut self.memory)))),
                _ => None,
            };
            if let Some(name) = name {
                let line = format!("{name}: {}", outline_shown(ctx));
                self.outlines.as_mut().unwrap().push(line);
            }
        }
        match msg {
            WM_NCLBUTTONDOWN if self.all => self.lines.push(format!("{me}: WM_NCLBUTTONDOWN hit {wparam}, GetCapture {}", capture())),
            WM_SYSCOMMAND if self.all => self.lines.push(format!("{me}: WM_SYSCOMMAND {:04x}, GetCapture {}", wparam & 0xFFF0, capture())),
            WM_ENTERSIZEMOVE if self.all => self.lines.push(format!("{me}: WM_ENTERSIZEMOVE, GetCapture {}", capture())),
            WM_EXITSIZEMOVE if self.all => self.lines.push(format!("{me}: WM_EXITSIZEMOVE, GetCapture {}", capture())),
            WM_MOVE if self.all => self.lines.push(format!("{me}: WM_MOVE {},{}", lo(lparam), hi(lparam))),
            WM_MOUSEWHEEL if self.all => self.lines.push(format!("{me}: WM_MOUSEWHEEL {}, GetCapture {}", (wparam >> 16) as i16, capture())),
            WM_SIZING if self.all => {
                let mut r = rect(&mut self.memory);
                self.lines.push(format!("{me}: WM_SIZING edge {wparam}, {}", shown(r)));
                if self.edit_rects && hwnd == TOP {
                    r.left = r.left / 50 * 50;
                    r.bottom = r.bottom / 40 * 40;
                    let _ = crate::win32::gdi::write_rect(&mut self.memory, lparam, r);
                    self.lines.push(format!("changed to {}", shown(r)));
                    return Some(1);
                }
            }
            WM_MOVING if self.all => {
                let r = rect(&mut self.memory);
                self.lines.push(format!("{me}: WM_MOVING, {}", shown(r)));
                if self.edit_rects && hwnd == TOP && r.top < 150 {
                    let r = r.offset(0, 150 - r.top);
                    let _ = crate::win32::gdi::write_rect(&mut self.memory, lparam, r);
                    self.lines.push(format!("changed to {}", shown(r)));
                    return Some(1);
                }
            }
            WM_CAPTURECHANGED => self.lines.push(format!("{me}: WM_CAPTURECHANGED, lParam {}, GetCapture {}", who(lparam), capture())),
            WM_CANCELMODE => self.lines.push(format!("{me}: WM_CANCELMODE")),
            0x0211 => self.lines.push(format!("{me}: WM_ENTERMENULOOP {wparam}, GetCapture {}", capture())),
            0x0212 => self.lines.push(format!("{me}: WM_EXITMENULOOP {wparam}, GetCapture {}", capture())),
            0x0117 => self.lines.push(format!("{me}: WM_INITMENUPOPUP, GetCapture {}", capture())),
            0x0121 => {
                self.lines.push(format!("{me}: WM_ENTERIDLE {wparam}, GetCapture {}; EndMenu", capture()));
                crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", ImportName::named("EndMenu"), &[], 0);
                return Some(0);
            }
            WM_VSCROLL => self.lines.push(format!("{me}: WM_VSCROLL {} from {}, GetCapture {}", wparam & 0xFFFF, if lparam != 0 { "the control" } else { "its bar" }, capture())),
            WM_GETMINMAXINFO => {
                let m = ints(&mut self.memory, 10);
                self.lines.push(format!("{me}: WM_GETMINMAXINFO given max {} x {} at {},{}, track {} x {} to {} x {}", m[2], m[3], m[4], m[5], m[6], m[7], m[8], m[9]));
                if hwnd == TOP && self.mode != 0 {
                    let mut m = m;
                    match self.mode {
                        1 => (m[6], m[7]) = (300, 250),
                        2 => (m[2], m[3], m[4], m[5]) = (500, 400, 50, 60),
                        3 => (m[4], m[5]) = (10, 20),
                        4 => (m[8], m[9]) = (300, 200),
                        5 => (m[6], m[7]) = (1200, 900),
                        _ => (m[2], m[3], m[4], m[5]) = (2000, 1500, -30, -40),
                    }
                    let bytes: Vec<u8> = m.iter().flat_map(|v| v.to_le_bytes()).collect();
                    self.memory.write_bytes(lparam, &bytes);
                    return Some(0);
                }
            }
            WM_WINDOWPOSCHANGING => {
                let p = ints(&mut self.memory, 7);
                let told = p[6] as u32 & 0x3 != 0x3;
                if told {
                    self.lines.push(format!("{me}: WM_WINDOWPOSCHANGING {},{} {} x {} flags {:04x}", p[2], p[3], p[4], p[5], p[6]));
                }
                let result = def_window_proc(ctx, self, hwnd, msg, wparam, lparam);
                if told {
                    let p = ints(&mut self.memory, 7);
                    self.lines.push(format!("{me}: after DefWindowProc {},{} {} x {}", p[2], p[3], p[4], p[5]));
                }
                return Some(result);
            }
            WM_SIZE => self.lines.push(format!("{me}: WM_SIZE {wparam}: {} x {}", lparam & 0xFFFF, lparam >> 16)),
            // (#953: CREATESTRUCT's style and ex style, and the window's.)
            WM_NCCREATE => {
                let mut given = |at: u32| self.memory.read_u32(lparam + at).unwrap_or(0);
                let (style, ex_style) = (given(32), given(44));
                let (now, now_ex) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), |w| (full_style(w), w.ex_style));
                self.lines.push(format!("WM_NCCREATE: given {style:08x} ex {ex_style:08x}, the window's {now:08x} ex {now_ex:08x}"));
            }
            _ => {}
        }
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

/// The probe's windows: a top-level one at 100,100, 400 x 300 of
/// `style`, and A and B, children 100 x 100 of its client area.
pub(super) fn context(style: u32) -> ApiContext {
    const SCROLLBAR_PROC: u32 = 0x7F00_0100;
    let procs = [(SCROLLBAR_PROC, "OTW_ScrollBarProc")];
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ensure_builtin_classes(&ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.gui.windows.push(GuestWindow { hwnd: TOP, class: "Logged".into(), style, visible: true, wndproc: PROC, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
        for (hwnd, x) in [(A, 10), (B, 150)] {
            shared.gui.windows.push(GuestWindow { hwnd, class: "Logged".into(), style: WS_CHILD, visible: true, parent: TOP, wndproc: PROC, x, y: 10, width: 100, height: 100, ..Default::default() });
        }
        shared.gui.active_hwnd = TOP;
    }
    ctx
}

pub(super) fn program(ctx: &ApiContext) -> Logged<'_> {
    Logged { ctx, memory: Sparse::new(4), lines: Vec::new(), mode: 0, all: false, edit_rects: false, outlines: None }
}

pub(super) fn call(program: &mut Logged<'_>, name: &'static str, args: &[u32]) -> u32 {
    let ctx = program.ctx;
    crate::win32::dispatch_with_memory(ctx, program, "USER32.dll", ImportName::named(name), args, 0).map_or(0, |o| o.value)
}

/// The lines Windows printed after `heading` (a line of the section, its
/// own indentation and all) up to the next line indented as little.
pub(super) fn windows_after(heading: &str) -> Vec<String> {
    let depth = heading.len() - heading.trim_start().len();
    let mut lines = ORACLE.lines().skip_while(|line| *line != heading);
    assert!(lines.next().is_some(), "no {heading:?}");
    lines.take_while(|line| line.len() - line.trim_start().len() > depth).map(|line| line.trim().to_string()).collect()
}

/// SetCapture tells the window that had the mouse, once the capture has
/// moved, with the new one in lParam; the same window too, taking it
/// again; SetCapture(0) is ReleaseCapture. (The probe's printf took
/// GetCapture before SetCapture(0) and ReleaseCapture: MSVC's arguments
/// go right to left.)
#[test]
fn set_capture_tells_the_window_that_had_the_mouse() {
    let ctx = context(0x00CF_0000);
    let mut program = program(&ctx);
    for (heading, target) in [("  SetCapture(A):", A), ("  SetCapture(B):", B), ("  SetCapture(B) again:", B), ("  SetCapture(the window):", TOP)] {
        program.lines.clear();
        let previous = call(&mut program, "SetCapture", &[target]);
        program.lines.push(format!("returned {}", who(previous)));
        assert_eq!(program.lines, windows_after(heading), "{heading}");
    }
    program.lines.clear();
    let before = who(ctx.shared.borrow().gui.capture);
    let previous = call(&mut program, "SetCapture", &[0]);
    program.lines.push(format!("returned {}, GetCapture {before}", who(previous)));
    assert_eq!(program.lines, windows_after("  SetCapture(0):"));
    for heading in ["  ReleaseCapture:", "  ReleaseCapture with no capture:"] {
        program.lines.clear();
        let before = who(ctx.shared.borrow().gui.capture);
        let released = call(&mut program, "ReleaseCapture", &[]);
        program.lines.push(if heading == "  ReleaseCapture:" { format!("returned {released}, GetCapture {before}") } else { format!("returned {released}") });
        assert_eq!(program.lines, windows_after(heading), "{heading}");
    }
}

/// A hidden window keeps the mouse; a disabled one is told
/// WM_CANCELMODE, and DefWindowProc lets it go.
#[test]
fn a_disabled_window_lets_the_capture_go() {
    let ctx = context(0x00CF_0000);
    let mut program = program(&ctx);
    call(&mut program, "SetCapture", &[A]);
    program.lines.clear();
    call(&mut program, "ShowWindow", &[A, 0]);
    let now = who(call(&mut program, "GetCapture", &[]));
    program.lines.push(format!("GetCapture {now}"));
    assert_eq!(program.lines, windows_after("  (SetCapture(A)) ShowWindow(A, SW_HIDE):"));
    call(&mut program, "ShowWindow", &[A, 5]);
    program.lines.clear();
    call(&mut program, "EnableWindow", &[A, 0]);
    let now = who(call(&mut program, "GetCapture", &[]));
    program.lines.push(format!("GetCapture {now}"));
    assert_eq!(program.lines, windows_after("  EnableWindow(A, FALSE):"));
}

/// A popup menu's owner has the mouse while the menu is up: the window
/// that had it hears so (lParam the owner, the owner itself too), and
/// the owner hears it lost it as the menu closes, before
/// WM_EXITMENULOOP. (EndMenu at the first WM_ENTERIDLE, as the probe.)
#[test]
fn a_popup_menus_owner_has_the_mouse_while_it_is_up() {
    let ctx = context(0x00CF_0000);
    let mut program = program(&ctx);
    let menu = call(&mut program, "CreatePopupMenu", &[]);
    for (id, text) in [(1, "One"), (2, "Two")] {
        program.memory.write_bytes(TEXT, format!("{text}\0").as_bytes());
        call(&mut program, "AppendMenuA", &[menu, 0, id, TEXT]);
    }
    // (WM_ENTERMENULOOP, WM_INITMENUPOPUP and WM_EXITMENULOOP too where
    // OTW sends them as Windows does.)
    let kept = |lines: &[String]| -> Vec<String> { lines.iter().filter(|line| line.contains("WM_CAPTURECHANGED") || line.starts_with("gave")).cloned().collect() };
    for (heading, held, owner) in [
        ("  (SetCapture(A)) TrackPopupMenu(owner the window), EndMenu at its first WM_ENTERIDLE:", A, TOP),
        ("  (SetCapture(A)) TrackPopupMenu(owner A):", A, A),
        ("  (no capture) TrackPopupMenu(owner the window):", 0, TOP),
    ] {
        call(&mut program, "SetCapture", &[held]);
        program.lines.clear();
        // TPM_RETURNCMD | TPM_NOANIMATION.
        let command = call(&mut program, "TrackPopupMenu", &[menu, 0x100 | 0x4000, 300, 300, 0, owner, 0]);
        program.lines.push(format!("gave {command}, GetCapture {}", who(ctx.shared.borrow().gui.capture)));
        assert_eq!(kept(&program.lines), kept(&windows_after(heading)), "{heading}");
    }
}

/// A window's own scroll bar pressed: the window has the mouse while
/// the bar is held and lets it go before SB_ENDSCROLL; a scroll bar
/// control holds it itself.
#[test]
fn a_held_scroll_bar_has_the_mouse() {
    let ctx = context(0x00CF_0000 | WS_VSCROLL);
    ctx.shared.borrow_mut().gui.window_mut(TOP).unwrap().scroll[1] = (0, 100, 0, 0);
    let mut program = program(&ctx);
    // The press on the bar's down arrow, held, let go: its release is
    // already there.
    let (x, y) = {
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(TOP).unwrap();
        let (column, _, _) = rtl::scroll_bar_rects(window, scroll_style(window));
        let (wx, wy) = window_screen_origin(&shared.gui, TOP);
        let column = column.unwrap().offset(wx, wy);
        ((column.left + column.right) / 2, column.bottom - 3)
    };
    ctx.shared.borrow_mut().gui.keys[0x01] = 0x80;
    ctx.shared.borrow_mut().gui.push_input(RawInput::Button { x, y, button: 0, down: false });
    def_window_proc(&ctx, &mut program, TOP, WM_NCLBUTTONDOWN, HTVSCROLL as u32, make_long(x, y));
    let windows: Vec<String> = windows_after("  (no capture) typed: a press on the bar's down arrow at 483,384, held, let go:").into_iter().filter(|line| line.contains("WM_VSCROLL") || line.contains("WM_CAPTURECHANGED")).collect();
    assert_eq!(program.lines, windows);
    // The control: its parent hears SB_LINEDOWN with the bar holding the
    // mouse, and SB_ENDSCROLL with nothing holding it.
    let bar = create_window(&ctx, &mut program, CreateParams { class: "ScrollBar".into(), style: WS_CHILD | WS_VISIBLE | 1, x: 300, y: 120, width: 20, height: 120, parent: TOP, menu: 7, ..Default::default() });
    ctx.shared.borrow_mut().gui.window_mut(bar).unwrap().scroll[0] = (0, 100, 0, 0);
    program.lines.clear();
    send(&ctx, &mut program, bar, WM_LBUTTONDOWN, 1, make_long(10, 115));
    let control = |line: &String| line.replace(&format!("{bar:#x}"), "a ScrollBar window");
    let windows: Vec<String> = windows_after("  (no capture) typed: a press on a scroll bar control's down arrow at 418,366, held, let go:").into_iter().filter(|line| line.contains("WM_VSCROLL")).collect();
    assert_eq!(program.lines.iter().map(control).collect::<Vec<_>>(), windows);
}

/// The move/size loop: GetCapture says no window has the mouse while it
/// runs, yet the window is told WM_CAPTURECHANGED (lParam 0) as it ends
/// (a caption dragged: once before it starts too); from the keyboard it
/// does not start while another window has the mouse.
#[test]
fn the_move_size_loop_tells_the_window_it_lost_the_mouse() {
    let ctx = context(0x00CF_0000);
    let mut program = program(&ctx);
    let captured = |lines: &[String]| -> Vec<String> { lines.iter().filter(|line| line.starts_with("the window: WM_CAPTURECHANGED")).cloned().collect() };
    // The caption pressed at 300,110, moved to 320,130, let go.
    ctx.shared.borrow_mut().gui.keys[0x01] = 0x80;
    for event in [RawInput::Move { x: 310, y: 120 }, RawInput::Move { x: 320, y: 130 }, RawInput::Button { x: 320, y: 130, button: 0, down: false }] {
        ctx.shared.borrow_mut().gui.push_input(event);
    }
    move_size_loop(&ctx, &mut program, TOP, HTCAPTION, 300, 110);
    let windows = windows_after("  (no capture) typed: a press on the window's caption at 300,110, moved to 320,130, let go:");
    assert_eq!(captured(&program.lines), captured(&windows));
    assert_eq!(ctx.shared.borrow().gui.window(TOP).map(|w| (w.x, w.y)), Some((120, 120)), "{windows:?}");
    // The left edge dragged.
    program.lines.clear();
    ctx.shared.borrow_mut().gui.keys[0x01] = 0x80;
    for event in [RawInput::Move { x: 160, y: 250 }, RawInput::Button { x: 160, y: 250, button: 0, down: false }] {
        ctx.shared.borrow_mut().gui.push_input(event);
    }
    move_size_loop(&ctx, &mut program, TOP, HTLEFT, 122, 250);
    assert_eq!(captured(&program.lines), ["the window: WM_CAPTURECHANGED, lParam none, GetCapture none"]);
    // SC_MOVE from the keyboard with A holding the mouse: nothing moves,
    // and A keeps it.
    let before = ctx.shared.borrow().gui.window(TOP).map(|w| (w.x, w.y));
    call(&mut program, "SetCapture", &[A]);
    program.lines.clear();
    for vk in [0x27, 0x0D] {
        for down in [true, false] {
            ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
        }
    }
    send(&ctx, &mut program, TOP, WM_SYSCOMMAND, 0xF010, 0);
    ctx.shared.borrow_mut().gui.input.clear();
    assert_eq!(ctx.shared.borrow().gui.window(TOP).map(|w| (w.x, w.y)), before);
    assert_eq!(ctx.shared.borrow().gui.capture, A);
    assert!(windows_after("  (SetCapture(A)) WM_SYSCOMMAND SC_MOVE sent to the window, then typed: Right, Enter:").iter().any(|line| line.contains("then: window 100 100 500 400") && line.ends_with("GetCapture A")));
    assert!(program.lines.iter().all(|line| !line.contains("WM_CAPTURECHANGED")), "{:?}", program.lines);
}

/// #953: the styles CreateWindowEx adds, as user940.c's "the styles"
/// lines say for each style and ex style it made a window with: what
/// WM_NCCREATE's CREATESTRUCT says and the window has then, what it has
/// once made, and what SetWindowLong(GWL_STYLE, then GWL_EXSTYLE) of
/// what it was made with leaves. (Not its client area: the frame's own
/// tests replay that, frame_tests.rs.)
#[test]
fn create_window_adds_styles_as_windows_does() {
    let ctx = context(0x00CF_0000);
    ctx.shared.borrow_mut().gui.classes.push(crate::win32::GuestClass { name: "Logged".into(), wndproc: PROC, ..Default::default() });
    let mut program = program(&ctx);
    let names = |text: &str| -> u32 {
        text.split(" | ").map(|name| match name.trim() {
            "0" => 0,
            "WS_BORDER" => WS_BORDER,
            "WS_DLGFRAME" => WS_DLGFRAME,
            "WS_CAPTION" => WS_CAPTION,
            "WS_THICKFRAME" => WS_THICKFRAME,
            "WS_SYSMENU" => 0x0008_0000,
            "WS_MINIMIZEBOX" => 0x0002_0000,
            "WS_CLIPCHILDREN" => 0x0200_0000,
            "WS_VSCROLL" => WS_VSCROLL,
            "WS_OVERLAPPEDWINDOW" => 0x00CF_0000,
            "WS_POPUP" => WS_POPUP,
            "WS_CHILD" => WS_CHILD,
            "WS_EX_DLGMODALFRAME" => WS_EX_DLGMODALFRAME,
            "WS_EX_TOOLWINDOW" => 0x80,
            "WS_EX_CLIENTEDGE" => WS_EX_CLIENTEDGE,
            "WS_EX_STATICEDGE" => 0x0002_0000,
            "WS_EX_WINDOWEDGE" => WS_EX_WINDOWEDGE,
            "WS_EX_APPWINDOW" => 0x0004_0000,
            other => panic!("{other}"),
        }).fold(0, |all, bit| all | bit)
    };
    let mut lines = ORACLE.lines().skip_while(|line| !line.starts_with("the styles CreateWindowEx adds")).skip(1).take_while(|line| line.starts_with(' ')).peekable();
    let mut checked = 0;
    while let Some(heading) = lines.next() {
        let (style, ex_style) = heading.trim().trim_end_matches(':').rsplit_once(", ").unwrap();
        let (style, ex_style) = (names(style), names(ex_style));
        let windows: Vec<&str> = std::iter::from_fn(|| lines.next_if(|line| line.starts_with("   "))).collect();
        program.lines.clear();
        let params = CreateParams { class: "Logged".into(), style, ex_style, x: 50, y: 50, width: 200, height: 150, parent: if style & WS_CHILD != 0 { TOP } else { 0 }, ..Default::default() };
        let hwnd = create_window(&ctx, &mut program, params);
        let made = ctx.shared.borrow().gui.window(hwnd).map(|w| (full_style(w), w.ex_style)).unwrap();
        call(&mut program, "SetWindowLongA", &[hwnd, (-16i32) as u32, style]);
        call(&mut program, "SetWindowLongA", &[hwnd, (-20i32) as u32, ex_style]);
        let set = ctx.shared.borrow().gui.window(hwnd).map(|w| (full_style(w), w.ex_style)).unwrap();
        let nccreate = windows.iter().find(|line| line.trim().starts_with("WM_NCCREATE")).unwrap().trim();
        assert_eq!(program.lines.iter().find(|line| line.starts_with("WM_NCCREATE")).map(String::as_str), Some(nccreate), "{heading}");
        let made_line = windows.iter().find(|line| line.trim().starts_with("made: ")).unwrap().trim();
        assert!(made_line.starts_with(&format!("made: {:08x} ex {:08x},", made.0, made.1)), "{heading}: {made_line}");
        let set_line = windows.iter().find(|line| line.trim().starts_with("SetWindowLong: ")).unwrap().trim();
        assert_eq!(set_line, format!("SetWindowLong: {:08x} ex {:08x}", set.0, set.1), "{heading}");
        destroy_window(&ctx, &mut program, hwnd);
        checked += 1;
    }
    assert_eq!(checked, 58);
}

/// The window's place and size.
fn placed(ctx: &ApiContext, hwnd: u32) -> (i32, i32, i32, i32) {
    ctx.shared.borrow().gui.window(hwnd).map(|w| (w.x, w.y, w.width, w.height)).unwrap()
}

/// #954: the sizing drag asks WM_GETMINMAXINFO once, before the window
/// moves, and holds the dragged edge so the window stays between its
/// track sizes, the far edge where it was: user940.c's left edge dragged
/// from 102 to 350 of a window 100..500 goes to 348, and stops at 200
/// for a window whose ptMinTrackSize is 300 x 250; the bottom right
/// corner dragged to 150,150 is held at 300 x 250 then.
#[test]
fn the_sizing_drag_holds_the_window_between_its_track_sizes() {
    let lines = |heading: &str| windows_after(heading);
    for (mode, heading) in [(0, " mode 0 (DefWindowProc's):"), (1, " mode 1 (ptMinTrackSize 300 x 250):")] {
        let windows = ORACLE.lines().skip_while(|line| *line != heading).nth(1).unwrap();
        assert!(windows.contains("a press on the left edge"), "{windows}");
        let ctx = context(0x00CF_0000);
        let mut program = program(&ctx);
        program.mode = mode;
        let least = ctx.shared.borrow().gui.window(TOP).map(least_size_of).unwrap();
        ctx.shared.borrow_mut().gui.keys[0x01] = 0x80;
        for event in [RawInput::Move { x: 150, y: 250 }, RawInput::Move { x: 250, y: 250 }, RawInput::Move { x: 350, y: 250 }, RawInput::Button { x: 350, y: 250, button: 0, down: false }] {
            ctx.shared.borrow_mut().gui.push_input(event);
        }
        move_size_loop(&ctx, &mut program, TOP, HTLEFT, 102, 250);
        // WM_GETMINMAXINFO first, before any placement.
        assert!(program.lines[0].starts_with("the window: WM_GETMINMAXINFO"), "{:?}", program.lines);
        // (Mode 0: 152 wide, more than the least.)
        let width = if mode == 0 { 152.max(least.0) } else { 300 };
        assert_eq!(placed(&ctx, TOP), (500 - width, 100, width, 300), "mode {mode}");
        let windows = lines(&format!("{heading}"));
        assert!(windows.iter().any(|line| line == &format!("then: window {} 100 500 400, zoomed 0, placement show 1 max at -1,-1, normal {} 100 500 400, GetCapture none", if mode == 0 { 348 } else { 200 }, if mode == 0 { 348 } else { 200 })));
        if mode == 1 {
            // The bottom right corner of a window 400 x 300 at 100,100
            // dragged to 150,150.
            set_window_pos(&ctx, &mut program, TOP, 0, 100, 100, 400, 300, 0x4 | 0x10);
            ctx.shared.borrow_mut().gui.keys[0x01] = 0x80;
            for event in [RawInput::Move { x: 300, y: 300 }, RawInput::Move { x: 150, y: 150 }, RawInput::Button { x: 150, y: 150, button: 0, down: false }] {
                ctx.shared.borrow_mut().gui.push_input(event);
            }
            move_size_loop(&ctx, &mut program, TOP, HTBOTTOMRIGHT, 497, 397);
            assert_eq!(placed(&ctx, TOP), (100, 100, 300, 250));
        }
    }
}

/// #954: the keyboard's Size asks WM_GETMINMAXINFO too; Left picks the
/// left edge, and Right moves it no further than the window's least
/// width allows (Windows: 364 of 500, 136 wide; 200 with a
/// ptMinTrackSize of 300).
#[test]
fn the_keyboards_size_picks_an_edge_and_holds_the_window() {
    for mode in [0, 1] {
        let ctx = context(0x00CF_0000);
        let mut program = program(&ctx);
        program.mode = mode;
        let least = ctx.shared.borrow().gui.window(TOP).map(least_size_of).unwrap();
        for vk in std::iter::once(0x25).chain(std::iter::repeat(0x27).take(40)).chain(std::iter::once(0x0D)) {
            for down in [true, false] {
                ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
            }
        }
        send(&ctx, &mut program, TOP, WM_SYSCOMMAND, 0xF000, 0);
        assert!(program.lines[0].starts_with("the window: WM_GETMINMAXINFO"), "{:?}", program.lines);
        let width = if mode == 0 { least.0 } else { 300 };
        assert_eq!(placed(&ctx, TOP), (500 - width, 100, width, 300), "mode {mode}");
    }
}

/// #954: maximizing asks WM_GETMINMAXINFO (a WS_POPUP window too) and
/// places the window at the ptMaxPosition and ptMaxSize it left, held at
/// WM_WINDOWPOSCHANGING as any placement; a window that is not WS_POPUP
/// and then is as large as the screen from its corner or above fills the work area with its frame outside
/// it (Windows: -8,-8 to 1032,728 over a work area 1024 x 720), whatever
/// its WM_WINDOWPOSCHANGING left; a WS_POPUP one takes the screen.
#[test]
fn maximizing_asks_the_window_where_and_how_large() {
    const OVERLAPPED: u32 = 0x00CF_0000;
    for (style, mode, sees) in [
        (OVERLAPPED, 0, None),
        (OVERLAPPED, 2, Some((50, 60, 500, 400))),
        (OVERLAPPED, 4, Some((-1, -1, 300, 200))),
        (OVERLAPPED, 5, None),
        (OVERLAPPED, 6, None),
        (WS_POPUP, 0, Some((0, 0, 1024, 768))),
        (WS_POPUP, 2, Some((50, 60, 500, 400))),
        (WS_POPUP, 4, Some((0, 0, 1024, 768))),
    ] {
        let ctx = context(style);
        let mut program = program(&ctx);
        program.mode = mode;
        let frame = frame_width(style, 0);
        ctx.shared.borrow_mut().gui.window_mut(TOP).unwrap().wndproc = PROC;
        crate::win32::dispatch_with_memory(&ctx, &mut program, "USER32.dll", ImportName::named("ShowWindow"), &[TOP, 3], 0);
        assert!(program.lines.first().is_some_and(|line| line.starts_with("the window: WM_GETMINMAXINFO")), "{style:x} mode {mode}: {:?}", program.lines);
        let expected = match sees {
            None => (-frame, -frame, 1024 + 2 * frame, 768 - TASKBAR_HEIGHT + 2 * frame),
            Some((-1, -1, w, h)) => (-frame, -frame, w, h),
            Some(rect) => rect,
        };
        assert_eq!(placed(&ctx, TOP), expected, "{style:x} mode {mode}: {:?}", program.lines);
        assert!(ctx.shared.borrow().gui.window(TOP).unwrap().maximized);
    }
    // Mode 3 (ptMaxPosition 10,20): where it says, not over the screen.
    let ctx = context(OVERLAPPED);
    let mut program = program(&ctx);
    program.mode = 3;
    let frame = frame_width(OVERLAPPED, 0);
    crate::win32::dispatch_with_memory(&ctx, &mut program, "USER32.dll", ImportName::named("ShowWindow"), &[TOP, 3], 0);
    assert_eq!(placed(&ctx, TOP), (10, 20, 1024 + 2 * frame, 768 + 2 * frame));
    assert!(windows_after(" WS_OVERLAPPEDWINDOW, mode 3 (ptMaxPosition 10,20): ShowWindow SW_MAXIMIZE").iter().any(|line| line.starts_with("then: window 10 20 1050 804")));
}
