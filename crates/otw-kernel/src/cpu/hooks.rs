//! The engine's hooks: thunks made system calls, memory faults, interrupts and stops.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::thunk::Width;

/// What a new CPU for a thread of the process needs.
pub(super) struct Recipe {
    pub(super) iat: super::iat::Iat,
    pub(super) syscalls: Rc<dyn SystemCalls>,
    pub(super) thunk_end: u32,
    /// A 64-bit process; a 32-bit one's is large address aware.
    pub(super) x64: bool,
    pub(super) large_address_aware: bool,
}

/// Install the hooks through which the system runs: calls through the
/// import thunks, faults, interrupts, and the debugging traces.
pub(super) fn install_hooks<'a>(
    uc: &mut Unicorn<'a, ()>,
    state: &Rc<RefCell<RunState<'a>>>,
    iat: &super::iat::Iat,
    syscalls: Rc<dyn SystemCalls>,
    thunk_end: u32,
) -> Result<(Rc<RefCell<VecDeque<String>>>, bool), RunError> {
    let thunk_lock = state.borrow().process.lock.clone();
    let thunk_state = state.clone();
    let thunk_iat = iat.clone();
    let thunk_calls = syscalls.clone();
    {
        // `syscall` (NTDLL's stubs, and a sandbox's copies of them): on to
        // the thunk of the function its service number names, with RCX
        // back from R10, as though the stub had called it. The helper adds
        // the instruction's length to RIP after the hook.
        let service_state = state.clone();
        let service_lock = state.borrow().process.lock.clone();
        uc.add_insn_sys_hook(unicorn_engine::X86Insn::SYSCALL, 1, 0, move |uc| {
            let service = uc.reg_read(unicorn_engine::RegisterX86::RAX).unwrap_or(u64::MAX) as u32;
            let thunk = {
                std::blocks::note();
                let _entry = HookEntry::new(uc, &service_state, &service_lock);
                syscalls.service_thunk(service)
            };
            match thunk {
                Some(thunk) => {
                    // (Under the trap flag the engine reports a step at the
                    // thunk now: no step of the program's, #2301.)
                    if let Ok(mut state) = service_state.try_borrow_mut() {
                        state.service_at = (thunk, state.api_calls);
                    }
                    let r10 = uc.reg_read(unicorn_engine::RegisterX86::R10).unwrap_or(0);
                    let _ = uc.reg_write(unicorn_engine::RegisterX86::RCX, r10);
                    let _ = uc.reg_write(unicorn_engine::RegisterX86::RIP, thunk.wrapping_sub(2));
                }
                None => {
                    // STATUS_INVALID_SYSTEM_SERVICE, as Windows answers.
                    let _ = uc.reg_write(unicorn_engine::RegisterX86::RAX, 0xC000_001C);
                }
            }
        })
        .map_err(|error| RunError::Unicorn("installing the syscall hook", error))?;
    }
    // OTW_TRACE_API=1 traces every call; a comma-separated list of names
    // traces only those functions.
    let trace_filter: Option<Vec<String>> = std::env::var("OTW_TRACE_API")
        .ok()
        .filter(|v| v != "1")
        .map(|v| v.split(',').map(|n| n.trim().to_string()).collect());
    let trace_api = std::env::var_os("OTW_TRACE_API").is_some();
    // OTW_STACK_AT=Name,...: a rough backtrace at each call of those.
    let stack_at = std::env::var("OTW_STACK_AT").ok();
    let trace_results = std::env::var_os("OTW_TRACE_RESULTS").is_some();
    let trace_code = std::env::var_os("OTW_TRACE_CODE").is_some();
    let code_trace = Rc::new(RefCell::new(VecDeque::<String>::new()));
    // OTW_TRACE_PC=addr,addr,...: show the registers whenever those
    // instructions run (a debugging breakpoint that does not stop).
    if let Ok(list) = std::env::var("OTW_TRACE_PC") {
        let trace_state = state.clone();
        for address in list.split(',').filter_map(|a| u64::from_str_radix(a.trim().trim_start_matches("0x"), 16).ok()) {
            let trace_state = trace_state.clone();
            let _ = uc.add_code_hook(address, address, move |uc, at, _| {
                let read = |r| uc.reg_read(r).unwrap_or(0);
                let thread = trace_state.borrow().running.last().copied().unwrap_or(0);
                let mut ret = [0u8; 8];
                let _ = uc.mem_read(read(Reg::RSP), &mut ret);
                eprintln!(
                    "[pc] {at:#x} thread {thread} rcx={:#x} rdx={:#x} r8={:#x} r9={:#x} rsp={:#x} ret={:#x}",
                    read(Reg::RCX), read(Reg::RDX), read(Reg::R8), read(Reg::R9), read(Reg::RSP), u64::from_le_bytes(ret)
                );
            });
        }
    }
    if trace_code {
        let trace = code_trace.clone();
        uc.add_code_hook(
            0,
            u32::MAX as u64,
            move |uc, address, size| {
                let registers = [
                    Reg::EAX,
                    Reg::EBX,
                    Reg::ECX,
                    Reg::EDX,
                    Reg::ESI,
                    Reg::EDI,
                    Reg::EBP,
                    Reg::ESP,
                ];
                let mut values = [0u64; 8];
                for (slot, register) in registers.iter().enumerate() {
                    values[slot] = uc.reg_read(*register).unwrap_or(0);
                }
                let bytes = uc
                    .mem_read_as_vec(address, size as usize)
                    .ok()
                    .map(|bytes| {
                        bytes
                            .iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                let mut trace = trace.borrow_mut();
                // A repeated string instruction keeps one line.
                let prefix = format!("eip={address:#010x} ");
                if trace.back().is_some_and(|last| last.starts_with(&prefix)) {
                    trace.pop_back();
                }
                if trace.len() >= 4096 {
                    trace.pop_front();
                }
                trace.push_back(format!(
                    "eip={address:#010x} bytes={bytes:<24} eax={:08x} ebx={:08x} ecx={:08x} edx={:08x} esi={:08x} edi={:08x} ebp={:08x} esp={:08x}",
                    values[0],
                    values[1],
                    values[2],
                    values[3],
                    values[4],
                    values[5],
                    values[6],
                    values[7],
                ));
            },
        )
        .map_err(|error| RunError::Unicorn("installing instruction trace hook", error))?;
    }
    let mut last_pump = std::time::Instant::now();
    // Calls that need nothing of the process go without its lock (#2372).
    let lockless = super::lockless::enabled(&state.borrow().process, trace_api || trace_results || stack_at.is_some());
    let thunk_slots = (thunk_end.saturating_sub(THUNK_BASE) / iat::THUNK_STRIDE) as usize;
    let call = Width::of(state.borrow().x64, false).call();
    uc.add_code_hook(
        THUNK_BASE as u64,
        (thunk_end - 1) as u64,
        move |uc, address, _size| {
            // The thunk's `int 0x80` is the call (`address`, where it is
            // made again too: a detour of the function has run by then,
            // #2530); its prologue runs as it is.
            let offset = (address as u32).wrapping_sub(THUNK_BASE);
            if offset % iat::THUNK_STRIDE != call {
                return;
            }
            let Some(entry) = thunk_iat.entry_for_thunk(address as u32 - call) else {
                return;
            };
            let thunk_index = (offset / iat::THUNK_STRIDE) as usize;
            if lockless && super::lockless::answered(uc, &thunk_state, thunk_index, || last_pump.elapsed() >= std::time::Duration::from_millis(30)) {
                return;
            }
            std::blocks::note();
            let _entry = HookEntry::new(uc, &thunk_state, &thunk_lock);
            // The process is ending (another thread ended it).
            {
                let process = thunk_state.borrow().process.clone();
                let worker = thunk_state.borrow().worker;
                if worker && process.ending.load(Ordering::SeqCst) {
                    let _ = uc.emu_stop();
                    return;
                }
                let request = *process.exit_request.lock().unwrap_or_else(|p| p.into_inner());
                if let (false, Some(code)) = (worker, request) {
                    thunk_state.borrow_mut().exit_code = Some(code);
                    let _ = uc.emu_stop();
                    return;
                }
            }
            // TerminateThread on this thread (#582): it ends here, before
            // the call.
            if end_terminated(uc, &thunk_state) {
                return;
            }
            // A program busy for a while (an installer extracting files on a
            // worker thread, a long wait on other threads) still lets the
            // host window redraw and take input every few frames.
            if last_pump.elapsed() >= std::time::Duration::from_millis(30) {
                last_pump = std::time::Instant::now();
                let pump = thunk_state.borrow_mut().pump.take();
                if let Some(mut pump) = pump {
                    pump(false);
                    thunk_state.borrow_mut().pump = Some(pump);
                }
            }
            // The stack pointer and the return address whole in a 64-bit
            // program: its stack may be above 4 GiB (the MSYS2 runtime
            // moves its first thread to one at 0x6_0000_0000 and up), and
            // its code too (#2059). ESP and a dword in a 32-bit one.
            let x64 = thunk_state.borrow().x64;
            let sp = match uc.reg_read(if x64 { Reg::RSP } else { Reg::ESP }) {
                Ok(value) => api_stack_pointer(value, x64),
                Err(error) => {
                    abort(&thunk_state, uc, format!("could not read the stack pointer: {error:?}"));
                    return;
                }
            };
            let return_address = match read_stack_word(uc, sp, x64) {
                Ok(value) => value,
                Err(error) => {
                    abort(
                        &thunk_state,
                        uc,
                        format!("could not read return address at {sp:#010x}: {error:?}"),
                    );
                    return;
                }
            };

            // A thread that has left a callback without returning from it
            // (#459): the levels it left end first, and the call is made
            // again where the thread is.
            if leave_left_levels(uc, &thunk_state, address, sp) {
                return;
            }
            let kernel_entry = entry.dll == KERNEL_DLL;
            if kernel_entry && entry.name.as_str() == Some(THREAD_RETURN) {
                // A thread's start routine returned: the thread ends.
                let code = uc.reg_read(Reg::EAX).unwrap_or(0) as u32;
                if thread_returned(uc, &thunk_state, code) {
                    let _ = uc.emu_stop();
                    return;
                }
                let mut state = thunk_state.borrow_mut();
                if state.running.len() > 1 || state.worker {
                    state.thread_signal = Some(ThreadSignal::Exit(code));
                    drop(state);
                    let _ = uc.reg_write(Reg::EIP, THREAD_STOP as u64);
                } else {
                    // The first thread: the process goes on while it has
                    // others (#594).
                    drop(state);
                    let code = first_thread_ends(uc, &thunk_state, code);
                    end_process(&thunk_state, code);
                    let _ = uc.emu_stop();
                }
                return;
            }
            let arg_count = if kernel_entry {
                Some(2)
            } else {
                // Asked by name once, then kept (`arg_counts`, #2860).
                let process = thunk_state.borrow().process.clone();
                process.arg_counts.of(thunk_index, thunk_slots, || {
                    if x64 {
                        thunk_calls.arg_count64(&entry.dll, &entry.name)
                    } else {
                        thunk_calls.arg_count(&entry.dll, &entry.name)
                    }
                })
            };
            let Some(arg_count) = arg_count else {
                thunk_calls.missing_called(&entry.dll, &entry.name, return_address);
                // A 64-bit program may go on past a function OTW lacks when
                // the subsystem stubs it (OTW_STUB_MISSING: `win32::stubs`,
                // which records it and chooses what it returns).
                let stubbed = if x64 {
                    let mut memory = UnicornGuestMemory { uc, run: Some(&thunk_state) };
                    thunk_calls.missing(&mut memory, &entry.dll, &entry.name)
                } else {
                    None
                };
                if let Some(value) = stubbed {
                    let _ = uc.reg_write(Reg::RAX, value);
                    let _ = uc.reg_write(Reg::RSP, sp.wrapping_add(8));
                    let _ = uc.reg_write(Reg::RIP, return_address);
                    return;
                }
                abort(
                    &thunk_state,
                    uc,
                    format!(
                        "unimplemented import {}",
                        thunk_calls.describe(&entry.dll, &entry.name)
                    ),
                );
                return;
            };
            if lockless {
                // (What the import is, for its next calls: with the lock.)
                thunk_state.borrow().process.lockless.learn(thunk_index, thunk_slots, &*thunk_calls, entry);
            }

            // x64: the first four arguments in RCX, RDX, R8 and R9, the rest
            // on the stack above the return address and the 32-byte home
            // area. 32-bit: all on the stack.
            let mut wide_args: Vec<u64> = Vec::with_capacity(arg_count);
            for index in 0..arg_count {
                let value = if x64 && index < 4 {
                    let register = [Reg::RCX, Reg::RDX, Reg::R8, Reg::R9][index];
                    uc.reg_read(register).map_err(|error| (sp, error))
                } else {
                    let arg_va = stack_arg_address(sp, x64, index);
                    read_stack_word(uc, arg_va, x64).map_err(|error| (arg_va, error))
                };
                match value {
                    Ok(value) => wide_args.push(value),
                    Err((arg_va, error)) => {
                        abort(
                            &thunk_state,
                            uc,
                            format!("could not read argument {index} at {arg_va:#010x}: {error:?}"),
                        );
                        return;
                    }
                }
            }
            let args: Vec<u32> = wide_args.iter().map(|&value| value as u32).collect();

            if stack_at.as_deref().is_some_and(|names| names.split(',').any(|n| thunk_calls.describe(&entry.dll, &entry.name).ends_with(&format!("!{n}")))) {
                eprintln!("[stack] {}: {}", thunk_calls.describe(&entry.dll, &entry.name), stack_returns(uc));
            }
            let traced = trace_api
                && trace_filter.as_ref().is_none_or(|names| {
                    let described = thunk_calls.describe(&entry.dll, &entry.name);
                    let name = described.rsplit('!').next().unwrap_or("");
                    names.iter().any(|n| name == n)
                });
            if traced {
                let thread = { let s = thunk_state.borrow(); s.running.last().copied().unwrap_or_else(|| s.process.first_thread()) };
                eprintln!(
                    "api {} esp={sp:#010x} ret={return_address:#010x} args={:08x?} t={thread}",
                    thunk_calls.describe(&entry.dll, &entry.name),
                    wide_args
                );
            }

            if thunk_state.borrow().process.dump_due.swap(false, Ordering::SeqCst) {
                let s = thunk_state.borrow();
                eprintln!(
                    "[stall] cpu at {}: running {:?} levels {:x?} callback_depth {} off-cpu {:?} stack {}",
                    thunk_calls.describe(&entry.dll, &entry.name),
                    s.running,
                    s.levels,
                    s.callback_depth,
                    s.threads.iter().map(|t| t.id).collect::<Vec<_>>(),
                    stack_returns(uc)
                );
            }
            // OTW_LAST_CALLS: the call goes on this thread's list.
            let recorded = {
                let state = thunk_state.borrow();
                let mut recent = state.process.recent.lock().unwrap_or_else(|p| p.into_inner());
                recent.as_mut().map(|recent| {
                    let thread = state.running.last().copied().unwrap_or_else(|| state.process.first_thread());
                    let shown = &wide_args[..wide_args.len().min(4)];
                    let what = format!("{}({shown:x?}) from {return_address:#x}", thunk_calls.describe(&entry.dll, &entry.name));
                    (thread, recent.begin(thread, what))
                })
            };
            // (And what the process's lock is held for.)
            let stats_started = api_stats::begin().map(|begun| {
                let name = thunk_calls.describe(&entry.dll, &entry.name);
                thunk_lock.note_doing(api_stats::tag(&name));
                (begun, name)
            });
            // A block this call cannot have ends only a nested process (#366).
            let _serving = super::contain::host::serving(thunk_calls.process_id(), &thunk_lock, &entry.dll, &entry.name);
            if super::contain::host::test_no_memory(&entry.name) {
                let _state = thunk_state.borrow_mut();
                super::contain::host::ask_too_much();
            }
            if super::contain::host::test_panic(&entry.name) {
                // A bug in the call's code (#365), the process's state borrowed.
                let _state = thunk_state.borrow_mut();
                super::contain::panic_on_purpose();
            }
            // The subsystem's `caller` is the return address's low half, as
            // the bare-metal runner gives it; the call returns to it whole.
            let caller = return_address as u32;
            let outcome = {
                let mut memory = UnicornGuestMemory {
                    uc,
                    run: Some(&thunk_state),
                };
                if kernel_entry && x64 {
                    // The 64-bit exception dispatcher is the subsystem's
                    // (it unwinds through the modules' function tables).
                    let call_args = super::syscall::Args::new(wide_args.clone(), true);
                    let name = super::pe::ImportName::ByName("OTW_DispatchException64".into());
                    thunk_calls.call(&mut memory, "KERNEL32.dll", &name, &call_args, caller)
                } else if kernel_entry {
                    // The exception dispatcher: (record, context) on the stack.
                    let (record, context) = (args[0], args[1]);
                    Some(super::eh::dispatcher_reporting(&mut memory, record, context, &thunk_calls.exception_handlers(), &mut |memory| {
                        thunk_calls.unhandled_exception(memory, record as u64, context as u64)
                    }))
                } else {
                    // What the import's earlier calls found is kept
                    // (`routes`, #2888).
                    let process = thunk_state.borrow().process.clone();
                    let call_args = super::syscall::Args::new(wide_args.clone(), x64).routed(process.routes.of(thunk_index, thunk_slots));
                    let outcome = thunk_calls.call(&mut memory, &entry.dll, &entry.name, &call_args, caller);
                    process.routes.keep(thunk_index, call_args.route());
                    outcome
                }
            };
            if let Some((started, name)) = stats_started {
                api_stats::record(&name, started, Some(&thunk_lock));
            }
            if let Some((thread, number)) = recorded {
                let state = thunk_state.borrow();
                let ended = match (&outcome, state.thread_signal) {
                    (_, Some(ThreadSignal::Suspend)) => super::recent::Ended::OffCpu,
                    (Some(outcome), _) => super::recent::Ended::Returned(outcome.wide.unwrap_or(outcome.value as u64)),
                    (None, _) => super::recent::Ended::Running,
                };
                let mut recent = state.process.recent.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(recent) = recent.as_mut() {
                    recent.end(thread, number, ended);
                }
            }
            // Execute breakpoints the call set (SetThreadContext, #1106).
            super::hwbreak::sync(uc, &thunk_state);
            // A nested guest callback may have exited the process or faulted.
            {
                let state = thunk_state.borrow();
                if state.exit_code.is_some() || state.error.is_some() {
                    drop(state);
                    let _ = uc.emu_stop();
                    return;
                }
            }
            // TerminateThread on this thread while it was in the call (a
            // wait it was in ended for it, #582): it ends as the call
            // returns.
            let signalled = thunk_state.borrow().thread_signal.is_some();
            if !signalled && end_terminated(uc, &thunk_state) {
                return;
            }
            // The thread comes off the CPU: stop its run here (to make the
            // same call again when it next runs, or for good).
            {
                let state = thunk_state.borrow();
                if let Some(signal) = state.thread_signal {
                    drop(state);
                    if matches!(signal, ThreadSignal::Suspend) {
                        thunk_state.borrow_mut().yield_eip = address as u32;
                    }
                    let _ = uc.reg_write(Reg::EIP, THREAD_STOP as u64);
                    return;
                }
            }
            // A message wait yielded the CPU to other programs: stop here
            // and run the same API call again when resumed.
            {
                let mut state = thunk_state.borrow_mut();
                if state.yielding {
                    state.yielding = false;
                    state.yielded = true;
                    state.yield_eip = address as u32;
                    drop(state);
                    // emu_stop is ignored after an EIP write; reaching the
                    // run's end address stops it instead.
                    let _ = uc.reg_write(Reg::EIP, YIELD_ADDRESS as u64);
                    return;
                }
            }
            // Exception handling found a handler: continue there if its
            // frame is on this level's stack, otherwise leave this level.
            {
                let mut state = thunk_state.borrow_mut();
                if let Some(resume) = state.resume {
                    if std::env::var_os("OTW_TRACE_EH").is_some() {
                        eprintln!(
                            "[eh] cpu: resume esp={:#x} at {} levels={:x?} -> {}",
                            resume_sp(&state, &resume),
                            entry.name.display(),
                            state.levels,
                            if resume_belongs_here(&state, &resume) {
                                "apply"
                            } else {
                                "unwind"
                            }
                        );
                    }
                    if resume_belongs_here(&state, &resume) {
                        state.resume = None;
                        state.api_calls += 1;
                        drop(state);
                        if let Err(error) = apply_resume_full(uc, &thunk_state, &resume) {
                            abort(
                                &thunk_state,
                                uc,
                                format!("could not resume after exception: {error:?}"),
                            );
                        }
                    } else {
                        // Finish just this callback level: every nested
                        // emulation runs until the sentinel, whereas
                        // emu_stop would also stop the outer levels.
                        drop(state);
                        let _ = uc.reg_write(Reg::EIP, SENTINEL_BASE as u64);
                    }
                    return;
                }
            }
            let Some(outcome) = outcome else {
                abort(
                    &thunk_state,
                    uc,
                    format!(
                        "API dispatch failed for {}!{}",
                        entry.dll,
                        entry.name.display()
                    ),
                );
                return;
            };
            if trace_results && (traced || !trace_api) {
                eprintln!(
                    "ret {} = {:#x} (ebx={:x} esi={:x} edi={:x} ebp={:x})",
                    thunk_calls.describe(&entry.dll, &entry.name),
                    outcome.value,
                    uc.reg_read(Reg::EBX).unwrap_or(0),
                    uc.reg_read(Reg::ESI).unwrap_or(0),
                    uc.reg_read(Reg::EDI).unwrap_or(0),
                    uc.reg_read(Reg::EBP).unwrap_or(0)
                );
            }

            if let Some(exit_code) = outcome.exit_code {
                if let Err(error) = uc.reg_write(if x64 { Reg::RAX } else { Reg::EAX }, outcome.value as u64) {
                    abort(&thunk_state, uc, format!("could not write EAX: {error:?}"));
                    return;
                }
                thunk_state.borrow_mut().api_calls += 1;
                end_process(&thunk_state, exit_code);
                let _ = uc.emu_stop();
                return;
            }

            // stdcall pops the arguments; in x64 the caller does.
            let register_writes = if x64 {
                let value = outcome.wide.unwrap_or_else(|| super::syscall::widen(outcome.value));
                // (Read again: the call may have changed it.)
                let return_address = read_stack_word(uc, sp, true).unwrap_or(0);
                uc.reg_write(Reg::RAX, value)
                    .and_then(|()| uc.reg_write(Reg::RSP, sp.wrapping_add(8)))
                    .and_then(|()| uc.reg_write(Reg::RIP, return_address))
            } else {
                let restored_esp = (sp as u32).wrapping_add(4 + outcome.arg_count as u32 * 4);
                // A 64-bit result comes back in EDX:EAX.
                let high = outcome.wide.map_or(Ok(()), |wide| uc.reg_write(Reg::EDX, wide >> 32));
                high.and_then(|()| uc.reg_write(Reg::EAX, outcome.value as u64))
                    .and_then(|()| uc.reg_write(Reg::ESP, restored_esp as u64))
                    .and_then(|()| uc.reg_write(Reg::EIP, return_address))
            };
            if let Err(error) = register_writes {
                abort(
                    &thunk_state,
                    uc,
                    format!("could not restore guest registers: {error:?}"),
                );
                return;
            }

            let stepping = {
                let mut state = thunk_state.borrow_mut();
                state.api_calls += 1;
                std::mem::take(&mut state.stepping)
            };
            // SuspendThread on this thread while it was in the call (#642):
            // it stops as the call returns to its code (TerminateThread
            // meanwhile ends it there).
            if hold_if_suspended(uc, &thunk_state) && end_terminated(uc, &thunk_state) {
                return;
            }
            if stepping {
                super::debug_trap::call_done(uc, &thunk_state);
            }
        },
    )
    .map_err(|error| RunError::Unicorn("installing IAT hook", error))?;

    // KERNEL32's private registry/environment helpers enter protected-mode VxD
    // services through a far call through bffbc004. There is no real VMM in the
    // guest, so supply the small set of results those helpers need. The far
    // call is skipped; its net stack effect is zero because the VxD returns to
    // the following instruction.
    for &gate in &VXD_GATES {
        uc.add_code_hook(gate as u64, gate as u64, move |uc, address, size| {
            let service = uc.reg_read(Reg::EAX).unwrap_or(0) as u32;
            // (Win95's KERNEL32: a 32-bit program's only.)
            let esp = uc.reg_read(Reg::ESP).unwrap_or(0) as u32; // guard: 32-bit
            let mut result = 0u32;

            if gate == 0xbff7_13db {
                // This wrapper's `pop [esp]` replaced the service number with
                // the original return address and consumed one stack slot.
                // Returning directly here avoids the wrapper's later lookups
                // into the real VMM's VM database, which the VM does not have.
                if service == 0x0001_0011 {
                    // VMM registry open: bff82d64 passes the output handle
                    // pointer as the third argument after the shuffle.
                    if let Ok(handle_ptr) = read_guest_u32(uc, esp.wrapping_add(12)) { // guard: 32-bit
                        let _ = uc.mem_write(handle_ptr as u64, &1u32.to_le_bytes());
                    }
                } else if service == 0x0001_001a {
                    // VMM registry query: report "value not present".
                    result = 1;
                }
                if let Ok(return_address) = read_guest_u32(uc, esp) { // guard: 32-bit
                    let _ = uc.reg_write(Reg::EAX, result as u64);
                    let _ = uc.reg_write(Reg::ESP, esp.wrapping_add(4) as u64);
                    let _ = uc.reg_write(Reg::EIP, return_address as u64);
                    return;
                }
            } else if service == 0x0001_001a {
                result = 1;
            }

            let _ = uc.reg_write(Reg::EAX, result as u64);
            let _ = uc.reg_write(Reg::EIP, address + size as u64);
        })
        .map_err(|error| RunError::Unicorn("installing VxD gate hook", error))?;
    }

    let invalid_state = state.clone();
    let invalid_lock = state.borrow().process.lock.clone();
    let invalid_trace = code_trace.clone();
    // Debugging: OTW_WATCH=address reports every write to that dword.
    if let Some(watch) = std::env::var("OTW_WATCH")
        .ok()
        .and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok())
    {
        uc.add_mem_hook(HookType::MEM_WRITE, watch as u64, watch as u64 + 3, move |uc, _, address, size, value| {
            let eip = uc.reg_read(Reg::EIP).unwrap_or(0);
            eprintln!("[watch] write {value:#x} ({size} bytes) at {address:#x} from eip={eip:#x}");
            true
        })
        .map_err(|error| RunError::Unicorn("installing the write watch", error))?;
    }
    uc.add_mem_hook(
        HookType::MEM_READ_UNMAPPED
            | HookType::MEM_WRITE_UNMAPPED
            | HookType::MEM_FETCH_UNMAPPED
            | HookType::MEM_READ_PROT
            | HookType::MEM_WRITE_PROT
            | HookType::MEM_FETCH_PROT,
        0,
        u64::MAX,
        move |uc, access, address, size, _value| {
            std::blocks::note();
            let _entry = HookEntry::new(uc, &invalid_state, &invalid_lock);
            // Memory another thread mapped, not yet here: now mapped, go on.
            let space = invalid_state.borrow().process.space.clone();
            if matches!(access, MemType::READ_UNMAPPED | MemType::WRITE_UNMAPPED | MemType::FETCH_UNMAPPED) && space.contains(address) {
                // Unless the engine does not map it (#2416): logged.
                space.engine_maps(uc, invalid_state.borrow().cursor, address);
                return true;
            }

            if trace_code {
                eprintln!("last instructions before invalid memory access {access:?} at {address:#010x}, size {size}:");
                for line in invalid_trace.borrow().iter() {
                    eprintln!("{line}");
                }
            }
            // Stop this emulation level with an error; `emulate` raises
            // the fault in the guest as an access violation.
            // Read 0, write 1, execute 8 (DEP).
            let kind = match access {
                MemType::WRITE_UNMAPPED | MemType::WRITE_PROT => 1,
                // An instruction fetch: execute, as the CPU's page fault
                // reports it with no-execute on (bare metal; Windows).
                MemType::FETCH_PROT | MemType::FETCH_UNMAPPED => 8,
                _ => 0,
            };
            let pc = fault_pc(uc);
            invalid_state.borrow_mut().fault = Some(Fault {
                code: crate::eh::STATUS_ACCESS_VIOLATION,
                pc,
                address: pc,
                params: [kind, address],
                param_count: 2,
            });
            false
        },
    )
    .map_err(|error| RunError::Unicorn("installing memory-fault hook", error))?;

    // An instruction the engine calls invalid: F1's single step (#2347) and
    // `ud2` (`ud1`, `ud0`, #2617) are raised; any other ends the run.
    let (unknown_state, unknown_lock) = (state.clone(), state.borrow().process.lock.clone());
    uc.add_insn_invalid_hook(move |uc| super::debug_trap::raised(uc, &unknown_state, &unknown_lock))
        .map_err(|error| RunError::Unicorn("installing the invalid instruction hook", error))?;

    // CPU exceptions and software interrupts, raised in the guest as
    // Windows raises them (`debug_trap::interrupted`); an exception the
    // engine has and OTW does not is a fatal VM error.
    let intr_state = state.clone();
    let intr_lock = state.borrow().process.lock.clone();
    uc.add_intr_hook(move |uc, intno| {
        std::blocks::note();
        let _entry = HookEntry::new(uc, &intr_state, &intr_lock);
        let pc = fault_pc(uc);
        if super::debug_trap::interrupted(uc, &intr_state, intno) {
            return;
        }
        if intno == crate::eh::FAST_FAIL_VECTOR as u32 && intr_state.borrow().error.is_none() {
            // `__fastfail(code)` (#436): the process ends at once with
            // STATUS_STACK_BUFFER_OVERRUN, no handler asked. The exit code
            // ends it as ExitProcess does, its other threads included.
            let x64 = intr_state.borrow().x64;
            let code = uc.reg_read(if x64 { Reg::RCX } else { Reg::ECX }).unwrap_or(0);
            let at = program_counter(uc, x64).wrapping_sub(2);
            eprintln!("[process] {}", crate::eh::fast_fail_message(code, at));
            intr_state.borrow_mut().exit_code.get_or_insert(crate::eh::STATUS_STACK_BUFFER_OVERRUN);
            let _ = uc.emu_stop();
            return;
        }
        if intr_state.borrow().error.is_none() {
            if std::env::var_os("OTW_TRACE_FAULTS").is_some() {
                // Where it came from: the stack's words that look like
                // return addresses into mapped code.
                let returns = stack_returns(uc);
                eprintln!("[eh] int {intno} at {pc:#x} ({}), stack: {}", std::thread::current().name().unwrap_or("main"), returns);
                // The registers (a failed CHECK's values are in them, #1983).
                if intr_state.borrow().x64 {
                    let all = [
                        ("rax", Reg::RAX), ("rbx", Reg::RBX), ("rcx", Reg::RCX), ("rdx", Reg::RDX), ("rsi", Reg::RSI), ("rdi", Reg::RDI),
                        ("rbp", Reg::RBP), ("rsp", Reg::RSP), ("r8", Reg::R8), ("r9", Reg::R9), ("r10", Reg::R10), ("r11", Reg::R11),
                        ("r12", Reg::R12), ("r13", Reg::R13), ("r14", Reg::R14), ("r15", Reg::R15),
                    ];
                    let text: Vec<String> = all.iter().map(|(name, reg)| format!("{name}={:#x}", uc.reg_read(*reg).unwrap_or(0))).collect();
                    eprintln!("[eh]   {}", text.join(" "));
                }
                // A crash reason a register may point at (text).
                let registers = if intr_state.borrow().x64 { [Reg::R8, Reg::RAX, Reg::RCX, Reg::RDX] } else { [Reg::EAX, Reg::ECX, Reg::EDX, Reg::ESI] };
                for reg in registers {
                    let at = uc.reg_read(reg).unwrap_or(0);
                    let mut text = vec![0u8; 300];
                    if at == 0 || uc.mem_read(at, &mut text).is_err() {
                        continue;
                    }
                    let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
                    if end >= 8 && text[..end].iter().all(|&b| (0x20..0x7F).contains(&b) || b == b'\n') {
                        eprintln!("[eh]   {reg:?} -> {:?}", String::from_utf8_lossy(&text[..end]));
                    }
                }
            }
            abort(
                &intr_state,
                uc,
                format!("unhandled CPU interrupt {intno} at {pc:#010x}"),
            );
        } else {
            let _ = uc.emu_stop();
        }
    })
    .map_err(|error| RunError::Unicorn("installing interrupt hook", error))?;
    // OTW_X86EMU: a CPU interprets its code (#1323; a 64-bit one's in
    // long mode, #1338); Unicorn runs the instructions hooked above.
    if super::interpret::wanted() {
        let mut hooked = vec![(THUNK_BASE as u64, thunk_end as u64)];
        hooked.extend(VXD_GATES.iter().map(|&gate| (gate as u64, gate as u64 + 1)));
        let slice = if state.borrow().process.parallel { 0 } else { super::host_stack::insn_slice() };
        state.borrow_mut().interpreter = Some(Rc::new(super::interpret::Interpreter::new(hooked, slice)));
    }
    Ok((code_trace, trace_code))
}
