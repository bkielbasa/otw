//! `msg2392.c hide` (#2392) replayed step for step against what Windows
//! printed, as a 32-bit and as a 64-bit program: the active window hidden
//! by SetWindowPos or DeferWindowPos stays active, with the focus and the
//! foreground, and is shown again with no activation; ShowWindow's SW_HIDE
//! hands all of it to the other window, as destroying the hidden one does.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::{View, WINDOWPOS, WNDCLASS};

const WINDOWS: &str = include_str!("../testdata/msg2392-hide-windows.txt");
const PROC: u32 = 0x40_9000;
const CLASS: u32 = 0x3000;
const NAME: u32 = 0x3100;
const KEEP: u32 = 0x3;
const NOZORDER: u32 = 0x4;
const NOACTIVATE: u32 = 0x10;
const SHOW: u32 = 0x40;
const HIDE: u32 = 0x80;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;

struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    trail: String,
    a: u32,
    b: u32,
}

impl GuestMemory for Probe<'_> {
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
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROC);
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        let at = format!(" {}:{msg:04x}", self.name(hwnd));
        let text = match msg {
            WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED => {
                let view = View::new(&self.memory, &WINDOWPOS, lparam);
                format!("{at}[{:08x}]", view.get32(self, 6))
            }
            WM_ACTIVATE => format!("{at}({wparam:x},{})", self.name(lparam)),
            WM_SETFOCUS | WM_KILLFOCUS => format!("{at}({})", self.name(wparam)),
            WM_NCACTIVATE | WM_ACTIVATEAPP | WM_SHOWWINDOW => format!("{at}({wparam:x})"),
            _ => String::new(),
        };
        self.trail.push_str(&text);
        let ctx = self.ctx;
        Some(def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

impl Probe<'_> {
    fn name(&self, hwnd: u32) -> &'static str {
        match hwnd {
            0 => "none",
            _ if hwnd == self.a => "A",
            _ if hwnd == self.b => "B",
            _ => "other",
        }
    }

    fn api(&mut self, name: &str, args: &[u32]) -> u32 {
        let (ctx, import) = (self.ctx, ImportName::ByName(name.into()));
        let outcome = if self.memory.ptr_size() == 8 {
            SystemCalls::call(ctx, self, "USER32.dll", &import, &Args::new(args.iter().map(|&a| u64::from(a)).collect(), true), 0)
        } else {
            crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", &import, args, 0)
        };
        outcome.unwrap_or_else(|| panic!("{name}")).value
    }

    fn create(&mut self, style: u32, x: u32, owner: u32) -> u32 {
        let hwnd = self.api("CreateWindowExA", &[0, NAME, NAME, style, x, 100, 200, 200, owner, 0, 0, 0]);
        assert_ne!(hwnd, 0);
        hwnd
    }

    fn state(&mut self) -> String {
        let (active, focus, foreground) = (self.api("GetActiveWindow", &[]), self.api("GetFocus", &[]), self.api("GetForegroundWindow", &[]));
        let visible = [self.a, self.b].map(|w| u32::from(w != 0 && self.api("IsWindowVisible", &[w]) != 0));
        format!("active {} focus {} foreground {} visible {}{}", self.name(active), self.name(focus), self.name(foreground), visible[0], visible[1])
    }

    fn messages(&mut self) -> String {
        let trail = core::mem::take(&mut self.trail);
        format!("messages{}", if trail.is_empty() { " none" } else { &trail })
    }

    /// The probe's `hide_one` by its case's name: its lines.
    fn case(&mut self, what: &str) -> Vec<(String, String)> {
        let (first, how) = what.split_once('-').unwrap();
        let popup = how.starts_with("popup-");
        let how = how.trim_start_matches("popup-");
        let flags = KEEP
            | match how {
                "pos-nozorder" => NOZORDER,
                "pos-both" => NOZORDER | NOACTIVATE,
                _ => 0,
            };
        let mut out = Vec::new();
        (self.a, self.b) = (0, 0);
        if first != "alone" {
            self.b = self.create(WS_OVERLAPPEDWINDOW, 300, 0);
            let b = self.b;
            self.api("ShowWindow", &[b, 5]);
        }
        let style = match (first, popup) {
            ("owned", _) => WS_POPUP | WS_CAPTION,
            (_, true) => WS_POPUP,
            _ => WS_OVERLAPPEDWINDOW,
        };
        let owner = if first == "owned" { self.b } else { 0 };
        self.a = self.create(style, 100, owner);
        let a = self.a;
        self.api("ShowWindow", &[a, 5]);
        self.api("SetForegroundWindow", &[a]);
        out.push(("before".to_string(), self.state()));
        self.trail.clear();
        let place = |p: &mut Self, flags: u32| match how {
            "show" => u32::from(p.api("ShowWindow", &[a, if flags & SHOW != 0 { 5 } else { 0 }]) != 0),
            "defer" if flags & HIDE != 0 => {
                let batch = p.api("BeginDeferWindowPos", &[1]);
                let batch = p.api("DeferWindowPos", &[batch, a, 0, 0, 0, 0, 0, flags]);
                p.api("EndDeferWindowPos", &[batch])
            }
            _ => p.api("SetWindowPos", &[a, 0, 0, 0, 0, 0, flags]),
        };
        let done = place(self, flags | HIDE);
        out.push(("call".into(), format!("ret {done} {}", self.messages())));
        out.push(("after".into(), self.state()));
        place(self, flags | SHOW);
        out.push(("shown again".into(), self.messages()));
        out.push(("shown".into(), self.state()));
        place(self, flags | HIDE);
        self.trail.clear();
        self.api("DestroyWindow", &[a]);
        out.push(("destroyed hidden".into(), self.messages()));
        self.a = 0;
        out.push(("destroyed".into(), self.state()));
        out
    }
}

fn run(ptr_size: u32, what: &str) -> Vec<(String, String)> {
    let pid = crate::win32::kobj::with(|k| k.new_pid(1, false));
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        (shared.pid, shared.x64, shared.gui.screen) = (pid, ptr_size == 8, (1024, 768));
    }
    let mut p = Probe { ctx: &ctx, memory: Sparse::new(ptr_size), trail: String::new(), a: 0, b: 0 };
    p.memory.write_bytes(NAME, b"msg2392\0").unwrap();
    let class = View::new(&p.memory, &WNDCLASS, CLASS);
    class.set(&mut p, 1, PROC);
    class.set(&mut p, 9, NAME);
    assert_ne!(p.api("RegisterClassA", &[CLASS]), 0);
    let out = p.case(what);
    crate::win32::kobj::with(|k| k.end(pid, 0));
    out
}

#[test]
fn the_active_window_hidden_by_set_window_pos_stays_active() {
    let mut cases: Vec<&str> = Vec::new();
    let lines: Vec<(&str, &str, &str)> = WINDOWS
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|line| {
            let (head, said) = line.strip_prefix("hide ").unwrap().split_once(": ").unwrap();
            let (what, step) = head.split_once(' ').unwrap();
            (what, step, said)
        })
        .collect();
    for (what, _, _) in &lines {
        if !cases.contains(what) {
            cases.push(what);
        }
    }
    assert_eq!((cases.len(), lines.len()), (8, 49));
    for ptr_size in [4, 8] {
        for case in &cases {
            let out = run(ptr_size, case);
            for (_, step, said) in lines.iter().filter(|l| l.0 == *case) {
                let got = &out.iter().find(|(s, _)| s == step).unwrap_or_else(|| panic!("{step}")).1;
                assert_eq!(got, said, "{ptr_size}-byte pointers: {case} {step}");
            }
        }
    }
}
