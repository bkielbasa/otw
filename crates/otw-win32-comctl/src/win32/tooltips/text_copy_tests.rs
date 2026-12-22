//! Tests of where lpszText points in what a tooltip gives back, the flag the A messages put on a string tool, a 32-bit TTM_GETCURRENTTOOL without a TTTOOLINFO and TTM_TRACKACTIVATE, replayed from Windows (#1310, #1311).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::{PARENT, Program, create_tip, program};
use super::*;

/// tip1310.c's TTHITTESTINFO / TTTOOLINFO, its buffers, its strings.
const STORE: u32 = 0x5_0000;
const BUFW: u32 = 0x5_2000;
const BUFA: u32 = 0x5_2200;
const STRINGS: u32 = 0x5_3000;
/// The program's module (its hinst): a string table with 101 "res".
const HINST: u32 = 0x60_0000;

struct Probe {
    ctx: ApiContext,
    p: Program,
    tip: u32,
    x64: bool,
    out: String,
    strings: u32,
}

impl Probe {
    fn send(&mut self, msg: u32, wparam: u32, lparam: u32) -> u32 {
        user::send(&self.ctx, &mut self.p, self.tip, msg, wparam, lparam)
    }

    /// A string of the program's, or a special pointer (`raw`).
    fn text(&mut self, text: Text) -> u64 {
        match text {
            Text::W(s) | Text::A(s) => {
                let at = STRINGS + 0x40 * self.strings;
                self.strings += 1;
                crate::win32::nt6::write_text(&mut self.p, at, s, matches!(text, Text::W(_)));
                u64::from(at)
            }
            Text::Raw(v) => v,
            Text::Callback => callback_ptr(self.x64),
        }
    }

    /// How many TTN_GETDISPINFO the parent got since `from`.
    fn asks(&self, from: usize) -> usize {
        self.p.seen[from..].iter().filter(|s| matches!(s.1, TTN_GETDISPINFOA | TTN_GETDISPINFOW)).count()
    }

    /// `print_at`.
    fn print_at(&mut self, va: u32) -> String {
        let b = self.p.read_bytes(va, 80).unwrap();
        let mut out = String::new();
        if b[0] != 0 && b[1] == 0 {
            for c in b.chunks_exact(2).take(40) {
                let w = u16::from_le_bytes([c[0], c[1]]);
                if w == 0 {
                    break;
                }
                out.push(if w < 128 { w as u8 as char } else { '?' });
            }
            format!("W'{out}'")
        } else {
            for &c in b.iter().take(40) {
                if c == 0 {
                    break;
                }
                out.push(if c < 128 { c as char } else { '?' });
            }
            format!("A'{out}'")
        }
    }

    /// `describe`.
    fn describe(&mut self, text: u64, given: u64, own: u64, from: usize) -> String {
        let mut out = if text == given {
            if given == 0 {
                "NULL".to_string()
            } else if self.p.read_bytes(given as u32, 2).unwrap() == [0xAB, 0xAB] {
                "buffer untouched".to_string()
            } else {
                format!("buffer {}", self.print_at(given as u32))
            }
        } else if text == 0 {
            "NULL".to_string()
        } else if text == callback_ptr(self.x64) {
            "callback".to_string()
        } else if text < 0x10000 {
            text.to_string()
        } else if text == u64::from(BUFW) || text == u64::from(BUFA) {
            "a buffer".to_string()
        } else {
            format!("own{} {}", if own != 0 && text == own { "(same)" } else { "" }, self.print_at(text as u32))
        };
        let asks = self.asks(from);
        if asks != 0 {
            out += &format!(" asks {asks}");
        }
        out
    }

    fn fill(&mut self) -> usize {
        let _ = self.p.write_bytes(BUFW, &[0xAB; 256]);
        let _ = self.p.write_bytes(BUFA, &[0xAB; 256]);
        self.p.seen.len()
    }

    /// A TTTOOLINFO at `at` naming tool k, its size the V2 one.
    fn ti(&mut self, at: u32, k: u64, flags: u32, rect: Rect, text: u64) {
        let _ = self.p.write_bytes(at, &[0u8; 80]);
        let view = View::new(&self.p, &TOOLINFO, at);
        view.set(&mut self.p, TI_SIZE, v2_size(self.x64));
        view.set(&mut self.p, TI_FLAGS, flags);
        view.set(&mut self.p, TI_HWND, PARENT);
        view.set_wide(&mut self.p, TI_ID, k);
        let _ = crate::win32::gdi::write_rect(&mut self.p, view.at(TI_RECT), rect);
        view.set(&mut self.p, TI_HINST, HINST);
        view.set_wide(&mut self.p, TI_TEXT, text);
    }

    fn add(&mut self, k: u32, wide: bool, flags: u32, text: Text, ansi_parent: bool) -> u32 {
        let text = self.text(text);
        self.ti(STORE, u64::from(k), flags | TTF_SUBCLASS, tool_rect(k), text);
        self.p.format = if ansi_parent { NFR_ANSI } else { NFR_UNICODE };
        self.send(if wide { TTM_ADDTOOLW } else { TTM_ADDTOOLA }, 0, STORE)
    }

    fn change(&mut self, k: u32, wide: bool, set: bool, text: Text) {
        let text = self.text(text);
        self.ti(STORE, u64::from(k), TTF_SUBCLASS, tool_rect(k), text);
        let msg = match (set, wide) {
            (true, true) => TTM_SETTOOLINFOW,
            (true, false) => TTM_SETTOOLINFOA,
            (false, true) => TTM_UPDATETIPTEXTW,
            (false, false) => TTM_UPDATETIPTEXTA,
        };
        self.send(msg, 0, STORE);
    }

    fn flags_of(&mut self, k: u32, wide: bool) -> String {
        self.ti(STORE, u64::from(k), 0, Rect::default(), 0);
        if self.send(if wide { TTM_GETTOOLINFOW } else { TTM_GETTOOLINFOA }, 0, STORE) == 0 {
            return "0xffffffff".into();
        }
        format!("{:#x}", View::new(&self.p, &TOOLINFO, STORE).get32(&mut self.p, TI_FLAGS))
    }

    /// `hit`: TTM_HITTESTW/A at tool k's centre; what lpszText is.
    fn hit(&mut self, k: u32, wide: bool, buffer: bool, own: u64) -> (String, u64) {
        let from = self.fill();
        let r = tool_rect(k);
        let _ = self.p.write_bytes(STORE, &[0u8; 0x80]);
        let view = View::new(&self.p, &HITTESTINFO, STORE);
        view.set(&mut self.p, 0, PARENT);
        view.set(&mut self.p, 1, ((r.left + r.right) / 2) as u32);
        view.set(&mut self.p, 2, ((r.top + r.bottom) / 2) as u32);
        let ti = view.at(4);
        let given = if !buffer { 0 } else if wide { u64::from(BUFW) } else { u64::from(BUFA) };
        let tv = View::new(&self.p, &TOOLINFO, ti);
        tv.set(&mut self.p, TI_SIZE, v2_size(self.x64));
        tv.set_wide(&mut self.p, TI_TEXT, given);
        let res = self.send(if wide { TTM_HITTESTW } else { TTM_HITTESTA }, 0, STORE);
        let mut out = format!("{res} ");
        let id = tv.get(&mut self.p, TI_ID);
        if res != 0 && id != u64::from(k) {
            out += &format!("tool {id} ");
        }
        let text = tv.get(&mut self.p, TI_TEXT);
        out += &self.describe(text, given, own, from);
        (out, text)
    }

    /// `get`: TTM_GETTOOLINFO (0), TTM_ENUMTOOLS (1), TTM_GETCURRENTTOOL
    /// (2), lpszText NULL.
    fn get(&mut self, msg: usize, k: u32, index: u32, wide: bool, own: u64) -> String {
        let msgs = [[TTM_GETTOOLINFOA, TTM_GETTOOLINFOW], [TTM_ENUMTOOLSA, TTM_ENUMTOOLSW], [TTM_GETCURRENTTOOLA, TTM_GETCURRENTTOOLW]];
        let from = self.fill();
        self.ti(STORE, u64::from(k), 0, Rect::default(), 0);
        let res = self.send(msgs[msg][usize::from(wide)], if msg == 1 { index } else { 0 }, STORE);
        let text = View::new(&self.p, &TOOLINFO, STORE).get(&mut self.p, TI_TEXT);
        format!("{res} {}", self.describe(text, 0, own, from))
    }

    /// The pointer on tool k: its window's subclass sees the move.
    fn point(&mut self, k: u32) {
        let r = tool_rect(k);
        let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let origin = user::client_screen_origin(&self.ctx.shared.borrow().gui, PARENT);
        self.ctx.shared.borrow_mut().gui.cursor = (origin.0 + x, origin.1 + y);
        user::send(&self.ctx, &mut self.p, PARENT, WM_MOUSEMOVE, 0, (x as u32) | ((y as u32) << 16));
    }

    /// The pointer off the program's window: no move seen.
    fn away(&mut self) {
        self.ctx.shared.borrow_mut().gui.cursor = (5, 5);
    }

    fn current_raw(&mut self, wide: bool) -> u32 {
        self.send(if wide { TTM_GETCURRENTTOOLW } else { TTM_GETCURRENTTOOLA }, 0, 0)
    }

    fn answer(v: u32) -> String {
        if v < 0x10000 { v.to_string() } else { "pointer".into() }
    }

    /// `dump`: the record's slots, cbSize to lParam (what follows it is
    /// the next tool's on Windows).
    fn dump(&mut self, at: u32, k: u32, own: u64) -> String {
        let p = if self.x64 { 8 } else { 4 };
        let left = tool_rect(k).left as u64;
        let mut out = "   at it:".to_string();
        for i in 0..11 {
            let raw = self.p.read_bytes(at + i * p, p as usize).unwrap();
            let v = raw.iter().rev().fold(0u64, |a, &b| (a << 8) | u64::from(b));
            out += " ";
            out += &if v == u64::from(PARENT) {
                "hwnd".to_string()
            } else if own != 0 && v == own {
                "text".into()
            } else if v == u64::from(HINST) {
                "hinst".into()
            } else if v == left {
                format!("{v}(left?)")
            } else if v < 0x10000 {
                v.to_string()
            } else {
                "ptr".into()
            };
        }
        out
    }

    fn tool_line(&mut self, k: u32, what: &str) {
        let (fw, fa) = (self.flags_of(k, true), self.flags_of(k, false));
        self.out += &format!("T{k} {what}: flags W {fw} A {fa}\n");
        let (line, own) = self.hit(k, true, true, 0);
        let own = if own == u64::from(BUFW) || own < 0x10000 || own == callback_ptr(self.x64) { 0 } else { own };
        let again = self.hit(k, true, true, own).0;
        let null = self.hit(k, true, false, own).0;
        self.out += &format!("  hitW buffer {line}; again {again}; NULL {null}\n");
        let (a, an) = (self.hit(k, false, true, own).0, self.hit(k, false, false, own).0);
        self.out += &format!("  hitA buffer {a}; NULL {an}\n");
        let parts = [self.get(0, k, 0, true, own), self.get(0, k, 0, false, own), self.get(1, k, k - 1, true, own), self.get(1, k, k - 1, false, own)];
        self.point(k);
        let current = [self.get(2, k, 0, true, own), self.get(2, k, 0, false, own)];
        self.out += &format!("  getW {}; getA {}; enumW {}; enumA {}; currentW {}; currentA {}\n", parts[0], parts[1], parts[2], parts[3], current[0], current[1]);
        let (a, b) = (self.current_raw(true), self.current_raw(false));
        self.out += &format!("  current(NULL) W {} A {}", Self::answer(a), Self::answer(b));
        if a >= 0x10000 {
            self.out += &format!(", A {} W", if a == b { "same as" } else { "differs from" });
        }
        self.out += "\n";
        if a >= 0x10000 && k <= 3 {
            let line = self.dump(a, k, own);
            self.out += &line;
            self.out += "\n";
        }
    }

    fn part1(&mut self) {
        self.out += "part 1: lpszText given back\n";
        self.tip = create_tip(&self.ctx, &mut self.p, TTS_ALWAYSTIP | TTS_NOPREFIX);
        self.send(TTM_SETDELAYTIME, TTDT_INITIAL, 5000);
        use Text::*;
        self.add(1, true, 0, W("wide"), false);
        self.add(2, false, 0, A("ansi"), false);
        self.add(3, false, 0, A("ansi2"), true);
        self.add(4, true, 0, Callback, false);
        self.add(5, false, 0, Callback, true);
        self.add(6, true, 0, Raw(101), false);
        self.add(7, false, 0, Raw(101), true);
        self.add(8, true, 0, Raw(0), false);
        self.add(9, false, 0, Raw(0), true);
        self.add(10, true, 0, W(""), false);
        self.add(11, true, 0, W("w"), false);
        self.change(11, false, true, A("seta"));
        self.add(12, false, 0, A("a"), true);
        self.change(12, true, true, W("setw"));
        self.add(13, false, 0, A("a"), true);
        self.change(13, true, false, W("updw"));
        self.add(14, true, 0, W("w"), false);
        self.change(14, false, false, A("upda"));
        self.add(15, true, 0x200, W("flag"), false);
        self.add(16, false, 0, A("a"), true);
        self.change(16, false, false, Callback);
        self.add(17, false, 0, A("a"), true);
        self.change(17, false, true, Callback);
        self.add(18, true, 0, W("w"), false);
        self.change(18, true, false, Callback);
        self.add(19, false, 0, Raw(101), true);
        self.change(19, false, false, A("updr"));
        let what = [
            "",
            "W 'wide'",
            "A 'ansi' (parent W)",
            "A 'ansi2' (parent A)",
            "W callback",
            "A callback (parent A)",
            "W resource 101",
            "A resource 101 (parent A)",
            "W NULL",
            "A NULL (parent A)",
            "W ''",
            "W 'w', SETTOOLINFOA 'seta'",
            "A 'a', SETTOOLINFOW 'setw'",
            "A 'a', UPDATETIPTEXTW 'updw'",
            "W 'w', UPDATETIPTEXTA 'upda'",
            "W 'flag' with flag 0x200",
            "A 'a', UPDATETIPTEXTA callback",
            "A 'a', SETTOOLINFOA callback",
            "W 'w', UPDATETIPTEXTW callback",
            "A resource, UPDATETIPTEXTA 'updr'",
        ];
        for (k, what) in what.iter().enumerate().skip(1) {
            self.tool_line(k as u32, what);
            self.away();
            let now = Self::answer(self.current_raw(true));
            self.out += &format!("  away: current(NULL) {now}\n");
        }

        self.out += "copy lifetime (T1):\n";
        self.point(1);
        let (line, own) = self.hit(1, true, false, 0);
        self.out += &format!("{line}\n");
        let same = if self.current_raw(true) == self.current_raw(true) { "same" } else { "differs" };
        self.out += &format!("  current(NULL) twice: {same}\n");
        let c1 = self.current_raw(true);
        self.point(2);
        let t2 = if self.current_raw(true) == c1 { "same as" } else { "differs from" };
        self.out += &format!("  current(NULL) on T2: {t2} T1's\n");
        self.point(1);
        self.change(1, true, false, W("wider text"));
        let (line, own2) = self.hit(1, true, false, own);
        let old = self.print_at(own as u32);
        self.out += &format!("  UPDATETIPTEXTW 'wider text': hitW {line}; old pointer now {old}\n");
        let own = own2;
        self.change(1, true, false, W("wider text"));
        let (line, own2) = self.hit(1, true, false, own);
        self.out += &format!("  same text again: hitW {line}\n");
        let own = own2;
        self.change(1, false, false, A("wider text"));
        let (line, own2) = self.hit(1, true, false, own);
        let flags = self.flags_of(1, true);
        self.out += &format!("  same text through A: hitW {line}; flags W {flags}\n");
        let own = own2;
        self.change(1, true, true, W("set"));
        let (line, own2) = self.hit(1, true, false, own);
        let flags = self.flags_of(1, true);
        self.out += &format!("  SETTOOLINFOW 'set': hitW {line}; flags W {flags}\n");
        let own = own2;
        self.ti(STORE, 1, 0, Rect::default(), u64::from(BUFW));
        self.send(TTM_GETTOOLINFOW, 0, STORE);
        let line = self.hit(1, true, false, own).0;
        self.out += &format!("  GETTOOLINFOW with a buffer leaves it: hitW {line}\n");
        self.ti(STORE, 1, 0, Rect::default(), 0);
        self.send(TTM_DELTOOLW, 0, STORE);
        let old = self.print_at(own as u32);
        self.out += &format!("  DELTOOL: old pointer now {old}\n");
        self.away();
        user::destroy_window(&self.ctx, &mut self.p, self.tip);
    }

    fn track(&mut self, on: bool, size: u32, id: u64, null: bool) -> u32 {
        let _ = self.p.write_bytes(STORE, &[0u8; 80]);
        let view = View::new(&self.p, &TOOLINFO, STORE);
        view.set(&mut self.p, TI_SIZE, size);
        view.set(&mut self.p, TI_HWND, PARENT);
        view.set_wide(&mut self.p, TI_ID, id);
        self.send(TTM_TRACKACTIVATE, u32::from(on), if null { 0 } else { STORE })
    }

    fn sequence(&mut self, ops: &str) {
        self.tip = create_tip(&self.ctx, &mut self.p, TTS_NOPREFIX);
        for (k, text) in [(5, "bee"), (6, "longer sea")] {
            let text = self.text(Text::W(text));
            self.ti(STORE, k, TTF_TRACK | TTF_ABSOLUTE, Rect::default(), text);
            self.send(TTM_ADDTOOLW, 0, STORE);
        }
        self.send(TTM_TRACKPOSITION, 0, 300 | (300 << 16));
        self.out += &format!("{ops}:");
        let (v2, v3) = (v2_size(self.x64), v3_size(self.x64));
        for op in ops.split(' ') {
            let from = self.p.seen.len();
            let r = match op {
                "on5" => self.track(true, v2, 5, false),
                "on6" => self.track(true, v2, 6, false),
                "onX" => self.track(true, v3 + 4, 5, false),
                "on0" => self.track(true, 0, 5, false),
                "on99" => self.track(true, v2, 99, false),
                "onN" => self.track(true, 0, 0, true),
                "off5" => self.track(false, v2, 5, false),
                "off6" => self.track(false, v2, 6, false),
                "offX" => self.track(false, v3 + 4, 5, false),
                "offN" => self.track(false, 0, 0, true),
                "pos" => self.send(TTM_TRACKPOSITION, 0, 320 | (320 << 16)),
                "del5" | "del6" => {
                    let id = u64::from(op.as_bytes()[3] - b'0');
                    self.ti(STORE, id, 0, Rect::default(), 0);
                    self.send(TTM_DELTOOLW, 0, STORE)
                }
                "upd5" => {
                    let text = self.text(Text::W("a much longer bee"));
                    self.ti(STORE, 5, 0, Rect::default(), text);
                    self.send(TTM_UPDATETIPTEXTW, 0, STORE)
                }
                "act0" => self.send(TTM_ACTIVATE, 0, 0),
                "act1" => self.send(TTM_ACTIVATE, 1, 0),
                _ => unreachable!("{op}"),
            };
            let seen: Vec<(u32, u32, u32)> = self.p.seen[from..].to_vec();
            for (_, code, id) in seen {
                match code {
                    TTN_SHOW => self.out += &format!(" [show {id}]"),
                    TTN_POP => self.out += &format!(" [pop {id}]"),
                    _ => {}
                }
            }
            let shown = self.ctx.shared.borrow().gui.window(self.tip).is_some_and(|w| w.visible);
            self.out += &format!(" {op}->{r} {};", if shown { "shown" } else { "hidden" });
        }
        self.out += "\n";
        user::destroy_window(&self.ctx, &mut self.p, self.tip);
    }

    fn part2(&mut self) {
        self.out += "part 2: TTM_TRACKACTIVATE\n";
        for ops in [
            "on5 on6 off6 offN",
            "on5 on5 offN",
            "onX on5 offN on5 offN",
            "onX pos on5 offN",
            "onX offX on5 offN",
            "on99 on5 offN on5",
            "onN on5 offN on5",
            "on0 on5 offN on5",
            "on5 onX on6 offN on6 offN",
            "on5 on99 on6 offN",
            "on5 off6 offN",
            "on5 offX offN",
            "on5 off5 on6 offN",
            "on6 del6 on5 offN on5 offN",
            "on5 upd5 offN",
            "onX upd5 on5 offN",
            "on5 act0 on6 act1 on6 offN",
            "act0 on5 offN",
        ] {
            self.sequence(ops);
        }
    }

    /// `hit_size`.
    fn hit_size(&mut self, k: u32, wide: bool) -> String {
        let (line, _) = self.hit(k, wide, true, 0);
        let res: u32 = line.split(' ').next().unwrap().parse().unwrap();
        let mut out = format!(" hit{} {res}", if wide { "W" } else { "A" });
        if res != 0 {
            let tv = View::new(&self.p, &TOOLINFO, View::new(&self.p, &HITTESTINFO, STORE).at(4));
            let (id, size, flags) = (tv.get(&mut self.p, TI_ID), tv.get32(&mut self.p, TI_SIZE), tv.get32(&mut self.p, TI_FLAGS));
            out += &format!(" id {id} cbSize {size} flags {flags:#x} {}", &line[line.find(' ').unwrap() + 1..]);
        }
        out + ";"
    }

    fn part3(&mut self) {
        use Text::*;
        self.out += "part 3: sizes, missing resources, empty strings\n";
        self.tip = create_tip(&self.ctx, &mut self.p, TTS_ALWAYSTIP | TTS_NOPREFIX);
        self.send(TTM_SETDELAYTIME, TTDT_INITIAL, 10);
        self.add(1, false, 0, A("ansi"), false);
        self.add(2, true, 0, Raw(999), false);
        self.add(3, false, 0, A(""), true);
        self.add(4, true, 0, W(""), false);
        self.add(5, false, 0, A("ansi"), true);
        let what = ["", "A 'ansi' (parent W)", "W resource 999 (none)", "A '' (parent A)", "W ''", "A 'ansi' (parent A)"];
        for (k, what) in what.iter().enumerate().skip(1) {
            let k = k as u32;
            let flags = self.flags_of(k, true);
            let (w, a) = (self.hit_size(k, true), self.hit_size(k, false));
            self.out += &format!("T{k} {what}: flags {flags};{w}{a}\n");
        }
        self.point(1);
        self.send(0x0113, TIMER_SHOW as u32, 0);
        let shown = self.ctx.shared.borrow().gui.window(self.tip).is_some_and(|w| w.visible);
        self.out += &format!("tip of T1 {}:", if shown { "shown" } else { "hidden" });
        for k in 2..=4 {
            let hit = self.hit_size(k, true);
            self.out += &format!(" T{k}{hit}");
        }
        self.out += "\n";
        self.away();
        user::destroy_window(&self.ctx, &mut self.p, self.tip);
    }
}

#[derive(Clone, Copy)]
enum Text {
    W(&'static str),
    A(&'static str),
    Raw(u64),
    Callback,
}

/// Tool k's rect in the program's window.
fn tool_rect(k: u32) -> Rect {
    let left = 10 + 32 * (k as i32 - 1);
    Rect::new(left, 10, left + 30, 40)
}

/// tip1310.c run in OTW for one build.
fn replay(x64: bool, themed: bool) -> String {
    let (ctx, mut p) = program(if x64 { 8 } else { 4 }, true);
    ctx.shared.borrow_mut().uxtheme.themed = themed;
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(PARENT) {
        w.width = 700;
    }
    // The program's string table: block 7 (ids 96 to 111), 101 "res".
    let mut table = Vec::new();
    for index in 0..16 {
        let units: Vec<u16> = if index == 5 { "res".encode_utf16().collect() } else { Vec::new() };
        table.extend((units.len() as u16).to_le_bytes());
        table.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    }
    crate::win32::user::resource_module(&mut p, HINST, 6, 7, &table);
    p.reply = Some("cb".into());
    let mut probe = Probe { ctx, p, tip: 0, x64, out: String::new(), strings: 0 };
    probe.out += &format!("comctl32 {}, {}-bit\n", if themed { 6 } else { 5 }, if x64 { 64 } else { 32 });
    probe.part1();
    probe.part2();
    probe.part3();
    probe.out += "done\n";
    probe.out
}

/// What differs between runs on Windows, or between Windows' heap and
/// OTW's, taken out of a line of either side: where a 32-bit tool's
/// record is from its text's copy, the record's slots past lParam (the
/// next tool's there), whether a copy made again for the same text lands
/// where the last one was (32-bit version 5's does), what freed memory
/// holds, a tracking tip's width (the font's).
fn plain(line: &str) -> String {
    let mut out = line.to_string();
    if let Some(at) = out.find(", text at ") {
        out.truncate(at);
    }
    if out.starts_with("   at it:") {
        out = out.split(' ').take(3 + 2 + 11).collect::<Vec<_>>().join(" ");
    }
    if out.starts_with("  same text") {
        out = out.replace("own(same)", "own");
    }
    if let Some(at) = out.find("old pointer now ") {
        out.truncate(at + 16);
    }
    let words: Vec<&str> = out.split(' ').collect();
    let mut kept: Vec<&str> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        if i > 0 && words[i - 1] == "shown" && w.trim_end_matches(';').parse::<u32>().is_ok() {
            if w.ends_with(';') {
                let last = kept.pop().unwrap();
                debug_assert_eq!(last, "shown");
                kept.push("shown;");
            }
            continue;
        }
        kept.push(w);
    }
    kept.join(" ")
}

/// #1310 and #1311: `scripts/windows-oracle/tip1310.c` (runs 50978874038
/// and 50979393385, Windows Server 2025 and 2022, comctl32 versions 5
/// and 6, 64-bit and 32-bit, kept as `testdata/tip1310*-windows.txt`):
/// TTM_HITTESTW points lpszText at the tooltip's own UTF-16 copy of a
/// string (an A tool's too), the same until the text changes; the A one
/// copies it into the buffer; a callback, resource id or NULL is given
/// as that, with or without a buffer. TTM_ADDTOOLA and TTM_SETTOOLINFOA
/// put 0x200 in a string tool's flags. A 32-bit TTM_GETCURRENTTOOL
/// without a TTTOOLINFO answers a pointer to the tooltip's record of the
/// tool. TTM_TRACKACTIVATE TRUE does nothing while tracking is on, a
/// refused or unknown tool turning it on with no tool; FALSE ends it.
#[test]
fn texts_flags_records_and_tracking_follow_windows() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for (name, x64, themed, kept) in [
        ("64-bit v5", true, false, include_str!("../testdata/tip1310-windows.txt")),
        ("64-bit v6", true, true, include_str!("../testdata/tip1310v6-windows.txt")),
        ("32-bit v5", false, false, include_str!("../testdata/tip1310x86-windows.txt")),
        ("32-bit v6", false, true, include_str!("../testdata/tip1310x86v6-windows.txt")),
    ] {
        let got = replay(x64, themed);
        let (want, got): (Vec<&str>, Vec<&str>) = (kept.lines().collect(), got.lines().collect());
        for (i, w) in want.iter().enumerate() {
            checked += 1;
            let g = got.get(i).copied().unwrap_or("(none)");
            if plain(w) != plain(g) {
                wrong.push(format!("{name} line {}\n  windows: {w}\n  otw:     {g}", i + 1));
            }
        }
        assert_eq!(got.len(), want.len(), "{name}: lines");
    }
    assert!(checked > 500, "{checked}");
    assert!(wrong.is_empty(), "{} of {checked} lines differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// The tooltip's copy of a tool's text is let go when the text changes
/// and when the tool or the tooltip goes (the program's memory given
/// back), and a new one is made at once, where the old one was not.
#[test]
fn text_copies_are_new_after_a_change_and_freed() {
    let (ctx, mut p) = program(4, true);
    let tip = create_tip(&ctx, &mut p, TTS_ALWAYSTIP);
    let x64 = false;
    crate::win32::nt6::write_text(&mut p, STRINGS, "one", true);
    let ti = |p: &mut Program, text: u64| {
        let _ = p.write_bytes(STORE, &[0u8; 80]);
        let view = View::new(p, &TOOLINFO, STORE);
        view.set(p, TI_SIZE, v2_size(x64));
        view.set(p, TI_HWND, PARENT);
        view.set_wide(p, TI_ID, 1);
        let _ = crate::win32::gdi::write_rect(p, view.at(TI_RECT), Rect::new(0, 0, 10, 10));
        view.set_wide(p, TI_TEXT, text);
    };
    ti(&mut p, u64::from(STRINGS));
    assert_eq!(user::send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, STORE), 1);
    let first = with_tip(&ctx, tip, |t| t.tools[0].copy);
    assert_ne!(first, 0, "made when added");
    assert_eq!(crate::win32::nt6::read_text(&mut p, first, true), "one");
    crate::win32::nt6::write_text(&mut p, STRINGS + 0x40, "one", true);
    ti(&mut p, u64::from(STRINGS + 0x40));
    user::send(&ctx, &mut p, tip, TTM_UPDATETIPTEXTW, 0, STORE);
    let second = with_tip(&ctx, tip, |t| t.tools[0].copy);
    assert!(second != 0 && second != first, "the same text: a new copy");
    assert!(with_tip(&ctx, tip, |t| t.dropped.is_empty()), "the old one freed with the message");
    // A 32-bit TTM_GETCURRENTTOOL's record, then the tool deleted.
    let origin = user::client_screen_origin(&ctx.shared.borrow().gui, PARENT);
    ctx.shared.borrow_mut().gui.cursor = (origin.0 + 5, origin.1 + 5);
    let msg = 0x2_3000;
    crate::win32::x64::write_struct(&mut p, &crate::win32::x64::MSG, msg, &[PARENT, WM_MOUSEMOVE, 0, 5 | (5 << 16)]);
    user::send(&ctx, &mut p, tip, TTM_RELAYEVENT, 0, msg);
    let record = user::send(&ctx, &mut p, tip, TTM_GETCURRENTTOOLW, 0, 0);
    assert_eq!(record, with_tip(&ctx, tip, |t| t.tools[0].record));
    assert_eq!(View::new(&p, &TOOLINFO, record).get(&mut p, TI_TEXT), u64::from(second), "its lpszText the copy");
    ti(&mut p, 0);
    user::send(&ctx, &mut p, tip, TTM_DELTOOLW, 0, STORE);
    assert_eq!(with_tip(&ctx, tip, |t| (t.tools.len(), t.dropped.len())), (0, 0));
}
