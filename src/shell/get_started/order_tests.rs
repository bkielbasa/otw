//! Get started among the other windows (#2487): the keyboard when it
//! opens, under what is used after it, on the taskbar, closed by Escape.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::get_started_page::{app_center, on_screen, paint_layer, past_components, says};
use super::*;
use crate::shell::activation::{Activation, Change};
use crate::shell::dock::{group::Mark, pins};
use crate::shell::get_started::{self, window::Target, window::TITLE};

/// Alice's first sign-in: the desktop, Get started on it.
fn signed_in(tag: &str) -> Fixture {
    let mut f = fixture(tag);
    app_center(&f);
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    past_components(&mut f);
    f
}

/// Whether Get started draws anything in `layer` where its caption is
/// (compared with the same layer without the window).
fn drawn_in(f: &mut Fixture, layer: Layer) -> bool {
    let (x, y) = on_screen(f, |w| w.caption_rect());
    let with = paint_layer(&f.shell, layer);
    let window = f.shell.get_started.window.take();
    let without = paint_layer(&f.shell, layer);
    f.shell.get_started.window = window;
    (x - 150..x + 150).any(|x| with.get(x, y) != without.get(x, y))
}

#[test]
fn the_first_sign_in_gives_get_started_the_keyboard_and_its_helper_does_not_take_it() {
    let mut f = signed_in("gs-order-focus");
    assert!(f.shell.get_started_focused() && f.shell.wants_keyboard() && f.shell.has_focus());
    assert!(!f.shell.dialog_over_program(), "there is no program under it");
    // The helper is no program the user waits for: the desktop runs it in
    // the background (`is_helper`), so its start takes no focus.
    assert!(!f.shell.launch_pending());
    let helper = f.shell.take_launch().expect("the catalogue is asked");
    assert!(get_started::is_helper(&crate::shell::launch::command_line(&helper.name, &helper.arguments)));
    // Its answer arrives: the keyboard stays, Tab goes through the parts
    // and Enter presses the main one.
    says(&mut f, "run=1\nstate=done\nprogram=Mozilla.Firefox\tFirefox\t162.0.2\t0\nend\n");
    assert!(f.shell.get_started_focused());
    let part = |f: &Fixture| f.shell.get_started().unwrap().focused(&f.shell.get_started.model);
    let first = part(&f);
    let mut seen = vec![first];
    loop {
        press(&mut f.shell, Key::Tab);
        if part(&f) == first {
            break;
        }
        seen.push(part(&f));
        assert!(seen.len() < 10, "{seen:?}");
    }
    for target in [Target::Check(0), Target::Button(0), Target::Skip] {
        assert!(seen.contains(&target), "{target:?} in {seen:?}");
    }
    end_accounts();
}

#[test]
fn only_the_app_centers_helper_mode_runs_in_the_background() {
    for helper in [
        "app-center-gui.exe --starter \"C:\\Users\\A B\\s.txt\" 1 offer X.Y",
        "\"C:\\Program Files\\App Center\\app-center-gui.exe\" --starter s 1 install X.Y",
        "APP-CENTER-GUI.exe  --starter s 1 offer X.Y",
        // The Components page's (#3051).
        "app-center-gui.exe --components \"C:\\Users\\A B\\c.txt\" 1 look",
        "\"C:\\Program Files\\App Center\\app-center-gui.exe\" --components c 2 install vcredist-x64 firefox",
    ] {
        assert!(get_started::is_helper(helper), "{helper}");
    }
    for other in ["app-center-gui.exe", "app-center-gui.exe --starters", "app-center-gui.exe C:\\x --starter", "setup.exe --starter s 1 offer X.Y", "my-app-center-gui.exe --starter s", ""] {
        assert!(!get_started::is_helper(other), "{other}");
    }
}

#[test]
fn a_window_used_after_get_started_is_over_it() {
    let mut f = signed_in("gs-order-over");
    let at = on_screen(&f, |w| w.body());
    assert!(drawn_in(&mut f, Layer::Foreground) && !drawn_in(&mut f, Layer::Top), "in use, not on top");
    assert_eq!(f.shell.shell_window_at(at.0, at.1, true), Some(ShellWindow::GetStarted));
    // Settings, over the same place.
    f.shell.open_settings(settings::Section::About);
    assert!(f.shell.settings().unwrap().rect.contains(at.0, at.1));
    assert!(!f.shell.get_started_focused() && f.shell.focus == Focus::Settings);
    assert_eq!(f.shell.shell_window_at(at.0, at.1, false), Some(ShellWindow::Settings));
    assert!(!drawn_in(&mut f, Layer::Foreground) && !drawn_in(&mut f, Layer::Top));
    // What its helper says later does not bring it back.
    says(&mut f, "run=1\nstate=failed\nerror=No network\nend\n");
    assert!(!f.shell.get_started_focused() && f.shell.focus == Focus::Settings);
    // Settings closed: it is the next window.
    f.shell.close_settings();
    assert!(f.shell.get_started_focused());
    // The folder window.
    f.shell.explore(parse_path(setup::WINDOWS));
    assert!(f.shell.foreground_explorer() && !f.shell.get_started_focused());
    assert_eq!(f.shell.own_windows().iter().map(|w| w.title == TITLE).collect::<Vec<_>>(), [false, true]);
    f.shell.execute(Command::Minimize, Place::Explorer);
    assert!(f.shell.get_started_focused());
    // Closed from the taskbar while Get started is in use: it stays so.
    f.shell.execute(Command::Close, Place::Explorer);
    assert!(f.shell.get_started_focused());
    // A program's window (Firefox, its Open dialog): the pointer, the
    // wheel and the keys there are the program's.
    f.shell.focus_program();
    assert!(!f.shell.get_started_focused() && !f.shell.wants_keyboard() && !f.shell.has_focus());
    assert_eq!(f.shell.pointer_down(at.0, at.1, Button::Left, true, &[]), PointerOutcome::Unhandled);
    f.shell.pointer_up(at.0, at.1, Button::Left, true);
    assert!(!f.shell.top_window_at(at.0, at.1) && f.shell.cursor(at.0, at.1, true).is_none());
    assert!(!drawn_in(&mut f, Layer::Foreground) && !drawn_in(&mut f, Layer::Top) && drawn_in(&mut f, Layer::Background));
    assert!(!f.shell.key(Key::Escape, Mods::default()), "the program's key");
    assert!(f.shell.get_started().is_some());
    // The last program ended: it is in front again.
    f.shell.program_exited(None);
    assert!(f.shell.get_started_focused());
    end_accounts();
}

#[test]
fn get_started_is_on_the_taskbar_and_its_button_brings_it_back() {
    let mut f = signed_in("gs-order-taskbar");
    let button = |f: &Fixture, tasks: &[Task]| f.shell.dock_button_rects(tasks).into_iter().find(|(key, _)| key == pins::GET_STARTED).map(|(_, rect)| center(rect));
    let mark = |f: &Fixture, tasks: &[Task]| f.shell.dock_groups(tasks).iter().find(|g| g.key == pins::GET_STARTED).map(|g| (g.tip(), g.mark()));
    assert_eq!(mark(&f, &[]), Some((TITLE.into(), Mark::Active)));
    // Under a program's window in use: its button gives it the keyboard.
    let tasks = [Task { label: "Mozilla Firefox".into(), active: true, program: "firefox.exe".into(), window: (0x40, 0x1_0010), ..Default::default() }];
    f.shell.focus_program();
    assert_eq!(mark(&f, &tasks), Some((TITLE.into(), Mark::Running)));
    let mut a = Activation::default();
    let mut step = |f: &Fixture, foreground| a.step(f.shell.has_focus(), f.shell.dialog_over_program(), true, foreground, 1);
    assert_eq!(step(&f, tasks[0].window), Change::None);
    let at = button(&f, &tasks).expect("it has a button");
    assert_eq!(f.shell.pointer_down(at.0, at.1, Button::Left, false, &tasks), PointerOutcome::Handled);
    f.shell.pointer_up(at.0, at.1, Button::Left, false);
    assert!(f.shell.get_started_focused());
    assert_eq!(step(&f, tasks[0].window), Change::Deactivate);
    // Escape gives the program's window the keyboard back.
    press(&mut f.shell, Key::Escape);
    assert_eq!(step(&f, (0, 0)), Change::GiveBack { pid: 0x40, hwnd: 0x1_0010 });
    assert!(button(&f, &tasks).is_none(), "closed: no button");
    // The button's menu closes it too.
    f.shell.open_get_started();
    f.shell.dock_action(crate::shell::dock::Action::Close(crate::shell::dock::Target::GetStarted));
    assert!(f.shell.get_started().is_none());
    end_accounts();
}

#[test]
fn escape_closes_it_as_skip_does_and_it_does_not_come_back() {
    for escape in [true, false] {
        let mut f = signed_in(if escape { "gs-order-escape" } else { "gs-order-skip" });
        if escape {
            // (No press on the window first.)
            press(&mut f.shell, Key::Escape);
        } else {
            let skip = on_screen(&f, |w| w.skip_rect());
            click(&mut f.shell, skip);
        }
        assert!(f.shell.get_started().is_none() && !f.shell.get_started_focused());
        assert_eq!(f.shell.focus, Focus::Desktop);
        assert!(get_started::shown(&f.shell.user_key()));
        log_on_as(&mut f, 0, "secret");
        assert!(f.shell.get_started().is_none());
        end_accounts();
    }
}
