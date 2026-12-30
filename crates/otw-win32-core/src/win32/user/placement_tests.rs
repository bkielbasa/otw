//! SetWindowPlacement against `place3020.c` (#3020) on Windows Server 2025
//! and 2022 (run 52721404879; one of 2022's 108 lines, a minimized window
//! maximized, was caught half way and is not used): a window in each
//! state, each show command, WINDOWPLACEMENT's flags 0 and 2.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::windowpos_tests::{DefProgram, PROGRAM_PROC};
use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::GuestWindow;

const SHOWS: [u32; 9] = [0, 1, 2, 3, 4, 5, 6, 8, 9];
/// What became of the window, a column a show command of `SHOWS`, for
/// flags 0/2 where they differ: `N` at the rectangle asked for, `M`
/// maximized (restored at the rectangle), `i` minimized and restored at
/// the rectangle, `I` minimized and restored maximized; `h`: hidden.
const WINDOWS: [(&str, &str); 6] = [
    ("normal", "Nh N i/I M N N i/I N N"),
    ("maximized", "Mh N i/I M N M i/I M N"),
    ("minimized", "ih/Ih N i/I M N i/I i/I i/I N"),
    ("hidden", "Nh N i/I M N N i/I N N"),
    ("minimized-from-max", "ih/Ih N i/I M N i/I i/I i/I N"),
    ("hidden-max", "Mh N i/I M N M i/I M N"),
];
const W: u32 = 0x1_0010;
const BUFFER: u32 = 0x2000;
const NORMAL: [u32; 4] = [300, 120, 700, 420];

fn user(ctx: &ApiContext, memory: &mut DefProgram<'_>, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
}

fn rect(ctx: &ApiContext, m: &mut DefProgram<'_>) -> [u32; 4] {
    user(ctx, m, "GetWindowRect", &[W, BUFFER + 0x100]);
    core::array::from_fn(|i| m.read_u32(BUFFER + 0x100 + i as u32 * 4).unwrap())
}

/// The window put in `state`, then placed: the code of what became of it.
fn placed(state: &str, show: u32, flags: u32) -> String {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.gui.windows.push(GuestWindow { hwnd: W, title: "w".into(), x: 100, y: 100, width: 500, height: 300, style: 0x00CF_0000, visible: false, wndproc: PROGRAM_PROC, ..Default::default() });
    }
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
    let (ctx, m) = (&ctx, &mut program);
    let before: &[u32] = match state {
        "normal" => &[3, 1],
        "maximized" => &[3],
        "minimized" => &[3, 1, 2],
        "hidden" => &[3, 1, 0],
        "minimized-from-max" => &[3, 6],
        _ => &[3, 0],
    };
    let mut max = [0; 4];
    for (i, &cmd) in before.iter().enumerate() {
        user(ctx, m, "ShowWindow", &[W, cmd]);
        if i == 0 {
            max = rect(ctx, m);
        }
    }
    for (at, value) in [44, flags, show, u32::MAX, u32::MAX, u32::MAX, u32::MAX].into_iter().chain(NORMAL).enumerate() {
        m.write_u32(BUFFER + at as u32 * 4, value).unwrap();
    }
    assert_eq!(user(ctx, m, "SetWindowPlacement", &[W, BUFFER]), 1);
    let ask = |m: &mut DefProgram<'_>, name: &str| user(ctx, m, name, &[W]) != 0;
    let (iconic, zoomed, visible) = (ask(m, "IsIconic"), ask(m, "IsZoomed"), ask(m, "IsWindowVisible"));
    let at = rect(ctx, m);
    m.write_u32(BUFFER, 44).unwrap();
    user(ctx, m, "GetWindowPlacement", &[W, BUFFER]);
    let said: Vec<u32> = (1..11).map(|i| m.read_u32(BUFFER + i * 4).unwrap()).collect();
    assert_eq!(said[6..], NORMAL, "{state} {show} {flags}: the normal place");
    user(ctx, m, "ShowWindow", &[W, 9]);
    let restored = rect(ctx, m);
    user(ctx, m, "ShowWindow", &[W, 1]);
    assert_eq!(rect(ctx, m), NORMAL, "{state} {show} {flags}: SW_SHOWNORMAL after it");
    let code = match (iconic, zoomed, said[0], said[1]) {
        (true, false, 0, 2) if restored == NORMAL => "i",
        (true, false, 2, 2) if restored == max => "I",
        (false, true, 2, 3) if at == max && restored == NORMAL => "M",
        (false, false, 0, 1) if at == NORMAL && restored == NORMAL => "N",
        _ => return format!("iconic {iconic} zoomed {zoomed} at {at:?} said {said:?} restored {restored:?}"),
    };
    format!("{code}{}", if visible { "" } else { "h" })
}

/// Run 52737631525's "ask" lines: a window is not maximized yet while it
/// handles the first WM_GETMINMAXINFO, and is from WM_WINDOWPOSCHANGING
/// on; one with a caption, a sizing frame and a maximize box fills the
/// work area, WS_POPUP or not.
#[test]
fn a_window_is_maximized_only_after_it_was_asked_how_large() {
    for (style, fits) in [(0x00CF_0000, true), (0x80CF_0000, true), (0x86CF_0000, true), (0x8000_0000, false)] {
        for minimized in [false, true] {
            let ctx = ApiContext::default();
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.gui.screen = (1024, 768);
                shared.gui.windows.push(GuestWindow { hwnd: W, x: 40, y: 30, width: 500, height: 300, style, wndproc: PROGRAM_PROC, ..Default::default() });
            }
            let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
            let (ctx, m) = (&ctx, &mut program);
            user(ctx, m, "ShowWindow", &[W, if minimized { 2 } else { 1 }]);
            m.sent.clear();
            user(ctx, m, "ShowWindow", &[W, 3]);
            let states: Vec<(u32, (bool, bool))> = m.sent.iter().filter(|sent| [0x24, 0x46].contains(&sent.1)).map(|sent| (sent.1, sent.3)).take(2).collect();
            assert_eq!(states, [(0x24, (minimized, false)), (0x46, (false, true))], "{style:#x}");
            let work = work_area(&ctx.shared.borrow().gui);
            let [left, top, right, bottom] = rect(ctx, m).map(|v| v as i32);
            assert!(left <= 0 && top <= 0 && right >= 1024, "{style:#x}");
            // (The frame hangs over the edges, evenly.)
            assert_eq!(bottom + top == work.bottom + work.top, fits, "{style:#x}: {left} {top} {right} {bottom}");
        }
    }
}

/// A program without a frame of its own, as Audacity 4 and MuseScore 4:
/// maximized, it answers WM_NCCALCSIZE with the work area and
/// WM_GETMINMAXINFO with its own place.
struct Frameless<'a> {
    ctx: &'a ApiContext,
    memory: crate::win32::nt6::testing::Sparse,
    /// The rectangle each WM_NCCALCSIZE was given.
    asked: Vec<Rect>,
}

impl GuestMemory for Frameless<'_> {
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
        let (hwnd, msg, at) = (args[0], args[1], args[3]);
        let (place, maximized, work) = {
            let gui = &self.ctx.shared.borrow().gui;
            let w = gui.window(hwnd)?;
            (Rect::sized(w.x, w.y, w.width, w.height), w.maximized, work_area(gui))
        };
        match msg {
            WM_NCCALCSIZE => {
                let given = gdi::read_rect(self, at)?;
                self.asked.push(given);
                if maximized {
                    gdi::write_rect(self, at, work)?;
                }
                Some(0)
            }
            WM_GETMINMAXINFO if maximized => {
                for (index, value) in [work.width(), work.height(), place.left.abs(), place.top.abs(), work.width(), work.height()].into_iter().enumerate() {
                    self.write_u32(at + 8 + 4 * index as u32, value as u32)?;
                }
                Some(0)
            }
            _ => {
                let ctx = self.ctx;
                Some(def_window_proc(ctx, self, hwnd, msg, args[2], at))
            }
        }
    }
}

/// WM_NCCALCSIZE's rectangle is on the screen, so a work area answered
/// there is the client area, wherever the window's own corner is: Audacity
/// was drawn 8 pixels off the screen, a strip left at the right.
#[test]
fn a_frameless_programs_maximized_window_shows_its_client_area_on_the_work_area() {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.gui.screen = (1024, 768);
        shared.gui.windows.push(GuestWindow { hwnd: W, x: 40, y: 30, width: 500, height: 300, style: 0x86CF_0000, wndproc: PROGRAM_PROC, ..Default::default() });
    }
    let mut program = Frameless { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), asked: Vec::new() };
    let m = &mut program;
    set_window_pos(&ctx, m, W, 0, 50, 60, 600, 400, 0x4);
    assert_eq!(m.asked, [Rect::sized(50, 60, 600, 400)]);
    let work = work_area(&ctx.shared.borrow().gui);
    let client = || {
        let shared = ctx.shared.borrow();
        let w = shared.gui.window(W).unwrap();
        let (left, top, _, _) = nc_insets(w);
        let (width, height) = client_size(w);
        Rect::sized(w.x + left, w.y + top, width, height)
    };
    assert_eq!(client(), Rect::sized(50, 60, 600, 400));
    show_window(&ctx, m, W, 3);
    assert_eq!(client(), work);
    show_window(&ctx, m, W, 9);
    assert_eq!(client(), Rect::sized(50, 60, 600, 400));
}

#[test]
fn a_placement_is_where_the_window_goes_back_to_as_on_windows() {
    let mut apart = Vec::new();
    for (state, row) in WINDOWS {
        for (show, cell) in SHOWS.into_iter().zip(row.split(' ')) {
            let (plain, to_max) = cell.split_once('/').unwrap_or((cell, cell));
            for (flags, want) in [(0, plain), (2, to_max)] {
                let got = placed(state, show, flags);
                if got != want {
                    apart.push(format!("{state} show {show} flags {flags}: {got}, not {want}"));
                }
            }
        }
    }
    assert!(apart.is_empty(), "{}", apart.join("\n"));
}
