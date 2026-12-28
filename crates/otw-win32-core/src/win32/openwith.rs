//! OPENWITH.EXE, built in (#2463): `OpenWith.exe "FILE"` asks the user
//! which program opens a file or a link. It is the command
//! AssocQueryString names for a kind nothing is registered for (measured,
//! `assoc2440.c`), so programs start it themselves with CreateProcess.
//!
//! The picker is the shell's (`explorer::Request::OpenWithFor`). The
//! program waits while it is up and exits with what became of it: 0 when
//! the user chose a program, 1 when they chose none, when the command line
//! names no file or link, when the file is not there, or when no shell is
//! there to ask; it starts nothing itself. (What Windows' own exits with is
//! not measured: it shows a window and waits for the user.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::explorer::{self, Asker, Request};
use crate::win32::{assoc, ApiContext, GuestMemory};

/// The exit codes.
pub const CHOSEN: u32 = 0;
pub const NOT_CHOSEN: u32 = 1;

/// What the command line (its program name first) asks about: a link as it
/// is, a file by its full path. None: nothing named, or no such file.
fn target(ctx: &ApiContext, line: &str) -> Option<String> {
    let rest = crate::win32::regsvr32::arguments(line).trim();
    let named = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next().unwrap_or(""),
        // (`OpenWith.exe %1` without quotes: the rest, spaces and all.)
        None => rest,
    };
    if named.is_empty() {
        return None;
    }
    if assoc::url_scheme(named).is_some() {
        return Some(named.to_string());
    }
    let path = explorer::full_path(ctx, named.as_bytes(), b"");
    let there = crate::win32::crt::host_path_in(ctx, &path).is_some_and(|host| host.is_file());
    there.then(|| String::from_utf8_lossy(&path).into_owned())
}

/// Ask about what `line` names and wait for the answer; the exit code.
/// `wait` lets the desktop run a while and says whether the program still
/// waits: false when it is ending.
pub fn run(ctx: &ApiContext, line: &str, mut wait: impl FnMut() -> bool) -> u32 {
    let Some(file) = target(ctx, line) else {
        eprintln!("[openwith] {line}: no file or link to open");
        return NOT_CHOSEN;
    };
    let mut asker = Asker::default();
    if !explorer::ask(Request::OpenWithFor { file, asker: asker.clone() }) {
        return NOT_CHOSEN;
    }
    loop {
        match asker.answer() {
            Some(true) => return CHOSEN,
            Some(false) => return NOT_CHOSEN,
            None if wait() => {}
            None => return NOT_CHOSEN,
        }
    }
}

/// `OTW_OpenWith`, the program's entry; the exit code.
pub fn program(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let line = crate::win32::command_line_text(ctx, memory);
    let pid = ctx.shared.borrow().pid;
    run(ctx, &line, || {
        memory.pump(true);
        !memory.stopping() && !crate::win32::kobj::with(|k| k.processes.get(&pid).is_some_and(|p| p.terminated))
    })
}

#[cfg(test)]
#[path = "openwith_tests.rs"]
mod tests;
