//! Initial notifications of `NotifyIpInterfaceChange`,
//! `NotifyUnicastIpAddressChange` and `NotifyRouteChange2` (#2615), against
//! `testdata/ipchg2615-windows.txt` (`scripts/windows-oracle/ipchg2615.c`,
//! run 53296284848 on Windows Server 2025 and 2022, x86 and x64): the
//! initial callback runs as the calling thread's own code before the call
//! returns, so it sees the caller's thread id, writes `*NotificationHandle`
//! after the callback returns, and can still come off the CPU when waiting
//! for another thread (#225).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::{FullRegisters, Registers, Resume};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::apc::APC_RETURN;
use crate::win32::own_code::testing::Noting;
use crate::win32::{ApiOutcome, GuestMemoryAt};

const WINDOWS: &str = include_str!("testdata/ipchg2615-windows.txt");
const RETURN_ENTRY: u32 = 0x7000_0430;
const APIS: [&str; 3] = ["NotifyIpInterfaceChange", "NotifyUnicastIpAddressChange", "NotifyRouteChange2"];
const FAMILIES: [(u32, &str); 3] = [(AF_UNSPEC, "AF_UNSPEC"), (AF_INET, "AF_INET"), (AF_INET6, "AF_INET6")];

fn process(wide: bool) -> (ApiContext, Noting) {
    let ctx = ApiContext { builtin: std::rc::Rc::new([(APC_RETURN.to_string(), RETURN_ENTRY)].into_iter().collect()), ..ApiContext::default() };
    ctx.shared.borrow_mut().x64 = wide;
    let mut memory = Noting::new(wide);
    memory.thread = ctx.new_thread_id(1);
    (ctx, memory)
}

fn syscall(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u64]) -> ApiOutcome {
    let wide = memory.ptr_size() == 8;
    let call_args = if wide {
        Args::new(args.to_vec(), true)
    } else {
        Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>())
    };
    SystemCalls::call(ctx, memory, dll, &ImportName::ByName(name.into()), &call_args, 0).unwrap_or_else(|| panic!("{dll}!{name}"))
}

fn measured_line(prefix: &str) -> &'static str {
    WINDOWS.lines().find(|line| line.starts_with(prefix)).unwrap_or_else(|| panic!("missing line: {prefix}"))
}

#[test]
fn initial_notification_runs_on_calling_thread_before_returning_across_widths_and_high_pointers() {
    // 64-bit x64: caller stack, callback, CallerContext and &handle all above 4 GiB.
    const SP64: u64 = 0x8_0000_7fc8;
    const CALLER64: u64 = 0x1_0040_2000;
    const CB64: u64 = 0x1_6316_fe20;
    const CTX64: u64 = 0x8_0000_0042;
    const OUT64: u64 = 0x8_0000_0100;
    const SENTINEL64: u64 = 0xDEAD_BEEF_CAFE_BABE;

    for api in APIS {
        for (fam, fam_name) in FAMILIES {
            let line = measured_line(&format!("{api} {fam_name} init=1: "));
            assert!(line.contains("ret=0") && line.contains("in_call=1 same_tid=1 ctx_ok=1 row_null=1 type=3 cb_h=sentinel cb_h_eq_final=0 final_h=set"), "{line}");

            let (ctx, mut m) = process(true);
            let caller_tid = m.thread;
            m.write_u64_at(SP64, CALLER64).unwrap();
            m.write_u64_at(OUT64, SENTINEL64).unwrap();
            let mut at_call = FullRegisters::default();
            at_call.gpr[4] = SP64;
            at_call.gpr[3] = 0x5EB0_1234_5678; // rbx
            at_call.gpr[5] = 0x8_0000_7ff0; // rbp
            at_call.xmm[6] = [0x66; 16];
            m.full = Some(at_call);

            let out = syscall(&ctx, &mut m, "IPHLPAPI.dll", api, &[u64::from(fam), CB64, CTX64, 1, OUT64]);
            assert_eq!(out.wide, Some(NO_ERROR), "{api} {fam_name}");
            assert!(m.threads.is_empty(), "{api} {fam_name}: must not spawn another thread: {:x?}", m.threads);
            assert!(m.calls.is_empty(), "{api} {fam_name}: must not call nested from Rust: {:x?}", m.calls);

            // On the way out, the calling thread enters the callback as its own code.
            let went = m.resumed_full.clone().expect("calling thread enters callback as own_code");
            assert_eq!(went.rip, CB64, "{api} {fam_name}");
            assert_eq!((went.gpr[1], went.gpr[2], went.gpr[8]), (CTX64, 0, u64::from(INITIAL_NOTIFICATION)), "{api} {fam_name}");
            assert!(went.gpr[4] < SP64 && went.gpr[4] % 16 == 8, "{api} {fam_name}: rsp={:#x}", went.gpr[4]);
            assert_eq!(m.read_u64_at(went.gpr[4]), Some(u64::from(RETURN_ENTRY)), "{api} {fam_name}");
            assert_eq!(m.read_u64_at(SP64), Some(CALLER64), "{api} {fam_name}: caller return address intact");

            // Inside the callback: GetCurrentThreadId() is the caller's, and *NotificationHandle is still sentinel.
            assert_eq!(syscall(&ctx, &mut m, "KERNEL32.dll", "GetCurrentThreadId", &[]).value, caller_tid);
            assert_eq!(m.read_u64_at(OUT64), Some(SENTINEL64), "{api} {fam_name}: handle written only after initial callback returns");

            // Callback returns into OTW_ApcReturn -> *NotificationHandle written, caller resumed with NO_ERROR.
            m.returned(0);
            m.resumed_full = None;
            syscall(&ctx, &mut m, "KERNEL32.dll", APC_RETURN, &[]);
            let back = m.resumed_full.clone().expect("resumes at caller after initial callback");
            assert_eq!((back.rip, back.gpr[4], back.gpr[0]), (CALLER64, SP64 + 8, NO_ERROR), "{api} {fam_name}");
            assert_eq!((back.gpr[3], back.gpr[5], back.xmm[6]), (0x5EB0_1234_5678, 0x8_0000_7ff0, [0x66; 16]), "{api} {fam_name}");

            let handle = m.read_u64_at(OUT64).unwrap();
            assert!(handle != 0 && handle != SENTINEL64 && handle < 1 << 32, "{api} {fam_name}: handle={handle:#x}");
            assert!((0..0x1_0000u32).all(|at| !m.memory.0.contains_key(&at)), "{api} {fam_name}: nothing written in the low 64 KiB");
            assert_eq!(syscall(&ctx, &mut m, "IPHLPAPI.dll", "CancelMibChangeNotify2", &[handle]).wide, Some(NO_ERROR));
            assert_eq!(syscall(&ctx, &mut m, "IPHLPAPI.dll", "CancelMibChangeNotify2", &[handle]).wide, Some(ERROR_INVALID_HANDLE));
        }

        // 32-bit x86: stdcall 3-arg callback frame, then stdcall 5-arg cleanup (`ret 20`).
        const SP32: u32 = 0x1000_fff0;
        const CALLER32: u32 = 0x0040_2345;
        const CB32: u32 = 0x0040_5000;
        const CTX32: u32 = 0x89ab_cdef;
        const OUT32: u32 = 0x0020_0100;
        const SENTINEL32: u32 = 0xDEAD_BEEF;

        let (ctx, mut m) = process(false);
        let caller_tid = m.thread;
        m.at_entry(SP32, u64::from(CALLER32));
        m.write_u32(OUT32, SENTINEL32).unwrap();
        syscall(&ctx, &mut m, "IPHLPAPI.dll", api, &[u64::from(AF_INET), u64::from(CB32), u64::from(CTX32), 1, u64::from(OUT32)]);
        assert!(m.threads.is_empty() && m.calls.is_empty(), "{api} x86");
        let went = m.resumed.expect("x86 enters callback as own_code");
        assert_eq!(went.eip, CB32, "{api} x86");
        assert_eq!(m.read_u32(went.esp), Some(RETURN_ENTRY), "{api} x86");
        let cb_args: Vec<u32> = (0..3).map(|i| m.read_u32(went.esp + 4 + 4 * i).unwrap()).collect();
        assert_eq!(cb_args, [CTX32, 0, INITIAL_NOTIFICATION], "{api} x86");
        assert_eq!(syscall(&ctx, &mut m, "KERNEL32.dll", "GetCurrentThreadId", &[]).value, caller_tid);
        assert_eq!(m.read_u32(OUT32), Some(SENTINEL32), "{api} x86: handle untouched while callback runs");

        m.returned(0);
        m.resumed = None;
        syscall(&ctx, &mut m, "KERNEL32.dll", APC_RETURN, &[]);
        let back = m.resumed.expect("x86 resumes at caller");
        assert_eq!((back.eip, back.esp), (CALLER32, SP32 + 4 + 20), "{api} x86: ret 20 pops 5 stdcall args");
        assert_eq!(back.regs.map(|r| r[0]), Some(NO_ERROR as u32), "{api} x86");
        let handle = m.read_u32(OUT32).unwrap();
        assert!(handle != 0 && handle != SENTINEL32, "{api} x86");
        assert_eq!(syscall(&ctx, &mut m, "IPHLPAPI.dll", "CancelMibChangeNotify2", &[u64::from(handle)]).value, NO_ERROR as u32);

        // ARM64: X0-X2, X30 = OTW_ApcReturn, then back to caller's LR with X19 and SP preserved.
        let (ctx, mut m) = process(true);
        m.arm64 = true;
        m.write_u64_at(OUT64, SENTINEL64).unwrap();
        let mut at_call = FullRegisters::default();
        at_call.arm64_sp = SP64;
        at_call.arm64_x[30] = CALLER64;
        at_call.arm64_x[19] = 0x7777_8888;
        m.full = Some(at_call);
        syscall(&ctx, &mut m, "IPHLPAPI.dll", api, &[u64::from(AF_INET6), CB64, CTX64, 1, OUT64]);
        assert!(m.threads.is_empty() && m.calls.is_empty(), "{api} arm64");
        let went = m.resumed_full.clone().expect("arm64 enters callback as own_code");
        assert_eq!((went.arm64_pc, went.arm64_x[0], went.arm64_x[1], went.arm64_x[2], went.arm64_x[30]), (CB64, CTX64, 0, u64::from(INITIAL_NOTIFICATION), u64::from(RETURN_ENTRY)), "{api} arm64");
        assert_eq!(m.read_u64_at(OUT64), Some(SENTINEL64), "{api} arm64");
        let mut after_cb = went;
        after_cb.arm64_x[0] = 0;
        m.full = Some(after_cb);
        m.resumed_full = None;
        syscall(&ctx, &mut m, "KERNEL32.dll", APC_RETURN, &[]);
        let back = m.resumed_full.clone().expect("arm64 resumes at caller");
        assert_eq!((back.arm64_pc, back.arm64_sp, back.arm64_x[0], back.arm64_x[19]), (CALLER64, SP64, NO_ERROR, 0x7777_8888), "{api} arm64");
        let handle = m.read_u64_at(OUT64).unwrap();
        assert!(handle != 0 && handle != SENTINEL64, "{api} arm64");
        assert_eq!(syscall(&ctx, &mut m, "IPHLPAPI.dll", "CancelMibChangeNotify2", &[handle]).wide, Some(NO_ERROR));
    }
}

#[test]
fn replays_windows_boolean_and_error_cases() {
    const OUT: u64 = 0x8_0000_0100;
    const SENTINEL: u64 = 0xDEAD_BEEF_CAFE_BABE;

    for api in APIS {
        let (ctx, mut m) = process(true);
        m.write_u64_at(0x8_0000_7fc8, 0x1_0040_2000).unwrap();
        let mut full = FullRegisters::default();
        full.gpr[4] = 0x8_0000_7fc8;

        // InitialNotification FALSE (0), dirty high bits (0x100) and non-TRUE byte (0x2): 0 callbacks.
        for raw in [0u64, 0x100, 0x2] {
            if raw != 0 {
                let line = measured_line(&format!("{api} raw_init=0x{raw:x}: "));
                assert!(line.contains("ret=0 calls=0") && line.contains("cancel=0"), "{line}");
            } else {
                let line = measured_line(&format!("{api} AF_INET init=0: "));
                assert!(line.contains("ret=0 calls=0 final_h=set") && line.contains("cancel=0"), "{line}");
            }
            m.full = Some(full.clone());
            m.resumed_full = None;
            m.write_u64_at(OUT, SENTINEL).unwrap();
            let out = syscall(&ctx, &mut m, "IPHLPAPI.dll", api, &[u64::from(AF_INET), 0x1_6316_fe20, 0x77, raw, OUT]);
            assert_eq!(out.wide, Some(NO_ERROR), "{api} raw={raw:#x}");
            assert!(m.resumed_full.is_none() && m.calls.is_empty() && m.threads.is_empty(), "{api} raw={raw:#x}");
            let handle = m.read_u64_at(OUT).unwrap();
            assert!(handle != 0 && handle != SENTINEL, "{api} raw={raw:#x}");
            assert_eq!(syscall(&ctx, &mut m, "IPHLPAPI.dll", "CancelMibChangeNotify2", &[handle]).wide, Some(NO_ERROR));
        }

        // Unsupported family (6 = AF_IPX): *NotificationHandle = NULL, ret = 87, GetLastError unchanged.
        let bad_line = measured_line(&format!("{api} bad_fam=6: "));
        assert!(bad_line.contains("ret=87") && bad_line.contains("calls=0 h=null err=beef"), "{bad_line}");
        ctx.set_thread_error(&mut m, true, 0xBEEF);
        m.full = Some(full);
        m.resumed_full = None;
        m.write_u64_at(OUT, SENTINEL).unwrap();
        let out = syscall(&ctx, &mut m, "IPHLPAPI.dll", api, &[6, 0x1_6316_fe20, 0x77, 1, OUT]);
        assert_eq!(out.wide, Some(ERROR_INVALID_PARAMETER), "{api} bad_fam");
        assert!(m.resumed_full.is_none() && m.calls.is_empty() && m.threads.is_empty(), "{api} bad_fam");
        assert_eq!(m.read_u64_at(OUT), Some(0), "{api} bad_fam zeros *NotificationHandle");
        assert_eq!(syscall(&ctx, &mut m, "KERNEL32.dll", "GetLastError", &[]).value, 0xBEEF);
    }

    let cancel_null = measured_line("CancelMibChangeNotify2(NULL): ");
    assert!(cancel_null.contains("ret=6") && cancel_null.contains("err=beef"), "{cancel_null}");
    let (ctx, mut m) = process(true);
    ctx.set_thread_error(&mut m, true, 0xBEEF);
    assert_eq!(syscall(&ctx, &mut m, "IPHLPAPI.dll", "CancelMibChangeNotify2", &[0]).wide, Some(ERROR_INVALID_HANDLE));
    assert_eq!(syscall(&ctx, &mut m, "KERNEL32.dll", "GetLastError", &[]).value, 0xBEEF);
}

/// Deterministic two-thread scheduler on one CPU (#225): a thread inside a
/// nested Rust->guest callback (`depth > 0`) cannot come off the CPU, while
/// a thread running its own code (`depth == 0`) can suspend and let the
/// other thread run.
struct TwoThreads {
    low: super::super::testing::Sparse,
    high: std::collections::BTreeMap<u64, u8>,
    wide: bool,
    thread: u32,
    other: u32,
    depth: usize,
    suspended: bool,
    threads_spawned: Vec<(u32, u32)>,
    full: FullRegisters,
    resumed: Option<Resume>,
    resumed_full: Option<FullRegisters>,
}

impl TwoThreads {
    fn new(wide: bool, first: u32, second: u32) -> Self {
        Self {
            low: super::super::testing::Sparse::new(if wide { 8 } else { 4 }),
            high: std::collections::BTreeMap::new(),
            wide,
            thread: second,
            other: first,
            depth: 0,
            suspended: false,
            threads_spawned: Vec::new(),
            full: FullRegisters::default(),
            resumed: None,
            resumed_full: None,
        }
    }
}

impl GuestMemory for TwoThreads {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.low.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
        self.low.write_bytes(va, data)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.low.write_u32(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        match u32::try_from(va) {
            Ok(low) => self.low.read_bytes(low, len),
            Err(_) => Some((0..len as u64).map(|i| self.high.get(&(va + i)).copied().unwrap_or(0)).collect()),
        }
    }
    fn write_bytes_at(&mut self, va: u64, data: &[u8]) -> Option<()> {
        match u32::try_from(va) {
            Ok(low) => self.low.write_bytes(low, data),
            Err(_) => {
                for (i, &b) in data.iter().enumerate() {
                    self.high.insert(va + i as u64, b);
                }
                Some(())
            }
        }
    }
    fn ptr_size(&self) -> u32 {
        if self.wide { 8 } else { 4 }
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn callback_levels(&self) -> Vec<u64> {
        vec![0; self.depth]
    }
    fn waiting_threads(&self) -> Vec<u32> {
        vec![self.other]
    }
    fn suspend_thread(&mut self) -> bool {
        // Exactly as on the single-CPU runner (#225, #231): a thread inside
        // a nested Rust->guest callback cannot come off the CPU.
        if self.depth > 0 {
            return false;
        }
        self.suspended = true;
        true
    }
    fn call_guest_at(&mut self, _func: u64, _args: &[u64]) -> Option<u64> {
        self.depth += 1;
        panic!("nested call_guest_at at depth {}: callback cannot come off the CPU (#225)", self.depth);
    }
    fn call_guest(&mut self, _func: u32, _args: &[u32]) -> Option<u32> {
        self.depth += 1;
        panic!("nested call_guest at depth {}: callback cannot come off the CPU (#225)", self.depth);
    }
    fn create_thread(&mut self, entry: u32, param: u32, _stack: u32) -> Option<u32> {
        self.threads_spawned.push((entry, param));
        Some(0x9999)
    }
    fn registers(&mut self) -> Option<Registers> {
        Some(Registers { eax: self.full.gpr[0] as u32, esp: self.full.gpr[4] as u32, ebp: self.full.gpr[5] as u32, ..Default::default() })
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(self.full.clone())
    }
    fn request_resume(&mut self, resume: Resume) {
        self.resumed = Some(resume);
    }
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.resumed_full = Some(registers);
    }
}

#[test]
fn initial_callback_waiting_for_another_thread_parks_off_cpu_and_completes_without_deadlocking() {
    // #225 + #2615: Thread 1 holds an unsignalled gate (a lock / event it
    // will signal when it next runs). Thread 2 calls Notify* with
    // InitialNotification = TRUE. Its callback runs on Thread 2 itself,
    // waits on the gate, parks off the CPU (because depth == 0), Thread 1
    // runs and signals the gate, Thread 2 resumes, stores its thread id in
    // CallerContext, and Notify* returns 0 with that store already visible.
    for wide in [true, false] {
        for api in APIS {
            let ctx = ApiContext { builtin: std::rc::Rc::new([(APC_RETURN.to_string(), RETURN_ENTRY)].into_iter().collect()), ..ApiContext::default() };
            ctx.shared.borrow_mut().x64 = wide;
            let tid1 = ctx.new_thread_id(1);
            let tid2 = ctx.new_thread_id(2);
            let mut m = TwoThreads::new(wide, tid1, tid2);

            let (sp, caller_pc, cb_pc, ctx_ptr, out_ptr) = if wide {
                (0x8_0000_7fc8u64, 0x1_0040_2000u64, 0x1_0040_5000u64, 0x8_0000_0200u64, 0x8_0000_0300u64)
            } else {
                (0x1000_fff0, 0x0040_2000, 0x0040_5000, 0x0020_0200, 0x0020_0300)
            };
            m.write_ptr_at(sp, caller_pc).unwrap();
            m.write_u32_at(ctx_ptr, 0).unwrap();
            m.write_ptr_at(out_ptr, 0).unwrap();
            m.full.gpr[4] = sp;

            // Thread 1 creates an unsignalled manual-reset event `gate`.
            m.thread = tid1;
            let gate = syscall(&ctx, &mut m, "KERNEL32.dll", "CreateEventW", &[0, 1, 0, 0]).value;
            assert_ne!(gate, 0);

            // Thread 2 calls Notify*(..., InitialNotification = TRUE, &handle).
            m.thread = tid2;
            syscall(&ctx, &mut m, "IPHLPAPI.dll", api, &[u64::from(AF_UNSPEC), cb_pc, ctx_ptr, 1, out_ptr]);
            assert!(m.threads_spawned.is_empty(), "{api} wide={wide}: must not spawn a separate thread");

            // Step into the callback frame on Thread 2.
            let cb_sp = if wide {
                let went = m.resumed_full.take().expect("enters callback on calling thread");
                assert_eq!(went.rip, cb_pc);
                m.full = went.clone();
                went.gpr[4]
            } else {
                let went = m.resumed.take().expect("enters callback on calling thread");
                assert_eq!(went.eip, cb_pc as u32);
                m.full.gpr[4] = u64::from(went.esp);
                u64::from(went.esp)
            };

            // Inside the callback on Thread 2: thread id is tid2, and waiting on `gate` parks off the CPU.
            assert_eq!(syscall(&ctx, &mut m, "KERNEL32.dll", "GetCurrentThreadId", &[]).value, tid2);
            syscall(&ctx, &mut m, "KERNEL32.dll", "WaitForSingleObject", &[u64::from(gate), u64::from(INFINITE)]);
            assert!(m.suspended && ctx.shared.borrow().sync.waits_for_thread(tid2), "{api} wide={wide}: callback parks cleanly off the CPU");

            // Thread 1 gets the CPU and signals `gate`.
            m.suspended = false;
            m.thread = tid1;
            assert_eq!(syscall(&ctx, &mut m, "KERNEL32.dll", "SetEvent", &[u64::from(gate)]).value, 1);

            // Thread 2 retries WaitForSingleObject -> succeeds (0), stores tid2 in *CallerContext, returns to OTW_ApcReturn.
            m.thread = tid2;
            assert_eq!(syscall(&ctx, &mut m, "KERNEL32.dll", "WaitForSingleObject", &[u64::from(gate), u64::from(INFINITE)]).value, 0);
            assert!(!m.suspended && !ctx.shared.borrow().sync.waits_for_thread(tid2));
            m.write_u32_at(ctx_ptr, tid2).unwrap();

            // Callback returns (`ret` / `ret 12`) into OTW_ApcReturn.
            m.full.gpr[4] = cb_sp + if wide { 8 } else { 16 };
            m.full.gpr[0] = 0;
            syscall(&ctx, &mut m, "KERNEL32.dll", APC_RETURN, &[]);

            // Thread 2 is now back at `caller_pc` with NO_ERROR, callback store visible, and handle valid.
            if wide {
                let back = m.resumed_full.take().expect("returns to caller");
                assert_eq!((back.rip, back.gpr[4], back.gpr[0]), (caller_pc, sp + 8, NO_ERROR));
            } else {
                let back = m.resumed.take().expect("returns to caller");
                assert_eq!((back.eip, back.esp, back.regs.map(|r| r[0])), (caller_pc as u32, sp as u32 + 24, Some(NO_ERROR as u32)));
            }
            assert_eq!(m.read_u32_at(ctx_ptr), Some(tid2), "caller immediately sees what the callback stored");
            let handle = m.read_ptr_at(out_ptr).unwrap();
            assert_ne!(handle, 0);
            assert_eq!(syscall(&ctx, &mut m, "IPHLPAPI.dll", "CancelMibChangeNotify2", &[handle]).wide, Some(NO_ERROR));
        }
    }
}

#[test]
fn without_registers_or_return_entry_the_callback_still_runs_before_returning() {
    for wide in [true, false] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = wide;
        let mut m = Noting::new(wide);
        m.write_ptr_at(0x500, 0xDEAD_BEEF).unwrap();
        let out = syscall(&ctx, &mut m, "IPHLPAPI.dll", "NotifyIpInterfaceChange", &[u64::from(AF_UNSPEC), 0x5000, 0x77, 1, 0x500]);
        assert_eq!(out.wide, Some(NO_ERROR));
        assert_eq!(m.calls, [(0x5000, vec![0x77, 0, u64::from(INITIAL_NOTIFICATION)])]);
        let handle = m.read_ptr_at(0x500).unwrap();
        assert!(handle != 0 && handle != 0xDEAD_BEEF);
    }
}
