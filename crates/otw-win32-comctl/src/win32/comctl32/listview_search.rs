//! A list view's type-ahead: a character typed (WM_CHAR) goes to the
//! item whose label starts with what was typed (#2377). Windows measured
//! with `scripts/windows-oracle/lv2377.c` (run 51927488836, Windows
//! Server 2025 and 2022, x64 and x86, comctl32 versions 5 and 6:
//! `testdata/lv2377-windows.txt` and `lv2377v6-windows.txt` are Server
//! 2025's, replayed by `tests::list_2377`):
//!
//! * The characters typed make a string. One that comes a second or
//!   more after the one before it, by the messages' times
//!   (GetMessageTime: characters sent, not posted, never start anew),
//!   starts the string anew; the time runs from the last character and
//!   is not the double-click time. A control character (Backspace,
//!   Escape, Tab, Enter) empties the string and does nothing else; so
//!   do the keys that move (Home, Up, Down) and the keyboard focus
//!   going away. A space is a character as any other.
//! * Before it looks, the list tells its parent, in both versions:
//!   LVN_INCREMENTALSEARCH with an NMLVFINDITEM of iStart 0, the flags
//!   0x26, the whole string and an lParam of -1. The lParam the parent
//!   leaves there: -1, the list looks itself; an item's index, that item
//!   is the one found; anything else (-2, an index past the items),
//!   nothing is.
//! * The list looks for a label that starts with the string, whatever
//!   the case: a string of one character, or of one character typed
//!   again and again, for that one character from the item after the
//!   focused one, round to the focused one itself; any other string
//!   whole, from the focused item round to the one before it. A string
//!   that nothing starts with changes nothing and stays.
//! * A list of LVS_OWNERDATA asks its parent instead: LVN_ODFINDITEM
//!   with the flags 0x26, the text looked for and iStart the item after
//!   the focused one (the count after the last) for one character, else
//!   the focused item, the count for item 0. An index of an item is the
//!   item found; -1 or any other, none.
//! * The item found is selected and focused alone as by a click or a
//!   key without Shift or Ctrl (with Shift held too), and brought into
//!   view: `found_top`.
//! * Version 5's list with no focused item does nothing at all; version
//!   6's looks from the first item.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// LVN_INCREMENTALSEARCHA, LVN_INCREMENTALSEARCHW.
const LVN_INCREMENTALSEARCH: (u32, u32) = (-162i32 as u32, -163i32 as u32);
/// LVN_ODFINDITEMA, LVN_ODFINDITEMW.
const LVN_ODFINDITEM: (u32, u32) = (-152i32 as u32, -179i32 as u32);
/// The LVFINDINFO flags of both ("flags 26").
const SEARCH_FLAGS: u32 = 0x26;
/// How long after a character the next one starts the string anew, in
/// milliseconds of the messages' times ("searched on after 975, anew
/// after 1000"; once "on after 1000, anew after 1025").
pub(super) const TYPING_TIMEOUT: u32 = 1000;
/// LVN_GETDISPINFO's cchTextMax of a label the search asks ("mask 1 max
/// 260").
const SEARCH_TEXT: u32 = 260;

/// What was typed into a list, and when its last character came.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Typed {
    pub(super) text: Vec<u16>,
    pub(super) at: u32,
}

impl Typed {
    /// `ch` typed at `now` (a message's time).
    pub(super) fn add(&mut self, ch: u16, now: u32) {
        if !self.text.is_empty() && now.wrapping_sub(self.at) >= TYPING_TIMEOUT {
            self.text.clear();
        }
        self.text.push(ch);
        self.at = now;
    }
}

/// What a string typed looks for in a list of `count` items whose
/// focused item is `focused`: the text, the item a list that keeps its
/// items looks at first, and LVN_ODFINDITEM's iStart.
pub(super) fn search_of(text: &[u16], focused: Option<usize>, count: usize) -> (Vec<u16>, usize, u32) {
    let one = text.iter().all(|&c| Some(&c) == text.first());
    if one {
        let after = focused.map_or(0, |f| f + 1);
        (text[..text.len().min(1)].to_vec(), after % count.max(1), after as u32)
    } else {
        // (The focused item, the count for item 0; with none focused the
        // last item: "start 44" of 45.)
        let start = focused.map_or(count.saturating_sub(1), |f| (f + count - 1) % count.max(1) + 1);
        (text.to_vec(), focused.unwrap_or(0), start as u32)
    }
}

/// Whether `label` starts with `wanted`, whatever the case.
pub(super) fn starts_with(label: &[u16], wanted: &[u16]) -> bool {
    String::from_utf16_lossy(label).to_lowercase().starts_with(&String::from_utf16_lossy(wanted).to_lowercase())
}

/// The top row of a report after the search found item `index`: `top`
/// the top row now, `whole` the rows it shows whole. Version 5 scrolls
/// as little as shows the item whole (eleven whole rows of 45 items from
/// the top: item 11 leaves the top at 1, item 44 at 34; from a top of 20
/// item 4 leaves it at 4); version 6, when the item is not among the
/// whole rows, puts it at the top, as far as the last rows fill the list
/// (nine whole rows: item 9 leaves the top at 9, then item 2 at 2 and
/// item 44 at 36; item 13 under a top of 12 leaves it).
pub(super) fn found_top(v6: bool, top: usize, index: usize, count: usize, whole: usize) -> usize {
    let shown = index >= top && index < top + whole;
    match (shown, v6) {
        (true, _) => top,
        (false, true) => index.min(count.saturating_sub(whole)),
        (false, false) if index < top => index,
        (false, false) => index + 1 - whole,
    }
}

/// The string typed is forgotten.
pub(super) fn forget_typed(ctx: &ApiContext, hwnd: u32) {
    with_list(ctx, hwnd, |list| list.typed.text.clear());
}

/// An NMLVFINDITEM sent to the parent: `start` its iStart, the flags
/// 0x26, `text`, an lParam of -1. The parent's answer and the lParam it
/// left (-1 with no parent).
fn notify_find(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, codes: (u32, u32), start: u32, text: &[u16]) -> (u32, i64) {
    use crate::win32::GuestMemoryAt;
    let ptr = memory.ptr_size();
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return (u32::MAX, -1),
    };
    let parent_wide = crate::win32::controls::notifies_wide(ctx, parent);
    // NMLVFINDITEM: NMHDR, iStart, then the LVFINDINFO where a pointer
    // goes (flags, psz, lParam, pt, vkDirection); the text after it.
    let header = crate::win32::x64::NMHDR.size(ptr == 8);
    let find = (header + 4).next_multiple_of(ptr);
    let size = find + 3 * ptr + 12;
    let room = (text.len() as u32 + 1) * 2;
    let block = ctx.shared.borrow_mut().heap.alloc(size + room).unwrap_or(0);
    if block == 0 {
        return (u32::MAX, -1);
    }
    let _ = memory.write_bytes(block, &vec![0u8; (size + room) as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, if parent_wide { codes.1 } else { codes.0 }].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let _ = memory.write_u32(block + header, start);
    let _ = memory.write_u32(block + find, SEARCH_FLAGS);
    put_text_at(memory, u64::from(block + size), room, text, parent_wide);
    let _ = memory.write_u32(block + find + ptr, block + size);
    let param = block + find + 2 * ptr;
    let _ = memory.write_u32(param, u32::MAX);
    if ptr == 8 {
        let _ = memory.write_u32(param + 4, u32::MAX);
    }
    let answer = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    let left = if ptr == 8 { memory.read_u64_at(u64::from(param)).map_or(-1, |v| v as i64) } else { memory.read_u32_at(u64::from(param)).map_or(-1, |v| i64::from(v as i32)) };
    ctx.shared.borrow_mut().heap.free(block);
    (answer, left)
}

/// WM_CHAR: `ch` typed at `now` (the message's time).
pub(super) fn typed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, ch: u32, now: u32) {
    if ch < 32 {
        return forget_typed(ctx, hwnd);
    }
    let themed = ctx.shared.borrow().uxtheme.themed;
    let (count, focused, virtual_list) = with_list(ctx, hwnd, |list| (list.items.len(), list.items.next(0, LVIS_FOCUSED), list.items.is_virtual()));
    if count == 0 || (focused.is_none() && !themed) {
        return;
    }
    let text = with_list(ctx, hwnd, |list| {
        list.typed.add(ch as u16, now);
        list.typed.text.clone()
    });
    let (_, answer) = notify_find(ctx, memory, hwnd, LVN_INCREMENTALSEARCH, 0, &text);
    if !user::is_window(ctx, hwnd) {
        return;
    }
    let count = with_list(ctx, hwnd, |list| list.items.len());
    let within = |index: i64| usize::try_from(index).ok().filter(|&i| i < count);
    let found = match answer {
        -1 if count == 0 => None,
        -1 => {
            let (wanted, first, start) = search_of(&text, focused.filter(|&f| f < count), count);
            if virtual_list {
                within(i64::from(notify_find(ctx, memory, hwnd, LVN_ODFINDITEM, start, &wanted).0 as i32))
            } else {
                (first..count).chain(0..first).find(|&index| starts_with(&display_text_of(ctx, memory, hwnd, index, 0, SEARCH_TEXT), &wanted))
            }
        }
        index => within(index),
    };
    let Some(index) = found else { return };
    if !user::is_window(ctx, hwnd) {
        return;
    }
    set_selection(ctx, memory, hwnd, index);
    if !user::is_window(ctx, hwnd) {
        return;
    }
    if view_of(ctx, hwnd) == LVS_REPORT {
        // (Under the header, which a list that has not painted yet
        // makes now.)
        ensure_header(ctx, memory, hwnd);
        layout_header(ctx, memory, hwnd);
        let whole = visible_rows(ctx, hwnd);
        with_list(ctx, hwnd, |list| list.top = found_top(themed, list.top, index, list.items.len(), whole));
    } else {
        // (Version 6's icon views bring it to the top, and tell of the
        // move at once: `revealed`, `notify_scrolled`, #2395.)
        ensure_visible(ctx, hwnd, index);
        with_list(ctx, hwnd, |list| list.reveal_top = true);
        sync_list_scroll(ctx, memory, hwnd);
        if !user::is_window(ctx, hwnd) {
            return;
        }
    }
    // (Version 6's report that asks its parent for its items asks the
    // found item's indent once more, as after a key.)
    if themed {
        indent_after_change(ctx, memory, hwnd, index);
    }
    invalidate_control(ctx, hwnd);
}
