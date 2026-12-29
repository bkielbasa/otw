//! What changes an EDIT's text, and its undo: typing, pasting, deleting,
//! EM_REPLACESEL and EM_UNDO, the room its limit and its size leave, and
//! what each tells its parent. As Windows' own edit does, message by
//! message (#2261: scripts/windows-oracle/ctl2261.c, Server 2025 and 2022,
//! x86 and x64).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const ES_MULTILINE: u32 = 0x4;
const ES_PASSWORD: u32 = 0x20;
const ES_AUTOVSCROLL: u32 = 0x40;
const ES_AUTOHSCROLL: u32 = 0x80;
const ES_READONLY: u32 = 0x800;

/// An edit's limit until EM_SETLIMITTEXT sets one.
const DEFAULT_LIMIT: u32 = 30000;

/// What an edit keeps beside its text, caret and margins.
#[derive(Clone, Debug, Default)]
pub struct EditExtras {
    /// What EM_UNDO takes back (None: EM_CANUNDO says 0).
    pub undo: Option<EditUndo>,
    /// EM_SETPASSWORDCHAR's character (0: none); None: its style's.
    pub password: Option<u16>,
    /// EM_FMTLINES: its text is given with its soft line breaks.
    pub soft_breaks: bool,
    /// The caret where End put it, after the last character of a line
    /// broken to the edit's width (the place is also the next line's
    /// start).
    pub line_end: Option<usize>,
    /// EM_SETTABSTOPS's stops in dialog units: none, one for all, or each.
    pub tabs: Vec<i32>,
}

/// An edit's one step of undo: the text that went and the text that came,
/// of the changes made one after another. Taken back, it is the step that
/// makes them again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditUndo {
    /// The text that went, and where it was.
    deleted: Vec<u16>,
    at: usize,
    /// Where the text that came is.
    inserted: Option<(usize, usize)>,
    /// It came by typing or EM_REPLACESEL: the caret of a single-line edit
    /// (user32's, not comctl32 6's) is at the text's start when that is
    /// taken back.
    typed: bool,
}

impl EditUndo {
    /// The step with `units[start..end]` deleted after it: more text
    /// deleted beside the text deleted last joins it, any other deletion
    /// is a step of its own (Backspace after typing gives back the letter
    /// it took, not the typing).
    fn delete(step: Option<Self>, units: &[u16], start: usize, end: usize) -> Self {
        let text = &units[start..end];
        match step {
            Some(mut step) if step.inserted.is_none() && end == step.at => {
                step.deleted.splice(0..0, text.iter().copied());
                step.at = start;
                step
            }
            Some(mut step) if step.inserted.is_none() && start == step.at => {
                step.deleted.extend_from_slice(text);
                step
            }
            _ => Self { deleted: text.to_vec(), at: start, inserted: None, typed: false },
        }
    }

    /// The step with text come at `start..end` after it: over a selection,
    /// or typed where text was deleted, it is one step with what went; a
    /// character typed after the last joins it.
    fn insert(step: Option<Self>, start: usize, end: usize, how: Change, over: bool) -> Self {
        let typed = matches!(how, Change::Typed | Change::Replaced);
        match step {
            Some(mut step) if step.inserted.is_none() && (over || (how == Change::Typed && step.at == start)) => {
                step.inserted = Some((start, end));
                step.typed = typed;
                step
            }
            Some(mut step) if how == Change::Typed && step.inserted.is_some_and(|(_, to)| to == start) => {
                step.inserted = step.inserted.map(|(from, _)| (from, end));
                step.typed = true;
                step
            }
            _ => Self { deleted: Vec::new(), at: start, inserted: Some((start, end)), typed },
        }
    }
}

/// How an edit's text is changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Change {
    /// A character typed (or Enter).
    Typed,
    /// WM_PASTE.
    Pasted,
    /// EM_REPLACESEL with its wParam TRUE: it can be undone.
    Replaced,
    /// EM_REPLACESEL with its wParam FALSE: nothing can be undone after.
    ReplacedForGood,
    /// Backspace, Delete, WM_CUT and WM_CLEAR.
    Deleted,
}

/// How many characters an edit takes: EM_GETLIMITTEXT.
pub(super) fn edit_limit(w: &crate::win32::GuestWindow) -> u32 {
    if w.control.limit == 0 {
        DEFAULT_LIMIT
    } else {
        w.control.limit
    }
}

/// EM_SETLIMITTEXT: 0 is as many as there can be, 0x7FFFFFFE in a
/// single-line edit (no limit is higher there), 0xFFFFFFFF in a multiline
/// one.
pub(super) fn edit_set_limit(ctx: &ApiContext, hwnd: u32, limit: u32) {
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.control.limit = match (w.style & ES_MULTILINE != 0, limit) {
            (true, 0) => u32::MAX,
            (true, limit) => limit,
            (false, 0) => 0x7FFF_FFFE,
            (false, limit) => limit.min(0x7FFF_FFFE),
        };
    }
}

/// The character an edit shows for each of its text's (EM_GETPASSWORDCHAR;
/// None: it shows its text): EM_SETPASSWORDCHAR's, or in a single-line
/// edit with ES_PASSWORD an asterisk, comctl32 6's edit a black circle. A
/// multiline one has none of its style.
pub(super) fn edit_password(shared: &crate::win32::SharedState, w: &crate::win32::GuestWindow) -> Option<u16> {
    match w.control.edit.password {
        Some(unit) => (unit != 0).then_some(unit),
        None => (w.style & (ES_PASSWORD | ES_MULTILINE) == ES_PASSWORD).then_some(if shared.uxtheme.themed { 0x25CF } else { u16::from(b'*') }),
    }
}

/// EM_SETPASSWORDCHAR: a single-line edit's ES_PASSWORD goes with it.
pub(super) fn edit_set_password(ctx: &ApiContext, hwnd: u32, unit: u16) {
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.control.edit.password = Some(unit);
        if w.style & ES_MULTILINE == 0 {
            w.style = if unit != 0 { w.style | ES_PASSWORD } else { w.style & !ES_PASSWORD };
        }
    }
    redraw(ctx, hwnd);
}

/// An edit's selection, its start first, in the text it has.
pub(super) fn edit_selection(w: &crate::win32::GuestWindow) -> (usize, usize) {
    let len = w.text.len();
    let (a, b) = (w.control.anchor.min(len), w.control.caret.min(len));
    (a.min(b), a.max(b))
}

/// The text in the case an edit's style asks for (ES_UPPERCASE,
/// ES_LOWERCASE).
pub(super) fn edit_cased(style: u32, mut units: Vec<u16>) -> Vec<u16> {
    if style & 0x18 != 0 {
        for unit in units.iter_mut() {
            *unit = crate::win32::unicode::case_map(*unit, style & 0x8 != 0);
        }
    }
    units
}

/// How many of `insert`'s units a single-line edit without ES_AUTOHSCROLL
/// has the width for between `before` and `after`: it takes no text that,
/// as it shows it, is wider than its formatting rectangle.
fn units_that_fit(font: &EditFont, room: i32, password: Option<u16>, before: &[u16], insert: &[u16], after: &[u16]) -> usize {
    let fits = |count: usize| {
        let mut line = [before, &insert[..count], after].concat();
        if let Some(unit) = password {
            line.fill(unit);
        }
        font.placed(&line).map_or_else(|| font.units_width(&line, 0, line.len()), |placed| placed.width) <= room
    };
    if fits(insert.len()) {
        return insert.len();
    }
    let (mut most, mut over) = (0, insert.len());
    while over - most > 1 {
        let middle = (most + over) / 2;
        if fits(middle) {
            most = middle;
        } else {
            over = middle;
        }
    }
    most
}

/// How many lines a multiline edit shows whole, one at least. (Windows
/// takes no text at all in one lower than a line; OTW, whose fonts may
/// stand a pixel higher than the ones a program was drawn for, a line.)
fn edit_whole_lines(w: &crate::win32::GuestWindow, line_height: i32) -> usize {
    let ch = client_size(w).1;
    let height = match w.control.format_rect {
        Some(rect) => rect.bottom - rect.top,
        None => ch - 2 * edit_text_top(w, ch, line_height),
    };
    (height / line_height.max(1)).max(1) as usize
}

/// Put `insert` in place of an edit's selection, as `how` does it: cut to
/// the edit's limit, to its width when it is a single line without
/// ES_AUTOHSCROLL, and not at all where a multiline one without
/// ES_AUTOVSCROLL has no line for it (EN_MAXTEXT). Its parent is told once
/// by a single-line edit; by a multiline one of the text that goes and of
/// the text that comes.
pub(super) fn edit_change(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, insert: &[u16], how: Change) {
    let told = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(w) = shared.gui.window(hwnd) else { return };
        let multiline = w.style & ES_MULTILINE != 0;
        let units = edit_units(w);
        let (start, end) = edit_selection(w);
        let mut insert = edit_cased(w.style, insert.to_vec());
        let asked = insert.len();
        let room = (edit_limit(w) as usize).saturating_sub(units.len() - (end - start));
        // (A line break is typed whole or not at all.)
        insert.truncate(if how == Change::Typed && asked > room { 0 } else { room });
        // (Not half a surrogate pair.)
        if insert.len() < asked && insert.last().is_some_and(|u| (0xD800..0xDC00).contains(u)) {
            insert.pop();
        }
        let limited = insert.len() < asked;
        let mut wider = false;
        let rich = is_rich(w);
        if !multiline && !rich && w.style & ES_AUTOHSCROLL == 0 && !insert.is_empty() {
            let (left, right) = edit_rect_x(w);
            let count = units_that_fit(&edit_font(&shared, w), right - left, edit_password(&shared, w), &units[..start], &insert, &units[end..]);
            wider = count < insert.len();
            insert.truncate(count);
        }
        let mut full = false;
        let mut kept = units.clone();
        kept.drain(start..end);
        let mut changed = kept.clone();
        changed.splice(start..start, insert.iter().copied());
        if multiline && !rich && w.style & (ES_AUTOVSCROLL | 0x0020_0000) == 0 && !insert.is_empty() {
            let mut tried = w.clone();
            set_edit_units(&mut tried, changed.clone());
            let font = edit_font(&shared, w);
            full = edit_lines_in(&font, &tried).len() > edit_whole_lines(w, font.height);
        }
        let (deletes, inserts) = (end > start, !insert.is_empty());
        let mut told: Vec<u32> = Vec::new();
        const CHANGED: [u32; 2] = [EN_UPDATE, EN_CHANGE];
        if multiline {
            for _ in 0..usize::from(deletes) + usize::from(inserts) {
                told.extend(CHANGED);
            }
            if limited || full {
                told.push(EN_MAXTEXT);
            }
        } else {
            if limited || wider {
                told.push(EN_MAXTEXT);
            }
            let nothing = match how {
                Change::Replaced | Change::ReplacedForGood => asked == 0,
                Change::Pasted => (limited || wider) && !shared.uxtheme.themed,
                _ => false,
            };
            if deletes || inserts || nothing {
                told.extend(CHANGED);
            }
        }
        let inserts = inserts && !full;
        let Some(w) = shared.gui.window_mut(hwnd) else { return };
        let mut undo = w.control.edit.undo.take();
        if deletes {
            undo = Some(EditUndo::delete(undo, &units, start, end));
        }
        if inserts {
            undo = Some(EditUndo::insert(undo, start, start + insert.len(), how, deletes));
        }
        if how == Change::ReplacedForGood || (how == Change::Replaced && !deletes && !inserts) {
            undo = None;
        }
        w.control.edit.undo = undo;
        if deletes || inserts {
            set_edit_units(w, if inserts { changed } else { kept });
            w.control.caret = start + if inserts { insert.len() } else { 0 };
            w.control.anchor = w.control.caret;
        }
        if deletes || inserts || full {
            w.control.modified = true;
        }
        told
    };
    changed(ctx, memory, hwnd, &told);
}

/// Tell the parent of a change, the edit scrolled to its caret after the
/// last EN_UPDATE (a multiline one's EN_VSCROLL is before its EN_CHANGE).
fn changed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, told: &[u32]) {
    let last = told.iter().rposition(|code| *code == EN_UPDATE).map_or(0, |at| at + 1);
    for &code in &told[..last] {
        notify_parent(ctx, memory, hwnd, code);
    }
    edit_keys::scrolled_told(ctx, memory, hwnd, || edit_scroll_to_caret(ctx, hwnd));
    redraw(ctx, hwnd);
    for &code in &told[last..] {
        notify_parent(ctx, memory, hwnd, code);
    }
}

/// EM_UNDO, WM_UNDO: the last changes taken back, what it takes back the
/// next step (a second undo makes them again). Answers 1, but 0 for a
/// multiline edit with nothing to undo; a read-only one of those forgets
/// the step instead.
pub(super) fn edit_undo(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let told = {
        let mut shared = ctx.shared.borrow_mut();
        let themed = shared.uxtheme.themed;
        let Some(w) = shared.gui.window_mut(hwnd) else { return 0 };
        let multiline = w.style & ES_MULTILINE != 0;
        let Some(step) = w.control.edit.undo.take() else {
            return u32::from(!multiline);
        };
        if multiline && w.style & ES_READONLY != 0 {
            return 1;
        }
        let mut units = edit_units(w);
        let mut back = EditUndo::default();
        let mut parts = 0;
        if let Some((from, to)) = step.inserted {
            let (from, to) = (from.min(units.len()), to.min(units.len()));
            back.deleted = units.drain(from..to).collect();
            back.at = from;
            parts += 1;
        }
        let place = if step.deleted.is_empty() {
            let at = if step.typed && !multiline && !themed { 0 } else { back.at };
            (at, at)
        } else {
            let at = step.at.min(units.len());
            let end = at + step.deleted.len();
            units.splice(at..at, step.deleted);
            back.inserted = Some((at, end));
            parts += 1;
            (at, end)
        };
        set_edit_units(w, units);
        (w.control.anchor, w.control.caret) = place;
        w.control.edit.undo = Some(back);
        w.control.modified = true;
        [EN_UPDATE, EN_CHANGE].repeat(if multiline { parts } else { 1 })
    };
    changed(ctx, memory, hwnd, &told);
    1
}

/// An edit's text as WM_GETTEXT and EM_GETHANDLE give it, in its code
/// page and as UTF-16: with EM_FMTLINES, "\r\r\n" where a line is broken
/// to the edit's width.
pub(super) fn edit_given(shared: &crate::win32::SharedState, w: &crate::win32::GuestWindow) -> (Vec<u8>, Vec<u16>) {
    let units = edit_units(w);
    if !w.control.edit.soft_breaks {
        return (w.text.clone(), units);
    }
    let lines = window_edit_lines(shared, w);
    let (mut text, mut given) = (Vec::with_capacity(units.len()), Vec::with_capacity(units.len()));
    for (row, &(start, end)) in lines.iter().enumerate() {
        let next = lines.get(row + 1).map_or(end, |next| next.0);
        text.extend_from_slice(&w.text[start..next]);
        given.extend_from_slice(&units[start..next]);
        if next == end && row + 1 < lines.len() {
            text.extend(b"\r\r\n");
            given.extend([0x0D, 0x0D, 0x0A]);
        }
    }
    (text, given)
}
