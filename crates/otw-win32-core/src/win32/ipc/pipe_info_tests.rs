//! `api1884.c` rounds `pipe-*` (#1869) and `npid-*` (#1853) replayed in a
//! 32-bit and a 64-bit process, line for line against what Windows
//! printed (`testdata/api1884-windows.txt`, Server 2025 x64; x86 and 2022
//! the same): GetFileInformationByHandleEx, GetFileInformationByHandle,
//! GetFileType and GetNamedPipe{Client,Server}{ProcessId,SessionId} of
//! named and anonymous pipes' ends and of handles that are none. (The
//! rounds' file lines, the inherited end's and the child's are left out:
//! a file is the file layer's, a child needs a second process.) Round
//! `r2-pipe` (small buffers, the other classes, the bytes waiting) is
//! pinned below it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/api1884-windows.txt");

const NAME: u32 = 0x1_0000;
const ENDS: u32 = 0x2000;
const V: u32 = 0x2100;
const BUF: u32 = 0x3000;
const DEAD: u32 = 0xdead;
const INVALID: u32 = u32::MAX;

/// A process making the probe's calls (the mailslot tests' too).
pub(in crate::win32::ipc) struct Round {
    pub ctx: ApiContext,
    pub m: Sparse,
    pub x64: bool,
    pub out: String,
    pub me: u32,
}

impl Round {
    pub fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let me = kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = me;
        Round { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, out: String::new(), me }
    }

    /// `name`(`args`): its value and the last error after it.
    pub fn call(&mut self, name: &str, args: &[u32]) -> (u32, u32) {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.x64 {
            Args::new(args.iter().map(|&a| if a == INVALID { u64::MAX } else { u64::from(a) }).collect(), true)
        } else {
            Args::narrow(args)
        };
        self.ctx.shared.borrow_mut().last_error = DEAD;
        if self.x64 {
            // (A 64-bit thread's last error is its TEB's too.)
            let set = crate::win32::ImportName::ByName("SetLastError".into());
            SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &set, &Args::new(vec![u64::from(DEAD)], true), 0);
        }
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        let value = outcome.wide.map_or(outcome.value, |w| w as u32);
        (value, self.ctx.shared.borrow().last_error)
    }

    /// `text` at NAME as UTF-16.
    pub fn wide(&mut self, text: &str) -> u32 {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(NAME, &units).unwrap();
        NAME
    }

    pub fn ptr_at(&mut self, at: u32) -> u32 {
        if self.x64 {
            self.m.read_u64(at).unwrap() as u32
        } else {
            self.m.read_u32(at).unwrap()
        }
    }

    fn fill(&mut self, n: u32) {
        self.m.write_bytes(BUF, &vec![0xcc; n as usize]).unwrap();
    }

    fn info_ex(&mut self, label: &str, h: u32) {
        for class in [0u32, 1, 2, 9, 18] {
            self.fill(1024);
            let (r, e) = self.call("GetFileInformationByHandleEx", &[h, class, BUF, 1024]);
            write!(self.out, "pipe-ex {label} class={class} ret={} gle={}", u32::from(r != 0), if r != 0 { 0 } else { e }).unwrap();
            if r != 0 {
                let q = |m: &mut Sparse, at: u32| m.read_u64(BUF + at).unwrap();
                match class {
                    0 => {
                        let times: Vec<u32> = (0..4).map(|i| u32::from(q(&mut self.m, i * 8) != 0)).collect();
                        let attr = self.m.read_u32(BUF + 32).unwrap();
                        write!(self.out, " times={},{},{},{} attr={attr:#x}", times[0], times[1], times[2], times[3]).unwrap();
                    }
                    1 => {
                        let (alloc, eof, links) = (q(&mut self.m, 0), q(&mut self.m, 8), self.m.read_u32(BUF + 16).unwrap());
                        let flags = self.m.read_bytes(BUF + 20, 2).unwrap();
                        write!(self.out, " alloc={alloc} eof={eof} links={links} delete={} dir={}", flags[0], flags[1]).unwrap();
                    }
                    2 => {
                        let len = self.m.read_u32(BUF).unwrap();
                        let bytes = self.m.read_bytes(BUF + 4, len as usize).unwrap();
                        let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                        write!(self.out, " len={len} name={}", String::from_utf16_lossy(&units)).unwrap();
                    }
                    _ => panic!("class {class} answered"),
                }
            }
            self.out.push('\n');
        }
        self.fill(64);
        let (r, e) = self.call("GetFileInformationByHandleEx", &[h, 2, BUF, 8]);
        let len = self.m.read_u32(BUF).unwrap();
        writeln!(self.out, "pipe-ex {label} name-small ret={} gle={} len={len}", u32::from(r != 0), if r != 0 { 0 } else { e }).unwrap();
        self.fill(52);
        let (r, e) = self.call("GetFileInformationByHandle", &[h, BUF]);
        write!(self.out, "pipe-bh {label} ret={} gle={}", u32::from(r != 0), if r != 0 { 0 } else { e }).unwrap();
        if r != 0 {
            let d = |m: &mut Sparse, at: u32| m.read_u32(BUF + at).unwrap();
            let (attr, serial, high, low, links) = (d(&mut self.m, 0), d(&mut self.m, 28), d(&mut self.m, 32), d(&mut self.m, 36), d(&mut self.m, 40));
            write!(self.out, " attr={attr:#x} serial_nonzero={} size={high},{low} links={links}", u32::from(serial != 0)).unwrap();
        }
        self.out.push('\n');
        let kind = self.call("GetFileType", &[h]).0;
        writeln!(self.out, "pipe-type {label} {kind}").unwrap();
    }

    fn npid(&mut self, label: &str, h: u32) {
        for (short, name) in [
            ("cpid", "GetNamedPipeClientProcessId"),
            ("spid", "GetNamedPipeServerProcessId"),
            ("csid", "GetNamedPipeClientSessionId"),
            ("ssid", "GetNamedPipeServerSessionId"),
        ] {
            self.m.write_u32(V, 0xcccc_cccc).unwrap();
            let (r, e) = self.call(name, &[h, V]);
            let v = self.m.read_u32(V).unwrap();
            let shown = match (r != 0, short.ends_with("sid")) {
                (false, _) if v == 0xcccc_cccc => "untouched".to_string(),
                (false, _) => "written".to_string(),
                (true, true) => if v == kobj::SESSION { "own" } else { "other" }.to_string(),
                (true, false) => if v == self.me { "self".to_string() } else { format!("pid{v}") },
            };
            writeln!(self.out, "npid-{short} {label} ret={} gle={} v={shown}", u32::from(r != 0), if r != 0 { 0 } else { e }).unwrap();
        }
    }

    fn anon(&mut self) -> (u32, u32) {
        assert_eq!(self.call("CreatePipe", &[ENDS, ENDS + 8, 0, 0]).0, 1);
        (self.ptr_at(ENDS), self.ptr_at(ENDS + 8))
    }

    fn crashpad_pipe(&mut self, name: &str) -> u32 {
        let at = self.wide(name);
        // PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE, message
        // type and read mode, 2 instances, 512-byte buffers.
        let s = self.call("CreateNamedPipeW", &[at, 0x0008_0003, 6, 2, 512, 512, 0, 0]).0;
        assert_ne!(s, INVALID);
        s
    }

    fn open(&mut self, name: &str) -> u32 {
        let at = self.wide(name);
        let c = self.call("CreateFileW", &[at, 0xC000_0000, 0, 0, 3, 0, 0]).0;
        assert_ne!(c, INVALID);
        c
    }
}

/// Windows' lines starting with `prefix`, but for those naming a label
/// in `skip`.
pub(in crate::win32::ipc) fn windows_lines(prefixes: &[&str], skip: &[&str]) -> Vec<&'static str> {
    WINDOWS
        .lines()
        .filter(|l| prefixes.iter().any(|p| l.starts_with(p)))
        .filter(|l| !skip.iter().any(|s| l.split(' ').nth(1) == Some(s)))
        .collect()
}

pub(in crate::win32::ipc) fn compare(ours: &str, windows: &[&str], x64: bool) {
    let ours: Vec<&str> = ours.lines().collect();
    for (i, (w, o)) in windows.iter().zip(&ours).enumerate() {
        assert_eq!(o, w, "line {} ({})", i + 1, if x64 { "x64" } else { "x86" });
    }
    assert_eq!(ours.len(), windows.len(), "{}", if x64 { "x64" } else { "x86" });
}

fn file_round(x64: bool) {
    let _drive = crate::win32::crt::TestDir::drive(if x64 { "p1869w" } else { "p1869n" });
    let mut r = Round::new(x64);
    let server = r.crashpad_pipe("\\\\.\\pipe\\crashpad_1884_ABCDEFGHIJKLMNOP");
    writeln!(r.out, "pipe-make server ok=1").unwrap();
    r.info_ex("server-idle", server);
    let client = r.open("\\\\.\\pipe\\crashpad_1884_ABCDEFGHIJKLMNOP");
    writeln!(r.out, "pipe-make client ok=1").unwrap();
    r.info_ex("server", server);
    r.info_ex("client", client);
    let (read, write) = r.anon();
    r.info_ex("anon-read", read);
    r.info_ex("anon-write", write);
    let event = r.call("CreateEventW", &[0, 1, 0, 0]).0;
    r.info_ex("event", event);
    r.info_ex("invalid", INVALID);
    r.info_ex("null", 0);
    let at = r.wide("\\\\.\\pipe\\Otw1884.Mixed\\Case");
    let other = r.call("CreateNamedPipeW", &[at, 1, 0, 1, 0, 0, 0, 0]).0;
    r.info_ex("mixed-case", other);
    for h in [other, client, server, read, write, event] {
        r.call("CloseHandle", &[h]);
    }
    compare(&r.out, &windows_lines(&["pipe-"], &["file", "inherited"]), x64);
}

/// (The widths one after the other: the pipes have Windows' names, in
/// the one kernel the tests share.)
#[test]
fn a_pipe_end_answers_the_file_information_calls_as_on_windows() {
    file_round(false);
    file_round(true);
}

fn npid_round(x64: bool) {
    let _drive = crate::win32::crt::TestDir::drive(if x64 { "p1853w" } else { "p1853n" });
    let mut r = Round::new(x64);
    let at = r.wide("\\\\.\\pipe\\otw1884-npid");
    let server = r.call("CreateNamedPipeW", &[at, 3, 0, 2, 512, 512, 0, 0]).0;
    r.npid("server-idle", server);
    let client = r.open("\\\\.\\pipe\\otw1884-npid");
    r.npid("server", server);
    r.npid("client", client);
    let (ret, e) = r.call("GetNamedPipeClientProcessId", &[server, 0]);
    writeln!(r.out, "npid-null-out ret={} gle={}", u32::from(ret != 0), if ret != 0 { 0 } else { e }).unwrap();
    r.call("CloseHandle", &[client]);
    r.npid("server-client-closed", server);
    r.call("DisconnectNamedPipe", &[server]);
    r.npid("server-disconnected", server);
    r.call("CloseHandle", &[server]);
    let (read, write) = r.anon();
    r.npid("anon-read", read);
    r.npid("anon-write", write);
    r.call("CloseHandle", &[read]);
    r.call("CloseHandle", &[write]);
    let event = r.call("CreateEventW", &[0, 1, 0, 0]).0;
    r.npid("event", event);
    r.call("CloseHandle", &[event]);
    r.npid("invalid", INVALID);
    r.npid("null", 0);
    let windows = windows_lines(&["npid-"], &["server-child", "server-child-gone", "client-in-child"]);
    compare(&r.out, &windows, x64);
}

/// `npid-* server-child` and `server-child-gone`: a client end another
/// process opened names that process, also once it has ended.
#[test]
fn a_client_in_another_process_is_named_by_its_pid() {
    let _drive = crate::win32::crt::TestDir::drive("p1853c");
    let mut r = Round::new(true);
    let at = r.wide("\\\\.\\pipe\\otw1884-npid2");
    let server = r.call("CreateNamedPipeW", &[at, 3, 0, 1, 512, 512, 0, 0]).0;
    let me = r.me;
    let child = kobj::with(|k| k.new_pid(me, false));
    r.ctx.shared.borrow_mut().pid = child;
    let client = r.open("\\\\.\\pipe\\otw1884-npid2");
    for (name, value) in [("GetNamedPipeClientProcessId", child), ("GetNamedPipeServerProcessId", me)] {
        assert_eq!(r.call(name, &[client, V]).0, 1);
        assert_eq!(r.m.read_u32(V).unwrap(), value, "{name} in the child");
    }
    r.call("CloseHandle", &[client]);
    r.ctx.shared.borrow_mut().pid = me;
    for (name, value) in [("GetNamedPipeClientProcessId", child), ("GetNamedPipeServerProcessId", me)] {
        assert_eq!(r.call(name, &[server, V]).0, 1);
        assert_eq!(r.m.read_u32(V).unwrap(), value, "{name} after the client closed");
    }
    r.call("CloseHandle", &[server]);
}

#[test]
fn the_processes_at_a_pipes_ends_are_as_windows_says() {
    npid_round(false);
    npid_round(true);
}

#[test]
fn small_buffers_other_classes_and_waiting_bytes_are_as_in_round_r2() {
    for x64 in [false, true] {
        let _drive = crate::win32::crt::TestDir::drive(if x64 { "p1869r2w" } else { "p1869r2n" });
        let mut r = Round::new(x64);
        let at = r.wide("\\\\.\\pipe\\otw1884r2");
        let server = r.call("CreateNamedPipeW", &[at, 3, 0, 1, 100, 200, 0, 0]).0;
        // Smaller than the class's structure: ERROR_BAD_LENGTH.
        for (class, size) in [(2, 2), (2, 4), (0, 8), (1, 8)] {
            assert_eq!(r.call("GetFileInformationByHandleEx", &[server, class, BUF, size]), (0, 24), "class {class} size {size}");
        }
        // 12 bytes: the length and as much of the name as fits.
        r.fill(16);
        assert_eq!(r.call("GetFileInformationByHandleEx", &[server, 2, BUF, 12]), (0, 234));
        assert_eq!(r.m.read_u32(BUF).unwrap(), 20);
        assert_eq!(r.m.read_bytes(BUF + 4, 8).unwrap(), b"\\\0o\0t\0w\0");
        for class in [3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15, 19, 20, 21, 22] {
            assert_eq!(r.call("GetFileInformationByHandleEx", &[server, class, BUF, 512]), (0, 87), "class {class}");
        }
        assert_eq!(r.call("GetFileInformationByHandleEx", &[server, 16, BUF, 512]), (0, 50));
        assert_eq!(r.call("GetFileInformationByHandleEx", &[server, 17, BUF, 512]).0, 1);
        // The end of file: the bytes waiting for that end.
        let client = r.open("\\\\.\\pipe\\otw1884r2");
        r.m.write_bytes(BUF, b"hello").unwrap();
        assert_eq!(r.call("WriteFile", &[client, BUF, 5, V, 0]).0, 1);
        for (end, eof) in [(server, 5), (client, 0)] {
            assert_eq!(r.call("GetFileInformationByHandleEx", &[end, 1, BUF, 24]).0, 1);
            assert_eq!((r.m.read_u64(BUF).unwrap(), r.m.read_u64(BUF + 8).unwrap()), (300, eof));
        }
        r.call("CloseHandle", &[client]);
        r.call("CloseHandle", &[server]);
    }
}
