//! The time limit the tests give their `otw-vm` children
//! (`common/limited.rs`, #2893).

#![cfg(unix)]

use std::{process::Command, time::Duration};

use limited::Limited;

#[path = "common/limited.rs"]
mod limited;

#[test]
fn a_child_that_ends_gives_its_status_and_all_it_wrote() {
    // (More than a pipe holds: it is read while the child runs.)
    let output = Command::new("sh").args(["-c", "head -c 300000 /dev/zero; echo said >&2; exit 7"]).output_in_time();
    assert_eq!(output.status.code(), Some(7));
    assert_eq!((output.stdout.len(), &output.stderr[..]), (300_000, &b"said\n"[..]));
}

/// The child stops itself for good: only the limit ends it.
#[test]
#[should_panic(expected = "was still running after 100ms and was ended")]
fn a_child_that_never_ends_fails_the_test() {
    Command::new("sh").args(["-c", "kill -STOP $$"]).output_within(Duration::from_millis(100));
}
