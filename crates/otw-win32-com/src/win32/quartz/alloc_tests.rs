//! The probe's round alloc (run 52491452954), step by step.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::test_support::*;
use super::*;

const P: u64 = AT + 0x200;
const Q: u64 = AT + 0x240;

fn allocator(world: &mut World) -> u64 {
    world.create("1E651CC0-B199-11D0-8212-00C04FC32C45", 0, "379A0CF0-C1DE-11D2-ABF5-00A0C905F375").unwrap()
}

/// SetProperties, and what it says it took.
fn set(world: &mut World, a: u64, wanted: [i32; 4]) -> (u32, [i32; 4]) {
    for (index, number) in wanted.iter().enumerate() {
        world.put_u32(P + 4 * index as u64, *number as u32);
        world.put_u32(Q + 4 * index as u64, 77);
    }
    let hr = world.call(a, Iface::Allocator, "SetProperties", &[P, Q]);
    (hr, [0, 1, 2, 3].map(|index| world.u32(Q + 4 * index) as i32))
}

fn get(world: &mut World, a: u64, flags: u32) -> Result<u64, u32> {
    world.put_u64(AT + 0x50, 77);
    match world.call(a, Iface::Allocator, "GetBuffer", &[AT + 0x50, 0, 0, u64::from(flags)]) {
        S_OK => Ok(world.ptr_at(AT + 0x50)),
        hr => {
            assert_eq!(world.ptr_at(AT + 0x50), 0);
            Err(hr)
        }
    }
}

fn release(world: &mut World, sample: u64) -> u32 {
    world.call(sample, Iface::Sample, "Release", &[])
}

#[test]
fn the_properties_are_taken_and_refused_as_on_windows() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut world = World::new(&ctx, ptr);
        let a = allocator(&mut world);
        assert_eq!(get(&mut world, a, 0), Err(VFW_E_NOT_COMMITTED));
        assert_eq!(world.call(a, Iface::Allocator, "Commit", &[]), VFW_E_SIZENOTSET);
        assert_eq!(world.call(a, Iface::Allocator, "Decommit", &[]), S_OK);
        assert_eq!(set(&mut world, a, [2, 100, 0, 0]), (VFW_E_BADALIGN, [0; 4]));
        for (wanted, taken) in [
            ([2, 100, 3, 0], [2, 102, 3, 0]),
            ([0, 100, 1, 0], [0, 100, 1, 0]),
            ([2, 0, 1, 0], [2, 0, 1, 0]),
            ([-1, 100, 1, 0], [-1, 100, 1, 0]),
            ([2, 100, 1, 8], [2, 100, 1, 8]),
            ([2, 100, 16, 8], [2, 104, 16, 8]),
        ] {
            assert_eq!(set(&mut world, a, wanted), (S_OK, taken));
        }
        for empty in [[0, 100, 1, 0], [2, 0, 1, 0]] {
            set(&mut world, a, empty);
            assert_eq!(world.call(a, Iface::Allocator, "Commit", &[]), VFW_E_SIZENOTSET);
        }
    }
}

#[test]
fn buffers_go_round_and_wake_who_waits() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut world = World::new(&ctx, ptr);
        let a = allocator(&mut world);
        set(&mut world, a, [2, 100, 16, 8]);
        assert_eq!(world.call(a, Iface::Allocator, "Commit", &[]), S_OK);
        assert_eq!(world.call(a, Iface::Allocator, "Commit", &[]), S_OK);
        assert_eq!(set(&mut world, a, [3, 100, 1, 0]), (VFW_E_ALREADY_COMMITTED, [0; 4]));
        let (one, two) = (get(&mut world, a, 0).unwrap(), get(&mut world, a, 0).unwrap());
        let data = [one, two].map(|sample| {
            assert_eq!(world.call(sample, Iface::Sample, "GetPointer", &[AT + 0x50]), S_OK);
            world.ptr_at(AT + 0x50)
        });
        assert!(data[0].abs_diff(data[1]) >= 104 + 8);
        assert_eq!(data.map(|at| at % 16), [8, 8], "the prefix is at the alignment");
        assert_eq!(get(&mut world, a, NO_WAIT), Err(VFW_E_TIMEOUT));
        // Another thread lets one go while this one waits.
        world.waiting = Some(Box::new(move |world| assert_eq!(release(world, one), 0)));
        assert_eq!(get(&mut world, a, 0), Ok(one));
        assert_eq!(world.waits, 1);
        // Another decommits.
        world.waiting = Some(Box::new(move |world| assert_eq!(world.call(a, Iface::Allocator, "Decommit", &[]), S_OK)));
        assert_eq!(get(&mut world, a, 0), Err(VFW_E_NOT_COMMITTED));
        world.waiting = None;
        assert_eq!(set(&mut world, a, [3, 100, 1, 0]), (VFW_E_BUFFERS_OUTSTANDING, [0; 4]));
        assert_eq!((release(&mut world, one), release(&mut world, two)), (0, 0));
        assert_eq!(set(&mut world, a, [3, 100, 1, 0]), (S_OK, [3, 100, 1, 0]));
        world.call(a, Iface::Allocator, "Commit", &[]);
        let sample = get(&mut world, a, 0).unwrap();
        assert_eq!(world.call(a, Iface::Allocator, "GetFreeCount", &[AT + 0x50]), S_OK);
        assert_eq!(world.u32(AT + 0x50), 2);
        // The sample holds its allocator.
        assert_eq!(world.call(a, Iface::Allocator, "Release", &[]), 1);
        assert_eq!(release(&mut world, sample), 0);
        assert!(ctx.shared.borrow().ext.get::<State>().objects.is_empty());
        assert!(world.events.is_empty());
    }
}

#[test]
fn a_sample_keeps_what_it_is_given() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut world = World::new(&ctx, ptr);
        let a = allocator(&mut world);
        set(&mut world, a, [1, 100, 1, 0]);
        world.call(a, Iface::Allocator, "Commit", &[]);
        let s = get(&mut world, a, 0).unwrap();
        let (x, y) = (AT + 0x50, AT + 0x58);
        let mut on = |method: &str, args: &[u64]| world.call(s, Iface::Sample, method, args);
        assert_eq!(on("GetTime", &[x, y]), VFW_E_SAMPLE_TIME_NOT_SET);
        assert_eq!(on("GetMediaTime", &[x, y]), VFW_E_MEDIA_TIME_NOT_SET);
        assert_eq!([on("IsSyncPoint", &[]), on("IsPreroll", &[]), on("IsDiscontinuity", &[])], [S_FALSE; 3]);
        assert_eq!((on("GetSize", &[]), on("GetActualDataLength", &[])), (100, 100));
        assert_eq!(on("SetActualDataLength", &[101]), VFW_E_BUFFER_OVERFLOW);
        assert_eq!(on("SetActualDataLength", &[10]), S_OK);
        assert_eq!(on("GetActualDataLength", &[]), 10);
        assert_eq!(on("GetMediaType", &[x]), S_FALSE);
        world.put_u64(x, 1000);
        world.put_u64(y, 2000);
        assert_eq!(world.call(s, Iface::Sample, "SetTime", &[x, 0]), S_OK);
        assert_eq!(world.call(s, Iface::Sample, "GetTime", &[x, y]), VFW_S_NO_STOP_TIME);
        assert_eq!((world.u64(x), world.u64(y)), (1000, 1001));
        world.put_u64(y, 2000);
        for (method, args) in [("SetTime", &[x, y][..]), ("SetMediaTime", &[x, y]), ("SetSyncPoint", &[1]), ("SetPreroll", &[1]), ("SetDiscontinuity", &[1])] {
            assert_eq!(world.call(s, Iface::Sample, method, args), S_OK, "{method}");
        }
        // A media type with a format of four bytes.
        let (_, length, format, size) = type_layout(&Mem::new(&ctx, &mut world));
        let media_type = AT + 0x400;
        world.put_u32(media_type + length, 4);
        world.put_ptr(media_type + format, AT + 0x500);
        world.put_u32(AT + 0x500, 0x1234_5678);
        assert_eq!(world.call(s, Iface::Sample, "SetMediaType", &[media_type]), S_OK);
        assert_eq!(world.call(s, Iface::Sample, "GetMediaType", &[x]), S_OK);
        let copy = world.ptr_at(x);
        let block = world.ptr_at(copy + format);
        assert_ne!(block, AT + 0x500, "a copy of the caller's own");
        assert_eq!((world.u32(copy + length), world.u32(block)), (4, 0x1234_5678));
        assert!(size == if ptr == 8 { 88 } else { 72 });

        // The whole of it at once.
        let whole = if ptr == 8 { 64 } else { 48 };
        let at = AT + 0x600;
        assert_eq!(world.call(s, Iface::Sample, "GetProperties", &[whole, at]), S_OK);
        assert_eq!([0, 4, 8, 12, 32].map(|member| world.u32(at + member)), [whole as u32, 0, 0x11F, 10, 0]);
        assert_eq!((world.u64(at + 16), world.u64(at + 24)), (1000, 2000));
        assert_eq!(world.u32(at + if ptr == 8 { 56 } else { 44 }), 100);
        world.put_u32(at + 16, 77);
        assert_eq!(world.call(s, Iface::Sample, "GetProperties", &[16, at]), S_OK);
        assert_eq!((world.u32(at), world.u32(at + 16)), (16, 77), "no more than there is room for");
        assert_eq!(world.call(s, Iface::Sample, "GetProperties", &[0, 0]), S_OK);

        // Set: the length, the flags (the time is none of them).
        world.call(s, Iface::Sample, "GetProperties", &[whole, at]);
        world.put_u32(at + 8, flag::SYNC_POINT);
        world.put_u32(at + 12, 20);
        assert_eq!(world.call(s, Iface::Sample, "SetProperties", &[whole, at]), S_OK);
        assert_eq!(world.call(s, Iface::Sample, "IsSyncPoint", &[]), S_OK);
        assert_eq!(world.call(s, Iface::Sample, "IsPreroll", &[]), S_FALSE);
        assert_eq!(world.call(s, Iface::Sample, "GetActualDataLength", &[]), 20);
        assert_eq!(world.call(s, Iface::Sample, "GetTime", &[x, y]), VFW_E_SAMPLE_TIME_NOT_SET);
        world.put_u32(at + 12, 2000);
        assert_eq!(world.call(s, Iface::Sample, "SetProperties", &[whole, at]), E_INVALIDARG);
        world.put_u32(at + 12, 20);
        world.put_u32(at + if ptr == 8 { 56 } else { 44 }, 50);
        assert_eq!(world.call(s, Iface::Sample, "SetProperties", &[whole, at]), E_INVALIDARG);

        // Out again it is as new.
        release(&mut world, s);
        assert_eq!(get(&mut world, a, 0), Ok(s));
        assert_eq!(world.call(s, Iface::Sample, "GetActualDataLength", &[]), 100);
        assert_eq!(world.call(s, Iface::Sample, "IsSyncPoint", &[]), S_FALSE);
        assert_eq!(world.call(s, Iface::Sample, "GetMediaType", &[x]), S_FALSE);
    }
}
