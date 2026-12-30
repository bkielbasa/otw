//! Where the headless runner's scripted input goes when the process that
//! has it ends (see [`super`]). OTW's own test tool: no program sees it.
//!
//! One lent to a program at its start goes back up to its parent, or the
//! nearest ancestor still running, windows or not: a launcher that waits
//! for it may make its window later (#2034). One handed over to the
//! process with the foreground window (`super::hand_over`) goes back to a
//! process that has windows (#2309): the one that handed it over need not
//! be the parent, and the one that ends may be a helper (a GIMP plug-in).
//!
//! A helper is lent none, but its dialog can be answered while a process
//! above it has steps left: they go to the foreground window's process
//! (`super::script_destination`). [`Kernel::script_above`] says so.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::kobj::{Kernel, KEY_MESSAGES};
use crate::win32::spawn::Script;

impl Kernel {
    /// Process `pid` has steps of the scripted input `left` to play, or
    /// none.
    pub fn note_script(&mut self, pid: u32, left: bool) {
        if left {
            self.script_playing.insert(pid);
        } else {
            self.script_playing.remove(&pid);
        }
    }

    /// Whether a running process that started `pid` (directly or not) has
    /// scripted input left, its own or waiting for it (#2939).
    pub fn script_above(&self, pid: u32) -> bool {
        let waiting = self.scripts.iter().filter(|(_, script)| script.has_input()).map(|(&to, _)| to);
        waiting
            .chain(self.script_playing.iter().copied())
            .any(|to| to != pid && self.running(to) && crate::win32::foreground::descends(self, pid, to))
    }

    /// Process `pid` ended with what is left of the scripted input it had:
    /// it goes on to another process (see above; none: it is dropped). An
    /// empty one only says so to who waits for it.
    pub fn give_back_script(&mut self, pid: u32, script: Script) {
        let giver = self.script_givers.remove(&pid);
        let ancestor = self.script_ancestor(pid);
        if !script.has_input() {
            // Nothing is left: both who may wait for it look no longer.
            let giver = giver.filter(|&g| g != pid && self.running(g));
            for to in [giver, ancestor].into_iter().flatten() {
                self.scripts.entry(to).or_default();
                self.woken.push((to, KEY_MESSAGES));
            }
            return;
        }
        let to = match giver {
            Some(giver) => self.script_heir(pid, giver, ancestor),
            None => ancestor,
        };
        let Some(to) = to else {
            return;
        };
        let slot = self.scripts.entry(to).or_default();
        slot.commands.extend(script.commands);
        slot.wait = script.wait;
        slot.until = script.until;
        // (The run waits for it, its first program ended or not.)
        self.script_holders.insert(to);
        self.woken.push((to, KEY_MESSAGES));
    }

    /// The parent of `pid`, or the nearest ancestor still running.
    fn script_ancestor(&self, pid: u32) -> Option<u32> {
        let mut to = self.processes.get(&pid).map_or(0, |p| p.parent);
        for _ in 0..64 {
            match self.processes.get(&to) {
                Some(process) if process.exit.is_some() => to = process.parent,
                Some(_) => return Some(to),
                // The headless runner's first program (`tid::first_program`,
                // no longer 1 since #1931) is not among the processes
                // started; 0 is no process. (#2034: with `1` here, the
                // input an elevated or helper child gave back to it was
                // dropped, and msiexec's last message box waited for an
                // Enter that never came.)
                None => return (to == crate::win32::tid::first_program()).then_some(to),
            }
        }
        Some(to)
    }

    /// Who gets the input `pid` was handed by `giver`: one with windows
    /// (`giver`, the foreground window's process, the ancestor, any of the
    /// run's), else `giver` or the ancestor while they run.
    fn script_heir(&self, pid: u32, giver: u32, ancestor: Option<u32>) -> Option<u32> {
        let first = crate::win32::tid::first_program();
        let windowed = |to: u32| to != pid && self.running(to) && !self.top_levels_of(to).is_empty();
        let ours = |to: u32| crate::win32::foreground::descends(self, to, first);
        let foreground = Some(self.foreground.pid).filter(|&to| ours(to));
        [Some(giver), foreground, ancestor]
            .into_iter()
            .flatten()
            .find(|&to| windowed(to))
            .or_else(|| self.top_levels.iter().map(|w| w.pid).filter(|&to| windowed(to) && ours(to)).min())
            .or_else(|| Some(giver).filter(|&to| to != pid && self.running(to)))
            .or(ancestor)
    }
}
