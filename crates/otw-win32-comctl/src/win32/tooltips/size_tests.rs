//! Tests of the TTTOOLINFO sizes each message takes and how much of one it gives back, replayed from Windows (#1292).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::{PARENT, PARENT_PROC, Program, create_tip, program};
use super::*;

const PANE: u32 = 0x180;
/// tip1292.c's `store` (a TTHITTESTINFO, or a TTTOOLINFO, and 0x1000
/// bytes past it), its text buffers, its strings, `peek`'s TTTOOLINFOW.
const STORE: u32 = 0x5_0000;
const STORE_LEN: u32 = 0x1100;
const TEXTW: u32 = 0x5_2000;
const TEXTA: u32 = 0x5_2200;
const STRINGS: u32 = 0x5_3000;
const PEEK: u32 = 0x5_4000;
const PEEK_BUF: u32 = 0x5_4100;

/// The UTF-16 unit at `va`.
fn unit16(p: &mut Program, va: u32) -> u16 {
    let b = p.read_bytes(va, 2).unwrap();
    u16::from_le_bytes([b[0], b[1]])
}

/// `printf("%#x")`.
fn hex(v: u64) -> String {
    if v == 0 { "0".into() } else { format!("{v:#x}") }
}

/// tip1292.c's state: the tooltip, the program and a copy of `store`.
struct Probe {
    ctx: ApiContext,
    p: Program,
    tip: u32,
    x64: bool,
    before: Vec<u8>,
    out: String,
}

impl Probe {
    fn ptr(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }

    fn v1(&self) -> u32 {
        v1_size(self.x64)
    }

    fn v2(&self) -> u32 {
        v2_size(self.x64)
    }

    fn v3(&self) -> u32 {
        v3_size(self.x64)
    }

    /// A string of the program's (its strings W at `STRINGS + 0x40 k`,
    /// A 0x20 past).
    fn string(&mut self, k: u32, text: &str, wide: bool) -> u64 {
        let at = STRINGS + 0x40 * k + if wide { 0 } else { 0x20 };
        crate::win32::nt6::write_text(&mut self.p, at, text, wide);
        u64::from(at)
    }

    fn send(&mut self, msg: u32, wparam: u32, lparam: u32) -> u32 {
        user::send(&self.ctx, &mut self.p, self.tip, msg, wparam, lparam)
    }

    fn shown(&self) -> &'static str {
        if self.ctx.shared.borrow().gui.window(self.tip).is_some_and(|w| w.visible) { "shown" } else { "hidden" }
    }

    /// A new tooltip with the pane's tool (V2, TTF_IDISHWND |
    /// TTF_SUBCLASS, "pane").
    fn fresh(&mut self) {
        self.tip = create_tip(&self.ctx, &mut self.p, TTS_ALWAYSTIP | TTS_NOPREFIX);
        let text = self.string(9, "pane", true);
        self.prep(0, self.v2(), PARENT, u64::from(PANE), true);
        let view = View::new(&self.p, &TOOLINFO, STORE);
        view.set(&mut self.p, TI_FLAGS, TTF_IDISHWND | TTF_SUBCLASS);
        view.set_wide(&mut self.p, TI_TEXT, text);
        for i in [TI_HINST, TI_LPARAM, TI_RESERVED] {
            view.set_wide(&mut self.p, i, 0);
        }
        let _ = crate::win32::gdi::write_rect(&mut self.p, view.at(TI_RECT), Rect::default());
        assert_eq!(self.send(TTM_ADDTOOLW, 0, STORE), 1);
    }

    fn destroy(&mut self) {
        user::destroy_window(&self.ctx, &mut self.p, self.tip);
    }

    /// `prep`: a TTTOOLINFO at `STORE + at`, the rest 0xAB.
    fn prep(&mut self, at: u32, size: u32, hwnd: u32, id: u64, wide: bool) {
        let _ = self.p.write_bytes(STORE, &vec![0xAB; STORE_LEN as usize]);
        let _ = self.p.write_bytes(TEXTW, &[0xAB; 256]);
        let _ = self.p.write_bytes(TEXTA, &[0xAB; 256]);
        let view = View::new(&self.p, &TOOLINFO, STORE + at);
        view.set(&mut self.p, TI_SIZE, size);
        view.set(&mut self.p, TI_HWND, hwnd);
        view.set_wide(&mut self.p, TI_ID, id);
        view.set_wide(&mut self.p, TI_TEXT, u64::from(if wide { TEXTW } else { TEXTA }));
    }

    fn snap(&mut self) {
        self.before = self.p.read_bytes(STORE, STORE_LEN as usize).unwrap();
    }

    /// `print_text`.
    fn text_at(&mut self, va: u32, wide: bool) -> String {
        let mut out = String::new();
        for n in 0..40 {
            let unit = if wide { u32::from(unit16(&mut self.p, va + 2 * n)) } else { u32::from(self.p.read_bytes(va + n, 1).unwrap()[0]) };
            if unit == 0 || unit == if wide { 0xABAB } else { 0xAB } {
                break;
            }
            out.push(if unit < 128 { unit as u8 as char } else { '?' });
        }
        format!("'{out}'")
    }

    /// `changes`.
    fn changes(&mut self, at: u32, wide: bool) {
        let now = self.p.read_bytes(STORE, STORE_LEN as usize).unwrap();
        let view = View::new(&self.p, &TOOLINFO, STORE + at);
        let p = self.ptr();
        let fields: [(&str, usize, u32); 9] = [("cbSize", TI_SIZE, 4), ("uFlags", TI_FLAGS, 4), ("hwnd", TI_HWND, p), ("uId", TI_ID, p), ("rect", TI_RECT, 16), ("hinst", TI_HINST, p), ("lpszText", TI_TEXT, p), ("lParam", TI_LPARAM, p), ("lpReserved", TI_RESERVED, p)];
        let mut any = false;
        self.out += " wrote";
        for (i, (name, index, width)) in fields.into_iter().enumerate() {
            let from = (view.at(index) - STORE) as usize;
            if now[from..from + width as usize] == self.before[from..from + width as usize] {
                continue;
            }
            any = true;
            self.out += &format!(" {name}");
            match i {
                0 => self.out += &format!("={}", view.get32(&mut self.p, index)),
                1 => self.out += &format!("={}", hex(view.get(&mut self.p, index))),
                4 => {
                    let r: Vec<i32> = (0..4).map(|k| self.p.read_u32(view.at(index) + 4 * k).unwrap() as i32).collect();
                    self.out += &format!("=({},{},{},{})", r[0], r[1], r[2], r[3]);
                }
                6 => {
                    let v = view.get(&mut self.p, index);
                    self.out += &if v == callback_ptr(self.x64) {
                        "=callback".to_string()
                    } else if v < 0x10000 {
                        format!("={v}")
                    } else {
                        "=other".to_string()
                    };
                }
                7 => self.out += &format!("={}", hex(view.get(&mut self.p, index) & 0xFFFF_FFFF)),
                _ => {}
            }
        }
        let end = (at + self.v3()) as usize;
        let changed: Vec<usize> = (end..STORE_LEN as usize).filter(|&i| now[i] != self.before[i]).collect();
        if let Some(last) = changed.last() {
            any = true;
            self.out += &format!(" past({} bytes, to +{})", changed.len(), last - end + 1);
        }
        if !any {
            self.out += " nothing";
        }
        let first = if wide { u32::from(unit16(&mut self.p, TEXTW)) } else { u32::from(self.p.read_bytes(TEXTA, 1).unwrap()[0]) };
        if first != if wide { 0xABAB } else { 0xAB } {
            let text = self.text_at(if wide { TEXTW } else { TEXTA }, wide);
            self.out += &format!(" text {text}");
        }
    }

    /// `peek`: tool 5 as a V2 TTTOOLINFOW finds it.
    fn peek(&mut self) {
        let _ = self.p.write_bytes(PEEK, &[0; 128]);
        let _ = self.p.write_bytes(PEEK_BUF, &[0; 256]);
        let view = View::new(&self.p, &TOOLINFO, PEEK);
        view.set(&mut self.p, TI_SIZE, v2_size(self.x64));
        view.set(&mut self.p, TI_HWND, PARENT);
        view.set_wide(&mut self.p, TI_ID, 5);
        view.set_wide(&mut self.p, TI_TEXT, u64::from(PEEK_BUF));
        if self.send(TTM_GETTOOLINFOW, 0, PEEK) == 0 {
            let count = self.send(TTM_GETTOOLCOUNT, 0, 0);
            self.out += &format!("; tool 5 gone; count {count}\n");
            return;
        }
        let r: Vec<i32> = (0..4).map(|k| self.p.read_u32(view.at(TI_RECT) + 4 * k).unwrap() as i32).collect();
        self.out += &format!("; tool 5 flags {} rect ({},{},{},{}) text ", hex(view.get(&mut self.p, TI_FLAGS)), r[0], r[1], r[2], r[3]);
        let text = view.get(&mut self.p, TI_TEXT);
        let text = if text == callback_ptr(self.x64) {
            "callback".to_string()
        } else if text == u64::from(PEEK_BUF) {
            self.text_at(PEEK_BUF, true)
        } else {
            text.to_string()
        };
        self.out += &text;
        let lparam = view.get(&mut self.p, TI_LPARAM) & 0xFFFF_FFFF;
        let count = self.send(TTM_GETTOOLCOUNT, 0, 0);
        self.out += &format!(" lParam {}; count {count}\n", hex(lparam));
    }

    /// `tool5`: tool 5 with every field given.
    fn tool5(&mut self, size: u32, wide: bool, text: &str, lparam: u64, (l, t): (i32, i32)) {
        let words = self.string(if text == "bee" { 0 } else { 1 }, text, wide);
        self.prep(0, size, PARENT, 5, wide);
        let view = View::new(&self.p, &TOOLINFO, STORE);
        view.set(&mut self.p, TI_FLAGS, TTF_TRACK | TTF_ABSOLUTE);
        let _ = crate::win32::gdi::write_rect(&mut self.p, view.at(TI_RECT), Rect::new(l, t, l + 20, t + 20));
        view.set_wide(&mut self.p, TI_HINST, 0);
        view.set_wide(&mut self.p, TI_TEXT, words);
        view.set_wide(&mut self.p, TI_LPARAM, lparam);
        view.set_wide(&mut self.p, TI_RESERVED, 0);
    }

    fn rect_given(&mut self, rect: Rect) {
        let at = View::new(&self.p, &TOOLINFO, STORE).at(TI_RECT);
        let _ = crate::win32::gdi::write_rect(&mut self.p, at, rect);
    }

    fn line(&mut self, text: String) {
        self.out += &text;
    }

    /// `one`: every message with a TTTOOLINFO of `size`.
    fn one(&mut self, size: u32, wide: bool) {
        let pick = |a: u32, w: u32| if wide { w } else { a };
        self.fresh();
        self.out += &format!("{} size {size}\n", if wide { "W" } else { "A" });
        self.tool5(size, wide, "bee", 0x77, (10, 10));
        self.snap();
        let r = self.send(pick(TTM_ADDTOOLA, TTM_ADDTOOLW), 0, STORE);
        self.line(format!("  ADDTOOL -> {r}"));
        self.changes(0, wide);
        self.peek();
        if r == 0 {
            let v2 = self.v2();
            self.tool5(v2, true, "bee", 0x77, (10, 10));
            self.send(TTM_ADDTOOLW, 0, STORE);
        }

        self.prep(0, size, PARENT, 5, wide);
        self.snap();
        let r = self.send(pick(TTM_GETTOOLINFOA, TTM_GETTOOLINFOW), 0, STORE);
        self.line(format!("  GETTOOLINFO -> {r}"));
        self.changes(0, wide);
        self.out += "\n";

        self.prep(0, size, 0, 0, wide);
        self.snap();
        let r = self.send(pick(TTM_ENUMTOOLSA, TTM_ENUMTOOLSW), 1, STORE);
        self.line(format!("  ENUMTOOLS 1 -> {r}"));
        self.changes(0, wide);
        self.out += "\n";

        // The pointer into the pane (its subclass sees the move).
        let origin = user::client_screen_origin(&self.ctx.shared.borrow().gui, PANE);
        self.ctx.shared.borrow_mut().gui.cursor = (origin.0 + 150, origin.1 + 50);
        user::send(&self.ctx, &mut self.p, PANE, WM_MOUSEMOVE, 0, 150 | (50 << 16));
        let without = self.send(pick(TTM_GETCURRENTTOOLA, TTM_GETCURRENTTOOLW), 0, 0);
        self.prep(0, size, 0, 0, wide);
        self.snap();
        let r = self.send(pick(TTM_GETCURRENTTOOLA, TTM_GETCURRENTTOOLW), 0, STORE);
        self.line(format!("  GETCURRENTTOOL (without {without}) -> {r}"));
        self.changes(0, wide);
        self.out += "\n";

        let at = View::new(&self.p, &HITTESTINFO, STORE).at(4) - STORE;
        self.prep(at, size, 0, 0, wide);
        let hit = View::new(&self.p, &HITTESTINFO, STORE);
        hit.set(&mut self.p, 0, PANE);
        hit.set(&mut self.p, 1, 150);
        hit.set(&mut self.p, 2, 50);
        self.snap();
        let r = self.send(pick(TTM_HITTESTA, TTM_HITTESTW), 0, STORE);
        self.line(format!("  HITTEST -> {r}"));
        self.changes(at, wide);
        self.out += "\n";
        // The pointer away: the leave check forgets the tool.
        self.ctx.shared.borrow_mut().gui.cursor = (5, 5);
        self.send(0x0113, TIMER_LEAVE as u32, 0);

        self.prep(0, size, PARENT, 5, wide);
        self.snap();
        let r = self.send(pick(TTM_GETTEXTA, TTM_GETTEXTW), 100, STORE);
        self.line(format!("  GETTEXT -> {r}"));
        self.changes(0, wide);
        self.out += "\n";

        self.prep(0, size, PARENT, 5, wide);
        self.rect_given(Rect::new(11, 12, 13, 14));
        self.snap();
        let r = self.send(pick(TTM_NEWTOOLRECTA, TTM_NEWTOOLRECTW), 0, STORE);
        self.line(format!("  NEWTOOLRECT -> {r}"));
        self.changes(0, wide);
        self.peek();

        let upd = self.string(2, "upd", wide);
        self.prep(0, size, PARENT, 5, wide);
        let view = View::new(&self.p, &TOOLINFO, STORE);
        view.set_wide(&mut self.p, TI_HINST, 0);
        view.set_wide(&mut self.p, TI_TEXT, upd);
        self.snap();
        let r = self.send(pick(TTM_UPDATETIPTEXTA, TTM_UPDATETIPTEXTW), 0, STORE);
        self.line(format!("  UPDATETIPTEXT -> {r}"));
        self.changes(0, wide);
        self.peek();

        self.tool5(size, wide, "set", 0x99, (21, 22));
        self.snap();
        let r = self.send(pick(TTM_SETTOOLINFOA, TTM_SETTOOLINFOW), 0, STORE);
        self.line(format!("  SETTOOLINFO -> {r}"));
        self.changes(0, wide);
        self.peek();

        self.send(TTM_TRACKPOSITION, 0, 300 | (300 << 16));
        self.prep(0, size, PARENT, 5, wide);
        self.snap();
        let r = self.send(TTM_TRACKACTIVATE, 1, STORE);
        let shown = self.shown();
        self.line(format!("  TRACKACTIVATE on -> {r}, tip {shown};"));
        self.changes(0, wide);
        self.out += "\n";
        let _ = self.p.write_bytes(PEEK, &[0; 128]);
        let view = View::new(&self.p, &TOOLINFO, PEEK);
        view.set(&mut self.p, TI_SIZE, v2_size(self.x64));
        view.set(&mut self.p, TI_HWND, PARENT);
        view.set_wide(&mut self.p, TI_ID, 5);
        self.send(TTM_TRACKACTIVATE, 1, PEEK);
        let shown = self.shown();
        self.line(format!("  (on with V2: tip {shown})"));
        self.prep(0, size, PARENT, 5, wide);
        let r = self.send(TTM_TRACKACTIVATE, 0, STORE);
        let shown = self.shown();
        self.line(format!(" TRACKACTIVATE off -> {r}, tip {shown}"));
        self.send(TTM_TRACKACTIVATE, 0, 0);
        let shown = self.shown();
        self.line(format!("; off with NULL: tip {shown}\n"));

        self.prep(0, size, PARENT, 5, wide);
        self.snap();
        let r = self.send(pick(TTM_DELTOOLA, TTM_DELTOOLW), 0, STORE);
        self.line(format!("  DELTOOL -> {r}"));
        self.changes(0, wide);
        self.peek();
        self.destroy();
    }

    /// `tools`: every tool as a V2 TTTOOLINFOW gives it.
    fn tools(&mut self) {
        let n = self.send(TTM_GETTOOLCOUNT, 0, 0);
        self.out += &format!("   {n} tools:");
        for i in 0..n {
            let _ = self.p.write_bytes(PEEK, &[0; 128]);
            let _ = self.p.write_bytes(PEEK_BUF, &[0; 256]);
            let view = View::new(&self.p, &TOOLINFO, PEEK);
            view.set(&mut self.p, TI_SIZE, v2_size(self.x64));
            view.set_wide(&mut self.p, TI_TEXT, u64::from(PEEK_BUF));
            self.send(TTM_ENUMTOOLSW, i, PEEK);
            let who = match view.get32(&mut self.p, TI_HWND) {
                0 => "0",
                PARENT => "parent",
                PANE => "pane",
                _ => "other",
            };
            let id = view.get(&mut self.p, TI_ID);
            let id = if id == u64::from(PANE) { "pane".to_string() } else { hex(id) };
            let r: Vec<i32> = (0..4).map(|k| self.p.read_u32(view.at(TI_RECT) + 4 * k).unwrap() as i32).collect();
            let text = view.get(&mut self.p, TI_TEXT);
            let text = if text == u64::from(PEEK_BUF) { self.text_at(PEEK_BUF, true) } else { hex(text) };
            let flags = hex(view.get(&mut self.p, TI_FLAGS));
            let lparam = hex(view.get(&mut self.p, TI_LPARAM) & 0xFFFF_FFFF);
            self.out += &format!(" {{flags {flags} hwnd {who} id {id} rect ({},{},{},{}) text {text} lParam {lparam}}}", r[0], r[1], r[2], r[3]);
        }
        self.out += "\n";
    }

    /// `small`: W sizes below V1.
    fn small(&mut self) {
        self.out += "part 3: small W sizes\n";
        let v1 = self.v1();
        for size in [0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 48, v1 - 1] {
            if size >= v1 {
                continue;
            }
            self.fresh();
            self.tool5(size, true, "bee", 0x77, (10, 10));
            let r = self.send(TTM_ADDTOOLW, 0, STORE);
            self.out += &format!("W size {size}: ADDTOOL -> {r}\n");
            self.tools();
            self.destroy();

            self.fresh();
            let v2 = self.v2();
            self.tool5(v2, true, "bee", 0x77, (10, 10));
            self.send(TTM_ADDTOOLW, 0, STORE);
            self.prep(0, size, PARENT, 5, true);
            self.snap();
            let r = self.send(TTM_GETTOOLINFOW, 0, STORE);
            self.line(format!("  GETTOOLINFO -> {r}"));
            self.changes(0, true);
            self.prep(0, size, PARENT, 5, true);
            self.snap();
            let r = self.send(TTM_GETTEXTW, 100, STORE);
            self.line(format!("\n  GETTEXT -> {r}"));
            self.changes(0, true);
            self.prep(0, size, PARENT, 5, true);
            self.rect_given(Rect::new(11, 12, 13, 14));
            let r = self.send(TTM_NEWTOOLRECTW, 0, STORE);
            self.line(format!("\n  NEWTOOLRECT -> {r}"));
            self.peek();
            let upd = self.string(2, "upd", true);
            self.prep(0, size, PARENT, 5, true);
            let view = View::new(&self.p, &TOOLINFO, STORE);
            view.set_wide(&mut self.p, TI_HINST, 0);
            view.set_wide(&mut self.p, TI_TEXT, upd);
            let r = self.send(TTM_UPDATETIPTEXTW, 0, STORE);
            self.line(format!("  UPDATETIPTEXT -> {r}"));
            self.peek();
            self.tool5(size, true, "set", 0x99, (21, 22));
            let r = self.send(TTM_SETTOOLINFOW, 0, STORE);
            self.line(format!("  SETTOOLINFO -> {r}"));
            self.peek();
            self.prep(0, size, PARENT, 5, true);
            let r = self.send(TTM_DELTOOLW, 0, STORE);
            self.line(format!("  DELTOOL -> {r}"));
            self.peek();
            self.destroy();
        }
        self.fresh();
        for wide in [true, false] {
            let v2 = self.v2();
            self.prep(0, v2, PARENT, 99, wide);
            self.snap();
            let r = self.send(if wide { TTM_GETTEXTW } else { TTM_GETTEXTA }, 100, STORE);
            self.line(format!("{} GETTEXT of no tool -> {r}", if wide { "W" } else { "A" }));
            self.changes(0, wide);
            self.out += "\n";
        }
        self.destroy();
    }
}

/// What OTW does not follow (#1310, #1311), taken out of a line of
/// either side: a 32-bit TTM_GETCURRENTTOOL without a TTTOOLINFO answers
/// a pointer (any nonzero here); TTM_HITTESTW gives the tooltip's own
/// copy of the text in lpszText (OTW copies it into the program's
/// buffer); the A messages' tools carry flag 0x200; after a refused
/// TTM_TRACKACTIVATE one with a V2 TTTOOLINFO shows nothing.
fn plain(line: &str, hit_w: bool) -> String {
    let mut out = line.to_string();
    if hit_w {
        out = out.replace(" lpszText=other", "");
        if let Some(at) = out.find(" text '") {
            out.truncate(at);
        }
    }
    let mut words: Vec<String> = Vec::new();
    for given in out.split(' ') {
        let after_flags = words.last().is_some_and(|w| w == "flags");
        let masked = |v: &str| u32::from_str_radix(v, 16).ok().map(|v| hex(u64::from(v & !0x200)));
        let word = match (given.strip_prefix("uFlags=0x"), given.strip_prefix("0x")) {
            (Some(v), _) => masked(v).map(|v| format!("uFlags={v}")),
            (_, Some(v)) if after_flags => masked(v),
            _ => None,
        };
        words.push(word.unwrap_or_else(|| given.to_string()));
    }
    let mut out = words.join(" ");
    if let Some(at) = out.find("(without ") {
        let rest = &out[at + 9..];
        let end = rest.find(')').unwrap();
        if &rest[..end] != "0" {
            out = format!("{}(without nonzero){}", &out[..at], &rest[end + 1..]);
        }
    }
    for state in ["shown", "hidden"] {
        out = out.replace(&format!("(on with V2: tip {state})"), "(on with V2: tip ?)");
    }
    out
}

/// tip1292.c run in OTW for one build (part 1 and part 3; part 2, the
/// controls' own sizes, is `controls_add_their_tools_in_the_largest_size`).
fn replay(x64: bool, themed: bool) -> String {
    let (ctx, p) = program(if x64 { 8 } else { 4 }, true);
    ctx.shared.borrow_mut().uxtheme.themed = themed;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PANE, wndproc: PARENT_PROC, parent: PARENT, style: WS_CHILD, x: 10, y: 50, width: 300, height: 100, visible: true, class: "Program".into(), ..Default::default() });
    let mut probe = Probe { ctx, p, tip: 0, x64, before: Vec::new(), out: String::new() };
    probe.p.format = NFR_UNICODE;
    let (v1, v2, v3) = (probe.v1(), probe.v2(), probe.v3());
    probe.out += &format!("comctl32 {}, {}-bit: V1 {v1}, V2 {v2}, V3 {v3}\n", if themed { 6 } else { 5 }, if x64 { 64 } else { 32 });
    let sizes = [0, 12, v1 - 4, v1 - 1, v1, v1 + 1, v1 + 4, v2 - 1, v2, v2 + 1, v2 + 4, v3 - 1, v3, v3 + 1, v3 + 4, v3 + 8, v3 + 64, 0x1000];
    for wide in [true, false] {
        for size in sizes {
            probe.one(size, wide);
        }
    }
    probe.small();
    probe.out
}

/// #1292: every message that takes a TTTOOLINFO, with sizes round V1, V2
/// and V3, A and W, in comctl32 version 5 and 6, 64-bit and 32-bit, as
/// `scripts/windows-oracle/tip1292.c` found them (run 50901900965, kept
/// as `testdata/tip1292*-windows.txt`): which take the size, what they
/// answer refused, how much they give back.
#[test]
fn tool_info_sizes_follow_windows() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for (name, x64, themed, kept) in [
        ("64-bit v5", true, false, include_str!("../testdata/tip1292-windows.txt")),
        ("64-bit v6", true, true, include_str!("../testdata/tip1292v6-windows.txt")),
        ("32-bit v5", false, false, include_str!("../testdata/tip1292x86-windows.txt")),
        ("32-bit v6", false, true, include_str!("../testdata/tip1292x86v6-windows.txt")),
    ] {
        let want: Vec<&str> = kept.lines().take_while(|l| !l.starts_with("part 2")).collect();
        let got = replay(x64, themed);
        let got: Vec<&str> = got.lines().collect();
        assert_eq!(got.len(), want.len(), "{name}: lines");
        let mut wide = true;
        for (w, g) in want.iter().zip(&got) {
            if w.starts_with("A size") {
                wide = false;
            } else if w.starts_with("W size") || w.starts_with("part 3") {
                wide = true;
            }
            let hit_w = wide && w.starts_with("  HITTEST");
            checked += 1;
            let (w, g) = (plain(w, hit_w), plain(g, hit_w));
            if w != g {
                wrong.push(format!("{name}\n  windows: {w}\n  otw:     {g}"));
            }
        }
    }
    assert!(checked > 1500, "{checked}");
    assert!(wrong.is_empty(), "{} of {checked} lines differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// #1292 part 2: the controls' own tooltips get their tools in the
/// largest size the version takes (a trackbar's TTM_ADDTOOLW with
/// TTTOOLINFOW_V2_SIZE in version 5, the whole one in 6), so they are
/// taken; the controls' own tools give that size back in TTM_HITTEST.
#[test]
fn controls_add_their_tools_in_the_largest_size() {
    for x64 in [true, false] {
        for themed in [false, true] {
            let (ctx, mut p) = program(if x64 { 8 } else { 4 }, true);
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let want = if themed { v3_size(x64) } else { v2_size(x64) };
            assert_eq!(max_size(&ctx, x64), want);
            let tip = create_tip(&ctx, &mut p, 0);
            // A control's own tool (size 0), as `control_tips` adds them.
            with_tip(&ctx, tip, |t| t.tools.push(Tool { flags: TTF_IDISHWND, hwnd: PARENT, id: u64::from(PARENT), text: TipText::Units(vec![u16::from(b'x')]), ..Tool::default() }));
            let _ = p.write_bytes(STORE, &[0; 0x100]);
            let hit = View::new(&p, &HITTESTINFO, STORE);
            hit.set(&mut p, 0, PARENT);
            hit.set(&mut p, 1, 5);
            hit.set(&mut p, 2, 5);
            let ti = hit.at(4);
            let _ = p.write_u32(ti, v1_size(x64));
            assert_eq!(user::send(&ctx, &mut p, tip, TTM_HITTESTW, 0, STORE), 1);
            assert_eq!(p.read_u32(ti), Some(want), "x64 {x64} themed {themed}");
        }
    }
}
