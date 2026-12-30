//! A window dragged, from the mouse's reports to the frames (#2272), on
//! the host: the kernel's own rules (`baremetal/src/desktop/moves.rs`,
//! `frames.rs`, `damage.rs`, `present.rs`, `wake_rules.rs`: the kernel
//! crate itself only builds for bare metal) and the shell. Everything is
//! counted; the times are numbers passed in.

extern crate alloc;

#[allow(dead_code)]
#[path = "../baremetal/src/desktop/damage.rs"]
mod damage;
#[allow(dead_code)]
#[path = "../baremetal/src/desktop/frames.rs"]
mod frames;
#[path = "../baremetal/src/desktop/moves.rs"]
mod moves;
#[allow(dead_code)]
#[path = "../baremetal/src/desktop/present.rs"]
mod present;
#[allow(dead_code)]
#[path = "../baremetal/src/desktop/wake_rules.rs"]
mod wake_rules;

use moves::Waiting;
use otw_vm::shell::{Button, Layer, Moved, Shell};
use otw_vm::win32::cursor::Shape;
use otw_vm::win32::gfx::{Rect, Region, Surface};

const SCREEN: (i32, i32) = (1920, 1080);
const TICK: u64 = 1000;

#[test]
fn the_reports_waiting_are_one_move_to_the_last_ones_place() {
    let mut waiting = Waiting::new();
    let pointer = (100, 100);
    // Eight relative reports of a 1000 Hz mouse, read in one step.
    for n in 1..=8 {
        let from = waiting.pointer(pointer);
        assert!(waiting.join((from.0 + n, from.1 - 1), SCREEN, true, true));
    }
    assert_eq!(waiting.take(), Some((136, 92)), "the sum of all eight");
    assert_eq!(waiting.take(), None, "carried out once");
    // Kept on the screen report by report: back from the edge at once.
    for (dx, expected) in [(-500, 0), (-500, 0), (30, 30)] {
        let from = waiting.pointer(pointer);
        assert!(waiting.join((from.0 + dx, from.1), SCREEN, true, true));
        assert_eq!(waiting.pointer(pointer).0, expected);
    }
    // The button let go: carried out now, from where the moves got to, in
    // their place.
    assert_eq!(waiting.pointer(pointer), (30, 100));
    assert!(!waiting.join((31, 100), SCREEN, true, false));
    assert_eq!(waiting.take(), None);
    // No window held (a pen's line): each move is carried out.
    assert!((0..100).all(|n| !waiting.join((n, n), SCREEN, false, true)));
    assert_eq!(waiting.take(), None);
}

/// A second of a drag, a report every `every` microseconds, the desktop
/// awake when it comes (or when its sleep ends, on a timer tick): (its
/// steps, those the tick alone brought, the frames, the reports that
/// waited for a tick before the desktop saw them).
fn second(every: u64) -> (u32, u32, u32, u32) {
    let mut tracker = damage::Tracker::new();
    let (mut steps, mut ticked, mut frames_drawn, mut late) = (0, 0, 0, 0);
    // (Between two ticks.)
    let mut now = 5_000_300;
    let end = now + 1_000_000;
    let mut last_frame = 0;
    let mut report = now;
    let mut seen = 0;
    while now < end {
        steps += 1;
        if report <= now {
            late += u32::from(report != now);
            tracker.window_moved(Rect::sized(seen, 0, 10, 10), Rect::sized(seen + 1, 0, 10, 10));
            seen += 1;
            report += every;
        } else {
            ticked += 1;
        }
        if frames::window_frame_due(now, last_frame, tracker.window_waits()) {
            // At most one compose a frame, the last place in it.
            frames_drawn += 1;
            tracker.plan(now, damage::Scene { screen: SCREEN, windows: Vec::new(), exact: true });
            last_frame = frames::frame_slot(now, last_frame, true);
        }
        let sleep = wake_rules::step_sleep_us(now, frames::next_due(last_frame, true));
        let tick = (now + sleep).div_ceil(TICK) * TICK;
        now = tick.min(report);
    }
    (steps, ticked, frames_drawn, late)
}

#[test]
fn a_dragged_window_gets_sixty_frames_however_often_the_mouse_reports() {
    for every in [1_000, 2_000, 8_000] {
        let (steps, ticked, drawn, late) = second(every);
        // Before: a frame, the whole screen, for each report.
        assert_eq!(drawn, 60, "a report every {every} us");
        assert_eq!(late, 0, "no report waited for a tick");
        assert_eq!(steps - ticked, (1_000_000 / every) as u32);
    }
    // 100 a second (a PS/2 mouse or touchpad): some refreshes have none.
    let (_, _, drawn, late) = second(10_000);
    assert!((55..=60).contains(&drawn), "{drawn}");
    assert_eq!(late, 0);
}

#[test]
fn the_first_report_after_a_pause_is_in_a_frame_without_a_tick() {
    let mut tracker = damage::Tracker::new();
    assert!(!frames::window_frame_due(9_000_123, 5_000_000, tracker.window_waits()), "nothing moved");
    tracker.window_moved(Rect::sized(0, 0, 10, 10), Rect::sized(1, 0, 10, 10));
    assert!(frames::window_frame_due(9_000_123, 5_000_000, tracker.window_waits()), "the step the report woke draws it");
    assert!(!frames::window_frame_due(9_001_000, 9_000_123, true), "the next waits for its refresh");
    assert!(frames::window_frame_due(9_016_790, 9_000_123, true));
}

#[test]
fn a_frame_due_is_drawn_on_the_first_tick_after_not_the_second() {
    // A sleep begun at each microsecond of a tick, the frame due at each
    // tenth of the next: how many ticks late the step comes.
    let late = |sleep: u64, now: u64, due: u64| ((now + sleep).div_ceil(TICK) * TICK).saturating_sub(due.div_ceil(TICK) * TICK) / TICK;
    let (mut before, mut after) = (0, 0);
    for now in 10_001..11_000 {
        for due in (now + 1..now + 1_000).step_by(100) {
            before += late(wake_rules::FALLBACK_US, now, due);
            let sleep = wake_rules::step_sleep_us(now, Some(due));
            assert!((1..=wake_rules::FALLBACK_US).contains(&sleep));
            after += late(sleep, now, due);
        }
    }
    assert!(before > 4_000, "{before}: half of them a tick later than need be");
    assert_eq!(after, 0);
    // Nothing waited for, or due already: the fallback.
    for due in [None, Some(10_000), Some(9_000), Some(99_000)] {
        assert_eq!(wake_rules::step_sleep_us(10_000, due), wake_rules::FALLBACK_US);
    }
}

#[test]
fn moves_between_two_frames_are_one_from_the_first_place_to_the_last() {
    let scene = || damage::Scene { screen: (800, 600), windows: Vec::new(), exact: true };
    let mut tracker = damage::Tracker::new();
    tracker.plan(1_000, scene());
    for n in 0..10 {
        tracker.window_moved(Rect::sized(10 * n, 20, 100, 50), Rect::sized(10 * (n + 1), 20, 100, 50));
    }
    assert!(tracker.window_waits());
    tracker.only_programs(true);
    let part = tracker.plan(18_000, scene()).expect("in part");
    assert!(!tracker.window_waits());
    // 0..100 where the last frame showed it, 100..200 where it is.
    assert_eq!((part.bounds(), damage::area(&part)), (Rect::new(0, 20, 200, 70), 200 * 50));
    // The caret's rectangle with it.
    tracker.window_moved(Rect::sized(100, 20, 100, 50), Rect::sized(101, 20, 100, 50));
    tracker.also(Rect::sized(500, 500, 1, 16));
    tracker.only_programs(true);
    assert_eq!(damage::area(&tracker.plan(35_000, scene()).unwrap()), 101 * 50 + 16);
    // Something else of the shell's changed too: whole, and the move is
    // in it.
    tracker.window_moved(Rect::sized(101, 20, 100, 50), Rect::sized(102, 20, 100, 50));
    tracker.only_programs(false);
    assert_eq!(tracker.plan(52_000, scene()), None);
    assert!(!tracker.window_waits());
    // Most of the screen: that much of it, nothing outside.
    tracker.window_moved(Rect::sized(0, 0, 700, 700), Rect::sized(50, 0, 700, 700));
    tracker.only_programs(true);
    assert_eq!(damage::area(&tracker.plan(69_000, scene()).unwrap()), 750 * 600);
}

/// The Settings window dragged across a 1920x1080 screen: each frame
/// composes, compares and sends where it was and is, and no more; the
/// background is painted once.
#[test]
fn a_shell_window_dragged_costs_its_two_rectangles_a_frame() {
    // (Five seconds past a minute: no frame shows another one.)
    otw_vm::win32::clock::set_now_us(1_767_268_805_000_000);
    let mut shell = Shell::new(None, Vec::new());
    shell.set_screen(SCREEN.0, SCREEN.1);
    shell.open_settings_home();
    let rect = |shell: &Shell| shell.settings().unwrap().rect;
    let caption = shell.settings().map(|w| w.on_screen(w.caption_rect())).unwrap();
    let from = (caption.left + 200, (caption.top + caption.bottom) / 2);
    shell.pointer_move(from.0, from.1);
    shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    assert!(shell.window_held());

    let mut background = Surface::new(SCREEN.0, SCREEN.1, 24);
    shell.paint(&mut background, Layer::Background, &[]);
    let whole = Region::from_rect(background.bounds());
    let compose = |shell: &Shell, frame: &mut Surface, within: &Region| {
        let copied = damage::copy_background(frame, &background, within);
        shell.paint_within(frame, Layer::Foreground, &[], within.clone());
        shell.paint_within(frame, Layer::Top, &[], within.clone());
        copied
    };
    let mut framebuffer = vec![0u32; (SCREEN.0 * SCREEN.1) as usize];
    let mut screen = present::ScreenCopy::new(framebuffer.as_mut_ptr(), SCREEN.0 as usize, SCREEN.1 as usize, SCREEN.0 as usize, true);
    let mut frame = Surface::new(SCREEN.0, SCREEN.1, 24);
    let mut tracker = damage::Tracker::new();
    let scene = || damage::Scene { screen: SCREEN, windows: Vec::new(), exact: true };
    let mut now = 5_000_000;
    tracker.plan(now, scene());
    compose(&shell, &mut frame, &whole);
    screen.show(&frame, (-500, -500), Shape::Arrow.into());

    let (width, height) = (rect(&shell).width(), rect(&shell).height());
    let (mut reports, mut frames_drawn) = (0, 0);
    for step in 1..=10 {
        // Four reports a frame, 12 pixels across and 4 down in all.
        for part in 1..=4 {
            reports += 1;
            let at = (from.0 + 12 * (step - 1) + 3 * part, from.1 + 4 * (step - 1) + part);
            match shell.pointer_moved(at.0, at.1) {
                Moved::Window(was, is) => tracker.window_moved(was, is),
                other => panic!("{other:?}"),
            }
        }
        now += frames::INTERACTIVE_PERIOD_US;
        frames_drawn += 1;
        tracker.only_programs(true);
        let part = tracker.plan(now, scene()).expect("in part");
        let limit = ((width + 12) * (height + 4)) as usize;
        let copied = compose(&shell, &mut frame, &part);
        let sent = screen.show_within(&frame, &part, (-500, -500), Shape::Arrow.into());
        assert!(copied <= limit && sent.compared == copied && sent.pixels <= copied, "step {step}: {copied} copied, {sent:?}, at most {limit}");
        assert!(copied < (SCREEN.0 * SCREEN.1) as usize * 7 / 10);
        if step % 5 == 0 {
            let mut again = Surface::new(SCREEN.0, SCREEN.1, 24);
            compose(&shell, &mut again, &whole);
            assert!(again.pixels == frame.pixels, "step {step}: as a whole frame");
            assert!(framebuffer == frame.pixels, "step {step}: on the screen");
        }
    }
    assert_eq!((reports, frames_drawn), (40, 10));
    println!("Settings {width}x{height}: {} pixels a frame of {}", (width + 12) * (height + 4), SCREEN.0 * SCREEN.1);
}
