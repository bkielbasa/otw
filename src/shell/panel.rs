//! The panel every icon of the notification area opens: where it goes on
//! the screen, which of its items has the keyboard and how the keys move
//! it, what a screen reader says for each item, and the parts it is drawn
//! with (tiles, switches, sliders, links, the focus ring).
//!
//! A panel's content (the quick settings, the clock: `quick`) lays itself
//! out as a list of [`Item`]s, in reading order, each with an id of the
//! content's own. Everything here works on that list, so every panel
//! places, moves the focus, closes and speaks the same way:
//!
//! - **Placing:** above the taskbar, its right edge at the icon's, never
//!   off the screen, at any size and scale ([`place`]).
//! - **Keys:** Tab and Shift+Tab go through the items in reading order and
//!   round; the arrows go to the nearest item that way (on a slider, Left
//!   and Right change it); Space and Enter act; Backspace goes back; Esc
//!   closes ([`key`]).
//! - **Speaking:** each item has a name, a role and a state in words
//!   ("Bluetooth, toggle button, On"), never told by colour alone
//!   ([`describe`]).
//! - **Scale:** sizes are given at 100 % and grow with the user's scale
//!   ([`Scale`]), text included.
//!
//! Pure: layout and behaviour are functions of the items; drawing is last.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::{Key, Mods};
use crate::win32::gfx::{Rect, Rgb};
use crate::win32::theme;
use crate::win32::user::{Painter, Zoom};

/// The gap between a panel and the screen's edges and the taskbar, at
/// 100 %.
pub const MARGIN: i32 = 8;
/// The message font's height at 100 % (#493): no panel text is smaller.
pub const TEXT: i32 = 13;

// ── Scale ────────────────────────────────────────────────────────────────

/// The user's scale (Windows' `LogPixels`: 96 is 100 %, 144 is 150 %).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scale(pub i32);

impl Default for Scale {
    fn default() -> Self {
        Self::NORMAL
    }
}

impl Scale {
    pub const NORMAL: Scale = Scale(100);

    /// From a `LogPixels` value; 100 % when there is none, and kept
    /// between 100 % and 300 %.
    pub fn from_dpi(dpi: Option<u32>) -> Self {
        let dpi = dpi.unwrap_or(96).clamp(96, 288) as i32;
        Self((dpi * 100 + 48) / 96)
    }

    /// The shell's scale: its DPI as the user last chose it
    /// (`dpi::shell_dpi`), which everything the shell draws follows (#1772).
    pub fn shell() -> Self {
        Self::from_dpi(Some(crate::win32::dpi::shell_dpi()))
    }

    /// The size of the icon bitmap to draw at `n` pixels at 100 %: 32 when
    /// a 16-pixel one would be stretched, else 16 (#1772).
    pub fn icon_source(self, n: i32) -> i32 {
        if self.px(n) > 16 { 32 } else { 16 }
    }

    /// `n` pixels at 100 %, at this scale.
    pub fn px(self, n: i32) -> i32 {
        (n * self.0 + 50).div_euclid(100)
    }

    /// The text height at this scale (`size` at 100 %).
    pub fn text(self, size: i32) -> i32 {
        self.px(size)
    }

    /// `n` pixels at this scale back at 100 %.
    pub fn unpx(self, n: i32) -> i32 {
        (n * 100 + self.0 / 2).div_euclid(self.0.max(1))
    }

    /// A window `physical` on the screen as it is laid out at 100 %
    /// (#1802): the same top-left, its size at 100 %.
    pub fn logical(self, physical: Rect) -> Rect {
        Rect::sized(physical.left, physical.top, self.unpx(physical.width()), self.unpx(physical.height()))
    }

    /// The zoom that draws a window laid out at 100 % ([`Self::logical`])
    /// over `physical` (#1802); none at 100 %.
    pub fn zoom(self, physical: Rect) -> Zoom {
        Zoom::new(self.logical(physical), physical, self.0)
    }
}

// ── Placing ──────────────────────────────────────────────────────────────

/// Where a panel `size` (already scaled) opens for the icon `anchor`: its
/// bottom `MARGIN` above the taskbar (`taskbar` pixels tall), its right
/// edge `MARGIN` past the icon's, and never off the screen. A panel larger
/// than the room there is cut to it (its content lays out in what it got).
pub fn place(anchor: Rect, size: (i32, i32), screen: (i32, i32), taskbar: i32, scale: Scale) -> Rect {
    let margin = scale.px(MARGIN);
    let width = size.0.min(screen.0 - 2 * margin).max(1);
    let height = size.1.min(screen.1 - taskbar - 2 * margin).max(1);
    let right = (anchor.right + margin).clamp(margin + width, (screen.0 - margin).max(margin + width));
    let bottom = screen.1 - taskbar - margin;
    Rect::new(right - width, bottom - height, right, bottom)
}

// ── Items ────────────────────────────────────────────────────────────────

/// What an item is, as a screen reader names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Button,
    /// A tile or button that turns something on and off.
    Toggle,
    /// An On/Off switch.
    Switch,
    Slider,
    Link,
    /// The arrow back to the panel's first page.
    Back,
    /// Text: read, never focused.
    Text,
    /// A line of text the user types (its state is the text, or nothing
    /// for a password).
    Edit,
    /// A cell of a grid (a calendar's day): its name is all a screen
    /// reader needs ("Thursday, 24 December 2026, today"). The arrows move
    /// in the grid, and only one cell of it is a Tab stop.
    Cell,
    /// One of a set of choices, one chosen (a keyboard layout): its
    /// state says whether it is.
    Radio,
}

impl Role {
    pub fn spoken(self) -> &'static str {
        match self {
            Self::Button => "button",
            Self::Toggle => "toggle button",
            Self::Switch => "switch",
            Self::Slider => "slider",
            Self::Link => "link",
            Self::Back => "back button",
            Self::Text => "text",
            Self::Edit => "edit",
            Self::Cell => "",
            Self::Radio => "radio button",
        }
    }

    /// Whether the keyboard stops on it.
    pub fn focusable(self) -> bool {
        self != Self::Text
    }
}

/// A thing in a panel: where it is, what it is called, what it is, and its
/// state in words ("On", "Turning on…", "42 %"; empty when it has none).
#[derive(Clone, Debug, PartialEq)]
pub struct Item<A> {
    pub id: A,
    pub rect: Rect,
    pub role: Role,
    pub name: String,
    pub state: String,
    /// It can be used now (a switch that is changing cannot).
    pub enabled: bool,
    /// Tab stops on it (of a grid's cells, only one).
    pub tab_stop: bool,
}

impl<A> Item<A> {
    pub fn new(id: A, rect: Rect, role: Role, name: impl Into<String>, state: impl Into<String>) -> Self {
        Self { id, rect, role, name: name.into(), state: state.into(), enabled: true, tab_stop: true }
    }

    /// Whether Tab stops on it.
    pub fn stops(&self) -> bool {
        self.role.focusable() && self.tab_stop
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.enabled = !disabled;
        self
    }
}

/// What a screen reader says for an item: "Bluetooth, toggle button, On".
pub fn describe<A>(item: &Item<A>) -> String {
    let mut text = item.name.clone();
    if !item.role.spoken().is_empty() {
        text.push_str(", ");
        text.push_str(item.role.spoken());
    }
    if !item.state.is_empty() {
        text.push_str(", ");
        text.push_str(&item.state);
    }
    if !item.enabled {
        text.push_str(", unavailable");
    }
    text
}

/// The item at (x, y), if any is (text is not hit).
pub fn hit<A: Copy>(items: &[Item<A>], x: i32, y: i32) -> Option<A> {
    items.iter().find(|i| i.role.focusable() && i.rect.contains(x, y)).map(|i| i.id)
}

// ── Focus ────────────────────────────────────────────────────────────────

/// Which item has the keyboard, by its id (so that it stays on the same
/// item when the panel lays itself out again), and whether its ring shows:
/// from the first key on, not after a click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Focus<A> {
    pub id: Option<A>,
    pub ring: bool,
}

impl<A> Default for Focus<A> {
    fn default() -> Self {
        Self { id: None, ring: false }
    }
}

impl<A: Copy + PartialEq> Focus<A> {
    /// On the first item, its ring shown (a panel opened by the keyboard).
    pub fn first(items: &[Item<A>]) -> Self {
        Self { id: items.iter().find(|i| i.stops()).map(|i| i.id), ring: true }
    }

    /// The focused item's index, if it is still there.
    pub fn index(&self, items: &[Item<A>]) -> Option<usize> {
        let id = self.id?;
        items.iter().position(|i| i.id == id && i.role.focusable())
    }

    /// The focused item, if it is still there.
    pub fn item<'a>(&self, items: &'a [Item<A>]) -> Option<&'a Item<A>> {
        self.index(items).map(|i| &items[i])
    }

    /// Keep the focus on an item there is: the first, if it went.
    pub fn settle(&mut self, items: &[Item<A>]) {
        if self.id.is_some() && self.index(items).is_none() {
            self.id = Self::first(items).id;
        }
    }
}

/// Tab (or Shift+Tab, `back`): the next item Tab stops on in reading
/// order, round from the last to the first.
pub fn tab<A>(items: &[Item<A>], from: Option<usize>, back: bool) -> Option<usize> {
    let count = items.len();
    if count == 0 {
        return None;
    }
    let start = match (from, back) {
        (Some(i), false) => i + 1,
        (Some(i), true) => i + count - 1,
        (None, false) => 0,
        (None, true) => count - 1,
    };
    (0..count)
        .map(|n| if back { (start + count - n) % count } else { (start + n) % count })
        .find(|&i| items[i].stops())
}

/// A direction the arrow keys move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// The nearest focusable item from `from` in `direction`: one whose middle
/// lies that way (for Left and Right, in the same row), the closest along
/// it first, then the most in line. None at the panel's edge (the arrows
/// do not go round).
pub fn toward<A>(items: &[Item<A>], from: usize, direction: Direction) -> Option<usize> {
    let middle = |r: Rect| (r.left + r.width() / 2, r.top + r.height() / 2);
    let here = items[from].rect;
    let (x, y) = middle(here);
    items
        .iter()
        .enumerate()
        .filter(|(i, item)| *i != from && item.role.focusable())
        .filter_map(|(i, item)| {
            let r = item.rect;
            let (cx, cy) = middle(r);
            // How far along the direction, and how far across it (zero
            // when the two overlap across it).
            let (along, across) = match direction {
                Direction::Left => (here.left - r.right + 1, gap(here.top, here.bottom, r.top, r.bottom, y, cy)),
                Direction::Right => (r.left - here.right + 1, gap(here.top, here.bottom, r.top, r.bottom, y, cy)),
                Direction::Up => (here.top - r.bottom + 1, gap(here.left, here.right, r.left, r.right, x, cx)),
                Direction::Down => (r.top - here.bottom + 1, gap(here.left, here.right, r.left, r.right, x, cx)),
            };
            // Left and Right stay in the row: an item must share some of
            // its height (a lone tile's Right goes nowhere, not down to
            // the next row's end).
            let in_row = here.top < r.bottom && r.top < here.bottom;
            let ahead = match direction {
                Direction::Left => cx < x && in_row,
                Direction::Right => cx > x && in_row,
                Direction::Up => cy < y,
                Direction::Down => cy > y,
            };
            ahead.then_some((i, along.max(0) + across * 2))
        })
        .min_by_key(|&(i, score)| (score, i))
        .map(|(i, _)| i)
}

/// How far apart two spans are across a move (zero when they overlap; then
/// the distance between their middles breaks ties).
fn gap(a0: i32, a1: i32, b0: i32, b1: i32, a_mid: i32, b_mid: i32) -> i32 {
    if a0 < b1 && b0 < a1 {
        (a_mid - b_mid).abs() / 8
    } else if b1 <= a0 {
        a0 - b1 + 1
    } else {
        b0 - a1 + 1
    }
}

/// What a key in a panel comes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeyAct<A> {
    /// Not a panel key.
    Nothing,
    /// The focus moved (or its ring showed).
    Moved,
    Close,
    /// Back to the panel's first page.
    Back,
    /// Space or Enter on an item.
    Activate(A),
    /// Left (-1) or Right (+1) on a slider; Page Down and Page Up by 5.
    Step(A, i32),
    /// Home (0) or End (1) on a slider.
    Set(A, f32),
}

/// A key in a panel whose items are `items`, with the focus in `focus`.
pub fn key<A: Copy + PartialEq>(items: &[Item<A>], focus: &mut Focus<A>, key: Key, mods: Mods) -> KeyAct<A> {
    focus.settle(items);
    let current = focus.index(items);
    let ring = focus.ring;
    let mut move_to = |index: Option<usize>| -> KeyAct<A> {
        if let Some(index) = index {
            focus.id = Some(items[index].id);
        }
        focus.ring = true;
        KeyAct::Moved
    };
    let on_slider = current.filter(|&i| items[i].role == Role::Slider).map(|i| items[i].id);
    match key {
        Key::Escape => KeyAct::Close,
        Key::Backspace => KeyAct::Back,
        Key::Left if mods.alt => KeyAct::Back,
        Key::Tab => move_to(tab(items, current, mods.shift)),
        // The first key after a click shows where the focus is.
        Key::Left | Key::Right | Key::Up | Key::Down if current.is_none() || !ring => {
            move_to(current.or_else(|| tab(items, None, false)))
        }
        Key::Left | Key::Right if on_slider.is_some() => KeyAct::Step(on_slider.unwrap(), if key == Key::Left { -1 } else { 1 }),
        Key::PageUp | Key::PageDown if on_slider.is_some() => KeyAct::Step(on_slider.unwrap(), if key == Key::PageDown { -5 } else { 5 }),
        Key::Home | Key::End if on_slider.is_some() => KeyAct::Set(on_slider.unwrap(), if key == Key::Home { 0.0 } else { 1.0 }),
        Key::Left | Key::Right | Key::Up | Key::Down => {
            let direction = match key {
                Key::Left => Direction::Left,
                Key::Right => Direction::Right,
                Key::Up => Direction::Up,
                _ => Direction::Down,
            };
            move_to(toward(items, current.expect("focused"), direction))
        }
        Key::Home | Key::End => move_to(if key == Key::Home { tab(items, None, false) } else { tab(items, None, true) }),
        Key::Enter | Key::Char(' ') => match current {
            Some(index) => {
                focus.ring = true;
                if items[index].enabled {
                    KeyAct::Activate(items[index].id)
                } else {
                    KeyAct::Moved
                }
            }
            None => move_to(tab(items, None, false)),
        },
        _ => KeyAct::Nothing,
    }
}

// ── Contrast ─────────────────────────────────────────────────────────────

/// A colour's relative luminance (WCAG 2).
pub fn luminance(color: Rgb) -> f32 {
    let channel = |shift: u32| {
        let c = ((color >> shift) & 0xFF) as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            powf((c + 0.055) / 1.055, 2.4)
        }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

/// `x` to the power `y` for 0 < x <= 1 (no `f32::powf` without std).
fn powf(x: f32, y: f32) -> f32 {
    // exp(y ln x), by the series of ln around 1 and of exp.
    if x <= 0.0 {
        return 0.0;
    }
    let (mut m, mut e) = (x, 0i32);
    while m < 0.5 {
        m *= 2.0;
        e -= 1;
    }
    let t = (m - 1.0) / (m + 1.0);
    let (mut ln, mut term, mut k) = (0.0f32, t, 1);
    while k < 40 {
        ln += term / k as f32;
        term *= t * t;
        k += 2;
    }
    let ln = 2.0 * ln + e as f32 * core::f32::consts::LN_2;
    let z = y * ln;
    let (mut sum, mut term) = (1.0f32, 1.0f32);
    for n in 1..30 {
        term *= z / n as f32;
        sum += term;
    }
    sum
}

/// The contrast ratio between two colours (1 to 21; WCAG AA asks 4.5 for
/// text, 3 for large text and the parts of controls).
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

// ── Colours ──────────────────────────────────────────────────────────────

// The panel's colours are the theme's (`win32::theme`): its face is the
// palette's `surface`, a tile that is off `raised`, one that is on
// `accent_strong` under `on_accent` text, `menu_hot` under the pointer,
// secondary text `text_secondary`, the focus ring `ring`, a failure
// `error`.

// ── Drawing ──────────────────────────────────────────────────────────────

/// Text at the panel's scale (`size` at 100 %). Returns its width.
pub fn text(p: &mut Painter<'_>, x: i32, y: i32, text: &str, color: Rgb, bold: bool, size: i32, scale: Scale) -> i32 {
    p.utext_sized(x, y, text, color, bold, scale.text(size))
}

pub fn width(text: &str, bold: bool, size: i32, scale: Scale) -> i32 {
    glyphs::width_sized(text, bold, scale.text(size))
}

/// `text` cut to `max` pixels, whole graphemes, with "…" when it was.
pub fn fit(text: &str, max: i32, bold: bool, size: i32, scale: Scale) -> String {
    glyphs::fit_by(text, max, |t| width(t, bold, size, scale))
}

/// `text` broken into lines of at most `max` pixels, at spaces (a word
/// too long for a line between graphemes).
pub fn wrap(text: &str, max: i32, size: i32, scale: Scale) -> Vec<String> {
    let mut lines = glyphs::wrap_by(text, max, |t| width(t, false, size, scale));
    if lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

/// Text centred vertically in `rect`, from its left.
pub fn text_in(p: &mut Painter<'_>, rect: Rect, left: i32, label: &str, color: Rgb, bold: bool, scale: Scale) {
    let height = crate::win32::user::face_height(scale.text(TEXT), bold);
    text(p, left, rect.top + (rect.height() - height) / 2, label, color, bold, TEXT, scale);
}

/// The panel itself.
pub fn frame(p: &mut Painter<'_>, rect: Rect, scale: Scale) {
    theme::rounded_box(p, rect, scale.px(8), theme::surface(), theme::border());
}

/// The ring round the item that has the keyboard: two pixels (at 100 %)
/// just outside it, in white, which shows on every face the panel has.
pub fn ring(p: &mut Painter<'_>, rect: Rect, scale: Scale) {
    let width = scale.px(2).max(2);
    let outer = Rect::new(rect.left - width - 1, rect.top - width - 1, rect.right + width + 1, rect.bottom + width + 1);
    for n in 0..width {
        let r = Rect::new(outer.left + n, outer.top + n, outer.right - n, outer.bottom - n);
        p.outline(r, theme::ring());
    }
}

/// A button's face: raised, or hot under the pointer, or on.
pub fn face(p: &mut Painter<'_>, rect: Rect, on: bool, hot: bool, scale: Scale) {
    let fill = match (on, hot) {
        (true, _) => theme::accent_strong(),
        (false, true) => theme::menu_hot(),
        (false, false) => theme::raised(),
    };
    theme::rounded_box(p, rect, scale.px(6), fill, if on { theme::accent_strong() } else { theme::border() });
}

/// An On/Off switch: a track with its knob, and the state in words to its
/// left (so it is never told by colour alone).
pub fn switch(p: &mut Painter<'_>, rect: Rect, on: bool, enabled: bool, words: &str, scale: Scale) {
    let (w, h) = (scale.px(40), scale.px(20));
    let track = Rect::sized(rect.right - w, rect.top + (rect.height() - h) / 2, w, h);
    let fill = if on { theme::accent_strong() } else { theme::well() };
    let border = if on { theme::accent_strong() } else { theme::text_secondary() };
    theme::rounded_box(p, track, h / 2, fill, border);
    let knob = h - scale.px(8);
    let x = if on { track.right - scale.px(4) - knob } else { track.left + scale.px(4) };
    theme::rounded(p, Rect::sized(x, track.top + (h - knob) / 2, knob, knob), knob / 2, match (enabled, on) { (false, _) => theme::text_disabled(), (true, true) => theme::on_accent(), (true, false) => theme::text() });
    let color = if enabled { theme::text() } else { theme::text_secondary() };
    let words_w = width(words, false, TEXT, scale);
    text_in(p, rect, track.left - scale.px(10) - words_w, words, color, false, scale);
}

/// A slider: its track filled to `level`, and a knob.
pub fn slider(p: &mut Painter<'_>, rect: Rect, level: f32, muted: bool, scale: Scale) {
    let thick = scale.px(4);
    let mid = rect.top + rect.height() / 2;
    let track = Rect::new(rect.left, mid - thick / 2, rect.right, mid - thick / 2 + thick);
    theme::rounded(p, track, thick / 2, theme::scroll_thumb());
    let at = level_x(rect, level);
    let filled = Rect::new(track.left, track.top, at.max(track.left + 1), track.bottom);
    theme::rounded(p, filled, thick / 2, if muted { theme::text_secondary() } else { theme::accent() });
    let knob = scale.px(14);
    theme::rounded_box(p, Rect::sized(at - knob / 2, mid - knob / 2, knob, knob), knob / 2, theme::text(), if muted { theme::text_secondary() } else { theme::accent() });
}

/// Where a slider's knob is for `level`.
pub fn level_x(rect: Rect, level: f32) -> i32 {
    rect.left + (level.clamp(0.0, 1.0) * (rect.width() - 1) as f32 + 0.5) as i32
}

/// The level a slider gives at `x`.
pub fn level_at(rect: Rect, x: i32) -> f32 {
    ((x - rect.left) as f32 / (rect.width() - 1).max(1) as f32).clamp(0.0, 1.0)
}

/// A link: accent text, underlined (so it is told by shape, not colour).
pub fn link(p: &mut Painter<'_>, rect: Rect, label: &str, hot: bool, scale: Scale) {
    if hot {
        theme::rounded(p, rect, scale.px(4), theme::menu_hot());
    }
    let height = crate::win32::user::face_height(scale.text(TEXT), false);
    let top = rect.top + (rect.height() - height) / 2;
    let w = text(p, rect.left + scale.px(4), top, label, theme::accent(), false, TEXT, scale);
    p.hline(rect.left + scale.px(4), rect.left + scale.px(4) + w, top + height - 1, theme::accent());
}

/// The width a link's rect needs.
pub fn link_width(label: &str, scale: Scale) -> i32 {
    width(label, false, TEXT, scale) + scale.px(8)
}

/// Which way a chevron points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Point {
    Left,
    Right,
    /// Open below (a group that can be collapsed, shown open).
    Down,
}

/// A chevron ("›", "‹" or "⌄") in `rect`'s middle, its arms `scale.px(5)`
/// long and as thick as the scale.
pub fn chevron(p: &mut Painter<'_>, rect: Rect, point: Point, color: Rgb, scale: Scale) {
    let (cx, cy) = (rect.left + rect.width() / 2, rect.top + rect.height() / 2);
    let arm = scale.px(5);
    let thick = (scale.0 / 100).max(1);
    if point == Point::Down {
        for i in 0..=arm {
            let y = cy - arm / 2 + i;
            for t in 0..thick {
                p.fill(Rect::sized(cx - arm + i, y - t, 1, 1), color);
                p.fill(Rect::sized(cx + arm - i, y - t, 1, 1), color);
            }
        }
        return;
    }
    for i in 0..=arm {
        let x = match point {
            Point::Right => cx - arm / 2 + i,
            Point::Left | Point::Down => cx + arm / 2 - i,
        };
        for t in 0..thick {
            p.fill(Rect::sized(x - t, cy - arm + i, 1, 1), color);
            p.fill(Rect::sized(x - t, cy + arm - i, 1, 1), color);
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Id {
        A,
        B,
        C,
        D,
        E,
        F,
        Note,
        Slide,
    }

    fn item(id: Id, x: i32, y: i32, role: Role) -> Item<Id> {
        Item::new(id, Rect::sized(x, y, 90, 50), role, format!("{id:?}"), "")
    }

    /// Two tiles over two tiles, a text, a slider under them.
    fn grid() -> Vec<Item<Id>> {
        vec![
            item(Id::A, 0, 0, Role::Toggle),
            item(Id::B, 100, 0, Role::Toggle),
            item(Id::C, 0, 60, Role::Toggle),
            item(Id::D, 100, 60, Role::Button),
            item(Id::Note, 0, 120, Role::Text),
            Item::new(Id::Slide, Rect::sized(0, 180, 190, 20), Role::Slider, "Volume", "50 %"),
        ]
    }

    fn keys(items: &[Item<Id>], focus: &mut Focus<Id>, list: &[Key]) -> Vec<KeyAct<Id>> {
        list.iter().map(|&k| key(items, focus, k, Mods::default())).collect()
    }

    #[test]
    fn scale_follows_log_pixels() {
        assert_eq!(Scale::from_dpi(None), Scale(100));
        assert_eq!(Scale::from_dpi(Some(96)), Scale(100));
        assert_eq!(Scale::from_dpi(Some(120)), Scale(125));
        assert_eq!(Scale::from_dpi(Some(144)), Scale(150));
        assert_eq!(Scale::from_dpi(Some(192)), Scale(200));
        assert_eq!(Scale::from_dpi(Some(10)), Scale(100), "never smaller than 100 %");
        assert_eq!(Scale(150).px(8), 12);
        assert_eq!(Scale(125).px(13), 16);
    }

    #[test]
    fn a_panel_sits_above_the_taskbar_right_aligned_to_its_icon_and_on_the_screen() {
        let screens = [(640, 480), (800, 600), (1024, 768), (1280, 720), (1920, 1080), (3840, 2160)];
        for scale in [Scale(100), Scale(125), Scale(150), Scale(200)] {
            for screen in screens {
                let taskbar = 34;
                // An icon near the right, one in the middle, one at the far
                // right edge, one at the left.
                for icon_x in [screen.0 - 120, screen.0 / 2, screen.0 - 18, 4] {
                    let icon = Rect::sized(icon_x, screen.1 - 25, 16, 16);
                    let size = (scale.px(360), scale.px(300));
                    let r = place(icon, size, screen, taskbar, scale);
                    let m = scale.px(MARGIN);
                    assert!(r.left >= m && r.right <= screen.0 - m, "{scale:?} {screen:?} {icon:?}: {r:?}");
                    assert!(r.top >= m && r.bottom == screen.1 - taskbar - m, "{scale:?} {screen:?}: {r:?}");
                    if r.width() == size.0 && icon.right + m <= screen.0 - m && icon.right + m >= m + size.0 {
                        assert_eq!(r.right, icon.right + m, "right-aligned to the icon");
                    }
                }
            }
        }
        // Larger than the screen: cut to it, still inside.
        let r = place(Rect::sized(300, 450, 16, 16), (900, 900), (640, 480), 34, Scale(200));
        assert_eq!((r.left, r.right, r.top, r.bottom), (16, 624, 16, 480 - 34 - 16));
    }

    #[test]
    fn items_say_their_name_role_and_state() {
        let tile = Item::new(Id::A, Rect::sized(0, 0, 1, 1), Role::Toggle, "Bluetooth", "Turning on…").disabled(true);
        assert_eq!(describe(&tile), "Bluetooth, toggle button, Turning on…, unavailable");
        let slider = Item::new(Id::Slide, Rect::sized(0, 0, 1, 1), Role::Slider, "Volume", "42 %");
        assert_eq!(describe(&slider), "Volume, slider, 42 %");
        let back = Item::new(Id::B, Rect::sized(0, 0, 1, 1), Role::Back, "Back", "");
        assert_eq!(describe(&back), "Back, back button");
    }

    #[test]
    fn tab_goes_through_the_items_in_reading_order_and_round_skipping_text() {
        let items = grid();
        let order: Vec<_> = (0..6).scan(None, |at, _| {
            *at = tab(&items, *at, false);
            Some(items[at.unwrap()].id)
        }).collect();
        assert_eq!(order, [Id::A, Id::B, Id::C, Id::D, Id::Slide, Id::A]);
        assert_eq!(tab(&items, Some(0), true), Some(5), "Shift+Tab from the first: the last");
        assert_eq!(tab(&items, Some(5), true), Some(3), "the text is skipped");
        assert_eq!(tab::<Id>(&[], None, false), None);
    }

    #[test]
    fn the_arrows_go_to_the_nearest_item_that_way_and_stop_at_the_edges() {
        let items = grid();
        assert_eq!(toward(&items, 0, Direction::Right), Some(1));
        assert_eq!(toward(&items, 0, Direction::Down), Some(2));
        assert_eq!(toward(&items, 3, Direction::Up), Some(1));
        assert_eq!(toward(&items, 3, Direction::Left), Some(2));
        assert_eq!(toward(&items, 2, Direction::Down), Some(5), "over the text, to the slider");
        assert_eq!(toward(&items, 5, Direction::Up), Some(2), "back up: the nearer in line of the two");
        assert_eq!(toward(&items, 1, Direction::Right), None);
        assert_eq!(toward(&items, 5, Direction::Right), None, "alone in its row");
        assert_eq!(toward(&items, 5, Direction::Left), None);
        // A lone item in a row: Right does not go down to the next row.
        let lone = vec![item(Id::A, 0, 0, Role::Toggle), item(Id::B, 100, 60, Role::Button)];
        assert_eq!(toward(&lone, 0, Direction::Right), None);
        assert_eq!(toward(&lone, 0, Direction::Down), Some(1), "Down may go across");
        assert_eq!(toward(&items, 0, Direction::Up), None);
    }

    #[test]
    fn the_first_key_after_a_click_shows_the_focus_then_keys_move_and_act() {
        let items = grid();
        let mut focus = Focus::default();
        assert_eq!(key(&items, &mut focus, Key::Down, Mods::default()), KeyAct::Moved);
        assert_eq!(focus, Focus { id: Some(Id::A), ring: true }, "the first item, shown, not moved past");
        assert_eq!(keys(&items, &mut focus, &[Key::Right, Key::Down]), [KeyAct::Moved, KeyAct::Moved]);
        assert_eq!(focus.id, Some(Id::D));
        assert_eq!(key(&items, &mut focus, Key::Char(' '), Mods::default()), KeyAct::Activate(Id::D));
        assert_eq!(key(&items, &mut focus, Key::Enter, Mods::default()), KeyAct::Activate(Id::D));
        // On the slider, Left and Right change it, Up leaves it.
        key(&items, &mut focus, Key::Tab, Mods::default());
        assert_eq!(focus.id, Some(Id::Slide));
        assert_eq!(key(&items, &mut focus, Key::Left, Mods::default()), KeyAct::Step(Id::Slide, -1));
        assert_eq!(key(&items, &mut focus, Key::PageUp, Mods::default()), KeyAct::Step(Id::Slide, 5));
        assert_eq!(key(&items, &mut focus, Key::End, Mods::default()), KeyAct::Set(Id::Slide, 1.0));
        assert_eq!(key(&items, &mut focus, Key::Up, Mods::default()), KeyAct::Moved);
        assert_eq!(focus.id, Some(Id::C));
        let shift = Mods { shift: true, ..Mods::default() };
        assert_eq!(key(&items, &mut focus, Key::Tab, shift), KeyAct::Moved);
        assert_eq!(focus.id, Some(Id::B));
        assert_eq!(key(&items, &mut focus, Key::End, Mods::default()), KeyAct::Moved);
        assert_eq!(focus.id, Some(Id::Slide));
        assert_eq!(key(&items, &mut focus, Key::Escape, Mods::default()), KeyAct::Close);
        assert_eq!(key(&items, &mut focus, Key::Backspace, Mods::default()), KeyAct::Back);
        assert_eq!(key(&items, &mut focus, Key::Left, Mods { alt: true, ..Mods::default() }), KeyAct::Back);
        assert_eq!(key(&items, &mut focus, Key::Char('q'), Mods::default()), KeyAct::Nothing);
    }

    #[test]
    fn an_item_that_cannot_be_used_is_focused_but_does_not_act_and_a_gone_item_gives_way() {
        let mut items = grid();
        items[0] = items[0].clone().disabled(true);
        let mut focus = Focus::first(&items);
        assert_eq!(key(&items, &mut focus, Key::Enter, Mods::default()), KeyAct::Moved);
        focus.id = Some(Id::D);
        items.remove(3);
        focus.settle(&items);
        assert_eq!(focus.id, Some(Id::A), "the focused item went: the first has it");
        assert_eq!(hit(&items, 5, 125), None, "text is not a target");
        assert_eq!(hit(&items, 105, 5), Some(Id::B));
    }

    #[test]
    fn a_grid_is_one_tab_stop_and_its_cells_say_only_their_names() {
        let mut items = grid();
        let mut cell = |id: Id, x: i32, stop: bool| {
            let mut c = Item::new(id, Rect::sized(x, 250, 30, 30), Role::Cell, format!("Day {id:?}"), if stop { "today" } else { "" });
            c.tab_stop = stop;
            items.push(c);
        };
        cell(Id::E, 0, false);
        cell(Id::F, 40, true);
        let order: Vec<_> = (0..7).scan(None, |at, _| {
            *at = tab(&items, *at, false);
            Some(items[at.unwrap()].id)
        }).collect();
        assert_eq!(order[5], Id::F, "Tab: the grid's stop, not its first cell");
        assert_eq!(order[6], Id::A, "then round");
        assert_eq!(describe(&items[7]), "Day F, today");
        assert_eq!(describe(&items[6]), "Day E");
        assert_eq!(hit(&items, 5, 255), Some(Id::E), "every cell takes a click");
    }

    #[test]
    fn the_panels_colours_pass_wcag_aa() {
        // Both looks (#552).
        for mode in [theme::Mode::Dark, theme::Mode::Light] {
            theme::set_mode(mode);
            panel_colours_pass_wcag_aa();
        }
    }

    fn panel_colours_pass_wcag_aa() {
        // Text on the panel, on raised tiles and buttons, and white on a
        // tile that is on.
        for (fg, bg) in [(theme::text(), theme::surface()), (theme::text_secondary(), theme::surface()), (theme::text(), theme::raised()), (theme::text_secondary(), theme::raised()), (theme::on_accent(), theme::accent_strong()), (theme::text(), theme::menu_hot()), (theme::accent(), theme::surface()), (theme::error(), theme::surface())] {
            assert!(contrast(fg, bg) >= 4.5, "{fg:06x} on {bg:06x}: {}", contrast(fg, bg));
        }
        // The focus ring and a switch's outline against what is round them.
        for bg in [theme::surface(), theme::raised(), theme::accent_strong()] {
            assert!(contrast(theme::ring(), bg) >= 3.0, "ring on {bg:06x}");
        }
        assert!(contrast(theme::text_secondary(), theme::surface()) >= 3.0, "an Off switch's outline");
        assert!((contrast(0xFFFFFF, 0x000000) - 21.0).abs() < 0.05);
        assert!((contrast(0x777777, 0xFFFFFF) - 4.48).abs() < 0.02);
    }
}
