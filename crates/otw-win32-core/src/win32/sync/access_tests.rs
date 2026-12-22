//! Process and thread handles keep their access (#1336), replayed against
//! what Windows printed for `access1336.c` (`testdata/access1336-windows.txt`,
//! the same on Server 2025 and 2022, 64-bit and 32-bit): each handle's
//! granted mask (NtQueryObject) and what GetThreadId,
//! GetProcessIdOfThread, NtQueryInformationThread (classes 0, 9 and 16),
//! GetExitCodeThread, GetProcessId, NtQueryInformationProcess (class 0),
//! GetExitCodeProcess and WaitForSingleObject answer with it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::access::{on_duplicate, on_open, Kind};
use crate::win32::nt::thread_info_tests::{image, Probe};
use crate::win32::nt6::testing::{Calls, Sparse};
use crate::win32::ApiContext;

const WINDOWS: &str = include_str!("../testdata/access1336-windows.txt");
const OUT: u32 = 0x6200;
const BUFFER: u32 = 0x6400;
const WORKER: u32 = 0x40_2000;
/// What a line tells instead of a pseudo handle's wait (`Lines::wait`).
const PSEUDO_WAIT: &str = "wait not replayed";

const THREAD_RIGHTS: &[(&str, u32)] = &[
    ("none", 0),
    ("synchronize", 0x0010_0000),
    ("query limited", 0x800),
    ("query", 0x40),
    ("set information", 0x20),
    ("suspend resume", 0x2),
    ("read control", 0x0002_0000),
    ("generic read", 0x8000_0000),
    ("generic write", 0x4000_0000),
    ("generic execute", 0x2000_0000),
    ("generic all", 0x1000_0000),
    ("maximum allowed", 0x0200_0000),
    ("all access", 0x001F_FFFF),
];

const PROCESS_RIGHTS: &[(&str, u32)] = &[
    ("none", 0),
    ("synchronize", 0x0010_0000),
    ("query limited", 0x1000),
    ("query", 0x400),
    ("vm read", 0x10),
    ("dup handle", 0x40),
    ("terminate", 0x1),
    ("read control", 0x0002_0000),
    ("generic read", 0x8000_0000),
    ("generic write", 0x4000_0000),
    ("generic execute", 0x2000_0000),
    ("generic all", 0x1000_0000),
    ("maximum allowed", 0x0200_0000),
    ("all access", 0x001F_FFFF),
];

struct Lines<'a> {
    p: Probe<'a>,
    wide: bool,
    out: Vec<String>,
}

impl Lines<'_> {
    fn name(&self, value: u64) -> &'static str {
        if value == 0 {
            return "0";
        }
        self.p.names.iter().find(|(id, _)| *id == value).map_or("other", |(_, name)| name)
    }

    fn pseudo(&self, value: i64) -> u64 {
        if self.wide { value as u64 } else { u64::from(value as u32) }
    }

    fn ptr(&self) -> u32 {
        if self.wide { 8 } else { 4 }
    }

    fn get(&mut self, call: &str, handle: u64) -> String {
        let (value, error) = self.p.call("KERNEL32.dll", call, &[handle]);
        format!("{call} ret {} err {error}", self.name(value))
    }

    fn status(&mut self, call: &str, handle: u64, class: u32, length: u32) -> u32 {
        let args = [handle, u64::from(class), u64::from(BUFFER), u64::from(length), u64::from(OUT + 0x40)];
        self.p.call("ntdll.dll", call, &args).0 as u32
    }

    fn exit_code(&mut self, call: &str, handle: u64) -> String {
        let (value, error) = self.p.call("KERNEL32.dll", call, &[handle, u64::from(OUT)]);
        format!("{call} ret {value} err {error}")
    }

    /// (Not of a pseudo handle, OTW's answer for its own process with
    /// every right among them: a wait on one is over at once in OTW, on
    /// Windows it waits for the thread or process to end, #1363.)
    fn wait(&mut self, handle: u64) -> String {
        if handle == self.pseudo(-1) || handle == self.pseudo(-2) {
            return PSEUDO_WAIT.to_string();
        }
        let (value, error) = self.p.call("KERNEL32.dll", "WaitForSingleObject", &[handle, 0]);
        format!("wait 0x{:X} err {error}", value as u32)
    }

    fn head(&mut self, what: &str, handle: u64, open_error: u32) -> Option<String> {
        if handle == 0 {
            self.out.push(format!("{what}: open err {open_error}"));
            return None;
        }
        let status = self.status("NtQueryObject", handle, 0, 56);
        let granted = self.p.m.read_u32(BUFFER + 4).unwrap();
        Some(if status == 0 { format!("{what}: open ok, granted 0x{granted:08X}") } else { format!("{what}: open ok, granted ? 0x{status:08X}") })
    }

    fn thread(&mut self, what: &str, handle: u64, open_error: u32) {
        let Some(head) = self.head(&format!("thread {what}"), handle, open_error) else { return };
        let basic = if self.wide { 48 } else { 28 };
        let ptr = self.ptr();
        let line = format!(
            "{head}; {}; {}; basic 0x{:08X}; start 0x{:08X}; pending 0x{:08X}; {}; {}",
            self.get("GetThreadId", handle),
            self.get("GetProcessIdOfThread", handle),
            self.status("NtQueryInformationThread", handle, 0, basic),
            self.status("NtQueryInformationThread", handle, 9, ptr),
            self.status("NtQueryInformationThread", handle, 16, 4),
            self.exit_code("GetExitCodeThread", handle),
            self.wait(handle),
        );
        self.out.push(line);
    }

    fn process(&mut self, what: &str, handle: u64, open_error: u32) {
        let Some(head) = self.head(&format!("process {what}"), handle, open_error) else { return };
        let length = self.ptr() * 6;
        let line = format!(
            "{head}; {}; basic 0x{:08X}; {}; {}",
            self.get("GetProcessId", handle),
            self.status("NtQueryInformationProcess", handle, 0, length),
            self.exit_code("GetExitCodeProcess", handle),
            self.wait(handle),
        );
        self.out.push(line);
    }

    fn open(&mut self, call: &str, rights: u32, id: u32) -> (u64, u32) {
        let (handle, error) = self.p.call("KERNEL32.dll", call, &[u64::from(rights), 0, u64::from(id)]);
        (handle, error)
    }

    fn dup(&mut self, from: u64, access: u32, options: u32) -> (u64, u32) {
        let me = self.pseudo(-1);
        self.p.m.write_bytes(OUT, &[0; 8]).unwrap();
        let (done, error) = self.p.call("KERNEL32.dll", "DuplicateHandle", &[me, from, me, u64::from(OUT), u64::from(access), 0, u64::from(options)]);
        if done == 0 {
            return (0, error);
        }
        let handle = if self.wide { self.p.m.read_u64(OUT).unwrap() } else { u64::from(self.p.m.read_u32(OUT).unwrap()) };
        (handle, 0)
    }
}

/// The probe's lines, in its order, of OTW's answers.
fn lines(wide: bool) -> Vec<String> {
    let ctx = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = wide;
        shared.pid = pid;
    }
    let mut memory = Calls::new(Sparse::new(if wide { 8 } else { 4 }));
    image(&mut memory);
    let mut p = Probe::new(&ctx, &mut memory);
    // (The probe names no `self.tid`: the calling thread's id is `other`.)
    p.names.retain(|(_, name)| *name != "self.tid");
    let mut l = Lines { p, wide, out: Vec::new() };
    let (created, _) = l.p.call("KERNEL32.dll", "CreateThread", &[0, 0, u64::from(WORKER), 0, 0, u64::from(OUT)]);
    let worker = l.p.m.read_u32(OUT).unwrap();
    l.p.names.push((u64::from(worker), "worker.tid"));
    l.thread("created", created, 0);
    let current = l.pseudo(-2);
    l.thread("current pseudo", current, 0);
    for &(what, rights) in THREAD_RIGHTS {
        let (handle, error) = l.open("OpenThread", rights, worker);
        l.thread(what, handle, error);
    }
    let (synch, _) = l.open("OpenThread", 0x0010_0000, worker);
    let (limited, _) = l.open("OpenThread", 0x800, worker);
    for (what, from, access, options) in [
        ("dup current same", current, 0, 2),
        ("dup current none", current, 0, 0),
        ("dup current synchronize", current, 0x0010_0000, 0),
        ("dup created synchronize", created, 0x0010_0000, 0),
        ("dup created same", created, 0, 2),
        ("dup synchronize same", synch, 0, 2),
        ("dup synchronize to query limited", synch, 0x800, 0),
        ("dup synchronize to maximum allowed", synch, 0x0200_0000, 0),
        ("dup query limited same", limited, 0, 2),
        ("dup query limited to generic read", limited, 0x8000_0000, 0),
    ] {
        let (handle, error) = l.dup(from, access, options);
        l.thread(what, handle, error);
    }
    let me = l.pseudo(-1);
    l.process("current pseudo", me, 0);
    for &(what, rights) in PROCESS_RIGHTS {
        let (handle, error) = l.open("OpenProcess", rights, pid);
        l.process(what, handle, error);
    }
    let (synch, _) = l.open("OpenProcess", 0x0010_0000, pid);
    let (limited, _) = l.open("OpenProcess", 0x1000, pid);
    for (what, from, access, options) in [
        ("dup current same", me, 0, 2),
        ("dup current none", me, 0, 0),
        ("dup current synchronize", me, 0x0010_0000, 0),
        ("dup synchronize same", synch, 0, 2),
        ("dup synchronize to query limited", synch, 0x1000, 0),
        ("dup synchronize to maximum allowed", synch, 0x0200_0000, 0),
        ("dup query limited same", limited, 0, 2),
        ("dup query limited to generic read", limited, 0x8000_0000, 0),
    ] {
        let (handle, error) = l.dup(from, access, options);
        l.process(what, handle, error);
    }
    l.out
}

/// Each of `ours` against Windows' line of the same place, every
/// difference told.
fn replay(ours: &[String]) {
    let windows: Vec<&str> = WINDOWS.lines().collect();
    let windows: Vec<String> = windows
        .iter()
        .zip(ours)
        .map(|(w, o)| match (o.ends_with(PSEUDO_WAIT), w.rfind("; wait ")) {
            (true, Some(at)) => format!("{}; {PSEUDO_WAIT}", &w[..at]),
            _ => w.to_string(),
        })
        .collect();
    let differ: Vec<String> = ours.iter().zip(&windows).filter(|(o, w)| o != w).map(|(o, w)| format!("\n ours: {o}\n Windows: {w}")).collect();
    assert!(differ.is_empty(), "{}", differ.concat());
    assert_eq!(ours.len(), windows.len());
}

#[test]
fn a_64_bit_programs_process_and_thread_handles_keep_their_access_as_on_windows() {
    replay(&lines(true));
}

#[test]
fn a_32_bit_programs_process_and_thread_handles_keep_their_access_as_on_windows() {
    replay(&lines(false));
}

/// The grants alone, of the probe's masks (its `granted` column).
#[test]
fn open_and_duplicate_grant_the_rights_windows_does() {
    assert_eq!(on_open(Kind::Thread, 0), None);
    assert_eq!(on_open(Kind::Thread, 0x40), Some(0x840));
    assert_eq!(on_open(Kind::Thread, 0x20), Some(0x420));
    assert_eq!(on_open(Kind::Thread, 0x2), Some(0x1002));
    assert_eq!(on_open(Kind::Thread, 0x8000_0000), Some(0x0002_0848));
    assert_eq!(on_open(Kind::Thread, 0x4000_0000), Some(0x0002_1437));
    assert_eq!(on_open(Kind::Thread, 0x2000_0000), Some(0x0012_1800));
    assert_eq!(on_open(Kind::Process, 0x400), Some(0x1400));
    assert_eq!(on_open(Kind::Process, 0x8000_0000), Some(0x0002_1410));
    assert_eq!(on_open(Kind::Process, 0x4000_0000), Some(0x0002_3BEA));
    assert_eq!(on_open(Kind::Process, 0x2000_0000), Some(0x0012_1001));
    assert_eq!(on_open(Kind::Process, 0x0200_0000), Some(0x001F_FFFF));
    assert_eq!(on_duplicate(Kind::Thread, 0x0010_0000, 0, 2), 0x0010_0000);
    assert_eq!(on_duplicate(Kind::Thread, 0x0010_0000, 0x0200_0000, 0), 0);
    assert_eq!(on_duplicate(Kind::Process, 0x1000, 0x8000_0000, 0), 0x0002_1410);
    assert_eq!(on_duplicate(Kind::Process, 0x001F_FFFF, 0, 0), 0);
}
