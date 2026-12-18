//! A console screen buffer: a grid of characters with their colours (as
//! Windows keeps them: a UTF-16 unit and an attribute word per cell), the
//! cursor, the window (the part of the buffer the console window shows),
//! and what writing does to them — line wrapping, scrolling, and, when
//! `ENABLE_VIRTUAL_TERMINAL_PROCESSING` is on, the escape sequences of
//! `vt`.
//!
//! The rows are kept as a ring: when the cursor goes past the last row,
//! the oldest row is dropped and an empty one appears at the bottom
//! without moving the others. What scrolled off the window and is still in
//! the buffer is the console's scrollback.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::vt::{self, Action};

pub const FOREGROUND_BLUE: u16 = 0x0001;
pub const FOREGROUND_GREEN: u16 = 0x0002;
pub const FOREGROUND_RED: u16 = 0x0004;
pub const FOREGROUND_INTENSITY: u16 = 0x0008;
pub const BACKGROUND_INTENSITY: u16 = 0x0080;
/// The two cells of a double-width character (`is_wide`): both hold it,
/// the first with COMMON_LVB_LEADING_BYTE and the second with
/// COMMON_LVB_TRAILING_BYTE among their attributes (#827).
pub const COMMON_LVB_LEADING_BYTE: u16 = 0x0100;
pub const COMMON_LVB_TRAILING_BYTE: u16 = 0x0200;
/// Both: what says which half of a character a cell is, not how it looks.
pub const LVB_HALVES: u16 = COMMON_LVB_LEADING_BYTE | COMMON_LVB_TRAILING_BYTE;
pub const COMMON_LVB_REVERSE_VIDEO: u16 = 0x4000;
pub const COMMON_LVB_UNDERSCORE: u16 = 0x8000;
/// Light grey on black.
pub const DEFAULT_ATTR: u16 = 0x0007;

pub const ENABLE_PROCESSED_OUTPUT: u32 = 0x1;
pub const ENABLE_WRAP_AT_EOL_OUTPUT: u32 = 0x2;
pub const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x4;
pub const DISABLE_NEWLINE_AUTO_RETURN: u32 = 0x8;

/// The most cells a screen buffer has: 16 Mi (32766 lines of 512).
pub const CELLS_LARGEST: usize = 16 << 20;

/// The characters Windows' console gives two cells: the East Asian wide
/// and fullwidth ones and the emoji shown as pictures, in the Basic
/// Multilingual Plane (inclusive ranges, in order). Measured on Windows
/// Server 2025 (10.0.26100.34034, windows-oracle run 50305170450,
/// oemfit.py's console-cp437/850/852/866.txt: every unit written to a
/// screen buffer whose first cell alone then read back as a space; the
/// same list on Server 2022 20348, run 50303745427), #827. (A surrogate
/// pair is still two one-cell units, #837.)
const WIDE: [(u16, u16); 59] = [
    (0x1100, 0x115F), (0x231A, 0x231B), (0x2329, 0x232A), (0x23E9, 0x23EC), (0x23F0, 0x23F0), (0x23F3, 0x23F3), (0x25FD, 0x25FE),
    (0x2614, 0x2615), (0x2648, 0x2653), (0x267F, 0x267F), (0x2693, 0x2693), (0x26A1, 0x26A1), (0x26AA, 0x26AB), (0x26BD, 0x26BE),
    (0x26C4, 0x26C5), (0x26CE, 0x26CE), (0x26D4, 0x26D4), (0x26EA, 0x26EA), (0x26F2, 0x26F3), (0x26F5, 0x26F5), (0x26FA, 0x26FA),
    (0x26FD, 0x26FD), (0x2705, 0x2705), (0x270A, 0x270B), (0x2728, 0x2728), (0x274C, 0x274C), (0x274E, 0x274E), (0x2753, 0x2755),
    (0x2757, 0x2757), (0x2795, 0x2797), (0x27B0, 0x27B0), (0x27BF, 0x27BF), (0x2B1B, 0x2B1C), (0x2B50, 0x2B50), (0x2B55, 0x2B55),
    (0x2E80, 0x2E99), (0x2E9B, 0x2EF3), (0x2F00, 0x2FD5), (0x2FF0, 0x2FFB), (0x3000, 0x303E), (0x3041, 0x3096), (0x3099, 0x30FF),
    (0x3105, 0x312F), (0x3131, 0x318E), (0x3190, 0x31E3), (0x31F0, 0x321E), (0x3220, 0x3247), (0x3250, 0x4DBF), (0x4E00, 0xA48C),
    (0xA490, 0xA4C6), (0xA960, 0xA97C), (0xAC00, 0xD7A3), (0xF900, 0xFAFF), (0xFE10, 0xFE19), (0xFE30, 0xFE52), (0xFE54, 0xFE66),
    (0xFE68, 0xFE6B), (0xFF01, 0xFF60), (0xFFE0, 0xFFE6),
];

/// Whether the console gives `unit` two cells (`WIDE`).
pub fn is_wide(unit: u16) -> bool {
    unit >= WIDE[0].0 && WIDE.binary_search_by(|&(first, last)| if unit < first { core::cmp::Ordering::Greater } else if unit > last { core::cmp::Ordering::Less } else { core::cmp::Ordering::Equal }).is_ok()
}

/// One character of the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: u16,
    pub attr: u16,
}

impl Cell {
    pub fn blank(attr: u16) -> Self {
        Self { ch: b' ' as u16, attr }
    }

    /// The first cell of a double-width character.
    pub fn leading(&self) -> bool {
        self.attr & LVB_HALVES == COMMON_LVB_LEADING_BYTE
    }

    /// The second cell of a double-width character.
    pub fn trailing(&self) -> bool {
        self.attr & LVB_HALVES == COMMON_LVB_TRAILING_BYTE
    }
}

/// The characters of `cells`, a run of cells read together, as
/// ReadConsoleOutputCharacter gives them: a double-width character once
/// for its two cells, and a space for a half whose other half is outside
/// the run (so fewer characters than cells). Measured on Windows Server
/// 2025 (10.0.26100.34034, windows-oracle run 50307884638, oemfit.py's
/// console-wide.txt: rcw, rcw1, rcw@1), #827.
pub fn cells_text(cells: &[Cell]) -> Vec<u16> {
    let mut out = Vec::with_capacity(cells.len());
    let mut index = 0;
    while index < cells.len() {
        let cell = cells[index];
        if cell.leading() && cells.get(index + 1).is_some_and(Cell::trailing) {
            out.push(cell.ch);
            index += 2;
        } else {
            out.push(if cell.attr & LVB_HALVES != 0 { b' ' as u16 } else { cell.ch });
            index += 1;
        }
    }
    out
}

/// The main screen, kept while a program shows the alternate one
/// (`ESC [ ? 1049 h`).
#[derive(Clone, Debug)]
struct Saved {
    rows: Vec<Vec<Cell>>,
    cursor: (i32, i32),
}

#[derive(Clone, Debug)]
pub struct Screen {
    width: i32,
    height: i32,
    rows: Vec<Vec<Cell>>,
    /// Which of `rows` is the buffer's first row.
    first: usize,
    pub cursor: (i32, i32),
    pub cursor_visible: bool,
    /// How much of a cell the cursor fills (1-100).
    pub cursor_size: u32,
    /// What new characters are written with.
    pub attr: u16,
    /// What `ESC [ 0 m` goes back to.
    pub default_attr: u16,
    /// The window: its first column and row, and its size.
    pub window: (i32, i32, i32, i32),
    /// The output mode (`ENABLE_*_OUTPUT`).
    pub mode: u32,
    parser: vt::Parser,
    /// What `ESC 7` saved: the cursor and the attribute.
    saved: (i32, i32, u16),
    /// The scrolling region, rows of the window (`ESC [ t ; b r`).
    margins: Option<(i32, i32)>,
    /// The cursor stands past the last column: the next character goes on
    /// the next line (as terminals wrap).
    wrap_pending: bool,
    alternate: Option<Saved>,
    /// Counts every change, so that the window knows when to paint.
    pub generation: u64,
    /// How many rows have scrolled off the top of the buffer.
    pub scrolled: u64,
    /// What the program asked the terminal to answer (cursor position
    /// reports): typed into the console's input.
    pub replies: Vec<u16>,
    /// A title a program set with `ESC ] 0 ;`.
    pub title: Option<String>,
}

impl Screen {
    /// A buffer of `width` x `height` cells with a window of `columns` x
    /// `lines` at its top.
    pub fn new(width: i32, height: i32, columns: i32, lines: i32) -> Self {
        let width = width.clamp(1, 32766);
        let height = height.clamp(1, 32766);
        Self {
            width,
            height,
            rows: vec![vec![Cell::blank(DEFAULT_ATTR); width as usize]; height as usize],
            first: 0,
            cursor: (0, 0),
            cursor_visible: true,
            cursor_size: 25,
            attr: DEFAULT_ATTR,
            default_attr: DEFAULT_ATTR,
            window: (0, 0, columns.clamp(1, width), lines.clamp(1, height)),
            mode: ENABLE_PROCESSED_OUTPUT | ENABLE_WRAP_AT_EOL_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
            parser: vt::Parser::default(),
            saved: (0, 0, DEFAULT_ATTR),
            margins: None,
            wrap_pending: false,
            alternate: None,
            generation: 1,
            scrolled: 0,
            replies: Vec::new(),
            title: None,
        }
    }

    pub fn size(&self) -> (i32, i32) {
        (self.width, self.height)
    }

    fn row_index(&self, y: i32) -> usize {
        (self.first + y as usize) % self.height as usize
    }

    /// Row `y` of the buffer.
    pub fn row(&self, y: i32) -> &[Cell] {
        &self.rows[self.row_index(y.clamp(0, self.height - 1))]
    }

    fn row_mut(&mut self, y: i32) -> &mut Vec<Cell> {
        let index = self.row_index(y.clamp(0, self.height - 1));
        &mut self.rows[index]
    }

    pub fn cell(&self, x: i32, y: i32) -> Option<Cell> {
        (self.contains(x, y)).then(|| self.row(y)[x as usize])
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.width && y < self.height
    }

    fn changed(&mut self) {
        self.generation += 1;
    }

    /// The text of row `y`, without the blanks at its end.
    pub fn line_text(&self, y: i32) -> String {
        String::from_utf16_lossy(&cells_text(self.row(y))).trim_end().to_string()
    }

    // ── Writing ──

    /// Write text as WriteConsole does, in the output mode.
    pub fn write(&mut self, text: &[u16]) {
        let vt = self.mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0;
        let processed = self.mode & ENABLE_PROCESSED_OUTPUT != 0;
        for &c in text {
            if vt {
                if let Some(action) = self.parser.feed(c) {
                    self.apply(action);
                }
            } else if processed {
                self.control_or_print(c);
            } else {
                self.print(c);
            }
        }
        self.follow_cursor();
        self.changed();
    }

    fn control_or_print(&mut self, c: u16) {
        match c {
            0x07 => {}
            0x08 => self.backspace(),
            0x09 => self.tab(),
            0x0A => {
                self.line_feed();
                if self.mode & DISABLE_NEWLINE_AUTO_RETURN == 0 {
                    self.cursor.0 = 0;
                }
            }
            0x0D => self.carriage_return(),
            _ => self.print(c),
        }
    }

    fn print(&mut self, c: u16) {
        if self.wrap_pending {
            self.wrap_pending = false;
            self.cursor.0 = 0;
            self.line_feed();
        }
        if is_wide(c) && self.width >= 2 {
            return self.print_wide(c);
        }
        let (x, y) = self.cursor;
        let attr = self.attr & !LVB_HALVES;
        self.put(x, y, c, Some(attr));
        if x + 1 < self.width {
            self.cursor.0 = x + 1;
        } else if self.mode & ENABLE_WRAP_AT_EOL_OUTPUT == 0 {
            // Without wrapping, the last column is written over.
        } else if self.mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0 {
            self.wrap_pending = true;
        } else {
            self.cursor.0 = 0;
            self.line_feed();
        }
    }

    /// A double-width character at the cursor: its two cells, the cursor
    /// two on. With one column left in the row it goes to the start of
    /// the next row, as Windows writes it (console-wide.txt's edge-write,
    /// windows-oracle run 50309333321; #827); when the console does not
    /// wrap, over the row's last two cells.
    fn print_wide(&mut self, c: u16) {
        if self.cursor.0 + 1 >= self.width {
            if self.mode & ENABLE_WRAP_AT_EOL_OUTPUT == 0 {
                self.cursor.0 = self.width - 2;
            } else {
                self.cursor.0 = 0;
                self.line_feed();
            }
        }
        let (x, y) = self.cursor;
        let attr = self.attr & !LVB_HALVES;
        self.put_wide(x, y, c, Some(attr));
        if x + 2 < self.width {
            self.cursor.0 = x + 2;
        } else if self.mode & ENABLE_WRAP_AT_EOL_OUTPUT == 0 {
            self.cursor.0 = self.width - 1;
        } else if self.mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0 {
            self.cursor.0 = self.width - 1;
            self.wrap_pending = true;
        } else {
            self.cursor.0 = 0;
            self.line_feed();
        }
    }

    /// Put the one-cell character `ch` in the cell (x, y), with `attr`
    /// when given (else the cell's colours stay). The other half of a
    /// double-width character it was half of becomes a space, as on
    /// Windows (console-wide.txt's over-lead and over-trail,
    /// windows-oracle run 50309333321; #827).
    fn put(&mut self, x: i32, y: i32, ch: u16, attr: Option<u16>) {
        if !self.contains(x, y) {
            return;
        }
        self.split_pair(x, y);
        let cell = &mut self.row_mut(y)[x as usize];
        cell.ch = ch;
        cell.attr = attr.unwrap_or(cell.attr) & !LVB_HALVES;
    }

    /// Put the double-width character `ch` in the cells (x, y) and
    /// (x + 1, y), which the row must have.
    fn put_wide(&mut self, x: i32, y: i32, ch: u16, attr: Option<u16>) {
        if !self.contains(x, y) || !self.contains(x + 1, y) {
            return;
        }
        self.split_pair(x, y);
        self.split_pair(x + 1, y);
        let row = self.row_mut(y);
        for (at, half) in [(x as usize, COMMON_LVB_LEADING_BYTE), (x as usize + 1, COMMON_LVB_TRAILING_BYTE)] {
            let cell = &mut row[at];
            cell.ch = ch;
            cell.attr = (attr.unwrap_or(cell.attr) & !LVB_HALVES) | half;
        }
    }

    /// Before the cell (x, y) is written over: if it is half of a
    /// double-width character, both halves become one-cell spaces.
    fn split_pair(&mut self, x: i32, y: i32) {
        let width = self.width as usize;
        let row = self.row_mut(y);
        let at = x as usize;
        let other = if row[at].leading() && at + 1 < width && row[at + 1].trailing() {
            at + 1
        } else if row[at].trailing() && at > 0 && row[at - 1].leading() {
            at - 1
        } else {
            row[at].attr &= !LVB_HALVES;
            return;
        };
        for index in [at, other] {
            row[index].ch = b' ' as u16;
            row[index].attr &= !LVB_HALVES;
        }
    }

    /// The cell after (x, y), row after row; None past the buffer's end.
    fn next_cell(&self, x: i32, y: i32) -> Option<(i32, i32)> {
        if x + 1 < self.width {
            Some((x + 1, y))
        } else {
            (y + 1 < self.height).then_some((0, y + 1))
        }
    }

    /// Put `text` in the cells from (x, y) on, row after row, the cells'
    /// colours kept: how many characters went in. A double-width one
    /// takes two cells, and the start of the next row when one column is
    /// left (console-wide.txt's woc, fill, edge-woc and edge-fill,
    /// windows-oracle runs 50307884638 and 50309333321; #827).
    fn put_text(&mut self, x: i32, y: i32, text: impl Iterator<Item = u16>) -> usize {
        if !self.contains(x, y) {
            return 0;
        }
        let mut at = Some((x, y));
        let mut written = 0;
        for ch in text {
            let Some((mut cx, mut cy)) = at else { break };
            if is_wide(ch) && self.width >= 2 {
                if cx + 1 >= self.width {
                    if cy + 1 >= self.height {
                        break;
                    }
                    (cx, cy) = (0, cy + 1);
                }
                self.put_wide(cx, cy, ch, None);
                at = self.next_cell(cx + 1, cy);
            } else {
                self.put(cx, cy, ch, None);
                at = self.next_cell(cx, cy);
            }
            written += 1;
        }
        self.changed();
        written
    }

    /// Write characters as they are (no control characters, no sequences),
    /// moving the cursor: the echo of what is typed.
    pub fn write_plain(&mut self, text: &[u16]) {
        for &c in text {
            self.print(c);
        }
        self.follow_cursor();
        self.changed();
    }

    pub fn carriage_return(&mut self) {
        self.wrap_pending = false;
        self.cursor.0 = 0;
    }

    fn backspace(&mut self) {
        self.wrap_pending = false;
        if self.cursor.0 > 0 {
            self.cursor.0 -= 1;
        }
    }

    fn tab(&mut self) {
        let next = ((self.cursor.0 / 8) + 1) * 8;
        self.cursor.0 = next.min(self.width - 1);
    }

    /// The cursor goes down a line; at the bottom of the scrolling region
    /// (or of the buffer) the lines above move up instead.
    pub fn line_feed(&mut self) {
        self.wrap_pending = false;
        if let Some((top, bottom)) = self.margins_abs() {
            if self.cursor.1 == bottom {
                self.scroll_lines(top, bottom, 1);
                return;
            }
        }
        if self.cursor.1 + 1 >= self.height {
            self.scroll_buffer();
        } else {
            self.cursor.1 += 1;
        }
    }

    /// The oldest row goes; a blank one appears at the bottom.
    fn scroll_buffer(&mut self) {
        let blank = Cell::blank(self.attr_for_blank());
        let index = self.first;
        self.rows[index].iter_mut().for_each(|c| *c = blank);
        self.first = (self.first + 1) % self.height as usize;
        self.scrolled += 1;
    }

    /// Blanks take the background of the current attribute, as Windows
    /// fills them.
    fn attr_for_blank(&self) -> u16 {
        self.attr & !(COMMON_LVB_REVERSE_VIDEO | COMMON_LVB_UNDERSCORE)
    }

    /// The scrolling region in buffer rows.
    fn margins_abs(&self) -> Option<(i32, i32)> {
        self.margins.map(|(top, bottom)| (self.window.1 + top, self.window.1 + bottom))
    }

    /// Rows `top..=bottom` move up by `n` (down when negative); the rows
    /// they leave are blank.
    pub fn scroll_lines(&mut self, top: i32, bottom: i32, n: i32) {
        let (top, bottom) = (top.max(0), bottom.min(self.height - 1));
        if top > bottom || n == 0 {
            return;
        }
        let blank = vec![Cell::blank(self.attr_for_blank()); self.width as usize];
        let span = bottom - top + 1;
        let n = n.clamp(-span, span);
        let mut lines: Vec<Vec<Cell>> = (top..=bottom).map(|y| self.row(y).to_vec()).collect();
        if n > 0 {
            lines.drain(..n as usize);
            lines.extend(std::iter::repeat_n(blank, n as usize));
        } else {
            lines.truncate((span + n) as usize);
            for _ in 0..-n {
                lines.insert(0, blank.clone());
            }
        }
        for (i, line) in lines.into_iter().enumerate() {
            *self.row_mut(top + i as i32) = line;
        }
        self.changed();
    }

    /// The window goes along with the cursor, as Windows moves it to keep
    /// the cursor in sight.
    pub fn follow_cursor(&mut self) {
        let (left, top, columns, lines) = self.window;
        let (x, y) = self.cursor;
        let mut top = top;
        if y >= top + lines {
            top = y - lines + 1;
        } else if y < top {
            top = y;
        }
        let mut left = left;
        if x >= left + columns {
            left = x - columns + 1;
        } else if x < left {
            left = x;
        }
        self.window = (left, top.clamp(0, self.height - lines), columns, lines);
    }

    // ── What programs ask for by position ──

    /// SetConsoleCursorPosition. False when the position is outside the
    /// buffer.
    pub fn set_cursor(&mut self, x: i32, y: i32) -> bool {
        if !self.contains(x, y) {
            return false;
        }
        self.cursor = (x, y);
        self.wrap_pending = false;
        self.follow_cursor();
        self.changed();
        true
    }

    /// The cells from (x, y) on, row after row, at most `count` of them up
    /// to the end of the buffer.
    fn span(&self, x: i32, y: i32, count: usize) -> Vec<(i32, i32)> {
        let mut out = Vec::new();
        if !self.contains(x, y) {
            return out;
        }
        let (mut x, mut y) = (x, y);
        while out.len() < count && y < self.height {
            out.push((x, y));
            x += 1;
            if x == self.width {
                x = 0;
                y += 1;
            }
        }
        out
    }

    /// FillConsoleOutputCharacter: how many characters were written (two
    /// cells each for a double-width one).
    pub fn fill_chars(&mut self, x: i32, y: i32, ch: u16, count: usize) -> usize {
        self.put_text(x, y, core::iter::repeat(ch).take(count))
    }

    /// FillConsoleOutputAttribute.
    pub fn fill_attrs(&mut self, x: i32, y: i32, attr: u16, count: usize) -> usize {
        // (Which half of a character a cell is stays, and is not for an
        // attribute to say: console-wide.txt's attr-fill and attr-lvb.)
        let cells = self.span(x, y, count);
        for &(cx, cy) in &cells {
            let cell = &mut self.row_mut(cy)[cx as usize];
            cell.attr = (attr & !LVB_HALVES) | (cell.attr & LVB_HALVES);
        }
        self.changed();
        cells.len()
    }

    /// WriteConsoleOutputCharacter: how many characters were written.
    pub fn write_chars_at(&mut self, x: i32, y: i32, text: &[u16]) -> usize {
        self.put_text(x, y, text.iter().copied())
    }

    /// WriteConsoleOutputAttribute.
    pub fn write_attrs_at(&mut self, x: i32, y: i32, attrs: &[u16]) -> usize {
        let cells = self.span(x, y, attrs.len());
        for (&(cx, cy), &attr) in cells.iter().zip(attrs) {
            let cell = &mut self.row_mut(cy)[cx as usize];
            cell.attr = (attr & !LVB_HALVES) | (cell.attr & LVB_HALVES);
        }
        self.changed();
        cells.len()
    }

    /// ReadConsoleOutputCharacter of `count` cells: their characters
    /// (`cells_text`: fewer than `count` when a double-width one is among
    /// them, a space for half of one).
    pub fn read_chars(&self, x: i32, y: i32, count: usize) -> Vec<u16> {
        let cells: Vec<Cell> = self.span(x, y, count).into_iter().map(|(cx, cy)| self.row(cy)[cx as usize]).collect();
        cells_text(&cells)
    }

    /// ReadConsoleOutputAttribute.
    pub fn read_attrs(&self, x: i32, y: i32, count: usize) -> Vec<u16> {
        self.span(x, y, count).into_iter().map(|(cx, cy)| self.row(cy)[cx as usize].attr).collect()
    }

    /// The part of `(left, top, right, bottom)` inside the buffer.
    pub fn clip(&self, rect: (i32, i32, i32, i32)) -> Option<(i32, i32, i32, i32)> {
        let (left, top) = (rect.0.max(0), rect.1.max(0));
        let (right, bottom) = (rect.2.min(self.width - 1), rect.3.min(self.height - 1));
        (left <= right && top <= bottom).then_some((left, top, right, bottom))
    }

    /// WriteConsoleOutput: `cells` is a `size` grid, of which the part at
    /// `from` goes to `rect`. The rectangle actually written.
    pub fn write_rect(&mut self, cells: &[Cell], size: (i32, i32), from: (i32, i32), rect: (i32, i32, i32, i32)) -> Option<(i32, i32, i32, i32)> {
        let (left, top, right, bottom) = self.clip(rect)?;
        let right = right.min(left + size.0 - from.0 - 1);
        let bottom = bottom.min(top + size.1 - from.1 - 1);
        for y in top..=bottom {
            for x in left..=right {
                let (sx, sy) = (from.0 + x - rect.0.max(left), from.1 + y - rect.1.max(top));
                if let Some(cell) = cells.get((sy * size.0 + sx) as usize) {
                    self.split_pair(x, y);
                    self.row_mut(y)[x as usize] = *cell;
                }
            }
            // The cells are kept as given, a double-width character in
            // one cell too; a leading and a trailing cell side by side
            // are one character, the leading one's (console-wide.txt's
            // woutw-plain, woutw-halves and woutw-narrow, windows-oracle
            // run 50309333321; #827). A half with no other half is none.
            let row = self.row_mut(y);
            let mut x = left as usize;
            while x <= right as usize {
                if row[x].leading() && x < right as usize && row[x + 1].trailing() {
                    row[x + 1].ch = row[x].ch;
                    x += 2;
                } else {
                    row[x].attr &= !LVB_HALVES;
                    x += 1;
                }
            }
        }
        self.changed();
        Some((left, top, right, bottom))
    }

    /// ReadConsoleOutput: the cells of `rect` (clipped), row by row.
    pub fn read_rect(&self, rect: (i32, i32, i32, i32)) -> Option<((i32, i32, i32, i32), Vec<Cell>)> {
        let (left, top, right, bottom) = self.clip(rect)?;
        let mut cells = Vec::new();
        for y in top..=bottom {
            cells.extend_from_slice(&self.row(y)[left as usize..=right as usize]);
        }
        Some(((left, top, right, bottom), cells))
    }

    /// ScrollConsoleScreenBuffer: the cells of `source` move to `dest`,
    /// only inside `clip` (the buffer when none); what they leave is
    /// filled with `fill`.
    pub fn scroll_rect(&mut self, source: (i32, i32, i32, i32), clip: Option<(i32, i32, i32, i32)>, dest: (i32, i32), fill: Cell) -> bool {
        let Some(src) = self.clip(source) else { return false };
        let clip = match clip {
            Some(c) => match self.clip(c) {
                Some(c) => c,
                None => return true,
            },
            None => (0, 0, self.width - 1, self.height - 1),
        };
        let (_, cells) = self.read_rect(src).unwrap_or_default();
        let w = src.2 - src.0 + 1;
        let inside = |x: i32, y: i32| x >= clip.0 && x <= clip.2 && y >= clip.1 && y <= clip.3;
        let (dx, dy) = (dest.0 - src.0, dest.1 - src.1);
        // What the source leaves (and is not written over) is filled.
        for y in src.1..=src.3 {
            for x in src.0..=src.2 {
                if inside(x, y) {
                    self.row_mut(y)[x as usize] = fill;
                }
            }
        }
        for (i, cell) in cells.iter().enumerate() {
            let (x, y) = (src.0 + i as i32 % w + dx, src.1 + i as i32 / w + dy);
            if self.contains(x, y) && inside(x, y) {
                self.row_mut(y)[x as usize] = *cell;
            }
        }
        self.changed();
        true
    }

    /// SetConsoleScreenBufferSize: never smaller than the window.
    pub fn resize(&mut self, width: i32, height: i32) -> bool {
        let (_, _, columns, lines) = self.window;
        // (Each side is at most 32766, and the area no more than
        // CELLS_LARGEST: 32766 x 32766 was 4 GiB of cells, #350.)
        if width < columns || height < lines || width > 32766 || height > 32766 || width as usize * height as usize > CELLS_LARGEST {
            return false;
        }
        let blank = Cell::blank(self.default_attr);
        let mut rows: Vec<Vec<Cell>> = (0..self.height).map(|y| self.row(y).to_vec()).collect();
        // Rows go from the top when the buffer gets shorter, keeping the
        // cursor's.
        let drop = (self.height - height).max(0).min(self.cursor.1.max(0));
        rows.drain(..drop as usize);
        rows.truncate(height as usize);
        for row in &mut rows {
            row.resize(width as usize, blank);
        }
        while rows.len() < height as usize {
            rows.push(vec![blank; width as usize]);
        }
        self.rows = rows;
        self.first = 0;
        self.width = width;
        self.height = height;
        self.cursor = ((self.cursor.0).min(width - 1), (self.cursor.1 - drop).clamp(0, height - 1));
        let (left, top, ..) = self.window;
        self.window = (left.min(width - columns), (top - drop).clamp(0, height - lines), columns, lines);
        self.changed();
        true
    }

    /// SetConsoleWindowInfo (absolute): the window's rectangle.
    pub fn set_window(&mut self, left: i32, top: i32, right: i32, bottom: i32) -> bool {
        if left < 0 || top < 0 || right < left || bottom < top || right >= self.width || bottom >= self.height {
            return false;
        }
        self.window = (left, top, right - left + 1, bottom - top + 1);
        self.changed();
        true
    }

    /// The console window was resized to `columns` x `lines` cells: the
    /// window changes size, and the buffer widens (or narrows) with it.
    pub fn fit_window(&mut self, columns: i32, lines: i32) {
        let (columns, lines) = (columns.max(1), lines.max(1));
        let height = self.height.max(lines);
        if columns != self.width || height != self.height {
            let (_, top, ..) = self.window;
            self.window = (0, top, columns.min(self.width), lines.min(self.height));
            self.resize(columns, height);
        }
        let (_, top, ..) = self.window;
        self.window = (0, top, columns, lines);
        let bottom_row = self.cursor.1;
        if bottom_row >= top + lines {
            self.window.1 = bottom_row - lines + 1;
        }
        self.window.1 = self.window.1.clamp(0, self.height - lines);
        self.changed();
    }

    /// `cls`: everything blank, the cursor and window at the top.
    pub fn clear(&mut self) {
        let blank = Cell::blank(self.attr);
        for row in &mut self.rows {
            row.iter_mut().for_each(|c| *c = blank);
        }
        self.first = 0;
        self.cursor = (0, 0);
        self.window.0 = 0;
        self.window.1 = 0;
        self.wrap_pending = false;
        self.changed();
    }

    // ── Virtual-terminal sequences ──

    fn apply(&mut self, action: Action) {
        match action {
            Action::Print(c) => self.print(c),
            Action::Control(c) => self.control_or_print_vt(c),
            Action::Csi { private, params, intermediate, last } => self.csi(private, &params, intermediate, last),
            Action::Esc { intermediate, last } => self.esc(intermediate, last),
            Action::Osc(text) => {
                if let Some(title) = text.strip_prefix("0;").or_else(|| text.strip_prefix("2;")) {
                    self.title = Some(title.to_string());
                }
            }
        }
    }

    fn control_or_print_vt(&mut self, c: u16) {
        match c {
            0x07 | 0x00 | 0x7F => {}
            0x08 | 0x09 | 0x0A | 0x0D => self.control_or_print(c),
            0x0B | 0x0C => self.line_feed(),
            _ => self.print(c),
        }
    }

    /// The window's rows, absolute.
    fn window_rows(&self) -> (i32, i32) {
        (self.window.1, self.window.1 + self.window.3 - 1)
    }

    /// Move to (column, row) of the window, kept inside it.
    fn move_to(&mut self, x: i32, y: i32) {
        let (top, bottom) = self.window_rows();
        self.cursor = (x.clamp(0, self.width - 1), (top + y).clamp(top, bottom));
        self.wrap_pending = false;
    }

    fn csi(&mut self, private: u8, params: &[Option<u32>], intermediate: u8, last: u8) {
        let p = |i: usize, d: u32| vt::param(params, i, d) as i32;
        let (x, y) = self.cursor;
        let (top, bottom) = self.window_rows();
        let row = y - top;
        if private == b'?' {
            let set = last == b'h';
            if last == b'h' || last == b'l' {
                for &mode in params.iter().flatten() {
                    match mode {
                        25 => self.cursor_visible = set,
                        7 => {
                            if set {
                                self.mode |= ENABLE_WRAP_AT_EOL_OUTPUT;
                            } else {
                                self.mode &= !ENABLE_WRAP_AT_EOL_OUTPUT;
                            }
                        }
                        47 | 1047 | 1049 => self.alternate_screen(set),
                        _ => {}
                    }
                }
            }
            return;
        }
        if intermediate != 0 {
            // `ESC [ n SP q` (cursor shape) and the like: nothing to do.
            return;
        }
        match last {
            b'A' => self.move_to(x, (row - p(0, 1)).max(self.margins.map_or(0, |m| if row >= m.0 { m.0 } else { 0 }))),
            b'B' | b'e' => self.move_to(x, (row + p(0, 1)).min(self.margins.map_or(bottom - top, |m| if row <= m.1 { m.1 } else { bottom - top }))),
            b'C' | b'a' => self.move_to(x + p(0, 1), row),
            b'D' => self.move_to(x - p(0, 1), row),
            b'E' => self.move_to(0, row + p(0, 1)),
            b'F' => self.move_to(0, row - p(0, 1)),
            b'G' | b'`' => self.move_to(p(0, 1) - 1, row),
            b'd' => self.move_to(x, p(0, 1) - 1),
            b'H' | b'f' => self.move_to(p(1, 1) - 1, p(0, 1) - 1),
            b'J' => {
                let blank = Cell::blank(self.attr_for_blank());
                match vt::param(params, 0, 0) {
                    0 => {
                        self.clear_cells(x, y, self.width - 1, y, blank);
                        for r in y + 1..=bottom {
                            self.clear_cells(0, r, self.width - 1, r, blank);
                        }
                    }
                    1 => {
                        for r in top..y {
                            self.clear_cells(0, r, self.width - 1, r, blank);
                        }
                        self.clear_cells(0, y, x, y, blank);
                    }
                    2 => {
                        for r in top..=bottom {
                            self.clear_cells(0, r, self.width - 1, r, blank);
                        }
                    }
                    3 => self.clear_scrollback(),
                    _ => {}
                }
            }
            b'K' => {
                let blank = Cell::blank(self.attr_for_blank());
                match vt::param(params, 0, 0) {
                    0 => self.clear_cells(x, y, self.width - 1, y, blank),
                    1 => self.clear_cells(0, y, x, y, blank),
                    2 => self.clear_cells(0, y, self.width - 1, y, blank),
                    _ => {}
                }
            }
            b'X' => {
                let blank = Cell::blank(self.attr_for_blank());
                let end = (x + p(0, 1) - 1).min(self.width - 1);
                self.clear_cells(x, y, end, y, blank);
            }
            b'@' | b'P' => {
                let n = p(0, 1).min(self.width - x) as usize;
                let blank = Cell::blank(self.attr_for_blank());
                let line = self.row_mut(y);
                if last == b'@' {
                    for _ in 0..n {
                        line.insert(x as usize, blank);
                        line.pop();
                    }
                } else {
                    for _ in 0..n {
                        line.remove(x as usize);
                        line.push(blank);
                    }
                }
            }
            b'L' | b'M' => {
                let (region_top, region_bottom) = self.margins_abs().unwrap_or((top, bottom));
                if y >= region_top && y <= region_bottom {
                    let n = p(0, 1);
                    self.scroll_lines(y, region_bottom, if last == b'L' { -n } else { n });
                    self.cursor.0 = 0;
                }
            }
            b'S' | b'T' => {
                let (region_top, region_bottom) = self.margins_abs().unwrap_or((top, bottom));
                let n = p(0, 1);
                self.scroll_lines(region_top, region_bottom, if last == b'S' { n } else { -n });
            }
            b'm' => self.sgr(params),
            b's' => self.saved = (x, row, self.attr),
            b'u' => {
                let (sx, sy, _) = self.saved;
                self.move_to(sx, sy);
            }
            b'r' => {
                let lines = self.window.3;
                let t = p(0, 1) - 1;
                let b = p(1, lines as u32) - 1;
                self.margins = (t < b && b < lines && !(t == 0 && b == lines - 1)).then_some((t, b));
                self.move_to(0, 0);
            }
            b'n' if p(0, 0) == 6 => {
                // Where the cursor is, 1-based in the window.
                let reply = format!("\x1b[{};{}R", row + 1, x + 1);
                self.replies.extend(reply.encode_utf16());
            }
            b'c' if private == 0 => self.replies.extend("\x1b[?1;0c".encode_utf16()),
            _ => {}
        }
    }

    fn clear_cells(&mut self, x0: i32, y: i32, x1: i32, _y1: i32, blank: Cell) {
        if y < 0 || y >= self.height {
            return;
        }
        let (x0, x1) = (x0.max(0), x1.min(self.width - 1));
        let line = self.row_mut(y);
        for x in x0..=x1 {
            line[x as usize] = blank;
        }
    }

    /// `ESC [ 3 J`: the rows above the window go.
    fn clear_scrollback(&mut self) {
        let (top, _) = self.window_rows();
        if top == 0 {
            return;
        }
        let lines = self.window.3;
        let kept: Vec<Vec<Cell>> = (top..top + lines).map(|y| self.row(y).to_vec()).collect();
        let blank = Cell::blank(self.default_attr);
        for y in 0..self.height {
            let row = self.row_mut(y);
            row.iter_mut().for_each(|c| *c = blank);
        }
        for (i, line) in kept.into_iter().enumerate() {
            *self.row_mut(i as i32) = line;
        }
        self.cursor.1 -= top;
        self.window.1 = 0;
    }

    fn alternate_screen(&mut self, on: bool) {
        if on && self.alternate.is_none() {
            let (top, bottom) = self.window_rows();
            let rows = (top..=bottom).map(|y| self.row(y).to_vec()).collect();
            self.alternate = Some(Saved { rows, cursor: self.cursor });
            let blank = Cell::blank(self.default_attr);
            for y in top..=bottom {
                self.clear_cells(0, y, self.width - 1, y, blank);
            }
            self.move_to(0, 0);
        } else if !on {
            if let Some(saved) = self.alternate.take() {
                let (top, _) = self.window_rows();
                for (i, row) in saved.rows.into_iter().enumerate() {
                    if top + (i as i32) < self.height {
                        *self.row_mut(top + i as i32) = row;
                    }
                }
                self.cursor = saved.cursor;
            }
        }
    }

    /// `ESC [ ... m`: colours and the like.
    fn sgr(&mut self, params: &[Option<u32>]) {
        let params: Vec<u32> = if params.is_empty() { vec![0] } else { params.iter().map(|p| p.unwrap_or(0)).collect() };
        let mut i = 0;
        while i < params.len() {
            let code = params[i];
            match code {
                0 => self.attr = self.default_attr,
                1 => self.attr |= FOREGROUND_INTENSITY,
                22 => self.attr &= !FOREGROUND_INTENSITY,
                4 => self.attr |= COMMON_LVB_UNDERSCORE,
                24 => self.attr &= !COMMON_LVB_UNDERSCORE,
                7 => self.attr |= COMMON_LVB_REVERSE_VIDEO,
                27 => self.attr &= !COMMON_LVB_REVERSE_VIDEO,
                30..=37 => self.set_fg(ansi_to_windows(code - 30), false),
                90..=97 => self.set_fg(ansi_to_windows(code - 90), true),
                39 => self.attr = (self.attr & !0x0F) | (self.default_attr & 0x0F),
                40..=47 => self.set_bg(ansi_to_windows(code - 40), false),
                100..=107 => self.set_bg(ansi_to_windows(code - 100), true),
                49 => self.attr = (self.attr & !0xF0) | (self.default_attr & 0xF0),
                38 | 48 => {
                    let (color, used) = extended_color(&params[i + 1..]);
                    i += used;
                    if let Some(index) = color {
                        let (bits, bright) = (index & 7, index & 8 != 0);
                        if code == 38 {
                            self.set_fg(bits, bright);
                        } else {
                            self.set_bg(bits, bright);
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn set_fg(&mut self, bits: u16, bright: bool) {
        self.attr = (self.attr & !0x0F) | bits | if bright { FOREGROUND_INTENSITY } else { 0 };
    }

    fn set_bg(&mut self, bits: u16, bright: bool) {
        self.attr = (self.attr & !0xF0) | (bits << 4) | if bright { BACKGROUND_INTENSITY } else { 0 };
    }

    fn esc(&mut self, intermediate: u8, last: u8) {
        if intermediate != 0 {
            // Character sets (`ESC ( B`): only one here.
            return;
        }
        let (x, y) = self.cursor;
        let (top, _) = self.window_rows();
        match last {
            b'7' => self.saved = (x, y - top, self.attr),
            b'8' => {
                let (sx, sy, attr) = self.saved;
                self.attr = attr;
                self.move_to(sx, sy);
            }
            b'D' => self.line_feed(),
            b'E' => {
                self.cursor.0 = 0;
                self.line_feed();
            }
            b'M' => {
                let (region_top, region_bottom) = self.margins_abs().unwrap_or(self.window_rows());
                if y == region_top {
                    self.scroll_lines(region_top, region_bottom, -1);
                } else if y > 0 {
                    self.cursor.1 -= 1;
                }
            }
            b'c' => {
                self.attr = self.default_attr;
                self.margins = None;
                self.cursor_visible = true;
                let (top, bottom) = self.window_rows();
                let blank = Cell::blank(self.attr);
                for r in top..=bottom {
                    self.clear_cells(0, r, self.width - 1, r, blank);
                }
                self.move_to(0, 0);
            }
            _ => {}
        }
    }
}

/// ANSI colour numbers (red 1, green 2, blue 4) to Windows' (blue 1,
/// green 2, red 4).
pub fn ansi_to_windows(index: u32) -> u16 {
    let index = index & 7;
    (((index & 1) << 2) | (index & 2) | ((index & 4) >> 2)) as u16
}

/// `38;5;n` or `38;2;r;g;b` after the 38 (or 48): the nearest of the 16
/// console colours (Windows' bits, intensity 8), and how many parameters
/// that took.
fn extended_color(rest: &[u32]) -> (Option<u16>, usize) {
    match rest.first() {
        Some(5) => {
            let Some(&n) = rest.get(1) else { return (None, 1) };
            let color = match n {
                0..=7 => ansi_to_windows(n),
                8..=15 => ansi_to_windows(n - 8) | 8,
                16..=231 => {
                    let n = n - 16;
                    let (r, g, b) = (n / 36, (n / 6) % 6, n % 6);
                    let level = |v: u32| if v == 0 { 0 } else { 55 + v * 40 };
                    nearest(level(r), level(g), level(b))
                }
                _ => {
                    let v = 8 + (n - 232) * 10;
                    nearest(v, v, v)
                }
            };
            (Some(color), 2)
        }
        Some(2) => {
            if rest.len() < 4 {
                return (None, rest.len());
            }
            (Some(nearest(rest[1], rest[2], rest[3])), 4)
        }
        _ => (None, 0),
    }
}

/// The console colour nearest to an RGB colour.
pub fn nearest(r: u32, g: u32, b: u32) -> u16 {
    (0..16u16)
        .min_by_key(|&index| {
            let (pr, pg, pb) = PALETTE[index as usize];
            let d = |a: u32, b: u8| (a as i32 - b as i32).pow(2) as u32;
            d(r, pr) + d(g, pg) + d(b, pb)
        })
        .unwrap_or(7)
}

/// The console's 16 colours, by Windows' colour bits (the Campbell
/// scheme Windows 10 uses).
pub const PALETTE: [(u8, u8, u8); 16] = [
    (12, 12, 12),
    (0, 55, 218),
    (19, 161, 14),
    (58, 150, 221),
    (197, 15, 31),
    (136, 23, 152),
    (193, 156, 0),
    (204, 204, 204),
    (118, 118, 118),
    (59, 120, 255),
    (22, 198, 12),
    (97, 214, 214),
    (231, 72, 86),
    (180, 0, 158),
    (249, 241, 165),
    (242, 242, 242),
];

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn w(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn screen() -> Screen {
        Screen::new(10, 5, 10, 3)
    }

    #[test]
    fn text_wraps_and_lines_feed() {
        let mut s = screen();
        s.write(&w("hello\r\nworld"));
        assert_eq!(s.line_text(0), "hello");
        assert_eq!(s.line_text(1), "world");
        assert_eq!(s.cursor, (5, 1));
        let mut s = screen();
        s.mode &= !ENABLE_VIRTUAL_TERMINAL_PROCESSING;
        s.write(&w("0123456789ab"));
        assert_eq!(s.line_text(0), "0123456789");
        assert_eq!(s.line_text(1), "ab");
        assert_eq!(s.cursor, (2, 1));
    }

    #[test]
    fn a_line_feed_alone_also_returns_unless_asked_not_to() {
        let mut s = screen();
        s.write(&w("ab\ncd"));
        assert_eq!(s.line_text(1), "cd");
        let mut s = screen();
        s.mode |= DISABLE_NEWLINE_AUTO_RETURN;
        s.write(&w("ab\ncd"));
        assert_eq!(s.line_text(1), "  cd");
    }

    #[test]
    fn terminals_wrap_only_when_the_next_character_comes() {
        let mut s = screen();
        s.write(&w("0123456789"));
        assert_eq!(s.cursor, (9, 0), "the cursor waits at the last column");
        s.write(&w("\r\n"));
        assert_eq!(s.cursor, (0, 1), "no empty line in between");
    }

    #[test]
    fn backspace_tab_and_bell() {
        let mut s = screen();
        s.write(&w("ab\x08c\tx\x07"));
        assert_eq!(s.line_text(0), "ac      x");
    }

    #[test]
    fn the_buffer_scrolls_and_the_window_follows_the_cursor() {
        let mut s = screen();
        for line in ["1", "2", "3", "4", "5", "6", "7"] {
            s.write(&w(&format!("{line}\r\n")));
        }
        // Five rows: 1 and 2 have scrolled off; the cursor is on the last.
        assert_eq!(s.scrolled, 3);
        assert_eq!(s.line_text(0), "4");
        assert_eq!(s.line_text(3), "7");
        assert_eq!(s.cursor, (0, 4));
        assert_eq!(s.window, (0, 2, 10, 3), "the window shows the last three rows");
    }

    #[test]
    fn colours_from_sgr() {
        let mut s = screen();
        s.write(&w("\x1b[31mr\x1b[1;42mg\x1b[0md\x1b[94mb\x1b[38;5;2mx\x1b[38;2;255;255;255my\x1b[7mz"));
        let attr = |x: i32| s.cell(x, 0).unwrap().attr;
        assert_eq!(attr(0), FOREGROUND_RED);
        assert_eq!(attr(1), FOREGROUND_RED | FOREGROUND_INTENSITY | (FOREGROUND_GREEN << 4));
        assert_eq!(attr(2), DEFAULT_ATTR);
        assert_eq!(attr(3), FOREGROUND_BLUE | FOREGROUND_INTENSITY);
        assert_eq!(attr(4), FOREGROUND_GREEN);
        assert_eq!(attr(5), 0x0F);
        assert_eq!(attr(6), 0x0F | COMMON_LVB_REVERSE_VIDEO);
    }

    #[test]
    fn cursor_movement_and_erasing() {
        let mut s = screen();
        s.write(&w("abcdefghij\r\nklmnopqrst"));
        s.write(&w("\x1b[1;3H*"));
        assert_eq!(s.line_text(0), "ab*defghij");
        s.write(&w("\x1b[K"));
        assert_eq!(s.line_text(0), "ab*");
        s.write(&w("\x1b[2;5H\x1b[1K"));
        assert_eq!(s.line_text(1), "     pqrst");
        s.write(&w("\x1b[2J"));
        assert_eq!(s.line_text(0), "");
        assert_eq!(s.line_text(1), "");
        s.write(&w("\x1b[2;2Hx\x1b[Ay\x1b[3Cz\x1b[2Dq"));
        assert_eq!(s.line_text(0), "  y  qz");
        assert_eq!(s.line_text(1), " x");
    }

    #[test]
    fn insert_and_delete_characters_and_lines() {
        let mut s = screen();
        s.write(&w("abcdef\x1b[1;2H\x1b[2@"));
        assert_eq!(s.line_text(0), "a  bcdef");
        s.write(&w("\x1b[3P"));
        assert_eq!(s.line_text(0), "acdef");
        let mut s = screen();
        s.write(&w("1\r\n2\r\n3\x1b[1;1H\x1b[L"));
        assert_eq!((s.line_text(0), s.line_text(1), s.line_text(2)), ("".into(), "1".into(), "2".into()));
        s.write(&w("\x1b[2M"));
        assert_eq!((s.line_text(0), s.line_text(1)), ("2".into(), "".into()));
    }

    #[test]
    fn save_restore_and_reports() {
        let mut s = screen();
        s.write(&w("ab\x1b7\x1b[3;5Hc\x1b8d\x1b[6n"));
        assert_eq!(s.line_text(0), "abd");
        assert_eq!(String::from_utf16_lossy(&s.replies), "\x1b[1;4R");
        s.write(&w("\x1b]0;My title\x07"));
        assert_eq!(s.title.as_deref(), Some("My title"));
        s.write(&w("\x1b[?25l"));
        assert!(!s.cursor_visible);
    }

    #[test]
    fn scrolling_region() {
        let mut s = Screen::new(5, 5, 5, 5);
        s.write(&w("a\r\nb\r\nc\r\nd\r\ne"));
        s.write(&w("\x1b[2;4r\x1b[4;1H\n"));
        assert_eq!((0..5).map(|y| s.line_text(y)).collect::<Vec<_>>(), ["a", "c", "d", "", "e"]);
    }

    #[test]
    fn alternate_screen_comes_back() {
        let mut s = screen();
        s.write(&w("main"));
        s.write(&w("\x1b[?1049hother"));
        assert_eq!(s.line_text(0), "other");
        s.write(&w("\x1b[?1049l"));
        assert_eq!(s.line_text(0), "main");
        assert_eq!(s.cursor, (4, 0));
    }

    #[test]
    fn without_vt_escapes_are_shown_as_they_are() {
        let mut s = screen();
        s.mode = ENABLE_PROCESSED_OUTPUT | ENABLE_WRAP_AT_EOL_OUTPUT;
        s.write(&w("\x1b[1m"));
        assert_eq!(s.cell(0, 0).unwrap().ch, 0x1B);
        assert_eq!(s.line_text(0).chars().skip(1).collect::<String>(), "[1m");
    }

    #[test]
    fn fills_and_reads_by_position() {
        let mut s = screen();
        assert_eq!(s.fill_chars(8, 0, b'x' as u16, 4), 4);
        assert_eq!(s.line_text(0), "        xx");
        assert_eq!(s.line_text(1), "xx");
        assert_eq!(s.fill_attrs(0, 4, 0x1F, 100), 10, "up to the end of the buffer");
        assert_eq!(s.read_attrs(0, 4, 2), [0x1F, 0x1F]);
        assert_eq!(s.write_chars_at(0, 2, &w("hey")), 3);
        assert_eq!(String::from_utf16_lossy(&s.read_chars(0, 2, 3)), "hey");
        assert!(s.set_cursor(3, 4));
        assert!(!s.set_cursor(10, 0));
    }

    /// #827: a double-width character takes two cells of a screen buffer.
    /// Each case as Windows Server 2025's console answered it
    /// (10.0.26100.34034; scripts/windows-oracle/oemfit.py's
    /// console-wide.txt, runs 50307884638 for the P lines and 50309333321
    /// for the E lines), there in a buffer of 120 columns, here of 10.
    #[test]
    fn a_double_width_character_takes_two_cells() {
        const HAN: u16 = 0x4E2D;
        const LEAD: u16 = 0x0107;
        const TRAIL: u16 = 0x0207;
        let dots = |s: &mut Screen, y: i32| {
            s.fill_chars(0, y, b'.' as u16, 8);
            s.fill_attrs(0, y, 7, 8);
        };
        // Which characters: the East Asian wide and fullwidth ones and
        // the emoji shown as pictures; not ☺ • € ｡ é or the spaces.
        for wide in [0x1100, 0x2705, 0x3042, HAN, 0xAC00, 0xFF02, 0xFF21, 0xFFE6, 0x3000, 0x231A, 0x2B50, 0xD7A3, 0xFF60] {
            assert!(is_wide(wide), "U+{wide:04X}");
        }
        for narrow in [0x41, 0xE9, 0x263A, 0x2022, 0x20AC, 0xFF61, 0x2000, 0x10FF, 0x1160, 0x303F, 0xFF00, 0xFFE7, 0xD800, 0xFFFF] {
            assert!(!is_wide(narrow), "U+{narrow:04X}");
        }
        assert!(WIDE.windows(2).all(|pair| pair[0].1 < pair[1].0) && WIDE.iter().all(|&(first, last)| first <= last));
        assert_eq!(WIDE.iter().map(|&(first, last)| u32::from(last - first) + 1).sum::<u32>(), 42_179);
        let mut s = screen();
        // "woc 3": WriteConsoleOutputCharacterW of 中 A B over dots writes
        // three characters, in four cells.
        dots(&mut s, 0);
        assert_eq!(s.write_chars_at(0, 0, &[HAN, 0x41, 0x42]), 3);
        // "rcw 5 : 4e2d 0041 0042 002e 002e": six cells read are five
        // characters; "rat": the two halves among the attributes.
        assert_eq!(s.read_chars(0, 0, 6), [HAN, 0x41, 0x42, 0x2E, 0x2E]);
        assert_eq!(s.read_attrs(0, 0, 6), [LEAD, TRAIL, 7, 7, 7, 7]);
        // "row": ReadConsoleOutputW gives the character in both cells.
        let (_, cells) = s.read_rect((0, 0, 2, 0)).unwrap();
        assert_eq!(cells, [Cell { ch: HAN, attr: LEAD }, Cell { ch: HAN, attr: TRAIL }, Cell { ch: 0x41, attr: 7 }]);
        // "rcw1 1 : 0020": the first cell alone reads as a space (the
        // sweep of #781 read just that); "rcw@1 2 : 0020 0041": so does
        // the second cell alone.
        assert_eq!(s.read_chars(0, 0, 1), [0x20]);
        assert_eq!(s.read_chars(1, 0, 2), [0x20, 0x41]);
        assert_eq!(s.line_text(0), "中AB....");
        // "wc 2 3": WriteConsoleW of 中 A leaves the cursor in column 3.
        s.set_cursor(0, 1);
        s.write(&[HAN, 0x41]);
        assert_eq!(s.cursor, (3, 1));
        assert_eq!(s.read_chars(0, 1, 5), [HAN, 0x41, 0x20, 0x20]);
        // "fill 3", "fcw 3 : 4e2d 4e2d 4e2d": three of it fill six cells.
        dots(&mut s, 2);
        assert_eq!(s.fill_chars(0, 2, HAN, 3), 3);
        assert_eq!(s.read_chars(0, 2, 6), [HAN, HAN, HAN]);
        assert_eq!(s.read_chars(0, 2, 8), [HAN, HAN, HAN, 0x2E, 0x2E]);
        // "woa 1", "oaw 4 : 002e 4e2d 002e 002e": alone in column 1.
        dots(&mut s, 3);
        assert_eq!(s.write_chars_at(1, 3, &[HAN]), 1);
        assert_eq!(s.read_chars(0, 3, 5), [0x2E, HAN, 0x2E, 0x2E]);
        // A one-cell character keeps its one cell (☺: "rcw 6").
        assert_eq!(s.write_chars_at(0, 3, &[0x263A, 0x41, 0x42]), 3);
        assert_eq!(s.read_chars(0, 3, 6), [0x263A, 0x41, 0x42, 0x2E, 0x2E, 0x2E]);
        assert_eq!(s.read_attrs(0, 3, 3), [7, 7, 7]);
    }

    /// #827: the edges of a double-width character (console-wide.txt's E
    /// lines, windows-oracle run 50309333321, Windows Server 2025).
    #[test]
    fn a_double_width_character_at_the_edges() {
        const HAN: u16 = 0x4E2D;
        const LEAD: u16 = 0x0107;
        const TRAIL: u16 = 0x0207;
        let mut s = screen();
        let (width, _) = s.size();
        let pair = |s: &mut Screen, y: i32| {
            s.fill_chars(0, y, b'.' as u16, 8);
            s.write_chars_at(0, y, &[HAN, 0x41]);
        };
        // "over-lead rcw 5 : 0078 0020 0041 002e 002e | rat 0007 ...": a
        // character over the first half leaves a space for the second.
        pair(&mut s, 0);
        s.write_chars_at(0, 0, &[0x78]);
        assert_eq!(s.read_chars(0, 0, 5), [0x78, 0x20, 0x41, 0x2E, 0x2E]);
        assert_eq!(s.read_attrs(0, 0, 5), [7; 5]);
        // "over-trail rcw 5 : 0020 0078 0041 002e 002e".
        pair(&mut s, 0);
        s.write_chars_at(1, 0, &[0x78]);
        assert_eq!(s.read_chars(0, 0, 5), [0x20, 0x78, 0x41, 0x2E, 0x2E]);
        assert_eq!(s.read_attrs(0, 0, 5), [7; 5]);
        // "wide-over-trail rcw 4 : 0020 3042 002e 002e | rat 0007 0107 0207".
        pair(&mut s, 0);
        s.write_chars_at(1, 0, &[0x3042]);
        assert_eq!(s.read_chars(0, 0, 5), [0x20, 0x3042, 0x2E, 0x2E]);
        assert_eq!(s.read_attrs(0, 0, 4), [7, LEAD, TRAIL, 7]);
        // "edge-write 2 cursor 3,8": with one column left, WriteConsoleW
        // puts it at the start of the next row; the last cell stays.
        s.clear();
        s.set_cursor(width - 1, 0);
        s.write(&[HAN, 0x42]);
        assert_eq!(s.cursor, (3, 1));
        assert_eq!(s.read_chars(width - 3, 0, 3), [0x20, 0x20, 0x20]);
        assert_eq!((s.read_chars(0, 1, 4), s.read_attrs(0, 1, 4)), (vec![HAN, 0x42, 0x20], vec![LEAD, TRAIL, 7, 7]));
        // "edge2-write 2 cursor 1,10": with two it fits, B goes on.
        s.clear();
        s.set_cursor(width - 2, 0);
        s.write(&[HAN, 0x42]);
        assert_eq!(s.cursor, (1, 1));
        assert_eq!((s.read_chars(width - 3, 0, 3), s.read_attrs(width - 3, 0, 3)), (vec![0x20, HAN], vec![7, LEAD, TRAIL]));
        assert_eq!(s.read_chars(0, 1, 2), [0x42, 0x20]);
        // "edge-woc 2": WriteConsoleOutputCharacterW the same.
        s.clear();
        assert_eq!(s.write_chars_at(width - 1, 0, &[HAN, 0x42]), 2);
        assert_eq!(s.read_chars(width - 3, 0, 3), [0x20, 0x20, 0x20]);
        assert_eq!((s.read_chars(0, 1, 4), s.read_attrs(0, 1, 4)), (vec![HAN, 0x42, 0x20], vec![LEAD, TRAIL, 7, 7]));
        // "edge-fill 2 | end13 rcw 3 : 0020 4e2d 0020 rat 0007 0107 0207
        // 0007 | row14 rcw 3 : 4e2d ...": two from the third-last column.
        s.clear();
        assert_eq!(s.fill_chars(width - 3, 0, HAN, 2), 2);
        assert_eq!((s.read_chars(width - 4, 0, 4), s.read_attrs(width - 4, 0, 4)), (vec![0x20, HAN, 0x20], vec![7, LEAD, TRAIL, 7]));
        assert_eq!(s.read_attrs(0, 1, 4), [LEAD, TRAIL, 7, 7]);
        // No room past the buffer's end: what fits.
        let (_, height) = s.size();
        assert_eq!(s.write_chars_at(width - 1, height - 1, &[HAN]), 0);
        assert_eq!(s.fill_chars(width - 3, height - 1, HAN, 5), 1);
        // "attr-write rat 011e 021e 001e", "attr-fill rat 012f 022f 002f":
        // attributes written over the pair change its colours only;
        // "attr-lvb rat 001e 001e 001e": they make no halves.
        s.clear();
        pair(&mut s, 0);
        s.write_attrs_at(0, 0, &[0x1E, 0x1E, 0x1E]);
        assert_eq!(s.read_attrs(0, 0, 4), [0x011E, 0x021E, 0x1E, 7]);
        assert_eq!(s.read_chars(0, 0, 4), [HAN, 0x41, 0x2E]);
        s.fill_attrs(0, 0, 0x2F, 3);
        assert_eq!(s.read_attrs(0, 0, 4), [0x012F, 0x022F, 0x2F, 7]);
        s.write_attrs_at(3, 0, &[0x031E, 0x011E, 0x021E]);
        assert_eq!(s.read_attrs(3, 0, 3), [0x1E, 0x1E, 0x1E]);
        assert_eq!(s.read_chars(3, 0, 3), [0x2E, 0x2E, 0x2E]);
        // WriteConsoleOutputW: "woutw-plain rcw 5 : 4e2d 0041 0042 002e
        // 002e": without the halves' attributes it is one cell;
        // "woutw-halves rcw 4 : 4e2d 0042 ...": with them, two;
        // "woutw-narrow row 0041:0107 0041:0207 0043:0007": the second
        // half shows the first's character.
        let rect = |s: &mut Screen, y: i32, cells: [(u16, u16); 3]| {
            s.fill_chars(0, y, b'.' as u16, 8);
            s.fill_attrs(0, y, 7, 8);
            let cells = cells.map(|(ch, attr)| Cell { ch, attr });
            assert_eq!(s.write_rect(&cells, (3, 1), (0, 0), (0, y, 2, y)), Some((0, y, 2, y)));
        };
        rect(&mut s, 1, [(HAN, 7), (0x41, 7), (0x42, 7)]);
        assert_eq!(s.read_chars(0, 1, 5), [HAN, 0x41, 0x42, 0x2E, 0x2E]);
        assert_eq!(s.read_attrs(0, 1, 3), [7, 7, 7]);
        rect(&mut s, 2, [(HAN, LEAD), (HAN, TRAIL), (0x42, 7)]);
        assert_eq!(s.read_chars(0, 2, 5), [HAN, 0x42, 0x2E, 0x2E]);
        rect(&mut s, 3, [(0x41, LEAD), (0x42, TRAIL), (0x43, 7)]);
        assert_eq!(s.read_chars(0, 3, 5), [0x41, 0x43, 0x2E, 0x2E]);
        let (_, cells) = s.read_rect((0, 3, 2, 3)).unwrap();
        assert_eq!(cells, [Cell { ch: 0x41, attr: LEAD }, Cell { ch: 0x41, attr: TRAIL }, Cell { ch: 0x43, attr: 7 }]);
    }

    #[test]
    fn rectangles_and_scrolling_them() {
        let mut s = screen();
        s.write(&w("abc\r\ndef"));
        let (rect, cells) = s.read_rect((0, 0, 1, 1)).unwrap();
        assert_eq!(rect, (0, 0, 1, 1));
        assert_eq!(cells.iter().map(|c| c.ch as u8 as char).collect::<String>(), "abde");
        s.write_rect(&cells, (2, 2), (0, 0), (5, 3, 9, 4));
        assert_eq!(s.line_text(3), "     ab");
        assert_eq!(s.line_text(4), "     de");
        // Move the first two rows down one; the first is filled.
        assert!(s.scroll_rect((0, 0, 9, 1), None, (0, 1), Cell::blank(7)));
        assert_eq!((s.line_text(0), s.line_text(1), s.line_text(2)), ("".into(), "abc".into(), "def".into()));
    }

    #[test]
    fn resizing_keeps_the_text() {
        let mut s = screen();
        s.write(&w("abc\r\ndef"));
        assert!(s.resize(20, 10));
        assert_eq!(s.size(), (20, 10));
        assert_eq!(s.line_text(1), "def");
        assert!(!s.resize(5, 10), "never narrower than the window");
        // #350: each side up to 32766, but not 4 GiB of cells.
        let mut big = screen();
        assert!(!big.resize(32766, 32766));
        assert!(big.resize(512, 32766));
        s.fit_window(4, 2);
        assert_eq!(s.size(), (4, 10));
        assert_eq!(s.window, (0, 0, 4, 2));
        assert_eq!(s.line_text(0), "abc");
    }

    #[test]
    fn nearest_colours() {
        assert_eq!(nearest(200, 10, 30), 4);
        assert_eq!(nearest(240, 70, 90), 12);
        assert_eq!(nearest(0, 0, 0), 0);
        assert_eq!(ansi_to_windows(1), FOREGROUND_RED);
        assert_eq!(ansi_to_windows(4), FOREGROUND_BLUE);
        assert_eq!(ansi_to_windows(3), FOREGROUND_RED | FOREGROUND_GREEN);
    }
}
