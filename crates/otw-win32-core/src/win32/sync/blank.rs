//! The wait for the display's next vertical blank: DwmFlush and
//! IDXGIOutput::WaitForVBlank.
//!
//! How long that is follows from when the call is made. A thread that
//! comes off the CPU in the wait makes its call again, and reckoned anew
//! the wait was another one, with a time limit of its own (a wait goes on
//! only as the same wait, its timeout included): at each blank the thread
//! began to wait for the next. Firefox's vertical-blank thread stayed so in
//! one WaitForVBlank for up to several seconds, and as Firefox draws at its
//! ticks, a menu opened that much late (#2288). The call made again waits
//! for the blank it first came for.

use super::*;

/// The call `made_again` knows the wait by; its step is the milliseconds
/// it waits.
const CALL: &str = "the vertical blank";

/// Milliseconds from `now` (ms) to the next vertical blank of a 60 Hz
/// display: 1 to 16, never 0.
fn vblank_wait(now: u64) -> u32 {
    let period = 16;
    (period - now % period) as u32
}

/// Wait until the next vertical blank. False when the thread came off the
/// CPU: its call is made again, and goes on waiting for the same blank.
pub fn wait_for_blank(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> bool {
    let thread = memory.current_thread();
    let ms = made_again(ctx, thread, CALL, &[]).unwrap_or_else(|| vblank_wait(ctx.shared.borrow().ticks()));
    let waited = pause(ctx, memory, ms);
    if !waited {
        came_off_in(ctx, thread, CALL, &[], ms);
    }
    waited
}

/// What the tests of the calls that wait for the blank share, those of the
/// crates above this one too.
#[cfg(any(test, feature = "testing"))]
#[path = "blank_testing.rs"]
pub mod testing;

#[cfg(test)]
#[path = "blank_tests.rs"]
mod tests;
