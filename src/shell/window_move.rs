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

/// A window of the shell's that can go with the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Held {
    Dialog,
    Viewer,
    Markup,
    TaskManager,
    Window(ShellWindow),
}

impl Shell {
    /// The shell's window held by its caption or a border, and where it is.
    fn held_window(&self) -> Option<(Held, Rect)> {
        let held = if self.dialog.as_ref().is_some_and(|d| d.drag.is_some()) {
            Held::Dialog
        } else if self.viewer.window.as_ref().is_some_and(|v| v.moving_window()) {
            Held::Viewer
        } else if self.screenshots.markup.as_ref().is_some_and(|e| e.moving_window()) {
            Held::Markup
        } else if self.taskmgr.as_ref().is_some_and(|w| w.drag.is_some()) {
            Held::TaskManager
        } else {
            Held::Window(match self.resize {
                Some(Resize { target: Resizable::Settings, .. }) => ShellWindow::Settings,
                Some(Resize { target: Resizable::Explorer, .. }) => ShellWindow::Explorer,
                None if self.settings.as_ref().is_some_and(|w| w.drag.is_some()) => ShellWindow::Settings,
                None if self.get_started.window.as_ref().is_some_and(|w| w.drag.is_some()) => ShellWindow::GetStarted,
                None if self.drag.is_some() => ShellWindow::Explorer,
                None => return None,
            })
        };
        Some((held, self.place_of(held)?))
    }

    /// Where one of the shell's windows draws on the screen, when open.
    pub(super) fn place_of(&self, window: Held) -> Option<Rect> {
        match window {
            // (Run with its list of suggestions, which reaches out of it.)
            Held::Dialog => self.dialog.as_ref().map(|dialog| {
                let list = Self::run_list_frame(dialog).map(|list| dialog.on_screen(list));
                list.map_or(dialog.rect, |list| dialog.rect.union(&list))
            }),
            Held::Viewer => self.viewer.window.as_ref().map(|v| v.rect),
            Held::Markup => self.screenshots.markup.as_ref().map(|e| e.rect),
            Held::TaskManager => self.taskmgr.as_ref().map(|w| w.rect),
            Held::Window(window) => self.window_rect(window),
        }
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
            (Some((held, was)), Some((still, is))) if held == still && self.window_moved && self.painted_each_frame(held) => {
                // (Sized: laid out again.)
                match (was.width(), was.height()) == (is.width(), is.height()) {
                    true => self.window_only_moved(),
                    false => self.window_changed(),
                }
                Moved::Window(was, is)
            }
            _ => {
                self.window_changed();
                Moved::Shell
            }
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
