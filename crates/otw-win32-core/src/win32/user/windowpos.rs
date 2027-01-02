//! Window placement: the sizes a window is held to and SetWindowPos.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::owned_order;

/// The widest and tallest a window is: SetWindowPos and CreateWindowEx
/// clamp a size to 32767, as Windows (and Wine's `fixup_flags`) do. A
/// window's size was any i32 the program gave (#350).
pub const WINDOW_SIZE_LARGEST: i32 = 32767;

/// WM_WINDOWPOSCHANGED's flags: the ones the window was placed with,
/// SWP_NOMOVE and SWP_NOSIZE where it did not move or change size, and
/// SWP_NOCLIENTSIZE (0x800) and SWP_NOCLIENTMOVE (0x1000) where its
/// client area did not (#844: a child moved alone says 0x0805 for the
/// caller's SWP_NOZORDER, sized alone 0x1006, shown 0x1857; Windows
/// Server 2022 and 2025, run 50324295889).
pub fn changed_flags(flags: u32, moved: bool, sized: bool) -> u32 {
    const SWP_NOSIZE: u32 = 0x1;
    const SWP_NOMOVE: u32 = 0x2;
    const SWP_NOCLIENTSIZE: u32 = 0x800;
    const SWP_NOCLIENTMOVE: u32 = 0x1000;
    flags | if moved { 0 } else { SWP_NOMOVE | SWP_NOCLIENTMOVE } | if sized { 0 } else { SWP_NOSIZE | SWP_NOCLIENTSIZE }
}

/// ShowWindow's own WM_WINDOWPOSCHANGING flags (#844, run 50324295889;
/// #860, run 50366315121): SWP_NOSIZE | SWP_NOMOVE and SWP_SHOWWINDOW or
/// SWP_HIDEWINDOW. A child's also SWP_NOZORDER | SWP_NOACTIVATE (0x57,
/// 0x97), as those of a top-level window shown by SW_SHOWNOACTIVATE
/// (#2330). A top-level window's being shown and activated (`active`)
/// neither (0x43), shown without (SW_SHOWNA) SWP_NOACTIVATE (0x53);
/// being hidden neither when it is the active window (0x83), else both
/// (0x97). WM_WINDOWPOSCHANGED's are these with SWP_NOZORDER (unless
/// the activation changed its place among the windows) and 0x1800.
pub fn show_flags(child: bool, show: bool, active: bool) -> u32 {
    let quiet = match (child, show, active) {
        (true, _, _) | (false, false, false) => 0x14,
        (false, true, false) => 0x10,
        (false, _, true) => 0,
    };
    0x3 | if show { 0x40 } else { 0x80 } | quiet
}

/// The bits no header names that WM_WINDOWPOSCHANGED's flags have for a
/// top-level window shown (0x10001847) or hidden (0x20001897), by
/// ShowWindow, SetWindowPos or DestroyWindow; none for a child nor in
/// WM_WINDOWPOSCHANGING (#2330: Windows Server 2025 and 2022, vis2303.c,
/// run 51860926788).
pub(super) fn shown_bits(child: bool, show: bool) -> u32 {
    match (child, show) {
        (true, _) => 0,
        (false, true) => 0x1000_0000,
        (false, false) => 0x2000_0000,
    }
}

/// Another such bit: the active window, whose WS_VISIBLE WM_SETREDRAW
/// FALSE took, shown by ShowWindow (0x50001847, #2330, vis2303.c).
pub(super) const SHOWN_AGAIN: u32 = 0x4000_0000;

/// Whether a window gets its first WM_SIZE and WM_MOVE as it is made (a
/// WS_CHILD or WS_POPUP one) and not when ShowWindow first shows it (an
/// overlapped one). #860: run 50366315121.
pub fn sized_when_made(style: u32) -> bool {
    style & (WS_CHILD | WS_POPUP) != 0
}

// ── The least and the most a window is sized to (#925) ──────────────────
//
// Windows Server 2022 and 2025, windows-oracle run 50481905052 of
// scripts/windows-oracle/track925.c, kept as
// testdata/track925-windows.txt. A window with a sizing frame
// (WS_THICKFRAME) and one that is neither WS_POPUP nor WS_CHILD has its
// size held, whoever sizes it:
//
// * CreateWindowEx sends it WM_GETMINMAXINFO (after HCBT_CREATEWND,
//   before WM_NCCREATE, which still says the size asked for) and makes it
//   no larger than the ptMaxTrackSize and no smaller than the
//   ptMinTrackSize the window left there, nor than its two frames;
// * DefWindowProc's WM_WINDOWPOSCHANGING, for a placement with a size
//   (no SWP_NOSIZE), sends WM_GETMINMAXINFO and writes the held size into
//   the WINDOWPOS: no larger than ptMaxTrackSize, no smaller than
//   ptMinTrackSize nor than the least a window of its kind is
//   (`least_size`), the smallest winning. A window that answers
//   WM_WINDOWPOSCHANGING itself, and SWP_NOSENDCHANGING, get the size
//   asked for.
//
// A WS_POPUP or WS_CHILD window without a sizing frame, captioned or not,
// is sent no WM_GETMINMAXINFO and takes any size. The numbers are
// Windows' with its frame of 8 (7 without a caption), which OTW's frame
// is too since #896 (`frame_width`): 120 wide under a caption.

/// Whether a window of this style has its size held (above).
pub fn tracks_size(style: u32) -> bool {
    style & WS_THICKFRAME != 0 || style & (WS_POPUP | WS_CHILD) == 0
}

/// SM_CXMINTRACK and SM_CYMINTRACK (and SM_CXMIN, SM_CYMIN) where a
/// sizing frame is `system_frame` wide: a caption over a client area 120
/// wide and nothing high. 136 x 39 on Windows, whose frame is 8.
pub fn min_track_metric(system_frame: i32) -> (i32, i32) {
    (120 + 2 * system_frame, CAPTION_HEIGHT + 2 * system_frame)
}

/// SM_CXMAXTRACK and SM_CYMAXTRACK: the screen, two frames and 4 (1044 x
/// 788 on Windows' screen of 1024 x 768).
pub fn max_track_metric(screen: (i32, i32), system_frame: i32) -> (i32, i32) {
    (screen.0 + 2 * system_frame + 4, screen.1 + 2 * system_frame + 4)
}

/// Whether Windows counts the window as captioned for its least size:
/// either bit of WS_CAPTION (a WS_POPUP | WS_THICKFRAME | WS_BORDER one
/// is held to 136 x 39 like a WS_OVERLAPPEDWINDOW one), and any window
/// that is neither WS_POPUP nor WS_CHILD, which Windows gives a caption.
pub(super) fn track_captioned(style: u32) -> bool {
    style & WS_CAPTION != 0 || style & (WS_POPUP | WS_CHILD) == 0
}

/// The ptMinTrackSize WM_GETMINMAXINFO is given: the system's for a
/// captioned window, a tool window's and an uncaptioned one's two frames
/// (16 x 16 and 14 x 14 on Windows), 2 x 2 without a frame (#896: a
/// WS_POPUP window maximized). `frame` is the window's own; `metrics`
/// the frame's sizes (SM_CXMINTRACK, #1538).
pub fn given_min_track(style: u32, ex_style: u32, metrics: &FrameMetrics, frame: i32) -> (i32, i32) {
    if track_captioned(style) && ex_style & WS_EX_TOOLWINDOW == 0 {
        metrics.min_track()
    } else {
        (2 * frame.max(1), 2 * frame.max(1))
    }
}

/// The least DefWindowProc's WM_WINDOWPOSCHANGING leaves a window,
/// whatever smaller ptMinTrackSize it answered: the system's minimum
/// under a caption; a tool window's caption with its small close button
/// when it has a system menu (42 x 39 on Windows, 20 x 39 without);
/// two frames without a caption (14 x 14).
pub fn least_size(style: u32, ex_style: u32, metrics: &FrameMetrics, frame: i32) -> (i32, i32) {
    let system_frame = metrics.system_frame();
    if !track_captioned(style) {
        (2 * frame, 2 * frame)
    } else if ex_style & WS_EX_TOOLWINDOW != 0 {
        let button = if style & WS_SYSMENU != 0 { metrics.small_button().0 } else { 0 };
        (2 * system_frame + 4 + button, metrics.caption() + 2 * system_frame)
    } else {
        metrics.min_track()
    }
}

/// A size held between the window's track sizes: no more than `max`, no
/// less than `min` nor `least` (the smallest wins over the largest: a
/// window that says 500 x 400 at least and 150 x 120 at most is 500 x
/// 400).
pub fn held_size(size: (i32, i32), min: (i32, i32), max: (i32, i32), least: (i32, i32)) -> (i32, i32) {
    (size.0.min(max.0).max(min.0.max(least.0)), size.1.min(max.1).max(min.1.max(least.1)))
}

/// WM_GETMINMAXINFO sent to a window whose size is held: the
/// ptMinTrackSize and ptMaxTrackSize it leaves in the MINMAXINFO, which
/// it is given filled in (the size and place it would be maximized to:
/// the screen, or its parent's client area, and its two frames; the
/// track sizes of `given_min_track` and SM_CXMAXTRACK). None: a window
/// that is not held (it is sent nothing).
pub fn ask_min_max(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> Option<((i32, i32), (i32, i32))> {
    let style = ctx.shared.borrow().gui.window(hwnd)?.style;
    if !tracks_size(style) {
        return None;
    }
    let info = min_max_info(ctx, memory, hwnd)?;
    Some((info.min_track, info.max_track))
}

/// What a window left in the MINMAXINFO of a WM_GETMINMAXINFO.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MinMaxInfo {
    pub max_size: (i32, i32),
    pub max_position: (i32, i32),
    pub min_track: (i32, i32),
    pub max_track: (i32, i32),
}

/// WM_GETMINMAXINFO sent to any window, held or not (maximizing asks
/// every window, a WS_POPUP one too: #954, run 50496517569), filled in
/// as `ask_min_max` says. None: no such window.
pub fn min_max_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> Option<MinMaxInfo> {
    let (style, ex_style, area, screen, metrics) = {
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(hwnd)?;
        let area = if window.style & WS_CHILD != 0 { shared.gui.window(window.parent).map_or(shared.gui.screen, client_size) } else { shared.gui.screen };
        (window.style, window.ex_style, area, shared.gui.screen, window.metrics)
    };
    let frame = metrics.frame_width(style, ex_style);
    let min = given_min_track(style, ex_style, &metrics, frame);
    let max = max_track_metric(screen, metrics.system_frame());
    // MINMAXINFO: ptReserved, ptMaxSize, ptMaxPosition, ptMinTrackSize,
    // ptMaxTrackSize; the same in both layouts.
    let given = [0, 0, area.0 + 2 * frame, area.1 + 2 * frame, -frame, -frame, min.0, min.1, max.0, max.1];
    let info = scratch(ctx, 40);
    let left: Vec<i32> = if info == 0 {
        given.to_vec()
    } else {
        let _ = memory.write_bytes(info, &given.iter().flat_map(|v: &i32| v.to_le_bytes()).collect::<Vec<u8>>());
        send(ctx, memory, hwnd, WM_GETMINMAXINFO, 0, info);
        let left = memory.read_bytes(info, 40).map_or(given.to_vec(), |bytes| bytes.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect());
        free_scratch(ctx, info);
        left
    };
    Some(MinMaxInfo { max_size: (left[2], left[3]), max_position: (left[4], left[5]), min_track: (left[6], left[7]), max_track: (left[8], left[9]) })
}

/// The track sizes a sizing loop holds the window between (#954: the
/// sizing drag and the keyboard's Size ask WM_GETMINMAXINFO once, after
/// WM_SYSCOMMAND, and hold the dragged edge so the window stays between
/// ptMinTrackSize and ptMaxTrackSize; never smaller than DefWindowProc
/// leaves a window, #925).
pub(super) fn sizing_track(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> ((i32, i32), (i32, i32)) {
    let least = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), least_size_of);
    match ask_min_max(ctx, memory, hwnd) {
        Some((min, max)) => ((min.0.max(least.0), min.1.max(least.1)), max),
        None => (least, (i32::MAX / 4, i32::MAX / 4)),
    }
}

/// SetCapture: the mouse goes to `hwnd` (none: ReleaseCapture), and the
/// window that had it is told, WM_CAPTURECHANGED with the new holder in
/// lParam, once the capture has moved: also a window that takes it again
/// (lParam itself). Windows Server 2022 and 2025, #940
/// (scripts/windows-oracle/user940.c, run 50496517569,
/// testdata/user940-windows.txt). The window that had it.
pub fn set_capture(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let previous = core::mem::replace(&mut ctx.shared.borrow_mut().gui.capture, hwnd);
    if previous != 0 && is_window(ctx, previous) {
        send(ctx, memory, previous, WM_CAPTURECHANGED, 0, hwnd);
    }
    previous
}

/// The least a window can be dragged to, without asking it: what
/// `least_size` says of its styles.
pub fn least_size_of(window: &GuestWindow) -> (i32, i32) {
    least_size(window.style, window.ex_style, &window.metrics, window.metrics.frame_width(window.style, window.ex_style))
}

pub fn set_window_pos(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    after: u32,
    x: i32,
    y: i32,
    cx: i32,
    cy: i32,
    flags: u32,
) -> bool {
    let frame = ctx.shared.borrow().gui.window(hwnd).map(nc_insets);
    set_window_pos_framed(ctx, memory, hwnd, after, (x, y, cx, cy), flags, frame)
}

/// Top-level window `hwnd` of this process goes last in the Z order: it
/// became the desktop's shell window (#2393).
pub fn put_last(gui: &mut GuiState, hwnd: u32) {
    let Some(index) = gui.windows.iter().position(|w| w.hwnd == hwnd) else { return };
    let mut window = gui.windows.remove(index);
    crate::win32::zorder::to_bottom(hwnd);
    crate::win32::zorder::set_lowered(&mut window, true);
    let position = gui.windows.iter().position(|w| w.style & WS_CHILD == 0).unwrap_or(0);
    gui.windows.insert(position, window);
}

/// SetWindowPos of a window whose frame was `frame_before` (`nc_insets`)
/// before what the caller just changed of it: SetMenu, which gives the
/// window its menu and then places it, says a client area that moved
/// (#924).
pub fn set_window_pos_framed(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    after: u32,
    rect: (i32, i32, i32, i32),
    flags: u32,
    insets_before: Option<(i32, i32, i32, i32)>,
) -> bool {
    let prior = prior(ctx, hwnd);
    let Some(placement) = begin_placing(ctx, memory, hwnd, after, rect, flags, insets_before, prior) else {
        return false;
    };
    let mut placements = [placement];
    redraw(ctx, &mut placements);
    finish_placing(ctx, memory, &mut placements[0]);
    erase_parents(ctx, memory, &placements);
    end_placing(ctx, memory, &placements[0]);
    true
}

/// EndDeferWindowPos of DeferWindowPos' `entries` (hwnd, after, x, y,
/// cx, cy, flags): the windows are placed together, as Windows does
/// (wp2151.c's DeferWindowPos cases, Windows Server 2022 and 2025, run
/// 51794875330, #2167): WM_WINDOWPOSCHANGING to each, then all of them
/// placed and what each keeps of its bits worked out together
/// (`keptbits::placed_together`), their parents erased once, then
/// WM_WINDOWPOSCHANGED to each. (Windows sends a window's WM_NCCALCSIZE
/// right after its WM_WINDOWPOSCHANGING; here it comes before the erase.)
pub fn end_defer_window_pos(ctx: &ApiContext, memory: &mut dyn GuestMemory, entries: &[[u32; 7]]) {
    let priors: Vec<Prior> = entries.iter().map(|entry| prior(ctx, entry[0])).collect();
    let mut placements = Vec::new();
    for (entry, prior) in entries.iter().zip(priors) {
        let frame = ctx.shared.borrow().gui.window(entry[0]).map(nc_insets);
        let rect = (entry[2] as i32, entry[3] as i32, entry[4] as i32, entry[5] as i32);
        if let Some(placement) = begin_placing(ctx, memory, entry[0], entry[1], rect, entry[6], frame, prior) {
            placements.push(placement);
        }
    }
    redraw(ctx, &mut placements);
    for placement in &mut placements {
        finish_placing(ctx, memory, placement);
    }
    erase_parents(ctx, memory, &placements);
    for placement in &placements {
        end_placing(ctx, memory, placement);
    }
}

const SWP_NOSIZE: u32 = 0x1;
const SWP_NOMOVE: u32 = 0x2;
const SWP_NOZORDER: u32 = 0x4;
const SWP_NOREDRAW: u32 = 0x8;
const SWP_NOACTIVATE: u32 = 0x10;
const SWP_FRAMECHANGED: u32 = 0x20;
const SWP_NOOWNERZORDER: u32 = 0x200;
const SWP_SHOWWINDOW: u32 = 0x40;
const SWP_HIDEWINDOW: u32 = 0x80;
const SWP_NOSENDCHANGING: u32 = 0x400;
const SWP_DEFERERASE: u32 = 0x2000;

/// A window as it was before a placement: seen, and what of it was seen
/// (a child's, keptbits); taken for all of a batch before any moves.
struct Prior {
    visible_chain: bool,
    before: Option<super::keptbits::Before>,
    /// One of OTW's controls: keeps none of its bits when its size changes.
    whole: bool,
}

fn prior(ctx: &ApiContext, hwnd: u32) -> Prior {
    let shared = ctx.shared.borrow();
    let visible_chain = is_visible_chain(&shared.gui, hwnd);
    let shown_child = shared.gui.window(hwnd).is_some_and(|w| w.style & WS_CHILD != 0 && w.visible);
    // A child seen before: what it keeps of its bits and what is painted
    // again as on Windows (#2151, keptbits); OTW's own controls keep none
    // when made larger or smaller.
    let before = if shown_child && visible_chain { super::keptbits::before(&shared.gui, hwnd) } else { None };
    Prior { visible_chain, before, whole: super::keptbits::otw_control(ctx, &shared.gui, hwnd) }
}

/// One window being placed, from its WM_WINDOWPOSCHANGING to its
/// WM_WINDOWPOSCHANGED.
struct Placement {
    hwnd: u32,
    after: u32,
    flags: u32,
    old: Rect,
    new: Rect,
    style: u32,
    parent: u32,
    visible: bool,
    moved: bool,
    sized: bool,
    /// The WINDOWPOS the messages point to.
    wp: u32,
    prior: Prior,
    insets_before: Option<(i32, i32, i32, i32)>,
    /// SWP_FRAMECHANGED alone: the client area is repainted only if the
    /// new frame moved or resized it (`finish_placing`).
    frame_only: bool,
    /// Its parent is erased before WM_WINDOWPOSCHANGED (#2166).
    erase_parent: bool,
    /// SWP_SHOWWINDOW or SWP_HIDEWINDOW showed or hid it.
    shown: bool,
}

fn write_wp(memory: &mut dyn GuestMemory, wp: u32, hwnd: u32, after: u32, rect: (i32, i32, i32, i32), flags: u32) {
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::WINDOWPOS, wp);
    for (index, value) in [hwnd, after, rect.0 as u32, rect.1 as u32, rect.2 as u32, rect.3 as u32, flags].iter().enumerate() {
        view.set(memory, index, *value);
    }
}

/// WM_WINDOWPOSCHANGING, and the window put where it goes and in its Z
/// order.
#[allow(clippy::too_many_arguments)]
fn begin_placing(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    after: u32,
    (x, y, cx, cy): (i32, i32, i32, i32),
    flags: u32,
    insets_before: Option<(i32, i32, i32, i32)>,
    prior: Prior,
) -> Option<Placement> {
    let info = {
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map(|w| {
            (
                Rect::sized(w.x, w.y, w.width, w.height),
                w.style,
                w.parent,
                w.visible,
            )
        })
    };
    let (old, style, parent, visible) = info?;
    let child = style & WS_CHILD != 0;
    // WM_WINDOWPOSCHANGING lets the window adjust the new placement: it
    // always comes, and says what the caller gave, the x, y and size
    // as they were passed (zeros with SWP_NOMOVE and SWP_NOSIZE) and
    // the caller's flags (#844: Windows Server 2022 and 2025, run
    // 50324295889). What the window leaves there is what happens: its
    // x and y unless SWP_NOMOVE is (still) set, its size unless
    // SWP_NOSIZE is. WINDOWPOS in the process's layout.
    let wp = scratch(ctx, 48);
    let wp_view = crate::win32::x64::View::new(memory, &crate::win32::x64::WINDOWPOS, wp);
    write_wp(memory, wp, hwnd, after, (x, y, cx, cy), flags);
    // (Not with SWP_NOSENDCHANGING, as documented: a wxWidgets status bar
    // answers it with the place it has and moves itself past its own
    // answer so, #2899.)
    if flags & SWP_NOSENDCHANGING == 0 {
        send(ctx, memory, hwnd, WM_WINDOWPOSCHANGING, 0, wp);
    }
    let v = |memory: &mut dyn GuestMemory, index: usize| wp_view.get32(memory, index) as i32;
    let (x, y, cx, cy) = (v(memory, 2), v(memory, 3), v(memory, 4), v(memory, 5));
    let placed = wp_view.get32(memory, 6) & (SWP_NOMOVE | SWP_NOSIZE);
    let flags = flags & !(SWP_NOMOVE | SWP_NOSIZE) | placed;
    let mut new = old;
    if flags & SWP_NOMOVE == 0 {
        new = Rect::sized(x, y, new.width(), new.height());
    }
    if flags & SWP_NOSIZE == 0 {
        let combo = ctx.shared.borrow().gui.window(hwnd).is_some_and(crate::win32::edit_fonts::is_combo_window);
        let cy = match closed_combo_height(ctx, hwnd, combo, style) {
            Some(closed) => {
                // (The height asked for past the field: its list's room,
                // #861.)
                if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                    w.control.drop_height = cy.saturating_sub(closed).max(0);
                }
                closed
            }
            None => cy,
        };
        new = Rect::sized(new.left, new.top, cx.clamp(0, WINDOW_SIZE_LARGEST), cy.clamp(0, WINDOW_SIZE_LARGEST));
    }
    // (A window maximized over the whole screen fills the work area,
    // whatever its WM_WINDOWPOSCHANGING left, #954.)
    if ctx.shared.borrow().gui.fit_maximized == hwnd {
        ctx.shared.borrow_mut().gui.fit_maximized = 0;
        let (sw, sh) = ctx.shared.borrow().gui.screen;
        // (Windows: one placed at or above the screen's corner and at
        // least as large, -30,-40 1044 x 788 too; not 10,20 1040 x 784
        // nor -8,-8 300 x 200.)
        if new.left <= 0 && new.top <= 0 && new.width() >= sw && new.height() >= sh {
            let frame = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.metrics.frame_width(style, 0));
            let work = work_area(&ctx.shared.borrow().gui);
            new = Rect::sized(work.left - frame, work.top - frame, work.width() + 2 * frame, work.height() + 2 * frame);
        }
    }
    // (A desktop's shell window is last wherever it is placed, and never
    // topmost, #2393.)
    let ordered = !child && flags & SWP_NOZORDER == 0;
    let after = if ordered && crate::win32::sandbox::shellwindow::is_shell_window(hwnd) { 1 } else { after };
    let moved = new.left != old.left || new.top != old.top;
    let sized = new.width() != old.width() || new.height() != old.height();
    if std::env::var_os("OTW_DEBUG_POS").is_some() {
        eprintln!("[pos] {hwnd:#x} {old:?} -> {new:?} flags={flags:#x}");
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(window) = shared.gui.window_mut(hwnd) {
            window.x = new.left;
            window.y = new.top;
            window.width = new.width();
            window.height = new.height();
            if sized || flags & SWP_FRAMECHANGED != 0 {
                window.nc_dirty = true;
            }
        }
        // (Its menu bar wraps into the rows its new width leaves it, #897.)
        if !child && (sized || flags & SWP_FRAMECHANGED != 0) {
            crate::win32::dlls::registry::menu().sync_bar_rows(&mut shared, hwnd);
        }
        if flags & SWP_NOZORDER == 0 {
            if let Some(index) = shared.gui.windows.iter().position(|w| w.hwnd == hwnd) {
                // (With its owner and the windows that one owns, #2984.)
                let alone = child || flags & SWP_NOOWNERZORDER != 0;
                let up = match after {
                    1 => false,
                    0 | 0xFFFF_FFFF | 0xFFFF_FFFE => true,
                    other => shared.gui.windows.iter().position(|w| w.hwnd == other).is_some_and(|at| at > index),
                };
                let mut group = if alone { vec![hwnd] } else { owned_order::group(&shared.gui.windows, hwnd, up) };
                // Put under one of its own group: the group stays where
                // it is, in its new order.
                let stays = (after != hwnd && group.contains(&after)).then(|| {
                    let lowest = shared.gui.windows.iter().position(|w| group.contains(&w.hwnd)).unwrap_or(index);
                    group = owned_order::group(&shared.gui.windows, hwnd, false);
                    lowest
                });
                let mut moved = owned_order::take(&mut shared.gui.windows, &group);
                let bottom = |windows: &[GuestWindow]| {
                    // Before the first sibling.
                    windows
                        .iter()
                        .position(|w| {
                            (w.parent == parent && child && w.style & WS_CHILD != 0)
                                || (!child && w.style & WS_CHILD == 0)
                        })
                        .unwrap_or(0)
                };
                // Of a top-level window: whether it is at the bottom of the
                // desktop's Z order after (#1858), under every program's
                // other windows (measured, notes/zorder1858.md).
                let mut lowered = None;
                let position = match after {
                    _ if stays.is_some() => stays.unwrap_or(0),
                    1 => {
                        // HWND_BOTTOM; a topmost window is topmost no more
                        // (SetWindowPos' documentation).
                        if !child {
                            if let Some(window) = moved.iter_mut().find(|w| w.hwnd == hwnd) {
                                window.ex_style &= !WS_EX_TOPMOST;
                            }
                            crate::win32::zorder::to_bottom(hwnd);
                            lowered = Some(true);
                        }
                        bottom(&shared.gui.windows)
                    }
                    0 | 0xFFFF_FFFF | 0xFFFF_FFFE => {
                        lowered = Some(false);
                        shared.gui.windows.len()
                    }
                    other => match shared.gui.windows.iter().position(|w| w.hwnd == other) {
                        Some(at) => {
                            // (Right under one of its own: at the bottom
                            // when that one is.)
                            let under_lowered = crate::win32::zorder::lowered(&shared.gui.windows[at]);
                            if !child && under_lowered {
                                crate::win32::zorder::lower_under(hwnd, other);
                            }
                            lowered = Some(under_lowered);
                            at
                        }
                        // Another process's window (#1858).
                        None if !child => match crate::win32::zorder::under_other(shared.pid, hwnd, other) {
                            Some(crate::win32::zorder::Under::Top) | None => {
                                lowered = Some(false);
                                shared.gui.windows.len()
                            }
                            Some(crate::win32::zorder::Under::Bottom) => {
                                lowered = Some(false);
                                bottom(&shared.gui.windows)
                            }
                            Some(crate::win32::zorder::Under::Lowered) => {
                                lowered = Some(true);
                                bottom(&shared.gui.windows)
                            }
                        },
                        None => shared.gui.windows.len(),
                    },
                };
                if let (false, Some(lowered)) = (child, lowered) {
                    moved.iter_mut().for_each(|window| crate::win32::zorder::set_lowered(window, lowered));
                }
                let position = position.min(shared.gui.windows.len());
                shared.gui.windows.splice(position..position, moved);
                if after == 0xFFFF_FFFF {
                    if let Some(window) = shared.gui.window_mut(hwnd) {
                        window.ex_style |= WS_EX_TOPMOST;
                    }
                } else if after == 0xFFFF_FFFE {
                    if let Some(window) = shared.gui.window_mut(hwnd) {
                        window.ex_style &= !WS_EX_TOPMOST;
                    }
                }
            }
        }
        if !child {
            ensure_surface(&mut shared, hwnd);
        }
    }
    Some(Placement {
        hwnd,
        after,
        flags,
        old,
        new,
        style,
        parent,
        visible,
        moved,
        sized,
        wp,
        prior,
        insets_before,
        frame_only: false,
        erase_parent: false,
        shown: false,
    })
}

/// The placed windows invalidated where they and their parents are to be
/// painted again; the children's kept bits worked out together
/// (`keptbits::placed_together`, #2167).
fn redraw(ctx: &ApiContext, placements: &mut [Placement]) {
    let mut shared = ctx.shared.borrow_mut();
    let mut together = Vec::new();
    for (index, p) in placements.iter_mut().enumerate() {
        let (hwnd, flags, sized, moved, visible) = (p.hwnd, p.flags, p.sized, p.moved, p.visible);
        let child = p.style & WS_CHILD != 0;
        let kept = p.prior.before.is_some();
        if flags & SWP_NOREDRAW == 0 && (sized || moved || flags & (SWP_FRAMECHANGED | SWP_NOZORDER) != SWP_NOZORDER) {
            p.erase_parent = child && visible && flags & SWP_DEFERERASE == 0;
            if child && visible && (sized || moved) {
                if kept {
                    together.push((index, p.prior.whole && (sized || flags & SWP_FRAMECHANGED != 0)));
                } else {
                    invalidate_parent_area(&mut shared.gui, p.parent, p.old);
                    invalidate_all(&mut shared.gui, hwnd);
                }
            } else if !child && sized {
                invalidate_all(&mut shared.gui, hwnd);
            } else if flags & SWP_FRAMECHANGED != 0 {
                p.frame_only = true;
            } else if child && visible && flags & SWP_NOZORDER == 0 {
                if kept {
                    together.push((index, false));
                } else {
                    invalidate_all(&mut shared.gui, hwnd);
                }
            }
        } else if sized && !child {
            invalidate_all(&mut shared.gui, hwnd);
        }
    }
    let windows: Vec<super::keptbits::Placing> = together
        .iter()
        .filter_map(|&(index, whole)| {
            let p = &placements[index];
            p.prior.before.as_ref().map(|before| super::keptbits::Placing { hwnd: p.hwnd, before, flags: p.flags, whole })
        })
        .collect();
    if !windows.is_empty() {
        super::keptbits::placed_together(&mut shared, &windows);
    }
    mark_placed(&shared.gui, placements);
}

/// The desktop draws the placed windows again. Top-level ones only moved
/// (a caption dragged, each step) have the pixels they had: the desktop's
/// copies of their surfaces, and of the program's others, stay good
/// (#2272: each step of a drag had them all copied, with the program's
/// lock held).
fn mark_placed(gui: &crate::win32::GuiState, placements: &[Placement]) {
    let only_moved = |p: &Placement| p.style & WS_CHILD == 0 && !p.sized && p.flags & (SWP_FRAMECHANGED | SWP_SHOWWINDOW | SWP_HIDEWINDOW) == 0;
    if placements.iter().all(only_moved) {
        gui.mark_layer_dirty();
    } else {
        gui.mark_dirty();
    }
}

/// Each placed window's parent erased where it was invalidated, once
/// (#2166, `keptbits::erase_now`).
fn erase_parents(ctx: &ApiContext, memory: &mut dyn GuestMemory, placements: &[Placement]) {
    let mut parents: Vec<u32> = Vec::new();
    for p in placements {
        if p.erase_parent && p.parent != 0 && !parents.contains(&p.parent) {
            parents.push(p.parent);
        }
    }
    for parent in parents {
        super::redraw::erase_parent_now(ctx, memory, parent);
    }
}

/// Shown or hidden, WM_NCCALCSIZE, and a frame changed alone.
fn finish_placing(ctx: &ApiContext, memory: &mut dyn GuestMemory, p: &mut Placement) {
    let Placement { hwnd, after, flags, new, visible, moved, sized, wp, insets_before, frame_only, .. } = *p;
    let visible_chain_before = p.prior.visible_chain;
    // (Shown or hidden here: the one WM_WINDOWPOSCHANGED below says it.)
    // (By the style's WS_VISIBLE, which WM_SETREDRAW FALSE takes from a
    // window that stays on the screen: #2303.)
    let mut shown = false;
    let visible = visible && ctx.shared.borrow().gui.window(hwnd).is_some_and(style_visible);
    let mut flags = flags;
    // The active window hidden, or shown again, stays the active one
    // (`show_window_quietly`); WM_WINDOWPOSCHANGED then says SWP_NOZORDER
    // too where it was on top already, `SHOWN_AGAIN` when it is shown, and
    // no such bit when a window with an owner is hidden (0x20001887,
    // 0x50001847, 0x00001887: #2392, msg2392.c `hide`).
    let (stays_active, on_top, owned) = {
        let shared = ctx.shared.borrow();
        let active = p.style & WS_CHILD == 0 && shared.gui.active_hwnd == hwnd;
        (active, after == 0 && !window_behind_another(&shared.gui, hwnd), shared.gui.window(hwnd).is_some_and(|w| w.owner != 0))
    };
    if flags & SWP_SHOWWINDOW != 0 && !visible {
        show_window_quietly(ctx, memory, hwnd, if flags & SWP_NOACTIVATE != 0 { 8 } else { 5 });
        shown = true;
        // (With both flags a hidden window is shown and a shown one
        // hidden, and WM_WINDOWPOSCHANGED says the one done: 0x00d7, then
        // 0x1857 or 0x1897. #2303, vis2303.c `setwindowpos`.)
        flags &= !SWP_HIDEWINDOW;
    } else if flags & SWP_HIDEWINDOW != 0 && visible {
        show_window_quietly(ctx, memory, hwnd, 0);
        p.erase_parent |= p.style & WS_CHILD != 0 && flags & (SWP_NOREDRAW | SWP_DEFERERASE) == 0;
        shown = true;
        flags &= !SWP_SHOWWINDOW;
    }
    // (WM_WINDOWPOSCHANGED's x is in device units: a mirrored parent's
    // child's is not the x it was given, which WM_WINDOWPOSCHANGING still
    // says, #822.)
    let device = {
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map_or(new, |w| Rect::sized(rtl::device_left(&shared.gui, w), new.top, new.width(), new.height()))
    };
    // (A window nobody sees, itself hidden or inside a hidden window, and
    // not shown by this: SWP_NOREDRAW is added, 0x001c for a MoveWindow.
    // #882, run 50393678413. A child shown or hidden inside a window
    // that is not seen too: 0x185f and 0x189f, #2303, vis2303.c.)
    let inside_unseen = p.style & WS_CHILD != 0 && !is_visible_chain(&ctx.shared.borrow().gui, p.parent);
    let unseen = (!shown || inside_unseen) && !visible_chain_before && !is_visible_chain(&ctx.shared.borrow().gui, hwnd);
    // (A menu bar that wraps into more or fewer rows moves the client
    // area and changes its size, in a window that did neither: 0x0037
    // for DrawMenuBar's SWP_FRAMECHANGED, 0x0006 for a window made wider.
    // #897, run 50468784227.)
    // (A child of the program's says what is its client area, #2804.)
    if let (true, Some(insets)) = (sized || flags & SWP_FRAMECHANGED != 0, insets_before) {
        // (SWP_NOCLIENTSIZE | SWP_NOCLIENTMOVE: not known yet.)
        ncinside::ask(ctx, memory, hwnd, Some(ncinside::Placed { after, flags: changed_flags(flags, moved, sized) | 0x1800, old: p.old, insets }));
    }
    let insets = ctx.shared.borrow().gui.window(hwnd).map(nc_insets);
    let mut told = changed_flags(flags | if unseen { SWP_NOREDRAW } else { 0 }, moved, sized);
    if shown {
        let shows = flags & SWP_SHOWWINDOW != 0;
        told |= shown_bits(p.style & WS_CHILD != 0 || (stays_active && owned && !shows), shows);
        if stays_active {
            told |= if on_top { SWP_NOZORDER } else { 0 } | if shows { SHOWN_AGAIN } else { 0 };
        }
    }
    if let (Some(before), Some(now)) = (insets_before, insets) {
        if before != now {
            told &= !0x800;
        }
        if (before.0, before.1) != (now.0, now.1) {
            told &= !0x1000;
        }
    }
    write_wp(memory, wp, hwnd, after, (device.left, device.top, device.width(), device.height()), told);
    p.shown = shown;
    if sized || flags & SWP_FRAMECHANGED != 0 {
        calc_nc_size(ctx, memory, hwnd);
    }
    // A frame that changed and left the client area where and as large as
    // it was: the frame is drawn again, the client area keeps its pixels
    // and gets no WM_PAINT (SetWindowTheme's frame change on Windows:
    // theme1080b, #1080).
    {
        let mut shared = ctx.shared.borrow_mut();
        let (now, placed) = shared.gui.window(hwnd).map_or((None, None), |w| (Some(nc_insets(w)), w.frame_placed));
        if frame_only && (placed.is_none() || now != placed) {
            invalidate_all(&mut shared.gui, hwnd);
        } else if let (true, Some(before)) = (frame_only, &p.prior.before) {
            // (A child's frame is painted again over its parent: Windows
            // invalidates the parent there, wp2151's "framechanged
            // border", #2151.)
            super::keptbits::placed(&mut shared, hwnd, before, flags, false);
        }
        if let (Some(window), Some(now)) = (shared.gui.window_mut(hwnd), now) {
            window.frame_placed = Some(now);
        }
        mark_placed(&shared.gui, core::slice::from_ref(p));
    }
}

/// WM_WINDOWPOSCHANGED, and the activation a placement makes.
fn end_placing(ctx: &ApiContext, memory: &mut dyn GuestMemory, p: &Placement) {
    let Placement { hwnd, flags, moved, sized, shown, wp, .. } = *p;
    let child = p.style & WS_CHILD != 0;
    // (An MDI child placed without SWP_NOACTIVATE is activated, #1057.)
    if flags & SWP_NOACTIVATE == 0 && child {
        mdi::placed(ctx, memory, hwnd);
    }
    if moved || sized || shown || flags & SWP_FRAMECHANGED != 0 {
        send(ctx, memory, hwnd, WM_WINDOWPOSCHANGED, 0, wp);
    }
    free_scratch(ctx, wp);
    if flags & SWP_NOACTIVATE == 0 && !child && flags & SWP_NOZORDER == 0 && is_window(ctx, hwnd) {
        let visible = ctx
            .shared
            .borrow()
            .gui
            .window(hwnd)
            .map(|w| w.visible)
            .unwrap_or(false);
        if visible {
            activate_told(ctx, memory, hwnd, 1, PosTold::Changing);
        }
    }
}
