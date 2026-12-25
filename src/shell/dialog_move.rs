//! A dialog of the shell's (Run, a message box, a question) moved by its
//! caption (#2295), as any window with a caption moves on Windows, a
//! modal one too: a press on the caption takes hold of it, the pointer
//! moved with the button held carries it, the release lets go. Its
//! buttons, text box and lists are laid out from its rectangle, so they
//! go with it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl Dialog {
    /// The caption but for its close button, in the 100 % layout
    /// ([`Dialog::area`]).
    pub(super) fn caption_rect(&self) -> Rect {
        let r = self.area();
        Rect::new(r.left + 3, r.top + 3, r.right - 3 - CAPTION_BUTTON, r.top + 3 + CAPTION)
    }

    /// Carried to where the pointer (on the screen) has its caption now;
    /// whether it is held at all. Some of the caption stays on the
    /// screen, above the taskbar, as for the shell's windows.
    pub(super) fn drag_to(&mut self, x: i32, y: i32, screen: (i32, i32)) -> bool {
        let Some((grab_x, grab_y)) = self.drag else {
            return false;
        };
        let (w, h) = (self.rect.width(), self.rect.height());
        let left = (x - grab_x).clamp(-w + 40, screen.0 - 40);
        let top = (y - grab_y).clamp(0, (screen.1 - taskbar_height() - self.scale.px(CAPTION)).max(0));
        self.rect = Rect::sized(left, top, w, h);
        true
    }
}

impl Shell {
    /// A left press at (x, y) on the screen: on the dialog's caption it
    /// takes hold of the dialog. Whether it did.
    pub(super) fn dialog_caption_press(&mut self, x: i32, y: i32) -> bool {
        let Some(dialog) = &mut self.dialog else {
            return false;
        };
        let (lx, ly) = dialog.point(x, y);
        if !dialog.caption_rect().contains(lx, ly) {
            return false;
        }
        dialog.drag = Some((x - dialog.rect.left, y - dialog.rect.top));
        true
    }

    /// The pointer moved: the dialog held by its caption goes with it.
    pub(super) fn dialog_drag_move(&mut self, x: i32, y: i32) -> bool {
        let screen = self.screen;
        self.dialog.as_mut().is_some_and(|dialog| dialog.drag_to(x, y, screen))
    }

    /// The button came up: the dialog is let go of.
    pub(super) fn dialog_drag_end(&mut self) {
        if let Some(dialog) = &mut self.dialog {
            dialog.drag = None;
        }
    }

    /// Where the dialog is on the screen (for tests and screen readers).
    pub fn dialog_rect(&self) -> Option<Rect> {
        self.dialog.as_ref().map(|d| d.rect)
    }

    /// Where the dialog's caption (but for its close button) is on the
    /// screen.
    pub fn dialog_caption_rect(&self) -> Option<Rect> {
        self.dialog.as_ref().map(|d| d.on_screen(d.caption_rect()))
    }
}
