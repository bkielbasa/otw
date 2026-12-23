//! The network card's status as the desktop reads it: the one the network
//! task last read, never the card itself (#1778).
//!
//! The desktop asks for the card's status on every step (the internet
//! check's network, the taskbar's icon, whether the connection is
//! metered). Reading it from the stack read the card's link from its
//! registers, and a register read can wait: measured in a VM while App
//! Center loaded its catalogue, the virtio card's link status (a read of
//! its configuration, which QEMU serves on its main thread) took 88-109 ms
//! several times a minute, and the dragged window froze that long. On
//! real hardware a device can be as slow to answer.
//!
//! So the network task, which reads the card anyway, keeps a status: a
//! new one [`REFRESH_US`] after the last ([`Snapshot::due`]), and at once
//! after the card's settings change. Readers take the kept one; only
//! before the first was kept does a reader read the card itself.

/// How old the kept status may get (µs).
pub const REFRESH_US: u64 = 250_000;

/// The last status read and when (µs since boot).
#[derive(Debug)]
pub struct Snapshot<T> {
    kept: Option<(T, u64)>,
}

impl<T: Clone> Snapshot<T> {
    pub const fn new() -> Self {
        Self { kept: None }
    }

    /// Keep `status`, read at `now_us`.
    pub fn store(&mut self, status: T, now_us: u64) {
        self.kept = Some((status, now_us));
    }

    /// Whether the network task should store a new status: none is kept,
    /// or the kept one is [`REFRESH_US`] old.
    pub fn due(&self, now_us: u64) -> bool {
        self.kept.as_ref().is_none_or(|(_, at)| now_us.saturating_sub(*at) >= REFRESH_US)
    }

    /// A reader's status: the one kept (None: none yet, the reader reads
    /// the card this once).
    pub fn kept(&self) -> Option<T> {
        self.kept.as_ref().map(|(status, _)| status.clone())
    }
}

impl<T: Clone> Default for Snapshot<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "card_snapshot_tests.rs"]
mod tests;
