//! COMCTL32's tooltip control (tooltips_class32, TOOLTIPS_CLASS, #729): a
//! topmost popup that shows a line or a few of text about the "tool" the
//! pointer rests on.
//!
//! A program adds tools (TTM_ADDTOOLA/W): a rectangle of a window, or a
//! whole window (TTF_IDISHWND), with text kept here as UTF-16 (an A
//! message's through the code page), a string resource, or asked for
//! when shown (LPSTR_TEXTCALLBACK: TTN_GETDISPINFOA/W to the tool's
//! window, in the character set its WM_NOTIFYFORMAT answered, then to its
//! parent if that gave nothing). The tooltip sees the pointer through the
//! mouse messages relayed to it (TTM_RELAYEVENT, or its own subclass of
//! the tool's window with TTF_SUBCLASS): resting on a tool for the
//! initial delay shows it below the pointer (TTN_SHOW first), moving
//! off it, a click or the autopop delay hides it (TTN_POP). A tracking
//! tooltip (TTF_TRACK) shows where TTM_TRACKPOSITION says while
//! TTM_TRACKACTIVATE holds it. TTM_SETMAXTIPWIDTH breaks its text into
//! lines between words; TTS_BALLOON draws it as a balloon with a stem.
//!
//! A toolbar with TBSTYLE_TOOLTIPS and a status bar with SBT_TOOLTIPS make
//! their own tooltip (`toolbar_message`, `status_message`): a tool for
//! each button or part, its text asked of the toolbar's or status bar's
//! parent (TTN_GETDISPINFO with the button's command).
//!
//! What the messages answer, the structure sizes it takes, the delays,
//! where it shows and how big it is are Windows' as Wine's tests find
//! them (dlls/comctl32/tests/tooltips.c), the behaviour Wine's
//! tooltips.c and toolbar.c.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    commctrl::LabelFont,
    header::{CDDS_POSTPAINT, CDDS_PREPAINT, CDRF_NEWFONT, CDRF_NOTIFYPOSTPAINT, CDRF_SKIPDEFAULT},
    gdi::sys_color,
    gfx::{self, Rect, Region},
    ttfont::FaceLine,
    unicode, user,
    x64::{Layout, View, F},
    ApiContext, GuestMemory,
};

pub const TTM_ACTIVATE: u32 = 0x401;
pub const TTM_SETDELAYTIME: u32 = 0x403;
pub const TTM_ADDTOOLA: u32 = 0x404;
pub const TTM_DELTOOLA: u32 = 0x405;
pub const TTM_NEWTOOLRECTA: u32 = 0x406;
pub const TTM_RELAYEVENT: u32 = 0x407;
pub const TTM_GETTOOLINFOA: u32 = 0x408;
pub const TTM_SETTOOLINFOA: u32 = 0x409;
pub const TTM_HITTESTA: u32 = 0x40A;
pub const TTM_GETTEXTA: u32 = 0x40B;
pub const TTM_UPDATETIPTEXTA: u32 = 0x40C;
pub const TTM_GETTOOLCOUNT: u32 = 0x40D;
pub const TTM_ENUMTOOLSA: u32 = 0x40E;
pub const TTM_GETCURRENTTOOLA: u32 = 0x40F;
pub const TTM_WINDOWFROMPOINT: u32 = 0x410;
pub const TTM_TRACKACTIVATE: u32 = 0x411;
pub const TTM_TRACKPOSITION: u32 = 0x412;
pub const TTM_SETTIPBKCOLOR: u32 = 0x413;
pub const TTM_SETTIPTEXTCOLOR: u32 = 0x414;
pub const TTM_GETDELAYTIME: u32 = 0x415;
pub const TTM_GETTIPBKCOLOR: u32 = 0x416;
pub const TTM_GETTIPTEXTCOLOR: u32 = 0x417;
pub const TTM_SETMAXTIPWIDTH: u32 = 0x418;
pub const TTM_GETMAXTIPWIDTH: u32 = 0x419;
pub const TTM_SETMARGIN: u32 = 0x41A;
pub const TTM_GETMARGIN: u32 = 0x41B;
pub const TTM_POP: u32 = 0x41C;
pub const TTM_UPDATE: u32 = 0x41D;
pub const TTM_GETBUBBLESIZE: u32 = 0x41E;
pub const TTM_ADJUSTRECT: u32 = 0x41F;
pub const TTM_SETTITLEA: u32 = 0x420;
pub const TTM_SETTITLEW: u32 = 0x421;
pub const TTM_POPUP: u32 = 0x422;
pub const TTM_GETTITLE: u32 = 0x423;
pub const TTM_ADDTOOLW: u32 = 0x432;
pub const TTM_DELTOOLW: u32 = 0x433;
pub const TTM_NEWTOOLRECTW: u32 = 0x434;
pub const TTM_GETTOOLINFOW: u32 = 0x435;
pub const TTM_SETTOOLINFOW: u32 = 0x436;
pub const TTM_HITTESTW: u32 = 0x437;
pub const TTM_GETTEXTW: u32 = 0x438;
pub const TTM_UPDATETIPTEXTW: u32 = 0x439;
pub const TTM_ENUMTOOLSW: u32 = 0x43A;
pub const TTM_GETCURRENTTOOLW: u32 = 0x43B;

pub const TTF_IDISHWND: u32 = 0x1;
pub const TTF_CENTERTIP: u32 = 0x2;
pub const TTF_SUBCLASS: u32 = 0x10;
pub const TTF_TRACK: u32 = 0x20;
pub const TTF_ABSOLUTE: u32 = 0x80;
pub const TTF_TRANSPARENT: u32 = 0x100;
pub const TTF_DI_SETITEM: u32 = 0x8000;

pub const TTS_ALWAYSTIP: u32 = 0x1;
pub const TTS_NOPREFIX: u32 = 0x2;
pub const TTS_BALLOON: u32 = 0x40;

pub const TTDT_AUTOMATIC: u32 = 0;
pub const TTDT_RESHOW: u32 = 1;
pub const TTDT_AUTOPOP: u32 = 2;
pub const TTDT_INITIAL: u32 = 3;

pub const TTN_GETDISPINFOA: u32 = -520i32 as u32;
pub const TTN_GETDISPINFOW: u32 = -530i32 as u32;
pub const TTN_SHOW: u32 = -521i32 as u32;
pub const TTN_POP: u32 = -522i32 as u32;
/// NM_TOOLTIPSCREATED: a control made its tooltip (NMTOOLTIPSCREATED).
pub const NM_TOOLTIPSCREATED: u32 = -19i32 as u32;
/// TBN_GETINFOTIPA/W: a toolbar asks its parent for a button's tip first.
pub const TBN_GETINFOTIPA: u32 = -718i32 as u32;
pub const TBN_GETINFOTIPW: u32 = -719i32 as u32;

/// SB_SETTIPTEXTA/W, SB_GETTIPTEXTA/W: a status bar part's tip.
pub const SB_SETTIPTEXTA: u32 = 0x410;
pub const SB_SETTIPTEXTW: u32 = 0x411;
pub const SB_GETTIPTEXTA: u32 = 0x412;
pub const SB_GETTIPTEXTW: u32 = 0x413;
/// SB_GETTOOLTIPS? No such message: a status bar's tooltip is its own.
pub const SBT_TOOLTIPS: u32 = 0x800;
pub const TBSTYLE_TOOLTIPS: u32 = 0x100;
const TB_GETTOOLTIPS: u32 = 0x423;
const TB_SETTOOLTIPS: u32 = 0x424;
const TBSTYLE_EX_MIXEDBUTTONS: u32 = 0x8;
const BTNS_SHOWTEXT: u8 = 0x40;

const WM_NOTIFY: u32 = 0x004E;
const WM_NOTIFYFORMAT: u32 = 0x0055;
const NF_QUERY: u32 = 3;
const NFR_ANSI: u32 = 1;
const NFR_UNICODE: u32 = 2;
const WM_MOUSEMOVE: u32 = 0x0200;
const WS_POPUP: u32 = 0x8000_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_DLGFRAME: u32 = 0x0040_0000;
const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
const WS_EX_TOOLWINDOW: u32 = 0x80;
const HWND_TOPMOST: u32 = 0xFFFF_FFFF;
const SWP_NOSIZE: u32 = 0x1;
const SWP_NOMOVE: u32 = 0x2;
const SWP_NOZORDER: u32 = 0x4;
const SWP_NOACTIVATE: u32 = 0x10;
const SWP_SHOWWINDOW: u32 = 0x40;
const SWP_HIDEWINDOW: u32 = 0x80;
const HTTRANSPARENT: u32 = -1i32 as u32;

/// The timers: the initial delay, autopop, and the check that the
/// pointer is still on the tool shown.
const TIMER_SHOW: u64 = 1;
const TIMER_POP: u64 = 2;
const TIMER_LEAVE: u64 = 3;

/// GetDoubleClickTime: the delays follow from it (TTDT_AUTOMATIC).
const DOUBLE_CLICK_TIME: u32 = 500;

/// From the window's edge to the text, plain and as a balloon.
pub const NORMAL_TEXT_MARGIN: i32 = 2;
pub const BALLOON_TEXT_MARGIN: i32 = NORMAL_TEXT_MARGIN + 8;
const BALLOON_ROUNDEDNESS: i32 = 20;
pub const BALLOON_STEMHEIGHT: i32 = 13;
const BALLOON_STEMWIDTH: i32 = 10;
const BALLOON_STEMINDENT: i32 = 20;
/// TTM_ADJUSTRECT puts 12, 9, 11 and 8 round a balloon's text rectangle,
/// where the text is drawn (comctl32 version 5 and 6, #971:
/// `scripts/windows-oracle/tabs968.c`, run 50496630221, kept as
/// `testdata/tabs968-windows.txt`).
const BALLOON_ADJUST: (i32, i32, i32, i32) = (12, 9, 11, 8);
/// Version 6's balloon title: the theme's TTP_BALLOONTITLE font, Segoe
/// UI -16 (21 high), on a row a pixel higher (#981, tabs980).
const BALLOON_TITLE_FACE_V6: i32 = 21;
const BALLOON_TITLE_ROW_V6: i32 = 22;

/// A balloon's window size (#981: `scripts/windows-oracle/tabs980.c`,
/// run 50505513634, kept as `testdata/tabs980-windows.txt` and
/// `tabs980v6-windows.txt`) for its text `text` (DT_CALCRECT's width and
/// height) in a font `font_height` high, a title `title_width` wide
/// (version 5: in the bold of the tip's font; version 6: in the theme's
/// title font), the title's icon (TTM_SETTITLE's wParam) and
/// TTM_SETMARGIN's margins.
///
/// The text, its title row and the margins above and below make a room
/// `c` high; the window is `c` and 26 + ⌈c / 3⌉ high, but no more than
/// `c` and 40 (version 6: 25 + ⌊(c + 1) / 3⌋, no more than 39): a line
/// of 15 makes a balloon 46 high, two 66, three 85, then 15 more a line.
/// It is 26 wider than the text or title (version 6: 25), the title's
/// icon and the margins either side. Version 5's title row is the font's
/// height (16 with an icon, of any size, when that is more) and 6, its
/// icon and 8 beside the text and title; version 6's row is 22, its icon
/// 16 and 5 (TTI_*_LARGE: 32 and 5), and it has no margins.
pub fn balloon_size(themed: bool, text: (i32, i32), font_height: i32, title_width: Option<i32>, icon: u32, margin: Rect) -> (i32, i32) {
    let margin = if themed { Rect::default() } else { margin };
    let (row, beside) = match (title_width, themed) {
        (None, _) => (0, 0),
        (Some(_), false) => (font_height.max(if icon != 0 { 16 } else { 0 }) + 6, if icon != 0 { 16 + 8 } else { 0 }),
        (Some(_), true) => (BALLOON_TITLE_ROW_V6, if icon == 0 { 0 } else if (4..=6).contains(&icon) { 32 + 5 } else { 16 + 5 }),
    };
    let room = text.1 + row + margin.top + margin.bottom;
    let (over_w, over_h) = if themed { (25, (25 + (room + 1) / 3).min(39)) } else { (26, (26 + (room + 2) / 3).min(40)) };
    (text.0.max(title_width.unwrap_or(0)) + beside + over_w + margin.left + margin.right, room + over_h)
}
/// Where a balloon `size` (its window's) draws its title and text, the
/// rectangle NM_CUSTOMDRAW's CDDS_POSTPAINT tells (#1041; Windows Server
/// 2025 and 2022, `scripts/windows-oracle/tip1041.c`, run 50546953512,
/// kept as `testdata/tip1041-windows.txt` and `tip1041v6-windows.txt`):
/// TTM_ADJUSTRECT's 12, 9, 11 and 8 in from the window's sides and the
/// margins (version 6 has none) inside them; with the stem at the top
/// the whole rectangle moved down so that its top is the window's
/// height less the room `room` (the text, its title row and the
/// margins) and 11 (version 6: 10), the margin's top below that. So it
/// reaches past the window's bottom: "A tip" (a line of 15) in a
/// balloon of 51 x 46 is 12 20 39 48 (version 6, 50 x 45: 12 20 39 48),
/// two lines in 176 x 66 12 25 165 74; above its point (the stem at the
/// bottom) 12 9 39 37.
pub fn balloon_text_rect(themed: bool, size: (i32, i32), room: i32, below: bool, margin: Rect) -> Rect {
    let (left, top, right, bottom) = BALLOON_ADJUST;
    let rect = Rect::new(left + margin.left, top + margin.top, size.0 - right - margin.right, size.1 - bottom - margin.bottom);
    if !below {
        return rect;
    }
    let room = room + margin.top + margin.bottom;
    let down = size.1 - room - if themed { 10 } else { 11 } - top;
    rect.offset(0, down)
}

/// A balloon's rectangles (`balloon_text_rect`): the one NM_CUSTOMDRAW
/// tells, where its title is drawn (its icon's room in from the left)
/// and where its text is (under the title row `title_row`; version 6's
/// in line with the title, version 5's at the left). tip1041: "Title"
/// with TTI_INFO in version 5 at 36,28, its text at 12,50; in version
/// 6 at 33,27 and 33,49.
pub fn balloon_layout(themed: bool, size: (i32, i32), text_height: i32, title_row: Option<i32>, icon: u32, below: bool, margin: Rect) -> (Rect, Option<(i32, i32)>, Rect) {
    let rect = balloon_text_rect(themed, size, text_height + title_row.unwrap_or(0), below, margin);
    let indent = balloon_icon_indent(themed, icon, title_row.is_some());
    let mut text = rect;
    let title = title_row.map(|row| {
        text.top += row;
        (rect.left + indent, rect.top)
    });
    if themed {
        text.left += indent;
    }
    (rect, title, text)
}

/// How far right of the text rectangle's left a balloon's title starts
/// for its icon (tip1041: version 5's 16 and 8 for any icon, version 6's
/// 16 and 5, 32 and 5 for TTI_*_LARGE); version 6's text under it too.
fn balloon_icon_indent(themed: bool, icon: u32, titled: bool) -> i32 {
    match (titled, icon, themed) {
        (false, _, _) | (_, 0, _) => 0,
        (_, _, false) => 16 + 8,
        (_, 4..=6, true) => 32 + 5,
        _ => 16 + 5,
    }
}

/// How far left of the point TTM_TRACKPOSITION gives a tracking balloon
/// without TTF_ABSOLUTE starts (#971, tabs917: 584 for 600).
const BALLOON_TRACK_INDENT: i32 = 16;
const BALLOON_TITLE_TEXT_SPACING: i32 = 8;
/// The ANSI text TTM_GETTEXTA and TTM_ENUMTOOLSA give: 80 bytes at most.
const MAX_TEXT_SIZE_A: usize = 80;
/// INFOTIPSIZE: the longest tip text.
const INFOTIPSIZE: usize = 1024;

/// TTTOOLINFO: cbSize, uFlags, hwnd, uId, rect, hinst, lpszText, lParam,
/// lpReserved.
pub const TOOLINFO: Layout = Layout::new(&[F::D, F::D, F::P, F::P, F::A(4), F::P, F::P, F::P, F::P]);
const TI_SIZE: usize = 0;
const TI_FLAGS: usize = 1;
const TI_HWND: usize = 2;
const TI_ID: usize = 3;
const TI_RECT: usize = 4;
const TI_HINST: usize = 5;
const TI_TEXT: usize = 6;
const TI_LPARAM: usize = 7;
#[cfg(test)]
const TI_RESERVED: usize = 8;

/// TTTOOLINFO_V1_SIZE (to lpszText), _V2_SIZE (lParam), _V3_SIZE (all).
pub fn v1_size(x64: bool) -> u32 {
    if x64 { 56 } else { 40 }
}
pub fn v2_size(x64: bool) -> u32 {
    if x64 { 64 } else { 44 }
}
pub fn v3_size(x64: bool) -> u32 {
    TOOLINFO.size(x64)
}

/// TTHITTESTINFO: hwnd, pt, then a TTTOOLINFO.
const HITTESTINFO: Layout = Layout::new(&[F::P, F::D, F::D, F::AlignP, F::D]);

/// NMTTDISPINFOA/W: NMHDR, lpszText, szText[80], hinst, uFlags, lParam.
pub const DISPINFO_A: Layout = Layout::new(&[F::P, F::P, F::D, F::P, F::Bytes(80), F::P, F::D, F::P]);
pub const DISPINFO_W: Layout = Layout::new(&[F::P, F::P, F::D, F::P, F::Bytes(160), F::P, F::D, F::P]);
pub const DI_CODE: usize = 2;
pub const DI_TEXT: usize = 3;
pub const DI_SZTEXT: usize = 4;
pub const DI_HINST: usize = 5;
pub const DI_FLAGS: usize = 6;
pub const DI_LPARAM: usize = 7;

/// NMTBGETINFOTIP: NMHDR, pszText, cchTextMax, iItem, lParam.
const GETINFOTIP: Layout = Layout::new(&[F::P, F::P, F::D, F::P, F::D, F::D, F::P]);
/// NMTOOLTIPSCREATED: NMHDR, hwndToolTips.
const TOOLTIPSCREATED: Layout = Layout::new(&[F::P, F::P, F::D, F::P]);

/// What a tool's text is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum TipText {
    #[default]
    None,
    /// LPSTR_TEXTCALLBACK: asked for when shown.
    Callback,
    /// A string resource of the tool's hinst.
    Resource(u32),
    Units(Vec<u16>),
}

/// A tool.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tool {
    pub flags: u32,
    /// TTF_SUBCLASS and TTF_IDISHWND as added: the subclass made then.
    pub internal: u32,
    pub hwnd: u32,
    pub id: u64,
    pub rect: Rect,
    pub hinst: u32,
    pub text: TipText,
    pub lparam: u64,
    /// TTN_GETDISPINFOW (the tool's window answered NFR_UNICODE), else A.
    pub wide: bool,
}

impl Tool {
    /// The window the tool is (TTF_IDISHWND) or is in.
    pub fn window(&self) -> u32 {
        if self.flags & TTF_IDISHWND != 0 { self.id as u32 } else { self.hwnd }
    }
}

/// A tooltip's state.
#[derive(Clone, Debug)]
pub struct Tooltip {
    pub tools: Vec<Tool>,
    pub active: bool,
    pub tracking: bool,
    /// TTM_SETMAXTIPWIDTH (-1: one line).
    pub max_width: i32,
    /// The tool under the pointer at the last mouse move.
    pub tool: Option<usize>,
    /// The tool shown.
    pub current: Option<usize>,
    pub track_tool: Option<usize>,
    pub reshow: u32,
    pub autopop: u32,
    pub initial: u32,
    pub margin: Rect,
    /// COLORREFs.
    pub back: u32,
    pub fore: u32,
    pub track_pos: (i32, i32),
    /// The text shown.
    pub text: Vec<u16>,
    pub title: Vec<u16>,
    pub title_icon: u32,
    /// The balloon is below its tool (its stem at the top).
    pub below: bool,
    /// The balloon's stem's tip, from the window's left.
    pub stem: i32,
    pub font: u32,
    /// The tool whose tip was shown last: the one told of its drawing
    /// (#1013).
    pub drawn_tool: Option<usize>,
}

impl Default for Tooltip {
    fn default() -> Self {
        let mut tip = Self {
            tools: Vec::new(),
            active: true,
            tracking: false,
            max_width: -1,
            tool: None,
            current: None,
            track_tool: None,
            reshow: 0,
            autopop: 0,
            initial: 0,
            margin: Rect::default(),
            back: gfx::rgb_to_colorref(sys_color(24)),
            fore: gfx::rgb_to_colorref(sys_color(23)),
            track_pos: (0, 0),
            text: Vec::new(),
            title: Vec::new(),
            title_icon: 0,
            below: true,
            stem: 0,
            font: 0,
            drawn_tool: None,
        };
        tip.set_delay(TTDT_AUTOMATIC, 0);
        tip
    }
}

impl Tooltip {
    /// TTM_SETDELAYTIME: TTDT_AUTOMATIC sets all three from one (the
    /// reshow a fifth, autopop ten times); a negative time is the default.
    pub fn set_delay(&mut self, which: u32, time: i32) {
        match which {
            TTDT_AUTOMATIC => {
                let time = if time <= 0 { DOUBLE_CLICK_TIME as i32 } else { time };
                self.reshow = (time / 5) as u32;
                self.autopop = (time * 10) as u32;
                self.initial = time as u32;
            }
            TTDT_RESHOW => self.reshow = if time < 0 { DOUBLE_CLICK_TIME / 5 } else { time as u32 },
            TTDT_AUTOPOP => self.autopop = if time < 0 { DOUBLE_CLICK_TIME * 10 } else { time as u32 },
            TTDT_INITIAL => self.initial = if time < 0 { DOUBLE_CLICK_TIME } else { time as u32 },
            _ => {}
        }
    }

    /// TTM_GETDELAYTIME (TTDT_AUTOMATIC gives the initial), -1 for another.
    pub fn delay(&self, which: u32) -> u32 {
        match which {
            TTDT_RESHOW => self.reshow,
            TTDT_AUTOPOP => self.autopop,
            TTDT_INITIAL | TTDT_AUTOMATIC => self.initial,
            _ => u32::MAX,
        }
    }

    /// The tool a TTTOOLINFO names: by window and id, else (TTF_IDISHWND)
    /// by id alone.
    pub fn find(&self, hwnd: u32, id: u64) -> Option<usize> {
        self.tools
            .iter()
            .position(|t| t.flags & TTF_IDISHWND == 0 && t.hwnd == hwnd && t.id == id)
            .or_else(|| self.tools.iter().position(|t| t.flags & TTF_IDISHWND != 0 && t.id == id))
    }

    /// The tool at (x, y) of window `hwnd`'s client area: a rectangle of
    /// it, else the window itself (TTF_IDISHWND).
    pub fn tool_at(&self, hwnd: u32, x: i32, y: i32) -> Option<usize> {
        self.tools
            .iter()
            .position(|t| t.flags & TTF_IDISHWND == 0 && t.hwnd == hwnd && t.rect.contains(x, y))
            .or_else(|| self.tools.iter().position(|t| t.flags & TTF_IDISHWND != 0 && t.id as u32 == hwnd))
    }

    /// A tool gone: the indexes after it one less, its own none.
    fn remove(&mut self, index: usize) -> Tool {
        let tool = self.tools.remove(index);
        let shift = |slot: &mut Option<usize>| {
            *slot = match *slot {
                Some(i) if i == index => None,
                Some(i) if i > index => Some(i - 1),
                other => other,
            }
        };
        shift(&mut self.tool);
        shift(&mut self.track_tool);
        shift(&mut self.current);
        shift(&mut self.drawn_tool);
        tool
    }
}

/// The tooltips a control made itself (a toolbar's, a status bar's) and
/// what SB_SETTIPTEXT gave a status bar's parts.
#[derive(Clone, Debug, Default)]
pub struct ControlTip {
    pub tip: u32,
    pub texts: std::collections::HashMap<u32, Vec<u16>>,
}

pub fn with_tip<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut Tooltip) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().tooltips.entry(hwnd).or_default())
}

pub fn is_tooltip(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.ext.find::<crate::win32::comctl32::Controls>().is_some_and(|c| c.tooltips.contains_key(&hwnd))
}

fn control_tip(ctx: &ApiContext, control: u32) -> Option<ControlTip> {
    ctx.shared.borrow().gui.ext.find::<crate::win32::comctl32::Controls>().and_then(|c| c.control_tips.get(&control).cloned())
}

fn with_control_tip<R>(ctx: &ApiContext, control: u32, f: impl FnOnce(&mut ControlTip) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().control_tips.entry(control).or_default())
}

fn exists(ctx: &ApiContext, hwnd: u32) -> bool {
    hwnd != 0 && ctx.shared.borrow().gui.window(hwnd).is_some()
}

fn style_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.style)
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

/// Whether the tooltip's timer `id` runs (for the tests).
pub fn has_timer(ctx: &ApiContext, hwnd: u32, id: u64) -> bool {
    ctx.shared.borrow().gui.timers.iter().any(|t| t.hwnd == hwnd && t.id == id)
}

/// LPSTR_TEXTCALLBACK in the process's pointer size.
fn callback_ptr(x64: bool) -> u64 {
    if x64 { u64::MAX } else { u64::from(u32::MAX) }
}

/// A text pointer as a tool's text: none, the callback, a resource id
/// (below 0x10000), else the string (W or A).
fn text_of(memory: &mut dyn GuestMemory, raw: u64, wide: bool) -> TipText {
    let x64 = memory.ptr_size() == 8;
    if raw == 0 {
        TipText::None
    } else if raw == callback_ptr(x64) {
        TipText::Callback
    } else if raw < 0x10000 {
        TipText::Resource(raw as u32)
    } else if wide {
        TipText::Units(unicode::read_wstr(memory, raw as u32))
    } else {
        TipText::Units(unicode::ansi_to_wide(&crate::win32::read_cstr(memory, raw as u32)))
    }
}

/// A TTTOOLINFO's size and the tool it describes (the text read only
/// when its size has lpszText, lParam when it has that).
fn read_tool(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> (u32, Tool) {
    let x64 = memory.ptr_size() == 8;
    let view = View::new(memory, &TOOLINFO, va);
    let size = view.get32(memory, TI_SIZE);
    let rect = crate::win32::gdi::read_rect(memory, view.at(TI_RECT)).unwrap_or_default();
    let mut tool = Tool {
        flags: view.get32(memory, TI_FLAGS),
        hwnd: view.get32(memory, TI_HWND),
        id: view.get(memory, TI_ID),
        rect,
        hinst: view.get32(memory, TI_HINST),
        ..Tool::default()
    };
    if size >= v1_size(x64) {
        let raw = view.get(memory, TI_TEXT);
        tool.text = text_of(memory, raw, wide);
    }
    if size >= v2_size(x64) {
        tool.lparam = view.get(memory, TI_LPARAM);
    }
    (size, tool)
}

/// The tool given back in a TTTOOLINFO (Wine's TOOLTIPS_CopyInfoT): its
/// text copied into lpszText's buffer if there is one (an ANSI one 80
/// bytes at most), a callback, resource id or none given as that;
/// lParam with a size that has it; lpReserved left alone.
fn write_tool(memory: &mut dyn GuestMemory, va: u32, tool: &Tool, wide: bool) {
    let x64 = memory.ptr_size() == 8;
    let view = View::new(memory, &TOOLINFO, va);
    let size = view.get32(memory, TI_SIZE);
    view.set(memory, TI_FLAGS, tool.flags);
    view.set(memory, TI_HWND, tool.hwnd);
    view.set_wide(memory, TI_ID, tool.id);
    let _ = crate::win32::gdi::write_rect(memory, view.at(TI_RECT), tool.rect);
    view.set(memory, TI_HINST, tool.hinst);
    let buffer = view.get(memory, TI_TEXT);
    if buffer != 0 {
        match &tool.text {
            TipText::None => view.set(memory, TI_TEXT, 0),
            TipText::Callback => view.set_wide(memory, TI_TEXT, callback_ptr(x64)),
            TipText::Resource(id) => view.set(memory, TI_TEXT, *id),
            TipText::Units(units) => write_text(memory, buffer as u32, units, wide),
        }
    }
    if size >= v2_size(x64) {
        view.set_wide(memory, TI_LPARAM, tool.lparam);
    }
}

/// Text into a TTTOOLINFO's buffer: a W one whole, an A one through the
/// code page, 80 bytes at most (no terminator when it is cut there).
fn write_text(memory: &mut dyn GuestMemory, va: u32, units: &[u16], wide: bool) {
    if wide {
        unicode::write_wide(memory, va, units, true);
    } else {
        let mut bytes = unicode::wide_to_ansi(units);
        bytes.push(0);
        bytes.truncate(MAX_TEXT_SIZE_A);
        let _ = memory.write_bytes(va, &bytes);
    }
}

/// A string resource (LoadStringW), empty if there is none.
fn load_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, hinst: u32, id: u32) -> Vec<u16> {
    let capacity = INFOTIPSIZE as u32;
    let buffer = user::scratch(ctx, capacity * 2);
    if buffer == 0 {
        return Vec::new();
    }
    let _ = memory.write_bytes(buffer, &[0, 0]);
    let name = crate::kernel::pe::ImportName::ByName("LoadStringW".into());
    let length = crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &name, &[hinst, id & 0xFFFF, buffer, capacity], 0).map_or(0, |o| o.value);
    let text = if length == 0 { Vec::new() } else { unicode::read_wstr(memory, buffer) };
    user::free_scratch(ctx, buffer);
    text
}

/// The text TTN_GETDISPINFO left: a resource of its hinst, none, or the
/// string lpszText points at (szText in it, or the program's own).
fn dispinfo_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32, wide: bool) -> (TipText, Vec<u16>) {
    let view = View::new(memory, if wide { &DISPINFO_W } else { &DISPINFO_A }, block);
    let raw = view.get(memory, DI_TEXT);
    let hinst = view.get32(memory, DI_HINST);
    match text_of(memory, raw, wide) {
        TipText::Resource(id) => {
            let text = load_string(ctx, memory, hinst, id);
            (TipText::Resource(id), text)
        }
        TipText::Units(units) => {
            let units: Vec<u16> = units.into_iter().take(INFOTIPSIZE - 1).collect();
            (TipText::Units(units.clone()), units)
        }
        // (A callback again: Wine's "recursive text callback", nothing.)
        other => (other, Vec::new()),
    }
}

/// An NMTTDISPINFO in guest memory, zeroed, its lpszText at its szText.
fn new_dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: u32, id: u64, code: u32, flags: u32, lparam: u64, wide: bool) -> u32 {
    let layout = if wide { &DISPINFO_W } else { &DISPINFO_A };
    let size = layout.size(memory.ptr_size() == 8);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, layout, block);
    view.set(memory, 0, from);
    view.set_wide(memory, 1, id);
    view.set(memory, DI_CODE, code);
    let text = view.at(DI_SZTEXT);
    view.set(memory, DI_TEXT, text);
    view.set(memory, DI_FLAGS, flags);
    view.set_wide(memory, DI_LPARAM, lparam);
    block
}

/// TTN_GETDISPINFOA/W for a callback tool, sent to the tool's window, and
/// to its parent if that left no text (as native comctl32 does): the
/// text; with TTF_DI_SETITEM the tool keeps it.
fn get_dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> Vec<u16> {
    let Some(tool) = with_tip(ctx, hwnd, |t| t.tools.get(index).cloned()) else { return Vec::new() };
    let wide = tool.wide;
    let code = if wide { TTN_GETDISPINFOW } else { TTN_GETDISPINFOA };
    let block = new_dispinfo(ctx, memory, hwnd, tool.id, code, tool.flags, tool.lparam, wide);
    if block == 0 {
        return Vec::new();
    }
    user::send(ctx, memory, tool.hwnd, WM_NOTIFY, tool.id as u32, block);
    let (kept, mut text) = dispinfo_text(ctx, memory, block, wide);
    let layout = if wide { &DISPINFO_W } else { &DISPINFO_A };
    let view = View::new(memory, layout, block);
    if view.get32(memory, DI_FLAGS) & TTF_DI_SETITEM != 0 && matches!(kept, TipText::Resource(_) | TipText::Units(_)) {
        let hinst = view.get32(memory, DI_HINST);
        with_tip(ctx, hwnd, |t| {
            if let Some(tool) = t.tools.get_mut(index) {
                tool.text = match &kept {
                    TipText::Resource(_) => {
                        tool.hinst = hinst;
                        kept.clone()
                    }
                    _ => {
                        tool.hinst = 0;
                        TipText::Units(text.clone())
                    }
                };
            }
        });
    }
    if text.is_empty() {
        let parent = {
            let shared = ctx.shared.borrow();
            shared.gui.window(tool.hwnd).map_or(0, |w| if w.parent != 0 { w.parent } else { w.owner })
        };
        if parent != 0 {
            user::send(ctx, memory, parent, WM_NOTIFY, tool.id as u32, block);
            text = dispinfo_text(ctx, memory, block, wide).1;
        }
    }
    user::free_scratch(ctx, block);
    text
}

/// The text a tool shows (Wine's TOOLTIPS_GetTipText): its own, a
/// resource, or asked for; cut at a tab unless TTS_NOPREFIX.
pub fn tip_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> Vec<u16> {
    let Some(tool) = with_tip(ctx, hwnd, |t| t.tools.get(index).cloned()) else { return Vec::new() };
    let mut text = match &tool.text {
        TipText::None => Vec::new(),
        TipText::Resource(id) => load_string(ctx, memory, tool.hinst, *id),
        TipText::Callback => get_dispinfo(ctx, memory, hwnd, index),
        TipText::Units(units) => units.iter().copied().take(INFOTIPSIZE - 1).collect(),
    };
    if style_of(ctx, hwnd) & TTS_NOPREFIX == 0 {
        if let Some(tab) = text.iter().position(|&u| u == u16::from(b'\t')) {
            text.truncate(tab);
        }
    }
    text
}

/// The lines of a tip: broken at each line feed (a carriage return before
/// it dropped), and with `max_width` where a line would be wider; '&'
/// prefixes taken out unless `no_prefix` ("&&" is one '&'). Version 5
/// breaks as DrawText (DT_EXTERNALLEADING, DT_WORDBREAK with a width):
/// between words, a word wider alone whole. Version 6 (`cut`) cuts its
/// own lines (`cut_line`).
pub fn tip_lines(text: &[u16], width_of: &mut dyn FnMut(&[u16]) -> i32, max_width: Option<i32>, no_prefix: bool, cut: bool) -> Vec<Vec<u16>> {
    let amp = u16::from(b'&');
    let mut shown = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if !no_prefix && text[i] == amp {
            i += 1;
            if i < text.len() {
                shown.push(text[i]);
            }
        } else {
            shown.push(text[i]);
        }
        i += 1;
    }
    let mut lines = Vec::new();
    for paragraph in shown.split(|&u| u == u16::from(b'\n')) {
        let paragraph: &[u16] = match paragraph.last() {
            Some(&u) if u == u16::from(b'\r') => &paragraph[..paragraph.len() - 1],
            _ => paragraph,
        };
        let Some(max) = max_width else {
            lines.push(paragraph.to_vec());
            continue;
        };
        if cut {
            let mut rest = paragraph;
            loop {
                let end = cut_line(rest, width_of, max);
                lines.push(rest[..end].to_vec());
                rest = &rest[end..];
                // (The space it broke at starts no line.)
                if rest.first() == Some(&u16::from(b' ')) {
                    rest = &rest[1..];
                }
                if rest.is_empty() {
                    break;
                }
            }
            continue;
        }
        let mut line: Vec<u16> = Vec::new();
        for word in paragraph.split(|&u| u == u16::from(b' ')) {
            if line.is_empty() {
                line.extend_from_slice(word);
                continue;
            }
            let mut candidate = line.clone();
            candidate.push(u16::from(b' '));
            candidate.extend_from_slice(word);
            if width_of(&candidate) <= max {
                line = candidate;
            } else {
                lines.push(core::mem::take(&mut line));
                line.extend_from_slice(word);
            }
        }
        lines.push(line);
    }
    lines
}

/// How much of `rest` version 6's next line takes (#1003). comctl32 6
/// measures the whole rest on one line (DT_CALCRECT | DT_SINGLELINE) and,
/// while it is wider than `max`, drops its last word (up to the last
/// space), and when one word is left its last character, one at a time:
/// "A long tip that the maximum ..." at 100 is "A long tip that the"
/// (96), and at 40 "maximum" (54) is cut to "maxim" (36) and "um" starts
/// the next line (`scripts/windows-oracle/tips1003.c`, run 50509662092;
/// DrawText's DT_WORDBREAK makes other lines, up to 99 wide at 100).
fn cut_line(rest: &[u16], width_of: &mut dyn FnMut(&[u16]) -> i32, max: i32) -> usize {
    let mut end = rest.len();
    while end > 1 && width_of(&rest[..end]) > max {
        end = match rest[..end].iter().rposition(|&u| u == u16::from(b' ')) {
            Some(space) if space > 0 => space,
            _ => end - 1,
        };
    }
    end.max(1).min(rest.len())
}

/// The face a tip is drawn in (the status font's size) and its title's.
fn faces() -> (&'static gfx::FontFace, &'static gfx::FontFace) {
    (gfx::pick_face(13, false), gfx::pick_face(13, true))
}

/// The font a tip's text is measured and drawn in (#885): the one
/// WM_SETFONT gave it, else the GUI face. A TrueType font's line is
/// TextOut's in comctl32 version 5 and DrawText's, kerned, in version 6
/// (LABELS guest on Windows, run 50375896949: "AVATAR To office" in
/// DejaVu Sans 16 inks 135 pixels in a version 5 tip, as wide as
/// GetTextExtentPoint32W's 136 and 6, and 127 in a version 6 one, as
/// wide as DT_CALCRECT's 128 and 13).
fn tip_font(ctx: &ApiContext, hwnd: u32) -> LabelFont {
    let font = LabelFont::of(ctx, with_tip(ctx, hwnd, |t| t.font));
    if ctx.shared.borrow().uxtheme.themed {
        font.drawn()
    } else {
        font
    }
}

/// What a tip without a title or a balloon's stem has round its text
/// inside its border (left, top, right, bottom), and what TTM_ADJUSTRECT
/// puts round a text rectangle. Windows' (#885; LABELS guests, run
/// 50394543470, a line of 19 in DejaVu Sans 16): a comctl32 version 5
/// tip's window is its text and 6 wide and a line and 4 high, a version
/// 6 one's its text and 13 and a line and 5; TTM_ADJUSTRECT makes
/// (100,100)-(200,120) (97,98)-(202,121) in version 5 and
/// (94,98)-(205,121) in version 6.
fn plain_margins(ctx: &ApiContext) -> ((i32, i32, i32, i32), (i32, i32, i32, i32)) {
    if ctx.shared.borrow().uxtheme.themed {
        ((5, 1, 6, 2), (6, 2, 5, 1))
    } else {
        ((2, 1, 2, 1), (3, 2, 2, 1))
    }
}

/// A tip's text laid out: its lines, the text's width and height
/// (DrawText's DT_CALCRECT) in the tip's font.
fn layout_text(ctx: &ApiContext, hwnd: u32, text: &[u16]) -> (Vec<Vec<u16>>, i32, i32) {
    layout_text_in(ctx, hwnd, text, tip_font(ctx, hwnd))
}

/// `layout_text` in `font` (one the tool's window gave, #1013).
fn layout_text_in(ctx: &ApiContext, hwnd: u32, text: &[u16], font: LabelFont) -> (Vec<Vec<u16>>, i32, i32) {
    let (max_width, no_prefix) = (with_tip(ctx, hwnd, |t| t.max_width), style_of(ctx, hwnd) & TTS_NOPREFIX != 0);
    let mut width_of = |units: &[u16]| font.width(ctx, units);
    let themed = ctx.shared.borrow().uxtheme.themed;
    let lines = tip_lines(text, &mut width_of, (max_width > -1).then_some(max_width), no_prefix, themed);
    let width = lines.iter().map(|l| font.width(ctx, l)).max().unwrap_or(0);
    let height = lines.len() as i32 * font.height();
    (lines, width, height)
}

/// The lines a tip draws. Version 6 cuts them again as it draws them,
/// at its widest line and 2 (#1003: "The quick brown fox ..." at 60 is
/// sized for eight lines, "fence" and "again" two, and drawn in seven,
/// "fence again" 64 wide in the text's 62: `tips1003.c`, run
/// 50510467198, its DrawTextW calls while painting).
fn drawn_lines(ctx: &ApiContext, hwnd: u32, text: &[u16]) -> (Vec<Vec<u16>>, i32, i32) {
    let (lines, width, height) = layout_text(ctx, hwnd, text);
    let max_width = with_tip(ctx, hwnd, |t| t.max_width);
    if !ctx.shared.borrow().uxtheme.themed || max_width < 0 {
        return (lines, width, height);
    }
    let font = tip_font(ctx, hwnd);
    let mut width_of = |units: &[u16]| font.width(ctx, units);
    let lines = tip_lines(text, &mut width_of, Some(width + 2), style_of(ctx, hwnd) & TTS_NOPREFIX != 0, true);
    let height = lines.len() as i32 * font.height();
    (lines, width, height)
}

/// A balloon title's width: in version 5 in bold, in version 6 in the
/// theme's title font (`BALLOON_TITLE_FACE_V6`).
fn title_width(ctx: &ApiContext, title: &[u16], themed: bool) -> i32 {
    let face = if themed { gfx::pick_face(BALLOON_TITLE_FACE_V6, false) } else { faces().1 };
    FaceLine::new(ctx, face, title).width(face)
}

/// A balloon's title row's height (`balloon_size`).
fn balloon_title_row(ctx: &ApiContext, hwnd: u32, themed: bool) -> i32 {
    if themed {
        return BALLOON_TITLE_ROW_V6;
    }
    let icon = with_tip(ctx, hwnd, |t| t.title_icon);
    tip_font(ctx, hwnd).height().max(if icon != 0 { 16 } else { 0 }) + 6
}

/// The tip's client size for its text (Wine's TOOLTIPS_CalcTipSize): the
/// text and the margins; a balloon's (or a titled one's) wider margins,
/// its title above and room for its stem.
pub fn tip_size(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    tip_size_for(ctx, hwnd, tip_font(ctx, hwnd), 0)
}

/// `tip_size` with the text measured in `font` and `less` taken off its
/// width and height (#1013).
fn tip_size_for(ctx: &ApiContext, hwnd: u32, font: LabelFont, less: i32) -> (i32, i32) {
    let (text, title, margin) = with_tip(ctx, hwnd, |t| (t.text.clone(), t.title.clone(), t.margin));
    let (_, width, height) = layout_text_in(ctx, hwnd, &text, font);
    let (width, height) = (width - less, height - less);
    let balloon = style_of(ctx, hwnd) & TTS_BALLOON != 0;
    if balloon {
        let themed = ctx.shared.borrow().uxtheme.themed;
        let icon = with_tip(ctx, hwnd, |t| t.title_icon);
        return balloon_size(themed, (width, height), tip_font(ctx, hwnd).height(), (!title.is_empty()).then(|| title_width(ctx, &title, themed)), icon, margin);
    }
    if !title.is_empty() {
        let (_, bold) = faces();
        let (title_w, title_h) = if title.is_empty() { (0, 0) } else { (FaceLine::new(ctx, bold, &title).width(bold), bold.height + BALLOON_TITLE_TEXT_SPACING) };
        let (mx, my) = (BALLOON_TEXT_MARGIN, BALLOON_TEXT_MARGIN);
        (width.max(title_w) + 2 * mx + margin.left + margin.right, title_h + height + 2 * my + margin.top + margin.bottom + BALLOON_STEMHEIGHT)
    } else {
        let ((left, top, right, bottom), _) = plain_margins(ctx);
        (width + left + right + margin.left + margin.right, height + top + bottom + margin.top + margin.bottom)
    }
}

/// A tool's rectangle on the screen.
fn tool_screen_rect(ctx: &ApiContext, tool: &Tool) -> Rect {
    let shared = ctx.shared.borrow();
    if tool.flags & TTF_IDISHWND != 0 {
        return user::window_screen_rect(&shared.gui, tool.id as u32);
    }
    let (x, y) = user::client_screen_origin(&shared.gui, tool.hwnd);
    tool.rect.offset(x, y)
}

/// The work area (the screen above the taskbar).
fn work_area(ctx: &ApiContext) -> Rect {
    let (w, h) = ctx.shared.borrow().gui.screen;
    Rect::new(0, 0, w, h - user::TASKBAR_HEIGHT)
}

/// Where a tip of `size` (its window's) shows for `tool` (Wine's
/// TOOLTIPS_Show): a tracking one at the track position (centred on it
/// with TTF_CENTERTIP; not on the tool unless TTF_ABSOLUTE); else centred
/// below the tool with TTF_CENTERTIP, or `drop` pixels below the pointer
/// (`pointer_drop`); a balloon above it; kept inside the work area, above
/// the tool when it would go past its bottom. Also whether a balloon is
/// below, and its stem's x on the screen.
#[allow(clippy::too_many_arguments)]
pub fn placement(tool: &Tool, tool_rect: Rect, size: (i32, i32), track: Option<(i32, i32)>, cursor: (i32, i32), drop: i32, balloon: bool, work: Rect, screen_height: i32) -> (Rect, bool, i32) {
    let (cx, cy) = size;
    let (mut left, mut top, below, stem);
    if let (Some((tx, ty)), true) = (track, tool.flags & TTF_TRACK != 0) {
        left = tx;
        top = ty;
        stem = tx;
        if tool.flags & TTF_CENTERTIP != 0 {
            left -= cx / 2;
            if !balloon {
                top -= cy / 2;
            }
        }
        // (A balloon put with TTF_ABSOLUTE stays where it is put, past
        // the screen's bottom too: #971, "TTM_TRACKPOSITION 300,740:
        // window 300,740..351,786" on a screen 768 high.)
        let fixed = balloon && tool.flags & TTF_ABSOLUTE != 0;
        below = fixed || ty + cy <= screen_height;
        if !below {
            top -= cy;
        }
        if fixed {
            return (Rect::sized(left, top, cx, cy), below, stem);
        }
        if tool.flags & TTF_ABSOLUTE == 0 {
            if balloon {
                left -= BALLOON_TRACK_INDENT;
            } else if left + cx > tool_rect.left && left < tool_rect.right && top + cy > tool_rect.top && top < tool_rect.bottom {
                // Smart placement: beside the tool, not on it.
                left = tool_rect.right;
            }
        }
    } else if tool.flags & TTF_CENTERTIP != 0 {
        left = (tool_rect.left + tool_rect.right - cx) / 2;
        if balloon {
            stem = tool_rect.left + tool_rect.width() / 2;
            if tool_rect.bottom + cy > screen_height {
                top = tool_rect.top - cy;
                below = false;
            } else {
                top = tool_rect.bottom;
                below = true;
            }
            left = (left - BALLOON_STEMINDENT).max(0);
        } else {
            top = tool_rect.bottom + 2;
            below = true;
            stem = 0;
        }
    } else {
        left = cursor.0;
        top = cursor.1;
        stem = left;
        if balloon {
            if top - cy >= 0 {
                top -= cy;
                below = false;
            } else {
                below = true;
                top += 20;
            }
            left = (left - BALLOON_POINTER_INDENT).max(0);
        } else {
            top += drop;
            below = true;
        }
    }
    let mut rect = Rect::sized(left, top, cx, cy);
    if rect.right > work.right {
        rect.left -= rect.right - work.right + 2;
        rect.right = work.right - 2;
    }
    if rect.left < work.left {
        rect.left = work.left;
    }
    if rect.bottom > work.bottom {
        rect.bottom = tool_rect.top - 2;
        rect.top = rect.bottom - cy;
    }
    (Rect::sized(rect.left, rect.top, cx, cy), below, stem)
}

/// How far left of the pointer a balloon shown for it starts (#1009:
/// `tips1003.c`, runs 50509662092 and 50510136646, comctl32 5 and 6:
/// "tip 284,204..335,250, -16,-46 from the pointer" at 300,250, above it
/// whatever the cursor).
const BALLOON_POINTER_INDENT: i32 = 16;

/// How far below the pointer a tip's window starts (#1009): as far as the
/// cursor reaches below its hot spot. comctl32 (5 and 6 alike) puts the
/// window's corner at the pointer's x and its lowest row's y
/// (`tips1003.c`, runs 50509662092, 50510136646 and 50510467198, Server
/// 2025 and 2022): IDC_ARROW (rows 0 to 18, hot spot 0,0) +18, IDC_IBEAM
/// +8, IDC_HAND +23, IDC_SIZEWE +5; a program's cursor of 32 x 32 with its rows 0 to 9
/// opaque +9, with its hot spot at 0,5 +4, rows 5 to 14 +14, XOR-only
/// rows 0 to 11 +11; not less than 1. The system cursors' are Windows'
/// own (OTW draws its own pictures of them).
pub fn pointer_drop(pointer: &crate::win32::cursor::Pointer) -> i32 {
    use crate::win32::cursor::Shape;
    if let Some(image) = &pointer.image {
        let width = image.width.max(1) as usize;
        let lowest = image.pixels.chunks(width).rposition(|row| row.iter().any(|&p| p >> 24 != 0));
        return lowest.map_or(0, |row| row as i32 - image.hot.1).max(1);
    }
    match pointer.shape {
        Shape::IBeam => 8,
        Shape::Hand | Shape::Help => 23,
        Shape::Cross => 12,
        Shape::Wait | Shape::SizeAll | Shape::SizeNs => 11,
        Shape::No => 7,
        Shape::SizeWe => 5,
        Shape::SizeNwse => 9,
        Shape::SizeNesw => 8,
        // IDC_ARROW, IDC_APPSTARTING, IDC_UPARROW; OLE's drag cursors
        // are the arrow with a page, and no cursor is taken as it.
        _ => 18,
    }
}

/// A balloon's window region (Wine's): a rounded rectangle, its stem a
/// triangle out of the top (below its tool) or the bottom, pointing at
/// `stem` from the window's left.
pub fn balloon_region(width: i32, height: i32, below: bool, stem: i32) -> Region {
    let (body_top, body_bottom) = if below { (BALLOON_STEMHEIGHT, height) } else { (0, height - BALLOON_STEMHEIGHT) };
    let mut region = Region::round_rect(0, body_top, width, body_bottom, BALLOON_ROUNDEDNESS, BALLOON_ROUNDEDNESS);
    // The stem's base and tip.
    let (base_x, base_y, tip_y) = if below {
        let mut b0 = BALLOON_STEMINDENT.max(stem - BALLOON_STEMWIDTH / 2);
        if b0 + BALLOON_STEMWIDTH > width - BALLOON_STEMINDENT {
            b0 = width - BALLOON_STEMINDENT - BALLOON_STEMWIDTH;
        }
        (b0, BALLOON_STEMHEIGHT, 0)
    } else {
        let mut b0 = BALLOON_STEMINDENT.max(stem - BALLOON_STEMWIDTH / 2);
        if b0 + BALLOON_STEMWIDTH > width - BALLOON_STEMINDENT {
            b0 = width - BALLOON_STEMINDENT - BALLOON_STEMWIDTH;
        }
        (b0, height - BALLOON_STEMHEIGHT, height)
    };
    let rows = (base_y - tip_y).abs();
    for step in 0..rows {
        // From the tip (step 0) to the base.
        let y = if below { tip_y + step } else { tip_y - 1 - step };
        let along = step + 1;
        let l = stem + (base_x - stem) * along / rows;
        let r = stem + (base_x + BALLOON_STEMWIDTH - stem) * along / rows;
        let (l, r) = (l.min(r), l.max(r).max(l.min(r) + 1));
        region = region.union_rect(&Rect::new(l, y, r, y + 1));
    }
    region
}

/// Show the tip of the tool under the pointer, or (`track`) the tracking
/// tool (Wine's TOOLTIPS_Show): its text got, nothing without any; sized
/// and placed, TTN_SHOW sent to the tool's window (which may move it),
/// then shown topmost without activating; the autopop and leave timers
/// started for a tip that is not tracking.
pub fn show(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, track: bool) {
    let index = with_tip(ctx, hwnd, |t| if track { t.track_tool } else { t.tool });
    let Some(index) = index else { return };
    let previous = with_tip(ctx, hwnd, |t| {
        let previous = t.current;
        if !track {
            t.current = t.tool;
        }
        previous
    });
    let text = tip_text(ctx, memory, hwnd, index);
    trace(format_args!("{hwnd:#x} show tool {index}: {:?}", String::from_utf16_lossy(&text)));
    if text.is_empty() {
        with_tip(ctx, hwnd, |t| t.current = previous);
        return;
    }
    let Some(tool) = with_tip(ctx, hwnd, |t| {
        t.text = text.clone();
        t.tools.get(index).cloned()
    }) else {
        return;
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        let shown = &mut shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().tips_shown;
        if shown.last() != Some(&text) {
            if shown.len() >= 16 {
                shown.remove(0);
            }
            shown.push(text.clone());
        }
    }
    with_tip(ctx, hwnd, |t| t.drawn_tool = Some(index));
    let (cx, cy) = measure(ctx, memory, hwnd, &tool);
    let (style, ex_style) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), |w| (w.style, w.ex_style));
    let balloon = style & TTS_BALLOON != 0;
    let tool_rect = tool_screen_rect(ctx, &tool);
    let (cursor, screen_height) = {
        let shared = ctx.shared.borrow();
        (shared.gui.cursor, shared.gui.screen.1)
    };
    let track_pos = with_tip(ctx, hwnd, |t| t.track_pos);
    // AdjustWindowRectEx: the border round the text.
    let (l, t, r, b) = user::nc_insets_for(style, ex_style, false);
    // A tracking tip is put by its window, border and all, where
    // TTM_TRACKPOSITION says; any other by its text. Windows Server 2022
    // and 2025, comctl32 version 5 (`scripts/windows-oracle/tabs917.c`,
    // run 50482346371): "TTF_TRACK | TTF_ABSOLUTE, TTM_TRACKPOSITION
    // 300,250: window 300,250..331,269, client 301,251..330,268", the
    // same without TTF_ABSOLUTE off its tool; with TTF_CENTERTIP "window
    // 285,241..316,260", half the window's size up and left.
    let tracked = track && tool.flags & TTF_TRACK != 0;
    let size = if tracked { (cx + l + r, cy + t + b) } else { (cx, cy) };
    // (Shown for the pointer, the window, border and all, starts at it.)
    let drop = pointer_drop(&ctx.shared.borrow().gui.shown.pointer());
    let (rect, below, stem) = placement(&tool, tool_rect, size, track.then_some(track_pos), (cursor.0 + l, cursor.1 + t), drop, balloon, work_area(ctx), screen_height);
    let window = if tracked { rect } else { Rect::new(rect.left - l, rect.top - t, rect.right + r, rect.bottom + b) };
    with_tip(ctx, hwnd, |t| {
        t.below = below;
        t.stem = stem - window.left;
    });
    if balloon {
        let region = balloon_region(window.width(), window.height(), below, stem - window.left);
        if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
            w.region = Some(region);
        }
    }
    user::set_window_pos(ctx, memory, hwnd, 0, window.left, window.top, window.width(), window.height(), SWP_NOZORDER | SWP_NOACTIVATE);
    notify(ctx, memory, hwnd, &tool, TTN_SHOW);
    user::set_window_pos(ctx, memory, hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_SHOWWINDOW | SWP_NOACTIVATE);
    {
        let mut shared = ctx.shared.borrow_mut();
        user::invalidate(&mut shared.gui, hwnd, None, true, false);
        shared.gui.mark_dirty();
    }
    user::update_window(ctx, memory, hwnd);
    if !track {
        let (autopop, reshow) = with_tip(ctx, hwnd, |t| (t.autopop, t.reshow));
        set_timer(ctx, memory, hwnd, TIMER_POP, autopop);
        set_timer(ctx, memory, hwnd, TIMER_LEAVE, reshow);
    }
}

/// NMTTCUSTOMDRAW: NMCUSTOMDRAW and uDrawFlags.
const NMTTCUSTOMDRAW: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::P, F::A(4), F::P, F::D, F::P, F::D]);
const NMTT_DRAWFLAGS: usize = 10;
const DT_SINGLELINE: u32 = 0x20;
const DT_CALCRECT: u32 = 0x400;
const DT_NOPREFIX: u32 = 0x800;
/// DT_WORDBREAK | DT_EXPANDTABS | DT_EXTERNALLEADING.
const DT_LINES: u32 = 0x250;

/// The DrawText flags a tip tells its tool's window (uDrawFlags, #1013):
/// one line, or with TTM_SETMAXTIPWIDTH lines, DT_NOPREFIX with
/// TTS_NOPREFIX (`draw1013.c`: 0x20, 0x250, 0x820 as it draws, and
/// DT_CALCRECT besides as it measures).
fn draw_flags(ctx: &ApiContext, hwnd: u32) -> u32 {
    let lines = if with_tip(ctx, hwnd, |t| t.max_width) > -1 { DT_LINES } else { DT_SINGLELINE };
    lines | if style_of(ctx, hwnd) & TTS_NOPREFIX != 0 { DT_NOPREFIX } else { 0 }
}

/// NM_CUSTOMDRAW (an NMTTCUSTOMDRAW) to the tool's window, from the tip,
/// idFrom the tool's id: `stage` of `rect` in `hdc` with `flags`; no
/// item, state or lParam. Its answer.
#[allow(clippy::too_many_arguments)]
fn custom_draw(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, tool: &Tool, stage: u32, hdc: u32, rect: Rect, flags: u32) -> u32 {
    use crate::win32::header::{NMCD_HDC, NMCD_RECT, NMCD_STAGE, NM_CUSTOMDRAW};
    let size = NMTTCUSTOMDRAW.size(memory.ptr_size() == 8);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, &NMTTCUSTOMDRAW, block);
    view.set(memory, 0, hwnd);
    view.set_wide(memory, 1, tool.id);
    for (field, value) in [(2, NM_CUSTOMDRAW), (NMCD_STAGE, stage), (NMCD_HDC, hdc), (NMTT_DRAWFLAGS, flags)] {
        view.set(memory, field, value);
    }
    let _ = crate::win32::gdi::write_rect(memory, view.at(NMCD_RECT), rect);
    let answer = user::send(ctx, memory, tool.hwnd, WM_NOTIFY, tool.id as u32, block);
    user::free_scratch(ctx, block);
    answer
}

/// The tip's size for its text as it is shown, measured as Windows
/// measures it (#1013; `scripts/windows-oracle/draw1013.c`, run
/// 50516098386, "tip", comctl32 5 and 6 on Server 2025 and 2022): first
/// NM_CUSTOMDRAW CDDS_PREPAINT to the tool's window in a DC of the
/// tip's with its font, the text's size as the rectangle ("rc 0 0 25
/// 15" for "A tip") and DT_CALCRECT among the flags; CDDS_POSTPAINT the
/// same when it answers CDRF_NOTIFYPOSTPAINT (not with
/// CDRF_SKIPDEFAULT). Version 5 measures in the font the DC holds after
/// a CDRF_NEWFONT answer (a 30-pixel Arial makes the window 63 x 39);
/// version 6 in its own whatever the answer, and after CDRF_SKIPDEFAULT
/// 2 less each way (36 x 18 for 38 x 20).
fn measure(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, tool: &Tool) -> (i32, i32) {
    let (text, own) = with_tip(ctx, hwnd, |t| (t.text.clone(), t.font));
    let (_, width, height) = layout_text(ctx, hwnd, &text);
    let hdc = crate::win32::gdi::mirror::window_dc(&mut ctx.shared.borrow_mut(), crate::win32::gdi::DcTarget::Window { hwnd, client: true, paint: None });
    if own != 0 {
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = own;
        }
    }
    let flags = draw_flags(ctx, hwnd) | DT_CALCRECT;
    let rect = Rect::new(0, 0, width, height);
    let dc_font = |ctx: &ApiContext| ctx.shared.borrow().gdi.dcs.get(&hdc).map_or(0, |dc| dc.attrs.font);
    let given = dc_font(ctx);
    let answer = custom_draw(ctx, memory, hwnd, tool, CDDS_PREPAINT, hdc, rect, flags);
    let themed = ctx.shared.borrow().uxtheme.themed;
    let font = dc_font(ctx);
    let size = if answer & CDRF_NEWFONT != 0 && !themed && font != given {
        tip_size_for(ctx, hwnd, LabelFont::of(ctx, font), 0)
    } else if answer & CDRF_SKIPDEFAULT != 0 && themed {
        tip_size_for(ctx, hwnd, tip_font(ctx, hwnd), 2)
    } else {
        tip_size(ctx, hwnd)
    };
    if answer & CDRF_NOTIFYPOSTPAINT != 0 && answer & CDRF_SKIPDEFAULT == 0 {
        custom_draw(ctx, memory, hwnd, tool, CDDS_POSTPAINT, hdc, rect, flags);
    }
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    size
}

/// TTN_SHOW or TTN_POP (an NMHDR) to the tool's window.
fn notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, tool: &Tool, code: u32) -> u32 {
    let size = crate::win32::x64::NMHDR.size(memory.ptr_size() == 8);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, &crate::win32::x64::NMHDR, block);
    view.set(memory, 0, hwnd);
    view.set_wide(memory, 1, tool.id);
    view.set(memory, 2, code);
    let result = user::send(ctx, memory, tool.hwnd, WM_NOTIFY, tool.id as u32, block);
    user::free_scratch(ctx, block);
    result
}

/// Hide the tip shown (Wine's TOOLTIPS_Hide): TTN_POP to its tool's
/// window, then hidden.
pub fn hide(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some(tool) = with_tip(ctx, hwnd, |t| t.current.and_then(|i| t.tools.get(i).cloned())) else {
        return;
    };
    kill_timer(ctx, hwnd, TIMER_POP);
    notify(ctx, memory, hwnd, &tool, TTN_POP);
    with_tip(ctx, hwnd, |t| t.current = None);
    user::set_window_pos(ctx, memory, hwnd, 0, 0, 0, 0, 0, SWP_NOZORDER | SWP_HIDEWINDOW | SWP_NOACTIVATE);
}

/// Hide a tracking tip (TTN_POP to its tool's window).
fn track_hide(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let Some(tool) = with_tip(ctx, hwnd, |t| t.track_tool.and_then(|i| t.tools.get(i).cloned())) else {
        return;
    };
    notify(ctx, memory, hwnd, &tool, TTN_POP);
    user::set_window_pos(ctx, memory, hwnd, 0, 0, 0, 0, 0, SWP_NOZORDER | SWP_HIDEWINDOW | SWP_NOACTIVATE);
}

/// OTW_TRACE_TOOLTIPS: what tooltips are asked and do.
fn trace(what: core::fmt::Arguments) {
    if std::env::var_os("OTW_TRACE_TOOLTIPS").is_some() {
        eprintln!("[tooltip] {what}");
    }
}

/// The window under a screen point (WindowFromPoint).
fn window_from_point(ctx: &ApiContext, x: i32, y: i32) -> u32 {
    let shared = ctx.shared.borrow();
    match user::top_level_at(&shared.gui, x, y) {
        Some(top) => user::child_at(&shared.gui, top, x, y),
        None => 0,
    }
}

/// The tool under the pointer now (Wine's TOOLTIPS_CheckTool); with
/// `show_test` and without TTS_ALWAYSTIP, only one in the active window.
fn check_tool(ctx: &ApiContext, hwnd: u32, show_test: bool) -> Option<usize> {
    let (x, y) = ctx.shared.borrow().gui.cursor;
    let under = window_from_point(ctx, x, y);
    if under == 0 {
        return None;
    }
    let (ox, oy) = user::client_screen_origin(&ctx.shared.borrow().gui, under);
    let index = with_tip(ctx, hwnd, |t| t.tool_at(under, x - ox, y - oy))?;
    if style_of(ctx, hwnd) & TTS_ALWAYSTIP == 0 && show_test {
        let window = with_tip(ctx, hwnd, |t| t.tools[index].window());
        let shared = ctx.shared.borrow();
        let active = shared.gui.active_hwnd;
        if active == 0 || (window != active && !user::is_descendant(&shared.gui, window, active)) {
            return None;
        }
    }
    Some(index)
}

/// A mouse message relayed (TTM_RELAYEVENT, the subclass): a button
/// hides the tip; a move onto a tool starts the initial delay (the
/// reshow delay from another tool, the tip of that one hidden), off all
/// tools hides it, on the tool shown starts autopop again (Wine's
/// TOOLTIPS_RelayEvent).
pub fn relay(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, from: u32, msg: u32, lparam: u32) {
    match msg {
        // WM_LBUTTONDOWN/UP, WM_MBUTTONDOWN/UP, WM_RBUTTONDOWN/UP.
        0x0201 | 0x0202 | 0x0207 | 0x0208 | 0x0204 | 0x0205 => hide(ctx, memory, hwnd),
        WM_MOUSEMOVE => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
            let (old, new, current, active, initial, reshow, autopop) = with_tip(ctx, hwnd, |t| {
                let old = t.tool;
                t.tool = t.tool_at(from, x, y);
                (old, t.tool, t.current, t.active, t.initial, t.reshow, t.autopop)
            });
            trace(format_args!("{hwnd:#x} relay move {from:#x} ({x},{y}): tool {old:?} -> {new:?}, active {active}"));
            if new != old {
                if new.is_none() {
                    hide(ctx, memory, hwnd);
                    kill_timer(ctx, hwnd, TIMER_LEAVE);
                } else if old.is_none() {
                    if active {
                        set_timer(ctx, memory, hwnd, TIMER_SHOW, initial);
                    }
                } else {
                    hide(ctx, memory, hwnd);
                    kill_timer(ctx, hwnd, TIMER_LEAVE);
                    if active {
                        set_timer(ctx, memory, hwnd, TIMER_SHOW, reshow);
                    }
                }
            } else if current.is_some() {
                set_timer(ctx, memory, hwnd, TIMER_POP, autopop);
            } else if new.is_some() && active {
                // The last try showed nothing: try again.
                set_timer(ctx, memory, hwnd, TIMER_SHOW, initial);
            }
        }
        _ => {}
    }
}

/// WM_TIMER: the initial delay over, show the tool if the pointer is
/// still on it; autopop hides; the leave check hides the tip when the
/// pointer went off its tool (Wine's TOOLTIPS_Timer).
fn timer(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, id: u64) {
    match id {
        TIMER_SHOW => {
            kill_timer(ctx, hwnd, TIMER_SHOW);
            let old = with_tip(ctx, hwnd, |t| t.tool);
            let now = check_tool(ctx, hwnd, true);
            with_tip(ctx, hwnd, |t| t.tool = now);
            trace(format_args!("{hwnd:#x} show timer: tool {old:?} -> {now:?}"));
            if now == old {
                show(ctx, memory, hwnd, false);
            }
        }
        TIMER_POP => hide(ctx, memory, hwnd),
        TIMER_LEAVE => {
            let old = with_tip(ctx, hwnd, |t| t.tool);
            let now = check_tool(ctx, hwnd, false);
            let (active, reshow) = with_tip(ctx, hwnd, |t| {
                t.tool = now;
                (t.active, t.reshow)
            });
            if now != old {
                if now.is_none() {
                    hide(ctx, memory, hwnd);
                    kill_timer(ctx, hwnd, TIMER_LEAVE);
                } else if old.is_some() {
                    hide(ctx, memory, hwnd);
                    kill_timer(ctx, hwnd, TIMER_LEAVE);
                    if active {
                        set_timer(ctx, memory, hwnd, TIMER_SHOW, reshow);
                    }
                }
            }
        }
        _ => {}
    }
}

/// TTF_SUBCLASS's subclass of a tool's window: its mouse messages
/// relayed to the tooltip `tip`, then on.
pub fn subclass_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32, tip: u32) -> u32 {
    match msg {
        WM_MOUSEMOVE | 0x0201 | 0x0202 | 0x0207 | 0x0208 | 0x0204 | 0x0205 if is_tooltip(ctx, tip) => relay(ctx, memory, tip, hwnd, msg, lparam),
        // WM_NCDESTROY: the subclass goes.
        0x0082 => {
            crate::win32::commctrl::remove_subclass(ctx, hwnd, ctx.builtin_proc("OTW_TooltipSubclassProc"), 1);
        }
        _ => {}
    }
    crate::win32::commctrl::def_subclass_proc(ctx, memory, hwnd, msg, wparam, lparam)
}

fn subclass(ctx: &ApiContext, tool: &Tool, tip: u32) {
    let thunk = ctx.builtin_proc("OTW_TooltipSubclassProc");
    let window = tool.window();
    if thunk != 0 && exists(ctx, window) {
        crate::win32::commctrl::set_subclass(ctx, window, thunk, 1, u64::from(tip));
    }
}

fn unsubclass(ctx: &ApiContext, tool: &Tool) {
    if tool.internal & TTF_SUBCLASS == 0 {
        return;
    }
    let window = if tool.internal & TTF_IDISHWND != 0 { tool.id as u32 } else { tool.hwnd };
    if exists(ctx, window) {
        crate::win32::commctrl::remove_subclass(ctx, window, ctx.builtin_proc("OTW_TooltipSubclassProc"), 1);
    }
}

/// TTM_ADDTOOLA/W: a W TTTOOLINFO past the V3 size refused; its window
/// subclassed with TTF_SUBCLASS; asked WM_NOTIFYFORMAT for the character
/// set of its TTN_GETDISPINFO (no answer: as the window takes its text).
pub fn add_tool(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, va: u32, wide: bool) -> u32 {
    if va == 0 {
        return 0;
    }
    let x64 = memory.ptr_size() == 8;
    let (size, mut tool) = read_tool(memory, va, wide);
    if wide && size > v3_size(x64) {
        return 0;
    }
    tool.internal = tool.flags & (TTF_SUBCLASS | TTF_IDISHWND);
    if tool.internal & TTF_SUBCLASS != 0 {
        subclass(ctx, &tool, hwnd);
    }
    let format = if exists(ctx, tool.hwnd) { user::send(ctx, memory, tool.hwnd, WM_NOTIFYFORMAT, hwnd, NF_QUERY) } else { 0 };
    tool.wide = match format {
        NFR_UNICODE => true,
        NFR_ANSI => false,
        _ => crate::win32::misc::is_window_unicode(ctx, tool.hwnd),
    };
    with_tip(ctx, hwnd, |t| t.tools.push(tool));
    1
}

/// TTM_DELTOOLA/W: the tip hidden first, the subclass undone.
fn del_tool(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, va: u32, wide: bool) -> u32 {
    if va == 0 {
        return 0;
    }
    let x64 = memory.ptr_size() == 8;
    let (size, info) = read_tool(memory, va, wide);
    if wide && size > v2_size(x64) && size != v3_size(x64) {
        return 0;
    }
    let Some(index) = with_tip(ctx, hwnd, |t| t.find(info.hwnd, info.id)) else { return 0 };
    hide(ctx, memory, hwnd);
    let tool = with_tip(ctx, hwnd, |t| t.remove(index));
    unsubclass(ctx, &tool);
    0
}

/// A TTTOOLINFO's tool: the index of the one it names (size checked),
/// what it says, and whether its size has lParam.
fn named(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, va: u32, wide: bool) -> Option<(usize, Tool, bool)> {
    if va == 0 {
        return None;
    }
    let x64 = memory.ptr_size() == 8;
    let (size, info) = read_tool(memory, va, wide);
    if size < v1_size(x64) {
        return None;
    }
    with_tip(ctx, hwnd, |t| t.find(info.hwnd, info.id)).map(|i| (i, info, size >= v2_size(x64)))
}

/// The tooltip's procedure.
pub fn tooltip_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let wide = matches!(msg, TTM_ADDTOOLW..=TTM_GETCURRENTTOOLW | TTM_SETTITLEW);
    match msg {
        // WM_NCCREATE: a popup with a border (none as a balloon), a tool
        // window.
        0x0081 => {
            {
                let mut shared = ctx.shared.borrow_mut();
                if let Some(w) = shared.gui.window_mut(hwnd) {
                    let mut style = (w.style & !(WS_CHILD | WS_BORDER | WS_DLGFRAME)) | WS_POPUP | WS_BORDER | WS_CLIPSIBLINGS;
                    if style & TTS_BALLOON != 0 {
                        style &= !WS_BORDER;
                    }
                    w.style = style;
                    w.ex_style |= WS_EX_TOOLWINDOW;
                    w.nc_dirty = true;
                }
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // WM_CREATE: hidden, the defaults.
        0x0001 => {
            with_tip(ctx, hwnd, |t| *t = Tooltip::default());
            user::set_window_pos(ctx, memory, hwnd, 0, 0, 0, 0, 0, SWP_NOZORDER | SWP_HIDEWINDOW | SWP_NOACTIVATE);
            0
        }
        // WM_DESTROY: the subclasses undone.
        0x0002 => {
            for id in [TIMER_SHOW, TIMER_POP, TIMER_LEAVE] {
                kill_timer(ctx, hwnd, id);
            }
            let tools = with_tip(ctx, hwnd, |t| core::mem::take(&mut t.tools));
            for tool in &tools {
                unsubclass(ctx, tool);
            }
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().tooltips.remove(&hwnd);
            0
        }
        0x000F | 0x0318 => {
            paint(ctx, memory, hwnd);
            0
        }
        // WM_ERASEBKGND: the background is painted with the text.
        0x0014 => 1,
        // WM_SETFONT, WM_GETFONT.
        0x0030 => {
            with_tip(ctx, hwnd, |t| t.font = wparam);
            0
        }
        0x0031 => with_tip(ctx, hwnd, |t| t.font),
        // WM_GETTEXT, WM_GETTEXTLENGTH: the text shown.
        0x000D => {
            if wparam == 0 || lparam == 0 {
                return 0;
            }
            let bytes = unicode::wide_to_ansi(&with_tip(ctx, hwnd, |t| t.text.clone()));
            let n = bytes.len().min(wparam as usize - 1);
            let _ = memory.write_bytes(lparam, &[&bytes[..n], b"\0"].concat());
            n as u32
        }
        0x000E => unicode::wide_to_ansi(&with_tip(ctx, hwnd, |t| t.text.clone())).len() as u32,
        // The mouse on the tip itself hides it.
        0x0200..=0x0209 => {
            hide(ctx, memory, hwnd);
            0
        }
        // WM_NCHITTEST: through a TTF_TRANSPARENT tool's tip.
        0x0084 => {
            let transparent = with_tip(ctx, hwnd, |t| {
                let index = if t.tracking { t.track_tool } else { t.tool };
                index.and_then(|i| t.tools.get(i)).is_some_and(|tool| tool.flags & TTF_TRANSPARENT != 0)
            });
            if transparent { HTTRANSPARENT } else { user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam) }
        }
        // WM_NOTIFYFORMAT: Wine's tooltip answers nothing.
        WM_NOTIFYFORMAT => 0,
        // WM_TIMER.
        0x0113 => {
            timer(ctx, memory, hwnd, u64::from(wparam));
            0
        }
        TTM_ACTIVATE => {
            let current = with_tip(ctx, hwnd, |t| {
                t.active = wparam != 0;
                t.current
            });
            if wparam == 0 && current.is_some() {
                hide(ctx, memory, hwnd);
            }
            0
        }
        TTM_ADDTOOLA | TTM_ADDTOOLW => add_tool(ctx, memory, hwnd, lparam, wide),
        TTM_DELTOOLA | TTM_DELTOOLW => del_tool(ctx, memory, hwnd, lparam, wide),
        TTM_ENUMTOOLSA | TTM_ENUMTOOLSW => {
            if lparam == 0 || memory.read_u32(lparam).unwrap_or(0) < v1_size(memory.ptr_size() == 8) {
                return 0;
            }
            match with_tip(ctx, hwnd, |t| t.tools.get(wparam as usize).cloned()) {
                Some(tool) => {
                    write_tool(memory, lparam, &tool, wide);
                    1
                }
                None => 0,
            }
        }
        TTM_GETCURRENTTOOLA | TTM_GETCURRENTTOOLW => {
            let current = with_tip(ctx, hwnd, |t| t.current.and_then(|i| t.tools.get(i).cloned()));
            if lparam != 0 {
                if memory.read_u32(lparam).unwrap_or(0) < v1_size(memory.ptr_size() == 8) {
                    return 0;
                }
                if let Some(tool) = &current {
                    write_tool(memory, lparam, tool, wide);
                }
            }
            u32::from(current.is_some())
        }
        TTM_GETTOOLINFOA | TTM_GETTOOLINFOW => match named(ctx, memory, hwnd, lparam, wide) {
            Some((index, info, _)) => {
                let tool = with_tip(ctx, hwnd, |t| t.tools[index].clone());
                write_tool(memory, lparam, &tool, wide);
                // (The hwnd asked with stays.)
                View::new(memory, &TOOLINFO, lparam).set(memory, TI_HWND, info.hwnd);
                1
            }
            None => 0,
        },
        TTM_SETTOOLINFOA | TTM_SETTOOLINFOW => {
            let Some((index, info, has_lparam)) = named(ctx, memory, hwnd, lparam, wide) else { return 0 };
            let current = with_tip(ctx, hwnd, |t| {
                let tool = &mut t.tools[index];
                tool.flags = info.flags;
                tool.hwnd = info.hwnd;
                tool.id = info.id;
                tool.rect = info.rect;
                tool.hinst = info.hinst;
                tool.text = info.text.clone();
                if has_lparam {
                    tool.lparam = info.lparam;
                }
                t.current
            });
            if current == Some(index) {
                let text = tip_text(ctx, memory, hwnd, index);
                if text.is_empty() {
                    hide(ctx, memory, hwnd);
                } else {
                    show(ctx, memory, hwnd, false);
                }
            }
            0
        }
        TTM_GETTEXTA | TTM_GETTEXTW => {
            let Some((index, _, _)) = named(ctx, memory, hwnd, lparam, wide) else { return 0 };
            if with_tip(ctx, hwnd, |t| t.tools[index].text == TipText::None) {
                return 0;
            }
            let buffer = View::new(memory, &TOOLINFO, lparam).get32(memory, TI_TEXT);
            if buffer == 0 {
                return 0;
            }
            let text = tip_text(ctx, memory, hwnd, index);
            write_text(memory, buffer, &text, wide);
            0
        }
        TTM_UPDATETIPTEXTA | TTM_UPDATETIPTEXTW => {
            let Some((index, info, _)) = named(ctx, memory, hwnd, lparam, wide) else { return 0 };
            let (current, active, tracking) = with_tip(ctx, hwnd, |t| {
                let tool = &mut t.tools[index];
                tool.hinst = info.hinst;
                tool.text = info.text.clone();
                (t.current, t.active, t.tracking)
            });
            // A tip that is up shows the new text, as big as it needs
            // (a tracked one too, which has no current tool: #885).
            if current.is_some() && active {
                show(ctx, memory, hwnd, false);
            } else if tracking {
                show(ctx, memory, hwnd, true);
            }
            0
        }
        TTM_NEWTOOLRECTA | TTM_NEWTOOLRECTW => {
            if let Some((index, info, _)) = named(ctx, memory, hwnd, lparam, wide) {
                with_tip(ctx, hwnd, |t| t.tools[index].rect = info.rect);
            }
            0
        }
        TTM_GETTOOLCOUNT => with_tip(ctx, hwnd, |t| t.tools.len() as u32),
        TTM_HITTESTA | TTM_HITTESTW => {
            if lparam == 0 {
                return 0;
            }
            let view = View::new(memory, &HITTESTINFO, lparam);
            let (target, x, y, ti) = (view.get32(memory, 0), view.get32(memory, 1) as i32, view.get32(memory, 2) as i32, view.at(4));
            let Some(index) = with_tip(ctx, hwnd, |t| t.tool_at(target, x, y)) else { return 0 };
            if memory.read_u32(ti).unwrap_or(0) >= v1_size(memory.ptr_size() == 8) {
                let tool = with_tip(ctx, hwnd, |t| t.tools[index].clone());
                write_tool(memory, ti, &tool, wide);
            }
            1
        }
        TTM_RELAYEVENT => {
            if lparam != 0 {
                let view = View::new(memory, &crate::win32::x64::MSG, lparam);
                let (from, message, l) = (view.get32(memory, 0), view.get32(memory, 1), view.get32(memory, 3));
                relay(ctx, memory, hwnd, from, message, l);
            }
            0
        }
        TTM_WINDOWFROMPOINT => {
            if lparam == 0 {
                return 0;
            }
            let (x, y) = (memory.read_u32(lparam).unwrap_or(0) as i32, memory.read_u32(lparam + 4).unwrap_or(0) as i32);
            window_from_point(ctx, x, y)
        }
        TTM_TRACKACTIVATE => {
            if wparam != 0 {
                let Some((index, _, _)) = named(ctx, memory, hwnd, lparam, false) else { return 0 };
                with_tip(ctx, hwnd, |t| {
                    t.track_tool = Some(index);
                    t.tracking = true;
                });
                show(ctx, memory, hwnd, true);
            } else {
                track_hide(ctx, memory, hwnd);
                with_tip(ctx, hwnd, |t| {
                    t.tracking = false;
                    t.track_tool = None;
                });
            }
            0
        }
        TTM_TRACKPOSITION => {
            let tracking = with_tip(ctx, hwnd, |t| {
                t.track_pos = ((lparam & 0xFFFF) as i32, (lparam >> 16) as i32);
                t.tracking
            });
            if tracking {
                show(ctx, memory, hwnd, true);
            }
            0
        }
        TTM_SETDELAYTIME => {
            with_tip(ctx, hwnd, |t| t.set_delay(wparam, (lparam & 0xFFFF) as i16 as i32));
            0
        }
        TTM_GETDELAYTIME => with_tip(ctx, hwnd, |t| t.delay(wparam)),
        TTM_SETMAXTIPWIDTH => with_tip(ctx, hwnd, |t| core::mem::replace(&mut t.max_width, lparam as i32)) as u32,
        TTM_GETMAXTIPWIDTH => with_tip(ctx, hwnd, |t| t.max_width) as u32,
        TTM_SETTIPBKCOLOR => {
            with_tip(ctx, hwnd, |t| t.back = wparam);
            0
        }
        TTM_SETTIPTEXTCOLOR => {
            with_tip(ctx, hwnd, |t| t.fore = wparam);
            0
        }
        TTM_GETTIPBKCOLOR => with_tip(ctx, hwnd, |t| t.back),
        TTM_GETTIPTEXTCOLOR => with_tip(ctx, hwnd, |t| t.fore),
        TTM_SETMARGIN => {
            if let Some(rect) = (lparam != 0).then(|| crate::win32::gdi::read_rect(memory, lparam)).flatten() {
                with_tip(ctx, hwnd, |t| t.margin = rect);
            }
            0
        }
        TTM_GETMARGIN => {
            if lparam != 0 {
                let margin = with_tip(ctx, hwnd, |t| t.margin);
                let _ = crate::win32::gdi::write_rect(memory, lparam, margin);
            }
            0
        }
        TTM_POP => {
            hide(ctx, memory, hwnd);
            0
        }
        // TTM_POPUP: the tip of the tool under the pointer, at once.
        TTM_POPUP => {
            let now = check_tool(ctx, hwnd, false);
            if now.is_some() {
                with_tip(ctx, hwnd, |t| t.tool = now);
                show(ctx, memory, hwnd, false);
            }
            0
        }
        TTM_UPDATE => {
            if with_tip(ctx, hwnd, |t| t.current.is_some()) {
                user::update_window(ctx, memory, hwnd);
            }
            0
        }
        TTM_GETBUBBLESIZE => {
            if named(ctx, memory, hwnd, lparam, false).is_none() {
                return 0;
            }
            // The tip's window (Windows, LABELS guests, run 50394543470:
            // 156 x 23 for a version 5 tip 156 x 23, 164 x 25 for a
            // version 6 one 163 x 24).
            let (w, h) = tip_size(ctx, hwnd);
            let border = if style_of(ctx, hwnd) & WS_BORDER != 0 { 2 } else { 0 } + i32::from(ctx.shared.borrow().uxtheme.themed);
            ((w + border) as u32 & 0xFFFF) | (((h + border) as u32 & 0xFFFF) << 16)
        }
        // TTM_ADJUSTRECT(text rect to window rect, or back).
        TTM_ADJUSTRECT => {
            let Some(mut rect) = (lparam != 0).then(|| crate::win32::gdi::read_rect(memory, lparam)).flatten() else { return 0 };
            let sign = if wparam != 0 { 1 } else { -1 };
            let (balloon, margin, titled) = (style_of(ctx, hwnd) & TTS_BALLOON != 0, with_tip(ctx, hwnd, |t| t.margin), with_tip(ctx, hwnd, |t| !t.title.is_empty()));
            let m = BALLOON_TEXT_MARGIN;
            let (left, top, right, bottom) = if balloon {
                BALLOON_ADJUST
            } else if titled {
                (m, m, m, m)
            } else {
                plain_margins(ctx).1
            };
            // (A version 6 balloon has no margins, #981.)
            let margin = if balloon && ctx.shared.borrow().uxtheme.themed { Rect::default() } else { margin };
            rect.left -= sign * (left + margin.left);
            rect.top -= sign * (top + margin.top);
            rect.right += sign * (right + margin.right);
            rect.bottom += sign * (bottom + margin.bottom);
            let _ = crate::win32::gdi::write_rect(memory, lparam, rect);
            1
        }
        TTM_SETTITLEA | TTM_SETTITLEW => {
            let title = if lparam < 0x10000 {
                Vec::new()
            } else if wide {
                unicode::read_wstr(memory, lparam)
            } else {
                unicode::ansi_to_wide(&crate::win32::read_cstr(memory, lparam))
            };
            with_tip(ctx, hwnd, |t| {
                t.title = title;
                t.title_icon = wparam;
            });
            1
        }
        // TTM_GETTITLE(0, TTGETTITLE { dwSize, uTitleBitmap, cch, pszTitle }).
        TTM_GETTITLE => {
            if lparam == 0 {
                return 0;
            }
            let layout = Layout::new(&[F::D, F::D, F::D, F::P]);
            let view = View::new(memory, &layout, lparam);
            let (title, icon) = with_tip(ctx, hwnd, |t| (t.title.clone(), t.title_icon));
            view.set(memory, 1, icon);
            let (cch, at) = (view.get32(memory, 2) as usize, view.get32(memory, 3));
            if at != 0 && cch > 0 {
                let n = title.len().min(cch - 1);
                unicode::write_wide(memory, at, &title[..n], true);
            }
            0
        }
        0x0400..=0x04FF => 0,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// WM_PAINT: the background in its colour (a balloon's region framed),
/// a title in bold, the text's lines in the face with the fonts linked to
/// it for what it lacks.
///
/// The tool's window is told (#1013; `draw1013.c`, run 50516098386,
/// "tip", comctl32 5 and 6): NM_CUSTOMDRAW CDDS_PREPAINT before the text
/// is drawn, in the paint DC holding the tip's font and text colour, the
/// rectangle the text is drawn in (version 5's "2 1 27 16" in a client
/// area of 29 x 17; version 6's "6 2 32 18" in a borderless 38 x 20);
/// CDDS_POSTPAINT after
/// it when that answers CDRF_NOTIFYPOSTPAINT and not CDRF_SKIPDEFAULT,
/// its rectangle version 6's a pixel longer ("6 2 33 19"). The text is
/// drawn whatever the answer (CDRF_SKIPDEFAULT too), in the text colour
/// the DC holds after it (red put there shows red without
/// CDRF_NEWFONT), and with CDRF_NEWFONT in the DC's font.
fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let tip = with_tip(ctx, hwnd, |t| t.clone());
    let balloon = style_of(ctx, hwnd) & TTS_BALLOON != 0;
    let (lines, _, _) = drawn_lines(ctx, hwnd, &tip.text);
    let (_, bold) = faces();
    let tip_font = tip_font(ctx, hwnd);
    let (plain, _) = plain_margins(ctx);
    let mut on_dc: Vec<(i32, i32, &[u16])> = Vec::new();
    let themed = ctx.shared.borrow().uxtheme.themed;
    let title = (!tip.title.is_empty()).then(|| FaceLine::new(ctx, if balloon && themed { gfx::pick_face(BALLOON_TITLE_FACE_V6, false) } else { bold }, &tip.title));
    let title_row = if balloon { balloon_title_row(ctx, hwnd, themed) } else { bold.height + BALLOON_TITLE_TEXT_SPACING };
    let (width, height, region) = {
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map_or((0, 0, None), |w| {
            let (cw, ch) = user::client_size(w);
            (cw, ch, w.region.clone())
        })
    };
    let (back, title_fore) = (gfx::colorref_to_rgb(tip.back), gfx::colorref_to_rgb(tip.fore));
    // Where the title and the text go.
    let mut text = Rect::new(0, 0, width, height);
    let mut title_at = None;
    // A balloon's rectangle as NM_CUSTOMDRAW says it (`balloon_text_rect`).
    let mut told = None;
    if balloon {
        let margin = if themed { Rect::default() } else { tip.margin };
        let (_, _, text_height) = layout_text(ctx, hwnd, &tip.text);
        let row = title.is_some().then_some(title_row);
        let (rect, at, inner) = balloon_layout(themed, (width, height), text_height, row, tip.title_icon, tip.below, margin);
        (told, title_at, text) = (Some(rect), at, inner);
    } else if title.is_some() {
        let m = BALLOON_TEXT_MARGIN;
        let margin = tip.margin;
        text = Rect::new(m + margin.left, m + margin.top, width - m - margin.right, height - m - margin.bottom);
        title_at = Some((text.left, text.top));
        text.top += title_row;
    } else {
        text = Rect::new(text.left + plain.0 + tip.margin.left, text.top + plain.1 + tip.margin.top, text.right - plain.2 - tip.margin.right, text.bottom - plain.3 - tip.margin.bottom);
    }
    // NM_CUSTOMDRAW's rectangles: before the text is drawn and after.
    // (Version 6's tip has no border on Windows, OTW's a border of 1: its
    // client area is a pixel further in, and its rectangles are said
    // from the window's corner.)
    let (before, after) = match told {
        // (A balloon's: the rectangle before the text is drawn a pixel
        // shorter both ways than after; version 5's one line without a
        // title the shorter one both times.)
        Some(rect) => {
            let short = Rect::new(rect.left, rect.top, rect.right - 1, rect.bottom - 1);
            let single = draw_flags(ctx, hwnd) & DT_SINGLELINE != 0 && title.is_none();
            (short, if !themed && single { short } else { rect })
        }
        None => {
            let after = if themed && title.is_none() { Rect::new(text.left + 1, text.top + 1, text.right + 3, text.bottom + 3) } else { text };
            let before = if themed { Rect::new(after.left, after.top, after.right - 1, after.bottom - 1) } else { after };
            (before, after)
        }
    };
    let tool = tip.drawn_tool.and_then(|i| tip.tools.get(i).cloned());
    let flags = draw_flags(ctx, hwnd);
    let set = (if tip.font != 0 { tip.font } else { ctx.shared.borrow().gdi.dcs.get(&hdc).map_or(0, |dc| dc.attrs.font) }, gfx::colorref_to_rgb(tip.fore));
    crate::win32::header::dc_font_colour(ctx, hdc, Some(set));
    let answer = tool.as_ref().map_or(0, |tool| custom_draw(ctx, memory, hwnd, tool, CDDS_PREPAINT, hdc, before, flags));
    let (dc_font, fore) = crate::win32::header::dc_font_colour(ctx, hdc, None);
    let font = if answer & CDRF_NEWFONT != 0 && dc_font != set.0 {
        let font = LabelFont::of(ctx, dc_font);
        if themed { font.drawn() } else { font }
    } else {
        tip_font
    };
    let laid: Vec<Option<FaceLine>> = lines.iter().map(|l| font.line(ctx, l)).collect();
    let mut shared = ctx.shared.borrow_mut();
    user::with_painter(&mut shared, hwnd, true, |p| {
        p.fill(Rect::new(0, 0, width, height), back);
        if let (Some(title), Some((x, y))) = (&title, title_at) {
            let title_face = if balloon && themed { gfx::pick_face(BALLOON_TITLE_FACE_V6, false) } else { bold };
            p.line_in(title_face, x, y, title, title_fore);
        }
        for (i, (units, line)) in lines.iter().zip(&laid).enumerate() {
            let y = text.top + i as i32 * font.height();
            match (&font, line) {
                (LabelFont::Face(face), Some(line)) => {
                    p.line_in(face, text.left, y, line, fore);
                }
                _ => on_dc.push((text.left, y, units)),
            }
        }
        // A balloon's frame: its region's edge (the default frame is the
        // window's rectangle).
        if let (true, Some(region)) = (balloon, &region) {
            let frame = sys_color(6);
            for y in 0..height {
                for x in 0..width {
                    if region.contains(x, y) && [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)].iter().any(|&(a, b)| !region.contains(a, b)) {
                        p.pixel(x, y, frame);
                    }
                }
            }
        }
    });
    drop(shared);
    for (x, y, units) in on_dc {
        font.draw_on_dc(ctx, memory, hdc, x, y, units, fore, Rect::new(0, 0, width, height));
    }
    if let (Some(tool), true) = (&tool, answer & CDRF_NOTIFYPOSTPAINT != 0 && answer & CDRF_SKIPDEFAULT == 0) {
        custom_draw(ctx, memory, hwnd, tool, CDDS_POSTPAINT, hdc, after, flags);
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

// ── The tooltips controls make themselves ───────────────────────────────

/// A control's own tooltip (Wine's TOOLBAR_TooltipCreateControl, the
/// status bar's): a popup owned by the control, NM_TOOLTIPSCREATED to the
/// control's parent.
fn create_control_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, control: u32, notify_to: u32, id: u32) -> u32 {
    let params = user::CreateParams { class: "tooltips_class32".into(), style: WS_POPUP, parent: control, wide: true, ..Default::default() };
    let tip = user::create_window(ctx, memory, params);
    if tip == 0 {
        return 0;
    }
    with_control_tip(ctx, control, |c| c.tip = tip);
    if exists(ctx, notify_to) {
        let size = TOOLTIPSCREATED.size(memory.ptr_size() == 8);
        let block = user::scratch(ctx, size);
        if block != 0 {
            let view = View::new(memory, &TOOLTIPSCREATED, block);
            for (field, value) in [control, id, NM_TOOLTIPSCREATED, tip].into_iter().enumerate() {
                view.set(memory, field, value);
            }
            user::send(ctx, memory, notify_to, WM_NOTIFY, id, block);
            user::free_scratch(ctx, block);
        }
    }
    tip
}

/// The control's tools as its parts or buttons now are: (id, rect) each,
/// a callback; the others gone.
fn sync_tools(ctx: &ApiContext, tip: u32, control: u32, wanted: &[(u32, Rect)]) {
    if !is_tooltip(ctx, tip) {
        return;
    }
    with_tip(ctx, tip, |t| {
        let mut index = 0;
        while index < t.tools.len() {
            let tool = &t.tools[index];
            if tool.hwnd == control && tool.flags & TTF_IDISHWND == 0 && !wanted.iter().any(|&(id, _)| u64::from(id) == tool.id) {
                t.remove(index);
            } else {
                index += 1;
            }
        }
        for &(id, rect) in wanted {
            match t.find(control, u64::from(id)) {
                Some(i) => t.tools[i].rect = rect,
                None => t.tools.push(Tool { hwnd: control, id: u64::from(id), rect, text: TipText::Callback, wide: true, ..Tool::default() }),
            }
        }
    });
}

/// The mouse message relayed to a control's tooltip, as its TTM_RELAYEVENT.
fn relay_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, tip: u32, control: u32, msg: u32, lparam: u32) {
    if is_tooltip(ctx, tip) {
        relay(ctx, memory, tip, control, msg, lparam);
    }
}

/// TTN_GETDISPINFOW from a control's tooltip, forwarded to the control's
/// parent (Wine's TOOLBAR_TTGetDispInfo's last resort): TTN_GETDISPINFOW
/// to a Unicode parent and, if it gave no text, TTN_GETDISPINFOA; to an
/// ANSI parent only the A one, its text brought back as UTF-16. Returns
/// the parent's answer.
fn forward_dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u32, block: u32) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let view = View::new(memory, &DISPINFO_W, block);
    let id = view.get(memory, 1);
    let mut answer = 0;
    if crate::win32::controls::notifies_wide(ctx, parent) || crate::win32::misc::is_window_unicode(ctx, parent) {
        answer = user::send(ctx, memory, parent, WM_NOTIFY, id as u32, block);
        let raw = view.get(memory, DI_TEXT);
        if raw != 0 && (raw < 0x10000 || memory.read_bytes(raw as u32, 2).is_some_and(|b| b != [0, 0])) {
            return answer;
        }
    }
    let (from, hinst, flags, lparam) = (view.get32(memory, 0), view.get32(memory, DI_HINST), view.get32(memory, DI_FLAGS), view.get(memory, DI_LPARAM));
    let a = new_dispinfo(ctx, memory, from, id, TTN_GETDISPINFOA, flags, lparam, false);
    if a == 0 {
        return answer;
    }
    let av = View::new(memory, &DISPINFO_A, a);
    av.set(memory, DI_HINST, hinst);
    answer = user::send(ctx, memory, parent, WM_NOTIFY, id as u32, a);
    let (hinst, flags, lparam) = (av.get32(memory, DI_HINST), av.get32(memory, DI_FLAGS), av.get(memory, DI_LPARAM));
    view.set(memory, DI_HINST, hinst);
    view.set(memory, DI_FLAGS, flags);
    view.set_wide(memory, DI_LPARAM, lparam);
    let raw = av.get(memory, DI_TEXT);
    if raw != 0 && raw < 0x10000 {
        view.set(memory, DI_TEXT, raw as u32);
    } else if raw != 0 && raw != callback_ptr(x64) {
        let units = unicode::ansi_to_wide(&crate::win32::read_cstr(memory, raw as u32));
        if !units.is_empty() {
            set_dispinfo_text(ctx, memory, block, &units);
        }
    }
    user::free_scratch(ctx, a);
    answer
}

/// Text into an NMTTDISPINFOW: in its szText if it fits, else in a block
/// of the control's (kept until the next).
fn set_dispinfo_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: u32, units: &[u16]) {
    let view = View::new(memory, &DISPINFO_W, block);
    if units.len() < 80 {
        let at = view.at(DI_SZTEXT);
        unicode::write_wide(memory, at, units, true);
        view.set(memory, DI_TEXT, at);
        return;
    }
    let long = user::scratch(ctx, (units.len() as u32 + 1) * 2);
    if long != 0 {
        unicode::write_wide(memory, long, units, true);
        view.set(memory, DI_TEXT, long);
        // Freed when the next one is made (the tip copies it at once).
        let mut shared = ctx.shared.borrow_mut();
        let old = core::mem::replace(&mut shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().tip_text_block, long);
        drop(shared);
        user::free_scratch(ctx, old);
    }
}

/// What a toolbar does about its tooltip (TBSTYLE_TOOLTIPS), before its
/// own procedure: made at the first mouse move over it (or TB_GETTOOLTIPS)
/// with a tool for each button, the mouse messages relayed to it, its
/// TTN_GETDISPINFO answered (Wine's TOOLBAR_TTGetDispInfo: TBN_GETINFOTIP,
/// a hidden label with TBSTYLE_EX_MIXEDBUTTONS, else the parent asked);
/// WM_NOTIFYFORMAT from it answered Unicode. Some(answer) when the
/// message is taken.
pub fn toolbar_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    let tip = control_tip(ctx, hwnd).map_or(0, |c| c.tip);
    let wants = style_of(ctx, hwnd) & TBSTYLE_TOOLTIPS != 0;
    match msg {
        WM_MOUSEMOVE | 0x0201 | 0x0202 | 0x0204 | 0x0205 | 0x0207 | 0x0208 => {
            let tip = if tip == 0 && wants && msg == WM_MOUSEMOVE { create_toolbar_tip(ctx, memory, hwnd) } else { tip };
            trace(format_args!("toolbar {hwnd:#x} mouse {msg:#x} {lparam:#x}: tip {tip:#x}"));
            if tip != 0 {
                sync_toolbar(ctx, tip, hwnd);
                relay_to(ctx, memory, tip, hwnd, msg, lparam);
            }
            None
        }
        WM_NOTIFYFORMAT if tip != 0 && wparam == tip => Some(NFR_UNICODE),
        WM_NOTIFY if lparam != 0 => {
            let view = View::new(memory, &crate::win32::x64::NMHDR, lparam);
            let (from, code) = (view.get32(memory, 0), view.get32(memory, 2));
            if tip == 0 || from != tip {
                return None;
            }
            match code {
                TTN_GETDISPINFOW => Some(toolbar_dispinfo(ctx, memory, hwnd, lparam)),
                TTN_GETDISPINFOA | TTN_SHOW | TTN_POP => Some(0),
                _ => None,
            }
        }
        TB_GETTOOLTIPS => Some(if tip == 0 && wants { create_toolbar_tip(ctx, memory, hwnd) } else { tip }),
        TB_SETTOOLTIPS => {
            trace(format_args!("toolbar {hwnd:#x} TB_SETTOOLTIPS {wparam:#x}"));
            with_control_tip(ctx, hwnd, |c| c.tip = wparam);
            Some(0)
        }
        // WM_DESTROY: its tooltip goes with it.
        0x0002 => {
            drop_control_tip(ctx, memory, hwnd, tip);
            None
        }
        _ => None,
    }
}

fn drop_control_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, control: u32, tip: u32) {
    ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().control_tips.remove(&control);
    if exists(ctx, tip) {
        user::destroy_window(ctx, memory, tip);
    }
}

fn create_toolbar_tip(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let (parent, id) = crate::win32::commctrl::toolbar_notify_target(ctx, hwnd);
    let tip = create_control_tip(ctx, memory, hwnd, parent, id);
    if tip != 0 {
        sync_toolbar(ctx, tip, hwnd);
    }
    tip
}

fn sync_toolbar(ctx: &ApiContext, tip: u32, hwnd: u32) {
    let wanted: Vec<(u32, Rect)> = crate::win32::commctrl::tip_buttons(ctx, hwnd).into_iter().filter(|b| !b.separator).map(|b| (b.command, b.rect)).collect();
    sync_tools(ctx, tip, hwnd, &wanted);
}

/// A toolbar's answer to its tooltip's TTN_GETDISPINFOW for button
/// `idFrom`: the parent's TBN_GETINFOTIP, else a label not shown
/// (TBSTYLE_EX_MIXEDBUTTONS without BTNS_SHOWTEXT), else the parent's
/// TTN_GETDISPINFO.
fn toolbar_dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, block: u32) -> u32 {
    let view = View::new(memory, &DISPINFO_W, block);
    let command = view.get32(memory, 1);
    let buttons = crate::win32::commctrl::tip_buttons(ctx, hwnd);
    let Some(button) = buttons.iter().find(|b| b.command == command && !b.separator) else { return 0 };
    let (parent, id) = crate::win32::commctrl::toolbar_notify_target(ctx, hwnd);
    if !exists(ctx, parent) {
        return 0;
    }
    // TBN_GETINFOTIPA/W(pszText, cchTextMax, iItem, lParam).
    let wide = crate::win32::controls::notifies_wide(ctx, parent) || crate::win32::misc::is_window_unicode(ctx, parent);
    let x64 = memory.ptr_size() == 8;
    let size = GETINFOTIP.size(x64);
    let capacity = INFOTIPSIZE as u32;
    let info = user::scratch(ctx, size + capacity * 2 + 2);
    if info != 0 {
        let _ = memory.write_bytes(info, &vec![0u8; (size + capacity * 2 + 2) as usize]);
        let text = info + size;
        let iv = View::new(memory, &GETINFOTIP, info);
        for (field, value) in [(0, hwnd), (1, id), (2, if wide { TBN_GETINFOTIPW } else { TBN_GETINFOTIPA }), (3, text), (4, capacity), (5, command), (6, button.data)] {
            iv.set(memory, field, value);
        }
        user::send(ctx, memory, parent, WM_NOTIFY, id, info);
        let at = iv.get32(memory, 3);
        let units = if at == 0 {
            Vec::new()
        } else if wide {
            unicode::read_wstr(memory, at)
        } else {
            unicode::ansi_to_wide(&crate::win32::read_cstr(memory, at))
        };
        user::free_scratch(ctx, info);
        if !units.is_empty() {
            set_dispinfo_text(ctx, memory, block, &units);
            return 0;
        }
    }
    if button.ex_style & TBSTYLE_EX_MIXEDBUTTONS != 0 && button.style & BTNS_SHOWTEXT == 0 && !button.label.is_empty() {
        set_dispinfo_text(ctx, memory, block, &button.label);
        return 0;
    }
    forward_dispinfo(ctx, memory, parent, block)
}

/// A toolbar button as its tooltip sees it.
#[derive(Clone, Debug, Default)]
pub struct TipButton {
    pub command: u32,
    pub separator: bool,
    pub rect: Rect,
    pub data: u32,
    pub label: Vec<u16>,
    pub style: u8,
    pub ex_style: u32,
}

/// What a status bar does about its tooltip (SBT_TOOLTIPS), before its
/// own procedure: made with it, a tool for each part, the mouse relayed;
/// SB_SETTIPTEXT and SB_GETTIPTEXT keep a part's tip; a part shows its
/// tip when its text does not fit (or it has none), the parent asked
/// (TTN_GETDISPINFO) when no tip was set.
pub fn status_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> Option<u32> {
    let tip = control_tip(ctx, hwnd).map_or(0, |c| c.tip);
    match msg {
        // WM_CREATE: its tooltip, with SBT_TOOLTIPS.
        0x0001 => {
            if tip == 0 && style_of(ctx, hwnd) & SBT_TOOLTIPS != 0 {
                let (parent, id) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), |w| (w.parent, w.id));
                create_control_tip(ctx, memory, hwnd, parent, id);
            }
            None
        }
        WM_MOUSEMOVE | 0x0201 | 0x0202 | 0x0204 | 0x0205 | 0x0207 | 0x0208 if tip != 0 => {
            let wanted: Vec<(u32, Rect)> = crate::win32::commctrl::status_parts(ctx, hwnd).into_iter().enumerate().map(|(i, (rect, _))| (i as u32, rect)).collect();
            sync_tools(ctx, tip, hwnd, &wanted);
            relay_to(ctx, memory, tip, hwnd, msg, lparam);
            None
        }
        WM_NOTIFYFORMAT if tip != 0 && wparam == tip => Some(NFR_UNICODE),
        WM_NOTIFY if lparam != 0 && tip != 0 => {
            let view = View::new(memory, &crate::win32::x64::NMHDR, lparam);
            let (from, code) = (view.get32(memory, 0), view.get32(memory, 2));
            if from != tip {
                return None;
            }
            match code {
                TTN_GETDISPINFOW => Some(status_dispinfo(ctx, memory, hwnd, lparam)),
                TTN_GETDISPINFOA | TTN_SHOW | TTN_POP => Some(0),
                _ => None,
            }
        }
        SB_SETTIPTEXTA | SB_SETTIPTEXTW => {
            let text = if lparam < 0x10000 {
                Vec::new()
            } else if msg == SB_SETTIPTEXTW {
                unicode::read_wstr(memory, lparam)
            } else {
                unicode::ansi_to_wide(&crate::win32::read_cstr(memory, lparam))
            };
            with_control_tip(ctx, hwnd, |c| c.texts.insert(wparam & 0xFFFF, text));
            Some(0)
        }
        // SB_GETTIPTEXTA/W(MAKEWPARAM(part, capacity), buffer).
        SB_GETTIPTEXTA | SB_GETTIPTEXTW => {
            let (part, capacity) = (wparam & 0xFFFF, (wparam >> 16) as usize);
            let text = control_tip(ctx, hwnd).and_then(|c| c.texts.get(&part).cloned()).unwrap_or_default();
            if lparam != 0 && capacity > 0 {
                if msg == SB_GETTIPTEXTW {
                    let n = text.len().min(capacity - 1);
                    unicode::write_wide(memory, lparam, &text[..n], true);
                } else {
                    let bytes = unicode::wide_to_ansi(&text);
                    let n = bytes.len().min(capacity - 1);
                    let _ = memory.write_bytes(lparam, &[&bytes[..n], b"\0"].concat());
                }
            }
            Some(0)
        }
        0x0002 => {
            drop_control_tip(ctx, memory, hwnd, tip);
            None
        }
        _ => None,
    }
}

/// A status bar's answer to its tooltip for part `idFrom`: nothing while
/// the part's text fits; else the tip SB_SETTIPTEXT gave, or the parent's
/// TTN_GETDISPINFO.
fn status_dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, block: u32) -> u32 {
    let view = View::new(memory, &DISPINFO_W, block);
    let part = view.get32(memory, 1);
    let parts = crate::win32::commctrl::status_parts(ctx, hwnd);
    let Some((rect, text)) = parts.get(part as usize) else { return 0 };
    let shown: Vec<u16> = text.iter().copied().filter(|&u| u != u16::from(b'\t')).collect();
    let fits = !shown.is_empty() && crate::win32::commctrl::status_font(ctx, hwnd).width(ctx, &shown) <= rect.width() - 8;
    if fits {
        return 0;
    }
    if let Some(tip) = control_tip(ctx, hwnd).and_then(|c| c.texts.get(&part).cloned()).filter(|t| !t.is_empty()) {
        set_dispinfo_text(ctx, memory, block, &tip);
        return 0;
    }
    let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
    if !exists(ctx, parent) {
        return 0;
    }
    forward_dispinfo(ctx, memory, parent, block)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::Sparse;

    const PARENT: u32 = 0x100;
    const PARENT_PROC: u32 = 0x40_9000;
    const PROCS: [(u32, &str); 5] = [
        (0x7000_0400, "OTW_TooltipProc"),
        (0x7000_0404, "OTW_TooltipSubclassProc"),
        (0x7000_0408, "OTW_SubclassProc"),
        (0x7000_040C, "OTW_ToolbarProc"),
        (0x7000_0410, "OTW_StatusProc"),
    ];

    /// A program whose window (`PARENT`, its client at the screen's
    /// (100, 100)) records the notifications it is sent: (window, code,
    /// idFrom); answers WM_NOTIFYFORMAT with `format` and TTN_GETDISPINFO
    /// with `reply` (and `reply_flags`), TBN_GETINFOTIP with `info_tip`.
    struct Program {
        memory: Sparse,
        seen: Vec<(u32, u32, u32)>,
        format: u32,
        reply: Option<String>,
        reply_flags: u32,
        info_tip: Option<String>,
        /// #1013: NM_CUSTOMDRAW, as `draw1013.c` prints it (not in
        /// `seen`); the answers while measuring and drawing, and what
        /// to put in the DC: a font (for CDRF_NEWFONT), red (with
        /// CDRF_NEWFONT, or always).
        drawn: Vec<String>,
        draw_answers: (u32, u32),
        put_font: Option<u32>,
        put_red: bool,
        red_always: bool,
        ctx: Option<ApiContext>,
    }

    impl Program {
        fn new(ptr_size: u32) -> Self {
            Self { memory: Sparse::new(ptr_size), seen: Vec::new(), format: 0, reply: None, reply_flags: 0, info_tip: None, drawn: Vec::new(), draw_answers: (0, 0), put_font: None, put_red: false, red_always: false, ctx: None }
        }

        /// NM_CUSTOMDRAW from a tip, written down and answered (#1013).
        fn custom_draw(&mut self, hwnd: u32, lparam: u32) -> u32 {
            use crate::win32::header::{NMCD_HDC, NMCD_ITEM, NMCD_LPARAM, NMCD_RECT, NMCD_STAGE, NMCD_STATE};
            let view = View::new(&self.memory, &NMTTCUSTOMDRAW, lparam);
            let (stage, hdc, flags) = (view.get32(self, NMCD_STAGE), view.get32(self, NMCD_HDC), view.get32(self, NMTT_DRAWFLAGS));
            let r = crate::win32::gdi::read_rect(self, view.at(NMCD_RECT)).unwrap();
            let id = view.get32(self, 1);
            let answer = if stage != CDDS_PREPAINT { 0 } else if flags & DT_CALCRECT != 0 { self.draw_answers.0 } else { self.draw_answers.1 };
            if answer & CDRF_NEWFONT != 0 || (stage == CDDS_PREPAINT && self.red_always) {
                if let Some(ctx) = &self.ctx {
                    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                        if let (Some(font), false) = (self.put_font, self.red_always) {
                            dc.attrs.font = font;
                        }
                        if self.put_red || self.red_always {
                            dc.attrs.text_color = 0xFF;
                        }
                    }
                }
            }
            let who = if hwnd == PARENT { "the parent" } else { "the child" };
            let id = if id == 0x180 { "the child".to_string() } else { id.to_string() };
            let stage = if stage == CDDS_PREPAINT { "PREPAINT" } else { "POSTPAINT" };
            let (item, state, param) = (view.get32(self, NMCD_ITEM), view.get32(self, NMCD_STATE), view.get32(self, NMCD_LPARAM));
            self.drawn.push(format!("{who}: NM_CUSTOMDRAW from the tooltip id {id} {stage} rc {} {} {} {} hdc {} item {item} state {} lParam {param} uDrawFlags {flags:#x} -> {answer:#x}", r.left, r.top, r.right, r.bottom, if hdc != 0 { "set" } else { "0" }, if state == 0 { "0".to_string() } else { format!("{state:#x}") }));
            answer
        }

        fn codes(&self) -> Vec<u32> {
            self.seen.iter().map(|s| s.1).collect()
        }
    }

    impl GuestMemory for Program {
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
            let (hwnd, msg, lparam) = (args[0], args[1], args[3]);
            if msg == WM_NOTIFYFORMAT {
                return Some(self.format);
            }
            if msg != WM_NOTIFY {
                return Some(0);
            }
            let view = View::new(&self.memory, &crate::win32::x64::NMHDR, lparam);
            let (code, id) = (view.get32(self, 2), view.get32(self, 1));
            if code == crate::win32::header::NM_CUSTOMDRAW {
                return Some(self.custom_draw(hwnd, lparam));
            }
            self.seen.push((hwnd, code, id));
            if !matches!(code, TTN_GETDISPINFOA | TTN_GETDISPINFOW) {
                self.drawn.push(format!("{}: WM_NOTIFY {} from the tooltip", if hwnd == PARENT { "the parent" } else { "the child" }, code as i32));
            }
            match code {
                TTN_GETDISPINFOA | TTN_GETDISPINFOW => {
                    let wide = code == TTN_GETDISPINFOW;
                    if let Some(text) = self.reply.clone() {
                        let d = View::new(&self.memory, if wide { &DISPINFO_W } else { &DISPINFO_A }, lparam);
                        let at = d.get32(self, DI_TEXT);
                        crate::win32::nt6::write_text(self, at, &text, wide);
                        let flags = d.get32(self, DI_FLAGS);
                        let extra = self.reply_flags;
                        d.set(self, DI_FLAGS, flags | extra);
                    }
                }
                TBN_GETINFOTIPA | TBN_GETINFOTIPW => {
                    if let Some(text) = self.info_tip.clone() {
                        let d = View::new(&self.memory, &GETINFOTIP, lparam);
                        let at = d.get32(self, 3);
                        crate::win32::nt6::write_text(self, at, &text, code == TBN_GETINFOTIPW);
                    }
                }
                _ => {}
            }
            Some(0)
        }
    }

    /// A context whose OTW procedures are reachable, the program's
    /// top-level window active, its procedure W when `wide`.
    fn program(ptr_size: u32, wide: bool) -> (ApiContext, Program) {
        let ctx = ApiContext {
            builtin: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            procs: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            ..ApiContext::default()
        };
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = ptr_size == 8;
            shared.gui.screen = (1024, 768);
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, x: 100, y: 100, width: 400, height: 300, visible: true, class: "Program".into(), ..Default::default() });
            shared.gui.active_hwnd = PARENT;
            if wide {
                shared.gui.unicode_procs.insert(PARENT_PROC);
            }
        }
        (ctx, Program::new(ptr_size))
    }

    fn create_tip(ctx: &ApiContext, p: &mut Program, style: u32) -> u32 {
        let params = user::CreateParams { class: "tooltips_class32".into(), style: WS_POPUP | style, parent: PARENT, ..Default::default() };
        let tip = user::create_window(ctx, p, params);
        assert_ne!(tip, 0);
        tip
    }

    const TI: u32 = 0x2_0000;
    const BUF: u32 = 0x2_1000;
    const TEXT: u32 = 0x2_2000;

    /// A TTTOOLINFO at `TI` of `size` bytes (0: the whole V3).
    #[allow(clippy::too_many_arguments)]
    fn info(p: &mut Program, size: u32, flags: u32, hwnd: u32, id: u64, rect: Rect, text: u64, lparam: u32) {
        let x64 = p.ptr_size() == 8;
        let _ = p.write_bytes(TI, &[0u8; 80]);
        let view = View::new(p, &TOOLINFO, TI);
        view.set(p, TI_SIZE, if size == 0 { v3_size(x64) } else { size });
        view.set(p, TI_FLAGS, flags);
        view.set(p, TI_HWND, hwnd);
        view.set_wide(p, TI_ID, id);
        let _ = crate::win32::gdi::write_rect(p, view.at(TI_RECT), rect);
        view.set_wide(p, TI_TEXT, text);
        view.set(p, TI_LPARAM, lparam);
        view.set_wide(p, TI_RESERVED, 0xDEAD_BEEF);
    }

    fn text_at(p: &mut Program, va: u32, text: &str, wide: bool) -> u64 {
        crate::win32::nt6::write_text(p, va, text, wide);
        u64::from(va)
    }

    fn send(ctx: &ApiContext, p: &mut Program, tip: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
        user::send(ctx, p, tip, msg, wparam, lparam)
    }

    /// TTM_GETTEXTA/W of tool (hwnd, id) into `BUF`.
    fn get_text(ctx: &ApiContext, p: &mut Program, tip: u32, hwnd: u32, id: u64, wide: bool) -> String {
        let _ = p.write_bytes(BUF, &[0u8; 512]);
        info(p, 0, 0, hwnd, id, Rect::default(), u64::from(BUF), 0);
        send(ctx, p, tip, if wide { TTM_GETTEXTW } else { TTM_GETTEXTA }, 0, TI);
        crate::win32::nt6::read_text(p, BUF, wide)
    }

    const TOOL: Rect = Rect::new(10, 10, 60, 30);

    /// #729: tools are kept and given back as Wine's test_gettext and
    /// test_ttm_gettoolinfo find them: TTM_GETTEXT gives a tool's text (cut
    /// at a tab unless TTS_NOPREFIX), TTM_GETTOOLINFO its lParam and a
    /// callback tool's LPSTR_TEXTCALLBACK, TTM_ENUMTOOLS by index,
    /// TTM_DELTOOL takes it away; W text whole past the code page.
    #[test]
    fn tools_are_kept_and_given_back() {
        for ptr in [4, 8] {
            let (ctx, mut p) = program(ptr, false);
            let tip = create_tip(&ctx, &mut p, 0);
            let x64 = ptr == 8;
            let t = text_at(&mut p, TEXT, "testtip", false);
            info(&mut p, 0, 0, 0, 0x1235_ABCD, TOOL, t, 0x1ABE_11ED);
            assert_eq!(send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI), 1);
            assert_eq!(get_text(&ctx, &mut p, tip, 0, 0x1235_ABCD, false), "testtip");
            assert_eq!(send(&ctx, &mut p, tip, 0x000E, 0, 0), 0, "WM_GETTEXTLENGTH: nothing shown");
            // TTM_GETTOOLINFOA: lParam, and the text into the buffer.
            info(&mut p, 0, 0, 0, 0x1235_ABCD, Rect::default(), u64::from(BUF), 0);
            assert_eq!(send(&ctx, &mut p, tip, TTM_GETTOOLINFOA, 0, TI), 1);
            let view = View::new(&p, &TOOLINFO, TI);
            assert_eq!(view.get(&mut p, TI_LPARAM), 0x1ABE_11ED);
            assert_eq!(crate::win32::gdi::read_rect(&mut p, view.at(TI_RECT)), Some(TOOL));
            assert_eq!(view.get(&mut p, TI_RESERVED), 0xDEAD_BEEF, "lpReserved left alone");
            assert_eq!(crate::win32::nt6::read_text(&mut p, BUF, false), "testtip");
            // Text with a tab: cut there, whole with TTS_NOPREFIX.
            let t = text_at(&mut p, TEXT, "testtip\ttest2", false);
            info(&mut p, 0, 0, 0, 0x1235_ABCE, TOOL, t, 0);
            send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
            assert_eq!(get_text(&ctx, &mut p, tip, 0, 0x1235_ABCE, false), "testtip");
            ctx.shared.borrow_mut().gui.window_mut(tip).unwrap().style |= TTS_NOPREFIX;
            assert_eq!(get_text(&ctx, &mut p, tip, 0, 0x1235_ABCE, false), "testtip\ttest2");
            // A W tool: its text whole through the W messages, through the
            // code page through the A ones.
            let t = text_at(&mut p, TEXT, "Zażółć 😀 漢字", true);
            info(&mut p, 0, 0, PARENT, 7, TOOL, t, 0);
            send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI);
            assert_eq!(get_text(&ctx, &mut p, tip, PARENT, 7, true), "Zażółć 😀 漢字");
            assert_eq!(get_text(&ctx, &mut p, tip, PARENT, 7, false).chars().count(), "Zażółć ".chars().count() + 2 + 1 + 2);
            // A callback tool: TTM_GETTOOLINFO gives LPSTR_TEXTCALLBACK;
            // TTM_GETTEXT asks its window, in A (it answers NFR_ANSI).
            p.format = NFR_ANSI;
            info(&mut p, 0, 0, PARENT, 8, TOOL, callback_ptr(x64), 0);
            send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
            info(&mut p, 0, 0, PARENT, 8, Rect::default(), u64::from(BUF), 0);
            send(&ctx, &mut p, tip, TTM_GETTOOLINFOA, 0, TI);
            assert_eq!(View::new(&p, &TOOLINFO, TI).get(&mut p, TI_TEXT), callback_ptr(x64));
            p.reply = Some("callback".into());
            assert_eq!(get_text(&ctx, &mut p, tip, PARENT, 8, false), "callback");
            assert_eq!(p.seen.last(), Some(&(PARENT, TTN_GETDISPINFOA, 8)));
            // TTM_ENUMTOOLS by index; TTM_DELTOOL; the count.
            assert_eq!(send(&ctx, &mut p, tip, TTM_GETTOOLCOUNT, 0, 0), 4);
            info(&mut p, 0, 0, 0, 0, Rect::default(), 0, 0);
            assert_eq!(send(&ctx, &mut p, tip, TTM_ENUMTOOLSA, 2, TI), 1);
            assert_eq!(View::new(&p, &TOOLINFO, TI).get(&mut p, TI_ID), 7);
            assert_eq!(send(&ctx, &mut p, tip, TTM_ENUMTOOLSA, 4, TI), 0);
            info(&mut p, 0, 0, 0, 0x1235_ABCD, Rect::default(), 0, 0);
            send(&ctx, &mut p, tip, TTM_DELTOOLA, 0, TI);
            assert_eq!(send(&ctx, &mut p, tip, TTM_GETTOOLCOUNT, 0, 0), 3, "{ptr}-byte pointers");
        }
    }

    /// #729: the structure sizes taken (Wine's test_ttm_gettoolinfo): any
    /// A size adds; a W one past the V3 size does not; TTM_DELTOOLW with a
    /// size between V2 and V3 deletes nothing. The ANSI text given back
    /// is 80 bytes at most (test_longtextA), the W one whole.
    #[test]
    fn tool_info_sizes_and_long_text_are_windows() {
        let (ctx, mut p) = program(4, false);
        let tip = create_tip(&ctx, &mut p, 0);
        info(&mut p, v1_size(false) - 1, 0, 0, 0x1234_ABCD, TOOL, 0, 0);
        assert_eq!(send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI), 1);
        send(&ctx, &mut p, tip, TTM_DELTOOLA, 0, TI);
        assert_eq!(send(&ctx, &mut p, tip, TTM_GETTOOLCOUNT, 0, 0), 0);
        info(&mut p, v3_size(false) + 1, 0, 0, 0x1234_ABCD, TOOL, 0, 0);
        assert_eq!(send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI), 0, "past V3");
        info(&mut p, v2_size(false) + 1, 0, 0, 0x1234_ABCD, TOOL, 0, 0);
        assert_eq!(send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI), 1);
        send(&ctx, &mut p, tip, TTM_DELTOOLW, 0, TI);
        assert_eq!(send(&ctx, &mut p, tip, TTM_GETTOOLCOUNT, 0, 0), 1, "TTM_DELTOOLW with a size past V2");
        info(&mut p, v2_size(false), 0, 0, 0x1234_ABCD, TOOL, 0, 0);
        send(&ctx, &mut p, tip, TTM_DELTOOLW, 0, TI);
        assert_eq!(send(&ctx, &mut p, tip, TTM_GETTOOLCOUNT, 0, 0), 0);
        let long = "According to MSDN, TTM_ENUMTOOLS claims that TOOLINFO's lpszText is maximum 80 characters long.";
        let t = text_at(&mut p, TEXT, long, false);
        info(&mut p, 0, 0, 0, 1, TOOL, t, 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
        let _ = p.write_bytes(BUF, &[0u8; 512]);
        info(&mut p, 0, 0, 0, 0, Rect::default(), u64::from(BUF), 0);
        assert_eq!(send(&ctx, &mut p, tip, TTM_ENUMTOOLSA, 0, TI), 1);
        assert_eq!(crate::win32::nt6::read_text(&mut p, BUF, false).len(), 80);
        let _ = p.write_bytes(BUF, &[0u8; 512]);
        info(&mut p, 0, 0, 0, 0, Rect::default(), u64::from(BUF), 0);
        assert_eq!(send(&ctx, &mut p, tip, TTM_ENUMTOOLSW, 0, TI), 1);
        assert_eq!(crate::win32::nt6::read_text(&mut p, BUF, true), long);
    }

    /// #729: TTN_GETDISPINFO in the character set the tool's window
    /// answered WM_NOTIFYFORMAT in (none: as its procedure takes text);
    /// with TTF_DI_SETITEM the tool keeps the text and asks no more.
    #[test]
    fn a_callback_asks_in_the_windows_character_set() {
        let (ctx, mut p) = program(4, true);
        let tip = create_tip(&ctx, &mut p, 0);
        p.reply = Some("Żółw 漢字".into());
        info(&mut p, 0, 0, PARENT, 1, TOOL, callback_ptr(false), 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI);
        assert_eq!(p.seen, vec![], "WM_NOTIFYFORMAT is no notification");
        assert_eq!(get_text(&ctx, &mut p, tip, PARENT, 1, true), "Żółw 漢字");
        assert_eq!(p.codes(), vec![TTN_GETDISPINFOW], "a W window not answering: W");
        p.format = NFR_ANSI;
        p.reply = Some("ansi".into());
        info(&mut p, 0, 0, PARENT, 2, TOOL, callback_ptr(false), 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI);
        p.reply_flags = TTF_DI_SETITEM;
        assert_eq!(get_text(&ctx, &mut p, tip, PARENT, 2, true), "ansi");
        assert_eq!(p.codes()[1], TTN_GETDISPINFOA);
        p.seen.clear();
        assert_eq!(get_text(&ctx, &mut p, tip, PARENT, 2, true), "ansi");
        assert!(p.seen.is_empty(), "kept with TTF_DI_SETITEM");
    }

    /// #729: Windows' delays (TTM_SETDELAYTIME, Wine's): the initial delay
    /// the double-click time, reshow a fifth, autopop ten times; all from
    /// one with TTDT_AUTOMATIC, a negative time the default again;
    /// TTDT_AUTOMATIC reads the initial. TTM_SETMAXTIPWIDTH gives the old.
    #[test]
    fn delays_and_the_maximum_width_are_windows() {
        let (ctx, mut p) = program(4, false);
        let tip = create_tip(&ctx, &mut p, 0);
        let delays = |ctx: &ApiContext, p: &mut Program| [TTDT_INITIAL, TTDT_RESHOW, TTDT_AUTOPOP, TTDT_AUTOMATIC].map(|d| send(ctx, p, tip, TTM_GETDELAYTIME, d, 0));
        assert_eq!(delays(&ctx, &mut p), [500, 100, 5000, 500]);
        send(&ctx, &mut p, tip, TTM_SETDELAYTIME, TTDT_AUTOMATIC, 1000);
        assert_eq!(delays(&ctx, &mut p), [1000, 200, 10000, 1000]);
        send(&ctx, &mut p, tip, TTM_SETDELAYTIME, TTDT_INITIAL, 0xFFFF);
        assert_eq!(delays(&ctx, &mut p)[0], 500, "-1: the default");
        send(&ctx, &mut p, tip, TTM_SETDELAYTIME, TTDT_AUTOPOP, 30);
        assert_eq!(delays(&ctx, &mut p)[2], 30);
        assert_eq!(send(&ctx, &mut p, tip, TTM_SETMAXTIPWIDTH, 0, 150) as i32, -1);
        assert_eq!(send(&ctx, &mut p, tip, TTM_GETMAXTIPWIDTH, 0, 0), 150);
    }

    /// The pointer moved to the parent's client (x, y): the cursor there,
    /// and the move relayed (TTM_RELAYEVENT's MSG).
    fn hover(ctx: &ApiContext, p: &mut Program, tip: u32, x: i32, y: i32) {
        ctx.shared.borrow_mut().gui.cursor = (100 + x, 100 + y);
        let msg = 0x2_3000;
        crate::win32::x64::write_struct(p, &crate::win32::x64::MSG, msg, &[PARENT, WM_MOUSEMOVE, 0, (x as u32 & 0xFFFF) | ((y as u32) << 16)]);
        send(ctx, p, tip, TTM_RELAYEVENT, 0, msg);
    }

    fn visible(ctx: &ApiContext, hwnd: u32) -> bool {
        ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.visible)
    }

    /// #885, as Windows (LABELS and LABELS6 guests, run 50394543470,
    /// DejaVu Sans 16, a line of 19): a tip measures and draws its text in
    /// the font WM_SETFONT gave it, as TextOut in comctl32 version 5 and
    /// as DrawText, kerned, in version 6. A version 5 tip's window is its
    /// text (GetTextExtentPoint32W's: 136 and 150) and 6 wide, a line
    /// and 4 high: 142 and 156 by 23; a version 6 one's its text
    /// (DT_CALCRECT's: 128 and 150) and 13 wide, a line and 5 high: 141
    /// and 163 by 24. TTM_ADJUSTRECT's rectangles are Windows' too.
    #[test]
    fn a_tip_is_as_big_as_windows_makes_it_in_the_font_wm_setfont_gives() {
        let (ctx, mut p) = program(8, true);
        let tip = create_tip(&ctx, &mut p, TTS_NOPREFIX);
        let lf = crate::win32::gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: b"DejaVu Sans".to_vec() };
        let dejavu = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
        if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        }
        assert!(matches!(tip_font(&ctx, tip), LabelFont::Face(_)), "the GUI face without a font");
        send(&ctx, &mut p, tip, 0x0030, dejavu, 1);
        assert_eq!(send(&ctx, &mut p, tip, 0x0031, 0, 0), dejavu, "WM_GETFONT");
        // (text, GetTextExtentPoint32W's width, DT_CALCRECT's.)
        for (text, extent, drawn) in [("AVATAR To office", 136, 128), ("nnnnn mm nnnnnn", 150, 150)] {
            let units: Vec<u16> = text.encode_utf16().collect();
            with_tip(&ctx, tip, |t| t.text = units.clone());
            // The window is its client area and a border of 1.
            for (themed, size) in [(false, (extent + 6, 19 + 4)), (true, (drawn + 13, 19 + 5))] {
                ctx.shared.borrow_mut().uxtheme.themed = themed;
                let font = tip_font(&ctx, tip);
                assert!(matches!(font, LabelFont::TrueType { handle, lines, .. } if handle == dejavu && lines == themed), "version 6: {themed}");
                let (lines, width, height) = layout_text(&ctx, tip, &units);
                assert_eq!((lines, width, height), (vec![units.clone()], if themed { drawn } else { extent }, 19), "{text}, version 6: {themed}");
                let (w, h) = tip_size(&ctx, tip);
                assert_eq!((w + 2, h + 2), size, "{text}, version 6: {themed}");
            }
        }
        // TTM_ADJUSTRECT: a text rectangle's window rectangle, and back.
        for (themed, window) in [(false, Rect::new(97, 98, 202, 121)), (true, Rect::new(94, 98, 205, 121))] {
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let _ = crate::win32::gdi::write_rect(&mut p, BUF, Rect::new(100, 100, 200, 120));
            assert_eq!(send(&ctx, &mut p, tip, TTM_ADJUSTRECT, 1, BUF), 1);
            assert_eq!(crate::win32::gdi::read_rect(&mut p, BUF), Some(window), "version 6: {themed}");
            send(&ctx, &mut p, tip, TTM_ADJUSTRECT, 0, BUF);
            assert_eq!(crate::win32::gdi::read_rect(&mut p, BUF), Some(Rect::new(100, 100, 200, 120)));
        }
        // A tracked tip that is up takes a new text's size, and
        // TTM_GETBUBBLESIZE is its window's (a pixel more in version 6).
        for (themed, kerned, plain, bubble) in [(false, (142, 23), (156, 23), (156, 23)), (true, (141, 24), (163, 24), (164, 25))] {
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let size = |ctx: &ApiContext| ctx.shared.borrow().gui.window(tip).map(|w| (w.width, w.height)).unwrap();
            let t = text_at(&mut p, TEXT, "AVATAR To office", true);
            info(&mut p, 0, TTF_TRACK | TTF_ABSOLUTE, PARENT, 9, Rect::new(0, 0, 100, 100), t, 0);
            send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI);
            send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, 10 | (10 << 16));
            send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 1, TI);
            assert_eq!(size(&ctx), kerned, "version 6: {themed}");
            let t = text_at(&mut p, TEXT, "nnnnn mm nnnnnn", true);
            info(&mut p, 0, 0, PARENT, 9, Rect::default(), t, 0);
            send(&ctx, &mut p, tip, TTM_UPDATETIPTEXTW, 0, TI);
            assert_eq!(size(&ctx), plain, "version 6: {themed}");
            assert_eq!(send(&ctx, &mut p, tip, TTM_GETBUBBLESIZE, 0, TI), bubble.0 | bubble.1 << 16, "version 6: {themed}");
            send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 0, TI);
            send(&ctx, &mut p, tip, TTM_DELTOOLW, 0, TI);
        }
    }

    /// #729: resting on a tool shows its tip after the initial delay:
    /// TTN_SHOW to the tool's window, then topmost and visible 20 pixels
    /// below the pointer, sized for its text, not activated; a move on the
    /// tool keeps it, off every tool hides it (TTN_POP); a click and the
    /// autopop delay hide it too.
    #[test]
    fn resting_on_a_tool_shows_its_tip_and_leaving_hides_it() {
        let (ctx, mut p) = program(4, false);
        let tip = create_tip(&ctx, &mut p, 0);
        assert!(!visible(&ctx, tip), "hidden as made");
        let t = text_at(&mut p, TEXT, "Open a file", false);
        info(&mut p, 0, 0, PARENT, 5, TOOL, t, 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
        hover(&ctx, &mut p, tip, 20, 20);
        assert!(has_timer(&ctx, tip, TIMER_SHOW), "the initial delay");
        assert!(!visible(&ctx, tip));
        send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
        assert!(visible(&ctx, tip), "shown after it");
        assert_eq!(p.seen, vec![(PARENT, TTN_SHOW, 5)]);
        let (x, y, width, height, ex, active) = {
            let shared = ctx.shared.borrow();
            let w = shared.gui.window(tip).unwrap();
            (w.x, w.y, w.width, w.height, w.ex_style, shared.gui.active_hwnd)
        };
        assert_eq!((x, y), (120, 120 + 18), "its window at the pointer's x and 18 below it (#1009: below the arrow)");
        let (face, _) = faces();
        assert_eq!((width, height), (face.text_width(b"Open a file") + 2 * NORMAL_TEXT_MARGIN + 2, face.height + 2 + 2), "its text and 6 by a line and 4, as Windows (#885)");
        assert!(ex & crate::win32::user::WS_EX_TOPMOST != 0 && ex & WS_EX_TOOLWINDOW != 0);
        assert_eq!(active, PARENT, "not activated");
        assert_eq!(send(&ctx, &mut p, tip, TTM_GETCURRENTTOOLA, 0, 0), 1);
        let mut buffer = [0u8; 32];
        let _ = p.write_bytes(BUF, &buffer);
        assert_eq!(send(&ctx, &mut p, tip, 0x000D, 32, BUF), 11, "WM_GETTEXT: the text shown");
        buffer.copy_from_slice(&p.read_bytes(BUF, 32).unwrap());
        assert_eq!(&buffer[..11], b"Open a file");
        // A move on it: autopop starts again; off it: hidden.
        hover(&ctx, &mut p, tip, 25, 20);
        assert!(visible(&ctx, tip) && has_timer(&ctx, tip, TIMER_POP));
        hover(&ctx, &mut p, tip, 200, 200);
        assert!(!visible(&ctx, tip), "hidden off the tool");
        assert_eq!(p.codes(), vec![TTN_SHOW, TTN_POP]);
        assert_eq!(send(&ctx, &mut p, tip, TTM_GETCURRENTTOOLA, 0, 0), 0);
        // Again; a click hides it.
        hover(&ctx, &mut p, tip, 20, 20);
        send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
        assert!(visible(&ctx, tip));
        let msg = 0x2_3000;
        crate::win32::x64::write_struct(&mut p, &crate::win32::x64::MSG, msg, &[PARENT, 0x0201, 1, 20 | (20 << 16)]);
        send(&ctx, &mut p, tip, TTM_RELAYEVENT, 0, msg);
        assert!(!visible(&ctx, tip), "a click hides it");
        // Again; autopop hides it.
        hover(&ctx, &mut p, tip, 200, 200);
        hover(&ctx, &mut p, tip, 20, 20);
        send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
        assert!(visible(&ctx, tip));
        send(&ctx, &mut p, tip, 0x0113, TIMER_POP as u32, 0);
        assert!(!visible(&ctx, tip), "autopop");
        // The pointer gone before the delay ended: nothing shown.
        hover(&ctx, &mut p, tip, 200, 200);
        hover(&ctx, &mut p, tip, 20, 20);
        ctx.shared.borrow_mut().gui.cursor = (900, 700);
        send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
        assert!(!visible(&ctx, tip));
        // What showed is kept, once a row, the tooltip gone too.
        user::destroy_window(&ctx, &mut p, tip);
        let shown = ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().tips_shown.clone();
        assert_eq!(shown, vec!["Open a file".encode_utf16().collect::<Vec<u16>>()]);
    }

    /// #729: a tooltip without TTS_ALWAYSTIP shows only for a tool in the
    /// active window; TTM_ACTIVATE(FALSE) shows none; a tool without text
    /// shows nothing.
    #[test]
    fn only_an_active_windows_tools_show_unless_always() {
        for (style, active, activated, text, shows) in [
            (0, 0, true, "tip", false),
            (TTS_ALWAYSTIP, 0, true, "tip", true),
            (0, PARENT, false, "tip", false),
            (0, PARENT, true, "", false),
        ] {
            let (ctx, mut p) = program(4, false);
            let tip = create_tip(&ctx, &mut p, style);
            ctx.shared.borrow_mut().gui.active_hwnd = active;
            let t = text_at(&mut p, TEXT, text, false);
            info(&mut p, 0, 0, PARENT, 5, TOOL, t, 0);
            send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
            send(&ctx, &mut p, tip, TTM_ACTIVATE, u32::from(activated), 0);
            hover(&ctx, &mut p, tip, 20, 20);
            assert_eq!(has_timer(&ctx, tip, TIMER_SHOW), activated, "the initial delay only while active");
            if activated {
                send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
            }
            assert_eq!(visible(&ctx, tip), shows, "{style:#x} {active:#x} {activated} {text:?}");
        }
    }

    /// #729: TTF_SUBCLASS: the tool's window's own mouse messages reach
    /// the tooltip (a subclass of it), and the subclass goes with the tool.
    #[test]
    fn a_subclassing_tool_sees_its_windows_mouse() {
        let (ctx, mut p) = program(4, false);
        let tip = create_tip(&ctx, &mut p, 0);
        let t = text_at(&mut p, TEXT, "whole window", false);
        info(&mut p, 0, TTF_SUBCLASS | TTF_IDISHWND, PARENT, u64::from(PARENT), Rect::default(), t, 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
        assert_eq!(ctx.shared.borrow().gui.window(PARENT).unwrap().wndproc, 0x7000_0408, "subclassed");
        ctx.shared.borrow_mut().gui.cursor = (150, 150);
        user::send(&ctx, &mut p, PARENT, WM_MOUSEMOVE, 0, 50 | (50 << 16));
        assert!(has_timer(&ctx, tip, TIMER_SHOW), "the move reached it");
        send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
        assert!(visible(&ctx, tip));
        info(&mut p, 0, 0, PARENT, u64::from(PARENT), Rect::default(), 0, 0);
        send(&ctx, &mut p, tip, TTM_DELTOOLA, 0, TI);
        assert!(!visible(&ctx, tip), "hidden as its tool goes");
        assert_eq!(ctx.shared.borrow().gui.window(PARENT).unwrap().wndproc, PARENT_PROC, "the subclass gone");
    }

    /// #729: a tracking tip (Wine's test_track): TTF_TRACK | TTF_ABSOLUTE
    /// shows at TTM_TRACKPOSITION's point, follows it, and goes with
    /// TTM_TRACKACTIVATE(FALSE); without TTF_ABSOLUTE it is moved off its
    /// tool.
    #[test]
    fn a_tracking_tip_goes_where_it_is_put() {
        for absolute in [true, false] {
            let (ctx, mut p) = program(4, false);
            let tip = create_tip(&ctx, &mut p, 0);
            let t = text_at(&mut p, TEXT, "tracked", false);
            let flags = TTF_TRACK | if absolute { TTF_ABSOLUTE } else { 0 };
            info(&mut p, 0, flags, PARENT, 9, Rect::new(-100, -100, 100, 100), t, 0);
            send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
            send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, 10 | (10 << 16));
            info(&mut p, 0, 0, PARENT, 9, Rect::default(), 0, 0);
            send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 1, TI);
            assert!(visible(&ctx, tip));
            let (x, y) = ctx.shared.borrow().gui.window(tip).map(|w| (w.x, w.y)).unwrap();
            if absolute {
                assert_eq!((x, y), (10, 10), "its window at the point");
                send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, 300 | (200 << 16));
                assert_eq!(ctx.shared.borrow().gui.window(tip).map(|w| (w.x, w.y)), Some((300, 200)));
            } else {
                assert!((x - 10).abs() > 2, "moved off its tool: {x}");
            }
            send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 0, TI);
            assert!(!visible(&ctx, tip));
            assert_eq!(p.codes(), vec![TTN_SHOW, TTN_SHOW, TTN_POP][if absolute { 0.. } else { 1.. }].to_vec());
        }
    }

    /// #918, #971: a tracking tip's window is where TTM_TRACKPOSITION
    /// says, with and without TTF_ABSOLUTE (off its tool); with
    /// TTF_CENTERTIP half its window's size up and left of there; a
    /// balloon's (TTS_BALLOON, whose window is its client area) at the
    /// point with TTF_ABSOLUTE, 16 left of it without, half its width
    /// left with TTF_CENTERTIP and not raised. Every tip tabs917 made on
    /// Windows (Server 2022 and 2025, comctl32 version 5, run
    /// 50482346371; the MIRROR guest's run 50472016596), before and
    /// after it is moved by 37,11: "TTS_BALLOON, TTF_TRACK, off the
    /// window, TTM_TRACKPOSITION 600,450: window 584,450..635,496".
    #[test]
    fn a_tracking_tips_window_is_at_the_point_it_is_put() {
        const ORACLE: &str = include_str!("testdata/tabs917-windows.txt");
        let mut lines = ORACLE.lines().skip_while(|l| !l.starts_with("  tracking tooltips \"A tip\"")).skip(1);
        // "window 300,250..331,269": its left, top, width and height.
        let window = |text: &str| -> (i32, i32, i32, i32) {
            let at = text.split_once("window ").unwrap().1;
            let n: Vec<i32> = at.split([',', '.', ' ']).filter(|n| !n.is_empty()).take(4).map(|n| n.parse().unwrap()).collect();
            (n[0], n[1], n[2] - n[0], n[3] - n[1])
        };
        // Where Windows' window is from the point, as a share of its own
        // size or as a number of pixels; ours from the same point by the
        // same share of its size (its text is in another font here).
        let from = |windows: i32, size: i32, ours: i32| if windows == -(size / 2) { -(ours / 2) } else { windows };
        let mut tips = 0;
        while let Some(line) = lines.next().filter(|l| l.starts_with("    TT")) {
            let then = lines.next().unwrap();
            let (name, rest) = line.trim_start().split_once(", TTM_TRACKPOSITION ").unwrap();
            let (x, y) = rest.split_once(':').unwrap().0.split_once(',').unwrap();
            let (x, y): (u32, u32) = (x.parse().unwrap(), y.parse().unwrap());
            let style = if name.contains("TTS_BALLOON") { TTS_BALLOON } else { 0 };
            let flags = [("TTF_TRACK", TTF_TRACK), ("TTF_ABSOLUTE", TTF_ABSOLUTE), ("TTF_CENTERTIP", TTF_CENTERTIP)].iter().filter(|(n, _)| name.contains(n)).fold(0, |all, (_, bit)| all | bit);
            let (ctx, mut p) = program(4, false);
            let tip = create_tip(&ctx, &mut p, style);
            let t = text_at(&mut p, TEXT, "A tip", false);
            info(&mut p, 0, flags, PARENT, 1, Rect::default(), t, 0);
            send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
            send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, x | (y << 16));
            info(&mut p, 0, 0, PARENT, 1, Rect::default(), 0, 0);
            send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 1, TI);
            let place = |ctx: &ApiContext| ctx.shared.borrow().gui.window(tip).map(|w| (w.x, w.y, w.width, w.height)).unwrap();
            for (at, windows, what) in [((x as i32, y as i32), window(line), ""), ((x as i32 + 37, y as i32 + 11), window(then), ", moved")] {
                if !what.is_empty() {
                    send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, at.0 as u32 | ((at.1 as u32) << 16));
                }
                let (ox, oy, ow, oh) = place(&ctx);
                let (wx, wy, ww, wh) = windows;
                assert_eq!((ox - at.0, oy - at.1), (from(wx - at.0, ww, ow), from(wy - at.1, wh, oh)), "{name}{what}: ours {ox},{oy} {ow} x {oh}, Windows' {wx},{wy} {ww} x {wh}");
            }
            tips += 1;
        }
        assert_eq!(tips, 9);
    }

    /// #971: a balloon's window is 26 wider than its line and 18 higher
    /// and its stem (13), TTM_SETMARGIN's margins wider; TTM_ADJUSTRECT puts 12, 9, 11 and 8 round a
    /// text rectangle and the margins TTM_SETMARGIN set; put with
    /// TTF_ABSOLUTE it stays where it is put, past the screen's bottom
    /// too. Windows (tabs968, run 50496630221, comctl32 version 5): the
    /// one-line balloons, "the text 25 x 15 ..., window
    /// 300,250..351,296"; "then TTM_TRACKPOSITION 300,740: window
    /// 300,740..351,786".
    #[test]
    fn a_balloons_size_and_place_are_windows() {
        const ORACLE: &str = include_str!("testdata/tabs968-windows.txt");
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
        let lines: Vec<&str> = ORACLE.lines().skip_while(|l| !l.starts_with("  balloon tooltips")).collect();
        let mut checked = 0;
        for (at, line) in lines.iter().enumerate() {
            // (One line of text, no title: the probe's "Two\nlines" are
            // printed broken.)
            if !line.starts_with("    \"") || !line.contains("window") || line.contains("title") {
                continue;
            }
            let then = lines[at + 1];
            let text = line.trim_start().strip_prefix('"').unwrap().split('"').next().unwrap();
            let (_, rest) = line.split_once("margin ").unwrap();
            // margin, the text's width and height, its lines and their
            // height, the window, the client area, TTM_ADJUSTRECT's
            // rectangle and its answer.
            let n = numbers(rest);
            let (margin, (tw, th), window, adjusted) = (n[0], (n[1], n[2]), (n[5], n[6], n[7], n[8]), (n[15], n[16], n[17], n[18]));
            if n[3] != 1 {
                continue;
            }
            // (With TTM_SETMARGIN 5 Windows' balloon is 10 wider and 14
            // higher, "window 300,250..361,310": the margins make its
            // room higher, #981.)
            let margins = Rect::new(margin, margin, margin, margin);
            assert_eq!((window.2 - window.0, window.3 - window.1), balloon_size(false, (tw, th), th, None, 0, margins), "{text}: Windows' size");
            let (ctx, mut p) = program(4, false);
            let tip = create_tip(&ctx, &mut p, TTS_BALLOON);
            let t = text_at(&mut p, TEXT, text, false);
            info(&mut p, 0, TTF_TRACK | TTF_ABSOLUTE, PARENT, 1, Rect::default(), t, 0);
            send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
            if margin != 0 {
                let _ = crate::win32::gdi::write_rect(&mut p, 0x3_0000, Rect::new(margin, margin, margin, margin));
                send(&ctx, &mut p, tip, TTM_SETMARGIN, 0, 0x3_0000);
            }
            send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, 300 | (250 << 16));
            info(&mut p, 0, 0, PARENT, 1, Rect::default(), 0, 0);
            send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 1, TI);
            let (_, ours_w, ours_h) = layout_text(&ctx, tip, &text.encode_utf16().collect::<Vec<u16>>());
            let place = |ctx: &ApiContext| ctx.shared.borrow().gui.window(tip).map(|w| (w.x, w.y, w.width, w.height)).unwrap();
            let (x, y, w, h) = place(&ctx);
            assert_eq!((x, y, w), (window.0, window.1, ours_w + 26 + 2 * margin), "{text}");
            assert_eq!(h, balloon_size(false, (ours_w, ours_h), tip_font(&ctx, tip).height(), None, 0, margins).1, "{text}: {h} high");
            let _ = crate::win32::gdi::write_rect(&mut p, 0x3_0000, Rect::new(100, 100, 200, 120));
            send(&ctx, &mut p, tip, TTM_ADJUSTRECT, 1, 0x3_0000);
            let r = crate::win32::gdi::read_rect(&mut p, 0x3_0000).unwrap();
            assert_eq!((r.left, r.top, r.right, r.bottom), adjusted, "{text}: TTM_ADJUSTRECT");
            let low = numbers(then.split_once("window ").unwrap().1);
            send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, 300 | (740 << 16));
            assert_eq!((place(&ctx).0, place(&ctx).1), (low[0], low[1]), "{text}: at the screen's bottom");
            checked += 1;
        }
        assert_eq!(checked, 5);
    }

    /// #981: a balloon's size by its text, its font, its title (and the
    /// title's icon) and TTM_SETMARGIN, in comctl32 version 5 and 6: every
    /// balloon tabs980 measured on Windows (Server 2025, run 50505513634),
    /// from the text's DT_CALCRECT and the title's width there.
    #[test]
    fn a_balloons_size_follows_its_lines_title_and_margins_as_on_windows() {
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
        for (oracle, themed) in [(include_str!("testdata/tabs980-windows.txt"), false), (include_str!("testdata/tabs980v6-windows.txt"), true)] {
            // Version 6's titles' widths in the theme's title font.
            let theme_widths: Vec<(String, i32)> = oracle
                .lines()
                .find(|l| l.trim_start().starts_with("its metrics:"))
                .map(|l| l.split(" \"").skip(1).map(|t| (t.split('"').next().unwrap().to_string(), numbers(t.split_once("\" ").unwrap().1)[0])).collect())
                .unwrap_or_default();
            let mut checked = 0;
            for line in oracle.lines().skip_while(|l| !l.starts_with("  balloons")).skip(1).take_while(|l| l.starts_with("    ")) {
                // "A tip, title Title, TTI_INFO: font 15 high (leading 3 0), DT_CALCRECT 25 x 15, title bold 25 x 15 (font 15 high), icon 1, margin 0 0 0 0; window 75 x 76 at ..."
                let (note, rest) = line.trim_start().split_once(": font ").unwrap();
                // (Version 6 cuts this text at 100 into lines 96 wide at
                // most where DrawText's are 99: its own lines, #1003,
                // `a_version_6_tip_cuts_its_lines_as_on_windows`.)
                if themed && note == "wrapped at 100" {
                    continue;
                }
                let font = numbers(rest)[0];
                let text = numbers(rest.split_once("DT_CALCRECT ").unwrap().1);
                let title = note.split_once("title ").map(|(_, t)| t.split(", ").next().unwrap().to_string());
                let title_width = title.as_ref().map(|t| {
                    if themed {
                        theme_widths.iter().find(|(name, _)| name == t).unwrap_or_else(|| panic!("{t}'s width")).1
                    } else {
                        numbers(rest.split_once("title bold ").unwrap().1)[0]
                    }
                });
                let icon = rest.split_once("icon ").map_or(0, |(_, i)| numbers(i)[0] as u32);
                let m = numbers(rest.split_once("margin ").unwrap().1);
                let window = numbers(rest.split_once("window ").unwrap().1);
                let ours = balloon_size(themed, (text[0], text[1]), font, title_width, icon, Rect::new(m[0], m[1], m[2], m[3]));
                assert_eq!(ours, (window[0], window[1]), "version {}: {note}", if themed { 6 } else { 5 });
                checked += 1;
            }
            assert_eq!(checked, if themed { 67 } else { 68 }, "version 6 {themed}");
        }
        // tabs968's nine balloons too (lines of 15, "Two\nlines", three,
        // titles, a margin of 5).
        for (oracle, themed) in [(include_str!("testdata/tabs968-windows.txt"), false), (include_str!("testdata/tabs968v6-windows.txt"), true)] {
            let mut checked = 0;
            for line in oracle.lines().skip_while(|l| !l.starts_with("  balloon tooltips")).filter(|l| l.contains("lines of 15), window")) {
                let n = numbers(line.split_once("the text ").unwrap().1);
                let (text, window) = ((n[0], n[1]), (n[6] - n[4], n[7] - n[5]));
                let margin = numbers(line.split_once("margin ").unwrap().1)[0];
                // ("Title" is 25 wide in bold; the longer one 107; in
                // the theme's title font 29 and 132.)
                let title = if line.contains("A much longer title") { Some(if themed { 132 } else { 107 }) } else if line.contains("\"Title\"") { Some(if themed { 29 } else { 25 }) } else { None };
                assert_eq!(balloon_size(themed, text, 15, title, 0, Rect::new(margin, margin, margin, margin)), window, "{line}");
                checked += 1;
            }
            assert_eq!(checked, 9);
        }
    }

    /// #981: a version 6 balloon keeps no margins (TTM_SETMARGIN changes
    /// neither its size nor TTM_ADJUSTRECT: "A tip, TTM_SETMARGIN 5 5 5
    /// 5 ... window 50 x 45 ... 88,91..211,128"); a version 5 one does,
    /// and is higher by its lines as `balloon_size` has it.
    #[test]
    fn a_version_6_balloon_has_no_margins() {
        for themed in [false, true] {
            let (ctx, mut p) = program(4, false);
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let tip = create_tip(&ctx, &mut p, TTS_BALLOON);
            with_tip(&ctx, tip, |t| t.text = "ab\nab\nab".encode_utf16().collect());
            let (_, w, h) = layout_text(&ctx, tip, &"ab\nab\nab".encode_utf16().collect::<Vec<u16>>());
            let font = tip_font(&ctx, tip).height();
            assert_eq!(h, 3 * font);
            let plain = tip_size(&ctx, tip);
            assert_eq!(plain, balloon_size(themed, (w, h), font, None, 0, Rect::default()));
            let _ = crate::win32::gdi::write_rect(&mut p, 0x3_0000, Rect::new(5, 5, 5, 5));
            send(&ctx, &mut p, tip, TTM_SETMARGIN, 0, 0x3_0000);
            let (dw, dh) = (tip_size(&ctx, tip).0 - plain.0, tip_size(&ctx, tip).1 - plain.1);
            let _ = crate::win32::gdi::write_rect(&mut p, 0x3_0000, Rect::new(100, 100, 200, 120));
            send(&ctx, &mut p, tip, TTM_ADJUSTRECT, 1, 0x3_0000);
            let r = crate::win32::gdi::read_rect(&mut p, 0x3_0000).unwrap();
            if themed {
                assert_eq!(((dw, dh), (r.left, r.top, r.right, r.bottom)), ((0, 0), (88, 91, 211, 128)));
            } else {
                assert_eq!(dw, 10);
                assert_eq!(dh, balloon_size(false, (w, h), font, None, 0, Rect::new(5, 5, 5, 5)).1 - plain.1);
                assert_eq!((r.left, r.top, r.right, r.bottom), (83, 86, 216, 133));
            }
        }
    }

    /// #1003: version 6 cuts a tip's lines itself, as `tips1003.c` saw
    /// comctl32 6 do on Windows (Server 2025, run 50510467198): for two
    /// texts, balloon and standard tips, fourteen maximum widths, the
    /// strings it measured one by one (every DrawTextW at 0,y: the rest,
    /// a word or character shorter each time), sized for; measured again
    /// as it paints, cut at the widest line and 2, and the lines it drew;
    /// the window as wide and high as the first lines and the margins.
    #[test]
    fn a_version_6_tip_cuts_its_lines_as_on_windows() {
        let oracle = include_str!("testdata/tips1003v6-windows.txt");
        let quoted = |l: &str| l.split_once(" \"").unwrap().1.trim_end_matches('"').to_string();
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
        let mut checked = 0;
        let mut lines = oracle.lines().skip_while(|l| !l.starts_with("lines")).take_while(|l| !l.starts_with("tree"));
        while let Some(line) = lines.next() {
            let Some((kind, max)) = line.trim_start().strip_suffix(':').and_then(|l| l.split_once(", TTM_SETMAXTIPWIDTH ")) else { continue };
            let max: i32 = max.parse().unwrap();
            // The calls up to the window's size.
            let mut measured: Vec<(String, i32)> = Vec::new();
            let mut painted: Vec<(String, i32)> = Vec::new();
            let mut drawn: Vec<String> = Vec::new();
            let mut window = (0, 0);
            for l in lines.by_ref() {
                let l = l.trim_start();
                if let Some(w) = l.strip_prefix("window ") {
                    let n = numbers(w);
                    window = (n[0], n[1]);
                    break;
                }
                let Some(call) = l.strip_prefix("DrawTextW flags ") else { continue };
                let rect = numbers(call.split_once(" rect ").unwrap().1);
                if call.starts_with("0xa70") {
                    drawn.push(quoted(l));
                } else if rect[0] == 0 {
                    measured.push((quoted(l), rect[6] - rect[4]));
                } else {
                    painted.push((quoted(l), rect[6] - rect[4]));
                }
            }
            // (The first string measured is the whole text.)
            let text = measured[0].0.clone();
            let widths: std::collections::HashMap<String, i32> = measured.iter().chain(&painted).cloned().collect();
            let cut = |max: i32| {
                let mut asked = Vec::new();
                let mut width_of = |u: &[u16]| {
                    let t = String::from_utf16_lossy(u);
                    asked.push(t.clone());
                    *widths.get(&t).unwrap_or_else(|| panic!("{kind} at {max}: {t:?} was not measured on Windows"))
                };
                let lines: Vec<String> = tip_lines(&text.encode_utf16().collect::<Vec<_>>(), &mut width_of, Some(max), true, true).iter().map(|l| String::from_utf16_lossy(l)).collect();
                (lines, asked)
            };
            let names = |calls: &[(String, i32)]| calls.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>();
            let (ours, asked) = cut(max);
            assert_eq!(asked, names(&measured), "{kind} at {max}: what is measured");
            let widest = ours.iter().map(|l| widths[l]).max().unwrap();
            // Drawn: cut again at the widest and 2.
            let (again, asked) = cut(widest + 2);
            assert_eq!(asked, names(&painted), "{kind} at {max}: what is measured as it is drawn");
            assert_eq!(again, drawn, "{kind} at {max}: the lines drawn");
            let height = ours.len() as i32 * 15;
            let size = if kind == "balloon" { balloon_size(true, (widest, height), 15, None, 0, Rect::default()) } else { (widest + 13, height + 5) };
            assert_eq!(size, window, "{kind} at {max}: the window");
            checked += 1;
        }
        assert_eq!(checked, 56);
        // A word wider alone is cut between its characters; a line feed
        // still ends a line.
        let mut ten = |u: &[u16]| u.len() as i32 * 10;
        let cut = |t: &str, max: i32, width: &mut dyn FnMut(&[u16]) -> i32| -> Vec<String> { tip_lines(&t.encode_utf16().collect::<Vec<_>>(), width, Some(max), true, true).iter().map(|l| String::from_utf16_lossy(l)).collect() };
        assert_eq!(cut("unbreakable a", 50, &mut ten), ["unbre", "akabl", "e a"]);
        assert_eq!(cut("one\ntwo three", 50, &mut ten), ["one", "two", "three"]);
        assert_eq!(cut("", 50, &mut ten), [""]);
    }

    /// #1009: a tip shown for the pointer starts where the cursor ends
    /// below its hot spot, as `tips1003.c` saw comctl32 5 and 6 put it
    /// on Windows (Server 2025, run 50510467198): every system cursor's
    /// line replayed through the shape OTW shows for it, a program's own
    /// cursors by their pictures; a balloon above the pointer, 16 left.
    #[test]
    fn a_tip_shows_below_the_pointers_cursor_as_on_windows() {
        use crate::win32::cursor::{PointerImage, Shape};
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit() && c != '-' && c != '+').filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
        let mut checked = 0;
        for oracle in [include_str!("testdata/tips1003-windows.txt"), include_str!("testdata/tips1003v6-windows.txt")] {
            let standard = oracle.lines().skip_while(|l| !l.starts_with("  standard tip")).skip(1).take_while(|l| l.starts_with("    "));
            for line in standard {
                let line = line.trim_start();
                let offset = numbers(line.rsplit_once("; tip ").map_or("", |(_, t)| t.split_once(", ").unwrap().1));
                if let Some(id) = line.strip_prefix("IDC_") {
                    let name = id.split([' ', '(']).next().unwrap();
                    let shape = match name {
                        "ARROW" => Shape::Arrow,
                        "IBEAM" => Shape::IBeam,
                        "HAND" => Shape::Hand,
                        "CROSS" => Shape::Cross,
                        "WAIT" => Shape::Wait,
                        "APPSTARTING" => Shape::AppStarting,
                        "NO" => Shape::No,
                        "SIZEALL" => Shape::SizeAll,
                        "SIZENS" => Shape::SizeNs,
                        "SIZEWE" => Shape::SizeWe,
                        "SIZENWSE" => Shape::SizeNwse,
                        "SIZENESW" => Shape::SizeNesw,
                        "UPARROW" => Shape::UpArrow,
                        "HELP" => Shape::Help,
                        other => panic!("IDC_{other}"),
                    };
                    assert_eq!((0, pointer_drop(&shape.into())), (offset[0], offset[1]), "{line}");
                    checked += 1;
                } else if let Some(made) = line.strip_prefix("made ") {
                    // "made 32 x 32, hot spot 0,5, AND rows 0..9, XOR rows 0..-1 (...)": what
                    // shows is the AND rows' and the XOR rows' together.
                    let n = numbers(made.split(" (").next().unwrap());
                    let (w, h, hot, and, xor) = (n[0], n[1], n[3], (n[4], n[5]), (n[6], n[7]));
                    // (16 x 16 ones are one lower, 64 x 64 ones stop at 31
                    // and those reaching no lower than the hot spot hide or
                    // are put 0 or 1 below: not followed.)
                    let lowest = and.1.max(xor.1);
                    if w == 16 || w == 64 || lowest <= hot {
                        continue;
                    }
                    let mut pixels = vec![0u32; (w * h) as usize];
                    for y in (and.0..=and.1).chain(xor.0..=xor.1) {
                        pixels[(y * w) as usize] = 0xFF00_0000;
                    }
                    let image = std::sync::Arc::new(PointerImage { width: w, height: h, hot: (n[2], hot), pixels });
                    let pointer = crate::win32::cursor::Pointer { shape: Shape::Arrow, image: Some(image), drag: None };
                    assert_eq!((0, pointer_drop(&pointer)), (offset[0], offset[1]), "{line}");
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 2 * (16 + 11));
        // A balloon: above the pointer, 16 to its left (51 x 46 there).
        let line = include_str!("testdata/tips1003-windows.txt").lines().skip_while(|l| !l.starts_with("  balloon tip")).nth(1).unwrap();
        assert!(line.ends_with("tip 284,204..335,250, -16,-46 from the pointer"), "{line}");
        let tool = Tool { flags: TTF_IDISHWND | TTF_SUBCLASS, ..Tool::default() };
        let work = Rect::new(0, 0, 1024, 738);
        assert_eq!(placement(&tool, Rect::new(150, 150, 450, 350), (51, 46), None, (300, 250), 18, true, work, 768).0, Rect::sized(284, 204, 51, 46));
        // On the program's window: the arrow, and a hand a program set.
        let (ctx, mut p) = program(4, false);
        let tip = create_tip(&ctx, &mut p, 0);
        let t = text_at(&mut p, TEXT, "Open a file", false);
        info(&mut p, 0, 0, PARENT, 5, TOOL, t, 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLA, 0, TI);
        ctx.shared.borrow().gui.shown.set_cursor_handle(Shape::Hand.handle());
        hover(&ctx, &mut p, tip, 20, 20);
        send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
        let at = ctx.shared.borrow().gui.window(tip).map(|w| (w.x, w.y)).unwrap();
        assert_eq!(at, (120, 120 + 23), "below the hand");
    }

    /// #729: DrawText's lines: at line feeds always, between words where
    /// a maximum width says (a long word whole), '&' prefixes out unless
    /// TTS_NOPREFIX.
    #[test]
    fn a_tip_breaks_into_lines() {
        let mut width = |u: &[u16]| u.len() as i32 * 10;
        let lines = |t: &str, max: Option<i32>, no_prefix: bool, width: &mut dyn FnMut(&[u16]) -> i32| -> Vec<String> {
            tip_lines(&t.encode_utf16().collect::<Vec<_>>(), width, max, no_prefix, false).iter().map(|l| String::from_utf16_lossy(l)).collect()
        };
        assert_eq!(lines("one two three", None, false, &mut width), ["one two three"]);
        assert_eq!(lines("one\r\ntwo", None, false, &mut width), ["one", "two"]);
        assert_eq!(lines("one two three", Some(70), false, &mut width), ["one two", "three"]);
        assert_eq!(lines("unbreakable a", Some(50), false, &mut width), ["unbreakable", "a"]);
        assert_eq!(lines("&Save && go", None, false, &mut width), ["Save & go"]);
        assert_eq!(lines("&Save", None, true, &mut width), ["&Save"]);
    }

    /// #729: TTM_SETMAXTIPWIDTH makes the tip as many lines high as its
    /// text breaks into, no wider than its widest; a balloon (TTS_BALLOON)
    /// has its wider margins and room for its stem.
    #[test]
    fn the_tip_is_sized_for_its_lines() {
        let (ctx, mut p) = program(4, false);
        let tip = create_tip(&ctx, &mut p, 0);
        let (face, _) = faces();
        with_tip(&ctx, tip, |t| t.text = "one two three four".encode_utf16().collect());
        let one = tip_size(&ctx, tip);
        // (The client area: the text, 2 either side, 1 above and below.)
        assert_eq!(one, (face.text_width(b"one two three four") + 4, face.height + 2));
        send(&ctx, &mut p, tip, TTM_SETMAXTIPWIDTH, 0, face.text_width(b"one two three") as u32);
        assert_eq!(tip_size(&ctx, tip), (face.text_width(b"one two three") + 4, 2 * face.height + 2));
        let balloon = create_tip(&ctx, &mut p, TTS_BALLOON);
        assert_eq!(ctx.shared.borrow().gui.window(balloon).unwrap().style & WS_BORDER, 0, "a balloon frames its region itself");
        with_tip(&ctx, balloon, |t| t.text = "one".encode_utf16().collect());
        assert_eq!(tip_size(&ctx, balloon), balloon_size(false, (face.text_width(b"one"), face.height), face.height, None, 0, Rect::default()));
        assert_eq!(tip_size(&ctx, balloon), (face.text_width(b"one") + 26, face.height + 18 + BALLOON_STEMHEIGHT));
    }

    /// #729: where a tip goes: 20 pixels below the pointer, kept left of
    /// the work area's right edge, above its tool when it would go past
    /// the work area's bottom; centred below the tool with TTF_CENTERTIP.
    #[test]
    fn a_tip_stays_on_the_screen() {
        let work = Rect::new(0, 0, 1024, 740);
        let tool = Tool::default();
        let rect = Rect::new(100, 100, 200, 120);
        assert_eq!(placement(&tool, rect, (50, 20), None, (150, 110), 20, false, work, 768).0, Rect::sized(150, 130, 50, 20));
        assert_eq!(placement(&tool, rect, (50, 20), None, (1000, 110), 20, false, work, 768).0.right, 1022);
        let low = Rect::new(100, 720, 200, 740);
        assert_eq!(placement(&tool, low, (50, 20), None, (150, 730), 20, false, work, 768).0, Rect::sized(150, 698, 50, 20), "above its tool");
        let centred = Tool { flags: TTF_CENTERTIP, ..Tool::default() };
        assert_eq!(placement(&centred, rect, (50, 20), None, (0, 0), 20, false, work, 768).0, Rect::sized(125, 122, 50, 20));
    }

    /// #729: a shown tip is painted in COLOR_INFOBK with its text in
    /// COLOR_INFOTEXT, past the code page too (linked fonts); a balloon
    /// is a rounded region with its stem pointing at the pointer.
    #[test]
    fn a_tip_paints_its_text_on_infobk() {
        let (ctx, mut p) = program(4, true);
        let tip = create_tip(&ctx, &mut p, 0);
        let t = text_at(&mut p, TEXT, "Zażółć 漢字", true);
        info(&mut p, 0, 0, PARENT, 5, TOOL, t, 0);
        send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI);
        hover(&ctx, &mut p, tip, 20, 20);
        send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
        paint(&ctx, &mut p, tip);
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(tip).unwrap();
        let surface = &shared.gdi.surfaces[&tip];
        let (back, fore) = (sys_color(24), sys_color(23));
        let pixels: Vec<u32> = (1..window.height - 1).flat_map(|y| (1..window.width - 1).map(move |x| (x, y))).filter_map(|(x, y)| surface.get(x, y)).collect();
        assert!(pixels.iter().filter(|&&c| c == back).count() > pixels.len() / 2, "on COLOR_INFOBK");
        assert!(pixels.iter().filter(|&&c| c == fore).count() > 20, "its text in COLOR_INFOTEXT");
        drop(shared);
        let region = balloon_region(120, 60, true, 30);
        assert!(region.contains(30, 0), "the stem's tip at the top");
        assert!(!region.contains(0, BALLOON_STEMHEIGHT), "a rounded corner");
        assert!(region.contains(60, 40) && !region.contains(100, 2));
        let region = balloon_region(120, 60, false, 30);
        assert!(region.contains(30, 59), "the stem's tip at the bottom");
    }

    /// #1013: a tip tells its tool's window of its measuring and drawing
    /// with NM_CUSTOMDRAW and heeds its answers as `draw1013.c` ("tip")
    /// saw comctl32 5 and 6 do on Windows Server 2025 (run 50516098386;
    /// Server 2022 the same but for the fields left unset), its nineteen
    /// cases replayed: tracking tips (to the parent or to a child window,
    /// TTS_NOPREFIX, TTM_SETMAXTIPWIDTH, a balloon) shown, repainted,
    /// moved and hidden, and tips shown by the pointer, with the answers
    /// CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYITEMDRAW, CDRF_NEWFONT (a font
    /// and red put in the DC), CDRF_SKIPDEFAULT at measuring, drawing or
    /// both. Each notification's window, id, stage, flags and answer, in
    /// order with TTN_SHOW and TTN_POP (a repaint repeated by one side's
    /// window manager and not the other's counted once). The rectangles:
    /// as it measures the text's size in the tip's font; as it draws
    /// from the window's corners (OTW's fonts are not Windows'), a
    /// balloon's top from where its text's room starts (#1041). The
    /// window's size against the
    /// plain case's, and whether red is left in the tip.
    #[test]
    fn a_tip_tells_its_tools_window_of_its_drawing_as_windows() {
        const CHILD: u32 = 0x180;
        // (name, style, tracking, to the child, answers at measuring and
        // drawing, a font put, red put, red without CDRF_NEWFONT,
        // TTM_SETMAXTIPWIDTH, the text.)
        type Case = (&'static str, u32, bool, bool, (u32, u32), bool, bool, bool, i32, &'static str);
        let (t, long) = ("A tip", "A longer tip that breaks into lines");
        let (post, item, newfont, skip) = (CDRF_NOTIFYPOSTPAINT, 0x20, CDRF_NEWFONT, CDRF_SKIPDEFAULT);
        let cases: [Case; 19] = [
            ("tracking, to the parent, answered 0", 0, true, false, (0, 0), false, false, false, -1, t),
            ("tracking, TTS_NOPREFIX, answered 0", TTS_NOPREFIX, true, false, (0, 0), false, false, false, -1, t),
            ("tracking, to the child, answered 0", 0, true, true, (0, 0), false, false, false, -1, t),
            ("tracking, CDRF_NOTIFYPOSTPAINT", 0, true, false, (post, post), false, false, false, -1, t),
            ("tracking, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT", 0, true, false, (item | post, item | post), false, false, false, -1, t),
            ("tracking, CDRF_NEWFONT, nothing put in the DC", 0, true, false, (newfont, newfont), false, false, false, -1, t),
            ("tracking, CDRF_NEWFONT, a 30-pixel Arial and red put in the DC at both", 0, true, false, (newfont, newfont), true, true, false, -1, t),
            ("tracking, CDRF_NEWFONT, the font put at measuring only", 0, true, false, (newfont, 0), true, false, false, -1, t),
            ("tracking, CDRF_NEWFONT, the font and red put at drawing only", 0, true, false, (0, newfont), true, true, false, -1, t),
            ("tracking, red put in the DC without CDRF_NEWFONT", 0, true, false, (post, post), false, false, true, -1, t),
            ("tracking, CDRF_SKIPDEFAULT at both", 0, true, false, (skip, skip), false, false, false, -1, t),
            ("tracking, CDRF_SKIPDEFAULT at measuring only", 0, true, false, (skip, 0), false, false, false, -1, t),
            ("tracking, CDRF_SKIPDEFAULT at drawing only", 0, true, false, (0, skip), false, false, false, -1, t),
            ("tracking, CDRF_SKIPDEFAULT | CDRF_NOTIFYPOSTPAINT at drawing", 0, true, false, (0, skip | post), false, false, false, -1, t),
            ("tracking, TTM_SETMAXTIPWIDTH 60, answered 0", 0, true, false, (0, 0), false, false, false, 60, long),
            ("tracking, balloon, answered CDRF_NOTIFYPOSTPAINT", TTS_BALLOON, true, false, (post, post), false, false, false, -1, t),
            ("the pointer, to the parent, answered 0", 0, false, false, (0, 0), false, false, false, -1, t),
            ("the pointer, to the parent, CDRF_NOTIFYPOSTPAINT", 0, false, false, (post, post), false, false, false, -1, t),
            ("the pointer, to the child, answered 0", 0, false, true, (0, 0), false, false, false, -1, t),
        ];
        let c_hex = |v: u32| if v == 0 { "0".to_string() } else { format!("{v:#x}") };
        // A line as compared: the text's size as "text", the rest from
        // the window's corners (a balloon's top from its text's room).
        let normal = |line: &str, (w, h): (i32, i32), text: (i32, i32), balloon: bool| -> String {
            let line = line.trim();
            if !line.contains("NM_CUSTOMDRAW") {
                return line.to_string();
            }
            let (head, answer) = line.split_once(" -> ").unwrap();
            let head = head.split(" dc font").next().unwrap();
            let words: Vec<&str> = head.split(' ').collect();
            let at = words.iter().position(|&w| w == "rc").unwrap();
            let n = |i: usize| words[at + i].parse::<i32>().unwrap();
            let flags = u32::from_str_radix(words.last().unwrap().trim_start_matches("0x"), 16).unwrap();
            let rect = if flags & DT_CALCRECT != 0 {
                assert_eq!((n(1), n(2), n(3), n(4)), (0, 0, text.0, text.1), "{line}: the text's size");
                "text".to_string()
            } else if balloon {
                // (A balloon's from its sides, its top from where its
                // text's room starts and its bottom from the window's
                // bottom moved down as far, as `balloon_text_rect`
                // places it, #1041: OTW's line is not Windows' 15.)
                format!("{} {} {} {}", n(1), n(2) - (h - text.1), n(3) - w, n(4) - h - (h - text.1))
            } else {
                format!("{} {} {} {}", n(1), n(2), n(3) - w, n(4) - h)
            };
            let answer = u32::from_str_radix(answer.trim_start_matches("0x"), 16).unwrap();
            format!("{} rc {rect} {} uDrawFlags {} -> {}", words[..at].join(" "), words[at + 6..words.len() - 2].join(" "), c_hex(flags), c_hex(answer))
        };
        // Lines in units (a stage and its CDDS_POSTPAINT), a unit
        // repeated at once counted once.
        let units = |lines: Vec<String>| -> Vec<String> {
            let mut out: Vec<String> = Vec::new();
            for line in lines {
                match out.last_mut() {
                    Some(last) if line.contains(" POSTPAINT ") => *last = format!("{last} | {line}"),
                    _ => out.push(line),
                }
            }
            out.dedup();
            out
        };
        let lf = crate::win32::gdi::LogFont { height: -30, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, face: b"Arial".to_vec() };
        let mut checked = 0;
        for (oracle, themed) in [(include_str!("testdata/draw1013-windows.txt"), false), (include_str!("testdata/draw1013v6-windows.txt"), true)] {
            let section: Vec<&str> = oracle.lines().skip_while(|l| !l.starts_with("tip (#1013)")).skip(1).take_while(|l| !l.starts_with("tree")).collect();
            let starts: Vec<usize> = (0..section.len()).filter(|&i| section[i].starts_with("    ") && !section[i].starts_with("     ")).collect();
            assert_eq!(starts.len(), cases.len());
            let mut plain = None;
            for (n, &start) in starts.iter().enumerate() {
                let (name, style, tracking, to_child, answers, font, red, red_always, max_width, text) = cases[n];
                assert_eq!(section[start].trim().trim_end_matches(':'), name);
                let lines = &section[start + 1..starts.get(n + 1).copied().unwrap_or(section.len())];
                let size_line = lines.iter().find(|l| l.trim_start().starts_with("shown, window")).unwrap();
                let words: Vec<&str> = size_line.split([' ', ',', ';']).filter(|w| !w.is_empty()).collect();
                let windows_size: (i32, i32) = (words[2].parse().unwrap(), words[4].parse().unwrap());
                let windows_red = !size_line.contains(" 0 red");
                let windows_text = lines.iter().find(|l| l.contains("uDrawFlags 0x4") || l.contains("uDrawFlags 0x6") || l.contains("uDrawFlags 0xc")).map(|l| {
                    let w: Vec<&str> = l.split(' ').collect();
                    let at = w.iter().position(|&x| x == "rc").unwrap();
                    (w[at + 3].parse::<i32>().unwrap(), w[at + 4].parse::<i32>().unwrap())
                }).unwrap();
                // The steps and what Windows did in each.
                let steps: Vec<(&str, Vec<String>)> = {
                    let mut steps = Vec::new();
                    for l in lines {
                        if l.starts_with("     ") && !l.starts_with("      ") {
                            steps.push((l.trim().trim_end_matches(':'), Vec::new()));
                        } else if !l.trim_start().starts_with("shown,") {
                            steps.last_mut().unwrap().1.push(normal(l, windows_size, windows_text, style & TTS_BALLOON != 0));
                        }
                    }
                    steps
                };
                let (ctx, mut p) = program(4, true);
                ctx.shared.borrow_mut().uxtheme.themed = themed;
                ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: CHILD, wndproc: PARENT_PROC, parent: PARENT, style: WS_CHILD, x: 50, y: 50, width: 300, height: 200, visible: true, class: "Program".into(), ..Default::default() });
                p.ctx = Some(ctx.clone());
                p.draw_answers = answers;
                p.put_font = font.then(|| ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf.clone())));
                p.put_red = red;
                p.red_always = red_always;
                let tip = create_tip(&ctx, &mut p, style);
                let words = text_at(&mut p, TEXT, text, true);
                let owner = if to_child { CHILD } else { PARENT };
                if tracking {
                    info(&mut p, 0, TTF_TRACK | TTF_ABSOLUTE, owner, 1, Rect::default(), words, 0);
                } else {
                    info(&mut p, 0, TTF_IDISHWND, owner, u64::from(CHILD), Rect::default(), words, 0);
                }
                send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI);
                if max_width > -1 {
                    send(&ctx, &mut p, tip, TTM_SETMAXTIPWIDTH, 0, max_width as u32);
                }
                send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, 300 | (250 << 16));
                p.drawn.clear();
                let mut ours_size = (0, 0);
                for (step, expected) in &steps {
                    match *step {
                        "shown" => {
                            send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 1, TI);
                        }
                        "repainted" => {
                            user::invalidate(&mut ctx.shared.borrow_mut().gui, tip, None, true, false);
                            user::update_window(&ctx, &mut p, tip);
                        }
                        "moved (TTM_TRACKPOSITION 320,260)" => {
                            send(&ctx, &mut p, tip, TTM_TRACKPOSITION, 0, 320 | (260 << 16));
                        }
                        "hidden" => {
                            send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 0, TI);
                        }
                        "the pointer on the child" => {
                            ctx.shared.borrow_mut().gui.cursor = (300, 250);
                            let msg = 0x2_3000;
                            crate::win32::x64::write_struct(&mut p, &crate::win32::x64::MSG, msg, &[CHILD, WM_MOUSEMOVE, 0, 150 | (100 << 16)]);
                            send(&ctx, &mut p, tip, TTM_RELAYEVENT, 0, msg);
                            send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
                        }
                        "TTM_POP" => {
                            send(&ctx, &mut p, tip, TTM_POP, 0, 0);
                        }
                        other => panic!("{other}"),
                    }
                    if *step == "shown" || *step == "the pointer on the child" {
                        ours_size = ctx.shared.borrow().gui.window(tip).map(|w| (w.width, w.height)).unwrap();
                    }
                    let shown: Vec<u16> = with_tip(&ctx, tip, |t| t.text.clone());
                    let (_, tw, th) = layout_text(&ctx, tip, &shown);
                    let ours: Vec<String> = p.drawn.drain(..).map(|l| normal(&l, ours_size, (tw, th), style & TTS_BALLOON != 0)).collect();
                    assert_eq!(units(ours), units(expected.clone()), "themed {themed}, {name}: {step}");
                    checked += 1;
                }
                // The size against the plain tip's, and the red.
                let (windows_plain, ours_plain) = *plain.get_or_insert((windows_size, ours_size));
                if style & TTS_BALLOON == 0 && max_width < 0 {
                    let grown = |a: (i32, i32), b: (i32, i32)| (a.0 > b.0, a.1 > b.1);
                    if font {
                        assert_eq!(grown(ours_size, ours_plain), grown(windows_size, windows_plain), "themed {themed}, {name}: grown");
                    } else {
                        assert_eq!((ours_size.0 - ours_plain.0, ours_size.1 - ours_plain.1), (windows_size.0 - windows_plain.0, windows_size.1 - windows_plain.1), "themed {themed}, {name}: the size");
                    }
                }
                if tracking {
                    // Shown again to look at its pixels.
                    send(&ctx, &mut p, tip, TTM_TRACKACTIVATE, 1, TI);
                    let shared = ctx.shared.borrow();
                    let surface = &shared.gdi.surfaces[&tip];
                    let (w, h) = ours_size;
                    let reds = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| surface.get(x, y).is_some_and(|c| c & 0xFF_FFFF == 0xFF_0000)).count();
                    assert_eq!(reds > 0, windows_red, "themed {themed}, {name}: red");
                }
            }
        }
        assert_eq!(checked, 2 * (16 * 4 + 3 * 2));
    }

    /// #1041: where a balloon draws its title and text and what
    /// NM_CUSTOMDRAW tells of it, replayed from Windows Server 2025
    /// (`scripts/windows-oracle/tip1041.c`, run 50546953512, kept as
    /// `testdata/tip1041-windows.txt` and `tip1041v6-windows.txt`; Server
    /// 2022 the same but for version 6's text widths): tracked balloons
    /// with the stem at the top (TTF_ABSOLUTE, a point in the middle or
    /// at the top) and at the bottom (a point at the screen's bottom), of
    /// one, two and four lines, with a title (no icon, TTI_INFO,
    /// TTI_INFO_LARGE) and with TTM_SETMARGIN. Each case's window size,
    /// stem side and text size are Windows'; the rectangle CDDS_PREPAINT
    /// and CDDS_POSTPAINT tell, the title's DrawText rectangle's corner
    /// and the text's are compared.
    #[test]
    fn a_balloon_places_its_title_and_text_as_windows() {
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !(c.is_ascii_digit() || c == '-')).filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
        let mut checked = 0;
        for (oracle, themed) in [(include_str!("testdata/tip1041-windows.txt"), false), (include_str!("testdata/tip1041v6-windows.txt"), true)] {
            let lines: Vec<&str> = oracle.lines().collect();
            let starts: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].starts_with("    ") && !lines[i].starts_with("     ")).collect();
            assert_eq!(starts.len(), 5 * 11, "themed {themed}");
            for (n, &start) in starts.iter().enumerate() {
                let name = lines[start].trim().trim_end_matches(':');
                let case = &lines[start + 1..starts.get(n + 1).copied().unwrap_or(lines.len())];
                let repainted = case.iter().position(|l| l.trim() == "repainted:").unwrap();
                let rc = |l: &str| -> Rect {
                    let n = numbers(l.split(" rc ").nth(1).unwrap().split(" uDrawFlags").next().unwrap());
                    Rect::new(n[0], n[1], n[2], n[3])
                };
                // The text's size: the measuring stage's rectangle.
                let measured = rc(case.iter().find(|l| l.contains("PREPAINT rc 0 0")).unwrap());
                let pre = rc(case[repainted..].iter().find(|l| l.contains("NM_CUSTOMDRAW PREPAINT")).unwrap());
                let post = rc(case[repainted..].iter().find(|l| l.contains("NM_CUSTOMDRAW POSTPAINT")).unwrap());
                // window X,Y W x H, ...; rows: 0: .. 1: A..B
                let window = case.iter().find(|l| l.trim_start().starts_with("window ")).unwrap();
                let w = numbers(window.split(", client").next().unwrap());
                let size = (w[2], w[3]);
                let first = numbers(window.split(" 1: ").nth(1).unwrap().split(' ').next().unwrap());
                let below = first[1] - first[0] < 4;
                let margin = if name.starts_with("TTM_SETMARGIN") { Rect::new(5, 6, 7, 8) } else { Rect::default() };
                let margin = if themed { Rect::default() } else { margin };
                let icon = if name.contains("TTI_INFO_LARGE") { 4 } else if name.contains("TTI_INFO") { 1 } else { 0 };
                let titled = name.contains("title");
                let row = titled.then_some(if themed { BALLOON_TITLE_ROW_V6 } else { 15.max(if icon != 0 { 16 } else { 0 }) + 6 });
                let (told, title, text) = balloon_layout(themed, size, measured.height(), row, icon, below, margin);
                let single = !name.contains("lines") && !titled;
                let short = Rect::new(told.left, told.top, told.right - 1, told.bottom - 1);
                let ours_post = if !themed && single { short } else { told };
                assert_eq!((short, ours_post), (pre, post), "themed {themed}, {name}, below {below}: NM_CUSTOMDRAW");
                // The title's and the text's DrawText (the last ones,
                // which draw).
                let drawn: Vec<(Rect, &str)> = case[repainted..]
                    .iter()
                    .filter(|l| l.contains("DrawTextW") && !l.contains("flags 0xc") && !l.contains("flags 0xe"))
                    .map(|l| {
                        let n = numbers(l.split(" rect ").nth(1).unwrap().split(" ->").next().unwrap());
                        (Rect::new(n[0], n[1], n[2], n[3]), l.rsplit('"').nth(1).unwrap())
                    })
                    .collect();
                if let Some((x, y)) = title {
                    let (r, _) = drawn.iter().find(|(_, t)| *t == "Title" || t.starts_with("A much")).unwrap();
                    assert_eq!((r.left, r.top), (x, y), "themed {themed}, {name}, below {below}: the title");
                }
                if let Some((r, _)) = drawn.iter().find(|(_, t)| t.starts_with("A ") && !t.starts_with("A much")) {
                    assert_eq!((r.left, r.top), (text.left, text.top), "themed {themed}, {name}, below {below}: the text");
                }
                checked += 1;
            }
        }
        assert_eq!(checked, 2 * 55);
    }

    /// A toolbar (TBSTYLE_TOOLTIPS) in the program's window, with buttons
    /// of commands 101 and 102.
    fn toolbar(ctx: &ApiContext, p: &mut Program) -> u32 {
        let params = user::CreateParams { class: "ToolbarWindow32".into(), style: 0x5000_0000 | TBSTYLE_TOOLTIPS, parent: PARENT, width: 300, height: 30, ..Default::default() };
        let bar = user::create_window(ctx, p, params);
        assert_ne!(bar, 0);
        let buttons = 0x2_4000;
        for (i, command) in [101u32, 102].iter().enumerate() {
            let at = buttons + 20 * i as u32;
            for (offset, value) in [(0, i as u32), (4, *command), (8, 0x04), (12, 0x5555), (16, 0)] {
                let _ = p.write_u32(at + offset, value);
            }
        }
        user::send(ctx, p, bar, 0x414, 2, buttons);
        bar
    }

    /// #729: a toolbar with TBSTYLE_TOOLTIPS makes its tooltip at the
    /// first mouse move (NM_TOOLTIPSCREATED to its parent, TB_GETTOOLTIPS
    /// gives it) with a tool for each button, and asks an ANSI parent
    /// TTN_GETDISPINFOA with the button's command for its text.
    #[test]
    fn a_toolbars_tooltip_asks_its_parent_for_the_buttons_text() {
        let (ctx, mut p) = program(4, false);
        let bar = toolbar(&ctx, &mut p);
        assert_eq!(user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0) != 0, true);
        let tip = user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0);
        assert!(is_tooltip(&ctx, tip));
        assert_eq!(p.codes(), vec![NM_TOOLTIPSCREATED]);
        assert_eq!(with_tip(&ctx, tip, |t| t.tools.iter().map(|t| t.id).collect::<Vec<_>>()), vec![101, 102]);
        let second = crate::win32::commctrl::tip_buttons(&ctx, bar)[1].rect;
        let (x, y) = (second.left + 3, second.top + 3);
        let origin = user::client_screen_origin(&ctx.shared.borrow().gui, bar);
        ctx.shared.borrow_mut().gui.cursor = (origin.0 + x, origin.1 + y);
        user::send(&ctx, &mut p, bar, WM_MOUSEMOVE, 0, x as u32 | ((y as u32) << 16));
        assert!(has_timer(&ctx, tip, TIMER_SHOW));
        p.reply = Some("Save".into());
        user::send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
        assert!(visible(&ctx, tip));
        assert!(p.seen.contains(&(PARENT, TBN_GETINFOTIPA, 0)), "TBN_GETINFOTIP first: {:?}", p.seen);
        assert!(p.seen.contains(&(PARENT, TTN_GETDISPINFOA, 102)), "{:?}", p.seen);
        assert_eq!(with_tip(&ctx, tip, |t| String::from_utf16_lossy(&t.text)), "Save");
    }

    /// #729: to a Unicode parent the toolbar's tooltip asks
    /// TBN_GETINFOTIPW, whose text it takes whole; TB_SETTOOLTIPS sets it.
    #[test]
    fn a_toolbars_unicode_parent_gives_the_tip_whole() {
        let (ctx, mut p) = program(4, true);
        let bar = toolbar(&ctx, &mut p);
        let tip = user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0);
        p.info_tip = Some("Żółw 😀 漢字".into());
        let first = crate::win32::commctrl::tip_buttons(&ctx, bar)[0].rect;
        let origin = user::client_screen_origin(&ctx.shared.borrow().gui, bar);
        ctx.shared.borrow_mut().gui.cursor = (origin.0 + first.left + 2, origin.1 + first.top + 2);
        user::send(&ctx, &mut p, bar, WM_MOUSEMOVE, 0, (first.left + 2) as u32 | (((first.top + 2) as u32) << 16));
        user::send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
        assert_eq!(with_tip(&ctx, tip, |t| String::from_utf16_lossy(&t.text)), "Żółw 😀 漢字");
        assert!(!p.codes().contains(&TTN_GETDISPINFOW), "TBN_GETINFOTIPW was enough");
        assert_eq!(user::send(&ctx, &mut p, bar, TB_SETTOOLTIPS, 0x1234, 0), 0);
        assert_eq!(user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0), 0x1234);
    }

    /// #729: a status bar with SBT_TOOLTIPS: SB_SETTIPTEXTW and
    /// SB_GETTIPTEXTW keep a part's tip whole; it shows for a part whose
    /// text does not fit, not for one whose text does.
    #[test]
    fn a_status_bars_part_shows_its_tip_when_cut() {
        let (ctx, mut p) = program(4, true);
        let params = user::CreateParams { class: "msctls_statusbar32".into(), style: 0x5000_0000 | SBT_TOOLTIPS, parent: PARENT, ..Default::default() };
        let bar = user::create_window(&ctx, &mut p, params);
        let tip = control_tip(&ctx, bar).map(|c| c.tip).unwrap();
        assert!(is_tooltip(&ctx, tip));
        let edges = 0x2_5000;
        let _ = p.write_u32(edges, 40);
        let _ = p.write_u32(edges + 4, -1i32 as u32);
        user::send(&ctx, &mut p, bar, 0x404, 2, edges);
        for (part, text) in [(0, "A long part's text that cannot fit"), (1, "ok")] {
            let at = text_at(&mut p, TEXT + 0x100 * part, text, true) as u32;
            user::send(&ctx, &mut p, bar, 0x40B, part, at);
            let at = text_at(&mut p, TEXT + 0x400 + 0x100 * part, "Pełny tekst 漢字", true) as u32;
            user::send(&ctx, &mut p, bar, SB_SETTIPTEXTW, part, at);
        }
        let _ = p.write_bytes(BUF, &[0u8; 128]);
        user::send(&ctx, &mut p, bar, SB_GETTIPTEXTW, 64 << 16, BUF);
        assert_eq!(crate::win32::nt6::read_text(&mut p, BUF, true), "Pełny tekst 漢字");
        let parts = crate::win32::commctrl::status_parts(&ctx, bar);
        let origin = user::client_screen_origin(&ctx.shared.borrow().gui, bar);
        for (part, shows) in [(0usize, true), (1, false)] {
            let r = parts[part].0;
            let (x, y) = (r.left + 5, r.top + 5);
            ctx.shared.borrow_mut().gui.cursor = (origin.0 + x, origin.1 + y);
            user::send(&ctx, &mut p, bar, WM_MOUSEMOVE, 0, x as u32 | ((y as u32) << 16));
            user::send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
            assert_eq!(visible(&ctx, tip), shows, "part {part}");
            if shows {
                assert_eq!(with_tip(&ctx, tip, |t| String::from_utf16_lossy(&t.text)), "Pełny tekst 漢字");
                hide(&ctx, &mut p, tip);
            }
        }
    }

    /// #729: NMTTDISPINFOA/W and TTTOOLINFO in both layouts.
    #[test]
    fn the_structures_are_laid_out_as_windows_does() {
        assert_eq!((v1_size(false), v2_size(false), v3_size(false)), (40, 44, 48));
        assert_eq!((v1_size(true), v2_size(true), v3_size(true)), (56, 64, 72));
        assert_eq!((DISPINFO_A.size(false), DISPINFO_W.size(false)), (108, 188));
        assert_eq!((DISPINFO_A.size(true), DISPINFO_W.size(true)), (136, 216));
        assert_eq!(GETINFOTIP.size(true), 48);
    }
}
