//! A character typed in a list box or a drop-down list, and the keys that
//! move its selection (#2953): LibreOffice's Save As has its file types in
//! a drop-down list, where W goes to the first Word type.
//!
//! As measured on Windows Server 2025 and 2022, comctl32 5 and 6
//! (`scripts/windows-oracle/lbchar2953.c`, kept in
//! `testdata/lbchar2953-windows.txt`):
//!
//! * not sorted: each character goes to the next item that begins with it,
//!   from the first again after the last, whatever was typed before;
//! * sorted: characters typed one after another are the beginning of the
//!   item ("apr"), one that no item goes on with is dropped, and the same
//!   character again goes to the next item with it;
//! * Page Up and Page Down move by a row less than what is shown, Left and
//!   Right are Up and Down.
//!
//! Not here: WM_CHARTOITEM (an owner-drawn list without strings) and
//! WM_VKEYTOITEM (LBS_WANTKEYBOARDINPUT).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_box::{item_units, lb_caret, lb_multi, lb_rows_shown, lb_select};
use super::*;
use crate::win32::GuestWindow;

/// How long what was typed waits for the next character. (Three seconds
/// were measured to be too long; the limit itself was not.)
const TYPED_LASTS: u64 = 2000;

/// What was typed last, and in which list.
#[derive(Default)]
struct Typed {
    list: u32,
    text: Vec<u16>,
    at: u64,
}

/// The unit without case.
fn fold(unit: u16) -> u16 {
    let mut lower = char::from_u32(unit.into()).unwrap_or('\0').to_lowercase();
    match (lower.next().map(|c| u16::try_from(c as u32)), lower.next()) {
        (Some(Ok(lower)), None) if lower != 0 => lower,
        _ => unit,
    }
}

/// The first item from `start` on, and round to it, that begins with
/// `text` (folded).
fn beginning(w: &GuestWindow, start: i32, text: &[u16]) -> Option<i32> {
    let count = w.control.items.len();
    (0..count)
        .map(|i| (start.max(0) as usize + i) % count)
        .find(|&i| {
            let item = item_units(&w.control.items[i]);
            item.len() >= text.len() && item.iter().zip(text).all(|(&a, &b)| fold(a) == b)
        })
        .map(|i| i as i32)
}

/// The item `unit`, typed at `now` (milliseconds) after `typed`, goes to;
/// None: the selection stays and nobody is told.
fn typed_target(w: &GuestWindow, typed: &mut Vec<u16>, unit: u16) -> Option<i32> {
    const LBS_SORT: u32 = 0x2;
    let caret = if lb_multi(w) { lb_caret(w) } else { w.control.selected };
    let unit = fold(unit);
    if w.style & LBS_SORT == 0 {
        return beginning(w, caret + 1, &[unit]);
    }
    if unit == 0x08 {
        typed.pop()?;
        return beginning(w, caret, typed);
    }
    let first = typed.is_empty();
    typed.push(unit);
    let found = beginning(w, if first { caret + 1 } else { caret }, typed);
    if found.is_none() {
        typed.pop();
        if *typed == [unit] {
            return beginning(w, caret + 1, typed);
        }
    }
    found
}

/// The item the character `unit`, typed at `now` (milliseconds) in `list`,
/// goes to.
pub(super) fn typed_item(ctx: &ApiContext, list: u32, unit: u16, now: u64) -> Option<i32> {
    let mut shared = ctx.shared.borrow_mut();
    let mut last = core::mem::take(shared.gui.ext.get_mut::<Typed>());
    if last.list != list || now.saturating_sub(last.at) >= TYPED_LASTS {
        last = Typed { list, ..Typed::default() };
    }
    last.at = now;
    let found = shared.gui.window(list).and_then(|w| typed_target(w, &mut last.text, unit));
    *shared.gui.ext.get_mut::<Typed>() = last;
    found
}

/// The item the key `key` goes to in a list of one selected or
/// LBS_EXTENDEDSEL; None: the key is not the list's.
pub(super) fn key_target(w: &GuestWindow, key: u32) -> Option<i32> {
    let (selected, count) = (w.control.selected, w.control.items.len() as i32);
    if count == 0 {
        return None;
    }
    let page = (lb_rows_shown(w) - 1).max(1);
    let next = match key {
        0x25 | 0x26 => selected - 1,
        0x27 | 0x28 => selected + 1,
        0x21 => lb_caret(w) - page,
        0x22 => lb_caret(w) + page,
        0x24 => 0,
        0x23 => count - 1,
        // The space selects the caret's item alone.
        0x20 if lb_multi(w) => lb_caret(w),
        _ => return None,
    };
    Some(next.clamp(0, count - 1))
}

/// A WM_CHAR in the list box `hwnd` (not a combo box's list), typed at
/// `now`: LBN_SELCHANGE for an item found, the one selected too.
pub(super) fn list_char(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, unit: u16, now: u64) {
    // (LBS_MULTIPLESEL: characters move the caret, selecting nothing, and
    // the space is the key that toggles its item.)
    let caret_only = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| lb_multi(w) && w.style & LBS_EXTENDEDSEL == 0);
    if caret_only && unit == 0x20 {
        return;
    }
    let Some(item) = typed_item(ctx, hwnd, unit, now) else { return };
    let marked = ctx.shared.borrow().gui.window(hwnd).filter(|_| caret_only).map(|w| w.control.marked.clone());
    lb_select(ctx, hwnd, item);
    if let (Some(marked), Some(w)) = (marked, ctx.shared.borrow_mut().gui.window_mut(hwnd)) {
        w.control.marked = marked;
    }
    list_box::fit_list_scroll_bar(ctx, memory, hwnd);
    if window_style(ctx, hwnd) & 0x1 != 0 {
        notify_parent(ctx, memory, hwnd, LBN_SELCHANGE);
    }
}
