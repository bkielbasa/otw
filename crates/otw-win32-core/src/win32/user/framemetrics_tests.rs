//! #1538: GetSystemMetrics, AdjustWindowRectEx, the frames of the
//! windows there are and of those made afterwards, their menu bars and
//! scroll bars and WM_GETMINMAXINFO's defaults follow
//! SPI_SETNONCLIENTMETRICS as on Windows Server 2025
//! (`scripts/windows-oracle/ncm1538.c`, run 51284817955, kept as
//! `testdata/ncm1538-windows.txt`), replayed state by state.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::{
    kernel::pe::ImportName,
    win32::{
        nt6::testing::{Calls, Sparse},
        ApiContext,
    },
};

const ORACLE: &str = include_str!("../testdata/ncm1538-windows.txt");
pub(super) const DATA: u32 = 0x2000;
const PROC: u32 = 0x7000;
/// The child's: DefWindowProc, which answers its WM_NCCALCSIZE (#2804).
const KID_PROC: u32 = 0x7010;
const MENU: u32 = 0x500;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;

/// A state of the probe: its heading's tag and its lines.
struct State {
    tag: &'static str,
    lines: Vec<&'static str>,
}

fn states() -> Vec<State> {
    let mut out: Vec<State> = Vec::new();
    for line in ORACLE.lines() {
        if let Some(rest) = line.strip_prefix("== ") {
            let rest = rest.strip_prefix("vary ").unwrap_or(rest);
            out.push(State { tag: rest.split(' ').next().unwrap(), lines: Vec::new() });
        } else if let Some(state) = out.last_mut() {
            state.lines.push(line);
        }
    }
    out
}

impl State {
    fn line(&self, prefix: &str) -> Option<&'static str> {
        self.lines.iter().find_map(|l| l.trim_start().strip_prefix(prefix))
    }

    /// iBorderWidth, iScrollWidth, iScrollHeight, iCaptionWidth,
    /// iCaptionHeight, iSmCaptionWidth, iSmCaptionHeight, iMenuWidth,
    /// iMenuHeight, iPaddedBorderWidth and the five fonts' heights, as
    /// SPI_GETNONCLIENTMETRICS answered.
    fn ncm(&self) -> Vec<i32> {
        numbers(self.line("ncm ").unwrap())
    }
}

pub(super) fn numbers(text: &str) -> Vec<i32> {
    text.split(|c: char| !c.is_ascii_digit() && c != '-').filter_map(|word| word.parse().ok()).collect()
}

pub(super) fn call(ctx: &ApiContext, memory: &mut Calls, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

pub(super) fn context() -> (ApiContext, Calls) {
    let ctx = ApiContext { procs: std::rc::Rc::new([(KID_PROC, "DefWindowProcA".to_string())].into_iter().collect()), ..ApiContext::default() };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        for (name, wndproc, atom) in [("ncm1538", PROC, 0xC538), ("ncm1538kid", KID_PROC, 0xC539)] {
            shared.gui.classes.push(crate::win32::GuestClass { name: name.into(), wndproc, atom, ..Default::default() });
        }
        let item = |label: &&str| crate::win32::MenuItem { id: 1, text: label.encode_utf16().collect(), ..Default::default() };
        shared.gui.menus.insert(MENU, crate::win32::GuestMenu { items: ["&File", "&Edit"].iter().map(item).collect(), popup: false });
    }
    let mut memory = Calls::new(Sparse::new(4));
    // (The window procedure answers 1: WM_NCCREATE goes on.)
    memory.result = 1;
    (ctx, memory)
}

/// #1538: with Windows' own sizes nothing is other than it was: the
/// default FrameMetrics is the constants, and OTW's SPI_GETNONCLIENTMETRICS
/// is the runner's.
#[test]
fn the_default_metrics_are_the_frames_constants() {
    let own = FrameMetrics::default();
    assert_eq!(
        (own.caption(), own.small_caption(), own.menu(), own.menu_row(), own.size_frame(), own.system_frame(), own.scroll_width(), own.scroll_arrow()),
        (CAPTION_HEIGHT, CAPTION_HEIGHT, MENU_HEIGHT, MENU_BUTTON, SIZE_FRAME, SYSTEM_FRAME, SCROLL_SIZE, SCROLL_SIZE)
    );
    assert_eq!((own.caption_button, own.small_button(), own.min_track()), (CAPTION_BUTTON, SMALL_CAPTION_BUTTON, min_track_metric(SYSTEM_FRAME)));
    let ctx = ApiContext::default();
    let ansi = nonclient_metrics(&ctx.shared.borrow().gui);
    let runner = states().into_iter().find(|s| s.tag == "default").unwrap().ncm();
    let at = |i: usize| i32::from_le_bytes([ansi[i], ansi[i + 1], ansi[i + 2], ansi[i + 3]]);
    assert_eq!([4, 8, 12, 16, 20, 84, 88, 152, 156, 340].map(at).to_vec(), runner[..10].to_vec());
    assert_eq!(FrameMetrics::from_nonclient(&ansi, 36, [SYSTEM_FONT_MEASURE; 3]), FrameMetrics { asked_caption_width: Some(36), ..own });
}

/// #1772: a DPI aware window's caption icon is SM_CXSMICON at its DPI
/// (16, 20, 24), and the system menu's hit test ends where the title
/// starts: 3 beside the icon, scaled.
#[test]
fn the_caption_icon_and_its_hit_test_follow_the_windows_dpi() {
    for (dpi, icon) in [(96, 16), (120, 20), (144, 24)] {
        let metrics = FrameMetrics::at_dpi(dpi);
        assert_eq!(metrics.caption_icon(), icon);
        assert_eq!(metrics.caption_icon_width(), crate::win32::dpi::scale(CAPTION_ICON_WIDTH, dpi));
        let window = crate::win32::GuestWindow { hwnd: 0x40, style: WS_OVERLAPPEDWINDOW, width: 600, height: 400, visible: true, metrics, ..Default::default() };
        let frame = window.metrics.frame_width(window.style, window.ex_style);
        let y = frame + window.metrics.caption_button.1 / 2;
        let end = frame + window.metrics.caption_icon_width();
        assert_eq!(nc_hit_test(&window, end - 1, y), HTSYSMENU, "{dpi}");
        assert_eq!(nc_hit_test(&window, end, y), HTCAPTION, "{dpi}");
    }
}
