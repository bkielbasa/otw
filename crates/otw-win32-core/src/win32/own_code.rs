//! Built-in threads that run the program's code as their own.
//!
//! A few threads OTW starts in a program exist to call the program back:
//! the console's control-handler thread (`OTW_CtrlRoutine`) and a wave
//! device's callback thread (`OTW_WaveCallbacks`). Their entries are OTW
//! functions. Called from there (`call_guest_wide`), a callback runs at a
//! callback level of its thread, above OTW's own frame: such a thread cannot
//! come off the CPU, so a callback that waits for something another thread
//! does, with that thread lower down the same host stack, waits for good
//! (#231, #245).
//!
//! Instead the entry sets the thread's registers so that it *goes on* in the
//! callback, with the program's calling convention, and nothing of OTW's
//! under it ([`enter`]). The callback returns either to where the thread
//! ends (one callback), or into the entry again (`back`: a chain or a queue
//! of them), which finds the thread's [`Running`] record, takes the value
//! the callback returned ([`returned`]) and enters the next one, or ends the
//! thread ([`finish`]) as if its start routine had returned.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// Where a built-in thread started: its stack pointer at the entry (where
/// the return address is; on ARM64 the stack pointer as the kernel set it)
/// and that return address, where the thread ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Start {
    pub sp: u64,
    pub end: u64,
}

/// A built-in thread between its calls into the program: where it started
/// and what its entry keeps (its own meaning).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Running {
    pub start: Start,
    pub state: [u64; 2],
}

/// How far below the thread's start a call's frame goes: the 64-bit
/// return address, shadow space and two more arguments fit, and the frame
/// keeps the stack's alignment (RSP = 8 mod 16 at a function's entry).
const FRAME: u64 = 0x40;

/// Where the thread is, at its entry's first call. None where the runner
/// cannot say (its callbacks are then made from the entry as before).
pub fn start(memory: &mut dyn GuestMemory) -> Option<Start> {
    if memory.is_arm64() {
        let full = memory.full_registers()?;
        return Some(Start { sp: full.arm64_sp, end: full.arm64_x[30] });
    }
    if memory.ptr_size() == 8 {
        let sp = memory.full_registers()?.gpr[4];
        let end = memory.read_u64_at(sp)?;
        return Some(Start { sp, end });
    }
    let sp = memory.registers()?.esp;
    let end = memory.read_ptr(sp)?;
    Some(Start { sp: u64::from(sp), end })
}

/// Go on in `function` with `args` (at most six on x64, eight on x86 and
/// ARM64: a 32-bit sink's method takes a GUID by value in four words), passed as the program's calling convention passes them, with
/// `back` as its return address. False where the runner cannot say where
/// the thread is.
pub fn enter(memory: &mut dyn GuestMemory, start: Start, function: u64, args: &[u64], back: u64) -> bool {
    let arg = |i: usize| args.get(i).copied().unwrap_or(0);
    if memory.is_arm64() {
        // X0-X7, LR; the stack as the kernel set it.
        let Some(mut full) = memory.full_registers() else { return false };
        full.arm64_pc = function;
        for i in 0..8 {
            full.arm64_x[i] = arg(i);
        }
        full.arm64_x[29] = 0;
        full.arm64_x[30] = back;
        full.arm64_sp = start.sp;
        memory.request_resume_full(full);
    } else if memory.ptr_size() == 8 {
        // RCX, RDX, R8, R9, the fifth and sixth above the shadow space.
        let Some(mut full) = memory.full_registers() else { return false };
        let rsp = start.sp - FRAME;
        if memory.write_u64_at(rsp, back).is_none() {
            return false;
        }
        for i in 4..args.len().min(6) {
            let _ = memory.write_u64_at(rsp + 8 + 8 * i as u64, arg(i));
        }
        full.rip = function;
        full.gpr[4] = rsp;
        full.gpr[5] = 0; // rbp
        full.gpr[1] = arg(0);
        full.gpr[2] = arg(1);
        full.gpr[8] = arg(2);
        full.gpr[9] = arg(3);
        memory.request_resume_full(full);
    } else {
        // stdcall: above the return address.
        let esp = ((start.sp - FRAME) & !0xF) as u32 - 4;
        if memory.write_u32(esp, back as u32).is_none() {
            return false;
        }
        for (i, &value) in args.iter().enumerate().take(8) {
            let _ = memory.write_u32(esp + 4 + 4 * i as u32, value as u32);
        }
        memory.request_resume(crate::win32::Resume { esp, ebp: 0, eip: function as u32, regs: None, eflags: None });
    }
    true
}

/// What the function the thread went on in returned, back in the entry.
pub fn returned(memory: &mut dyn GuestMemory) -> u64 {
    if memory.is_arm64() {
        return memory.full_registers().map_or(0, |full| full.arm64_x[0]);
    }
    if memory.ptr_size() == 8 {
        return memory.full_registers().map_or(0, |full| full.gpr[0]);
    }
    memory.registers().map_or(0, |registers| u64::from(registers.eax))
}

/// End the thread as its start routine returning `code` would: on at the
/// return address it started with.
pub fn finish(memory: &mut dyn GuestMemory, start: Start, code: u32) {
    if memory.is_arm64() {
        let Some(mut full) = memory.full_registers() else { return };
        full.arm64_pc = start.end;
        full.arm64_x[0] = u64::from(code);
        full.arm64_x[30] = start.end;
        full.arm64_sp = start.sp;
        memory.request_resume_full(full);
    } else if memory.ptr_size() == 8 {
        let Some(mut full) = memory.full_registers() else { return };
        full.rip = start.end;
        full.gpr[0] = u64::from(code);
        full.gpr[4] = start.sp + 8;
        full.gpr[5] = 0;
        memory.request_resume_full(full);
    } else {
        memory.request_resume(crate::win32::Resume {
            esp: start.sp as u32 + 4,
            ebp: 0,
            eip: start.end as u32,
            regs: Some([code, 0, 0, 0, 0, 0]),
            eflags: None,
        });
    }
}

/// The record of the running thread, if its entry was entered before: a
/// callback it went on in has returned into it.
pub fn running(ctx: &ApiContext, thread: u32) -> Option<Running> {
    ctx.shared.borrow().sync.own_code.get(&thread).copied()
}

/// Keep the running thread's record.
pub fn keep(ctx: &ApiContext, thread: u32, running: Running) {
    ctx.shared.borrow_mut().sync.own_code.insert(thread, running);
}

/// Forget it: the thread ends.
pub fn forget(ctx: &ApiContext, thread: u32) {
    ctx.shared.borrow_mut().sync.own_code.remove(&thread);
}

#[cfg(any(test, feature = "testing"))]
pub mod testing {
    //! A runner whose thread's registers, and where it is told to go on,
    //! are noted: what the tests of the built-in threads look at.

    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use crate::kernel::memory::{FullRegisters, Registers};
    use crate::win32::{GuestMemory, Resume};

    pub struct Noting {
        pub memory: crate::win32::nt6::testing::Sparse,
        /// Calls OTW made into the program from Rust (what must not
        /// happen any more).
        pub calls: Vec<(u32, Vec<u64>)>,
        pub threads: Vec<(u32, u32)>,
        /// Their stacks' sizes.
        pub stacks: Vec<u32>,
        /// What was mapped (address, size), and how many bytes more may
        /// be (none, unless a test says so).
        pub regions: Vec<(u32, u32)>,
        pub room: u32,
        pub wide: bool,
        pub arm64: bool,
        /// The registers at the current call (None: the runner cannot say).
        pub full: Option<FullRegisters>,
        pub resumed: Option<Resume>,
        pub resumed_full: Option<FullRegisters>,
        pub thread: u32,
        pub suspends: bool,
        pub suspended: bool,
        /// The process's other threads, off the CPU.
        pub others: Vec<u32>,
        /// Memory above 4 GiB (a 64-bit program's heap, #1963).
        pub high: std::collections::BTreeMap<u64, u8>,
        /// The process ends: how often a call may look whether it does
        /// (more: it went round for good). None: it does not end.
        pub ends: Option<std::cell::Cell<u32>>,
    }

    impl Noting {
        pub fn new(wide: bool) -> Self {
            Self {
                memory: crate::win32::nt6::testing::Sparse::new(if wide { 8 } else { 4 }),
                calls: Vec::new(),
                threads: Vec::new(),
                stacks: Vec::new(),
                regions: Vec::new(),
                room: 0,
                wide,
                arm64: false,
                full: None,
                resumed: None,
                resumed_full: None,
                thread: 7,
                suspends: false,
                suspended: false,
                others: Vec::new(),
                high: Default::default(),
                ends: None,
            }
        }

        /// A thread at its entry: the stack pointer at the return address
        /// `end`.
        pub fn at_entry(&mut self, sp: u32, end: u64) {
            let _ = self.write_ptr(sp, end);
            let mut full = FullRegisters::default();
            full.gpr[4] = u64::from(sp);
            full.rip = 0x7000_0400;
            self.full = Some(full);
        }

        /// The thread came back into its entry from a callback that
        /// returned `value`, where the noted resume put it.
        pub fn returned(&mut self, value: u64) {
            let mut full = self.resumed_full.take().unwrap_or_default();
            if let Some(resume) = self.resumed.take() {
                full.gpr[4] = u64::from(resume.esp);
            }
            full.gpr[4] += if self.wide { 8 } else { 4 };
            full.gpr[0] = value;
            self.full = Some(full);
        }
    }

    impl GuestMemory for Noting {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, data: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, data)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
            match u32::try_from(va) {
                Ok(low) => self.memory.read_bytes(low, len),
                Err(_) => Some((0..len as u64).map(|i| self.high.get(&(va + i)).copied().unwrap_or(0)).collect()),
            }
        }
        fn write_bytes_at(&mut self, va: u64, data: &[u8]) -> Option<()> {
            match u32::try_from(va) {
                Ok(low) => self.memory.write_bytes(low, data),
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
        fn is_arm64(&self) -> bool {
            self.arm64
        }
        fn current_thread(&self) -> u32 {
            self.thread
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            self.calls.push((func, args.to_vec()));
            Some(0)
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            self.calls.push((func, args.iter().map(|&a| u64::from(a)).collect()));
            Some(0)
        }
        fn create_thread(&mut self, entry: u32, param: u32, stack_size: u32) -> Option<u32> {
            self.threads.push((entry, param));
            self.stacks.push(stack_size);
            Some(7)
        }
        fn map_region(&mut self, _preferred: u32, size: u32) -> Option<u32> {
            self.room = self.room.checked_sub(size)?;
            // The lowest place free, as the runners'.
            let mut at = 0x2000_0000;
            self.regions.sort_unstable();
            for &(start, size_of) in &self.regions {
                if at + size <= start {
                    break;
                }
                at = start + size_of;
            }
            self.regions.push((at, size));
            Some(at)
        }
        fn unmap(&mut self, va: u32, size: u32) -> bool {
            let Some(index) = self.regions.iter().position(|&region| region == (va, size)) else { return false };
            self.regions.remove(index);
            self.room += size;
            true
        }
        fn waiting_threads(&self) -> Vec<u32> {
            self.others.clone()
        }
        fn stopping(&self) -> bool {
            let Some(looks) = &self.ends else { return false };
            assert_ne!(looks.get(), 0, "the call never left its loop while the process ended");
            looks.set(looks.get() - 1);
            true
        }
        fn suspend_thread(&mut self) -> bool {
            self.suspended = self.suspends;
            self.suspends
        }
        fn registers(&mut self) -> Option<Registers> {
            let full = self.full.as_ref()?;
            Some(Registers { eax: full.gpr[0] as u32, ebx: 0, ecx: 0, edx: 0, esi: 0, edi: 0, ebp: 0, esp: full.gpr[4] as u32 })
        }
        fn full_registers(&mut self) -> Option<FullRegisters> {
            self.full.clone()
        }
        fn request_resume(&mut self, resume: Resume) {
            self.resumed = Some(resume);
        }
        fn request_resume_full(&mut self, registers: FullRegisters) {
            self.resumed_full = Some(registers);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{testing::Noting, *};
    use crate::win32::nt6::testing::x64;

    #[test]
    fn a_64_bit_call_gets_its_arguments_and_a_frame_below_the_start() {
        let mut memory = Noting::new(true);
        memory.at_entry(0x6ad0_ff38, 0x7000_0010);
        let start = start(&mut memory).unwrap();
        assert_eq!(start, Start { sp: 0x6ad0_ff38, end: 0x7000_0010 });
        assert!(enter(&mut memory, start, 0x1234_5000, &[1, 2, 3, 4, 5, 6], 0x7000_0400));
        let full = memory.resumed_full.clone().unwrap();
        assert_eq!(full.rip, 0x1234_5000);
        assert_eq!((full.gpr[1], full.gpr[2], full.gpr[8], full.gpr[9]), (1, 2, 3, 4));
        let rsp = full.gpr[4];
        assert_eq!(rsp, 0x6ad0_ff38 - FRAME);
        assert_eq!(rsp % 16, 8, "RSP = 8 mod 16 at a function's entry");
        assert_eq!(memory.read_u64(rsp as u32), Some(0x7000_0400), "returns to `back`");
        assert_eq!(memory.read_u64(rsp as u32 + 0x28), Some(5), "the fifth above the shadow space");
        assert_eq!(memory.read_u64(rsp as u32 + 0x30), Some(6), "and the sixth");
        assert_eq!(memory.read_u64(0x6ad0_ff38), Some(0x7000_0010), "the thread's end stays");
        // Back in the entry: the value, then the thread ends there.
        memory.returned(0xABCD);
        assert_eq!(returned(&mut memory), 0xABCD);
        finish(&mut memory, start, 3);
        let full = memory.resumed_full.clone().unwrap();
        assert_eq!((full.rip, full.gpr[0], full.gpr[4]), (0x7000_0010, 3, 0x6ad0_ff40));
    }

    #[test]
    fn a_32_bit_call_finds_its_arguments_on_the_stack() {
        let mut memory = Noting::new(false);
        memory.at_entry(0x1000_fff0, 0x7000_0010);
        let start = start(&mut memory).unwrap();
        assert!(enter(&mut memory, start, 0x40_1000, &[0x11, 0x22, 0x33, 0x44, 0x55], 0x7000_0400));
        let resume = memory.resumed.unwrap();
        assert_eq!(resume.eip, 0x40_1000);
        assert!(resume.esp < 0x1000_fff0 - 0x20);
        assert_eq!((resume.esp + 4) % 16, 0);
        assert_eq!(memory.read_u32(resume.esp), Some(0x7000_0400));
        let args: Vec<u32> = (0..5).map(|i| memory.read_u32(resume.esp + 4 + 4 * i).unwrap()).collect();
        assert_eq!(args, [0x11, 0x22, 0x33, 0x44, 0x55]);
        memory.returned(1);
        assert_eq!(returned(&mut memory), 1);
        finish(&mut memory, start, 0);
        assert_eq!(memory.resumed, Some(crate::win32::Resume { eip: 0x7000_0010, esp: 0x1000_fff4, ebp: 0, regs: Some([0; 6]), eflags: None }));
    }

    #[test]
    fn an_arm64_call_returns_through_lr() {
        let mut memory = Noting::new(true);
        memory.arm64 = true;
        let mut full = crate::kernel::memory::FullRegisters::default();
        full.arm64_sp = 0x6ad0_ff00;
        full.arm64_x[30] = 0x7000_0010;
        memory.full = Some(full);
        let start = start(&mut memory).unwrap();
        assert_eq!(start, Start { sp: 0x6ad0_ff00, end: 0x7000_0010 });
        assert!(enter(&mut memory, start, 0x1234_5000, &[9, 8], 0x7000_0400));
        let full = memory.resumed_full.clone().unwrap();
        assert_eq!((full.arm64_pc, full.arm64_x[0], full.arm64_x[1], full.arm64_x[30], full.arm64_sp), (0x1234_5000, 9, 8, 0x7000_0400, 0x6ad0_ff00));
    }

    #[test]
    fn a_record_is_kept_until_forgotten_or_the_thread_ends() {
        let (ctx, _) = x64();
        let record = Running { start: Start { sp: 0x100, end: 0x200 }, state: [1, 2] };
        assert_eq!(running(&ctx, 9), None);
        keep(&ctx, 9, record);
        assert_eq!(running(&ctx, 9), Some(record));
        forget(&ctx, 9);
        assert_eq!(running(&ctx, 9), None);
        keep(&ctx, 9, record);
        crate::win32::sync::thread_exited(&ctx, 9, 0);
        assert_eq!(running(&ctx, 9), None, "a thread that ended in a callback leaves nothing behind");
    }

    #[test]
    fn without_registers_there_is_no_start() {
        let mut memory = Noting::new(true);
        assert_eq!(start(&mut memory), None);
    }

    #[test]
    fn a_64_bit_call_on_a_stack_above_4_gib_keeps_the_high_half() {
        use crate::win32::GuestMemoryAt;
        let sp = 0x8_0000_7fc8u64;
        let mut memory = Noting::new(true);
        memory.write_u64_at(sp, 0x1_7000_0010).unwrap();
        let mut full = crate::kernel::memory::FullRegisters::default();
        full.gpr[4] = sp;
        memory.full = Some(full);
        let found = start(&mut memory).expect("start on a high stack");
        assert_eq!(found, Start { sp, end: 0x1_7000_0010 });
        assert!(enter(&mut memory, found, 0x1_1234_5000, &[1, 2, 3, 4, 5, 6], 0x7000_0430));
        let resumed = memory.resumed_full.clone().unwrap();
        let rsp = resumed.gpr[4];
        assert_eq!(rsp, sp - FRAME);
        assert_eq!(memory.read_u64_at(rsp), Some(0x7000_0430));
        assert_eq!(memory.read_u64_at(rsp + 0x28), Some(5));
        assert_eq!(memory.read_u64_at(rsp + 0x30), Some(6));
        assert!(memory.memory.0.is_empty(), "nothing written in the low 4 GiB");
    }
}
