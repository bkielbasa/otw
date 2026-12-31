//! The caret and the keyboard focus.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// CreateCaret: `hwnd` owns the system caret now, `width` by `height`
/// pixels (0: a pixel), at its client area's origin, hidden until
/// ShowCaret. `bitmap` is its look (#630): NULL a solid block, 1 grey,
/// else a bitmap's pixels (its size, not `width` and `height`).
pub fn create_caret(ctx: &ApiContext, hwnd: u32, bitmap: u32, width: i32, height: i32) {
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let (look, width, height) = match bitmap {
        0 => (caret::Look::Solid, width.max(1), height.max(1)),
        1 => (caret::Look::Grey, width.max(1), height.max(1)),
        handle => match shared.gdi.objects.get(&handle) {
            Some(gdi::GdiObject::Bitmap(b)) if b.surface.width > 0 && b.surface.height > 0 => {
                let mono = b.surface.is_mono();
                let pixels = b.surface.pixels.iter().map(|&p| if mono && p & 0xFF_FFFF != 0 { 0xFF_FFFF } else { p & 0xFF_FFFF }).collect();
                (caret::Look::Bitmap { width: b.surface.width, height: b.surface.height, pixels: std::sync::Arc::new(pixels) }, b.surface.width, b.surface.height)
            }
            _ => (caret::Look::Solid, width.max(1), height.max(1)),
        },
    };
    let gui = &mut shared.gui;
    let was_shown = gui.caret.5;
    gui.caret = (hwnd, 0, 0, width, height, false);
    gui.caret_hides = 1;
    gui.caret_look = look;
    // The user's blink time (#655; what SetCaretBlinkTime set this
    // session goes over it as the caret is drawn).
    gui.caret_blink = caret::user_blink_ms("HKEY_CURRENT_USER");
    gui.caret_since = caret::now_us();
    gui.caret_paint = 0;
    if was_shown {
        gui.mark_layer_dirty();
    }
}

/// ShowCaret (`show`) or HideCaret of `hwnd`'s caret (0: whichever
/// window has it): false when the caret is another window's or there is
/// none. Hiding counts: it shows again after as many ShowCarets. Shown
/// again, it begins its blink on.
pub fn show_caret(ctx: &ApiContext, hwnd: u32, show: bool) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    if gui.caret.0 == 0 || (hwnd != 0 && hwnd != gui.caret.0) {
        return false;
    }
    if show {
        if gui.caret_hides == 0 {
            return true;
        }
        gui.caret_hides -= 1;
    } else {
        gui.caret_hides += 1;
    }
    let shown = gui.caret_hides == 0;
    if shown != gui.caret.5 {
        gui.caret.5 = shown;
        gui.caret_since = caret::now_us();
        gui.mark_layer_dirty();
    }
    true
}

/// SetCaretPos: the caret moves (in its window's client area) and begins
/// its blink on, as Windows' does; false without a caret.
pub fn set_caret_pos(ctx: &ApiContext, x: i32, y: i32) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    if gui.caret.0 == 0 {
        return false;
    }
    if (gui.caret.1, gui.caret.2) != (x, y) {
        gui.caret.1 = x;
        gui.caret.2 = y;
        gui.caret_since = caret::now_us();
        if gui.caret.5 {
            gui.mark_layer_dirty();
        }
    }
    true
}

/// DestroyCaret; `hwnd` non-zero: only if that window has it (a control
/// losing the focus gives up its own caret, not another's).
pub fn destroy_caret(ctx: &ApiContext, hwnd: u32) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    end_caret(&mut shared.gui, hwnd)
}

pub(super) fn end_caret(gui: &mut GuiState, hwnd: u32) -> bool {
    if gui.caret.0 == 0 || (hwnd != 0 && gui.caret.0 != hwnd) {
        return false;
    }
    if gui.caret.5 {
        gui.mark_layer_dirty();
    }
    gui.caret = (0, 0, 0, 0, 0, false);
    gui.caret_hides = 0;
    gui.caret_look = caret::Look::Solid;
    gui.caret_paint = 0;
    true
}

pub fn set_focus(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let previous = ctx.shared.borrow().gui.focus_hwnd;
    if hwnd == previous {
        return previous;
    }
    if hwnd != 0 {
        let (top, disabled) = {
            let shared = ctx.shared.borrow();
            (
                shared.gui.top_level_for(hwnd),
                shared.gui.window(hwnd).map(|w| w.disabled).unwrap_or(true),
            )
        };
        let Some(top) = top else {
            return 0;
        };
        if disabled {
            return 0;
        }
        // A WH_CBT hook may keep the focus where it is (HCBT_SETFOCUS,
        // #793).
        if cbt_refuses(ctx, memory, HCBT_SETFOCUS, hwnd, previous) {
            return 0;
        }
        if ctx.shared.borrow().gui.active_hwnd != top {
            activate(ctx, memory, top, 1);
            if ctx.shared.borrow().gui.focus_hwnd == hwnd {
                return previous;
            }
        }
    } else if cbt_refuses(ctx, memory, HCBT_SETFOCUS, 0, previous) {
        return 0;
    }
    focus_window(ctx, memory, hwnd)
}

/// Move the focus to `hwnd` (0: none): WM_KILLFOCUS, WM_SETFOCUS. Unlike
/// `SetFocus` it takes a disabled window: activation gives the window
/// activated the focus whether or not it is enabled, as Windows' does
/// (Wine's `set_focus_window` from `set_active_window`). Returns the window
/// that had it.
pub(super) fn focus_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> u32 {
    let previous = ctx.shared.borrow().gui.focus_hwnd;
    if hwnd == previous {
        return previous;
    }
    ctx.shared.borrow_mut().gui.focus_hwnd = hwnd;
    {
        // Themed client edges show the focus: both controls' frames again.
        let mut shared = ctx.shared.borrow_mut();
        if shared.uxtheme.themed {
            for changed in [previous, hwnd] {
                if let Some(window) = shared.gui.window_mut(changed) {
                    if window.ex_style & WS_EX_CLIENTEDGE != 0 && window.style & WS_CHILD != 0 {
                        window.nc_dirty = true;
                    }
                }
            }
        }
    }
    if std::env::var_os("OTW_TRACE_INPUT").is_some() {
        let class = ctx.shared.borrow().gui.window(hwnd).map(|w| w.class.clone()).unwrap_or_default();
        eprintln!("[input] focus {previous:#x} -> {hwnd:#x} {class:?} (thread {})", memory.current_thread());
    }
    if previous != 0 && is_window(ctx, previous) {
        send(ctx, memory, previous, WM_KILLFOCUS, hwnd, 0);
    }
    if hwnd != 0 && ctx.shared.borrow().gui.focus_hwnd == hwnd {
        send(ctx, memory, hwnd, WM_SETFOCUS, previous, 0);
    }
    ctx.shared.borrow_mut().gui.mark_dirty();
    previous
}

/// `SetWindowPos` core. Coordinates are parent-client (child) or screen.
#[allow(clippy::too_many_arguments)]
/// A drop-down combo box's window is its edit field only: the height it is
/// given sets how far its list drops down. The field is as high as the
/// combo's font (#569): `hwnd` 0 is one being made, in the System font
/// until WM_SETFONT.
pub(super) fn closed_combo_height(ctx: &ApiContext, hwnd: u32, combo: bool, style: u32) -> Option<i32> {
    const CBS_DROPDOWN: u32 = 2;
    (combo && style & 3 >= CBS_DROPDOWN).then(|| crate::win32::edit_fonts::combo_closed_height(ctx, hwnd))
}

/// A window of class `class`, whose procedure is `class_proc`, is a combo
/// box: a ComboBox, or a class a program made from it with the combo's
/// procedure (WinForms' superclass `WindowsForms10.COMBOBOX.app...`, #557).
pub(super) fn combo_class(ctx: &ApiContext, class: &str, class_proc: u32) -> bool {
    crate::win32::edit_fonts::is_combo_class(class) || ctx.procs.get(&class_proc).is_some_and(|name| name == "OTW_ComboBoxProc")
}
