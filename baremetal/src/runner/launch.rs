//! Starting programs: the launcher behind `CreateProcess` and a process's whole run.

use super::*;

/// Starts the programs a program creates (`CreateProcess`), as on Linux
/// (`vm::NestedLauncher`): each runs alongside its parent, as a task of
/// its own (on the CPU the scheduler gives it), and the call returns at
/// once (see `otw_vm::win32::spawn`).
pub(super) struct KernelLauncher;

impl KernelLauncher {
    pub(super) fn install(shared: &Rc<RefCell<SharedState>>) {
        shared.borrow_mut().launcher = otw_vm::win32::LauncherSlot(Some(Rc::new(KernelLauncher)));
    }
}

impl otw_vm::win32::Launcher for KernelLauncher {
    fn start(&self, parent: &otw_vm::win32::ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: otw_vm::win32::LaunchOptions) -> Result<u32, String> {
        use otw_vm::win32::spawn;
        if options.detached {
            // As if started from the desktop (`explorer.exe program`:
            // Explorer starts, and the shell says so of a program made for
            // another processor).
            let path = String::from_utf8_lossy(path).into_owned();
            let name = String::from(path.rsplit('\\').next().unwrap_or(&path));
            let token = parent.shared.borrow_mut().pending_token.take();
            // Its arguments: the command line after the program.
            let line = String::from_utf8_lossy(command_line).into_owned();
            let line = line.trim_start();
            let arguments = match line.strip_prefix('"') {
                Some(quoted) => quoted.find('"').map_or("", |end| &quoted[end + 1..]),
                None => line.find(' ').map_or("", |end| &line[end..]),
            };
            let start = otw_vm::shell::launch::StartInfo { show: options.show, link: options.link.clone() };
            crate::desktop::launch_with(&path, &name, arguments.trim_start(), token, start);
            return Ok(0);
        }
        // A program made for another processor (an ARM64 one on x64,
        // #1315) is refused here, not started to fail unseen: the call
        // fails with ERROR_BAD_EXE_FORMAT, as on Windows.
        if let Err(why) = spawn::refuse_other_machine(path) {
            log!("OTW kernel: {why}");
            return Err(why);
        }
        let child64 = spawn::child_is64(path, &options)?;
        let helper = spawn::is_helper(parent, child64, &options);
        let parent_pid = parent.shared.borrow().pid;
        let mut child = spawn::prepare(parent, path, command_line, directory, options, helper);
        let pid = child.pid;
        log!("OTW kernel: process {pid:#x} starts alongside {parent_pid:#x}: {}", String::from_utf8_lossy(command_line));
        crate::sched::spawn(move || {
            let shared = child.state();
            KernelLauncher::install(&shared);
            // Created suspended: it waits to be resumed once loaded
            // (`SystemCalls::starting`, in run_process).
            let path = String::from_utf8_lossy(&child.path).into_owned();
            let command_line = String::from_utf8_lossy(&child.command_line).into_owned();
            let (ended, shared) = run_process(shared, &path, &command_line, &child.directory);
            if let Ended::Failed(why) = &ended {
                log!("OTW kernel: process {pid:#x} failed: {why}");
            }
            log!("OTW kernel: process {pid:#x} is gone, its memory freed (at {} ms)", apic::now_us() / 1000);
            show_crash(pid, if let Ended::Exited(code) = ended { Some(code) } else { None });
            spawn::ended(&shared, exit_code(&path, &ended));
            crate::sched::current().pid = 0;
            crate::load::forget(pid);
        });
        Ok(pid)
    }
}

/// While it lives, the running task loads a program no other task looks
/// into yet (`Task::loading`, #2853).
struct Loading;

impl Loading {
    fn new() -> Self {
        crate::sched::current().loading = true;
        Self
    }
}

impl Drop for Loading {
    fn drop(&mut self) {
        crate::sched::current().loading = false;
    }
}

/// How the program at `path` ends that no memory is left to start
/// (`what` there is none for): said on the desktop, with STATUS_NO_MEMORY
/// for who waits for it (#2853).
fn no_memory(path: &str, what: &str) -> Ended {
    let error = otw_vm::vm::StartError::NoMemory(what.into());
    log!("OTW kernel: {path}: {error}");
    if let Some((title, text)) = error.message(path) {
        crate::desktop::notify(title, text);
    }
    Ended::Crashed(otw_vm::kernel::contain::NO_MEMORY)
}

/// Load the program at `path` into a process whose Win32 state is
/// `shared`, and run it to the end; the state comes back with how it
/// ended.
///
/// Once the process runs, its runner holds every handle to its state the
/// first thread keeps (the state itself, the loaded image with its own),
/// and nothing else on this stack does: a process given up in the middle
/// of a call never unwinds this stack, and the thread that frees it drops
/// the runner in its place (`free_gone`, #370).
pub(super) fn run_process(shared: Rc<RefCell<SharedState>>, path: &str, command_line: &str, directory: &[u8]) -> (Ended, Rc<RefCell<SharedState>>) {
    let started = apic::now_us();
    // The task's time is the process's from here.
    crate::sched::current().pid = shared.borrow().pid;
    let loading = Loading::new();
    // Its threads get tasks of their own (and so other CPUs), or take
    // turns; the program is told of as many processors (#468).
    // (32-bit processes' too, #373.)
    let parallel = crate::thread_tasks::own_tasks(true, apic::cpu_count(), otw_vm::platform::env::var("OTW_PARALLEL_THREADS").ok().as_deref());
    let processors = crate::thread_tasks::processors(parallel, apic::cpu_count());
    shared.borrow_mut().processors = processors;
    // The registry's NUMBER_OF_PROCESSORS says the same (#435).
    otw_vm::win32::set_machine_processors(processors);
    // The DLLs it imports are searched for there too (#2963).
    if !directory.is_empty() {
        shared.borrow_mut().current_dir = directory.to_vec();
    }
    let vm = match Vm::from_drive(path.as_bytes(), command_line.as_bytes(), shared.clone()) {
        Ok(vm) => vm,
        Err(otw_vm::vm::StartError::Missing(missing)) => {
            let offered = super::runtime::offer(&missing, path, command_line, directory, &shared);
            return (offered.unwrap_or(Ended::Missing(missing)), shared);
        }
        Err(error @ otw_vm::vm::StartError::Conflicting(_)) => {
            log!("OTW kernel: {path}: {error}");
            if let Some((title, text)) = error.message(path) {
                crate::desktop::notify(title, text);
            }
            return (Ended::Crashed(otw_vm::kernel::link_base::STATUS_CONFLICTING_ADDRESSES), shared);
        }
        Err(otw_vm::vm::StartError::NoMemory(what)) => return (no_memory(path, &what), shared),
        Err(error) => return (Ended::Failed(format!("cannot load {path}: {error}")), shared),
    };
    if !directory.is_empty() {
        shared.borrow_mut().current_dir = directory.to_vec();
    }
    let image = vm.process_image();
    let main = image.main();
    if let Err(why) = Arch::supports_image(main) {
        return (Ended::Failed(String::from(why)), shared);
    }
    let x64 = main.is64;
    // An x86 or x64 program on the aarch64 kernel runs under the
    // interpreter (#1323, #1338); its threads run at once on several CPUs
    // as an ARM64 program's do (OTW_PARALLEL_THREADS): their locked
    // instructions are host atomics, loads and stores keep x86's order
    // (#1337, `otw_kernel::x86guest`).
    let (address_waiters, vectored_handlers, heap) = {
        let state = shared.borrow();
        (state.sync.address_waiters.clone(), state.nt.vectored_count.clone(), state.heap.same())
    };
    let pid = shared.borrow().pid;
    let mut runner = Runner {
        state: shared,
        space: AddressSpace::new(),
        x64,
        arm64_image: main.is_arm64(),
        large_address_aware: !x64 && main.large_address_aware(),
        entries: vm.iat().entries.clone(),
        lockless: vm.iat().entries.iter().map(|_| core::sync::atomic::AtomicU8::new(otw_vm::win32::lockless::UNKNOWN)).collect(),
        arg_counts: otw_vm::kernel::arg_counts::ArgCounts::new(),
        routes: otw_vm::kernel::routes::Routes::new(),
        address_waiters,
        vectored_handlers,
        heap,
        name: path.rsplit('\\').next().unwrap_or(path).into(),
        tags: RefCell::new(alloc::vec![0; vm.iat().entries.len()]),
        syscalls: Rc::new(vm.api_context().clone()),
        modules: vm.api_context().modules.clone(),
        dispatcher: image.entry_point(KERNEL_DLL, EXCEPTION_DISPATCHER).unwrap_or(0) as u64,
        thread_return: image.entry_point(KERNEL_DLL, THREAD_RETURN).unwrap_or(0) as u64,
        reserved: RefCell::new(Vec::new()),
        ended: RefCell::new(None),
        ended_flag: core::sync::atomic::AtomicBool::new(false),
        exit: core::sync::atomic::AtomicU32::new(0),
        exit_asked: core::sync::atomic::AtomicBool::new(false),
        pid,
        api_calls: Cell::new(0),
        counts: RefCell::new(alloc::collections::BTreeMap::new()),
        times: RefCell::new(alloc::collections::BTreeMap::new()),
        last_call: PerTask::new(),
        last_rsp: PerTask::new(),
        trace_status: otw_vm::platform::env::var("OTW_TRACE_STATUS").is_ok_and(|v| v != "0"),
        no_memory: otw_vm::platform::env::var("OTW_TEST_NO_MEMORY").ok().filter(|v| !v.is_empty()),
        panic_in: otw_vm::platform::env::var("OTW_TEST_PANIC").ok().filter(|v| !v.is_empty()),
        spin_in: otw_vm::platform::env::var("OTW_TEST_SPIN").ok().filter(|v| !v.is_empty()),
        threads: otw_vm::kernel::contain::Threads::new(),
        resume: PerTask::new(),
        resume_full: PerTask::new(),
        levels: PerTask::new(),
        running: RefCell::new(Vec::new()),
        waiting: RefCell::new(Vec::new()),
        next_thread: Cell::new(2),
        first_thread: Cell::new(1),
        signal: PerTask::new(),
        lock: otw_vm::kernel::lock::BigLock::new(),
        parallel,
        workers: RefCell::new(alloc::collections::BTreeMap::new()),
        in_call: RefCell::new(Vec::new()),
        tls: RefCell::default(),
        recent: RefCell::new(alloc::collections::VecDeque::new()),
        unmapped: RefCell::new(alloc::collections::VecDeque::new()),
        shared: RefCell::new(alloc::collections::BTreeMap::new()),
        committed: demand_zero::Committed::new(pid),
        shared_pages: RefCell::new(alloc::collections::BTreeMap::new()),
        code: Cell::new((0, 0)),
        data: RefCell::new(Vec::new()),
        thread_ranges: RefCell::new(alloc::collections::BTreeMap::new()),
        shared_clock: otw_vm::kernel::shared_clock::SharedClock::default(),
        vm,
    };
    let image = runner.vm.process_image();
    let main = image.main();
    // The first thread's id, system-wide (#86).
    runner.first_thread.set(runner.syscalls.first_thread_id());
    // Data must not run as code (DEP), as Windows decides by default.
    let dep = otw_vm::platform::env::var("OTW_DEP").unwrap_or_default();
    if otw_vm::kernel::pe::dep_for(&dep, x64, main.dll_characteristics()) && runner.space.keep_data_from_running() {
        log!("OTW kernel: {}", otw_vm::kernel::pe::dep_notice(path));
    }

    // The modules, where the loader placed them.
    for module in &image.modules {
        let base = module.image.image_base as u64;
        if let Some(high) = module.image.high_base() {
            // Linked without relocations above 4 GiB (#129): the same
            // frames at its preferred base, where it runs, and at a low
            // one (`link_base::low_view`), where the subsystem (32-bit
            // addresses) finds it.
            let size = (module.memory.len() as u64 + PAGE - 1) & !(PAGE - 1);
            let Some(section) = memory::SharedMemory::new(size as usize) else {
                return (no_memory(path, "no room for its image"), runner.state.clone());
            };
            // SAFETY: the new memory is `size` bytes, at least the image's.
            let written = module.memory.all(|at, bytes| unsafe {
                core::ptr::copy_nonoverlapping(bytes.as_ptr(), section.pointer(at), bytes.len());
                true
            });
            if !written {
                return (no_memory(path, "its image cannot be read"), runner.state.clone());
            }
            let physical = crate::paging::to_physical(section.pointer(0) as u64);
            if !runner.space.map_frames(base, physical, size) || !runner.space.map_frames(high, physical, size) {
                return (Ended::Failed(format!("cannot map {path} at {high:#x}")), runner.state.clone());
            }
            runner.reserve(base, size);
            runner.reserve(high, size);
            runner.shared.borrow_mut().insert(high, (size, Some(base), section));
            continue;
        }
        runner.reserve(base, module.memory.len() as u64);
        // The pages other processes of the file have too, each read when
        // one first touches it; then what is this one's own (its import
        // slots, its command line), each page of them a copy (#2853).
        let shared = module.memory.shared().is_none_or(|pages| runner.map_shared_pages(base, pages));
        if !shared || !module.memory.own().all(|(at, bytes)| runner.write(base + at as u64, bytes)) {
            return (no_memory(path, "no pages for its image"), runner.state.clone());
        }
    }
    if !Arch::write_thunks_and_sentinel(&runner) {
        return (no_memory(path, "no pages for the import thunks"), runner.state.clone());
    }
    // Heap, and (64-bit) the larger heap and NTDLL's headers.
    runner.reserve(memory::HEAP_BASE as u64, memory::HEAP_SIZE as u64);
    if x64 {
        runner.reserve(memory::HEAP64_EXTRA_BASE as u64, memory::HEAP64_EXTRA_SIZE as u64);
        for (base, size, headers) in memory::system_images64_for(main.machine) {
            runner.reserve(base as u64, size as u64);
            runner.write(base as u64, &headers);
        }
    } else {
        // A 32-bit process's NTDLL, KERNEL32 and KERNELBASE: headers at
        // their handles.
        for (base, size, headers) in memory::system_images32_for(main.large_address_aware()) {
            runner.reserve(base as u64, size as u64);
            runner.write(base as u64, &headers);
        }
    }
    // The first thread's stack, as large as the program's header asks
    // (#2587), where everything above leaves room for it. Reserved: its
    // pages are made when touched (`fault_in`).
    let Some(stack) = FirstStack::place(main.stack_header(), x64, runner.large_address_aware, &runner.reserved.borrow()) else {
        return (Ended::Failed(format!("no room in memory for the stack {path} asks for ({:#x} bytes)", main.stack_header().first())), runner.state.clone());
    };
    runner.reserve(stack.low.into(), stack.size().into());
    runner.data.borrow_mut().push((stack.low.into(), stack.end.into()));
    // KUSER_SHARED_DATA, with the Windows version the program is told.
    {
        let version = otw_vm::win32::unicode::os_version(runner.vm.api_context());
        let Some(kuser) = memory::SharedMemory::new(PAGE as usize) else {
            return (no_memory(path, "no page for shared user data"), runner.state.clone());
        };
        let machine = if cfg!(target_arch = "aarch64") { otw_vm::kernel::pe::IMAGE_FILE_MACHINE_ARM64 } else { otw_vm::kernel::pe::IMAGE_FILE_MACHINE_AMD64 };
        let mut page = memory::shared_user_data_for(machine, version.major, version.minor, version.build);
        // The machine's processor features (#1345): its ARM64 processor's
        // on the aarch64 kernel.
        if let Some(arm) = otw_vm::win32::arm_machine() {
            let features = memory::machine_features(Some(&arm.registers));
            otw_vm::kernel::processor::put_in_shared_user_data(&mut page, 12, features);
        }
        // SAFETY: `kuser` is `PAGE` bytes and `page` is at most `PAGE` bytes.
        unsafe { core::ptr::copy_nonoverlapping(page.as_ptr(), kuser.pointer(0), page.len().min(PAGE as usize)) };
        let physical = crate::paging::to_physical(kuser.pointer(0) as u64);
        if !runner.space.map_frames(memory::SHARED_USER_DATA as u64, physical, PAGE) {
            return (no_memory(path, "cannot map shared user data"), runner.state.clone());
        }
        runner.reserve(memory::SHARED_USER_DATA as u64, PAGE);
        runner.shared_clock = otw_vm::kernel::shared_clock::SharedClock::of_page(kuser, 0, otw_vm::win32::clock::shared_clock());
    }
    // The first thread's information block and its TLS.
    let tib = TIB_BASE as u64;
    runner.reserve(tib, if x64 { TEB64_SIZE } else { TIB_SIZE });
    if x64 {
        runner.init_teb64(tib, stack.end.into(), stack.low.into(), runner.first_thread.get());
        let peb = tib + 0x2000;
        runner.write(peb + 0x20, &(peb + 0x400).to_le_bytes());
        // LoaderLock: a critical section nobody holds (#1851).
        for (offset, value) in layout::peb64_loader_lock(peb) {
            runner.write(peb + offset, &value.to_le_bytes());
        }
        Arch::init_peb64(&runner, peb);
    } else {
        // The PEB in the TIB's page, its ProcessParameters an all-zero
        // RTL_USER_PROCESS_PARAMETERS after it (the UCRT reads its flags as
        // a program ends).
        let deallocation = layout::TIB32_DEALLOCATION_STACK as u64;
        for (offset, value) in [(0u64, u32::MAX), (4, stack.end), (8, stack.low), (0x18, TIB_BASE), (0x30, TIB_BASE + 0x800), (0x810, TIB_BASE + 0xC00), (deallocation, stack.low)] {
            runner.write(tib + offset, &value.to_le_bytes());
        }
        // NT's ClientId for a program told it runs on NT (#112).
        let nt = otw_vm::win32::unicode::os_version(runner.vm.api_context()).major >= 5;
        for (offset, value) in layout::tib32_client_id(nt, runner.syscalls.process_id(), runner.first_thread.get()).into_iter().flatten() {
            runner.write(tib + offset as u64, &value.to_le_bytes());
        }
    }
    *runner.tls.borrow_mut() = tls_templates(image, &runner).into();
    runner.install_tls(tib);

    // The entry point, returning to the thread's end.
    let entry = main.start_va();
    let top = u64::from(stack.top()) & !0xF;
    let mut regs = Box::new(Arch::init_thread_regs(&runner, x64, tib, top, entry, None, runner.thread_return));
    log!(
        "OTW kernel: running {path} ({}-bit, {} modules, {} imports) after {} ms of loading",
        if x64 { 64 } else { 32 },
        image.modules.len(),
        runner.entries.len(),
        (apic::now_us() - started) / 1000
    );
    // The process has its pages: the images go before it runs, all but
    // what its DLLs are called at (#2853).
    let attaches = otw_vm::kernel::loader::attaches(&image.modules);
    runner.vm.let_go_images();

    fn state_in_use(state: usize) -> bool {
        unsafe { &*(state as *const RefCell<SharedState>) }.try_borrow_mut().is_err()
    }
    runner.lock.set_in_use_check(state_in_use, Rc::as_ptr(&runner.state) as usize);
    // A thread giving the lock up in the middle of a call (a wait, a
    // callback) gets its own last error and thread id back with it (#103).
    otw_vm::win32::slow::keep_call_state(&runner.lock, Rc::as_ptr(&runner.state));
    // (Others look into it from here.)
    drop(loading);
    RUNNERS.lock().unwrap().push(&runner as *const Runner as usize);
    let on_desktop = crate::desktop::program_started(&runner.state, &runner.lock, path.rsplit('\\').next().unwrap_or(path), command_line);
    // In the subsystem (until program code runs).
    let hold = otw_vm::kernel::lock::Hold::new(&runner.lock);
    // Its memory, its thread block.
    runner.space.activate();
    runner.running.borrow_mut().push((runner.first_thread.get(), tib));
    runner.set_thread_block(tib);
    crate::sched::current().thread = runner.first_thread.get();
    crate::sched::settle();
    let thread_start = {
        // Created suspended: it waits here, loaded, to be resumed.
        let mut memory = NativeMemory { runner: &runner, regs: &mut *regs as *mut UserRegs };
        if let Some(code) = runner.syscalls.starting(&mut memory) {
            // Ended before it ran (its creator gave up on it).
            runner.end(Ended::Terminated(code));
        }
        runner.shared_clock.update(runner.syscalls.shared_clock());
        runner.syscalls.thread_start(&mut memory)
    };
    // (Changed meanwhile by another process's SetThreadContext, #1108.)
    let given = runner.syscalls.first_entry(entry);
    if given != entry && thread_start.is_none() {
        let mut full = Arch::to_full_registers(&regs);
        if runner.arm64() {
            full.arm64_pc = given;
        } else {
            full.rip = given;
        }
        Arch::from_full_registers(&mut regs, &full, tib, true);
    }
    let entry = given;
    if let Some(thunk) = thread_start {
        // As on Windows, the first thread starts in
        // kernel32!BaseThreadInitThunk(TRUE, entry point, PEB) (#115).
        let peb = if x64 {
            runner.read(tib + 0x60, 8).map(|b| u64::from_le_bytes(b[..8].try_into().unwrap_or_default()))
        } else {
            runner.read(tib + 0x30, 4).map(|b| u32::from_le_bytes(b[..4].try_into().unwrap_or_default()) as u64)
        };
        let mut full = Arch::to_full_registers(&regs);
        if runner.arm64() {
            // X0, X1, X2; LR stays the thread-end thunk (#140).
            let first = otw_vm::kernel::syscall::first_thread_arm64(top, entry, peb.unwrap_or(0));
            full.arm64_pc = thunk;
            full.arm64_sp = first.sp;
            full.arm64_x[..3].copy_from_slice(&first.registers);
            full.arm64_x[29] = 0;
            full.arm64_x[30] = runner.thread_return;
        } else {
            let first = otw_vm::kernel::syscall::first_thread(x64, top, runner.thread_return, entry, peb.unwrap_or(0));
            for (va, bytes) in &first.stack {
                runner.write(*va, bytes);
            }
            let [rcx, rdx, r8] = first.registers;
            full.rip = thunk;
            full.gpr[4] = first.sp;
            full.gpr[1] = rcx;
            full.gpr[2] = rdx;
            full.gpr[8] = r8;
        }
        Arch::from_full_registers(&mut regs, &full, tib, true);
    }
    let ran = apic::now_us();
    // The program's own DLLs initialise first: DllMain(module,
    // DLL_PROCESS_ATTACH, the first thread's CONTEXT at the stack's top,
    // #1999). Win95's system DLLs' entry points are the loader's private
    // hooks, not DllMains: skipped.
    const SYSTEM_DLLS: &[&str] = &["kernel32.dll", "user32.dll", "gdi32.dll", "advapi32.dll", "comctl32.dll", "shell32.dll", "comdlg32.dll"];
    let attach = (u64::from(stack.top()) - otw_vm::kernel::loader::ATTACH_CONTEXT_SPACE) & !0xF;
    if !runner.write(attach, &otw_vm::kernel::loader::attach_context(x64, entry)) {
        log!("OTW kernel: cannot write the DllMains' context");
    }
    let caller = Arch::dll_init_caller(&runner, tib, (attach - 0x100) & !0xF);
    // (Each DLL's TLS callbacks first, then its DllMain, #2003.)
    'modules: for module in &attaches {
        if runner.has_ended() || SYSTEM_DLLS.iter().any(|n| module.name.eq_ignore_ascii_case(n)) {
            continue;
        }
        for (index, &call) in module.calls.iter().enumerate() {
            let result = runner.call(&caller, call, &[module.base.into(), 1, attach], None, None);
            // (Or the thread ended in there, #2655: `execute` ends it.)
            if runner.has_ended() || runner.terminated_here().is_some() {
                break 'modules;
            }
            // (The entry point is the last, if it has one.)
            let dll_main = module.dll_main && index + 1 == module.calls.len();
            if dll_main && result.is_some_and(|r| r as u32 == 0) {
                log!("OTW kernel: {}'s DllMain reported failure", module.name);
            }
        }
        runner.syscalls.dll_initialised(module.base);
    }
    // The user APCs the DllMains queued to the thread, before its entry
    // point, as Windows' loader makes them (#1999).
    // (Called as the DllMains were, from the same caller's frame.)
    if !runner.has_ended() {
        let mut caller = caller;
        let mut memory = NativeMemory { runner: &runner, regs: &mut caller as *mut UserRegs };
        runner.syscalls.dlls_initialised(&mut memory);
    }
    let stop = runner.execute(&mut regs);
    if let Stop::Returned(_) | Stop::Suspended | Stop::ThreadExited(_) = stop {
        runner.end(Ended::Exited(0));
    }
    // Its other threads stop before its memory goes.
    let waited = apic::now_us();
    while !runner.workers.borrow().is_empty() {
        runner.kick_workers();
        otw_vm::kernel::lock::unlocked(|| crate::sched::sleep_us(1000));
        if apic::now_us() - waited > 2_000_000 && (apic::now_us() - waited) % 1_000_000 < 1000 {
            log!("OTW kernel: waiting for {} threads to stop", runner.workers.borrow().len());
        }
    }
    drop(hold);
    {
        let mut runners = RUNNERS.lock().unwrap();
        // Given up meanwhile by the watch over ending processes (#572),
        // which abandons the lock with this list held: the runner is no
        // longer this thread's to drop, and the thread stops here.
        if runner.lock.abandoned() {
            drop(runners);
            stop_thread(pid);
        }
        runners.retain(|&r| r != &runner as *const Runner as usize);
    }
    crate::desktop::program_ended(on_desktop);
    otw_vm::kernel::terminate::forget(core::mem::take(&mut crate::sched::current().thread));
    // Back to the kernel's tables before the program's go.
    Arch::clear_thread_block();
    let ended = runner.ended.borrow_mut().take().unwrap_or(Ended::Failed(String::from("stopped")));
    log!(
        "OTW kernel: {path} ran {} ms, {} system calls, {} threads (at {} ms)",
        (apic::now_us() - ran) / 1000,
        runner.api_calls.get(),
        runner.next_thread.get() - 1,
        apic::now_us() / 1000
    );
    if !matches!(ended, Ended::Exited(0)) {
        log!("OTW kernel: its last calls: {}", runner.recent_calls(40).join(", "));
    }
    // The functions OTW lacks that it called (stubbed), in the log.
    runner.syscalls.ended();
    otw_vm::win32::registry::flush();
    // (However it ended: what its access lists' journal still waits for.)
    otw_vm::win32::security::kept_writer::flush();
    (ended, runner.state.clone())
}
