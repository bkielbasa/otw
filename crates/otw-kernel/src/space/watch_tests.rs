//! Watched memory on real engines (#2571): the program's own writes seen
//! through the TLB fill hook, in 32- and 64-bit code, on two CPUs.

use super::super::*;
use crate::memory::PageAccess;
use unicorn_engine::{uc_error, Arch, Mode, RegisterX86 as Reg};

const CODE: u64 = 0x40_0000;
const DATA: u64 = 0x80_0000;
const SIZE: u64 = 0x10000;

// (The same bytes in 32- and 64-bit code: [ebx] or [rbx].)
const WRITE: [u8; 2] = [0x89, 0x03]; // mov [bx], eax
const READ: [u8; 2] = [0x8B, 0x03]; // mov eax, [bx]
const EXCHANGE: [u8; 4] = [0xF0, 0x0F, 0xB1, 0x0B]; // lock cmpxchg [bx], ecx

fn cpu(space: &Arc<AddressSpace>, x64: bool) -> (Unicorn<'static, ()>, Cursor) {
    let mut uc = Unicorn::new(Arch::X86, if x64 { Mode::MODE_64 } else { Mode::MODE_32 }).unwrap();
    assert!(space.install_dep(&mut uc).unwrap().is_some());
    let cursor = space.attach(&mut uc);
    (uc, cursor)
}

/// A process of one CPU with a page of code and `SIZE` of watched data.
fn process(x64: bool) -> (Arc<AddressSpace>, Unicorn<'static, ()>, Cursor) {
    let space = AddressSpace::new();
    space.keep_data_from_running();
    let (mut uc, mut cursor) = cpu(&space, x64);
    assert!(space.map(&mut uc, &mut cursor, CODE, 0x1000));
    assert!(space.map(&mut uc, &mut cursor, DATA, SIZE));
    assert!(space.allow_execute(&mut uc, &mut cursor, CODE, CODE + 0x1000));
    // Written before it is watched: the CPU may write it unseen.
    access(&mut uc, &WRITE, DATA + 0x3000).unwrap();
    assert!(space.watch_writes(&mut uc, &mut cursor, DATA, SIZE));
    (space, uc, cursor)
}

fn access(uc: &mut Unicorn<'_, ()>, code: &[u8], at: u64) -> Result<(), uc_error> {
    uc.mem_write(CODE, code).unwrap();
    let x64 = uc.ctl_get_mode().unwrap() == Mode::MODE_64;
    uc.reg_write(if x64 { Reg::RBX } else { Reg::EBX }, at).unwrap();
    uc.emu_start(CODE, CODE + code.len() as u64, 0, 0)
}

fn written(space: &AddressSpace, uc: &mut Unicorn<'_, ()>, cursor: &mut Cursor, reset: bool) -> Vec<u64> {
    space.written_pages(uc, cursor, DATA, SIZE, usize::MAX, reset).iter().map(|page| (page - DATA) / 0x1000).collect()
}

#[test]
fn the_programs_writes_are_seen_after_every_reset() {
    for x64 in [true, false] {
        let (space, mut uc, mut cursor) = process(x64);
        assert!(written(&space, &mut uc, &mut cursor, false).is_empty());
        // Across two pages, one read first, and one page written twice.
        access(&mut uc, &WRITE, DATA + 0x1FFE).unwrap();
        access(&mut uc, &READ, DATA + 0x5000).unwrap();
        access(&mut uc, &WRITE, DATA + 0x3000).unwrap();
        access(&mut uc, &WRITE, DATA + 0x3008).unwrap();
        assert_eq!(written(&space, &mut uc, &mut cursor, true), [1, 2, 3, 5], "x64 {x64}: a page first read is made");
        access(&mut uc, &READ, DATA + 0x5000).unwrap();
        assert!(written(&space, &mut uc, &mut cursor, false).is_empty(), "x64 {x64}: a read is no write");
        for _ in 0..2 {
            access(&mut uc, &WRITE, DATA + 0x5000).unwrap();
            access(&mut uc, &EXCHANGE, DATA + 0x3000).unwrap();
            assert_eq!(written(&space, &mut uc, &mut cursor, true), [3, 5], "x64 {x64}");
        }
    }
}

#[test]
fn a_write_that_faults_is_not_seen_and_one_after_is() {
    for x64 in [true, false] {
        let (space, mut uc, mut cursor) = process(x64);
        assert!(space.set_access(&mut uc, &mut cursor, DATA + 0x1000, 0x1000, PageAccess::ReadOnly));
        assert_eq!(access(&mut uc, &WRITE, DATA + 0x1000), Err(uc_error::WRITE_PROT));
        assert!(written(&space, &mut uc, &mut cursor, false).is_empty(), "x64 {x64}");
        assert!(space.set_access(&mut uc, &mut cursor, DATA + 0x1000, 0x1000, PageAccess::ReadWrite));
        access(&mut uc, &WRITE, DATA + 0x1000).unwrap();
        assert_eq!(written(&space, &mut uc, &mut cursor, false), [1], "x64 {x64}");
    }
}

#[test]
fn every_cpu_of_the_process_is_seen_and_reset() {
    let (space, mut first, mut cursor) = process(true);
    let (mut second, mut other) = cpu(&space, true);
    access(&mut second, &WRITE, DATA + 0x1000).unwrap();
    assert_eq!(written(&space, &mut first, &mut cursor, true), [1]);
    // The second CPU had written the page freely: before it runs on, it
    // takes the reset.
    space.sync(&mut second, &mut other);
    access(&mut second, &WRITE, DATA + 0x1000).unwrap();
    access(&mut first, &WRITE, DATA + 0x2000).unwrap();
    assert_eq!(written(&space, &mut first, &mut cursor, true), [1, 2]);
    space.detach(other);
}

#[test]
fn otws_own_writes_are_noted_and_given_up_memory_is_not_written() {
    let (space, mut uc, mut cursor) = process(true);
    space.note_write(DATA + 0x0FFF, 2);
    assert_eq!(space.compare_exchange_u32(DATA + 0x4000, 0, 1), Some(Ok(0)));
    assert_eq!(written(&space, &mut uc, &mut cursor, false), [0, 1, 4]);
    access(&mut uc, &WRITE, DATA + 0x6000).unwrap();
    space.lose_written(&mut uc, &mut cursor, DATA + 0x4000, 0x4000);
    assert_eq!(written(&space, &mut uc, &mut cursor, true), [0, 1]);
    access(&mut uc, &WRITE, DATA + 0x6000).unwrap();
    assert_eq!(written(&space, &mut uc, &mut cursor, true), [6], "written again once made again");
}

#[test]
fn memory_at_two_addresses_is_written_at_both() {
    const HIGH: u64 = 0x2_0000_0000;
    let (space, mut uc, mut cursor) = process(true);
    let memory = SharedMemory::new(0x4000).unwrap();
    assert!(space.watch_writes(&mut uc, &mut cursor, HIGH, 0x1_0000_0000));
    assert!(space.map_memory(&mut uc, &mut cursor, HIGH, 0x4000, memory.clone(), 0));
    assert!(space.map_memory(&mut uc, &mut cursor, 0x70_0000, 0x4000, memory, 0));
    space.watch_alias(0x70_0000, 0x4000, HIGH);
    access(&mut uc, &WRITE, HIGH + 0x1000).unwrap();
    access(&mut uc, &WRITE, 0x70_2000).unwrap();
    assert_eq!(space.written_pages(&mut uc, &mut cursor, HIGH, 0x1_0000_0000, 9, true), [HIGH + 0x1000, HIGH + 0x2000]);
    access(&mut uc, &WRITE, 0x70_1000).unwrap();
    assert_eq!(space.written_pages(&mut uc, &mut cursor, HIGH, 0x1_0000_0000, 9, true), [HIGH + 0x1000]);
}

#[test]
fn released_memory_is_watched_no_longer_and_without_the_hook_none_is() {
    let (space, mut uc, mut cursor) = process(true);
    access(&mut uc, &WRITE, DATA).unwrap();
    space.end_watch(DATA);
    assert!(written(&space, &mut uc, &mut cursor, false).is_empty());
    access(&mut uc, &WRITE, DATA + 0x1000).unwrap();
    assert!(space.watch_writes(&mut uc, &mut cursor, DATA, SIZE));
    assert!(written(&space, &mut uc, &mut cursor, false).is_empty(), "nothing of before");
    // A program started with DEP off: its CPU cannot say.
    let plain = AddressSpace::new();
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
    let mut cursor = plain.attach(&mut uc);
    assert!(!plain.watch_writes(&mut uc, &mut cursor, DATA, SIZE));
}
