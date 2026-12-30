//! `_aligned_msize`, `_expand` and `_heapwalk` (#2480), as Windows
//! answered `inv2424.c` and `crt2480.c` (testdata/inv2424-windows.txt,
//! crt2480-windows.txt):
//!
//! - `_aligned_msize(block, alignment, offset)`: the size the block was
//!   asked for, when the alignment and offset are those it was made
//!   with. A NULL block is EINVAL through the invalid-parameter handler
//!   and -1.
//! - `_expand(block, size)`: the block with its new size where it is, or
//!   NULL (errno ENOMEM) when it cannot have it there; it never moves. A
//!   NULL block is EINVAL through the handler.
//! - `_heapwalk(&entry)`: the heap's next block after the one in the
//!   entry (the first for a NULL `_pentry`): its address, size and
//!   whether it is in use, and `_HEAPOK` (-2); `_HEAPEND` (-5) after the
//!   last. A NULL entry is EINVAL through the handler and `_HEAPBADPTR`
//!   (-6).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const ENOMEM: u32 = 12;
const HEAPOK: i32 = -2;
const HEAPBADNODE: i32 = -4;
const HEAPEND: i32 = -5;
const HEAPBADPTR: i32 = -6;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_heapwalk" => 1,
        "_expand" => 2,
        "_aligned_msize" => 3,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let size = memory.ptr_size();
    let ones = u64::MAX >> (64 - 8 * size);
    let value = match name {
        "_aligned_msize" => {
            let heap = ctx.shared.borrow().heap.same();
            let block = heap_block(arg(0)).filter(|&block| block != 0);
            let Some(block) = block else {
                invalid::parameter(ctx, memory, EINVAL);
                return Some(ApiOutcome::wide(ones, count));
            };
            // (The block it was cut from is the size, the alignment
            // `aligned_alloc` rounded up and the offset.)
            let whole = heap.aligned_block(block).and_then(|(base, _)| heap.size_of(base));
            let alignment = u32::try_from(arg(1)).ok().and_then(|alignment| alignment.max(16).checked_next_power_of_two());
            match (whole, alignment, u32::try_from(arg(2))) {
                (Some(whole), Some(alignment), Ok(offset)) => u64::from(whole.saturating_sub(alignment).saturating_sub(offset)),
                _ => ones,
            }
        }
        "_expand" => {
            let Some(block) = heap_block(arg(0)).filter(|&block| block != 0) else {
                invalid::parameter(ctx, memory, EINVAL);
                return Some(ApiOutcome::wide(0, count));
            };
            crate::win32::crt_pool::settle(ctx, memory, block);
            let fits = u32::try_from(arg(1)).is_ok_and(|bytes| ctx.shared.borrow().heap.resize_in_place(block, bytes));
            if fits {
                u64::from(block)
            } else {
                set_errno(ctx, memory, ENOMEM);
                0
            }
        }
        _ => {
            if arg(0) == 0 {
                invalid::parameter(ctx, memory, EINVAL);
                return Some(ApiOutcome::wide(u64::from(HEAPBADPTR as u32), count));
            }
            let before = memory.read_ptr_at(arg(0)).unwrap_or(0);
            let entries = ctx.shared.borrow().heap.entries();
            let next = match before {
                0 => Some(0),
                _ => entries.iter().position(|&(address, _, _)| u64::from(address) == before).map(|at| at + 1),
            };
            let answer = match next.map(|at| entries.get(at)) {
                None => HEAPBADNODE,
                Some(None) => HEAPEND,
                Some(Some(&(address, extent, used))) => {
                    let _ = memory.write_ptr_at(arg(0), u64::from(address));
                    let _ = memory.write_ptr_at(arg(0) + u64::from(size), u64::from(used.unwrap_or(extent)));
                    let _ = memory.write_u32_at(arg(0) + 2 * u64::from(size), u32::from(used.is_some()));
                    HEAPOK
                }
            };
            u64::from(answer as u32)
        }
    };
    Some(ApiOutcome::wide(value, count))
}
