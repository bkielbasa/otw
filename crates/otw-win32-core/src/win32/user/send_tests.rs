//! EM_GETSEL, CB_GETEDITSEL and SBM_GETRANGE sent to a window of the
//! sender's own thread and of another thread of its process, by
//! SendMessage and SendMessageTimeout, against what Windows does
//! (#1678): `testdata/edit1606-i1678-windows.txt` is what
//! scripts/windows-oracle/edit1606.c round i1678 printed on Windows Server
//! 2025, the 64-bit build (run 51378763830; Server 2022 and the 32-bit
//! builds printed the same but for what the system's DWORDs held, `in=`,
//! left out here). [`Program`] is the probe's sender and the window's
//! thread again, run one at a time by the test: the window procedure is
//! the probe's subclass, answering as the control under it does (an EDIT
//! or a combo box's selection 2..5) or itself (7 and 9, 0x12345678).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestWindow;

const WINDOWS: &str = include_str!("../testdata/edit1606-i1678-windows.txt");

const PROC: u32 = 0x0040_1000;
/// The sender's thread and window, the other thread's.
const SENDER: u32 = 1;
const RECEIVER: u32 = 2;
const WS: u32 = 0x100;
const WR: u32 = 0x200;
/// The sender's two DWORDs (the probe's g_sw and g_sl), its
/// `*lpdwResult` and the threads' MSGs.
const OWN_W: u32 = 0x9000;
const OWN_L: u32 = 0x9010;
const RESULT: u32 = 0x9100;
const MSG: u32 = 0xA000;
/// SendMessageTimeout's limit: longer than any real wait, so that it
/// never passes while the test's thread is kept off the CPU (#878).
const LONG: u64 = 600_000_000;

struct Program {
    ctx: ApiContext,
    bytes: Sparse,
    thread: u32,
    /// What the window procedure answers: the control's selection (2, 5,
    /// MAKELONG of them) or its own (7, 9, 0x12345678).
    own: bool,
    /// The probe's g_log: what the procedure got (`in=` left out).
    log: String,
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
        self.bytes.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn stopping(&self) -> bool {
        false
    }
    /// A thread that waits comes off the CPU: its call is made again.
    fn suspend_thread(&mut self) -> bool {
        true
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
    fn new(ptr: u32) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = ptr == 8;
            shared.main_thread = SENDER;
            for (hwnd, thread) in [(WS, SENDER), (WR, RECEIVER)] {
                shared.gui.windows.push(GuestWindow { hwnd, thread, wndproc: PROC, ..Default::default() });
            }
        }
        Program { ctx, bytes: Sparse::new(ptr), thread: SENDER, own: false, log: String::new() }
    }

    /// A USER32 call of the running thread, its arguments whole.
    fn api(&mut self, name: &'static str, args: &[u64]) -> u64 {
        let ctx = self.ctx.clone();
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let _program = crate::win32::crt::PathText::code_page(&ctx, self.thread);
        let outcome = crate::win32::x64::with_whole(&ctx, args, || crate::win32::dispatch_forwarded(&ctx, self, "USER32.dll", ImportName::named(name), &narrow, 0));
        let low = outcome.unwrap_or_else(|| panic!("{name} not handled")).value;
        if self.bytes.ptr_size() == 8 {
            crate::win32::x64::result_whole(&ctx, low)
        } else {
            u64::from(low)
        }
    }

    /// The probe's g_kind: 0, the sender's own DWORD, or another.
    fn kind(at: u32) -> &'static str {
        match at {
            0 => "0",
            OWN_W | OWN_L => "own",
            _ => "p",
        }
    }

    /// The probe's subclass, g_sub.
    fn guest(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        assert_eq!(func, PROC);
        let (message, w, l) = (args[1] as u32, args[2] as u32, args[3] as u32);
        if !gets_two_dwords(message) {
            return Some(0);
        }
        assert_eq!(self.thread, if args[0] as u32 == WS { SENDER } else { RECEIVER }, "the procedure runs on its window's thread");
        let (a, b, ret) = if self.own { (7, 9, 0x1234_5678) } else { (2, 5, 5 << 16 | 2) };
        for (at, value) in [(w, a), (l, b)] {
            if at != 0 {
                self.bytes.write_u32(at, value).unwrap();
            }
        }
        let read = |p: &mut Program, at: u32| if at == 0 { 0 } else { p.bytes.read_u32(at).unwrap() };
        let d = if Self::kind(w) == "p" && Self::kind(l) == "p" { i64::from(l) - i64::from(w) } else { 0 };
        let (ow, ol) = (read(self, w), read(self, l));
        self.log = format!("sub wp={} lp={} d={d} out={ow:08x},{ol:08x} ret={ret:x}", Self::kind(w), Self::kind(l));
        Some(ret)
    }

    /// Whether the sender's send of `message` to `hwnd` is on its way.
    fn waits(&self, hwnd: u32, message: u32) -> bool {
        self.ctx.shared.borrow().gui.sent.iter().any(|s| s.from == SENDER && s.hwnd == hwnd && s.message == message && !s.notify && s.callback.is_none())
    }

    /// The other thread looks for messages (PeekMessage and
    /// DispatchMessage until there is none).
    fn looks(&mut self) {
        self.thread = RECEIVER;
        let msg = u64::from(MSG + 0x100 * RECEIVER);
        while self.api("PeekMessageW", &[msg, 0, 0, 0, 1]) != 0 {
            self.api("DispatchMessageW", &[msg]);
        }
        self.thread = SENDER;
    }

    /// The sender's call, made again after the other thread looked, until
    /// it came back: what the sender got.
    fn send(&mut self, name: &'static str, args: &[u64]) -> u64 {
        let (hwnd, message) = (args[0] as u32, args[1] as u32);
        for _ in 0..4 {
            self.thread = SENDER;
            let returned = self.api(name, args);
            if !self.waits(hwnd, message) {
                return returned;
            }
            self.looks();
        }
        panic!("{name} is still waiting");
    }

    /// One of the probe's `i` lines, made again: OTW's line.
    fn line(&mut self, windows: &str) -> String {
        let words: Vec<&str> = windows.split(' ').collect();
        let [_, thread, sender, form, ctrl, msg, mode, sw, sl] = words[..9] else { panic!("{windows}") };
        let message: u32 = match msg {
            "EM_GETSEL" => 0x00B0,
            "CB_GETEDITSEL" => 0x0140,
            "SBM_GETRANGE" => 0x00E3,
            _ => panic!("{msg}"),
        };
        let hwnd = if thread == "same" { WS } else { WR };
        let w = if sw == "wp=p" { OWN_W } else { 0 };
        let l = if sl == "lp=p:" { OWN_L } else { 0 };
        self.own = mode == "own";
        self.log = "sub none".into();
        for at in [OWN_W, OWN_L] {
            self.bytes.write_u32(at, 0xDEAD).unwrap();
        }
        let wide = form == "W";
        // (The window of the sender's form, as the probe made it.)
        {
            let procs = &mut self.ctx.shared.borrow_mut().gui.unicode_procs;
            if wide {
                procs.insert(PROC);
            } else {
                procs.remove(&PROC);
            }
        }
        let args = [u64::from(hwnd), u64::from(message), u64::from(w), u64::from(l)];
        let res = if sender == "SendMessage" {
            self.send(if wide { "SendMessageW" } else { "SendMessageA" }, &args)
        } else {
            let _ = self.bytes.write_bytes(RESULT, &[0xEE; 8]);
            let name = if wide { "SendMessageTimeoutW" } else { "SendMessageTimeoutA" };
            let ok = self.send(name, &[args[0], args[1], args[2], args[3], 0, LONG, u64::from(RESULT)]);
            assert_eq!(ok, 1, "{windows}");
            let bytes = self.bytes.read_bytes(RESULT, 8).unwrap();
            let out = u64::from_le_bytes(bytes.try_into().unwrap());
            if self.bytes.ptr_size() == 8 { out } else { out & 0xFFFF_FFFF }
        };
        let (s, e) = (self.bytes.read_u32(OWN_W).unwrap(), self.bytes.read_u32(OWN_L).unwrap());
        format!("i {thread} {sender} {form} {ctrl} {msg} {mode} {sw} {sl} {} res={res:x} s={s:08x} e={e:08x}", self.log)
    }
}

/// The probe's line without what the system's DWORDs held before.
fn without_in(line: &str) -> String {
    line.split(' ').filter(|word| !word.starts_with("in=")).collect::<Vec<_>>().join(" ")
}

fn replays(ptr: u32) {
    let mut program = Program::new(ptr);
    let lines: Vec<&str> = WINDOWS.lines().filter(|line| line.starts_with("i ")).collect();
    assert_eq!(lines.len(), 128);
    for windows in lines {
        assert_eq!(program.line(windows), without_in(windows), "{} bits", ptr * 8);
    }
    let shared = program.ctx.shared.borrow();
    assert!(shared.gui.sent.is_empty() && shared.gui.receiving.is_empty(), "nothing is left");
    assert!(shared.heap.blocks().is_empty(), "the DWORDs are given back: {:?}", shared.heap.blocks());
}

/// #1678: EM_GETSEL, CB_GETEDITSEL and SBM_GETRANGE to a window of another
/// thread of the process, by SendMessage or SendMessageTimeout, give the
/// window procedure two DWORDs of the system's, 4 bytes apart, whatever
/// the sender gave (0 for either or both); the sender's given DWORDs get
/// what it wrote there, the others are left. To the sender's own
/// thread's window, SendMessage gives the sender's as they are and
/// SendMessageTimeout two of the system's (SBM_GETRANGE too); a 32-bit
/// program's as a 64-bit one's.
#[test]
fn two_dword_messages_reach_another_threads_window_as_on_windows() {
    replays(4);
    replays(8);
}
