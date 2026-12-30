//! How long input and the screen take (OTW_PROFILE): from a keyboard or
//! mouse interrupt to the desktop, from the desktop to the program, from a
//! key to the next frame that shows a program's change, and how long the
//! desktop goes between its steps. Reported with the profile.

use core::sync::atomic::{AtomicU64, Ordering};

pub struct Stat {
    name: &'static str,
    max: AtomicU64,
    sum: AtomicU64,
    count: AtomicU64,
}

impl Stat {
    const fn new(name: &'static str) -> Self {
        Self { name, max: AtomicU64::new(0), sum: AtomicU64::new(0), count: AtomicU64::new(0) }
    }

    pub fn add(&self, us: u64) {
        if !crate::profile::on() {
            return;
        }
        self.max.fetch_max(us, Ordering::Relaxed);
        self.sum.fetch_add(us, Ordering::Relaxed);
        self.count.fetch_add(1, Ordering::Relaxed);
    }
}

/// A keyboard or mouse byte: from its interrupt to the desktop reading it.
pub static PS2: Stat = Stat::new("ps2->desktop");
/// From one step of the desktop's loop to the next.
pub static STEP_GAP: Stat = Stat::new("desktop step gap");
/// A step's own work (not its sleep).
pub static STEP_WORK: Stat = Stat::new("desktop step work");
/// A frame: painting and showing it.
pub static FRAME: Stat = Stat::new("frame");
/// From a key given to a program to the first frame after the program
/// changed what it shows.
pub static KEY_TO_SCREEN: Stat = Stat::new("key->screen");
/// A sleep or a wait's time limit that ended: from when it was due to
/// when a CPU made the task ready (#3008; an idle CPU looks at its timer
/// tick, a busy one's tick leaves its program for it).
pub static SLEEP_LATE: Stat = Stat::new("sleeper late");
/// A task whose wait or sleep ended (by an event or by time), or a new
/// one: from ready to running on a CPU.
pub static WOKEN_RUN: Stat = Stat::new("woken->run");
/// Bytes from the keyboard and mouse lost: the desktop did not take them
/// in time.
pub static DROPPED: AtomicU64 = AtomicU64::new(0);

pub fn report() {
    if !crate::profile::on() {
        return;
    }
    let mut line = alloc::string::String::new();
    let queue = otw_vm::win32::input_delay_take();
    for stat in [&PS2, &STEP_GAP, &STEP_WORK, &FRAME, &KEY_TO_SCREEN, &SLEEP_LATE, &WOKEN_RUN] {
        let count = stat.count.swap(0, Ordering::Relaxed);
        let sum = stat.sum.swap(0, Ordering::Relaxed);
        let max = stat.max.swap(0, Ordering::Relaxed);
        if count > 0 {
            line += &alloc::format!("{} n {} avg {} max {} us; ", stat.name, count, sum / count, max);
        }
    }
    if queue.0 > 0 {
        line += &alloc::format!("desktop->program n {} avg {} max {} us; ", queue.0, queue.1 / queue.0, queue.2);
    }
    let dropped = DROPPED.swap(0, Ordering::Relaxed);
    if dropped > 0 {
        line += &alloc::format!("input bytes lost {dropped}; ");
    }
    if !line.is_empty() {
        crate::log!("OTW kernel: [latency] {line}");
    }
    // What the disk cost since the start (#1785).
    let disk = crate::disk_stats::describe(&crate::disk_stats::all());
    crate::log!("OTW kernel: [disk] {}", disk.replace('\n', "; "));
}
