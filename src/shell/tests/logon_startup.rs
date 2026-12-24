//! What a logon starts, and the taskbar clock's settings.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── What a logon starts (#547) ──────────────────────────────────────────

const RUN_KEY: &str = "Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_ONCE_KEY: &str = "Microsoft\\Windows\\CurrentVersion\\RunOnce";

/// A program (no PE: needs no elevation) at `C:\Apps\NAME`.
fn startup_program(f: &Fixture, name: &str) {
    std::fs::create_dir_all(disk(f, "Apps")).unwrap();
    std::fs::write(disk(f, &format!("Apps/{name}")), b"MZ").unwrap();
}

/// What the shell asks the host to start now, in order: (file, arguments, elevated).
fn launches(f: &mut Fixture) -> Vec<(String, String, bool)> {
    f.shell.poll_prompts();
    std::iter::from_fn(|| f.shell.take_launch())
        .map(|l| (l.path.rsplit('\\').next().unwrap_or_default().to_string(), l.arguments, l.token.is_some_and(|t| t.elevated)))
        .collect()
}

/// Alice (an administrator) and Bob (a standard user); Bob is on, startup
/// on, no startup delay. Everything a logon starts is set up: HKLM's
/// RunOnce and Run (both views), Bob's Run and RunOnce, a shortcut in his
/// Startup folder and a program in everyone's.
fn startup_fixture(tag: &str) -> Fixture {
    let mut f = fixture(tag);
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    add_account("Bob", "pw", AccountType::Standard);
    for name in ["finish.exe", "agent.exe", "old.exe", "sync.exe", "welcome.exe", "tray.exe", "notes.exe", "everyone.exe"] {
        startup_program(&f, name);
    }
    use crate::win32::registry;
    registry::set("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Serialize", "StartupDelayInMSec", 4, &0u32.to_le_bytes());
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{RUN_ONCE_KEY}"), "Finish", b"C:\\Apps\\finish.exe /done");
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{RUN_KEY}"), "Agent", b"\"C:\\Apps\\agent.exe\" /tray");
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\{RUN_KEY}"), "Old", b"C:\\Apps\\old.exe");
    std::fs::create_dir_all(disk(&f, "ProgramData/Microsoft/Windows/Start Menu/Programs/Startup")).unwrap();
    std::fs::write(disk(&f, "ProgramData/Microsoft/Windows/Start Menu/Programs/Startup/everyone.exe"), b"MZ").unwrap();
    f.shell.enable_startup();
    // Alice's logon ran first: what it started is done with.
    launches(&mut f);
    // HKLM's RunOnce is set again for Bob's logon.
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{RUN_ONCE_KEY}"), "Finish", b"C:\\Apps\\finish.exe /done");
    log_on_as(&mut f, 1, "pw");
    let hkcu = f.shell.user().unwrap().hkcu().join("\\");
    registry::set_string(&format!("{hkcu}\\Software\\{RUN_KEY}"), "Sync", b"%SystemDrive%\\Apps\\sync.exe -min");
    registry::set_string(&format!("{hkcu}\\Software\\{RUN_ONCE_KEY}"), "Welcome", b"C:\\Apps\\welcome.exe");
    registry::set_string(&format!("{hkcu}\\Software\\{RUN_ONCE_KEY}"), "!Retry", b"C:\\Apps\\missing.exe");
    let startup = disk(&f, "Users/Bob/AppData/Roaming/Microsoft/Windows/Start Menu/Programs/Startup");
    std::fs::create_dir_all(&startup).unwrap();
    let link = lnk::ShellLink { target: "C:\\Apps\\notes.exe".into(), arguments: "/hidden".into(), ..Default::default() };
    std::fs::write(startup.join("Notes.lnk"), lnk::write(&link)).unwrap();
    std::fs::write(startup.join("desktop.ini"), b"[.ShellClassInfo]").unwrap();
    f
}

#[test]
fn a_logon_starts_the_run_keys_and_startup_folders_in_explorers_order_once() {
    use crate::win32::registry;
    let mut f = startup_fixture("startup-order");
    let hkcu = f.shell.user().unwrap().hkcu().join("\\");
    let started = launches(&mut f);
    // No HKLM RunOnce for a standard user; HKLM's Run (both views), his
    // Run, his RunOnce, everyone's Startup folder, his: all unelevated.
    assert_eq!(files(&started), ["agent.exe", "old.exe", "sync.exe", "welcome.exe", "everyone.exe", "notes.exe"]);
    assert!(started.iter().all(|l| !l.2), "as the user, unelevated");
    assert_eq!(started[0].1, "/tray");
    assert_eq!(started[2].1, "-min");
    assert_eq!(started[5].1, "/hidden", "the shortcut's arguments");
    // RunOnce: his is gone; the `!` one that could not run stays; HKLM's waits for an administrator.
    assert!(registry::query(&format!("{hkcu}\\Software\\{RUN_ONCE_KEY}"), "Welcome").is_none());
    assert!(registry::query(&format!("{hkcu}\\Software\\{RUN_ONCE_KEY}"), "!Retry").is_some());
    assert!(registry::query(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{RUN_ONCE_KEY}"), "Finish").is_some());
    // On the drive at once: a restart (or the power going) does not run
    // RunOnce again.
    let saved = std::fs::read_to_string(disk(&f, "WINDOWS/REGISTRY.REG")).unwrap();
    assert!(saved.contains("\"Sync\"") && !saved.contains("welcome.exe"));
    // Once per logon: more time, and unlocking, start nothing again.
    assert!(launches(&mut f).is_empty());
    f.shell.lock();
    type_text(&mut f.shell, "pw");
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.login_shown());
    assert!(launches(&mut f).is_empty(), "unlocking is no logon");
    // A new logon starts the Run keys and folders again, not RunOnce.
    log_on_as(&mut f, 1, "pw");
    assert_eq!(files(&launches(&mut f)), ["agent.exe", "old.exe", "sync.exe", "everyone.exe", "notes.exe"]);
    end_accounts();
}

#[test]
fn a_batch_file_in_a_startup_folder_runs_in_the_command_interpreter() {
    // #604: NET.CMD in everyone's Startup folder was skipped ("cannot
    // find"): nothing is associated with .cmd. Windows runs it, and a
    // shortcut's .bat with its arguments, with `%ComSpec% /c`.
    let mut f = startup_fixture("startup-batch");
    std::fs::create_dir_all(disk(&f, "WINDOWS/SYSTEM")).unwrap();
    std::fs::write(disk(&f, "WINDOWS/SYSTEM/CMD.EXE"), b"MZ").unwrap();
    let everyone = disk(&f, "ProgramData/Microsoft/Windows/Start Menu/Programs/Startup");
    std::fs::write(everyone.join("NET.CMD"), b"@echo off\r\n").unwrap();
    std::fs::write(disk(&f, "Apps/sync.bat"), b"@echo off\r\n").unwrap();
    let link = lnk::ShellLink { target: "C:\\Apps\\sync.bat".into(), arguments: "/quiet".into(), ..Default::default() };
    std::fs::write(everyone.join("Sync.lnk"), lnk::write(&link)).unwrap();
    let mut started: Vec<_> = launches(&mut f).into_iter().filter(|l| l.0 == "CMD.EXE").collect();
    started.sort();
    assert_eq!(
        started,
        [
            ("CMD.EXE".to_string(), "/c \"\"C:\\Apps\\sync.bat\" /quiet\"".to_string(), false),
            ("CMD.EXE".to_string(), "/c \"\"C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Startup\\NET.CMD\"\"".to_string(), false),
        ]
    );
    end_accounts();
}

#[test]
fn an_administrators_logon_runs_hklm_runonce_elevated_first_and_deletes_it() {
    use crate::win32::registry;
    let mut f = startup_fixture("startup-admin");
    log_on_as(&mut f, 0, "secret");
    let started = launches(&mut f);
    assert_eq!(files(&started)[..4], ["finish.exe", "agent.exe", "old.exe", "everyone.exe"]);
    assert_eq!(started[0], ("finish.exe".to_string(), "/done".to_string(), true), "with her full rights");
    assert!(started[1..].iter().all(|l| !l.2));
    assert!(registry::query(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{RUN_ONCE_KEY}"), "Finish").is_none());
    end_accounts();
}

#[test]
fn a_startup_program_that_needs_an_administrator_is_skipped_not_asked_for() {
    let mut f = startup_fixture("startup-elevation");
    admin_program(&f, "Apps/agent.exe");
    let started = launches(&mut f);
    assert!(!files(&started).contains(&"agent.exe"));
    assert!(files(&started).contains(&"old.exe"));
    assert!(f.shell.elevation_shown().is_none(), "no prompt at logon");
    end_accounts();
}

#[test]
fn startup_programs_wait_for_the_startup_delay() {
    use crate::win32::registry;
    let mut f = startup_fixture("startup-delay");
    let hkcu = f.shell.user().unwrap().hkcu().join("\\");
    registry::set(&format!("{hkcu}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Serialize"), "StartupDelayInMSec", 4, &150u32.to_le_bytes());
    assert!(launches(&mut f).is_empty(), "not yet");
    super::super::test_time::pass(std::time::Duration::from_millis(149));
    assert!(launches(&mut f).is_empty(), "nor a millisecond before it is over");
    super::super::test_time::pass(std::time::Duration::from_millis(1));
    assert_eq!(launches(&mut f).len(), 6);
    end_accounts();
}

#[test]
fn the_startup_page_switches_programs_off_and_everyones_takes_an_administrator() {
    use crate::win32::registry;
    use crate::win32::explorer::{self, Request};
    let mut f = startup_fixture("startup-page");
    launches(&mut f);
    let hkcu = f.shell.user().unwrap().hkcu().join("\\");
    // ms-settings:startupapps: Settings, on Startup apps.
    crate::win32::prompt::attach_host();
    explorer::ask(Request::Settings("startupapps".into()));
    f.shell.poll_prompts();
    let page = f.shell.settings.as_ref().and_then(|w| w.apps.as_ref()).expect("the Apps page");
    assert_eq!(page.tab, apps::Tab::Startup);
    let names: Vec<String> = page.startup.iter().map(|(e, _)| e.display_name()).collect();
    assert_eq!(names, ["Agent", "Old", "Sync", "everyone", "Notes"], "no RunOnce");
    assert!(page.startup.iter().all(|(_, on)| *on));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    let switch = |f: &Fixture, name: &str| {
        let page = f.shell.settings.as_ref().and_then(|w| w.apps.as_ref()).unwrap();
        let i = page.startup.iter().position(|(e, _)| e.display_name() == name).unwrap();
        center(page.starter_switch_rect(i).unwrap())
    };
    // His own: at once, in his StartupApproved.
    let at = switch(&f, "Sync");
    click(&mut f.shell, at);
    let value = registry::query(&format!("{hkcu}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run"), "Sync").unwrap();
    assert_eq!((value.0, value.1[0], value.1.len()), (3, 3, 12));
    assert!(std::fs::read_to_string(disk(&f, "WINDOWS/REGISTRY.REG")).unwrap().contains("StartupApproved\\Run]"), "saved at once");
    let at = switch(&f, "Notes");
    click(&mut f.shell, at);
    assert!(registry::query(&format!("{hkcu}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder"), "Notes.lnk").is_some());
    let page = f.shell.settings.as_ref().and_then(|w| w.apps.as_ref()).unwrap();
    assert!(page.startup.iter().any(|(e, on)| e.display_name() == "Sync" && !on));
    // Everyone's: an administrator's password first.
    let at = switch(&f, "Old");
    click(&mut f.shell, at);
    let machine = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run32";
    assert!(registry::query(machine, "Old").is_none(), "not before an administrator agrees");
    assert_eq!(f.shell.elevation_shown().expect("asked").mode, elevate::Mode::Credentials);
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert_eq!(registry::query(machine, "Old").unwrap().1[0], 3);
    // His next logon starts what is still on.
    log_on_as(&mut f, 1, "pw");
    assert_eq!(files(&launches(&mut f)), ["agent.exe", "everyone.exe"]);
    // Switched on again from the keyboard: Space on the chosen row.
    f.shell.open_settings(settings::Section::Apps);
    let page = f.shell.apps_page().unwrap();
    page.tab = apps::Tab::Startup;
    let i = page.startup.iter().position(|(e, _)| e.display_name() == "Sync").unwrap();
    page.starter = Some(i);
    let outcome = page.key(Key::Char(' '), Mods::default());
    f.shell.apps_outcome(outcome);
    assert_eq!(registry::query(&format!("{hkcu}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run"), "Sync").unwrap().1[0], 2);
    // The Menu's search finds the page.
    f.shell.close_settings();
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "startup ap");
    assert_eq!(f.shell.grid_hot_label().as_deref(), Some("Startup apps"));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.apps_page().map(|p| p.tab), Some(apps::Tab::Startup));
    end_accounts();
}

#[test]
fn the_taskbar_clock_is_painted_again_at_once_when_the_time_the_zone_or_the_users_choice_changes() {
    use crate::win32::clock::{self, zone};
    let f = fixture("clock-changes");
    zone::save(&zone::utc());
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert!(!f.shell.clock_changed(), "just painted");
    // Another zone: at once, not at the next minute.
    zone::save(&zone::find("Tokyo Standard Time").unwrap());
    assert!(f.shell.clock_changed());
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert!(!f.shell.clock_changed());
    // The clock set an hour on (the minute's number the same): at once.
    let before = clock::now_us();
    clock::set_now_us(before + 3_600_000_000);
    assert!(f.shell.clock_changed());
    f.shell.paint(&mut surface, Layer::Top, &[]);
    clock::set_now_us(before);
    assert!(f.shell.clock_changed(), "and back");
    f.shell.paint(&mut surface, Layer::Top, &[]);
    // The user's choices: the date off makes the clock narrower; seconds
    // on, wider again and painted every second.
    let wide = f.shell.clock_rect().width();
    clock_prefs(Prefs { date: false, ..Prefs::default() });
    assert!(f.shell.clock_changed());
    assert!(f.shell.clock_rect().width() < wide);
    let narrow = f.shell.clock_rect().width();
    clock_prefs(Prefs { date: false, seconds: true, ..Prefs::default() });
    assert!(f.shell.clock_changed());
    assert!(f.shell.clock_rect().width() > narrow);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    clock_prefs(Prefs::default());
    zone::save(&zone::utc());
}

use super::super::clock::{OtherClock, Prefs};

fn clock_prefs(prefs: Prefs) {
    prefs.save("HKEY_USERS\\.DEFAULT");
}

#[test]
fn the_clocks_calendar_marks_the_public_holidays_once_they_are_turned_on() {
    use crate::win32::clock::{calendar::Date, holidays, zone};
    let mut f = fixture("clock-holidays");
    zone::save(&zone::find("Pacific Standard Time").unwrap());
    // Off by default.
    clock_prefs(Prefs::default());
    assert!(logo(&mut f.shell, 'd', true));
    assert_eq!(f.shell.quick.as_ref().unwrap().snap.clock.holidays, None);
    press(&mut f.shell, Key::Escape);
    // On: the time zone's country's (the US), each day named with its
    // holiday, a year's worth of months.
    clock_prefs(Prefs { holidays: true, ..Prefs::default() });
    assert!(logo(&mut f.shell, 'd', true));
    assert_eq!(f.shell.quick.as_ref().unwrap().snap.clock.holidays.as_deref(), Some("US"));
    let mut marked = 0;
    for _ in 0..12 {
        let quick = f.shell.quick.as_ref().unwrap();
        for item in quick.items() {
            let quick::Id::Clock(super::super::clock::Part::Day(days)) = item.id else { continue };
            let holiday = holidays::on("US", Date::from_days(days));
            if let Some(name) = &holiday {
                assert!(item.name.ends_with(&format!(", {name}")), "{}", item.name);
                marked += 1;
            } else {
                assert_eq!(item.name.matches(", ").count(), 1, "{}", item.name);
            }
        }
        press(&mut f.shell, Key::PageDown);
    }
    assert!(marked >= 11, "{marked}");
    clock_prefs(Prefs::default());
    zone::save(&zone::utc());
}

#[test]
fn the_clock_shows_other_clocks_and_its_calendar_works_by_keys_wheel_and_shift_click() {
    use crate::win32::clock::{calendar::Date, zone};
    let mut f = fixture("clock-panel");
    zone::save(&zone::utc());
    clock_prefs(Prefs { week_numbers: true, clocks: vec![OtherClock { name: "Tokyo".into(), zone: "Tokyo Standard Time".into() }], ..Prefs::default() });
    // The tip: the date, then the other clock, a line each; spoken with
    // commas.
    let tip = f.shell.tray_tip(tray::TrayIcon::Clock);
    let lines: Vec<&str> = tip.lines().collect();
    assert_eq!(lines.len(), 2, "{tip}");
    assert!(lines[1].starts_with("Tokyo: ") && lines[1].ends_with(", 9 hours ahead"), "{tip}");
    f.shell.tray_focus = Some(tray::TrayIcon::Clock);
    assert!(f.shell.spoken().unwrap().contains(", Tokyo: "));
    f.shell.tray_focus = None;
    // Hovering the clock shows the tip in two lines.
    let mut surface = Surface::new(1024, 700, 24);
    let clock = f.shell.clock_rect();
    f.shell.pointer_move(clock.left + 10, clock.top + 5);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    // Win+Alt+D: today, with the keyboard.
    assert!(logo(&mut f.shell, 'd', true));
    let today = Date::of_system(&crate::win32::clock::local_now());
    assert!(f.shell.spoken().unwrap().ends_with(", today"), "{:?}", f.shell.spoken());
    let quick = f.shell.quick.as_ref().unwrap();
    assert!(quick.items().iter().any(|i| i.id == quick::Id::Clock(super::super::clock::Part::Other(0)) && i.state.ends_with("9 hours ahead")));
    assert_eq!(quick.items().iter().filter(|i| matches!(i.id, quick::Id::Clock(super::super::clock::Part::Week(_)))).count(), 6, "week numbers");
    press(&mut f.shell, Key::Right);
    assert!(f.shell.spoken().unwrap().ends_with(", tomorrow"), "{:?}", f.shell.spoken());
    // Page Down: the month after; the wheel up: back.
    press(&mut f.shell, Key::PageDown);
    let title = |shell: &Shell| shell.quick.as_ref().unwrap().calendar.shown;
    assert_eq!(title(&f.shell), today.add_days(1).add_months(1).first_of_month());
    let r = f.shell.quick.as_ref().unwrap().rect;
    assert!(f.shell.wheel(r.left + 30, r.bottom - 120, 1));
    assert_eq!(title(&f.shell), today.add_days(1).first_of_month());
    // Shift+click: a range from the day chosen.
    let target = today.add_days(1).first_of_month();
    let cell = quick_item(&f.shell, quick::Id::Clock(super::super::clock::Part::Day(target.days())));
    f.shell.set_modifiers(Mods { shift: true, ..Mods::default() });
    click(&mut f.shell, center(cell));
    f.shell.set_modifiers(Mods::default());
    assert!(f.shell.quick.as_ref().unwrap().calendar.range().is_some());
    f.shell.paint(&mut surface, Layer::Top, &[]);
    // The link: Date and time settings, the panel closed.
    let link = quick_item(&f.shell, quick::Id::Link(settings::Section::DateTime));
    click(&mut f.shell, center(link));
    assert!(f.shell.quick.is_none());
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::DateTime));
    clock_prefs(Prefs::default());
}

#[test]
fn the_clock_does_not_ask_for_frames_while_a_secure_screen_hides_the_taskbar() {
    use crate::win32::clock;
    let mut f = fixture("clock-secure");
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    f.shell.security_options();
    assert!(f.shell.secure_shown());
    let before = clock::now_us();
    clock::set_now_us(before + 3_600_000_000);
    // The taskbar is not painted under the screen: no frame for the clock,
    // however many steps ask (#1801).
    for _ in 0..100 {
        assert!(!f.shell.clock_changed());
    }
    clock::set_now_us(before);
}
