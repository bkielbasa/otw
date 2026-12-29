//! What each call on a process or thread handle needs of it in another
//! process (#1364), replayed against what Windows printed for
//! `access1364.c` (`testdata/access1364-windows.txt`, the same on Server
//! 2025 and 2022, 64-bit and 32-bit): a parent puts a full process or
//! thread handle into a child with a mask (DuplicateHandle into it, or
//! DUPLICATE_SAME_ACCESS) or lets it inherit a copy of that mask, and the
//! child prints the handle's granted mask (NtQueryObject) and what each
//! call on it does.
//!
//! Each case runs with two processes in the harness: the parent, whose own
//! process and running thread the handles are of (the probe's were of a
//! third, sleeping process), and the child `spawn::prepare` made. The
//! waits, GetExitCode*, GetProcessId, GetThreadId and GetProcessIdOfThread
//! are made and must print what Windows printed. A call Windows refused
//! is made too and must fail as there (its value, ERROR_ACCESS_DENIED); one
//! Windows let through is only checked to pass `access::refused_call` (it
//! would suspend, end or write to the parent), and both sides print it as
//! `ok`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::{kobj, ApiContext, LaunchOptions};

const WINDOWS: &str = include_str!("../testdata/access1364-windows.txt");
/// The second round (#1521): the NTDLL forms and VirtualFreeEx, each
/// printed `LABEL 0xSTATUS` (VirtualFreeEx `LABEL VALUE err N`).
const NT_WINDOWS: &str = include_str!("../testdata/access1364-nt-windows.txt");
const OUT: u32 = 0x2000;
const INFO: u32 = 0x2400;
const SCRATCH: u32 = 0x2600;

/// The calls each kind's line has after the waits and queries that are
/// made, in the probe's order, with the KERNEL32 name and whether the
/// handle is the second argument (QueueUserAPC).
const PROCESS_CALLS: &[(&str, &str)] = &[
    ("times", "GetProcessTimes"),
    ("getpriority", "GetPriorityClass"),
    ("setpriority", "SetPriorityClass"),
    ("wow64", "IsWow64Process"),
    ("imagename", "QueryFullProcessImageNameW"),
    ("read", "ReadProcessMemory"),
    ("write", "WriteProcessMemory"),
    ("query", "VirtualQueryEx"),
    ("protect", "VirtualProtectEx"),
    ("alloc", "VirtualAllocEx"),
    ("terminate", "TerminateProcess"),
];

const THREAD_CALLS: &[(&str, &str)] = &[
    ("times", "GetThreadTimes"),
    ("getpriority", "GetThreadPriority"),
    ("setpriority", "SetThreadPriority"),
    ("suspend", "SuspendThread"),
    ("resume", "ResumeThread"),
    ("getcontext", "GetThreadContext"),
    ("setcontext", "SetThreadContext"),
    ("apc", "QueueUserAPC"),
    ("terminate", "TerminateThread"),
];

const NT_PROCESS_CALLS: &[(&str, &str)] = &[
    ("read", "NtReadVirtualMemory"),
    ("write", "NtWriteVirtualMemory"),
    ("query", "NtQueryVirtualMemory"),
    ("protect", "NtProtectVirtualMemory"),
    ("alloc", "NtAllocateVirtualMemory"),
    ("qipbasic", "NtQueryInformationProcess"),
    ("qiptimes", "NtQueryInformationProcess"),
    ("qipwow64", "NtQueryInformationProcess"),
    ("qipimage", "NtQueryInformationProcess"),
    ("dupfrom", "NtDuplicateObject"),
    ("dupto", "NtDuplicateObject"),
    ("free", "NtFreeVirtualMemory"),
    ("virtualfreeex", "VirtualFreeEx"),
    ("terminate", "NtTerminateProcess"),
];

const NT_THREAD_CALLS: &[(&str, &str)] = &[
    ("suspend", "NtSuspendThread"),
    ("resume", "NtResumeThread"),
    ("getcontext", "NtGetContextThread"),
    ("setcontext", "NtSetContextThread"),
    ("apc", "NtQueueApcThread"),
    ("qitbasic", "NtQueryInformationThread"),
    ("qittimes", "NtQueryInformationThread"),
    ("qitquerystart", "NtQueryInformationThread"),
    ("sitpriority", "NtSetInformationThread"),
    ("sitbase", "NtSetInformationThread"),
    ("sithide", "NtSetInformationThread"),
    ("terminate", "NtTerminateThread"),
];

/// The arguments of a round-2 call: the handle, the information class
/// the label names, scratch pointers elsewhere.
fn nt_args(label: &str, handle: u64, me: u64, out: u64, wide: bool) -> Vec<u64> {
    let pointer = if wide { 8 } else { 4 };
    let class = match label {
        "qipbasic" | "qitbasic" => Some(0),
        "qiptimes" | "qittimes" => Some(if label == "qiptimes" { 4 } else { 1 }),
        "qipwow64" => Some(26),
        "qipimage" => Some(27),
        "qitquerystart" => Some(9),
        "sitpriority" => Some(2),
        "sitbase" => Some(3),
        "sithide" => Some(17),
        _ => None,
    };
    match (label, class) {
        ("query", _) => vec![handle, out, 0, out + 8, 0x30, out + 16, 0],
        ("dupfrom", _) => vec![handle, 4, me, out, 0, 0, 2],
        ("dupto", _) => vec![me, me, handle, out, 0, 0, 2],
        (_, Some(class)) => {
            // (The buffer and its length as the probe made them; the
            // returned length after them.)
            let length = match label {
                "qipbasic" => 6 * pointer,
                "qiptimes" | "qittimes" => 32,
                "qipimage" => 64,
                "qitbasic" => if wide { 48 } else { 28 },
                "sitpriority" | "sitbase" => 4,
                "sithide" => 0,
                _ => pointer,
            };
            vec![handle, class, out + 8, length, out + 100, 0, 0]
        }
        _ => vec![handle, out, out + 8, out + 16, out + 24, out + 32, 0],
    }
}

struct Proc {
    ctx: ApiContext,
    m: Views,
    wide: bool,
}

impl Proc {
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        // (The probe's SetLastError(0): a 64-bit thread's is in its TEB.)
        self.ctx.shared.borrow_mut().last_error = 0;
        let teb = self.m.current_tib();
        let _ = self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, 0);
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        // (A DWORD or a BOOL: the probe prints its low 32 bits.)
        (u64::from(outcome.value), self.ctx.shared.borrow().last_error)
    }

    fn kernel32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.call("kernel32.dll", name, args)
    }

    fn me(&self) -> u64 {
        if self.wide { u64::MAX } else { u64::from(u32::MAX) }
    }

    fn ptr(&mut self, at: u32) -> u64 {
        if self.wide { self.m.read_u64(at).unwrap() } else { u64::from(self.m.read_u32(at).unwrap()) }
    }

    fn dup(&mut self, from: u64, handle: u64, to: u64, access: u32, inherit: bool, options: u32) -> u64 {
        self.m.write_bytes(OUT, &[0; 8]).unwrap();
        let (done, error) = self.kernel32("DuplicateHandle", &[from, handle, to, u64::from(OUT), u64::from(access), u64::from(inherit), u64::from(options)]);
        assert_ne!(done, 0, "DuplicateHandle: error {error}");
        self.ptr(OUT)
    }

    fn granted(&mut self, handle: u64) -> String {
        self.m.write_bytes(INFO, &[0; 56]).unwrap();
        let (status, _) = self.call("ntdll.dll", "NtQueryObject", &[handle, 0, u64::from(INFO), 56, u64::from(SCRATCH + 0x40)]);
        assert_eq!(status as u32, 0);
        format!("granted 0x{:08X}", self.m.read_u32(INFO + 4).unwrap())
    }

    /// The probe's `show` of a call made.
    fn made(&mut self, label: &str, dll: &str, name: &str, args: &[u64], nonzero: bool) -> String {
        let (value, error) = self.call(dll, name, args);
        let value = if nonzero { u64::from(value != 0) } else { value };
        format!("; {label} {value} err {error}")
    }

    /// The second round's child: its line, the calls Windows let through
    /// `ok`, the others made.
    fn nt_line(&mut self, kind: &str, handle: u64, windows: &[(String, bool)]) -> String {
        let out = u64::from(OUT);
        let me = self.me();
        let mut line = self.granted(handle);
        let calls = if kind == "ntprocess" { NT_PROCESS_CALLS } else { NT_THREAD_CALLS };
        for &(label, name) in calls {
            let args = nt_args(label, handle, me, out, self.wide);
            let allowed = windows.iter().find(|(l, _)| l == label).map(|&(_, ok)| ok).unwrap_or_else(|| panic!("{label}"));
            if allowed {
                let wide: Vec<u64> = args.iter().map(|&a| if self.wide { a } else { a & 0xFFFF_FFFF }).collect();
                match super::access::refused_call(&self.ctx, name, &wide) {
                    None => line += &format!("; {label} ok"),
                    Some((value, _)) => line += &format!("; {label} refused {value}"),
                }
            } else if name == "VirtualFreeEx" {
                let (value, error) = self.kernel32(name, &args);
                line += &format!("; {label} {value} err {error}");
            } else {
                let (value, _) = self.call("ntdll.dll", name, &args);
                line += &format!("; {label} 0x{:08X}", value as u32);
            }
        }
        line
    }

    /// The child's part: its line, the calls Windows let through `ok`.
    fn line(&mut self, kind: &str, handle: u64, windows: &[(String, bool)]) -> String {
        if kind.starts_with("nt") {
            return self.nt_line(kind, handle, windows);
        }
        let out = u64::from(OUT);
        let mut line = self.granted(handle);
        // (WaitForMultipleObjects' array of the one handle.)
        if self.wide { self.m.write_u64(SCRATCH, handle).unwrap() } else { self.m.write_u32(SCRATCH, handle as u32).unwrap() }
        line += &self.made("wait", "kernel32.dll", "WaitForSingleObject", &[handle, 0], false);
        line += &self.made("waitmulti", "kernel32.dll", "WaitForMultipleObjects", &[1, u64::from(SCRATCH), 0, 0], false);
        line += &self.made("msgwait", "user32.dll", "MsgWaitForMultipleObjects", &[1, u64::from(SCRATCH), 0, 0, 0x4FF], false);
        let calls = if kind == "process" {
            line += &self.made("exitcode", "kernel32.dll", "GetExitCodeProcess", &[handle, out], false);
            line += &self.made("id", "kernel32.dll", "GetProcessId", &[handle], true);
            PROCESS_CALLS
        } else {
            line += &self.made("exitcode", "kernel32.dll", "GetExitCodeThread", &[handle, out], false);
            line += &self.made("id", "kernel32.dll", "GetThreadId", &[handle], true);
            line += &self.made("processid", "kernel32.dll", "GetProcessIdOfThread", &[handle], true);
            THREAD_CALLS
        };
        for &(label, name) in calls {
            // (Pointers into scratch memory: a refused call reads none.)
            let args: Vec<u64> = if name == "QueueUserAPC" { vec![0x1000, handle, 0] } else { vec![handle, out, out + 8, out + 16, out + 24] };
            let allowed = windows.iter().find(|(l, _)| l == label).map(|&(_, ok)| ok).unwrap_or_else(|| panic!("{label}"));
            if allowed {
                let wide: Vec<u64> = args.iter().map(|&a| if self.wide { a } else { a & 0xFFFF_FFFF }).collect();
                match super::access::refused_call(&self.ctx, name, &wide) {
                    None => line += &format!("; {label} ok"),
                    Some((value, _)) => line += &format!("; {label} refused {value}"),
                }
            } else {
                let (value, error) = self.kernel32(name, &args);
                line += &format!("; {label} {value} err {error}");
            }
        }
        line
    }
}

/// A Windows line's calls of `calls`, `ok` where they did not fail with
/// ERROR_ACCESS_DENIED (whose value then is not OTW's to print), and
/// whether each was let through.
fn normalized(windows: &str, calls: &[(&str, &str)]) -> (String, Vec<(String, bool)>) {
    let mut allowed = Vec::new();
    let parts: Vec<String> = windows
        .split("; ")
        .map(|part| {
            let label = part.split(' ').next().unwrap_or("");
            if calls.iter().any(|&(l, _)| l == label) {
                let ok = !part.ends_with(" err 5") && !part.ends_with(" 0xC0000022");
                allowed.push((label.to_string(), ok));
                if ok {
                    return format!("{label} ok");
                }
            }
            part.to_string()
        })
        .collect();
    (parts.join("; "), allowed)
}

/// One of the probe's cases (`KIND | MODE`), OTW's line of it.
fn case(parent: &mut Proc, thread: u32, kind: &str, mode: &str, windows: &[(String, bool)]) -> String {
    let me = parent.me();
    let full = if kind.ends_with("process") { parent.dup(me, me, me, 0, false, 2) } else { u64::from(super::new_thread_handle(&parent.ctx, thread)) };
    let inherit = mode.starts_with("inherit");
    let same = mode == "push same";
    let mask = mode.rsplit(' ').next().and_then(|m| u32::from_str_radix(m.trim_start_matches("0x"), 16).ok()).unwrap_or(0);
    let inherited = inherit.then(|| parent.dup(me, full, me, mask, true, 0));
    let options = LaunchOptions { inherit, ..Default::default() };
    let mut started = crate::win32::spawn::prepare(&parent.ctx, b"C:\\ACCESS1364.EXE", b"ACCESS1364.EXE child", b"", options, true);
    let ctx = ApiContext { shared: started.state(), ..Default::default() };
    ctx.shared.borrow_mut().x64 = parent.wide;
    let mut child = Proc { ctx, m: Views::new(if parent.wide { 8 } else { 4 }), wide: parent.wide };
    let child_pid = child.ctx.shared.borrow().pid;
    let value = match inherited {
        Some(handle) => handle,
        None => {
            let process = parent.kernel32("OpenProcess", &[0x001F_FFFF, 0, u64::from(child_pid)]).0;
            assert_ne!(process, 0);
            let value = parent.dup(me, full, process, if same { 0 } else { mask }, false, if same { 2 } else { 0 });
            parent.kernel32("CloseHandle", &[process]);
            value
        }
    };
    let line = format!("{kind} | {mode}: {}", child.line(kind, value, windows));
    kobj::with(|k| k.close_all(child_pid));
    if let Some(handle) = inherited {
        parent.kernel32("CloseHandle", &[handle]);
    }
    parent.kernel32("CloseHandle", &[full]);
    line
}

fn replay(wide: bool) {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = wide;
        shared.pid = pid;
    }
    let thread = crate::win32::tid::new_thread(pid);
    let mut parent = Proc { ctx, m: Views::new(if wide { 8 } else { 4 }), wide };
    parent.m.thread = thread;
    let mut differ = Vec::new();
    for windows in WINDOWS.lines().chain(NT_WINDOWS.lines()) {
        let (head, _) = windows.split_once(": ").unwrap();
        let (kind, mode) = head.split_once(" | ").unwrap();
        let calls = match kind {
            "process" => PROCESS_CALLS,
            "thread" => THREAD_CALLS,
            "ntprocess" => NT_PROCESS_CALLS,
            _ => NT_THREAD_CALLS,
        };
        let (expected, allowed) = normalized(windows, calls);
        let ours = case(&mut parent, thread, kind, mode, &allowed);
        if ours != expected {
            differ.push(format!("\n ours:    {ours}\n Windows: {expected}"));
        }
    }
    kobj::with(|k| {
        k.end(pid, 0);
        k.close_all(pid);
    });
    assert!(differ.is_empty(), "{} lines differ:{}", differ.len(), differ.concat());
}

#[test]
fn a_64_bit_programs_process_and_thread_calls_need_the_rights_windows_needs_of_a_handle_from_another_process() {
    replay(true);
}

#[test]
fn a_32_bit_programs_process_and_thread_calls_need_the_rights_windows_needs_of_a_handle_from_another_process() {
    replay(false);
}

#[test]
fn every_call_the_table_checks_is_in_the_measured_lines() {
    for call in super::access::CALLS {
        // (#2588: nana2588.cpp's lines, replayed in procs/affinity_tests.rs.)
        if call.name.ends_with("AffinityMask") {
            continue;
        }
        let listed = PROCESS_CALLS.iter().chain(THREAD_CALLS).chain(NT_PROCESS_CALLS).chain(NT_THREAD_CALLS).any(|&(_, name)| name == call.name);
        assert!(listed, "{} is not replayed", call.name);
    }
}

#[test]
fn a_thread_handle_given_without_terminate_ends_no_thread_before_the_call_is_checked() {
    // (#595: TerminateThread on a thread of the process's own by a handle
    // of its own marks the thread before the call; #1364: not by one
    // without THREAD_TERMINATE.)
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let thread = crate::win32::tid::new_thread(pid);
    let other = crate::win32::tid::new_thread(pid);
    let mut p = Proc { ctx, m: Views::new(4), wide: false };
    p.m.thread = thread;
    let full = u64::from(super::new_thread_handle(&p.ctx, other));
    assert_eq!(crate::kernel::terminate::thread_of_handle(pid, full as u32), Some(other));
    let me = p.me();
    let narrow = p.dup(me, full, me, 0x0010_0800, false, 0);
    assert_eq!(crate::kernel::terminate::thread_of_handle(pid, narrow as u32), None);
    let (done, error) = p.kernel32("TerminateThread", &[narrow, 7]);
    assert_eq!((done, error), (0, 5));
    let terminating = p.dup(me, narrow, me, 1, false, 0);
    assert_eq!(crate::kernel::terminate::thread_of_handle(pid, terminating as u32), Some(other));
    for handle in [terminating, narrow, full] {
        p.kernel32("CloseHandle", &[handle]);
    }
    kobj::with(|k| k.close_all(pid));
}

#[test]
fn a_pseudo_handle_and_an_information_class_not_measured_are_not_refused() {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let thread = crate::win32::tid::new_thread(pid);
    let mut p = Proc { ctx, m: Views::new(4), wide: false };
    p.m.thread = thread;
    let me = p.me();
    let full = p.dup(me, me, me, 0, false, 2);
    let narrow = p.dup(me, full, me, 0x0010_0000, false, 0);
    // (Class 0 is measured, class 3 is not.)
    assert!(super::access::refused_call(&p.ctx, "NtQueryInformationProcess", &[narrow, 0, 0, 0, 0]).is_some());
    assert!(super::access::refused_call(&p.ctx, "NtQueryInformationProcess", &[narrow, 3, 0, 0, 0]).is_none());
    assert!(super::access::refused_call(&p.ctx, "NtReadVirtualMemory", &[me, 0, 0, 0, 0]).is_none());
    assert!(super::access::refused_call(&p.ctx, "NtReadVirtualMemory", &[narrow, 0, 0, 0, 0]).is_some());
    // (The target of NtDuplicateObject is checked as well as the source.)
    assert!(super::access::refused_call(&p.ctx, "NtDuplicateObject", &[me, me, narrow, 0, 0, 0, 2]).is_some());
    assert!(super::access::refused_call(&p.ctx, "NtDuplicateObject", &[me, me, me, 0, 0, 0, 2]).is_none());
    for handle in [narrow, full] {
        p.kernel32("CloseHandle", &[handle]);
    }
    kobj::with(|k| k.close_all(pid));
}
