//! Two processes (#1537, #1536): what a window of another process gets
//! for the messages the table copies, and what its sender gets back,
//! against `testdata/xmsg1537-windows.txt` (scripts/windows-oracle/
//! xmsg1537.c, Windows Server 2022, run 51262073333: a 64-bit sender and
//! child; `xmsg1537-x86-x64-windows.txt` and `-x64-x86-` between a 32-bit
//! and a 64-bit one). The child's windows again: `pw`, of a Unicode
//! procedure, and `pa`, of an ANSI one, that log what they get and answer
//! a text "Rply\xe9 1537" as the probe's did.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestWindow;

const ORACLE: &str = include_str!("../testdata/xmsg1537-windows.txt");
const X86_TO_X64: &str = include_str!("../testdata/xmsg1537-x86-x64-windows.txt");
const X64_TO_X86: &str = include_str!("../testdata/xmsg1537-x64-x86-windows.txt");

const PROC_W: u32 = 0x0040_1000;
const PROC_A: u32 = 0x0040_2000;
const MSG: u32 = 0xA000;
const OUT: u32 = 0xB000;
const TEXT_W: u32 = 0x2_B000;
const TEXT_A: u32 = 0x2_B100;
const BUFFER: u32 = 0x2_B400;
const BLOCK: u32 = 0x2_B800;

/// What a window got: who, the message, wParam, what lParam held (a text,
/// a room, dwords) or its value.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Got {
    who: &'static str,
    message: u32,
    lparam: u32,
    seen: String,
}

type Seen = Rc<RefCell<Vec<Got>>>;

struct Program {
    ctx: ApiContext,
    bytes: Sparse,
    names: Vec<(u32, &'static str)>,
    seen: Seen,
    x64: bool,
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        // (Nothing below 64K or above 256M: the probe's bad pointers.)
        if !(0x1_0000..0x1000_0000).contains(&va) {
            return None;
        }
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }
    fn current_thread(&self) -> u32 {
        1
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.guest(func, &wide).map(|value| value as u32)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.guest(func, args)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.guest(func as u32, args)
    }
}

/// The probe's window's answer.
const REPLY: &str = "Rply\u{e9} 1537";

impl Program {
    /// Process `pid` with `windows` (name, Unicode, class, style).
    fn new(pid: u32, x64: bool, windows: &[(&'static str, bool, &str, u32)], seen: Seen) -> Self {
        let ctx = ApiContext::default();
        let mut names = Vec::new();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.pid = pid;
            shared.main_thread = 1;
            shared.gui.unicode_procs.insert(PROC_W);
            for (n, &(name, wide, class, style)) in windows.iter().enumerate() {
                let hwnd = kobj::window_slot(pid) << kobj::HWND_SLOT_SHIFT | (0x1000 + 0x10 * n as u32);
                shared.gui.windows.push(GuestWindow { hwnd, thread: 1, class: class.into(), style, wndproc: if wide { PROC_W } else { PROC_A }, ..Default::default() });
                kobj::with(|k| k.add_window(hwnd, pid));
                names.push((hwnd, name));
            }
        }
        Program { ctx, bytes: Sparse::new(if x64 { 8 } else { 4 }), names, seen, x64 }
    }

    fn hwnd(&self, name: &str) -> u32 {
        self.names.iter().find(|n| n.1 == name).unwrap().0
    }

    fn api(&mut self, name: &'static str, args: &[u64]) -> u64 {
        let ctx = self.ctx.clone();
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let outcome = crate::win32::x64::with_whole(&ctx, args, || crate::win32::dispatch_forwarded(&ctx, self, "USER32.dll", ImportName::named(name), &narrow, 0));
        u64::from(outcome.unwrap_or_else(|| panic!("{name} not handled")).value)
    }

    fn units(&mut self, at: u32, wide: bool, n: usize) -> Vec<u16> {
        let unit = if wide { 2 } else { 1 };
        let bytes = self.read_bytes(at, n * unit).unwrap_or_default();
        bytes.chunks(unit).map(|c| if wide { u16::from_le_bytes([c[0], c[1]]) } else { u16::from(c[0]) }).collect()
    }

    /// The probe's window procedure.
    fn guest(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        let (hwnd, message, wparam, lparam) = (args[0] as u32, args[1] as u32, args[2] as u32, args[3] as u32);
        let wide = func == PROC_W;
        let who = self.names.iter().find(|n| n.0 == hwnd)?.1;
        if who.ends_with("67") {
            return Some(self.round_1567(who, wide, message, args[2], args[3]));
        }
        let (seen, result) = match carry(message) {
            _ if matches!(message, WM_GETTEXTLENGTH | LB_GETTEXTLEN | CB_GETLBTEXTLEN) => (String::new(), 10),
            Carry::Text | Carry::ListText if lparam >= 0x10000 => {
                let units: Vec<u16> = self.units(lparam, wide, 64).into_iter().take_while(|&u| u != 0).collect();
                (String::from_utf16_lossy(&units), 0x31)
            }
            Carry::TextOut(_) => {
                let room = match message {
                    LB_GETTEXT | CB_GETLBTEXT => 11,
                    EM_GETLINE => self.read_bytes(lparam, 2).map_or(0, |b| u32::from(u16::from_le_bytes([b[0], b[1]]))),
                    _ => wparam,
                };
                let n = room.saturating_sub(1).min(10);
                let reply: Vec<u16> = REPLY.encode_utf16().take(n as usize).chain([0]).collect();
                let bytes: Vec<u8> = if wide { reply.iter().flat_map(|u| u.to_le_bytes()).collect() } else { reply.iter().map(|&u| u as u8).collect() };
                if room > 0 {
                    self.write_bytes(lparam, &bytes)?;
                }
                (format!("cap={room}"), u64::from(n))
            }
            Carry::Struct(..) => {
                let words: Vec<String> = (0..10).map(|i| format!("{:08x}", self.bytes.read_u32(lparam + 4 * i).unwrap_or(0))).collect();
                (words.join(" "), 0x77)
            }
            _ => (String::new(), 0x55),
        };
        self.seen.borrow_mut().push(Got { who, message, lparam, seen });
        Some(result)
    }

    /// The thread looks for messages until there is none.
    fn looks(&mut self) {
        let msg = u64::from(MSG);
        while self.api("PeekMessageW", &[msg, 0, 0, 0, 1]) != 0 {
            self.api("DispatchMessageW", &[msg]);
        }
    }
}

/// The probe's sender and child: `pw`, `pa`, an owner-drawn list box
/// without strings (`lbo`) and one of a list box with them (`lbos`).
fn two_processes(sender_x64: bool, child_x64: bool) -> (Program, Program, Seen) {
    let (p, q) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let seen = Seen::default();
    let mut sender = Program::new(p, sender_x64, &[("own", true, "own", 0)], seen.clone());
    // LBS_OWNERDRAWFIXED, and with LBS_HASSTRINGS.
    let child = Program::new(q, child_x64, &[("pw", true, "x1537w", 0), ("pa", false, "x1537a", 0), ("lbo", true, "ListBox", 0x10), ("lbos", true, "ListBox", 0x50)], seen.clone());
    let wide: Vec<u8> = "Item\u{e9} 1537".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    sender.write_bytes(TEXT_W, &wide).unwrap();
    sender.write_bytes(TEXT_A, b"Item\xe9 1537\0").unwrap();
    (sender, child, seen)
}

fn end(sender: Program, child: Program) {
    for program in [sender, child] {
        let pid = program.ctx.shared.borrow().pid;
        kobj::with(|k| k.end(pid, 0));
    }
}

/// Send as the probe's sender did (SendMessageTimeout from another
/// process): the message carried, the child looking for messages, the
/// answer taken and what came back written into the sender.
fn send(sender: &mut Program, child: &mut Program, to: &str, wide: bool, message: u32, wparam: u32, lparam: u32) -> Reply {
    send_whole(sender, child, to, wide, message, u64::from(wparam), u64::from(lparam))
}

/// `send` of a 64-bit sender's wParam and lParam whole (EM_SETSEL's -1).
fn send_whole(sender: &mut Program, child: &mut Program, to: &str, wide: bool, message: u32, whole_w: u64, whole_l: u64) -> Reply {
    let (from, target) = (sender.ctx.shared.borrow().pid, child.ctx.shared.borrow().pid);
    let x64 = sender.x64;
    let (wparam, lparam) = (whole_w as u32, whole_l as u32);
    let data = marshal(message, wparam, lparam, wide, x64, &mut |at, len| sender.read_bytes(at, len as usize));
    let hwnd = child.hwnd(to);
    let id = deliver_to(target, Message { id: 0, high: ((whole_w >> 32) as u32, (whole_l >> 32) as u32), from, thread: 1, hwnd, message, wparam, lparam, wide, kind: Kind::Sent, data });
    child.looks();
    let reply = take_answer(id).expect("answered");
    if let Some(data) = &reply.data {
        write_back(message, wparam, lparam, data, x64, sender);
    }
    reply
}

/// A text as the probe printed it ("Item\u00e9 1537", "\0", "\xe9").
fn printed(text: &str) -> Vec<u16> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("\\0") {
            out.push(0);
            rest = after;
        } else if let Some(after) = rest.strip_prefix("\\u") {
            out.push(u16::from_str_radix(&after[..4], 16).unwrap());
            rest = &after[4..];
        } else if let Some(after) = rest.strip_prefix("\\x") {
            out.push(u16::from_str_radix(&after[..2], 16).unwrap());
            rest = &after[2..];
        } else {
            let c = rest.chars().next().unwrap();
            out.push(c as u16);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// The text quoted after `prefix` (`lp=other "`, `out="`) in `line`.
fn quoted<'a>(line: &'a str, prefix: &str) -> &'a str {
    line.split(prefix).nth(1).and_then(|rest| rest.split('"').next()).unwrap_or_else(|| panic!("{prefix} in {line}"))
}

/// The probe's lines for `name` sent from `side` to `target`: the
/// window's lines before it and the sender's.
fn lines(name: &str, side: &str, target: &str) -> (Vec<&'static str>, &'static str) {
    let all: Vec<&str> = ORACLE.lines().take_while(|l| !l.starts_with("-- plain windows:")).collect();
    let at = all.iter().position(|l| l.starts_with(&format!("send {name} to {target} by {side} "))).unwrap_or_else(|| panic!("{name} {side} {target}"));
    let got = all[..at].iter().rev().take_while(|l| l.starts_with("  ")).copied().collect::<Vec<_>>().into_iter().rev().collect();
    (got, all[at])
}

const TEXTS: [(&str, u32); 16] = [
    ("WM_SETTEXT", WM_SETTEXT),
    ("LB_ADDSTRING", LB_ADDSTRING),
    ("LB_INSERTSTRING", LB_INSERTSTRING),
    ("LB_FINDSTRING", LB_FINDSTRING),
    ("LB_FINDSTRINGEXACT", LB_FINDSTRINGEXACT),
    ("LB_SELECTSTRING", LB_SELECTSTRING),
    ("LB_DIR", LB_DIR),
    ("LB_ADDFILE", LB_ADDFILE),
    ("CB_ADDSTRING", CB_ADDSTRING),
    ("CB_INSERTSTRING", CB_INSERTSTRING),
    ("CB_FINDSTRING", CB_FINDSTRING),
    ("CB_FINDSTRINGEXACT", CB_FINDSTRINGEXACT),
    ("CB_SELECTSTRING", CB_SELECTSTRING),
    ("CB_DIR", CB_DIR),
    ("EM_REPLACESEL", EM_REPLACESEL),
    ("WM_SETTINGCHANGE", WM_SETTINGCHANGE),
];

/// Every text the table copies, from a W and an A sender to a Unicode and
/// an ANSI window: each window gets it whole in its own form, as the
/// probe's windows did (an A sender's 0xE9 as U+00E9, a W sender's U+00E9
/// as 0xE9).
#[test]
fn a_sent_text_reaches_the_other_processs_window_in_its_form() {
    let (mut sender, mut child, seen) = two_processes(true, true);
    for (name, message) in TEXTS {
        for (wide, side) in [(true, "W"), (false, "A")] {
            for target in ["pw", "pa"] {
                let (got, _) = lines(name, side, target);
                let want = String::from_utf16_lossy(&printed(quoted(got[0], "lp=other \"")));
                let reply = send(&mut sender, &mut child, target, wide, message, 0, if wide { TEXT_W } else { TEXT_A });
                assert_eq!(reply.result, 0x31, "{name} {side} {target}");
                let got = std::mem::take(&mut *seen.borrow_mut());
                assert_eq!(got.len(), 1, "{name} {side} {target}: {got:?}");
                assert_eq!((got[0].who, got[0].message, got[0].seen.as_str()), (target, message, want.as_str()), "{name} {side} {target}");
            }
        }
    }
    end(sender, child);
}

/// The texts answered: the window gets a buffer of the room Windows gives
/// (WM_GETTEXT's and WM_ASKCBFORMATNAME's wParam, EM_GETLINE's first WORD,
/// for LB_GETTEXT and CB_GETLBTEXT what LB_GETTEXTLEN and CB_GETLBTEXTLEN,
/// asked first, said and one), and the sender's buffer gets the text up to
/// its end, the rest of it as it was ('Z's), as on Windows.
#[test]
fn a_text_answered_comes_back_up_to_its_end() {
    let (mut sender, mut child, seen) = two_processes(true, true);
    for (name, message, wparam) in [("WM_GETTEXT", WM_GETTEXT, 20), ("LB_GETTEXT", LB_GETTEXT, 0), ("CB_GETLBTEXT", CB_GETLBTEXT, 0), ("EM_GETLINE", EM_GETLINE, 0), ("WM_ASKCBFORMATNAME", WM_ASKCBFORMATNAME, 20)] {
        for (wide, side, target) in [(true, "W", "pw"), (false, "A", "pa")] {
            let (got, send_line) = lines(name, side, target);
            sender.write_bytes(BUFFER, &[b'Z'; 64]).unwrap();
            if message == EM_GETLINE {
                sender.write_bytes(BUFFER, &[20, 0]).unwrap();
            }
            let reply = send(&mut sender, &mut child, target, wide, message, wparam, BUFFER);
            assert_eq!(reply.result.to_string(), word(send_line, "res"), "{send_line}");
            let out = sender.units(BUFFER, wide, 14);
            assert_eq!(out, printed(quoted(send_line, "out=\"")), "{send_line}");
            // What the window was asked, in turn.
            let asked: Vec<(u32, String)> = std::mem::take(&mut *seen.borrow_mut()).into_iter().map(|g| (g.message, g.seen)).collect();
            let windows: Vec<(u32, String)> = got
                .iter()
                .map(|l| {
                    let asked = l.split_whitespace().nth(2).unwrap();
                    let number = match asked {
                        "LB_GETTEXTLEN" => LB_GETTEXTLEN,
                        "CB_GETLBTEXTLEN" => CB_GETLBTEXTLEN,
                        _ => message,
                    };
                    (number, if asked == name { word(l, "cap").to_string() } else { String::new() })
                })
                .map(|(m, cap)| (m, if cap.is_empty() { cap } else { format!("cap={cap}") }))
                .collect();
            assert_eq!(asked, windows, "{name} {side} {target}");
        }
    }
    end(sender, child);
}

fn word<'a>(line: &'a str, key: &str) -> &'a str {
    line.split_whitespace().find_map(|w| w.strip_prefix(key).and_then(|w| w.strip_prefix('='))).unwrap_or_else(|| panic!("{key} in {line:?}"))
}

/// An owner-drawn list box without LBS_HASSTRINGS takes a list string's
/// lParam as the value it is (the probe's `lbo` kept the sender's pointer
/// and 0x12345678 as item data); one with it gets the text; a window of
/// another class does not get a value that is no text at all (0, not
/// delivered).
#[test]
fn an_owner_drawn_list_without_strings_gets_the_value() {
    let (mut sender, mut child, seen) = two_processes(true, true);
    for (lparam, what) in [(TEXT_W, "a pointer of the sender's"), (0x1234_5678, "a value")] {
        let reply = send(&mut sender, &mut child, "lbo", true, LB_ADDSTRING, 0, lparam);
        assert!(!reply.refused, "{what}");
        let got = std::mem::take(&mut *seen.borrow_mut());
        assert_eq!((got.len(), got[0].lparam), (1, lparam), "{what}: as it is");
    }
    send(&mut sender, &mut child, "lbos", true, LB_ADDSTRING, 0, TEXT_W);
    assert_eq!(seen.borrow()[0].seen, "Item\u{e9} 1537", "with LBS_HASSTRINGS: the text");
    seen.borrow_mut().clear();
    for target in ["pw", "lbos"] {
        let reply = send(&mut sender, &mut child, target, true, LB_ADDSTRING, 0, 0x1234);
        assert!(reply.refused, "{target}");
    }
    assert!(seen.borrow().is_empty(), "nothing delivered");
    let line = ORACLE.lines().find(|l| l.starts_with("send LB_ADDSTRING to pw by W wp=0 lp=1234:")).unwrap();
    assert_eq!((word(line, "ok"), word(line, "err")), ("0", "0"));
    end(sender, child);
}

/// #1536: WM_HELP's HELPINFO from a 32-bit to a 64-bit process's window
/// and back the other way: laid out for the window, 40 or 28 bytes with
/// cbSize to match, as the probe's windows got it.
#[test]
fn help_info_is_laid_out_for_the_receiving_process() {
    for (text, sender_x64) in [(X86_TO_X64, false), (X64_TO_X86, true)] {
        let (mut sender, mut child, seen) = two_processes(sender_x64, !sender_x64);
        let block: Vec<u8> = (0..32u32).map(|i| if i == 0 { if sender_x64 { 40 } else { 28 } } else { 0x1111_0000 + i }).flat_map(u32::to_le_bytes).collect();
        sender.write_bytes(BLOCK, &block).unwrap();
        send(&mut sender, &mut child, "pw", true, WM_HELP, 0, BLOCK);
        let line = text.lines().find(|l| l.starts_with("  pw got WM_HELP ")).unwrap();
        let words: Vec<&str> = line.split("lp=other [").nth(1).unwrap().split(']').next().unwrap().split_whitespace().collect();
        let size = if sender_x64 { 7 } else { 10 };
        let got = std::mem::take(&mut *seen.borrow_mut());
        let ours: Vec<&str> = got[0].seen.split_whitespace().take(size).collect();
        assert_eq!(ours, words[..size], "sender x64={sender_x64}");
        end(sender, child);
    }
}

/// The guard: a structure sent to a window of the sender's own process is
/// not copied: the window gets the sender's pointer itself. (A text goes
/// through OTW's own copy of a program's text, `unicode::messages`, as
/// before #1537.)
#[test]
fn a_message_to_a_window_of_ones_own_process_is_not_copied() {
    let (sender, mut child, seen) = two_processes(true, true);
    let pw = u64::from(child.hwnd("pw"));
    let wide: Vec<u8> = "own\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    child.write_bytes(TEXT_W, &wide).unwrap();
    child.write_bytes(BLOCK, &[0; 64]).unwrap();
    for (message, lparam) in [(LB_GETITEMRECT, BLOCK), (WM_HELP, BLOCK), (WM_WINDOWPOSCHANGING, BLOCK), (EM_GETSEL, BLOCK), (WM_COPYDATA, BLOCK)] {
        child.api("SendMessageW", &[pw, u64::from(message), 0, u64::from(lparam)]);
        let got = std::mem::take(&mut *seen.borrow_mut());
        assert_eq!(got.iter().map(|g| g.lparam).collect::<Vec<_>>(), [lparam], "{message:#x}: the pointer itself");
    }
    end(sender, child);
}

/// What SendMessageTimeout refuses, as on Windows: WM_CREATE and
/// WM_NCCREATE (0, ERROR_ACCESS_DENIED), a pointer that cannot be read
/// (0, the last error as it was); WM_MDICREATE is answered 0 without
/// reaching the window. Posted LB_DIR goes, posted LB_ADDFILE does not.
#[test]
fn what_cannot_be_copied_is_refused_as_windows_refuses_it() {
    let (mut sender, mut child, seen) = two_processes(true, true);
    let pw = u64::from(child.hwnd("pw"));
    sender.write_bytes(BLOCK, &[0x11; 128]).unwrap();
    let call = |sender: &mut Program, name: &'static str, message: u32, lparam: u64| {
        sender.ctx.shared.borrow_mut().last_error = 0;
        sender.write_bytes(OUT, &[0xEE; 8]).unwrap();
        let r = if name.starts_with("SendMessageTimeout") { sender.api(name, &[pw, u64::from(message), 0, lparam, 0, 3000, u64::from(OUT)]) } else { sender.api(name, &[pw, u64::from(message), 0, lparam]) };
        (r, sender.ctx.shared.borrow().last_error, sender.bytes.read_u32(OUT))
    };
    for name in ["WM_CREATE", "WM_NCCREATE", "WM_MDICREATE"] {
        let line = ORACLE.lines().find(|l| l.starts_with(&format!("send {name} to pw by W"))).unwrap();
        let message = match name {
            "WM_CREATE" => WM_CREATE,
            "WM_NCCREATE" => WM_NCCREATE,
            _ => WM_MDICREATE,
        };
        let (r, error, result) = call(&mut sender, "SendMessageTimeoutW", message, u64::from(BLOCK));
        assert_eq!((r.to_string(), error.to_string()), (word(line, "ok").to_string(), word(line, "err").to_string()), "{line}");
        if r == 1 {
            assert_eq!(result, Some(0), "{line}: answered 0");
        }
    }
    for (name, message) in [("WM_SETTEXT", WM_SETTEXT), ("WM_GETTEXT", WM_GETTEXT), ("LB_GETITEMRECT", LB_GETITEMRECT)] {
        let line = ORACLE.lines().find(|l| l.starts_with(&format!("send {name} to pw by ")) && l.contains("lp=12345678")).unwrap();
        let function = if line.contains(" by W ") { "SendMessageTimeoutW" } else { "SendMessageTimeoutA" };
        let (r, error, _) = call(&mut sender, function, message, 0x1234_5678);
        assert_eq!((r.to_string(), error.to_string()), (word(line, "ok").to_string(), word(line, "err").to_string()), "{line}");
    }
    for (name, message) in [("LB_DIR", LB_DIR), ("LB_ADDFILE", LB_ADDFILE), ("WM_GETTEXTLENGTH", WM_GETTEXTLENGTH), ("WM_ERASEBKGND", WM_ERASEBKGND), ("WM_PAINT", WM_PAINT)] {
        let line = ORACLE.lines().find(|l| l.starts_with(&format!("post {name} to pw:"))).unwrap();
        let (r, error, _) = call(&mut sender, "PostMessageW", message, u64::from(TEXT_W));
        assert_eq!((r.to_string(), error.to_string()), (word(line, "r").to_string(), word(line, "err").to_string()), "{line}");
    }
    child.looks();
    // No refused send was left waiting for the window, nor WM_MDICREATE.
    let got: Vec<u32> = std::mem::take(&mut *seen.borrow_mut()).into_iter().map(|g| g.message).collect();
    assert!(!got.iter().any(|m| [WM_CREATE, WM_NCCREATE, WM_MDICREATE, WM_SETTEXT, WM_GETTEXT, LB_GETITEMRECT].contains(m)), "nothing refused reached the window: {got:x?}");
    end(sender, child);
}

// ── #1567: a length or a selection asked by a sender of the other form ──

/// scripts/windows-oracle/xmsg1537.c round 1567 (Windows Server 2022, run
/// 51291072874, 2025 the same): `L` lines sent within the sender's
/// process, `C` lines to the child's windows; the two agree.
const ROUND_1567: &str = include_str!("../testdata/xmsg1537-r1567-windows.txt");

/// The round's texts, as the probe's `r67_texts`.
const TEXTS_1567: [&str; 4] = ["Hello 1567", "Caf\u{e9} \u{e0}\u{fc}", "\u{65e5}\u{672c}\u{8a9e} \u{17c}", "A\u{1F600}B\u{e9}Z"];

std::thread_local! {
    /// The round's text of the moment: UTF-16, and in the code page as the
    /// probe's `fill` line has it.
    static TEXT_1567: RefCell<(Vec<u16>, Vec<u8>)> = RefCell::default();
}

impl Program {
    /// The probe's `pw67` and `pa67`: they log what reaches them as the
    /// probe printed it, hold the text of the moment in their own form,
    /// answer a length with its count, EM_GETSEL and CB_GETEDITSEL with 2
    /// and 5, the rest with 5 (wParam and lParam whole, as a 64-bit
    /// procedure gets them: EM_SETSEL's -1, #1589).
    fn round_1567(&mut self, who: &'static str, wide: bool, message: u32, whole_w: u64, whole_l: u64) -> u64 {
        let (wparam, lparam) = (whole_w as u32, whole_l as u32);
        let own: Vec<u16> = TEXT_1567.with(|t| if wide { t.borrow().0.clone() } else { t.borrow().1.iter().map(|&b| u16::from(b)).collect() });
        let n = own.len() as u32;
        let put = |program: &mut Program, at: u32, units: &[u16]| {
            let bytes: Vec<u8> = if wide { units.iter().flat_map(|u| u.to_le_bytes()).collect() } else { units.iter().map(|&u| u as u8).collect() };
            program.write_bytes(at, &bytes).unwrap();
        };
        let (seen, result) = match message {
            WM_GETTEXT => {
                let k = if wparam == 0 { 0 } else { n.min(wparam - 1) };
                if wparam != 0 && lparam != 0 {
                    put(self, lparam, &own[..k as usize].iter().copied().chain([0]).collect::<Vec<_>>());
                }
                (format!("cap={wparam}"), u64::from(k))
            }
            LB_GETTEXT | CB_GETLBTEXT => {
                put(self, lparam, &own.iter().copied().chain([0]).collect::<Vec<_>>());
                (format!("wp={wparam:x}"), u64::from(n))
            }
            WM_GETTEXTLENGTH | LB_GETTEXTLEN | CB_GETLBTEXTLEN => (format!("wp={wparam:x} lp={lparam:x}"), u64::from(n)),
            EM_GETSEL | CB_GETEDITSEL => {
                for (at, value) in [(wparam, 2u32), (lparam, 5)] {
                    if at != 0 {
                        self.write_u32(at, value).unwrap();
                    }
                }
                (format!("wp={} lp={}", if wparam != 0 { "p" } else { "0" }, if lparam != 0 { "p" } else { "0" }), 5 << 16 | 2)
            }
            _ => (format!("wp={whole_w:x} lp={whole_l:x}"), 5),
        };
        self.seen.borrow_mut().push(Got { who, message, lparam, seen: format!("{who} got {} {seen}", name_1567(message)) });
        result
    }
}

fn name_1567(message: u32) -> &'static str {
    match message {
        WM_GETTEXTLENGTH => "WM_GETTEXTLENGTH",
        WM_GETTEXT => "WM_GETTEXT",
        LB_GETTEXTLEN => "LB_GETTEXTLEN",
        LB_GETTEXT => "LB_GETTEXT",
        CB_GETLBTEXTLEN => "CB_GETLBTEXTLEN",
        CB_GETLBTEXT => "CB_GETLBTEXT",
        EM_GETSEL => "EM_GETSEL",
        0x00B1 => "EM_SETSEL",
        0x00C1 => "EM_LINELENGTH",
        0x00BB => "EM_LINEINDEX",
        0x00C9 => "EM_LINEFROMCHAR",
        0x00D5 => "EM_GETLIMITTEXT",
        CB_GETEDITSEL => "CB_GETEDITSEL",
        0x0142 => "CB_SETEDITSEL",
        _ => "?",
    }
}

fn number_1567(name: &str) -> u32 {
    (0..0x200).find(|&m| name_1567(m) == name).unwrap_or_else(|| panic!("{name}"))
}

/// Every message of round 1567 sent to the child's plain windows (`C`
/// lines), for each text, from a W and an A sender to the Unicode `pw67`
/// and the ANSI `pa67`: what reaches the window, in turn (a sender of the
/// other form's length: the length, then the text; its selection: the
/// selection with two DWORDs, the length, the text, the text again in
/// the sender's form), the answer (EM_GETSEL's MAKELONG(2, 5) taken as
/// one position: the text's count) and the sender's DWORDs, as on
/// Windows; the other form's EM_SETSEL: the text asked first, the
/// positions converted (#1589); a same-form EM_GETSEL or CB_GETEDITSEL
/// without DWORDs: the window gets two all the same (#1608).
#[test]
fn a_length_or_a_selection_is_counted_in_the_senders_form() {
    let (p, q) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let seen = Seen::default();
    let mut sender = Program::new(p, true, &[("own", true, "own", 0)], seen.clone());
    let mut child = Program::new(q, true, &[("pw67", true, "x1567w", 0), ("pa67", false, "x1567a", 0)], seen.clone());
    let replayed = replay_1567("C", &seen, &mut |target, wide, message, wparam, lparam| {
        fill_dwords(&mut sender);
        let reply = send(&mut sender, &mut child, target, wide, message, wparam, lparam);
        (u64::from(reply.result), dwords(&mut sender))
    });
    assert!(replayed > 150, "{replayed} lines replayed");
    end(sender, child);
}

/// One process (#1588): the `L` lines of round 1567 to the plain windows,
/// sent as the probe sent them (SendMessageTimeoutW and A) to the
/// program's own windows: what reaches the window and what the sender
/// gets are the `C` lines' (the same function counts them), and a sender
/// of the window's own form gets its answer as it is, asked nothing more.
#[test]
fn a_length_or_a_selection_is_counted_in_the_senders_form_in_one_process() {
    let p = kobj::with(|k| k.new_pid(1, false));
    let seen = Seen::default();
    let mut program = Program::new(p, true, &[("pw67", true, "x1567w", 0), ("pa67", false, "x1567a", 0)], seen.clone());
    let replayed = replay_1567("L", &seen, &mut |target, wide, message, wparam, lparam| {
        fill_dwords(&mut program);
        (own_send(&mut program, target, wide, message, u64::from(wparam), u64::from(lparam)), dwords(&mut program))
    });
    assert!(replayed > 150, "{replayed} lines replayed");
    kobj::with(|k| k.end(p, 0));
}

/// EM_GETSEL and CB_GETEDITSEL to a window of the sender's form in its
/// own thread (edit1606.c round h1608, run 51331665017, #1608):
/// SendMessage gives the window what the sender gave (0, or the sender's
/// own DWORD); SendMessageTimeout gives it two DWORDs of its own, next to
/// each other, also for one the sender gave, and the sender's given one
/// gets what the window wrote there; either way the sender gets the
/// window's answer.
#[test]
fn a_same_form_selection_reaches_the_window_as_send_message_or_send_message_timeout_gives_it() {
    let p = kobj::with(|k| k.new_pid(1, false));
    let seen = Seen::default();
    let mut program = Program::new(p, true, &[("pw67", true, "x1567w", 0), ("pa67", false, "x1567a", 0)], seen.clone());
    for (target, wide) in [("pw67", true), ("pa67", false)] {
        for message in [EM_GETSEL, CB_GETEDITSEL] {
            let hwnd = u64::from(program.hwnd(target));
            for (wparam, lparam, got) in [(0, 0, "wp=0 lp=0"), (BUFFER, 0, "wp=p lp=0"), (0, BUFFER + 4, "wp=0 lp=p")] {
                fill_dwords(&mut program);
                let name = if wide { "SendMessageW" } else { "SendMessageA" };
                assert_eq!(program.api(name, &[hwnd, u64::from(message), u64::from(wparam), u64::from(lparam)]), 5 << 16 | 2);
                let asked: Vec<String> = std::mem::take(&mut *seen.borrow_mut()).into_iter().map(|g| g.seen).collect();
                assert_eq!(asked, vec![format!("{target} got {} {got}", name_1567(message))]);
                let (start, end) = dwords(&mut program);
                assert_eq!((start, end), (if wparam != 0 { 2 } else { 0x3333_0000 }, if lparam != 0 { 5 } else { 0x4444_0000 }));
                fill_dwords(&mut program);
                assert_eq!(own_send(&mut program, target, wide, message, u64::from(wparam), u64::from(lparam)), 5 << 16 | 2);
                let asked: Vec<String> = std::mem::take(&mut *seen.borrow_mut()).into_iter().map(|g| g.seen).collect();
                assert_eq!(asked, vec![format!("{target} got {} wp=p lp=p", name_1567(message))]);
                assert_eq!(dwords(&mut program), (start, end), "the sender's given DWORD filled, the other left");
            }
        }
    }
    kobj::with(|k| k.end(p, 0));
}

/// The probe's sender's two DWORDs (`replay_1567`'s pointers) before a
/// send: 0x33330000 and 0x44440000.
fn fill_dwords(program: &mut Program) {
    program.write_bytes(BUFFER, &[0x00, 0x00, 0x33, 0x33, 0x00, 0x00, 0x44, 0x44]).unwrap();
}

/// The sender's two DWORDs after a send.
fn dwords(program: &mut Program) -> (u32, u32) {
    (program.bytes.read_u32(BUFFER).unwrap(), program.bytes.read_u32(BUFFER + 4).unwrap())
}

/// SendMessageTimeoutW or A (`wide`) to `program`'s own window `to`, as
/// the probe's `L` lines sent them (wParam and lParam whole): the result.
fn own_send(program: &mut Program, to: &str, wide: bool, message: u32, wparam: u64, lparam: u64) -> u64 {
    let hwnd = u64::from(program.hwnd(to));
    let name = if wide { "SendMessageTimeoutW" } else { "SendMessageTimeoutA" };
    program.bytes.write_u32(OUT, 0).unwrap();
    program.bytes.write_u32(OUT + 4, 0).unwrap();
    assert_eq!(program.api(name, &[hwnd, u64::from(message), wparam, lparam, 0, 5000, u64::from(OUT)]), 1);
    u64::from(program.bytes.read_u32(OUT).unwrap())
}

/// Round 1567's `place` lines ("L", "C") to the plain windows `pw67` and
/// `pa67`, for each text, from a W and an A sender: `send(target, wide,
/// message, wParam, lParam)` sends one and gives its result and the
/// sender's two DWORDs (BUFFER, BUFFER + 4, as `dwords` fills them);
/// what reached the window (`seen`) must be the window's
/// lines before it (a same-form EM_GETSEL or CB_GETEDITSEL without
/// DWORDs too: SendMessageTimeout gives the window two all the same,
/// #1608). The lines replayed.
fn replay_1567(place: &str, seen: &Seen, send: &mut dyn FnMut(&str, bool, u32, u32, u32) -> (u64, (u32, u32))) -> usize {
    let (fill, got_at, send_at) = (format!("r67 {place} fill "), format!("  {place} "), format!("r67 {place} send "));
    let lines: Vec<&str> = ROUND_1567.lines().skip_while(|l| !l.starts_with(&format!("{fill}0"))).take_while(|l| place == "C" || !l.starts_with("r67 C fill 0")).collect();
    let (mut replayed, mut got) = (0, Vec::new());
    seen.borrow_mut().clear();
    for line in lines {
        if let Some(rest) = line.strip_prefix(fill.as_str()) {
            let k: usize = rest.split_whitespace().next().unwrap().parse().unwrap();
            let ansi: Vec<u8> = printed(quoted(line, " a=\"")).into_iter().map(|u| u as u8).collect();
            assert_eq!(word(line, "acp"), "1252");
            TEXT_1567.with(|t| *t.borrow_mut() = (TEXTS_1567[k].encode_utf16().collect(), ansi));
            continue;
        }
        if let Some(rest) = line.strip_prefix(got_at.as_str()) {
            got.push(rest.to_string());
            continue;
        }
        let Some(rest) = line.strip_prefix(send_at.as_str()) else { continue };
        let want = std::mem::take(&mut got);
        let words: Vec<&str> = rest.split_whitespace().collect();
        let (name, target, side) = (words[0], words[2], words[4]);
        if !target.ends_with("67") || !target.starts_with('p') {
            continue;
        }
        let wide = side == "W";
        let message = number_1567(name);
        let pointers = word(line, "wp") == "p";
        let value = |key: &str| u32::from_str_radix(word(line, key).trim_end_matches(':'), 16).unwrap();
        let (wparam, lparam) = if pointers { (BUFFER, BUFFER + 4) } else { (value("wp"), value("lp")) };
        let (result, (start, end)) = send(target, wide, message, wparam, lparam);
        assert_eq!(result.to_string(), word(line, "res"), "{line}");
        if pointers {
            assert_eq!(format!("{start:08x} {end:08x}"), format!("{} {}", word(line, "w"), word(line, "l")), "{line}");
        }
        let asked: Vec<String> = std::mem::take(&mut *seen.borrow_mut()).into_iter().map(|g| g.seen).collect();
        assert_eq!(asked, want, "{line}");
        replayed += 1;
    }
    replayed
}

/// The control: within one process Windows asks and answers the same
/// (`L` lines but the stale last errors are `C` lines).
#[test]
fn round_1567_answers_the_same_in_one_process_and_across_two() {
    let side = |place: &str| -> Vec<String> {
        let start = format!("r67 {place} fill 0");
        ROUND_1567
            .lines()
            .skip_while(|l| !l.starts_with(&start))
            .take_while(|l| place == "C" || !l.starts_with("r67 C fill 0"))
            .filter(|l| l.starts_with("r67 ") || l.starts_with("  "))
            .map(|l| l.replacen(&format!(" {place} "), " X ", 1).split(" err=").next().unwrap().to_string())
            .collect()
    };
    let (local, child) = (side("L"), side("C"));
    assert!(local.len() > 800);
    assert_eq!(local, child);
}

/// The counting itself: a Unicode window's text for an ANSI sender is its
/// bytes in the code page (ż as 'z', a surrogate pair as "??", as the
/// probe's `fill` lines have it), an ANSI window's for a W sender its
/// units; a position past the end is the whole text.
#[test]
fn a_text_is_counted_in_the_other_form_as_its_reply_reads() {
    use crate::win32::unicode::{ansi_reply_form, FormText};
    for line in ROUND_1567.lines().filter(|l| l.starts_with("r67 C fill ")) {
        let k: usize = line["r67 C fill ".len()..].split_whitespace().next().unwrap().parse().unwrap();
        let units: Vec<u16> = TEXTS_1567[k].encode_utf16().collect();
        let ansi: Vec<u8> = printed(quoted(line, " a=\"")).into_iter().map(|u| u as u8).collect();
        assert_eq!(ansi_reply_form(&units), ansi, "{line}");
        let (w, a) = (FormText::Wide(units.clone()), FormText::Ansi(ansi.clone()));
        assert_eq!((w.other_count(u32::MAX).to_string(), a.other_count(u32::MAX).to_string()), (word(line, "alen").to_string(), word(line, "wlen").to_string()), "{line}");
        assert_eq!((w.other_count(2), a.other_count(0x5_0002)), (2, units.len() as u32), "{line}");
    }
}

// ── #1589: EM_SETSEL from a sender of the other form ──

/// scripts/windows-oracle/xmsg1537.c round 1589 (Windows Server 2022, run
/// 51300604713, 2025 the same): EM_SETSEL from each form to round 1567's
/// windows, `L` in the sender's process, `C` in the child.
const ROUND_1589: &str = include_str!("../testdata/xmsg1537-r1589-windows.txt");
const EM_SETSEL: u32 = 0x00B1;

/// Round 1589's `place` lines to the plain windows `pw67` and `pa67`:
/// `send(target, wide, wParam, lParam)` sends EM_SETSEL with them whole
/// and gives its result; what reached the window must be its lines
/// before it. The lines replayed.
fn replay_1589(place: &str, seen: &Seen, send: &mut dyn FnMut(&str, bool, u64, u64) -> u64) -> usize {
    let (fill, got_at, send_at) = (format!("r67 {place} fill "), format!("  {place} "), format!("r89 {place} send EM_SETSEL to "));
    let (mut replayed, mut got) = (0, Vec::new());
    seen.borrow_mut().clear();
    for line in ROUND_1589.lines() {
        if let Some(rest) = line.strip_prefix(fill.as_str()) {
            let k: usize = rest.split_whitespace().next().unwrap().parse().unwrap();
            let ansi: Vec<u8> = printed(quoted(line, " a=\"")).into_iter().map(|u| u as u8).collect();
            assert_eq!(word(line, "acp"), "1252");
            TEXT_1567.with(|t| *t.borrow_mut() = (TEXTS_1567[k].encode_utf16().collect(), ansi));
            continue;
        }
        if let Some(rest) = line.strip_prefix(got_at.as_str()) {
            got.push(rest.to_string());
            continue;
        }
        let Some(rest) = line.strip_prefix(send_at.as_str()) else { continue };
        let want = std::mem::take(&mut got);
        let words: Vec<&str> = rest.split_whitespace().collect();
        let (target, wide) = (words[0], words[2] == "W");
        if !target.starts_with('p') {
            continue;
        }
        let value = |key: &str| word(line, key).trim_end_matches(':').parse::<i64>().unwrap() as u64;
        let result = send(target, wide, value("wp"), value("lp"));
        assert_eq!(result.to_string(), word(line, "res"), "{line}");
        let asked: Vec<String> = std::mem::take(&mut *seen.borrow_mut()).into_iter().map(|g| g.seen).collect();
        assert_eq!(asked, want, "{line}");
        replayed += 1;
    }
    replayed
}

/// EM_SETSEL from a sender of the other form, in one process and across
/// two (#1589): a position above 0 counted in the window's form (in 1252
/// the same) and cut at the text's end (2, 100 as 2 and the count), the
/// window asked WM_GETTEXTLENGTH and WM_GETTEXT twice first; 0 and below
/// (-1, -2) passed whole, and with none above 0 nothing asked; a sender of
/// the window's own form as it is.
#[test]
fn em_setsel_of_the_other_form_is_counted_in_the_windows() {
    let (p, q) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let seen = Seen::default();
    let mut sender = Program::new(p, true, &[("pw67", true, "x1567w", 0), ("pa67", false, "x1567a", 0)], seen.clone());
    let mut child = Program::new(q, true, &[("pw67", true, "x1567w", 0), ("pa67", false, "x1567a", 0)], seen.clone());
    let local = replay_1589("L", &seen, &mut |target, wide, wparam, lparam| own_send(&mut sender, target, wide, EM_SETSEL, wparam, lparam));
    let across = replay_1589("C", &seen, &mut |target, wide, wparam, lparam| u64::from(send_whole(&mut sender, &mut child, target, wide, EM_SETSEL, wparam, lparam).result));
    assert_eq!((local, across), (396, 396));
    end(sender, child);
}

/// The control again: in one process Windows sets a selection as across
/// two.
#[test]
fn round_1589_sets_the_same_in_one_process_and_across_two() {
    let side = |place: &str| -> Vec<String> {
        let start = format!("r67 {place} fill 0");
        ROUND_1589
            .lines()
            .skip_while(|l| !l.starts_with(&start))
            .take_while(|l| place == "C" || !l.starts_with("r67 C fill 0"))
            .filter(|l| l.starts_with("r89 ") && l.contains(" send ") || l.starts_with("  "))
            .map(|l| l.replacen(&format!(" {place} "), " X ", 1))
            .collect()
    };
    let (local, child) = (side("L"), side("C"));
    assert!(local.len() > 1000);
    assert_eq!(local, child);
}
