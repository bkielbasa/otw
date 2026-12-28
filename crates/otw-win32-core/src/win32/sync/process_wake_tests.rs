//! What another process does ends the sleep of a thread waiting for
//! messages, and the thread gets it (#2374): each change made with the
//! other process's context, after the wait's last look and before its
//! sleep, on a thread that takes no slow look (`Queues`, no clock).

use super::super::run_tests::Flat;
use super::*;
use crate::win32::kobj;
use crate::win32::user::{keep, FrameMetrics, WS_CHILD};
use crate::win32::xmsg::{self, Kind};

/// The process whose thread waits, with one top-level window, and the
/// other one.
struct Two {
    waiter: ApiContext,
    pid: u32,
    hwnd: u32,
    other: ApiContext,
    other_pid: u32,
}

/// What the other process (or the shell) does.
type Change = fn(&Two);

/// What the waiting process has of it: a message number queued for its
/// window, posted or sent; or a state its next look carries out.
#[derive(Clone, Copy, Debug)]
enum Gets {
    Posted(u32),
    /// Posted to its thread, for no window.
    ThreadPosted(u32),
    Sent(&'static [u32]),
    Activation,
    /// Its window takes the new frame sizes.
    Frame,
    /// Its maximised window is fitted to the work area.
    WorkArea,
}

fn border_of_seven() -> FrameMetrics {
    FrameMetrics { border: 7, ..FrameMetrics::default() }
}

fn two() -> Two {
    let process = || {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(1, false));
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().pid = pid;
        (ctx, pid)
    };
    let ((waiter, pid), (other, other_pid)) = (process(), process());
    let hwnd = 0x4000_0000 | pid;
    waiter.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd, thread: WAITER, visible: true, width: 100, height: 100, ..Default::default() });
    kobj::with(|k| {
        k.add_window(hwnd, pid);
        k.add_top_level(kobj::TopLevel { hwnd, pid, class: "Main".into(), title: String::new(), message_only: false, owned: false });
    });
    xmsg::TEST_REACH.with(|reach| *reach.borrow_mut() = vec![pid, other_pid]);
    Two { waiter, pid, hwnd, other, other_pid }
}

fn end(two: &Two) {
    kobj::with(|k| {
        k.end(two.pid, 0);
        k.end(two.other_pid, 0);
    });
    xmsg::TEST_REACH.with(|reach| reach.borrow_mut().clear());
}

fn posts(two: &Two, target: Option<u32>, kind: Kind, hwnd: u32) {
    let sent = xmsg::post(&two.other, &mut Flat(vec![0; 0x200], 1, 0), target, kind, true, [hwnd, 0xC123, 1, 2]);
    assert!(sent.is_ok(), "{kind:?}");
}

/// The waiting process's thread registered Ctrl+K as a hot key, of its
/// window (`window`) or its own; the keyboard types it (#2438).
fn hot_key_typed(two: &Two, window: bool) {
    use crate::win32::hotkey::{self, Window};
    hotkey::testing_reset();
    let registered = if window {
        hotkey::register(two.pid, WAITER, two.hwnd, Window::Own, 7, hotkey::MOD_CONTROL, 0x4B)
    } else {
        hotkey::register(two.pid, WAITER, 0, Window::Thread, 7, hotkey::MOD_CONTROL, 0x4B)
    };
    assert_eq!(registered, Ok(()));
    assert!(!hotkey::key(0xA2, true), "Ctrl is nobody's hot key");
    assert!(hotkey::key(0x4B, true), "taken");
    hotkey::testing_reset();
}

const CHANGES: [(&str, Change, Gets); 15] = [
    ("a hot key of its window", |two| hot_key_typed(two, true), Gets::Posted(0x0312)),
    ("a hot key of its thread", |two| hot_key_typed(two, false), Gets::ThreadPosted(0x0312)),
    ("PostMessage", |two| posts(two, Some(two.pid), Kind::Posted, two.hwnd), Gets::Posted(0xC123)),
    ("SendNotifyMessage", |two| posts(two, Some(two.pid), Kind::Notify, two.hwnd), Gets::Sent(&[0xC123])),
    ("PostMessage to every window", |two| posts(two, None, Kind::Posted, xmsg::BROADCAST), Gets::Posted(0xC123)),
    // SPI_SETNONCLIENTMETRICS, SPIF_SENDCHANGE's part.
    ("WM_SETTINGCHANGE", |two| crate::win32::user::tell_setting_change(&two.other, &mut Flat(vec![0; 0x200], 1, 0), &[0x2A]), Gets::Sent(&[0x001A])),
    // SPI_SETHIGHCONTRAST: the colours and the theme too.
    ("high contrast", |two| crate::win32::user::tell_setting_change(&two.other, &mut Flat(vec![0; 0x200], 1, 0), &[0x43]), Gets::Sent(&[0x001A, 0x0015, 0x001A, 0x031A])),
    (
        "Settings' light or dark look",
        |two| {
            for (pid, message) in crate::win32::theme::change_messages(&[(two.hwnd, two.pid)]) {
                xmsg::deliver_to(pid, message);
            }
        },
        Gets::Sent(&[0x001A, 0x0320]),
    ),
    (
        "the power source",
        |two| {
            xmsg::deliver_to(two.pid, crate::win32::power::change_message(crate::win32::power::PBT_APMPOWERSTATUSCHANGE));
        },
        Gets::Sent(&[0x0218]),
    ),
    ("the clipboard, a listener", |two| clipboard_changed(two.hwnd, 0), Gets::Posted(0x031D)),
    ("the clipboard, the viewer chain", |two| clipboard_changed(0, two.hwnd), Gets::Sent(&[0x0308])),
    ("SetForegroundWindow", |two| xmsg::activate_in(&two.other, &mut Flat(vec![0; 0x200], 1, 0), two.pid, two.hwnd, true), Gets::Activation),
    ("the foreground window gone", |two| kobj::with(|k| xmsg::queue_activate(k, two.pid, two.hwnd, crate::win32::foreground::HAND_ON)), Gets::Activation),
    (
        "the frame sizes, no SPIF_SENDCHANGE",
        |two| {
            keep(&two.other, |kept| {
                kept.nonclient = Some(vec![0; 344]);
                kept.frame = border_of_seven();
            });
        },
        Gets::Frame,
    ),
    (
        "an app bar moved",
        |two| {
            two.waiter.shared.borrow_mut().gui.window_mut(two.hwnd).unwrap().maximized = true;
            keep(&two.other, |kept| {
                kept.work_area = Some(crate::win32::gfx::Rect::new(0, 0, 500, 400));
                kept.bars_moved += 1;
            });
        },
        Gets::WorkArea,
    ),
];

fn clipboard_changed(listener: u32, viewer: u32) {
    let clipboard = crate::win32::clipboard::SystemClipboard::default();
    clipboard.with(|system| {
        system.listeners.extend((listener != 0).then_some(listener));
        system.viewer = viewer;
    });
    clipboard.replace_from_shell(Vec::new());
}

/// Runs `wait` on a thread of the waiting process that makes `change`
/// just before its sleep: what `wait` says, and its sleeps (ended by a
/// wake, by time).
fn change_before_the_sleep<T>(two: &Two, change: Change, stop: bool, wait: impl FnOnce(&mut Queues) -> T) -> (T, (u32, u32)) {
    let made = Two { waiter: two.waiter.clone(), other: two.other.clone(), ..*two };
    let mut thread = Queues::doing(&two.waiter, 1, Box::new(move |_| change(&made)), stop);
    let result = wait(&mut thread);
    let parks = thread.parks();
    (result, parks)
}

#[test]
fn what_another_process_does_ends_a_wait_for_messages() {
    for (what, change, gets) in CHANGES {
        let (signaled, parks) = on_a_thread(what, move || {
            let two = two();
            let (outcome, parks) = change_before_the_sleep(&two, change, false, |thread| wait_for(&two.waiter, thread, Wait { messages: true, ..Wait::default() }, INFINITE));
            check(what, &two, gets);
            end(&two);
            (matches!(outcome, Outcome::Signaled(0)), parks)
        });
        assert!(signaled, "{what}: the wait ends for it");
        assert_eq!(parks, (1, 0), "{what}: one sleep, ended by the wake (by a wake, by time)");
    }
}

/// The waiting process has what `gets` says.
fn check(what: &str, two: &Two, gets: Gets) {
    match gets {
        Gets::Posted(number) => {
            let shared = two.waiter.shared.borrow();
            assert!(shared.gui.posted.iter().any(|m| (m.hwnd, m.message) == (two.hwnd, number)), "{what}: posted");
        }
        Gets::ThreadPosted(number) => {
            let shared = two.waiter.shared.borrow();
            assert!(shared.gui.thread_posted.iter().any(|(thread, m)| (*thread, m.hwnd, m.message) == (WAITER, 0, number)), "{what}: posted to the thread");
        }
        Gets::Sent(numbers) => {
            let shared = two.waiter.shared.borrow();
            let sent: Vec<u32> = shared.gui.sent.iter().filter(|s| s.hwnd == two.hwnd).map(|s| s.message).collect();
            // (A thread that woke at the first of them has the rest in
            // its process's inbox still, or here already.)
            assert_eq!(sent, numbers, "{what}: sent");
        }
        Gets::Activation => assert_eq!(two.waiter.shared.borrow().gui.pending_activate, Some(two.hwnd), "{what}"),
        Gets::Frame | Gets::WorkArea => {
            assert!(crate::win32::user::refit_waits_for(&two.waiter, WAITER), "{what}: owed");
            assert!(!crate::win32::user::refit_waits_for(&two.waiter, OTHER), "{what}: a thread with no window");
            // Its next look for messages carries it out, once.
            let mut memory = Queues::doing(&two.waiter, u32::MAX, Box::new(|_| {}), false);
            crate::win32::user::deliver_sent(&two.waiter, &mut memory);
            taken(what, two, gets);
            assert!(!crate::win32::user::refit_waits_for(&two.waiter, WAITER), "{what}: done");
        }
    }
}

/// The window has the new sizes, or place.
fn taken(what: &str, two: &Two, gets: Gets) {
    let shared = two.waiter.shared.borrow();
    let window = shared.gui.window(two.hwnd).unwrap();
    assert_eq!(window.style & WS_CHILD, 0);
    match gets {
        Gets::Frame => assert_eq!(window.metrics, border_of_seven(), "{what}"),
        _ => {
            let frame = window.metrics.frame_width(window.style, 0);
            assert_eq!((window.x, window.y, window.width, window.height), (-frame, -frame, 500 + 2 * frame, 400 + 2 * frame), "{what}");
        }
    }
}

#[test]
fn what_another_process_does_ends_get_messages_sleep() {
    for (what, change, gets) in CHANGES {
        let (parks, message) = on_a_thread(what, move || {
            let two = two();
            // (Told to stop once its sleep ended: what GetMessage carries
            // out itself gives the program no message.)
            let (message, parks) = change_before_the_sleep(&two, change, true, |thread| {
                crate::win32::user::fetch_message(&two.waiter, thread, 0, 0, 0, true, true).expect("a message").message
            });
            match gets {
                Gets::Frame | Gets::WorkArea => taken(what, &two, gets),
                Gets::Sent(_) => assert!(two.waiter.shared.borrow().gui.sent.is_empty(), "{what}: carried out"),
                Gets::Posted(_) | Gets::ThreadPosted(_) | Gets::Activation => {}
            }
            end(&two);
            (parks, message)
        });
        assert_eq!(parks, (1, 0), "{what}: one sleep, ended by the wake (it got message {message:#x})");
        if let Gets::Posted(number) | Gets::ThreadPosted(number) = gets {
            assert_eq!(message, number, "{what}");
        }
    }
}

#[test]
fn a_parameter_that_places_no_window_wakes_nobody() {
    let two = two();
    let _interest = kobj::interest(two.pid, &[kobj::KEY_MESSAGES]);
    let woken = || kobj::park(core::time::Duration::ZERO);
    keep(&two.other, |kept| kept.wheel_lines = Some(5));
    keep(&two.other, |kept| kept.caret_timeout = Some(9000));
    assert!(!woken(), "read by the next call");
    assert!(!crate::win32::user::refit_waits_for(&two.waiter, WAITER));
    assert_eq!(crate::win32::user::wheel_scroll_lines(&two.waiter.shared.borrow().gui), 5);
    // The same sizes set again: nothing to take either.
    keep(&two.other, |kept| kept.frame = FrameMetrics::default());
    assert!(!woken());
    keep(&two.other, |kept| {
        kept.nonclient = Some(vec![0; 344]);
        kept.frame = border_of_seven();
    });
    assert!(woken(), "new frame sizes");
    // Its own SET (its windows are placed inside the call) wakes others.
    keep(&two.waiter, |kept| kept.frame = FrameMetrics::default());
    assert!(!woken());
    end(&two);
}
