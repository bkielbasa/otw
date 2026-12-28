//! What the tooltip tests share: a program whose window records its notifications, and tools made and asked for.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

pub(super) const PARENT: u32 = 0x100;
pub(super) const PARENT_PROC: u32 = 0x40_9000;
pub(super) const PROCS: [(u32, &str); 5] = [
    (0x7000_0400, "OTW_TooltipProc"),
    (0x7000_0404, "OTW_TooltipSubclassProc"),
    (0x7000_0408, "OTW_SubclassProc"),
    (0x7000_040C, "OTW_ToolbarProc"),
    (0x7000_0410, "OTW_StatusProc"),
];

/// A program whose window (`PARENT`, its client at the screen's
/// (100, 100)) records the notifications it is sent: (window, code,
/// idFrom); answers WM_NOTIFYFORMAT with `format` and TTN_GETDISPINFO
/// with `reply` (and `reply_flags`), TBN_GETINFOTIP with `info_tip`.
pub(super) struct Program {
    memory: Sparse,
    pub(super) seen: Vec<(u32, u32, u32)>,
    pub(super) format: u32,
    pub(super) reply: Option<String>,
    pub(super) reply_flags: u32,
    pub(super) info_tip: Option<String>,
    /// #1013: NM_CUSTOMDRAW, as `draw1013.c` prints it (not in
    /// `seen`); the answers while measuring and drawing, and what
    /// to put in the DC: a font (for CDRF_NEWFONT), red (with
    /// CDRF_NEWFONT, or always).
    pub(super) drawn: Vec<String>,
    pub(super) draw_answers: (u32, u32),
    pub(super) put_font: Option<u32>,
    pub(super) put_red: bool,
    pub(super) red_always: bool,
    pub(super) ctx: Option<ApiContext>,
    /// #1211: the reply put in a string of the program's own (at
    /// `OWN_REPLY`, "W" or "A" after it as asked), lpszText pointed at
    /// it, as `tip1211.c`'s parent does.
    pub(super) reply_own: Option<String>,
    /// #1296: `reply_own` to TTN_GETDISPINFOW alone, as `tip1280.c`'s
    /// parent.
    pub(super) reply_wide_only: bool,
    /// #1211: the notifications as `tip1211.c`'s parent prints them.
    pub(super) log: String,
    /// #1229: how many times WM_NOTIFYFORMAT was asked.
    pub(super) format_asked: u32,
}

/// UTF-16 in quotes as `tip1211.c` prints it: ASCII as is, the rest
/// `\uXXXX`.
pub(super) fn quoted(units: &[u16]) -> String {
    let mut out = String::from("\"");
    for &unit in units.iter().take_while(|&&u| u != 0) {
        if unit < 0x80 {
            out.push(unit as u8 as char);
        } else {
            out.push_str(&format!("\\u{unit:04x}"));
        }
    }
    out.push('"');
    out
}

/// Where the program keeps its own reply (`reply_own`).
pub(super) const OWN_REPLY: u32 = 0x2_F000;

impl Program {
    pub(super) fn new(ptr_size: u32) -> Self {
        Self { memory: Sparse::new(ptr_size), seen: Vec::new(), format: 0, reply: None, reply_flags: 0, info_tip: None, drawn: Vec::new(), draw_answers: (0, 0), put_font: None, put_red: false, red_always: false, ctx: None, reply_own: None, reply_wide_only: false, log: String::new(), format_asked: 0 }
    }

    /// A notification written down as `tip1211.c`'s parent prints it.
    fn log_notification(&mut self, code: u32, id: u32, lparam: u32) {
        let quoted = |units: Vec<u16>| quoted(&units);
        let entry = match code {
            NM_TOOLTIPSCREATED => " NM_TOOLTIPSCREATED".to_string(),
            TBN_GETINFOTIPA | TBN_GETINFOTIPW => {
                let d = View::new(&self.memory, &GETINFOTIP, lparam);
                let (at, cch, item) = (d.get32(self, 3), d.get32(self, 4), d.get32(self, 5));
                let wide = code == TBN_GETINFOTIPW;
                let text = if at == 0 { Vec::new() } else { crate::win32::nt6::read_text(self, at, wide).encode_utf16().collect() };
                format!(" TBN_GETINFOTIP{}({item}, {cch}, {})", if wide { "W" } else { "A" }, quoted(text))
            }
            TTN_GETDISPINFOW | TTN_GETDISPINFOA => {
                let wide = code == TTN_GETDISPINFOW;
                let d = View::new(&self.memory, if wide { &DISPINFO_W } else { &DISPINFO_A }, lparam);
                let (raw, flags, sz) = (d.get32(self, DI_TEXT), d.get32(self, DI_FLAGS), d.at(DI_SZTEXT));
                let text = if raw < 0x10000 || raw == u32::MAX { Vec::new() } else { crate::win32::nt6::read_text(self, raw, wide).encode_utf16().collect() };
                if wide {
                    let kind = match raw {
                        0 => "null",
                        u32::MAX => "callback",
                        r if r < 0x10000 => "id",
                        r if r == sz => "szText",
                        _ => "other",
                    };
                    format!(" TTN_GETDISPINFOW({id}, {kind}, flags {flags:x}, {})", quoted(text))
                } else {
                    format!(" TTN_GETDISPINFOA({id}, flags {flags:x}, {})", quoted(text))
                }
            }
            other => format!(" notify {}", other as i32),
        };
        self.log += &entry;
    }

    /// NM_CUSTOMDRAW from a tip, written down and answered (#1013).
    fn custom_draw(&mut self, hwnd: u32, lparam: u32) -> u32 {
        use crate::win32::header::{NMCD_HDC, NMCD_ITEM, NMCD_LPARAM, NMCD_RECT, NMCD_STAGE, NMCD_STATE};
        let view = View::new(&self.memory, &NMTTCUSTOMDRAW, lparam);
        let (stage, hdc, flags) = (view.get32(self, NMCD_STAGE), view.get32(self, NMCD_HDC), view.get32(self, NMTT_DRAWFLAGS));
        let r = crate::win32::gdi::read_rect(self, view.at(NMCD_RECT)).unwrap();
        let id = view.get32(self, 1);
        let answer = if stage != CDDS_PREPAINT { 0 } else if flags & DT_CALCRECT != 0 { self.draw_answers.0 } else { self.draw_answers.1 };
        if answer & CDRF_NEWFONT != 0 || (stage == CDDS_PREPAINT && self.red_always) {
            if let Some(ctx) = &self.ctx {
                if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                    if let (Some(font), false) = (self.put_font, self.red_always) {
                        dc.attrs.font = font;
                    }
                    if self.put_red || self.red_always {
                        dc.attrs.text_color = 0xFF;
                    }
                }
            }
        }
        let who = if hwnd == PARENT { "the parent" } else { "the child" };
        let id = if id == 0x180 { "the child".to_string() } else { id.to_string() };
        let stage = if stage == CDDS_PREPAINT { "PREPAINT" } else { "POSTPAINT" };
        let (item, state, param) = (view.get32(self, NMCD_ITEM), view.get32(self, NMCD_STATE), view.get32(self, NMCD_LPARAM));
        self.drawn.push(format!("{who}: NM_CUSTOMDRAW from the tooltip id {id} {stage} rc {} {} {} {} hdc {} item {item} state {} lParam {param} uDrawFlags {flags:#x} -> {answer:#x}", r.left, r.top, r.right, r.bottom, if hdc != 0 { "set" } else { "0" }, if state == 0 { "0".to_string() } else { format!("{state:#x}") }));
        answer
    }

    pub(super) fn codes(&self) -> Vec<u32> {
        self.seen.iter().map(|s| s.1).collect()
    }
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
        let (hwnd, msg, lparam) = (args[0], args[1], args[3]);
        if msg == WM_NOTIFYFORMAT {
            self.format_asked += 1;
            // (`format` 0: a toolbar or status bar is answered as
            // DefWindowProc does, a tooltip nothing.)
            if self.format == 0 {
                let ctx = self.ctx.clone().unwrap();
                let tip = ctx.shared.borrow().gui.window(args[2]).is_some_and(|w| w.class == "tooltips_class32");
                return Some(if tip { 0 } else { crate::win32::controls::default_answer(&ctx, hwnd) });
            }
            return Some(self.format);
        }
        if msg != WM_NOTIFY {
            return Some(0);
        }
        let view = View::new(&self.memory, &crate::win32::x64::NMHDR, lparam);
        let (code, id) = (view.get32(self, 2), view.get32(self, 1));
        if code == crate::win32::header::NM_CUSTOMDRAW {
            return Some(self.custom_draw(hwnd, lparam));
        }
        self.seen.push((hwnd, code, id));
        self.log_notification(code, id, lparam);
        if !matches!(code, TTN_GETDISPINFOA | TTN_GETDISPINFOW) {
            self.drawn.push(format!("{}: WM_NOTIFY {} from the tooltip", if hwnd == PARENT { "the parent" } else { "the child" }, code as i32));
        }
        match code {
            TTN_GETDISPINFOA | TTN_GETDISPINFOW => {
                let wide = code == TTN_GETDISPINFOW;
                if self.reply_wide_only && !wide {
                } else if let Some(text) = self.reply_own.clone() {
                    let at = OWN_REPLY + if wide { 0 } else { 0x200 };
                    crate::win32::nt6::write_text(self, at, &format!("{text}{}", if wide { "W" } else { "A" }), wide);
                    View::new(&self.memory, if wide { &DISPINFO_W } else { &DISPINFO_A }, lparam).set(self, DI_TEXT, at);
                } else if let Some(text) = self.reply.clone() {
                    let d = View::new(&self.memory, if wide { &DISPINFO_W } else { &DISPINFO_A }, lparam);
                    let at = d.get32(self, DI_TEXT);
                    crate::win32::nt6::write_text(self, at, &text, wide);
                    let flags = d.get32(self, DI_FLAGS);
                    let extra = self.reply_flags;
                    d.set(self, DI_FLAGS, flags | extra);
                }
            }
            TBN_GETINFOTIPA | TBN_GETINFOTIPW => {
                if let Some(text) = self.info_tip.clone() {
                    let d = View::new(&self.memory, &GETINFOTIP, lparam);
                    let at = d.get32(self, 3);
                    crate::win32::nt6::write_text(self, at, &text, code == TBN_GETINFOTIPW);
                }
            }
            _ => {}
        }
        Some(0)
    }
}

/// A context whose OTW procedures are reachable, the program's
/// top-level window active, its procedure W when `wide`.
pub(super) fn program(ptr_size: u32, wide: bool) -> (ApiContext, Program) {
    let ctx = ApiContext {
        builtin: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        procs: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        ..ApiContext::default()
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = ptr_size == 8;
        shared.gui.screen = (1024, 768);
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, x: 100, y: 100, width: 400, height: 300, visible: true, class: "Program".into(), wide_created: wide, ..Default::default() });
        shared.gui.active_hwnd = PARENT;
        if wide {
            shared.gui.unicode_procs.insert(PARENT_PROC);
        }
    }
    let p = Program { ctx: Some(ctx.clone()), ..Program::new(ptr_size) };
    (ctx, p)
}

pub(super) fn create_tip(ctx: &ApiContext, p: &mut Program, style: u32) -> u32 {
    let params = user::CreateParams { class: "tooltips_class32".into(), style: WS_POPUP | style, parent: PARENT, ..Default::default() };
    let tip = user::create_window(ctx, p, params);
    assert_ne!(tip, 0);
    tip
}

pub(super) const TI: u32 = 0x2_0000;
pub(super) const BUF: u32 = 0x2_1000;
pub(super) const TEXT: u32 = 0x2_2000;

/// A TTTOOLINFO at `TI` of `size` bytes (0: TTTOOLINFO_V2_SIZE, the
/// largest version 5 takes as well as 6, #1292).
#[allow(clippy::too_many_arguments)]
pub(super) fn info(p: &mut Program, size: u32, flags: u32, hwnd: u32, id: u64, rect: Rect, text: u64, lparam: u32) {
    let x64 = p.ptr_size() == 8;
    let _ = p.write_bytes(TI, &[0u8; 80]);
    let view = View::new(p, &TOOLINFO, TI);
    view.set(p, TI_SIZE, if size == 0 { v2_size(x64) } else { size });
    view.set(p, TI_FLAGS, flags);
    view.set(p, TI_HWND, hwnd);
    view.set_wide(p, TI_ID, id);
    let _ = crate::win32::gdi::write_rect(p, view.at(TI_RECT), rect);
    view.set_wide(p, TI_TEXT, text);
    view.set(p, TI_LPARAM, lparam);
    view.set_wide(p, TI_RESERVED, 0xDEAD_BEEF);
}

pub(super) fn text_at(p: &mut Program, va: u32, text: &str, wide: bool) -> u64 {
    crate::win32::nt6::write_text(p, va, text, wide);
    u64::from(va)
}

pub(super) fn send(ctx: &ApiContext, p: &mut Program, tip: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    user::send(ctx, p, tip, msg, wparam, lparam)
}

/// TTM_GETTEXTA/W of tool (hwnd, id) into `BUF`.
pub(super) fn get_text(ctx: &ApiContext, p: &mut Program, tip: u32, hwnd: u32, id: u64, wide: bool) -> String {
    let _ = p.write_bytes(BUF, &[0u8; 512]);
    info(p, 0, 0, hwnd, id, Rect::default(), u64::from(BUF), 0);
    send(ctx, p, tip, if wide { TTM_GETTEXTW } else { TTM_GETTEXTA }, 0, TI);
    crate::win32::nt6::read_text(p, BUF, wide)
}

pub(super) const TOOL: Rect = Rect::new(10, 10, 60, 30);

/// The pointer moved to the parent's client (x, y): the cursor there,
/// and the move relayed (TTM_RELAYEVENT's MSG).
pub(super) fn hover(ctx: &ApiContext, p: &mut Program, tip: u32, x: i32, y: i32) {
    ctx.shared.borrow_mut().gui.cursor = (100 + x, 100 + y);
    let msg = 0x2_3000;
    crate::win32::x64::write_struct(p, &crate::win32::x64::MSG, msg, &[PARENT, WM_MOUSEMOVE, 0, (x as u32 & 0xFFFF) | ((y as u32) << 16)]);
    send(ctx, p, tip, TTM_RELAYEVENT, 0, msg);
}

pub(super) fn visible(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.visible)
}
