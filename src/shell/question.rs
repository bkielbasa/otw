//! The keyboard in the shell's boxes of buttons (#3012), and what keeps
//! typing meant for a program from answering a security question.
//!
//! One button is the chosen one: it is drawn in the accent, Enter and
//! Space press it, and Tab, Shift+Tab and the arrows move the choice
//! round the buttons, as in a Windows message box.
//!
//! The firewall's question and the User Account Control screen come up by
//! themselves, over a program that may be typed in, and take the keyboard
//! at once. A [`Guard`] stands between: a key or a press counts only once
//! the box was on the screen for [`QUIET`] with nothing typed or pressed.
//! One before that does nothing (Escape too: a question nobody saw is not
//! dismissed) and starts the wait again, so a sentence typed on without
//! looking up answers nothing however long it is. A key the box has no
//! use for is typing as well and starts the wait again. A key that
//! repeats never counts: one held since before the box came, or the Enter
//! that opened it. Nothing is answered meanwhile: what was asked about
//! stays blocked.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::cell::Cell;

use super::*;

/// How long a security question is on the screen, with no key and no
/// press, before it takes one: a double click's time, longer than the
/// pauses inside typing.
pub(super) const QUIET: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Not on the screen yet.
    Unseen,
    /// On the screen; the last key or press that did not count (or its
    /// first frame) was then.
    Quiet(Instant),
    /// It takes keys and presses.
    Ready,
}

/// Whether a security question takes a key or a press yet.
pub struct Guard(Cell<State>);

impl Guard {
    pub(super) fn new() -> Self {
        Self(Cell::new(State::Unseen))
    }

    /// The box was drawn on the screen.
    pub(super) fn painted(&self) {
        if self.0.get() == State::Unseen {
            self.0.set(State::Quiet(now()));
        }
    }

    /// The box comes back from under something else: seen afresh.
    pub(super) fn restart(&self) {
        self.0.set(State::Unseen);
    }

    /// Whether a press of the mouse counts.
    pub(super) fn takes_press(&self) -> bool {
        match self.0.get() {
            State::Ready => return true,
            State::Unseen => return false,
            State::Quiet(since) => {
                let at = now();
                if at.duration_since(since) < QUIET {
                    self.0.set(State::Quiet(at));
                    return false;
                }
            }
        }
        self.0.set(State::Ready);
        true
    }

    /// Whether a key counts: `used`, the box does something with it;
    /// `repeats`, it is held and was down before.
    pub(super) fn takes_key(&self, used: bool, repeats: bool) -> bool {
        if !self.takes_press() {
            return false;
        }
        if !used {
            self.0.set(State::Quiet(now()));
        }
        used && !repeats
    }

    /// The user has looked at the box (tests about something else).
    #[cfg(test)]
    pub(super) fn looked_at(&self) {
        self.0.set(State::Ready);
    }
}

/// Whether the key being handled was down already. The desktop tells of
/// each key before the shell gets it.
fn key_repeats() -> bool {
    crate::win32::keystate::held::now().is_some_and(|held| held.repeats())
}

/// A key every box of buttons has a use for.
fn button_key(key: Key) -> bool {
    matches!(key, Key::Tab | Key::Left | Key::Right | Key::Up | Key::Down | Key::Enter | Key::Escape | Key::Char(' '))
}

impl DialogKind {
    /// The button chosen when the box comes up: the first, but for a
    /// program that does not respond, which is waited for.
    pub(super) fn first_choice(&self) -> usize {
        usize::from(matches!(self, DialogKind::Hung(_)))
    }

    /// Whether the keys move the choice between its buttons (the boxes
    /// with a text box, and "Replace or Skip Files", have keys of their
    /// own).
    fn choice_moves(&self) -> bool {
        match self {
            DialogKind::Message | DialogKind::Confirm(_) | DialogKind::Prompt(_) | DialogKind::Overwrite | DialogKind::Hung(_) | DialogKind::Stopped | DialogKind::OpenWith(_) => true,
            DialogKind::Run(_) | DialogKind::Extract { .. } | DialogKind::SaveAs { .. } | DialogKind::Conflict(_) => false,
        }
    }
}

/// What a key does to a box's chosen button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ButtonKey {
    /// Nothing: the box's own keys.
    Other,
    Moved,
    Press(DialogButton),
}

impl Dialog {
    /// Move the choice, or press the button chosen.
    pub(super) fn button_key(&mut self, key: Key, mods: Mods) -> ButtonKey {
        // (Ctrl+Tab and the like move nothing.)
        let moves = matches!(key, Key::Tab | Key::Left | Key::Right | Key::Up | Key::Down);
        if !self.kind.choice_moves() || (moves && (mods.ctrl || mods.alt)) {
            return ButtonKey::Other;
        }
        // (In Open with, Up and Down are the list's, and Space ticks the
        // box until the choice was moved to Cancel.)
        let list = matches!(self.kind, DialogKind::OpenWith(_));
        let buttons = Shell::dialog_buttons(self);
        let count = buttons.len();
        let step = match key {
            Key::Tab if mods.shift => count - 1,
            Key::Tab | Key::Right => 1,
            Key::Left => count - 1,
            Key::Down if !list => 1,
            Key::Up if !list => count - 1,
            Key::Char(' ') if list && self.chosen == 0 => return ButtonKey::Other,
            Key::Enter | Key::Char(' ') => return buttons.get(self.chosen).map_or(ButtonKey::Other, |b| ButtonKey::Press(b.0)),
            _ => return ButtonKey::Other,
        };
        self.chosen = (self.chosen + step) % count;
        ButtonKey::Moved
    }

    /// Whether a key counts: always, but for a system prompt that was not
    /// looked at yet.
    pub(super) fn takes_key(&self, key: Key) -> bool {
        !matches!(self.kind, DialogKind::Prompt(_)) || self.guard.takes_key(button_key(key), key_repeats())
    }

    /// The same for a press of the mouse.
    pub(super) fn takes_press(&self) -> bool {
        !matches!(self.kind, DialogKind::Prompt(_)) || self.guard.takes_press()
    }
}

impl elevate::Screen {
    /// Whether a key counts: a consent screen's once it was looked at.
    /// (Typing answers nothing where a password is asked for.)
    pub(super) fn takes_key(&self, key: Key) -> bool {
        self.mode == elevate::Mode::Credentials || self.guard.takes_key(button_key(key) || matches!(key, Key::Char('y' | 'Y' | 'n' | 'N')), key_repeats())
    }

    /// The same for a press of the mouse.
    pub(super) fn takes_press(&self) -> bool {
        self.mode == elevate::Mode::Credentials || self.guard.takes_press()
    }
}

#[cfg(test)]
impl Shell {
    /// The user has looked at the security question that is up, if one is
    /// (tests about something else).
    pub(super) fn question_looked_at(&self) {
        if let Some(dialog) = &self.dialog {
            dialog.guard.looked_at();
        }
        if let Some(screen) = &self.elevation {
            screen.guard.looked_at();
        }
    }
}
