//! A named object's A and W calls reach the same object (#1506):
//! OpenFileMappingA answered ERROR_FILE_NOT_FOUND for every name (it went
//! to `misc`, not to the code that serves OpenFileMappingW), a 32-bit
//! program's CreateFileMappingA made a section of its own process that no
//! name reached, and every A call read its name as UTF-8, not in the ANSI
//! code page (a name with "é" made by the A call was another object than
//! the W call's). For each pair of the family (the Create and Open calls,
//! their Ex forms, a named pipe and CreateFile of it), in 64-bit and
//! 32-bit processes: made by one form, opened (and made again: the same
//! object, ERROR_ALREADY_EXISTS) by the other, in the same process and in
//! another, with `Local\`, `Global\` and a name with a character outside
//! ASCII. And a name another kind of object has is ERROR_INVALID_HANDLE,
//! made or opened, as on Windows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::gdi::dib_view_tests::Views;
use crate::win32::kobj;
use crate::win32::{ApiContext, GuestMemory, ImportName};

const CREATOR_NAME: u32 = 0x6E00;
const OPENER_NAME: u32 = 0x6F00;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_ALREADY_EXISTS: u32 = 183;

/// A process of the test, 64-bit (`wide`) or 32-bit.
struct P {
    ctx: ApiContext,
    m: Views,
    wide: bool,
}

impl P {
    fn new(wide: bool) -> P {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = wide;
            shared.pid = pid;
        }
        let mut m = Views::new(if wide { 8 } else { 4 });
        crate::win32::nt::thread_info_tests::image(&mut m);
        P { ctx, m, wide }
    }

    fn pid(&self) -> u32 {
        self.ctx.shared.borrow().pid
    }

    /// The call's value as the program has it, and GetLastError.
    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = 0;
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    /// INVALID_HANDLE_VALUE as the program passes it.
    fn none(&self) -> u64 {
        if self.wide { u64::MAX } else { u64::from(u32::MAX) }
    }

    /// `text` at `at` as `function` reads it: UTF-16 for a W function,
    /// else in the ANSI code page (Windows-1252: "é" is 0xE9).
    fn text(&mut self, at: u32, function: &str, text: &str) -> u64 {
        let bytes = if function.ends_with('W') {
            text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
        } else {
            [crate::win32::unicode::string_to_cp(text), vec![0]].concat()
        };
        self.m.write_bytes(at, &bytes).unwrap();
        u64::from(at)
    }

    fn close(&mut self, handle: u64) {
        assert_eq!(self.call("CloseHandle", &[handle]).0, 1, "CloseHandle {handle:#x}");
    }

    fn end(self) {
        let pid = self.pid();
        drop(self);
        kobj::with(|k| k.close_all(pid));
    }
}

/// A pair of the family: its create call (W form, A form), the open call
/// (W, A), and each one's arguments for a name at the address given.
struct Family {
    label: &'static str,
    create: [&'static str; 2],
    open: [&'static str; 2],
    /// Whether the open call's failure is INVALID_HANDLE_VALUE (CreateFile)
    /// rather than NULL, and the name the object's own (no `Local\`).
    pipe: bool,
}

const FAMILIES: &[Family] = &[
    Family { label: "mapping", create: ["CreateFileMappingW", "CreateFileMappingA"], open: ["OpenFileMappingW", "OpenFileMappingA"], pipe: false },
    Family { label: "event", create: ["CreateEventW", "CreateEventA"], open: ["OpenEventW", "OpenEventA"], pipe: false },
    Family { label: "eventex", create: ["CreateEventExW", "CreateEventExA"], open: ["OpenEventW", "OpenEventA"], pipe: false },
    Family { label: "mutex", create: ["CreateMutexW", "CreateMutexA"], open: ["OpenMutexW", "OpenMutexA"], pipe: false },
    Family { label: "mutexex", create: ["CreateMutexExW", "CreateMutexExA"], open: ["OpenMutexW", "OpenMutexA"], pipe: false },
    Family { label: "semaphore", create: ["CreateSemaphoreW", "CreateSemaphoreA"], open: ["OpenSemaphoreW", "OpenSemaphoreA"], pipe: false },
    // (KERNEL32 has no CreateSemaphoreExA.)
    Family { label: "semaphoreex", create: ["CreateSemaphoreExW", "CreateSemaphoreA"], open: ["OpenSemaphoreW", "OpenSemaphoreA"], pipe: false },
    Family { label: "timer", create: ["CreateWaitableTimerW", "CreateWaitableTimerA"], open: ["OpenWaitableTimerW", "OpenWaitableTimerA"], pipe: false },
    Family { label: "timerex", create: ["CreateWaitableTimerExW", "CreateWaitableTimerExA"], open: ["OpenWaitableTimerW", "OpenWaitableTimerA"], pipe: false },
    Family { label: "job", create: ["CreateJobObjectW", "CreateJobObjectA"], open: ["OpenJobObjectW", "OpenJobObjectA"], pipe: false },
    Family { label: "pipe", create: ["CreateNamedPipeW", "CreateNamedPipeA"], open: ["CreateFileW", "CreateFileA"], pipe: true },
];

/// The create call's arguments for the name at `name`.
fn create_args(p: &P, function: &str, name: u64) -> Vec<u64> {
    match function.trim_end_matches(['W', 'A']) {
        // (file, attributes, PAGE_READWRITE, size, name)
        "CreateFileMapping" => vec![p.none(), 0, 4, 0, 0x1000, name],
        // (attributes, manual reset, not set, name)
        "CreateEvent" => vec![0, 1, 0, name],
        // (attributes, name, CREATE_EVENT_MANUAL_RESET, EVENT_ALL_ACCESS)
        "CreateEventEx" => vec![0, name, 1, 0x1F_0003],
        "CreateMutex" => vec![0, 0, name],
        "CreateMutexEx" => vec![0, name, 0, 0x1F_0001],
        "CreateSemaphore" => vec![0, 0, 1, name],
        "CreateSemaphoreEx" => vec![0, 0, 1, name, 0, 0x1F_0003],
        "CreateWaitableTimer" => vec![0, 1, name],
        "CreateWaitableTimerEx" => vec![0, name, 1, 0x1F_0003],
        "CreateJobObject" => vec![0, name],
        // (name, PIPE_ACCESS_DUPLEX, byte mode, unlimited instances, buffers, timeout, attributes)
        "CreateNamedPipe" => vec![name, 3, 0, 255, 0x1000, 0x1000, 0, 0],
        other => panic!("{other}"),
    }
}

/// The open call's arguments for the name at `name` (all access).
fn open_args(function: &str, name: u64) -> Vec<u64> {
    match function.trim_end_matches(['W', 'A']) {
        "OpenFileMapping" => vec![0xF_001F, 0, name],
        "OpenEvent" | "OpenSemaphore" | "OpenWaitableTimer" => vec![0x1F_0003, 0, name],
        "OpenMutex" => vec![0x1F_0001, 0, name],
        "OpenJobObject" => vec![0x1F_001F, 0, name],
        // (name, GENERIC_READ | GENERIC_WRITE, no sharing, attributes, OPEN_EXISTING)
        "CreateFile" => vec![name, 0xC000_0000, 0, 0, 3, 0, 0],
        other => panic!("{other}"),
    }
}

fn names(family: &Family, n: usize) -> Vec<String> {
    let label = family.label;
    if family.pipe {
        vec![format!("\\\\.\\pipe\\otw1506-{label}-{n}"), format!("\\\\.\\pipe\\otw1506-Café-{label}-{n}")]
    } else {
        vec![format!("Local\\otw1506-{label}-{n}"), format!("Global\\otw1506-{label}-{n}"), format!("Local\\otw1506-Café-{label}-{n}")]
    }
}

/// Every pair's A and W forms, both ways, in one process and across two:
/// the misses, as lines.
fn misses(wide: bool) -> Vec<String> {
    let mut creator = P::new(wide);
    let mut other = P::new(wide);
    let mut missed = Vec::new();
    let mut n = 0;
    for family in FAMILIES {
        for (made_by, opened_by) in [(0, 1), (1, 0)] {
            for elsewhere in [false, true] {
                for name in names(family, n) {
                    n += 1;
                    let name = format!("{name}-{}", creator.pid());
                    let create = family.create[made_by];
                    let (open, create_again) = (family.open[opened_by], family.create[opened_by]);
                    let what = format!("{}-bit {create} then {open}{} of {name:?}", if wide { 64 } else { 32 }, if elsewhere { " in another process" } else { "" });
                    let at = creator.text(CREATOR_NAME, create, &name);
                    let args = create_args(&creator, create, at);
                    let (made, error) = creator.call(create, &args);
                    if made == 0 || made == creator.none() || error != 0 {
                        missed.push(format!("{what}: {create} gave {made:#x}, error {error}"));
                        continue;
                    }
                    let opener = if elsewhere { &mut other } else { &mut creator };
                    let at = opener.text(OPENER_NAME, open, &name);
                    let (opened, error) = opener.call(open, &open_args(open, at));
                    let opened_ok = opened != 0 && opened != opener.none();
                    if !opened_ok {
                        missed.push(format!("{what}: {open} gave {opened:#x}, error {error}"));
                    }
                    // Made again by the other form: the same object (not
                    // for a pipe: another instance of it).
                    let mut again = 0;
                    if !family.pipe {
                        let at = opener.text(OPENER_NAME, create_again, &name);
                        let args = create_args(opener, create_again, at);
                        let (handle, error) = opener.call(create_again, &args);
                        if handle == 0 || error != ERROR_ALREADY_EXISTS {
                            missed.push(format!("{what}: {create_again} again gave {handle:#x}, error {error}"));
                        }
                        again = handle;
                    }
                    let none = opener.none();
                    for handle in [opened, again].into_iter().filter(|&h| h != 0 && h != none) {
                        opener.close(handle);
                    }
                    creator.close(made);
                }
            }
        }
    }
    creator.end();
    other.end();
    missed
}

#[test]
fn a_named_objects_a_and_w_calls_reach_the_same_object_in_any_process() {
    let mut missed = misses(true);
    missed.extend(misses(false));
    assert!(missed.is_empty(), "{} misses:\n{}", missed.len(), missed.join("\n"));
}

/// An event's name is no section's and a section's no event's, made or
/// opened: ERROR_INVALID_HANDLE, by the A and the W calls, as on Windows.
#[test]
fn a_name_another_kind_of_object_has_is_error_invalid_handle() {
    for wide in [true, false] {
        let mut p = P::new(wide);
        let pid = p.pid();
        let bits = if wide { 64 } else { 32 };
        for function in ["W", "A"] {
            let event = format!("Local\\otw1506-clash-event-{function}-{pid}");
            let at = p.text(CREATOR_NAME, "CreateEventW", &event);
            let (made, _) = p.call("CreateEventW", &[0, 1, 0, at]);
            assert_ne!(made, 0);
            let create = format!("CreateFileMapping{function}");
            let at = p.text(OPENER_NAME, &create, &event);
            let args = create_args(&p, &create, at);
            assert_eq!(p.call(&create, &args), (0, ERROR_INVALID_HANDLE), "{bits}-bit {create} of an event's name");
            let open = format!("OpenFileMapping{function}");
            assert_eq!(p.call(&open, &open_args(&open, at)), (0, ERROR_INVALID_HANDLE), "{bits}-bit {open} of an event's name");
            p.close(made);

            let section = format!("Local\\otw1506-clash-section-{function}-{pid}");
            let at = p.text(CREATOR_NAME, "CreateFileMappingW", &section);
            let args = create_args(&p, "CreateFileMappingW", at);
            let (made, _) = p.call("CreateFileMappingW", &args);
            assert_ne!(made, 0);
            for (create, args) in [(format!("CreateEvent{function}"), vec![0, 1, 0]), (format!("CreateMutex{function}"), vec![0, 0])] {
                let at = p.text(OPENER_NAME, &create, &section);
                let args = [args, vec![at]].concat();
                assert_eq!(p.call(&create, &args), (0, ERROR_INVALID_HANDLE), "{bits}-bit {create} of a section's name");
            }
            let open = format!("OpenEvent{function}");
            let at = p.text(OPENER_NAME, &open, &section);
            assert_eq!(p.call(&open, &open_args(&open, at)), (0, ERROR_INVALID_HANDLE), "{bits}-bit {open} of a section's name");
            p.close(made);
        }
        p.end();
    }
}

/// Every pair of kinds among event, mutex, semaphore, timer, job and
/// paging-file section, as sec1504.c's `clash` round measured it on
/// Windows Server 2025 and 2022, x64 and x86 (#1510): one kind holds a
/// name, another kind's Open and Create calls of it give no handle and
/// ERROR_INVALID_HANDLE, OpenJobObject and CreateJobObject too.
#[test]
fn every_pair_of_kinds_clashing_on_a_name_answers_as_windows() {
    let lines = include_str!("../testdata/sec1504-clash-windows.txt");
    let calls = |kind: &str| match kind {
        "event" => ("CreateEvent", "OpenEvent"),
        "mutex" => ("CreateMutex", "OpenMutex"),
        "semaphore" => ("CreateSemaphore", "OpenSemaphore"),
        "timer" => ("CreateWaitableTimer", "OpenWaitableTimer"),
        "job" => ("CreateJobObject", "OpenJobObject"),
        "section" => ("CreateFileMapping", "OpenFileMapping"),
        other => panic!("{other}"),
    };
    let mut checked = 0;
    for wide in [true, false] {
        for suffix in ["W", "A"] {
            let mut p = P::new(wide);
            let pid = p.pid();
            let mut holder: Option<(String, u64)> = None;
            for line in lines.lines().map(str::trim).filter(|l| l.starts_with("clash ")) {
                let words: Vec<&str> = line.split_whitespace().collect();
                let kind = words[1].strip_prefix("holder=").unwrap();
                if words[2].starts_with("made=") {
                    assert_eq!(words[2], "made=ok");
                    if let Some((_, handle)) = holder.take() {
                        p.close(handle);
                    }
                    let name = format!("Local\\otw1510-{kind}-{suffix}-{pid}");
                    let create = format!("{}W", calls(kind).0);
                    let at = p.text(CREATOR_NAME, &create, &name);
                    let args = create_args(&p, &create, at);
                    let (made, _) = p.call(&create, &args);
                    assert!(made != 0 && made != p.none(), "{kind}");
                    holder = Some((name, made));
                    continue;
                }
                let (name, _) = holder.clone().unwrap();
                let (verb, other) = words[2].split_once('-').unwrap();
                assert_eq!(&words[3][..2], "h=");
                let expect_handle = words[3] != "h=0";
                let expect_error: u32 = words[4].strip_prefix("err").unwrap().parse().unwrap();
                let (create, open) = calls(other);
                let function = if verb == "open" { format!("{open}{suffix}") } else { format!("{create}{suffix}") };
                let at = p.text(OPENER_NAME, &function, &name);
                let args = if verb == "open" { open_args(&function, at) } else { create_args(&p, &function, at) };
                let (value, error) = p.call(&function, &args);
                let got = value != 0 && value != p.none();
                assert_eq!((got, error), (expect_handle, expect_error), "{}-bit {function} of a {kind}'s name", if wide { 64 } else { 32 });
                checked += 1;
            }
            if let Some((_, handle)) = holder {
                p.close(handle);
            }
            p.end();
        }
    }
    assert_eq!(checked, 4 * 60);
}
