//! The ARM64 engine's hooks: thunks made system calls, memory faults, interrupts and stops.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

fn dispatch_thunk<'a>(
    uc: &mut Unicorn<'_, ()>,
    thunk_state: &Rc<RefCell<RunState<'a>>>,
    thunk_iat: &super::iat::Iat,
    thunk_calls: &Rc<dyn SystemCalls>,
    // The thunk's `svc #0`: where the call is made again, too (#2530).
    svc_at: u32,
    last_pump: &mut std::time::Instant,
    trace_api: bool,
    trace_filter: &Option<Vec<String>>,
    trace_results: bool,
) {
    let Some(entry) = thunk_iat.entry_for_thunk(crate::thunk::Width::Arm64.thunk_of(u64::from(svc_at)) as u32) else {
        abort(thunk_state, uc, format!("unknown ARM64 IAT thunk's call {svc_at:#010x}"));
        return;
    };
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
    // TerminateThread on this thread (#582): it ends here, before the call.
    if end_terminated(uc, thunk_state) {
        return;
    }
    if last_pump.elapsed() >= std::time::Duration::from_millis(30) {
        *last_pump = std::time::Instant::now();
        let pump = thunk_state.borrow_mut().pump.take();
        if let Some(mut pump) = pump {
            pump(false);
            thunk_state.borrow_mut().pump = Some(pump);
        }
    }
    let sp = match uc.reg_read(Reg::SP) {
        Ok(value) => value,
        Err(error) => {
            abort(thunk_state, uc, format!("could not read SP: {error:?}"));
            return;
        }
    };
    let return_address = match uc.reg_read(Reg::X30) {
        Ok(value) => value,
        Err(error) => {
            abort(thunk_state, uc, format!("could not read X30 (LR): {error:?}"));
            return;
        }
    };

    // A thread that has left a callback without returning from it (#459):
    // the levels it left end first, and the call is made again where the
    // thread is.
    if leave_left_levels(uc, thunk_state, u64::from(svc_at), sp) {
        return;
    }
    let kernel_entry = entry.dll == KERNEL_DLL;
    if kernel_entry && entry.name.as_str() == Some(THREAD_RETURN) {
        let code = uc.reg_read(Reg::X0).unwrap_or(0) as u32;
        if thread_returned(uc, thunk_state, code) {
            let _ = uc.emu_stop();
            return;
        }
        let mut state = thunk_state.borrow_mut();
        if state.running.len() > 1 || state.worker {
            state.thread_signal = Some(ThreadSignal::Exit(code));
            drop(state);
            let _ = uc.reg_write(Reg::PC, THREAD_STOP as u64);
        } else {
            // The first thread: the process goes on while it has others
            // (#594).
            drop(state);
            let code = first_thread_ends(uc, thunk_state, code);
            end_process(thunk_state, code);
            let _ = uc.emu_stop();
        }
        return;
    }

    let arg_count = if kernel_entry {
        Some(2)
    } else {
        thunk_calls.arg_count64(&entry.dll, &entry.name)
    };
    let Some(arg_count) = arg_count else {
        let stubbed = {
            let mut memory = Arm64GuestMemory { uc, run: Some(thunk_state) };
            thunk_calls.missing(&mut memory, &entry.dll, &entry.name)
        };
        if let Some(value) = stubbed {
            let _ = uc.reg_write(Reg::X0, value);
            let _ = uc.reg_write(Reg::PC, return_address);
            return;
        }
        abort(
            thunk_state,
            uc,
            format!("unimplemented import {}", thunk_calls.describe(&entry.dll, &entry.name)),
        );
        return;
    };

    let mut wide_args: Vec<u64> = Vec::with_capacity(arg_count);
    for index in 0..arg_count {
        let value = if index < 8 {
            match uc.reg_read(X_REGS[index]) {
                Ok(v) => v,
                Err(error) => {
                    abort(thunk_state, uc, format!("could not read X{index}: {error:?}"));
                    return;
                }
            }
        } else {
            let arg_va = sp.wrapping_add(((index - 8) * 8) as u64);
            let mut bytes = [0u8; 8];
            uc.mem_read(arg_va, &mut bytes)
                .map(|()| u64::from_le_bytes(bytes))
                .unwrap_or(0)
        };
        wide_args.push(value);
    }

    let traced = trace_api
        && trace_filter.as_ref().is_none_or(|names| {
            let described = thunk_calls.describe(&entry.dll, &entry.name);
            let name = described.rsplit('!').next().unwrap_or("");
            names.iter().any(|n| name == n)
        });
    if traced {
        let thread = {
            let s = thunk_state.borrow();
            s.running.last().copied().unwrap_or_else(|| s.process.first_thread())
        };
        eprintln!(
            "api {} sp={sp:#010x} lr={return_address:#010x} args={wide_args:08x?} t={thread}",
            thunk_calls.describe(&entry.dll, &entry.name),
        );
    }

    // A block this call cannot have ends only a nested process (#366).
    let lock = thunk_state.borrow().process.lock.clone();
    let _serving = super::contain::host::serving(thunk_calls.process_id(), &lock, &entry.dll, &entry.name);
    if super::contain::host::test_no_memory(&entry.name) {
        let _state = thunk_state.borrow_mut();
        super::contain::host::ask_too_much();
    }
    if super::contain::host::test_panic(&entry.name) {
        // A bug in the call's code (#365), the process's state borrowed.
        let _state = thunk_state.borrow_mut();
        super::contain::panic_on_purpose();
    }
    let outcome = {
        let mut memory = Arm64GuestMemory { uc, run: Some(thunk_state) };
        let call_args = super::syscall::Args::new(wide_args, true);
        if kernel_entry {
            let name = super::pe::ImportName::ByName("OTW_DispatchException64".into());
            thunk_calls.call(&mut memory, "KERNEL32.dll", &name, &call_args, return_address as u32)
        } else {
            thunk_calls.call(&mut memory, &entry.dll, &entry.name, &call_args, return_address as u32)
        }
    };

    {
        let state = thunk_state.borrow();
        if state.exit_code.is_some() || state.error.is_some() {
            drop(state);
            let _ = uc.emu_stop();
            return;
        }
    }
    // TerminateThread on this thread while it was in the call (a wait it
    // was in ended for it, #582): it ends as the call returns.
    let signalled = thunk_state.borrow().thread_signal.is_some();
    if !signalled && end_terminated(uc, thunk_state) {
        return;
    }
    {
        let state = thunk_state.borrow();
        if let Some(signal) = state.thread_signal {
            drop(state);
            if matches!(signal, ThreadSignal::Suspend) {
                thunk_state.borrow_mut().yield_pc = svc_at;
            }
            let _ = uc.reg_write(Reg::PC, THREAD_STOP as u64);
            return;
        }
    }
    {
        let mut state = thunk_state.borrow_mut();
        if state.yielding {
            state.yielding = false;
            state.yielded = true;
            state.yield_pc = svc_at;
            drop(state);
            let _ = uc.reg_write(Reg::PC, YIELD_ADDRESS as u64);
            return;
        }
    }
    {
        let mut state = thunk_state.borrow_mut();
        if let Some(resume) = state.resume {
            if resume_belongs_here(&state, &resume) {
                state.resume = None;
                state.api_calls += 1;
                drop(state);
                if let Err(error) = apply_resume_full(uc, thunk_state, &resume) {
                    abort(thunk_state, uc, format!("could not resume after exception: {error:?}"));
                }
            } else {
                drop(state);
                let _ = uc.reg_write(Reg::PC, SENTINEL_BASE as u64);
            }
            return;
        }
    }

    let Some(outcome) = outcome else {
        abort(
            thunk_state,
            uc,
            format!("API dispatch failed for {}!{}", entry.dll, entry.name.display()),
        );
        return;
    };
    if trace_results && (traced || !trace_api) {
        eprintln!(
            "ret {} = {:#x}",
            thunk_calls.describe(&entry.dll, &entry.name),
            outcome.wide.unwrap_or(outcome.value as u64),
        );
    }

    if let Some(exit_code) = outcome.exit_code {
        let _ = uc.reg_write(Reg::X0, outcome.value as u64);
        thunk_state.borrow_mut().api_calls += 1;
        end_process(thunk_state, exit_code);
        let _ = uc.emu_stop();
        return;
    }

    let value = outcome.wide.unwrap_or_else(|| super::syscall::widen(outcome.value));
    if let Err(error) = uc.reg_write(Reg::X0, value).and_then(|()| uc.reg_write(Reg::PC, return_address)) {
        abort(thunk_state, uc, format!("could not restore ARM64 registers: {error:?}"));
        return;
    }
    thunk_state.borrow_mut().api_calls += 1;
    // SuspendThread on this thread while it was in the call (#642): it
    // stops as the call returns to its code.
    if hold_if_suspended(uc, thunk_state) {
        end_terminated(uc, thunk_state);
    }
}

pub(super) fn install_hooks<'a>(
    uc: &mut Unicorn<'a, ()>,
    state: &Rc<RefCell<RunState<'a>>>,
    iat: &super::iat::Iat,
    syscalls: Rc<dyn SystemCalls>,
    thunk_end: u32,
) -> Result<(Rc<RefCell<VecDeque<String>>>, bool), RunError> {
    let trace_filter: Option<Vec<String>> = std::env::var("OTW_TRACE_API")
        .ok()
        .filter(|v| v != "1")
        .map(|v| v.split(',').map(|n| n.trim().to_string()).collect());
    let trace_api = std::env::var_os("OTW_TRACE_API").is_some();
    let trace_results = std::env::var_os("OTW_TRACE_RESULTS").is_some();
    let trace_code = std::env::var_os("OTW_TRACE_CODE").is_some();
    let code_trace = Rc::new(RefCell::new(VecDeque::<String>::new()));

    if trace_code {
        let trace = code_trace.clone();
        uc.add_code_hook(0, u32::MAX as u64, move |uc, address, size| {
            let x0 = uc.reg_read(Reg::X0).unwrap_or(0);
            let x1 = uc.reg_read(Reg::X1).unwrap_or(0);
            let lr = uc.reg_read(Reg::X30).unwrap_or(0);
            let sp = uc.reg_read(Reg::SP).unwrap_or(0);
            let bytes = uc
                .mem_read_as_vec(address, size as usize)
                .ok()
                .map(|b| b.iter().map(|byte| format!("{byte:02x}")).collect::<Vec<_>>().join(" "))
                .unwrap_or_default();
            let mut trace = trace.borrow_mut();
            if trace.len() >= 4096 {
                trace.pop_front();
            }
            trace.push_back(format!(
                "pc={address:#010x} bytes={bytes:<12} x0={x0:#x} x1={x1:#x} lr={lr:#x} sp={sp:#x}"
            ));
        })
        .map_err(|error| RunError::Unicorn("installing ARM64 instruction trace hook", error))?;
    }

    let invalid_state = state.clone();
    let invalid_lock = state.borrow().process.lock.clone();
    let invalid_trace = code_trace.clone();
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
            let _entry = HookEntry::new(uc, &invalid_state, &invalid_lock);
            let space = invalid_state.borrow().process.space.clone();
            if matches!(access, MemType::READ_UNMAPPED | MemType::WRITE_UNMAPPED | MemType::FETCH_UNMAPPED)
                && space.contains(address)
            {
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
            let kind = match access {
                MemType::WRITE_UNMAPPED | MemType::WRITE_PROT => 1,
                MemType::FETCH_UNMAPPED | MemType::FETCH_PROT => 8,
                _ => 0,
            };
            let pc = uc.reg_read(Reg::PC).unwrap_or(0);
            invalid_state.borrow_mut().fault = Some(Fault {
                code: crate::eh::STATUS_ACCESS_VIOLATION,
                pc,
                params: [kind, address],
                param_count: 2,
            });
            false
        },
    )
    .map_err(|error| RunError::Unicorn("installing ARM64 memory-fault hook", error))?;

    let intr_state = state.clone();
    let intr_lock = state.borrow().process.lock.clone();
    let intr_iat = iat.clone();
    let intr_calls = syscalls;
    let mut last_pump = std::time::Instant::now();
    uc.add_intr_hook(move |uc, intno| {
        let _entry = HookEntry::new(uc, &intr_state, &intr_lock);
        let pc = uc.reg_read(Reg::PC).unwrap_or(0);
        match intno {
            // EXCP_SWI: AArch64 `svc #imm16` (Unicorn sets PC = svc_addr + 4).
            2 => {
                let svc_addr = pc.wrapping_sub(4);
                let insn = read_guest_u32(uc, svc_addr as u32).unwrap_or(0);
                if svc_addr == SENTINEL_BASE as u64
                    || svc_addr == YIELD_ADDRESS as u64
                    || svc_addr == THREAD_STOP as u64
                {
                    let _ = uc.emu_stop();
                    return;
                }
                if (insn & 0xFFE0_001F) == INSN_SVC_0 {
                    let imm16 = (insn >> 5) & 0xFFFF;
                    if imm16 == 1 {
                        let _ = uc.reg_write(Reg::X0, 0xC000_001C);
                        return;
                    }
                    if imm16 == 0 && (THUNK_BASE as u64..thunk_end as u64).contains(&svc_addr) {
                        dispatch_thunk(
                            uc,
                            &intr_state,
                            &intr_iat,
                            &intr_calls,
                            svc_addr as u32,
                            &mut last_pump,
                            trace_api,
                            &trace_filter,
                            trace_results,
                        );
                        return;
                    }
                    let service = if imm16 == 0 {
                        uc.reg_read(Reg::X8).unwrap_or(u64::MAX) as u32
                    } else {
                        imm16
                    };
                    match intr_calls.service_thunk(service) {
                        Some(thunk) => {
                            let _ = uc.reg_write(Reg::PC, thunk);
                        }
                        None => {
                            let _ = uc.reg_write(Reg::X0, 0xC000_001C);
                        }
                    }
                    return;
                }
            }
            // EXCP_BKPT: AArch64 `brk #imm16` (Unicorn keeps PC = brk_addr).
            7 => {
                let insn = read_guest_u32(uc, pc as u32).unwrap_or(0);
                let imm16 = (insn >> 5) & 0xFFFF;
                if (insn & 0xFFE0_001F) == 0xD420_0000 && imm16 == crate::eh::FAST_FAIL_BRK_ARM64 {
                    // `__fastfail` (#436): ends the process at once, no handler asked.
                    let code = uc.reg_read(Reg::X0).unwrap_or(0);
                    eprintln!("[process] {}", crate::eh::fast_fail_message(code, pc));
                    intr_state.borrow_mut().exit_code.get_or_insert(STATUS_STACK_BUFFER_OVERRUN);
                    let _ = uc.emu_stop();
                    return;
                }
                intr_state.borrow_mut().fault = Some(Fault {
                    code: 0x8000_0003,
                    pc,
                    params: [0, 0],
                    param_count: 0,
                });
                if deliver_fault(uc, &intr_state) {
                    return;
                }
            }
            // EXCP_UDEF: undefined / illegal instruction.
            1 => {
                intr_state.borrow_mut().fault = Some(Fault {
                    code: STATUS_ILLEGAL_INSTRUCTION,
                    pc,
                    params: [0, 0],
                    param_count: 0,
                });
                if deliver_fault(uc, &intr_state) {
                    return;
                }
            }
            _ => {}
        }
        if intr_state.borrow().error.is_none() {
            abort(&intr_state, uc, format!("unhandled ARM64 CPU interrupt {intno} at {pc:#010x}"));
        } else {
            let _ = uc.emu_stop();
        }
    })
    .map_err(|error| RunError::Unicorn("installing ARM64 interrupt hook", error))?;

    Ok((code_trace, trace_code))
}
