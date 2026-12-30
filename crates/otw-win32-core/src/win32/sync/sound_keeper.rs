//! One thread of a process keeps its sound's time (#2929).
//!
//! What a program is told of its sound (a WASAPI event set each device
//! period, a `waveOut` buffer done) is found at a look (`Dll::poll`): at
//! each call into the subsystem and by the threads that wait. So while
//! sound played, every sleep of a waiting thread was shortened to 3 ms
//! (`idle::limit`), whatever the thread waited for.
//!
//! With the threads on CPUs of their own that is one look every 3 ms *by
//! each waiting thread*, each under the process's lock. Shotcut 26.11
//! plays a clip with some forty threads asleep (Qt's pools, FFmpeg's
//! decoders, MLT): they came for the lock 333 times a second each, the
//! lock was never free, and the one thread the sound needs, SDL's, which
//! writes one device period per event and takes the lock half a dozen
//! times to do it, stood in the queue behind them: a clip played at a
//! fraction of its speed.
//!
//! Now one waiting thread, the keeper, sleeps the short sleeps and looks;
//! the others sleep until what they wait for wakes them, as with no
//! sound playing. The keeper is the first thread that goes to sleep with
//! no keeper there. When its wait ends it wakes another waiting thread
//! (`kobj::errand::wake_watcher`), which looks and, going back to sleep,
//! is the keeper from then on. A keeper that did not come back (ended in
//! its wait, or held up) is replaced by the next thread that sleeps once
//! its time ([`LEASE_MS`]) is up.
//!
//! Where the threads take turns on one host thread only the one on the
//! CPU sleeps, for all: nothing changes there.

use super::SyncState;

/// How long the keeper sleeps between two looks (ms).
pub(super) const LOOK_MS: u64 = 3;

/// How long a thread stays the keeper without coming back for another
/// sleep (ms): some looks' time, for a keeper kept off the lock a while.
pub(super) const LEASE_MS: u64 = 4 * LOOK_MS;

/// Whether `thread`, about to sleep at tick `now` with sound playing,
/// sleeps the short sleep: it is the keeper, or becomes it (none, or the
/// last one's time is up). `parallel`: the threads have CPUs of their
/// own; else every sleep is the short one.
pub(super) fn keeps(state: &mut SyncState, thread: u32, now: u64, parallel: bool) -> bool {
    if !parallel {
        return true;
    }
    match state.sound_keeper {
        Some((keeper, until)) if keeper != thread && now < until => false,
        _ => {
            state.sound_keeper = Some((thread, now + LEASE_MS));
            true
        }
    }
}

/// Whether `thread` is the keeper (it looks after its sleep).
pub(super) fn kept_by(state: &SyncState, thread: u32) -> bool {
    matches!(state.sound_keeper, Some((keeper, _)) if keeper == thread)
}

/// `thread`'s wait is over. Whether it was the keeper: there is none
/// now, and another waiting thread is to be woken to look.
pub(super) fn leaves(state: &mut SyncState, thread: u32) -> bool {
    if kept_by(state, thread) {
        state.sound_keeper = None;
        return true;
    }
    false
}

#[cfg(test)]
#[path = "sound_keeper_tests.rs"]
mod tests;
