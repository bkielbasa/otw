//! The sizes and the place of stacks (#2587), against what Windows
//! answered (`testdata/stack2587-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::memory::{HEAP_BASE, HEAP_SIZE};
use crate::pe::testing::pe;
use crate::pe::PeImage;

const WINDOWS: &str = include_str!("testdata/stack2587-windows.txt");

/// The kept lines of `call`: (what was asked, the header, the size).
fn kept(call: &str) -> Vec<(Vec<String>, Header, u64)> {
    let hex = |text: &str| u64::from_str_radix(text, 16).unwrap();
    let header = |text: &str| {
        let (reserve, commit) = text.split_once(' ').unwrap();
        Header { reserve: hex(reserve), commit: hex(commit) }
    };
    WINDOWS
        .lines()
        .filter_map(|line| line.strip_prefix(call)?.strip_prefix(' '))
        .map(|line| {
            let (asked, size) = line.split_once(" -> ").unwrap();
            let (asked, of) = asked.split_once(" in ").unwrap_or(("", asked));
            (asked.split_whitespace().map(String::from).collect(), header(of), hex(size))
        })
        .collect()
}

#[test]
fn the_first_stacks_size_is_as_on_windows() {
    let lines = kept("first");
    assert_eq!(lines.len(), 25);
    for (_, header, size) in lines {
        assert_eq!(header.first(), size, "{header:x?}");
    }
}

#[test]
fn a_threads_and_a_fibers_reserve_is_as_on_windows() {
    let hex = |text: &String| u64::from_str_radix(text, 16).unwrap();
    let mut seen = 0;
    for (asked, header, size) in kept("CreateThread") {
        let got = if asked.len() == 2 { header.reserve_for(0, hex(&asked[0])) } else { header.reserve_for(hex(&asked[0]), 0) };
        assert_eq!(got, size, "CreateThread {asked:?} {header:x?}");
        seen += 1;
    }
    for call in ["CreateFiberEx", "NtCreateThreadEx", "RtlCreateUserThread"] {
        for (asked, header, size) in kept(call) {
            assert_eq!(header.reserve_for(hex(&asked[0]), hex(&asked[1])), size, "{call} {asked:?} {header:x?}");
            seen += 1;
        }
    }
    assert_eq!(seen, 56);
}

/// A program of this width whose header has these sizes.
fn program(is64: bool, header: Header) -> Vec<u8> {
    let mut file = pe(is64, false, &[], &[]);
    let width = if is64 { 8 } else { 4 };
    for (at, size) in [(0x58 + 72, header.reserve), (0x58 + 72 + width, header.commit)] {
        file[at..at + width].copy_from_slice(&size.to_le_bytes()[..width]);
    }
    file
}

#[test]
fn the_sizes_are_read_from_a_header_of_either_width() {
    for (is64, reserve) in [(false, 0x80_0000), (true, 0x80_0000), (true, 0x4000_0000_0000)] {
        let header = Header { reserve, commit: 0x2_0000 };
        let file = program(is64, header);
        assert_eq!(Header::of(&file), Some(header));
        assert_eq!(PeImage::parse(file.clone()).unwrap().stack_header(), header);
        assert_eq!(Header::of(&file[..0x58 + 74]), None, "cut short");
    }
    assert_eq!(Header::of(b"#!/bin/sh"), None);
}

const HEAP: (u64, u64) = (HEAP_BASE as u64, HEAP_BASE as u64 + HEAP_SIZE as u64);
const IMAGE: (u64, u64) = (0x40_0000, 0x50_0000);

fn reserving(reserve: u64) -> Header {
    Header { reserve, commit: 0x1000 }
}

#[test]
fn a_stack_of_the_linkers_size_stays_where_it_was() {
    for x64 in [false, true] {
        assert_eq!(FirstStack::place(Header::default(), x64, false, &[IMAGE, HEAP]), Some(FirstStack { low: 0x10_0000, end: 0x20_0000 }));
    }
    // A smaller one has the top of it, and a 64-bit one all the room
    // below the images.
    assert_eq!(FirstStack::place(reserving(0x4_0000), false, false, &[]), Some(FirstStack { low: 0x1C_0000, end: 0x20_0000 }));
    assert_eq!(FirstStack::place(reserving(0x1F_0000), true, false, &[]), Some(FirstStack { low: 0x1_0000, end: 0x20_0000 }));
}

/// A program linked without relocations where the stack usually is has
/// that place (#2652).
#[test]
fn a_stack_makes_way_for_a_program_linked_in_its_place() {
    for x64 in [false, true] {
        let program = (0x10_0000, 0x13_0000);
        let stack = FirstStack::place(Header::default(), x64, false, &[program, HEAP]).unwrap();
        assert_eq!(stack.size(), 0x10_0000);
        assert!(u64::from(stack.low) >= HEAP.1, "{stack:x?}");
    }
}

#[test]
fn a_larger_stack_goes_where_nothing_is() {
    for (x64, large) in [(false, false), (false, true), (true, false)] {
        for size in [0x20_0000, 0x80_0000, 0x1000_0000] {
            let taken = [IMAGE, HEAP, (0x1000_0000, 0x1010_0000), (0x4000_0000, 0x4001_0000)];
            let stack = FirstStack::place(reserving(size), x64, large, &taken).unwrap();
            assert_eq!(u64::from(stack.size()), size, "whole");
            assert_eq!(stack.low % 0x1_0000, 0, "on the allocation granularity");
            assert_eq!(stack.top(), stack.end - 0x100);
            assert!(taken.iter().all(|&(start, end)| u64::from(stack.end) <= start || end <= stack.low.into()), "{stack:x?} on something");
        }
    }
}

#[test]
fn a_32_bit_stack_without_room_is_refused() {
    // 256 MiB free nowhere below 2 GiB.
    let taken: Vec<(u64, u64)> = (1..8).map(|i| (i * 0x1000_0000 + 0x100_0000, i * 0x1000_0000 + 0x200_0000)).collect();
    assert_eq!(FirstStack::place(reserving(0x1000_0000), false, false, &taken), None);
    // A large address aware program's goes above.
    let high = FirstStack::place(reserving(0x1000_0000), false, true, &taken).unwrap();
    assert!(high.low >= 0x8000_0000 && u64::from(high.size()) == 0x1000_0000, "{high:x?}");
}

#[test]
fn a_64_bit_stack_has_256_mib_at_most_and_1_mib_at_least() {
    let most = FirstStack::place(reserving(0x4000_0000_0000), true, false, &[]).unwrap();
    assert_eq!(u64::from(most.size()), MOST_64);
    // No room for it below the larger heap: the linkers' size.
    let none = FirstStack::place(reserving(0x1000_0000), true, false, &[(0x1000_0000, 0x5000_0000)]);
    assert_eq!(none, Some(FirstStack { low: 0x10_0000, end: 0x20_0000 }));
}

#[test]
fn a_program_whose_stack_fits_no_address_space_is_refused_as_on_windows() {
    // Measured (run 52406687978), "CreateProcess: error N".
    for (reserve, x64, error) in [
        (0x6000_0000, false, None),
        (0x7FF0_0000, false, Some(8)),
        (0xC000_0000, false, Some(87)),
        (0xC000_0000, true, None),
        (0x4000_0000_0000, true, None),
        (0x8000_0000_0000, true, Some(87)),
    ] {
        assert_eq!(reserving(reserve).refused(x64), error, "{reserve:#x} x64 {x64}");
    }
}
