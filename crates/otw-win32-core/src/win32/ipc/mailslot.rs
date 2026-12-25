//! Mailslots (#1853): CreateMailslotA/W, GetMailslotInfo, SetMailslotInfo,
//! and CreateFile, ReadFile, WriteFile and GetFileType of a mailslot's
//! handles, between processes (`kobj`). As Windows answers (`api1884.c`
//! round `ms-*`, Server 2025 and 2022, x64 and x86 alike):
//!
//! - A name is `\\.\mailslot\` and more, in any case; one that is taken
//!   ERROR_ALREADY_EXISTS (183), one below a mailslot's or with nothing
//!   after the prefix or another prefix ERROR_INVALID_NAME (123), NULL
//!   ERROR_PATH_NOT_FOUND (3). A mailslot made leaves the last error.
//! - CreateFile of its name opens a handle to write to it, with any share
//!   mode (one with GENERIC_READ alone too, which cannot write); a name no
//!   mailslot has ERROR_FILE_NOT_FOUND. GetFileType of either handle is
//!   FILE_TYPE_UNKNOWN.
//! - Each write is a message, an empty one too; one longer than the
//!   mailslot's largest ERROR_INVALID_PARAMETER; once the mailslot is gone
//!   ERROR_HANDLE_EOF. A read takes the first message whole, or fails with
//!   ERROR_INSUFFICIENT_BUFFER and leaves it; with none it waits for the
//!   mailslot's read timeout, then fails with ERROR_SEM_TIMEOUT (121).
//!   Reading the writer's handle, or writing the mailslot's own, is
//!   ERROR_ACCESS_DENIED.
//! - GetMailslotInfo gives the largest message (0: any), the next
//!   message's size (MAILSLOT_NO_MESSAGE when there is none), the messages
//!   waiting and the read timeout, each out pointer optional, of a
//!   CreateFile handle too (round r2: its timeout the mailslot's).
//!   SetMailslotInfo sets the timeout, of a writer's handle
//!   ERROR_INVALID_PARAMETER. Either of a pipe end or a file
//!   ERROR_INVALID_PARAMETER, of no handle ERROR_INVALID_HANDLE.
//!   PeekNamedPipe and the GetNamedPipe*Id calls of a mailslot's handle
//!   ERROR_INVALID_PARAMETER.
//!
//! (Overlapped reads of a mailslot are not here: a read waits as a
//! synchronous one does.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;

use super::*;

const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_INVALID_NAME: u32 = 123;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_SEM_TIMEOUT: u32 = 121;
const MAILSLOT_NO_MESSAGE: u32 = u32::MAX;
const MAILSLOT_WAIT_FOREVER: u32 = u32::MAX;
const INVALID: u64 = super::INVALID_HANDLE_VALUE;
/// GENERIC_WRITE, GENERIC_ALL, MAXIMUM_ALLOWED, FILE_WRITE_DATA.
const WRITE_RIGHTS: u32 = 0x4000_0000 | 0x1000_0000 | 0x0200_0000 | 0x2;

/// A mailslot: its name (lower-case, `\\.\mailslot\...`), its messages,
/// the largest it takes (0: any) and its read timeout (ms).
#[derive(Debug, Default)]
pub struct Mailslot {
    pub name: String,
    pub messages: VecDeque<Vec<u8>>,
    pub max: u32,
    pub timeout: u32,
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CreateMailslotW" | "CreateMailslotA" => 4,
        "GetMailslotInfo" => 5,
        "SetMailslotInfo" => 2,
        _ => return None,
    })
}

/// The key of a mailslot name (None: it is none).
fn key(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let rest = lower.strip_prefix("\\\\.\\mailslot\\")?;
    (!rest.is_empty()).then_some(lower)
}

/// The mailslot that has key `key`.
fn named(k: &kobj::Kernel, key: &str) -> Option<u64> {
    k.mailslots.iter().find(|(_, slot)| slot.name == key).map(|(&id, _)| id)
}

/// What a handle of this process is of a mailslot: its own (true) or a
/// writer's (false, with whether it may write), and the mailslot.
fn handle_of(ctx: &ApiContext, handle: u32) -> Option<(u64, Option<bool>)> {
    let me = pid(ctx);
    kobj::with(|k| match k.get(me, handle) {
        Some(Object::Mailslot { slot }) => Some((*slot, None)),
        Some(Object::MailslotFile { slot, write }) => Some((*slot, Some(*write))),
        _ => None,
    })
}

/// The error GetMailslotInfo or SetMailslotInfo of a handle that is no
/// mailslot's fails with.
fn not_mailslot(ctx: &ApiContext, handle: u32) -> u32 {
    if pipe_end(ctx, handle).is_some() {
        return ERROR_INVALID_PARAMETER;
    }
    not_pipe::error_of(ctx, handle, not_pipe::Ask::Query)
}

/// One of the mailslot calls, or a file call of a mailslot's handle or
/// name; None for anything else.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = super::arg_count(name)?;
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    // A buffer or out whole (#1919).
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let fail = |code: u32, value: u64| {
        set_error(ctx, code);
        Some(ApiOutcome::wide(value, count))
    };
    let me = pid(ctx);
    match name {
        // (name, largest message, read timeout, attributes)
        "CreateMailslotW" | "CreateMailslotA" => {
            // (The name whole: NULL is the whole value, #2103.)
            if w(0) == 0 {
                return fail(ERROR_PATH_NOT_FOUND, INVALID);
            }
            let Some(key) = key(&name_in(memory, w(0), name.ends_with('W'))) else {
                return fail(ERROR_INVALID_NAME, INVALID);
            };
            let made = kobj::with(|k| {
                if named(k, &key).is_some() {
                    return Err(ERROR_ALREADY_EXISTS);
                }
                if k.mailslots.values().any(|slot| key.starts_with(&format!("{}\\", slot.name))) {
                    return Err(ERROR_INVALID_NAME);
                }
                let slot = k.new_mailslot(Mailslot { name: key.clone(), messages: VecDeque::new(), max: p(1), timeout: p(2) });
                match k.create(me, Object::Mailslot { slot }) {
                    Some(handle) => Ok(handle),
                    None => {
                        k.mailslots.remove(&slot);
                        Err(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES)
                    }
                }
            });
            let handle = match made {
                Ok(handle) => handle,
                Err(code) => return fail(code, INVALID),
            };
            if inherits(memory, w(3)) {
                kobj::with(|k| k.set_inheritable(me, handle, true));
            }
            ok(u64::from(handle))
        }
        // (mailslot, &largest, &next size, &count, &timeout)
        "GetMailslotInfo" => {
            // (A handle CreateFile opened says what the mailslot's own
            // does: `ms-info writer` the fresh slot's, `r2-ms reader-info`
            // the timeout of 0 its slot was made with.)
            let Some((slot, _)) = handle_of(ctx, p(0)) else { return fail(not_mailslot(ctx, p(0)), 0) };
            let values = kobj::with(|k| {
                k.mailslots.get(&slot).map_or([0, MAILSLOT_NO_MESSAGE, 0, 0], |s| {
                    let next = s.messages.front().map_or(MAILSLOT_NO_MESSAGE, |m| m.len() as u32);
                    [s.max, next, s.messages.len() as u32, s.timeout]
                })
            });
            for (at, value) in [w(1), w(2), w(3), w(4)].into_iter().zip(values) {
                if at != 0 {
                    let _ = memory.write_u32_at(at, value);
                }
            }
            ok(1)
        }
        // (mailslot, timeout)
        "SetMailslotInfo" => match handle_of(ctx, p(0)) {
            Some((slot, None)) => {
                kobj::with(|k| k.mailslots.get_mut(&slot).map(|s| s.timeout = p(1)));
                ok(1)
            }
            Some((_, Some(_))) => fail(ERROR_INVALID_PARAMETER, 0),
            None => fail(not_mailslot(ctx, p(0)), 0),
        },
        // (name, access, share, attributes, disposition, flags, template)
        "CreateFileW" | "CreateFileA" => {
            if w(0) == 0 {
                return None;
            }
            let key = key(&name_in(memory, w(0), name == "CreateFileW"))?;
            let write = p(1) & WRITE_RIGHTS != 0;
            let opened = kobj::with(|k| {
                let slot = named(k, &key)?;
                Some(k.create(me, Object::MailslotFile { slot, write }))
            });
            match opened {
                None => fail(ERROR_FILE_NOT_FOUND, INVALID),
                Some(None) => fail(crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES, INVALID),
                Some(Some(handle)) => {
                    if inherits(memory, w(3)) {
                        kobj::with(|k| k.set_inheritable(me, handle, true));
                    }
                    set_error(ctx, 0);
                    ok(u64::from(handle))
                }
            }
        }
        "GetFileType" => {
            handle_of(ctx, p(0))?;
            set_error(ctx, 0);
            ok(0) // FILE_TYPE_UNKNOWN
        }
        "PeekNamedPipe" => {
            handle_of(ctx, p(0))?;
            fail(ERROR_INVALID_PARAMETER, 0)
        }
        // (handle, buffer, length, &written, overlapped)
        "WriteFile" => {
            let (slot, writer) = handle_of(ctx, p(0))?;
            if w(3) != 0 {
                let _ = memory.write_u32_at(w(3), 0);
            }
            if writer != Some(true) {
                return fail(ERROR_ACCESS_DENIED, 0);
            }
            let bytes = memory.read_bytes_at(w(1), p(2) as usize).unwrap_or_default();
            let written = kobj::with(|k| {
                let s = k.mailslots.get_mut(&slot).ok_or(ERROR_HANDLE_EOF)?;
                if s.max != 0 && bytes.len() as u32 > s.max {
                    return Err(ERROR_INVALID_PARAMETER);
                }
                s.messages.push_back(bytes);
                Ok(())
            });
            if let Err(code) = written {
                return fail(code, 0);
            }
            kobj::notify();
            if w(3) != 0 {
                let _ = memory.write_u32_at(w(3), p(2));
            }
            set_error(ctx, 0);
            ok(1)
        }
        // (handle, buffer, length, &read, overlapped)
        "ReadFile" => {
            let (slot, writer) = handle_of(ctx, p(0))?;
            if w(3) != 0 {
                let _ = memory.write_u32_at(w(3), 0);
            }
            if writer.is_some() {
                return fail(ERROR_ACCESS_DENIED, 0);
            }
            read(ctx, memory, slot, (p(0), w(1), p(2), w(3))).map_or_else(|code| fail(code, 0), ok)
        }
        _ => None,
    }
}

/// A read of mailslot `slot` through `handle` into `buffer` (`len`
/// bytes), its count at `done`: Ok(1) read, Ok(0) the thread came off the
/// CPU to wait (the call is made again), Err(error).
fn read(ctx: &ApiContext, memory: &mut dyn GuestMemory, slot: u64, (handle, buffer, len, done): (u32, u64, u32, u64)) -> Result<u64, u32> {
    let thread = memory.current_thread();
    loop {
        woken::forget(ctx, memory); // (#2231)
        let taken = kobj::with(|k| {
            let s = k.mailslots.get_mut(&slot)?;
            Some(match s.messages.front() {
                Some(first) if first.len() > len as usize => Err(ERROR_INSUFFICIENT_BUFFER),
                Some(_) => Ok(s.messages.pop_front()),
                None => Ok(None),
            })
            .map(|taken| (taken, s.timeout))
        });
        let Some((taken, timeout)) = taken else {
            return Err(ERROR_INVALID_HANDLE);
        };
        match taken {
            Err(code) => {
                ctx.shared.borrow_mut().ipc.mailslot_reads.remove(&(thread, handle));
                return Err(code);
            }
            Ok(Some(message)) => {
                ctx.shared.borrow_mut().ipc.mailslot_reads.remove(&(thread, handle));
                let _ = memory.write_bytes_at(buffer, &message);
                if done != 0 {
                    let _ = memory.write_u32_at(done, message.len() as u32);
                }
                set_error(ctx, 0);
                return Ok(1);
            }
            Ok(None) => {}
        }
        // None waiting: until the timeout (from the read's start) is out.
        let now = ctx.shared.borrow().ticks();
        let deadline = *ctx.shared.borrow_mut().ipc.mailslot_reads.entry((thread, handle)).or_insert_with(|| {
            if timeout == MAILSLOT_WAIT_FOREVER { u64::MAX } else { now + u64::from(timeout) }
        });
        if now >= deadline {
            ctx.shared.borrow_mut().ipc.mailslot_reads.remove(&(thread, handle));
            return Err(ERROR_SEM_TIMEOUT);
        }
        // Until a message or the timeout, not every 5 ms (#2231).
        let ms = (deadline - now).min(u64::from(woken::FALLBACK_MS)) as u32;
        #[cfg(test)]
        WAITED.with(|w| w.set(w.get() + 1));
        let until = woken::Until::Mail(slot);
        if woken::off_cpu(ctx, memory, until, ms) {
            return Ok(0);
        }
        if !woken::wait_here(ctx, memory, until, ms) {
            ctx.shared.borrow_mut().ipc.mailslot_reads.remove(&(thread, handle));
            return Err(ERROR_OPERATION_ABORTED);
        }
    }
}

#[cfg(test)]
::std::thread_local! {
    /// How many times this thread's mailslot reads have waited (a test
    /// tells a read that answered at once from one that waited without a
    /// clock, #2017).
    static WAITED: ::std::cell::Cell<u32> = const { ::std::cell::Cell::new(0) };
}

/// The waits this thread's mailslot reads have begun so far (a test's look).
#[cfg(test)]
fn waited() -> u32 {
    WAITED.with(|w| w.get())
}

#[cfg(test)]
#[path = "mailslot_tests.rs"]
mod tests;
