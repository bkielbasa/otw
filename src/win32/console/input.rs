//! A console's input: the events typed into it (`INPUT_RECORD`s, as
//! ReadConsoleInput returns them), and the line editing a read in line
//! mode does — the line is echoed as it is typed, Backspace, the arrow
//! keys, Home and End, Escape and the history of lines (Up and Down) work
//! on it, and the read ends with Enter.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::screen::Screen;

pub const ENABLE_PROCESSED_INPUT: u32 = 0x1;
pub const ENABLE_LINE_INPUT: u32 = 0x2;
pub const ENABLE_ECHO_INPUT: u32 = 0x4;
pub const ENABLE_WINDOW_INPUT: u32 = 0x8;
pub const ENABLE_MOUSE_INPUT: u32 = 0x10;
pub const ENABLE_INSERT_MODE: u32 = 0x20;
pub const ENABLE_QUICK_EDIT_MODE: u32 = 0x40;
pub const ENABLE_EXTENDED_FLAGS: u32 = 0x80;
pub const ENABLE_VIRTUAL_TERMINAL_INPUT: u32 = 0x200;

pub const KEY_EVENT: u16 = 0x1;
pub const MOUSE_EVENT: u16 = 0x2;
pub const WINDOW_BUFFER_SIZE_EVENT: u16 = 0x4;
pub const FOCUS_EVENT: u16 = 0x10;

pub const RIGHT_ALT_PRESSED: u32 = 0x1;
pub const LEFT_ALT_PRESSED: u32 = 0x2;
pub const RIGHT_CTRL_PRESSED: u32 = 0x4;
pub const LEFT_CTRL_PRESSED: u32 = 0x8;
pub const SHIFT_PRESSED: u32 = 0x10;
pub const ENHANCED_KEY: u32 = 0x100;

pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_END: u16 = 0x23;
pub const VK_HOME: u16 = 0x24;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;
pub const VK_INSERT: u16 = 0x2D;
pub const VK_DELETE: u16 = 0x2E;

/// A key going down or up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Key {
    pub down: bool,
    pub repeat: u16,
    pub vk: u16,
    pub scan: u16,
    /// The character it types (0 for none).
    pub ch: u16,
    /// `*_PRESSED` and `ENHANCED_KEY`.
    pub state: u32,
}

impl Key {
    /// The key typing `ch`, going down.
    pub fn char(ch: u16) -> Self {
        let vk = match ch {
            0x0D => VK_RETURN,
            0x08 => VK_BACK,
            0x09 => VK_TAB,
            0x1B => VK_ESCAPE,
            0x61..=0x7A => ch - 0x20,
            0x30..=0x39 | 0x41..=0x5A => ch,
            0x20 => 0x20,
            _ => 0,
        };
        Self { down: true, repeat: 1, vk, scan: 0, ch, state: 0 }
    }

    /// A key with no character (an arrow, Home), going down.
    pub fn virtual_key(vk: u16) -> Self {
        Self { down: true, repeat: 1, vk, scan: 0, ch: 0, state: ENHANCED_KEY }
    }

    pub fn ctrl(&self) -> bool {
        self.state & (LEFT_CTRL_PRESSED | RIGHT_CTRL_PRESSED) != 0
    }
}

/// One event of the input (`INPUT_RECORD`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Record {
    Key(Key),
    Mouse { x: i16, y: i16, buttons: u32, state: u32, flags: u32 },
    Size(i16, i16),
    Focus(bool),
}

impl Record {
    /// Its 20 bytes, as ReadConsoleInput writes them (`wide` for the W
    /// form; the A form gives the character in the console's code page).
    pub fn to_bytes(&self, narrow: impl Fn(u16) -> u16) -> [u8; 20] {
        let mut out = [0u8; 20];
        let put16 = |out: &mut [u8; 20], at: usize, v: u16| out[at..at + 2].copy_from_slice(&v.to_le_bytes());
        let put32 = |out: &mut [u8; 20], at: usize, v: u32| out[at..at + 4].copy_from_slice(&v.to_le_bytes());
        match *self {
            Record::Key(key) => {
                put16(&mut out, 0, KEY_EVENT);
                put32(&mut out, 4, u32::from(key.down));
                put16(&mut out, 8, key.repeat.max(1));
                put16(&mut out, 10, key.vk);
                put16(&mut out, 12, key.scan);
                put16(&mut out, 14, narrow(key.ch));
                put32(&mut out, 16, key.state);
            }
            Record::Mouse { x, y, buttons, state, flags } => {
                put16(&mut out, 0, MOUSE_EVENT);
                put16(&mut out, 4, x as u16);
                put16(&mut out, 6, y as u16);
                put32(&mut out, 8, buttons);
                put32(&mut out, 12, state);
                put32(&mut out, 16, flags);
            }
            Record::Size(x, y) => {
                put16(&mut out, 0, WINDOW_BUFFER_SIZE_EVENT);
                put16(&mut out, 4, x as u16);
                put16(&mut out, 6, y as u16);
            }
            Record::Focus(set) => {
                put16(&mut out, 0, FOCUS_EVENT);
                put32(&mut out, 4, u32::from(set));
            }
        }
        out
    }

    /// The record WriteConsoleInput was given.
    pub fn from_bytes(bytes: &[u8], wide: impl Fn(u16) -> u16) -> Option<Self> {
        let get16 = |at: usize| bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        let get32 = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        Some(match get16(0)? {
            KEY_EVENT => Record::Key(Key {
                down: get32(4)? != 0,
                repeat: get16(8)?,
                vk: get16(10)?,
                scan: get16(12)?,
                ch: wide(get16(14)?),
                state: get32(16)?,
            }),
            MOUSE_EVENT => Record::Mouse { x: get16(4)? as i16, y: get16(6)? as i16, buttons: get32(8)?, state: get32(12)?, flags: get32(16)? },
            WINDOW_BUFFER_SIZE_EVENT => Record::Size(get16(4)? as i16, get16(6)? as i16),
            FOCUS_EVENT => Record::Focus(get32(4)? != 0),
            _ => return None,
        })
    }
}

/// How a key changed the line being read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    /// Still reading.
    Pending,
    /// Enter: the line, with its `\r\n`.
    Done(Vec<u16>),
    /// Ctrl+C (in processed mode): the line is dropped.
    Interrupted,
}

/// The line a read in line mode is building.
#[derive(Clone, Debug, Default)]
pub struct LineEditor {
    line: Vec<u16>,
    pos: usize,
    /// Where the line starts on the screen, and the screen's scroll count
    /// then (rows that scroll off move it up).
    start: Option<((i32, i32), u64)>,
    /// How many cells the echo took last time (to blank what is left).
    shown: usize,
    pub history: Vec<Vec<u16>>,
    browse: Option<usize>,
    overwrite: bool,
}

impl LineEditor {
    pub fn is_empty(&self) -> bool {
        self.line.is_empty() && self.start.is_none()
    }

    /// Take a key. With `echo`, the screen shows the line as it changes.
    pub fn key(&mut self, key: &Key, screen: &mut Screen, echo: bool, processed: bool) -> Edit {
        if !key.down {
            return Edit::Pending;
        }
        if self.start.is_none() {
            self.start = Some((screen.cursor, screen.scrolled));
            self.shown = 0;
        }
        if processed && key.ctrl() && (key.vk == b'C' as u16 || key.ch == 3) {
            if echo {
                self.move_cursor(screen, self.line.len());
                screen.write_plain(&[b'^' as u16, b'C' as u16]);
            }
            self.reset();
            return Edit::Interrupted;
        }
        match (key.vk, key.ch) {
            (VK_RETURN, _) | (_, 0x0D) => {
                if echo {
                    self.move_cursor(screen, self.line.len());
                    screen.write(&[0x0D, 0x0A]);
                }
                let mut line = std::mem::take(&mut self.line);
                if !line.is_empty() && self.history.last() != Some(&line) {
                    self.history.push(line.clone());
                    if self.history.len() > 50 {
                        self.history.remove(0);
                    }
                }
                self.reset();
                line.extend_from_slice(&[0x0D, 0x0A]);
                return Edit::Done(line);
            }
            (VK_BACK, _) | (_, 0x08) => {
                if self.pos > 0 {
                    self.pos -= 1;
                    self.line.remove(self.pos);
                }
            }
            (VK_DELETE, _) => {
                if self.pos < self.line.len() {
                    self.line.remove(self.pos);
                }
            }
            (VK_LEFT, 0) => self.pos = self.pos.saturating_sub(1),
            (VK_RIGHT, 0) => self.pos = (self.pos + 1).min(self.line.len()),
            (VK_HOME, 0) => self.pos = 0,
            (VK_END, 0) => self.pos = self.line.len(),
            (VK_INSERT, 0) => self.overwrite = !self.overwrite,
            (VK_ESCAPE, _) => {
                self.line.clear();
                self.pos = 0;
            }
            (VK_UP, 0) | (VK_DOWN, 0) => {
                if self.history.is_empty() {
                    return Edit::Pending;
                }
                let last = self.history.len() - 1;
                let index = match (self.browse, key.vk == VK_UP) {
                    (None, true) => last,
                    (None, false) => return Edit::Pending,
                    (Some(i), true) => i.saturating_sub(1),
                    (Some(i), false) => (i + 1).min(last),
                };
                self.browse = Some(index);
                self.line = self.history[index].clone();
                self.pos = self.line.len();
            }
            (_, 0) => return Edit::Pending,
            (_, ch) => {
                if self.overwrite && self.pos < self.line.len() {
                    self.line[self.pos] = ch;
                } else {
                    self.line.insert(self.pos, ch);
                }
                self.pos += 1;
            }
        }
        if echo {
            self.redraw(screen);
        }
        Edit::Pending
    }

    /// Drop the line being edited (Ctrl+C), keeping the history.
    pub fn cancel(&mut self) {
        self.reset();
    }

    fn reset(&mut self) {
        self.line.clear();
        self.pos = 0;
        self.start = None;
        self.shown = 0;
        self.browse = None;
    }

    /// Where the line starts now.
    fn origin(&self, screen: &Screen) -> (i32, i32) {
        let ((x, y), scrolled) = self.start.unwrap_or((screen.cursor, screen.scrolled));
        (x, y - (screen.scrolled - scrolled) as i32)
    }

    /// The screen position of character `index` of the line.
    fn position(&self, screen: &Screen, index: usize) -> (i32, i32) {
        let (width, _) = screen.size();
        let (x, y) = self.origin(screen);
        let offset = x + display_width(&self.line[..index.min(self.line.len())]) as i32;
        (offset % width, y + offset / width)
    }

    fn move_cursor(&self, screen: &mut Screen, index: usize) {
        let (x, y) = self.position(screen, index);
        let (_, height) = screen.size();
        if y >= 0 && y < height {
            screen.set_cursor(x, y);
        }
    }

    fn redraw(&mut self, screen: &mut Screen) {
        let (x, y) = self.origin(screen);
        let (_, height) = screen.size();
        if y < 0 || y >= height {
            return;
        }
        screen.set_cursor(x, y);
        let shown: Vec<u16> = self.line.iter().flat_map(|&c| visible(c)).collect();
        let blanks = self.shown.saturating_sub(shown.len());
        screen.write_plain(&shown);
        // What is left of a longer line before.
        let (cx, cy) = screen.cursor;
        let (width, _) = screen.size();
        let (_, top) = self.origin(screen);
        let _ = top;
        let mut rest = blanks;
        let (mut bx, mut by) = (cx, cy);
        while rest > 0 && by < height {
            screen.write_chars_at(bx, by, &[b' ' as u16]);
            bx += 1;
            if bx == width {
                bx = 0;
                by += 1;
            }
            rest -= 1;
        }
        self.shown = shown.len();
        self.move_cursor(screen, self.pos);
    }
}

/// How a typed character is echoed: control characters as `^X`.
fn visible(c: u16) -> Vec<u16> {
    if c < 0x20 {
        vec![b'^' as u16, c + 0x40]
    } else {
        vec![c]
    }
}

fn display_width(text: &[u16]) -> usize {
    text.iter().map(|&c| if c < 0x20 { 2 } else { 1 }).sum()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn type_text(editor: &mut LineEditor, screen: &mut Screen, text: &str) -> Edit {
        let mut last = Edit::Pending;
        for c in text.encode_utf16() {
            last = editor.key(&Key::char(c), screen, true, true);
        }
        last
    }

    #[test]
    fn a_line_is_echoed_and_ends_with_enter() {
        let mut screen = Screen::new(20, 5, 20, 5);
        screen.write(&"C:\\>".encode_utf16().collect::<Vec<_>>());
        let mut editor = LineEditor::default();
        assert_eq!(type_text(&mut editor, &mut screen, "dirx"), Edit::Pending);
        assert_eq!(screen.line_text(0), "C:\\>dirx");
        editor.key(&Key::char(0x08), &mut screen, true, true);
        assert_eq!(screen.line_text(0), "C:\\>dir");
        let done = editor.key(&Key::char(0x0D), &mut screen, true, true);
        assert_eq!(done, Edit::Done("dir\r\n".encode_utf16().collect()));
        assert_eq!(screen.cursor, (0, 1));
    }

    #[test]
    fn editing_in_the_middle_and_history() {
        let mut screen = Screen::new(20, 5, 20, 5);
        let mut editor = LineEditor::default();
        type_text(&mut editor, &mut screen, "ac");
        editor.key(&Key::virtual_key(VK_LEFT), &mut screen, true, true);
        type_text(&mut editor, &mut screen, "b");
        editor.key(&Key::virtual_key(VK_END), &mut screen, true, true);
        assert_eq!(type_text(&mut editor, &mut screen, "\r"), Edit::Done("abc\r\n".encode_utf16().collect()));
        type_text(&mut editor, &mut screen, "zzzz");
        editor.key(&Key::virtual_key(VK_UP), &mut screen, true, true);
        assert_eq!(screen.line_text(1), "abc", "the longer line before is blanked");
        assert_eq!(type_text(&mut editor, &mut screen, "\r"), Edit::Done("abc\r\n".encode_utf16().collect()));
    }

    #[test]
    fn escape_clears_and_ctrl_c_interrupts() {
        let mut screen = Screen::new(20, 5, 20, 5);
        let mut editor = LineEditor::default();
        type_text(&mut editor, &mut screen, "oops");
        editor.key(&Key::char(0x1B), &mut screen, true, true);
        assert_eq!(screen.line_text(0), "");
        type_text(&mut editor, &mut screen, "x");
        let ctrl_c = Key { ch: 3, vk: b'C' as u16, state: LEFT_CTRL_PRESSED, ..Key::char(3) };
        assert_eq!(editor.key(&ctrl_c, &mut screen, true, true), Edit::Interrupted);
        assert_eq!(screen.line_text(0), "x^C");
    }

    #[test]
    fn without_echo_nothing_is_shown() {
        let mut screen = Screen::new(20, 5, 20, 5);
        let mut editor = LineEditor::default();
        for c in "secret\r".encode_utf16() {
            editor.key(&Key::char(c), &mut screen, false, true);
        }
        assert_eq!(screen.line_text(0), "");
    }

    #[test]
    fn records_round_trip() {
        let key = Record::Key(Key { down: true, repeat: 1, vk: 0x41, scan: 0x1E, ch: 0x61, state: SHIFT_PRESSED });
        let bytes = key.to_bytes(|c| c);
        assert_eq!(&bytes[0..2], &[1, 0]);
        assert_eq!(&bytes[14..16], &[0x61, 0]);
        assert_eq!(Record::from_bytes(&bytes, |c| c), Some(key));
        let size = Record::Size(80, 25);
        assert_eq!(Record::from_bytes(&size.to_bytes(|c| c), |c| c), Some(size));
    }
}
