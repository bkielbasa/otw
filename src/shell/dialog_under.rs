//! The Menu over a dialog of the shell's (#2297), as Windows' Start menu
//! opens over a message box of the shell's (the box is modal to its
//! owner only): the logo key or Ctrl+Esc with a dialog up (Run, its
//! "Cannot find the file" box, a question) opens the Menu over it.
//!
//! The shell has one dialog at a time (`Shell::dialog`), the one with the
//! keyboard and the pointer. While the Menu is open over a dialog, that
//! dialog waits in `Shell::dialogs_under`: it is painted where it was,
//! under the Menu, and is not the one a key or a press answers; so the
//! Menu's keys, its painting and its presses need no order of their own.
//! It is the shell's dialog again as soon as the Menu is closed and no
//! other dialog is up ([`Shell::dialog_settle`], after every key and
//! press).
//!
//! A Menu command that shows a dialog of its own (Shut Down..., Run...,
//! a program that is not found) does not replace the one underneath, as
//! it would in the one place the shell has: the new one is shown over
//! it, and the one underneath comes back when that is answered. Nothing
//! asked is dropped this way: a file conflict's question, an archive's
//! "replace?" or a firewall prompt under the Menu is still answered.
//! The Menu opened over that second dialog puts it on the same pile.
//! Logging on or off and a session-ending screen take them all away, as
//! they take the dialog.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl Shell {
    /// A dialog of the shell's is up, or waits under the Menu or under
    /// another dialog.
    pub(super) fn dialog_up(&self) -> bool {
        self.dialog.is_some() || !self.dialogs_under.is_empty()
    }

    /// The Menu is open over a dialog.
    pub fn menu_over_dialog(&self) -> bool {
        self.grid_open() && self.dialog.is_none() && !self.dialogs_under.is_empty()
    }

    /// The Menu is about to open: the dialog that is up waits under it,
    /// let go of if it was held by its caption.
    pub(super) fn dialog_goes_under(&mut self) {
        if let Some(mut dialog) = self.dialog.take() {
            dialog.drag = None;
            self.dialogs_under.push(dialog);
        }
    }

    /// After a key or a press: with the Menu closed and no dialog up, the
    /// dialog on top of those that wait is the shell's dialog again. (A
    /// security question is looked at afresh: what closed the box over it
    /// does not answer it, #3012.)
    pub(super) fn dialog_settle(&mut self) {
        if self.dialog.is_none() && !self.grid_open() {
            self.dialog = self.dialogs_under.pop();
            if let Some(dialog) = &self.dialog {
                dialog.guard.restart();
            }
        }
    }

    /// A press while the Menu is open over a dialog or a file job's
    /// progress window (#2331): outside the Menu it closes it and is
    /// theirs (a button answers at once, as a click on a message box
    /// under Windows' Start menu does).
    pub(super) fn menu_over_dialog_press(&mut self, x: i32, y: i32) {
        let over = self.menu_over_dialog() || (self.grid_open() && self.job_shown());
        if over &&!self.grid.as_ref().is_some_and(|panel| panel.layout.rect.contains(x, y)) && !self.menu.as_ref().is_some_and(|m| m.menu.contains(x, y)) {
            self.close_grid();
            // (Not looked at afresh: it is the box that was pressed.)
            if self.dialog.is_none() {
                self.dialog = self.dialogs_under.pop();
            }
        }
    }

    /// The dialogs that wait, the oldest first, each where it was.
    pub(super) fn paint_dialogs_under(&self, p: &mut Painter<'_>) {
        for dialog in &self.dialogs_under {
            self.paint_dialog(p, dialog);
        }
    }

    /// The session's screens take every dialog away.
    pub(super) fn drop_dialogs(&mut self) {
        self.dialog = None;
        self.dialogs_under.clear();
    }

    /// The archive job was cancelled: its "replace?" question that waits
    /// has nothing to answer.
    pub(super) fn drop_job_question_under(&mut self) {
        self.dialogs_under.retain(|d| !matches!(d.kind, DialogKind::Overwrite));
    }

    /// The titles of the dialogs that wait under the Menu or under the
    /// dialog that is up, the oldest first (for tests and screen
    /// readers).
    pub fn dialogs_under_titles(&self) -> Vec<&str> {
        self.dialogs_under.iter().map(|d| d.title.as_str()).collect()
    }

    /// Where the dialog on top of those that wait is on the screen.
    pub fn dialog_under_rect(&self) -> Option<Rect> {
        self.dialogs_under.last().map(|d| d.rect)
    }
}
