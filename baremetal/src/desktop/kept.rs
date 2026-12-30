//! What the desktop shows of a program whose lock is busy (#563): its
//! windows and taskbar buttons as the last frame took them, each window
//! "not responding" by its own thread's looks for messages, not because
//! the desktop could not have the lock (#2026;
//! `published::kept_window_hung`).

use alloc::vec::Vec;

use otw_vm::shell::Task;
use otw_vm::win32::procs::{shown_title, Heartbeat, NOT_RESPONDING};
use otw_vm::win32::published::{self, View};

use super::{Kept, Shot};

/// Each top-level window's thread, for [`Kept`].
pub(super) fn threads(gui: &otw_vm::win32::GuiState) -> Vec<(u32, u32)> {
    published::window_threads(gui)
}

impl Kept {
    /// As a frame shows it while its program keeps its lock, at `now`
    /// (`procs::now`): a window whose thread does not answer washed out,
    /// its button saying so; one whose thread answers again as it is.
    pub(super) fn shown(&self, beat: Option<&Heartbeat>, now: u64) -> (View, Vec<Task>, Vec<Shot>) {
        let mut tasks = self.tasks.clone();
        let mut shots = self.shots.clone();
        for task in &mut tasks {
            let title = task.label.strip_suffix(NOT_RESPONDING).unwrap_or(&task.label);
            task.label = shown_title(title, published::kept_window_hung(beat, &self.threads, task.window.1, now));
        }
        for shot in &mut shots {
            shot.hung = published::kept_window_hung(beat, &self.threads, shot.hwnd, now);
            // (Nothing copied for this frame: what the last one showed.)
            shot.changed = otw_vm::win32::gdi::Changed::Nothing;
        }
        (self.view.clone(), tasks, shots)
    }

    /// Whether its window does not answer: the one at (x, y) of the
    /// screen, else `front` if it is one of its windows, else its window
    /// drawn on top.
    pub(super) fn hung(&self, beat: Option<&Heartbeat>, front: Option<u32>, at: Option<(i32, i32)>, now: u64) -> bool {
        let at = at.and_then(|(x, y)| published::window_at(core::slice::from_ref(&self.view), x, y)).map(|(_, hwnd)| hwnd);
        let front = front.filter(|hwnd| self.threads.iter().any(|&(window, _)| window == *hwnd));
        at.or(front).or_else(|| self.shots.last().map(|s| s.hwnd)).is_some_and(|hwnd| published::kept_window_hung(beat, &self.threads, hwnd, now))
    }
}
