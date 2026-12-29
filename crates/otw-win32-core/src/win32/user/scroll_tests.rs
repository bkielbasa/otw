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
const EDIT_PROC: u32 = 0x40_9700;
const LIST_PROC: u32 = 0x40_9800;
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
        if func != PROC {
            Some(call_wndproc(ctx, self, func, args[0], args[1], args[2], args[3]))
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
    let controls = [(BAR_PROC, "OTW_ScrollBarProc"), (EDIT_PROC, "OTW_EditProc"), (LIST_PROC, "OTW_ListBoxProc")];
    let procs = controls.into_iter().chain([(PROC, "DefWindowProcA")]);
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.map(|(va, n)| (va, n.to_string())).collect()),
        builtin: std::rc::Rc::new(controls.into_iter().map(|(va, n)| (n.to_string(), va)).collect()),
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

    // ShowScrollBar(SB_VERT, TRUE) initializes; hiding one bar or both keeps it.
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
        assert_eq!(p.call("GetScrollInfo", &[w_show, bar, HIGH_INFO]), (1, MARK));
        assert_eq!(p.read_outs(HIGH_INFO), [0, 100, 0, 0, 0]);
    }
}

const WINDOWS_BARS: &str = include_str!("../testdata/bars2012-windows.txt");

/// The kept sections of `bars2012.c` whose title starts with `kind`: the
/// title after it, and the lines.
fn bar_sections(kind: &str) -> Vec<(&'static str, Vec<&'static str>)> {
    let mut found: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut on = false;
    for line in WINDOWS_BARS.lines() {
        if let Some(line) = line.strip_prefix("  ") {
            if on {
                found.last_mut().unwrap().1.push(line);
            }
            continue;
        }
        on = line.starts_with(kind);
        if on {
            found.push((&line[kind.len()..], Vec::new()));
        }
    }
    found
}

impl Prog<'_> {
    /// Both bars of `hwnd` as the probe's `state` prints them.
    fn bars(&mut self, info: u64, hwnd: u32) -> String {
        let window = self.ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
        let shown = |style: u32, letter: char| if window.style & style != 0 { letter } else { '-' };
        let mut line = format!("style {}{}", shown(WS_HSCROLL, 'H'), shown(WS_VSCROLL, 'V'));
        for (bar, name) in [(0u64, "horz"), (1, "vert")] {
            self.write_info(info, [28, 0x17, 0, 0, 0, 0, 0]);
            line += &match self.call("GetScrollInfo", &[u64::from(hwnd), bar, info]) {
                (0, error) => format!(" | {name} none {error}"),
                _ => {
                    let [min, max, page, pos, track] = self.read_outs(info);
                    format!(" | {name} {min}..{max} page {page} pos {pos} track {track}")
                }
            };
            let states = scrollinfo::bar_info(&window, (0, 0), if bar == 0 { 0xFFFF_FFFA } else { 0xFFFF_FFFB }).unwrap().states;
            line += &format!(" states {}", states.map(|state| format!("{state:x}")).join(" "));
        }
        line
    }

    fn text(&mut self, text: &str) -> u32 {
        self.write_bytes(0x7000, format!("{text}\0").as_bytes()).unwrap();
        0x7000
    }
}

/// ShowScrollBar FALSE and TRUE of SB_HORZ, SB_VERT and SB_BOTH (#2012,
/// `bars2012.c`): both bars' ranges, pages, positions and disabled arrows
/// stay; a window without scroll bar information has none until a bar is
/// shown.
#[test]
fn hidden_bars_keep_their_ranges_and_positions() {
    let mut replayed = 0;
    for (ptr_size, info) in [(4, INFO), (8, HIGH_INFO)] {
        for (title, lines) in bar_sections("show ") {
            let ctx = context();
            let mut p = Prog::new(&ctx, ptr_size);
            let top = p.make(CLASS, WS_POPUP, 0);
            let style = if title.starts_with("HV") { WS_HSCROLL | WS_VSCROLL } else { 0 };
            let hwnd = p.make(CLASS, WS_CHILD | style, top);
            if title.contains("ranges set") {
                for (bar, fields) in [(0u64, [28, 7, 3, 70, 5, 20, 0]), (1, [28, 7, 2, 50, 4, 11, 0])] {
                    p.write_info(info, fields);
                    p.call("SetScrollInfo", &[u64::from(hwnd), bar, info, 1]);
                }
            }
            let bar = match title.rsplit(' ').next().unwrap() {
                "SB_HORZ" => 0,
                "SB_VERT" => 1,
                _ => 3,
            };
            for line in lines {
                let (what, wanted) = line.split_once(": ").unwrap_or((line, ""));
                match what {
                    "EnableScrollBar 1" => assert_eq!(p.call("EnableScrollBar", &[u64::from(hwnd), 3, 3]).0, 1),
                    "ShowScrollBar 0" => assert_eq!(p.call("ShowScrollBar", &[u64::from(hwnd), bar, 0]).0, 1),
                    "ShowScrollBar 1" => assert_eq!(p.call("ShowScrollBar", &[u64::from(hwnd), bar, 1]).0, 1),
                    _ => assert_eq!(p.bars(info, hwnd), wanted, "{title}, {what}, {ptr_size}"),
                }
            }
            replayed += 1;
        }
    }
    assert_eq!(replayed, 10);
}

/// The bars of multi-line edits and of list boxes made with WS_HSCROLL
/// (#2012, `bars2012.c`): which show and which parts of them are
/// unavailable, as on Windows, and the horizontal range 0..0 with a page
/// of 1 wherever Windows has it (an edit with short lines has their width
/// there, OTW's none; a list box with both bars has 0..100, hidden, until
/// its vertical one shows).
#[test]
fn a_horizontal_bar_with_nothing_to_scroll_is_not_live() {
    let mut compared = 0;
    for (ptr_size, info) in [(4, INFO), (8, HIGH_INFO)] {
        for (class, kind) in [("Edit", "edit "), ("ListBox", "list ")] {
            for (title, lines) in bar_sections(kind) {
                let ctx = context();
                let mut p = Prog::new(&ctx, ptr_size);
                let top = p.make(CLASS, WS_POPUP, 0);
                let mut style = WS_CHILD | WS_VISIBLE | WS_HSCROLL;
                style |= if title.starts_with("HV") { WS_VSCROLL } else { 0 };
                style |= if class == "Edit" { 0x4 } else { 0 };
                style |= if title.ends_with("auto") { 0xC0 } else { 0 };
                style |= if title.ends_with("always") { 0x1000 } else { 0 };
                let hwnd = p.make(class, style, top);
                for line in lines {
                    let (what, wanted) = line.split_once(": ").unwrap();
                    match what {
                        "two short lines" => {
                            let text = p.text("one\r\ntwo");
                            send(&ctx, &mut p, hwnd, WM_SETTEXT, 0, text);
                        }
                        "one item" | "41 items" => {
                            for _ in 0..if what == "one item" { 1 } else { 40 } {
                                let text = p.text("one");
                                send(&ctx, &mut p, hwnd, 0x0180, 0, text);
                            }
                        }
                        _ => {}
                    }
                    let ours = p.bars(info, hwnd);
                    let states = |line: &str| -> Vec<String> { line.split(" | ").map(|bar| bar.split_once("states").map_or(bar, |b| b.1).to_owned()).collect() };
                    assert_eq!(states(&ours), states(wanted), "{kind}{title}, {what}, {ptr_size}: {ours}");
                    if wanted.contains("horz 0..0 ") {
                        assert!(ours.contains("| horz 0..0 page 1 pos 0 track 0 "), "{kind}{title}, {what}, {ptr_size}: {ours}");
                    }
                    compared += 1;
                }
            }
        }
    }
    assert_eq!(compared, 36);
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
