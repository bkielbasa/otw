//! OTW_TRACE_HIGH: the calls of a 64-bit program that cut a pointer above
//! 4 GiB to its low half (#2375).
//!
//! `x64::dispatch` prints the calls given an address in a reservation of
//! `vmem`'s. That showed which functions get such values, not which of
//! them go wrong with one: FormatMessageA wrote its allocated pointer at
//! the low half of a heap block's field, inside the program's own code
//! (#2302), and no line said so. What a handler does with the pointer is
//! seen here from outside, around the whole call, whichever module
//! answers it:
//!
//! - the bytes at the pointer's low half changed and those at the pointer
//!   are not the same: the handler wrote where the program did not say
//!   (certain, unless something else of the call's was at that address);
//! - the handler read and wrote nothing above 4 GiB at all, on a memory
//!   that counts those (`GuestMemory::high_accesses`): it used the
//!   pointer cut, or only kept it (a thread's parameter, a block freed).
//!
//! A pointer whose low half mirrors it (`vmem`'s window of a reservation
//! above 4 GiB) is left out: there the low half is the same memory.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::Args;
use crate::win32::GuestMemory;

/// How many bytes at a pointer and at its low half are compared.
const SEEN: usize = 32;

/// OTW_TRACE_HIGH, read once (a read on every call cost a heap
/// allocation each on a Windows host, #397).
fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OTW_TRACE_HIGH").is_some())
}

/// An argument above 4 GiB that is an address of the program's memory,
/// not mirrored at its low half, with what was at the low half before
/// the call (None: nothing there).
struct Given {
    index: usize,
    pointer: u64,
    low: Option<Vec<u8>>,
}

fn given(memory: &mut dyn GuestMemory, args: &[u64]) -> Vec<Given> {
    let mut found: Vec<Given> = Vec::new();
    for (index, &pointer) in args.iter().enumerate() {
        if pointer <= u64::from(u32::MAX) || found.iter().any(|g| g.pointer == pointer) {
            continue;
        }
        let Some(there) = memory.read_bytes_at(pointer, SEEN) else {
            continue;
        };
        let low = memory.read_bytes(pointer as u32, SEEN);
        if low.as_ref() != Some(&there) {
            found.push(Given { index, pointer, low });
        }
    }
    found
}

/// The lines for the call `label` given `args`, made by `call`.
pub(crate) fn watched<R>(memory: &mut dyn GuestMemory, label: &str, args: &[u64], call: impl FnOnce(&mut dyn GuestMemory) -> R) -> (R, Vec<String>) {
    let given = given(memory, args);
    let before = memory.high_accesses();
    let result = call(memory);
    let untouched = before.is_some_and(|count| memory.high_accesses() == Some(count));
    let mut lines = Vec::new();
    for Given { index, pointer, low } in given {
        let now = memory.read_bytes(pointer as u32, SEEN);
        if now.is_some() && now != low && now != memory.read_bytes_at(pointer, SEEN) {
            lines.push(format!("[high] {label} wrote at {:#x}, the low half of its argument {index} ({pointer:#x}): a pointer cut to 32 bits", pointer as u32));
        } else if untouched {
            lines.push(format!("[high] {label} was given {pointer:#x} (argument {index}) and read or wrote nothing above 4 GiB: cut, or only kept"));
        }
    }
    (result, lines)
}

/// A 64-bit program's call `call`, with OTW_TRACE_HIGH's lines for it.
pub(crate) fn traced<R>(memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &Args, call: impl FnOnce(&mut dyn GuestMemory) -> R) -> R {
    if !enabled() {
        return call(memory);
    }
    let all = args.all_wide();
    let (result, lines) = watched(memory, &format!("{dll}!{}", name.display()), &all[..args.len().min(all.len())], call);
    for line in lines {
        eprintln!("{line}");
    }
    result
}

#[cfg(test)]
#[path = "high_trace_tests.rs"]
mod tests;
