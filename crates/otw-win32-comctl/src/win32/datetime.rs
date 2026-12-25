//! COMCTL32's date and time picker (SysDateTimePick32, #626): a date or
//! time shown in fields after a format (the locale's short or long date
//! or its time, DTS_*, or DTM_SETFORMAT's picture: d, M, y, h, H, m, s,
//! t, 'quoted' text, X fields the parent fills in, DTN_FORMAT), each
//! field picked by the mouse or the arrows and changed by Up and Down or
//! by typing its digits; a check box before them (DTS_SHOWNONE) for "no
//! date"; after them a button that drops a month calendar down
//! (`monthcal`), or with DTS_UPDOWN an up-down control (`updown`, #635)
//! whose arrows step the picked field (UDN_DELTAPOS). The parent hears
//! of every change (DTN_DATETIMECHANGE), of the calendar opening and
//! closing (DTN_DROPDOWN, DTN_CLOSEUP), and with DTS_APPCANPARSE reads
//! what the user typed after F2 (DTN_USERSTRING).
//!
//! What DTM_SETSYSTEMTIME, DTM_SETRANGE, DTM_SETFORMAT, DTM_SETMCCOLOR,
//! DTM_GETMONTHCAL and WM_SETTEXT answer is Windows' as Wine's tests
//! find it (dlls/comctl32/tests/datetime.c).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    comctl32::{units, ListFont, ListText},
    gdi::sys_color,
    gfx::Rect,
    monthcal::{self, date_of, read_st, read_st_at, with_date, write_st, write_st_at, St},
    user,
    x64::{Layout, View, F},
    ApiContext, GuestMemory, GuestMemoryAt,
};

pub const DTM_GETSYSTEMTIME: u32 = 0x1001;
pub const DTM_SETSYSTEMTIME: u32 = 0x1002;
pub const DTM_GETRANGE: u32 = 0x1003;
pub const DTM_SETRANGE: u32 = 0x1004;
pub const DTM_SETFORMATA: u32 = 0x1005;
pub const DTM_SETMCCOLOR: u32 = 0x1006;
pub const DTM_GETMCCOLOR: u32 = 0x1007;
pub const DTM_GETMONTHCAL: u32 = 0x1008;
pub const DTM_SETMCFONT: u32 = 0x1009;
pub const DTM_GETMCFONT: u32 = 0x100A;
pub const DTM_SETMCSTYLE: u32 = 0x100B;
pub const DTM_GETMCSTYLE: u32 = 0x100C;
pub const DTM_CLOSEMONTHCAL: u32 = 0x100D;
pub const DTM_GETDATETIMEPICKERINFO: u32 = 0x100E;
pub const DTM_GETIDEALSIZE: u32 = 0x100F;
pub const DTM_SETFORMATW: u32 = 0x1032;

pub const DTN_DATETIMECHANGE: u32 = -759i32 as u32;
pub const DTN_USERSTRINGA: u32 = -758i32 as u32;
pub const DTN_WMKEYDOWNA: u32 = -757i32 as u32;
pub const DTN_FORMATA: u32 = -756i32 as u32;
pub const DTN_FORMATQUERYA: u32 = -755i32 as u32;
pub const DTN_DROPDOWN: u32 = -754i32 as u32;
pub const DTN_CLOSEUP: u32 = -753i32 as u32;
pub const DTN_USERSTRINGW: u32 = -745i32 as u32;
pub const DTN_WMKEYDOWNW: u32 = -744i32 as u32;
pub const DTN_FORMATW: u32 = -743i32 as u32;
pub const DTN_FORMATQUERYW: u32 = -742i32 as u32;
pub const NM_SETFOCUS: u32 = -7i32 as u32;
pub const NM_KILLFOCUS: u32 = -8i32 as u32;

pub const DTS_UPDOWN: u32 = 0x1;
pub const DTS_SHOWNONE: u32 = 0x2;
pub const DTS_LONGDATEFORMAT: u32 = 0x4;
pub const DTS_TIMEFORMAT: u32 = 0x9;
pub const DTS_SHORTDATECENTURYFORMAT: u32 = 0xC;
pub const DTS_APPCANPARSE: u32 = 0x10;
pub const DTS_RIGHTALIGN: u32 = 0x20;

pub const GDT_ERROR: u32 = u32::MAX;
pub const GDT_VALID: u32 = 0;
pub const GDT_NONE: u32 = 1;

const WM_NOTIFY: u32 = 0x004E;
const VK_RETURN: u32 = 0x0D;
const VK_ESCAPE: u32 = 0x1B;
/// The drop-down button's and the up-down's width (SM_CXVSCROLL).
const BUTTON: i32 = 17;
/// The check box's side (DTS_SHOWNONE).
const CHECK: i32 = 13;

/// NMDATETIMECHANGE: NMHDR, dwFlags, st.
pub const NMDATETIMECHANGE: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::Bytes(16)]);
/// NMDATETIMESTRING: NMHDR, pszUserString, st, dwFlags.
pub const NMDATETIMESTRING: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::P, F::Bytes(16), F::D]);
/// NMDATETIMEWMKEYDOWN: NMHDR, nVirtKey, pszFormat, st.
pub const NMDATETIMEWMKEYDOWN: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::P, F::Bytes(16)]);
/// NMDATETIMEFORMAT: NMHDR, pszFormat, st, pszDisplay, szDisplay[64]
/// (characters: 128 bytes in the W form).
pub const NMDATETIMEFORMAT: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::P, F::Bytes(16), F::P, F::Bytes(128)]);
/// NMDATETIMEFORMATQUERY: NMHDR, pszFormat, szMax.
pub const NMDATETIMEFORMATQUERY: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::P, F::A(2)]);
/// DATETIMEPICKERINFO: cbSize, rcCheck, stateCheck, rcButton,
/// stateButton, hwndEdit, hwndUD, hwndDropDown.
pub const DATETIMEPICKERINFO: Layout = Layout::new(&[F::D, F::A(4), F::D, F::A(4), F::D, F::P, F::P, F::P]);

/// What a field of the format shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Literal,
    Day,
    /// The day's name (ddd, dddd).
    Weekday,
    Month,
    Year,
    Hour12,
    Hour24,
    Minute,
    Second,
    AmPm,
    /// X..X: the parent's (DTN_FORMAT).
    Callback,
}

/// A field of a format: its kind, its letters' count, the text of a
/// literal or a callback's letters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub kind: Kind,
    pub len: usize,
    pub text: String,
}

impl Field {
    fn literal(text: &str) -> Self {
        Self { kind: Kind::Literal, len: 0, text: text.into() }
    }

    pub fn editable(&self) -> bool {
        self.kind != Kind::Literal
    }

    fn numeric(&self) -> bool {
        match self.kind {
            Kind::Day | Kind::Year | Kind::Hour12 | Kind::Hour24 | Kind::Minute | Kind::Second => true,
            Kind::Month => self.len <= 2,
            _ => false,
        }
    }
}

/// Split a picture (GetDateFormat's and GetTimeFormat's letters) into
/// fields: runs of one letter, 'quoted' text ('' a quote), the rest as
/// it is.
pub fn parse_format(format: &str) -> Vec<Field> {
    let mut fields: Vec<Field> = Vec::new();
    let push_literal = |fields: &mut Vec<Field>, text: &str| match fields.last_mut() {
        Some(last) if last.kind == Kind::Literal => last.text.push_str(text),
        _ => fields.push(Field::literal(text)),
    };
    let chars: Vec<char> = format.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            // Quoted: up to the next lone quote; '' is a quote.
            let mut text = String::new();
            i += 1;
            if i < chars.len() && chars[i] == '\'' {
                push_literal(&mut fields, "'");
                i += 1;
                continue;
            }
            while i < chars.len() {
                if chars[i] == '\'' {
                    if i + 1 < chars.len() && chars[i + 1] == '\'' {
                        text.push('\'');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                text.push(chars[i]);
                i += 1;
            }
            push_literal(&mut fields, &text);
            continue;
        }
        let run = chars[i..].iter().take_while(|&&r| r == c).count();
        let kind = match c {
            'd' if run >= 3 => Kind::Weekday,
            'd' => Kind::Day,
            'M' => Kind::Month,
            'y' => Kind::Year,
            'h' => Kind::Hour12,
            'H' => Kind::Hour24,
            'm' => Kind::Minute,
            's' => Kind::Second,
            't' => Kind::AmPm,
            'X' => Kind::Callback,
            _ => {
                push_literal(&mut fields, &c.to_string());
                i += 1;
                continue;
            }
        };
        let text = if kind == Kind::Callback { chars[i..i + run].iter().collect() } else { String::new() };
        fields.push(Field { kind, len: run, text });
        i += run;
    }
    fields
}

/// A field's text for a date and time (a callback's: none here).
pub fn format_field(ctx: &ApiContext, field: &Field, st: &St) -> String {
    let date = date_of(st).unwrap_or_default();
    let weekday = u32::from(date.weekday());
    let two = |n: u16, len: usize| if len >= 2 { format!("{n:02}") } else { format!("{n}") };
    match field.kind {
        Kind::Literal => field.text.clone(),
        Kind::Callback => String::new(),
        Kind::Day => two(st[3], field.len),
        // LOCALE_SABBREVDAYNAME1 and LOCALE_SDAYNAME1 are Monday's.
        Kind::Weekday if field.len == 3 => monthcal::locale(ctx, 0x31 + (weekday + 6) % 7),
        Kind::Weekday => monthcal::locale(ctx, 0x2A + (weekday + 6) % 7),
        Kind::Month => match field.len {
            1 | 2 => two(st[1], field.len),
            3 => monthcal::locale(ctx, 0x44 + u32::from(st[1].clamp(1, 12)) - 1),
            _ => monthcal::locale(ctx, 0x38 + u32::from(st[1].clamp(1, 12)) - 1),
        },
        Kind::Year => match field.len {
            1 => format!("{}", st[0] % 100),
            2 => format!("{:02}", st[0] % 100),
            _ => format!("{}", st[0]),
        },
        Kind::Hour12 => two(if st[4] % 12 == 0 { 12 } else { st[4] % 12 }, field.len),
        Kind::Hour24 => two(st[4], field.len),
        Kind::Minute => two(st[5], field.len),
        Kind::Second => two(st[6], field.len),
        Kind::AmPm => {
            let text = monthcal::locale(ctx, if st[4] < 12 { 0x28 } else { 0x29 });
            if field.len == 1 {
                text.chars().take(1).collect()
            } else {
                text
            }
        }
    }
}

/// A picture's text for a date and time (callback fields left out).
pub fn format_fields(ctx: &ApiContext, fields: &[Field], st: &St) -> String {
    fields.iter().map(|f| format_field(ctx, f, st)).collect()
}

/// A date picker's state.
#[derive(Clone, Debug)]
pub struct DatePicker {
    pub st: St,
    /// Unchecked (DTS_SHOWNONE): no date.
    pub valid: bool,
    pub range: [Option<St>; 2],
    /// DTM_SETFORMAT's picture (none: the style's).
    pub format: Option<String>,
    pub mc_colours: [u32; 6],
    pub mc_font: u32,
    pub mc_style: u32,
    /// The drop-down calendar while it is shown.
    pub month_cal: u32,
    /// The field picked (an index of the format's fields).
    pub selected: Option<usize>,
    /// The digits typed into the picked field so far: their value and
    /// count.
    pub typed: Option<(u32, u32)>,
    /// DTS_SHOWNONE as created (it cannot change later).
    pub show_none: bool,
    pub focused: bool,
    /// The edit F2 opens (DTS_APPCANPARSE).
    pub user_edit: u32,
    /// The up-down control (DTS_UPDOWN, #635).
    pub up_down: u32,
    pub unicode: Option<bool>,
}

impl Default for DatePicker {
    fn default() -> Self {
        let now = monthcal::local_today();
        Self {
            st: with_date(&now, date_of(&now).unwrap_or_default()),
            valid: true,
            range: [None, None],
            format: None,
            mc_colours: monthcal::default_colours(),
            mc_font: 0,
            mc_style: 0,
            month_cal: 0,
            selected: None,
            typed: None,
            show_none: false,
            focused: false,
            user_edit: 0,
            up_down: 0,
            unicode: None,
        }
    }
}

impl DatePicker {
    /// Whether a date and time is within DTM_SETRANGE's limits.
    pub fn in_range(&self, st: &St) -> bool {
        self.range[0].is_none_or(|min| monthcal::compare(st, &min).is_ge()) && self.range[1].is_none_or(|max| monthcal::compare(st, &max).is_le())
    }

    /// The date and time kept within the limits.
    fn clamp(&self, st: St) -> St {
        match self.range {
            [Some(min), _] if monthcal::compare(&st, &min).is_lt() => min,
            [_, Some(max)] if monthcal::compare(&st, &max).is_gt() => max,
            _ => st,
        }
    }
}

pub fn with_picker<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut DatePicker) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().date_pickers.entry(hwnd).or_default())
}

pub fn is_date_picker(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.ext.find::<crate::win32::comctl32::Controls>().is_some_and(|c| c.date_pickers.contains_key(&hwnd))
}

fn style_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.style)
}

fn client_size(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    ctx.shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|window| {
            let (l, t, r, b) = user::nc_insets(window);
            (window.width - l - r, window.height - t - b)
        })
        .unwrap_or((0, 0))
}

fn invalidate(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

/// The picture a style shows: the locale's short date (with the century
/// for DTS_SHORTDATECENTURYFORMAT), long date or time.
pub fn style_format(ctx: &ApiContext, style: u32) -> String {
    if style & DTS_SHORTDATECENTURYFORMAT == DTS_SHORTDATECENTURYFORMAT {
        let short = monthcal::locale(ctx, 0x1F);
        if short.contains("yyyy") {
            short
        } else {
            short.replace("yy", "yyyy")
        }
    } else if style & DTS_LONGDATEFORMAT != 0 {
        monthcal::locale(ctx, 0x20)
    } else if style & 0x8 != 0 {
        monthcal::locale(ctx, 0x1003)
    } else {
        monthcal::locale(ctx, 0x1F)
    }
}

/// The picker's fields.
pub fn fields_of(ctx: &ApiContext, hwnd: u32) -> Vec<Field> {
    let format = with_picker(ctx, hwnd, |p| p.format.clone()).unwrap_or_else(|| style_format(ctx, style_of(ctx, hwnd)));
    parse_format(&format)
}

/// Send the parent WM_NOTIFY with a block of `size` bytes `fill` fills
/// after the NMHDR (and `extra` bytes after it, at the address it gets);
/// `read` reads the block back before it is freed.
fn send_notify<R>(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, size: u32, extra: &[u8], fill: impl FnOnce(&mut dyn GuestMemory, u32, u32), read: impl FnOnce(&mut dyn GuestMemory, u32, u32) -> R) -> Option<R> {
    let (parent, id) = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.parent, w.id))?;
    if parent == 0 || ctx.shared.borrow().gui.window(parent).is_none() {
        return None;
    }
    let block = user::scratch(ctx, size + extra.len() as u32);
    if block == 0 {
        return None;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let _ = memory.write_bytes(block + size, extra);
    let view = View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, code].into_iter().enumerate() {
        view.set(memory, field, value);
    }
    fill(memory, block, block + size);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    let out = read(memory, block, result);
    user::free_scratch(ctx, block);
    Some(out)
}

fn notify_plain(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32) {
    let size = crate::win32::x64::NMHDR.size(memory.ptr_size() == 8);
    send_notify(ctx, memory, hwnd, code, size, &[], |_, _, _| {}, |_, _, _| ());
}

/// Whether the parent reads notifications' text in Unicode.
fn wide(ctx: &ApiContext, hwnd: u32) -> bool {
    if let Some(set) = with_picker(ctx, hwnd, |p| p.unicode) {
        return set;
    }
    let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
    crate::win32::controls::notifies_wide(ctx, parent)
}

/// A string of an A or W message: UTF-16, or the code page's.
/// A text at its whole address: a 64-bit program's may be above 4 GiB
/// (#2028).
fn read_string(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> String {
    if va == 0 {
        String::new()
    } else if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, va))
    } else {
        crate::win32::unicode::ansi_to_string(&crate::win32::read_cstr_at(memory, va))
    }
}

fn encode(text: &str, wide: bool) -> Vec<u8> {
    if wide {
        text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect()
    } else {
        let mut bytes = crate::win32::unicode::string_to_cp(text);
        bytes.push(0);
        bytes
    }
}

/// DTN_DATETIMECHANGE: the date (GDT_VALID) or none (GDT_NONE).
fn notify_change(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let (st, valid) = with_picker(ctx, hwnd, |p| (p.st, p.valid));
    let size = NMDATETIMECHANGE.size(memory.ptr_size() == 8);
    send_notify(
        ctx,
        memory,
        hwnd,
        DTN_DATETIMECHANGE,
        size,
        &[],
        |memory, block, _| {
            let view = View::new(memory, &NMDATETIMECHANGE, block);
            view.set(memory, 4, if valid { GDT_VALID } else { GDT_NONE });
            if valid {
                write_st(memory, view.at(5), &st);
            }
        },
        |_, _, _| (),
    );
}

/// A callback field's text (DTN_FORMAT) and the width it asks for
/// (DTN_FORMATQUERY).
fn callback_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, letters: &str, st: &St) -> (String, i32) {
    let wide = wide(ctx, hwnd);
    let x64 = memory.ptr_size() == 8;
    let format = encode(letters, wide);
    let size = NMDATETIMEFORMATQUERY.size(x64);
    let width = send_notify(
        ctx,
        memory,
        hwnd,
        if wide { DTN_FORMATQUERYW } else { DTN_FORMATQUERYA },
        size,
        &format,
        |memory, block, extra| View::new(memory, &NMDATETIMEFORMATQUERY, block).set(memory, 4, extra),
        |memory, block, _| {
            let view = View::new(memory, &NMDATETIMEFORMATQUERY, block);
            memory.read_u32(view.at(5)).unwrap_or(0) as i32
        },
    )
    .unwrap_or(0);
    let size = NMDATETIMEFORMAT.size(x64);
    let text = send_notify(
        ctx,
        memory,
        hwnd,
        if wide { DTN_FORMATW } else { DTN_FORMATA },
        size,
        &format,
        |memory, block, extra| {
            let view = View::new(memory, &NMDATETIMEFORMAT, block);
            view.set(memory, 4, extra);
            write_st(memory, view.at(5), st);
            view.set(memory, 6, view.at(7));
        },
        |memory, block, _| {
            // (pszDisplay whole: the parent may point it at its own text
            // above 4 GiB, #2028.)
            let view = View::new(memory, &NMDATETIMEFORMAT, block);
            let at = view.get(memory, 6);
            if at == 0 {
                String::new()
            } else {
                read_string(memory, at, wide)
            }
        },
    )
    .unwrap_or_default();
    (text, width)
}

/// Where the parts of a picker are: the check box, the button (or the
/// up-down's halves), each field's text and its span.
pub struct Parts {
    pub check: Option<Rect>,
    pub button: Option<Rect>,
    pub up: Option<Rect>,
    pub down: Option<Rect>,
    pub fields: Vec<Field>,
    pub texts: Vec<String>,
    pub spans: Vec<(i32, i32)>,
    pub text_rect: Rect,
}

impl Parts {
    /// The field at x: a literal's is the editable one before it (else
    /// the next); before the first the first, past the last the last.
    pub fn field_at(&self, x: i32) -> Option<usize> {
        let editable: Vec<usize> = (0..self.fields.len()).filter(|&i| self.fields[i].editable()).collect();
        let first = *editable.first()?;
        let at = self.spans.iter().position(|&(a, b)| (a..b).contains(&x));
        Some(match at {
            Some(i) if self.fields[i].editable() => i,
            Some(i) => editable.iter().rev().find(|&&e| e < i).or_else(|| editable.iter().find(|&&e| e > i)).copied().unwrap_or(first),
            None if self.spans.first().is_some_and(|s| x < s.0) => first,
            None => *editable.last().unwrap(),
        })
    }
}

/// The picker's parts in its font and size.
pub fn parts(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> Parts {
    let style = style_of(ctx, hwnd);
    let (width, height) = client_size(ctx, hwnd);
    let font = ListFont::of(ctx, hwnd);
    let (st, show_none, up_down) = with_picker(ctx, hwnd, |p| (p.st, p.show_none, p.up_down));
    let fields = fields_of(ctx, hwnd);
    let mut left = 2;
    let check = show_none.then(|| {
        let r = Rect::sized(left + 1, (height - CHECK) / 2, CHECK, CHECK);
        left += CHECK + 5;
        r
    });
    let (button, up, down) = if up_down != 0 && ctx.shared.borrow().gui.window(up_down).is_some() {
        // The up-down control's own.
        (None, None, None)
    } else if style & DTS_UPDOWN != 0 {
        let half = height / 2;
        (None, Some(Rect::new(width - BUTTON, 0, width, half)), Some(Rect::new(width - BUTTON, half, width, height)))
    } else {
        (Some(Rect::new(width - BUTTON, 0, width, height)), None, None)
    };
    let mut texts = Vec::new();
    let mut spans = Vec::new();
    let mut x = left;
    for field in &fields {
        let (text, asked) = if field.kind == Kind::Callback { callback_text(ctx, memory, hwnd, &field.text, &st) } else { (format_field(ctx, field, &st), 0) };
        let w = font.width(&units(&text)).max(asked);
        spans.push((x, x + w));
        x += w;
        texts.push(text);
    }
    // DTS_RIGHTALIGN puts the calendar, not the text, at the right.
    let right = width - BUTTON - 2;
    Parts { check, button, up, down, fields, texts, spans, text_rect: Rect::new(left, 0, right.max(left), height) }
}

/// The picker's text as WM_GETTEXT reads it.
pub fn refresh(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let text: String = parts(ctx, memory, hwnd).texts.concat();
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        window.title = text;
    }
    invalidate(ctx, hwnd);
}

/// Take a new date and time: kept within the limits, the day of the
/// week counted, the calendar shown it; the parent told if it changed.
fn change(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, st: St) {
    let Some(date) = date_of(&st) else { return };
    let changed = with_picker(ctx, hwnd, |p| {
        let st = p.clamp(with_date(&st, date));
        let st = with_date(&st, date_of(&st).unwrap_or(date));
        let changed = st != p.st || !p.valid;
        p.st = st;
        p.valid = true;
        changed
    });
    if !changed {
        return;
    }
    let (mc, st) = with_picker(ctx, hwnd, |p| (p.month_cal, p.st));
    if mc != 0 {
        monthcal::with_cal(ctx, mc, |c| c.sel = (st, st));
        invalidate(ctx, mc);
    }
    refresh(ctx, memory, hwnd);
    notify_change(ctx, memory, hwnd);
}

/// The lowest and highest value of a field (a day's for the month).
fn field_bounds(field: &Field, st: &St) -> (u32, u32) {
    match field.kind {
        Kind::Day | Kind::Weekday => (1, crate::win32::clock::days_in_month(i64::from(st[0]), i64::from(st[1])) as u32),
        Kind::Month => (1, 12),
        Kind::Year => (1601, 9999),
        Kind::Hour12 => (1, 12),
        Kind::Hour24 => (0, 23),
        Kind::Minute | Kind::Second => (0, 59),
        Kind::AmPm => (0, 1),
        _ => (0, 0),
    }
}

/// A date and time with a field set to `value` (a day past the month's
/// end made its last), if it is one there is.
fn set_field(field: &Field, st: &St, value: u32) -> Option<St> {
    let mut out = *st;
    let v = value as u16;
    match field.kind {
        Kind::Day | Kind::Weekday => out[3] = v,
        Kind::Month => out[1] = v,
        Kind::Year => out[0] = v,
        Kind::Hour12 => out[4] = (v % 12) + if st[4] >= 12 { 12 } else { 0 },
        Kind::Hour24 => out[4] = v,
        Kind::Minute => out[5] = v,
        Kind::Second => out[6] = v,
        Kind::AmPm => out[4] = st[4] % 12 + if value == 1 { 12 } else { 0 },
        _ => return None,
    }
    if matches!(field.kind, Kind::Month | Kind::Year) {
        let last = crate::win32::clock::days_in_month(i64::from(out[0]), i64::from(out[1])) as u16;
        out[3] = out[3].min(last);
    }
    let date = date_of(&out)?;
    monthcal::valid_time(&out).then(|| with_date(&out, date))
}

/// A field's value now.
fn field_value(field: &Field, st: &St) -> u32 {
    u32::from(match field.kind {
        Kind::Day | Kind::Weekday => st[3],
        Kind::Month => st[1],
        Kind::Year => st[0],
        Kind::Hour12 => {
            if st[4] % 12 == 0 {
                12
            } else {
                st[4] % 12
            }
        }
        Kind::Hour24 => st[4],
        Kind::Minute => st[5],
        Kind::Second => st[6],
        Kind::AmPm => u16::from(st[4] >= 12),
        _ => 0,
    })
}

/// Up or Down on a field: one more or less, round from the highest to
/// the lowest (a year, a day's name: on, not round).
pub fn step(field: &Field, st: &St, delta: i32) -> Option<St> {
    match field.kind {
        Kind::Weekday => {
            let date = date_of(st)?.add_days(i64::from(delta));
            return Some(with_date(st, date));
        }
        Kind::Year => {
            let year = (field_value(field, st) as i32 + delta).clamp(1601, 9999);
            return set_field(field, st, year as u32);
        }
        _ => {}
    }
    let (lo, hi) = field_bounds(field, st);
    if hi < lo {
        return None;
    }
    let span = (hi - lo + 1) as i32;
    let value = (field_value(field, st) as i32 - lo as i32 + delta).rem_euclid(span) + lo as i32;
    set_field(field, st, value as u32)
}

/// The editable fields after (or before) `from`, round.
fn next_field(fields: &[Field], from: Option<usize>, forward: bool) -> Option<usize> {
    let editable: Vec<usize> = (0..fields.len()).filter(|&i| fields[i].editable()).collect();
    if editable.is_empty() {
        return None;
    }
    let Some(from) = from else { return Some(editable[0]) };
    let at = editable.iter().position(|&i| i == from).unwrap_or(0);
    let n = editable.len();
    Some(editable[if forward { (at + 1) % n } else { (at + n - 1) % n }])
}

/// Digits typed into a field so far taken as they stand: a year of two
/// (or one) the 1930-2029 window makes whole (Windows' two-digit year).
fn commit_typing(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some((value, count)) = with_picker(ctx, hwnd, |p| p.typed.take()) else { return };
    let Some(index) = with_picker(ctx, hwnd, |p| p.selected) else { return };
    let fields = fields_of(ctx, hwnd);
    let Some(field) = fields.get(index) else { return };
    if field.kind != Kind::Year {
        return;
    }
    let st = with_picker(ctx, hwnd, |p| p.st);
    let year = match (field.len, count) {
        (1 | 2, _) => u32::from(st[0]) / 100 * 100 + value % 100,
        (_, 1 | 2) => {
            if value < 30 {
                2000 + value
            } else {
                1900 + value
            }
        }
        _ => value,
    };
    if let Some(new) = (1601..=9999).contains(&year).then(|| set_field(field, &st, year)).flatten() {
        change(ctx, memory, hwnd, new);
    }
}

/// A digit typed into the picked field: the field takes the digits
/// typed so far as soon as they make a value; when no more digits can
/// follow (two, a year's four, or a first one ten times which is past
/// the highest) the next field is picked.
pub fn type_digit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, digit: u32) {
    let Some(index) = with_picker(ctx, hwnd, |p| p.selected) else { return };
    let fields = fields_of(ctx, hwnd);
    let Some(field) = fields.get(index).filter(|f| f.numeric()).cloned() else { return };
    let st = with_picker(ctx, hwnd, |p| p.st);
    let (value, count) = with_picker(ctx, hwnd, |p| p.typed).map_or((digit, 1), |(v, c)| (v * 10 + digit, c + 1));
    let most = if field.kind == Kind::Year && field.len >= 3 { 4 } else { 2 };
    let (_, hi) = field_bounds(&field, &st);
    if field.kind == Kind::Year && field.len >= 3 {
        if count < most {
            with_picker(ctx, hwnd, |p| p.typed = Some((value, count)));
            return;
        }
        with_picker(ctx, hwnd, |p| p.typed = Some((value, count)));
        commit_typing(ctx, memory, hwnd);
    } else {
        // Two digits past the highest: the second starts again.
        let (value, count) = if count == 2 && value > hi { (digit, 1) } else { (value, count) };
        let year = field.kind == Kind::Year;
        let target = if year { u32::from(st[0]) / 100 * 100 + value } else { value };
        if let Some(new) = (value > 0 || matches!(field.kind, Kind::Hour24 | Kind::Minute | Kind::Second) || year).then(|| set_field(&field, &st, target)).flatten() {
            change(ctx, memory, hwnd, new);
        }
        let done = count >= most || value * 10 > hi;
        with_picker(ctx, hwnd, |p| p.typed = (!done).then_some((value, count)));
        if !done {
            return;
        }
    }
    // On to the next field (not round past the last).
    let next = next_field(&fields, Some(index), true).filter(|&n| n > index);
    if let Some(next) = next {
        with_picker(ctx, hwnd, |p| {
            p.selected = Some(next);
            p.typed = None;
        });
        invalidate(ctx, hwnd);
    }
}

/// Pick a field (the digits typed into the last one taken).
fn select_field(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: Option<usize>) {
    commit_typing(ctx, memory, hwnd);
    with_picker(ctx, hwnd, |p| p.selected = index);
    invalidate(ctx, hwnd);
}

/// Up or Down (or the up-down's arrows, + and -) on the picked field;
/// a callback's field asks the parent (DTN_WMKEYDOWN).
fn step_selected(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, delta: i32, key: u32) {
    commit_typing(ctx, memory, hwnd);
    let fields = fields_of(ctx, hwnd);
    let index = match with_picker(ctx, hwnd, |p| p.selected) {
        Some(i) => i,
        None => {
            let Some(first) = next_field(&fields, None, true) else { return };
            with_picker(ctx, hwnd, |p| p.selected = Some(first));
            first
        }
    };
    let Some(field) = fields.get(index) else { return };
    let st = with_picker(ctx, hwnd, |p| p.st);
    if field.kind == Kind::Callback {
        if let Some(new) = key_to_parent(ctx, memory, hwnd, key, &field.text, &st) {
            change(ctx, memory, hwnd, new);
        }
        return;
    }
    if let Some(new) = step(field, &st, delta) {
        change(ctx, memory, hwnd, new);
    }
    invalidate(ctx, hwnd);
}

/// DTN_WMKEYDOWN: a key on a callback's field; the date the parent
/// leaves.
fn key_to_parent(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, key: u32, letters: &str, st: &St) -> Option<St> {
    let wide = wide(ctx, hwnd);
    let size = NMDATETIMEWMKEYDOWN.size(memory.ptr_size() == 8);
    let format = encode(letters, wide);
    let st = *st;
    send_notify(
        ctx,
        memory,
        hwnd,
        if wide { DTN_WMKEYDOWNW } else { DTN_WMKEYDOWNA },
        size,
        &format,
        |memory, block, extra| {
            let view = View::new(memory, &NMDATETIMEWMKEYDOWN, block);
            view.set(memory, 4, key);
            view.set(memory, 5, extra);
            write_st(memory, view.at(6), &st);
        },
        |memory, block, _| {
            let at = View::new(memory, &NMDATETIMEWMKEYDOWN, block).at(6);
            read_st(memory, at)
        },
    )
    .flatten()
    .filter(|new| date_of(new).is_some() && monthcal::valid_time(new))
}

/// Show the drop-down calendar (not with DTS_UPDOWN): a popup month
/// calendar under the picker (at its right with DTS_RIGHTALIGN), as big
/// as one month needs, in DTM_SETMCFONT's font and colours, showing the
/// date (today when there is none); it has the mouse (a click outside
/// closes it); the parent told (DTN_DROPDOWN).
pub fn drop_down(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let style = style_of(ctx, hwnd);
    if style & DTS_UPDOWN != 0 || with_picker(ctx, hwnd, |p| p.month_cal) != 0 {
        return 0;
    }
    commit_typing(ctx, memory, hwnd);
    let picker = with_picker(ctx, hwnd, |p| p.clone());
    // WS_POPUP | WS_BORDER.
    let params = user::CreateParams { class: "SysMonthCal32".into(), style: 0x8000_0000 | 0x0080_0000 | picker.mc_style, parent: hwnd, width: 1, height: 1, ..Default::default() };
    let mc = user::create_window(ctx, memory, params);
    if mc == 0 {
        return 0;
    }
    let font = if picker.mc_font != 0 { picker.mc_font } else { ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font) };
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(mc) {
        window.font = font;
    }
    let shown = if picker.valid { picker.st } else { monthcal::local_today() };
    monthcal::with_cal(ctx, mc, |c| {
        c.notify = hwnd;
        c.drop_down = true;
        c.colours = picker.mc_colours;
        c.range = picker.range;
        let date = date_of(&shown).unwrap_or_default();
        c.sel = (with_date(&shown, date), with_date(&shown, date));
        c.first = (date.year, date.month);
    });
    let (w, h) = monthcal::geometry(ctx, mc, None).min_size(true);
    // Just under the picker's client area, 2 in from its left; with
    // DTS_RIGHTALIGN its right edge 18 short of the client area's right.
    // A mirrored (WS_EX_LAYOUTRTL) picker's sides are the other way
    // round, on the screen too: the calendar itself is not mirrored.
    //
    // Windows Server 2022 and 2025, comctl32 version 5
    // (`scripts/windows-oracle/tabs917.c`, run 50482346371, kept as
    // `testdata/tabs917-windows.txt`): a calendar 178 wide of a picker
    // 150 x 24 (client 146 x 20) is "at 4..182, 23..178 of the date
    // picker's 0..150, 0..24 on the screen", with DTS_RIGHTALIGN at
    // -48..130 (52..230 of one 250 wide); in a WS_EX_LAYOUTRTL window
    // at 20..198, with DTS_RIGHTALIGN at -32..146 (68..246); with
    // WS_BORDER too (client 144 x 18) at 5..183, 22..177.
    let (sx, sy, (cl, ct), (cw, ch), mirrored, screen) = {
        let shared = ctx.shared.borrow();
        let (sx, sy) = user::window_screen_origin(&shared.gui, hwnd);
        let window = shared.gui.window(hwnd);
        let (cl, ct, _, _) = window.map_or((0, 0, 0, 0), user::nc_insets);
        (sx, sy, (cl, ct), window.map_or((0, 0), user::client_size), window.is_some_and(user::rtl::mirrored), shared.gui.screen)
    };
    let place = drop_place((cw, ch), w, style & DTS_RIGHTALIGN != 0, mirrored);
    let (x, below) = (sx + cl + place.0, sy + ct + place.1);
    // Above the picker when it would leave the screen below.
    let y = if below + h > screen.1 && sy - h >= 0 { sy - h } else { below };
    let x = x.clamp(0, (screen.0 - w).max(0));
    // SWP_NOZORDER | SWP_NOACTIVATE, then SW_SHOWNA.
    user::set_window_pos(ctx, memory, mc, 0, x, y, w, h, 0x14);
    with_picker(ctx, hwnd, |p| p.month_cal = mc);
    user::show_window(ctx, memory, mc, 8);
    ctx.shared.borrow_mut().gui.capture = mc;
    invalidate(ctx, hwnd);
    notify_plain(ctx, memory, hwnd, DTN_DROPDOWN);
    mc
}

/// Where the drop-down calendar's top left corner is from that of the
/// picker's client area on the screen, for a client area `client` big
/// and a calendar `calendar` wide (see `drop_down`).
fn drop_place(client: (i32, i32), calendar: i32, right_align: bool, mirrored: bool) -> (i32, i32) {
    // In the picker's own (for a mirrored one, right to left) units.
    let logical = if right_align != mirrored { client.0 - calendar - 18 } else { 2 };
    (if mirrored { client.0 - (logical + calendar) } else { logical }, client.1 + 1)
}

/// Close the drop-down calendar: gone, the parent told (DTN_CLOSEUP).
pub fn close_drop_down(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if !is_date_picker(ctx, hwnd) {
        return;
    }
    let mc = with_picker(ctx, hwnd, |p| core::mem::take(&mut p.month_cal));
    if mc == 0 {
        return;
    }
    if ctx.shared.borrow().gui.capture == mc {
        ctx.shared.borrow_mut().gui.capture = 0;
    }
    if ctx.shared.borrow().gui.window(mc).is_some() {
        user::destroy_window(ctx, memory, mc);
    }
    invalidate(ctx, hwnd);
    notify_plain(ctx, memory, hwnd, DTN_CLOSEUP);
}

/// DTS_UPDOWN's up-down control (#635): a child at the right, as high
/// as the picker, its range all a step can go (its value never moves:
/// each UDN_DELTAPOS steps the picked field and is refused).
fn create_up_down(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if with_picker(ctx, hwnd, |p| p.up_down) != 0 {
        return;
    }
    let (width, height) = client_size(ctx, hwnd);
    let params = user::CreateParams { class: "msctls_updown32".into(), style: 0x5000_0000, parent: hwnd, x: width - BUTTON, width: BUTTON, height, ..Default::default() };
    let ud = user::create_window(ctx, memory, params);
    if ud == 0 {
        return;
    }
    user::send(ctx, memory, ud, crate::win32::updown::UDM_SETRANGE32, crate::win32::updown::UD_MINVAL as u32, crate::win32::updown::UD_MAXVAL as u32);
    with_picker(ctx, hwnd, |p| p.up_down = ud);
    place_up_down(ctx, memory, hwnd);
}

/// The up-down at the picker's right, as high as it.
fn place_up_down(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ud = with_picker(ctx, hwnd, |p| p.up_down);
    if ud == 0 || ctx.shared.borrow().gui.window(ud).is_none() {
        return;
    }
    let (width, height) = client_size(ctx, hwnd);
    // SWP_NOZORDER | SWP_NOACTIVATE.
    user::set_window_pos(ctx, memory, ud, 0, width - BUTTON, 0, BUTTON, height, 0x14);
}

/// The check box clicked (or Space): the date there or not; the parent
/// told.
fn toggle_check(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if !with_picker(ctx, hwnd, |p| p.show_none) {
        return;
    }
    commit_typing(ctx, memory, hwnd);
    with_picker(ctx, hwnd, |p| p.valid = !p.valid);
    refresh(ctx, memory, hwnd);
    notify_change(ctx, memory, hwnd);
}

/// F2 with DTS_APPCANPARSE: an edit over the fields with their text,
/// all of it selected; Enter gives what was typed to the parent
/// (DTN_USERSTRING), Escape drops it.
fn begin_user_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if with_picker(ctx, hwnd, |p| p.user_edit) != 0 {
        return;
    }
    let parts = parts(ctx, memory, hwnd);
    let r = parts.text_rect;
    // (Its text whole, #717.)
    let typed = units(&parts.texts.concat());
    let params = user::CreateParams { class: "Edit".into(), title: crate::win32::unicode::wide_to_ansi(&typed), title_wide: Some(typed), style: 0x5000_0080, x: r.left, y: 1, width: r.width().max(1), height: (r.height() - 2).max(1), parent: hwnd, ..Default::default() };
    let edit = user::create_window(ctx, memory, params);
    if edit == 0 {
        return;
    }
    let proc_va = ctx.builtin_proc("OTW_LabelEditProc");
    let font = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(edit) {
        if proc_va != 0 {
            window.wndproc = proc_va;
        }
        window.font = font;
    }
    with_picker(ctx, hwnd, |p| p.user_edit = edit);
    user::set_focus(ctx, memory, edit);
    user::send(ctx, memory, edit, 0x00B1, 0, u32::MAX);
}

/// End F2's edit: with `save`, its text to the parent (DTN_USERSTRING),
/// the date it leaves taken (GDT_NONE: none, with DTS_SHOWNONE).
pub fn end_user_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, save: bool) {
    let edit = with_picker(ctx, hwnd, |p| core::mem::take(&mut p.user_edit));
    if edit == 0 {
        return;
    }
    let text = ctx.shared.borrow().gui.window(edit).map(|w| String::from_utf16_lossy(&crate::win32::controls::edit_units(w))).unwrap_or_default();
    if ctx.shared.borrow().gui.focus_hwnd == edit {
        user::set_focus(ctx, memory, hwnd);
    }
    user::destroy_window(ctx, memory, edit);
    if !save {
        invalidate(ctx, hwnd);
        return;
    }
    let wide = wide(ctx, hwnd);
    let (st, show_none) = with_picker(ctx, hwnd, |p| (p.st, p.show_none));
    let size = NMDATETIMESTRING.size(memory.ptr_size() == 8);
    let answer = send_notify(
        ctx,
        memory,
        hwnd,
        if wide { DTN_USERSTRINGW } else { DTN_USERSTRINGA },
        size,
        &encode(&text, wide),
        |memory, block, extra| {
            let view = View::new(memory, &NMDATETIMESTRING, block);
            view.set(memory, 4, extra);
            write_st(memory, view.at(5), &st);
            view.set(memory, 6, GDT_VALID);
        },
        |memory, block, _| {
            let view = View::new(memory, &NMDATETIMESTRING, block);
            (read_st(memory, view.at(5)), view.get32(memory, 6))
        },
    );
    match answer {
        Some((Some(new), GDT_VALID)) if date_of(&new).is_some() && monthcal::valid_time(&new) => change(ctx, memory, hwnd, new),
        Some((_, GDT_NONE)) if show_none && with_picker(ctx, hwnd, |p| p.valid) => {
            with_picker(ctx, hwnd, |p| p.valid = false);
            refresh(ctx, memory, hwnd);
            notify_change(ctx, memory, hwnd);
        }
        _ => invalidate(ctx, hwnd),
    }
}

/// DTM_SETSYSTEMTIME(GDT_VALID, st): a date and time that is not one
/// there is fails (the day of the week is not looked at, it is
/// counted); a year out of those there are, or a date past the limits,
/// is TRUE but not taken. GDT_NONE: no date, with DTS_SHOWNONE alone.
fn set_system_time(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, flag: u32, time: u64) -> u32 {
    match flag {
        GDT_VALID => {
            let Some(st) = (time != 0).then(|| read_st_at(memory, time)).flatten() else { return 0 };
            let leap = |y: u16| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
            let days = [31, if leap(st[0]) { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
            if !(1..=12).contains(&st[1]) || st[3] == 0 || st[3] > days[st[1] as usize - 1] || !monthcal::valid_time(&st) {
                return 0;
            }
            let Some(date) = date_of(&st) else { return 1 };
            let st = with_date(&st, date);
            if !with_picker(ctx, hwnd, |p| p.in_range(&st)) {
                return 1;
            }
            let mc = with_picker(ctx, hwnd, |p| {
                p.st = st;
                p.valid = true;
                p.typed = None;
                p.month_cal
            });
            if mc != 0 {
                monthcal::with_cal(ctx, mc, |c| c.sel = (st, st));
                invalidate(ctx, mc);
            }
            refresh(ctx, memory, hwnd);
            1
        }
        GDT_NONE if with_picker(ctx, hwnd, |p| p.show_none) => {
            with_picker(ctx, hwnd, |p| p.valid = false);
            refresh(ctx, memory, hwnd);
            1
        }
        _ => 0,
    }
}

/// DTM_SETRANGE(GDTR_MIN | GDTR_MAX, st[2]): the limits given (a date
/// that is not one fails); a minimum after the maximum swaps them; the
/// date kept within them.
fn set_range(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, flags: u32, limits: u64) -> u32 {
    if limits == 0 {
        return 0;
    }
    let read = |memory: &mut dyn GuestMemory, i: u64| (flags & (1 << i) != 0).then(|| read_st_at(memory, limits + 16 * i)).flatten();
    let (min, max) = (read(memory, 0), read(memory, 1));
    let valid = |st: &Option<St>| st.as_ref().is_none_or(|s| date_of(s).is_some() && monthcal::valid_time(s));
    if !valid(&min) || !valid(&max) {
        return 0;
    }
    let fix = |st: Option<St>| st.map(|s| with_date(&s, date_of(&s).unwrap()));
    let (mut min, mut max) = (fix(min), fix(max));
    if let (Some(a), Some(b)) = (min, max) {
        if monthcal::compare(&a, &b).is_gt() {
            (min, max) = (Some(b), Some(a));
        }
    }
    let mc = with_picker(ctx, hwnd, |p| {
        p.range = [min, max];
        p.st = p.clamp(p.st);
        p.month_cal
    });
    if mc != 0 {
        monthcal::with_cal(ctx, mc, |c| c.range = [min, max]);
        invalidate(ctx, mc);
    }
    refresh(ctx, memory, hwnd);
    1
}

fn point(lparam: u32) -> (i32, i32) {
    ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32)
}

/// CREATESTRUCT's style (its ninth field).
const CREATESTRUCT: Layout = Layout::new(&[F::P, F::P, F::P, F::P, F::D, F::D, F::D, F::D, F::D, F::P, F::P, F::D]);

/// The picker's procedure.
pub fn date_time_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    // A SYSTEMTIME, format, DATETIMEPICKERINFO or SIZE lParam whole, as
    // the program's SendMessage gives it: a 64-bit program's may be above
    // 4 GiB (#2028). OTW's own are below.
    let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
    match msg {
        // WM_CREATE: DTS_SHOWNONE kept as created; DTS_UPDOWN's up-down.
        0x0001 => {
            let style = if lparam != 0 { View::new(memory, &CREATESTRUCT, lparam).get32(memory, 8) } else { style_of(ctx, hwnd) };
            with_picker(ctx, hwnd, |p| p.show_none = style & DTS_SHOWNONE != 0);
            if style & DTS_UPDOWN != 0 {
                create_up_down(ctx, memory, hwnd);
            }
            refresh(ctx, memory, hwnd);
            0
        }
        DTM_GETSYSTEMTIME => {
            if at == 0 {
                return GDT_ERROR;
            }
            let (st, valid) = with_picker(ctx, hwnd, |p| (p.st, p.valid));
            if !valid {
                return GDT_NONE;
            }
            write_st_at(memory, at, &st);
            GDT_VALID
        }
        DTM_SETSYSTEMTIME => set_system_time(ctx, memory, hwnd, wparam, at),
        DTM_GETRANGE => {
            let range = with_picker(ctx, hwnd, |p| p.range);
            let mut flags = 0;
            for (i, limit) in range.iter().enumerate() {
                if at != 0 {
                    write_st_at(memory, at + 16 * i as u64, &limit.unwrap_or([0; 8]));
                }
                if limit.is_some() {
                    flags |= 1 << i;
                }
            }
            flags
        }
        DTM_SETRANGE => set_range(ctx, memory, hwnd, wparam, at),
        // DTM_SETFORMAT(0, picture): NULL the style's again.
        DTM_SETFORMATA | DTM_SETFORMATW => {
            // (An A picture through the code page.)
            let format = (at != 0).then(|| read_string(memory, at, msg == DTM_SETFORMATW));
            with_picker(ctx, hwnd, |p| {
                p.format = format;
                p.selected = None;
                p.typed = None;
            });
            refresh(ctx, memory, hwnd);
            1
        }
        DTM_SETMCCOLOR => {
            if wparam > 5 {
                return u32::MAX;
            }
            let (old, mc) = with_picker(ctx, hwnd, |p| (core::mem::replace(&mut p.mc_colours[wparam as usize], lparam), p.month_cal));
            if mc != 0 {
                user::send(ctx, memory, mc, monthcal::MCM_SETCOLOR, wparam, lparam);
            }
            old
        }
        DTM_GETMCCOLOR => {
            if wparam > 5 {
                return u32::MAX;
            }
            with_picker(ctx, hwnd, |p| p.mc_colours[wparam as usize])
        }
        DTM_GETMONTHCAL => with_picker(ctx, hwnd, |p| p.month_cal),
        DTM_SETMCFONT => {
            let mc = with_picker(ctx, hwnd, |p| {
                p.mc_font = wparam;
                p.month_cal
            });
            if mc != 0 {
                user::send(ctx, memory, mc, 0x0030, wparam, lparam);
            }
            0
        }
        DTM_GETMCFONT => with_picker(ctx, hwnd, |p| p.mc_font),
        DTM_SETMCSTYLE => with_picker(ctx, hwnd, |p| core::mem::replace(&mut p.mc_style, lparam)),
        DTM_GETMCSTYLE => with_picker(ctx, hwnd, |p| p.mc_style),
        DTM_CLOSEMONTHCAL => {
            close_drop_down(ctx, memory, hwnd);
            0
        }
        DTM_GETDATETIMEPICKERINFO => {
            if at == 0 {
                return 0;
            }
            let parts = parts(ctx, memory, hwnd);
            let (valid, show_none, mc, edit, ud) = with_picker(ctx, hwnd, |p| (p.valid, p.show_none, p.month_cal, p.user_edit, p.up_down));
            // The up-down's rectangle, in the picker's client.
            let ud_rect = ctx.shared.borrow().gui.window(ud).map(|w| Rect::sized(w.x, w.y, w.width, w.height));
            let view = View::new_at(memory, &DATETIMEPICKERINFO, at);
            let _ = crate::win32::gdi::write_rect_at(memory, view.at_whole(1), parts.check.unwrap_or_default());
            // STATE_SYSTEM_CHECKED, STATE_SYSTEM_INVISIBLE, ..._PRESSED.
            view.set(memory, 2, if !show_none { 0x8000 } else if valid { 0x10 } else { 0 });
            let button = parts.button.or_else(|| parts.up.zip(parts.down).map(|(u, d)| u.union(&d))).or(ud_rect).unwrap_or_default();
            let _ = crate::win32::gdi::write_rect_at(memory, view.at_whole(3), button);
            view.set(memory, 4, if mc != 0 { 0x8 } else { 0 });
            view.set(memory, 5, edit);
            view.set(memory, 6, if ud_rect.is_some() { ud } else { 0 });
            view.set(memory, 7, mc);
            0
        }
        // DTM_GETIDEALSIZE: as wide as its text, the check box and the
        // button, as high as its font and a margin.
        DTM_GETIDEALSIZE => {
            if at == 0 {
                return 0;
            }
            let parts = parts(ctx, memory, hwnd);
            let font = ListFont::of(ctx, hwnd);
            let end = parts.spans.last().map_or(parts.text_rect.left, |s| s.1);
            let (l, t, r, b) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0, 0, 0), user::nc_insets);
            let _ = memory.write_u32_at(at, (end + 4 + BUTTON + l + r) as u32);
            let _ = memory.write_u32_at(at + 4, (font.text_height() + 6 + t + b) as u32);
            1
        }
        0x2005 => {
            let old = date_time_proc(ctx, memory, hwnd, 0x2006, 0, 0);
            with_picker(ctx, hwnd, |p| p.unicode = Some(wparam != 0));
            old
        }
        0x2006 => with_picker(ctx, hwnd, |p| p.unicode).unwrap_or(true) as u32,
        0x1000..=0x10FF => 0,
        // WM_SETTEXT: CB_ERR, the text not changed (Wine's tests).
        0x000C => u32::MAX,
        // WM_NOTIFY from the up-down (#635): its arrow steps the picked
        // field (the picker taking the focus), the up-down's own value
        // not moved. From the drop-down: a day picked (MCN_SELECT) or
        // moved to (MCN_SELCHANGE) is the date, its time kept;
        // MCN_SELECT closes it.
        WM_NOTIFY => {
            let (mc, ud) = with_picker(ctx, hwnd, |p| (p.month_cal, p.up_down));
            if lparam == 0 {
                return 0;
            }
            let header = View::new(memory, &crate::win32::x64::NMHDR, lparam);
            let (from, code) = (header.get32(memory, 0), header.get32(memory, 2));
            if ud != 0 && from == ud && code == crate::win32::updown::UDN_DELTAPOS {
                let delta = View::new(memory, &crate::win32::updown::NMUPDOWN, lparam).get32(memory, 5) as i32;
                if delta != 0 && with_picker(ctx, hwnd, |p| p.valid) {
                    if ctx.shared.borrow().gui.focus_hwnd != hwnd {
                        user::set_focus(ctx, memory, hwnd);
                    }
                    if delta > 0 {
                        step_selected(ctx, memory, hwnd, 1, 0x26);
                    } else {
                        step_selected(ctx, memory, hwnd, -1, 0x28);
                    }
                }
                return 1;
            }
            if mc == 0 || from != mc {
                return 0;
            }
            if code == monthcal::MCN_SELCHANGE || code == monthcal::MCN_SELECT {
                let at = View::new(memory, &monthcal::NMSELCHANGE, lparam).at(4);
                let picked = read_st(memory, at);
                if let Some(date) = picked.as_ref().and_then(date_of) {
                    let st = with_picker(ctx, hwnd, |p| p.st);
                    change(ctx, memory, hwnd, with_date(&st, date));
                }
                if code == monthcal::MCN_SELECT {
                    close_drop_down(ctx, memory, hwnd);
                }
            }
            0
        }
        // WM_SETFONT.
        0x0030 => {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.font = wparam;
            }
            refresh(ctx, memory, hwnd);
            0
        }
        0x0031 => ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font),
        // WM_SIZE: the up-down follows; WM_ENABLE.
        0x0005 | 0x000A => {
            if msg == 0x0005 {
                place_up_down(ctx, memory, hwnd);
            }
            invalidate(ctx, hwnd);
            0
        }
        // WM_STYLECHANGING: DTS_SHOWNONE stays as created (Wine's
        // test_dts_shownone, #634).
        0x007C => {
            // (The STYLESTRUCT whole: OTW's, or a 64-bit program's above
            // 4 GiB, Round 20 of #2028.)
            if wparam as i32 == -16 && at != 0 {
                let (old, new) = (memory.read_u32_at(at).unwrap_or(0), memory.read_u32_at(at + 4).unwrap_or(0));
                let _ = memory.write_u32_at(at + 4, (new & !DTS_SHOWNONE) | (old & DTS_SHOWNONE));
            }
            0
        }
        // WM_STYLECHANGED: another format (DTS_LONGDATEFORMAT,
        // DTS_TIMEFORMAT); DTS_UPDOWN gained makes the up-down (the
        // calendar closed), lost destroys it.
        0x007D => {
            // (Whole, Round 20 of #2028.)
            if wparam as i32 == -16 && at != 0 {
                let (old, new) = (memory.read_u32_at(at).unwrap_or(0), memory.read_u32_at(at + 4).unwrap_or(0));
                if new & DTS_UPDOWN != 0 && old & DTS_UPDOWN == 0 {
                    close_drop_down(ctx, memory, hwnd);
                    create_up_down(ctx, memory, hwnd);
                } else if new & DTS_UPDOWN == 0 && old & DTS_UPDOWN != 0 {
                    let ud = with_picker(ctx, hwnd, |p| core::mem::take(&mut p.up_down));
                    if ud != 0 && ctx.shared.borrow().gui.window(ud).is_some() {
                        user::destroy_window(ctx, memory, ud);
                    }
                }
            }
            refresh(ctx, memory, hwnd);
            0
        }
        // WM_GETDLGCODE: DLGC_WANTARROWS | DLGC_WANTCHARS.
        0x0087 => 0x1 | 0x80,
        // WM_SETFOCUS: a field picked (the first, if none was); the
        // parent told (NM_SETFOCUS).
        0x0007 => {
            let fields = fields_of(ctx, hwnd);
            with_picker(ctx, hwnd, |p| {
                p.focused = true;
                if p.selected.is_none_or(|i| i >= fields.len()) {
                    p.selected = next_field(&fields, None, true);
                }
            });
            invalidate(ctx, hwnd);
            notify_plain(ctx, memory, hwnd, NM_SETFOCUS);
            0
        }
        // WM_KILLFOCUS: what was typed taken, the calendar closed; the
        // parent told (NM_KILLFOCUS). F2's edit taking it is not leaving.
        0x0008 => {
            if wparam != 0 && wparam == with_picker(ctx, hwnd, |p| p.user_edit) {
                return 0;
            }
            commit_typing(ctx, memory, hwnd);
            close_drop_down(ctx, memory, hwnd);
            with_picker(ctx, hwnd, |p| p.focused = false);
            invalidate(ctx, hwnd);
            notify_plain(ctx, memory, hwnd, NM_KILLFOCUS);
            0
        }
        // WM_LBUTTONDOWN: the check box, the button (the calendar, or
        // closes it), the up-down's arrows, or a field picked.
        0x0201 | 0x0203 => {
            if ctx.shared.borrow().gui.focus_hwnd != hwnd {
                user::set_focus(ctx, memory, hwnd);
            }
            let (x, y) = point(lparam);
            let parts = parts(ctx, memory, hwnd);
            if parts.check.is_some_and(|r| r.inflate(2, 2).contains(x, y)) {
                toggle_check(ctx, memory, hwnd);
            } else if parts.button.is_some_and(|r| r.contains(x, y)) {
                if with_picker(ctx, hwnd, |p| p.month_cal) != 0 {
                    close_drop_down(ctx, memory, hwnd);
                } else {
                    drop_down(ctx, memory, hwnd);
                }
            } else if parts.up.is_some_and(|r| r.contains(x, y)) {
                if with_picker(ctx, hwnd, |p| p.valid) {
                    step_selected(ctx, memory, hwnd, 1, 0x26);
                }
            } else if parts.down.is_some_and(|r| r.contains(x, y)) {
                if with_picker(ctx, hwnd, |p| p.valid) {
                    step_selected(ctx, memory, hwnd, -1, 0x28);
                }
            } else if let Some(index) = parts.field_at(x) {
                select_field(ctx, memory, hwnd, Some(index));
            }
            0
        }
        // WM_KEYDOWN, WM_SYSKEYDOWN (Alt+Down drops the calendar down).
        0x0100 | 0x0104 => {
            key_down(ctx, memory, hwnd, wparam, msg == 0x0104);
            if msg == 0x0104 && wparam != 0x28 && wparam != 0x26 {
                return user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            }
            0
        }
        // WM_CHAR: digits into the picked field; A or P for AM or PM.
        0x0102 => {
            if !with_picker(ctx, hwnd, |p| p.valid) || with_picker(ctx, hwnd, |p| p.month_cal) != 0 {
                return 0;
            }
            let ch = char::from_u32(wparam).unwrap_or('\0');
            if let Some(digit) = ch.to_digit(10) {
                type_digit(ctx, memory, hwnd, digit);
            } else if matches!(ch.to_ascii_uppercase(), 'A' | 'P') {
                let fields = fields_of(ctx, hwnd);
                let index = with_picker(ctx, hwnd, |p| p.selected);
                if let Some(field) = index.and_then(|i| fields.get(i)).filter(|f| f.kind == Kind::AmPm) {
                    let st = with_picker(ctx, hwnd, |p| p.st);
                    if let Some(new) = set_field(field, &st, u32::from(ch.to_ascii_uppercase() == 'P')) {
                        change(ctx, memory, hwnd, new);
                    }
                }
            }
            0
        }
        0x000F => {
            paint(ctx, memory, hwnd);
            0
        }
        0x0014 => 1,
        0x0002 => {
            close_drop_down(ctx, memory, hwnd);
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().date_pickers.remove(&hwnd);
            0
        }
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// The keys: Left and Right pick the field before and after (round),
/// Up and Down (+ and -) step it, Home and End make it its lowest and
/// highest; F4 or Alt+Down drop the calendar down; Space checks the
/// box; F2 lets the user type a date (DTS_APPCANPARSE); Enter and Escape
/// end a header's filter. While the calendar is down its keys are its.
fn key_down(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, key: u32, alt: bool) {
    let mc = with_picker(ctx, hwnd, |p| p.month_cal);
    if mc != 0 {
        match key {
            0x73 => close_drop_down(ctx, memory, hwnd),
            0x26 | 0x28 if alt => close_drop_down(ctx, memory, hwnd),
            _ => {
                user::send(ctx, memory, mc, 0x0100, key, 0);
            }
        }
        return;
    }
    let style = style_of(ctx, hwnd);
    if (key == 0x73 && !alt) || (key == 0x28 && alt) {
        drop_down(ctx, memory, hwnd);
        return;
    }
    if alt {
        return;
    }
    let valid = with_picker(ctx, hwnd, |p| p.valid);
    match key {
        VK_RETURN | VK_ESCAPE => {
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            if crate::win32::header::is_header(ctx, parent) {
                crate::win32::header::end_filter_edit(ctx, memory, parent, key == VK_RETURN);
            }
        }
        // Space: the check box.
        0x20 => toggle_check(ctx, memory, hwnd),
        0x71 if style & DTS_APPCANPARSE != 0 => begin_user_string(ctx, memory, hwnd),
        0x25 | 0x27 => {
            let fields = fields_of(ctx, hwnd);
            let from = with_picker(ctx, hwnd, |p| p.selected);
            select_field(ctx, memory, hwnd, next_field(&fields, from, key == 0x27));
        }
        0x26 | 0x6B if valid => step_selected(ctx, memory, hwnd, 1, key),
        0x28 | 0x6D if valid => step_selected(ctx, memory, hwnd, -1, key),
        0x24 | 0x23 if valid => {
            commit_typing(ctx, memory, hwnd);
            let fields = fields_of(ctx, hwnd);
            let Some(field) = with_picker(ctx, hwnd, |p| p.selected).and_then(|i| fields.get(i).cloned()) else { return };
            let st = with_picker(ctx, hwnd, |p| p.st);
            if field.kind == Kind::Callback {
                if let Some(new) = key_to_parent(ctx, memory, hwnd, key, &field.text, &st) {
                    change(ctx, memory, hwnd, new);
                }
                return;
            }
            let (lo, hi) = field_bounds(&field, &st);
            if let Some(new) = set_field(&field, &st, if key == 0x24 { lo } else { hi }) {
                change(ctx, memory, hwnd, new);
            }
        }
        // Other keys on a callback's field: the parent's.
        _ if valid => {
            let fields = fields_of(ctx, hwnd);
            let Some(field) = with_picker(ctx, hwnd, |p| p.selected).and_then(|i| fields.get(i).cloned()) else { return };
            if field.kind == Kind::Callback && !(0x30..=0x39).contains(&key) {
                let st = with_picker(ctx, hwnd, |p| p.st);
                if let Some(new) = key_to_parent(ctx, memory, hwnd, key, &field.text, &st) {
                    change(ctx, memory, hwnd, new);
                }
            }
        }
        _ => {}
    }
}

/// Paint the picker: the check box, the fields (the picked one in the
/// selection's colours while it has the focus; grey without a date or
/// when disabled), the button with its arrow (pressed while the
/// calendar is down) or the up-down's two.
fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let (width, height) = client_size(ctx, hwnd);
    let parts = parts(ctx, memory, hwnd);
    let font = ListFont::of(ctx, hwnd);
    let picker = with_picker(ctx, hwnd, |p| p.clone());
    let disabled = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.disabled);
    let grey = !picker.valid || disabled;
    let text_h = font.text_height();
    let top = font.text_top(0, height);
    let mut texts = Vec::new();
    let mut highlight = None;
    for (i, (text, &(a, b))) in parts.texts.iter().zip(&parts.spans).enumerate() {
        let selected = picker.focused && picker.selected == Some(i) && !grey && picker.month_cal == 0;
        if selected {
            highlight = Some(Rect::new(a, top, b, top + text_h));
        }
        let color = if grey { sys_color(17) } else if selected { sys_color(14) } else { sys_color(8) };
        texts.push(ListText { x: a, y: top, text: units(text), clip: Rect::new(a, 0, b.min(parts.text_rect.right), height), color });
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            p.fill(Rect::new(0, 0, width, height), if disabled { sys_color(15) } else { sys_color(5) });
            if let Some(r) = highlight {
                p.fill(r, sys_color(13));
            }
            if let Some(check) = parts.check {
                p.fill(check, sys_color(5));
                p.sunken(check);
                if picker.valid {
                    // A tick.
                    let (x, y) = (check.left + 3, check.top + 5);
                    for i in 0..7 {
                        let dy = if i < 3 { i } else { 4 - i };
                        p.vline(x + i, y + dy, y + dy + 3, sys_color(8));
                    }
                }
            }
            let arrow = |p: &mut user::Painter<'_>, r: Rect, up: bool| {
                let (cx, cy) = (r.left + r.width() / 2, r.top + r.height() / 2);
                for i in 0..4 {
                    let y = if up { cy - 2 + i } else { cy + 1 - i };
                    p.hline(cx - i, cx + i + 1, y, if disabled { sys_color(17) } else { sys_color(8) });
                }
            };
            if let Some(button) = parts.button {
                p.fill(button, sys_color(15));
                if picker.month_cal != 0 {
                    p.sunken(button);
                } else {
                    p.raised_button(button);
                }
                arrow(p, button, false);
            }
            for (r, up) in [(parts.up, true), (parts.down, false)] {
                if let Some(r) = r {
                    p.fill(r, sys_color(15));
                    p.raised_button(r);
                    arrow(p, r, up);
                }
            }
        });
    }
    crate::win32::comctl32::draw_texts(ctx, memory, hwnd, hdc, &font, &texts);
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

#[cfg(test)]
mod picker_high_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::clock::calendar::Date;

    /// #918: where a date picker's calendar drops: every picker tabs917
    /// dropped on Windows (Server 2022 and 2025, comctl32 version 5, run
    /// 50482346371), in an unmirrored and a WS_EX_LAYOUTRTL window, with
    /// and without DTS_RIGHTALIGN, with borders: the calendar's place
    /// from the picker's client area's on the screen.
    #[test]
    fn a_pickers_calendar_drops_where_windows_puts_it() {
        const ORACLE: &str = include_str!("testdata/tabs917-windows.txt");
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
        let mut mirrored = false;
        let mut picker = None;
        let mut seen = 0;
        for line in ORACLE.lines().map(str::trim_start) {
            if line.starts_with("date pickers in a") {
                mirrored = line.contains("WS_EX_LAYOUTRTL");
            } else if let Some(rest) = line.strip_prefix("a date picker ") {
                // "150 x 24 at the parent's 10,150, style 0020, ex style 0 (client 146 x 20):"
                let (size, rest) = rest.split_once(" at the parent's ").unwrap();
                let size = numbers(size);
                let style = u32::from_str_radix(rest.split_once("style ").unwrap().1.split(',').next().unwrap(), 16).unwrap();
                let client = numbers(rest.split_once("(client ").unwrap().1);
                picker = Some(((size[0], size[1]), style, (client[0], client[1])));
            } else if let Some(rest) = line.strip_prefix("DTN_DROPDOWN: the calendar at ") {
                // "4..182, 23..178 of the date picker's ..."
                let at = numbers(rest.split_once(" of the date picker's").unwrap().0.replace("..", " ").as_str());
                let ((width, height), style, client) = picker.take().expect("its picker's line");
                // The client area is in the middle of the window.
                let (left, top) = ((width - client.0) / 2, (height - client.1) / 2);
                let place = drop_place(client, at[1] - at[0], style & DTS_RIGHTALIGN != 0, mirrored);
                assert_eq!((left + place.0, top + place.1), (at[0], at[2]), "{line} (mirrored {mirrored}, style {style:#x})");
                seen += 1;
            }
        }
        assert_eq!(seen, 20);
    }

    fn kinds(format: &str) -> Vec<(Kind, usize, String)> {
        parse_format(format).into_iter().map(|f| (f.kind, f.len, f.text)).collect()
    }

    /// #626: a picture's letters are fields, quoted text and anything
    /// else literal; runs of a letter are one field.
    #[test]
    fn a_format_splits_into_fields() {
        use Kind::*;
        assert_eq!(kinds("M/d/yyyy"), vec![(Month, 1, "".into()), (Literal, 0, "/".into()), (Day, 1, "".into()), (Literal, 0, "/".into()), (Year, 4, "".into())]);
        assert_eq!(kinds("dddd, MMMM d"), vec![(Weekday, 4, "".into()), (Literal, 0, ", ".into()), (Month, 4, "".into()), (Literal, 0, " ".into()), (Day, 1, "".into())]);
        // Wine's test: "'hh' hh" shows "hh 12" at midnight.
        assert_eq!(kinds("'hh' hh"), vec![(Literal, 0, "hh ".into()), (Hour12, 2, "".into())]);
        assert_eq!(kinds("'It''s' XX"), vec![(Literal, 0, "It's ".into()), (Callback, 2, "XX".into())]);
        assert_eq!(kinds("HH:mm:ss tt"), vec![(Hour24, 2, "".into()), (Literal, 0, ":".into()), (Minute, 2, "".into()), (Literal, 0, ":".into()), (Second, 2, "".into()), (Literal, 0, " ".into()), (AmPm, 2, "".into())]);
    }

    /// Fields as GetDateFormat and GetTimeFormat show them (en-US).
    #[test]
    fn fields_show_the_date_and_time() {
        let ctx = ApiContext::default();
        let st = monthcal::with_date(&[0, 0, 0, 0, 0, 7, 9, 0], Date { year: 2026, month: 12, day: 17 });
        let show = |format: &str| format_fields(&ctx, &parse_format(format), &st);
        assert_eq!(show("M/d/yyyy"), "12/17/2026");
        assert_eq!(show("dddd, MMMM d, yyyy"), "Thursday, December 17, 2026");
        assert_eq!(show("ddd dd MMM yy"), "Thu 17 Dec 26");
        assert_eq!(show("'hh' hh"), "hh 12");
        assert_eq!(show("h:mm:ss tt"), "12:07:09 AM");
        assert_eq!(show("H:m t"), "0:7 A");
        let pm = [2026, 12, 4, 17, 15, 0, 0, 0];
        assert_eq!(format_fields(&ctx, &parse_format("hh tt HH"), &pm), "03 PM 15");
    }

    /// Up and Down go round a field (a 12-hour one keeping AM or PM, a
    /// day's within its month); a month or a year with a day past its end
    /// takes its last; a year stops at 1601 and 9999.
    #[test]
    fn stepping_a_field_goes_round() {
        let f = |format: &str| parse_format(format).remove(0);
        let st = [2024, 1, 3, 31, 23, 59, 0, 0];
        assert_eq!(step(&f("d"), &st, 1).map(|s| (s[1], s[3])), Some((1, 1)));
        assert_eq!(step(&f("M"), &st, 1).map(|s| (s[1], s[3])), Some((2, 29)), "Jan 31 + a month: Feb 29 of a leap year");
        assert_eq!(step(&f("M"), &st, -1).map(|s| (s[0], s[1])), Some((2024, 12)), "round, the year kept");
        assert_eq!(step(&f("h"), &st, 1).map(|s| s[4]), Some(12), "11 PM + 1: 12 PM, still PM (hour 12)");
        assert_eq!(step(&f("H"), &st, 1).map(|s| s[4]), Some(0));
        assert_eq!(step(&f("mm"), &st, 1).map(|s| s[5]), Some(0));
        assert_eq!(step(&f("tt"), &st, 1).map(|s| s[4]), Some(11));
        assert_eq!(step(&f("yyyy"), &[1601, 1, 1, 1, 0, 0, 0, 0], -1).map(|s| s[0]), Some(1601));
        let leap = [2024, 2, 4, 29, 0, 0, 0, 0];
        assert_eq!(step(&f("yyyy"), &leap, 1).map(|s| (s[0], s[3], s[2])), Some((2025, 28, 5)), "the day of the week counted");
        assert_eq!(step(&f("dddd"), &st, 1).map(|s| (s[1], s[3])), Some((2, 1)), "a day's name moves the date on");
    }

    /// Left and Right go round the editable fields; a click on a literal
    /// picks the field before it.
    #[test]
    fn fields_are_picked_round_and_by_position() {
        let fields = parse_format("M/d/yyyy");
        assert_eq!(next_field(&fields, None, true), Some(0));
        assert_eq!(next_field(&fields, Some(0), true), Some(2));
        assert_eq!(next_field(&fields, Some(4), true), Some(0));
        assert_eq!(next_field(&fields, Some(0), false), Some(4));
        let parts = Parts { check: None, button: None, up: None, down: None, texts: vec![], spans: vec![(2, 10), (10, 14), (14, 22), (22, 26), (26, 50)], text_rect: Rect::new(2, 0, 80, 20), fields };
        assert_eq!(parts.field_at(5), Some(0));
        assert_eq!(parts.field_at(11), Some(0), "the '/' after the month: the month");
        assert_eq!(parts.field_at(0), Some(0));
        assert_eq!(parts.field_at(70), Some(4));
    }

    /// The styles' pictures: the locale's (en-US here).
    #[test]
    fn a_style_picks_the_locales_format() {
        let ctx = ApiContext::default();
        assert_eq!(style_format(&ctx, 0), "M/d/yyyy");
        assert_eq!(style_format(&ctx, DTS_LONGDATEFORMAT), "dddd, MMMM d, yyyy");
        assert_eq!(style_format(&ctx, DTS_TIMEFORMAT), "h:mm:ss tt");
        assert_eq!(style_format(&ctx, DTS_SHORTDATECENTURYFORMAT), "M/d/yyyy");
    }

    /// The notifications' layouts: NMHDR then pointer-aligned fields.
    #[test]
    fn notification_layouts_in_both_widths() {
        assert_eq!((NMDATETIMECHANGE.size(false), NMDATETIMECHANGE.size(true)), (32, 48));
        assert_eq!((NMDATETIMESTRING.size(false), NMDATETIMESTRING.size(true)), (36, 56));
        assert_eq!((NMDATETIMEWMKEYDOWN.size(false), NMDATETIMEWMKEYDOWN.size(true)), (36, 56));
        assert_eq!((NMDATETIMEFORMAT.size(false), NMDATETIMEFORMAT.size(true)), (164, 184));
        assert_eq!((NMDATETIMEFORMATQUERY.size(false), NMDATETIMEFORMATQUERY.size(true)), (24, 40));
        assert_eq!((DATETIMEPICKERINFO.size(false), DATETIMEPICKERINFO.size(true)), (56, 72));
        assert_eq!((monthcal::NMSELCHANGE.size(false), monthcal::NMSELCHANGE.size(true)), (44, 56));
        assert_eq!((monthcal::NMDAYSTATE.size(false), monthcal::NMDAYSTATE.size(true)), (36, 56));
        assert_eq!(monthcal::MCHITTESTINFO.size(false), 60);
    }
}
