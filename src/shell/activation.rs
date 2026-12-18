//! What becomes of the program in use when the shell takes the keyboard
//! and gives it back (#654).
//!
//! On Windows the shell's windows (Run, a message box, the folder window)
//! are windows like any other: one that comes up becomes the foreground
//! window, so the program that had it is deactivated (WM_NCACTIVATE,
//! WM_ACTIVATE, WM_ACTIVATEAPP, WM_KILLFOCUS: its title bar greys, its
//! caret goes). When a dialog the shell put up over the program closes,
//! the window under it, the program's, is activated again and gets the
//! focus back, as Alt+Tab back to it would. A dialog that started a
//! program (Run) leaves the foreground to that program.
//!
//! The desktop asks [`Activation::step`] every step with the shell's state
//! and does what it answers.

/// Who had the foreground when the shell took the keyboard, to give it
/// back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Handback {
    pid: u32,
    hwnd: u32,
    /// The shell's count of programs it started, then.
    launches: u64,
}

/// What the desktop does with the programs this step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Nothing.
    None,
    /// The shell took the keyboard: the programs' active windows become
    /// inactive.
    Deactivate,
    /// The shell's dialog closed: window `hwnd` of process `pid` becomes
    /// the foreground window and is activated again.
    GiveBack { pid: u32, hwnd: u32 },
}

/// Whether the shell had the keyboard at the last step, and to whom it
/// goes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Activation {
    held: bool,
    give_back: Option<Handback>,
}

impl Default for Activation {
    /// At start the shell has the keyboard (no program runs yet).
    fn default() -> Self {
        Activation { held: true, give_back: None }
    }
}

impl Activation {
    /// Whether the shell had the keyboard at the last step (no program's
    /// window shows as the one in use).
    pub fn held(&self) -> bool {
        self.held
    }

    /// A step. `shell_focused`: `Shell::has_focus`; `dialog_only`: the
    /// shell has it only for a dialog over the program in use
    /// (`Shell::dialog_over_program`); `running`: programs run;
    /// `foreground`: who has the foreground now (process, window; 0: the
    /// shell); `launches`: how many programs the shell started so far.
    pub fn step(&mut self, shell_focused: bool, dialog_only: bool, running: bool, foreground: (u32, u32), launches: u64) -> Change {
        let was = self.held;
        self.held = shell_focused;
        match (was, shell_focused) {
            (false, true) => {
                if !running {
                    self.give_back = None;
                    return Change::None;
                }
                let (pid, hwnd) = foreground;
                // (A program whose window in use was minimized, or closed,
                // has none to get back: #698.)
                self.give_back = (dialog_only && pid != 0 && hwnd != 0).then_some(Handback { pid, hwnd, launches });
                Change::Deactivate
            }
            (true, true) => {
                // The dialog gave way to the shell's own windows (the
                // folder window, the desktop): nothing goes back.
                if !dialog_only {
                    self.give_back = None;
                }
                Change::None
            }
            (true, false) => match self.give_back.take() {
                // Nobody took the foreground meanwhile, and the dialog
                // started no program (which takes it itself).
                Some(h) if running && foreground.0 == 0 && launches == h.launches => Change::GiveBack { pid: h.pid, hwnd: h.hwnd },
                _ => Change::None,
            },
            (false, false) => Change::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTEPAD: (u32, u32) = (0x40, 0x1_0010);

    /// The program in use, then a dialog over it (Run, a message box):
    /// deactivated; the dialog closes: the same window back.
    #[test]
    fn a_dialog_deactivates_the_program_and_gives_it_back() {
        let mut a = Activation::default();
        assert_eq!(a.step(false, false, true, NOTEPAD, 3), Change::None, "the program in use");
        assert!(!a.held());
        assert_eq!(a.step(true, true, true, NOTEPAD, 3), Change::Deactivate);
        assert!(a.held());
        // (The desktop made the shell the foreground.)
        assert_eq!(a.step(true, true, true, (0, 0), 3), Change::None, "while it is up");
        assert_eq!(a.step(false, false, true, (0, 0), 3), Change::GiveBack { pid: NOTEPAD.0, hwnd: NOTEPAD.1 });
        assert_eq!(a.step(false, false, true, NOTEPAD, 3), Change::None, "once");
        // A second dialog (an Esc then another Win+R): again.
        assert_eq!(a.step(true, true, true, NOTEPAD, 3), Change::Deactivate);
        assert_eq!(a.step(false, false, true, (0, 0), 3), Change::GiveBack { pid: NOTEPAD.0, hwnd: NOTEPAD.1 });
    }

    /// Run started a program: that one takes the foreground, the old one
    /// stays inactive. So when another program took it meanwhile.
    #[test]
    fn nothing_goes_back_after_a_launch_or_to_a_taken_foreground() {
        let mut a = Activation::default();
        a.step(false, false, true, NOTEPAD, 3);
        assert_eq!(a.step(true, true, true, NOTEPAD, 3), Change::Deactivate);
        assert_eq!(a.step(false, false, true, (0, 0), 4), Change::None, "Run started one");
        a.step(true, true, true, NOTEPAD, 4);
        assert_eq!(a.step(false, false, true, (0x50, 0x2_0000), 4), Change::None, "another took the foreground");
    }

    /// The shell's own windows (the desktop, the folder window, Task
    /// Manager) deactivate the programs as before; the program comes back
    /// only when the user picks it (a click, its taskbar button).
    #[test]
    fn the_shells_own_windows_give_nothing_back() {
        let mut a = Activation::default();
        a.step(false, false, true, NOTEPAD, 1);
        assert_eq!(a.step(true, false, true, NOTEPAD, 1), Change::Deactivate);
        assert_eq!(a.step(false, false, true, (0, 0), 1), Change::None);
        // A dialog that gave way to the folder window ("Open folder").
        a.step(true, true, true, NOTEPAD, 1);
        a.step(true, false, true, (0, 0), 1);
        assert_eq!(a.step(false, false, true, (0, 0), 1), Change::None);
        // A dialog over the desktop (the shell had the keyboard already).
        a.step(true, false, true, (0, 0), 1);
        a.step(true, true, true, (0, 0), 1);
        assert_eq!(a.step(false, false, true, (0, 0), 1), Change::None);
    }

    /// #698: a dialog over the desktop while the program's window that
    /// had the foreground is minimized (the foreground window is none
    /// then): nothing goes back, so nothing is brought back from the
    /// taskbar.
    #[test]
    fn nothing_goes_back_to_a_program_without_a_foreground_window() {
        let mut a = Activation::default();
        a.step(false, false, true, (NOTEPAD.0, 0), 3);
        assert_eq!(a.step(true, true, true, (NOTEPAD.0, 0), 3), Change::Deactivate);
        assert_eq!(a.step(false, false, true, (0, 0), 3), Change::None);
    }

    /// With no program running there is nothing to deactivate or give
    /// back; nor to one that ended while the dialog was up.
    #[test]
    fn without_programs_nothing_changes() {
        let mut a = Activation::default();
        assert_eq!(a.step(true, true, false, (0, 0), 0), Change::None);
        a.step(false, false, false, (0, 0), 0);
        assert_eq!(a.step(true, true, false, (0, 0), 0), Change::None);
        assert_eq!(a.step(false, false, false, (0, 0), 0), Change::None);
        a.step(false, false, true, NOTEPAD, 0);
        a.step(true, true, true, NOTEPAD, 0);
        assert_eq!(a.step(false, false, false, (0, 0), 0), Change::None, "it ended (Hung: Close)");
    }
}
