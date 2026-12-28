//! Pointer moves while a window is dragged or sized (#2272): the reports
//! waiting when the desktop looks (a 1000 Hz mouse sends several while one
//! frame is made) are one move, to where the last of them put the pointer,
//! not one each: every move carried out takes the program's lock, or lays
//! the shell's window out. Only plain moves join, and only while a window
//! is held: a button or the wheel is where it happened, and what follows
//! the pointer's path (a pen's line) gets every point. Pure, tested on
//! the host.

/// The moves read but not carried out yet: where they put the pointer.
#[derive(Debug, Default)]
pub struct Waiting {
    at: Option<(i32, i32)>,
}

impl Waiting {
    pub const fn new() -> Self {
        Self { at: None }
    }

    /// Where the pointer is, the waiting moves counted in (`pointer`: as
    /// carried out): what a relative report starts from.
    pub fn pointer(&self, pointer: (i32, i32)) -> (i32, i32) {
        self.at.unwrap_or(pointer)
    }

    /// A report that puts the pointer at `at` on a `screen` of this size:
    /// whether it waits for the ones after it (`window_held`: a window
    /// goes with the pointer; `only_moved`: no button changed, no wheel
    /// turned). If not, the caller carries it out now, from where it is:
    /// it stands for those before it.
    pub fn join(&mut self, at: (i32, i32), screen: (i32, i32), window_held: bool, only_moved: bool) -> bool {
        let waits = window_held && only_moved;
        // (Kept on the screen report by report: one back from the edge
        // starts at the edge.)
        self.at = waits.then(|| (at.0.clamp(0, screen.0 - 1), at.1.clamp(0, screen.1 - 1)));
        waits
    }

    /// The one move to carry out, if any waits.
    pub fn take(&mut self) -> Option<(i32, i32)> {
        self.at.take()
    }
}
