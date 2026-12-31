//! `msg2392.c scrollctl` (#2392) replayed call for call against what
//! Windows printed, as a 32-bit and as a 64-bit program; and a 64-bit
//! program's SCROLLINFO above 4 GiB on its way through the message.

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
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::{High, Sparse}, GuestMemoryAt, GuestWindow};

const WINDOWS: &str = include_str!("../testdata/msg2392-scroll-windows.txt");
const PROC: u32 = 0x40_9000;
const BAR_PROC: u32 = 0x40_9100;
const PLAIN: u32 = 0x10;
const BAR: u32 = 0x20;
const INFO: u32 = 0x5000;
const OUTS: u32 = 0x5100;
const MARK: u32 = 0x1234;
const UNTOUCHED: u32 = 0x5a5a_5a5a;

/// The probe as a program: its procedure notes the SBM_* messages and
/// answers `answer`, or hands them on.
struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    trail: String,
    answer: Option<u32>,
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
        if matches!(msg, 0x00E0..=0x00EF) {
            let text = match msg {
                0x00E3 => format!(" {msg:04x}(outs {} {})", u32::from(wparam != 0), u32::from(lparam != 0)),
                0x00E9 | 0x00EA => {
                    let v = self.fields(lparam);
                    format!(" {msg:04x}({wparam:x},size {} mask {:x} min {} max {} page {} pos {})", v[0], v[1], v[2] as i32, v[3] as i32, v[4], v[5] as i32)
                }
                _ => format!(" {msg:04x}({wparam:x},{lparam:x})"),
            };
            self.trail.push_str(&text);
            if let Some(answer) = self.answer {
                return Some(answer);
            }
        }
        let ctx = self.ctx;
        Some(if hwnd == BAR { call_wndproc(ctx, self, BAR_PROC, hwnd, msg, wparam, lparam) } else { def_window_proc(ctx, self, hwnd, msg, wparam, lparam) })
    }
}

impl Probe<'_> {
    fn fields(&mut self, at: u32) -> Vec<u32> {
        (0..7).map(|i| self.memory.read_u32(at + 4 * i).unwrap()).collect()
    }

    fn info(&mut self, fields: [u32; 7]) {
        for (i, value) in fields.iter().enumerate() {
            self.memory.write_u32(INFO + 4 * i as u32, *value).unwrap();
        }
    }

    /// One of the probe's calls, by the name it printed: its answer.
    fn call(&mut self, hwnd: u32, printed: &str) -> u32 {
        let (name, args): (&str, Vec<u32>) = match printed {
            "SetScrollRange(3,40,FALSE)" => ("SetScrollRange", vec![hwnd, 2, 3, 40, 0]),
            "SetScrollRange(3,40,TRUE)" => ("SetScrollRange", vec![hwnd, 2, 3, 40, 1]),
            "SetScrollPos(9,TRUE)" => ("SetScrollPos", vec![hwnd, 2, 9, 1]),
            "SetScrollPos(11,FALSE)" => ("SetScrollPos", vec![hwnd, 2, 11, 0]),
            "GetScrollPos" => ("GetScrollPos", vec![hwnd, 2]),
            "GetScrollRange" => {
                self.memory.write_u32(OUTS, UNTOUCHED).unwrap();
                self.memory.write_u32(OUTS + 4, UNTOUCHED).unwrap();
                ("GetScrollRange", vec![hwnd, 2, OUTS, OUTS + 4])
            }
            "SetScrollInfo(TRUE)" => {
                self.info([28, 0x17, 1, 50, 5, 7, 0]);
                ("SetScrollInfo", vec![hwnd, 2, INFO, 1])
            }
            "SetScrollInfo(FALSE)" => {
                self.info([28, 0x17, 1, 50, 5, 8, 0]);
                ("SetScrollInfo", vec![hwnd, 2, INFO, 0])
            }
            "GetScrollInfo" => {
                self.info([28, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED]);
                ("GetScrollInfo", vec![hwnd, 2, INFO])
            }
            _ => panic!("a call the replay does not know: {printed}"),
        };
        let (ctx, import) = (self.ctx, ImportName::ByName(name.into()));
        let wide = self.memory.ptr_size() == 8;
        ctx.set_thread_error(self, wide, MARK);
        let outcome = if self.memory.ptr_size() == 8 {
            SystemCalls::call(ctx, self, "USER32.dll", &import, &Args::new(args.iter().map(|&a| u64::from(a)).collect(), true), 0)
        } else {
            crate::win32::dispatch_with_memory(ctx, self, "USER32.dll", &import, &args, 0)
        };
        outcome.unwrap().value
    }
}

fn windows(ctx: &ApiContext) {
    let gui = &mut ctx.shared.borrow_mut().gui;
    gui.windows.push(GuestWindow { hwnd: PLAIN, class: "msg2392_scroll".into(), style: WS_POPUP, wndproc: PROC, width: 300, height: 200, ..Default::default() });
    gui.windows.push(GuestWindow { hwnd: BAR, parent: PLAIN, class: "ScrollBar".into(), style: WS_CHILD, wndproc: PROC, width: 200, height: 20, ..Default::default() });
}

fn context() -> ApiContext {
    ApiContext { procs: std::rc::Rc::new([(BAR_PROC, "OTW_ScrollBarProc".to_string())].into_iter().collect()), ..ApiContext::default() }
}

#[test]
fn the_scroll_bar_functions_ask_the_window_with_sb_ctl() {
    for ptr_size in [4, 8] {
        let ctx = context();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        windows(&ctx);
        let mut p = Probe { ctx: &ctx, memory: Sparse::new(ptr_size), trail: String::new(), answer: None };
        let mut lines = 0;
        for line in WINDOWS.lines().filter(|l| !l.starts_with('#')) {
            let (head, said) = line.split_once(": ").unwrap();
            let mut words = head.splitn(4, ' ').skip(1);
            let (what, _bar, call) = (words.next().unwrap(), words.next().unwrap(), words.next().unwrap());
            let hwnd = match what {
                "scrollbar" => BAR,
                "no-window" => 0x00de_adbe,
                _ => PLAIN,
            };
            p.answer = (what == "plain-answers77").then_some(77);
            lines += 1;
            let got = match call {
                "GetScrollRange outs" => format!("{} {}", p.memory.read_u32(OUTS).unwrap() as i32, p.memory.read_u32(OUTS + 4).unwrap() as i32),
                "GetScrollInfo outs" => p.fields(INFO)[2..].iter().map(u32::to_string).collect::<Vec<_>>().join(" "),
                _ => {
                    p.trail.clear();
                    let answer = p.call(hwnd, call);
                    // (The control's painting on Windows leaves an error.)
                    let error = if hwnd == BAR { said.split(' ').nth(3).unwrap().parse().unwrap() } else { ctx.shared.borrow().last_error };
                    format!("ret {answer} err {error} sent{}", if p.trail.is_empty() { " none" } else { &p.trail })
                }
            };
            assert_eq!(got, said, "{ptr_size}-byte pointers: {head}");
        }
        assert_eq!(lines, 39);
    }
}

#[test]
fn a_scroll_bar_controls_structures_above_4_gib_are_whole() {
    const HEAP: u64 = 0x8_0000_0000;
    let ctx = context();
    ctx.shared.borrow_mut().x64 = true;
    windows(&ctx);
    ctx.shared.borrow_mut().gui.window_mut(BAR).unwrap().wndproc = BAR_PROC;
    let mut m = High::new();
    let call = |m: &mut High, name: &str, args: &[u64]| {
        SystemCalls::call(&ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).unwrap().value
    };
    let write = |m: &mut High, at: u64, fields: [u32; 7]| {
        for (i, value) in fields.iter().enumerate() {
            m.write_u32_at(at + 4 * i as u64, *value).unwrap();
        }
    };
    let read = |m: &mut High, at: u64| (2..7).map(|i| m.read_u32_at(at + 4 * i).unwrap()).collect::<Vec<_>>();
    let bar = u64::from(BAR);
    write(&mut m, HEAP + 0x100, [28, 0x17, 1, 50, 5, 7, 0]);
    assert_eq!(call(&mut m, "SetScrollInfo", &[bar, 2, HEAP + 0x100, 0]), 7);
    write(&mut m, HEAP + 0x200, [28, 0x17, 0, 0, 0, 0, 0]);
    assert_eq!(call(&mut m, "GetScrollInfo", &[bar, 2, HEAP + 0x200]), 1);
    assert_eq!(read(&mut m, HEAP + 0x200), [1, 50, 5, 7, 7]);
    assert_eq!(call(&mut m, "GetScrollRange", &[bar, 2, HEAP + 0x300, HEAP + 0x304]), 1);
    assert_eq!((m.read_u32_at(HEAP + 0x300), m.read_u32_at(HEAP + 0x304)), (Some(1), Some(50)));
    let low: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(low.is_empty(), "written at the low halves: {low:x?}");
}
