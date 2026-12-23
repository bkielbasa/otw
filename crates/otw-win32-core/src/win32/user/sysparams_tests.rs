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
        if message != 0x001A || !matches!(func, PROC_W | PROC_A) {
            return Some(0);
        }
        let name = self.names.iter().find(|n| n.0 == hwnd)?.1;
        let text = (lparam != 0).then(|| self.text(lparam, func == PROC_W));
        self.seen.borrow_mut().push((name.to_string(), wparam, text, self.in_call));
        Some(0)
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
    // The ones OTW does not keep tell nobody here (Windows told for both
    // with the value it had: SPI_SETWHEELSCROLLLINES "", and
    // SPI_SETWORKAREA on Server 2022 only).
    assert_eq!(oracle("SPI_SETWHEELSCROLLLINES", 3)[0].2.as_deref(), Some(""));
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
    assert!(!spi_kept_set(0x2F, 0x1000), "the work area is not kept");
}
