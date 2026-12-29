//! An x86 interpreter for OTW's aarch64 kernel (#1314, part 1: #1320).
//!
//! It decodes and runs 32-bit protected-mode and 64-bit user code (see
//! "64-bit mode" below for what that adds): the prefixes,
//! ModRM/SIB with 16- and 32-bit addressing, the integer instruction set,
//! EFLAGS exactly, the FS and GS bases. Memory is the embedder's
//! ([`Memory`]): every access can fault, and the fault comes back with
//! its address and kind. [`Cpu::run`] goes until something the embedder
//! has to handle ([`Exit`]).
//!
//! The crate is `no_std`, has no dependencies and allocates nothing: the
//! bare-metal kernels and the host tests use the same code.
//!
//! # Where x86 code enters OTW
//!
//! On the x86_64 kernel an x86 program calls OTW's Win32 implementation
//! through its imports: each IAT slot points at a thunk at
//! `THUNK_BASE + THUNK_STRIDE * index` (`otw_kernel::iat`,
//! `0x7000_0000`), whose code is a prologue a detour may copy, then `int
//! 0x80; ret` (`CD 80 C3`, `otw_kernel::thunk`). The kernel finds the
//! import from the address of the `int 0x80` (EIP after it, less 2) and
//! the arguments on the guest stack above the return address; the
//! thunk's `ret` returns to the caller (stdcall callees pop their
//! arguments in the kernel by moving ESP). A callback into the program
//! returns to `int 0x81` at `CALLBACK_RETURN` (the sentinel page). Some
//! imports are bound to small x86 functions in a page of their own,
//! which run as ordinary guest code and may jump to their thunk's system
//! call for a slow path.
//!
//! Here those are [`Exit::Interrupt`]`(0x80)` and `(0x81)` with EIP after
//! the instruction, as the CPU leaves it: the same thunks work unchanged
//! under the interpreter. `int 0x2e` and `sysenter` (genuine NTDLL
//! stubs) are [`Exit::Interrupt`]`(0x2e)` and [`Exit::Sysenter`].
//!
//! # Exits and precise state
//!
//! A fault (page fault, invalid opcode, divide error, general protection,
//! `hlt`, an instruction not implemented yet) leaves the CPU as it was at
//! the start of the instruction, EIP at its first byte, so the embedder
//! can raise the Windows exception with that context and resume. A trap
//! (`int n`, `int3`, `into`, `int1`, `sysenter`) leaves EIP after it.
//! A `rep` string instruction that faults midway leaves the iterations
//! done committed (ECX, ESI, EDI moved) and EIP at the instruction, as
//! the CPU does.
//!
//! # Self-modifying code
//!
//! There is no decode cache: every instruction is fetched when it runs
//! (one [`Memory::fetch_window`], then [`Memory::fetch`] for what lies in
//! the next page), so code a program writes runs as written. A cache of
//! each instruction's decoded prefixes, used only when the bytes fetched
//! again are the ones it decoded, was measured slower than decoding them
//! (#1340): what a cache saves has to be more than one instruction's
//! decoding, and its check cannot be made per instruction.
//!
//! # 64-bit mode
//!
//! [`Mode::Long64`] (#1322) runs 64-bit user code: REX prefixes (only
//! right before the opcode; SPL-DIL and R8B-R15B with one), RIP-relative
//! operands, 64-bit pushes, pops and near branches (Intel's: 66 does not
//! cut them), 32-bit results zero-extended, `movsxd`, `cmpxchg16b`,
//! `movabs`, FS and GS bases of 64 bits, the others 0. Addresses must be
//! canonical (48 bits), every byte of an access (#1335: one that runs
//! past 2^47 faults whole; one that wraps at 2^64 does not; the x87's
//! m80 and images in pieces): `#GP` ([`Exit::GeneralProtection`]), or
//! `#SS` ([`Exit::StackFault`]) for a stack reference (the stack, a base
//! of RSP or RBP; ES, CS, SS and DS prefixes count for nothing, FS and
//! GS do); a branch to a
//! non-canonical address faults at the branch. The opcodes the mode does
//! not have are `#UD`. `syscall` is [`Exit::Syscall`] with RIP after it,
//! RCX and R11 as the CPU sets them; `sysret` and `swapgs` are `#GP`.
//!
//! # x87, MMX, SSE, SSE2
//!
//! [`ext`] (#1321) runs them in software, bit for bit as the CPUs do for
//! everything but the x87's transcendental instructions (within 1 ulp)
//! and `rcpps`/`rsqrtps` (correctly rounded, the CPUs approximate); its
//! state is [`ext::Extended`] in [`Cpu::ext`]. Unmasked floating-point
//! exceptions are [`Exit::FloatingPoint`] and [`Exit::SimdFloatingPoint`].
//! CPUID reports SSE2 and nothing later.
//! In [`ext`] the ModRM `reg` field is `reg_field()` (three bits: x87,
//! MMX, a group's `/n`) or `modrm_reg()` (REX.R added: XMM0-15), and a
//! register r/m from `modrm()` is 0-15 (REX.B added): x87 and MMX take
//! its low three bits. In 64-bit mode FIP and FDP are 64 bits: `fxsave`
//! and `fxrstor` with REX.W store and load them whole (`fxsave64`), the
//! other images their low halves; both `fxsave` forms hold XMM8-15 there
//! (#1331, measured on Windows x64).

#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

mod alu;
mod decode;
pub mod ext;
mod long;
mod memory;
mod ops;
mod ops0f;
mod state;
mod string;

pub use memory::{Access, Fault, Memory};
pub use state::{default_cpuid, flags, x64_cpuid, reg, Config, Cpu, Exit, Mode, Seg, Size};

#[cfg(test)]
mod tests;
