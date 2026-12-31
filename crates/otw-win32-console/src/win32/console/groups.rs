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
//! And (#2404, `ctrl2404.c pgid`, `grp`, `lead`, `nocon`;
//! `testdata/ctrl2404-windows.txt`):
//!
//! - The group a process is in is in its process parameters
//!   (ProcessGroupId, at 0x408 of a 64-bit process's and 0x29C of a 32-bit
//!   one's): its own id when it was made with CREATE_NEW_PROCESS_GROUP,
//!   else its parent's group, whatever else it was made with
//!   (DETACHED_PROCESS, CREATE_NEW_CONSOLE, CREATE_NO_WINDOW). A program
//!   reads it there and sends an event to "its own group": that id is
//!   usually no process of the console's (its leader is an ancestor far
//!   away), and the event goes to the console's processes of that group,
//!   the sender included. Here a process nothing made (the first one)
//!   leads its own group, which Windows answers the same way (`lead`).
//! - The id of a process that is not of the sender's console (a GUI
//!   program, one made with DETACHED_PROCESS, CREATE_NEW_CONSOLE or
//!   CREATE_NO_WINDOW), its parent of the console: TRUE, and nobody gets
//!   the event. Such a child gets none sent to group 0 or to its parent's
//!   group either.
//! - A sender without a console (DETACHED_PROCESS, after FreeConsole):
//!   FALSE, ERROR_INVALID_HANDLE.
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
    /// The process group `pid` is in: the one it was made in, or its own
    /// (a process nothing here made leads one).
    pub(super) fn group_of(&self, pid: u32) -> u32 {
        match self.processes.get(&pid).map(|p| p.group) {
            Some(group) if group != 0 => group,
            _ => pid,
        }
    }

    /// Process `child`, which `parent` makes with creation flags `flags`:
    /// its parent, its group and whether it starts ignoring Ctrl+C.
    pub(super) fn child_group(&mut self, parent: u32, child: u32, flags: u32) {
        let group = self.group_of(parent);
        let ignores = self.processes.get(&parent).is_some_and(|p| p.ignore_ctrl_c);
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
        let members: Vec<u32> = pids.iter().copied().filter(|&pid| self.group_of(pid) == group).collect();
        if !members.is_empty() {
            return Some(members);
        }
        let parent = self.processes.get(&group).map(|p| p.parent).filter(|parent| pids.contains(parent))?;
        // A process of the console that leads no group: its parent. One
        // that is not of the console (it has none, or another): nobody.
        Some(if pids.contains(&group) { vec![parent] } else { Vec::new() })
    }
}

/// The process group `pid` is in, as its process parameters name it.
pub fn group_of(pid: u32) -> u32 {
    with(|s| s.group_of(pid))
}

/// GenerateConsoleCtrlEvent(`event`, `group`) by a process of `console`:
/// Err with the error.
pub(super) fn generate(console: u32, event: u32, group: u32) -> Result<(), u32> {
    woken(console, queue(console, event, group)?);
    Ok(())
}

/// The event queued for the processes it goes to: those to interrupt, or
/// the error.
fn queue(console: u32, event: u32, group: u32) -> Result<Vec<u32>, u32> {
    if event > CTRL_BREAK_EVENT {
        return Err(ERROR_INVALID_PARAMETER);
    }
    with(|s| {
        let targets = s.group_targets(console, group).ok_or(ERROR_INVALID_PARAMETER)?;
        Ok(targets.into_iter().flat_map(|pid| s.raise_targets(console, event, Some(pid))).collect())
    })
}

#[cfg(test)]
#[path = "groups_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "ctrl2404_tests.rs"]
mod ctrl2404_tests;
