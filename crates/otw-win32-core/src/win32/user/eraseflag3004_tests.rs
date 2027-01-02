//! `eraseflag3004.c` replayed (#3004, #3042):
//! - a pending background erase stays when WM_SETREDRAW FALSE drops the
//!   update region it came with, and goes with ValidateRect (NSIS
//!   invalidates its window without an erase after that, and the picture
//!   of its welcome page stayed round every later one, #3004);
//! - a child destroyed or hidden while its parent's redraw is on erases
//!   the parent at once, so turning redraw off and on with no WM_PAINT
//!   afterwards still leaves the parent's background in the child's place
//!   (#3042).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::{PAINTSTRUCT, View, WNDCLASS};

const WINDOWS: &str = include_str!("../testdata/eraseflag3004-windows.txt");
const PROC: u32 = 0x40_9000;
const CLASS: u32 = 0x3000;
const NAME: u32 = 0x3100;
const PAINT: u32 = 0x3200;
const MESSAGE: u32 = 0x3400;

struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    top: u32,
    child: u32,
    black: u32,
    paints: u32,
    erases: u32,
    said: i32,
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
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROC);
        let (hwnd, msg) = (args[0], args[1]);
        self.erases += u32::from(hwnd == self.top && msg == WM_ERASEBKGND);
        if msg == WM_PAINT {
            let hdc = self.api("BeginPaint", &[hwnd, PAINT]);
            let ps = View::new(&self.memory, &PAINTSTRUCT, PAINT);
            if hwnd == self.top {
                self.paints += 1;
                self.said = ps.get32(self, 1) as i32;
            }
            if hwnd == self.child {
                let black = self.black;
                self.api("FillRect", &[hdc, ps.at(2), black]);
            }
            self.api("EndPaint", &[hwnd, PAINT]);
            return Some(0);
        }
        let ctx = self.ctx;
        Some(def_window_proc(ctx, self, hwnd, msg, args[2], args[3]))
    }
}

impl Probe<'_> {
    fn dll(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let ctx = self.ctx;
        crate::win32::dispatch_with_memory(ctx, self, dll, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    fn api(&mut self, name: &str, args: &[u32]) -> u32 {
        self.dll("USER32.dll", name, args)
    }

    fn gdi(&mut self, name: &str, args: &[u32]) -> u32 {
        self.dll("GDI32.dll", name, args)
    }

    fn pump(&mut self) {
        for _ in 0..200 {
            if self.api("PeekMessageA", &[MESSAGE, 0, 0, 0, 1]) == 0 {
                break;
            }
            self.api("DispatchMessageA", &[MESSAGE]);
        }
    }

    /// One case's line, as the probe prints it.
    fn case(&mut self, steps: &str) -> String {
        let top = self.api("CreateWindowExA", &[WS_EX_TOPMOST, NAME, NAME, WS_POPUP | WS_VISIBLE, 50, 50, 200, 100, 0, 0, 0, 0]);
        let child = self.api("CreateWindowExA", &[0, NAME, NAME, WS_CHILD | WS_VISIBLE, 0, 0, 150, 80, top, 0, 0, 0]);
        (self.top, self.child) = (top, child);
        self.pump();
        (self.paints, self.erases, self.said) = (0, 0, -1);
        for step in steps.chars() {
            match step {
                'E' | 'I' => self.api("InvalidateRect", &[top, 0, u32::from(step == 'E')]),
                'V' => self.api("ValidateRect", &[top, 0]),
                'N' => self.api("RedrawWindow", &[top, 0, 0, 0x08 | 0x20]),
                '0' | '1' => self.api("SendMessageA", &[top, 0x000B, u32::from(step == '1'), 0]),
                'D' => {
                    self.child = 0;
                    self.api("DestroyWindow", &[child])
                }
                'H' => self.api("ShowWindow", &[child, 0]),
                'S' => self.api("SetWindowPos", &[child, 0, 0, 0, 0, 0, 0x97]),
                'P' => {
                    self.pump();
                    0
                }
                _ => panic!("{step}"),
            };
        }
        let r = self.ctx.shared.borrow().gui.window(top).unwrap().update.bounds();
        self.pump();
        let dc = self.api("GetDC", &[0]);
        let pixel = self.gdi("GetPixel", &[dc, 60, 60]);
        self.api("ReleaseDC", &[0, dc]);
        let line = format!("{steps}: update {} {} {} {}; paint {} erase {} fErase {} pixel {pixel:06x}", r.left, r.top, r.right, r.bottom, self.paints, self.erases, self.said);
        self.api("DestroyWindow", &[top]);
        self.pump();
        line
    }
}

fn probe(ctx: &ApiContext) -> Probe<'_> {
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut p = Probe { ctx, memory: Sparse::new(4), top: 0, child: 0, black: 0, paints: 0, erases: 0, said: -1 };
    let white = p.gdi("GetStockObject", &[0]);
    p.black = p.gdi("GetStockObject", &[4]);
    p.memory.write_bytes(NAME, b"ef\0").unwrap();
    let class = View::new(&p.memory, &WNDCLASS, CLASS);
    class.set(&mut p, 1, PROC);
    class.set(&mut p, 7, white);
    class.set(&mut p, 9, NAME);
    assert_ne!(p.api("RegisterClassA", &[CLASS]), 0);
    p
}

#[test]
fn a_pending_erase_outlives_redraw_turned_off_as_on_windows() {
    let ctx = ApiContext::default();
    let mut p = probe(&ctx);
    let windows: Vec<&str> = WINDOWS.lines().filter(|l| !l.starts_with('#')).collect();
    let otw: Vec<String> = windows.iter().map(|line| p.case(line.split(':').next().unwrap())).collect();
    assert_eq!(otw, windows);
}

#[test]
fn a_hidden_childs_place_is_erased_before_redraw_is_turned_off_and_on() {
    let ctx = ApiContext::default();
    let mut p = probe(&ctx);
    assert_eq!(p.case("H01"), "H01: update 0 0 0 0; paint 0 erase 1 fErase -1 pixel ffffff");
    assert_eq!(p.case("HVI"), "HVI: update 0 0 200 100; paint 1 erase 1 fErase 0 pixel ffffff");
    assert_eq!(p.case("0H1"), "0H1: update 0 0 0 0; paint 0 erase 0 fErase -1 pixel 000000");
    assert_eq!(p.case("S01"), "S01: update 0 0 0 0; paint 0 erase 1 fErase -1 pixel ffffff");
    assert_eq!(p.case("0S1"), "0S1: update 0 0 0 0; paint 0 erase 0 fErase -1 pixel 000000");
}
