//! DPI virtualization (#1771): a DPI-unaware program at a screen scale
//! above 100 %.
//!
//! **What Windows does** (Microsoft's documentation, "High DPI Desktop
//! Application Development on Windows" and "DPI Awareness Mode
//! Virtualization"; the oracle's runner cannot change its scale, see
//! `scripts/windows-oracle/notes/dpi23.md`, run 51446078836): an unaware
//! process (context -1 or -5) is told 96 DPI and sees a logical desktop of
//! the physical one divided by the scale. Its windows' rectangles, the
//! pointer, the screen's size, the work area and the monitor are all in
//! those logical units; its top-level windows are drawn at that size and
//! the window manager shows each stretched by the scale (bilinear, so
//! slightly blurred: the frame and caption too), and input is mapped back.
//! A system-aware or per-monitor-aware process is not touched, nor is
//! anything at 100 %. The low-level hooks get physical points (MSLLHOOKSTRUCT's
//! documentation: per-monitor-aware screen coordinates). OTW also answers
//! GetDeviceCaps(DESKTOPHORZRES, DESKTOPVERTRES) and EnumDisplaySettings
//! with the physical screen, as programs that detect the scale rely on;
//! that is not in Microsoft's documentation and the oracle could not
//! measure it.
//!
//! **In OTW** the process keeps everything in its own logical units, as
//! it always did (`gui.screen`, its windows, `gui.cursor`): only where its
//! state meets the desktop's (the physical screen) is it translated, each
//! way in one place here. The desktop gives a program the physical screen
//! by [`set_host_screen`] (its `gui.screen` becomes the logical one), its
//! mouse input by [`push_input`], asks which window is at a physical point
//! by [`top_level_at`], places a window on the screen by [`host_rect`],
//! and composes it with `gdi::stretched`. The published view (`published::
//! View`) carries the stretch, so pointing at a busy program and drags
//! between programs are mapped too.
//!
//! **Rounding.** A logical coordinate `v` is physical `dpi::scale(v)`
//! (MulDiv, a half away from 0): the left or top edge of the logical
//! pixel. The logical pixel a physical one shows is the one whose span
//! `[scale(v), scale(v + 1))` holds it ([`to_logical`]), so a point is in a
//! logical rectangle exactly when its physical point is in the physical
//! one, and logical to physical and back is the same point. Sizes (the
//! screen, the work area) are `dpi::unscale`d, as MulDiv does them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::dpi::{self, BASE_DPI};
use crate::win32::gfx::Rect;
use crate::win32::{GuiState, RawInput};

#[cfg(test)]
#[path = "virtualized_tests.rs"]
mod tests;

// ── The mapping ──────────────────────────────────────────────────────────

/// Logical `v` at `dpi`, physical: its pixel's left (or top) edge.
pub fn to_physical(v: i32, dpi: u32) -> i32 {
    dpi::scale(v, dpi)
}

/// The logical pixel whose physical span at `dpi` holds physical `p`.
pub fn to_logical(p: i32, dpi: u32) -> i32 {
    if dpi <= BASE_DPI {
        return p;
    }
    let mut v = dpi::unscale(p, dpi);
    while to_physical(v, dpi) > p {
        v -= 1;
    }
    while to_physical(v + 1, dpi) <= p {
        v += 1;
    }
    v
}

pub fn point_to_physical((x, y): (i32, i32), dpi: u32) -> (i32, i32) {
    (to_physical(x, dpi), to_physical(y, dpi))
}

pub fn point_to_logical((x, y): (i32, i32), dpi: u32) -> (i32, i32) {
    (to_logical(x, dpi), to_logical(y, dpi))
}

/// A logical rectangle's physical one (each edge mapped).
pub fn rect_to_physical(r: Rect, dpi: u32) -> Rect {
    Rect::new(to_physical(r.left, dpi), to_physical(r.top, dpi), to_physical(r.right, dpi), to_physical(r.bottom, dpi))
}

// ── A process ────────────────────────────────────────────────────────────

/// The scale a process's windows are stretched by, as a DPI: the system
/// DPI for a DPI-unaware process when it is above 96; None otherwise (not
/// virtualized).
pub fn stretch(gui: &GuiState) -> Option<u32> {
    let system = dpi::system_dpi();
    (system > BASE_DPI && dpi::awareness_of(dpi::process(gui).context) == 0).then_some(system)
}

/// The physical screen the desktop gave the process (`gui.ext`); its
/// `gui.screen` is its own view of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostScreen(pub Option<(i32, i32)>);

/// The screen a process of `stretch` is told of a physical `host`.
pub fn program_screen(host: (i32, i32), stretch: Option<u32>) -> (i32, i32) {
    match stretch {
        Some(dpi) => (dpi::unscale(host.0, dpi), dpi::unscale(host.1, dpi)),
        None => host,
    }
}

/// The desktop's screen is `host` (physical): kept, and the process's
/// `gui.screen` made its view of it. The screen it is told (to compare
/// with the one it had).
pub fn set_host_screen(gui: &mut GuiState, host: (i32, i32)) -> (i32, i32) {
    gui.ext.get_mut::<HostScreen>().0 = Some(host);
    let screen = program_screen(host, stretch(gui));
    gui.screen = screen;
    screen
}

/// The physical screen: the desktop's, else (no desktop told it: the
/// headless runner, a test) the process's own.
pub fn host_screen(gui: &GuiState) -> (i32, i32) {
    gui.ext.find::<HostScreen>().and_then(|h| h.0).unwrap_or(gui.screen)
}

/// The process's awareness changed (its manifest, its first awareness
/// call): its screen follows (logical when it is unaware, else the
/// physical one).
pub fn refresh(gui: &mut GuiState) {
    if let Some(host) = gui.ext.find::<HostScreen>().and_then(|h| h.0) {
        gui.screen = program_screen(host, stretch(gui));
    }
}

/// The taskbar's height as the process sees it: the physical one, or for
/// a virtualized process what is left of its logical screen under the
/// physical work area's bottom, logical.
pub fn taskbar_height(gui: &GuiState) -> i32 {
    let physical = crate::win32::user::taskbar_height();
    match stretch(gui) {
        Some(dpi) => gui.screen.1 - dpi::unscale(host_screen(gui).1 - physical, dpi),
        None => physical,
    }
}

// ── Where the process meets the desktop ──────────────────────────────────

/// A point of the process's (logical), on the screen.
pub fn host_point(gui: &GuiState, point: (i32, i32)) -> (i32, i32) {
    match stretch(gui) {
        Some(dpi) => point_to_physical(point, dpi),
        None => point,
    }
}

/// A point of the screen, as the process sees it.
pub fn program_point(gui: &GuiState, point: (i32, i32)) -> (i32, i32) {
    match stretch(gui) {
        Some(dpi) => point_to_logical(point, dpi),
        None => point,
    }
}

/// A rectangle of the process's, on the screen.
pub fn host_rect(gui: &GuiState, rect: Rect) -> Rect {
    match stretch(gui) {
        Some(dpi) => rect_to_physical(rect, dpi),
        None => rect,
    }
}

/// The desktop's input event (at physical points), as the process gets
/// it.
pub fn program_input(gui: &GuiState, event: RawInput) -> RawInput {
    let Some(dpi) = stretch(gui) else { return event };
    let at = |x: i32, y: i32| point_to_logical((x, y), dpi);
    match event {
        RawInput::Move { x, y } => {
            let (x, y) = at(x, y);
            RawInput::Move { x, y }
        }
        RawInput::Button { x, y, button, down } => {
            let (x, y) = at(x, y);
            RawInput::Button { x, y, button, down }
        }
        RawInput::Wheel { x, y, delta, horizontal } => {
            let (x, y) = at(x, y);
            RawInput::Wheel { x, y, delta, horizontal }
        }
        other => other,
    }
}

/// Give the process the desktop's input event (`GuiState::push_input`,
/// its points made the process's).
pub fn push_input(gui: &mut GuiState, event: RawInput) {
    let event = program_input(gui, event);
    gui.push_input(event);
}

/// [`push_input`] of what the desktop routes: a move takes the place of
/// one still waiting last in the queue, so that a program slower than the
/// mouse goes to where the pointer is, not through where it was.
pub fn push_routed(gui: &mut GuiState, event: RawInput) {
    if let (RawInput::Move { .. }, Some(RawInput::Move { .. })) = (event, gui.input.back()) {
        gui.input.pop_back();
    }
    push_input(gui, event);
}

/// The desktop routes the user's input to program `shared`:
/// [`push_routed`], or [`push_input`] when it was `owed` it (its lock was
/// busy), and the user works in it now (`foreground::input_given`).
pub fn route(shared: &mut crate::win32::SharedState, event: RawInput, owed: bool) {
    crate::win32::foreground::input_given(shared.pid, &event);
    if owed {
        push_input(&mut shared.gui, event);
    } else {
        push_routed(&mut shared.gui, event);
    }
}

/// The process's top-level window at physical point (x, y)
/// (`user::top_level_at`).
pub fn top_level_at(gui: &GuiState, x: i32, y: i32) -> Option<u32> {
    let (x, y) = program_point(gui, (x, y));
    crate::win32::user::top_level_at(gui, x, y)
}
