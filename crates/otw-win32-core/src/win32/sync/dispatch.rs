//! The thread and synchronisation calls.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let wide = name.ends_with('W');
    let thread = memory.current_thread();
    // A 64-bit program's name and SECURITY_ATTRIBUTES whole: they may be
    // above 4 GiB (#2019).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    match name {
        "GetCurrentThreadId" => ok(thread),
        "CreateEventA" | "CreateEventW" => {
            // (security, manual reset, initially signalled, name)
            let name = name_arg(memory, arg(3), wide);
            let handle = create(ctx, name, Object::Event { manual: args[1] != 0, signaled: args[2] != 0 });
            secure_created(ctx, memory, handle, arg(0));
            ok(inheritable(ctx, handle, inherits(memory, arg(0))))
        }
        "CreateMutexA" | "CreateMutexW" => {
            // (security, initially owned, name)
            let name = name_arg(memory, arg(2), wide);
            let owned = args[1] != 0;
            let handle = create(
                ctx,
                name,
                Object::Mutex { owner: if owned { thread } else { 0 }, count: u32::from(owned), abandoned: false },
            );
            secure_created(ctx, memory, handle, arg(0));
            ok(inheritable(ctx, handle, inherits(memory, arg(0))))
        }
        "CreateSemaphoreA" | "CreateSemaphoreW" => {
            // (security, initial count, maximum, name)
            let name = name_arg(memory, arg(3), wide);
            let label = format!("{name:?}");
            let handle = create(ctx, name, Object::Semaphore { count: args[1], max: args[2].max(1) });
            secure_created(ctx, memory, handle, arg(0));
            let handle = inheritable(ctx, handle, inherits(memory, arg(0)));
            if trace_semaphores() {
                let stack = crate::win32::seh64::stack_places(ctx, memory, 8);
                eprintln!("[sem] thread {} creates {handle:#x} {label} count {} max {}: {stack}", thread_label(thread), args[1], args[2]);
            }
            ok(handle)
        }
        "OpenEventA" | "OpenEventW" | "OpenMutexA" | "OpenMutexW" | "OpenSemaphoreA" | "OpenSemaphoreW" => {
            // (access, inherit, name)
            let object = name_arg(memory, arg(2), wide);
            let kind = match name {
                "OpenEventA" | "OpenEventW" => ObjectKind::Event,
                "OpenMutexA" | "OpenMutexW" => ObjectKind::Mutex,
                _ => ObjectKind::Semaphore,
            };
            let handle = open(ctx, object, kind, args[0]);
            ok(inheritable(ctx, handle, args[1] != 0))
        }
        "SetEvent" | "ResetEvent" | "PulseEvent" => {
            if refuse_closed(ctx, args[0]) {
                return ok(0);
            }
            adopt(ctx, args[0]);
            // SetEvent through a handle without EVENT_MODIFY_STATE:
            // ERROR_ACCESS_DENIED (#1380; ResetEvent and PulseEvent were not
            // measured).
            if name == "SetEvent" && object_kind(ctx, args[0]) == Some(ObjectKind::Event) && super::access::denies(ctx, args[0], 2) {
                ctx.shared.borrow_mut().last_error = 5;
                return ok(0);
            }
            if name == "PulseEvent" {
                super::pulse::pulse(ctx, args[0]);
                return ok(1);
            }
            let shared_with = ctx.shared.borrow().sync.shared.get(&args[0]).copied();
            if let Some(pid) = shared_with {
                // Shared with another process: its waiters there wake too.
                crate::win32::kobj::with(|k| k.set_event(pid, args[0], name == "SetEvent"));
                return ok(1);
            }
            let mut shared = ctx.shared.borrow_mut();
            match shared.sync.objects.get_mut(&args[0]) {
                Some(Object::Event { signaled, .. }) => {
                    *signaled = name == "SetEvent";
                    drop(shared);
                    if name != "ResetEvent" {
                        super::turn::set(ctx, memory, args[0]);
                    }
                    ok(1)
                }
                _ => ok(1),
            }
        }
        "ReleaseMutex" => {
            if refuse_closed(ctx, args[0]) {
                return ok(0);
            }
            adopt(ctx, args[0]);
            let shared_with = ctx.shared.borrow().sync.shared.get(&args[0]).copied();
            if let Some(pid) = shared_with {
                // Shared with another process: freed, it wakes the
                // waiters there too.
                return match crate::win32::kobj::with(|k| k.release_mutex(pid, args[0], thread)) {
                    Some(false) => {
                        ctx.shared.borrow_mut().last_error = 288; // ERROR_NOT_OWNER
                        ok(0)
                    }
                    _ => ok(1),
                };
            }
            let mut shared = ctx.shared.borrow_mut();
            match shared.sync.objects.get_mut(&args[0]) {
                Some(Object::Mutex { owner, count, .. }) if *owner == thread => {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        *owner = 0;
                        drop(shared);
                        wake_handle(ctx, args[0]);
                    }
                    ok(1)
                }
                Some(Object::Mutex { .. }) => {
                    shared.last_error = 288; // ERROR_NOT_OWNER
                    ok(0)
                }
                _ => ok(1),
            }
        }
        "ReleaseSemaphore" => {
            // (semaphore, release count, &previous)
            if refuse_closed(ctx, args[0]) {
                return ok(0);
            }
            adopt(ctx, args[0]);
            // Without SEMAPHORE_MODIFY_STATE: ERROR_ACCESS_DENIED (#1380).
            if object_kind(ctx, args[0]) == Some(ObjectKind::Semaphore) && super::access::denies(ctx, args[0], 2) {
                ctx.shared.borrow_mut().last_error = 5;
                return ok(0);
            }
            let shared_with = ctx.shared.borrow().sync.shared.get(&args[0]).copied();
            let released = shared_with.and_then(|pid| crate::win32::kobj::with(|k| k.release_semaphore(pid, args[0], args[1])));
            let previous = if let Some(released) = released {
                // Shared with another process (its waiters there are woken).
                let Ok(previous) = released else {
                    ctx.shared.borrow_mut().last_error = 298; // ERROR_TOO_MANY_POSTS
                    return ok(0);
                };
                previous
            } else {
                let mut shared = ctx.shared.borrow_mut();
                match shared.sync.objects.get_mut(&args[0]) {
                    Some(Object::Semaphore { count, max }) => {
                        let previous = *count;
                        if previous + args[1] > *max {
                            shared.last_error = 298; // ERROR_TOO_MANY_POSTS
                            return ok(0);
                        }
                        *count += args[1];
                        previous
                    }
                    _ => 0,
                }
            };
            wake_handle(ctx, args[0]);
            if trace_semaphores() {
                let stack = crate::win32::seh64::stack_places(ctx, memory, 8);
                eprintln!("[sem] thread {} releases {:#x} by {} (was {previous}): {stack}", thread_label(thread), args[0], args[1]);
            }
            if arg(2) != 0 {
                let _ = memory.write_u32_at(arg(2), previous);
            }
            ok(1)
        }
        "WaitForSingleObject" | "WaitForSingleObjectEx" => {
            // (handle, timeout[, alertable])
            let alertable = name == "WaitForSingleObjectEx" && args[2] != 0;
            // (A handle without SYNCHRONIZE, #1336, and a value that is no
            // handle, #1373, fail the wait: `refuse`.)
            if trace_semaphores() && matches!(ctx.shared.borrow().sync.objects.get(&args[0]), Some(Object::Semaphore { .. })) {
                let stack = crate::win32::seh64::stack_places(ctx, memory, 8);
                eprintln!("[sem] thread {} waits for {:#x} ({} ms): {stack}", thread_label(thread), args[0], args[1] as i32);
            }
            let spec = Wait { handles: vec![args[0]], alertable, ..Wait::default() };
            let outcome = wait(ctx, memory, spec, args[1]);
            ok(finish(ctx, memory, outcome))
        }
        "WaitForMultipleObjects" | "WaitForMultipleObjectsEx" | "MsgWaitForMultipleObjects" | "MsgWaitForMultipleObjectsEx" => {
            // (count, handles, wait all, timeout[, wake mask or alertable]);
            // MsgWaitForMultipleObjectsEx: (count, handles, timeout, wake
            // mask, flags: MWMO_*).
            // HANDLEs: pointer-sized.
            use super::asked::{Asked, MWMO_ALERTABLE, MWMO_INPUTAVAILABLE, MWMO_KNOWN, MWMO_WAITALL};
            let ex = name == "MsgWaitForMultipleObjectsEx";
            let (all, timeout, alertable) = match name {
                "MsgWaitForMultipleObjectsEx" => (args[4] & MWMO_WAITALL != 0, args[2], args[4] & MWMO_ALERTABLE != 0),
                "WaitForMultipleObjectsEx" => (args[2] != 0, args[3], args[4] != 0),
                _ => (args[2] != 0, args[3], false),
            };
            let messages = name.starts_with("MsgWait");
            // The input that ends it (#2497).
            let asked = messages.then(|| Asked { mask: if ex { args[3] } else { args[4] }, available: ex && args[4] & MWMO_INPUTAVAILABLE != 0 });
            // 1 to 64 handles; 0 to 63 with the messages (#1373).
            let counts = if messages { 0..=63 } else { 1..=64 };
            if !counts.contains(&args[0]) || (ex && args[4] & !MWMO_KNOWN != 0) {
                ctx.shared.borrow_mut().last_error = super::refuse::ERROR_INVALID_PARAMETER;
                return ok(WAIT_FAILED);
            }
            let size = u64::from(memory.ptr_size());
            // (A handle's low two bits are the program's, #1383; the array
            // at its whole address: a 64-bit program's may be above 4 GiB,
            // #2019.)
            let array = arg(1);
            let handles: Vec<u32> = (0..u64::from(args[0])).map(|i| crate::win32::no_handle::untag(ctx, memory.read_ptr_at(array + i * size).unwrap_or(0) as u32)).collect();
            // A wait for all on one object twice (#1373).
            if all && super::refuse::names_twice(ctx, &handles) {
                ctx.shared.borrow_mut().last_error = super::refuse::ERROR_INVALID_PARAMETER;
                return ok(WAIT_FAILED);
            }
            // (Both MsgWait calls are in win32u's NtUserMsgWaitForMultipleObjectsEx, #1602.)
            let win32u = messages.then_some(super::asleep::MSG_WAIT);
            let spec = Wait { handles, all, messages, asked, win32u, alertable, ..Wait::default() };
            if !messages {
                let outcome = wait(ctx, memory, spec, timeout);
                return ok(finish(ctx, memory, outcome));
            }
            // A thread waiting here for its messages answers (as one
            // blocked in GetMessage): its windows are not "not responding"
            // however long it waits. Firefox's threads wait here when idle.
            crate::win32::procs::waits(ctx, thread);
            let outcome = wait(ctx, memory, spec, timeout);
            // (Handles counted and no array of them, #2497.)
            if matches!(outcome, Outcome::Failed) && array == 0 {
                ctx.shared.borrow_mut().last_error = super::refuse::ERROR_INVALID_PARAMETER;
            }
            if matches!(outcome, Outcome::IdleEnd) {
                // Idle on after WM_QUIT: the process ends (#412).
                return Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(0) });
            }
            if !matches!(outcome, Outcome::Suspended) {
                crate::win32::procs::pumped(ctx, memory, thread);
            }
            ok(finish(ctx, memory, outcome))
        }
        // (milliseconds, alertable)
        "SleepEx" if args[1] != 0 => {
            let spec = Wait { alertable: true, ..Wait::default() };
            let outcome = wait(ctx, memory, spec, args[0]);
            // Its time up: 0.
            ok(if matches!(outcome, Outcome::Timeout) { 0 } else { finish(ctx, memory, outcome) })
        }
        "Sleep" | "SleepEx" => {
            if args[0] == 0 {
                if yield_cpu(ctx, memory) {
                    return ok(0);
                }
                run_ready_threads(ctx, memory);
                crate::kernel::lock::unlocked(std::thread::yield_now);
                return ok(0);
            }
            // The time asked, also for the main thread alone in its
            // process: it used to sleep at most 50 ms there (a shortcut
            // from before threads), so cmd's `timeout /t 45` was over in
            // about 2 s and a program polling with Sleep(1000) got a
            // twentieth of Windows' time (#448). The wait sleeps with the
            // lock given up, and still sees the process ended from outside.
            let _ = wait(ctx, memory, Wait::default(), args[0]);
            ok(0)
        }
        "CreateThread" => {
            // (security, stack size, start, parameter, flags, &thread id)
            // (Its own argument whole: the flags after it are 32 bits wide
            // and their upper half is whatever was there, #2307.)
            let parameter = arg(3);
            let token = {
                let mut shared = ctx.shared.borrow_mut();
                shared.sync.next_start += 1;
                let token = shared.sync.next_start;
                shared.sync.starts.insert(token, (args[2], parameter));
                token
            };
            let start = ctx.builtin_proc("OTW_ThreadStart");
            let header = ctx.shared.borrow().stack;
            let id = match make_thread(ctx, memory, start, token, thread_stack(header, arg(1), args[4])) {
                Ok(id) => id,
                Err(error) => {
                    let mut shared = ctx.shared.borrow_mut();
                    shared.sync.starts.remove(&token);
                    shared.last_error = error;
                    return ok(0);
                }
            };
            crate::win32::sxs::thread_created(ctx, memory.current_thread(), id);
            let handle = create(ctx, None, Object::Thread { id, exit: None });
            ctx.shared.borrow_mut().sync.start_routines.insert(id, args[2]);
            if args[4] & CREATE_SUSPENDED != 0 {
                // Its suspend count is 1 (#642).
                crate::kernel::suspend::suspend(id);
                super::unstarted::note(ctx, id, args[2], parameter);
            }
            // (The thread id out at its whole address: a 64-bit
            // program's may be above 4 GiB.)
            let id_out = crate::win32::x64::whole_arg(ctx, args, 5);
            if id_out != 0 {
                let _ = memory.write_u32_at(id_out, id);
            }
            if std::env::var_os("OTW_TRACE_THREADS").is_some() {
                eprintln!("[thread] {id} created: start {:#x}({parameter:#x})", args[2]);
            }
            ok(handle)
        }
        "OTW_ThreadStart" => {
            // The new thread's first code: DLL_THREAD_ATTACH to the loaded
            // DLLs, then on to the start routine with the return address the
            // kernel put on the stack.
            let (start, parameter) = ctx.shared.borrow_mut().sync.starts.remove(&args[0]).unwrap_or((0, 0));
            crate::win32::dll_notices::thread_begins(ctx, memory);
            let id = memory.current_thread();
            let (start, parameter) = match super::unstarted::start(ctx, memory, id, start, parameter) {
                super::unstarted::Start::Routine(start, parameter) => (start, parameter),
                super::unstarted::Start::Registers(full) => {
                    super::unstarted::go(memory, *full);
                    return ok(0);
                }
            };
            let registers = memory.registers()?;
            // As on Windows, through kernel32!BaseThreadInitThunk(FALSE,
            // start, parameter) (#115, #133), which a program may have
            // hooked (Firefox's DLL blocklist refuses threads started at
            // LoadLibrary): it calls the routine and ends the thread.
            if let Some(thunk) = crate::win32::native::thread_start(ctx, memory) {
                if std::env::var_os("OTW_TRACE_THREADS").is_some() {
                    // Whether a program detoured it (its first bytes now
                    // a jump somewhere else).
                    let prologue = crate::win32::sysaddr::width(ctx, memory).prologue();
                    let first = memory.read_bytes(thunk, prologue.len()).unwrap_or_default();
                    let hooked = first != prologue;
                    eprintln!("[thread] starts {start:#x}({parameter:#x}) through BaseThreadInitThunk at {thunk:#x}{}: {first:02x?}", if hooked { " (hooked)" } else { "" });
                }
                if memory.is_arm64() {
                    // X0, X1, X2; the stack and LR (the thread-end thunk)
                    // as the kernel set them up.
                    let mut full = memory.full_registers()?;
                    full.arm64_pc = thunk as u64;
                    full.arm64_x[0] = 0; // not the initial thread
                    full.arm64_x[1] = start as u64;
                    full.arm64_x[2] = parameter;
                    full.arm64_x[29] = 0;
                    memory.request_resume_full(full);
                } else if memory.ptr_size() == 8 {
                    let mut full = memory.full_registers()?;
                    full.rip = thunk as u64;
                    // rsp: at the return address, as it is (whole: not
                    // `registers().esp`, its low half, #2059)
                    full.gpr[5] = 0; // rbp
                    full.gpr[1] = 0; // rcx: not the initial thread
                    full.gpr[2] = start as u64; // rdx
                    full.gpr[8] = parameter; // r8
                    memory.request_resume_full(full);
                } else {
                    // __fastcall: ECX, EDX, the parameter on the stack.
                    let _ = memory.write_u32(registers.esp + 4, parameter as u32);
                    memory.request_resume(crate::win32::Resume {
                        esp: registers.esp,
                        ebp: 0,
                        eip: thunk,
                        regs: Some([0, 0, 0, start, 0, 0]),
                        eflags: None,
                    });
                }
                return ok(0);
            }
            // The parameter: on the stack (stdcall), in X0 (ARM64), or in RCX (x64).
            if parameter > u64::from(u32::MAX) {
                // A 64-bit program's parameter that does not fit the
                // 32-bit registers of a resume: all registers.
                let mut full = memory.full_registers()?;
                if memory.is_arm64() {
                    full.arm64_pc = u64::from(start);
                    full.arm64_x[0] = parameter;
                    full.arm64_x[29] = 0;
                } else {
                    // (RSP as it is, whole, #2059.)
                    full.rip = u64::from(start);
                    full.gpr[5] = 0;
                    full.gpr[1] = parameter;
                }
                memory.request_resume_full(full);
                return ok(0);
            }
            let parameter = parameter as u32;
            let regs = if memory.is_arm64() {
                Some([parameter, 0, 0, 0, 0, 0])
            } else if memory.ptr_size() == 8 {
                Some([0, 0, parameter, 0, 0, 0])
            } else {
                let _ = memory.write_u32(registers.esp + 4, parameter);
                None
            };
            memory.request_resume(crate::win32::Resume {
                esp: registers.esp,
                ebp: 0,
                eip: start,
                regs,
                eflags: None,
            });
            ok(0)
        }
        // REGSVR32.EXE's program.
        "OTW_RegSvr32" => {
            let line = crate::win32::command_line_text(ctx, memory);
            let code = crate::win32::regsvr32::run(ctx, memory, &line);
            Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) })
        }
        // OPENWITH.EXE's program (#2463).
        "OTW_OpenWith" => {
            let code = crate::win32::openwith::program(ctx, memory);
            Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) })
        }
        "OTW_RunDll32" => {
            // RUNDLL32.EXE's program: its command line names the DLL call.
            let line = crate::win32::command_line_text(ctx, memory);
            let code = rundll32(ctx, memory, b"", line.as_bytes()).unwrap_or(1);
            Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) })
        }
        "ExitThread" => {
            // The DLLs hear of it first, of the process's end if it is the
            // last thread (#2620): then some of them may end the process.
            use crate::win32::dll_notices::{self, End, Leave};
            if super::leave::leaving(memory) {
                // (It ended in what the call did first: a DllMain
                // FreeLibraryAndExitThread called. #2655)
                return ok(0);
            }
            match dll_notices::thread_ends(ctx, memory, args[0]) {
                Leave::Ends => {}
                Leave::Again => return ok(0),
                Leave::Process(code) => {
                    crate::win32::kobj::notify();
                    return Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) });
                }
            }
            // (Inside a callback it leaves that first, #2655.)
            if memory.end_thread(args[0]) || super::leave::leave_callbacks(ctx, memory, args[0]) {
                return ok(0);
            }
            // The first thread: the process goes on while it has others
            // (#594), and ends with the last one's code.
            let code = if is_main_thread(ctx, thread) {
                first_thread_ends(ctx, memory, args[0])
            } else {
                match dll_notices::process_ends(ctx, memory, args[0]) {
                    End::Again => return ok(0),
                    End::Told(code) | End::Cut(code) => code,
                }
            };
            super::leave::last_thread_left(ctx, memory);
            Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) })
        }
        "TerminateThread" => {
            // (thread, exit code) (#582): the thread ends with the code
            // wherever it is, its handle signalled, the mutexes it held
            // abandoned; the critical sections it held stay held, no DLL
            // hears of it (no DLL_THREAD_DETACH), as on Windows.
            if refuse_closed(ctx, args[0]) {
                return ok(0);
            }
            let code = args[1];
            match terminate_target(ctx, thread, args[0]) {
                Terminate::Ended => ok(1),
                Terminate::NoThread => {
                    ctx.shared.borrow_mut().last_error = ERROR_INVALID_HANDLE;
                    ok(0)
                }
                Terminate::Running => {
                    // As ExitThread, without the DLLs hearing of it: as the
                    // call returns; the first thread as ExitThread does
                    // there (the process goes on while it has others,
                    // #594); inside a callback it leaves that first (#2655).
                    if memory.end_thread(code) {
                        return ok(1);
                    }
                    if memory.callback_levels().is_empty() {
                        let code = if is_main_thread(ctx, thread) { first_thread_ends(ctx, memory, code) } else { code };
                        return Some(ApiOutcome { value: 1, wide: None, arg_count: count, exit_code: Some(code) });
                    }
                    crate::kernel::terminate::mark(thread, code);
                    ok(1)
                }
                Terminate::Other(id) => {
                    crate::kernel::terminate::mark(id, code);
                    if memory.terminate_thread(id) {
                        // Off the CPU: gone now.
                        thread_exited(ctx, id, code);
                        crate::win32::dlls::registry::crt().thread_exited(ctx, id);
                    } else {
                        // It ends where it next comes back to the kernel; a
                        // wait it is in ends for it.
                        let pid = ctx.shared.borrow().pid;
                        crate::win32::kobj::wake(pid, crate::win32::kobj::KEY_THREAD | u64::from(id));
                    }
                    ok(1)
                }
                Terminate::Remote(id, pid) => {
                    crate::kernel::terminate::mark(id, code);
                    crate::win32::kobj::wake(pid, crate::win32::kobj::KEY_THREAD | u64::from(id));
                    crate::win32::kobj::notify();
                    ok(1)
                }
                Terminate::FirstOf(pid) => {
                    // The first thread of a program this one started (its
                    // PROCESS_INFORMATION's hThread). With other threads
                    // the program goes on (#594): its first thread is
                    // marked as another process's thread is. Alone, the
                    // program ends with it (also one not started yet).
                    let first = crate::win32::tid::first_thread(pid);
                    if crate::win32::tid::threads_of(pid).iter().any(|&t| t != first) {
                        crate::kernel::terminate::mark(first, code);
                        crate::win32::kobj::wake(pid, crate::win32::kobj::KEY_THREAD | u64::from(first));
                        crate::win32::kobj::notify();
                        return ok(1);
                    }
                    match crate::win32::ipc::end_other_process(ctx, pid, code) {
                        Ok(()) => ok(1),
                        Err(error) => {
                            ctx.shared.borrow_mut().last_error = error;
                            ok(0)
                        }
                    }
                }
            }
        }
        "CreateProcessA" | "CreateProcessW" => {
            // (application, command line, process and thread security,
            //  inherit, flags, environment, directory, STARTUPINFO,
            //  PROCESS_INFORMATION*)
            // The program, its command line and folder as OTW keeps them
            // (UTF-8): a W call's whole, an A call's from the code page
            // (#706, #726). The child gets its command line whole.
            // (Each pointer whole: Chromium's command lines for its child
            // processes are in its heap above 4 GiB, #1983.)
            let whole = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
            let read = |memory: &mut dyn GuestMemory, va: u64| {
                if va == 0 {
                    Vec::new()
                } else if wide {
                    crate::win32::crt::wide_path(&crate::win32::unicode::read_wstr_at(memory, va))
                } else {
                    // (gcc's for its linker is over 4096 bytes with a
                    // few dozen objects and libraries, #2963.)
                    let bytes = crate::kernel::memory::read_long_cstr_at(memory, va);
                    crate::win32::crt::path_in(ctx, memory, bytes)
                }
            };
            let mut application = read(memory, whole(0));
            let mut command_line = read(memory, whole(1));
            let directory = read(memory, whole(7));
            let explorer = through_explorer(&application, &command_line);
            if let Some(program) = &explorer {
                application.clear();
                command_line = program.clone();
            }
            let launcher = ctx.shared.borrow().launcher.0.clone();
            if std::env::var_os("OTW_TRACE_THREADS").is_some() {
                eprintln!(
                    "[process] CreateProcess {:?} {:?}",
                    String::from_utf8_lossy(&application),
                    String::from_utf8_lossy(&command_line)
                );
            }
            // Windows' own rundll32 runs as a program of its own when
            // programs can be started; otherwise here, in this process.
            let in_place = launcher.is_none();
            if let Some(code) = in_place.then(|| rundll32(ctx, memory, &application, &command_line)).flatten() {
                // Windows' own rundll32 runs here, in this process. The
                // process and thread it stands for have ids drawn as any
                // other's (#1218): an id made up from a handle could be a
                // live process's, which whatever is done by that id
                // (suspending its first thread, its token) then reached.
                // Its first thread is the process's as `tid` keeps it
                // (#1220), and has ended with it.
                let pid = crate::win32::tid::next_id();
                let thread = crate::win32::tid::first_thread(pid);
                crate::win32::tid::process_ended(pid);
                let process = create(ctx, None, Object::Process { pid, exit: Some(code), thread: None });
                let main_thread = create(ctx, None, Object::Process { pid, exit: Some(code), thread: Some(thread) });
                crate::win32::x64::write_struct_at(memory, &crate::win32::x64::PROCESS_INFORMATION, whole(9), &[process, main_thread, pid, thread]);
                return ok(1);
            }
            let Some(launcher) = launcher else {
                eprintln!("[process] cannot start {:?}: no launcher", String::from_utf8_lossy(&command_line));
                ctx.shared.borrow_mut().last_error = 8;
                return ok(0);
            };
            // Finding the program and reading its file is the disk work
            // of starting it, done without the lock (#106: Firefox's
            // threads waited ~300 ms behind each content process it
            // started). Taken first: where to look and whether to ask
            // about elevation; a token CreateProcessAsUser left for this
            // call is kept aside meanwhile, so that another thread's call
            // neither takes it nor leaves this one its own.
            let candidates = program_candidates(ctx, &application, &command_line);
            let elevation = explorer.is_none() && {
                let token = &ctx.shared.borrow().token;
                !(token.elevated || token.is_legacy())
            };
            let pending = ctx.shared.borrow_mut().pending_token.take();
            // (A built-in program's width may depend on what it is given.)
            let probe_line = command_line.clone();
            let probe_directory = if directory.is_empty() {
                ctx.shared.borrow().current_dir.clone()
            } else {
                crate::win32::crt::absolute(ctx, &directory)
            };
            // (A program for Windows NT gets System32's 64-bit kind, #535.)
            let by_nt = { let shared = ctx.shared.borrow(); shared.x64 || shared.needs_nt };
            // (What runs a batch file, #2963.)
            let (interpreter, interpreters) = super::batch_file::interpreter(ctx);
            let found = crate::win32::slow::blocking(ctx, move || {
                let path = first_program(candidates)?;
                let batch = super::batch_file::is_batch(&path).then(|| path.clone());
                let path = if batch.is_some() { first_program(interpreters)? } else { path };
                let probe = crate::win32::spawn::probe(&path, elevation, &probe_line, &probe_directory, by_nt);
                Some((path, probe, batch))
            });
            ctx.shared.borrow_mut().pending_token = pending;
            let Some((path, probe, batch)) = found else {
                ctx.shared.borrow_mut().last_error = 2; // ERROR_FILE_NOT_FOUND
                return ok(0);
            };
            let command_line = if let Some(batch) = &batch {
                let line = super::quoted_program::for_child(ctx, &application, command_line, batch);
                super::batch_file::command_line(&interpreter, &line, batch)
            } else if command_line.is_empty() {
                [b"\"".as_slice(), &path, b"\""].concat()
            } else {
                super::quoted_program::for_child(ctx, &application, command_line, &path)
            };
            let directory = if directory.is_empty() {
                ctx.shared.borrow().current_dir.clone()
            } else {
                crate::win32::crt::absolute(ctx, &directory)
            };
            // A program that needs an administrator's rights is not
            // started from an unelevated process (ShellExecute asks for
            // them; CreateProcess does not), as on Windows. Explorer
            // starting one for an installer runs it as the user.
            let token = ctx.shared.borrow().token.clone();
            if probe.elevation.as_ref().is_some_and(|program| crate::win32::security::elevation::needs_elevation(program, &token)) {
                eprintln!("[uac] CreateProcess {}: elevation required", String::from_utf8_lossy(&path));
                ctx.shared.borrow_mut().last_error = crate::win32::security::elevation::ERROR_ELEVATION_REQUIRED;
                return ok(0);
            }
            if let Some(error) = probe.refused {
                let why = match error {
                    crate::win32::sxs::ERROR_SXS_CANT_GEN_ACTCTX => "a side-by-side assembly its manifest depends on is missing",
                    crate::win32::spawn::NO_MEMORY => "there is no memory for its file or image",
                    _ => "no address space holds its image or stack as its header asks",
                };
                eprintln!("[process] CreateProcess {}: {why} (error {error})", String::from_utf8_lossy(&path));
                ctx.shared.borrow_mut().last_error = error;
                return ok(0);
            }
            // Not while a handle writes its file, or does not share
            // reading it (`image2451.c`, #2451).
            if let Err(code) = crate::win32::shares::loaded::may_run(&token, &path) {
                eprintln!("[process] {} did not start: its file is open to write", String::from_utf8_lossy(&path));
                ctx.shared.borrow_mut().last_error = code;
                return ok(0);
            }
            let mut options = launch_options(ctx, memory, args, wide);
            options.detached = explorer.is_some();
            // (A file that is no program: the launcher says so, as before.)
            options.image64 = probe.is64.ok();
            if std::env::var_os("OTW_TRACE_THREADS").is_some() {
                eprintln!("[process] CreateProcess {:?} inherit {} handles {:x?}", String::from_utf8_lossy(&command_line), options.inherit, options.handles);
            }
            // What confines the process and the child (`sandbox`).
            if let Err(code) = crate::win32::sandbox::launching(ctx, &options.sandbox, options.creation_flags) {
                ctx.shared.borrow_mut().last_error = code;
                return ok(0);
            }
            let started = launcher.start(ctx, &path, &command_line, &directory, options);
            crate::win32::sandbox::launched(ctx);
            match started {
                Ok(pid) => {
                    // Explorer hands the program on and ends at once: an
                    // installer that waits for it goes on.
                    let exit = explorer.is_some().then_some(0);
                    // Its first thread has an id of its own (#1220): the
                    // one the child's first thread runs as (`tid`), which
                    // PostThreadMessage, OpenThread, AttachThreadInput and
                    // thread lists all know it by.
                    let thread = crate::win32::tid::first_thread(pid);
                    let process = create(ctx, None, Object::Process { pid, exit, thread: None });
                    let main_thread = create(ctx, None, Object::Process { pid, exit, thread: Some(thread) });
                    // Inheritable as lpProcessAttributes and
                    // lpThreadAttributes say (#299).
                    crate::win32::spawn::set_own_inheritable(ctx, process, inherits(memory, whole(2)));
                    crate::win32::spawn::set_own_inheritable(ctx, main_thread, inherits(memory, whole(3)));
                    refresh_processes(ctx);
                    // (write_struct_at writes nothing at a null pointer.)
                    crate::win32::x64::write_struct_at(memory, &crate::win32::x64::PROCESS_INFORMATION, whole(9), &[process, main_thread, pid, thread]);
                    ok(1)
                }
                Err(error) => {
                    eprintln!("[process] {} did not start: {error}", String::from_utf8_lossy(&path));
                    ctx.shared.borrow_mut().last_error = 193; // ERROR_BAD_EXE_FORMAT
                    ok(0)
                }
            }
        }
        "GetExitCodeProcess" => {
            if refuse_closed(ctx, args[0]) {
                return ok(0);
            }
            if super::access::denies(ctx, args[0], super::access::PROCESS_QUERY_LIMITED_INFORMATION) {
                ctx.shared.borrow_mut().last_error = 5; // ERROR_ACCESS_DENIED (#1336)
                return ok(0);
            }
            refresh_processes(ctx);
            let own = match ctx.shared.borrow().sync.objects.get(&args[0]) {
                Some(Object::Process { exit, .. }) => Some(exit.unwrap_or(STILL_ACTIVE)),
                _ => None,
            };
            // A handle another process gave this one (#1403): its exit
            // code once it has ended.
            let code = own.unwrap_or_else(|| process_id(ctx, args[0]).and_then(crate::win32::kobj::exit_code).unwrap_or(STILL_ACTIVE));
            // (Its own, asked by a DLL told of the process's end, #2620.)
            let asks_own = code == STILL_ACTIVE && (args[0] == u32::MAX || process_id(ctx, args[0]) == Some(ctx.shared.borrow().pid));
            let code = crate::win32::dll_notices::shutting_down(ctx).filter(|_| asks_own).unwrap_or(code);
            let _ = memory.write_u32_at(arg(1), code);
            ok(1)
        }
        "GetExitCodeThread" => {
            if refuse_closed(ctx, args[0]) {
                return ok(0);
            }
            if super::access::denies(ctx, args[0], super::access::THREAD_QUERY_LIMITED_INFORMATION) {
                ctx.shared.borrow_mut().last_error = 5; // ERROR_ACCESS_DENIED (#1336)
                return ok(0);
            }
            refresh_processes(ctx);
            let code = match ctx.shared.borrow().sync.objects.get(&args[0]) {
                // The main thread of a program this one started ends with it.
                Some(Object::Thread { exit, .. }) | Some(Object::Process { exit, .. }) => exit.unwrap_or(STILL_ACTIVE),
                _ => STILL_ACTIVE,
            };
            let _ = memory.write_u32_at(arg(1), code);
            ok(1)
        }
        "OpenThread" => {
            // (access, inherit, id): thread ids are system-wide (`tid`), so
            // the id names one thread anywhere. One of this process's that
            // has not ended: a handle to it. Another process's: a handle to
            // that thread, when its security lets this process have the
            // access asked for (`procs::may_open_thread`; else NULL and
            // ERROR_ACCESS_DENIED). An id no thread has (one that ended):
            // NULL and ERROR_INVALID_PARAMETER, as Windows says.
            // The handle keeps the access asked for; asking for none is
            // ERROR_ACCESS_DENIED (#1336: `access`).
            let (access, id) = (args[0], args[2]);
            let me = ctx.shared.borrow().pid;
            let owner = crate::win32::tid::process_of(id);
            let own = thread_exists(ctx, id) || owner == Some(me);
            if !own && owner.is_none() {
                ctx.shared.borrow_mut().last_error = 87;
                return ok(0);
            }
            let Some(granted) = super::access::on_open(super::access::Kind::Thread, access) else {
                ctx.shared.borrow_mut().last_error = 5; // ERROR_ACCESS_DENIED
                return ok(0);
            };
            // (Inheritable as bInheritHandle says, #299.)
            let inheritable = |handle: u32| {
                crate::win32::spawn::set_own_inheritable(ctx, handle, args[1] != 0);
                super::access::set(ctx, handle, granted);
                ok(handle)
            };
            let owner = match owner {
                Some(owner) if !own => owner,
                _ => return inheritable(new_thread_handle(ctx, id)),
            };
            let actor = crate::win32::security::handles::effective(ctx);
            let target = crate::win32::security::handles::process_token(ctx, owner);
            if !crate::win32::procs::may_open_thread(&actor, &target, access) {
                ctx.shared.borrow_mut().last_error = 5; // ERROR_ACCESS_DENIED
                return ok(0);
            }
            inheritable(create(ctx, None, Object::RemoteThread { id, pid: owner }))
        }
        // (Wow64SuspendThread: SuspendThread, a 64-bit process's thread
        // too, as measured: ctx1108.c.)
        "ResumeThread" | "SuspendThread" | "Wow64SuspendThread" => {
            // (thread) (#642): the thread's suspend count before. Up to
            // MAXIMUM_SUSPEND_COUNT, as on Windows; one more fails with
            // ERROR_SIGNAL_REFUSED. ResumeThread of a thread not suspended:
            // 0. A thread suspended stops where it is (`kernel::suspend`):
            // brought back to the kernel from its own code on a CPU of its
            // own, at once (SuspendThread does not wait for it, as on
            // Windows: GetThreadContext does), or as the call it is in
            // returns; a wait it is in takes nothing meanwhile.
            if refuse_closed(ctx, args[0]) {
                return ok(u32::MAX);
            }
            let suspend = name != "ResumeThread";
            let handle = args[0];
            let id = if handle == 0xFFFF_FFFE {
                thread
            } else {
                let object = ctx.shared.borrow().sync.objects.get(&handle).cloned();
                match object.as_ref() {
                    Some(Object::Thread { exit: Some(_), .. }) => return thread_gone(ctx, suspend, count),
                    Some(Object::Thread { id, .. }) => *id,
                    // Another process's thread, and the first thread of a
                    // program this one started (#1108): before that one
                    // first runs, its wait to be resumed counts 1;
                    // afterwards it is another process's thread like any.
                    Some(&Object::RemoteThread { id, pid }) | Some(&Object::Process { pid, thread: Some(id), exit: None }) => {
                        if super::first_unstarted(pid, id) {
                            return match super::suspend_unstarted(pid, id, suspend) {
                                Some(before) => ok(before),
                                None => suspend_refused(ctx, count),
                            };
                        }
                        if !crate::win32::tid::alive(id) {
                            return thread_gone(ctx, suspend, count);
                        }
                        id
                    }
                    Some(Object::Process { thread: Some(_), .. }) => return thread_gone(ctx, suspend, count),
                    Some(Object::Process { pid, .. }) => {
                        // The main thread of a process started alongside this one.
                        let pid = *pid;
                        let was = crate::win32::kobj::with(|k| {
                            let process = k.processes.get_mut(&pid)?;
                            let was = process.suspended;
                            process.suspended = suspend;
                            Some(was)
                        });
                        crate::win32::kobj::notify();
                        return ok(u32::from(was.unwrap_or(false)));
                    }
                    _ => {
                        ctx.shared.borrow_mut().last_error = ERROR_INVALID_HANDLE;
                        return ok(u32::MAX);
                    }
                }
            };
            if !suspend {
                let before = crate::kernel::suspend::resume(id);
                if before == 1 {
                    // It goes on: a wait it is in looks again, behind
                    // those that wait already.
                    super::settle::begins_again(ctx, id);
                    wake_thread(ctx, id);
                }
                return ok(before);
            }
            if id == thread {
                // Itself: it stops in this call until another thread
                // resumes it, and is then told its count before.
                let made = made_again(ctx, thread, "SuspendThread", &[handle]);
                let before = match made {
                    Some(before) => before,
                    None => match crate::kernel::suspend::suspend(thread) {
                        Some(before) => before,
                        None => return suspend_refused(ctx, count),
                    },
                };
                let spec = Wait { until_resumed: true, ..Wait::default() };
                if let Outcome::Suspended = wait(ctx, memory, spec, INFINITE) {
                    came_off_in(ctx, thread, "SuspendThread", &[handle], before);
                }
                return ok(before);
            }
            let Some(before) = crate::kernel::suspend::suspend(id) else { return suspend_refused(ctx, count) };
            ask_to_stop(ctx, memory, id);
            ok(before)
        }
        "DisableThreadLibraryCalls" => {
            ctx.shared.borrow_mut().sync.quiet_modules.insert(args[0]);
            ok(1)
        }
        // CRITICAL_SECTION: debug info, lock count, recursion count, owning
        // thread, lock semaphore, spin count.
        "InitializeCriticalSection" | "InitializeCriticalSectionAndSpinCount" | "InitializeCriticalSectionEx" | "ReinitializeCriticalSection" => {
            let mut section = vec![0u8; if memory.ptr_size() == 8 { 40 } else { 24 }];
            section[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
            // (At its whole address: a 64-bit program's may be above 4 GiB.)
            let _ = memory.write_bytes_at(crate::win32::x64::whole_arg(ctx, args, 0), &section);
            ok(1)
        }
        "DeleteCriticalSection" => ok(0),
        // (Each at the section's whole address: `enter_section`.)
        "EnterCriticalSection" | "TryEnterCriticalSection" => {
            let section = crate::win32::x64::whole_arg(ctx, args, 0);
            ok(enter_section(ctx, memory, section, name == "EnterCriticalSection"))
        }
        "LeaveCriticalSection" => {
            leave_section(ctx, memory, crate::win32::x64::whole_arg(ctx, args, 0));
            ok(0)
        }
        "TlsGetValue" => {
            let mut shared = ctx.shared.borrow_mut();
            let value = if thread == shared.main_thread {
                shared.tls_slots.get(args[0] as usize).and_then(|slot| *slot).unwrap_or(0)
            } else {
                shared.sync.tls.get(&(thread, args[0])).copied().unwrap_or(0)
            };
            shared.last_error = 0;
            ok(value)
        }
        "TlsSetValue" => {
            let mut shared = ctx.shared.borrow_mut();
            let allocated = shared.tls_slots.get(args[0] as usize).is_some_and(Option::is_some);
            if !allocated {
                shared.last_error = 87;
                return ok(0);
            }
            if thread == shared.main_thread {
                shared.tls_slots[args[0] as usize] = Some(args[1]);
            } else {
                shared.sync.tls.insert((thread, args[0]), args[1]);
            }
            drop(shared);
            tls32_mirror(ctx, memory, args[0], args[1]);
            ok(1)
        }
        _ => None,
    }
}

/// NtTerminateProcess(NULL, code) (#2152): every thread of the process
/// but the calling one ends with `code`, as TerminateThread ends another
/// thread; the caller goes on (`fib2152.c ntterm`: the other thread's
/// exit code is the code, the call returns STATUS_SUCCESS).
pub fn end_other_threads(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32) {
    let me = memory.current_thread();
    let others: Vec<u32> = live_threads(&ctx.shared.borrow().sync).filter(|&id| id != me).collect();
    for id in others {
        crate::kernel::terminate::mark(id, code);
        if memory.terminate_thread(id) {
            thread_exited(ctx, id, code);
            crate::win32::dlls::registry::crt().thread_exited(ctx, id);
        } else {
            let pid = ctx.shared.borrow().pid;
            crate::win32::kobj::wake(pid, crate::win32::kobj::KEY_THREAD | u64::from(id));
        }
    }
}
