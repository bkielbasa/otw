//! Building an ARM64 process: the engine, its mapped image, thunks, sentinels and first thread.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn build<'a>(
    process: &Image,
    syscalls: Rc<dyn SystemCalls>,
    pump: Option<Box<dyn FnMut(bool) + 'a>>,
) -> Result<Process<'a>, RunError> {
    let image = process.main();
    let iat = &process.iat;

    let parallel = parallel_threads();
    // Another process may share memory with this one (#2418).
    crate::cpu::host_atomics();
    let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN)
        .map_err(|error| RunError::Unicorn("creating the ARM64 CPU", error))?;
    uc.reg_write(Reg::CPACR_EL1, CPACR_FPEN_ALL)
        .map_err(|error| RunError::Unicorn("enabling ARM64 FP/NEON", error))?;
    // Threads that take turns on this CPU do so after a time slice too,
    // not only where they make calls (#1107).
    start_slice(&uc, if parallel { 0 } else { insn_slice() });

    let process_shared = ProcessShared::new(parallel);
    if parallel {
        syscalls.guard_state(&process_shared.lock);
    }
    let _hold = super::lock::Hold::new(&process_shared.lock);
    let state = Rc::new(RefCell::new(RunState::new(process_shared.clone())));

    let dep = std::env::var("OTW_DEP").unwrap_or_default();
    if super::pe::dep_for(&dep, true, image.dll_characteristics()) {
        process_shared.space.keep_data_from_running();
    }
    state.borrow_mut().denied_fetch = process_shared
        .space
        .install_dep(&mut uc)
        .map_err(|error| RunError::Unicorn("keeping data from running", error))?;
    state.borrow_mut().subsystem = Some(syscalls.clone());
    let first_thread = syscalls.first_thread_id();
    process_shared.first_thread.store(first_thread, Ordering::SeqCst);
    super::space::register_process(syscalls.process_id(), &process_shared.space);
    {
        let cursor = process_shared.space.attach(&mut uc);
        process_shared.space.register(cursor, uc.get_handle() as usize, state.borrow().flags.clone());
        // (SuspendThread or TerminateProcess made while it was starting
        // interrupted no CPU of it, and code that makes no call ran on,
        // #2794.)
        state.borrow().flags.look_first();
        state.borrow_mut().cursor = Some(cursor);
        process_shared.space.set_pool(&mut uc, POOL_START, POOL_END);
    }

    for module in &process.modules {
        let image_start = align_down(module.image.image_base, PAGE_SIZE);
        let image_end = align_up(module.image.image_base.wrapping_add(module.memory.len() as u32), PAGE_SIZE);
        map_in(&mut uc, &state, image_start as u64, (image_end - image_start) as u64)
            .map_err(|error| RunError::Unicorn("mapping ARM64 guest image", error))?;
        if !module.memory.all(|at, bytes| uc.mem_write(module.image.image_base as u64 + at as u64, bytes).is_ok()) {
            return Err(RunError::Unicorn("writing ARM64 guest image", uc_error::NOMEM));
        }
    }

    map_in(&mut uc, &state, SENTINEL_BASE as u64, PAGE_SIZE as u64)
        .map_err(|error| RunError::Unicorn("mapping ARM64 sentinel page", error))?;
    for sentinel in [SENTINEL_BASE, YIELD_ADDRESS, THREAD_STOP] {
        uc.mem_write(sentinel as u64, &INSN_SVC_1.to_le_bytes())
            .map_err(|error| RunError::Unicorn("writing ARM64 sentinel", error))?;
    }

    let mut images: Vec<(u32, u32)> = process
        .modules
        .iter()
        .map(|module| {
            let start = align_down(module.image.image_base, PAGE_SIZE);
            (start, align_up(module.image.image_base + module.memory.len() as u32, PAGE_SIZE))
        })
        .filter(|&(start, end)| start < HEAP_BASE + HEAP_SIZE && end > HEAP_BASE)
        .collect();
    images.sort();
    let mut cursor = HEAP_BASE;
    for (start, end) in images.into_iter().chain([(HEAP_BASE + HEAP_SIZE, HEAP_BASE + HEAP_SIZE)]) {
        if start > cursor {
            map_in(&mut uc, &state, cursor as u64, (start - cursor) as u64)
                .map_err(|error| RunError::Unicorn("mapping ARM64 guest heap", error))?;
        }
        cursor = cursor.max(end);
    }
    map_in(&mut uc, &state, memory::HEAP64_EXTRA_BASE as u64, memory::HEAP64_EXTRA_SIZE as u64)
        .map_err(|error| RunError::Unicorn("mapping ARM64 64-bit heap", error))?;

    for (base, size, headers) in memory::system_images64_for(IMAGE_FILE_MACHINE_ARM64) {
        map_in(&mut uc, &state, base as u64, size as u64)
            .and_then(|()| uc.mem_write(base as u64, &headers))
            .map_err(|error| RunError::Unicorn("mapping ARM64 NTDLL and KERNEL32 headers", error))?;
    }

    // The first thread's stack, as large as the program's header asks
    // (#2587), where everything above leaves room for it.
    let taken: Vec<(u64, u64)> = process_shared.space.ranges().into_iter().map(|(start, last)| (start, last + 1)).collect();
    let stack = FirstStack::place(image.stack_header(), true, false, &taken)
        .ok_or(RunError::Unicorn("finding room in memory for the stack its header asks for", uc_error::NOMEM))?;
    map_in(&mut uc, &state, stack.low.into(), stack.size().into()).map_err(|error| RunError::Unicorn("mapping ARM64 guest stack", error))?;
    process_shared.data.lock().unwrap_or_else(|p| p.into_inner()).push((stack.low.into(), stack.end.into()));

    {
        let (major, minor, build) = syscalls.windows_version();
        let kuser = memory::SharedMemory::new(PAGE_SIZE as usize).ok_or(RunError::Unicorn("mapping ARM64 KUSER_SHARED_DATA", uc_error::NOMEM))?;
        kuser.write_at(0, &memory::shared_user_data_for(crate::pe::IMAGE_FILE_MACHINE_ARM64, major, minor, build));
        let mut cursor = state.borrow().cursor.ok_or(RunError::Unicorn("mapping ARM64 KUSER_SHARED_DATA", uc_error::ARG))?;
        if !process_shared.space.map_memory(&mut uc, &mut cursor, memory::SHARED_USER_DATA as u64, PAGE_SIZE as u64, kuser.clone(), 0) {
            return Err(RunError::Unicorn("mapping ARM64 KUSER_SHARED_DATA", uc_error::MAP));
        }
        state.borrow_mut().cursor = Some(cursor);
        process_shared.shared_clock.bind(kuser, 0, syscalls.shared_clock());
    }

    map_in(&mut uc, &state, TIB_BASE as u64, TEB64_SIZE as u64)
        .map_err(|error| RunError::Unicorn("mapping ARM64 TEB", error))?;
    init_teb64(&mut uc, TIB_BASE, stack.end, stack.low, syscalls.process_id(), first_thread)?;

    let thunks = crate::thunk::region_size(iat.thunk_count() + 1);
    let thunk_end = THUNK_BASE + thunks as u32;
    map_in(&mut uc, &state, THUNK_BASE as u64, thunks)
        .map_err(|error| RunError::Unicorn("mapping ARM64 IAT thunks", error))?;
    let page = crate::thunk::Width::Arm64.page();
    for at in (THUNK_BASE..thunk_end).step_by(PAGE_SIZE as usize) {
        uc.mem_write(at as u64, &page)
            .map_err(|error| RunError::Unicorn("writing ARM64 IAT thunks", error))?;
    }
    {
        let mut ranges = process_shared.code.lock().unwrap_or_else(|p| p.into_inner());
        ranges.push((THUNK_BASE as u64, thunk_end as u64));
        ranges.push((SENTINEL_BASE as u64, (SENTINEL_BASE + PAGE_SIZE) as u64));
        ranges.push((
            memory::NTDLL_HANDLE as u64,
            (memory::KERNEL32_HANDLE64 + memory::KERNEL32_SIZE64) as u64,
        ));
        if process_shared.space.keeps_data_from_running() {
            if let Some(mut cur) = state.borrow().cursor {
                for &(start, end) in ranges.iter() {
                    process_shared.space.allow_execute(&mut uc, &mut cur, start, end);
                }
            }
        }
    }

    let thread_return = process.entry_point(KERNEL_DLL, THREAD_RETURN).unwrap_or(0);
    let initial_sp = stack.top() & !0xF;
    uc.reg_write(Reg::SP, initial_sp as u64)
        .map_err(|error| RunError::Unicorn("initialising ARM64 SP", error))?;
    uc.reg_write(Reg::X29, 0)
        .map_err(|error| RunError::Unicorn("initialising ARM64 FP", error))?;
    uc.reg_write(Reg::X30, thread_return as u64)
        .map_err(|error| RunError::Unicorn("initialising ARM64 LR", error))?;

    {
        let mut initial_state = state.borrow_mut();
        initial_state.pump = pump;
        initial_state.dispatcher = process.entry_point(KERNEL_DLL, EXCEPTION_DISPATCHER).unwrap_or(0);
        initial_state.thread_return = thread_return;
        initial_state.running = vec![first_thread];
    }

    let templates = tls_templates(process, &mut uc);
    *process_shared.tls_templates.lock().unwrap_or_else(|p| p.into_inner()) = templates.clone().into();
    install_tls(&mut uc, &state, &templates, TIB_BASE)
        .map_err(|error| RunError::Unicorn("setting up ARM64 thread-local storage", error))?;
    process_shared.tibs().push((first_thread, TIB_BASE));

    let (code_trace, trace_code) = install_hooks(&mut uc, &state, iat, syscalls.clone(), thunk_end)?;
    state.borrow_mut().recipe = Some(Rc::new(Recipe {
        iat: iat.clone(),
        syscalls: syscalls.clone(),
        thunk_end,
    }));

    {
        let mut memory = Arm64GuestMemory { uc: &mut uc, run: Some(&state) };
        if let Some(code) = syscalls.starting(&mut memory) {
            state.borrow_mut().exit_code = Some(code);
        }
        refresh_shared_clock(&state);
    }
    // (Changed meanwhile by another process's SetThreadContext, #1108.)
    let first_entry = syscalls.first_entry(u64::from(image.entry_va())) as u32;

    // (Each DLL's TLS callbacks first, then its DllMain, #2003; then None:
    // it is initialised.)
    for (module, call) in crate::loader::init_order(&process.modules)
        .into_iter()
        .map(|index| &process.modules[index])
        .flat_map(|module| crate::loader::attach_calls(module).into_iter().map(Some).chain([None]).map(move |call| (module, call)))
    {
        if state.borrow().exit_code.is_some() {
            continue;
        }
        const SYSTEM_DLLS: &[&str] = &[
            "kernel32.dll",
            "user32.dll",
            "gdi32.dll",
            "advapi32.dll",
            "comctl32.dll",
            "shell32.dll",
            "comdlg32.dll",
        ];
        if SYSTEM_DLLS.iter().any(|name| module.name.eq_ignore_ascii_case(name)) && !syscalls.runs_system_dll_entry(&module.name) {
            continue;
        }
        let Some(call) = call else {
            syscalls.dll_initialised(module.image.image_base);
            continue;
        };
        let frame = (stack.top() - 0x40) & !0xF;
        uc.reg_write(Reg::SP, frame as u64)
            .and_then(|()| uc.reg_write(Reg::X0, module.image.image_base as u64))
            .and_then(|()| uc.reg_write(Reg::X1, 1))
            .and_then(|()| uc.reg_write(Reg::X2, 0))
            .and_then(|()| uc.reg_write(Reg::X29, 0))
            .and_then(|()| uc.reg_write(Reg::X30, SENTINEL_BASE as u64))
            .and_then(|()| uc.reg_write(Reg::X18, TIB_BASE as u64))
            .map_err(|error| RunError::Unicorn("building ARM64 DllMain frame", error))?;
        if let Err(error) = emulate(
            &mut uc,
            &state,
            call,
            SENTINEL_BASE,
            TIMEOUT_SECONDS * SECOND_SCALE,
            MAX_INSTRUCTIONS,
        ) {
            if let Some(error) = &state.borrow().error {
                return Err(RunError::Guest(error.clone()));
            }
            return Err(RunError::Unicorn("running ARM64 DllMain", error));
        }
        if let Some(error) = &state.borrow().error {
            return Err(RunError::Guest(error.clone()));
        }
    }
    // The user APCs the DllMains queued to the thread (#1999).
    if state.borrow().exit_code.is_none() {
        let _ = uc.reg_write(Reg::SP, ((stack.top() - 0x40) & !0xF) as u64);
        let mut memory = Arm64GuestMemory { uc: &mut uc, run: Some(&state) };
        syscalls.dlls_initialised(&mut memory);
        // (One of them ended the thread, #2655.)
        end_terminated(&mut uc, &state);
    }

    let _ = uc.reg_write(Reg::SP, initial_sp as u64);
    let _ = uc.reg_write(Reg::X29, 0);
    let _ = uc.reg_write(Reg::X30, thread_return as u64);
    let _ = uc.reg_write(Reg::X18, TIB_BASE as u64);
    // As on Windows, the first thread starts in
    // kernel32!BaseThreadInitThunk(TRUE, entry point, PEB) (#140): its
    // ARM64 code calls the entry point and ends the thread with what it
    // returns.
    let mut entry = first_entry;
    let thunk = {
        let mut memory = Arm64GuestMemory { uc: &mut uc, run: Some(&state) };
        syscalls.thread_start(&mut memory)
    };
    if let Some(thunk) = thunk {
        // The PEB, from the TEB (X18 + 0x60).
        let peb = uc.mem_read_as_vec(TIB_BASE as u64 + 0x60, 8).ok().map(|b| u64::from_le_bytes(b[..8].try_into().unwrap_or_default()));
        let first = super::syscall::first_thread_arm64(initial_sp as u64, entry as u64, peb.unwrap_or(0));
        let [x0, x1, x2] = first.registers;
        for (register, value) in [(Reg::SP, first.sp), (Reg::X0, x0), (Reg::X1, x1), (Reg::X2, x2)] {
            uc.reg_write(register, value).map_err(|error| RunError::Unicorn("initialising the first ARM64 thread", error))?;
        }
        entry = thunk as u32;
    }
    uc.reg_write(Reg::PC, entry as u64)
        .map_err(|error| RunError::Unicorn("setting ARM64 entry PC", error))?;

    Ok(Process {
        uc,
        state,
        code_trace,
        trace_code,
        entry,
        started: false,
    })
}
