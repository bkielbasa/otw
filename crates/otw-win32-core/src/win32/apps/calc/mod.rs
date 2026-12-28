//! OTW's Calculator (#2412): `calc.exe`, which OTW carries out itself. A
//! window that draws its own display and keys.
//!
//! - The standard view is a pocket calculator (`engine`): the four
//!   operations, %, 1/x, x², √, ±, the memory keys.
//! - The scientific view takes a formula and works it out with the usual
//!   precedence (`expr`): parentheses, powers, factorials, logarithms,
//!   the trigonometric functions in degrees or radians, π and e.
//! - Numbers are decimal (`decimal`): 0.1 + 0.2 is 0.3. Nineteen digits
//!   are kept and sixteen shown, halves rounded away from zero. Dividing
//!   by zero, a number past 10^10000 and a function outside its domain
//!   are said in words.
//! - The last results are kept (View, History); a click takes one back.
//!   The display is copied and pasted (Ctrl+C, Ctrl+V), and the keyboard
//!   types what the keys do.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::ui;
use crate::win32::user::{self, CreateParams};
use crate::win32::{ApiContext, GuestMemory};

pub mod decimal;
pub mod engine;
pub mod expr;
pub mod functions;

#[cfg(test)]
mod tests;

use engine::{Calculator, Key, Memory, Op, View};
use functions::Angle;

pub const CLASS: &str = "OTW_Calculator";
const CAPTION: &str = "Calculator";

const WM_DESTROY: u32 = 0x0002;
const WM_PAINT: u32 = 0x000F;
const WM_CLOSE: u32 = 0x0010;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_KEYDOWN: u32 = 0x0100;
const WM_CHAR: u32 = 0x0102;
const WM_COMMAND: u32 = 0x0111;
const WM_INITMENUPOPUP: u32 = 0x0117;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;

/// WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX: not sized.
const STYLE: u32 = 0x00CA_0000;
const CW_USEDEFAULT: u32 = 0x8000_0000;

/// The menu's commands.
pub mod id {
    pub const STANDARD: u32 = 101;
    pub const SCIENTIFIC: u32 = 102;
    pub const HISTORY: u32 = 103;
    pub const EXIT: u32 = 104;
    pub const COPY: u32 = 201;
    pub const PASTE: u32 = 202;
    pub const CLEAR_HISTORY: u32 = 203;
}

pub const MENUS: &[(&str, &[(u32, &str)])] = &[
    ("&View", &[(id::STANDARD, "&Standard"), (id::SCIENTIFIC, "S&cientific"), (0, ""), (id::HISTORY, "&History"), (0, ""), (id::EXIT, "E&xit")]),
    ("&Edit", &[(id::COPY, "&Copy\tCtrl+C"), (id::PASTE, "&Paste\tCtrl+V"), (0, ""), (id::CLEAR_HISTORY, "Clear &history")]),
];

// ── The keys ─────────────────────────────────────────────────────────────

/// What a key is drawn as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Digit,
    Operator,
    Function,
    Equals,
    Memory,
}

/// A key on the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Button {
    pub label: &'static str,
    pub key: Key,
    pub kind: Kind,
}

const fn key(label: &'static str, key: Key, kind: Kind) -> Button {
    Button { label, key, kind }
}

const fn digit(label: &'static str, value: u8) -> Button {
    key(label, Key::Digit(value), Kind::Digit)
}

const fn function(label: &'static str, text: &'static str) -> Button {
    key(label, Key::Insert(text), Kind::Function)
}

/// The row of memory keys, across the window.
pub const MEMORY: [Button; 5] = [
    key("MC", Key::Memory(Memory::Clear), Kind::Memory),
    key("MR", Key::Memory(Memory::Recall), Kind::Memory),
    key("M+", Key::Memory(Memory::Add), Kind::Memory),
    key("M−", Key::Memory(Memory::Subtract), Kind::Memory),
    key("MS", Key::Memory(Memory::Store), Kind::Memory),
];

/// The keys of both views, four across.
pub const STANDARD: [[Button; 4]; 6] = [
    [key("%", Key::Percent, Kind::Function), key("CE", Key::ClearEntry, Kind::Function), key("C", Key::Clear, Kind::Function), key("←", Key::Backspace, Kind::Function)],
    [key("1/x", Key::Reciprocal, Kind::Function), key("x²", Key::Square, Kind::Function), key("√", Key::Root, Kind::Function), key("÷", Key::Op(Op::Div), Kind::Operator)],
    [digit("7", 7), digit("8", 8), digit("9", 9), key("×", Key::Op(Op::Mul), Kind::Operator)],
    [digit("4", 4), digit("5", 5), digit("6", 6), key("−", Key::Op(Op::Sub), Kind::Operator)],
    [digit("1", 1), digit("2", 2), digit("3", 3), key("+", Key::Op(Op::Add), Kind::Operator)],
    [key("±", Key::Negate, Kind::Digit), digit("0", 0), key(".", Key::Point, Kind::Digit), key("=", Key::Equals, Kind::Equals)],
];

/// The scientific view's own, three across to their left. (The first
/// one's label is the angle's measure, DEG or RAD.)
pub const SCIENTIFIC: [[Button; 3]; 6] = [
    [key("DEG", Key::Angle, Kind::Function), function("(", "("), function(")", ")")],
    [function("sin", "sin("), function("cos", "cos("), function("tan", "tan(")],
    [function("asin", "asin("), function("acos", "acos("), function("atan", "atan(")],
    [function("ln", "ln("), function("log", "log("), function("exp", "exp(")],
    [function("x^y", "^"), function("n!", "!"), function("|x|", "abs(")],
    [function("π", "π"), function("e", "e"), function("Ans", "Ans")],
];

// ── Where things are ─────────────────────────────────────────────────────

type Rect = (i32, i32, i32, i32);

const MARGIN: i32 = 10;
const GAP: i32 = 4;
const KEY: (i32, i32) = (56, 38);
const MEMORY_HEIGHT: i32 = 26;
const DISPLAY_HEIGHT: i32 = 72;
/// The display's upper line (what is being worked out).
const EXPRESSION_HEIGHT: i32 = 24;
pub const HISTORY_WIDTH: i32 = 210;
const HISTORY_TITLE: i32 = 26;
const HISTORY_ROW: i32 = 40;

/// The window's inside: its size and where the display, each key and the
/// history are (left, top, right, bottom).
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub width: i32,
    pub height: i32,
    pub display: Rect,
    pub keys: Vec<(Rect, Button)>,
    pub history: Option<Rect>,
}

pub fn layout(view: View, history: bool) -> Layout {
    let extra = if view == View::Scientific { SCIENTIFIC[0].len() as i32 } else { 0 };
    let columns = extra + STANDARD[0].len() as i32;
    let pad = columns * KEY.0 + (columns - 1) * GAP;
    let display = (MARGIN, MARGIN, MARGIN + pad, MARGIN + DISPLAY_HEIGHT);
    let mut keys = Vec::new();
    let memory_top = display.3 + 2 * GAP;
    for (index, button) in MEMORY.iter().enumerate() {
        // Five across the pad's whole width.
        let count = MEMORY.len() as i32;
        let left = MARGIN + (pad + GAP) * index as i32 / count;
        let right = MARGIN + (pad + GAP) * (index as i32 + 1) / count - GAP;
        keys.push(((left, memory_top, right, memory_top + MEMORY_HEIGHT), *button));
    }
    let top = memory_top + MEMORY_HEIGHT + GAP;
    let mut cell = |column: i32, row: usize, button: Button| {
        let (x, y) = (MARGIN + column * (KEY.0 + GAP), top + row as i32 * (KEY.1 + GAP));
        keys.push(((x, y, x + KEY.0, y + KEY.1), button));
    };
    for row in 0..STANDARD.len() {
        if extra > 0 {
            for (column, button) in SCIENTIFIC[row].iter().enumerate() {
                cell(column as i32, row, *button);
            }
        }
        for (column, button) in STANDARD[row].iter().enumerate() {
            cell(extra + column as i32, row, *button);
        }
    }
    let rows = STANDARD.len() as i32;
    let height = top + rows * KEY.1 + (rows - 1) * GAP + MARGIN;
    let keys_right = MARGIN + pad + MARGIN;
    let history = history.then_some((keys_right, MARGIN, keys_right + HISTORY_WIDTH, height - MARGIN));
    Layout { width: keys_right + if history.is_some() { HISTORY_WIDTH + MARGIN } else { 0 }, height, display, keys, history }
}

/// The rows of the history's list, newest at the top: as many as fit.
pub fn history_rows(panel: Rect) -> Vec<Rect> {
    let top = panel.1 + HISTORY_TITLE;
    let count = ((panel.3 - top) / HISTORY_ROW).max(0);
    (0..count).map(|row| (panel.0, top + row * HISTORY_ROW, panel.2, top + (row + 1) * HISTORY_ROW)).collect()
}

fn inside(rect: Rect, x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.2 && y >= rect.1 && y < rect.3
}

/// The sizes of the display's fonts, largest first, and the one a text
/// of `chars` characters is shown in so that it fits `width` pixels: the
/// largest that does (a digit is about 0.56 of the size wide).
pub const DISPLAY_SIZES: [i32; 3] = [30, 22, 17];

pub fn display_font(chars: usize, width: i32) -> usize {
    DISPLAY_SIZES.iter().position(|size| chars as i32 * size * 56 / 100 <= width).unwrap_or(DISPLAY_SIZES.len() - 1)
}

// ── The keyboard ─────────────────────────────────────────────────────────

/// The key a typed character stands for in `view`.
pub fn typed(character: char, view: View) -> Option<Key> {
    let scientific = view == View::Scientific;
    Some(match character {
        '0'..='9' => Key::Digit(character as u8 - b'0'),
        '.' | ',' => Key::Point,
        '+' => Key::Op(Op::Add),
        '-' => Key::Op(Op::Sub),
        '*' | 'x' | 'X' if !scientific || character == '*' => Key::Op(Op::Mul),
        '/' => Key::Op(Op::Div),
        '=' | '\r' => Key::Equals,
        '%' => Key::Percent,
        '\u{8}' => Key::Backspace,
        '\u{1b}' => Key::Clear,
        '@' => Key::Root,
        'r' | 'R' if !scientific => Key::Reciprocal,
        'q' | 'Q' if !scientific => Key::Square,
        '(' if scientific => Key::Insert("("),
        ')' if scientific => Key::Insert(")"),
        '^' if scientific => Key::Insert("^"),
        '!' if scientific => Key::Insert("!"),
        's' | 'S' if scientific => Key::Insert("sin("),
        'c' | 'C' if scientific => Key::Insert("cos("),
        't' | 'T' if scientific => Key::Insert("tan("),
        'l' | 'L' if scientific => Key::Insert("ln("),
        'g' | 'G' if scientific => Key::Insert("log("),
        'p' | 'P' if scientific => Key::Insert("π"),
        'e' | 'E' if scientific => Key::Insert("e"),
        'a' | 'A' if scientific => Key::Insert("Ans"),
        _ => return None,
    })
}

/// The key a key of the keyboard that types nothing stands for: Delete
/// clears the entry, F9 changes the sign.
pub fn pressed(virtual_key: u32) -> Option<Key> {
    match virtual_key {
        0x2E => Some(Key::ClearEntry),
        0x78 => Some(Key::Negate),
        _ => None,
    }
}

// ── The window ───────────────────────────────────────────────────────────

struct State {
    calculator: Calculator,
    menu: u32,
    history: bool,
    /// The key the mouse holds down.
    down: Option<usize>,
    /// The display's fonts ([`DISPLAY_SIZES`]), then the keys', the small
    /// print's.
    fonts: [u32; 5],
}

fn states() -> std::sync::MutexGuard<'static, HashMap<(u32, u32), State>> {
    static STATES: OnceLock<Mutex<HashMap<(u32, u32), State>>> = OnceLock::new();
    STATES.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|p| p.into_inner())
}

/// Something of the window's state (never across a call that sends a
/// message: the state is locked while `f` runs).
fn with<R>(ctx: &ApiContext, frame: u32, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    let pid = ctx.shared.borrow().pid;
    states().get_mut(&(pid, frame)).map(f)
}

/// Whether `hwnd` is a Calculator window of this process.
pub fn is_window(ctx: &ApiContext, hwnd: u32) -> bool {
    with(ctx, hwnd, |_| ()).is_some()
}

/// The display's two lines: what is being worked out, and the number.
pub fn shown(ctx: &ApiContext, frame: u32) -> (String, String) {
    with(ctx, frame, |s| (s.calculator.expression(), s.calculator.display())).unwrap_or_default()
}

fn current_layout(ctx: &ApiContext, frame: u32) -> Option<Layout> {
    with(ctx, frame, |s| layout(s.calculator.view, s.history))
}

fn redraw(ctx: &ApiContext, hwnd: u32) {
    user::invalidate(&mut ctx.shared.borrow_mut().gui, hwnd, None, true, false);
}

/// Make the window as large as what it shows.
fn fit(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) {
    let Some(layout) = current_layout(ctx, frame) else { return };
    let Some((outer, client)) = ctx.shared.borrow().gui.window(frame).map(|w| ((w.width, w.height), user::client_size(w))) else { return };
    let (width, height) = (layout.width + outer.0 - client.0, layout.height + outer.1 - client.1);
    // SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE.
    ui::user32(ctx, memory, "SetWindowPos", &[frame, 0, 0, 0, width as u32, height as u32, 0x2 | 0x4 | 0x10]);
    redraw(ctx, frame);
}

/// Make a Calculator window.
pub fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<u32> {
    ui::register_class(ctx, CLASS, super::PROC, 0);
    let menu = ui::menu_bar(ctx, memory, MENUS);
    let (title, title_wide) = ui::titled(CAPTION);
    let start = layout(View::Standard, false);
    let frame = user::create_window(
        ctx,
        memory,
        CreateParams {
            class: CLASS.into(),
            title,
            title_wide,
            style: STYLE,
            x: CW_USEDEFAULT as i32,
            y: CW_USEDEFAULT as i32,
            width: start.width + 16,
            height: start.height + 60,
            menu,
            wide: true,
            ..CreateParams::default()
        },
    );
    if frame == 0 {
        return None;
    }
    let mut fonts = [0; 5];
    for (font, size) in fonts.iter_mut().zip(DISPLAY_SIZES.into_iter().chain([15, 12])) {
        *font = ui::font(ctx, memory, "Segoe UI", size, 400);
    }
    let pid = ctx.shared.borrow().pid;
    states().insert((pid, frame), State { calculator: Calculator::new(View::Standard), menu, history: false, down: None, fonts });
    fit(ctx, memory, frame);
    user::show_window(ctx, memory, frame, 1);
    ui::user32(ctx, memory, "SetForegroundWindow", &[frame]);
    user::set_focus(ctx, memory, frame);
    Some(frame)
}

/// Press a key of the calculator.
pub fn press(ctx: &ApiContext, frame: u32, key: Key) {
    with(ctx, frame, |s| s.calculator.press(key));
    redraw(ctx, frame);
}

/// A command of the menu.
pub fn command(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, id: u32) {
    match id {
        id::STANDARD | id::SCIENTIFIC => {
            let view = if id == id::STANDARD { View::Standard } else { View::Scientific };
            with(ctx, frame, |s| s.calculator.set_view(view));
            fit(ctx, memory, frame);
        }
        id::HISTORY => {
            with(ctx, frame, |s| s.history = !s.history);
            fit(ctx, memory, frame);
        }
        id::EXIT => {
            user::destroy_window(ctx, memory, frame);
        }
        id::COPY => {
            if let Some(text) = with(ctx, frame, |s| s.calculator.copy()) {
                ui::copy_text(ctx, memory, frame, &text);
            }
        }
        id::PASTE => {
            if let Some(text) = ui::pasted_text(ctx, memory, frame) {
                with(ctx, frame, |s| s.calculator.paste(&text));
                redraw(ctx, frame);
            }
        }
        id::CLEAR_HISTORY => {
            with(ctx, frame, |s| s.calculator.history.clear());
            redraw(ctx, frame);
        }
        _ => {}
    }
}

fn sync_menu(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32) {
    let Some((menu, view, history, any)) = with(ctx, frame, |s| (s.menu, s.calculator.view, s.history, !s.calculator.history.is_empty())) else { return };
    ui::menu_state(ctx, memory, menu, id::STANDARD, view == View::Standard, true);
    ui::menu_state(ctx, memory, menu, id::SCIENTIFIC, view == View::Scientific, true);
    ui::menu_state(ctx, memory, menu, id::HISTORY, history, true);
    ui::menu_state(ctx, memory, menu, id::CLEAR_HISTORY, false, any);
}

/// The mouse went down at a point of the window.
fn click(ctx: &ApiContext, frame: u32, x: i32, y: i32) {
    let Some(layout) = current_layout(ctx, frame) else { return };
    if let Some(index) = layout.keys.iter().position(|(rect, _)| inside(*rect, x, y)) {
        let key = layout.keys[index].1.key;
        with(ctx, frame, |s| {
            s.down = Some(index);
            s.calculator.press(key);
        });
    } else if let Some(row) = layout.history.and_then(|panel| history_rows(panel).iter().position(|rect| inside(*rect, x, y))) {
        with(ctx, frame, |s| s.calculator.recall(row));
    }
    redraw(ctx, frame);
}

// ── Drawing ──────────────────────────────────────────────────────────────

/// A COLORREF.
const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | g << 8 | b << 16
}

const GROUND: u32 = rgb(0xF4, 0xF6, 0xFA);
const WHITE: u32 = rgb(0xFF, 0xFF, 0xFF);
const EDGE: u32 = rgb(0xC6, 0xD0, 0xDF);
const INK: u32 = rgb(0x16, 0x1A, 0x21);
const DIM: u32 = rgb(0x4D, 0x55, 0x66);
const SOFT: u32 = rgb(0xE3, 0xE9, 0xF2);
const BLUE: u32 = rgb(0x4C, 0x8D, 0xFF);
const BLUE_LIGHT: u32 = rgb(0x9C, 0xC2, 0xFF);
const RED: u32 = rgb(0xC0, 0x39, 0x2B);

// DrawText's: centred or to the right on one line, no & prefixes.
const CENTRE: u32 = 0x1 | 0x4 | 0x20 | 0x800;
const RIGHT: u32 = 0x2 | 0x4 | 0x20 | 0x800;
const LEFT: u32 = 0x4 | 0x20 | 0x800;

/// A box with an edge a pixel wide.
fn boxed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, rect: Rect, edge: u32, inside: u32) {
    ui::fill(ctx, memory, hdc, rect, edge);
    ui::fill(ctx, memory, hdc, (rect.0 + 1, rect.1 + 1, rect.2 - 1, rect.3 - 1), inside);
}

fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, hdc: u32) {
    let Some((calculator, down, fonts, layout)) = with(ctx, frame, |s| (s.calculator.clone(), s.down, s.fonts, layout(s.calculator.view, s.history))) else { return };
    let [.., key_font, small] = fonts;
    ui::fill(ctx, memory, hdc, (0, 0, layout.width.max(4096), layout.height.max(4096)), GROUND);
    ui::gdi32(ctx, memory, "SetBkMode", &[hdc, 1]);
    let old = ui::gdi32(ctx, memory, "SelectObject", &[hdc, small]);
    let text = |memory: &mut dyn GuestMemory, font: u32, colour: u32, what: &str, at: Rect, format: u32| {
        ui::gdi32(ctx, memory, "SelectObject", &[hdc, font]);
        ui::gdi32(ctx, memory, "SetTextColor", &[hdc, colour]);
        ui::draw_text(ctx, memory, hdc, what, at, format);
    };

    // The display: what is worked out above, the number below; to the
    // left the memory's mark and the angle's measure.
    let (left, top, right, bottom) = layout.display;
    boxed(ctx, memory, hdc, layout.display, EDGE, WHITE);
    let mut marks = String::new();
    if calculator.memory.is_some() {
        marks.push_str("M  ");
    }
    if calculator.view == View::Scientific {
        marks.push_str(if calculator.angle == Angle::Degrees { "DEG" } else { "RAD" });
    }
    let upper = (left + 8, top + 2, right - 8, top + EXPRESSION_HEIGHT);
    text(memory, small, BLUE, &marks, upper, LEFT);
    let marks_width = marks.chars().count() as i32 * 8;
    text(memory, small, DIM, &calculator.expression(), (upper.0 + marks_width, upper.1, upper.2, upper.3), RIGHT);
    let number = calculator.display();
    let size = display_font(number.chars().count(), right - left - 16);
    let colour = if calculator.error.is_some() { RED } else { INK };
    text(memory, fonts[size], colour, &number, (left + 8, top + EXPRESSION_HEIGHT, right - 8, bottom - 4), RIGHT);

    for (index, (rect, button)) in layout.keys.iter().enumerate() {
        let (ground, ink) = match button.kind {
            _ if down == Some(index) => (BLUE_LIGHT, INK),
            Kind::Digit => (WHITE, INK),
            Kind::Operator | Kind::Function => (SOFT, INK),
            Kind::Equals => (BLUE, WHITE),
            Kind::Memory => (GROUND, DIM),
        };
        if button.kind == Kind::Memory && down != Some(index) {
            ui::fill(ctx, memory, hdc, *rect, ground);
        } else {
            boxed(ctx, memory, hdc, *rect, if button.kind == Kind::Equals { BLUE } else { EDGE }, ground);
        }
        let label = match button.key {
            Key::Angle if calculator.angle == Angle::Radians => "RAD",
            _ => button.label,
        };
        text(memory, if button.kind == Kind::Memory { small } else { key_font }, ink, label, *rect, CENTRE);
    }

    if let Some(panel) = layout.history {
        boxed(ctx, memory, hdc, panel, EDGE, WHITE);
        text(memory, small, DIM, "History", (panel.0 + 8, panel.1, panel.2 - 8, panel.1 + HISTORY_TITLE), LEFT);
        if calculator.history.is_empty() {
            text(memory, small, DIM, "Nothing worked out yet", (panel.0 + 8, panel.1 + HISTORY_TITLE, panel.2 - 8, panel.1 + HISTORY_TITLE + HISTORY_ROW), LEFT);
        }
        for (row, (what, result)) in history_rows(panel).into_iter().zip(calculator.history.iter().rev()) {
            ui::fill(ctx, memory, hdc, (row.0 + 1, row.1, row.2 - 1, row.1 + 1), SOFT);
            let middle = row.1 + HISTORY_ROW * 2 / 5;
            text(memory, small, DIM, &format!("{what} ="), (row.0 + 8, row.1 + 2, row.2 - 8, middle), RIGHT);
            text(memory, key_font, INK, result, (row.0 + 8, middle, row.2 - 8, row.3 - 2), RIGHT);
        }
    }
    ui::gdi32(ctx, memory, "SelectObject", &[hdc, old]);
}

/// A Calculator window's procedure.
pub fn window_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let control = || ctx.shared.borrow().gui.keys[0x11] & 0x80 != 0;
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let ps = user::scratch(ctx, 80);
            let hdc = user::begin_paint(ctx, memory, hwnd, ps);
            paint(ctx, memory, hwnd, hdc);
            user::end_paint(ctx, hwnd, hdc);
            user::free_scratch(ctx, ps);
            0
        }
        WM_LBUTTONDOWN => {
            click(ctx, hwnd, i32::from(lparam as u16 as i16), i32::from((lparam >> 16) as u16 as i16));
            0
        }
        WM_LBUTTONUP => {
            if with(ctx, hwnd, |s| s.down.take()).flatten().is_some() {
                redraw(ctx, hwnd);
            }
            0
        }
        WM_KEYDOWN => {
            if control() {
                match wparam {
                    0x43 | 0x2D => command(ctx, memory, hwnd, id::COPY),
                    0x56 => command(ctx, memory, hwnd, id::PASTE),
                    _ => {}
                }
            } else if wparam == 0x2D && ctx.shared.borrow().gui.keys[0x10] & 0x80 != 0 {
                // Shift+Insert.
                command(ctx, memory, hwnd, id::PASTE);
            } else if let Some(key) = pressed(wparam) {
                for _ in 0..(lparam & 0xFFFF).max(1) {
                    press(ctx, hwnd, key);
                }
            }
            0
        }
        WM_CHAR => {
            let view = with(ctx, hwnd, |s| s.calculator.view).unwrap_or(View::Standard);
            if !control() {
                if let Some(key) = char::from_u32(wparam).and_then(|character| typed(character, view)) {
                    // (A digit held: as often as the message counts.)
                    for _ in 0..(lparam & 0xFFFF).max(1) {
                        press(ctx, hwnd, key);
                    }
                }
            }
            0
        }
        WM_INITMENUPOPUP => {
            sync_menu(ctx, memory, hwnd);
            0
        }
        WM_COMMAND => {
            command(ctx, memory, hwnd, wparam & 0xFFFF);
            0
        }
        WM_CLOSE => {
            user::destroy_window(ctx, memory, hwnd);
            0
        }
        WM_DESTROY => {
            let pid = ctx.shared.borrow().pid;
            if let Some(state) = states().remove(&(pid, hwnd)) {
                for font in state.fonts {
                    ui::gdi32(ctx, memory, "DeleteObject", &[font]);
                }
            }
            ui::user32(ctx, memory, "PostQuitMessage", &[0]);
            0
        }
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// `calc.exe`'s program: the window until it closes; the exit code.
pub fn run(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    if open(ctx, memory).is_none() {
        return 1;
    }
    let msg = user::scratch(ctx, 48);
    loop {
        let got = ui::user32(ctx, memory, "GetMessageW", &[msg, 0, 0, 0]);
        if got == 0 || got == u32::MAX {
            break;
        }
        ui::user32(ctx, memory, "TranslateMessage", &[msg]);
        ui::user32(ctx, memory, "DispatchMessageW", &[msg]);
    }
    user::free_scratch(ctx, msg);
    0
}
