//! Modal tracking loops: caption buttons, moving and sizing, scroll bars.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn track_caption_button(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    which: i32,
) -> bool {
    let rect_of = |ctx: &ApiContext| {
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(hwnd)?;
        // (Those the DWM draws on the window's glass, #2004.)
        let (close, max, min) = crate::win32::dwmcaption::pressed_buttons(window);
        let rect = match which {
            HTCLOSE => close,
            HTMAXBUTTON => max,
            _ => min,
        }?;
        let (wx, wy) = window_screen_origin(&shared.gui, hwnd);
        Some((rect, rect.offset(wx, wy)))
    };
    let Some((local, screen)) = rect_of(ctx) else {
        return false;
    };
    let draw = |ctx: &ApiContext, pressed: bool| {
        let mut shared = ctx.shared.borrow_mut();
        let maximized = shared
            .gui
            .window(hwnd)
            .map(|w| w.maximized)
            .unwrap_or(false);
        with_painter(&mut shared, hwnd, false, |p| {
            let glyph = match which {
                HTCLOSE => 0,
                HTMAXBUTTON => {
                    if maximized {
                        3
                    } else {
                        1
                    }
                }
                _ => 2,
            };
            crate::win32::theme::caption_button(p, local, glyph, true, pressed);
        });
    };
    draw(ctx, true);
    let mut inside = true;
    if !interactive(ctx, memory) {
        draw(ctx, false);
        return true;
    }
    // (What other threads send is answered meanwhile, nothing else: the
    // thread's posted messages, timers and paints wait for its own loop,
    // #1696, ncmouse1600.c round r1696, run 51351884421.)
    while let Some(event) = next_raw_input_held_answering(ctx, memory) {
        match event {
            RawInput::Move { x, y } => {
                let now = screen.contains(x, y);
                if now != inside {
                    inside = now;
                    draw(ctx, inside);
                }
            }
            RawInput::Button {
                x,
                y,
                button: 0,
                down: false,
            } => {
                draw(ctx, false);
                // (Let go: the window hears it lost the mouse before
                // its WM_SYSCOMMAND, ncmouse1600.c, #1600.)
                loop_lost_capture(ctx, memory, hwnd);
                return screen.contains(x, y);
            }
            _ => {}
        }
    }
    draw(ctx, false);
    false
}

/// WM_MOVING's wParam while the caption is dragged on Windows (no WMSZ
/// edge: 9; the keyboard's Move is not measured and says 0).
const MOVING_DRAG: u32 = 9;

/// Modal move/size loop started from a caption or border press.
/// Whether a screen point is on a top-level window's caption or icon.
pub(super) fn is_caption_point(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> bool {
    let shared = ctx.shared.borrow();
    let Some(window) = shared.gui.window(hwnd) else {
        return false;
    };
    if window.style & WS_CHILD != 0 {
        return false;
    }
    let (wx, wy) = window_screen_origin(&shared.gui, hwnd);
    matches!(nc_hit_test(window, x - wx, y - wy), HTCAPTION | HTSYSMENU)
}

/// How far an arrow key moves the window or its edge in the keyboard's
/// Move and Size: 11 pixels, as Windows Server 2022 and 2025 moved it at
/// 1024 x 768 (#994, scripts/windows-oracle/user940.c `994`, run
/// 50504955567: 100 to 111, 122, 133).
const KEY_MOVE_STEP: i32 = 11;

/// WM_SIZING's wParam (WMSZ_LEFT 1 to WMSZ_BOTTOMRIGHT 8) for the frame
/// part a sizing loop moves (HTLEFT to HTBOTTOMRIGHT).
pub(super) fn sizing_edge(hit: i32) -> u32 {
    (hit - HTLEFT + 1).clamp(1, 8) as u32
}

/// WM_MOVING (`moving`, wParam `edge` or 0) or WM_SIZING (the WMSZ
/// edge) with the rectangle the window is to have, in screen
/// coordinates: what the window's procedure left there, which the loop
/// goes on with (#994).
fn ask_moving_rect(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, moving: bool, edge: Option<u32>, rect: Rect) -> Rect {
    let at = scratch(ctx, 16);
    if at == 0 {
        return rect;
    }
    let _ = crate::win32::gdi::write_rect(memory, at, rect);
    if moving {
        send(ctx, memory, hwnd, WM_MOVING, edge.unwrap_or(0), at);
    } else {
        send(ctx, memory, hwnd, WM_SIZING, edge.unwrap_or(0), at);
    }
    let left = crate::win32::gdi::read_rect(memory, at).unwrap_or(rect);
    free_scratch(ctx, at);
    left
}

/// A move/size loop's way of placing the window, as Windows does it
/// (#994, user940.c `994`, run 50504955567): after WM_SYSCOMMAND (and,
/// for a caption dragged, WM_CAPTURECHANGED) WM_GETMINMAXINFO, for a
/// move too, then WM_ENTERSIZEMOVE; for each step WM_MOVING or WM_SIZING
/// with the rectangle the window is to have, which the window may
/// change; with SPI_GETDRAGFULLWINDOWS the window placed there at once
/// (SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER) when it differs
/// from where the window is; at the end WM_CAPTURECHANGED (lParam 0),
/// the window placed where the loop left it (where it began, cancelled
/// or refused by a WH_CBT hook) whether or not it moved, and
/// WM_EXITSIZEMOVE.
struct MoveSize {
    hwnd: u32,
    start: Rect,
    /// Where the window is, or would be without the outline drag.
    current: Rect,
    outline: bool,
    moving: bool,
    /// Without SPI_GETDRAGFULLWINDOWS: the rectangle whose outline is on
    /// the screen (`drag_outline`), and how far the window's rectangle
    /// is from the screen's origin.
    drawn: Option<Rect>,
    origin: (i32, i32),
    /// How far inside the window's rectangle its frame shows (left, top,
    /// right, bottom: `shown_bounds`, #896).
    shown: (i32, i32, i32, i32),
}

/// The bands of the outline the move/size loop draws for a window at
/// `rect` (screen pixels) without SPI_GETDRAGFULLWINDOWS: its edge,
/// SM_CXFRAME (4) wide, inverted. As Windows Server 2025 and 2022 draw
/// it (#1011, scripts/windows-oracle/probe999.c `outline`, run
/// 50509892105, `testdata/probe999-outline-windows.txt`): every pixel
/// of the bands XORed with white, no pattern, four wide each side, at
/// the window's edge as shown (its frame's, 7 inside the window's
/// rectangle at the left, right and bottom: `shown_bounds`, #896). Top
/// and bottom across, the sides between them, so no pixel is inverted
/// twice.
pub(super) fn drag_outline(rect: Rect) -> [Rect; 4] {
    let width = SIZE_FRAME.min(rect.width() / 2).min(rect.height() / 2).max(0);
    [
        Rect::new(rect.left, rect.top, rect.right, rect.top + width),
        Rect::new(rect.left, rect.bottom - width, rect.right, rect.bottom),
        Rect::new(rect.left, rect.top + width, rect.left + width, rect.bottom - width),
        Rect::new(rect.right - width, rect.top + width, rect.right, rect.bottom - width),
    ]
}

impl MoveSize {
    fn begin(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, start: Rect, moving: bool) -> (Self, (i32, i32), (i32, i32)) {
        let (min, max) = sizing_track(ctx, memory, hwnd);
        send(ctx, memory, hwnd, WM_ENTERSIZEMOVE, 0, 0);
        let (outline, origin, shown) = {
            let shared = ctx.shared.borrow();
            let (sx, sy) = window_screen_origin(&shared.gui, hwnd);
            let shown = shared.gui.window(hwnd).map_or((0, 0, 0, 0), |w| {
                let rect = shown_bounds(w);
                (rect.left, rect.top, w.width - rect.right, w.height - rect.bottom)
            });
            (shared.gui.drag_outline, (sx - start.left, sy - start.top), shown)
        };
        (MoveSize { hwnd, start, current: start, outline, moving, drawn: None, origin, shown }, min, max)
    }

    /// Invert the outline of `rect` on the screen: drawn, or taken off
    /// when it is there.
    pub(super) fn invert(&self, ctx: &ApiContext, rect: Rect) {
        let (l, t, r, b) = self.shown;
        let rect = Rect::new(rect.left + l, rect.top + t, rect.right - r, rect.bottom - b);
        let bands = drag_outline(rect.offset(self.origin.0, self.origin.1));
        crate::win32::gdi::invert_on_screen(&mut ctx.shared.borrow_mut(), &bands);
    }

    /// One step: `rect` offered to the window (WM_MOVING, or WM_SIZING
    /// with `edge`); what it left. Without SPI_GETDRAGFULLWINDOWS the
    /// outline moves there (#1011): none until the rectangle first
    /// differs from where the window is, then taken off where it was and
    /// drawn anew each time it changes (Windows, probe999.c `outline`).
    pub(super) fn step(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, edge: Option<u32>, rect: Rect) -> Rect {
        let left = ask_moving_rect(ctx, memory, self.hwnd, self.moving, edge, rect);
        if !self.outline && left != self.current {
            set_window_pos(ctx, memory, self.hwnd, 0, left.left, left.top, left.width(), left.height(), 0x4 | 0x10 | 0x200);
            flush_paints(ctx, memory);
            // (Where it is now, for a frame that cannot have the lock, #3037.)
            if self.moving {
                let shared = ctx.shared.borrow();
                if let Some(w) = shared.gui.window(self.hwnd) {
                    shared.gui.shown.window_moved(self.hwnd, w.x, w.y);
                }
            }
        }
        if self.outline && left != self.drawn.unwrap_or(self.start) {
            if let Some(drawn) = self.drawn {
                self.invert(ctx, drawn);
            }
            self.invert(ctx, left);
            self.drawn = Some(left);
        }
        self.current = left;
        left
    }

    /// The end: the outline taken off, then the window placed at `rect`,
    /// or where it began if a WH_CBT hook refuses (HCBT_MOVESIZE, #801).
    pub(super) fn end(mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, rect: Rect) {
        if let Some(drawn) = self.drawn.take() {
            self.invert(ctx, drawn);
        }
        loop_lost_capture(ctx, memory, self.hwnd);
        let rect = if crate::win32::inputhook::move_size_refused(ctx, memory, self.hwnd, rect) { self.start } else { rect };
        // (SWP_NOSIZE too for a move that followed the pointer.)
        let flags = 0x4 | 0x200 | u32::from(self.moving && !self.outline);
        set_window_pos(ctx, memory, self.hwnd, 0, rect.left, rect.top, rect.width(), rect.height(), flags);
        flush_paints(ctx, memory);
        send(ctx, memory, self.hwnd, WM_EXITSIZEMOVE, 0, 0);
    }
}

/// The window menu's Move and Size: arrow keys (or the mouse) move the
/// window or its bottom-right corner; Enter or a click accepts, Escape
/// cancels. Each key moves the pointer and then says where it is, so
/// the window hears two WM_MOVING or WM_SIZING for it (#994): a move
/// goes on from where the window left the last one; a size from where
/// the loop began, the window's answers aside.
pub(super) fn keyboard_move_size(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    size: bool,
) {
    let Some((start, maximized, child, sizable)) = ({
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map(|w| {
            (
                Rect::sized(w.x, w.y, w.width, w.height),
                w.maximized,
                w.style & WS_CHILD != 0,
                w.style & WS_THICKFRAME != 0,
            )
        })
    }) else {
        return;
    };
    // (Not while a window has the mouse: Windows' SC_MOVE then does
    // nothing at all, #940, run 50496517569.)
    if maximized || child || (size && !sizable) || ctx.shared.borrow().gui.capture != 0 || !interactive(ctx, memory) {
        return;
    }
    // (Sizing: held between its track sizes, #954; the first arrow
    // picks the edge that moves, as on Windows, where Left and then
    // Right moves the left edge. Unpicked, the bottom right corner.)
    let (mut loop_, min, max) = MoveSize::begin(ctx, memory, hwnd, start, !size);
    let mut anchor: Option<(i32, i32)> = None;
    let mut edges: (Option<i32>, Option<i32>) = (None, None);
    let mut moved_by = (0, 0);
    let held = |edges: (Option<i32>, Option<i32>), (dx, dy): (i32, i32)| {
        let hit = match edges {
            (Some(HTLEFT), Some(HTTOP)) => HTTOPLEFT,
            (Some(HTLEFT), Some(_)) => HTBOTTOMLEFT,
            (Some(HTLEFT), None) => HTLEFT,
            (Some(_), Some(HTTOP)) => HTTOPRIGHT,
            (Some(_), Some(_)) | (None, None) => HTBOTTOMRIGHT,
            (Some(_), None) => HTRIGHT,
            (None, Some(edge)) => edge,
        };
        (hit, crate::win32::cursor::resized_held(start, hit, dx, dy, min, max))
    };
    let mut cancelled = false;
    // (The thread's posted messages and timers are handed out meanwhile,
    // MSGF_SIZE for a move too, #1664, run 51338294033.)
    while let Some(event) = next_raw_input_handing(ctx, memory, crate::win32::inputhook::MSGF_SIZE) {
        // The message filter hooks first (MSGF_SIZE, #802).
        if crate::win32::inputhook::filter_raw(ctx, memory, crate::win32::inputhook::MSGF_SIZE, hwnd, &event) {
            continue;
        }
        match event {
            RawInput::Key { vk, down: true, .. } => match vk {
                0x25..=0x28 => {
                    let (dx, dy) = match vk {
                        0x25 => (-KEY_MOVE_STEP, 0),
                        0x26 => (0, -KEY_MOVE_STEP),
                        0x27 => (KEY_MOVE_STEP, 0),
                        _ => (0, KEY_MOVE_STEP),
                    };
                    if size {
                        let picked = if dx != 0 { &mut edges.0 } else { &mut edges.1 };
                        if picked.is_none() {
                            *picked = Some(match vk {
                                0x25 => HTLEFT,
                                0x26 => HTTOP,
                                0x27 => HTRIGHT,
                                _ => HTBOTTOM,
                            });
                        } else {
                            moved_by = (moved_by.0 + dx, moved_by.1 + dy);
                            // (No further than the edge can go: a key that
                            // moves it no more is not counted.)
                            let (_, next) = held(edges, moved_by);
                            if next == held(edges, (moved_by.0 - dx, moved_by.1 - dy)).1 {
                                moved_by = (moved_by.0 - dx, moved_by.1 - dy);
                            }
                        }
                        let (hit, rect) = held(edges, moved_by);
                        for _ in 0..2 {
                            loop_.step(ctx, memory, Some(sizing_edge(hit)), rect);
                        }
                    } else {
                        let rect = loop_.current.offset(dx, dy);
                        let left = loop_.step(ctx, memory, None, rect);
                        loop_.step(ctx, memory, None, left);
                    }
                }
                0x0D => break,
                0x1B => {
                    cancelled = true;
                    break;
                }
                _ => {}
            },
            RawInput::Move { x, y } => {
                let (ax, ay) = *anchor.get_or_insert((x, y));
                if size {
                    let (hit, rect) = held(edges, (x - ax, y - ay));
                    if rect != loop_.current {
                        loop_.step(ctx, memory, Some(sizing_edge(hit)), rect);
                    }
                } else {
                    let rect = start.offset(x - ax, y - ay);
                    if rect != loop_.current {
                        loop_.step(ctx, memory, None, rect);
                    }
                }
            }
            RawInput::Button { down: true, .. } => break,
            _ => {}
        }
    }
    let rect = if cancelled { start } else { loop_.current };
    loop_.end(ctx, memory, rect);
}

/// A window's move/size loop (a press on its caption or frame) followed
/// with the button held; Escape puts it back. Its input goes past the
/// thread's message filter hooks (MSGF_SIZE, #802), and its end past the
/// WH_CBT ones (HCBT_MOVESIZE, the new rectangle: a refusal puts the
/// window back, #801). Its messages are `MoveSize`'s: a move goes on
/// from where the window left the last step, by as far as the pointer
/// moved since (a window that keeps WM_MOVING's top at 150 stays there,
/// and then follows the pointer from there, #994); a size from where
/// the loop began, held between the window's track sizes.
pub(crate) fn move_size_loop(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    hit: i32,
    sx: i32,
    sy: i32,
) {
    let Some((start, maximized, child)) = ({
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map(|w| {
            (
                Rect::sized(w.x, w.y, w.width, w.height),
                w.maximized,
                w.style & WS_CHILD != 0,
            )
        })
    }) else {
        return;
    };
    if (maximized && hit != HTCAPTION) || child || !interactive(ctx, memory) {
        return;
    }
    // (The desktop gives the loop the mouse until it ends, #2272.)
    let _moving = ctx.shared.borrow().gui.shown.moving_window();
    // (A press on the caption: Windows looks for a drag before it moves
    // the window, #940; the window hears it lost the mouse when that wait
    // ends, a SendMessage from another thread answered meanwhile: #1696,
    // ncmouse1600.c round r1696, run 51351884421.)
    let mut pending = None;
    if hit == HTCAPTION {
        let first = caption_drag(ctx, memory, hwnd, sx, sy, !maximized);
        loop_lost_capture(ctx, memory, hwnd);
        match first {
            Some(first) => pending = first,
            None => return,
        }
    }
    let moving = hit == HTCAPTION;
    // (A maximized window's caption held still: the loop begins all the
    // same, handing out the thread's messages, the window staying where
    // it is until the release, which is no message: ncmouse1600.c, #1600,
    // round r1696, #1696.)
    if maximized {
        MoveSize::begin(ctx, memory, hwnd, start, moving);
        while let Some(event) = next_raw_input_held_handing(ctx, memory, crate::win32::inputhook::MSGF_MOVE) {
            if matches!(event, RawInput::Button { button: 0, down: false, .. }) {
                break;
            }
        }
        loop_lost_capture(ctx, memory, hwnd);
        send(ctx, memory, hwnd, WM_EXITSIZEMOVE, 0, 0);
        return;
    }
    let (mut loop_, min, max) = MoveSize::begin(ctx, memory, hwnd, start, moving);
    let (screen_w, _) = ctx.shared.borrow().gui.screen;
    // (The caption kept above the work area's bottom, #1540.)
    let work_bottom = work_area(&ctx.shared.borrow().gui).bottom;
    // Where a move goes on from (its last step, unless the window
    // changed it), and where the pointer was then.
    let mut base = start;
    let mut last = (sx, sy);
    let mut cancelled = false;
    // (The move that made the press a drag first, past the hooks already.)
    // (The thread's posted messages and timers are handed out meanwhile:
    // MSGF_MOVE for a move, MSGF_SIZE for a size, #1664, run 51338294033.)
    let code = if moving { crate::win32::inputhook::MSGF_MOVE } else { crate::win32::inputhook::MSGF_SIZE };
    while let Some((event, fresh)) = pending.take().map(|e| (e, false)).or_else(|| next_raw_input_held_handing(ctx, memory, code).map(|e| (e, true))) {
        if fresh && crate::win32::inputhook::filter_raw(ctx, memory, crate::win32::inputhook::MSGF_SIZE, hwnd, &event) {
            continue;
        }
        match event {
            RawInput::Move { x, y } => {
                if moving {
                    let free = base.offset(x - last.0, y - last.1);
                    last = (x, y);
                    // Keep the caption reachable.
                    let held = Rect::sized(free.left.clamp(-free.width() + 40, screen_w - 40), free.top.clamp(0, (work_bottom - 20).max(0)), free.width(), free.height());
                    // (WM_MOVING's wParam of a drag: 9, ncmouse1600.c,
                    // #1600.)
                    let left = loop_.step(ctx, memory, Some(MOVING_DRAG), held);
                    base = if left == held { free } else { left };
                } else {
                    // (Between its track sizes, #925, #954.)
                    let rect = crate::win32::cursor::resized_held(start, hit, x - sx, y - sy, min, max);
                    loop_.step(ctx, memory, Some(sizing_edge(hit)), rect);
                }
            }
            RawInput::Button {
                button: 0,
                down: false,
                ..
            } => break,
            RawInput::Key {
                vk: 0x1B,
                down: true,
                ..
            } => {
                cancelled = true;
                break;
            }
            _ => {}
        }
    }
    let rect = if cancelled { start } else { loop_.current };
    loop_.end(ctx, memory, rect);
}

/// How long a caption is held still before its press is a move.
pub(super) const CAPTION_HOLD_US: u64 = 500_000;

/// A press on the caption is a move only once the pointer goes SM_CXDRAG
/// or SM_CYDRAG (4) from where it was pressed, either way, or once the
/// button is held `CAPTION_HOLD_US`; let go before, it was a click and
/// the window hears nothing more than its WM_CAPTURECHANGED (#1616,
/// ncmouse1600.c round r1615, runs 51314453484 and 51315190811: moves of
/// 1 to 3 pixels or -3,-3 start nothing, of 4 they do and the first
/// WM_MOVING is by all of it; a still press of 450 ms ends as a click,
/// of 550 ms begins the loop, WM_ENTERSIZEMOVE with no WM_MOVING).
/// Some(the move that made it a drag, None for the time) or None (let
/// go). Keys meanwhile do nothing; moves too without `moves` (a
/// maximized window's caption: only the time makes it the loop). What
/// other threads send is answered meanwhile, nothing else (#1696).
fn caption_drag(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, sx: i32, sy: i32, moves: bool) -> Option<Option<RawInput>> {
    let until = crate::win32::clock::uptime_us().saturating_add(CAPTION_HOLD_US);
    loop {
        let event = match next_raw_input_held_until(ctx, memory, until) {
            Waited::Input(event) => event,
            Waited::Tick => return Some(None),
            Waited::Stopped | Waited::Handed(_) => return None,
        };
        if crate::win32::inputhook::filter_raw(ctx, memory, crate::win32::inputhook::MSGF_SIZE, hwnd, &event) {
            continue;
        }
        match event {
            RawInput::Move { x, y } if moves && ((x - sx).abs() >= DRAG_WIDTH || (y - sy).abs() >= DRAG_HEIGHT) => return Some(Some(event)),
            RawInput::Button { button: 0, down: false, .. } => return None,
            _ => {}
        }
    }
}

/// The end of a move/size loop: the window hears WM_CAPTURECHANGED
/// (lParam 0), though GetCapture said no window had the mouse
/// meanwhile, as on Windows (#940, run 50496517569 of
/// scripts/windows-oracle/user940.c: before the last WM_WINDOWPOSCHANGING
/// and WM_EXITSIZEMOVE).
fn loop_lost_capture(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if ctx.shared.borrow().gui.capture == hwnd {
        ctx.shared.borrow_mut().gui.capture = 0;
    }
    send(ctx, memory, hwnd, WM_CAPTURECHANGED, 0, 0);
}

/// Track a press on a window's standard scroll bar. Its input goes past
/// the thread's message filter hooks first (MSGF_SCROLLBAR, #802).
pub(super) fn scroll_track(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    hwnd: u32,
    vertical: bool,
    sx: i32,
    sy: i32,
) {
    let geometry = |ctx: &ApiContext| {
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(hwnd)?.clone();
        let (wx, wy) = window_screen_origin(&shared.gui, hwnd);
        // (The vertical one at a mirrored window's left, #811.)
        let (column, row, _) = rtl::scroll_bar_rects(&window, scroll_style(&window));
        let rect = if vertical { column } else { row }?.offset(wx, wy);
        Some((rect, window.scroll[vertical as usize], !vertical && rtl::mirrored(&window), window.scroll_disabled[vertical as usize], window.metrics.scroll_arrow()))
    };
    let Some((rect, (min, max, pos, page), reversed, disabled, arrow_length)) = geometry(ctx) else {
        return;
    };
    let message = if vertical { WM_VSCROLL } else { WM_HSCROLL };
    let length = if vertical {
        rect.height()
    } else {
        rect.width()
    };
    // (A mirrored window's horizontal bar runs from its right, #821.)
    let along = if vertical {
        sy - rect.top
    } else {
        rtl::along_bar(reversed, rect.left, rect.right, sx)
    };
    let arrow = arrow_length.min(length / 2);
    let thumb = scroll_thumb(length, arrow_length, min, max, pos, page);
    // (An arrow EnableScrollBar disabled scrolls nothing, and a bar with
    // both disabled nothing at all, #859.)
    if disabled == ESB_DISABLE_BOTH || (along < arrow && disabled & 1 != 0) || (along >= length - arrow && disabled & 2 != 0) {
        return;
    }
    let code = if along < arrow {
        0 // SB_LINEUP
    } else if along >= length - arrow {
        1 // SB_LINEDOWN
    } else if let Some((start, size)) = thumb {
        if along < start {
            2
        } else if along >= start + size {
            3
        } else {
            5 // SB_THUMBTRACK
        }
    } else {
        return;
    };
    // The window has the mouse while its bar is held: let go, it hears
    // WM_CAPTURECHANGED before SB_ENDSCROLL (#940, run 50496517569).
    set_capture(ctx, memory, hwnd);
    if code != 5 {
        send(ctx, memory, hwnd, message, code, 0);
        let mut last = ctx.shared.borrow().ticks();
        let mut delay = 350;
        if interactive(ctx, memory) {
            loop {
                let now = ctx.shared.borrow().ticks();
                if now - last >= delay {
                    send(ctx, memory, hwnd, message, code, 0);
                    last = now;
                    delay = 50;
                    flush_paints(ctx, memory);
                }
                // (The thread's posted messages and timers are handed
                // out meanwhile, MSGF_SCROLLBAR, #1664, run 51337067752.)
                if hand_out_posted(ctx, memory, crate::win32::inputhook::MSGF_SCROLLBAR).is_some() {
                    continue;
                }
                crate::win32::llhook::release(ctx, memory);
                let event = take_input(ctx);
                // The message filter's: gone.
                if event.as_ref().is_some_and(|taken| crate::win32::inputhook::filter_raw(ctx, memory, crate::win32::inputhook::MSGF_SCROLLBAR, hwnd, taken)) {
                    continue;
                }
                match event {
                    Some(RawInput::Button {
                        button: 0,
                        down: false,
                        ..
                    }) => break,
                    Some(RawInput::Move { x, y }) => ctx.shared.borrow_mut().gui.cursor = (x, y),
                    Some(_) => {}
                    // Released, the release taken by another thread.
                    None if left_button_up(&ctx.shared.borrow().gui) => break,
                    None => {
                        if memory.stopping() {
                            return;
                        }
                        if hand_out_generated(ctx, memory, crate::win32::inputhook::MSGF_SCROLLBAR).is_some() {
                            continue;
                        }
                        flush_paints(ctx, memory);
                        // (What another process asked of this one, #1533.)
                        crate::win32::remote::serve(ctx, memory);
                        memory.pump(true);
                    }
                }
            }
        }
        release_held_capture(ctx, memory, hwnd);
        send(ctx, memory, hwnd, message, 8, 0); // SB_ENDSCROLL
        return;
    }
    let (start, size) = thumb.unwrap();
    let grab = along - start;
    let mut current = pos;
    // The press itself says SB_THUMBTRACK with the thumb's place, before
    // the pointer moves (#926: "[the left button goes down]", then
    // "WM_HSCROLL code 5, the message's position 0; the bar's pos 0,
    // track pos 0"; Windows Server 2022 and 2025, run 50468784227).
    set_scroll_track(ctx, hwnd, vertical, Some(pos));
    send(ctx, memory, hwnd, message, make_long(5, pos), 0);
    flush_paints(ctx, memory);
    // (The thread's posted messages, timers and paints are handed out
    // meanwhile, MSGF_SCROLLBAR, #1696, ncmouse1600.c round r1696, run
    // 51351884421.)
    while let Some(event) = next_raw_input_held_handing(ctx, memory, crate::win32::inputhook::MSGF_SCROLLBAR) {
        if crate::win32::inputhook::filter_raw(ctx, memory, crate::win32::inputhook::MSGF_SCROLLBAR, hwnd, &event) {
            continue;
        }
        match event {
            RawInput::Move { x, y } => {
                let along = if vertical {
                    y - rect.top
                } else {
                    rtl::along_bar(reversed, rect.left, rect.right, x)
                };
                let track = length - 2 * arrow - size;
                let offset = (along - grab - arrow).clamp(0, track.max(0));
                let span =
                    (max - min + 1 - page.max(1) as i32 + if page == 0 { 0 } else { 1 }).max(1);
                let value = min
                    + if track > 0 {
                        (offset as i64 * span as i64 / track as i64) as i32
                    } else {
                        0
                    };
                if value != current {
                    current = value;
                    set_scroll_track(ctx, hwnd, vertical, Some(value));
                    send(ctx, memory, hwnd, message, make_long(5, value), 0);
                    flush_paints(ctx, memory);
                }
            }
            RawInput::Button {
                button: 0,
                down: false,
                ..
            } => break,
            _ => {}
        }
    }
    release_held_capture(ctx, memory, hwnd);
    set_scroll_track(ctx, hwnd, vertical, Some(current));
    send(ctx, memory, hwnd, message, make_long(4, current), 0);
    set_scroll_track(ctx, hwnd, vertical, None);
    send(ctx, memory, hwnd, message, 8, 0);
}

/// ReleaseCapture, if `hwnd` still has the mouse.
pub fn release_held_capture(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if ctx.shared.borrow().gui.capture == hwnd {
        set_capture(ctx, memory, 0);
    }
}

fn set_scroll_track(ctx: &ApiContext, hwnd: u32, vertical: bool, value: Option<i32>) {
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        window.scroll_track[vertical as usize] = value;
    }
}

/// GetScrollInfo's nTrackPos of a window's own bar (0 the horizontal one,
/// 1 the vertical): where its thumb is dragged to, else its position
/// (#898: Windows Server 2022 and 2025, run 50468784227: while the thumb
/// is dragged the position stays what the window last set and nTrackPos
/// goes with the pointer, as WM_xSCROLL's high word does; otherwise the
/// two are the same).
pub fn scroll_track_pos(ctx: &ApiContext, hwnd: u32, bar: usize) -> i32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.scroll_track[bar & 1].unwrap_or(w.scroll[bar & 1].2))
}
