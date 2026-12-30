//! #3037: a frame of the desktop does not wait for a program that holds
//! its lock. Measured in the test VM: one frame in most 10 s spans took
//! 50.4 to 56 ms (the first look that found a program in a long call
//! waited `LOOK_WAIT_US`, then 50 ms), the pointer and every dragged
//! window standing still meanwhile. Here: how long each look may wait,
//! that a look at a lock found busy returns at once, that what the
//! program drew in that hold reaches the screen though it does nothing
//! afterwards (`Missed`), that a window in a move loop is drawn where the
//! loop put it without the lock, and the profiling build's line. The lock
//! is a real one held by another thread; no clock is read, the times are
//! numbers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::lock::{BigLock, Hold, Seen};

/// A thread of a program that takes `lock` and keeps it until told.
struct Holder {
    release: ::std::sync::mpsc::Sender<()>,
    thread: ::std::thread::JoinHandle<()>,
}

impl Holder {
    /// The thread holds the lock when this returns. `while_held` runs on
    /// it, under the lock.
    fn take(lock: &Arc<BigLock>, while_held: impl FnOnce() + Send + 'static) -> Self {
        let (release, released) = ::std::sync::mpsc::channel::<()>();
        let (holds, held) = ::std::sync::mpsc::channel::<()>();
        let lock = lock.clone();
        let thread = ::std::thread::spawn(move || {
            let _hold = Hold::new(&lock);
            while_held();
            holds.send(()).unwrap();
            let _ = released.recv();
        });
        held.recv().unwrap();
        Self { release, thread }
    }

    /// The thread gave the lock up and ended.
    fn give_up(self) {
        self.release.send(()).unwrap();
        self.thread.join().unwrap();
    }
}

/// What the desktop reads of a lock without taking it (`looks::missed_due`).
fn words(lock: &Arc<BigLock>) -> Option<(bool, u64)> {
    Some((lock.taken(), lock.holds_begun()))
}

/// A frame's look at the program, as `look_state` makes it: the wait its
/// answering allows, and the outcome noted. Whether it had the lock.
fn frame_look(lock: &Arc<BigLock>, state: &core::cell::RefCell<u32>, answering: &Answering, at: u64) -> (u64, Option<u32>) {
    let limit = answering.wait_us(Why::Frame, lock.holds_begun());
    let seen = match Hold::look_at_within(lock, state, core::time::Duration::from_micros(limit)) {
        Seen::Got(state) => Some(*state),
        Seen::Busy | Seen::Gone => None,
    };
    answering.looked(seen.is_some(), lock.holds_begun(), at);
    (limit, seen)
}

#[test]
fn no_look_made_every_frame_or_step_waits_longer_than_a_millisecond() {
    let a = Answering::default();
    assert!(LOOK_WAIT_US <= 1_000, "a frame waited 50 ms for one program");
    assert_eq!(a.wait_us(Why::Frame, 3), LOOK_WAIT_US);
    assert_eq!(a.wait_us(Why::Step, 3), LOOK_WAIT_US);
    assert_eq!(a.wait_us(Why::Act, 3), ACT_WAIT_US, "a click on a taskbar button is done to the window meant");
    // Found busy in the lock's hold 3: no look waits for that hold again.
    assert_eq!(a.looked(false, 3, 100), Turn::Busy);
    for why in [Why::Frame, Why::Step, Why::Act] {
        assert_eq!(a.wait_us(why, 3), 0, "{why:?}");
    }
    // Given up and taken anew (hold 4): it changes hands, and a frame's
    // urgent wait has it at the next release. Input goes on being owed.
    assert_eq!(a.wait_us(Why::Frame, 4), LOOK_WAIT_US);
    assert_eq!(a.wait_us(Why::Step, 4), 0);
    assert_eq!(a.looked(false, 4, 200), Turn::Busy);
    assert_eq!(a.wait_us(Why::Frame, 4), 0);
    assert_eq!(a.looked(true, 5, 300), Turn::Same);
    assert_eq!(a.wait_us(Why::Frame, 5), LOOK_WAIT_US);
}

#[test]
fn what_a_program_drew_while_a_frame_left_it_out_is_shown_once_its_lock_is_free() {
    let lock = BigLock::new();
    let state = core::cell::RefCell::new(1u32);
    let published = Published::default();
    let shown = published.share();
    let answering = Answering::default();
    let mut missed = Missed::default();
    // A frame with the lock: the program as it is.
    assert!(shown.take_changed());
    assert_eq!(frame_look(&lock, &state, &answering, 10).1, Some(1));
    missed.had(1);
    assert!(!missed.due(|_| words(&lock)));
    // Its thread goes into a long call and draws there. The looks found
    // it in that hold before (the wait of the first one is not the
    // matter here: no clock in this test).
    let drew = shown.clone();
    let holder = Holder::take(&lock, move || {
        drew.note_changed();
    });
    assert_eq!(answering.looked(false, lock.holds_begun(), 20), Turn::Busy);
    // The next frame is asked for (it drew), takes the flag, and does not
    // wait: it returns without the lock, and shows what it kept.
    assert!(shown.take_changed());
    let (limit, seen) = frame_look(&lock, &state, &answering, 30);
    assert_eq!((limit, seen), (0, None));
    missed.left_out(1, lock.holds_begun());
    // While the call lasts nothing asks for a frame: not the flag, not
    // the program left out (the same hold).
    assert!(!shown.take_changed());
    assert!(!missed.due(|_| words(&lock)));
    // The call ends; the program does nothing afterwards. Its flag stays
    // clear, and yet a frame is due, which has the lock at once.
    *state.borrow_mut() = 2;
    holder.give_up();
    assert!(!shown.take_changed(), "nothing else would ask for the frame");
    assert!(missed.due(|_| words(&lock)));
    assert_eq!(frame_look(&lock, &state, &answering, 40).1, Some(2));
    missed.had(1);
    assert!(!missed.due(|_| words(&lock)));
    assert!(missed.is_empty());
}

#[test]
fn a_lock_given_up_and_taken_anew_is_looked_at_again_and_one_gone_is_forgotten() {
    let lock = BigLock::new();
    let mut missed = Missed::default();
    let first = Holder::take(&lock, || {});
    let hold = lock.holds_begun();
    missed.left_out(1, hold);
    missed.left_out(2, 9);
    assert!(!missed.due(|id| (id == 1).then(|| words(&lock)).flatten()), "the same hold, and a program that is gone");
    first.give_up();
    let second = Holder::take(&lock, || {});
    assert_ne!(lock.holds_begun(), hold);
    assert!(lock.taken());
    assert!(missed.due(|id| (id == 1).then(|| words(&lock)).flatten()), "taken again, but given up in between");
    // The frame made for it found it busy again, in the new hold.
    missed.left_out(1, lock.holds_begun());
    assert!(!missed.due(|id| (id == 1).then(|| words(&lock)).flatten()));
    second.give_up();
    missed.keep(|id| id == 1);
    assert!(missed.due(|_| words(&lock)));
    missed.keep(|_| false);
    assert!(missed.is_empty());
}

#[test]
fn a_window_in_a_move_loop_is_told_where_it_is_without_the_lock() {
    let published = Published::default();
    let shown = published.share();
    // Outside a move loop nothing is told.
    published.window_moved(0x10, 5, 6);
    assert_eq!(shown.moved(), None);
    let moving = published.moving_window();
    assert_eq!(shown.moved(), None);
    published.window_moved(0x10, 300, -20);
    assert_eq!(shown.moved(), Some((0x10, 300, -20)));
    published.window_moved(0x10, -32768, 32767);
    assert_eq!(shown.moved(), Some((0x10, -32768, 32767)));
    // (A place that does not fit the word is not told wrongly.)
    published.window_moved(0x10, 40_000, 0);
    assert_eq!(shown.moved(), None);
    published.window_moved(0x10, 310, 40);
    // The view a frame kept follows: by how far, once.
    let rect = Rect { left: 100, top: 10, right: 500, bottom: 310 };
    let other = Rect { left: 0, top: 0, right: 50, bottom: 50 };
    let mut view = View { shown: shown.clone(), background: false, windows: vec![(other, None), (rect, None)], through: Vec::new(), has_window: true, pid: 1, hwnds: vec![0x20, 0x10], stretch: None, bands: Vec::new() };
    assert_eq!(view.follow_moved(0x10, 310, 40), Some((210, 30)));
    assert_eq!(view.windows[1].0, Rect { left: 310, top: 40, right: 710, bottom: 340 });
    assert_eq!(view.windows[0].0, other, "the other window stays");
    assert_eq!(view.follow_moved(0x10, 310, 40), None);
    assert_eq!(view.follow_moved(0x30, 1, 1), None, "not a window of the view");
    // The loop ends: nothing is told any more.
    drop(moving);
    assert_eq!(shown.moved(), None);
}

#[test]
fn a_slow_step_names_the_program_it_waited_for() {
    let look = |us: u64, program: &str, why: Why, got: bool| SlowLook { us, program: program.into(), why, got, holder: "held by ThreadId(7) 1 deep, in NtReadFile".into() };
    let mut slow = Slow::default();
    // A quick step says nothing, and its looks are not carried over.
    slow.look(700, || look(700, "A.EXE", Why::Step, true));
    assert_eq!(slow.step(Slow::OVER_US, None), None);
    // Short looks are counted, not named.
    slow.look(40, || unreachable!("a look under {} us names no one", Slow::NAMED_US));
    slow.look(900, || look(900, "FIREFOX.EXE", Why::Step, true));
    slow.look(50_380, || look(50_380, "PRUSA-SLICER.EXE", Why::Frame, false));
    slow.look(600, || unreachable!("not the longest"));
    let line = slow.step(52_013, Some((50_673, [12, 0, 50_400, 100, 20, 80, 61]))).expect("over 10 ms");
    assert_eq!(
        line,
        "[slow step] 52013 us, its frame 50673 us (input before it 12, background 0, with the programs' locks 50400, windows 100, layers 20, top 80, showing 61); \
         4 looks at programs waited 51920 us for their locks, the longest 50380 us for PRUSA-SLICER.EXE (the frame's look, not had): its lock held by ThreadId(7) 1 deep, in NtReadFile"
    );
    // A step slow for something else says so: no frame, no wait.
    assert_eq!(slow.step(11_000, None).as_deref(), Some("[slow step] 11000 us, no frame; 0 looks at programs waited 0 us for their locks"));
    // No more than a few lines between two reports; the rest counted.
    for _ in 2..Slow::LINES {
        assert!(slow.step(20_000, None).is_some());
    }
    assert_eq!(slow.step(20_000, None), None);
    assert_eq!(slow.step(20_000, None), None);
    assert_eq!(slow.interval(), 2);
    assert!(slow.step(20_000, None).is_some());
    assert_eq!(slow.interval(), 0);
}
