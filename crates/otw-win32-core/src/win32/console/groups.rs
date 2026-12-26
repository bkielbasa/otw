//! Process groups, and which processes of a console a Ctrl event made
//! with GenerateConsoleCtrlEvent goes to (#2382). As measured on Windows
//! (`scripts/windows-oracle/pipe2382.c ctrl` and `ctrl2`, Server 2025 and
//! 2022, x64 and x86; `testdata/pipe2382-windows.txt`), the sender and a
//! child of it in a console of their own:
//!
//! - A process made with CREATE_NEW_PROCESS_GROUP leads a group named by
//!   its id, and starts with Ctrl+C ignored, as after
//!   SetConsoleCtrlHandler(NULL, TRUE). Any other child is in its
//!   parent's group and starts ignoring Ctrl+C if its parent did when it
//!   made it. SetConsoleCtrlHandler(NULL, FALSE) ends the ignoring.
//! - Group 0: every process of the console. A process that ignores
//!   Ctrl+C does not get it, nor do its handlers; Ctrl+Break it gets.
//! - A group's id: its members only (the sender, outside it, sees
//!   nothing), Ctrl+C too, which the leader takes once it stopped
//!   ignoring it.
//! - The id of a process of the console that leads no group, its parent
//!   in the console too: TRUE, and that process does not get the event;
//!   its parent does. (With a second child there, one of the two
//!   children got it as well in some runs and none in others: not kept,
//!   not done here.)
//! - Any other id (no process's, or a process's whose parent is not of
//!   the console, the sender's own included): FALSE, ERROR_INVALID_PARAMETER.
//!
//! A program that sends Ctrl+Break to the group of a child it made with
//! CREATE_NEW_PROCESS_GROUP, or Ctrl+C to all with itself ignoring it,
//! ended or spared the wrong processes here: an id named one process,
//! whatever it led, and no child started out ignoring Ctrl+C.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;

impl State {
    /// Process `child`, which `parent` makes with creation flags `flags`:
    /// its parent, its group and whether it starts ignoring Ctrl+C.
    pub(super) fn child_group(&mut self, parent: u32, child: u32, flags: u32) {
        let (group, ignores) = self.processes.get(&parent).map_or((0, false), |p| (p.group, p.ignore_ctrl_c));
        let process = self.processes.entry(child).or_default();
        process.parent = parent;
        let leads = flags & CREATE_NEW_PROCESS_GROUP != 0;
        process.group = if leads { child } else { group };
        process.ignore_ctrl_c = leads || ignores;
    }

    /// The processes of `console` a Ctrl event for group `group` goes to;
    /// None when the id names nothing an event can go to.
    pub(super) fn group_targets(&self, console: u32, group: u32) -> Option<Vec<u32>> {
        let pids = self.processes_of(console);
        if group == 0 {
            return Some(pids);
        }
        let members: Vec<u32> = pids.iter().copied().filter(|pid| self.processes.get(pid).is_some_and(|p| p.group == group)).collect();
        if !members.is_empty() {
            return Some(members);
        }
        // A process of the console that leads no group: its parent.
        let parent = pids.contains(&group).then(|| self.processes.get(&group).map_or(0, |p| p.parent))?;
        pids.contains(&parent).then(|| vec![parent])
    }
}

/// GenerateConsoleCtrlEvent(`event`, `group`) by a process of `console`:
/// Err with the error.
pub(super) fn generate(console: u32, event: u32, group: u32) -> Result<(), u32> {
    if event > CTRL_BREAK_EVENT {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let targets = with(|s| s.group_targets(console, group)).ok_or(ERROR_INVALID_PARAMETER)?;
    for pid in targets {
        raise_for(console, event, Some(pid));
    }
    Ok(())
}

#[cfg(test)]
#[path = "groups_tests.rs"]
mod tests;
