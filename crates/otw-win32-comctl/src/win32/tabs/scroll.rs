//! A single row of tabs or buttons that does not fit: which tab is the
//! first one shown and how far the row is scrolled.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The last tab that can be the first one shown, when the tabs need
/// scrolling in a client area `width` wide (None: they fit). They need
/// it when the last one's end is at or past the client area's (three
/// tabs ending at 152: an up-down in a control 152 wide, none in one
/// 153 wide), and can scroll until the last one ends left of the up-down
/// (six tabs 54 wide: "range 0..5" in 120, "0..4" in 200, "0..3" in 250,
/// "0..2" in 300).
pub(super) fn scroll_range(places: &[Rect], width: i32) -> Option<usize> {
    let end = places.last()?.right;
    if end < width {
        return None;
    }
    let room = width - SCROLL_WIDTH;
    Some(places.iter().position(|r| end - (r.left - 2) <= room).unwrap_or(places.len() - 1))
}

/// The first tab to show so that tab `selected` is in view, from
/// `first`, in the `room` left of the up-down: itself when it is before
/// the first one; else the tabs scrolled on by as few as bring its end
/// into the room (six tabs 54 wide in a control 200 wide, from the
/// start: tab 1 stays, tab 2 scrolls by one, tab 4 by three; going back
/// from the end, tab 4 stays and tab 3 becomes the first).
pub(super) fn first_showing(places: &[Rect], first: usize, selected: usize, room: i32) -> usize {
    if selected <= first {
        return selected;
    }
    (first..selected).find(|&k| places[selected].right - (places[k].left - 2) <= room).unwrap_or(selected)
}

/// How far the row is scrolled: what a button selected left it at
/// (`picked`), else to where the first tab shown starts at 2.
pub(super) fn offset(tabs: &Tabs, places: &[Rect]) -> i32 {
    tabs.shift.unwrap_or(if tabs.scrolling { places.get(tabs.laid_first).map_or(0, |r| r.left - 2) } else { 0 })
}

/// The room a tab must end in to be in view: left of the up-down while
/// there is one, else the client area.
pub(super) fn room(tabs: &Tabs, width: i32) -> i32 {
    if tabs.scrolling { width - SCROLL_WIDTH } else { width }
}

/// The first button shown and how far the row is scrolled once button
/// `selected` is selected (TCM_SETCURSEL, a click), from `first` and
/// `offset`. A button before the first one becomes the first, at 2.
/// One past the room: the row moves left by the first button's width,
/// then the next one's, without the gaps between them, until the
/// selected one ends inside the room (so the new first button is as
/// many gaps right of 2 as buttons went) or is itself the first, at 2.
///
/// Windows (#2353; `scripts/windows-oracle/tab2304.c`, "button scroll",
/// run 51865895353, and `tab2353.c`, "scrolled buttons" and "fixed
/// buttons", run 51931498941; comctl32 versions 5 and 6 alike): twelve
/// buttons 54, 84, 54, 145, 54, ... wide, 3 apart, in a control 300 wide
/// (the up-down at 260): button 3 selected leaves button 2 first at 8
/// (the row moved by 54 and 84), button 4 then button 3 at 11; a click
/// on a button cut by the up-down does the same; button 5 selected from
/// the ninth puts it at 2. TCS_FLATBUTTONS, 10 apart: button 3 selected
/// leaves button 2 at 22. Six TCS_FIXEDWIDTH buttons 96 wide in a
/// control 200 wide without an up-down: button 5 selected is at 2 (the
/// walk ends at it), button 4 selected from button 2 (it would end at
/// 200, the client area's width) too; 50 wide in a control 120 wide,
/// button 5 selected leaves button 4 at 14. The focus alone
/// (TCM_SETCURFOCUS, the arrows), the up-down, a resize, a tab inserted
/// or deleted put the first button back at 2.
pub(super) fn picked(places: &[Rect], first: usize, offset: i32, selected: usize, room: i32) -> (usize, i32) {
    let at_start = |k: usize| places[k].left - 2;
    if selected <= first {
        return (selected, at_start(selected));
    }
    let (mut first, mut offset) = (first, offset);
    while first < selected && places[selected].right - offset >= room {
        offset += places[first].width();
        first += 1;
    }
    (first, if first == selected { at_start(selected) } else { offset })
}

/// `sync_scroll` after TCM_SETPADDING and WM_SETFONT, which leave a row
/// a button selected scrolled where it is (tab2353, "scrolled buttons":
/// after "selected 9", "font set" and "padding set" have the buttons
/// where they were, the first one shown not at 2).
pub(super) fn sync_keeping(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let kept = with_tabs(ctx, hwnd, |t| t.shift);
    sync_scroll(ctx, memory, hwnd, false);
    with_tabs(ctx, hwnd, |t| t.shift = kept);
}

/// Bring the selected button of a single row of TCS_BUTTONS into view
/// (`picked`), the up-down told.
pub(super) fn show_button(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let tabs = with_tabs(ctx, hwnd, |t| t.clone());
    let places = places(ctx, hwnd, &tabs);
    let Some(selected) = usize::try_from(tabs.current).ok().filter(|&at| at < places.len()) else { return };
    let before = offset(&tabs, &places);
    let (first, shift) = picked(&places, tabs.first.min(places.len() - 1), before, selected, room(&tabs, client_width(ctx, hwnd)));
    if (first, shift) == (tabs.first, before) {
        return;
    }
    let updown = with_tabs(ctx, hwnd, |t| {
        (t.first, t.laid_first, t.shift) = (first, first, Some(shift));
        t.updown
    });
    if tabs.scrolling {
        user::send(ctx, memory, updown, crate::win32::updown::UDM_SETPOS32, 0, first as u32);
    }
    invalidate(ctx, hwnd);
}
