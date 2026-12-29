//! What 32-bit MSVCRT.DLL lacked that programs built against it call
//! (#2256): the maths functions and the scanf family.
//!
//! - The maths functions (`sqrt`, `floor`, `pow`, `sin`...) are the
//!   UCRT's, reached as a 32-bit UCRT program reaches them
//!   (`ucrt::x86`): `double`s in two stack slots each, the result on the
//!   x87 stack by the machine code bound to the import (`x87_native`).
//!   Only the `double` forms: 32-bit MSVCRT.DLL has no `sqrtf`.
//! - `sscanf`, `swscanf`, `fscanf`, `fwscanf`, `scanf`, `wscanf`: the
//!   pointers after the format are a `va_list` as they lie on the stack;
//!   `%s` in the wide ones is a wide string (the UCRT's legacy option), as
//!   64-bit MSVCRT's (`msvcrt64`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::{
        memory::{ApiOutcome, GuestMemory},
        syscall::Native,
    },
    win32::{ucrt, ApiContext},
};

/// `_CRT_INTERNAL_SCANF_LEGACY_WIDE_SPECIFIERS`.
const SCANF_LEGACY_WIDE: u64 = 2;

/// The maths functions 32-bit MSVCRT.DLL exports that take or give a
/// `double`.
pub(super) fn x87(name: &str) -> bool {
    matches!(
        name,
        "sqrt" | "floor" | "ceil" | "pow" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "atan2" | "exp"
            | "log" | "log10" | "fabs" | "fmod" | "sinh" | "cosh" | "tanh" | "_hypot" | "_copysign" | "_isnan"
            | "_finite" | "_fpclass" | "ldexp" | "frexp" | "modf"
            // (#2328.)
            | "_logb" | "_atof_l" | "_scalb"
            // (#2256.)
            | "_wtof" | "_wtof_l" | "difftime" | "_difftime32" | "_chgsign" | "_nextafter"
    )
}

/// The machine code a 32-bit program's import of MSVCRT's `name` runs
/// as: for the maths functions, what loads the result onto the x87 stack.
pub fn x87_native(dll: &str, name: &str) -> Option<Native> {
    // The floating-point control and status functions: what stores and
    // loads the processor's own (#2385).
    if super::is_msvcrt(dll) && ucrt::fpenv::is(name) {
        return ucrt::fpenv::native_x86(name);
    }
    if !super::is_msvcrt(dll) {
        return None;
    }
    // (What the compiler calls by itself: `_CIpow`, `_ftol`, `_EH_prolog`.)
    if let Some(native) = ucrt::intrinsics::native(name) {
        return Some(native);
    }
    if !x87(name) || crate::win32::msvcrt20::arg_count(name).is_some() {
        return None;
    }
    ucrt::x86::native(name)
}

/// The scanf functions: (fixed arguments, wide, from a stream given
/// first, from standard input).
fn scan(name: &str) -> Option<(usize, bool, bool, bool)> {
    Some(match name {
        "sscanf" => (2, false, false, false),
        "swscanf" => (2, true, false, false),
        "fscanf" => (2, false, true, false),
        "fwscanf" => (2, true, true, false),
        "scanf" => (1, false, false, true),
        "wscanf" => (1, true, false, true),
        _ => return None,
    })
}

/// The exception functions of 32-bit MSVCRT.DLL that MSVCRT20.DLL has
/// not. (`__uncaught_exceptions` is ucrtbase.dll's alone.)
fn exceptions(name: &str) -> bool {
    matches!(name, "__CxxFrameHandler2" | "__CxxFrameHandler3" | "__uncaught_exception" | "_except_handler4_common")
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    if let Some((fixed, ..)) = scan(name) {
        return Some(fixed + super::VARIADIC_SLOTS);
    }
    match name {
        "_filbuf" => Some(1),
        "_flsbuf" => Some(2),
        // C++'s and `__except`'s (#2551, #2585).
        _ if exceptions(name) => crate::win32::cxx::arg_count(name),
        _ => (x87(name) || ucrt::intrinsics::is(name)).then(|| ucrt::x86::arg_count(name)).flatten(),
    }
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    // What the getc and putc macros call when the FILE's `_cnt` (at 4 in
    // a 32-bit program) runs out; OTW's streams keep no buffer in the
    // FILE, so each character goes through (as `msvcrt64`'s).
    if let "_filbuf" | "_flsbuf" = name {
        let file = args[if name == "_filbuf" { 0 } else { 1 }];
        let _ = memory.write_u32(file + 4, 0);
        let outcome = if name == "_filbuf" {
            ucrt::call(ctx, memory, "fgetc", &[file.into()])
        } else {
            ucrt::call(ctx, memory, "fputc", &[args[0].into(), file.into()])
        };
        return outcome.map(|o| ApiOutcome::cdecl(o.wide.unwrap_or(u64::from(o.value)) as u32));
    }
    if exceptions(name) {
        return crate::win32::cxx::call(ctx, memory, name, args);
    }
    let Some((fixed, wide, stream, input)) = scan(name) else {
        return (x87(name) || ucrt::intrinsics::is(name)).then(|| ucrt::x86::call(ctx, memory, name, args)).flatten();
    };
    let rest = args.get(fixed..).unwrap_or(&[]);
    let list = ctx.shared.borrow_mut().heap.alloc(rest.len() as u32 * 4)?;
    let bytes: Vec<u8> = rest.iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = memory.write_bytes(list, &bytes);
    let options = if wide { SCANF_LEGACY_WIDE } else { 0 };
    let outcome = if stream || input {
        let (file, format) = if input {
            (ucrt::call(ctx, memory, "__acrt_iob_func", &[0]).and_then(|o| o.wide).unwrap_or(0), args[0])
        } else {
            (u64::from(args[0]), args[1])
        };
        let function = if wide { "__stdio_common_vfwscanf" } else { "__stdio_common_vfscanf" };
        ucrt::call(ctx, memory, function, &[options, file, format.into(), 0, list.into()])
    } else {
        let function = if wide { "__stdio_common_vswscanf" } else { "__stdio_common_vsscanf" };
        ucrt::call(ctx, memory, function, &[options, args[0].into(), u64::MAX, args[1].into(), 0, list.into()])
    };
    ctx.shared.borrow_mut().heap.free(list);
    outcome.map(|o| ApiOutcome::cdecl(o.wide.unwrap_or(u64::from(o.value)) as u32))
}
