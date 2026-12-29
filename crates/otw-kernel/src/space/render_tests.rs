//! What one more mapping costs a CPU whose map has many (#2905): Unicorn
//! renders its flat view of the memory map anew each time, and moved
//! every range of it for every region. Electron's browser process maps
//! thousands of pieces, one per commit; its start took so long that the
//! children gave up waiting for its answer. Counted in ranges moved, not
//! in time.

use super::*;
use unicorn_engine::{Arch, Mode};

unsafe extern "C" {
    fn otw_mem_moves(uc: *mut std::ffi::c_void) -> u64;
}

const REGIONS: u64 = 300;
const SIZE: u64 = 0x1000;
/// Apart, so that no two regions are neighbours.
const STEP: u64 = 0x3000;
const BASE: u64 = 0x1_0000_0000;

fn moves(uc: &Unicorn<'_, ()>) -> u64 {
    // SAFETY: the engine is open; the count is a plain field.
    unsafe { otw_mem_moves(uc.get_handle() as *mut std::ffi::c_void) }
}

/// The places 0..REGIONS in the orders programs map in: rising (a heap
/// that grows), falling, and here and there (277 shares no factor with
/// 300).
fn orders() -> [(&'static str, Vec<u64>); 3] {
    [("rising", (0..REGIONS).collect()), ("falling", (0..REGIONS).rev().collect()), ("mixed", (0..REGIONS).map(|n| n * 277 % REGIONS).collect())]
}

#[test]
fn a_mapping_moves_no_range_of_the_others_whatever_order_they_came_in() {
    for (order, places) in orders() {
        let space = AddressSpace::new();
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let mut cursor = space.attach(&mut uc);
        let memory = SharedMemory::new((REGIONS * SIZE) as usize).unwrap();
        let before = (map_work(&uc).0, moves(&uc));
        for &place in &places {
            assert!(space.map_memory(&mut uc, &mut cursor, BASE + place * STEP, SIZE, memory.clone(), (place * SIZE) as usize));
        }
        assert_eq!(map_work(&uc).0 - before.0, REGIONS, "{order}: one rendering for each mapping");
        assert_eq!(moves(&uc) - before.1, 0, "{order}: ranges moved");
    }
}

/// Rendered in the order of their addresses, the regions are where they
/// were mapped, what lies between them is not mapped, and one unmapped or
/// cut in two leaves the others.
#[test]
fn the_map_is_the_same_whatever_order_its_regions_came_in() {
    for (order, places) in orders() {
        let space = AddressSpace::new();
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let mut cursor = space.attach(&mut uc);
        let memory = SharedMemory::new((REGIONS * SIZE) as usize).unwrap();
        for &place in &places {
            assert!(space.map_memory(&mut uc, &mut cursor, BASE + place * STEP, SIZE, memory.clone(), (place * SIZE) as usize));
        }
        for place in 0..REGIONS {
            uc.mem_write(BASE + place * STEP, &(place as u32 + 1).to_le_bytes()).unwrap();
        }
        let three = SharedMemory::new(3 * SIZE as usize).unwrap();
        let far = BASE + 2 * REGIONS * STEP;
        assert!(space.map_memory(&mut uc, &mut cursor, far, 3 * SIZE, three, 0));
        assert!(space.unmap(&mut uc, &mut cursor, far + SIZE, SIZE));
        assert!(space.unmap(&mut uc, &mut cursor, BASE + 7 * STEP, SIZE));
        let mapped = |at: u64| uc.mem_read(at, &mut [0u8; 4]).is_ok();
        assert_eq!([mapped(far), mapped(far + SIZE), mapped(far + 2 * SIZE)], [true, false, true], "{order}");
        for place in 0..REGIONS {
            let at = BASE + place * STEP;
            let mut seen = [0u8; 4];
            let read = uc.mem_read(at, &mut seen).is_ok();
            assert_eq!((read, u32::from_le_bytes(seen)), if place == 7 { (false, 0) } else { (true, place as u32 + 1) }, "{order}: region {place}");
            assert!(!mapped(at + SIZE), "{order}: after region {place}");
        }
    }
}
