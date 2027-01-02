//! The handles of objects shared between processes (`kobj`) take their
//! values from each process's own set, handed out again once closed
//! (#1479), as a process's own kernel handles do (#1466): a machine-wide
//! counter that only grew reached the console's and the desktops' ranges
//! after about 51 million of them, and a shared object's handle was then a
//! console's or a desktop's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::refuse_tests::{with_probe, Probe, OUT, SENTINEL};
use crate::win32::handle_values::{ERROR_NO_SYSTEM_RESOURCES, QUARANTINE};
use crate::win32::kobj::{self, Kernel, Object, END_HANDLE, FIRST_HANDLE};
use std::collections::HashSet;

const ERROR_INVALID_HANDLE: u32 = 6;
/// Where CreatePipe writes its ends.
const ENDS: u32 = 0x6A00;
/// A name, UTF-16.
const NAME: u32 = 0x6C00;

fn event() -> Object {
    Object::Event { manual: true, signaled: false }
}

/// The highest value a process with `live` handles open here can have.
fn bound(live: usize) -> u32 {
    FIRST_HANDLE + 4 * (live + QUARANTINE + 8) as u32
}

#[test]
fn twenty_thousand_shared_handles_across_two_processes_stay_small_and_never_alias_an_open_one() {
    // Each process makes an object and gives the other a handle to it;
    // both close theirs and the values go back (as `handle_values::closed`
    // gives them back once nothing of the process's names them). Every
    // 1,000th pair stays open; 20,000 pairs is about five quarantines per
    // process.
    let mut k = Kernel::default();
    let (a, b) = (1, 2);
    let mut live: [HashSet<u32>; 2] = [HashSet::new(), HashSet::new()];
    let mut highest = 0;
    for i in 0..20_000u32 {
        let (maker, other) = if i % 2 == 0 { (a, b) } else { (b, a) };
        let ours = k.create(maker, event()).unwrap();
        let theirs = k.duplicate(maker, ours, other, None).unwrap();
        for (pid, value) in [(maker, ours), (other, theirs)] {
            assert!(value & 3 == 0 && (FIRST_HANDLE..END_HANDLE).contains(&value), "{i}: {value:#x}");
            assert!(!live[pid as usize - 1].contains(&value), "{i}: {value:#x} is an open handle of {pid}'s");
            highest = highest.max(value);
        }
        if i % 1_000 == 0 {
            live[maker as usize - 1].insert(ours);
            live[other as usize - 1].insert(theirs);
        } else {
            for (pid, value) in [(maker, ours), (other, theirs)] {
                assert!(k.close(pid, value));
                assert!(k.give_back(pid, value), "{i}: {value:#x}");
            }
        }
    }
    assert!(highest < bound(live[0].len().max(live[1].len())), "{highest:#x}");
    // What stayed open is the object it was made as, in both.
    for value in &live[0] {
        assert!(matches!(k.get(a, *value), Some(Object::Event { .. })), "{value:#x}");
    }
}

#[test]
fn a_value_a_handle_has_is_never_given_back_nor_handed_out_over() {
    let mut k = Kernel::default();
    let (parent, child) = (1, 2);
    let handle = k.create(parent, event()).unwrap();
    // Still open: not given back.
    assert!(!k.give_back(parent, handle));
    // A child inherits it at the parent's value: the child's own values
    // come from above it, and closed, it goes back as they do.
    let inherited = FIRST_HANDLE + 8;
    k.duplicate(parent, handle, child, Some(inherited)).unwrap();
    let mine: Vec<u32> = (0..3).map(|_| k.create(child, event()).unwrap()).collect();
    assert_eq!(mine, [FIRST_HANDLE + 12, FIRST_HANDLE + 16, FIRST_HANDLE + 20]);
    assert!(k.close(child, inherited));
    assert!(k.give_back(child, inherited));
    // Revoked (closed by another, its own close to come): still named.
    k.revoke(child, mine[0]);
    assert!(!k.give_back(child, mine[0]));
    assert!(k.close(child, mine[0]));
    assert!(k.give_back(child, mine[0]));
    assert!(!k.give_back(child, mine[0]), "back once");
    assert!(k.is_back(child, mine[0]));
    // A process that ended starts again, past what it still has.
    k.close_all(child);
    assert!(!k.is_back(child, mine[0]));
}

#[test]
fn with_every_value_in_use_a_shared_handle_is_error_no_system_resources_never_an_alias() {
    let mut k = Kernel::default();
    let (a, b) = (1, 2);
    k.limit_values(a, FIRST_HANDLE + 4 * 4);
    let made: Vec<u32> = (0..3).map(|_| k.create(a, event()).unwrap()).collect();
    assert_eq!(k.create(a, event()), None);
    assert_eq!(k.process_handle(a, b), None);
    assert_eq!(k.thread_handle(a, 7, b), None);
    assert_eq!(k.new_job(a), None);
    let theirs = k.create(b, event()).unwrap();
    assert_eq!(k.duplicate(b, theirs, a, None), None, "none left in the target");
    assert_eq!(k.create_sync(a, "otw-1479-full", event()), Err(ERROR_NO_SYSTEM_RESOURCES));
    k.name(b, theirs, "otw-1479-there");
    assert_eq!(k.open_sync(a, "otw-1479-there", super::ObjectKind::Event), Err(ERROR_NO_SYSTEM_RESOURCES));
    // Nothing of a failed one was left behind.
    assert_eq!(k.handle_count(a), 3);
    // One closed: its value at once (no fresh one is left to give first).
    assert!(k.close(a, made[1]));
    assert!(k.give_back(a, made[1]));
    assert_eq!(k.create(a, event()), Some(made[1]));
    // Another process's values are its own.
    assert!(k.create(b, event()).is_some());
}

/// CreatePipe's two ends.
fn pipe(p: &mut Probe) -> (u64, u64) {
    let ptr = if p.wide { 8 } else { 4 };
    assert_eq!(p.k32("CreatePipe", &[u64::from(ENDS), u64::from(ENDS + ptr), 0, 0]).0, 1);
    let read = |p: &mut Probe, at: u32| if p.wide { p.m.read_u64(at).unwrap() } else { u64::from(p.m.read_u32(at).unwrap()) };
    (read(p, ENDS), read(p, ENDS + ptr))
}

fn named_event(p: &mut Probe, name: &str) -> u64 {
    let units: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    p.m.write_bytes(NAME, &units).unwrap();
    p.k32("CreateEventW", &[0, 1, 0, u64::from(NAME)]).0
}

#[test]
fn a_closed_shared_handle_stays_closed_through_the_quarantine_then_is_a_new_objects_open_handle() {
    for wide in [true, false] {
        with_probe(wide, |p| {
            let pid = p.ctx.shared.borrow().pid;
            let old = named_event(p, &format!("otw-1479-old-{wide}"));
            assert!(old >= u64::from(FIRST_HANDLE), "{old:#x}: a shared object's");
            assert_eq!(p.k32("CloseHandle", &[old]), (1, SENTINEL));
            assert!(kobj::with(|k| k.is_back(pid, old as u32)), "back as it closed");
            assert_eq!(p.k32("SetEvent", &[old]), (0, ERROR_INVALID_HANDLE), "closed");
            // Pipes' ends, made and closed: values after it, until as many
            // went back after it as wait.
            let mut ends = 0;
            while ends < QUARANTINE {
                let (read, write) = pipe(p);
                for end in [read, write] {
                    assert_ne!(end, old, "a closed value out of quarantine early");
                    assert_eq!(p.k32("CloseHandle", &[end]), (1, SENTINEL));
                    assert_eq!(p.k32("CloseHandle", &[end]), (0, ERROR_INVALID_HANDLE), "closed twice");
                }
                ends += 2;
            }
            // Now the old value, a new event's: open, not closed.
            let new = named_event(p, &format!("otw-1479-new-{wide}"));
            assert_eq!(new, old);
            assert_eq!(p.k32("SetEvent", &[new]), (1, SENTINEL));
            p.m.write_u32(OUT, 0xAAAA).unwrap();
            assert_eq!(p.k32("GetHandleInformation", &[new, u64::from(OUT)]), (1, SENTINEL));
            assert_eq!(p.k32("WaitForSingleObject", &[new, 0]), (0, SENTINEL), "the new event, set");
            assert_eq!(p.k32("CloseHandle", &[new]), (1, SENTINEL));
            assert_eq!(p.k32("CloseHandle", &[new]), (0, ERROR_INVALID_HANDLE));
        });
    }
}

#[test]
fn a_full_table_fails_createpipe_and_named_objects_with_error_no_system_resources() {
    with_probe(true, |p| {
        let pid = p.ctx.shared.borrow().pid;
        let open = kobj::with(|k| k.handle_count(pid)) as u32;
        // What is open so far (the probe's), and two more.
        kobj::with(|k| k.limit_values(pid, FIRST_HANDLE + 4 * (open + 3)));
        let (read, write) = pipe(p);
        assert_eq!(p.k32("CreatePipe", &[u64::from(ENDS), u64::from(ENDS + 8), 0, 0]), (0, ERROR_NO_SYSTEM_RESOURCES));
        assert_eq!(named_event(p, "otw-1479-full"), 0);
        assert_eq!(p.ctx.shared.borrow().last_error, ERROR_NO_SYSTEM_RESOURCES);
        assert_eq!(kobj::with(|k| k.handle_count(pid)) as u32, open + 2, "nothing half made");
        for end in [read, write] {
            assert_eq!(p.k32("CloseHandle", &[end]), (1, SENTINEL));
        }
        assert_ne!(named_event(p, "otw-1479-full"), 0, "one closed: room again");
    });
}
