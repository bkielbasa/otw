//! The taskbar's square buttons (#1797) driven as the desktop drives
//! them: pins, grouping, clicks, their menus, the keyboard, the scales.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::shell::dock::{self, pins};

fn task(path: &str, label: &str, hwnd: u32, active: bool) -> Task {
    let program = path.rsplit('\\').next().unwrap_or(path).to_owned();
    Task { label: label.into(), active, program, path: path.into(), window: (40, hwnd), ..Default::default() }
}

fn keys(shell: &Shell, tasks: &[Task]) -> Vec<String> {
    shell.dock_button_rects(tasks).into_iter().map(|(k, _)| k).collect()
}

fn button(shell: &Shell, tasks: &[Task], key: &str) -> Rect {
    shell.dock_button_rects(tasks).into_iter().find(|(k, _)| k == key).unwrap_or_else(|| panic!("{key} has a button")).1
}

fn press_at(shell: &mut Shell, at: (i32, i32), button: Button, tasks: &[Task]) -> PointerOutcome {
    let outcome = shell.pointer_down(at.0, at.1, button, false, tasks);
    shell.pointer_up(at.0, at.1, button, false);
    outcome
}

fn win(shell: &mut Shell, ch: char) -> bool {
    shell.key(Key::Char(ch), Mods { logo: true, ..Mods::default() })
}

const FOX: &str = "C:\\Program Files\\Fox\\fox.exe";
const EDIT: &str = "C:\\Tools\\edit.exe";

#[test]
fn explorer_and_settings_are_pinned_by_default_and_start_when_clicked() {
    let mut f = fixture("dock-defaults");
    assert_eq!(keys(&f.shell, &[]), [pins::EXPLORER, pins::SETTINGS]);
    assert!(f.shell.taskbar_centred());
    // Not running: a click starts it; then it is running, in use.
    let at = center(button(&f.shell, &[], pins::SETTINGS));
    press_at(&mut f.shell, at, Button::Left, &[]);
    assert!(f.shell.settings().is_some());
    let groups = f.shell.dock_groups(&[]);
    assert_eq!(groups[1].mark(), dock::group::Mark::Active);
    assert_eq!(groups[0].mark(), dock::group::Mark::None);
    let at = center(button(&f.shell, &[], pins::EXPLORER));
    press_at(&mut f.shell, at, Button::Left, &[]);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
    let groups = f.shell.dock_groups(&[]);
    assert_eq!((groups[0].mark(), groups[1].mark()), (dock::group::Mark::Active, dock::group::Mark::Running));
    // The App Center, once installed, is pinned by default between them.
    std::fs::create_dir_all(disk(&f, "Program Files/App Center")).unwrap();
    std::fs::write(disk(&f, "Program Files/App Center/app-center-gui.exe"), b"MZ").unwrap();
    let fresh = pins::load(&f.shell.user_key(), pins::Place::Taskbar, f.shell.app_center_installed());
    assert_eq!(fresh[1].key, pins::APP_CENTER.to_uppercase());
}

#[test]
fn one_window_comes_to_the_front_and_several_are_listed_to_pick_from() {
    let mut f = fixture("dock-group");
    let tasks = [task(FOX, "Home", 0x10, false), task(EDIT, "notes.txt", 0x20, false), task(FOX, "News", 0x30, false)];
    assert_eq!(keys(&f.shell, &tasks), [pins::EXPLORER, pins::SETTINGS, &FOX.to_uppercase(), &EDIT.to_uppercase()]);
    // One window: the window system brings it forward.
    let edit = center(button(&f.shell, &tasks, &EDIT.to_uppercase()));
    assert_eq!(press_at(&mut f.shell, edit, Button::Left, &tasks), PointerOutcome::Task(1));
    // Two: their titles to pick from, above the button.
    let fox = button(&f.shell, &tasks, &FOX.to_uppercase());
    assert_eq!(press_at(&mut f.shell, center(fox), Button::Left, &tasks), PointerOutcome::Handled);
    let open = f.shell.menu.as_ref().expect("the windows' list");
    assert_eq!(open.menu.labels(), ["Home", "News"]);
    assert!(open.menu.rect().bottom <= 700 - TASKBAR_HEIGHT);
    let mid = open.menu.rect().left + open.menu.rect().width() / 2;
    assert!((mid - (fox.left + fox.width() / 2)).abs() <= 1, "centred over its button");
    // Its button again closes it.
    press_at(&mut f.shell, center(fox), Button::Left, &tasks);
    assert!(f.shell.menu.is_none());
    press_at(&mut f.shell, center(fox), Button::Left, &tasks);
    click_item(&mut f.shell, "News");
    assert_eq!(f.shell.take_switch(), Some((40, 0x30)));
}

#[test]
fn a_running_program_is_pinned_from_its_menu_and_stays_once_it_ends() {
    let mut f = fixture("dock-pin");
    let tasks = [task(FOX, "Home", 0x10, false)];
    let at = center(button(&f.shell, &tasks, &FOX.to_uppercase()));
    press_at(&mut f.shell, at, Button::Right, &tasks);
    let labels: Vec<String> = f.shell.menu.as_ref().unwrap().menu.labels().iter().map(|l| l.to_string()).collect();
    assert_eq!(labels, ["Fox", "Pin to taskbar", "", "Close window"]);
    click_item(&mut f.shell, "Pin to taskbar");
    assert_eq!(keys(&f.shell, &[]), [pins::EXPLORER, pins::SETTINGS, &FOX.to_uppercase()], "kept when it no longer runs");
    let kept = pins::load(&f.shell.user_key(), pins::Place::Taskbar, false);
    assert_eq!(kept[2], dock::Pin::program(FOX, FOX, "Fox"));
    // Clicking it starts it from its file.
    std::fs::create_dir_all(disk(&f, "Program Files/Fox")).unwrap();
    std::fs::write(disk(&f, "Program Files/Fox/fox.exe"), b"MZ").unwrap();
    let at = center(button(&f.shell, &[], &FOX.to_uppercase()));
    press_at(&mut f.shell, at, Button::Left, &[]);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\Program Files\\Fox\\fox.exe");
    // Unpinned: gone while it does not run.
    let at = center(button(&f.shell, &[], &FOX.to_uppercase()));
    press_at(&mut f.shell, at, Button::Right, &[]);
    click_item(&mut f.shell, "Unpin from taskbar");
    assert_eq!(keys(&f.shell, &[]), [pins::EXPLORER, pins::SETTINGS]);
    // Explorer and Settings unpinned too: nothing but the Menu button.
    for key in [pins::EXPLORER, pins::SETTINGS] {
        let at = center(button(&f.shell, &[], key));
        press_at(&mut f.shell, at, Button::Right, &[]);
        click_item(&mut f.shell, "Unpin from taskbar");
    }
    assert!(keys(&f.shell, &[]).is_empty());
    assert!(pins::load(&f.shell.user_key(), pins::Place::Taskbar, false).is_empty(), "none, not the defaults again");
}

#[test]
fn win_and_a_number_starts_or_shows_the_nth_program() {
    let mut f = fixture("dock-win-n");
    let tasks = [task(FOX, "Home", 0x10, true), task(FOX, "News", 0x30, false)];
    f.shell.focus_program();
    f.shell.observe_tasks(&tasks);
    // Win+1: Explorer, pinned, starts.
    assert!(win(&mut f.shell, '1'));
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
    // Win+3: Fox's window after the one in use.
    f.shell.focus_program();
    win(&mut f.shell, '3');
    assert_eq!(f.shell.take_switch(), Some((40, 0x30)));
    // Past the last: nothing.
    win(&mut f.shell, '9');
    assert_eq!(f.shell.take_switch(), None);
}

#[test]
fn win_t_gives_the_buttons_the_keyboard() {
    let mut f = fixture("dock-keys");
    let tasks = [task(FOX, "Home", 0x10, false), task(FOX, "News", 0x30, false)];
    f.shell.observe_tasks(&tasks);
    assert!(win(&mut f.shell, 't'));
    assert!(f.shell.wants_keyboard());
    assert_eq!(f.shell.dock.focus, Some(dock::Hit::Button(0)));
    press(&mut f.shell, Key::Left);
    assert_eq!(f.shell.dock.focus, Some(dock::Hit::Menu));
    press(&mut f.shell, Key::End);
    press(&mut f.shell, Key::Tab);
    assert_eq!(f.shell.dock.focus, Some(dock::Hit::Menu), "round");
    // Enter on Fox: its windows, the first highlighted.
    press(&mut f.shell, Key::Right);
    press(&mut f.shell, Key::Right);
    press(&mut f.shell, Key::Right);
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.menu.as_ref().unwrap().menu.hot_label(), Some("Home"));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.menu.is_none() && f.shell.dock.focus == Some(dock::Hit::Button(2)), "back on its button");
    // The menu key: its menu.
    press(&mut f.shell, Key::Apps);
    assert!(f.shell.menu_item_rect("Close all windows").is_some());
    press(&mut f.shell, Key::Escape);
    // Enter on the Menu button opens the Menu; Esc gives the keyboard back.
    press(&mut f.shell, Key::Home);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.grid_open() && f.shell.dock.focus.is_none());
    press(&mut f.shell, Key::Escape);
    win(&mut f.shell, 't');
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.dock.focus.is_none());
    // A pinned program not running: Enter starts it.
    win(&mut f.shell, 't');
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
}

#[test]
fn the_buttons_go_left_when_the_user_says_so_and_it_is_kept() {
    let mut f = fixture("dock-left");
    let centred = f.shell.start_rect();
    assert!(centred.left > 300);
    f.shell.set_taskbar_centred(false);
    assert!(!f.shell.taskbar_centred());
    assert_eq!(f.shell.start_rect().left, dock::layout::EDGE);
    assert_eq!(f.shell.start_rect().top, centred.top);
    // From Settings → Taskbar too.
    f.shell.open_settings(settings::Section::Taskbar);
    let (centre, _) = f.shell.settings().unwrap().taskbar.as_ref().unwrap().alignment_rects();
    click(&mut f.shell, center(centre));
    assert!(f.shell.taskbar_centred());
    assert_eq!(f.shell.start_rect(), centred);
}

#[test]
fn too_many_programs_wait_behind_a_chevron() {
    let mut f = fixture("dock-overflow");
    let tasks: Vec<Task> = (0..60).map(|i| task(&format!("C:\\P\\p{i}.exe"), &format!("Program {i}"), 0x100 + i, false)).collect();
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &tasks);
    let groups = f.shell.dock_groups(&tasks);
    let layout = f.shell.dock_layout(groups.len());
    let chevron = layout.chevron.expect("a chevron");
    assert!(chevron.right <= f.shell.tray_rect().left);
    assert!(layout.buttons.iter().all(|r| r.width() == r.height()));
    press_at(&mut f.shell, center(chevron), Button::Left, &tasks);
    let hidden = groups.len() - layout.buttons.len();
    assert_eq!(f.shell.menu.as_ref().unwrap().menu.labels().len(), hidden);
    click_item(&mut f.shell, "P59 - Program 59");
    assert_eq!(f.shell.take_switch(), Some((40, 0x100 + 59)));
}

#[test]
fn marks_show_in_use_and_attention_and_the_hover_square_is_the_hit_rectangle() {
    use crate::win32::dpi;
    for dpi_value in [96, 120, 144] {
        let mut f = fixture("dock-marks");
        dpi::set_shell_dpi(dpi_value);
        f.shell.focus_program();
        let tasks = [task(FOX, "Home", 0x10, true), Task { flashing: true, ..task(EDIT, "notes", 0x20, false) }];
        let s = f.shell.bar_scale();
        let fox = button(&f.shell, &tasks, &FOX.to_uppercase());
        let edit = button(&f.shell, &tasks, &EDIT.to_uppercase());
        let settings = button(&f.shell, &tasks, pins::SETTINGS);
        // The pointer on Settings: its rounded square, exactly its rectangle.
        f.shell.pointer_move(settings.left + 3, settings.top + 3);
        let mut surface = Surface::new(1024, 700, 24);
        f.shell.paint(&mut surface, Layer::Top, &tasks);
        let (bar, accent) = dock::paint::mark_rect(fox, dock::group::Mark::Active, s).unwrap();
        assert_eq!(accent, theme::accent());
        // (Its middle row: the pill's ends are rounded, #1816.)
        assert_eq!(surface.get(bar.left + 1, bar.top + bar.height() / 2), Some(theme::accent()), "{dpi_value}");
        let (flash, colour) = dock::paint::mark_rect(edit, dock::group::Mark::Attention, s).unwrap();
        assert_eq!(surface.get(flash.left + flash.width() / 2, flash.top), Some(colour));
        assert_eq!(surface.get(edit.left + 1, edit.top + edit.height() / 2), Some(theme::taskbar_flash()), "lit while it wants attention");
        let mid = settings.top + settings.height() / 2;
        assert_eq!(surface.get(settings.left, mid), Some(theme::taskbar_active()), "{dpi_value}: hovered");
        assert_eq!(surface.get(settings.right - 1, mid), Some(theme::taskbar_active()));
        assert_eq!(surface.get(settings.left - 1, mid), Some(theme::taskbar()), "{dpi_value}: nothing outside it");
        assert_eq!(surface.get(settings.right, mid), Some(theme::taskbar()));
        // And its tip: its name.
        assert_eq!(f.shell.dock_tip(&tasks).map(|(t, _)| t).as_deref(), Some("Settings"));
        // Inside the taskbar, whose height (the work area's end) is the
        // scale's, as before.
        assert_eq!(taskbar_height(), s.px(TASKBAR_HEIGHT));
        for (_, r) in f.shell.dock_button_rects(&tasks) {
            assert!(r.top >= 700 - taskbar_height() && r.bottom <= 700);
        }
    }
    dpi::set_shell_dpi(96);
}

#[test]
fn a_shell_window_shows_on_its_pinned_button_and_closes_from_its_menu() {
    let mut f = fixture("dock-shell-windows");
    f.shell.open_task_manager();
    assert_eq!(keys(&f.shell, &[]), [pins::EXPLORER, pins::SETTINGS, pins::TASK_MANAGER]);
    let groups = f.shell.dock_groups(&[]);
    assert_eq!(groups[2].mark(), dock::group::Mark::Active);
    let at = center(button(&f.shell, &[], pins::TASK_MANAGER));
    press_at(&mut f.shell, at, Button::Right, &[]);
    click_item(&mut f.shell, "Close window");
    assert!(f.shell.task_manager().is_none());
    assert_eq!(keys(&f.shell, &[]), [pins::EXPLORER, pins::SETTINGS]);
}

#[test]
fn a_pinned_button_keeps_its_pins_icon_and_the_window_list_shows_each_windows() {
    let mut f = fixture("dock-icons");
    let solid = |size: i32, color: u32| Bitmap { width: size, height: size, pixels: vec![Some(color); (size * size) as usize] };
    let own = Some((solid(16, 0xFF0000).into(), solid(32, 0x00FF00).into()));
    let tasks = [Task { icon: own.clone(), ..task(FOX, "Home", 0x10, false) }, Task { icon: own, ..task(FOX, "News", 0x30, false) }];
    f.shell.observe_tasks(&tasks);
    let fox = |shell: &Shell| shell.dock_groups(&tasks).into_iter().find(|g| g.key == FOX.to_uppercase()).unwrap();
    // Not pinned: its window's own icon.
    assert_eq!(f.shell.dock_icon(&fox(&f.shell), &tasks, 16), Picture::Bitmap(solid(16, 0xFF0000)));
    // Pinned: its file's, as before it started (no jump when it starts).
    f.shell.dock_action(dock::Action::Pin(pins::Place::Taskbar, dock::Pin::program(FOX, FOX, "Fox"), true));
    let file = f.shell.dock_icon(&fox(&f.shell), &[], 16);
    assert_eq!(f.shell.dock_icon(&fox(&f.shell), &tasks, 16), file);
    assert_ne!(file, Picture::Bitmap(solid(16, 0xFF0000)));
    // The windows' list: each one by its own icon.
    let at = center(button(&f.shell, &tasks, &FOX.to_uppercase()));
    press_at(&mut f.shell, at, Button::Left, &tasks);
    let menu = &f.shell.menu.as_ref().unwrap().menu;
    assert_eq!(menu.labels(), ["Home", "News"]);
    assert!(menu.items().iter().all(|i| i.icon == Some(Picture::Bitmap(solid(16, 0xFF0000)))));
}
