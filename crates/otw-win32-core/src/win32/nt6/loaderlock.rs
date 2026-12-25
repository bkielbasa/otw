//! NTDLL's LdrLockLoaderLock and LdrUnlockLoaderLock (#2197: VS Code's
//! Code.exe imports them; Chromium holds the loader lock while it walks
//! the modules loaded).
//!
//! As measured on Windows (`scripts/windows-oracle/vsc2197.c`, section
//! `ldr`, Server 2025 and 2022, x86 and x64; `testdata/vsc2197-windows.txt`):
//!
//! - LdrLockLoaderLock(flags, &state, &cookie) enters the loader's
//!   critical section (the PEB's LoaderLock): STATUS_SUCCESS, state 1
//!   (LDR_LOCK_LOADER_LOCK_DISPOSITION_LOCK_ACQUIRED) and a cookie that
//!   is not 0; again on the same thread, a new cookie. With
//!   LDR_LOCK_LOADER_LOCK_FLAG_TRY_ONLY (2) it does not wait: state 2
//!   (LOCK_NOT_ACQUIRED) and cookie 0 when another thread holds it.
//!   State (when given) is set to 0 before the arguments are checked: a
//!   flag past 1 and 2, STATUS_INVALID_PARAMETER_1 (0xC00000EF); TRY_ONLY
//!   without a state, STATUS_INVALID_PARAMETER_2; no cookie,
//!   STATUS_INVALID_PARAMETER_3. LDR_LOCK_LOADER_LOCK_FLAG_RAISE_ON_ERRORS
//!   (1) answers as 0 when nothing fails.
//! - LdrUnlockLoaderLock(flags, cookie) leaves it: STATUS_SUCCESS; a
//!   cookie of 0 does nothing and succeeds; a flag past 1,
//!   STATUS_INVALID_PARAMETER_1. A 32-bit process's cookie carries the
//!   thread's id in bits 16-27 (bits 28-31 0): one of another thread's is
//!   STATUS_INVALID_PARAMETER_2; a 64-bit process's is not checked.
//!
//! OTW's loader takes no lock a program can see (`otw_kernel::layout`'s
//! LoaderLock is a section nobody holds until a program enters it), so
//! these are the program's own locking of it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{set_error, win32};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const STATUS_SUCCESS: u64 = 0;
const STATUS_INVALID_PARAMETER_1: u64 = 0xC000_00EF;
const STATUS_INVALID_PARAMETER_2: u64 = 0xC000_00F0;
const STATUS_INVALID_PARAMETER_3: u64 = 0xC000_00F1;

const RAISE_ON_ERRORS: u64 = 1;
const TRY_ONLY: u64 = 2;
const ACQUIRED: u32 = 1;
const NOT_ACQUIRED: u32 = 2;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "LdrUnlockLoaderLock" => 2,
        "LdrLockLoaderLock" => 3,
        _ => return None,
    })
}

/// How deep the program holds the loader lock (a process's,
/// `SharedState::ext`).
#[derive(Default)]
pub struct Held(pub u32);

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let wide = memory.ptr_size() == 8;
    let thread = memory.current_thread();
    Some(if name == "LdrLockLoaderLock" {
        let (flags, state, cookie) = (arg(0), arg(1), arg(2));
        if state != 0 {
            let _ = memory.write_u32_at(state, 0);
        }
        if flags & !(RAISE_ON_ERRORS | TRY_ONLY) != 0 {
            return Some(STATUS_INVALID_PARAMETER_1);
        }
        if flags & TRY_ONLY != 0 && state == 0 {
            return Some(STATUS_INVALID_PARAMETER_2);
        }
        if cookie == 0 {
            return Some(STATUS_INVALID_PARAMETER_3);
        }
        // (A process without a PEB, as in OTW's tests: nothing to enter.)
        let error = ctx.shared.borrow().last_error;
        let taken = match loader_lock(ctx, memory) {
            Some(section) if flags & TRY_ONLY != 0 => win32(ctx, memory, "KERNEL32.dll", "TryEnterCriticalSection", &[section]) != 0,
            Some(section) => {
                win32(ctx, memory, "KERNEL32.dll", "EnterCriticalSection", &[section]);
                true
            }
            None => true,
        };
        set_error(ctx, error);
        if !taken {
            let _ = memory.write_u32_at(state, NOT_ACQUIRED);
            let _ = memory.write_ptr_at(cookie, 0);
            return Some(STATUS_SUCCESS);
        }
        let depth = {
            let mut shared = ctx.shared.borrow_mut();
            let held = shared.ext.get_mut::<Held>();
            held.0 = held.0.saturating_add(1);
            held.0
        };
        let _ = memory.write_ptr_at(cookie, u64::from(make_cookie(thread, depth, wide)));
        if state != 0 {
            let _ = memory.write_u32_at(state, ACQUIRED);
        }
        STATUS_SUCCESS
    } else {
        let (flags, cookie) = (arg(0), arg(1));
        if flags & !RAISE_ON_ERRORS != 0 {
            return Some(STATUS_INVALID_PARAMETER_1);
        }
        if cookie == 0 {
            return Some(STATUS_SUCCESS);
        }
        if !wide && (cookie >> 16) & 0xFFF != u64::from(thread & 0xFFF) {
            return Some(STATUS_INVALID_PARAMETER_2);
        }
        let held = {
            let mut shared = ctx.shared.borrow_mut();
            let held = shared.ext.get_mut::<Held>();
            let was = held.0;
            held.0 = was.saturating_sub(1);
            was
        };
        if held > 0 {
            if let Some(section) = loader_lock(ctx, memory) {
                let error = ctx.shared.borrow().last_error;
                win32(ctx, memory, "KERNEL32.dll", "LeaveCriticalSection", &[section]);
                set_error(ctx, error);
            }
        }
        STATUS_SUCCESS
    })
}

/// The cookie of a lock taken by `thread` to `depth` (1: the outermost):
/// a 32-bit process's has the thread's id in bits 16-27; the low 16 bits
/// are 1 for the outermost lock and 3 for one taken inside another, as
/// Windows' were (two locks one after the other: the same low bits).
pub fn make_cookie(thread: u32, depth: u32, wide: bool) -> u32 {
    let low = if depth <= 1 { 1 } else { 3 };
    if wide {
        low
    } else {
        (thread & 0xFFF) << 16 | low
    }
}

/// The critical section the PEB's LoaderLock points to, made (unowned:
/// LockCount -1) the first time it is asked for where there is none.
fn loader_lock(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<u32> {
    let wide = memory.ptr_size() == 8;
    let teb = u64::from(memory.current_tib());
    let (peb_at, lock_at, size) = if wide { (0x60, 0x110, 40) } else { (0x30, 0xA0, 24) };
    let peb = memory.read_ptr_at(teb + peb_at)?;
    if peb == 0 {
        return None;
    }
    let lock = memory.read_ptr_at(peb + lock_at).unwrap_or(0);
    if lock != 0 {
        return u32::try_from(lock).ok();
    }
    let section = ctx.shared.borrow_mut().heap.alloc(size)?;
    let mut bytes = vec![0u8; size as usize];
    let count_at = if wide { 8 } else { 4 };
    bytes[count_at..count_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    memory.write_bytes(section, &bytes)?;
    memory.write_ptr_at(peb + lock_at, u64::from(section))?;
    Some(section)
}

#[cfg(test)]
#[path = "loaderlock_tests.rs"]
mod tests;
