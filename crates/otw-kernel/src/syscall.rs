//! The system call interface: how a process reaches its environment
//! subsystem.
//!
//! Imports that are not bound to genuine DLL code become thunks. When the
//! CPU reaches one, the kernel asks the process's [`SystemCalls`] how many
//! stack arguments the function takes, calls it with a view of the
//! process's memory, and completes the `stdcall` return. The kernel knows
//! nothing about the functions themselves; the Win32 subsystem implements
//! this trait. [`ImportPolicy`] lets the subsystem decide, at load time,
//! which imports it provides even when a genuine DLL exports them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{
    memory::{ApiOutcome, GuestMemory},
    pe::ImportName,
};

/// A process's environment subsystem.
pub trait SystemCalls {
    /// Number of stack arguments of an implemented import; `None` if the
    /// subsystem does not implement it.
    fn arg_count(&self, dll: &str, name: &ImportName) -> Option<usize>;

    /// Perform the call. `caller` is the return address. `None` reports a
    /// failure the process cannot continue from.
    fn call(
        &self,
        memory: &mut dyn GuestMemory,
        dll: &str,
        name: &ImportName,
        args: &Args,
        caller: u32,
    ) -> Option<ApiOutcome>;

    /// Number of arguments of an implemented import called from 64-bit
    /// code, where each argument is one 64-bit register or stack slot.
    fn arg_count64(&self, dll: &str, name: &ImportName) -> Option<usize> {
        self.arg_count(dll, name)
    }

    /// What a 32-bit process's exception dispatcher calls besides its
    /// frame handlers: its vectored exception and continue handlers and
    /// its top-level filter (`eh::dispatcher_with`, #284).
    fn exception_handlers(&self) -> super::eh::Vectored {
        super::eh::Vectored::default()
    }

    /// An exception nobody handled ends the process (a 32-bit process's
    /// dispatcher found no handler, and no top-level filter took it):
    /// report the crash (#28). Its record and context are at `record` and
    /// `context`.
    fn unhandled_exception(&self, _memory: &mut dyn GuestMemory, _record: u64, _context: u64) {}

    /// How to name an import in diagnostics.
    fn describe(&self, dll: &str, name: &ImportName) -> String {
        format!("{dll}!{}", name.display())
    }

    /// Machine code to run in place of a system call for a small function
    /// that needs nothing of the subsystem (a C library leaf such as
    /// `strlen`), in a 64-bit process: called millions of times, it is far
    /// faster run by the CPU than dispatched.
    fn native_x64(&self, _dll: &str, _name: &ImportName) -> Option<Native> {
        None
    }

    /// [`native_x64`](Self::native_x64) for a 32-bit process: `stdcall`
    /// code that takes its arguments from the stack.
    fn native_x86(&self, _dll: &str, _name: &ImportName) -> Option<Native> {
        None
    }

    /// Whether code may run in the page at `va`, for a process that keeps
    /// data from running (DEP): `Some` for memory the subsystem knows the
    /// protection of (images, VirtualAlloc, heaps), `None` for the rest.
    fn page_executable(&self, _memory: &mut dyn GuestMemory, _va: u64) -> Option<bool> {
        None
    }

    /// The program's own read or write of `va` faulted on a page it may
    /// not touch (#2073): a guard page (PAGE_GUARD) is taken as Windows
    /// takes it, deciding by the running thread's TEB. `Some(0)`: the
    /// thread's stack grew, the access is made again; `Some(code)`: the
    /// exception to raise instead of the access violation
    /// (STATUS_GUARD_PAGE_VIOLATION, STATUS_STACK_OVERFLOW; the same
    /// parameters). `None`: not a guard page.
    fn guard_page(&self, _memory: &mut dyn GuestMemory, _va: u64) -> Option<u32> {
        None
    }

    /// Whether thread `id` was created suspended and not yet resumed (a
    /// thread with a CPU of its own waits before it starts).
    fn thread_suspended(&self, _id: u32) -> bool {
        false
    }

    /// Serve what other processes asked of this one's memory
    /// (ReadProcessMemory, VirtualQueryEx...), `memory` its own, with the
    /// process's lock: what a thread the runner holds suspended in its own
    /// code or before it starts does meanwhile, so that a process whose
    /// threads are all suspended still answers, as on Windows (#1528).
    /// While nothing is asked anywhere it costs a look at a counter.
    fn serve_requests(&self, _memory: &mut dyn GuestMemory) {}

    /// The process is loaded, its memory mapped, and its first code
    /// (DLL entry points, then the program's) is about to run: the
    /// subsystem finishes its own part of the memory (each import slot
    /// gets its function's one address, #2530) and, for a process
    /// created suspended, waits here to be resumed (while it waits,
    /// another process may work on its memory: a sandbox's broker).
    /// `Some(exit code)`: it was ended meanwhile, and none of its code is
    /// to run.
    fn starting(&self, _memory: &mut dyn GuestMemory) -> Option<u32> {
        None
    }

    /// Where the first thread's program code starts, asked right after
    /// [`starting`](Self::starting) with the image's entry point: another
    /// process may have changed it with SetThreadContext while the
    /// process waited there to be resumed (a launcher's or packer's
    /// loader: the initial context's Rcx, Eax or X0, or its PC; #1108).
    fn first_entry(&self, entry: u64) -> u64 {
        entry
    }

    /// Whether the entry point of a DLL mapped with the program whose name
    /// is a Windows 95 system DLL's (`name`: comctl32, shell32, ...) is
    /// called all the same: the loader skips those Win95 files' private
    /// hooks, but a native DLL of the diagnosis mode is an ordinary DLL
    /// whose DllMain sets it up (#2198: comctl32 5.82 found none of its
    /// own resources, version 6 faulted on its globals).
    fn runs_system_dll_entry(&self, _name: &str) -> bool {
        false
    }

    /// Where the process's threads start, as on Windows (where
    /// ntdll!RtlUserThreadStart calls it): the address of
    /// kernel32!BaseThreadInitThunk's code in the process, called as
    /// BaseThreadInitThunk(initial thread, start routine, parameter) (x64:
    /// RCX, RDX, R8; x86: `__fastcall`, the parameter on the stack; ARM64:
    /// X0, X1, X2, LR the thread-end thunk). It
    /// calls the routine and ends the thread with its result. `None`:
    /// threads start at their routine, returning to the thread-end thunk.
    fn thread_start(&self, _memory: &mut dyn GuestMemory) -> Option<u64> {
        None
    }

    /// The DllMains of the DLLs the program imports have run, and its
    /// entry point is next: as Windows' loader does at the end of a
    /// process's initialisation, the first thread makes the user APCs
    /// queued to it meanwhile (#1999).
    fn dlls_initialised(&self, _memory: &mut dyn GuestMemory) {}

    /// The DLL at `base`, loaded with the program, was told
    /// DLL_PROCESS_ATTACH: it is to be told of the process's threads and
    /// of its end (#2620).
    fn dll_initialised(&self, _base: u32) {}

    /// The running thread returned `code` from its start routine to the
    /// thread-end thunk: the process's DLLs are told that it ends, before
    /// it does (#2620). The code the process ends with there and then, if
    /// one of them ended it.
    fn thread_returned(&self, _memory: &mut dyn GuestMemory, _code: u32) -> Option<u32> {
        None
    }

    /// A `syscall` instruction ran with service number `service` (EAX), in
    /// a 64-bit process: the system call instruction of the thunk of the
    /// NTDLL function it stands for (`thunk::Width::call_of`: past where a
    /// detour of the function is, #2530), if any. The CPU then goes on
    /// there with RCX = R10, as though the stub had called the thunk (the
    /// thunk returns to the stub's caller).
    /// NTDLL's exports are system call stubs as on Windows, so that a
    /// sandbox's broker can intercept them in its target.
    fn service_thunk(&self, _service: u32) -> Option<u64> {
        None
    }

    /// The process's id (the TEB's ClientId.UniqueProcess).
    fn process_id(&self) -> u32 {
        1
    }

    /// The id of the process's first thread. Thread ids are unique in the
    /// whole system, as on Windows (the subsystem gives them out); without
    /// one, the first thread is 1.
    fn first_thread_id(&self) -> u32 {
        1
    }

    /// An id for a new thread of the process; `local` is the runner's own
    /// count of its threads (the id without a subsystem to give one).
    fn new_thread_id(&self, local: u32) -> u32 {
        local
    }

    /// A 64-bit program called an import the subsystem lacks
    /// (`arg_count64` said `None`). `Some(value)`: the call returns
    /// `value` and the program goes on (a stub, `OTW_STUB_MISSING`);
    /// `None`: the program ends, naming the function.
    fn missing(&self, _memory: &mut dyn GuestMemory, _dll: &str, _name: &ImportName) -> Option<u64> {
        None
    }

    /// An import the subsystem lacks was called, to return to
    /// `return_address`: the subsystem may note who called it (the native
    /// DLL overrides' diagnostics, #2124). What happens next is
    /// [`missing`](Self::missing)'s.
    fn missing_called(&self, _dll: &str, _name: &ImportName, _return_address: u64) {}

    /// The process ended (however it did): the subsystem tells what it
    /// noticed (the functions it stubbed).
    fn ended(&self) {}

    /// Thread `id`, which ran on a CPU of its own, ended.
    fn thread_exited(&self, _memory: &mut dyn GuestMemory, _id: u32, _code: u32) {}

    /// The process's first thread ends as a thread, with `code` (#594):
    /// its start routine returned, or TerminateThread ended it. As on
    /// Windows the process goes on while it has other threads: the
    /// subsystem runs them (threads taking turns) or waits for them (on
    /// CPUs of their own) until the last has ended, and gives the
    /// process's exit code, the last thread's. Without a subsystem to say,
    /// the process ends with `code` at once.
    fn first_thread_ended(&self, _memory: &mut dyn GuestMemory, code: u32) -> u32 {
        code
    }

    /// The Windows version the program is told, as (major, minor, build),
    /// for KUSER_SHARED_DATA.
    fn windows_version(&self) -> (u32, u32, u32) {
        (4, 0, 950)
    }

    /// The clock values KUSER_SHARED_DATA shows now (#2922).
    fn shared_clock(&self) -> crate::shared_clock::SharedClockValues {
        crate::shared_clock::SharedClockValues::host_now()
    }

    /// A CPU of the process was interrupted between instructions for an
    /// external event (such as Ctrl+C): service what waits, returning
    /// `Some(code)` if the process ends with `code`.
    fn interrupted(&self, _memory: &mut dyn GuestMemory) -> Option<u32> {
        None
    }

    /// The running thread has run its own code for a time slice without
    /// a call (#1107), where the process's threads take turns on one CPU:
    /// let the others have their turns. It was stopped between
    /// instructions and goes on there.
    fn slice_ended(&self, _memory: &mut dyn GuestMemory) {}

    /// `lock` is the process's, whose threads run at once: the subsystem
    /// says when its state is in use, so that slow work can go without the
    /// lock, and what of a call goes with the lock (#2762).
    fn guard_state(&self, _lock: &super::lock::BigLock) {}

    /// Which call answered without the process's lock the import is
    /// (`lockless`, #2372): asked with the lock, once an import, as it
    /// resolves. [`NOT_HANDLED`](crate::lockless::NOT_HANDLED): none.
    fn lockless_code(&self, _dll: &str, _name: &ImportName) -> u8 {
        crate::lockless::NOT_HANDLED
    }

    /// What answers those calls, with no lock held and on any thread
    /// (asked with the lock, once a process).
    fn lockless_calls(&self) -> Option<std::sync::Arc<dyn crate::lockless::Calls>> {
        None
    }
}

/// The arguments of a call: one 64-bit value per argument from 64-bit
/// code (the x64 convention), one 32-bit value per stack slot from 32-bit
/// code. Dereferences to the 32-bit values (each argument's low half).
///
/// Up to `Args::INLINE` arguments are kept in the value itself: every
/// call a program makes builds one, and on the bare-metal kernel two
/// lists on the heap were four calls to its one lock per system call
/// (#390). More spill to the heap.
#[derive(Clone, Debug, Default)]
pub struct Args {
    inline_wide: [u64; Args::INLINE],
    inline_narrow: [u32; Args::INLINE],
    len: usize,
    /// More than `INLINE` arguments.
    spilled: Option<(Vec<u64>, Vec<u32>)>,
    x64: bool,
    /// What the import's earlier calls found (`routes`, #2888); none for
    /// a call that is no import's.
    route: crate::routes::Route,
}

impl Args {
    /// Arguments kept without allocating.
    pub const INLINE: usize = 16;

    pub fn new(wide: Vec<u64>, x64: bool) -> Self {
        Self::from_wide(&wide, x64)
    }

    /// Arguments from 64-bit values (copied).
    pub fn from_wide(wide: &[u64], x64: bool) -> Self {
        let mut args = Args { len: wide.len(), x64, ..Args::default() };
        if wide.len() <= Self::INLINE {
            for (i, &value) in wide.iter().enumerate() {
                args.inline_wide[i] = value;
                args.inline_narrow[i] = value as u32;
            }
        } else {
            args.spilled = Some((wide.to_vec(), wide.iter().map(|&value| value as u32).collect()));
        }
        args
    }

    /// Arguments of a call from 32-bit code.
    pub fn narrow(values: &[u32]) -> Self {
        if values.len() <= Self::INLINE {
            let mut wide = [0u64; Self::INLINE];
            for (to, &value) in wide.iter_mut().zip(values) {
                *to = u64::from(value);
            }
            return Self::from_wide(&wide[..values.len()], false);
        }
        Self::new(values.iter().map(|&value| value as u64).collect(), false)
    }

    /// The call of an import with `route` (`routes::Routes::of`).
    pub fn routed(mut self, route: crate::routes::Route) -> Self {
        self.route = route;
        self
    }

    /// The call's route: which parts of the subsystem its import's
    /// earlier calls heard say no.
    pub fn route(&self) -> &crate::routes::Route {
        &self.route
    }

    /// Whether the caller is 64-bit code.
    pub fn x64(&self) -> bool {
        self.x64
    }

    /// Argument `index` in full.
    pub fn wide(&self, index: usize) -> u64 {
        self.all_wide().get(index).copied().unwrap_or(0)
    }

    pub fn all_wide(&self) -> &[u64] {
        match &self.spilled {
            Some((wide, _)) => wide,
            None => &self.inline_wide[..self.len],
        }
    }
}

impl std::ops::Deref for Args {
    type Target = [u32];

    fn deref(&self) -> &[u32] {
        match &self.spilled {
            Some((_, narrow)) => narrow,
            None => &self.inline_narrow[..self.len],
        }
    }
}

/// How the loader binds imports.
pub trait ImportPolicy {
    /// Bind this import to the subsystem even when a mapped DLL exports it.
    fn prefers_subsystem(&self, dll: &str, name: &ImportName) -> bool;

    /// A variable the subsystem exports (not a function): the loader
    /// places it in the program's memory and points the import at it.
    fn data_import(&self, _dll: &str, _name: &ImportName) -> Option<DataImport> {
        None
    }

    /// Text (the command line, the program's path) in the form a narrow
    /// (`char`) string of the program has: the ANSI code page on Windows,
    /// whose wide (UTF-16) form is the text whole (#726). UTF-8 unless the
    /// subsystem says otherwise.
    fn narrow(&self, text: &str) -> Vec<u8> {
        text.as_bytes().to_vec()
    }
}

/// A variable a DLL exports, as the loader places it: one pointer-sized
/// value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataImport {
    /// This value.
    Value(u32),
    /// The command line (a pointer to it).
    CommandLine,
    /// The command line in UTF-16.
    WideCommandLine,
    /// The command line's arguments as a C program has them
    /// ([`c_arguments`](super::image::c_arguments)), narrow, then NULL
    /// (`__argv`).
    Arguments,
    /// The same in UTF-16 (`__wargv`).
    WideArguments,
    /// How many there are (`__argc`).
    ArgumentCount,
    /// `{ NULL }`: an empty list of strings.
    EmptyList,
    /// The program's path (the command line's first argument; a pointer
    /// to it), narrow or in UTF-16 (`_pgmptr`, `_wpgmptr`).
    ProgramPath,
    WideProgramPath,
    /// An array of pointers to these strings (not ended by NULL; the
    /// export is the array itself, not a pointer to it): `_sys_errlist`, the C
    /// library's error messages, which a program indexes with an errno
    /// below `_sys_nerr`.
    Strings(&'static [&'static str]),
    /// `size` zeroed bytes, the export itself, with `before` more in
    /// front of them: room the subsystem fills in before the program
    /// reads it (a table that changes as the program runs, `_mbctype`; a
    /// C++ class's vtable, whose run-time type information is found
    /// through the pointer before it).
    Zeroed { before: u32, size: u32 },
}

/// Bind every import to genuine DLL code when it is available.
pub struct GenuineFirst;

impl ImportPolicy for GenuineFirst {
    fn prefers_subsystem(&self, _dll: &str, _name: &ImportName) -> bool {
        false
    }
}

/// Machine code an import runs as in a 64-bit process (`native_x64`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Native {
    pub code: &'static [u8],
    /// The code ends with `jmp rel32` to the import's own system call (for
    /// what it cannot finish alone); the last four bytes are its
    /// displacement, filled in by [`placed`].
    pub slow: bool,
}

/// How a process's first thread enters BaseThreadInitThunk(TRUE, entry
/// point, PEB) (`SystemCalls::thread_start`), as Windows' RtlUserThreadStart
/// calls it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstThread {
    /// The stack pointer, at a call's return address (the thread-end
    /// thunk), the stack 16-byte aligned before that call.
    pub sp: u64,
    /// What goes on the stack: (address, bytes).
    pub stack: Vec<(u64, Vec<u8>)>,
    /// RCX (ECX), RDX (EDX), R8: the initial-thread flag, the entry point
    /// and, for x64, the PEB (x86's `__fastcall` has it on the stack).
    pub registers: [u64; 3],
}

/// The first thread's start for a stack ending at `top`.
pub fn first_thread(x64: bool, top: u64, thread_return: u64, entry: u64, peb: u64) -> FirstThread {
    let sp = (top & !0xF) - 8;
    if x64 {
        FirstThread { sp, stack: vec![(sp, thread_return.to_le_bytes().to_vec())], registers: [1, entry, peb] }
    } else {
        let mut frame = (thread_return as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(&(peb as u32).to_le_bytes());
        FirstThread { sp, stack: vec![(sp, frame)], registers: [1, entry, 0] }
    }
}

/// The first thread's start in an ARM64 process: BaseThreadInitThunk(TRUE,
/// entry point, PEB) in X0, X1, X2, SP 16-byte aligned at `top` and
/// nothing on the stack (the return address is LR, the thread-end thunk,
/// which the runner sets).
pub fn first_thread_arm64(top: u64, entry: u64, peb: u64) -> FirstThread {
    FirstThread { sp: top & !0xF, stack: Vec::new(), registers: [1, entry, peb] }
}

/// `native`'s code as placed at `at`, its slow path jumping to `thunk`.
pub fn placed(native: Native, at: u64, thunk: u64) -> Vec<u8> {
    let mut code = native.code.to_vec();
    if native.slow {
        let end = at + code.len() as u64;
        let displacement = thunk.wrapping_sub(end) as i64 as i32;
        let len = code.len();
        code[len - 4..].copy_from_slice(&displacement.to_le_bytes());
    }
    code
}

/// A 32-bit result as a 64-bit one: small negative values (error codes such
/// as -1) are sign-extended, everything else (addresses and handles below
/// 4 GiB, counts, flags) zero-extended.
pub fn widen(value: u32) -> u64 {
    if value >= 0xFFFF_0000 {
        value as i32 as i64 as u64
    } else {
        value as u64
    }
}

/// Tell `subsystem` its process ended ([`SystemCalls::ended`]), as a host
/// thread in the system for the process: with its lock `lock`. The
/// process's other threads, on host threads of their own, still run until
/// they are stopped and are in their own calls meanwhile; told without
/// the lock, the subsystem took its state while one of them had it
/// (#936: "RefCell already mutably borrowed" in that thread's call, now
/// and then, when a program exits past a thread in its calls).
pub fn tell_ended(lock: &std::sync::Arc<super::lock::BigLock>, subsystem: &dyn SystemCalls) {
    let _hold = super::lock::Hold::new(lock);
    subsystem.ended();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A subsystem that notes, when told its process ended, whether the
    /// host thread telling it holds the process's lock and whether another
    /// thread is in a call then.
    struct Told<'a> {
        in_call: &'a std::sync::atomic::AtomicBool,
        seen: std::cell::Cell<Option<(bool, bool)>>,
    }

    impl SystemCalls for Told<'_> {
        fn arg_count(&self, _dll: &str, _name: &ImportName) -> Option<usize> {
            None
        }

        fn call(&self, _memory: &mut dyn GuestMemory, _dll: &str, _name: &ImportName, _args: &Args, _caller: u32) -> Option<ApiOutcome> {
            None
        }

        fn ended(&self) {
            self.seen.set(Some((crate::lock::holding(), self.in_call.load(std::sync::atomic::Ordering::SeqCst))));
        }
    }

    /// #936: a program exits while another of its threads, on a host
    /// thread of its own, is in a call (it holds the process's lock). The
    /// subsystem is told of the end with the lock, so after that call, not
    /// in the middle of it. Whatever the timing: the other thread is in
    /// its call before the end is told, and leaves it only some time
    /// later (without the lock the end was told at once, in the call).
    #[test]
    fn the_subsystem_is_told_of_the_end_with_the_lock_not_during_another_threads_call() {
        use ::std::sync::atomic::{AtomicBool, Ordering};
        let lock = crate::lock::BigLock::new();
        let in_call = AtomicBool::new(false);
        let told = Told { in_call: &in_call, seen: std::cell::Cell::new(None) };
        let entered = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let hold = crate::lock::Hold::new(&lock);
                in_call.store(true, Ordering::SeqCst);
                entered.wait();
                std::thread::sleep(std::time::Duration::from_millis(30));
                in_call.store(false, Ordering::SeqCst);
                drop(hold);
            });
            entered.wait();
            tell_ended(&lock, &told);
        });
        assert_eq!(told.seen.get(), Some((true, false)), "(told with the lock, told during another thread's call)");
        assert!(!lock.held(), "the lock is given back");
    }

    #[test]
    fn a_calls_arguments_are_kept_without_allocating() {
        // Every system call builds its Args: on bare metal, two lists on
        // the heap per call were millions of heap calls a second (#390).
        let (args, made) = crate::sized::TestHeap::counted(|| Args::from_wide(&[0x1_2345_6789, 7, u64::MAX], true));
        assert_eq!(made, 0);
        assert_eq!(&args[..], [0x2345_6789, 7, u32::MAX]);
        assert_eq!(args.all_wide(), [0x1_2345_6789, 7, u64::MAX]);
        assert_eq!((args.wide(0), args.wide(3)), (0x1_2345_6789, 0));
        assert!(args.x64());
        let (narrow, made) = crate::sized::TestHeap::counted(|| Args::narrow(&[1, 2]));
        assert_eq!(made, 0);
        assert_eq!((&narrow[..], narrow.all_wide(), narrow.x64()), (&[1u32, 2][..], &[1u64, 2][..], false));
        assert!(Args::default().is_empty());
        let full: Vec<u64> = (0..Args::INLINE as u64).collect();
        assert_eq!(crate::sized::TestHeap::counted(|| Args::from_wide(&full, false).len()), (Args::INLINE, 0));
    }

    #[test]
    fn more_arguments_than_fit_inline_spill_to_the_heap() {
        let many: Vec<u64> = (0..40u64).map(|i| i << 32 | i).collect();
        let args = Args::new(many.clone(), true);
        assert_eq!(args.all_wide(), many);
        assert_eq!(args.len(), 40);
        assert_eq!(args[39], 39);
        assert_eq!(args.wide(39), 39 << 32 | 39);
        let narrow: Vec<u32> = (0..20).collect();
        assert_eq!(&Args::narrow(&narrow)[..], narrow);
        assert_eq!(args.clone().all_wide(), many);
    }

    #[test]
    fn the_first_thread_enters_base_thread_init_thunk_as_if_called() {
        // x64: BaseThreadInitThunk(TRUE, entry, PEB) in RCX, RDX, R8, the
        // thread-end thunk as its return address, RSP % 16 == 8.
        let first = first_thread(true, 0x0010_0004, 0x7000_0010, 0x1_4000_1000, 0x7FFD_F000);
        assert_eq!(first.sp, 0x000F_FFF8);
        assert_eq!(first.sp % 16, 8);
        assert_eq!(first.registers, [1, 0x1_4000_1000, 0x7FFD_F000]);
        assert_eq!(first.stack, vec![(0x000F_FFF8, 0x7000_0010u64.to_le_bytes().to_vec())]);
        // x86 (__fastcall): ECX, EDX; the PEB on the stack above the
        // return address.
        let first = first_thread(false, 0x0010_0000, 0x7000_0010, 0x0040_1000, 0x7FFD_F000);
        assert_eq!(first.sp, 0x000F_FFF8);
        assert_eq!(first.registers, [1, 0x0040_1000, 0]);
        assert_eq!(first.stack, vec![(0x000F_FFF8, vec![0x10, 0, 0, 0x70, 0, 0xF0, 0xFD, 0x7F])]);
    }

    #[test]
    fn the_first_arm64_thread_enters_base_thread_init_thunk_with_x0_to_x2() {
        // #140: X0 = TRUE, X1 = entry, X2 = PEB; SP aligned, no frame on
        // the stack (LR holds the return address).
        let first = first_thread_arm64(0x0010_0008, 0x1_4000_1000, 0x7FFD_F000);
        assert_eq!(first.sp, 0x0010_0000);
        assert_eq!(first.registers, [1, 0x1_4000_1000, 0x7FFD_F000]);
        assert!(first.stack.is_empty());
    }
}

/// For the runners' tests of a thread held suspended (#1572): the
/// subsystem's `Rc` is shared by all of a process's host threads, its
/// count not atomic, so a thread touches it only with the process's lock.
#[cfg(test)]
pub(crate) mod held {
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    /// A subsystem that notes whether it was asked to serve requests with
    /// the lock.
    #[derive(Default)]
    pub(crate) struct Serves {
        pub(crate) served_with_lock: std::cell::Cell<Option<bool>>,
    }

    impl SystemCalls for Serves {
        fn arg_count(&self, _dll: &str, _name: &ImportName) -> Option<usize> {
            None
        }

        fn call(&self, _memory: &mut dyn GuestMemory, _dll: &str, _name: &ImportName, _args: &Args, _caller: u32) -> Option<ApiOutcome> {
            None
        }

        fn serve_requests(&self, _memory: &mut dyn GuestMemory) {
            self.served_with_lock.set(Some(crate::lock::holding()));
        }
    }

    /// The subsystem of a process another one suspends the running thread
    /// of and then ends, all while that thread is about to run its code
    /// ([`EndedWhileHeld::suspends_and_ends`]): one interrupt says both.
    pub(crate) struct EndedWhileHeld {
        thread: u32,
        ended: std::sync::Arc<std::sync::atomic::AtomicBool>,
        /// How many rounds the thread was held for.
        pub(crate) rounds: std::cell::Cell<u32>,
    }

    impl EndedWhileHeld {
        pub(crate) const CODE: u32 = 0x1545;
        /// A thread held for so many rounds saw nothing of the end: it is
        /// let go, for the test to fail and not to hang.
        const LOST: u32 = 50;

        pub(crate) fn new(thread: u32) -> Self {
            Self { thread, ended: Default::default(), rounds: Default::default() }
        }

        /// What the other process does, for `CpuFlags::stall`.
        pub(crate) fn suspends_and_ends(&self, space: std::sync::Arc<crate::space::AddressSpace>) -> Box<dyn FnOnce() + Send> {
            let (thread, ended) = (self.thread, self.ended.clone());
            Box::new(move || {
                crate::suspend::suspend(thread);
                ended.store(true, std::sync::atomic::Ordering::SeqCst);
                space.interrupt();
            })
        }
    }

    impl SystemCalls for EndedWhileHeld {
        fn arg_count(&self, _dll: &str, _name: &ImportName) -> Option<usize> {
            None
        }

        fn call(&self, _memory: &mut dyn GuestMemory, _dll: &str, _name: &ImportName, _args: &Args, _caller: u32) -> Option<ApiOutcome> {
            None
        }

        fn serve_requests(&self, _memory: &mut dyn GuestMemory) {
            self.rounds.set(self.rounds.get() + 1);
            if self.rounds.get() == Self::LOST {
                crate::suspend::forget(self.thread);
            }
        }

        fn interrupted(&self, _memory: &mut dyn GuestMemory) -> Option<u32> {
            self.ended.load(std::sync::atomic::Ordering::SeqCst).then_some(Self::CODE)
        }
    }

    /// The subsystem of a process that lets the thread it holds go on and
    /// ends right after (`ends`), as a crash does once its dump is written
    /// (#2893): both between two looks of the held thread.
    pub(crate) struct LetGoAndEnds {
        pub(crate) thread: u32,
        pub(crate) ends: Box<dyn Fn()>,
    }

    impl SystemCalls for LetGoAndEnds {
        fn arg_count(&self, _dll: &str, _name: &ImportName) -> Option<usize> {
            None
        }

        fn call(&self, _memory: &mut dyn GuestMemory, _dll: &str, _name: &ImportName, _args: &Args, _caller: u32) -> Option<ApiOutcome> {
            None
        }

        fn serve_requests(&self, _memory: &mut dyn GuestMemory) {
            crate::suspend::resume(self.thread);
            (self.ends)();
        }
    }

    /// The count of `calls` another thread sees while `serve` (a held
    /// thread's serving, on this thread) waits for `lock`, which that other
    /// thread holds meanwhile: the held thread must not have touched it
    /// yet. Driven by order, not time: the other thread looks once this
    /// one spins for the lock, and gives it up after.
    pub(crate) fn count_while_waiting_for_the_lock(lock: &std::sync::Arc<crate::lock::BigLock>, calls: &std::rc::Rc<dyn SystemCalls>, serve: impl FnOnce()) -> usize {
        /// The `Rc`, looked at from the other thread only while this one
        /// waits for the lock (its count changes are ordered before the
        /// spin's SeqCst count, which the other thread waited for).
        struct Peek(*const std::rc::Rc<dyn SystemCalls>);
        // SAFETY: see above.
        unsafe impl Send for Peek {}
        let peek = Peek(calls);
        let spun = lock.times_spun();
        let taken = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let other = scope.spawn(|| {
                let peek = peek;
                lock.acquire();
                taken.wait();
                let started = std::time::Instant::now();
                while lock.times_spun() == spun {
                    assert!(started.elapsed() < std::time::Duration::from_secs(10), "the held thread never waited for the lock");
                    std::thread::yield_now();
                }
                // SAFETY: the `Rc` outlives this scope, and its owner
                // waits for the lock this thread holds.
                let count = std::rc::Rc::strong_count(unsafe { &*peek.0 });
                lock.release();
                count
            });
            taken.wait();
            serve();
            other.join().unwrap()
        })
    }
}
