//! A closed handle's value is handed out again (#1466), as Windows does:
//! a process that opens and closes millions of handles keeps small values
//! below `kobj::FIRST_HANDLE`, where the handles of shared objects begin,
//! and never gets a value something still names.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::handle_tests::program_call;
use super::refuse_tests::{with_probe, OUT, SENTINEL};
use super::run_tests::{Flat, Threads};
use crate::win32::handle_values::{ERROR_NO_SYSTEM_RESOURCES, QUARANTINE};
use std::collections::HashSet;

const ERROR_INVALID_HANDLE: u32 = 6;
const BUF: u32 = 0x6A00;
const COUNT: u32 = 0x6B00;
const PATH: u32 = 0x6C00;

fn event(ctx: &ApiContext) -> u32 {
    create(ctx, None, Object::Event { manual: true, signaled: false })
}

/// The highest value a process with `live` handles open can have: the
/// first, then one for each open, each waiting to come out again and a
/// few between.
fn bound(live: usize) -> u32 {
    0x204 + 4 * (live + QUARANTINE + 8) as u32
}

#[test]
fn twenty_thousand_events_and_files_keep_values_small_and_never_alias_a_live_handle() {
    // Past 2.6 million handles a counter that never reused closed values
    // reached `kobj::FIRST_HANDLE` and a process's next event was some
    // shared object's handle; 20,000 (~5 quarantines) checks that closed
    // event and file values come out again below `bound`.
    let ctx = ApiContext::default();
    let mut live: HashSet<u32> = HashSet::new();
    let mut highest = 0;
    for i in 0..20_000u32 {
        // Every tenth a file (the NUL device's), closed through
        // CloseHandle as the program closes it; the others events.
        let handle = if i % 10 == 0 { crate::win32::crt::register_null_device(&ctx).unwrap() } else { event(&ctx) };
        assert!(handle != 0 && handle & 3 == 0, "{i}: {handle:#x}");
        assert!(!live.contains(&handle), "{i}: {handle:#x} is a live handle's");
        highest = highest.max(handle);
        // Two in every 500 (one file, one event) stay open.
        if i % 500 <= 1 {
            live.insert(handle);
        } else if i % 10 == 0 {
            assert_eq!(program_call(&ctx, 1, "CloseHandle", &[handle]).0, 1, "{i}");
        } else {
            assert!(close(&ctx, handle), "{i}");
        }
    }
    assert!(highest < bound(live.len()), "{highest:#x}");
    assert!(highest < crate::win32::kobj::FIRST_HANDLE);
    // What stayed open is what it was made as.
    let shared = ctx.shared.borrow();
    for &handle in &live {
        let file = shared.file_paths.contains_key(&handle);
        assert_eq!(file, !shared.sync.objects.contains_key(&handle), "{handle:#x}");
    }
}

#[test]
fn a_value_comes_out_again_only_after_others_went_back_first() {
    let ctx = ApiContext::default();
    let first = event(&ctx);
    assert!(close(&ctx, first));
    // Fresh values while fewer than the quarantine wait.
    let mut made = Vec::new();
    for _ in 0..QUARANTINE {
        let handle = event(&ctx);
        assert_ne!(handle, first);
        made.push(handle);
    }
    for handle in made {
        assert!(close(&ctx, handle));
    }
    // Now the first that went back; with as many as the quarantine
    // waiting again, a fresh one.
    assert_eq!(event(&ctx), first);
    assert_eq!(event(&ctx), first + 4 * (QUARANTINE as u32 + 1));
}

#[test]
fn a_closed_value_handed_out_again_is_a_fresh_open_handle_of_its_new_kind() {
    let _drive = crate::win32::crt::TestDir::drive("reuse1466-kind");
    for wide in [true, false] {
        with_probe(wide, |p| {
            let old = p.event(false);
            assert_eq!(p.k32("CloseHandle", &[old]), (1, SENTINEL));
            assert_eq!(p.k32("SetEvent", &[old]), (0, ERROR_INVALID_HANDLE), "closed");
            // Enough others go back after it for it to come out again.
            let others: Vec<u64> = (0..QUARANTINE).map(|_| p.event(false)).collect();
            for handle in others {
                assert_eq!(p.k32("CloseHandle", &[handle]), (1, SENTINEL));
            }
            p.m.write_bytes(PATH, b"C:\\reuse.data\0").unwrap();
            // CREATE_ALWAYS, read and write.
            let file = p.k32("CreateFileA", &[u64::from(PATH), 0xC000_0000, 0, 0, 2, 0, 0]).0;
            assert_eq!(file, old, "the closed event's value, a file's now");
            // Open, and a file: no longer read as closed.
            p.m.write_u32(OUT, 0xAAAA).unwrap();
            assert_eq!(p.k32("GetHandleInformation", &[file, u64::from(OUT)]), (1, SENTINEL));
            p.m.write_bytes(BUF, b"abcd").unwrap();
            assert_eq!(p.k32("WriteFile", &[file, u64::from(BUF), 4, u64::from(COUNT), 0]).0, 1);
            assert_eq!(p.m.read_u32(COUNT), Some(4));
            // Nothing of the event is left at it.
            assert!(!p.ctx.shared.borrow().sync.objects.contains_key(&(file as u32)));
            assert!(!crate::win32::sync::was_closed(p.ctx, file as u32));
            assert_eq!(p.k32("CloseHandle", &[file]), (1, SENTINEL));
            assert_eq!(p.k32("CloseHandle", &[file]), (0, ERROR_INVALID_HANDLE));
        });
    }
}

#[test]
fn a_wait_under_way_on_a_closed_handle_keeps_its_value_until_it_ends() {
    // On Windows a wait holds its objects; here the waiting thread makes
    // its call again with the closed handle's value, so that value must
    // not name another object meanwhile.
    let ctx = ApiContext::default();
    let waited = event(&ctx);
    let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![2], run: |_, _| ThreadRun::Waiting };
    let spec = || Wait { handles: vec![waited], ..Wait::default() };
    assert!(matches!(wait(&ctx, &mut threads, spec(), INFINITE), Outcome::Suspended));
    assert!(close(&ctx, waited));
    for _ in 0..3 * QUARANTINE {
        let handle = event(&ctx);
        assert_ne!(handle, waited, "a value a wait still holds");
        assert!(close(&ctx, handle));
    }
    // The wait made again is on its own event, not a new one.
    signal(&ctx, waited);
    assert!(matches!(wait(&ctx, &mut threads, spec(), INFINITE), Outcome::Signaled(0)));
    assert!(ctx.shared.borrow().kernel_handles.is_back(waited), "back once the wait ended");
}

#[test]
fn every_value_in_use_is_error_no_system_resources_never_an_alias() {
    let _drive = crate::win32::crt::TestDir::drive("reuse1466-full");
    for wide in [true, false] {
        with_probe(wide, |p| {
            // A small table: what is open so far, and eight more.
            {
                let mut shared = p.ctx.shared.borrow_mut();
                let limit = shared.kernel_handles.frontier() + 4 * 9;
                shared.kernel_handles.set_limit(limit);
            }
            let mut open = Vec::new();
            for _ in 0..8 {
                let handle = p.event(false);
                assert_ne!(handle, 0);
                open.push(handle);
            }
            assert_eq!(p.k32("CreateEventW", &[0, 1, 0, 0]), (0, ERROR_NO_SYSTEM_RESOURCES));
            p.m.write_bytes(PATH, b"C:\\reuse-full.data\0").unwrap();
            assert_eq!(p.k32("CreateFileA", &[u64::from(PATH), 0xC000_0000, 0, 0, 2, 0, 0]), (p.value(-1), ERROR_NO_SYSTEM_RESOURCES));
            // One closed: its value is the next, at once (no fresh one is
            // left to give first).
            let closed = open.pop().unwrap();
            assert_eq!(p.k32("CloseHandle", &[closed]), (1, SENTINEL));
            assert_eq!(p.event(false), closed);
            for handle in open {
                assert_eq!(p.k32("CloseHandle", &[handle]), (1, SENTINEL));
            }
        });
    }
}

#[test]
fn a_value_something_still_names_does_not_go_back() {
    let ctx = ApiContext::default();
    // A file's mapping closed before its file and view: the file's value
    // stays out while the mapping names it.
    let (file, mapping) = {
        let mut shared = ctx.shared.borrow_mut();
        let file = shared.alloc_kernel_handle().unwrap();
        let mapping = shared.alloc_kernel_handle().unwrap();
        shared.file_mappings.insert(mapping, (file, 0x1000));
        (file, mapping)
    };
    crate::win32::handle_values::closed(&ctx, file);
    assert!(!ctx.shared.borrow().kernel_handles.is_back(file), "the mapping names it");
    ctx.shared.borrow_mut().file_mappings.remove(&mapping);
    crate::win32::handle_values::closed(&ctx, file);
    crate::win32::handle_values::closed(&ctx, mapping);
    assert!(ctx.shared.borrow().kernel_handles.is_back(file));
    assert!(ctx.shared.borrow().kernel_handles.is_back(mapping));
    // Back once, however often it is said to be closed.
    crate::win32::handle_values::closed(&ctx, file);
    assert_eq!(ctx.shared.borrow().kernel_handles.back(), 2);
    // A pinned value (a leaf's socket) stays out; a value never handed
    // out, or not a multiple of 4, never goes back.
    let socket = ctx.shared.borrow_mut().stand_in("socket").unwrap();
    ctx.shared.borrow_mut().pinned.insert(socket);
    ctx.shared.borrow_mut().stand_ins.remove(&socket);
    crate::win32::handle_values::closed(&ctx, socket);
    assert!(!ctx.shared.borrow().kernel_handles.is_back(socket));
    let beyond = ctx.shared.borrow().kernel_handles.frontier() + 4;
    for value in [beyond, file + 1, 0, 0x200] {
        crate::win32::handle_values::closed(&ctx, value);
        assert!(!ctx.shared.borrow().kernel_handles.is_back(value), "{value:#x}");
    }
}

#[test]
fn user_numbers_stay_distinct_past_a_million_and_are_never_kernel_values() {
    // An icon's number or'ed into 0x500000 was an early icon's again
    // after 0x100000 numbers, and a menu's (0x600000) an icon's.
    let ctx = ApiContext::default();
    let mut shared = ctx.shared.borrow_mut();
    let mut seen = HashSet::new();
    for i in 0..0x11_0000u32 {
        let number = if i % 3 == 0 { shared.alloc_handle() } else { shared.alloc_user_handle() };
        assert_ne!(number & 3, 0, "{number:#x}: a kernel handle's value");
        if i % 3 != 0 {
            assert!(seen.insert(number), "{number:#x} twice");
        }
    }
}
