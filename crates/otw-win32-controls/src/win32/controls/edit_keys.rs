//! An EDIT's keys and scrolling: the caret's moves, the words it goes by,
//! Delete, and the lines a multiline edit scrolls. As Windows' own edit
//! does (#2261: scripts/windows-oracle/ctl2261.c, Server 2025 and 2022).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const VK_PRIOR: u32 = 0x21;
const VK_NEXT: u32 = 0x22;
const VK_END: u32 = 0x23;
const VK_HOME: u32 = 0x24;
const VK_LEFT: u32 = 0x25;
const VK_UP: u32 = 0x26;
const VK_RIGHT: u32 = 0x27;
const VK_DOWN: u32 = 0x28;

const EN_VSCROLL: u32 = 0x602;

/// Whether a word starts at `index`: after the spaces that end the word
/// before, after a hyphen, before a backslash, before a hyphen after a
/// digit, and around a line break ("one  two, three-four": 0, 5, 10 and
/// 16; "C:\dir\file.txt a/b 3-4 a,b": 0, 2, 6, 16, 20, 21, 22 and 24).
fn word_starts(units: &[u16], index: usize) -> bool {
    let space = |unit: u16| matches!(unit, 0x20 | 0x09);
    if index == 0 || index >= units.len() {
        return true;
    }
    let (before, at) = (units[index - 1], units[index]);
    if before == 0x0D && at == 0x0A || space(at) {
        return false;
    }
    let digit = (0x30..0x3A).contains(&before);
    let hyphen = u16::from(b'-');
    at == 0x0D || before == 0x0A || space(before) || before == hyphen || at == u16::from(b'\\') || (digit && at == hyphen)
}

/// Where Ctrl+Right goes from `index`.
fn word_after(units: &[u16], index: usize) -> usize {
    (index + 1..units.len()).find(|&at| word_starts(units, at)).unwrap_or(units.len())
}

/// Where Ctrl+Left goes from `index`.
fn word_before(units: &[u16], index: usize) -> usize {
    (0..index).rev().find(|&at| word_starts(units, at)).unwrap_or(0)
}

/// What a double click at `index` selects: the word that starts before it
/// (the first one at the text's start) up to the next one's start.
pub(super) fn word_around(units: &[u16], index: usize) -> (usize, usize) {
    let index = index.min(units.len());
    let end = if index > 0 && word_starts(units, index) { index } else { word_after(units, index) };
    (word_before(units, index), end)
}

/// The lines SB_LINEUP, SB_LINEDOWN, SB_PAGEUP and SB_PAGEDOWN go in an
/// edit that shows `visible`: a page is one less.
pub(super) fn scroll_step(code: u32, visible: i32) -> Option<i32> {
    let page = (visible - 1).max(1);
    Some(match code {
        0 => -1,
        1 => 1,
        2 => -page,
        3 => page,
        _ => return None,
    })
}

/// Do what may scroll a multiline edit, and tell its parent (EN_VSCROLL)
/// when it did. Returns the lines it went.
pub(super) fn scrolled_told(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, scroll: impl FnOnce()) -> i32 {
    let line = || ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.control.scroll_line);
    let before = line();
    scroll();
    let by = line() - before;
    if by != 0 && window_style(ctx, hwnd) & 0x4 != 0 {
        notify_parent(ctx, memory, hwnd, EN_VSCROLL);
    }
    by
}

/// Scroll a multiline edit `by` lines, no further than its last page.
/// Returns EM_SCROLL's answer: MAKELONG(the lines it went, TRUE), or 0
/// when it did not.
pub(super) fn edit_scroll_lines(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, by: i32) -> u32 {
    let went = scrolled_told(ctx, memory, hwnd, || {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            w.control.scroll_line = w.control.scroll_line.saturating_add(by).max(0);
        }
        edit_sync_scroll(ctx, hwnd);
    });
    redraw(ctx, hwnd);
    if went == 0 { 0 } else { make_long(went, 1) }
}

/// How many lines a multiline edit shows.
fn visible_lines(ctx: &ApiContext, hwnd: u32) -> i32 {
    let shared = ctx.shared.borrow();
    shared.gui.window(hwnd).map_or(1, |w| (client_size(w).1 / edit_font(&shared, w).height.max(1)).max(1))
}

/// EM_SCROLL (0 for another code or a single-line edit).
pub(super) fn edit_scroll(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32) -> u32 {
    match scroll_step(code, visible_lines(ctx, hwnd)) {
        Some(by) if window_style(ctx, hwnd) & 0x4 != 0 => edit_scroll_lines(ctx, memory, hwnd, by),
        _ => 0,
    }
}

/// The caret moved by an arrow, Home, End or a page key, the selection
/// with it when Shift is held. A single-line edit's Up and Down are Left
/// and Right; a multiline one's go to the character nearest the caret's
/// place along the line, and its page keys move the caret by the lines
/// they scroll. comctl32 6's Left and Right leave a selection at its ends.
pub(super) fn edit_move(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, vk: u32, shift: bool, control: bool) {
    let multiline = window_style(ctx, hwnd) & 0x4 != 0;
    let mut paged = 0;
    if matches!(vk, VK_PRIOR | VK_NEXT) {
        if !multiline || control {
            return;
        }
        let page = visible_lines(ctx, hwnd) - 1;
        let answer = edit_scroll_lines(ctx, memory, hwnd, if vk == VK_NEXT { page.max(1) } else { -page.max(1) });
        paged = isize::from(answer as i16);
    }
    let moved = {
        let shared = ctx.shared.borrow();
        let Some(w) = shared.gui.window(hwnd) else { return };
        let units = edit_units(w);
        let caret = w.control.caret.min(units.len());
        let (from, to) = edit_selection(w);
        let leaves = shared.uxtheme.themed && !shift && !control && from < to;
        let vk = match vk {
            VK_UP if !multiline => VK_LEFT,
            VK_DOWN if !multiline => VK_RIGHT,
            vk => vk,
        };
        let layout = EditLayout::of(&shared, w);
        let row = match line_of(&layout.lines, caret) {
            row if row > 0 && w.control.edit.line_end == Some(caret) && layout.lines[row].0 == caret => row - 1,
            row => row,
        };
        let lines_on = |rows: isize| match row.checked_add_signed(rows).filter(|target| *target < layout.lines.len()) {
            Some(target) if rows != 0 => {
                let (x, _) = layout.caret_position(w);
                layout.hit(x, layout.y + (target as i32 - layout.scroll_line as i32) * layout.font.height).0
            }
            _ => caret,
        };
        let mut line_end = None;
        let new = match vk {
            VK_LEFT if leaves => from,
            VK_RIGHT if leaves => to,
            VK_LEFT if control => word_before(&units, caret),
            VK_LEFT if caret >= 2 && (units[caret - 2..caret] == [0x0D, 0x0A] || pair_at(&units, caret - 2)) => caret - 2,
            VK_LEFT => caret.saturating_sub(1),
            VK_RIGHT if control => word_after(&units, caret),
            VK_RIGHT if units[caret..].starts_with(&[0x0D, 0x0A]) || pair_at(&units, caret) => caret + 2,
            VK_RIGHT => (caret + 1).min(units.len()),
            VK_HOME if control => 0,
            VK_HOME => layout.lines[row].0,
            VK_END if control => units.len(),
            VK_END => {
                let end = layout.lines[row].1;
                line_end = layout.lines.get(row + 1).is_some_and(|next| next.0 == end).then_some(end);
                end
            }
            VK_UP if !control => lines_on(-1),
            VK_DOWN if !control => lines_on(1),
            VK_PRIOR | VK_NEXT => lines_on(paged),
            _ => return,
        };
        (new, line_end)
    };
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        (w.control.caret, w.control.edit.line_end) = moved;
        if !shift {
            w.control.anchor = moved.0;
        }
    }
    scrolled_told(ctx, memory, hwnd, || edit_scroll_to_caret(ctx, hwnd));
    redraw(ctx, hwnd);
}

/// Delete: the selection, or with none the character after the caret; with
/// Ctrl the rest of the line. With Shift the selection is cut, and nothing
/// without one. (comctl32 6's: with Ctrl up to the next word, and Shift
/// without a selection is Delete alone.)
pub(super) fn edit_delete(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, shift: bool, control: bool) {
    let end = {
        let shared = ctx.shared.borrow();
        let Some(w) = shared.gui.window(hwnd) else { return };
        let themed = shared.uxtheme.themed;
        let units = edit_units(w);
        let caret = w.control.caret.min(units.len());
        if w.control.anchor.min(units.len()) != caret {
            None
        } else if shift && !themed {
            return;
        } else if control && themed {
            Some(word_after(&units, caret))
        } else if control {
            let lines = window_edit_lines(&shared, w);
            Some(lines[line_of(&lines, caret)].1.max(caret))
        } else if units[caret..].starts_with(&[0x0D, 0x0A]) || pair_at(&units, caret) {
            Some(caret + 2)
        } else {
            Some((caret + 1).min(units.len()))
        }
    };
    if shift && end.is_none() {
        edit_proc(ctx, memory, hwnd, 0x0300, 0, 0);
        return;
    }
    if let Some(end) = end {
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            w.control.anchor = end;
        }
    }
    edit_change(ctx, memory, hwnd, &[], Change::Deleted);
}
