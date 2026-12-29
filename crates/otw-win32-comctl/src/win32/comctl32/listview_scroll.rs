//! The list view's scroll bars, icon labels and scrolling.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A list view's scroll bars are its window's own (#881, #898: Windows
/// Server 2022 and 2025, windows-oracle runs 50393678413 and 50468784227,
/// core's testdata/frame883-windows.txt and wrap897-windows.txt), each
/// set and cleared as the items, the columns and the room change (one may
/// bring the other: it takes 17 pixels of the room), whatever the style
/// it was made with said; none with LVS_NOSCROLL.
///
/// * Report view: WS_VSCROLL while its rows do not fit under the header,
///   counting rows (0 to the count less one, a page the rows that fit
///   whole, the position the top row); WS_HSCROLL while its columns are
///   wider than its client area, counting pixels (0 to the columns' width
///   less one, a page the client's width).
/// * List view: WS_HSCROLL while it has more columns than fit whole,
///   counting columns (a page the columns that fit whole); no vertical
///   bar.
/// * Large and small icons: WS_VSCROLL while the items end below the
///   client area, counting pixels (0 to the last item's bottom and one
///   more, a page the client's height), and WS_HSCROLL while they end
///   right of it (#927: the last of a row may, being laid out without
///   the vertical bar; with LVS_ALIGNLEFT they go on in columns).
///
/// The bars follow the list by what it moved, not to where it is: after
/// a program's own SetScrollInfo the bar says the program's position
/// and the list has not moved, and the next line down moves both by one
/// from where each was. Large and small icons go where that leaves them,
/// out of their items too (#927); a report and a list view stay inside
/// theirs.
pub(super) fn sync_list_scroll(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    // Version 6's icon and list views tell their parent of the move
    // that brings an item into view (`notify_scrolled`, #2395).
    let was = with_list(ctx, hwnd, |list| list.reveal.is_some().then_some((list.scrolled_across, list.scrolled)));
    follow_list(ctx, memory, hwnd);
    let Some(was) = was.filter(|_| user::is_window(ctx, hwnd) && ctx.shared.borrow().uxtheme.themed && view_of(ctx, hwnd) != LVS_REPORT) else { return };
    let now = with_list(ctx, hwnd, |list| (list.scrolled_across, list.scrolled));
    // (A list view goes by columns, across.)
    let moved = if view_of(ctx, hwnd) == LVS_LIST { (now.1 - was.1, 0) } else { (now.0 - was.0, now.1 - was.1) };
    if moved != (0, 0) {
        notify_scrolled(ctx, memory, hwnd, moved);
    }
}

/// The whole notches of a wheel turned by `delta`, as a delta: a list
/// view keeps a turn of less than a notch until the turns make one, and
/// scrolls for whole notches alone, in both versions (#2411; lv2410.c
/// "scroll", a report: "WM_MOUSEWHEEL -40" three times leaves the top
/// row at 9, 9 and then 12, with one pair of notifications). (A turn
/// back before the notch is whole was not measured: it takes from what
/// is kept.)
pub(super) fn wheel_notches(ctx: &ApiContext, hwnd: u32, delta: i32) -> i32 {
    with_list(ctx, hwnd, |list| {
        let total = list.wheel_kept + delta;
        list.wheel_kept = total % 120;
        total - list.wheel_kept
    })
}

/// Where the view is scrolled to, in what LVN_BEGINSCROLL counts
/// (`tell_scrolled`): a report's pixels across and rows down, a list
/// view's columns across, the icon views' pixels.
pub(super) fn scrolled_to(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    let view = view_of(ctx, hwnd);
    with_list(ctx, hwnd, |list| match view {
        LVS_REPORT => (list.left, list.top.min(i32::MAX as usize) as i32),
        LVS_LIST => (list.scrolled, 0),
        _ => (list.scrolled_across, list.scrolled),
    })
}

/// Version 6's LVN_BEGINSCROLL and LVN_ENDSCROLL for a message that
/// scrolled the view from `before` (`scrolled_to`), #2411: `message`
/// is the message, its wParam and its answer.
///
/// Windows (lv2410.c "scroll", comctl32 6.16; version 5 sends neither
/// anywhere): dx and dy are what the view moved by, a report's in
/// pixels across and rows down ("WM_VSCROLL SB_PAGEDOWN": "dx 0 dy 8";
/// "WM_HSCROLL SB_LINEDOWN": "dx 6 dy 0"), a list view's in columns,
/// the icon views' in pixels.
/// * WM_VSCROLL and WM_HSCROLL (the arrows, the track, top and bottom),
///   the wheel either way and, in a report, the Left and Right keys
///   tell of a move and of nothing when nothing moved (SB_LINEUP at the
///   top, SB_ENDSCROLL, a thumb code sent with nobody dragging).
/// * LVM_SCROLL that answers TRUE tells always, of "dx 0 dy 0" too;
///   where an icon view shows no bar that way, and so does not move, it
///   tells of the pixels asked for between 0 and 100, the range of a
///   bar never given one ("LVM_SCROLL 30 0": "dx 30 dy 0", "5000 0":
///   "dx 100", "-30 0": "dx 0", the origin where it was).
/// * A report brought to an item by LVM_ENSUREVISIBLE, Down, End, Home,
///   the page keys or a typed character, and a row deleted under a
///   view at its end, tell nothing. (The other views': `notify_scrolled`
///   from `sync_list_scroll`, #2395.)
pub(super) fn tell_scrolled(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, (msg, wparam, answer): (u32, u32, u32), before: (i32, i32)) {
    if !user::is_window(ctx, hwnd) {
        return;
    }
    let view = view_of(ctx, hwnd);
    let now = scrolled_to(ctx, hwnd);
    let mut moved = (now.0 - before.0, now.1 - before.1);
    match msg {
        // LVM_SCROLL
        0x1014 => {
            if answer == 0 {
                return;
            }
            if matches!(view, LVS_ICON | LVS_SMALLICON) && list_style(ctx, hwnd) & user::WS_HSCROLL == 0 && moved.0 == 0 {
                moved.0 = (wparam as i32).clamp(0, 100);
            }
        }
        // WM_KEYDOWN: a report's keys across.
        0x0100 => {
            if view != LVS_REPORT || moved.0 == 0 {
                return;
            }
            moved.1 = 0;
        }
        _ if moved == (0, 0) => return,
        _ => {}
    }
    notify_scrolled(ctx, memory, hwnd, moved);
}

/// Where an icon view scrolled to `at` goes, one way, to show an item
/// from `start` to `end` in a client area `page` long: by the least
/// that shows it whole (Windows: LVM_ENSUREVISIBLE of the last of 30
/// large icons puts its bottom on the client's; of one above, its top
/// on the top), or, `to_top` (version 6's item found by a typed
/// character, #2395), with its start at the top when it is not whole in
/// view (lv2398.c "icon-images-typed": "n" brings item 12 from under
/// the view to "0 54", where LVM_ENSUREVISIBLE leaves it at "142 196";
/// "icon-images-part": "d", item 10 shown in part at "150 204", too).
/// (How far the view goes is its bars': `sync_list_scroll`.)
pub(super) fn revealed(at: i32, (start, end): (i32, i32), page: i32, to_top: bool) -> i32 {
    if start < at || (to_top && end > at + page) {
        start
    } else if end > at + page {
        end - page
    } else {
        at
    }
}

/// The bars brought up to date (`sync_list_scroll`).
fn follow_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some((style, width, height)) = ctx.shared.borrow().gui.window(hwnd).map(|w| {
        // The room without either bar.
        let (l, t, r, b) = w.metrics.nc_insets_for(w.style & !(user::WS_VSCROLL | user::WS_HSCROLL), w.ex_style, false);
        (w.style, w.width - l - r, w.height - t - b)
    }) else {
        return;
    };
    note_view(ctx, hwnd);
    let view = view_of(ctx, hwnd);
    if view != LVS_LIST {
        with_list(ctx, hwnd, |list| list.list_view = None);
    }
    let bar = user::bar_width(ctx, hwnd);
    let scrolls = style & LVS_NOSCROLL == 0;
    let total = with_list(ctx, hwnd, |list| list.items.len());
    // Each bar's last value and page, and where the list is: down, across
    // (`raw` before it is kept inside its items).
    let (down, across, place, raw);
    let mut icons = false;
    // (Version 6's icon bars neither shown nor set, across and down: the
    // origin does not follow them.)
    let mut loose = [false; 2];
    if view == LVS_REPORT {
        let (total, columns) = (total as i32, with_list(ctx, hwnd, |list| list.columns.iter().map(|c| c.1).sum::<i32>()));
        let (header, row) = (rows_top(ctx, hwnd), row_height(ctx, hwnd).max(1));
        let fit = |height: i32| ((height - header) / row).max(0);
        let (vertical, horizontal) = if scrolls {
            let mut horizontal = columns > width;
            let vertical = total > fit(height - if horizontal { bar } else { 0 });
            if vertical && !horizontal {
                horizontal = columns > width - bar;
            }
            (total > fit(height - if horizontal { bar } else { 0 }), horizontal)
        } else {
            (false, false)
        };
        user::show_scroll_bar(ctx, memory, hwnd, 1, vertical);
        user::show_scroll_bar(ctx, memory, hwnd, 0, horizontal);
        let client = width - if vertical { bar } else { 0 };
        let rows = fit(height - if horizontal { bar } else { 0 });
        (raw, place) = with_list(ctx, hwnd, |list| {
            let raw = (list.top.min(i32::MAX as usize) as i32, list.left);
            list.top = list.top.min((total - rows.max(1)).max(0) as usize);
            list.left = list.left.clamp(0, (columns - client).max(0));
            (raw, (list.top as i32, list.left))
        });
        down = ((total - 1).max(0), rows.min(total).max(1) as u32);
        across = ((columns - 1).max(0), columns.min(client).max(0) as u32);
    } else if view == LVS_LIST {
        let font = ListFont::of(ctx, hwnd);
        let widest = [icon_widest(ctx, hwnd, view, &font)];
        let layout = IconLayout::of(ctx, hwnd, view, &font, &widest);
        let columns = layout.columns(total);
        // (Version 6's view rectangle, taken when the items' count
        // changes, #1085.)
        let fresh = (columns * layout.cell.0, layout.per_line * layout.cell.1);
        with_list(ctx, hwnd, |list| {
            if list.list_view.map_or(true, |kept| kept.1 != total) {
                list.list_view = Some((fresh, total));
            }
        });
        let page = (width / layout.cell.0.max(1)).max(0);
        user::show_scroll_bar(ctx, memory, hwnd, 1, false);
        user::show_scroll_bar(ctx, memory, hwnd, 0, scrolls && columns > page.max(1));
        let last = list_last_column(columns, page, ctx.shared.borrow().uxtheme.themed);
        down = (0, 0);
        across = ((columns - 1).max(0), page as u32);
        // The item to bring into view, by the least that shows its
        // column whole (as the bars now leave the client area).
        let reveal = with_list(ctx, hwnd, |list| (list.reveal.take(), core::mem::take(&mut list.reveal_top)).0).filter(|&index| index < total);
        let wanted = reveal.map(|index| index as i32 / IconLayout::of(ctx, hwnd, view, &font, &widest).per_line);
        let (was, scrolled) = with_list(ctx, hwnd, |list| {
            if let Some(column) = wanted {
                if column < list.scrolled {
                    list.scrolled = column;
                } else if column + 1 > list.scrolled + page.max(1) {
                    list.scrolled = column + 1 - page.max(1);
                }
            }
            let was = list.scrolled;
            list.scrolled = list.scrolled.clamp(0, last);
            (was, list.scrolled)
        });
        (raw, place) = ((0, was), (0, scrolled));
    } else {
        icons = true;
        // (Where the items added would go, for the bars; they take
        // those places when next asked for, in the image lists and
        // room they have then: `settle_icons`.)
        let (unplaced, free_slot) = with_list(ctx, hwnd, |list| (list.items.kept.iter().enumerate().filter(|(_, item)| item.place.is_none()).map(|(index, _)| index).collect::<Vec<_>>(), list.free_slot));
        place_icons(ctx, hwnd);
        let font = ListFont::of(ctx, hwnd);
        let widths = icon_widths(ctx, hwnd, &font);
        let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
        with_list(ctx, hwnd, |list| {
            list.free_slot = free_slot;
            for index in unplaced {
                if let Some(item) = list.items.kept.get_mut(index) {
                    item.place = None;
                }
            }
        });
        let v6 = ctx.shared.borrow().uxtheme.themed;
        if v6 {
            let offset = origin_offset(ctx, hwnd);
            with_list(ctx, hwnd, |list| {
                list.had_items |= total > 0;
                if let Some(origin) = v6_origin((list.scrolled_across, list.scrolled), offset, scrolls, list.had_items, false) {
                    (list.scrolled_across, list.scrolled) = origin;
                    list.synced = (origin.1, origin.0);
                }
            });
        }
        let room = (height - layout.top).max(0);
        // The view rectangle (#989; Windows, lv977.c and lv989.c, runs
        // 50496805347 and 50504499585): the items' bounds and the origin,
        // taken again when the items, the room or the view change, not
        // when the view scrolls. Its bars count from its left and top: an
        // item at -20,300 among large icons of 75 makes it 170 wide from
        // -28, SB_HORZ 0..169 page 169.
        let extent = layout.extent(&widths);
        let key = view_key(extent, (width, height), view, style);
        // (After LVA_SNAPTOGRID the view rectangle is the one before it:
        // Windows' bars stay as they were, though items go past them.)
        // (Version 5's large icons held where they were arranged keep
        // the bars they had too, #1317: lv1066.c rounds lv1125 and lv1308,
        // runs 50810622124 and 50909783438, "Vicon L32" SB_VERT 0..411 as
        // before the images of 32, "Vicon P L32" 0..584, and no bar
        // across comes that would size the list and arrange them.)
        let held = !v6 && view == LVS_ICON && with_list(ctx, hwnd, |list| list.bars_held && list.arrangement_held == Some(view));
        let kept = with_list(ctx, hwnd, |list| match core::mem::take(&mut list.snapped) || held {
            true => list.view_rect.map(|kept| (kept.0, key, kept.2)),
            false => list.view_rect.filter(|kept| kept.1 == key),
        });
        // (Version 6's small icons, #1214: a view rectangle taken again
        // keeps the origin inside the view down, from the items' points
        // to its last page; LVM_GETORIGIN 283 with the items placed
        // again from 285 and the bar at 0, or 458 with the bar at its
        // last, 460, where they went from 594 back to 0. The last page is
        // the one the bars leave, #1307: lv1085v6's LVS_ALIGNLEFT list with
        // item 3 at -50,-30 and both bars, SB_VERT 0..92 page 69 pos 24,
        // origin 0,-8, not the 86 the client has without the bar across.)
        let small = layout.small_v6() && scrolls && kept.is_none();
        let down_view = layout.view_v6(&widths).filter(|_| small).zip(extent).map(|(view, e)| (view.1, e.3));
        // (Without the bar down, only as far as shows the view, #1312:
        // `origin_in_view`.)
        let keep_inside = |page: i32, shown: bool| {
            if let Some((top, bottom)) = down_view {
                with_list(ctx, hwnd, |list| list.scrolled = origin_in_view(list.scrolled, top, bottom, page, shown));
            }
        };
        let origin = with_list(ctx, hwnd, |list| (list.scrolled_across, list.scrolled));
        // (Version 6's is its items alone, `IconLayout::view_v6`, not the
        // origin, #1305: large icons with item 3 at -20,2 and the origin
        // at -35 make SB_HORZ 0..114 page 109 pos 6, and with it put at
        // 300,200 0..352 pos 0, the origin back at 0.)
        let fresh = || match (v6, layout.view_v6(&widths)) {
            (true, Some(view)) => view,
            (true, None) => (origin.0, origin.1, origin.0, origin.1),
            _ => extent.map_or((origin.0, origin.1, origin.0, origin.1), |e| (e.0.min(origin.0), down_view.map_or(e.1, |view| view.0).min(origin.1), e.2, e.3)),
        };
        let mut rect = kept.map_or_else(fresh, |kept| kept.0);
        let mut size = (rect.2 - rect.0, rect.3 - rect.1);
        // Each bar's way: shown while the view is wider (higher) than the
        // client area, or as wide and reaching past it; not shown but
        // given the view's range, whole in its page, where the view fits
        // but reaches past the client area (Windows: an item at 3,4 makes
        // 0..146 page 147 and moves the origin to -5, the view's left);
        // else left as it is (`hidden`). One bar takes 17 pixels of the
        // room from the other (#927; Windows: 12 large icons in rows of 3
        // cells of 43 end at 131 and 154 in a client area 146 x 96: the
        // vertical bar leaves 129, so the horizontal one comes too: SB_HORZ
        // 0..130 page 129, SB_VERT 0..153 page 79; lv977.c: a view 146
        // wide from -18 in a client area 146 wide from 0 brings both).
        // Taken with the view rectangle, not again as the view scrolls.
        let ways = kept.map_or_else(
            || {
                // (Version 6's origin goes inside its view, `fresh`: a
                // view that fits is where it starts, no bar set. Its bars
                // come for the view rectangle, `IconLayout::view_v6`, not
                // the items' bounds and 2 past them: Windows' 40 large
                // icons in rows of three cells of 43, bounds 0 0 128 581,
                // show both in a client area of 150 x 120 for a view from
                // -2 to 130 (labels 43 wide and 2), and six whose view is
                // 168 wide none across in a client 169 wide, lv1066.c
                // rounds lv1312 and lv1300, runs 51009484825 and
                // 50903915099. The ranges are the view's: `rect`.)
                let origin = if v6 { (rect.0, rect.1) } else { origin };
                let reaches = |start: i32, end: i32, at: i32, room: i32| start < at || end > at + room;
                let needs = |extent: i32, start: i32, end: i32, at: i32, room: i32| extent > room || extent == room && reaches(start, end, at, room);
                let (mut vertical, mut horizontal) = (false, false);
                if scrolls {
                    vertical = needs(size.1, rect.1, rect.3, origin.1, room);
                    horizontal = needs(size.0, rect.0, rect.2, origin.0, width - if vertical { bar } else { 0 });
                    if horizontal && !vertical {
                        vertical = needs(size.1, rect.1, rect.3, origin.1, room - bar);
                    }
                }
                let page = ((room - if horizontal { bar } else { 0 }).max(0), (width - if vertical { bar } else { 0 }).max(0));
                let way = |shown: bool, start: i32, end: i32, at: i32, page: i32| match () {
                    _ if shown => IconBar::Shown,
                    _ if scrolls && reaches(start, end, at, page) => IconBar::Set,
                    _ => IconBar::Hidden,
                };
                [way(horizontal, rect.0, rect.2, origin.0, page.1), way(vertical, rect.1, rect.3, origin.1, page.0)]
            },
            |kept| kept.2,
        );
        let (horizontal, vertical) = (ways[0] == IconBar::Shown, ways[1] == IconBar::Shown);
        loose = ways.map(|way| v6 && way == IconBar::Hidden);
        user::show_scroll_bar(ctx, memory, hwnd, 0, horizontal);
        user::show_scroll_bar(ctx, memory, hwnd, 1, vertical);
        let page = ((room - if horizontal { bar } else { 0 }).max(0), (width - if vertical { bar } else { 0 }).max(0));
        keep_inside(page.0, vertical);
        let derive = kept.is_none();
        // Version 6's origin, a view rectangle taken again, goes inside
        // it, from its start to its last page, where the bar shows that
        // way, and else as far as shows the view (#1305, #1312,
        // `origin_in_view`; lv1085v6: small icons with item 3 at -20,2 and
        // no bar across, origin -20,-2; large icons with it at 300,200,
        // origin 0,5 and SB_HORZ 0..352 pos 0, from -20).
        // (Large icons' view is taken again where a bar came or went, at
        // the origin across that put there: `retaken_view_v6`.)
        // (After LVM_ARRANGE large icons' origin is the start of a view
        // that fits, wherever it was: #2326, lv2306.c "places", "large
        // icons arranged", version 6: an item put at 10,130 takes the
        // origin to -11,0, the view's left; LVA_ALIGNTOP then arranges
        // them from 21,2 and the origin is 0,0, though the view from 0 to
        // 299 showed whole in the 316 of the client at -11 too; a spacing
        // of 90 x 80 set, origin -8,0, and LVA_DEFAULT, 0,0. A view
        // scrolled by its bar stays where it is, lv1207v6.)
        // (lv2325.c "arranged": forty items scrolled down by 100 stay
        // there, and across they go back to the start of a view that
        // fits again. Small icons' origin goes back too, "origin -30 -2"
        // and "0 -32" to "0 -2"; not done here, where theirs is not
        // their view's start.)
        let arranged_now = with_list(ctx, hwnd, |list| core::mem::take(&mut list.arranged_now)) && view == LVS_ICON;
        let mut seen = layout.origin_x();
        if derive && v6 && scrolls && total > 0 {
            with_list(ctx, hwnd, |list| {
                list.scrolled_across = if arranged_now && !horizontal { rect.0 } else { origin_in_view(list.scrolled_across, rect.0, rect.2, page.1, horizontal) };
                list.scrolled = if arranged_now && !vertical { rect.1 } else { origin_in_view(list.scrolled, rect.1, rect.3, page.0, vertical) };
            });
            let bars_changed = (style & user::WS_HSCROLL != 0) != horizontal || (style & user::WS_VSCROLL != 0) != vertical;
            if view == LVS_ICON && bars_changed {
                let at = with_list(ctx, hwnd, |list| list.scrolled_across);
                let (again, origin, taken_at) = retaken_view_v6(|seen| layout.view_v6_seen(&widths, seen), rect, seen, at, |at, view| origin_in_view(at, view.0, view.2, page.1, horizontal));
                (rect, seen) = (again, taken_at);
                size = (rect.2 - rect.0, rect.3 - rect.1);
                with_list(ctx, hwnd, |list| list.scrolled_across = origin);
            }
        }
        // A bar not shown (#978; Windows, lvicon927.c, run 50481418143):
        // one that never was keeps the range a window's bar has before it
        // is set, 0..100 with no page, once the other bar was shown or
        // set, and scrolls the view by it (WM_HSCROLL SB_RIGHT goes 100
        // across); one that was shown is 0..0 with a page of 1; one that
        // was set keeps what it was set to (Windows' small icons after
        // LVM_ARRANGE: SB_HORZ 0..158 page 159 as an item at -20 left it).
        // Both bars shown and both going leaves the window none at all
        // (Windows: GetScrollInfo then fails on either, 0..0 page 0, and
        // a bar shown later is as if neither ever was), where one going
        // while the other stays or was never shown is 0..0 page 1.
        let wiped = style & (user::WS_HSCROLL | user::WS_VSCROLL) == user::WS_HSCROLL | user::WS_VSCROLL && ways == [IconBar::Hidden; 2];
        if wiped {
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                w.clear_scroll_info();
            }
        }
        let (shown, set) = with_list(ctx, hwnd, |list| {
            if wiped {
                list.bars_shown = [false; 2];
                list.bars_set = [None; 2];
            }
            list.bars_shown[0] |= horizontal;
            list.bars_shown[1] |= vertical;
            for (index, extent) in [(0, size.0), (1, size.1)] {
                if ways[index] == IconBar::Set {
                    list.bars_set[index] = Some(((extent - 1).max(0), extent.max(0) as u32));
                }
            }
            list.view_rect = Some((rect, key, ways));
            if derive {
                list.view_extent = extent;
                list.view_seen = seen;
            }
            (list.bars_shown, list.bars_set)
        });
        let hidden = |index: usize| match (shown[index], set[index]) {
            (true, _) => (0, 1),
            (false, Some(range)) => range,
            _ if shown[1 - index] || set[1 - index].is_some() => (100, 0),
            _ => (0, 0),
        };
        down = if vertical || !scrolls { ((size.1 - 1).max(0), page.0 as u32) } else if ways[1] == IconBar::Set { ((size.1 - 1).max(0), size.1.max(0) as u32) } else { hidden(1) };
        across = if horizontal {
            ((size.0 - 1).max(0), page.1 as u32)
        } else if !scrolls {
            (0, 0)
        } else if ways[0] == IconBar::Set {
            ((size.0 - 1).max(0), size.0.max(0) as u32)
        } else {
            hidden(0)
        };
        // The item to bring into view, by the least that shows it whole
        // (Windows: LVM_ENSUREVISIBLE of the last of 30 large icons puts
        // its bottom on the client's; of one above, its top on the top).
        // (Version 6 brings the item a typed character found to the top
        // instead: `revealed`, #2395.)
        let (reveal, to_top) = with_list(ctx, hwnd, |list| (list.reveal.take(), core::mem::take(&mut list.reveal_top)));
        let wanted = reveal.filter(|&index| index < widths.len()).map(|index| layout.content_item(index, widths[index]).bounds);
        raw = with_list(ctx, hwnd, |list| {
            if let Some(item) = wanted {
                list.scrolled = revealed(list.scrolled, (item.top, item.bottom), page.0.max(1), to_top && v6);
                list.scrolled_across = revealed(list.scrolled_across, (item.left, item.right), page.1.max(1), false);
            }
            (list.scrolled, list.scrolled_across)
        });
        place = raw;
        // A view rectangle taken again puts each bar where the origin is
        // in it, and the origin where the bar can go (Windows: the origin
        // at -5 with the view from -28 and a bar of 0..169 page 169 goes
        // to the bar's last position, 1, and the origin to -27).
        // (Version 5's bar that never was keeps its position, #1207:
        // Windows, lv1066.c round lv1207, run 50980062175, six large
        // icons taken to SB_HORZ's 100 of 0..100 with no page by SB_RIGHT
        // stay at 100 when LVM_ARRANGE takes the view rectangle again.)
        let never = |index: usize| !v6 && ways[index] == IconBar::Hidden && !shown[index] && set[index].is_none();
        if derive && scrolls {
            let rect_at = (rect.1, rect.0);
            if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                for (index, at) in [(1, raw.0 - rect_at.0), (0, raw.1 - rect_at.1)] {
                    if !never(index) {
                        w.scroll[index].2 = at;
                    }
                }
            }
            with_list(ctx, hwnd, |list| {
                list.synced = place;
                list.asked = (0, 0);
            });
        }
    }
    // What the list moved by since the bars were last brought up to
    // date, and what its bars' arrows, tracks and thumbs asked for (all
    // of it, where the list had less to go: Windows' SB_LEFT of a bar a
    // program put at 4 over a list at its first column leaves the bar at
    // 0).
    let (before, asked) = with_list(ctx, hwnd, |list| (core::mem::replace(&mut list.synced, place), core::mem::take(&mut list.asked)));
    if scrolls {
        // What each bar could not go of what the list moved (down,
        // across).
        let mut short = (0, 0);
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            for (index, (last, page), moved) in [(1, down, raw.0 - before.0 + asked.0), (0, across, raw.1 - before.1 + asked.1)] {
                // (Version 5's list view a column past its bar's last,
                // #1299: the bar stays at its last until the list comes
                // back to it; Windows, lv1275, from 25 columns across
                // with the bar at 24, -129 goes to 24 and the bar stays.)
                let (_, was_last, at, was_page) = w.scroll[index];
                // (`move_list` keeps where it went and by how much: where
                // it was before is the difference.)
                let was = before.1 - asked.1;
                let past = view == LVS_LIST && index == 0 && at == user::scroll_position(0, was_last, was_page, i32::MAX) && was > at;
                let wanted = if past { was } else { at }.saturating_add(moved);
                let pos = user::scroll_position(0, last, page, wanted);
                w.scroll[index] = (0, last, pos, page);
                *(if index == 1 { &mut short.0 } else { &mut short.1 }) = wanted - pos;
            }
            if !icons || w.scroll != [(0, 0, 0, 0); 2] {
                w.scroll_info = true;
            }
        }
        // Large and small icons are not kept inside their items (#927):
        // they go as far as their bar does, from where they are. After a
        // program's own SetScrollInfo to 50, the thumb dragged to the
        // top leaves the view 50 above its items (Windows:
        // LVM_GETORIGIN 2,-50). (Not by version 6's bar that is neither
        // shown nor set, `loose`, #1312: small icons with item 0 put at
        // 400,2 keep the origin at -2 with SB_VERT 0..100 at 0.)
        if icons && short != (0, 0) {
            with_list(ctx, hwnd, |list| {
                list.scrolled -= if loose[1] { 0 } else { short.0 };
                list.scrolled_across -= if loose[0] { 0 } else { short.1 };
                list.synced = (list.scrolled, list.scrolled_across);
            });
        }
    } else if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        w.clear_scroll_info();
    }
    layout_header(ctx, memory, hwnd);
}

/// Version 6's small icons keep their view rectangle, and so their bars'
/// ranges, over WM_THEMECHANGED (SetWindowTheme sends it) that does not
/// measure their rows (no check boxes), though the theme makes their
/// bounds another height (#1279; Windows Server 2025 and 2022,
/// `scripts/windows-oracle/lv1066.c` rounds lv1124, lv1125 and lv1205,
/// `testdata/lv1125v6-windows.txt`: "Vsmall E" SB_VERT 0..575 as before,
/// item 29 at 551 with bounds 18 high; "Vsmall E S16 S0 E0" 0..604 with
/// them 20 high; "Vsmall S16 E H" 0..575). What takes it again later is
/// what changes the items' extent: WM_SETTINGCHANGE that measures the
/// rows ("Vsmall E T" 0..604), images that place them again.
pub(super) fn theme_keeps_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if ctx.shared.borrow().uxtheme.themed && view_of(ctx, hwnd) == LVS_SMALLICON {
        // (As after LVA_SNAPTOGRID: the view rectangle the bars had.)
        with_list(ctx, hwnd, |list| list.snapped = true);
        sync_list_scroll(ctx, memory, hwnd);
    }
}

/// Version 6's small icons keep their view rectangle, and so their bars'
/// ranges, over the font WM_SETTINGCHANGE makes again for a list in its
/// own font (`own_font_follows`), as over the theme (`theme_keeps_view`),
/// where WM_SETFONT takes it again: what takes it again later is the
/// items' extent changing, as they are arranged again (#1421; Windows
/// Server 2025 and 2022, `lv1066.c` rounds lv1201 and lv1125, runs
/// 50833985995 and 50810622124, `testdata/lv1201v6-windows.txt` and
/// `lv1125v6-windows.txt`: "Vsmall G2 F0 G0 T", the
/// items held at 0,19 0,38 by WM_SETFONT of Arial -20's rows of 27, SB_VERT
/// 0..583 still after T brings back Segoe UI 9 and its rows of 19, though
/// the items' bounds are 19 high; "Vsmall G2 F F0 G0 T" the same; "Vsmall
/// G2 T G0 T", the items in rows of 27 and arranged again in rows of 19,
/// 0..575; WM_SETFONT itself takes it, "Vsmall L16 Fa F0" 0..575).
pub(super) fn font_keeps_view(ctx: &ApiContext, hwnd: u32) {
    if ctx.shared.borrow().uxtheme.themed && view_of(ctx, hwnd) == LVS_SMALLICON {
        // (Taken up by the bars that WM_SETFONT brings up to date.)
        with_list(ctx, hwnd, |list| list.snapped = true);
    }
}

/// Version 6's small icons under LVS_AUTOARRANGE are placed again past
/// where they still are (`small_again`) where WM_SETTINGCHANGE takes
/// another large icon spacing than `gap` (`take_icon_gap`), and the bars
/// follow them there before the setting arranges them from the first cell
/// (`small_from_start`): the origin goes into the view as it is then
/// (`origin_in_view`) and stays where the view arranged again holds it
/// (#1421; Windows Server 2025 and 2022, `lv1066.c` round lv1125, run
/// 50810622124, `testdata/lv1125v6-windows.txt`: "Vsmall L16 Fa G1 T", the
/// items held at 0,19 0,38 with bounds 27 high by WM_SETFONT of Arial
/// -20, the system's spacing 90 x 100: item 0 at 0,0 with its bounds at
/// -592, the origin at 594, the first row of 27 past item 29's bounds,
/// SB_VERT 0..815; without the new spacing, "Vsmall L16 Fa T", at 2, and
/// items each in its own row, "Vsmall G1 T", stay at 0,0 with bounds at 2).
pub(super) fn settings_spacing_again(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, gap: Option<(i32, i32)>) {
    if with_list(ctx, hwnd, |list| list.icon_gap) == gap || view_of(ctx, hwnd) != LVS_SMALLICON || !ctx.shared.borrow().uxtheme.themed {
        return;
    }
    small_again(ctx, hwnd);
    sync_list_scroll(ctx, memory, hwnd);
}

/// What a kept view rectangle of large and small icons holds for: the
/// items' extent, the room without the bars, the view and LVS_NOSCROLL.
type ViewKey = (Option<(i32, i32, i32, i32)>, (i32, i32), u32);

fn view_key(extent: Option<(i32, i32, i32, i32)>, room: (i32, i32), view: u32, style: u32) -> ViewKey {
    (extent, room, view | style & LVS_NOSCROLL)
}

/// The origin across at which version 6's large icons' view rectangle
/// was last taken by the bars (`sync_list_scroll`), while it holds:
/// LVM_GETVIEWRECT has their labels where the client saw them then, not
/// as it sees them now (`IconLayout::view_v6_seen`), so it moves by what
/// the view scrolls and no more (#1332; Windows Server 2025 and 2022,
/// `lv1066.c` round lv1332, run 51137644400,
/// `testdata/lv1332v6-windows.txt`: 40 icons of 43 in rows of three made
/// with the origin at 0, view -2 0 130 583, labels "Item 10" of 43 under
/// icons 0..42 at 0; SB_LEFT to the origin -2 answers 0 0 132 583, though
/// those labels are at 1 now; two to a row made with the origin at -3, 0
/// 0 90 841, and SB_RIGHT to 97 -100 0 -10 841).
pub(super) fn kept_view_v6(ctx: &ApiContext, hwnd: u32, view: u32, extent: Option<(i32, i32, i32, i32)>) -> Option<i32> {
    if view != LVS_ICON || !ctx.shared.borrow().uxtheme.themed {
        return None;
    }
    let room = ctx.shared.borrow().gui.window(hwnd).map(|w| {
        let (l, t, r, b) = w.metrics.nc_insets_for(w.style & !(user::WS_VSCROLL | user::WS_HSCROLL), w.ex_style, false);
        (w.width - l - r, w.height - t - b)
    })?;
    let key = view_key(extent, room, view, list_style(ctx, hwnd));
    with_list(ctx, hwnd, |list| list.view_rect.filter(|kept| kept.1 == key).map(|_| list.view_seen))
}

/// Version 6's room for large icons arranged (`IconLayout::of`, so
/// LVS_AUTOARRANGE and LVM_ARRANGE): rows beside the vertical bar where
/// all `count` of them in rows of the room without it take more rows than
/// its height holds, as for those added (`rows_beside_bar`; #1332, Windows
/// Server 2025 and 2022, `lv1066.c` round lv1332, run 51137644400,
/// `testdata/lv1332v6-windows.txt`): 40 icons of 43 with LVS_AUTOARRANGE
/// in a client 142 to 145 wide go two to a row in the 125 to 128 the bar
/// leaves (view 0 0 90 841, no bar across), where version 5 keeps three
/// and shows both bars; in 146 three to the 129 (view 132 wide, both
/// bars). Small icons are not measured and take the room as it is.
pub(super) fn arranged_beside_bar(ctx: &ApiContext, hwnd: u32, view: u32, room: (i32, i32), cell: (i32, i32), down: bool, count: usize) -> (i32, i32) {
    if view != LVS_ICON {
        return room;
    }
    rows_beside_bar(ctx, hwnd, room, room.0, cell, down, count)
}

/// Version 6's room for large and small icons added without
/// LVS_AUTOARRANGE (`place_icons`), `room` as the client area is without
/// the vertical bar (`full` its width then): rows as wide as fit beside
/// that bar where all `count` items, in rows of cells `cell` as many as
/// `room` holds, take more rows than its height holds (#1312; Windows
/// Server 2025 and 2022, `lv1066.c` round lv1312, run 51009484825,
/// `testdata/lv1312v6-windows.txt`): small icons of 96 x 19 in a client
/// 196 x 156, 16 items two to a row (8 rows of 19, 152; the bar comes for
/// their bounds after and they stay), 17 one to a row (9 rows, 171);
/// large icons of 43 in 176 x 156, 12 four to a row (3 rows, 129), 13
/// three. Not in columns (LVS_ALIGNLEFT, `columns_room`), with
/// LVS_NOSCROLL or in version 5, which takes the room as it is (two to a
/// row for 17 and for 100).
pub(super) fn rows_beside_bar(ctx: &ApiContext, hwnd: u32, room: (i32, i32), full: i32, cell: (i32, i32), down: bool, count: usize) -> (i32, i32) {
    let themed = ctx.shared.borrow().uxtheme.themed;
    if !themed || down || room.0 < full || list_style(ctx, hwnd) & LVS_NOSCROLL != 0 {
        return room;
    }
    let per_row = (room.0 / cell.0.max(1)).max(1) as usize;
    let rows = count.div_ceil(per_row) as i64;
    if rows * i64::from(cell.1) > i64::from(room.1) {
        (room.0 - user::bar_width(ctx, hwnd), room.1)
    } else {
        room
    }
}

/// Where version 6's origin of large or small icons goes along a way its
/// view rectangle (`start`..`end` that way) is taken again, a page of
/// `page` (#1312): with the bar shown that way inside the view, from its
/// start to its last page (#1305); with none, only as far as brings the
/// view into the client area, so a view that fits and shows whole leaves
/// it where it is. Windows Server 2025 and 2022 (`lv1066.c` rounds lv1300
/// and lv1312, runs 50903915099 and 51009484825): small icons with item 0
/// put at 400,2 keep the origin 2 above the view (0,-2, the view from 2
/// under the client's top) and with it at -20,2 go to -20,-2; large icons
/// with item 0 at 2,400 go to -19,0, the view's left; with it at -10,400
/// and both bars to -20 of a view from -31 to 149 in a page of 169.
pub(super) fn origin_in_view(at: i32, start: i32, end: i32, page: i32, shown: bool) -> i32 {
    match () {
        _ if shown => at.min(end - page).max(start),
        _ if at > start => start,
        _ if at + page < end => end - page,
        _ => at,
    }
}

/// Version 6's large icons' view rectangle taken again where a bar came
/// or went with it (the client area changed, as at WM_SIZE) and going
/// inside it (`origin_in_view`, `inside`) moved the origin across from
/// `seen`, where `view` was taken, to `at`: once more, the labels as the
/// client sees them there (`view_of(at)`, `IconLayout::view_v6_seen`),
/// and the origin inside that. Gives the view, the origin and where the
/// view was taken. A label a pixel wider than its icon at the client's
/// left edge starts there at the origin 0 and a pixel left of its icon
/// once the origin is left of 0 (`v6_label_left`), so the view taken
/// again starts a pixel further left (#1421; Windows Server 2025 and
/// 2022, `lv1066.c` round lv1312, run 51009484825,
/// `testdata/lv1312v6-windows.txt`: 13 large icons, the 13th bringing
/// the vertical bar and three to a row beside it, "Item 12" of 43 alone
/// in the last row under 0..42, origin -3,0 and LVM_GETVIEWRECT 0 0 133
/// 196, "Item 12" at 2; at the origin 0 the view starts at -2). Where no
/// bar comes the view is taken once: round lv1273, run 50884900474,
/// "Vicon L32" with item 0's label made empty (75 under the icon 0..74)
/// has the origin -2 and that label at 1, a pixel left of its icon.
pub(super) fn retaken_view_v6(
    view_of: impl Fn(i32) -> Option<(i32, i32, i32, i32)>,
    view: (i32, i32, i32, i32),
    seen: i32,
    at: i32,
    inside: impl Fn(i32, (i32, i32, i32, i32)) -> i32,
) -> ((i32, i32, i32, i32), i32, i32) {
    match view_of(at) {
        Some(again) if at != seen => (again, inside(at, again), at),
        _ => (view, at, seen),
    }
}

/// Where version 6's view rectangle of a small icon starts across, in
/// OTW's coordinates (`IconLayout::view_v6`), given whether the list has
/// small images, the item's point and its bounds' left. Where the bounds
/// are 2 right of the points (`origin_offset`, LVM_GETORIGIN's x -2), the
/// view of items with images starts at their bounds, Windows' origin
/// being 2 before its left, and so goes inside the view as the bar across
/// comes (`origin_in_view`): Windows Server 2025 and 2022 (`lv1066.c`
/// round lv1358, run 51045597708, `testdata/lv1358v6-windows.txt`), 30
/// items in a client 129 wide, the small images given after them, item 0
/// at 60,2 or 70,2: origin -2,0 and LVM_GETVIEWRECT from 2; at 71,2 (the
/// view to 128) -1, from 1; at 72,2 (to 129) 0, from 0; at 73,2 and on the
/// bar across (SB_HORZ 0..129 page 129) and 0, and 0 still when item 0 is
/// put back at 2,2 and the bar goes. Without images the view starts at
/// the points (lv1085's "no images": origin -2,-2, bounds 2 2 39 154 and
/// the view 0 0 43 158).
pub(super) fn small_view_left(images: bool, point: i32, bounds_left: i32) -> i32 {
    if images {
        bounds_left
    } else {
        point
    }
}

/// How far LVM_GETORIGIN's answer of large or small icons is before
/// where OTW keeps them scrolled to (`scrolled_across`, `scrolled`):
/// version 6's small icons 2 above, where their bounds are 2 under their
/// points (#1066, lv1066.c, run 50547136013: "origin 0,-2" as made, 0,19
/// at SB_VERT's 21), and 2 left where they are 2 right of them (#1213).
pub(super) fn origin_offset(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    let above = if view_of(ctx, hwnd) == LVS_SMALLICON && ctx.shared.borrow().uxtheme.themed { 2 } else { 0 };
    let left = if above != 0 && !with_list(ctx, hwnd, |list| list.small_flush) { 2 } else { 0 };
    (left, above)
}

/// LVM_GETORIGIN's point of large or small icons.
pub(super) fn origin_answer(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    let offset = origin_offset(ctx, hwnd);
    with_list(ctx, hwnd, |list| (list.scrolled_across - offset.0, list.scrolled - offset.1))
}

/// Version 6's origin of large or small icons where it is not their
/// view's (#1305, #1306; Windows Server 2025, `lv1066.c` round lv1085,
/// run 50818262551, `testdata/lv1085v6-windows.txt`), given OTW's
/// (`scrolled`, as `scrolled_across` and `scrolled` are) and the
/// offset of its answer (`origin_offset`); None where it is the view's
/// (`sync_list_scroll`).
///
/// * LVS_NOSCROLL: 0,0 always, small icons' bounds at their points
///   ("LVS_SMALLICON, 130 x 70, 8 items, LVS_NOSCROLL": origin 0,0,
///   items 0 0 53 152, after an item put at -20,2 and LVM_SCROLL too).
/// * A list that never had an item: 0,0 ("LVS_SMALLICON, 190 x 150, no
///   items": 0,0 and view 0 0 0 0 until "one item" makes it 0,-2).
/// * `emptied` (LVM_DELETEALLITEMS): what was past 0 goes back to 0,
///   what was before it stays (0,34 to 0,0; small icons 0,7 to 0,0,
///   -2,7 with no images to -2,0, 10,-2 to 0,-2).
pub(super) fn v6_origin(scrolled: (i32, i32), offset: (i32, i32), scrolls: bool, had_items: bool, emptied: bool) -> Option<(i32, i32)> {
    match () {
        _ if !scrolls || !had_items => Some(offset),
        _ if emptied => Some((scrolled.0.min(offset.0), scrolled.1.min(offset.1))),
        _ => None,
    }
}

/// The widths of an icon view's labels in its font, kept while no label,
/// image list or font changes (`widths_after`), so that a list filled
/// item by item measures each label once. The labels its parent keeps
/// (LPSTR_TEXTCALLBACK) are not asked for here: they count as empty.
pub(super) fn icon_widths(ctx: &ApiContext, hwnd: u32, font: &ListFont) -> Vec<i32> {
    if let Some(widths) = with_list(ctx, hwnd, |list| list.widths.as_ref().filter(|kept| kept.0 == font.handle && kept.1.len() == list.items.len()).map(|kept| kept.1.clone())) {
        return widths;
    }
    let labels: Vec<Option<Vec<u16>>> = with_list(ctx, hwnd, |list| list.items.labels().map(|label| label.map(<[u16]>::to_vec)).collect());
    let widths: Vec<i32> = labels.iter().map(|label| label.as_ref().map_or(0, |label| font.line_width(label))).collect();
    with_list(ctx, hwnd, |list| list.widths = Some((font.handle, widths.clone())));
    widths
}

/// The widest label a small-icon or list view keeps (its cells' width;
/// large icons' cells are the icon spacing), in its font.
pub(super) fn icon_widest(ctx: &ApiContext, hwnd: u32, view: u32, font: &ListFont) -> i32 {
    if view == LVS_ICON {
        return 0;
    }
    icon_widths(ctx, hwnd, font).into_iter().max().unwrap_or(0)
}

/// The labels' widths kept (`icon_widths`) after message `msg`, which
/// gave `result`: an item put in is measured alone; what may change the
/// other labels, their order or their size forgets them.
pub(super) fn widths_after(ctx: &ApiContext, hwnd: u32, msg: u32, result: u32) {
    match msg {
        // LVM_INSERTITEMA/W
        0x1007 | 0x104D if result != u32::MAX => {
            let Some(handle) = with_list(ctx, hwnd, |list| list.widths.as_ref().map(|kept| kept.0)) else { return };
            let font = ListFont::of(ctx, hwnd);
            let label = with_list(ctx, hwnd, |list| list.items.labels().nth(result as usize).flatten().map(<[u16]>::to_vec));
            let width = label.as_ref().map_or(0, |label| font.line_width(label));
            with_list(ctx, hwnd, |list| match &mut list.widths {
                Some((_, widths)) if font.handle == handle && result as usize <= widths.len() => widths.insert(result as usize, width),
                kept => *kept = None,
            });
            let Some(handle) = with_list(ctx, hwnd, |list| list.boxes.as_ref().map(|kept| kept.0)) else { return };
            let measured = label_box(ctx, hwnd, &font, &label.unwrap_or_default(), width);
            with_list(ctx, hwnd, |list| match &mut list.boxes {
                Some((_, boxes)) if font.handle == handle && result as usize <= boxes.len() => boxes.insert(result as usize, measured),
                kept => *kept = None,
            });
        }
        // LVM_SETITEM, LVM_SETITEMTEXT, LVM_DELETEITEM, LVM_DELETEALLITEMS,
        // LVM_SETIMAGELIST, LVM_SETVIEW, WM_SETFONT, LVM_SETITEMCOUNT,
        // LVM_SORTITEMS, LVM_SORTITEMSEX.
        // (And a change of style: LVS_NOLABELWRAP.)
        0x1006 | 0x104C | 0x102E | 0x1074 | 0x1008 | 0x1009 | 0x1003 | 0x108E | 0x0030 | 0x102F | 0x1030 | 0x1051 | 0x007D => with_list(ctx, hwnd, |list| {
            list.widths = None;
            list.boxes = None;
        }),
        _ => {}
    }
}

/// Large icons' labels (`ListView::boxes`), measured in the room the
/// spacing leaves when they are first asked for.
pub(super) fn label_boxes(ctx: &ApiContext, hwnd: u32, font: &ListFont) -> Vec<LabelBox> {
    if let Some(boxes) = with_list(ctx, hwnd, |list| list.boxes.as_ref().filter(|kept| kept.0 == font.handle && kept.1.len() == list.items.len()).map(|kept| kept.1.clone())) {
        return boxes;
    }
    let widths = icon_widths(ctx, hwnd, font);
    let labels: Vec<Vec<u16>> = with_list(ctx, hwnd, |list| list.items.labels().map(|label| label.map_or_else(Vec::new, <[u16]>::to_vec)).collect());
    let boxes: Vec<LabelBox> = labels.iter().zip(widths).map(|(label, width)| label_box(ctx, hwnd, font, label, width)).collect();
    with_list(ctx, hwnd, |list| list.boxes = Some((font.handle, boxes.clone())));
    boxes
}

/// A large icon's label `text`, `single` wide on one line, as Windows
/// measures it (#975; lv977.c, run 50496805347, the system font, lines
/// of 15): it stays on one line, its text and 4 wide, while its text is
/// no wider than the spacing less 4 (39 of 43: "item 10", 39, is one
/// line 43 wide; 56 of 60: "abcd efghi", 56, one line 60 wide), and
/// with LVS_NOLABELWRAP, whatever its width (111 for "wide label number
/// 0", 107). Wider, it breaks as DrawText's DT_WORDBREAK |
/// DT_EDITCONTROL | DT_CENTER does in that room
/// (`centered_wrapped_extent`: a word wider than the room in pieces, a
/// line broken at a blank without it) and is as wide as its widest line
/// and 4 (#1399, lv1066.c round lv1399, run 51094828104, both versions,
/// Segoe UI 9 and Tahoma 8, spacings 28 to 80: "Item 0" in 32 is "Item"
/// and 4, 28, where "Item " would fit; lv977: "wide
/// label", 53: 29 on 2 lines; "one two three four five six seven" in
/// 39: 39 on 6 lines; in 116: 102 on 2); shown on 2 lines at most but
/// for the focused item, and on one when its words do not break
/// ("averyveryverylongsinglewordlabel0", 185, 43 wide on one line of a
/// spacing of 43, on 5 when focused).
pub(super) fn label_box(ctx: &ApiContext, hwnd: u32, font: &ListFont, text: &[u16], single: i32) -> LabelBox {
    if list_style(ctx, hwnd) & LVS_NOLABELWRAP != 0 {
        return LabelBox { width: single + 4, folded: 0, lines: 0 };
    }
    let width = |piece: &[u16]| if piece.is_empty() { 0 } else { font.line_width(piece) };
    wrapped_label(&width, text, single, large_cell_of(ctx, hwnd).0 - 4)
}

/// `label_box` of a label that may wrap, `width` measuring a piece of
/// it, in `room` (the spacing less 4).
pub(super) fn wrapped_label(width: &dyn Fn(&[u16]) -> i32, text: &[u16], single: i32, room: i32) -> LabelBox {
    if single <= room {
        return LabelBox { width: single + 4, folded: 1, lines: 1 };
    }
    let (widest, lines) = crate::win32::controls::centered_wrapped_extent(width, text, room.max(1));
    LabelBox { width: widest + 4, folded: word_lines(width, text, room).len().min(2) as i32, lines }
}

/// `text` on lines of `room` pixels, broken at its blanks only (a word
/// wider than the room on a line of its own), as DrawText's
/// DT_WORDBREAK breaks it (a blank that ends the text hangs past the
/// room, never on a line of its own: #1399).
pub(super) fn word_lines(width: &dyn Fn(&[u16]) -> i32, text: &[u16], room: i32) -> Vec<Vec<u16>> {
    let space = u16::from(b' ');
    let mut lines = Vec::new();
    let mut line: Vec<u16> = Vec::new();
    let words: Vec<&[u16]> = text.split(|u| *u == space).collect();
    for (index, word) in words.iter().copied().enumerate() {
        let joined = if line.is_empty() { word.to_vec() } else { [line.as_slice(), &[space], word].concat() };
        if line.is_empty() || width(&joined) <= room {
            line = joined;
        } else if word.is_empty() && index + 1 == words.len() {
            break;
        } else {
            lines.push(core::mem::replace(&mut line, word.to_vec()));
        }
    }
    lines.push(line);
    lines
}

/// `text` on lines of `room` pixels as DrawText's DT_WORDBREAK |
/// DT_EDITCONTROL breaks it (`controls::centered_wrapped_extent`'s
/// lines): a word wider than the room in pieces of the characters that
/// fit, a blank that ends the text hanging past the room.
pub(super) fn piece_lines(width: &dyn Fn(&[u16]) -> i32, text: &[u16], room: i32) -> Vec<Vec<u16>> {
    let space = u16::from(b' ');
    let mut lines = Vec::new();
    let mut line: Vec<u16> = Vec::new();
    let words: Vec<&[u16]> = text.split(|u| *u == space).collect();
    for (index, word) in words.iter().copied().enumerate() {
        let joined = if line.is_empty() { word.to_vec() } else { [line.as_slice(), &[space], word].concat() };
        if width(&joined) <= room {
            line = joined;
            continue;
        }
        if word.is_empty() && index + 1 == words.len() {
            break;
        }
        if !line.is_empty() {
            lines.push(core::mem::take(&mut line));
        }
        let mut rest = word;
        while width(rest) > room && rest.len() > 1 {
            let fits = (1..rest.len()).take_while(|&n| width(&rest[..n]) <= room).last().unwrap_or(1);
            lines.push(rest[..fits].to_vec());
            rest = &rest[fits..];
        }
        line = rest.to_vec();
    }
    lines.push(line);
    lines
}

/// A line of large and small icons' scroll bars, across and down: half
/// the large icons' spacing, in both views (#927; Windows: 21 of 43 with
/// no image list, 29 with images of 16, 37 with 32, 45 with 48, and 30
/// by 20 after LVM_SETICONSPACING 60 x 40; runs 50468784227 and
/// 50481418143). The spacing is the one the list keeps
/// (`measure_icon_spacing`), which in version 6's small icon view is
/// not the large images': 21 there with images of 16 (#1084). A spacing
/// of 0 x 0 (the system's icon spacing the icons' 32 x 32 at
/// WM_SETTINGCHANGE) makes a line of 0, which SB_LINEDOWN does not move
/// (#1225; lv1066.c round lv1201, run 50833985995: "Vsmall G3 T" line 0).
pub(super) fn icon_line(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    note_view(ctx, hwnd);
    let cell = large_cell_of(ctx, hwnd);
    (cell.0 / 2, cell.1 / 2)
}

/// WM_VSCROLL and WM_HSCROLL (#881, #898): the bar's arrows, track and
/// thumb. A report view's vertical line is a row and its page the rows
/// that fit, its horizontal line 6 pixels and its page the client's
/// width; a list view's line is a column and its page the columns that
/// fit; the icons' line is `icon_line` and their page the client's
/// size that way. The thumb's place is the bar's (GetScrollInfo's nTrackPos),
/// not the message's high word: sent SB_THUMBTRACK with a position while
/// nobody drags the thumb, a list view stays where it is. The list moves
/// by as much as the bar's position does, from where it is.
///
/// A list view takes WM_VSCROLL as WM_HSCROLL, in both versions
/// (#2411; lv2410.c "scroll", part "list": "WM_VSCROLL SB_LINEDOWN 0"
/// leaves "top 11 ... h 0..4 page 3 pos 1"; wrap897.c had it too, "top
/// index 4" after "WM_VSCROLL code 1").
pub(super) fn scroll_list(ctx: &ApiContext, hwnd: u32, vertical: bool, code: u32) {
    let vertical = vertical && view_of(ctx, hwnd) != LVS_LIST;
    let Some((min, max, pos, page)) = ctx.shared.borrow().gui.window(hwnd).map(|w| w.scroll[vertical as usize]) else { return };
    let (line, turn) = match (view_of(ctx, hwnd), vertical) {
        (LVS_REPORT, true) => (1, visible_rows(ctx, hwnd) as i32),
        (LVS_REPORT, false) => (6, client_size(ctx, hwnd).0),
        (LVS_LIST, false) => (1, (page as i32).max(1)),
        (LVS_ICON | LVS_SMALLICON, true) => (icon_line(ctx, hwnd).1, page as i32),
        (LVS_ICON | LVS_SMALLICON, false) => (icon_line(ctx, hwnd).0, page as i32),
        _ => return,
    };
    let last = user::scroll_position(min, max, page, i32::MAX);
    let target = match code {
        0 => pos - line,
        1 => pos + line,
        2 => pos - turn,
        3 => pos + turn,
        4 | 5 => user::scroll_track_pos(ctx, hwnd, vertical as usize),
        6 => min,
        7 => last,
        _ => pos,
    };
    move_list(ctx, hwnd, vertical, target.clamp(min, last) - pos);
}

/// How LVM_SCROLL moves large or small icons down or across where the
/// list shows no bar that way (#1300; Windows, lv1066.c rounds lv1085,
/// lv1275 and lv1300, runs 50818262551, 50893481373 and 50903915099).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NoBar {
    /// Not at all: version 6 with neither bar shown (small icons, item 0
    /// put at -20,2: the origin at -20,-2 and the view from 2 under the
    /// client's top, 0,10 leaves it there), version 5 with neither bar
    /// shown or given a range (lv989.c, run 50504499585: small icons
    /// with item 3 at -30,-10 and the origin at -50,-30, 5,5 leaves it).
    /// (LVS_NOSCROLL answers FALSE before.)
    Still,
    /// Version 5, the bar hidden but given a range (`last`, its last
    /// position, and `pos`): no further than it goes (after an item put
    /// aside and LVS_AUTOARRANGE put back, SB_HORZ 0..90 page 91: 10,0
    /// does not move six large icons from 13).
    Bar { pos: i32, last: i32 },
    /// Else by the items alone (`no_bar_scroll`).
    Items,
}

/// LVM_SCROLL's pixels of large or small icons that way (`by`, down
/// where `vertical`) with no bar shown that way (#1300): `how` says by
/// what. By the items: as far as a range over the items alone (`items`,
/// the client area's coordinates; None for none) with the client area
/// its page leaves, never back the other way. On, the items' near edge
/// as far as the client's, or their far edge to the client's (version
/// 5, six large icons from 13 in a client 169 wide: 10,0 moves 10, 14,0
/// 13; eight with no images from 3: 10,0 moves 3; lv1275's 100 items
/// from 0: none); back, the near edge no further than the client's.
pub(super) fn no_bar_scroll(by: i32, items: Option<(i32, i32, i32, i32)>, client: (i32, i32), vertical: bool, how: NoBar) -> i32 {
    let (near, far, page) = match (how, items) {
        (NoBar::Still, _) | (NoBar::Items, None) => return 0,
        (NoBar::Bar { pos, last }, _) => (-pos, last - pos, 0),
        (NoBar::Items, Some(items)) if vertical => (items.1, items.3, client.1),
        (NoBar::Items, Some(items)) => (items.0, items.2, client.0),
    };
    if by > 0 {
        by.min(near.max(far - page)).max(0)
    } else {
        by.max(near.min(0)).min(0)
    }
}

/// LVM_SCROLL's rows in a report view: `pixels` in rows of `row`,
/// rounded to the nearest, a half away from 0, in both versions (#1275;
/// Windows, lv1066.c round lv1275, run 50893481373: rows of 19 go 0 for
/// 9 and 1 for 10, rows of 36 1 for 18, rows of 16 3 for 40 and -1 for
/// -8; 60 is 3 rows of 19 and 4 of 16).
pub(super) fn scroll_rows(pixels: i32, row: i32) -> i32 {
    let row = row.max(1);
    (pixels.unsigned_abs().saturating_add(row as u32 / 2) / row as u32).min(i32::MAX as u32) as i32 * pixels.signum()
}

/// LVM_SCROLL's columns in a list view: `pixels` in columns of `column`,
/// a part of one a whole one; version 5 goes back 2 pixels further
/// (#1275; Windows, lv1066.c rounds lv1275 and lv1275b, runs 50893481373
/// and 50894406558: columns of 96 go 1 for 1 to 96 and 2 for 97; back,
/// version 6 1 for -1 to -96, version 5 1 for -1 to -94 and 2 for -95,
/// from any column).
pub(super) fn scroll_columns(pixels: i32, column: i32, v6: bool) -> i32 {
    let column = column.max(1) as u32;
    let far = pixels.unsigned_abs().saturating_add(if pixels < 0 && !v6 { 2 } else { 0 });
    (far.div_ceil(column).min(i32::MAX as u32)) as i32 * pixels.signum()
}

/// The last column a list view of `columns` columns scrolls to, `page`
/// of them fitting whole in its client: the columns less the page, in
/// version 6 less at least one. Version 5's columns wider than the client
/// (a page of 0) go one past the last (#1299; Windows, lv1066.c round
/// lv1275, run 50893481373: Arial 20 with images of 16, 25 columns of
/// 256 in 196, `h 0..24/0/24`, LVM_SCROLL(100000, 0) goes to
/// LVM_GETTOPINDEX 100, item 0 at -6400; version 6's 25 columns of 208
/// to 96, LVM_GETORIGIN 4992; with a page of 2, 13 columns, both to 11).
pub(super) fn list_last_column(columns: i32, page: i32, v6: bool) -> i32 {
    (columns - if v6 { page.max(1) } else { page.max(0) }).max(0)
}

/// Move the list by `by` of its bar's units, down or across; its bars
/// follow when they are next brought up to date, which also keeps the
/// list inside its items.
pub(super) fn move_list(ctx: &ApiContext, hwnd: u32, vertical: bool, by: i32) {
    hold_while_scrolled(ctx, hwnd);
    let view = view_of(ctx, hwnd);
    with_list(ctx, hwnd, |list| {
        match (view, vertical) {
            (LVS_REPORT, true) => {
                list.top = (list.top as i64 + i64::from(by)).max(0) as usize;
                list.synced.0 = list.top.min(i32::MAX as usize) as i32;
            }
            (LVS_REPORT, false) => {
                list.left = list.left.saturating_add(by).max(0);
                list.synced.1 = list.left;
            }
            (LVS_LIST, false) => {
                list.scrolled = list.scrolled.saturating_add(by).max(0);
                list.synced.1 = list.scrolled;
            }
            // (Not kept inside the items: `sync_list_scroll`.)
            (LVS_ICON | LVS_SMALLICON, true) => {
                list.scrolled = list.scrolled.saturating_add(by);
                list.synced.0 = list.scrolled;
            }
            (LVS_ICON | LVS_SMALLICON, false) => {
                list.scrolled_across = list.scrolled_across.saturating_add(by);
                list.synced.1 = list.scrolled_across;
            }
            _ => return,
        }
        let asked = if vertical { &mut list.asked.0 } else { &mut list.asked.1 };
        *asked = asked.saturating_add(by);
    });
    invalidate_control(ctx, hwnd);
}
