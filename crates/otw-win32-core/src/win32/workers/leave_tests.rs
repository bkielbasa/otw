//! `ExitThread` (and what calls it) inside a thread-pool callback vs a
//! `timeSetEvent` callback (#2677), measured by `scripts/windows-oracle/
//! leave2655.c` (run 52445631447, `testdata/leave2655-windows.txt`).
//!
//! - Every thread-pool callback (`SubmitThreadpoolWork`,
//!   `TrySubmitThreadpoolCallback`, `SetThreadpoolTimer` including periodic
//!   overlap, `SetThreadpoolWait`, `StartThreadpoolIo`,
//!   `BindIoCompletionCallback`, `CreateThreadpool`'s workers,
//!   `QueueUserWorkItem`, `CreateTimerQueueTimer` on worker threads and with
//!   `WT_EXECUTEINTIMERTHREAD`, `RegisterWaitForSingleObject`) that calls
//!   `ExitThread` ends the process at once with `0xC000071C`
//!   (`STATUS_INVALID_THREAD`), telling no DLL.
//! - `timeSetEvent` (`Kind::MmTimer`) may call `ExitThread(code)`: only its
//!   thread ends with `code` (`DLL_THREAD_DETACH` once), and the periodic
//!   timer calls nobody any more.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::kernel::terminate;
use crate::win32::own_code::testing::Noting;
use crate::win32::{sync, LoadedModule};

const INVALID_THREAD: u32 = 0xC000_071C;

const TIMER_ENTRY: u32 = 0x7000_0400;
const CALL_ENTRY: u32 = 0x7000_0410;
const WAIT_ENTRY: u32 = 0x7000_0420;
const WORKER_ENTRY: u32 = 0x7000_0430;
const START_ENTRY: u32 = 0x7000_0440;
const SP: u32 = 0x6ad0_ff38;
const END: u64 = 0x7000_0010;

const K32: &str = "KERNEL32.dll";
const NTDLL: &str = "ntdll.dll";
const U32: &str = "USER32.dll";
const WINMM: &str = "WINMM.dll";

const DLL_BASE: u32 = 0x1000_0000;
const DLL_MAIN: u32 = DLL_BASE + 0x10;
const CALLBACK_AT: u64 = 0x0040_1000;
const ENUM_AT: u32 = 0x0040_2000;
const OUT_AT: u32 = 0x0012_0000;
const DUE_AT_BUF: u32 = 0x0012_0100;
const ENV_AT: u32 = 0x0012_0200;
const OVERLAPPED_AT: u32 = 0x0012_0300;
const WINDOW: u32 = 0x200;

static NEXT_TID: AtomicU32 = AtomicU32::new(0x2677_0000);

struct Harness {
    ctx: ApiContext,
    inner: Noting,
    wide: bool,
    first: u32,
    spawned: Vec<(u32, u32, u32)>,
    ended_thread: Option<(u32, u32)>,
    process_exit: Option<u32>,
    depth: usize,
    detached: u32,
    process_detached: u32,
    enum_exits: bool,
}

impl GuestMemory for Harness {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
        self.inner.write_bytes(va, data)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.inner.write_u32(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.inner.read_bytes_at(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, data: &[u8]) -> Option<()> {
        self.inner.write_bytes_at(va, data)
    }
    fn ptr_size(&self) -> u32 {
        self.inner.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.inner.thread
    }
    fn create_thread(&mut self, entry: u32, param: u32, stack_size: u32) -> Option<u32> {
        let id = NEXT_TID.fetch_add(1, Ordering::Relaxed);
        self.inner.threads.push((entry, param));
        self.inner.stacks.push(stack_size);
        self.spawned.push((id, entry, param));
        Some(id)
    }
    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        self.inner.map_region(preferred, size)
    }
    fn unmap(&mut self, va: u32, size: u32) -> bool {
        self.inner.unmap(va, size)
    }
    fn waiting_threads(&self) -> Vec<u32> {
        self.inner.others.clone()
    }
    fn suspend_thread(&mut self) -> bool {
        self.inner.suspend_thread()
    }
    fn end_thread(&mut self, code: u32) -> bool {
        if self.inner.thread == self.first || self.depth > 0 {
            return false;
        }
        self.ended_thread = Some((self.inner.thread, code));
        true
    }
    fn end_process(&mut self, code: u32) -> bool {
        self.process_exit.get_or_insert(code);
        true
    }
    fn stopping(&self) -> bool {
        self.process_exit.is_some() || sync::leaving(self)
    }
    fn callback_levels(&self) -> Vec<u64> {
        vec![0; self.depth]
    }
    fn registers(&mut self) -> Option<crate::kernel::memory::Registers> {
        self.inner.registers()
    }
    fn full_registers(&mut self) -> Option<crate::kernel::memory::FullRegisters> {
        self.inner.full_registers()
    }
    fn request_resume(&mut self, resume: crate::win32::Resume) {
        self.inner.request_resume(resume);
    }
    fn request_resume_full(&mut self, registers: crate::kernel::memory::FullRegisters) {
        self.inner.request_resume_full(registers);
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        if self.stopping() {
            return None;
        }
        self.depth += 1;
        match func {
            DLL_MAIN => match args[1] as u32 {
                3 => self.detached += 1,
                0 => self.process_detached += 1,
                _ => {}
            },
            ENUM_AT if self.enum_exits => {
                self.call(K32, "ExitThread", &[4]);
            }
            other => panic!("unexpected guest call {other:#x}"),
        }
        self.depth -= 1;
        (!self.stopping()).then_some(1)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_wide(func, &wide).map(|v| v as u32)
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        self.call_guest(func, args)
    }
}

impl Harness {
    fn new(wide: bool) -> Self {
        let first = NEXT_TID.fetch_add(0x20, Ordering::Relaxed);
        let entries = [
            (TIMER_THREAD.to_string(), TIMER_ENTRY),
            (POOL_CALL.to_string(), CALL_ENTRY),
            (WAIT_THREAD.to_string(), WAIT_ENTRY),
            (POOL_WORKER.to_string(), WORKER_ENTRY),
            ("OTW_ThreadStart".to_string(), START_ENTRY),
        ];
        let ctx = ApiContext {
            builtin: std::rc::Rc::new(entries.into_iter().collect()),
            ..ApiContext::default()
        };
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = wide;
            shared.main_thread = first;
            shared.needs_nt = true;
        }
        ctx.modules.borrow_mut().push(LoadedModule {
            name: "told.dll".into(),
            image_base: DLL_BASE,
            size: 0x1000,
            entry: DLL_MAIN,
            ..Default::default()
        });
        crate::win32::dll_notices::initialised(&ctx, DLL_BASE);
        let mut inner = Noting::new(wide);
        inner.suspends = true;
        inner.room = 0x80_0000;
        inner.thread = first;
        Self {
            ctx,
            inner,
            wide,
            first,
            spawned: Vec::new(),
            ended_thread: None,
            process_exit: None,
            depth: 0,
            detached: 0,
            process_detached: 0,
            enum_exits: false,
        }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> ApiOutcome {
        let (ctx, wide) = (self.ctx.clone(), self.wide);
        sync::whole_slice(&ctx);
        let outcome = SystemCalls::call(&ctx, self, dll, &ImportName::ByName(name.into()), &Args::from_wide(args, wide), 0)
            .unwrap_or_else(|| panic!("{dll}!{name} not handled"));
        if let Some(code) = outcome.exit_code {
            self.process_exit.get_or_insert(code);
        }
        outcome
    }

    fn val(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let out = self.call(dll, name, args);
        out.wide.unwrap_or(u64::from(out.value))
    }

    fn entry_name(entry: u32) -> &'static str {
        match entry {
            TIMER_ENTRY => TIMER_THREAD,
            CALL_ENTRY => POOL_CALL,
            WAIT_ENTRY => WAIT_THREAD,
            WORKER_ENTRY => POOL_WORKER,
            START_ENTRY => "OTW_ThreadStart",
            _ => panic!("unknown entry {entry:#x}"),
        }
    }

    fn resumed_pc(&self) -> Option<u64> {
        self.inner
            .resumed_full
            .as_ref()
            .map(|f| f.rip)
            .or_else(|| self.inner.resumed.as_ref().map(|r| u64::from(r.eip)))
    }

    /// Start and step `idx` in `spawned` until it resumes at `CALLBACK_AT`.
    fn enter_spawned_callback(&mut self, idx: usize) -> u32 {
        let (tid, mut entry, mut param) = self.spawned[idx];
        self.inner.thread = tid;
        self.inner.others = vec![self.first];
        sync::runs_again(&self.ctx, tid);
        if entry == START_ENTRY {
            let (real_start, real_param) = self.ctx.shared.borrow_mut().sync.starts.remove(&param).unwrap();
            let ctx = self.ctx.clone();
            crate::win32::dll_notices::thread_begins(&ctx, self);
            if real_start == CALLBACK_AT as u32 {
                return tid;
            }
            entry = real_start;
            param = real_param as u32;
        }
        self.inner.at_entry(SP, END);
        self.inner.resumed = None;
        self.inner.resumed_full = None;
        let name = Self::entry_name(entry);
        self.call(K32, name, &[u64::from(param)]);
        assert_eq!(self.resumed_pc(), Some(CALLBACK_AT), "{name} should enter callback");
        tid
    }

    /// Step an already-running worker thread back into its entry after its
    /// callback returned `0`.
    fn return_from_callback(&mut self, tid: u32, entry: u32, param: u32) {
        self.inner.thread = tid;
        self.inner.others = vec![self.first];
        sync::runs_again(&self.ctx, tid);
        self.inner.returned(0);
        self.inner.resumed = None;
        self.inner.resumed_full = None;
        let name = Self::entry_name(entry);
        self.call(K32, name, &[u64::from(param)]);
    }
}

#[derive(Clone, Copy, Debug)]
enum PoolCase {
    Work,
    SimpleCallback,
    PoolTimer,
    PoolTimerOverlap,
    PoolWait,
    PoolIo,
    BindIo,
    PrivatePool,
    UserWorkItem,
    QueueTimer,
    QueueTimerInTimerThread,
    RegisteredWait,
}

impl PoolCase {
    const ALL: [Self; 12] = [
        Self::Work,
        Self::SimpleCallback,
        Self::PoolTimer,
        Self::PoolTimerOverlap,
        Self::PoolWait,
        Self::PoolIo,
        Self::BindIo,
        Self::PrivatePool,
        Self::UserWorkItem,
        Self::QueueTimer,
        Self::QueueTimerInTimerThread,
        Self::RegisteredWait,
    ];
}

fn setup_and_enter(h: &mut Harness, case: PoolCase) -> (u32, u32, u32) {
    match case {
        PoolCase::Work => {
            let work = h.val(K32, "CreateThreadpoolWork", &[CALLBACK_AT, 0, 0]);
            h.call(K32, "SubmitThreadpoolWork", &[work]);
            let (_, entry, param) = h.spawned[0];
            let tid = h.enter_spawned_callback(0);
            (tid, entry, param)
        }
        PoolCase::SimpleCallback => {
            assert_eq!(h.val(K32, "TrySubmitThreadpoolCallback", &[CALLBACK_AT, 0, 0]), 1);
            let (_, entry, param) = h.spawned[0];
            let tid = h.enter_spawned_callback(0);
            (tid, entry, param)
        }
        PoolCase::PoolTimer => {
            let timer = h.val(K32, "CreateThreadpoolTimer", &[CALLBACK_AT, 0, 0]);
            h.write_u64(DUE_AT_BUF, 0).unwrap();
            h.call(K32, "SetThreadpoolTimer", &[timer, u64::from(DUE_AT_BUF), 0, 0]);
            let (_, entry, param) = h.spawned[0];
            let tid = h.enter_spawned_callback(0);
            (tid, entry, param)
        }
        PoolCase::PoolTimerOverlap => {
            let timer = h.val(K32, "CreateThreadpoolTimer", &[CALLBACK_AT, 0, 0]);
            h.write_u64(DUE_AT_BUF, 0).unwrap();
            h.call(K32, "SetThreadpoolTimer", &[timer, u64::from(DUE_AT_BUF), 20, 0]);
            // Primary enters callback at t=0, spawning OverlapWatcher at index 1.
            let _primary = h.enter_spawned_callback(0);
            h.inner.thread = h.first;
            crate::win32::clock::pass(20);
            // Step OverlapWatcher (index 1), spawning OverlapCall at index 2.
            let (watcher_tid, watcher_entry, watcher_param) = h.spawned[1];
            h.inner.thread = watcher_tid;
            h.inner.others = vec![h.first];
            h.inner.at_entry(SP, END);
            h.inner.resumed = None;
            h.inner.resumed_full = None;
            h.call(K32, Harness::entry_name(watcher_entry), &[u64::from(watcher_param)]);
            let (_, entry, param) = h.spawned[2];
            let tid = h.enter_spawned_callback(2);
            (tid, entry, param)
        }
        PoolCase::PoolWait => {
            let ev = h.val(K32, "CreateEventW", &[0, 1, 1, 0]);
            let wait = h.val(K32, "CreateThreadpoolWait", &[CALLBACK_AT, 0, 0]);
            h.call(K32, "SetThreadpoolWait", &[wait, ev, 0]);
            let (_, entry, param) = h.spawned[0];
            let tid = h.enter_spawned_callback(0);
            (tid, entry, param)
        }
        PoolCase::PoolIo => {
            // Overlapped named pipe handle for CreateThreadpoolIo.
            let name_va = 0x12_0400u32;
            let pipe_name: Vec<u16> = "\\\\.\\pipe\\leave2677_io\0".encode_utf16().collect();
            for (i, unit) in pipe_name.iter().enumerate() {
                h.write_bytes(name_va + (i as u32) * 2, &unit.to_le_bytes()).unwrap();
            }
            let pipe = h.val(
                K32,
                "CreateNamedPipeW",
                &[u64::from(name_va), 0x4000_0003, 0, 1, 64, 64, 0, 0],
            );
            assert_ne!(pipe, u64::MAX);
            let io = h.val(K32, "CreateThreadpoolIo", &[pipe, CALLBACK_AT, 0, 0]);
            assert_ne!(io, 0);
            h.call(K32, "StartThreadpoolIo", &[io]);
            let port = h.ctx.shared.borrow().timer_queues.io_port;
            let key = (1u64 << 63) | 1;
            let ctx = h.ctx.clone();
            assert!(super::io_completion(&ctx, h, port, 4, key, u64::from(OVERLAPPED_AT)));
            let (_, entry, param) = h.spawned[0];
            let tid = h.enter_spawned_callback(0);
            (tid, entry, param)
        }
        PoolCase::BindIo => {
            let name_va = 0x12_0500u32;
            let pipe_name: Vec<u16> = "\\\\.\\pipe\\leave2677_bind\0".encode_utf16().collect();
            for (i, unit) in pipe_name.iter().enumerate() {
                h.write_bytes(name_va + (i as u32) * 2, &unit.to_le_bytes()).unwrap();
            }
            let pipe = h.val(
                K32,
                "CreateNamedPipeW",
                &[u64::from(name_va), 0x4000_0003, 0, 1, 64, 64, 0, 0],
            );
            assert_eq!(h.val(K32, "BindIoCompletionCallback", &[pipe, CALLBACK_AT, 0]), 1);
            let port = h.ctx.shared.borrow().timer_queues.io_port;
            let ctx = h.ctx.clone();
            assert!(super::io_completion(&ctx, h, port, 4, CALLBACK_AT, u64::from(OVERLAPPED_AT)));
            let (_, entry, param) = h.spawned[0];
            let tid = h.enter_spawned_callback(0);
            (tid, entry, param)
        }
        PoolCase::PrivatePool => {
            let pool = h.val(K32, "CreateThreadpool", &[0]);
            assert_ne!(pool, 0);
            let ptr = h.ptr_size();
            h.write_u32(ENV_AT, 3).unwrap();
            h.write_ptr(ENV_AT + ptr, pool).unwrap();
            h.write_u32(ENV_AT + 7 * ptr + 4, 1).unwrap();
            let work = h.val(K32, "CreateThreadpoolWork", &[CALLBACK_AT, 0, u64::from(ENV_AT)]);
            h.call(K32, "SubmitThreadpoolWork", &[work]);
            let (_, entry, param) = h.spawned[0];
            let tid = h.enter_spawned_callback(0);
            (tid, entry, param)
        }
        PoolCase::UserWorkItem => {
            assert_eq!(h.val(K32, "QueueUserWorkItem", &[CALLBACK_AT, 0, 0]), 1);
            let (_, entry, param) = h.spawned[0];
            let tid = h.enter_spawned_callback(0);
            (tid, entry, param)
        }
        PoolCase::QueueTimer => {
            assert_eq!(
                h.val(K32, "CreateTimerQueueTimer", &[u64::from(OUT_AT), 0, CALLBACK_AT, 0, 0, 0, 0]),
                1
            );
            let (_, entry, param) = h.spawned[0];
            let tid = h.enter_spawned_callback(0);
            (tid, entry, param)
        }
        PoolCase::QueueTimerInTimerThread => {
            assert_eq!(
                h.val(
                    K32,
                    "CreateTimerQueueTimer",
                    &[u64::from(OUT_AT), 0, CALLBACK_AT, 0, 0, 0, timers::EXECUTE_IN_TIMER_THREAD],
                ),
                1
            );
            let (_, entry, param) = h.spawned[0];
            let tid = h.enter_spawned_callback(0);
            (tid, entry, param)
        }
        PoolCase::RegisteredWait => {
            let ev = h.val(K32, "CreateEventW", &[0, 1, 1, 0]);
            assert_eq!(
                h.val(
                    K32,
                    "RegisterWaitForSingleObject",
                    &[u64::from(OUT_AT), ev, CALLBACK_AT, 0, u64::from(INFINITE), EXECUTE_ONLY_ONCE],
                ),
                1
            );
            let (_, entry, param) = h.spawned[0];
            let tid = h.enter_spawned_callback(0);
            (tid, entry, param)
        }
    }
}

#[test]
fn exit_thread_in_any_thread_pool_callback_ends_the_process_with_invalid_thread() {
    for wide in [true, false] {
        for case in PoolCase::ALL {
            let mut h = Harness::new(wide);
            let _ = setup_and_enter(&mut h, case);
            let outcome = h.call(K32, "ExitThread", &[4]);
            assert_eq!(outcome.exit_code, Some(INVALID_THREAD), "{case:?} wide={wide}");
            assert_eq!(h.detached, 0, "{case:?} wide={wide}: no DLL_THREAD_DETACH");
            assert_eq!(h.process_detached, 0, "{case:?} wide={wide}: no DLL_PROCESS_DETACH");
        }
    }
}

#[test]
fn every_exit_thread_form_and_nested_callback_in_a_pool_callback_ends_the_process() {
    for wide in [true, false] {
        for way in ["RtlExitUserThread", "FreeLibraryAndExitThread", "nested-EnumWindows"] {
            let mut h = Harness::new(wide);
            let _ = setup_and_enter(&mut h, PoolCase::Work);
            match way {
                "RtlExitUserThread" => {
                    let out = h.call(NTDLL, "RtlExitUserThread", &[7]);
                    assert_eq!(out.exit_code, Some(INVALID_THREAD), "{way} wide={wide}");
                }
                "FreeLibraryAndExitThread" => {
                    let out = h.call(K32, "FreeLibraryAndExitThread", &[0, 6]);
                    assert_eq!(out.exit_code, Some(INVALID_THREAD), "{way} wide={wide}");
                }
                "nested-EnumWindows" => {
                    h.ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
                        hwnd: WINDOW,
                        thread: h.first,
                        wndproc: 0x40_9000,
                        ..Default::default()
                    });
                    h.enum_exits = true;
                    h.call(U32, "EnumWindows", &[u64::from(ENUM_AT), 0]);
                    assert_eq!(h.process_exit, Some(INVALID_THREAD), "{way} wide={wide}");
                }
                _ => unreachable!(),
            }
            assert_eq!((h.detached, h.process_detached), (0, 0), "{way} wide={wide}");
        }
    }
}

#[test]
fn returning_normally_or_terminating_a_pool_thread_does_not_fail_with_invalid_thread() {
    for wide in [true, false] {
        // SubmitThreadpoolWork returning normally through BaseThreadInitThunk.
        let mut h = Harness::new(wide);
        let (tid, _, param) = setup_and_enter(&mut h, PoolCase::Work);
        let call_key = h.ctx.shared.borrow().timer_queues.pool.next_call;
        let _ = param;
        h.return_from_callback(tid, CALL_ENTRY, call_key);
        let ctx = h.ctx.clone();
        let out = crate::win32::nt6::win10::thread_returned(&ctx, &mut h, 0).unwrap();
        assert_eq!(out.exit_code, None, "normal pool_call return wide={wide}");
        assert_eq!(h.ended_thread, Some((tid, 0)));

        // QueueUserWorkItem returning normally through BaseThreadInitThunk (and thread_returned).
        let mut h = Harness::new(wide);
        let (tid, _, _) = setup_and_enter(&mut h, PoolCase::UserWorkItem);
        let ctx = h.ctx.clone();
        let out = crate::win32::nt6::win10::thread_returned(&ctx, &mut h, 0).unwrap();
        assert_eq!(out.exit_code, None, "QueueUserWorkItem BaseThreadInitThunk return wide={wide}");
        assert_eq!(h.ended_thread, Some((tid, 0)));

        let mut h = Harness::new(false);
        let (tid, _, _) = setup_and_enter(&mut h, PoolCase::UserWorkItem);
        h.inner.thread = tid;
        let ctx = h.ctx.clone();
        assert_eq!(ctx.thread_returned(&mut h, 0), None, "QueueUserWorkItem kernel thunk return");

        // TerminateThread / NtTerminateThread on self does not trigger 0xC000071C.
        for (dll, name, args) in [(K32, "TerminateThread", [0xFFFF_FFFEu64, 8]), (NTDLL, "NtTerminateThread", [0, 9])] {
            let mut h = Harness::new(wide);
            let (tid, _, _) = setup_and_enter(&mut h, PoolCase::PoolTimer);
            let out = h.call(dll, name, &args);
            assert_eq!(out.exit_code, None, "{name} wide={wide}");
            assert_eq!(h.ended_thread.map(|(t, _)| t), Some(tid));
            terminate::forget(tid);
        }
    }
}

#[test]
fn a_periodic_time_set_event_callback_may_call_exit_thread_and_calls_nobody_any_more() {
    for wide in [true, false] {
        let mut h = Harness::new(wide);
        let id = h.val(WINMM, "timeSetEvent", &[20, 1, CALLBACK_AT, 0, 1]);
        assert_ne!(id, 0);
        crate::win32::clock::pass(20);
        let (tid, _, _) = setup_mm_callback(&mut h);
        // DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &OUT_AT, 0, FALSE, 2)
        assert_eq!(
            h.val(K32, "DuplicateHandle", &[u64::MAX, 0xFFFF_FFFE, u64::MAX, u64::from(OUT_AT), 0, 0, 2]),
            1
        );
        let dup = h.read_ptr(OUT_AT).unwrap();

        let out = h.call(K32, "ExitThread", &[4]);
        assert_eq!(out.exit_code, None, "timeSetEvent ExitThread wide={wide} must not end process");
        assert_eq!(h.ended_thread, Some((tid, 4)), "only the timer thread ends with code 4");
        assert_eq!(h.detached, 1, "DLL_THREAD_DETACH once");
        assert_eq!(h.process_detached, 0);
        sync::thread_exited(&h.ctx, tid, 4);

        // Main thread observes the exited timer thread and no further callbacks.
        h.inner.thread = h.first;
        h.inner.others.clear();
        assert_eq!(h.val(K32, "WaitForSingleObject", &[dup, 0]), 0);
        assert_eq!(h.val(K32, "GetExitCodeThread", &[dup, u64::from(OUT_AT + 16)]), 1);
        assert_eq!(h.read_u32(OUT_AT + 16), Some(4));

        let spawned_before = h.spawned.len();
        crate::win32::clock::pass(300);
        assert_eq!(h.spawned.len(), spawned_before, "periodic timer calls nobody any more");

        // And the last thread leaving afterwards still ends the process cleanly.
        let end = h.call(K32, "ExitThread", &[0]);
        assert_eq!(end.exit_code, Some(0));
    }
}

fn setup_mm_callback(h: &mut Harness) -> (u32, u32, u32) {
    let (_, entry, param) = h.spawned[0];
    let tid = h.enter_spawned_callback(0);
    (tid, entry, param)
}
