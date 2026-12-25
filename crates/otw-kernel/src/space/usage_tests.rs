//! Tests of the host memory an address space holds (#2208): a reservation
//! costs nothing until touched, a discard (decommit) gives the pages back,
//! memory released in the pool goes back to the host, and memory mapped
//! twice counts once.

use unicorn_engine::{Arch, Mode, Unicorn};

use super::super::{AddressSpace, SharedMemory};

/// The host's page size: what the host holds memory in.
fn host_page() -> u64 {
    // SAFETY: reading _SC_PAGESIZE has no preconditions.
    (unsafe { libc::sysconf(libc::_SC_PAGESIZE) }) as u64
}

/// Apart by more than any host page, so each write is a page of its own.
const STRIDE: u64 = 0x10000;

#[test]
fn a_reservation_costs_the_host_nothing_until_its_pages_are_written() {
    let space = AddressSpace::new();
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let mut cursor = space.attach(&mut uc);
    // A V8 pointer compression cage's size.
    let size = 4u64 << 30;
    let memory = SharedMemory::new(size as usize).unwrap();
    assert!(space.map_memory(&mut uc, &mut cursor, 0x10_0000_0000, size, memory, 0));
    let usage = space.host_usage();
    assert_eq!(usage.mapped(), size);
    assert_eq!(usage.resident(), 0, "nothing written: nothing held");
    for page in 0..3 {
        uc.mem_write(0x10_0000_0000 + page * STRIDE, &[1]).unwrap();
    }
    assert_eq!(space.host_usage().resident(), 3 * host_page(), "the pages written, and only those");
}

#[test]
fn a_discard_gives_the_pages_back_and_they_read_as_zeros() {
    let space = AddressSpace::new();
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let mut cursor = space.attach(&mut uc);
    const AT: u64 = 0x2_0000_0000;
    let memory = SharedMemory::new(0x10_0000).unwrap();
    assert!(space.map_memory(&mut uc, &mut cursor, AT, 0x10_0000, memory, 0));
    for page in 0..8 {
        uc.mem_write(AT + page * STRIDE, &[0xAB; 16]).unwrap();
    }
    assert_eq!(space.host_usage().resident(), 8 * host_page());
    // The first four written pages decommitted: the rest kept.
    assert!(space.discard(AT, 4 * STRIDE));
    assert_eq!(space.host_usage().resident(), 4 * host_page(), "the four pages given back");
    let mut bytes = [0xFFu8; 16];
    uc.mem_read(AT + STRIDE, &mut bytes).unwrap();
    assert_eq!(bytes, [0; 16], "a discarded page reads as zeros");
    uc.mem_read(AT + 5 * STRIDE, &mut bytes).unwrap();
    assert_eq!(bytes, [0xAB; 16], "a page past the range keeps what was written");
}

#[test]
fn a_discard_of_part_of_a_page_zeroes_only_that_part() {
    let space = AddressSpace::new();
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let mut cursor = space.attach(&mut uc);
    const AT: u64 = 0x40_0000;
    let memory = SharedMemory::new(0x2_0000).unwrap();
    assert!(space.map_memory(&mut uc, &mut cursor, AT, 0x2_0000, memory, 0));
    uc.mem_write(AT, &[7; 0x100]).unwrap();
    assert!(space.discard(AT + 0x10, 0x20));
    let mut bytes = [0u8; 0x40];
    uc.mem_read(AT, &mut bytes).unwrap();
    assert_eq!(&bytes[..0x10], &[7; 0x10]);
    assert_eq!(&bytes[0x10..0x30], &[0; 0x20]);
    assert_eq!(&bytes[0x30..], &[7; 0x10]);
}

#[test]
fn a_discard_reaching_past_the_mapped_memory_changes_nothing() {
    let space = AddressSpace::new();
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let mut cursor = space.attach(&mut uc);
    const AT: u64 = 0x40_0000;
    let memory = SharedMemory::new(0x1_0000).unwrap();
    assert!(space.map_memory(&mut uc, &mut cursor, AT, 0x1_0000, memory, 0));
    uc.mem_write(AT, &[5; 4]).unwrap();
    assert!(!space.discard(AT, 0x2_0000), "half of it is not mapped");
    let mut bytes = [0u8; 4];
    uc.mem_read(AT, &mut bytes).unwrap();
    assert_eq!(bytes, [5; 4]);
}

#[test]
fn memory_mapped_at_two_addresses_is_held_once() {
    let space = AddressSpace::new();
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let mut cursor = space.attach(&mut uc);
    let memory = SharedMemory::new(0x10_0000).unwrap();
    // A reservation above 4 GiB and its window below (or a section's two
    // views).
    assert!(space.map_memory(&mut uc, &mut cursor, 0x3_4000_0000, 0x10_0000, memory.clone(), 0));
    assert!(space.map_memory(&mut uc, &mut cursor, 0x4000_0000, 0x10_0000, memory, 0));
    for page in 0..5 {
        uc.mem_write(0x4000_0000 + page * STRIDE, &[1]).unwrap();
    }
    let usage = space.host_usage();
    assert_eq!(usage.ranges.len(), 2);
    assert!(usage.ranges.iter().all(|r| r.resident == 5 * host_page()), "each view sees the five pages");
    assert_eq!(usage.resident(), 5 * host_page(), "the memory counted once");
}

#[test]
fn memory_released_in_the_pool_goes_back_to_the_host() {
    let space = AddressSpace::new();
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
    let mut cursor = space.attach(&mut uc);
    const POOL: u64 = 0x1000_0000;
    assert!(space.set_pool(&mut uc, POOL, POOL + 0x400_0000));
    const AT: u64 = POOL + 0x10_0000;
    assert!(space.map(&mut uc, &mut cursor, AT, 0x10_0000));
    for page in 0..6 {
        uc.mem_write(AT + page * STRIDE, &[9]).unwrap();
    }
    let usage = space.host_usage();
    assert_eq!(usage.pool_resident, 6 * host_page());
    assert_eq!(usage.ranges.iter().filter(|r| r.pool).map(|r| r.resident).sum::<u64>(), 6 * host_page());
    // VirtualFree(MEM_RELEASE): the range goes back to the pool.
    assert!(space.unmap(&mut uc, &mut cursor, AT, 0x10_0000));
    assert_eq!(space.host_usage().pool_resident, 0, "released: no longer held for the program");
    // Given out again, it reads as zeros.
    assert!(space.map(&mut uc, &mut cursor, AT, 0x10_0000));
    let mut byte = [0xFFu8];
    uc.mem_read(AT + STRIDE, &mut byte).unwrap();
    assert_eq!(byte, [0]);
}
