//! `redraw2901.c` (#2901) replayed: what InvalidateRect, UpdateWindow,
//! RedrawWindow and the message loop do while WM_SETREDRAW has taken
//! WS_VISIBLE from a window or from one above it
//! (`testdata/redraw2901-windows.txt`: Server 2025 and 2022, x64 and x86
//! alike, run 52648500686). Its `hide` rounds are for comparison and are
//! not replayed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::{View, WNDCLASS};

const WINDOWS: &str = include_str!("../testdata/redraw2901-windows.txt");
const PROC: u32 = 0x40_9000;
const CLASS: u32 = 0x3000;
const NAME: u32 = 0x3100;
const PAINT: u32 = 0x3200;
const MESSAGE: u32 = 0x3400;

struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    watched: u32,
    paints: u32,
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
        let (hwnd, msg) = (args[0], args[1]);
        if msg == WM_PAINT {
            self.paints += u32::from(hwnd == self.watched);
            self.api("BeginPaint", &[hwnd, PAINT]);
            self.api("EndPaint", &[hwnd, PAINT]);
            return Some(0);
        }
        let ctx = self.ctx;
        Some(def_window_proc(ctx, self, hwnd, msg, args[2], args[3]))
    }
}

impl Probe<'_> {
    fn api(&mut self, name: &str, args: &[u32]) -> u32 {
        let ctx = self.ctx;
        let import = ImportName::ByName(name.into());
        let outcome = if self.memory.ptr_size() == 8 {
            let wide = args.iter().map(|&a| u64::from(a)).collect();
            SystemCalls::call(ctx, self, "USER32.dll", &import, &Args::new(wide, true), 0)
        } else {
            crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", &import, args, 0)
        };
        outcome.unwrap_or_else(|| panic!("{name}")).value
    }

    fn pump(&mut self) {
        for _ in 0..200 {
            if self.api("PeekMessageA", &[MESSAGE, 0, 0, 0, 1]) == 0 {
                break;
            }
            self.api("DispatchMessageA", &[MESSAGE]);
        }
    }

    fn say(&mut self, out: &mut Vec<String>, step: &str, result: u32) {
        let pending = u32::from(self.api("GetUpdateRect", &[self.watched, 0, 0]) != 0);
        out.push(format!("  {step:<22} paints={} result={result} pending={pending}", self.paints));
        self.paints = 0;
    }

    fn ask(&mut self, out: &mut Vec<String>, when: &str) {
        let ok = self.api("UpdateWindow", &[self.watched]);
        self.say(out, &format!("{when} UpdateWindow"), ok);
        // RDW_INVALIDATE | RDW_UPDATENOW.
        let ok = self.api("RedrawWindow", &[self.watched, 0, 0, 0x101]);
        self.say(out, &format!("{when} RedrawWindow"), ok);
        self.pump();
        self.say(out, &format!("{when} pump"), 0);
    }

    fn create(&mut self, style: u32, size: u32, parent: u32) -> u32 {
        self.api("CreateWindowExA", &[0, NAME, NAME, style, 0, 0, size, size, parent, 0, 0, 0])
    }

    fn round(&mut self, out: &mut Vec<String>, target: usize, before: bool) {
        let t = self.create(WS_POPUP | WS_VISIBLE, 200, 0);
        let p = self.create(WS_CHILD | WS_VISIBLE, 150, t);
        let c = self.create(WS_CHILD | WS_VISIBLE, 100, p);
        assert!(t != 0 && p != 0 && c != 0);
        self.watched = c;
        let off = [t, p, c][target];
        self.pump();
        self.api("UpdateWindow", &[c]);
        self.paints = 0;
        out.push(format!("redraw off={} {}", ["t", "p", "c"][target], if before { "before" } else { "after" }));
        if before {
            self.api("InvalidateRect", &[c, 0, 1]);
            self.say(out, "InvalidateRect", 0);
        }
        self.api("SendMessageA", &[off, WM_SETREDRAW, 0, 0]);
        let visible = self.api("IsWindowVisible", &[c]);
        self.say(out, "off", visible);
        if !before {
            self.api("InvalidateRect", &[c, 0, 1]);
            self.say(out, "InvalidateRect", 0);
        }
        self.ask(out, "off");
        self.api("SendMessageA", &[off, WM_SETREDRAW, 1, 0]);
        let visible = self.api("IsWindowVisible", &[c]);
        self.say(out, "on", visible);
        self.ask(out, "on");
        self.api("DestroyWindow", &[t]);
        self.pump();
    }
}

fn run(ptr_size: u32) -> Vec<String> {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = ptr_size == 8;
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut p = Probe { ctx: &ctx, memory: Sparse::new(ptr_size), watched: 0, paints: 0 };
    p.memory.write_bytes(NAME, b"redraw2901\0").unwrap();
    let class = View::new(&p.memory, &WNDCLASS, CLASS);
    class.set(&mut p, 1, PROC);
    class.set(&mut p, 9, NAME);
    assert_ne!(p.api("RegisterClassA", &[CLASS]), 0);
    let mut out = Vec::new();
    for target in 0..3 {
        for before in [false, true] {
            p.round(&mut out, target, before);
        }
    }
    out
}

#[test]
fn nothing_is_painted_while_redraw_is_off() {
    let windows: Vec<&str> = WINDOWS.lines().skip_while(|l| l.starts_with('#')).take_while(|l| !l.starts_with("hide ")).collect();
    for ptr_size in [4, 8] {
        let otw = run(ptr_size);
        let apart: Vec<String> = windows
            .iter()
            .zip(&otw)
            .enumerate()
            .filter(|(_, (w, o))| *w != o)
            .map(|(i, (w, o))| format!("line {i}\n  Windows: {w}\n  OTW:     {o}"))
            .collect();
        assert!(apart.is_empty(), "{ptr_size}: {} lines apart\n{}", apart.len(), apart.join("\n"));
        assert_eq!(windows.len(), otw.len(), "{ptr_size}");
    }
}
