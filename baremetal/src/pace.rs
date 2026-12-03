//! Long kernel work done in short spells.
//!
//! Kernel tasks are not preempted: one that runs for a long while keeps
//! every other task that waits for its CPU waiting, the desktop among
//! them (the profiler's report took the desktop's step up to 330 ms:
//! #105). Such work asks its `Pace` now and then whether it has run its
//! spell, and steps aside (lets the other tasks run) when it has.

/// How long a task runs between steps aside.
pub struct Pace {
    spell_us: u64,
    since: u64,
}

impl Pace {
    /// Work that runs at most `spell_us` microseconds at a time, from `now`.
    pub fn new(spell_us: u64, now: u64) -> Self {
        Self { spell_us, since: now }
    }

    /// Whether the work has run its spell by `now`: it steps aside now,
    /// and its next spell starts.
    pub fn due(&mut self, now: u64) -> bool {
        if now.saturating_sub(self.since) < self.spell_us {
            return false;
        }
        self.since = now;
        true
    }

    /// The work stepped aside at `now` for another reason (a line
    /// written): its next spell starts.
    pub fn restart(&mut self, now: u64) {
        self.since = now;
    }
}

#[cfg(test)]
mod tests {
    use super::Pace;

    /// Run `items` pieces of work each `cost_us` long on a pretend clock,
    /// asking a pace of `spell_us` after each: the longest run without a
    /// step aside, and how many steps aside.
    fn longest_spell(items: u64, cost_us: u64, spell_us: u64) -> (u64, u64) {
        let mut now = 1_000;
        let mut pace = Pace::new(spell_us, now);
        let (mut longest, mut started, mut asides) = (0, now, 0);
        for _ in 0..items {
            now += cost_us;
            if pace.due(now) {
                longest = longest.max(now - started);
                asides += 1;
                // The other tasks run for a while.
                now += 500;
                pace.restart(now);
                started = now;
            }
        }
        (longest.max(now - started), asides)
    }

    #[test]
    fn long_work_steps_aside_after_each_spell() {
        // The profiler's report: 65,536 samples, ~4 us each (about 260 ms
        // at once in the desktop's loop, #105): no spell over 2 ms.
        let (longest, asides) = longest_spell(65_536, 4, 2_000);
        assert!(longest <= 2_000, "{longest} us without stepping aside");
        assert!(asides >= 65_536 * 4 / 2_000 - 1, "{asides}");
    }

    #[test]
    fn short_work_never_steps_aside() {
        assert_eq!(longest_spell(100, 4, 2_000), (400, 0));
    }

    #[test]
    fn a_spell_counts_from_when_the_work_got_the_cpu_back() {
        let mut pace = Pace::new(2_000, 0);
        assert!(!pace.due(1_999));
        assert!(pace.due(2_000));
        // Other tasks ran for 10 ms; then a full spell again.
        pace.restart(12_000);
        assert!(!pace.due(13_999));
        assert!(pace.due(14_000));
    }
}
