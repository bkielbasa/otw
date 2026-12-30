//! How long frames take and how much of the screen they are, reported now
//! and then in the log (OTW_PROFILE; the About page's counters are
//! `frames`').

use super::damage::Whole;
use super::present::Sent;
use crate::log;

/// A report every this many frames.
const EVERY: u64 = 200;

#[derive(Default)]
pub(super) struct FrameStats {
    pub frames: u64,
    /// Since the last report.
    paint_us: u64,
    show_us: u64,
    sent: Sent,
    counted: u64,
}

impl FrameStats {
    /// A frame that `sent` this to the screen. `whole`: why frames were
    /// whole ones since the last report, taken when it is made.
    pub fn add(&mut self, paint_us: u64, show_us: u64, sent: Sent, whole: impl FnOnce() -> Whole) {
        self.frames += 1;
        self.counted += 1;
        self.paint_us += paint_us;
        self.show_us += show_us;
        self.sent.rows += sent.rows;
        self.sent.pixels += sent.pixels;
        self.sent.compared += sent.compared;
        if self.frames % EVERY != 1 {
            return;
        }
        let whole = whole();
        if crate::profile::on() {
            let n = self.counted as usize;
            log!(
                "OTW kernel: frames: {} so far; of the last {n} on average {} us painting, {} us showing, {} rows changed, {} pixels compared with the screen, {} sent; whole for the shell {}, for the windows {}, for the second {}",
                self.frames,
                self.paint_us / self.counted,
                self.show_us / self.counted,
                self.sent.rows / n,
                self.sent.compared / n,
                self.sent.pixels / n,
                whole.shell,
                whole.windows,
                whole.second
            );
        }
        (self.paint_us, self.show_us, self.sent, self.counted) = (0, 0, Sent::default(), 0);
    }
}
