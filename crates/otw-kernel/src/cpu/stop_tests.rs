//! Tests of stops: nested levels, another thread's stop, interrupts and stops around calls.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::engine_tests::engine32;

/// A CPU whose outer level runs an "API call" (a nop, hooked) that
/// runs guest code nested and then returns to its caller, as
/// DispatchMessageW runs a window procedure; the program goes on with
/// `mov eax, 1` up to the outer level's end. `during` runs in the
/// nested level's first instruction, `after` once the nested level
/// has ended. The outer level's result, EAX and EIP.
fn outer_level_after_a_nested_one(
    during: impl Fn(&mut Unicorn<'_, ()>, &super::super::space::CpuFlags) + 'static,
    after: impl Fn(&mut Unicorn<'_, ()>, &super::super::space::CpuFlags) + 'static,
) -> (Result<(), uc_error>, u64, u64) {
    const CODE: u64 = 0x0040_0000;
    const CALLBACK: u64 = 0x0040_0100;
    let process = ProcessShared::new(true);
    let lock = process.lock.clone();
    let mut uc = thread_cpu(false).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let flags = state.borrow().flags.clone();
    process.space.register(cursor, uc.get_handle() as usize, flags.clone());
    map_in(&mut uc, &state, CODE, 0x1000).unwrap();
    // nop (the call); mov eax, 1
    uc.mem_write(CODE, &[0x90, 0xB8, 0x01, 0x00, 0x00, 0x00]).unwrap();
    // The window procedure: mov ebx, 2; nop (the level's end).
    uc.mem_write(CALLBACK, &[0xBB, 0x02, 0x00, 0x00, 0x00, 0x90]).unwrap();
    let (hook_state, hook_flags) = (state.clone(), flags.clone());
    uc.add_code_hook(CODE, CODE, move |uc, _, _| {
        let _entry = HookEntry::new(uc, &hook_state, &lock);
        hook_state.borrow_mut().levels.push(0);
        let nested = emulate(uc, &hook_state, CALLBACK, CALLBACK as u32 + 5, 0, 0);
        hook_state.borrow_mut().levels.pop();
        assert_eq!(nested, Ok(()));
        after(uc, &hook_flags);
        // The call returns to its caller.
        uc.reg_write(Reg::EIP, CODE + 1).unwrap();
    })
    .unwrap();
    let during_flags = flags.clone();
    uc.add_code_hook(CALLBACK, CALLBACK, move |uc, _, _| during(uc, &during_flags)).unwrap();
    uc.reg_write(Reg::EAX, 0).unwrap();
    let result = emulate(&mut uc, &state, CODE, CODE as u32 + 6, 0, 0);
    let (eax, eip) = (uc.reg_read(Reg::EAX).unwrap(), uc.reg_read(Reg::EIP).unwrap());
    process.space.detach(cursor);
    (result, eax, eip)
}

/// #423: another thread's stop (an unmap's barrier) that reaches a
/// nested level as it ends (a window procedure DispatchMessageW ran)
/// ends just that level: the level takes the flag, and Unicorn's stop
/// request with it. It used to stay set, and the outer level stopped
/// as soon as the call returned, with no flag to say why, and ended
/// as though the guest had: 32-bit Firefox's main thread, "guest
/// stopped without calling ExitProcess" right after DispatchMessageW
/// or PeekMessageW.
#[test]
fn a_stop_that_ends_a_nested_level_does_not_end_the_outer_one() {
    let (result, eax, eip) = outer_level_after_a_nested_one(
        |uc, flags| {
            flags.request_stop(uc.get_handle() as usize);
            // The level reached its end as the stop came.
            uc.reg_write(Reg::EIP, 0x0040_0105).unwrap();
        },
        |_, _| {},
    );
    assert_eq!(result, Ok(()));
    assert_eq!((eax, eip), (1, 0x0040_0006), "the outer level runs on to its end");
}

/// #423: a stop asked for (flag, then engine) once the nested level
/// has ended is the outer level's to take: it stops, sees the flag
/// and goes on, as for any stop (no end without a reason).
#[test]
fn a_stop_asked_for_after_a_nested_level_ended_is_the_outer_levels() {
    let (result, eax, eip) = outer_level_after_a_nested_one(|_, _| {}, |uc, flags| flags.request_stop(uc.get_handle() as usize));
    assert_eq!(result, Ok(()));
    assert_eq!((eax, eip), (1, 0x0040_0006), "the outer level runs on to its end");
}

/// #423: a CPU takes a stop with its engine's stop request: none is
/// left to stop code the engine runs on with in the same
/// `uc_emu_start` (an outer level, back from a hook).
#[test]
fn taking_a_stop_takes_the_engines_stop_request_with_it() {
    let mut uc = engine32(false);
    // 0x1000: nop (hooked); mov eax, 1
    uc.mem_write(0x1000, &[0x90, 0xB8, 0x01, 0x00, 0x00, 0x00]).unwrap();
    let flags = Arc::new(super::super::space::CpuFlags::default());
    let hook_flags = flags.clone();
    uc.add_code_hook(0x1000, 0x1000, move |uc, _, _| {
        hook_flags.request_stop(uc.get_handle() as usize);
        assert_eq!(hook_flags.take_stops(uc), (true, false));
        assert_eq!(hook_flags.take_stops(uc), (false, false), "taken once");
        uc.reg_write(Reg::EIP, 0x1001).unwrap();
    })
    .unwrap();
    uc.emu_start(0x1000, 0x1006, 0, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 1, "no stop left once taken");
    assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x1006);
}

/// Another host thread's stop (OTW's barrier, a process ending) ends a
/// loop of loads and stores that never leaves the guest: the CPU sees
/// it at the next block.
#[test]
fn another_threads_stop_ends_a_busy_loop() {
    unsafe extern "C" {
        fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
    }
    let mut uc = engine32(false);
    // again: mov eax, [0x10000]; inc eax; mov [0x10000], eax; jmp again
    let code = [0xA1, 0x00, 0x00, 0x01, 0x00, 0x40, 0xA3, 0x00, 0x00, 0x01, 0x00, 0xEB, 0xF3];
    uc.mem_write(0x1000, &code).unwrap();
    let handle = uc.get_handle() as usize;
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        // SAFETY: the engine lives until the thread is joined.
        unsafe { uc_emu_stop(handle as *mut std::ffi::c_void) };
    });
    uc.emu_start(0x1000, 0x1000 + code.len() as u64, 0, 0).unwrap();
    stopper.join().unwrap();
    let mut count = [0u8; 4];
    uc.mem_read(0x10000, &mut count).unwrap();
    assert!(u32::from_le_bytes(count) > 1000);
}

/// #363: Ctrl+C (`AddressSpace::interrupt`) that comes while the CPU
/// is in a hook, as in the API call that printed "READY" just before
/// the program's `jmp $`, finds it out of guest code and stops no
/// engine. Leaving the hook for guest code stops it then, though the
/// hook moved the PC (the call returning), so the run loop services
/// the interrupt; the guest spun on for good before.
#[test]
fn an_interrupt_during_a_hook_stops_the_cpu_when_it_goes_back_to_guest_code() {
    unsafe extern "C" {
        fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
    }
    let mut uc = engine32(false);
    // 0x1000: the "API thunk" (nop); 0x1100: jmp $, making no more calls.
    uc.mem_write(0x1000, &[0x90]).unwrap();
    uc.mem_write(0x1100, &[0xEB, 0xFE]).unwrap();
    let space = AddressSpace::new();
    let flags = Arc::new(super::super::space::CpuFlags::default());
    let cursor = space.attach(&mut uc);
    let handle = uc.get_handle() as usize;
    space.register(cursor, handle, flags.clone());
    let (hook_flags, hook_space) = (flags.clone(), space.clone());
    uc.add_code_hook(0x1000, 0x1000, move |uc, _, _| {
        // In the system, as `HookEntry::new` leaves it.
        hook_flags.in_guest.store(false, Ordering::SeqCst);
        hook_space.interrupt();
        // The call returns to its caller...
        uc.reg_write(Reg::EIP, 0x1100).unwrap();
        // ...and the CPU goes back to guest code (`HookEntry::drop`).
        hook_flags.back_to_guest(uc.get_handle() as usize);
    })
    .unwrap();
    // Were the stop lost, the loop would spin: a watchdog ends it.
    let lost = Arc::new(AtomicBool::new(false));
    let (ended, ended_rx) = std::sync::mpsc::channel::<()>();
    let watchdog_lost = lost.clone();
    let watchdog = std::thread::spawn(move || {
        if ended_rx.recv_timeout(std::time::Duration::from_secs(10)).is_err() {
            watchdog_lost.store(true, Ordering::SeqCst);
            // SAFETY: the engine lives until the thread is joined.
            unsafe { uc_emu_stop(handle as *mut std::ffi::c_void) };
        }
    });
    flags.in_guest.store(true, Ordering::SeqCst);
    uc.emu_start(0x1000, 0x2000, 0, 0).unwrap();
    flags.in_guest.store(false, Ordering::SeqCst);
    ended.send(()).unwrap();
    watchdog.join().unwrap();
    assert!(!lost.load(Ordering::SeqCst), "the interrupt was lost: the guest spun until the watchdog stopped it");
    assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x1100, "stopped where the call returned to");
    assert!(flags.interrupt.load(Ordering::SeqCst) && flags.stop.load(Ordering::SeqCst), "left for the run loop to service");
    space.detach(cursor);
}

/// #368: a stop asked for after the run loop looked for one and before
/// Unicorn started (the CPU's host thread off its CPU there, longer
/// than `interrupt` goes on calling `uc_emu_stop`) is still a stop:
/// the engine runs none of the `jmp $` and returns, the flags left for
/// the run loop. Unicorn clears its own stop request as it starts, so
/// it used to be lost and the guest spun until the watchdog ended it.
#[test]
fn a_stop_asked_for_between_the_check_and_the_start_is_not_lost() {
    unsafe extern "C" {
        fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
    }
    let mut uc = engine32(false);
    uc.mem_write(0x1000, &[0xEB, 0xFE]).unwrap(); // jmp $
    let space = AddressSpace::new();
    let flags = Arc::new(super::super::space::CpuFlags::default());
    let cursor = space.attach(&mut uc);
    let handle = uc.get_handle() as usize;
    space.register(cursor, handle, flags.clone());
    let stall_space = space.clone();
    *flags.stall.lock().unwrap() = Some(Box::new(move || {
        // Another thread interrupts the process, and is done with it
        // (all its retries too), before this CPU gets to start.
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
    assert_eq!(result, Some(Ok(())), "the engine was started, and stopped");
    assert_eq!(uc.reg_read(Reg::EIP).unwrap(), 0x1000, "stopped where it was to start");
    assert!(flags.interrupt.load(Ordering::SeqCst) && flags.stop.load(Ordering::SeqCst), "left for the run loop to service");
    space.detach(cursor);
}

/// A stop asked for before the run loop looks: nothing runs.
#[test]
fn a_stop_asked_for_before_the_check_starts_nothing() {
    let mut uc = engine32(false);
    uc.mem_write(0x1000, &[0xEB, 0xFE]).unwrap(); // jmp $
    let flags = super::super::space::CpuFlags::default();
    flags.stop.store(true, Ordering::SeqCst);
    assert_eq!(flags.run_guest(&mut uc, 0x1000, 0x2000, 0, 0), None);
}

/// The engine watches the stop flag only while `run_guest` runs it: a
/// run started otherwise afterwards is not stopped by a flag still
/// set (or by one whose CPU is gone).
#[test]
fn the_engine_watches_the_stop_flag_only_during_run_guest() {
    let mut uc = engine32(false);
    // 0x1000: mov eax, 7
    uc.mem_write(0x1000, &[0xB8, 0x07, 0x00, 0x00, 0x00]).unwrap();
    let flags = super::super::space::CpuFlags::default();
    assert_eq!(flags.run_guest(&mut uc, 0x1000, 0x1005, 0, 0), Some(Ok(())));
    assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 7);
    flags.stop.store(true, Ordering::SeqCst);
    uc.reg_write(Reg::EAX, 0).unwrap();
    uc.emu_start(0x1000, 0x1005, 0, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 7, "ran: the flag is not watched");
}

/// Back to guest code with no stop asked for: the CPU runs on.
#[test]
fn going_back_to_guest_code_with_no_stop_asked_for_runs_on() {
    let mut uc = engine32(false);
    // 0x1000: nop; mov eax, 7
    uc.mem_write(0x1000, &[0x90, 0xB8, 0x07, 0x00, 0x00, 0x00]).unwrap();
    let flags = Arc::new(super::super::space::CpuFlags::default());
    let hook_flags = flags.clone();
    uc.add_code_hook(0x1000, 0x1000, move |uc, _, _| {
        hook_flags.in_guest.store(false, Ordering::SeqCst);
        hook_flags.back_to_guest(uc.get_handle() as usize);
    })
    .unwrap();
    uc.emu_start(0x1000, 0x1006, 0, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 7);
    assert!(flags.in_guest.load(Ordering::SeqCst));
}

/// #424: another thread's `uc_emu_stop` (an unmap's barrier) asks for
/// the stop first and requests the exit after it. A CPU that reached an
/// API thunk in between skipped the thunk's hook (a stop was asked
/// for) and, with no exit requested yet, ran the thunk's own `ret`:
/// the call did nothing and returned with its arguments still on the
/// stack. 32-bit Firefox's `readLock` then popped its caller's EBP as
/// the return address and ran its stack. The CPU now leaves before the
/// instruction whose hooks it skips, and makes the call when it goes
/// on. `otw_ask_stop_only` stands in for the stopping thread caught
/// between its two stores.
#[test]
fn a_stop_asked_for_as_a_call_is_reached_does_not_skip_the_call() {
    unsafe extern "C" {
        fn otw_ask_stop_only(uc: *mut std::ffi::c_void);
    }
    const THUNK: u64 = 0x2000;
    const SLOT: u64 = 0x10010;
    let mut uc = engine32(false);
    let code = [
        0xA3, 0x00, 0x00, 0x01, 0x00, // mov [0x10000], eax (the stop comes here)
        0x6A, 0x55, // push 0x55 (the argument)
        0xFF, 0x15, 0x10, 0x00, 0x01, 0x00, // call [SLOT]
        0x89, 0xE3, // mov ebx, esp
    ];
    let end = 0x1000 + code.len() as u64;
    uc.mem_write(0x1000, &code).unwrap();
    uc.mem_write(SLOT, &(THUNK as u32).to_le_bytes()).unwrap();
    uc.mem_write(THUNK, &[0xC3]).unwrap(); // a thunk: `ret`, as OTW's
    let asked = Rc::new(std::cell::Cell::new(false));
    let ask = asked.clone();
    uc.add_mem_hook(HookType::MEM_WRITE, 0x10000, 0x10003, move |uc, _, _, _, _| {
        if !ask.replace(true) {
            // SAFETY: the hook's own engine, open.
            unsafe { otw_ask_stop_only(uc.get_handle() as *mut _) };
        }
        true
    })
    .unwrap();
    // The call, as the thunk hook makes it: stdcall, one argument.
    let calls = Rc::new(std::cell::Cell::new(0));
    let counted = calls.clone();
    uc.add_code_hook(THUNK, THUNK, move |uc, _, _| {
        counted.set(counted.get() + 1);
        let esp = uc.reg_read(Reg::ESP).unwrap();
        let mut back = [0u8; 4];
        uc.mem_read(esp, &mut back).unwrap();
        uc.reg_write(Reg::EAX, 0x1234).unwrap();
        uc.reg_write(Reg::ESP, esp + 8).unwrap();
        uc.reg_write(Reg::EIP, u32::from_le_bytes(back) as u64).unwrap();
    })
    .unwrap();
    let mut pc = 0x1000;
    // A stopped run goes on where it stopped, as `emulate` does.
    for _ in 0..4 {
        uc.emu_start(pc, end, 0, 0).unwrap();
        pc = uc.reg_read(Reg::EIP).unwrap();
        if pc == end {
            break;
        }
    }
    assert!(asked.get());
    assert_eq!(pc, end);
    assert_eq!(calls.get(), 1, "the call was made once (its hook skipped, the thunk's `ret` ran instead)");
    assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 0x1234);
    assert_eq!(uc.reg_read(Reg::EBX).unwrap(), 0x30000, "the call popped its argument");
}

/// A stop asked for while no run is going (it has nothing to stop)
/// does not end the next run: `uc_emu_start` clears it before it
/// looks at the stop request (#410).
#[test]
fn a_stop_asked_for_between_runs_does_not_end_the_next_one() {
    unsafe extern "C" {
        fn uc_emu_stop(uc: *mut std::ffi::c_void) -> i32;
    }
    let mut uc = engine32(false);
    // 0x1000: mov eax, 7
    uc.mem_write(0x1000, &[0xB8, 0x07, 0x00, 0x00, 0x00]).unwrap();
    uc.emu_start(0x1000, 0x1005, 0, 0).unwrap();
    uc.reg_write(Reg::EAX, 0).unwrap();
    // SAFETY: the engine is open.
    unsafe { uc_emu_stop(uc.get_handle() as *mut std::ffi::c_void) };
    uc.emu_start(0x1000, 0x1005, 0, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::EAX).unwrap(), 7, "the stale stop ended the run");
}
