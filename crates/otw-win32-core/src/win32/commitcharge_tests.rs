//! The system's commit limit and charge (#2341), against what Windows
//! shows of a block's life (windows-oracle `reset2340.c`, the COUNT lines
//! of testdata/reset2340-windows.txt: "system commit left" in eighths of
//! the block).

use super::commitcharge::system;

const WINDOWS: &str = include_str!("testdata/reset2340-windows.txt");
const GIB: u64 = 1 << 30;
/// The probe's block.
const BLOCK: u64 = 256 << 20;

/// Windows' "system commit left" at a step of the block's life, in bytes
/// from the start.
fn windows_left(step: &str) -> i64 {
    // (A step has a line of its result too: the one with the counts.)
    let line = WINDOWS.lines().filter_map(|line| line.strip_prefix(&format!("COUNT {step}: "))).find(|rest| rest.contains("system commit left")).unwrap_or_else(|| panic!("no COUNT line for {step}"));
    let eighths = line.split("system commit left ").nth(1).and_then(|rest| rest.split("/8").next()).unwrap();
    eighths.parse::<i64>().unwrap() * (BLOCK as i64 / 8)
}

/// What is left to commit on a machine of 8 GiB with `used` bytes in use
/// and `untouched` bytes committed with no memory yet.
fn left(used: u64, untouched: u64) -> i64 {
    let (limit, charge) = system(8 * GIB, 8 * GIB - used, Some((8 * GIB, 0, untouched)));
    (limit - charge) as i64
}

#[test]
fn what_is_left_to_commit_follows_windows_through_a_blocks_life() {
    let start = left(GIB, 0);
    // (The memory in use and the part of the charge with no memory yet,
    // as the kernel has them at each step.)
    let steps = [
        ("reserved", GIB, 0),
        ("committed", GIB, BLOCK),
        ("touched", GIB + BLOCK, 0),
        ("reset", GIB + BLOCK, 0),
        // (OTW gives the pages of a reset back at once; the charge stays.)
        ("reset, trimmed", GIB, BLOCK),
        ("discarded", GIB, BLOCK),
        ("discarded, read", GIB + BLOCK, 0),
        ("offered", GIB + BLOCK, 0),
        ("half decommitted", GIB + BLOCK / 2, 0),
        ("decommitted", GIB, 0),
        ("committed again", GIB, BLOCK),
        ("committed again, read", GIB + BLOCK, 0),
        ("released", GIB, 0),
    ];
    for (step, used, untouched) in steps {
        assert_eq!(left(used, untouched) - start, windows_left(step), "{step}");
    }
}

#[test]
fn with_no_paging_file_the_limit_is_what_the_kernel_says() {
    assert_eq!(system(8 * GIB, 6 * GIB, Some((8 * GIB, 3 * GIB, GIB))), (8 * GIB, 3 * GIB));
    // The charge stays within the limit.
    assert_eq!(system(8 * GIB, GIB, Some((8 * GIB, 12 * GIB, 4 * GIB))), (8 * GIB, 8 * GIB));
    // More free than there is: nothing in use.
    assert_eq!(system(4 * GIB, 5 * GIB, Some((4 * GIB, 0, 0))), (4 * GIB, 0));
}

#[test]
fn where_nothing_is_counted_the_page_file_is_2_gib_over_the_memory() {
    // (The test runner: GlobalMemoryStatusEx as it was, #146.)
    assert_eq!(system(3 * GIB, GIB, None), (5 * GIB, 2 * GIB));
    assert_eq!(system(0, 0, None), (2 * GIB, 0));
}
