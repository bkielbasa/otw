//! Long work done in short spells (#2929).
//!
//! On bare metal kernel code is not pre-empted, so a part of a parallel
//! job keeps its processor until it ends, and `run` only lets the other
//! tasks in between two parts. A draw is cut into a fixed number of parts
//! (sixteen on four processors), not into parts of a fixed length: with a
//! cheap pixel shader a part is a millisecond, with a dear one (a video
//! picture's colour conversion, a microsecond a pixel) it is ten or more,
//! on every processor at once. A thread woken meanwhile waits for a part's
//! end, and one that must run every 10 ms does not: the thread that
//! writes a program's sound a device period at a time (SDL's, for
//! Shotcut) missed periods at every draw, and what it did not write then
//! it never writes; the clip ran at 0.62 of its speed.
//!
//! So the work itself asks its [`Spell`] now and then (the rasterizer:
//! after each pair of rows) whether its spell is over, and steps aside
//! when it is. On a host the system pre-empts: nothing is done there.

/// How long a part runs between two steps aside (microseconds): what a
/// program's own code gets between two timer ticks.
pub const SPELL_US: u64 = 1_000;

/// The spell a long piece of work is in.
#[derive(Clone, Copy, Debug)]
pub struct Spell {
    since: u64,
}

impl Spell {
    /// A spell that began at `now` (microseconds on any steady clock).
    pub const fn starting(now: u64) -> Self {
        Self { since: now }
    }

    /// Whether the spell is over at `now`; the next one begins then.
    pub fn over(&mut self, now: u64) -> bool {
        if now.saturating_sub(self.since) < SPELL_US {
            return false;
        }
        self.since = now;
        true
    }

    /// A spell that begins now.
    pub fn begin() -> Self {
        Self::starting(now())
    }

    /// Step aside if the spell is over (the other ready tasks have the
    /// processor; with none, the work goes on at once); whether it was.
    /// Only where a wait would be allowed: not with a lock held that the
    /// tasks let in spin for.
    pub fn step(&mut self) -> bool {
        #[cfg(feature = "std")]
        return false;
        #[cfg(not(feature = "std"))]
        {
            let over = self.over(now());
            if over {
                super::super::bare::system().yield_now();
                // (What ran meanwhile is not this work's spell.)
                self.since = now();
            }
            over
        }
    }
}

fn now() -> u64 {
    #[cfg(feature = "std")]
    return 0;
    #[cfg(not(feature = "std"))]
    return super::super::bare::system().now_us();
}

#[cfg(test)]
#[path = "spell_tests.rs"]
mod tests;
