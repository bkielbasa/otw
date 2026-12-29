//! Waits with a time limit, made again after their thread came off the CPU
//! with the clock moved on: each ends when its first call's time is out
//! (#2631).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::limit_testing::{hold_clocks, pass, takes_its_time, until_it_ends, Worker, THREAD};
use super::run_tests::{Flat, Threads};
use super::*;
use crate::win32::clock;

const TIMEOUT: u32 = 0x100;
const HANDLES: u32 = 0x200;
const WORD: u32 = 0x300;
const LOCK: u32 = 0x340;
const NAME: u32 = 0x400;
const OUT: u32 = 0x800;
const LATER: u64 = 500;
const STATUS_TIMEOUT: u64 = 0x102;
const RPC_S_CALLPENDING: u64 = 0x8001_0115;

/// A 64-bit and a 32-bit process of their own, on held clocks, each ended
/// when the test is done with it (one that runs keeps its slot in the window
/// handles, of which all the tests share 2047).
fn processes() -> impl Iterator<Item = (ApiContext, Worker)> {
    hold_clocks();
    let (mut widths, mut last) = ([8, 4].into_iter(), None);
    std::iter::from_fn(move || {
        if let Some(pid) = last.take() {
            crate::win32::kobj::with(|k| k.end(pid, 0));
        }
        let ptr_size = widths.next()?;
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        last = Some(pid);
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = ptr_size == 8;
            shared.pid = pid;
        }
        Some((ctx, Worker::new(ptr_size)))
    })
}

fn answer(outcome: ApiOutcome) -> u64 {
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn k32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u64 {
    answer(crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")))
}

fn nt(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    answer(crate::win32::nt::call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name}")))
}

fn event(ctx: &ApiContext, signaled: bool) -> u32 {
    create(ctx, None, Object::Event { manual: true, signaled })
}

/// The system time `ms` from now, at TIMEOUT.
fn write_system_time(memory: &mut Worker, ms: u64) {
    memory.write_bytes(TIMEOUT, &(clock::now_filetime() + ms * 10_000).to_le_bytes()).unwrap();
}

/// `ms` as a relative native timeout, at TIMEOUT.
fn write_relative(memory: &mut Worker, ms: u64) {
    memory.write_bytes(TIMEOUT, &(-(ms as i64 * 10_000)).to_le_bytes()).unwrap();
}

#[test]
fn a_wait_whose_limit_is_a_number_of_its_call_takes_its_time() {
    for (ctx, mut memory) in processes() {
        let unset = event(&ctx, false);
        memory.write_ptr(HANDLES, u64::from(unset)).unwrap();
        let ms = LATER as u32;
        for (name, args, value) in [
            ("Sleep", vec![ms], 0),
            ("SleepEx", vec![ms, 1], 0),
            ("WaitForSingleObject", vec![unset, ms], STATUS_TIMEOUT),
            ("WaitForSingleObjectEx", vec![unset, ms, 1], STATUS_TIMEOUT),
            ("WaitForMultipleObjects", vec![1, HANDLES, 0, ms], STATUS_TIMEOUT),
            ("WaitForMultipleObjectsEx", vec![1, HANDLES, 1, ms, 1], STATUS_TIMEOUT),
            ("SleepConditionVariableSRW", vec![WORD, LOCK, ms, 0], 0),
        ] {
            takes_its_time(&ctx, &mut memory, name, LATER, value, &mut |memory| k32(&ctx, memory, name, &args));
        }
        takes_its_time(&ctx, &mut memory, "MsgWaitForMultipleObjects", LATER, STATUS_TIMEOUT, &mut |memory| {
            u64::from(dispatch(&ctx, memory, "MsgWaitForMultipleObjects", &[1, HANDLES, 0, ms, 0xFF]).unwrap().value)
        });
        takes_its_time(&ctx, &mut memory, "WaitOnAddress", LATER, 0, &mut |memory| nt(&ctx, memory, "WaitOnAddress", &[u64::from(WORD), u64::from(OUT), 4, LATER]));
        write_relative(&mut memory, LATER);
        for (name, args) in [
            ("NtWaitForSingleObject", vec![u64::from(unset), 0, u64::from(TIMEOUT)]),
            ("RtlSleepConditionVariableSRW", vec![u64::from(WORD), u64::from(LOCK), u64::from(TIMEOUT), 0]),
        ] {
            takes_its_time(&ctx, &mut memory, name, LATER, STATUS_TIMEOUT, &mut |memory| nt(&ctx, memory, name, &args));
        }
    }
}

#[test]
fn a_native_wait_until_a_system_time_ends_then() {
    for (ctx, mut memory) in processes() {
        let unset = u64::from(event(&ctx, false));
        memory.write_ptr(HANDLES, unset).unwrap();
        let (handles, timeout) = (u64::from(HANDLES), u64::from(TIMEOUT));
        for (name, args, value) in [
            ("NtWaitForSingleObject", vec![unset, 0, timeout], STATUS_TIMEOUT),
            ("NtWaitForMultipleObjects", vec![1, handles, 1, 0, timeout], STATUS_TIMEOUT),
            ("NtDelayExecution", vec![0, timeout], 0),
        ] {
            write_system_time(&mut memory, LATER);
            let mut call = |memory: &mut Worker| nt(&ctx, memory, name, &args);
            let (got, took) = until_it_ends(&ctx, &mut memory, &mut call);
            assert_eq!(got, value, "{name}");
            assert!((LATER..=LATER + 1).contains(&took), "{name}: {took} ms");
            // That time is past: the next call ends at once.
            assert_eq!(until_it_ends(&ctx, &mut memory, &mut call), (value, 0), "{name}, its time past");
        }
    }
}

/// A wait holds its object: its handle closed while its thread is off the
/// CPU does not fail it. Taken for a new wait (its limit another number),
/// it was refused the closed handle.
#[test]
fn a_native_wait_until_a_system_time_outlives_its_handle() {
    for (ctx, mut memory) in processes() {
        for set_the_other in [false, true] {
            let (closed, other) = (event(&ctx, false), event(&ctx, false));
            let size = memory.ptr_size();
            memory.write_ptr(HANDLES, u64::from(closed)).unwrap();
            memory.write_ptr(HANDLES + size, u64::from(other)).unwrap();
            write_system_time(&mut memory, LATER);
            let mut calls = 0;
            let (got, _) = until_it_ends(&ctx, &mut memory, &mut |memory| {
                let value = nt(&ctx, memory, "NtWaitForMultipleObjects", &[2, u64::from(HANDLES), 1, 0, u64::from(TIMEOUT)]);
                calls += 1;
                if calls == 1 {
                    pass(LATER / 2);
                    assert!(close(&ctx, closed));
                    if set_the_other {
                        assert_eq!(dispatch(&ctx, memory, "SetEvent", &[other]).unwrap().value, 1);
                    }
                }
                value
            });
            assert_eq!(got, if set_the_other { 1 } else { STATUS_TIMEOUT });
        }
    }
}

/// NtSignalAndWaitForSingleObject until a system time signals once, as with
/// any other limit (#127).
#[test]
fn signalling_and_waiting_until_a_system_time_signals_once() {
    for (ctx, mut memory) in processes() {
        let semaphore = create(&ctx, None, Object::Semaphore { count: 0, max: 10 });
        let unset = event(&ctx, false);
        write_system_time(&mut memory, LATER);
        let args = [u64::from(semaphore), u64::from(unset), 0, u64::from(TIMEOUT)];
        let (got, took) = until_it_ends(&ctx, &mut memory, &mut |memory| answer(crate::win32::ntfile::call(&ctx, memory, "NtSignalAndWaitForSingleObject", &args).unwrap()));
        assert_eq!(got, STATUS_TIMEOUT);
        assert!((LATER..=LATER + 1).contains(&took), "{took} ms");
        let shared = ctx.shared.borrow();
        assert!(matches!(shared.sync.objects.get(&semaphore), Some(Object::Semaphore { count: 1, .. })), "{:?}", shared.sync.objects.get(&semaphore));
    }
}

/// A release for a key that shares the waited one's wake-up key wakes the
/// thread, which waits on for what is left of its time, not for all of it
/// again.
#[test]
fn a_keyed_event_s_wait_woken_for_another_key_keeps_its_time() {
    const KEY: u64 = 0x5000;
    const OTHER: u64 = 0x1_0000_5000;
    for (ctx, mut memory) in processes() {
        let keyed = |memory: &mut Worker, name: &str, args: &[u64]| answer(crate::win32::keyed::call(&ctx, memory, name, args).unwrap());
        assert_eq!(keyed(&mut memory, "NtCreateKeyedEvent", &[u64::from(OUT), 0, 0, 0]), 0);
        let handle = memory.read_ptr(OUT).unwrap();
        for absolute in [false, true] {
            if absolute {
                write_system_time(&mut memory, LATER);
            } else {
                write_relative(&mut memory, LATER);
            }
            let mut calls = 0;
            let (got, took) = until_it_ends(&ctx, &mut memory, &mut |memory| {
                let value = keyed(memory, "NtWaitForKeyedEvent", &[handle, KEY, 0, u64::from(TIMEOUT)]);
                calls += 1;
                if calls <= 3 {
                    pass(LATER / 5);
                    assert_eq!(keyed(memory, "NtReleaseKeyedEvent", &[handle, OTHER, 0, 0]), 0);
                }
                value
            });
            assert_eq!(got, STATUS_TIMEOUT);
            assert!((LATER..=LATER + 2).contains(&took), "{took} ms of {LATER}");
        }
    }
}

/// CoWaitForMultipleHandles in a single-threaded apartment waits in short
/// pieces: they add up to its timeout.
#[test]
fn co_wait_in_pieces_ends_when_its_time_is_out() {
    for (ctx, mut memory) in processes() {
        let unset = event(&ctx, false);
        memory.write_ptr(HANDLES, u64::from(unset)).unwrap();
        for (count, alertable) in [(0, 0), (0, 2), (1, 0), (1, 2)] {
            memory.write_u32(OUT, 0xAAAA).unwrap();
            takes_its_time(&ctx, &mut memory, "CoWaitForMultipleHandles", LATER, RPC_S_CALLPENDING, &mut |memory| {
                crate::win32::nt6::apartment::co_wait(&ctx, memory, alertable, LATER as u32, count, u64::from(HANDLES), u64::from(OUT))
            });
            assert_eq!(memory.read_u32(OUT), Some(0xAAAA), "no handle's index");
        }
    }
}

/// WaitForInputIdle on a program that does not look for input.
#[test]
fn waiting_for_input_idle_ends_when_its_time_is_out() {
    use crate::win32::procs::input_idle::{wait_for_input_idle, WAIT_TIMEOUT};
    for (ctx, mut memory) in processes() {
        let child = crate::win32::kobj::with(|k| {
            let pid = k.new_pid(0, false);
            k.processes.get_mut(&pid).unwrap().gui = Some(true);
            pid
        });
        let handle = open_process(&ctx, child);
        takes_its_time(&ctx, &mut memory, "WaitForInputIdle", LATER, u64::from(WAIT_TIMEOUT), &mut |memory| u64::from(wait_for_input_idle(&ctx, memory, handle, LATER as u32)));
        // It ends while the call waits: 0, not the WAIT_FAILED of a call
        // made after its end.
        let mut calls = 0;
        let (got, _) = until_it_ends(&ctx, &mut memory, &mut |memory| {
            calls += 1;
            if calls == 2 {
                crate::win32::kobj::with(|k| k.end(child, 0));
            }
            u64::from(wait_for_input_idle(&ctx, memory, handle, LATER as u32))
        });
        assert_eq!(got, 0);
    }
}

#[test]
fn waiting_for_a_completion_packet_ends_when_its_time_is_out() {
    for (ctx, mut memory) in processes() {
        let port = nt(&ctx, &mut memory, "CreateIoCompletionPort", &[u64::from(u32::MAX), 0, 0, 0]);
        let [a, b, c] = [OUT, OUT + 8, OUT + 16].map(u64::from);
        takes_its_time(&ctx, &mut memory, "GetQueuedCompletionStatus", LATER, 0, &mut |memory| nt(&ctx, memory, "GetQueuedCompletionStatus", &[port, a, b, c, LATER]));
        assert_eq!(ctx.shared.borrow().last_error, 258);
        for _ in 0..2 {
            write_system_time(&mut memory, LATER);
            let args = [port, a, b, c, u64::from(TIMEOUT)];
            let (got, took) = until_it_ends(&ctx, &mut memory, &mut |memory| nt(&ctx, memory, "NtRemoveIoCompletion", &args));
            assert_eq!(got, STATUS_TIMEOUT);
            assert!((LATER..=LATER + 1).contains(&took), "NtRemoveIoCompletion: {took} ms");
        }
        // Closed while the thread is off the CPU in the call: the wait was
        // abandoned, not made on a closed port.
        let mut calls = 0;
        let (got, _) = until_it_ends(&ctx, &mut memory, &mut |memory| {
            let value = nt(&ctx, memory, "GetQueuedCompletionStatus", &[port, a, b, c, LATER]);
            calls += 1;
            if calls == 1 {
                assert_eq!(k32(&ctx, memory, "CloseHandle", &[port as u32]), 1);
            }
            value
        });
        assert_eq!((got, ctx.shared.borrow().last_error), (0, crate::win32::nt::ERROR_ABANDONED_WAIT_0));
        // A call after that is on a closed port.
        assert_eq!(nt(&ctx, &mut memory, "GetQueuedCompletionStatus", &[port, a, b, c, LATER]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 6);
    }
}

/// A worker's loop: the call made again finds its packet and ends without
/// waiting; the next one, the same but for that, has the whole time, not
/// what the first one left.
#[test]
fn the_wait_for_the_next_completion_packet_has_its_whole_time() {
    for (ctx, mut memory) in processes() {
        let port = nt(&ctx, &mut memory, "CreateIoCompletionPort", &[u64::from(u32::MAX), 0, 0, 0]);
        let [a, b, c] = [OUT, OUT + 8, OUT + 16].map(u64::from);
        let get = |memory: &mut Worker| nt(&ctx, memory, "GetQueuedCompletionStatus", &[port, a, b, c, LATER]);
        let mut calls = 0;
        let (got, took) = until_it_ends(&ctx, &mut memory, &mut |memory| {
            let value = get(memory);
            calls += 1;
            if calls == 1 {
                pass(LATER - 100);
                assert_eq!(nt(&ctx, memory, "PostQueuedCompletionStatus", &[port, 1, 2, 3]), 1);
            }
            value
        });
        assert_eq!((got, took), (1, LATER - 100));
        takes_its_time(&ctx, &mut memory, "the call after it", LATER, 0, &mut |memory| get(memory));
    }
}

/// A handle that is no port and stays signalled (a process's that ended)
/// does not keep the call waiting on for a packet.
#[test]
fn a_signalled_handle_that_is_no_port_does_not_hold_the_call() {
    for (ctx, mut memory) in processes() {
        let ended = crate::win32::kobj::with(|k| {
            let pid = k.new_pid(0, false);
            k.end(pid, 0);
            pid
        });
        let handle = u64::from(open_process(&ctx, ended));
        let [a, b, c] = [OUT, OUT + 8, OUT + 16].map(u64::from);
        let mut call = |memory: &mut Worker| nt(&ctx, memory, "GetQueuedCompletionStatus", &[handle, a, b, c, u64::from(INFINITE)]);
        assert_eq!(until_it_ends(&ctx, &mut memory, &mut call), (0, 0));
    }
}

/// Another thread takes the packet that woke this one, which waits where it
/// is: it waits on for what is left of its time.
#[test]
fn a_completion_packet_another_thread_took_does_not_end_the_wait() {
    hold_clocks();
    let ctx = ApiContext::default();
    let mut threads = Threads {
        memory: Flat(vec![0; 0x1000], 1, 0),
        ctx: &ctx,
        waiting: vec![THREAD],
        run: |ctx, threads| {
            let port = u64::from(threads.read_u32(HANDLES).unwrap());
            pass(LATER / 5);
            assert_eq!(nt(ctx, threads, "PostQueuedCompletionStatus", &[port, 1, 2, 3]), 1);
            let [a, b, c] = [OUT, OUT + 8, OUT + 16].map(u64::from);
            assert_eq!(nt(ctx, threads, "GetQueuedCompletionStatus", &[port, a, b, c, 0]), 1);
            ThreadRun::Waiting
        },
    };
    let port = nt(&ctx, &mut threads, "CreateIoCompletionPort", &[u64::from(u32::MAX), 0, 0, 0]);
    threads.write_u32(HANDLES, port as u32).unwrap();
    let began = clock::uptime_ms();
    let [a, b, c] = [OUT + 0x20, OUT + 0x28, OUT + 0x30].map(u64::from);
    assert_eq!(nt(&ctx, &mut threads, "GetQueuedCompletionStatus", &[port, a, b, c, LATER]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 258);
    let took = clock::uptime_ms() - began;
    assert!((LATER..=LATER + LATER / 5).contains(&took), "{took} ms of {LATER}");
}

/// A mailslot's read timeout; and a thread that came off the CPU in a read
/// and never made it again (SetThreadContext took it elsewhere) has the
/// whole time for its next one.
#[test]
fn a_mailslot_read_has_the_time_of_its_own_call() {
    for (ctx, mut memory) in processes() {
        let ipc = |memory: &mut Worker, name: &str, args: &[u64]| answer(crate::win32::ipc::call(&ctx, memory, name, args).unwrap());
        let name = format!("\\\\.\\mailslot\\otw2631-{}", ctx.shared.borrow().pid);
        memory.write_bytes(NAME, &name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>()).unwrap();
        let slot = ipc(&mut memory, "CreateMailslotW", &[u64::from(NAME), 0, LATER, 0]);
        let args = [slot, u64::from(OUT), 16, u64::from(OUT + 0x40), 0];
        takes_its_time(&ctx, &mut memory, "a mailslot's ReadFile", LATER, 0, &mut |memory| ipc(memory, "ReadFile", &args));
        assert_eq!(ctx.shared.borrow().last_error, 121, "ERROR_SEM_TIMEOUT");
        ipc(&mut memory, "ReadFile", &args);
        pass(LATER / 2);
        ctx.shared.borrow_mut().sync.waits.get_mut(&THREAD).expect("it waits").deadline = Some(0);
        super::limit_testing::back_on_the_cpu(&ctx, &mut memory);
        until_it_ends(&ctx, &mut memory, &mut |memory| k32(&ctx, memory, "Sleep", &[1]));
        takes_its_time(&ctx, &mut memory, "the read after one given up", LATER, 0, &mut |memory| ipc(memory, "ReadFile", &args));
    }
}
