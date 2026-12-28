//! What a pointer move changed of the shell, for the desktop (#2272): one
//! that only carried a window of the shell's along (its caption held), or
//! sized it (its border held), changed where the window was and where it
//! is, not the whole screen. The desktop composes those two rectangles,
//! once a frame, as for a program's window dragged; anything else of the
//! shell's is a whole frame.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What [`Shell::pointer_moved`] changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moved {
    Nothing,
    /// One of the shell's windows alone: where it was and where it is.
    Window(Rect, Rect),
    /// Something else, or more than that.
    Shell,
}

/// A window of the shell's that goes with the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    Dialog,
    Viewer,
    Markup,
    TaskManager,
    Window(ShellWindow),
}

impl Shell {
    /// The shell's window held by its caption or a border, and where it is.
    fn held_window(&self) -> Option<(Held, Rect)> {
        if let Some(dialog) = self.dialog.as_ref().filter(|d| d.drag.is_some()) {
            return Some((Held::Dialog, dialog.rect));
        }
        if let Some(viewer) = self.viewer.window.as_ref().filter(|v| v.moving_window()) {
            return Some((Held::Viewer, viewer.rect));
        }
        if let Some(markup) = self.screenshots.markup.as_ref().filter(|e| e.moving_window()) {
            return Some((Held::Markup, markup.rect));
        }
        if let Some(window) = self.taskmgr.as_ref().filter(|w| w.drag.is_some()) {
            return Some((Held::TaskManager, window.rect));
        }
        let window = match self.resize {
            Some(Resize { target: Resizable::Settings, .. }) => ShellWindow::Settings,
            Some(Resize { target: Resizable::Explorer, .. }) => ShellWindow::Explorer,
            None if self.settings.as_ref().is_some_and(|w| w.drag.is_some()) => ShellWindow::Settings,
            None if self.get_started.window.as_ref().is_some_and(|w| w.drag.is_some()) => ShellWindow::GetStarted,
            None if self.drag.is_some() => ShellWindow::Explorer,
            None => return None,
        };
        Some((Held::Window(window), self.window_rect(window)?))
    }

    /// Whether a window of the shell's goes with the pointer.
    pub fn window_held(&self) -> bool {
        self.held_window().is_some()
    }

    /// [`pointer_move`](Self::pointer_move), and what of the screen it
    /// changed.
    pub fn pointer_moved(&mut self, x: i32, y: i32) -> Moved {
        let before = self.held_window();
        self.window_moved = false;
        if !self.pointer_move(x, y) {
            return Moved::Nothing;
        }
        match (before, self.held_window()) {
            (Some((held, was)), Some((still, is))) if held == still && self.window_moved && self.painted_each_frame(held) => Moved::Window(was, is),
            _ => Moved::Shell,
        }
    }

    /// Whether the window is painted into each frame, over the background
    /// the desktop keeps (which has the shell's windows not in use), and
    /// nothing of the shell's hangs on it.
    fn painted_each_frame(&self, held: Held) -> bool {
        self.menu.is_none()
            && match held {
                Held::Window(window) => self.window_in_use() == Some(window),
                Held::Dialog | Held::Viewer | Held::Markup | Held::TaskManager => true,
            }
    }
}
