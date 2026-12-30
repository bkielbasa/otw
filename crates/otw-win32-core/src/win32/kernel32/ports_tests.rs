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

/// `scripts/windows-oracle/eof1191.c bind1247`'s output on Windows Server
/// 2025, 64-bit (#1247; the 32-bit build's and Server 2022's are the same
/// but for the first line): which handles CreateIoCompletionPort binds.
const BIND: &str = include_str!("../testdata/eof1191-bind-windows.txt");

/// The bind1247 kinds the core can make, printed as the probe's `kind`
/// does (the first five as its own lines do). Left out: a thread of the
/// test's own and a mailslot (none in OTW); sockets are the network
/// leaf's (`winsock`'s tests). In a process with a console, for CONIN$ and
/// CONOUT$.
fn bind_rounds(me: &mut Me) -> Vec<String> {
    const PATH: u64 = 0x1_0100;
    // (The test's own process: its files and handles go with its state.)
    let pid = me.ctx.shared.borrow().pid;
    crate::win32::console::with(|s| {
        let id = s.create("bind1251");
        s.attach(pid, id);
    });
    let mut lines = Vec::new();
    let mut line = |what: &str, rest: String| lines.push(format!("{what:<44} {rest}"));
    let port = me.new_port();
    let create = |me: &mut Me, h: u64, to: u64| me.call("CreateIoCompletionPort", &[h, to, 0x1238, 0]);
    let kind = |me: &mut Me, h: u64, to: u64| {
        let got = create(me, h, to);
        if got == 0 { format!("err {}", me.error()) } else if got == to { "ok, the port".into() } else { "ok, another handle".into() }
    };
    let got = create(me, 0x1234, port);
    line("no handle (0x1234)", me.res(got));
    let got = create(me, 0, port);
    line("NULL", me.res(got));
    let got = create(me, 0, 0);
    line("NULL, no port", me.res(got));
    let got = create(me, INVALID, port);
    line("INVALID_HANDLE_VALUE, a port", if got == 0 { me.res(0) } else { "ok".into() });
    let got = create(me, INVALID, 0);
    line("INVALID_HANDLE_VALUE, no port", if got != 0 && got != port { "ok, a new port".into() } else { me.res(0) });

    let text = |me: &mut Me, s: &str| {
        me.m.write_bytes(PATH as u32, format!("{s}\0").as_bytes()).unwrap();
        PATH
    };
    let made = [
        ("an event", me.call("CreateEventA", &[0, 1, 0, 0])),
        ("a named event", {
            let name = text(me, "otw1247event");
            me.call("CreateEventA", &[0, 1, 0, name])
        }),
        ("a mutex", me.call("CreateMutexA", &[0, 0, 0])),
        ("a semaphore", me.call("CreateSemaphoreA", &[0, 0, 1, 0])),
        ("a waitable timer", me.call("CreateWaitableTimerA", &[0, 1, 0])),
        ("GetCurrentThread()", if me.wide { INVALID - 1 } else { u64::from(u32::MAX - 1) }),
        ("the port itself", port),
        ("another port", me.new_port()),
        ("a file mapping", me.call("CreateFileMappingA", &[INVALID, 0, 4, 0, 4096, 0])),
        ("a job", me.call("CreateJobObjectA", &[0, 0])),
    ];
    for (what, h) in made {
        assert!(h != 0 && h as u32 != u32::MAX, "{what}");
        line(what, kind(me, h, port));
    }

    // Files and devices.
    me.make_file();
    let ev = me.call("CreateEventA", &[0, 1, 0, 0]);
    let h = me.open(true);
    line("an overlapped file, to an event", kind(me, h, ev));
    line("an overlapped file", kind(me, h, port));
    let h = me.open(false);
    line("a synchronous file", kind(me, h, port));
    let open = |me: &mut Me, path: &str, flags: u64| {
        let path = text(me, path);
        let h = me.call("CreateFileA", &[path, 0xC000_0000, 3, 0, 3, flags, 0]);
        assert_ne!(h as u32, u32::MAX);
        h
    };
    let h = open(me, "C:\\Eof1191Dir", 0x4200_0000);
    line("an overlapped directory", kind(me, h, port));
    let h = open(me, "C:\\Eof1191Dir", 0x0200_0000);
    line("a synchronous directory", kind(me, h, port));
    let h = open(me, "NUL", 0x4000_0000);
    line("an overlapped NUL", kind(me, h, port));
    let h = open(me, "NUL", 0);
    line("a synchronous NUL", kind(me, h, port));
    for (what, device, flags) in [
        ("CONIN$, overlapped", "CONIN$", 0x4000_0000),
        ("CONOUT$, overlapped", "CONOUT$", 0x4000_0000),
        ("CONOUT$", "CONOUT$", 0),
        ("CONIN$", "CONIN$", 0),
    ] {
        let h = open(me, device, flags);
        line(what, kind(me, h, port));
        me.call("CloseHandle", &[h]);
    }

    // Named pipes (PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED).
    // (A name of its own: the 32-bit and 64-bit tests run at once.)
    let pipe = if me.wide { "\\\\.\\pipe\\otw1247w" } else { "\\\\.\\pipe\\otw1247n" };
    let name = text(me, pipe);
    let server = me.call("CreateNamedPipeA", &[name, 0x4000_0003, 0, 1, 512, 512, 0, 0]);
    let wide_name: Vec<u8> = format!("{pipe}\0").encode_utf16().flat_map(u16::to_le_bytes).collect();
    me.m.write_bytes(PATH as u32 + 0x100, &wide_name).unwrap();
    let client = me.call("CreateFileW", &[PATH + 0x100, 0xC000_0000, 0, 0, 3, 0x4000_0000, 0]);
    assert!(server as u32 != u32::MAX && client as u32 != u32::MAX);
    line("an overlapped named pipe server", kind(me, server, port));
    line("an overlapped named pipe client", kind(me, client, port));
    me.call("CloseHandle", &[client]);
    me.call("CloseHandle", &[server]);
    let server = me.call("CreateNamedPipeA", &[name, 0x4000_0003, 0, 1, 512, 512, 0, 0]);
    line("a named pipe server, to an event", kind(me, server, ev));
    me.call("CloseHandle", &[server]);

    // Synchronous ends (#1251): CreatePipe's, a CreateNamedPipe or a
    // CreateFile (an NtCreateFile with FILE_SYNCHRONOUS_IO_NONALERT)
    // without FILE_FLAG_OVERLAPPED, each end by its own flag; duplicates
    // and inherited handles are the same open end; an end bound once is
    // refused another binding, before the port is looked at.
    const ENDS: u64 = 0x1_0800;
    let anonymous = |me: &mut Me| {
        assert_eq!(me.call("CreatePipe", &[ENDS, ENDS + 8, 0, 0]), 1);
        (me.read_ptr(ENDS), me.read_ptr(ENDS + 8))
    };
    let closes = |me: &mut Me, handles: &[u64]| {
        for &h in handles {
            me.call("CloseHandle", &[h]);
        }
    };
    let (rd, wr) = anonymous(me);
    line("an anonymous pipe's read end", kind(me, rd, port));
    line("an anonymous pipe's write end", kind(me, wr, port));
    closes(me, &[rd, wr]);
    let (rd, wr) = anonymous(me);
    line("an anonymous pipe's read end, to an event", kind(me, rd, ev));
    closes(me, &[rd, wr]);
    let server_of = |me: &mut Me, mode: u64| me.call("CreateNamedPipeA", &[name, mode, 0, 1, 512, 512, 0, 0]);
    let client_of = |me: &mut Me, flags: u64| me.call("CreateFileW", &[PATH + 0x100, 0xC000_0000, 0, 0, 3, flags, 0]);
    let pair = |me: &mut Me, server: u64, client: u64| {
        let (server, client) = (server_of(me, server), client_of(me, client));
        assert!(server as u32 != u32::MAX && client as u32 != u32::MAX);
        (server, client)
    };
    let (server, client) = pair(me, 3, 0);
    line("a synchronous named pipe server", kind(me, server, port));
    line("a synchronous named pipe client", kind(me, client, port));
    closes(me, &[client, server]);
    let (server, client) = pair(me, 3, 0x4000_0000);
    line("an overlapped client of a synchronous server", kind(me, client, port));
    closes(me, &[client, server]);
    let (server, client) = pair(me, 0x4000_0003, 0);
    line("a synchronous client of an overlapped server", kind(me, client, port));
    closes(me, &[client, server]);
    // NtCreateFile(&handle, access, attributes, &status, NULL, 0, 0,
    // FILE_OPEN, options, NULL, 0) of `\??\pipe\...`.
    let ptr = me.ptr();
    let native: Vec<u8> = format!("\\??\\pipe\\{}", &pipe[9..]).encode_utf16().flat_map(u16::to_le_bytes).collect();
    me.m.write_bytes(0x1_0500, &native).unwrap();
    me.m.write_bytes(0x1_0400, &(native.len() as u16).to_le_bytes()).unwrap();
    me.m.write_bytes(0x1_0402, &(native.len() as u16 + 2).to_le_bytes()).unwrap();
    me.write_ptr(0x1_0400 + ptr, 0x1_0500);
    me.m.write_bytes(0x1_0600, &(6 * ptr as u32).to_le_bytes()).unwrap();
    me.write_ptr(0x1_0600 + ptr, 0);
    me.write_ptr(0x1_0600 + 2 * ptr, 0x1_0400);
    me.m.write_bytes(0x1_0600 + 3 * ptr as u32, &0x40u32.to_le_bytes()).unwrap();
    me.write_ptr(0x1_0600 + 4 * ptr, 0);
    me.write_ptr(0x1_0600 + 5 * ptr, 0);
    for (what, options) in [("a client from NtCreateFile, no sync option", 0), ("a client from NtCreateFile, synchronous", 0x20)] {
        let server = server_of(me, 0x4000_0003);
        let status = me.call_in("ntdll.dll", "NtCreateFile", &[0x1_0700, 0xC010_0000, 0x1_0600, 0x1_0710, 0, 0, 0, 1, options, 0, 0]);
        assert_eq!(status as u32, 0, "{what}");
        let client = me.read_ptr(0x1_0700);
        line(what, kind(me, client, port));
        closes(me, &[client, server]);
    }
    // DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &d, 0,
    // FALSE, DUPLICATE_SAME_ACCESS).
    let current = if me.wide { INVALID } else { u64::from(u32::MAX) };
    let dup = |me: &mut Me, h: u64| {
        assert_eq!(me.call("DuplicateHandle", &[current, h, current, ENDS + 16, 0, 0, 2]), 1);
        me.read_ptr(ENDS + 16)
    };
    let server = server_of(me, 0x4000_0003);
    let d = dup(me, server);
    line("a duplicate of an overlapped server", kind(me, d, port));
    line("the overlapped server, its duplicate bound", kind(me, server, port));
    closes(me, &[d, server]);
    let server = server_of(me, 0x4000_0003);
    line("an overlapped server", kind(me, server, port));
    line("the overlapped server again, the port", kind(me, server, port));
    line("the overlapped server again, to an event", kind(me, server, ev));
    closes(me, &[server]);
    let server = server_of(me, 3);
    let d = dup(me, server);
    line("a duplicate of a synchronous server", kind(me, d, port));
    closes(me, &[d, server]);
    let (rd, wr) = anonymous(me);
    let d = dup(me, rd);
    line("a duplicate of an anonymous pipe's read end", kind(me, d, port));
    closes(me, &[d, rd, wr]);
    // Inherited (a child of the probe's binds them to a new port): the
    // child's handles, of the same numbers, to the same ends.
    let (rd, wr) = anonymous(me);
    let server = server_of(me, 0x4000_0003);
    let child = crate::win32::kobj::with(|k| {
        let child = k.new_pid(pid, false);
        k.duplicate(pid, rd as u32, child, Some(rd as u32));
        k.duplicate(pid, server as u32, child, Some(server as u32));
        child
    });
    let new_port = |me: &mut Me, h: u64| {
        let got = me.call("CreateIoCompletionPort", &[h, 0, 0x1238, 0]);
        if got == 0 { format!("err {}", me.error()) } else { "ok, a new port".into() }
    };
    me.ctx.shared.borrow_mut().pid = child;
    line("an inherited anonymous pipe's read end", new_port(me, rd));
    line("an inherited overlapped server", new_port(me, server));
    me.ctx.shared.borrow_mut().pid = pid;
    crate::win32::kobj::with(|k| k.end(child, 0));
    line("the server the child bound, no port", new_port(me, server));
    closes(me, &[server, rd, wr]);
    lines
}

fn binds(wide: bool) {
    let mut me = Me::new(wide);
    let windows: Vec<&str> = BIND.lines().filter_map(|line| line.strip_prefix("bind  ")).collect();
    for ours in bind_rounds(&mut me) {
        let what = ours[..44].trim_end();
        let theirs = windows.iter().find(|line| line.get(..44).map(str::trim_end) == Some(what)).unwrap_or_else(|| panic!("{what}: not on Windows"));
        assert_eq!(&ours, theirs, "{} bits", me.ptr() * 8);
    }
}

/// CreateIoCompletionPort binds files, directories and pipe ends, makes a
/// port of INVALID_HANDLE_VALUE, and refuses everything else (no handle,
/// NULL, an event, a mutex, a thread, a process, a port, a section, a
/// job; a port that is none) with ERROR_INVALID_HANDLE, as on Windows
/// (#1247), in a 32-bit process.
#[test]
fn what_binds_to_a_port_as_on_windows_32_bit() {
    binds(false);
}

/// The same in a 64-bit process.
#[test]
fn what_binds_to_a_port_as_on_windows_64_bit() {
    binds(true);
}

/// A process's handle to itself (OpenProcess, not the pseudo handle) is
/// refused too, and a console handle still binds (#1247: OTW's consoles
/// do no overlapped I/O to post).
#[test]
fn a_process_is_refused_and_a_console_binds() {
    let mut me = Me::new(true);
    let port = me.new_port();
    let other = crate::win32::tid::next_id();
    let process = crate::win32::sync::open_process(&me.ctx, other);
    assert_eq!(me.call("CreateIoCompletionPort", &[u64::from(process), port, 1, 0]), 0);
    assert_eq!(me.error(), 6);
    // In a process with a console, STD_OUTPUT_HANDLE's value names it.
    // (The test's own process: its files and handles go with its state.)
    let pid = me.ctx.shared.borrow().pid;
    crate::win32::console::with(|s| {
        let id = s.create("ports");
        s.attach(pid, id);
    });
    assert_eq!(me.call("CreateIoCompletionPort", &[u64::from(u32::MAX - 10), port, 1, 0]), port);
}

/// `scripts/windows-oracle/eof1191.c share1258`'s output on Windows Server
/// 2025, 64-bit (#1258; the 32-bit build's and Server 2022's are the same
/// but for the first line): an overlapped named pipe end bound to a port.
const SHARE: &str = include_str!("../testdata/eof1191-share-windows.txt");

/// The probe's share_rounds, line for line (the `share` lines).
fn share_rounds(me: &mut Me) -> Vec<String> {
    const PATH: u64 = 0x1_1000;
    const ENDS: u64 = 0x1_1800;
    const SBUF: u64 = 0x9000;
    const CHILD_O: u64 = 0x3400;
    const KEY2: u64 = 0x1258;
    let pid = me.ctx.shared.borrow().pid;
    crate::win32::console::with(|s| {
        let id = s.create("share1258");
        s.attach(pid, id);
    });
    // (A name of its own: the 32-bit and 64-bit tests run at once.)
    let pipe = if me.wide { "\\\\.\\pipe\\otw1258w" } else { "\\\\.\\pipe\\otw1258n" };
    me.m.write_bytes(PATH as u32, format!("{pipe}\0").as_bytes()).unwrap();
    let wide_name: Vec<u8> = format!("{pipe}\0").encode_utf16().flat_map(u16::to_le_bytes).collect();
    me.m.write_bytes(PATH as u32 + 0x100, &wide_name).unwrap();
    let server2 = |me: &mut Me| me.call("CreateNamedPipeA", &[PATH, 0x4000_0003, 0, 1, 512, 512, 0, 0]);
    let client2 = |me: &mut Me| me.call("CreateFileW", &[PATH + 0x100, 0xC000_0000, 0, 0, 3, 0x4000_0000, 0]);
    let current = if me.wide { INVALID } else { u64::from(u32::MAX) };
    let dup = |me: &mut Me, h: u64| {
        assert_eq!(me.call("DuplicateHandle", &[current, h, current, ENDS + 16, 0, 0, 2]), 1);
        me.read_ptr(ENDS + 16)
    };
    let share_bind = |me: &mut Me, what: &str, h: u64, port: u64| {
        let got = me.call("CreateIoCompletionPort", &[h, port, KEY2, 0]);
        me.bound(what, got, port);
    };
    let share_io = |me: &mut Me, what: &str, h: u64, port: u64, write: bool, length: u64| {
        let p = me.ptr();
        me.m.write_bytes(SBUF as u32, &[b'y'; 64]).unwrap();
        me.m.write_u32(COUNT as u32, 12345).unwrap();
        me.overlapped(O, 0, 0);
        let done = me.call(if write { "WriteFile" } else { "ReadFile" }, &[h, SBUF, length, COUNT, O]);
        let error = if done != 0 { 0 } else { me.error() };
        let (internal, high) = (me.read_ptr(O), me.read_ptr(O + p));
        let mut line = format!(
            "{what:<44} {} {error}, moved {}, Internal {}, InternalHigh {high}",
            if done != 0 { "ok" } else { "err" },
            me.m.read_u32(COUNT as u32).unwrap(),
            hex(internal)
        );
        line += &me.drain(port, false);
        me.lines.push(line);
    };
    let put = |me: &mut Me, c: u64, length: u64| {
        me.m.write_bytes(BUFFER as u32, &[b'z'; 64]).unwrap();
        me.overlapped(O2, 0, 0);
        me.call("WriteFile", &[c, BUFFER, length, GOT, O2]);
    };
    let then = |me: &mut Me| {
        let p = me.ptr();
        let (internal, high) = (me.read_ptr(O), me.read_ptr(O + p));
        format!(" | then Internal {}, InternalHigh {high}", hex(internal))
    };
    let feed = |me: &mut Me, what: &str, c: u64, port: u64, length: u64| {
        put(me, c, length);
        let mut line = format!("{what:<44}");
        line += &me.drain(port, true);
        line += &then(me);
        me.lines.push(line);
    };
    let three = |me: &mut Me, who: &str, h: u64, c: u64, port: u64| {
        share_io(me, &format!("{who}: write 5"), h, port, true, 5);
        put(me, c, 5);
        share_io(me, &format!("{who}: read 10, 5 there"), h, port, false, 10);
        share_io(me, &format!("{who}: read 10, none there"), h, port, false, 10);
        feed(me, &format!("{who}: the client writes 3"), c, port, 3);
    };
    let connect = |me: &mut Me, what: &str, h: u64, port: u64| {
        me.overlapped(O, 0, 0);
        let done = me.call("ConnectNamedPipe", &[h, O]);
        let mut line = format!("{what:<44} {}, Internal {}", me.res(done), hex(me.read_ptr(O)));
        line += &me.drain(port, false);
        me.lines.push(line);
    };

    let port = me.new_port();
    // ConnectNamedPipe before a client, and once one is there.
    let h = server2(me);
    share_bind(me, "the server", h, port);
    connect(me, "ConnectNamedPipe, no client yet", h, port);
    let c = client2(me);
    let mut line = format!("{:<44}", "a client opens it");
    line += &me.drain(port, false);
    line += &then(me);
    me.lines.push(line);
    connect(me, "ConnectNamedPipe, connected", h, port);

    // Through the bound handle, a duplicate, the duplicate alone.
    three(me, "bound", h, c, port);
    let d = dup(me, h);
    three(me, "a duplicate", d, c, port);
    me.call("CloseHandle", &[h]);
    three(me, "the duplicate, the bound one closed", d, c, port);

    // A child's inherited handle: a write of 4 and a read of 10 (6 there),
    // each waited for; the packets go to the parent's port.
    let e = dup(me, d);
    put(me, c, 6);
    let child = crate::win32::kobj::with(|k| {
        let child = k.new_pid(pid, false);
        k.duplicate(pid, e as u32, child, Some(e as u32));
        child
    });
    me.ctx.shared.borrow_mut().pid = child;
    let mut moved = Vec::new();
    for (name, length) in [("WriteFile", 4), ("ReadFile", 10)] {
        me.overlapped(CHILD_O, 0, 0);
        let done = me.call(name, &[e, SBUF, length, COUNT, CHILD_O]);
        let waited = me.call("GetOverlappedResult", &[e, CHILD_O, COUNT, 1]);
        assert!(done != 0 || me.error() == 997 || waited != 0, "{name}");
        moved.push(if waited != 0 { u64::from(me.m.read_u32(COUNT as u32).unwrap()) } else { 900 + u64::from(me.error()) });
    }
    me.ctx.shared.borrow_mut().pid = pid;
    // (Its handles close as it ends: the pipe has one instance, #2382.)
    crate::win32::kobj::with(|k| {
        k.end(child, 0);
        k.close_all(child);
    });
    let mut line = format!("{:<44} write {}, read {}", "the child's inherited handle", moved[0], moved[1]);
    for _ in 0..3 {
        line += &me.drain(port, false);
    }
    me.lines.push(line);
    me.call("CloseHandle", &[e]);

    // The pipe broken.
    share_io(me, "broken: read 10, none there", d, port, false, 10);
    me.call("CloseHandle", &[c]);
    let mut line = format!("{:<44}", "broken: the client closes");
    line += &me.drain(port, false);
    line += &then(me);
    me.lines.push(line);
    share_io(me, "broken: read 10", d, port, false, 10);
    share_io(me, "broken: write 5", d, port, true, 5);
    me.call("CloseHandle", &[d]);

    // FILE_SKIP_COMPLETION_PORT_ON_SUCCESS through the bound handle and a
    // duplicate; on an unbound end and a synchronous one.
    for i in 0..2 {
        let h = server2(me);
        let c = client2(me);
        share_bind(me, if i == 1 { "skip: the server (set through a duplicate)" } else { "skip: the server" }, h, port);
        let d = dup(me, h);
        me.modes(if i == 1 { "skip: modes 1 through a duplicate" } else { "skip: modes 1" }, if i == 1 { d } else { h }, 1);
        three(me, if i == 1 { "skip, set by the duplicate" } else { "skip" }, h, c, port);
        three(me, if i == 1 { "skip, set by it, its duplicate" } else { "skip, a duplicate" }, d, c, port);
        me.modes("skip: modes 0", h, 0);
        share_io(me, if i == 1 { "skip, set by it, cleared: write 5" } else { "skip, cleared: write 5" }, d, port, true, 5);
        for h in [d, c, h] {
            me.call("CloseHandle", &[h]);
        }
    }
    let h = server2(me);
    me.modes("skip: modes 1, an unbound server", h, 1);
    me.call("CloseHandle", &[h]);
    assert_eq!(me.call("CreatePipe", &[ENDS, ENDS + 8, 0, 0]), 1);
    let (rd, wr) = (me.read_ptr(ENDS), me.read_ptr(ENDS + 8));
    me.modes("skip: modes 1, an anonymous pipe's read end", rd, 1);
    me.call("CloseHandle", &[rd]);
    me.call("CloseHandle", &[wr]);

    // NUL and console handles bound a second time.
    for device in ["NUL", "CONOUT$", "CONIN$"] {
        me.m.write_bytes(PATH as u32 + 0x400, format!("{device}\0").as_bytes()).unwrap();
        let h = me.call("CreateFileA", &[PATH + 0x400, 0xC000_0000, 3, 0, 3, 0x4000_0000, 0]);
        assert_ne!(h as u32, u32::MAX, "{device}");
        share_bind(me, &format!("an overlapped {device}"), h, port);
        share_bind(me, &format!("an overlapped {device} again, the port"), h, port);
        let got = me.call("CreateIoCompletionPort", &[h, 0, KEY2, 0]);
        let rest = if got != 0 { "ok, a new port".into() } else { me.res(0) };
        me.print(&format!("an overlapped {device} again, a new port"), &rest);
        let d = dup(me, h);
        share_bind(me, &format!("an overlapped {device}, a duplicate"), d, port);
        if d != h {
            me.call("CloseHandle", &[d]);
        }
        me.call("CloseHandle", &[h]);
    }
    me.call("CloseHandle", &[port]);
    std::mem::take(&mut me.lines)
}

fn shares(wide: bool) {
    let mut me = Me::new(wide);
    let windows: Vec<&str> = SHARE.lines().filter_map(|line| line.strip_prefix("share ")).filter(|line| !line.ends_with("-bit")).collect();
    let ours = share_rounds(&mut me);
    for (ours, theirs) in ours.iter().zip(&windows) {
        assert_eq!(ours, theirs, "{} bits", me.ptr() * 8);
    }
    assert_eq!(ours.len(), windows.len());
}

/// A named pipe end bound to a port posts through every handle to it (the
/// bound one, a duplicate, the duplicate once the bound one is closed, a
/// child's inherited handle) with the same key; FILE_SKIP_COMPLETION_PORT_
/// ON_SUCCESS, set through any of them, drops the packets of reads and
/// writes done in the call; a broken pipe's pending read posts
/// ERROR_BROKEN_PIPE; NUL and console handles bind once; as on Windows
/// (#1258), in a 32-bit process.
#[test]
fn a_pipe_end_s_binding_is_every_handle_s_as_on_windows_32_bit() {
    shares(false);
}

/// The same in a 64-bit process.
#[test]
fn a_pipe_end_s_binding_is_every_handle_s_as_on_windows_64_bit() {
    shares(true);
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
