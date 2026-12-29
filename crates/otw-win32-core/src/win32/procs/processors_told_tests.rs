//! How many processors NtQuerySystemInformation tells a program of on a
//! machine with more than one group's (#2293).

use super::*;

#[test]
fn a_program_is_told_of_one_groups_processors() {
    let told = |ptr| [1, 8, 32, 33, 64, 100, 256].map(|cpus| processors_told(cpus, ptr));
    assert_eq!(told(8), [1, 8, 32, 33, 64, 64, 64]);
    assert_eq!(told(4), [1, 8, 32, 32, 32, 32, 32], "a mask has 32 bits");
    assert_eq!(processors_told(0, 8), 1);
}

#[test]
fn and_gets_the_times_of_those() {
    let each: Vec<(u64, u64, u64)> = (0..100).map(|n| (n, 1000 + n, 2000 + n)).collect();
    let bytes = processor_performance(&each, 8);
    assert_eq!((bytes.len(), processor_performance(&each, 4).len()), (64 * 48, 32 * 48));
    let values: Vec<u64> = bytes[63 * 48..].chunks(8).map(|value| u64::from_le_bytes(value.try_into().unwrap())).collect();
    assert_eq!(values, [63, 1063, 2063, 0, 0, 0]);
}
