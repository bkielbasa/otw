//! A list view's selection in ranges, and how its keys move (#764, #765).
//!
//! A virtual list view (LVS_OWNERDATA) may have a hundred million rows,
//! and a program selects all of them with one LVM_SETITEMSTATE(-1): the
//! list keeps which rows are selected as ranges (Wine's `selectionRanges`),
//! never a state for each row. `Ranges` is that set: sorted, disjoint,
//! half-open ranges, merged where they touch.
//!
//! The keys move the focus through the view's layout, as Wine's
//! LISTVIEW_GetNextItem and LISTVIEW_KeyDown (Windows' too): in the report
//! view and the list view Up and Down step an item; in the icon views
//! (LVS_ICON, LVS_SMALLICON, items left to right, then down) Up and Down
//! go a row of the grid and Left and Right an item within its row; in the
//! list view (items down, then right) Left and Right go a column. PgUp
//! and PgDn go a page: in the report view to the top or the bottom row
//! shown (and a page on from there), elsewhere a screenful of the grid.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

/// Disjoint half-open ranges of rows, merged where they touch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ranges {
    /// start -> end (past the last).
    ranges: BTreeMap<usize, usize>,
}

impl Ranges {
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn clear(&mut self) {
        self.ranges.clear();
    }

    /// Whether row `index` is in one.
    pub fn contains(&self, index: usize) -> bool {
        self.ranges.range(..=index).next_back().is_some_and(|(_, &end)| index < end)
    }

    /// How many rows they hold.
    pub fn count(&self) -> usize {
        self.ranges.iter().map(|(start, end)| end - start).sum()
    }

    /// The first row from `start` on in one.
    pub fn next_from(&self, start: usize) -> Option<usize> {
        if self.contains(start) {
            return Some(start);
        }
        self.ranges.range(start..).next().map(|(&s, _)| s)
    }

    /// The ranges, in order.
    pub fn iter(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.ranges.iter().map(|(&s, &e)| (s, e))
    }

    /// Add rows `start..end`.
    pub fn add(&mut self, start: usize, end: usize) {
        if start >= end {
            return;
        }
        let (mut start, mut end) = (start, end);
        // The ranges it touches or overlaps merge into it.
        let touched: Vec<(usize, usize)> = self.ranges.range(..=end).filter(|(_, &e)| e >= start).map(|(&s, &e)| (s, e)).collect();
        for (s, e) in touched {
            self.ranges.remove(&s);
            start = start.min(s);
            end = end.max(e);
        }
        self.ranges.insert(start, end);
    }

    /// Take rows `start..end` out.
    pub fn remove(&mut self, start: usize, end: usize) {
        if start >= end {
            return;
        }
        let overlapping: Vec<(usize, usize)> = self.ranges.range(..end).filter(|(_, &e)| e > start).map(|(&s, &e)| (s, e)).collect();
        for (s, e) in overlapping {
            self.ranges.remove(&s);
            if s < start {
                self.ranges.insert(s, start);
            }
            if e > end {
                self.ranges.insert(end, e);
            }
        }
    }

    /// Row `index` deleted: the rows after it move up one.
    pub fn delete_row(&mut self, index: usize) {
        self.remove(index, index + 1);
        let after: Vec<(usize, usize)> = self.ranges.range(index..).map(|(&s, &e)| (s, e)).collect();
        for (s, _) in &after {
            self.ranges.remove(s);
        }
        for (s, e) in after {
            self.add(s - 1, e - 1);
        }
    }

    /// Only the rows below `count` kept.
    pub fn truncate(&mut self, count: usize) {
        self.remove(count, usize::MAX);
    }
}

/// A list view's views (LVS_TYPEMASK).
pub const LVS_ICON: u32 = 0;
pub const LVS_REPORT: u32 = 1;
pub const LVS_SMALLICON: u32 = 2;
pub const LVS_LIST: u32 = 3;

/// The keys that move.
pub const VK_PRIOR: u32 = 0x21;
pub const VK_NEXT: u32 = 0x22;
pub const VK_END: u32 = 0x23;
pub const VK_HOME: u32 = 0x24;
pub const VK_LEFT: u32 = 0x25;
pub const VK_UP: u32 = 0x26;
pub const VK_RIGHT: u32 = 0x27;
pub const VK_DOWN: u32 = 0x28;

/// The key a mirrored (WS_EX_LAYOUTRTL) list view takes `vk` for: its
/// items run from its right, so Left goes on to the next column and
/// Right back, each to the item on that side of the screen.
///
/// Windows Server 2022 and 2025 (the MIRROR guest's run 50470740686,
/// #845), an LVS_LIST view of six items in six columns, item 0 focused:
/// Right, Left, Left focus 1, 0, 0; in a WS_EX_LAYOUTRTL window 0, 1, 2.
pub fn turned(vk: u32, mirrored: bool) -> u32 {
    match vk {
        VK_LEFT if mirrored => VK_RIGHT,
        VK_RIGHT if mirrored => VK_LEFT,
        other => other,
    }
}

/// LVM_GETNEXTITEM's directions.
pub const LVNI_ABOVE: u32 = 0x100;
pub const LVNI_BELOW: u32 = 0x200;
pub const LVNI_TOLEFT: u32 = 0x400;
pub const LVNI_TORIGHT: u32 = 0x800;

/// How a view lays its `count` items out: `per_row` of them across the
/// grid of an icon view, `per_column` down a list view's column (and the
/// report view's rows shown), `top` the report view's first row shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub view: u32,
    pub count: usize,
    pub per_row: usize,
    pub per_column: usize,
    pub top: usize,
}

impl Grid {
    /// The item next to `from` the way of LVM_GETNEXTITEM's `direction`
    /// (LVNI_ABOVE, ..., as Wine's LISTVIEW_GetNextItem with the grid
    /// arranged); None past the edge, or for a direction the view has
    /// none of (left and right in the report view). From no item (None)
    /// Below and Right start at the first.
    pub fn next(&self, from: Option<usize>, direction: u32) -> Option<usize> {
        let (per_row, per_column) = (self.per_row.max(1), self.per_column.max(1));
        let Some(from) = from else {
            return (direction & (LVNI_BELOW | LVNI_TORIGHT) != 0 && self.count > 0 && (direction & LVNI_TORIGHT == 0 || self.view != LVS_REPORT)).then_some(0);
        };
        let icons = self.view == LVS_ICON || self.view == LVS_SMALLICON;
        let to = match direction {
            LVNI_ABOVE if icons => from.checked_sub(per_row),
            LVNI_ABOVE => from.checked_sub(1),
            LVNI_BELOW if icons => Some(from + per_row),
            LVNI_BELOW => Some(from + 1),
            LVNI_TOLEFT if icons => (from % per_row > 0).then(|| from - 1),
            LVNI_TOLEFT if self.view == LVS_LIST => from.checked_sub(per_column),
            LVNI_TORIGHT if icons => (from % per_row < per_row - 1).then_some(from + 1),
            LVNI_TORIGHT if self.view == LVS_LIST => Some(from + per_column),
            _ => None,
        };
        to.filter(|&to| to < self.count)
    }

    /// Where key `vk` moves the focus from `focused` (None: no item has
    /// it), as Wine's LISTVIEW_KeyDown; None: nowhere (no such key, no
    /// item that way).
    pub fn key(&self, vk: u32, focused: Option<usize>) -> Option<usize> {
        if self.count == 0 {
            return None;
        }
        let last = self.count - 1;
        let page = self.per_column.max(1);
        match vk {
            VK_HOME => Some(0),
            VK_END => Some(last),
            // Up with no item focused: the first, as OTW's list did.
            VK_UP => focused.map_or(Some(0), |f| self.next(Some(f), LVNI_ABOVE)),
            VK_DOWN => self.next(focused, LVNI_BELOW),
            VK_LEFT => self.next(focused, LVNI_TOLEFT),
            VK_RIGHT => self.next(focused, LVNI_TORIGHT),
            VK_PRIOR => {
                let to = if self.view == LVS_REPORT {
                    let top = self.top as isize;
                    if focused == Some(self.top) { top - page as isize + 1 } else { top }
                } else {
                    focused.map_or(-1, |f| f as isize) - (page * self.per_row.max(1)) as isize
                };
                Some(to.max(0) as usize)
            }
            VK_NEXT => {
                let to = if self.view == LVS_REPORT {
                    let bottom = self.top + page - 1;
                    if focused == Some(bottom) { bottom + page - 1 } else { bottom }
                } else {
                    focused.map_or(0, |f| f) + page * self.per_row.max(1)
                };
                Some(to.min(last))
            }
            _ => None,
        }
    }
}

/// The item of an icon view (large or small icons; `places` the items'
/// points) an arrow key `vk` moves the focus to from item `from`: the
/// nearest one that way, of those no further to the side than they are
/// ahead; of two as near, the earlier. None: no item that way.
///
/// Windows (#2326; lv2325.c "keys", both versions, the same): the items'
/// places decide, not their indexes. Five small icons at 0,0 112,0 0,17
/// 0,34 112,34: Down from item 1 is item 4 and Right from item 2 item 1;
/// eight at 0,0 112,0 224,0 0,17 112,17 224,17 0,34 112,34: Right from
/// item 7 is item 5 (112 ahead, 17 aside) while Down from item 5 stays
/// (item 7 is 17 ahead and 112 aside). Large icons at 21,2 150,20 250,2
/// 80,90 200,100 30,150: Left from item 1 is item 3, exactly as far
/// aside as ahead (70 and 70, 99 away) and nearer than item 0 (130).
pub fn nearest_towards(places: &[(i32, i32)], from: usize, vk: u32) -> Option<usize> {
    let &(x, y) = places.get(from)?;
    let mut best: Option<(i64, usize)> = None;
    for (index, &(px, py)) in places.iter().enumerate() {
        let (dx, dy) = ((px - x) as i64, (py - y) as i64);
        let (ahead, aside) = match vk {
            VK_LEFT => (-dx, dy),
            VK_RIGHT => (dx, dy),
            VK_UP => (-dy, dx),
            VK_DOWN => (dy, dx),
            _ => return None,
        };
        if index == from || ahead <= 0 || aside.abs() > ahead {
            continue;
        }
        let away = dx * dx + dy * dy;
        if best.is_none_or(|(least, _)| away < least) {
            best = Some((away, index));
        }
    }
    best.map(|(_, index)| index)
}

/// The item of an icon view Page Up or Page Down (`vk`) moves the focus
/// to from item `from`: the one nearest the point `page` above or under
/// it (`from` itself counts), `page` the whole rows the client area
/// holds.
///
/// Windows (#2326; lv2325.c "keys"). Version 5, of two as near the
/// later: 40 small icons two to a row of 17 in a client area 196 high
/// (11 rows, 187): Page Down from item 0 at 0,0 is item 21 at 0,187 and
/// from item 18 at 112,153 item 38 at 112,323 (nothing is at 112,340);
/// Page Up from item 24 at 112,204 is item 4 at 112,34 (nothing is at
/// 112,17; item 1 at 112,0 is as near). Six small icons at 0,0 130,5
/// 260,0 60,30 200,40 10,70: Page Down from item 1 is item 4, from item
/// 4 itself. Version 6 (`themed`) goes to the first item where the
/// point is above them all and to the last where it is under them all
/// (the same six: 0 and 5 from every item), else to the nearest, of two
/// as near the earlier (40 small icons in rows of 19, a page of 190:
/// Page Up from item 22 at 112,209 is item 1 at 112,0, from item 18 at
/// 112,171 item 0).
pub fn page_towards(places: &[(i32, i32)], from: usize, vk: u32, page: i32, themed: bool) -> Option<usize> {
    let &(x, y) = places.get(from)?;
    let y = match vk {
        VK_PRIOR => y - page,
        VK_NEXT => y + page,
        _ => return None,
    };
    if themed {
        if places.iter().all(|place| y < place.1) {
            return Some(0);
        }
        if places.iter().all(|place| y > place.1) {
            return Some(places.len() - 1);
        }
    }
    let mut best: Option<(i64, usize)> = None;
    for (index, &(px, py)) in places.iter().enumerate() {
        let (dx, dy) = ((px - x) as i64, (py - y) as i64);
        let away = dx * dx + dy * dy;
        if best.is_none_or(|(least, _)| away < least || (!themed && away == least)) {
            best = Some((away, index));
        }
    }
    best.map(|(_, index)| index)
}

/// The item of an icon view (large or small icons; `places` the items'
/// points) Home or End (`vk`) moves the focus to, wherever it is: Home
/// the highest item, End the lowest; of those in one row the leftmost
/// for Home and the rightmost for End, where a row is the items less
/// than `row` apart down. None: no items, or another key.
///
/// Windows (#2410; lv2410.c "ends" and "nearest", both versions, the
/// same from every item, and LVM_FINDITEM's LVFI_NEARESTXY the same
/// from every point): `row` is the large icons' images' height and a
/// small icon's row. So large icons with no image list have no rows,
/// and End goes to the first item of the last row (45 items six to a
/// row, the last row at 21,303 64,303 107,303: item 42; 38 items: item
/// 36), where images of 32 make it the last (21,1052 96,1052 171,1052:
/// item 44) as small icons do (0,266 96,266 192,266: item 44). Six
/// items at 250,150 150,20 21,2 80,90 200,100 30,140: End goes to item
/// 0, 10 lower than item 5 and right of it, and Home to item 2; at 21,2
/// 150,20 250,2 80,90 200,100 30,150 End goes to item 5 and Home to
/// item 0.
pub fn end_towards(places: &[(i32, i32)], vk: u32, row: i32) -> Option<usize> {
    let down = match vk {
        VK_HOME => false,
        VK_END => true,
        _ => return None,
    };
    let mut best: Option<usize> = None;
    for (index, &(x, y)) in places.iter().enumerate() {
        let Some(at) = best else {
            best = Some(index);
            continue;
        };
        let (bx, by) = places[at];
        // (How far past the best so far, down for End and up for Home.)
        let (ahead, aside) = if down { (y - by, x - bx) } else { (by - y, bx - x) };
        if ahead >= row.max(1) || (ahead.abs() < row && aside > 0) {
            best = Some(index);
        }
    }
    best
}

/// The columns a list view's Page Up and Page Down go: those its
/// client area `width` wide shows of columns `column` wide, the one
/// its right edge cuts counted when a third of it shows; one at least.
///
/// Windows (#2410; lv2410.c "list pages", both versions, client areas
/// 116 to 512 wide in steps of 12): columns of 96 go one column in 116,
/// two from 128, three from 224, four from 320, five from 416; columns
/// of 112 two from 152, three from 272, four from 380, five from 488;
/// columns of 150 two from 200, three from 356, four from 500; columns
/// of 64 three from 152, four from 224, five from 284. (lv2325.c's two
/// of 160 in 316 and three in 396, and lv2398.c's three of 96 in 316.)
pub fn list_page_columns(width: i32, column: i32) -> usize {
    let column = i64::from(column.max(1));
    ((3 * i64::from(width.max(0)) + 2 * column) / (3 * column)).max(1) as usize
}

/// The item of a list view (LVS_LIST: `count` items, `per_column` down
/// a column, `columns` of them a page, `list_page_columns`) Page Up or
/// Page Down moves the focus to from item
/// `from`: as many columns to the left, no further than the first; as
/// many to the right, or as many fewer as it takes to find an item.
///
/// Windows (#2326; lv2325.c "keys", both versions): 45 items ten to a
/// column of 160 in a client area 316 wide: Page Down from item 0 is
/// item 20, from item 25 item 35 (there is no item 45) and from item 35
/// itself; Page Up from item 20 and from item 10 item 0. 70 items in
/// 396: from item 0 item 30, from item 40 item 60; Page Up from item 40
/// item 10. Eight items in one column: every item stays.
pub fn list_page(count: usize, per_column: usize, columns: usize, from: usize, vk: u32) -> usize {
    let (per_column, mut columns) = (per_column.max(1), columns.max(1));
    if vk == VK_PRIOR {
        return from - (from / per_column).min(columns) * per_column;
    }
    while columns > 0 && from + columns * per_column >= count {
        columns -= 1;
    }
    from + columns * per_column
}

/// The items of an icon view's grid (`per_row` across, `count` items) in
/// the rectangle whose corners are items `a` and `b`: Shift's selection
/// in the icon views, as Wine's LISTVIEW_SetGroupSelection (the items
/// whose place is in the two items' cells' union). Half-open runs, in
/// order, those that touch merged.
pub fn rectangle_runs(per_row: usize, count: usize, a: usize, b: usize) -> Vec<(usize, usize)> {
    let per_row = per_row.max(1);
    let (columns, rows) = ((a % per_row).min(b % per_row)..=(a % per_row).max(b % per_row), (a / per_row).min(b / per_row)..=(a / per_row).max(b / per_row));
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for row in rows {
        let start = row * per_row + columns.start();
        let end = (row * per_row + columns.end() + 1).min(count);
        if start >= end {
            continue;
        }
        match runs.last_mut() {
            Some(last) if last.1 == start => last.1 = end,
            _ => runs.push((start, end)),
        }
    }
    runs
}

/// A marquee's frame from its corner `origin` to `to` (content
/// coordinates: the report view's counted from its first row's top, not
/// the first shown): left, top, right, bottom.
pub fn frame(origin: (i32, i32), to: (i32, i32)) -> (i32, i32, i32, i32) {
    (origin.0.min(to.0), origin.1.min(to.1), origin.0.max(to.0), origin.1.max(to.1))
}

/// The report view's rows a marquee's `frame` touches, as Wine's
/// iterator_frameditems_absolute: rows `row_height` high from 0 down, the
/// columns `width` wide in all; none right of them.
pub fn report_rows_in(frame: (i32, i32, i32, i32), row_height: i32, count: usize, width: i32) -> core::ops::Range<usize> {
    let (left, top, _, bottom) = frame;
    let row_height = row_height.max(1);
    if count == 0 || left >= width || top >= row_height * count as i32 {
        return 0..0;
    }
    let lower = (top / row_height).max(0) as usize;
    let upper = (((bottom - 1) / row_height).max(-1) + 1).clamp(0, count as i32) as usize;
    lower..upper.max(lower)
}

/// What of a report row's LVIR_SELECTBOUNDS from `left` to `right` (its
/// image and label's text) a marquee's frame must reach without full
/// rows: the middle half, a quarter of the width off each side (#1541;
/// lv1066.c round lv1541c, both versions).
pub fn marquee_middle(left: i32, right: i32) -> (i32, i32) {
    let quarter = (right - left) / 4;
    (left + quarter, right - quarter)
}

/// Whether a cell `cell` (left, top, right, bottom) and a marquee's
/// `frame` overlap (IntersectRect: by a pixel at least).
pub fn overlaps(cell: (i32, i32, i32, i32), frame: (i32, i32, i32, i32)) -> bool {
    cell.0.max(frame.0) < cell.2.min(frame.2) && cell.1.max(frame.1) < cell.3.min(frame.3)
}

/// A marquee's selection once its frame moved, as Windows' list (#1541;
/// lv1066.c round lv1541, both versions): first those it came to (in
/// `new`, not in `old`), each selected (asked even when it is: "2 2/2"),
/// or toggled with Ctrl; then those it left, deselected, or toggled back
/// with Ctrl (only those that change). Each item, with whether it is to
/// be selected, given whether it is now (`selected`).
pub fn marquee_changes(old: &[usize], new: &[usize], ctrl: bool, selected: impl Fn(usize) -> bool) -> Vec<(usize, bool)> {
    let came = new.iter().filter(|i| !old.contains(i)).map(|&i| (i, !(ctrl && selected(i))));
    let left = old.iter().filter(|i| !new.contains(i)).map(|&i| (i, ctrl && !selected(i))).filter(|&(i, select)| select != selected(i));
    came.chain(left).collect()
}

/// The report view's first row shown once a marquee held at `y` past
/// its rows (`area` the rows' top and bottom on the client) scrolled on a
/// tick: a row each way for every row's height it is out, at least one;
/// never past the rows.
pub fn marquee_scroll(top: usize, shown: usize, count: usize, y: i32, area: (i32, i32), row_height: i32) -> usize {
    let row_height = row_height.max(1);
    let last_top = count.saturating_sub(shown);
    if y <= area.0 {
        top.saturating_sub((1 + (area.0 - y) / row_height) as usize)
    } else if y >= area.1 {
        (top + (1 + (y - area.1) / row_height) as usize).min(last_top.max(top))
    } else {
        top
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(ranges: &Ranges) -> Vec<(usize, usize)> {
        ranges.iter().collect()
    }

    /// #765: ranges merge where they touch, split where rows are taken
    /// out, and follow deleted rows; a hundred million rows are one range.
    #[test]
    fn ranges_merge_split_and_follow_deleted_rows() {
        let mut r = Ranges::default();
        r.add(5, 8);
        r.add(10, 12);
        assert_eq!(of(&r), [(5, 8), (10, 12)]);
        r.add(8, 10);
        assert_eq!(of(&r), [(5, 12)], "touching: one");
        r.add(0, 1);
        r.add(3, 6);
        assert_eq!(of(&r), [(0, 1), (3, 12)]);
        assert_eq!(r.count(), 10);
        assert!(r.contains(0) && !r.contains(1) && r.contains(3) && r.contains(11) && !r.contains(12));
        assert_eq!((r.next_from(1), r.next_from(4), r.next_from(12)), (Some(3), Some(4), None));
        r.remove(6, 9);
        assert_eq!(of(&r), [(0, 1), (3, 6), (9, 12)], "split");
        r.delete_row(4);
        assert_eq!(of(&r), [(0, 1), (3, 5), (8, 11)], "the rows after move up");
        r.delete_row(1);
        assert_eq!(of(&r), [(0, 1), (2, 4), (7, 10)]);
        r.delete_row(1);
        assert_eq!(of(&r), [(0, 3), (6, 9)], "rows that come together merge");
        r.truncate(7);
        assert_eq!(of(&r), [(0, 3), (6, 7)]);
        r.clear();
        r.add(0, 100_000_000);
        assert_eq!((r.count(), of(&r).len()), (100_000_000, 1));
        r.remove(99_999_999, 100_000_000);
        r.delete_row(0);
        assert_eq!(of(&r), [(0, 99_999_998)]);
        r.add(3, 3);
        r.remove(5, 5);
        assert_eq!(of(&r), [(0, 99_999_998)], "empty ranges change nothing");
    }

    /// #764: the arrows in each view: the icon views go a row of the grid
    /// up and down and an item within the row left and right; the list
    /// view an item up and down and a column left and right; the report
    /// view only up and down.
    #[test]
    fn the_arrows_follow_the_view() {
        let icons = Grid { view: LVS_ICON, count: 10, per_row: 4, per_column: 2, top: 0 };
        assert_eq!(icons.key(VK_DOWN, Some(1)), Some(5));
        assert_eq!(icons.key(VK_DOWN, Some(6)), None, "no item below");
        assert_eq!(icons.key(VK_UP, Some(5)), Some(1));
        assert_eq!(icons.key(VK_UP, Some(2)), None);
        assert_eq!(icons.key(VK_RIGHT, Some(2)), Some(3));
        assert_eq!(icons.key(VK_RIGHT, Some(3)), None, "the row ends");
        assert_eq!(icons.key(VK_RIGHT, Some(9)), None, "the items end");
        assert_eq!(icons.key(VK_LEFT, Some(4)), None, "the row starts");
        assert_eq!(icons.key(VK_LEFT, Some(5)), Some(4));
        assert_eq!(Grid { view: LVS_SMALLICON, ..icons }.key(VK_DOWN, Some(0)), Some(4));
        let list = Grid { view: LVS_LIST, count: 10, per_row: 1, per_column: 3, top: 0 };
        assert_eq!(list.key(VK_RIGHT, Some(1)), Some(4));
        assert_eq!(list.key(VK_RIGHT, Some(7)), None);
        assert_eq!(list.key(VK_LEFT, Some(4)), Some(1));
        assert_eq!(list.key(VK_LEFT, Some(2)), None);
        assert_eq!(list.key(VK_DOWN, Some(2)), Some(3), "down the column on to the next");
        let report = Grid { view: LVS_REPORT, count: 10, per_row: 1, per_column: 4, top: 0 };
        assert_eq!((report.key(VK_LEFT, Some(3)), report.key(VK_RIGHT, Some(3))), (None, None));
        assert_eq!((report.key(VK_DOWN, Some(3)), report.key(VK_UP, Some(3))), (Some(4), Some(2)));
        assert_eq!((report.key(VK_DOWN, None), report.key(VK_UP, None)), (Some(0), Some(0)));
        assert_eq!((report.key(VK_HOME, Some(5)), report.key(VK_END, Some(5))), (Some(0), Some(9)));
        assert_eq!(report.key(0x41, Some(5)), None);
        // #845: a mirrored list's Left and Right (Windows: six columns
        // of one item, from item 0 Right, Left, Left).
        let columns = Grid { view: LVS_LIST, count: 6, per_row: 1, per_column: 1, top: 0 };
        let walk = |mirrored: bool| {
            let mut at = Some(0);
            [VK_RIGHT, VK_LEFT, VK_LEFT].map(|vk| {
                at = columns.key(turned(vk, mirrored), at).or(at);
                at.unwrap()
            })
        };
        assert_eq!(walk(false), [1, 0, 0]);
        assert_eq!(walk(true), [0, 1, 2]);
        assert_eq!((turned(VK_UP, true), turned(VK_HOME, true), turned(VK_LEFT, false)), (VK_UP, VK_HOME, VK_LEFT));
        assert_eq!(Grid { count: 0, ..report }.key(VK_DOWN, None), None);
        // LVM_GETNEXTITEM's directions from no item.
        assert_eq!((icons.next(None, LVNI_TORIGHT), report.next(None, LVNI_TORIGHT), icons.next(None, LVNI_ABOVE)), (Some(0), None, None));
    }

    /// #764: PgUp and PgDn: in the report view to the top (bottom) row
    /// shown, and from there a page on; in the other views a screenful of
    /// the grid; never past the items.
    #[test]
    fn page_keys_go_a_page() {
        let report = Grid { view: LVS_REPORT, count: 100, per_row: 1, per_column: 10, top: 20 };
        assert_eq!(report.key(VK_NEXT, Some(22)), Some(29), "the bottom row shown");
        assert_eq!(report.key(VK_NEXT, Some(29)), Some(38), "then a page on");
        assert_eq!(report.key(VK_PRIOR, Some(25)), Some(20), "the top row shown");
        assert_eq!(report.key(VK_PRIOR, Some(20)), Some(11), "then a page back");
        assert_eq!(Grid { top: 0, ..report }.key(VK_PRIOR, Some(0)), Some(0));
        assert_eq!(Grid { top: 95, ..report }.key(VK_NEXT, Some(95)), Some(99));
        let icons = Grid { view: LVS_ICON, count: 50, per_row: 4, per_column: 3, top: 0 };
        assert_eq!(icons.key(VK_NEXT, Some(1)), Some(13));
        assert_eq!(icons.key(VK_NEXT, Some(45)), Some(49));
        assert_eq!(icons.key(VK_PRIOR, Some(13)), Some(1));
        assert_eq!(icons.key(VK_PRIOR, Some(5)), Some(0));
    }

    /// #764: Shift in the icon views selects the rectangle of the grid
    /// between the mark and the item, as Wine's SetGroupSelection.
    #[test]
    fn shift_in_the_icon_views_selects_a_rectangle() {
        // 4 across: 0 1 2 3 / 4 5 6 7 / 8 9
        assert_eq!(rectangle_runs(4, 10, 1, 6), [(1, 3), (5, 7)]);
        assert_eq!(rectangle_runs(4, 10, 6, 1), [(1, 3), (5, 7)], "either way");
        assert_eq!(rectangle_runs(4, 10, 3, 8), [(0, 10)], "whole rows run on, the last cut at the items' end");
        assert_eq!(rectangle_runs(4, 10, 2, 10), [(2, 3), (6, 7)], "no item there");
        assert_eq!(rectangle_runs(4, 10, 5, 5), [(5, 6)]);
    }

    /// #764: the marquee's frame, the report view's rows it touches (as
    /// Wine's iterator_frameditems_absolute) and the icons it overlaps;
    /// what changes as it moves, with and without Ctrl; how far it
    /// scrolls held past the rows.
    #[test]
    fn a_marquee_selects_what_it_touches() {
        assert_eq!(frame((50, 40), (10, 70)), (10, 40, 50, 70));
        assert_eq!(report_rows_in((10, 5, 50, 40), 16, 10, 100), 0..3);
        assert_eq!(report_rows_in((10, 16, 50, 32), 16, 10, 100), 1..2, "to a row's top is not into it");
        assert_eq!(report_rows_in((10, 5, 50, 5), 16, 10, 100), 0..1, "no height: the row it is in");
        assert_eq!(report_rows_in((10, 5, 50, 400), 16, 10, 100), 0..10, "not past the rows");
        assert_eq!(report_rows_in((100, 5, 150, 40), 16, 10, 100), 0..0, "right of the columns");
        assert_eq!(report_rows_in((10, 160, 50, 200), 16, 10, 100), 0..0, "under the rows");
        assert!(overlaps((0, 0, 10, 10), (9, 9, 20, 20)));
        assert!(!overlaps((0, 0, 10, 10), (10, 0, 20, 20)), "touching is not overlapping");
        let selected = [2usize, 7];
        let is = |i: usize| selected.contains(&i);
        // (#1541: one selected already is asked again, "2 2/2".)
        assert_eq!(marquee_changes(&[], &[1, 2, 3], false, is), [(1, true), (2, true), (3, true)], "selected: asked again");
        assert_eq!(marquee_changes(&[], &[1, 2, 3], true, is), [(1, true), (2, false), (3, true)], "Ctrl toggles");
        assert_eq!(marquee_changes(&[1, 2, 3], &[2, 3], false, |i| i <= 3), [(1, false)], "left behind: back");
        assert_eq!(marquee_changes(&[7], &[], true, |_| false), [(7, true)], "toggled back with Ctrl");
        // (#1541: those it came to first, then those it left: lv1541 "s B"
        // "4 2/0", "5 2/0", "6 0/2".)
        assert_eq!(marquee_changes(&[6, 7], &[4, 5, 7], false, |i| i >= 6), [(4, true), (5, true), (6, false)]);
        // Held above the rows (their area 20..180, 16 high), below them.
        assert_eq!(marquee_scroll(10, 10, 100, 20, (20, 180), 16), 9);
        assert_eq!(marquee_scroll(10, 10, 100, -20, (20, 180), 16), 7);
        assert_eq!(marquee_scroll(1, 10, 100, -100, (20, 180), 16), 0);
        assert_eq!(marquee_scroll(10, 10, 100, 185, (20, 180), 16), 11);
        assert_eq!(marquee_scroll(89, 10, 100, 300, (20, 180), 16), 90, "the last page");
        assert_eq!(marquee_scroll(10, 10, 100, 100, (20, 180), 16), 10, "inside: none");
    }
}
