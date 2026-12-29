//! A process another ended has each of its sleeping threads woken as the
//! kernel objects' lock is let go, however it was ended (#2745). No clock:
//! a thread nobody wakes sleeps on, and the bounded wait for its word
//! fails.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::*;
use crate::kernel::lock::{unlocked, BigLock, Hold};
use crate::win32::sandbox::job;
use ::std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

/// Long enough that a wake lost fails the test, not hangs it.
const LOST: Duration = Duration::from_secs(20);

/// A thread of process `pid` in a wait for `key`, registered when this
/// returns; it says whether its sleep ended by a wake. With a lock, it
/// sleeps without it and takes it back.
fn sleeper(pid: u32, key: u64, lock: Option<Arc<BigLock>>) -> Receiver<bool> {
    let (ready, registered) = channel();
    let (done, ended) = channel();
    std::thread::spawn(move || {
        let hold = lock.as_ref().map(Hold::new);
        let keys = [key];
        let waiting = interest(pid, &keys);
        ready.send(()).unwrap();
        let woken = if hold.is_some() { unlocked(|| park(LOST * 2)) } else { park(LOST * 2) };
        drop(waiting);
        let _ = done.send(woken);
    });
    registered.recv_timeout(LOST).expect("it waits");
    ended
}

fn woken(sleeper: &Receiver<bool>) -> bool {
    sleeper.recv_timeout(LOST).expect("a sleeper that was not woken")
}

/// What sleeps for good: a wait for an event of its own, for messages,
/// Sleep, a suspended thread.
fn sleepers(pid: u32) -> Vec<Receiver<bool>> {
    [KEY_HANDLE | 0x44, KEY_MESSAGES, KEY_THREAD | 7, KEY_WAKE | 0x1000].into_iter().map(|key| sleeper(pid, key, None)).collect()
}

/// A way to end `target` from process `owner`.
type End = fn(owner: u32, target: u32);

/// As TerminateProcess, the end of a run and a log off end one: marked,
/// then ended.
fn terminate(_: u32, target: u32) {
    with(|k| {
        k.processes.get_mut(&target).unwrap().terminated = true;
        k.end(target, 5);
    });
}

fn terminate_job(owner: u32, target: u32) {
    with(|k| {
        let job = k.new_job(owner).unwrap();
        assert!(k.assign(owner, job, target));
        assert_eq!(k.terminate_job(owner, job, 5), Some(vec![target]));
    });
}

/// The last handle to a job that kills on close is closed.
fn close_job(owner: u32, target: u32) {
    let job = with(|k| {
        let job = k.new_job(owner).unwrap();
        assert!(k.assign(owner, job, target));
        k.job(owner, job).unwrap().limits.flags = job::LIMIT_KILL_ON_JOB_CLOSE;
        job
    });
    assert!(exit_code(target).is_none());
    with(|k| k.close(owner, job));
}

/// ... with the process that has it, as its handles go.
fn end_the_jobs_owner(owner: u32, target: u32) {
    with(|k| {
        let job = k.new_job(owner).unwrap();
        assert!(k.assign(owner, job, target));
        k.job(owner, job).unwrap().limits.flags = job::LIMIT_KILL_ON_JOB_CLOSE;
    });
    with(|k| {
        k.end(owner, 0);
        k.close_all(owner);
    });
}

const WAYS: [(&str, End); 4] = [
    ("TerminateProcess", terminate),
    ("TerminateJobObject", terminate_job),
    ("a job that kills on close closed", close_job),
    ("the process with the job ended", end_the_jobs_owner),
];

#[test]
fn every_sleeping_thread_of_a_process_another_ended_is_woken_however_it_was_ended() {
    for (way, end) in WAYS {
        let (owner, target, other) = with(|k| (k.new_pid(0, false), k.new_pid(0, false), k.new_pid(0, false)));
        let (threads, bystander) = (sleepers(target), sleeper(other, KEY_MESSAGES, None));
        end(owner, target);
        assert!(terminated(target), "{way}");
        for thread in &threads {
            assert!(woken(thread), "{way}");
        }
        assert!(bystander.try_recv().is_err(), "{way}: another process sleeps on");
        wake(other, KEY_MESSAGES);
        assert!(woken(&bystander));
    }
}

#[test]
fn a_change_is_told_when_a_process_is_ended_by_a_closed_job() {
    // A process created suspended waits for a change, not in a park.
    let (owner, target) = with(|k| (k.new_pid(0, false), k.new_pid(0, true)));
    let before = generation();
    close_job(owner, target);
    assert!(generation() > before);
}

#[test]
fn a_thread_that_ends_its_own_job_wakes_the_others_once_it_lets_the_lock_go() {
    // The sleeper takes its process's lock back as it wakes, and the
    // thread that ends the job has it: woken at once, it would only wait
    // for the lock.
    let pid = with(|k| k.new_pid(0, false));
    let lock = BigLock::new();
    let thread = sleeper(pid, KEY_MESSAGES, Some(lock.clone()));
    {
        // (Taken once the sleeper gave it up: it sleeps, or is about to.)
        let _hold = Hold::new(&lock);
        terminate_job(pid, pid);
    }
    assert!(woken(&thread));
}

#[test]
fn a_thread_about_to_sleep_as_its_process_is_ended_does_not_sleep() {
    let pid = with(|k| k.new_pid(0, false));
    let keys = [KEY_MESSAGES];
    let _waiting = interest(pid, &keys);
    // (Its look: not ended. Then it is, before the sleep.)
    assert!(!terminated(pid));
    terminate(0, pid);
    assert!(park(Duration::ZERO), "the wake came before the sleep, and ends it");
}
