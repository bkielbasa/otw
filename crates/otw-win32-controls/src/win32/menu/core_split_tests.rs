//! Unit tests migrated from `otw-win32-core` that exercise menu bars and
//! popup menu tracking loops (#2821).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::kernel::pe::ImportName;
use crate::win32::gfx::Rect;
use crate::win32::nt6::testing::Sparse;
use crate::win32::user::{
    client_size, def_window_proc, ensure_builtin_classes, nc_hit_test, nc_insets, paint_nc,
    set_window_pos, CAPTION_HEIGHT, HTBOTTOM, HTCAPTION, HTCLIENT, HTMENU, MENU_HEIGHT,
    WM_CAPTURECHANGED, WM_KEYDOWN, WM_SIZE, WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING, WS_CHILD,
    WS_POPUP, WS_VISIBLE,
};
use crate::win32::{inputhook, ApiContext, GuestClass, GuestMemory, GuestMenu, GuestWindow, MenuItem, RawInput};

// ── From `inputhook.rs` (#802) ────────────────────────────────────────────

#[test]
fn a_menu_loop_asks_the_message_filter_first() {
    #[derive(Default)]
    struct Hooks {
        bytes: BTreeMap<u32, u8>,
        calls: Vec<(u32, Vec<u32>, Vec<u8>)>,
        thread: u32,
    }
    const FILTER: u32 = 0x5800_4000;
    const ITEM: u32 = 0x20_0000;
    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }
    impl GuestMemory for Hooks {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.bytes.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            let structure = match args.get(2) {
                Some(&at) if at > 0x1000 => self.read_bytes(at, 24).unwrap_or_default(),
                _ => Vec::new(),
            };
            let answer = (func == FILTER && u32_at(&structure, 4) == WM_KEYDOWN && u32_at(&structure, 8) == 0x1B).then_some(1);
            self.calls.push((func, args.to_vec(), structure));
            Some(answer.unwrap_or(0))
        }
        fn current_thread(&self) -> u32 {
            self.thread
        }
    }
    let press = |vk: u32| [RawInput::Key { vk, down: true, ch: None, origin: None, given: None }, RawInput::Key { vk, down: false, ch: None, origin: None, given: None }];
    for hooked in [false, true] {
        let thread = 4120;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x10, visible: true, x: 100, y: 100, width: 300, height: 200, thread, ..Default::default() });
        let mut memory = Hooks { thread, ..Default::default() };
        let call = |memory: &mut Hooks, name: &str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).expect(name).value
        };
        if hooked {
            call(&mut memory, "SetWindowsHookExA", &[inputhook::WH_MSGFILTER as u32, FILTER, 0xBFF6_0000, thread]);
        }
        memory.write_bytes(ITEM, b"&Item\0").unwrap();
        let menu = call(&mut memory, "CreatePopupMenu", &[]);
        call(&mut memory, "AppendMenuA", &[menu, 0, 101, ITEM]);
        call(&mut memory, "AppendMenuA", &[menu, 0, 102, ITEM]);
        for event in [press(0x1B), press(0x28), press(0x0D)].concat() {
            ctx.shared.borrow_mut().gui.push_input(event);
        }
        let chosen = call(&mut memory, "TrackPopupMenu", &[menu, 0x100, 150, 150, 0, 0x10, 0]);
        assert_eq!(chosen, if hooked { 101 } else { 0 }, "hooked {hooked}");
        if hooked {
            let asked: Vec<(u32, u32)> = memory.calls.iter().filter(|c| c.0 == FILTER).map(|c| (c.1[0], u32_at(&c.2, 4))).collect();
            assert_eq!(asked.iter().filter(|(_, m)| *m == WM_KEYDOWN).count(), 3, "{asked:x?}");
            assert!(asked.iter().all(|(code, _)| *code == inputhook::MSGF_MENU));
        }
    }
}

// ── From `user/capture_tests.rs` (#940) ───────────────────────────────────

#[test]
fn a_popup_menus_owner_has_the_mouse_while_it_is_up() {
    const ORACLE: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/user940-windows.txt");
    const PROC: u32 = 0x0040_1000;
    const TOP: u32 = 0x110;
    const A: u32 = 0x20;
    const B: u32 = 0x30;
    const TEXT: u32 = 0x3000;
    fn who(hwnd: u32) -> String {
        match hwnd {
            0 => "none".into(),
            TOP => "the window".into(),
            A => "A".into(),
            B => "B".into(),
            other => format!("{other:#x}"),
        }
    }
    struct Logged<'a> {
        ctx: &'a ApiContext,
        memory: Sparse,
        lines: Vec<String>,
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
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            assert_eq!(func, PROC);
            let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
            let me = who(hwnd);
            let capture = || who(self.ctx.shared.borrow().gui.capture);
            match msg {
                WM_CAPTURECHANGED => self.lines.push(format!("{me}: WM_CAPTURECHANGED, lParam {}, GetCapture {}", who(lparam), capture())),
                0x0211 => self.lines.push(format!("{me}: WM_ENTERMENULOOP {wparam}, GetCapture {}", capture())),
                0x0212 => self.lines.push(format!("{me}: WM_EXITMENULOOP {wparam}, GetCapture {}", capture())),
                0x0117 => self.lines.push(format!("{me}: WM_INITMENUPOPUP, GetCapture {}", capture())),
                0x0121 => {
                    self.lines.push(format!("{me}: WM_ENTERIDLE {wparam}, GetCapture {}; EndMenu", capture()));
                    crate::win32::dispatch_with_memory(self.ctx, self, "USER32.dll", ImportName::named("EndMenu"), &[], 0);
                    return Some(0);
                }
                _ => {}
            }
            Some(def_window_proc(self.ctx, self, hwnd, msg, wparam, lparam))
        }
    }
    let windows_after = |heading: &str| -> Vec<String> {
        let depth = heading.len() - heading.trim_start().len();
        let mut lines = ORACLE.lines().skip_while(|line| *line != heading);
        assert!(lines.next().is_some(), "no {heading:?}");
        lines.take_while(|line| line.len() - line.trim_start().len() > depth).map(|line| line.trim().to_string()).collect()
    };
    let ctx = ApiContext::default();
    ensure_builtin_classes(&ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.gui.windows.push(GuestWindow { hwnd: TOP, class: "Logged".into(), style: 0x00CF_0000, visible: true, wndproc: PROC, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
        for (hwnd, x) in [(A, 10), (B, 150)] {
            shared.gui.windows.push(GuestWindow { hwnd, class: "Logged".into(), style: WS_CHILD, visible: true, parent: TOP, wndproc: PROC, x, y: 10, width: 100, height: 100, ..Default::default() });
        }
        shared.gui.active_hwnd = TOP;
    }
    let mut program = Logged { ctx: &ctx, memory: Sparse::new(4), lines: Vec::new() };
    let call = |p: &mut Logged, name: &'static str, args: &[u32]| crate::win32::dispatch_with_memory(p.ctx, p, "USER32.dll", ImportName::named(name), args, 0).map_or(0, |o| o.value);
    let menu = call(&mut program, "CreatePopupMenu", &[]);
    for (id, text) in [(1, "One"), (2, "Two")] {
        program.memory.write_bytes(TEXT, format!("{text}\0").as_bytes()).unwrap();
        call(&mut program, "AppendMenuA", &[menu, 0, id, TEXT]);
    }
    let kept = |lines: &[String]| -> Vec<String> { lines.iter().filter(|line| line.contains("WM_CAPTURECHANGED") || line.starts_with("gave")).cloned().collect() };
    for (heading, held, owner) in [
        ("  (SetCapture(A)) TrackPopupMenu(owner the window), EndMenu at its first WM_ENTERIDLE:", A, TOP),
        ("  (SetCapture(A)) TrackPopupMenu(owner A):", A, A),
        ("  (no capture) TrackPopupMenu(owner the window):", 0, TOP),
    ] {
        call(&mut program, "SetCapture", &[held]);
        program.lines.clear();
        let command = call(&mut program, "TrackPopupMenu", &[menu, 0x100 | 0x4000, 300, 300, 0, owner, 0]);
        program.lines.push(format!("gave {command}, GetCapture {}", who(ctx.shared.borrow().gui.capture)));
        assert_eq!(kept(&program.lines), kept(&windows_after(heading)), "{heading}");
    }
}

// ── From `user/windowpos_tests.rs` (#897) ─────────────────────────────────

#[test]
fn a_windows_menu_bar_wraps_as_it_is_sized_and_at_draw_menu_bar() {
    const ORACLE: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/wrap897-windows.txt");
    const FRAME_WINDOW: u32 = 0x00CF_0000;
    const PROGRAM_PROC: u32 = 0x40_9000;
    struct OrderProgram<'a> {
        ctx: &'a ApiContext,
        memory: Sparse,
        seen: Vec<(u32, u32, u32)>,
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
                    let flags = self.memory.read_u32(lparam + 24).unwrap_or(0);
                    self.seen.push((hwnd, msg, flags));
                }
                WM_SIZE => self.seen.push((hwnd, msg, wparam)),
                _ => {}
            }
            Some(def_window_proc(self.ctx, self, hwnd, msg, wparam, lparam))
        }
    }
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
    let item = |label: &str| MenuItem { id: 1, text: label.encode_utf16().collect(), ..Default::default() };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.gui.classes.push(GuestClass { name: "MirrorProbe".into(), wndproc: PROGRAM_PROC, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "MirrorProbe".into(), style: WS_POPUP, wndproc: PROGRAM_PROC, visible: true, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
        let items = ["&File", "&Edit", "&View", "&Window", "&Help", "&Tools", "&Options", "&Language", "&Settings"].map(item).to_vec();
        shared.gui.menus.insert(0x500, GuestMenu { items, popup: false });
        shared.gui.windows.push(GuestWindow { hwnd: 0x20, class: "MirrorProbe".into(), style: FRAME_WINDOW | WS_VISIBLE, wndproc: PROGRAM_PROC, menu: 0x500, visible: true, x: 300, y: 200, width: 200, height: 100, ..Default::default() });
        shared.gui.active_hwnd = 0x10;
        shared.gui.focus_hwnd = 0x10;
    }
    let mut program = OrderProgram { ctx: &ctx, memory: Sparse::new(4), seen: Vec::new() };
    let sized = |program: &mut OrderProgram, width: i32, height: i32| {
        program.seen.clear();
        assert!(set_window_pos(&ctx, program, 0x20, 0, 0, 0, width, height, 0x2 | 0x4 | 0x10));
    };
    let state = || {
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(0x20).unwrap();
        (w.menu_rows + 1, nc_insets(w).1, client_size(w))
    };
    let rects = || super::bar_rects(&ctx.shared.borrow(), 0x20);
    let (frame, top) = (8, 8 + CAPTION_HEIGHT);
    sized(&mut program, 1000, 200);
    assert_eq!(state(), (1, top + MENU_HEIGHT, (984, 200 - 16 - CAPTION_HEIGHT - MENU_HEIGHT)));
    let widths: Vec<(i32, u32)> = rects().iter().map(|r| (r.width(), 0)).collect();
    let mut most = 1;
    for width in [400, 250, 200, 172, 150, 136] {
        let before = state().0;
        sized(&mut program, width, 200);
        let (laid, rows) = super::bar_layout(&widths, width - 2 * frame);
        assert_eq!(state(), (rows, top + rows * 19 + 1, (width - 16, 200 - 16 - CAPTION_HEIGHT - rows * 19 - 1)), "{width} wide");
        let on_screen: Vec<Rect> = laid.iter().map(|r| r.offset(300 + frame, 200 + top)).collect();
        assert_eq!(rects(), on_screen, "{width} wide");
        let told = program.seen.iter().find(|m| m.1 == WM_WINDOWPOSCHANGED).map(|m| m.2);
        assert_eq!(told, Some(if rows == before { 0x1016 } else { 0x0016 }), "{width} wide: {rows} rows from {before}");
        assert!(program.seen.contains(&(0x20, WM_SIZE, 0)), "{width} wide");
        most = most.max(rows);
    }
    assert!(most >= 4, "{most} rows in the narrowest");
    for line in ["  100 wide: window 136 x 200, client 120 x 65 at 8,127;", "  60 wide: window 136 x 200, client 120 x 65 at 8,127;"] {
        assert!(ORACLE.contains(line), "{line}");
    }
    let narrowest = state();
    for width in [100, 60] {
        sized(&mut program, width, 200);
        assert_eq!(ctx.shared.borrow().gui.window(0x20).unwrap().width, 136);
        assert_eq!((state(), state().2 .0), (narrowest, 120), "asked to be {width} wide");
    }
    let rows = state().0;
    let hit = |x: i32, y: i32| nc_hit_test(ctx.shared.borrow().gui.window(0x20).unwrap(), x, y);
    let bottom = top + rows * 19 + 1;
    for y in [top, top + 19, bottom - 2, bottom - 1] {
        assert!((frame..136 - frame).all(|x| hit(x, y) == HTMENU), "y {y}");
    }
    assert!((frame..136 - frame).all(|x| hit(x, bottom) == HTCLIENT));
    assert_eq!(hit(50, top - 1), HTCAPTION);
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
    sized(&mut program, 136, 60);
    assert_eq!(state(), (rows, bottom, (120, 0)));
    assert_eq!((hit(20, top), hit(20, 60 - frame - 1), hit(20, 60 - 1)), (HTMENU, HTMENU, HTBOTTOM));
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
    ctx.shared.borrow_mut().gui.menus.get_mut(&0x500).unwrap().items.truncate(3);
    assert_eq!(state().0, rows + 1);
    api(&mut program, "DrawMenuBar", &[0x20]);
    assert_eq!(state(), (1, top + MENU_HEIGHT, (184, 200 - 16 - CAPTION_HEIGHT - MENU_HEIGHT)));
    let items = ctx.shared.borrow().gui.menus[&0x500].items.clone();
    ctx.shared.borrow_mut().gui.menus.insert(0x501, GuestMenu { items: [items.clone(), items.clone(), items].concat(), popup: false });
    for line in ["  (SetMenu(0))\n   WM_NCCALCSIZE 1\n   WM_NCPAINT\n   WM_WINDOWPOSCHANGED flags 0037\n   WM_SIZE 184 x 161\n", "  (SetMenu of a bar of 9 again)\n   WM_NCCALCSIZE 1\n   WM_NCPAINT\n   WM_WINDOWPOSCHANGED flags 0037\n   WM_SIZE 184 x 103\n"] {
        assert!(ORACLE.contains(line), "{line}");
    }
    assert!(include_str!("../../../../otw-win32-core/src/win32/testdata/track925-windows.txt").contains("    WM_WINDOWPOSCHANGING given 0 x 0 flags 0037\n    WM_WINDOWPOSCHANGING after DefWindowProc 0 x 0 flags 0037\n    WM_NCCALCSIZE 1\n    WM_WINDOWPOSCHANGED 10 x 10 flags 1837\n"));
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
