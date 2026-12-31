//! Which window is under the pointer (#2710), against Windows' answers:
//! testdata/hit2710-windows.txt, the probe `hit2710.c`. The probe's
//! windows are made again, their procedures print what its `heard` prints,
//! and every kept line is compared, for a 32-bit and a 64-bit program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

mod user_test_env {
    #![allow(unused_imports)]
    pub use crate::kernel::pe::ImportName;
    pub use crate::win32::gdi::{read_rect, sys_color, DcTarget, SYSBRUSH_BASE};
    pub use crate::win32::gfx::{Rect, Region, Rgb, Surface, Target};
    pub use crate::win32::user::*;
    pub use crate::win32::{caret, read_cstr, ApiContext, ApiOutcome, GuestClass, GuestHook, GuestMemory, GuestMessage, GuestTimer, GuestWindow, GuiState, RawInput, SharedState};
}
#[allow(unused_imports)]
use user_test_env::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;

const KEPT: &str = include_str!("../testdata/hit2710-windows.txt");
const PROC: u32 = 0x0040_1000;
const P: u32 = 0x110;
const NAMES: [u32; 3] = [0x120, 0x130, 0x140];
/// The point: 100,60 of P's client area, P at 100,100.
const AT: (i32, i32) = (200, 160);
const ME: u32 = 1;
const OTHER: u32 = 2;

/// One window of a case, as the probe's `Spec`.
#[derive(Clone, Copy, Debug)]
struct Spec {
    name: &'static str,
    parent: u32,
    ex: u32,
    /// What it answers to WM_NCHITTEST, when that is not its class's.
    answer: Option<i32>,
    disabled: bool,
    hidden: bool,
    /// A window region without the point.
    region: bool,
    thread: u32,
}

fn spec(name: &'static str, parent: u32) -> Spec {
    Spec { name, parent, ex: 0, answer: None, disabled: false, hidden: false, region: false, thread: ME }
}

/// The probe's CASES, the topmost window first.
fn case(name: &str) -> Vec<Spec> {
    let s = spec;
    let (first, second) = (NAMES[0], NAMES[1]);
    let through = Some(HTTRANSPARENT);
    let clear = crate::win32::see_through::WS_EX_TRANSPARENT;
    let under = s("under", P);
    match name {
        "group over button" => vec![s("group", P), under],
        "button over group" => vec![s("push", P), s("group", P)],
        "group alone" => vec![s("group", P)],
        "disabled group over button" => vec![Spec { disabled: true, ..s("group", P) }, under],
        "hidden group over button" => vec![Spec { hidden: true, ..s("group", P) }, under],
        "static over button" | "notify static over button" => vec![s("static", P), under],
        "own transparent over button" => vec![Spec { answer: through, ..s("own", P) }, under],
        "two transparent over button" => vec![Spec { answer: through, ..s("own", P) }, s("group", P), under],
        "own nowhere over button" => vec![Spec { answer: Some(HTNOWHERE), ..s("own", P) }, under],
        "own error over button" => vec![Spec { answer: Some(HTERROR), ..s("own", P) }, under],
        "ws_ex_transparent over button" => vec![Spec { ex: clear, ..s("own", P) }, under],
        "ws_ex_transparent group over button" => vec![Spec { ex: clear, ..s("group", P) }, under],
        "disabled own over button" => vec![Spec { disabled: true, ..s("own", P) }, under],
        "disabled own alone" => vec![Spec { disabled: true, ..s("own", P) }],
        "disabled hidden own over button" => vec![Spec { disabled: true, hidden: true, ..s("own", P) }, under],
        "region without the point over button" => vec![Spec { region: true, ..s("own", P) }, under],
        "group over disabled button" => vec![s("group", P), Spec { disabled: true, ..under }],
        "group over disabled button over own" => vec![s("group", P), Spec { disabled: true, ..under }, s("own", P)],
        "group over hidden button" => vec![s("group", P), Spec { hidden: true, ..under }],
        "group over panel with button" => vec![s("group", P), s("panel", P), s("under", second)],
        "group over disabled panel with button" => vec![s("group", P), Spec { disabled: true, ..s("panel", P) }, s("under", second)],
        "group in panel over button" => vec![s("panel", P), s("group", first), under],
        "group in transparent panel over button" => vec![Spec { answer: through, ..s("panel", P) }, s("group", first), under],
        "button in transparent panel over own" => vec![Spec { answer: through, ..s("panel", P) }, s("inside", first), s("own", P)],
        "button in disabled panel over own" => vec![Spec { disabled: true, ..s("panel", P) }, s("inside", first), s("own", P)],
        "disabled button in panel over own" => vec![s("panel", P), Spec { disabled: true, ..s("inside", first) }, s("own", P)],
        "group with button inside" => vec![s("group", P), s("inside", first), s("own", P)],
        "another thread's transparent over button" => vec![Spec { answer: through, thread: OTHER, ..s("other", P) }, under],
        "group over another thread's own" => vec![s("group", P), Spec { thread: OTHER, ..s("other", P) }],
        "transparent popup over button" => vec![Spec { answer: through, ..s("popup", 0) }, under],
        "disabled popup over button" => vec![Spec { disabled: true, ..s("popup", 0) }, under],
        "group in a transparent popup over button" => vec![Spec { answer: through, ..s("popup", 0) }, s("group", first), under],
        _ => panic!("{name}"),
    }
}

/// The control a window of the probe is, and its style; None for one of
/// the probe's own class.
fn control(name: &str, notify: bool) -> Option<(&'static str, &'static str, u32)> {
    match name {
        "group" => Some(("Button", "OTW_ButtonProc", 7)),
        "under" | "push" | "inside" => Some(("Button", "OTW_ButtonProc", 0)),
        "static" => Some(("Static", "OTW_StaticProc", if notify { 0x100 } else { 0 })),
        _ => None,
    }
}

struct Program<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    specs: Vec<Spec>,
    notify: bool,
    heard: Vec<String>,
}

impl Program<'_> {
    fn name(&self, hwnd: u32) -> &'static str {
        match hwnd {
            0 => "0",
            P => "P",
            _ => NAMES.iter().position(|&n| n == hwnd).map_or("?", |i| self.specs[i].name),
        }
    }

    fn note(&mut self, line: String) {
        if self.heard.last() != Some(&line) {
            self.heard.push(line);
        }
    }

    /// The probe's `show`: what was heard since the last one.
    fn show(&mut self, what: &str) -> String {
        let heard = core::mem::take(&mut self.heard);
        heard.iter().fold(format!("  {what}:"), |line, text| line + " " + text)
    }

    /// The messages routed, given to their windows.
    fn input(&mut self, event: RawInput) {
        let ctx = self.ctx;
        route_input(ctx, self, event);
        loop {
            let Some(m) = ctx.shared.borrow_mut().gui.queue.pop_front() else { break };
            self.call_guest(PROC, &[m.hwnd, m.message, m.wparam, m.lparam]);
        }
    }
}

impl GuestMemory for Program<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        ME
    }
    fn has_host(&self) -> bool {
        true
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROC);
        let ctx = self.ctx;
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        let who = self.name(hwnd);
        let code = i32::from(lparam as i16);
        match msg {
            WM_SETCURSOR => self.note(format!("{who}:cursor={code}")),
            WM_MOUSEACTIVATE => self.note(format!("{who}:activate={code}")),
            WM_PARENTNOTIFY if wparam & 0xFFFF == WM_LBUTTONDOWN => self.note(format!("{who}:parentnotify")),
            WM_MOUSEMOVE => self.note(format!("{who}:move")),
            WM_LBUTTONDOWN => self.note(format!("{who}:down")),
            WM_MOUSEWHEEL => self.note(format!("{who}:wheel")),
            WM_NCMOUSEMOVE => self.note(format!("{who}:ncmove={wparam}")),
            WM_NCLBUTTONDOWN => self.note(format!("{who}:ncdown={wparam}")),
            _ => {}
        }
        let spec = NAMES.iter().position(|&n| n == hwnd).map(|i| self.specs[i]);
        let result = match control(who, self.notify) {
            Some((_, proc, _)) => crate::win32::user::builtin_proc(ctx, self, proc, args),
            None => def_window_proc(ctx, self, hwnd, msg, wparam, lparam),
        };
        if msg == WM_NCHITTEST {
            let answer = spec.and_then(|s| s.answer).unwrap_or(result as i32);
            self.note(format!("{who}:hit={answer}"));
            return Some(answer as u32);
        }
        Some(result)
    }
}

/// The probe's windows for a case, bottom to top.
fn windows(case: &str, specs: &[Spec]) -> Vec<GuestWindow> {
    let top = GuestWindow { hwnd: P, class: "hit2710".into(), style: WS_POPUP | WS_VISIBLE, visible: true, x: 100, y: 100, width: 400, height: 300, wndproc: PROC, thread: ME, ..Default::default() };
    let mut made = vec![top];
    for (i, s) in specs.iter().enumerate().rev() {
        let (class, style) = control(s.name, case.starts_with("notify")).map_or(("hit2710", 0), |(class, _, style)| (class, style));
        let (x, y) = match s.parent {
            0 => (120, 120),
            P => (20, 20),
            _ => (0, 0),
        };
        let kind = if s.parent == 0 { WS_POPUP } else { WS_CHILD };
        made.push(GuestWindow {
            hwnd: NAMES[i],
            class: class.into(),
            style: style | kind | if s.hidden { 0 } else { WS_VISIBLE },
            ex_style: s.ex,
            parent: s.parent,
            visible: !s.hidden,
            disabled: s.disabled,
            region: s.region.then(|| crate::win32::gfx::Region::from_rect(Rect::new(0, 0, 10, 10))),
            x,
            y,
            width: 160,
            height: 90,
            wndproc: PROC,
            thread: s.thread,
            ..Default::default()
        });
    }
    made
}

fn replay(x64: bool) {
    let mut checked = 0;
    let mut lines = KEPT.lines().filter(|l| !l.starts_with('#')).peekable();
    while let Some(line) = lines.next() {
        let Some(name) = line.strip_prefix("case ") else { continue };
        let specs = case(name);
        let kept: Vec<&str> = core::iter::from_fn(|| lines.next_if(|l| l.starts_with("  "))).collect();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut p = Program { ctx: &ctx, memory: Sparse::new(if x64 { 8 } else { 4 }), specs: specs.clone(), notify: name.starts_with("notify"), heard: Vec::new() };
        let fresh = |ctx: &ApiContext| {
            let gui = &mut ctx.shared.borrow_mut().gui;
            gui.windows = windows(name, &specs);
            gui.active_hwnd = P;
            gui.capture = 0;
            gui.queue.clear();
        };
        let api = |p: &mut Program, function: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, p, "USER32.dll", &ImportName::ByName(function.into()), args, 0).unwrap().value;
        for expected in kept {
            fresh(&ctx);
            p.heard.clear();
            let what = expected.trim_start().split([' ', ':']).next().unwrap();
            let event = match what {
                "wfp" => {
                    let got = api(&mut p, "WindowFromPoint", &[AT.0 as u32, AT.1 as u32]);
                    let what = format!("wfp {}", p.name(got));
                    assert_eq!(p.show(&what), expected, "{name} (x64 {x64})");
                    checked += 1;
                    continue;
                }
                "cwfp" => {
                    let mut got = format!("  cwfp {}", { let h = api(&mut p, "ChildWindowFromPoint", &[P, 100, 60]); p.name(h) });
                    for flags in 0..8 {
                        let hwnd = api(&mut p, "ChildWindowFromPointEx", &[P, 100, 60, flags]);
                        got += &format!(" {flags}={}", p.name(hwnd));
                    }
                    let real = api(&mut p, "RealChildWindowFromPoint", &[P, 100, 60]);
                    got += &format!(" real {}", p.name(real));
                    assert_eq!(got + &p.show(""), expected, "{name} (x64 {x64})");
                    checked += 1;
                    continue;
                }
                "move" => RawInput::Move { x: AT.0, y: AT.1 },
                "down" => RawInput::Button { x: AT.0, y: AT.1, button: 0, down: true },
                "wheel" => RawInput::Wheel { x: AT.0, y: AT.1, delta: 120, horizontal: false },
                _ => panic!("{expected}"),
            };
            p.input(event);
            assert_eq!(p.show(what), expected, "{name} (x64 {x64})");
            checked += 1;
        }
    }
    assert_eq!(checked, 81);
}

#[test]
fn a_32_bit_program_finds_the_window_under_the_pointer_as_on_windows() {
    replay(false);
}

#[test]
fn a_64_bit_program_finds_the_window_under_the_pointer_as_on_windows() {
    replay(true);
}

/// What each kind of button and static answers to WM_NCHITTEST along its
/// height, in the probe's `hits` lines.
#[test]
fn a_group_box_lets_the_mouse_through_and_the_other_buttons_do_not() {
    let mut checked = 0;
    for line in KEPT.lines().filter_map(|l| l.strip_prefix("hits ")) {
        let (kind, answers) = line.split_once(": ").unwrap();
        let (class, proc, style) = match kind {
            "button push" => ("Button", "OTW_ButtonProc", 0),
            "button check" => ("Button", "OTW_ButtonProc", 3),
            "button radio" => ("Button", "OTW_ButtonProc", 9),
            "button group" => ("Button", "OTW_ButtonProc", 7),
            "button group notify" => ("Button", "OTW_ButtonProc", 0x4007),
            "button user" => ("Button", "OTW_ButtonProc", 8),
            "button pushbox" => ("Button", "OTW_ButtonProc", 10),
            "button ownerdraw" => ("Button", "OTW_ButtonProc", 11),
            "button disabled group" => ("Button", "OTW_ButtonProc", 0x0800_0007),
            "static left" => ("Static", "OTW_StaticProc", 0),
            "static icon" => ("Static", "OTW_StaticProc", 3),
            "static etched" => ("Static", "OTW_StaticProc", 0x12),
            "static left notify" => ("Static", "OTW_StaticProc", 0x100),
            _ => panic!("{kind}"),
        };
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: P, visible: true, x: 100, y: 100, width: 400, height: 300, ..Default::default() });
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: NAMES[0], class: class.into(), parent: P, style: style | WS_CHILD | WS_VISIBLE, visible: true, disabled: style & 0x0800_0000 != 0, x: 20, y: 20, width: 160, height: 90, ..Default::default() });
        let mut got = Vec::new();
        let mut before = 99;
        for y in -1..=90 {
            let hit = crate::win32::user::builtin_proc(&ctx, &mut memory, proc, &[NAMES[0], WM_NCHITTEST, 0, make_long(200, 120 + y)]) as i32;
            if hit != before {
                got.push(format!("{y}:{hit}"));
            }
            before = hit;
        }
        assert_eq!(got.join(" "), answers, "{kind}");
        checked += 1;
    }
    assert_eq!(checked, 13);
}
