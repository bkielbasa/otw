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
    ApiContext, GuestMemory,
};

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

/// TOOLINFO's fields here.
const TI_FLAGS: usize = 1;
const TI_HWND: usize = 2;
const TI_ID: usize = 3;
const TI_TEXT: usize = 6;
/// The tool's flags as Windows gives them (#982, `track982.c`: "flags
/// 63"): TTF_IDISHWND | TTF_CENTERTIP | TTF_TRACK | 0x40. Its text is
/// LPSTR_TEXTCALLBACK: the trackbar answers TTN_GETDISPINFOW with the
/// position and puts the tip itself when it is shown (TTN_SHOW).
pub const TIP_FLAGS: u32 = 0x1 | 0x2 | 0x20 | 0x40;

/// A TOOLINFO of the trackbar's tool (its text LPSTR_TEXTCALLBACK), for
/// `f`; the block is the program's memory for the call.
fn with_tool<R>(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, f: impl FnOnce(&mut dyn GuestMemory, u32) -> R) -> Option<R> {
    use crate::win32::tooltips::TOOLINFO;
    let x64 = memory.ptr_size() == 8;
    let size = TOOLINFO.size(x64);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return None;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, &TOOLINFO, block);
    for (field, value) in [(0, size), (TI_FLAGS, TIP_FLAGS), (TI_HWND, hwnd), (TI_ID, hwnd)] {
        view.set(memory, field, value);
    }
    view.set_wide(memory, TI_TEXT, if x64 { u64::MAX } else { u64::from(u32::MAX) });
    let result = f(memory, block);
    user::free_scratch(ctx, block);
    Some(result)
}

/// TBS_TOOLTIPS' tooltip: a popup owned by the trackbar's parent, with
/// the trackbar as its one tool.
fn create_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let owner = with_trackbar(ctx, hwnd, |t| t.notify);
    // WS_POPUP; WS_EX_TOPMOST | WS_EX_TOOLWINDOW.
    let params = user::CreateParams { ex_style: 0x88, class: "tooltips_class32".into(), style: 0x8000_0000, parent: owner, wide: true, ..Default::default() };
    let tip = user::create_window(ctx, memory, params);
    if tip == 0 {
        return;
    }
    with_trackbar(ctx, hwnd, |t| t.tip = tip);
    with_tool(ctx, memory, hwnd, |memory, ti| user::send(ctx, memory, tip, crate::win32::tooltips::TTM_ADDTOOLW, 0, ti));
}

/// Show the tip (TTM_TRACKACTIVATE): it asks for its text and is put by
/// the trackbar at TTN_SHOW.
fn activate_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let tip = with_trackbar(ctx, hwnd, |t| t.tip);
    if exists(ctx, tip) {
        with_tool(ctx, memory, hwnd, |memory, ti| user::send(ctx, memory, tip, crate::win32::tooltips::TTM_TRACKACTIVATE, 1, ti));
    }
}

/// The thumb moved: TTM_TRACKPOSITION at the middle of its edge on the
/// tip's side, a pixel outside the control ("TTM_TRACKPOSITION 0 at
/// 325,219" for a thumb whose middle is at 325 in a trackbar whose top is
/// at 220); the tooltip asks for the text again and is put at TTN_SHOW.
fn position_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let size = client_size(ctx, hwnd);
    let (tip, side, vertical, thumb) = with_trackbar(ctx, hwnd, |t| (t.tip, t.tip_side, t.vertical(), t.thumb_rect(size)));
    if !exists(ctx, tip) {
        return;
    }
    let (x, y) = if vertical {
        (if side == TBTS_RIGHT { size.0 } else { -1 }, (thumb.top + thumb.bottom) / 2)
    } else {
        ((thumb.left + thumb.right) / 2, if side == TBTS_BOTTOM { size.1 } else { -1 })
    };
    let (sx, sy) = user::rtl::client_to_screen(&ctx.shared.borrow().gui, hwnd, x, y);
    user::send(ctx, memory, tip, crate::win32::tooltips::TTM_TRACKPOSITION, 0, (sx as u32 & 0xFFFF) | (sy as u32 & 0xFFFF) << 16);
}

/// TTN_SHOW: the tip put beside the thumb, on the tip's side: outside the
/// control's edge there, its middle at the thumb's.
fn place_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let size = client_size(ctx, hwnd);
    let (tip, side, vertical, thumb) = with_trackbar(ctx, hwnd, |t| (t.tip, t.tip_side, t.vertical(), t.thumb_rect(size)));
    let Some((w, h)) = ctx.shared.borrow().gui.window(tip).map(|t| (t.width, t.height)) else { return };
    let (x, y) = if vertical {
        (if side == TBTS_RIGHT { size.0 } else { -w }, (thumb.top + thumb.bottom) / 2 - h / 2)
    } else {
        ((thumb.left + thumb.right) / 2 - w / 2, if side == TBTS_BOTTOM { size.1 } else { -h })
    };
    // The tip's left top on the screen: in a mirrored trackbar the client
    // point of its right.
    let flipped = mirrored(ctx, hwnd);
    let (sx, sy) = user::rtl::client_to_screen(&ctx.shared.borrow().gui, hwnd, if flipped { x + w } else { x }, y);
    // SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE.
    user::set_window_pos(ctx, memory, tip, 0, sx, sy, 0, 0, 0x1 | 0x4 | 0x10);
}

fn hide_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let tip = with_trackbar(ctx, hwnd, |t| t.tip);
    if exists(ctx, tip) {
        with_tool(ctx, memory, hwnd, |memory, ti| user::send(ctx, memory, tip, crate::win32::tooltips::TTM_TRACKACTIVATE, 0, ti));
    }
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

/// Its tooltip's notifications (#982, `track982.c`): TTN_GETDISPINFOW
/// answered with the position in szText ("lpszText szText \"50\""), then
/// passed on to the parent, which may write its own; TTN_SHOW puts the
/// tip, then goes on to the parent; TTN_POP goes on to it; so does the
/// tooltip's NM_CUSTOMDRAW (#1004, `track1004.c`, "tipdraw": the parent
/// gets it with wParam the trackbar, and whatever it answers the
/// trackbar answers 0). All answered 0. None from another window.
fn tip_notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, wparam: u32, lparam: u32) -> Option<u32> {
    use crate::win32::tooltips::{DISPINFO_W, DI_SZTEXT, DI_TEXT, TTN_GETDISPINFOW, TTN_POP, TTN_SHOW};
    let (tip, parent, pos) = with_trackbar(ctx, hwnd, |t| (t.tip, t.notify, t.pos));
    let view = View::new(memory, &NMHDR, lparam);
    let (from, code) = (view.get32(memory, 0), view.get32(memory, 2));
    if tip == 0 || from != tip || !matches!(code, TTN_GETDISPINFOW | TTN_SHOW | TTN_POP | crate::win32::header::NM_CUSTOMDRAW) {
        return None;
    }
    match code {
        TTN_GETDISPINFOW => {
            let info = View::new(memory, &DISPINFO_W, lparam);
            let text = info.at(DI_SZTEXT);
            let units: Vec<u8> = format!("{pos}").encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            let _ = memory.write_bytes(text, &units);
            info.set(memory, DI_TEXT, text);
        }
        TTN_SHOW => place_tip(ctx, memory, hwnd),
        _ => {}
    }
    if exists(ctx, parent) {
        user::send(ctx, memory, parent, WM_NOTIFY, wparam, lparam);
    }
    Some(0)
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
            if wparam as i32 == -16 && lparam != 0 {
                let new = memory.read_u32(lparam + 4).unwrap_or(0);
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
            let _ = crate::win32::gdi::write_rect(memory, lparam, rect);
            0
        }
        // TBM_GETCHANNELRECT: along and across, whichever way it lies.
        TBM_GETCHANNELRECT => {
            let size = client_size(ctx, hwnd);
            let rect = with_trackbar(ctx, hwnd, |t| t.geometry(size).channel);
            let _ = crate::win32::gdi::write_rect(memory, lparam, rect);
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

/// Send the parent NM_CUSTOMDRAW at `stage` for `item` with `rect`; its
/// answer (CDRF_*).
fn custom_draw(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, stage: u32, item: u32, rect: Rect, state: u32) -> u32 {
    use crate::win32::header::{NMCD_HDC, NMCD_ITEM, NMCD_RECT, NMCD_STAGE, NMCD_STATE, NMCUSTOMDRAW, NM_CUSTOMDRAW};
    let target = with_trackbar(ctx, hwnd, |t| t.notify);
    if !exists(ctx, target) {
        return 0;
    }
    let id = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.id);
    let size = NMCUSTOMDRAW.size(memory.ptr_size() == 8);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, &NMCUSTOMDRAW, block);
    for (field, value) in [(0, hwnd), (1, id), (2, NM_CUSTOMDRAW), (NMCD_STAGE, stage), (NMCD_HDC, hdc), (NMCD_ITEM, item), (NMCD_STATE, state)] {
        view.set(memory, field, value);
    }
    let _ = crate::win32::gdi::write_rect(memory, view.at(NMCD_RECT), rect);
    let result = user::send(ctx, memory, target, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    result
}

/// What is drawn where, in the client area's own terms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub channel: Rect,
    pub thumb: Rect,
    /// The selection's bar inside the channel.
    pub selection: Option<Rect>,
    /// The tick lines: each a rectangle one pixel wide.
    pub ticks: Vec<Rect>,
    /// The selection's ends: the small triangles by its ticks.
    pub marks: Vec<Rect>,
    /// The thumb points this way across (-1 up or left, 1 down or right,
    /// 0: a plain block).
    pub point: i32,
}

/// Where a trackbar's parts are drawn in a client area of `size`. The
/// ticks are 3 long (the two ends 4), a pixel from the thumb's end,
/// below it (right of a vertical one), above with TBS_TOP, both with
/// TBS_BOTH; the selection's ends are marked by small triangles there and
/// its bar fills the channel 3 inside its edges, between the two ticks.
pub fn picture(t: &Trackbar, size: (i32, i32)) -> Picture {
    let g = t.geometry(size);
    let thumb = Rect::new(t.thumb_at, g.top, t.thumb_at + g.width, g.top + g.length);
    let mut ticks = Vec::new();
    let mut marks = Vec::new();
    let both = t.style & TBS_BOTH != 0;
    let first = t.style & TBS_TOP != 0;
    if t.style & TBS_NOTICKS == 0 {
        let mut at: Vec<(i32, bool)> = vec![(t.min, true), (t.max, true)];
        at.extend(t.shown_tics().into_iter().map(|tic| (tic, false)));
        let sel = t.style & TBS_ENABLESELRANGE != 0 && t.sel_end >= t.sel_start && t.sel_start >= t.min && t.sel_end <= t.max;
        for (tic, end) in at {
            let x = t.place_of(&g, tic);
            let long = i32::from(end);
            if both || first {
                ticks.push(Rect::new(x, g.top - 4 - long, x + 1, g.top - 1));
            }
            if both || !first {
                ticks.push(Rect::new(x, thumb.bottom + 1, x + 1, thumb.bottom + 4 + long));
            }
        }
        if sel {
            // The triangles: a pixel wider each line away from the thumb.
            for (x, way) in [(t.place_of(&g, t.sel_start), -1), (t.place_of(&g, t.sel_end), 1)] {
                for i in 0..3 {
                    let (l, r) = if way < 0 { (x - i, x + 1) } else { (x, x + i + 1) };
                    if both || first {
                        marks.push(Rect::new(l, g.top - 2 - i, r, g.top - 1 - i));
                    }
                    if both || !first {
                        marks.push(Rect::new(l, thumb.bottom + 1 + i, r, thumb.bottom + 2 + i));
                    }
                }
            }
        }
    }
    let selection = (t.style & TBS_ENABLESELRANGE != 0 && t.sel_end > t.sel_start).then(|| Rect::new(t.place_of(&g, t.sel_start) + 1, g.channel.top + 3, t.place_of(&g, t.sel_end), g.channel.bottom - 3));
    let point = if both {
        0
    } else if first {
        -1
    } else {
        1
    };
    Picture { channel: t.turned(g.channel), thumb: t.turned(thumb), selection: selection.map(|r| t.turned(r)), ticks: ticks.into_iter().map(|r| t.turned(r)).collect(), marks: marks.into_iter().map(|r| t.turned(r)).collect(), point }
}

/// Drawing in a client area's own terms: `map` turns a client rectangle
/// into the surface's (the DC's mapping and mirroring).
pub struct Canvas<'a, 'b> {
    pub p: &'a mut user::Painter<'b>,
    pub map: &'a dyn Fn(Rect) -> Rect,
}

impl Canvas<'_, '_> {
    pub fn fill(&mut self, r: Rect, colour: Rgb) {
        if r.width() > 0 && r.height() > 0 {
            let d = (self.map)(r);
            self.p.fill(d, colour);
        }
    }

    fn pixel(&mut self, x: i32, y: i32, colour: Rgb) {
        self.fill(Rect::new(x, y, x + 1, y + 1), colour);
    }

    /// Change the pixel at (`x`, `y`) by what is there.
    fn change(&mut self, x: i32, y: i32, how: impl FnOnce(Rgb) -> Rgb) {
        let d = (self.map)(Rect::new(x, y, x + 1, y + 1));
        if let Some(under) = self.p.surface.get(d.left, d.top) {
            self.p.fill(d, how(under & 0xFF_FFFF));
        }
    }
}

/// Half one colour, half the other (rounded down).
pub fn half(a: Rgb, b: Rgb) -> Rgb {
    [16, 8, 0].iter().fold(0, |acc, &s| acc | (((a >> s & 0xFF) + (b >> s & 0xFF)) / 2) << s)
}

/// Draw on DC `hdc` in its client terms.
fn on_dc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, draw: impl FnOnce(&mut Canvas<'_, '_>)) {
    crate::win32::gdi::with_dc(ctx, memory, hdc, |target, dctx| {
        let mut p = user::Painter { surface: target.surface, clip: target.clip.clone(), ox: 0, oy: 0, mirror: None };
        let map = |r: Rect| dctx.rect(r.left, r.top, r.right, r.bottom);
        draw(&mut Canvas { p: &mut p, map: &map });
    });
}

/// TBS_TRANSPARENTBKGND (version 6, `track1004.c`, "background"): the
/// parent is sent WM_ERASEBKGND (lParam 0), then WM_PRINTCLIENT
/// (PRF_CLIENT), with the DC's viewport origin moved by the control's
/// place in the parent's client area (-10,-10 for a control at 10,10),
/// so the parent's picture lands under the control.
fn parent_background(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32) {
    const WM_PRINTCLIENT: u32 = 0x0318;
    const PRF_CLIENT: u32 = 0x4;
    let (parent, offset) = {
        let shared = ctx.shared.borrow();
        let Some(parent) = shared.gui.window(hwnd).map(|w| w.parent).filter(|&p| p != 0) else { return };
        let (cx, cy) = user::client_screen_origin(&shared.gui, hwnd);
        let (px, py) = user::client_screen_origin(&shared.gui, parent);
        (parent, (cx - px, cy - py))
    };
    let Some(saved) = ctx.shared.borrow().gdi.dcs.get(&hdc).map(|dc| dc.attrs.viewport_org) else { return };
    let set = |org: (i32, i32)| {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.viewport_org = org;
        }
    };
    set((saved.0 - offset.0, saved.1 - offset.1));
    user::send(ctx, memory, parent, user::WM_ERASEBKGND, hdc, 0);
    user::send(ctx, memory, parent, WM_PRINTCLIENT, hdc, PRF_CLIENT);
    set(saved);
}

/// Paint it, through BeginPaint (`given` None) or into a DC given with
/// WM_PAINT or WM_PRINTCLIENT (`track1004.c`, "print": the same pixels;
/// the window is left as invalid as it was). The parent is sent
/// WM_CTLCOLORSTATIC first (lParam the control; its brush is not used,
/// the background is COLOR_BTNFACE in both versions), then with
/// TBS_TRANSPARENTBKGND in version 6 asked for its own background, then
/// asked with NM_CUSTOMDRAW: CDDS_PREPAINT, then with CDRF_NOTIFYITEMDRAW
/// the ticks, the channel and the thumb, each of which it may draw itself;
/// CDDS_POSTPAINT when it asks for it.
///
/// Windows (#982, `track982.c`) draws from a bitmap of its own and asks
/// about the items it draws anew only: none when nothing changed since
/// the last paint, the channel and the thumb after a move, all three
/// after a change of range, ticks, selection, size, style, focus or
/// colours. CDDS_POSTPAINT carries the thumb's item and rectangle when
/// the thumb was drawn anew, else item 0 with no rectangle. Version 6
/// says CDIS_SELECTED of a thumb that is held.
fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, given: Option<u32>) {
    let ps = if given.is_none() { user::scratch(ctx, 80) } else { 0 };
    let hdc = match given {
        Some(hdc) => hdc,
        None => user::begin_paint(ctx, memory, hwnd, ps),
    };
    let size = client_size(ctx, hwnd);
    let t = with_trackbar(ctx, hwnd, |t| {
        let copy = t.clone();
        t.dirty = CLEAN;
        copy
    });
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
    let disabled = !enabled(ctx, hwnd);
    let pic = picture(&t, size);
    let nothing = Rect::new(0, 0, 0, 0);
    let thumb_state = if t.themed && matches!(t.track, Track::Thumb(_)) { CDIS_SELECTED } else { 0 };
    let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
    if exists(ctx, parent) {
        user::send(ctx, memory, parent, WM_CTLCOLORSTATIC, hdc, hwnd);
    }
    let look = Look { themed: t.themed, vertical: t.vertical(), disabled, focused, pressed: matches!(t.track, Track::Thumb(_)), hot: t.hot };
    if t.themed && t.style & TBS_TRANSPARENTBKGND != 0 {
        parent_background(ctx, memory, hwnd, hdc);
    } else {
        on_dc(ctx, memory, hdc, |c| c.fill(Rect::new(0, 0, size.0, size.1), sys_color(15)));
    }
    let answer = custom_draw(ctx, memory, hwnd, hdc, CDDS_PREPAINT, 0, nothing, if focused { CDIS_FOCUS } else { 0 });
    if answer & CDRF_SKIPDEFAULT == 0 {
        let items = answer & CDRF_NOTIFYITEMDRAW != 0;
        let anew = |item: u32| t.dirty == ALL_DIRTY || (t.dirty == THUMB_DIRTY && item != TBCD_TICS);
        let own = |memory: &mut dyn GuestMemory, item: u32, rect: Rect| {
            let state = if item == TBCD_THUMB { thumb_state } else { 0 };
            items && anew(item) && custom_draw(ctx, memory, hwnd, hdc, CDDS_ITEMPREPAINT, item, rect, state) & CDRF_SKIPDEFAULT != 0
        };
        if !own(memory, TBCD_TICS, nothing) {
            on_dc(ctx, memory, hdc, |c| draw_ticks(c, &pic, &look));
        }
        if !own(memory, TBCD_CHANNEL, pic.channel) {
            on_dc(ctx, memory, hdc, |c| draw_channel(c, &pic, &look));
        }
        if !own(memory, TBCD_THUMB, pic.thumb) && t.style & TBS_NOTHUMB == 0 {
            on_dc(ctx, memory, hdc, |c| draw_thumb(c, &pic, &look));
        }
        if focused {
            on_dc(ctx, memory, hdc, |c| draw_focus(c, size));
        }
        if answer & CDRF_NOTIFYPOSTPAINT != 0 {
            if anew(TBCD_THUMB) {
                custom_draw(ctx, memory, hwnd, hdc, CDDS_POSTPAINT, TBCD_THUMB, pic.thumb, thumb_state);
            } else {
                custom_draw(ctx, memory, hwnd, hdc, CDDS_POSTPAINT, 0, nothing, 0);
            }
        }
    }
    if given.is_none() {
        user::end_paint(ctx, hwnd, hdc);
        user::free_scratch(ctx, ps);
    }
}

/// How the parts are drawn.
#[derive(Clone, Copy, Debug, Default)]
pub struct Look {
    /// Version 6: the theme's parts (TKP_*).
    pub themed: bool,
    pub vertical: bool,
    pub disabled: bool,
    pub focused: bool,
    pub pressed: bool,
    pub hot: bool,
}

impl Look {
    /// A part's colour in the built-in visual style: its fill, else its
    /// outline.
    fn part(&self, part: i32, state: i32) -> (Rgb, Rgb) {
        use crate::win32::uxtheme::look::{look, Class};
        let Some(found) = look(Class::TrackBar, part, state) else { return (0, 0) };
        let fill = found.fill.or(found.border).unwrap_or(0);
        (fill, found.border.unwrap_or(fill))
    }

    /// TUS_NORMAL, TUS_HOT, TUS_PRESSED, TUS_FOCUSED, TUS_DISABLED.
    fn thumb_state(&self) -> i32 {
        if self.disabled {
            5
        } else if self.pressed {
            3
        } else if self.hot {
            2
        } else if self.focused {
            4
        } else {
            1
        }
    }
}

/// The ticks and the selection's triangles: version 5 in COLOR_BTNTEXT
/// (COLOR_BTNSHADOW disabled); version 6 the ticks in TKP_TICS's
/// (TKP_TICSVERT's) colour, disabled too, the triangles in
/// COLOR_BTNTEXT (`trackbar916v6-windows.txt`, `track1004v6.txt`).
pub fn draw_ticks(c: &mut Canvas<'_, '_>, pic: &Picture, look: &Look) {
    let plain = sys_color(if look.disabled && !look.themed { 16 } else { 18 });
    let ticks = if look.themed { look.part(if look.vertical { 10 } else { 9 }, 1).0 } else { plain };
    for tick in &pic.ticks {
        c.fill(*tick, ticks);
    }
    for mark in &pic.marks {
        c.fill(*mark, plain);
    }
}

/// The channel: version 5 sunken in COLOR_WINDOW; version 6 a square
/// ring in TKP_TRACK's (TKP_TRACKVERT's) outline round its fill, the same
/// disabled. The selection's bar in COLOR_HIGHLIGHT in both.
pub fn draw_channel(c: &mut Canvas<'_, '_>, pic: &Picture, look: &Look) {
    let r = pic.channel;
    if look.themed {
        let (fill, ring) = look.part(if look.vertical { 2 } else { 1 }, 1);
        c.fill(r, ring);
        c.fill(Rect::new(r.left + 1, r.top + 1, r.right - 1, r.bottom - 1), fill);
    } else {
        c.fill(r, sys_color(5));
        c.p.sunken((c.map)(r));
    }
    if let Some(sel) = pic.selection {
        c.fill(sel, sys_color(13));
    }
}

/// The dotted focus rectangle round the control: every other pixel of
/// its edge inverted, those whose x + y is odd (DrawFocusRect's; 0f0f0f
/// on f0f0f0 in `track1004.c`'s pictures, both versions).
pub fn draw_focus(c: &mut Canvas<'_, '_>, size: (i32, i32)) {
    let (w, h) = size;
    let mut dots: Vec<(i32, i32)> = (0..w).flat_map(|x| [(x, 0), (x, h - 1)]).collect();
    dots.extend((1..h - 1).flat_map(|y| [(0, y), (w - 1, y)]));
    dots.sort_unstable();
    dots.dedup();
    for (x, y) in dots {
        if (x + y) & 1 == 1 {
            c.change(x, y, |under| under ^ 0xFF_FFFF);
        }
    }
}

/// Version 6's thumb as the theme draws it (`trackbar916v6-windows.txt`
/// and `track1004v6.txt`): a pointed thumb (TKP_THUMBBOTTOM, TOP, LEFT,
/// RIGHT) 11 x 19, its last five lines towards the point 11, 9, 7, 5 and
/// 3 wide with their end pixels half the thumb's colour and half what is
/// under them, at most that size; with TBS_BOTH a block (TKP_THUMB,
/// TKP_THUMBVERT) a pixel shorter and narrower than the rectangle (10 x
/// 21 of 11 x 22, 23 of 24 with a selection range). Each in the middle
/// of the thumb's rectangle, rounded up and left (a TBS_FIXEDLENGTH thumb
/// 15 x 30 is drawn 11 x 19, 2 from its left and 5 from its top).
pub const THUMB_POINTED_V6: (i32, i32) = (THUMB_WIDTH_V6, THUMB_LENGTH_V6);

/// The thumb in its state: version 5 a raised block with a point, version
/// 6 the theme's part (see [`THUMB_POINTED_V6`]).
pub fn draw_thumb(c: &mut Canvas<'_, '_>, pic: &Picture, look: &Look) {
    if !look.themed {
        draw_thumb_v5(c, pic, look);
        return;
    }
    // Along and across: x along, y across.
    let r = if look.vertical { Rect::new(pic.thumb.top, pic.thumb.left, pic.thumb.bottom, pic.thumb.right) } else { pic.thumb };
    let (w, l) = if pic.point == 0 { (r.width() - 1, r.height() - 1) } else { (THUMB_POINTED_V6.0.min(r.width()), THUMB_POINTED_V6.1.min(r.height())) };
    let (left, top) = (r.left + (r.width() - w) / 2, r.top + (r.height() - l) / 2);
    let part = match (look.vertical, pic.point) {
        (false, 0) => 3,
        (false, 1) => 4,
        (false, _) => 5,
        (true, 0) => 6,
        (true, 1) => 8,
        (true, _) => 7,
    };
    let colour = look.part(part, look.thumb_state()).0;
    let taper = if pic.point == 0 { 0 } else { (w / 2).min(l) };
    let vertical = look.vertical;
    for line in 0..l {
        // How far from the point this line is (the point's line 0).
        let from_point = match pic.point {
            1 => l - 1 - line,
            -1 => line,
            _ => l,
        };
        let inset = if from_point < taper { taper - 1 - from_point } else { 0 };
        let tapered = from_point < taper;
        let (x0, x1) = (left + inset, left + w - inset);
        let y = top + line;
        let at = |x: i32| if vertical { (y, x) } else { (x, y) };
        if tapered {
            for x in [x0, x1 - 1] {
                let (px, py) = at(x);
                c.change(px, py, |under| half(colour, under));
            }
            for x in x0 + 1..x1 - 1 {
                let (px, py) = at(x);
                c.pixel(px, py, colour);
            }
        } else {
            let row = if vertical { Rect::new(y, x0, y + 1, x1) } else { Rect::new(x0, y, x1, y + 1) };
            c.fill(row, colour);
        }
    }
}

/// Version 5's thumb: a block, with a point half its width long at the
/// end the ticks are on; an outline round its face, darker while it is
/// held.
fn draw_thumb_v5(c: &mut Canvas<'_, '_>, pic: &Picture, look: &Look) {
    let vertical = look.vertical;
    // Along and across again: the thumb's lines run along.
    let r = if vertical { Rect::new(pic.thumb.top, pic.thumb.left, pic.thumb.bottom, pic.thumb.right) } else { pic.thumb };
    let tip = if pic.point == 0 { 0 } else { r.width() / 2 };
    let face = sys_color(if look.pressed { 22 } else { 15 });
    let edge = sys_color(if look.disabled { 16 } else { 21 });
    // Each line across: how much narrower it is than the block.
    let narrow = |line: i32| -> i32 {
        let from_end = if pic.point > 0 { r.bottom - 1 - line } else { line - r.top };
        if pic.point != 0 && from_end < tip {
            tip - from_end
        } else {
            0
        }
    };
    let mut put = |along0: i32, along1: i32, across: i32, colour| {
        if vertical {
            c.fill(Rect::new(across, along0, across + 1, along1), colour);
        } else {
            c.fill(Rect::new(along0, across, along1, across + 1), colour);
        }
    };
    for line in r.top..r.bottom {
        let n = narrow(line);
        let (l, e) = (r.left + n, r.right - n);
        if e <= l {
            continue;
        }
        let ends = line == r.top || line == r.bottom - 1;
        put(l, e, line, edge);
        if !ends && e - l > 2 {
            // The line before or after is narrower: its end shows as edge.
            let inner = n.max(narrow(line - 1)).max(narrow(line + 1));
            let (il, ie) = (r.left + inner + 1, r.right - inner - 1);
            if ie > il {
                put(il, ie, line, face);
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::nt6::testing::Sparse;

    /// What Windows Server 2025's comctl32 5 answered
    /// (scripts/windows-oracle/trackbar916.c, run 50483337421).
    const ORACLE: &str = include_str!("testdata/trackbar916-windows.txt");
    const ORACLE_V6: &str = include_str!("testdata/trackbar916v6-windows.txt");

    const PARENT_PROC: u32 = 0x40_9000;
    const PARENT: u32 = 0x100;
    const PROCS: [(u32, &str); 3] = [(0x7000_0300, "OTW_TrackbarProc"), (0x7000_0304, "OTW_TooltipProc"), (0x7000_0308, "OTW_StaticProc")];
    const BUF: u32 = 0x5_0000;

    /// The memory of a program whose window (`PARENT`) holds the
    /// trackbar: its procedure writes what it is sent down as the probe
    /// does.
    struct Parent {
        memory: Sparse,
        ctx: ApiContext,
        log: Vec<String>,
        /// NM_CUSTOMDRAW's answer at CDDS_PREPAINT, and the items whose
        /// CDDS_ITEMPREPAINT is answered CDRF_SKIPDEFAULT.
        draw: u32,
        skip: Vec<u32>,
        /// TRBN_THUMBPOSCHANGING's answer.
        refuse: bool,
        /// NM_CUSTOMDRAW written down (as the probe's `draw_log`).
        draws: bool,
        /// The text a parent writes in TTN_GETDISPINFOW (#982).
        own_text: Option<&'static str>,
        /// What the parent is sent while painting written down as
        /// `track1004.c` writes it (#1004).
        messages: bool,
        /// WM_PRINTCLIENT painted as `track1004.c`'s parent paints it:
        /// blue left of x 110 of its client area, yellow right of it.
        own_background: bool,
        /// The answer to its tooltip's NM_CUSTOMDRAW.
        tip_answer: u32,
    }

    impl Parent {
        fn take(&mut self) -> Vec<String> {
            core::mem::take(&mut self.log)
        }
    }

    impl GuestMemory for Parent {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            assert_eq!(func, PARENT_PROC);
            let (msg, wparam, lparam) = (args[1], args[2], args[3]);
            let ctx = self.ctx.clone();
            if self.messages && matches!(msg, WM_CTLCOLORSTATIC | 0x0014 | WM_PRINTCLIENT) {
                let name = match msg {
                    WM_CTLCOLORSTATIC => "WM_CTLCOLORSTATIC",
                    0x0014 => "WM_ERASEBKGND",
                    _ => "WM_PRINTCLIENT",
                };
                let org = ctx.shared.borrow().gdi.dcs.get(&wparam).map(|dc| dc.attrs.viewport_org).unwrap();
                let lparam = match msg {
                    WM_PRINTCLIENT => format!("{lparam:x}"),
                    _ if is_trackbar(&ctx, lparam) => "the trackbar".into(),
                    _ => format!("{lparam}"),
                };
                // (Windows passes a DC of its own bitmap; OTW the DC it
                // paints on, the given one too.)
                self.log.push(format!("the parent: {name}, wParam a DC (viewport origin {},{}), lParam {lparam}", org.0, org.1));
            }
            if msg == WM_PRINTCLIENT && self.own_background {
                crate::win32::gdi::with_dc(&ctx, self, wparam, |target, dctx| {
                    for (r, colour) in [(dctx.rect(0, 0, 110, 400), 0x0000FF), (dctx.rect(110, 0, 500, 400), 0xFFFF00)] {
                        target.fill_rect(r, &crate::win32::gfx::Fill::Solid(colour), crate::win32::gfx::R2_COPYPEN, (0, 0), dctx.mono);
                    }
                });
                return Some(0);
            }
            match msg {
                WM_HSCROLL | WM_VSCROLL => {
                    let from = if is_trackbar(&ctx, lparam) { "it".to_string() } else { format!("{lparam:x}") };
                    let pos = with_trackbar(&ctx, lparam, |t| t.pos);
                    self.log.push(format!("{} code {} pos {} from {from}, TBM_GETPOS {pos}", if msg == WM_HSCROLL { "WM_HSCROLL" } else { "WM_VSCROLL" }, wparam & 0xFFFF, wparam >> 16));
                    Some(0)
                }
                WM_NOTIFY => {
                    let header = View::new(&self.memory, &NMHDR, lparam);
                    let (from, code) = (header.get32(self, 0), header.get32(self, 2));
                    if !is_trackbar(&ctx, from) {
                        // Its tooltip's, passed on by the trackbar (#982).
                        use crate::win32::tooltips::{DISPINFO_W, DI_SZTEXT, DI_TEXT, TTN_GETDISPINFOW};
                        if ctx.shared.borrow().gui.window(from).is_some_and(|w| w.class == "tooltips_class32") {
                            let by = if is_trackbar(&ctx, wparam) { "the trackbar" } else { "another" };
                            let mut line = format!("WM_NOTIFY {} from the tooltip, wParam {by}", code as i32);
                            if code == TTN_GETDISPINFOW {
                                let view = View::new(&self.memory, &DISPINFO_W, lparam);
                                let (text, sz) = (view.get32(self, DI_TEXT), view.at(DI_SZTEXT));
                                let units: Vec<u16> = self.memory.read_bytes(sz, 160).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
                                line += &format!(", lpszText {} \"{}\"", if text == sz { "szText" } else { "another" }, String::from_utf16_lossy(&units));
                                if let Some(own) = self.own_text {
                                    let bytes: Vec<u8> = own.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                                    self.memory.write_bytes(sz, &bytes);
                                }
                            }
                            self.log.push(line);
                            if code == crate::win32::header::NM_CUSTOMDRAW {
                                return Some(self.tip_answer);
                            }
                        }
                        return Some(0);
                    }
                    match code {
                        NM_RELEASEDCAPTURE => {
                            self.log.push("NM_RELEASEDCAPTURE".into());
                            Some(0)
                        }
                        TRBN_THUMBPOSCHANGING => {
                            let view = View::new(&self.memory, &NMTRBTHUMBPOSCHANGING, lparam);
                            let pos = with_trackbar(&ctx, from, |t| t.pos);
                            let (to, reason) = (view.get32(self, 4) as i32, view.get32(self, 5));
                            self.log.push(format!("TRBN_THUMBPOSCHANGING pos {to} reason {reason}, TBM_GETPOS {pos}{}", if self.refuse { " (refused)" } else { "" }));
                            Some(u32::from(self.refuse))
                        }
                        crate::win32::header::NM_CUSTOMDRAW => {
                            use crate::win32::header::{NMCD_ITEM, NMCD_RECT, NMCD_STAGE, NMCD_STATE, NMCUSTOMDRAW};
                            let view = View::new(&self.memory, &NMCUSTOMDRAW, lparam);
                            let stage = view.get32(self, NMCD_STAGE);
                            let item = view.get32(self, NMCD_ITEM);
                            let r = crate::win32::gdi::read_rect(self, view.at(NMCD_RECT)).unwrap();
                            let name = match stage {
                                CDDS_PREPAINT => "PREPAINT",
                                CDDS_POSTPAINT => "POSTPAINT",
                                CDDS_ITEMPREPAINT => "ITEMPREPAINT",
                                _ => "?",
                            };
                            let state = view.get32(self, NMCD_STATE);
                            if self.draws {
                                self.log.push(format!("NM_CUSTOMDRAW {name} item {item} rc {} {} {} {} state {state:x}", r.left, r.top, r.right, r.bottom));
                            }
                            if self.messages {
                                self.log.push(format!("the parent: NM_CUSTOMDRAW {name} item {item} hdc a DC"));
                            }
                            Some(match stage {
                                CDDS_PREPAINT => self.draw,
                                CDDS_ITEMPREPAINT if self.skip.contains(&item) => CDRF_SKIPDEFAULT,
                                _ => 0,
                            })
                        }
                        other => panic!("a notification {}", other as i32),
                    }
                }
                _ => Some(0),
            }
        }
    }

    fn program(themed: bool) -> (ApiContext, Parent) {
        let ctx = ApiContext {
            builtin: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            procs: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            ..ApiContext::default()
        };
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.screen = (1024, 768);
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, width: 400, height: 300, visible: true, class: "Program".into(), ..Default::default() });
            shared.gui.active_hwnd = PARENT;
            shared.uxtheme.themed = themed;
        }
        let parent = Parent { memory: Sparse::new(4), ctx: ctx.clone(), log: Vec::new(), draw: 0, skip: Vec::new(), refuse: false, draws: false, own_text: None, messages: false, own_background: false, tip_answer: 0 };
        (ctx, parent)
    }

    fn track_at(ctx: &ApiContext, m: &mut Parent, ex_style: u32, style: u32, at: (i32, i32), size: (i32, i32)) -> u32 {
        let params = user::CreateParams { ex_style, class: "msctls_trackbar32".into(), style: 0x5000_0000 | style, parent: PARENT, x: at.0, y: at.1, width: size.0, height: size.1, menu: 7, ..Default::default() };
        let hwnd = user::create_window(ctx, m, params);
        assert_ne!(hwnd, 0, "the class is registered");
        hwnd
    }

    /// A program with one trackbar at (10, 10).
    fn track(ex_style: u32, style: u32, size: (i32, i32)) -> (ApiContext, Parent, u32) {
        track_in(false, ex_style, style, size)
    }

    /// The same in a program with comctl32 version 6 (`themed`) or 5.
    fn track_in(themed: bool, ex_style: u32, style: u32, size: (i32, i32)) -> (ApiContext, Parent, u32) {
        let (ctx, mut m) = program(themed);
        let hwnd = track_at(&ctx, &mut m, ex_style, style, (10, 10), size);
        (ctx, m, hwnd)
    }

    fn send(ctx: &ApiContext, m: &mut Parent, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> i32 {
        user::send(ctx, m, hwnd, msg, wparam, lparam) as i32
    }

    fn at(x: i32, y: i32) -> u32 {
        (x as u32 & 0xFFFF) | (y as u32 & 0xFFFF) << 16
    }

    /// A point along and across as the control's client area has it.
    fn along(style: u32, a: i32, c: i32) -> u32 {
        if style & TBS_VERT != 0 {
            at(c, a)
        } else {
            at(a, c)
        }
    }

    fn rect_of(ctx: &ApiContext, m: &mut Parent, hwnd: u32, msg: u32) -> Rect {
        send(ctx, m, hwnd, msg, 0, BUF);
        crate::win32::gdi::read_rect(m, BUF).unwrap()
    }

    /// The state as the probe prints it: "pos P range A..B page P line L
    /// sel S..E thumb l t r b channel l t r b len N tics N: v@x ...
    /// ptics: v ...".
    fn state(ctx: &ApiContext, m: &mut Parent, hwnd: u32) -> String {
        let thumb = rect_of(ctx, m, hwnd, TBM_GETTHUMBRECT);
        let channel = rect_of(ctx, m, hwnd, TBM_GETCHANNELRECT);
        let get = |m: &mut Parent, msg: u32, wparam: u32| send(ctx, m, hwnd, msg, wparam, 0);
        let n = get(m, TBM_GETNUMTICS, 0);
        let mut text = format!(
            "pos {} range {}..{} page {} line {} sel {}..{} thumb {} {} {} {} channel {} {} {} {} len {} tics {n}:",
            get(m, TBM_GETPOS, 0),
            get(m, TBM_GETRANGEMIN, 0),
            get(m, TBM_GETRANGEMAX, 0),
            get(m, TBM_GETPAGESIZE, 0),
            get(m, TBM_GETLINESIZE, 0),
            get(m, TBM_GETSELSTART, 0),
            get(m, TBM_GETSELEND, 0),
            thumb.left,
            thumb.top,
            thumb.right,
            thumb.bottom,
            channel.left,
            channel.top,
            channel.right,
            channel.bottom,
            get(m, TBM_GETTHUMBLENGTH, 0),
        );
        for i in 0..(n - 1).clamp(0, 12) {
            text += &format!(" {}@{}", get(m, TBM_GETTIC, i as u32), get(m, TBM_GETTICPOS, i as u32));
        }
        text += " ptics:";
        let ptics = get(m, TBM_GETPTICS, 0) as u32;
        if ptics == 0 {
            text += " none";
        } else {
            for i in 0..(n - 2).clamp(0, 12) {
                text += &format!(" {}", m.read_u32(ptics + 4 * i as u32).unwrap() as i32);
            }
        }
        text
    }

    /// The lines of the probe's section `name` (up to the next section).
    fn section(name: &str) -> Vec<&'static str> {
        section_of(ORACLE, name)
    }

    /// The same of the probe's output `text`.
    fn section_of(text: &'static str, name: &str) -> Vec<&'static str> {
        text.lines().skip_while(|l| !(l.starts_with(name) && !l.starts_with(' '))).skip(1).take_while(|l| l.starts_with(' ') || l.is_empty()).collect()
    }

    fn hex(text: &str) -> u32 {
        u32::from_str_radix(text, 16).unwrap()
    }

    fn number(text: &str) -> i32 {
        text.parse().unwrap_or_else(|_| panic!("a number: {text:?}"))
    }

    /// "… style S … size W H …": the fields after the words.
    fn after<'a>(line: &'a str, word: &str) -> Vec<&'a str> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let at = words.iter().position(|w| *w == word).unwrap_or_else(|| panic!("{word} in {line}"));
        words[at + 1..].iter().map(|w| w.trim_end_matches([':', ';', ','])).collect()
    }

    fn message(name: &str) -> u32 {
        match name {
            "TBM_GETPOS" => TBM_GETPOS,
            "TBM_GETRANGEMIN" => TBM_GETRANGEMIN,
            "TBM_GETRANGEMAX" => TBM_GETRANGEMAX,
            "TBM_GETTIC" => TBM_GETTIC,
            "TBM_SETTIC" => TBM_SETTIC,
            "TBM_SETPOS" => TBM_SETPOS,
            "TBM_SETRANGE" => TBM_SETRANGE,
            "TBM_SETRANGEMIN" => TBM_SETRANGEMIN,
            "TBM_SETRANGEMAX" => TBM_SETRANGEMAX,
            "TBM_CLEARTICS" => TBM_CLEARTICS,
            "TBM_SETSEL" => TBM_SETSEL,
            "TBM_SETSELSTART" => TBM_SETSELSTART,
            "TBM_SETSELEND" => TBM_SETSELEND,
            "TBM_GETTICPOS" => TBM_GETTICPOS,
            "TBM_GETNUMTICS" => TBM_GETNUMTICS,
            "TBM_GETSELSTART" => TBM_GETSELSTART,
            "TBM_GETSELEND" => TBM_GETSELEND,
            "TBM_CLEARSEL" => TBM_CLEARSEL,
            "TBM_SETTICFREQ" => TBM_SETTICFREQ,
            "TBM_SETPAGESIZE" => TBM_SETPAGESIZE,
            "TBM_GETPAGESIZE" => TBM_GETPAGESIZE,
            "TBM_SETLINESIZE" => TBM_SETLINESIZE,
            "TBM_GETLINESIZE" => TBM_GETLINESIZE,
            "TBM_SETTHUMBLENGTH" => TBM_SETTHUMBLENGTH,
            "TBM_GETTHUMBLENGTH" => TBM_GETTHUMBLENGTH,
            "TBM_SETTIPSIDE" => TBM_SETTIPSIDE,
            "TBM_GETBUDDY" => TBM_GETBUDDY,
            "TBM_SETUNICODEFORMAT" => TBM_SETUNICODEFORMAT,
            "TBM_GETUNICODEFORMAT" => TBM_GETUNICODEFORMAT,
            "WM_GETDLGCODE" => 0x0087,
            "WM_GETFONT" => 0x0031,
            "WM_GETTEXTLENGTH" => 0x000E,
            other => panic!("a message {other}"),
        }
    }

    #[test]
    fn mul_div_rounds_halves_away_from_zero() {
        assert_eq!((mul_div(5, 3, 10), mul_div(5, -7, 10), mul_div(1, -7, 10), mul_div(2, 123, 10)), (2, -4, -1, 25));
        assert_eq!((mul_div(7, 9, 0), mul_div(-5, 3, 10), mul_div(i32::MAX, 100, 100)), (0, -2, i32::MAX));
    }

    /// #916: every message the probe sent and the state after each: the
    /// range and the position, the page and line sizes, the selection,
    /// the ticks, the thumb's length, the tip's side, a new size and
    /// style; in comctl32 version 5 and 6 (#972).
    #[test]
    fn its_answers_are_windows() {
        for (oracle, themed) in [(ORACLE, false), (ORACLE_V6, true)] {
            answers_are(oracle, themed);
        }
    }

    fn answers_are(oracle: &'static str, themed: bool) {
        let mut current: Option<(ApiContext, Parent, u32)> = None;
        let (mut what, mut sent) = ("", 0);
        for line in section_of(oracle, "answers") {
            if let Some(rest) = line.strip_prefix("  new style ") {
                let fields: Vec<&str> = rest.split_whitespace().collect();
                current = Some(track_in(themed, 0, hex(fields[0]), (number(fields[2]), number(fields[3].trim_end_matches(':')))));
                what = rest;
                continue;
            }
            let Some((ctx, m, hwnd)) = current.as_mut() else { continue };
            let (ctx, hwnd) = (&*ctx, *hwnd);
            let Some((did, expected)) = line.rsplit_once(" | ") else { continue };
            let did = did.trim();
            if let Some(rest) = did.strip_prefix("send ") {
                let fields: Vec<&str> = rest.split_whitespace().collect();
                let (wparam, lparam, answer) = (number(fields[1]), number(fields[2]), number(fields[4]));
                // WM_NCHITTEST is the window manager's; index -1 reads
                // before the array on Windows.
                if fields[0] == "WM_NCHITTEST" || (fields[0].starts_with("TBM_GETTIC") && wparam < 0) {
                    continue;
                }
                assert_eq!(send(ctx, m, hwnd, message(fields[0]), wparam as u32, lparam as u32), answer, "{themed}, {what}: {did}");
                sent += 1;
            } else if let Some(rest) = did.strip_prefix("resized ") {
                let fields: Vec<&str> = rest.split_whitespace().collect();
                // SWP_NOMOVE | SWP_NOZORDER.
                user::set_window_pos(ctx, m, hwnd, 0, 0, 0, number(fields[0]), number(fields[1]), 0x2 | 0x4);
            } else if did.starts_with("style ") {
                let style = hex(after(did, "window")[1]);
                user::set_style(ctx, m, hwnd, -16, style);
                assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(user::full_style), Some(style));
            } else {
                assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(user::full_style), Some(hex(after(did, "style")[0])), "{what}: creating it leaves the style");
            }
            assert_eq!(state(ctx, m, hwnd), expected.trim_end(), "{themed}, {what}: after {did}");
        }
        assert!(sent > 600, "{sent} messages");
    }

    /// #916: where the thumb and the channel are, for every style, size
    /// and range the probe laid out; in comctl32 version 5 and 6 (#972).
    #[test]
    fn its_layout_is_windows() {
        for (oracle, themed) in [(ORACLE, false), (ORACLE_V6, true)] {
            layout_is(oracle, themed);
        }
    }

    fn layout_is(oracle: &'static str, themed: bool) {
        let mut laid_out = 0;
        for line in section_of(oracle, "geometry") {
            let Some((did, expected)) = line.split_once(" | ") else { continue };
            let style = hex(after(did, "style")[0]);
            let size = after(did, "size");
            let client = after(did, "client");
            let (ctx, mut m, hwnd) = track_in(themed, 0, style, (number(size[0]), number(size[1])));
            assert_eq!(client_size(&ctx, hwnd), (number(client[0]), number(client[1])), "{did}");
            let pos = number(after(expected, "pos")[0]);
            let (min, max) = after(expected, "range")[0].split_once("..").map(|(a, b)| (number(a), number(b))).unwrap();
            send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, (min as u32 & 0xFFFF) | (max as u32 & 0xFFFF) << 16);
            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, pos as u32);
            assert_eq!(state(&ctx, &mut m, hwnd), expected.trim_end(), "{themed}: {did}");
            laid_out += 1;
        }
        assert!(laid_out > 800, "{laid_out} layouts");
    }

    /// The lines the probe logged after `lines[from]` (deeper than it),
    /// without its own remarks in brackets and the times.
    fn logged(lines: &[&'static str], from: usize) -> Vec<String> {
        lines[from + 1..].iter().take_while(|l| l.starts_with("    ")).map(|l| l.trim()).filter(|l| !l.starts_with('(')).map(|l| l.split(" at ").next().unwrap().to_string()).collect()
    }

    fn key_of(name: &str) -> u32 {
        match name {
            "Left" => 0x25,
            "Right" => 0x27,
            "Up" => 0x26,
            "Down" => 0x28,
            "Page Up" => 0x21,
            "Page Down" => 0x22,
            "Home" => 0x24,
            "End" => 0x23,
            "Tab" => 0x09,
            "A" => 0x41,
            "Space" => 0x20,
            "Escape" => 0x1B,
            other => panic!("a key {other}"),
        }
    }

    /// #916: each key from position 5 of 0..10 with a page of 3, in
    /// every style and extended style the probe pressed them in: what the
    /// parent is sent at the key's press and at its release, and the
    /// position after. TBS_DOWNISLEFT turns Up, Down and the page keys
    /// round in a horizontal trackbar and Left and Right in a vertical
    /// one; WS_EX_LAYOUTRTL turns Left and Right round; TBS_REVERSED,
    /// WS_EX_RTLREADING and WS_EX_RIGHT change nothing.
    #[test]
    fn its_keys_are_windows() {
        for (oracle, themed) in [(ORACLE, false), (ORACLE_V6, true)] {
            its_keys_are_windows_in(oracle, themed);
        }
    }

    fn its_keys_are_windows_in(oracle: &'static str, themed: bool) {
        let lines = section_of(oracle, "keys");
        let mut current: Option<(ApiContext, Parent, u32)> = None;
        let (mut what, mut pressed) = ("", 0);
        for (index, line) in lines.iter().enumerate() {
            if let Some(rest) = line.strip_prefix("  keys style ") {
                let size = after(line, "size");
                let (ctx, mut m, hwnd) = track_in(themed, hex(after(line, "ex")[0]), hex(after(line, "style")[0]), (number(size[0]), number(size[1])));
                // Version 5 never asks before a move, whatever the parent
                // would answer.
                m.refuse = rest.contains("answering 1");
                send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
                send(&ctx, &mut m, hwnd, TBM_SETPAGESIZE, 0, 3);
                assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().ex_style, hex(after(line, "window")[2]), "{rest}");
                current = Some((ctx, m, hwnd));
                what = rest;
                continue;
            }
            if line.starts_with("  keys at the ends") {
                break;
            }
            let Some((ctx, m, hwnd)) = current.as_mut() else { continue };
            let (ctx, hwnd) = (&*ctx, *hwnd);
            let did = line.trim();
            if let Some(name) = did.strip_suffix(" down:") {
                send(ctx, m, hwnd, TBM_SETPOS, 1, 5);
                send(ctx, m, hwnd, 0x0100, key_of(name), 0);
                assert_eq!(m.take(), logged(&lines, index), "{what}: {did}");
                pressed += 1;
            } else if let Some(name) = did.strip_suffix(" up:") {
                send(ctx, m, hwnd, 0x0101, key_of(name), 0);
                assert_eq!(m.take(), logged(&lines, index), "{what}: {did}");
            } else if let Some(pos) = did.strip_prefix("position ") {
                assert_eq!(send(ctx, m, hwnd, TBM_GETPOS, 0, 0), number(pos), "{what}");
            }
        }
        assert_eq!(pressed, 12 * 8);
        // The two that matter most, said outright: mirrored, Left is
        // TB_LINEDOWN and Right TB_LINEUP.
        assert_eq!((key_code(0, true, 0x25), key_code(0, true, 0x27)), (Some(TB_LINEDOWN), Some(TB_LINEUP)));
        assert_eq!((key_code(0, false, 0x25), key_code(0, false, 0x27)), (Some(TB_LINEUP), Some(TB_LINEDOWN)));
        assert_eq!((key_code(0, true, 0x26), key_code(0, true, 0x21), key_code(0, true, 0x24)), (Some(TB_LINEUP), Some(TB_PAGEUP), Some(TB_TOP)));
    }

    /// #916, "keys at the ends and held": a key at the range's end still
    /// tells the parent; each repeat of a held key steps and one
    /// TB_ENDTRACK follows its release; other keys do nothing; a key's
    /// release alone says TB_ENDTRACK; the line size is the arrows' step;
    /// a disabled trackbar takes no keys.
    #[test]
    fn keys_at_the_ends_held_and_disabled() {
        let (ctx, mut m, hwnd) = track(0, 0, (150, 30));
        send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
        send(&ctx, &mut m, hwnd, TBM_SETPAGESIZE, 0, 3);
        let key = |m: &mut Parent, pos: i32, vk: u32| {
            send(&ctx, m, hwnd, TBM_SETPOS, 1, pos as u32);
            send(&ctx, m, hwnd, 0x0100, vk, 0);
            send(&ctx, m, hwnd, 0x0101, vk, 0);
            m.take()
        };
        // "Left at 0 down: WM_HSCROLL code 0 pos 0 from it, TBM_GETPOS 0;
        // up: WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS 0".
        for (pos, vk, code) in [(0, 0x25, 0), (0, 0x24, 6), (0, 0x21, 2), (10, 0x27, 1), (10, 0x23, 7)] {
            assert_eq!(key(&mut m, pos, vk), [format!("WM_HSCROLL code {code} pos 0 from it, TBM_GETPOS {pos}"), format!("WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS {pos}")]);
        }
        // "Page Down at 9 (page 2)": to the end.
        send(&ctx, &mut m, hwnd, TBM_SETPAGESIZE, 0, 2);
        assert_eq!(key(&mut m, 9, 0x22)[0], "WM_HSCROLL code 3 pos 0 from it, TBM_GETPOS 10");
        // "Right down three times, then up".
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
        for _ in 0..3 {
            send(&ctx, &mut m, hwnd, 0x0100, 0x27, 0);
        }
        send(&ctx, &mut m, hwnd, 0x0101, 0x27, 0);
        assert_eq!(m.take(), ["WM_HSCROLL code 1 pos 0 from it, TBM_GETPOS 6", "WM_HSCROLL code 1 pos 0 from it, TBM_GETPOS 7", "WM_HSCROLL code 1 pos 0 from it, TBM_GETPOS 8", "WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS 8"]);
        // Tab, A, Space, Escape: nothing.
        for vk in [0x09, 0x41, 0x20, 0x1B] {
            assert_eq!(key(&mut m, 8, vk), [""; 0], "key {vk:x}");
        }
        // "Right up alone".
        send(&ctx, &mut m, hwnd, 0x0101, 0x27, 0);
        assert_eq!(m.take(), ["WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS 8"]);
        // "Right, line size 4" from 5: 9, and again: 10.
        send(&ctx, &mut m, hwnd, TBM_SETLINESIZE, 0, 4);
        assert_eq!(key(&mut m, 5, 0x27)[0], "WM_HSCROLL code 1 pos 0 from it, TBM_GETPOS 9");
        assert_eq!(key(&mut m, 9, 0x27)[0], "WM_HSCROLL code 1 pos 0 from it, TBM_GETPOS 10");
        // "Right, disabled": nothing, the position stays.
        user::enable_window(&ctx, &mut m, hwnd, false);
        assert_eq!(key(&mut m, 5, 0x27), [""; 0]);
        assert_eq!(send(&ctx, &mut m, hwnd, TBM_GETPOS, 0, 0), 5);
    }

    /// #916: the wheel moves one position a notch whatever the line size
    /// (away: towards the range's start), says TB_THUMBPOSITION with the
    /// position and no TB_ENDTRACK, nothing when nothing moved; half
    /// notches add up; a disabled trackbar turns too; a vertical one, one
    /// with TBS_DOWNISLEFT and a mirrored one go the same way.
    #[test]
    fn the_wheel_steps_a_position_a_notch() {
        let (ctx, mut m, hwnd) = track(0, 0, (150, 30));
        send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
        let wheel = |m: &mut Parent, hwnd: u32, delta: i32| {
            send(&ctx, m, hwnd, 0x020A, (delta as u32) << 16, 0);
            m.take()
        };
        // "the wheel one notch away (120): WM_HSCROLL code 4 pos 4".
        assert_eq!(wheel(&mut m, hwnd, 120), ["WM_HSCROLL code 4 pos 4 from it, TBM_GETPOS 4"]);
        assert_eq!(wheel(&mut m, hwnd, -120), ["WM_HSCROLL code 4 pos 5 from it, TBM_GETPOS 5"]);
        assert_eq!(wheel(&mut m, hwnd, -360), ["WM_HSCROLL code 4 pos 8 from it, TBM_GETPOS 8"]);
        // "the wheel half a notch (60), twice".
        assert_eq!(wheel(&mut m, hwnd, 60), [""; 0]);
        assert_eq!(wheel(&mut m, hwnd, 60), ["WM_HSCROLL code 4 pos 7 from it, TBM_GETPOS 7"]);
        // "one notch towards (-120), line size 2": 5 to 6.
        send(&ctx, &mut m, hwnd, TBM_SETLINESIZE, 0, 2);
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
        assert_eq!(wheel(&mut m, hwnd, -120), ["WM_HSCROLL code 4 pos 6 from it, TBM_GETPOS 6"]);
        // "at the end": nothing.
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 10);
        assert_eq!(wheel(&mut m, hwnd, -120), [""; 0]);
        // "disabled": it turns.
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
        user::enable_window(&ctx, &mut m, hwnd, false);
        assert_eq!(wheel(&mut m, hwnd, -120), ["WM_HSCROLL code 4 pos 6 from it, TBM_GETPOS 6"]);
        for (ex_style, style, size, said) in [(0, TBS_VERT, (30, 150), "WM_VSCROLL"), (0, TBS_DOWNISLEFT, (150, 30), "WM_HSCROLL"), (0x40_0000, 0, (150, 30), "WM_HSCROLL")] {
            let other = track_at(&ctx, &mut m, ex_style, style, (10, 60), size);
            send(&ctx, &mut m, other, TBM_SETRANGE, 1, 10 << 16);
            send(&ctx, &mut m, other, TBM_SETPOS, 1, 5);
            assert_eq!(wheel(&mut m, other, -120), [format!("{said} code 4 pos 6 from it, TBM_GETPOS 6")], "style {style:x} ex {ex_style:x}");
            user::destroy_window(&ctx, &mut m, other);
        }
    }

    /// "A..B:V A..B:V" as (from, to, value) runs.
    fn runs(text: &str) -> Vec<(i32, i32, i32)> {
        text.split_whitespace()
            .take_while(|run| !run.starts_with('('))
            .map(|run| {
                let (span, value) = run.rsplit_once(':').unwrap();
                let (from, to) = span.split_once("..").unwrap();
                (number(from), number(to), number(value))
            })
            .collect()
    }

    /// #916: a press and its release at every place along and across the
    /// control, in each style the probe pressed in (vertical, TBS_BOTH,
    /// TBS_NOTICKS, TBS_REVERSED, TBS_DOWNISLEFT, mirrored, TBS_NOTHUMB):
    /// the position afterwards, and whether the press was taken. The
    /// channel pages only as far across as the thumb reaches, and along
    /// only where the thumb's middle can be.
    #[test]
    fn presses_page_where_windows_pages() {
        for (oracle, themed) in [(ORACLE, false), (ORACLE_V6, true)] {
            presses_page_where_windows_pages_in(oracle, themed);
        }
    }

    fn presses_page_where_windows_pages_in(oracle: &'static str, themed: bool) {
        let lines = section_of(oracle, "mouse");
        let mut current: Option<(ApiContext, Parent, u32, u32)> = None;
        let (mut what, mut pressed) = ("", 0);
        for (index, line) in lines.iter().enumerate() {
            if let Some(rest) = line.strip_prefix("  mouse style ") {
                let size = after(line, "size");
                let style = hex(after(line, "style")[0]);
                let (ctx, mut m, hwnd) = track_in(themed, hex(after(line, "ex")[0]), style, (number(size[0]), number(size[1])));
                send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
                send(&ctx, &mut m, hwnd, TBM_SETPAGESIZE, 0, 3);
                send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
                let thumb = rect_of(&ctx, &mut m, hwnd, TBM_GETTHUMBRECT);
                assert_eq!(format!("{} {} {} {}", thumb.left, thumb.top, thumb.right, thumb.bottom), rest.rsplit_once(": ").unwrap().1, "{rest}");
                current = Some((ctx, m, hwnd, style));
                what = rest;
                continue;
            }
            if !line.starts_with("   ") {
                current = None;
            }
            let Some((ctx, m, hwnd, style)) = current.as_mut() else { continue };
            let (ctx, hwnd, style) = (&*ctx, *hwnd, *style);
            let did = line.trim();
            let capture = |ctx: &ApiContext| ctx.shared.borrow().gui.capture;
            if let Some(rest) = did.strip_prefix("presses along it at ") {
                let (across, spans) = rest.split_once(" across: ").unwrap();
                for (from, to, value) in runs(spans) {
                    for a in from..=to {
                        send(ctx, m, hwnd, TBM_SETPOS, 1, 5);
                        send(ctx, m, hwnd, 0x0201, 1, along(style, a, number(across)));
                        send(ctx, m, hwnd, 0x0202, 0, along(style, a, number(across)));
                        assert_eq!(send(ctx, m, hwnd, TBM_GETPOS, 0, 0), value, "{what}: a press at {a} along, {across} across");
                        pressed += 1;
                    }
                }
                m.take();
            } else if let Some(rest) = did.strip_prefix("presses across it at ") {
                let (place, spans) = rest.split_once(" along: ").unwrap();
                for (from, to, value) in runs(spans) {
                    for c in from..=to {
                        send(ctx, m, hwnd, TBM_SETPOS, 1, 5);
                        send(ctx, m, hwnd, 0x0201, 1, along(style, number(place), c));
                        let pos = send(ctx, m, hwnd, TBM_GETPOS, 0, 0);
                        let taken = if capture(ctx) != hwnd {
                            -1
                        } else if pos == 5 {
                            55
                        } else {
                            pos
                        };
                        send(ctx, m, hwnd, 0x0202, 0, along(style, number(place), c));
                        assert_eq!(taken, value, "{what}: a press at {place} along, {c} across");
                        assert_eq!(capture(ctx), 0);
                        pressed += 1;
                    }
                }
                m.take();
            } else if did.starts_with("a press past the thumb (at ") || did.starts_with("a press before the thumb (at ") || did.starts_with("a press on the thumb and its release") {
                // A press in the middle across, and its release there.
                let size = client_size(ctx, hwnd);
                let (length, breadth) = if style & TBS_VERT != 0 { (size.1, size.0) } else { size };
                let place = if did.contains("on the thumb") { length / 2 } else { number(after(did, "(at")[0]) };
                send(ctx, m, hwnd, TBM_SETPOS, 1, 5);
                send(ctx, m, hwnd, 0x0201, 1, along(style, place, breadth / 2));
                if style & TBS_NOTHUMB == 0 {
                    assert_eq!((capture(ctx), ctx.shared.borrow().gui.focus_hwnd), (hwnd, hwnd), "{what}: {did}");
                }
                send(ctx, m, hwnd, 0x0202, 0, along(style, place, breadth / 2));
                assert_eq!(m.take(), logged(&lines, index), "{what}: {did}");
                assert_eq!(capture(ctx), 0);
                pressed += 1;
            }
        }
        assert!(pressed > 3000, "{pressed} presses");
    }

    /// #916: the thumb dragged. Version 5 says TB_THUMBTRACK at the
    /// press; each move that changes the position says it again; the
    /// thumb keeps the place it was taken at under the pointer (pressed
    /// at its first, middle or last pixel it moves the same); far across
    /// it does not snap back; the release says TB_THUMBPOSITION,
    /// TB_ENDTRACK and NM_RELEASEDCAPTURE.
    #[test]
    fn the_thumb_is_dragged() {
        // "the thumb (70..81 at 50 of 0..100) pressed at 70 along and
        // moved pixel by pixel", and at 75 and 80: the same positions.
        let lines = section("mouse");
        for grab in [70, 75, 80] {
            let (ctx, mut m, hwnd) = track(0, 0, (150, 30));
            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 50);
            let header = format!("  the thumb (70..81 at 50 of 0..100) pressed at {grab} along and moved pixel by pixel:");
            let index = lines.iter().position(|l| *l == header).expect("the probe's drag");
            send(&ctx, &mut m, hwnd, 0x0201, 1, at(grab, 13));
            for moved in 1..=12 {
                send(&ctx, &mut m, hwnd, 0x0200, 1, at(grab + moved, 13));
            }
            send(&ctx, &mut m, hwnd, 0x0202, 0, at(grab + 12, 13));
            assert_eq!(m.take(), logged(&lines, index), "taken at {grab}");
            assert_eq!(send(&ctx, &mut m, hwnd, TBM_GETPOS, 0, 0), 60);
        }
        // "a press on the thumb (75, 13)" of 0..10 at 5, "moved 6 along:
        // position 6", 18: 7, 31: 8, 43: 9, 55: 10; "moved 300 across"
        // changes nothing by itself; "moved 500 before its start": 0.
        let (ctx, mut m, hwnd) = track(0, 0, (150, 30));
        send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
        send(&ctx, &mut m, hwnd, 0x0201, 1, at(75, 13));
        assert_eq!(m.take(), ["WM_HSCROLL code 5 pos 5 from it, TBM_GETPOS 5"]);
        for (moved, pos) in [(6, 6), (18, 7), (31, 8), (43, 9), (55, 10)] {
            send(&ctx, &mut m, hwnd, 0x0200, 1, at(75 + moved, 13));
            assert_eq!(m.take(), [format!("WM_HSCROLL code 5 pos {pos} from it, TBM_GETPOS {pos}")], "moved {moved}");
        }
        send(&ctx, &mut m, hwnd, 0x0200, 1, at(75 + 55, 313));
        assert_eq!(m.take(), [""; 0], "far across: where it is along");
        send(&ctx, &mut m, hwnd, 0x0200, 1, at(-425, 13));
        assert_eq!(m.take(), ["WM_HSCROLL code 5 pos 0 from it, TBM_GETPOS 0"]);
        // "moved back to 3 before where it was pressed, released".
        send(&ctx, &mut m, hwnd, 0x0200, 1, at(72, 13));
        send(&ctx, &mut m, hwnd, 0x0202, 0, at(72, 13));
        assert_eq!(m.take(), ["WM_HSCROLL code 5 pos 5 from it, TBM_GETPOS 5", "WM_HSCROLL code 4 pos 5 from it, TBM_GETPOS 5", "WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS 5", "NM_RELEASEDCAPTURE"]);
        // "WM_CANCELMODE during a drag of the thumb" (from 50 of 0..100,
        // moved to 67): TB_THUMBPOSITION and TB_ENDTRACK, no
        // NM_RELEASEDCAPTURE, and the button's release then says nothing.
        // The same when the capture is taken away.
        for cancel in [0x001F, 0x0215] {
            send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 100 << 16);
            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 50);
            send(&ctx, &mut m, hwnd, 0x0201, 1, at(75, 13));
            send(&ctx, &mut m, hwnd, 0x0200, 1, at(96, 13));
            send(&ctx, &mut m, hwnd, cancel, 0, 0);
            assert_eq!(m.take(), ["WM_HSCROLL code 5 pos 50 from it, TBM_GETPOS 50", "WM_HSCROLL code 5 pos 67 from it, TBM_GETPOS 67", "WM_HSCROLL code 4 pos 67 from it, TBM_GETPOS 67", "WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS 67"]);
            assert_eq!(ctx.shared.borrow().gui.capture, 0);
            send(&ctx, &mut m, hwnd, 0x0202, 0, at(96, 13));
            assert_eq!(m.take(), [""; 0]);
        }
        // "other presses (from 50)": the right and middle buttons and a
        // double click do nothing; nor does a press while disabled.
        for (down, up) in [(0x0204, 0x0205), (0x0207, 0x0208), (0x0203, 0x0202)] {
            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 50);
            send(&ctx, &mut m, hwnd, down, 1, at(120, 13));
            send(&ctx, &mut m, hwnd, up, 0, at(120, 13));
            assert_eq!((m.take(), send(&ctx, &mut m, hwnd, TBM_GETPOS, 0, 0)), (Vec::new(), 50), "button message {down:x}");
        }
        user::enable_window(&ctx, &mut m, hwnd, false);
        send(&ctx, &mut m, hwnd, 0x0201, 1, at(120, 13));
        send(&ctx, &mut m, hwnd, 0x0202, 0, at(120, 13));
        assert_eq!((m.take(), send(&ctx, &mut m, hwnd, TBM_GETPOS, 0, 0), ctx.shared.borrow().gui.capture), (Vec::new(), 50, 0));
    }

    /// #916: a press held on the channel (0..100, a page of 10, at 100
    /// along). Windows paged at the press and then every 500 ms ("a real
    /// press (SendInput) held at 100 along for 2.5 s": 10 at 16 ms, 20 at
    /// 547, 30 at 1047, 40 at 1547, 50 at 2032), until the thumb reached
    /// the pointer; a move of the pointer pages at once ("the pointer
    /// moved to 40 along after 100 ms": 20 at 109 ms, where the thumb
    /// then is); with the pointer off the control nothing pages until it
    /// is back; the release says TB_ENDTRACK and NM_RELEASEDCAPTURE.
    #[test]
    fn a_held_press_pages_again() {
        let (ctx, mut m, hwnd) = track(0, 0, (150, 30));
        send(&ctx, &mut m, hwnd, TBM_SETPAGESIZE, 0, 10);
        let timer = |ctx: &ApiContext| ctx.shared.borrow().gui.timers.iter().find(|t| t.hwnd == hwnd).map(|t| (t.id, t.interval));
        send(&ctx, &mut m, hwnd, 0x0201, 1, at(100, 15));
        assert_eq!(m.take(), ["WM_HSCROLL code 3 pos 0 from it, TBM_GETPOS 10"]);
        assert_eq!(timer(&ctx), Some((TIMER_REPEAT, 500)));
        // The thumb's middle is at 13 + 123 * pos / 100: under the
        // pointer (within 5 of 100) at 70.
        for pos in [20, 30, 40, 50, 60, 70] {
            send(&ctx, &mut m, hwnd, 0x0113, TIMER_REPEAT as u32, 0);
            assert_eq!(m.take(), [format!("WM_HSCROLL code 3 pos 0 from it, TBM_GETPOS {pos}")]);
        }
        send(&ctx, &mut m, hwnd, 0x0113, TIMER_REPEAT as u32, 0);
        assert_eq!(m.take(), [""; 0], "the thumb is under the pointer");
        send(&ctx, &mut m, hwnd, 0x0202, 0, at(100, 15));
        assert_eq!(m.take(), ["WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS 70", "NM_RELEASEDCAPTURE"]);
        assert_eq!(timer(&ctx), None);
        // The pointer moved to 40 along: one more page, to the thumb.
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 0);
        send(&ctx, &mut m, hwnd, 0x0201, 1, at(100, 15));
        send(&ctx, &mut m, hwnd, 0x0200, 1, at(40, 15));
        send(&ctx, &mut m, hwnd, 0x0113, TIMER_REPEAT as u32, 0);
        assert_eq!(m.take(), ["WM_HSCROLL code 3 pos 0 from it, TBM_GETPOS 10", "WM_HSCROLL code 3 pos 0 from it, TBM_GETPOS 20"]);
        // Off the control: nothing; back: again.
        send(&ctx, &mut m, hwnd, 0x0200, 1, at(100, 80));
        send(&ctx, &mut m, hwnd, 0x0113, TIMER_REPEAT as u32, 0);
        assert_eq!(m.take(), [""; 0]);
        send(&ctx, &mut m, hwnd, 0x0200, 1, at(100, 15));
        assert_eq!(m.take(), ["WM_HSCROLL code 3 pos 0 from it, TBM_GETPOS 30"]);
        send(&ctx, &mut m, hwnd, 0x0202, 0, at(100, 15));
        // "held at 20 along from 100 (pages back)": 90, 80, ...
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 100);
        m.take();
        send(&ctx, &mut m, hwnd, 0x0201, 1, at(20, 15));
        send(&ctx, &mut m, hwnd, 0x0113, TIMER_REPEAT as u32, 0);
        assert_eq!(m.take(), ["WM_HSCROLL code 2 pos 0 from it, TBM_GETPOS 90", "WM_HSCROLL code 2 pos 0 from it, TBM_GETPOS 80"]);
        // The control destroyed while held: its timer and the capture go.
        user::destroy_window(&ctx, &mut m, hwnd);
        assert_eq!((timer(&ctx), ctx.shared.borrow().gui.capture), (None, 0));
    }

    /// #916: buddies (TBM_SETBUDDY), as the probe placed them: the one
    /// before 2 from the control's left (above a vertical one), the one
    /// after 2 from its right (below), centred on the channel; they
    /// follow the control when it is moved and sized; they outlive it. A
    /// mirrored trackbar's are where Windows puts them.
    #[test]
    fn buddies_are_put_at_its_ends() {
        for (oracle, themed) in [(ORACLE, false), (ORACLE_V6, true)] {
            buddies_are_put_at_its_ends_in(oracle, themed);
        }
    }

    fn buddies_are_put_at_its_ends_in(oracle: &'static str, themed: bool) {
        let lines = section_of(oracle, "buddies");
        let mut blocks = 0;
        for (index, line) in lines.iter().enumerate() {
            let Some(rest) = line.strip_prefix("  buddies ") else { continue };
            let words: Vec<&str> = rest.split_whitespace().collect();
            let (bw, bh) = (number(words[0]), number(words[2]));
            let style = hex(after(rest, "style")[0]);
            let (x, y) = after(rest, "at")[0].split_once(',').map(|(x, y)| (number(x), number(y))).unwrap();
            let size = after(rest, "size");
            let (w, h) = (number(size[0]), number(size[1]));
            let ex_style = if rest.contains("WS_EX_LAYOUTRTL") { 0x40_0000 } else { 0 };
            let (ctx, mut m) = program(themed);
            let hwnd = track_at(&ctx, &mut m, ex_style, style, (x, y), (w, h));
            let buddy = |m: &mut Parent| user::create_window(&ctx, m, user::CreateParams { class: "Static".into(), style: 0x5000_0000, parent: PARENT, x: 5, y: 5, width: bw, height: bh, ..Default::default() });
            let (first, second) = (buddy(&mut m), buddy(&mut m));
            assert!(first != 0 && second != 0);
            let place = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map(|w| format!("{} {} {} {}", w.x, w.y, w.x + w.width, w.y + w.height)).unwrap();
            let name = |buddy: i32| if buddy as u32 == first { "the first".to_string() } else if buddy as u32 == second { "the second".to_string() } else { format!("{buddy}") };
            let mut said = Vec::new();
            said.push(format!("TBM_SETBUDDY 1 answered {}", send(&ctx, &mut m, hwnd, TBM_SETBUDDY, 1, first)));
            said.push(format!("the buddy before (wParam 1): {}", place(first)));
            said.push(format!("TBM_SETBUDDY 0 answered {}", send(&ctx, &mut m, hwnd, TBM_SETBUDDY, 0, second)));
            said.push(format!("the buddy after (wParam 0): {}", place(second)));
            said.push(format!("the trackbar: {}", place(hwnd)));
            said.push(format!("TBM_GETBUDDY 1 {}, 0 {}", name(send(&ctx, &mut m, hwnd, TBM_GETBUDDY, 1, 0)), name(send(&ctx, &mut m, hwnd, TBM_GETBUDDY, 0, 0))));
            user::set_window_pos(&ctx, &mut m, hwnd, 0, 120, 100, w + 20, h + 10, 0x4);
            said.push(format!("after the trackbar moved to 120,100 and grew 20 x 10: the buddy before: {}", place(first)));
            said.push(format!("the buddy after: {}", place(second)));
            said.push(format!("TBM_SETBUDDY 1 with the second answered {}", name(send(&ctx, &mut m, hwnd, TBM_SETBUDDY, 1, second))));
            said.push(format!("the first: {}", place(first)));
            said.push(format!("the second: {}", place(second)));
            let old = name(send(&ctx, &mut m, hwnd, TBM_SETBUDDY, 1, 0));
            said.push(format!("TBM_SETBUDDY 1 with 0 answered {old}; TBM_GETBUDDY 1 {}", send(&ctx, &mut m, hwnd, TBM_GETBUDDY, 1, 0)));
            user::destroy_window(&ctx, &mut m, hwnd);
            let live = ctx.shared.borrow().gui.window(first).is_some() && ctx.shared.borrow().gui.window(second).is_some();
            said.push(format!("the trackbar destroyed: the buddies {}", if live { "live" } else { "are destroyed" }));
            let expected: Vec<&str> = lines[index + 1..].iter().take_while(|l| l.starts_with("   ")).map(|l| l.trim()).collect();
            assert_eq!(said, expected, "{rest}");
            blocks += 1;
        }
        assert_eq!(blocks, 5);
    }

    /// #916: TBS_TOOLTIPS. The tooltip is a tooltips_class32 popup owned
    /// by the trackbar's parent ("style 84800000, ex style 88, owner its
    /// parent, 1 tools"), shown only while the thumb is dragged, with the
    /// position as its text ("the thumb pressed: shown, text "50"",
    /// "moved 20 along: shown, text "67"", "released: hidden"; "the Right
    /// key down: hidden", "the channel pressed: hidden"), centred on the
    /// thumb and outside the control on the tip's side: above ("from the
    /// thumb's left top -4 -21" of an 18 x 19 tip: its bottom at the
    /// control's top), below with TBTS_BOTTOM or TBS_TOP, left of a
    /// vertical one, right of it with TBTS_RIGHT or TBS_LEFT; a side that
    /// is not the control's kind is the default.
    #[test]
    fn the_tip_shows_the_position_while_the_thumb_is_dragged() {
        // Style, size, TBM_SETTIPSIDE, and the side the tip is on.
        let cases = [
            (0, (150, 30), None, TBTS_TOP),
            (0, (150, 30), Some(TBTS_BOTTOM), TBTS_BOTTOM),
            (0, (150, 30), Some(TBTS_LEFT), TBTS_TOP),
            (TBS_TOP, (150, 30), None, TBTS_BOTTOM),
            (TBS_VERT, (30, 150), None, TBTS_LEFT),
            (TBS_VERT, (30, 150), Some(TBTS_RIGHT), TBTS_RIGHT),
            (TBS_VERT, (30, 150), Some(TBTS_TOP), TBTS_LEFT),
            (TBS_VERT | TBS_TOP, (30, 150), None, TBTS_RIGHT),
        ];
        for (style, size, side, where_) in cases {
            // Away from the screen's edges, which a tip keeps inside.
            let (ctx, mut m) = program(false);
            let hwnd = track_at(&ctx, &mut m, 0, TBS_TOOLTIPS | style, (100, 100), size);
            let tip = send(&ctx, &mut m, hwnd, TBM_GETTOOLTIPS, 0, 0) as u32;
            let window = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
            assert_eq!((window(tip).class.as_str(), window(tip).owner, window(tip).visible), ("tooltips_class32", PARENT, false), "style {style:x}");
            assert_eq!(send(&ctx, &mut m, tip, crate::win32::tooltips::TTM_GETTOOLCOUNT, 0, 0), 1);
            if let Some(side) = side {
                send(&ctx, &mut m, hwnd, TBM_SETTIPSIDE, side, 0);
            }
            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 50);
            let middle = |r: Rect| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            let thumb = middle(rect_of(&ctx, &mut m, hwnd, TBM_GETTHUMBRECT));
            send(&ctx, &mut m, hwnd, 0x0201, 1, at(thumb.0, thumb.1));
            let text = |hwnd: u32| crate::win32::tooltips::with_tip(&ctx, hwnd, |t| String::from_utf16_lossy(&t.text));
            assert!(window(tip).visible, "style {style:x}: shown at the press");
            assert_eq!(text(tip), "50");
            // In the control's client area (at 100, 100 of the parent's).
            let placed = |tip: u32| {
                let t = window(tip);
                Rect::new(t.x - 100, t.y - 100, t.x - 100 + t.width, t.y - 100 + t.height)
            };
            let check = |m: &mut Parent, what: &str| {
                let r = placed(tip);
                let thumb = rect_of(&ctx, m, hwnd, TBM_GETTHUMBRECT);
                let (w, h) = (r.width(), r.height());
                let expected = match where_ {
                    TBTS_TOP => ((thumb.left + thumb.right) / 2 - w / 2, -h),
                    TBTS_BOTTOM => ((thumb.left + thumb.right) / 2 - w / 2, size.1),
                    TBTS_LEFT => (-w, (thumb.top + thumb.bottom) / 2 - h / 2),
                    _ => (size.0, (thumb.top + thumb.bottom) / 2 - h / 2),
                };
                assert_eq!((r.left, r.top), expected, "style {style:x} side {side:?} {what}");
            };
            check(&mut m, "at the press");
            let moved = if style & TBS_VERT != 0 { at(thumb.0, thumb.1 + 20) } else { at(thumb.0 + 20, thumb.1) };
            send(&ctx, &mut m, hwnd, 0x0200, 1, moved);
            assert_eq!((window(tip).visible, text(tip).as_str()), (true, "67"));
            check(&mut m, "moved 20 along");
            send(&ctx, &mut m, hwnd, 0x0202, 0, moved);
            assert!(!window(tip).visible, "hidden at the release");
            // The keys and the channel do not show it.
            send(&ctx, &mut m, hwnd, 0x0100, 0x27, 0);
            assert!(!window(tip).visible);
            send(&ctx, &mut m, hwnd, 0x0101, 0x27, 0);
            send(&ctx, &mut m, hwnd, 0x0201, 1, along(style, 20, 15));
            assert!(!window(tip).visible);
            send(&ctx, &mut m, hwnd, 0x0202, 0, along(style, 20, 15));
            // Its tooltip goes with it.
            user::destroy_window(&ctx, &mut m, hwnd);
            assert!(ctx.shared.borrow().gui.window(tip).is_none());
        }
        // "without TBS_TOOLTIPS: TBM_GETTOOLTIPS 0"; TBM_SETTOOLTIPS gives
        // it one ("TBM_GETTOOLTIPS it").
        let (ctx, mut m, hwnd) = track(0, 0, (150, 30));
        assert_eq!(send(&ctx, &mut m, hwnd, TBM_GETTOOLTIPS, 0, 0), 0);
        send(&ctx, &mut m, hwnd, TBM_SETTOOLTIPS, 0x1234, 0);
        assert_eq!(send(&ctx, &mut m, hwnd, TBM_GETTOOLTIPS, 0, 0), 0x1234);
        // A press with a tooltip that is no window: no harm.
        send(&ctx, &mut m, hwnd, 0x0201, 1, at(10, 13));
        send(&ctx, &mut m, hwnd, 0x0202, 0, at(10, 13));
    }

    /// What `track982.c` printed (#982), comctl32 version 5 and 6
    /// (Windows Server 2025, run 50504414120).
    const ORACLE_982: &str = include_str!("testdata/track982-windows.txt");
    const ORACLE_982_V6: &str = include_str!("testdata/track982v6-windows.txt");

    /// A paint of the whole control, its NM_CUSTOMDRAW written down.
    fn painted_all(ctx: &ApiContext, m: &mut Parent, hwnd: u32) -> Vec<String> {
        invalidate(ctx, hwnd);
        m.draws = true;
        user::update_window(ctx, m, hwnd);
        m.draws = false;
        m.take()
    }

    /// #982: NM_CUSTOMDRAW, replayed from `track982.c`'s "custom draw"
    /// section. Windows draws from a bitmap of its own and asks about the
    /// items it draws anew only: after each change the probe made, a paint
    /// of the whole control announces none ("nothing", "TBM_SETPAGESIZE
    /// 4", a move it drew at once: "TBM_SETPOS 1 3", the keys, the thumb
    /// dragged), the channel and the thumb (version 5 "disabled",
    /// "enabled"), or the ticks too (a range or selection set without a
    /// redraw, "TBM_SETTIC 7", the focus, "resized", a new style,
    /// WM_SYSCOLORCHANGE, WM_SETTINGCHANGE; version 6 also WM_ENABLE,
    /// WM_THEMECHANGED and the thumb pressed, said CDIS_SELECTED);
    /// CDDS_POSTPAINT has the thumb's item when it was drawn anew, else
    /// item 0.
    #[test]
    fn the_parent_is_asked_about_the_parts_drawn_anew() {
        for (oracle, themed) in [(ORACLE_982, false), (ORACLE_982_V6, true)] {
            let lines = section_of(oracle, "custom draw");
            let mut blocks = 0;
            let mut i = 0;
            while i < lines.len() {
                let Some(head) = lines[i].strip_prefix("  custom draw of a trackbar style ") else {
                    i += 1;
                    continue;
                };
                let style = hex(head.split_whitespace().next().unwrap().trim_end_matches(','));
                let answer = hex(after(head, "answered")[0]);
                blocks += 1;
                i += 1;
                let (ctx, mut m) = program(themed);
                m.draw = answer;
                let hwnd = track_at(&ctx, &mut m, 0, style, (10, 10), (150, 30));
                let mut released = 0;
                while i < lines.len() && lines[i].starts_with("   ") {
                    let label = lines[i].trim();
                    let (what, _) = label.rsplit_once(':').unwrap();
                    i += 1;
                    let expected: Vec<String> = lines[i..].iter().take_while(|l| l.starts_with("    NM_CUSTOMDRAW")).map(|l| l.trim().to_string()).collect();
                    i += expected.len();
                    if what.starts_with("WM_PRINTCLIENT") || what.starts_with("WM_PAINT with") {
                        // (Not replayed: OTW draws these as a WM_PAINT.)
                        continue;
                    }
                    let thumb_middle = |m: &mut Parent| {
                        let r = rect_of(&ctx, m, hwnd, TBM_GETTHUMBRECT);
                        (r.left + r.right) / 2
                    };
                    let mut paint_answer = answer;
                    let mut skip_thumb = false;
                    match what {
                        "created (hidden), then shown" | "nothing" | "the next paint" => {}
                        "TBM_SETRANGE 1 0..10" | "TBM_SETRANGE 1 0..10 (the same)" => drop(send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16)),
                        "TBM_SETPOS 1 0 (the same)" => drop(send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 0)),
                        "TBM_SETPOS 1 3" => drop(send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 3)),
                        "TBM_SETPOS 0 5" => drop(send(&ctx, &mut m, hwnd, TBM_SETPOS, 0, 5)),
                        "TBM_SETRANGEMAX 0 20" => drop(send(&ctx, &mut m, hwnd, TBM_SETRANGEMAX, 0, 20)),
                        "TBM_SETTIC 7" => drop(send(&ctx, &mut m, hwnd, TBM_SETTIC, 0, 7)),
                        "TBM_SETTICFREQ 2" => drop(send(&ctx, &mut m, hwnd, TBM_SETTICFREQ, 2, 0)),
                        "TBM_CLEARTICS 1" => drop(send(&ctx, &mut m, hwnd, TBM_CLEARTICS, 1, 0)),
                        "TBM_SETSEL 1 2..6" => drop(send(&ctx, &mut m, hwnd, TBM_SETSEL, 1, 2 | 6 << 16)),
                        "TBM_SETSELEND 0 8" => drop(send(&ctx, &mut m, hwnd, TBM_SETSELEND, 0, 8)),
                        "TBM_SETPAGESIZE 4" => drop(send(&ctx, &mut m, hwnd, TBM_SETPAGESIZE, 0, 4)),
                        "TBM_SETLINESIZE 2" => drop(send(&ctx, &mut m, hwnd, TBM_SETLINESIZE, 0, 2)),
                        "TBM_SETTHUMBLENGTH 15" => drop(send(&ctx, &mut m, hwnd, TBM_SETTHUMBLENGTH, 15, 0)),
                        "TBM_SETTIPSIDE" => drop(send(&ctx, &mut m, hwnd, TBM_SETTIPSIDE, TBTS_BOTTOM, 0)),
                        "disabled" => drop(user::enable_window(&ctx, &mut m, hwnd, false)),
                        "enabled" => drop(user::enable_window(&ctx, &mut m, hwnd, true)),
                        "the focus taken" => drop(user::set_focus(&ctx, &mut m, hwnd)),
                        "WM_UPDATEUISTATE UIS_CLEAR UISF_HIDEFOCUS" => drop(send(&ctx, &mut m, hwnd, 0x0128, 2 | 1 << 16, 0)),
                        "the Right key" => {
                            send(&ctx, &mut m, hwnd, 0x0100, 0x27, 0);
                            send(&ctx, &mut m, hwnd, 0x0101, 0x27, 0);
                        }
                        "End, then Right at the end" => {
                            for vk in [0x23, 0x27] {
                                send(&ctx, &mut m, hwnd, 0x0100, vk, 0);
                                send(&ctx, &mut m, hwnd, 0x0101, vk, 0);
                            }
                        }
                        "the focus lost" | "the focus given back" => drop(user::set_focus(&ctx, &mut m, PARENT)),
                        "TBM_SETPOS 1 5, the thumb pressed" => {
                            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
                            let x = thumb_middle(&mut m);
                            send(&ctx, &mut m, hwnd, 0x0201, 1, at(x, 12));
                        }
                        "moved 20 along" => {
                            let x = thumb_middle(&mut m);
                            send(&ctx, &mut m, hwnd, 0x0200, 1, at(x + 20, 12));
                        }
                        "released" if released == 0 => {
                            released += 1;
                            let x = thumb_middle(&mut m);
                            send(&ctx, &mut m, hwnd, 0x0202, 0, at(x, 12));
                        }
                        "the channel pressed" => {
                            user::set_focus(&ctx, &mut m, PARENT);
                            send(&ctx, &mut m, hwnd, 0x0201, 1, at(140, 12));
                        }
                        "released" => drop(send(&ctx, &mut m, hwnd, 0x0202, 0, at(140, 12))),
                        // SWP_NOMOVE | SWP_NOZORDER | SWP_FRAMECHANGED.
                        "SetWindowPos the same size, SWP_FRAMECHANGED" => drop(user::set_window_pos(&ctx, &mut m, hwnd, 0, 0, 0, 150, 30, 0x2 | 0x4 | 0x20)),
                        "moved" => drop(user::set_window_pos(&ctx, &mut m, hwnd, 0, 20, 20, 0, 0, 0x1 | 0x4)),
                        "resized" => drop(user::set_window_pos(&ctx, &mut m, hwnd, 0, 0, 0, 160, 30, 0x2 | 0x4)),
                        "SetWindowLong TBS_TOP" => {
                            let style = user::full_style(&ctx.shared.borrow().gui.window(hwnd).cloned().unwrap());
                            user::set_style(&ctx, &mut m, hwnd, -16, style | TBS_TOP);
                        }
                        "WM_SYSCOLORCHANGE" => drop(send(&ctx, &mut m, hwnd, 0x0015, 0, 0)),
                        "WM_SETTINGCHANGE" => drop(send(&ctx, &mut m, hwnd, 0x001A, 0, 0)),
                        "WM_THEMECHANGED" => drop(send(&ctx, &mut m, hwnd, 0x031A, 0, 0)),
                        "WM_SETFONT" => drop(send(&ctx, &mut m, hwnd, 0x0030, 0, 0)),
                        "a part invalidated (0 0 10 10)" => {}
                        "TBM_SETPOS 1 2, the paint answered CDRF_SKIPDEFAULT" => {
                            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 2);
                            paint_answer = CDRF_SKIPDEFAULT;
                        }
                        "TBM_SETPOS 1 3, the paint answered 0" => {
                            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 3);
                            paint_answer = 0;
                        }
                        "TBM_SETPOS 1 4, the thumb's item answered CDRF_SKIPDEFAULT" => {
                            skip_thumb = true;
                            m.skip = vec![TBCD_THUMB];
                            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 4);
                        }
                        other => panic!("a step {other}"),
                    }
                    m.take();
                    m.draw = paint_answer;
                    let got = painted_all(&ctx, &mut m, hwnd);
                    m.draw = answer;
                    if skip_thumb {
                        m.skip.clear();
                    }
                    assert_eq!(got, expected, "themed {themed}, style {style:x}, answered {answer:x}: {what}");
                }
            }
            assert_eq!(blocks, 2);
        }
    }

    /// #982: TBS_TOOLTIPS' tool and its notifications (`track982.c`,
    /// "tooltip"): the tool's flags are 63 (TTF_IDISHWND | TTF_CENTERTIP
    /// | TTF_TRACK | 0x40) and its text LPSTR_TEXTCALLBACK; the tooltip's
    /// TTN_GETDISPINFOW goes to the trackbar, which writes the position
    /// in szText and passes it on to its parent ("the parent: WM_NOTIFY
    /// -530 from the tooltip, id the trackbar, wParam the trackbar ...
    /// lpszText szText "50""), whose own text then shows ("text "mine"");
    /// TTN_SHOW (-521) and, at the release, TTN_POP (-522) are passed on
    /// too. The tip is put by the thumb all the same.
    #[test]
    fn the_tooltips_notifications_go_through_the_trackbar_to_its_parent() {
        for themed in [false, true] {
            for own in [None, Some("mine")] {
                let (ctx, mut m) = program(themed);
                m.own_text = own;
                let hwnd = track_at(&ctx, &mut m, 0, TBS_TOOLTIPS, (100, 100), (150, 30));
                let tip = send(&ctx, &mut m, hwnd, TBM_GETTOOLTIPS, 0, 0) as u32;
                let tool = crate::win32::tooltips::with_tip(&ctx, tip, |t| t.tools[0].clone());
                assert_eq!((tool.flags, &tool.text, tool.wide), (0x63, &crate::win32::tooltips::TipText::Callback, true));
                send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 50);
                let thumb = rect_of(&ctx, &mut m, hwnd, TBM_GETTHUMBRECT);
                let x = (thumb.left + thumb.right) / 2;
                m.take();
                send(&ctx, &mut m, hwnd, 0x0201, 1, at(x, 12));
                let log = m.take();
                let shown = own.unwrap_or("50");
                assert!(log.contains(&"WM_NOTIFY -530 from the tooltip, wParam the trackbar, lpszText szText \"50\"".to_string()), "{log:?}");
                assert!(log.contains(&"WM_NOTIFY -521 from the tooltip, wParam the trackbar".to_string()), "{log:?}");
                let text = |hwnd: u32| crate::win32::tooltips::with_tip(&ctx, hwnd, |t| String::from_utf16_lossy(&t.text));
                assert_eq!(text(tip), shown);
                // Version 5 says TB_THUMBTRACK after the tip is shown.
                let first_show = log.iter().position(|l| l.contains("-521")).unwrap();
                if !themed {
                    let scrolled = log.iter().position(|l| l.starts_with("WM_HSCROLL code 5")).unwrap();
                    assert!(first_show < scrolled, "{log:?}");
                }
                // Put above the thumb, its middle at the thumb's.
                let w = ctx.shared.borrow().gui.window(tip).cloned().unwrap();
                assert_eq!((w.x - 100 + w.width / 2, w.y + w.height - 100), (x, 0), "{themed} {own:?}");
                send(&ctx, &mut m, hwnd, 0x0200, 1, at(x + 20, 12));
                let log = m.take();
                assert!(log.iter().any(|l| l.contains("lpszText szText \"67\"")), "{log:?}");
                assert_eq!(text(tip), own.unwrap_or("67"));
                send(&ctx, &mut m, hwnd, 0x0202, 0, at(x + 20, 12));
                let log = m.take();
                assert_eq!(log.first().map(String::as_str), Some("WM_NOTIFY -522 from the tooltip, wParam the trackbar"), "{log:?}");
                assert!(!ctx.shared.borrow().gui.window(tip).unwrap().visible);
            }
        }
        // The probe's lines say the same.
        for oracle in [ORACLE_982, ORACLE_982_V6] {
            assert!(oracle.contains("at rest: hidden, text \"\", window 0 x 0; the tool: flags 63, text LPSTR_TEXTCALLBACK"));
            assert!(oracle.contains("    the parent: WM_NOTIFY -530 from the tooltip, id the trackbar, wParam the trackbar\n     as the parent gets it: from the tooltip, id the trackbar, flags 63, lpszText szText \"50\", szText \"50\""));
            assert!(oracle.contains("the parent: WM_NOTIFY -521 from the tooltip") && oracle.contains("the parent: WM_NOTIFY -522 from the tooltip"));
            assert!(oracle.contains("then: shown, text \"mine\""));
        }
    }

    /// #982: the wheel does not ask with TRBN_THUMBPOSCHANGING, in either
    /// version, and a parent that would refuse changes nothing
    /// (`track982.c`, "wheel": "WM_MOUSEWHEEL -120: WM_HSCROLL code 4 pos
    /// 6"), replayed.
    #[test]
    fn the_wheel_moves_without_asking() {
        for (oracle, themed) in [(ORACLE_982, false), (ORACLE_982_V6, true)] {
            let lines = section_of(oracle, "wheel");
            let mut blocks = 0;
            let mut i = 0;
            while i < lines.len() {
                let Some(head) = lines[i].strip_prefix("  the wheel, style ") else {
                    i += 1;
                    continue;
                };
                blocks += 1;
                let style = hex(head.split(':').next().unwrap());
                let (ctx, mut m) = program(themed);
                m.refuse = head.contains("answering 1");
                let hwnd = track_at(&ctx, &mut m, 0, style, (10, 10), (150, 30));
                send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
                send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
                m.take();
                i += 1;
                while i < lines.len() && lines[i].starts_with("   WM_MOUSEWHEEL") {
                    let words: Vec<&str> = lines[i].split_whitespace().collect();
                    let delta: i32 = words[1].trim_end_matches(':').parse().unwrap();
                    if lines[i].contains("at the end") {
                        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 10);
                        m.take();
                    }
                    i += 1;
                    let expected: Vec<String> = lines[i..].iter().take_while(|l| l.starts_with("    ")).map(|l| l.trim().replace("from the trackbar", "from it")).collect();
                    i += expected.len();
                    let position = number(lines[i].trim().trim_start_matches("position "));
                    i += 1;
                    send(&ctx, &mut m, hwnd, 0x020A, ((delta as u32) & 0xFFFF) << 16, at(200, 200));
                    assert_eq!(m.take(), expected, "themed {themed}, {head}: {delta}");
                    assert_eq!(send(&ctx, &mut m, hwnd, TBM_GETPOS, 0, 0), position);
                }
            }
            assert_eq!(blocks, 3);
        }
    }

    /// #916: where the ticks and the selection are drawn, against the
    /// probe's pictures of Windows' (a `k` is a tick's pixel, an `H` the
    /// selection's): ticks 3 long a pixel from the thumb's end (the two
    /// at the range's ends 4), below it, above with TBS_TOP, both sides
    /// with TBS_BOTH, right and left of a vertical one; one tick a
    /// position (TBS_AUTOTICKS); the selection's two triangles and its
    /// bar between its ticks.
    #[test]
    fn ticks_and_the_selection_are_drawn_where_windows_draws_them() {
        let lines = section("pictures");
        let mut pictures = 0;
        for (index, line) in lines.iter().enumerate() {
            let Some(rest) = line.strip_prefix("  picture style ") else { continue };
            let kind = number(after(rest, "kind")[0]);
            // The focus rectangle's dots are another colour; a picture
            // with it says nothing new of the ticks.
            if kind != 0 && kind != 4 {
                continue;
            }
            let style = hex(rest.split_whitespace().next().unwrap());
            let ex_style = hex(after(rest, "ex")[0]);
            // (A WS_EX_LAYOUTRTL control's picture, read through its
            // mirrored DC, is the plain one: Windows draws it in its
            // client area's own terms and the DC turns it round, as OTW
            // does, #982.)
            let size = after(rest, "size");
            let (w, h) = (number(size[0]), number(size[1]));
            let (min, max) = after(rest, "range")[0].split_once("..").map(|(a, b)| (number(a), number(b))).unwrap();
            let (ctx, mut m, hwnd) = track(ex_style, style, (w, h));
            send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, (min as u32) | (max as u32) << 16);
            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, number(after(rest, "pos")[0]) as u32);
            if style & TBS_ENABLESELRANGE != 0 {
                send(&ctx, &mut m, hwnd, TBM_SETSEL, 1, 3 | 7 << 16);
            }
            if kind == 4 {
                send(&ctx, &mut m, hwnd, TBM_SETTHUMBLENGTH, 30, 0);
            }
            let pic = with_trackbar(&ctx, hwnd, |t| picture(t, (w, h)));
            let rows: Vec<&str> = lines[index + 1..].iter().take_while(|l| l.starts_with("   |")).map(|l| l.trim().trim_matches('|')).collect();
            assert_eq!((rows.len() as i32, rows[0].len() as i32), (h, w), "{rest}");
            let cells = |letter: u8| -> std::collections::BTreeSet<(i32, i32)> {
                rows.iter().enumerate().flat_map(|(y, row)| row.bytes().enumerate().filter(move |&(_, b)| b == letter).map(move |(x, _)| (x as i32, y as i32))).collect()
            };
            // What is inside the window: a low control cuts the end ticks.
            let of = |rects: &[Rect]| -> std::collections::BTreeSet<(i32, i32)> { rects.iter().flat_map(|r| (r.top..r.bottom).flat_map(move |y| (r.left..r.right).map(move |x| (x, y)))).filter(|&(x, y)| x >= 0 && y >= 0 && x < w && y < h).collect() };
            assert_eq!(of(&[pic.ticks.clone(), pic.marks.clone()].concat()), cells(b'k'), "the ticks of {rest}");
            assert_eq!(of(&pic.selection.into_iter().collect::<Vec<_>>()), cells(b'H'), "the selection of {rest}");
            pictures += 1;
        }
        assert_eq!(pictures, 10);
        // Painting draws inside the window and nowhere else.
        let (ctx, mut m, hwnd) = track(0, TBS_AUTOTICKS | TBS_ENABLESELRANGE, (150, 30));
        send(&ctx, &mut m, hwnd, 0x000F, 0, 0);
    }

    /// #916, comctl32 version 6 (the same probe built with the version 6
    /// manifest): a press on the thumb says nothing until it moves ("a
    /// press on the thumb (75, 11): (capture it); WM_HSCROLL code 5 pos 6
    /// from it" at the first move), and with TBS_NOTIFYBEFOREMOVE the
    /// parent is asked before each move ("TRBN_THUMBPOSCHANGING pos 4
    /// reason 0, TBM_GETPOS 5", then "WM_HSCROLL code 0 pos 0 from it,
    /// TBM_GETPOS 4"); answered nonzero the move is not made and the
    /// parent is told the key all the same ("TRBN_THUMBPOSCHANGING pos 4
    /// reason 0, TBM_GETPOS 5 (refused)", "WM_HSCROLL code 0 pos 0 from
    /// it, TBM_GETPOS 5"). Version 5 never asks (the keys' replay above).
    #[test]
    fn version_6_asks_before_a_move_and_is_silent_at_the_press() {
        let (ctx, mut m) = program(true);
        let hwnd = track_at(&ctx, &mut m, 0, TBS_NOTIFYBEFOREMOVE, (10, 10), (150, 30));
        send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
        send(&ctx, &mut m, hwnd, TBM_SETPAGESIZE, 0, 3);
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
        send(&ctx, &mut m, hwnd, 0x0100, 0x25, 0);
        assert_eq!(m.take(), ["TRBN_THUMBPOSCHANGING pos 4 reason 0, TBM_GETPOS 5", "WM_HSCROLL code 0 pos 0 from it, TBM_GETPOS 4"]);
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
        // "a press past the thumb (at 130 along): TRBN_THUMBPOSCHANGING
        // pos 8 reason 3, TBM_GETPOS 5".
        send(&ctx, &mut m, hwnd, 0x0201, 1, at(130, 15));
        send(&ctx, &mut m, hwnd, 0x0202, 0, at(130, 15));
        assert_eq!(m.take(), ["TRBN_THUMBPOSCHANGING pos 8 reason 3, TBM_GETPOS 5", "WM_HSCROLL code 3 pos 0 from it, TBM_GETPOS 8", "WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS 8", "NM_RELEASEDCAPTURE"]);
        // The thumb: silent at the press, asked at the move.
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
        send(&ctx, &mut m, hwnd, 0x0201, 1, at(75, 11));
        assert_eq!(m.take(), [""; 0]);
        send(&ctx, &mut m, hwnd, 0x0200, 1, at(81, 11));
        assert_eq!(m.take(), ["TRBN_THUMBPOSCHANGING pos 6 reason 5, TBM_GETPOS 5", "WM_HSCROLL code 5 pos 6 from it, TBM_GETPOS 6"]);
        send(&ctx, &mut m, hwnd, 0x0202, 0, at(81, 11));
        m.take();
        // Refused.
        m.refuse = true;
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
        send(&ctx, &mut m, hwnd, 0x0100, 0x25, 0);
        assert_eq!(m.take(), ["TRBN_THUMBPOSCHANGING pos 4 reason 0, TBM_GETPOS 5 (refused)", "WM_HSCROLL code 0 pos 0 from it, TBM_GETPOS 5"]);
        // At the end there is no move to ask about.
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 0);
        send(&ctx, &mut m, hwnd, 0x0100, 0x25, 0);
        assert_eq!(m.take(), ["WM_HSCROLL code 0 pos 0 from it, TBM_GETPOS 0"]);
        // Without the style version 6 does not ask.
        let plain = track_at(&ctx, &mut m, 0, 0, (10, 60), (150, 30));
        send(&ctx, &mut m, plain, 0x0100, 0x27, 0);
        assert_eq!(m.take(), ["WM_HSCROLL code 1 pos 0 from it, TBM_GETPOS 1"]);
    }

    #[test]
    fn the_notification_is_laid_out_as_windows_does() {
        assert_eq!((NMTRBTHUMBPOSCHANGING.size(false), NMTRBTHUMBPOSCHANGING.size(true)), (20, 32));
    }

    const ORACLE_1004: &str = include_str!("testdata/track1004-windows.txt");
    const ORACLE_1004_V6: &str = include_str!("testdata/track1004v6-windows.txt");

    /// What drew each pixel of Windows' picture `rows` (letters as the
    /// probes print them, `legend` the "X is bbggrr" lines): '.' the
    /// background, 't' a tick (c4c4c4), 'r' the channel's ring (d6d6d6),
    /// 'c' its inside (eaeae7), 'H' the selection, 'k' its triangles, 'f'
    /// a focus dot (0f0f0f), 'T' the thumb (the commonest other colour),
    /// 'e' the edge of its point (any other).
    fn windows_roles(rows: &[&str], legend: &[&str]) -> Vec<Vec<char>> {
        let colour_of = |letter: char| legend.iter().find_map(|l| l.trim().strip_prefix(&format!("{letter} is "))).map(|c| hex(c.trim()));
        let known = |letter: char| match letter {
            '.' | 'H' | 'k' => Some(letter),
            _ => match colour_of(letter) {
                Some(0xC4C4C4) => Some('t'),
                Some(0xD6D6D6) => Some('r'),
                Some(0xEAEAE7) => Some('c'),
                Some(0x0F0F0F) => Some('f'),
                _ => None,
            },
        };
        let mut counts = std::collections::BTreeMap::new();
        for row in rows {
            for letter in row.chars().filter(|&l| known(l).is_none()) {
                *counts.entry(letter).or_insert(0) += 1;
            }
        }
        let thumb = counts.iter().max_by_key(|(_, n)| **n).map(|(l, _)| *l);
        rows.iter().map(|row| row.chars().map(|l| known(l).unwrap_or(if Some(l) == thumb { 'T' } else { 'e' })).collect()).collect()
    }

    /// The same of OTW's picture of the trackbar `hwnd` (in a themed
    /// program), painted as it paints, read as its client area shows it
    /// (a mirrored one turned back, as a mirrored DC reads it).
    fn otw_roles(ctx: &ApiContext, m: &mut Parent, hwnd: u32, from: (i32, i32), size: (i32, i32)) -> Vec<Vec<char>> {
        invalidate(ctx, hwnd);
        user::update_window(ctx, m, hwnd);
        let t = with_trackbar(ctx, hwnd, |t| t.clone());
        let look = Look { themed: true, vertical: t.vertical(), ..Look::default() };
        let ticks = look.part(if t.vertical() { 10 } else { 9 }, 1).0;
        let (fill, ring) = look.part(if t.vertical() { 2 } else { 1 }, 1);
        let thumbs: Vec<Rgb> = (1..=5).flat_map(|state| (3..=8).map(move |part| (part, state))).map(|(part, state)| look.part(part, state).0).collect();
        let back = sys_color(15);
        let (w, h) = client_size(ctx, hwnd);
        let flipped = mirrored(ctx, hwnd);
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            (from.1..from.1 + size.1)
                .map(|y| {
                    (from.0..from.0 + size.0)
                        .map(|x| {
                            let x = if flipped { w - 1 - x } else { x };
                            let c = p.surface.get(p.ox + x, p.oy + y).unwrap() & 0xFF_FFFF;
                            let _ = h;
                            match c {
                                _ if c == back => '.',
                                _ if c == ticks => 't',
                                _ if c == ring => 'r',
                                _ if c == fill => 'c',
                                _ if c == sys_color(13) => 'H',
                                _ if c == sys_color(18) => 'k',
                                _ if c == back ^ 0xFF_FFFF => 'f',
                                _ if thumbs.contains(&c) => 'T',
                                _ => 'e',
                            }
                        })
                        .collect()
                })
                .collect()
        })
        .unwrap()
    }

    fn show(roles: &[Vec<char>]) -> String {
        roles.iter().map(|r| r.iter().collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    /// #1004: version 6 draws the theme's parts where and in the shapes
    /// Windows' theme draws them, every pixel of `trackbar916.c`'s
    /// version 6 pictures (11 of them: ticks below, above, both sides, a
    /// selection, the focus, vertical, both vertical with a selection, at
    /// the range's end, mirrored, a fixed thumb 30 long) by what drew
    /// it: the ticks, the channel's ring and inside, the selection and
    /// its triangles, the thumb and the half-coloured pixels at the ends
    /// of its point's lines, the focus's dots. The colours are OTW's
    /// built-in style's, not Windows' theme's.
    #[test]
    fn version_6_draws_the_themes_parts_where_windows_does() {
        let lines = section_of(ORACLE_V6, "pictures");
        let mut pictures = 0;
        for (index, line) in lines.iter().enumerate() {
            let Some(rest) = line.strip_prefix("  picture style ") else { continue };
            let kind = number(after(rest, "kind")[0]);
            let style = hex(rest.split_whitespace().next().unwrap());
            let ex_style = hex(after(rest, "ex")[0]);
            let size = after(rest, "size");
            let (w, h) = (number(size[0]), number(size[1]));
            let (min, max) = after(rest, "range")[0].split_once("..").map(|(a, b)| (number(a), number(b))).unwrap();
            let (ctx, mut m, hwnd) = track_in(true, ex_style, style, (w, h));
            send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, (min as u32) | (max as u32) << 16);
            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, number(after(rest, "pos")[0]) as u32);
            if style & TBS_ENABLESELRANGE != 0 {
                send(&ctx, &mut m, hwnd, TBM_SETSEL, 1, 3 | 7 << 16);
            }
            match kind {
                1 => drop(user::set_focus(&ctx, &mut m, hwnd)),
                4 => drop(send(&ctx, &mut m, hwnd, TBM_SETTHUMBLENGTH, 30, 0)),
                _ => {}
            }
            let rows: Vec<&str> = lines[index + 1..].iter().take_while(|l| l.starts_with("   |")).map(|l| l.trim().trim_matches('|')).collect();
            let legend: Vec<&str> = lines[index + 1 + rows.len()..].iter().take_while(|l| l.contains(" is ")).copied().collect();
            let windows = windows_roles(&rows, &legend);
            let otw = otw_roles(&ctx, &mut m, hwnd, (0, 0), (w, h));
            assert_eq!(show(&otw), show(&windows), "{rest}");
            pictures += 1;
        }
        assert_eq!(pictures, 11);
    }

    /// #1004: version 6's thumb in each state (`track1004.c`, "states":
    /// ticks below, above, both sides, none, vertical right, left and
    /// both; normal, hot, pressed, with the focus, disabled), its pixels
    /// and two round it, by what drew them; and its colour by the state:
    /// the focus draws it as normal, the pointer on it hot, a press
    /// pressed, a disabled control disabled (TUS_* of TKP_THUMB*), each
    /// another colour. The channel and the ticks are the same in every
    /// state.
    #[test]
    fn version_6_draws_the_thumb_in_its_state() {
        let lines = section_of(ORACLE_1004_V6, "states");
        let mut seen = 0;
        let mut colours = std::collections::BTreeMap::new();
        for (index, line) in lines.iter().enumerate() {
            let Some(rest) = line.strip_prefix("  state style ") else { continue };
            let style = hex(rest.split_whitespace().next().unwrap());
            let size = after(rest, "size");
            let (w, h) = (number(size[0]), number(size[1]));
            let kind = number(after(rest, "kind")[0]);
            let (ctx, mut m, hwnd) = track_in(true, 0, style, (w, h));
            send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 2);
            let thumb = rect_of(&ctx, &mut m, hwnd, TBM_GETTHUMBRECT);
            let expected: Vec<i32> = after(rest, "thumb")[..4].iter().map(|n| number(n)).collect();
            assert_eq!(vec![thumb.left, thumb.top, thumb.right, thumb.bottom], expected, "{rest}");
            let middle = at((thumb.left + thumb.right) / 2, (thumb.top + thumb.bottom) / 2);
            match kind {
                1 => drop(send(&ctx, &mut m, hwnd, 0x0200, 0, middle)),
                2 => drop(send(&ctx, &mut m, hwnd, 0x0201, 1, middle)),
                3 => drop(user::set_focus(&ctx, &mut m, hwnd)),
                4 => drop(user::enable_window(&ctx, &mut m, hwnd, false)),
                _ => {}
            }
            let from: Vec<i32> = after(lines[index + 1], "from").iter().map(|n| number(n)).collect();
            let rows: Vec<&str> = lines[index + 2..].iter().take_while(|l| l.starts_with("   |")).map(|l| l.trim().trim_matches('|')).collect();
            let legend: Vec<&str> = lines[index + 2 + rows.len()..].iter().take_while(|l| l.contains(" is ")).copied().collect();
            let windows = windows_roles(&rows, &legend);
            let otw = otw_roles(&ctx, &mut m, hwnd, (from[0], from[1]), (rows[0].len() as i32, rows.len() as i32));
            assert_eq!(show(&otw), show(&windows), "{rest}");
            let (x, y) = ((thumb.left + thumb.right) / 2, (thumb.top + thumb.bottom) / 2);
            let colour = {
                let mut shared = ctx.shared.borrow_mut();
                user::with_painter(&mut shared, hwnd, true, |p| p.surface.get(p.ox + x, p.oy + y).unwrap() & 0xFF_FFFF).unwrap()
            };
            colours.insert((style, kind), colour);
            seen += 1;
        }
        assert_eq!(seen, 35);
        for style in [1, 5, 9, 0x10, 3, 7, 0xB] {
            let of = |kind: i32| colours[&(style, kind)];
            assert_eq!(of(3), of(0), "style {style:x}: the focus draws it as normal");
            for kind in [1, 2, 4] {
                assert_ne!(of(kind), of(0), "style {style:x}, kind {kind}");
            }
        }
    }

    /// #1004: what the parent is sent while it paints (`track1004.c`,
    /// "background", replayed in both versions): WM_CTLCOLORSTATIC (lParam
    /// the control, its brush not used: the background stays
    /// COLOR_BTNFACE), then NM_CUSTOMDRAW; in version 6 with
    /// TBS_TRANSPARENTBKGND WM_ERASEBKGND and WM_PRINTCLIENT (PRF_CLIENT)
    /// between them, the viewport moved by the control's place in the
    /// parent (-10,-10), so the parent's picture shows behind the control
    /// where it is in the parent: its blue up to x 110 of the parent's
    /// client area, 100 of the control's, its yellow from there. Version
    /// 5 has no TBS_TRANSPARENTBKGND.
    #[test]
    fn the_parent_is_asked_for_its_colour_and_its_background() {
        for (oracle, themed) in [(ORACLE_1004, false), (ORACLE_1004_V6, true)] {
            let lines = section_of(oracle, "background");
            let mut blocks = 0;
            let mut i = 0;
            while i < lines.len() {
                let Some(head) = lines[i].strip_prefix("  background style ") else {
                    i += 1;
                    continue;
                };
                blocks += 1;
                let style = hex(head.split(':').next().unwrap());
                let own = head.contains("own brush");
                i += 2;
                let expected: Vec<String> = lines[i..].iter().take_while(|l| l.starts_with("    ")).map(|l| l.trim().to_string()).collect();
                i += expected.len();
                let rows: Vec<&str> = lines[i..].iter().take_while(|l| l.starts_with("   |")).map(|l| l.trim().trim_matches('|')).collect();
                let legend: Vec<&str> = lines[i + rows.len()..].iter().take_while(|l| l.contains(" is ")).copied().collect();
                let (ctx, mut m) = program(themed);
                m.own_background = own;
                let hwnd = track_at(&ctx, &mut m, 0, style, (10, 10), (150, 30));
                send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
                send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 2);
                invalidate(&ctx, hwnd);
                m.messages = true;
                user::update_window(&ctx, &mut m, hwnd);
                m.messages = false;
                assert_eq!(m.take(), expected, "themed {themed}: {head}");
                // The background where Windows' first row has it.
                let colour_of = |letter: char| match letter {
                    '.' => sys_color(15),
                    _ => {
                        let c = hex(legend.iter().find_map(|l| l.trim().strip_prefix(&format!("{letter} is "))).unwrap().trim());
                        (c & 0xFF) << 16 | (c & 0xFF00) | c >> 16
                    }
                };
                let mut shared = ctx.shared.borrow_mut();
                let row: Vec<Rgb> = user::with_painter(&mut shared, hwnd, true, |p| (0..rows[0].len() as i32).map(|x| p.surface.get(p.ox + x, p.oy).unwrap() & 0xFF_FFFF).collect()).unwrap();
                let want: Vec<Rgb> = rows[0].chars().map(colour_of).collect();
                assert_eq!(row, want, "themed {themed}: {head}");
            }
            assert_eq!(blocks, 5);
        }
    }

    /// #1004: WM_PRINTCLIENT and WM_PAINT with a DC (`track1004.c`,
    /// "print"): the control draws the same picture into the DC given
    /// (a memory DC; "pixels differing from the screen's: 0"), the parent
    /// asked as for a paint; WM_PAINT with a DC leaves the window as
    /// invalid as it was ("after it: invalid 0 0 150 30").
    #[test]
    fn a_dc_given_gets_the_same_picture() {
        for (oracle, themed) in [(ORACLE_1004, false), (ORACLE_1004_V6, true)] {
            let lines = section_of(oracle, "print");
            let mut blocks = 0;
            let mut i = 0;
            while i < lines.len() {
                let Some(head) = lines[i].strip_prefix("  print style ") else {
                    i += 1;
                    continue;
                };
                blocks += 1;
                i += 1;
                let style = hex(head.split(':').next().unwrap());
                let (ctx, mut m) = program(themed);
                m.own_background = head.contains("own background");
                let hwnd = track_at(&ctx, &mut m, 0, style, (10, 10), (150, 30));
                send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
                send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 2);
                invalidate(&ctx, hwnd);
                user::update_window(&ctx, &mut m, hwnd);
                let screen: Vec<Rgb> = {
                    let mut shared = ctx.shared.borrow_mut();
                    user::with_painter(&mut shared, hwnd, true, |p| (0..30).flat_map(|y| (0..150).map(move |x| (x, y))).map(|(x, y)| p.surface.get(p.ox + x, p.oy + y).unwrap() & 0xFF_FFFF).collect()).unwrap()
                };
                let gdi = |m: &mut Parent, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, m, "GDI32.dll", &crate::win32::ImportName::ByName(name.into()), args, 0).unwrap().value;
                let dc = gdi(&mut m, "CreateCompatibleDC", &[0]);
                let bitmap = gdi(&mut m, "CreateBitmap", &[150, 30, 1, 32, 0]);
                gdi(&mut m, "SelectObject", &[dc, bitmap]);
                for (step, msg) in [("WM_PRINTCLIENT PRF_CLIENT", WM_PRINTCLIENT), ("WM_PAINT with the DC, the control invalidated first", 0x000F)] {
                    assert_eq!(lines[i].trim(), format!("{step}:"));
                    i += 1;
                    let expected: Vec<String> = lines[i..].iter().take_while(|l| l.starts_with("    ")).map(|l| l.trim().to_string()).collect();
                    i += expected.len();
                    gdi(&mut m, "PatBlt", &[dc, 0, 0, 150, 30, 0x00FF_0062]);
                    if msg == 0x000F {
                        invalidate(&ctx, hwnd);
                    }
                    m.messages = true;
                    let answer = send(&ctx, &mut m, hwnd, msg, dc, 4);
                    m.messages = false;
                    let mut got = m.take();
                    got.push(format!("answered {answer}"));
                    assert_eq!(got, expected, "themed {themed}, {head}: {step}");
                    if msg == 0x000F {
                        assert_eq!(lines[i].trim(), "after it: invalid 0 0 150 30");
                        i += 1;
                        let shared = ctx.shared.borrow();
                        assert!(!shared.gui.window(hwnd).unwrap().update.is_empty(), "still invalid");
                    }
                    assert_eq!(lines[i].trim(), "pixels differing from the screen's: 0");
                    i += 1;
                    let shared = ctx.shared.borrow();
                    let surface = shared.gdi.bitmap_surface(bitmap).unwrap();
                    let drawn: Vec<Rgb> = (0..30).flat_map(|y| (0..150).map(move |x| (x, y))).map(|(x, y)| surface.get(x, y).unwrap() & 0xFF_FFFF).collect();
                    assert!(drawn == screen, "themed {themed}, {head}: {step}: {} pixels differ", drawn.iter().zip(&screen).filter(|(a, b)| a != b).count());
                }
            }
            assert_eq!(blocks, 2);
        }
    }

    /// #1004: the tooltip's NM_CUSTOMDRAW goes through the trackbar to its
    /// parent (`track1004.c`, "tipdraw": "the parent: NM_CUSTOMDRAW from
    /// the tooltip, wParam the trackbar, id the trackbar, PREPAINT ...;
    /// answered 10", then "the trackbar answered 0"), whatever the parent
    /// answers the trackbar answers 0.
    #[test]
    fn the_tooltips_custom_draw_goes_on_to_the_parent() {
        use crate::win32::header::{NMCD_STAGE, NMCUSTOMDRAW, NM_CUSTOMDRAW};
        for oracle in [ORACLE_1004, ORACLE_1004_V6] {
            let lines: Vec<&str> = section_of(oracle, "tipdraw");
            let passed: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].starts_with("    the parent: NM_CUSTOMDRAW from the tooltip, wParam the trackbar, id the trackbar,")).collect();
            assert!(passed.len() >= 12 && passed.iter().any(|&i| lines[i].ends_with("answered 30")));
            for i in passed {
                assert_eq!(lines[i + 1], "    the trackbar answered 0");
                assert!(lines[i - 1].starts_with("    the trackbar: NM_CUSTOMDRAW from the tooltip"));
            }
        }
        for themed in [false, true] {
            for answer in [0, CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT] {
                let (ctx, mut m) = program(themed);
                m.tip_answer = answer;
                let hwnd = track_at(&ctx, &mut m, 0, TBS_TOOLTIPS, (150, 120), (150, 30));
                let tip = send(&ctx, &mut m, hwnd, TBM_GETTOOLTIPS, 0, 0) as u32;
                let block = BUF + 0x100;
                let view = View::new(&m, &NMCUSTOMDRAW, block);
                for (field, value) in [(0, tip), (1, hwnd), (2, NM_CUSTOMDRAW), (NMCD_STAGE, CDDS_PREPAINT)] {
                    view.set(&mut m, field, value);
                }
                m.take();
                assert_eq!(send(&ctx, &mut m, hwnd, WM_NOTIFY, hwnd, block), 0, "themed {themed}, answered {answer:x}");
                assert_eq!(m.take(), vec!["WM_NOTIFY -12 from the tooltip, wParam the trackbar".to_string()]);
            }
        }
    }

    /// #1004: version 6's thumb is hot while the pointer is on it, and no
    /// longer when it leaves (WM_MOUSELEAVE, watched for); not when the
    /// control is disabled, and never in version 5.
    #[test]
    fn the_thumb_is_hot_under_the_pointer() {
        for themed in [false, true] {
            let (ctx, mut m, hwnd) = track_in(themed, 0, TBS_AUTOTICKS, (150, 30));
            let thumb = rect_of(&ctx, &mut m, hwnd, TBM_GETTHUMBRECT);
            let on = at((thumb.left + thumb.right) / 2, 10);
            send(&ctx, &mut m, hwnd, 0x0200, 0, on);
            assert_eq!(with_trackbar(&ctx, hwnd, |t| t.hot), themed);
            if themed {
                assert_eq!(ctx.shared.borrow().gui.mouse_leave, hwnd, "watched");
            }
            send(&ctx, &mut m, hwnd, 0x0200, 0, at(140, 10));
            assert!(!with_trackbar(&ctx, hwnd, |t| t.hot), "off the thumb");
            send(&ctx, &mut m, hwnd, 0x0200, 0, on);
            send(&ctx, &mut m, hwnd, user::WM_MOUSELEAVE, 0, 0);
            assert!(!with_trackbar(&ctx, hwnd, |t| t.hot), "left");
            user::enable_window(&ctx, &mut m, hwnd, false);
            send(&ctx, &mut m, hwnd, 0x0200, 0, on);
            assert!(!with_trackbar(&ctx, hwnd, |t| t.hot), "disabled");
        }
    }

    /// #1004: the focus's dotted rectangle is DrawFocusRect's: the edge's
    /// pixels whose x + y is odd inverted (0f0f0f on f0f0f0, both
    /// versions, `track1004.c`'s "the focus" pictures: "A.A.A" along the
    /// top from x 1).
    #[test]
    fn the_focus_is_drawn_as_drawfocusrect_draws_it() {
        for (oracle, themed) in [(ORACLE_1004, false), (ORACLE_1004_V6, true)] {
            assert!(oracle.contains("  state style 1 size 150 30 kind 3: ticks below, the focus; thumb 33 2 44 "));
            let (ctx, mut m, hwnd) = track_in(themed, 0, TBS_AUTOTICKS, (150, 30));
            user::set_focus(&ctx, &mut m, hwnd);
            invalidate(&ctx, hwnd);
            user::update_window(&ctx, &mut m, hwnd);
            let back = sys_color(15);
            let mut shared = ctx.shared.borrow_mut();
            let edge: Vec<(i32, i32, Rgb)> = user::with_painter(&mut shared, hwnd, true, |p| {
                let mut v = Vec::new();
                for x in 0..150 {
                    for y in [0, 29] {
                        v.push((x, y, p.surface.get(p.ox + x, p.oy + y).unwrap() & 0xFF_FFFF));
                    }
                }
                for y in 1..29 {
                    for x in [0, 149] {
                        v.push((x, y, p.surface.get(p.ox + x, p.oy + y).unwrap() & 0xFF_FFFF));
                    }
                }
                v
            })
            .unwrap();
            for (x, y, c) in edge {
                assert_eq!(c, if (x + y) & 1 == 1 { back ^ 0xFF_FFFF } else { back }, "themed {themed} at {x}, {y}");
            }
        }
    }
}
