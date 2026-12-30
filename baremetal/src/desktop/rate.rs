//! Whether the programs' changes reach the screen at the display's rate
//! or at half of it (`frames::program_frame_due`'s `interactive`, #2940).
//! At the display's rate:
//! - while a mouse button is held and for [`POINTER_AFTER_US`] after the
//!   pointer moved (a window dragged, a scroll bar's thumb, #1770);
//! - for [`INPUT_AFTER_US`] after a key, a turn of the wheel or a button
//!   let go: a page scrolled by the wheel, by Page Down, the arrows or
//!   Space is drawn by its program 60 times a second for some hundred
//!   milliseconds after each, and a key held repeats only after half a
//!   second;
//! - with no input at all (an animation, a video), while the last
//!   [`CHEAP_RUN`] frames were each cheap: the programs' locks held for
//!   [`CHEAP_LOCKS_US`] at most and the whole frame done in
//!   [`CHEAP_FRAME_US`].
//!
//! Else at half the rate, so that the desktop takes the programs' locks
//! and the machine no more often than it did (#219, #270). The rate is
//! only how often a change may be shown: with nothing changed there is no
//! frame at either. Pure: the clock is passed in (microseconds); tested on
//! the host (`tests/baremetal_desktop_rate.rs`).

/// How long after the pointer last moved the user counts as moving it
/// (a mouse reports every 8 to 10 ms while it moves).
pub const POINTER_AFTER_US: u64 = 100_000;
/// How long after a key, a wheel turn or a button let go the program
/// counts as answering it: longer than the wait before a held key first
/// repeats (500 ms, `usb::hid::REPEAT_DELAY_US` and a PS/2 keyboard's as
/// it starts) and than a page's glide after one notch or one key.
pub const INPUT_AFTER_US: u64 = 600_000;
/// The longest a cheap frame holds the programs' locks (its "programs"
/// phase), microseconds: 60 of them a second hold them for 15 ms. A small
/// animation in a maximized Firefox as Mozilla ships it takes 75 to 110 at
/// 1920x1080 (a VM, #2940); a whole window copied, as for a video, 500 and
/// more.
pub const CHEAP_LOCKS_US: u64 = 250;
/// The longest a cheap frame takes from its first phase to the screen,
/// microseconds: 60 of them a second are 6 % of one processor. A frame's
/// work is in proportion to what changed (`damage`, #2995), so this is a
/// limit on that: a spinner's few thousand pixels are far below it, a page
/// scrolled or a video in a whole window far above, on a fast processor or
/// a slow one.
pub const CHEAP_FRAME_US: u64 = 1_000;
/// How many frames on end were cheap before the next ones come at the
/// display's rate: one dear frame, and the next this many come at half.
pub const CHEAP_RUN: u32 = 8;

/// What the desktop knows of the user's input and of its last frames.
#[derive(Debug, Default)]
pub struct Rate {
    moved_at: Option<u64>,
    input_at: Option<u64>,
    /// A button was held at the last look.
    held: bool,
    /// The cheap frames since the last dear one (no more than
    /// [`CHEAP_RUN`] are counted).
    cheap: u32,
}

impl Rate {
    pub const fn new() -> Self {
        Self { moved_at: None, input_at: None, held: false, cheap: 0 }
    }

    /// A key went down or up, or the wheel turned for a program, at `now`.
    pub fn input(&mut self, now: u64) {
        self.input_at = Some(now);
    }

    /// A frame was shown that held the programs' locks for `locks_us` and
    /// took `whole_us` in all. One of `upkeep` (all of the screen composed,
    /// or a surface copied, because a second had passed since) counts as
    /// neither cheap nor dear: there is one a second at either rate, and
    /// counted as dear it brought the eight after it to half the rate,
    /// every second (#2995).
    pub fn frame(&mut self, locks_us: u64, whole_us: u64, upkeep: bool) {
        if upkeep {
            return;
        }
        if locks_us <= CHEAP_LOCKS_US && whole_us <= CHEAP_FRAME_US {
            self.cheap = (self.cheap + 1).min(CHEAP_RUN);
        } else {
            self.cheap = 0;
        }
    }

    /// Whether the last frames were cheap enough for the display's rate
    /// with no input.
    pub fn cheap(&self) -> bool {
        self.cheap >= CHEAP_RUN
    }

    /// The desktop's look at `now`, the pointer `moved` since the last one
    /// or not, a mouse button `held` or not: whether a program's change is
    /// shown at the display's rate.
    pub fn fast(&mut self, now: u64, moved: bool, held: bool) -> bool {
        if moved {
            self.moved_at = Some(now);
        }
        // (A button let go: what it was let go on answers, a menu opens.)
        if self.held && !held {
            self.input_at = Some(now);
        }
        self.held = held;
        let within = |at: Option<u64>, span: u64| at.is_some_and(|at| now.saturating_sub(at) < span);
        held || within(self.moved_at, POINTER_AFTER_US) || within(self.input_at, INPUT_AFTER_US) || self.cheap()
    }
}
