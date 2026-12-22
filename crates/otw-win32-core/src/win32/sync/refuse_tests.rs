//! A wait on a value that is no handle, or on a handle it refuses, fails
//! as on Windows (#1373), replayed against what Windows printed for
//! `wait1373.c` (`testdata/wait1373-windows.txt`, the same on Server 2025
//! and 2022, 64-bit and 32-bit): WaitForSingleObject(Ex),
//! WaitForMultipleObjects (any and all, the handle alone, first or last
//! beside a signalled event), MsgWaitForMultipleObjects,
//! SignalObjectAndWait (the handle waited on, and signalled),
//! NtWaitForSingleObject, for each kind of handle OTW makes; then the
//! counts and the handles named twice.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt::thread_info_tests::image;
use crate::win32::nt6::testing::{Calls, Sparse};
use crate::win32::{ApiContext, GuestMemory, ImportName};

const WINDOWS: &str = include_str!("../testdata/wait1373-windows.txt");
/// GetLastError before each call.
pub(super) const SENTINEL: u32 = 0xBEEF;
pub(super) const OUT: u32 = 0x6200;
const HANDLES: u32 = 0x6400;
const TEXT: u32 = 0x6800;
const WORKER: u32 = 0x40_2000;

/// The calls of each kind's lines OTW answers (not the thread pool's,
/// `rwfso`).
const CALLS: &[&str] = &[
    "wfso", "wfsoex", "wfmo-any", "wfmo-all", "wfmo-any-first", "wfmo-all-first", "wfmo-any-last", "wfmo-all-last", "msgwfmo", "soaw-wait", "ntwfso", "ntwfmo-any", "ntwfmo-all", "soaw-signal",
];

pub(super) struct Probe<'a> {
    pub(super) ctx: &'a ApiContext,
    pub(super) m: &'a mut dyn GuestMemory,
    pub(super) wide: bool,
    /// The signalled manual-reset event of the probe.
    set: u64,
    out: Vec<String>,
}

impl Probe<'_> {
    pub(super) fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        self.ctx.shared.borrow_mut().last_error = SENTINEL;
        let teb = self.m.current_tib();
        self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, SENTINEL).unwrap();
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(self.ctx, &mut *self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    pub(super) fn k32(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        self.call("KERNEL32.dll", name, args)
    }

    /// A pointer-sized value: -1 and the like as the program has them.
    pub(super) fn value(&self, value: i64) -> u64 {
        if self.wide { value as u64 } else { u64::from(value as u32) }
    }

    /// A module's base passed as a handle (a program's own, where the
    /// linker puts it).
    pub(super) fn module(&self) -> u64 {
        if self.wide { 0x1_4000_0000 } else { 0x40_0000 }
    }

    pub(super) fn handles(&mut self, handles: &[u64]) -> u64 {
        for (i, &h) in handles.iter().enumerate() {
            if self.wide {
                self.m.write_bytes(HANDLES + i as u32 * 8, &h.to_le_bytes()).unwrap();
            } else {
                self.m.write_u32(HANDLES + i as u32 * 4, h as u32).unwrap();
            }
        }
        u64::from(HANDLES)
    }

    pub(super) fn out_handle(&mut self) -> u64 {
        if self.wide { self.m.read_u64(OUT).unwrap() } else { u64::from(self.m.read_u32(OUT).unwrap()) }
    }

    fn text(&mut self, text: &str) -> u64 {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(TEXT, &units).unwrap();
        u64::from(TEXT)
    }

    fn line(&mut self, kind: &str, call: &str, (value, error): (u64, u32)) {
        self.out.push(format!("{kind} {call}: ret 0x{:X} err {error}", value as u32));
    }

    pub(super) fn event(&mut self, signalled: bool) -> u64 {
        self.k32("CreateEventW", &[0, 1, u64::from(signalled), 0]).0
    }

    fn wfmo(&mut self, handles: &[u64], all: bool) -> (u64, u32) {
        let at = self.handles(handles);
        self.k32("WaitForMultipleObjects", &[handles.len() as u64, at, u64::from(all), 0])
    }

    /// NtWaitForMultipleObjects of `handles`, a zero timeout: the status.
    fn ntwfmo(&mut self, count: u64, at: u64, wait_type: u64) -> u32 {
        self.m.write_bytes(OUT, &0i64.to_le_bytes()).unwrap();
        self.call("ntdll.dll", "NtWaitForMultipleObjects", &[count, at, wait_type, 0, u64::from(OUT)]).0 as u32
    }

    /// The probe's lines of one kind.
    fn probe(&mut self, kind: &str, h: u64) {
        let set = self.set;
        let r = self.k32("WaitForSingleObject", &[h, 0]);
        self.line(kind, "wfso", r);
        let r = self.k32("WaitForSingleObjectEx", &[h, 0, 0]);
        self.line(kind, "wfsoex", r);
        for (call, handles, all) in [
            ("wfmo-any", vec![h], false),
            ("wfmo-all", vec![h], true),
            ("wfmo-any-first", vec![h, set], false),
            ("wfmo-all-first", vec![h, set], true),
            ("wfmo-any-last", vec![set, h], false),
            ("wfmo-all-last", vec![set, h], true),
        ] {
            let r = self.wfmo(&handles, all);
            self.line(kind, call, r);
        }
        let at = self.handles(&[h]);
        let r = self.call("USER32.dll", "MsgWaitForMultipleObjects", &[1, at, 0, 0, 0x4FF]);
        self.line(kind, "msgwfmo", r);
        let fresh = self.event(false);
        let (value, error) = self.k32("SignalObjectAndWait", &[fresh, h, 0, 0]);
        let set_now = self.k32("WaitForSingleObject", &[fresh, 0]).0 == 0;
        self.out.push(format!("{kind} soaw-wait: ret 0x{:X} err {error} set {}", value as u32, if set_now { "yes" } else { "no" }));
        self.k32("CloseHandle", &[fresh]);
        self.m.write_bytes(OUT, &0i64.to_le_bytes()).unwrap();
        let (status, _) = self.call("ntdll.dll", "NtWaitForSingleObject", &[h, 0, u64::from(OUT)]);
        self.out.push(format!("{kind} ntwfso: ret 0x{:08X}", status as u32));
        let at = self.handles(&[h]);
        for (call, wait_type) in [("ntwfmo-any", 1), ("ntwfmo-all", 0)] {
            let status = self.ntwfmo(1, at, wait_type);
            self.out.push(format!("{kind} {call}: ret 0x{status:08X}"));
        }
        let r = self.k32("SignalObjectAndWait", &[h, set, 0, 0]);
        self.line(kind, "soaw-signal", r);
    }

    /// The probe's `counts` lines OTW answers.
    fn counts(&mut self) {
        let set = self.set;
        let many = vec![set; 70];
        let at = self.handles(&many);
        for (kind, call, count, all) in [("count0", "wfmo-any", 0, 0), ("count0", "wfmo-all", 0, 1), ("count64", "wfmo-any", 64, 0), ("count65", "wfmo-any", 65, 0), ("count65", "wfmo-all", 65, 1)] {
            let r = self.k32("WaitForMultipleObjects", &[count, at, all, 0]);
            self.line(kind, call, r);
        }
        for (kind, count) in [("count0", 0), ("count63", 63), ("count64", 64)] {
            let r = self.call("USER32.dll", "MsgWaitForMultipleObjects", &[count, if count == 0 { 0 } else { at }, 0, 0, 0x4FF]);
            self.line(kind, "msgwfmo", r);
        }
        for (count, wait_type, call) in [(0, 1, "count0 ntwfmo-any"), (64, 1, "count64 ntwfmo-any"), (65, 1, "count65 ntwfmo-any"), (65, 0, "count65 ntwfmo-all")] {
            let status = self.ntwfmo(count, at, wait_type);
            self.out.push(format!("{call}: ret 0x{status:08X}"));
        }
        let r = self.wfmo(&[set, set], false);
        self.line("twice", "wfmo-any", r);
        let r = self.wfmo(&[set, set], true);
        self.line("twice", "wfmo-all", r);
        let at = self.handles(&[set, set]);
        let r = self.call("USER32.dll", "MsgWaitForMultipleObjects", &[2, at, 1, 0, 0x4FF]);
        self.line("twice", "msgwfmo-all", r);
        for (wait_type, call) in [(1, "twice ntwfmo-any"), (0, "twice ntwfmo-all")] {
            let status = self.ntwfmo(2, at, wait_type);
            self.out.push(format!("{call}: ret 0x{status:08X}"));
        }
        let me = self.value(-1);
        self.k32("DuplicateHandle", &[me, set, me, u64::from(OUT), 0, 0, 2]);
        let twin = self.out_handle();
        let r = self.wfmo(&[set, twin], true);
        self.line("twinhandles", "wfmo-all", r);
        let at = self.handles(&[set, twin]);
        let status = self.ntwfmo(2, at, 0);
        self.out.push(format!("twinhandles ntwfmo-all: ret 0x{status:08X}"));
    }

    /// An event duplicated with `access` alone.
    fn duplicate(&mut self, access: u64) -> u64 {
        let event = self.event(true);
        let me = self.value(-1);
        self.k32("DuplicateHandle", &[me, event, me, u64::from(OUT), access, 0, 0]);
        self.out_handle()
    }

    /// The kinds OTW makes, by the probe's names.
    fn make(&mut self, kind: &str) -> Option<u64> {
        let me = self.value(-1);
        Some(match kind {
            "event-set" => self.set,
            "event-unset" => self.event(false),
            "null" => 0,
            "closed" => {
                let event = self.event(true);
                self.k32("CloseHandle", &[event]);
                event
            }
            "v1234" => 0x1234,
            "vdeadbeec" => 0xDEAD_BEEC,
            // (The low two bits are the program's, #1383.)
            "event-set+3" => self.set | 3,
            "hmodule" => self.module(),
            "heap" => self.k32("GetProcessHeap", &[]).0,
            "event-nosync" => self.duplicate(2),
            "event-synconly" => self.duplicate(0x0010_0000),
            "job" => self.k32("CreateJobObjectW", &[0, 0]).0,
            "timer" => self.k32("CreateWaitableTimerW", &[0, 1, 0]).0,
            "semaphore0" => self.k32("CreateSemaphoreW", &[0, 0, 1, 0]).0,
            "mutex" => self.k32("CreateMutexW", &[0, 0, 0]).0,
            "process" => {
                self.k32("DuplicateHandle", &[me, me, me, u64::from(OUT), 0, 0, 2]);
                self.out_handle()
            }
            "thread-suspended" => self.k32("CreateThread", &[0, 0, u64::from(WORKER), 0, 4, 0]).0,
            "filemapping" => self.k32("CreateFileMappingW", &[me, 0, 4, 0, 4096, 0]).0,
            "regkey" => {
                let name = self.text("Software");
                let (error, _) = self.call("ADVAPI32.dll", "RegCreateKeyExW", &[0x8000_0001, name, 0, 0, 0, 0xF003F, 0, u64::from(OUT), 0]);
                assert_eq!(error, 0, "RegCreateKeyExW");
                self.out_handle()
            }
            "hkcu" => 0x8000_0001,
            // (ADVAPI32's token calls are a 64-bit process's here.)
            "token" if self.wide => {
                let r = self.call("ADVAPI32.dll", "OpenProcessToken", &[me, 8, u64::from(OUT)]);
                assert_eq!(r.0, 1, "OpenProcessToken: {r:?}");
                self.out_handle()
            }
            "winsta" => self.call("USER32.dll", "GetProcessWindowStation", &[]).0,
            "desktop" => {
                let thread = u64::from(self.m.current_thread());
                self.call("USER32.dll", "GetThreadDesktop", &[thread]).0
            }
            "iocp" => self.k32("CreateIoCompletionPort", &[me, 0, 0, 0]).0,
            "gdi-stock" => self.call("GDI32.dll", "GetStockObject", &[0]).0,
            "gdi-brush" => self.call("GDI32.dll", "CreateSolidBrush", &[0x0003_0201]).0,
            _ => return None,
        })
    }
}

/// `f` with a probe of a process of its own (64-bit or 32-bit).
pub(super) fn with_probe<R>(wide: bool, f: impl FnOnce(&mut Probe) -> R) -> R {
    let ctx = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = wide;
        shared.pid = pid;
    }
    let mut memory = Calls::new(Sparse::new(if wide { 8 } else { 4 }));
    image(&mut memory);
    let mut p = Probe { ctx: &ctx, m: &mut memory, wide, set: 0, out: Vec::new() };
    p.set = p.event(true);
    f(&mut p)
}

/// OTW's lines of the probe, for the kinds it makes.
fn lines(wide: bool) -> (Vec<String>, Vec<&'static str>) {
    with_probe(wide, |p| {
        let mut kinds = Vec::new();
        for kind in KINDS {
            if let Some(h) = p.make(kind) {
                assert!(h != 0 || *kind == "null", "{kind} not made");
                p.probe(kind, h);
                kinds.push(*kind);
            }
        }
        p.counts();
        (std::mem::take(&mut p.out), kinds)
    })
}

/// The probe's kinds, in its order.
const KINDS: &[&str] = &[
    "event-set", "event-unset", "null", "closed", "v1234", "vdeadbeec", "event-set+3", "event-nosync", "event-synconly", "file", "conin", "conout", "job", "timer", "semaphore0", "mutex", "process",
    "thread-suspended", "thread-ended", "changenotify", "pipe-read", "pipe-write", "namedpipe", "filemapping", "regkey", "hkcu", "token", "winsta", "desktop", "iocp", "gdi-stock", "gdi-brush",
    "hwnd-desktop", "hmodule", "heap",
];

/// Windows' lines of the kinds and calls OTW answers.
fn windows(kinds: &[&str]) -> Vec<String> {
    let counts = ["count0 wfmo-", "count0 msgwfmo", "count63 msgwfmo", "count64 wfmo-any", "count64 msgwfmo", "count65 wfmo-", "count0 ntwfmo-", "count64 ntwfmo-", "count65 ntwfmo-", "twice wfmo-", "twice msgwfmo", "twice ntwfmo-", "twinhandles wfmo-", "twinhandles ntwfmo-"];
    WINDOWS
        .lines()
        .filter(|line| {
            let mut words = line.split(' ');
            let (kind, call) = (words.next().unwrap_or(""), words.next().unwrap_or("").trim_end_matches(':'));
            (kinds.contains(&kind) && CALLS.contains(&call)) || counts.iter().any(|c| line.starts_with(c))
        })
        .map(str::to_string)
        .collect()
}

fn replay(wide: bool) {
    let (ours, kinds) = lines(wide);
    let windows = windows(&kinds);
    let differ: Vec<String> = ours.iter().zip(&windows).filter(|(o, w)| o != w).map(|(o, w)| format!("\n ours: {o}\n Windows: {w}")).collect();
    assert!(differ.is_empty(), "{}", differ.concat());
    assert_eq!(ours.len(), windows.len(), "{ours:#?}");
}

#[test]
fn a_64_bit_programs_waits_refuse_what_windows_refuses() {
    replay(true);
}

#[test]
fn a_32_bit_programs_waits_refuse_what_windows_refuses() {
    replay(false);
}

/// A stand-in OTW handed out (a handle with no object behind it) counts
/// as signalled until CloseHandle closes it; then it is no handle, as a
/// value never handed out is (#1383).
#[test]
fn a_stand_in_counts_as_signalled_until_it_is_closed() {
    for wide in [true, false] {
        with_probe(wide, |p| {
            // (A multiple of 4: an odd one closed is the handle below it
            // with tag bits, `tag_tests`.)
            let stand_in = {
                let mut shared = p.ctx.shared.borrow_mut();
                shared.next_handle |= 3;
                u64::from(shared.stand_in("event").unwrap())
            };
            assert_eq!(stand_in & 3, 0);
            assert_eq!(p.k32("WaitForSingleObject", &[stand_in, 0]), (0, SENTINEL));
            let at = p.handles(&[p.set, stand_in]);
            assert_eq!(p.k32("WaitForMultipleObjects", &[2, at, 1, 0]), (0, SENTINEL));
            assert_eq!(p.k32("CloseHandle", &[stand_in]).0, 1);
            let (value, error) = p.k32("WaitForSingleObject", &[stand_in, 0]);
            assert_eq!((value as u32, error), (u32::MAX, 6));
            assert_eq!(p.k32("CloseHandle", &[stand_in]), (0, 6), "closed twice");
        });
    }
}

/// CloseHandle and GetHandleInformation of a value OTW never handed out
/// fail with ERROR_INVALID_HANDLE (#1383).
#[test]
fn a_value_never_handed_out_is_no_handle_to_the_handle_calls() {
    with_probe(false, |p| {
        assert_eq!(p.k32("CloseHandle", &[0x1234]), (0, 6));
        let heap = p.k32("GetProcessHeap", &[]).0;
        assert_eq!(p.k32("GetHandleInformation", &[heap, u64::from(OUT)]), (0, 6));
        let module = p.module();
        assert_eq!(p.k32("GetHandleInformation", &[module, u64::from(OUT)]), (0, 6));
    });
}

/// A socket is a handle (WinSock notes it): a wait, CloseHandle and
/// SetHandleInformation take it as before (#1383).
#[test]
fn a_noted_stand_in_is_a_handle_to_set_handle_information() {
    with_probe(true, |p| {
        p.ctx.shared.borrow_mut().stand_ins.insert(3, "socket");
        assert_eq!(p.k32("SetHandleInformation", &[3, 1, 0]).0, 1);
        assert_eq!(p.k32("WaitForSingleObject", &[3, 0]), (0, SENTINEL));
    });
}

/// A window passed as a handle is no handle (`hwnd-desktop`).
#[test]
fn a_wait_on_a_window_fails_with_an_invalid_handle() {
    with_probe(true, |p| {
        let hwnd = p.ctx.shared.borrow_mut().new_hwnd();
        let (value, error) = p.k32("WaitForSingleObject", &[u64::from(hwnd), 0]);
        assert_eq!((value as u32, error), (u32::MAX, 6));
        let at = p.handles(&[p.set, u64::from(hwnd)]);
        let (value, error) = p.k32("WaitForMultipleObjects", &[2, at, 0, 0]);
        assert_eq!((value as u32, error), (u32::MAX, 6));
    });
}

/// NtSignalAndWaitForSingleObject: the wait's handle looked at first,
/// nothing signalled, the NTSTATUS of the refusal.
#[test]
fn nt_signal_and_wait_refuses_before_it_signals() {
    with_probe(true, |p| {
        let event = p.event(false);
        p.m.write_bytes(OUT, &0i64.to_le_bytes()).unwrap();
        let (status, _) = p.call("ntdll.dll", "NtSignalAndWaitForSingleObject", &[event, 0xDEAD_BEEC, 0, u64::from(OUT)]);
        assert_eq!(status as u32, 0xC000_0008);
        assert_eq!(p.k32("WaitForSingleObject", &[event, 0]).0, 0x102, "not signalled");
        let mapping = p.make("filemapping").unwrap();
        let (status, _) = p.call("ntdll.dll", "NtSignalAndWaitForSingleObject", &[event, mapping, 0, u64::from(OUT)]);
        assert_eq!(status as u32, 0xC000_0022);
        assert_eq!(p.k32("WaitForSingleObject", &[event, 0]).0, 0x102, "not signalled");
    });
}

/// RegisterWaitForSingleObject of NULL: FALSE with ERROR_INVALID_PARAMETER
/// (`null rwfso`).
#[test]
fn registering_a_wait_on_null_fails_with_an_invalid_parameter() {
    with_probe(true, |p| {
        assert_eq!(p.k32("RegisterWaitForSingleObject", &[u64::from(OUT), 0, 0x1000, 0, 0, 8]), (0, 87));
    });
}

/// CoWaitForMultipleHandles of no handles waits its time, as before
/// WaitForMultipleObjects refused a count of 0: RPC_S_CALLPENDING.
#[test]
fn co_wait_for_no_handles_waits_its_time() {
    with_probe(true, |p| {
        let (result, _) = p.call("ole32.dll", "CoWaitForMultipleHandles", &[0, 0, 0, 0, u64::from(OUT)]);
        assert_eq!(result as u32, 0x8001_0115);
    });
}

/// A job (empty, no time limit) is never signalled: a wait on it times out.
#[test]
fn a_wait_on_a_job_times_out() {
    with_probe(false, |p| {
        let job = p.make("job").unwrap();
        assert_eq!(p.k32("WaitForSingleObject", &[job, 10]).0, 0x102);
    });
}

/// The grants of a duplicated event: the source's, or the rights asked for
/// (GENERIC_READ mapped, #1380; generic write not measured: all).
#[test]
fn a_duplicated_events_access_is_what_was_asked_for() {
    use super::access::{on_duplicate_object, ALL_ACCESS};
    assert_eq!(on_duplicate_object(ALL_ACCESS, 2, 0), 2);
    assert_eq!(on_duplicate_object(2, 0, 2), 2);
    assert_eq!(on_duplicate_object(2, 0x8000_0000, 0), 0x0002_0001);
    assert_eq!(on_duplicate_object(2, 0x4000_0000, 0), ALL_ACCESS);
    assert_eq!(on_duplicate_object(2, 0x0010_0000, 0), 0x0010_0000);
}
