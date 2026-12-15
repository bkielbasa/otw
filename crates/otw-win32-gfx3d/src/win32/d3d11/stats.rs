//! OTW_D3D_STATS=1 (#382): where Direct3D 11's time goes, summed over
//! every process and reported every 10 s. A profile of Firefox's GPU
//! process on a 4-CPU VM showed the machine half idle while WebRender
//! drew; these say why: how long the draws took and how much of that was
//! before the pixel stage (on the calling thread alone), which pixel
//! stages ran on one thread and why, and for those split across the
//! processors, how much of the threads' time went to shading, to waiting
//! for a helper to come, to waiting for the last band, and to gaps.
//! Also the time of every other Direct3D method, by name.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

/// How often the sums are reported.
const EVERY_US: u64 = 10_000_000;

/// Whether the statistics are kept (read once).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("OTW_D3D_STATS").is_ok_and(|v| v != "0"))
}

/// Why a draw's pixel stage ran on its own thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Alone {
    /// It covers fewer pixels than are worth splitting.
    Small,
    /// Too few rows for two bands.
    FewRows,
    /// Its pixel shader writes UAVs (or there is none).
    Uavs,
    /// One processor (OTW_DRAW_CPUS=1), or no helpers.
    OneCpu,
}

/// One part of a split pixel stage: the thread it ran on, and when it
/// started and ended (µs from when the job was posted).
#[derive(Clone, Copy, Debug)]
pub struct Part {
    pub thread: u64,
    pub start: u64,
    pub end: u64,
}

/// Where the threads' time of one split pixel stage went: `threads`
/// threads over `wall` µs, as shading (`busy`), waiting to start
/// (`late`: a helper came after the job was posted), waiting at the end
/// (`tail`: a thread had no part left while another still shaded), and
/// gaps between a thread's parts (it ran something else). Threads that
/// never came count as late for the whole job.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Split {
    pub wall: u64,
    pub threads: u64,
    pub busy: u64,
    pub late: u64,
    pub tail: u64,
    pub gaps: u64,
}

impl Split {
    /// The parts of a job that took `wall` µs and could run on `threads`.
    pub fn of(parts: &[Part], wall: u64, threads: usize) -> Split {
        let mut by_thread: BTreeMap<u64, Vec<Part>> = BTreeMap::new();
        for p in parts {
            by_thread.entry(p.thread).or_default().push(*p);
        }
        let threads = threads.max(by_thread.len()) as u64;
        let mut split = Split { wall, threads, ..Split::default() };
        for list in by_thread.values_mut() {
            list.sort_by_key(|p| p.start);
            let first = list[0].start.min(wall);
            let last = list.iter().map(|p| p.end).max().unwrap_or(0).min(wall);
            let busy: u64 = list.iter().map(|p| p.end.saturating_sub(p.start)).sum();
            split.busy += busy;
            split.late += first;
            split.tail += wall - last;
            split.gaps += (last - first).saturating_sub(busy);
        }
        // Threads that never took a part: idle all along.
        split.late += (threads - by_thread.len() as u64) * wall;
        split
    }
}

/// A draw: its time in all, the part before its pixel stage, and its
/// pixel stage (on one thread, or split).
#[derive(Clone, Copy, Debug)]
pub struct Draw {
    pub total: u64,
    pub before_pixels: u64,
    pub pixels: Pixels,
}

#[derive(Clone, Copy, Debug)]
pub enum Pixels {
    None,
    Alone(Alone, u64),
    Split(Split),
}

/// The sums since the last report.
#[derive(Default, Debug, Clone)]
pub struct Window {
    pub draws: u64,
    pub draw_us: u64,
    pub before_pixels_us: u64,
    /// Pixel stages on one thread, by why: count and µs.
    pub alone: BTreeMap<Alone, (u64, u64)>,
    pub splits: u64,
    pub split: Split,
    /// Other Direct3D methods: count and µs, by name.
    pub calls: BTreeMap<String, (u64, u64)>,
}

impl Window {
    pub fn add_draw(&mut self, draw: Draw) {
        self.draws += 1;
        self.draw_us += draw.total;
        self.before_pixels_us += draw.before_pixels;
        match draw.pixels {
            Pixels::None => {}
            Pixels::Alone(why, us) => {
                let e = self.alone.entry(why).or_default();
                e.0 += 1;
                e.1 += us;
            }
            Pixels::Split(s) => {
                self.splits += 1;
                let t = &mut self.split;
                t.wall += s.wall;
                t.threads += s.threads * s.wall;
                t.busy += s.busy;
                t.late += s.late;
                t.tail += s.tail;
                t.gaps += s.gaps;
            }
        }
    }

    /// The report for `elapsed` µs: a few lines.
    pub fn report(&self, elapsed: u64) -> Vec<String> {
        let ms = |us: u64| us / 1000;
        let pct = |part: u64, whole: u64| if whole == 0 { 0.0 } else { part as f64 * 100.0 / whole as f64 };
        let alone_us: u64 = self.alone.values().map(|v| v.1).sum();
        let mut lines = vec![format!(
            "[d3d stats] {} s: {} draws, {} ms ({:.0}% of the time); before the pixel stage {} ms ({:.0}%), pixel stage alone {} ms ({:.0}%), split {} ms ({:.0}%)",
            elapsed / 1_000_000,
            self.draws,
            ms(self.draw_us),
            pct(self.draw_us, elapsed),
            ms(self.before_pixels_us),
            pct(self.before_pixels_us, self.draw_us),
            ms(alone_us),
            pct(alone_us, self.draw_us),
            ms(self.split.wall),
            pct(self.split.wall, self.draw_us),
        )];
        if !self.alone.is_empty() {
            let whys: Vec<String> = self.alone.iter().map(|(why, (n, us))| format!("{why:?} {n} ({} ms)", ms(*us))).collect();
            lines.push(format!("[d3d stats] alone: {}", whys.join(", ")));
        }
        if self.splits > 0 {
            // `threads` holds thread-µs here.
            let s = &self.split;
            lines.push(format!(
                "[d3d stats] {} split: {:.2} threads on average of {:.2}; their time: shading {:.0}%, late {:.0}%, tail {:.0}%, gaps {:.0}%",
                self.splits,
                s.busy as f64 / s.wall.max(1) as f64,
                s.threads as f64 / s.wall.max(1) as f64,
                pct(s.busy, s.threads),
                pct(s.late, s.threads),
                pct(s.tail, s.threads),
                pct(s.gaps, s.threads),
            ));
        }
        let mut calls: Vec<(&String, &(u64, u64))> = self.calls.iter().collect();
        calls.sort_by_key(|(_, (_, us))| core::cmp::Reverse(*us));
        let top: Vec<String> = calls.iter().take(8).map(|(name, (n, us))| format!("{name} {n}x {} ms", ms(*us))).collect();
        if !top.is_empty() {
            lines.push(format!("[d3d stats] calls: {}", top.join(", ")));
        }
        lines
    }
}

struct State {
    window: Window,
    since: Option<Instant>,
}

static STATE: Mutex<State> = Mutex::new(State { window: Window { draws: 0, draw_us: 0, before_pixels_us: 0, alone: BTreeMap::new(), splits: 0, split: Split { wall: 0, threads: 0, busy: 0, late: 0, tail: 0, gaps: 0 }, calls: BTreeMap::new() }, since: None });

fn with(f: impl FnOnce(&mut Window)) {
    let report = {
        let mut state = STATE.lock().unwrap_or_else(|p| p.into_inner());
        let since = *state.since.get_or_insert_with(Instant::now);
        f(&mut state.window);
        let elapsed = since.elapsed().as_micros() as u64;
        if elapsed >= EVERY_US {
            state.since = Some(Instant::now());
            Some(core::mem::take(&mut state.window).report(elapsed))
        } else {
            None
        }
    };
    for line in report.into_iter().flatten() {
        eprintln!("{line}");
    }
}

/// A number for the calling thread (its id, hashed).
pub fn thread_key() -> u64 {
    struct Fnv(u64);
    impl core::hash::Hasher for Fnv {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, bytes: &[u8]) {
            for b in bytes {
                self.0 = (self.0 ^ *b as u64).wrapping_mul(0x100_0000_01b3);
            }
        }
    }
    let mut h = Fnv(0xcbf2_9ce4_8422_2325);
    core::hash::Hash::hash(&std::thread::current().id(), &mut h);
    core::hash::Hasher::finish(&h)
}

/// A draw finished.
pub fn draw(draw: Draw) {
    with(|w| w.add_draw(draw));
}

/// Another Direct3D method took `us`.
pub fn call(name: &str, us: u64) {
    with(|w| {
        // The name copied only the first time (#394).
        if !w.calls.contains_key(name) {
            w.calls.insert(name.to_string(), (0, 0));
        }
        if let Some(e) = w.calls.get_mut(name) {
            e.0 += 1;
            e.1 += us;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_split_job_s_idle_time_is_late_start_tail_and_gaps() {
        // Two threads over 100 µs: the caller shades 0-50 and 60-100 (a gap
        // of 10), a helper comes at 30 and is done at 70 (tail 30).
        let parts = [
            Part { thread: 1, start: 0, end: 50 },
            Part { thread: 1, start: 60, end: 100 },
            Part { thread: 2, start: 30, end: 70 },
        ];
        let s = Split::of(&parts, 100, 2);
        assert_eq!(s, Split { wall: 100, threads: 2, busy: 130, late: 30, tail: 30, gaps: 10 });
        assert_eq!(s.busy + s.late + s.tail + s.gaps, s.wall * s.threads, "every thread-µs is counted once");
    }

    #[test]
    fn helpers_that_never_came_are_late_all_along() {
        let parts = [Part { thread: 7, start: 0, end: 40 }];
        let s = Split::of(&parts, 40, 4);
        assert_eq!((s.busy, s.late, s.tail, s.gaps), (40, 120, 0, 0));
    }

    #[test]
    fn the_report_says_how_many_threads_shaded_on_average() {
        let mut w = Window::default();
        w.add_draw(Draw { total: 120, before_pixels: 20, pixels: Pixels::Split(Split { wall: 100, threads: 4, busy: 200, late: 100, tail: 80, gaps: 20 }) });
        w.add_draw(Draw { total: 10, before_pixels: 5, pixels: Pixels::Alone(Alone::Small, 5) });
        let lines = w.report(1_000_000);
        assert!(lines[0].contains("2 draws"), "{lines:?}");
        assert!(lines[1].contains("Small 1"), "{lines:?}");
        assert!(lines[2].contains("2.00 threads on average of 4.00"), "{lines:?}");
        assert!(lines[2].contains("shading 50%, late 25%, tail 20%, gaps 5%"), "{lines:?}");
    }
}
