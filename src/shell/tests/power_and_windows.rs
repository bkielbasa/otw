//! Shutting down, which window has the keyboard, painting, folder windows'
//! buttons and the tray's icons.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[test]
fn programs_start_while_others_run_and_are_asked_at_shut_down() {
    let mut f = fixture("busy");
    f.shell.running = vec!["NOTEPAD.EXE".into()];
    f.shell.open_path(parse_path("\\WINDOWS\\MSPAINT.EXE"), 0);
    assert_eq!(f.shell.take_launch().unwrap().name, "MSPAINT.EXE");
    f.shell.execute(Command::ShutDown, Place::Desktop);
    assert_eq!(f.shell.dialog_title(), Some("Shut Down"));
    assert!(f.shell.dialog.as_ref().is_some_and(|d| d.lines.join(" ").contains("NOTEPAD.EXE")));
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.quit, "the session ends; the programs are asked to close");
}

#[test]
fn ctrl_alt_del_offers_lock_sleep_restart_and_shut_down() {
    let mut f = fixture("security");
    f.shell.can_sleep = true;
    f.shell.security_options();
    assert!(f.shell.secure_shown());
    assert!(matches!(f.shell.power_screen(), Some(power::Screen::Options { sleep: true, .. })));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.power_screen().is_none());
    f.shell.security_options();
    press(&mut f.shell, Key::Char('s'));
    assert!(f.shell.sleep && f.shell.power_screen().is_none());
    f.shell.security_options();
    press(&mut f.shell, Key::Char('r'));
    assert!(f.shell.restart);
    // Sleep is in the Menu's power menu when the machine can sleep.
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Power");
    assert!(f.shell.menu_item_rect("Sleep").is_some());
    press(&mut f.shell, Key::Escape);
    press(&mut f.shell, Key::Escape);
    f.shell.can_sleep = false;
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Power");
    assert!(f.shell.menu_item_rect("Sleep").is_none());
}

#[test]
fn blocked_screen_hands_the_choice_to_the_host() {
    let mut f = fixture("blocked");
    let blocked = power::Screen::blocked(power::Ending::ShutDown, vec![("NOTEPAD.EXE".into(), power::Holding::Refused)]);
    f.shell.show_power(Some(blocked.clone()));
    assert!(f.shell.secure_shown());
    press(&mut f.shell, Key::Escape);
    assert_eq!(f.shell.take_power_choice(), Some(power::Choice::Cancel));
    // The host closes the screen when it is done.
    assert_eq!(f.shell.power_screen(), Some(&blocked));
    press(&mut f.shell, Key::Tab);
    assert_eq!(f.shell.take_power_choice(), None, "from Cancel to the other button");
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_power_choice(), Some(power::Choice::Force));
    f.shell.show_power(None);
    assert!(!f.shell.secure_shown());
}

#[test]
fn shut_down_asks_first() {
    let mut f = fixture("shutdown");
    f.shell.key(
        Key::F4,
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    assert_eq!(f.shell.dialog_title(), Some("Shut Down"));
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.quit);
}

#[test]
fn no_is_chosen_by_a_press_on_it_not_by_a_release() {
    // #165, at the screen size it was seen at: No's centre was (1000, 554)
    // over a 28-high taskbar; 544 over the 48-high one (#1816), the dialog
    // centred in the work area.
    // QEMU's PS/2 mouse sent the press with the rest of a long move it had
    // held back, so the press came at (635, 554), outside the question,
    // and the release on No. As on Windows, that chooses nothing.
    let mut f = fixture("shutdown-no");
    f.shell.set_screen(1920, 1080);
    let alt = Mods { alt: true, ..Mods::default() };
    f.shell.key(Key::F4, alt);
    assert_eq!(f.shell.dialog_title(), Some("Shut Down"));
    let no = f.shell.dialog_button_rect("No").unwrap();
    assert_eq!(center(no), (1000, 544));
    f.shell.pointer_move(635, 544);
    f.shell.pointer_down(635, 544, Button::Left, false, &[]);
    f.shell.pointer_move(1000, 544);
    f.shell.pointer_up(1000, 544, Button::Left, false);
    assert_eq!(f.shell.dialog_title(), Some("Shut Down"), "a press outside the question is not a click on No");
    // A click on No closes it, and nothing shuts down.
    click(&mut f.shell, center(no));
    assert_eq!(f.shell.dialog_title(), None);
    assert!(!f.shell.quit);
}

#[test]
fn programs_get_the_keyboard_only_when_focused() {
    let mut f = fixture("focus");
    assert!(f.shell.wants_keyboard());
    assert_eq!(
        f.shell.pointer_down(300, 300, Button::Left, true, &[]),
        PointerOutcome::Unhandled
    );
    assert!(!f.shell.wants_keyboard());
    assert!(!f.shell.key(Key::Char('a'), Mods::default()));
    let tasks = [Task {
        label: "Untitled - Notepad".into(),
        active: true,
        flashing: false,
        program: "NOTEPAD.EXE".into(),
        window: (0, 0), minimized: false,
        ..Default::default()
    }];
    let button = f.shell.dock_button_rects(&tasks).into_iter().find(|(k, _)| k == "NOTEPAD.EXE").unwrap().1;
    let (x, y) = center(button);
    assert_eq!(
        f.shell.pointer_down(x, y, Button::Left, false, &tasks),
        PointerOutcome::Task(0)
    );
}

#[test]
fn every_layer_paints() {
    let mut f = fixture("paint");
    f.shell.explore(parse_path(setup::WINDOWS));
    f.shell.open_menu(MenuOwner::Start, None, false);
    let mut surface = Surface::new(1024, 700, 24);
    for layer in [Layer::Background, Layer::Foreground, Layer::Top] {
        f.shell.paint(
            &mut surface,
            layer,
            &[Task {
                label: "Paint".into(),
                active: false,
                flashing: false,
                program: "MSPAINT.EXE".into(),
                window: (0, 0), minimized: false,
                ..Default::default()
            }],
        );
    }
    // The dark desktop, the black taskbar, and the menu with its search
    // field.
    assert_eq!(surface.get(1000, 600), Some(theme::desktop_shade(600, 700)));
    assert_eq!(surface.get(600, 690), Some(theme::taskbar()));
    // (#1797: the Menu is the panel of tiles, its search field on top.)
    let panel = f.shell.grid.as_ref().unwrap();
    let (r, search) = (panel.layout.rect, panel.layout.search);
    assert_eq!(surface.get(r.left + 10, search.bottom + 4), Some(theme::surface()));
    let edge = surface.get(search.left + 60, search.top);
    assert!(edge == Some(theme::accent()) || edge == Some(theme::border()), "{edge:?}");
    assert_eq!(surface.get(search.right - 20, search.top + 5), Some(theme::well()));
    // The folder window shows Notepad's own icon (not the generic one).
    let e = f.shell.explorer.as_ref().unwrap();
    let row = e
        .entries
        .iter()
        .position(|entry| entry.name == "NOTEPAD.EXE")
        .unwrap();
    let (icon, _) = f
        .shell
        .icon_for(&parse_path("\\WINDOWS\\NOTEPAD.EXE"), false, 16, 0);
    if crate::test_binary("win95/NOTEPAD.EXE").is_some() {
        assert_ne!(icon, icons::Picture::Art(Art::Program));
    }
    assert!(row < f.shell.visible_rows(e));
}

#[test]
fn folder_window_minimizes_maximizes_and_restores() {
    let mut f = fixture("winstate");
    f.shell.explore(parse_path(setup::WINDOWS));
    let normal = f.shell.explorer.as_ref().unwrap().rect;

    // The maximize button fills the desktop above the taskbar.
    let max = Shell::max_rect(f.shell.explorer.as_ref().unwrap());
    click(&mut f.shell, center(max));
    assert_eq!(
        f.shell.explorer.as_ref().unwrap().rect,
        Rect::new(0, 0, 1024, 700 - TASKBAR_HEIGHT)
    );
    // Double-clicking the title bar restores it.
    let caption = Shell::caption_rect(f.shell.explorer.as_ref().unwrap());
    double_click(&mut f.shell, (caption.left + 100, caption.top + 8));
    assert_eq!(f.shell.explorer.as_ref().unwrap().rect, normal);

    // Minimize hides it; its taskbar button brings it back, and clicking
    // the button of the window in use minimizes it again.
    let min = Shell::min_rect(f.shell.explorer.as_ref().unwrap());
    click(&mut f.shell, center(min));
    assert!(!f.shell.foreground_explorer());
    assert!(!f.shell.in_explorer(normal.left + 50, normal.top + 50));
    // (Its pinned button, #1797.)
    let button = center(f.shell.dock_buttons()[0].1);
    click(&mut f.shell, button);
    assert!(f.shell.foreground_explorer());
    click(&mut f.shell, button);
    assert!(!f.shell.foreground_explorer());
    click(&mut f.shell, button);

    // The window menu from the keyboard: Alt+Shift+Space (Alt+Space is
    // the launcher's, #507), X maximizes; from the caption icon, R
    // restores.
    f.shell.key(
        Key::Char(' '),
        Mods {
            alt: true,
            shift: true,
            ..Mods::default()
        },
    );
    assert!(f.shell.menu_open());
    press(&mut f.shell, Key::Char('x'));
    assert!(f.shell.explorer.as_ref().unwrap().restore.is_some());
    let icon = Shell::icon_rect(f.shell.explorer.as_ref().unwrap());
    click(&mut f.shell, center(icon));
    press(&mut f.shell, Key::Char('r'));
    assert_eq!(f.shell.explorer.as_ref().unwrap().rect, normal);
}

#[test]
fn tray_icons_report_clicks_and_show_tips() {
    let mut f = fixture("tray");
    f.shell.set_tray(vec![TrayItem {
        icon: None,
        tip: "Volume".into(),
        ..TrayItem::default()
    }]);
    let icon = center(f.shell.tray_icon_rect(0));
    // The clock and icon take space from the task buttons.
    assert!(f.shell.dock_buttons().last().unwrap().1.right <= f.shell.tray_rect().left);

    assert_eq!(
        f.shell
            .pointer_down(icon.0, icon.1, Button::Left, false, &[]),
        PointerOutcome::Tray(0, TrayEvent::Down(Button::Left))
    );
    assert_eq!(
        f.shell.pointer_up(icon.0, icon.1, Button::Left, false),
        PointerOutcome::Tray(0, TrayEvent::Up(Button::Left))
    );
    assert_eq!(
        f.shell
            .pointer_down(icon.0, icon.1, Button::Left, false, &[]),
        PointerOutcome::Tray(0, TrayEvent::DoubleClick(Button::Left))
    );
    f.shell.pointer_up(icon.0, icon.1, Button::Left, false);
    assert_eq!(
        f.shell
            .pointer_down(icon.0, icon.1, Button::Right, false, &[]),
        PointerOutcome::Tray(0, TrayEvent::Down(Button::Right))
    );
    assert_eq!(
        f.shell.pointer_up(icon.0, icon.1, Button::Right, false),
        PointerOutcome::Tray(0, TrayEvent::Up(Button::Right))
    );
    assert_eq!(TrayEvent::DoubleClick(Button::Left).message(), 0x203);
    assert_eq!(TrayEvent::Up(Button::Right).message(), 0x205);

    // Hovering shows the tip above the taskbar.
    assert!(f.shell.pointer_move(icon.0, icon.1));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    let tray = f.shell.tray_rect();
    assert_eq!(
        surface.get(icon.0, tray.top - 20),
        Some(theme::raised()),
        "tooltip background"
    );
}
