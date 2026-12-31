//! TASKLIST.EXE and TASKKILL.EXE's entries (`spawn::builtin_stub`): the
//! command line carried out on the processes that run, what it says
//! printed (errors to the standard error, so `2>nul` hides them; the rest
//! to the standard output) and the exit code given back.
//!
//! The entries are functions any program may call, so they do nothing the
//! caller could not do itself: a process is ended as TerminateProcess ends
//! it, asked to close as PostMessage asks it, and what is told of it is
//! what EnumWindows and a module snapshot would tell.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::taskkill::Said;
use super::{taskkill, tasklist};
use crate::win32::procs::{self, Info};
use crate::win32::security::Token;
use crate::win32::services::sc;
use crate::win32::{sandbox, ApiContext, ApiOutcome, GuestMemory};

/// The entry of TASKLIST.EXE.
pub const TASKLIST: &str = "OTW_TaskList";
/// The entry of TASKKILL.EXE.
pub const TASKKILL: &str = "OTW_TaskKill";

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, TASKLIST | TASKKILL).then_some(0)
}

/// The entry's work: what it prints and the exit code.
pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, _args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let line = crate::win32::command_line_text(ctx, memory);
    // (The first word is the program's name.)
    let words: Vec<String> = sc::words(&line).into_iter().skip(1).collect();
    let (said, code) = match name {
        TASKLIST => match tasklist::parse(&words) {
            Ok(options) => (vec![Said::text(tasklist::run(&options, &processes(ctx, memory), procs::now()))], 0),
            Err(text) => (vec![Said::error(text)], 1),
        },
        _ => match taskkill::parse(&words) {
            Ok(options) => {
                let infos = processes(ctx, memory);
                let actor = crate::win32::security::handles::effective(ctx);
                let me = ctx.shared.borrow().pid;
                taskkill::run(&options, &infos, &actor, me, &mut Kernel { ctx })
            }
            Err(text) => (vec![Said::error(text)], 1),
        },
    };
    for said in said {
        sc::print_to(ctx, memory, if said.error { crate::win32::console_base::STD_ERROR } else { crate::win32::console_base::STD_OUTPUT }, &said.text);
    }
    Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) })
}

/// The processes that run, each with what this one may see of it.
fn processes(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<Info> {
    let mut infos = procs::api::all(ctx, memory);
    let (me, token) = {
        let shared = ctx.shared.borrow();
        (shared.pid, shared.token.clone())
    };
    for info in &mut infos {
        seen_by(&token, sandbox::may_reach(me, info.pid), info);
    }
    infos
}

/// Take from `info` what a process running as `actor` may not see: the
/// modules of one it may not open for them (as `CreateToolhelp32Snapshot`
/// refuses), the windows of one it does not reach (`reaches`:
/// `sandbox::may_reach`).
pub fn seen_by(actor: &Token, reaches: bool, info: &mut Info) {
    if !procs::may_end(actor, &info.token) {
        info.modules.clear();
    }
    if !reaches {
        info.windows.clear();
    }
}

/// The kernel's side of a process's end: its windows' close requests and
/// its ending, as TerminateProcess ends another program.
struct Kernel<'a> {
    ctx: &'a ApiContext,
}

impl taskkill::Ops for Kernel<'_> {
    /// The process's own token decides too, not only the one its thread
    /// has on: TerminateProcess goes by it.
    fn reaches(&self, info: &Info) -> bool {
        let (me, may) = {
            let shared = self.ctx.shared.borrow();
            (shared.pid, procs::may_end(&shared.token, &info.token))
        };
        may && sandbox::may_reach(me, info.pid)
    }

    fn hosts_service(&self, pid: u32) -> bool {
        !crate::win32::services::services_of(pid).is_empty()
    }

    fn ask_to_close(&mut self, pid: u32) -> bool {
        procs::ask_to_close(pid)
    }

    fn end(&mut self, pid: u32) -> bool {
        crate::win32::ipc::end_other_process(self.ctx, pid, 1).is_ok()
    }
}
