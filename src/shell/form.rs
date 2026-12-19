//! The parts the Settings pages draw their forms with: buttons, choices,
//! switches and text fields, in the shell's look.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::icons::{self, Builtin};
use super::{paint_edit_box, Edit};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

pub const BUTTON_H: i32 = 23;
pub const FIELD_H: i32 = 23;
pub const SWITCH_W: i32 = 40;
pub const SWITCH_H: i32 = 20;

/// A button: the default one filled with the accent; one that cannot be
/// pressed dimmed.
pub fn button(p: &mut Painter<'_>, rect: Rect, label: &str, default: bool, enabled: bool) {
    if default && enabled {
        theme::rounded(p, rect, 4, theme::accent_strong());
    } else {
        theme::rounded_box(p, rect, 4, theme::raised(), theme::border());
    }
    let text = String::from(label);
    let colour = if !enabled {
        theme::text_disabled()
    } else if default {
        theme::on_accent()
    } else {
        theme::text()
    };
    p.utext(rect.left + (rect.width() - glyphs::width(&text)) / 2, rect.top + (rect.height() - 13) / 2, &text, colour, false);
}

/// "Change settings", with the shield: asks for an administrator.
pub fn unlock_button(p: &mut Painter<'_>, rect: Rect) {
    theme::rounded(p, rect, 4, theme::accent_strong());
    icons::draw(p, &icons::builtin(Builtin::Shield), rect.left + 8, rect.top + (rect.height() - 16) / 2, 16, false);
    let label = "Change settings";
    p.utext(rect.left + 30 + (rect.width() - 30 - 8 - glyphs::width(label)) / 2, rect.top + (rect.height() - 13) / 2, label, 0xFFFFFF, false);
}

/// One of a row of choices, the chosen one marked.
pub fn choice(p: &mut Painter<'_>, rect: Rect, label: &str, chosen: bool, enabled: bool) {
    if chosen {
        theme::rounded(p, rect, 4, if enabled { theme::selection() } else { theme::selection_inactive() });
    } else {
        theme::rounded_box(p, rect, 4, theme::raised(), theme::border());
    }
    let text = String::from(label);
    let colour = if enabled { theme::text() } else { theme::text_disabled() };
    p.utext(rect.left + (rect.width() - glyphs::width(&text)) / 2, rect.top + (rect.height() - 13) / 2, &text, colour, chosen);
}

/// An on/off switch with its label to the right.
pub fn switch(p: &mut Painter<'_>, rect: Rect, on: bool, enabled: bool, label: &str) {
    let track = Rect::sized(rect.left, rect.top, SWITCH_W, SWITCH_H);
    let fill = match (on, enabled) {
        (true, true) => theme::accent_strong(),
        (true, false) => theme::selection_inactive(),
        (false, _) => theme::well(),
    };
    theme::rounded_box(p, track, SWITCH_H / 2, fill, theme::border());
    let knob = SWITCH_H - 8;
    let x = if on { track.right - 4 - knob } else { track.left + 4 };
    theme::rounded(p, Rect::sized(x, track.top + 4, knob, knob), knob / 2, match (enabled, on) { (false, _) => theme::text_disabled(), (true, true) => theme::on_accent(), (true, false) => theme::text() });
    let colour = if enabled { theme::text() } else { theme::text_disabled() };
    p.utext(track.right + 10, track.top + (SWITCH_H - 13) / 2, label, colour, false);
}

/// A switch's whole clickable area: the track and its label.
pub fn switch_rect(left: i32, top: i32, label: &str) -> Rect {
    Rect::sized(left, top, SWITCH_W + 10 + glyphs::width(label), SWITCH_H)
}

/// A text field: with a caret when it has the keyboard.
pub fn field(p: &mut Painter<'_>, rect: Rect, edit: &Edit, focused: bool, enabled: bool) {
    if focused && enabled {
        return paint_edit_box(p, rect, edit, false);
    }
    theme::rounded_box(p, rect, 3, theme::well(), theme::border());
    let colour = if enabled { theme::text() } else { theme::text_disabled() };
    p.utext(rect.left + 5, rect.top + (rect.height() - 13) / 2, &super::fit(&edit.shown(), rect.width() - 10), colour, false);
}

/// A line saying what happened: red for a failure.
pub fn note(p: &mut Painter<'_>, left: i32, top: i32, width: i32, text: &str, failed: bool) {
    p.utext(left, top, &super::fit(text, width), if failed { theme::error() } else { theme::text_dim() }, false);
}
