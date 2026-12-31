//! The C runtime's locks: each stream's (`_lock_file`, and what every
//! stdio call holds while it runs) and MSVCRT's numbered ones (`_lock`).
//!
//! What a thread writes between `_lock_file` and `_unlock_file`, and what
//! one stdio call writes, no other thread's output comes into. VLC's log
//! needs it: MinGW's `vfprintf`, code of the program itself, locks stderr
//! and then writes it with an `fputc` a character. MinGW's `_lock_file`
//! for MSVCRT.DLL is the program's own code too: `_lock(16 + index)` for a
//! standard stream, and for another the critical section that follows its
//! `FILE`. Both did nothing in OTW, so threads on CPUs of their own mixed
//! their log lines character by character (#2480's batch check).
//!
//! Each lock is a critical section in the program's memory, waited for as
//! EnterCriticalSection waits: a standard stream's in the table of the
//! numbered ones, another's behind its `FILE` as Windows' runtimes have
//! it (at 48 in a 64-bit program, 32 in a 32-bit one).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::native::CS_OWNER;
use crate::win32::sync::{enter_section, leave_section};

/// How many numbered locks MSVCRT has, and the first of its streams'.
const LOCKS: u32 = 36;
const STREAM_LOCKS: u32 = 16;
/// The room each takes in the table (a 64-bit CRITICAL_SECTION's).
const LOCK_SIZE: u32 = 40;

/// One of the locks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Lock {
    section: u64,
    /// Stderr's: its holder's `fputc`s may go without the process's lock
    /// (`GuestHeap::log_stream`), until it gives this one back.
    stderr: bool,
}

/// The stream a stdio call works on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    File(u64),
    /// Standard input or output, which the call does not name.
    Standard(u32),
    /// One that is gone after the call, and its lock with it.
    Closing(u64),
}

/// The stream `name` locks while it runs (None: none; the `_nolock`
/// functions, and `_fileno`, `feof` and `ferror`, which only look).
fn stream_of(name: &str, a: &[u64]) -> Option<Of> {
    let file = |index: usize| Some(Of::File(a.get(index).copied().unwrap_or(0)));
    match name {
        "fclose" => Some(Of::Closing(a.first().copied().unwrap_or(0))),
        "fflush" | "fgetc" | "getc" | "fgetwc" | "getwc" | "clearerr" | "clearerr_s" | "rewind" | "fseek" | "_fseeki64" | "ftell"
        | "_ftelli64" | "fgetpos" | "fsetpos" | "setvbuf" | "setbuf" => file(0),
        "fputc" | "putc" | "fputwc" | "putwc" | "fputs" | "fputws" | "ungetc" | "ungetwc" | "_putw" | "__stdio_common_vfprintf"
        | "__stdio_common_vfprintf_s" | "__stdio_common_vfwprintf" | "__stdio_common_vfwprintf_s" | "__stdio_common_vfscanf"
        | "__stdio_common_vfwscanf" => file(1),
        "fgets" | "fgetws" | "freopen" | "_wfreopen" => file(2),
        "fread" | "fwrite" | "freopen_s" | "_wfreopen_s" => file(3),
        "__stdio_common_vfprintf_p" | "__stdio_common_vfwprintf_p" => file(1),
        "gets" | "_getws" | "_getws_s" => Some(Of::Standard(0)),
        "fread_s" => file(4),
        "getchar" | "_fgetchar" | "getwchar" | "_fgetwchar" | "gets_s" => Some(Of::Standard(0)),
        "putchar" | "_fputchar" | "putwchar" | "_fputwchar" | "puts" | "_putws" => Some(Of::Standard(1)),
        _ => None,
    }
}

/// The stream the call `name` is given and works on, if it is given one
/// that stays open (`getc_window`).
pub(super) fn file_of(name: &str, a: &[u64]) -> Option<u64> {
    match name {
        "_lock_file" | "_unlock_file" => a.first().copied(),
        _ => match stream_of(name, a)? {
            Of::File(file) => Some(file),
            Of::Standard(_) | Of::Closing(_) => None,
        },
    }
}

/// Numbered lock `number` (None: there is none).
fn numbered(ctx: &ApiContext, memory: &mut dyn GuestMemory, number: u32) -> Option<Lock> {
    if number >= LOCKS {
        return None;
    }
    let table = static_block(ctx, memory, "crt_locks", LOCKS * LOCK_SIZE);
    Some(Lock { section: u64::from(table + number * LOCK_SIZE), stderr: number == STREAM_LOCKS + 2 })
}

/// The lock of the stream at `file` (None: it is no stream).
fn of_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64) -> Option<Lock> {
    match stream(ctx, file)?.standard {
        Some(index) => numbered(ctx, memory, STREAM_LOCKS + index),
        None => Some(Lock { section: behind(file, memory.ptr_size()), stderr: false }),
    }
}

/// The critical section behind the `FILE` at `file`: the lock of a stream
/// that is not one of the standard three.
pub(super) fn behind(file: u64, ptr_size: u32) -> u64 {
    file + if ptr_size == 8 { 48 } else { 32 }
}

/// Take `lock`, waiting while another thread has it. False: the thread
/// came off the CPU waiting, and its call is made again later.
fn enter(ctx: &ApiContext, memory: &mut dyn GuestMemory, lock: Lock) -> bool {
    if enter_section(ctx, memory, lock.section, false) == 1 || memory.read_u32_at(lock.section + u64::from(CS_OWNER)).is_none() {
        return true;
    }
    enter_section(ctx, memory, lock.section, true) == 1
}

/// Give `lock` back.
fn leave(ctx: &ApiContext, memory: &mut dyn GuestMemory, lock: Lock) {
    leave_section(ctx, memory, lock.section);
    if lock.stderr && !owned(memory, lock) {
        let thread = memory.current_thread();
        ctx.shared.borrow().heap.forget_log_stream_of(thread);
    }
}

fn owned(memory: &mut dyn GuestMemory, lock: Lock) -> bool {
    memory.read_u32_at(lock.section + u64::from(CS_OWNER)) == Some(memory.current_thread())
}

/// How many times the running thread has taken the lock of stream `file`.
#[cfg(any(test, feature = "testing"))]
pub fn times_held(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64) -> u32 {
    match of_file(ctx, memory, file) {
        Some(lock) if owned(memory, lock) => memory.read_u32_at(lock.section + u64::from(crate::win32::native::CS_RECURSION)).unwrap_or(0),
        _ => 0,
    }
}

/// Whether the running thread has the lock of stderr's stream `file`.
pub(super) fn holds_stderr(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64) -> bool {
    of_file(ctx, memory, file).is_some_and(|lock| lock.stderr && owned(memory, lock))
}

/// Before the stdio call `name`: the lock it holds while it runs, taken
/// (`Some(None)`: it needs none). None: the thread came off the CPU
/// waiting for it, nothing done; the call is made again.
pub(super) fn begin(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<Option<Lock>> {
    if locale_lock::holds(name) && !invalid::is_msvcrt(ctx, memory) {
        let lock = Lock { section: locale_lock::section(ctx, memory), stderr: false };
        return enter(ctx, memory, lock).then_some(Some(lock));
    }
    let Some(of) = stream_of(name, a) else { return Some(None) };
    let lock = match of {
        Of::File(file) | Of::Closing(file) => of_file(ctx, memory, file),
        Of::Standard(index) => numbered(ctx, memory, STREAM_LOCKS + index),
    };
    let Some(lock) = lock else { return Some(None) };
    if !enter(ctx, memory, lock) {
        return None;
    }
    if let Of::Closing(_) = of {
        // (The others are done with it; its memory goes with the call.)
        leave(ctx, memory, lock);
        return Some(None);
    }
    Some(Some(lock))
}

/// After the call.
pub(super) fn end(ctx: &ApiContext, memory: &mut dyn GuestMemory, held: Option<Lock>) {
    if let Some(lock) = held {
        leave(ctx, memory, lock);
    }
}

/// `_lock_file(stream)` and `_unlock_file(stream)` (`take` false).
pub(super) fn lock_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u64, take: bool) {
    let lock = of_file(ctx, memory, file);
    set(ctx, memory, lock, take);
}

/// `_lock_locales()` and `_unlock_locales()` (`take` false), when the
/// program's own code could not do it alone (`locale_lock`).
pub(super) fn lock_locales(ctx: &ApiContext, memory: &mut dyn GuestMemory, take: bool) {
    let lock = Lock { section: locale_lock::section(ctx, memory), stderr: false };
    set(ctx, memory, Some(lock), take);
}

/// MSVCRT's `_lock(number)` and `_unlock(number)` (`take` false).
pub(crate) fn msvcrt_lock(ctx: &ApiContext, memory: &mut dyn GuestMemory, number: u32, take: bool) {
    let lock = numbered(ctx, memory, number);
    set(ctx, memory, lock, take);
}

fn set(ctx: &ApiContext, memory: &mut dyn GuestMemory, lock: Option<Lock>, take: bool) {
    match lock {
        // (Off the CPU waiting, the call is made again.)
        Some(lock) if take => {
            enter(ctx, memory, lock);
        }
        Some(lock) => leave(ctx, memory, lock),
        None => {}
    }
}
