//! The Universal C Runtime for 32-bit programs (#153): the same functions
//! as for 64-bit ones (`ucrt::call`), reached through the 32-bit calling
//! convention.
//!
//! Every function is `cdecl`: its arguments on the stack, one 4-byte slot
//! each, except a `double` or a 64-bit integer, which take two; the caller
//! removes them. A 64-bit integer comes back in EDX:EAX, a `float` or
//! `double` on the x87 stack (ST0). The 64-bit code reads its arguments by
//! position (the x64 convention: argument `i` in the `i`th integer
//! register, or the `i`th XMM register if it is floating-point), so a
//! 32-bit call is laid out that way first: two slots joined into one
//! 64-bit argument, a floating-point argument given as XMM register `i`
//! (`Fp`, a view of the process's memory with those registers), and a
//! floating-point result taken from XMM0 and handed back in EDX:EAX, from
//! where a few instructions of machine code bound to the import (`native`)
//! load it onto the x87 stack.
//!
//! MSVC's `_libm_sse2_*_precise` maths helpers are the exception: their
//! arguments and result are in XMM registers in 32-bit code too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::{memory::{FullRegisters, Registers, ThreadRun}, syscall::Native},
    win32::{ApiContext, ApiOutcome, GuestMemory},
};

/// An argument as a 32-bit caller passes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Param {
    /// A 32-bit integer or pointer: one slot.
    Int,
    /// A 64-bit integer (`__int64`, `long long`, `__time64_t`): two slots.
    Int64,
    /// A `double` (or `long double`, the same in MSVC): two slots.
    Double,
    /// A `float`: one slot.
    Float,
}

/// Where a function's result goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Returns {
    /// EAX (and EDX for a 64-bit one).
    Int,
    /// A `double` on the x87 stack.
    Double,
    /// A `float` on the x87 stack.
    Float,
}

/// The maths functions whose arguments are `float`s.
fn float_math(name: &str) -> bool {
    (name.ends_with('f') && name != "erf") || matches!(name, "_fdclass" | "_fdsign")
}

/// The maths functions that give an integer (a class, a sign, or a
/// rounded value).
fn integer_math(name: &str) -> bool {
    matches!(
        name,
        "lrint" | "lrintf" | "llrint" | "llrintf" | "lround" | "lroundf" | "llround" | "llroundf" | "llroundl"
            | "ilogb" | "ilogbf" | "_dclass" | "_fdclass" | "_ldclass" | "_dsign" | "_fdsign" | "_ldsign"
            | "_isnan" | "_isnanf" | "_finite" | "_fpclass"
    )
}

/// The arguments of the functions that take any but 32-bit integers and
/// pointers (`i` an integer or pointer, `q` a 64-bit integer, `d` a
/// double, `f` a float), and their result.
fn signature(name: &str) -> Option<(&'static str, Returns)> {
    use Returns::{Double, Float, Int};
    let name = super::alias(name);
    if let Some(signature) = super::maths_more::signature_x86(name) {
        return Some(signature);
    }
    if let Some(count) = super::math_args(name) {
        let params = match (float_math(name), count) {
            (false, 1) => "d",
            (false, 2) => "dd",
            (false, _) => "ddd",
            (true, 1) => "f",
            (true, 2) => "ff",
            (true, _) => "fff",
        };
        let result = if integer_math(name) {
            Int
        } else if float_math(name) {
            Float
        } else {
            Double
        };
        return Some((params, result));
    }
    // C99's complex numbers (#2399).
    if let Some(signature) = super::complex::signature_x86(name) {
        return Some(signature);
    }
    Some(match name {
        "ldexp" | "scalbn" | "frexp" | "modf" | "_scalb" => ("di", Double),
        "scalbnf" | "modff" => ("fi", Float),
        "strtod" | "wcstod" => ("ii", Double),
        "strtof" | "wcstof" => ("ii", Float),
        "_strtod_l" | "_wcstod_l" => ("iii", Double),
        "_strtof_l" | "_wcstof_l" => ("iii", Float),
        "atof" | "nan" => ("i", Double),
        // (#2328.)
        "_atof_l" => ("ii", Double),
        "_logb" | "logb" => ("d", Double),
        "nanf" => ("i", Float),
        "_difftime64" => ("qq", Double),
        "_fseeki64" | "_lseeki64" => ("iqi", Int),
        // (value, digits, &decimal, &sign), #2256.
        "_ecvt" | "_fcvt" => ("diii", Int),
        "_chsize_s" => ("iq", Int),
        "_i64toa" | "_ui64toa" => ("qii", Int),
        "_i64tow_s" | "_ui64tow_s" | "_i64toa_s" | "_ui64toa_s" => ("qiii", Int),
        // (#2480.)
        "_wtof" => ("i", Double),
        // (#2256, #2257.)
        "_abs64" | "imaxabs" | "_byteswap_uint64" => ("q", Int),
        "_rotl64" | "_rotr64" => ("qi", Int),
        "_i64tow" | "_ui64tow" => ("qii", Int),
        "difftime" | "_difftime32" | "_wtof_l" | "strtold" | "wcstold" => ("ii", Double),
        "_strtold_l" | "_wcstold_l" => ("iii", Double),
        "_ecvt_s" | "_fcvt_s" => ("iidiii", Int),
        "_gcvt" => ("dii", Int),
        "_gcvt_s" => ("iidi", Int),
        "__stdio_common_vfprintf_p" | "__stdio_common_vfwprintf_p" => ("qiiii", Int),
        "__conio_common_vcprintf" | "__conio_common_vcprintf_s" | "__conio_common_vcprintf_p" | "__conio_common_vcwprintf"
        | "__conio_common_vcwprintf_s" | "__conio_common_vcwprintf_p" => ("qiii", Int),
        "_fseeki64_nolock" => ("iqi", Int),
        "llabs" => ("q", Int),
        "lldiv" | "imaxdiv" => ("iqq", Int),
        // The options (`_CRT_INTERNAL_*`, an unsigned __int64) first.
        "__stdio_common_vfprintf" | "__stdio_common_vfwprintf" | "__stdio_common_vfprintf_s"
        | "__stdio_common_vfwprintf_s" | "__stdio_common_vfscanf" | "__stdio_common_vfwscanf" => ("qiiii", Int),
        "__stdio_common_vsprintf" | "__stdio_common_vswprintf" | "__stdio_common_vsprintf_s"
        | "__stdio_common_vswprintf_s" | "__stdio_common_vsscanf" | "__stdio_common_vswscanf"
        | "__stdio_common_vsprintf_p" | "__stdio_common_vswprintf_p" => ("qiiiii", Int),
        "__stdio_common_vsnprintf_s" | "__stdio_common_vsnwprintf_s" => ("qiiiiii", Int),
        _ => return None,
    })
}

fn param(code: u8) -> Param {
    match code {
        b'q' => Param::Int64,
        b'd' => Param::Double,
        b'f' => Param::Float,
        _ => Param::Int,
    }
}

fn slots(param: Param) -> usize {
    match param {
        Param::Int64 | Param::Double => 2,
        Param::Int | Param::Float => 1,
    }
}

/// The function `_libm_sse2_<name>_precise` stands for (MSVC's maths
/// helpers for SSE2 code: arguments and result in XMM registers).
fn sse2_helper(name: &str) -> Option<&str> {
    if let Some(base) = super::intrinsics::sse2(name) {
        return Some(base);
    }
    let base = name.strip_prefix("_libm_sse2_")?.strip_suffix("_precise")?;
    matches!(base, "acos" | "asin" | "atan" | "cos" | "exp" | "log" | "log10" | "pow" | "sin" | "sqrt" | "tan")
        .then_some(base)
}

/// How many stack slots a 32-bit caller's arguments to `name` take; `None`
/// if OTW lacks the function.
pub fn arg_count(name: &str) -> Option<usize> {
    let name = name.strip_prefix("_o_").unwrap_or(name);
    if sse2_helper(name).is_some() {
        return Some(0);
    }
    // (`_CIpow`, `_ftol`, `_local_unwind2`..., #2256; the exception
    // handlers, #2585.)
    if let Some(count) = super::intrinsics::arg_count(name).or_else(|| super::cxx_eh::arg_count32(name)) {
        return Some(count);
    }
    let count = super::arg_count(name)?;
    Some(match signature(name) {
        Some((params, _)) => params.bytes().map(|code| slots(param(code))).sum(),
        None => count,
    })
}

/// Where `name`'s result goes in a 32-bit process.
pub fn result(name: &str) -> Returns {
    let name = name.strip_prefix("_o_").unwrap_or(name);
    signature(name).map_or(Returns::Int, |(_, result)| result)
}

/// The 32-bit caller's stack slots as the 64-bit code takes its arguments:
/// one per argument (two slots joined for a 64-bit one), and the
/// floating-point ones as the XMM registers of their positions.
fn lay_out(params: &str, slots: &[u32]) -> (Vec<u64>, [u64; 4]) {
    let mut args = Vec::with_capacity(params.len());
    let mut xmm = [0u64; 4];
    let mut at = 0;
    let slot = |i: usize| u64::from(slots.get(i).copied().unwrap_or(0));
    for (index, code) in params.bytes().enumerate() {
        let p = param(code);
        let value = match p {
            Param::Int => slot(at),
            Param::Int64 | Param::Double => slot(at) | slot(at + 1) << 32,
            Param::Float => slot(at),
        };
        match p {
            Param::Int | Param::Int64 => args.push(value),
            Param::Double | Param::Float => {
                if let Some(register) = xmm.get_mut(index) {
                    *register = value;
                }
                args.push(0);
            }
        }
        at += self::slots(p);
    }
    (args, xmm)
}

/// The process's memory with the XMM registers a 32-bit call's
/// floating-point arguments were laid out in, and XMM0 the result.
struct Fp<'a> {
    memory: &'a mut dyn GuestMemory,
    xmm: [u64; 4],
    result: Option<u64>,
}

impl GuestMemory for Fp<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn read_u32(&mut self, va: u32) -> Option<u32> {
        self.memory.read_u32(va)
    }
    fn read_u64(&mut self, va: u32) -> Option<u64> {
        self.memory.read_u64(va)
    }
    fn write_u64(&mut self, va: u32, value: u64) -> Option<()> {
        self.memory.write_u64(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.memory.current_thread()
    }
    fn current_tib(&self) -> u32 {
        self.memory.current_tib()
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.xmm.get(index).copied().unwrap_or(0)
    }
    fn set_xmm0(&mut self, bits: u64) {
        self.result = Some(bits);
    }
    // (The invalid-parameter handler is the program's code, #2424.)
    fn call_guest_ex(&mut self, func: u32, args: &[u32], ebp: Option<u32>, ecx: Option<u32>) -> Option<u32> {
        self.memory.call_guest_ex(func, args, ebp, ecx)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.memory.call_guest_at(func, args)
    }
    // (Whether that code raised an exception that goes past the call,
    // #2427.)
    fn resume_pending(&self) -> bool {
        self.memory.resume_pending()
    }
    fn stopping(&self) -> bool {
        self.memory.stopping()
    }
    // (What a call that waits, for a stream's lock or for the console,
    // asks of its runner, #2633: `scanf` is among these functions, and
    // without them it waited on the CPU, where nothing else could run.)
    fn compare_exchange_u32(&mut self, va: u32, current: u32, new: u32) -> Option<Result<u32, u32>> {
        self.memory.compare_exchange_u32(va, current, new)
    }
    fn update_u32(&mut self, va: u32, change: &mut dyn FnMut(u32) -> u32) -> Option<u32> {
        self.memory.update_u32(va, change)
    }
    fn is_worker(&self) -> bool {
        self.memory.is_worker()
    }
    fn sync_memory(&mut self) {
        self.memory.sync_memory();
    }
    fn others_running(&self) -> bool {
        self.memory.others_running()
    }
    fn waiting_threads(&self) -> Vec<u32> {
        self.memory.waiting_threads()
    }
    fn threads_beneath(&self) -> Vec<u32> {
        self.memory.threads_beneath()
    }
    fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
        self.memory.run_thread(id)
    }
    fn suspend_thread(&mut self) -> bool {
        self.memory.suspend_thread()
    }
    fn park_thread(&mut self) -> bool {
        self.memory.park_thread()
    }
    fn end_thread(&mut self, code: u32) -> bool {
        self.memory.end_thread(code)
    }
    fn end_process(&mut self, code: u32) -> bool {
        self.memory.end_process(code)
    }
    fn terminate_thread(&mut self, id: u32) -> bool {
        self.memory.terminate_thread(id)
    }
    fn registers(&mut self) -> Option<Registers> {
        self.memory.registers()
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        self.memory.full_registers()
    }
    fn thread_registers(&mut self, id: u32) -> Option<FullRegisters> {
        self.memory.thread_registers(id)
    }
    fn thread_teb(&self, id: u32) -> Option<u64> {
        self.memory.thread_teb(id)
    }
    fn kick_thread(&mut self, id: u32) {
        self.memory.kick_thread(id);
    }
    fn park_in_call(&mut self) {
        self.memory.park_in_call();
    }
    fn callback_levels(&self) -> Vec<u64> {
        self.memory.callback_levels()
    }
    fn can_yield(&self) -> bool {
        self.memory.can_yield()
    }
    fn yield_now(&mut self) -> bool {
        self.memory.yield_now()
    }
    fn pump(&mut self, block: bool) {
        self.memory.pump(block);
    }
    fn has_host(&self) -> bool {
        self.memory.has_host()
    }
    fn parks_for_messages(&self) -> bool {
        self.memory.parks_for_messages()
    }
}

/// Call a Universal C Runtime function from 32-bit code: `slots` are the
/// caller's stack slots.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, slots: &[u32]) -> Option<ApiOutcome> {
    if !super::invalid::is_msvcrt(ctx, memory) && super::inherit::block_ends_start_up(ctx) {
        arg_count(name)?;
        if let Some(code) = super::inherit::start_up(ctx) {
            return Some(ApiOutcome { exit_code: Some(code), ..ApiOutcome::cdecl(0) });
        }
    }
    let name = name.strip_prefix("_o_").unwrap_or(name);
    if let Some(base) = sse2_helper(name) {
        // XMM0 (and XMM1) in, XMM0 out: the 64-bit code's own convention.
        let outcome = super::call(ctx, memory, base, &[])?;
        return Some(ApiOutcome { arg_count: 0, ..outcome });
    }
    // What the compiler calls by itself (#2256): `_CIpow` with its
    // arguments put where `pow` has them.
    if let Some((base, _)) = super::intrinsics::maths(name) {
        return call(ctx, memory, base, slots);
    }
    if let Some(outcome) = super::intrinsics::call(ctx, memory, name, slots) {
        return Some(outcome);
    }
    if let Some(outcome) = super::cxx_eh::call32(ctx, memory, name, slots) {
        return Some(outcome);
    }
    // A complex number is two stack arguments here (#2399).
    if let Some(outcome) = super::complex::call_x86(memory, name, slots) {
        return Some(outcome);
    }
    let outcome = match signature(name) {
        None => {
            let wide: Vec<u64> = slots.iter().map(|&slot| u64::from(slot)).collect();
            super::call(ctx, memory, name, &wide)?
        }
        Some((params, result)) => {
            let (args, xmm) = lay_out(params, slots);
            let mut fp = Fp { memory, xmm, result: None };
            let outcome = super::call(ctx, &mut fp, name, &args)?;
            match (result, fp.result) {
                (Returns::Int, _) | (_, None) => outcome,
                // For the machine code to put on the x87 stack (`native`).
                (Returns::Double, Some(bits)) => ApiOutcome::wide(bits, 0),
                (Returns::Float, Some(bits)) => ApiOutcome::wide(bits & 0xFFFF_FFFF, 0),
            }
        }
    };
    // cdecl: the caller removes the arguments.
    super::invalid::ended(ctx, name, Some(ApiOutcome { arg_count: 0, ..outcome }))
}

/// The machine code a 32-bit import of a function with a floating-point
/// result is bound to: it calls the function (its system call, the jump at
/// the end) with a copy of the caller's first six stack slots (more than
/// any such function takes; what lies beyond the arguments is the caller's
/// frame, read and not used), and loads the result the call left in
/// EDX:EAX onto the x87 stack, where a 32-bit caller expects it.
const RESULT_DOUBLE: &[u8] = &[
    0xFF, 0x74, 0x24, 0x18, // push dword [esp+0x18]   (six times: slots 6..1)
    0xFF, 0x74, 0x24, 0x18,
    0xFF, 0x74, 0x24, 0x18,
    0xFF, 0x74, 0x24, 0x18,
    0xFF, 0x74, 0x24, 0x18,
    0xFF, 0x74, 0x24, 0x18,
    0xE8, 0x0C, 0x00, 0x00, 0x00, // call the system call (the jmp below)
    0x83, 0xC4, 0x18, // add esp, 0x18
    0x52, // push edx
    0x50, // push eax
    0xDD, 0x04, 0x24, // fld qword [esp]
    0x83, 0xC4, 0x08, // add esp, 8
    0xC3, // ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // jmp the import's system call
];

/// [`RESULT_DOUBLE`] for a `float` in EAX.
const RESULT_FLOAT: &[u8] = &[
    0xFF, 0x74, 0x24, 0x18, // push dword [esp+0x18]   (six times)
    0xFF, 0x74, 0x24, 0x18,
    0xFF, 0x74, 0x24, 0x18,
    0xFF, 0x74, 0x24, 0x18,
    0xFF, 0x74, 0x24, 0x18,
    0xFF, 0x74, 0x24, 0x18,
    0xE8, 0x09, 0x00, 0x00, 0x00, // call the system call (the jmp below)
    0x83, 0xC4, 0x18, // add esp, 0x18
    0x50, // push eax
    0xD9, 0x04, 0x24, // fld dword [esp]
    0x58, // pop eax
    0xC3, // ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // jmp the import's system call
];

/// The machine code a 32-bit program's import of `name` runs as, if any.
pub fn native(name: &str) -> Option<Native> {
    // The floating-point control and status functions (#2385).
    let name = name.strip_prefix("_o_").unwrap_or(name);
    if let Some(native) = super::fpenv::native_x86(name).or_else(|| super::intrinsics::native(name)) {
        return Some(native);
    }
    let code = match result(name) {
        Returns::Double => RESULT_DOUBLE,
        Returns::Float => RESULT_FLOAT,
        Returns::Int => return None,
    };
    arg_count(name)?;
    Some(Native { code, slow: true })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 32-bit process's memory, made as it is written.
    #[derive(Default)]
    struct Sparse(std::collections::BTreeMap<u32, u8>);
    impl Sparse {
        fn new() -> Self {
            Self::default()
        }
    }
    impl GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            4
        }
    }

    #[test]
    fn doubles_and_64_bit_integers_take_two_stack_slots() {
        assert_eq!(arg_count("pow"), Some(4));
        assert_eq!(arg_count("sqrt"), Some(2));
        assert_eq!(arg_count("sqrtf"), Some(1));
        assert_eq!(arg_count("powf"), Some(2));
        assert_eq!(arg_count("fma"), Some(6));
        assert_eq!(arg_count("ldexp"), Some(3));
        assert_eq!(arg_count("_fseeki64"), Some(4));
        assert_eq!(arg_count("_i64toa"), Some(4));
        assert_eq!(arg_count("lldiv"), Some(5));
        assert_eq!(arg_count("__stdio_common_vsprintf"), Some(7));
        assert_eq!(arg_count("__stdio_common_vfprintf"), Some(6));
        assert_eq!(arg_count("_difftime64"), Some(4));
        // Integers and pointers only: as many as for a 64-bit caller.
        assert_eq!(arg_count("strlen"), Some(1));
        assert_eq!(arg_count("_initterm"), Some(2));
        assert_eq!(arg_count("_o_malloc"), Some(1));
        assert_eq!(arg_count("_libm_sse2_pow_precise"), Some(0));
        assert_eq!(arg_count("no_such_function"), None);
    }

    #[test]
    fn floating_point_results_go_to_the_x87_stack() {
        assert_eq!(result("pow"), Returns::Double);
        assert_eq!(result("erf"), Returns::Double);
        assert_eq!(result("erff"), Returns::Float);
        assert_eq!(result("sqrtf"), Returns::Float);
        assert_eq!(result("strtod"), Returns::Double);
        assert_eq!(result("wcstof"), Returns::Float);
        assert_eq!(result("lround"), Returns::Int);
        assert_eq!(result("_fdclass"), Returns::Int);
        assert_eq!(result("_isnan"), Returns::Int);
        assert_eq!(result("strlen"), Returns::Int);
        // The XMM helpers give theirs in XMM0.
        assert_eq!(result("_libm_sse2_pow_precise"), Returns::Int);
        assert!(native("pow").is_some_and(|n| n.slow && n.code == RESULT_DOUBLE));
        assert!(native("sqrtf").is_some_and(|n| n.code == RESULT_FLOAT));
        assert!(native("strlen").is_none());
        assert!(native("no_such_function").is_none());
    }

    #[test]
    fn the_result_code_calls_the_system_call_with_the_slots_and_loads_st0() {
        for (code, after_call) in [(RESULT_DOUBLE, 12usize), (RESULT_FLOAT, 9)] {
            // Six pushes of [esp+0x18]: the caller's six slots, in order.
            for push in 0..6 {
                assert_eq!(&code[push * 4..push * 4 + 4], &[0xFF, 0x74, 0x24, 0x18]);
            }
            // The call lands on the closing jmp (placed's rel32 at the end).
            assert_eq!(code[24], 0xE8);
            let rel = i32::from_le_bytes(code[25..29].try_into().unwrap()) as usize;
            assert_eq!(rel, after_call);
            assert_eq!(29 + rel, code.len() - 5);
            assert_eq!(code[code.len() - 5], 0xE9);
            // The copies are removed after the call.
            assert_eq!(&code[29..32], &[0x83, 0xC4, 0x18]);
            assert_eq!(code[code.len() - 6], 0xC3);
        }
        // `placed` fills in the jump to the import's own system call.
        let native = native("pow").unwrap();
        let placed = crate::kernel::syscall::placed(native, 0x1000, 0x2000);
        let end = 0x1000 + placed.len() as u32;
        assert_eq!(u32::from_le_bytes(placed[placed.len() - 4..].try_into().unwrap()), 0x2000u32.wrapping_sub(end));
    }

    #[test]
    fn stack_slots_are_laid_out_as_the_64_bit_code_reads_its_arguments() {
        // ldexp(3.0, 4): the double in slots 0-1 as XMM0, the int second.
        let three = 3.0f64.to_bits();
        let (args, xmm) = lay_out("di", &[three as u32, (three >> 32) as u32, 4]);
        assert_eq!(args, [0, 4]);
        assert_eq!(xmm[0], three);
        // _fseeki64(file, -2, SEEK_END): the offset from two slots.
        let (args, _) = lay_out("iqi", &[0x500, 0xFFFF_FFFE, 0xFFFF_FFFF, 2]);
        assert_eq!(args, [0x500, (-2i64) as u64, 2]);
        // powf(2, 3): floats one slot each, XMM0 and XMM1.
        let (_, xmm) = lay_out("ff", &[2.0f32.to_bits(), 3.0f32.to_bits()]);
        assert_eq!(xmm[..2], [u64::from(2.0f32.to_bits()), u64::from(3.0f32.to_bits())]);
    }

    fn double_slots(v: f64) -> [u32; 2] {
        let bits = v.to_bits();
        [bits as u32, (bits >> 32) as u32]
    }

    #[test]
    fn maths_take_their_arguments_from_the_stack_and_give_edx_eax() {
        let ctx = ApiContext::default();
        let mut m = Sparse::new();
        let [a, b] = double_slots(2.0);
        let [c, d] = double_slots(10.0);
        let outcome = call(&ctx, &mut m, "pow", &[a, b, c, d]).unwrap();
        assert_eq!(outcome.arg_count, 0, "cdecl");
        assert_eq!(outcome.wide.map(f64::from_bits), Some(1024.0));
        let outcome = call(&ctx, &mut m, "sqrtf", &[0.25f32.to_bits()]).unwrap();
        assert_eq!(outcome.value, 0.5f32.to_bits());
        let [a, b] = double_slots(2.5);
        let outcome = call(&ctx, &mut m, "lround", &[a, b]).unwrap();
        assert_eq!(outcome.value, 3);
        // ldexp(3.0, 2) and frexp(6.0, &exp).
        let [a, b] = double_slots(3.0);
        assert_eq!(call(&ctx, &mut m, "ldexp", &[a, b, 2]).unwrap().wide.map(f64::from_bits), Some(12.0));
        let [a, b] = double_slots(6.0);
        assert_eq!(call(&ctx, &mut m, "frexp", &[a, b, 0x200]).unwrap().wide.map(f64::from_bits), Some(0.75));
        assert_eq!(m.read_u32(0x200), Some(3));
    }

    #[test]
    fn strtod_gives_its_double_in_edx_eax() {
        let ctx = ApiContext::default();
        let mut m = Sparse::new();
        m.write_bytes(0x100, b"2.5e1x\0");
        let outcome = call(&ctx, &mut m, "strtod", &[0x100, 0x200]).unwrap();
        assert_eq!(outcome.wide.map(f64::from_bits), Some(25.0));
        assert_eq!(m.read_u32(0x200), Some(0x105));
    }

    #[test]
    fn setmaxstdio_reaches_32_bit_callers() {
        // Thunderbird imports it (#1885); Windows' 32-bit UCRT answers as
        // its 64-bit one (tbird1885.c).
        let ctx = ApiContext::default();
        let mut m = Sparse::new();
        assert_eq!(arg_count("_setmaxstdio"), Some(1));
        assert_eq!(call(&ctx, &mut m, "_getmaxstdio", &[]).unwrap().value, 512);
        assert_eq!(call(&ctx, &mut m, "_setmaxstdio", &[2048]).unwrap().value, 2048);
        assert_eq!(call(&ctx, &mut m, "_setmaxstdio", &[u32::MAX]).unwrap().value, u32::MAX, "-1: EINVAL");
        assert_eq!(call(&ctx, &mut m, "_setmaxstdio", &[8193]).unwrap().value, u32::MAX);
        assert_eq!(call(&ctx, &mut m, "_getmaxstdio", &[]).unwrap().value, 2048);
    }

    #[test]
    fn sixty_four_bit_integers_come_from_two_slots_and_go_back_in_edx_eax() {
        let ctx = ApiContext::default();
        let mut m = Sparse::new();
        // _i64toa(-1234567890123, buffer, 10).
        let value = (-1234567890123i64) as u64;
        call(&ctx, &mut m, "_i64toa", &[value as u32, (value >> 32) as u32, 0x300, 10]).unwrap();
        assert_eq!(crate::win32::read_cstr(&mut m, 0x300), b"-1234567890123");
        // llabs(-5000000000): EDX:EAX.
        let value = (-5_000_000_000i64) as u64;
        let outcome = call(&ctx, &mut m, "llabs", &[value as u32, (value >> 32) as u32]).unwrap();
        assert_eq!(outcome.wide, Some(5_000_000_000));
        assert_eq!(outcome.value, 5_000_000_000u64 as u32);
        // _strtoi64 (strtoll's other name): EDX:EAX.
        m.write_bytes(0x500, b"-9876543210\0");
        let outcome = call(&ctx, &mut m, "_strtoi64", &[0x500, 0, 10]).unwrap();
        assert_eq!(outcome.wide, Some((-9_876_543_210i64) as u64));
        assert_eq!(arg_count("_wcstoi64"), Some(3));
        // lldiv(&result, 10000000007, 10).
        let n = 10_000_000_007u64;
        call(&ctx, &mut m, "lldiv", &[0x400, n as u32, (n >> 32) as u32, 10, 0]).unwrap();
        assert_eq!(m.read_u64(0x400), Some(1_000_000_000));
        assert_eq!(m.read_u64(0x408), Some(7));
    }

    #[test]
    fn printf_takes_its_options_in_two_slots_and_a_32_bit_va_list() {
        let ctx = ApiContext::default();
        let mut m = Sparse::new();
        m.write_bytes(0x100, b"%d %.2f %lld\0");
        // The va_list: 7, 1.5 (two slots), -3 as a long long (two slots).
        let half = 1.5f64.to_bits();
        let list = [7u32, half as u32, (half >> 32) as u32, (-3i64) as u32, u32::MAX];
        for (i, value) in list.iter().enumerate() {
            m.write_u32(0x200 + 4 * i as u32, *value);
        }
        // (options lo, hi, buffer, size, format, locale, va_list)
        let outcome = call(&ctx, &mut m, "__stdio_common_vsprintf", &[0, 0, 0x300, 64, 0x100, 0, 0x200]).unwrap();
        assert_eq!(crate::win32::read_cstr(&mut m, 0x300), b"7 1.50 -3");
        assert_eq!(outcome.value, 9);
    }

    #[test]
    fn sse2_helpers_keep_to_xmm_registers() {
        struct Xmm {
            inner: Sparse,
            xmm: [u64; 2],
        }
        impl GuestMemory for Xmm {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.inner.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.inner.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.inner.write_u32(va, value)
            }
            fn ptr_size(&self) -> u32 {
                4
            }
            fn xmm(&mut self, index: usize) -> u64 {
                self.xmm[index.min(1)]
            }
            fn set_xmm0(&mut self, bits: u64) {
                self.xmm[0] = bits;
            }
        }
        let ctx = ApiContext::default();
        let mut m = Xmm { inner: Sparse::new(), xmm: [2.0f64.to_bits(), 8.0f64.to_bits()] };
        let outcome = call(&ctx, &mut m, "_libm_sse2_pow_precise", &[]).unwrap();
        assert_eq!(outcome.arg_count, 0);
        assert_eq!(f64::from_bits(m.xmm[0]), 256.0);
        m.xmm[0] = 81.0f64.to_bits();
        call(&ctx, &mut m, "_libm_sse2_sqrt_precise", &[]).unwrap();
        assert_eq!(f64::from_bits(m.xmm[0]), 9.0);
    }
}
