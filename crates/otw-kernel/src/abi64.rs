//! How a 64-bit x86 (x64) thread meets OTW's kernel, whatever runs its
//! code: the x86_64 kernel's CPU, or the aarch64 kernel's interpreter
//! (`otw-x86emu` in 64-bit mode, #1338). Both use these, so an x64
//! program sees the same thunks, stack frames and exceptions on either;
//! what a 32-bit thread has instead is [`crate::abi32`].
//!
//! - An import is a thunk as a 32-bit one is (a prologue of its own, then
//!   `int 0x80; ret`, [`crate::thunk`]); the kernel finds the import from
//!   the address of its `int 0x80`. The Microsoft x64 calling convention:
//!   the first four arguments in RCX, RDX, R8, R9 (floating-point ones in
//!   XMM0-3 by position), the rest above the return address and the
//!   32-byte home area ([`argument`]); the result in RAX (XMM0), the
//!   callee pops nothing but the return address ([`call_return`]).
//! - A callback into the program ([`callback_frame`]) returns to `int
//!   0x81` at the sentinel page, as a 32-bit one.
//! - A thread starts with its return thunk on its stack and its
//!   parameter in RCX ([`thread_stack`]); its TEB is GS's base.
//! - NTDLL's `syscall` stubs go on to the thunk of the function their
//!   service number names ([`service`]).
//! - A CPU fault becomes the exception Windows raises for it (the same
//!   as a 32-bit thread's, [`crate::abi32::exception_for`]), given to the
//!   program's dispatcher with a record and an x64 CONTEXT (XMM0-15 and
//!   MXCSR among its registers) under the thread's stack
//!   ([`dispatch_frame`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::abi32::Stop;
use crate::{context64, context_ex};
use crate::memory::{ApiOutcome, FullRegisters};

/// The selectors an x64 thread has on 64-bit Windows: code, data (and
/// stack, DS, ES, GS), and FS (as the x64 CONTEXT records them).
pub const CODE_SELECTOR: u16 = 0x33;
pub const DATA_SELECTOR: u16 = 0x2B;
pub const FS_SELECTOR: u16 = 0x53;

/// The length of `syscall` (`0F 05`).
pub const SYSCALL_LENGTH: u64 = 2;

/// STATUS_INVALID_SYSTEM_SERVICE: what a `syscall` with a service number
/// OTW does not know returns, as Windows answers.
pub const STATUS_INVALID_SYSTEM_SERVICE: u64 = 0xC000_001C;

/// Argument `index` of a call made through a thunk: the first four from
/// `registers` (RCX, RDX, R8, R9), the rest above the return address (at
/// RSP) and the home area.
pub fn argument(registers: [u64; 4], rsp: u64, index: usize, read_u64: impl FnOnce(u64) -> Option<u64>) -> Option<u64> {
    if index < 4 {
        Some(registers[index])
    } else {
        read_u64(rsp + 8 + index as u64 * 8)
    }
}

/// The registers after a call made through a thunk returns: RAX (a
/// 32-bit result sign-extended where Windows' types are, `widen`) and RSP
/// past the return address.
pub fn call_return(rsp: u64, outcome: &ApiOutcome) -> (u64, u64) {
    (outcome.wide.unwrap_or_else(|| crate::syscall::widen(outcome.value)), rsp + 8)
}

/// A callback called from a thread whose RSP is `caller`: its RSP, what
/// is there (the return address `return_to`, the home area, the
/// arguments after the fourth), and RCX, RDX, R8, R9. Below a gap of
/// 0x200 bytes the caller's frame keeps; RSP is 8 (mod 16) at entry, as
/// after a `call`.
pub fn callback_frame(caller: u64, args: &[u64], return_to: u64) -> (u64, Vec<u8>, [u64; 4]) {
    let stack_args = args.len().saturating_sub(4);
    let rsp = ((caller - 0x200) & !0xF) - ((32 + stack_args as u64 * 8 + 15) & !15) - 8;
    let mut stack = vec![0u8; 8 + 32 + stack_args * 8];
    stack[..8].copy_from_slice(&return_to.to_le_bytes());
    for (i, value) in args.iter().skip(4).enumerate() {
        stack[40 + i * 8..48 + i * 8].copy_from_slice(&value.to_le_bytes());
    }
    let get = |i: usize| args.get(i).copied().unwrap_or(0);
    (rsp, stack, [get(0), get(1), get(2), get(3)])
}

/// A new thread's stack at `top`: its RSP, with the return thunk there.
/// A thread with a parameter (CreateThread's, which goes in RCX) starts
/// 0x40 bytes under the top; the first thread (none), under the 16-byte
/// aligned top. RSP is 8 (mod 16), as after a `call`.
pub fn thread_stack(top: u64, param: Option<u64>, return_thunk: u64) -> (u64, Vec<u8>) {
    let rsp = match param {
        Some(_) => ((top - 0x40) & !0xF) - 8,
        None => (top & !0xF) - 8,
    };
    (rsp, return_thunk.to_le_bytes().to_vec())
}

/// The arguments of a call with floating-point ones among them: all in
/// their places as any value, and the first four floats in XMM0-XMM3 by
/// position besides (their integer registers holding the same bits, as
/// the convention asks of a varargs call).
pub fn float_args(args: &[u64], floats: &[bool]) -> (Vec<u64>, Vec<(usize, u64)>) {
    let vectors = args.iter().enumerate().take(4).filter(|&(i, _)| floats.get(i).copied().unwrap_or(false)).map(|(i, &bits)| (i, bits)).collect();
    (args.to_vec(), vectors)
}

/// Where a `syscall` goes (NTDLL's stubs are Windows' system call stubs,
/// so that a sandbox's broker can intercept them): to the thunk of the
/// function its service number names (`thunk`), with RCX back from R10,
/// as though the stub had called the thunk (which returns to the stub's
/// caller). None: the stub returns STATUS_INVALID_SYSTEM_SERVICE.
pub fn service(thunk: Option<u64>, r10: u64) -> Option<(u64, u64)> {
    thunk.map(|thunk| (thunk, r10))
}

/// What the kernel does with a stop of the x86 interpreter of an x64
/// thread: as a 32-bit thread's (`abi32::stop_for`), but `syscall` is
/// NTDLL's door into the system ([`Stop::Service`]).
pub fn stop_for(exit: crate::x86emu::Exit) -> Stop {
    match exit {
        crate::x86emu::Exit::Syscall => Stop::Service,
        exit => crate::abi32::stop_for(exit),
    }
}

/// The frame the program's exception dispatcher starts with, for an
/// exception `code` at `at` (with `params`) of a thread whose registers
/// are `full` (RIP where it goes on): its RSP (16-byte aligned; the frame
/// ends 0x1C0 bytes and more under the thread's RSP), the record's and
/// the context's
/// addresses (RCX and RDX for the dispatcher), and the bytes from RSP:
/// the return address (that RIP), the EXCEPTION_RECORD at RSP + 0x30, the
/// CONTEXT (`context64::CONTEXT_EXCEPTION`) 16-byte aligned after it and
/// its CONTEXT_EX.
pub fn dispatch_frame(code: u32, at: u64, params: &[u64], full: &FullRegisters) -> (u64, u64, u64, Vec<u8>) {
    let size = context64::RECORD_SIZE + context64::CONTEXT_SIZE + context_ex::ROOM;
    let rsp = full.gpr[4].wrapping_sub(u64::from(0x200 + size)) & !0xF;
    let record = rsp + 0x30;
    let context = (record + context64::RECORD_SIZE as u64 + 15) & !15;
    let mut frame = vec![0u8; (context - rsp) as usize];
    frame[..8].copy_from_slice(&full.rip.to_le_bytes());
    let record_bytes = context64::record(code, 0, at, params);
    frame[(record - rsp) as usize..(record - rsp) as usize + record_bytes.len()].copy_from_slice(&record_bytes);
    frame.extend_from_slice(&context64::encode_exception(full));
    frame.extend_from_slice(&context_ex::after(context, context64::CONTEXT_SIZE));
    (rsp, record, context, frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi32::vector;

    #[test]
    fn four_arguments_in_registers_the_rest_above_the_home_area() {
        let regs = [1, 2, 3, 4];
        let read = |at: u64| Some(at);
        assert_eq!(argument(regs, 0x1000, 0, read), Some(1));
        assert_eq!(argument(regs, 0x1000, 3, read), Some(4));
        // The fifth: above the return address (8) and the home area (32).
        assert_eq!(argument(regs, 0x1000, 4, read), Some(0x1000 + 8 + 32));
        assert_eq!(argument(regs, 0x1000, 6, read), Some(0x1000 + 8 + 48));
        assert_eq!(argument(regs, 0x1000, 4, |_| None), None);
    }

    #[test]
    fn a_return_pops_only_the_return_address_and_widens_handles() {
        assert_eq!(call_return(0x2000, &ApiOutcome::new(7, 3)), (7, 0x2008));
        // INVALID_HANDLE_VALUE and negative statuses: 64-bit -1.
        assert_eq!(call_return(0x2000, &ApiOutcome::new(u32::MAX, 0)).0, u64::MAX);
        assert_eq!(call_return(0x2000, &ApiOutcome::new(0xC000_0005, 0)).0, 0xC000_0005);
        assert_eq!(call_return(0x2000, &ApiOutcome::wide(0x1_2345_6789_ABCD, 2)).0, 0x1_2345_6789_ABCD);
    }

    #[test]
    fn a_callback_frame_has_the_home_area_and_the_fifth_argument_above_it() {
        let (rsp, stack, regs) = callback_frame(0x10_0008, &[1, 2, 3, 4, 5, 6], 0x7FFE_0000);
        assert_eq!(regs, [1, 2, 3, 4]);
        assert_eq!(rsp % 16, 8, "as after a call");
        assert!(rsp + stack.len() as u64 <= 0x10_0008 - 0x200);
        assert_eq!(&stack[..8], &0x7FFE_0000u64.to_le_bytes());
        assert_eq!(&stack[8..40], &[0u8; 32], "the home area");
        assert_eq!(&stack[40..48], &5u64.to_le_bytes());
        assert_eq!(&stack[48..56], &6u64.to_le_bytes());
        // Arguments the callee reads where `argument` finds them.
        let read = |at: u64| Some(u64::from_le_bytes(stack[(at - rsp) as usize..(at - rsp) as usize + 8].try_into().unwrap()));
        assert_eq!(argument(regs, rsp, 5, read), Some(6));
        // Fewer than four: zeros in the rest, nothing on the stack but the
        // return address and the home area.
        let (rsp, stack, regs) = callback_frame(0x10_0000, &[9], 0x7FFE_0000);
        assert_eq!((regs, stack.len(), rsp % 16), ([9, 0, 0, 0], 40, 8));
    }

    #[test]
    fn thread_stacks() {
        assert_eq!(thread_stack(0x20_0008, None, 0x7000_0010), (0x20_0000 - 8, 0x7000_0010u64.to_le_bytes().to_vec()));
        assert_eq!(thread_stack(0x20_0000, Some(0x55), 0x7000_0010).0, 0x20_0000 - 0x40 - 8);
    }

    #[test]
    fn float_arguments_go_in_xmm_by_position() {
        let one = 1.0f64.to_bits();
        let (args, vectors) = float_args(&[5, one, 6, one, one], &[false, true, false, true, true]);
        assert_eq!(args, [5, one, 6, one, one]);
        // The fifth is on the stack only.
        assert_eq!(vectors, [(1, one), (3, one)]);
    }

    #[test]
    fn syscall_goes_to_the_service_thunk_with_rcx_from_r10() {
        assert_eq!(service(Some(0x7000_0040), 0x1234), Some((0x7000_0040, 0x1234)));
        assert_eq!(service(None, 0x1234), None);
    }

    /// The interpreter's stops in 64-bit mode: `syscall` is NTDLL's door,
    /// the rest as a 32-bit thread's.
    #[test]
    fn interpreter_stops() {
        use crate::x86emu::Exit;
        assert_eq!(stop_for(Exit::Syscall), Stop::Service);
        assert_eq!(stop_for(Exit::Interrupt(0x80)), Stop::SystemCall);
        assert_eq!(stop_for(Exit::Interrupt(0x81)), Stop::CallbackReturn);
        assert_eq!(stop_for(Exit::Interrupt(0x29)), Stop::FastFail);
        assert_eq!(stop_for(Exit::StackFault), Stop::Raise(vector::STACK));
        assert_eq!(stop_for(Exit::GeneralProtection), Stop::Raise(vector::PROTECTION));
        assert_eq!(stop_for(Exit::Breakpoint), Stop::Software(vector::BREAKPOINT));
        assert_eq!(stop_for(Exit::Unsupported), Stop::Unsupported);
        assert_eq!(stop_for(Exit::Limit), Stop::Resume);
    }

    #[test]
    fn the_dispatch_frame_holds_the_record_and_the_x64_context() {
        let mut full = FullRegisters::default();
        full.gpr = core::array::from_fn(|i| 0x100 + i as u64);
        full.gpr[4] = 0x8_0008;
        full.rip = 0x1_4000_1000;
        full.eflags = 0x246;
        full.mxcsr = 0x1F80;
        full.xmm[0] = [0x11; 16];
        full.xmm[15] = [0xFF; 16];
        let (rsp, record, context, frame) = dispatch_frame(crate::eh::STATUS_ACCESS_VIOLATION, full.rip, &[1, 0x1234], &full);
        assert_eq!(rsp % 16, 0);
        assert!(rsp + frame.len() as u64 <= 0x8_0008 - 0x1C0);
        assert_eq!((record, context % 16), (rsp + 0x30, 0));
        assert!(context >= record + context64::RECORD_SIZE as u64);
        let at = |va: u64, n: usize| &frame[(va - rsp) as usize..(va - rsp) as usize + n];
        let q = |va: u64| u64::from_le_bytes(at(va, 8).try_into().unwrap());
        assert_eq!(q(rsp), 0x1_4000_1000, "the return address is the faulting instruction");
        assert_eq!(q(record) as u32, crate::eh::STATUS_ACCESS_VIOLATION);
        assert_eq!(q(record + 0x10), 0x1_4000_1000, "ExceptionAddress");
        assert_eq!((q(record + 0x18) as u32, q(record + 0x20), q(record + 0x28)), (2, 1, 0x1234));
        let decoded = context64::decode(at(context, context64::CONTEXT_SIZE as usize));
        assert_eq!(decoded.gpr, full.gpr);
        assert_eq!((decoded.rip, decoded.mxcsr), (full.rip, 0x1F80));
        assert_eq!((decoded.xmm[0], decoded.xmm[15]), ([0x11; 16], [0xFF; 16]), "XMM0-15");
        assert_eq!(u32::from_le_bytes(at(context + 0x30, 4).try_into().unwrap()), context64::CONTEXT_EXCEPTION);
        assert_eq!(u16::from_le_bytes(at(context + 0x38, 2).try_into().unwrap()), CODE_SELECTOR);
    }
}
