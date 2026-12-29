//! A program whose threads all sleep for good leaves at once when another
//! process ends it, itself or through its job (#2745): its host threads
//! and its CPUs are gone. Run on the emulated CPU with threads taking
//! turns and on CPUs of their own. The program's first host thread takes
//! no slow look: not woken, it never ends, and the wait for it gives up.

use super::*;

const ALL: [(u16, bool); 4] = [(I386, false), (AMD64, false), (I386, true), (AMD64, true)];

/// A program both of whose threads have come to the callbacks they sleep
/// in (the second may still be on its way into its sleep).
fn asleep(machine: u16, parallel: bool) -> (Target, Asker) {
    let target = Target::start(sleeps_in_callbacks(machine), parallel, false);
    let mut asker = Asker::of(&target);
    let mut looks = 0;
    while asker.count() < 2 {
        looks += 1;
        assert!(looks < LOOKS, "both threads came to their callbacks");
        ::std::thread::yield_now();
    }
    (target, asker)
}

/// A job of the asker's with the target in it.
fn job(asker: &mut Asker) -> u64 {
    let job = asker.call("CreateJobObjectW", &[0, 0]);
    assert_ne!(job, 0);
    assert_eq!(asker.call("AssignProcessToJobObject", &[job, asker.process]), 1);
    job
}

#[test]
fn a_program_asleep_ends_with_its_job() {
    for (machine, parallel) in ALL {
        let (target, mut asker) = asleep(machine, parallel);
        let job = job(&mut asker);
        assert_eq!(asker.call("TerminateJobObject", &[job, 0x2745]), 1);
        assert_eq!(target.exit_code(), 0x2745);
    }
}

#[test]
fn a_program_asleep_ends_as_the_last_handle_to_its_job_is_closed() {
    const EXTENDED_LIMIT_INFORMATION: u64 = 9;
    const KILL_ON_JOB_CLOSE: u32 = 0x2000;
    for (machine, parallel) in ALL {
        let (target, mut asker) = asleep(machine, parallel);
        let job = job(&mut asker);
        asker.memory.write_bytes(BUFFER, &[0; 144]).unwrap();
        asker.memory.write_u32(BUFFER + 16, KILL_ON_JOB_CLOSE).unwrap();
        assert_eq!(asker.call("SetInformationJobObject", &[job, EXTENDED_LIMIT_INFORMATION, u64::from(BUFFER), 144]), 1);
        assert_eq!(asker.call("CloseHandle", &[job]), 1);
        assert_eq!(target.exit_code(), 0);
    }
}

#[test]
fn a_program_asleep_and_suspended_in_its_sleep_ends_when_it_is_ended() {
    for (machine, parallel) in ALL {
        let (target, mut asker) = asleep(machine, parallel);
        asker.suspend();
        asker.reads_and_writes();
        asker.end(&target, 0x2745);
    }
}
