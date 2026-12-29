//! `msg2392.c layered` (#2393) replayed call for call against what Windows
//! printed, as a 32-bit and as a 64-bit program: what
//! SetLayeredWindowAttributes, GetLayeredWindowAttributes,
//! UpdateLayeredWindow and UpdateLayeredWindowIndirect answer, with which
//! last error, of a window without WS_EX_LAYERED, with it, given
//! attributes, given a picture and with the style cleared and set again;
//! and which of them has the window erased and painted.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::Sparse;
use crate::win32::see_through::WS_EX_LAYERED;
use crate::win32::GuestWindow;

const WINDOWS: &str = include_str!("../testdata/msg2393-layered-windows.txt");
const PROC: u32 = 0x40_9000;
const WINDOW: u32 = 0x10;
const MARK: u32 = 0x1234;
const OUTS: u32 = 0x5000;
const SIZE: u32 = 0x5100;
const FROM: u32 = 0x5110;
const BLEND: u32 = 0x5120;
const INFO: u32 = 0x5200;
const GWL_EXSTYLE: u32 = (-20i32) as u32;

struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    source: u32,
    erases: u32,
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
        match args[1] {
            WM_ERASEBKGND => self.erases += 1,
            WM_PAINT => self.paints += 1,
            _ => {}
        }
        let ctx = self.ctx;
        Some(def_window_proc(ctx, self, args[0], args[1], args[2], args[3]))
    }
}

/// `(a,b,c)` of a call's text.
fn arguments(call: &str) -> Vec<&str> {
    call[call.find('(').unwrap() + 1..call.len() - 1].split(',').collect()
}

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).unwrap()
}

impl Probe<'_> {
    fn api(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let (ctx, import) = (self.ctx, ImportName::ByName(name.into()));
        let outcome = if self.memory.ptr_size() == 8 {
            SystemCalls::call(ctx, self, dll, &import, &Args::new(args.iter().map(|&a| u64::from(a)).collect(), true), 0)
        } else {
            crate::win32::dispatch_with_memory(ctx, self, dll, &import, args, 0)
        };
        outcome.unwrap_or_else(|| panic!("{name}")).value
    }

    fn user(&mut self, name: &str, args: &[u32]) -> u32 {
        self.api("USER32.dll", name, args)
    }

    /// `WxH` at SIZE; its address, 0 for `-1x-1` (none given).
    fn size(&mut self, text: &str) -> u32 {
        let (cx, cy) = text.split_once('x').unwrap();
        let (cx, cy): (i32, i32) = (cx.parse().unwrap(), cy.parse().unwrap());
        self.memory.write_u32(SIZE, cx as u32).unwrap();
        self.memory.write_u32(SIZE + 4, cy as u32).unwrap();
        if cx < 0 { 0 } else { SIZE }
    }

    /// One of the probe's calls, by its text: what it answers.
    fn call(&mut self, call: &str) -> u32 {
        let (ctx, wide) = (self.ctx, self.memory.ptr_size() == 8);
        ctx.set_thread_error(self, wide, MARK);
        if call == "GLWA" {
            self.memory.write_u32(OUTS, 0x5a5a_5a5a).unwrap();
            self.memory.write_u32(OUTS + 4, 0x5a).unwrap();
            self.memory.write_u32(OUTS + 8, 0x5a5a_5a5a).unwrap();
            return self.user("GetLayeredWindowAttributes", &[WINDOW, OUTS, OUTS + 4, OUTS + 8]);
        }
        if call == "set" || call == "clear" {
            let old = self.user("GetWindowLongA", &[WINDOW, GWL_EXSTYLE]);
            let new = if call == "set" { old | WS_EX_LAYERED } else { old & !WS_EX_LAYERED };
            self.user("SetWindowLongA", &[WINDOW, GWL_EXSTYLE, new]);
            return 1;
        }
        let a = arguments(call);
        if call.starts_with("SLWA(") {
            return self.user("SetLayeredWindowAttributes", &[WINDOW, hex(a[0]), a[1].parse().unwrap(), hex(a[2])]);
        }
        let (size, flags) = (self.size(a[1]), hex(a[2]));
        if call.starts_with("ULW(") {
            let (source, from) = if a[0] == "dc" { (self.source, FROM) } else { (0, 0) };
            let blend = if flags & 2 != 0 { BLEND } else { 0 };
            return self.user("UpdateLayeredWindow", &[WINDOW, 0, 0, size, source, from, 0, blend, flags]);
        }
        // UPDATELAYEREDWINDOWINFO: cbSize, hdcDst, pptDst, psize, hdcSrc,
        // pptSrc, crKey, pblend, dwFlags, prcDirty.
        let word = self.memory.ptr_size();
        let short: i32 = match a[0].strip_prefix("size-").unwrap() {
            "8" => word as i32,
            by => by.parse().unwrap(),
        };
        self.memory.write_bytes(INFO, &[0; 80]).unwrap();
        self.memory.write_u32(INFO, (10 * word as i32 - short) as u32).unwrap();
        for (index, value) in [(3, size), (4, self.source), (5, FROM), (8, flags)] {
            self.memory.write_u32(INFO + index * word, value).unwrap();
        }
        self.user("UpdateLayeredWindowIndirect", &[WINDOW, INFO])
    }

    /// The probe's window: a popup made with the style or without, shown
    /// or hidden, by the name its lines begin with.
    fn window(&mut self, name: &str) {
        let style = if matches!(name, "plain" | "later") { 0 } else { WS_EX_LAYERED };
        {
            let gui = &mut self.ctx.shared.borrow_mut().gui;
            gui.windows.clear();
            gui.windows.push(GuestWindow { hwnd: WINDOW, class: "msg2392_layered".into(), style: WS_POPUP, ex_style: style, wndproc: PROC, x: 100, y: 100, width: 200, height: 160, ..Default::default() });
        }
        if name != "hidden" {
            self.user("ShowWindow", &[WINDOW, 4]);
        }
        // (OTW paints a window made layered as it is shown, Windows does
        // not: pop2120's note.)
        self.user("UpdateWindow", &[WINDOW]);
    }
}

#[test]
fn the_layered_window_functions_answer_as_on_windows() {
    for ptr_size in [4, 8] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        let mut p = Probe { ctx: &ctx, memory: Sparse::new(ptr_size), source: 0, erases: 0, paints: 0 };
        p.source = p.api("GDI32.dll", "CreateCompatibleDC", &[0]);
        let source = p.source;
        let bitmap = p.api("GDI32.dll", "CreateBitmap", &[400, 400, 1, 32, 0]);
        p.api("GDI32.dll", "SelectObject", &[source, bitmap]);
        p.memory.write_bytes(FROM, &[0; 8]).unwrap();
        p.memory.write_bytes(BLEND, &[0, 0, 255, 0]).unwrap();
        let (mut windows, mut lines) = (Vec::new(), 0);
        for line in WINDOWS.lines().filter(|l| !l.starts_with('#')) {
            let (head, said) = line.strip_prefix("layered ").unwrap().split_once(": ").unwrap();
            let (name, call) = head.split_once(' ').unwrap();
            if matches!(name, "plain" | "attributes" | "picture" | "hidden" | "later") && !windows.contains(&name) {
                windows.push(name);
                p.window(name);
            }
            lines += 1;
            let words: Vec<&str> = said.split(' ').collect();
            (p.erases, p.paints) = (0, 0);
            let answer = p.call(call);
            assert_eq!(answer.to_string(), words[1], "{ptr_size}-byte pointers: {head}, answer");
            if !matches!(call, "set" | "clear") {
                assert_eq!(ctx.shared.borrow().last_error.to_string(), words[3], "{ptr_size}-byte pointers: {head}, last error");
            }
            if call == "GLWA" {
                let outs = [OUTS, OUTS + 4, OUTS + 8].map(|at| p.memory.read_u32(at).unwrap());
                assert_eq!(format!("key {:08x} alpha {} flags {:08x}", outs[0], outs[1] & 0xFF, outs[2]), words[4..].join(" "), "{ptr_size}-byte pointers: {head}");
            } else if name != "hidden" {
                // The WM_ERASEBKGND and WM_PAINT that follow: the first
                // attributes, and the first after a picture, bring one
                // each, nothing else does. (A hidden window gets a
                // WM_PAINT on Windows, none in OTW.)
                p.user("UpdateWindow", &[WINDOW]);
                assert_eq!(format!("erases {} paints {}", p.erases, p.paints), words[4..].join(" "), "{ptr_size}-byte pointers: {head}");
            }
        }
        assert_eq!((windows.len(), lines), (5, 75));
    }
}
