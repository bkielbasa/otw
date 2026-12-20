//! Tests of CPUs in parallel, the engines' shared clock and memory mapped by another CPU.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::engine_tests::engine32;

/// #331, as `cpu_arm64::tests` for ARM64: with CPUs in parallel, a
/// 64-bit `lock cmpxchg` and `lock xadd` are host 64-bit atomics. On
/// Unicorn's MSVC build (no CONFIG_ATOMIC64) they asked for an
/// exclusive step Unicorn never takes and ran again for ever.
#[test]
fn locked_64_bit_instructions_on_parallel_cpus_complete() {
    let parallel = ParallelCpus::hold();
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    uc.mem_map(0x1000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    uc.mem_map(0x10000, 0x1000, unicorn_engine::Prot::ALL).unwrap();
    // mov rax, rdx; lock cmpxchg [rdi], rcx; lock xadd [rdi], rsi
    let code = [0x48, 0x89, 0xD0, 0xF0, 0x48, 0x0F, 0xB1, 0x0F, 0xF0, 0x48, 0x0F, 0xC1, 0x37];
    uc.mem_write(0x1000, &code).unwrap();
    uc.mem_write(0x10000, &0x1_0000_000Au64.to_le_bytes()).unwrap();
    uc.reg_write(Reg::RDI, 0x10000).unwrap();
    uc.reg_write(Reg::RDX, 0x1_0000_000A).unwrap();
    uc.reg_write(Reg::RCX, 0x2_0000_0014).unwrap();
    uc.reg_write(Reg::RSI, 3).unwrap();
    let end = 0x1000 + code.len() as u64;
    let ran = uc.emu_start(0x1000, end, 5 * SECOND_SCALE, 0);
    drop(parallel);
    ran.unwrap();
    assert_eq!(uc.reg_read(Reg::RIP).unwrap(), end, "a locked instruction never completed");
    let mut stored = [0u8; 8];
    uc.mem_read(0x10000, &mut stored).unwrap();
    assert_eq!(u64::from_le_bytes(stored), 0x2_0000_0017);
    assert_eq!(uc.reg_read(Reg::RSI).unwrap(), 0x2_0000_0014, "xadd's old value");
}

/// #395: a 32-bit program's threads on CPUs of their own, as the
/// runner makes them (`thread_cpu`, `start_registers`, a GDT each from
/// `gdt32`) over one address space. They must run at the same time: the
/// first sets a flag and spins for the second's answer without any
/// system call (taking turns, it would spin in vain), each finds its own
/// TIB through FS, and their `lock inc`s on one counter are not lost.
/// #454: each waits for the other with no bound on its spins, so how
/// fast the host runs them does not matter; the run's 60 s time limit
/// is the deadline, and a thread that stops short says after how long
/// and whether its time limit stopped it.
#[test]
fn two_32_bit_threads_on_cpus_of_their_own_run_at_once() {
    const CODE: u32 = 0x10000;
    const DATA: u32 = 0x11000;
    const TIBS: [u32; 2] = [0x12000, 0x13000];
    const GDTS: [u32; 2] = [0x14000, 0x15000];
    const ROUNDS: u32 = 100_000;
    const UC_QUERY_TIMEOUT: i32 = 4;
    unsafe extern "C" {
        fn uc_query(uc: *mut std::ffi::c_void, kind: i32, result: *mut usize) -> i32;
    }
    let parallel = ParallelCpus::hold();
    let space = crate::space::AddressSpace::new();
    let mut setup = thread_cpu(false).unwrap();
    let mut cursor = space.attach(&mut setup);
    assert!(space.map(&mut setup, &mut cursor, CODE as u64, 0x8000));
    let rounds = ROUNDS.to_le_bytes();
    // mov eax, fs:[0x18]; mov [esi], eax (its TIB's self pointer);
    // mov dword [ebx+4], 1 (the flag); until the answer: cmp dword
    // [ebx+16], 1; je; pause; jmp; then `lock inc dword [ebx]` ROUNDS
    // times.
    let mut first = vec![0x64, 0xA1, 0x18, 0, 0, 0, 0x89, 0x06, 0xC7, 0x43, 0x04, 1, 0, 0, 0];
    first.extend_from_slice(&[0x83, 0x7B, 0x10, 0x01, 0x74, 0x04, 0xF3, 0x90, 0xEB, 0xF6, 0xB9]);
    first.extend_from_slice(&rounds);
    first.extend_from_slice(&[0xF0, 0xFF, 0x03, 0xE2, 0xFB]);
    // The second: its TIB, then waits for the flag (cmp dword [ebx+4],
    // 1) and answers (mov dword [ebx+16], 1), then the same increments.
    let mut second = vec![0x64, 0xA1, 0x18, 0, 0, 0, 0x89, 0x06];
    second.extend_from_slice(&[0x83, 0x7B, 0x04, 0x01, 0x74, 0x04, 0xF3, 0x90, 0xEB, 0xF6, 0xC7, 0x43, 0x10, 1, 0, 0, 0, 0xB9]);
    second.extend_from_slice(&rounds);
    second.extend_from_slice(&[0xF0, 0xFF, 0x03, 0xE2, 0xFB]);
    let programs = [(CODE, first), (CODE + 0x100, second)];
    for (index, (at, code)) in programs.iter().enumerate() {
        setup.mem_write(*at as u64, code).unwrap();
        setup.mem_write(TIBS[index] as u64 + 0x18, &TIBS[index].to_le_bytes()).unwrap();
        setup.mem_write(GDTS[index] as u64, &gdt32(TIBS[index])).unwrap();
    }
    let ends: Vec<u64> = programs.iter().map(|(at, code)| *at as u64 + code.len() as u64).collect();
    let together = Arc::new(std::sync::Barrier::new(2));
    let threads: Vec<_> = (0..2usize)
        .map(|index| {
            let (space, together) = (space.clone(), together.clone());
            let (begin, end) = (programs[index].0 as u64, ends[index]);
            std::thread::spawn(move || {
                let mut uc = thread_cpu(false).unwrap();
                let _cursor = space.attach(&mut uc);
                let start = WorkerStart { id: index as u32 + 2, entry: begin as u32, param: 0, sp: 0x17000 - 0x800 * index as u32, teb: TIBS[index], gdt: GDTS[index] };
                start_registers(&mut uc, false, start).unwrap();
                uc.reg_write(Reg::EBX, DATA as u64).unwrap();
                uc.reg_write(Reg::ESI, (DATA + 0x100 + 4 * index as u32) as u64).unwrap();
                together.wait();
                let started = std::time::Instant::now();
                let ran = uc.emu_start(begin, end, 60 * SECOND_SCALE, 0);
                let took = started.elapsed();
                let mut timed_out = 0usize;
                // SAFETY: the engine is open; uc_query only reads a field.
                unsafe { uc_query(uc.get_handle() as *mut std::ffi::c_void, UC_QUERY_TIMEOUT, &mut timed_out) };
                (ran, uc.reg_read(Reg::EIP).unwrap(), took, timed_out)
            })
        })
        .collect();
    let outcomes: Vec<_> = threads.into_iter().map(|thread| thread.join().unwrap()).collect();
    drop(parallel);
    // Taking turns, the first spins until its run's time limit stops
    // it, short of its end.
    for (index, (ran, eip, took, timed_out)) in outcomes.into_iter().enumerate() {
        ran.unwrap();
        assert_eq!(eip, ends[index], "thread {index} stopped short after {took:?} (by its time limit: {timed_out}): the threads took turns");
    }
    let word = |at: u32| {
        let mut bytes = [0u8; 4];
        setup.mem_read(at as u64, &mut bytes).unwrap();
        u32::from_le_bytes(bytes)
    };
    assert_eq!([word(DATA + 0x100), word(DATA + 0x104)], TIBS, "each thread's FS is its own TIB");
    assert_eq!(word(DATA), 2 * ROUNDS, "`lock inc` lost increments");
}

/// #454: every engine, as it starts, ran QEMU's `init_get_clock`,
/// which set the process-wide `use_rt_clock` to 0 and then, once
/// `clock_gettime(CLOCK_MONOTONIC)` had answered, back to 1. Another
/// engine's timeout thread that read the clock in between got the
/// time of day (`gettimeofday`, decades) instead of the monotonic
/// clock (since boot): its run looked out of time at once and was
/// stopped. The flag never reads 0 now while engines start.
#[cfg(unix)]
#[test]
fn starting_an_engine_never_unsets_the_clock_other_engines_read() {
    unsafe extern "C" {
        fn init_get_clock();
        static use_rt_clock: i32;
    }
    // SAFETY: what every engine's start calls; sets one int.
    unsafe { init_get_clock() };
    let done = Arc::new(AtomicBool::new(false));
    let reader = {
        let done = done.clone();
        std::thread::spawn(move || {
            let mut unset = 0u64;
            while !done.load(Ordering::Relaxed) {
                // SAFETY: an int other threads store whole.
                if unsafe { core::ptr::read_volatile(&raw const use_rt_clock) } == 0 {
                    unset += 1;
                }
            }
            unset
        })
    };
    for _ in 0..200_000 {
        // SAFETY: as above.
        unsafe { init_get_clock() };
    }
    done.store(true, Ordering::Relaxed);
    assert_eq!(reader.join().unwrap(), 0, "a reader saw the monotonic clock switched off while an engine started");
}

/// #454, the symptom: a run with a 60 s time limit, stopped by its
/// timeout thread within milliseconds while other engines started
/// (two_32_bit_threads_on_cpus_of_their_own_run_at_once under the
/// whole test suite: "thread 0 did not finish" after 1 ms). Here
/// `jmp $` runs while another thread starts engines, then stops it.
#[test]
fn engines_starting_meanwhile_do_not_time_a_run_out() {
    use core::ffi::c_void;
    unsafe extern "C" {
        fn uc_emu_stop(uc: *mut c_void) -> i32;
        fn uc_query(uc: *mut c_void, kind: i32, result: *mut usize) -> i32;
    }
    const UC_QUERY_TIMEOUT: i32 = 4;
    let mut uc = engine32(false);
    uc.mem_write(0x2000, &[0xEB, 0xFE]).unwrap(); // jmp $
    let engine = uc.get_handle() as usize;
    let ended = Arc::new(AtomicBool::new(false));
    let starter = {
        let ended = ended.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            for _ in 0..300 {
                let mut other = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
                other.reg_write(Reg::EAX, 0).unwrap();
            }
            // Again until it ends: a stop before the run began is
            // cleared as it begins.
            while !ended.load(Ordering::SeqCst) {
                // SAFETY: the engine lives until the thread is joined.
                unsafe { uc_emu_stop(engine as *mut c_void) };
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        })
    };
    let started = std::time::Instant::now();
    let result = uc.emu_start(0x2000, 0x2002, 60 * SECOND_SCALE, 0);
    let took = started.elapsed();
    ended.store(true, Ordering::SeqCst);
    starter.join().unwrap();
    assert_eq!(result, Ok(()));
    let mut timed_out = 0usize;
    // SAFETY: the engine is open.
    assert_eq!(unsafe { uc_query(engine as *mut c_void, UC_QUERY_TIMEOUT, &mut timed_out) }, 0);
    assert_eq!(timed_out, 0, "a 60 s time limit ended the run after {took:?}");
}

/// #414: a 32-bit process has no pool every CPU maps once: each CPU
/// maps what the others allocate as it catches up. A thread in a call
/// that gave the lock up (a sleep, a wait) and came back had not: it
/// finished the IPC thread's pipe read into a buffer that thread had
/// just allocated, the write found no memory there, and 32-bit
/// Firefox's IPC thread parsed the buffer's old bytes ("failed to
/// read handle payload", an assertion's int3). The subsystem's reads
/// and writes through a CPU now catch it up first, unmaps included.
#[test]
fn a_cpu_back_in_a_call_reaches_memory_another_cpu_mapped_meanwhile() {
    const BUFFER: u64 = 0x4281_1000;
    let process = ProcessShared::new(true);
    let mut ipc = thread_cpu(false).unwrap();
    let mut other = thread_cpu(false).unwrap();
    let ipc_state = RefCell::new(RunState::new(process.clone()));
    let other_state = Rc::new(RefCell::new(RunState::new(process.clone())));
    ipc_state.borrow_mut().cursor = Some(process.space.attach(&mut ipc));
    other_state.borrow_mut().cursor = Some(process.space.attach(&mut other));
    // The other thread entered its call up to date.
    sync_space(&mut other, &other_state);
    // The IPC thread allocates its read buffer meanwhile.
    map_in(&mut ipc, &ipc_state, BUFFER, 0x1000).unwrap();
    // The other thread, back in its call, finishes the read.
    let mut memory = UnicornGuestMemory { uc: &mut other, run: Some(&other_state) };
    assert_eq!(memory.write_bytes(BUFFER as u32 + 0x10, b"message"), Some(()), "the message reaches the buffer");
    assert_eq!(ipc.mem_read_as_vec(BUFFER + 0x10, 7).unwrap(), b"message", "the IPC thread reads it there");
    assert_eq!(memory.read_bytes(BUFFER as u32 + 0x10, 7).as_deref(), Some(&b"message"[..]));
    // Freed meanwhile: gone for the other CPU too, not its old bytes.
    assert!(unmap_in(&mut ipc, &ipc_state, BUFFER, 0x1000));
    let mut memory = UnicornGuestMemory { uc: &mut other, run: Some(&other_state) };
    assert_eq!(memory.read_bytes(BUFFER as u32 + 0x10, 7), None);
    assert_eq!(memory.write_u32(BUFFER as u32, 1), None);
}

/// #416: a call that gives the process's lock up in the middle (a
/// wait, a sleep, slow work) lets the other threads unmap memory
/// meanwhile, and nobody stops this CPU for it: it is not running
/// guest code then. Back in guest code with its old mappings it read
/// what the address held before it was freed and given out again, and
/// 32-bit Firefox's main thread went on with a pointer to nowhere
/// (access violation reading 0x48400000). Leaving the call
/// (`HookEntry`'s drop) applies the changes first.
#[test]
fn a_cpu_leaving_a_call_does_not_run_on_with_memory_freed_meanwhile() {
    const CODE: u64 = 0x0040_0000;
    const BUFFER: u64 = 0x4840_0000;
    let process = ProcessShared::new(true);
    let lock = process.lock.clone();
    let mut main = thread_cpu(false).unwrap();
    let mut other = thread_cpu(false).unwrap();
    let main_state = Rc::new(RefCell::new(RunState::new(process.clone())));
    let other_state = RefCell::new(RunState::new(process.clone()));
    let cursor = process.space.attach(&mut main);
    main_state.borrow_mut().cursor = Some(cursor);
    other_state.borrow_mut().cursor = Some(process.space.attach(&mut other));
    let flags = main_state.borrow().flags.clone();
    process.space.register(cursor, main.get_handle() as usize, flags);
    // The call (nop, hooked), then the program reads the buffer twice:
    // mov eax, [BUFFER]; mov ebx, [BUFFER + 4]
    map_in(&mut main, &main_state, CODE, 0x1000).unwrap();
    map_in(&mut main, &main_state, BUFFER, 0x1000).unwrap();
    let code = [0x90, 0xA1, 0x00, 0x00, 0x40, 0x48, 0x8B, 0x1D, 0x04, 0x00, 0x40, 0x48];
    main.mem_write(CODE, &code).unwrap();
    main.mem_write(BUFFER, &[0x11; 8]).unwrap();
    let hook_state = main_state.clone();
    main.add_code_hook(CODE, CODE, move |uc, _, _| {
        let _entry = HookEntry::new(uc, &hook_state, &lock);
        // The call waits without the lock; another thread frees the
        // buffer and gets the same address for memory of its own.
        let depth = lock.release_all();
        sync_space(&mut other, &other_state);
        assert!(unmap_in(&mut other, &other_state, BUFFER, 0x1000));
        map_in(&mut other, &other_state, BUFFER, 0x1000).unwrap();
        other.mem_write(BUFFER, &[0x22; 8]).unwrap();
        lock.reacquire(depth);
    })
    .unwrap();
    main.emu_start(CODE, CODE + code.len() as u64, 0, 0).unwrap();
    assert_eq!(main.reg_read(Reg::EAX).unwrap(), 0x2222_2222, "the program reads the memory there now, not the freed memory");
    assert_eq!(main.reg_read(Reg::EBX).unwrap(), 0x2222_2222);
}

/// #522: leaving a call catches up even when the hook's code still
/// has the CPU's run state borrowed (`behind` cannot look then, and
/// used to answer "not behind"): the program reads the memory there
/// now, not what the address held before another thread freed it.
#[test]
fn a_cpu_leaving_a_call_with_its_state_borrowed_still_catches_up() {
    const CODE: u64 = 0x0040_0000;
    const BUFFER: u64 = 0x4840_0000;
    let process = ProcessShared::new(true);
    let lock = process.lock.clone();
    let mut main = thread_cpu(false).unwrap();
    let mut other = thread_cpu(false).unwrap();
    let main_state = Rc::new(RefCell::new(RunState::new(process.clone())));
    let other_state = RefCell::new(RunState::new(process.clone()));
    let cursor = process.space.attach(&mut main);
    main_state.borrow_mut().cursor = Some(cursor);
    other_state.borrow_mut().cursor = Some(process.space.attach(&mut other));
    let flags = main_state.borrow().flags.clone();
    process.space.register(cursor, main.get_handle() as usize, flags);
    map_in(&mut main, &main_state, CODE, 0x1000).unwrap();
    map_in(&mut main, &main_state, BUFFER, 0x1000).unwrap();
    // nop (the call); mov eax, [BUFFER]
    let code = [0x90, 0xA1, 0x00, 0x00, 0x40, 0x48];
    main.mem_write(CODE, &code).unwrap();
    main.mem_write(BUFFER, &[0x11; 4]).unwrap();
    let hook_state = main_state.clone();
    main.add_code_hook(CODE, CODE, move |uc, _, _| {
        let entry = HookEntry::new(uc, &hook_state, &lock);
        let depth = lock.release_all();
        sync_space(&mut other, &other_state);
        assert!(unmap_in(&mut other, &other_state, BUFFER, 0x1000));
        map_in(&mut other, &other_state, BUFFER, 0x1000).unwrap();
        other.mem_write(BUFFER, &[0x22; 4]).unwrap();
        lock.reacquire(depth);
        let busy = hook_state.borrow_mut();
        assert!(!behind(&hook_state), "behind cannot tell while the state is borrowed");
        drop(entry);
        drop(busy);
    })
    .unwrap();
    main.emu_start(CODE, CODE + code.len() as u64, 0, 0).unwrap();
    assert_eq!(main.reg_read(Reg::EAX).unwrap(), 0x2222_2222, "the program reads the memory there now");
}
