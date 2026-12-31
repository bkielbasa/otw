//! Concurrent console reads get input in the order they began (#2680), as
//! `conread2633.c order-file` measured on Windows Server 2025 and 2022:
//! a waiting read takes nothing while an earlier read of the same console
//! still waits, the end or cancellation of the earlier read wakes the next
//! when more input is already there, and a read whose thread left it
//! without ending it (an exception, `SetThreadContext`, thread or process
//! exit) does not hold up the others.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use otw_win32_core::kernel::memory::{FullRegisters, Registers, Resume};
use otw_win32_core::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use otw_win32_core::win32::nt6::testing::Sparse;
use otw_win32_core::win32::sync::limit_testing::{back_on_the_cpu, hold_clocks, Worker};
use otw_win32_core::win32::ThreadRun;

const BUFFER: u32 = 0x2000;
const OUT: u32 = 0x3000;
const CONTEXT: u32 = 0x4000;
const FRAME: u32 = 0x2F_F000;
const SP: u32 = 0x2F_FC00;
const TIB: u32 = 0x7EFD_0000;
const STD_INPUT: u32 = STD_HANDLES[0];
const KERNEL: &str = "KERNEL32.dll";
const NTDLL: &str = "ntdll.dll";
const UCRT: &str = "ucrtbase.dll";

struct Turn {
    ctx: ApiContext,
    m: Worker,
    pid: u32,
    thread: u32,
    console: u32,
    own_process: bool,
}

impl Turn {
    fn new(ptr_size: u32) -> Self {
        hold_clocks();
        let console = with(|s| s.create("order"));
        Self::in_console(console, ptr_size)
    }

    fn in_console(console: u32, ptr_size: u32) -> Self {
        let ctx = ApiContext::default();
        let pid = otw_win32_core::win32::kobj::with(|k| k.new_pid(0, false));
        ctx.shared.borrow_mut().pid = pid;
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        with(|s| s.attach(pid, console));
        let thread = otw_win32_core::win32::tid::new_thread(pid);
        Self { ctx, m: Worker::of(ptr_size, thread), pid, thread, console, own_process: true }
    }

    fn sibling(&self) -> Self {
        let thread = otw_win32_core::win32::tid::new_thread(self.pid);
        Self { ctx: self.ctx.clone(), m: Worker::of(self.m.ptr_size(), thread), pid: self.pid, thread, console: self.console, own_process: false }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), self.m.ptr_size() == 8);
        loop {
            otw_win32_core::win32::sync::whole_slice(&self.ctx);
            let answer = SystemCalls::call(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value;
            if !self.m.is_off() || self.ctx.shared.borrow().sync.waits_for_thread(self.thread) {
                return answer;
            }
            back_on_the_cpu(&self.ctx, &mut self.m);
        }
    }

    fn can_go(&mut self) -> bool {
        otw_win32_core::win32::sync::can_go(&self.ctx, &mut self.m, self.thread, 0, false)
    }

    fn types(&self, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        with(|s| s.consoles.get_mut(&self.console).unwrap().type_text(&units));
        input_came(self.console);
    }

    fn start_kind(&mut self, kind: &str) -> u32 {
        match kind {
            "ReadConsoleA" | "ReadConsoleW" | "ReadFile" => self.call(KERNEL, kind, &[STD_INPUT, BUFFER, 64, OUT, 0]),
            "ReadConsoleInputW" => self.call(KERNEL, kind, &[STD_INPUT, BUFFER, 1, OUT]),
            "_getch" => self.call(UCRT, kind, &[]),
            "fgets" => {
                let stdin = self.call(UCRT, "__acrt_iob_func", &[0]);
                self.call(UCRT, "fgets", &[BUFFER, 64, stdin])
            }
            _ => panic!("{kind}"),
        }
    }

    fn text_of(&mut self, kind: &str, answer: u32) -> String {
        match kind {
            "_getch" => char::from(answer as u8).to_string(),
            "ReadConsoleInputW" => {
                assert_eq!((answer, self.m.read_u32(OUT)), (1, Some(1)));
                let down = self.m.read_u32(BUFFER + 4).unwrap();
                let ch = self.m.read_bytes(BUFFER + 14, 1).unwrap()[0] as char;
                format!("{ch}{}", if down != 0 { 'v' } else { '^' })
            }
            "fgets" => {
                assert_eq!(answer, BUFFER);
                self.m.read_bytes(BUFFER, 64).unwrap().into_iter().take_while(|&b| b != 0).map(char::from).collect()
            }
            _ => {
                assert_eq!(answer, 1);
                let n = self.m.read_u32(OUT).unwrap() as usize;
                let wide = kind.ends_with('W');
                let size = if wide { 2 } else { 1 };
                self.m.read_bytes(BUFFER, n * size).unwrap().chunks(size).map(|c| c[0] as char).collect()
            }
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if self.own_process {
            process_ended(self.pid);
            otw_win32_core::win32::kobj::with(|k| k.end(self.pid, 0));
        } else {
            otw_win32_core::win32::tid::thread_ended(self.thread);
        }
    }
}

#[test]
fn two_readers_get_lines_and_records_in_the_order_they_began() {
    for ptr_size in [4, 8] {
        // Across ReadFile, ReadConsoleA, ReadConsoleW, ReadConsoleInputW and _getch;
        // fgets on two processes (within one process stdin's stream lock already orders them).
        for kind in ["ReadFile", "ReadConsoleA", "ReadConsoleW", "ReadConsoleInputW", "_getch", "fgets"] {
            let mut first = Turn::new(ptr_size);
            let mut second = if kind == "fgets" { Turn::in_console(first.console, ptr_size) } else { first.sibling() };
            first.start_kind(kind);
            second.start_kind(kind);
            assert!(first.m.is_off() && second.m.is_off(), "{kind} {ptr_size}");

            let typed = if matches!(kind, "ReadConsoleInputW" | "_getch") { "xy" } else { "one\rtwo\r" };
            first.types(typed);

            // Even when the second is looked at or called before the first runs,
            // it waits behind the first and takes nothing.
            assert!(!second.can_go(), "{kind} {ptr_size}: second must wait for first");
            assert!(first.can_go(), "{kind} {ptr_size}: first can go");

            // A third reader arriving after input is already buffered also queues behind both.
            let mut third = if kind == "fgets" { Turn::in_console(first.console, ptr_size) } else { first.sibling() };
            third.start_kind(kind);
            assert!(third.m.is_off(), "{kind} {ptr_size}: newcomer must not steal buffered input");

            back_on_the_cpu(&first.ctx, &mut first.m);
            let a1 = first.start_kind(kind);
            assert!(!first.m.is_off(), "{kind} {ptr_size}");
            let got1 = first.text_of(kind, a1);

            // Now the second is at the head and can go at once with what remained.
            assert!(second.can_go(), "{kind} {ptr_size}: second goes after first ends");
            assert!(!third.can_go(), "{kind} {ptr_size}: third still behind second");
            back_on_the_cpu(&second.ctx, &mut second.m);
            let a2 = second.start_kind(kind);
            assert!(!second.m.is_off(), "{kind} {ptr_size}");
            let got2 = second.text_of(kind, a2);

            let (want1, want2) = match kind {
                "ReadConsoleInputW" => ("xv", "x^"),
                "_getch" => ("x", "y"),
                "fgets" => ("one\n", "two\n"),
                _ => ("one\r\n", "two\r\n"),
            };
            assert_eq!((got1.as_str(), got2.as_str()), (want1, want2), "{kind} {ptr_size}");

            let more = if matches!(kind, "ReadConsoleInputW" | "_getch") { "z" } else { "three\r" };
            first.types(more);
            back_on_the_cpu(&third.ctx, &mut third.m);
            let a3 = third.start_kind(kind);
            assert!(!third.m.is_off(), "{kind} {ptr_size}");
            let want3 = match kind {
                "ReadConsoleInputW" => "yv",
                "_getch" => "z",
                "fgets" => "three\n",
                _ => "three\r\n",
            };
            assert_eq!(third.text_of(kind, a3), want3, "{kind} {ptr_size}");
        }
    }
}

/// Host threads that sleep where they stand (with the 1 s slow look disabled):
/// when two lines arrive in one burst ("first\rsecond\r"), the first reader
/// takes "first\r\n" and its completion wakes the second to take "second\r\n".
#[test]
fn two_lines_at_once_wake_the_second_reader_as_the_first_ends() {
    // (Only a test that fails waits so long.)
    const LONG: ::std::time::Duration = ::std::time::Duration::from_secs(120);

    struct Asleep {
        memory: Sparse,
        thread: u32,
    }
    impl GuestMemory for Asleep {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn current_thread(&self) -> u32 {
            self.thread
        }
    }

    for ptr_size in [4u32, 8] {
        let owner = Turn::new(ptr_size);
        let (pid, wide) = (owner.pid, ptr_size == 8);
        let spawn_reader = || {
            let thread = otw_win32_core::win32::tid::new_thread(pid);
            let (tx, rx) = ::std::sync::mpsc::channel();
            let handle = ::std::thread::spawn(move || {
                otw_win32_core::win32::sync::idle::no_slow_look_on_this_thread();
                let before = otw_win32_core::win32::sync::idle::fallbacks_of_this_thread();
                let ctx = ApiContext::default();
                ctx.shared.borrow_mut().pid = pid;
                ctx.shared.borrow_mut().x64 = wide;
                let mut m = Asleep { memory: Sparse::new(ptr_size), thread };
                let args = Args::from_wide(&[STD_INPUT as u64, BUFFER as u64, 64, OUT as u64, 0], wide);
                let ret = SystemCalls::call(&ctx, &mut m, KERNEL, &ImportName::ByName("ReadFile".into()), &args, 0).unwrap().value;
                let n = m.read_u32(OUT).unwrap() as usize;
                let text = String::from_utf8(m.read_bytes(BUFFER, n).unwrap()).unwrap();
                let after = otw_win32_core::win32::sync::idle::fallbacks_of_this_thread();
                otw_win32_core::win32::tid::thread_ended(thread);
                tx.send((ret, text, after.0 - before.0, after.1 - before.1)).unwrap();
            });
            let deadline = ::std::time::Instant::now() + LONG;
            while !cancel::is_reading(pid, thread) {
                assert!(::std::time::Instant::now() < deadline, "reader {thread} did not park");
                ::std::thread::yield_now();
            }
            (rx, handle)
        };

        let (rx1, h1) = spawn_reader();
        let (rx2, h2) = spawn_reader();

        // Both wake for the two lines; whichever looks first, the second waits
        // behind the first and is woken again as the first ends.
        owner.types("first\rsecond\r");

        let (ret1, got1, finds1, looks1) = rx1.recv_timeout(LONG).expect("first reader finishes");
        let (ret2, got2, finds2, looks2) = rx2.recv_timeout(LONG).expect("second reader woken by first's end");
        h1.join().unwrap();
        h2.join().unwrap();
        assert_eq!((ret1, got1.as_str(), finds1, looks1), (1, "first\r\n", 0, 0), "ptr_size {ptr_size}");
        assert_eq!((ret2, got2.as_str(), finds2, looks2), (1, "second\r\n", 0, 0), "ptr_size {ptr_size}");
    }
}

#[test]
fn cancelling_a_reader_unblocks_the_next_or_leaves_the_first_in_place() {
    for ptr_size in [4, 8] {
        // 1. Cancelling the first reader: its zombie swallows the half-typed
        // first line ("abc\r\n"), and the second reader wakes for "d\r\n".
        let mut first = Turn::new(ptr_size);
        let mut second = first.sibling();
        first.start_kind("ReadFile");
        second.start_kind("ReadFile");
        first.types("ab");
        back_on_the_cpu(&first.ctx, &mut first.m);
        first.start_kind("ReadFile");
        assert!(first.m.is_off() && second.m.is_off());

        // Both lines arrive before the cancel completes; cancelling `first`
        // keeps "abc\r\n" for the console's zombie and hands "d\r\n" to `second`.
        assert!(cancel_reads(&first.ctx, None, Some(first.thread)));
        first.types("c\rd\r");
        // Before `first` finishes its cancelled call, `second` still waits so
        // the zombie is in place before `second` looks.
        assert!(!second.can_go());
        back_on_the_cpu(&first.ctx, &mut first.m);
        assert_eq!(first.start_kind("ReadFile"), 0);
        assert!(!first.m.is_off());
        assert_eq!(first.call(KERNEL, "GetLastError", &[]), ERROR_OPERATION_ABORTED);

        assert!(second.can_go());
        back_on_the_cpu(&second.ctx, &mut second.m);
        let a2 = second.start_kind("ReadFile");
        assert_eq!(second.text_of("ReadFile", a2), "d\r\n");

        // 2. Cancelling the second reader while the first still waits:
        // the second aborts at once without waiting for the first.
        let mut first = Turn::new(ptr_size);
        let mut second = first.sibling();
        first.start_kind("ReadFile");
        second.start_kind("ReadFile");
        assert!(cancel_reads(&second.ctx, None, Some(second.thread)));
        assert!(second.can_go(), "a cancelled second reader wakes at once");
        back_on_the_cpu(&second.ctx, &mut second.m);
        assert_eq!(second.start_kind("ReadFile"), 0);
        assert!(!second.m.is_off());
        assert_eq!(second.call(KERNEL, "GetLastError", &[]), ERROR_OPERATION_ABORTED);

        // Its zombie takes the next line, and the first reader (still first)
        // gets the one after that, ahead of a third reader.
        let mut third = first.sibling();
        third.start_kind("ReadFile");
        first.types("zomb\rkeep\rlater\r");
        back_on_the_cpu(&first.ctx, &mut first.m);
        let a1 = first.start_kind("ReadFile");
        assert_eq!(first.text_of("ReadFile", a1), "keep\r\n");
        back_on_the_cpu(&third.ctx, &mut third.m);
        let a3 = third.start_kind("ReadFile");
        assert_eq!(third.text_of("ReadFile", a3), "later\r\n");
    }
}

/// A thread's memory with guest registers and `request_resume` tracking,
/// for `SetThreadContext(GetCurrentThread(), ...)` and SEH unwind calls.
struct Movable {
    memory: Sparse,
    thread: u32,
    off: bool,
    at_call: FullRegisters,
    other: Option<(u32, FullRegisters)>,
    resumed: Option<FullRegisters>,
}

impl Movable {
    fn new(ptr_size: u32, thread: u32) -> Self {
        let mut memory = Sparse::new(ptr_size);
        // Return address at SP, and an empty 32-bit SEH frame at FRAME.
        let back = 0x40_1800u64.to_le_bytes();
        memory.write_bytes(SP, &back[..ptr_size as usize]).unwrap();
        memory.write_u32(TIB, FRAME).unwrap();
        memory.write_u32(FRAME, u32::MAX).unwrap();
        let mut at_call = FullRegisters { rip: 0x7000_0040, eflags: 0x246, ..FullRegisters::default() };
        at_call.gpr[4] = u64::from(SP);
        Self { memory, thread, off: false, at_call, other: None, resumed: None }
    }
}

impl GuestMemory for Movable {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn current_tib(&self) -> u32 {
        TIB
    }
    fn suspend_thread(&mut self) -> bool {
        self.off = true;
        true
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(self.at_call.clone())
    }
    fn registers(&mut self) -> Option<Registers> {
        let g = |i: usize| self.at_call.gpr[i] as u32;
        Some(Registers { eax: g(0), ecx: g(1), edx: g(2), ebx: g(3), esp: g(4), ebp: g(5), esi: g(6), edi: g(7) })
    }
    fn thread_registers(&mut self, id: u32) -> Option<FullRegisters> {
        self.other.as_ref().filter(|(t, _)| *t == id).map(|(_, r)| r.clone())
    }
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.resumed = Some(registers);
    }
    fn request_resume(&mut self, r: Resume) {
        let mut full = FullRegisters { rip: u64::from(r.eip), ..FullRegisters::default() };
        full.gpr[4] = u64::from(r.esp);
        self.resumed = Some(full);
    }
    fn resume_pending(&self) -> bool {
        self.resumed.is_some()
    }
}

#[test]
fn a_reader_whose_thread_left_its_read_does_not_hold_up_the_next_one() {
    for ptr_size in [4u32, 8] {
        let wide = ptr_size == 8;

        // 1. Thread A begins ReadFile (comes off the CPU) and then leaves via
        // SetThreadContext(GetCurrentThread(), &ctx) without remaking ReadFile.
        {
            let mut second = Turn::new(ptr_size);
            let thread_a = otw_win32_core::win32::tid::new_thread(second.pid);
            let mut a = Movable::new(ptr_size, thread_a);
            let read_args = Args::from_wide(&[STD_INPUT as u64, BUFFER as u64, 64, OUT as u64, 0], wide);
            otw_win32_core::win32::sync::whole_slice(&second.ctx);
            SystemCalls::call(&second.ctx, &mut a, KERNEL, &ImportName::ByName("ReadFile".into()), &read_args, 0).unwrap();
            assert!(a.off && cancel::is_reading(second.pid, thread_a));

            second.start_kind("ReadFile");
            assert!(second.m.is_off());

            // SetThreadContext on Thread A itself moves its PC to 0x60_0000.
            a.off = false;
            a.write_bytes(CONTEXT, &[0u8; 0x4D0]).unwrap();
            if wide {
                a.write_u32(CONTEXT + 0x30, 0x10_0001).unwrap();
                a.write_u64(CONTEXT + 0x98, u64::from(SP)).unwrap();
                a.write_u64(CONTEXT + 0xF8, 0x60_0000).unwrap();
            } else {
                a.write_u32(CONTEXT, 0x1_0001).unwrap();
                a.write_u32(CONTEXT + 0xB8, 0x60_0000).unwrap();
                a.write_u32(CONTEXT + 0xC4, SP).unwrap();
            }
            let self_handle = if wide { 0xFFFF_FFFF_FFFF_FFFE } else { 0xFFFF_FFFE };
            let set_args = Args::from_wide(&[self_handle, u64::from(CONTEXT)], wide);
            otw_win32_core::win32::sync::whole_slice(&second.ctx);
            let set = SystemCalls::call(&second.ctx, &mut a, KERNEL, &ImportName::ByName("SetThreadContext".into()), &set_args, 0).unwrap();
            assert_eq!((set.value, a.resumed.as_ref().map(|r| r.rip)), (1, Some(0x60_0000)));
            assert!(!cancel::is_reading(second.pid, thread_a), "left by SetThreadContext");

            // Thread B gets the first line typed, with nothing lost to a zombie.
            second.types("after-stc\r");
            assert!(second.can_go(), "SetThreadContext {ptr_size}");
            back_on_the_cpu(&second.ctx, &mut second.m);
            let ans = second.start_kind("ReadFile");
            assert_eq!(second.text_of("ReadFile", ans), "after-stc\r\n");
            otw_win32_core::win32::tid::thread_ended(thread_a);
        }

        // 2. Thread A begins ReadFile (comes off the CPU) and then unwinds out
        // via an exception handler (RtlRestoreContext on x64, RtlUnwind on x86).
        {
            let mut second = Turn::new(ptr_size);
            let thread_a = otw_win32_core::win32::tid::new_thread(second.pid);
            let mut a = Movable::new(ptr_size, thread_a);
            let read_args = Args::from_wide(&[STD_INPUT as u64, BUFFER as u64, 64, OUT as u64, 0], wide);
            otw_win32_core::win32::sync::whole_slice(&second.ctx);
            SystemCalls::call(&second.ctx, &mut a, KERNEL, &ImportName::ByName("ReadFile".into()), &read_args, 0).unwrap();
            assert!(a.off && cancel::is_reading(second.pid, thread_a));

            second.start_kind("ReadFile");
            assert!(second.m.is_off());

            a.off = false;
            if wide {
                a.write_bytes(CONTEXT, &[0u8; 0x4D0]).unwrap();
                a.write_u32(CONTEXT + 0x30, 0x10_0001).unwrap();
                a.write_u64(CONTEXT + 0x98, u64::from(SP)).unwrap();
                a.write_u64(CONTEXT + 0xF8, 0x60_0000).unwrap();
                let unwind = Args::from_wide(&[u64::from(CONTEXT), 0], true);
                otw_win32_core::win32::sync::whole_slice(&second.ctx);
                SystemCalls::call(&second.ctx, &mut a, NTDLL, &ImportName::ByName("RtlRestoreContext".into()), &unwind, 0).unwrap();
            } else {
                let unwind = Args::from_wide(&[u64::from(FRAME), 0x60_0000, 0, 0], false);
                otw_win32_core::win32::sync::whole_slice(&second.ctx);
                SystemCalls::call(&second.ctx, &mut a, NTDLL, &ImportName::ByName("RtlUnwind".into()), &unwind, 0).unwrap();
            }
            assert!(!cancel::is_reading(second.pid, thread_a), "left by exception unwind {ptr_size}");

            second.types("after-eh\r");
            assert!(second.can_go(), "exception unwind {ptr_size}");
            back_on_the_cpu(&second.ctx, &mut second.m);
            let ans = second.start_kind("ReadFile");
            assert_eq!(second.text_of("ReadFile", ans), "after-eh\r\n");
            otw_win32_core::win32::tid::thread_ended(thread_a);
        }

        // 3. Thread A came off the CPU in ReadFile, and when `run_ready_threads`
        // runs it, its guest context runs pure code without remaking ReadFile
        // (returning ThreadRun::Waiting with no console wait).
        {
            struct Runner {
                memory: Sparse,
                main: u32,
                worker: u32,
            }
            impl GuestMemory for Runner {
                fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                    self.memory.read_bytes(va, len)
                }
                fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                    self.memory.write_bytes(va, bytes)
                }
                fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                    self.memory.write_u32(va, value)
                }
                fn ptr_size(&self) -> u32 {
                    self.memory.ptr_size()
                }
                fn current_thread(&self) -> u32 {
                    self.main
                }
                fn waiting_threads(&self) -> Vec<u32> {
                    vec![self.worker]
                }
                fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
                    assert_eq!(id, self.worker);
                    // Thread A ran guest instructions elsewhere without calling ReadFile.
                    Some(ThreadRun::Waiting)
                }
            }

            let mut first = Turn::new(ptr_size);
            let mut second = first.sibling();
            first.start_kind("ReadFile");
            second.start_kind("ReadFile");
            first.types("for-b\r");
            assert!(!second.can_go());

            let main = otw_win32_core::win32::tid::new_thread(first.pid);
            let mut runner = Runner { memory: Sparse::new(ptr_size), main, worker: first.thread };
            assert!(otw_win32_core::win32::sync::run_ready_threads(&first.ctx, &mut runner));
            assert!(!cancel::is_reading(first.pid, first.thread));
            assert!(second.can_go(), "runner cleanup {ptr_size}");
            back_on_the_cpu(&second.ctx, &mut second.m);
            let ans = second.start_kind("ReadFile");
            assert_eq!(second.text_of("ReadFile", ans), "for-b\r\n");
            otw_win32_core::win32::tid::thread_ended(main);
        }

        // 4. Thread exit (zombie takes one line, second gets the next) and
        // process exit (no zombie, second gets the very first line).
        {
            let mut p1 = Turn::new(ptr_size);
            let mut p2 = Turn::in_console(p1.console, ptr_size);
            p1.start_kind("ReadFile");
            p2.start_kind("ReadFile");
            p1.types("first\r");
            assert!(!p2.can_go());
            process_ended(p1.pid);
            assert!(p2.can_go(), "process exit unblocks second reader");
            back_on_the_cpu(&p2.ctx, &mut p2.m);
            let ans = p2.start_kind("ReadFile");
            assert_eq!(p2.text_of("ReadFile", ans), "first\r\n");

            let mut first = Turn::new(ptr_size);
            let mut second = first.sibling();
            first.start_kind("ReadFile");
            second.start_kind("ReadFile");
            first.types("zomb\rreal\r");
            assert!(!second.can_go());
            otw_win32_core::win32::sync::thread_exited(&first.ctx, first.thread, 7);
            assert!(second.can_go(), "thread exit unblocks second reader");
            back_on_the_cpu(&second.ctx, &mut second.m);
            let ans = second.start_kind("ReadFile");
            assert_eq!(second.text_of("ReadFile", ans), "real\r\n");

            // 5. SetThreadContext from another thread on a reader waiting off
            // the CPU: as on Windows (#1570), it finishes its read first (taking
            // the first line) and lands at the new PC, and the second reader
            // then gets the second line.
            let mut second = Turn::new(ptr_size);
            second.ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
            otw_win32_core::win32::nt::ntdll_exports(&second.ctx, &mut second.m);
            let thread_a = otw_win32_core::win32::tid::new_thread(second.pid);
            let mut a = Movable::new(ptr_size, thread_a);
            let read_args = Args::from_wide(&[STD_INPUT as u64, BUFFER as u64, 64, OUT as u64, 0], wide);
            otw_win32_core::win32::sync::whole_slice(&second.ctx);
            SystemCalls::call(&second.ctx, &mut a, KERNEL, &ImportName::ByName("ReadFile".into()), &read_args, 0).unwrap();
            assert!(a.off);
            second.start_kind("ReadFile");

            let mut debugger = Movable::new(ptr_size, otw_win32_core::win32::tid::new_thread(second.pid));
            let mut ret_regs = FullRegisters { rip: 0x40_1800, eflags: 0x246, ..FullRegisters::default() };
            ret_regs.gpr[4] = u64::from(SP + ptr_size);
            debugger.other = Some((thread_a, ret_regs));
            assert!(otw_win32_core::win32::sync::set_stopped_registers(&second.ctx, &mut debugger, thread_a, |full| {
                full.rip = 0x60_0000;
            }));

            second.types("one\rtwo\r");
            assert!(!second.can_go());
            // Run `thread_a` through `run_ready_threads` so `waits` -> `resumed` -> `asleep::land` runs as in the VM.
            struct WakeA<'a>(&'a ApiContext, &'a mut Movable, u32, Args);
            impl GuestMemory for WakeA<'_> {
                fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> { self.1.read_bytes(va, len) }
                fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> { self.1.write_bytes(va, bytes) }
                fn write_u32(&mut self, va: u32, value: u32) -> Option<()> { self.1.write_u32(va, value) }
                fn ptr_size(&self) -> u32 { self.1.ptr_size() }
                fn current_thread(&self) -> u32 { self.2 }
                fn waiting_threads(&self) -> Vec<u32> { vec![self.1.thread] }
                fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
                    assert_eq!(id, self.1.thread);
                    self.1.off = false;
                    otw_win32_core::win32::sync::whole_slice(self.0);
                    let done = SystemCalls::call(self.0, self.1, KERNEL, &ImportName::ByName("ReadFile".into()), &self.3, 0).unwrap();
                    assert_eq!(done.value, 1);
                    Some(ThreadRun::Waiting)
                }
            }
            let mut wake = WakeA(&second.ctx, &mut a, debugger.thread, read_args);
            assert!(otw_win32_core::win32::sync::run_ready_threads(&second.ctx, &mut wake));
            assert_eq!(a.read_u32(OUT), Some(5));
            assert_eq!(a.read_bytes(BUFFER, 5).unwrap(), b"one\r\n");
            assert_eq!(a.resumed.as_ref().map(|r| r.rip), Some(0x60_0000), "landed at SetThreadContext PC {ptr_size}");

            assert!(second.can_go());
            back_on_the_cpu(&second.ctx, &mut second.m);
            let ans = second.start_kind("ReadFile");
            assert_eq!(second.text_of("ReadFile", ans), "two\r\n");
            otw_win32_core::win32::tid::thread_ended(debugger.thread);
            otw_win32_core::win32::tid::thread_ended(thread_a);
        }
    }
}

/// Ctrl+C is a text read's to end by: one behind a read of records or of
/// a character, which goes on, does not wait for it to end, and leaves no
/// Ctrl+C for the next text read.
#[test]
fn ctrl_c_ends_a_text_read_behind_one_that_goes_on() {
    let ctrl_c = Key { vk: b'C' as u16, state: input::LEFT_CTRL_PRESSED, ..Key::char(3) };
    for ptr_size in [4, 8] {
        for ahead in ["ReadConsoleInputW", "_getch"] {
            for kind in ["ReadFile", "ReadConsoleA", "ReadConsoleW"] {
                let what = format!("{kind} behind {ahead} {ptr_size}");
                let mut first = Turn::new(ptr_size);
                let mut second = first.sibling();
                // (No event for the process: only the read is ended.)
                assert_eq!(first.call(KERNEL, "SetConsoleCtrlHandler", &[0, 1]), 1);
                first.start_kind(ahead);
                second.start_kind(kind);
                assert!(first.m.is_off() && second.m.is_off(), "{what}");

                assert_eq!(with(|s| s.consoles.get_mut(&first.console).unwrap().type_key(ctrl_c)), Some(CTRL_C_EVENT));
                raise(first.console, CTRL_C_EVENT);
                assert!(!first.can_go(), "{what}");
                assert!(second.can_go(), "{what}");
                back_on_the_cpu(&second.ctx, &mut second.m);
                assert_eq!(second.start_kind(kind), u32::from(kind != "ReadFile"), "{what}");
                assert_eq!((second.m.is_off(), second.m.read_u32(OUT)), (false, Some(0)), "{what}");
                assert_eq!(second.call(KERNEL, "GetLastError", &[]), ERROR_OPERATION_ABORTED, "{what}");

                second.start_kind(kind);
                assert!(second.m.is_off(), "{what}: the next read waits");
                assert!(!second.can_go(), "{what}: the Ctrl+C was taken");
            }
        }
    }
}

/// A suspended thread's read takes nothing: the next one's goes on, not
/// held up until a ResumeThread that may never come.
#[test]
fn a_suspended_reader_does_not_hold_up_the_next_one() {
    for ptr_size in [4, 8] {
        let mut first = Turn::new(ptr_size);
        let mut second = first.sibling();
        first.start_kind("ReadFile");
        second.start_kind("ReadFile");
        otw_win32_core::kernel::suspend::suspend(first.thread);
        first.types("one\r");
        assert!(!first.can_go() && second.can_go(), "{ptr_size}");
        back_on_the_cpu(&second.ctx, &mut second.m);
        let answer = second.start_kind("ReadFile");
        assert_eq!(second.text_of("ReadFile", answer), "one\r\n");

        // Resumed, it is the first again.
        second.start_kind("ReadFile");
        otw_win32_core::kernel::suspend::resume(first.thread);
        first.types("two\r");
        assert!(first.can_go() && !second.can_go(), "{ptr_size}");
        otw_win32_core::kernel::suspend::forget(first.thread);
    }
}

#[test]
fn narrow_reads_of_split_utf8_bytes_preserve_order_across_threads() {
    for ptr_size in [4, 8] {
        let mut first = Turn::new(ptr_size);
        let mut second = first.sibling();
        assert_eq!(first.call(KERNEL, "SetConsoleCP", &[65001]), 1);
        first.call(KERNEL, "ReadFile", &[STD_INPUT, BUFFER, 1, OUT, 0]);
        second.call(KERNEL, "ReadFile", &[STD_INPUT, BUFFER, 1, OUT, 0]);
        assert!(first.m.is_off() && second.m.is_off());

        // U+0119 is 0xC4 0x99 in UTF-8: the first 1-byte read takes 0xC4 and
        // leaves 0x99 in `read_rest`, which wakes and feeds the second reader.
        first.types("\u{119}\r");
        assert!(!second.can_go());
        back_on_the_cpu(&first.ctx, &mut first.m);
        assert_eq!(first.call(KERNEL, "ReadFile", &[STD_INPUT, BUFFER, 1, OUT, 0]), 1);
        assert_eq!(first.m.read_bytes(BUFFER, 1).unwrap(), vec![0xC4]);

        assert!(second.can_go(), "read_rest wakes the second narrow reader");
        back_on_the_cpu(&second.ctx, &mut second.m);
        assert_eq!(second.call(KERNEL, "ReadFile", &[STD_INPUT, BUFFER, 1, OUT, 0]), 1);
        assert_eq!(second.m.read_bytes(BUFFER, 1).unwrap(), vec![0x99]);
    }
}
