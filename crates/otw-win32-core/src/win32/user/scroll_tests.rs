//! #2012: GetScrollInfo (and GetScrollPos) of a window without scroll
//! bar information (`pSBInfo`) fails with ERROR_NO_SCROLLBARS (1447) and
//! leaves the caller's SCROLLINFO untouched.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::{
    nt6::testing::High,
    GuestClass, GuestMemoryAt,
};

const CLASS: &str = "Scroll2012";
const PROC: u32 = 0x40_9500;
const BAR_PROC: u32 = 0x40_9600;
const INFO: u64 = 0x6000;
const HIGH_INFO: u64 = 0x8_0002_6000;
const LOW_DECOY: u64 = 0x2_6000;
const UNTOUCHED: u32 = 0x5a5a_5a5a;
const MARK: u32 = 0x1234;
const ERROR_NO_SCROLLBARS: u32 = 1447;
const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;
const ERROR_INVALID_PARAMETER: u32 = 87;

struct Prog<'a> {
    ctx: &'a ApiContext,
    memory: High,
    ptr_size: u32,
}

impl GuestMemory for Prog<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes_at(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes_at(va, bytes)
    }
    fn ptr_size(&self) -> u32 {
        self.ptr_size
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let ctx = self.ctx;
        if func == BAR_PROC {
            Some(call_wndproc(ctx, self, BAR_PROC, args[0], args[1], args[2], args[3]))
        } else {
            Some(def_window_proc(ctx, self, args[0], args[1], args[2], args[3]))
        }
    }
}

impl<'a> Prog<'a> {
    fn new(ctx: &'a ApiContext, ptr_size: u32) -> Self {
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        ctx.shared.borrow_mut().gui.classes.push(GuestClass {
            name: CLASS.into(),
            wndproc: PROC,
            ..Default::default()
        });
        Self { ctx, memory: High::new(), ptr_size }
    }

    fn make(&mut self, class: &str, style: u32, parent: u32) -> u32 {
        create_window(
            self.ctx,
            self,
            CreateParams {
                class: class.into(),
                style,
                x: 10,
                y: 10,
                width: 200,
                height: 150,
                parent,
                ..Default::default()
            },
        )
    }

    fn call(&mut self, name: &str, args: &[u64]) -> (u32, u32) {
        let wide = self.ptr_size == 8;
        self.ctx.set_thread_error(self, wide, MARK);
        let import = ImportName::ByName(name.into());
        let value = if wide {
            SystemCalls::call(self.ctx, self, "USER32.dll", &import, &Args::new(args.to_vec(), true), 0)
                .unwrap()
                .value
        } else {
            let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            crate::win32::dispatch_with_memory(self.ctx, self, "USER32.dll", &import, &narrow, 0)
                .unwrap()
                .value
        };
        (value, self.ctx.shared.borrow().last_error)
    }

    fn write_info(&mut self, at: u64, fields: [u32; 7]) {
        for (i, v) in fields.iter().enumerate() {
            self.write_u32_at(at + 4 * i as u64, *v).unwrap();
        }
    }

    fn read_outs(&mut self, at: u64) -> [i32; 5] {
        core::array::from_fn(|i| self.read_u32_at(at + 8 + 4 * i as u64).unwrap() as i32)
    }
}

fn context() -> ApiContext {
    let procs = [(BAR_PROC, "OTW_ScrollBarProc"), (PROC, "DefWindowProcA")];
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, n)| (va, n.to_string())).collect()),
        builtin: std::rc::Rc::new([(String::from("OTW_ScrollBarProc"), BAR_PROC)].into_iter().collect()),
        ..ApiContext::default()
    };
    ensure_builtin_classes(&ctx);
    ctx
}

#[test]
fn a_window_without_scroll_information_answers_error_no_scrollbars() {
    for (ptr_size, info) in [(4, INFO), (8, INFO), (8, HIGH_INFO)] {
        let ctx = context();
        let mut p = Prog::new(&ctx, ptr_size);
        if info == HIGH_INFO {
            p.write_bytes_at(LOW_DECOY, &[0xCC; 64]).unwrap();
        }
        let hwnd = u64::from(p.make(CLASS, WS_POPUP, 0));
        for bar in [0u64, 1] {
            p.write_info(info, [28, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED]);
            assert_eq!(p.call("GetScrollInfo", &[hwnd, bar, info]), (0, ERROR_NO_SCROLLBARS), "ptr {ptr_size}, bar {bar}");
            assert_eq!(p.read_outs(info), [UNTOUCHED as i32; 5], "SCROLLINFO outs untouched");
            assert_eq!(p.call("GetScrollPos", &[hwnd, bar]), (0, ERROR_NO_SCROLLBARS), "GetScrollPos bar {bar}");
        }
        // GetScrollRange on a window without scroll bars copies 0, 0 and succeeds.
        let (min_va, max_va) = (info + 0x40, info + 0x44);
        p.write_u32_at(min_va, UNTOUCHED).unwrap();
        p.write_u32_at(max_va, UNTOUCHED).unwrap();
        assert_eq!(p.call("GetScrollRange", &[hwnd, 0, min_va, max_va]).0, 1);
        assert_eq!((p.read_u32_at(min_va), p.read_u32_at(max_va)), (Some(0), Some(0)));
        // Hiding an absent bar or enabling already-enabled arrows allocates nothing.
        assert_eq!(p.call("ShowScrollBar", &[hwnd, 0, 0]).0, 1);
        assert_eq!(p.call("EnableScrollBar", &[hwnd, 0, 0]).0, 0);
        p.write_info(info, [28, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED]);
        assert_eq!(p.call("GetScrollInfo", &[hwnd, 0, info]), (0, ERROR_NO_SCROLLBARS));
        assert_eq!(p.read_outs(info), [UNTOUCHED as i32; 5]);
        if info == HIGH_INFO {
            assert_eq!(p.read_bytes_at(LOW_DECOY, 64).unwrap(), vec![0xCC; 64], "low-half decoy untouched");
        }
    }
}

#[test]
fn scroll_styles_and_setters_give_scroll_information_and_sb_both_false_clears_it() {
    let ctx = context();
    let mut p = Prog::new(&ctx, 8);
    // Created with WS_HSCROLL or WS_VSCROLL: pSBInfo starts at 0..100, page 0, pos 0.
    for (style, bar, other) in [(WS_HSCROLL, 0u64, 1u64), (WS_VSCROLL, 1, 0)] {
        let hwnd = u64::from(p.make(CLASS, WS_POPUP | style, 0));
        p.write_info(HIGH_INFO, [28, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED]);
        assert_eq!(p.call("GetScrollInfo", &[hwnd, bar, HIGH_INFO]), (1, MARK));
        assert_eq!(p.read_outs(HIGH_INFO), [0, 100, 0, 0, 0]);
        p.write_info(HIGH_INFO, [28, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED]);
        assert_eq!(p.call("GetScrollInfo", &[hwnd, other, HIGH_INFO]), (1, MARK));
        assert_eq!(p.read_outs(HIGH_INFO), [0, 100, 0, 0, 0]);
    }

    // SetScrollInfo initializes scroll information on a barless window.
    let w_info = u64::from(p.make(CLASS, WS_POPUP, 0));
    p.write_info(HIGH_INFO, [28, 0x7, 0, 80, 10, 15, 0]);
    assert_eq!(p.call("SetScrollInfo", &[w_info, 1, HIGH_INFO, 0]).0, 15);
    p.write_info(HIGH_INFO, [28, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED]);
    assert_eq!(p.call("GetScrollInfo", &[w_info, 1, HIGH_INFO]), (1, MARK));
    assert_eq!(p.read_outs(HIGH_INFO), [0, 80, 10, 15, 15]);
    p.write_info(HIGH_INFO, [28, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED]);
    assert_eq!(p.call("GetScrollInfo", &[w_info, 0, HIGH_INFO]), (1, MARK));
    assert_eq!(p.read_outs(HIGH_INFO), [0, 100, 0, 0, 0], "the other bar in pSBInfo starts at 0..100");

    // SetScrollRange initializes scroll information.
    let w_range = u64::from(p.make(CLASS, WS_POPUP, 0));
    assert_eq!(p.call("SetScrollRange", &[w_range, 0, 5, 50, 0]).0, 1);
    p.write_info(HIGH_INFO, [28, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED]);
    assert_eq!(p.call("GetScrollInfo", &[w_range, 0, HIGH_INFO]), (1, MARK));
    assert_eq!(p.read_outs(HIGH_INFO), [5, 50, 0, 5, 5]);

    // SetScrollPos initializes scroll information (0..100) and clamps into it.
    let w_pos = u64::from(p.make(CLASS, WS_POPUP, 0));
    assert_eq!(p.call("SetScrollPos", &[w_pos, 1, 30, 0]).0, 0);
    p.write_info(HIGH_INFO, [28, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED]);
    assert_eq!(p.call("GetScrollInfo", &[w_pos, 1, HIGH_INFO]), (1, MARK));
    assert_eq!(p.read_outs(HIGH_INFO), [0, 100, 0, 30, 30]);

    // ShowScrollBar(SB_VERT, TRUE) initializes; ShowScrollBar(SB_VERT, FALSE) keeps it;
    // ShowScrollBar(SB_BOTH, FALSE) frees it so GetScrollInfo fails with 1447 again.
    let w_show = u64::from(p.make(CLASS, WS_POPUP, 0));
    assert_eq!(p.call("ShowScrollBar", &[w_show, 1, 1]).0, 1);
    p.write_info(HIGH_INFO, [28, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED]);
    assert_eq!(p.call("GetScrollInfo", &[w_show, 1, HIGH_INFO]), (1, MARK));
    assert_eq!(p.read_outs(HIGH_INFO), [0, 100, 0, 0, 0]);
    assert_eq!(p.call("ShowScrollBar", &[w_show, 1, 0]).0, 1);
    assert_eq!(p.call("GetScrollInfo", &[w_show, 1, HIGH_INFO]).0, 1, "single-bar hide keeps pSBInfo");
    assert_eq!(p.call("ShowScrollBar", &[w_show, 3, 0]).0, 1);
    for bar in [0u64, 1] {
        p.write_info(HIGH_INFO, [28, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED]);
        assert_eq!(p.call("GetScrollInfo", &[w_show, bar, HIGH_INFO]), (0, ERROR_NO_SCROLLBARS));
        assert_eq!(p.read_outs(HIGH_INFO), [UNTOUCHED as i32; 5]);
    }
}

#[test]
fn a_scrollbar_control_answers_sb_ctl_and_lacks_standard_scrollbars() {
    let ctx = context();
    let mut p = Prog::new(&ctx, 8);
    let top = p.make(CLASS, WS_POPUP, 0);
    let bar = u64::from(p.make("ScrollBar", WS_CHILD | 1, top));
    p.write_info(HIGH_INFO, [28, 0x7, 0, 60, 10, 20, 0]);
    assert_eq!(p.call("SetScrollInfo", &[bar, 2, HIGH_INFO, 0]).0, 20);
    p.write_info(HIGH_INFO, [28, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED]);
    assert_eq!(p.call("GetScrollInfo", &[bar, 2, HIGH_INFO]), (1, MARK));
    assert_eq!(p.read_outs(HIGH_INFO), [0, 60, 10, 20, 20]);
    for which in [0u64, 1] {
        p.write_info(HIGH_INFO, [28, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED]);
        assert_eq!(p.call("GetScrollInfo", &[bar, which, HIGH_INFO]), (0, ERROR_NO_SCROLLBARS));
        assert_eq!(p.read_outs(HIGH_INFO), [UNTOUCHED as i32; 5]);
    }
}

#[test]
fn an_mdiclient_has_scroll_information_only_while_a_bar_is_needed() {
    let ctx = super::mdi_tests::context();
    let mut p = super::mdi_tests::program_with(&ctx, WS_HSCROLL | WS_VSCROLL);
    let (frame, client) = (p.frame, p.client);
    show_window(&ctx, &mut p, frame, 5);
    assert_eq!(ctx.shared.borrow().gui.window(client).unwrap().style & (WS_HSCROLL | WS_VSCROLL), 0, "styles stripped at creation");

    let ask = |p: &mut super::mdi_tests::Program, bar: u32| -> (u32, u32, [i32; 5]) {
        let info = 0x5_9000u32;
        for (i, v) in [28u32, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED].into_iter().enumerate() {
            p.write_u32(info + 4 * i as u32, v).unwrap();
        }
        p.ctx.shared.borrow_mut().last_error = 0;
        let r = crate::win32::dispatch_with_memory(p.ctx, p, "USER32.dll", &ImportName::ByName("GetScrollInfo".into()), &[client, bar, info], 0)
            .unwrap()
            .value;
        let outs = core::array::from_fn(|i| p.read_u32(info + 8 + 4 * i as u32).unwrap() as i32);
        (r, p.ctx.shared.borrow().last_error, outs)
    };
    let pump = |p: &mut super::mdi_tests::Program| {
        while let Some(m) = fetch_message(p.ctx, p, 0, mdi_scroll::WM_MDICALCCHILDSCROLL, mdi_scroll::WM_MDICALCCHILDSCROLL, true, false) {
            send(p.ctx, p, m.hwnd, m.message, m.wparam, m.lparam);
        }
    };

    assert_eq!(ask(&mut p, 0), (0, ERROR_NO_SCROLLBARS, [UNTOUCHED as i32; 5]));
    assert_eq!(ask(&mut p, 1), (0, ERROR_NO_SCROLLBARS, [UNTOUCHED as i32; 5]));

    let child = p.mdi_create("A", 10, 10, 200, 150, 0, 0);
    pump(&mut p);
    assert_eq!(ask(&mut p, 0), (0, ERROR_NO_SCROLLBARS, [UNTOUCHED as i32; 5]), "child fits: still no scroll info");

    set_window_pos(&ctx, &mut p, child, 0, 450, 10, 0, 0, 0x15);
    pump(&mut p);
    assert_eq!(ask(&mut p, 0), (1, 0, [0, 82, 73, 0, 0]));
    assert_eq!(ask(&mut p, 1), (1, 0, [0, 39, 40, 0, 0]));

    set_window_pos(&ctx, &mut p, child, 0, 10, 10, 0, 0, 0x15);
    pump(&mut p);
    assert_eq!(ask(&mut p, 0), (0, ERROR_NO_SCROLLBARS, [UNTOUCHED as i32; 5]), "neither bar needed: fails again");
    assert_eq!(ask(&mut p, 1), (0, ERROR_NO_SCROLLBARS, [UNTOUCHED as i32; 5]));
}

#[test]
fn getscrollinfo_rejects_bad_window_bar_and_null_pointer() {
    let ctx = context();
    let mut p = Prog::new(&ctx, 8);
    let hwnd = u64::from(p.make(CLASS, WS_POPUP | WS_VSCROLL, 0));
    p.write_info(HIGH_INFO, [28, 0x17, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED, UNTOUCHED]);
    assert_eq!(p.call("GetScrollInfo", &[0x00de_adbe, 0, HIGH_INFO]), (0, ERROR_INVALID_WINDOW_HANDLE));
    assert_eq!(p.read_outs(HIGH_INFO), [UNTOUCHED as i32; 5]);
    assert_eq!(p.call("GetScrollInfo", &[hwnd, 3, HIGH_INFO]), (0, ERROR_INVALID_PARAMETER));
    assert_eq!(p.read_outs(HIGH_INFO), [UNTOUCHED as i32; 5]);
    assert_eq!(p.call("GetScrollInfo", &[hwnd, 1, 0]), (0, ERROR_INVALID_PARAMETER));
}
