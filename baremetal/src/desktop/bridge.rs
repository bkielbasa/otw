//! The test bridge's part of the desktop (#1787): the screen as the last
//! frame showed it (the copy the framebuffer is written from, without the
//! pointer), the About page's Display text, and the programs the bridge
//! was asked to run, started on the desktop's turn as Run starts them.

use alloc::string::String;
use alloc::vec::Vec;

use super::{Desktop, SHOWN};
use crate::log;

/// The screen's size, once a frame was shown.
pub fn screen_size() -> Option<(usize, usize)> {
    let shown = SHOWN.lock().unwrap();
    (shown.width > 0 && shown.height > 0).then_some((shown.width, shown.height))
}

/// The screen as shown: width, height and its pixels as 0x00RRGGBB.
/// (Copied out first: the desktop's next frame does not wait for the
/// conversion.)
pub fn screen() -> Option<(usize, usize, Vec<u32>)> {
    let (width, height, bgr, mut pixels) = {
        let shown = SHOWN.lock().unwrap();
        if shown.width == 0 || shown.height == 0 {
            return None;
        }
        (shown.width, shown.height, shown.bgr, shown.pixels.clone())
    };
    for pixel in pixels.iter_mut() {
        *pixel = crate::bridge::encode::to_rgb(*pixel, bgr);
    }
    Some((width, height, pixels))
}

/// Settings' About page's Display row.
pub fn display() -> String {
    super::display_summary()
}

impl Desktop {
    /// Programs the bridge was asked to run: as typed into Run, by the
    /// logged-on user.
    pub(super) fn bridge_step(&mut self) {
        while let Some(line) = crate::bridge::take_run() {
            match self.shell.run_from_bridge(&line) {
                Ok(()) => log!("OTW kernel: test bridge: ran {line} as Run does"),
                Err(why) => log!("OTW kernel: test bridge: did not run {line}: {why}"),
            }
            self.dirty = true;
        }
    }
}
