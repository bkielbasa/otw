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

/// The rights of the region of `uc` that has `address` (bits of `Prot`).
fn rights(uc: &Unicorn<'_, ()>, address: u64) -> Option<u32> {
    uc.mem_regions().unwrap().iter().find(|region| (region.begin..=region.end).contains(&address)).map(|region| region.perms)
}

/// A new thread's CPU gets what is mapped and the rights of it in one
/// rendering, not one more for each range with rights of its own: 300 DLLs
/// have a thousand of those, a rendering each took over a second, and the
/// process's other CPUs waited for the record meanwhile (#2860, Shotcut).
#[test]
fn a_cpu_attached_renders_its_map_once_however_many_ranges_have_rights_of_their_own() {
    use crate::memory::PageAccess;
    let space = AddressSpace::new();
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let mut cursor = space.attach(&mut uc);
    let memory = SharedMemory::new((REGIONS * 3 * SIZE) as usize).unwrap();
    let whole = |place: u64| BASE + place * 2 * STEP;
    for place in 0..REGIONS {
        assert!(space.map_memory(&mut uc, &mut cursor, whole(place), 3 * SIZE, memory.clone(), (place * 3 * SIZE) as usize));
        // The page in the middle: each region is cut in three.
        let access = if place % 2 == 0 { PageAccess::ReadOnly } else { PageAccess::NoAccess };
        let before = map_work(&uc).0;
        assert!(space.set_access(&mut uc, &mut cursor, whole(place) + SIZE, SIZE, access));
        assert_eq!(map_work(&uc).0 - before, 1, "one rendering for a region cut in three");
    }
    let mut other = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let before = map_work(&other);
    let _cursor = space.attach(&mut other);
    let after = map_work(&other);
    assert_eq!(after.0 - before.0, 1, "one rendering for all of them");
    // Each part mapped once, as it is to be. (Placing a region looks at
    // those there already; cut out of whole regions afterwards, the parts
    // took 300 mappings more, and as many unmappings.)
    let parts = 3 * REGIONS;
    assert!(after.1 - before.1 <= parts * (parts + 10) / 2, "{} regions looked at to place {parts}", after.1 - before.1);
    for place in 0..REGIONS {
        let middle = if place % 2 == 0 { Prot::READ.0 | Prot::EXEC.0 } else { Prot::NONE.0 };
        for (page, expected) in [(0, Prot::ALL.0), (1, middle), (2, Prot::ALL.0)] {
            let at = whole(place) + page * SIZE;
            assert_eq!([rights(&uc, at), rights(&other, at)], [Some(expected); 2], "region {place}, page {page}");
        }
    }
}

/// The parts of a range by the rights in it: a range of rights that
/// reaches in from before, one that reaches out, those between.
#[test]
fn a_range_is_split_where_the_rights_in_it_change() {
    let mut inner = Inner::default();
    let (all, read) = (Prot::ALL.0, Prot::READ.0);
    let parts = |inner: &Inner, start: u64, end: u64| -> Vec<(u64, u64, u32)> {
        inner.by_rights(start, end, Prot::ALL).into_iter().map(|(from, to, prot)| (from, to, prot.0)).collect()
    };
    assert_eq!(parts(&inner, 0x1000, 0x9000), [(0x1000, 0x9000, all)]);
    inner.restrict(0x0000, 0x2000, Some(read));
    inner.restrict(0x4000, 0x5000, Some(0));
    inner.restrict(0x5000, 0x6000, Some(read));
    inner.restrict(0x8000, 0xA000, Some(0));
    assert_eq!(
        parts(&inner, 0x1000, 0x9000),
        [(0x1000, 0x2000, read), (0x2000, 0x4000, all), (0x4000, 0x5000, 0), (0x5000, 0x6000, read), (0x6000, 0x8000, all), (0x8000, 0x9000, 0)]
    );
    // One that ends where it begins, or begins where it ends, is not its.
    assert_eq!(parts(&inner, 0x2000, 0x4000), [(0x2000, 0x4000, all)]);
    assert_eq!(parts(&inner, 0x8800, 0x9000), [(0x8800, 0x9000, 0)]);
    assert_eq!(parts(&inner, 0x9000, 0x9000), []);
}

/// A CPU attached gets the pool so too: its pieces, the rights in them,
/// across the places it is cut at anyway, and the memory behind each part
/// the one the first CPU has there.
#[test]
fn a_cpu_attached_has_the_pools_memory_and_rights() {
    use crate::memory::PageAccess;
    const START: u64 = 0x1000_0000;
    let space = AddressSpace::new();
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let mut cursor = space.attach(&mut uc);
    assert!(space.set_pool(&mut uc, START, START + 2 * POOL_REGION));
    let cut = START + POOL_REGION;
    assert!(space.set_access(&mut uc, &mut cursor, cut - 2 * SIZE, 4 * SIZE, PageAccess::ReadOnly));
    let places = [START, cut - 3 * SIZE, cut - SIZE, cut, cut + 2 * SIZE];
    for (index, &at) in places.iter().enumerate() {
        uc.mem_write(at, &[index as u8 + 1]).unwrap();
    }
    let mut other = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let _cursor = space.attach(&mut other);
    let read_only = Prot::READ.0 | Prot::EXEC.0;
    for (index, &at) in places.iter().enumerate() {
        let mut seen = [0u8];
        other.mem_read(at, &mut seen).unwrap();
        assert_eq!(seen, [index as u8 + 1], "{at:#x}");
        let expected = if index == 2 || index == 3 { read_only } else { Prot::ALL.0 };
        assert_eq!([rights(&uc, at), rights(&other, at)], [Some(expected); 2], "{at:#x}");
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
