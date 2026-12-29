//! Tests of thread handles and ids, critical sections, thread-local storage and thread starts.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::run_tests::Flat;
use crate::kernel::thunk::Width;

#[test]
fn open_thread_opens_this_processs_running_threads() {
    // Firefox's about:support (ChromeUtils.requestProcInfo) opens each
    // thread NtQuerySystemInformation lists, for its times and name.
    let ctx = ApiContext::default();
    let mut memory = Flat(vec![0; 0x100], 1, 0);
    let worker = create(&ctx, None, Object::Thread { id: 7, exit: None });
    let mut open = |id: u32| dispatch(&ctx, &mut memory, "OpenThread", &[0x40, 0, id]).unwrap().value as u32;
    for id in [1, 7] {
        let handle = open(id);
        assert!(handle != 0 && handle != worker, "a handle of its own to thread {id}");
        assert_eq!(thread_id_of(&ctx, &Flat(vec![], 1, 0), handle), Some(id));
    }
    // A thread that ended, or one it does not know: NULL and
    // ERROR_INVALID_PARAMETER.
    thread_exited(&ctx, 7, 0);
    for id in [7, 99] {
        assert_eq!(open(id), 0);
        assert_eq!(ctx.shared.borrow().last_error, 87);
    }
}

/// Two processes with system-wide thread ids, as the runners start
/// them: each with its first thread, the second with a thread more.
pub(super) fn two_processes(token: crate::win32::security::Token) -> ((ApiContext, u32), (ApiContext, u32, u32)) {
    use crate::kernel::syscall::SystemCalls;
    let (a_pid, b_pid) = crate::win32::kobj::with(|k| (k.new_pid(0, false), k.new_pid(0, false)));
    let a = ApiContext::default();
    let b = ApiContext::default();
    for (ctx, pid) in [(&a, a_pid), (&b, b_pid)] {
        ctx.shared.borrow_mut().pid = pid;
        ctx.shared.borrow_mut().token = token.clone();
        crate::win32::security::handles::register_process(pid, &token);
    }
    let a_main = a.first_thread_id();
    let b_main = b.first_thread_id();
    let b_worker = b.new_thread_id(2);
    create(&b, None, Object::Thread { id: b_worker, exit: None });
    ((a, a_main), (b, b_main, b_worker))
}

pub(super) fn alice() -> crate::win32::security::Token {
    use crate::win32::security::{Sid, Token};
    Token::user("Alice", Sid::parse("S-1-5-21-7-8-9-1000").unwrap(), false, "C:\\Users\\Alice", false)
}

#[test]
fn programs_run_at_the_top_side_by_side_have_first_threads_of_their_own() {
    // #594: the headless runner runs every program it is given at the
    // top as process 1, several at once when tests run side by side.
    // With one first thread id for them all, TerminateThread on one's
    // first thread (SPAWN.EXE m) marked the other's (THREADS64): its
    // WaitForMultipleObjects returned before its workers had ended.
    use crate::kernel::syscall::SystemCalls;
    let (a, b) = (ApiContext::default(), ApiContext::default());
    for ctx in [&a, &b] {
        ctx.shared.borrow_mut().pid = crate::win32::tid::first_program();
    }
    let a_main = a.first_thread_id();
    let b_main = b.first_thread_id();
    assert_ne!(a_main, b_main);
    assert!(is_main_thread(&a, a_main) && !is_main_thread(&a, b_main));
    assert!(is_main_thread(&b, b_main) && !is_main_thread(&b, a_main));
    crate::kernel::terminate::mark(a_main, 2);
    assert_eq!(crate::kernel::terminate::code_of(b_main), None, "the other program's first thread runs on");
    crate::kernel::terminate::forget(a_main);
}

#[test]
fn threads_of_two_processes_never_share_an_id() {
    let ((a, a_main), (b, b_main, b_worker)) = two_processes(alice());
    assert_ne!(a_main, b_main);
    assert!(![a_main, b_main, b_worker].contains(&a.shared.borrow().pid));
    assert!([a_main, b_main, b_worker].iter().all(|id| id % 4 == 0));
    assert_eq!(a.shared.borrow().main_thread, a_main);
    assert!(thread_exists(&a, a_main) && !thread_exists(&a, b_main) && !thread_exists(&a, b_worker));
    assert!(thread_exists(&b, b_main) && thread_exists(&b, b_worker));
    // GetCurrentThreadId on each process's first thread.
    assert_eq!(dispatch(&a, &mut Flat(vec![], a_main, 0), "GetCurrentThreadId", &[]).unwrap().value, a_main);
}

#[test]
fn open_thread_of_another_process_opens_that_thread_not_one_of_the_callers() {
    // Firefox's requestProcInfo opens each thread of a child process
    // that NtQuerySystemInformation lists (#86).
    let ((a, a_main), (b, b_main, b_worker)) = two_processes(alice());
    let mut memory = Flat(vec![0; 0x100], a_main, 0);
    for id in [b_main, b_worker] {
        let handle = dispatch(&a, &mut memory, "OpenThread", &[0x800, 0, id]).unwrap().value;
        assert_ne!(handle, 0, "thread {id:#x}");
        assert_eq!(thread_id_of(&a, &memory, handle), Some(id));
        assert_eq!(remote_thread_process(&a, handle), Some(b.shared.borrow().pid));
        assert!(!signaled(&a.shared.borrow().sync, handle, a_main), "it runs");
    }
    // Its end signals the handle; then the id opens nothing.
    let handle = dispatch(&a, &mut memory, "OpenThread", &[0x0010_0000, 0, b_worker]).unwrap().value;
    thread_exited(&b, b_worker, 0);
    assert!(signaled(&a.shared.borrow().sync, handle, a_main));
    assert_eq!(dispatch(&a, &mut memory, "OpenThread", &[0x800, 0, b_worker]).unwrap().value, 0);
    assert_eq!(a.shared.borrow().last_error, 87);
}

#[test]
fn open_thread_of_another_process_checks_the_threads_security() {
    use crate::win32::security::{token, Sid, Token};
    const THREAD_SET_INFORMATION: u32 = 0x20;
    const THREAD_QUERY_LIMITED_INFORMATION: u32 = 0x800;
    let ((a, a_main), (_b, b_main, _)) = two_processes(alice());
    let mut memory = Flat(vec![0; 0x100], a_main, 0);
    let mut open = |token: &Token, access: u32| {
        a.shared.borrow_mut().token = token.clone();
        let handle = dispatch(&a, &mut memory, "OpenThread", &[access, 0, b_main]).unwrap().value;
        (handle != 0, a.shared.borrow().last_error)
    };
    // The same user: anything.
    assert!(open(&alice(), THREAD_SET_INFORMATION).0);
    // Another user: nothing.
    let bob = Token::user("Bob", Sid::parse("S-1-5-21-7-8-9-1001").unwrap(), false, "C:\\Users\\Bob", false);
    assert_eq!(open(&bob, THREAD_QUERY_LIMITED_INFORMATION), (false, 5));
    // A lower integrity level: looking only (no write-up).
    let mut low = alice();
    low.set_integrity(token::LOW);
    assert!(open(&low, THREAD_QUERY_LIMITED_INFORMATION).0);
    assert_eq!(open(&low, THREAD_SET_INFORMATION), (false, 5));
    // A sandbox's restricted token (restricting SID: NULL): nothing.
    let locked = alice().restricted(&[], true, &[Sid::parse(crate::win32::security::sid::NULL).unwrap()]);
    assert_eq!(open(&locked, THREAD_QUERY_LIMITED_INFORMATION), (false, 5));
}

#[test]
fn post_thread_message_to_another_processs_thread_reaches_that_threads_queue() {
    let ((a, a_main), (b, _, b_worker)) = two_processes(alice());
    let mut memory = Flat(vec![0; 0x100], a_main, 0);
    let name = crate::kernel::pe::ImportName::ByName("PostThreadMessageA".into());
    // The worker has made no USER call yet: it has no queue to post
    // to (#879), ERROR_INVALID_THREAD_ID.
    let posted = crate::win32::user::dispatch(&a, &mut memory, &name, &[b_worker, 0x8001, 7, 9], 0).unwrap().value;
    assert_eq!((posted, a.shared.borrow().last_error), (0, 1444));
    // It looked for messages (PeekMessage): a GUI thread.
    crate::win32::user::made_call(&b, b_worker, "USER32.dll", &crate::kernel::pe::ImportName::ByName("PeekMessageA".into()));
    let posted = crate::win32::user::dispatch(&a, &mut memory, &name, &[b_worker, 0x8001, 7, 9], 0).unwrap().value;
    assert_eq!(posted, 1);
    assert!(a.shared.borrow().gui.thread_posted.is_empty(), "not the poster's own queue");
    assert!(crate::win32::xmsg::take(&b));
    let queue: Vec<(u32, u32)> = b.shared.borrow().gui.thread_posted.iter().map(|(t, m)| (*t, m.message)).collect();
    assert_eq!(queue, vec![(b_worker, 0x8001)]);
}

/// #137: Qt watches each thread it adopts through
/// DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), ...) and
/// frees the thread's QThreadData once a wait on that handle returns.
/// The copy is a handle to the calling thread that is signalled only
/// when the thread ends (the pseudo handle itself named no object, and
/// a wait took it as signalled at once: VLC's interface lost a
/// thread's QThreadData while the thread was using it).
#[test]
fn a_copy_of_the_current_threads_pseudo_handle_is_signalled_when_it_ends() {
    // Thread ids of its own: the ids are system-wide, and ending one
    // that another test was given (a literal id here once) abandoned
    // that test's mutexes in the shared kernel objects (#354).
    use crate::kernel::syscall::SystemCalls;
    let ctx = ApiContext::default();
    let (thread, watcher) = (ctx.new_thread_id(2), ctx.new_thread_id(3));
    let mut memory = Flat(vec![0; 0x100], thread, 0);
    let duplicate = |ctx: &ApiContext, memory: &mut Flat, handle: u32| {
        let name = crate::kernel::pe::ImportName::ByName("DuplicateHandle".into());
        let done = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &name, &[u32::MAX, handle, u32::MAX, 0x40, 0, 0, 2], 0).unwrap().value;
        assert_eq!(done, 1);
        memory.read_u32(0x40).unwrap()
    };
    let watched = duplicate(&ctx, &mut memory, 0xFFFF_FFFE);
    assert_ne!(watched, 0xFFFF_FFFE, "a real handle");
    assert_eq!(thread_id_of(&ctx, &memory, watched), Some(thread), "to the thread that asked");
    // Another thread (Qt's watcher) waits on it: the thread runs.
    memory.1 = watcher;
    assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[watched, 0]).unwrap().value, 0x102, "WAIT_TIMEOUT");
    // A copy of that handle names the same thread.
    let copy = duplicate(&ctx, &mut memory, watched);
    assert_ne!(copy, watched);
    assert_eq!(thread_id_of(&ctx, &memory, copy), Some(thread));
    assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[copy, 0]).unwrap().value, 0x102);
    // The thread ends: both are signalled.
    thread_exited(&ctx, thread, 0);
    assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[watched, 0]).unwrap().value, 0);
    assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[copy, 0]).unwrap().value, 0);
}

#[test]
fn critical_sections_keep_owner_and_recursion_where_the_program_does() {
    let ctx = ApiContext::default();
    let mut memory = Flat(vec![0; 0x100], 3, 0);
    let section = 0x40;
    dispatch(&ctx, &mut memory, "InitializeCriticalSection", &[section]).unwrap();
    assert_eq!(dispatch(&ctx, &mut memory, "EnterCriticalSection", &[section]).unwrap().value, 1);
    assert_eq!(dispatch(&ctx, &mut memory, "TryEnterCriticalSection", &[section]).unwrap().value, 1);
    assert_eq!(memory.read_u32(section + 8), Some(2));
    assert_eq!(memory.read_u32(section + 12), Some(3));
    // Another thread cannot have it.
    memory.1 = 4;
    assert_eq!(dispatch(&ctx, &mut memory, "TryEnterCriticalSection", &[section]).unwrap().value, 0);
    dispatch(&ctx, &mut memory, "LeaveCriticalSection", &[section]).unwrap();
    assert_eq!(memory.read_u32(section + 8), Some(2), "only the owner leaves it");
    memory.1 = 3;
    dispatch(&ctx, &mut memory, "LeaveCriticalSection", &[section]).unwrap();
    dispatch(&ctx, &mut memory, "LeaveCriticalSection", &[section]).unwrap();
    assert_eq!((memory.read_u32(section + 8), memory.read_u32(section + 12)), (Some(0), Some(0)));
}

#[test]
fn critical_sections_made_with_flags_are_plain_ones() {
    // Notepad++ 8 (32-bit) calls InitializeCriticalSectionEx(cs, spin, flags).
    assert_eq!(arg_count("InitializeCriticalSectionEx"), Some(3));
    let ctx = ApiContext::default();
    let mut memory = Flat(vec![0xAA; 0x100], 3, 0);
    let section = 0x40;
    assert_eq!(dispatch(&ctx, &mut memory, "InitializeCriticalSectionEx", &[section, 4000, 0]).unwrap().value, 1);
    assert_eq!(memory.read_u32(section + 4), Some(u32::MAX));
    assert_eq!(memory.read_u32(section + 8), Some(0));
    assert_eq!(dispatch(&ctx, &mut memory, "EnterCriticalSection", &[section]).unwrap().value, 1);
}

#[test]
fn tls_of_64_bit_threads_is_in_their_tebs() {
    use crate::kernel::syscall::Args;
    use crate::win32::native::TEB_TLS_SLOTS;
    let ctx = ApiContext::default();
    let (first, second) = (0x1000, 0x3000);
    let mut memory = Flat(vec![0; 0x5000], 1, first);
    ctx.shared.borrow_mut().sync.tebs.insert(2, second);
    let index = tls64(&ctx, &mut memory, first, "TlsAlloc", &Args::new(vec![], true)).unwrap().value;
    assert!(index < 64);
    let value = 0x7_0000_1234;
    tls64(&ctx, &mut memory, first, "TlsSetValue", &Args::new(vec![index as u64, value], true)).unwrap();
    assert_eq!(memory.read_u64(first + TEB_TLS_SLOTS + index * 8), Some(value));
    assert_eq!(tls64(&ctx, &mut memory, first, "FlsGetValue", &Args::new(vec![index as u64], true)).unwrap().wide, Some(value));
    ctx.shared.borrow_mut().last_error = 99;
    assert_eq!(tls64(&ctx, &mut memory, first, "FlsGetValue2", &Args::new(vec![index as u64], true)).unwrap().wide, Some(value));
    assert_eq!(tls64(&ctx, &mut memory, first, "FlsGetValue2", &Args::new(vec![64], true)).unwrap().wide, Some(0));
    assert_eq!(ctx.shared.borrow().last_error, 99, "FlsGetValue2 leaves the last error");
    assert_eq!(tls64(&ctx, &mut memory, second, "TlsGetValue", &Args::new(vec![index as u64], true)).unwrap().wide, Some(0));
    // A slot given back and taken again starts empty in every thread.
    memory.write_u64(second + TEB_TLS_SLOTS + index * 8, 5).unwrap();
    assert_eq!(tls64(&ctx, &mut memory, first, "TlsFree", &Args::new(vec![index as u64], true)).unwrap().value, 1);
    assert_eq!(tls64(&ctx, &mut memory, first, "TlsAlloc", &Args::new(vec![], true)).unwrap().value, index);
    assert_eq!(memory.read_u64(first + TEB_TLS_SLOTS + index * 8), Some(0));
    assert_eq!(memory.read_u64(second + TEB_TLS_SLOTS + index * 8), Some(0));
    assert_eq!(tls64(&ctx, &mut memory, first, "TlsGetValue", &Args::new(vec![64], true)).unwrap().value, 0);
    assert_eq!(ctx.shared.borrow().last_error, 87);
}

/// The .NET Framework's 32-bit clr.dll reads its Thread object at
/// fs:[0xE10 + 4 * index], in code it writes over its own GetThread
/// (#444): a 32-bit thread's TLS values are in its TEB too.
#[test]
fn tls_of_32_bit_threads_is_in_their_tebs_too() {
    struct Flat32(Flat);
    impl GuestMemory for Flat32 {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn current_thread(&self) -> u32 {
            self.0 .1
        }
        fn current_tib(&self) -> u32 {
            self.0 .2
        }
    }
    let ctx = ApiContext::default();
    let (first, second) = (0x1000, 0x3000);
    let mut memory = Flat32(Flat(vec![0; 0x5000], 1, first));
    ctx.shared.borrow_mut().main_thread = 1;
    let alloc = |memory: &mut Flat32| {
        crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("TlsAlloc".into()), &[], 0).unwrap().value
    };
    let index = alloc(&mut memory);
    assert!(index < 64);
    let slot = |teb: u32| teb + TEB32_TLS_SLOTS + index * 4;
    assert_eq!(dispatch(&ctx, &mut memory, "TlsSetValue", &[index, 0x0080_B9F0]).unwrap().value, 1);
    assert_eq!(memory.read_u32(slot(first)), Some(0x0080_B9F0));
    // Another thread's value, in its own TEB.
    memory.0 .1 = 2;
    memory.0 .2 = second;
    assert_eq!(dispatch(&ctx, &mut memory, "TlsGetValue", &[index]).unwrap().value, 0);
    assert_eq!(dispatch(&ctx, &mut memory, "TlsSetValue", &[index, 0x1234]).unwrap().value, 1);
    assert_eq!(memory.read_u32(slot(second)), Some(0x1234));
    assert_eq!(memory.read_u32(slot(first)), Some(0x0080_B9F0));
    // A slot given back and taken again starts empty in every thread.
    let free = crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("TlsFree".into()), &[index], 0);
    assert_eq!(free.unwrap().value, 1);
    assert_eq!(alloc(&mut memory), index);
    assert_eq!((memory.read_u32(slot(first)), memory.read_u32(slot(second))), (Some(0), Some(0)));
}

#[test]
fn thread_start_passes_parameter_in_x0_on_arm64_and_rcx_on_x64() {
    struct Mock64 {
        arm64: bool,
        resumed: Option<crate::win32::Resume>,
    }
    impl GuestMemory for Mock64 {
        fn ptr_size(&self) -> u32 { 8 }
        fn is_arm64(&self) -> bool { self.arm64 }
        fn read_bytes(&mut self, _va: u32, len: usize) -> Option<Vec<u8>> { Some(vec![0; len]) }
        fn write_bytes(&mut self, _va: u32, _data: &[u8]) -> Option<()> { Some(()) }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> { Some(()) }
        fn create_thread(&mut self, _entry: u32, _param: u32, _stack_size: u32) -> Option<u32> { Some(8) }
        fn registers(&mut self) -> Option<crate::kernel::memory::Registers> {
            Some(crate::kernel::memory::Registers { esp: 0x10_ff00, ..Default::default() })
        }
        fn request_resume(&mut self, resume: crate::win32::Resume) {
            self.resumed = Some(resume);
        }
    }

    for (arm64, expected_regs) in [
        (false, [0, 0, 0xCAFE_1234, 0, 0, 0]),
        (true, [0xCAFE_1234, 0, 0, 0, 0, 0]),
    ] {
        let ctx = ApiContext::default();
        let mut mem = Mock64 { arm64, resumed: None };
        let handle = dispatch(&ctx, &mut mem, "CreateThread", &[0, 0, 0x0040_2000, 0xCAFE_1234, 0, 0]).unwrap().value;
        assert_ne!(handle, 0);
        let token = ctx.shared.borrow().sync.next_start;
        dispatch(&ctx, &mut mem, "OTW_ThreadStart", &[token]).unwrap();
        let resume = mem.resumed.expect("OTW_ThreadStart must request_resume");
        assert_eq!(resume.eip, 0x0040_2000);
        assert_eq!(resume.esp, 0x10_ff00);
        assert_eq!(resume.regs, Some(expected_regs));
    }
}

/// A process's memory as a map, with the registers of one system call.
#[derive(Default)]
pub(super) struct Thread {
    pub(super) x64: bool,
    arm64: bool,
    pub(super) bytes: HashMap<u32, u8>,
    pub(super) resumed: Option<crate::win32::Resume>,
    resumed_full: Option<crate::kernel::memory::FullRegisters>,
    /// The stack size each thread was created with.
    pub(super) stacks: Vec<u32>,
    /// The largest stack there is room for (none: any).
    pub(super) room: Option<u32>,
}

impl GuestMemory for Thread {
    fn ptr_size(&self) -> u32 {
        if self.x64 || self.arm64 { 8 } else { 4 }
    }
    fn is_arm64(&self) -> bool {
        self.arm64
    }
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
        for (i, &b) in data.iter().enumerate() {
            self.bytes.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn map_region(&mut self, preferred: u32, _size: u32) -> Option<u32> {
        Some(preferred)
    }
    fn create_thread(&mut self, _entry: u32, _param: u32, stack_size: u32) -> Option<u32> {
        if self.room.is_some_and(|room| stack_size > room) {
            return None;
        }
        self.stacks.push(stack_size);
        Some(8)
    }
    fn registers(&mut self) -> Option<crate::kernel::memory::Registers> {
        Some(crate::kernel::memory::Registers { esp: 0x10_ff00, ..Default::default() })
    }
    fn full_registers(&mut self) -> Option<crate::kernel::memory::FullRegisters> {
        let mut full = crate::kernel::memory::FullRegisters { rip: 0x7000_0000, ..Default::default() };
        full.gpr[4] = 0x10_ff00;
        full.gpr[3] = 0x1234; // rbx: kept
        full.arm64_pc = 0x7000_0000;
        full.arm64_sp = 0x10_ff00;
        full.arm64_x[19] = 0x1234; // kept
        full.arm64_x[30] = 0x7000_0010; // the thread-end thunk
        Some(full)
    }
    fn request_resume(&mut self, resume: crate::win32::Resume) {
        self.resumed = Some(resume);
    }
    fn request_resume_full(&mut self, registers: crate::kernel::memory::FullRegisters) {
        self.resumed_full = Some(registers);
    }
}

#[test]
fn a_thread_s_stack_size_is_committed_out_of_a_reserve() {
    // #482: LibreOffice's _beginthreadex(64 KB) threads need more than
    // 64 KB; on Windows that size is only the first commit.
    let ctx = context(true, true);
    let mut memory = Thread { x64: true, ..Default::default() };
    for (size, flags) in [(0, 0), (0x1_0000, 0), (0x10_0000, 0), (0x18_0000, 0), (0x1_0000, STACK_SIZE_PARAM_IS_A_RESERVATION), (0, STACK_SIZE_PARAM_IS_A_RESERVATION)] {
        assert_ne!(dispatch(&ctx, &mut memory, "CreateThread", &[0, size, 0x40_1000, 0, flags, 0]).unwrap().value, 0);
    }
    assert_eq!(memory.stacks, [0x10_0000, 0x10_0000, 0x10_0000, 0x20_0000, 0x1_0000, 0x10_0000]);
}

/// CreateThread(start, parameter), then the new thread's first call.
fn start_thread(ctx: &ApiContext, memory: &mut Thread, start: u32, parameter: u32) {
    assert_ne!(dispatch(ctx, memory, "CreateThread", &[0, 0, start, parameter, 0, 0]).unwrap().value, 0);
    let token = ctx.shared.borrow().sync.next_start;
    dispatch(ctx, memory, "OTW_ThreadStart", &[token]).unwrap();
}

pub(super) fn context(x64: bool, nt: bool) -> ApiContext {
    let mut ctx = ApiContext::default();
    ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
    ctx.shared.borrow_mut().x64 = x64;
    ctx.shared.borrow_mut().needs_nt = nt;
    ctx
}

#[test]
fn x64_threads_start_in_base_thread_init_thunk() {
    // #115: BaseThreadInitThunk(FALSE, start, parameter) in RCX, RDX,
    // R8, at the code GetProcAddress gives for it (where Firefox's
    // DLL blocklist puts its hook), returning to the thread-end thunk.
    let ctx = context(true, false);
    let mut memory = Thread { x64: true, ..Default::default() };
    start_thread(&ctx, &mut memory, 0x0040_2000, 0xCAFE_1234);
    let full = memory.resumed_full.clone().expect("a resume with every register");
    assert!(memory.resumed.is_none());
    let thunk = crate::win32::native::thread_start(&ctx, &mut memory).unwrap();
    assert_eq!(full.rip, thunk as u64);
    let got = crate::win32::native::address(&ctx, &mut memory, "kernel32.dll", "BaseThreadInitThunk", || None);
    assert_eq!(got, Some(thunk), "one copy: GetProcAddress's");
    assert_eq!((full.gpr[1], full.gpr[2], full.gpr[8]), (0, 0x0040_2000, 0xCAFE_1234));
    assert_eq!(full.gpr[4], 0x10_ff00, "the stack as the thread was given it");
    assert_eq!(full.gpr[3], 0x1234);
    // Its code: x64's, the routine called through RAX, after the
    // prologue a detour copies (#2530).
    assert_eq!(memory.read_bytes(thunk, 16).unwrap(), Width::X64.prologue());
    let code = memory.read_bytes(thunk + Width::X64.call(), 12).unwrap();
    assert_eq!(code[..4], [0x48, 0x83, 0xEC, 0x28]);
}

#[test]
fn x86_threads_start_in_base_thread_init_thunk_for_nt_programs() {
    // #133: __fastcall, ECX = FALSE, EDX = start, the parameter on the
    // stack above the return address.
    let ctx = context(false, true);
    let mut memory = Thread::default();
    start_thread(&ctx, &mut memory, 0x0040_2000, 0xCAFE_1234);
    let resume = memory.resumed.expect("a resume");
    let thunk = crate::win32::native::thread_start(&ctx, &mut memory).unwrap();
    assert_eq!(resume.eip, thunk);
    assert_eq!(resume.esp, 0x10_ff00);
    assert_eq!(resume.regs, Some([0, 0, 0, 0x0040_2000, 0, 0]));
    assert_eq!(memory.read_u32(0x10_ff04), Some(0xCAFE_1234));
    assert_eq!(memory.read_bytes(thunk, 6).unwrap(), Width::X86.prologue(), "mov edi, edi: hot-patchable");
    assert_eq!(memory.read_bytes(thunk + Width::X86.call(), 5).unwrap(), [0x8B, 0xFF, 0x55, 0x8B, 0xEC]);
    assert_eq!(crate::win32::native::address(&ctx, &mut memory, "KERNEL32.dll", "BaseThreadInitThunk", || None), Some(thunk));
    // A program told Windows 95 starts its threads at their routine.
    let ctx = context(false, false);
    let mut memory = Thread::default();
    start_thread(&ctx, &mut memory, 0x0040_2000, 0xCAFE_1234);
    let resume = memory.resumed.expect("a resume");
    assert_eq!((resume.eip, resume.regs), (0x0040_2000, None));
    assert_eq!(memory.read_u32(0x10_ff04), Some(0xCAFE_1234));
    assert!(crate::win32::native::thread_start(&ctx, &mut memory).is_none());
}

#[test]
fn arm64_threads_start_in_base_thread_init_thunk() {
    // #140: BaseThreadInitThunk(FALSE, start, parameter) in X0, X1,
    // X2, at the ARM64 code GetProcAddress gives for it, LR the
    // thread-end thunk the kernel set.
    let ctx = context(true, false);
    ctx.shared.borrow_mut().arm64 = true;
    let mut memory = Thread { arm64: true, ..Default::default() };
    start_thread(&ctx, &mut memory, 0x0040_2000, 0xCAFE_1234);
    let full = memory.resumed_full.clone().expect("a resume with every register");
    assert!(memory.resumed.is_none());
    let thunk = crate::win32::native::thread_start(&ctx, &mut memory).unwrap();
    assert_eq!(full.arm64_pc, thunk as u64);
    assert_eq!(crate::win32::native::address(&ctx, &mut memory, "KERNEL32.dll", "BaseThreadInitThunk", || None), Some(thunk), "one copy: GetProcAddress's");
    assert_eq!(full.arm64_x[..3], [0, 0x0040_2000, 0xCAFE_1234]);
    assert_eq!((full.arm64_sp, full.arm64_x[30], full.arm64_x[19]), (0x10_ff00, 0x7000_0010, 0x1234));
    assert_eq!(full.arm64_x[29], 0, "the outermost frame");
    // ARM64 code (stp x29, x30, [sp, #-16]!), its literal the
    // system call's thunk (a dynamic one, at __dynamic_base).
    let code = memory.read_bytes(thunk + Width::Arm64.call(), 40).unwrap();
    assert_eq!(code[..4], [0xFD, 0x7B, 0xBF, 0xA9]);
    let literal = u64::from_le_bytes(code[32..40].try_into().unwrap());
    assert_eq!(literal & !0xFFFF, 0x7000_0000);
    assert_eq!(thunk % 16, 0);
}
