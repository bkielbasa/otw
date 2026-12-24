//! The frame's sizes, one source for GetSystemMetrics, the frames OTW
//! draws and hit-tests, AdjustWindowRect(Ex), WM_NCCALCSIZE's default,
//! the menu bar, the scroll bars and WM_GETMINMAXINFO's defaults: what
//! SPI_SETNONCLIENTMETRICS kept (`KeptParameters`), else Windows' own
//! (#883, #896). As measured on Windows Server 2025 and 2022
//! (`scripts/windows-oracle/ncm1538.c`, runs 51284016073 and 51284817955,
//! kept as `testdata/ncm1538-windows.txt`), from NONCLIENTMETRICS as
//! held (`held_nonclient_sizes`):
//!
//! - SM_CXVSCROLL and SM_CYHSCROLL are iScrollWidth (a bar's thickness),
//!   SM_CYVSCROLL, SM_CXHSCROLL, SM_CYVTHUMB and SM_CXHTHUMB iScrollHeight
//!   (an arrow's length).
//! - SM_CYCAPTION is iCaptionHeight + 1, SM_CXSIZE x SM_CYSIZE
//!   iCaptionWidth x iCaptionHeight; SM_CYSMCAPTION iSmCaptionHeight + 1
//!   and SM_CXSMSIZE and SM_CYSMSIZE both iSmCaptionHeight (its width is
//!   not looked at); SM_CYMENU iMenuHeight + 1, SM_CXMENUSIZE x
//!   SM_CYMENUSIZE iMenuWidth x iMenuHeight.
//! - SM_CXFRAME is iBorderWidth + 3, SM_CXPADDEDBORDER iPaddedBorderWidth:
//!   a captioned or sizing frame is their sum (8 with Windows' 1 and 4), a
//!   sizing one without a caption one less; a captioned frame that does
//!   not size is the dialog frame (3) when the padded border is 0.
//!   SM_CXBORDER, SM_CXDLGFRAME and SM_CXEDGE do not change.
//! - SM_CYMIN and SM_CYMINTRACK are SM_CYCAPTION and two frames;
//!   SM_CXMAXTRACK, SM_CXMAXIMIZED and the rest take the frames;
//!   SM_CYMINIMIZED is iCaptionHeight + 6.
//! - SM_CXMIN and SM_CXMINTRACK, 136 before any SET, are after one three
//!   times the iCaptionWidth the program gave (before it was held), the
//!   caption's height, two frames and 32 (178 with Windows' own metrics
//!   set again).
//! - The fonts raise the heights (each at least its font's height and 2),
//!   SM_CXMIN takes the caption font's letters' width and SM_CXMENUCHECK
//!   follows the menu font (#1580, `fontmetrics`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::dpi;

/// The frame's sizes (above). `Default`: Windows' own, as before any
/// SPI_SETNONCLIENTMETRICS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameMetrics {
    /// iBorderWidth.
    pub border: i32,
    /// iScrollWidth (a bar's thickness) and iScrollHeight (an arrow's
    /// length).
    pub scroll: (i32, i32),
    /// iCaptionWidth and iCaptionHeight: a caption button.
    pub caption_button: (i32, i32),
    /// iSmCaptionHeight: a tool window's caption button, as wide.
    pub small_height: i32,
    /// iMenuWidth and iMenuHeight: a menu bar's buttons and a row of it.
    pub menu_button: (i32, i32),
    /// iPaddedBorderWidth.
    pub padded: i32,
    /// The iCaptionWidth the program gave, before it was held; None: no
    /// SET yet (SM_CXMIN).
    pub asked_caption_width: Option<i32>,
    /// The caption, small caption and menu fonts as measured (#1580).
    pub fonts: [FontMeasure; 3],
    /// The DPI the sizes are for (#23): 96, or the system DPI of a DPI
    /// aware process (`at_dpi`).
    pub dpi: u32,
}

impl Default for FrameMetrics {
    fn default() -> Self {
        Self {
            border: 1,
            scroll: (SCROLL_SIZE, SCROLL_SIZE),
            caption_button: CAPTION_BUTTON,
            small_height: SMALL_CAPTION_BUTTON.1,
            menu_button: (MENU_BUTTON, MENU_BUTTON),
            padded: PADDED_BORDER,
            asked_caption_width: None,
            fonts: [SYSTEM_FONT_MEASURE; 3],
            dpi: dpi::BASE_DPI,
        }
    }
}

impl FrameMetrics {
    /// Windows' own sizes at `dpi`, as GetSystemMetricsForDpi and
    /// SystemParametersInfoForDpi give them (dpi23.c, Server 2025 and
    /// 2022): each scaled by MulDiv, the caption's buttons 1.65 times as
    /// wide as high (`caption_width_of`), the fonts' measures scaled too.
    pub fn at_dpi(dpi: u32) -> Self {
        let own = Self::default();
        if dpi == dpi::BASE_DPI || dpi == 0 {
            return own;
        }
        let s = |value: i32| dpi::scale(value, dpi);
        let caption = s(own.caption_button.1);
        let font = FontMeasure { height: s(SYSTEM_FONT_MEASURE.height), leading: 0, letter_width: s(SYSTEM_FONT_MEASURE.letter_width), bold: false };
        Self {
            border: s(own.border),
            scroll: (s(own.scroll.0), s(own.scroll.1)),
            caption_button: (caption_width_of(caption), caption),
            small_height: s(own.small_height),
            menu_button: (s(own.menu_button.0), s(own.menu_button.1)),
            padded: s(own.padded),
            asked_caption_width: None,
            fonts: [font; 3],
            dpi,
        }
    }

    /// The sizes of a NONCLIENTMETRICSA as SPI_SETNONCLIENTMETRICS held
    /// it (344 bytes), the caption width given `asked`, its caption, small
    /// caption and menu fonts measured `fonts`.
    pub fn from_nonclient(ansi: &[u8], asked: i32, fonts: [FontMeasure; 3]) -> Self {
        let at = |i: usize| ansi.get(i..i + 4).map_or(0, |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        Self {
            border: at(4),
            scroll: (at(8), at(12)),
            caption_button: (at(16), at(20)),
            small_height: at(88),
            menu_button: (at(152), at(156)),
            padded: at(340),
            asked_caption_width: Some(asked),
            fonts,
            dpi: dpi::BASE_DPI,
        }
    }

    /// The caption's icon at its DPI: SM_CXSMICON's size (16 at 96, #1772).
    pub fn caption_icon(&self) -> i32 {
        dpi::scale(CAPTION_ICON, self.dpi)
    }

    /// The room the caption's icon takes: the icon and 3 beside it, at its
    /// DPI (`CAPTION_ICON_WIDTH` at 96), where the title starts and the
    /// system menu's hit test ends.
    pub fn caption_icon_width(&self) -> i32 {
        self.caption_icon() + dpi::scale(CAPTION_ICON_WIDTH - CAPTION_ICON, self.dpi)
    }

    /// The face OTW draws a caption's title in, a tool window's in the
    /// small caption font's (#1580).
    pub fn caption_face(&self, ex_style: u32) -> &'static crate::win32::gfx::FontFace {
        face_for(self.fonts[if ex_style & WS_EX_TOOLWINDOW != 0 { 1 } else { 0 }])
    }

    /// The face OTW draws the menu bar in: the menu font's (#1580).
    pub fn menu_face(&self) -> &'static crate::win32::gfx::FontFace {
        face_for(self.fonts[2])
    }

    /// SM_CXMENUCHECK and SM_CYMENUCHECK: the menu font's (#1580).
    pub fn menu_check(&self) -> i32 {
        menu_check_of(self.fonts[2])
    }

    /// SM_CYCAPTION.
    pub fn caption(&self) -> i32 {
        self.caption_button.1 + 1
    }

    /// SM_CYSMCAPTION.
    pub fn small_caption(&self) -> i32 {
        self.small_height + 1
    }

    /// A caption's height for a window of `ex_style`: a tool window's is
    /// the small one.
    pub fn caption_for(&self, ex_style: u32) -> i32 {
        if ex_style & WS_EX_TOOLWINDOW != 0 {
            self.small_caption()
        } else {
            self.caption()
        }
    }

    /// SM_CXSMSIZE and SM_CYSMSIZE.
    pub fn small_button(&self) -> (i32, i32) {
        (self.small_height, self.small_height)
    }

    /// SM_CYMENU: one row of a menu bar and the line under it.
    pub fn menu(&self) -> i32 {
        self.menu_button.1 + 1
    }

    /// A menu bar's row beyond the first (SM_CYMENUSIZE).
    pub fn menu_row(&self) -> i32 {
        self.menu_button.1
    }

    /// SM_CXFRAME (SM_CXSIZEFRAME).
    pub fn size_frame(&self) -> i32 {
        self.border + 3
    }

    /// A captioned window's frame: SM_CXFRAME + SM_CXPADDEDBORDER.
    pub fn system_frame(&self) -> i32 {
        self.size_frame() + self.padded
    }

    /// A scroll bar's thickness (SM_CXVSCROLL, SM_CYHSCROLL).
    pub fn scroll_width(&self) -> i32 {
        self.scroll.0
    }

    /// A scroll bar's arrow's length (SM_CYVSCROLL, SM_CXHSCROLL).
    pub fn scroll_arrow(&self) -> i32 {
        self.scroll.1
    }

    /// Frame width for a style (#896, Windows Server 2022 and 2025, run
    /// 50521084241): a caption's frame is the system frame (8) whatever
    /// its other bits, a tool window's and a dialog's too (but the dialog
    /// frame, 3, for one that does not size when the padded border is 0,
    /// #1538); a sizing frame without a caption one less (7), but for
    /// WS_BORDER, WS_DLGFRAME or WS_EX_DLGMODALFRAME with it (8); then a
    /// dialog frame (3) and a thin border (1).
    pub fn frame_width(&self, style: u32, ex_style: u32) -> i32 {
        let dialog = style & WS_DLGFRAME != 0 || ex_style & WS_EX_DLGMODALFRAME != 0;
        if style & WS_CAPTION == WS_CAPTION {
            if style & WS_THICKFRAME == 0 && self.padded == 0 {
                FIXED_FRAME
            } else {
                self.system_frame()
            }
        } else if style & WS_THICKFRAME != 0 {
            self.system_frame() - 1 + (dialog || style & WS_BORDER != 0) as i32
        } else if dialog {
            FIXED_FRAME
        } else if style & WS_BORDER != 0 {
            1
        } else {
            0
        }
    }

    /// SM_CXMIN and SM_CYMIN (SM_CXMINTRACK, SM_CYMINTRACK): a caption
    /// over a client area 120 wide and nothing high, 136 x 39; after a
    /// SET the width is three times the caption width given, the
    /// caption's height, two frames and four times the caption font's
    /// letters' average width and 4 (32 for Segoe UI 9; #1580).
    pub fn min_track(&self) -> (i32, i32) {
        let frames = 2 * self.system_frame();
        let width = match self.asked_caption_width {
            None => 120 + frames,
            Some(asked) => 3 * asked + self.caption_button.1 + frames + 4 * self.fonts[0].letter_width + 4,
        };
        (width, self.caption() + frames)
    }

    /// GetSystemMetrics(`index`) on a screen `sw` x `sh` whose work area
    /// is the screen above OTW's taskbar.
    pub fn system_metric(&self, index: u32, sw: i32, sh: i32) -> i32 {
        self.system_metric_in(index, (sw, sh), Rect::new(0, 0, sw, sh - taskbar_height()))
    }

    /// GetSystemMetrics(`index`) on a screen `sw` x `sh` with the work
    /// area `work` (`work_area`). SM_CXFULLSCREEN, SM_CYFULLSCREEN,
    /// SM_CXMAXIMIZED and SM_CYMAXIMIZED follow it, as Windows has them
    /// after SPI_SETWORKAREA or an app bar (ncm1538.c round r1583, #1590:
    /// 10 0 1024 680 on a screen of 1024 x 768 gives 1030 x 696 and 657):
    /// a maximized window's size is the work area's and two frames, the
    /// full-screen client the work area's less SM_CYCAPTION.
    pub fn system_metric_in(&self, index: u32, (sw, sh): (i32, i32), work: Rect) -> i32 {
        let frame = self.system_frame();
        // At another DPI than 96 (#23, dpi23.c): the icons and cursors,
        // and what Windows measured where no rule fits.
        if self.dpi != dpi::BASE_DPI {
            match index {
                11 | 12 => return dpi::scale(32, self.dpi),
                13 | 14 => return dpi::cursor_size(self.dpi),
                49 | 50 => return dpi::scale(CAPTION_ICON, self.dpi),
                28 | 34 if self.asked_caption_width.is_none() => {
                    return dpi::measured(index, self.dpi).unwrap_or_else(|| dpi::scale(120, self.dpi) + 2 * frame);
                }
                71 | 72 => return dpi::measured(index, self.dpi).unwrap_or_else(|| self.menu_check()),
                _ => {}
            }
        }
        match index {
            0 => sw,
            1 => sh,
            2 | 3 => self.scroll_width(),
            9 | 10 | 20 | 21 => self.scroll_arrow(),
            4 => self.caption(),
            5 | 6 => 1,
            7 | 8 => FIXED_FRAME,
            11 | 12 | 13 | 14 => 32,
            15 => self.menu(),
            16 => work.width(),
            17 => work.height() - self.caption(),
            19 => 1,
            // The least a window is (#925).
            28 | 34 => self.min_track().0,
            29 | 35 => self.min_track().1,
            30 => self.caption_button.0,
            31 => self.caption_button.1,
            32 | 33 => self.size_frame(),
            36 | 37 => 4,
            38 | 39 => 75,
            43 => 3,
            45 | 46 => 2,
            // (14 with the least caption, 17 high: spi1590.c round
            // `fonts`, #1580.)
            49 | 50 => if self.caption_button.1 <= 17 { 14 } else { CAPTION_ICON },
            51 => self.small_caption(),
            52 | 53 => self.small_height,
            54 => self.menu_button.0,
            55 => self.menu_button.1,
            // A minimized window's size (160 x 28 on Windows, #896).
            57 => 160,
            58 => self.caption_button.1 + 6,
            // SM_CXFOCUSBORDER, SM_CYFOCUSBORDER.
            83 | 84 => 1,
            59 => max_track_metric((sw, sh), frame).0,
            60 => max_track_metric((sw, sh), frame).1,
            // A maximized window: the work area and its frames (1040 x 736
            // of Windows' 1024 x 768 with a taskbar 48 high).
            61 => work.width() + 2 * frame,
            62 => work.height() + 2 * frame,
            68 => DRAG_WIDTH,
            69 => DRAG_HEIGHT,
            71 | 72 => self.menu_check(),
            // The virtual screen (all monitors: the one): Firefox takes the
            // part of it no window covers for where its windows show, and with
            // none stops drawing them as hidden.
            78 => sw,
            79 => sh,
            // Monitors; all of the same colour format.
            80 | 81 => 1,
            92 => self.padded,
            _ => 0,
        }
    }

    /// The non-client insets AdjustWindowRectEx adds for a style (one
    /// row of menu bar with `menu`).
    pub fn nc_insets_for(&self, style: u32, ex_style: u32, menu: bool) -> (i32, i32, i32, i32) {
        let frame = self.frame_width(style, ex_style);
        let mut insets = (frame, frame, frame, frame);
        if style & WS_CAPTION == WS_CAPTION {
            insets.1 += self.caption_for(ex_style);
        }
        if menu {
            insets.1 += self.menu();
        }
        let edge = edge_width(style, ex_style);
        insets.0 += edge;
        insets.1 += edge;
        insets.2 += edge;
        insets.3 += edge;
        if style & WS_VSCROLL != 0 {
            // (At the left of a mirrored window, #811, or one with
            // WS_EX_LEFTSCROLLBAR, #1038.)
            if rtl::scroll_bar_left(ex_style) {
                insets.0 += self.scroll_width();
            } else {
                insets.2 += self.scroll_width();
            }
        }
        if style & WS_HSCROLL != 0 {
            insets.3 += self.scroll_width();
        }
        insets
    }
}

/// The session's frame sizes now: what SPI_SETNONCLIENTMETRICS kept, else
/// Windows' own at the process's DPI (#23: the system DPI for a DPI aware
/// process, 96 for an unaware one).
pub fn frame_metrics(gui: &GuiState) -> FrameMetrics {
    gui.ext.find::<KeptParameters>().filter(|kept| kept.nonclient.is_some()).map_or_else(|| FrameMetrics::at_dpi(dpi::process(gui).dpi()), |kept| kept.frame)
}

/// GetSystemMetricsForDpi(`index`, `dpi`) (and GetSystemMetrics at the
/// calling thread's DPI): the metrics Windows scales at `dpi`, the others
/// (the screen's, the work area's, a minimized or maximized window's) the
/// session's (dpi23.c).
pub fn system_metric_for_dpi(gui: &GuiState, index: u32, dpi: u32) -> i32 {
    let (sw, sh) = gui.screen;
    let own = frame_metrics(gui);
    let metrics = if dpi == own.dpi || !dpi::scaled_metric(index) { own } else { FrameMetrics::at_dpi(dpi) };
    match index {
        // (SM_CXICONSPACING, SM_CYICONSPACING: the icon metrics as a
        // program set them, #1201.)
        38 | 39 if dpi == own.dpi => {
            let spacing = icon_metrics(gui).spacing;
            if index == 38 { spacing.0 } else { spacing.1 }
        }
        38 | 39 => dpi::scale(75, dpi),
        index => metrics.system_metric_in(index, (sw, sh), work_area(gui)),
    }
}

/// AdjustWindowRectEx of the RECT at `va` with the frame's sizes
/// `metrics`: its answer. (`va` whole: a 64-bit program's RECT may be
/// above 4 GiB, #2019.)
pub fn adjust_window_rect_with(metrics: &FrameMetrics, memory: &mut dyn GuestMemory, va: u64, style: u32, menu: bool, ex: u32) -> u32 {
    let Some(rect) = gdi::read_rect_at(memory, va) else {
        return 0;
    };
    let (mut l, mut t, mut r, mut b) = metrics.nc_insets_for(style & !(WS_VSCROLL | WS_HSCROLL), ex, menu);
    if style & WS_CAPTION == WS_CAPTION && ex & (WS_EX_STATICEDGE | WS_EX_CLIENTEDGE) == WS_EX_STATICEDGE {
        // Windows' answer for a caption with a static edge is a pixel
        // short of the window it makes (7, 30, 7, 7 against a client area
        // at 8,31; #896, run 50521084241).
        (l, t, r, b) = (l - 1, t - 1, r - 1, b - 1);
    }
    let _ = gdi::write_rect_at(memory, va, Rect::new(rect.left - l, rect.top - t, rect.right + r, rect.bottom + b));
    1
}

/// AdjustWindowRectExForDpi at a DPI not the process's: Windows' own
/// frame at `dpi` (dpi23.c).
pub fn adjust_window_rect_for_dpi(memory: &mut dyn GuestMemory, va: u64, style: u32, menu: bool, ex: u32, dpi: u32) -> u32 {
    adjust_window_rect_with(&FrameMetrics::at_dpi(dpi), memory, va, style, menu, ex)
}

/// How a window's placement follows new frame sizes (Windows Server 2025
/// and 2022, ncm1538.c): a window with a caption or a sizing frame keeps
/// its client area where it was, the frames' change taken on each side
/// and the caption's (SM_CYCAPTION's, a tool window's too) and its menu
/// bar's on its top, so a window of the same client area is
/// placed at `(dx, dy, dw, dh)` from where it was. Any other keeps its
/// place; its client area changes with its scroll bars.
pub fn refit_delta(window: &GuestWindow, old: &FrameMetrics, new: &FrameMetrics) -> Option<(i32, i32, i32, i32)> {
    if !wide_frame(window.style) {
        return None;
    }
    let frame = new.frame_width(window.style, window.ex_style) - old.frame_width(window.style, window.ex_style);
    let mut top = frame;
    if window.style & WS_CAPTION == WS_CAPTION {
        top += new.caption() - old.caption();
    }
    if has_menu_bar(window) {
        top += new.menu() - old.menu();
    }
    Some((-frame, -frame, 2 * frame, top + frame))
}

/// How thick `hwnd`'s own scroll bars are (SM_CXVSCROLL as its metrics
/// say): the room a control keeps for them.
pub fn bar_width(ctx: &ApiContext, hwnd: u32) -> i32 {
    let shared = ctx.shared.borrow();
    shared.gui.window(hwnd).map_or_else(|| frame_metrics(&shared.gui).scroll_width(), |w| w.metrics.scroll_width())
}
