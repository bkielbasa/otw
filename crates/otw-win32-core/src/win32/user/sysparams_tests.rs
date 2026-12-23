//! SystemParametersInfo's fWinIni against what Windows does (#1226):
//! `testdata/spi1226-windows.txt` is what scripts/windows-oracle/spi1226.c
//! printed on Windows Server 2022 (windows-oracle run 51242492864, the
//! 64-bit build; Server 2025 printed the same but for SPI_SETWORKAREA).
//! The probe's windows again: a Unicode (W) and an ANSI (A) window of the
//! calling thread, a window of its second thread and one of another
//! process, each logging WM_SETTINGCHANGE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::kobj;
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestWindow;

const ORACLE: &str = include_str!("../testdata/spi1226-windows.txt");

const PROC_W: u32 = 0x0040_1000;
const PROC_A: u32 = 0x0040_2000;
const MSG: u32 = 0xA000;
/// Where the SETs' structures are.
const DATA: u32 = 0xB000;

/// The messages a window logs: WM_SETTINGCHANGE under its own name, the
/// others under its name and theirs (round r1522's names).
const LOGGED: [(u32, &str); 7] = [
    (0x001A, ""),
    (0x001B, "WM_DEVMODECHANGE"),
    (0x000C, "WM_SETTEXT"),
    (0x00C2, "EM_REPLACESEL"),
    (0x0024, "WM_GETMINMAXINFO"),
    (0x0214, "WM_SIZING"),
    (0x0216, "WM_MOVING"),
];

/// What a window got: who, wParam, lParam's text, inside the call.
type Seen = Rc<RefCell<Vec<(String, u32, Option<String>, bool)>>>;

struct Program {
    ctx: ApiContext,
    bytes: Sparse,
    thread: u32,
    /// The windows, with their names.
    names: Vec<(u32, &'static str)>,
    seen: Seen,
    in_call: bool,
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.thread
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

impl Program {
    /// The process `pid` with `windows` (name, thread, Unicode).
    fn new(pid: u32, windows: &[(&'static str, u32, bool)], seen: Seen) -> Self {
        let ctx = ApiContext::default();
        let mut names = Vec::new();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = true;
            shared.pid = pid;
            shared.main_thread = 1;
            shared.gui.unicode_procs.insert(PROC_W);
            for (n, &(name, thread, wide)) in windows.iter().enumerate() {
                let hwnd = kobj::window_slot(pid) << kobj::HWND_SLOT_SHIFT | (0x1000 + 0x10 * n as u32);
                shared.gui.windows.push(GuestWindow { hwnd, thread, wndproc: if wide { PROC_W } else { PROC_A }, ..Default::default() });
                kobj::with(|k| {
                    k.add_window(hwnd, pid);
                    k.add_top_level(kobj::TopLevel { hwnd, pid, class: "spi1226".into(), title: name.into(), message_only: false, owned: false });
                });
                names.push((hwnd, name));
            }
        }
        Program { ctx, bytes: Sparse::new(8), thread: 1, names, seen, in_call: false }
    }

    fn api(&mut self, name: &'static str, args: &[u64]) -> u64 {
        let ctx = self.ctx.clone();
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let _program = crate::win32::crt::PathText::code_page(&ctx, self.thread);
        let outcome = crate::win32::x64::with_whole(&ctx, args, || {
            crate::win32::dispatch_forwarded(&ctx, self, "USER32.dll", ImportName::named(name), &narrow, 0)
        });
        u64::from(outcome.unwrap_or_else(|| panic!("{name} not handled")).value)
    }

    fn text(&mut self, at: u32, wide: bool) -> String {
        let unit = if wide { 2 } else { 1 };
        let mut units = Vec::new();
        for i in 0..300 {
            let bytes = self.read_bytes(at + i * unit, unit as usize).unwrap_or_default();
            let unit = if wide { u16::from_le_bytes([bytes[0], bytes[1]]) } else { u16::from(bytes[0]) };
            if unit == 0 {
                break;
            }
            units.push(unit);
        }
        String::from_utf16_lossy(&units)
    }

    fn guest(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        let (hwnd, message, wparam, lparam) = (args[0] as u32, args[1] as u32, args[2] as u32, args[3] as u32);
        // (The others, round r1522's, logged as "window message": its
        // text, or a structure's first dword, the second made 5a5a5a5a as
        // the probe's window did.)
        let Some(&(_, other)) = LOGGED.iter().find(|m| m.0 == message) else { return Some(0) };
        if !matches!(func, PROC_W | PROC_A) {
            return Some(0);
        }
        let name = self.names.iter().find(|n| n.0 == hwnd)?.1;
        let structure = matches!(message, 0x0024 | 0x0214 | 0x0216);
        let text = if structure {
            let first = self.read_bytes(lparam, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            let _ = self.write_u32(lparam + 4, 0x5A5A_5A5A);
            first.map(|v| format!("{v:08x}"))
        } else {
            (lparam != 0).then(|| self.text(lparam, func == PROC_W))
        };
        let who = if other.is_empty() { name.to_string() } else { format!("{name} {other}") };
        self.seen.borrow_mut().push((who, wparam, text, self.in_call));
        Some(if structure { 0x77 } else { 0 })
    }

    /// `thread` looks for messages until there is none.
    fn looks(&mut self, thread: u32) {
        let running = std::mem::replace(&mut self.thread, thread);
        let msg = u64::from(MSG + 0x100 * thread);
        while self.api("PeekMessageW", &[msg, 0, 0, 0, 1]) != 0 {
            self.api("DispatchMessageW", &[msg]);
        }
        self.thread = running;
    }

    /// SystemParametersInfoW on the first thread, flagged as inside the
    /// call while it runs.
    fn spi(&mut self, args: [u32; 4]) -> u64 {
        self.in_call = true;
        let answer = self.api("SystemParametersInfoW", &args.map(u64::from));
        self.in_call = false;
        answer
    }
}

/// The probe's process (W, A on its first thread, "thread" on its
/// second) and the other one ("process"); a broadcast of the test's
/// reaches these two alone.
fn two_processes() -> (Program, Program, Seen) {
    let (p, q) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let seen = Seen::default();
    let probe = Program::new(p, &[("W", 1, true), ("A", 1, false), ("thread", 2, true)], seen.clone());
    let other = Program::new(q, &[("process", 1, true)], seen.clone());
    crate::win32::xmsg::TEST_REACH.with(|reach| *reach.borrow_mut() = vec![p, q]);
    (probe, other, seen)
}

fn end(probe: Program, other: Program) {
    for program in [probe, other] {
        let pid = program.ctx.shared.borrow().pid;
        kobj::with(|k| k.end(pid, 0));
    }
    crate::win32::xmsg::TEST_REACH.with(|reach| reach.borrow_mut().clear());
}

/// The probe's block for `name` with `flags`: what each window got, as
/// (who, wParam, lParam text, inside the call), Windows' second copies to
/// the other thread and process (from their queues, after the call) left
/// out.
fn oracle(name: &str, flags: u32) -> Vec<(String, u32, Option<String>, bool)> {
    let heading = format!("== {name} W fWinIni={flags}");
    let block = ORACLE.lines().skip_while(|l| *l != heading).skip(1).take_while(|l| !l.starts_with("==") && !l.starts_with("--"));
    let mut seen = Vec::new();
    for line in block.filter(|l| l.contains("WM_SETTINGCHANGE")) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let who = words[0].to_string();
        let wparam = u32::from_str_radix(words[2].trim_start_matches("wp=0x"), 16).unwrap();
        let lparam = words[3].strip_prefix("lp=").unwrap();
        let text = (lparam != "0").then(|| lparam.trim_matches('"').to_string());
        let sent = words.contains(&"send=0x1");
        let inside = words.contains(&"in=1");
        // (The second copy: the one an unanswered send leaves queued.)
        if matches!(who.as_str(), "thread" | "process") && !sent {
            continue;
        }
        // (The other process's flag is its own, always 0.)
        seen.push((who.clone(), wparam, text, inside && who != "thread"));
    }
    seen
}

/// The SETs OTW keeps, each with the value the runner had (so the
/// probe changed nothing): name, action, uiParam, pvParam's bytes.
fn sets() -> Vec<(&'static str, u32, u32, Option<Vec<u8>>)> {
    let mut font = vec![0u8; 92];
    font[..4].copy_from_slice(&(-12i32).to_le_bytes());
    for (i, unit) in "Segoe UI".encode_utf16().enumerate() {
        font[28 + 2 * i..30 + 2 * i].copy_from_slice(&unit.to_le_bytes());
    }
    let mut icons = vec![0u8; 108];
    for (at, value) in [(0, 108u32), (4, 75), (8, 75), (12, 1)] {
        icons[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    icons[16..].copy_from_slice(&font);
    let mut nonclient = vec![0u8; 504];
    nonclient[..4].copy_from_slice(&504u32.to_le_bytes());
    vec![
        ("SPI_SETDESKWALLPAPER", 0x14, 0, Some(vec![0, 0])),
        ("SPI_ICONHORIZONTALSPACING", 0x0D, 75, None),
        ("SPI_ICONVERTICALSPACING", 0x18, 75, None),
        ("SPI_SETICONTITLEWRAP", 0x1A, 1, None),
        ("SPI_SETICONTITLELOGFONT", 0x22, 92, Some(font)),
        ("SPI_SETICONMETRICS", 0x2E, 108, Some(icons)),
        ("SPI_SETDRAGFULLWINDOWS", 0x25, 0, None),
        ("SPI_SETMOUSEHOVERWIDTH", 0x63, 4, None),
        ("SPI_SETMOUSEHOVERHEIGHT", 0x65, 4, None),
        ("SPI_SETMOUSEHOVERTIME", 0x67, 400, None),
        ("SPI_SETWHEELSCROLLLINES", 0x69, 3, None),
        ("SPI_SETNONCLIENTMETRICS", 0x2A, 504, Some(nonclient)),
    ]
}

/// Each SET OTW keeps tells the windows as Windows did, fWinIni by
/// fWinIni: nothing for 0, SPIF_UPDATEINIFILE or SPIF_SENDCHANGE alone;
/// with both, WM_SETTINGCHANGE (wParam the action, lParam "" or
/// "WindowMetrics") to the calling thread's windows inside the call, the
/// ANSI one's text in the code page, and to the other thread's and the
/// other process's windows, once each, when they look.
#[test]
fn each_set_tells_the_windows_of_every_process_as_windows_did() {
    let _drive = crate::win32::crt::TestDir::drive("sysparams-each_set");
    let (mut probe, mut other, seen) = two_processes();
    for (name, action, ui, data) in sets() {
        for flags in 0..4 {
            let pv = match &data {
                Some(bytes) => {
                    probe.write_bytes(DATA, bytes).unwrap();
                    DATA
                }
                None => 0,
            };
            assert_eq!(probe.spi([action, ui, pv, flags]), 1, "{name} {flags}");
            probe.looks(2);
            other.looks(1);
            let mut got = std::mem::take(&mut *seen.borrow_mut());
            let mut want = oracle(name, flags);
            got.sort();
            want.sort();
            assert_eq!(got, want, "{name} fWinIni={flags}");
            if flags == 3 {
                assert_eq!(want.len(), 4, "{name}: every window");
            } else {
                assert!(want.is_empty(), "{name}: nobody told without both flags");
            }
        }
    }
    // The work area unchanged tells nobody (#1523, below).
    assert!(oracle("SPI_SETWORKAREA", 3).is_empty());
    end(probe, other);
}

/// The other thread's and process's windows are not waited for: the
/// call returns before they look, and they get it when they do.
#[test]
fn the_other_threads_and_processes_get_it_when_they_look() {
    let _drive = crate::win32::crt::TestDir::drive("sysparams-not_waited");
    let (mut probe, mut other, seen) = two_processes();
    assert_eq!(probe.spi([0x25, 1, 0, 3]), 1);
    let names = |seen: &Seen| seen.borrow().iter().map(|s| s.0.clone()).collect::<Vec<_>>();
    let mut inside = names(&seen);
    inside.sort();
    assert_eq!(inside, ["A", "W"], "the calling thread's, inside the call");
    other.looks(1);
    probe.looks(2);
    assert_eq!(names(&seen)[2..], ["process", "thread"]);
    assert!(seen.borrow().iter().all(|s| s.1 == 0x25 && s.2.as_deref() == Some("")));
    // Once each: looking again finds nothing.
    other.looks(1);
    probe.looks(2);
    assert_eq!(seen.borrow().len(), 4);
    assert!(!probe.ctx.shared.borrow().gui.drag_outline, "kept: full-window drags");
    end(probe, other);
}

/// The table the messages come from.
#[test]
fn the_text_is_window_metrics_for_the_metrics_and_empty_else() {
    assert_eq!(setting_section(0x2A), "WindowMetrics");
    assert_eq!(setting_section(0x2E), "WindowMetrics");
    for action in [0x14, 0x0D, 0x18, 0x1A, 0x22, 0x25, 0x63, 0x65, 0x67, 0x43] {
        assert_eq!(setting_section(action), "", "{action:#x}");
    }
    assert!(spi_tells(3) && !spi_tells(2) && !spi_tells(1) && !spi_tells(0));
    // The icon spacings with pvParam read; they set without it.
    assert!(!spi_kept_set(0x0D, 0x1000) && spi_kept_set(0x0D, 0));
    assert!(!spi_kept_set(0x2F, 0x1000), "the work area tells for itself");
    assert!(spi_kept_set(0x69, 0), "the wheel lines");
}

// ── Round r1522 (#1522, #1523) ──────────────────────────────────────────

/// `testdata/spi1522-windows.txt`: what spi1226.c round r1522 printed on
/// Windows Server 2022 (run 51253808235, the 64-bit build).
const ORACLE_1522: &str = include_str!("../testdata/spi1522-windows.txt");

/// The round's block headed `heading` (its lines up to the next "==").
fn block_1522(heading: &str) -> Vec<&'static str> {
    let mut lines = ORACLE_1522.lines().skip_while(|l| *l != heading);
    assert!(lines.next().is_some(), "no block {heading:?}");
    lines.take_while(|l| !l.starts_with("==")).collect()
}

/// A word `key=value` of `line`.
fn word<'a>(line: &'a str, key: &str) -> &'a str {
    line.split_whitespace().find_map(|w| w.strip_prefix(key).and_then(|w| w.strip_prefix('='))).unwrap_or_else(|| panic!("{key} in {line:?}"))
}

/// lParam's text in `line`, as the probe printed it (lp="Env\u00e9 1522").
fn quoted(line: &str) -> String {
    probe_text(line.split("lp=\"").nth(1).and_then(|rest| rest.split('"').next()).unwrap_or_else(|| panic!("{line}")))
}

/// The round's text, as the probe printed it ("Env\u00e9 1522").
fn probe_text(printed: &str) -> String {
    let printed = printed.trim_matches('"');
    let mut out = String::new();
    let mut rest = printed;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        let (len, digits) = if rest[at + 1..].starts_with('u') { (6, &rest[at + 2..at + 6]) } else { (4, &rest[at + 2..at + 4]) };
        out.push(char::from_u32(u32::from_str_radix(digits, 16).unwrap()).unwrap());
        rest = &rest[at + len..];
    }
    out.push_str(rest);
    out
}

/// The round's message numbers.
fn message_1522(name: &str) -> u32 {
    match name {
        "WM_SETTINGCHANGE" => 0x1A,
        "WM_DEVMODECHANGE" => 0x1B,
        "WM_SETTEXT" => 0x0C,
        "EM_REPLACESEL" => 0xC2,
        "LB_ADDSTRING" => 0x180,
        "WM_HELP" => 0x53,
        "WM_NOTIFY" => 0x4E,
        "WM_GETMINMAXINFO" => 0x24,
        "WM_SIZING" => 0x214,
        "WM_MOVING" => 0x216,
        "WM_COPYDATA" => 0x4A,
        _ => panic!("{name}"),
    }
}

// (Above 64 KiB: a value below it is no pointer.)
const TEXT_W: u32 = 0x2_B000;
const TEXT_A: u32 = 0x2_B100;
const BLOCK: u32 = 0x2_B200;
const BROADCAST_TEXT: u32 = 0x2_C000;

/// The round's two processes: the sender ("own", a Unicode window) and
/// the child with a Unicode ("pw") and an ANSI ("pa") window; the
/// sender's texts and block written as the probe had them.
fn round_1522() -> (Program, Program, Seen) {
    let (p, q) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let seen = Seen::default();
    let mut sender = Program::new(p, &[("own", 1, true)], seen.clone());
    let child = Program::new(q, &[("pw", 1, true), ("pa", 1, false)], seen.clone());
    crate::win32::xmsg::TEST_REACH.with(|reach| *reach.borrow_mut() = vec![p, q]);
    let wide: Vec<u8> = "Env\u{e9} 1522".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    sender.write_bytes(TEXT_W, &wide).unwrap();
    sender.write_bytes(TEXT_A, b"Env\xe9 1522\0").unwrap();
    let block: Vec<u8> = (0..32u32).flat_map(|i| (0x1111_0000 + i).to_le_bytes()).collect();
    sender.write_bytes(BLOCK, &block).unwrap();
    (sender, child, seen)
}

fn hwnd_of(program: &Program, name: &str) -> u32 {
    program.names.iter().find(|n| n.1 == name).unwrap().0
}

/// #1522: what SendMessage(Timeout) from another process carries, as the
/// round's windows got it: the texts of WM_SETTINGCHANGE,
/// WM_DEVMODECHANGE, WM_SETTEXT and EM_REPLACESEL whole, in the receiving
/// window's form (an ANSI sender's é reaches a Unicode window as U+00E9,
/// a Unicode sender's an ANSI one as 0xE9), and WM_GETMINMAXINFO's,
/// WM_SIZING's and WM_MOVING's structure, what the window left in it
/// coming back to the sender.
#[test]
fn a_sent_message_carries_its_text_or_structure_to_another_process() {
    use crate::win32::xmsg::{self, Kind, Message};
    let _drive = crate::win32::crt::TestDir::drive("sysparams-sent_text");
    let (mut sender, mut child, seen) = round_1522();
    let (from, to) = (sender.ctx.shared.borrow().pid, child.ctx.shared.borrow().pid);
    let mut checked = 0;
    for (wide, side) in [(true, "W"), (false, "A")] {
        for target in ["pw", "pa"] {
            for name in ["WM_SETTINGCHANGE", "WM_DEVMODECHANGE", "WM_SETTEXT", "EM_REPLACESEL", "WM_GETMINMAXINFO", "WM_SIZING", "WM_MOVING"] {
                let lines = block_1522(&format!("== send {side} to {target} {name}"));
                let message = message_1522(name);
                let structure = matches!(message, 0x24 | 0x214 | 0x216);
                let lparam = if structure { BLOCK } else if wide { TEXT_W } else { TEXT_A };
                let data = xmsg::marshal(message, 0x15, lparam, wide, true, &mut |at, len| sender.read_bytes(at, len as usize));
                let hwnd = hwnd_of(&child, target);
                let id = xmsg::deliver_to(to, Message { id: 0, high: (0, 0), from, thread: 1, hwnd, message, wparam: 0x15, lparam, wide, kind: Kind::Sent, data });
                child.looks(1);
                let got = std::mem::take(&mut *seen.borrow_mut());
                let reply = xmsg::take_answer(id).expect("answered");
                // What the window got.
                let want = if structure { word(lines[0], "lp").trim_start_matches('[').to_string() } else { quoted(lines[0]) };
                let who = if message == 0x1A { target.to_string() } else { format!("{target} {name}") };
                assert_eq!(got, [(who, 0x15, Some(want), false)], "{side} to {target} {name}");
                // What came back.
                let result = word(lines[1], "res");
                assert_eq!(u64::from(reply.result), u64::from_str_radix(result.trim_start_matches("0x"), 16).unwrap(), "{name}");
                if structure {
                    let back = reply.data.expect("copied back");
                    assert_eq!(back.len(), if message == 0x24 { 40 } else { 16 });
                    let after = lines[1].split("after=[").nth(1).unwrap().trim_end_matches(']');
                    assert_eq!(format!("{:08x}", u32::from_le_bytes(back[4..8].try_into().unwrap())), after.split_whitespace().nth(1).unwrap(), "{name}");
                } else {
                    assert!(reply.data.is_none(), "{name}: nothing back");
                }
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 28);
    end(sender, child);
}

/// #1522: PostMessage and SendNotifyMessage to the other process's window
/// refuse every message whose lParam points at something,
/// ERROR_MESSAGE_SYNC_ONLY (WM_SETTINGCHANGE with lParam 0 too), and
/// WM_NOTIFY with ERROR_ACCESS_DENIED, as SendMessageTimeout refuses it;
/// the window gets nothing.
#[test]
fn posting_a_pointer_to_another_process_is_refused_as_windows_refuses_it() {
    let _drive = crate::win32::crt::TestDir::drive("sysparams-sync_only");
    let (mut sender, mut child, seen) = round_1522();
    let pw = u64::from(hwnd_of(&child, "pw"));
    let names = ["WM_SETTINGCHANGE", "WM_DEVMODECHANGE", "WM_SETTEXT", "EM_REPLACESEL", "LB_ADDSTRING", "WM_HELP", "WM_NOTIFY", "WM_GETMINMAXINFO", "WM_SIZING", "WM_MOVING", "WM_COPYDATA"];
    for (wide, side) in [(true, "W"), (false, "A")] {
        for name in names {
            for (how, function) in [("post", "PostMessage"), ("notify", "SendNotifyMessage")] {
                let line = block_1522(&format!("== {how} {side} {name}"))[0];
                let message = u64::from(message_1522(name));
                sender.ctx.shared.borrow_mut().last_error = 0;
                let call = format!("{function}{side}");
                let r = sender.api(Box::leak(call.into_boxed_str()), &[pw, message, 0x15, u64::from(if wide { TEXT_W } else { TEXT_A })]);
                let err = sender.ctx.shared.borrow().last_error;
                assert_eq!((r.to_string(), err.to_string()), (word(line, "r").to_string(), word(line, "err").to_string()), "{how} {side} {name}");
            }
        }
    }
    for (how, function) in [("post", "PostMessageW"), ("notify", "SendNotifyMessageW")] {
        let line = block_1522(&format!("== {how} W WM_SETTINGCHANGE lp=0"))[0];
        sender.ctx.shared.borrow_mut().last_error = 0;
        let r = sender.api(function, &[pw, 0x1A, 0, 0]);
        assert_eq!((r, sender.ctx.shared.borrow().last_error), (0, 1159), "{line}");
    }
    // SendMessageTimeout of WM_NOTIFY: refused before anything is sent.
    for side in ["W", "A"] {
        let line = block_1522(&format!("== send {side} to pw WM_NOTIFY"))[0];
        sender.ctx.shared.borrow_mut().last_error = 0;
        let function = if side == "W" { "SendMessageTimeoutW" } else { "SendMessageTimeoutA" };
        let r = sender.api(function, &[pw, 0x4E, 0x15, u64::from(BLOCK), 0, 3000, u64::from(DATA)]);
        assert_eq!((r.to_string(), sender.ctx.shared.borrow().last_error.to_string()), (word(line, "r").to_string(), word(line, "err").to_string()));
    }
    child.looks(1);
    assert!(seen.borrow().is_empty(), "nothing arrived: {:?}", seen.borrow());
    end(sender, child);
}

/// #1522: a program's own broadcast of WM_SETTINGCHANGE "Environment", as
/// installers send it after changing PATH: SendNotifyMessage (W or A)
/// takes it and every window of the other process gets the text, the
/// Unicode and the ANSI one alike; PostMessage refuses it.
#[test]
fn a_programs_environment_broadcast_reaches_the_other_process_with_its_text() {
    let _drive = crate::win32::crt::TestDir::drive("sysparams-environment");
    let (mut sender, mut child, seen) = round_1522();
    let wide: Vec<u8> = "Environment".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    sender.write_bytes(BROADCAST_TEXT, &wide).unwrap();
    sender.write_bytes(BROADCAST_TEXT + 0x100, b"Environment\0").unwrap();
    let ansi = BROADCAST_TEXT + 0x100;
    for (function, at) in [("SendNotifyMessageW", BROADCAST_TEXT), ("SendNotifyMessageA", ansi), ("PostMessageW", BROADCAST_TEXT), ("PostMessageA", ansi)] {
        let lines = block_1522(&format!("== broadcast {function} \"Environment\""));
        sender.ctx.shared.borrow_mut().last_error = 0;
        let r = sender.api(function, &[0xFFFF, 0x1A, 0, u64::from(at)]);
        let err = sender.ctx.shared.borrow().last_error;
        assert_eq!((r.to_string(), err.to_string()), (word(lines[0], "r").to_string(), word(lines[0], "err").to_string()), "{function}");
        child.looks(1);
        let mut got: Vec<(String, Option<String>)> = std::mem::take(&mut *seen.borrow_mut()).into_iter().filter(|s| s.0 != "own").map(|s| (s.0, s.2)).collect();
        let mut want: Vec<(String, Option<String>)> = lines
            .iter()
            .filter(|l| l.contains(" got ") && !l.trim_start().starts_with("own"))
            .map(|l| (l.split_whitespace().next().unwrap().to_string(), Some(quoted(l))))
            .collect();
        got.sort();
        want.sort();
        assert_eq!(got, want, "{function}");
    }
    end(sender, child);
}

/// NONCLIENTMETRICSW from `metrics`'s numbers: (border, scroll w, h,
/// caption w, h, small caption w, h, menu w, h, padded).
fn ncm_numbers(bytes: &[u8]) -> Vec<i32> {
    let at = |i: usize| i32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
    vec![at(4), at(8), at(12), at(16), at(20), at(116), at(120), at(216), at(220), at(500)]
}

fn ncm_line(line: &str) -> Vec<i32> {
    let numbers: Vec<i32> = line
        .split(|c: char| !(c.is_ascii_digit() || c == '-'))
        .filter(|w| !w.is_empty() && *w != "-")
        .map(|w| w.parse().unwrap())
        .collect();
    // "r=1 cb=504 border=.. scroll=a x b caption=a x b sm=a x b menu=a x b padded=.."
    numbers[2..].to_vec()
}

/// #1523: SPI_SETNONCLIENTMETRICS keeps what SPI_GETNONCLIENTMETRICS
/// answers, held as Windows held each size; the caller's structure stays
/// as it was; cbSize must be 504 or 500 (iPaddedBorderWidth 0 then), any
/// uiParam; no structure or another size is FALSE, the last error left
/// alone. Every block of the round from the runner's own metrics, which
/// are OTW's.
#[test]
fn the_nonclient_metrics_set_are_the_ones_got_as_windows_holds_them() {
    let _drive = crate::win32::crt::TestDir::drive("sysparams-ncm");
    let (mut probe, other, _seen) = two_processes();
    let get = |probe: &mut Program, size: u32| -> Vec<u8> {
        let mut buffer = vec![0xCCu8; 504];
        buffer[..4].copy_from_slice(&size.to_le_bytes());
        probe.write_bytes(DATA + 0x1000, &buffer).unwrap();
        assert_eq!(probe.api("SystemParametersInfoW", &[0x29, u64::from(size), u64::from(DATA + 0x1000), 0]), 1);
        probe.read_bytes(DATA + 0x1000, 504).unwrap()
    };
    let original = get(&mut probe, 504);
    let now = block_1522("  == ncm now r=1 cb=504 border=1 scroll=17 x 17 caption=36 x 22 sm=22 x 22 menu=19 x 19 padded=4");
    assert!(now.len() >= 5);
    assert_eq!(ncm_numbers(&original), [1, 17, 17, 36, 22, 22, 22, 19, 19, 4], "the runner's, which are OTW's");
    let put = |bytes: &mut Vec<u8>, at: usize, value: i32| bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    let sizes = [4usize, 8, 12, 16, 20, 116, 120, 216, 220, 500];
    let cases: Vec<(&str, Box<dyn Fn(&mut Vec<u8>)>, u32, bool)> = vec![
        (
            "changed",
            Box::new(move |m: &mut Vec<u8>| {
                for (at, value) in sizes.iter().zip([3, 20, 21, 30, 25, 18, 19, 20, 21, 2]) {
                    put(m, *at, value);
                }
                put(m, 24, -15);
                let face: Vec<u8> = "Arial".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                m[408 + 28..408 + 28 + face.len()].copy_from_slice(&face);
            }),
            504,
            false,
        ),
        ("cb500", Box::new(move |m: &mut Vec<u8>| { put(m, 8, 22); put(m, 0, 500); }), 500, false),
        ("ui0", Box::new(move |m: &mut Vec<u8>| put(m, 8, 23)), 0, false),
        ("cb0", Box::new(move |m: &mut Vec<u8>| { put(m, 8, 24); put(m, 0, 0); }), 504, false),
        ("cb520", Box::new(move |m: &mut Vec<u8>| { put(m, 8, 25); put(m, 0, 520); m.resize(520, 0); }), 520, false),
        ("ui500", Box::new(move |m: &mut Vec<u8>| put(m, 8, 26)), 500, false),
        ("null", Box::new(|_: &mut Vec<u8>| {}), 504, true),
        ("zeros", Box::new(move |m: &mut Vec<u8>| sizes.iter().for_each(|&at| put(m, at, 0))), 504, false),
        ("negative", Box::new(move |m: &mut Vec<u8>| sizes.iter().for_each(|&at| put(m, at, -5))), 504, false),
        (
            "large",
            Box::new(move |m: &mut Vec<u8>| {
                for (at, value) in sizes.iter().zip([60, 300, 300, 300, 300, 300, 300, 300, 300, 60]) {
                    put(m, *at, value);
                }
            }),
            504,
            false,
        ),
    ];
    for (tag, change, ui, null) in cases {
        // (From the runner's own, as the probe set them back each time.)
        probe.write_bytes(DATA, &original).unwrap();
        assert_eq!(probe.api("SystemParametersInfoW", &[0x2A, 504, u64::from(DATA), 0]), 1);
        let mut m = original.clone();
        change(&mut m);
        probe.write_bytes(DATA, &m).unwrap();
        let heading = ORACLE_1522.lines().find(|l| l.starts_with(&format!("== ncm {tag} "))).unwrap();
        let lines = block_1522(heading);
        probe.ctx.shared.borrow_mut().last_error = 0;
        let r = probe.api("SystemParametersInfoW", &[0x2A, u64::from(ui), if null { 0 } else { u64::from(DATA) }, 0]);
        assert_eq!((r.to_string(), probe.ctx.shared.borrow().last_error.to_string()), (word(heading, "r").to_string(), word(heading, "err").to_string()), "{tag}");
        assert_eq!(probe.read_bytes(DATA, m.len()).unwrap(), m, "{tag}: the caller's structure as it was");
        let got = get(&mut probe, 504);
        assert_eq!(ncm_numbers(&got), ncm_line(lines[0]), "{tag}");
        // The fonts' heights and faces.
        for (n, line) in lines[1..6].iter().enumerate() {
            let at = [24, 124, 224, 316, 408][n];
            let height = i32::from_le_bytes(got[at..at + 4].try_into().unwrap());
            let face: Vec<u16> = got[at + 28..at + 92].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            assert_eq!(format!("font{n} h={height} w=400 \"{}\"", String::from_utf16_lossy(&face)), line.trim(), "{tag}");
        }
    }
    // The A function: 344 bytes, or 340 without iPaddedBorderWidth.
    for (tag, size, scroll) in [("A", 344u32, 27), ("A340", 340, 28)] {
        probe.write_bytes(DATA, &original).unwrap();
        probe.api("SystemParametersInfoW", &[0x2A, 504, u64::from(DATA), 0]);
        let mut a = vec![0u8; 344];
        probe.write_u32(DATA + 0x800, 344).unwrap();
        assert_eq!(probe.api("SystemParametersInfoA", &[0x29, 344, u64::from(DATA + 0x800), 0]), 1);
        a.copy_from_slice(&probe.read_bytes(DATA + 0x800, 344).unwrap());
        a[0..4].copy_from_slice(&size.to_le_bytes());
        a[8..12].copy_from_slice(&(scroll as i32).to_le_bytes());
        if tag == "A" {
            a[280 + 28..280 + 34].copy_from_slice(b"Arial\0");
        }
        probe.write_bytes(DATA + 0x800, &a).unwrap();
        let heading = ORACLE_1522.lines().find(|l| l.starts_with(&format!("== ncm {tag} "))).unwrap();
        let lines = block_1522(heading);
        assert_eq!(probe.api("SystemParametersInfoA", &[0x2A, u64::from(size), u64::from(DATA + 0x800), 0]).to_string(), word(heading, "r"));
        let got = get(&mut probe, 504);
        assert_eq!(ncm_numbers(&got), ncm_line(lines[0]), "{tag}");
        let face: Vec<u16> = got[408 + 28..408 + 92].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        assert!(lines[5].ends_with(&format!("\"{}\"", String::from_utf16_lossy(&face))), "{tag}");
    }
    // A short GET after a SET: 500 bytes, iPaddedBorderWidth not written.
    let line = ORACLE_1522.lines().find(|l| l.starts_with("== ncm get cb500")).unwrap();
    let got = get(&mut probe, 500);
    assert_eq!((u32::from_le_bytes(got[..4].try_into().unwrap()), &got[500..504]), (500, &[0xCC; 4][..]), "{line}");
    // Put back, the defaults again byte for byte.
    probe.write_bytes(DATA, &original).unwrap();
    probe.api("SystemParametersInfoW", &[0x2A, 504, u64::from(DATA), 0]);
    assert_eq!(get(&mut probe, 504), original, "{}", block_1522("== ncm restored same=1").len());
    end(probe, other);
}

/// #1523: SPI_SETWHEELSCROLLLINES keeps uiParam, whatever it is, for
/// SPI_GETWHEELSCROLLLINES (SPI_GETWHEELSCROLLCHARS stays 3, pvParam is
/// not looked at), and with both flags tells every window, wParam 0x69,
/// lParam "".
#[test]
fn the_wheel_lines_set_are_the_ones_got_and_told() {
    let _drive = crate::win32::crt::TestDir::drive("sysparams-wheel");
    let (mut probe, mut other, seen) = two_processes();
    let lines_now = |probe: &mut Program, action: u64| {
        probe.api("SystemParametersInfoW", &[action, 0, u64::from(DATA + 0x10), 0]);
        probe.read_bytes(DATA + 0x10, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap()
    };
    assert!(ORACLE_1522.contains("== wheel now lines=3 chars=3"));
    assert_eq!((lines_now(&mut probe, 0x68), lines_now(&mut probe, 0x6C)), (3, 3));
    for line in ORACLE_1522.lines().filter(|l| l.starts_with("== wheel set 0")) {
        let value = u32::from_str_radix(line.split_whitespace().nth(3).unwrap().trim_start_matches("0x"), 16).unwrap();
        let r = probe.api("SystemParametersInfoW", &[0x69, u64::from(value), 0, 0]);
        let lines = u32::from_str_radix(word(line, "lines").trim_start_matches("0x"), 16).unwrap();
        assert_eq!((r.to_string(), lines_now(&mut probe, 0x68), lines_now(&mut probe, 0x6C).to_string()), (word(line, "r").to_string(), lines, word(line, "chars").to_string()), "{line}");
    }
    probe.write_u32(DATA + 0x20, 9).unwrap();
    assert_eq!(probe.api("SystemParametersInfoW", &[0x69, 6, u64::from(DATA + 0x20), 0]), 1);
    assert_eq!((lines_now(&mut probe, 0x68), probe.read_bytes(DATA + 0x20, 1).unwrap()[0]), (6, 9), "{}", block_1522("== wheel set 6 with pvParam r=1 err=0 lines=6 pv=9").len());
    seen.borrow_mut().clear();
    assert_eq!(probe.spi([0x69, 7, 0, 3]), 1);
    probe.looks(2);
    other.looks(1);
    let told = block_1522("== wheel changed to 7 fWinIni=3");
    assert!(told.iter().all(|l| l.contains("wp=0x69 lp=\"\"")) && told.len() == 3);
    assert_eq!(seen.borrow().len(), 4, "every window");
    assert!(seen.borrow().iter().all(|s| s.1 == 0x69 && s.2.as_deref() == Some("")));
    assert_eq!(lines_now(&mut probe, 0x68), 7);
    end(probe, other);
}

/// #1523: SPI_SETWORKAREA, as Windows Server 2022 did it on a 1024 x 768
/// screen whose work area was 0 0 1024 728: a rectangle inside the screen
/// is the work area SPI_GETWORKAREA and GetMonitorInfo answer and a window
/// maximised afterwards fills; a maximised window stays as it was; the
/// wrong ones refused, each as Windows refused it; with both flags a
/// changed work area tells every window (lParam ""), an unchanged one
/// nobody.
#[test]
fn the_work_area_set_is_the_one_got_and_maximised_into() {
    let _drive = crate::win32::crt::TestDir::drive("sysparams-work_area");
    let (mut probe, mut other, seen) = two_processes();
    probe.ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let rect_at = |probe: &mut Program, at: u32| -> [i32; 4] {
        let b = probe.read_bytes(at, 16).unwrap();
        core::array::from_fn(|i| i32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap()))
    };
    let put_rect = |probe: &mut Program, at: u32, r: [i32; 4]| probe.write_bytes(at, &r.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()).unwrap();
    let numbers = |text: &str| -> Vec<i32> { text.split_whitespace().filter_map(|w| w.parse().ok()).collect() };
    let original = [0, 0, 1024, 728];
    put_rect(&mut probe, DATA, original);
    assert_eq!(probe.api("SystemParametersInfoW", &[0x2F, 0, u64::from(DATA), 0]), 1, "the runner's");
    // A window maximised before.
    let maxed = hwnd_of(&probe, "W");
    probe.ctx.shared.borrow_mut().gui.window_mut(maxed).unwrap().style = 0x10CF_0000;
    probe.api("ShowWindow", &[u64::from(maxed), 3]);
    let window_rect = |probe: &mut Program, hwnd: u32| {
        let gui = &probe.ctx.shared.borrow().gui;
        let w = gui.window(hwnd).unwrap();
        [w.x, w.y, w.x + w.width, w.y + w.height]
    };
    let before = window_rect(&mut probe, maxed);
    assert_eq!(before, [-8, -8, 1032, 736], "{}", block_1522("== work now 0 0 1024 728 screen 1024 x 768")[0]);
    for heading in ORACLE_1522.lines().filter(|l| l.starts_with("== work ") && l.contains(" rect ")) {
        let flags: u64 = word(heading, "fWinIni").parse().unwrap();
        let rect_text = heading.split(" rect ").nth(1).unwrap();
        let lines = block_1522(heading);
        let after = lines.iter().find(|l| l.trim_start().starts_with("after")).unwrap();
        // (The probe put the runner's back first but for "back" and the
        // "again" ones.)
        if !heading.contains(" back ") && !heading.contains("again") {
            put_rect(&mut probe, DATA, original);
            probe.api("SystemParametersInfoW", &[0x2F, 0, u64::from(DATA), 0]);
        }
        seen.borrow_mut().clear();
        probe.ctx.shared.borrow_mut().last_error = 0;
        let pv = if rect_text == "NULL" {
            0
        } else {
            let r = numbers(rect_text);
            put_rect(&mut probe, DATA + 0x40, [r[0], r[1], r[2], r[3]]);
            DATA + 0x40
        };
        let r = if flags == 3 { probe.spi([0x2F, 0, pv, 3]) } else { probe.api("SystemParametersInfoW", &[0x2F, 0, u64::from(pv), flags]) };
        let err = probe.ctx.shared.borrow().last_error;
        assert_eq!((r.to_string(), err.to_string()), (word(after, "r").to_string(), word(after, "err").to_string()), "{heading}");
        let after_numbers = numbers(after.split("get=1").nth(1).unwrap());
        probe.api("SystemParametersInfoW", &[0x30, 0, u64::from(DATA + 0x80), 0]);
        assert_eq!(rect_at(&mut probe, DATA + 0x80).to_vec(), after_numbers[0..4], "{heading}: SPI_GETWORKAREA");
        probe.write_u32(DATA + 0xC0, 40).unwrap();
        probe.api("GetMonitorInfoW", &[0x0001_0001, u64::from(DATA + 0xC0)]);
        assert_eq!(rect_at(&mut probe, DATA + 0xD4).to_vec(), after_numbers[4..8], "{heading}: rcWork");
        assert_eq!(window_rect(&mut probe, maxed).to_vec(), after_numbers[8..12], "{heading}: the maximised window stays");
        // Who was told.
        probe.looks(2);
        other.looks(1);
        let told = lines.iter().filter(|l| l.contains("WM_SETTINGCHANGE")).count();
        assert_eq!(seen.borrow().len(), if told > 0 { 4 } else { 0 }, "{heading}");
        assert!(seen.borrow().iter().all(|s| s.1 == 0x2F && s.2.as_deref() == Some("")), "{heading}");
        // A window maximised now fills the work area.
        if let Some(later) = lines.iter().find(|l| l.contains("maximised after")) {
            let thread = hwnd_of(&probe, "thread");
            probe.ctx.shared.borrow_mut().gui.window_mut(thread).unwrap().style = 0x10CF_0000;
            probe.thread = 2;
            probe.api("ShowWindow", &[u64::from(thread), 3]);
            probe.thread = 1;
            assert_eq!(window_rect(&mut probe, thread).to_vec(), numbers(later.split("after").nth(1).unwrap()), "{heading}");
        }
    }
    end(probe, other);
}
