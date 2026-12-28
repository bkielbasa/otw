//! COMCTL32's up-down control (msctls_updown32, UPDOWN_CLASS, #635): two
//! arrow buttons that step a value within a range. A click (and while it
//! is held, a repeat that speeds up as UDM_SETACCEL says) or Up and Down
//! (UDS_ARROWKEYS, on its buddy too) ask the parent first (UDN_DELTAPOS,
//! which may refuse or change the step), then tell it the value
//! (WM_VSCROLL, or WM_HSCROLL with UDS_HORZ, SB_THUMBPOSITION; at the
//! button's release SB_ENDSCROLL). Its buddy window (UDM_SETBUDDY, or the
//! control made just before it with UDS_AUTOBUDDY) shows the value with
//! UDS_SETBUDDYINT (with thousands separators unless UDS_NOTHOUSANDS, or
//! in hexadecimal, UDM_SETBASE), and the value is read back from it;
//! UDS_ALIGNRIGHT and UDS_ALIGNLEFT put the control beside it, the buddy
//! made narrower. UDS_WRAP goes round at the ends, UDS_HOTTRACK lights the
//! arrow under the pointer.
//!
//! What the messages answer (UDM_SETPOS's old value kept within the
//! range, UDM_GETPOS's error word, UDM_SETBASE's 0 for another base, the
//! default range 100 to 0, the accelerations 0/1, 2/5, 5/20, the style
//! bits fixed at creation) is Windows' as Wine's tests find it
//! (dlls/comctl32/tests/updown.c), the behaviour Wine's updown.c.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    gdi::sys_color,
    gfx::Rect,
    user,
    x64::{Layout, View, F},
    ApiContext, GuestMemory, GuestMemoryAt,
};

pub const UDM_SETRANGE: u32 = 0x0465;
pub const UDM_GETRANGE: u32 = 0x0466;
pub const UDM_SETPOS: u32 = 0x0467;
pub const UDM_GETPOS: u32 = 0x0468;
pub const UDM_SETBUDDY: u32 = 0x0469;
pub const UDM_GETBUDDY: u32 = 0x046A;
pub const UDM_SETACCEL: u32 = 0x046B;
pub const UDM_GETACCEL: u32 = 0x046C;
pub const UDM_SETBASE: u32 = 0x046D;
pub const UDM_GETBASE: u32 = 0x046E;
pub const UDM_SETRANGE32: u32 = 0x046F;
pub const UDM_GETRANGE32: u32 = 0x0470;
pub const UDM_SETPOS32: u32 = 0x0471;
pub const UDM_GETPOS32: u32 = 0x0472;
pub const UDM_SETUNICODEFORMAT: u32 = 0x2005;
pub const UDM_GETUNICODEFORMAT: u32 = 0x2006;

pub const UDS_WRAP: u32 = 0x1;
pub const UDS_SETBUDDYINT: u32 = 0x2;
pub const UDS_ALIGNRIGHT: u32 = 0x4;
pub const UDS_ALIGNLEFT: u32 = 0x8;
pub const UDS_AUTOBUDDY: u32 = 0x10;
pub const UDS_ARROWKEYS: u32 = 0x20;
pub const UDS_HORZ: u32 = 0x40;
pub const UDS_NOTHOUSANDS: u32 = 0x80;
pub const UDS_HOTTRACK: u32 = 0x100;

pub const UD_MAXVAL: i32 = 0x7FFF;
pub const UD_MINVAL: i32 = -UD_MAXVAL;

/// UDN_DELTAPOS (UDN_FIRST - 1).
pub const UDN_DELTAPOS: u32 = -722i32 as u32;

/// NMUPDOWN: NMHDR, iPos, iDelta.
pub const NMUPDOWN: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::D]);

const WM_NOTIFY: u32 = 0x004E;
const WM_VSCROLL: u32 = 0x0115;
const WM_HSCROLL: u32 = 0x0114;
const SB_THUMBPOSITION: u32 = 4;
const SB_ENDSCROLL: u32 = 8;
const WS_BORDER: u32 = 0x0080_0000;
const VK_UP: u32 = 0x26;
const VK_DOWN: u32 = 0x28;

/// The width it takes (and makes itself, vertical), its buddy's border
/// and the space between them (Wine's, unthemed).
pub const DEFAULT_WIDTH: i32 = 16;
const BUDDY_BORDER: i32 = 2;
const BUDDY_SPACER: i32 = 2;

/// The waits: before a held button repeats, a key's arrow shown
/// pressed, between repeats without accelerations (ms).
const INITIAL_DELAY: u32 = 500;
const AUTOPRESS_DELAY: u32 = 250;
const REPEAT_DELAY: u32 = 50;

const TIMER_AUTOREPEAT: u64 = 1;
const TIMER_ACCEL: u64 = 2;
const TIMER_AUTOPRESS: u64 = 3;

/// The arrow that steps up (or right) and down (or left).
pub const INCR: u32 = 0x1;
pub const DECR: u32 = 0x2;
const MOUSEIN: u32 = 0x4;
const PRESSED: u32 = 0x8;
/// UDS_SETBUDDYINT as created (it cannot change later, Wine's tests).
const BUDDYINT: u32 = 0x10;
const ARROWS: u32 = INCR | DECR;

/// What the buddy is: the value goes to an edit's text, a list box's
/// selection, any other window's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BuddyType {
    #[default]
    Other,
    ListBox,
    Edit,
}

/// An up-down control's state.
#[derive(Clone, Debug)]
pub struct UpDown {
    /// Where notifications go: the creator's (CREATESTRUCT's hwndParent).
    pub notify: u32,
    /// The style, as WM_STYLECHANGED last said.
    pub style: u32,
    pub value: i32,
    pub min: i32,
    pub max: i32,
    pub base: u32,
    pub buddy: u32,
    pub buddy_type: BuddyType,
    pub flags: u32,
    /// UDACCEL: (seconds, step).
    pub accel: Vec<(u32, u32)>,
    /// The acceleration a held button is at (None: not accelerating).
    pub accel_index: Option<usize>,
}

impl Default for UpDown {
    fn default() -> Self {
        Self { notify: 0, style: 0, value: 0, min: 100, max: 0, base: 10, buddy: 0, buddy_type: BuddyType::Other, flags: 0, accel: vec![(0, 1), (2, 5), (5, 20)], accel_index: None }
    }
}

impl UpDown {
    /// Whether a value is within the range (either way round).
    pub fn in_bounds(&self, value: i32) -> bool {
        if self.max > self.min {
            (self.min..=self.max).contains(&value)
        } else {
            (self.max..=self.min).contains(&value)
        }
    }

    /// A value out of the range made its nearer end.
    pub fn clamp(&self, value: i32) -> i32 {
        if self.in_bounds(value) {
            value
        } else if (self.min < self.max && value < self.min) || (self.min > self.max && value > self.min) {
            self.min
        } else {
            self.max
        }
    }

    /// Move the value by `delta`, kept within the range (round it with
    /// UDS_WRAP); whether it changed.
    pub fn offset(&mut self, delta: i32) -> bool {
        let mut delta = i64::from(delta);
        let (cur, min, max) = (i64::from(self.value), i64::from(self.min), i64::from(self.max));
        if !self.in_bounds((cur + delta).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32) {
            if self.style & UDS_WRAP != 0 {
                delta += (if delta < 0 { -1 } else { 1 }) * (if max < min { -1 } else { 1 }) * (min - max) + if delta < 0 { 1 } else { -1 };
            } else if (max > min && cur + delta > max) || (max < min && cur + delta < max) {
                delta = max - cur;
            } else {
                delta = min - cur;
            }
        }
        self.value = (cur + delta) as i32;
        delta != 0
    }

    /// The step of a click or key: the first acceleration's.
    fn first_step(&self) -> i32 {
        self.accel.first().map_or(1, |a| a.1 as i32)
    }
}

pub fn with_updown<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut UpDown) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().up_downs.entry(hwnd).or_default())
}

pub fn is_updown(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.ext.find::<crate::win32::comctl32::Controls>().is_some_and(|c| c.up_downs.contains_key(&hwnd))
}

fn exists(ctx: &ApiContext, hwnd: u32) -> bool {
    hwnd != 0 && ctx.shared.borrow().gui.window(hwnd).is_some()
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

fn set_timer(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, id: u64, interval: u32) {
    let thread = memory.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.timers.retain(|t| !(t.hwnd == hwnd && t.id == id));
    let due = shared.ticks() + u64::from(interval);
    shared.gui.timers.push(crate::win32::GuestTimer { hwnd, thread, id, interval, proc_va: 0, due });
}

fn kill_timer(ctx: &ApiContext, hwnd: u32, id: u64) {
    ctx.shared.borrow_mut().gui.timers.retain(|t| !(t.hwnd == hwnd && t.id == id));
}

/// Whether the control has a buddy drawn as one with it: an edit beside
/// it (UDS_ALIGNLEFT or UDS_ALIGNRIGHT).
fn has_buddy_border(ud: &UpDown) -> bool {
    ud.style & (UDS_ALIGNLEFT | UDS_ALIGNRIGHT) != 0 && ud.buddy_type == BuddyType::Edit
}

/// An arrow's rectangle (INCR: the upper or right half) in a client of
/// `size`: inside the buddy's border, apart from the buddy by the space.
pub fn arrow_rect(ud: &UpDown, buddy: bool, size: (i32, i32), arrow: u32) -> Rect {
    let mut r = Rect::new(0, 0, size.0, size.1);
    if has_buddy_border(ud) {
        if ud.style & UDS_ALIGNLEFT != 0 {
            r.left += BUDDY_BORDER;
        } else {
            r.right -= BUDDY_BORDER;
        }
        r.top += BUDDY_BORDER;
        r.bottom -= BUDDY_BORDER;
    }
    if buddy {
        if ud.style & UDS_ALIGNLEFT != 0 {
            r.right -= BUDDY_SPACER;
        } else if ud.style & UDS_ALIGNRIGHT != 0 {
            r.left += BUDDY_SPACER;
        }
    }
    if ud.style & UDS_HORZ != 0 {
        let half = (r.right - r.left) / 2;
        if arrow & INCR != 0 {
            r.left = r.right - half;
        } else {
            r.right = r.left + half;
        }
    } else {
        let half = (r.bottom - r.top) / 2;
        if arrow & INCR != 0 {
            r.bottom = r.top + half;
        } else {
            r.top = r.bottom - half;
        }
    }
    r
}

/// The arrow at (x, y): INCR, DECR or 0.
fn arrow_at(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> u32 {
    let ud = with_updown(ctx, hwnd, |u| u.clone());
    let size = client_size(ctx, hwnd);
    let buddy = exists(ctx, ud.buddy);
    [INCR, DECR].into_iter().find(|&a| arrow_rect(&ud, buddy, size, a).contains(x, y)).unwrap_or(0)
}

/// The thousands separator (LOCALE_STHOUSAND), else ','.
fn thousand_sep(ctx: &ApiContext) -> char {
    let sep = crate::win32::monthcal::locale(ctx, 0xF);
    let mut chars = sep.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => c,
        _ => ',',
    }
}

/// A buddy's text as a value (wcstol: spaces and a sign before, "0x"
/// in base 16, nothing after; no digits at all is 0 only for an empty
/// text), the separators left out.
pub fn parse_value(text: &str, base: u32, sep: char) -> Option<i32> {
    let text: String = text.chars().filter(|&c| c != sep).collect();
    if text.is_empty() {
        return Some(0);
    }
    let s = text.trim_start();
    let (negative, s) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let s = if base == 16 { s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s) } else { s };
    if s.is_empty() || !s.chars().all(|c| c.is_digit(base)) {
        return None;
    }
    let mut value: i64 = 0;
    for c in s.chars() {
        value = (value * i64::from(base) + i64::from(c.to_digit(base)?)).min(i64::from(i32::MAX) + 1);
    }
    let value = if negative { -value } else { value };
    Some(value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
}

/// A value as the buddy shows it: "0x%04X" in base 16; in base 10 with
/// the thousands separator unless UDS_NOTHOUSANDS (counted from the
/// text's start, its sign too, as Windows does).
pub fn format_value(value: i32, base: u32, thousands: bool, sep: char) -> String {
    if base == 16 {
        return format!("0x{:04X}", value as u32);
    }
    let text = format!("{value}");
    if !thousands || text.chars().count() <= 3 {
        return text;
    }
    let chars: Vec<char> = text.chars().collect();
    let start = match chars.len() % 3 {
        0 => 3,
        n => n,
    };
    let mut out: String = chars[..start].iter().collect();
    for (i, c) in chars[start..].iter().enumerate() {
        if i % 3 == 0 {
            out.push(sep);
        }
        out.push(*c);
    }
    out
}

/// The buddy's text (WM_GETTEXT, the system's ANSI form).
fn buddy_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, buddy: u32) -> String {
    let block = user::scratch(ctx, 64);
    if block == 0 {
        return String::new();
    }
    let _ = memory.write_bytes(block, &[0]);
    let len = user::send(ctx, memory, buddy, 0x000D, 32, block) as usize;
    let bytes = memory.read_bytes(block, len.min(32)).unwrap_or_default();
    user::free_scratch(ctx, block);
    crate::win32::unicode::ansi_to_string(&bytes)
}

/// Read the value from the buddy (UDS_SETBUDDYINT as created): a list
/// box's caret, else its text; whether it was a value in the range.
fn get_buddy_int(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> bool {
    let ud = with_updown(ctx, hwnd, |u| u.clone());
    if ud.flags & BUDDYINT == 0 || !exists(ctx, ud.buddy) {
        return false;
    }
    let value = if ud.buddy_type == BuddyType::ListBox {
        let caret = user::send(ctx, memory, ud.buddy, 0x019F, 0, 0) as i32;
        if caret < 0 {
            return false;
        }
        caret
    } else {
        let text = buddy_text(ctx, memory, ud.buddy);
        match parse_value(&text, ud.base, thousand_sep(ctx)) {
            Some(v) if ud.in_bounds(v) => v,
            _ => return false,
        }
    };
    with_updown(ctx, hwnd, |u| u.value = value);
    true
}

/// Show the value in the buddy (UDS_SETBUDDYINT as created): a list
/// box's selection, else its text, set only when it is another.
fn set_buddy_int(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> bool {
    let ud = with_updown(ctx, hwnd, |u| u.clone());
    if ud.flags & BUDDYINT == 0 || !exists(ctx, ud.buddy) {
        return false;
    }
    if ud.buddy_type == BuddyType::ListBox {
        return user::send(ctx, memory, ud.buddy, 0x0186, ud.value as u32, 0) != u32::MAX;
    }
    let text = format_value(ud.value, ud.base, ud.style & UDS_NOTHOUSANDS == 0, thousand_sep(ctx));
    if buddy_text(ctx, memory, ud.buddy).eq_ignore_ascii_case(&text) {
        return false;
    }
    let mut bytes = crate::win32::unicode::string_to_cp(&text);
    bytes.push(0);
    let block = user::scratch(ctx, bytes.len() as u32);
    if block == 0 {
        return false;
    }
    let _ = memory.write_bytes(block, &bytes);
    let done = user::send(ctx, memory, ud.buddy, 0x000C, 0, block) != 0;
    user::free_scratch(ctx, block);
    done
}

/// Step by `delta` towards `action`'s arrow (down the range when it runs
/// from high to low): the parent asked first (UDN_DELTAPOS: nonzero
/// refuses, iDelta may change), the buddy shown the value; the parent
/// told it in any case (WM_VSCROLL or WM_HSCROLL, SB_THUMBPOSITION).
pub fn do_action(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, delta: i32, action: u32) {
    let ud = with_updown(ctx, hwnd, |u| u.clone());
    let mut delta = delta * if action & INCR != 0 { 1 } else { -1 } * if ud.max < ud.min { -1 } else { 1 };
    if action & ARROWS == ARROWS {
        delta = 0;
    }
    let id = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.id);
    let target = ud.notify;
    let mut refused = false;
    if exists(ctx, target) {
        let size = NMUPDOWN.size(memory.ptr_size() == 8);
        let block = user::scratch(ctx, size);
        if block != 0 {
            let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
            let view = View::new(memory, &NMUPDOWN, block);
            for (field, value) in [hwnd, id, UDN_DELTAPOS, ud.value as u32, delta as u32].into_iter().enumerate() {
                if field < 3 {
                    view.set(memory, field, value);
                } else {
                    view.set(memory, field + 1, value);
                }
            }
            refused = user::send(ctx, memory, target, WM_NOTIFY, id, block) != 0;
            delta = view.get32(memory, 5) as i32;
            user::free_scratch(ctx, block);
        }
    }
    if !refused && with_updown(ctx, hwnd, |u| u.offset(delta)) {
        set_buddy_int(ctx, memory, hwnd);
    }
    let (value, horz) = with_updown(ctx, hwnd, |u| (u.value, u.style & UDS_HORZ != 0));
    if exists(ctx, target) {
        user::send(ctx, memory, target, if horz { WM_HSCROLL } else { WM_VSCROLL }, SB_THUMBPOSITION | (value as u32 & 0xFFFF) << 16, hwnd);
    }
}

/// Whether it and its buddy are enabled.
fn enabled(ctx: &ApiContext, hwnd: u32) -> bool {
    let buddy = with_updown(ctx, hwnd, |u| u.buddy);
    let shared = ctx.shared.borrow();
    let on = |h: u32| shared.gui.window(h).is_some_and(|w| !w.disabled);
    on(hwnd) && (buddy == 0 || on(buddy))
}

/// Stop a press: the timers, the mouse let go, redrawn; whether one was
/// in progress.
fn cancel_mode(ctx: &ApiContext, hwnd: u32) -> bool {
    if with_updown(ctx, hwnd, |u| u.flags & PRESSED == 0) {
        return false;
    }
    for id in [TIMER_AUTOREPEAT, TIMER_ACCEL, TIMER_AUTOPRESS] {
        kill_timer(ctx, hwnd, id);
    }
    if ctx.shared.borrow().gui.capture == hwnd {
        ctx.shared.borrow_mut().gui.capture = 0;
    }
    with_updown(ctx, hwnd, |u| u.flags &= !PRESSED);
    invalidate(ctx, hwnd);
    true
}

/// Up or Down (UDS_ARROWKEYS, on the control or its buddy): the arrow
/// shown pressed a moment, a step; 1 for other keys.
fn key_pressed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, key: u32) -> u32 {
    let arrow = match key {
        VK_UP => INCR,
        VK_DOWN => DECR,
        _ => return 1,
    };
    get_buddy_int(ctx, memory, hwnd);
    with_updown(ctx, hwnd, |u| u.flags = (u.flags & !ARROWS) | PRESSED | arrow);
    invalidate(ctx, hwnd);
    set_timer(ctx, memory, hwnd, TIMER_AUTOPRESS, AUTOPRESS_DELAY);
    let step = with_updown(ctx, hwnd, |u| u.first_step());
    do_action(ctx, memory, hwnd, step, arrow);
    0
}

/// The wheel: a step a notch, not with Shift or Ctrl.
fn mouse_wheel(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, wparam: u32) -> u32 {
    if wparam & (0x4 | 0x8) != 0 {
        return 0;
    }
    let notches = i32::from((wparam >> 16) as i16) / 120;
    if notches != 0 {
        get_buddy_int(ctx, memory, hwnd);
        do_action(ctx, memory, hwnd, notches.abs(), if notches > 0 { INCR } else { DECR });
    }
    1
}

/// The control created just before `hwnd` beside it (UDS_AUTOBUDDY:
/// GW_HWNDPREV, the one above it in the Z order, a new child going to
/// the bottom as a dialog's controls are made).
fn previous_sibling(ctx: &ApiContext, hwnd: u32) -> u32 {
    let shared = ctx.shared.borrow();
    let Some(parent) = shared.gui.window(hwnd).map(|w| w.parent) else { return 0 };
    // Bottom to top.
    let siblings = user::children(&shared.gui, parent);
    siblings.iter().position(|&h| h == hwnd).and_then(|i| siblings.get(i + 1).copied()).unwrap_or(0)
}

/// Take `buddy` (none if it is no window): its kind; its Up and Down
/// keys this control's with UDS_ARROWKEYS (a subclass); beside it with
/// UDS_ALIGNLEFT or UDS_ALIGNRIGHT, the buddy made narrower by the
/// control's width and the control as high as the buddy (overlapping its
/// border when the buddy is an edit). Without a buddy any more a vertical
/// one is made its default width again. The old buddy.
pub fn set_buddy(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, buddy: u32) -> u32 {
    let old = with_updown(ctx, hwnd, |u| u.buddy);
    let thunk = ctx.builtin_proc("OTW_UpDownBuddyProc");
    if exists(ctx, old) {
        crate::win32::commctrl::remove_subclass(ctx, old, thunk, 1);
    }
    let buddy = if exists(ctx, buddy) { buddy } else { 0 };
    let style = with_updown(ctx, hwnd, |u| {
        u.buddy = buddy;
        u.style
    });
    if buddy != 0 {
        let class = ctx.shared.borrow().gui.window(buddy).map(|w| w.class.clone()).unwrap_or_default();
        let kind = if class.eq_ignore_ascii_case("Edit") {
            BuddyType::Edit
        } else if class.eq_ignore_ascii_case("ListBox") {
            BuddyType::ListBox
        } else {
            BuddyType::Other
        };
        with_updown(ctx, hwnd, |u| u.buddy_type = kind);
        // Always: the buddy's focus redraws the border drawn round the
        // control (#645); its keys are taken only with UDS_ARROWKEYS.
        if thunk != 0 {
            crate::win32::commctrl::set_subclass(ctx, buddy, thunk, 1, u64::from(hwnd));
        }
        let Some((bx, by, bw, bh)) = ctx.shared.borrow().gui.window(buddy).map(|w| (w.x, w.y, w.width, w.height)) else { return old };
        let (mut left, mut right) = (bx, bx + bw);
        let x;
        if style & UDS_ALIGNLEFT != 0 {
            x = left;
            left += DEFAULT_WIDTH;
        } else if style & UDS_ALIGNRIGHT != 0 {
            right -= DEFAULT_WIDTH;
            x = right;
        } else {
            return old;
        }
        // SWP_NOACTIVATE | SWP_NOZORDER.
        user::set_window_pos(ctx, memory, buddy, 0, left, by, right - left, bh, 0x14);
        let mut width = DEFAULT_WIDTH;
        let mut x = x;
        // (Inside the buddy's border the control is the border wider and
        // reaches the buddy's old edge: beside an edit 80 wide at 10,
        // Windows' UDS_ALIGNRIGHT one is at 72..90 and the edit 10..74.
        // #859: run 50364178613.)
        if with_updown(ctx, hwnd, |u| has_buddy_border(u)) {
            width += BUDDY_BORDER;
            if style & UDS_ALIGNLEFT == 0 {
                x -= BUDDY_BORDER;
            }
        }
        // And SWP_FRAMECHANGED.
        user::set_window_pos(ctx, memory, hwnd, 0, x, by, width, bh, 0x34);
    } else if style & UDS_HORZ == 0 && old != 0 {
        // (The state let go before the move: an `if let` on the borrow
        // kept it through the body, and SetWindowPos's own stopped OTW,
        // #2229.)
        let placed = ctx.shared.borrow().gui.window(hwnd).map(|w| (w.x, w.y, w.height));
        if let Some((x, y, h)) = placed {
            user::set_window_pos(ctx, memory, hwnd, 0, x, y, DEFAULT_WIDTH, h, 0x34);
        }
    }
    invalidate(ctx, hwnd);
    old
}

/// The buddy's subclass: with UDS_ARROWKEYS Up and Down step the control
/// `owner` (and go no further), the wheel too; the buddy's focus or
/// enabled state changing redraws the control beside it (its border is
/// drawn in the buddy's colours, #645); the rest on to the buddy.
pub fn buddy_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32, owner: u32) -> u32 {
    if is_updown(ctx, owner) {
        let arrow_keys = with_updown(ctx, owner, |u| u.style & UDS_ARROWKEYS != 0);
        match msg {
            // WM_SETFOCUS, WM_KILLFOCUS, WM_ENABLE.
            0x0007 | 0x0008 | 0x000A => {
                if with_updown(ctx, owner, |u| has_buddy_border(u)) {
                    invalidate(ctx, owner);
                }
            }
            // WM_KEYDOWN.
            0x0100 if arrow_keys => {
                key_pressed(ctx, memory, owner, wparam);
                if wparam == VK_UP || wparam == VK_DOWN {
                    return 0;
                }
            }
            // WM_MOUSEWHEEL.
            0x020A if arrow_keys => {
                mouse_wheel(ctx, memory, owner, wparam);
            }
            _ => {}
        }
    }
    crate::win32::commctrl::def_subclass_proc(ctx, memory, hwnd, msg, wparam, lparam)
}

/// CREATESTRUCT: lpCreateParams, hInstance, hMenu, hwndParent, cy, cx, y,
/// x, style, lpszName, lpszClass, dwExStyle.
const CREATESTRUCT: Layout = Layout::new(&[F::P, F::P, F::P, F::P, F::D, F::D, F::D, F::D, F::D, F::P, F::P, F::D]);

/// UDACCEL: nSec, nInc (both layouts).
const UDACCEL_SIZE: u32 = 8;

/// The control's procedure.
pub fn updown_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    // WM_NOTIFYFORMAT, CCM_SETUNICODEFORMAT, CCM_GETUNICODEFORMAT (#2240).
    if let Some(answer) = crate::win32::controls::format_message(ctx, memory, hwnd, msg, wparam, lparam) {
        return answer;
    }
    // The UDACCEL arrays and the outs (UDM_GETRANGE32's two, wParam's
    // too) whole, as the program's SendMessage gives them: a 64-bit
    // program's may be above 4 GiB (#2028). OTW's own are below.
    let (wat, at) = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam);
    match msg {
        // WM_CREATE: notifications to the creator; the style without its
        // border; vertical, its default width; UDS_AUTOBUDDY's buddy.
        0x0001 => {
            let (parent, cy, style) = if lparam != 0 {
                let view = View::new(memory, &CREATESTRUCT, lparam);
                (view.get32(memory, 3), view.get32(memory, 4) as i32, view.get32(memory, 8))
            } else {
                let shared = ctx.shared.borrow();
                shared.gui.window(hwnd).map_or((0, 0, 0), |w| (w.parent, w.height, user::full_style(w)))
            };
            with_updown(ctx, hwnd, |u| {
                *u = UpDown { notify: parent, style, flags: if style & UDS_SETBUDDYINT != 0 { BUDDYINT } else { 0 }, ..UpDown::default() };
            });
            crate::win32::controls::ask_format_of(ctx, memory, hwnd, parent);
            user::set_style(ctx, memory, hwnd, -16, style & !WS_BORDER);
            if style & UDS_HORZ == 0 {
                // SWP_NOOWNERZORDER | SWP_NOZORDER | SWP_NOMOVE. (As wide
                // as a scroll bar is thick, 17: Windows' up-down made
                // 0 x 0 is 17 x 0, #859, run 50364178613; beside a buddy
                // it is DEFAULT_WIDTH and the border, 18, there too.)
                user::set_window_pos(ctx, memory, hwnd, 0, 0, 0, user::SCROLL_SIZE, cy, 0x200 | 0x4 | 0x2);
            }
            if style & UDS_AUTOBUDDY != 0 {
                let buddy = previous_sibling(ctx, hwnd);
                set_buddy(ctx, memory, hwnd, buddy);
            }
            0
        }
        0x0002 => {
            let buddy = with_updown(ctx, hwnd, |u| u.buddy);
            if exists(ctx, buddy) {
                crate::win32::commctrl::remove_subclass(ctx, buddy, ctx.builtin_proc("OTW_UpDownBuddyProc"), 1);
            }
            for id in [TIMER_AUTOREPEAT, TIMER_ACCEL, TIMER_AUTOPRESS] {
                kill_timer(ctx, hwnd, id);
            }
            if ctx.shared.borrow().gui.capture == hwnd {
                ctx.shared.borrow_mut().gui.capture = 0;
            }
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().up_downs.remove(&hwnd);
            0
        }
        // WM_ENABLE: disabled, a press ends.
        0x000A => {
            with_updown(ctx, hwnd, |u| if wparam != 0 { u.style &= !0x0800_0000 } else { u.style |= 0x0800_0000 });
            if wparam == 0 {
                cancel_mode(ctx, hwnd);
            }
            invalidate(ctx, hwnd);
            0
        }
        // WM_STYLECHANGED: the style it goes by.
        0x007D => {
            // (The STYLESTRUCT whole, Round 20 of #2028.)
            if wparam as i32 == -16 && at != 0 {
                let new = memory.read_u32_at(at + 4).unwrap_or(0);
                with_updown(ctx, hwnd, |u| u.style = new);
                invalidate(ctx, hwnd);
            }
            0
        }
        // WM_TIMER: a key's arrow let go; a held button repeats, faster
        // as the accelerations say.
        0x0113 => {
            let id = u64::from(wparam);
            if id == TIMER_AUTOPRESS {
                kill_timer(ctx, hwnd, TIMER_AUTOPRESS);
                with_updown(ctx, hwnd, |u| u.flags &= !(PRESSED | ARROWS));
                invalidate(ctx, hwnd);
            }
            if id == TIMER_AUTOREPEAT {
                kill_timer(ctx, hwnd, TIMER_AUTOREPEAT);
                let delay = with_updown(ctx, hwnd, |u| match u.accel.first() {
                    None => {
                        u.accel_index = None;
                        REPEAT_DELAY
                    }
                    Some(a) => {
                        u.accel_index = Some(0);
                        a.0 * 1000 + 1
                    }
                });
                set_timer(ctx, memory, hwnd, TIMER_ACCEL, delay);
            }
            let (mouse_in, arrow, step) = with_updown(ctx, hwnd, |u| (u.flags & MOUSEIN != 0, u.flags & ARROWS, u.accel_index.and_then(|i| u.accel.get(i)).map_or(1, |a| a.1 as i32)));
            if mouse_in && (id == TIMER_ACCEL || id == TIMER_AUTOREPEAT) {
                do_action(ctx, memory, hwnd, step, arrow);
                let next = with_updown(ctx, hwnd, |u| match u.accel_index {
                    Some(i) if i + 1 < u.accel.len() => {
                        u.accel_index = Some(i + 1);
                        Some(u.accel[i + 1].0 * 1000 + 1)
                    }
                    _ => None,
                });
                if let Some(delay) = next {
                    set_timer(ctx, memory, hwnd, TIMER_ACCEL, delay);
                }
            }
            0
        }
        // WM_CANCELMODE.
        0x001F => cancel_mode(ctx, hwnd) as u32,
        // WM_LBUTTONUP: the end of a press on an arrow (SB_ENDSCROLL), an
        // edit buddy's text all selected.
        0x0202 => {
            if ctx.shared.borrow().gui.capture != hwnd {
                return 0;
            }
            let ud = with_updown(ctx, hwnd, |u| u.clone());
            if ud.flags & MOUSEIN != 0 && ud.flags & ARROWS != 0 {
                if exists(ctx, ud.notify) {
                    let msg = if ud.style & UDS_HORZ != 0 { WM_HSCROLL } else { WM_VSCROLL };
                    user::send(ctx, memory, ud.notify, msg, SB_ENDSCROLL | (ud.value as u32 & 0xFFFF) << 16, hwnd);
                }
                if ud.buddy_type == BuddyType::Edit && exists(ctx, ud.buddy) {
                    user::send(ctx, memory, ud.buddy, 0x00B1, 0, u32::MAX);
                }
            }
            cancel_mode(ctx, hwnd);
            0
        }
        // WM_LBUTTONDOWN: an edit buddy takes the focus; on an arrow the
        // value read from the buddy, the mouse held, a step, the repeat's
        // timer.
        0x0201 | 0x0203 => {
            if !enabled(ctx, hwnd) {
                return 0;
            }
            let (x, y) = point(lparam);
            let (buddy, kind) = with_updown(ctx, hwnd, |u| (u.buddy, u.buddy_type));
            if kind == BuddyType::Edit && exists(ctx, buddy) {
                user::set_focus(ctx, memory, buddy);
            }
            let arrow = arrow_at(ctx, hwnd, x, y);
            with_updown(ctx, hwnd, |u| {
                u.flags &= !(MOUSEIN | ARROWS);
                if arrow != 0 {
                    u.flags |= MOUSEIN | arrow;
                } else if u.accel_index.is_some() {
                    u.accel_index = Some(0);
                }
            });
            if arrow != 0 {
                get_buddy_int(ctx, memory, hwnd);
                ctx.shared.borrow_mut().gui.capture = hwnd;
                with_updown(ctx, hwnd, |u| u.flags |= PRESSED);
                invalidate(ctx, hwnd);
                let step = with_updown(ctx, hwnd, |u| u.first_step());
                do_action(ctx, memory, hwnd, step, arrow);
                set_timer(ctx, memory, hwnd, TIMER_AUTOREPEAT, INITIAL_DELAY);
            }
            0
        }
        // WM_MOUSEMOVE: which arrow the pointer is on (UDS_HOTTRACK lights
        // it; a held button repeats only there); WM_MOUSELEAVE: none.
        0x0200 => {
            if !enabled(ctx, hwnd) {
                return 0;
            }
            let (x, y) = point(lparam);
            let arrow = arrow_at(ctx, hwnd, x, y);
            let changed = with_updown(ctx, hwnd, |u| {
                let before = u.flags;
                u.flags &= !(MOUSEIN | ARROWS);
                if arrow != 0 {
                    u.flags |= MOUSEIN | arrow;
                } else if u.accel_index.is_some() {
                    u.accel_index = Some(0);
                }
                before != u.flags
            });
            if changed {
                invalidate(ctx, hwnd);
            }
            ctx.shared.borrow_mut().gui.mouse_leave = hwnd;
            0
        }
        0x02A3 => {
            with_updown(ctx, hwnd, |u| u.flags &= !(MOUSEIN | ARROWS));
            invalidate(ctx, hwnd);
            0
        }
        0x020A => {
            mouse_wheel(ctx, memory, hwnd, wparam);
            0
        }
        // WM_KEYDOWN: Up and Down with UDS_ARROWKEYS.
        0x0100 => {
            if with_updown(ctx, hwnd, |u| u.style & UDS_ARROWKEYS != 0) && enabled(ctx, hwnd) {
                return key_pressed(ctx, memory, hwnd, wparam);
            }
            0
        }
        0x000F => {
            paint(ctx, memory, hwnd);
            0
        }
        0x0014 => 1,
        UDM_GETACCEL => {
            let accel = with_updown(ctx, hwnd, |u| u.accel.clone());
            if wparam != 0 && at != 0 {
                for (i, (sec, inc)) in accel.iter().take(wparam as usize).enumerate() {
                    let entry = at + u64::from(UDACCEL_SIZE) * i as u64;
                    let _ = memory.write_u32_at(entry, *sec);
                    let _ = memory.write_u32_at(entry + 4, *inc);
                }
            }
            accel.len() as u32
        }
        UDM_SETACCEL => {
            let entry = |i: u32| at + u64::from(UDACCEL_SIZE * i);
            let accel: Vec<(u32, u32)> = if at == 0 { Vec::new() } else { (0..wparam.min(0x1000)).map(|i| (memory.read_u32_at(entry(i)).unwrap_or(0), memory.read_u32_at(entry(i) + 4).unwrap_or(0))).collect() };
            with_updown(ctx, hwnd, |u| u.accel = accel);
            1
        }
        UDM_GETBASE => with_updown(ctx, hwnd, |u| u.base),
        // UDM_SETBASE: 10 or 16 (the old one back, the buddy shown it
        // again), else 0 and no change.
        UDM_SETBASE => {
            if wparam != 10 && wparam != 16 {
                return 0;
            }
            let old = with_updown(ctx, hwnd, |u| core::mem::replace(&mut u.base, wparam));
            if old != wparam {
                set_buddy_int(ctx, memory, hwnd);
            }
            old
        }
        UDM_GETBUDDY => with_updown(ctx, hwnd, |u| u.buddy),
        UDM_SETBUDDY => set_buddy(ctx, memory, hwnd, wparam),
        // UDM_GETPOS: the value read from the buddy (kept within the
        // range), its HIWORD nonzero if that failed.
        UDM_GETPOS => {
            let (pos, err) = get_pos(ctx, memory, hwnd);
            (pos as u32 & 0xFFFF) | u32::from(err) << 16
        }
        UDM_GETPOS32 => {
            let (pos, err) = get_pos(ctx, memory, hwnd);
            if at != 0 {
                let _ = memory.write_u32_at(at, u32::from(err));
            }
            pos as u32
        }
        UDM_SETPOS => set_pos(ctx, memory, hwnd, i32::from(lparam as u16 as i16)) as u32,
        UDM_SETPOS32 => set_pos(ctx, memory, hwnd, lparam as i32) as u32,
        // UDM_GETRANGE: MAKELONG(max, min).
        UDM_GETRANGE => with_updown(ctx, hwnd, |u| (u.max as u32 & 0xFFFF) | (u.min as u32 & 0xFFFF) << 16),
        UDM_SETRANGE => {
            with_updown(ctx, hwnd, |u| {
                u.max = i32::from(lparam as u16 as i16);
                u.min = i32::from((lparam >> 16) as u16 as i16);
            });
            0
        }
        UDM_GETRANGE32 => {
            let (min, max) = with_updown(ctx, hwnd, |u| (u.min, u.max));
            if wat != 0 {
                let _ = memory.write_u32_at(wat, min as u32);
            }
            if at != 0 {
                let _ = memory.write_u32_at(at, max as u32);
            }
            0
        }
        UDM_SETRANGE32 => {
            with_updown(ctx, hwnd, |u| {
                u.min = wparam as i32;
                u.max = lparam as i32;
            });
            0
        }
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// UDM_GETPOS: the value (the buddy's, if it has one), kept within the
/// range; whether it was not one (the error).
fn get_pos(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> (i32, bool) {
    let read = get_buddy_int(ctx, memory, hwnd);
    with_updown(ctx, hwnd, |u| {
        let value = u.value;
        if u.in_bounds(value) {
            (value, !read)
        } else {
            (u.clamp(value), true)
        }
    })
}

/// UDM_SETPOS: the value set (kept within the range) and shown in the
/// buddy; the old one, kept within the range.
fn set_pos(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, pos: i32) -> i32 {
    let old = with_updown(ctx, hwnd, |u| {
        let old = u.value;
        u.value = u.clamp(pos);
        u.clamp(old)
    });
    set_buddy_int(ctx, memory, hwnd);
    invalidate(ctx, hwnd);
    old
}

fn point(lparam: u32) -> (i32, i32) {
    ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32)
}

/// A light blue: an arrow under the pointer (UDS_HOTTRACK).
const HOT: u32 = 0xE5F1FB;
/// Paint the two arrow buttons (pressed, lit with UDS_HOTTRACK, grey when
/// disabled) and, beside an edit buddy, the buddy's border around them in
/// the buddy's own colours as they are now (the accent while it has the
/// focus in a themed program, #645), its field inside, so the two look
/// like one control.
fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let size = client_size(ctx, hwnd);
    let ud = with_updown(ctx, hwnd, |u| u.clone());
    let buddy = exists(ctx, ud.buddy);
    let disabled = !enabled(ctx, hwnd);
    let themed = crate::win32::uxtheme::draws_themed(ctx, hwnd);
    {
        let mut shared = ctx.shared.borrow_mut();
        let (edge, field) = user::client_edge_colours(&shared, ud.buddy);
        user::with_painter(&mut shared, hwnd, true, |p| {
            if has_buddy_border(&ud) {
                // The buddy's field, and its border's two lines along the
                // top, bottom and outer side.
                p.fill(Rect::new(0, 0, size.0, size.1), field);
                for (inset, colour) in [(0, edge), (1, field)] {
                    p.hline(0, size.0, inset, colour);
                    p.hline(0, size.0, size.1 - 1 - inset, colour);
                    if ud.style & UDS_ALIGNLEFT != 0 {
                        p.vline(inset, inset, size.1 - inset, colour);
                    } else {
                        p.vline(size.0 - 1 - inset, inset, size.1 - inset, colour);
                    }
                }
            } else {
                p.fill(Rect::new(0, 0, size.0, size.1), sys_color(15));
            }
            for arrow in [INCR, DECR] {
                let r = arrow_rect(&ud, buddy, size, arrow);
                let pressed = ud.flags & PRESSED != 0 && ud.flags & arrow != 0;
                if themed {
                    // The theme's SPNP_UP/DOWN (SPNP_UPHORZ/DOWNHORZ) in
                    // UPS_NORMAL, HOT, PRESSED or DISABLED: hot under the
                    // pointer whatever the style (#488).
                    let horz = ud.style & UDS_HORZ != 0;
                    let part = match (horz, arrow & INCR != 0) {
                        (false, true) => 1,
                        (false, false) => 2,
                        (true, true) => 3,
                        (true, false) => 4,
                    };
                    let state = if disabled {
                        4
                    } else if pressed {
                        3
                    } else if ud.flags & MOUSEIN != 0 && ud.flags & arrow != 0 {
                        2
                    } else {
                        1
                    };
                    crate::win32::uxtheme::draw::part(p, crate::win32::uxtheme::look::Class::Spin, part, state, r);
                    continue;
                }
                let hot = ud.style & UDS_HOTTRACK != 0 && ud.flags & MOUSEIN != 0 && ud.flags & arrow != 0;
                if hot && !pressed {
                    p.fill(r, HOT);
                }
                if pressed {
                    p.fill(r, sys_color(16));
                    p.sunken(r);
                } else {
                    p.raised_button(r);
                }
                let colour = if disabled { sys_color(17) } else { sys_color(18) };
                let (cx, cy) = (r.left + r.width() / 2, r.top + r.height() / 2);
                let horz = ud.style & UDS_HORZ != 0;
                // A small triangle: up or right for INCR.
                for i in 0..3 {
                    if horz {
                        let x = if arrow & INCR != 0 { cx - 1 + i } else { cx + 1 - i };
                        p.vline(x, cy - 2 + i, cy + 3 - i, colour);
                    } else {
                        let y = if arrow & INCR != 0 { cy - 1 + i } else { cy + 1 - i };
                        p.hline(cx - i, cx + i + 1, y, colour);
                    }
                }
            }
        });
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

/// CreateUpDownControl(style, x, y, cx, cy, parent, id, instance, buddy,
/// upper, lower, pos): the control made, its buddy, range and value set
/// (UDM_SETBUDDY, UDM_SETRANGE, UDM_SETPOS).
pub fn create_updown_control(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let params = user::CreateParams { class: "msctls_updown32".into(), style: args[0], x: args[1] as i32, y: args[2] as i32, width: args[3] as i32, height: args[4] as i32, parent: args[5], menu: args[6], instance: args[7], ..Default::default() };
    let hwnd = user::create_window(ctx, memory, params);
    if hwnd != 0 {
        user::send(ctx, memory, hwnd, UDM_SETBUDDY, args[8], 0);
        user::send(ctx, memory, hwnd, UDM_SETRANGE, 0, (args[9] & 0xFFFF) | (args[10] & 0xFFFF) << 16);
        user::send(ctx, memory, hwnd, UDM_SETPOS, 0, args[11] & 0xFFFF);
    }
    hwnd
}

#[cfg(test)]
mod range_high_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// #635: a step kept within the range, either way round, or round it
    /// with UDS_WRAP (Wine's UPDOWN_OffsetVal); out-of-range values made
    /// their nearer end.
    #[test]
    fn a_step_stays_within_the_range_or_wraps() {
        let mut ud = UpDown { min: 0, max: 10, value: 9, ..UpDown::default() };
        assert!(ud.offset(5));
        assert_eq!(ud.value, 10);
        assert!(!ud.offset(1), "at the top: no change");
        ud.style = UDS_WRAP;
        assert!(ud.offset(1));
        assert_eq!(ud.value, 0, "round to the bottom");
        assert!(ud.offset(-1));
        assert_eq!(ud.value, 10, "and back round");
        // The default range runs from 100 down to 0.
        let mut ud = UpDown::default();
        assert_eq!((ud.min, ud.max), (100, 0));
        assert!(ud.in_bounds(50) && !ud.in_bounds(101) && !ud.in_bounds(-1));
        assert_eq!((ud.clamp(-1), ud.clamp(101)), (0, 100));
        ud.value = 1;
        assert!(ud.offset(-5));
        assert_eq!(ud.value, 0);
        // Wine's test: a range of 1 (max) to 40 (min): 50 is 40, 0 is 1.
        let ud = UpDown { max: 1, min: 40, ..UpDown::default() };
        assert_eq!((ud.clamp(50), ud.clamp(0)), (40, 1));
    }

    /// #635: the buddy's text: thousands separators counted from its
    /// start (UDS_NOTHOUSANDS none), base 16 as 0x%04X; read back with
    /// them left out, "0x" in base 16, a sign, an empty text 0, anything
    /// after the digits (Wine's "21st") no value.
    #[test]
    fn a_buddys_text_shows_and_gives_the_value() {
        assert_eq!(format_value(50, 10, true, ','), "50");
        assert_eq!(format_value(1234567, 10, true, ','), "1,234,567");
        assert_eq!(format_value(1000, 10, false, ','), "1000");
        assert_eq!(format_value(-1000, 10, true, ','), "-1,000");
        assert_eq!(format_value(10, 16, true, ','), "0x000A");
        assert_eq!(format_value(-1, 16, true, ','), "0xFFFFFFFF");
        assert_eq!(parse_value("1,234", 10, ','), Some(1234));
        assert_eq!(parse_value("", 10, ','), Some(0));
        assert_eq!(parse_value(" -12", 10, ','), Some(-12));
        assert_eq!(parse_value("21st", 10, ','), None);
        assert_eq!(parse_value("0x000A", 16, ','), Some(10));
        assert_eq!(parse_value("ff", 16, ','), Some(255));
        assert_eq!(parse_value("-", 10, ','), None);
    }

    /// #635: the arrows' halves: the upper (or right) one steps up; beside
    /// an edit (UDS_ALIGNRIGHT) inside its border and apart from it.
    #[test]
    fn the_arrows_split_the_control() {
        let ud = UpDown::default();
        assert_eq!(arrow_rect(&ud, false, (16, 24), INCR), Rect::new(0, 0, 16, 12));
        assert_eq!(arrow_rect(&ud, false, (16, 24), DECR), Rect::new(0, 12, 16, 24));
        let horz = UpDown { style: UDS_HORZ, ..UpDown::default() };
        assert_eq!(arrow_rect(&horz, false, (32, 16), INCR), Rect::new(16, 0, 32, 16), "right: up");
        let beside = UpDown { style: UDS_ALIGNRIGHT, buddy_type: BuddyType::Edit, ..UpDown::default() };
        assert_eq!(arrow_rect(&beside, true, (18, 24), INCR), Rect::new(2, 2, 16, 12));
        assert_eq!(arrow_rect(&beside, true, (18, 24), DECR), Rect::new(2, 12, 16, 22));
    }

    #[test]
    fn nmupdown_is_laid_out_as_windows_does() {
        assert_eq!((NMUPDOWN.size(false), NMUPDOWN.size(true)), (20, 32));
    }

    /// #488: in a themed program each arrow is the theme's SPNP_UP /
    /// SPNP_DOWN in its state: the one under the pointer hot (whatever
    /// UDS_HOTTRACK), a pressed one pressed, all disabled with the
    /// control; unthemed the classic buttons.
    #[test]
    fn a_themed_up_down_draws_the_themes_arrows() {
        use crate::win32::uxtheme::look::{self, Class};
        let paint_with = |themed: bool, flags: u32, disabled: bool| {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let mut memory = crate::win32::nt6::testing::Sparse::new(4);
            let hwnd = 0x400;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "msctls_updown32".into(), width: 17, height: 40, visible: true, disabled, ..Default::default() });
            with_updown(&ctx, hwnd, |u| u.flags = flags);
            updown_proc(&ctx, &mut memory, hwnd, 0x000F, 0, 0);
            let surface = ctx.shared.borrow().gdi.surfaces[&hwnd].clone();
            let rects = with_updown(&ctx, hwnd, |u| u.clone());
            (surface, [arrow_rect(&rects, false, (17, 40), INCR), arrow_rect(&rects, false, (17, 40), DECR)])
        };
        let at = |s: &crate::win32::gfx::Surface, x: i32, y: i32| s.get(x, y).unwrap() & 0xFF_FFFF;
        let face = |state: i32| look::look(Class::Spin, 1, state).unwrap();
        let (s, [up, down]) = paint_with(true, MOUSEIN | INCR, false);
        assert_eq!(at(&s, up.left + 2, up.top + 2), face(2).fill.unwrap(), "the up arrow under the pointer: hot");
        assert_eq!(at(&s, up.left, up.top + 3), face(2).border.unwrap());
        assert_eq!(at(&s, down.left + 2, down.top + 2), face(1).fill.unwrap(), "the other: normal");
        assert_eq!(at(&s, down.left, down.top + 3), face(1).border.unwrap());
        let (s, [_, down]) = paint_with(true, PRESSED | DECR, false);
        assert_eq!(at(&s, down.left + 2, down.top + 2), face(3).fill.unwrap(), "pressed");
        let (s, [up, _]) = paint_with(true, 0, true);
        assert_eq!(at(&s, up.left + 2, up.top + 2), face(4).fill.unwrap(), "disabled");
        let (s, [up, _]) = paint_with(false, MOUSEIN | INCR, false);
        assert_eq!(at(&s, up.left, up.top + 3), crate::win32::gdi::sys_color(16), "unthemed: the classic outline");
    }

    /// A themed up-down beside its edit, 18 x 24 as WinForms' (the
    /// OtwForms test's): in every state (normal, hot, pressed, disabled)
    /// each half shows its arrow, a solid triangle in Windows' ink (black,
    /// #6D6D6D disabled, spin1080) standing out from the face. (#488 drew
    /// a grey chevron there that a dark-pixel count did not see.)
    #[test]
    fn a_themed_up_downs_arrows_show_in_every_state() {
        let paint_with = |flags: u32, disabled: bool| {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().uxtheme.themed = true;
            let mut memory = crate::win32::nt6::testing::Sparse::new(4);
            let (hwnd, edit) = (0x400, 0x404);
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: edit, class: "Edit".into(), width: 64, height: 24, visible: true, disabled, ..Default::default() });
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd, class: "msctls_updown32".into(), width: 18, height: 24, visible: true, disabled, ..Default::default() });
            drop(shared);
            with_updown(&ctx, hwnd, |u| {
                u.flags = flags;
                u.style = UDS_ALIGNRIGHT;
                u.buddy = edit;
                u.buddy_type = BuddyType::Edit;
            });
            updown_proc(&ctx, &mut memory, hwnd, 0x000F, 0, 0);
            let surface = ctx.shared.borrow().gdi.surfaces[&hwnd].clone();
            let ud = with_updown(&ctx, hwnd, |u| u.clone());
            (surface, [arrow_rect(&ud, true, (18, 24), INCR), arrow_rect(&ud, true, (18, 24), DECR)])
        };
        let level = |c: u32| ((c >> 16 & 0xFF) * 299 + (c >> 8 & 0xFF) * 587 + (c & 0xFF) * 114) / 1000;
        for (what, flags, disabled, ink) in [
            ("normal", 0, false, 0x000000),
            ("the upper one hot", MOUSEIN | INCR, false, 0x000000),
            ("the lower one hot", MOUSEIN | DECR, false, 0x000000),
            ("the upper one pressed", PRESSED | MOUSEIN | INCR, false, 0x000000),
            ("the lower one pressed", PRESSED | MOUSEIN | DECR, false, 0x000000),
            ("disabled", 0, true, 0x6D6D6D),
        ] {
            let (s, halves) = paint_with(flags, disabled);
            for (half, r) in ["upper", "lower"].into_iter().zip(halves) {
                let at = |x: i32, y: i32| s.get(x, y).unwrap() & 0xFF_FFFF;
                let glyph: Vec<(i32, i32)> = (r.top..r.bottom).flat_map(|y| (r.left..r.right).map(move |x| (x, y))).filter(|&(x, y)| at(x, y) == ink).collect();
                assert_eq!(glyph.len(), 9, "{what}: the {half} arrow");
                // Its tip and its base: up in the upper half, down in the
                // lower.
                let rows: Vec<i32> = glyph.iter().map(|p| p.1).collect();
                let (first, last) = (rows[0], rows[8]);
                let (tip, base) = if half == "upper" { (first, last) } else { (last, first) };
                assert_eq!((rows.iter().filter(|&&y| y == tip).count(), rows.iter().filter(|&&y| y == base).count()), (1, 5), "{what}: the {half} arrow points away from the other");
                let face = at(r.left + 2, r.top + r.height() / 2);
                assert!(level(face) - level(ink) > 0x60, "{what}: the {half} arrow {ink:06x} on {face:06x}");
            }
        }
    }
}
