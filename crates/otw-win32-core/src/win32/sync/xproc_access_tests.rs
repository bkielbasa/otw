//! A handle's access goes with it into another process (#1380), replayed
//! against what Windows printed for `xproc1380.c`
//! (`testdata/xproc1380-windows.txt`, the same on Server 2025 and 2022,
//! 64-bit and 32-bit): a parent hands a child a handle (DuplicateHandle
//! into it, the child's DuplicateHandle out of the parent, inheritance with
//! bInheritHandles or PROC_THREAD_ATTRIBUTE_HANDLE_LIST), and the child
//! prints the handle's granted mask (NtQueryObject), what it lets the child
//! do, the same for the child's own copy of it with every right, and the
//! mask of its DUPLICATE_SAME_ACCESS copy.
//!
//! Each case runs with two processes in the harness: the parent's state,
//! and the child's `spawn::prepare` made. A thread handle, a file's
//! mapping (`xp`) and a file go into the child and are inherited with
//! their access (#1400), and the child duplicates them out of its parent
//! as the parent published them (`kobj::exported`, #1429). Round pull1429
//! (`testdata/xproc1429-windows.txt`, `PULLS`) adds the pseudo handles
//! duplicated out of another process, a source process handle without
//! PROCESS_DUP_HANDLE and DUPLICATE_CLOSE_SOURCE on a pull.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::{kobj, ApiContext, LaunchOptions};

const WINDOWS: &str = include_str!("../testdata/xproc1380-windows.txt");
const OUT: u32 = 0x2000;
const INFO: u32 = 0x2400;
const SCRATCH: u32 = 0x2600;
const SIZE: u64 = 0x1_0000;
/// The probe's file's name (the parent's file the file mappings are of).
const NAME: u32 = 0x2800;

/// A kind of the probe's: its name, its small right and its every right.
struct Kind {
    name: &'static str,
    reduced: u32,
    all: u32,
}

const KINDS: &[Kind] = &[
    Kind { name: "section", reduced: 4, all: 0x000F_001F },
    Kind { name: "filesection", reduced: 4, all: 0x000F_001F },
    Kind { name: "event", reduced: 0x0010_0000, all: 0x001F_0003 },
    Kind { name: "mutex", reduced: 0x0010_0000, all: 0x001F_0001 },
    Kind { name: "semaphore", reduced: 0x0010_0000, all: 0x001F_0003 },
    Kind { name: "process", reduced: 0x1000, all: 0x001F_FFFF },
    Kind { name: "thread", reduced: 0x800, all: 0x001F_FFFF },
    Kind { name: "file", reduced: 0x0012_0089, all: 0x001F_01FF },
];

const MODES: &[&str] = &[
    "push reduced",
    "push same",
    "push same of reduced",
    "push zero",
    "push maximum",
    "push maximum of reduced",
    "push all of reduced",
    "push generic read",
    "push reduced close source",
    "push same of reduced close source",
    "push pseudo reduced",
    "pull reduced",
    "pull same",
    "pull same of reduced",
    "pull zero",
    "pull maximum",
    "pull all of reduced",
    "pull reduced close source",
    "inherit full",
    "inherit reduced",
    "inherit list reduced",
];

/// Round pull1429's modes (`testdata/xproc1429-windows.txt`, #1429).
const PULLS: &[&str] = &["pull pseudo reduced", "pull pseudo same", "pull no dup right", "pull same close source"];

const WINDOWS_1429: &str = include_str!("../testdata/xproc1429-windows.txt");

struct Proc {
    ctx: ApiContext,
    m: Views,
    wide: bool,
    /// A thread of this process's that runs (the probe's sleeper).
    thread: u32,
    /// The probe's file, opened to read and write (the parent's).
    file: u64,
}

impl Proc {
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    fn kernel32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.call("kernel32.dll", name, args)
    }

    /// GetCurrentProcess (GetCurrentThread one below).
    fn me(&self) -> u64 {
        if self.wide { u64::MAX } else { u64::from(u32::MAX) }
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    fn ptr(&mut self, at: u32) -> u64 {
        if self.wide { self.m.read_u64(at).unwrap() } else { u64::from(self.m.read_u32(at).unwrap()) }
    }

    /// DuplicateHandle: the copy, or the error.
    fn dup(&mut self, from: u64, handle: u64, to: u64, access: u32, inherit: bool, options: u32) -> Result<u64, u32> {
        self.m.write_bytes(OUT, &[0; 8]).unwrap();
        let (done, error) = self.kernel32("DuplicateHandle", &[from, handle, to, u64::from(OUT), u64::from(access), u64::from(inherit), u64::from(options)]);
        if done == 0 { Err(error) } else { Ok(self.ptr(OUT)) }
    }

    /// A DuplicateHandle within this process.
    fn dup_here(&mut self, handle: u64, access: u32, inherit: bool, options: u32) -> Result<u64, u32> {
        let me = self.me();
        self.dup(me, handle, me, access, inherit, options)
    }

    /// The probe's `granted`: NtQueryObject's GrantedAccess.
    fn granted(&mut self, label: &str, handle: u64) -> String {
        self.m.write_bytes(INFO, &[0; 56]).unwrap();
        let (status, _) = self.call("ntdll.dll", "NtQueryObject", &[handle, 0, u64::from(INFO), 56, u64::from(SCRATCH + 0x40)]);
        let granted = self.m.read_u32(INFO + 4).unwrap();
        if status as u32 == 0 { format!("{label} 0x{granted:08X}") } else { format!("{label} ? 0x{:08X}", status as u32) }
    }

    fn result(name: &str, (value, error): (u64, u32)) -> String {
        if value != 0 { format!("; {name} ok") } else { format!("; {name} err {error}") }
    }

    fn wait(&mut self, handle: u64) -> String {
        let (value, error) = self.kernel32("WaitForSingleObject", &[handle, 0]);
        if value as u32 == u32::MAX { format!("; wait err {error}") } else { format!("; wait 0x{:X}", value as u32) }
    }

    /// The probe's `actions`: what `handle` lets this process do.
    fn actions(&mut self, kind: &str, handle: u64) -> String {
        let mut out = String::new();
        match kind {
            "section" | "filesection" => {
                for (name, desired) in [("read", 4u64), ("write", 2), ("copy", 1)] {
                    let (view, error) = self.kernel32("MapViewOfFile", &[handle, desired, 0, 0, 0]);
                    out += &Self::result(name, (view, error));
                    if view != 0 {
                        self.kernel32("UnmapViewOfFile", &[view]);
                    }
                }
            }
            "event" => {
                out += &self.wait(handle);
                out += &Self::result("set", self.kernel32("SetEvent", &[handle]));
            }
            "mutex" => {
                out += &self.wait(handle);
                out += &Self::result("release", self.kernel32("ReleaseMutex", &[handle]));
            }
            "semaphore" => {
                out += &self.wait(handle);
                out += &Self::result("release", self.kernel32("ReleaseSemaphore", &[handle, 1, u64::from(SCRATCH)]));
            }
            "process" => {
                out += &Self::result("id", self.kernel32("GetProcessId", &[handle]));
                out += &Self::result("exitcode", self.kernel32("GetExitCodeProcess", &[handle, u64::from(SCRATCH)]));
                out += &self.wait(handle);
            }
            "thread" => {
                out += &Self::result("id", self.kernel32("GetThreadId", &[handle]));
                out += &Self::result("exitcode", self.kernel32("GetExitCodeThread", &[handle, u64::from(SCRATCH)]));
                out += &self.wait(handle);
            }
            "file" => {
                for (name, call) in [("read", "ReadFile"), ("write", "WriteFile")] {
                    self.kernel32("SetFilePointer", &[handle, 0, 0, 0]);
                    out += &Self::result(name, self.kernel32(call, &[handle, u64::from(SCRATCH), 1, u64::from(SCRATCH + 8), 0]));
                }
            }
            _ => unreachable!(),
        }
        out
    }

    /// A fresh full handle to an object of `kind`.
    fn make(&mut self, kind: &str) -> u64 {
        let me = self.me();
        match kind {
            "section" => self.kernel32("CreateFileMappingW", &[me, 0, 4, 0, SIZE, 0]).0,
            "filesection" => {
                let file = self.file;
                self.kernel32("CreateFileMappingW", &[file, 0, 4, 0, SIZE, 0]).0
            }
            "file" => self.open(),
            "event" => self.kernel32("CreateEventW", &[0, 1, 1, 0]).0,
            "mutex" => self.kernel32("CreateMutexW", &[0, 0, 0]).0,
            "semaphore" => self.kernel32("CreateSemaphoreW", &[0, 1, 10, 0]).0,
            "process" => self.dup_here(me, 0, false, 2).unwrap(),
            "thread" => u64::from(super::new_thread_handle(&self.ctx, self.thread)),
            _ => unreachable!(),
        }
    }

    /// The probe's file opened to read and write, sharing everything.
    fn open(&mut self) -> u64 {
        self.m.write_bytes(NAME, b"C:\\xproc1380-f.bin\0").unwrap();
        let (file, error) = self.kernel32("CreateFileA", &[u64::from(NAME), 0xC000_0000, 7, 0, 3, 0x80, 0]);
        assert_ne!(file as u32, u32::MAX, "opened: error {error}");
        file
    }
}

/// The child's part of a case: its line, as the probe's `child` prints it.
fn child_line(child: &mut Proc, kind: &Kind, mode: &str, value: u64, parent: u32) -> String {
    let me = child.me();
    let pseudo = mode.contains("pseudo");
    let mut is = String::new();
    let handle = if mode.starts_with("pull") {
        let (access, mut options) = if mode.contains("pull reduced") || mode.contains("pseudo reduced") {
            (kind.reduced, 0)
        } else if mode.contains("same") || mode.contains("no dup right") {
            (0, 2)
        } else if mode.contains("maximum") {
            (0x0200_0000, 0)
        } else if mode.contains("all of") {
            (kind.all, 0)
        } else {
            (0, 0)
        };
        if mode.contains("close source") {
            options |= 1;
        }
        // (PROCESS_DUP_HANDLE, or PROCESS_QUERY_LIMITED_INFORMATION.)
        let right = if mode.contains("no dup right") { 0x1000 } else { 0x40 };
        let (process, error) = child.kernel32("OpenProcess", &[right, 0, u64::from(parent)]);
        if process == 0 {
            return format!("child open parent err {error}");
        }
        // (The pseudo handles, as they are in any process.)
        let value = match (pseudo, kind.name) {
            (true, "process") => me,
            (true, _) => me - 1,
            _ => value,
        };
        let pulled = child.dup(process, value, me, access, false, options);
        child.kernel32("CloseHandle", &[process]);
        let handle = match pulled {
            Ok(handle) => handle,
            Err(error) => return format!("child dup err {error}"),
        };
        if pseudo && kind.name == "process" {
            let id = child.kernel32("GetProcessId", &[handle]).0 as u32;
            is = format!("; is {}", if id == child.pid() { "self" } else if id == parent { "parent" } else { "other" });
        } else if pseudo {
            let id = child.kernel32("GetThreadId", &[handle]).0 as u32;
            let own = child.kernel32("GetCurrentThreadId", &[]).0 as u32;
            let what = if id == own {
                "self"
            } else if child.kernel32("GetProcessIdOfThread", &[handle]).0 as u32 == parent {
                "parent"
            } else {
                "other"
            };
            is = format!("; is {what}");
        }
        handle
    } else {
        value
    };
    let mut line = child.granted("granted", handle) + &is;
    line += &child.actions(kind.name, handle);
    match child.dup_here(handle, kind.all, false, 0) {
        Ok(up) => {
            line += "; ";
            line += &child.granted("up", up);
            line += &child.actions(kind.name, up);
            child.kernel32("CloseHandle", &[up]);
        }
        Err(error) => line += &format!("; up err {error}"),
    }
    match child.dup_here(handle, 0, false, 2) {
        Ok(same) => {
            line += "; ";
            line += &child.granted("same", same);
            child.kernel32("CloseHandle", &[same]);
        }
        Err(error) => line += &format!("; same err {error}"),
    }
    line
}

/// One case of the probe's, its line.
fn case(parent: &mut Proc, kind: &Kind, mode: &str) -> String {
    let me = parent.me();
    let full = parent.make(kind.name);
    assert_ne!(full, 0, "{} | {mode}", kind.name);
    let inherit = mode.starts_with("inherit");
    let push = mode.starts_with("push");
    let close_source = mode.contains("close source");
    let reduced = parent.dup_here(full, kind.reduced, inherit, 0).unwrap();
    let mut source = if mode.contains("of reduced") { reduced } else { full };
    if mode == "inherit full" {
        parent.kernel32("SetHandleInformation", &[full, 1, 1]);
    } else if inherit {
        source = reduced;
    }
    let mut head = format!("{} | {mode}: parent", kind.name);
    let options = LaunchOptions { inherit, handles: mode.contains("list").then(|| vec![source as u32]), ..Default::default() };
    let mut started = crate::win32::spawn::prepare(&parent.ctx, b"C:\\XPROC1380.EXE", b"XPROC1380.EXE child", b"", options, true);
    let ctx = ApiContext { shared: started.state(), ..Default::default() };
    ctx.shared.borrow_mut().x64 = parent.wide;
    let mut child = Proc { ctx, m: Views::new(if parent.wide { 8 } else { 4 }), wide: parent.wide, thread: 0, file: 0 };
    let child_pid = child.pid();
    if mode.starts_with("pull pseudo") {
        // (The child's thread making the call: GetCurrentThread's there.)
        child.m.thread = crate::win32::tid::new_thread(child_pid);
    }
    let mut value = source;
    if push {
        let (access, mut options) = if mode.contains("push reduced") || mode.contains("pseudo") {
            (kind.reduced, 0)
        } else if mode.contains("same") {
            (0, 2)
        } else if mode.contains("maximum") {
            (0x0200_0000, 0)
        } else if mode.contains("all of") {
            (kind.all, 0)
        } else if mode.contains("generic read") {
            (0x8000_0000, 0)
        } else {
            (0, 0)
        };
        if close_source {
            options |= 1;
        }
        if mode.contains("pseudo") {
            source = if kind.name == "process" { me } else { me - 1 };
        }
        let process = parent.kernel32("OpenProcess", &[0x001F_FFFF, 0, u64::from(child_pid)]).0;
        assert_ne!(process, 0);
        value = match parent.dup(me, source, process, access, false, options) {
            Ok(handle) => handle,
            Err(error) => {
                head += &format!(" dup err {error}");
                0
            }
        };
        parent.kernel32("CloseHandle", &[process]);
    }
    let parent_pid = parent.pid();
    let child_says = child_line(&mut child, kind, mode, value, parent_pid);
    if close_source {
        match parent.kernel32("GetHandleInformation", &[source, u64::from(SCRATCH)]) {
            (0, error) => head += &format!(" source err {error}"),
            _ => head += " source open",
        }
    }
    kobj::with(|k| k.close_all(child_pid));
    if !(close_source && source == reduced) {
        parent.kernel32("CloseHandle", &[reduced]);
    }
    if !(close_source && source == full) {
        parent.kernel32("CloseHandle", &[full]);
    }
    format!("{head}; {child_says}")
}

/// The probe's lines of `modes`, in its order, of OTW's answers.
fn lines(wide: bool, round: &str, modes: &[&str]) -> Vec<String> {
    let drive = crate::win32::crt::TestDir::drive(&format!("{round}-{wide}"));
    ::std::fs::write(drive.join("xproc1380-f.bin"), vec![0u8; SIZE as usize]).unwrap();
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = wide;
        shared.pid = pid;
    }
    let thread = crate::win32::tid::new_thread(pid);
    let mut parent = Proc { ctx, m: Views::new(if wide { 8 } else { 4 }), wide, thread, file: 0 };
    // (Its sleeper is the thread running: GetCurrentThread's.)
    parent.m.thread = thread;
    parent.file = parent.open();
    let mut out = Vec::new();
    for kind in KINDS {
        for &mode in modes {
            if mode.contains("pseudo") && kind.name != "process" && kind.name != "thread" {
                continue;
            }
            out.push(case(&mut parent, kind, mode));
        }
    }
    // The parent exits: what `kobj` keeps of it goes, the files and
    // mappings its children gave it among it (#1493).
    kobj::with(|k| {
        k.end(pid, 0);
        k.close_all(pid);
    });
    out
}

/// Each of `ours` against Windows' line of the same case (of `windows`),
/// every difference told.
fn replay(ours: &[String], windows: &str) {
    let windows: Vec<String> = windows.lines().map(str::to_string).collect();
    let differ: Vec<String> = ours.iter().zip(&windows).filter(|(o, w)| o != w).map(|(o, w)| format!("\n ours: {o}\n Windows: {w}")).collect();
    assert!(differ.is_empty(), "{} lines differ:{}", differ.len(), differ.concat());
    assert_eq!(ours.len(), windows.len());
}

#[test]
fn a_64_bit_programs_handles_keep_their_access_in_another_process_as_on_windows() {
    replay(&lines(true, "xproc1380", MODES), WINDOWS);
}

#[test]
fn a_32_bit_programs_handles_keep_their_access_in_another_process_as_on_windows() {
    replay(&lines(false, "xproc1380", MODES), WINDOWS);
}

/// Round pull1429: the pseudo handles duplicated out of another process
/// (GetCurrentProcess is that process, GetCurrentThread the caller's own
/// thread), a source process handle without PROCESS_DUP_HANDLE refused,
/// and DUPLICATE_CLOSE_SOURCE closing the source's handle (#1429).
#[test]
fn a_64_bit_programs_pulls_out_of_another_process_go_as_on_windows() {
    replay(&lines(true, "xproc1429", PULLS), WINDOWS_1429);
}

#[test]
fn a_32_bit_programs_pulls_out_of_another_process_go_as_on_windows() {
    replay(&lines(false, "xproc1429", PULLS), WINDOWS_1429);
}

/// #1429: a pull reads what the source process published, never asks the
/// source itself: here the source's host thread waits on the puller (as a
/// sandboxed child may wait on its broker) for the whole pull, and its
/// process handle comes out with its access all the same.
#[test]
fn a_handle_is_duplicated_out_of_a_process_whose_thread_waits_on_the_puller() {
    let (made, handed) = ::std::sync::mpsc::channel();
    let (pulled, done) = ::std::sync::mpsc::channel::<()>();
    let source = ::std::thread::spawn(move || {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = true;
            shared.pid = pid;
        }
        let mut source = Proc { ctx, m: Views::new(8), wide: true, thread: 0, file: 0 };
        let me = source.me();
        let reduced = source.dup_here(me, 0x1000, false, 0).unwrap();
        made.send((pid, reduced)).unwrap();
        done.recv().unwrap();
        kobj::with(|k| k.close_all(pid));
    });
    let (source_pid, handle) = handed.recv().unwrap();
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.pid = pid;
    }
    let mut puller = Proc { ctx, m: Views::new(8), wide: true, thread: 0, file: 0 };
    let me = puller.me();
    let process = puller.kernel32("OpenProcess", &[0x40, 0, u64::from(source_pid)]).0;
    assert_ne!(process, 0);
    let copy = puller.dup(process, handle, me, 0, false, 2).expect("pulled");
    assert_eq!(puller.granted("granted", copy), "granted 0x00001000");
    assert_eq!(puller.kernel32("GetProcessId", &[copy]).0 as u32, source_pid);
    pulled.send(()).unwrap();
    source.join().unwrap();
    kobj::with(|k| k.close_all(pid));
}

/// The bug of #1380: Chromium's (Firefox's) shared memory hands its child
/// a read-only region as a section handle duplicated into it with
/// FILE_MAP_READ, and the child checks that the handle cannot map writable
/// views (`CheckPlatformHandlePermissionsCorrespondToMode`).
#[test]
fn a_section_duplicated_read_only_into_a_child_maps_no_writable_view_there() {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.pid = pid;
    }
    let mut parent = Proc { ctx, m: Views::new(8), wide: true, thread: 0, file: 0 };
    let me = parent.me();
    let section = parent.kernel32("CreateFileMappingW", &[me, 0, 4, 0, SIZE, 0]).0;
    let view = parent.kernel32("MapViewOfFile", &[section, 6, 0, 0, 0]).0;
    parent.m.write_bytes(view as u32, b"shared").unwrap();
    let mut started = crate::win32::spawn::prepare(&parent.ctx, b"C:\\CHILD.EXE", b"CHILD.EXE", b"", LaunchOptions::default(), true);
    let ctx = ApiContext { shared: started.state(), ..Default::default() };
    ctx.shared.borrow_mut().x64 = true;
    let mut child = Proc { ctx, m: Views::new(8), wide: true, thread: 0, file: 0 };
    let child_pid = child.pid();
    let process = parent.kernel32("OpenProcess", &[0x001F_FFFF, 0, u64::from(child_pid)]).0;
    // DuplicateHandle(GetCurrentProcess(), section, child, &theirs,
    // FILE_MAP_READ, FALSE, 0).
    let theirs = parent.dup(me, section, process, 4, false, 0).unwrap();
    assert_eq!(child.granted("granted", theirs), "granted 0x00000004");
    let (view, error) = child.kernel32("MapViewOfFile", &[theirs, 2, 0, 0, 0]);
    assert_eq!((view, error), (0, 5), "FILE_MAP_WRITE: ERROR_ACCESS_DENIED");
    let (view, _) = child.kernel32("MapViewOfFile", &[theirs, 4, 0, 0, 0]);
    assert_ne!(view, 0, "FILE_MAP_READ");
    assert_eq!(child.m.read_bytes(view as u32, 6).unwrap(), b"shared");
    // The parent's own handle keeps every right it had.
    assert_eq!(parent.granted("granted", section), "granted 0x000F0007");
    kobj::with(|k| k.close_all(child_pid));
}

/// A copy in `kobj` starts with its source's access, which goes when the
/// handle closes.
#[test]
fn a_kernel_objects_handle_keeps_its_access_until_it_closes() {
    let mut k = kobj::Kernel::default();
    let handle = k.create(1, kobj::Object::Process { pid: 1 }).unwrap();
    k.set_access(1, handle, Some((false, 0x1000)));
    let copy = k.duplicate(1, handle, 2, None).unwrap();
    assert_eq!(k.access(2, copy), Some((false, 0x1000)), "a duplicate starts with its source's");
    let inherited = k.duplicate(1, handle, 3, Some(handle)).unwrap();
    assert_eq!(k.access(3, inherited), Some((false, 0x1000)), "an inherited handle has its parent's");
    k.close(2, copy);
    assert_eq!(k.access(2, copy), None);
    k.set_access(1, handle, None);
    assert_eq!(k.access(1, handle), None, "every right");
    k.close(3, inherited);
    k.close(1, handle);
}

/// The grants an event, a mutex or a semaphore gets (the probe's `push
/// generic read`, `push zero` and `push maximum` lines).
#[test]
fn an_event_duplicated_with_generic_read_or_maximum_allowed_gets_what_windows_grants() {
    use super::access::on_duplicate_object;
    assert_eq!(on_duplicate_object(0x001F_FFFF, 0x8000_0000, 0), 0x0002_0001);
    assert_eq!(on_duplicate_object(0x001F_FFFF, 0x0200_0000, 0), 0);
    assert_eq!(on_duplicate_object(0x001F_FFFF, 0, 0), 0);
    assert_eq!(on_duplicate_object(0x0010_0000, 0x001F_0003, 0), 0x001F_0003, "more than the source had");
    assert_eq!(on_duplicate_object(0x0010_0000, 0, 2), 0x0010_0000);
}

/// Two processes of the harness: a parent and the child it started, each
/// with a drive file `xproc1380-f.bin` of `SIZE` bytes of `fill`.
fn parent_and_child(name: &str, fill: u8) -> (Proc, Proc, crate::win32::crt::TestDir) {
    let drive = crate::win32::crt::TestDir::drive(name);
    ::std::fs::write(drive.join("xproc1380-f.bin"), vec![fill; SIZE as usize]).unwrap();
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.pid = pid;
    }
    let mut parent = Proc { ctx, m: Views::new(8), wide: true, thread: crate::win32::tid::new_thread(pid), file: 0 };
    parent.file = parent.open();
    let mut started = crate::win32::spawn::prepare(&parent.ctx, b"C:\\CHILD.EXE", b"CHILD.EXE", b"", LaunchOptions::default(), true);
    let ctx = ApiContext { shared: started.state(), ..Default::default() };
    ctx.shared.borrow_mut().x64 = true;
    (parent, Proc { ctx, m: Views::new(8), wide: true, thread: 0, file: 0 }, drive)
}

/// A thread handle put into another process (#1400) is signalled there
/// once the thread ends, and a wait on it is woken then.
#[test]
fn a_thread_put_into_another_process_is_signalled_there_when_it_ends() {
    let (mut parent, mut child, _drive) = parent_and_child("xproc1400-thread", 0);
    let me = parent.me();
    let thread = parent.make("thread");
    let process = parent.kernel32("OpenProcess", &[0x001F_FFFF, 0, u64::from(child.pid())]).0;
    let theirs = parent.dup(me, thread, process, 0, false, 2).unwrap();
    assert_eq!(child.kernel32("GetThreadId", &[theirs]).0, u64::from(parent.thread));
    assert_eq!(child.wait(theirs), "; wait 0x102", "running");
    // A wait on it in `kobj` (not taken in yet) is woken by the end.
    let later = parent.dup(me, thread, process, 0, false, 2).unwrap();
    let id = kobj::with(|k| k.object_id(child.pid(), later as u32)).unwrap();
    crate::win32::tid::thread_ended(parent.thread);
    kobj::with(|k| {
        k.thread_ended(parent.thread);
        assert!(k.take_woken().contains(&(child.pid(), kobj::KEY_HANDLE | later)), "its waiters woken ({id})");
    });
    assert_eq!(child.wait(theirs), "; wait 0x0", "ended");
    assert_eq!(child.wait(later), "; wait 0x0");
    kobj::with(|k| k.close_all(child.pid()));
}

/// A file's mapping put into another process (#1400) maps views of the
/// same file there, with the access it was given; what the giver writes
/// to the file is in a view mapped after (a view's bytes are its own
/// process's: what one process's view writes reaches another's views only
/// through the file, #1401).
#[test]
fn a_files_mapping_put_into_another_process_maps_the_file_there() {
    let (mut parent, mut child, _drive) = parent_and_child("xproc1400-mapping", b'.');
    let me = parent.me();
    let mapping = parent.make("filesection");
    let process = parent.kernel32("OpenProcess", &[0x001F_FFFF, 0, u64::from(child.pid())]).0;
    let theirs = parent.dup(me, mapping, process, 4, false, 1).unwrap();
    assert_eq!(parent.kernel32("GetHandleInformation", &[mapping, u64::from(SCRATCH)]), (0, 6), "DUPLICATE_CLOSE_SOURCE closed it");
    assert_eq!(child.granted("granted", theirs), "granted 0x00000004");
    assert_eq!(child.kernel32("MapViewOfFile", &[theirs, 2, 0, 0, 0]), (0, 5), "FILE_MAP_WRITE");
    let view = child.kernel32("MapViewOfFile", &[theirs, 4, 0, 0, 0]).0;
    assert_ne!(view, 0);
    assert_eq!(child.m.read_bytes(view as u32, 2).unwrap(), b"..");
    let file = parent.file;
    parent.m.write_bytes(SCRATCH, b"xy").unwrap();
    assert_eq!(parent.kernel32("WriteFile", &[file, u64::from(SCRATCH), 2, u64::from(SCRATCH + 8), 0]).0, 1);
    let again = child.kernel32("MapViewOfFile", &[theirs, 4, 0, 0, 0]).0;
    assert_eq!(child.m.read_bytes(again as u32, 2).unwrap(), b"xy");
    assert_eq!(child.kernel32("CloseHandle", &[theirs]).0, 1);
    assert_eq!(child.kernel32("MapViewOfFile", &[theirs, 4, 0, 0, 0]).0, 0, "closed");
    kobj::with(|k| k.close_all(child.pid()));
}
