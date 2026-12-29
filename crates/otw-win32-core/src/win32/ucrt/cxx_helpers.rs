//! The C++ exception helpers code compiled for the managed run-time and
//! the run-times' own catch blocks call (#2386):
//! `__DestructExceptionObject`, `__CxxExceptionFilter`,
//! `__CxxRegisterExceptionObject`, `__CxxUnregisterExceptionObject`,
//! `__CxxQueryExceptionSize` and `__CxxDetectRethrow`, as Windows
//! answered `fp2385.c` (testdata/cxx2386-windows-x64.txt and -x86), for
//! programs of both widths.
//!
//! What Windows does (the UCRT and VCRUNTIME140 in both widths, and a
//! 32-bit MSVCRT; a 64-bit MSVCRT exports the first only):
//!
//! - A record is a C++ exception when its code is 0xE06D7363, it has
//!   exactly three parameters (four in a 64-bit program: the image base
//!   its ThrowInfo's offsets are from) and the first is 0x19930520 to
//!   0x19930522.
//! - `__DestructExceptionObject(record, flag)` calls the ThrowInfo's
//!   destructor for such a record, with the object as `this` (ECX in a
//!   32-bit program), also when the object is NULL; nothing for another
//!   record, NULL, or a ThrowInfo that is NULL or has no destructor.
//! - A destructor that raises (#2427, testdata/cxx2427-windows.txt): the
//!   exception goes on to the caller of `__DestructExceptionObject` and
//!   of `__CxxUnregisterExceptionObject(storage, 0)` (which then leaves
//!   the current exception as it was), in the UCRT and VCRUNTIME140 of
//!   both widths and in MSVCRT's `__DestructExceptionObject(record, 0)`.
//!   MSVCRT ends the program with 3 (`terminate()`) for
//!   `__DestructExceptionObject(record, 1)` in both widths and for a
//!   32-bit one's `__CxxUnregisterExceptionObject`.
//! - `__CxxQueryExceptionSize()` is four pointers: the storage
//!   `__CxxRegisterExceptionObject(pointers, storage)` fills with the
//!   object, the storage registered before it (in a 64-bit program only
//!   one above this one, else NULL) and the thread's current exception
//!   and context as they were. It makes the record the current
//!   exception (`__current_exception`), sets `__processing_throw` to 0
//!   and answers 1. For NULL it writes -1 as the saved two and changes
//!   nothing else.
//! - `__CxxUnregisterExceptionObject(storage, rethrow)` puts the saved
//!   two back; before, with `rethrow` 0 it destroys the current C++
//!   exception's object, with 1 it counts `__processing_throw` down.
//!   Nothing for a storage whose saved exception is -1.
//! - `__CxxDetectRethrow(pointers)` is 1, counting `__processing_throw`
//!   up, for a C++ record without ThrowInfo (`throw;`), else 0.
//! - `__CxxExceptionFilter(pointers, type, flags, copy)` is 1 when a
//!   `catch` of `type` with the handler's `flags` takes the exception,
//!   counting `__processing_throw` up and filling `copy` as a catch
//!   variable is filled: the object's address (adjusted to the class
//!   caught) for a reference (flags 8), else the bytes of a simple type
//!   or of a class without a copy constructor, else the copy
//!   constructor's work. A `catch (...)` (no type) takes every C++
//!   exception, and another exception unless flagged 0x40. A rethrow
//!   stands for the thread's current exception: 0 when there is none.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const CXX_EXCEPTION: u32 = 0xE06D_7363;
const MAGIC: core::ops::RangeInclusive<u32> = 0x1993_0520..=0x1993_0522;
/// A handler's adjectives.
const HT_CONST: u32 = 1;
const HT_VOLATILE: u32 = 2;
const HT_REFERENCE: u32 = 8;
const HT_STD_DOTDOT: u32 = 0x40;
/// CatchableType properties.
const CT_SIMPLE: u32 = 1;
const CT_BY_REFERENCE_ONLY: u32 = 2;
const CT_VIRTUAL_BASE: u32 = 4;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "__CxxQueryExceptionSize" => 0,
        "__CxxDetectRethrow" => 1,
        // (`std::exception_ptr` copies the object with it, #2551.)
        "__AdjustPointer" => 2,
        "__DestructExceptionObject" | "__CxxRegisterExceptionObject" | "__CxxUnregisterExceptionObject" => 2,
        "__CxxExceptionFilter" => 4,
        _ => return None,
    })
}

/// What a C++ exception's record carries: the object, its ThrowInfo and
/// the image base the ThrowInfo's offsets are from (0 in a 32-bit
/// program, whose are addresses).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Thrown {
    pub object: u64,
    pub info: u64,
    pub base: u64,
}

fn rd32(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    memory.read_u32_at(at).unwrap_or(0)
}

fn pointer(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    memory.read_ptr_at(at).unwrap_or(0)
}

/// The C++ exception of `record`, if it is one.
pub(crate) fn thrown(memory: &mut dyn GuestMemory, record: u64) -> Option<Thrown> {
    let wide = memory.ptr_size() == 8;
    let (count_at, parameters, size, count) = if wide { (0x18, 0x20, 8, 4) } else { (0x10, 0x14, 4, 3) };
    if record == 0 || rd32(memory, record) != CXX_EXCEPTION || rd32(memory, record + count_at) != count {
        return None;
    }
    if !MAGIC.contains(&rd32(memory, record + parameters)) {
        return None;
    }
    let parameter = |memory: &mut dyn GuestMemory, index: u64| pointer(memory, record + parameters + index * size);
    Some(Thrown { object: parameter(memory, 1), info: parameter(memory, 2), base: if wide { parameter(memory, 3) } else { 0 } })
}

/// A member function of the object's class called: `this` first in a
/// 64-bit program, in ECX in a 32-bit one.
fn member(memory: &mut dyn GuestMemory, function: u64, this: u64, args: &[u64]) {
    if memory.ptr_size() == 8 {
        let all: Vec<u64> = core::iter::once(this).chain(args.iter().copied()).collect();
        memory.call_guest_at(function, &all);
    } else {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        memory.call_guest_ex(function as u32, &narrow, None, Some(this as u32));
    }
}

/// The thrown object dies: its ThrowInfo's destructor, if it has one.
/// Whether the destructor raised an exception that is on its way past
/// this call.
pub(crate) fn destroy(memory: &mut dyn GuestMemory, thrown: &Thrown) -> bool {
    if thrown.info == 0 {
        return false;
    }
    let destructor = rd32(memory, thrown.info + 4);
    if destructor == 0 {
        return false;
    }
    member(memory, thrown.base + u64::from(destructor), thrown.object, &[]);
    memory.resume_pending() || memory.stopping()
}

/// MSVCRT's `terminate()` for a destructor that raised (#2427): the
/// program ends with 3.
fn terminated(name: &str, args: usize) -> Option<ApiOutcome> {
    eprintln!("[msvcrt] {name}: the exception's destructor raised: terminate(), the program ends (3)");
    Some(ApiOutcome { exit_code: Some(3), ..ApiOutcome::wide(0, args) })
}

/// A TypeDescriptor's decorated name (after its two pointers).
fn type_name(memory: &mut dyn GuestMemory, descriptor: u64) -> Vec<u8> {
    let at = descriptor + 2 * u64::from(memory.ptr_size());
    (0..512).map(|i| memory.read_bytes_at(at + i, 1).map_or(0, |b| b[0])).take_while(|&byte| byte != 0).collect()
}

/// The CatchableType a `catch` of `type_` with `flags` takes `thrown` as.
pub(crate) fn matching(memory: &mut dyn GuestMemory, thrown: &Thrown, type_: u64, flags: u32) -> Option<u64> {
    let attributes = rd32(memory, thrown.info);
    let array = rd32(memory, thrown.info + 12);
    if array == 0 {
        return None;
    }
    let array = thrown.base + u64::from(array);
    let wanted = type_name(memory, type_);
    for index in 0..u64::from(rd32(memory, array).min(64)) {
        let catchable = thrown.base + u64::from(rd32(memory, array + 4 + index * 4));
        let descriptor = thrown.base + u64::from(rd32(memory, catchable + 4));
        if descriptor != type_ && type_name(memory, descriptor) != wanted {
            continue;
        }
        if rd32(memory, catchable) & CT_BY_REFERENCE_ONLY != 0 && flags & HT_REFERENCE == 0 {
            continue;
        }
        // A const or volatile object needs a catch that is too.
        if [HT_CONST, HT_VOLATILE].iter().any(|&bit| attributes & bit != 0 && flags & bit == 0) {
            continue;
        }
        return Some(catchable);
    }
    None
}

/// `__AdjustPointer(object, displacement)`: the object's address as one
/// of its base classes, by the PMD (mdisp, pdisp, vdisp) a CatchableType
/// has at 8 (microsoft/STL calls it so, stl/src/excptptr.cpp).
fn adjust(memory: &mut dyn GuestMemory, object: u64, displacement: u64) -> u64 {
    let mdisp = rd32(memory, displacement) as i32;
    let pdisp = rd32(memory, displacement + 4) as i32;
    let vdisp = rd32(memory, displacement + 8) as i32;
    let mut at = object.wrapping_add(mdisp as i64 as u64);
    if pdisp >= 0 {
        let vbtable = pointer(memory, object.wrapping_add(pdisp as u64));
        let offset = rd32(memory, vbtable.wrapping_add(vdisp as i64 as u64)) as i32;
        at = at.wrapping_add(pdisp as u64).wrapping_add(offset as i64 as u64);
    }
    if memory.ptr_size() == 8 { at } else { at & 0xFFFF_FFFF }
}

/// The catch's variable at `copy` filled from the object.
pub(crate) fn fill(memory: &mut dyn GuestMemory, copy: u64, flags: u32, catchable: u64, thrown: &Thrown) {
    if flags & HT_REFERENCE != 0 {
        let at = adjust(memory, thrown.object, catchable + 8);
        let _ = memory.write_ptr_at(copy, at);
        return;
    }
    let properties = rd32(memory, catchable);
    let size = rd32(memory, catchable + 20).min(0x1_0000) as usize;
    if properties & CT_SIMPLE != 0 {
        let bytes = memory.read_bytes_at(thrown.object, size).unwrap_or_default();
        let _ = memory.write_bytes_at(copy, &bytes);
        // (A pointer to a class is caught as one to its base.)
        if size == memory.ptr_size() as usize {
            let value = pointer(memory, copy);
            if value != 0 {
                let at = adjust(memory, value, catchable + 8);
                let _ = memory.write_ptr_at(copy, at);
            }
        }
        return;
    }
    let source = adjust(memory, thrown.object, catchable + 8);
    let constructor = rd32(memory, catchable + 24);
    if constructor == 0 {
        let bytes = memory.read_bytes_at(source, size).unwrap_or_default();
        let _ = memory.write_bytes_at(copy, &bytes);
    } else if properties & CT_VIRTUAL_BASE != 0 {
        member(memory, thrown.base + u64::from(constructor), copy, &[source, 1]);
    } else {
        member(memory, thrown.base + u64::from(constructor), copy, &[source]);
    }
}

/// One of the thread's words a program reads through
/// `__current_exception`, `__current_exception_context` and
/// `__processing_throw` (`begin`), or the storage registered last.
fn word(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> u64 {
    let key = format!("{name}:{}", memory.current_thread());
    u64::from(static_block(ctx, memory, &key, 8))
}

/// The thread's current exception and its context (`__current_exception`,
/// what `std::current_exception` reads) set to these: the two before.
/// The frame handlers do it round a catch block (#2551).
pub(crate) fn exchange_current_exception(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u64, context: u64) -> (u64, u64) {
    let mut exchange = |name: &str, new: u64| {
        let at = word(ctx, memory, name);
        let before = pointer(memory, at);
        let _ = memory.write_ptr_at(at, new);
        before
    };
    (exchange("__current_exception", record), exchange("__current_exception_context", context))
}

/// `__processing_throw`: the exceptions a catch was found for and whose
/// catch block has not begun.
pub(crate) fn processing(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> i32 {
    let at = word(ctx, memory, "__processing_throw");
    rd32(memory, at) as i32
}

/// `__processing_throw` counted up or down.
pub(crate) fn count(ctx: &ApiContext, memory: &mut dyn GuestMemory, by: i32) {
    let at = word(ctx, memory, "__processing_throw");
    let now = rd32(memory, at) as i32;
    let _ = memory.write_u32_at(at, now.wrapping_add(by) as u32);
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let args = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let size = u64::from(memory.ptr_size());
    let none = if size == 8 { u64::MAX } else { 0xFFFF_FFFF };
    let value: u64 = match name {
        "__CxxQueryExceptionSize" => 4 * size,
        "__AdjustPointer" => adjust(memory, arg(0), arg(1)),
        "__DestructExceptionObject" => {
            if let Some(thrown) = thrown(memory, arg(0)) {
                // (MSVCRT with its second argument set ends the program
                // when the destructor raises; otherwise the exception
                // goes on to the caller.)
                if destroy(memory, &thrown) && arg(1) as u32 != 0 && invalid::is_msvcrt(ctx, memory) {
                    return terminated(name, args);
                }
            }
            0
        }
        "__CxxDetectRethrow" => {
            let record = if arg(0) == 0 { 0 } else { pointer(memory, arg(0)) };
            match thrown(memory, record) {
                Some(thrown) if thrown.info == 0 => {
                    count(ctx, memory, 1);
                    1
                }
                _ => 0,
            }
        }
        "__CxxExceptionFilter" => {
            let (type_, flags, copy) = (arg(1), arg(2) as u32, arg(3));
            let record = if arg(0) == 0 { 0 } else { pointer(memory, arg(0)) };
            let ellipsis = type_ == 0 || type_name(memory, type_).is_empty();
            let taken = match thrown(memory, record) {
                _ if record == 0 => false,
                None => ellipsis && flags & HT_STD_DOTDOT == 0,
                Some(first) => {
                    // A rethrow is of the exception being handled.
                    let thrown = if first.info != 0 {
                        Some(first)
                    } else {
                        let current = word(ctx, memory, "__current_exception");
                        let current = pointer(memory, current);
                        thrown(memory, current).filter(|t| t.info != 0)
                    };
                    match thrown {
                        None => false,
                        Some(_) if ellipsis => true,
                        Some(thrown) => match matching(memory, &thrown, type_, flags) {
                            Some(catchable) => {
                                if copy != 0 {
                                    fill(memory, copy, flags, catchable, &thrown);
                                }
                                true
                            }
                            None => false,
                        },
                    }
                }
            };
            if taken {
                count(ctx, memory, 1);
            }
            u64::from(taken)
        }
        "__CxxRegisterExceptionObject" => {
            let (pointers, storage) = (arg(0), arg(1));
            if pointers == 0 {
                let _ = memory.write_ptr_at(storage + 2 * size, none);
                let _ = memory.write_ptr_at(storage + 3 * size, none);
            } else {
                let (record, context) = (pointer(memory, pointers), pointer(memory, pointers + size));
                let object = thrown(memory, record).map_or(0, |t| t.object);
                let (current, current_context, last, processing) = (
                    word(ctx, memory, "__current_exception"),
                    word(ctx, memory, "__current_exception_context"),
                    word(ctx, memory, "registered exception object"),
                    word(ctx, memory, "__processing_throw"),
                );
                let before = pointer(memory, last);
                // (A 64-bit program's are a chain down the stack.)
                let next = if size == 8 && before <= storage { 0 } else { before };
                let saved = [object, next, pointer(memory, current), pointer(memory, current_context)];
                for (index, value) in saved.into_iter().enumerate() {
                    let _ = memory.write_ptr_at(storage + index as u64 * size, value);
                }
                let _ = memory.write_ptr_at(current, record);
                let _ = memory.write_ptr_at(current_context, context);
                let _ = memory.write_ptr_at(last, storage);
                let _ = memory.write_u32_at(processing, 0);
            }
            1
        }
        "__CxxUnregisterExceptionObject" => {
            let (storage, rethrow) = (arg(0), arg(1) as u32);
            let saved = pointer(memory, storage + 2 * size);
            if storage != 0 && saved != none {
                let (current, current_context, last) = (
                    word(ctx, memory, "__current_exception"),
                    word(ctx, memory, "__current_exception_context"),
                    word(ctx, memory, "registered exception object"),
                );
                if rethrow != 0 {
                    count(ctx, memory, -1);
                } else {
                    let record = pointer(memory, current);
                    if let Some(thrown) = thrown(memory, record) {
                        // (A destructor that raises: a 32-bit MSVCRT
                        // ends the program; in the others the exception
                        // goes on to the caller and the saved two are
                        // not put back.)
                        if destroy(memory, &thrown) {
                            if invalid::is_msvcrt(ctx, memory) {
                                return terminated(name, args);
                            }
                            return Some(ApiOutcome::wide(0, args));
                        }
                    }
                }
                if pointer(memory, last) == storage {
                    let next = pointer(memory, storage + size);
                    let _ = memory.write_ptr_at(last, next);
                }
                let context = pointer(memory, storage + 3 * size);
                let _ = memory.write_ptr_at(current, saved);
                let _ = memory.write_ptr_at(current_context, context);
            }
            0
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(value, args))
}
