//! What the trackbar's tests share: a parent that records what it is sent, Windows' kept output and how its lines are read.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

/// What Windows Server 2025's comctl32 5 answered
/// (scripts/windows-oracle/trackbar916.c, run 50483337421).
pub(super) const ORACLE: &str = include_str!("../testdata/trackbar916-windows.txt");
pub(super) const ORACLE_V6: &str = include_str!("../testdata/trackbar916v6-windows.txt");

const PARENT_PROC: u32 = 0x40_9000;
pub(super) const PARENT: u32 = 0x100;
const PROCS: [(u32, &str); 3] = [(0x7000_0300, "OTW_TrackbarProc"), (0x7000_0304, "OTW_TooltipProc"), (0x7000_0308, "OTW_StaticProc")];
pub(super) const BUF: u32 = 0x5_0000;

/// The memory of a program whose window (`PARENT`) holds the
/// trackbar: its procedure writes what it is sent down as the probe
/// does.
pub(super) struct Parent {
    pub(super) memory: Sparse,
    pub(super) ctx: ApiContext,
    pub(super) log: Vec<String>,
    /// NM_CUSTOMDRAW's answer at CDDS_PREPAINT, and the items whose
    /// CDDS_ITEMPREPAINT is answered CDRF_SKIPDEFAULT.
    pub(super) draw: u32,
    pub(super) skip: Vec<u32>,
    /// TRBN_THUMBPOSCHANGING's answer.
    pub(super) refuse: bool,
    /// NM_CUSTOMDRAW written down (as the probe's `draw_log`).
    pub(super) draws: bool,
    /// The text a parent writes in TTN_GETDISPINFOW (#982).
    pub(super) own_text: Option<&'static str>,
    /// What the parent is sent while painting written down as
    /// `track1004.c` writes it (#1004).
    pub(super) messages: bool,
    /// WM_PRINTCLIENT painted as `track1004.c`'s parent paints it:
    /// blue left of x 110 of its client area, yellow right of it.
    pub(super) own_background: bool,
    /// The answer to its tooltip's NM_CUSTOMDRAW.
    pub(super) tip_answer: u32,
}

impl Parent {
    pub(super) fn take(&mut self) -> Vec<String> {
        core::mem::take(&mut self.log)
    }
}

impl GuestMemory for Parent {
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
        let (msg, wparam, lparam) = (args[1], args[2], args[3]);
        let ctx = self.ctx.clone();
        if self.messages && matches!(msg, WM_CTLCOLORSTATIC | 0x0014 | WM_PRINTCLIENT) {
            let name = match msg {
                WM_CTLCOLORSTATIC => "WM_CTLCOLORSTATIC",
                0x0014 => "WM_ERASEBKGND",
                _ => "WM_PRINTCLIENT",
            };
            let org = ctx.shared.borrow().gdi.dcs.get(&wparam).map(|dc| dc.attrs.viewport_org).unwrap();
            let lparam = match msg {
                WM_PRINTCLIENT => format!("{lparam:x}"),
                _ if is_trackbar(&ctx, lparam) => "the trackbar".into(),
                _ => format!("{lparam}"),
            };
            // (Windows passes a DC of its own bitmap; OTW the DC it
            // paints on, the given one too.)
            self.log.push(format!("the parent: {name}, wParam a DC (viewport origin {},{}), lParam {lparam}", org.0, org.1));
        }
        if msg == WM_PRINTCLIENT && self.own_background {
            crate::win32::gdi::with_dc(&ctx, self, wparam, |target, dctx| {
                for (r, colour) in [(dctx.rect(0, 0, 110, 400), 0x0000FF), (dctx.rect(110, 0, 500, 400), 0xFFFF00)] {
                    target.fill_rect(r, &crate::win32::gfx::Fill::Solid(colour), crate::win32::gfx::R2_COPYPEN, (0, 0), dctx.mono);
                }
            });
            return Some(0);
        }
        match msg {
            WM_HSCROLL | WM_VSCROLL => {
                let from = if is_trackbar(&ctx, lparam) { "it".to_string() } else { format!("{lparam:x}") };
                let pos = with_trackbar(&ctx, lparam, |t| t.pos);
                self.log.push(format!("{} code {} pos {} from {from}, TBM_GETPOS {pos}", if msg == WM_HSCROLL { "WM_HSCROLL" } else { "WM_VSCROLL" }, wparam & 0xFFFF, wparam >> 16));
                Some(0)
            }
            WM_NOTIFY => {
                let header = View::new(&self.memory, &NMHDR, lparam);
                let (from, code) = (header.get32(self, 0), header.get32(self, 2));
                if !is_trackbar(&ctx, from) {
                    // Its tooltip's, passed on by the trackbar (#982).
                    use crate::win32::tooltips::{DISPINFO_W, DI_SZTEXT, DI_TEXT, TTN_GETDISPINFOW};
                    if ctx.shared.borrow().gui.window(from).is_some_and(|w| w.class == "tooltips_class32") {
                        let by = if is_trackbar(&ctx, wparam) { "the trackbar" } else { "another" };
                        let mut line = format!("WM_NOTIFY {} from the tooltip, wParam {by}", code as i32);
                        if code == TTN_GETDISPINFOW {
                            let view = View::new(&self.memory, &DISPINFO_W, lparam);
                            let (text, sz) = (view.get32(self, DI_TEXT), view.at(DI_SZTEXT));
                            let units: Vec<u16> = self.memory.read_bytes(sz, 160).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
                            line += &format!(", lpszText {} \"{}\"", if text == sz { "szText" } else { "another" }, String::from_utf16_lossy(&units));
                            if let Some(own) = self.own_text {
                                let bytes: Vec<u8> = own.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                                self.memory.write_bytes(sz, &bytes);
                            }
                        }
                        self.log.push(line);
                        if code == crate::win32::header::NM_CUSTOMDRAW {
                            return Some(self.tip_answer);
                        }
                    }
                    return Some(0);
                }
                match code {
                    NM_RELEASEDCAPTURE => {
                        self.log.push("NM_RELEASEDCAPTURE".into());
                        Some(0)
                    }
                    TRBN_THUMBPOSCHANGING => {
                        let view = View::new(&self.memory, &NMTRBTHUMBPOSCHANGING, lparam);
                        let pos = with_trackbar(&ctx, from, |t| t.pos);
                        let (to, reason) = (view.get32(self, 4) as i32, view.get32(self, 5));
                        self.log.push(format!("TRBN_THUMBPOSCHANGING pos {to} reason {reason}, TBM_GETPOS {pos}{}", if self.refuse { " (refused)" } else { "" }));
                        Some(u32::from(self.refuse))
                    }
                    crate::win32::header::NM_CUSTOMDRAW => {
                        use crate::win32::header::{NMCD_ITEM, NMCD_RECT, NMCD_STAGE, NMCD_STATE, NMCUSTOMDRAW};
                        let view = View::new(&self.memory, &NMCUSTOMDRAW, lparam);
                        let stage = view.get32(self, NMCD_STAGE);
                        let item = view.get32(self, NMCD_ITEM);
                        let r = crate::win32::gdi::read_rect(self, view.at(NMCD_RECT)).unwrap();
                        let name = match stage {
                            CDDS_PREPAINT => "PREPAINT",
                            CDDS_POSTPAINT => "POSTPAINT",
                            CDDS_ITEMPREPAINT => "ITEMPREPAINT",
                            _ => "?",
                        };
                        let state = view.get32(self, NMCD_STATE);
                        if self.draws {
                            self.log.push(format!("NM_CUSTOMDRAW {name} item {item} rc {} {} {} {} state {state:x}", r.left, r.top, r.right, r.bottom));
                        }
                        if self.messages {
                            self.log.push(format!("the parent: NM_CUSTOMDRAW {name} item {item} hdc a DC"));
                        }
                        Some(match stage {
                            CDDS_PREPAINT => self.draw,
                            CDDS_ITEMPREPAINT if self.skip.contains(&item) => CDRF_SKIPDEFAULT,
                            _ => 0,
                        })
                    }
                    other => panic!("a notification {}", other as i32),
                }
            }
            // WM_NOTIFYFORMAT: NFR_UNICODE, as the probes' parents.
            0x0055 => Some(2),
            _ => Some(0),
        }
    }
}

pub(super) fn program(themed: bool) -> (ApiContext, Parent) {
    let ctx = ApiContext {
        builtin: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        procs: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        ..ApiContext::default()
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, width: 400, height: 300, visible: true, class: "Program".into(), wide_created: true, ..Default::default() });
        shared.gui.active_hwnd = PARENT;
        shared.uxtheme.themed = themed;
    }
    let parent = Parent { memory: Sparse::new(4), ctx: ctx.clone(), log: Vec::new(), draw: 0, skip: Vec::new(), refuse: false, draws: false, own_text: None, messages: false, own_background: false, tip_answer: 0 };
    (ctx, parent)
}

pub(super) fn track_at(ctx: &ApiContext, m: &mut Parent, ex_style: u32, style: u32, at: (i32, i32), size: (i32, i32)) -> u32 {
    let params = user::CreateParams { ex_style, class: "msctls_trackbar32".into(), style: 0x5000_0000 | style, parent: PARENT, x: at.0, y: at.1, width: size.0, height: size.1, menu: 7, ..Default::default() };
    let hwnd = user::create_window(ctx, m, params);
    assert_ne!(hwnd, 0, "the class is registered");
    hwnd
}

/// A program with one trackbar at (10, 10).
pub(super) fn track(ex_style: u32, style: u32, size: (i32, i32)) -> (ApiContext, Parent, u32) {
    track_in(false, ex_style, style, size)
}

/// The same in a program with comctl32 version 6 (`themed`) or 5.
pub(super) fn track_in(themed: bool, ex_style: u32, style: u32, size: (i32, i32)) -> (ApiContext, Parent, u32) {
    let (ctx, mut m) = program(themed);
    let hwnd = track_at(&ctx, &mut m, ex_style, style, (10, 10), size);
    (ctx, m, hwnd)
}

pub(super) fn send(ctx: &ApiContext, m: &mut Parent, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> i32 {
    user::send(ctx, m, hwnd, msg, wparam, lparam) as i32
}

pub(super) fn at(x: i32, y: i32) -> u32 {
    (x as u32 & 0xFFFF) | (y as u32 & 0xFFFF) << 16
}

/// A point along and across as the control's client area has it.
pub(super) fn along(style: u32, a: i32, c: i32) -> u32 {
    if style & TBS_VERT != 0 {
        at(c, a)
    } else {
        at(a, c)
    }
}

pub(super) fn rect_of(ctx: &ApiContext, m: &mut Parent, hwnd: u32, msg: u32) -> Rect {
    send(ctx, m, hwnd, msg, 0, BUF);
    crate::win32::gdi::read_rect(m, BUF).unwrap()
}

/// The state as the probe prints it: "pos P range A..B page P line L
/// sel S..E thumb l t r b channel l t r b len N tics N: v@x ...
/// ptics: v ...".
pub(super) fn state(ctx: &ApiContext, m: &mut Parent, hwnd: u32) -> String {
    let thumb = rect_of(ctx, m, hwnd, TBM_GETTHUMBRECT);
    let channel = rect_of(ctx, m, hwnd, TBM_GETCHANNELRECT);
    let get = |m: &mut Parent, msg: u32, wparam: u32| send(ctx, m, hwnd, msg, wparam, 0);
    let n = get(m, TBM_GETNUMTICS, 0);
    let mut text = format!(
        "pos {} range {}..{} page {} line {} sel {}..{} thumb {} {} {} {} channel {} {} {} {} len {} tics {n}:",
        get(m, TBM_GETPOS, 0),
        get(m, TBM_GETRANGEMIN, 0),
        get(m, TBM_GETRANGEMAX, 0),
        get(m, TBM_GETPAGESIZE, 0),
        get(m, TBM_GETLINESIZE, 0),
        get(m, TBM_GETSELSTART, 0),
        get(m, TBM_GETSELEND, 0),
        thumb.left,
        thumb.top,
        thumb.right,
        thumb.bottom,
        channel.left,
        channel.top,
        channel.right,
        channel.bottom,
        get(m, TBM_GETTHUMBLENGTH, 0),
    );
    for i in 0..(n - 1).clamp(0, 12) {
        text += &format!(" {}@{}", get(m, TBM_GETTIC, i as u32), get(m, TBM_GETTICPOS, i as u32));
    }
    text += " ptics:";
    let ptics = get(m, TBM_GETPTICS, 0) as u32;
    if ptics == 0 {
        text += " none";
    } else {
        for i in 0..(n - 2).clamp(0, 12) {
            text += &format!(" {}", m.read_u32(ptics + 4 * i as u32).unwrap() as i32);
        }
    }
    text
}

/// The lines of the probe's section `name` (up to the next section).
pub(super) fn section(name: &str) -> Vec<&'static str> {
    section_of(ORACLE, name)
}

/// The same of the probe's output `text`.
pub(super) fn section_of(text: &'static str, name: &str) -> Vec<&'static str> {
    text.lines().skip_while(|l| !(l.starts_with(name) && !l.starts_with(' '))).skip(1).take_while(|l| l.starts_with(' ') || l.is_empty()).collect()
}

pub(super) fn hex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).unwrap()
}

pub(super) fn number(text: &str) -> i32 {
    text.parse().unwrap_or_else(|_| panic!("a number: {text:?}"))
}

/// "… style S … size W H …": the fields after the words.
pub(super) fn after<'a>(line: &'a str, word: &str) -> Vec<&'a str> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let at = words.iter().position(|w| *w == word).unwrap_or_else(|| panic!("{word} in {line}"));
    words[at + 1..].iter().map(|w| w.trim_end_matches([':', ';', ','])).collect()
}

pub(super) fn message(name: &str) -> u32 {
    match name {
        "TBM_GETPOS" => TBM_GETPOS,
        "TBM_GETRANGEMIN" => TBM_GETRANGEMIN,
        "TBM_GETRANGEMAX" => TBM_GETRANGEMAX,
        "TBM_GETTIC" => TBM_GETTIC,
        "TBM_SETTIC" => TBM_SETTIC,
        "TBM_SETPOS" => TBM_SETPOS,
        "TBM_SETRANGE" => TBM_SETRANGE,
        "TBM_SETRANGEMIN" => TBM_SETRANGEMIN,
        "TBM_SETRANGEMAX" => TBM_SETRANGEMAX,
        "TBM_CLEARTICS" => TBM_CLEARTICS,
        "TBM_SETSEL" => TBM_SETSEL,
        "TBM_SETSELSTART" => TBM_SETSELSTART,
        "TBM_SETSELEND" => TBM_SETSELEND,
        "TBM_GETTICPOS" => TBM_GETTICPOS,
        "TBM_GETNUMTICS" => TBM_GETNUMTICS,
        "TBM_GETSELSTART" => TBM_GETSELSTART,
        "TBM_GETSELEND" => TBM_GETSELEND,
        "TBM_CLEARSEL" => TBM_CLEARSEL,
        "TBM_SETTICFREQ" => TBM_SETTICFREQ,
        "TBM_SETPAGESIZE" => TBM_SETPAGESIZE,
        "TBM_GETPAGESIZE" => TBM_GETPAGESIZE,
        "TBM_SETLINESIZE" => TBM_SETLINESIZE,
        "TBM_GETLINESIZE" => TBM_GETLINESIZE,
        "TBM_SETTHUMBLENGTH" => TBM_SETTHUMBLENGTH,
        "TBM_GETTHUMBLENGTH" => TBM_GETTHUMBLENGTH,
        "TBM_SETTIPSIDE" => TBM_SETTIPSIDE,
        "TBM_GETBUDDY" => TBM_GETBUDDY,
        "TBM_SETUNICODEFORMAT" => TBM_SETUNICODEFORMAT,
        "TBM_GETUNICODEFORMAT" => TBM_GETUNICODEFORMAT,
        "WM_GETDLGCODE" => 0x0087,
        "WM_GETFONT" => 0x0031,
        "WM_GETTEXTLENGTH" => 0x000E,
        other => panic!("a message {other}"),
    }
}

/// What `track982.c` printed (#982), comctl32 version 5 and 6
/// (Windows Server 2025, run 50504414120).
pub(super) const ORACLE_982: &str = include_str!("../testdata/track982-windows.txt");
pub(super) const ORACLE_982_V6: &str = include_str!("../testdata/track982v6-windows.txt");

pub(super) const ORACLE_1004: &str = include_str!("../testdata/track1004-windows.txt");
pub(super) const ORACLE_1004_V6: &str = include_str!("../testdata/track1004v6-windows.txt");
