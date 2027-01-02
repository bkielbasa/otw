//! The keyboard in the shell's dialogs (#3012, #3019), and what keeps
//! typing meant for a program from answering a security question.
//!
//! One button is the chosen one: it is drawn in the accent, and Enter
//! presses it (Space too when a button has the keyboard). Tab and
//! Shift+Tab go round everything in the box (its text field, list, link
//! or check boxes and its buttons), as in a Windows dialog, and the
//! arrows move between buttons.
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

    /// Whether the box has a text field (Run, Extract all, Save as).
    pub(super) fn has_edit(&self) -> bool {
        matches!(self, DialogKind::Run(_) | DialogKind::Extract { .. } | DialogKind::SaveAs { .. })
    }
}

/// What a key does to a box's chosen button or stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ButtonKey {
    /// Nothing: the box's own keys.
    Other,
    Moved,
    Press(DialogButton),
    /// Open with's App Center line, pressed with Enter or Space.
    AppCenter,
}

impl Dialog {
    /// Which of [`Shell::dialog_buttons`] is drawn in the accent: none
    /// when a command link or the App Center link has the keyboard, or
    /// when Continue still waits for choices.
    pub(super) fn chosen_button(&self) -> Option<usize> {
        match &self.kind {
            DialogKind::Conflict(ask) => ask.chosen_button(),
            DialogKind::OpenWith(picker) => picker.chosen_button(),
            _ => Some(self.chosen),
        }
    }

    /// Move the choice or stop, or press the button chosen.
    pub(super) fn button_key(&mut self, key: Key, mods: Mods) -> ButtonKey {
        // (Ctrl+Tab and the like move nothing.)
        let moves = matches!(key, Key::Tab | Key::Left | Key::Right | Key::Up | Key::Down);
        if moves && (mods.ctrl || mods.alt) {
            return ButtonKey::Other;
        }
        if matches!(self.kind, DialogKind::Conflict(_)) {
            return ButtonKey::Other;
        }
        if let DialogKind::OpenWith(picker) = &mut self.kind {
            return match key {
                Key::Tab => {
                    picker.tab(mods.shift);
                    ButtonKey::Moved
                }
                Key::Left | Key::Right if matches!(picker.focus, open_with::Focus::Ok | open_with::Focus::Cancel) => {
                    picker.focus = if picker.focus == open_with::Focus::Ok { open_with::Focus::Cancel } else { open_with::Focus::Ok };
                    ButtonKey::Moved
                }
                Key::Enter if !mods.ctrl && !mods.alt => match picker.focus {
                    open_with::Focus::AppCenter => ButtonKey::AppCenter,
                    open_with::Focus::Cancel => ButtonKey::Press(DialogButton::Cancel),
                    _ => ButtonKey::Press(DialogButton::Ok),
                },
                Key::Char(' ') if !mods.ctrl && !mods.alt => match picker.focus {
                    open_with::Focus::AppCenter => ButtonKey::AppCenter,
                    open_with::Focus::Ok => ButtonKey::Press(DialogButton::Ok),
                    open_with::Focus::Cancel => ButtonKey::Press(DialogButton::Cancel),
                    open_with::Focus::List | open_with::Focus::Always => ButtonKey::Other,
                },
                _ => ButtonKey::Other,
            };
        }
        if self.kind.has_edit() {
            if key == Key::Tab {
                if self.edit_focused {
                    if let DialogKind::Run(run) = &mut self.kind {
                        run.list.clear();
                        run.picked = None;
                    }
                    self.edit_focused = false;
                    self.chosen = usize::from(mods.shift);
                } else {
                    match (self.chosen, mods.shift) {
                        (0, false) => self.chosen = 1,
                        (1, true) => self.chosen = 0,
                        _ => {
                            self.edit_focused = true;
                            self.chosen = 0;
                        }
                    }
                }
                return ButtonKey::Moved;
            }
            if mods.alt && !mods.ctrl {
                match (&self.kind, key) {
                    (DialogKind::Run(_), Key::Char('o' | 'O')) => {
                        self.edit_focused = true;
                        self.chosen = 0;
                        return ButtonKey::Moved;
                    }
                    (DialogKind::Extract { .. }, Key::Char('x' | 'X')) | (DialogKind::SaveAs { .. }, Key::Char('s' | 'S')) => {
                        return ButtonKey::Press(DialogButton::Ok);
                    }
                    _ => {}
                }
            }
            if self.edit_focused {
                return ButtonKey::Other;
            }
            return match key {
                Key::Left | Key::Right | Key::Up | Key::Down => {
                    self.chosen = 1 - self.chosen;
                    ButtonKey::Moved
                }
                Key::Enter | Key::Char(' ') if !mods.alt => {
                    Shell::dialog_buttons(self).get(self.chosen).map_or(ButtonKey::Other, |b| ButtonKey::Press(b.0))
                }
                Key::Escape => ButtonKey::Press(DialogButton::Cancel),
                _ => ButtonKey::Moved,
            };
        }
        let buttons = Shell::dialog_buttons(self);
        let count = buttons.len();
        let step = match key {
            Key::Tab | Key::Left | Key::Up if mods.shift || matches!(key, Key::Left | Key::Up) => count - 1,
            Key::Tab | Key::Right | Key::Down => 1,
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
