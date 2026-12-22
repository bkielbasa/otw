//! Every kernel handle OTW numbers for a process is a multiple of 4, as
//! Windows' are (#1451): the low two bits are the program's
//! (`no_handle::untag`, #1383), so a handle closed, with any tag, is no
//! handle and never the open handle 4 below it; a live handle's tagged
//! values are that handle to every call.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::refuse_tests::{with_probe, Probe, OUT, SENTINEL};

const ERROR_INVALID_HANDLE: u32 = 6;
const WAIT_TIMEOUT: u64 = 0x102;
const BUF: u32 = 0x6A00;
const COUNT: u32 = 0x6B00;
const PATH: u32 = 0x6C00;

/// The kinds of handle a test makes, each made fresh by [`make`].
#[derive(Clone, Copy, Debug)]
enum Kind {
    Event,
    File,
    Mapping,
    StandIn,
}

const KINDS: [Kind; 4] = [Kind::Event, Kind::File, Kind::Mapping, Kind::StandIn];

/// A new file `n` in the test's folder, read and write.
fn file(p: &mut Probe, n: u32) -> u64 {
    p.m.write_bytes(PATH, format!("C:\\By1451Dir\\f{n}.data\0").as_bytes()).unwrap();
    let f = p.k32("CreateFileA", &[u64::from(PATH), 0xC000_0000, 0, 0, 2, 0, 0]).0;
    assert_ne!(f as u32, u32::MAX, "CreateFileA");
    f
}

/// A handle of `kind`; `backing` is a file a mapping maps.
fn make(p: &mut Probe, kind: Kind, n: u32, backing: u64) -> u64 {
    match kind {
        Kind::Event => p.event(false),
        Kind::File => file(p, n),
        // PAGE_READWRITE, 16 bytes.
        Kind::Mapping => p.k32("CreateFileMappingA", &[backing, 0, 4, 0, 16, 0]).0,
        Kind::StandIn => u64::from(p.ctx.shared.borrow_mut().stand_in("test").unwrap()),
    }
}

fn drive(tag: &str) -> crate::win32::crt::TestDir {
    let drive = crate::win32::crt::TestDir::drive(&format!("by1451-{tag}"));
    std::fs::create_dir_all(drive.join("By1451Dir")).unwrap();
    drive
}

fn information(p: &mut Probe, handle: u64) -> (u64, u32) {
    p.m.write_u32(OUT, 0xAAAA).unwrap();
    p.k32("GetHandleInformation", &[handle, u64::from(OUT)])
}

#[test]
fn consecutive_handles_of_every_kind_differ_by_4() {
    let _drive = drive("next");
    for wide in [true, false] {
        with_probe(wide, |p| {
            let backing = file(p, 100);
            for (i, kind) in KINDS.into_iter().enumerate() {
                let first = make(p, kind, 2 * i as u32, backing);
                let second = make(p, kind, 2 * i as u32 + 1, backing);
                assert_eq!(first & 3, 0, "{kind:?} {first:#x}");
                assert_eq!(second, first + 4, "{kind:?}: {first:#x} then {second:#x}");
            }
            // A number that is no kernel handle (a cookie) between two
            // is never a kernel handle's value and leaves the next one
            // where it was (#1466: a counter of its own).
            let event = p.event(false);
            for _ in 0..8 {
                let cookie = p.ctx.shared.borrow_mut().alloc_handle();
                assert_ne!(cookie & 3, 0, "{cookie:#x}");
            }
            assert_eq!(p.event(false), event + 4);
        });
    }
}

#[test]
fn a_closed_handle_with_any_tag_is_no_handle_not_its_open_neighbour() {
    let _drive = drive("closed");
    for wide in [true, false] {
        with_probe(wide, |p| {
            let backing = file(p, 100);
            // (A file's mapping too, #1463.)
            for (i, kind) in KINDS.into_iter().enumerate() {
                let open = make(p, kind, 2 * i as u32, backing);
                let closed = make(p, kind, 2 * i as u32 + 1, backing);
                assert_eq!(closed, open + 4, "{kind:?}");
                assert_eq!(p.k32("CloseHandle", &[closed]), (1, SENTINEL), "{kind:?}");
                for t in 0..4 {
                    let h = closed | t;
                    assert_eq!(information(p, h), (0, ERROR_INVALID_HANDLE), "{kind:?} {h:#x}");
                    assert_eq!(p.k32("CloseHandle", &[h]), (0, ERROR_INVALID_HANDLE), "{kind:?} {h:#x}");
                    assert_eq!(p.k32("DuplicateHandle", &[p.value(-1), h, p.value(-1), u64::from(OUT), 0, 0, 2]).0, 0, "{kind:?} {h:#x}");
                }
                // Its open neighbour is still open. (A stand-in's
                // information is answered past what the probe calls.)
                assert!(crate::win32::no_handle::known(p.ctx, open as u32), "{kind:?} {open:#x}");
                if !matches!(kind, Kind::StandIn) {
                    assert_eq!(information(p, open), (1, SENTINEL), "{kind:?} {open:#x}");
                }
                assert_eq!(p.k32("CloseHandle", &[open]), (1, SENTINEL), "{kind:?}");
            }
        });
    }
}

#[test]
fn a_live_handles_tagged_values_are_that_handle() {
    let _drive = drive("live");
    for wide in [true, false] {
        with_probe(wide, |p| {
            for t in 1..4u64 {
                // An event: a wait, its information, a copy, closing it.
                let event = p.k32("CreateEventW", &[0, 1, 1, 0]).0;
                assert_eq!(p.k32("WaitForSingleObject", &[event | t, 0]).0, 0, "+{t}");
                assert_eq!(information(p, event | t), (1, SENTINEL), "+{t}");
                p.m.write_bytes(OUT, &0u64.to_le_bytes()).unwrap();
                assert_eq!(p.k32("DuplicateHandle", &[p.value(-1), event | t, p.value(-1), u64::from(OUT), 0, 0, 2]), (1, SENTINEL), "+{t}");
                let copy = p.out_handle();
                assert_eq!(copy & 3, 0, "+{t}: {copy:#x}");
                assert_eq!(p.k32("WaitForSingleObject", &[copy, 0]).0, 0, "the copy is the event");
                assert_eq!(p.k32("CloseHandle", &[event | t]), (1, SENTINEL), "+{t}");
                assert_eq!(information(p, event), (0, ERROR_INVALID_HANDLE), "+{t}: closed");
                assert_eq!(p.k32("CloseHandle", &[copy]), (1, SENTINEL));
                // A file: ReadFile, closing it.
                let f = file(p, t as u32);
                p.m.write_bytes(BUF, b"abcd").unwrap();
                assert_eq!(p.k32("WriteFile", &[f, u64::from(BUF), 4, u64::from(COUNT), 0]).0, 1);
                p.k32("SetFilePointer", &[f, 0, 0, 0]);
                p.m.write_bytes(BUF, &[0; 4]).unwrap();
                p.m.write_u32(COUNT, 0).unwrap();
                assert_eq!(p.k32("ReadFile", &[f | t, u64::from(BUF), 4, u64::from(COUNT), 0]), (1, SENTINEL), "+{t}");
                assert_eq!((p.m.read_u32(COUNT), p.m.read_bytes(BUF, 4)), (Some(4), Some(b"abcd".to_vec())), "+{t}");
                assert_eq!(information(p, f | t), (1, SENTINEL), "+{t}");
                // A mapping of it.
                let mapping = p.k32("CreateFileMappingA", &[f, 0, 4, 0, 16, 0]).0;
                assert_eq!(information(p, mapping | t), (1, SENTINEL), "+{t}");
                assert_eq!(p.k32("CloseHandle", &[mapping | t]), (1, SENTINEL), "+{t}");
                assert_eq!(p.k32("CloseHandle", &[f | t]), (1, SENTINEL), "+{t}");
                assert_eq!(information(p, f), (0, ERROR_INVALID_HANDLE), "+{t}: closed");
            }
        });
    }
}

/// Past 65,536 values the handles are still distinct and whole: the
/// event 0x10000 above another is not that one.
#[test]
fn handles_past_65536_values_are_whole() {
    for wide in [true, false] {
        with_probe(wide, |p| {
            let low = p.event(false);
            // 65,536 handle values on, each a multiple of 4 and distinct.
            let mut seen = std::collections::HashSet::new();
            for _ in 0..0x3FFF {
                let h = p.ctx.shared.borrow_mut().stand_in("test").unwrap();
                assert_eq!(h & 3, 0);
                assert!(seen.insert(h), "{h:#x} twice");
            }
            let high = p.event(false);
            assert_eq!(high, low + 0x1_0000);
            assert!(high > 0xFFFF);
            assert_eq!(p.k32("SetEvent", &[high | 1]), (1, SENTINEL));
            assert_eq!(p.k32("WaitForSingleObject", &[high, 0]).0, 0, "the high event is set");
            assert_eq!(p.k32("WaitForSingleObject", &[low, 0]).0, WAIT_TIMEOUT, "the low one is not");
            assert_eq!(p.k32("CloseHandle", &[high | 3]), (1, SENTINEL));
            assert_eq!(information(p, high), (0, ERROR_INVALID_HANDLE));
            assert_eq!(information(p, low), (1, SENTINEL), "the low one is open");
        });
    }
}
