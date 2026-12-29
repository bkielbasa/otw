//! Reservations above 4 GiB that name no address stay clear of a program
//! linked up there (#2652).

use super::slot_past;

const GIB: u64 = 1 << 30;

#[test]
fn a_reservation_goes_past_the_program() {
    // Free Pascal's place, and one far up.
    let program = |high: u64| Some((high, high + (4 * GIB)));
    assert_eq!(slot_past(1, 0x1_0000, program(0x1_0000_0000)), 3);
    assert_eq!(slot_past(1, 0x1_0000, program(0x1_4000_0000)), 3);
    assert_eq!(slot_past(1, 0x1_0000, None), 1);
    assert_eq!(slot_past(1, 0x1_0000, program(0x7FF6_0000_0000)), 1, "out of the way");
    assert_eq!(slot_past(3, 0x1_0000, program(0x1_0000_0000)), 3, "past it already");
}

#[test]
fn a_large_reservation_does_not_reach_the_program() {
    // Wherever in its slot it starts (its low half is its window's).
    for size in [0x1_0000, 4 * GIB, 64 * GIB] {
        for high in [0x1_0000_0000u64, 0x4_0000_0000, 0x8_4000_0000] {
            let slot = slot_past(1, size, Some((high, high + 0x2000_0000)));
            let (first, last) = (slot << 32, (slot << 32) + 0xFFFF_0000 + size);
            assert!(last <= high || first >= high + 0x2000_0000, "{size:#x} at slot {slot}, the program at {high:#x}");
        }
    }
}
