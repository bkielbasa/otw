//! Tests of the debug monitor, SuspendThread and ResumeThread.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::run_tests::Flat;
use super::thread_tests::{alice, two_processes};
use super::handle_tests::program_call;

// ── A debug monitor (DbgView) receives OutputDebugString's strings (#285) ──

/// `name(args)` by process `ctx`'s thread `thread`, answered as the
/// program's call is, with the UTF-16 `text` at 0x100: its result.
fn program_call_with(ctx: &ApiContext, thread: u32, name: &str, args: &[u32], text: &str) -> u32 {
    let mut memory = Flat(vec![0; 0x400], thread, 0);
    let wide: Vec<u8> = text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    memory.write_bytes(0x100, &wide).unwrap();
    let args64: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
    let outcome = dispatch(ctx, &mut memory, name, args)
        .or_else(|| crate::win32::ipc::call(ctx, &mut memory, name, &args64))
        .or_else(|| crate::win32::nt::call(ctx, &mut memory, name, &args64))
        .or_else(|| crate::win32::kernel32::dispatch(ctx, &mut memory, name, args))
        .unwrap_or_else(|| panic!("{name}"));
    outcome.wide.unwrap_or(u64::from(outcome.value)) as u32
}

#[test]
fn a_debug_monitor_receives_another_processs_debug_strings() {
    use crate::win32::kobj::{self, DebugMonitor, Object as Kernel};
    // M listens as DbgView does: the DBWIN_BUFFER section, and the
    // DBWIN_BUFFER_READY and DBWIN_DATA_READY events (auto-reset).
    let ((m, m_main), (w, w_main, _)) = two_processes(alice());
    let w_pid = w.shared.borrow().pid;
    let m_pid = m.shared.borrow().pid;
    let buffer = program_call_with(&m, m_main, "CreateFileMappingW", &[u32::MAX, 0, 4, 0, 4096, 0x100], "DBWIN_BUFFER");
    let ready = program_call_with(&m, m_main, "CreateEventW", &[0, 0, 0, 0x100], "DBWIN_BUFFER_READY");
    let data = program_call_with(&m, m_main, "CreateEventW", &[0, 0, 0, 0x100], "DBWIN_DATA_READY");
    assert!(buffer != 0 && ready != 0 && data != 0);
    assert!(kobj::debug_monitor_maybe());
    let record = || {
        kobj::with(|k| match k.get(m_pid, buffer) {
            Some(Kernel::Section { memory, .. }) => memory.read(0, 4096),
            _ => panic!("no section"),
        })
    };
    // (Other tests' processes may write to it meanwhile: M takes
    // strings until it has W's.)
    let mut received = None;
    for _ in 0..20 {
        assert_eq!(program_call_with(&m, m_main, "SetEvent", &[ready], ""), 1);
        program_call_with(&w, w_main, "OutputDebugStringW", &[0x100], "hello, monitor\n");
        if program_call_with(&m, m_main, "WaitForSingleObject", &[data, 1_000], "") != 0 {
            continue;
        }
        let bytes = record();
        if u32::from_le_bytes(bytes[..4].try_into().unwrap()) == w_pid {
            received = Some(bytes);
            break;
        }
    }
    let bytes = received.expect("W's string reached the monitor");
    assert_eq!(&bytes[4..20], b"hello, monitor\n\0", "the ANSI string with its NUL, after W's id");
    // Not ready (M has not set BUFFER_READY again): busy, nothing written.
    assert_eq!(kobj::with(|k| k.debug_monitor_write(w_pid, b"later")), DebugMonitor::Busy);
    // Busy it stays: a thread of W's that comes off the CPU while it waits
    // gives up after 10 seconds, however often its call is made again
    // (#2631).
    {
        use super::limit_testing::{hold_clocks, until_it_ends, Worker};
        hold_clocks();
        let mut worker = Worker::new(4);
        worker.write_bytes(0x100, b"later\0").unwrap();
        let (_, took) = until_it_ends(&w, &mut worker, &mut |memory| crate::win32::nt::call(&w, memory, "OutputDebugStringA", &[0x100]).unwrap().value.into());
        assert!((10_000..=10_002).contains(&took), "{took} ms");
    }
    // A long string: 4091 bytes of it and a NUL, 4 KiB in all.
    assert_eq!(program_call_with(&m, m_main, "SetEvent", &[ready], ""), 1);
    let long = vec![b'a'; 5000];
    let (written, bytes) = kobj::with(|k| {
        let written = k.debug_monitor_write(w_pid, &long);
        let Some(Kernel::Section { memory, .. }) = k.get(m_pid, buffer) else { panic!("no section") };
        (written, memory.read(0, 4096))
    });
    assert_eq!(written, DebugMonitor::Written);
    assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()), w_pid);
    assert!(bytes[4..4095].iter().all(|&b| b == b'a'));
    assert_eq!(bytes[4095], 0);
    // The monitor gone (its events closed): no one listens.
    for handle in [ready, data, buffer] {
        assert_eq!(program_call_with(&m, m_main, "CloseHandle", &[handle], ""), 1);
    }
    assert_eq!(kobj::with(|k| k.debug_monitor_write(w_pid, b"x")), DebugMonitor::None);
}
// ── SuspendThread and ResumeThread (#642) ──

#[test]
fn suspend_counts_go_as_on_windows() {
    // scripts/windows-oracle/susp642.c (testdata/susp642-windows.txt):
    // the count before each time, up to MAXIMUM_SUSPEND_COUNT (127);
    // one more fails with ERROR_SIGNAL_REFUSED; ResumeThread says the
    // count before, 0 for a thread not suspended, and leaves the last
    // error as it was.
    let (_, (b, main, worker)) = two_processes(alice());
    let handle = new_thread_handle(&b, worker);
    let call = |name: &str, handle: u32| {
        let (value, error, _) = program_call(&b, main, name, &[handle]);
        (value as i32, error)
    };
    let windows = include_str!("../testdata/susp642-windows.txt");
    let says = |line: &str| windows.lines().any(|l| l == line);
    for i in 0..127 {
        assert_eq!(call("SuspendThread", handle), (i, 0));
    }
    assert!(says("suspend #127 -> 126") && says("suspend #128 -> -1 error 156"));
    assert_eq!(call("SuspendThread", handle), (-1, ERROR_SIGNAL_REFUSED));
    assert_eq!(call("SuspendThread", handle), (-1, ERROR_SIGNAL_REFUSED));
    // (Not run meanwhile.)
    let mut memory = Flat(vec![0; 0x400], main, 0);
    assert!(!ready(&b, &mut memory, worker, 0));
    assert!(says("resume at the limit -> 127 error 48879"));
    assert_eq!(call("ResumeThread", handle), (127, 0));
    assert_eq!(call("SuspendThread", handle), (126, 0));
    let mut last = 0;
    while last != 1 {
        last = call("ResumeThread", handle).0;
    }
    assert!(says("resume not suspended -> 0 error 48879"));
    assert_eq!(call("ResumeThread", handle), (0, 0));
    assert!(ready(&b, &mut memory, worker, 0));
    // Nested.
    assert_eq!(call("SuspendThread", handle), (0, 0));
    assert_eq!(call("SuspendThread", handle), (1, 0));
    assert_eq!(call("ResumeThread", handle), (2, 0));
    assert_eq!(call("ResumeThread", handle), (1, 0));
    assert!(!crate::kernel::suspend::asked(worker));
}

#[test]
fn suspend_and_resume_of_an_ended_thread_or_a_bad_handle_answer_as_windows_does() {
    // testdata/susp642-windows.txt: a thread that ended:
    // SuspendThread -1 with ERROR_ACCESS_DENIED, ResumeThread 0 with
    // the last error untouched; a handle that is no thread's (none, an
    // event): -1, ERROR_INVALID_HANDLE.
    let windows = include_str!("../testdata/susp642-windows.txt");
    for line in ["ended: suspend -> -1 error 5", "ended: resume -> 0 error 0", "bad handle: suspend -> -1 error 6", "an event: resume -> -1 error 6"] {
        assert!(windows.lines().any(|l| l == line), "{line}");
    }
    let (_, (b, main, _)) = two_processes(alice());
    let ended = create(&b, None, Object::Thread { id: 0x6420_0100, exit: Some(3) });
    let call = |name: &str, handle: u32| {
        let (value, error, _) = program_call(&b, main, name, &[handle]);
        (value as i32, error)
    };
    assert_eq!(call("SuspendThread", ended), (-1, 5));
    assert_eq!(call("ResumeThread", ended), (0, 0));
    assert!(!crate::kernel::suspend::asked(0x6420_0100));
    let event = program_call(&b, main, "CreateEventW", &[0, 1, 0, 0]).0;
    for handle in [0x1234, event] {
        assert_eq!(call("SuspendThread", handle), (-1, ERROR_INVALID_HANDLE));
        assert_eq!(call("ResumeThread", handle), (-1, ERROR_INVALID_HANDLE));
    }
}

#[test]
fn a_thread_created_suspended_counts_one() {
    // testdata/susp642-windows.txt: "created suspended: suspend -> 1".
    let (_, (b, main, worker)) = two_processes(alice());
    crate::kernel::suspend::suspend(worker);
    assert!(thread_suspended(&b, worker));
    let handle = new_thread_handle(&b, worker);
    assert_eq!(program_call(&b, main, "SuspendThread", &[handle]).0, 1);
    assert_eq!(program_call(&b, main, "ResumeThread", &[handle]).0, 2);
    assert_eq!(program_call(&b, main, "ResumeThread", &[handle]).0, 1);
    assert!(!thread_suspended(&b, worker));
    // Its end forgets its count.
    crate::kernel::suspend::suspend(worker);
    thread_exited(&b, worker, 0);
    assert!(!crate::kernel::suspend::asked(worker));
}
