//! The rows of a TCS_MULTILINE tab control (#2238), as Windows lays them
//! out (`scripts/windows-oracle/tab2222.c`, its "grown ..." sections, run
//! 51851142525, Windows Server 2022 and 2025, x86 and x64, comctl32
//! versions 5 and 6, all four alike; kept as
//! `testdata/tab2222-windows.txt`):
//!
//! * the tabs wrap as they come: one that would end at or past the
//!   client area's right less 2 starts the next row;
//! * with more than one row, and neither TCS_RAGGEDRIGHT nor
//!   TCS_FIXEDWIDTH, the rows are evened out: as many passes as there
//!   are rows, each from the last row upwards and pass N over N rows at
//!   most. The last row takes the last tab of the row above when that
//!   leaves 2 of the room free and the row above is wider than it by
//!   more than an eighth of the client area's width; each row above
//!   then takes one from the row above it, whatever their widths, when
//!   it leaves 2 free. The first row that takes none ends it all (#2353;
//!   `scripts/windows-oracle/tab2353.c`, "row fit", run 51931498941: of
//!   2,810 layouts, sixty sets of labels in widths 200 to 470, all are
//!   this rule's; kept as `testdata/tab2353-windows.txt`);
//! * each row is then stretched to the room, its spare pixels shared
//!   among its tabs, the odd ones to the first;
//! * the row of the selected tab is the one next to the display area,
//!   the others as they were (`steps`, #2304; buttons stay put).
//! * what a stretched tab shows lies in the middle of the tab as it was
//!   before the odd pixels were shared out (`odd`, #2353: "stretched",
//!   a tab 2..114 that got one, its image at 22 and not 23).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// A row: its tabs, first to last, and which of them the evening out
/// brought down from the row above.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Row {
    pub(super) tabs: Vec<usize>,
    pub(super) taken: Vec<bool>,
}

/// How a control's rows are made.
#[derive(Clone, Copy, Debug)]
pub(super) struct Shape {
    /// Where a row starts and the x no tab may reach.
    pub(super) start: i32,
    pub(super) limit: i32,
    /// The space between two tabs (TCS_BUTTONS).
    pub(super) gap: i32,
    /// Rows evened out and stretched (not TCS_RAGGEDRIGHT, not
    /// TCS_FIXEDWIDTH).
    pub(super) justify: bool,
}

impl Row {
    /// The row's width: its tabs and the gaps between them. A tab taken
    /// from the row above has no gap after it (Windows' buttons:
    /// "0,27,104,51 104,27,298,51" for a row whose first was taken).
    fn width(&self, widths: &[i32], gap: i32) -> i32 {
        let tabs: i32 = self.tabs.iter().map(|&i| widths[i]).sum();
        tabs + self.gaps(gap).iter().sum::<i32>()
    }

    /// The gap after each tab but the last.
    fn gaps(&self, gap: i32) -> Vec<i32> {
        (0..self.tabs.len().saturating_sub(1)).map(|k| if self.taken[k] { 0 } else { gap }).collect()
    }
}

/// The tabs wrapped as they come.
fn wrapped(widths: &[i32], shape: &Shape) -> Vec<Row> {
    let mut rows = vec![Row::default()];
    let mut x = shape.start;
    for (index, &width) in widths.iter().enumerate() {
        let row = rows.last_mut().unwrap();
        if !row.tabs.is_empty() && x + width >= shape.limit {
            rows.push(Row::default());
            x = shape.start;
        }
        let row = rows.last_mut().unwrap();
        row.tabs.push(index);
        row.taken.push(false);
        x += width + shape.gap;
    }
    rows
}

/// The rows evened out (see the module).
fn evened(mut rows: Vec<Row>, widths: &[i32], shape: &Shape) -> Vec<Row> {
    let room = shape.limit - shape.start;
    let count = rows.len();
    'passes: for pass in 1..=count {
        for (above_last, low) in (1..count).rev().take(pass).enumerate() {
            let (upper, lower) = (&rows[low - 1], &rows[low]);
            let Some(&candidate) = upper.tabs.last() else { break 'passes };
            let (above, below) = (upper.width(widths, shape.gap), lower.width(widths, shape.gap));
            let fits = below + widths[candidate] <= room - 2;
            if upper.tabs.len() < 2 || !fits || (above_last == 0 && (above - below) * 8 <= shape.limit + 2) {
                break 'passes;
            }
            let upper = &mut rows[low - 1];
            upper.tabs.pop();
            upper.taken.pop();
            let lower = &mut rows[low];
            lower.tabs.insert(0, candidate);
            lower.taken.insert(0, true);
        }
    }
    rows
}

/// The rows of tabs `widths` wide, and each tab's left and right edge.
pub(super) fn laid(widths: &[i32], shape: &Shape) -> (Vec<Row>, Vec<(i32, i32)>) {
    if widths.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut rows = wrapped(widths, shape);
    let justify = shape.justify && rows.len() > 1;
    if justify {
        rows = evened(rows, widths, shape);
    }
    let room = shape.limit - shape.start;
    let mut edges = vec![(0, 0); widths.len()];
    for row in &rows {
        let count = row.tabs.len() as i32;
        let spare = if justify { (room - row.width(widths, shape.gap)).max(0) } else { 0 };
        let (each, odd) = (spare / count, spare % count);
        let gaps = row.gaps(shape.gap);
        let mut x = shape.start;
        for (k, &index) in row.tabs.iter().enumerate() {
            let width = widths[index] + each + i32::from((k as i32) < odd);
            edges[index] = (x, x + width);
            x += width + gaps.get(k).copied().unwrap_or(0);
        }
    }
    (rows, edges)
}

/// Which tabs got one of their row's odd pixels as it was stretched.
pub(super) fn odd(widths: &[i32], shape: &Shape) -> Vec<bool> {
    let rows = laid(widths, shape).0;
    let mut odd = vec![false; widths.len()];
    if shape.justify && rows.len() > 1 {
        for row in &rows {
            let spare = (shape.limit - shape.start - row.width(widths, shape.gap)).max(0);
            for &index in row.tabs.iter().take(spare as usize % row.tabs.len()) {
                odd[index] = true;
            }
        }
    }
    odd
}

/// How many rows from the display area each row is. Laid out, the rows
/// are in their own order, the last one next to the display area; a tab
/// selected brings its row next to the display area and leaves the
/// others in the order they are in. `picked`: the tabs selected since
/// the rows were laid out, oldest first, the one selected now last
/// (#2304; `scripts/windows-oracle/tab2304.c`, "rows of nine", rows A, B
/// and C of tabs 0-1, 2-4 and 5-8, the first tab selected as they are
/// made: selecting 5, 2, 0, 8 has them B A C, A C B, C B A, B A C from
/// the top; "rows of twelve", six rows, tab 5 selected and the control
/// made a pixel wider: 0 1 3 4 5 2).
pub(super) fn steps(rows: &[Row], picked: &[usize]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..rows.len()).collect();
    for tab in picked {
        if let Some(row) = rows.iter().position(|row| row.tabs.contains(tab)) {
            order.retain(|&other| other != row);
            order.push(row);
        }
    }
    let mut steps = vec![0; rows.len()];
    for (place, &row) in order.iter().enumerate() {
        steps[row] = rows.len() - 1 - place;
    }
    steps
}
