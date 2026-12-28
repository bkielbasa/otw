//! The record and two CPUs' engines stay in step (#2416), and a change an
//! engine refuses is noted.

use super::super::*;
use super::*;
use unicorn_engine::{Arch, Mode};

const START: u64 = 0x4000_0000;
const END: u64 = 0x4800_0000;

/// An address space with a pool and two CPUs.
fn two_cpus() -> (Arc<AddressSpace>, Unicorn<'static, ()>, Cursor, Unicorn<'static, ()>, Cursor) {
    let space = AddressSpace::new();
    let mut first = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let mut second = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let cursor = space.attach(&mut first);
    assert!(space.set_pool(&mut first, START, END));
    let other = space.attach(&mut second);
    (space, first, cursor, second, other)
}

/// Every page the record maps in `[from, to)` is mapped in the engine.
fn assert_in_step(space: &AddressSpace, uc: &Unicorn<'_, ()>, cursor: Cursor, from: u64, to: u64, what: &str) {
    for page in (from..to).step_by(0x1000) {
        if space.contains(page) {
            assert!(space.engine_maps(uc, Some(cursor), page), "{what}: {page:#x} is mapped in the record, not in the engine");
        }
    }
}

fn refusals(space: &AddressSpace, cursor: Cursor) -> Vec<Event> {
    space.lock().trail.of(cursor.0).into_iter().filter(|event| event.error.is_some()).collect()
}

#[test]
fn a_change_the_engine_refuses_is_noted_with_its_error() {
    let (space, mut first, mut cursor, mut second, mut other) = two_cpus();
    const VIEW: u64 = 0x1_0000_0000;
    // The second CPU's engine has something there the record knows
    // nothing of: the view's map is refused there.
    second.mem_map(VIEW + 0x1000, 0x1000, Prot::ALL).unwrap();
    let memory = SharedMemory::new(0x4000).unwrap();
    assert!(space.map_memory(&mut first, &mut cursor, VIEW, 0x4000, memory, 0));
    space.sync(&mut second, &mut other);
    let refused = refusals(&space, other);
    assert_eq!(refused.len(), 1);
    assert_eq!((refused[0].step, refused[0].start, refused[0].end, refused[0].own), (Step::Map, VIEW, VIEW + 0x4000, false));
    assert_eq!(refused[0].error, Some(unicorn_engine::uc_error::MAP));
    assert!(refusals(&space, cursor).is_empty());
    // The fault hook's question: the record maps it, that engine does not.
    assert!(space.contains(VIEW));
    assert!(space.engine_maps(&first, Some(cursor), VIEW));
    assert!(!space.engine_maps(&second, Some(other), VIEW));
    assert!(space.engine_maps(&second, Some(other), START), "the pool is mapped");
}

#[test]
fn the_trail_keeps_a_cpus_last_changes_and_goes_with_the_cpu() {
    let (space, mut first, mut cursor, mut second, mut other) = two_cpus();
    for i in 0..100u64 {
        assert!(space.map(&mut first, &mut cursor, START + i * 0x1000, 0x1000));
    }
    let memory = SharedMemory::new(0x1000).unwrap();
    assert!(space.map_memory(&mut first, &mut cursor, START + 0x100_0000, 0x1000, memory, 0));
    space.sync(&mut second, &mut other);
    let mine = space.lock().trail.of(cursor.0);
    assert_eq!(mine.len(), 48, "a ring");
    let last: Vec<Step> = mine[45..].iter().map(|event| event.step).collect();
    assert_eq!(last, [Step::Given, Step::Unmap, Step::Map], "pool memory given out, the hole cut, the view mapped");
    let theirs = space.lock().trail.of(other.0);
    assert_eq!(theirs.iter().map(|event| (event.step, event.own)).collect::<Vec<_>>(), [(Step::Unmap, false), (Step::Map, false)]);
    assert_eq!(theirs[0].number + 1, theirs[1].number, "the changes' numbers in the log");
    assert_eq!(format!("{}", theirs[1]), format!("#{} map {:#x}..{:#x} (another CPU's)", theirs[1].number, START + 0x100_0000, START + 0x100_1000));
    space.detach(other);
    assert!(space.lock().trail.of(other.0).is_empty());
}

#[test]
fn the_reports_say_what_the_record_and_the_engine_hold_there() {
    let (space, mut first, mut cursor, _second, _other) = two_cpus();
    assert!(space.map(&mut first, &mut cursor, START + 0x1000, 0x2000));
    let memory = SharedMemory::new(0x1000).unwrap();
    assert!(space.map_memory(&mut first, &mut cursor, START + 0x4000, 0x1000, memory, 0));
    let record = space.lock().record_near(START, START + 0x8000);
    assert_eq!(
        record,
        format!(
            "pool {START:#x}..{END:#x}; mapped {:#x}..{:#x} pool memory; mapped {:#x}..{:#x} other memory; hole {:#x}..{:#x}",
            START + 0x1000,
            START + 0x3000,
            START + 0x4000,
            START + 0x5000,
            START + 0x4000,
            START + 0x5000
        )
    );
    let engine = engine_near(&first, START + 0x4000, START + 0x5000);
    assert_eq!(
        engine,
        format!("4 regions; {START:#x}..{:#x} prot 7; {:#x}..{:#x} prot 7; {:#x}..{:#x} prot 7; {:#x}..{END:#x} prot 7", START + 0x4000, START + 0x4000, START + 0x5000, START + 0x5000, START + (64 << 20), START + (64 << 20))
    );
}

/// What Firefox did (#2416, the trace of a run that ended with Unicorn's
/// MAP error): one thread reserved 64 MiB of the pool and replaced its
/// first megabyte with a view (the low alias of a commit above 4 GiB);
/// another thread released the 64 MiB; later 2 MiB of them were given
/// out again, by the record alone, and touched.
///   cpu 24: #4199 pool given out 0x86d00000..0x8ad00000 (own)
///   cpu 24: #4200 pool given back 0x86d00000..0x86e00000 (own)
///   cpu 24: #4200 unmap 0x86d00000..0x86e00000 (own)
///   cpu 24: #4201 map 0x86d00000..0x86e00000 (own)
///   cpu 64: #4875 unmap 0x86d00000..0x8ad00000 (own)
///   cpu 64: #4876 map 0x86d00000..0x86e00000 (own)
///   cpu 64: #6144 pool given out 0x86f00000..0x87100000 (own)
///   cpu 64: 0x86f00000 is mapped in the record and not in the engine
#[test]
fn a_reservation_released_whose_start_a_view_replaced_leaves_the_pool_mapped_in_every_cpu() {
    const POOL: u64 = 0x8000_0000;
    const POOL_END: u64 = 0x9000_0000;
    const AT: u64 = 0x86d0_0000;
    const MIB: u64 = 1 << 20;
    let space = AddressSpace::new();
    let mut first = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let mut second = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let mut reserving = space.attach(&mut first);
    assert!(space.set_pool(&mut first, POOL, POOL_END));
    let mut releasing = space.attach(&mut second);
    let before: Vec<(u64, u64)> = second.mem_regions().unwrap().iter().map(|r| (r.begin, r.end)).collect();

    assert!(space.map(&mut first, &mut reserving, AT, 64 * MIB));
    assert!(space.unmap(&mut first, &mut reserving, AT, MIB));
    let view = SharedMemory::new(MIB as usize).unwrap();
    assert!(space.map_memory(&mut first, &mut reserving, AT, MIB, view, 0));
    space.sync(&mut second, &mut releasing);
    assert!(space.unmap(&mut second, &mut releasing, AT, 64 * MIB));
    assert!(!space.overlaps(AT, 64 * MIB));
    space.sync(&mut first, &mut reserving);
    assert!(space.map(&mut second, &mut releasing, AT + 2 * MIB, 2 * MIB));
    space.sync(&mut first, &mut reserving);

    for (uc, cpu) in [(&mut first, reserving), (&mut second, releasing)] {
        assert_in_step(&space, uc, cpu, AT, AT + 64 * MIB, "the 2 MiB given out again");
        // The fault hook's answer is true: the write goes through.
        uc.mem_write(AT + 2 * MIB, b"again").unwrap();
        assert!(refusals(&space, cpu).is_empty(), "{:?}", refusals(&space, cpu));
        // The whole pool is mapped, as before the reservation.
        let mut at = POOL;
        let mut regions: Vec<(u64, u64)> = uc.mem_regions().unwrap().iter().map(|r| (r.begin, r.end)).collect();
        regions.sort_unstable();
        for (begin, last) in regions {
            assert_eq!(begin, at, "no gap in the pool");
            at = last + 1;
        }
        assert_eq!(at, POOL_END);
    }
    assert_eq!(before.len(), 4, "64 MiB pieces");
    let mut seen = [0u8; 5];
    first.mem_read(AT + 2 * MIB, &mut seen).unwrap();
    assert_eq!(&seen, b"again", "one memory in both CPUs");
    assert!(space.lock().holes.is_empty());
}

#[test]
fn a_hole_filled_in_part_keeps_its_other_parts() {
    let mut inner = Inner::default();
    inner.holes.insert(0x1000, 0x4000);
    inner.holes.insert(0x8000, 0x1000);
    inner.holes.insert(0xA000, 0x2000);
    assert_eq!(inner.fill_holes(0x2000, 0xB000), [(0x2000, 0x5000), (0x8000, 0x9000), (0xA000, 0xB000)]);
    assert_eq!(inner.holes.iter().map(|(&s, &n)| (s, n)).collect::<Vec<_>>(), [(0x1000, 0x1000), (0xB000, 0x1000)]);
    assert!(inner.fill_holes(0x5000, 0x8000).is_empty());
    assert_eq!(inner.fill_holes(0, 0x1_0000), [(0x1000, 0x2000), (0xB000, 0xC000)]);
    assert!(inner.holes.is_empty());
}

/// A range unmapped that holds pool memory beside a view: the pool
/// memory is still every engine's, and is given out again.
#[test]
fn pool_memory_unmapped_with_a_view_beside_it_stays_mapped_in_every_cpu() {
    let (space, mut first, mut cursor, mut second, mut other) = two_cpus();
    const AT: u64 = START + 0x10_0000;
    assert!(space.map(&mut first, &mut cursor, AT, 0x1_0000));
    let memory = SharedMemory::new(0x1_0000).unwrap();
    assert!(space.map_memory(&mut first, &mut cursor, AT + 0x1_0000, 0x1_0000, memory, 0));
    space.sync(&mut second, &mut other);
    assert!(space.unmap(&mut first, &mut cursor, AT, 0x2_0000));
    assert!(space.map(&mut first, &mut cursor, AT, 0x2_0000));
    first.mem_write(AT + 0x1_8000, b"pool").unwrap();
    space.sync(&mut second, &mut other);
    for (uc, cpu) in [(&first, cursor), (&second, other)] {
        assert_in_step(&space, uc, cpu, AT - 0x1000, AT + 0x2_1000, "after the unmap");
        let mut seen = [0u8; 4];
        uc.mem_read(AT + 0x1_8000, &mut seen).unwrap();
        assert_eq!(&seen, b"pool");
        assert!(refusals(&space, cpu).is_empty(), "{:?}", refusals(&space, cpu));
    }
}

/// Part of a view unmapped: the rest of the view stays, the part goes
/// back to the pool in every engine.
#[test]
fn part_of_a_view_unmapped_goes_back_to_the_pool_in_every_cpu() {
    for (cut, size) in [(0u64, 0x8000u64), (0x8000, 0x8000), (0x4000, 0x4000)] {
        let (space, mut first, mut cursor, mut second, mut other) = two_cpus();
        const AT: u64 = START + 0x20_0000;
        let memory = SharedMemory::new(0x1_0000).unwrap();
        assert!(space.map_memory(&mut first, &mut cursor, AT, 0x1_0000, memory, 0));
        first.mem_write(AT, &[0x77; 0x1_0000]).unwrap();
        space.sync(&mut second, &mut other);
        assert!(space.unmap(&mut first, &mut cursor, AT + cut, size));
        assert!(space.map(&mut first, &mut cursor, AT + cut, size), "cut {cut:#x}");
        first.mem_write(AT + cut, b"new").unwrap();
        space.sync(&mut second, &mut other);
        for (uc, cpu) in [(&first, cursor), (&second, other)] {
            assert_in_step(&space, uc, cpu, AT - 0x1000, AT + 0x1_1000, "after the cut");
            let mut seen = [0u8; 3];
            uc.mem_read(AT + cut, &mut seen).unwrap();
            assert_eq!(&seen, b"new", "cut {cut:#x}");
            let rest = if cut == 0 { AT + size } else { AT };
            uc.mem_read(rest, &mut seen).unwrap();
            assert_eq!(seen, [0x77; 3], "the rest of the view, cut {cut:#x}");
            assert!(refusals(&space, cpu).is_empty(), "cut {cut:#x}: {:?}", refusals(&space, cpu));
        }
    }
}
