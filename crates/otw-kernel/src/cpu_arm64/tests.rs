//! Tests of the ARM64 CPU backend.

use super::*;

/// #610: AAPCS64 for a call OTW makes with `double` and `float`
/// arguments: the floats in V0, V1 in their order, the integers in X0,
/// X1 in theirs, the `double` result back from V0.
#[test]
fn a_call_passes_floats_in_vector_registers_apart_from_integers() {
    const CODE: u64 = 0x0040_0000;
    const STACK: u64 = 0x0050_0000;
    let process = ProcessShared::new(false);
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    uc.reg_write(Reg::CPACR_EL1, CPACR_FPEN_ALL).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let flags = state.borrow().flags.clone();
    process.space.register(cursor, uc.get_handle() as usize, flags);
    map_in(&mut uc, &state, CODE, 0x1000).unwrap();
    map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
    // double f(void *this, double by, long n, float plus): by * n +
    // plus, X0 = this. scvtf d2, x1; fmul d0, d0, d2; fcvt d1, s1;
    // fadd d0, d0, d1; ret
    let code: Vec<u8> = [0x9E62_0022u32, 0x1E62_0800, 0x1E22_C021, 0x1E61_2800, 0xD65F_03C0].iter().flat_map(|w| w.to_le_bytes()).collect();
    uc.mem_write(CODE, &code).unwrap();
    uc.reg_write(Reg::SP, STACK + 0x8000).unwrap();
    uc.reg_write(Reg::X19, 0x5555).unwrap();
    let mut memory = Arm64GuestMemory { uc: &mut uc, run: Some(&state) };
    let args = [0x1234, 2.5f64.to_bits(), 3, u64::from(0.5f32.to_bits())];
    assert_eq!(memory.call_guest_float(CODE, &args, &[false, true, false, true]), Some((0x1234, 8.0f64.to_bits())));
    assert_eq!((uc.reg_read(Reg::SP).unwrap(), uc.reg_read(Reg::X19).unwrap()), (STACK + 0x8000, 0x5555));
    process.space.detach(cursor);
}

/// #331: with CPUs in parallel (`OTW_PARALLEL_THREADS`), a 64-bit
/// exclusive pair (`ldaxr`/`stlxr`, every Rust atomic on a usize) is a
/// host 64-bit compare-and-swap. Unicorn's MSVC build (Windows hosts)
/// left CONFIG_ATOMIC64 undefined, so the store asked QEMU for an
/// exclusive step (EXCP_ATOMIC) that Unicorn never takes: the CPU loop
/// ran the same store again for ever. Here the engine's timeout turns
/// that hang into a failure.
#[test]
fn a_64_bit_exclusive_store_on_parallel_cpus_completes() {
    let parallel = crate::cpu::ParallelCpus::hold();
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    uc.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    uc.mem_map(0x10000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    // retry: ldaxr x1, [x0]; add x1, x1, #1; stlxr w2, x1, [x0]; cbnz w2, retry
    let code: Vec<u8> = [0xC85FFC01u32, 0x91000421, 0xC802FC01, 0x35FFFFA2]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect();
    uc.mem_write(0x1000, &code).unwrap();
    uc.mem_write(0x10000, &41u64.to_le_bytes()).unwrap();
    uc.reg_write(Reg::X0, 0x10000).unwrap();
    uc.reg_write(Reg::X2, 7).unwrap();
    let end = 0x1000 + code.len() as u64;
    let ran = uc.emu_start(0x1000, end, 5 * SECOND_SCALE, 0);
    drop(parallel);
    ran.unwrap();
    assert_eq!(uc.reg_read(Reg::PC).unwrap(), end, "the exclusive store never completed");
    let mut stored = [0u8; 8];
    uc.mem_read(0x10000, &mut stored).unwrap();
    assert_eq!(u64::from_le_bytes(stored), 42);
    assert_eq!(uc.reg_read(Reg::X2).unwrap(), 0, "stlxr's status: stored");
}

/// #297: on an ARM64 Windows host Unicorn registers a vectored
/// exception handler (it commits the code buffer's pages as they are
/// first written) through a closure of ARM64 code that
/// `otw_arm64_seh_closure` writes; the x64 closure upstream wrote there
/// crashed at the first fault. Run as ARM64 guest code, the closure
/// keeps x0 (the exception pointers), loads the engine into x1 and
/// jumps to the handler without touching the link register, so the
/// handler returns straight to Windows' dispatcher.
#[test]
fn the_windows_arm64_code_buffer_handler_closure_tail_calls_the_handler() {
    unsafe extern "C" {
        fn otw_arm64_seh_closure(out: *mut u8, uc: *mut std::ffi::c_void, handler: *mut std::ffi::c_void);
    }
    const ENGINE: u64 = 0x1122_3344_5566_7788;
    const HANDLER: u64 = 0x2000;
    let mut closure = [0u8; 32];
    // SAFETY: 32 writable bytes; the pointers are only stored.
    unsafe {
        otw_arm64_seh_closure(
            closure.as_mut_ptr(),
            ENGINE as usize as *mut std::ffi::c_void,
            HANDLER as usize as *mut std::ffi::c_void,
        )
    };
    assert_eq!(&closure[16..24], &ENGINE.to_le_bytes(), "the engine, as a literal");
    assert_eq!(&closure[24..32], &HANDLER.to_le_bytes(), "the handler, as a literal");

    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    uc.mem_map(0x1000, 0x2000, unicorn_engine::Prot::ALL).unwrap();
    uc.mem_write(0x1000, &closure).unwrap();
    uc.reg_write(Reg::X0, 0xE0E0).unwrap();
    uc.reg_write(Reg::X30, 0x3000).unwrap();
    uc.emu_start(0x1000, HANDLER, 5 * SECOND_SCALE, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::PC).unwrap(), HANDLER, "jumped to the handler");
    assert_eq!(uc.reg_read(Reg::X0).unwrap(), 0xE0E0, "first argument kept");
    assert_eq!(uc.reg_read(Reg::X1).unwrap(), ENGINE, "second argument: the engine");
    assert_eq!(uc.reg_read(Reg::X30).unwrap(), 0x3000, "a tail call: the return address is the caller's");
}

/// #456, as `cpu::engine_tests` for x86: with a write hook installed, a stop
/// asked for during a store is seen at the next access, not right
/// after the store. Leaving there put the PC back to the store, which
/// ran again: a post-indexed `str w1, [x0], #4` stored twice and its
/// base moved on once.
#[test]
fn with_a_write_hook_a_stop_at_a_store_runs_the_instruction_once() {
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    uc.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    uc.mem_map(0x10000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    let writes = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = writes.clone();
    uc.add_mem_hook(HookType::MEM_WRITE, 0x10000, 0x10003, move |uc, _, _, _, _| {
        seen.set(seen.get() + 1);
        if seen.get() == 1 {
            uc.emu_stop().unwrap();
        }
        true
    })
    .unwrap();
    // str w1, [x0], #4; ldr w2, [x0]; movz x3, #1
    let code: Vec<u8> = [0xB8004401u32, 0xB9400002, 0xD2800023]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect();
    uc.mem_write(0x1000, &code).unwrap();
    uc.reg_write(Reg::X0, 0x10000).unwrap();
    uc.reg_write(Reg::X1, 7).unwrap();
    let end = 0x1000 + code.len() as u64;
    uc.emu_start(0x1000, end, 0, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::PC).unwrap(), 0x1004, "stopped at the next access, after the store");
    assert_eq!(uc.reg_read(Reg::X0).unwrap(), 0x10004);
    uc.emu_start(0x1004, end, 0, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::PC).unwrap(), end);
    assert_eq!(writes.get(), 1, "the store ran once");
    assert_eq!(uc.reg_read(Reg::X0).unwrap(), 0x10004);
    assert_eq!(uc.reg_read(Reg::X3).unwrap(), 1);
    let mut word = [0u8; 4];
    uc.mem_read(0x10000, &mut word).unwrap();
    assert_eq!(u32::from_le_bytes(word), 7);
}

/// #147, as for x86 (`cpu::engine_tests`): with OTW's fault hook over the
/// whole address space, a loop's stores to a page without code take
/// Unicorn's fast path after the first.
#[test]
fn stores_to_a_page_without_code_take_the_fast_path() {
    unsafe extern "C" {
        fn otw_slow_writes(uc: *mut std::ffi::c_void) -> u64;
    }
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    uc.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    uc.mem_map(0x10000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    uc.add_mem_hook(
        HookType::MEM_READ_UNMAPPED
            | HookType::MEM_WRITE_UNMAPPED
            | HookType::MEM_FETCH_UNMAPPED
            | HookType::MEM_READ_PROT
            | HookType::MEM_WRITE_PROT
            | HookType::MEM_FETCH_PROT,
        0,
        u64::MAX,
        |_, _, _, _, _| false,
    )
    .unwrap();
    // movz x1, #1, lsl 16; movz x2, #0x86a0; movk x2, #1, lsl 16;
    // again: str x2, [x1]; subs x2, x2, #1; b.ne again
    let code: Vec<u8> = [0xD2A00021u32, 0xD290D402, 0xF2A00022, 0xF9000022, 0xF1000442, 0x54FFFFC1]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect();
    uc.mem_write(0x1000, &code).unwrap();
    uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0).unwrap();
    let mut stored = [0u8; 8];
    uc.mem_read(0x10000, &mut stored).unwrap();
    assert_eq!(u64::from_le_bytes(stored), 1);
    // SAFETY: the handle is a live engine.
    let slow = unsafe { otw_slow_writes(uc.get_handle() as *mut std::ffi::c_void) };
    assert!(slow <= 2, "{slow} of 100000 stores took the slow path");
}

/// Two blocks that branch to each other, as `cpu::slice_tests::two_blocks`
/// for x86: block A (0x1000) `add x0, x0, #1; b B`, block B (0x1008)
/// `add x1, x1, #1`, then `cmp x1, x2; b.ne A` (`n`: Some(N), ending at
/// `LOOP_END`) or `b A` (None: for ever). Chained, an AArch64 block
/// jumps to the next without writing the PC: after a stop the CPU loop
/// has to set it from the block whose start saw the request.
fn two_blocks(n: Option<u64>) -> Unicorn<'static, ()> {
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    uc.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    uc.add_mem_hook(
        HookType::MEM_READ_UNMAPPED | HookType::MEM_WRITE_UNMAPPED | HookType::MEM_FETCH_UNMAPPED,
        0,
        u64::MAX,
        |_, _, _, _, _| false,
    )
    .unwrap();
    let mut words = vec![0x91000400u32, 0x14000001, 0x91000421];
    match n {
        Some(n) => {
            words.extend([0xEB02003F, 0x54FFFF81]);
            uc.reg_write(Reg::X2, n).unwrap();
        }
        None => words.push(0x17FFFFFD),
    }
    let code: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    uc.mem_write(0x1000, &code).unwrap();
    uc
}

const BLOCK_A: u64 = 0x1000;
const BLOCK_B: u64 = 0x1008;
const LOOP_END: u64 = 0x1014;

fn assert_stopped_at_a_block_start(uc: &Unicorn<'_, ()>) -> u64 {
    let pc = uc.reg_read(Reg::PC).unwrap();
    let (x0, x1) = (uc.reg_read(Reg::X0).unwrap(), uc.reg_read(Reg::X1).unwrap());
    match pc {
        BLOCK_A => assert_eq!(x0, x1, "stopped at A"),
        BLOCK_B => assert_eq!(x0, x1 + 1, "stopped at B"),
        LOOP_END => assert_eq!(x0, x1, "ended"),
        _ => panic!("stopped at {pc:#x}, not at a block's start"),
    }
    pc
}

/// #1107, as `cpu::slice_tests` for x86: AArch64 code that never makes a
/// call is stopped when its time slice runs out, at the start of a
/// block, at the same instruction every run, and stopped and gone on
/// with it does the same work.
#[test]
fn a_time_slice_stops_code_that_makes_no_calls_at_the_same_place_every_run() {
    unsafe extern "C" {
        fn otw_slice_take(uc: *mut std::ffi::c_void) -> bool;
    }
    // SAFETY: an open engine, out of its run.
    let taken = |uc: &Unicorn<'_, ()>| unsafe { otw_slice_take(uc.get_handle() as *mut std::ffi::c_void) };
    const SLICE: u64 = 150_001;
    let run = || {
        let mut uc = two_blocks(None);
        start_slice(&uc, SLICE as u32);
        let mut stops = Vec::new();
        let mut pc = BLOCK_A;
        for _ in 0..3 {
            uc.emu_start(pc, 0, 60 * SECOND_SCALE, 0).unwrap();
            assert!(taken(&uc), "stopped by its slice");
            assert!(!taken(&uc), "taken once");
            pc = assert_stopped_at_a_block_start(&uc);
            stops.push((pc, uc.reg_read(Reg::X0).unwrap(), uc.reg_read(Reg::X1).unwrap()));
        }
        stops
    };
    let stops = run();
    // Two instructions a block: the block that does not fit in what
    // is left of a slice (one instruction) is not begun.
    let instructions: Vec<u64> = stops.iter().map(|(_, x0, x1)| (x0 + x1) * 2).collect();
    assert_eq!(instructions, [SLICE - 1, 2 * (SLICE - 1), 3 * (SLICE - 1)]);
    assert_eq!(run(), stops, "the same places every run");

    let mut uc = two_blocks(Some(400_000));
    start_slice(&uc, 0xFFFF);
    let (mut pc, mut slices) = (BLOCK_A, 0);
    loop {
        uc.emu_start(pc, LOOP_END, 60 * SECOND_SCALE, 0).unwrap();
        pc = assert_stopped_at_a_block_start(&uc);
        if !taken(&uc) {
            break;
        }
        slices += 1;
    }
    assert_eq!(pc, LOOP_END);
    assert_eq!((uc.reg_read(Reg::X0).unwrap(), uc.reg_read(Reg::X1).unwrap()), (400_000, 400_000));
    // Five instructions a round: 2 million, 65535 a slice.
    assert_eq!(slices, 30);
}

/// #163: another host thread's `uc_emu_stop` ends chained blocks at the
/// start of the next block, the PC there; resumed from it, every
/// instruction runs exactly once.
///
/// #433, as `cpu::slice_tests` for x86: the loop has no end of its own until
/// `STOPS` stops have ended runs; only then is its limit set, a little
/// further on. A loop of a fixed length could end before a stopper
/// thread starved of CPUs sent its first stop.
#[test]
fn another_threads_stops_end_chained_blocks_at_a_block_start() {
    use crate::platform::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    unsafe extern "C" {
        fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
    }
    const STOPS: u32 = 3;
    const ROUNDS_AFTER: u64 = 1_000_000;
    const NO_END: u64 = 1 << 32;
    let mut uc = two_blocks(Some(NO_END));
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
    let (mut pc, mut stops, mut limit) = (BLOCK_A, 0, NO_END);
    loop {
        uc.emu_start(pc, LOOP_END, 0, 0).unwrap();
        pc = assert_stopped_at_a_block_start(&uc);
        if pc == LOOP_END {
            break;
        }
        stops += 1;
        if stops == STOPS {
            limit = uc.reg_read(Reg::X1).unwrap() + ROUNDS_AFTER;
            uc.reg_write(Reg::X2, limit).unwrap();
        }
    }
    done.store(true, Ordering::Relaxed);
    stopper.join().unwrap();
    assert!(stops >= STOPS, "{NO_END} rounds ran with {stops} stops: another thread's stops were lost");
    assert_eq!(uc.reg_read(Reg::X0).unwrap(), limit);
    assert_eq!(uc.reg_read(Reg::X1).unwrap(), limit);
}

/// #163: a block hook that asks to stop stops before the block's first
/// instruction; one that moves the PC (as OTW's API thunks return)
/// skips the block.
#[test]
fn block_hooks_stopping_or_moving_the_pc() {
    const N: u64 = 1000;
    let mut uc = two_blocks(Some(N));
    let calls = Rc::new(std::cell::Cell::new(0u64));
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
    assert_eq!(uc.reg_read(Reg::X0).unwrap(), N);
    assert_eq!(calls.get(), 2 * N + stops);

    // 0x1800: movz x3, #1; 0x1900: movz x4, #2
    let mut uc = two_blocks(None);
    uc.mem_write(0x1800, &0xD2800023u32.to_le_bytes()).unwrap();
    uc.mem_write(0x1900, &0xD2800044u32.to_le_bytes()).unwrap();
    // Once: were the PC put back to the block, it would run.
    let moved = std::cell::Cell::new(false);
    uc.add_block_hook(0x1800, 0x1800, move |uc, _, _| {
        if !moved.replace(true) {
            uc.reg_write(Reg::PC, 0x1900).unwrap();
        }
    })
    .unwrap();
    uc.emu_start(0x1800, 0x1904, 0, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::X3).unwrap(), 0);
    assert_eq!(uc.reg_read(Reg::X4).unwrap(), 2);
    assert_eq!(uc.reg_read(Reg::PC).unwrap(), 0x1904);
}

/// #163: `uc_emu_start`'s timeout ends a branch to itself and chained
/// blocks that loop for ever at a block's start; resumed, they go on.
/// A stop lost between the timeout's thread and the CPU (on an ARM64
/// host, without the barriers in `cpu_exit` and `cpu_handle_interrupt`
/// about one run in forty) shows as a run far longer than its timeout:
/// a rescuer thread stops the engine every 20 s so the test fails
/// instead of hanging.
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
    // 0x1800: b .
    uc.mem_write(0x1800, &0x14000000u32.to_le_bytes()).unwrap();
    timed(&mut uc, 0x1800, 0x1804);
    assert_eq!(uc.reg_read(Reg::PC).unwrap(), 0x1800);

    let mut pc = BLOCK_A;
    for _ in 0..100 {
        timed(&mut uc, pc, LOOP_END);
        pc = assert_stopped_at_a_block_start(&uc);
        assert_ne!(pc, LOOP_END);
    }
    drop(done);
    rescuer.join().unwrap();
    assert!(uc.reg_read(Reg::X0).unwrap() > 1000, "the loop did not go on");
}

#[test]
fn unicorn_arm64_svc_brk_neon_and_nested_emulation_work() {
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    uc.mem_map(0x1000, 0x3000, unicorn_engine::Prot::ALL).unwrap();
    // 0x1000: fmov d0, #2.0 (0x1E601000); svc #0 (0xD4000001); mov x0, #42 (0xD2800540); brk #0xf003 (0xD43E0060)
    let code: [u8; 16] = [
        0x00, 0x10, 0x60, 0x1E,
        0x01, 0x00, 0x00, 0xD4,
        0x40, 0x05, 0x80, 0xD2,
        0x60, 0x00, 0x3E, 0xD4,
    ];
    uc.mem_write(0x1000, &code).unwrap();
    // Inner callback at 0x2000: mov x1, #99 (0xD2800C61); ret (0xD65F03C0)
    let inner: [u8; 8] = [0x61, 0x0C, 0x80, 0xD2, 0xC0, 0x03, 0x5F, 0xD6];
    uc.mem_write(0x2000, &inner).unwrap();
    uc.mem_write(0x3000, &INSN_SVC_1.to_le_bytes()).unwrap();

    let events = Rc::new(RefCell::new(Vec::<(u32, u64)>::new()));
    let seen = events.clone();
    uc.add_intr_hook(move |uc, intno| {
        let pc = uc.reg_read(Reg::PC).unwrap();
        seen.borrow_mut().push((intno, pc));
        if intno == 2 {
            // Nested emulation inside SVC hook + TB flush.
            let saved_pc = pc;
            let _ = uc.ctl_flush_tb();
            let _ = uc.reg_write(Reg::X30, 0x3000);
            uc.emu_start(0x2000, 0x3000, 0, 0).unwrap();
            let _ = uc.reg_write(Reg::PC, saved_pc);
        } else if intno == 7 {
            let _ = uc.emu_stop();
        }
    })
    .unwrap();

    uc.emu_start(0x1000, 0x1010, 0, 0).unwrap();
    let recorded = events.borrow().clone();
    // SVC #0 at 0x1004 reports intno=2 with PC=0x1008; BRK #0xf003 at 0x100C reports intno=7 with PC=0x100C.
    assert_eq!(recorded, vec![(2, 0x1008), (7, 0x100C)]);
    assert_eq!(uc.reg_read(Reg::X0).unwrap(), 42);
    assert_eq!(uc.reg_read(Reg::X1).unwrap(), 99);
    let q0 = uc.reg_read_long(Reg::Q0).unwrap();
    assert_eq!(f64::from_bits(u64::from_le_bytes(q0[..8].try_into().unwrap())), 2.0);
}

/// #368, as `cpu::stop_tests` for x86: a stop asked for (and every retry of
/// `interrupt` over) between the run loop's check and Unicorn's start
/// still stops the engine before it runs a `b .`.
#[test]
fn a_stop_asked_for_between_the_check_and_the_start_is_not_lost() {
    unsafe extern "C" {
        fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
    }
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    uc.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    uc.mem_write(0x1000, &0x1400_0000u32.to_le_bytes()).unwrap(); // b .
    let space = AddressSpace::new();
    let flags = Arc::new(super::super::space::CpuFlags::default());
    let cursor = space.attach(&mut uc);
    let handle = uc.get_handle() as usize;
    space.register(cursor, handle, flags.clone());
    let stall_space = space.clone();
    *flags.stall.lock().unwrap() = Some(Box::new(move || {
        std::thread::spawn(move || stall_space.interrupt()).join().unwrap();
    }));
    let (ended, ended_rx) = std::sync::mpsc::channel::<()>();
    let lost = Arc::new(AtomicBool::new(false));
    let watchdog_lost = lost.clone();
    let watchdog = std::thread::spawn(move || {
        if ended_rx.recv_timeout(std::time::Duration::from_secs(5)).is_err() {
            watchdog_lost.store(true, Ordering::SeqCst);
            // SAFETY: the engine lives until the thread is joined.
            unsafe { uc_emu_stop(handle as *mut std::ffi::c_void) };
        }
    });
    flags.in_guest.store(true, Ordering::SeqCst);
    let result = flags.run_guest(&mut uc, 0x1000, 0x2000, 0, 0);
    flags.in_guest.store(false, Ordering::SeqCst);
    let _ = ended.send(()); // (the watchdog is gone if it fired)
    watchdog.join().unwrap();
    assert!(!lost.load(Ordering::SeqCst), "the stop was lost: the guest spun until the watchdog stopped it");
    assert_eq!(result, Some(Ok(())));
    assert_eq!(uc.reg_read(Reg::PC).unwrap(), 0x1000);
    assert!(flags.interrupt.load(Ordering::SeqCst) && flags.stop.load(Ordering::SeqCst));
    space.detach(cursor);
}

/// #1572, as `cpu::hold_tests` for x86: a thread held suspended touches
/// the subsystem's `Rc` (shared by the process's host threads, its count
/// not atomic) only with the process's lock, and serves with it.
#[test]
fn a_held_thread_touches_the_shared_subsystem_only_with_the_lock() {
    use crate::syscall::held::{count_while_waiting_for_the_lock, Serves};
    let process = ProcessShared::new(true);
    let lock = process.lock.clone();
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    let serves = Rc::new(Serves::default());
    let calls: Rc<dyn SystemCalls> = serves.clone();
    state.borrow_mut().subsystem = Some(calls.clone());
    // (This test's two, the state's one: no clone of the held thread's.)
    let seen = count_while_waiting_for_the_lock(&lock, &calls, || emulate::serve_while_held(&mut uc, &state));
    assert_eq!(seen, 3, "the held thread changed the subsystem's count without the lock");
    assert_eq!(serves.served_with_lock.get(), Some(true), "served with the lock");
    assert_eq!(Rc::strong_count(&calls), 3, "its clone is dropped");
    assert!(!lock.held(), "the lock is given back");
}
