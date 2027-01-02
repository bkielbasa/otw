//! When a list box shows its horizontal scroll bar (#2736), replayed
//! against Windows Server 2025 and 2022 (`scripts/windows-oracle/lbhscroll2736.c`,
//! run 53291358873, `testdata/lbhscroll2736-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::nt6::testing::Sparse;
use crate::win32::theme::LIGHT;
use crate::win32::x64::View;

const KEPT: &str = include_str!("testdata/lbhscroll2736-windows.txt");

const TOP: u32 = 0x110;
const TOP_PROC: u32 = 0x40_9000;
const SUPER_PROC: u32 = 0x40_9100;
const LISTBOX_PROC: u32 = 0x7F00_0200;
const DEF_PROC: u32 = 0x7F00_0400;
const INFO_VA: u32 = 0x3_0000;
const SBI_VA: u32 = 0x3_0100;
const RECT_VA: u32 = 0x3_0200;
const TEXT_VA: u32 = 0x3_1000;

const LBS_NOTIFY: u32 = 0x0001;
const LBS_HASSTRINGS_BIT: u32 = 0x0040;
const LBS_NOINTEGRALHEIGHT: u32 = 0x0100;
const LBS_MULTICOLUMN: u32 = 0x0200;

const LB_ADDSTRING: u32 = 0x0180;
const LB_DELETESTRING: u32 = 0x0182;
const LB_RESETCONTENT: u32 = 0x0184;
const LB_GETTOPINDEX: u32 = 0x018E;
const LB_GETHORIZONTALEXTENT: u32 = 0x0193;
const LB_SETHORIZONTALEXTENT: u32 = 0x0194;
const LB_SETCOLUMNWIDTH: u32 = 0x0195;
const LB_SETTOPINDEX: u32 = 0x0197;
const LB_GETITEMRECT: u32 = 0x0198;

const WM_DRAWITEM: u32 = 0x002B;
const WM_MEASUREITEM: u32 = 0x002C;
const WM_PRINTCLIENT: u32 = 0x0318;

struct Harness<'a> {
    ctx: &'a ApiContext,
    memory: Sparse,
    measure_h: i32,
    measure_w: i32,
    log_draw: bool,
    draws: Vec<String>,
}

impl GuestMemory for Harness<'_> {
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
        let ctx = self.ctx;
        if func == SUPER_PROC {
            return Some(user::call_wndproc(ctx, self, LISTBOX_PROC, args[0], args[1], args[2], args[3]));
        }
        assert_eq!(func, TOP_PROC);
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        if msg == WM_MEASUREITEM {
            let (mw, mh) = (self.measure_w, self.measure_h);
            let mis = View::new(self, &crate::win32::x64::MEASUREITEMSTRUCT, lparam);
            if mw > 0 {
                mis.set(self, 3, mw as u32);
            }
            if mh > 0 {
                mis.set(self, 4, mh as u32);
            }
            return Some(1);
        }
        if msg == WM_DRAWITEM && self.log_draw {
            let dis = View::new(self, &crate::win32::x64::DRAWITEMSTRUCT, lparam);
            let item = dis.get32(self, 2);
            let act = dis.get32(self, 3);
            let st = dis.get32(self, 4);
            let hdc = dis.get32(self, 6);
            let rc = gdi::read_rect(self, dis.at(7)).unwrap();
            let pt_va = 0x3_0800;
            let clip_va = 0x3_0820;
            self.gdi("GetWindowOrgEx", &[hdc, pt_va]);
            let wx = self.memory.read_u32(pt_va).unwrap() as i32;
            let wy = self.memory.read_u32(pt_va + 4).unwrap() as i32;
            self.gdi("GetViewportOrgEx", &[hdc, pt_va]);
            let vx = self.memory.read_u32(pt_va).unwrap() as i32;
            let vy = self.memory.read_u32(pt_va + 4).unwrap() as i32;
            let ck = self.gdi("GetClipBox", &[hdc, clip_va]) as i32;
            let clip = gdi::read_rect(self, clip_va).unwrap();
            self.draws.push(format!(
                "    WM_DRAWITEM item={item} act={act:x} st={st:x} rc=({},{},{},{}) worg=({wx},{wy}) vorg=({vx},{vy}) clip={ck}({},{},{},{})",
                rc.left, rc.top, rc.right, rc.bottom, clip.left, clip.top, clip.right, clip.bottom
            ));
            return Some(1);
        }
        Some(user::def_window_proc(ctx, self, hwnd, msg, wparam, lparam))
    }
}

impl<'a> Harness<'a> {
    fn new(ctx: &'a ApiContext, ptr: u32) -> Self {
        Self {
            ctx,
            memory: Sparse::new(ptr),
            measure_h: 18,
            measure_w: 0,
            log_draw: false,
            draws: Vec::new(),
        }
    }

    fn user(&mut self, name: &str, args: &[u32]) -> (u32, u32) {
        let wide = self.ptr_size() == 8;
        self.ctx.shared.borrow_mut().last_error = 0xdead_beef;
        let args64: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        let outcome = SystemCalls::call(self.ctx, self, "USER32.dll", &ImportName::ByName(name.into()), &Args::from_wide(&args64, wide), 0)
            .unwrap_or_else(|| panic!("USER32!{name}"));
        (outcome.value, self.ctx.shared.borrow().last_error)
    }

    fn gdi(&mut self, name: &str, args: &[u32]) -> u32 {
        let wide = self.ptr_size() == 8;
        let args64: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        SystemCalls::call(self.ctx, self, "GDI32.dll", &ImportName::ByName(name.into()), &Args::from_wide(&args64, wide), 0)
            .unwrap_or_else(|| panic!("GDI32!{name}"))
            .value
    }

    fn create(&mut self, class: &str, ex: u32, style: u32, w: i32, h: i32) -> u32 {
        let hwnd = user::create_window(
            self.ctx,
            self,
            CreateParams {
                class: class.into(),
                style: WS_CHILD | WS_VISIBLE | style,
                ex_style: ex,
                x: 10,
                y: 10,
                width: w,
                height: h,
                parent: TOP,
                menu: 101,
                wide: true,
                ..Default::default()
            },
        );
        assert_ne!(hwnd, 0);
        hwnd
    }

    fn send_msg(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
        send(self.ctx, self, hwnd, msg, wparam, lparam)
    }

    fn add_wstr(&mut self, hwnd: u32, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        crate::win32::unicode::write_wide(&mut self.memory, TEXT_VA, &units, true);
        let _ = self.user("SendMessageW", &[hwnd, LB_ADDSTRING, 0, TEXT_VA]);
    }

    fn item_rect(&mut self, hwnd: u32, index: u32) -> Rect {
        self.send_msg(hwnd, LB_GETITEMRECT, index, RECT_VA);
        gdi::read_rect(&mut self.memory, RECT_VA).unwrap()
    }

    fn bar_str(&mut self, hwnd: u32, bar: u32) -> String {
        for (i, v) in [28u32, 0x17, 0, 0, 0, 0, 0].into_iter().enumerate() {
            self.memory.write_u32(INFO_VA + i as u32 * 4, v).unwrap();
        }
        let (ok, err) = self.user("GetScrollInfo", &[hwnd, bar, INFO_VA]);
        let name = if bar == 0 { "H" } else { "V" };
        let mut s = format!(" | {name} ");
        if ok != 0 {
            let min = self.memory.read_u32(INFO_VA + 8).unwrap() as i32;
            let max = self.memory.read_u32(INFO_VA + 12).unwrap() as i32;
            let page = self.memory.read_u32(INFO_VA + 16).unwrap();
            let pos = self.memory.read_u32(INFO_VA + 20).unwrap() as i32;
            let trk = self.memory.read_u32(INFO_VA + 24).unwrap() as i32;
            s += &format!("{min}..{max} p{page} pos={pos} trk={trk}");
        } else {
            s += &format!("none({err})");
        }
        self.memory.write_u32(CONST_SBI, 60).unwrap();
        let obj = if bar == 0 { 0xFFFF_FFFA } else { 0xFFFF_FFFB };
        let (sbi_ok, _) = self.user("GetScrollBarInfo", &[hwnd, obj, CONST_SBI]);
        assert_eq!(sbi_ok, 1);
        let st: [u32; 6] = core::array::from_fn(|i| self.memory.read_u32(CONST_SBI + 36 + i as u32 * 4).unwrap());
        s += &format!(" st={:x},{:x},{:x},{:x},{:x},{:x}", st[0], st[1], st[2], st[3], st[4], st[5]);
        if st[0] & 0x8000 == 0 {
            let btn = self.memory.read_u32(CONST_SBI + 20).unwrap() as i32;
            let top = self.memory.read_u32(CONST_SBI + 24).unwrap() as i32;
            let bot = self.memory.read_u32(CONST_SBI + 28).unwrap() as i32;
            s += &format!(" th={top}..{bot} btn={btn}");
        }
        s
    }

    fn dump(&mut self, what: &str, hwnd: u32) -> String {
        let (style, _) = self.user("GetWindowLongW", &[hwnd, (-16i32) as u32]);
        self.user("GetClientRect", &[hwnd, RECT_VA]);
        let rc = gdi::read_rect(&mut self.memory, RECT_VA).unwrap();
        let ext = self.send_msg(hwnd, LB_GETHORIZONTALEXTENT, 0, 0) as i32;
        let top = self.send_msg(hwnd, LB_GETTOPINDEX, 0, 0) as i32;
        let h_char = if style & user::WS_HSCROLL != 0 { 'H' } else { '-' };
        let v_char = if style & user::WS_VSCROLL != 0 { 'V' } else { '-' };
        let h_bar = self.bar_str(hwnd, 0);
        let v_bar = self.bar_str(hwnd, 1);
        format!("  {what}: style={h_char}{v_char}({style:08x}) client={}x{} ext={ext} top={top}{h_bar}{v_bar}", rc.width(), rc.height())
    }
}

const CONST_SBI: u32 = SBI_VA;

fn context(ptr: u32) -> ApiContext {
    let procs = [(LISTBOX_PROC, "OTW_ListBoxProc"), (DEF_PROC, "DefWindowProcA")];
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    user::ensure_builtin_classes(&ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = ptr == 8;
        shared.gui.screen = (1024, 768);
        shared.gui.classes.push(crate::win32::GuestClass {
            name: "TNewCheckListBox".into(),
            id: 901,
            wndproc: SUPER_PROC,
            atom: 0xC901,
            ..Default::default()
        });
        shared.gui.windows.push(crate::win32::GuestWindow {
            hwnd: TOP,
            class: "Top2736".into(),
            style: WS_POPUP,
            wndproc: TOP_PROC,
            visible: true,
            x: 50,
            y: 50,
            width: 500,
            height: 400,
            ..Default::default()
        });
        user::ensure_surface(&mut shared, TOP);
    }
    ctx
}

/// Lines under `section` (e.g. `"extent HV_inno_edge"`).
fn kept_lines(section: &str) -> Vec<&'static str> {
    let mut it = KEPT.lines().skip_while(|l| *l != section);
    assert!(it.next().is_some(), "missing section {section}");
    it.take_while(|l| l.starts_with("  ")).collect()
}

/// Normalize a hidden bar's untouched initial `0..100 p0` or `HV_empty`'s
/// `none(1447)` to `0..0 p1` when the list manages that bar and it is
/// invisible (`st=8000,0,0,0,0,0`). Visible bars and any non-empty range
/// must match verbatim.
fn normalize_hidden(line: &str, manages_h: bool, manages_v: bool) -> String {
    let mut s = line.to_string();
    if manages_h {
        s = s.replace("| H 0..100 p0 pos=0 trk=0 st=8000,0,0,0,0,0", "| H 0..0 p1 pos=0 trk=0 st=8000,0,0,0,0,0");
        s = s.replace("| H none(1447) st=8000,0,0,0,0,0", "| H 0..0 p1 pos=0 trk=0 st=8000,0,0,0,0,0");
    }
    if manages_v {
        s = s.replace("| V 0..100 p0 pos=0 trk=0 st=8000,0,0,0,0,0", "| V 0..0 p1 pos=0 trk=0 st=8000,0,0,0,0,0");
        s = s.replace("| V none(1447) st=8000,0,0,0,0,0", "| V 0..0 p1 pos=0 trk=0 st=8000,0,0,0,0,0");
    }
    s
}

#[test]
fn creation_and_strings_keep_horizontal_bar_hidden_unless_disablenoscroll() {
    let cases = [
        ("plain_none", "LISTBOX", 0, 0, false, false),
        ("plain_H", "LISTBOX", 0, user::WS_HSCROLL, true, false),
        ("plain_V", "LISTBOX", 0, user::WS_VSCROLL, false, true),
        ("plain_HV", "LISTBOX", 0, user::WS_HSCROLL | user::WS_VSCROLL, true, true),
        ("plain_H_dis", "LISTBOX", 0, user::WS_HSCROLL | LBS_DISABLENOSCROLL, true, false),
        ("plain_V_dis", "LISTBOX", 0, user::WS_VSCROLL | LBS_DISABLENOSCROLL, false, true),
        ("plain_HV_dis", "LISTBOX", 0, user::WS_HSCROLL | user::WS_VSCROLL | LBS_DISABLENOSCROLL, true, true),
        ("super_HV", "TNewCheckListBox", 0, user::WS_HSCROLL | user::WS_VSCROLL, true, true),
        ("super_HV_dis", "TNewCheckListBox", 0, user::WS_HSCROLL | user::WS_VSCROLL | LBS_DISABLENOSCROLL, true, true),
        (
            "super_inno",
            "TNewCheckListBox",
            user::WS_EX_CLIENTEDGE,
            user::WS_HSCROLL | user::WS_VSCROLL | LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS_BIT | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT,
            true,
            true,
        ),
        ("super_multicol_H", "TNewCheckListBox", 0, user::WS_HSCROLL | LBS_MULTICOLUMN, true, false),
        ("super_multicol_HV", "TNewCheckListBox", 0, user::WS_HSCROLL | user::WS_VSCROLL | LBS_MULTICOLUMN, true, false),
        ("super_multicol_H_dis", "TNewCheckListBox", 0, user::WS_HSCROLL | LBS_MULTICOLUMN | LBS_DISABLENOSCROLL, true, false),
    ];
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut h = Harness::new(&ctx, ptr);
        for &(name, cls, ex, style, mh, mv) in &cases {
            let lb = h.create(cls, ex, style, 200, 96);
            let got = normalize_hidden(&h.dump("created", lb), mh, mv);
            let want = normalize_hidden(kept_lines(&format!("create {name}"))[0], mh, mv);
            assert_eq!(got, want, "create {name} ptr={ptr}");
        }

        let wide400: String = core::iter::repeat_n('W', 400).collect();
        let str_cases = [
            ("plain_HV", user::WS_HSCROLL | user::WS_VSCROLL | LBS_HASSTRINGS_BIT, 0, true),
            ("odvar_HV_str", user::WS_HSCROLL | user::WS_VSCROLL | LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS_BIT, 500, true),
            ("odvar_HV_nostr", user::WS_HSCROLL | user::WS_VSCROLL | LBS_OWNERDRAWVARIABLE, 500, false),
        ];
        for &(name, style, mw, has_str) in &str_cases {
            h.measure_h = 18;
            h.measure_w = mw;
            let lb = h.create("TNewCheckListBox", 0, style, 200, 96);
            let mut got = vec![normalize_hidden(&h.dump("made", lb), true, true)];
            if has_str {
                h.add_wstr(lb, "short");
            } else {
                h.send_msg(lb, LB_ADDSTRING, 0, 111);
            }
            got.push(normalize_hidden(&h.dump("add_short", lb), true, true));
            if has_str {
                h.add_wstr(lb, &wide400);
            } else {
                h.send_msg(lb, LB_ADDSTRING, 0, 222);
            }
            got.push(normalize_hidden(&h.dump("add_wide400", lb), true, true));
            let want: Vec<String> = kept_lines(&format!("strings {name}"))
                .into_iter()
                .map(|l| normalize_hidden(l, true, true))
                .collect();
            assert_eq!(got, want, "strings {name} ptr={ptr}");
            h.measure_w = 0;
        }
    }
}

#[test]
fn horizontal_extent_shows_bar_only_above_client_width() {
    let cases = [
        ("no_bars", 0, LBS_NOINTEGRALHEIGHT, 2, false, false),
        ("V_only", 0, user::WS_VSCROLL | LBS_NOINTEGRALHEIGHT, 2, false, true),
        ("H", 0, user::WS_HSCROLL | LBS_NOINTEGRALHEIGHT, 0, true, false),
        ("HV_empty", 0, user::WS_HSCROLL | user::WS_VSCROLL | LBS_NOINTEGRALHEIGHT, 0, true, true),
        ("HV_2items", 0, user::WS_HSCROLL | user::WS_VSCROLL | LBS_NOINTEGRALHEIGHT, 2, true, true),
        ("H_dis", 0, user::WS_HSCROLL | LBS_DISABLENOSCROLL | LBS_NOINTEGRALHEIGHT, 2, true, false),
        ("HV_dis", 0, user::WS_HSCROLL | user::WS_VSCROLL | LBS_DISABLENOSCROLL | LBS_NOINTEGRALHEIGHT, 2, true, true),
        ("HV_odfix", 0, user::WS_HSCROLL | user::WS_VSCROLL | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS_BIT | LBS_NOINTEGRALHEIGHT, 2, true, true),
        ("HV_odvar", 0, user::WS_HSCROLL | user::WS_VSCROLL | LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS_BIT | LBS_NOINTEGRALHEIGHT, 2, true, true),
        (
            "HV_inno_edge",
            user::WS_EX_CLIENTEDGE,
            user::WS_HSCROLL | user::WS_VSCROLL | LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS_BIT | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT,
            2,
            true,
            true,
        ),
    ];
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut h = Harness::new(&ctx, ptr);
        h.measure_h = 18;
        for &(name, ex, style, items, mh, mv) in &cases {
            let lb = h.create("TNewCheckListBox", ex, style, 200, 96);
            for _ in 0..items {
                h.add_wstr(lb, "Create a desktop icon");
            }
            let cw = ctx.shared.borrow().gui.window(lb).map(client_size).unwrap().0;
            let mut got = vec![normalize_hidden(&h.dump("init", lb), mh, mv)];
            for step in [0, 1, 100, cw - 1, cw, cw + 1, 500, cw + 1, cw, cw - 1, 0, -5] {
                let ret = h.send_msg(lb, LB_SETHORIZONTALEXTENT, step as u32, 0) as i32;
                got.push(normalize_hidden(&h.dump(&format!("set({step})->{ret}"), lb), mh, mv));
            }
            let want: Vec<String> = kept_lines(&format!("extent {name}"))
                .into_iter()
                .map(|l| normalize_hidden(l, mh, mv))
                .collect();
            assert_eq!(got, want, "extent {name} ptr={ptr}");
        }
    }
}

#[test]
fn horizontal_and_vertical_bars_cascade_and_follow_resizes() {
    let base_style = user::WS_HSCROLL | user::WS_VSCROLL | LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS_BIT | LBS_NOINTEGRALHEIGHT;
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut h = Harness::new(&ctx, ptr);
        h.measure_h = 16;

        // 4a: h_triggers_v
        let lb = h.create("TNewCheckListBox", 0, base_style, 200, 64);
        for _ in 0..4 {
            h.add_wstr(lb, "row");
        }
        let mut got = vec![h.dump("4_rows_fit", lb)];
        for ext in [200, 201, 200, 190, 184, 183, 201, 183] {
            h.send_msg(lb, LB_SETHORIZONTALEXTENT, ext, 0);
            got.push(h.dump(&format!("ext_{ext}"), lb));
        }
        assert_eq!(got, kept_lines("cascade h_triggers_v"), "h_triggers_v ptr={ptr}");

        // 4b: v_triggers_h, delete, reset
        let lb = h.create("TNewCheckListBox", 0, base_style, 200, 64);
        h.send_msg(lb, LB_SETHORIZONTALEXTENT, 190, 0);
        let mut got = vec![normalize_hidden(&h.dump("ext_190_empty", lb), true, true)];
        for i in 1..=6 {
            h.add_wstr(lb, "row");
            got.push(normalize_hidden(&h.dump(&format!("add_{i}"), lb), true, true));
        }
        for rem in (0..=5).rev() {
            h.send_msg(lb, LB_DELETESTRING, rem, 0);
            got.push(normalize_hidden(&h.dump(&format!("del_to_{rem}"), lb), true, true));
        }
        h.send_msg(lb, LB_SETHORIZONTALEXTENT, 300, 0);
        for _ in 0..6 {
            h.add_wstr(lb, "row");
        }
        h.send_msg(lb, user::WM_HSCROLL, make_long(4, 45), 0);
        h.send_msg(lb, LB_SETTOPINDEX, 2, 0);
        got.push(normalize_hidden(&h.dump("before_reset", lb), true, true));
        h.send_msg(lb, LB_RESETCONTENT, 0, 0);
        got.push(normalize_hidden(&h.dump("after_reset", lb), true, true));
        let want: Vec<String> = kept_lines("cascade v_triggers_h")
            .into_iter()
            .map(|l| normalize_hidden(l, true, true))
            .collect();
        assert_eq!(got, want, "v_triggers_h ptr={ptr}");

        // 4c: resize via MoveWindow
        let lb = h.create("TNewCheckListBox", 0, base_style, 200, 64);
        h.send_msg(lb, LB_SETHORIZONTALEXTENT, 250, 0);
        for _ in 0..5 {
            h.add_wstr(lb, "row");
        }
        h.send_msg(lb, user::WM_HSCROLL, make_long(4, 60), 0);
        h.send_msg(lb, LB_SETTOPINDEX, 2, 0);
        let mut got = vec![h.dump("init_200x64", lb)];
        for (cx, cy) in [(240, 64), (266, 64), (267, 64), (300, 64), (300, 79), (300, 80), (250, 80), (249, 80), (200, 64)] {
            h.user("MoveWindow", &[lb, 10, 10, cx as u32, cy as u32, 1]);
            got.push(h.dump(&format!("move_{cx}x{cy}"), lb));
        }
        assert_eq!(got, kept_lines("cascade resize"), "resize ptr={ptr}");

        // Part 7: ShowScrollBar + EnableScrollBar + LB_SETHORIZONTALEXTENT(100), and made_no_H
        let lb = h.create("TNewCheckListBox", 0, user::WS_HSCROLL | user::WS_VSCROLL | LBS_NOINTEGRALHEIGHT, 200, 80);
        let mut got7 = vec![normalize_hidden(&h.dump("made_HV", lb), true, true)];
        h.user("ShowScrollBar", &[lb, 0, 1]);
        h.user("EnableScrollBar", &[lb, 0, 3]);
        h.add_wstr(lb, "item");
        h.send_msg(lb, LB_SETHORIZONTALEXTENT, 100, 0);
        got7.push(normalize_hidden(&h.dump("after_ext_100", lb), true, true));

        let lb_no_h = h.create("TNewCheckListBox", 0, LBS_NOINTEGRALHEIGHT, 200, 80);
        got7.push(h.dump("made_no_H", lb_no_h));
        h.send_msg(lb_no_h, LB_SETHORIZONTALEXTENT, 500, 0);
        got7.push(h.dump("ext_500_without_WS_HSCROLL", lb_no_h));

        let api_lines: Vec<String> = kept_lines("=== PART 7: API INTERACTIONS ===")
            .into_iter()
            .filter(|l| l.starts_with("  made_HV:") || l.starts_with("  after_ext_100:") || l.starts_with("  made_no_H:") || l.starts_with("  ext_500_without_WS_HSCROLL:"))
            .map(|l| if l.contains("no_H") || l.contains("without") { l.to_string() } else { normalize_hidden(l, true, true) })
            .collect();
        assert_eq!(got7, api_lines, "part7 ptr={ptr}");
    }
}

#[test]
fn wm_hscroll_scrolls_items_and_shifts_window_origin() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut h = Harness::new(&ctx, ptr);
        let lb = h.create("LISTBOX", 0, user::WS_HSCROLL | user::WS_VSCROLL | LBS_NOINTEGRALHEIGHT, 200, 80);
        h.add_wstr(lb, "First wide item text");
        h.add_wstr(lb, "Second item");
        h.send_msg(lb, LB_SETHORIZONTALEXTENT, 500, 0);
        let mut got = vec![h.dump("ext500", lb)];
        let cmds = [
            ("LINERIGHT_1", 1u32),
            ("LINERIGHT_2", 1),
            ("LINELEFT_1", 0),
            ("PAGERIGHT_1", 3),
            ("PAGELEFT_1", 2),
            ("THUMBPOS_123", make_long(4, 123)),
            ("THUMBTRACK_210", make_long(5, 210)),
            ("ENDSCROLL", 8),
            ("THUMBPOS_490", make_long(4, 490)),
            ("RIGHT", 7),
            ("LINERIGHT_AT_END", 1),
            ("LEFT", 6),
            ("LINELEFT_AT_START", 0),
        ];
        for (name, wp) in cmds {
            h.send_msg(lb, user::WM_HSCROLL, wp, 0);
            let irc = h.item_rect(lb, 0);
            got.push(h.dump(&format!("{name} itemrc=({},{},{},{})", irc.left, irc.top, irc.right, irc.bottom), lb));
        }
        h.send_msg(lb, user::WM_HSCROLL, make_long(4, 250), 0);
        got.push(h.dump("at_250", lb));
        h.send_msg(lb, LB_SETHORIZONTALEXTENT, 300, 0);
        got.push(h.dump("shrink_ext_300", lb));
        h.send_msg(lb, LB_SETHORIZONTALEXTENT, 150, 0);
        got.push(h.dump("shrink_ext_150_hides", lb));
        h.send_msg(lb, LB_SETHORIZONTALEXTENT, 500, 0);
        got.push(h.dump("grow_ext_500_again", lb));

        let expected: Vec<&str> = KEPT
            .lines()
            .skip_while(|l| !l.starts_with("  ext500:"))
            .take_while(|l| l.starts_with("  "))
            .filter(|l| !l.starts_with("  plain_printclient"))
            .collect();
        assert_eq!(got, expected, "wm_hscroll ptr={ptr}");

        // Plain string WM_PRINTCLIENT shifts ink left by scroll_x.
        let ink_x = |h: &mut Harness<'_>, pos: i32| -> i32 {
            h.send_msg(lb, user::WM_HSCROLL, make_long(4, pos), 0);
            let mdc = h.gdi("CreateCompatibleDC", &[0]);
            let bmp = h.gdi("CreateCompatibleBitmap", &[mdc, 60, 20]);
            // Use a 32-bpp bitmap so text colour differs from white.
            let bmp32 = h.gdi("CreateBitmap", &[60, 20, 1, 32, 0]);
            let _ = bmp;
            h.gdi("SelectObject", &[mdc, bmp32]);
            h.send_msg(lb, WM_PRINTCLIENT, mdc, 0x0C);
            let px = h.ctx.shared.borrow().gdi.objects.get(&bmp32).and_then(|o| match o {
                gdi::GdiObject::Bitmap(b) => Some(b.surface.clone()),
                _ => None,
            }).unwrap();
            (0..60).find(|&x| (0..20).any(|y| px.get(x, y).unwrap_or(0xFFFFFF) != 0xFFFFFF)).unwrap_or(-1)
        };
        let x0 = ink_x(&mut h, 0);
        let x2 = ink_x(&mut h, 2);
        assert!(x0 >= 2 && x2 == x0 - 2, "plain text shifts left by scroll_x: x0={x0} x2={x2}");

        // Owner-drawn WM_DRAWITEM at pos=0 and pos=35.
        h.measure_h = 20;
        let od = h.create(
            "TNewCheckListBox",
            0,
            user::WS_HSCROLL | user::WS_VSCROLL | LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS_BIT | LBS_NOINTEGRALHEIGHT,
            200,
            80,
        );
        h.add_wstr(od, "Alpha");
        h.add_wstr(od, "Beta");
        h.send_msg(od, LB_SETHORIZONTALEXTENT, 500, 0);
        h.log_draw = true;
        h.draws.clear();
        user::invalidate(&mut ctx.shared.borrow_mut().gui, od, None, true, false);
        h.send_msg(od, WM_PAINT, 0, 0);
        assert_eq!(
            h.draws,
            [
                "    WM_DRAWITEM item=0 act=1 st=0 rc=(0,0,200,20) worg=(0,0) vorg=(0,0) clip=2(0,0,200,63)",
                "    WM_DRAWITEM item=1 act=1 st=0 rc=(0,20,200,40) worg=(0,0) vorg=(0,0) clip=2(0,0,200,63)",
            ],
            "owner-draw at pos=0 ptr={ptr}"
        );
        h.send_msg(od, user::WM_HSCROLL, make_long(4, 35), 0);
        let irc = h.item_rect(od, 0);
        assert_eq!((irc.left, irc.top, irc.right, irc.bottom), (0, 0, 235, 20));
        h.draws.clear();
        user::invalidate(&mut ctx.shared.borrow_mut().gui, od, None, true, false);
        h.send_msg(od, WM_PAINT, 0, 0);
        assert_eq!(
            h.draws,
            [
                "    WM_DRAWITEM item=0 act=1 st=0 rc=(0,0,235,20) worg=(35,0) vorg=(0,0) clip=2(35,0,235,63)",
                "    WM_DRAWITEM item=1 act=1 st=0 rc=(0,20,235,40) worg=(35,0) vorg=(0,0) clip=2(35,0,235,63)",
            ],
            "owner-draw at pos=35 ptr={ptr}"
        );
        h.log_draw = false;
    }
}

#[test]
fn multicolumn_list_scrolls_horizontally_by_columns() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut h = Harness::new(&ctx, ptr);
        for dis in [0, 1] {
            let style = user::WS_HSCROLL | LBS_MULTICOLUMN | LBS_NOINTEGRALHEIGHT | if dis != 0 { LBS_DISABLENOSCROLL } else { 0 };
            let lb = h.create("LISTBOX", 0, style, 200, 64);
            let mut got = vec![h.dump("empty", lb)];
            h.send_msg(lb, LB_SETCOLUMNWIDTH, 80, 0);
            got.push(h.dump("colw_80_empty", lb));
            for _ in 0..3 {
                h.add_wstr(lb, "c");
            }
            got.push(h.dump("3_items_1col", lb));
            for _ in 0..6 {
                h.add_wstr(lb, "c");
            }
            got.push(h.dump("9_items_3cols", lb));
            h.send_msg(lb, LB_RESETCONTENT, 0, 0);
            got.push(h.dump("reset", lb));
            assert_eq!(got, kept_lines(&format!("multicol dis={dis}")), "multicol dis={dis} ptr={ptr}");
        }
    }
}

#[test]
fn inno_setup_check_list_box_draws_no_greyed_horizontal_bar_along_bottom_edge() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut h = Harness::new(&ctx, ptr);
        h.measure_h = 18;
        let style = user::WS_HSCROLL | user::WS_VSCROLL | LBS_OWNERDRAWVARIABLE | LBS_HASSTRINGS_BIT | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT;
        let lb = h.create("TNewCheckListBox", user::WS_EX_CLIENTEDGE, style, 200, 96);
        h.add_wstr(lb, "Create a &desktop icon");
        h.add_wstr(lb, "Launch Double Commander");

        let paint_and_bottom_row = |h: &mut Harness<'_>, lb: u32| -> u32 {
            user::paint_nc(&mut h.ctx.shared.borrow_mut(), lb);
            user::invalidate(&mut h.ctx.shared.borrow_mut().gui, lb, None, true, false);
            h.send_msg(lb, WM_PAINT, 0, 0);
            // Window is at (10, 10), 200x96, WS_EX_CLIENTEDGE is 2px thick, so y = 10 + 96 - 10 = 96 is inside the bottom 17px strip.
            h.ctx.shared.borrow().gdi.surfaces.get(&TOP).unwrap().get(10 + 100, 10 + 96 - 10).unwrap()
        };

        // 1. No LB_SETHORIZONTALEXTENT: bottom strip is white client area, NOT scroll_track.
        assert_eq!(paint_and_bottom_row(&mut h, lb), 0xFFFFFF, "no extent: client area to bottom edge");

        // 2. Even if ShowScrollBar + EnableScrollBar disabled SB_HORZ, setting a fitting extent (<= 196) hides it!
        h.user("ShowScrollBar", &[lb, 0, 1]);
        h.user("EnableScrollBar", &[lb, 0, 3]);
        h.send_msg(lb, LB_SETHORIZONTALEXTENT, 196, 0);
        assert_eq!(paint_and_bottom_row(&mut h, lb), 0xFFFFFF, "fitting extent 196: no greyed bar");

        // 3. Extent 197 (> 196) shows the horizontal scroll bar along the bottom edge.
        h.send_msg(lb, LB_SETHORIZONTALEXTENT, 197, 0);
        let right_track_px = {
            user::paint_nc(&mut h.ctx.shared.borrow_mut(), lb);
            h.ctx.shared.borrow().gdi.surfaces.get(&TOP).unwrap().get(10 + 200 - 2 - 20, 10 + 96 - 2 - 2).unwrap()
        };
        assert_eq!(right_track_px, LIGHT.scroll_track, "extent 197: horizontal scroll bar shown");

        // 4. Shrinking extent back to 150 hides the bar again and restores white client pixels!
        h.send_msg(lb, LB_SETHORIZONTALEXTENT, 150, 0);
        assert_eq!(paint_and_bottom_row(&mut h, lb), 0xFFFFFF, "extent 150: bar hidden again");

        // 5. With LBS_DISABLENOSCROLL, the greyed disabled bar IS drawn even when extent fits.
        let lb_dis = h.create("TNewCheckListBox", user::WS_EX_CLIENTEDGE, style | LBS_DISABLENOSCROLL, 200, 96);
        assert_eq!(paint_and_bottom_row(&mut h, lb_dis), LIGHT.scroll_track, "LBS_DISABLENOSCROLL keeps disabled bar");
    }
}
