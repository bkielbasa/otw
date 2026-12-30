//! The watch over ending processes, look after look, with the time given.

use super::*;

const PID: u32 = 0x1014;
/// The kernel looks every 50 ms.
const LOOK_US: u64 = 50_000;

/// The first look (from 0, every 50 ms up to a minute) that gives the
/// process up, its lock busy or there at every look.
fn given_up_at(seen: Seen, busy: bool) -> Option<(u64, Late)> {
    let mut watch = Watch::new();
    (0..60_000_000 / LOOK_US).map(|look| look * LOOK_US).find_map(|now| {
        let (pid, late) = watch.overdue(now, &[seen]).pop()?;
        assert_eq!(pid, seen.pid);
        if late == Late::Lingers || busy {
            return Some((now, late));
        }
        watch.answered(pid);
        None
    })
}

/// #2860: a thread that waits in a loop of its own gives the process's
/// lock up each time round. The lock was found at every look, and the
/// process was never given up, ended by itself or by force.
#[test]
fn a_process_whose_lock_is_there_but_whose_thread_never_stops_is_given_up() {
    let ended = Seen { pid: PID, ended: true, ..Seen::default() };
    let terminated = Seen { pid: PID, terminated: true, ..Seen::default() };
    for seen in [ended, terminated, Seen { ended: true, ..terminated }] {
        assert_eq!(given_up_at(seen, false), Some((LINGERING_GRACE_US, Late::Lingers)), "{seen:?}");
    }
}

/// End task on a process that has been ending for a while gives it no new
/// time.
#[test]
fn ending_by_force_a_process_that_lingers_does_not_start_its_time_anew() {
    let mut watch = Watch::new();
    let mut seen = Seen { pid: PID, ended: true, ..Seen::default() };
    assert!(watch.overdue(0, &[seen]).is_empty());
    seen.terminated = true;
    assert!(watch.overdue(LINGERING_GRACE_US - 1, &[seen]).is_empty());
    assert_eq!(watch.overdue(LINGERING_GRACE_US, &[seen]), [(PID, Late::Lingers)]);
    assert_eq!(watch.since(PID), Some(0));
    watch.forget(PID);
    assert_eq!(watch.since(PID), None);
}

/// #572, #583, #582: with its lock busy, as before.
#[test]
fn a_process_that_keeps_its_lock_is_given_up_after_its_grace_time() {
    let seen = Seen { pid: PID, ..Seen::default() };
    assert_eq!(given_up_at(Seen { terminated: true, ..seen }, true), Some((ENDING_GRACE_US, Late::Busy)));
    assert_eq!(given_up_at(Seen { exit_asked: true, ..seen }, true), Some((EXITING_GRACE_US, Late::Busy)));
    assert_eq!(given_up_at(Seen { stuck: true, ..seen }, true), Some((EXITING_GRACE_US, Late::Busy)));
    assert_eq!(given_up_at(seen, true), None, "it does not end");
}

/// A program's DLLs may take their time as they are told that it ends
/// (ExitProcess under way), and a thread ended alone is no process's end.
#[test]
fn a_process_whose_own_code_still_runs_does_not_linger() {
    let seen = Seen { pid: PID, ..Seen::default() };
    assert_eq!(given_up_at(Seen { exit_asked: true, ..seen }, false), None);
    assert_eq!(given_up_at(Seen { stuck: true, ..seen }, false), None);
}

#[test]
fn a_process_that_went_is_forgotten() {
    let mut watch = Watch::new();
    let seen = Seen { pid: PID, ended: true, ..Seen::default() };
    let other = Seen { pid: 0x1020, ..seen };
    assert!(watch.overdue(0, &[seen, other]).is_empty());
    assert!(watch.overdue(LOOK_US, &[other]).is_empty());
    assert_eq!(watch.overdue(LINGERING_GRACE_US, &[seen, other]), [(0x1020, Late::Lingers)]);
}
