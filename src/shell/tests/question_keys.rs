//! The keys of the shell's boxes of buttons (#3012): the button drawn as
//! chosen is the one Enter and Space press, Tab and the arrows move it;
//! and no key or press meant for the program below answers the firewall's
//! question or the User Account Control screen.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::shell::question::QUIET;
use crate::win32::keystate::held;

const SHIFT: Mods = Mods { ctrl: false, alt: false, shift: true, logo: false };
const NONE: Mods = Mods { ctrl: false, alt: false, shift: false, logo: false };

/// The firewall asks about a program; the question is up, not drawn yet.
fn firewall_asks(f: &mut Fixture) -> u64 {
    held::forget();
    let id = prompt::post_change("OTW Firewall", "OTW Firewall has blocked some features of server.exe.", "server.exe", "C:\\SERVER.EXE", ["Allow access", "Keep blocking"]);
    assert!(f.shell.poll_prompts());
    assert_eq!(f.shell.prompt_shown().map(|r| r.id), Some(id));
    id
}

/// The frame with the box is on the screen.
fn drawn(f: &Fixture) -> Surface {
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    surface
}

/// The question is up, and the user has read it.
fn firewall_asked(f: &mut Fixture) -> u64 {
    let id = firewall_asks(f);
    drawn(f);
    test_time::pass(QUIET);
    id
}

/// The button of the box drawn in the accent: the one, of those named.
fn drawn_chosen(f: &Fixture, labels: &[&str]) -> String {
    let surface = drawn(f);
    let accent: Vec<&str> = labels
        .iter()
        .copied()
        .filter(|label| {
            let r = f.shell.dialog_button_rect(label).unwrap_or_else(|| panic!("a button {label}"));
            surface.get(r.left + 5, r.top + 5) == Some(theme::accent_strong())
        })
        .collect();
    assert_eq!(accent.len(), 1, "one chosen button: {accent:?}");
    accent[0].to_owned()
}

const ANSWERS: [&str; 2] = ["Allow access", "Keep blocking"];

/// What was seen with qBittorrent: Tab, then Enter, allowed it.
#[test]
fn tab_then_enter_or_space_keeps_blocking() {
    for answer in [Key::Enter, Key::Char(' ')] {
        let mut f = fixture("question-tab");
        let id = firewall_asked(&mut f);
        assert_eq!(drawn_chosen(&f, &ANSWERS), "Allow access");
        assert!(f.shell.key(Key::Tab, NONE));
        assert_eq!(drawn_chosen(&f, &ANSWERS), "Keep blocking");
        assert_eq!(prompt::take_answer(id), None, "only moved");
        assert!(f.shell.key(answer, NONE));
        assert_eq!(prompt::take_answer(id), Some(1), "{answer:?}");
        assert!(f.shell.dialog_title().is_none());
    }
}

#[test]
fn enter_and_space_press_the_button_drawn_as_chosen_wherever_the_keys_moved_it() {
    let moves: [(&[(Key, Mods)], usize); 8] = [
        (&[], 0),
        (&[(Key::Tab, SHIFT)], 1),
        (&[(Key::Right, NONE)], 1),
        (&[(Key::Left, NONE)], 1),
        (&[(Key::Tab, NONE), (Key::Tab, NONE)], 0),
        (&[(Key::Tab, NONE), (Key::Tab, SHIFT)], 0),
        (&[(Key::Right, NONE), (Key::Left, NONE)], 0),
        (&[(Key::Down, NONE), (Key::Up, NONE), (Key::Down, NONE)], 1),
    ];
    for (keys, choice) in moves {
        for answer in [Key::Enter, Key::Char(' ')] {
            let mut f = fixture("question-moves");
            let id = firewall_asked(&mut f);
            for &(key, mods) in keys {
                f.shell.key(key, mods);
            }
            assert_eq!(drawn_chosen(&f, &ANSWERS), ANSWERS[choice], "{keys:?}");
            f.shell.key(answer, NONE);
            // (No accounts here: allowed with no administrator asked.)
            assert_eq!(prompt::take_answer(id), Some(choice), "{keys:?} {answer:?}");
        }
    }
}

#[test]
fn escape_and_the_close_button_keep_blocking_whatever_is_chosen() {
    for moved in [false, true] {
        for close in [false, true] {
            let mut f = fixture("question-dismissed");
            let id = firewall_asked(&mut f);
            if moved {
                f.shell.key(Key::Tab, NONE);
            }
            if close {
                let (x, y) = center(Shell::dialog_close_rect(f.shell.dialog.as_ref().unwrap()));
                f.shell.pointer_down(x, y, Button::Left, false, &[]);
            } else {
                f.shell.key(Key::Escape, NONE);
            }
            assert_eq!(prompt::take_answer(id), Some(1), "moved {moved}, close button {close}");
        }
    }
}

/// Typing on without looking up: no key answers, however long it goes on,
/// and the box waits as it came up; nor does a key before the box is on
/// the screen at all.
#[test]
fn typing_meant_for_the_program_below_answers_nothing() {
    let mut f = fixture("question-typing");
    let id = firewall_asks(&mut f);
    // The machine was busy: no frame with the box yet, for a while.
    test_time::pass(QUIET * 4);
    assert!(f.shell.key(Key::Enter, NONE), "not the program's either");
    drawn(&f);
    let step = Duration::from_millis(200);
    for key in "yes it is ".chars().map(Key::Char).chain([Key::Tab, Key::Escape, Key::Enter, Key::Char(' '), Key::Enter]) {
        test_time::pass(step);
        assert!(f.shell.key(key, NONE));
        assert_eq!(f.shell.prompt_shown().map(|r| r.id), Some(id), "{key:?}");
    }
    assert!(prompt::is_open(id) && prompt::take_answer(id).is_none(), "unanswered: still blocked");
    assert_eq!(drawn_chosen(&f, &ANSWERS), "Allow access", "Tab moved nothing");
    // A pause, then the rest of the sentence: its letters are typing too.
    test_time::pass(QUIET);
    for key in [Key::Char('o'), Key::Char('k'), Key::Char(' '), Key::Enter] {
        f.shell.key(key, NONE);
        test_time::pass(step);
    }
    assert!(prompt::is_open(id), "still asking");
    // The user looks up: the box takes the keys.
    test_time::pass(QUIET);
    f.shell.key(Key::Tab, NONE);
    f.shell.key(Key::Enter, NONE);
    assert_eq!(prompt::take_answer(id), Some(1));
}

/// Enter or Space held down as the box comes up repeats into it for as
/// long as it is held, also past the wait (the first repeat may come a
/// second after the press); let go and pressed again, it answers.
#[test]
fn a_key_held_since_before_the_box_answers_only_when_pressed_again() {
    for (vk, key) in [(0x0D, Key::Enter), (0x20, Key::Char(' '))] {
        let mut f = fixture("question-held");
        held::forget();
        held::pressed(vk, true);
        let id = prompt::post_change("OTW Firewall", "Blocked.", "server.exe", "C:\\SERVER.EXE", ANSWERS);
        assert!(f.shell.poll_prompts());
        drawn(&f);
        test_time::pass(QUIET * 2);
        for _ in 0..40 {
            held::pressed(vk, true);
            assert!(f.shell.key(key, NONE));
            test_time::pass(Duration::from_millis(33));
        }
        assert!(prompt::is_open(id), "{key:?} held");
        held::pressed(vk, false);
        test_time::pass(QUIET);
        held::pressed(vk, true);
        f.shell.key(key, NONE);
        assert_eq!(prompt::take_answer(id), Some(0), "pressed afresh");
        held::forget();
    }
}

/// A press where the box comes up is the program's below, and a second
/// one soon after it (a double click) is no answer either.
#[test]
fn a_press_as_the_box_comes_up_does_not_allow() {
    let mut f = fixture("question-press");
    let id = firewall_asks(&mut f);
    let (x, y) = center(f.shell.dialog_button_rect("Allow access").unwrap());
    let press = |f: &mut Fixture| {
        assert_eq!(f.shell.pointer_down(x, y, Button::Left, false, &[]), PointerOutcome::Handled);
        f.shell.pointer_up(x, y, Button::Left, false);
    };
    press(&mut f);
    drawn(&f);
    for _ in 0..3 {
        test_time::pass(QUIET - Duration::from_millis(1));
        press(&mut f);
        assert!(prompt::is_open(id));
    }
    test_time::pass(QUIET);
    press(&mut f);
    assert_eq!(prompt::take_answer(id), Some(0), "looked at, then pressed");
}

/// The box that comes back when the Menu over it closes, or the next one
/// after an answer, is looked at afresh.
#[test]
fn a_question_that_comes_back_or_follows_another_is_looked_at_afresh() {
    let mut f = fixture("question-back");
    let first = firewall_asked(&mut f);
    f.shell.key(Key::Logo, NONE);
    assert!(f.shell.menu_over_dialog());
    drawn(&f);
    f.shell.key(Key::Escape, NONE);
    assert_eq!(f.shell.prompt_shown().map(|r| r.id), Some(first));
    f.shell.key(Key::Enter, NONE);
    assert!(prompt::is_open(first));
    drawn(&f);
    test_time::pass(QUIET);
    let second = prompt::post_change("OTW Firewall", "Blocked.", "other.exe", "C:\\OTHER.EXE", ANSWERS);
    f.shell.key(Key::Escape, NONE);
    assert_eq!(prompt::take_answer(first), Some(1));
    assert_eq!(f.shell.prompt_shown().map(|r| r.id), Some(second));
    drawn(&f);
    f.shell.key(Key::Enter, NONE);
    assert!(prompt::is_open(second), "the second of two Enters");
}

/// The User Account Control screen: its No is chosen, and a `y`, Tab and
/// Enter or a press meant for the program below do not consent.
#[test]
fn typing_does_not_consent_on_the_user_account_control_screen() {
    let mut f = fixture("question-uac");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    held::forget();
    let id = prompt::post_elevation("Setup", "C:\\SETUP.EXE", "Unknown", "Alice", true);
    assert!(f.shell.poll_prompts());
    f.shell.key(Key::Char('y'), NONE);
    drawn(&f);
    let (x, y) = center(f.shell.elevation_shown().unwrap().layout((1024, 700)).yes);
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    for key in [Key::Char('y'), Key::Tab, Key::Enter] {
        test_time::pass(Duration::from_millis(100));
        assert!(f.shell.key(key, NONE));
    }
    let screen = f.shell.elevation_shown().expect("still asking");
    assert_eq!((screen.id, screen.focus), (id, elevate::Button::No));
    test_time::pass(QUIET);
    f.shell.key(Key::Enter, NONE);
    assert_eq!(prompt::take_elevation(id), Some(elevation::Answer::declined()), "Enter is No");
    end_accounts();
}

/// The shell's other boxes of buttons have the same keys.
#[test]
fn the_other_boxes_press_the_button_the_keys_chose() {
    // Yes or No: Tab, Enter is No, and the box answers at once.
    let mut f = fixture("question-confirm");
    let ask = |f: &mut Fixture| f.shell.offer_to_open("OTW", "Show the report?", parse_path("C:\\WINDOWS\\WIN.INI"));
    ask(&mut f);
    assert_eq!(drawn_chosen(&f, &["Yes", "No"]), "Yes");
    f.shell.key(Key::Tab, NONE);
    assert_eq!(drawn_chosen(&f, &["Yes", "No"]), "No");
    f.shell.key(Key::Enter, NONE);
    assert!(f.shell.dialog_title().is_none() && f.shell.take_launch().is_none(), "nothing opened");
    // One button: Tab stays on it.
    f.shell.show_message("Note", "Something happened.");
    f.shell.key(Key::Tab, NONE);
    assert_eq!(drawn_chosen(&f, &["OK"]), "OK");
    f.shell.key(Key::Char(' '), NONE);
    assert!(f.shell.dialog_title().is_none());
}

/// "Not responding": Enter always waited, with the other button drawn as
/// chosen.
#[test]
fn a_program_that_does_not_respond_is_waited_for_and_that_button_is_drawn_chosen() {
    let labels = ["Close the program", "Wait"];
    let mut f = fixture("question-hung");
    let pid = 0x7FFF_FFF0;
    let ask = |f: &mut Fixture| f.shell.dialog = Some(f.shell.make_dialog("HANG.EXE", "HANG.EXE is not responding.", DialogKind::Hung(pid)));
    ask(&mut f);
    assert_eq!(drawn_chosen(&f, &labels), "Wait");
    f.shell.key(Key::Enter, NONE);
    assert_eq!(f.shell.waited, [pid]);
    f.shell.waited.clear();
    ask(&mut f);
    f.shell.key(Key::Tab, NONE);
    assert_eq!(drawn_chosen(&f, &labels), "Close the program");
    f.shell.key(Key::Enter, NONE);
    assert!(f.shell.waited.is_empty() && f.shell.dialog_title() != Some("HANG.EXE"));
}
