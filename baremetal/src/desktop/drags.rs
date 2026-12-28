//! A window dragged or sized by the pointer, from the reports to what is
//! routed (#2272): the reports waiting are one move (`moves`), and a move
//! while a program's move loop has the mouse goes to that program at once,
//! whatever is under the pointer: asked of the windows there, a report that
//! ran ahead of the window onto another program's went to that one, and the
//! window dragged stayed behind.

use super::*;

/// The program one of whose threads is in the move/size loop of a window
/// held by the button, if any (read without its lock, `published`).
pub(super) fn move_program() -> Option<u64> {
    RUNNING.lock().unwrap().0.iter().find(|r| r.shown.moves_window()).map(|r| r.id)
}

impl Desktop {
    /// Whether a window goes with the pointer: a program's or the shell's,
    /// a button held.
    pub(super) fn window_held(&self) -> bool {
        self.input.buttons != 0 && (self.shell.window_held() || move_program().is_some())
    }

    /// The moves read and joined into one (`moves::Waiting`), carried out.
    /// Whether the shell changed.
    pub(super) fn carry_moves(&mut self) -> bool {
        match self.input.waiting.take() {
            Some((x, y)) => self.pointer_now(x, y, self.input.buttons, 0, 0),
            None => false,
        }
    }
}
