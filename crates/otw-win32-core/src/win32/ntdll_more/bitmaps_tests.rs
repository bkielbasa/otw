//! The run-time library's bit maps against Windows' answers to
//! `conf2255 bits`: a map of 60 bits with bits 0-3, 10-11, 32-39 and
//! 42-59 set.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{answer, both, call, status, words, Sparse};
use crate::win32::GuestMemory;

const MAP: u64 = 0x1_0000;
const BITS: u64 = 0x2_0000;
const OUT: u64 = 0x3_0000;

/// The probe's map, as it is before each call.
fn map(m: &mut Sparse) {
    let _ = m.write_bytes_at(MAP, &60u32.to_le_bytes());
    let ptr = m.1 as usize;
    let _ = m.write_bytes_at(MAP + ptr as u64, &BITS.to_le_bytes()[..ptr]);
    let _ = m.write_bytes_at(BITS, &0x0000_0C0Fu32.to_le_bytes());
    let _ = m.write_bytes_at(BITS + 4, &0x0FFF_FCFFu32.to_le_bytes());
}

#[test]
fn bits_are_counted_within_the_maps_size() {
    for (ctx, mut m, windows) in both() {
        map(&mut m);
        assert_eq!(call(&ctx, &mut m, "RtlNumberOfClearBits", &[MAP]).to_string(), answer(windows, "bits RtlNumberOfClearBits"));
        assert_eq!(call(&ctx, &mut m, "RtlNumberOfSetBits", &[MAP]).to_string(), answer(windows, "bits RtlNumberOfSetBits"));
    }
}

#[test]
fn the_most_and_least_significant_bits_of_a_64_bit_value() {
    for (ctx, mut m, windows) in both() {
        for value in [0u64, 1, 0x8000_0000_0000_0000, 0x10000, u64::MAX, 0x1_0000_0000, 6] {
            let line = words(windows, &format!("bits significant {value:016X}"));
            assert_eq!(call(&ctx, &mut m, "RtlFindMostSignificantBit", &[value]) as i8, line[1].parse::<i8>().unwrap(), "{value:#x}");
            assert_eq!(call(&ctx, &mut m, "RtlFindLeastSignificantBit", &[value]) as i8, line[3].parse::<i8>().unwrap(), "{value:#x}");
        }
    }
}

#[test]
fn clear_runs_are_found_in_order_or_longest_first() {
    for (ctx, mut m, windows) in both() {
        map(&mut m);
        let length = call(&ctx, &mut m, "RtlFindLongestRunClear", &[MAP, OUT]) as u32;
        assert_eq!(format!("{length} at {}", m.read_u32(OUT as u32).unwrap()), answer(windows, "bits RtlFindLongestRunClear"));
        for from in [0u64, 4, 5, 10, 30, 40, 42, 59, 60, 100] {
            let length = call(&ctx, &mut m, "RtlFindNextForwardRunClear", &[MAP, from, OUT]) as u32;
            assert_eq!(format!("{length} at {}", m.read_u32(OUT as u32).unwrap()), answer(windows, &format!("bits RtlFindNextForwardRunClear {from}")), "from {from}");
        }
        for (count, longest) in [(2u64, 0u64), (4, 0), (2, 1), (4, 1)] {
            let found = call(&ctx, &mut m, "RtlFindClearRuns", &[MAP, OUT, count, longest]) as u32;
            let mut shown = found.to_string();
            for index in 0..found {
                shown += &format!(" {}+{}", m.read_u32(OUT as u32 + 8 * index).unwrap(), m.read_u32(OUT as u32 + 8 * index + 4).unwrap());
            }
            assert_eq!(shown, answer(windows, &format!("bits RtlFindClearRuns {count} longest={longest}")));
        }
    }
}

#[test]
fn set_bits_are_found_from_the_hint_on_and_cleared() {
    for (ctx, mut m, windows) in both() {
        for (count, hint) in [(2u64, 0u64), (8, 0), (4, 34), (3, 50), (19, 0), (0, 0), (1, 59), (1, 200)] {
            map(&mut m);
            let at = status(&ctx, &mut m, "RtlFindSetBitsAndClear", &[MAP, count, hint]) as i32;
            let shown = format!("{at} map {:08X} {:08X}", m.read_u32(BITS as u32).unwrap(), m.read_u32(BITS as u32 + 4).unwrap());
            assert_eq!(shown, answer(windows, &format!("bits RtlFindSetBitsAndClear {count} hint {hint}")), "{count} from {hint}");
        }
    }
}
