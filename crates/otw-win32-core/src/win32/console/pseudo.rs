//! ConPTY's console (#2230): one with no window, shown by a terminal at
//! the other end of two pipes (VS Code's integrated terminal, mintty).
//! What the terminal writes into the input pipe is typed into the console;
//! what changes on the console's screen goes into the output pipe as text
//! and escape sequences.
//!
//! As measured on Windows Server 2025 and 2022 (`pcon2230.c`, run
//! 51837492085; testdata/pcon2230-windows.txt):
//! - the program started with PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE is in
//!   that console: a buffer as large as its window, input mode 0x1f7,
//!   output mode 7, the OEM code page both ways. NULL standard handles
//!   (STARTF_USESTDHANDLES, as node-pty gives) are the console's; without
//!   the flag it keeps duplicates of its parent's;
//! - the output starts with the screen cleared and the title, whether or
//!   not the program writes anything;
//! - the input is read as it comes, whether or not a program reads the
//!   console: Ctrl+C reaches one that sleeps;
//! - the echo of a line being typed, the colours and the cursor a program
//!   sets by call (not by sequence) are in the output too;
//! - ClosePseudoConsole ends the programs in it (0xC000013A) and the
//!   output; the program's own end ends neither.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::input::{Key, Record, ENABLE_PROCESSED_INPUT, ENABLE_VIRTUAL_TERMINAL_INPUT, ENHANCED_KEY, LEFT_ALT_PRESSED, LEFT_CTRL_PRESSED, SHIFT_PRESSED};
use super::input::{VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_INSERT, VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP};
use super::screen::{self, Cell, Screen};
use super::{codepage, raise, with, woken, Console, CTRL_CLOSE_EVENT, CTRL_C_EVENT};
use crate::win32::ipc::runtime_write;
use crate::win32::{kobj, ApiContext, GuestMemory};

const VK_PRIOR: u16 = 0x21;
const VK_NEXT: u16 = 0x22;
const VK_F1: u16 = 0x70;

/// `COMMON_LVB_LEADING_BYTE | COMMON_LVB_TRAILING_BYTE`: a cell's place in
/// a double-width character, no colour.
const HALVES: u16 = 0x300;
/// A blank rest of a row at least this long is erased, not written.
const ERASE_FROM: usize = 8;

/// How many pseudoconsoles there are (so that a call or a pipe's write can
/// tell at once there are none).
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// A console's pipes, and what the terminal is known to show.
#[derive(Clone, Debug)]
pub struct Pseudo {
    /// The process that made it, and its handles to the pipes.
    pub owner: u32,
    pub input: u32,
    pub output: u32,
    /// The pipe `input` reads, and its side of it.
    end: Option<(u64, usize)>,
    /// The start of a character, and of a sequence, not yet whole.
    utf8: Vec<u8>,
    typed: Vec<u16>,
    /// The first program came: the terminal was told of the screen.
    begun: bool,
    shown: Shown,
    /// What the terminal has yet to be sent, and whether a thread is
    /// sending: one at a time, so that nothing is out of order.
    queue: String,
    sending: bool,
}

/// What the terminal shows.
#[derive(Clone, Debug, Default)]
struct Shown {
    rows: Vec<Vec<Cell>>,
    /// Where its cursor is; past the last column after a character there.
    cursor: (i32, i32),
    hidden: bool,
    attr: u16,
    scrolled: u64,
    title: Vec<u16>,
    /// The screen buffer and its generation when last looked at.
    seen: (u32, u64),
}

// ── Output ──

/// The SGR colour (0-15) of a Windows one: red and blue change places.
fn ansi(colour: u16) -> u16 {
    (colour & 0xA) | (colour & 1) << 2 | (colour & 4) >> 2
}

impl Shown {
    /// A terminal just cleared, for `screen`.
    fn blank(screen: &Screen) -> Self {
        let (width, height) = screen.size();
        Self { rows: vec![vec![Cell::blank(screen::DEFAULT_ATTR); width as usize]; height as usize], attr: screen::DEFAULT_ATTR, scrolled: screen.scrolled, ..Self::default() }
    }

    /// The terminal shows what `c`'s screen has (it was sent what the
    /// screen was written).
    fn copy(&mut self, c: &Console) {
        let screen = c.screen();
        self.rows = (0..screen.size().1).map(|y| screen.row(y).to_vec()).collect();
        self.cursor = screen.cursor;
        self.hidden = !screen.cursor_visible;
        self.attr = screen.attr & !HALVES;
        self.scrolled = screen.scrolled;
        self.title = c.title.clone();
        self.seen = (c.active, screen.generation);
    }

    fn goto(&mut self, (x, y): (i32, i32), out: &mut String) {
        let (cx, cy) = self.cursor;
        let (width, height) = (self.rows.first().map_or(0, Vec::len) as i32, self.rows.len() as i32);
        if (x, y) == (cx, cy) {
            return;
        }
        if (x, y) == (cx - 1, cy) && cx < width {
            out.push('\x08');
        } else if (x, y) == (0, cy) {
            out.push('\r');
        } else if (x, y) == (0, cy + 1) && y < height {
            out.push_str("\r\n");
        } else {
            out.push_str(&format!("\x1b[{};{}H", y + 1, x + 1));
        }
        self.cursor = (x, y);
    }

    fn colour(&mut self, attr: u16, out: &mut String) {
        let attr = attr & !HALVES;
        if attr == self.attr {
            return;
        }
        if self.attr != screen::DEFAULT_ATTR {
            out.push_str("\x1b[m");
        }
        if attr & 0xF != screen::DEFAULT_ATTR & 0xF {
            out.push_str(&format!("\x1b[38;5;{}m", ansi(attr & 0xF)));
        }
        if attr & 0xF0 != 0 {
            out.push_str(&format!("\x1b[48;5;{}m", ansi(attr >> 4 & 0xF)));
        }
        if attr & screen::COMMON_LVB_REVERSE_VIDEO != 0 {
            out.push_str("\x1b[7m");
        }
        if attr & screen::COMMON_LVB_UNDERSCORE != 0 {
            out.push_str("\x1b[4m");
        }
        self.attr = attr;
    }

    fn name(&mut self, title: &[u16], out: &mut String) {
        if self.title != title {
            let text: String = String::from_utf16_lossy(title).chars().filter(|c| !c.is_control()).collect();
            out.push_str(&format!("\x1b]0;{text}\x07"));
            self.title = title.to_vec();
        }
    }

    /// Row `y` as `row`, from its first cell that differs to its last.
    fn row(&mut self, y: i32, row: &[Cell], out: &mut String) {
        let old = &self.rows[y as usize];
        let differs = |x: usize| old.get(x) != Some(&row[x]);
        let Some(mut x) = (0..row.len()).find(|&x| differs(x)) else { return };
        let mut end = (0..row.len()).rfind(|&x| differs(x)).map_or(x, |last| last + 1);
        if row[x].trailing() && x > 0 {
            x -= 1;
        }
        if row[end - 1].leading() && end < row.len() {
            end += 1;
        }
        // A row blank to its end is erased from where that begins.
        let last = row[row.len() - 1];
        let mut erase = false;
        if last == Cell::blank(last.attr) && last.attr & !0xFF == 0 {
            let blank = row[x..].iter().rev().take_while(|&&cell| cell == last).count();
            let from = row.len() - blank;
            if end >= from + ERASE_FROM {
                erase = true;
                end = from;
            }
        }
        while x < end {
            let cell = row[x];
            self.goto((x as i32, y), out);
            self.colour(cell.attr, out);
            let whole = cell.leading() && row.get(x + 1).is_some_and(Cell::trailing);
            // (Half a character, or a control character a program put in a
            // cell: nothing a terminal could be sent.)
            let shown = if cell.attr & HALVES != 0 && !whole { None } else { char::from_u32(cell.code()).filter(|c| !c.is_control()) };
            out.push(shown.unwrap_or(' '));
            x += if whole { 2 } else { 1 };
            self.cursor.0 = x as i32;
        }
        if erase {
            self.goto((end as i32, y), out);
            self.colour(last.attr, out);
            out.push_str("\x1b[K");
        }
        self.rows[y as usize] = row.to_vec();
    }

    /// What makes the terminal show `c`'s screen as it now is.
    fn draw(&mut self, c: &Console, out: &mut String) {
        let screen = c.screen();
        self.name(&c.title, out);
        if self.seen == (c.active, screen.generation) && self.cursor == screen.cursor && self.hidden != screen.cursor_visible {
            return;
        }
        let height = self.rows.len() as u64;
        let up = screen.scrolled.saturating_sub(self.scrolled).min(height);
        if up > 0 {
            // The rows that left go into the terminal's own scrollback.
            if self.cursor.1 != height as i32 - 1 {
                self.goto((0, height as i32 - 1), out);
            }
            self.colour(screen::DEFAULT_ATTR, out);
            let blank = vec![Cell::blank(screen::DEFAULT_ATTR); self.rows[0].len()];
            for _ in 0..up {
                out.push_str("\r\n");
                self.rows.remove(0);
                self.rows.push(blank.clone());
            }
            self.cursor = (0, height as i32 - 1);
        }
        self.scrolled = screen.scrolled;
        for y in 0..height as i32 {
            self.row(y, screen.row(y), out);
        }
        self.goto(screen.cursor, out);
        if self.hidden == screen.cursor_visible {
            self.hidden = !self.hidden;
            out.push_str(if self.hidden { "\x1b[?25l" } else { "\x1b[?25h" });
        }
        self.seen = (c.active, screen.generation);
    }
}

/// A program's text for the terminal, sequences and all. A line feed also
/// returns, as on the console; the questions the console itself answers
/// (`Screen::replies`) are not the terminal's.
fn passed(units: &[u16], mode: u32) -> String {
    let mut out = String::with_capacity(units.len());
    let mut before = '\0';
    for c in char::decode_utf16(units.iter().copied()).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)) {
        if c == '\n' && before != '\r' && mode & screen::DISABLE_NEWLINE_AUTO_RETURN == 0 {
            out.push('\r');
        }
        out.push(c);
        before = c;
    }
    for question in ["\x1b[c", "\x1b[0c", "\x1b[6n"] {
        if out.contains(question) {
            out = out.replace(question, "");
        }
    }
    out
}

/// Text a program writes to screen buffer `at` of pseudoconsole `c`: on
/// the screen, and queued for the terminal. Its sequences go as they are
/// (the terminal knows more of them than the screen does); where the
/// console does not take them, what the screen became goes instead.
pub(super) fn written(c: &mut Console, at: u32, units: &[u16]) {
    let Some(mut pseudo) = c.pseudo.take() else { return };
    let mode = c.screens.get(&at).map_or(0, |s| s.mode);
    let both = screen::ENABLE_VIRTUAL_TERMINAL_PROCESSING | screen::ENABLE_WRAP_AT_EOL_OUTPUT;
    if at == c.active && mode & both == both {
        pseudo.shown.draw(c, &mut pseudo.queue);
        pseudo.shown.colour(c.screen().attr, &mut pseudo.queue);
        pseudo.queue.push_str(&passed(units, mode));
        c.write(at, units);
        pseudo.shown.copy(c);
    } else {
        // (A line, then its line feed: none scrolls away unseen.)
        for line in units.chunk_by(|&a, &b| a != 0x0A && b != 0x0A) {
            c.write(at, line);
            pseudo.shown.draw(c, &mut pseudo.queue);
        }
    }
    c.pseudo = Some(pseudo);
}

/// Send what console `console` has for its terminal, waiting for room as
/// conhost's WriteFile does (#1581). With another thread sending, that one
/// sends it.
pub(super) fn send(ctx: &ApiContext, memory: &mut dyn GuestMemory, console: u32) {
    super::condrv::modes(console);
    loop {
        let next = with(|s| {
            let pseudo = s.consoles.get_mut(&console)?.pseudo.as_mut()?;
            if pseudo.sending || pseudo.queue.is_empty() {
                return None;
            }
            pseudo.sending = true;
            Some((pseudo.owner, pseudo.output, std::mem::take(&mut pseudo.queue)))
        });
        let Some((owner, output, text)) = next else { return };
        // (Its reader gone, the text goes nowhere. A console a host
        // program serves: to that host, #2307.)
        if super::condrv::write(console, &text) {
            super::condrv::settle(ctx, memory, console);
        } else {
            let _ = runtime_write::pseudo_console_write(ctx, memory, owner, output, text.as_bytes());
        }
        with(|s| {
            if let Some(pseudo) = s.consoles.get_mut(&console).and_then(|c| c.pseudo.as_mut()) {
                pseudo.sending = false;
            }
        });
    }
}

/// What changed on the screen of process `ctx`'s console other than by
/// writing text (the echo of a line being typed, a call that fills cells
/// or moves the cursor) goes to its terminal, when it is a pseudoconsole.
pub(super) fn show(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if ACTIVE.load(Ordering::Relaxed) == 0 {
        return;
    }
    let me = super::pid(ctx);
    let console = with(|s| {
        let id = s.console_of(me)?;
        let c = s.consoles.get_mut(&id)?;
        let mut pseudo = c.pseudo.take()?;
        pseudo.shown.draw(c, &mut pseudo.queue);
        c.pseudo = Some(pseudo);
        Some(id)
    });
    if let Some(console) = console {
        send(ctx, memory, console);
    }
}

// ── Its life ──

/// Console `c`, just made, is a pseudoconsole of `columns` x `lines` with
/// `owner`'s handles `input` and `output`.
pub(super) fn made(c: &mut Console, (columns, lines): (i32, i32), owner: u32, (input, output): (u32, u32), end: Option<(u64, usize)>) {
    for screen in c.screens.values_mut() {
        screen.fit_buffer(columns, lines);
    }
    let shown = Shown::blank(c.screen());
    c.pseudo = Some(Pseudo { owner, input, output, end, utf8: Vec::new(), typed: Vec::new(), begun: false, shown, queue: String::new(), sending: false });
    ACTIVE.fetch_add(1, Ordering::SeqCst);
}

/// ResizePseudoConsole: the buffer is as large as the window, and the
/// terminal, which moved its own lines as it saw fit, is told all of it.
pub(super) fn resized(c: &mut Console, (columns, lines): (i32, i32)) {
    if c.screen().size() == (columns, lines) {
        return;
    }
    for screen in c.screens.values_mut() {
        screen.fit_buffer(columns, lines);
    }
    c.input.push_back(Record::Size(columns as i16, lines as i16));
    let Some(mut pseudo) = c.pseudo.take() else { return };
    let hidden = pseudo.shown.hidden;
    let title = std::mem::take(&mut pseudo.shown.title);
    pseudo.shown = Shown { hidden, title, ..Shown::blank(c.screen()) };
    if pseudo.begun {
        pseudo.queue.push_str("\x1b[2J\x1b[m\x1b[H");
        pseudo.shown.draw(c, &mut pseudo.queue);
    }
    c.pseudo = Some(pseudo);
}

/// The first program of a pseudoconsole starts: the terminal gets a clear
/// screen and the title. (There is no guest memory to wait with; nothing
/// is in the pipe before it, and what has no room stays in the pipe.)
pub(super) fn begun(console: u32, title: &str) {
    // (A console a host program serves: connected to it first, #2307.)
    let served = super::condrv::begin(console, title);
    let first = with(|s| {
        let c = s.consoles.get_mut(&console)?;
        if c.pseudo.as_ref()?.begun {
            return None;
        }
        if c.title.is_empty() {
            c.title = title.encode_utf16().collect();
            c.original_title = c.title.clone();
        }
        let title = c.title.clone();
        let pseudo = c.pseudo.as_mut()?;
        pseudo.begun = true;
        let mut out = String::from("\x1b[2J\x1b[m\x1b[H");
        pseudo.shown.name(&title, &mut out);
        out.push_str("\x1b[?25h");
        Some((pseudo.owner, pseudo.output, out))
    });
    if let Some((owner, output, out)) = first {
        if !served || !super::condrv::write(console, &out) {
            runtime_write::pseudo_console_post(owner, output, out.as_bytes());
        }
    }
}

/// ClosePseudoConsole: the programs in it are told, which ends them, and
/// the output ends.
pub(super) fn close(console: u32) {
    // (In one look: of callers at once, one tells the programs, and each
    // returns with them told and the console closed.)
    let taken = with(|s| {
        let pseudo = s.consoles.get_mut(&console)?.pseudo.take()?;
        let targets = s.raise_targets(console, CTRL_CLOSE_EVENT, None);
        s.consoles.get_mut(&console)?.closed = true;
        Some((pseudo, targets))
    });
    let Some((pseudo, targets)) = taken else { return };
    woken(console, targets);
    ACTIVE.fetch_sub(1, Ordering::SeqCst);
    kobj::with(|k| {
        k.close(pseudo.owner, pseudo.input);
        k.close(pseudo.owner, pseudo.output);
    });
    kobj::notify();
}

/// Process `pid` ended: the pseudoconsoles it made and did not close are
/// closed, their programs told as by ClosePseudoConsole (#2914;
/// conpty2914.c, run 52665074076, Windows Server 2022 and 2025: after the
/// maker's ExitProcess or TerminateProcess each ends with 0xC000013A at
/// once, its handler told CTRL_CLOSE_EVENT). Alacritty leaves its own so
/// when its window is closed, and its cmd.exe ran on.
pub fn close_made_by(pid: u32) {
    if ACTIVE.load(Ordering::Relaxed) == 0 {
        return;
    }
    let made: Vec<u32> = with(|s| s.consoles.values().filter(|c| c.pseudo.as_ref().is_some_and(|p| p.owner == pid)).map(|c| c.id).collect());
    for console in made {
        close(console);
    }
}

// ── Input ──

/// Bytes were written into side `side` of `pipe`: when a pseudoconsole
/// reads it, they are typed into its console now. No lock may be held.
pub fn pipe_written(pipe: u64, side: usize) {
    if ACTIVE.load(Ordering::Relaxed) == 0 {
        return;
    }
    // One at a time: two writes' bytes stay in their order.
    static READING: OnceLock<Mutex<()>> = OnceLock::new();
    let _reading = READING.get_or_init(|| Mutex::new(())).lock().unwrap_or_else(|p| p.into_inner());
    let console = with(|s| s.consoles.values().find(|c| c.pseudo.as_ref().is_some_and(|p| p.end == Some((pipe, side)))).map(|c| c.id));
    let Some(console) = console else { return };
    loop {
        let bytes = runtime_write::pseudo_console_read((pipe, side));
        if bytes.is_empty() {
            return;
        }
        let events = with(|s| s.consoles.get_mut(&console).map(|c| typed(c, &bytes)).unwrap_or_default());
        for event in events {
            raise(console, event);
        }
        super::input_came(console);
    }
}

/// Bytes the terminal sent, typed into the console: the ctrl events they
/// raise.
pub(super) fn typed(c: &mut Console, bytes: &[u8]) -> Vec<u32> {
    let Some(pseudo) = c.pseudo.as_mut() else { return Vec::new() };
    let mut units = std::mem::take(&mut pseudo.typed);
    units.extend(codepage::decode(codepage::UTF8, bytes, &mut pseudo.utf8));
    let mut events = Vec::new();
    let mut rest = &units[..];
    while let Some((press, used)) = next(rest) {
        let (text, after) = rest.split_at(used);
        rest = after;
        events.extend(take(c, press, text));
    }
    let left = rest.to_vec();
    if let Some(pseudo) = c.pseudo.as_mut() {
        pseudo.typed = left;
    }
    events
}

/// What a piece of the terminal's input is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    /// A key with the modifiers in its state held, pressed and let go.
    Key(Key),
    /// A key event told whole (`ESC [ ... _`).
    Event(Key),
    Focus(bool),
    /// A sequence that is no key.
    Nothing,
}

fn take(c: &mut Console, press: Press, text: &[u16]) -> Option<u32> {
    let as_text = c.input_mode & ENABLE_VIRTUAL_TERMINAL_INPUT != 0;
    let unit = |ch: u16| Record::Key(Key { down: true, repeat: 1, ch, ..Key::default() });
    if as_text && text.len() > 1 && matches!(press, Press::Key(_) | Press::Nothing) {
        // A sequence is its characters, nothing going up.
        c.input.extend(text.iter().map(|&ch| unit(ch)));
        return None;
    }
    match press {
        Press::Key(key) => {
            if key.ch == 3 && c.input_mode & ENABLE_PROCESSED_INPUT != 0 {
                return c.type_key(key).filter(|&event| event == CTRL_C_EVENT);
            }
            // (Ctrl+C alone comes with no press of Ctrl, as on Windows.)
            let held: Vec<(u16, u32)> = [(VK_SHIFT, SHIFT_PRESSED), (VK_MENU, LEFT_ALT_PRESSED), (VK_CONTROL, LEFT_CTRL_PRESSED)]
                .into_iter()
                .filter(|&(_, bit)| key.state & bit != 0 && key.ch != 3)
                .collect();
            let mut state = 0;
            for &(vk, bit) in &held {
                state |= bit;
                c.input.push_back(Record::Key(Key { state, ..Key { vk, ..modifier() } }));
            }
            // With ENABLE_VIRTUAL_TERMINAL_INPUT the program gets what the
            // terminal sent, a unit at a time; the key goes up as itself.
            if as_text {
                c.input.extend(text.iter().map(|&ch| unit(ch)));
            } else {
                c.input.push_back(Record::Key(key));
            }
            c.input.push_back(Record::Key(Key { down: false, ..key }));
            for &(vk, bit) in held.iter().rev() {
                state &= !bit;
                c.input.push_back(Record::Key(Key { down: false, state, ..Key { vk, ..modifier() } }));
            }
        }
        Press::Event(key) if as_text && key.down && key.ch != 0 => c.input.push_back(unit(key.ch)),
        Press::Event(key) => return c.type_key(key),
        Press::Focus(_) if as_text => {}
        Press::Focus(on) => c.input.push_back(Record::Focus(on)),
        Press::Nothing => {}
    }
    None
}

/// A key event a console's host program read from its terminal (#2307):
/// typed as one the terminal told whole.
pub(super) fn keyed(c: &mut Console, key: Key) -> Option<u32> {
    take(c, Press::Event(key), &[])
}

/// Shift, Ctrl or Alt going down.
fn modifier() -> Key {
    Key { down: true, repeat: 1, ..Key::default() }
}

/// The first key of `units` and how many of them it is; None when there is
/// no more, or the rest is the start of a sequence. An escape character
/// that ends what was written is the Escape key.
fn next(units: &[u16]) -> Option<(Press, usize)> {
    const ESC: u16 = 0x1B;
    const CSI: u16 = b'[' as u16;
    const SS3: u16 = b'O' as u16;
    let first = *units.first()?;
    match (first, units.get(1).copied()) {
        (ESC, None | Some(ESC)) => Some((Press::Key(character(ESC)), 1)),
        (ESC, Some(CSI)) => {
            let length = units[2..].iter().position(|&c| (0x40..=0x7E).contains(&c))? + 3;
            let text: String = units[2..length - 1].iter().map(|&c| c as u8 as char).collect();
            Some((sequence(&text, units[length - 1] as u8), length))
        }
        (ESC, Some(SS3)) if units.get(2).is_some_and(|&c| cursor_key(c as u8).is_some() || function_key(c as u8).is_some()) => {
            let vk = cursor_key(units[2] as u8).or(function_key(units[2] as u8))?;
            Some((Press::Key(Key { vk, ..modifier() }), 3))
        }
        (ESC, Some(c)) => {
            let key = character(c);
            Some((Press::Key(Key { state: key.state | LEFT_ALT_PRESSED, ..key }), 2))
        }
        (c, _) => Some((Press::Key(character(c)), 1)),
    }
}

/// The key that types `c`, going down, as a US keyboard has it.
fn character(c: u16) -> Key {
    let key = |vk, ch, state| Key { vk, ch, state, ..modifier() };
    match c {
        0x7F => key(VK_BACK, 0x08, 0),
        0x08 => key(VK_BACK, 0x7F, LEFT_CTRL_PRESSED),
        0x09 | 0x0D | 0x1B => Key::char(c),
        0x0A => key(VK_RETURN, c, LEFT_CTRL_PRESSED),
        0x01..=0x1A => key(c + 0x40, c, LEFT_CTRL_PRESSED),
        _ => {
            const US: u32 = 0x0409_0409;
            let wanted = if c < 0x20 { c + 0x40 } else { c };
            let scan = crate::win32::kbdapi::vk_key_scan(u32::from(wanted), US) as u16;
            let mut state = 0;
            if scan == 0xFFFF {
                return key(0, c, state);
            }
            if scan & 0x100 != 0 {
                state |= SHIFT_PRESSED;
            }
            if c < 0x20 || scan & 0x200 != 0 {
                state |= LEFT_CTRL_PRESSED;
            }
            key(scan & 0xFF, c, state)
        }
    }
}

fn cursor_key(last: u8) -> Option<u16> {
    Some(match last {
        b'A' => VK_UP,
        b'B' => VK_DOWN,
        b'C' => VK_RIGHT,
        b'D' => VK_LEFT,
        b'H' => VK_HOME,
        b'F' => VK_END,
        _ => return None,
    })
}

fn function_key(last: u8) -> Option<u16> {
    (b'P'..=b'S').contains(&last).then(|| VK_F1 + u16::from(last - b'P'))
}

/// The key `ESC [ text last` is.
fn sequence(text: &str, last: u8) -> Press {
    let numbers: Vec<u32> = text.split(';').map(|n| n.parse().unwrap_or(0)).collect();
    let number = |i: usize| numbers.get(i).copied().unwrap_or(0);
    // The second number: 1 and Shift 1, Alt 2, Ctrl 4.
    let held = number(1).saturating_sub(1);
    let state = [(1, SHIFT_PRESSED), (2, LEFT_ALT_PRESSED), (4, LEFT_CTRL_PRESSED)].into_iter().filter(|&(bit, _)| held & bit != 0).fold(0, |state, (_, key)| state | key);
    let key = |vk: u16, more: u32| Press::Key(Key { vk, state: state | more, ..modifier() });
    if let Some(vk) = cursor_key(last) {
        return key(vk, ENHANCED_KEY);
    }
    if let Some(vk) = function_key(last) {
        return key(vk, 0);
    }
    match last {
        b'Z' => Press::Key(Key { vk: VK_TAB, ch: 9, state: SHIFT_PRESSED, ..modifier() }),
        b'I' => Press::Focus(true),
        b'O' => Press::Focus(false),
        b'~' => match number(0) {
            1 => key(VK_HOME, ENHANCED_KEY),
            2 => key(VK_INSERT, ENHANCED_KEY),
            3 => key(VK_DELETE, ENHANCED_KEY),
            4 => key(VK_END, ENHANCED_KEY),
            5 => key(VK_PRIOR, ENHANCED_KEY),
            6 => key(VK_NEXT, ENHANCED_KEY),
            n @ 11..=15 => key(VK_F1 + n as u16 - 11, 0),
            n @ 17..=21 => key(VK_F1 + n as u16 - 12, 0),
            n @ 23..=24 => key(VK_F1 + n as u16 - 13, 0),
            _ => Press::Nothing,
        },
        // Win32 input: key ; scan code ; character ; down ; state ; repeat.
        b'_' => Press::Event(Key {
            down: number(3) != 0,
            repeat: number(5).max(1) as u16,
            vk: number(0) as u16,
            scan: number(1) as u16,
            ch: number(2) as u16,
            state: number(4),
        }),
        _ => Press::Nothing,
    }
}

#[cfg(test)]
#[path = "pseudo_tests.rs"]
mod tests;
