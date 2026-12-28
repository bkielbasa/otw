//! System prompts, the firewall and user accounts windows, log on, and User
//! Account Control.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A firewall store the test can look into.
#[derive(Clone, Default)]
struct SharedStore(std::rc::Rc<RefCell<crate::win32::firewall::MemoryStore>>);

impl PolicyStore for SharedStore {
    fn load(&self) -> crate::win32::firewall::Policy {
        self.0.borrow().load()
    }
    fn save(&mut self, policy: &crate::win32::firewall::Policy) {
        self.0.borrow_mut().save(policy)
    }
    fn generation(&self) -> u64 {
        self.0.borrow().generation()
    }
}

#[test]
fn system_prompts_show_on_top_one_at_a_time_and_record_the_answer() {
    let mut f = fixture("prompts");
    // A message already open stays until it is closed.
    f.shell.show_message("Note", "Something happened.");
    let first = prompt::post("OTW Firewall", "OTW Firewall has blocked some features of server.exe.", "server.exe", "C:\\SERVER.EXE", ["Allow access", "Keep blocking"]);
    let second = prompt::post("Elevation", "Allow this app to make changes to your device?", "setup.exe", "C:\\SETUP.EXE", ["Yes", "No"]);
    assert!(!f.shell.poll_prompts());
    assert_eq!(f.shell.dialog_title(), Some("Note"));
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.poll_prompts());
    let shown = f.shell.prompt_shown().unwrap();
    assert_eq!((shown.id, shown.title.as_str()), (first, "OTW Firewall"));
    // It paints over everything with the program named.
    let lines = &f.shell.dialog.as_ref().unwrap().lines;
    assert!(lines.iter().any(|l| l == "Name: server.exe"));
    assert!(lines.iter().any(|l| l == "Path: C:\\SERVER.EXE"));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    let rect = f.shell.dialog.as_ref().unwrap().rect;
    assert_eq!(surface.get(rect.left + 4, rect.top + 40), Some(theme::accent()));
    // Its answers have their own labels; the first is chosen by mouse.
    let allow = f.shell.dialog_button_rect("Allow access").unwrap();
    assert!(f.shell.dialog_button_rect("Keep blocking").unwrap().left > allow.left);
    click(&mut f.shell, center(allow));
    assert_eq!(prompt::take_answer(first), Some(0));
    // The next one follows at once; Escape (or closing it) is the second answer.
    assert_eq!(f.shell.prompt_shown().map(|r| r.id), Some(second));
    assert!(f.shell.dialog_button_rect("Yes").is_some());
    press(&mut f.shell, Key::Escape);
    assert_eq!(prompt::take_answer(second), Some(1));
    assert!(f.shell.dialog.is_none());
}

#[test]
fn the_firewall_window_opens_from_the_start_menu_and_saves_each_change() {
    let mut f = fixture("firewall");
    let store = SharedStore::default();
    f.shell.set_firewall_store(Box::new(store.clone()));
    f.shell.open_menu(MenuOwner::Start, None, false);
    click_item(&mut f.shell, "Settings");
    assert!(!f.shell.menu_open());
    // Settings lists the Firewall among its sections.
    let row = f.shell.settings().expect("Settings is open").nav_row(settings::Section::Firewall).unwrap();
    click(&mut f.shell, center(row));
    let panel = f.shell.firewall_panel().expect("the Firewall page is open");
    let switch = panel.switch_rect(firewall::Setting::Enabled);
    let allow = panel.allow_app_rect();
    // Turning it off is saved at once.
    click(&mut f.shell, center(switch));
    assert!(!store.load().settings.enabled);
    assert_eq!(store.0.borrow().saves, 1);
    click(&mut f.shell, center(switch));
    assert!(store.load().settings.enabled);
    // Allow an app: its path typed, Enter adds the rule (Notepad exists).
    click(&mut f.shell, center(allow));
    type_text(&mut f.shell, "WINDOWS\\NOTEPAD.EXE");
    press(&mut f.shell, Key::Enter);
    let rules = store.load().rules;
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].program.as_deref(), Some("C:\\WINDOWS\\NOTEPAD.EXE"));
    assert_eq!(rules[0].action, crate::win32::firewall::Action::Allow);
    // Keys go to the window while it is in use; Escape closes it.
    press(&mut f.shell, Key::Char(' '));
    assert!(!store.load().rules[0].enabled, "Space switches the selected rule");
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Foreground, &[]);
    let rect = f.shell.firewall_panel().unwrap().rect;
    assert_eq!(surface.get(rect.left + 10, rect.bottom - 6), Some(theme::surface()));
    let window = f.shell.settings().unwrap().rect;
    assert_eq!(surface.get(window.left + 10, window.top + 5), Some(theme::caption(true)));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.firewall_panel().is_none());
}

#[test]
fn the_firewall_window_follows_changes_made_elsewhere() {
    let mut f = fixture("firewall-follow");
    let store = SharedStore::default();
    f.shell.set_firewall_store(Box::new(store.clone()));
    f.shell.open_firewall();
    // (`poll_prompts` does this each step; it is not called here, so the
    // test leaves the system's prompts to the one that posts them.)
    assert!(!f.shell.refresh_firewall());
    // An answer to a prompt stores a rule (here, straight in the store).
    let mut policy = store.load();
    crate::win32::firewall::record_answer(&mut policy, "C:\\SERVER.EXE", crate::win32::firewall::Action::Block);
    store.0.borrow_mut().save(&policy);
    assert!(f.shell.refresh_firewall());
    assert_eq!(f.shell.firewall_panel().unwrap().policy.rules.len(), 1);
    // Clicks outside it go on as usual (the desktop).
    let panel = f.shell.firewall_panel().unwrap().rect;
    f.shell.pointer_down(panel.right + 20, panel.top + 20, Button::Left, false, &[]);
    f.shell.pointer_up(panel.right + 20, panel.top + 20, Button::Left, false);
    assert!(f.shell.firewall_panel().is_some());
}

// ── Users ──────────────────────────────────────────────────────────────

#[test]
fn the_first_account_is_made_on_a_computer_without_any() {
    let mut f = fixture("first-account");
    std::fs::write(disk(&f, "My Documents/letter.txt"), b"Dear").unwrap();
    std::fs::write(disk(&f, "WINDOWS/Desktop/notes.txt"), b"todo").unwrap();
    with_accounts(&mut f);
    assert!(f.shell.login_shown());
    assert_eq!(f.shell.login_screen().unwrap().mode, login::Mode::Setup);
    // Nothing else answers meanwhile: no menu, no programs.
    press(&mut f.shell, Key::Logo);
    assert!(!f.shell.menu_open());
    assert!(f.shell.wants_keyboard());
    create_first(&mut f, "Alice", "secret");
    assert!(!f.shell.login_shown());
    let user = f.shell.user().unwrap();
    assert_eq!(user.user.name, "Alice");
    assert!(user.user.admin && !user.elevated, "the shell's programs run unelevated");
    assert_eq!(crate::win32::security::store::session().unwrap().user.name, "Alice");
    // The account store is on the drive, the password only as a hash.
    let sam = std::fs::read_to_string(disk(&f, "WINDOWS/system32/config/SAM")).unwrap();
    assert!(sam.contains("Alice") && !sam.contains("secret"));
    // What the drive had is Alice's now; the Start Menu is everyone's.
    assert_eq!(std::fs::read(disk(&f, "Users/Alice/Documents/letter.txt")).unwrap(), b"Dear");
    assert_eq!(std::fs::read(disk(&f, "Users/Alice/Desktop/notes.txt")).unwrap(), b"todo");
    assert!(disk(&f, "ProgramData/Microsoft/Windows/Start Menu/Programs/Accessories/Notepad.lnk").is_file());
    assert!(disk(&f, "Users/Public/Desktop").is_dir());
    assert!(disk(&f, "Users/Alice/AppData/Roaming").is_dir());
    // Her desktop shows her files, her Start menu everyone's programs.
    assert!(f.shell.icons.iter().any(|i| i.label == "notes.txt"));
    let start = f.shell.start_rect();
    click(&mut f.shell, center(start));
    click_item(&mut f.shell, "All programs");
    click_item(&mut f.shell, "Notepad");
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
    end_accounts();
}

#[test]
fn a_shortcut_on_the_old_and_the_public_desktop_shows_once() {
    // Issue #96: the image puts the App Center's shortcut on both the
    // desktop of a drive without accounts and the public one.
    let mut f = fixture("one-app-center");
    std::fs::create_dir_all(disk(&f, "Users/Public/Desktop")).unwrap();
    std::fs::write(disk(&f, "WINDOWS/Desktop/App Center.lnk"), b"link").unwrap();
    std::fs::write(disk(&f, "Users/Public/Desktop/App Center.lnk"), b"link").unwrap();
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    assert_eq!(f.shell.user().unwrap().user.name, "Alice");
    // The migration did not give Alice her own copy...
    assert!(!disk(&f, "Users/Alice/Desktop/App Center.lnk").exists());
    let count = |f: &Fixture| f.shell.icons.iter().filter(|i| i.label == "App Center").count();
    assert_eq!(count(&f), 1);
    // ...and a desktop that has one already (migrated by v0.2.0) shows
    // the shortcut once too: her own.
    std::fs::write(disk(&f, "Users/Alice/Desktop/App Center.lnk"), b"link").unwrap();
    f.shell.refresh();
    assert_eq!(count(&f), 1);
    let icon = f.shell.icons.iter().find(|i| i.label == "App Center").unwrap();
    assert!(matches!(&icon.target, Target::Path(p) if p.iter().any(|s| s == "Alice")), "{:?}", icon.target);
    end_accounts();
}

#[test]
fn logging_off_and_on_again_checks_the_password() {
    let mut f = fixture("log-on");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    // (#1797: under her name in the Menu's band.)
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Alice");
    assert!(f.shell.menu_item_rect("Lock").is_some());
    click_item(&mut f.shell, "Log Off Alice...");
    // The host asks her programs first, then logs her off.
    assert!(f.shell.log_off_requested);
    f.shell.log_off();
    assert_eq!(f.shell.take_session_end().unwrap().user.name, "Alice");
    assert!(f.shell.user().is_none());
    assert!(crate::win32::security::store::session().is_none());
    let screen = f.shell.login_screen().unwrap();
    assert_eq!(screen.mode, login::Mode::LogOn);
    assert_eq!(screen.users, vec![login::Tile { name: "Alice".into(), admin: true }]);
    type_text(&mut f.shell, "wrong");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.login_shown());
    assert!(f.shell.login_screen().unwrap().error.as_deref().unwrap().contains("incorrect"));
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.login_shown());
    assert_eq!(f.shell.user().unwrap().user.name, "Alice");
    end_accounts();
}

#[test]
fn log_off_asks_the_host_to_ask_the_programs_first() {
    let mut f = fixture("log-off-asks");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    // From the Start menu: nothing ends yet, she is still on.
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Alice");
    click_item(&mut f.shell, "Log Off Alice...");
    assert!(f.shell.log_off_requested);
    assert!(f.shell.take_session_end().is_none(), "her programs are asked before they end");
    assert_eq!(f.shell.user().unwrap().user.name, "Alice");
    assert!(!f.shell.login_shown());
    // The host took the request and Cancel was chosen: she stays.
    f.shell.log_off_requested = false;
    // From Ctrl+Alt+Del the same.
    f.shell.security_options();
    press(&mut f.shell, Key::Char('o'));
    assert!(f.shell.log_off_requested);
    assert!(f.shell.take_session_end().is_none());
    assert!(f.shell.user().is_some() && !f.shell.login_shown());
    assert!(f.shell.power_screen().is_none());
    // Once the programs are gone the host logs her off: the log-on screen.
    f.shell.log_off();
    assert_eq!(f.shell.take_session_end().unwrap().user.name, "Alice");
    assert!(f.shell.user().is_none() && f.shell.login_shown());
    end_accounts();
}

#[test]
fn log_off_closes_task_manager_and_the_next_session_starts_without_it() {
    let mut f = fixture("log-off-taskmgr");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    // Task Manager open (Ctrl+Shift+Esc), End task waiting on a program,
    // a desktop icon selected.
    f.shell.open_task_manager();
    assert!(f.shell.task_manager().is_some());
    f.shell.closing.push(taskmgr::Closing { pid: 0x1234, deadline: crate::shell::now() + std::time::Duration::from_secs(5) });
    f.shell.waited.push(0x1234);
    f.shell.desktop_selected = Some(0);
    // Log off: it goes with the session, as taskmgr.exe does (#571).
    f.shell.log_off();
    assert!(f.shell.task_manager().is_none());
    assert!(!f.shell.taskmgr_focus && f.shell.closing.is_empty() && f.shell.waited.is_empty());
    assert_eq!(f.shell.desktop_selected, None);
    // Log on again: no Task Manager.
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.login_shown());
    assert!(f.shell.task_manager().is_none());
    end_accounts();
}

#[test]
fn a_locked_computer_opens_only_for_its_user() {
    let mut f = fixture("lock");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Alice");
    click_item(&mut f.shell, "Lock");
    assert_eq!(f.shell.login_screen().unwrap().mode, login::Mode::Locked);
    assert!(f.shell.take_session_end().is_none(), "her programs go on");
    type_text(&mut f.shell, "nope");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.login_shown());
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.login_shown());
    assert_eq!(f.shell.user().unwrap().user.name, "Alice");
    end_accounts();
}

/// A program that asked for the session's changes
/// (WTSRegisterSessionNotification) is posted WM_WTSSESSION_CHANGE when
/// the computer is locked and when its user opens it again (#2438).
#[test]
fn locking_and_opening_the_computer_tells_the_programs_that_asked() {
    use crate::win32::tell::session;
    use crate::win32::{kobj, ApiContext, GuestWindow};
    let mut f = fixture("lock-tell");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(1, false));
    let hwnd = kobj::window_slot(pid) << kobj::HWND_SLOT_SHIFT | 0x1000;
    ctx.shared.borrow_mut().pid = pid;
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd, ..Default::default() });
    kobj::with(|k| k.add_window(hwnd, pid));
    assert_eq!(session::register(&ctx, hwnd, 0), Ok(()));
    let told = || kobj::with(|k| k.inbox.get(&pid).map(|inbox| inbox.iter().filter(|m| m.message == session::WM_WTSSESSION_CHANGE).map(|m| (m.hwnd, m.wparam, m.lparam)).collect::<Vec<_>>()).unwrap_or_default());
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Alice");
    click_item(&mut f.shell, "Lock");
    assert_eq!(told(), [(hwnd, session::WTS_SESSION_LOCK, session::SESSION_ID)]);
    // A wrong password opens nothing and tells nobody.
    type_text(&mut f.shell, "nope");
    press(&mut f.shell, Key::Enter);
    assert_eq!(told().len(), 1);
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.login_shown());
    assert_eq!(told(), [(hwnd, session::WTS_SESSION_LOCK, session::SESSION_ID), (hwnd, session::WTS_SESSION_UNLOCK, session::SESSION_ID)]);
    session::process_ended(pid);
    kobj::with(|k| k.end(pid, 0));
    end_accounts();
}

#[test]
fn explorer_keeps_other_users_files_closed() {
    let mut f = fixture("explorer-access");
    std::fs::create_dir_all(disk(&f, "Users/Bob/Documents")).unwrap();
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    f.shell.explore(parse_path("C:\\Users\\Bob"));
    assert_eq!(f.shell.dialog_title(), Some("Bob"));
    assert!(f.shell.explorer_path().is_none());
    f.shell.dialog = None;
    // Her own folders open; the system's do, read-only.
    f.shell.explore(parse_path("C:\\Users\\Alice"));
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\Users\\Alice"));
    f.shell.explore(parse_path("C:\\WINDOWS"));
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\WINDOWS"));
    f.shell.execute(Command::NewFolder, Place::Explorer);
    assert!(f.shell.dialog_title().is_some(), "no new folders in C:\\WINDOWS");
    assert!(!disk(&f, "WINDOWS/New Folder").exists());
    end_accounts();
}

#[test]
fn the_shells_own_commands_can_be_searched() {
    let mut f = fixture("search-commands");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "firew");
    assert_eq!(f.shell.grid_hot_label().as_deref(), Some("Firewall"));
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.firewall_panel().is_some());
    // #592: "Default apps" opens Settings' Apps on its Default apps tab,
    // "Apps" on Installed apps.
    for (typed, label, tab) in [("default apps", "Default apps", apps::Tab::Defaults), ("apps", "Apps", apps::Tab::Installed)] {
        f.shell.close_settings();
        press(&mut f.shell, Key::Logo);
        type_text(&mut f.shell, typed);
        assert_eq!(f.shell.grid_hot_label().as_deref(), Some(label));
        press(&mut f.shell, Key::Enter);
        assert_eq!(f.shell.apps_page().map(|p| p.tab), Some(tab), "{typed}");
    }
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "lock");
    assert_eq!(f.shell.grid_hot_label().as_deref(), Some("Lock"));
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.login_shown());
    end_accounts();
}

#[test]
fn the_background_has_no_taskbar() {
    // The bare-metal desktop paints the background only when the shell
    // changes, not when a program's taskbar button does (#270: the
    // buttons are taken with the windows, after the background).
    let mut f = fixture("background-tasks");
    f.shell.explore(parse_path(setup::WINDOWS));
    let task = |label: &str, active| Task { label: label.into(), active, flashing: false, program: "VLC.EXE".into(), window: (0, 0), minimized: false, ..Default::default() };
    let mut without = Surface::new(1024, 700, 24);
    f.shell.paint(&mut without, Layer::Background, &[]);
    let mut with = Surface::new(1024, 700, 24);
    f.shell.paint(&mut with, Layer::Background, &[task("clip.mp4 - VLC media player", true), task("Paint (Not responding)", false)]);
    assert!(without.pixels == with.pixels, "the same background");
    let mut top = Surface::new(1024, 700, 24);
    f.shell.paint(&mut top, Layer::Top, &[]);
    let mut top_with = Surface::new(1024, 700, 24);
    f.shell.paint(&mut top_with, Layer::Top, &[task("clip.mp4 - VLC media player", true)]);
    assert!(top.pixels != top_with.pixels, "the buttons are on top");
}

#[test]
fn the_log_on_screen_paints_over_everything() {
    let mut f = fixture("login-paint");
    with_accounts(&mut f);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Background, &[]);
    assert!(surface.pixels.iter().all(|&p| p == 0), "nothing under it");
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert!(surface.pixels.iter().any(|&p| p != 0));
    end_accounts();
}

// ── User Account Control ───────────────────────────────────────────────

#[test]
fn a_windows_installer_package_opens_with_msiexec() {
    let mut f = fixture("msi");
    std::fs::create_dir_all(f.root.join("C/WINDOWS/SYSTEM")).unwrap();
    std::fs::write(f.root.join("C/WINDOWS/SYSTEM/msiexec.exe"), b"MZ").unwrap();
    std::fs::create_dir_all(f.root.join("C/Downloads")).unwrap();
    std::fs::write(f.root.join("C/Downloads/app.msi"), b"package").unwrap();
    f.shell.open_path(parse_path("C:\\Downloads\\app.msi"), 0);
    let launch = f.shell.take_launch().expect("msiexec starts");
    assert!(launch.path.to_ascii_lowercase().ends_with("windows\\system\\msiexec.exe"), "{}", launch.path);
    assert!(launch.arguments.starts_with("/i \"") && launch.arguments.to_ascii_lowercase().contains("downloads\\app.msi\""), "{}", launch.arguments);
}

/// While the consent screen shows and nothing changes, none of what the
/// desktop asks each step wants a frame (#1801: it drew the same frame about
/// 215 times a second).
#[test]
fn a_still_consent_screen_asks_for_no_frames() {
    use crate::win32::clock;
    let mut f = fixture("uac-still");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    admin_program(&f, "SETUP/INSTALL.EXE");
    f.shell.open_path(parse_path("C:\\SETUP\\INSTALL.EXE"), 0);
    assert!(f.shell.elevation_shown().is_some());
    let mut surface = Surface::new(1024, 700, 24);
    // The steps the screen came up in may ask; it is painted.
    for _ in 0..3 {
        f.shell.poll_prompts();
        f.shell.tick();
        f.shell.paint(&mut surface, Layer::Background, &[]);
        f.shell.paint(&mut surface, Layer::Top, &[]);
    }
    let start = clock::now_us();
    let mut asked = Vec::new();
    for step in 0..200i64 {
        // A millisecond a step, past a minute (the clock's).
        clock::set_now_us(start + step * 1_000 + if step >= 100 { 61_000_000 } else { 0 });
        crate::shell::test_time::pass(core::time::Duration::from_millis(if step == 100 { 61_000 } else { 1 }));
        if f.shell.clock_changed() {
            asked.push((step, "clock"));
        }
        if f.shell.poll_prompts() {
            asked.push((step, "prompts"));
        }
        if f.shell.tick() {
            asked.push((step, "tick"));
        }
    }
    clock::set_now_us(start);
    assert!(asked.is_empty(), "frames asked for: {asked:?}");
    assert!(f.shell.elevation_shown().is_some(), "still asked");
    end_accounts();
}

#[test]
fn an_administrator_consents_before_a_program_gets_full_rights() {
    let mut f = fixture("uac-consent");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    admin_program(&f, "SETUP/INSTALL.EXE");
    f.shell.open_path(parse_path("C:\\SETUP\\INSTALL.EXE"), 0);
    assert!(f.shell.take_launch().is_none(), "not before she agrees");
    let screen = f.shell.elevation_shown().expect("she is asked");
    assert_eq!(screen.mode, elevate::Mode::Consent);
    assert!(screen.app_path.ends_with("SETUP\\INSTALL.EXE"));
    // Over everything: programs get no input, the shell's menu stays shut.
    assert!(f.shell.secure_shown() && f.shell.wants_keyboard() && f.shell.has_focus());
    press(&mut f.shell, Key::Logo);
    assert!(!f.shell.menu_open());
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Background, &[]);
    assert!(surface.pixels.iter().all(|&p| p == 0), "nothing under it is painted");
    // No: it does not start.
    press(&mut f.shell, Key::Char('n'));
    assert!(f.shell.elevation_shown().is_none() && !f.shell.secure_shown());
    assert!(f.shell.take_launch().is_none());
    // Yes: it starts with her full rights.
    f.shell.open_path(parse_path("C:\\SETUP\\INSTALL.EXE"), 0);
    press(&mut f.shell, Key::Char('y'));
    let launch = f.shell.take_launch().expect("it starts");
    let token = launch.token.expect("elevated");
    assert!(token.elevated && token.is_admin() && token.user.name == "Alice" && !token.virtualized);
    // A program that asks for nothing starts at once, as she is.
    f.shell.open_path(parse_path("C:\\WINDOWS\\NOTEPAD.EXE"), 0);
    assert!(f.shell.elevation_shown().is_none());
    assert_eq!(f.shell.take_launch().unwrap().token, None);
    end_accounts();
}

#[test]
fn a_standard_user_types_an_administrators_password() {
    let mut f = fixture("uac-credentials");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    add_account("Bob", "pw", AccountType::Standard);
    log_on_as(&mut f, 1, "pw");
    assert_eq!(f.shell.user().unwrap().user.name, "Bob");
    // The session keeps Bob's password's NT hash for NTLM (#651).
    let nt_hash = |password: &str| crate::win32::hash::md4(&password.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    assert_eq!(crate::win32::security::store::logon_secret(), Some(nt_hash("pw")));
    admin_program(&f, "SETUP/INSTALL.EXE");
    f.shell.open_path(parse_path("C:\\SETUP\\INSTALL.EXE"), 0);
    let screen = f.shell.elevation_shown().expect("Bob is asked");
    assert_eq!(screen.mode, elevate::Mode::Credentials);
    assert_eq!(screen.admins, vec!["Alice".to_string()]);
    // A wrong password is refused; the prompt stays.
    type_text(&mut f.shell, "guess");
    press(&mut f.shell, Key::Enter);
    let screen = f.shell.elevation_shown().expect("still asked");
    assert!(screen.error.as_deref().unwrap().contains("incorrect"));
    assert!(f.shell.take_launch().is_none());
    // Bob's own password is no administrator's.
    type_text(&mut f.shell, "pw");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.elevation_shown().is_some());
    // Alice's: the program runs as Alice, elevated.
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.elevation_shown().is_none());
    let token = f.shell.take_launch().unwrap().token.unwrap();
    assert_eq!(token.user.name, "Alice");
    assert!(token.is_admin());
    // Escape declines.
    f.shell.open_path(parse_path("C:\\SETUP\\INSTALL.EXE"), 0);
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.elevation_shown().is_none() && f.shell.take_launch().is_none());
    // An administrator's password typed to elevate is not the session's.
    assert_eq!(crate::win32::security::store::logon_secret(), Some(nt_hash("pw")));
    f.shell.log_off();
    assert_eq!(crate::win32::security::store::logon_secret(), None, "gone at log off");
    end_accounts();
}

#[test]
fn allowing_a_program_through_the_firewall_takes_an_administrator() {
    // Windows' "Allow access" has the shield: a standard user could let
    // any program accept connections for everyone. Keep blocking does not.
    let mut f = fixture("uac-firewall");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    add_account("Bob", "pw", AccountType::Standard);
    log_on_as(&mut f, 1, "pw");
    let text = "OTW Firewall has blocked some features of server.exe.";
    let asked = prompt::post_change("OTW Firewall", text, "server.exe", "C:\\SERVER.EXE", ["Allow access", "Keep blocking"]);
    assert!(f.shell.poll_prompts());
    press(&mut f.shell, Key::Enter);
    assert_eq!(prompt::take_answer(asked), None, "not by Bob alone");
    let screen = f.shell.elevation_shown().expect("an administrator's password is asked for");
    assert_eq!(screen.mode, elevate::Mode::Credentials);
    // Declined: the question comes back, and Keep blocking needs nobody.
    press(&mut f.shell, Key::Escape);
    assert_eq!(f.shell.prompt_shown().map(|r| r.id), Some(asked));
    assert_eq!(prompt::take_answer(asked), None);
    press(&mut f.shell, Key::Enter);
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.elevation_shown().is_none());
    assert_eq!(prompt::take_answer(asked), Some(0), "allowed with Alice's password");
    let blocked = prompt::post_change("OTW Firewall", text, "other.exe", "C:\\OTHER.EXE", ["Allow access", "Keep blocking"]);
    assert!(f.shell.poll_prompts());
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.elevation_shown().is_none());
    assert_eq!(prompt::take_answer(blocked), Some(1));
    // An administrator consents (unelevated, as she always is).
    log_on_as(&mut f, 0, "secret");
    let again = prompt::post_change("OTW Firewall", text, "third.exe", "C:\\THIRD.EXE", ["Allow access", "Keep blocking"]);
    assert!(f.shell.poll_prompts());
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.elevation_shown().map(|s| s.mode), Some(elevate::Mode::Consent));
    press(&mut f.shell, Key::Char('y'));
    assert_eq!(prompt::take_answer(again), Some(0));
    end_accounts();
}

#[test]
fn programs_elevation_prompts_show_on_the_secure_screen() {
    let mut f = fixture("uac-program");
    with_accounts(&mut f);
    // Not over the log-on screen.
    let early = prompt::post_elevation("Setup", "C:\\SETUP.EXE", "Unknown", "Alice", true);
    assert!(!f.shell.poll_prompts());
    create_first(&mut f, "Alice", "secret");
    assert!(f.shell.poll_prompts());
    assert_eq!(f.shell.elevation_shown().map(|s| s.id), Some(early));
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Enter);
    assert_eq!(prompt::take_elevation(early), Some(elevation::Answer::consent()));
    // An asker that ends takes its prompt away.
    let gone = prompt::post_elevation("Setup", "C:\\SETUP.EXE", "Unknown", "Alice", true);
    assert!(f.shell.poll_prompts());
    assert!(prompt::withdraw(gone));
    assert!(f.shell.poll_prompts());
    assert!(f.shell.elevation_shown().is_none());
    // Logging off says No to one waiting.
    let waiting = prompt::post_elevation("Setup", "C:\\SETUP.EXE", "Unknown", "Alice", true);
    f.shell.poll_prompts();
    f.shell.log_off();
    assert_eq!(prompt::take_elevation(waiting), Some(elevation::Answer::declined()));
    end_accounts();
}

#[test]
fn run_as_administrator_from_explorer_and_the_menu_search() {
    let mut f = fixture("uac-runas");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    std::fs::create_dir_all(disk(&f, "WINDOWS/HELP")).unwrap();
    f.shell.explore(parse_path("C:\\WINDOWS"));
    f.shell.select_name(Place::Explorer, "NOTEPAD.EXE");
    let labels: Vec<String> = f.shell.context_items(Place::Explorer).iter().map(|i| i.label.clone()).collect();
    assert!(labels.iter().any(|l| l == "Run as &administrator"));
    f.shell.execute(Command::RunAsAdmin(parse_path("C:\\WINDOWS\\NOTEPAD.EXE")), Place::Explorer);
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('y'));
    let launch = f.shell.take_launch().unwrap();
    assert_eq!(launch.path, "\\WINDOWS\\NOTEPAD.EXE");
    assert!(launch.token.unwrap().elevated);
    // Ctrl+Shift+Enter on a search result.
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "notepad");
    f.shell.key(Key::Enter, Mods { ctrl: true, shift: true, ..Mods::default() });
    assert!(!f.shell.menu_open());
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.take_launch().unwrap().token.unwrap().elevated);
    // Folders and documents have no such item.
    assert!(f.shell.select_name(Place::Explorer, "HELP").is_some());
    let labels: Vec<String> = f.shell.context_items(Place::Explorer).iter().map(|i| i.label.clone()).collect();
    assert!(!labels.iter().any(|l| l.contains("administrator")));
    end_accounts();
}

#[test]
fn the_network_page_sets_a_static_address_after_asking_and_the_tray_shows_the_network() {
    use crate::platform::netcard::CardStatus;
    use crate::win32::netcfg;
    use std::net::Ipv4Addr;
    let mut f = fixture("network");
    let qemu = CardStatus {
        driver: "virtio-net".into(),
        mac: [0x52, 0x54, 0, 0x12, 0x34, 0x56],
        link: true,
        dhcp: true,
        address: Some((Ipv4Addr::new(10, 0, 2, 15), 24)),
        gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
        dns: vec![Ipv4Addr::new(10, 0, 2, 3)],
        ..CardStatus::default()
    };
    netcfg::set_test_cards(Some(vec![qemu.clone()]));
    network::forget_tray();
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    // The taskbar's icon: connected; it opens its panel, which leads to
    // the page.
    let icon = f.shell.network_icon_rect().expect("a card: the icon shows");
    assert_eq!(f.shell.network_icon(), Some(wlan::Shown::Cable(wlan::Reach::Unknown)));
    click(&mut f.shell, center(icon));
    let link = center(quick_item(&f.shell, quick::Id::Link(settings::Section::Network)));
    click(&mut f.shell, link);
    let page = f.shell.settings().unwrap().network.as_ref().expect("the Network page");
    assert!(!page.unlocked);
    let tab = page.tab_rect(network::Tab::Addresses);
    click(&mut f.shell, center(tab));
    let manual = f.shell.settings().unwrap().network.as_ref().unwrap().choice_rect(0, true, 140);
    click(&mut f.shell, center(manual));
    assert!(f.shell.elevation_shown().is_some(), "an administrator is asked");
    press(&mut f.shell, Key::Char('y'));
    let page = f.shell.settings().unwrap().network.as_ref().unwrap();
    assert!(page.unlocked);
    let (manual, address, apply) = (page.choice_rect(0, true, 140), page.field_rect(network::Field::Address).unwrap(), page.action_rect());
    click(&mut f.shell, center(manual));
    click(&mut f.shell, center(address));
    f.shell.key(Key::Char('a'), Mods { ctrl: true, ..Mods::default() });
    type_text(&mut f.shell, "10.0.2.50");
    click(&mut f.shell, center(apply));
    let page = f.shell.settings().unwrap().network.as_ref().unwrap();
    assert_eq!(page.message.as_ref().map(|m| m.1), Some(false), "{:?}", page.message);
    // Kept where Windows keeps it, and on the card at once.
    let kept = netcfg::load(&netcfg::guid(&qemu.mac));
    assert_eq!(kept.config.address, Some((Ipv4Addr::new(10, 0, 2, 50), 24)));
    assert_eq!(kept.config.dns, vec![Ipv4Addr::new(10, 0, 2, 3)]);
    assert_eq!(netcfg::cards()[0].address, Some((Ipv4Addr::new(10, 0, 2, 50), 24)));
    // No cable: the icon says so.
    netcfg::set_test_cards(Some(vec![CardStatus { link: false, ..qemu }]));
    network::forget_tray();
    assert_eq!(f.shell.network_icon(), Some(wlan::Shown::Disconnected));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    netcfg::set_test_cards(None);
    network::forget_tray();
    end_accounts();
}

#[test]
fn the_date_and_time_page_changes_the_clock_only_for_an_administrator() {
    use crate::win32::clock::{self, sntp, zone};
    let mut f = fixture("datetime");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    f.shell.open_settings(settings::Section::DateTime);
    let page = f.shell.settings().unwrap().datetime.as_ref().expect("shown at once");
    assert!(!page.unlocked, "Alice's own rights are not an administrator's full rights");
    // The zone: asks first, then changes the computer's.
    let row = page.zones.iter().position(|z| z.key == "UTC").unwrap();
    let utc_row = page.zone_rect(row).unwrap();
    click(&mut f.shell, center(utc_row));
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('y'));
    let page = f.shell.settings().unwrap().datetime.as_ref().unwrap();
    assert!(page.unlocked);
    let tokyo = page.zones.iter().position(|z| z.key == "Tokyo Standard Time").unwrap();
    f.shell.settings.as_mut().unwrap().datetime.as_mut().unwrap().scroll = tokyo;
    let rect = f.shell.settings().unwrap().datetime.as_ref().unwrap().zone_rect(tokyo).unwrap();
    click(&mut f.shell, center(rect));
    assert_eq!(zone::current().key, "Tokyo Standard Time");
    assert_eq!(zone::load().tzi.bias, -540, "kept in the registry");
    // The clock, by hand: 08:00 in Tokyo is 23:00 UTC the day before.
    let before = clock::now_us();
    let automatic = f.shell.settings().unwrap().datetime.as_ref().unwrap().automatic_rect();
    click(&mut f.shell, center(automatic));
    assert!(!sntp::enabled());
    let page = f.shell.settings().unwrap().datetime.as_ref().unwrap();
    let (date, set) = (page.date_rect(), page.set_rect());
    click(&mut f.shell, center(date));
    f.shell.key(Key::Char('a'), Mods { ctrl: true, ..Mods::default() });
    type_text(&mut f.shell, "02/01/2031");
    press(&mut f.shell, Key::Tab);
    f.shell.key(Key::Char('a'), Mods { ctrl: true, ..Mods::default() });
    type_text(&mut f.shell, "08:00");
    click(&mut f.shell, center(set));
    let utc = clock::SystemTime::of_us(clock::now_us());
    assert_eq!((utc.year, utc.month, utc.day, utc.hour), (2031, 1, 1, 23));
    assert_eq!(clock::local_now().hour, 8);
    clock::set_now_us(before);
    // The clock's format is Alice's own.
    let twelve = f.shell.settings().unwrap().datetime.as_ref().unwrap().hours_rect(true);
    click(&mut f.shell, center(twelve));
    assert!(f.shell.clock_format().twelve_hour);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    zone::save(&zone::utc());
    end_accounts();
}

#[test]
fn the_user_accounts_and_firewall_windows_need_an_administrator() {
    let mut f = fixture("uac-users");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "user acc");
    assert_eq!(f.shell.grid_hot_label().as_deref(), Some("User Accounts"));
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.users_panel().is_none());
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('y'));
    let panel = f.shell.users_panel().expect("open");
    assert_eq!(panel.rows, vec![users::Row { name: "Alice".into(), admin: true }]);
    // Add Bob, a standard user, by keyboard.
    f.shell.key(Key::Char('a'), Mods { alt: true, ..Mods::default() });
    type_text(&mut f.shell, "Bob");
    press(&mut f.shell, Key::Tab);
    type_text(&mut f.shell, "pw");
    press(&mut f.shell, Key::Tab);
    type_text(&mut f.shell, "pw");
    press(&mut f.shell, Key::Enter);
    let panel = f.shell.users_panel().unwrap();
    assert!(panel.form.is_none(), "{:?}", panel.error);
    assert_eq!(panel.selected_row(), Some(&users::Row { name: "Bob".into(), admin: false }));
    assert!(crate::win32::security::store::load().verify("Bob", "pw").is_some());
    // Alice cannot be demoted: she is the only administrator.
    press(&mut f.shell, Key::Up);
    f.shell.key(Key::Char('t'), Mods { alt: true, ..Mods::default() });
    assert!(f.shell.users_panel().unwrap().error.as_deref().unwrap().contains("only administrator"));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.users_panel().is_none());
    // The Firewall window asks too; No leaves it shut.
    f.shell.execute(Command::Firewall, Place::Desktop);
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('n'));
    assert!(f.shell.firewall_panel().is_none());
    // Bob logs on with his password.
    log_on_as(&mut f, 1, "pw");
    let bob = f.shell.user().unwrap();
    assert!(bob.user.name == "Bob" && !bob.user.admin);
    // He needs Alice's password for the window.
    f.shell.execute(Command::Users, Place::Desktop);
    assert_eq!(f.shell.elevation_shown().unwrap().mode, elevate::Mode::Credentials);
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.users_panel().is_some());
    // He cannot delete himself.
    press(&mut f.shell, Key::Down);
    press(&mut f.shell, Key::Delete);
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.users_panel().unwrap().error.as_deref().unwrap().contains("logged on"));
    assert!(crate::win32::security::store::load().find("Bob").is_some());
    end_accounts();
}

#[test]
fn explorer_continues_with_an_administrators_rights() {
    let mut f = fixture("uac-explorer");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    f.shell.explore(parse_path("C:\\WINDOWS"));
    f.shell.execute(Command::NewFolder, Place::Explorer);
    assert!(f.shell.dialog.as_ref().unwrap().lines.iter().any(|l| l.contains("administrator permission")));
    // Continue: the User Account Control screen, then the folder.
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('y'));
    assert!(disk(&f, "WINDOWS/New Folder").is_dir());
    assert!(f.shell.rename.is_none(), "renaming would go on unelevated");
    // Deleting it asks again; No keeps it.
    f.shell.select_name(Place::Explorer, "New Folder");
    f.shell.delete_confirmed(parse_path("C:\\WINDOWS\\New Folder"));
    press(&mut f.shell, Key::Char('y'));
    press(&mut f.shell, Key::Char('n'));
    assert!(disk(&f, "WINDOWS/New Folder").is_dir());
    // The account store is nobody's, an administrator's neither: no Continue.
    f.shell.delete_confirmed(parse_path("C:\\WINDOWS\\system32\\config\\SAM"));
    assert!(!f.shell.dialog.as_ref().unwrap().lines.iter().any(|l| l.contains("Continue")));
    end_accounts();
}

/// #1812: a program in use asks for elevation (App Center starting itself
/// elevated): the User Account Control screen takes the keys while it is
/// up, but the program is not deactivated by it, so once the screen goes
/// (Yes, the helper without a window started and ended) it is the window
/// in use still, with its focus where it was, as on Windows. The log-on
/// screen (locking) still takes the foreground.
#[test]
fn the_program_that_asked_for_elevation_stays_in_use_after_the_prompt() {
    use crate::shell::activation::{Activation, Change};
    let mut f = fixture("uac-in-use");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    let program = (0x40, 0x1_0010);
    f.shell.focus_program();
    let mut a = Activation::default();
    assert_eq!(a.step(f.shell.has_focus(), f.shell.dialog_over_program(), true, program, 1), Change::None);
    let asked = prompt::post_elevation("App Center", "C:\\Apps\\app-center-gui.exe", "Unknown", "Alice", true);
    assert!(f.shell.poll_prompts());
    assert!(f.shell.elevation_shown().is_some() && f.shell.wants_keyboard(), "the screen has the keys");
    assert!(!f.shell.has_focus());
    assert_eq!(a.step(f.shell.has_focus(), f.shell.dialog_over_program(), true, program, 1), Change::None, "not deactivated");
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Enter);
    assert_eq!(prompt::take_elevation(asked), Some(elevation::Answer::consent()));
    assert!(f.shell.elevation_shown().is_none() && !f.shell.wants_keyboard(), "the keys go to the program again");
    assert_eq!(a.step(f.shell.has_focus(), f.shell.dialog_over_program(), true, program, 1), Change::None);
    // Locking the computer: the log-on screen takes the foreground.
    f.shell.lock();
    assert!(f.shell.has_focus());
    assert_eq!(a.step(f.shell.has_focus(), f.shell.dialog_over_program(), true, program, 1), Change::Deactivate);
    end_accounts();
}
