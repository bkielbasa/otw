//! COMCTL32's tooltip control (tooltips_class32, TOOLTIPS_CLASS, #729): a
//! topmost popup that shows a line or a few of text about the "tool" the
//! pointer rests on.
//!
//! A program adds tools (TTM_ADDTOOLA/W): a rectangle of a window, or a
//! whole window (TTF_IDISHWND), with text kept here as UTF-16 (an A
//! message's through the code page), a string resource, or asked for
//! when shown (LPSTR_TEXTCALLBACK: TTN_GETDISPINFOA/W to the tool's
//! window alone, in the character set its WM_NOTIFYFORMAT answered). The tooltip sees the pointer through the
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
//! parent (TTN_GETDISPINFO with the button's command or the part).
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
    ApiContext, GuestMemory, GuestMemoryAt,
};

mod layout;
mod paint;
mod control_tips;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tools_high_tests;
#[cfg(test)]
mod tools_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod paint_tests;
#[cfg(test)]
mod control_tips_tests;
#[cfg(test)]
mod toolbar_tip_tests;
#[cfg(test)]
mod toolbar_tools_tests;
#[cfg(test)]
mod status_tip_tests;
#[cfg(test)]
mod current_tool_tests;
#[cfg(test)]
mod leave_tests;
#[cfg(test)]
mod size_tests;
#[cfg(test)]
mod text_copy_tests;
#[cfg(test)]
mod foreign_tip_tests;
pub use self::{layout::*, control_tips::*};
use self::paint::*;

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
/// Not in the SDK: a tool whose window is sent TTN_GETDISPINFOW (else
/// A). TTM_ADDTOOLA/W sets it when the window answers WM_NOTIFYFORMAT
/// with NFR_UNICODE and does not ask when it is given; TTM_SETTOOLINFO's
/// flags replace it, without asking (#1229; tip1229.c, run 50876589681,
/// comctl32 versions 5 and 6, Windows Server 2022 and 2025).
pub const TTF_UNICODE: u32 = 0x40;
pub const TTF_ABSOLUTE: u32 = 0x80;
pub const TTF_TRANSPARENT: u32 = 0x100;
/// A flag with no public name that TTM_ADDTOOLA and TTM_SETTOOLINFOA put
/// in a tool's flags when they take a string (not NULL, a callback or a
/// resource id); TTM_UPDATETIPTEXT leaves the flags alone, a program's
/// own 0x200 is kept. Windows Server 2025 and 2022, comctl32 versions 5
/// and 6, 64-bit and 32-bit (tip1310.c, run 50978874038, #1311): "A
/// 'ansi' (parent W): flags W 0x250", "A callback (parent A): flags W
/// 0x10", "W 'w', SETTOOLINFOA 'seta': flags W 0x210".
pub const TTF_ANSI_STRING: u32 = 0x200;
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
const TBSTYLE_LIST: u32 = 0x1000;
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
const WM_MOUSELEAVE: u32 = 0x02A3;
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
    /// cbSize it was added with (0: by the control itself, the whole
    /// TTTOOLINFO); version 6's TTM_HITTEST gives it back.
    pub size: u32,
    pub flags: u32,
    /// TTF_SUBCLASS and TTF_IDISHWND as added: the subclass made then.
    pub internal: u32,
    pub hwnd: u32,
    pub id: u64,
    pub rect: Rect,
    /// The module, as the program names it.
    pub hinst: u64,
    pub text: TipText,
    pub lparam: u64,
    /// lpReserved as a W TTTOOLINFO's bytes gave it: version 6's
    /// TTM_HITTESTW gives it back to a whole one (#1292).
    pub reserved: u64,
    /// The tooltip's own copy of a string text (UTF-16, in the program's
    /// memory), made when first given out; a new one after any change of
    /// the text (#1310).
    pub copy: u32,
    /// The tooltip's own record of the tool, a TTTOOLINFOW, that a 32-bit
    /// TTM_GETCURRENTTOOL without one answers (#1311).
    pub record: u32,
}

impl Tool {
    /// TTN_GETDISPINFOW (TTF_UNICODE), else A.
    pub fn wide(&self) -> bool {
        self.flags & TTF_UNICODE != 0
    }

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
    /// The tool under the pointer at the last mouse move
    /// (TTM_GETCURRENTTOOL).
    pub tool: Option<usize>,
    /// A mouse button went down on `tool`: its tip not shown again until
    /// the pointer moves to another tool (tip1266.c, tip1280.c, #1280).
    pub pressed: bool,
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
    /// The program memory of tools gone and texts replaced (`Tool::copy`,
    /// `Tool::record`), freed when the message is done.
    pub dropped: Vec<u32>,
}

impl Default for Tooltip {
    fn default() -> Self {
        let mut tip = Self {
            tools: Vec::new(),
            active: true,
            tracking: false,
            max_width: -1,
            tool: None,
            pressed: false,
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
            dropped: Vec::new(),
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

    /// Whether tool `index` is at (x, y) of window `hwnd`'s client area:
    /// a rectangle of it holding the point, or the window itself
    /// (TTF_IDISHWND, anywhere).
    fn is_at(&self, index: usize, hwnd: u32, x: i32, y: i32) -> bool {
        self.tools.get(index).is_some_and(|t| if t.flags & TTF_IDISHWND != 0 { t.id as u32 == hwnd } else { t.hwnd == hwnd && t.rect.contains(x, y) })
    }

    /// The tool at (x, y) of window `hwnd`'s client area: the last added
    /// that is there, so a tool added after another over the same place
    /// hides it, a window's own tool (TTF_IDISHWND) included. Windows
    /// Server 2025 and 2022, comctl32 versions 5 and 6 (tip1280.c, #1280):
    /// tools 1 (10, 10, 60, 40), the pane's own, 2 (40, 20, 100, 60), 3
    /// give the pane's at (20, 15) and 2 at (50, 30); added the pane's
    /// first, 1 at (20, 15).
    pub fn tool_at(&self, hwnd: u32, x: i32, y: i32) -> Option<usize> {
        (0..self.tools.len()).rev().find(|&i| self.is_at(i, hwnd, x, y))
    }

    /// The tool under the pointer as a relayed move or TTM_HITTEST asks:
    /// the tool whose tip shows while the point is on it (a window's own
    /// anywhere in it, though another tool is there), else `tool_at`
    /// (tip1266.c, tip1280.c, #1280).
    pub fn pointer_at(&self, hwnd: u32, x: i32, y: i32) -> Option<usize> {
        self.current.filter(|&i| self.is_at(i, hwnd, x, y)).or_else(|| self.tool_at(hwnd, x, y))
    }

    /// A tool gone, the last tool put in its place (TTM_DELTOOL, and a
    /// toolbar's button deleted: #1229, tip1229.c, run 50876821485,
    /// comctl32 versions 5 and 6); its own index none.
    fn remove(&mut self, index: usize) -> Tool {
        let last = self.tools.len() - 1;
        let tool = self.tools.swap_remove(index);
        let shift = |slot: &mut Option<usize>| {
            *slot = match *slot {
                Some(i) if i == index => None,
                Some(i) if i == last => Some(index),
                other => other,
            }
        };
        shift(&mut self.tool);
        shift(&mut self.track_tool);
        shift(&mut self.current);
        shift(&mut self.drawn_tool);
        self.dropped.extend([tool.copy, tool.record].into_iter().filter(|&va| va != 0));
        tool
    }

    /// Tool `index`'s text changed (or set again): its copy let go, the
    /// next given out a new one (Windows gives a new pointer, tip1310.c,
    /// #1310).
    fn drop_copy(&mut self, index: usize) {
        if let Some(tool) = self.tools.get_mut(index) {
            if tool.copy != 0 {
                self.dropped.push(core::mem::take(&mut tool.copy));
            }
        }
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
    // (The string whole: a 64-bit program's, TTN_GETDISPINFO's answered
    // lpszText included, may be above 4 GiB, #2082.)
    } else if wide {
        TipText::Units(unicode::read_wstr_at(memory, raw))
    } else {
        TipText::Units(unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, raw)))
    }
}

/// The largest TTTOOLINFO a W message takes: TTTOOLINFOW_V2_SIZE in
/// comctl32 version 5, the whole (V3) one in version 6, 64-bit and
/// 32-bit; the controls' own tooltips get their tools in that size
/// (tip1292.c, run 50901900965, #1292).
pub fn max_size(ctx: &ApiContext, x64: bool) -> u32 {
    if ctx.shared.borrow().uxtheme.themed { v3_size(x64) } else { v2_size(x64) }
}

/// A TTTOOLINFO's cbSize.
/// (Every TTTOOLINFO, TTHITTESTINFO and text buffer here at its whole
/// address: a 64-bit program's may be above 4 GiB, #2028.)
fn size_of(memory: &mut dyn GuestMemory, va: u64) -> u32 {
    memory.read_u32_at(va).unwrap_or(0)
}

/// `width` bytes at `at`, the `offset`th of a TTTOOLINFO of which the
/// program gave `given`: those past it as `base` has them.
fn bytes_given(memory: &mut dyn GuestMemory, at: u64, offset: u32, width: u32, given: u32, base: u64) -> u64 {
    let mut bytes = base.to_le_bytes();
    if let Some(read) = memory.read_bytes_at(at, width as usize) {
        for (i, byte) in read.iter().enumerate() {
            if offset + (i as u32) < given {
                bytes[i] = *byte;
            }
        }
    }
    u64::from_le_bytes(bytes)
}

/// A TTTOOLINFO's size and the tool it describes. With no `base`, every
/// field whole (the tool a message names, its rect, its text). With one
/// (TTM_ADDTOOL: none yet; TTM_SETTOOLINFO: the tool as it is), as the
/// tooltip copies it in (tip1292.c, run 50901900965, #1292): a W one only
/// the bytes its cbSize covers, the rest as `base` has them (so a
/// cbSize of 0 adds a tool of window 0 and id 0, 12 of 64-bit hwnd's low
/// half); an A one whole but for lParam, taken past the V1 size. Either
/// way lpszText is read whole, whatever the size.
fn read_tool(memory: &mut dyn GuestMemory, va: u64, wide: bool, base: Option<&Tool>) -> (u32, Tool) {
    let x64 = memory.ptr_size() == 8;
    let view = View::new_at(memory, &TOOLINFO, va);
    let size = view.get32(memory, TI_SIZE);
    let raw = view.get(memory, TI_TEXT);
    let text = text_of(memory, raw, wide);
    let Some(base) = base else {
        let rect = crate::win32::gdi::read_rect_at(memory, view.at_whole(TI_RECT)).unwrap_or_default();
        let tool = Tool {
            flags: view.get32(memory, TI_FLAGS),
            hwnd: view.get32(memory, TI_HWND),
            id: view.get(memory, TI_ID),
            rect,
            hinst: view.get(memory, TI_HINST),
            text,
            lparam: view.get(memory, TI_LPARAM),
            reserved: view.get(memory, TI_RESERVED),
            ..Tool::default()
        };
        return (size, tool);
    };
    let given = if wide { size } else { u32::MAX };
    let ptr = if x64 { 8 } else { 4 };
    let field = |memory: &mut dyn GuestMemory, index: usize, width: u32, base: u64| bytes_given(memory, view.at_whole(index), (view.at_whole(index) - va) as u32, width, given, base);
    let flags = field(memory, TI_FLAGS, 4, u64::from(base.flags)) as u32;
    let hwnd = field(memory, TI_HWND, ptr, u64::from(base.hwnd)) as u32;
    let id = field(memory, TI_ID, ptr, base.id);
    let hinst = field(memory, TI_HINST, ptr, base.hinst);
    let lparam = if wide {
        field(memory, TI_LPARAM, ptr, base.lparam)
    } else if size > v1_size(x64) {
        view.get(memory, TI_LPARAM)
    } else {
        base.lparam
    };
    let reserved = if wide { field(memory, TI_RESERVED, ptr, base.reserved) } else { base.reserved };
    let edges = [base.rect.left, base.rect.top, base.rect.right, base.rect.bottom];
    let at = view.at_whole(TI_RECT);
    let mut rect = [0i32; 4];
    for (k, edge) in edges.into_iter().enumerate() {
        let k32 = k as u32 * 4;
        rect[k] = bytes_given(memory, at + u64::from(k32), (at - va) as u32 + k32, 4, given, u64::from(edge as u32)) as u32 as i32;
    }
    let tool = Tool { flags, hwnd, id, rect: Rect::new(rect[0], rect[1], rect[2], rect[3]), hinst, text, lparam, reserved, ..base.clone() };
    (size, tool)
}

/// The tool given back in a TTTOOLINFO (Wine's TOOLTIPS_CopyInfoT): its
/// flags, window and id (`ids`; TTM_GETTOOLINFO leaves those), rect and
/// hinst; a string text copied into lpszText's buffer if there is one (an
/// ANSI one 80 bytes at most), or with `own` lpszText pointed at the
/// tooltip's own copy (TTM_HITTESTW); a callback, resource id or none
/// given as that, with or without a buffer; lParam with `lparam`;
/// lpReserved left alone. Windows Server 2025 and 2022, comctl32 versions
/// 5 and 6 (tip1310.c, run 50978874038, #1310): with lpszText NULL "getW
/// 1 101" for a resource, "getW 1 NULL" for a string; a toolbar's own
/// tools' callback (#1211; tip1211.c, run 50837291482).
fn write_tool(memory: &mut dyn GuestMemory, va: u64, tool: &Tool, wide: bool, ids: bool, lparam: bool, own: Option<u32>) {
    let x64 = memory.ptr_size() == 8;
    let view = View::new_at(memory, &TOOLINFO, va);
    view.set(memory, TI_FLAGS, tool.flags);
    if ids {
        view.set(memory, TI_HWND, tool.hwnd);
        view.set_wide(memory, TI_ID, tool.id);
    }
    let _ = crate::win32::gdi::write_rect_at(memory, view.at_whole(TI_RECT), tool.rect);
    view.set_wide(memory, TI_HINST, tool.hinst);
    let buffer = view.get(memory, TI_TEXT);
    match &tool.text {
        TipText::None => view.set(memory, TI_TEXT, 0),
        TipText::Callback => view.set_wide(memory, TI_TEXT, callback_ptr(x64)),
        TipText::Resource(id) => view.set(memory, TI_TEXT, *id),
        TipText::Units(units) => match own {
            Some(copy) => view.set(memory, TI_TEXT, copy),
            // (The program's buffer whole.)
            None if buffer != 0 => write_text(memory, buffer, units, wide),
            None => {}
        },
    }
    if lparam {
        view.set_wide(memory, TI_LPARAM, tool.lparam);
    }
}

/// The tooltip's own copy of tool `index`'s string text, made the first
/// time it is given out and kept until the text changes: what
/// TTM_HITTESTW puts in lpszText, the same pointer each time; a new one
/// after TTM_UPDATETIPTEXT or TTM_SETTOOLINFO (tip1310.c, run
/// 50978874038, #1310). An ANSI tool's text is held as UTF-16 too
/// ("hitW buffer 1 own W'ansi'"). 0 for a text that is no string.
fn text_copy(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> u32 {
    let Some((copy, text)) = with_tip(ctx, hwnd, |t| t.tools.get(index).map(|tool| (tool.copy, tool.text.clone()))) else { return 0 };
    let TipText::Units(units) = text else { return 0 };
    if copy != 0 {
        return copy;
    }
    let block = user::scratch(ctx, (units.len() as u32 + 1) * 2);
    if block == 0 {
        return 0;
    }
    unicode::write_wide(memory, block, &units, true);
    with_tip(ctx, hwnd, |t| t.tools[index].copy = block);
    block
}

/// The tooltip's own record of tool `index`, a TTTOOLINFOW: what a 32-bit
/// TTM_GETCURRENTTOOL without a TTTOOLINFO answers, a pointer to it (the
/// same each time, another for another tool, for A and W alike). It holds
/// the tool's cbSize, flags, window, id, rect, hinst, lpszText (its own
/// copy of a string, as TTM_HITTESTW gives it) and lParam, in version 6
/// lpReserved too. Windows Server 2025 and 2022 (tip1310.c, run
/// 50978874038, #1311): "at it: 44 80 hwnd 1 10 10 40 40 hinst text 0"
/// for a W tool added with V2, flags TTF_SUBCLASS | TTF_UNICODE, rect (10,
/// 10, 40, 40).
fn tool_record(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let copy = text_copy(ctx, memory, hwnd, index);
    let Some(tool) = with_tip(ctx, hwnd, |t| t.tools.get(index).cloned()) else { return 0 };
    let mut record = tool.record;
    if record == 0 {
        let size = TOOLINFO.size(x64);
        record = user::scratch(ctx, size);
        if record == 0 {
            return 0;
        }
        let _ = memory.write_bytes(record, &vec![0u8; size as usize]);
        with_tip(ctx, hwnd, |t| t.tools[index].record = record);
    }
    let view = View::new(memory, &TOOLINFO, record);
    view.set(memory, TI_SIZE, if tool.size == 0 { max_size(ctx, x64) } else { tool.size });
    write_tool(memory, u64::from(record), &tool, true, true, true, Some(copy));
    if ctx.shared.borrow().uxtheme.themed {
        view.set_wide(memory, TI_RESERVED, tool.reserved);
    }
    record
}

/// A tool given back by TTM_GETTOOLINFO (not its window and id),
/// TTM_ENUMTOOLS or TTM_GETCURRENTTOOL (tip1292.c, run 50901900965,
/// #1292): a TTTOOLINFO past the largest size refused (0), but version
/// 5's A messages fill it in anyway; one below the V1 size taken (1)
/// and left alone; lParam given past the V1 size.
fn give_tool(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, tool: &Tool, wide: bool, ids: bool) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let size = size_of(memory, va);
    let over = size > max_size(ctx, x64);
    if over && (wide || ctx.shared.borrow().uxtheme.themed) {
        return 0;
    }
    if size >= v1_size(x64) {
        write_tool(memory, va, tool, wide, ids, size > v1_size(x64), None);
    }
    u32::from(!over)
}

/// Text into a TTTOOLINFO's buffer: a W one whole, an A one through the
/// code page, 80 bytes at most (no terminator when it is cut there).
fn write_text(memory: &mut dyn GuestMemory, va: u64, units: &[u16], wide: bool) {
    if wide {
        unicode::write_wide_at(memory, va, units, true);
    } else {
        let mut bytes = unicode::wide_to_ansi(units);
        bytes.push(0);
        bytes.truncate(MAX_TEXT_SIZE_A);
        let _ = memory.write_bytes_at(va, &bytes);
    }
}

/// A string resource (LoadStringW), empty if there is none.
fn load_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, hinst: u64, id: u32) -> Vec<u16> {
    let hinst = crate::win32::vmem::images::internal_address(ctx, memory, hinst);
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
    let hinst = view.get(memory, DI_HINST);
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

/// TTN_GETDISPINFOA/W for a callback tool, sent to the tool's window (not
/// its parent): the text; with TTF_DI_SETITEM the tool keeps it.
fn get_dispinfo(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> Vec<u16> {
    let Some(tool) = with_tip(ctx, hwnd, |t| t.tools.get(index).cloned()) else { return Vec::new() };
    let wide = tool.wide();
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
        let hinst = view.get(memory, DI_HINST);
        with_tip(ctx, hwnd, |t| {
            t.drop_copy(index);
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
    // Nothing: the window's parent is not asked (#1296; tb1296.c, run
    // 50988969783: a plain window's tool, its parent answering, gets no
    // text). A toolbar's tool (its own tooltip's or another's): version
    // 5 asks the toolbar TTN_GETDISPINFOA too, which the toolbar passes
    // to its parent; version 6 nothing more (#1211, tip1211.c, run
    // 50837291482; #1296, tb1296.c: not a plain window).
    // (A themed program is a version 6 one.)
    let toolbar = ctx.shared.borrow().gui.window(tool.hwnd).is_some_and(|w| w.class.eq_ignore_ascii_case("ToolbarWindow32"));
    if text.is_empty() && toolbar && wide && !ctx.shared.borrow().uxtheme.themed {
        user::free_scratch(ctx, block);
        let a = new_dispinfo(ctx, memory, hwnd, tool.id, TTN_GETDISPINFOA, tool.flags, tool.lparam, false);
        if a == 0 {
            return text;
        }
        user::send(ctx, memory, tool.hwnd, WM_NOTIFY, tool.id as u32, a);
        text = dispinfo_text(ctx, memory, a, false).1;
        user::free_scratch(ctx, a);
        return text;
    }
    user::free_scratch(ctx, block);
    text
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
    let (l, t, r, b) = user::frame_metrics(&ctx.shared.borrow().gui).nc_insets_for(style, ex_style, false);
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
        if tool.internal & TTF_SUBCLASS != 0 && ctx.shared.borrow().uxtheme.themed {
            watch_leave(ctx, memory, tool.window());
        }
    }
}

/// Version 6's tooltip, showing the tip of a TTF_SUBCLASS tool, asks for
/// the pointer leaving the tool's window (TrackMouseEvent TME_LEAVE, a
/// hover the program asked for kept): the subclass relays the
/// WM_MOUSELEAVE, the tip pops at once, and the window gets it too. The
/// watch stays after the tip pops until the pointer leaves. Not for a
/// tool whose window relays by hand, nor in version 5 (which waits for
/// its leave check). Windows Server 2025 and 2022 (tip1293.c, run
/// 50895163418, #1293): "TTN_SHOW id 1 / pane message 0x200 (20, 15);
/// tracking 1 flags 0x2 hwnd pane", none before the tip shows.
fn watch_leave(ctx: &ApiContext, memory: &mut dyn GuestMemory, window: u32) {
    if !exists(ctx, window) {
        return;
    }
    // TRACKMOUSEEVENT { cbSize, TME_LEAVE, hwndTrack, dwHoverTime 0 }.
    let block = user::scratch(ctx, 32);
    let _ = memory.write_bytes(block, &[0u8; 32]);
    let _ = memory.write_u32(block, if memory.ptr_size() == 8 { 24 } else { 16 });
    let _ = memory.write_u32(block + 4, 2);
    let _ = memory.write_u32(block + 8, window);
    user::track_mouse_event(ctx, memory, u64::from(block));
    user::free_scratch(ctx, block);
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

/// The window under a screen point (WindowFromPoint: past a group box
/// over the tool, #2710).
fn window_from_point(ctx: &ApiContext, memory: &mut dyn GuestMemory, x: i32, y: i32) -> u32 {
    user::window_from_point(ctx, memory, x, y).unwrap_or(0)
}

/// The tool under the pointer now (Wine's TOOLTIPS_CheckTool); with
/// `show_test` and without TTS_ALWAYSTIP, only one in the active window.
fn check_tool(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, show_test: bool) -> Option<usize> {
    let (x, y) = ctx.shared.borrow().gui.cursor;
    let under = window_from_point(ctx, memory, x, y);
    if under == 0 {
        return None;
    }
    let (ox, oy) = user::client_screen_origin(&ctx.shared.borrow().gui, under);
    let index = with_tip(ctx, hwnd, |t| t.pointer_at(under, x - ox, y - oy))?;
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

/// A mouse message relayed (TTM_RELAYEVENT, the subclass) to an active
/// tooltip (an inactive one follows nothing): a button hides the tip and
/// makes the tool at its point the current one, its tip not shown again
/// until the pointer moves to another; a move onto a tool makes it the
/// current one (TTM_GETCURRENTTOOL, before its tip shows) and starts the
/// initial delay (the reshow delay from another tool, the tip of that
/// one hidden), off all tools hides it and forgets the tool, on the tool
/// shown starts autopop again; WM_MOUSELEAVE looks where the pointer is
/// at once, as the leave check does, in version 6 (Wine's
/// TOOLTIPS_RelayEvent; tip1266.c and tip1280.c, #1280; tip1293.c,
/// #1293).
pub fn relay(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, from: u32, msg: u32, lparam: u32) {
    if !with_tip(ctx, hwnd, |t| t.active) {
        return;
    }
    let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
    match msg {
        // WM_LBUTTONDOWN/UP, WM_MBUTTONDOWN/UP, WM_RBUTTONDOWN/UP.
        0x0201 | 0x0202 | 0x0207 | 0x0208 | 0x0204 | 0x0205 => {
            hide(ctx, memory, hwnd);
            kill_timer(ctx, hwnd, TIMER_SHOW);
            with_tip(ctx, hwnd, |t| {
                t.tool = t.pointer_at(from, x, y);
                t.pressed = true;
            });
        }
        // (Version 5 passes it over, its tip shown until the leave
        // check: tip1293.c, #1293.)
        WM_MOUSELEAVE if ctx.shared.borrow().uxtheme.themed => leave_check(ctx, memory, hwnd),
        WM_MOUSEMOVE => {
            let (old, new, current, pressed, initial, reshow, autopop) = with_tip(ctx, hwnd, |t| {
                let old = t.tool;
                t.tool = t.pointer_at(from, x, y);
                if t.tool != old {
                    t.pressed = false;
                }
                (old, t.tool, t.current, t.pressed, t.initial, t.reshow, t.autopop)
            });
            trace(format_args!("{hwnd:#x} relay move {from:#x} ({x},{y}): tool {old:?} -> {new:?}"));
            if pressed {
                // (Still on the tool clicked: no tip.)
            } else if new != old {
                if new.is_none() {
                    forget(ctx, memory, hwnd);
                } else if old.is_none() {
                    set_timer(ctx, memory, hwnd, TIMER_SHOW, initial);
                } else {
                    hide(ctx, memory, hwnd);
                    kill_timer(ctx, hwnd, TIMER_LEAVE);
                    set_timer(ctx, memory, hwnd, TIMER_SHOW, reshow);
                }
            } else if current.is_some() {
                set_timer(ctx, memory, hwnd, TIMER_POP, autopop);
            } else if new.is_some() {
                // The last try showed nothing: try again.
                set_timer(ctx, memory, hwnd, TIMER_SHOW, initial);
            }
        }
        _ => {}
    }
}

/// The pointer off all tools: the tip hidden, the text it held let go
/// (version 6's TTM_HITTEST no longer finds a tool without text then:
/// tip1266.c, #1280).
fn forget(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    hide(ctx, memory, hwnd);
    kill_timer(ctx, hwnd, TIMER_LEAVE);
    with_tip(ctx, hwnd, |t| t.text.clear());
}

/// Whether the pointer is still on the current tool: off all tools the
/// tip hidden and the tool forgotten, on another the tip hidden and that
/// one's shown after the reshow delay.
fn leave_check(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let old = with_tip(ctx, hwnd, |t| t.tool);
    let now = check_tool(ctx, memory, hwnd, false);
    let (active, reshow) = with_tip(ctx, hwnd, |t| {
        t.tool = now;
        if now != old {
            t.pressed = false;
        }
        (t.active, t.reshow)
    });
    if now != old {
        if now.is_none() {
            forget(ctx, memory, hwnd);
        } else if old.is_some() {
            hide(ctx, memory, hwnd);
            kill_timer(ctx, hwnd, TIMER_LEAVE);
            if active {
                set_timer(ctx, memory, hwnd, TIMER_SHOW, reshow);
            }
        }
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
            let now = check_tool(ctx, memory, hwnd, true);
            with_tip(ctx, hwnd, |t| t.tool = now);
            trace(format_args!("{hwnd:#x} show timer: tool {old:?} -> {now:?}"));
            if now == old {
                show(ctx, memory, hwnd, false);
            }
        }
        TIMER_POP => hide(ctx, memory, hwnd),
        TIMER_LEAVE => leave_check(ctx, memory, hwnd),
        _ => {}
    }
}

/// TTM_HITTEST: the tool whose tip shows if the point is on it, else
/// the last added there that has a text (a callback asked for it, none
/// that answers nothing). A tool without text (lpszText NULL, as a
/// toolbar's own) counts as one in version 5; in version 6 only while
/// the tooltip holds the text of a tip it showed (not before the first,
/// nor after the pointer left all tools); an empty string the same; a
/// resource without its string only while the tooltip holds a text, in
/// both (tip1310.c, run 50979393385, #1310: "T2 W resource 999 (none):
/// hitW 0", "tip of T1 shown: T2 hitW 1 id 2 ... 999"; version 5 "T4 W
/// '': hitW 1", version 6 "hitW 0"). Windows Server 2025 and 2022,
/// comctl32 versions 5 and 6 (tip1266.c, tip1280.c, #1280): tools 1
/// (10, 10, 60, 40), a window's own, 2 (40, 20, 100, 60) give the
/// window's at (20, 15), 2 at (50, 30); a toolbar's tooltip, its parent
/// silent, gives the toolbar's own tool at a button (version 5) or
/// nothing (version 6), the parent answering, the button's.
fn hit_test(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, target: u32, x: i32, y: i32) -> Option<usize> {
    let (shown, count) = with_tip(ctx, hwnd, |t| (t.current.filter(|&i| t.is_at(i, target, x, y)), t.tools.len()));
    if shown.is_some() {
        return shown;
    }
    let v6 = ctx.shared.borrow().uxtheme.themed;
    (0..count).rev().find(|&i| {
        let Some((at, text, held)) = with_tip(ctx, hwnd, |t| Some((t.is_at(i, target, x, y), t.tools.get(i)?.text.clone(), !t.text.is_empty()))) else { return false };
        at && match text {
            TipText::None => !v6 || held,
            TipText::Units(units) if units.is_empty() => !v6 || held,
            TipText::Units(_) => true,
            TipText::Resource(_) => held || !tip_text(ctx, memory, hwnd, i).is_empty(),
            TipText::Callback => !tip_text(ctx, memory, hwnd, i).is_empty(),
        }
    })
}

/// TTF_SUBCLASS's subclass of a tool's window: its mouse messages
/// relayed to the tooltip `tip`, then on.
pub fn subclass_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32, tip: u32) -> u32 {
    match msg {
        WM_MOUSEMOVE | WM_MOUSELEAVE | 0x0201 | 0x0202 | 0x0207 | 0x0208 | 0x0204 | 0x0205 if is_tooltip(ctx, tip) => relay(ctx, memory, tip, hwnd, msg, lparam),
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

/// TTM_ADDTOOLA/W: a W TTTOOLINFO past the largest size refused (an A
/// one of any size taken; tip1292.c, run 50901900965, #1292); its window
/// subclassed with TTF_SUBCLASS; asked WM_NOTIFYFORMAT for the character
/// set of its TTN_GETDISPINFO (no answer: as the window takes its text),
/// TTF_UNICODE in its flags for W.
pub fn add_tool(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, va: u64, wide: bool) -> u32 {
    if va == 0 {
        return 0;
    }
    let x64 = memory.ptr_size() == 8;
    if wide && size_of(memory, va) > max_size(ctx, x64) {
        return 0;
    }
    let (size, mut tool) = read_tool(memory, va, wide, Some(&Tool::default()));
    // Version 6 holds a tool added with A as a whole TTTOOLINFOW: its
    // cbSize V3, as TTM_HITTEST gives it back (tip1310.c, run
    // 50979393385, #1311: "T1 A 'ansi' (parent W): ... hitW 1 id 1
    // cbSize 48", 72 64-bit; version 5 44, 64).
    tool.size = if !wide && ctx.shared.borrow().uxtheme.themed { v3_size(x64) } else { size };
    if !wide && matches!(tool.text, TipText::Units(_)) {
        tool.flags |= TTF_ANSI_STRING;
    }
    tool.internal = tool.flags & (TTF_SUBCLASS | TTF_IDISHWND);
    if tool.internal & TTF_SUBCLASS != 0 {
        subclass(ctx, &tool, hwnd);
    }
    // TTF_UNICODE given: kept, the window not asked (#1229).
    if tool.flags & TTF_UNICODE == 0 {
        let format = if exists(ctx, tool.hwnd) { user::send(ctx, memory, tool.hwnd, WM_NOTIFYFORMAT, hwnd, NF_QUERY) } else { 0 };
        let wide = match format {
            NFR_UNICODE => true,
            NFR_ANSI => false,
            _ => crate::win32::misc::is_window_unicode(ctx, tool.hwnd),
        };
        if wide {
            tool.flags |= TTF_UNICODE;
        }
    }
    let index = with_tip(ctx, hwnd, |t| {
        t.tools.push(tool);
        t.tools.len() - 1
    });
    text_copy(ctx, memory, hwnd, index);
    1
}

/// TTM_DELTOOLA/W: the tip hidden first (a tracking one too, tracking
/// staying on with no tool: tip1310.c, #1311, "on6 del6 on5 offN on5:
/// [show 6] on6->1 shown; [pop 6] del6->0 hidden; on5->1 hidden; offN->1
/// hidden; [show 5] on5->1 shown"), the subclass undone; a W TTTOOLINFO
/// past the largest size refused.
fn del_tool(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, va: u64, wide: bool) -> u32 {
    let Some((index, _)) = named(ctx, memory, hwnd, va, wide, wide) else { return 0 };
    hide(ctx, memory, hwnd);
    if with_tip(ctx, hwnd, |t| t.track_tool == Some(index)) {
        track_hide(ctx, memory, hwnd);
    }
    let tool = with_tip(ctx, hwnd, |t| t.remove(index));
    unsubclass(ctx, &tool);
    0
}

/// The tool a TTTOOLINFO (W with `wide`) names (its window and id read
/// whole, whatever its size) and what it says; with `checked`, none past
/// the largest size (the W messages and TTM_TRACKACTIVATE, tip1292.c,
/// #1292).
fn named(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, va: u64, wide: bool, checked: bool) -> Option<(usize, Tool)> {
    if va == 0 {
        return None;
    }
    let x64 = memory.ptr_size() == 8;
    let (size, info) = read_tool(memory, va, wide, None);
    if checked && size > max_size(ctx, x64) {
        return None;
    }
    with_tip(ctx, hwnd, |t| t.find(info.hwnd, info.id)).map(|i| (i, info))
}

/// The tooltip's procedure; the program memory of texts and tools let go
/// freed when the message is done.
pub fn tooltip_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let result = message(ctx, memory, hwnd, msg, wparam, lparam);
    let dropped = if is_tooltip(ctx, hwnd) { with_tip(ctx, hwnd, |t| core::mem::take(&mut t.dropped)) } else { Vec::new() };
    for va in dropped {
        user::free_scratch(ctx, va);
    }
    result
}

fn message(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let wide = matches!(msg, TTM_ADDTOOLW..=TTM_GETCURRENTTOOLW | TTM_SETTITLEW);
    // A TTTOOLINFO, TTHITTESTINFO, MSG, POINT, RECT, title or TTGETTITLE
    // lParam whole, as the program's SendMessage gives it: a 64-bit
    // program's may be above 4 GiB, its low half anything (#2028). OTW's
    // own are below.
    let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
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
        // WM_CREATE: hidden, the defaults; the window it was made for
        // (CREATESTRUCT's hwndParent) asked WM_NOTIFYFORMAT: a program's
        // tooltip asks the program's window; the top-level window that
        // owns a toolbar's own tooltip is not asked (#1296; tb1296.c,
        // run 50988969783, comctl32 versions 5 and 6).
        0x0001 => {
            with_tip(ctx, hwnd, |t| *t = Tooltip::default());
            user::set_window_pos(ctx, memory, hwnd, 0, 0, 0, 0, 0, SWP_NOZORDER | SWP_HIDEWINDOW | SWP_NOACTIVATE);
            let owner = if lparam != 0 { View::new(memory, &crate::win32::x64::CREATESTRUCT, lparam).get32(memory, 3) } else { 0 };
            if exists(ctx, owner) {
                user::send(ctx, memory, owner, WM_NOTIFYFORMAT, hwnd, NF_QUERY);
            }
            0
        }
        // WM_DESTROY: the subclasses undone.
        0x0002 => {
            for id in [TIMER_SHOW, TIMER_POP, TIMER_LEAVE] {
                kill_timer(ctx, hwnd, id);
            }
            let (tools, dropped) = with_tip(ctx, hwnd, |t| (core::mem::take(&mut t.tools), core::mem::take(&mut t.dropped)));
            for tool in &tools {
                unsubclass(ctx, tool);
                user::free_scratch(ctx, tool.copy);
                user::free_scratch(ctx, tool.record);
            }
            for va in dropped {
                user::free_scratch(ctx, va);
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
            if wparam == 0 || at == 0 {
                return 0;
            }
            let bytes = unicode::wide_to_ansi(&with_tip(ctx, hwnd, |t| t.text.clone()));
            let n = bytes.len().min(wparam as usize - 1);
            let _ = memory.write_bytes_at(at, &[&bytes[..n], b"\0"].concat());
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
        // TTM_ACTIVATE: made inactive, the tip hidden and the tool under
        // the pointer forgotten (TTM_GETCURRENTTOOL 0 until a move once
        // active again; tip1280.c, #1280); tracking ended, its tip hidden,
        // not shown again when made active (tip1310.c, run 50978874038,
        // #1311: "on5 act0 on6 act1 on6: [show 5] on5->1 shown; [pop 5]
        // act0->0 hidden; on6->1 hidden; act1->0 hidden; [show 6] on6->1
        // shown").
        TTM_ACTIVATE => {
            let (current, tracking) = with_tip(ctx, hwnd, |t| {
                t.active = wparam != 0;
                (t.current, t.tracking)
            });
            if wparam == 0 {
                if current.is_some() {
                    hide(ctx, memory, hwnd);
                }
                if tracking {
                    track_hide(ctx, memory, hwnd);
                    with_tip(ctx, hwnd, |t| {
                        t.tracking = false;
                        t.track_tool = None;
                    });
                }
                kill_timer(ctx, hwnd, TIMER_SHOW);
                kill_timer(ctx, hwnd, TIMER_LEAVE);
                with_tip(ctx, hwnd, |t| t.tool = None);
            }
            0
        }
        TTM_ADDTOOLA | TTM_ADDTOOLW => add_tool(ctx, memory, hwnd, at, wide),
        TTM_DELTOOLA | TTM_DELTOOLW => del_tool(ctx, memory, hwnd, at, wide),
        TTM_ENUMTOOLSA | TTM_ENUMTOOLSW => {
            if at == 0 {
                return 0;
            }
            match with_tip(ctx, hwnd, |t| t.tools.get(wparam as usize).cloned()) {
                Some(tool) => give_tool(ctx, memory, at, &tool, wide, true),
                None => 0,
            }
        }
        // TTM_GETCURRENTTOOL: the tool under the pointer at the last
        // relayed move, while its tip waits to show and after a click or
        // TTM_POP hid it too; none once the pointer left all tools or the
        // tooltip was made inactive (tip1266.c, tip1280.c, #1280). Without
        // a TTTOOLINFO 1 for a tool, a 32-bit program's a pointer to the
        // tooltip's record of it (`tool_record`; tip1292.c, tip1310.c,
        // #1311).
        TTM_GETCURRENTTOOLA | TTM_GETCURRENTTOOLW => {
            let Some((index, tool)) = with_tip(ctx, hwnd, |t| t.tool.and_then(|i| Some((i, t.tools.get(i)?.clone())))) else { return 0 };
            if at != 0 {
                give_tool(ctx, memory, at, &tool, wide, true)
            } else if memory.ptr_size() == 8 {
                1
            } else {
                tool_record(ctx, memory, hwnd, index)
            }
        }
        TTM_GETTOOLINFOA | TTM_GETTOOLINFOW => match named(ctx, memory, hwnd, at, wide, wide) {
            Some((index, _)) => {
                let tool = with_tip(ctx, hwnd, |t| t.tools[index].clone());
                give_tool(ctx, memory, at, &tool, wide, false)
            }
            None => 0,
        },
        // TTM_SETTOOLINFO: a W TTTOOLINFO's bytes past its cbSize leave
        // the tool's as they are; an A one's lParam taken past V1, a
        // string with TTF_ANSI_STRING. The text's copy is a new one.
        TTM_SETTOOLINFOA | TTM_SETTOOLINFOW => {
            let Some((index, _)) = named(ctx, memory, hwnd, at, wide, wide) else { return 0 };
            let tool = with_tip(ctx, hwnd, |t| t.tools[index].clone());
            let (_, mut info) = read_tool(memory, at, wide, Some(&tool));
            if !wide && matches!(info.text, TipText::Units(_)) {
                info.flags |= TTF_ANSI_STRING;
            }
            let current = with_tip(ctx, hwnd, |t| {
                t.drop_copy(index);
                info.copy = 0;
                t.tools[index] = info;
                t.current
            });
            // (The new copy made while the old one is held: another
            // pointer.)
            text_copy(ctx, memory, hwnd, index);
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
        // TTM_GETTEXT: no tool (or a W TTTOOLINFO past the largest size)
        // gives an empty text (tip1292.c, #1292).
        TTM_GETTEXTA | TTM_GETTEXTW => {
            if at == 0 {
                return 0;
            }
            // (lpszText's buffer whole.)
            let buffer = View::new_at(memory, &TOOLINFO, at).get(memory, TI_TEXT);
            let Some((index, _)) = named(ctx, memory, hwnd, at, wide, wide) else {
                if buffer != 0 {
                    write_text(memory, buffer, &[], wide);
                }
                return 0;
            };
            if buffer == 0 || with_tip(ctx, hwnd, |t| t.tools[index].text == TipText::None) {
                return 0;
            }
            let text = tip_text(ctx, memory, hwnd, index);
            write_text(memory, buffer, &text, wide);
            0
        }
        TTM_UPDATETIPTEXTA | TTM_UPDATETIPTEXTW => {
            let Some((index, info)) = named(ctx, memory, hwnd, at, wide, wide) else { return 0 };
            let (current, active, tracking) = with_tip(ctx, hwnd, |t| {
                t.drop_copy(index);
                let tool = &mut t.tools[index];
                tool.hinst = info.hinst;
                tool.text = info.text.clone();
                (t.current, t.active, t.tracking)
            });
            text_copy(ctx, memory, hwnd, index);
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
            if let Some((index, info)) = named(ctx, memory, hwnd, at, wide, wide) {
                with_tip(ctx, hwnd, |t| t.tools[index].rect = info.rect);
            }
            0
        }
        TTM_GETTOOLCOUNT => with_tip(ctx, hwnd, |t| t.tools.len() as u32),
        // TTM_HITTEST: its TTTOOLINFO's size not checked (tip1292.c, run
        // 50901900965, #1292). The tool is given back whatever the size,
        // with the tool's own cbSize (a control's own tool the largest
        // size); lParam only with a size of exactly V2 (or, in version
        // 6, V3). Version 6's A message gives the whole TTTOOLINFOA,
        // cbSize V3; version 5's never lParam. The W message points
        // lpszText at the tooltip's own copy of a string, the program's
        // buffer left alone; the A one copies it into the buffer, if there
        // is one (tip1310.c, run 50978874038, #1310: "hitW buffer 1 own
        // W'wide'; again 1 own(same) W'wide'; NULL 1 own(same) W'wide'",
        // "hitA buffer 1 buffer A'wide'; NULL 1 NULL").
        TTM_HITTESTA | TTM_HITTESTW => {
            if at == 0 {
                return 0;
            }
            let view = View::new_at(memory, &HITTESTINFO, at);
            let (target, x, y, ti) = (view.get32(memory, 0), view.get32(memory, 1) as i32, view.get32(memory, 2) as i32, view.at_whole(4));
            let Some(index) = hit_test(ctx, memory, hwnd, target, x, y) else { return 0 };
            let x64 = memory.ptr_size() == 8;
            let themed = ctx.shared.borrow().uxtheme.themed;
            let given = size_of(memory, ti);
            let tool = with_tip(ctx, hwnd, |t| t.tools[index].clone());
            let own = if tool.size == 0 { max_size(ctx, x64) } else { tool.size };
            let (size, lparam_too) = match (wide, themed) {
                (true, _) => (own, given == v2_size(x64) || (themed && given == v3_size(x64))),
                (false, false) => (own, false),
                (false, true) => (v3_size(x64), true),
            };
            let copy = wide.then(|| text_copy(ctx, memory, hwnd, index));
            write_tool(memory, ti, &tool, wide, true, lparam_too, copy);
            let view = View::new_at(memory, &TOOLINFO, ti);
            view.set(memory, TI_SIZE, size);
            if wide && themed && given == v3_size(x64) {
                view.set_wide(memory, TI_RESERVED, tool.reserved);
            }
            1
        }
        TTM_RELAYEVENT => {
            if at != 0 {
                let view = View::new_at(memory, &crate::win32::x64::MSG, at);
                let (from, message, l) = (view.get32(memory, 0), view.get32(memory, 1), view.get32(memory, 3));
                relay(ctx, memory, hwnd, from, message, l);
            }
            0
        }
        TTM_WINDOWFROMPOINT => {
            if at == 0 {
                return 0;
            }
            let (x, y) = (memory.read_u32_at(at).unwrap_or(0) as i32, memory.read_u32_at(at + 4).unwrap_or(0) as i32);
            window_from_point(ctx, memory, x, y)
        }
        // TTM_TRACKACTIVATE: 1 whatever it did; a TTTOOLINFO past the
        // largest size shows nothing (tip1292.c, #1292). TRUE turns
        // tracking on, with the tool it names if there is one (none past
        // the largest size, nor one that is not there), so it does
        // nothing more until FALSE (with any tool, or none); TRUE with
        // no TTTOOLINFO, or to an inactive tooltip, nothing. Windows
        // Server 2025 and 2022, comctl32 versions 5 and 6 (tip1310.c,
        // run 50978874038, #1311): "on5 on6 off6: [show 5] on5->1
        // shown 25; on6->1 shown 25; [pop 5] off6->1 hidden", "onX on5
        // offN on5: onX->1 hidden; on5->1 hidden; offN->1 hidden; [show
        // 5] on5->1 shown", "onN on5: onN->1 hidden; [show 5] on5->1
        // shown".
        TTM_TRACKACTIVATE => {
            if wparam != 0 {
                if at == 0 || with_tip(ctx, hwnd, |t| t.tracking || !t.active) {
                    return 1;
                }
                let index = named(ctx, memory, hwnd, at, false, true).map(|(index, _)| index);
                with_tip(ctx, hwnd, |t| {
                    t.track_tool = index;
                    t.tracking = true;
                });
                if index.is_some() {
                    show(ctx, memory, hwnd, true);
                }
            } else {
                track_hide(ctx, memory, hwnd);
                with_tip(ctx, hwnd, |t| {
                    t.tracking = false;
                    t.track_tool = None;
                });
            }
            1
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
            if let Some(rect) = (at != 0).then(|| crate::win32::gdi::read_rect_at(memory, at)).flatten() {
                with_tip(ctx, hwnd, |t| t.margin = rect);
            }
            0
        }
        TTM_GETMARGIN => {
            if at != 0 {
                let margin = with_tip(ctx, hwnd, |t| t.margin);
                let _ = crate::win32::gdi::write_rect_at(memory, at, margin);
            }
            0
        }
        TTM_POP => {
            hide(ctx, memory, hwnd);
            0
        }
        // TTM_POPUP: the tip of the tool under the pointer, at once.
        TTM_POPUP => {
            let now = check_tool(ctx, memory, hwnd, false);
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
            if at == 0 || size_of(memory, at) < v1_size(memory.ptr_size() == 8) || named(ctx, memory, hwnd, at, false, false).is_none() {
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
            let Some(mut rect) = (at != 0).then(|| crate::win32::gdi::read_rect_at(memory, at)).flatten() else { return 0 };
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
            let _ = crate::win32::gdi::write_rect_at(memory, at, rect);
            1
        }
        // (A title above 4 GiB whose low half is under 0x10000 is a
        // string, no number.)
        TTM_SETTITLEA | TTM_SETTITLEW => {
            let title = if at < 0x10000 {
                Vec::new()
            } else if wide {
                unicode::read_wstr_at(memory, at)
            } else {
                unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, at))
            };
            with_tip(ctx, hwnd, |t| {
                t.title = title;
                t.title_icon = wparam;
            });
            1
        }
        // TTM_GETTITLE(0, TTGETTITLE { dwSize, uTitleBitmap, cch, pszTitle }).
        TTM_GETTITLE => {
            if at == 0 {
                return 0;
            }
            let layout = Layout::new(&[F::D, F::D, F::D, F::P]);
            let view = View::new_at(memory, &layout, at);
            let (title, icon) = with_tip(ctx, hwnd, |t| (t.title.clone(), t.title_icon));
            view.set(memory, 1, icon);
            // (pszTitle whole.)
            let (cch, buffer) = (view.get32(memory, 2) as usize, view.get(memory, 3));
            if buffer != 0 && cch > 0 {
                let n = title.len().min(cch - 1);
                unicode::write_wide_at(memory, buffer, &title[..n], true);
            }
            0
        }
        0x0400..=0x04FF => 0,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}
