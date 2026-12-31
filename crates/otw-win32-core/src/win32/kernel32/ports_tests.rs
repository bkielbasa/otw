//! Tests of FILE_FLAG_OVERLAPPED files bound to an I/O completion port:
//! `eof1191.c port1238`'s round (#1238) replayed in a 32-bit and a 64-bit
//! process, line for line against what Windows printed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::GuestMemory;

/// `scripts/windows-oracle/eof1191.c port1238`'s output on Windows Server
/// 2025, 64-bit (the 32-bit build's is the same but for its first line;
/// runs in the notes).
const WINDOWS: &str = include_str!("../testdata/eof1191-port-windows.txt");

/// C's `%#llx`: 0 without a prefix.
fn hex(value: u64) -> String {
    if value == 0 {
        "0".into()
    } else {
        format!("{value:#x}")
    }
}

const NAME: u64 = 0x1_0000;
const COUNT: u64 = 0x2800;
const GOT: u64 = 0x2804;
const BYTES: u64 = 0x2810;
const KEY: u64 = 0x2818;
const TAKEN: u64 = 0x2820;
const DUPLICATE: u64 = 0x2828;
const REMOVED: u64 = 0x2830;
const O: u64 = 0x3000;
const O2: u64 = 0x3100;
const ENTRIES: u64 = 0x3200;
const BUFFER: u64 = 0x8000;
const UNTOUCHED: u64 = 0x7770;
const INVALID: u64 = u64::MAX;
const PORT_KEY: u64 = 0x1238;

/// A process of the test's own (64-bit if `wide`), with the probe's
/// folder, printing what the probe prints.
struct Me {
    ctx: crate::win32::ApiContext,
    m: crate::win32::nt6::testing::Sparse,
    drive: crate::win32::crt::TestDir,
    wide: bool,
    lines: Vec<String>,
}

impl Me {
    fn new(wide: bool) -> Self {
        let drive = crate::win32::crt::TestDir::drive(if wide { "port1238w" } else { "port1238n" });
        ::std::fs::create_dir_all(drive.join("Eof1191Dir")).unwrap();
        let mut m = crate::win32::nt6::testing::Sparse::new(if wide { 8 } else { 4 });
        m.write_bytes(NAME as u32, b"C:\\Eof1191Dir\\port.data\0").unwrap();
        Self { ctx: crate::win32::ApiContext::default(), m, drive, wide, lines: Vec::new() }
    }

    fn ptr(&self) -> u64 {
        if self.wide { 8 } else { 4 }
    }

    /// KERNEL32's `name`, from 32-bit or 64-bit code: its value.
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call_in("KERNEL32.dll", name, args)
    }

    /// `dll`'s `name`, as `call`.
    fn call_in(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        use crate::kernel::syscall::{Args, SystemCalls};
        let args = if self.wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        let name_ = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &name_, &args, 0).unwrap_or_else(|| panic!("{name}"));
        if self.wide { outcome.wide.unwrap_or(outcome.value as u64) } else { u64::from(outcome.value) }
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    fn res(&self, value: u64) -> String {
        if value != 0 { "ok".into() } else { format!("err {}", self.error()) }
    }

    fn read_ptr(&mut self, at: u64) -> u64 {
        self.m.read_ptr(at as u32).unwrap()
    }

    fn write_ptr(&mut self, at: u64, value: u64) {
        self.m.write_ptr(at as u32, value).unwrap();
    }

    fn make_file(&self) {
        ::std::fs::write(self.drive.join("Eof1191Dir").join("port.data"), [b'x'; 100]).unwrap();
    }

    /// The file, to read and write, sharing both; FILE_FLAG_OVERLAPPED if
    /// `overlapped`.
    fn open(&mut self, overlapped: bool) -> u64 {
        let flags = if overlapped { 0x4000_0000 } else { 0 };
        let handle = self.call("CreateFileA", &[NAME, 0xC000_0000, 3, 0, 3, flags, 0]);
        assert_ne!(handle as u32, u32::MAX);
        handle
    }

    fn new_port(&mut self) -> u64 {
        self.call("CreateIoCompletionPort", &[INVALID, 0, 0, 1])
    }

    /// An OVERLAPPED at `at`, all 0 but `offset` and `event`.
    fn overlapped(&mut self, at: u64, offset: u64, event: u64) {
        let p = self.ptr();
        self.m.write_bytes(at as u32, &[0; 32]).unwrap();
        self.m.write_u32((at + 2 * p) as u32, offset as u32).unwrap();
        self.m.write_u32((at + 2 * p + 4) as u32, (offset >> 32) as u32).unwrap();
        self.write_ptr(at + 2 * p + 8, event);
    }

    fn name_of(&self, overlapped: u64, o2: bool) -> &'static str {
        match overlapped {
            O => "o",
            O2 if o2 => "o2",
            0 => "NULL",
            UNTOUCHED => "untouched",
            _ => "other",
        }
    }

    /// The probe's drain: every packet, then what an empty port answers.
    fn drain(&mut self, port: u64, o2: bool) -> String {
        let mut line = String::new();
        for _ in 0..4 {
            self.m.write_u32(BYTES as u32, 12345).unwrap();
            self.write_ptr(KEY, 0x5555);
            self.write_ptr(TAKEN, UNTOUCHED);
            let ok = self.call("GetQueuedCompletionStatus", &[port, BYTES, KEY, TAKEN, 0]);
            let error = if ok != 0 { 0 } else { self.error() };
            let (bytes, key, got) = (self.m.read_u32(BYTES as u32).unwrap(), self.read_ptr(KEY), self.read_ptr(TAKEN));
            let which = self.name_of(got, o2);
            line += &format!(" | packet {} {error}, bytes {bytes}, key {}, overlapped {which}", if ok != 0 { "ok" } else { "err" }, hex(key));
            if which != "o" && which != "o2" {
                break;
            }
        }
        line
    }

    /// The probe's port_io: `event` 0 none, 1 an event, 2 the event with
    /// its low bit set, 3 none (and a sleep after); `offset` None: no
    /// OVERLAPPED, u64::MAX: FILE_WRITE_TO_END_OF_FILE.
    fn port_io(&mut self, what: &str, h: u64, port: u64, write: bool, offset: Option<u64>, length: u64, event: u8) {
        let p = self.ptr();
        self.m.write_bytes(BUFFER as u32, &[b'y'; 256]).unwrap();
        self.m.write_u32(COUNT as u32, 12345).unwrap();
        self.m.write_u32(GOT as u32, 54321).unwrap();
        let ev = if event == 1 || event == 2 { self.call("CreateEventA", &[0, 1, 0, 0]) } else { 0 };
        self.overlapped(O, offset.unwrap_or(0), if event == 2 { ev | 1 } else { ev });
        self.write_ptr(O, 0xAAAA);
        self.write_ptr(O + p, 0xBBBB);
        let at = if offset.is_some() { O } else { 0 };
        let done = self.call(if write { "WriteFile" } else { "ReadFile" }, &[h, BUFFER, length, COUNT, at]);
        let error = if done != 0 { 0 } else { self.error() };
        let mut line = format!("{what:<44} {} {error}, moved {}", if done != 0 { "ok" } else { "err" }, self.m.read_u32(COUNT as u32).unwrap());
        if offset.is_some() {
            let (internal, high) = (self.read_ptr(O), self.read_ptr(O + p));
            let set = if ev == 0 {
                "none"
            } else if self.call("WaitForSingleObject", &[ev, 0]) == 0 {
                "set"
            } else {
                "unset"
            };
            line += &format!(", Internal {}, InternalHigh {high}, event {set}", hex(internal));
            let result = self.call("GetOverlappedResult", &[h, O, GOT, 0]);
            line += &format!("; GetOverlappedResult {}, bytes {}", self.res(result), self.m.read_u32(GOT as u32).unwrap());
        }
        line += &self.drain(port, false);
        if offset.is_some() {
            let (internal, high) = (self.read_ptr(O), self.read_ptr(O + p));
            line += &format!(" | then Internal {}, InternalHigh {high}", hex(internal));
        }
        self.lines.push(line);
        if ev != 0 {
            self.call("CloseHandle", &[ev]);
        }
    }

    fn print(&mut self, what: &str, rest: &str) {
        self.lines.push(format!("{what:<44} {rest}"));
    }

    fn bound(&mut self, what: &str, got: u64, port: u64) {
        let rest = if got != 0 {
            format!("ok, {}", if got == port { "the port" } else { "another handle" })
        } else {
            format!("err {}", self.error())
        };
        self.print(what, &rest);
    }

    fn modes(&mut self, what: &str, h: u64, modes: u64) {
        let got = self.call("SetFileCompletionNotificationModes", &[h, modes]);
        let rest = self.res(got);
        self.print(what, &rest);
    }

    fn lock(&mut self, holder: u64, lock: bool) {
        let done = self.call(if lock { "LockFile" } else { "UnlockFile" }, &[holder, 0, 0, 16, 0]);
        assert_eq!(done, 1);
    }

    /// Two reads (10 at 0 into `O`, 10 at 150 into `O2`) without events.
    fn two_reads(&mut self, h: u64) {
        self.overlapped(O, 0, 0);
        self.overlapped(O2, 150, 0);
        self.call("ReadFile", &[h, BUFFER, 10, COUNT, O]);
        self.call("ReadFile", &[h, BUFFER, 10, COUNT, O2]);
    }
}

/// `eof1191.c`'s port_rounds, but for the handles that are no files
/// (not #1238's): its lines.
fn port_rounds(me: &mut Me) {
    let x = |me: &mut Me, what: &str, h: u64, port: u64, write: bool, offset: Option<u64>, length: u64, event: u8| me.port_io(what, h, port, write, offset, length, event);
    let port = me.new_port();
    me.make_file();
    let h = me.open(true);
    let got = me.call("CreateIoCompletionPort", &[h, port, PORT_KEY, 0]);
    me.bound("bind an overlapped handle", got, port);
    x(me, "read 10 at 0 (whole)", h, port, false, Some(0), 10, 1);
    x(me, "read 10 at 0, no event", h, port, false, Some(0), 10, 0);
    x(me, "read 10 at 0, no event, again", h, port, false, Some(0), 10, 0);
    x(me, "read 10 at 50, no event", h, port, false, Some(50), 10, 0);
    x(me, "read 10 at 0, no event, Sleep(100)", h, port, false, Some(0), 10, 3);
    x(me, "read 10 at 150 (past), no event", h, port, false, Some(150), 10, 0);
    x(me, "read 0 at 50, no event", h, port, false, Some(50), 0, 0);
    x(me, "read 10 at 0 (whole), again", h, port, false, Some(0), 10, 1);
    x(me, "read 10 at 95 (cut short)", h, port, false, Some(95), 10, 1);
    x(me, "read 10 at 100 (the end)", h, port, false, Some(100), 10, 1);
    x(me, "read 10 at 150 (past)", h, port, false, Some(150), 10, 1);
    x(me, "read 0 at 50", h, port, false, Some(50), 0, 1);
    x(me, "read 0 at 150 (past)", h, port, false, Some(150), 0, 1);
    x(me, "read 10, no OVERLAPPED", h, port, false, None, 10, 0);
    let locker = me.open(false);
    me.lock(locker, true);
    x(me, "read 4 at 0 (locked)", h, port, false, Some(0), 4, 1);
    x(me, "read 4 at 0 (locked), no event", h, port, false, Some(0), 4, 0);
    x(me, "write 4 at 0 (locked)", h, port, true, Some(0), 4, 1);
    x(me, "low bit: read 4 at 0 (locked)", h, port, false, Some(0), 4, 2);
    me.lock(locker, false);
    me.call("CloseHandle", &[locker]);
    x(me, "write 10 at 0 (inside)", h, port, true, Some(0), 10, 1);
    x(me, "write 10 at 0, no event", h, port, true, Some(0), 10, 0);
    x(me, "write 0 at 50", h, port, true, Some(50), 0, 1);
    x(me, "write 10, no OVERLAPPED", h, port, true, None, 10, 0);
    x(me, "low bit: read 10 at 0", h, port, false, Some(0), 10, 2);
    x(me, "low bit: read 10 at 150 (past)", h, port, false, Some(150), 10, 2);
    x(me, "low bit: write 10 at 0", h, port, true, Some(0), 10, 2);
    x(me, "write 10 at 95 (extends)", h, port, true, Some(95), 10, 1);
    x(me, "write 10 at 0xFFFFFFFF:FFFFFFFF (to the end)", h, port, true, Some(u64::MAX), 10, 1);

    // Two reads, then their packets; then by GetQueuedCompletionStatusEx.
    me.two_reads(h);
    let packets = me.drain(port, true);
    me.lines.push(format!("{:<44}{packets}", "two reads: 10 at 0, 10 at 150"));
    me.two_reads(h);
    let p = me.ptr();
    me.m.write_bytes(ENTRIES as u32, &[0x55; 128]).unwrap();
    me.m.write_u32(REMOVED as u32, 77).unwrap();
    let ok = me.call("GetQueuedCompletionStatusEx", &[port, ENTRIES, 4, REMOVED, 0, 0]);
    let removed = me.m.read_u32(REMOVED as u32).unwrap();
    let mut rest = format!("{}, removed {removed}", me.res(ok));
    for i in 0..if ok != 0 { u64::from(removed) } else { 0 } {
        let entry = ENTRIES + i * 4 * p;
        let (key, overlapped, internal) = (me.read_ptr(entry), me.read_ptr(entry + p), me.read_ptr(entry + 2 * p));
        let bytes = me.m.read_u32((entry + 3 * p) as u32).unwrap();
        rest += &format!(" | key {}, overlapped {}, Internal {}, bytes {bytes}", hex(key), me.name_of(overlapped, true), hex(internal));
    }
    let (o, oh, o2, o2h) = (me.read_ptr(O), me.read_ptr(O + p), me.read_ptr(O2), me.read_ptr(O2 + p));
    rest += &format!(" | then o: Internal {}, InternalHigh {oh}; o2: Internal {}, InternalHigh {o2h}", hex(o), hex(o2));
    me.print("two reads, GetQueuedCompletionStatusEx", &rest);

    // FILE_SKIP_COMPLETION_PORT_ON_SUCCESS.
    me.modes("skip on success", h, 1);
    x(me, "skip: read 10 at 0 (whole)", h, port, false, Some(0), 10, 1);
    x(me, "skip: read 10 at 150 (past)", h, port, false, Some(150), 10, 1);
    x(me, "skip: write 10 at 0 (inside)", h, port, true, Some(0), 10, 1);
    x(me, "skip: write 0 at 50", h, port, true, Some(50), 0, 1);
    me.modes("skip on success off again", h, 0);
    x(me, "skip off: write 10 at 0 (inside)", h, port, true, Some(0), 10, 1);
    me.call("CloseHandle", &[h]);
    let h = me.open(true);
    me.modes("skip on success, not bound", h, 1);
    let got = me.call("CreateIoCompletionPort", &[h, port, PORT_KEY + 1, 0]);
    me.bound("then bound", got, port);
    x(me, "then: write 10 at 0 (inside)", h, port, true, Some(0), 10, 1);
    x(me, "then: read 10 at 0 (whole)", h, port, false, Some(0), 10, 1);
    me.modes("skip set event on handle (2)", h, 2);
    me.modes("modes 8", h, 8);
    me.call("CloseHandle", &[h]);

    // Bound twice; a duplicate.
    let port2 = me.new_port();
    let h = me.open(true);
    for (what, to, key) in [("bind", port, 2), ("bind again, the same port", port, 3), ("bind again, another port", port2, 4)] {
        let got = me.call("CreateIoCompletionPort", &[h, to, PORT_KEY + key, 0]);
        me.bound(what, got, to);
    }
    x(me, "then: read 10 at 0 (whole)", h, port, false, Some(0), 10, 1);
    x(me, "then, port2: read 10 at 0 (whole)", h, port2, false, Some(0), 10, 1);
    me.write_ptr(DUPLICATE, 0);
    assert_eq!(me.call("DuplicateHandle", &[INVALID, h, INVALID, DUPLICATE, 0, 0, 2]), 1);
    let d = me.read_ptr(DUPLICATE);
    x(me, "duplicate: read 10 at 0 (whole)", d, port, false, Some(0), 10, 1);
    x(me, "duplicate: write 10 at 0 (inside)", d, port, true, Some(0), 10, 1);
    let got = me.call("CreateIoCompletionPort", &[d, port2, PORT_KEY + 5, 0]);
    me.bound("bind the duplicate, another port", got, port2);
    me.call("CloseHandle", &[h]);
    x(me, "duplicate, the first closed: read 10 at 0", d, port, false, Some(0), 10, 1);
    me.call("CloseHandle", &[d]);
    let h = me.open(true);
    x(me, "another handle of the file: read 10 at 0", h, port, false, Some(0), 10, 1);
    x(me, "not bound: read 10 at 0, no event", h, port, false, Some(0), 10, 0);
    me.call("CloseHandle", &[h]);

    // A port made with the binding.
    let h = me.open(true);
    let port2 = me.call("CreateIoCompletionPort", &[h, 0, PORT_KEY + 6, 0]);
    me.bound("bind to a new port", port2, port2);
    x(me, "new port: read 10 at 0 (whole)", h, port2, false, Some(0), 10, 1);
    me.call("CloseHandle", &[port2]);
    x(me, "the port closed: read 10 at 0 (whole)", h, port, false, Some(0), 10, 1);
    x(me, "the port closed: write 10 at 0 (inside)", h, port, true, Some(0), 10, 1);
    me.call("CloseHandle", &[h]);

    // A handle opened without FILE_FLAG_OVERLAPPED.
    let s = me.open(false);
    let got = me.call("CreateIoCompletionPort", &[s, port, PORT_KEY + 7, 0]);
    me.bound("bind a synchronous handle", got, port);
    x(me, "sync: read 10 at 0 (whole)", s, port, false, Some(0), 10, 1);
    x(me, "sync: read 10 at 150 (past)", s, port, false, Some(150), 10, 1);
    x(me, "sync: read 10, no OVERLAPPED", s, port, false, None, 10, 0);
    x(me, "sync: write 10 at 0 (inside)", s, port, true, Some(0), 10, 1);
    x(me, "sync: write 10, no OVERLAPPED", s, port, true, None, 10, 0);
    x(me, "sync low bit: read 10 at 0", s, port, false, Some(0), 10, 2);
    me.modes("sync: skip on success", s, 1);
    x(me, "sync skip: read 10 at 0 (whole)", s, port, false, Some(0), 10, 1);
    x(me, "sync skip: read 10 at 150 (past)", s, port, false, Some(150), 10, 1);
    me.call("CloseHandle", &[s]);

    // (Binding what is no file, or to what is no port: #1247.)
    let got = me.call("CreateIoCompletionPort", &[0x1234, port, PORT_KEY, 0]);
    me.bound("bind no handle (0x1234)", got, port);
    let ev = me.call("CreateEventA", &[0, 1, 0, 0]);
    let h = me.open(true);
    let got = me.call("CreateIoCompletionPort", &[h, ev, PORT_KEY, 0]);
    me.bound("bind to an event", got, ev);
    let got = me.call("CreateIoCompletionPort", &[ev, port, PORT_KEY, 0]);
    me.bound("bind an event", got, port);
    me.call("CloseHandle", &[h]);
    me.call("CloseHandle", &[ev]);
    me.call("CloseHandle", &[port]);
}

/// Windows' `port` lines.
fn windows_lines() -> Vec<String> {
    WINDOWS.lines().filter_map(|line| line.strip_prefix("port  ")).filter(|line| !line.ends_with("-bit")).map(String::from).collect()
}

fn replays(wide: bool) {
    let mut me = Me::new(wide);
    port_rounds(&mut me);
    let windows = windows_lines();
    for (ours, theirs) in me.lines.iter().zip(&windows) {
        assert_eq!(ours, theirs, "{} bits", me.ptr() * 8);
    }
    assert_eq!(me.lines.len(), windows.len());
}

/// A 32-bit process's file bound to a port posts, defers and skips its
/// packets as Windows does (#1238).
#[test]
fn a_bound_file_s_packets_as_on_windows_32_bit() {
    replays(false);
}

/// The same in a 64-bit process.
#[test]
fn a_bound_file_s_packets_as_on_windows_64_bit() {
    replays(true);
}

/// A read whose packet waits in the port keeps its OVERLAPPED pending, and
/// GetOverlappedResult without waiting says so, until the packet is taken.
#[test]
fn a_read_without_an_event_is_done_when_its_packet_is_taken() {
    let mut me = Me::new(true);
    me.make_file();
    let port = me.new_port();
    let h = me.open(true);
    assert_eq!(me.call("CreateIoCompletionPort", &[h, port, 7, 0]), port);
    me.overlapped(O, 0, 0);
    assert_eq!(me.call("ReadFile", &[h, BUFFER, 10, COUNT, O]), 0);
    assert_eq!(me.read_ptr(O), 0x103);
    assert_eq!(me.call("GetOverlappedResult", &[h, O, GOT, 0]), 0);
    assert_eq!(me.error(), 996);
    assert_eq!(me.call("GetQueuedCompletionStatus", &[port, BYTES, KEY, TAKEN, 0]), 1);
    assert_eq!((me.read_ptr(O), me.read_ptr(O + 8), me.read_ptr(KEY), me.read_ptr(TAKEN)), (0, 10, 7, O));
    assert_eq!(me.call("GetOverlappedResult", &[h, O, GOT, 0]), 1);
    // Closed with its last handle, the open file's binding goes.
    me.call("CloseHandle", &[h]);
    let h = me.open(true);
    assert_eq!(me.call("CreateIoCompletionPort", &[h, port, 8, 0]), port);
}

// ── A closed port's queue and value (#1490) ──

impl Me {
    fn has_port(&self, port: u64) -> bool {
        self.ctx.shared.borrow().nt.ports.contains_key(&(port as u32))
    }

    fn queued(&self, port: u64) -> usize {
        self.ctx.shared.borrow().nt.ports.get(&(port as u32)).map_or(0, |queue| queue.len())
    }

    fn is_back(&self, value: u64) -> bool {
        self.ctx.shared.borrow().kernel_handles.is_back(value as u32)
    }

    /// An overlapped write of 10 bytes at 0 through `h` (done in the call).
    fn write(&mut self, h: u64) {
        self.overlapped(O, 0, 0);
        self.call("WriteFile", &[h, BUFFER, 10, COUNT, O]);
    }
}

/// A port closed while a file is bound to it: its packets are dropped and
/// nothing more is queued or taken, but its queue (empty) and value stay
/// while the file could still post there; the file's last handle closed,
/// both go, and the value comes out again.
#[test]
fn a_closed_port_goes_with_the_last_file_bound_to_it() {
    let mut me = Me::new(true);
    me.make_file();
    let port = me.new_port();
    let h = me.open(true);
    assert_eq!(me.call("CreateIoCompletionPort", &[h, port, 7, 0]), port);
    assert_eq!(me.call("PostQueuedCompletionStatus", &[port, 1, 2, 3]), 1);
    me.write(h);
    assert_eq!(me.queued(port), 2);
    assert_eq!(me.call("CloseHandle", &[port]), 1);
    assert!(me.has_port(port), "a file still bound to it");
    assert_eq!(me.queued(port), 0, "a closed port's packets are dropped");
    assert!(!me.is_back(port));
    // Nothing reaches it, nothing is taken from it.
    me.write(h);
    assert_eq!(me.call("PostQueuedCompletionStatus", &[port, 1, 2, 3]), 0);
    assert_eq!(me.error(), 6);
    assert_eq!(me.call("GetQueuedCompletionStatus", &[port, BYTES, KEY, TAKEN, 0]), 0);
    assert_eq!(me.error(), 6);
    assert_eq!(me.queued(port), 0);
    // Through a duplicate the open file stays bound.
    let d = me.call("DuplicateHandle", &[u64::MAX, h, u64::MAX, DUPLICATE, 0, 0, 2]);
    assert_eq!(d, 1);
    let d = me.read_ptr(DUPLICATE);
    me.call("CloseHandle", &[h]);
    assert!(me.has_port(port), "the duplicate's open file is bound to it");
    me.call("CloseHandle", &[d]);
    assert!(!me.has_port(port));
    assert!(me.is_back(port));
}

/// A port closed after the files bound to it goes at once.
#[test]
fn a_closed_port_nothing_is_bound_to_goes_at_once() {
    let mut me = Me::new(false);
    me.make_file();
    let h = me.open(true);
    let port = me.call("CreateIoCompletionPort", &[h, 0, 7, 0]);
    me.write(h);
    me.call("CloseHandle", &[h]);
    assert!(me.has_port(port));
    assert_eq!(me.call("CloseHandle", &[port]), 1);
    assert!(!me.has_port(port));
    assert!(me.is_back(port));
}

/// A job told to a closed port keeps it while it lives; its packets not
/// taken in yet are dropped with the port, which the next port made lets
/// go once the job is closed (nothing tells the port's process so).
#[test]
fn a_closed_port_a_job_is_told_to_goes_after_the_job() {
    let mut me = Me::new(true);
    let pid = me.ctx.shared.borrow().pid;
    let port = me.new_port();
    let job = me.call("CreateJobObjectW", &[0, 0]);
    assert_ne!(job, 0);
    me.write_ptr(BUFFER, 9);
    me.write_ptr(BUFFER + 8, port);
    assert_eq!(me.call("SetInformationJobObject", &[job, 7, BUFFER, 16]), 1);
    assert_eq!(me.call("CloseHandle", &[port]), 1);
    // A packet of the job's for it, not taken in yet.
    crate::win32::kobj::with(|k| k.post_packet(pid, (port as u32, 1, 9, 0)));
    let other = me.new_port();
    assert!(me.has_port(port), "the job still posts to it");
    assert_eq!(me.call("CloseHandle", &[job]), 1);
    let another = me.new_port();
    assert!(!me.has_port(port));
    assert!(me.is_back(port));
    assert!(crate::win32::kobj::take_packets(pid).iter().all(|packet| packet.0 != port as u32), "its packets dropped");
    me.call("CloseHandle", &[other]);
    me.call("CloseHandle", &[another]);
}

/// 10,000 ports made, a file bound to each, a packet posted, port and
/// file closed in either order: the port table holds none of them, the
/// values stay below the quarantine's reach and none is a live handle's.
/// (10,000 is about 5 quarantines of values closed: without the reuse of
/// closed values (#1466) the highest value would be about 80,000.)
#[test]
fn ten_thousand_ports_made_bound_and_closed_keep_the_table_and_values_bounded() {
    let mut me = Me::new(true);
    me.make_file();
    let before = me.ctx.shared.borrow().nt.ports.len();
    let mut highest = 0;
    for i in 0..10_000u64 {
        let port = me.new_port();
        assert_ne!(port, 0, "{i}");
        let h = me.open(true);
        assert_ne!(h, port, "{i}");
        assert_eq!(me.call("CreateIoCompletionPort", &[h, port, i, 0]), port, "{i}");
        assert_eq!(me.call("PostQueuedCompletionStatus", &[port, 1, i, 0]), 1, "{i}");
        let (first, second) = if i % 2 == 0 { (port, h) } else { (h, port) };
        assert_eq!(me.call("CloseHandle", &[first]), 1, "{i}");
        assert_eq!(me.call("CloseHandle", &[second]), 1, "{i}");
        highest = highest.max(port).max(h);
    }
    assert_eq!(me.ctx.shared.borrow().nt.ports.len(), before);
    let bound = 0x204 + 4 * (crate::win32::handle_values::QUARANTINE as u64 + 16);
    assert!(highest < bound, "{highest:#x}");
}
