//! How often a program's changes reach the screen (#2940), on the host:
//! the kernel's own rules (`baremetal/src/desktop/rate.rs`, `frames.rs`,
//! `wake_rules.rs`: the kernel crate itself only builds for bare metal).
//! A desktop is played over a clock that is a number: its steps, sleeps
//! and timer ticks as the kernel's, a program that draws at given times,
//! input at given times, frames that cost what the test says. Frames,
//! waits and lock time are counted; nothing here takes real time.

extern crate alloc;

#[allow(dead_code)]
#[path = "../baremetal/src/desktop/frames.rs"]
mod frames;
#[allow(dead_code)]
#[path = "../baremetal/src/desktop/rate.rs"]
mod rate;
#[allow(dead_code)]
#[path = "../baremetal/src/desktop/wake_rules.rs"]
mod wake_rules;

use rate::{Rate, CHEAP_FRAME_US, CHEAP_LOCKS_US, CHEAP_RUN, INPUT_AFTER_US, POINTER_AFTER_US};
use std::cell::Cell;

/// The timer's tick: a sleep ends on the first one at or after its end.
const TICK: u64 = 1000;
const SECOND: u64 = 1_000_000;
/// A frame that holds the programs' locks for long and takes long: a
/// page scrolled, a large video.
const DEAR: (u64, u64) = (200, 5_000);
/// One that changes little: a spinner, a caret.
const CHEAP: (u64, u64) = (10, 300);

#[derive(Clone, Copy, PartialEq)]
enum In {
    /// The pointer moved.
    Move,
    /// A key, or the wheel turned over a program.
    Key,
}

/// What a run showed.
#[derive(Default)]
struct Shown {
    /// When each frame was drawn.
    frames: Vec<u64>,
    /// For each frame that showed a program's change: how long the change
    /// had waited.
    waits: Vec<u64>,
    /// How long the programs' locks were held, all frames together.
    locks: u64,
    /// The latest a frame came after it was due (of those that came less
    /// than half a period late, `frames::frame_slot`).
    late: u64,
}

impl Shown {
    fn within(&self, from: u64, to: u64) -> usize {
        self.frames.iter().filter(|&&at| at >= from && at < to).count()
    }

    fn worst_wait(&self) -> u64 {
        self.waits.iter().copied().max().unwrap_or(0)
    }

    /// The times between the frames.
    fn gaps(&self) -> Vec<u64> {
        self.frames.windows(2).map(|pair| pair[1] - pair[0]).collect()
    }
}

/// The desktop's task: `before` as it decided before #2940 (the display's
/// rate only for 100 ms after the pointer moved, its sleep ending when a
/// frame may be due only then).
struct Desk {
    before: bool,
    rate: Rate,
    moved_at: Option<u64>,
    last_frame: u64,
    now: u64,
    /// What a step does besides drawing takes this long.
    step_us: u64,
}

impl Desk {
    /// Awake between two ticks, long after its last frame.
    fn new(before: bool) -> Self {
        Desk { before, rate: Rate::new(), moved_at: None, last_frame: 0, now: 5 * SECOND + 300, step_us: 0 }
    }

    /// Its steps until `until`: a program draws at each of `draws`, input
    /// comes at each of `inputs` (both in order), frame `n` (from 0)
    /// costs `cost(n)`: (with the programs' locks, in all).
    fn run(&mut self, until: u64, draws: &[u64], inputs: &[(u64, In)], cost: impl Fn(usize) -> (u64, u64)) -> Shown {
        let mut shown = Shown::default();
        let (mut draw, mut input, mut steps) = (0, 0, 0);
        // The program's change the desktop has not shown: since when.
        let changed: Cell<Option<u64>> = Cell::new(None);
        while self.now < until {
            steps += 1;
            assert!(steps < 200_000, "the desktop does not get on");
            let now = self.now;
            let mut moved = false;
            while input < inputs.len() && inputs[input].0 <= now {
                match inputs[input].1 {
                    In::Move => moved = true,
                    In::Key => self.rate.input(now),
                }
                input += 1;
            }
            while draw < draws.len() && draws[draw] <= now {
                changed.set(changed.get().or(Some(draws[draw])));
                draw += 1;
            }
            let fast = if self.before {
                if moved {
                    self.moved_at = Some(now);
                }
                self.moved_at.is_some_and(|at| now - at < POINTER_AFTER_US)
            } else {
                self.rate.fast(now, moved, false)
            };
            // (Asking the programs clears what they changed.)
            let taken = Cell::new(None);
            if frames::program_frame_due(now, self.last_frame, fast, false, || {
                taken.set(changed.take());
                taken.get().is_some()
            }) {
                if let Some(since) = taken.get() {
                    shown.waits.push(now - since);
                }
                let (locks, whole) = cost(shown.frames.len());
                shown.frames.push(now);
                shown.locks += locks;
                self.rate.frame(locks, whole, false);
                self.last_frame = frames::frame_slot(now, self.last_frame, fast);
                shown.late = shown.late.max(now - self.last_frame);
                self.now += whole;
            }
            self.now += self.step_us;
            let due = if self.before { fast.then(|| self.last_frame + frames::INTERACTIVE_PERIOD_US) } else { frames::next_due(self.last_frame, fast) };
            let sleep = wake_rules::step_sleep_us(self.now, due);
            let mut next = (self.now + sleep).div_ceil(TICK) * TICK;
            // Input wakes it, and a program's first change since it looked.
            if input < inputs.len() {
                next = next.min(inputs[input].0.max(self.now));
            }
            if changed.get().is_none() && draw < draws.len() {
                next = next.min(draws[draw].max(self.now));
            }
            self.now = next;
        }
        shown
    }
}

/// A program that draws `a_second` times a second from `from` to `to`.
fn draws(from: u64, to: u64, a_second: u64) -> Vec<u64> {
    (0..).map(|n| from + n * SECOND / a_second).take_while(|&at| at < to).collect()
}

/// (Frames in the first second, in the second one, the longest wait of a
/// change, lock time) of a page its program draws 60 times a second for
/// two seconds while `inputs` come, each frame dear.
fn scrolled(before: bool, inputs: &[(u64, In)]) -> (usize, usize, u64, u64) {
    let mut desk = Desk::new(before);
    let start = desk.now;
    let shown = desk.run(start + 2 * SECOND, &draws(start + 2_000, start + 2 * SECOND, 60), inputs, |_| DEAR);
    (shown.within(start, start + SECOND), shown.within(start + SECOND, start + 2 * SECOND), shown.worst_wait(), shown.locks)
}

#[test]
fn a_page_scrolled_by_the_wheel_is_shown_sixty_times_a_second() {
    let start = Desk::new(false).now;
    // A notch every 100 ms for two seconds.
    let wheel: Vec<(u64, In)> = (0..20).map(|n| (start + n * 100_000, In::Key)).collect();
    let (first, second, wait, _) = scrolled(true, &wheel);
    assert_eq!((first, second), (31, 30), "before: half of what the program draws");
    assert!(wait > 30 * TICK, "{wait}");
    let (first, second, wait, _) = scrolled(false, &wheel);
    assert_eq!((first, second), (60, 60));
    assert!(wait <= 18 * TICK, "{wait}: no change waits longer than a refresh and a tick");
    // As a scroll bar's thumb dragged (the pointer moving) was and is.
    let moves: Vec<(u64, In)> = (0..200).map(|n| (start + n * 10_000, In::Move)).collect();
    assert_eq!(scrolled(true, &moves), scrolled(false, &moves));
    assert_eq!(scrolled(false, &moves).0, 60);
}

#[test]
fn a_key_held_scrolls_at_the_display_s_rate_from_the_press_on() {
    let start = Desk::new(false).now;
    // Page Down held: the press, half a second, then 10.9 repeats a second
    // (`usb::hid`'s, a PS/2 keyboard's).
    let mut keys = vec![(start, In::Key)];
    keys.extend((0..17).map(|n| (start + 500_000 + n * 91_743, In::Key)));
    assert_eq!(scrolled(true, &keys).0, 31, "before");
    let (first, second, wait, _) = scrolled(false, &keys);
    // (The first half second too, before the key repeats.)
    assert_eq!((first, second), (60, 60));
    assert!(wait <= 18 * TICK, "{wait}");
    // One press of Space, the page gliding on for two seconds: at the
    // display's rate for 600 ms, then as before.
    let (first, second, _, _) = scrolled(false, &[(start, In::Key)]);
    assert_eq!((first, second), (48, 30));
}

#[test]
fn an_animation_runs_at_the_display_s_rate_only_while_its_frames_are_cheap() {
    // No input; the program draws 60 times a second for three seconds.
    let run = |before: bool, cost: (u64, u64)| {
        let mut desk = Desk::new(before);
        let start = desk.now;
        let shown = desk.run(start + 3 * SECOND, &draws(start + 2_000, start + 3 * SECOND, 60), &[], |_| cost);
        (shown.within(start, start + SECOND), shown.within(start + 2 * SECOND, start + 3 * SECOND), shown.locks)
    };
    // Dear ones (by the locks, by the whole frame, by both): as before,
    // frame for frame and lock hold for lock hold.
    for dear in [DEAR, (CHEAP_LOCKS_US + 1, 300), (10, CHEAP_FRAME_US + 1)] {
        assert_eq!(run(false, dear), run(true, dear), "{dear:?}");
        assert_eq!(run(false, dear).1, 30, "{dear:?}");
    }
    // Cheap ones: the first eight at half the rate, then every refresh.
    let (first, third, locks) = run(false, CHEAP);
    assert_eq!((first, third), (54, 60));
    assert_eq!(run(true, CHEAP).1, 30, "before");
    // The locks are held for less in a second than CHEAP_LOCKS_US each
    // refresh.
    assert!(locks <= 3 * 60 * CHEAP_LOCKS_US, "{locks}");
    assert_eq!(run(false, (CHEAP_LOCKS_US, CHEAP_FRAME_US)).1, 60, "the limits are cheap");
}

#[test]
fn a_video_holds_its_program_s_lock_no_more_often_than_before() {
    // No input: 24, 25 and 30 pictures a second are shown one frame each,
    // cheap or dear, at either rate; 50 and 60 dear ones at half, as
    // before.
    for (a_second, cost) in [(24, CHEAP), (24, DEAR), (25, DEAR), (30, CHEAP), (30, DEAR), (50, DEAR), (60, DEAR)] {
        let run = |before: bool| {
            let mut desk = Desk::new(before);
            let start = desk.now;
            let shown = desk.run(start + 3 * SECOND, &draws(start + 2_000, start + 3 * SECOND, a_second), &[], |_| cost);
            (shown.frames.len(), shown.locks)
        };
        let (frames_before, locks_before) = run(true);
        let (frames_now, locks_now) = run(false);
        assert!(frames_now <= frames_before, "{a_second} a second, {cost:?}: {frames_now} frames, {frames_before} before");
        assert!(locks_now <= locks_before, "{a_second} a second, {cost:?}: {locks_now} us, {locks_before} before");
        // (And the first step's frame.)
        assert!(frames_now as u64 <= 1 + 3 * a_second.min(31), "{a_second} a second: {frames_now}");
    }
}

#[test]
fn one_dear_frame_and_the_next_eight_come_at_half_the_rate() {
    let mut desk = Desk::new(false);
    let start = desk.now;
    // Cheap frames, the 40th dear.
    let shown = desk.run(start + 2 * SECOND, &draws(start + 2_000, start + 2 * SECOND, 60), &[], |n| if n == 40 { DEAR } else { CHEAP });
    let gaps = shown.gaps();
    let slow = |gap: &u64| *gap > 30 * TICK;
    // (Gap n is between frames n and n + 1. The first frame is the first
    // of eight cheap ones.)
    assert!(gaps[..7].iter().all(slow), "{:?}", &gaps[..7]);
    assert!(!gaps[7..40].iter().any(slow), "{:?}", &gaps[7..40]);
    assert!(gaps[40..40 + CHEAP_RUN as usize].iter().all(slow), "{:?}", &gaps[40..48]);
    assert!(!gaps[40 + CHEAP_RUN as usize..].iter().any(slow));
}

#[test]
fn the_whole_frame_of_each_second_does_not_slow_a_cheap_animation() {
    // (#2995.) Ten seconds of a spinner: one dear frame a second counted as
    // any other brings the eight after it to half the rate; told apart it
    // does not, and hides no frame that is dear for another reason.
    let frames = |told: bool, dear_every: usize| {
        let mut rate = Rate::new();
        let (mut now, mut shown, mut second) = (0, 0, 0);
        while now < 10 * SECOND {
            let upkeep = now / SECOND != second;
            second = now / SECOND;
            let cost = if upkeep || (dear_every > 0 && shown % dear_every == 0) { DEAR } else { CHEAP };
            rate.frame(cost.0, cost.1, upkeep && told);
            shown += 1;
            now += if rate.fast(now, false, false) { frames::INTERACTIVE_PERIOD_US } else { frames::IDLE_PERIOD_US };
        }
        shown
    };
    assert!((520..=530).contains(&frames(false, 0)), "{}", frames(false, 0));
    assert!((590..=595).contains(&frames(true, 0)), "{}", frames(true, 0));
    assert!(frames(true, 5) <= 304, "dear ones often: half the rate");
}

#[test]
fn an_idle_desktop_draws_only_its_heartbeat() {
    // Ten seconds in which no program draws: a frame a second, as before,
    // whatever the frames cost and whatever was typed.
    let start = Desk::new(false).now;
    let typed: Vec<(u64, In)> = (0..100).map(|n| (start + n * 100_000, In::Key)).collect();
    for (cost, inputs) in [(CHEAP, &[][..]), (DEAR, &[][..]), (CHEAP, &typed[..]), (DEAR, &typed[..])] {
        let frames = |before: bool| Desk::new(before).run(start + 10 * SECOND, &[], inputs, |_| cost).frames.len();
        assert_eq!((frames(true), frames(false)), (10, 10));
    }
    // A change every 700 ms: one frame for each after the first step's.
    let once: Vec<u64> = (0..14).map(|n| start + 400_000 + n * 700_000).collect();
    let shown = Desk::new(false).run(start + 10 * SECOND, &once, &typed, |_| CHEAP);
    assert_eq!(shown.frames.len(), 1 + 14);
    assert_eq!(shown.worst_wait(), 0, "shown by the step the change woke");
}

#[test]
fn a_frame_at_half_the_rate_comes_on_the_tick_it_is_due() {
    // A dear animation, no input, each step taking 20 us: how long after
    // it was due the latest frame came.
    let latest = |before: bool| {
        let mut desk = Desk::new(before);
        desk.step_us = 20;
        let start = desk.now;
        let shown = desk.run(start + 10 * SECOND, &draws(start + 2_000, start + 10 * SECOND, 60), &[], |_| DEAR);
        (shown.late, shown.frames.len())
    };
    let (before, frames_before) = latest(true);
    let (now, frames_now) = latest(false);
    // (A sleep of a whole tick begun just after a tick ends on the next
    // but one.)
    assert!(before >= TICK, "{before}");
    assert!(now < TICK, "{now}: on the first tick after it is due");
    assert_eq!(frames_now, frames_before, "no more of them");
    assert!((300..=304).contains(&frames_now), "{frames_now}");
}

#[test]
fn what_counts_as_the_user_s_input() {
    let mut rate = Rate::new();
    assert!(!rate.fast(1_000_000, false, false), "nothing yet");
    // The pointer: 100 ms after it moved.
    assert!(rate.fast(2_000_000, true, false));
    assert!(rate.fast(2_000_000 + POINTER_AFTER_US - 1, false, false));
    assert!(!rate.fast(2_000_000 + POINTER_AFTER_US, false, false));
    // A button held, however long, and for 600 ms after it is let go (the
    // program answers the click).
    assert!(rate.fast(3_000_000, false, true));
    assert!(rate.fast(9_000_000, false, true));
    assert!(rate.fast(9_000_001, false, false));
    assert!(rate.fast(9_000_000 + INPUT_AFTER_US, false, false));
    assert!(!rate.fast(9_000_001 + INPUT_AFTER_US, false, false));
    // A key or the wheel: 600 ms.
    rate.input(20_000_000);
    assert!(rate.fast(20_000_000, false, false));
    assert!(rate.fast(20_000_000 + INPUT_AFTER_US - 1, false, false));
    assert!(!rate.fast(20_000_000 + INPUT_AFTER_US, false, false));
    // (Longer than a held key waits before it repeats.)
    assert!(INPUT_AFTER_US > 500_000);
}

#[test]
fn what_counts_as_cheap() {
    let mut rate = Rate::new();
    assert!(!rate.cheap(), "nothing known of the frames yet");
    for n in 1..=CHEAP_RUN {
        assert!(!rate.cheap());
        rate.frame(CHEAP_LOCKS_US, CHEAP_FRAME_US, false);
        assert_eq!(rate.cheap(), n == CHEAP_RUN);
    }
    assert!(rate.fast(1_000_000, false, false), "with no input");
    // The locks held too long, or the frame too long: dear.
    for dear in [(CHEAP_LOCKS_US + 1, 0), (0, CHEAP_FRAME_US + 1)] {
        for _ in 0..100 {
            rate.frame(0, 0, false);
        }
        assert!(rate.cheap());
        rate.frame(dear.0, dear.1, false);
        assert!(!rate.cheap());
        assert!(!rate.fast(1_000_000, false, false));
        for _ in 1..CHEAP_RUN {
            rate.frame(0, 0, false);
        }
        assert!(!rate.cheap(), "{} cheap ones after it", CHEAP_RUN - 1);
    }
}
