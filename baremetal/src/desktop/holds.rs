//! Which program has the mouse while a button is held (#2510): the one the
//! button was pressed on, wherever the pointer goes, over another
//! program's windows and the shell's too, until every button is up. Not
//! only while it says it has the capture: on Windows a program that did
//! not call SetCapture has the moves and the release as well (they reach
//! none of its windows), and no other program gets them, whoever has the
//! foreground or calls SetCapture meanwhile (scripts/windows-oracle,
//! capture2510). So the desktop needs to know nothing of captures, and a
//! program that never lets one go, hangs or ends keeps the mouse no longer
//! than the user holds the button. Pure, tested on the host.

use core::cell::Cell;

/// The press that has the mouse: the program (the desktop's id) and its
/// top-level window pressed (0: not known, its lock was busy).
#[derive(Debug, Default)]
pub struct Press {
    on: Cell<Option<(u64, u32)>>,
}

impl Press {
    /// A press goes to `window` of `program`, `held` the buttons down
    /// before it: the first button's press has the mouse, one while
    /// another button is held (perhaps on the shell's) changes nothing.
    pub fn begin(&self, held: u8, program: u64, window: u32) {
        if held == 0 {
            self.on.set(Some((program, window)));
        }
    }

    /// The buttons down now: with none, the mouse is whose the window
    /// under the pointer is again.
    pub fn buttons(&self, down: u8) {
        if down == 0 {
            self.on.set(None);
        }
    }

    /// The program that gets a move or a button, `held` the buttons down
    /// before it: the one in the move/size loop of a window (`mover`: the
    /// loop may be another program's than the one pressed, #2272), else
    /// the one pressed, for as long as `there` says the window pressed is
    /// (the program ended, or destroyed it: the mouse is given back for
    /// good, as on Windows; a hidden window keeps it). None: whose the
    /// window under the pointer is.
    pub fn holder(&self, held: u8, mover: Option<u64>, there: impl FnOnce(u64, u32) -> bool) -> Option<u64> {
        if held == 0 {
            return None;
        }
        if mover.is_some() {
            return mover;
        }
        let (program, window) = self.on.get()?;
        if !there(program, window) {
            self.on.set(None);
            return None;
        }
        Some(program)
    }
}
