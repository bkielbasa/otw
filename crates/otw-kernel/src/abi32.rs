//! How a 32-bit x86 thread meets OTW's kernel, whatever runs its code:
//! the x86_64 kernel's CPU in compatibility mode, or the aarch64 kernel's
//! interpreter (`otw-x86emu`, #1323). Both use these, so a 32-bit
//! program sees the same thunks, stack frames and exceptions on either.
//!
//! - An import is a thunk at `THUNK_BASE + 4 * index` ([`THUNK_CODE`]:
//!   `int 0x80; ret; nop`). The kernel finds the import from the address
//!   of its `int 0x80`, reads the arguments above the return address
//!   ([`argument`]) and returns past them ([`call_return`]: a stdcall
//!   callee's are popped by moving ESP; a 64-bit result in EDX:EAX).
//! - A callback into the program ([`callback_stack`]) returns to
//!   [`CALLBACK_RETURN_CODE`] (`int 0x81`) at the sentinel page.
//! - A thread starts with its return thunk and parameter on its stack
//!   ([`thread_stack`]).
//! - A CPU fault becomes the exception Windows raises for it
//!   ([`exception_for`]), given to the program's dispatcher with a
//!   record and an i386 CONTEXT on its stack ([`dispatch_frame`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::eh;
use crate::memory::ApiOutcome;

/// An import thunk: `int 0x80; ret; nop`.
pub const THUNK_CODE: [u8; 4] = [0xCD, 0x80, 0xC3, 0x90];
/// What callbacks return to: `int 0x81`.
pub const CALLBACK_RETURN_CODE: [u8; 2] = [0xCD, 0x81];
/// The interrupt of an import thunk.
pub const SYSTEM_CALL: u8 = 0x80;
/// The interrupt of the callback return.
pub const CALLBACK_RETURN: u8 = 0x81;
/// `__fastfail`'s interrupt.
pub const FAST_FAIL: u8 = 0x29;
/// The length of `int n`: the thunk is the instruction pointer after it,
/// less this.
pub const INT_LENGTH: u64 = 2;

/// The selectors a 32-bit thread has under 64-bit Windows (WOW64): code,
/// data (and stack), and FS (its TEB).
pub const CODE_SELECTOR: u16 = 0x23;
pub const DATA_SELECTOR: u16 = 0x2B;
pub const FS_SELECTOR: u16 = 0x53;

/// Argument `index` of a call made through a thunk, ESP at the return
/// address.
pub fn argument(esp: u64, index: usize, read_u32: impl FnOnce(u64) -> Option<u32>) -> Option<u64> {
    read_u32(esp + 4 + index as u64 * 4).map(u64::from)
}

/// The registers after a call made through a thunk returns: EAX, EDX (a
/// 64-bit result's upper half; unchanged when None) and ESP past the
/// return address and the arguments a stdcall callee pops.
pub fn call_return(esp: u64, outcome: &ApiOutcome) -> (u64, Option<u64>, u64) {
    let edx = outcome.wide.map(|wide| wide >> 32);
    (outcome.value as u64, edx, esp + 4 + outcome.arg_count as u64 * 4)
}

/// The stack of a callback called from a thread whose ESP is `caller`:
/// its ESP and what is there (the return address `return_to`, then the
/// arguments in order), below a gap of 0x200 bytes the caller's frame
/// keeps.
pub fn callback_stack(caller: u64, args: &[u64], return_to: u64) -> (u64, Vec<u8>) {
    let esp = ((caller - 0x200) & !0xF) - 4 * (args.len() as u64 + 1);
    let mut stack = Vec::with_capacity(4 * (args.len() + 1));
    stack.extend_from_slice(&(return_to as u32).to_le_bytes());
    for &value in args {
        stack.extend_from_slice(&(value as u32).to_le_bytes());
    }
    (esp, stack)
}

/// A new thread's stack at `top`: its ESP and what is there. A thread
/// with a parameter (CreateThread's) has the return thunk and the
/// parameter 16 bytes under the top; the first thread (none), the return
/// thunk under the 16-byte aligned top.
pub fn thread_stack(top: u64, param: Option<u64>, return_thunk: u64) -> (u64, Vec<u8>) {
    let mut stack = (return_thunk as u32).to_le_bytes().to_vec();
    match param {
        Some(param) => {
            stack.extend_from_slice(&(param as u32).to_le_bytes());
            (top - 0x10, stack)
        }
        None => ((top & !0xF) - 4, stack),
    }
}

/// The x86 exception vectors a fault arrives as.
pub mod vector {
    pub const DIVIDE: u8 = 0;
    pub const DEBUG: u8 = 1;
    pub const BREAKPOINT: u8 = 3;
    pub const OVERFLOW: u8 = 4;
    pub const BOUND: u8 = 5;
    pub const INVALID_OPCODE: u8 = 6;
    pub const STACK: u8 = 12;
    pub const PROTECTION: u8 = 13;
    pub const PAGE: u8 = 14;
    pub const FLOATING_POINT: u8 = 16;
    pub const SIMD: u8 = 19;
}

/// A page fault's error code bits: a write, an instruction fetch.
pub const PAGE_WRITE: u64 = 1 << 1;
pub const PAGE_FETCH: u64 = 1 << 4;

/// The exception Windows raises for the fault `vector` (with its error
/// code, and the address a page fault was at): its code and parameters.
pub fn exception_for(vector: u8, error: u64, fault_address: u64) -> (u32, Vec<u64>) {
    match vector {
        vector::DIVIDE => (eh::STATUS_INTEGER_DIVIDE_BY_ZERO, Vec::new()),
        vector::DEBUG => (0x8000_0004, Vec::new()),
        vector::BREAKPOINT => (0x8000_0003, Vec::new()),
        vector::OVERFLOW => (0xC000_0095, Vec::new()),
        vector::BOUND => (0xC000_008C, Vec::new()),
        vector::INVALID_OPCODE => (0xC000_001D, Vec::new()),
        vector::PROTECTION => (eh::STATUS_ACCESS_VIOLATION, vec![0, u64::MAX]),
        // Read 0, write 1, execute 8 (DEP).
        vector::PAGE => (
            eh::STATUS_ACCESS_VIOLATION,
            vec![if error & PAGE_FETCH != 0 { 8 } else { (error & PAGE_WRITE) >> 1 }, fault_address],
        ),
        vector::FLOATING_POINT | vector::SIMD => (0xC000_0090, Vec::new()),
        _ => (eh::STATUS_ACCESS_VIOLATION, vec![0, 0]),
    }
}

/// What the kernel does with a stop of the x86 interpreter
/// (`otw_x86emu::Exit`) of a 32-bit thread: what the x86_64 kernel's CPU
/// would have made of the same instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// `int 0x80`: a call through the thunk at EIP - 2 (if it is one).
    SystemCall,
    /// `syscall` of an x64 thread (`abi64::stop_for`; RIP after it):
    /// NTDLL's stub, the service RAX names (`abi64::service`).
    Service,
    /// `int 0x81`: a callback returned.
    CallbackReturn,
    /// `int 0x29`: `__fastfail`, the process ends.
    FastFail,
    /// The page fault of an access (a page to make or copy first).
    PageFault(crate::x86emu::Fault),
    /// The fault `vector`, raised at EIP; `at_int`: EIP is after an
    /// `int n` whose gate user mode may not use, and goes back to it.
    Raise { vector: u8, at_int: bool },
    /// An instruction the interpreter does not have yet: an invalid
    /// instruction to the program (and a line in the log).
    Unsupported,
    /// Nothing to do (its budget ran out).
    Resume,
}

/// The [`Stop`] for an interpreter exit.
pub fn stop_for(exit: crate::x86emu::Exit) -> Stop {
    use crate::x86emu::Exit;
    match exit {
        Exit::Interrupt(SYSTEM_CALL) => Stop::SystemCall,
        Exit::Interrupt(CALLBACK_RETURN) => Stop::CallbackReturn,
        Exit::Interrupt(FAST_FAIL) => Stop::FastFail,
        // `into` with OF set and `int1`: traps, after the instruction.
        Exit::Interrupt(4) => Stop::Raise { vector: vector::OVERFLOW, at_int: false },
        Exit::Interrupt(1) => Stop::Raise { vector: vector::DEBUG, at_int: false },
        Exit::Interrupt(_) => Stop::Raise { vector: vector::PROTECTION, at_int: true },
        Exit::Breakpoint => Stop::Raise { vector: vector::BREAKPOINT, at_int: false },
        Exit::PageFault(fault) => Stop::PageFault(fault),
        Exit::Unsupported => Stop::Unsupported,
        // A 32-bit program's `sysenter`: no such door into OTW.
        Exit::InvalidOpcode | Exit::Sysenter | Exit::Syscall => Stop::Raise { vector: vector::INVALID_OPCODE, at_int: false },
        Exit::DivideError => Stop::Raise { vector: vector::DIVIDE, at_int: false },
        Exit::BoundRange => Stop::Raise { vector: vector::BOUND, at_int: false },
        // `hlt` in user mode is privileged, as `cli` and the rest.
        Exit::GeneralProtection | Exit::Halt => Stop::Raise { vector: vector::PROTECTION, at_int: false },
        Exit::StackFault => Stop::Raise { vector: vector::STACK, at_int: false },
        Exit::FloatingPoint => Stop::Raise { vector: vector::FLOATING_POINT, at_int: false },
        Exit::SimdFloatingPoint => Stop::Raise { vector: vector::SIMD, at_int: false },
        Exit::Limit => Stop::Resume,
    }
}

/// A page fault's error code bits for an access the interpreter refused.
pub fn page_error(access: crate::x86emu::Access) -> u64 {
    use crate::x86emu::Access;
    1 | match access {
        Access::Read => 0,
        Access::Write => PAGE_WRITE,
        Access::Execute => PAGE_FETCH,
    }
}

/// What the log calls the fault `vector`.
pub fn exception_name(vector: u8) -> &'static str {
    match vector {
        vector::DIVIDE => "division by zero",
        vector::BREAKPOINT => "breakpoint",
        vector::INVALID_OPCODE => "invalid instruction",
        vector::PROTECTION => "protection fault",
        vector::PAGE => "access violation",
        _ => "exception",
    }
}

/// A 32-bit thread's registers as an exception's CONTEXT has them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context32 {
    pub eax: u32,
    pub ecx: u32,
    pub edx: u32,
    pub ebx: u32,
    pub esp: u32,
    pub ebp: u32,
    pub esi: u32,
    pub edi: u32,
    pub eip: u32,
    pub eflags: u32,
    pub cs: u16,
    pub ss: u16,
}

/// The frame the program's exception dispatcher starts with, for an
/// exception `code` at `at` (with `params`) of a thread in `context`:
/// where it goes (the new ESP) and its bytes. At ESP: a return address
/// (`at`), the record's address, the context's; the EXCEPTION_RECORD and
/// the CONTEXT (CONTEXT_FULL) after them; 0x40 bytes and more under the
/// thread's ESP, 16-byte aligned.
pub fn dispatch_frame(code: u32, at: u32, params: &[u64], context: &Context32) -> (u32, Vec<u8>) {
    let base = context.esp.wrapping_sub(0x40 + 12 + eh::RECORD_SIZE + eh::CONTEXT_SIZE) & !0xF;
    let (record, context_at) = (base + 12, base + 12 + eh::RECORD_SIZE);
    let mut frame = vec![0u8; (12 + eh::RECORD_SIZE + eh::CONTEXT_SIZE) as usize];
    let mut put = |offset: u32, value: u32| frame[offset as usize..offset as usize + 4].copy_from_slice(&value.to_le_bytes());
    put(0, at);
    put(4, record);
    put(8, context_at);
    put(12, code);
    put(12 + 12, at);
    put(12 + 16, params.len() as u32);
    for (i, p) in params.iter().enumerate() {
        put(12 + 20 + i as u32 * 4, *p as u32);
    }
    let c = 12 + eh::RECORD_SIZE;
    put(c, 0x0001_0007); // CONTEXT_FULL
    for (offset, value) in [
        (eh::CTX_EDI, context.edi),
        (eh::CTX_ESI, context.esi),
        (eh::CTX_EBX, context.ebx),
        (eh::CTX_EDX, context.edx),
        (eh::CTX_ECX, context.ecx),
        (eh::CTX_EAX, context.eax),
        (eh::CTX_EBP, context.ebp),
        (eh::CTX_EFLAGS, context.eflags),
        (eh::CTX_ESP, context.esp),
        (eh::CTX_EIP, context.eip),
    ] {
        put(c + offset, value);
    }
    put(c + 0xBC, context.cs as u32);
    put(c + 0xC8, context.ss as u32);
    (base, frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_above_the_return_address() {
        let read = |at: u64| Some(at as u32);
        assert_eq!(argument(0x1000, 0, read), Some(0x1004));
        assert_eq!(argument(0x1000, 3, read), Some(0x1010));
        assert_eq!(argument(0x1000, 0, |_| None), None);
    }

    #[test]
    fn a_stdcall_return_pops_the_return_address_and_the_arguments() {
        let (eax, edx, esp) = call_return(0x2000, &ApiOutcome::new(7, 3));
        assert_eq!((eax, edx, esp), (7, None, 0x2000 + 4 + 12));
        // cdecl: the callee pops nothing but the return address.
        assert_eq!(call_return(0x2000, &ApiOutcome::new(0, 0)).2, 0x2004);
        // A 64-bit result: EDX:EAX.
        let (eax, edx, _) = call_return(0x2000, &ApiOutcome::wide(0x1_2345_6789_ABCD, 2));
        assert_eq!((eax, edx), (0x6789_ABCD, Some(0x1_2345)));
    }

    #[test]
    fn a_callback_frame_is_the_return_address_then_the_arguments() {
        let (esp, stack) = callback_stack(0x10_0000, &[1, 2, 0xFFFF_FFFF_0000_0003], 0x7FFE_0000);
        assert_eq!(esp, 0x10_0000 - 0x200 - 16);
        assert_eq!(stack.len(), 16);
        assert_eq!(&stack[..4], &0x7FFE_0000u32.to_le_bytes());
        assert_eq!(&stack[4..8], &1u32.to_le_bytes());
        assert_eq!(&stack[12..16], &3u32.to_le_bytes(), "arguments are 32-bit");
        // The arguments end 16-byte aligned, as the caller's frame below the gap.
        assert_eq!((esp + 16) % 16, 0);
    }

    #[test]
    fn thread_stacks() {
        assert_eq!(thread_stack(0x20_0008, None, 0x7000_0010), (0x20_0000 - 4, 0x7000_0010u32.to_le_bytes().to_vec()));
        let (esp, stack) = thread_stack(0x20_0000, Some(0x55), 0x7000_0010);
        assert_eq!(esp, 0x20_0000 - 0x10);
        assert_eq!(stack, [0x7000_0010u32.to_le_bytes(), 0x55u32.to_le_bytes()].concat());
    }

    #[test]
    fn faults_become_windows_exceptions() {
        assert_eq!(exception_for(vector::PAGE, PAGE_WRITE | 1, 0x1234), (eh::STATUS_ACCESS_VIOLATION, vec![1, 0x1234]));
        assert_eq!(exception_for(vector::PAGE, 0, 0x10), (eh::STATUS_ACCESS_VIOLATION, vec![0, 0x10]));
        assert_eq!(exception_for(vector::PAGE, PAGE_FETCH | 1, 0x10), (eh::STATUS_ACCESS_VIOLATION, vec![8, 0x10]));
        assert_eq!(exception_for(vector::DIVIDE, 0, 0).0, eh::STATUS_INTEGER_DIVIDE_BY_ZERO);
        assert_eq!(exception_for(vector::INVALID_OPCODE, 0, 0).0, 0xC000_001D);
        assert_eq!(exception_for(vector::BREAKPOINT, 0, 0).0, 0x8000_0003);
        assert_eq!(exception_for(vector::PROTECTION, 0, 0), (eh::STATUS_ACCESS_VIOLATION, vec![0, u64::MAX]));
        assert_eq!(exception_for(vector::SIMD, 0, 0).0, 0xC000_0090);
    }

    /// The interpreter's stops are what the x86_64 kernel's CPU makes of
    /// the same instructions: OTW's doors, the CPU's faults and traps.
    #[test]
    fn interpreter_stops_are_the_cpus_exceptions() {
        use crate::x86emu::{Access, Exit, Fault};
        assert_eq!(stop_for(Exit::Interrupt(0x80)), Stop::SystemCall);
        assert_eq!(stop_for(Exit::Interrupt(0x81)), Stop::CallbackReturn);
        assert_eq!(stop_for(Exit::Interrupt(0x29)), Stop::FastFail);
        assert_eq!(stop_for(Exit::Interrupt(0x2E)), Stop::Raise { vector: vector::PROTECTION, at_int: true });
        assert_eq!(stop_for(Exit::Interrupt(4)), Stop::Raise { vector: vector::OVERFLOW, at_int: false });
        assert_eq!(stop_for(Exit::Breakpoint), Stop::Raise { vector: vector::BREAKPOINT, at_int: false });
        assert_eq!(stop_for(Exit::Halt), Stop::Raise { vector: vector::PROTECTION, at_int: false });
        assert_eq!(stop_for(Exit::Sysenter), Stop::Raise { vector: vector::INVALID_OPCODE, at_int: false });
        assert_eq!(stop_for(Exit::DivideError), Stop::Raise { vector: vector::DIVIDE, at_int: false });
        assert_eq!(stop_for(Exit::Unsupported), Stop::Unsupported);
        assert_eq!(stop_for(Exit::Limit), Stop::Resume);
        let fault = Fault { address: 0x1234, access: Access::Write };
        assert_eq!(stop_for(Exit::PageFault(fault)), Stop::PageFault(fault));
        // As the CPU's error code: the access violation's first parameter.
        for (access, kind) in [(Access::Read, 0), (Access::Write, 1), (Access::Execute, 8)] {
            assert_eq!(exception_for(vector::PAGE, page_error(access), 0x1234).1, vec![kind, 0x1234]);
        }
        assert_eq!(exception_for(vector::OVERFLOW, 0, 0).0, 0xC000_0095);
    }

    #[test]
    fn the_dispatch_frame_holds_the_record_and_the_context() {
        let context = Context32 { eax: 1, ecx: 2, edx: 3, ebx: 4, esp: 0x8_0000, ebp: 6, esi: 7, edi: 8, eip: 0x40_1000, eflags: 0x246, cs: CODE_SELECTOR, ss: DATA_SELECTOR };
        let (base, frame) = dispatch_frame(eh::STATUS_ACCESS_VIOLATION, 0x40_1000, &[1, 0x1234], &context);
        assert_eq!(base % 16, 0);
        assert!(base + frame.len() as u32 <= 0x8_0000 - 0x40);
        let word = |offset: u32| u32::from_le_bytes(frame[offset as usize..offset as usize + 4].try_into().unwrap());
        assert_eq!(word(0), 0x40_1000, "the return address is the faulting instruction");
        assert_eq!(word(4), base + 12, "the record follows the three words");
        assert_eq!(word(8), base + 12 + eh::RECORD_SIZE);
        assert_eq!(word(12), eh::STATUS_ACCESS_VIOLATION);
        assert_eq!(word(12 + 12), 0x40_1000, "ExceptionAddress");
        assert_eq!((word(12 + 16), word(12 + 20), word(12 + 24)), (2, 1, 0x1234));
        let c = 12 + eh::RECORD_SIZE;
        assert_eq!(word(c), 0x0001_0007);
        assert_eq!((word(c + eh::CTX_EAX), word(c + eh::CTX_EDI), word(c + eh::CTX_ESP)), (1, 8, 0x8_0000));
        assert_eq!((word(c + eh::CTX_EIP), word(c + eh::CTX_EFLAGS)), (0x40_1000, 0x246));
        assert_eq!((word(c + 0xBC), word(c + 0xC8)), (0x23, 0x2B));
    }
}
