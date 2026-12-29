//! Building an engine for a process: memory mapped, registers set, hooks installed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn build<'a>(
    process: &Image,
    syscalls: Rc<dyn SystemCalls>,
    pump: Option<Box<dyn FnMut(bool) + 'a>>,
) -> Result<X86Process<'a>, RunError> {
    let image = process.main();
    let iat = &process.iat;

    let x64 = image.is64;
    // Another process may share memory with this one (#2418).
    host_atomics();
    let mut uc = Unicorn::new(Arch::X86, if x64 { Mode::MODE_64 } else { Mode::MODE_32 })
        .map_err(|error| RunError::Unicorn("creating the CPU", error))?;
    hide_sse42(&mut uc, x64).map_err(|error| RunError::Unicorn("hooking CPUID", error))?;
    // OTW_PARALLEL_THREADS=1: a program's threads each get a CPU and a
    // host thread of their own (otherwise they take turns on one); a
    // 32-bit program's too since #395, as on bare metal (#373).
    let parallel = parallel_threads();
    // Threads that take turns on this CPU do so after a time slice too,
    // not only where they make calls (#1107).
    start_slice(&uc, if parallel { 0 } else { insn_slice() });
    let process_shared = ProcessShared::new(parallel);
    stall_watchdog(&process_shared);
    mem_report(&process_shared, &process.command_line);
    // Loading holds the subsystem lock (except while guest code runs).
    let _hold = super::lock::Hold::new(&process_shared.lock);
    let state = Rc::new(RefCell::new(RunState::new(process_shared.clone())));
    // Data must not run as code (DEP), as Windows decides by default.
    let dep = std::env::var("OTW_DEP").unwrap_or_default();
    if super::pe::dep_for(&dep, x64, image.dll_characteristics()) {
        process_shared.space.keep_data_from_running();
    }
    state.borrow_mut().denied_fetch = process_shared.space.install_dep(&mut uc).map_err(|error| RunError::Unicorn("keeping data from running", error))?;
    state.borrow_mut().subsystem = Some(syscalls.clone());
    // The first thread's id, system-wide (#86).
    let first_thread = syscalls.first_thread_id();
    process_shared.first_thread.store(first_thread, Ordering::SeqCst);
    super::space::register_process(syscalls.process_id(), &process_shared.space);
    {
        let cursor = process_shared.space.attach(&mut uc);
        process_shared.space.register(cursor, uc.get_handle() as usize, state.borrow().flags.clone());
        state.borrow_mut().cursor = Some(cursor);
        state.borrow_mut().x64 = x64;
        state.borrow_mut().large_address_aware = !x64 && image.large_address_aware();
        if x64 {
            // A 64-bit process's memory below 4 GiB is one range of host
            // memory every CPU maps once (allocating is then bookkeeping).
            process_shared.space.set_pool(&mut uc, POOL_START, POOL_END);
        }
    }

    for module in &process.modules {
        if let Some(high) = module.image.high_base() {
            // Linked without relocations above 4 GiB (#129): the same
            // memory at its preferred base, where it runs, and at a low
            // address (`link_base::low_view`), where OTW (which reads
            // guest memory through 32-bit addresses) finds it.
            let low = module.image.image_base as u64;
            let size = align_up(module.memory.len() as u32, PAGE_SIZE) as u64;
            let memory = memory::SharedMemory::new(size as usize).ok_or(RunError::Unicorn("mapping guest image", uc_error::NOMEM))?;
            // SAFETY: the new memory is `size` bytes, at least the image's.
            unsafe { std::ptr::copy_nonoverlapping(module.memory.as_ptr(), memory.pointer(0), module.memory.len()) };
            let (space, mut cursor) = {
                let state = state.borrow();
                (state.process.space.clone(), state.cursor.ok_or(RunError::Unicorn("mapping guest image", uc_error::ARG))?)
            };
            if !space.map_memory(&mut uc, &mut cursor, low, size, memory.clone(), 0) || !space.map_memory(&mut uc, &mut cursor, high, size, memory, 0) {
                return Err(RunError::Unicorn("mapping guest image above 4 GiB", uc_error::MAP));
            }
            continue;
        }
        let image_start = align_down(module.image.image_base, PAGE_SIZE);
        let image_end = align_up(
            module
                .image
                .image_base
                .wrapping_add(module.memory.len() as u32),
            PAGE_SIZE,
        );
        map_in(&mut uc, &state, image_start as u64,
            (image_end - image_start) as u64)
        .map_err(|error| RunError::Unicorn("mapping guest image", error))?;
        uc.mem_write(module.image.image_base as u64, &module.memory)
            .map_err(|error| RunError::Unicorn("writing guest image", error))?;
    }

    map_in(&mut uc, &state, SENTINEL_BASE as u64, PAGE_SIZE as u64)
        .map_err(|error| RunError::Unicorn("mapping DllMain sentinel", error))?;
    uc.mem_write(SENTINEL_BASE as u64, &[0xC3])
        .map_err(|error| RunError::Unicorn("writing DllMain sentinel", error))?;
    uc.mem_write(YIELD_ADDRESS as u64, &[0xC3])
        .map_err(|error| RunError::Unicorn("writing yield address", error))?;
    uc.mem_write(THREAD_STOP as u64, &[0xC3])
        .map_err(|error| RunError::Unicorn("writing thread stop address", error))?;

    // The heap's range, except where a program image already lies in it.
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
                .map_err(|error| RunError::Unicorn("mapping guest heap", error))?;
        }
        cursor = cursor.max(end);
    }
    if x64 {
        map_in(&mut uc, &state, memory::HEAP64_EXTRA_BASE as u64, memory::HEAP64_EXTRA_SIZE as u64)
            .map_err(|error| RunError::Unicorn("mapping the 64-bit heap", error))?;
        // NTDLL's and KERNEL32's headers; the rest of their images is for
        // the subsystem's exports and their stubs (see
        // `win32::nt::ntdll_exports`).
        for (base, size, headers) in memory::system_images64() {
            map_in(&mut uc, &state, base as u64, size as u64)
                .and_then(|()| uc.mem_write(base as u64, &headers))
                .map_err(|error| RunError::Unicorn("mapping NTDLL's and KERNEL32's headers", error))?;
        }
    } else {
        // A 32-bit process's NTDLL, KERNEL32 and KERNELBASE: headers at
        // their handles.
        for (base, size, headers) in memory::system_images32_for(image.large_address_aware()) {
            map_in(&mut uc, &state, base as u64, size as u64)
                .and_then(|()| uc.mem_write(base as u64, &headers))
                .map_err(|error| RunError::Unicorn("mapping NTDLL's and KERNEL32's headers", error))?;
        }
    }
    // The first thread's stack, as large as the program's header asks
    // (#2587), where everything above leaves room for it.
    let taken: Vec<(u64, u64)> = process_shared.space.ranges().into_iter().map(|(start, last)| (start, last + 1)).collect();
    let stack = FirstStack::place(image.stack_header(), x64, image.large_address_aware(), &taken)
        .ok_or(RunError::Unicorn("finding room in memory for the stack its header asks for", uc_error::NOMEM))?;
    map_in(&mut uc, &state, stack.low.into(), stack.size().into()).map_err(|error| RunError::Unicorn("mapping guest stack", error))?;
    process_shared.data.lock().unwrap_or_else(|p| p.into_inner()).push((stack.low.into(), stack.end.into()));
    // KUSER_SHARED_DATA, as the bare-metal kernel maps it, with the
    // Windows version the program is told.
    {
        let (major, minor, build) = syscalls.windows_version();
        map_in(&mut uc, &state, memory::SHARED_USER_DATA as u64, PAGE_SIZE as u64)
            .and_then(|()| uc.mem_write(memory::SHARED_USER_DATA as u64, &memory::shared_user_data(major, minor, build)))
            .map_err(|error| RunError::Unicorn("mapping KUSER_SHARED_DATA", error))?;
    }

    map_in(&mut uc, &state, TIB_BASE as u64, if x64 { TEB64_SIZE } else { TIB_SIZE } as u64)
        .map_err(|error| RunError::Unicorn("mapping guest TIB", error))?;
    if x64 {
        init_teb64(&mut uc, TIB_BASE, stack.end, stack.low, syscalls.process_id(), first_thread)?;
    } else {
        // Win95 TIB: a terminated SEH chain, stack bounds and a pointer to the TIB
        // itself. MFC's CRT and SEH prologues consult all four during startup.
        // KERNEL32's private state helpers compare FS:[0] with -1 and skip the
        // registration-record walk only when the chain head is the real terminator.
        let tib_init = [
            (0u32, u32::MAX),
            (4, stack.end),
            (8, stack.low),
            // Win95 KERNEL32's private 16-bit thunk allocator pops blocks from
            // FS:[0x10]. It expects a linked list of mapped free blocks, not zero.
            (0x10, LOCAL_HANDLE_LIST_BASE),
            (0x18, TIB_BASE),
            // FS:[0x30] (NT's PEB): a zeroed block. MSHTML's allocator reads
            // flags from it; KERNEL32's own code must not find the PDB there.
            (0x30, WIN95_STATE_BASE + 0x3000),
            // Win95 heap helpers load GS from FS:[0x0c] and test flag bits at
            // GS:[0x16]. Point GS at the synthetic state page, whose flags stay
            // zero so the simple (non-thunking) allocation path is used.
            (0x0c, GS_SELECTOR),
            // DeallocationStack: the stack's bottom (#2073).
            (super::layout::TIB32_DEALLOCATION_STACK as u32, stack.low),
        ];
        // NT's ClientId at 0x20/0x24 for a program told it runs on NT (#112).
        let nt = syscalls.windows_version().0 >= 5;
        let client_id = super::layout::tib32_client_id(nt, syscalls.process_id(), first_thread).into_iter().flatten().map(|(offset, value)| (offset as u32, value));
        for (offset, value) in tib_init.into_iter().chain(client_id) {
            uc.mem_write((TIB_BASE + offset) as u64, &value.to_le_bytes())
                .map_err(|error| RunError::Unicorn("initialising guest TIB", error))?;
        }

        // Unicorn 2.1.5 ignores FS_BASE writes in 32-bit mode, so install a small
        // GDT and load FS with a selector whose descriptor bases it at TIB_BASE.
        map_in(&mut uc, &state, GDT_BASE as u64, GDT_SIZE as u64)
            .map_err(|error| RunError::Unicorn("mapping guest GDT", error))?;
        uc.mem_write(GDT_BASE as u64, &gdt32(TIB_BASE))
            .map_err(|error| RunError::Unicorn("writing guest GDT", error))?;
        load_segments32(&mut uc, GDT_BASE).map_err(|error| RunError::Unicorn("initialising guest segment selectors", error))?;
    }

    let thunk_end = align_up(
        THUNK_BASE.wrapping_add((iat.thunk_count() as u32 + 1) * 4),
        PAGE_SIZE,
    );
    let thunk_size = thunk_end - THUNK_BASE;
    map_in(&mut uc, &state, THUNK_BASE as u64, thunk_size as u64)
        .map_err(|error| RunError::Unicorn("mapping IAT thunks", error))?;
    uc.mem_write(THUNK_BASE as u64, &vec![0xC3; thunk_size as usize])
        .map_err(|error| RunError::Unicorn("writing IAT thunks", error))?;
    {
        // Leaf functions the subsystem has machine code for are bound to
        // that code, after the thunks (outside the range calls are caught in).
        let mut code = Vec::new();
        let mut bindings = Vec::new();
        let mut placed: std::collections::HashMap<&'static [u8], u32> = std::collections::HashMap::new();
        for entry in iat.entries.iter().filter(|entry| entry.slot_va != 0) {
            let Some(native) = syscalls.native(x64, &entry.dll, &entry.name) else {
                continue;
            };
            // Code with a slow path is placed once for each import (it
            // jumps to that import's thunk).
            let place = |code: &mut Vec<u8>| {
                let at = thunk_end + code.len() as u32;
                code.extend_from_slice(&super::syscall::placed(native, at as u64, entry.thunk_va as u64));
                code.resize((code.len() + 15) & !15, 0xCC);
                at
            };
            let at = if native.slow { place(&mut code) } else { *placed.entry(native.code).or_insert_with(|| place(&mut code)) };
            syscalls.native_placed(native, at as u64);
            bindings.push((entry.slot_va, at));
        }
        {
            let mut ranges = process_shared.code.lock().unwrap_or_else(|p| p.into_inner());
            ranges.push((THUNK_BASE as u64, thunk_end as u64 + align_up(code.len() as u32, PAGE_SIZE) as u64));
            ranges.push((SENTINEL_BASE as u64, (SENTINEL_BASE + PAGE_SIZE) as u64));
            // OTW's own code may always run (the thunks' hook and the
            // sentinels redirect execution, which must not stop there).
            if process_shared.space.keeps_data_from_running() {
                if let Some(mut cursor) = state.borrow().cursor {
                    for &(start, end) in ranges.iter() {
                        process_shared.space.allow_execute(&mut uc, &mut cursor, start, end);
                    }
                }
            }
        }
        if !code.is_empty() {
            map_in(&mut uc, &state, thunk_end as u64, align_up(code.len() as u32, PAGE_SIZE) as u64)
                .and_then(|()| uc.mem_write(thunk_end as u64, &code))
                .map_err(|error| RunError::Unicorn("writing native leaf functions", error))?;
            let slot_size = if x64 { 8 } else { 4 };
            for (slot, at) in bindings {
                uc.mem_write(slot as u64, &(at as u64).to_le_bytes()[..slot_size])
                    .map_err(|error| RunError::Unicorn("binding native leaf functions", error))?;
            }
        }
    }

    if !x64 {
        init_win95_state(process, &mut uc, &state)?;
    }

    let thread_return = process.entry_point(KERNEL_DLL, THREAD_RETURN).unwrap_or(0);
    let initial_sp = if x64 {
        // As if called: the entry point returns to the thread-end thunk,
        // with the stack 16-byte aligned before the call.
        let sp = (stack.top() & !0xF) - 8;
        uc.mem_write(sp as u64, &(thread_return as u64).to_le_bytes())
            .map_err(|error| RunError::Unicorn("initialising the stack", error))?;
        sp
    } else {
        stack.top()
    };
    uc.reg_write(Reg::ESP, initial_sp as u64)
        .map_err(|error| RunError::Unicorn("initialising ESP", error))?;
    uc.reg_write(Reg::EBP, 0)
        .map_err(|error| RunError::Unicorn("initialising EBP", error))?;
    // The x87 state a Windows process starts with: every exception masked,
    // 53-bit precision, round to nearest. C runtimes check these masks and
    // raise floating-point exceptions for any that are clear.
    uc.reg_write(Reg::FPCW, 0x027F)
        .map_err(|error| RunError::Unicorn("initialising the FPU control word", error))?;
    // And every x87 register empty (Unicorn starts them valid; an
    // interpreter that checks the stack (OTW_X86EMU) would overflow it).
    uc.reg_write(Reg::FPTAG, 0xFFFF)
        .map_err(|error| RunError::Unicorn("initialising the FPU tag word", error))?;
    // SSE's the same: every exception masked (Unicorn starts at 0, which
    // it does not raise #XM for; an interpreter that does would).
    uc.reg_write(Reg::MXCSR, 0x1F80)
        .map_err(|error| RunError::Unicorn("initialising MXCSR", error))?;

    {
        let mut initial_state = state.borrow_mut();
        initial_state.pump = pump;
        initial_state.dispatcher = process
            .entry_point(KERNEL_DLL, EXCEPTION_DISPATCHER)
            .unwrap_or(0);
        initial_state.thread_return = thread_return;
        initial_state.running = vec![first_thread];
    }
    let templates = tls_templates(process, &mut uc);
    *process_shared.tls_templates.lock().unwrap_or_else(|p| p.into_inner()) = templates.clone().into();
    install_tls(&mut uc, &state, &templates, TIB_BASE, x64)
        .map_err(|error| RunError::Unicorn("setting up thread-local storage", error))?;
    process_shared.tibs().push((first_thread, TIB_BASE));

    let (code_trace, trace_code) = install_hooks(&mut uc, &state, iat, syscalls.clone(), thunk_end)?;
    let large_address_aware = state.borrow().large_address_aware;
    state.borrow_mut().recipe = Some(Rc::new(Recipe { iat: iat.clone(), syscalls: syscalls.clone(), thunk_end, x64, large_address_aware }));
    {
        // Created suspended: it waits here, loaded, to be resumed.
        let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
        if let Some(code) = syscalls.starting(&mut memory) {
            // Ended before it ran (its creator gave up on it): none of
            // its code runs.
            state.borrow_mut().exit_code = Some(code);
        }
    }
    // (Changed meanwhile by another process's SetThreadContext, #1108.)
    let first_entry = syscalls.first_entry(image.start_va());

    // Real MFC DLLs initialise their global state in DllMain. Call it with
    // DLL_PROCESS_ATTACH before handing control to the executable. DllMain is
    // stdcall(HMODULE, DWORD, LPVOID); returning lands on the sentinel `ret`.
    // The LPVOID: the first thread's CONTEXT, at the stack's top (#1999).
    let attach = u64::from(stack.top()) - crate::loader::ATTACH_CONTEXT_SPACE;
    uc.mem_write(attach, &crate::loader::attach_context(x64, u64::from(image.start_va())))
        .map_err(|error| RunError::Unicorn("writing DllMain context", error))?;
    let frame = attach - if x64 { 0x48 } else { 0x40 };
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
        // Win95 system DLL PE entry points are not ordinary DllMains: KERNEL32
        // in particular expects a private loader initialisation block. Calling
        // them with documented DllMain arguments leaves internal tables null
        // and faults. Their exports are still genuine; only these loader-
        // private hooks are skipped.
        const SYSTEM_DLLS: &[&str] = &[
            "kernel32.dll",
            "user32.dll",
            "gdi32.dll",
            "advapi32.dll",
            "comctl32.dll",
            "shell32.dll",
            "comdlg32.dll",
        ];
        if SYSTEM_DLLS
            .iter()
            .any(|name| module.name.eq_ignore_ascii_case(name))
            && !syscalls.runs_system_dll_entry(&module.name)
        {
            continue;
        }
        let Some(call) = call else {
            syscalls.dll_initialised(module.image.image_base);
            continue;
        };
        let writes = if x64 {
            // x64: the arguments in RCX, RDX, R8; a 64-bit return address
            // with the callee's shadow space above it.
            uc.mem_write(frame, &(SENTINEL_BASE as u64).to_le_bytes())
                .and_then(|()| uc.reg_write(Reg::RCX, module.image.image_base as u64))
                .and_then(|()| uc.reg_write(Reg::RDX, 1))
                .and_then(|()| uc.reg_write(Reg::R8, attach))
        } else {
            uc.mem_write(frame, &SENTINEL_BASE.to_le_bytes())
                .and_then(|()| uc.mem_write(frame + 4, &module.image.image_base.to_le_bytes()))
                .and_then(|()| uc.mem_write(frame + 8, &1u32.to_le_bytes()))
                .and_then(|()| uc.mem_write(frame + 12, &(attach as u32).to_le_bytes()))
        };
        if let Err(error) = writes {
            return Err(RunError::Unicorn("building DllMain frame", error));
        }
        if let Err(error) = uc.reg_write(Reg::ESP, frame) {
            return Err(RunError::Unicorn("setting DllMain stack", error));
        }
        if let Err(error) = emulate(&mut uc, &state, call, SENTINEL_BASE, TIMEOUT_SECONDS * SECOND_SCALE, MAX_INSTRUCTIONS) {
            if let Some(error) = &state.borrow().error {
                return Err(RunError::Guest(error.clone()));
            }
            if trace_code {
                eprintln!("last instructions before DllMain emulation error:");
                for line in code_trace.borrow().iter() {
                    eprintln!("{line}");
                }
            }
            return Err(RunError::Unicorn("running DllMain", error));
        }
        if let Some(error) = &state.borrow().error {
            return Err(RunError::Guest(error.clone()));
        }
    }
    // The user APCs the DllMains queued to the thread (#1999).
    if state.borrow().exit_code.is_none() {
        let _ = uc.reg_write(Reg::ESP, frame);
        let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
        syscalls.dlls_initialised(&mut memory);
        // (One of them ended the thread, #2655.)
        end_terminated(&mut uc, &state);
    }

    let _ = uc.reg_write(Reg::ESP, stack.top().into());
    let _ = uc.reg_write(Reg::EBP, 0);
    // As on Windows, the first thread starts in
    // kernel32!BaseThreadInitThunk(TRUE, entry point, PEB) when the
    // subsystem has it (#115): it calls the entry point and ends the
    // thread with what it returns.
    // (A program mapped at its preferred base above 4 GiB starts there.)
    let mut entry = first_entry;
    let thunk = {
        let mut memory = UnicornGuestMemory { uc: &mut uc, run: Some(&state) };
        syscalls.thread_start(&mut memory)
    };
    if let Some(thunk) = thunk {
        // The PEB, from the thread block (GS:[0x60], FS:[0x30]).
        let peb = if x64 {
            uc.mem_read_as_vec(TIB_BASE as u64 + 0x60, 8).ok().map(|b| u64::from_le_bytes(b[..8].try_into().unwrap_or_default()))
        } else {
            uc.mem_read_as_vec(TIB_BASE as u64 + 0x30, 4).ok().map(|b| u32::from_le_bytes(b[..4].try_into().unwrap_or_default()) as u64)
        };
        let first = super::syscall::first_thread(x64, stack.top().into(), thread_return as u64, entry, peb.unwrap_or(0));
        for (va, bytes) in &first.stack {
            uc.mem_write(*va, bytes).map_err(|error| RunError::Unicorn("initialising the stack", error))?;
        }
        let [rcx, rdx, r8] = first.registers;
        let registers = if x64 { [(Reg::RCX, rcx), (Reg::RDX, rdx), (Reg::R8, r8)] } else { [(Reg::ECX, rcx), (Reg::EDX, rdx), (Reg::EAX, 0)] };
        for (register, value) in [(Reg::ESP, first.sp)].into_iter().chain(registers) {
            uc.reg_write(register, value).map_err(|error| RunError::Unicorn("initialising the first thread", error))?;
        }
        entry = thunk as u64;
    }
    if let Err(error) = uc.reg_write(if x64 { Reg::RIP } else { Reg::EIP }, entry) {
        return Err(RunError::Unicorn("resetting entry EIP", error));
    }
    Ok(X86Process {
        uc,
        state,
        code_trace,
        trace_code,
        entry,
        started: false,
    })
}
