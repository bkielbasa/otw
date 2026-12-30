//! `eraseflag3004.c` replayed (#3004): a pending background erase stays
//! when WM_SETREDRAW FALSE drops the update region it came with, and goes
//! with ValidateRect. NSIS invalidates its window without an erase after
//! that, and the picture of its welcome page stayed round every later one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::{View, WNDCLASS};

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
    paints: u32,
    erases: u32,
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
            self.paints += u32::from(hwnd == self.top);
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
        crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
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
        let create = |p: &mut Self, style: u32, w: u32, h: u32, parent: u32| p.api("CreateWindowExA", &[0, NAME, NAME, style, 0, 0, w, h, parent, 0, 0, 0]);
        let top = create(self, WS_POPUP | WS_VISIBLE, 200, 100, 0);
        let child = create(self, WS_CHILD | WS_VISIBLE, 150, 80, top);
        self.pump();
        (self.top, self.paints, self.erases) = (top, 0, 0);
        for step in steps.chars() {
            match step {
                'E' | 'I' => self.api("InvalidateRect", &[top, 0, u32::from(step == 'E')]),
                'V' => self.api("ValidateRect", &[top, 0]),
                '0' | '1' => self.api("SendMessageA", &[top, 0x000B, u32::from(step == '1'), 0]),
                'D' => self.api("DestroyWindow", &[child]),
                'H' => self.api("ShowWindow", &[child, 0]),
                'P' => {
                    self.pump();
                    0
                }
                _ => panic!("{step}"),
            };
        }
        let r = self.ctx.shared.borrow().gui.window(top).unwrap().update.bounds();
        self.pump();
        let line = format!("{steps}: update {} {} {} {}; paint {} erase {}", r.left, r.top, r.right, r.bottom, self.paints, self.erases);
        self.api("DestroyWindow", &[top]);
        self.pump();
        line
    }
}

#[test]
fn a_pending_erase_outlives_redraw_turned_off_as_on_windows() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut p = Probe { ctx: &ctx, memory: Sparse::new(4), top: 0, paints: 0, erases: 0 };
    p.memory.write_bytes(NAME, b"ef\0").unwrap();
    let class = View::new(&p.memory, &WNDCLASS, CLASS);
    class.set(&mut p, 1, PROC);
    // hbrBackground: COLOR_WINDOW + 1.
    class.set(&mut p, 7, 6);
    class.set(&mut p, 9, NAME);
    assert_ne!(p.api("RegisterClassA", &[CLASS]), 0);
    let windows: Vec<&str> = WINDOWS.lines().filter(|l| !l.starts_with('#')).collect();
    let otw: Vec<String> = windows.iter().map(|line| p.case(line.split(':').next().unwrap())).collect();
    assert_eq!(otw, windows);
}
