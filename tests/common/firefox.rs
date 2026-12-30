//! Firefox's program folder, its throwaway profile and what a run's log
//! says of its processes (#2966).
//!
//! Include it with `#[path = "common/firefox.rs"] mod firefox;`.

#![allow(dead_code)]

use std::{fs, path::Path};

/// The profile's prefs: only what keeps a run offline and quiet.
pub const USER_JS: &str = include_str!("../firefox/user.js");

/// OTW's own prefs from before it had Direct3D and a sandbox, which the
/// build hosts' 64-bit program folder still has: one process, software
/// drawing, no animations. Nobody's Firefox has the file.
pub const OLD_PREFS: &str = "defaults/pref/otw.js";

/// Copy the program folder `from` to `to` as Mozilla ships it: without
/// [`OLD_PREFS`]. (A copy, not links: the program may write in its folder.)
pub fn copy_program(from: &Path, to: &Path) {
    copy_dir(from, to, &from.join(OLD_PREFS));
}

fn copy_dir(from: &Path, to: &Path, without: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&path, &target, without);
        } else if path != without {
            fs::copy(path, target).unwrap();
        }
    }
}

/// A process the run's first program started, or one of those did.
#[derive(Debug, PartialEq, Eq)]
pub struct Process {
    pub id: String,
    /// Its program and, for one of Firefox's child processes, its kind
    /// (`firefox.exe tab`, `firefox.exe gpu`).
    pub kind: String,
    /// Its exit code, None if the log has none.
    pub exit: Option<u32>,
}

/// The processes of a run's `log` (made with `OTW_TRACE_THREADS`), in the
/// order they started.
pub fn processes(log: &str) -> Vec<Process> {
    let mut found: Vec<Process> = Vec::new();
    // (Not at the line's start: what a program writes itself may end
    // without a line's end.)
    for said in log.lines().filter_map(|line| line.split_once("[process] ").map(|(_, said)| said)) {
        if let Some((name, rest)) = said.split_once(" starts as process ") {
            let Some((id, command_line)) = rest.split_once(" alongside ") else {
                continue;
            };
            let kind = match command_line.rsplit(' ').next() {
                Some(kind) if command_line.contains(" -contentproc ") => format!("{name} {kind}"),
                _ => name.to_string(),
            };
            found.push(Process { id: id.to_string(), kind, exit: None });
        } else if let Some((id, code)) = said.split_once(" (process ").and_then(|(_, rest)| rest.split_once(") exited with 0x")) {
            let code = u32::from_str_radix(code.trim(), 16).ok();
            if let Some(process) = found.iter_mut().rev().find(|p| p.id == id) {
                process.exit = code;
            }
        }
    }
    found
}

/// Whether a process of Firefox's ended as it does on a normal exit. The
/// browser itself ends its GPU and RDD processes with
/// TerminateProcess(1), and the crash reporter it runs to tidy up old
/// pings with 0x7F when it closes meanwhile.
pub fn ended_well(process: &Process) -> bool {
    match (process.kind.as_str(), process.exit) {
        (_, Some(0)) => true,
        ("firefox.exe gpu" | "firefox.exe rdd", Some(1)) => true,
        ("crashreporter.exe", Some(0x7F)) => true,
        _ => false,
    }
}
