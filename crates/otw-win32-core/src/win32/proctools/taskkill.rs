//! TASKKILL.EXE, built in (#3053): ends processes chosen by `/pid`, `/im`
//! (an image name, `*` only with a `/fi` filter) or `/fi` filters, with
//! `/t` (their children too) and `/f` (end them; without it a process
//! with windows is asked to close, WM_CLOSE to each, as Task Manager's
//! End task does).
//!
//! Measured (`scripts/windows-oracle/proctools3053.c`, kept as
//! testdata/proctools3053-windows.txt): without `/f` a window-less process
//! is refused ("can only be terminated forcefully"), one that ignores
//! WM_CLOSE is still asked (SUCCESS, and it keeps running); with `/f` a
//! process that does not answer ends; `/pid` and `/im` with no process
//! give 128 ("not found"), as does a mix with one that ended; a bad option
//! or filter gives 1; the system's (PID 4) is refused (1) to everyone, an
//! elevated one to a program without elevation. Not measured: another
//! user's process (Task Manager's rule, `procs::may_end`), and SYSTEM's
//! ([`is_system`]). The wording is OTW's, with the SUCCESS:, ERROR: and
//! INFO: starts scripts look for; the ERROR: lines go to the standard
//! error.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::filter::{self, Filter};
use crate::win32::procs::{self, Info};
use crate::win32::security::Token;

/// The usage text (`/?`).
pub const USAGE: &str = "Ends processes.\r\n\r\nTASKKILL [/fi filter]... [/pid id | /im name]... [/t] [/f]\r\n\r\n  /pid id        A process by its id (several may be given).\r\n  /im name       Processes by image name; * matches any text, but only\r\n                 together with a /fi filter.\r\n  /fi filter     Ends the processes the filter holds for (see TASKLIST /?).\r\n  /t             Ends the processes' children as well.\r\n  /f             Ends them at once. Without it a process with windows is\r\n                 asked to close; one without a window needs /f.\r\n  /?             This help.\r\n";

/// The exit codes: 0 when all went well, 1 on an error, 128 when a process
/// asked for is not there.
pub const EXIT_ERROR: u32 = 1;
pub const EXIT_NOT_FOUND: u32 = 128;

/// What names the processes to end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// A PID as given (a text that is no number is not found, as Windows).
    Pid(String),
    Image(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Options {
    pub picks: Vec<Pick>,
    pub filters: Vec<Filter>,
    pub force: bool,
    pub tree: bool,
    pub help: bool,
}

/// Read the options of a command line (its words after the program's name).
/// The error text is what to print, with exit code 1.
pub fn parse(words: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut i = 0;
    while i < words.len() {
        let word = filter::option(&words[i]);
        match word.as_str() {
            "/?" => options.help = true,
            "/f" => options.force = true,
            "/t" => options.tree = true,
            "/pid" | "/im" => {
                let value = words.get(i + 1).ok_or_else(|| format!("ERROR: {word} needs a value.\r\n"))?;
                options.picks.push(if word == "/pid" { Pick::Pid(value.clone()) } else { Pick::Image(value.clone()) });
                i += 1;
            }
            "/fi" => {
                let value = words.get(i + 1).ok_or_else(|| "ERROR: /fi needs a filter.\r\n".to_string())?;
                let filter = filter::parse(value).ok_or_else(|| format!("ERROR: The filter \"{value}\" cannot be recognized.\r\n"))?;
                options.filters.push(filter);
                i += 1;
            }
            _ => return Err(format!("ERROR: Unknown option '{}'.\r\nType \"TASKKILL /?\" for usage.\r\n", words[i])),
        }
        i += 1;
    }
    Ok(options)
}

/// What one process's ending comes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Ended,
    Asked,
    NoWindow,
    Refused,
}

/// Something to print: an error (to the standard error) or not (to the
/// standard output).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub error: bool,
    pub text: String,
}

impl Said {
    pub fn text(text: String) -> Self {
        Said { error: false, text }
    }

    pub fn error(text: String) -> Self {
        Said { error: true, text }
    }
}

/// What the system knows of a process and does to it: asking its windows
/// to close and ending it. Separate, so the rules can be tested without a
/// process.
pub trait Ops {
    /// Whether the caller reaches the process at all: not one outside its
    /// sandbox (its desktop, its job).
    fn reaches(&self, info: &Info) -> bool;
    /// Whether a service runs in the process.
    fn hosts_service(&self, pid: u32) -> bool;
    /// WM_CLOSE to its visible windows; whether it has any.
    fn ask_to_close(&mut self, pid: u32) -> bool;
    /// End it with exit code 1; whether it ended.
    fn end(&mut self, pid: u32) -> bool;
}

/// Whether a process is the system's, which nobody ends: PID 0 or 4, or
/// one running as SYSTEM that is no service's (the Restart Manager's rule,
/// `rstrtmgr`). A service's process an administrator ends, as installers
/// do before they replace its files.
pub fn is_system(info: &Info, hosts_service: bool) -> bool {
    matches!(info.pid, procs::api::IDLE_PID | procs::api::SYSTEM_PID) || (info.token.user.sid == super::tasklist::system_sid() && !hosts_service)
}

/// Whether `actor` may end `info` at all (its own rights, not the system's).
pub fn may_end(actor: &Token, me: u32, info: &Info, ops: &dyn Ops) -> bool {
    info.pid != me && !is_system(info, ops.hosts_service(info.pid)) && procs::may_end(actor, &info.token) && ops.reaches(info)
}

/// Ends one process: by a window's close request, or by force.
pub fn end_one(info: &Info, actor: &Token, me: u32, force: bool, ops: &mut dyn Ops) -> Step {
    if !may_end(actor, me, info, &*ops) {
        return Step::Refused;
    }
    if force {
        return if ops.end(info.pid) { Step::Ended } else { Step::Refused };
    }
    if ops.ask_to_close(info.pid) {
        Step::Asked
    } else {
        Step::NoWindow
    }
}

/// Carry out one command on the processes `infos` (the system's included),
/// returning what to print and the exit code. `me` is the caller's PID
/// (never ended).
pub fn run(options: &Options, infos: &[Info], actor: &Token, me: u32, ops: &mut dyn Ops) -> (Vec<Said>, u32) {
    if options.help {
        return (vec![Said::text(USAGE.to_string())], 0);
    }
    if options.picks.is_empty() && options.filters.is_empty() {
        return (vec![Said::error("ERROR: Nothing to end: give /pid, /im or /fi.\r\nType \"TASKKILL /?\" for usage.\r\n".to_string())], EXIT_ERROR);
    }
    let now = procs::now();
    let mut out: Vec<Said> = Vec::new();
    let mut not_found = false;
    let mut targets: Vec<&Info> = Vec::new();
    let passes = |info: &Info| {
        let row = super::tasklist::row(info, now);
        filter::all_match(&options.filters, &row)
    };
    if options.picks.is_empty() {
        targets.extend(infos.iter().filter(|info| passes(info)));
        if targets.is_empty() {
            return (vec![Said::text(format!("{}\r\n", super::tasklist::NONE_MATCH))], 0);
        }
    }
    for pick in &options.picks {
        let found: Vec<&Info> = match pick {
            Pick::Pid(text) => text.parse::<u32>().ok().and_then(|pid| infos.iter().find(|i| i.pid == pid)).filter(|i| passes(i)).into_iter().collect(),
            Pick::Image(pattern) => {
                // (Without a filter a `*` is a letter, which no name has.)
                let named = !pattern.contains('*') || !options.filters.is_empty();
                infos.iter().filter(|i| named && filter::wild_equal(pattern, i.name()) && passes(i)).collect()
            }
        };
        if found.is_empty() {
            let text = match pick {
                Pick::Pid(text) | Pick::Image(text) => text,
            };
            out.push(Said::error(format!("ERROR: The process \"{text}\" not found.\r\n")));
            not_found = true;
        }
        targets.extend(found);
    }
    let mut done: Vec<u32> = Vec::new();
    // (What the exit code makes of the outcomes: see `exit_code`.)
    let (mut any_ok, mut any_error) = (false, false);
    for target in targets {
        // The children, the deepest first, then the root (as Windows lists
        // them). Not the system's: every program descends from those.
        let mut order: Vec<u32> = Vec::new();
        if options.tree && !is_system(target, ops.hosts_service(target.pid)) {
            let mut tree = procs::tree(target.pid, infos);
            tree.retain(|pid| *pid != target.pid);
            order.extend(tree.iter().rev());
        }
        order.push(target.pid);
        for pid in order {
            if done.contains(&pid) {
                continue;
            }
            done.push(pid);
            let Some(info) = infos.iter().find(|i| i.pid == pid) else {
                continue;
            };
            let who = if pid == target.pid { String::new() } else { format!(", child of PID {}", info.parent) };
            let name = format!("{} (PID {pid}{who})", info.name());
            let said = match end_one(info, actor, me, options.force, ops) {
                Step::Ended => Said::text(format!("SUCCESS: Ended {name}.\r\n")),
                Step::Asked => Said::text(format!("SUCCESS: Asked {name} to close.\r\n")),
                Step::NoWindow => Said::error(format!("ERROR: {name} has no window to close; end it with /f.\r\n")),
                Step::Refused => Said::error(format!("ERROR: Access is denied to {name}.\r\n")),
            };
            any_ok |= !said.error;
            any_error |= said.error;
            out.push(said);
        }
    }
    (out, exit_code(not_found, any_ok, any_error))
}

/// The exit code of a command, from what happened to its processes
/// (measured, #3053): a process asked for that is not there gives 128
/// whatever else happened; otherwise 0 when one process was ended or asked
/// to close (even with others refused: a mix of SUCCESS and ERROR lines
/// exits 0); otherwise 1 when something was refused; else 0.
pub fn exit_code(not_found: bool, any_ok: bool, any_error: bool) -> u32 {
    if not_found {
        EXIT_NOT_FOUND
    } else if any_ok {
        0
    } else if any_error {
        EXIT_ERROR
    } else {
        0
    }
}
