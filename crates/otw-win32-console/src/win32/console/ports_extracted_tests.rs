//! Console-dependent completion-port tests moved from
//! `otw-win32-core/src/win32/kernel32/ports_tests.rs` (#1247, #1258, #2821).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::console;
use otw_win32_core::win32::{ApiContext, GuestMemory};

const BIND: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/eof1191-bind-windows.txt");
const SHARE: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/eof1191-share-windows.txt");

fn hex(value: u64) -> String {
    if value == 0 { "0".into() } else { format!("{value:#x}") }
}

const NAME: u64 = 0x1_0000;
const COUNT: u64 = 0x2800;
const GOT: u64 = 0x2804;
const BYTES: u64 = 0x2810;
const KEY: u64 = 0x2818;
const TAKEN: u64 = 0x2820;
const O: u64 = 0x3000;
const O2: u64 = 0x3100;
const BUFFER: u64 = 0x8000;
const UNTOUCHED: u64 = 0x7770;
const INVALID: u64 = u64::MAX;

struct Me {
    ctx: ApiContext,
    m: otw_win32_core::win32::nt6::testing::Sparse,
    drive: otw_win32_core::win32::crt::TestDir,
    wide: bool,
    lines: Vec<String>,
}

impl Me {
    fn new(wide: bool) -> Self {
        let drive = otw_win32_core::win32::crt::TestDir::drive(if wide { "port1238cw" } else { "port1238cn" });
        ::std::fs::create_dir_all(drive.join("Eof1191Dir")).unwrap();
        let mut m = otw_win32_core::win32::nt6::testing::Sparse::new(if wide { 8 } else { 4 });
        m.write_bytes(NAME as u32, b"C:\\Eof1191Dir\\port.data\0").unwrap();
        Self { ctx: ApiContext::default(), m, drive, wide, lines: Vec::new() }
    }

    fn ptr(&self) -> u64 {
        if self.wide { 8 } else { 4 }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call_in("KERNEL32.dll", name, args)
    }

    fn call_in(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let args = if self.wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        let name_ = ImportName::ByName(name.into());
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

    fn open(&mut self, overlapped: bool) -> u64 {
        let flags = if overlapped { 0x4000_0000 } else { 0 };
        let handle = self.call("CreateFileA", &[NAME, 0xC000_0000, 3, 0, 3, flags, 0]);
        assert_ne!(handle as u32, u32::MAX);
        handle
    }

    fn new_port(&mut self) -> u64 {
        self.call("CreateIoCompletionPort", &[INVALID, 0, 0, 1])
    }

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
}

fn bind_rounds(me: &mut Me) -> Vec<String> {
    const PATH: u64 = 0x1_0100;
    let pid = me.ctx.shared.borrow().pid;
    console::with(|s| {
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
    let (rd, wr) = anonymous(me);
    let server = server_of(me, 0x4000_0003);
    let child = otw_win32_core::win32::kobj::with(|k| {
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
    otw_win32_core::win32::kobj::with(|k| k.end(child, 0));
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

#[test]
fn what_binds_to_a_port_as_on_windows_32_bit() {
    binds(false);
}

#[test]
fn what_binds_to_a_port_as_on_windows_64_bit() {
    binds(true);
}

#[test]
fn a_process_is_refused_and_a_console_binds() {
    let mut me = Me::new(true);
    let port = me.new_port();
    let other = otw_win32_core::win32::tid::next_id();
    let process = otw_win32_core::win32::sync::open_process(&me.ctx, other);
    assert_eq!(me.call("CreateIoCompletionPort", &[u64::from(process), port, 1, 0]), 0);
    assert_eq!(me.error(), 6);
    let pid = me.ctx.shared.borrow().pid;
    console::with(|s| {
        let id = s.create("ports");
        s.attach(pid, id);
    });
    assert_eq!(me.call("CreateIoCompletionPort", &[u64::from(u32::MAX - 10), port, 1, 0]), port);
}

fn share_rounds(me: &mut Me) -> Vec<String> {
    const PATH: u64 = 0x1_1000;
    const ENDS: u64 = 0x1_1800;
    const SBUF: u64 = 0x9000;
    const CHILD_O: u64 = 0x3400;
    const KEY2: u64 = 0x1258;
    let pid = me.ctx.shared.borrow().pid;
    console::with(|s| {
        let id = s.create("share1258");
        s.attach(pid, id);
    });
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
    let h = server2(me);
    share_bind(me, "the server", h, port);
    connect(me, "ConnectNamedPipe, no client yet", h, port);
    let c = client2(me);
    let mut line = format!("{:<44}", "a client opens it");
    line += &me.drain(port, false);
    line += &then(me);
    me.lines.push(line);
    connect(me, "ConnectNamedPipe, connected", h, port);

    three(me, "bound", h, c, port);
    let d = dup(me, h);
    three(me, "a duplicate", d, c, port);
    me.call("CloseHandle", &[h]);
    three(me, "the duplicate, the bound one closed", d, c, port);

    let e = dup(me, d);
    put(me, c, 6);
    let child = otw_win32_core::win32::kobj::with(|k| {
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
    otw_win32_core::win32::kobj::with(|k| {
        k.end(child, 0);
        k.close_all(child);
    });
    let mut line = format!("{:<44} write {}, read {}", "the child's inherited handle", moved[0], moved[1]);
    for _ in 0..3 {
        line += &me.drain(port, false);
    }
    me.lines.push(line);
    me.call("CloseHandle", &[e]);

    share_io(me, "broken: read 10, none there", d, port, false, 10);
    me.call("CloseHandle", &[c]);
    let mut line = format!("{:<44}", "broken: the client closes");
    line += &me.drain(port, false);
    line += &then(me);
    me.lines.push(line);
    share_io(me, "broken: read 10", d, port, false, 10);
    share_io(me, "broken: write 5", d, port, true, 5);
    me.call("CloseHandle", &[d]);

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

#[test]
fn a_pipe_end_s_binding_is_every_handle_s_as_on_windows_32_bit() {
    shares(false);
}

#[test]
fn a_pipe_end_s_binding_is_every_handle_s_as_on_windows_64_bit() {
    shares(true);
}
