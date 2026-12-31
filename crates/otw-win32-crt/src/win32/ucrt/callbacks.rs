//! Calls into the program: `atexit` and `_onexit` tables, `bsearch` and
//! `qsort`'s comparisons.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Calls ────────────────────────────────────────────────────────────────

/// Call guest code with pointer-sized arguments (the whole 64-bit address:
/// an ARM64 program's comparison function may be above 4 GiB, #261).
pub(super) fn guest(memory: &mut dyn GuestMemory, function: u64, args: &[u64]) -> u64 {
    memory.call_guest_at(function, args).unwrap_or(0)
}

/// Exchange the `width` bytes at `a` and at `b` (qsort's swap).
pub(super) fn swap_bytes(memory: &mut dyn GuestMemory, a: u64, b: u64, width: u64) {
    let (Some(x), Some(y)) = (memory.read_bytes_at(a, width as usize), memory.read_bytes_at(b, width as usize)) else {
        return;
    };
    let _ = memory.write_bytes_at(a, &y);
    let _ = memory.write_bytes_at(b, &x);
}

/// The C runtime's bsearch over `count` elements of `width` bytes from
/// `base`, `compare(element)` giving the key's order against it: the
/// element found, if any. The elements are probed in the order Microsoft's
/// C runtime probes them (bsearch.cpp): of an even count the middle's lower
/// neighbour, and a last single element compared once. The order is what
/// a program can see: which of equal elements is found, and which
/// elements its comparison function is shown. The machine code a 64-bit
/// program runs (`native_x64("bsearch")`) does the same.
pub fn bsearch_probes(base: u64, count: u64, width: u64, mut compare: impl FnMut(u64) -> i32) -> Option<u64> {
    let (mut low, mut count) = (base, count);
    while count != 0 {
        let half = count / 2;
        if half == 0 {
            return (compare(low) == 0).then_some(low);
        }
        let lower = if count & 1 != 0 { half } else { half - 1 };
        let middle = low.wrapping_add(lower.wrapping_mul(width));
        match compare(middle) {
            0 => return Some(middle),
            order if order < 0 => count = lower,
            _ => {
                low = middle.wrapping_add(width);
                count = half;
            }
        }
    }
    None
}

/// Which C run-time a function of the process's exit table was given to:
/// each runs its own alone (#2656: ucrtbase's are not MSVCRT's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Runtime {
    Ucrt,
    Msvcrt,
}

/// `runtime`'s functions of the exit table called, the last given first,
/// one given meanwhile next. False if one did not come back: it ended the
/// process, or the thread goes on elsewhere.
pub(super) fn run_atexit(ctx: &ApiContext, memory: &mut dyn GuestMemory, runtime: Runtime) -> bool {
    loop {
        let last = state(ctx, |s| {
            let at = s.atexit.iter().rposition(|&(_, of)| of == runtime)?;
            Some(s.atexit.remove(at).0)
        });
        let Some(function) = last else { return true };
        guest(memory, function, &[]);
        if memory.resume_pending() || memory.stopping() {
            return false;
        }
    }
}

// MSVCRT's exit functions (#2656), as measured on Windows Server 2025 and
// 2022, 32- and 64-bit (`scripts/windows-oracle/atexit2656.c`,
// `testdata/atexit2656-windows.txt`). MSVCRT runs them at `exit` and
// `_cexit`, and else as it is told the process ends, unless one of `exit`,
// `_exit`, `_cexit`, `_c_exit` or `abort` was called.

/// MSVCRT's `_onexit`: `function` kept for the end, and given back.
pub fn msvcrt_onexit(ctx: &ApiContext, function: u64) -> u64 {
    if function != 0 {
        state(ctx, |s| s.atexit.push((function, Runtime::Msvcrt)));
    }
    function
}

/// MSVCRT runs its functions no more as the process ends.
pub fn msvcrt_done(ctx: &ApiContext) {
    state(ctx, |s| s.msvcrt_done = true);
}

/// The process ends and MSVCRT is told, after the DLLs that use it: the
/// functions run, if none of its own exits was called.
pub fn msvcrt_process_ends(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if !state(ctx, |s| std::mem::replace(&mut s.msvcrt_done, true)) {
        run_atexit(ctx, memory, Runtime::Msvcrt);
    }
}

/// MSVCRT's `exit(code)`, `_exit(code)`, `_cexit()` and `_c_exit()`, the
/// call having `count` arguments. (`_cexit` writes no stream: MSVCRT does
/// that as the process ends.)
pub fn msvcrt_leave(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, code: u32, count: usize) -> ApiOutcome {
    msvcrt_done(ctx);
    let back = ApiOutcome::new(0, count);
    if matches!(name, "exit" | "_cexit") && !run_atexit(ctx, memory, Runtime::Msvcrt) {
        return back;
    }
    match name {
        "exit" | "_exit" => crate::win32::dll_notices::exit_process(ctx, memory, code, count),
        _ => back,
    }
}

/// An `_onexit_table_t`'s functions called, last first, and the table
/// emptied. The table, and what it points at, whole: a DLL's is in its
/// image, which may be above 4 GiB (#2028).
pub(super) fn execute_table(memory: &mut dyn GuestMemory, table: u64) {
    let size = u64::from(memory.ptr_size());
    let first = memory.read_ptr_at(table).unwrap_or(0);
    let last = memory.read_ptr_at(table + size).unwrap_or(0);
    if first == 0 || last < first {
        return;
    }
    let mut at = last;
    while at > first {
        at -= size;
        let function = memory.read_ptr_at(at).unwrap_or(0);
        if function != 0 {
            guest(memory, function, &[]);
        }
    }
    let _ = memory.write_ptr_at(table + size, first);
}

/// `function` added to an `_onexit_table_t` (whole, [`execute_table`]),
/// its list moved to a block twice as big when full.
pub(super) fn register_in_table(ctx: &ApiContext, memory: &mut dyn GuestMemory, table: u64, function: u64) {
    let size = u64::from(memory.ptr_size());
    let mut first = memory.read_ptr_at(table).unwrap_or(0);
    let mut last = memory.read_ptr_at(table + size).unwrap_or(0);
    let mut end = memory.read_ptr_at(table + 2 * size).unwrap_or(0);
    if first == 0 || last >= end {
        let count = if first == 0 { 0 } else { (last - first) / size };
        let capacity = (count * 2).max(32);
        let block = u64::from(alloc(ctx, capacity * size));
        if first != 0 {
            let old = memory.read_bytes_at(first, (count * size) as usize).unwrap_or_default();
            let _ = memory.write_bytes_at(block, &old);
        }
        first = block;
        last = block + count * size;
        end = block + capacity * size;
    }
    let _ = memory.write_ptr_at(last, function);
    let _ = memory.write_ptr_at(table, first);
    let _ = memory.write_ptr_at(table + size, last + size);
    let _ = memory.write_ptr_at(table + 2 * size, end);
}

/// MSVCRT's `__dllonexit(function, &begin, &end)`: `function` added at the
/// end of a DLL's own table, which the DLL's run-time code runs, last
/// first, as its DllMain is told DLL_PROCESS_DETACH (#2620; the C++
/// destructors of its static objects). The table is a block of the C heap
/// the DLL made, moved to a larger one when full. `function`; 0 without a
/// table.
pub fn dllonexit(ctx: &ApiContext, memory: &mut dyn GuestMemory, function: u64, begin: u64, end: u64) -> u64 {
    let size = u64::from(memory.ptr_size());
    let first = memory.read_ptr_at(begin).unwrap_or(0);
    let last = memory.read_ptr_at(end).unwrap_or(0);
    let block = u32::try_from(first).ok().filter(|&block| block != 0 && last >= first);
    let Some((block, room)) = block.and_then(|block| Some((block, ctx.shared.borrow().heap.size_of(block)?))) else { return 0 };
    let used = last - first;
    let mut at = last;
    if used + size > u64::from(room) {
        let larger = u64::from(alloc(ctx, (used * 2).max(32 * size)));
        if larger == 0 {
            return 0;
        }
        let old = memory.read_bytes_at(first, used as usize).unwrap_or_default();
        let _ = memory.write_bytes_at(larger, &old);
        let _ = memory.write_ptr_at(begin, larger);
        ctx.shared.borrow_mut().heap.free(block);
        at = larger + used;
    }
    let _ = memory.write_ptr_at(at, function);
    let _ = memory.write_ptr_at(end, at + size);
    function
}

/// One step of the C runtime's qsort (`qsort_steps`): compare two
/// elements (the comparison function's result), or exchange them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QsortStep {
    Compare(u64, u64),
    Swap(u64, u64),
}

/// The C runtime's qsort of `count` elements of `width` bytes from `base`,
/// as Microsoft's does it (the UCRT's qsort.cpp, which msvcrt.dll's is
/// too): a quicksort on the array in place, the median of the first,
/// middle and last elements as the partition element, the smaller part
/// sorted first and the larger kept on a stack, and parts of 8 elements or
/// fewer sorted by moving each largest element to the end. `step` compares
/// two elements (giving the comparison function's result) or exchanges
/// them. The order of the comparisons and exchanges is what a program can
/// see: it is not a stable sort, and which of equal elements ends where
/// depends on it, as do the elements its comparison function is shown. The
/// machine code a 64-bit program runs (`native_x64("qsort")`) does the
/// same.
pub fn qsort_steps(base: u64, count: u64, width: u64, mut step: impl FnMut(QsortStep) -> i32) {
    const CUTOFF: u64 = 8;
    if count < 2 || width == 0 {
        return;
    }
    let compare = |a: u64, b: u64, step: &mut dyn FnMut(QsortStep) -> i32| step(QsortStep::Compare(a, b));
    let swap = |a: u64, b: u64, step: &mut dyn FnMut(QsortStep) -> i32| {
        if a != b {
            step(QsortStep::Swap(a, b));
        }
    };
    let mut pending: Vec<(u64, u64)> = Vec::new();
    let (mut lo, mut hi) = (base, base.wrapping_add(width.wrapping_mul(count - 1)));
    loop {
        let size = (hi - lo) / width + 1;
        let mut next = None;
        if size <= CUTOFF {
            // shortsort: the largest to the end, then the rest.
            while hi > lo {
                let mut max = lo;
                let mut p = lo + width;
                while p <= hi {
                    if compare(p, max, &mut step) > 0 {
                        max = p;
                    }
                    p += width;
                }
                swap(max, hi, &mut step);
                hi -= width;
            }
        } else {
            let mut mid = lo + (size / 2) * width;
            if compare(lo, mid, &mut step) > 0 {
                swap(lo, mid, &mut step);
            }
            if compare(lo, hi, &mut step) > 0 {
                swap(lo, hi, &mut step);
            }
            if compare(mid, hi, &mut step) > 0 {
                swap(mid, hi, &mut step);
            }
            let (mut loguy, mut higuy) = (lo, hi);
            loop {
                // (Two loops, so that mid is never compared with itself.)
                if mid > loguy {
                    loop {
                        loguy += width;
                        if !(loguy < mid && compare(loguy, mid, &mut step) <= 0) {
                            break;
                        }
                    }
                }
                if mid <= loguy {
                    loop {
                        loguy += width;
                        if !(loguy <= hi && compare(loguy, mid, &mut step) <= 0) {
                            break;
                        }
                    }
                }
                loop {
                    higuy -= width;
                    if !(higuy > mid && compare(higuy, mid, &mut step) > 0) {
                        break;
                    }
                }
                if higuy < loguy {
                    break;
                }
                swap(loguy, higuy, &mut step);
                if mid == higuy {
                    mid = loguy;
                }
            }
            // The elements equal to the partition element, next to it.
            higuy += width;
            if mid < higuy {
                loop {
                    higuy -= width;
                    if !(higuy > mid && compare(higuy, mid, &mut step) == 0) {
                        break;
                    }
                }
            }
            if mid >= higuy {
                loop {
                    higuy -= width;
                    if !(higuy > lo && compare(higuy, mid, &mut step) == 0) {
                        break;
                    }
                }
            }
            // [lo, higuy] and [loguy, hi]: the smaller now, the larger later.
            if (higuy - lo) as i64 >= (hi as i64).wrapping_sub(loguy as i64) {
                if lo < higuy {
                    pending.push((lo, higuy));
                }
                if loguy < hi {
                    next = Some((loguy, hi));
                }
            } else {
                if loguy < hi {
                    pending.push((loguy, hi));
                }
                if lo < higuy {
                    next = Some((lo, higuy));
                }
            }
        }
        match next.or_else(|| pending.pop()) {
            Some((l, h)) => (lo, hi) = (l, h),
            None => return,
        }
    }
}
