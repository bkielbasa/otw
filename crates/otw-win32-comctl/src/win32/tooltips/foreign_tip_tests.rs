//! What a toolbar answers a tooltip that is not its own, replayed from Windows (#1296).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::test_support::PROCS;
use crate::win32::controls::NF_REQUERY;
use crate::win32::nt6::testing::Sparse;

const TOP: u32 = 0x100;
const PANE: u32 = 0x180;
const TOP_W: u32 = 0x40_9000;
const TOP_A: u32 = 0x40_9004;
const PANE_W: u32 = 0x40_9100;
const PANE_A: u32 = 0x40_9104;
const BAR_PROC: u32 = 0x40_9200;
const TB_BUTTONSTRUCTSIZE: u32 = 0x41E;
const TB_SETEXTENDEDSTYLE: u32 = 0x454;
const TB_ADDSTRINGA: u32 = 0x41C;
const TB_ADDSTRINGW: u32 = 0x44D;
const TB_ADDBUTTONSA: u32 = 0x414;
const TB_ADDBUTTONSW: u32 = 0x444;
const TB_GETRECT: u32 = 0x433;
const TTS_ALWAYSTIP: u32 = 0x1;
const WS_EX_TOPMOST: u32 = 0x8;
const STRINGS: u32 = 0x2_2000;
const BUTTONS: u32 = 0x2_4000;
const ASK: u32 = 0x2_6000;
const TI_AT: u32 = 0x2_8000;
const BUF: u32 = 0x2_9000;
const RECT_AT: u32 = 0x2_9400;
const PARENT_W: u32 = 0x2_F000;
const PARENT_A: u32 = 0x2_F200;

/// tb1296.c's program: its parent (W or A) writing down every
/// WM_NOTIFY and WM_NOTIFYFORMAT, answering as `answers` says; the
/// toolbar subclassed, writing down what a tooltip sends it while
/// `bar_logging`; the pane a DefWindowProc window.
struct Probe {
    memory: Sparse,
    ctx: Option<ApiContext>,
    notes: String,
    answers: u32,
    bar_logging: bool,
    bar: u32,
    own: u32,
    ours: u32,
    pane: u32,
}

impl Probe {
    fn ctx(&self) -> ApiContext {
        self.ctx.clone().unwrap()
    }

    /// tb1296.c's `who`.
    fn who(&self, h: u32) -> String {
        match h {
            0 => "0".into(),
            TOP => "parent".into(),
            h if h == self.bar => "bar".into(),
            h if h == self.ours => "ours".into(),
            h if h == self.own => "own".into(),
            h if h == self.pane => "pane".into(),
            h => self.ctx().shared.borrow().gui.window(h).map_or(String::new(), |w| w.class.clone()),
        }
    }

    /// tb1296.c's `id_of`.
    fn id_of(&self, id: u64) -> String {
        if id != 0 && id == u64::from(self.bar) {
            "bar".into()
        } else if id != 0 && id == u64::from(self.pane) && self.pane != 0 {
            "pane".into()
        } else {
            (id as u32 as i32).to_string()
        }
    }

    /// tb1296.c's `place` and the text there.
    fn place(&mut self, raw: u64, sz: u32, wide: bool) -> (String, String) {
        let x64 = self.memory.ptr_size() == 8;
        if raw == 0 {
            ("null".into(), String::new())
        } else if raw == callback_ptr(x64) {
            ("callback".into(), String::new())
        } else if raw < 0x10000 {
            (format!("id {raw}"), String::new())
        } else {
            let text = crate::win32::nt6::read_text(self, raw as u32, wide);
            (if raw == u64::from(sz) { "szText" } else { "other" }.into(), text)
        }
    }

    /// tb1296.c's `dispinfo_note`.
    fn dispinfo_note(&mut self, tag: &str, lparam: u32) {
        let code = View::new(&self.memory, &crate::win32::x64::NMHDR, lparam).get32(self, 2);
        let wide = code == TTN_GETDISPINFOW;
        let view = View::new(&self.memory, if wide { &DISPINFO_W } else { &DISPINFO_A }, lparam);
        let (from, id, raw, sz) = (view.get32(self, 0), view.get(self, 1), view.get(self, DI_TEXT), view.at(DI_SZTEXT));
        let (flags, lp, hinst) = (view.get32(self, DI_FLAGS), view.get(self, DI_LPARAM) as u32, view.get(self, DI_HINST));
        let (place, text) = self.place(raw, sz, wide);
        let entry = format!(
            " {tag}TTN_GETDISPINFO{}(from {}, id {}, {place} \"{text}\", flags {flags:x}, lParam {lp:x}, hinst {})",
            if wide { "W" } else { "A" },
            self.who(from),
            self.id_of(id),
            if hinst != 0 { "set" } else { "0" }
        );
        self.notes += &entry;
    }

    fn parent_proc(&mut self, msg: u32, wparam: u32, lparam: u32, wide: bool) -> u32 {
        if msg == WM_NOTIFYFORMAT {
            let answer = if wide { NFR_UNICODE } else { NFR_ANSI };
            let entry = format!(" parent WM_NOTIFYFORMAT(from {}, {}) -> {answer}", self.who(wparam), nf(lparam));
            self.notes += &entry;
            return answer;
        }
        if msg != WM_NOTIFY {
            return 0;
        }
        let view = View::new(&self.memory, &crate::win32::x64::NMHDR, lparam);
        let (from, id, code) = (view.get32(self, 0), view.get(self, 1), view.get32(self, 2));
        match code {
            TBN_GETINFOTIPW | TBN_GETINFOTIPA => {
                let wide = code == TBN_GETINFOTIPW;
                let info = View::new(&self.memory, &GETINFOTIP, lparam);
                let (at, cch, item) = (info.get32(self, 3), info.get32(self, 4), info.get32(self, 5));
                let text = if at == 0 { String::new() } else { crate::win32::nt6::read_text(self, at, wide) };
                let entry = format!(" parent TBN_GETINFOTIP{}(from {}, item {item}, {cch}, \"{text}\")", if wide { "W" } else { "A" }, self.who(from));
                self.notes += &entry;
                if self.answers == 2 && at != 0 {
                    crate::win32::nt6::write_text(self, at, if wide { "InfoW" } else { "InfoA" }, wide);
                }
            }
            TTN_GETDISPINFOW | TTN_GETDISPINFOA => {
                self.dispinfo_note("parent ", lparam);
                if self.answers == 1 {
                    let wide = code == TTN_GETDISPINFOW;
                    let at = if wide { PARENT_W } else { PARENT_A };
                    crate::win32::nt6::write_text(self, at, if wide { "ParentW" } else { "ParentA" }, wide);
                    View::new(&self.memory, if wide { &DISPINFO_W } else { &DISPINFO_A }, lparam).set(self, DI_TEXT, at);
                }
            }
            _ => {
                let entry = format!(" parent notify {}(from {}, id {})", code as i32, self.who(from), self.id_of(id));
                self.notes += &entry;
            }
        }
        0
    }

    /// tb1296.c's `bar_proc` (the toolbar's own procedure called) and
    /// `pane_proc` (DefWindowProc; what it answers not written down).
    fn tool_window_proc(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32, bar: bool) -> u32 {
        let code = if msg == WM_NOTIFY { View::new(&self.memory, &crate::win32::x64::NMHDR, lparam).get32(self, 2) } else { 0 };
        let log = self.bar_logging && (msg == WM_NOTIFYFORMAT || (msg == WM_NOTIFY && matches!(code, TTN_GETDISPINFOW | TTN_GETDISPINFOA)));
        let name = if bar { "bar" } else { "pane" };
        if log && msg == WM_NOTIFY {
            self.dispinfo_note(&format!("{name}<-"), lparam);
        }
        let ctx = self.ctx();
        let answer = if bar { crate::win32::commctrl::toolbar_proc(&ctx, self, hwnd, msg, wparam, lparam) } else { user::def_window_proc(&ctx, self, hwnd, msg, wparam, lparam) };
        if log && msg == WM_NOTIFYFORMAT {
            let entry = format!(" {name}<-WM_NOTIFYFORMAT(from {}, {}) -> {answer}", self.who(wparam), nf(lparam));
            self.notes += &entry;
        }
        if log && msg == WM_NOTIFY && bar {
            self.notes += " ->";
            self.dispinfo_note("", lparam);
        }
        answer
    }
}

fn nf(how: u32) -> &'static str {
    match how {
        NF_QUERY => "NF_QUERY",
        NF_REQUERY => "NF_REQUERY",
        _ => "other",
    }
}

impl GuestMemory for Probe {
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
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        Some(match func {
            TOP_W | TOP_A => self.parent_proc(msg, wparam, lparam, func == TOP_W),
            BAR_PROC => self.tool_window_proc(hwnd, msg, wparam, lparam, true),
            PANE_W | PANE_A => self.tool_window_proc(hwnd, msg, wparam, lparam, false),
            other => panic!("no procedure at {other:#x}"),
        })
    }
}

/// tb1296.c's program: its parent W or A, nothing else yet.
fn probe(ptr_size: u32, wide: bool, answers: u32) -> (ApiContext, Probe) {
    let ctx = ApiContext {
        builtin: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        procs: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        ..ApiContext::default()
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = ptr_size == 8;
        shared.gui.screen = (1024, 768);
        let proc = if wide { TOP_W } else { TOP_A };
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: TOP, wndproc: proc, x: 100, y: 100, width: 800, height: 340, visible: true, class: if wide { "Tb1296" } else { "Tb1296A" }.into(), wide_created: wide, ..Default::default() });
        shared.gui.active_hwnd = TOP;
        for proc in [TOP_W, PANE_W, BAR_PROC] {
            shared.gui.unicode_procs.insert(proc);
        }
    }
    let p = Probe { memory: Sparse::new(ptr_size), ctx: Some(ctx.clone()), notes: String::new(), answers, bar_logging: false, bar: 0, own: 0, ours: 0, pane: 0 };
    (ctx, p)
}

/// tb1296.c's `make_bar` (no image list: nothing it prints depends on
/// the buttons' sizes).
fn make_bar(ctx: &ApiContext, p: &mut Probe, wide: bool, kind: u32) -> u32 {
    let style = 0x5000_0000 | 0x4 | 0x8 | 0x40 | TBSTYLE_LIST | if kind != 1 { TBSTYLE_TOOLTIPS } else { 0 };
    let params = user::CreateParams { class: "ToolbarWindow32".into(), style, parent: TOP, x: 10, y: 150, width: 700, height: 40, menu: 102, wide, ..Default::default() };
    let bar = user::create_window(ctx, p, params);
    assert_ne!(bar, 0);
    p.bar = bar;
    let x64 = p.ptr_size() == 8;
    let size = if x64 { 32 } else { 20 };
    user::send(ctx, p, bar, TB_BUTTONSTRUCTSIZE, size, 0);
    user::send(ctx, p, bar, TB_SETEXTENDEDSTYLE, 0, TBSTYLE_EX_MIXEDBUTTONS);
    let put = |p: &mut Probe, at: u32, text: &str| {
        crate::win32::nt6::write_text(p, at, text, wide);
        at
    };
    put(p, STRINGS, "Numbered\0");
    user::send(ctx, p, bar, if wide { TB_ADDSTRINGW } else { TB_ADDSTRINGA }, 0, STRINGS);
    let (text, none, shown) = (put(p, STRINGS + 0x100, "Text"), put(p, STRINGS + 0x200, "None"), put(p, STRINGS + 0x300, "Shown"));
    // (image, command, style, iString), as tb1296.c's.
    let buttons: [(i32, u32, u8, u32); 5] = [(0, 1, 0, text), (1, 2, 0, 0), (2, 3, 0, u32::MAX), (-2, 4, 0, none), (0, 5, BTNS_SHOWTEXT, shown)];
    for (i, (image, command, style, string)) in buttons.into_iter().enumerate() {
        let at = BUTTONS + size * i as u32;
        let _ = p.write_bytes(at, &vec![0u8; size as usize]);
        let _ = p.write_u32(at, image as u32);
        let _ = p.write_u32(at + 4, command);
        let _ = p.write_bytes(at + 8, &[0x04, style]);
        let string_at = if x64 { 24 } else { 16 };
        let _ = p.write_u32(at + string_at, string);
        if x64 && string == u32::MAX {
            let _ = p.write_u32(at + string_at + 4, u32::MAX);
        }
    }
    user::send(ctx, p, bar, if wide { TB_ADDBUTTONSW } else { TB_ADDBUTTONSA }, 5, BUTTONS);
    user::update_window(ctx, p, bar);
    bar
}

/// tb1296.c's `ask`: TTN_GETDISPINFOW then A sent to the toolbar from
/// tooltip `from`.
fn ask(ctx: &ApiContext, p: &mut Probe, from: u32, id: u64, idishwnd: bool) -> String {
    let bar = p.bar;
    let mut line = String::new();
    for wide in [true, false] {
        let layout = if wide { &DISPINFO_W } else { &DISPINFO_A };
        let _ = p.write_bytes(ASK, &vec![0u8; layout.size(true) as usize]);
        let view = View::new(p, layout, ASK);
        view.set(p, 0, from);
        view.set_wide(p, 1, id);
        view.set(p, DI_CODE, if wide { TTN_GETDISPINFOW } else { TTN_GETDISPINFOA });
        view.set(p, DI_FLAGS, if wide { 0x40 } else { 0 } | u32::from(idishwnd));
        let sz = view.at(DI_SZTEXT);
        view.set(p, DI_TEXT, sz);
        view.set(p, DI_LPARAM, 0x55);
        p.notes.clear();
        let answer = user::send(ctx, p, bar, WM_NOTIFY, id as u32, ASK);
        let raw = view.get(p, DI_TEXT);
        let (place, text) = p.place(raw, sz, wide);
        let (flags, lp, hinst) = (view.get32(p, DI_FLAGS), view.get(p, DI_LPARAM) as u32, view.get(p, DI_HINST));
        let hinst = if hinst != 0 { "set" } else { "0" };
        if wide {
            line = format!("    {} asks {}: W -> {}{}; {place} \"{text}\" flags {flags:x} lParam {lp:x} hinst {hinst}", p.who(from), p.id_of(id), answer as i32, p.notes);
        } else {
            line += &format!("; A -> {}{}; {place} \"{text}\" flags {flags:x} lParam {lp:x} hinst {hinst}", answer as i32, p.notes);
        }
    }
    line
}

fn format_from(ctx: &ApiContext, p: &mut Probe, from: u32, how: u32) -> String {
    p.notes.clear();
    let bar = p.bar;
    let answer = user::send(ctx, p, bar, WM_NOTIFYFORMAT, from, how);
    format!(" {} {} -> {}{};", p.who(from), nf(how), answer as i32, p.notes)
}

fn tool_info(p: &mut Probe, flags: u32, hwnd: u32, id: u64, rect: Rect, text: u64) {
    let x64 = p.ptr_size() == 8;
    let _ = p.write_bytes(TI_AT, &[0u8; 80]);
    let view = View::new(p, &TOOLINFO, TI_AT);
    view.set(p, TI_SIZE, v2_size(x64));
    view.set(p, TI_FLAGS, flags);
    view.set(p, TI_HWND, hwnd);
    view.set_wide(p, TI_ID, id);
    let _ = crate::win32::gdi::write_rect(p, view.at(TI_RECT), rect);
    view.set_wide(p, TI_TEXT, text);
}

/// tb1296.c's `add_tool`: a callback tool, its flags after.
fn add_tool(ctx: &ApiContext, p: &mut Probe, hwnd: u32, id: u64, flags: u32, rect: Rect) -> String {
    let x64 = p.ptr_size() == 8;
    tool_info(p, flags, hwnd, id, rect, callback_ptr(x64));
    p.notes.clear();
    p.bar_logging = true;
    let ours = p.ours;
    let answer = user::send(ctx, p, ours, TTM_ADDTOOLW, 0, TI_AT);
    p.bar_logging = false;
    tool_info(p, 0, hwnd, id, Rect::default(), 0);
    user::send(ctx, p, ours, TTM_GETTOOLINFOW, 0, TI_AT);
    let flags = View::new(p, &TOOLINFO, TI_AT).get32(p, TI_FLAGS);
    format!("    add {} -> {} flags {flags:x}{}", p.id_of(id), answer as i32, p.notes)
}

/// tb1296.c's `get_text`.
fn get_text(ctx: &ApiContext, p: &mut Probe, hwnd: u32, id: u64) -> String {
    let _ = p.write_bytes(BUF, &[0u8; 200]);
    tool_info(p, 0, hwnd, id, Rect::default(), u64::from(BUF));
    p.notes.clear();
    p.bar_logging = true;
    let ours = p.ours;
    user::send(ctx, p, ours, TTM_GETTEXTW, 100, TI_AT);
    p.bar_logging = false;
    let text = crate::win32::nt6::read_text(p, BUF, true);
    format!("    text {}:{}; \"{text}\"", p.id_of(id), p.notes)
}

/// tb1296.c's `one_case`.
fn one_case(ptr_size: u32, v6: bool, wide: bool, kind: u32, answers: u32) -> Vec<String> {
    let (ctx, mut p) = probe(ptr_size, wide, answers);
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    let p = &mut p;
    let mut lines = Vec::new();
    p.bar = make_bar(&ctx, p, wide, kind);
    let bar = p.bar;
    p.own = user::send(&ctx, p, bar, TB_GETTOOLTIPS, 0, 0);
    let params = user::CreateParams { class: "tooltips_class32".into(), ex_style: WS_EX_TOPMOST, style: WS_POPUP | TTS_ALWAYSTIP, parent: TOP, wide, ..Default::default() };
    p.ours = user::create_window(&ctx, p, params);
    assert_ne!(p.ours, 0);
    let ours = p.ours;
    if kind == 2 {
        user::send(&ctx, p, bar, TB_SETTOOLTIPS, ours, 0);
    }
    let kinds = ["TBSTYLE_TOOLTIPS", "no TBSTYLE_TOOLTIPS", "TB_SETTOOLTIPS ours"];
    let modes = ["silent", "answering TTN_GETDISPINFO", "answering TBN_GETINFOTIP"];
    let notes = core::mem::take(&mut p.notes);
    let now = user::send(&ctx, p, bar, TB_GETTOOLTIPS, 0, 0);
    lines.push(format!("  {} parent, {}, parent {}:{notes}; TB_GETTOOLTIPS {}", if wide { "Unicode" } else { "ANSI" }, kinds[kind as usize], modes[answers as usize], p.who(now)));
    // The toolbar subclassed (SetWindowLongPtrW).
    ctx.shared.borrow_mut().gui.window_mut(bar).unwrap().wndproc = BAR_PROC;
    let mut line = "    WM_NOTIFYFORMAT:".to_string();
    line += &format_from(&ctx, p, ours, NF_QUERY);
    let own = p.own;
    if own != 0 {
        line += &format_from(&ctx, p, own, NF_QUERY);
    }
    line += &format_from(&ctx, p, TOP, NF_QUERY);
    line += &format_from(&ctx, p, 0, NF_QUERY);
    lines.push(line);
    for asker in [ours, own] {
        if asker == 0 {
            continue;
        }
        for id in 1..=5 {
            lines.push(ask(&ctx, p, asker, id, false));
        }
        lines.push(ask(&ctx, p, asker, 7, false));
        lines.push(ask(&ctx, p, asker, u64::from(bar), true));
    }
    lines.push(add_tool(&ctx, p, bar, u64::from(bar), TTF_IDISHWND, Rect::default()));
    for id in 1..=5u32 {
        user::send(&ctx, p, bar, TB_GETRECT, id, RECT_AT);
        let rect = crate::win32::gdi::read_rect(p, RECT_AT).unwrap_or_default();
        lines.push(add_tool(&ctx, p, bar, u64::from(id), 0, rect));
    }
    lines.push(add_tool(&ctx, p, bar, 7, 0, Rect::new(600, 0, 640, 22)));
    lines.push(get_text(&ctx, p, bar, u64::from(bar)));
    for id in 1..=5 {
        lines.push(get_text(&ctx, p, bar, id));
    }
    lines.push(get_text(&ctx, p, bar, 7));
    {
        let mut shared = ctx.shared.borrow_mut();
        let proc = if wide { PANE_W } else { PANE_A };
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: PANE, wndproc: proc, parent: TOP, id: 103, style: WS_CHILD, x: 10, y: 200, width: 100, height: 40, visible: true, class: if wide { "Tb1296Pane" } else { "Tb1296PaneA" }.into(), wide_created: wide, ..Default::default() });
    }
    p.pane = PANE;
    lines.push(add_tool(&ctx, p, PANE, 9, 0, Rect::new(0, 0, 50, 40)));
    lines.push(add_tool(&ctx, p, PANE, u64::from(PANE), TTF_IDISHWND, Rect::default()));
    lines.push(get_text(&ctx, p, PANE, 9));
    lines.push(get_text(&ctx, p, PANE, u64::from(PANE)));
    lines.push(format!("    WM_NOTIFYFORMAT:{}", format_from(&ctx, p, ours, NF_REQUERY)));
    lines
}

/// #1296: a toolbar answers any tooltip as it does its own, comctl32
/// versions 5 and 6, replayed from Windows Server 2025
/// (`scripts/windows-oracle/tb1296.c`, run 50987936117, kept as
/// `testdata/tb1296-windows.txt` and `tb1296v6-windows.txt`, 64-bit;
/// 32-bit and Server 2022 the same): WM_NOTIFYFORMAT NF_QUERY answered
/// Unicode whoever asks, NF_REQUERY the parent asked and its answer
/// given; TTN_GETDISPINFOW for a button from any tooltip answered with
/// TBN_GETINFOTIP, the parent's TTN_GETDISPINFO (A to an ANSI parent)
/// and the label TBSTYLE_EX_MIXEDBUTTONS hides, for a toolbar with
/// TBSTYLE_TOOLTIPS or without; for an id that is no button (the
/// toolbar's own included) nothing, the parent not asked;
/// TTN_GETDISPINFOA passed to the parent as it came. A tooltip asks only
/// the tool's window, never its parent; version 5's asks
/// TTN_GETDISPINFOA after a TTN_GETDISPINFOW that gave nothing, version
/// 6's nothing more. Every line the probe printed is compared, 32-bit
/// and 64-bit.
#[test]
fn a_toolbar_answers_any_tooltip_as_windows_does() {
    let mut checked = 0;
    let mut wrong: Vec<String> = Vec::new();
    for (oracle, v6) in [(include_str!("../testdata/tb1296-windows.txt"), false), (include_str!("../testdata/tb1296v6-windows.txt"), true)] {
        for ptr_size in [8, 4] {
            let mut got = vec![format!("tb1296: comctl32 {}, {}-bit", if v6 { 6 } else { 5 }, ptr_size * 8)];
            for wide in [true, false] {
                for kind in 0..3 {
                    for answers in 0..3 {
                        got.extend(one_case(ptr_size, v6, wide, kind, answers));
                    }
                }
            }
            got.push("done".into());
            let expected: Vec<&str> = oracle.lines().collect();
            assert_eq!(expected.len(), got.len(), "v6 {v6} {ptr_size}: lines");
            for (i, (want, have)) in expected.iter().zip(&got).enumerate() {
                checked += 1;
                // (The first line names the build: 64-bit kept, 32-bit the
                // same but for it.)
                if i == 0 && ptr_size == 4 {
                    assert_eq!(*want, format!("tb1296: comctl32 {}, 64-bit", if v6 { 6 } else { 5 }));
                    continue;
                }
                if *want != have.as_str() {
                    wrong.push(format!("v6 {v6} {ptr_size} line {}\n  windows: {want}\n  otw:     {have}", i + 1));
                }
            }
        }
    }
    assert_eq!(checked, 2 * 2 * 590);
    assert!(wrong.is_empty(), "{} of {checked} lines differ:\n{}", wrong.len(), wrong.iter().take(10).cloned().collect::<Vec<_>>().join("\n"));
}
