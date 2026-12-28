//! A thread asleep in MsgWaitForMultipleObjects(Ex) is woken for the
//! input its wake mask names, and sleeps on after input it does not name
//! (#2497), as Windows answered: the `asleep` lines of
//! testdata/mwmo2497-windows.txt, the wait on a set of one event and the
//! input. No clock: what comes is queued just before a sleep (`Queues`),
//! on a thread that takes no slow look, and the sleeps are counted (a
//! wait that went round without sleeping, or missed a wake, fails).

use super::super::asked::Asked;
use super::*;

const ORACLE: &str = include_str!("../testdata/mwmo2497-windows.txt");

/// What the probe's other thread does.
fn action(name: &str) -> Act {
    match name {
        "post" => |gui| gui.posted.push_back(message(0x8000)),
        "notify" => |gui| gui.sent.push(SentMessage { id: 1, from: OTHER, to: WAITER, hwnd: WINDOW, message: 0x8007, notify: true, ..Default::default() }),
        "sent" => |gui| gui.sent.push(SentMessage { id: 1, from: OTHER, to: WAITER, hwnd: WINDOW, message: 0x8007, ..Default::default() }),
        "paint" => |gui| crate::win32::user::invalidate(gui, WINDOW, None, false, false),
        "timer" => |gui| gui.timers.push(GuestTimer { hwnd: WINDOW, thread: WAITER, id: 1, interval: 50, proc_va: 0, due: 0 }),
        "key" => |gui| gui.push_input(RawInput::Key { vk: 0x41, down: true, ch: None, origin: None, given: None }),
        "button" => |gui| gui.push_input(RawInput::Button { x: 10, y: 10, button: 0, down: true }),
        "move" => |gui| gui.push_input(RawInput::Move { x: 10, y: 10 }),
        other => panic!("action {other}"),
    }
}

/// What a wait for `event` (`all`: and the input) with the wake mask
/// `mask` answers when `name` comes in its first sleep and the event is
/// set in the one after, its sleeps ended (by a wake, by time), and the
/// sent messages left. (A window to paint wakes only a thread that asks
/// for it: else the event is set in the same sleep.)
fn asleep(name: &'static str, mask: u32, all: bool) -> (u32, (u32, u32), usize) {
    on_a_thread(name, move || {
        let ctx = process();
        ctx.shared.borrow_mut().gui.active_hwnd = WINDOW;
        ctx.shared.borrow_mut().gui.focus_hwnd = WINDOW;
        let event = create(&ctx, None, Object::Event { manual: true, signaled: false });
        let mut thread = Queues::new(&ctx, u32::MAX, |_| {}, false);
        let (act, unseen) = (action(name), name == "paint" && mask & 0x20 == 0);
        thread.in_sleep.push_back(Box::new(move |ctx: &ApiContext| {
            act(&mut ctx.shared.borrow_mut().gui);
            if unseen {
                signal(ctx, event);
            }
        }));
        thread.in_sleep.push_back(Box::new(move |ctx: &ApiContext| signal(ctx, event)));
        let wait = Wait { handles: vec![event], all, messages: true, asked: Some(Asked { mask, available: false }), ..Wait::default() };
        let outcome = wait_for(&ctx, &mut thread, wait, INFINITE);
        let Outcome::Signaled(index) = outcome else { panic!("{name} {mask:#x}: {outcome:?}") };
        let left = ctx.shared.borrow().gui.sent.len();
        (index, thread.parks(), left)
    })
}

#[test]
fn a_thread_asleep_wakes_for_the_input_it_asked_for_and_sleeps_on_after_other() {
    let mut cases = 0;
    for line in ORACLE.lines().filter_map(|line| line.strip_prefix("asleep ")) {
        let (head, answer) = line.split_once(" -> ").unwrap();
        let (name, masks) = head.split_once(' ').unwrap();
        for case in masks.split(',') {
            let (flags, mask) = case.split_once('/').unwrap();
            let mask = u32::from_str_radix(mask, 16).unwrap();
            let (index, parks, left) = asleep(name, mask, flags == "1");
            assert_eq!(format!("{index} got=0"), answer, "{name} {case}");
            // The input it asked for ends its first sleep; other input
            // is looked at once, and the second sleep is the event's.
            let sleeps = if name == "paint" && mask & 0x20 == 0 { 1 } else { 2 - index };
            assert_eq!(parks, (sleeps, 0), "{name} {case}: sleeps (by a wake, by time)");
            // A message sent is not carried out in the wait.
            assert_eq!(left, usize::from(matches!(name, "notify" | "sent")), "{name} {case}");
            cases += 1;
        }
    }
    assert_eq!(cases, 96, "the cases replayed");
}

#[test]
fn a_timer_seen_or_not_asked_for_does_not_cut_the_sleep() {
    let ctx = process();
    let gui = &mut ctx.shared.borrow_mut().gui;
    let due = |due| GuestTimer { hwnd: WINDOW, thread: WAITER, id: due as _, interval: 50, proc_va: 0, due };
    gui.timers.push(due(4_000));
    let wait = |mask| Wait { messages: true, asked: Some(Asked { mask, available: false }), ..Wait::default() };
    // Due already (its wait did not end for it: seen), and none to come.
    assert_eq!(asked::next_input_due(gui, &wait(0x1CFF), WAITER, 5_000), None);
    gui.timers.push(due(5_040));
    assert_eq!(asked::next_input_due(gui, &wait(0x1CFF), WAITER, 5_000), Some(5_040));
    assert_eq!(asked::next_input_due(gui, &wait(0x0001), WAITER, 5_000), None, "not asked for");
    // GetMessage's, which takes any.
    assert_eq!(asked::next_input_due(gui, &Wait { messages: true, ..Wait::default() }, WAITER, 5_000), Some(4_000));
}

/// A thread off the CPU (run by another of its process) goes on for the
/// same.
#[test]
fn a_thread_off_the_cpu_goes_on_for_the_input_it_asked_for() {
    for (mask, all, set, goes) in [(0x0008, false, false, true), (0x0001, false, false, false), (0x0001, false, true, true), (0x0008, true, false, false), (0x0008, true, true, true), (0x0001, true, true, false)] {
        let ctx = process();
        let event = create(&ctx, None, Object::Event { manual: true, signaled: set });
        ctx.shared.borrow_mut().gui.posted.push_back(message(0x8000));
        let wait = Wait { handles: vec![event], all, messages: true, asked: Some(Asked { mask, available: false }), timeout: INFINITE, ..Wait::default() };
        ctx.shared.borrow_mut().sync.waits.insert(WAITER, wait);
        let mut runner = Queues::new(&ctx, u32::MAX, |_| {}, false);
        assert_eq!(schedule::can_go(&ctx, &mut runner, WAITER, 0, false), goes, "mask {mask:#x}, all {all}, the event set {set}");
    }
}
