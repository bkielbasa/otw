//! WM_NOTIFYFORMAT: which notifications each common control sends, the A
//! or the W ones, against what Windows' answered
//! `scripts/windows-oracle/nf2240.c` (#2240, testdata/nf2240-windows.txt).
//! Each kept section replayed, for a 32- and a 64-bit program, with
//! comctl32 5.82 and 6: a parent made by CreateWindowExA or W that
//! answers a number, or (-1) hands the question to DefWindowProc.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::testing::Sparse;
use crate::win32::tooltips::{DISPINFO_W, DI_TEXT, TTN_GETDISPINFOA, TTN_GETDISPINFOW};
use crate::win32::x64::View;
use crate::win32::{user, ApiContext, GuestMemory};

const ORACLE: &str = include_str!("../../testdata/nf2240-windows.txt");

const PROCS: [(u32, &str); 14] = [
    (0x7F00_0100, "OTW_ListViewProc"),
    (0x7F00_0200, "OTW_TreeViewProc"),
    (0x7F00_0300, "OTW_HeaderProc"),
    (0x7F00_0400, "OTW_ToolbarProc"),
    (0x7F00_0500, "OTW_StatusProc"),
    (0x7F00_0600, "OTW_TabProc"),
    (0x7F00_0700, "OTW_RebarProc"),
    (0x7F00_0800, "OTW_DateTimeProc"),
    (0x7F00_0900, "OTW_MonthCalProc"),
    (0x7F00_0A00, "OTW_TrackbarProc"),
    (0x7F00_0B00, "OTW_UpDownProc"),
    (0x7F00_0C00, "OTW_TooltipProc"),
    (0x7F00_0D00, "OTW_StaticProc"),
    (0x7F00_0E00, "DefWindowProcA"),
];
const PARENT: u32 = 0x110;
const PARENT_PROC: u32 = 0x40_9000;
const BLOCK: u32 = 0x2_0000;
const TEXT: u32 = 0x2_1000;
const WM_NOTIFY: u32 = 0x004E;
const WM_NOTIFYFORMAT: u32 = 0x0055;
const NF_QUERY: u32 = 3;
const NF_REQUERY: u32 = 4;
const CCM_SETUNICODEFORMAT: u32 = 0x2005;
const CCM_GETUNICODEFORMAT: u32 = 0x2006;

/// The probe's program: its window's answer, the controls that asked it
/// and the codes it heard.
struct Program {
    ctx: ApiContext,
    memory: Sparse,
    answer: i32,
    asked: Vec<String>,
    heard: Vec<i32>,
}

impl GuestMemory for Program {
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
        assert_eq!(func, PARENT_PROC);
        let ctx = self.ctx.clone();
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        match msg {
            WM_NOTIFYFORMAT => {
                assert_eq!(lparam, NF_QUERY);
                let class = ctx.shared.borrow().gui.window(wparam).map_or(String::new(), |w| w.class.clone());
                self.asked.push(format!("QUERY<{class}>"));
                if self.answer != -1 {
                    return Some(self.answer as u32);
                }
            }
            WM_NOTIFY => {
                let code = View::new(&self.memory, &crate::win32::x64::NMHDR, lparam).get32(self, 2);
                self.heard.push(code as i32);
                return Some(0);
            }
            _ => {}
        }
        Some(user::def_window_proc(&ctx, self, hwnd, msg, wparam, lparam))
    }
}

/// What a control of the probe's is called there, and its class.
const KINDS: [(&str, &str); 11] = [
    ("list", "SysListView32"),
    ("tree", "SysTreeView32"),
    ("header", "SysHeader32"),
    ("toolbar", "ToolbarWindow32"),
    ("status", "msctls_statusbar32"),
    ("tab", "SysTabControl32"),
    ("rebar", "ReBarWindow32"),
    ("date", "SysDateTimePick32"),
    ("month", "SysMonthCal32"),
    ("trackbar tips", "msctls_trackbar32"),
    ("updown", "msctls_updown32"),
];

impl Program {
    fn new(ptr: u32, v6: bool, wide: bool, answer: i32) -> Self {
        let ctx = ApiContext {
            procs: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            builtin: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            ..ApiContext::default()
        };
        user::ensure_builtin_classes(&ctx);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = ptr == 8;
            shared.uxtheme.themed = v6;
            shared.gui.screen = (1024, 768);
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, class: "Probe".into(), wndproc: PARENT_PROC, wide_created: wide, visible: true, width: 400, height: 300, ..Default::default() });
        }
        Program { ctx, memory: Sparse::new(ptr), answer, asked: Vec::new(), heard: Vec::new() }
    }

    fn send(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
        let ctx = self.ctx.clone();
        user::send(&ctx, self, hwnd, msg, wparam, lparam)
    }

    fn format(&mut self, hwnd: u32) -> u32 {
        self.send(hwnd, CCM_GETUNICODEFORMAT, 0, 0)
    }

    /// A control of `kind`, made as an ANSI program makes it, holding
    /// what `act` asks for.
    fn make(&mut self, kind: &str, parent: u32) -> u32 {
        let class = KINDS.iter().find(|k| k.0 == kind).unwrap().1;
        // LVS_REPORT; TBS_TOOLTIPS; CCS_NORESIZE | CCS_NOPARENTALIGN.
        let style = match kind {
            "list" => 0x1,
            "trackbar tips" => 0x100,
            "toolbar" | "status" | "rebar" => 0xC,
            _ => 0,
        };
        let params = user::CreateParams { class: class.into(), style: 0x5000_0000 | style, width: 200, height: 100, parent, menu: 7, ..Default::default() };
        let ctx = self.ctx.clone();
        let hwnd = user::create_window(&ctx, self, params);
        assert_ne!(hwnd, 0, "{kind}");
        hwnd
    }

    /// Dwords and pointers (`true`) put at BLOCK as C lays them out.
    fn block(&mut self, fields: &[(u64, bool)]) {
        let _ = self.memory.write_bytes(BLOCK, &[0; 0x100]);
        let ptr = self.memory.ptr_size() as usize;
        let mut at = 0usize;
        for &(value, pointer) in fields {
            let size = if pointer { ptr } else { 4 };
            at = at.next_multiple_of(size);
            self.memory.write_bytes(BLOCK + at as u32, &value.to_le_bytes()[..size]).unwrap();
            at += size;
        }
    }

    fn text(&mut self, text: &str) {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        self.memory.write_bytes(TEXT, &bytes).unwrap();
    }

    fn fill(&mut self, kind: &str, hwnd: u32) {
        const CALLBACK: (u64, bool) = (u64::MAX, true);
        match kind {
            "list" => {
                // LVCOLUMN: LVCF_WIDTH; LVITEM: LVIF_TEXT.
                self.block(&[(2, false), (0, false), (80, false)]);
                self.send(hwnd, 0x101B, 0, BLOCK);
                self.block(&[(1, false), (0, false), (0, false), (0, false), (0, false), CALLBACK]);
                assert_eq!(self.send(hwnd, 0x1007, 0, BLOCK), 0);
            }
            "tree" => {
                // TVINSERTSTRUCT: TVI_LAST, TVIF_TEXT. (TVITEM begins on a
                // pointer's edge, after two pointers.)
                self.block(&[(0, true), (0xFFFF_FFFF_FFFF_0002, true), (1, false), (0, true), (0, false), (0, false), CALLBACK]);
                assert_ne!(self.send(hwnd, 0x1100, 0, BLOCK), 0);
            }
            "header" => {
                // HDITEM: HDI_WIDTH | HDI_TEXT.
                self.block(&[(3, false), (80, false), CALLBACK]);
                assert_eq!(self.send(hwnd, 0x1201, 0, BLOCK), 0);
            }
            "toolbar" => {
                // TBBUTTON: command 100, TBSTATE_ENABLED, no text.
                self.send(hwnd, 0x041E, if self.memory.ptr_size() == 8 { 32 } else { 20 }, 0);
                self.block(&[(0, false), (100, false), (4, false), (0, true), CALLBACK]);
                self.send(hwnd, 0x0414, 1, BLOCK);
            }
            "status" => {
                self.block(&[(20, false), (u64::from(u32::MAX), false)]);
                self.send(hwnd, 0x0404, 2, BLOCK);
                self.text("a text too long for its part");
                self.send(hwnd, 0x0401, 0, TEXT);
                self.text("tip");
                self.send(hwnd, 0x0410, 0, TEXT);
            }
            _ => {}
        }
        self.heard.clear();
    }

    /// `tip` asks `hwnd` for the text of its tool `id`, as the probe's
    /// `tip_asks`.
    fn tip_asks(&mut self, hwnd: u32, tip: u32, id: u32, code: u32) {
        let _ = self.memory.write_bytes(BLOCK, &[0; 0x100]);
        let view = View::new(&self.memory, &DISPINFO_W, BLOCK);
        for (field, value) in [(0, tip), (1, id), (2, code)] {
            view.set(self, field, value);
        }
        if code == TTN_GETDISPINFOW {
            let own = view.at(crate::win32::tooltips::DI_SZTEXT);
            view.set(self, DI_TEXT, own);
        }
        self.send(hwnd, WM_NOTIFY, id, BLOCK);
    }

    /// The part of the probe's `act` replayed here; the codes heard.
    fn act(&mut self, kind: &str, hwnd: u32) -> Vec<i32> {
        self.heard.clear();
        match kind {
            "list" => {
                self.block(&[(0, false), (0, false), (0, false), (0, false), (0, false), (u64::from(TEXT), true), (300, false)]);
                self.send(hwnd, 0x102D, 0, BLOCK);
            }
            "tree" => {
                let root = self.send(hwnd, 0x110A, 0, 0);
                self.block(&[(1, false), (u64::from(root), true), (0, false), (0, false), (u64::from(TEXT), true), (300, false)]);
                assert_eq!(self.send(hwnd, 0x110C, 0, BLOCK), 1);
            }
            "header" => {
                self.block(&[(2, false), (0, false), (u64::from(TEXT), true), (0, true), (300, false)]);
                self.send(hwnd, 0x1203, 0, BLOCK);
            }
            "toolbar" | "status" => {
                let id = if kind == "toolbar" { 100 } else { 0 };
                self.tip_asks(hwnd, 0x9999, id, TTN_GETDISPINFOW);
                self.tip_asks(hwnd, 0x9999, id, TTN_GETDISPINFOA);
            }
            "date" => {
                self.text("XX yyyy");
                self.send(hwnd, 0x1005, 0, TEXT);
            }
            "trackbar tips" => {
                let tip = self.send(hwnd, 0x041E, 0, 0);
                assert_ne!(tip, 0);
                self.heard.clear();
                self.tip_asks(hwnd, tip, 0, TTN_GETDISPINFOW);
            }
            _ => {}
        }
        core::mem::take(&mut self.heard)
    }
}

/// The kept codes of what `act` does: `line` after "sends".
fn kept_codes(kind: &str, line: &str) -> Vec<i32> {
    let words = line.split("sends ").nth(1).unwrap().split(' ');
    match kind {
        // The callback's text asked, the rest is not replayed.
        "list" | "tree" | "header" => words.take(1).map(|w| w.parse().unwrap()).collect(),
        // (The date picker's -756 or -743, DTN_FORMAT: Windows asks it as
        // it draws, OTW with the format set.) (-19: TBN_ of the buttons asked first, from its size.)
        _ => words.filter(|w| *w != "-19").filter_map(|w| w.parse().ok()).collect(),
    }
}

fn number(line: &str, label: &str) -> i32 {
    line.split(label).nth(1).unwrap_or_else(|| panic!("{label} in {line}")).split([' ', ',', ':']).next().unwrap().parse().unwrap()
}

/// The kept sections: heading and lines.
fn sections() -> Vec<(&'static str, Vec<&'static str>)> {
    let mut sections: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in ORACLE.lines().filter(|l| !l.starts_with('#')) {
        match line.strip_prefix("  ") {
            Some(line) => sections.last_mut().unwrap().1.push(line),
            None => sections.push((line, Vec::new())),
        }
    }
    sections
}

fn replay(heading: &str, lines: &[&str], ptr: u32, v6: bool) {
    let what = format!("{heading} pointers of {ptr}, version 6: {v6}");
    let (names, parent) = heading.split_once(", parent ").unwrap();
    let mut p = Program::new(ptr, v6, parent.starts_with('W'), number(heading, "answers "));
    let (kind, outer) = names.split_once(" in ").map_or((names, None), |(kind, outer)| (kind, Some(outer)));
    let outer = outer.map_or(PARENT, |outer| p.make(outer, PARENT));
    p.asked.clear();
    let hwnd = p.make(kind, outer);
    let mut made = true;
    for line in lines {
        let asked = |p: &mut Program| match core::mem::take(&mut p.asked).join(" ") {
            asked if asked.is_empty() => "-".to_string(),
            asked => asked,
        };
        if line.starts_with("made ") {
            // (Its tooltip, header or arrows ask the control, not the
            // parent.)
            let told = format!("made {}, format {}", asked(&mut p), p.format(hwnd));
            assert_eq!(told, *line, "{what}");
            // A child's, the parent's or nobody's NF_QUERY: 2.
            for from in [0, PARENT, 0x9999] {
                assert_eq!(p.send(hwnd, WM_NOTIFYFORMAT, from, NF_QUERY), 2, "{what}");
            }
            p.fill(kind, hwnd);
            made = false;
        } else if line.starts_with("requery ") {
            let answer = p.send(hwnd, WM_NOTIFYFORMAT, PARENT, NF_REQUERY);
            let told = format!("requery -> {answer} {}, format {}", asked(&mut p), p.format(hwnd));
            assert_eq!(told, *line, "{what}");
        } else if line.starts_with("set ") {
            let to = number(line, "set ") as u32;
            let before = p.send(hwnd, CCM_SETUNICODEFORMAT, to, 0);
            let told = format!("set {to} -> {before} {}, format {}", asked(&mut p), p.format(hwnd));
            assert_eq!(told, *line, "{what}");
        } else if line.starts_with("the answer ") {
            p.answer = number(line, "the answer ");
            assert_eq!(p.format(hwnd), number(line, "format ") as u32, "{what}");
        }
        if line.contains("requery -> 2") {
            assert_eq!(p.answer, 2);
        }
        if line.contains("sends ") {
            assert!(!made);
            assert_eq!(p.act(kind, hwnd), kept_codes(kind, line), "{what}: {line}");
            assert!(p.asked.is_empty(), "{what}: asked again by {line}");
        }
        // (The kept sections of controls that send nothing leave the
        // changed answer out: it is changed before the requery.)
        if line.starts_with("made ") && !lines.iter().any(|l| l.starts_with("the answer ")) && lines.iter().any(|l| l.starts_with("requery ")) {
            p.answer = 2;
        }
    }
}

fn replay_all(of: impl Fn(&str) -> bool) -> usize {
    let mut count = 0;
    for (heading, lines) in sections().into_iter().filter(|s| of(s.0)) {
        for (ptr, v6) in [(4, false), (4, true), (8, false), (8, true)] {
            replay(heading, &lines, ptr, v6);
        }
        count += 1;
    }
    count
}

/// Every control that asks: once, as it is made, the A or W kind from
/// then on, until NF_REQUERY or CCM_SETUNICODEFORMAT.
#[test]
fn each_control_sends_the_notifications_its_parent_asked_for() {
    assert_eq!(replay_all(|heading| !heading.contains(" in ")), KINDS.len() * 4);
}

/// In a rebar: the rebar is asked and says W, the program hears what it
/// asked the rebar for.
#[test]
fn a_control_in_a_rebar_sends_what_the_rebars_parent_asked_for() {
    assert_eq!(replay_all(|heading| heading.contains(" in rebar")), 12);
}
