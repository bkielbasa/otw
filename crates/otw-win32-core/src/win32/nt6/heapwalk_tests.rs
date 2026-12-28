//! `heapwalk` against what Windows answered `vsc2197.c heap`
//! (`testdata/vsc2197-windows.txt`; Server 2025 and 2022, x86 and x64):
//! the order of a walk's entries and their kinds, on OTW's heap.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{call, last_error, x64, x86, Sparse};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/vsc2197-windows.txt");

fn windows(version: &str, bits: &str, case: &str) -> String {
    let prefix = format!("{version} {bits} heap {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}")).to_string()
}

#[test]
fn heap_lock_and_unlock_answer_true_as_on_windows() {
    for (bits, (ctx, mut m)) in [("x64", x64()), ("x86", x86())] {
        for version in ["2025", "2022"] {
            for (name, case) in [
                ("HeapLock", "lock-process"), ("HeapUnlock", "unlock-process"), ("HeapUnlock", "unlock-unlocked"),
                ("HeapLock", "lock-twice-1"), ("HeapLock", "lock-twice-2"), ("HeapUnlock", "unlock-twice-1"),
                ("HeapUnlock", "unlock-twice-2"),
            ] {
                ctx.shared.borrow_mut().last_error = 0;
                let r = call(&ctx, &mut m, name, &[0x10_0000]);
                assert_eq!(format!("ret {r} err {}", last_error(&ctx)), windows(version, bits, case), "{case}");
            }
        }
    }
}

/// Blocks as the heap lists them: (address, extent, asked size; None
/// free).
const BLOCKS: &[(u32, u32, Option<u32>)] = &[
    (0x1000, 0x20, Some(16)),
    (0x1020, 0x70, None),
    (0x1090, 0x1000, Some(4000)),
    (0x8000, 0x10, Some(1)),
];

#[test]
fn a_walk_gives_each_region_then_its_blocks_in_address_order() {
    let mut walked = Vec::new();
    let mut previous = (0, 0);
    while let Some(entry) = next(BLOCKS, previous).unwrap() {
        walked.push((entry.data, entry.flags, entry.size, entry.overhead, entry.region));
        previous = (entry.data, entry.flags);
    }
    assert_eq!(
        walked,
        [
            (0x1000, 1, 0, 0, 0),
            (0x1000, 4, 16, 16, 0),
            (0x1020, 0, 0x70, 0, 0),
            (0x1090, 4, 4000, 96, 0),
            (0x8000, 1, 0, 0, 1),
            (0x8000, 4, 1, 15, 1),
        ]
    );
    let region = next(BLOCKS, (0, 0)).unwrap().unwrap();
    assert_eq!((region.committed, region.first, region.last), (0x1090, 0x1000, 0x2090));
    // Past the end, and again: none.
    assert_eq!(next(BLOCKS, (0x8000, 4)), Ok(None));
    // An lpData that is no entry's.
    assert_eq!(next(BLOCKS, (0x1004, 4)), Err(87));
}

/// HeapSummary against `kern2260.c`'s `heap` lines (#2260).
#[test]
fn heap_summary_tells_what_the_blocks_take() {
    let windows = include_str!("../testdata/kern2260-windows.txt");
    let kept = |line: String| assert!(windows.lines().any(|kept| kept == line), "{line}");
    for (ctx, mut m) in [x64(), x86()] {
        let out = 0x2000u64;
        let word = m.ptr_size();
        let summary = |m: &mut Sparse, heap: u64, flags: u64, size: u32| {
            m.write_u32(out as u32, size).unwrap();
            ctx.shared.borrow_mut().last_error = 0xBEEF;
            let r = call(&ctx, m, "HeapSummary", &[heap, flags, out]);
            let numbers: Vec<u64> = (1..5).map(|i| m.read_ptr(out as u32 + i * word).unwrap()).collect();
            (format!("{r} error {}", last_error(&ctx)), numbers)
        };
        let (_, before) = summary(&mut m, 0x10_0000, 0, 5 * word);
        ctx.shared.borrow().heap.alloc(0x1100).unwrap();
        let (said, after) = summary(&mut m, 0x10_0000, 1, 5 * word);
        kept(format!("heap flags 1: {said}"));
        assert_eq!(after[0] - before[0], 0x1100, "allocated");
        assert!(after[0] <= after[1] && after[1] <= after[2] && after[2] <= after[3], "{after:x?}");
        kept(format!("heap null: {}", summary(&mut m, 0, 0, 5 * word).0));
        // The size below and above the structure's own.
        kept(format!("heap cb -40: {}", summary(&mut m, 0x10_0000, 0, 0).0));
        kept(format!("heap cb 8: {}", summary(&mut m, 0x10_0000, 0, 5 * word + 8).0));
        assert_eq!(call(&ctx, &mut m, "HeapSummary", &[0x10_0000, 0, 0]), 0);
    }
}

fn walk(ctx: &ApiContext, m: &mut Sparse, entry: u64) -> (u64, u32, u64, u16) {
    ctx.shared.borrow_mut().last_error = 0;
    let r = call(ctx, m, "HeapWalk", &[0x10_0000, entry]);
    let flags_at = if m.ptr_size() == 8 { 14 } else { 10 };
    (r, last_error(ctx), m.read_ptr(entry as u32).unwrap(), m.read_bytes(entry as u32 + flags_at, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap())
}

#[test]
fn heap_walk_ends_with_no_more_items_as_on_windows() {
    for (bits, (ctx, mut m)) in [("x64", x64()), ("x86", x86())] {
        let block = ctx.shared.borrow().heap.alloc(100).unwrap();
        let entry = 0x2000u64;
        m.write_bytes(entry as u32, &[0; 40]).unwrap();
        let (r, _, _, flags) = walk(&ctx, &mut m, entry);
        assert_eq!((r, flags), (1, 1), "a region first");
        let mut found = false;
        let (mut r, mut error) = (1, 0);
        for _ in 0..100_000 {
            let (ret, err, data, flags) = walk(&ctx, &mut m, entry);
            (r, error) = (ret as u32 as u64, err);
            if ret == 0 {
                break;
            }
            found |= data == u64::from(block) && flags == 4;
        }
        assert!(found, "the block is walked");
        // Windows' last line: "... err 259", then "ret 0 err 259".
        assert_eq!(format!("err {error}"), windows("2025", bits, "three end").rsplit(' ').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" "));
        assert_eq!(r, 0);
        let (r, error, _, _) = walk(&ctx, &mut m, entry);
        assert_eq!(format!("ret {r} err {error}"), windows("2025", bits, "three past-end"));
        // No heap: refused (Windows faults).
        assert_eq!(call(&ctx, &mut m, "HeapWalk", &[0, entry]), 0);
    }
}
