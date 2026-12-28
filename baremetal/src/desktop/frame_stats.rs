//! How long frames take, reported now and then in the log (OTW_PROFILE;
//! the About page's counters are `frames`').

use crate::log;

#[derive(Default)]
pub(super) struct FrameStats {
    pub frames: u64,
    paint_us: u64,
    show_us: u64,
    rows: u64,
}

impl FrameStats {
    pub fn add(&mut self, paint_us: u64, show_us: u64, rows: usize) {
        self.frames += 1;
        self.paint_us += paint_us;
        self.show_us += show_us;
        self.rows += rows as u64;
        if self.frames % 200 == 1 && crate::profile::on() {
            log!(
                "OTW kernel: frames: {} so far; on average {} us painting, {} us showing, {} rows changed",
                self.frames,
                self.paint_us / self.frames,
                self.show_us / self.frames,
                self.rows / self.frames
            );
        }
    }
}
