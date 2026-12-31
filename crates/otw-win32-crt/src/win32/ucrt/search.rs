//! Searching and sorting with a context, and the linear searches
//! (#2480), as Windows answered `inv2424.c` and `crt2480.c`
//! (testdata/inv2424-windows.txt, crt2480-windows.txt):
//!
//! - `bsearch_s(key, base, count, width, compare, context)` and
//!   `qsort_s(base, count, width, compare, context)` are `bsearch` and
//!   `qsort` whose comparison function gets the context first:
//!   `compare(context, a, b)`. A NULL base with a count, a width of 0 or
//!   a NULL function is EINVAL through the invalid-parameter handler
//!   (of qsort_s also when there is nothing to sort), and nothing found
//!   or sorted. A NULL base with no elements is no error.
//! - `_lfind(key, base, &count, width, compare)`: the first element
//!   `compare(key, element)` says is equal, or NULL.
//!   `_lsearch` puts the key after the last element when none is, adds
//!   one to the count and answers where it put it. A NULL key, base,
//!   count or function, or a width of 0: EINVAL through the handler and
//!   NULL. `_lfind_s` and `_lsearch_s` take a context after the function,
//!   which gets it first (#2256).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "qsort_s" | "_lfind" | "_lsearch" => 5,
        "bsearch_s" | "_lfind_s" | "_lsearch_s" => 6,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match name {
        "bsearch_s" => {
            let (key, base, elements, width, compare, context) = (arg(0), arg(1), arg(2), arg(3), arg(4), arg(5));
            if (base == 0 && elements != 0) || width == 0 || compare == 0 {
                invalid::parameter(ctx, memory, EINVAL);
                0
            } else {
                bsearch_probes(base, elements, width, |element| guest(memory, compare, &[context, key, element]) as u32 as i32).unwrap_or(0)
            }
        }
        "qsort_s" => {
            let (base, elements, width, compare, context) = (arg(0), arg(1), arg(2), arg(3), arg(4));
            if (base == 0 && elements != 0) || width == 0 || compare == 0 {
                invalid::parameter(ctx, memory, EINVAL);
            } else {
                qsort_steps(base, elements, width, |step| match step {
                    QsortStep::Compare(a, b) => guest(memory, compare, &[context, a, b]) as u32 as i32,
                    QsortStep::Swap(a, b) => {
                        swap_bytes(memory, a, b, width);
                        0
                    }
                });
            }
            0
        }
        _ => {
            // _lfind and _lsearch: (key, base, &count, width, compare).
            let (key, base, counter, width, compare) = (arg(0), arg(1), arg(2), arg(3) as u32, arg(4));
            if key == 0 || base == 0 || counter == 0 || compare == 0 || width == 0 {
                invalid::parameter(ctx, memory, EINVAL);
                0
            } else {
                let elements = u64::from(memory.read_u32_at(counter).unwrap_or(0));
                let width = u64::from(width);
                // (The `_s` forms: the context first.)
                let with = [arg(5), key];
                let first = if name.ends_with("_s") { &with[..] } else { &with[1..] };
                let found = (0..elements)
                    .map(|index| base + index * width)
                    .find(|&element| guest(memory, compare, &[first, &[element]].concat()) as u32 == 0);
                match found {
                    Some(element) => element,
                    None if name.starts_with("_lfind") => 0,
                    None => {
                        let end = base + elements * width;
                        let bytes = memory.read_bytes_at(key, width as usize).unwrap_or_default();
                        let _ = memory.write_bytes_at(end, &bytes);
                        let _ = memory.write_u32_at(counter, elements as u32 + 1);
                        end
                    }
                }
            }
        }
    };
    Some(ApiOutcome::wide(value, count))
}
