//! WM_NOTIFYFORMAT and forwarded WM_NOTIFY (#2240, #2569): which
//! notifications each common control sends, the A or the W ones, and how
//! a rebar, pager, tab control, toolbar and status bar pass a child's or
//! tooltip's WM_NOTIFY on to their own parent, against Windows' answers
//! to `scripts/windows-oracle/nf2240.c` (testdata/nf2240-windows.txt).
//! Each kept section replayed, for a 32- and a 64-bit program, with
//! comctl32 5.82 and 6: a parent made by CreateWindowExA or W that
//! answers a number, or (-1) hands the question to DefWindowProc.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::testing::Sparse;
use crate::win32::tooltips::{DISPINFO_A, DISPINFO_W, DI_FLAGS, DI_HINST, DI_LPARAM, DI_SZTEXT, DI_TEXT, TTN_GETDISPINFOA, TTN_GETDISPINFOW};
use crate::win32::x64::{Layout, View, F};
use crate::win32::{unicode, user, ApiContext, GuestMemory};

const COMBOBOXEXITEM: Layout = Layout::new(&[F::D, F::P, F::P, F::D, F::D, F::D, F::D, F::D, F::P]);
const GETINFOTIP: Layout = Layout::new(&[F::P, F::P, F::D, F::P, F::D, F::D, F::P]);

const ORACLE: &str = include_str!("../../testdata/nf2240-windows.txt");

const PROCS: [(u32, &str); 19] = [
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
    (0x7F00_0F00, "OTW_PagerProc"),
    (0x7F00_1000, "OTW_ComboBoxExProc"),
    (0x7F00_1100, "OTW_ComboBoxProc"),
    (0x7F00_1200, "OTW_ListBoxProc"),
    (0x7F00_1300, "OTW_EditProc"),
];
const PARENT: u32 = 0x110;
const PARENT_PROC: u32 = 0x40_9000;
const SUBCLASS_PROC: u32 = 0x40_9100;
const BLOCK: u32 = 0x2_0000;
const TEXT: u32 = 0x2_1000;
const REPLY_TEXT: u32 = 0x2_2000;
const WM_NOTIFY: u32 = 0x004E;
const WM_NOTIFYFORMAT: u32 = 0x0055;
const NF_QUERY: u32 = 3;
const NF_REQUERY: u32 = 4;
const CCM_SETUNICODEFORMAT: u32 = 0x2005;
const CCM_GETUNICODEFORMAT: u32 = 0x2006;

/// How the parent window answers a notification beyond recording its code.
#[derive(Clone, Default)]
enum Reply {
    #[default]
    None,
    /// Fill ANSI text into the notification's own buffer (and optional image).
    Buffer(Vec<u8>, Option<i32>),
    /// Point the notification's text field at `REPLY_TEXT` holding ANSI bytes.
    Pointer(Vec<u8>),
    /// Point `NMTTDISPINFOA::lpszText` at resource ID `id` with `hinst` and `lParam`.
    Resource { id: u32, hinst: u32, lparam: u64 },
}

/// The probe's program: its window's answer, the controls that asked it,
/// the codes a subclassed container saw, and the codes the parent heard.
struct Program {
    ctx: ApiContext,
    memory: Sparse,
    answer: i32,
    asked: Vec<String>,
    subclassed_orig: u32,
    subclass_heard: Vec<i32>,
    heard: Vec<i32>,
    parent_details: Vec<String>,
    reply: Reply,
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
        let ctx = self.ctx.clone();
        let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
        if func == SUBCLASS_PROC {
            if msg == WM_NOTIFY && lparam != 0 {
                let code = View::new(&self.memory, &crate::win32::x64::NMHDR, lparam).get32(self, 2) as i32;
                self.subclass_heard.push(code);
            }
            let orig = self.subclassed_orig;
            return Some(user::call_wndproc(&ctx, self, orig, hwnd, msg, wparam, lparam));
        }
        assert_eq!(func, PARENT_PROC);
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
                let header = crate::win32::x64::NMHDR.size(self.memory.ptr_size() == 8);
                let code = View::new(&self.memory, &crate::win32::x64::NMHDR, lparam).get32(self, 2) as i32;
                // (As nf2240.c's parent_hears: NM_CUSTOMDRAW, NM_SETCURSOR,
                // NM_NCHITTEST are not logged.)
                if matches!(code, -12 | -17 | -24) {
                    return Some(0);
                }
                self.heard.push(code);
                self.inspect_and_reply(code, lparam, header);
                return Some(0);
            }
            _ => {}
        }
        Some(user::def_window_proc(&ctx, self, hwnd, msg, wparam, lparam))
    }
}

/// What a control of the probe's is called there, and its class.
const KINDS: [(&str, &str); 15] = [
    ("list", "SysListView32"),
    ("tree", "SysTreeView32"),
    ("header", "SysHeader32"),
    ("toolbar", "ToolbarWindow32"),
    ("toolbar plain", "ToolbarWindow32"),
    ("status", "msctls_statusbar32"),
    ("tab", "SysTabControl32"),
    ("rebar", "ReBarWindow32"),
    ("date", "SysDateTimePick32"),
    ("month", "SysMonthCal32"),
    ("trackbar tips", "msctls_trackbar32"),
    ("updown", "msctls_updown32"),
    ("pager", "SysPager"),
    ("comboex", "ComboBoxEx32"),
    ("static", "Static"),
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
            shared.gui.active_hwnd = PARENT;
        }
        Program {
            ctx,
            memory: Sparse::new(ptr),
            answer,
            asked: Vec::new(),
            subclassed_orig: 0,
            subclass_heard: Vec::new(),
            heard: Vec::new(),
            parent_details: Vec::new(),
            reply: Reply::None,
        }
    }

    fn inspect_and_reply(&mut self, code: i32, lparam: u32, header: u32) {
        let reply = self.reply.clone();
        match code {
            // LVN_GETDISPINFOA (-150), LVN_BEGINLABELEDITA (-105), LVN_ENDLABELEDITA (-106)
            -150 | -105 | -106 => {
                let lv = View::new(&self.memory, &crate::win32::x64::LVITEM, lparam + header);
                let va = lv.get32(self, 5);
                if va != 0 {
                    let s = String::from_utf8_lossy(&crate::win32::read_cstr(self, va)).into_owned();
                    self.parent_details.push(format!("lvi:{code}:{s}"));
                }
                match reply {
                    Reply::Buffer(bytes, img) if va != 0 => {
                        let _ = self.memory.write_bytes(va, &[&bytes[..], b"\0"].concat());
                        if let Some(img) = img {
                            lv.set(self, 7, img as u32);
                        }
                    }
                    Reply::Pointer(bytes) => {
                        let _ = self.memory.write_bytes(REPLY_TEXT, &[&bytes[..], b"\0"].concat());
                        lv.set(self, 5, REPLY_TEXT);
                    }
                    _ => {}
                }
            }
            // LVN_ODFINDITEMA (-152)
            -152 => {
                let ptr = self.memory.ptr_size();
                let find = (header + 4).next_multiple_of(ptr);
                let psz = self.memory.read_u32(lparam + find + ptr).unwrap_or(0);
                let s = String::from_utf8_lossy(&crate::win32::read_cstr(self, psz)).into_owned();
                self.parent_details.push(format!("find:{s}"));
            }
            // TVN_GETDISPINFOA (-403)
            -403 => {
                let tv = View::new(&self.memory, &crate::win32::x64::TVITEM, lparam + header);
                let va = tv.get32(self, 4);
                if let Reply::Buffer(bytes, img) = reply {
                    if va != 0 {
                        let _ = self.memory.write_bytes(va, &[&bytes[..], b"\0"].concat());
                    }
                    if let Some(img) = img {
                        tv.set(self, 6, img as u32);
                    }
                }
            }
            // HDN_GETDISPINFOA (-309)
            -309 => {
                let hd = View::new(&self.memory, &crate::win32::header::NMHDDISPINFO, lparam);
                let va = hd.get32(self, 6);
                if let Reply::Buffer(bytes, img) = reply {
                    if va != 0 {
                        let _ = self.memory.write_bytes(va, &[&bytes[..], b"\0"].concat());
                    }
                    if let Some(img) = img {
                        hd.set(self, 8, img as u32);
                    }
                }
            }
            // CBEN_GETDISPINFOA (-800)
            -800 => {
                let cbe = View::new(&self.memory, &COMBOBOXEXITEM, lparam + header);
                let va = cbe.get32(self, 2);
                if let Reply::Buffer(bytes, img) = reply {
                    if va != 0 {
                        let _ = self.memory.write_bytes(va, &[&bytes[..], b"\0"].concat());
                    }
                    if let Some(img) = img {
                        cbe.set(self, 4, img as u32);
                    }
                }
            }
            // CBEN_ENDEDITA (-805): NMCBEENDEDITA has 260 ANSI bytes before iWhy.
            -805 => {
                let changed = self.memory.read_u32(lparam + header).unwrap_or(0) as i32;
                let sel = self.memory.read_u32(lparam + header + 4).unwrap_or(0) as i32;
                let text = String::from_utf8_lossy(&crate::win32::read_cstr(self, lparam + header + 8)).into_owned();
                let why = self.memory.read_u32(lparam + header + 8 + 260).unwrap_or(0);
                self.parent_details.push(format!("endeditA:{changed}:{sel}:{why}:{text}"));
            }
            // DTN_FORMATQUERYA (-755) and DTN_FORMATA (-756)
            -755 => {
                let v = View::new(&self.memory, &crate::win32::datetime::NMDATETIMEFORMATQUERY, lparam);
                let fmt_va = v.get32(self, 4);
                let fmt = String::from_utf8_lossy(&crate::win32::read_cstr(self, fmt_va)).into_owned();
                self.parent_details.push(format!("dtq:{fmt}"));
                let _ = self.memory.write_u32(v.at(5), 42);
            }
            -756 => {
                let v = View::new(&self.memory, &crate::win32::datetime::NMDATETIMEFORMAT, lparam);
                let fmt_va = v.get32(self, 4);
                let fmt = String::from_utf8_lossy(&crate::win32::read_cstr(self, fmt_va)).into_owned();
                self.parent_details.push(format!("dtf:{fmt}"));
                if let Reply::Buffer(bytes, _) = reply {
                    let disp = v.get32(self, 6);
                    if disp != 0 {
                        let _ = self.memory.write_bytes(disp, &[&bytes[..], b"\0"].concat());
                    }
                }
            }
            // TBN_GETINFOTIPA (-718)
            -718 => {
                let v = View::new(&self.memory, &GETINFOTIP, lparam);
                if let Reply::Buffer(bytes, _) = reply {
                    let va = v.get32(self, 3);
                    if va != 0 {
                        let _ = self.memory.write_bytes(va, &[&bytes[..], b"\0"].concat());
                    }
                }
            }
            // TTN_GETDISPINFOA (-520) and TTN_GETDISPINFOW (-530)
            -520 => {
                let av = View::new(&self.memory, &DISPINFO_A, lparam);
                match reply {
                    Reply::Buffer(bytes, _) => {
                        let _ = self.memory.write_bytes(av.at(DI_SZTEXT), &[&bytes[..], b"\0"].concat());
                    }
                    Reply::Pointer(bytes) => {
                        let _ = self.memory.write_bytes(REPLY_TEXT, &[&bytes[..], b"\0"].concat());
                        av.set(self, DI_TEXT, REPLY_TEXT);
                    }
                    Reply::Resource { id, hinst, lparam: lp } => {
                        av.set(self, DI_TEXT, id);
                        av.set(self, DI_HINST, hinst);
                        av.set_wide(self, DI_LPARAM, lp);
                        av.set(self, DI_FLAGS, 0x8000);
                    }
                    Reply::None => {}
                }
            }
            -530 => {
                let wv = View::new(&self.memory, &DISPINFO_W, lparam);
                if let Reply::Buffer(bytes, _) = reply {
                    let units = unicode::ansi_to_wide(&bytes);
                    unicode::write_wide(self, wv.at(DI_SZTEXT), &units, true);
                }
            }
            _ => {}
        }
    }

    fn send(&mut self, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
        let ctx = self.ctx.clone();
        user::send(&ctx, self, hwnd, msg, wparam, lparam)
    }

    fn format(&mut self, hwnd: u32) -> u32 {
        self.send(hwnd, CCM_GETUNICODEFORMAT, 0, 0)
    }

    fn subclass(&mut self, hwnd: u32) {
        let mut shared = self.ctx.shared.borrow_mut();
        let w = shared.gui.window_mut(hwnd).unwrap();
        self.subclassed_orig = core::mem::replace(&mut w.wndproc, SUBCLASS_PROC);
    }

    /// A control of `kind`, made by CreateWindowExW when `wide`, else A,
    /// as the probe's `control(wide, ...)` makes it.
    fn make(&mut self, kind: &str, parent: u32, wide: bool) -> u32 {
        let class = KINDS.iter().find(|k| k.0 == kind).unwrap().1;
        // LVS_REPORT | LVS_EDITLABELS; TBS_TOOLTIPS; TBSTYLE_TOOLTIPS;
        // CCS_NORESIZE | CCS_NOPARENTALIGN; CBS_DROPDOWN.
        let style = match kind {
            "list" => 0x201,
            "trackbar tips" => 0x100,
            "toolbar" => 0x10C,
            "toolbar plain" | "status" | "rebar" => 0xC,
            "comboex" => 0x2,
            _ => 0,
        };
        let params = user::CreateParams { class: class.into(), style: 0x5000_0000 | style, width: 200, height: 100, parent, menu: 7, wide, ..Default::default() };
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
            "toolbar" | "toolbar plain" => {
                // TBBUTTON: command 100, TBSTATE_ENABLED, no text.
                self.send(hwnd, 0x041E, if self.memory.ptr_size() == 8 { 32 } else { 20 }, 0);
                self.block(&[(0, false), (100, false), (4, false), (0, true), CALLBACK]);
                self.send(hwnd, 0x0414, 1, BLOCK);
            }
            "tab" => {
                // TCITEM: TCIF_TEXT.
                self.text("tab");
                self.block(&[(1, false), (0, false), (0, false), (u64::from(TEXT), true)]);
                self.send(hwnd, 0x1307, 0, BLOCK);
            }
            "status" => {
                self.block(&[(20, false), (u64::from(u32::MAX), false)]);
                self.send(hwnd, 0x0404, 2, BLOCK);
                self.text("a text too long for its part");
                self.send(hwnd, 0x0401, 0, TEXT);
                self.text("tip");
                self.send(hwnd, 0x0410, 0, TEXT);
            }
            "comboex" => {
                // COMBOBOXEXITEM: CBEIF_TEXT, iItem -1, LPSTR_TEXTCALLBACK.
                self.block(&[(1, false), (u64::MAX, true), CALLBACK]);
                self.send(hwnd, 0x0401, 0, BLOCK);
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
            let own = view.at(DI_SZTEXT);
            view.set(self, DI_TEXT, own);
        } else {
            let av = View::new(&self.memory, &DISPINFO_A, BLOCK);
            let own = av.at(DI_SZTEXT);
            av.set(self, DI_TEXT, own);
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
            "toolbar" | "toolbar plain" => {
                let tip = self.send(hwnd, 0x0423, 0, 0);
                self.heard.retain(|&c| c != -19);
                self.tip_asks(hwnd, tip, 100, TTN_GETDISPINFOW);
                self.tip_asks(hwnd, tip, 100, TTN_GETDISPINFOA);
            }
            "tab" => {
                let tip = self.send(hwnd, 0x132D, 0, 0);
                self.tip_asks(hwnd, tip, 0, TTN_GETDISPINFOW);
                self.tip_asks(hwnd, tip, 0, TTN_GETDISPINFOA);
            }
            "status" => {
                self.tip_asks(hwnd, 0, 0, TTN_GETDISPINFOW);
                self.tip_asks(hwnd, 0, 0, TTN_GETDISPINFOA);
            }
            "comboex" => {
                self.send(hwnd, 0x0149, 0, 0);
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
        "list" | "tree" | "header" | "comboex" => words.take(1).filter_map(|w| w.parse().ok()).collect(),
        // (The date picker's -756 or -743, DTN_FORMAT: Windows asks it as
        // it draws, OTW with the format set.) (-19: NM_TOOLTIPSCREATED.)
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
    let wide = parent.starts_with('W');
    let mut p = Program::new(ptr, v6, wide, number(heading, "answers "));
    let (kind, outer_name) = names.split_once(" in ").map_or((names, None), |(kind, outer)| (kind, Some(outer)));
    let outer = outer_name.map_or(PARENT, |outer| p.make(outer, PARENT, wide));
    p.asked.clear();
    let hwnd = p.make(kind, outer, wide);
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
            // A child's, the parent's or nobody's NF_QUERY: 2 (for the
            // controls that ask).
            if outer_name != Some("static") {
                for from in [0, PARENT, 0x9999] {
                    assert_eq!(p.send(hwnd, WM_NOTIFYFORMAT, from, NF_QUERY), 2, "{what}");
                }
            }
            if outer_name == Some("pager") {
                p.send(outer, 0x1401, 0, hwnd);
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
    assert_eq!(replay_all(|heading| !heading.contains(" in ")), 12 * 4);
}

/// In a rebar, pager, tab control, toolbar or status bar: the container
/// answers W and hands notifications on in the kind its own parent asked
/// for; a Static answers as DefWindowProc and passes nothing on (#2569).
#[test]
fn a_control_in_a_container_sends_what_the_containers_parent_asked_for() {
    assert_eq!(replay_all(|heading| heading.contains(" in ")), 6 * 6 * 4);
}

/// #2569: a subclass on a rebar, pager, tab control, toolbar or status
/// bar sees the child's W notifications, while the ANSI parent receives
/// the converted A notifications and its answers come back as UTF-16.
#[test]
fn subclassed_container_hears_unicode_while_ansi_parent_hears_converted_ansi() {
    for ptr in [4, 8] {
        for outer_kind in ["rebar", "pager", "tab", "toolbar plain", "status"] {
            let what = format!("ptr {ptr}, outer {outer_kind}");
            // 1. ListView: LVN_GETDISPINFOW (-177) -> A (-150) + text/image,
            // LVN_BEGINLABELEDITW (-175) -> A (-105), LVN_ODFINDITEMW (-179) -> A (-152).
            let mut p = Program::new(ptr, false, false, 1);
            let outer = p.make(outer_kind, PARENT, false);
            p.subclass(outer);
            let list = p.make("list", outer, false);
            p.fill("list", list);
            p.subclass_heard.clear();
            p.heard.clear();
            p.reply = Reply::Buffer(b"row-ansi".to_vec(), Some(3));
            // LVM_GETITEMTEXTA(0, item)
            p.block(&[(0, false), (0, false), (0, false), (0, false), (0, false), (u64::from(TEXT), true), (64, false)]);
            let len = p.send(list, 0x102D, 0, BLOCK);
            assert_eq!(len, 8, "{what}");
            assert_eq!(&crate::win32::read_cstr(&mut p, TEXT), b"row-ansi", "{what}");
            assert_eq!(p.subclass_heard, [-177], "{what}: subclass saw LVN_GETDISPINFOW");
            assert_eq!(p.heard, [-150], "{what}: parent saw LVN_GETDISPINFOA");

            // Pointer reply in LVN_GETDISPINFOA (parent redirects pszText).
            p.subclass_heard.clear();
            p.heard.clear();
            p.reply = Reply::Pointer(b"ptr-ansi".to_vec());
            p.block(&[(0, false), (0, false), (0, false), (0, false), (0, false), (u64::from(TEXT), true), (64, false)]);
            assert_eq!(p.send(list, 0x102D, 0, BLOCK), 8, "{what}");
            assert_eq!(&crate::win32::read_cstr(&mut p, TEXT), b"ptr-ansi", "{what}");

            // LVM_EDITLABELA(0): LVN_BEGINLABELEDITW (-175) -> A (-105) with item text.
            p.subclass_heard.clear();
            p.heard.clear();
            p.parent_details.clear();
            p.reply = Reply::None;
            let ctx = p.ctx.clone();
            user::set_focus(&ctx, &mut p, list);
            p.subclass_heard.clear();
            p.heard.clear();
            p.parent_details.clear();
            p.send(list, 0x1017, 0, 0);
            assert!(p.subclass_heard.contains(&-175), "{what}: {:?}", p.subclass_heard);
            assert!(p.heard.contains(&-105), "{what}: {:?}", p.heard);

            // Owner-data list: LVM_FINDITEMA -> LVN_ODFINDITEMW (-179) -> A (-152).
            let ctx = p.ctx.clone();
            let vlist = user::create_window(&ctx, &mut p, user::CreateParams { class: "SysListView32".into(), style: 0x5000_1001, width: 100, height: 60, parent: outer, menu: 8, ..Default::default() });
            p.send(vlist, 0x102F, 5, 0);
            p.subclass_heard.clear();
            p.heard.clear();
            p.parent_details.clear();
            p.text("needle");
            p.block(&[(2, false), (u64::from(TEXT), true)]);
            p.send(vlist, 0x100D, u32::MAX, BLOCK);
            assert_eq!(p.subclass_heard, [-179], "{what}");
            assert_eq!(p.heard, [-152], "{what}");
            assert_eq!(p.parent_details, ["find:needle"], "{what}");

            // 2. TreeView: TVN_GETDISPINFOW (-452) -> A (-403) + text.
            let mut p = Program::new(ptr, false, false, 1);
            let outer = p.make(outer_kind, PARENT, false);
            p.subclass(outer);
            let tree = p.make("tree", outer, false);
            p.fill("tree", tree);
            let root = p.send(tree, 0x110A, 0, 0);
            p.subclass_heard.clear();
            p.heard.clear();
            p.reply = Reply::Buffer(b"branch".to_vec(), Some(2));
            p.block(&[(1, false), (u64::from(root), true), (0, false), (0, false), (u64::from(TEXT), true), (64, false)]);
            assert_eq!(p.send(tree, 0x110C, 0, BLOCK), 1, "{what}");
            assert_eq!(&crate::win32::read_cstr(&mut p, TEXT), b"branch", "{what}");
            assert_eq!(p.subclass_heard, [-452], "{what}");
            assert_eq!(p.heard, [-403], "{what}");

            // 3. Header: HDN_GETDISPINFOW (-329) -> A (-309) + text.
            let mut p = Program::new(ptr, false, false, 1);
            let outer = p.make(outer_kind, PARENT, false);
            p.subclass(outer);
            let hdr = p.make("header", outer, false);
            p.fill("header", hdr);
            p.subclass_heard.clear();
            p.heard.clear();
            p.reply = Reply::Buffer(b"heading".to_vec(), None);
            p.block(&[(2, false), (0, false), (u64::from(TEXT), true), (0, true), (64, false)]);
            assert_eq!(p.send(hdr, 0x1203, 0, BLOCK), 1, "{what}");
            assert_eq!(&crate::win32::read_cstr(&mut p, TEXT), b"heading", "{what}");
            assert_eq!(p.subclass_heard, [-329], "{what}");
            assert_eq!(p.heard, [-309], "{what}");

            // 4. ComboBoxEx32: CBEN_GETDISPINFOW (-807) -> A (-800) + text,
            // and CBEN_ENDEDITW (-806) -> A (-805) with iWhy at ANSI offset.
            let mut p = Program::new(ptr, false, false, 1);
            let outer = p.make(outer_kind, PARENT, false);
            p.subclass(outer);
            let cbex = p.make("comboex", outer, false);
            p.fill("comboex", cbex);
            p.subclass_heard.clear();
            p.heard.clear();
            p.reply = Reply::Buffer(b"choice".to_vec(), None);
            assert_eq!(p.send(cbex, 0x0149, 0, 0), 6, "{what}");
            assert_eq!(p.subclass_heard, [-807], "{what}");
            assert_eq!(p.heard, [-800], "{what}");
            let edit = p.send(cbex, 0x0407, 0, 0);
            let ctx = p.ctx.clone();
            user::set_focus(&ctx, &mut p, cbex);
            p.text("typed");
            p.send(edit, 0x00C2, 0, TEXT);
            p.subclass_heard.clear();
            p.heard.clear();
            p.parent_details.clear();
            p.send(edit, 0x0100, 0x0D, 1);
            assert!(p.subclass_heard.contains(&-806), "{what}: {:?}", p.subclass_heard);
            assert!(p.heard.contains(&-805), "{what}: {:?}", p.heard);
            assert_eq!(p.parent_details, ["endeditA:-1:-1:2:typed"], "{what}");

            // 5. DateTimePicker: DTN_FORMATQUERYW (-742) -> A (-755) & DTN_FORMATW (-743) -> A (-756).
            let mut p = Program::new(ptr, false, false, 1);
            let outer = p.make(outer_kind, PARENT, false);
            p.subclass(outer);
            let dt = p.make("date", outer, false);
            p.subclass_heard.clear();
            p.heard.clear();
            p.parent_details.clear();
            p.reply = Reply::Buffer(b"custom-day".to_vec(), None);
            p.text("XX yyyy");
            p.send(dt, 0x1005, 0, TEXT);
            assert_eq!(p.subclass_heard, [-742, -743], "{what}");
            assert_eq!(p.heard, [-755, -756], "{what}");
            assert_eq!(p.parent_details, ["dtq:XX", "dtf:XX"], "{what}");

            // 6. Toolbar: TBN_GETINFOTIPW (-719) -> A (-718) brings tip text back.
            let mut p = Program::new(ptr, false, false, 1);
            let outer = p.make(outer_kind, PARENT, false);
            p.subclass(outer);
            let tb = p.make("toolbar", outer, false);
            p.fill("toolbar", tb);
            let tip = p.send(tb, 0x0423, 0, 0);
            p.subclass_heard.clear();
            p.heard.clear();
            p.reply = Reply::Buffer(b"btn-tip".to_vec(), None);
            p.tip_asks(tb, tip, 100, TTN_GETDISPINFOW);
            assert_eq!(p.subclass_heard, [-719], "{what}");
            assert_eq!(p.heard, [-718], "{what}");
            let wv = View::new(&p.memory, &DISPINFO_W, BLOCK);
            let text_va = wv.get(&mut p, DI_TEXT);
            let got = unicode::read_wstr_at(&mut p, text_va);
            assert_eq!(String::from_utf16_lossy(&got), "btn-tip", "{what}");
        }
    }
}

/// #2569: a tab control passes TTN_GETDISPINFOW on as A or W by its
/// format, converting ANSI text (szText, pointer or resource ID) back to
/// UTF-16, and passes TTN_GETDISPINFOA on as A.
#[test]
fn a_tab_control_forwards_ttn_getdispinfo_in_its_parents_format() {
    for ptr in [4, 8] {
        // ANSI format: TTN_GETDISPINFOW -> TTN_GETDISPINFOA, szText converted back.
        let mut p = Program::new(ptr, false, false, 1);
        let tab = p.make("tab", PARENT, false);
        p.heard.clear();
        p.reply = Reply::Buffer(b"tab-tip".to_vec(), None);
        p.tip_asks(tab, 0x9999, 2, TTN_GETDISPINFOW);
        assert_eq!(p.heard, [-520]);
        let wv = View::new(&p.memory, &DISPINFO_W, BLOCK);
        let text_va = wv.get(&mut p, DI_TEXT);
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr_at(&mut p, text_va)), "tab-tip");

        // ANSI format: pointer reply (> 80 chars too) and resource ID reply.
        let long = vec![b'x'; 120];
        p.heard.clear();
        p.reply = Reply::Pointer(long.clone());
        p.tip_asks(tab, 0x9999, 2, TTN_GETDISPINFOW);
        let wv = View::new(&p.memory, &DISPINFO_W, BLOCK);
        let text_va = wv.get(&mut p, DI_TEXT);
        assert_eq!(unicode::read_wstr_at(&mut p, text_va).len(), 120);

        p.heard.clear();
        p.reply = Reply::Resource { id: 42, hinst: 0x40_0000, lparam: 0x1234 };
        p.tip_asks(tab, 0x9999, 2, TTN_GETDISPINFOW);
        let wv = View::new(&p.memory, &DISPINFO_W, BLOCK);
        assert_eq!(wv.get(&mut p, DI_TEXT), 42);
        assert_eq!(wv.get(&mut p, DI_HINST), 0x40_0000);
        assert_eq!(wv.get(&mut p, DI_LPARAM), 0x1234);
        assert_eq!(wv.get32(&mut p, DI_FLAGS), 0x8000);

        // Unicode format: TTN_GETDISPINFOW stays -530, TTN_GETDISPINFOA stays -520.
        p.send(tab, CCM_SETUNICODEFORMAT, 1, 0);
        p.heard.clear();
        p.reply = Reply::Buffer(b"wide-tip".to_vec(), None);
        p.tip_asks(tab, 0x9999, 2, TTN_GETDISPINFOW);
        let wv = View::new(&p.memory, &DISPINFO_W, BLOCK);
        let text_va = wv.get(&mut p, DI_TEXT);
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr_at(&mut p, text_va)), "wide-tip");
        p.reply = Reply::None;
        p.tip_asks(tab, 0x9999, 2, TTN_GETDISPINFOA);
        assert_eq!(p.heard, [-530, -520]);
    }
}

/// #2569: SysPager registers its class, keeps PGM_* settings and passes
/// child notifications on.
#[test]
fn sys_pager_registers_its_class_and_handles_its_messages() {
    for ptr in [4, 8] {
        let mut p = Program::new(ptr, false, false, 1);
        let pager = p.make("pager", PARENT, false);
        // RegisterClassNameW("SysPager") == 1.
        let name: Vec<u16> = "SysPager".encode_utf16().collect();
        unicode::write_wide(&mut p, TEXT, &name, true);
        let ctx = p.ctx.clone();
        assert_eq!(crate::win32::helpers::call(&ctx, &mut p, "COMCTL32.dll", &crate::kernel::pe::ImportName::ByName("RegisterClassNameW".into()), &[u64::from(TEXT)]).unwrap().value, 1);

        // PGM_GETBUTTONSIZE (default 12), PGM_SETBUTTONSIZE -> old.
        assert_eq!(p.send(pager, 0x140B, 0, 0), 12);
        assert_eq!(p.send(pager, 0x140A, 0, 18), 12);
        assert_eq!(p.send(pager, 0x140B, 0, 0), 18);

        // PGM_GETBORDER / PGM_SETBORDER -> old.
        assert_eq!(p.send(pager, 0x1407, 0, 0), 0);
        assert_eq!(p.send(pager, 0x1406, 0, 4), 0);
        assert_eq!(p.send(pager, 0x1407, 0, 0), 4);

        // PGM_GETPOS / PGM_SETPOS.
        assert_eq!(p.send(pager, 0x1409, 0, 0), 0);
        p.send(pager, 0x1408, 0, 25);
        assert_eq!(p.send(pager, 0x1409, 0, 0), 25);

        // PGM_SETBKCOLOR / PGM_GETBKCOLOR.
        p.send(pager, 0x1404, 0, 0x0011_2233);
        assert_eq!(p.send(pager, 0x1405, 0, 0), 0x0011_2233);

        // PGM_SETCHILD, PGM_RECALCSIZE, PGM_FORWARDMOUSE, PGM_GETBUTTONSTATE.
        let child = p.make("static", pager, false);
        assert_eq!(p.send(pager, 0x1401, 0, child), 0);
        assert_eq!(p.send(pager, 0x1402, 0, 0), 0);
        assert_eq!(p.send(pager, 0x1403, 1, 0), 0);
        assert_eq!(p.send(pager, 0x140C, 0, 0), 0);
    }
}
