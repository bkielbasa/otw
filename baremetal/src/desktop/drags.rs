//! The pointer while a button is held, from the reports to what is routed.
//! The moves and buttons are the program's that was pressed, or whose move
//! loop goes on, whatever is under the pointer (`holds`, #2510): asked of
//! the windows there, a scroll bar, a selection or a splitter dragged lost
//! the mouse over another program's window, and a report that ran ahead of
//! a dragged window onto another program's left the window behind (#2272).
//! The reports waiting while a window is dragged or sized are one move
//! (`moves`).

use super::*;

/// Whether window `hwnd` of program `id` is there to have the mouse (0:
/// the program itself, its window not known): not one that ended, is on a
/// desktop not shown, or destroyed the window. One whose lock is busy has
/// it still (its input is owed to it, #563).
fn has_pressed_window(list: &[Running], id: u64, hwnd: u32) -> bool {
    let Some(r) = list.iter().find(|r| r.id == id && on_screen(r) && !r.lock.abandoned()) else { return false };
    hwnd == 0 || look_state(r, Look::Input).is_none_or(|shared| shared.gui.window(hwnd).is_some())
}

/// The program one of whose threads is in the move/size loop of a window
/// held by the button, if any (read without its lock, `published`).
pub(super) fn move_program() -> Option<u64> {
    RUNNING.lock().unwrap().0.iter().find(|r| r.shown.moves_window()).map(|r| r.id)
}

impl Desktop {
    /// Whether a window goes with the pointer: a program's or the shell's,
    /// a button held.
    pub(super) fn window_held(&self) -> bool {
        self.input.buttons != 0 && (self.shell.window_held() || move_program().is_some())
    }

    /// The program that has the mouse while a button is held (`holds`).
    fn holder(&self) -> Option<u64> {
        let mover = move_program();
        self.press.holder(self.input.buttons, mover, |id, hwnd| has_pressed_window(&RUNNING.lock().unwrap().0, id, hwnd))
    }

    /// The pointer (where it is now; `moved`: it was elsewhere), `flags`'
    /// buttons and the wheel, carried out if a program has the mouse: its
    /// DoDragDrop's until the drop, the wheel too (as Windows' drag loop
    /// has it captured, #516), or its press or move loop's (`holder`), the
    /// wheel the window's under the pointer. The shell hears nothing of
    /// it. Whether the screen changed; None: no program has the mouse.
    pub(super) fn pointer_held(&mut self, moved: bool, flags: u8, wheel: i32, pan: i32) -> Option<bool> {
        if self.shell_owns_screen() {
            return None;
        }
        let dragging = drag_program();
        let id = dragging.or_else(|| self.holder())?;
        let ((x, y), held) = (self.input.pointer, self.input.buttons);
        if moved {
            self.to_program_id(id, RawInput::Move { x, y });
        }
        for (bit, button) in [(1u8, 0u8), (2, 1), (4, 2)] {
            if (flags ^ held) & bit != 0 {
                self.to_program_id(id, RawInput::Button { x, y, button, down: flags & bit != 0 });
            }
        }
        let changed = if dragging.is_some() { moved } else { self.wheel_turned(x, y, wheel, pan) | (flags != held) };
        self.buttons_now(flags);
        Some(changed)
    }

    /// The buttons down now that the report's events went to whom they go.
    pub(super) fn buttons_now(&mut self, flags: u8) {
        self.input.buttons = flags;
        self.press.buttons(flags);
        if flags == 0 {
            self.program_pressed = false;
        }
    }

    /// The wheel: the program under the pointer's, whoever has the mouse
    /// (capture2510), else the shell's (its lists scroll). Whether the
    /// shell changed.
    pub(super) fn wheel_turned(&mut self, x: i32, y: i32, wheel: i32, pan: i32) -> bool {
        let mut changed = false;
        for (notches, horizontal) in [(wheel, false), (pan, true)] {
            if notches == 0 {
                continue;
            }
            // (Alt+Tab's switcher, over the programs' windows too: on to
            // the next window.)
            if self.shell.switcher_drawn() {
                changed |= !horizontal && self.shell.wheel(x, y, notches);
            } else if !self.shell_owns_screen() && self.over_program(x, y) && !self.shell.top_window_at(x, y) {
                // (The shell's windows on top of the programs', the
                // picture viewer and the markup window, take it there. The
                // page it scrolls is shown at the display's rate, #2940.)
                self.rate.input(apic::now_us());
                self.to_program(RawInput::Wheel { x, y, delta: notches * WHEEL_DELTA, horizontal });
            } else if !horizontal {
                changed |= self.shell.wheel(x, y, notches);
            }
        }
        changed
    }

    /// The moves read and joined into one (`moves::Waiting`), carried out.
    /// Whether the shell changed.
    pub(super) fn carry_moves(&mut self) -> bool {
        match self.input.waiting.take() {
            Some((x, y)) => self.pointer_now(x, y, self.input.buttons, 0, 0),
            None => false,
        }
    }
}
