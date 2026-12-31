//! The EDIT control's fonts, margins and line layout.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
pub(super) use super::EditFont;

// ── Edit ─────────────────────────────────────────────────────────────────

/// The lines of a multiline edit's text, broken at each "\r\n"; a "\n"
/// alone breaks none, as in Windows' edit ("a\nb" is one line, #2261), but
/// in a rich edit (`bare`).
fn edit_lines(text: &[u8], bare: bool) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, byte) in text.iter().enumerate() {
        if *byte == b'\n' {
            let end = if index > start && text[index - 1] == b'\r' {
                index - 1
            } else if bare {
                index
            } else {
                continue;
            };
            lines.push((start, end));
            start = index + 1;
        }
    }
    lines.push((start, text.len()));
    lines
}

/// Whether an edit control is a rich edit (`rich_edit_proc`'s).
pub(super) fn is_rich(w: &crate::win32::GuestWindow) -> bool {
    w.class.get(..8).is_some_and(|name| name.eq_ignore_ascii_case("richedit"))
}

/// `edit_lines` broken further to fit `width` pixels, when given: after
/// the last space that fits, or inside a word longer than the line. The
/// space a line breaks at is its last character (Windows' EM_LINELENGTH of
/// "aaaa bbbb cccc" broken before "dddd" is 15, and EM_LINEINDEX of the
/// next line, #2261).
/// (`advance` is of a character so far from its line's left.)
fn wrap_lines(text: &[u8], bare: bool, width: Option<i32>, advance: impl Fn(usize, i32) -> i32) -> Vec<(usize, usize)> {
    let hard = edit_lines(text, bare);
    let Some(width) = width.filter(|w| *w > 0) else {
        return hard;
    };
    let mut lines = Vec::with_capacity(hard.len());
    for (start, end) in hard {
        let mut pos = start;
        loop {
            let (mut x, mut space, mut over) = (0, None, None);
            for (i, &byte) in text.iter().enumerate().take(end).skip(pos) {
                x += advance(i, x);
                if byte == b' ' {
                    // Spaces may hang past the edge.
                    space = Some(i);
                } else if x > width {
                    over = Some(i);
                    break;
                }
            }
            let Some(over) = over else {
                lines.push((pos, end));
                break;
            };
            let next = space.map_or(over.max(pos + 1), |space| space + 1);
            lines.push((pos, next));
            pos = next;
        }
    }
    lines
}

/// An edit control's text as UTF-16, one unit for each byte of its ANSI
/// `text` (#668): the UTF-16 text it keeps, unless something changed its
/// ANSI text without it since (then that, through the code page).
pub fn edit_units(w: &crate::win32::GuestWindow) -> Vec<u16> {
    let code_page = edit_code_page(w);
    if w.control.wide.len() == w.text.len() && crate::win32::unicode::wide_to_cp(code_page, &w.control.wide) == w.text {
        w.control.wide.clone()
    } else {
        crate::win32::unicode::cp_to_wide(code_page, &w.text)
    }
}

/// Give an edit control `units` as its text (and their ANSI form).
pub(super) fn set_edit_units(w: &mut crate::win32::GuestWindow, units: Vec<u16>) {
    w.text = crate::win32::unicode::wide_to_cp(edit_code_page(w), &units);
    w.control.wide = units;
}

/// The code page of an edit control's ANSI text (what WM_GETTEXT,
/// EM_GETLINE and EM_GETHANDLE give an ANSI program, and what its text
/// is read in): an ANSI control's is the input code page it last typed in
/// (Windows-1250 after Polish typing: Windows 95 Notepad saves ą as 0xB9,
/// #696); a Unicode control's is the ANSI code page.
pub(crate) fn edit_code_page(w: &crate::win32::GuestWindow) -> u32 {
    match w.control.code_page {
        0 => crate::win32::unicode::ACP,
        _ if w.wide_created => crate::win32::unicode::ACP,
        code_page => code_page,
    }
}

/// An ANSI edit control takes the program's input code page (`code_page`)
/// for its ANSI text: typed in it, or told by WM_INPUTLANGCHANGE (#696).
/// Its UTF-16 text stays.
pub(super) fn edit_take_code_page(ctx: &ApiContext, hwnd: u32, code_page: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(w) = shared.gui.window_mut(hwnd) else {
        return;
    };
    if w.wide_created || edit_code_page(w) == code_page {
        return;
    }
    let units = edit_units(w);
    w.control.code_page = code_page;
    set_edit_units(w, units);
}

/// Text an edit control is given (WM_SETTEXT, EM_REPLACESEL, ...) as
/// UTF-16: a W caller's whole (#668), else in the control's code page.
pub(super) fn edit_text_units(ctx: &ApiContext, hwnd: u32, ansi: &[u8]) -> Vec<u16> {
    let code_page = ctx.shared.borrow().gui.window(hwnd).map_or(crate::win32::unicode::ACP, edit_code_page);
    crate::win32::unicode::text_units_in(ctx, ansi, code_page)
}

/// Whether units `index` and `index + 1` are one character (a surrogate
/// pair): the caret, Backspace and Delete take both.
pub(super) fn pair_at(units: &[u16], index: usize) -> bool {
    matches!((units.get(index), units.get(index + 1)), (Some(&a), Some(&b)) if (0xD800..0xDC00).contains(&a) && (0xDC00..0xE000).contains(&b))
}

/// The UTF-16 unit a WM_CHAR gives an edit control: its wParam, a UTF-16
/// unit (a Unicode window's, and what OTW's keyboard gives), but 0x80 to
/// 0x9F, which are no characters in Unicode, as the code page's bytes (an
/// ANSI program's euro sign, its curly quotes); an ANSI control's bytes
/// in the program's input code page (Polish's 0xB9 is ą, #696).
pub(super) fn char_unit(ctx: &ApiContext, hwnd: u32, wparam: u32) -> u16 {
    crate::win32::unicode::window_char(ctx, hwnd, wparam)
}

/// The font an edit control draws its text with, and its tab stops
/// (EM_SETTABSTOPS's are in dialog units, a quarter of the average
/// character).
pub(super) fn edit_font(shared: &crate::win32::SharedState, w: &crate::win32::GuestWindow) -> EditFont {
    let mut font = EditFont::of(shared, w.font);
    font.tabs = w.control.edit.tabs.iter().map(|stop| stop.saturating_mul(font.average) / 4).collect();
    font
}

/// How far an edit control's border keeps its formatting rectangle from
/// its client area's edges: a pixel inside a client edge
/// (WS_EX_CLIENTEDGE), two inside the WS_BORDER line it draws in its own
/// client area (`ControlState::border`), nothing with neither. Windows
/// (#862: Server 2022 and 2025, runs 50366315121 and 50367855888), an
/// edit made 150 x 24 in the System font: none, client 150 x 24,
/// EM_GETRECT 0 0 150 16; WS_BORDER, client 150 x 24, 2 2 148 18;
/// WS_EX_CLIENTEDGE (with or without WS_BORDER), 1 1 145 17 of 146 x 20
/// (1 1 143 17 of 144 x 18); WS_EX_STATICEDGE 0 0 148 16.
pub(super) fn edit_inset(w: &crate::win32::GuestWindow) -> i32 {
    const WS_EX_CLIENTEDGE: u32 = 0x200;
    if w.ex_style & WS_EX_CLIENTEDGE != 0 {
        1
    } else if w.control.border {
        2
    } else {
        0
    }
}

/// An edit control's margins as EM_GETMARGINS says them: EM_SETMARGINS's
/// or its TrueType font's, else none.
pub(super) fn edit_set_margins(w: &crate::win32::GuestWindow) -> (i32, i32) {
    w.control.margins.unwrap_or((0, 0))
}

/// The width a single-line edit whose client area has never had one
/// lays its formatting rectangle out to: Windows' WS_EX_CLIENTEDGE edit
/// made 4 wide (client area 0) says EM_GETRECT's right is 80 less its
/// inset and right margin, in every font (#1000, run 50504227192).
const EDIT_EMPTY_FORMAT_WIDTH: i32 = 80;

/// The left and right of an edit control's formatting rectangle
/// (EM_GETRECT) in its client area: its border's inset and its margin
/// in from each side. A single-line edit's, as Windows' (#1000, run
/// 50504227192, `testdata/margin987-windows.txt`, all 43254 places): the
/// margins only where the client area is wider than the two of them,
/// else the client area inside the inset alone (DejaVu Sans at 11,
/// margins 3 and 3: no border, 6 wide, 0 to 6; WS_BORDER 6 wide, 2 to
/// 4, but 7 wide, 5 to 2, left past right); with an empty client area,
/// the width it last had (`ControlState::format_width`; never one, 80).
pub(super) fn edit_rect_x(w: &crate::win32::GuestWindow) -> (i32, i32) {
    let (inset, (left, right)) = (edit_inset(w), edit_set_margins(w));
    let width = client_size(w).0;
    if w.style & 0x4 != 0 {
        if let Some(rect) = w.control.format_rect {
            return (rect.left, rect.right);
        }
        return (inset + left, width - inset - right);
    }
    let width = if width > 0 { width } else { w.control.format_width.unwrap_or(EDIT_EMPTY_FORMAT_WIDTH) };
    if width - left - right <= 0 {
        (inset, width - inset)
    } else {
        (inset + left, width - inset - right)
    }
}

/// How far an edit control's formatting rectangle is from its client
/// area's left and right edges: its border's inset and its margin
/// (`edit_rect_x`).
pub(super) fn edit_margins(w: &crate::win32::GuestWindow) -> (i32, i32) {
    let (left, right) = edit_rect_x(w);
    (left, client_size(w).0 - right)
}

/// Where an edit control's text starts down its client area, the top of
/// its formatting rectangle (EM_GETRECT), single-line or multiline: at
/// the top; the border's inset down (`edit_inset`: 1 or 2) when the
/// client area has room for a line and the inset above and below it.
/// As Windows' edit does (#844: Server 2022 and 2025, run 50324295889):
/// in the System font, 16 high, a client-edged field with a client area
/// 20 or 36 high has its text and caret at y 1, one 14 or 17 high at 0,
/// one with no border at 0. A WS_BORDER one 20 or 24 high at 2, one 19
/// or 17 high at 0 (#862: run 50366315121). The text is not centred in
/// a tall field.
pub(super) fn edit_text_top(w: &crate::win32::GuestWindow, client_height: i32, line_height: i32) -> i32 {
    if let Some(rect) = w.control.format_rect.filter(|_| w.style & 0x4 != 0) {
        return rect.top;
    }
    let inset = edit_inset(w);
    if client_height >= line_height + 2 * inset {
        inset
    } else {
        0
    }
}

/// How an edit places a line narrower than its field: ES_CENTER (1),
/// ES_RIGHT (2) or at the left (0). WS_EX_RIGHT is ES_RIGHT to it:
/// Windows' WS_EX_RIGHT | WS_EX_RTLREADING edit with ES_LEFT has
/// "abcdef" (System font) from x 102 of its 146, as an ES_RIGHT one
/// (#844, #843: Server 2022 and 2025, run 50324295889).
pub(super) fn edit_align(style: u32, ex_style: u32) -> u32 {
    const WS_EX_RIGHT: u32 = 0x1000;
    match style & 0x3 {
        0 if ex_style & WS_EX_RIGHT != 0 => 2,
        align => align,
    }
}

/// The margins a TrueType font gives an edit control (WM_SETFONT, and
/// EM_SETMARGINS's EC_USEFONTINFO), as Windows does; None for a raster
/// font, which gives none. Each side's is how far the font's glyphs
/// reach past their cells there (its least side bearing, when negative:
/// `EditFont::bearings`), half the average character width (of a-z and
/// A-Z) at most. A control whose formatting rectangle (`room` wide
/// between its borders; None: its client area is empty) is narrower
/// than the two margins and two average characters keeps the margins it
/// has (`current`).
///
/// Measured (#862: Windows Server 2022 and 2025, run 50367855888; the
/// bearings are gdi32's GetCharWidthInfo's): Arial at 16 pixels,
/// bearings -11 and -11, average 9: 4 and 4; at 12, 24 and 40: 3, 7
/// and 11. Courier New at 13, bearings -2 and -1: 2 and 1; at 24, -3
/// and -2: 3 and 2. Consolas at 13, -6 and -3, average 7: 3 and 3.
/// Georgia at 16, -3 and -3, average 9: 3 and 3. Microsoft Sans Serif
/// and Lucida Console, bearings 0: none. One 150 wide made 24 wide and
/// given the font again keeps 4 and 4.
///
/// The room they need (#986: run 50504227192, both images the same,
/// `scripts/windows-oracle/margin987.c`, kept in
/// `testdata/margin987-windows.txt`): every width from 2 to 90 with no
/// border, WS_BORDER and WS_EX_CLIENTEDGE, nine fonts at six sizes, by
/// WM_SETFONT, EC_USEFONTINFO and EC_USEFONTINFO after shrinking: the
/// margins come where the room between the borders is at least the two
/// margins and twice the average (DejaVu Sans at 16, 5 and 5, average
/// 10: 30; Arial at 16: 4 + 4 + 18 = 26; Courier New at 16, 2 and 1,
/// average 10: 23), and in a control whose client area is empty.
pub(super) fn font_margins(font: &EditFont, room: Option<i32>, current: (i32, i32)) -> Option<(i32, i32)> {
    if !font.truetype {
        return None;
    }
    let half = font.average / 2;
    let side = |bearing: i32| if bearing < 0 { (-bearing).min(half) } else { 0 };
    let (left, right) = (side(font.bearings.0), side(font.bearings.1));
    let least = left + right + 2 * font.average;
    Some(match room {
        Some(room) if room < least => current,
        _ => (left, right),
    })
}

/// The width of an edit control's client area between its borders'
/// insets: what `font_margins` needs room in (None: the client area is
/// empty).
pub(super) fn edit_room(w: &crate::win32::GuestWindow) -> Option<i32> {
    let client = client_size(w).0;
    (client > 0).then(|| client - 2 * edit_inset(w))
}

/// The lines an edit control shows: one for a single-line control; a
/// multiline one's lines wrapped to its width between the margins unless
/// it scrolls sideways (ES_AUTOHSCROLL or WS_HSCROLL).
pub(super) fn window_edit_lines(shared: &crate::win32::SharedState, w: &crate::win32::GuestWindow) -> Vec<(usize, usize)> {
    edit_lines_in(&edit_font(shared, w), w)
}

pub(super) fn edit_lines_in(font: &EditFont, w: &crate::win32::GuestWindow) -> Vec<(usize, usize)> {
    if w.style & 0x4 == 0 {
        return vec![(0, w.text.len())];
    }
    let (left, right) = edit_margins(w);
    let wraps = w.style & 0x80 == 0 && w.style & 0x0010_0000 == 0;
    let width = wraps.then(|| client_size(w).0 - left - right);
    let units = edit_units(w);
    let bare = is_rich(w);
    if width.is_none() {
        return edit_lines(&w.text, bare);
    }
    // Each paragraph as Uniscribe places it, kerned (#965: Windows wraps
    // "To To To" in DejaVu Sans at 16, 58 wide kerned and 67 not, in a
    // rectangle 59 wide and not in one 56 wide; run 50497184524,
    // text964.c's `wrap` lines): a unit's advance is how far it moves
    // the caret.
    let mut advances: Vec<i32> = (0..units.len()).map(|index| font.unit_advance(&units, index)).collect();
    for (start, end) in edit_lines(&w.text, bare) {
        let Some(placed) = units.get(start..end).and_then(|line| font.placed(line)) else { continue };
        for index in start..end {
            advances[index] = placed.x(index + 1 - start) - placed.x(index - start);
        }
    }
    wrap_lines(&w.text, bare, width, |index, x| match units.get(index) {
        Some(0x09) => font.advance_at(&units, index, x),
        _ => advances.get(index).copied().unwrap_or(0),
    })
}

/// Where an edit control's text lies: its lines, the font, the shown
/// text (asterisks in a password field), and where the first shown
/// line starts in the client area.
pub(super) struct EditLayout {
    pub(super) font: EditFont,
    pub(super) lines: Vec<(usize, usize)>,
    pub(super) display: Vec<u8>,
    /// The shown text as UTF-16, a unit for each byte of `display`.
    pub(super) units: Vec<u16>,
    pub(super) multiline: bool,
    /// The first line shown.
    pub(super) scroll_line: usize,
    /// The text's left edge (the left margin less a single-line field's
    /// sideways scroll) and the first shown line's top.
    x: i32,
    pub(super) y: i32,
    /// ES_CENTER (1) or ES_RIGHT (2), and the room a line narrower than
    /// the formatting rectangle is centred or moved right in (0: none,
    /// a single-line field scrolled sideways).
    align: u32,
    room: i32,
    /// The formatting rectangle's left and width in the client area.
    rect: (i32, i32),
    /// WS_EX_RTLREADING: the paragraph is right to left.
    rtl_reading: bool,
    /// The rows laid out so far (`row`).
    rows: core::cell::RefCell<Vec<(usize, Option<std::rc::Rc<Placed>>)>>,
}

impl EditLayout {
    /// Line `row` as Uniscribe places it (`Placed`), None where the edit
    /// has it a character after another: a bitmap face, a right-to-left
    /// paragraph (`visual`), a line with a tab.
    pub(super) fn row(&self, row: usize) -> Option<std::rc::Rc<Placed>> {
        if let Some(known) = self.rows.borrow().iter().find(|known| known.0 == row) {
            return known.1.clone();
        }
        let placed = match self.lines.get(row) {
            Some(&(start, end)) if !self.rtl_reading => self.units.get(start..end).and_then(|units| self.font.placed(units)).map(std::rc::Rc::new),
            _ => None,
        };
        self.rows.borrow_mut().push((row, placed.clone()));
        placed
    }

    /// How far units `start..index` of line `row` (which starts at
    /// `start`) reach from the line's left.
    fn reach(&self, row: usize, start: usize, index: usize) -> i32 {
        match self.row(row) {
            Some(placed) => placed.x(index.saturating_sub(start)),
            None => self.font.units_width(&self.units, start, index),
        }
    }

    /// Line `row`'s width.
    fn row_width(&self, row: usize) -> i32 {
        let Some(&(start, end)) = self.lines.get(row) else { return 0 };
        if self.lines.get(row + 1).is_some_and(|next| next.0 == end) {
            // (Not the spaces a line is broken after.)
            let spaces = self.units[start..end].iter().rev().take_while(|unit| **unit == 0x20).count();
            return self.reach(row, start, end - spaces);
        }
        self.row(row).map_or_else(|| self.font.units_width(&self.units, start, end), |placed| placed.width)
    }

    pub(super) fn of(shared: &crate::win32::SharedState, w: &crate::win32::GuestWindow) -> Self {
        let font = edit_font(shared, w);
        let lines = edit_lines_in(&font, w);
        let multiline = w.style & 0x4 != 0;
        let password = edit_password(shared, w);
        let display = if password.is_some() { vec![b'*'; w.text.len()] } else { w.text.clone() };
        let units = password.map_or_else(|| edit_units(w), |unit| vec![unit; w.text.len()]);
        let (cw, ch) = client_size(w);
        let (left, right) = edit_margins(w);
        let y = edit_text_top(w, ch, font.height);
        let mut layout = Self { font, lines, display, units, multiline, scroll_line: if multiline { w.control.scroll_line.max(0) as usize } else { 0 }, x: left, y, align: edit_align(w.style, w.ex_style), room: cw - left - right, rect: (left, cw - left - right), rtl_reading: w.ex_style & 0x2000 != 0, rows: Default::default() };
        if !multiline {
            // A single-line field scrolled sideways (`edit_scroll_to_caret`),
            // never further than its text's end at the rectangle's right.
            let scrolled = w.control.scroll_x.min(layout.row_width(0) - layout.room).max(0);
            if scrolled > 0 {
                layout.x -= scrolled;
                layout.room = 0;
            }
        }
        layout
    }

    /// A single-line edit's sideways scroll with its caret at `caret`,
    /// from `scrolled` (Windows Server 2025 and 2022, #965: run
    /// 50497184524, scripts/windows-oracle/text964.c's `scroll` lines,
    /// edits 24 to 200 wide, with and without a border, centred and right
    /// aligned, the caret moved along with EM_SETSEL each way and to and
    /// fro): a caret past the formatting rectangle's right edge scrolls
    /// the text to put it at three quarters of the rectangle's width from
    /// the client area's left, one before its left edge at a quarter (in
    /// a rectangle from 7 to 83, 57 and 19), and the text never further
    /// than its end at the right edge nor back past its start.
    pub(super) fn scrolled_to(&self, caret: usize, scrolled: i32) -> i32 {
        let (left, room) = self.rect;
        let reach = self.reach(0, 0, caret);
        let x = left + reach - scrolled;
        let scrolled = if x > left + room {
            left + reach - room * 3 / 4
        } else if x < left {
            left + reach - room / 4
        } else {
            scrolled
        };
        scrolled.min(self.row_width(0) - room).max(0)
    }

    /// Where line `row` starts: the text's left edge, or with ES_RIGHT
    /// the place that ends it at the formatting rectangle's right edge
    /// (ES_CENTER: in its middle) when it is narrower. What an edit in a
    /// mirrored window is (#821: `user::rtl::edit_styles`): on Windows
    /// "abcdef" in the System font in a 146 wide client area has its
    /// characters 0, 3 and 5 at x 102, 125 and 141, ending at
    /// EM_GETRECT's right, 145 (run 50310332519 of the MIRROR guest).
    pub(super) fn line_x(&self, row: usize) -> i32 {
        if self.lines.get(row).is_none() {
            return self.x;
        }
        let spare = (self.room - self.row_width(row)).max(0);
        self.x + match self.align {
            2 => spare,
            1 => spare / 2,
            _ => 0,
        }
    }

    /// Where the caret of `w` shows: before its character, but where End
    /// put it after the last one of a line broken to the edit's width, at
    /// that line's end.
    pub(super) fn caret_position(&self, w: &crate::win32::GuestWindow) -> (i32, i32) {
        let caret = w.control.caret;
        let (x, y) = self.position(caret);
        match line_of(&self.lines, caret) {
            row if row > 0 && w.control.edit.line_end == Some(caret) && self.lines[row].0 == caret => {
                (self.line_x(row - 1) + self.row_width(row - 1), y - self.font.height)
            }
            _ => (x, y),
        }
    }

    /// The top-left of the character at `index` in client coordinates.
    pub(super) fn position(&self, index: usize) -> (i32, i32) {
        let index = index.min(self.display.len());
        let row = line_of(&self.lines, index);
        let start = self.lines[row].0.min(index);
        let index = index.min(self.lines[row].1.max(start));
        let y = self.y + (row as i32 - self.scroll_line as i32) * self.font.height;
        if let Some(order) = self.visual(row) {
            // A right-to-left paragraph's reordered line: the line's
            // first character's leading edge, else the trailing edge of
            // the character before (a right-to-left one's leading edge
            // is its right). Windows, #862 (run 50366315121), Arial -16
            // from x 5: "(abc)" has its characters at 41, 36, 19, 28
            // and 36; "12 abc" at 35, 44, 53, 31, 14, 23; "abc!?" at 19,
            // 28, 37, 45, 14.
            let (line_start, line_end) = self.lines[row];
            let (wanted, leading) = if index <= line_start { (line_start, true) } else { (index.min(line_end) - 1, false) };
            let mut pen = self.line_x(row);
            for (at, _, rtl) in order {
                let advance = self.font.unit_advance(&self.units, at);
                if at == wanted {
                    return (if leading != rtl { pen } else { pen + advance }, y);
                }
                pen += advance;
            }
        }
        (self.line_x(row) + self.reach(row, start, index), y)
    }

    /// Line `row` of a right-to-left paragraph (WS_EX_RTLREADING) as it
    /// shows, left to right: each place's character index, the unit
    /// drawn there (a bracket in a right-to-left run mirrored) and
    /// whether it reads right to left. None when the line shows in its
    /// own order: a left-to-right paragraph, letters and digits alone,
    /// or text with characters from U+0590 on (the language pack's).
    /// (#862: `gdi::rtlrun`, the order TextOut gives such text.)
    pub(super) fn visual(&self, row: usize) -> Option<Vec<(usize, u16, bool)>> {
        use crate::win32::gdi::rtlrun;
        if !self.rtl_reading {
            return None;
        }
        let &(start, end) = self.lines.get(row)?;
        let units = self.units.get(start..end)?;
        if !rtlrun::simple(units) {
            return None;
        }
        let order = rtlrun::visual(units)?;
        let levels = rtlrun::levels(units);
        Some(order.into_iter().map(|(at, unit)| (start + at, unit, levels.get(at).is_some_and(|level| level % 2 == 1))).collect())
    }

    /// The character nearest a client point (the one whose left half or
    /// the one before whose right half it is in), and its line.
    pub(super) fn hit(&self, x: i32, y: i32) -> (usize, usize) {
        let row = if self.multiline {
            (((y - self.y).div_euclid(self.font.height)) + self.scroll_line as i32).clamp(0, self.lines.len() as i32 - 1) as usize
        } else {
            0
        };
        let (start, end) = self.lines[row];
        let mut pen = self.line_x(row);
        // A right-to-left paragraph (WS_EX_RTLREADING, what an edit in a
        // mirrored window is): left of the line's text is its end, and
        // past its right its start. Windows, #843 (run 50324295889):
        // "abcdef" from 102 answers 6 at x 0 and 0 at 102; in Arial
        // at 93..141, 6 still at 141 and 0 at 142.
        if self.rtl_reading && end > start {
            if x < pen {
                return (end, row);
            }
            if x > pen + self.font.units_width(&self.units, start, end) {
                return (start, row);
            }
        }
        if let Some(order) = self.visual(row) {
            // A reordered line: each character's own half nearer its
            // leading edge is the character, the other the next one. A
            // right-to-left character has the pixels after its left
            // edge up to its right edge, a left-to-right one those from
            // its left edge to before its right; the pixel between a
            // left-to-right character and a right-to-left one after it
            // is the first one's end. Windows, #862 (run 50366315121),
            // "(abc)" in Arial -16, shown ")abc(" from x 5 with "c" at
            // 28..36 and "(" at 36..41: 5 from 0, 4 from 8, 1 from 11,
            // 2 from 15, 3 from 24, 4 from 32 (36 too), 1 from 37, 0
            // from 39.
            let mut cells = Vec::with_capacity(order.len());
            for (at, _, rtl) in order {
                let advance = self.font.unit_advance(&self.units, at);
                cells.push((at, rtl, pen, pen + advance));
                pen += advance;
            }
            if let Some(&(at, _, left, right)) = cells.iter().find(|c| c.1 && x > c.2 && x <= c.3) {
                return (if right - x < (right - left + 1) / 2 { at } else { at + 1 }, row);
            }
            if let Some(&(at, _, left, right)) = cells.iter().find(|c| !c.1 && x >= c.2 && x < c.3) {
                return (if x < left + (right - left + 1) / 2 { at } else { at + 1 }, row);
            }
            // (On an edge that is nobody's: the end of the character
            // that ends there, else of the line's first.)
            let before = cells.iter().find(|c| !c.1 && c.3 == x).or(cells.first());
            return (before.map_or(end, |c| c.0 + 1), row);
        }
        if let Some(placed) = self.row(row) {
            let hit = start + placed.hit(x - pen);
            let broken = hit == end && self.lines.get(row + 1).is_some_and(|next| next.0 == end);
            return (if broken { (end - 1).max(start) } else { hit }, row);
        }
        let left = pen;
        for index in start..end {
            let advance = self.font.advance_at(&self.units, index, pen - left);
            // (A character 7 wide at 17 is hit to 20 and the next from
            // 21, as Windows' edit: #843, run 50324295889.)
            if x < pen + (advance + 1) / 2 {
                return (index, row);
            }
            pen += advance;
        }
        // (Past a line broken to the edit's width: before the character
        // it is broken after, for its end is the next line's start.)
        let broken = self.lines.get(row + 1).is_some_and(|next| next.0 == end);
        (if broken { (end - 1).max(start) } else { end }, row)
    }
}
