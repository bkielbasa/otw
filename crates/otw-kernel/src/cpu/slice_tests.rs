//! Tests of time slices, block hooks and timeouts.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::engine_tests::engine32;

/// Whether the run that just ended was stopped by its time slice.
fn slice_taken(uc: &Unicorn<'_, ()>) -> bool {
    unsafe extern "C" {
        fn otw_slice_take(uc: *mut std::ffi::c_void) -> bool;
    }
    // SAFETY: an open engine, out of its run.
    unsafe { otw_slice_take(uc.get_handle() as *mut std::ffi::c_void) }
}

/// #1107: code that never makes a call (two blocks jumping to each
/// other for ever, chained) is stopped when its time slice runs out,
/// at the start of a block, and goes on from there for another; and
/// at the same instruction every time it is run.
#[test]
fn a_time_slice_stops_code_that_makes_no_calls_at_the_same_place_every_run() {
    const SLICE: u64 = 150_001;
    let run = || {
        let mut uc = two_blocks(None);
        start_slice(&uc, SLICE as u32);
        let mut stops = Vec::new();
        let mut pc = 0x1000;
        for _ in 0..3 {
            uc.emu_start(pc, 0, 60 * SECOND_SCALE, 0).unwrap();
            assert!(slice_taken(&uc), "stopped by its slice");
            assert!(!slice_taken(&uc), "taken once");
            pc = uc.reg_read(Reg::EIP).unwrap();
            let (eax, ebx) = (uc.reg_read(Reg::EAX).unwrap(), uc.reg_read(Reg::EBX).unwrap());
            // At the start of a block, none of it run.
            assert!((pc == 0x1000 && eax == ebx) || (pc == 0x1005 && eax == ebx + 1), "{pc:#x}: {eax} {ebx}");
            stops.push((pc, eax, ebx));
        }
        stops
    };
    let stops = run();
    // Two instructions a block: the last block of a slice that does
    // not fit (one instruction is left) is not begun.
    let instructions: Vec<u64> = stops.iter().map(|(_, eax, ebx)| (eax + ebx) * 2).collect();
    assert_eq!(instructions, [SLICE - 1, 2 * (SLICE - 1), 3 * (SLICE - 1)]);
    assert_eq!(run(), stops, "the same places every run");
}

/// With no slice set, code runs to its end however long it is; and
/// with one, stopped and gone on with, it does the same work.
#[test]
fn code_stopped_by_its_time_slices_does_the_same_work() {
    let mut uc = two_blocks(Some(400_000));
    uc.emu_start(0x1000, LOOP_END, 60 * SECOND_SCALE, 0).unwrap();
    assert!(!slice_taken(&uc));
    assert_eq!(uc.reg_read(Reg::EIP).unwrap(), LOOP_END);
    assert_eq!(uc.reg_read(Reg::EBX).unwrap(), 400_000);
    let mut uc = two_blocks(Some(400_000));
    start_slice(&uc, 0xFFFF);
    let mut pc = 0x1000;
    let mut slices = 0;
    loop {
        uc.emu_start(pc, LOOP_END, 60 * SECOND_SCALE, 0).unwrap();
        pc = uc.reg_read(Reg::EIP).unwrap();
        if !slice_taken(&uc) {
            break;
        }
        slices += 1;
    }
    assert_eq!(pc, LOOP_END);
    assert_eq!((uc.reg_read(Reg::EAX).unwrap(), uc.reg_read(Reg::EBX).unwrap()), (400_000, 400_000));
    // Five instructions a round: 2 million, 65535 a slice.
    assert_eq!(slices, 30);
}

/// Two blocks that jump to each other: block A (0x1000) `add eax, 1;
/// jmp B`, block B (0x1005) `add ebx, 1`, then `cmp ebx, ecx; jne A`
/// (`n`: Some(N), the limit in ecx, ending at `LOOP_END`) or `jmp A`
/// (None: for ever). Translated, A and B are chained: the CPU runs
/// them without going back to its loop, and sees an exit request only
/// in the check at the start of each block. Stopped at A, eax == ebx;
/// at B, eax == ebx + 1.
fn two_blocks(n: Option<u32>) -> Unicorn<'static, ()> {
    let mut uc = engine32(false);
    let mut code = vec![0x83, 0xC0, 0x01, 0xEB, 0x00, 0x83, 0xC3, 0x01];
    match n {
        Some(n) => {
            code.extend([0x39, 0xCB, 0x75, 0xF4]);
            uc.reg_write(Reg::ECX, n.into()).unwrap();
        }
        None => code.extend([0xEB, 0xF6]),
    }
    uc.mem_write(0x1000, &code).unwrap();
    uc
}

const BLOCK_A: u64 = 0x1000;
const BLOCK_B: u64 = 0x1005;
const LOOP_END: u64 = 0x100C;

/// Where a stop left the two blocks: at the start of one of them, with
/// the counters as that block's start has them.
fn assert_stopped_at_a_block_start(uc: &Unicorn<'_, ()>) -> u64 {
    let pc = uc.reg_read(Reg::EIP).unwrap();
    let (eax, ebx) = (uc.reg_read(Reg::EAX).unwrap(), uc.reg_read(Reg::EBX).unwrap());
    match pc {
        BLOCK_A => assert_eq!(eax, ebx, "stopped at A"),
        BLOCK_B => assert_eq!(eax, ebx + 1, "stopped at B"),
        LOOP_END => assert_eq!(eax, ebx, "ended"),
        _ => panic!("stopped at {pc:#x}, not at a block's start"),
    }
    pc
}

/// #163: another host thread's `uc_emu_stop` (OTW stops a CPU so to
/// apply another thread's `VirtualFree`, or to end a process) ends
/// chained blocks at the start of the next block, with the PC there:
/// emulation resumed from it runs every instruction exactly once.
/// Unicorn called a helper at every block's start for this; the check
/// is inline now and the CPU loop sets the PC.
///
/// #433: the loop has no end of its own until `STOPS` stops have ended
/// runs; only then is its limit set, a little further on. The loop had
/// a fixed length (20M rounds, about 40 ms), and on CI's 4-CPU Intel
/// Mac, busy with the other tests, the stopper thread often did not
/// get a CPU once before it ended: the test failed with no stop sent,
/// let alone lost (and a stop sent between runs is ignored). Now a
/// loop that ends without the stops ran 2^32 rounds, thousands of
/// stops of which none ended a run.
#[test]
fn another_threads_stops_end_chained_blocks_at_a_block_start() {
    unsafe extern "C" {
        fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
    }
    const STOPS: u32 = 3;
    const ROUNDS_AFTER: u64 = 1_000_000;
    let mut uc = two_blocks(Some(u32::MAX));
    let handle = uc.get_handle() as usize;
    let done = Arc::new(AtomicBool::new(false));
    let finished = done.clone();
    let stopper = std::thread::spawn(move || {
        while !finished.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_micros(500));
            // SAFETY: the engine lives until the thread is joined.
            unsafe { uc_emu_stop(handle as *mut std::ffi::c_void) };
        }
    });
    let (mut pc, mut stops) = (BLOCK_A, 0);
    let mut limit = u64::from(u32::MAX);
    loop {
        uc.emu_start(pc, LOOP_END, 0, 0).unwrap();
        pc = assert_stopped_at_a_block_start(&uc);
        if pc == LOOP_END {
            break;
        }
        stops += 1;
        if stops == STOPS {
            limit = uc.reg_read(Reg::EBX).unwrap() + ROUNDS_AFTER;
            uc.reg_write(Reg::ECX, limit).unwrap();
        }
    }
    done.store(true, Ordering::Relaxed);
    stopper.join().unwrap();
    assert!(stops >= STOPS, "{} rounds ran with {stops} stops: another thread's stops were lost", u32::MAX);
    assert_eq!(uc.reg_read(Reg::EAX).unwrap(), limit);
    assert_eq!(uc.reg_read(Reg::EBX).unwrap(), limit);
}

/// #163: a block hook that asks to stop stops before the block's first
/// instruction, the PC at the block; resumed, the loop ends as if never
/// stopped.
#[test]
fn a_block_hook_stopping_stops_at_the_blocks_start() {
    const N: u32 = 1000;
    let mut uc = two_blocks(Some(N));
    let calls = Rc::new(std::cell::Cell::new(0u32));
    let stopped_at = Rc::new(std::cell::Cell::new(0u64));
    let (seen, at) = (calls.clone(), stopped_at.clone());
    uc.add_block_hook(BLOCK_A, BLOCK_B, move |uc, address, _| {
        seen.set(seen.get() + 1);
        if seen.get() % 333 == 0 {
            at.set(address);
            uc.emu_stop().unwrap();
        }
    })
    .unwrap();
    let (mut pc, mut stops) = (BLOCK_A, 0);
    loop {
        uc.emu_start(pc, LOOP_END, 0, 0).unwrap();
        pc = assert_stopped_at_a_block_start(&uc);
        if pc == LOOP_END {
            break;
        }
        assert_eq!(pc, stopped_at.get());
        stops += 1;
    }
    assert_eq!(stops, 6);
    assert_eq!(uc.reg_read(Reg::EAX).unwrap(), N as u64);
    assert_eq!(uc.reg_read(Reg::EBX).unwrap(), N as u64);
    // Every block's hook ran once, and once more for each stop.
    assert_eq!(calls.get(), 2 * N + stops);
}

/// #163: a block hook that moves the PC elsewhere (as OTW's API thunks
/// return to the caller): the block does not run, the code at the new
/// PC does (the PC the hook set is kept, not reset to the block).
#[test]
fn a_block_hook_moving_the_pc_runs_the_code_there() {
    let mut uc = engine32(false);
    // 0x1000: mov ecx, 1; 0x1100: mov edx, 2
    uc.mem_write(0x1000, &[0xB9, 0x01, 0x00, 0x00, 0x00]).unwrap();
    uc.mem_write(0x1100, &[0xBA, 0x02, 0x00, 0x00, 0x00]).unwrap();
    // Once: were the PC put back to the block, it would run.
    let moved = std::cell::Cell::new(false);
    uc.add_block_hook(0x1000, 0x1000, move |uc, _, _| {
        if !moved.replace(true) {
            uc.reg_write(Reg::EIP, 0x1100).unwrap();
        }
    })
    .unwrap();
    uc.emu_start(0x1000, 0x1105, 0, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::ECX).unwrap(), 0);
    assert_eq!(uc.reg_read(Reg::EDX).unwrap(), 2);
    assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x1105);
}

/// #163: `uc_emu_start`'s timeout (its own thread calls `uc_emu_stop`)
/// ends a block that jumps to itself, and chained blocks that loop for
/// ever, at a block's start; resumed with another timeout, they go on
/// from there. A lost stop shows as a run far longer than its timeout
/// (a rescuer thread stops the engine every 20 s, so the test fails
/// instead of hanging); see `cpu_arm64::tests` for the ARM64 host case.
#[test]
fn a_timeout_ends_endless_chained_blocks() {
    use crate::platform::time::{Duration, Instant};
    unsafe extern "C" {
        fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
    }
    let mut uc = two_blocks(None);
    let handle = uc.get_handle() as usize;
    // (The rescuer waits for the test's end, not 20 s more after it:
    // its sleep was 2 s of the test's time, #937.)
    let (done, finished) = std::sync::mpsc::channel::<()>();
    let rescuer = std::thread::spawn(move || {
        while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = finished.recv_timeout(Duration::from_secs(20)) {
            // SAFETY: the engine lives until the thread is joined.
            unsafe { uc_emu_stop(handle as *mut std::ffi::c_void) };
        }
    });
    let timed = |uc: &mut Unicorn<'static, ()>, pc: u64, end: u64| {
        let started = Instant::now();
        uc.emu_start(pc, end, 2_000, 0).unwrap();
        let took = started.elapsed();
        assert!(took < Duration::from_secs(10), "a 2 ms timeout ended the run after {took:?}: its stop was lost");
    };
    // 0x2000: again: jmp again
    uc.mem_write(0x2000, &[0xEB, 0xFE]).unwrap();
    timed(&mut uc, 0x2000, 0x2002);
    assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x2000);

    let mut pc = BLOCK_A;
    for _ in 0..100 {
        timed(&mut uc, pc, LOOP_END);
        pc = assert_stopped_at_a_block_start(&uc);
        assert_ne!(pc, LOOP_END);
    }
    drop(done);
    rescuer.join().unwrap();
    assert!(uc.reg_read(Reg::EAX).unwrap() > 1000, "the loop did not go on");
}

/// #410: `uc_emu_start` starts its timeout's thread before it clears
/// the CPU's exit request of earlier runs. A thread that starts the run
/// and is then off its CPU for longer than the timeout (a loaded host)
/// gets there after the timeout's `uc_emu_stop`: the clearing wiped
/// that stop's exit request, and `jmp $` ran until someone else
/// stopped it. The engine now looks at the stop request after the
/// clearing. `otw_before_start` holds the run where the clearing is
/// until the timeout has fired.
#[test]
fn a_timeout_that_fires_before_the_run_begins_is_not_lost() {
    use core::ffi::c_void;
    unsafe extern "C" {
        fn uc_emu_stop(uc: *mut c_void) -> i32;
        fn uc_query(uc: *mut c_void, kind: i32, result: *mut usize) -> i32;
        fn otw_before_start(uc: *mut c_void, f: Option<extern "C" fn(*mut c_void)>, data: *mut c_void);
    }
    const UC_QUERY_TIMEOUT: i32 = 4;
    /// Waits (at most 5 s) until the timeout's thread has stopped the run.
    extern "C" fn until_timed_out(uc: *mut c_void) {
        let started = std::time::Instant::now();
        let mut timed_out = 0usize;
        // SAFETY: the engine is open; uc_query only reads a field.
        while unsafe { uc_query(uc, UC_QUERY_TIMEOUT, &mut timed_out) } == 0
            && timed_out == 0
            && started.elapsed() < std::time::Duration::from_secs(5)
        {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    let mut uc = engine32(false);
    uc.mem_write(0x2000, &[0xEB, 0xFE]).unwrap(); // jmp $
    let handle = uc.get_handle() as *mut c_void;
    // SAFETY: the engine outlives the callback, which is removed below.
    unsafe { otw_before_start(handle, Some(until_timed_out), handle) };
    let (ended, ended_rx) = std::sync::mpsc::channel::<()>();
    let engine = handle as usize;
    let lost = Arc::new(AtomicBool::new(false));
    let watchdog_lost = lost.clone();
    let watchdog = std::thread::spawn(move || {
        if ended_rx.recv_timeout(std::time::Duration::from_secs(10)).is_err() {
            watchdog_lost.store(true, Ordering::SeqCst);
            // SAFETY: the engine lives until the thread is joined.
            unsafe { uc_emu_stop(engine as *mut c_void) };
        }
    });
    let result = uc.emu_start(0x2000, 0x2002, 2_000, 0);
    let _ = ended.send(());
    watchdog.join().unwrap();
    unsafe { otw_before_start(handle, None, core::ptr::null_mut()) };
    assert!(!lost.load(Ordering::SeqCst), "the timeout's stop was lost: jmp $ ran until the watchdog stopped it");
    assert_eq!(result, Ok(()));
    let mut timed_out = 0usize;
    // SAFETY: the engine is open.
    assert_eq!(unsafe { uc_query(handle, UC_QUERY_TIMEOUT, &mut timed_out) }, 0);
    assert_eq!(timed_out, 1, "ended by its timeout");
    assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x2000);
}
