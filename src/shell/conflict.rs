//! "Replace or Skip Files" (#664): what a copy, a move or a drop does
//! when the destination already has a file of that name, as Windows 10's
//! file operation asks.
//!
//! The operation is planned first ([`Operation`]: every file it writes,
//! folders of the same name merged into each other, as Windows merges
//! them without asking); when files are in the way the user is asked once
//! for all of them: replace them, skip them, or compare them ("Compare
//! info for both files", "Let me decide for each file") and tick, for
//! each, the one coming, the one there, or both (the one coming then gets
//! a number: `name (2).txt`). Nothing is written until they have
//! answered; Cancel leaves everything as it was.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::volume::VolPath;
use super::{fit, with_clip};
use crate::win32::clock::format::ClockFormat;
use crate::win32::gfx::Rect;
use crate::win32::security::Token;
use crate::win32::theme;
use crate::shell::glyphs::{self, Draw};
use crate::win32::user::Painter;

/// The height of a command link ("Replace the file in the destination").
pub const LINK: i32 = 40;
/// The compare view's column headings, and each file's row.
pub const HEADING: i32 = 26;
pub const ROW: i32 = 48;
/// The most rows the compare view shows at once (the wheel scrolls).
pub const VISIBLE: usize = 5;

/// What is written where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A file or folder on the volume, moved or copied.
    Path(VolPath),
    /// A file's bytes (a program dropped a file that is not on a disk).
    Bytes(Vec<u8>),
    /// A folder to make (one a program dropped), or to merge into.
    Folder,
}

/// What a file is: its size, and when it was last written (Unix
/// microseconds).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub size: u64,
    pub written: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub source: Source,
    pub target: VolPath,
    /// A file of that name is there: what the one coming and the one
    /// there are.
    pub conflict: Option<(Facts, Facts)>,
}

/// What the user chose for a file in the way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    Replace,
    Skip,
    /// Both: the one coming under a numbered name.
    KeepBoth,
}

/// What happens once an operation is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    Nothing,
    /// The files were cut and pasted: the clipboard no longer has them.
    EmptyClipboard,
}

/// A copy or move, planned.
#[derive(Clone, Debug)]
pub struct Operation {
    pub cut: bool,
    pub items: Vec<Item>,
    /// Folders a move merged into folders of the same name: removed once
    /// emptied (the deepest first).
    pub merged: Vec<VolPath>,
    /// How many items were asked for (the top level), and where from and
    /// to (the folders' names).
    pub count: usize,
    pub from: String,
    pub to: String,
    /// The rights it goes on with (an administrator's, after Continue).
    pub acting: Option<Token>,
    pub done: Done,
    /// The program's drop it is (`dragdrop::ShellDrop::id`): its source
    /// waits until it is done.
    pub drop: Option<u64>,
}

impl Operation {
    /// The items in the way, by their index in `items`.
    pub fn conflicts(&self) -> Vec<usize> {
        (0..self.items.len()).filter(|&i| self.items[i].conflict.is_some()).collect()
    }

    /// "Copying 2 items from Desktop to Documents".
    pub fn heading(&self) -> String {
        let verb = if self.cut { "Moving" } else { "Copying" };
        let items = if self.count == 1 { "1 item".to_string() } else { format!("{} items", self.count) };
        if self.from.is_empty() {
            format!("{verb} {items} to {}", self.to)
        } else {
            format!("{verb} {items} from {} to {}", self.from, self.to)
        }
    }
}

/// What has the keyboard in the compare view (#3019).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareFocus {
    /// One of the two column headings (`true`: files coming, `false`: there).
    Heading(bool),
    /// File `row`'s box (`true`: the one coming, `false`: the one there).
    Cell(usize, bool),
    Continue,
    Cancel,
}

/// The question while it is shown.
#[derive(Clone, Debug)]
pub struct Ask {
    pub op: Operation,
    /// The compare view, once chosen: for each file in the way, whether
    /// to keep the one coming and the one there.
    pub compare: Option<Vec<(bool, bool)>>,
    /// The command link (0..3) or Cancel (3) with the keyboard.
    pub focus: usize,
    /// What has the keyboard in the compare view.
    pub compare_focus: CompareFocus,
    /// The compare view's first row shown.
    pub scroll: usize,
    /// Each file in the way described: (the one coming, the one there),
    /// each its date and size.
    pub facts: Vec<(String, String)>,
}

impl Ask {
    pub fn new(op: Operation, clock: &ClockFormat, zone: &dyn Fn(i64) -> i64) -> Self {
        let facts = op.conflicts().iter().filter_map(|&i| op.items[i].conflict).map(|(new, old)| (describe(new, clock, zone), describe(old, clock, zone))).collect();
        Ask { op, compare: None, focus: 0, compare_focus: CompareFocus::Heading(true), scroll: 0, facts }
    }

    fn many(&self) -> bool {
        self.facts.len() > 1
    }

    pub fn title(&self) -> String {
        match (&self.compare, self.facts.len()) {
            (None, _) => "Replace or Skip Files".into(),
            (Some(_), 1) => "1 File Conflict".into(),
            (Some(_), n) => format!("{n} File Conflicts"),
        }
    }

    /// The dialog's text above the links or the list.
    pub fn text(&self) -> String {
        if self.compare.is_some() {
            return "Which files do you want to keep?\nIf you select both versions, the copied file will have a number added to its name.".into();
        }
        let conflicts = self.op.conflicts();
        let what = match conflicts.as_slice() {
            [one] => format!("The destination already has a file named \"{}\"", self.op.items[*one].target.last().map(String::as_str).unwrap_or("")),
            more => format!("The destination has {} files with the same names", more.len()),
        };
        format!("{}\n{what}", self.op.heading())
    }

    /// The command links.
    pub fn links(&self) -> [&'static str; 3] {
        if self.many() {
            ["&Replace the files in the destination", "&Skip these files", "&Let me decide for each file"]
        } else {
            ["&Replace the file in the destination", "&Skip this file", "&Compare info for both files"]
        }
    }

    pub fn width(&self) -> i32 {
        if self.compare.is_some() {
            560
        } else {
            440
        }
    }

    /// How much taller the dialog is than its text and buttons.
    pub fn extra_height(&self) -> i32 {
        match &self.compare {
            None => 3 * LINK + 6,
            Some(rows) => HEADING + rows.len().min(VISIBLE) as i32 * ROW + 8,
        }
    }

    /// The command links, from `top` between `left` and `right`.
    pub fn link_rects(&self, left: i32, top: i32, right: i32) -> Vec<Rect> {
        (0..3).map(|i| Rect::new(left, top + i * LINK, right, top + (i + 1) * LINK - 4)).collect()
    }

    /// The compare view's two column headings' boxes (all of the files
    /// coming, all of those there).
    pub fn heading_rects(&self, left: i32, top: i32, right: i32) -> (Rect, Rect) {
        let middle = (left + right) / 2;
        (Rect::new(left, top, middle - 6, top + HEADING - 4), Rect::new(middle + 6, top, right, top + HEADING - 4))
    }

    /// The rows shown: each file's two halves (the one coming, the one
    /// there), with its index among the files in the way.
    pub fn row_rects(&self, left: i32, top: i32, right: i32) -> Vec<(usize, Rect, Rect)> {
        let Some(rows) = &self.compare else { return Vec::new() };
        let middle = (left + right) / 2;
        let first = top + HEADING;
        (self.scroll..rows.len().min(self.scroll + VISIBLE))
            .enumerate()
            .map(|(shown, index)| {
                let y = first + shown as i32 * ROW;
                (index, Rect::new(left, y, middle - 6, y + ROW - 4), Rect::new(middle + 6, y, right, y + ROW - 4))
            })
            .collect()
    }

    /// Continue: every file has one of its versions ticked.
    pub fn can_continue(&self) -> bool {
        self.compare.as_ref().is_some_and(|rows| rows.iter().all(|&(new, old)| new || old))
    }

    /// Tick or untick the one coming (`new`) or the one there of file
    /// `row`.
    pub fn toggle(&mut self, row: usize, new: bool) {
        if let Some(cell) = self.compare.as_mut().and_then(|rows| rows.get_mut(row)) {
            if new {
                cell.0 = !cell.0;
            } else {
                cell.1 = !cell.1;
            }
        }
    }

    /// A heading's box: all of that column ticked, or (all were) none.
    pub fn toggle_all(&mut self, new: bool) {
        if let Some(rows) = self.compare.as_mut() {
            let all = rows.iter().all(|r| if new { r.0 } else { r.1 });
            for row in rows.iter_mut() {
                if new {
                    row.0 = !all;
                } else {
                    row.1 = !all;
                }
            }
        }
    }

    pub fn wheel(&mut self, lines: i32) {
        let count = self.compare.as_ref().map_or(0, Vec::len);
        let max = count.saturating_sub(VISIBLE) as i32;
        self.scroll = (self.scroll as i32 - lines).clamp(0, max) as usize;
    }

    /// The stops Tab and Shift+Tab go round in the compare view, in
    /// reading order (disabled Continue skipped, as in a Windows dialog).
    pub fn compare_stops(&self) -> Vec<CompareFocus> {
        let count = self.compare.as_ref().map_or(0, Vec::len);
        let mut stops = Vec::with_capacity(2 + count * 2 + 2);
        stops.push(CompareFocus::Heading(true));
        stops.push(CompareFocus::Heading(false));
        for row in 0..count {
            stops.push(CompareFocus::Cell(row, true));
            stops.push(CompareFocus::Cell(row, false));
        }
        if self.can_continue() {
            stops.push(CompareFocus::Continue);
        }
        stops.push(CompareFocus::Cancel);
        stops
    }

    /// Move the compare view's focus to the next (`!back`) or previous
    /// (`back`) stop, keeping a file's row in view.
    pub fn tab_compare(&mut self, back: bool) {
        let stops = self.compare_stops();
        let at = stops.iter().position(|&s| s == self.compare_focus).unwrap_or(0);
        let step = if back { stops.len() - 1 } else { 1 };
        self.compare_focus = stops[(at + step) % stops.len()];
        self.follow();
    }

    /// Keep the focused file's row scrolled into view.
    pub fn follow(&mut self) {
        if let CompareFocus::Cell(row, _) = self.compare_focus {
            if row < self.scroll {
                self.scroll = row;
            } else if row >= self.scroll + VISIBLE {
                self.scroll = row + 1 - VISIBLE;
            }
        }
    }

    /// Which of the bottom buttons (`[Cancel]` in the first view,
    /// `[Continue, Cancel]` in the compare view) is drawn as chosen.
    pub fn chosen_button(&self) -> Option<usize> {
        if self.compare.is_none() {
            return (self.focus == 3).then_some(0);
        }
        match self.compare_focus {
            CompareFocus::Cancel => Some(1),
            _ => self.can_continue().then_some(0),
        }
    }

    /// The compare view's choices, a resolution for each file in the way:
    /// the one coming alone replaces, the one there alone skips, both
    /// keep both.
    pub fn resolutions(&self) -> Vec<Resolution> {
        let Some(rows) = &self.compare else { return Vec::new() };
        rows.iter()
            .map(|&row| match row {
                (true, true) => Resolution::KeepBoth,
                (true, false) => Resolution::Replace,
                _ => Resolution::Skip,
            })
            .collect()
    }

    /// What a command link (0 Replace, 1 Skip, 2 Compare) answers: the
    /// resolution for every file, or None (the compare view instead).
    pub fn link(&mut self, index: usize) -> Option<Resolution> {
        match index {
            0 => Some(Resolution::Replace),
            1 => Some(Resolution::Skip),
            _ => {
                self.compare = Some(vec![(false, false); self.facts.len()]);
                self.compare_focus = CompareFocus::Heading(true);
                self.scroll = 0;
                None
            }
        }
    }

    /// Paint the links or the compare view in the dialog, from `top`
    /// between `left` and `right`.
    pub fn paint(&self, p: &mut Painter<'_>, left: i32, top: i32, right: i32) {
        match &self.compare {
            None => {
                for (index, (rect, label)) in self.link_rects(left, top, right).into_iter().zip(self.links()).enumerate() {
                    if index == self.focus {
                        theme::rounded_box(p, rect, 4, theme::raised(), theme::accent());
                    }
                    glyph(p, index, rect.left + 10, rect.top + (rect.height() - 14) / 2);
                    p.umnemonic(rect.left + 36, rect.top + (rect.height() - 13) / 2, label, theme::text());
                }
            }
            Some(rows) => {
                let names: Vec<String> = self.op.conflicts().iter().map(|&i| self.op.items[i].target.last().cloned().unwrap_or_default()).collect();
                let (all_new, all_old) = self.heading_rects(left, top, right);
                let from = if self.op.from.is_empty() { "Files coming".to_string() } else { format!("Files from {}", self.op.from) };
                let to = format!("Files already in {}", self.op.to);
                for (is_new, rect, label, ticked) in [(true, all_new, from, rows.iter().all(|r| r.0)), (false, all_old, to, rows.iter().all(|r| r.1))] {
                    if self.compare_focus == CompareFocus::Heading(is_new) {
                        theme::rounded_box(p, rect.inflate(3, 0), 4, theme::surface(), theme::accent());
                    }
                    tick(p, rect.left, rect.top + (rect.height() - 14) / 2, ticked);
                    with_clip(p, rect, |p| {
                        p.utext(rect.left + 22, rect.top + (rect.height() - 13) / 2, &fit(&label, rect.width() - 24), theme::text(), true);
                    });
                }
                for (index, new, old) in self.row_rects(left, top, right) {
                    let (keep_new, keep_old) = rows[index];
                    let name = names.get(index).map(String::as_str).unwrap_or("");
                    let (said_new, said_old) = self.facts.get(index).cloned().unwrap_or_default();
                    for (is_new, rect, ticked, said) in [(true, new, keep_new, said_new), (false, old, keep_old, said_old)] {
                        let border = if self.compare_focus == CompareFocus::Cell(index, is_new) { theme::accent() } else { theme::border() };
                        theme::rounded_box(p, rect, 4, if ticked { theme::selection() } else { theme::raised() }, border);
                        tick(p, rect.left + 6, rect.top + 6, ticked);
                        with_clip(p, rect.inflate(-2, 0), |p| {
                            p.utext(rect.left + 28, rect.top + 5, &fit(name, rect.width() - 34), theme::text(), true);
                            p.utext(rect.left + 28, rect.top + 23, &fit(&said, rect.width() - 34), theme::text_dim(), false);
                        });
                    }
                }
                if rows.len() > VISIBLE {
                    let shown = format!("{}-{} of {}", self.scroll + 1, (self.scroll + VISIBLE).min(rows.len()), rows.len());
                    let y = top + HEADING + VISIBLE as i32 * ROW - 2;
                    p.utext(right - glyphs::width(&shown), y, &shown, theme::text_dim(), false);
                }
            }
        }
    }
}

/// "17/12/2026 23:20   12 KB": when a file was last written (in the
/// user's short date and time), and its size.
pub fn describe(facts: Facts, clock: &ClockFormat, local: &dyn Fn(i64) -> i64) -> String {
    let size = super::size_text(facts.size);
    match facts.written {
        Some(us) => {
            let t = crate::win32::clock::SystemTime::of_us(local(us));
            format!("{} {}   {size}", clock.short_date(t.day as i32, t.month as i32, t.year as i32), clock.time(t.hour as i32, t.minute as i32))
        }
        None => size,
    }
}

/// A check box at (x, y).
fn tick(p: &mut Painter<'_>, x: i32, y: i32, ticked: bool) {
    let rect = Rect::sized(x, y, 14, 14);
    if ticked {
        theme::rounded(p, rect, 3, theme::accent_strong());
        check(p, x + 3, y + 3, 0xFFFFFF);
    } else {
        theme::rounded_box(p, rect, 3, theme::well(), theme::border());
    }
}

/// A check mark in an 8 x 8 square from (x, y).
fn check(p: &mut Painter<'_>, x: i32, y: i32, color: u32) {
    for (dx, dy) in [(0, 4), (1, 5), (2, 6), (3, 5), (4, 4), (5, 3), (6, 2), (7, 1)] {
        p.pixel(x + dx, y + dy, color);
        p.pixel(x + dx, y + dy + 1, color);
    }
}

/// A command link's glyph: a check (replace), an arrow past (skip), two
/// pages (compare).
fn glyph(p: &mut Painter<'_>, index: usize, x: i32, y: i32) {
    let color = theme::accent();
    match index {
        0 => {
            check(p, x + 2, y + 2, color);
            check(p, x + 3, y + 2, color);
        }
        1 => {
            p.hline(x + 1, x + 13, y + 7, color);
            p.hline(x + 1, x + 13, y + 8, color);
            for d in 0..4 {
                p.pixel(x + 12 - d, y + 7 - d - 1, color);
                p.pixel(x + 12 - d, y + 8 + d + 1, color);
            }
        }
        _ => {
            p.outline(Rect::sized(x, y, 8, 11), color);
            p.outline(Rect::sized(x + 5, y + 3, 8, 11), color);
        }
    }
}
