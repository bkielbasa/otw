//! Tests of window placement, the menu bar's wrapping and the sizes windows are held to.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::activation_tests::order_program;
use super::minimize_tests::FRAME_WINDOW;

/// A program's memory whose window procedure (at [`PROGRAM_PROC`])
/// notes every message it is sent and answers 0.
#[derive(Default)]
pub(super) struct Program {
    pub(super) memory: Option<crate::win32::nt6::testing::Sparse>,
    pub(super) sent: Vec<(u32, u32, u32, u32)>,
}

pub(super) const PROGRAM_PROC: u32 = 0x40_9000;

impl Program {
    pub(super) fn memory(&mut self) -> &mut crate::win32::nt6::testing::Sparse {
        self.memory.get_or_insert_with(|| crate::win32::nt6::testing::Sparse::new(4))
    }
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory().read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory().write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory().write_u32(va, value)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROGRAM_PROC);
        self.sent.push((args[0], args[1], args[2], args[3]));
        // A point is in the client area, as DefWindowProc answers for
        // a window with no frame.
        Some(if args[1] == WM_NCHITTEST { HTCLIENT as u32 } else { 0 })
    }
}

/// A program whose window procedure hands every message to
/// DefWindowProc, recording each with whether the window was minimized
/// and maximized then and, for WM_WINDOWPOSCHANGED, the SWP flags.
pub(super) struct DefProgram<'a> {
    pub(super) ctx: &'a ApiContext,
    pub(super) memory: crate::win32::nt6::testing::Sparse,
    pub(super) sent: Vec<(u32, u32, u32, (bool, bool), u32)>,
    /// The thread calling (0: any).
    pub(super) thread: u32,
}

impl GuestMemory for DefProgram<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROGRAM_PROC);
        assert!(self.thread == 0 || self.ctx.shared.borrow().gui.window(args[0]).is_none_or(|w| w.thread == self.thread), "{:#x} runs on its own thread", args[1]);
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        let state = self.ctx.shared.borrow().gui.window(hwnd).map_or((false, false), |w| (w.minimized, w.maximized));
        let flags = if msg == WM_WINDOWPOSCHANGED {
            crate::win32::x64::View::new(&mut self.memory, &crate::win32::x64::WINDOWPOS, lparam).get32(&mut self.memory, 6)
        } else {
            0
        };
        self.sent.push((hwnd, msg, wparam, state, flags));
        let ctx = self.ctx;
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

/// A program whose window procedure hands every message to
/// DefWindowProc, recording WM_WINDOWPOSCHANGING's and
/// WM_WINDOWPOSCHANGED's WINDOWPOS (x, y, cx, cy, flags) and WM_MOVE.
struct PosProgram<'a> {
    ctx: &'a ApiContext,
    memory: crate::win32::nt6::testing::Sparse,
    seen: Vec<(u32, (i32, i32, i32, i32), u32)>,
}

impl GuestMemory for PosProgram<'_> {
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
        if matches!(msg, WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED) {
            let view = crate::win32::x64::View::new(&mut self.memory, &crate::win32::x64::WINDOWPOS, lparam);
            let mut field = |index: usize| view.get32(&mut self.memory, index);
            let rect = (field(2) as i32, field(3) as i32, field(4) as i32, field(5) as i32);
            self.seen.push((msg, rect, field(6)));
        } else if msg == WM_MOVE {
            self.seen.push((msg, (lo(lparam), hi(lparam), 0, 0), 0));
        }
        let ctx = self.ctx;
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

/// A parent 0x10 at 100,100 with no frame and its child 0x20 at
/// 10,10, 80 x 24 (`visible` or hidden), and the program.
fn pos_program(ctx: &ApiContext, visible: bool) -> PosProgram<'_> {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "MirrorMore".into(), style: WS_POPUP, wndproc: PROGRAM_PROC, visible: true, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
    shared.gui.windows.push(GuestWindow { hwnd: 0x20, class: "MirrorCtl".into(), style: WS_CHILD, parent: 0x10, wndproc: PROGRAM_PROC, visible, x: 10, y: 10, width: 80, height: 24, ..Default::default() });
    PosProgram { ctx, memory: crate::win32::nt6::testing::Sparse::new(4), seen: Vec::new() }
}

/// #844 (Windows Server 2022 and 2025, the MIRROR guest's run
/// 50324295889): WM_WINDOWPOSCHANGING always comes and says what
/// SetWindowPos was given, its x, y, size and flags as they were;
/// WM_WINDOWPOSCHANGED comes when something changed, with the
/// rectangle and SWP_NOSIZE or SWP_NOMOVE for what did not, and
/// SWP_NOCLIENTSIZE (0x800) or SWP_NOCLIENTMOVE (0x1000) with them.
#[test]
fn set_window_pos_says_what_it_was_given_and_then_what_changed() {
    let ctx = ApiContext::default();
    let mut program = pos_program(&ctx, true);
    let placed = |program: &mut PosProgram<'_>, x: i32, y: i32, cx: i32, cy: i32, flags: u32| {
        program.seen.clear();
        set_window_pos(&ctx, program, 0x20, 0, x, y, cx, cy, flags);
        program.seen.clone()
    };
    // SWP_NOSIZE | SWP_NOZORDER to where it is: nothing changed.
    assert_eq!(placed(&mut program, 10, 10, 0, 0, 0x5), [(WM_WINDOWPOSCHANGING, (10, 10, 0, 0), 0x5)]);
    // Moved alone.
    assert_eq!(
        placed(&mut program, 12, 10, 80, 24, 0x4),
        [(WM_WINDOWPOSCHANGING, (12, 10, 80, 24), 0x4), (WM_WINDOWPOSCHANGED, (12, 10, 80, 24), 0x805), (WM_MOVE, (12, 10, 0, 0), 0)]
    );
    // Sized alone.
    let sized = placed(&mut program, 12, 10, 90, 24, 0x4);
    assert_eq!(sized[..2], [(WM_WINDOWPOSCHANGING, (12, 10, 90, 24), 0x4), (WM_WINDOWPOSCHANGED, (12, 10, 90, 24), 0x1006)]);
    // Nothing asked: WM_WINDOWPOSCHANGING alone, zeros.
    assert_eq!(placed(&mut program, 0, 0, 0, 0, 0x7), [(WM_WINDOWPOSCHANGING, (0, 0, 0, 0), 0x7)]);
    // SWP_FRAMECHANGED with it.
    assert_eq!(placed(&mut program, 0, 0, 0, 0, 0x27), [(WM_WINDOWPOSCHANGING, (0, 0, 0, 0), 0x27), (WM_WINDOWPOSCHANGED, (12, 10, 90, 24), 0x1827)]);
    // SWP_HIDEWINDOW: the one pair says it.
    assert_eq!(placed(&mut program, 0, 0, 0, 0, 0x97), [(WM_WINDOWPOSCHANGING, (0, 0, 0, 0), 0x97), (WM_WINDOWPOSCHANGED, (12, 10, 90, 24), 0x1897)]);
    assert!(!ctx.shared.borrow().gui.window(0x20).unwrap().visible);
}

/// #2899: with SWP_NOSENDCHANGING the window gets no
/// WM_WINDOWPOSCHANGING. A wxWidgets status bar answers that message with
/// the place it has; wxMaxima's stayed where the window was made.
#[test]
fn swp_nosendchanging_sends_no_changing_message() {
    let ctx = ApiContext::default();
    let mut program = pos_program(&ctx, true);
    set_window_pos(&ctx, &mut program, 0x20, 0, 12, 40, 90, 24, 0x714);
    let sent: Vec<u32> = program.seen.iter().map(|s| s.0).collect();
    assert_eq!(sent, [WM_WINDOWPOSCHANGED, WM_MOVE]);
    let shared = ctx.shared.borrow();
    let placed = shared.gui.window(0x20).unwrap();
    assert_eq!((placed.x, placed.y, placed.width, placed.height), (12, 40, 90, 24));
}

/// #844 (run 50324295889): ShowWindow of a child sends
/// WM_WINDOWPOSCHANGING with zeros and flags 0x57, then
/// WM_WINDOWPOSCHANGED with its rectangle and 0x1857 (hidden: 0x97
/// and 0x1897); a top-level window shown 0x43 and 0x1847. Shown or
/// hidden as it already is: nothing.
#[test]
fn show_window_sends_the_window_pos_messages() {
    let ctx = ApiContext::default();
    let mut program = pos_program(&ctx, false);
    let pos = |program: &PosProgram<'_>| program.seen.iter().filter(|m| m.0 != WM_MOVE).copied().collect::<Vec<_>>();
    show_window(&ctx, &mut program, 0x20, 5);
    assert_eq!(pos(&program), [(WM_WINDOWPOSCHANGING, (0, 0, 0, 0), 0x57), (WM_WINDOWPOSCHANGED, (10, 10, 80, 24), 0x1857)]);
    assert_eq!(program.seen.iter().position(|m| m.0 == WM_MOVE), None, "a child's first size and move came as it was made (#860)");
    program.seen.clear();
    show_window(&ctx, &mut program, 0x20, 5);
    assert_eq!(program.seen, [], "already shown");
    show_window(&ctx, &mut program, 0x20, 0);
    assert_eq!(program.seen, [(WM_WINDOWPOSCHANGING, (0, 0, 0, 0), 0x97), (WM_WINDOWPOSCHANGED, (10, 10, 80, 24), 0x1897)]);
    // A top-level window.
    ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().visible = false;
    program.seen.clear();
    show_window(&ctx, &mut program, 0x10, 5);
    // (#860: activated between them, it gets a second
    // WM_WINDOWPOSCHANGING, 0x0003.)
    assert_eq!(pos(&program), [(WM_WINDOWPOSCHANGING, (0, 0, 0, 0), 0x43), (WM_WINDOWPOSCHANGING, (0, 0, 0, 0), 0x3), (WM_WINDOWPOSCHANGED, (100, 100, 400, 300), 0x1000_1847)]);
    assert_eq!((show_flags(true, true, true), show_flags(true, false, false), show_flags(false, true, true), show_flags(false, false, false)), (0x57, 0x97, 0x43, 0x97));
    assert_eq!((show_flags(false, true, false), show_flags(false, false, true), show_flags(true, true, false), show_flags(true, false, true)), (0x53, 0x83, 0x57, 0x97), "SW_SHOWNA; the active window hidden");
    assert_eq!((changed_flags(0x4, true, false), changed_flags(0x4, false, true), changed_flags(0x27, false, false)), (0x805, 0x1006, 0x1827));
}

/// A program whose window procedure hands every message to
/// DefWindowProc and records the ones #860 is about: (window,
/// message, wParam's low word or WINDOWPOS's flags).
pub(super) struct OrderProgram<'a> {
    pub(super) ctx: &'a ApiContext,
    pub(super) memory: crate::win32::nt6::testing::Sparse,
    pub(super) seen: Vec<(u32, u32, u32)>,
}

impl GuestMemory for OrderProgram<'_> {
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
        match msg {
            WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED => {
                let view = crate::win32::x64::View::new(&mut self.memory, &crate::win32::x64::WINDOWPOS, lparam);
                let flags = view.get32(&mut self.memory, 6);
                self.seen.push((hwnd, msg, flags));
            }
            WM_SIZE | WM_MOVE | WM_SHOWWINDOW | WM_NCACTIVATE | WM_ACTIVATE | WM_DESTROY | WM_NCDESTROY | WM_PARENTNOTIFY | WM_SETFOCUS | WM_KILLFOCUS => self.seen.push((hwnd, msg, wparam & 0xFFFF)),
            _ => {}
        }
        let ctx = self.ctx;
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

/// A program whose window (0x20) has its own vertical scroll bar:
/// at each WM_VSCROLL it asks GetScrollInfo and records the code,
/// the message's position, the bar's nPos and its nTrackPos; with
/// `follows` it then sets the bar's position to the thumb's.
struct TrackProgram<'a> {
    ctx: &'a ApiContext,
    memory: crate::win32::nt6::testing::Sparse,
    seen: Vec<(u32, i32, i32, i32)>,
    follows: bool,
}

impl GuestMemory for TrackProgram<'_> {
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
        let ctx = self.ctx;
        if msg == WM_VSCROLL {
            // SCROLLINFO: cbSize 28, fMask SIF_ALL | SIF_TRACKPOS.
            let info = 0x9000;
            self.write_u32(info, 28);
            self.write_u32(info + 4, 0x17 | 0x10);
            let got = crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", &ImportName::ByName("GetScrollInfo".into()), &[hwnd, 1, info], 0).unwrap().value;
            assert_eq!(got, 1);
            let field = |program: &mut Self, at: u32| program.read_u32(info + at).unwrap() as i32;
            let (pos, track) = (field(self, 20), field(self, 24));
            self.seen.push((wparam & 0xFFFF, (wparam >> 16) as i16 as i32, pos, track));
            if self.follows && matches!(wparam & 0xFFFF, 4 | 5) {
                ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().scroll[1].2 = track;
            }
            return Some(0);
        }
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

/// #898 (Windows Server 2022 and 2025, windows-oracle run
/// 50468784227): while a window's scroll bar's thumb is dragged,
/// GetScrollInfo's nTrackPos is where the thumb is — what
/// SB_THUMBTRACK's high word says — and nPos stays what the window
/// last set: a list view dragged from 0 hears SB_THUMBTRACK 14 with
/// "the bar's pos 0, track pos 14", sets its position, then 27 with
/// "pos 14, track pos 27". With the thumb let go (SB_ENDSCROLL) and
/// at any other time nTrackPos is nPos.
#[test]
fn a_dragged_thumbs_place_is_get_scroll_infos_track_position() {
    const ORACLE: &str = include_str!("../testdata/wrap897-windows.txt");
    for line in [
        // (#926: the press, before the pointer moves.)
        "   [the left button goes down]\n   WM_VSCROLL code 5, the message's position 0; the bar's pos 0, track pos 0; after it pos 0, track pos 0, top index 0, origin 0,0\n",
        "   [the left button goes down]\n   WM_HSCROLL code 5, the message's position 0; the bar's pos 0, track pos 0;",
        "   WM_VSCROLL code 5, the message's position 14; the bar's pos 0, track pos 14; after it pos 14, track pos 14, top index 14, origin 0,0\n",
        "   WM_VSCROLL code 5, the message's position 27; the bar's pos 14, track pos 27; after it pos 27, track pos 27, top index 27, origin 0,0\n",
        "   WM_VSCROLL code 4, the message's position 27; the bar's pos 27, track pos 27; after it pos 27, track pos 27, top index 27, origin 0,0\n",
        "   WM_VSCROLL code 8, the message's position 0; the bar's pos 27, track pos 27; after it pos 27, track pos 27, top index 27, origin 0,0\n",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    for follows in [true, false] {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.screen = (1024, 768);
            shared.gui.windows.push(GuestWindow { hwnd: 0x20, class: "Scrolled".into(), style: WS_POPUP | WS_VSCROLL, wndproc: PROGRAM_PROC, visible: true, x: 100, y: 100, width: 200, height: 200, scroll: [(0, 0, 0, 0), (0, 100, 0, 10)], scroll_info: true, ..Default::default() });
            // The left button, held on the thumb; the pointer goes
            // down twice and the button up.
            shared.gui.keys[0x01] = 0x80;
            shared.gui.input.push_back(RawInput::Move { x: 290, y: 150 });
            shared.gui.input.push_back(RawInput::Move { x: 290, y: 190 });
            shared.gui.input.push_back(RawInput::Button { x: 290, y: 190, button: 0, down: false });
        }
        assert_eq!(scroll_track_pos(&ctx, 0x20, 1), 0, "nobody drags: the position");
        let mut program = TrackProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), seen: Vec::new(), follows };
        scroll_track(&ctx, &mut program, 0x20, true, 290, 100 + SCROLL_SIZE + 3);
        let codes: Vec<u32> = program.seen.iter().map(|m| m.0).collect();
        assert_eq!(codes, [5, 5, 5, 4, 8], "follows {follows}");
        assert_eq!(program.seen.remove(0), (5, 0, 0, 0), "the press: SB_THUMBTRACK where the thumb is");
        let (first, second) = (program.seen[0].1, program.seen[1].1);
        assert!(0 < first && first < second && second <= 91, "{:?}", program.seen);
        if follows {
            // (code, the message's position, nPos, nTrackPos)
            assert_eq!(program.seen, [(5, first, 0, first), (5, second, first, second), (4, second, second, second), (8, 0, second, second)]);
        } else {
            assert_eq!(program.seen, [(5, first, 0, first), (5, second, 0, second), (4, second, 0, second), (8, 0, 0, 0)], "a window that leaves its bar alone");
        }
        assert_eq!(scroll_track_pos(&ctx, 0x20, 1), if follows { second } else { 0 });
    }
}

/// #897 (Windows Server 2022 and 2025, windows-oracle run
/// 50468784227 of scripts/windows-oracle/wrap897.c): a window's menu
/// bar wraps into the rows its width leaves it, as the window is
/// sized: the client area starts under the last row (at 89 under
/// three rows from 31) and is that much less high (0 in a window too
/// low for them); WM_NCHITTEST says HTMENU over all the rows and
/// the line under them, between the frames, and no further down
/// than the window's bottom frame. Items appended or removed wrap
/// the bar only at DrawMenuBar, which then tells the window
/// (WM_WINDOWPOSCHANGED 0x0037, WM_SIZE); it tells nothing when the
/// rows stay.
#[test]
fn a_windows_menu_bar_wraps_as_it_is_sized_and_at_draw_menu_bar() {
    const ORACLE: &str = include_str!("../testdata/wrap897-windows.txt");
    for line in [
        "  as made: window 200 x 200, client 184 x 103 at 8,89; the bar 8 31 192 88;",
        "  WM_NCHITTEST along y = 88: 0..8=10 8..192=5 192..200=11\n",
        "  WM_NCHITTEST along y = 89: 0..8=10 8..192=1 192..200=11\n",
        "  WM_NCHITTEST along x = 180: 0..8=12 8..30=20 30..31=2 31..89=5 89..192=1 192..200=15\n",
        "   WM_WINDOWPOSCHANGED flags 0006\n   WM_SIZE 384 x 122\n  400 wide: window 400 x 200, client 384 x 122 at 8,70;",
        "  200 x 60: window 200 x 60, client 184 x 0 at 8,89; the bar 8 31 192 88;",
        "  WM_NCHITTEST along x = 20: 0..8=12 8..30=3 30..31=2 31..52=5 52..60=15\n",
        "  after AppendMenu: window 200 x 200, client 184 x 103 at 8,89;",
        "  (DrawMenuBar)\n   WM_NCCALCSIZE 1\n   WM_NCPAINT\n   WM_WINDOWPOSCHANGED flags 0037\n   WM_SIZE 184 x 84\n  after DrawMenuBar: window 200 x 200, client 184 x 84 at 8,108; the bar 8 31 192 107;",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    let ctx = ApiContext::default();
    let mut program = order_program(&ctx, FRAME_WINDOW);
    let item = |label: &str| crate::win32::MenuItem { id: 1, text: label.encode_utf16().collect(), ..Default::default() };
    {
        let mut shared = ctx.shared.borrow_mut();
        let items = ["&File", "&Edit", "&View", "&Window", "&Help", "&Tools", "&Options", "&Language", "&Settings"].map(item).to_vec();
        shared.gui.menus.insert(0x500, crate::win32::GuestMenu { items, popup: false });
        let w = shared.gui.window_mut(0x20).unwrap();
        (w.menu, w.visible, w.x, w.y) = (0x500, true, 300, 200);
        w.style |= WS_VISIBLE;
    }
    let sized = |program: &mut OrderProgram, width: i32, height: i32| {
        program.seen.clear();
        // SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE
        assert!(set_window_pos(&ctx, program, 0x20, 0, 0, 0, width, height, 0x2 | 0x4 | 0x10));
    };
    // (Rows, where the client area starts down, its size.)
    let state = || {
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(0x20).unwrap();
        (w.menu_rows + 1, nc_insets(w).1, client_size(w))
    };
    let rects = || crate::win32::menu::bar_rects(&ctx.shared.borrow(), 0x20);
    let (frame, top) = (8, 8 + CAPTION_HEIGHT);
    sized(&mut program, 1000, 200);
    assert_eq!(state(), (1, top + MENU_HEIGHT, (984, 200 - 16 - CAPTION_HEIGHT - MENU_HEIGHT)));
    let widths: Vec<(i32, u32)> = rects().iter().map(|r| (r.width(), 0)).collect();
    let mut most = 1;
    for width in [400, 250, 200, 172, 150, 136] {
        let before = state().0;
        sized(&mut program, width, 200);
        let (laid, rows) = crate::win32::menu::bar_layout(&widths, width - 2 * frame);
        assert_eq!(state(), (rows, top + rows * 19 + 1, (width - 16, 200 - 16 - CAPTION_HEIGHT - rows * 19 - 1)), "{width} wide");
        let on_screen: Vec<Rect> = laid.iter().map(|r| r.offset(300 + frame, 200 + top)).collect();
        assert_eq!(rects(), on_screen, "{width} wide");
        // The window is told its client area's new size, and that
        // it moved when the rows changed.
        let told = program.seen.iter().find(|m| m.1 == WM_WINDOWPOSCHANGED).map(|m| m.2);
        assert_eq!(told, Some(if rows == before { 0x1016 } else { 0x0016 }), "{width} wide: {rows} rows from {before}");
        assert!(program.seen.contains(&(0x20, WM_SIZE, 0)), "{width} wide");
        most = most.max(rows);
    }
    assert!(most >= 4, "{most} rows in the narrowest");
    // (#925: no narrower. Asked to be 100 or 60 wide, the window is
    // 136, its client area 120 wide, as on Windows.)
    for line in ["  100 wide: window 136 x 200, client 120 x 65 at 8,127;", "  60 wide: window 136 x 200, client 120 x 65 at 8,127;"] {
        assert!(ORACLE.contains(line), "{line}");
    }
    let narrowest = state();
    for width in [100, 60] {
        sized(&mut program, width, 200);
        assert_eq!(ctx.shared.borrow().gui.window(0x20).unwrap().width, 136);
        assert_eq!((state(), state().2 .0), (narrowest, 120), "asked to be {width} wide");
    }
    // WM_NCHITTEST: the rows and the line under them are the menu
    // bar, between the frames; the client area is under them.
    let rows = state().0;
    let hit = |x: i32, y: i32| nc_hit_test(ctx.shared.borrow().gui.window(0x20).unwrap(), x, y);
    let bottom = top + rows * 19 + 1;
    for y in [top, top + 19, bottom - 2, bottom - 1] {
        assert!((frame..136 - frame).all(|x| hit(x, y) == HTMENU), "y {y}");
    }
    assert!((frame..136 - frame).all(|x| hit(x, bottom) == HTCLIENT));
    assert_eq!(hit(50, top - 1), HTCAPTION);
    // The bar is drawn in its rows: the last row's label, and the
    // line under it.
    {
        let last = rects().last().unwrap().offset(-300, -200);
        let mut shared = ctx.shared.borrow_mut();
        paint_nc(&mut shared, 0x20);
        let surface = shared.gdi.surfaces.get(&0x20).unwrap();
        assert_eq!(last.bottom, bottom - 1);
        let ground = surface.get(last.left + 1, last.top + 1);
        assert!((last.left..last.right).any(|x| (last.top..last.bottom).any(|y| surface.get(x, y) != ground)), "the label");
        let line = surface.get(frame, bottom - 1);
        assert_ne!(line, ground);
        assert!((frame..136 - frame).all(|x| surface.get(x, bottom - 1) == line), "the line under the rows");
    }
    // A window too low for its rows: no client area, and the bar as
    // far as its bottom frame.
    sized(&mut program, 136, 60);
    assert_eq!(state(), (rows, bottom, (120, 0)));
    assert_eq!((hit(20, top), hit(20, 60 - frame - 1), hit(20, 60 - 1)), (HTMENU, HTMENU, HTBOTTOM));
    // Items appended: the bar's rows stay until DrawMenuBar.
    let api = |program: &mut OrderProgram, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, program, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value;
    sized(&mut program, 200, 200);
    let rows = state().0;
    program.seen.clear();
    assert_eq!(api(&mut program, "DrawMenuBar", &[0x20]), 1);
    assert_eq!(program.seen, [], "the rows stay: nothing told");
    ctx.shared.borrow_mut().gui.menus.get_mut(&0x500).unwrap().items.push(item("&Wide tenth item, wider than the window"));
    assert_eq!(state().0, rows, "not yet");
    assert_eq!(rects()[9].top, 200 + top + rows * 19, "though GetMenuItemRect says its row");
    assert_eq!(api(&mut program, "DrawMenuBar", &[0x20]), 1);
    assert_eq!(state(), (rows + 1, top + (rows + 1) * 19 + 1, (184, 200 - 16 - CAPTION_HEIGHT - (rows + 1) * 19 - 1)));
    assert_eq!(program.seen, [(0x20, WM_WINDOWPOSCHANGING, 0x37), (0x20, WM_WINDOWPOSCHANGED, 0x37), (0x20, WM_SIZE, 0)]);
    // Items removed: one row again, at DrawMenuBar.
    ctx.shared.borrow_mut().gui.menus.get_mut(&0x500).unwrap().items.truncate(3);
    assert_eq!(state().0, rows + 1);
    api(&mut program, "DrawMenuBar", &[0x20]);
    assert_eq!(state(), (1, top + MENU_HEIGHT, (184, 200 - 16 - CAPTION_HEIGHT - MENU_HEIGHT)));
    // No menu: no rows. The bar of ten again: its rows (SetMenu).
    let items = ctx.shared.borrow().gui.menus[&0x500].items.clone();
    ctx.shared.borrow_mut().gui.menus.insert(0x501, crate::win32::GuestMenu { items: [items.clone(), items.clone(), items].concat(), popup: false });
    // (#924: the client area moved and changed size, which
    // WM_WINDOWPOSCHANGED says: 0x0037, neither SWP_NOCLIENTSIZE nor
    // SWP_NOCLIENTMOVE; the menu the window has set again: 0x1837,
    // as for any SWP_FRAMECHANGED that changes nothing.)
    for line in ["  (SetMenu(0))\n   WM_NCCALCSIZE 1\n   WM_NCPAINT\n   WM_WINDOWPOSCHANGED flags 0037\n   WM_SIZE 184 x 161\n", "  (SetMenu of a bar of 9 again)\n   WM_NCCALCSIZE 1\n   WM_NCPAINT\n   WM_WINDOWPOSCHANGED flags 0037\n   WM_SIZE 184 x 103\n"] {
        assert!(ORACLE.contains(line), "{line}");
    }
    assert!(include_str!("../testdata/track925-windows.txt").contains("    WM_WINDOWPOSCHANGING given 0 x 0 flags 0037\n    WM_WINDOWPOSCHANGING after DefWindowProc 0 x 0 flags 0037\n    WM_NCCALCSIZE 1\n    WM_WINDOWPOSCHANGED 10 x 10 flags 1837\n"));
    program.seen.clear();
    assert_eq!(api(&mut program, "SetMenu", &[0x20, 0]), 1);
    assert_eq!(state(), (1, top, (184, 200 - 16 - CAPTION_HEIGHT)));
    assert_eq!(program.seen, [(0x20, WM_WINDOWPOSCHANGING, 0x37), (0x20, WM_WINDOWPOSCHANGED, 0x37), (0x20, WM_SIZE, 0)]);
    program.seen.clear();
    assert_eq!(api(&mut program, "SetMenu", &[0x20, 0x501]), 1);
    let rows = state().0;
    assert!(rows > 1);
    assert_eq!(state(), (rows, top + rows * 19 + 1, (184, 200 - 16 - CAPTION_HEIGHT - rows * 19 - 1)));
    assert_eq!(program.seen, [(0x20, WM_WINDOWPOSCHANGING, 0x37), (0x20, WM_WINDOWPOSCHANGED, 0x37), (0x20, WM_SIZE, 0)]);
    program.seen.clear();
    assert_eq!(api(&mut program, "SetMenu", &[0x20, 0x501]), 1);
    assert_eq!(program.seen[..2], [(0x20, WM_WINDOWPOSCHANGING, 0x37), (0x20, WM_WINDOWPOSCHANGED, 0x1837)]);
}

/// #925: a program whose windows' procedure is the one of
/// scripts/windows-oracle/track925.c, saying what it is told in that
/// program's words. `mode`: 0 DefWindowProc's answers; 1, 2 and 7 it
/// answers WM_GETMINMAXINFO with a ptMinTrackSize of 20 x 20, 300 x
/// 250 and 5 x 5; 3 it answers WM_WINDOWPOSCHANGING itself; 4 a
/// ptMaxTrackSize of 150 x 120; 5 it answers WM_GETMINMAXINFO itself,
/// leaving what it was given; 6 at least 500 x 400 and at most 150 x
/// 120.
struct HeldProgram<'a> {
    ctx: &'a ApiContext,
    memory: crate::win32::nt6::testing::Sparse,
    said: Vec<String>,
    mode: u32,
}

impl HeldProgram<'_> {
    fn min_max(&mut self, at: u32) -> Vec<i32> {
        self.memory.read_bytes(at, 40).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
    }
}

impl GuestMemory for HeldProgram<'_> {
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
        let ctx = self.ctx;
        let track = |m: &[i32]| format!("max size {} x {} at {},{}; track {} x {} to {} x {}", m[2], m[3], m[4], m[5], m[6], m[7], m[8], m[9]);
        match msg {
            WM_GETMINMAXINFO => {
                let given = self.min_max(lparam);
                self.said.push(format!("WM_GETMINMAXINFO given: {}", track(&given)));
                if self.mode == 5 {
                    return Some(0);
                }
                let result = def_window_proc(ctx, self, hwnd, msg, wparam, lparam);
                let after = self.min_max(lparam);
                self.said.push(format!("WM_GETMINMAXINFO after DefWindowProc: {}", track(&after)));
                let (min, max): (Option<(i32, i32)>, Option<(i32, i32)>) = match self.mode {
                    1 => (Some((20, 20)), None),
                    2 => (Some((300, 250)), None),
                    4 => (None, Some((150, 120))),
                    6 => (Some((500, 400)), Some((150, 120))),
                    7 => (Some((5, 5)), None),
                    _ => (None, None),
                };
                for (at, point) in [(24, min), (32, max)] {
                    if let Some((x, y)) = point {
                        self.write_u32(lparam + at, x as u32);
                        self.write_u32(lparam + at + 4, y as u32);
                    }
                }
                return Some(result);
            }
            WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED => {
                let view = crate::win32::x64::View::new(&mut self.memory, &crate::win32::x64::WINDOWPOS, lparam);
                let read = |memory: &mut crate::win32::nt6::testing::Sparse| (view.get32(memory, 4) as i32, view.get32(memory, 5) as i32, view.get32(memory, 6));
                let (cx, cy, flags) = read(&mut self.memory);
                if msg == WM_WINDOWPOSCHANGED {
                    self.said.push(format!("WM_WINDOWPOSCHANGED {cx} x {cy} flags {flags:04x}"));
                } else {
                    self.said.push(format!("WM_WINDOWPOSCHANGING given {cx} x {cy} flags {flags:04x}"));
                    if self.mode == 3 {
                        return Some(0);
                    }
                    let result = def_window_proc(ctx, self, hwnd, msg, wparam, lparam);
                    let (cx, cy, flags) = read(&mut self.memory);
                    self.said.push(format!("WM_WINDOWPOSCHANGING after DefWindowProc {cx} x {cy} flags {flags:04x}"));
                    return Some(result);
                }
            }
            WM_NCCREATE | WM_CREATE => {
                let view = crate::win32::x64::View::new(&mut self.memory, &crate::win32::x64::CREATESTRUCT, lparam);
                let (cy, cx) = (view.get32(&mut self.memory, 4) as i32, view.get32(&mut self.memory, 5) as i32);
                self.said.push(format!("{} {cx} x {cy}", if msg == WM_CREATE { "WM_CREATE" } else { "WM_NCCREATE" }));
            }
            WM_SIZE => self.said.push(format!("WM_SIZE {wparam}: {} x {}", lparam & 0xFFFF, lparam >> 16)),
            _ => {}
        }
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

const TRACK_ORACLE: &str = include_str!("../testdata/track925-windows.txt");

/// What Windows' window of `style` (the measurement's name for it)
/// said in `mode` at `step`, a line like "(MoveWindow 60,60 10 x
/// 10)": the messages, without the two this program is not told
/// (WM_NCCALCSIZE, which OTW sends 64-bit programs only, and the
/// hook's HCBT_CREATEWND), and with Windows' numbers changed to
/// OTW's (`ours`: its frames are 4 wide, Windows' 8, or 7 without a
/// caption).
fn windows_said(mode: u32, style: &str, step: &str, ours: &[(&str, &str)]) -> Vec<String> {
    let lines = TRACK_ORACLE.lines().skip_while(|line| !line.starts_with(&format!(" mode {mode} (")));
    let mut lines = lines.skip_while(|line| !line.starts_with(&format!("  {style} (style "))).skip_while(|line| line.trim() != step).skip(1);
    let said: Vec<String> = lines
        .by_ref()
        .take_while(|line| line.starts_with("    "))
        .filter(|line| !line.contains("WM_NCCALCSIZE") && !line.contains("HCBT_CREATEWND"))
        .map(|line| ours.iter().fold(line.trim().to_string(), |line, (windows, otw)| line.replace(windows, otw)))
        .collect();
    assert!(!said.is_empty() || style.ends_with("WS_POPUP"), "{mode} {style} {step}");
    said
}

/// Windows' numbers in OTW's frames, which are Windows' since #896:
/// nothing to change.
const CAPTIONED: &[(&str, &str)] = &[];
const POPUP_CAPTION: &[(&str, &str)] = &[];
const UNCAPTIONED: &[(&str, &str)] = &[];

/// #925 (Windows Server 2022 and 2025, run 50481905052, kept as
/// testdata/track925-windows.txt): the rule itself, over every
/// window the measurement made (44 styles with DefWindowProc's
/// answers, 7 under each of 8 procedures, and windows made 30000 x
/// 30000), with Windows' frames put in: which windows are held, the
/// ptMinTrackSize and ptMaxTrackSize WM_GETMINMAXINFO is given, and
/// the size after CreateWindowEx, SetWindowPos, MoveWindow,
/// DeferWindowPos and SetWindowPlacement (held), and after
/// SWP_NOSENDCHANGING and a placement with SWP_NOSIZE (not held).
#[test]
fn a_windows_size_is_held_where_windows_holds_it() {
    let numbers = |text: &str| text.split(|c: char| !c.is_ascii_digit() && c != '-').filter_map(|word| word.parse::<i32>().ok()).collect::<Vec<i32>>();
    let hex = |text: &str| u32::from_str_radix(text.split(|c: char| !c.is_ascii_hexdigit()).next().unwrap(), 16).unwrap();
    let section = TRACK_ORACLE.lines().take_while(|line| !line.starts_with("MenuItemFromPoint"));
    // (style, ex style, mode) of the window the lines are about.
    let mut window = None;
    let (mut sizes, mut asked) = (0, 0);
    for line in section {
        if line.starts_with("  ") && !line.starts_with("   ") && line.ends_with(':') {
            window = if let Some((_, rest)) = line.split_once("(style ") {
                let (style, rest) = rest.split_once(" ex ").unwrap();
                Some((hex(style), hex(rest), numbers(rest.rsplit_once("mode ").unwrap().1)[0]))
            } else {
                let (style, mode) = line.trim().strip_prefix("style ").unwrap().split_once(", mode ").unwrap();
                Some((hex(style), 0, numbers(mode)[0]))
            };
            continue;
        }
        let Some((style, ex_style, mode)) = window else { continue };
        // Windows' frames: 8 under a caption, 7 without.
        let frame = if track_captioned(style) { 8 } else { 7 };
        let given = given_min_track(style, ex_style, &FrameMetrics::default(), frame);
        let limit = max_track_metric((1024, 768), 8);
        if let Some(told) = line.trim().strip_prefix("WM_GETMINMAXINFO given: ") {
            // (A child's: its parent's client area, 584 x 461 there.)
            let area = if style & WS_CHILD != 0 { (584, 461) } else { (1024, 768) };
            assert!(tracks_size(style), "{line}");
            assert_eq!(numbers(told), [area.0 + 2 * frame, area.1 + 2 * frame, -frame, -frame, given.0, given.1, limit.0, limit.1], "{style:#x} {ex_style:#x}: {line}");
            asked += 1;
            continue;
        }
        // "   step: 136 x 39" or "   step: window 136 x 39, client …".
        if !line.starts_with("   ") || line.starts_with("    ") || line.starts_with("   (") {
            continue;
        }
        let Some((step, rest)) = line.trim().split_once(": ") else { continue };
        let got = numbers(rest);
        let (min, max) = match mode {
            1 => ((20, 20), limit),
            2 => ((300, 250), limit),
            4 => (given, (150, 120)),
            6 => ((500, 400), (150, 120)),
            7 => ((5, 5), limit),
            _ => (given, limit),
        };
        let placed = |size: (i32, i32)| if tracks_size(style) && mode != 3 { held_size(size, min, max, least_size(style, ex_style, &FrameMetrics::default(), frame)) } else { size };
        let expected = if step.starts_with("made") {
            let size = if step.contains("30000") { (30000, 30000) } else { (10, 10) };
            if tracks_size(style) { held_size(size, min, max, (2 * frame, 2 * frame)) } else { size }
        } else if step.contains("SWP_NOSENDCHANGING") || step == "SWP_FRAMECHANGED alone" || step == "moved alone" {
            (10, 10)
        } else if step.contains("200 x 150") {
            placed((200, 150))
        } else if step.contains("100 x 20") {
            placed((100, 20))
        } else if step.contains("30000") {
            placed((30000, 30000))
        } else {
            placed((10, 10))
        };
        assert_eq!((got[0], got[1]), expected, "{style:#x} {ex_style:#x} mode {mode}: {line}");
        sizes += 1;
    }
    assert!(sizes >= 1300 && asked >= 90, "{sizes} sizes, {asked} WM_GETMINMAXINFO");
    // A captioned window is at least 136 x 39, its client area 120
    // wide; the metrics say the same, as on Windows (#896).
    assert_eq!((min_track_metric(8), max_track_metric((1024, 768), 8)), ((136, 39), (1044, 788)), "Windows' SM_CXMINTRACK and SM_CXMAXTRACK");
    assert_eq!([28, 29, 34, 35, 59, 60].map(|index| system_metric(index, 1024, 768)), [136, 39, 136, 39, 1044, 788]);
    let window = GuestWindow { style: FRAME_WINDOW, ..Default::default() };
    assert_eq!(least_size_of(&window), (136, 39));
    assert_eq!(client_size(&GuestWindow { width: 136, height: 39, ..window }), (120, 0));
}

/// #925: the messages. A window of each kind, hidden, 200 x 150 (or
/// what Windows' was by then), is moved and sized to 10 x 10 or 30000
/// x 30000 and says what Windows' window said, in OTW's numbers:
/// DefWindowProc's WM_WINDOWPOSCHANGING asks WM_GETMINMAXINFO and
/// leaves the held size in the WINDOWPOS, which is what happens; a
/// WS_POPUP window is asked nothing; a window that answers
/// WM_WINDOWPOSCHANGING itself is 10 x 10.
#[test]
fn def_window_proc_holds_the_size_at_wm_windowposchanging() {
    const THICK_POPUP: u32 = WS_POPUP | WS_THICKFRAME;
    const MOVE: &str = "(MoveWindow 60,60 10 x 10)";
    const HUGE: &str = "(SetWindowPos 30000 x 30000)";
    for (mode, name, style, from, step, ours, becomes) in [
        (0, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (200, 150), MOVE, CAPTIONED, (136, 39)),
        (0, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (200, 150), HUGE, CAPTIONED, (1044, 788)),
        (0, "WS_POPUP", WS_POPUP, (200, 150), MOVE, CAPTIONED, (10, 10)),
        (0, "WS_POPUP | WS_THICKFRAME", THICK_POPUP, (200, 150), MOVE, UNCAPTIONED, (14, 14)),
        (0, "WS_POPUP | WS_CAPTION", WS_POPUP | WS_CAPTION, (200, 150), MOVE, POPUP_CAPTION, (10, 10)),
        (1, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (200, 150), MOVE, CAPTIONED, (136, 39)),
        (1, "WS_POPUP | WS_THICKFRAME", THICK_POPUP, (200, 150), MOVE, UNCAPTIONED, (20, 20)),
        (2, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (300, 250), MOVE, CAPTIONED, (300, 250)),
        // (10 x 10: no client area inside the frames.)
        (3, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (200, 150), MOVE, CAPTIONED, (10, 10)),
        (4, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (150, 120), HUGE, CAPTIONED, (150, 120)),
        (5, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (200, 150), MOVE, CAPTIONED, (136, 39)),
        (6, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, (500, 400), MOVE, CAPTIONED, (500, 400)),
        (7, "WS_POPUP | WS_THICKFRAME", THICK_POPUP, (200, 150), MOVE, UNCAPTIONED, (14, 14)),
    ] {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.screen = (1024, 768);
            shared.gui.windows.push(GuestWindow { hwnd: 0x20, class: "Track".into(), style, wndproc: PROGRAM_PROC, x: 50, y: 50, width: from.0, height: from.1, ..Default::default() });
        }
        let mut program = HeldProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), said: Vec::new(), mode };
        if step == MOVE {
            // MoveWindow: SWP_NOZORDER | SWP_NOACTIVATE.
            set_window_pos(&ctx, &mut program, 0x20, 0, 60, 60, 10, 10, 0x14);
        } else {
            set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 30000, 30000, 0x16);
        }
        assert_eq!(program.said, windows_said(mode, name, step, ours), "mode {mode}, {name}, {step}");
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(0x20).unwrap();
        assert_eq!((window.width, window.height), becomes, "mode {mode}, {name}, {step}");
    }
    // A placement without a size asks nothing and holds nothing: a
    // window 10 x 10 (by SWP_NOSENDCHANGING there) stays so when it
    // is moved or its frame changes, and is held when it is given
    // the size it has.
    for line in ["   SWP_FRAMECHANGED alone: 10 x 10\n   moved alone: 10 x 10\n   SetWindowPos 10 x 10 again: 136 x 39\n", "    WM_WINDOWPOSCHANGING given 0 x 0 flags 0037\n    WM_WINDOWPOSCHANGING after DefWindowProc 0 x 0 flags 0037\n"] {
        assert!(TRACK_ORACLE.contains(line), "{line}");
    }
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x20, class: "Track".into(), style: FRAME_WINDOW, wndproc: PROGRAM_PROC, x: 50, y: 50, width: 10, height: 10, ..Default::default() });
    let mut program = HeldProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), said: Vec::new(), mode: 0 };
    let size = || ctx.shared.borrow().gui.window(0x20).map(|w| (w.width, w.height)).unwrap();
    set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 0, 0, 0x37);
    set_window_pos(&ctx, &mut program, 0x20, 0, 70, 70, 0, 0, 0x15);
    assert_eq!(size(), (10, 10));
    assert!(!program.said.iter().any(|line| line.contains("WM_GETMINMAXINFO")), "{:?}", program.said);
    set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 10, 10, 0x16);
    assert_eq!(size(), (136, 39));
    // A sizing frame without a caption: no smaller than its two
    // frames (14 x 14, as on Windows).
    ctx.shared.borrow_mut().gui.window_mut(0x20).unwrap().style = WS_POPUP | WS_THICKFRAME;
    set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 5, 5, 0x16);
    assert_eq!(size(), (14, 14));
}

/// #925: CreateWindowEx. A window with a sizing frame, or neither
/// WS_POPUP nor WS_CHILD, is sent WM_GETMINMAXINFO before
/// WM_NCCREATE and made no smaller than the ptMinTrackSize it left
/// there (20 x 20 if it says so: the least DefWindowProc leaves
/// later does not count here, only its two frames, 16 x 16 on
/// Windows) and no larger than the ptMaxTrackSize; WM_NCCREATE and
/// WM_CREATE still say 10 x 10. A WS_POPUP window is made as asked.
#[test]
fn create_window_holds_the_size_between_the_windows_track_sizes() {
    for (mode, name, style, asked, ours, made) in [
        (0, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 10, CAPTIONED, (136, 39)),
        (0, "WS_POPUP", WS_POPUP, 10, CAPTIONED, (10, 10)),
        (0, "WS_POPUP | WS_THICKFRAME", WS_POPUP | WS_THICKFRAME, 10, UNCAPTIONED, (14, 14)),
        (0, "WS_POPUP | WS_CAPTION", WS_POPUP | WS_CAPTION, 10, POPUP_CAPTION, (10, 10)),
        (1, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 10, CAPTIONED, (20, 20)),
        (2, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 10, CAPTIONED, (300, 250)),
        (3, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 10, CAPTIONED, (136, 39)),
        (6, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 10, CAPTIONED, (500, 400)),
        // (Its two frames are 16, more than was asked.)
        (7, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 10, CAPTIONED, (16, 16)),
        (0, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 30000, CAPTIONED, (1044, 788)),
        (4, "WS_OVERLAPPEDWINDOW", FRAME_WINDOW, 30000, CAPTIONED, (150, 120)),
    ] {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.screen = (1024, 768);
            shared.gui.classes.push(crate::win32::GuestClass { name: "Track".into(), wndproc: PROGRAM_PROC, atom: 0xC925, ..Default::default() });
        }
        let mut program = HeldProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), said: Vec::new(), mode };
        let hwnd = create_window(&ctx, &mut program, CreateParams { class: "Track".into(), style, x: 50, y: 50, width: asked, height: asked, ..CreateParams::default() });
        assert_ne!(hwnd, 0);
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(hwnd).unwrap();
        assert_eq!((window.width, window.height), made, "mode {mode}, {name}, {asked}");
        if asked == 10 {
            // (The two frames, 16 x 16, where the window said 5 x 5.)
            let said = windows_said(mode, name, "(CreateWindowEx 10 x 10)", ours);
            assert_eq!(program.said, said, "mode {mode}, {name}");
        } else {
            let line = format!("  style {style:08x}, mode {mode}:\n   made 30000 x 30000: {} x {}\n", made.0, made.1);
            assert!(TRACK_ORACLE.contains(&line), "{line}");
        }
    }
    for line in ["  style 80000000, mode 0:\n   made 30000 x 30000: 30000 x 30000\n", "   made 10 x 10: window 16 x 16, client 0 x 0, style 04cf0000 ex 00000100\n", "    HCBT_CREATEWND 10 x 10\n    WM_GETMINMAXINFO given: max size 1040 x 784 at -8,-8; track 136 x 39 to 1044 x 788\n"] {
        assert!(TRACK_ORACLE.contains(line), "{line}");
    }
}

/// The MIRROR guest's "MirrorCtl 0: WM_WINDOWPOSCHANGED 520,110
/// 200x100 flags 0815" (#844; Windows Server 2022 and 2025, run
/// 50324295889): MoveWindow of a framed top-level window to another
/// place, its size kept, is SetWindowPos with SWP_NOZORDER |
/// SWP_NOACTIVATE, and WM_WINDOWPOSCHANGED adds SWP_NOSIZE |
/// SWP_NOCLIENTSIZE for the size that stayed.
#[test]
fn move_window_of_a_framed_window_says_what_did_not_change() {
    let ctx = ApiContext::default();
    let mut program = pos_program(&ctx, true);
    // WS_OVERLAPPEDWINDOW at 520,100, 200 x 100, shown.
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x30, class: "MirrorCtl".into(), style: FRAME_WINDOW, wndproc: PROGRAM_PROC, visible: true, x: 520, y: 100, width: 200, height: 100, ..Default::default() });
    let moved = crate::win32::dispatch_with_memory(&ctx, &mut program, "USER32.dll", &crate::kernel::pe::ImportName::ByName("MoveWindow".into()), &[0x30, 520, 110, 200, 100, 1], 0).map(|o| o.value);
    assert_eq!(moved, Some(1));
    let pos: Vec<_> = program.seen.iter().filter(|m| m.0 == WM_WINDOWPOSCHANGING || m.0 == WM_WINDOWPOSCHANGED).copied().collect();
    assert_eq!(pos, [(WM_WINDOWPOSCHANGING, (520, 110, 200, 100), 0x14), (WM_WINDOWPOSCHANGED, (520, 110, 200, 100), 0x815)]);
}

/// The MIRROR guest's "a child keeps its place from the parent's
/// right edge, with no WM_MOVE" and "made narrower with SWP_NOMOVE:
/// its left edge moves, WM_MOVE says so" (#822, #901; Windows Server
/// 2022 and 2025, run 50310332519): a bordered child at x 10, 90
/// wide, of a mirrored window 400 wide. The window made 420 wide
/// with SWP_NOMOVE: the child is 20 further right on the screen and
/// is sent nothing. The child made 80 wide with SWP_NOMOVE: its x
/// stays 10, so its left edge on the screen moves from 300 to 310;
/// WM_WINDOWPOSCHANGED says 310 and one WM_MOVE says 311 (its client
/// area, inside the border). An unmirrored parent's child made
/// narrower is sent no WM_MOVE.
#[test]
fn a_mirrored_parents_child_made_narrower_is_sent_wm_move_and_none_when_its_parent_is_resized() {
    let ctx = ApiContext::default();
    let mut program = pos_program(&ctx, true);
    let lay_out = |ex_style: u32| {
        let gui = &mut ctx.shared.borrow_mut().gui;
        let parent = gui.window_mut(0x10).unwrap();
        (parent.ex_style, parent.width) = (ex_style, 400);
        let child = gui.window_mut(0x20).unwrap();
        (child.ex_style, child.style, child.x, child.width) = (ex_style, WS_CHILD | WS_BORDER, 10, 90);
    };
    lay_out(rtl::WS_EX_LAYOUTRTL);
    let across = || {
        let rect = window_screen_rect(&ctx.shared.borrow().gui, 0x20);
        (rect.left, rect.right)
    };
    assert_eq!(across(), (400, 490));
    // SetWindowPos(parent, 0, 0, 0, 420, 300, SWP_NOMOVE | SWP_NOZORDER).
    set_window_pos(&ctx, &mut program, 0x10, 0, 0, 0, 420, 300, 0x6);
    assert_eq!(across(), (420, 510), "from the parent's right edge");
    // (The parent's own pair; the child's WINDOWPOS would be 10 or
    // 320 across and 90 wide.)
    assert_eq!(program.seen.iter().filter(|m| m.0 == WM_MOVE || m.1 .2 == 90).count(), 0, "the child is sent nothing: {:?}", program.seen);
    // Back at 100,100, 400 wide, as the guest puts it.
    set_window_pos(&ctx, &mut program, 0x10, 0, 100, 100, 400, 300, 0x4);
    program.seen.clear();
    // SetWindowPos(child, 0, 0, 0, 80, 24, SWP_NOMOVE | SWP_NOZORDER).
    set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 80, 24, 0x6);
    assert_eq!(ctx.shared.borrow().gui.window(0x20).map(|w| (w.x, w.width)), Some((10, 80)), "its own x as it was");
    assert_eq!(across(), (410, 490));
    let changed: Vec<_> = program.seen.iter().filter(|m| m.0 == WM_WINDOWPOSCHANGED).map(|m| m.1).collect();
    assert_eq!(changed, [(310, 10, 80, 24)], "WM_WINDOWPOSCHANGED in device units");
    let moves: Vec<_> = program.seen.iter().filter(|m| m.0 == WM_MOVE).map(|m| (m.1 .0, m.1 .1)).collect();
    assert_eq!(moves, [(311, 11)], "one WM_MOVE, the client area's left edge");
    // Left to right, the left edge stays: no WM_MOVE.
    lay_out(0);
    program.seen.clear();
    set_window_pos(&ctx, &mut program, 0x20, 0, 0, 0, 80, 24, 0x6);
    assert_eq!(program.seen.iter().filter(|m| m.0 == WM_MOVE).count(), 0, "{:?}", program.seen);
    assert_eq!(program.seen.iter().filter(|m| m.0 == WM_WINDOWPOSCHANGED).map(|m| m.1).collect::<Vec<_>>(), [(10, 10, 80, 24)]);
}

/// The MIRROR guest's "a mirrored window's own horizontal scroll bar
/// runs right to left" (#821, #901; Windows Server 2022 and 2025,
/// run 50310332519): a WS_HSCROLL child at 10,40, 150 x 40, of a
/// mirrored window at 100,100, 400 wide, is the screen's 340..490, y
/// 140..180, its bar its last rows (0..100, page 10, at 50). A click
/// 8 from its right edge on the bar is WM_HSCROLL SB_LINELEFT then
/// SB_ENDSCROLL, lParam 0; 8 from its left edge SB_LINERIGHT then
/// SB_ENDSCROLL: four in all. Left to right, the other way round.
#[test]
fn a_click_on_a_mirrored_windows_own_horizontal_bar_scrolls_from_its_right() {
    const SCROLLED: u32 = 0x20;
    let codes = |ex_style: u32| {
        let ctx = ApiContext::default();
        {
            let gui = &mut ctx.shared.borrow_mut().gui;
            gui.windows.push(GuestWindow { hwnd: 0x10, class: "MirrorCtl".into(), style: WS_POPUP | WS_VISIBLE, ex_style, wndproc: PROGRAM_PROC, visible: true, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
            gui.windows.push(GuestWindow {
                hwnd: SCROLLED,
                parent: 0x10,
                class: "MirrorCtl".into(),
                style: WS_CHILD | WS_VISIBLE | WS_HSCROLL,
                ex_style,
                wndproc: PROGRAM_PROC,
                visible: true,
                x: 10,
                y: 40,
                width: 150,
                height: 40,
                scroll: [(0, 100, 50, 10), (0, 0, 0, 0)],
                ..Default::default()
            });
        }
        let on_screen = window_screen_rect(&ctx.shared.borrow().gui, SCROLLED);
        let mut program = Program::default();
        for x in [on_screen.right - 8, on_screen.left + 8] {
            let y = on_screen.bottom - 8;
            let window = ctx.shared.borrow().gui.window(SCROLLED).cloned().unwrap();
            assert_eq!(nc_hit_test(&window, x - on_screen.left, y - on_screen.top), HTHSCROLL);
            // (WM_NCLBUTTONDOWN's lParam is the screen's point.)
            def_window_proc(&ctx, &mut program, SCROLLED, WM_NCLBUTTONDOWN, HTHSCROLL as u32, make_long(x, y));
        }
        (on_screen, program.sent.iter().filter(|m| m.1 == WM_HSCROLL).map(|m| (m.0, m.2, m.3)).collect::<Vec<_>>())
    };
    const SB_LINELEFT: u32 = 0;
    const SB_LINERIGHT: u32 = 1;
    const SB_ENDSCROLL: u32 = 8;
    let (on_screen, mirrored) = codes(rtl::WS_EX_LAYOUTRTL);
    assert_eq!((on_screen.left, on_screen.right, on_screen.top, on_screen.bottom), (340, 490, 140, 180));
    assert_eq!(mirrored, [(SCROLLED, SB_LINELEFT, 0), (SCROLLED, SB_ENDSCROLL, 0), (SCROLLED, SB_LINERIGHT, 0), (SCROLLED, SB_ENDSCROLL, 0)]);
    let (on_screen, plain) = codes(0);
    assert_eq!((on_screen.left, on_screen.right), (110, 260));
    assert_eq!(plain, [(SCROLLED, SB_LINERIGHT, 0), (SCROLLED, SB_ENDSCROLL, 0), (SCROLLED, SB_LINELEFT, 0), (SCROLLED, SB_ENDSCROLL, 0)]);
}
