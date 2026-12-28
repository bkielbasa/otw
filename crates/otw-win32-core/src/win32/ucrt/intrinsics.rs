//! What a 32-bit Microsoft compiler calls by itself, with the arguments
//! on the x87 stack (#2256), as documented and as Windows answered
//! `crt2256.c` (testdata/crt2256-windows.txt, the `x87` lines):
//!
//! - `_CIsqrt`, `_CIpow` and the others (`/Oi` with x87 code): the
//!   function of the name after `_CI` of ST0, or of ST1 and ST0 where it
//!   takes two; the arguments are popped and the result left in ST0. The
//!   import is machine code that puts them on the stack as `double`s and
//!   makes the call `sqrt` or `pow` is.
//! - `_ftol` and `_ftol2` (a cast of a floating-point value to an
//!   integer): ST0 popped, cut towards zero, in EDX:EAX;
//!   0x8000000000000000 for one that does not fit. No system call:
//!   machine code alone. The rounding of the control word is as it was
//!   afterwards. `_ftol2_sse` and `_ftol2_sse_excpt` give 32 bits in EAX,
//!   0x80000000 for a value that does not fit them, and leave EDX alone.
//! - `_chkesp` (debug code, after `cmp esi, esp`): goes back when the two
//!   are equal, every register kept; else a breakpoint.
//! - `_EH_prolog` (Visual C++ 6: `mov eax, handler; call _EH_prolog`): an
//!   exception registration { next, handler, state -1 } below the
//!   caller's EBP, linked in at FS:[0], and EBP set up as the caller's
//!   `push ebp; mov ebp, esp`.
//! - `__libm_sse2_sin` and its kin (code for SSE2): the function of the
//!   name after `__libm_sse2_`, argument and result in XMM registers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::syscall::Native,
    win32::{ApiContext, ApiOutcome, GuestMemory},
};

/// `_CI*` with one argument.
static ONE: [u8; 30] = [
    0x83, 0xEC, 0x08, // sub esp, 8
    0xDD, 0x1C, 0x24, // fstp qword [esp]
    0xE8, 0x0E, 0x00, 0x00, 0x00, // call the system call (the jmp below)
    0x89, 0x04, 0x24, // mov [esp], eax
    0x89, 0x54, 0x24, 0x04, // mov [esp+4], edx
    0xDD, 0x04, 0x24, // fld qword [esp]
    0x83, 0xC4, 0x08, // add esp, 8
    0xC3, // ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // jmp the import's system call
];

/// `_CI*` with two: ST1 the first, ST0 the second.
static TWO: [u8; 34] = [
    0x83, 0xEC, 0x10, // sub esp, 16
    0xDD, 0x5C, 0x24, 0x08, // fstp qword [esp+8]
    0xDD, 0x1C, 0x24, // fstp qword [esp]
    0xE8, 0x0E, 0x00, 0x00, 0x00, // call the system call (the jmp below)
    0x89, 0x04, 0x24, // mov [esp], eax
    0x89, 0x54, 0x24, 0x04, // mov [esp+4], edx
    0xDD, 0x04, 0x24, // fld qword [esp]
    0x83, 0xC4, 0x10, // add esp, 16
    0xC3, // ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // jmp the import's system call
];

/// `_ftol2_sse` and `_ftol2_sse_excpt`.
static TO_INT: [u8; 15] = [
    0x83, 0xEC, 0x08, // sub esp, 8
    0xDD, 0x1C, 0x24, // fstp qword [esp]
    0xF2, 0x0F, 0x2C, 0x04, 0x24, // cvttsd2si eax, [esp]
    0x83, 0xC4, 0x08, // add esp, 8
    0xC3, // ret
];

/// `_chkesp`.
static CHECK_ESP: [u8; 4] = [
    0x75, 0x01, // jne the breakpoint
    0xC3, // ret
    0xCC, // int3
];

/// `_EH_prolog`.
static EH_PROLOG: [u8; 31] = [
    0x6A, 0xFF, // push -1
    0x50, // push eax
    0x64, 0xA1, 0, 0, 0, 0, // mov eax, fs:[0]
    0x50, // push eax
    0x64, 0x89, 0x25, 0, 0, 0, 0, // mov fs:[0], esp
    0x8B, 0x44, 0x24, 0x0C, // mov eax, [esp+0Ch] (the return address)
    0x89, 0x6C, 0x24, 0x0C, // mov [esp+0Ch], ebp
    0x8D, 0x6C, 0x24, 0x0C, // lea ebp, [esp+0Ch]
    0x50, // push eax
    0xC3, // ret
];

/// `_ftol` and `_ftol2`.
static TO_INTEGER: [u8; 42] = [
    0x83, 0xEC, 0x0C, // sub esp, 12
    0xD9, 0x7C, 0x24, 0x08, // fnstcw [esp+8]
    0x0F, 0xB7, 0x44, 0x24, 0x08, // movzx eax, word [esp+8]
    0x80, 0xCC, 0x0C, // or ah, 0x0C (towards zero)
    0x66, 0x89, 0x44, 0x24, 0x0A, // mov [esp+10], ax
    0xD9, 0x6C, 0x24, 0x0A, // fldcw [esp+10]
    0xDF, 0x3C, 0x24, // fistp qword [esp]
    0xD9, 0x6C, 0x24, 0x08, // fldcw [esp+8]
    0x8B, 0x04, 0x24, // mov eax, [esp]
    0x8B, 0x54, 0x24, 0x04, // mov edx, [esp+4]
    0x83, 0xC4, 0x0C, // add esp, 12
    0xC3, // ret
];

/// The function a `_CI*` helper is, and how many arguments it takes.
pub(super) fn maths(name: &str) -> Option<(&'static str, usize)> {
    Some(match name {
        "_CIacos" => ("acos", 1),
        "_CIasin" => ("asin", 1),
        "_CIatan" => ("atan", 1),
        "_CIcos" => ("cos", 1),
        "_CIcosh" => ("cosh", 1),
        "_CIexp" => ("exp", 1),
        "_CIlog" => ("log", 1),
        "_CIlog10" => ("log10", 1),
        "_CIsin" => ("sin", 1),
        "_CIsinh" => ("sinh", 1),
        "_CIsqrt" => ("sqrt", 1),
        "_CItan" => ("tan", 1),
        "_CItanh" => ("tanh", 1),
        "_CIatan2" => ("atan2", 2),
        "_CIfmod" => ("fmod", 2),
        "_CIpow" => ("pow", 2),
        _ => return None,
    })
}

/// How many stack slots the system call of one of the helpers reads (the
/// machine code puts them there).
pub(crate) fn arg_count(name: &str) -> Option<usize> {
    match name {
        "_ftol" | "_ftol2" | "_ftol2_sse" | "_ftol2_sse_excpt" | "_chkesp" | "_EH_prolog" => Some(0),
        "_CIacos" | "_CIasin" | "_CIatan" | "_CIcos" | "_CIcosh" | "_CIexp" | "_CIlog" | "_CIlog10" | "_CIsin" | "_CIsinh"
        | "_CIsqrt" | "_CItan" | "_CItanh" => Some(2),
        "_CIatan2" | "_CIfmod" | "_CIpow" => Some(4),
        "_local_unwind2" => Some(2),
        "_global_unwind2" => Some(1),
        _ => None,
    }
}

/// Whether `name` is one of the helpers.
pub(crate) fn is(name: &str) -> bool {
    arg_count(name).is_some() || sse2(name).is_some()
}

/// The unwinding a Visual C++ function with `__try` calls:
/// `_local_unwind2(frame, level)` runs the `__finally` blocks of the
/// frame's try levels down to `level`, `_global_unwind2(frame)` the
/// handlers of every frame above it, as RtlUnwind.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, slots: &[u32]) -> Option<ApiOutcome> {
    let slot = |i: usize| slots.get(i).copied().unwrap_or(0);
    match name {
        "_local_unwind2" => crate::win32::cxx::seh_local_unwind(memory, slot(0), slot(1) as i32),
        "_global_unwind2" => crate::win32::seh32::unwind_for_jump(ctx, memory, slot(0)),
        _ => return None,
    }
    Some(ApiOutcome::cdecl(0))
}

/// The function `__libm_sse2_<name>` stands for.
pub(super) fn sse2(name: &str) -> Option<&'static str> {
    Some(match name {
        "__libm_sse2_acos" => "acos",
        "__libm_sse2_acosf" => "acosf",
        "__libm_sse2_asin" => "asin",
        "__libm_sse2_asinf" => "asinf",
        "__libm_sse2_atan" => "atan",
        "__libm_sse2_atan2" => "atan2",
        "__libm_sse2_atanf" => "atanf",
        "__libm_sse2_cos" => "cos",
        "__libm_sse2_cosf" => "cosf",
        "__libm_sse2_exp" => "exp",
        "__libm_sse2_expf" => "expf",
        "__libm_sse2_log" => "log",
        "__libm_sse2_log10" => "log10",
        "__libm_sse2_log10f" => "log10f",
        "__libm_sse2_logf" => "logf",
        "__libm_sse2_pow" => "pow",
        "__libm_sse2_powf" => "powf",
        "__libm_sse2_sin" => "sin",
        "__libm_sse2_sinf" => "sinf",
        "__libm_sse2_tan" => "tan",
        "__libm_sse2_tanf" => "tanf",
        _ => return None,
    })
}

/// The machine code a 32-bit program's import of one of the helpers is.
pub(crate) fn native(name: &str) -> Option<Native> {
    let count = arg_count(name).filter(|_| !name.ends_with("_unwind2"))?;
    let (code, slow): (&'static [u8], bool) = match (name, count) {
        ("_ftol2_sse" | "_ftol2_sse_excpt", _) => (&TO_INT, false),
        ("_chkesp", _) => (&CHECK_ESP, false),
        ("_EH_prolog", _) => (&EH_PROLOG, false),
        (_, 0) => (&TO_INTEGER, false),
        (_, 2) => (&ONE, true),
        _ => (&TWO, true),
    };
    Some(Native { code, slow })
}
