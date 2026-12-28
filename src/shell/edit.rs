//! The shell's own one-line text boxes (Run, the launcher's and clipboard
//! history's search, Settings' fields, the log-on and account forms): a
//! caret and a selection that keys and the mouse move as in Windows' EDIT
//! controls (#629), Windows' single-level undo, and the clipboard's
//! commands for the keys and the right-click menu (#618, #628).
//!
//! A box is drawn and hit-tested through its `Look` (where its text
//! starts, how wide it may be, its face's size), so the launcher's panel
//! at the user's scale and Settings' fields measure the same way.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use core::cell::{Cell, RefCell};

use super::{launcher, paste_text, with_clip, Key, Mods};
use crate::win32::gfx::{Rect, Region, Rgb, Surface};
use crate::win32::theme;
use crate::win32::user::{face_height, Painter};

/// What a password box shows for each character.
const BULLET: char = '\u{2022}';
/// A one-line text box's text, caret and selection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edit {
    pub text: String,
    /// Where typing goes (a byte offset at a character's start): the
    /// selection's moving end.
    pub(super) caret: usize,
    /// The selection's other end; the same as `caret` when nothing is
    /// selected.
    pub(super) anchor: usize,
    /// A password box: shown as dots, never copied out of (Ctrl+C and
    /// Ctrl+X do nothing, as in Windows' ES_PASSWORD fields), one word for
    /// Ctrl+arrows.
    secret: bool,
    /// A password shown as typed (its "show password" button): still
    /// never copied out of.
    revealed: bool,
    /// How far the text is scrolled left (pixels) to keep the caret in
    /// view, as last drawn; presses are placed by it.
    scroll: Cell<i32>,
    /// A drag after a double click selects whole words: the first word.
    words: Option<(usize, usize)>,
    /// Windows' one level of undo: the text, caret and anchor before the
    /// last change (Undo again puts the change back).
    undo: Option<(String, usize, usize)>,
    /// The last change was typing: more typing joins it (one undo).
    typing: bool,
    /// The caret's blink as the next paint shows it, and where that paint
    /// drew it (#647).
    blink: Blink,
}

/// A focused box's caret, blinking (#647): whether the next paint shows it
/// (the shell sets it for the box that has the keyboard), and the caret as
/// that paint drew it or would have, for a blink to redraw only it.
#[derive(Clone, Debug, Default)]
struct Blink {
    off: Cell<bool>,
    drawn: RefCell<Option<CaretPaint>>,
}

/// (Not part of what a box holds: two boxes with the same text, caret and
/// selection are the same however their carets blink.)
impl PartialEq for Blink {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Blink {}

/// A text box's caret as a paint of it drew it (#647): the pixels it
/// covers on the surface painted, its colour, what is under it, and
/// whether it was drawn (its blink's on phase) or left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaretPaint {
    pub area: Region,
    pub colour: Rgb,
    /// The pixels under it, rectangle by rectangle of `area`, row by row.
    pub under: Vec<Rgb>,
    pub on: bool,
}

impl CaretPaint {
    /// Whether `surface` still shows it as painted: nothing was drawn over
    /// it since (a menu, a panel over the box).
    pub fn shown_on(&self, surface: &Surface) -> bool {
        let mut under = self.under.iter();
        self.pixels(surface).all(|i| {
            let expected = under.next().copied();
            let p = surface.pixels[i] & 0xFF_FFFF;
            if self.on { p == self.colour } else { Some(p) == expected }
        })
    }

    /// Show it (`on`) or what is under it on `surface`.
    pub fn draw(&mut self, surface: &mut Surface, on: bool) {
        let indices: Vec<usize> = self.pixels(surface).collect();
        for (&i, &under) in indices.iter().zip(&self.under) {
            surface.pixels[i] = if on { self.colour } else { under };
        }
        self.on = on;
    }

    /// Its rectangle (the bounds of what it covers).
    pub fn rect(&self) -> Rect {
        self.area.bounds()
    }

    fn pixels<'a>(&'a self, surface: &Surface) -> impl Iterator<Item = usize> + 'a {
        let width = surface.width;
        self.area.rects.iter().flat_map(move |r| (r.top..r.bottom).flat_map(move |y| (r.left..r.right).map(move |x| (y * width + x) as usize)))
    }
}

/// What a text box's clipboard keys and its right-click menu do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditCommand {
    Undo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
}

/// Where and how a box shows its text: its first pixel and line, the
/// width it has, its face's size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub size: i32,
}

impl Look {
    /// The text of a box drawn by `paint_edit_box` (and Settings' fields):
    /// 5 pixels in, the 13-pixel face, centred.
    pub fn boxed(rect: Rect) -> Self {
        Self::scaled(rect, super::panel::Scale::NORMAL)
    }

    /// The same at the scale `s` (#1772): the text `s.text(13)` tall.
    pub fn scaled(rect: Rect, s: super::panel::Scale) -> Self {
        let size = s.text(13);
        Self { x: rect.left + s.px(5), y: rect.top + (rect.height() - size) / 2, width: rect.width() - s.px(10), size }
    }

    /// Where its text may be drawn.
    pub fn area(&self) -> Rect {
        let h = face_height(self.size, false);
        Rect::new(self.x - 1, self.y - 1, self.x + self.width + 1, self.y + h + 1)
    }
}

/// A character's kind for moving by words: spaces, a word's letters and
/// digits, other marks (so Ctrl+arrows stop at `\`, `.` and `:` in a
/// path, as Windows' boxes with autocomplete do).
fn class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

impl Edit {
    /// A box holding `text`, the caret at its end; all of it selected
    /// when `select_all` (a box opened with its text to type over).
    pub(super) fn new(text: &str, select_all: bool) -> Self {
        Self { text: text.to_string(), caret: text.len(), anchor: if select_all { 0 } else { text.len() }, ..Self::default() }
    }

    /// An empty password box.
    pub(super) fn secret() -> Self {
        Self { secret: true, ..Self::default() }
    }

    pub fn is_secret(&self) -> bool {
        self.secret
    }

    /// Show a password as typed, or as dots again.
    pub(super) fn set_revealed(&mut self, on: bool) {
        self.revealed = on;
    }

    /// Whether it shows dots.
    fn masked(&self) -> bool {
        self.secret && !self.revealed
    }

    /// The caret's place (a byte offset).
    pub fn caret(&self) -> usize {
        self.caret
    }

    /// The selection, start before end (empty: at the caret).
    pub fn selection(&self) -> (usize, usize) {
        (self.anchor.min(self.caret), self.anchor.max(self.caret))
    }

    /// The text selected.
    pub fn selected(&self) -> &str {
        let (start, end) = self.selection();
        &self.text[start..end]
    }

    /// Whether something is selected (Cut, Copy and Delete have something
    /// to work on).
    pub fn has_selection(&self) -> bool {
        self.anchor != self.caret
    }

    /// Whether all of a text (not none) is selected.
    pub fn all_selected(&self) -> bool {
        !self.text.is_empty() && self.selection() == (0, self.text.len())
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
        self.typing = false;
    }

    /// Select from `anchor` to `caret` (kept inside the text, on
    /// characters' starts).
    pub fn select(&mut self, anchor: usize, caret: usize) {
        self.anchor = self.boundary(anchor);
        self.caret = self.boundary(caret);
        self.typing = false;
    }

    /// The caret at the end, nothing selected.
    pub fn caret_to_end(&mut self) {
        self.select(self.text.len(), self.text.len());
    }

    fn boundary(&self, at: usize) -> usize {
        let mut at = at.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    /// Which of its menu's commands a box can do now, as Windows greys
    /// them: Undo after a change, Cut and Copy a selection (never in a
    /// password box), Delete a selection, Paste text on the clipboard,
    /// Select All a text not all selected.
    pub fn can(&self, command: EditCommand) -> bool {
        match command {
            EditCommand::Undo => self.undo.is_some(),
            EditCommand::Cut | EditCommand::Copy => self.has_selection() && !self.secret,
            EditCommand::Delete => self.has_selection(),
            EditCommand::Paste => paste_text().is_some_and(|t| !t.is_empty()),
            EditCommand::SelectAll => !self.text.is_empty() && !self.all_selected(),
        }
    }

    /// Undo, Cut, Copy, Paste, Delete or Select all, from a key or the
    /// menu. Returns whether the text changed.
    pub fn command(&mut self, command: EditCommand) -> bool {
        match command {
            EditCommand::Undo => {
                let Some((text, caret, anchor)) = self.undo.take() else { return false };
                self.undo = Some((core::mem::replace(&mut self.text, text), self.caret, self.anchor));
                self.select(anchor, caret);
                true
            }
            EditCommand::Copy | EditCommand::Cut => {
                if !self.has_selection() || self.secret {
                    return false;
                }
                launcher::copy_text(self.selected());
                command == EditCommand::Cut && self.change(|e| e.replace_selection(""))
            }
            EditCommand::Paste => {
                // The clipboard's text, its first line (these are one-line
                // fields), without control characters. Any letter is
                // kept: the field draws Unicode (#686), and "żółw" pasted
                // into the launcher is searched as it is (#690).
                let Some(text) = paste_text() else { return false };
                let line: String = text.lines().next().unwrap_or("").chars().map(|c| if c == '\t' { ' ' } else { c }).filter(|c| !c.is_control()).collect();
                !line.is_empty() && self.change(|e| e.replace_selection(&line))
            }
            EditCommand::Delete => self.has_selection() && self.change(|e| e.replace_selection("")),
            EditCommand::SelectAll => {
                self.select_all();
                false
            }
        }
    }

    /// A change that is one step of undo.
    fn change(&mut self, edit: impl FnOnce(&mut Self)) -> bool {
        let before = (self.text.clone(), self.caret, self.anchor);
        edit(self);
        self.typing = false;
        if self.text == before.0 {
            return false;
        }
        self.undo = Some(before);
        true
    }

    /// Put `with` where the selection is (at the caret when none); the
    /// caret after it.
    fn replace_selection(&mut self, with: &str) {
        let (start, end) = self.selection();
        self.text.replace_range(start..end, with);
        self.caret = start + with.len();
        self.anchor = self.caret;
    }

    /// Remove from `from` to the caret (either side).
    fn remove_to(&mut self, from: usize) {
        let (start, end) = (from.min(self.caret), from.max(self.caret));
        self.text.replace_range(start..end, "");
        self.caret = start;
        self.anchor = start;
    }

    /// The grapheme boundary before `at`: an arrow, Backspace and Delete
    /// step over a letter with its accents or an emoji whole (#686).
    fn prev(&self, at: usize) -> usize {
        glyphs::prev_boundary(&self.text, at)
    }

    fn next(&self, at: usize) -> usize {
        glyphs::next_boundary(&self.text, at)
    }

    /// Ctrl+Left: back over spaces, then to the start of the word (or run
    /// of marks) before them.
    pub(super) fn word_left(&self, at: usize) -> usize {
        if self.secret {
            return 0;
        }
        let mut chars = self.text[..at].char_indices().rev().peekable();
        while chars.next_if(|(_, c)| class(*c) == 0).is_some() {}
        let Some(&(_, first)) = chars.peek() else { return 0 };
        let kind = class(first);
        let mut start = at;
        while let Some((i, _)) = chars.next_if(|(_, c)| class(*c) == kind) {
            start = i;
        }
        start
    }

    /// Ctrl+Right: past the word (or run of marks) at the caret and the
    /// spaces after it: to the next word's start.
    pub(super) fn word_right(&self, at: usize) -> usize {
        if self.secret {
            return self.text.len();
        }
        let mut chars = self.text[at..].char_indices().map(|(i, c)| (at + i, c)).peekable();
        if let Some(&(_, first)) = chars.peek() {
            let kind = class(first);
            if kind != 0 {
                while chars.next_if(|(_, c)| class(*c) == kind).is_some() {}
            }
        }
        while chars.next_if(|(_, c)| class(*c) == 0).is_some() {}
        chars.peek().map_or(self.text.len(), |&(i, _)| i)
    }

    /// The word a double click at `at` selects: its run of letters (or
    /// marks, or spaces) and, as in Windows' boxes, the spaces after it.
    pub(super) fn word_at(&self, at: usize) -> (usize, usize) {
        if self.secret || self.text.is_empty() {
            return (0, self.text.len());
        }
        // At the end: the word before.
        let at = if at >= self.text.len() { self.prev(self.text.len()) } else { at };
        let kind = self.text[at..].chars().next().map_or(0, class);
        let start = self.text[..at].char_indices().rev().take_while(|(_, c)| class(*c) == kind).last().map_or(at, |(i, _)| i);
        let mut end = self.text[at..].char_indices().find(|(_, c)| class(*c) != kind).map_or(self.text.len(), |(i, _)| at + i);
        if kind != 0 {
            end = self.text[end..].char_indices().find(|(_, c)| class(*c) != 0).map_or(self.text.len(), |(i, _)| end + i);
        }
        (start, end)
    }

    /// Move the caret to `to`; the selection grows to it when `extend`
    /// (Shift held), else goes.
    fn move_to(&mut self, to: usize, extend: bool) {
        self.caret = to;
        if !extend {
            self.anchor = to;
        }
        self.typing = false;
    }

    /// Editing keys, as Windows' edit boxes take them; returns whether the
    /// key was an editing key.
    pub(super) fn key(&mut self, key: Key, mods: Mods) -> bool {
        let (word, extend) = (mods.ctrl && !mods.alt, mods.shift);
        match key {
            Key::Char('a' | 'A') if mods.ctrl && !mods.alt => self.select_all(),
            // Undo: Ctrl+Z, and the older Alt+Backspace.
            Key::Char('z' | 'Z') if mods.ctrl && !mods.alt && !mods.shift => {
                self.command(EditCommand::Undo);
            }
            Key::Backspace if mods.alt && !mods.ctrl => {
                self.command(EditCommand::Undo);
            }
            // The clipboard: Ctrl+X, Ctrl+C and Ctrl+V, and the older
            // Shift+Delete, Ctrl+Insert and Shift+Insert.
            Key::Char('x' | 'X') if mods.ctrl && !mods.alt && !mods.shift => {
                self.command(EditCommand::Cut);
            }
            Key::Char('c' | 'C') if mods.ctrl && !mods.alt && !mods.shift => {
                self.command(EditCommand::Copy);
            }
            Key::Char('v' | 'V') if mods.ctrl && !mods.alt => {
                self.command(EditCommand::Paste);
            }
            Key::Delete if mods.shift && !mods.ctrl && !mods.alt => {
                self.command(EditCommand::Cut);
            }
            Key::Insert if mods.ctrl && !mods.shift && !mods.alt => {
                self.command(EditCommand::Copy);
            }
            Key::Insert if mods.shift && !mods.ctrl && !mods.alt => {
                self.command(EditCommand::Paste);
            }
            // (Win+letter is a shortcut, never typing: Win+V on the logon
            // screen typed a "v".)
            Key::Char(ch) if !mods.ctrl && !mods.alt && !mods.logo && !ch.is_control() => {
                // Typing on from the last typing is one undo.
                let before = (!self.typing).then(|| (self.text.clone(), self.caret, self.anchor));
                self.replace_selection(ch.encode_utf8(&mut [0; 4]));
                if before.is_some() {
                    self.undo = before;
                }
                self.typing = true;
            }
            Key::Backspace if !mods.alt => {
                if self.has_selection() {
                    self.change(|e| e.replace_selection(""));
                } else if word {
                    let from = self.word_left(self.caret);
                    self.change(|e| e.remove_to(from));
                } else if self.caret > 0 {
                    let from = self.prev(self.caret);
                    self.change(|e| e.remove_to(from));
                }
            }
            Key::Delete if !mods.alt => {
                if self.has_selection() {
                    self.change(|e| e.replace_selection(""));
                } else {
                    let to = if word { self.word_right(self.caret) } else { self.next(self.caret) };
                    self.change(|e| e.remove_to(to));
                }
            }
            Key::Left | Key::Right if !mods.alt => {
                let left = key == Key::Left;
                let to = if self.has_selection() && !extend && !word {
                    // A selection collapses to its own end.
                    if left { self.selection().0 } else { self.selection().1 }
                } else if word {
                    if left { self.word_left(self.caret) } else { self.word_right(self.caret) }
                } else if left {
                    self.prev(self.caret)
                } else {
                    self.next(self.caret)
                };
                self.move_to(to, extend);
            }
            Key::Home if !mods.alt => self.move_to(0, extend),
            Key::End if !mods.alt => self.move_to(self.text.len(), extend),
            _ => return false,
        }
        true
    }

    // ── Showing and pointing ─────────────────────────────────────────────

    /// What the box shows: the text, or a dot a character for a password.
    pub fn shown(&self) -> String {
        if self.masked() {
            core::iter::repeat(BULLET).take(self.text.chars().count()).collect()
        } else {
            self.text.clone()
        }
    }

    /// Where in `shown` the text's offset `at` is.
    fn shown_at(&self, at: usize) -> usize {
        if self.masked() {
            self.text[..at].chars().count() * BULLET.len_utf8()
        } else {
            at
        }
    }

    /// The text's offset of `shown`'s offset `at`.
    fn text_at(&self, at: usize) -> usize {
        if self.masked() {
            self.text.char_indices().nth(at / BULLET.len_utf8()).map_or(self.text.len(), |(i, _)| i)
        } else {
            at
        }
    }

    /// How wide the text up to `at` is drawn.
    fn width_to(&self, at: usize, size: i32) -> i32 {
        let shown = self.shown();
        glyphs::width_sized(&shown[..self.shown_at(at)], false, size)
    }

    /// The scroll that keeps the caret in view (as little as can be, and
    /// no room left empty after the text).
    fn scrolled(&self, look: &Look) -> i32 {
        let caret = self.width_to(self.caret, look.size);
        let all = self.width_to(self.text.len(), look.size);
        let room = look.width.max(1);
        let mut scroll = self.scroll.get();
        if caret < scroll {
            scroll = caret;
        } else if caret > scroll + room - 1 {
            scroll = caret - room + 1;
        }
        scroll.clamp(0, (all + 1 - room).max(0))
    }

    /// Where the caret is drawn (as last scrolled).
    pub fn caret_x(&self, look: &Look) -> i32 {
        look.x + self.width_to(self.caret, look.size) - self.scroll.get()
    }

    /// The grapheme boundary nearest `x` (screen) in a box drawn so.
    pub fn hit(&self, look: &Look, x: i32) -> usize {
        let target = x - look.x + self.scroll.get();
        let shown = self.shown();
        let mut best = (0usize, target.abs());
        let mut end = 0;
        for cluster in glyphs::graphemes(&shown) {
            end += cluster.len();
            // (Measured as drawn: a whole prefix, not glyph by glyph.)
            let at = glyphs::width_sized(&shown[..end], false, look.size);
            let distance = (at - target).abs();
            if distance < best.1 {
                best = (end, distance);
            }
        }
        self.text_at(best.0)
    }

    /// A press of the left button at `x`: the caret there (the selection
    /// stretched to it with Shift); a double click selects the word.
    pub fn press(&mut self, look: &Look, x: i32, shift: bool, double: bool) {
        let at = self.hit(look, x);
        self.typing = false;
        if double {
            let (start, end) = self.word_at(at);
            self.anchor = start;
            self.caret = end;
            self.words = Some((start, end));
        } else {
            self.words = None;
            self.move_to(at, shift);
        }
    }

    /// The pointer moved with the button held: the selection follows it
    /// (by whole words after a double click).
    pub fn drag(&mut self, look: &Look, x: i32) {
        let at = self.hit(look, x);
        match self.words {
            Some((start, end)) => {
                let (from, to) = self.word_at(at);
                if at < start {
                    self.anchor = end;
                    self.caret = from;
                } else {
                    self.anchor = start;
                    self.caret = to.max(end);
                }
            }
            None => self.caret = at,
        }
    }

    pub fn release(&mut self) {
        self.words = None;
    }

    /// The next paint shows the caret (its blink's on phase) or not
    /// (#647); that paint only.
    pub fn set_caret_off(&self, off: bool) {
        self.blink.off.set(off);
    }

    /// Paint the box's window without the caret, for a picture of it
    /// (#2517): what `paint` gives, and the caret left out, if the window
    /// has it. The blink's phase stays for the paint after it, and a
    /// caret drawn before stays noted if this window has none.
    pub fn without_caret<R>(&self, paint: impl FnOnce() -> R) -> (R, Option<CaretPaint>) {
        let off = self.blink.off.replace(true);
        let before = self.take_caret_paint();
        let result = paint();
        let caret = std::mem::replace(&mut *self.blink.drawn.borrow_mut(), before);
        self.blink.off.set(off);
        (result, caret)
    }

    /// The caret as the last paint with the keyboard drew it (or left it
    /// out in its blink's off phase), taken.
    pub fn take_caret_paint(&self) -> Option<CaretPaint> {
        self.blink.drawn.borrow_mut().take()
    }

    /// Draw the text: the selection highlighted while the box has the
    /// keyboard (hidden otherwise, as Windows' boxes do), and the caret
    /// (unless its blink is off, #647). The caller has drawn the box.
    pub fn paint(&self, p: &mut Painter<'_>, look: &Look, colour: Rgb, focused: bool) {
        // Zoomed (#1802): laid out at the screen's size, so the caret and
        // the selection fall where the larger text is.
        if p.zoom.active() {
            let z = p.zoom;
            let at = z.rect(Rect::sized(look.x, look.y, look.width, look.size));
            let look = Look { x: at.left, y: at.top, width: at.width(), size: z.size(look.size) };
            return p.unzoomed(|p| self.paint(p, &look, colour, focused));
        }
        let scroll = self.scrolled(look);
        self.scroll.set(scroll);
        let h = face_height(look.size, false);
        let shown = self.shown();
        let x = look.x - scroll;
        let y = look.y;
        let size = look.size;
        with_clip(p, look.area(), |p| {
            let (start, end) = if focused { self.selection() } else { (self.caret, self.caret) };
            let (start, end) = (self.shown_at(start), self.shown_at(end));
            let w = |s: &str| glyphs::width_sized(s, false, size);
            let (x0, x1) = (x + w(&shown[..start]), x + w(&shown[..end]));
            if end > start {
                p.fill(Rect::new(x0, y, x1, y + h), theme::selection());
            }
            p.utext_sized(x, y, &shown[..start], colour, false, size);
            p.utext_sized(x0, y, &shown[start..end], theme::text(), false, size);
            p.utext_sized(x1, y, &shown[end..], colour, false, size);
            if focused {
                // Windows' caret: a line as wide as the system's (1 pixel
                // at 100 %), the text's height.
                let cx = x + self.width_to(self.caret, size);
                let thick = ((size + 8) / 16).max(1);
                self.paint_caret(p, Rect::new(cx, y - 1, cx + thick, y + h + 1), colour);
            }
        });
    }

    /// Draw the caret at `rect` (unless its blink is off), over the box
    /// as painted, or as copied from a picture of its window (#2517).
    pub fn paint_caret(&self, p: &mut Painter<'_>, rect: Rect, colour: Rgb) {
        // What it covers, and what is under it: a blink puts either back
        // without painting the box again (#647).
        let area = p.clip.intersect_rect(&rect.offset(p.ox, p.oy)).intersect_rect(&p.surface.bounds());
        let width = p.surface.width;
        let under: Vec<Rgb> = area.rects.iter().flat_map(|r| (r.top..r.bottom).flat_map(move |y| (r.left..r.right).map(move |x| (y * width + x) as usize))).map(|i| p.surface.pixels[i] & 0xFF_FFFF).collect();
        let on = !self.blink.off.take();
        if on {
            p.fill(rect, colour);
        }
        *self.blink.drawn.borrow_mut() = Some(CaretPaint { area, colour: colour & 0xFF_FFFF, under, on });
    }

    /// What a screen reader says of the box's text: the text (or how many
    /// characters a password has) and what is selected.
    pub fn spoken(&self) -> String {
        let text = if self.secret {
            match self.text.chars().count() {
                0 => "empty".to_string(),
                1 => "1 character".to_string(),
                n => format!("{n} characters"),
            }
        } else if self.text.is_empty() {
            "empty".to_string()
        } else {
            self.text.clone()
        };
        if !self.has_selection() {
            return text;
        }
        if self.all_selected() {
            return format!("{text}, all selected");
        }
        if self.secret {
            return format!("{text}, {} selected", self.selected().chars().count());
        }
        format!("{text}, \"{}\" selected", self.selected())
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    fn mods(ctrl: bool, shift: bool) -> Mods {
        Mods { ctrl, shift, ..Mods::default() }
    }

    fn keys(edit: &mut Edit, list: &[(Key, bool, bool)]) {
        for &(key, ctrl, shift) in list {
            assert!(edit.key(key, mods(ctrl, shift)), "{key:?}");
        }
    }

    #[test]
    fn shift_arrows_select_from_the_caret_and_an_arrow_collapses_the_selection() {
        let mut e = Edit::new("notepad.exe", false);
        keys(&mut e, &[(Key::Left, false, true), (Key::Left, false, true), (Key::Left, false, true)]);
        assert_eq!(e.selected(), "exe");
        // Back over the anchor: the other way.
        keys(&mut e, &[(Key::Right, false, true), (Key::Right, false, true), (Key::Right, false, true), (Key::Right, false, true)]);
        assert!(!e.has_selection());
        keys(&mut e, &[(Key::Home, false, true)]);
        assert!(e.all_selected());
        keys(&mut e, &[(Key::Right, false, false)]);
        assert_eq!((e.caret(), e.has_selection()), (11, false), "Right: to the selection's end");
        keys(&mut e, &[(Key::Home, false, false), (Key::End, false, true)]);
        assert!(e.all_selected());
        keys(&mut e, &[(Key::Left, false, false)]);
        assert_eq!((e.caret(), e.has_selection()), (0, false), "Left: to its start");
        keys(&mut e, &[(Key::End, false, false), (Key::Home, false, true), (Key::End, false, true)]);
        assert!(!e.has_selection(), "Shift+End back to the anchor");
    }

    #[test]
    fn ctrl_arrows_go_by_words_and_stop_at_a_paths_marks() {
        let mut e = Edit::new("C:\\Program Files\\app.exe  /quiet", false);
        let mut stops = Vec::new();
        e.key(Key::Home, mods(false, false));
        while e.caret() < e.text.len() {
            e.key(Key::Right, mods(true, false));
            stops.push(e.caret());
        }
        let words: Vec<&str> = stops.windows(2).map(|w| &e.text[w[0]..w[1]]).collect();
        assert_eq!(&e.text[..stops[0]], "C");
        assert_eq!(words, [":\\", "Program ", "Files", "\\", "app", ".", "exe  ", "/", "quiet"]);
        let mut back = Vec::new();
        while e.caret() > 0 {
            e.key(Key::Left, mods(true, false));
            back.push(e.caret());
        }
        stops.pop();
        stops.reverse();
        stops.push(0);
        assert_eq!(back, stops, "Ctrl+Left stops where Ctrl+Right did");
        // Ctrl+Shift: by words, selecting.
        e.key(Key::End, mods(false, false));
        e.key(Key::Left, mods(true, true));
        e.key(Key::Left, mods(true, true));
        assert_eq!(e.selected(), "/quiet");
    }

    #[test]
    fn typing_backspace_and_delete_replace_or_remove_the_selection() {
        let mut e = Edit::new("hello world", false);
        keys(&mut e, &[(Key::Left, true, true)]);
        assert_eq!(e.selected(), "world");
        keys(&mut e, &[(Key::Char('W'), false, false), (Key::Char('!'), false, false)]);
        assert_eq!((e.text.as_str(), e.caret()), ("hello W!", 8));
        keys(&mut e, &[(Key::Home, false, false), (Key::Right, false, true), (Key::Delete, false, false)]);
        assert_eq!(e.text, "ello W!");
        keys(&mut e, &[(Key::Right, false, true), (Key::Backspace, false, false)]);
        assert_eq!(e.text, "llo W!");
        // Ctrl+Backspace and Ctrl+Delete: a word.
        keys(&mut e, &[(Key::End, false, false), (Key::Backspace, true, false)]);
        assert_eq!(e.text, "llo W");
        keys(&mut e, &[(Key::Home, false, false), (Key::Delete, true, false)]);
        assert_eq!(e.text, "W");
    }

    #[test]
    fn letters_past_latin_1_are_typed_as_any_other() {
        // #690: the box took only Latin-1, so "ż" from a Polish keyboard
        // (or pasted) was dropped.
        let mut e = Edit::new("", false);
        for c in "Żółw ąę 😀".chars() {
            assert!(e.key(Key::Char(c), Mods::default()), "{c}");
        }
        assert_eq!(e.text, "Żółw ąę 😀");
        assert!(!e.key(Key::Char('\u{7}'), Mods::default()), "no control characters");
        assert_eq!(e.text, "Żółw ąę 😀");
    }

    #[test]
    fn undo_takes_back_the_last_change_and_again_puts_it_back() {
        let mut e = Edit::new("Run", true);
        assert!(!e.can(EditCommand::Undo));
        for c in "cmd".chars() {
            e.key(Key::Char(c), Mods::default());
        }
        assert!(e.can(EditCommand::Undo));
        e.key(Key::Char('z'), mods(true, false));
        assert_eq!(e.text, "Run", "the typing was one change");
        assert!(e.all_selected(), "as it was, selection too");
        e.key(Key::Backspace, Mods { alt: true, ..Mods::default() });
        assert_eq!(e.text, "cmd", "undo of the undo");
        e.key(Key::Backspace, Mods::default());
        e.key(Key::Char('z'), mods(true, false));
        assert_eq!(e.text, "cmd");
    }

    #[test]
    fn a_password_box_is_one_word_and_its_selection_shows_on_the_dots() {
        let mut e = Edit::secret();
        for c in "pa ss".chars() {
            e.key(Key::Char(c), Mods::default());
        }
        e.key(Key::Left, mods(true, true));
        assert!(e.all_selected(), "Ctrl+Shift+Left: all of it");
        assert!(!e.can(EditCommand::Copy) && !e.can(EditCommand::Cut) && e.can(EditCommand::Delete));
        assert_eq!(e.shown(), "\u{2022}".repeat(5));
        assert_eq!(e.spoken(), "5 characters, all selected");
        let look = Look { x: 0, y: 0, width: 200, size: 13 };
        let dot = glyphs::width_sized("\u{2022}", false, 13);
        assert_eq!(e.hit(&look, dot * 2), 2, "the third dot is the third character");
        e.press(&look, dot * 2, false, true);
        assert!(e.all_selected(), "a double click: all of it");
    }

    #[test]
    fn a_press_puts_the_caret_at_the_nearest_boundary_and_a_drag_selects() {
        let look = Look { x: 100, y: 10, width: 300, size: 13 };
        let mut e = Edit::new("copy that", false);
        let at = |n: usize| 100 + glyphs::width_sized(&"copy that"[..n], false, 13);
        e.press(&look, at(2) + 1, false, false);
        assert_eq!((e.caret(), e.has_selection()), (2, false));
        e.drag(&look, at(7) - 1);
        assert_eq!(e.selected(), "py th");
        // Back past the press: the other way.
        e.drag(&look, at(0) - 20);
        assert_eq!(e.selected(), "co");
        e.release();
        // Shift+press: from the anchor to there.
        e.press(&look, at(4), true, false);
        assert_eq!(e.selected(), "py");
        // A double click: the word and the space after it; dragging on
        // takes whole words.
        e.press(&look, at(1), false, true);
        assert_eq!(e.selected(), "copy ");
        e.drag(&look, at(6));
        assert_eq!(e.selected(), "copy that");
        e.release();
        e.press(&look, at(9) + 30, false, true);
        assert_eq!(e.selected(), "that", "past the end: the last word");
    }

    #[test]
    fn select_all_is_greyed_with_all_selected_and_with_no_text() {
        let mut e = Edit::default();
        assert!(!e.can(EditCommand::SelectAll) && !e.can(EditCommand::Delete) && !e.can(EditCommand::Copy));
        e = Edit::new("abc", false);
        assert!(e.can(EditCommand::SelectAll));
        e.command(EditCommand::SelectAll);
        assert!(e.all_selected() && !e.can(EditCommand::SelectAll));
        assert!(e.can(EditCommand::Delete));
        assert!(e.command(EditCommand::Delete));
        assert_eq!(e.text, "");
        assert!(e.command(EditCommand::Undo));
        assert_eq!(e.text, "abc");
    }

    #[test]
    fn a_long_text_scrolls_to_keep_the_caret_in_view() {
        let text = "C:\\Program Files\\Some Long Folder\\Another Folder\\program.exe";
        let full = glyphs::width_sized(text, false, 13);
        let look = Look { x: 0, y: 0, width: 100, size: 13 };
        let mut surface = crate::win32::gfx::Surface::new(200, 30, 32);
        let mut p = Painter { clip: crate::win32::gfx::Region::from_rect(surface.bounds()), surface: &mut surface, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        let mut e = Edit::new(text, false);
        e.paint(&mut p, &look, theme::text(), true);
        assert_eq!(e.scroll.get(), full + 1 - 100, "the end in view");
        // A press at the box's left edge lands where the text shows there.
        let at = e.hit(&look, 0);
        assert!(at > 0 && glyphs::width_sized(&text[..at], false, 13) >= full - 110);
        e.key(Key::Home, Mods::default());
        e.paint(&mut p, &look, theme::text(), true);
        assert_eq!(e.scroll.get(), 0);
        // Moving left from the end keeps the view until the caret leaves it.
        e.key(Key::End, Mods::default());
        e.paint(&mut p, &look, theme::text(), true);
        let end = e.scroll.get();
        e.key(Key::Left, Mods::default());
        e.paint(&mut p, &look, theme::text(), true);
        assert_eq!(e.scroll.get(), end);
    }

    #[test]
    fn the_selection_is_drawn_white_on_the_highlight_and_hidden_without_the_keyboard() {
        let look = Look { x: 4, y: 4, width: 150, size: 13 };
        let mut surface = crate::win32::gfx::Surface::new(160, 24, 32);
        let mut e = Edit::new("select me", false);
        e.select(0, 6);
        let w = glyphs::width_sized("select", false, 13);
        {
            let mut p = Painter { clip: crate::win32::gfx::Region::from_rect(surface.bounds()), surface: &mut surface, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
            e.paint(&mut p, &look, theme::text(), true);
        }
        let px = |s: &crate::win32::gfx::Surface, x: i32, y: i32| s.pixels[(y * 160 + x) as usize] & 0xFF_FFFF;
        let row: Vec<u32> = (4..4 + w).map(|x| px(&surface, x, 5)).collect();
        assert!(row.iter().all(|&c| c == theme::selection() || c == theme::text()), "{row:x?}");
        let column = |s: &crate::win32::gfx::Surface, x: i32| (4..17).map(|y| px(s, x, y)).collect::<Vec<_>>();
        assert!((4..4 + w).any(|x| column(&surface, x).contains(&theme::text())), "white text on it");
        assert!(column(&surface, 4 + w).iter().filter(|&&c| c == theme::text()).count() >= 13, "the caret at its end");
        let mut surface = crate::win32::gfx::Surface::new(160, 24, 32);
        {
            let mut p = Painter { clip: crate::win32::gfx::Region::from_rect(surface.bounds()), surface: &mut surface, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
            e.paint(&mut p, &look, theme::text(), false);
        }
        assert!((0..160).all(|x| (0..24).all(|y| px(&surface, x, y) != theme::selection())), "no highlight without the keyboard");
    }

    /// #647: a paint in the blink's off phase leaves the caret out (that
    /// paint only), and either paint tells where the caret is and what is
    /// under it, so a blink can put back either alone.
    #[test]
    fn the_caret_is_left_out_in_its_off_phase_and_its_pixels_kept() {
        let look = Look { x: 4, y: 4, width: 150, size: 13 };
        let e = Edit::new("ab", false);
        let paint = |e: &Edit| {
            let mut surface = crate::win32::gfx::Surface::new(160, 24, 32);
            surface.pixels.fill(0xEE_EEEE);
            let mut p = Painter { clip: crate::win32::gfx::Region::from_rect(surface.bounds()), surface: &mut surface, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
            e.paint(&mut p, &look, theme::text(), true);
            let drawn = e.take_caret_paint().expect("drawn with the keyboard");
            (surface, drawn)
        };
        let (on_surface, on) = paint(&e);
        let x = 4 + glyphs::width_sized("ab", false, 13);
        let h = face_height(13, false);
        assert!(on.on);
        assert_eq!(on.rect(), Rect::new(x, 3, x + 1, 4 + h + 1));
        assert!(on.under.iter().all(|&p| p == 0xEE_EEEE), "the box under it");
        assert!((3..4 + h + 1).all(|y| on_surface.pixels[(y * 160 + x) as usize] & 0xFF_FFFF == theme::text() & 0xFF_FFFF));
        assert!(on.shown_on(&on_surface));
        e.set_caret_off(true);
        let (mut off_surface, mut off) = paint(&e);
        assert!(!off.on);
        assert!((3..4 + h + 1).all(|y| off_surface.pixels[(y * 160 + x) as usize] == 0xEE_EEEE), "left out");
        assert!(off.shown_on(&off_surface) && !off.shown_on(&on_surface));
        // Drawn on: the same as the paint with it on.
        off.draw(&mut off_surface, true);
        assert!(off_surface.pixels.iter().zip(&on_surface.pixels).all(|(a, b)| a & 0xFF_FFFF == b & 0xFF_FFFF));
        // The off phase was that paint's only.
        assert!(paint(&e).1.on);
        // Without the keyboard: no caret, nothing kept.
        let mut surface = crate::win32::gfx::Surface::new(160, 24, 32);
        let mut p = Painter { clip: crate::win32::gfx::Region::from_rect(surface.bounds()), surface: &mut surface, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        e.paint(&mut p, &look, theme::text(), false);
        assert!(e.take_caret_paint().is_none());
    }
}
