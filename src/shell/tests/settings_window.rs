//! The Settings window.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Settings ───────────────────────────────────────────────────────────

fn ctrl_tab(shell: &mut Shell, back: bool) {
    shell.key(Key::Tab, Mods { ctrl: true, shift: back, ..Mods::default() });
}

#[test]
fn settings_opens_from_the_menu_and_search_and_goes_through_its_sections() {
    let mut f = fixture("settings-nav");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "settin");
    assert_eq!(f.shell.grid_hot_label().as_deref(), Some("Settings"));
    press(&mut f.shell, Key::Enter);
    let window = f.shell.settings().expect("Settings is open");
    // Without accounts there is no User accounts section.
    assert!(!window.sections.contains(&settings::Section::Users));
    assert!(window.sections.contains(&settings::Section::Firewall));
    let first = window.sections[0];
    assert_eq!(window.section, first);
    // Ctrl+Tab goes through the sections and round.
    let count = window.sections.len();
    for _ in 0..count {
        ctrl_tab(&mut f.shell, false);
    }
    assert_eq!(f.shell.settings().unwrap().section, first);
    ctrl_tab(&mut f.shell, true);
    assert_eq!(f.shell.settings().unwrap().section, *f.shell.settings().unwrap().sections.last().unwrap());
    // The legacy user has every right: the Firewall page opens at once.
    let row = f.shell.settings().unwrap().nav_row(settings::Section::Firewall).unwrap();
    click(&mut f.shell, center(row));
    assert!(f.shell.firewall_panel().is_some());
    assert!(f.shell.elevation_shown().is_none());
    // It paints over the desktop (in front of programs: in use), its list
    // on the left.
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Foreground, &[]);
    let nav = f.shell.settings().unwrap().nav_rect();
    assert_eq!(surface.get(nav.left + 2, nav.bottom - 4), Some(theme::well()));
    // The caption moves it; Alt+F4 closes it.
    let caption = f.shell.settings().unwrap().caption_rect();
    let (x, y) = (caption.left + 60, caption.top + 6);
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    f.shell.pointer_move(x + 25, y + 15);
    f.shell.pointer_up(x + 25, y + 15, Button::Left, false);
    assert_eq!(f.shell.settings().unwrap().caption_rect().left, caption.left + 25);
    assert_eq!(f.shell.firewall_panel().unwrap().rect, f.shell.settings().unwrap().content_rect());
    f.shell.key(Key::F4, Mods { alt: true, ..Mods::default() });
    assert!(f.shell.settings().is_none());
    // The close button closes it too.
    f.shell.execute(Command::Settings(None), Place::Desktop);
    let close = f.shell.settings().unwrap().close_rect();
    click(&mut f.shell, center(close));
    assert!(f.shell.settings().is_none());
}

#[test]
fn administrators_sections_wait_for_an_administrator() {
    let mut f = fixture("settings-admin");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    f.shell.open_settings(settings::Section::Firewall);
    // Going to the section asks nothing yet: the page says what it needs.
    assert!(f.shell.settings().unwrap().locked());
    assert!(f.shell.elevation_shown().is_none() && f.shell.firewall_panel().is_none());
    let unlock = f.shell.settings().unwrap().unlock_rect();
    click(&mut f.shell, center(unlock));
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.firewall_panel().is_some());
    // User accounts asks again; No leaves it locked, the Firewall open.
    let row = f.shell.settings().unwrap().nav_row(settings::Section::Users).unwrap();
    click(&mut f.shell, center(row));
    assert!(f.shell.settings().unwrap().locked());
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('n'));
    assert!(f.shell.users_panel().is_none() && f.shell.firewall_panel().is_some());
    assert_eq!(f.shell.settings().unwrap().section, settings::Section::Users);
    // Logging off closes it.
    f.shell.log_off();
    assert!(f.shell.settings().is_none());
    end_accounts();
}

#[test]
fn the_display_page_shows_a_mode_and_takes_it_back_without_an_answer() {
    use crate::win32::adapter::{self, Mode, Takes};
    let mut f = fixture("settings-display");
    adapter::tests::install_memory(Takes::Now, Mode::new(1024, 768));
    // The desktop's context menu has Display settings.
    right_click(&mut f.shell, (900, 300));
    click_item(&mut f.shell, "Display settings");
    let page = f.shell.settings().and_then(|w| w.display.as_ref()).expect("the Display page");
    assert_eq!(page.modes.len(), 3);
    assert_eq!(page.selected_mode(), Some(Mode::new(1024, 768)));
    // Up (the largest are first), Enter: 1280x1024 now, and the question.
    press(&mut f.shell, Key::Up);
    press(&mut f.shell, Key::Enter);
    assert_eq!(adapter::current((0, 0)), Mode::new(1280, 1024));
    let generation = adapter::generation();
    let page = f.shell.settings().unwrap().display.as_ref().unwrap();
    assert_eq!(page.confirm.as_ref().map(|c| c.previous), Some(Mode::new(1024, 768)));
    // Unanswered, it goes back.
    let started = page.confirm.as_ref().unwrap().started;
    let outcome = f.shell.display_page().unwrap().tick(started + std::time::Duration::from_secs(display::CONFIRM_SECONDS));
    f.shell.display_outcome(outcome);
    assert_eq!(adapter::current((0, 0)), Mode::new(1024, 768));
    assert_eq!(adapter::generation(), generation + 1);
    assert_eq!(adapter::saved(), None);
    // Kept: it stays, and is the mode for the next start too.
    press(&mut f.shell, Key::Up);
    press(&mut f.shell, Key::Enter);
    let keep = f.shell.settings().unwrap().display.as_ref().unwrap().keep_rect();
    click(&mut f.shell, center(keep));
    assert_eq!(adapter::current((0, 0)), Mode::new(1280, 1024));
    assert_eq!(adapter::saved(), Some(Mode::new(1280, 1024)));
    assert!(f.shell.settings().unwrap().display.as_ref().unwrap().confirm.is_none());
    // The screen follows (the host's set_screen): the window stays on it.
    f.shell.set_screen(800, 600);
    let window = f.shell.settings().unwrap().rect;
    assert!(window.right <= 800 && window.bottom <= 600 - TASKBAR_HEIGHT);
}

#[test]
fn closing_settings_while_it_asks_takes_the_mode_back() {
    use crate::win32::adapter::{self, Mode, Takes};
    let mut f = fixture("settings-display-close");
    adapter::tests::install_memory(Takes::Now, Mode::new(1024, 768));
    f.shell.open_settings(settings::Section::Display);
    press(&mut f.shell, Key::Up);
    press(&mut f.shell, Key::Enter);
    assert_eq!(adapter::current((0, 0)), Mode::new(1280, 1024));
    f.shell.key(Key::F4, Mods { alt: true, ..Mods::default() });
    assert!(f.shell.settings().is_none());
    assert_eq!(adapter::current((0, 0)), Mode::new(1024, 768), "unanswered is Revert");
    // The close button, too.
    f.shell.open_settings(settings::Section::Display);
    press(&mut f.shell, Key::Up);
    press(&mut f.shell, Key::Enter);
    let close = f.shell.settings().unwrap().close_rect();
    click(&mut f.shell, center(close));
    assert_eq!(adapter::current((0, 0)), Mode::new(1024, 768));
}

#[test]
fn a_firmware_display_keeps_the_choice_for_the_next_start() {
    use crate::win32::adapter::{self, Mode, Takes};
    let mut f = fixture("settings-display-next");
    adapter::tests::install_memory(Takes::NextStart, Mode::new(1024, 768));
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "screen res");
    press(&mut f.shell, Key::Enter);
    press(&mut f.shell, Key::Down);
    press(&mut f.shell, Key::Enter);
    let page = f.shell.settings().unwrap().display.as_ref().unwrap();
    assert!(page.confirm.is_none(), "nothing to keep: the screen did not change");
    assert!(page.message.as_deref().unwrap().contains("800 \u{d7} 600"));
    assert_eq!(adapter::saved(), Some(Mode::new(800, 600)));
    assert_eq!(adapter::current((0, 0)), Mode::new(1024, 768));
}

#[test]
fn you_change_your_own_password_with_the_current_one() {
    let mut f = fixture("settings-account");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    add_account("Bob", "pw", AccountType::Standard);
    log_on_as(&mut f, 1, "pw");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "change your pass");
    press(&mut f.shell, Key::Enter);
    let window = f.shell.settings().expect("Settings is open");
    assert_eq!(window.section, settings::Section::Account);
    let page = window.account.as_ref().expect("the Your account page");
    assert!(page.name == "Bob" && !page.admin);
    // A wrong current password changes nothing.
    type_text(&mut f.shell, "wrong");
    press(&mut f.shell, Key::Tab);
    type_text(&mut f.shell, "new");
    press(&mut f.shell, Key::Tab);
    type_text(&mut f.shell, "new");
    press(&mut f.shell, Key::Enter);
    let page = f.shell.settings().unwrap().account.as_ref().unwrap();
    assert!(page.error.as_deref().unwrap().contains("not right"));
    assert!(crate::win32::security::store::load().verify("Bob", "pw").is_some());
    // The right one: changed, no administrator asked.
    press(&mut f.shell, Key::Tab);
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "pw");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.elevation_shown().is_none());
    assert!(f.shell.settings().unwrap().account.as_ref().unwrap().done.is_some());
    let accounts = crate::win32::security::store::load();
    assert!(accounts.verify("Bob", "new").is_some() && accounts.verify("Bob", "pw").is_none());
    // The section list has it first; Escape closes the window.
    assert_eq!(f.shell.settings().unwrap().sections[0], settings::Section::Account);
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.settings().is_none());
    end_accounts();
}

#[test]
fn restart_asks_first_and_says_what_an_update_waiting_does() {
    let mut f = fixture("restart");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "restart");
    assert_eq!(f.shell.grid_hot_label().as_deref(), Some("Restart..."));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.dialog_title(), Some("Restart"));
    press(&mut f.shell, Key::Char('n'));
    assert!(!f.shell.restart);
    // With a kernel staged, the menu offers to restart and install it.
    f.shell.updates.staged = Some("0.9.0".into());
    // (Under power in the Menu's band, #1797.)
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Power");
    assert!(f.shell.menu_item_rect("Restart and install OTW 0.9.0...").is_some());
    press(&mut f.shell, Key::Escape);
    press(&mut f.shell, Key::Escape);
    f.shell.execute(Command::Restart, Place::Desktop);
    assert!(f.shell.dialog.as_ref().unwrap().lines.join(" ").contains("OTW 0.9.0 is installed as it starts"));
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.restart);
}

#[test]
fn the_menu_search_finds_settings_taskbar() {
    // #597: "taskbar", "notification area", "tray icons" and "hidden
    // icons" find Settings → Taskbar, and Enter opens it there.
    let mut f = fixture("search-taskbar");
    for (typed, label) in [
        ("taskbar", "Taskbar settings"),
        ("notification area", "Notification area icons"),
        ("tray icons", "System tray icons"),
        ("hidden icons", "Show hidden icons"),
    ] {
        f.shell.close_settings();
        press(&mut f.shell, Key::Logo);
        type_text(&mut f.shell, typed);
        assert_eq!(f.shell.grid_hot_label().as_deref(), Some(label), "{typed}");
        press(&mut f.shell, Key::Enter);
        assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Taskbar), "{typed}");
    }
}

#[test]
fn the_menu_search_finds_the_keyboard_layouts() {
    // #505: "keyboard", "layout", "input language" and "language" find
    // Settings → Keyboard, and Enter opens it there.
    let mut f = fixture("search-keyboard");
    for (typed, label) in [
        ("keyboard", "Keyboard layouts"),
        ("keyboard set", "Keyboard settings"),
        ("input lang", "Input language"),
        ("language", "Language and region"),
        // The Menu search's matcher (#690): case for all of Unicode, and
        // accents a little lower.
        ("KEYBOARD", "Keyboard layouts"),
        ("INPUT LANG", "Input language"),
        ("l\u{E1}nguage", "Language and region"),
    ] {
        f.shell.close_settings();
        press(&mut f.shell, Key::Logo);
        type_text(&mut f.shell, typed);
        assert_eq!(f.shell.grid_hot_label().as_deref(), Some(label), "{typed}");
        press(&mut f.shell, Key::Enter);
        assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Keyboard), "{typed}");
    }
}

#[test]
fn settings_has_an_updates_page_reached_from_search() {
    let mut f = fixture("updates-page");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "updates");
    assert_eq!(f.shell.grid_hot_label().as_deref(), Some("Updates"));
    press(&mut f.shell, Key::Enter);
    let window = f.shell.settings().expect("Settings is open");
    assert_eq!(window.section, settings::Section::Updates);
    let page = window.updates.as_ref().expect("the page is made");
    assert_eq!(page.view.headline, "OTW has not looked for updates yet.");
    // No updater on this drive: Check now is off, and the page says why.
    assert!(!page.view.can_check);
    // It paints.
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
}

#[test]
fn changing_the_update_repositories_needs_an_administrator_and_works_from_the_keyboard() {
    // #1769: a repository can replace the kernel.
    use crate::update::repos;
    let mut f = fixture("update-repos");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    f.shell.execute(Command::Settings(Some(settings::Section::Updates)), Place::Desktop);
    let page = |f: &Fixture| f.shell.settings().unwrap().updates.as_ref().expect("the page").focus;
    // No updater here: Tab goes to App repositories... (#1810), the
    // releases' switch, then Add.
    press(&mut f.shell, Key::Tab);
    assert_eq!(page(&f), Some(update_repos::Focus::AppRepos));
    press(&mut f.shell, Key::Tab);
    assert_eq!(page(&f), Some(update_repos::Focus::Switch(0)));
    // Space switches it, once an administrator agrees: no, nothing changes.
    press(&mut f.shell, Key::Char(' '));
    assert!(f.shell.elevation_shown().is_some(), "User Account Control");
    assert!(f.shell.elevation_shown().unwrap().app_path.contains("Switches the update repository OTW releases off"));
    press(&mut f.shell, Key::Char('n'));
    assert!(f.shell.updates().repos.list[0].enabled);
    assert!(f.shell.updates().message.as_deref().unwrap().contains("administrator's approval"));
    assert!(!disk(&f, "ProgramData/OTW/update-repositories.txt").exists());
    // Yes: switched off, and kept.
    press(&mut f.shell, Key::Char(' '));
    press(&mut f.shell, Key::Char('y'));
    assert!(!f.shell.updates().repos.list[0].enabled);
    let kept = std::fs::read_to_string(disk(&f, "ProgramData/OTW/update-repositories.txt")).unwrap();
    assert!(kept.contains("builtin=off"), "{kept}");
    // Add a repository: Tab to the button, Enter, the fields in turn.
    press(&mut f.shell, Key::Tab);
    assert_eq!(page(&f), Some(update_repos::Focus::Add));
    press(&mut f.shell, Key::Enter);
    assert_eq!(page(&f), Some(update_repos::Focus::Field(update_repos::NAME)));
    type_text(&mut f.shell, "Dev PC");
    press(&mut f.shell, Key::Tab);
    type_text(&mut f.shell, "192.168.1.3:8765/releases");
    press(&mut f.shell, Key::Tab);
    let key = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    type_text(&mut f.shell, key);
    let form = f.shell.settings().unwrap().updates.as_ref().unwrap().form.as_ref().unwrap();
    assert_eq!(form.note(), Some((String::from("Key fingerprint: 0011 2233 4455 6677"), false)));
    // Enter in a field: Add; the administrator sees the fingerprint.
    press(&mut f.shell, Key::Enter);
    let asked = f.shell.elevation_shown().expect("asked").app_path.clone();
    assert_eq!(asked, "Adds the update repository Dev PC, key 0011 2233 4455 6677 (http://192.168.1.3:8765/releases)");
    press(&mut f.shell, Key::Char('y'));
    let list = &f.shell.updates().repos.list;
    assert_eq!((list.len(), list[1].name.as_str(), list[1].base.as_str()), (2, "Dev PC", "http://192.168.1.3:8765/releases"));
    assert_eq!(list[1].key, repos::parse_key(key).unwrap());
    assert!(f.shell.settings().unwrap().updates.as_ref().unwrap().form.is_none(), "the form closes");
    // Its Remove is in the order now; it paints.
    let order = f.shell.settings().unwrap().updates.as_ref().unwrap().order();
    assert!(order.contains(&update_repos::Focus::Remove(1)));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    end_accounts();
}

#[test]
fn an_update_shows_in_the_notification_area_and_its_toast_opens_the_page() {
    let mut f = fixture("updates-tray");
    assert!(f.shell.update_icon_rect().is_none());
    let tray_before = f.shell.tray_rect();
    f.shell.updates.staged = Some("0.9.0".into());
    let icon = f.shell.update_icon_rect().expect("the update icon shows");
    assert_eq!(f.shell.tray_rect().width(), tray_before.width() + TRAY_SLOT);
    // Its tip says what waits.
    f.shell.pointer_move(icon.left + 8, icon.top + 8);
    assert_eq!(f.shell.hover_target(), Some(usize::MAX - 1));
    click(&mut f.shell, center(icon));
    assert_eq!(f.shell.settings().unwrap().section, settings::Section::Updates);
    f.shell.close_settings();
    // A notice: a card once someone is on the desktop; a click opens the
    // page; it goes by itself after a while (into the list).
    let now = crate::shell::now();
    f.shell.post_notice(updates::Toast::new("Updates are ready", "OTW 0.9.0. Click to install.").notice());
    assert!(f.shell.tick_notice(now));
    let id = f.shell.notices().banners[0].notice.id;
    let card = f.shell.banner_rect(id).expect("a card");
    click(&mut f.shell, (card.left + 20, card.top + 20));
    assert!(f.shell.notices().banners.is_empty());
    assert_eq!(f.shell.settings().unwrap().section, settings::Section::Updates);
    assert_eq!(f.shell.notices().count(), 0, "used: out of the list");
    f.shell.post_notice(updates::Toast::new("a", "b").notice());
    f.shell.tick_notice(now);
    assert!(!f.shell.tick_notice(now + Duration::from_secs(updates::TOAST_SECONDS - 1)));
    assert!(f.shell.tick_notice(now + Duration::from_secs(updates::TOAST_SECONDS)));
    assert!(f.shell.notices().banners.is_empty());
    assert_eq!(f.shell.notices().count(), 1);
}

#[test]
fn the_settings_window_resizes_by_its_borders_with_the_resize_cursor() {
    let mut f = fixture("settings-resize");
    f.shell.open_settings(settings::Section::About);
    let rect = f.shell.settings().unwrap().rect;
    let (mid_x, mid_y) = center(rect);
    // Over the borders and corners: the resize cursors; inside: the arrow.
    assert_eq!(f.shell.cursor(rect.right - 1, mid_y, false), Some(Shape::SizeWe));
    assert_eq!(f.shell.cursor(rect.left, mid_y, false), Some(Shape::SizeWe));
    assert_eq!(f.shell.cursor(mid_x, rect.bottom - 1, false), Some(Shape::SizeNs));
    assert_eq!(f.shell.cursor(rect.right - 1, rect.bottom - 1, false), Some(Shape::SizeNwse));
    assert_eq!(f.shell.cursor(rect.left, rect.bottom - 1, false), Some(Shape::SizeNesw));
    assert_eq!(f.shell.cursor(mid_x, mid_y, false), Some(Shape::Arrow));
    // Settings is in front of programs' windows.
    assert_eq!(f.shell.cursor(mid_x, mid_y, true), Some(Shape::Arrow));
    // Dragging the right border: wider, the cursor staying ↔ wherever the
    // pointer goes meanwhile.
    let (x, y) = (rect.right - 1, mid_y);
    assert_eq!(f.shell.pointer_down(x, y, Button::Left, false, &[]), PointerOutcome::Handled);
    assert!(f.shell.pointer_move(x + 60, y + 30));
    assert_eq!(f.shell.cursor(x + 60, y + 30, false), Some(Shape::SizeWe));
    let after = f.shell.settings().unwrap().rect;
    assert_eq!((after.left, after.top, after.width(), after.height()), (rect.left, rect.top, rect.width() + 60, rect.height()));
    // The pages follow the window.
    assert_eq!(f.shell.settings().unwrap().content_rect().right, after.right - 3);
    f.shell.pointer_up(x + 60, y + 30, Button::Left, false);
    assert_eq!(f.shell.cursor(mid_x, mid_y, false), Some(Shape::Arrow));
    // No smaller than its minimum, by the top-left corner.
    let (x, y) = (after.left + 1, after.top + 1);
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    assert_eq!(f.shell.cursor(x, y, false), Some(Shape::SizeNwse));
    f.shell.pointer_move(x + 2000, y + 2000);
    f.shell.pointer_up(x + 2000, y + 2000, Button::Left, false);
    let small = f.shell.settings().unwrap().rect;
    assert_eq!((small.width(), small.height()), settings::MIN_SIZE);
    assert_eq!((small.right, small.bottom), (after.right, after.bottom));
}

#[test]
fn the_folder_window_resizes_by_its_borders_unless_maximized() {
    let mut f = fixture("explorer-resize");
    let at = center(f.shell.icon_hit(0));
    double_click(&mut f.shell, at);
    let rect = f.shell.explorer.as_ref().unwrap().rect;
    let (mid_x, mid_y) = center(rect);
    assert_eq!(f.shell.cursor(rect.right - 2, rect.top + 1, false), Some(Shape::SizeNesw));
    assert_eq!(f.shell.cursor(mid_x, rect.top, false), Some(Shape::SizeNs));
    assert_eq!(f.shell.cursor(mid_x, mid_y, false), Some(Shape::Arrow));
    // By the bottom-right corner.
    let (x, y) = (rect.right - 1, rect.bottom - 1);
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    f.shell.pointer_move(x + 40, y + 20);
    assert_eq!(f.shell.cursor(x + 40, y + 20, false), Some(Shape::SizeNwse));
    f.shell.pointer_up(x + 40, y + 20, Button::Left, false);
    let after = f.shell.explorer.as_ref().unwrap().rect;
    assert_eq!(after, Rect::new(rect.left, rect.top, rect.right + 40, rect.bottom + 20));
    // Maximized, it has no borders to resize by.
    f.shell.execute(Command::Maximize, Place::Explorer);
    let max = f.shell.explorer.as_ref().unwrap().rect;
    assert_eq!(f.shell.cursor(max.right - 1, max.top + 200, false), Some(Shape::Arrow));
    f.shell.pointer_down(max.right - 1, max.top + 200, Button::Left, false, &[]);
    f.shell.pointer_move(max.right - 100, max.top + 200);
    f.shell.pointer_up(max.right - 100, max.top + 200, Button::Left, false);
    assert_eq!(f.shell.explorer.as_ref().unwrap().rect, max);
}

#[test]
fn over_a_program_the_shell_leaves_the_pointer_to_the_program() {
    let f = fixture("program-cursor");
    assert_eq!(f.shell.cursor(500, 300, true), None);
    assert_eq!(f.shell.cursor(500, 300, false), Some(Shape::Arrow));
    // The taskbar is the shell's.
    assert_eq!(f.shell.cursor(500, 699, true), Some(Shape::Arrow));
}

/// A picture on the test's drive C: (a JPEG of 61x45), at `folder`.
fn put_picture(f: &Fixture, folder: &str, name: &str) -> VolPath {
    let bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries/test-images/base444.jpg")).unwrap();
    let dir = f.root.join("C").join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), bytes).unwrap();
    let mut path: VolPath = folder.split('/').map(str::to_string).collect();
    path.push(name.to_string());
    path
}

fn background(f: &Fixture) -> Surface {
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Background, &[]);
    surface
}

#[test]
fn personalisation_changes_the_background_at_once_and_keeps_it() {
    let mut f = fixture("personalise");
    f.shell.open_settings(settings::Section::Personalise);
    let page = f.shell.settings().unwrap().personalise.as_ref().expect("the page");
    assert!(page.preview.is_some(), "a preview of the desktop");
    let dusk = crate::win32::wallpaper::PRESETS.iter().position(|p| p.name == "Dusk").unwrap();
    let tile = page.preset_rect(dusk).unwrap();
    click(&mut f.shell, center(tile));
    assert_eq!(f.shell.wallpaper().preset, Some("Dusk"));
    // Shown at once: the desktop's top row is Dusk's.
    assert_eq!(background(&f).get(1000, 0), Some(crate::win32::wallpaper::PRESETS[dusk].top));
    // Kept as the user's, where Windows keeps it.
    let desktop = "HKEY_USERS\\.DEFAULT\\Control Panel\\Desktop";
    assert_eq!(crate::win32::registry::query(desktop, "OtwBackground").unwrap().1, b"Dusk");
    // A plain colour from the swatches.
    let swatch = f.shell.settings().unwrap().personalise.as_ref().unwrap().colour_rect(2).unwrap();
    click(&mut f.shell, center(swatch));
    assert_eq!((f.shell.wallpaper().preset, f.shell.wallpaper().colour), (None, crate::win32::wallpaper::COLOURS[2]));
    assert_eq!(background(&f).get(500, 300), Some(crate::win32::wallpaper::COLOURS[2]));
    // The next start shows it again.
    let again = Shell::new(f.shell.volume().cloned(), Vec::new());
    assert_eq!(again.wallpaper(), f.shell.wallpaper());
}

/// #552: the quick settings' Dark mode tile switches the whole shell to
/// the light look and back, keeps the choice where Windows keeps it and
/// tells programs.
#[test]
fn the_dark_mode_tile_switches_the_look_keeps_it_and_tells_programs() {
    use crate::win32::theme::{self, Mode, LIGHT};
    let mut f = fixture("dark-tile");
    assert_eq!(theme::mode(), Mode::Dark);
    let told = theme::test_broadcasts();
    let speaker = f.shell.tray_icon_rect_of(tray::TrayIcon::Speaker).expect("the speaker");
    click(&mut f.shell, center(speaker));
    let tile = quick_item(&f.shell, quick::Id::Tile(quick::Tile::DarkMode));
    let state = |shell: &Shell| shell.quick.as_ref().unwrap().items().into_iter().find(|i| i.id == quick::Id::Tile(quick::Tile::DarkMode)).unwrap().state;
    assert_eq!(state(&f.shell), "On");
    click(&mut f.shell, center(tile));
    assert_eq!(theme::mode(), Mode::Light);
    assert_eq!(state(&f.shell), "Off", "the panel shows it at once");
    let key = format!("HKEY_USERS\\.DEFAULT\\{}", theme::PERSONALIZE);
    for value in ["AppsUseLightTheme", "SystemUsesLightTheme"] {
        assert_eq!(crate::win32::registry::query(&key, value), Some((4, 1u32.to_le_bytes().to_vec())), "{value}");
    }
    assert_eq!(theme::test_broadcasts(), told + 1, "programs told");
    // Drawn light: the taskbar and the panel's face.
    let mut screen = Surface::new(1024, 700, 32);
    f.shell.paint(&mut screen, Layer::Top, &[]);
    assert_eq!(screen.get(600, 690), Some(LIGHT.taskbar));
    let panel = f.shell.quick.as_ref().unwrap().rect;
    assert_eq!(screen.get(panel.left + 6, panel.bottom - 6), Some(LIGHT.surface));
    // The next start is light too; the tile back, dark.
    let again = Shell::new(f.shell.volume().cloned(), Vec::new());
    drop(again);
    assert_eq!(theme::mode(), Mode::Light);
    click(&mut f.shell, center(tile));
    assert_eq!(theme::mode(), Mode::Dark);
    assert_eq!(crate::win32::registry::query(&key, "AppsUseLightTheme"), Some((4, 0u32.to_le_bytes().to_vec())));
    assert_eq!(theme::test_broadcasts(), told + 2);
}

/// #552: Personalisation chooses the look too; a program that writes the
/// values (as on Windows) switches it, and everyone is told.
#[test]
fn personalisation_chooses_the_look_and_a_program_writing_it_switches_it() {
    use crate::win32::theme::{self, Mode};
    let mut f = fixture("personalise-look");
    f.shell.open_settings(settings::Section::Personalise);
    let light = f.shell.settings().unwrap().personalise.as_ref().unwrap().look_rect(Mode::Light);
    click(&mut f.shell, center(light));
    assert_eq!(theme::mode(), Mode::Light);
    let told = theme::test_broadcasts();
    click(&mut f.shell, center(light));
    assert_eq!(theme::test_broadcasts(), told, "the look in use again: nothing");
    // A program writes dark.
    let key = format!("HKEY_USERS\\.DEFAULT\\{}", theme::PERSONALIZE);
    crate::win32::registry::set(&key, "SystemUsesLightTheme", 4, &0u32.to_le_bytes());
    crate::win32::registry::set(&key, "AppsUseLightTheme", 4, &0u32.to_le_bytes());
    let later = crate::shell::now() + Duration::from_secs(5);
    assert!(f.shell.poll_look(later), "followed");
    assert_eq!(theme::mode(), Mode::Dark);
    assert_eq!(theme::test_broadcasts(), told + 1);
    assert!(!f.shell.poll_look(later + Duration::from_secs(5)), "nothing more");
}

/// #555: tiles edited in the panel are kept in the user's profile
/// (`Tiles`) and shown so the next time it opens.
#[test]
fn edited_tiles_are_kept_and_shown_next_time() {
    let mut f = fixture("quick-edit");
    let speaker = f.shell.tray_icon_rect_of(tray::TrayIcon::Speaker).expect("the speaker");
    click(&mut f.shell, center(speaker));
    let edit = center(quick_item(&f.shell, quick::Id::Edit));
    click(&mut f.shell, edit);
    let first = f.shell.quick.as_ref().unwrap().shown_tiles()[0];
    let unpin = center(quick_item(&f.shell, quick::Id::Unpin(first)));
    click(&mut f.shell, unpin);
    // The second tile dragged onto the first's place.
    let tiles = f.shell.quick.as_ref().unwrap().shown_tiles();
    let (from, to) = (center(quick_item(&f.shell, quick::Id::Tile(tiles[1]))), center(quick_item(&f.shell, quick::Id::Tile(tiles[0]))));
    f.shell.pointer_move(from.0, from.1);
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    f.shell.pointer_move(to.0, to.1);
    f.shell.pointer_up(to.0, to.1, Button::Left, false);
    assert_eq!(f.shell.quick.as_ref().unwrap().shown_tiles()[0], tiles[1], "dragged");
    let done = center(quick_item(&f.shell, quick::Id::Done));
    click(&mut f.shell, done);
    let key = "HKEY_USERS\\.DEFAULT\\Software\\OTW\\QuickSettings";
    let saved = String::from_utf8_lossy(&crate::win32::registry::query(key, "Tiles").expect("kept").1).trim_end_matches('\0').to_string();
    assert!(!saved.split(',').any(|k| k == first.key()), "{saved}");
    // Closed and opened again: without it.
    press(&mut f.shell, Key::Escape);
    click(&mut f.shell, center(speaker));
    assert!(!f.shell.quick.as_ref().unwrap().shown_tiles().contains(&first));
    assert_eq!(f.shell.quick.as_ref().unwrap().shown_tiles()[0], tiles[1]);
}

/// #551: the Night light tile warms the screen over a moment and is kept;
/// the frame the shell composes (what screenshots and captures take) is
/// not tinted.
#[test]
fn the_night_light_tile_warms_the_screen_but_not_the_frame() {
    use crate::shell::night;
    let mut f = fixture("night-tile");
    let start = crate::shell::now();
    assert_eq!(f.shell.night_strength(start), 0);
    let speaker = f.shell.tray_icon_rect_of(tray::TrayIcon::Speaker).expect("the speaker");
    click(&mut f.shell, center(speaker));
    let tile = center(quick_item(&f.shell, quick::Id::Tile(quick::Tile::NightLight)));
    click(&mut f.shell, tile);
    assert!(f.shell.night_settings().on);
    let state = f.shell.quick.as_ref().unwrap().items().into_iter().find(|i| i.id == quick::Id::Tile(quick::Tile::NightLight)).unwrap().state;
    assert_eq!(state, "On");
    let later = crate::shell::now() + night::RAMP;
    assert_eq!(f.shell.night_strength(later), night::DEFAULT_STRENGTH);
    let key = "HKEY_USERS\\.DEFAULT\\Software\\OTW\\QuickSettings";
    assert_eq!(crate::win32::registry::query(key, "NightLight"), Some((4, 1u32.to_le_bytes().to_vec())));
    // The frame the shell composes is the same with night light on and
    // off: nothing in it is tinted.
    let mut warm = Surface::new(1024, 700, 32);
    f.shell.paint(&mut warm, Layer::Top, &[]);
    f.shell.night.change(night::Settings::default(), crate::shell::now(), true);
    let mut plain = Surface::new(1024, 700, 32);
    f.shell.paint(&mut plain, Layer::Top, &[]);
    assert!(warm.pixels == plain.pixels, "the frame is not tinted: {}", frame_difference(&f.shell, &warm, &plain));
    // The next start shows it at once.
    let again = Shell::new(f.shell.volume().cloned(), Vec::new());
    assert_eq!(again.night_strength(start), night::DEFAULT_STRENGTH);
    // Off again (the panel still open).
    let tile = center(quick_item(&f.shell, quick::Id::Tile(quick::Tile::NightLight)));
    click(&mut f.shell, tile);
    assert!(!f.shell.night_settings().on);
    assert_eq!(f.shell.night_strength(crate::shell::now() + night::RAMP), 0);
}

/// #553: the Accessibility page's switches act at once: each is kept
/// where Windows keeps it and told to programs (WM_SETTINGCHANGE with its
/// SET action); high contrast is what the shell draws in, reduce motion
/// makes night light change without its ramp, and "longer" notices are
/// what Settings' Notifications page and SPI_GETMESSAGEDURATION say.
#[test]
fn the_accessibility_switches_act_at_once_are_kept_and_told() {
    use crate::shell::access_page::Switch;
    use crate::shell::night;
    use crate::win32::access::{self, SPI_SETCLIENTAREAANIMATION, SPI_SETHIGHCONTRAST, SPI_SETMESSAGEDURATION};
    let mut f = fixture("access-page");
    access::test_told();
    let speaker = f.shell.tray_icon_rect_of(tray::TrayIcon::Speaker).expect("the speaker");
    click(&mut f.shell, center(speaker));
    let at = center(quick_item(&f.shell, quick::Id::Tile(quick::Tile::Accessibility)));
    click(&mut f.shell, at);
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Accessibility);
    // High contrast: the shell draws in it, programs are told.
    let at = center(quick_item(&f.shell, quick::Id::Switch(Switch::HighContrast)));
    click(&mut f.shell, at);
    assert!(access::high_contrast());
    assert_eq!(access::test_told(), [SPI_SETHIGHCONTRAST]);
    let hkcu = Token::legacy().hkcu().join("\\");
    let flags = crate::win32::registry::query(&format!("{hkcu}\\{}", access::HIGH_CONTRAST_KEY), "Flags").map(|(_, d)| d);
    assert_eq!(flags, Some(b"127".to_vec()));
    let mut screen = Surface::new(1024, 700, 32);
    f.shell.paint(&mut screen, Layer::Top, &[]);
    assert_eq!(screen.get(600, 690), Some(crate::win32::theme::HIGH_CONTRAST.taskbar));
    let panel = f.shell.quick.as_ref().unwrap().rect;
    assert_eq!(screen.get(panel.left + 6, panel.bottom - 6), Some(crate::win32::theme::HIGH_CONTRAST.surface));
    let state = |shell: &Shell, id| shell.quick.as_ref().unwrap().items().into_iter().find(|i| i.id == id).unwrap().state;
    assert_eq!(state(&f.shell, quick::Id::Switch(Switch::HighContrast)), "On", "the page shows it at once");
    // Reduce motion: night light is at once.
    let at = center(quick_item(&f.shell, quick::Id::Switch(Switch::ReduceMotion)));
    click(&mut f.shell, at);
    assert!(!access::animation());
    assert_eq!(access::test_told(), [SPI_SETCLIENTAREAANIMATION]);
    f.shell.set_night(night::Settings { on: true, ..night::Settings::default() });
    assert_eq!(f.shell.night_strength(crate::shell::now()), night::DEFAULT_STRENGTH, "no ramp");
    // Longer notices: 30 s, as the Notifications page reads them.
    let at = center(quick_item(&f.shell, quick::Id::Switch(Switch::LongerNotices)));
    click(&mut f.shell, at);
    assert_eq!(access::current().message_seconds, 30);
    assert_eq!(f.shell.notice_prefs().seconds, 30);
    assert_eq!(access::test_told(), [SPI_SETMESSAGEDURATION]);
    // The Notifications page's choice is what programs read too.
    f.shell.set_notice_prefs(&notice::Prefs { seconds: 7, ..f.shell.notice_prefs() });
    assert_eq!(access::current().message_seconds, 7);
    assert_eq!(access::test_told(), [SPI_SETMESSAGEDURATION]);
    // Back to the tile: what is on, in words. Kept for the next start.
    let kept = access::current();
    access::set(access::Settings::default());
    let again = Shell::new(f.shell.volume().cloned(), Vec::new());
    drop(again);
    assert_eq!(access::current(), kept, "loaded at the start");
    // Sticky keys go off when a modifier is held with a key.
    access::set(kept.with_sticky_keys(true));
    f.shell.sticky_keys_off();
    assert!(!access::sticky_keys());
}

/// #551: the Display page sets night light's strength and schedule.
#[test]
fn the_display_page_sets_night_lights_strength_and_schedule() {
    use crate::shell::night::{Schedule, Settings};
    let mut f = fixture("night-page");
    f.shell.open_settings(settings::Section::Display);
    let page = |f: &Fixture| f.shell.settings().unwrap().display.as_ref().unwrap().night;
    assert_eq!(page(&f), Settings::default());
    let rect = f.shell.settings().unwrap().display.as_ref().unwrap().strength_rect(1);
    click(&mut f.shell, center(rect));
    assert_eq!(f.shell.night_settings().strength, 60);
    assert_eq!(page(&f).strength, 60, "the page shows it");
    let rect = f.shell.settings().unwrap().display.as_ref().unwrap().schedule_rect(2);
    click(&mut f.shell, center(rect));
    assert_eq!(f.shell.night_settings().schedule, Schedule::Hours { on: 21 * 60, off: 7 * 60 });
    let rect = f.shell.settings().unwrap().display.as_ref().unwrap().hour_rect(1, 1);
    click(&mut f.shell, center(rect));
    assert_eq!(f.shell.night_settings().schedule, Schedule::Hours { on: 21 * 60, off: 7 * 60 + 30 });
    // Kept.
    let key = "HKEY_USERS\\.DEFAULT\\Software\\OTW\\QuickSettings";
    assert_eq!(Settings::load(key), f.shell.night_settings());
    // N by the keyboard turns it on.
    press(&mut f.shell, Key::Char('n'));
    assert!(f.shell.night_settings().on);
}

#[test]
fn browse_chooses_a_picture_from_the_users_folders() {
    let mut f = fixture("personalise-browse");
    let picture = put_picture(&f, "My Documents", "lake.jpg");
    f.shell.open_settings(settings::Section::Personalise);
    let browse = f.shell.settings().unwrap().personalise.as_ref().unwrap().browse_rect();
    click(&mut f.shell, center(browse));
    let page = f.shell.settings().unwrap().personalise.as_ref().unwrap();
    let chooser = page.chooser.as_ref().expect("the chooser");
    // Only folders and pictures.
    let index = chooser.entries.iter().position(|e| e.name == "lake.jpg").expect("the picture is listed");
    assert!(chooser.entries.iter().all(|e| e.is_dir || crate::win32::wallpaper::is_picture(&e.name)));
    let row = page.entry_rect(index).unwrap();
    click(&mut f.shell, center(row));
    let page = f.shell.settings().unwrap().personalise.as_ref().unwrap();
    assert!(page.chooser.is_none());
    assert_eq!(f.shell.wallpaper().image, f.shell.volume().unwrap().guest_path(&picture));
    // Filled: the picture's colours, not the gradient.
    assert_ne!(background(&f).get(512, 350), Some(theme::desktop_shade(350, 700)));
    // Fit: the colour round it.
    let fit = page.fit_rect(crate::win32::wallpaper::Fit::Fit);
    click(&mut f.shell, center(fit));
    assert_eq!(f.shell.wallpaper().fit, crate::win32::wallpaper::Fit::Fit);
    let colour = f.shell.wallpaper().colour;
    let view = background(&f);
    // 61x45 on 1024x700 is as tall as it fits: the colour at the sides.
    assert_eq!(view.get(5, 350), Some(colour));
    assert_ne!(view.get(512, 350), Some(colour));
    // Remove: back to the gradient.
    let remove = f.shell.settings().unwrap().personalise.as_ref().unwrap().remove_rect();
    click(&mut f.shell, center(remove));
    assert!(f.shell.wallpaper().image.is_empty());
}

#[test]
fn a_picture_in_a_folder_window_becomes_the_background() {
    let mut f = fixture("set-background");
    let picture = put_picture(&f, "My Documents", "lake.jpg");
    f.shell.explore(vec!["My Documents".to_string()]);
    let e = f.shell.explorer.as_ref().unwrap();
    let index = e.entries.iter().position(|entry| entry.name == "lake.jpg").unwrap();
    let rows = f.shell.rows_rect(e);
    let at = (rows.left + 40, rows.top + index as i32 * ROW_HEIGHT + 5);
    click(&mut f.shell, at);
    right_click(&mut f.shell, at);
    let item = f.shell.menu_item_rect("Set as desktop background").expect("the menu offers it");
    click(&mut f.shell, center(item));
    assert_eq!(f.shell.wallpaper().image, f.shell.volume().unwrap().guest_path(&picture));
    // Not for other files.
    let other = e_index(&f, "Readme.txt");
    if let Some(other) = other {
        let at = (rows.left + 40, rows.top + other as i32 * ROW_HEIGHT + 5);
        click(&mut f.shell, at);
        right_click(&mut f.shell, at);
        assert!(f.shell.menu_item_rect("Set as desktop background").is_none());
    }
}

fn e_index(f: &Fixture, name: &str) -> Option<usize> {
    f.shell.explorer.as_ref()?.entries.iter().position(|e| e.name == name)
}

#[test]
fn the_desktops_menu_opens_personalisation() {
    let mut f = fixture("personalise-menu");
    right_click(&mut f.shell, (600, 400));
    let item = f.shell.menu_item_rect("Personalise").expect("the desktop's menu has it");
    click(&mut f.shell, center(item));
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Personalise));
}

#[test]
fn a_programs_new_background_shows_and_is_kept_when_asked() {
    use crate::win32::wallpaper::{self, Wallpaper};
    let mut f = fixture("personalise-program");
    put_picture(&f, "My Documents", "lake.jpg");
    let asked = Wallpaper { image: "C:\\My Documents\\lake.jpg".into(), ..f.shell.wallpaper().clone() };
    wallpaper::request(asked.clone(), true);
    assert!(f.shell.poll_prompts());
    assert_eq!(f.shell.wallpaper(), &asked);
    assert!(!f.shell.poll_prompts(), "once");
    assert_ne!(background(&f).get(512, 350), Some(theme::desktop_shade(350, 700)));
    let desktop = "HKEY_USERS\\.DEFAULT\\Control Panel\\Desktop";
    assert_eq!(crate::win32::registry::query(desktop, "Wallpaper").unwrap().1, b"C:\\My Documents\\lake.jpg");
    // Not kept: shown only.
    wallpaper::request(Wallpaper::default(), false);
    assert!(f.shell.poll_prompts());
    assert_eq!(f.shell.wallpaper(), &Wallpaper::default());
    assert_eq!(crate::win32::registry::query(desktop, "Wallpaper").unwrap().1, b"C:\\My Documents\\lake.jpg");
}

#[test]
fn the_chooser_goes_up_to_the_drive_and_no_further() {
    let mut f = fixture("personalise-up");
    f.shell.open_settings(settings::Section::Personalise);
    let browse = f.shell.settings().unwrap().personalise.as_ref().unwrap().browse_rect();
    click(&mut f.shell, center(browse));
    let page = f.shell.settings().unwrap().personalise.as_ref().unwrap();
    assert_eq!(page.chooser.as_ref().unwrap().folder, vec!["My Documents".to_string()], "the user's pictures (Windows 95's My Documents)");
    let up = page.up_rect();
    click(&mut f.shell, center(up));
    let chooser = f.shell.settings().unwrap().personalise.as_ref().unwrap().chooser.clone().unwrap();
    assert!(chooser.folder.is_empty(), "drive C:");
    assert_eq!(chooser.title, "C:\\");
    // One drive: nothing above it.
    assert!(!chooser.can_go_up);
    // Escape closes the chooser.
    f.shell.key(Key::Escape, Mods::default());
    assert!(f.shell.settings().unwrap().personalise.as_ref().unwrap().chooser.is_none());
}

#[test]
fn a_picture_that_cannot_be_read_says_so_and_the_colour_shows() {
    let mut f = fixture("personalise-broken");
    let dir = f.root.join("C").join("My Documents");
    std::fs::write(dir.join("broken.jpg"), b"\xFF\xD8\xFF\xE0 not really").unwrap();
    f.shell.set_wallpaper_picture(&vec!["My Documents".to_string(), "broken.jpg".to_string()]);
    assert_eq!(f.shell.dialog_title(), Some("Desktop background"));
    let colour = f.shell.wallpaper().colour;
    assert_eq!(background(&f).get(512, 350), Some(colour));
}

/// #23: the Display page's scale is the user's `LogPixels`; the shell
/// takes it at once, programs (the system DPI) at the next log-on, and the
/// recommended one leaves the choice to the screen again.
#[test]
fn the_scale_chosen_is_the_users_and_programs_take_it_at_log_on() {
    use crate::shell::panel::Scale;
    use crate::win32::adapter::{self, Mode, Takes};
    use crate::win32::{dpi, registry};
    let mut f = fixture("settings-display-scale");
    adapter::tests::install_memory(Takes::Now, Mode::new(1920, 1080));
    dpi::set_recommended(125);
    f.shell.open_settings(settings::Section::Display);
    let page = f.shell.settings().unwrap().display.as_ref().unwrap();
    assert_eq!((page.scales.clone(), page.scale, page.recommended), (vec![100, 125, 150, 175], 125, 125));
    assert_eq!(f.shell.panel_scale(), Scale(125), "the recommended one");
    // (Settings is drawn at the shell's scale: the page's parts on the screen, #1802.)
    let button = center(f.shell.settings().unwrap().on_screen(page.scale_rect(2)));
    click(&mut f.shell, button);
    let key = format!("{}\\Control Panel\\Desktop", f.shell.user_key());
    assert_eq!(registry::query(&key, "LogPixels").map(|(_, data)| data), Some(144u32.to_le_bytes().to_vec()));
    assert_eq!(f.shell.panel_scale(), Scale(150), "the shell at once");
    assert_eq!(f.shell.settings().unwrap().display.as_ref().unwrap().scale, 150);
    assert_eq!(dpi::system_dpi(), 96, "programs: at the next log-on");
    f.shell.load_scale();
    assert_eq!(dpi::system_dpi(), 144);
    let w = f.shell.settings().unwrap();
    let button = center(w.on_screen(w.display.as_ref().unwrap().scale_rect(1)));
    click(&mut f.shell, button);
    assert_eq!(registry::query(&key, "LogPixels"), None, "the recommended one follows the screen");
    assert_eq!(f.shell.panel_scale(), Scale(125));
    assert_eq!(dpi::shell_dpi(), 120, "the taskbar's, at once");
    dpi::set_recommended(100);
    dpi::set_system_dpi(96);
    dpi::set_shell_dpi(96);
}

/// #23: the taskbar at the shell's scale: taller (programs' work area
/// above it), its Menu button, task buttons and clock larger, everything
/// still inside it.
#[test]
fn the_taskbar_grows_with_the_scale() {
    use crate::win32::{dpi, user};
    let f = fixture("taskbar-scale");
    let (w, h) = f.shell.screen;
    let clock = f.shell.clock_rect();
    assert_eq!(taskbar_height(), TASKBAR_HEIGHT, "100 % by default");
    dpi::set_shell_dpi(144);
    assert_eq!(taskbar_height(), 72);
    // (#1797, #1816: square buttons, 40 at 100 %, centred: the Menu
    // button, then the pinned Explorer and Settings, 4 apart at 100 %.)
    let start = f.shell.start_rect();
    assert_eq!(start, Rect::sized((w - 3 * 60 - 2 * 6) / 2, h - 72 + 6, 60, 60));
    let tasks: Vec<Rect> = f.shell.dock_buttons().into_iter().map(|(_, r)| r).collect();
    assert_eq!(tasks.len(), 2);
    assert_eq!((tasks[0].top, tasks[0].height(), tasks[0].width()), (start.top, start.height(), 60));
    assert_eq!(tasks[0].left, start.right + 6);
    assert!(tasks[1].right <= f.shell.tray_rect().left);
    let tray = f.shell.tray_rect();
    assert_eq!((tray.top, tray.bottom), (h - 72 + 5, h - 5));
    assert!(f.shell.clock_rect().width() > clock.width(), "the clock's text is larger");
    assert!(f.shell.clock_rect().right <= w);
    let mut gui = crate::win32::GuiState::default();
    gui.screen = (w, h);
    assert_eq!(user::work_area(&gui).bottom, h - 72, "programs' work area");
    dpi::set_shell_dpi(96);
}

/// #1810: Settings -> Updates has "App repositories..." beside its
/// repositories: a click on it (or Enter once Tab has reached it) starts
/// the App Center, where the repositories of programs are kept, on its
/// Repositories page (`--page repositories`, #1844). It is not there: the
/// shell says so.
#[test]
fn app_repositories_in_settings_starts_the_app_center() {
    let mut f = fixture("app-repos-link");
    f.shell.open_settings(settings::Section::Updates);
    let link = { let w = f.shell.settings().unwrap(); w.on_screen(w.updates.as_ref().expect("made").app_repos_rect()) };
    click(&mut f.shell, center(link));
    assert!(f.shell.take_launch().is_none(), "not installed: nothing starts");
    assert!(f.shell.dialog.is_some(), "the shell says it cannot find it");
    f.shell.dialog = None;
    std::fs::create_dir_all(disk(&f, "Program Files/App Center")).unwrap();
    std::fs::write(disk(&f, "Program Files/App Center/app-center-gui.exe"), b"MZ").unwrap();
    f.shell.open_settings(settings::Section::Updates);
    click(&mut f.shell, center(link));
    let started = f.shell.take_launch().expect("the App Center starts");
    assert!(started.path.eq_ignore_ascii_case("\\Program Files\\App Center\\app-center-gui.exe"), "{}", started.path);
    assert_eq!(started.arguments, "--page repositories");
    assert_eq!(started.arguments, crate::shell::updates::APP_CENTER_REPOSITORIES);
    // By the keyboard: Tab to it, Enter.
    f.shell.open_settings(settings::Section::Updates);
    f.shell.settings.as_mut().unwrap().updates.as_mut().unwrap().focus = None;
    let order = f.shell.settings().unwrap().updates.as_ref().unwrap().order();
    let at = order.iter().position(|&o| o == crate::shell::update_repos::Focus::AppRepos).expect("in Tab's order");
    for _ in 0..=at {
        press(&mut f.shell, Key::Tab);
    }
    assert_eq!(f.shell.settings().unwrap().updates.as_ref().unwrap().focus, Some(crate::shell::update_repos::Focus::AppRepos));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_launch().expect("Enter starts it").arguments, "--page repositories");
}
