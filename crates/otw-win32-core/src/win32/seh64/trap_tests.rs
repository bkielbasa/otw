//! The exceptions of the trapping instructions (#2301) through the
//! dispatchers, a 32-bit program's (`eh::dispatcher_with`) and a 64-bit
//! one's: a vectored handler, a frame's and the unhandled filter each see
//! one once, in that order, as Windows' did, and with none taking it the
//! process ends with its code (trap2301.c, sections `order` and `bare`).
//! The harness serves `debug_context_tests` too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::*;
use crate::kernel::abi32::{self, Context32};
use crate::kernel::abi64;
use crate::kernel::memory::{Registers, Resume};
use crate::kernel::traps::{self, Raised, Trap};

const WINDOWS: &str = include_str!("../testdata/trap2301-dispatch-windows.txt");
/// Where the trap is: in `module_with_a_handler`'s function, past its
/// prologue.
pub(super) const AT: u64 = BASE + 0x1050;
const VEH: u64 = 0x5000;
/// The 64-bit module's language handler; the 32-bit chain's one's.
const FRAME: u64 = BASE + 0x1800;
const FILTER: u64 = 0x5200;
const TIB: u32 = 0x7000_0000;
const SP: u32 = 0x0E00_0000;
/// The 32-bit thread's one EXCEPTION_REGISTRATION_RECORD.
const REGISTRATION: u32 = SP + 0x100;

/// Windows' lines starting with `name` for a program of that width, the
/// rest of each.
pub(super) fn windows(x64: bool, name: &str) -> Vec<&'static str> {
    let section = WINDOWS.split(if x64 { "[x64]\n" } else { "[x86]\n" }).nth(1).unwrap();
    section.split("\n[").next().unwrap().lines().filter_map(|line| line.strip_prefix(name)).collect()
}

/// A thread of a program whose handlers are Rust code.
pub(super) struct Thread {
    bytes: std::collections::BTreeMap<u32, u8>,
    pub(super) x64: bool,
    pub(super) id: u32,
    regs: FullRegisters,
    /// The vectored handler continues, having called this with the
    /// context's address.
    pub(super) handler: Option<fn(&mut Thread, u32)>,
    /// Who was called, and what it was given, as the probe prints it
    /// (without EFlags).
    pub(super) seen: Vec<String>,
    /// Where the thread went on.
    pub(super) went_on: Option<u64>,
}

impl Thread {
    pub(super) fn new(x64: bool, id: u32) -> Self {
        let mut thread = Thread { bytes: Default::default(), x64, id, regs: FullRegisters::default(), handler: None, seen: Vec::new(), went_on: None };
        module_with_a_handler(&mut thread);
        thread.regs.gpr[4] = SP.into();
        if x64 {
            thread.write_u64(TIB + 8, u64::from(SP) + 0x1_0000).unwrap();
            thread.write_u64(TIB + 0x10, u64::from(SP) - 0x10_0000).unwrap();
        } else {
            for (at, value) in [(TIB, REGISTRATION), (TIB + 4, SP + 0x1_0000), (TIB + 8, SP - 0x10_0000), (REGISTRATION, u32::MAX), (REGISTRATION + 4, FRAME as u32)] {
                thread.write_u32(at, value).unwrap();
            }
        }
        thread
    }

    /// The exception `raised` dispatched, as the kernels and the runner
    /// deliver it; the process's exit code if it ended.
    pub(super) fn raise(&mut self, raised: &Raised, handlers: bool) -> Option<u32> {
        let mut ctx = ApiContext::default();
        ctx.image_base = BASE as u32;
        let filter = if handlers { FILTER } else { 0 };
        if self.x64 {
            let mut full = self.regs.clone();
            full.rip = raised.pc;
            full.eflags = traps::context_eflags(raised.code, 0x202, true);
            let (rsp, record, context, frame) = abi64::dispatch_frame(raised.code, raised.address, &raised.params, &full);
            self.write_bytes(rsp as u32, &frame).unwrap();
            let sp = std::mem::replace(&mut self.regs.gpr[4], rsp);
            let mut shared = ctx.shared.borrow_mut();
            shared.nt.vectored = if handlers { vec![(1, VEH)] } else { Vec::new() };
            shared.unhandled_filter = filter;
            drop(shared);
            let outcome = call(&ctx, self, "OTW_DispatchException64", &[record, context]).unwrap();
            self.regs.gpr[4] = sp;
            return outcome.exit_code;
        }
        let context = Context32 {
            eax: 0,
            ecx: 0,
            edx: 0,
            ebx: 0,
            esp: SP,
            ebp: 0,
            esi: 0,
            edi: 0,
            eip: raised.pc as u32,
            eflags: traps::context_eflags(raised.code, 0x202, false) as u32,
            cs: abi32::CODE_SELECTOR,
            ss: abi32::DATA_SELECTOR,
        };
        let (esp, frame) = abi32::dispatch_frame(raised.code, raised.address as u32, &raised.params, &context);
        self.write_bytes(esp, &frame).unwrap();
        let sp = std::mem::replace(&mut self.regs.gpr[4], esp.into());
        let handlers = eh::Vectored { exception: if handlers { vec![VEH] } else { Vec::new() }, filter, ..Default::default() };
        let (record, context) = (self.read_u32(esp + 4).unwrap(), self.read_u32(esp + 8).unwrap());
        let outcome = eh::dispatcher_with(self, record, context, &handlers);
        self.regs.gpr[4] = sp;
        outcome.exit_code
    }

    fn note(&mut self, who: &str, record: u32, context: u32) {
        let word = |t: &mut Thread, at: u32| if t.x64 { t.read_u64(at).unwrap() } else { t.read_u32(at).unwrap().into() };
        let from = |at: u64| at as i64 - AT as i64;
        let (address, count, params, size, pc, eflags_at, cf_at, dr_at) = if self.x64 {
            (0x10, 0x18, 0x20, 8, 0xF8, 0x44, 0x30, 0x48)
        } else {
            (12, 16, 20, 4, 0xB8, 0xC0, 0, 4)
        };
        let (code, flags, count) = (self.read_u32(record).unwrap(), self.read_u32(record + 4).unwrap(), self.read_u32(record + count).unwrap());
        let (address, pc) = (word(self, record + address), word(self, context + pc));
        let (eflags, cf) = (self.read_u32(context + eflags_at).unwrap(), self.read_u32(context + cf_at).unwrap());
        let mut line = format!("{who} {}: code {code:X} flags {flags:X} addr {:+} pc {:+} params {count}", self.seen.len() + 1, from(address), from(pc));
        for i in 0..count {
            line += &format!(" p {:X}", word(self, record + params + size * i));
        }
        line += &format!(" tf {} rf {} cf {cf:X}", u32::from(eflags & 0x100 != 0), u32::from(eflags & 0x1_0000 != 0));
        if cf & 0x10 != 0 {
            let [dr0, dr6, dr7] = [0, 4, 5].map(|i| word(self, context + dr_at + size * i));
            line += &format!(" dr0 {dr0:X} dr6 {dr6:X} dr7 {dr7:X}");
        }
        self.seen.push(line);
    }
}

impl GuestMemory for Thread {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }
    fn current_tib(&self) -> u32 {
        TIB
    }
    fn current_thread(&self) -> u32 {
        self.id
    }
    fn registers(&mut self) -> Option<Registers> {
        Some(Registers { esp: self.regs.gpr[4] as u32, ..Default::default() })
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(self.regs.clone())
    }
    fn exception_dispatcher(&self) -> Option<u32> {
        Some(0x7000_0000)
    }
    fn resume_pending(&self) -> bool {
        self.went_on.is_some()
    }
    fn request_resume(&mut self, resume: Resume) {
        self.went_on = Some(resume.eip.into());
    }
    fn request_resume_full(&mut self, regs: FullRegisters) {
        self.went_on = Some(regs.rip);
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let (record, context) = match func {
            // A frame's handler: the record, the frame, the context.
            FRAME => (args[0] as u32, args[2] as u32),
            // EXCEPTION_POINTERS.
            _ if self.x64 => (self.read_u64(args[0] as u32)? as u32, self.read_u64(args[0] as u32 + 8)? as u32),
            _ => (self.read_u32(args[0] as u32)?, self.read_u32(args[0] as u32 + 4)?),
        };
        if func == FRAME && self.read_u32(record + 4)? & 6 != 0 {
            return Some(1);
        }
        let who = match func {
            VEH => "veh",
            FRAME => "frame",
            FILTER => "uef",
            _ => panic!("{func:#x}"),
        };
        self.note(who, record, context);
        if let (VEH, Some(handler)) = (func, self.handler) {
            handler(self, context);
            return Some(u64::from(u32::MAX));
        }
        // (The frame's, ExceptionContinueSearch; the others',
        // EXCEPTION_CONTINUE_SEARCH.)
        Some(u64::from(func == FRAME))
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_at(func.into(), &wide).map(|v| v as u32)
    }
}

/// `int n` at [`AT`], EAX 0x10.
pub(super) fn trap(n: u8, x64: bool) -> Raised {
    let length = if n == 3 { 1 } else { 2 };
    match traps::software_interrupt(n, AT + length, 0x10, x64) {
        Trap::Raise(raised) => raised,
        other => panic!("{other:?}"),
    }
}

/// A single step with the program counter so far after [`AT`].
pub(super) fn step(after: u64) -> Raised {
    Raised { code: traps::STATUS_SINGLE_STEP, address: AT + after, pc: AT + after, params: Vec::new() }
}

#[test]
fn each_handler_sees_a_trap_once_and_in_order_then_the_process_ends_with_its_code() {
    for x64 in [false, true] {
        for (name, raised) in [("cd01", trap(1, x64)), ("cd2d", trap(0x2D, x64))] {
            let mut thread = Thread::new(x64, 1);
            let exit = thread.raise(&raised, true);
            let expected = windows(x64, &format!("{name} "));
            assert_eq!(thread.seen, expected, "{name}, x64 {x64}");
            assert_eq!(expected.len(), 3);
            assert_eq!((exit, thread.went_on), (Some(raised.code), None), "{name}, x64 {x64}");
        }
    }
}

#[test]
fn a_trap_without_a_handler_ends_the_process_with_windows_exit_code() {
    for x64 in [false, true] {
        let traps = [("cc", trap(3, x64)), ("cd03", trap(3, x64)), ("f1", step(1)), ("cd01", trap(1, x64)), ("cd2c", trap(0x2C, x64)), ("cd2d", trap(0x2D, x64))];
        for (name, raised) in traps {
            let exit = Thread::new(x64, 1).raise(&raised, false).expect("the process ends");
            assert_eq!(windows(x64, &format!("exit bare {name}=")), [format!("{exit:08X}")], "{name}, x64 {x64}");
        }
    }
}

#[test]
fn a_handler_that_continues_a_trap_is_the_only_one_to_see_it() {
    for x64 in [false, true] {
        let mut thread = Thread::new(x64, 1);
        thread.handler = Some(|_, _| {});
        assert_eq!(thread.raise(&trap(0x2D, x64), true), None);
        assert_eq!((thread.seen.len(), thread.went_on), (1, Some(AT + 2)), "x64 {x64}: on at the byte the trap skipped");
    }
}
