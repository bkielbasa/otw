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
/// same list on Server 2022 20348, run 50303745427), #827. Those outside
/// the plane are `WIDE_ASTRAL`.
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

/// The characters outside the Basic Multilingual Plane that Windows'
/// console gives two cells (a surrogate pair is one character there, in
/// one cell or two): Tangut, Khitan and Nushu, the kana supplements, the
/// emoji shown as pictures, and the ideographs of planes 2 and 3.
/// Measured on Windows Server 2025 (10.0.26100.34034, windows-oracle run
/// 50471533257, console-wide.txt's V lines: each of U+10000 to U+1FFFF
/// written to a screen buffer and its first cell's attribute read back;
/// of planes 2 and 3 every 64th and their last ones, every one of them
/// two cells but the two noncharacters ending each plane; of the planes
/// above every 1024th, none), #837.
const WIDE_ASTRAL: [(u32, u32); 63] = [
    (0x16FE0, 0x16FE3), (0x16FF0, 0x16FF1), (0x17000, 0x187F7), (0x18800, 0x18CD5), (0x18CFF, 0x18D08), (0x1AFF0, 0x1AFF3),
    (0x1AFF5, 0x1AFFB), (0x1AFFD, 0x1AFFE), (0x1B000, 0x1B122), (0x1B132, 0x1B132), (0x1B150, 0x1B152), (0x1B155, 0x1B155),
    (0x1B164, 0x1B167), (0x1B170, 0x1B2FB), (0x1D300, 0x1D356), (0x1D360, 0x1D376), (0x1F004, 0x1F004), (0x1F0CF, 0x1F0CF),
    (0x1F18E, 0x1F18E), (0x1F191, 0x1F19A), (0x1F200, 0x1F202), (0x1F210, 0x1F23B), (0x1F240, 0x1F248), (0x1F250, 0x1F251),
    (0x1F260, 0x1F265), (0x1F300, 0x1F320), (0x1F32D, 0x1F335), (0x1F337, 0x1F37C), (0x1F37E, 0x1F393), (0x1F3A0, 0x1F3CA),
    (0x1F3CF, 0x1F3D3), (0x1F3E0, 0x1F3F0), (0x1F3F4, 0x1F3F4), (0x1F3F8, 0x1F43E), (0x1F440, 0x1F440), (0x1F442, 0x1F4FC),
    (0x1F4FF, 0x1F53D), (0x1F54B, 0x1F54E), (0x1F550, 0x1F567), (0x1F57A, 0x1F57A), (0x1F595, 0x1F596), (0x1F5A4, 0x1F5A4),
    (0x1F5FB, 0x1F64F), (0x1F680, 0x1F6C5), (0x1F6CC, 0x1F6CC), (0x1F6D0, 0x1F6D2), (0x1F6D5, 0x1F6D7), (0x1F6DC, 0x1F6DF),
    (0x1F6EB, 0x1F6EC), (0x1F6F4, 0x1F6FC), (0x1F7E0, 0x1F7EB), (0x1F7F0, 0x1F7F0), (0x1F90C, 0x1F93A), (0x1F93C, 0x1F945),
    (0x1F947, 0x1F9FF), (0x1FA70, 0x1FA7C), (0x1FA80, 0x1FA89), (0x1FA8F, 0x1FAC6), (0x1FACE, 0x1FADC), (0x1FADF, 0x1FAE9),
    (0x1FAF0, 0x1FAF8), (0x20000, 0x2FFFD), (0x30000, 0x3FFFD),
];

/// Whether the console gives the character `code` two cells (`WIDE`,
/// `WIDE_ASTRAL`).
pub fn is_wide(code: u32) -> bool {
    let within = |first: u32, last: u32| if code < first { core::cmp::Ordering::Greater } else if code > last { core::cmp::Ordering::Less } else { core::cmp::Ordering::Equal };
    if code > 0xFFFF {
        return WIDE_ASTRAL.binary_search_by(|&(first, last)| within(first, last)).is_ok();
    }
    code >= u32::from(WIDE[0].0) && WIDE.binary_search_by(|&(first, last)| within(u32::from(first), u32::from(last))).is_ok()
}

/// The character of a surrogate pair.
fn pair_code(high: u16, low: u16) -> u32 {
    0x10000 + ((u32::from(high) - 0xD800) << 10) + (u32::from(low) - 0xDC00)
}

/// The characters of UTF-16 text, each with how many units it took: a
/// surrogate pair is one character, a surrogate alone is `lone` of it.
fn codes(text: &[u16], lone: impl Fn(u16) -> u32) -> Vec<(u32, usize)> {
    let mut out = Vec::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let unit = text[index];
        match text.get(index + 1) {
            Some(&low) if (0xD800..=0xDBFF).contains(&unit) && (0xDC00..=0xDFFF).contains(&low) => {
                out.push((pair_code(unit, low), 2));
                index += 2;
            }
            _ => {
                out.push((if (0xD800..=0xDFFF).contains(&unit) { lone(unit) } else { u32::from(unit) }, 1));
                index += 1;
            }
        }
    }
    out
}

/// One character of the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    /// The character's UTF-16 unit; the first of the two when it is
    /// outside the Basic Multilingual Plane (`low`).
    pub ch: u16,
    pub attr: u16,
    /// The second unit of a character outside the Basic Multilingual
    /// Plane (a surrogate pair is one character of the grid, as in
    /// Windows' console, #837); 0 for any other.
    pub low: u16,
}

impl Cell {
    pub fn new(ch: u16, attr: u16) -> Self {
        Self { ch, attr, low: 0 }
    }

    pub fn blank(attr: u16) -> Self {
        Self::new(b' ' as u16, attr)
    }

    /// The cell's character.
    pub fn code(&self) -> u32 {
        if self.low != 0 { pair_code(self.ch, self.low) } else { u32::from(self.ch) }
    }

    /// The unit the reads give for the cell (ReadConsoleOutput,
    /// ReadConsoleOutputCharacter): U+FFFD for a character outside the
    /// Basic Multilingual Plane, which they have one unit for and no
    /// more. Measured on Windows Server 2025 (windows-oracle run
    /// 50469959640, console-wide.txt's S lines: "rcw 7 : fffd 0041 0042",
    /// "row fffd:0107 fffd:0207 0041:0007"), #837.
    pub fn unit(&self) -> u16 {
        if self.low != 0 { 0xFFFD } else { self.ch }
    }

    fn set_code(&mut self, code: u32) {
        (self.ch, self.low) = if code > 0xFFFF { (0xD800 + ((code - 0x10000) >> 10) as u16, 0xDC00 + ((code - 0x10000) & 0x3FF) as u16) } else { (code as u16, 0) };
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
/// console-wide.txt: rcw, rcw1, rcw@1), #827. A character outside the
/// Basic Multilingual Plane reads as U+FFFD (`Cell::unit`).
pub fn cells_text(cells: &[Cell]) -> Vec<u16> {
    cells_units(cells, false)
}

/// The text of `cells` as the console itself has it (a copied
/// selection, a line of the screen): as `cells_text`, but a character
/// outside the Basic Multilingual Plane is its surrogate pair.
pub fn cells_shown(cells: &[Cell]) -> Vec<u16> {
    cells_units(cells, true)
}

fn cells_units(cells: &[Cell], pairs: bool) -> Vec<u16> {
    let mut out = Vec::with_capacity(cells.len());
    let mut index = 0;
    while index < cells.len() {
        let cell = cells[index];
        let whole = cell.leading() && cells.get(index + 1).is_some_and(Cell::trailing);
        if !whole && cell.attr & LVB_HALVES != 0 {
            out.push(b' ' as u16);
        } else if pairs && cell.low != 0 {
            out.extend_from_slice(&[cell.ch, cell.low]);
        } else {
            out.push(cell.unit());
        }
        index += if whole { 2 } else { 1 };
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
    /// The first unit of a surrogate pair written, waiting for the second
    /// (within one write).
    high: Option<u16>,
    /// The column where the characters now being written began: where
    /// the cursor goes back to at the end of a row that does not wrap
    /// (`print_code`).
    run_start: i32,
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
            high: None,
            run_start: 0,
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
        String::from_utf16_lossy(&cells_shown(self.row(y))).trim_end().to_string()
    }

    // ── Writing ──

    /// Write text as WriteConsole does, in the output mode.
    pub fn write(&mut self, text: &[u16]) {
        let vt = self.mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0;
        let processed = self.mode & ENABLE_PROCESSED_OUTPUT != 0;
        self.run_start = self.cursor.0;
        for &c in text {
            if !(0xDC00..=0xDFFF).contains(&c) {
                self.lone_high();
            }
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
        self.lone_high();
        self.follow_cursor();
        self.changed();
    }

    /// The first unit of a surrogate pair whose second did not come: a
    /// character of its own, kept as it is ("S 437 lone-high wc 2 cursor
    /// 2 | rcw d83d 0041", windows-oracle run 50469959640; #837).
    fn lone_high(&mut self) {
        if let Some(high) = self.high.take() {
            self.print_code(u32::from(high));
        }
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
            _ => return self.print(c),
        }
        self.run_start = self.cursor.0;
    }

    /// A unit to show at the cursor. A surrogate pair is one character
    /// (in one cell or two, `is_wide`): "S 437 emoji wc 3 cursor 3 | row
    /// fffd:0107 fffd:0207 0041:0007", "S 437 deseret wc 3 cursor 2"
    /// (windows-oracle run 50469959640; #837).
    fn print(&mut self, c: u16) {
        if let Some(high) = self.high.take() {
            if (0xDC00..=0xDFFF).contains(&c) {
                return self.print_code(pair_code(high, c));
            }
            self.print_code(u32::from(high));
        }
        if (0xD800..=0xDBFF).contains(&c) {
            self.high = Some(c);
            return;
        }
        self.print_code(u32::from(c));
    }

    /// The character `c` at the cursor, which moves on. At the end of a
    /// row that does not wrap (ENABLE_WRAP_AT_EOL_OUTPUT off) the cursor
    /// stays in the last column when the terminal's sequences are on
    /// (the last column is written over), and without them goes back to
    /// the column where the characters being written began (after the
    /// last control character, or where the write started), so the rest
    /// is written over them: ten digits from six columns before the end
    /// leave "6789" and then "45" there. As measured on Windows Server
    /// 2025 (windows-oracle runs 50470889578 and 50471533257,
    /// console-wide.txt's "W 1" and "W 5" lines: long, two-calls,
    /// backspace, narrow-two), #837.
    fn print_code(&mut self, c: u32) {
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
            if self.mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING == 0 {
                self.cursor.0 = self.run_start.clamp(0, self.width - 1);
            }
        } else if self.mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0 {
            self.wrap_pending = true;
        } else {
            self.cursor.0 = 0;
            self.line_feed();
        }
    }

    /// A double-width character at the cursor: its two cells, the cursor
    /// two on. With one column left in the row, that last cell becomes a
    /// space (in the colours written with) and the character goes to the
    /// start of the next row, as Windows writes it (console-wide.txt's
    /// edge-write, windows-oracle run 50309333321, #827; its pad-write
    /// "end row ... 0020:001e | next row 4e2d:011e 4e2d:021e", run
    /// 50471533257, #837). When the console does not wrap (the W lines
    /// of runs 50470889578 and 50471533257):
    /// - with the terminal's sequences on, the character with one column
    ///   left is not written at all (the last cell is a space all the
    ///   same), and after one that fills the row's last two cells the
    ///   cursor stays in the last column;
    /// - without them the cursor goes back to where the characters being
    ///   written began (`print_code`), also for the character with one
    ///   column left, which is then written there. When that is the last
    ///   column itself, the call did not return on Windows (not within
    ///   the minutes four runs gave it; scripts/windows-oracle/notes/compose.md):
    ///   here the character is dropped.
    fn print_wide(&mut self, c: u32) {
        let wraps = self.mode & ENABLE_WRAP_AT_EOL_OUTPUT != 0;
        let vt = self.mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0;
        let attr = self.attr & !LVB_HALVES;
        if self.cursor.0 + 1 >= self.width {
            let (x, y) = self.cursor;
            self.put(x, y, u32::from(b' '), Some(attr));
            if wraps {
                self.cursor.0 = 0;
                self.line_feed();
            } else if vt || self.run_start + 1 >= self.width {
                return;
            } else {
                self.cursor.0 = self.run_start.max(0);
            }
        }
        let (x, y) = self.cursor;
        self.put_wide(x, y, c, Some(attr));
        if x + 2 < self.width {
            self.cursor.0 = x + 2;
        } else if !wraps {
            self.cursor.0 = if vt { self.width - 1 } else { self.run_start.clamp(0, self.width - 1) };
        } else if vt {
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
    fn put(&mut self, x: i32, y: i32, ch: u32, attr: Option<u16>) {
        if !self.contains(x, y) {
            return;
        }
        self.split_pair(x, y);
        let cell = &mut self.row_mut(y)[x as usize];
        cell.set_code(ch);
        cell.attr = attr.unwrap_or(cell.attr) & !LVB_HALVES;
    }

    /// Put the double-width character `ch` in the cells (x, y) and
    /// (x + 1, y), which the row must have.
    fn put_wide(&mut self, x: i32, y: i32, ch: u32, attr: Option<u16>) {
        if !self.contains(x, y) || !self.contains(x + 1, y) {
            return;
        }
        self.split_pair(x, y);
        self.split_pair(x + 1, y);
        let row = self.row_mut(y);
        for (at, half) in [(x as usize, COMMON_LVB_LEADING_BYTE), (x as usize + 1, COMMON_LVB_TRAILING_BYTE)] {
            let cell = &mut row[at];
            cell.set_code(ch);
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
            row[index].set_code(u32::from(b' '));
            row[index].attr &= !LVB_HALVES;
        }
    }

    /// Put `cell`, one of a run of cells given or moved together (a
    /// rectangle written, scrolled, or shifted by an inserted or deleted
    /// character), in (x, y); `first`: the run's first cell in its row.
    /// As Windows' console does it, cell after cell (console-wide.txt's
    /// H, R and C lines, windows-oracle runs 50469959640, 50470889578
    /// and 50471533257; #837):
    /// - the first half of a double-width character puts the whole
    ///   character in (x, y) and the cell after it, whatever the run has
    ///   next. A second half next is that cell already (its character is
    ///   not looked at); anything else written there leaves a space in
    ///   (x, y), as writing over half a character always does. So a
    ///   first half that ends a run takes a cell beyond it, and one
    ///   followed by a plain cell is a space;
    /// - a second half that begins the run puts the whole character in
    ///   the cell before (x, y) and (x, y) (what was before is written
    ///   over), or is a space in column 0; anywhere else in the run it
    ///   is skipped, and the cell keeps what it had;
    /// - in the row's last column a first half is a space, and with
    ///   `wraps` (a rectangle written) the character goes to the start
    ///   of the next row;
    /// - any other cell is kept as given, a double-width character in
    ///   one cell too.
    fn place(&mut self, x: i32, y: i32, cell: Cell, first: bool, wraps: bool) {
        let attr = Some(cell.attr & !LVB_HALVES);
        if cell.attr & COMMON_LVB_LEADING_BYTE != 0 {
            if x + 1 < self.width {
                self.put_wide(x, y, cell.code(), attr);
            } else {
                self.put(x, y, u32::from(b' '), attr);
                if wraps && self.width >= 2 {
                    self.put_wide(0, y + 1, cell.code(), attr);
                }
            }
        } else if cell.attr & COMMON_LVB_TRAILING_BYTE != 0 {
            if !first {
            } else if x == 0 {
                self.put(x, y, u32::from(b' '), attr);
            } else {
                self.put_wide(x - 1, y, cell.code(), attr);
            }
        } else {
            self.put(x, y, cell.code(), attr);
        }
    }

    /// Fill the cells x0..=x1 of row `y` with `fill` (what a scrolled
    /// rectangle leaves): a double-width character as many times as it
    /// fits, a space in a cell left over ("R fill-wide", "R fill-wide1",
    /// windows-oracle run 50469959640); the halves' attributes are not
    /// for the fill to say ("R fill-lvb").
    fn fill_run(&mut self, y: i32, x0: i32, x1: i32, fill: Cell) {
        let attr = Some(fill.attr & !LVB_HALVES);
        let wide = is_wide(fill.code()) && self.width >= 2;
        let mut x = x0;
        while x <= x1 {
            if wide && x < x1 {
                self.put_wide(x, y, fill.code(), attr);
                x += 2;
            } else {
                self.put(x, y, if wide { u32::from(b' ') } else { fill.code() }, attr);
                x += 1;
            }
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

    /// Put `text` (characters, each with what it counts for) in the cells
    /// from (x, y) on, row after row, the cells' colours kept: the sum of
    /// what the characters that went in count for. A double-width one
    /// takes two cells, and the start of the next row when one column is
    /// left, which then becomes a space (console-wide.txt's woc, fill,
    /// edge-woc and edge-fill, windows-oracle runs 50307884638 and
    /// 50309333321, #827; "H pad-woc ... end row 002e:002f 002e:002f
    /// 002e:002f 0020:002f", run 50471533257, #837).
    fn put_text(&mut self, x: i32, y: i32, text: impl Iterator<Item = (u32, usize)>) -> usize {
        if !self.contains(x, y) {
            return 0;
        }
        let mut at = Some((x, y));
        let mut written = 0;
        for (ch, counts) in text {
            let Some((mut cx, mut cy)) = at else { break };
            if is_wide(ch) && self.width >= 2 {
                if cx + 1 >= self.width {
                    if cy + 1 >= self.height {
                        break;
                    }
                    self.put(cx, cy, u32::from(b' '), None);
                    (cx, cy) = (0, cy + 1);
                }
                self.put_wide(cx, cy, ch, None);
                at = self.next_cell(cx + 1, cy);
            } else {
                self.put(cx, cy, ch, None);
                at = self.next_cell(cx, cy);
            }
            written += counts;
        }
        self.changed();
        written
    }

    /// Write characters as they are (no control characters, no sequences),
    /// moving the cursor: the echo of what is typed.
    pub fn write_plain(&mut self, text: &[u16]) {
        self.run_start = self.cursor.0;
        for &c in text {
            if !(0xDC00..=0xDFFF).contains(&c) {
                self.lone_high();
            }
            self.print(c);
        }
        self.lone_high();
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
        self.put_text(x, y, core::iter::repeat((u32::from(ch), 1)).take(count))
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

    /// WriteConsoleOutputCharacterW: how many units were written. A
    /// surrogate pair is one character, in one cell or two, and counts
    /// for two; a surrogate alone becomes U+FFFD ("S 437 emoji woc 4 |
    /// ... row fffd:0107 fffd:0207 0041:0007 0042:0007", "S 437 lone-high
    /// woc 3 | rcw 8 : fffd 0041 0042", windows-oracle run 50469959640;
    /// #837).
    pub fn write_chars_at(&mut self, x: i32, y: i32, text: &[u16]) -> usize {
        self.put_text(x, y, codes(text, |_| 0xFFFD).into_iter())
    }

    /// Characters put in the cells from (x, y) on, each counting for
    /// what it says (WriteConsoleOutputCharacterA): the sum for those
    /// that went in.
    pub fn write_codes_at(&mut self, x: i32, y: i32, text: &[(u32, usize)]) -> usize {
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
    /// `from` goes to `rect`. The rectangle actually written. The cells
    /// of a row go in one after the other (`place`): a leading and a
    /// trailing cell side by side are one double-width character, the
    /// leading one's; a double-width character in a cell without those
    /// attributes stays in its one cell (console-wide.txt's woutw-plain,
    /// woutw-halves and woutw-narrow, windows-oracle run 50309333321,
    /// #827); halves that do not pair up are spaces, skipped, or a whole
    /// character beside the rectangle (the H lines of runs 50470889578
    /// and 50471533257, #837).
    pub fn write_rect(&mut self, cells: &[Cell], size: (i32, i32), from: (i32, i32), rect: (i32, i32, i32, i32)) -> Option<(i32, i32, i32, i32)> {
        let (left, top, right, bottom) = self.clip(rect)?;
        let right = right.min(left + size.0 - from.0 - 1);
        let bottom = bottom.min(top + size.1 - from.1 - 1);
        for y in top..=bottom {
            for x in left..=right {
                let (sx, sy) = (from.0 + x - rect.0.max(left), from.1 + y - rect.1.max(top));
                if let Some(cell) = cells.get((sy * size.0 + sx) as usize) {
                    self.place(x, y, *cell, x == left, true);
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
    /// filled with `fill`. A rectangle that cuts a double-width
    /// character in half moves the half as `place` puts it: the half
    /// left behind is a space, a second half moved alone takes the cell
    /// before it too, a first half moved alone the cell after it (also
    /// beyond `clip`), as measured on Windows (console-wide.txt's R
    /// lines, windows-oracle run 50469959640; #837).
    pub fn scroll_rect(&mut self, source: (i32, i32, i32, i32), clip: Option<(i32, i32, i32, i32)>, dest: (i32, i32), fill: Cell) -> bool {
        let Some(src) = self.clip(source) else { return false };
        let clip = match clip {
            Some(c) => match self.clip(c) {
                Some(c) => c,
                None => return true,
            },
            None => (0, 0, self.width - 1, self.height - 1),
        };
        // A clip rectangle the source has no cell in: nothing is done,
        // though the destination be inside it ("L scroll-plain-apart 1
        // error 0 | ... row 0041 0042 0043 0044 002e ...", "L
        // scroll-clip-from10", "L scroll-clip-one", windows-oracle run
        // 50482772179; #935).
        if src.0.max(clip.0) > src.2.min(clip.2) || src.1.max(clip.1) > src.3.min(clip.3) {
            return true;
        }
        let (_, cells) = self.read_rect(src).unwrap_or_default();
        let w = src.2 - src.0 + 1;
        let inside = |x: i32, y: i32| x >= clip.0 && x <= clip.2 && y >= clip.1 && y <= clip.3;
        let (dx, dy) = (dest.0 - src.0, dest.1 - src.1);
        // What the source leaves (and is not written over) is filled.
        for y in src.1.max(clip.1)..=src.3.min(clip.3) {
            self.fill_run(y, src.0.max(clip.0), src.2.min(clip.2), fill);
        }
        let mut row = None;
        for (i, cell) in cells.iter().enumerate() {
            let (x, y) = (src.0 + i as i32 % w + dx, src.1 + i as i32 / w + dy);
            if !self.contains(x, y) {
                continue;
            }
            let first = row != Some(y);
            row = Some(y);
            // A double-width character with either half inside the clip
            // rectangle is written whole, the other half outside it ("L
            // scroll-clip-12 ... 0042:0007 4e2d:0107 4e2d:0207 002e", "L
            // scroll-clip-left2 ... row 0020:0007 4e2d:0107 4e2d:0207",
            // #935).
            let other = match cell.attr & LVB_HALVES {
                COMMON_LVB_LEADING_BYTE => x + 1,
                COMMON_LVB_TRAILING_BYTE => x - 1,
                _ => x,
            };
            if inside(x, y) || inside(other, y) {
                self.place(x, y, *cell, first, false);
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

    /// A pseudoconsole's buffer: as large as its window, `columns` x
    /// `lines`, nothing above it (#2230). Rows go from the top only as far
    /// as the cursor's needs them to.
    pub fn fit_buffer(&mut self, columns: i32, lines: i32) {
        let columns = columns.clamp(1, 32766);
        let lines = lines.clamp(1, CELLS_LARGEST as i32 / columns).min(32766);
        let blank = Cell::blank(self.default_attr);
        let fit = |row: &mut Vec<Cell>| row.resize(columns as usize, blank);
        let drop = (self.cursor.1 - lines + 1).max(0);
        let mut rows: Vec<Vec<Cell>> = (drop..self.height).take(lines as usize).map(|y| self.row(y).to_vec()).collect();
        rows.resize(lines as usize, Vec::new());
        rows.iter_mut().for_each(fit);
        if let Some(saved) = &mut self.alternate {
            saved.rows.truncate(lines as usize);
            saved.rows.iter_mut().for_each(fit);
            saved.cursor = (saved.cursor.0.min(columns - 1), saved.cursor.1.min(lines - 1));
        }
        self.rows = rows;
        self.first = 0;
        (self.width, self.height) = (columns, lines);
        self.cursor = (self.cursor.0.min(columns - 1), (self.cursor.1 - drop).max(0));
        self.window = (0, 0, columns, lines);
        self.margins = None;
        self.wrap_pending = false;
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
                // The cells from the cursor on move right or left, as a
                // run of cells (`place`): a double-width character cut
                // in half by it is spaces, or moves a cell ("C ich-trail",
                // "C dch-mid", "C ich-end", windows-oracle run
                // 50469959640; #837).
                let n = p(0, 1).min(self.width - x);
                let attr = Some(self.attr_for_blank());
                let cells = self.row(y).to_vec();
                let (from, to, blanks) = if last == b'@' { (x, x + n, x..x + n) } else { (x + n, x, self.width - n..self.width) };
                let count = (self.width - from.max(to)) as usize;
                for (i, cell) in cells[from as usize..from as usize + count].iter().enumerate() {
                    self.place(to + i as i32, y, *cell, i == 0, false);
                }
                for at in blanks {
                    self.put(at, y, u32::from(b' '), attr);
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
        // (Half a double-width character erased: its other half is a
        // space too: "C ech-trail", "C el1-lead", windows-oracle run
        // 50469959640; #837.)
        let (x0, x1) = (x0.max(0), x1.min(self.width - 1));
        for x in x0..=x1 {
            self.put(x, y, u32::from(blank.ch), Some(blank.attr));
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
        for wide in [0x1100, 0x2705, 0x3042, u32::from(HAN), 0xAC00, 0xFF02, 0xFF21, 0xFFE6, 0x3000, 0x231A, 0x2B50, 0xD7A3, 0xFF60] {
            assert!(is_wide(wide), "U+{wide:04X}");
        }
        // Outside the plane (#837): the emoji shown as pictures and the
        // ideographs of planes 2 and 3; not Deseret, the musical symbols
        // or a plane's last two code points.
        for wide in [0x1F600, 0x1F004, 0x16FE0, 0x1B000, 0x20000, 0x2A6DF, 0x2FFFD, 0x30000, 0x3FFFD] {
            assert!(is_wide(wide), "U+{wide:04X}");
        }
        for narrow in [0x10000, 0x10400, 0x1D11E, 0x1F000, 0x1F5FA, 0x1FFFF, 0x2FFFE, 0x3FFFF, 0x40000, 0xE0001, 0x10FFFF] {
            assert!(!is_wide(narrow), "U+{narrow:04X}");
        }
        assert!(WIDE_ASTRAL.windows(2).all(|pair| pair[0].1 < pair[1].0) && WIDE_ASTRAL.iter().all(|&(first, last)| first <= last && first > 0xFFFF));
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
        assert_eq!(cells, [Cell::new(HAN, LEAD), Cell::new(HAN, TRAIL), Cell::new(0x41, 7)]);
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
        // puts it at the start of the next row; the last cell is a space.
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
            let cells = cells.map(|(ch, attr)| Cell::new(ch, attr));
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
        assert_eq!(cells, [Cell::new(0x41, LEAD), Cell::new(0x41, TRAIL), Cell::new(0x43, 7)]);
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

    /// #836, #837, #934: what Windows' console did with each of the probe's
    /// calls (testdata/console-cells-windows.txt, windows-oracle run
    /// 50482772179, Windows Server 2025): the same calls made here, in a
    /// buffer of the same size, give the same lines. `Probe` is the
    /// probe's helpers (scripts/windows-oracle/oemfit.py,
    /// console_wide_file), the A functions as console/mod.rs makes them
    /// of the code page's functions.
    struct Probe {
        s: Screen,
        cp: u32,
        next_row: i32,
        pending: Vec<u8>,
        lines: Vec<String>,
    }

    impl Probe {
        const WIDTH: i32 = 110;

        fn hex(units: &[u16]) -> String {
            format!("{} : {}", units.len(), units.iter().map(|u| format!("{u:04x}")).collect::<Vec<_>>().join(" "))
        }

        /// A row of dots of its own (and the row after it).
        fn fresh(&mut self) -> i32 {
            let y = self.next_row;
            self.next_row = if y + 3 < 30 { y + 1 } else { 20 };
            self.s.fill_chars(0, y, 0x2E, 2 * Self::WIDTH as usize);
            self.s.fill_attrs(0, y, 7, 2 * Self::WIDTH as usize);
            y
        }

        fn read_w(&self, x: i32, y: i32, count: usize) -> String {
            Self::hex(&self.s.read_chars(x, y, count))
        }

        fn read_a(&self, x: i32, y: i32, count: usize) -> String {
            let cells = self.s.read_attrs(x, y, count).len();
            let bytes = super::super::codepage::encode_cells(self.cp, &self.s.read_chars(x, y, count), cells);
            format!("{} : {}", bytes.len(), bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "))
        }

        fn rect(&self, wide: bool, x: i32, y: i32, count: i32) -> String {
            let (_, cells) = self.s.read_rect((x, y, x + count - 1, y)).unwrap();
            match wide {
                true => cells.iter().map(|c| format!("{:04x}:{:04x}", c.unit(), c.attr)).collect::<Vec<_>>().join(" "),
                false => super::super::codepage::encode_rect_row(self.cp, &cells).iter().map(|(byte, attr)| format!("{byte:02x}:{attr:04x}")).collect::<Vec<_>>().join(" "),
            }
        }

        fn read_rect_a(&self, y: i32, count: i32) -> String {
            self.read_rect_at(false, 0, y, count)
        }

        /// ReadConsoleOutputW (or A) of `count` cells from (x, y).
        fn read_rect_at(&self, wide: bool, x: i32, y: i32, count: i32) -> String {
            format!("{x},{y},{},{y} : {}", x + count - 1, self.rect(wide, x, y, count))
        }

        fn cursor(&self) -> String {
            format!("{},{}", self.s.cursor.0, self.s.cursor.1)
        }

        /// WriteConsoleA at the cursor: what it says it wrote.
        fn write_a(&mut self, bytes: &[u8]) -> usize {
            let (units, written) = super::super::codepage::decode_written(self.cp, bytes, &mut self.pending);
            self.s.write(&units);
            written
        }

        /// WriteConsoleOutputCharacterA at (x, y).
        fn woca(&mut self, bytes: &[u8], x: i32, y: i32) -> usize {
            self.s.write_codes_at(x, y, &super::super::codepage::decode_counted(self.cp, bytes))
        }

        /// The bytes WideCharToMultiByte gives `unit` in the code page.
        fn bytes_of(&self, unit: u16) -> Vec<u8> {
            crate::win32::unicode::wide_to_multibyte(self.cp, 0, &[unit], None).unwrap().0
        }

        fn hex_bytes(bytes: &[u8]) -> String {
            bytes.iter().map(|b| format!("{b:02x}")).collect()
        }

        fn rows(&self, y: i32, count: i32, x: i32) -> String {
            format!("rcw {} | rat {} | row {}", self.read_w(x, y, count as usize), Self::hex(&self.s.read_attrs(x, y, count as usize)), self.rect(true, x, y, count))
        }

        fn console_w(&mut self, units: &[u16], x: i32, y: i32) -> String {
            self.s.set_cursor(x, y);
            self.s.write(units);
            format!("{} cursor {},{}", units.len(), self.s.cursor.0, self.s.cursor.1)
        }

        /// WriteConsoleOutputW (or A) of one row of cells at (x, y).
        fn rect_w(&mut self, cells: &[(u16, u16)], x: i32, y: i32, wide: bool) -> String {
            let cp = self.cp;
            let n = cells.len() as i32;
            let cells: Vec<Cell> = match wide {
                true => cells.iter().map(|&(ch, attr)| Cell::new(ch, attr)).collect(),
                false => super::super::codepage::decode_rect_row(cp, &cells.iter().map(|&(ch, attr)| (ch as u8, attr)).collect::<Vec<_>>()),
            };
            match self.s.write_rect(&cells, (n, 1), (0, 0), (x, y, x + n - 1, y)) {
                Some((l, t, r, b)) => format!("1 {l},{t},{r},{b}"),
                None => "0".into(),
            }
        }

        fn more(&mut self) {
            const W: u16 = 0x4E2D;
            let end = Self::WIDTH - 1;
            let cases: [(&str, i32, &[(u16, u16)]); 5] = [
                ("trail-first-at3", 3, &[(W, 0x207), (0x41, 7), (0x42, 7)]),
                ("lead-at-end", end, &[(W, 0x107)]),
                ("pair-at-end", end, &[(W, 0x107), (W, 0x207)]),
                ("trail-both-bits", 3, &[(0x41, 7), (W, 0x307), (0x42, 7)]),
                ("lead-colour", 3, &[(W, 0x12E), (0x41, 0x3F), (0x42, 7)]),
            ];
            for (name, x, cells) in cases {
                let y = self.fresh();
                self.fresh();
                // (The rectangle Windows says it wrote is the one asked
                // for, also when the character went to the next row.)
                let done = self.rect_w(cells, x, y, true);
                self.lines.push(format!("H {name} {done} | {} | next {}", self.rows(y, 8, if x == 3 { 0 } else { Self::WIDTH - 8 }), self.rows(y + 1, 4, 0)));
            }
            let y = self.fresh();
            self.fresh();
            self.s.attr = 0x1E;
            let done = self.console_w(&[W, 0x42], end, y);
            self.lines.push(format!("H pad-write {done} | end {} | next {}", self.rows(y, 4, Self::WIDTH - 4), self.rows(y + 1, 4, 0)));
            self.s.attr = 7;
            let y = self.fresh();
            self.fresh();
            self.s.fill_attrs(0, y, 0x2F, 2 * Self::WIDTH as usize);
            let done = self.s.write_chars_at(end, y, &[W, 0x42]);
            self.lines.push(format!("H pad-woc {done} | end {} | next {}", self.rows(y, 4, Self::WIDTH - 4), self.rows(y + 1, 4, 0)));
            // (The sweep of the characters outside the plane: two rows.)
            self.fresh();
            self.fresh();
        }

        fn surrogates(&mut self) {
            let end = Self::WIDTH - 1;
            for cp in [437, 65001] {
                self.cp = cp;
                let cases: [(&str, &[u16]); 6] =
                    [("emoji", &[0xD83D, 0xDE00]), ("deseret", &[0xD801, 0xDC00]), ("han-b", &[0xD840, 0xDC00]), ("lone-high", &[0xD83D]), ("lone-low", &[0xDE00]), ("swapped", &[0xDE00, 0xD83D])];
                for (name, units) in cases {
                    let with = |more: &[u16]| [units, more].concat();
                    let y = self.fresh();
                    let done = self.s.write_chars_at(0, y, &with(&[0x41, 0x42]));
                    self.lines.push(format!("S {cp} {name} woc {done} | {}", self.rows(y, 8, 0)));
                    self.lines.push(format!("S {cp} {name} rca {} | roa {}", self.read_a(0, y, 8), self.read_rect_a(y, 8)));
                    self.lines.push(format!("S {cp} {name} rcw1 {} | rcw@1 {} | rcw2 {} | rcw3 {}", self.read_w(0, y, 1), self.read_w(1, y, 2), self.read_w(0, y, 2), self.read_w(0, y, 3)));
                    let y = self.fresh();
                    let done = self.console_w(&with(&[0x41]), 0, y);
                    self.lines.push(format!("S {cp} {name} wc {done} | {}", self.rows(y, 8, 0)));
                    let y = self.fresh();
                    let cells: Vec<(u16, u16)> = with(&[0x41]).iter().map(|&u| (u, 7)).collect();
                    let done = self.rect_w(&cells, 0, y, true);
                    self.lines.push(format!("S {cp} {name} wout {done} | {}", self.rows(y, 8, 0)));
                    let y = self.fresh();
                    let done = self.s.fill_chars(0, y, units[0], 3);
                    self.lines.push(format!("S {cp} {name} fill {done} | {}", self.rows(y, 8, 0)));
                }
                let y = self.fresh();
                self.fresh();
                let done = self.s.write_chars_at(end, y, &[0xD83D, 0xDE00, 0x42]);
                self.lines.push(format!("S {cp} edge-woc {done} | end {} | next {}", self.rows(y, 4, Self::WIDTH - 4), self.rows(y + 1, 4, 0)));
                let y = self.fresh();
                self.fresh();
                let done = self.console_w(&[0xD83D, 0xDE00, 0x42], end, y);
                self.lines.push(format!("S {cp} edge-wc {done} | end {} | next {}", self.rows(y, 4, Self::WIDTH - 4), self.rows(y + 1, 4, 0)));
                for (name, x) in [("over-lead", 0), ("over-trail", 1)] {
                    let y = self.fresh();
                    self.s.write_chars_at(0, y, &[0xD83D, 0xDE00, 0x41]);
                    let done = self.s.write_chars_at(x, y, &[0x78]);
                    self.lines.push(format!("S {cp} {name} {done} | {}", self.rows(y, 6, 0)));
                }
            }
            self.cp = 437;
        }

        const ROW: [u16; 6] = [0x4E2D, 0x41, 0x4E2D, 0x42, 0x4E2D, 0x43];

        fn cuts(&mut self) {
            self.s.mode = 7;
            self.lines.push("C setmode 1".into());
            let cases = [
                ("ich-trail", 1, "[1@"), ("ich-lead", 0, "[1@"), ("ich2-lead", 0, "[2@"), ("ich-mid", 2, "[1@"),
                ("dch-trail", 1, "[1P"), ("dch-lead", 0, "[1P"), ("dch-mid", 2, "[2P"), ("dch2-lead", 0, "[2P"),
                ("ech-trail", 1, "[1X"), ("ech-lead", 0, "[1X"), ("ech-mid", 2, "[2X"), ("ech2-lead", 0, "[2X"),
                ("el0-trail", 4, "[K"), ("el0-lead", 3, "[K"), ("el1-lead", 3, "[1K"), ("el1-trail", 4, "[1K"),
                ("print-trail", 1, "x"), ("print-lead", 0, "x"), ("wide-trail", 1, "\u{3042}"), ("wide-before", 2, "\u{3042}"),
            ];
            for (name, x, text) in cases {
                let y = self.fresh();
                self.s.write_chars_at(0, y, &Self::ROW);
                let mut units: Vec<u16> = if text.starts_with('[') { vec![0x1B] } else { Vec::new() };
                units.extend(text.encode_utf16());
                let done = self.console_w(&units, x, y);
                self.lines.push(format!("C {name} {done} | {}", self.rows(y, 12, 0)));
            }
            for (name, back) in [("ich-end", 2), ("ich-end3", 3)] {
                let y = self.fresh();
                self.s.write_chars_at(Self::WIDTH - back, y, &[0x4E2D]);
                let done = self.console_w(&[0x1B, 0x5B, 0x31, 0x40], 0, y);
                self.lines.push(format!("C {name} {done} | end {}", self.rows(y, 4, Self::WIDTH - 4)));
            }
            let y = self.fresh();
            self.fresh();
            let done = self.console_w(&[0x4E2D, 0x42], Self::WIDTH - 1, y);
            self.lines.push(format!("C vt-edge1 {done} | end {} | next {}", self.rows(y, 4, Self::WIDTH - 4), self.rows(y + 1, 4, 0)));
            let y = self.fresh();
            self.fresh();
            let done = self.console_w(&[0x4E2D], Self::WIDTH - 2, y);
            self.lines.push(format!("C vt-edge2 {done} | end {}", self.rows(y, 4, Self::WIDTH - 4)));
            self.s.write(&[0x42]);
            self.lines.push(format!("C vt-edge2-then cursor {},{} | end {} | next {}", self.s.cursor.0, self.s.cursor.1, self.rows(y, 4, Self::WIDTH - 4), self.rows(y + 1, 4, 0)));
            self.lines.push("C setmode-back 1".into());
        }

        fn scrolls(&mut self) {
            let cases = [
                ("cut", (1, 3), 12, (0x23, 7)), ("onto-trail", (2, 2), 4, (0x23, 7)), ("onto-lead", (2, 2), 3, (0x23, 7)), ("pair", (0, 1), 12, (0x23, 7)),
                ("lead-alone", (0, 0), 12, (0x23, 7)), ("trail-alone", (1, 1), 12, (0x23, 7)), ("fill-wide", (2, 4), 12, (0x3042, 7)),
                ("fill-wide1", (2, 2), 12, (0x3042, 7)), ("fill-lvb", (2, 2), 12, (0x23, 0x107)), ("left", (1, 8), 0, (0x23, 7)), ("right", (0, 7), 1, (0x23, 7)),
            ];
            for (name, source, dest, fill) in cases {
                let y = self.fresh();
                self.s.write_chars_at(0, y, &Self::ROW);
                let ok = self.s.scroll_rect((source.0, y, source.1, y), None, (dest, y), Cell::new(fill.0, fill.1));
                self.lines.push(format!("R {name} {} | {}", ok as u8, self.rows(y, 16, 0)));
            }
            let y = self.fresh();
            self.s.write_chars_at(0, y, &Self::ROW);
            let ok = self.s.scroll_rect((0, y, 8, y), Some((0, y, 12, y)), (6, y), Cell::new(0x23, 7));
            self.lines.push(format!("R clip {} | {}", ok as u8, self.rows(y, 16, 0)));
        }

        fn halves(&mut self) {
            const W: u16 = 0x4E2D;
            const O: u16 = 0x3042;
            let cases: [(&str, [(u16, u16); 3]); 14] = [
                ("lone-lead", [(W, 0x107), (0x41, 7), (0x42, 7)]), ("lone-trail", [(0x41, 7), (W, 0x207), (0x42, 7)]),
                ("lead-last", [(0x41, 7), (0x42, 7), (W, 0x107)]), ("trail-first", [(W, 0x207), (0x41, 7), (0x42, 7)]),
                ("mismatch", [(W, 0x107), (O, 0x207), (0x42, 7)]), ("lead-lead", [(W, 0x107), (W, 0x107), (0x42, 7)]),
                ("trail-trail", [(W, 0x207), (W, 0x207), (0x42, 7)]), ("both-bits", [(W, 0x307), (0x41, 7), (0x42, 7)]),
                ("plain-plain", [(W, 7), (W, 7), (0x42, 7)]), ("trail-lead", [(W, 0x207), (W, 0x107), (0x42, 7)]),
                ("lead-narrow-trail", [(0x41, 0x107), (W, 0x207), (0x42, 7)]), ("wide-last", [(0x41, 7), (0x42, 7), (W, 7)]),
                ("lead-plain", [(W, 0x107), (W, 7), (0x42, 7)]), ("plain-trail", [(W, 7), (W, 0x207), (0x42, 7)]),
            ];
            for (name, cells) in cases {
                let y = self.fresh();
                let done = self.rect_w(&cells, 0, y, true);
                self.lines.push(format!("H {name} {done} | {} | rca {}", self.rows(y, 6, 0), self.read_a(0, y, 6)));
            }
            let y = self.fresh();
            self.s.write_chars_at(0, y, &[W, 0x41]);
            let done = self.rect_w(&[(0x41, 7), (O, 0x107)], 0, y, true);
            self.lines.push(format!("H over-pair {done} | {}", self.rows(y, 6, 0)));
        }

        fn ansi(&mut self) {
            for cp in [65001, 437] {
                self.cp = cp;
                let texts: [(&str, &[u8]); 9] = [
                    ("e-acute", b"\xc3\xa9AB"), ("euro", b"\xe2\x82\xacAB"), ("han", b"\xe4\xb8\xadAB"), ("emoji", b"\xf0\x9f\x98\x80AB"), ("lone-lead", b"\xc3AB"),
                    ("lone-cont", b"\xa9AB"), ("cut-short", b"AB\xe4\xb8"), ("ascii", b"ABC"), ("cp437", b"\x82\xe9B"),
                ];
                for (name, data) in texts {
                    let y = self.fresh();
                    let done = self.s.write_codes_at(0, y, &super::super::codepage::decode_counted(cp, data));
                    self.lines.push(format!("A {cp} {name} woca {done} | {} | rca {}", self.rows(y, 8, 0), self.read_a(0, y, 8)));
                    let y = self.fresh();
                    self.fresh();
                    self.s.set_cursor(0, y);
                    // WriteConsoleA: a sequence cut short waits for the
                    // next write (which here is a new line).
                    let units = super::super::codepage::decode(cp, data, &mut self.pending);
                    self.s.write(&units);
                    self.lines.push(format!("A {cp} {name} wca {} cursor {},{} | {}", data.len(), self.s.cursor.0, self.s.cursor.1, self.rows(y, 8, 0)));
                    let units = super::super::codepage::decode(cp, b"\r\n", &mut self.pending);
                    self.s.write(&units);
                }
                for byte in [0x41u8, 0xE9, 0xC3, 0x80, 0x82, 0x01] {
                    let y = self.fresh();
                    let done = self.s.fill_chars(0, y, super::super::codepage::decode_cell(cp, byte), 3);
                    self.lines.push(format!("A {cp} fill-{byte:02x} {done} | {}", self.rows(y, 6, 0)));
                }
                let cells: [(&str, [(u16, u16); 3]); 4] = [
                    ("utf8", [(0xC3, 7), (0xA9, 7), (0x41, 7)]), ("high", [(0xE9, 7), (0x41, 7), (0x42, 7)]),
                    ("high-word", [(0x4E2D, 7), (0x1141, 7), (0x42, 7)]), ("oem", [(0x82, 7), (0x01, 7), (0x42, 7)]),
                ];
                for (name, cells) in cells {
                    let y = self.fresh();
                    let done = self.rect_w(&cells, 0, y, false);
                    self.lines.push(format!("A {cp} wouta-{name} {done} | {} | roa {}", self.rows(y, 6, 0), self.read_rect_a(y, 6)));
                }
                for (name, middle) in [("narrow", 0xE9), ("wide", 0x4E2D), ("box", 0x2554), ("ctl", 0x263A)] {
                    let y = self.fresh();
                    self.s.write_chars_at(0, y, &[0x41, 0x42, middle, 0x43, 0x44]);
                    let read = |x: i32, count: usize| self.read_a(x, y, count);
                    let line = format!(
                        "A {cp} read-{name} 0+2 {} | 0+3 {} | 2+1 {} | 2+2 {} | 3+2 {} | 3+4 {} | 0+8 {} | roa {}",
                        read(0, 2), read(0, 3), read(2, 1), read(2, 2), read(3, 2), read(3, 4), read(0, 8), self.read_rect_a(y, 8)
                    );
                    self.lines.push(line);
                }
            }
            self.cp = 437;
        }

        /// D: the double-byte code pages as the console's (#934).
        fn double_byte(&mut self) {
            for cp in [932, 936, 949, 950] {
                self.cp = cp;
                self.lines.push(format!("D {cp} set {} error 187 now {cp} valid 1", super::super::codepage::supported(cp) as u8));
                for unit in [0x3042u16, 0x4E2D, 0xAC00, 0xFF71, 0xE9] {
                    let data = self.bytes_of(unit);
                    let tag = format!("D {cp} {unit:04x}");
                    let y = self.fresh();
                    let done = self.s.write_chars_at(0, y, &[unit, 0x41, 0x42]);
                    self.lines.push(format!("{tag} bytes {} woc {done} | {}", Self::hex_bytes(&data), self.rows(y, 6, 0)));
                    let line = format!(
                        "{tag} rca {} | rca1 {} | rca@1 {} | rca2 {} | roa {}",
                        self.read_a(0, y, 6), self.read_a(0, y, 1), self.read_a(1, y, 2), self.read_a(0, y, 2), self.read_rect_a(y, 6)
                    );
                    self.lines.push(line);
                    let y = self.fresh();
                    let done = self.woca(&[&data[..], b"AB"].concat(), 0, y);
                    self.lines.push(format!("{tag} woca {done} | {}", self.rows(y, 6, 0)));
                    let y = self.fresh();
                    let done = self.woca(&[&data[..1], b"AB"].concat(), 0, y);
                    self.lines.push(format!("{tag} woca-lead {done} | {}", self.rows(y, 6, 0)));
                    let y = self.fresh();
                    self.s.set_cursor(0, y);
                    let done = self.write_a(&[&data[..], b"A"].concat());
                    self.lines.push(format!("{tag} wca {done} cursor {} | {}", self.cursor(), self.rows(y, 6, 0)));
                    let y = self.fresh();
                    let done = self.s.fill_chars(0, y, super::super::codepage::decode_cell(cp, data[0]), 3);
                    self.lines.push(format!("{tag} filla {done} | {}", self.rows(y, 6, 0)));
                    let y = self.fresh();
                    let halves = |index: usize| if data.len() != 2 { 7 } else if index == 0 { 0x107 } else { 0x207 };
                    let cells: Vec<(u16, u16)> = data.iter().enumerate().map(|(index, &b)| (u16::from(b), halves(index))).chain([(0x41, 7)]).collect();
                    let done = self.rect_w(&cells, 0, y, false);
                    self.lines.push(format!("{tag} wouta {done} | {} | roa {}", self.rows(y, 6, 0), self.read_rect_a(y, 6)));
                    let y = self.fresh();
                    let cells: Vec<(u16, u16)> = data.iter().map(|&b| (u16::from(b), 7)).chain([(0x41, 7)]).collect();
                    let done = self.rect_w(&cells, 0, y, false);
                    self.lines.push(format!("{tag} wouta-plain {done} | {} | roa {}", self.rows(y, 6, 0), self.read_rect_a(y, 6)));
                }
            }
            self.cp = 437;
        }

        /// K: more of the double-byte code pages (#934).
        fn double_byte_more(&mut self) {
            let width = Self::WIDTH;
            for (cp, unit, other) in [(932, 0x3042u16, 0x4E2Du16), (936, 0x4E2D, 0x3042), (949, 0xAC00, 0x4E2D), (950, 0x4E2D, 0x3042)] {
                self.cp = cp;
                let data = self.bytes_of(unit);
                let (lead, trail) = (data[0], data[1]);
                let tag = format!("K {cp}");
                self.lines.push(format!("{tag} bytes {}", Self::hex_bytes(&data)));
                // The two bytes in two calls of WriteConsoleA.
                let y = self.fresh();
                self.fresh();
                self.s.set_cursor(0, y);
                let first = format!("{} cursor {}", self.write_a(&[lead]), self.cursor());
                let done = self.write_a(&[trail, b'A']);
                self.lines.push(format!("{tag} wca-split {first} then {done} cursor {} | {}", self.cursor(), self.rows(y, 6, 0)));
                // A lead byte, then a new line.
                let y = self.fresh();
                self.fresh();
                self.fresh();
                self.s.set_cursor(0, y);
                let first = format!("{} cursor {}", self.write_a(&[b'A', lead]), self.cursor());
                let done = self.write_a(b"\r\nB");
                self.lines.push(format!("{tag} wca-lead-newline {first} then {done} cursor {} | {} | next {}", self.cursor(), self.rows(y, 6, 0), self.rows(y + 1, 4, 0)));
                // A lead byte, a WriteConsoleW, the second byte.
                let y = self.fresh();
                self.fresh();
                self.s.set_cursor(0, y);
                let first = self.write_a(&[lead]);
                self.s.write(&[0x42]);
                let second = format!("1 cursor {}", self.cursor());
                let done = self.write_a(&[trail, b'A']);
                self.lines.push(format!("{tag} wca-lead-w {first} then {second} then {done} cursor {} | {}", self.cursor(), self.rows(y, 6, 0)));
                let y = self.fresh();
                self.fresh();
                self.s.set_cursor(0, y);
                let done = self.write_a(&[lead, b'A', b'B']);
                self.lines.push(format!("{tag} wca-lone-lead {done} cursor {} | {}", self.cursor(), self.rows(y, 6, 0)));
                // WriteFile (console::write_bytes: the same text, and the bytes given).
                let y = self.fresh();
                self.fresh();
                self.s.set_cursor(0, y);
                self.write_a(&[lead, trail, b'A']);
                self.lines.push(format!("{tag} writefile 3 cursor {} | {}", self.cursor(), self.rows(y, 6, 0)));
                let y = self.fresh();
                self.fresh();
                self.s.set_cursor(width - 1, y);
                let done = self.write_a(&[lead, trail, b'B']);
                self.lines.push(format!("{tag} wca-edge {done} cursor {} | end {} | next {}", self.cursor(), self.rows(y, 4, width - 4), self.rows(y + 1, 4, 0)));
                let y = self.fresh();
                let done = self.woca(&[b'A', b'B', lead], 0, y);
                self.lines.push(format!("{tag} woca-lead-last {done} | {}", self.rows(y, 6, 0)));
                let y = self.fresh();
                self.fresh();
                let done = self.woca(&[lead, trail, b'B'], width - 1, y);
                self.lines.push(format!("{tag} woca-edge {done} | end {} | next {}", self.rows(y, 4, width - 4), self.rows(y + 1, 4, 0)));
                let y = self.fresh();
                let done = self.woca(&[lead, trail, lead, trail, lead, b' ', b'A'], 0, y);
                self.lines.push(format!("{tag} woca-lead-space {done} | {}", self.rows(y, 8, 0)));
                // Reads that end inside a character.
                let y = self.fresh();
                self.s.write_chars_at(0, y, &[unit, other, 0x41]);
                let line = format!(
                    "{tag} read 0+3 {} | 0+4 {} | 1+3 {} | 1+2 {} | 0+5 {} | 2+1 {} | 3+2 {} | roa@1 {} | roa@0 {}",
                    self.read_a(0, y, 3), self.read_a(0, y, 4), self.read_a(1, y, 3), self.read_a(1, y, 2), self.read_a(0, y, 5), self.read_a(2, y, 1), self.read_a(3, y, 2),
                    self.read_rect_at(false, 1, y, 4), self.read_rect_at(false, 0, y, 3)
                );
                self.lines.push(line);
                let y = self.fresh();
                self.s.write_chars_at(0, y, &[if cp == 932 { 0x0E01 } else { 0x1F00 }, 0xD83D, 0xDE00, 0x41]);
                self.lines.push(format!("{tag} read-lacking 0+6 {} | roa {}", self.read_a(0, y, 6), self.read_rect_at(false, 0, y, 5)));
                for byte in [trail, 0xB1, 0x80, 0xFF, 0x41] {
                    let y = self.fresh();
                    let done = self.s.fill_chars(0, y, super::super::codepage::decode_cell(cp, byte), 3);
                    self.lines.push(format!("{tag} filla-{byte:02x} {done} | {}", self.rows(y, 6, 0)));
                }
                let (l, t) = (u16::from(lead), u16::from(trail));
                let cases: [(&str, &[(u16, u16)]); 5] = [
                    ("lead-last", &[(0x41, 7), (l, 7)]), ("trail-first", &[(t, 7), (0x41, 7), (0x42, 7)]), ("lead-letter", &[(l, 7), (0x41, 7), (0x42, 7)]),
                    ("two", &[(l, 7), (t, 7), (l, 7), (t, 7)]), ("lead-lead-trail", &[(l, 7), (l, 7), (t, 7), (0x41, 7)]),
                ];
                for (name, cells) in cases {
                    let y = self.fresh();
                    let done = self.rect_w(cells, 0, y, false);
                    self.lines.push(format!("{tag} wouta-{name} {done} | {} | roa {}", self.rows(y, 6, 0), self.read_rect_a(y, 6)));
                }
                // Two rows of two cells: the lead byte ends the first.
                let y = self.fresh();
                self.fresh();
                let cells: Vec<Cell> = [[(b'A', 7), (lead, 7)], [(trail, 7), (b'B', 7)]].iter().flat_map(|row| super::super::codepage::decode_rect_row(cp, row)).collect();
                let done = self.s.write_rect(&cells, (2, 2), (0, 0), (0, y, 1, y + 1)).is_some();
                self.lines.push(format!("{tag} wouta-rows {} | {} | next {}", done as u8, self.rows(y, 4, 0), self.rows(y + 1, 4, 0)));
                // A lead byte in one call, then other bytes.
                let seconds: [(&str, &[u8]); 4] = [("letters", b"AB"), ("space", b" X"), ("lead", &[lead, trail, b'A']), ("tab", b"\tX")];
                for (name, second) in seconds {
                    let y = self.fresh();
                    self.fresh();
                    self.s.set_cursor(0, y);
                    let first = self.write_a(&[lead]);
                    let done = self.write_a(second);
                    self.lines.push(format!("{tag} wca-split-{name} {first} then {done} cursor {} | {}", self.cursor(), self.rows(y, 12, 0)));
                }
                let y = self.fresh();
                self.fresh();
                self.fresh();
                self.s.set_cursor(0, y);
                let done = self.write_a(&[b'A', lead, b'\r', b'\n', b'B']);
                self.lines.push(format!("{tag} wca-newline {done} cursor {} | {} | next {}", self.cursor(), self.rows(y, 6, 0), self.rows(y + 1, 4, 0)));
                // A character of two bytes that takes one cell.
                for (name, narrow) in [("de", 0x0414u16), ("section", 0xA7)] {
                    let two = self.bytes_of(narrow);
                    let y = self.fresh();
                    let done = self.s.write_chars_at(0, y, &[narrow, narrow, 0x41]);
                    self.lines.push(format!("{tag} narrow-{name} bytes {} woc {done} | {}", Self::hex_bytes(&two), self.rows(y, 6, 0)));
                    let line = format!(
                        "{tag} narrow-{name} read 0+1 {} | 0+2 {} | 0+3 {} | 0+4 {} | 0+5 {} | 0+6 {} | 1+2 {} | 2+3 {} | roa {}",
                        self.read_a(0, y, 1), self.read_a(0, y, 2), self.read_a(0, y, 3), self.read_a(0, y, 4), self.read_a(0, y, 5), self.read_a(0, y, 6),
                        self.read_a(1, y, 2), self.read_a(2, y, 3), self.read_rect_a(y, 4)
                    );
                    self.lines.push(line);
                    let y = self.fresh();
                    let done = self.woca(&[&two[..], &two[..], b"A"].concat(), 0, y);
                    self.lines.push(format!("{tag} narrow-{name} woca {done} | {}", self.rows(y, 6, 0)));
                    let y = self.fresh();
                    self.fresh();
                    self.s.set_cursor(0, y);
                    let done = self.write_a(&[&two[..], b"A"].concat());
                    self.lines.push(format!("{tag} narrow-{name} wca {done} cursor {} | {}", self.cursor(), self.rows(y, 6, 0)));
                    let y = self.fresh();
                    let cells: Vec<(u16, u16)> = two.iter().chain(&two).map(|&b| (u16::from(b), 7)).chain([(0x41, 7)]).collect();
                    let done = self.rect_w(&cells, 0, y, false);
                    self.lines.push(format!("{tag} narrow-{name} wouta {done} | {} | roa {}", self.rows(y, 6, 0), self.read_rect_a(y, 6)));
                }
                let y = self.fresh();
                self.s.write_chars_at(0, y, &[0x0414, 0xD83D, 0xDE00, 0x41]);
                let line = format!(
                    "{tag} narrow-fits read 0+3 {} | 0+4 {} | 0+1 {} | 1+2 {} | roa {}",
                    self.read_a(0, y, 3), self.read_a(0, y, 4), self.read_a(0, y, 1), self.read_a(1, y, 2), self.read_rect_a(y, 4)
                );
                self.lines.push(line);
                // ScrollConsoleScreenBufferA's fill byte.
                for byte in [lead, 0xB1] {
                    let y = self.fresh();
                    self.s.write_chars_at(0, y, &[0x41, 0x42, 0x43, 0x44]);
                    let ok = self.s.scroll_rect((0, y, 3, y), None, (6, y), Cell::new(super::super::codepage::decode_fill(cp, byte), 7));
                    self.lines.push(format!("{tag} scrolla-{byte:02x} {} | {}", ok as u8, self.rows(y, 12, 0)));
                }
            }
            self.cp = 437;
        }

        /// L: what #837's measurements left open (#935).
        fn leftover(&mut self) {
            const W: u16 = 0x4E2D;
            let width = Self::WIDTH;
            self.cp = 437;
            self.lines.push("L setmode 1".into());
            let cases: [(&str, i32, i32, &str); 13] = [
                ("ich-end", 2, 0, "[1@"), ("ich2-end3", 3, 0, "[2@"), ("ich3-end4", 4, 0, "[3@"), ("ich2-end2", 2, 0, "[2@"), ("ich-near", 2, -4, "[1@"),
                ("ich-at-lead", 2, -2, "[1@"), ("ich-at-trail", 2, -1, "[1@"), ("dch-at-lead", 2, -2, "[1P"), ("dch-at-trail", 2, -1, "[1P"),
                ("ech-at-trail", 2, -1, "[1X"), ("ech-at-lead", 2, -2, "[1X"), ("ich-two", 4, 0, "[1@"), ("ich-two3", 4, 0, "[3@"),
            ];
            for (name, back, x, text) in cases {
                let y = self.fresh();
                self.fresh();
                self.s.write_chars_at(width - back, y, if name.starts_with("ich-two") { &[W, W] } else { &[W] });
                let units: Vec<u16> = [0x1B].into_iter().chain(text.encode_utf16()).collect();
                let done = self.console_w(&units, if x >= 0 { x } else { width + x }, y);
                self.lines.push(format!("L {name} {done} | end {} | next {}", self.rows(y, 6, width - 6), self.rows(y + 1, 4, 0)));
            }
            self.lines.push("L setmode-back 1".into());
            let row = [W, 0x41, W, 0x42, W, 0x43];
            let hash = Cell::new(0x23, 7);
            for (name, source, dest) in [
                ("last-lead", (0, 1), 9), ("last-pair", (0, 1), 8), ("last-run", (0, 8), 2), ("last-run3", (0, 8), 3), ("last-run1", (0, 8), 1), ("last-mid", (3, 4), 9), ("last-trail", (1, 1), 9),
            ] {
                let y = self.fresh();
                self.fresh();
                let x0 = width - 10;
                self.s.write_chars_at(x0, y, &row);
                let ok = self.s.scroll_rect((x0 + source.0, y, x0 + source.1, y), None, (x0 + dest, y), hash);
                self.lines.push(format!("L scroll-{name} {} | end {} | next {}", ok as u8, self.rows(y, 12, width - 12), self.rows(y + 1, 4, 0)));
            }
            for (name, source, dest, clip) in [
                ("clip-12", (0, 8), 6, (0, 12)), ("clip-9", (0, 8), 6, (0, 9)), ("clip-6", (0, 8), 6, (0, 6)), ("clip-from7", (0, 8), 6, (7, 20)), ("clip-from10", (0, 8), 6, (10, 20)),
                ("clip-left1", (2, 8), 0, (1, 20)), ("clip-left2", (2, 8), 0, (2, 20)), ("clip-left4", (2, 8), 0, (0, 4)), ("clip-fill1", (0, 8), 12, (1, 20)), ("clip-fill3", (0, 8), 12, (0, 3)),
                ("clip-inside", (0, 8), 6, (7, 12)), ("clip-one", (0, 8), 6, (10, 10)), ("clip-wide-all", (0, 8), 12, (0, 40)), ("clip-wide-even", (0, 8), 12, (2, 20)), ("clip-wide-odd", (0, 8), 12, (1, 20)),
            ] {
                let y = self.fresh();
                self.s.write_chars_at(0, y, &row);
                let fill = if name.starts_with("clip-wide") { Cell::new(0x3042, 7) } else { hash };
                let ok = self.s.scroll_rect((source.0, y, source.1, y), Some((clip.0, y, clip.1, y)), (dest, y), fill);
                self.lines.push(format!("L scroll-{name} {} | {}", ok as u8, self.rows(y, 22, 0)));
            }
            for (name, source, dest, clip) in [
                ("plain-apart", (0, 3), 10, (8, 20)), ("plain-touch", (0, 3), 10, (3, 20)), ("plain-dest-out", (0, 3), 10, (0, 5)), ("plain-all", (0, 3), 10, (0, 20)), ("plain-apart-left", (10, 13), 2, (0, 8)),
            ] {
                let y = self.fresh();
                self.s.write_chars_at(source.0, y, &[0x41, 0x42, 0x43, 0x44]);
                let ok = self.s.scroll_rect((source.0, y, source.1, y), Some((clip.0, y, clip.1, y)), (dest, y), hash);
                self.lines.push(format!("L scroll-{name} {} error 0 | {}", ok as u8, self.rows(y, 22, 0)));
            }
            let y = self.fresh();
            self.s.write_chars_at(0, y, &[W, 0x3042, 0x41]);
            let line = format!(
                "L read-cut roa@0 {} | roa@1 {} | row@0 {} | row@1 {}",
                self.read_rect_at(false, 0, y, 3), self.read_rect_at(false, 1, y, 4), self.read_rect_at(true, 0, y, 3), self.read_rect_at(true, 1, y, 4)
            );
            self.lines.push(line);
            // ScrollConsoleScreenBufferA's fill byte.
            for (cp, byte) in [(65001, 0xE9u8), (65001, 0x41), (65001, 0x01), (437, 0x82), (437, 0x01), (1252, 0xE9), (437, 0x7F), (1252, 0x01), (65001, 0x7F), (932, 0x01), (932, 0x7F)] {
                let y = self.fresh();
                self.s.write_chars_at(0, y, &[0x41, 0x42, 0x43, 0x44]);
                let ok = self.s.scroll_rect((0, y, 3, y), None, (6, y), Cell::new(super::super::codepage::decode_fill(cp, byte), 7));
                self.lines.push(format!("L scrolla {cp} {byte:02x} {} error 0 | {}", ok as u8, self.rows(y, 12, 0)));
            }
            // A surrogate pair in two calls of WriteConsoleW.
            let cases: [(&str, i32, &[u16], &[u16]); 7] = [
                ("split", 0, &[0x41, 0xD83D], &[0xDE00, 0x42]), ("split-alone", 0, &[0xD83D], &[0xDE00]), ("high-then-letter", 0, &[0x41, 0xD83D], &[0x42]), ("low-first", 0, &[0x41], &[0xDE00, 0x42]),
                ("split-edge", -2, &[0x41, 0xD83D], &[0xDE00, 0x42]), ("split-han", 0, &[0xD840], &[0xDC00, 0x42]), ("high-high-low", 0, &[0xD83D], &[0xD83D, 0xDE00]),
            ];
            for (name, x, first, second) in cases {
                let y = self.fresh();
                self.fresh();
                let one = self.console_w(first, if x >= 0 { x } else { width + x }, y);
                self.s.write(second);
                let two = format!("{} cursor {}", second.len(), self.cursor());
                match x >= 0 {
                    true => self.lines.push(format!("L pair-{name} {one} then {two} | {}", self.rows(y, 6, 0))),
                    false => self.lines.push(format!("L pair-{name} {one} then {two} | end {} | next {}", self.rows(y, 4, width - 4), self.rows(y + 1, 4, 0))),
                }
            }
            let y = self.fresh();
            let one = self.s.write_chars_at(0, y, &[0x41, 0xD83D]);
            let two = self.s.write_chars_at(2, y, &[0xDE00, 0x42]);
            self.lines.push(format!("L pair-woc {one} then {two} | {}", self.rows(y, 6, 0)));
        }

        fn no_wrap(&mut self) {
            const W: u16 = 0x4E2D;
            const O: u16 = 0x3042;
            let width = Self::WIDTH;
            let edge = |p: &Probe, y: i32| format!("end {} | next {}", p.rows(y, 4, width - 4), p.rows(y + 1, 4, 0));
            let cases: [(&str, i32, &[u16]); 5] =
                [("wide-two", width - 2, &[W, 0x42]), ("wide-three", width - 3, &[W, O]), ("narrow-last", width - 1, &[0x41, 0x42]), ("narrow-two", width - 2, &[0x41, 0x42, 0x43]), ("wide-four", width - 4, &[W, O, 0x42])];
            for mode in [1, 5] {
                self.s.mode = mode;
                self.lines.push(format!("W {mode} setmode 1"));
                for (name, x, units) in cases {
                    let y = self.fresh();
                    self.fresh();
                    let done = self.console_w(units, x, y);
                    self.lines.push(format!("W {mode} {name} {done} | {}", edge(self, y)));
                }
            }
            self.s.mode = 5;
            let cases: [(&str, i32, &[u16]); 3] = [("wide-last-alone", width - 1, &[W]), ("wide-last", width - 1, &[W, 0x42]), ("wide-wide", width - 2, &[W, O])];
            for (name, x, units) in cases {
                let y = self.fresh();
                self.fresh();
                let done = self.console_w(units, x, y);
                self.lines.push(format!("W 5 {name} {done} | {}", edge(self, y)));
            }
            self.s.mode = 1;
            let wide8 = |p: &Probe, y: i32| p.rows(y, 8, width - 8);
            let y = self.fresh();
            self.fresh();
            let digits: Vec<u16> = (0x30..0x3A).collect();
            let done = self.console_w(&digits, width - 6, y);
            self.lines.push(format!("W 1 long {done} | end {} | next {}", wide8(self, y), self.rows(y + 1, 4, 0)));
            let y = self.fresh();
            self.fresh();
            let first = self.console_w(&[0x41, 0x42], width - 3, y);
            self.s.write(&[0x43, 0x44, 0x45]);
            self.lines.push(format!("W 1 two-calls {first} then 3 cursor {},{} | end {} | next {}", self.s.cursor.0, self.s.cursor.1, wide8(self, y), self.rows(y + 1, 4, 0)));
            let y = self.fresh();
            self.fresh();
            let done = self.console_w(&[0x41, 0x42, 0x0D, 0x43, 0x44, 0x45], width - 2, y);
            self.lines.push(format!("W 1 return {done} | start {} | end {}", self.rows(y, 4, 0), wide8(self, y)));
            let y = self.fresh();
            self.fresh();
            let done = self.console_w(&[0x41, 0x42, 8, 8, 8, 0x43, 0x44, 0x45, 0x46, 0x47], width - 3, y);
            self.lines.push(format!("W 1 backspace {done} | end {}", wide8(self, y)));
            self.s.mode = 7;
            self.lines.push("W setmode-back 1".into());
        }
    }

    #[test]
    fn windows_console_measurements() {
        let mut probe = Probe { s: Screen::new(Probe::WIDTH, 30, Probe::WIDTH, 30), cp: 437, next_row: 20, pending: Vec::new(), lines: Vec::new() };
        assert_eq!(probe.s.mode, 7);
        probe.more();
        probe.surrogates();
        probe.cuts();
        probe.scrolls();
        probe.halves();
        probe.ansi();
        probe.double_byte();
        probe.no_wrap();
        probe.double_byte_more();
        probe.leftover();
        let measured: Vec<&str> = include_str!("../testdata/console-cells-windows.txt").lines().filter(|line| !line.starts_with('#')).collect();
        let mut wrong = Vec::new();
        for (index, line) in measured.iter().enumerate() {
            let ours = probe.lines.get(index).map_or("", |l| l.trim_end());
            if ours != *line {
                wrong.push(format!("Windows: {line}\n    here: {ours}"));
            }
        }
        assert!(wrong.is_empty(), "{} of {} lines differ:\n{}", wrong.len(), measured.len(), wrong.join("\n"));
        assert_eq!(probe.lines.len(), measured.len());
    }
}
