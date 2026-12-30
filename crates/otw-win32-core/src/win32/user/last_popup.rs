//! The last active popup of a window, and what the shell's switch to a
//! window activates (#3027).
//!
//! Measured on Windows Server 2022 and 2025 (run 52712883675,
//! `scripts/windows-oracle/lastpopup3027.c`):
//!
//! * `GetLastActivePopup` of an unowned window names whichever of it, its
//!   owned windows and theirs was active last: hidden and disabled ones
//!   too, not one that was never activated;
//! * `SetForegroundWindow` and `SwitchToThisWindow` activate the window
//!   named, popups or not: choosing the popup is the shell's own doing;
//! * Alt+Tab to a window goes to that last active popup when it is on show
//!   and enabled, else to the window itself.
//!
//! OTW sent the shell's switch to a program with a dialog open to its
//! disabled main window, and the keyboard went nowhere.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The longest chain of owners followed: a program can make a ring of them.
const DEPTH: usize = 64;

fn activated_at(window: &GuestWindow) -> u32 {
    window.props.iter().find(|(name, _)| name == ACTIVATED_PROP).map_or(0, |p| p.1)
}

/// The top-level window `top` is activated: it is marked as activated
/// ([`was_activated`]), and as the latest of all.
pub(crate) fn note_activated(gui: &mut GuiState, top: u32) {
    let next = gui.windows.iter().map(activated_at).max().unwrap_or(0).saturating_add(1);
    if let Some(window) = gui.window_mut(top) {
        window.props.retain(|(name, _)| name != ACTIVATED_PROP);
        window.props.push((ACTIVATED_PROP.into(), next));
    }
}

/// `GetLastActivePopup(hwnd)`, among this process's windows: `hwnd` itself
/// when it is a child or owned, or when nothing it owns was active since.
pub fn last_active_popup(gui: &GuiState, hwnd: u32) -> u32 {
    if gui.window(hwnd).is_none_or(|w| w.owner != 0 || w.style & WS_CHILD != 0) {
        return hwnd;
    }
    owned_order::group(&gui.windows, hwnd, true)
        .into_iter()
        .filter_map(|h| gui.window(h).map(|w| (activated_at(w), h)))
        .filter(|&(at, _)| at != 0)
        .max()
        .map_or(hwnd, |(_, h)| h)
}

/// Which of `hwnd` and `popup`, its last active popup, the shell's switch
/// to `hwnd` activates.
pub(super) fn switch_target(gui: &GuiState, hwnd: u32, popup: u32) -> u32 {
    if gui.window(popup).is_some_and(|w| w.visible && !w.disabled) {
        popup
    } else {
        hwnd
    }
}

/// The window the shell's switch to `hwnd` activates, as things are now.
pub fn shell_target(gui: &GuiState, hwnd: u32) -> u32 {
    switch_target(gui, hwnd, last_active_popup(gui, hwnd))
}

/// The shell switches to window `hwnd` of this program (0: its first on
/// the taskbar), whichever way the user chose it: its taskbar button, a
/// grouped button's list, Win+number, Alt+Tab, "Switch to it". The
/// program's own thread brings it back if minimized and activates it, or
/// its last active popup (`fetch_message`). The window that is then in
/// front, for the foreground to name.
///
/// One function for every way (#3027): LibreOffice does not disable its
/// main window under a dialog, so a way that activated the window named
/// lit the main window's title and left the dialog, and the keyboard, dead
/// (seen in the runner: LibreOffice 26.8.3, Tools > Options).
pub fn shell_switch(gui: &mut GuiState, hwnd: u32) -> u32 {
    let hwnd = if hwnd != 0 { hwnd } else { taskbar_windows(gui).next().map_or(0, |w| w.hwnd) };
    let target = shell_target(gui, hwnd);
    activate_from_taskbar(gui, hwnd);
    target
}

/// Somebody but the user at the shell asks for `hwnd` to be activated as
/// it is (another process's SetForegroundWindow, the foreground handed
/// on, the shell's dialog over it closed). The shell's switch to the same
/// window that its thread has not taken yet stays: the user's choice goes
/// to its last active popup, and this one would put the window itself in
/// front of an open dialog.
pub fn activate_plainly(gui: &mut GuiState, hwnd: u32) {
    if gui.pending_restore && gui.pending_activate == Some(hwnd) {
        return;
    }
    gui.pending_activate = Some(hwnd);
    gui.pending_restore = false;
}

/// The window whose taskbar button stands for the active window: itself,
/// or the nearest of its owners that has one.
pub fn active_task(gui: &GuiState) -> u32 {
    let mut at = gui.active_hwnd;
    for _ in 0..DEPTH {
        if taskbar_windows(gui).any(|w| w.hwnd == at) {
            return at;
        }
        match gui.window(at).map(|w| w.owner) {
            Some(owner) if owner != 0 => at = owner,
            _ => break,
        }
    }
    gui.active_hwnd
}
