//! COMCTL32's trackbar (msctls_trackbar32, TRACKBAR_CLASS, #916): a thumb
//! that slides along a channel between the ends of a range. The keys and
//! a press on the channel move it by a line or a page, the thumb is
//! dragged, the wheel steps it; the parent is told with WM_HSCROLL (or
//! WM_VSCROLL with TBS_VERT) and a TB_* code. Ticks mark positions
//! (TBS_AUTOTICKS: every one, thinned by TBM_SETTICFREQ; TBM_SETTIC: one
//! more), a selection range is shown in the channel
//! (TBS_ENABLESELRANGE), buddy windows are kept at its ends
//! (TBM_SETBUDDY) and a tooltip shows the position while the thumb is
//! dragged (TBS_TOOLTIPS).
//!
//! Everything here is measured on Windows (Server 2022 and 2025,
//! comctl32 version 5) with `scripts/windows-oracle/trackbar916.c` and
//! the MIRROR guest; the output is `testdata/trackbar916-windows.txt`,
//! which the tests replay line by line. What the measurements showed and
//! one would not guess:
//!
//! * the thumb is where the control last laid it out: TBM_SETPOS and the
//!   TBM_SETRANGE family with wParam FALSE change the position and leave
//!   the thumb's rectangle;
//! * the position is kept under the maximum first and over the minimum
//!   then, so a range the wrong way round leaves it at the minimum;
//! * the page size follows the range (a fifth of it) until
//!   TBM_SETPAGESIZE sets one, and again after TBM_SETPAGESIZE -1;
//! * with TBS_AUTOTICKS the ticks are every position inside the range,
//!   whatever the frequency: TBM_GETNUMTICS is their count divided by the
//!   frequency (and 2 for the ends), TBM_GETTIC indexes them all;
//! * TBM_GETCHANNELRECT of a vertical trackbar is the rectangle of a
//!   horizontal one of the same size along (x along, y across);
//! * a press on the channel pages once, again when the pointer moves and
//!   every 500 ms, while the pointer is still past the thumb on that side;
//! * the wheel moves by one position a notch whatever the line size, and
//!   says TB_THUMBPOSITION with no TB_ENDTRACK;
//! * a mirrored (WS_EX_LAYOUTRTL) trackbar turns Left and Right round and
//!   nothing else (its client area is mirrored as any window's).
//!
//! Version 6 lays the thumb out by the theme's part, 11 x 19 (#972; the
//! probe built with TRACK_V6, `testdata/trackbar916v6-windows.txt`,
//! which the layout, answer, key, press and buddy tests replay too).
//! Version 6's two differences in what the parent is told are kept: a
//! press on the thumb says nothing until it moves, and
//! TBS_NOTIFYBEFOREMOVE asks first (TRBN_THUMBPOSCHANGING; not for the
//! wheel).
//!
//! `scripts/windows-oracle/track982.c` (#982, `testdata/track982-windows.txt`
//! and `track982v6-windows.txt`) measured the rest: the tooltip's tool
//! (flags 63, its text asked of the trackbar, which passes the tooltip's
//! notifications on to its parent) and which NM_CUSTOMDRAW items a paint
//! announces (only those drawn anew since the last one).
//!
//! `scripts/windows-oracle/track1004.c` (#1004, `testdata/track1004-windows.txt`
//! and `track1004v6-windows.txt`) measured how it paints: the parent is
//! sent WM_CTLCOLORSTATIC at every paint (its brush unused), version 6's
//! TBS_TRANSPARENTBKGND asks the parent for its background
//! (WM_ERASEBKGND, WM_PRINTCLIENT, the viewport moved under the control),
//! WM_PRINTCLIENT and WM_PAINT with a DC draw the same picture into it
//! (the window stays invalid), the tooltip's NM_CUSTOMDRAW is passed on
//! to the parent, and version 6's thumb in each state. Version 6 draws
//! the theme's parts in the shapes Windows' theme has (pictures of
//! `trackbar916v6-windows.txt` and `track1004v6-windows.txt`, replayed
//! pixel by pixel as parts) in the colours of OTW's built-in visual
//! style.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    gdi::sys_color,
    gfx::{Rect, Rgb},
    user,
    x64::{Layout, View, F},
    ApiContext, GuestMemory, GuestMemoryAt,
};

mod tip;
mod paint;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod messages_tests;
#[cfg(test)]
mod tip_tests;
#[cfg(test)]
mod paint_tests;
#[cfg(test)]
mod rects_high_tests;
use self::{tip::*, paint::*};

pub const TBM_GETPOS: u32 = 0x0400;
pub const TBM_GETRANGEMIN: u32 = 0x0401;
pub const TBM_GETRANGEMAX: u32 = 0x0402;
pub const TBM_GETTIC: u32 = 0x0403;
pub const TBM_SETTIC: u32 = 0x0404;
pub const TBM_SETPOS: u32 = 0x0405;
pub const TBM_SETRANGE: u32 = 0x0406;
pub const TBM_SETRANGEMIN: u32 = 0x0407;
pub const TBM_SETRANGEMAX: u32 = 0x0408;
pub const TBM_CLEARTICS: u32 = 0x0409;
pub const TBM_SETSEL: u32 = 0x040A;
pub const TBM_SETSELSTART: u32 = 0x040B;
pub const TBM_SETSELEND: u32 = 0x040C;
pub const TBM_GETPTICS: u32 = 0x040E;
pub const TBM_GETTICPOS: u32 = 0x040F;
pub const TBM_GETNUMTICS: u32 = 0x0410;
pub const TBM_GETSELSTART: u32 = 0x0411;
pub const TBM_GETSELEND: u32 = 0x0412;
pub const TBM_CLEARSEL: u32 = 0x0413;
pub const TBM_SETTICFREQ: u32 = 0x0414;
pub const TBM_SETPAGESIZE: u32 = 0x0415;
pub const TBM_GETPAGESIZE: u32 = 0x0416;
pub const TBM_SETLINESIZE: u32 = 0x0417;
pub const TBM_GETLINESIZE: u32 = 0x0418;
pub const TBM_GETTHUMBRECT: u32 = 0x0419;
pub const TBM_GETCHANNELRECT: u32 = 0x041A;
pub const TBM_SETTHUMBLENGTH: u32 = 0x041B;
pub const TBM_GETTHUMBLENGTH: u32 = 0x041C;
pub const TBM_SETTOOLTIPS: u32 = 0x041D;
pub const TBM_GETTOOLTIPS: u32 = 0x041E;
pub const TBM_SETTIPSIDE: u32 = 0x041F;
pub const TBM_SETBUDDY: u32 = 0x0420;
pub const TBM_GETBUDDY: u32 = 0x0421;
pub const TBM_SETUNICODEFORMAT: u32 = 0x2005;
pub const TBM_GETUNICODEFORMAT: u32 = 0x2006;

pub const TBS_AUTOTICKS: u32 = 0x0001;
pub const TBS_VERT: u32 = 0x0002;
/// TBS_TOP, and TBS_LEFT of a vertical one: the ticks on that side.
pub const TBS_TOP: u32 = 0x0004;
pub const TBS_BOTH: u32 = 0x0008;
pub const TBS_NOTICKS: u32 = 0x0010;
pub const TBS_ENABLESELRANGE: u32 = 0x0020;
pub const TBS_FIXEDLENGTH: u32 = 0x0040;
pub const TBS_NOTHUMB: u32 = 0x0080;
pub const TBS_TOOLTIPS: u32 = 0x0100;
pub const TBS_REVERSED: u32 = 0x0200;
pub const TBS_DOWNISLEFT: u32 = 0x0400;
pub const TBS_NOTIFYBEFOREMOVE: u32 = 0x0800;
/// Version 6: the parent's background behind it (WM_ERASEBKGND and
/// WM_PRINTCLIENT, as DrawThemeParentBackground).
pub const TBS_TRANSPARENTBKGND: u32 = 0x1000;

/// WM_HSCROLL's and WM_VSCROLL's codes.
pub const TB_LINEUP: u32 = 0;
pub const TB_LINEDOWN: u32 = 1;
pub const TB_PAGEUP: u32 = 2;
pub const TB_PAGEDOWN: u32 = 3;
pub const TB_THUMBPOSITION: u32 = 4;
pub const TB_THUMBTRACK: u32 = 5;
pub const TB_TOP: u32 = 6;
pub const TB_BOTTOM: u32 = 7;
pub const TB_ENDTRACK: u32 = 8;

/// TBM_SETTIPSIDE's sides.
pub const TBTS_TOP: u32 = 0;
pub const TBTS_LEFT: u32 = 1;
pub const TBTS_BOTTOM: u32 = 2;
pub const TBTS_RIGHT: u32 = 3;

/// NM_CUSTOMDRAW's items.
pub const TBCD_TICS: u32 = 1;
pub const TBCD_THUMB: u32 = 2;
pub const TBCD_CHANNEL: u32 = 3;

pub const NM_RELEASEDCAPTURE: u32 = -16i32 as u32;
/// TRBN_THUMBPOSCHANGING (TRBN_FIRST - 1).
pub const TRBN_THUMBPOSCHANGING: u32 = -1502i32 as u32;

/// NMTRBTHUMBPOSCHANGING: NMHDR, dwPos, nReason.
pub const NMTRBTHUMBPOSCHANGING: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::D]);
/// NMHDR alone.
const NMHDR: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP]);

const WM_NOTIFY: u32 = 0x004E;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const WM_PRINTCLIENT: u32 = 0x0318;
const WM_HSCROLL: u32 = 0x0114;
const WM_VSCROLL: u32 = 0x0115;

const CDDS_PREPAINT: u32 = 1;
const CDDS_POSTPAINT: u32 = 2;
const CDDS_ITEMPREPAINT: u32 = 0x0001_0001;
const CDRF_SKIPDEFAULT: u32 = 0x4;
const CDRF_NOTIFYPOSTPAINT: u32 = 0x10;
const CDRF_NOTIFYITEMDRAW: u32 = 0x20;
const CDIS_FOCUS: u32 = 0x10;
const CDIS_SELECTED: u32 = 0x1;

/// The thumb's length when the control has room for it, and with a
/// selection range; the least one.
const THUMB_LENGTH: i32 = 22;
const THUMB_LENGTH_SEL: i32 = 24;
const THUMB_LENGTH_MIN: i32 = 4;
/// Version 6's thumb: the theme's part, 11 x 19.
const THUMB_LENGTH_V6: i32 = 19;
const THUMB_WIDTH_V6: i32 = 11;
/// The channel's height without a selection range.
const CHANNEL: i32 = 4;
/// Where the thumb starts across: with no ticks above it, with them.
const THUMB_TOP: i32 = 2;
const THUMB_TOP_TICKS: i32 = 10;
/// A buddy window's distance from the control.
const BUDDY_GAP: i32 = 2;
/// A held press on the channel pages again this often (ms).
const REPEAT: u32 = 500;
const TIMER_REPEAT: u64 = 1;
/// The most ticks TBS_AUTOTICKS makes (a range of millions would take
/// the memory of as many).
const AUTO_TICKS_MAX: i64 = 1 << 20;

/// What the mouse is doing with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Track {
    #[default]
    None,
    /// The thumb held: the pointer's distance along from its middle.
    Thumb(i32),
    /// The channel held on a side of the thumb: TB_PAGEUP or TB_PAGEDOWN.
    Page(u32),
}

/// A trackbar's state.
#[derive(Clone, Debug)]
pub struct Trackbar {
    /// Where WM_HSCROLL and the notifications go: its parent.
    pub notify: u32,
    pub style: u32,
    pub pos: i32,
    pub min: i32,
    pub max: i32,
    pub page: i32,
    /// TBM_SETPAGESIZE set one: the range no longer changes it.
    pub page_set: bool,
    pub line: i32,
    pub sel_start: i32,
    pub sel_end: i32,
    /// The ticks between the ends (None: no array yet, TBM_GETPTICS 0).
    pub tics: Option<Vec<i32>>,
    pub freq: i32,
    /// TBM_SETTHUMBLENGTH's length (TBS_FIXEDLENGTH).
    pub fixed: Option<i32>,
    /// Where the thumb starts along, as last laid out.
    pub thumb_at: i32,
    /// The buddies: [after (right or below), before (left or above)], as
    /// TBM_SETBUDDY's wParam counts them.
    pub buddies: [u32; 2],
    pub tip: u32,
    pub tip_side: u32,
    pub unicode: bool,
    pub track: Track,
    /// The pointer as the last mouse message said.
    pub mouse: (i32, i32),
    /// The wheel's turn not yet a notch.
    pub wheel: i32,
    /// TBM_GETPTICS' copy of the ticks in the program's memory.
    pub ptics: u32,
    /// Version 6 lays it out (a program with the manifest for it).
    pub themed: bool,
    /// What the next paint draws anew and announces in NM_CUSTOMDRAW
    /// (#982): `CLEAN`, `THUMB_DIRTY` (the channel and the thumb) or
    /// `ALL_DIRTY` (the ticks too).
    pub dirty: u8,
    /// The client area's size the last layout was made for.
    pub laid_size: (i32, i32),
    /// Version 6: the pointer is over the thumb (drawn hot).
    pub hot: bool,
}

/// Nothing changed since the last paint: Windows draws it again from its
/// own bitmap and announces no item.
pub const CLEAN: u8 = 0;
/// The thumb moved (or the control was enabled or disabled, version 5):
/// the channel and the thumb are drawn anew.
pub const THUMB_DIRTY: u8 = 1;
/// The ticks too: a new range, ticks, selection, size, style, focus or
/// colours.
pub const ALL_DIRTY: u8 = 2;

impl Default for Trackbar {
    fn default() -> Self {
        Self { notify: 0, style: 0, pos: 0, min: 0, max: 100, page: 20, page_set: false, line: 1, sel_start: 0, sel_end: 0, tics: None, freq: 1, fixed: None, thumb_at: 0, buddies: [0; 2], tip: 0, tip_side: 0, unicode: true, track: Track::None, mouse: (0, 0), wheel: 0, ptics: 0, themed: false, dirty: ALL_DIRTY, laid_size: (0, 0), hot: false }
    }
}

/// `a * b / c` rounded to the nearest, halves away from zero (MulDiv);
/// 0 for a division by nothing.
pub fn mul_div(a: i32, b: i32, c: i32) -> i32 {
    if c == 0 {
        return 0;
    }
    let (n, d) = (i64::from(a) * i64::from(b), i64::from(c));
    let q = (n.abs() + d.abs() / 2) / d.abs();
    (if (n < 0) != (d < 0) { -q } else { q }) as i32
}

/// Where the parts are, in a horizontal trackbar's terms (x along the
/// channel, y across it; a vertical one's are these turned round).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    /// The thumb's length (across the channel) and width (along it).
    pub length: i32,
    pub width: i32,
    /// Where the thumb starts across.
    pub top: i32,
    pub channel: Rect,
}

impl Geometry {
    /// The thumb's travel: how far its start goes from the channel's.
    pub fn travel(&self) -> i32 {
        self.channel.width() - self.width
    }

    /// Where the middle of a thumb at the range's start is.
    pub fn origin(&self) -> i32 {
        self.channel.left + self.width / 2
    }
}

/// Lay a trackbar out: `along` and `across` its client area's size along
/// and across the channel, `fixed` TBM_SETTHUMBLENGTH's length.
///
/// The thumb is 22 long (24 with a selection range) when the control is
/// at least that across, else what fits less 6, three quarters of that
/// with a selection range, 4 at least; about half as wide, an odd number.
/// The channel is inset by half the thumb and 3, 4 high (three quarters of
/// the thumb with a selection range), about the thumb's middle: a pixel
/// towards the thumb's flat end when ticks are on one side.
///
/// Version 6 (`themed`, #972: `trackbar916.c` built with TRACK_V6, run
/// 50483337421, `testdata/trackbar916v6-windows.txt`) sizes the thumb
/// by the theme's 11 x 19 part unless it is TBS_BOTH or of a fixed
/// length (those are version 5's): 19 long, with or without a selection
/// range, when the control is at least 26 across (23 with TBS_NOTICKS);
/// else what fits less 7 (less 4 with TBS_NOTICKS), and 19 again when
/// that is under 4. Its width is the length's share of 11 in 19,
/// rounded down, even ones too; the channel is inset by the width's
/// larger half and 2 at its start and its smaller half and 3 at its end.
pub fn geometry(style: u32, along: i32, across: i32, fixed: Option<i32>, themed: bool) -> Geometry {
    let sel = style & TBS_ENABLESELRANGE != 0;
    if themed && fixed.is_none() && style & TBS_BOTH == 0 {
        let fits = across - if style & TBS_NOTICKS != 0 { 4 } else { 7 };
        let length = if (THUMB_LENGTH_MIN..THUMB_LENGTH_V6).contains(&fits) { fits } else { THUMB_LENGTH_V6 };
        let width = length * THUMB_WIDTH_V6 / THUMB_LENGTH_V6;
        return lay_channel(style, along, length, width, width - width / 2 + 2, width / 2 + 3);
    }
    let (length, width) = match fixed {
        Some(length) if sel => (length, (length * 9 / 20) | 1),
        Some(length) => (length, (length / 2) | 1),
        None if sel && across >= THUMB_LENGTH_SEL => (THUMB_LENGTH_SEL, 11),
        None if sel => {
            let base = ((across - 6) * 3 / 4).max(THUMB_LENGTH_MIN);
            (base + i32::from(base >= 8), (base / 2) | 1)
        }
        None if across >= THUMB_LENGTH => (THUMB_LENGTH, 11),
        None => {
            let length = (across - 6).max(THUMB_LENGTH_MIN);
            (length, (length / 2) | 1)
        }
    };
    lay_channel(style, along, length, width, width / 2 + 3, width / 2 + 3)
}

/// The thumb's place across and the channel's for a thumb `length` long
/// and `width` wide, the channel inset `start` and `end` along.
fn lay_channel(style: u32, along: i32, length: i32, width: i32, start: i32, end: i32) -> Geometry {
    let sel = style & TBS_ENABLESELRANGE != 0;
    let height = if sel { 3 * (length / 4) } else { CHANNEL };
    let above = style & (TBS_TOP | TBS_BOTH) != 0 && style & TBS_NOTICKS == 0;
    let top = if above { THUMB_TOP_TICKS } else { THUMB_TOP };
    let nudge = if style & TBS_BOTH != 0 {
        0
    } else if style & TBS_TOP != 0 {
        1
    } else {
        -1
    };
    let channel_top = top + (length - height) / 2 + nudge;
    Geometry { length, width, top, channel: Rect::new(start, channel_top, along - end, channel_top + height) }
}

impl Trackbar {
    pub fn vertical(&self) -> bool {
        self.style & TBS_VERT != 0
    }

    /// The length TBS_FIXEDLENGTH starts with, and TBM_SETTHUMBLENGTH's.
    fn fixed_length(&self) -> Option<i32> {
        (self.style & TBS_FIXEDLENGTH != 0).then(|| self.fixed.unwrap_or(THUMB_LENGTH))
    }

    /// The layout in a client area of `size`.
    pub fn geometry(&self, size: (i32, i32)) -> Geometry {
        let (along, across) = if self.vertical() { (size.1, size.0) } else { size };
        geometry(self.style, along, across, self.fixed_length(), self.themed)
    }

    /// Where the middle of a thumb at `pos` is along the control.
    pub fn place_of(&self, g: &Geometry, pos: i32) -> i32 {
        g.origin() + mul_div(pos.wrapping_sub(self.min), g.travel(), self.max.wrapping_sub(self.min))
    }

    /// The position whose thumb has its middle nearest `place`, within
    /// the range.
    pub fn pos_at(&self, g: &Geometry, place: i32) -> i32 {
        if self.max <= self.min || g.travel() <= 0 {
            return self.pos;
        }
        let pos = i64::from(self.min) + i64::from(mul_div(place - g.origin(), self.max.wrapping_sub(self.min), g.travel()));
        pos.clamp(i64::from(self.min), i64::from(self.max)) as i32
    }

    /// Put the thumb where the position is.
    pub fn lay_out(&mut self, size: (i32, i32)) {
        let g = self.geometry(size);
        self.thumb_at = self.place_of(&g, self.pos) - g.width / 2;
    }

    /// The thumb's rectangle in the client area.
    pub fn thumb_rect(&self, size: (i32, i32)) -> Rect {
        let g = self.geometry(size);
        self.turned(Rect::new(self.thumb_at, g.top, self.thumb_at + g.width, g.top + g.length))
    }

    /// A rectangle given along and across as the client area has it.
    fn turned(&self, r: Rect) -> Rect {
        if self.vertical() {
            Rect::new(r.top, r.left, r.bottom, r.right)
        } else {
            r
        }
    }

    /// A client point as (along, across).
    fn along(&self, x: i32, y: i32) -> (i32, i32) {
        if self.vertical() {
            (y, x)
        } else {
            (x, y)
        }
    }

    /// A position kept in the range: under the maximum first, over the
    /// minimum then.
    pub fn clamp(&self, pos: i32) -> i32 {
        let pos = if pos > self.max { self.max } else { pos };
        if pos < self.min {
            self.min
        } else {
            pos
        }
    }

    /// What follows a new range: the position and the selection kept in
    /// it, the page a fifth of it unless one was set, TBS_AUTOTICKS'
    /// ticks at every position inside it.
    fn range_changed(&mut self) {
        self.pos = self.clamp(self.pos);
        if self.sel_start < self.min {
            self.sel_start = self.min;
        }
        if self.sel_end > self.max {
            self.sel_end = self.max;
        }
        if !self.page_set {
            self.page = ((i64::from(self.max) - i64::from(self.min)) / 5) as i32;
        }
        self.auto_ticks();
    }

    fn auto_ticks(&mut self) {
        if self.style & TBS_AUTOTICKS != 0 {
            let last = (i64::from(self.max) - 1).min(i64::from(self.min) + AUTO_TICKS_MAX);
            let tics: Vec<i32> = (i64::from(self.min) + 1..=last).map(|t| t as i32).collect();
            // A range with nothing inside it: no array (TBM_GETPTICS 0).
            self.tics = (!tics.is_empty()).then_some(tics);
        }
    }

    /// TBM_GETNUMTICS: none with TBS_NOTICKS; else the two ends and the
    /// ticks' count divided by the frequency.
    pub fn num_tics(&self) -> i32 {
        if self.style & TBS_NOTICKS != 0 {
            return 0;
        }
        let count = self.tics.as_ref().map_or(0, |t| t.len() as i32);
        2 + if self.freq != 0 { count / self.freq } else { 0 }
    }

    /// The ticks drawn between the ends: every `freq`th of the array.
    pub fn shown_tics(&self) -> Vec<i32> {
        match (&self.tics, self.freq) {
            (Some(tics), freq) if freq > 0 => tics.iter().skip(freq as usize - 1).step_by(freq as usize).copied().collect(),
            _ => Vec::new(),
        }
    }

    /// TBM_SETSEL and its kin (TBS_ENABLESELRANGE only).
    fn set_sel(&mut self, start: Option<i32>, end: Option<i32>) {
        if self.style & TBS_ENABLESELRANGE == 0 {
            return;
        }
        match (start, end) {
            (Some(start), Some(end)) => {
                self.sel_start = start.max(self.min);
                self.sel_end = end.min(self.max).max(self.sel_start);
            }
            (Some(start), None) => {
                self.sel_start = start;
                self.sel_end = self.sel_end.max(start);
            }
            (None, Some(end)) => {
                self.sel_end = end;
                self.sel_start = self.sel_start.min(end);
            }
            (None, None) => {}
        }
    }

    /// The part at a client point: the thumb, the channel before it
    /// (TB_PAGEUP) or after it (TB_PAGEDOWN), as far across as the thumb
    /// is and along as far as its middle goes. Nothing with TBS_NOTHUMB.
    pub fn hit(&self, size: (i32, i32), x: i32, y: i32) -> Track {
        if self.style & TBS_NOTHUMB != 0 {
            return Track::None;
        }
        let g = self.geometry(size);
        let (along, across) = self.along(x, y);
        if across < g.top || across >= g.top + g.length {
            return Track::None;
        }
        let middle = self.thumb_at + g.width / 2;
        if along >= self.thumb_at && along < self.thumb_at + g.width {
            Track::Thumb(along - middle)
        } else if along >= g.origin() && along < self.thumb_at {
            Track::Page(TB_PAGEUP)
        } else if along >= self.thumb_at + g.width && along < g.channel.right - g.width / 2 {
            Track::Page(TB_PAGEDOWN)
        } else {
            Track::None
        }
    }

    /// Where a TB_* code takes the position.
    pub fn moved(&self, code: u32) -> i32 {
        let pos = i64::from(self.pos);
        let to = match code {
            TB_LINEUP => pos - i64::from(self.line),
            TB_LINEDOWN => pos + i64::from(self.line),
            TB_PAGEUP => pos - i64::from(self.page),
            TB_PAGEDOWN => pos + i64::from(self.page),
            TB_TOP => i64::from(self.min),
            TB_BOTTOM => i64::from(self.max),
            _ => pos,
        };
        self.clamp(to.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
    }
}

/// The code of a key: the arrows a line, Page Up and Page Down a page,
/// Home and End the ends. TBS_DOWNISLEFT turns Up and Down and the page
/// keys round in a horizontal trackbar and Left and Right in a vertical
/// one; a mirrored one turns Left and Right round.
pub fn key_code(style: u32, mirrored: bool, vk: u32) -> Option<u32> {
    let vertical = style & TBS_VERT != 0;
    let down_is_left = style & TBS_DOWNISLEFT != 0;
    let turn = |code: u32, turned: bool| if turned { code ^ 1 } else { code };
    Some(match vk {
        // VK_LEFT, VK_RIGHT.
        0x25 => turn(TB_LINEUP, mirrored != (vertical && down_is_left)),
        0x27 => turn(TB_LINEDOWN, mirrored != (vertical && down_is_left)),
        // VK_UP, VK_DOWN.
        0x26 => turn(TB_LINEUP, !vertical && down_is_left),
        0x28 => turn(TB_LINEDOWN, !vertical && down_is_left),
        // VK_PRIOR, VK_NEXT.
        0x21 => turn(TB_PAGEUP, !vertical && down_is_left),
        0x22 => turn(TB_PAGEDOWN, !vertical && down_is_left),
        // VK_HOME, VK_END.
        0x24 => TB_TOP,
        0x23 => TB_BOTTOM,
        _ => return None,
    })
}

/// The side a tip is on when the style says nothing else: away from the
/// ticks.
fn default_tip_side(style: u32) -> u32 {
    let ticks_first = style & TBS_TOP != 0 && style & TBS_BOTH == 0;
    match (style & TBS_VERT != 0, ticks_first) {
        (false, false) => TBTS_TOP,
        (false, true) => TBTS_BOTTOM,
        (true, false) => TBTS_LEFT,
        (true, true) => TBTS_RIGHT,
    }
}

pub fn with_trackbar<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut Trackbar) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().trackbars.entry(hwnd).or_default())
}

pub fn is_trackbar(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.ext.find::<crate::win32::comctl32::Controls>().is_some_and(|c| c.trackbars.contains_key(&hwnd))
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
            ((window.width - l - r).max(0), (window.height - t - b).max(0))
        })
        .unwrap_or((0, 0))
}

fn invalidate(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

/// Lay the thumb out again.
fn relayout(ctx: &ApiContext, hwnd: u32) {
    let size = client_size(ctx, hwnd);
    with_trackbar(ctx, hwnd, |t| {
        t.lay_out(size);
        t.laid_size = size;
    });
}

/// Mark what the next paint draws anew (#982), no redraw asked for.
fn mark(ctx: &ApiContext, hwnd: u32, level: u8) {
    with_trackbar(ctx, hwnd, |t| t.dirty = t.dirty.max(level));
}

/// Redraw at the next WM_PAINT (#982, `track982.c`: TBM_SETTIC, WM_ENABLE,
/// the focus, a new size or style, WM_SYSCOLORCHANGE leave the control
/// invalid).
fn redraw_later(ctx: &ApiContext, hwnd: u32, level: u8) {
    mark(ctx, hwnd, level);
    invalidate(ctx, hwnd);
}

/// Redraw at once (#982, `track982.c`: after TBM_SETPOS, TBM_SETRANGE or
/// TBM_SETSEL with a redraw asked for, a key, the thumb pressed (version
/// 5) or dragged the control is valid again, a focus change before it
/// too, and the next paint announces no item).
fn redraw_now(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, level: u8) {
    redraw_later(ctx, hwnd, level);
    user::update_window(ctx, memory, hwnd);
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

fn enabled(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| !w.disabled)
}

fn mirrored(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(user::rtl::mirrored)
}

fn point(lparam: u32) -> (i32, i32) {
    ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32)
}

/// Tell the parent: WM_HSCROLL or WM_VSCROLL with a TB_* code, the
/// position in the high word for TB_THUMBTRACK and TB_THUMBPOSITION.
fn scroll(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32) {
    let (target, vertical, pos) = with_trackbar(ctx, hwnd, |t| (t.notify, t.vertical(), t.pos));
    if !exists(ctx, target) {
        return;
    }
    let high = if code == TB_THUMBTRACK || code == TB_THUMBPOSITION { (pos as u32 & 0xFFFF) << 16 } else { 0 };
    user::send(ctx, memory, target, if vertical { WM_VSCROLL } else { WM_HSCROLL }, code | high, hwnd);
}

/// Send the parent a notification: an NMHDR and `more` fields after it;
/// its answer.
fn notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, more: Option<(u32, u32)>) -> u32 {
    let target = with_trackbar(ctx, hwnd, |t| t.notify);
    if !exists(ctx, target) {
        return 0;
    }
    let id = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.id);
    let layout = if more.is_some() { &NMTRBTHUMBPOSCHANGING } else { &NMHDR };
    let size = layout.size(memory.ptr_size() == 8);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, layout, block);
    for (field, value) in [hwnd, id, code].into_iter().enumerate() {
        view.set(memory, field, value);
    }
    if let Some((pos, reason)) = more {
        view.set(memory, 4, pos);
        view.set(memory, 5, reason);
    }
    let result = user::send(ctx, memory, target, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    result
}

/// Move to `to`. For a `code` (a key's, a page's, the thumb's) version 6
/// asks the parent first with TBS_NOTIFYBEFOREMOVE, which may refuse (the
/// wheel's move does not ask, #982). Whether the position
/// changed.
fn move_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, to: i32, code: Option<u32>, now: bool) -> bool {
    let (pos, style) = with_trackbar(ctx, hwnd, |t| (t.pos, t.style));
    if to == pos {
        return false;
    }
    if let Some(code) = code {
        if style & TBS_NOTIFYBEFOREMOVE != 0 && crate::win32::uxtheme::themed(ctx) && notify(ctx, memory, hwnd, TRBN_THUMBPOSCHANGING, Some((to as u32, code))) != 0 {
            return false;
        }
    }
    with_trackbar(ctx, hwnd, |t| t.pos = to);
    relayout(ctx, hwnd);
    if now {
        redraw_now(ctx, memory, hwnd, THUMB_DIRTY);
    } else {
        redraw_later(ctx, hwnd, THUMB_DIRTY);
    }
    true
}

/// A key's or a page's step: the move, then the parent told the code
/// (also when nothing moved). A key's is drawn at once, a press on the
/// channel's at the next paint (#982: "the channel pressed: invalid").
fn step(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, now: bool) {
    let to = with_trackbar(ctx, hwnd, |t| t.moved(code));
    move_to(ctx, memory, hwnd, to, Some(code), now);
    scroll(ctx, memory, hwnd, code);
}

/// Page again while the pointer is still on the channel past the thumb
/// on the side that was pressed.
fn page_again(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let size = client_size(ctx, hwnd);
    let (track, at) = with_trackbar(ctx, hwnd, |t| (t.track, t.hit(size, t.mouse.0, t.mouse.1)));
    if let Track::Page(code) = track {
        if at == track {
            step(ctx, memory, hwnd, code, false);
        }
    }
}

/// The end of a press: the thumb let go says TB_THUMBPOSITION, any press
/// TB_ENDTRACK; the tip goes. Whether one was in progress.
fn end_track(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> bool {
    let track = with_trackbar(ctx, hwnd, |t| core::mem::take(&mut t.track));
    if track == Track::None {
        return false;
    }
    kill_timer(ctx, hwnd, TIMER_REPEAT);
    if ctx.shared.borrow().gui.capture == hwnd {
        ctx.shared.borrow_mut().gui.capture = 0;
    }
    if matches!(track, Track::Thumb(_)) {
        hide_tip(ctx, memory, hwnd);
        scroll(ctx, memory, hwnd, TB_THUMBPOSITION);
    }
    scroll(ctx, memory, hwnd, TB_ENDTRACK);
    redraw_now(ctx, memory, hwnd, THUMB_DIRTY);
    true
}

/// Version 6's hot thumb (`track1004.c`, "states": the pointer on the
/// thumb draws it in TUS_HOT), watched with TME_LEAVE.
fn set_hot(ctx: &ApiContext, hwnd: u32, hot: bool) {
    if with_trackbar(ctx, hwnd, |t| core::mem::replace(&mut t.hot, hot)) != hot {
        if hot {
            ctx.shared.borrow_mut().gui.mouse_leave = hwnd;
        }
        redraw_later(ctx, hwnd, THUMB_DIRTY);
    }
}

/// Put the buddies at the control's ends: the one before it 2 from its
/// left (above a vertical one), the one after it 2 from its right
/// (below), each centred on the channel's middle line. (A mirrored
/// trackbar's are where Windows puts them: the one "before" its own
/// width past the control's right, the one "after" from 2 before its
/// left, over the control.)
fn place_buddies(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let size = client_size(ctx, hwnd);
    let (buddies, vertical, g) = with_trackbar(ctx, hwnd, |t| (t.buddies, t.vertical(), t.geometry(size)));
    let Some((x, y, w, h)) = ctx.shared.borrow().gui.window(hwnd).map(|win| (win.x, win.y, win.width, win.height)) else { return };
    let flipped = mirrored(ctx, hwnd);
    let middle = (g.channel.top + g.channel.bottom) / 2;
    // The one before first: a window that is both ends up after it.
    for (before, buddy) in [(true, buddies[1]), (false, buddies[0])] {
        let Some((bw, bh)) = ctx.shared.borrow().gui.window(buddy).filter(|_| buddy != 0).map(|b| (b.width, b.height)) else { continue };
        let (bx, by) = match (vertical, before, flipped) {
            (false, true, false) => (x - BUDDY_GAP - bw, y + middle - bh / 2),
            (false, false, false) => (x + w + BUDDY_GAP, y + middle - bh / 2),
            (false, true, true) => (x + w + BUDDY_GAP + bw, y + middle - bh / 2),
            (false, false, true) => (x - BUDDY_GAP, y + middle - bh / 2),
            (true, true, _) => (x + middle - bw / 2, y - BUDDY_GAP - bh),
            (true, false, _) => (x + middle - bw / 2, y + h + BUDDY_GAP),
        };
        // SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE.
        user::set_window_pos(ctx, memory, buddy, 0, bx, by, 0, 0, 0x1 | 0x4 | 0x10);
    }
}

/// CREATESTRUCT: lpCreateParams, hInstance, hMenu, hwndParent, cy, cx, y,
/// x, style, lpszName, lpszClass, dwExStyle.
const CREATESTRUCT: Layout = Layout::new(&[F::P, F::P, F::P, F::P, F::D, F::D, F::D, F::D, F::D, F::P, F::P, F::D]);

/// The control's procedure.
pub fn trackbar_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    match msg {
        // WM_CREATE: the range 0 to 100, a page of 20, a line of 1; the
        // tooltip with TBS_TOOLTIPS.
        0x0001 => {
            let (parent, style) = {
                let shared = ctx.shared.borrow();
                let window = shared.gui.window(hwnd);
                let created = if lparam != 0 {
                    let view = View::new(memory, &CREATESTRUCT, lparam);
                    Some((view.get32(memory, 3), view.get32(memory, 8)))
                } else {
                    None
                };
                created.unwrap_or_else(|| window.map_or((0, 0), |w| (w.parent, user::full_style(w))))
            };
            let size = client_size(ctx, hwnd);
            let themed = crate::win32::uxtheme::themed(ctx);
            with_trackbar(ctx, hwnd, |t| {
                *t = Trackbar { notify: parent, style, themed, ..Trackbar::default() };
                t.tip_side = if style & TBS_TOOLTIPS != 0 { default_tip_side(style) } else { TBTS_TOP };
                t.lay_out(size);
                t.laid_size = size;
            });
            if style & TBS_TOOLTIPS != 0 {
                create_tip(ctx, memory, hwnd);
            }
            0
        }
        // WM_DESTROY: its tooltip goes with it (the buddies stay).
        0x0002 => {
            kill_timer(ctx, hwnd, TIMER_REPEAT);
            if ctx.shared.borrow().gui.capture == hwnd {
                ctx.shared.borrow_mut().gui.capture = 0;
            }
            let gone = ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().trackbars.remove(&hwnd);
            if let Some(t) = gone {
                if t.ptics != 0 {
                    user::free_scratch(ctx, t.ptics);
                }
                if exists(ctx, t.tip) {
                    user::destroy_window(ctx, memory, t.tip);
                }
            }
            0
        }
        // WM_SIZE: laid out in the new size, the buddies moved with it;
        // WM_MOVE: the buddies.
        user::WM_SIZE => {
            let resized = with_trackbar(ctx, hwnd, |t| t.laid_size) != client_size(ctx, hwnd);
            relayout(ctx, hwnd);
            if resized {
                redraw_later(ctx, hwnd, ALL_DIRTY);
            }
            place_buddies(ctx, memory, hwnd);
            0
        }
        0x0003 => {
            place_buddies(ctx, memory, hwnd);
            0
        }
        // WM_SETFOCUS, WM_KILLFOCUS, WM_SYSCOLORCHANGE, WM_SETTINGCHANGE:
        // all drawn anew; WM_ENABLE: the channel and the thumb (all in
        // version 6); WM_THEMECHANGED: all in version 6 (#982).
        0x0007 | 0x0008 | 0x0015 | 0x001A => {
            redraw_later(ctx, hwnd, ALL_DIRTY);
            if msg == 0x001A {
                user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
            } else {
                0
            }
        }
        0x000A => {
            redraw_later(ctx, hwnd, if crate::win32::uxtheme::themed(ctx) { ALL_DIRTY } else { THUMB_DIRTY });
            0
        }
        0x031A => {
            if crate::win32::uxtheme::themed(ctx) {
                redraw_later(ctx, hwnd, ALL_DIRTY);
            }
            0
        }
        // WM_STYLECHANGED: the style it goes by, laid out by it.
        0x007D => {
            // (The STYLESTRUCT whole, Round 20 of #2028.)
            let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            if wparam as i32 == -16 && at != 0 {
                let new = memory.read_u32_at(at + 4).unwrap_or(0);
                with_trackbar(ctx, hwnd, |t| t.style = new);
                relayout(ctx, hwnd);
                redraw_later(ctx, hwnd, ALL_DIRTY);
            }
            0
        }
        // WM_NOTIFY from its tooltip (#982).
        WM_NOTIFY if lparam != 0 => tip_notify(ctx, memory, hwnd, wparam, lparam).unwrap_or(0),
        // WM_NOTIFYFORMAT from its tooltip: Unicode (it is sent
        // TTN_GETDISPINFOW).
        0x0055 if wparam != 0 && wparam == with_trackbar(ctx, hwnd, |t| t.tip) => 2,
                // WM_GETDLGCODE: DLGC_WANTARROWS.
        0x0087 => 1,
        // WM_KEYDOWN: a step for the arrows, the page keys, Home and End
        // (not while disabled); WM_KEYUP of one of them: TB_ENDTRACK.
        0x0100 => {
            if !enabled(ctx, hwnd) {
                return 0;
            }
            let style = with_trackbar(ctx, hwnd, |t| t.style);
            if let Some(code) = key_code(style, mirrored(ctx, hwnd), wparam) {
                step(ctx, memory, hwnd, code, true);
            }
            0
        }
        0x0101 => {
            if enabled(ctx, hwnd) && key_code(0, false, wparam).is_some() {
                scroll(ctx, memory, hwnd, TB_ENDTRACK);
            }
            0
        }
        // WM_LBUTTONDOWN: the focus; on the thumb it is held (version 5
        // says TB_THUMBTRACK at once) and the tip shown; on the channel a
        // page towards the pointer, again every 500 ms.
        0x0201 => {
            if !enabled(ctx, hwnd) {
                return 0;
            }
            user::set_focus(ctx, memory, hwnd);
            let (x, y) = point(lparam);
            let size = client_size(ctx, hwnd);
            let at = with_trackbar(ctx, hwnd, |t| {
                t.mouse = (x, y);
                t.hit(size, x, y)
            });
            if at == Track::None {
                return 0;
            }
            ctx.shared.borrow_mut().gui.capture = hwnd;
            with_trackbar(ctx, hwnd, |t| t.track = at);
            match at {
                Track::Thumb(_) => {
                    // The tip shown first, then (version 5) TB_THUMBTRACK,
                    // then the tip put by the thumb (#982).
                    let themed = crate::win32::uxtheme::themed(ctx);
                    activate_tip(ctx, memory, hwnd);
                    if !themed {
                        scroll(ctx, memory, hwnd, TB_THUMBTRACK);
                    }
                    position_tip(ctx, memory, hwnd);
                    // Version 6 draws the thumb pressed (CDIS_SELECTED)
                    // at the next paint, all of it; version 5 at once.
                    if themed {
                        redraw_later(ctx, hwnd, ALL_DIRTY);
                    } else {
                        redraw_now(ctx, memory, hwnd, THUMB_DIRTY);
                    }
                }
                Track::Page(code) => {
                    step(ctx, memory, hwnd, code, false);
                    set_timer(ctx, memory, hwnd, TIMER_REPEAT, REPEAT);
                }
                Track::None => {}
            }
            0
        }
        // WM_MOUSEMOVE: the thumb follows the pointer from where it was
        // taken (TB_THUMBTRACK for each new position); a held channel
        // pages again.
        0x0200 => {
            let (x, y) = point(lparam);
            let size = client_size(ctx, hwnd);
            let (track, to) = with_trackbar(ctx, hwnd, |t| {
                t.mouse = (x, y);
                let to = match t.track {
                    Track::Thumb(offset) => t.pos_at(&t.geometry(size), t.along(x, y).0 - offset),
                    _ => t.pos,
                };
                (t.track, to)
            });
            if ctx.shared.borrow().gui.capture != hwnd {
                // Version 6: the thumb is hot while the pointer is on it.
                let over = crate::win32::uxtheme::themed(ctx) && enabled(ctx, hwnd) && with_trackbar(ctx, hwnd, |t| t.thumb_rect(size).contains(x, y));
                set_hot(ctx, hwnd, over);
                return 0;
            }
            match track {
                Track::Thumb(_) => {
                    if move_to(ctx, memory, hwnd, to, Some(TB_THUMBTRACK), true) {
                        scroll(ctx, memory, hwnd, TB_THUMBTRACK);
                        position_tip(ctx, memory, hwnd);
                    }
                }
                Track::Page(_) => page_again(ctx, memory, hwnd),
                Track::None => {}
            }
            0
        }
        // WM_TIMER: a held channel pages again.
        0x0113 => {
            if u64::from(wparam) == TIMER_REPEAT {
                if with_trackbar(ctx, hwnd, |t| matches!(t.track, Track::Page(_))) {
                    page_again(ctx, memory, hwnd);
                } else {
                    kill_timer(ctx, hwnd, TIMER_REPEAT);
                }
            }
            0
        }
        // WM_LBUTTONUP: the press ends, and the parent is told the mouse
        // is free (NM_RELEASEDCAPTURE).
        0x0202 => {
            if end_track(ctx, memory, hwnd) {
                notify(ctx, memory, hwnd, NM_RELEASEDCAPTURE, None);
            }
            0
        }
        // WM_CANCELMODE, WM_CAPTURECHANGED: the press ends.
        0x001F | 0x0215 => {
            end_track(ctx, memory, hwnd);
            0
        }
        // WM_MOUSEWHEEL: a position a notch (away: towards the start),
        // TB_THUMBPOSITION when it moved.
        0x020A => {
            let notches = with_trackbar(ctx, hwnd, |t| {
                t.wheel += i32::from((wparam >> 16) as i16);
                let notches = t.wheel / 120;
                t.wheel -= notches * 120;
                notches
            });
            let to = with_trackbar(ctx, hwnd, |t| t.clamp(t.pos.saturating_sub(notches)));
            if move_to(ctx, memory, hwnd, to, None, true) {
                scroll(ctx, memory, hwnd, TB_THUMBPOSITION);
            }
            0
        }
        // WM_PAINT (into wParam's DC when it is one, the window left
        // invalid), WM_PRINTCLIENT: the same picture (#1004).
        0x000F => {
            paint(ctx, memory, hwnd, (wparam != 0).then_some(wparam));
            0
        }
        WM_PRINTCLIENT => {
            if wparam != 0 {
                paint(ctx, memory, hwnd, Some(wparam));
            }
            0
        }
        0x0014 => 1,
        // WM_MOUSELEAVE: the thumb no longer hot.
        user::WM_MOUSELEAVE => {
            set_hot(ctx, hwnd, false);
            0
        }
        TBM_GETPOS => with_trackbar(ctx, hwnd, |t| t.pos) as u32,
        TBM_GETRANGEMIN => with_trackbar(ctx, hwnd, |t| t.min) as u32,
        TBM_GETRANGEMAX => with_trackbar(ctx, hwnd, |t| t.max) as u32,
        TBM_GETPAGESIZE => with_trackbar(ctx, hwnd, |t| t.page) as u32,
        TBM_GETLINESIZE => with_trackbar(ctx, hwnd, |t| t.line) as u32,
        TBM_GETSELSTART => with_trackbar(ctx, hwnd, |t| t.sel_start) as u32,
        TBM_GETSELEND => with_trackbar(ctx, hwnd, |t| t.sel_end) as u32,
        TBM_GETNUMTICS => with_trackbar(ctx, hwnd, |t| t.num_tics()) as u32,
        // TBM_SETPOS: kept in the range; the thumb moved only when
        // wParam says to redraw.
        TBM_SETPOS => {
            with_trackbar(ctx, hwnd, |t| t.pos = t.clamp(lparam as i32));
            if wparam != 0 {
                relayout(ctx, hwnd);
                redraw_now(ctx, memory, hwnd, THUMB_DIRTY);
            }
            0
        }
        // TBM_SETRANGE (MAKELONG(min, max), signed words),
        // TBM_SETRANGEMIN, TBM_SETRANGEMAX.
        TBM_SETRANGE | TBM_SETRANGEMIN | TBM_SETRANGEMAX => {
            with_trackbar(ctx, hwnd, |t| {
                match msg {
                    TBM_SETRANGE => {
                        t.min = i32::from(lparam as u16 as i16);
                        t.max = i32::from((lparam >> 16) as u16 as i16);
                    }
                    TBM_SETRANGEMIN => t.min = lparam as i32,
                    _ => t.max = lparam as i32,
                }
                t.range_changed();
            });
            if wparam != 0 {
                relayout(ctx, hwnd);
                redraw_now(ctx, memory, hwnd, ALL_DIRTY);
            } else {
                mark(ctx, hwnd, ALL_DIRTY);
            }
            0
        }
        // TBM_SETPAGESIZE: the old one; -1 the range's fifth again.
        TBM_SETPAGESIZE => with_trackbar(ctx, hwnd, |t| {
            let old = t.page;
            if lparam as i32 == -1 {
                t.page_set = false;
                t.page = ((i64::from(t.max) - i64::from(t.min)) / 5) as i32;
            } else {
                t.page_set = true;
                t.page = lparam as i32;
            }
            old
        }) as u32,
        TBM_SETLINESIZE => with_trackbar(ctx, hwnd, |t| core::mem::replace(&mut t.line, lparam as i32)) as u32,
        // TBM_SETSEL (MAKELONG(start, end)), TBM_SETSELSTART,
        // TBM_SETSELEND; TBM_CLEARSEL: -1 for both.
        TBM_SETSEL | TBM_SETSELSTART | TBM_SETSELEND | TBM_CLEARSEL => {
            with_trackbar(ctx, hwnd, |t| match msg {
                TBM_SETSEL => t.set_sel(Some(i32::from(lparam as u16 as i16)), Some(i32::from((lparam >> 16) as u16 as i16))),
                TBM_SETSELSTART => t.set_sel(Some(lparam as i32), None),
                TBM_SETSELEND => t.set_sel(None, Some(lparam as i32)),
                _ => {
                    t.sel_start = -1;
                    t.sel_end = -1;
                }
            });
            // (Without a redraw the next paint draws all anew, and only
            // with TBS_ENABLESELRANGE, #982.)
            if wparam != 0 {
                redraw_now(ctx, memory, hwnd, ALL_DIRTY);
            } else if with_trackbar(ctx, hwnd, |t| t.style) & TBS_ENABLESELRANGE != 0 {
                mark(ctx, hwnd, ALL_DIRTY);
            }
            0
        }
        // TBM_SETTIC: one more tick at a position in the range (1), else
        // 0.
        TBM_SETTIC => {
            let added = with_trackbar(ctx, hwnd, |t| {
                let at = lparam as i32;
                let inside = at >= t.min && at <= t.max;
                if inside {
                    t.tics.get_or_insert_with(Vec::new).push(at);
                }
                inside
            });
            redraw_later(ctx, hwnd, ALL_DIRTY);
            u32::from(added)
        }
        // TBM_GETTIC, TBM_GETTICPOS: a tick of the array and its place
        // along the control; -1 past them.
        TBM_GETTIC => with_trackbar(ctx, hwnd, |t| t.tics.as_ref().and_then(|tics| tics.get(wparam as usize).copied()).unwrap_or(-1)) as u32,
        TBM_GETTICPOS => {
            let size = client_size(ctx, hwnd);
            with_trackbar(ctx, hwnd, |t| t.tics.as_ref().and_then(|tics| tics.get(wparam as usize).copied()).map_or(-1, |tic| t.place_of(&t.geometry(size), tic))) as u32
        }
        // TBM_GETPTICS: the array in the program's memory (0: none).
        TBM_GETPTICS => {
            let (old, tics) = with_trackbar(ctx, hwnd, |t| (core::mem::take(&mut t.ptics), t.tics.clone()));
            if old != 0 {
                user::free_scratch(ctx, old);
            }
            let Some(tics) = tics else { return 0 };
            let block = user::scratch(ctx, (tics.len() as u32 * 4).max(4));
            if block != 0 {
                let bytes: Vec<u8> = tics.iter().flat_map(|t| t.to_le_bytes()).collect();
                let _ = memory.write_bytes(block, &bytes);
                with_trackbar(ctx, hwnd, |t| t.ptics = block);
            }
            block
        }
        TBM_CLEARTICS => {
            with_trackbar(ctx, hwnd, |t| t.tics = None);
            if wparam != 0 {
                relayout(ctx, hwnd);
                redraw_now(ctx, memory, hwnd, ALL_DIRTY);
            } else {
                mark(ctx, hwnd, ALL_DIRTY);
            }
            0
        }
        // TBM_SETTICFREQ: every wParam-th tick counts and is drawn; with
        // TBS_AUTOTICKS the ticks are made again.
        TBM_SETTICFREQ => {
            with_trackbar(ctx, hwnd, |t| {
                t.freq = wparam as i32;
                t.auto_ticks();
            });
            redraw_now(ctx, memory, hwnd, ALL_DIRTY);
            0
        }
        TBM_GETTHUMBRECT => {
            let size = client_size(ctx, hwnd);
            let rect = with_trackbar(ctx, hwnd, |t| t.thumb_rect(size));
            // (The RECT whole, as the program's SendMessage gives it: a
            // 64-bit program's may be above 4 GiB, #2028.)
            let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            let _ = crate::win32::gdi::write_rect_at(memory, at, rect);
            0
        }
        // TBM_GETCHANNELRECT: along and across, whichever way it lies.
        TBM_GETCHANNELRECT => {
            let size = client_size(ctx, hwnd);
            let rect = with_trackbar(ctx, hwnd, |t| t.geometry(size).channel);
            let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
            let _ = crate::win32::gdi::write_rect_at(memory, at, rect);
            0
        }
        // TBM_SETTHUMBLENGTH: with TBS_FIXEDLENGTH only, 4 at least.
        TBM_SETTHUMBLENGTH => {
            if with_trackbar(ctx, hwnd, |t| {
                let fixed = t.style & TBS_FIXEDLENGTH != 0;
                if fixed {
                    t.fixed = Some((wparam as i32).max(THUMB_LENGTH_MIN));
                }
                fixed
            }) {
                relayout(ctx, hwnd);
                redraw_now(ctx, memory, hwnd, ALL_DIRTY);
                place_buddies(ctx, memory, hwnd);
            }
            0
        }
        TBM_GETTHUMBLENGTH => {
            let size = client_size(ctx, hwnd);
            with_trackbar(ctx, hwnd, |t| t.geometry(size).length) as u32
        }
        TBM_GETTOOLTIPS => with_trackbar(ctx, hwnd, |t| t.tip),
        TBM_SETTOOLTIPS => {
            with_trackbar(ctx, hwnd, |t| t.tip = wparam);
            0
        }
        TBM_SETTIPSIDE => with_trackbar(ctx, hwnd, |t| core::mem::replace(&mut t.tip_side, wparam)),
        // TBM_SETBUDDY: lParam the window before it (wParam nonzero) or
        // after it, put there; the one it had.
        TBM_SETBUDDY => {
            let old = with_trackbar(ctx, hwnd, |t| core::mem::replace(&mut t.buddies[usize::from(wparam != 0)], lparam));
            place_buddies(ctx, memory, hwnd);
            old
        }
        TBM_GETBUDDY => with_trackbar(ctx, hwnd, |t| t.buddies[usize::from(wparam != 0)]),
        TBM_GETUNICODEFORMAT => with_trackbar(ctx, hwnd, |t| t.unicode) as u32,
        TBM_SETUNICODEFORMAT => with_trackbar(ctx, hwnd, |t| core::mem::replace(&mut t.unicode, wparam != 0)) as u32,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}
