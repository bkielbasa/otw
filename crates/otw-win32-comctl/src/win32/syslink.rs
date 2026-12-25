//! COMCTL32's SysLink control (WC_LINK, #960): text with hyperlinks in
//! it, `<a href="..." id="...">` marks round each, that tells its parent
//! when one is clicked.
//!
//! What Windows' does (`scripts/windows-oracle/taskdlg.c` round 959, run
//! 50496667160, comctl32 version 6 of Windows Server 2025; the lines are
//! in `testdata/taskdialog-windows.txt`):
//!
//! - its text is the markup, as it was given (WM_GETTEXT answers it);
//!   WM_SETTEXT reads the links again;
//! - the marks' names and attributes are read whatever their case
//!   (`<A HREF="two" id="second">`); an item is LIS_ENABLED as it is made;
//! - it draws its text from its top left in its font, broken at blanks
//!   into its width, the links #0066CC and underlined, the rest in the
//!   colour WM_CTLCOLORSTATIC gives (LWS_TRANSPARENT: no background);
//! - a press on a link gives the control the focus (its parent hears
//!   NM_SETFOCUS) and that link the item focus, with no capture; letting
//!   go on the same link tells the parent NM_CLICK with an NMLINK (the
//!   link's index, id and url; state and mask 0); a press on its plain
//!   text, a release elsewhere, a link turned off (LM_SETITEM) or a
//!   double click's second press tell nothing;
//! - the focus coming in focuses the first link; Tab focuses the next
//!   and answers 0, and past the last no link and answers 1 (as do the
//!   other keys then); the focus going leaves no link focused;
//!   WM_GETDLGCODE answers DLGC_STATIC, and with a key's MSG wants Tab
//!   while there is a link to go on to and Return (`dlg_code`, #991), so
//!   a dialog's Tab walks its links and Return on one tells NM_RETURN;
//! - LM_GETIDEALHEIGHT (LM_GETIDEALSIZE) answers the height of the text
//!   broken into the width given (0: on a line), and writes the widest
//!   line and that height; LM_GETITEM and LM_SETITEM fail past the last
//!   item; LM_SETITEM changes the state bits its mask names and the url.
//!
//! Return on a focused link tells NM_RETURN with that link (round 991,
//! runs 50504412777 and 50505114731).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    controls,
    gdi::{self, GdiObject},
    gfx::{self, Rect},
    unicode, user, ApiContext, GuestMemory, GuestMemoryAt,
};

pub const LM_HITTEST: u32 = 0x0700;
pub const LM_GETIDEALHEIGHT: u32 = 0x0701;
pub const LM_SETITEM: u32 = 0x0702;
pub const LM_GETITEM: u32 = 0x0703;

pub const LIF_ITEMINDEX: u32 = 0x1;
pub const LIF_STATE: u32 = 0x2;
pub const LIF_ITEMID: u32 = 0x4;
pub const LIF_URL: u32 = 0x8;

pub const LIS_FOCUSED: u32 = 0x1;
pub const LIS_ENABLED: u32 = 0x2;
pub const LIS_VISITED: u32 = 0x4;

pub const LWS_TRANSPARENT: u32 = 0x1;

pub const NM_CLICK: u32 = 0xFFFF_FFFE;
pub const NM_RETURN: u32 = 0xFFFF_FFFC;
pub const NM_SETFOCUS: u32 = 0xFFFF_FFF9;

const WM_CREATE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_SETFOCUS: u32 = 0x0007;
const WM_KILLFOCUS: u32 = 0x0008;
const WM_SETTEXT: u32 = 0x000C;
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_SETFONT: u32 = 0x0030;
const WM_GETFONT: u32 = 0x0031;
const WM_NOTIFY: u32 = 0x004E;
const WM_GETDLGCODE: u32 = 0x0087;
const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_CHAR: u32 = 0x0102;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0D;
const VK_SHIFT: u32 = 0x10;
const DLGC_STATIC: u32 = 0x100;
const DLGC_WANTTAB: u32 = 0x2;
const DLGC_WANTMESSAGE: u32 = 0x4;

/// szID and szUrl of a LITEM, in characters.
const ID_LENGTH: u32 = 48;
const URL_LENGTH: u32 = 2084;
/// The links' colour (COLORREF of #0066CC).
const LINK_COLOUR: u32 = 0x00CC_6600;

/// A link: where its text is in the plain text, its id and url (the
/// marks' attributes) and its LIS_* state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub start: usize,
    pub end: usize,
    pub id: Vec<u16>,
    pub url: Vec<u16>,
    pub state: u32,
}

/// A SysLink: its text without the marks, its links, the link pressed,
/// and how far its text is drawn above its top (a task dialog's content
/// scrolled in its panel, #1010).
#[derive(Clone, Debug, Default)]
pub struct SysLink {
    pub plain: Vec<u16>,
    pub items: Vec<Item>,
    pub pressed: Option<usize>,
    pub scrolled: i32,
}

#[derive(Default)]
struct SysLinks(std::collections::BTreeMap<u32, SysLink>);

fn lower(unit: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
        unit + 32
    } else {
        unit
    }
}

fn starts_with_ignoring_case(text: &[u16], with: &str) -> bool {
    text.len() >= with.len() && text.iter().zip(with.bytes()).all(|(&u, b)| lower(u) == u16::from(b))
}

/// The attributes of an `<a ...>` mark (between `a` and `>`): name and
/// value, the name lowercase, the value without its quotes.
fn attributes(inside: &[u16]) -> Vec<(Vec<u16>, Vec<u16>)> {
    let (space, equals) = (u16::from(b' '), u16::from(b'='));
    let blank = |u: u16| u == space || u == u16::from(b'\t') || u == u16::from(b'\r') || u == u16::from(b'\n');
    let mut out = Vec::new();
    let mut i = 0;
    while i < inside.len() {
        while i < inside.len() && blank(inside[i]) {
            i += 1;
        }
        let start = i;
        while i < inside.len() && !blank(inside[i]) && inside[i] != equals {
            i += 1;
        }
        let name: Vec<u16> = inside[start..i].iter().map(|&u| lower(u)).collect();
        if name.is_empty() {
            i += 1;
            continue;
        }
        while i < inside.len() && blank(inside[i]) {
            i += 1;
        }
        let mut value = Vec::new();
        if inside.get(i) == Some(&equals) {
            i += 1;
            while i < inside.len() && blank(inside[i]) {
                i += 1;
            }
            match inside.get(i).copied() {
                Some(quote) if quote == u16::from(b'"') || quote == u16::from(b'\'') => {
                    let end = inside[i + 1..].iter().position(|&u| u == quote).map_or(inside.len(), |p| i + 1 + p);
                    value = inside[i + 1..end].to_vec();
                    i = end + 1;
                }
                _ => {
                    let start = i;
                    while i < inside.len() && !blank(inside[i]) {
                        i += 1;
                    }
                    value = inside[start..i].to_vec();
                }
            }
        }
        out.push((name, value));
    }
    out
}

/// A SysLink's markup read: its plain text and its links. `<a` (any
/// case) and a blank or `>` begins a link, its attributes `href` and
/// `id` up to the `>`, and `</a>` ends it (the text's end, without one);
/// a mark never closed by `>` stays text.
pub fn parse(markup: &[u16]) -> (Vec<u16>, Vec<Item>) {
    let (open, close) = (u16::from(b'<'), u16::from(b'>'));
    let mut plain = Vec::with_capacity(markup.len());
    let mut items: Vec<Item> = Vec::new();
    let mut inside: Option<Item> = None;
    let mut i = 0;
    while i < markup.len() {
        let rest = &markup[i..];
        if rest[0] == open {
            if inside.is_some() && starts_with_ignoring_case(rest, "</a>") {
                let mut item = inside.take().unwrap();
                item.end = plain.len();
                items.push(item);
                i += 4;
                continue;
            }
            let begins = inside.is_none()
                && starts_with_ignoring_case(rest, "<a")
                && rest.get(2).is_some_and(|&u| u == close || u == u16::from(b' ') || u == u16::from(b'\t'));
            if let (true, Some(end)) = (begins, rest.iter().position(|&u| u == close)) {
                let mut item = Item { start: plain.len(), state: LIS_ENABLED, ..Item::default() };
                for (name, value) in attributes(&rest[2..end]) {
                    match String::from_utf16_lossy(&name).as_str() {
                        "href" => item.url = value,
                        "id" => item.id = value,
                        _ => {}
                    }
                }
                inside = Some(item);
                i += end + 1;
                continue;
            }
        }
        plain.push(markup[i]);
        i += 1;
    }
    if let Some(mut item) = inside {
        item.end = plain.len();
        items.push(item);
    }
    (plain, items)
}

/// A piece of a line: the plain text from `start` to `end`, at `x` on
/// `line`, `width` wide, of a link or not.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub line: i32,
    pub x: i32,
    pub width: i32,
    pub start: usize,
    pub end: usize,
    pub item: Option<usize>,
}

/// Lay `plain` out in `room` pixels (0: unbroken): words after one
/// another while they fit, a word too wide alone cut where it does not
/// fit, a line feed a new line; the pieces split where links begin and
/// end. The runs, the widest line (without its trailing blanks) and the
/// lines.
pub fn lay_out(plain: &[u16], items: &[Item], room: i32, width: &dyn Fn(&[u16]) -> i32) -> (Vec<Run>, i32, i32) {
    let room = if room <= 0 { i32::MAX } else { room };
    let (space, newline) = (u16::from(b' '), u16::from(b'\n'));
    let item_of = |at: usize| items.iter().position(|it| (it.start..it.end).contains(&at));
    let mut runs = Vec::new();
    let (mut line, mut x, mut widest) = (0, 0, 0);
    // Place plain[start..end] at x on this line, split at links' ends.
    let place = |runs: &mut Vec<Run>, line: i32, x: i32, start: usize, end: usize| {
        let mut from = start;
        while from < end {
            let item = item_of(from);
            let mut to = from + 1;
            while to < end && item_of(to) == item {
                to += 1;
            }
            let left = x + width(&plain[start..from]);
            runs.push(Run { line, x: left, width: x + width(&plain[start..to]) - left, start: from, end: to, item });
            from = to;
        }
    };
    let mut i = 0;
    let mut last_line_end = 0;
    while i < plain.len() {
        if plain[i] == newline {
            widest = widest.max(last_line_end);
            line += 1;
            x = 0;
            last_line_end = 0;
            i += 1;
            continue;
        }
        // A word and the blanks after it.
        let mut word_end = i;
        while word_end < plain.len() && plain[word_end] != space && plain[word_end] != newline {
            word_end += 1;
        }
        let mut end = word_end;
        while end < plain.len() && plain[end] == space {
            end += 1;
        }
        let core = width(&plain[i..word_end]);
        if x > 0 && x + core > room {
            widest = widest.max(last_line_end);
            line += 1;
            x = 0;
        }
        let mut start = i;
        // Too wide alone: the characters that fit, on lines of their own.
        while x == 0 && width(&plain[start..word_end]) > room && word_end - start > 1 {
            let fits = (1..word_end - start).take_while(|&n| width(&plain[start..start + n]) <= room).last().unwrap_or(1);
            place(&mut runs, line, 0, start, start + fits);
            widest = widest.max(width(&plain[start..start + fits]));
            line += 1;
            start += fits;
        }
        place(&mut runs, line, x, start, end);
        last_line_end = x + width(&plain[start..word_end]);
        x += width(&plain[start..end]);
        i = end;
    }
    widest = widest.max(last_line_end);
    let lines = if plain.is_empty() { 0 } else { line + 1 };
    (runs, widest, lines)
}

/// The link at (x, y) of lines `line_height` high, if any.
pub fn item_at(runs: &[Run], line_height: i32, x: i32, y: i32) -> Option<usize> {
    if y < 0 || line_height <= 0 {
        return None;
    }
    let line = y / line_height;
    runs.iter().find(|r| r.line == line && (r.x..r.x + r.width).contains(&x)).and_then(|r| r.item)
}

impl SysLink {
    pub fn new(markup: &[u16]) -> SysLink {
        let (plain, items) = parse(markup);
        SysLink { plain, items, pressed: None, scrolled: 0 }
    }

    pub fn focused(&self) -> Option<usize> {
        self.items.iter().position(|it| it.state & LIS_FOCUSED != 0)
    }

    fn focus(&mut self, item: Option<usize>) {
        for (index, it) in self.items.iter_mut().enumerate() {
            if Some(index) == item {
                it.state |= LIS_FOCUSED;
            } else {
                it.state &= !LIS_FOCUSED;
            }
        }
    }

    fn enabled(&self, item: usize) -> bool {
        self.items.get(item).is_some_and(|it| it.state & LIS_ENABLED != 0)
    }

    /// A press: on an enabled link, it is focused and pressed.
    pub fn press(&mut self, item: Option<usize>) {
        self.pressed = item.filter(|&i| self.enabled(i));
        if self.pressed.is_some() {
            self.focus(self.pressed);
        }
    }

    /// A release: the link to tell of, when it is the one pressed.
    pub fn release(&mut self, item: Option<usize>) -> Option<usize> {
        let pressed = self.pressed.take();
        pressed.filter(|&p| Some(p) == item && self.enabled(p))
    }

    /// Tab (Shift+Tab: `back`): the next (previous) enabled link
    /// focused, or none past the last; whether one is.
    pub fn tab(&mut self, back: bool) -> bool {
        let next = self.next(back);
        self.focus(next);
        next.is_some()
    }

    /// The link Tab (Shift+Tab: `back`) would focus.
    pub fn next(&self, back: bool) -> Option<usize> {
        let count = self.items.len();
        match (self.focused(), back) {
            (Some(at), false) => (at + 1..count).find(|&i| self.enabled(i)),
            (Some(at), true) => (0..at).rev().find(|&i| self.enabled(i)),
            (None, false) => (0..count).find(|&i| self.enabled(i)),
            (None, true) => (0..count).rev().find(|&i| self.enabled(i)),
        }
    }

    /// The focus coming in: the first link focused (none without one).
    pub fn focus_in(&mut self) {
        let first = (0..self.items.len()).find(|&i| self.enabled(i));
        self.focus(first);
    }

    pub fn focus_out(&mut self) {
        self.focus(None);
        self.pressed = None;
    }
}

/// The focused link of a SysLink window (None: none, or no SysLink).
pub fn focused_link(ctx: &ApiContext, hwnd: u32) -> Option<usize> {
    ctx.shared.borrow_mut().gui.ext.get_mut::<SysLinks>().0.get(&hwnd).and_then(|l| l.focused())
}

fn with_link<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut SysLink) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<SysLinks>().0.entry(hwnd).or_default())
}

/// A SysLink's link by index, for the task dialog (#960): its url.
pub fn url_of(ctx: &ApiContext, hwnd: u32, item: usize) -> Option<Vec<u16>> {
    let shared = ctx.shared.borrow();
    shared.gui.ext.find::<SysLinks>()?.0.get(&hwnd)?.items.get(item).map(|it| it.url.clone())
}

/// Draw the text `by` pixels higher than the window's top, as a task
/// dialog's content scrolled in its panel (#1010): what is above the
/// top is cut, and a point is a link of the text where it is drawn.
pub fn scroll_to(ctx: &ApiContext, hwnd: u32, by: i32) {
    with_link(ctx, hwnd, |l| l.scrolled = by);
    redraw(ctx, hwnd);
}

/// Read the markup again from the window's text.
pub fn reread(ctx: &ApiContext, hwnd: u32) {
    let markup = ctx.shared.borrow().gui.window(hwnd).map(|w| unicode::title_units(&w.title)).unwrap_or_default();
    with_link(ctx, hwnd, |l| *l = SysLink::new(&markup));
    redraw(ctx, hwnd);
}

fn redraw(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

/// The font it draws in: WM_SETFONT's, else the message font ("Segoe
/// UI" 12 pixels, the run's: lines 15 high).
fn font_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    let font = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font);
    if font != 0 {
        font
    } else {
        controls::command_link_fonts(ctx).1
    }
}

/// Lay it out in its font, `room` wide: the runs, widest line, lines and
/// line height.
fn measured(ctx: &ApiContext, hwnd: u32, room: i32) -> (Vec<Run>, i32, i32, i32) {
    let link = with_link(ctx, hwnd, |l| l.clone());
    let font = font_of(ctx, hwnd);
    let hdc = ctx.shared.borrow_mut().gdi.new_dc(gdi::DcTarget::Memory);
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.font = font;
    }
    let width = |piece: &[u16]| if piece.is_empty() { 0 } else { controls::label_extent(ctx, hdc, piece).0 };
    let line_height = controls::label_extent(ctx, hdc, &[u16::from(b'X')]).1.max(1);
    let narrowest = link.plain.iter().filter(|&&u| u != u16::from(b' ') && u != u16::from(b'\n')).map(|&u| width(&[u])).min().unwrap_or(0);
    let out = if room > 0 && room < narrowest {
        // (Not a letter fits: nothing, as Windows' LM_GETIDEALSIZE of 1.)
        (Vec::new(), 0, 0, line_height)
    } else {
        let (runs, widest, lines) = lay_out(&link.plain, &link.items, room, &width);
        (runs, widest, lines, line_height)
    };
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    out
}

fn client_width(ctx: &ApiContext, hwnd: u32) -> i32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| user::client_size(w).0)
}

fn point(lparam: u32) -> (i32, i32) {
    ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32)
}

fn link_at(ctx: &ApiContext, hwnd: u32, lparam: u32) -> Option<usize> {
    let (x, y) = point(lparam);
    link_at_point(ctx, hwnd, x, y)
}

/// The link at a point of the window, the text drawn `scrolled` higher.
pub(crate) fn link_at_point(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> Option<usize> {
    let (runs, _, _, line_height) = measured(ctx, hwnd, client_width(ctx, hwnd).max(1));
    let scrolled = with_link(ctx, hwnd, |l| l.scrolled);
    item_at(&runs, line_height, x, y + scrolled)
}

/// Where a LITEM's fields are in memory: its NMHDR before it in an
/// NMLINK (12 bytes, 24 in a 64-bit program).
fn header_size(memory: &dyn GuestMemory) -> u32 {
    if memory.ptr_size() == 8 {
        24
    } else {
        12
    }
}

/// Every address here whole: a 64-bit program's LITEM and LHITTESTINFO
/// may be above 4 GiB (#2028).
fn write_units(memory: &mut dyn GuestMemory, va: u64, units: &[u16], room: u32) {
    let take = units.len().min(room.saturating_sub(1) as usize);
    let bytes: Vec<u8> = units[..take].iter().chain(core::iter::once(&0)).flat_map(|u| u.to_le_bytes()).collect();
    let _ = memory.write_bytes_at(va, &bytes);
}

fn read_units(memory: &mut dyn GuestMemory, va: u64, room: u32) -> Vec<u16> {
    let bytes = memory.read_bytes_at(va, room as usize * 2).unwrap_or_default();
    bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect()
}

/// Write an item into a LITEM at `va`: the fields `mask` names.
fn write_item(memory: &mut dyn GuestMemory, va: u64, index: usize, item: &Item, mask: u32, state_mask: u32) {
    if mask & LIF_STATE != 0 {
        let _ = memory.write_u32_at(va + 8, item.state & state_mask);
    }
    if mask & LIF_ITEMID != 0 {
        write_units(memory, va + 16, &item.id, ID_LENGTH);
    }
    if mask & LIF_URL != 0 {
        write_units(memory, va + 16 + u64::from(ID_LENGTH * 2), &item.url, URL_LENGTH);
    }
    let _ = memory.write_u32_at(va + 4, index as u32);
}

/// Tell the parent: NMHDR, and with an item an NMLINK (its index, id
/// and url; mask and state 0, as Windows' NM_CLICK).
fn notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, item: Option<usize>) -> u32 {
    let (parent, id) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), |w| (w.parent, w.id));
    if parent == 0 {
        return 0;
    }
    let header = header_size(memory);
    let size = header + 16 + (ID_LENGTH + URL_LENGTH) * 2;
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let ptr = memory.ptr_size();
    let _ = memory.write_u32(block, hwnd);
    let _ = memory.write_u32(block + ptr, id);
    let _ = memory.write_u32(block + 2 * ptr, code);
    if let Some(index) = item {
        let it = with_link(ctx, hwnd, |l| l.items.get(index).cloned()).unwrap_or_default();
        write_item(memory, u64::from(block + header), index, &it, LIF_ITEMID | LIF_URL, 0);
    }
    let answer = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    answer
}

fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let Some(window) = ctx.shared.borrow().gui.window(hwnd).cloned() else {
        user::free_scratch(ctx, ps);
        return;
    };
    let (cw, ch) = user::client_size(&window);
    let (text_color, _, fill) = controls::control_colors(ctx, memory, hwnd, WM_CTLCOLORSTATIC, hdc);
    if user::full_style(&window) & LWS_TRANSPARENT == 0 {
        if let gfx::Fill::Solid(colour) = fill {
            let mut shared = ctx.shared.borrow_mut();
            user::with_painter(&mut shared, hwnd, true, |p| p.fill(Rect::new(0, 0, cw, ch), colour));
        }
    }
    let font = font_of(ctx, hwnd);
    let underlined = match ctx.shared.borrow().gdi.objects.get(&font) {
        Some(GdiObject::Font(lf)) => Some(gdi::LogFont { underline: true, ..lf.clone() }),
        _ => None,
    };
    let underlined = underlined.map_or(font, |lf| ctx.shared.borrow_mut().gdi.insert(GdiObject::Font(lf)));
    let (runs, _, _, line_height) = measured(ctx, hwnd, cw.max(1));
    let link = with_link(ctx, hwnd, |l| l.clone());
    let rect = user::scratch(ctx, 16);
    for run in &runs {
        let is_link = run.item.is_some_and(|i| link.items[i].state & LIS_ENABLED != 0);
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = if is_link { underlined } else { font };
            dc.attrs.text_color = if is_link { LINK_COLOUR } else { text_color };
            dc.attrs.bk_mode = 1;
        }
        let top = run.line * line_height - link.scrolled;
        if top + line_height <= 0 || top >= ch {
            continue;
        }
        let _ = gdi::write_rect(memory, rect, Rect::new(run.x, top, run.x + run.width + 1, top + line_height));
        // DT_SINGLELINE | DT_NOPREFIX.
        gdi::draw_text_wide(ctx, memory, hdc, &link.plain[run.start..run.end], rect, 0x20 | 0x800);
    }
    user::free_scratch(ctx, rect);
    if underlined != font {
        ctx.shared.borrow_mut().gdi.objects.remove(&underlined);
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

fn shift_down(ctx: &ApiContext) -> bool {
    ctx.shared.borrow().gui.keys.get(VK_SHIFT as usize).is_some_and(|k| k & 0x80 != 0)
}

/// WM_GETDLGCODE (#991; `taskdlg.c` round 991, run 50504412777, a
/// plain dialog under IsDialogMessage): DLGC_STATIC; asked with the MSG
/// of a Tab's key going down (Shift held: backwards) and DLGC_WANTTAB
/// too while there is a link to go on to, so Tab walks the links and
/// then leaves; with a Return's, DLGC_WANTMESSAGE too (Return tells
/// NM_RETURN); with a WM_CHAR's, DLGC_WANTTAB too.
/// The MSG at its whole address: IsDialogMessage's copy (OTW's), or one a
/// 64-bit program sends above 4 GiB (Round 20 of #2028).
fn dlg_code(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, lparam: u64) -> u32 {
    if lparam == 0 {
        return DLGC_STATIC;
    }
    let message = user::read_message_at(memory, lparam);
    match (message.message, message.wparam) {
        (WM_KEYDOWN, VK_TAB) => {
            let back = shift_down(ctx);
            DLGC_STATIC | if with_link(ctx, hwnd, |l| l.next(back)).is_some() { DLGC_WANTTAB } else { 0 }
        }
        (WM_KEYDOWN, VK_RETURN) => DLGC_STATIC | DLGC_WANTMESSAGE,
        (WM_CHAR, _) => DLGC_STATIC | DLGC_WANTTAB,
        _ => DLGC_STATIC,
    }
}

/// The SysLink's window procedure (`OTW_SysLinkProc`).
pub fn syslink_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    match msg {
        WM_CREATE => {
            let answer = user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            reread(ctx, hwnd);
            answer
        }
        WM_DESTROY => {
            ctx.shared.borrow_mut().gui.ext.get_mut::<SysLinks>().0.remove(&hwnd);
            0
        }
        WM_SETTEXT => {
            let answer = user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            reread(ctx, hwnd);
            answer
        }
        WM_SETFONT => {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.font = wparam;
            }
            if lparam != 0 {
                redraw(ctx, hwnd);
            }
            0
        }
        WM_GETFONT => ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font),
        WM_PAINT => {
            paint(ctx, memory, hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_GETDLGCODE => dlg_code(ctx, memory, hwnd, crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1),
        WM_SETFOCUS => {
            // (A press focuses its link after this.)
            with_link(ctx, hwnd, |l| l.focus_in());
            redraw(ctx, hwnd);
            notify(ctx, memory, hwnd, NM_SETFOCUS, None);
            0
        }
        WM_KILLFOCUS => {
            with_link(ctx, hwnd, |l| l.focus_out());
            redraw(ctx, hwnd);
            0
        }
        WM_LBUTTONDOWN => {
            let item = link_at(ctx, hwnd, lparam);
            if ctx.shared.borrow().gui.focus_hwnd != hwnd {
                user::set_focus(ctx, memory, hwnd);
            }
            with_link(ctx, hwnd, |l| l.press(item));
            redraw(ctx, hwnd);
            0
        }
        WM_LBUTTONUP => {
            let item = link_at(ctx, hwnd, lparam);
            if let Some(clicked) = with_link(ctx, hwnd, |l| l.release(item)) {
                notify(ctx, memory, hwnd, NM_CLICK, Some(clicked));
            }
            0
        }
        WM_KEYDOWN => {
            match wparam {
                VK_TAB => {
                    let back = shift_down(ctx);
                    with_link(ctx, hwnd, |l| l.tab(back));
                    redraw(ctx, hwnd);
                }
                VK_RETURN => {
                    if let Some(item) = with_link(ctx, hwnd, |l| l.focused().filter(|&i| l.enabled(i))) {
                        notify(ctx, memory, hwnd, NM_RETURN, Some(item));
                    }
                }
                _ => {}
            }
            u32::from(with_link(ctx, hwnd, |l| l.focused()).is_none())
        }
        WM_CHAR | WM_KEYUP => u32::from(with_link(ctx, hwnd, |l| l.focused()).is_none()),
        // LM_GETIDEALHEIGHT (LM_GETIDEALSIZE): the height in wParam's
        // width (0: on a line), and the widest line and it in lParam's
        // SIZE.
        LM_GETIDEALHEIGHT => {
            let (_, widest, lines, line_height) = measured(ctx, hwnd, wparam as i32);
            let height = lines * line_height;
            // (The SIZE whole, as the program's SendMessage gives it,
            // #2028.)
            let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if at != 0 {
                let _ = memory.write_u32_at(at, widest as u32);
                let _ = memory.write_u32_at(at + 4, height as u32);
            }
            height as u32
        }
        LM_GETITEM | LM_SETITEM => {
            // (The LITEM whole, #2028.)
            let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if at == 0 {
                return 0;
            }
            let mask = memory.read_u32_at(at).unwrap_or(0);
            let index = memory.read_u32_at(at + 4).unwrap_or(0) as usize;
            let state = memory.read_u32_at(at + 8).unwrap_or(0);
            let state_mask = memory.read_u32_at(at + 12).unwrap_or(0);
            let Some(mut item) = with_link(ctx, hwnd, |l| l.items.get(index).cloned()) else { return 0 };
            if msg == LM_GETITEM {
                write_item(memory, at, index, &item, mask, state_mask);
                return 1;
            }
            if mask & LIF_STATE != 0 {
                item.state = (item.state & !state_mask) | (state & state_mask);
            }
            if mask & LIF_ITEMID != 0 {
                item.id = read_units(memory, at + 16, ID_LENGTH);
            }
            if mask & LIF_URL != 0 {
                item.url = read_units(memory, at + 16 + u64::from(ID_LENGTH * 2), URL_LENGTH);
            }
            with_link(ctx, hwnd, |l| l.items[index] = item);
            redraw(ctx, hwnd);
            1
        }
        // LM_HITTEST: an LHITTESTINFO, its POINT then its LITEM (whole,
        // #2028).
        LM_HITTEST => {
            let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if at == 0 {
                return 0;
            }
            let x = memory.read_u32_at(at).unwrap_or(0) as i32;
            let y = memory.read_u32_at(at + 4).unwrap_or(0) as i32;
            let Some(index) = link_at_point(ctx, hwnd, x, y) else { return 0 };
            let item = with_link(ctx, hwnd, |l| l.items[index].clone());
            write_item(memory, at + 8, index, &item, LIF_ITEMINDEX | LIF_STATE | LIF_ITEMID | LIF_URL, u32::MAX);
            1
        }
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod items_high_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    const PROBE: &str = "Content with <a href=\"one\">the first link</a> and <A HREF=\"two\" id=\"second\">another</A>, and <a>one without a target</a>.";

    /// #960: the marks read as Windows reads them (`taskdlg.c` round 959,
    /// run 50496667160: "items as made": three links, LIS_ENABLED, the
    /// second's id "second" from `<A HREF="two" id="second">`).
    #[test]
    fn a_syslinks_markup_is_read_as_windows_reads_it() {
        let (plain, items) = parse(&units(PROBE));
        assert_eq!(String::from_utf16_lossy(&plain), "Content with the first link and another, and one without a target.");
        let seen: Vec<(String, String, String, u32)> = items
            .iter()
            .map(|it| (String::from_utf16_lossy(&plain[it.start..it.end]), String::from_utf16_lossy(&it.id), String::from_utf16_lossy(&it.url), it.state))
            .collect();
        assert_eq!(
            seen,
            [
                ("the first link".into(), "".into(), "one".into(), 2),
                ("another".into(), "second".into(), "two".into(), 2),
                ("one without a target".into(), "".into(), "".into(), 2)
            ]
        );
        let (plain, items) = parse(&units("Plain, <a href='x'>one</a>. <b>bold</b> < a > x <a href"));
        assert_eq!(String::from_utf16_lossy(&plain), "Plain, one. <b>bold</b> < a > x <a href", "other marks and an open one stay text");
        assert_eq!(items.len(), 1);
        assert_eq!(String::from_utf16_lossy(&items[0].url), "x");
        let (_, items) = parse(&units("<a href=\"x\">to the end"));
        assert_eq!((items[0].start, items[0].end), (0, 10), "a link not closed runs to the end");
    }

    /// Widths of a font where every letter is 7 and a blank 3 (Segoe
    /// UI 12 pixels' "n" and blank).
    fn width(piece: &[u16]) -> i32 {
        piece.iter().map(|&u| if u == u16::from(b' ') { 3 } else { 7 }).sum()
    }

    /// #960: the text broken at blanks into the width, the links split
    /// from the text round them, and where a point falls.
    #[test]
    fn a_syslink_lays_its_text_out_and_finds_its_links() {
        let (plain, items) = parse(&units("ab <a>cd ef</a> gh"));
        let (runs, widest, lines) = lay_out(&plain, &items, 0, &width);
        assert_eq!((widest, lines), (7 * 8 + 3 * 3, 1));
        assert_eq!(runs.iter().map(|r| (r.x, r.width, r.item)).collect::<Vec<_>>(), [(0, 17, None), (17, 17, Some(0)), (34, 14, Some(0)), (48, 3, None), (51, 14, None)]);
        let (runs, widest, lines) = lay_out(&plain, &items, 30, &width);
        assert_eq!((widest, lines), (14, 4), "a word a line");
        assert_eq!(item_at(&runs, 15, 3, 20), Some(0), "cd on the second line");
        assert_eq!(item_at(&runs, 15, 3, 50), None, "gh");
        assert_eq!(item_at(&runs, 15, 20, 20), None, "past cd's blank");
        // A word too wide alone is cut.
        let (_, widest, lines) = lay_out(&units("abcdefgh"), &[], 30, &width);
        assert_eq!((widest, lines), (28, 2));
    }

    /// #960: what a press, a release and the keys do to the links
    /// (`taskdlg.c` round 959, run 50496667160, the "r959 l" lines).
    #[test]
    fn a_syslinks_links_are_pressed_and_tabbed_through_as_on_windows() {
        let mut link = SysLink::new(&units(PROBE));
        let states = |l: &SysLink| l.items.iter().map(|it| it.state).collect::<Vec<_>>();
        // Pressed and let go on the first: told of it, the first focused.
        link.press(Some(0));
        assert_eq!(states(&link), [3, 2, 2]);
        assert_eq!(link.release(Some(0)), Some(0));
        // Pressed on the second, let go on plain text: nothing.
        link.press(Some(1));
        assert_eq!(link.release(None), None);
        assert_eq!(states(&link), [2, 3, 2]);
        // Pressed on plain text, let go on the first: nothing, the focus stays.
        link.press(None);
        assert_eq!(link.release(Some(0)), None);
        assert_eq!(states(&link), [2, 3, 2]);
        // The focus out and in again: the first link.
        link.focus_out();
        assert_eq!(states(&link), [2, 2, 2]);
        link.focus_in();
        assert_eq!(states(&link), [3, 2, 2]);
        // Tab: the second, the third, then none (answered 1).
        assert!(link.tab(false));
        assert!(link.tab(false));
        assert_eq!(states(&link), [2, 2, 3]);
        assert!(!link.tab(false));
        assert_eq!(states(&link), [2, 2, 2]);
        // A link turned off is not told of.
        link.items[0].state &= !LIS_ENABLED;
        link.press(Some(0));
        assert_eq!(link.release(Some(0)), None);
    }
}
