//! Notices.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Notices (#499) ───────────────────────────────────────────────────────

fn program_notice(name: &str, title: &str) -> notice::Notice {
    notice::Notice::new(notice::App::program(name), title, "Some text")
}

fn banner_titles(shell: &Shell) -> Vec<String> {
    shell.notices().banners.iter().map(|b| b.notice.title.clone()).collect()
}

#[test]
fn a_burst_of_notices_stacks_three_cards_the_rest_wait_and_each_plays_its_sound() {
    let mut f = fixture("notice-burst");
    let now = crate::shell::now();
    for i in 1..=5 {
        f.shell.post_notice(program_notice("TRAYW.EXE", &format!("N{i}")));
    }
    assert!(f.shell.tick_notice(now));
    assert_eq!(banner_titles(&f.shell), ["N1", "N2", "N3"]);
    assert_eq!(f.shell.notify.sounds, 3);
    assert_eq!(f.shell.notices().count(), 5);
    // Stacked above the taskbar, the newest at the bottom, a gap between.
    let rects: Vec<Rect> = f.shell.notices().banners.iter().map(|b| f.shell.banner_rect(b.notice.id).unwrap()).collect();
    assert_eq!(rects[2].bottom, 700 - TASKBAR_HEIGHT - 8);
    assert!(rects[0].bottom < rects[1].top && rects[1].bottom < rects[2].top);
    // The screen reader hears each as it comes.
    assert_eq!(f.shell.notices_spoken()[0], "Notification from TRAYW: N1. Some text");
    // The pointer on the top card keeps it; the others go.
    f.shell.pointer_move(rects[0].left + 20, rects[0].top + 20);
    assert!(f.shell.tick_notice(now + Duration::from_secs(5)));
    assert_eq!(banner_titles(&f.shell), ["N1", "N4", "N5"]);
    // × on it closes it; it stays in the list.
    let close = f.shell.banner_parts().into_iter().find(|i| i.id == banner::Id::Close(f.shell.notices().banners[0].notice.id)).unwrap().rect;
    click(&mut f.shell, center(close));
    assert_eq!(banner_titles(&f.shell), ["N4", "N5"]);
    assert_eq!(f.shell.notices().count(), 5);
    // Painted at 100 % and at 150 %.
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    let desktop = format!("{}\\Control Panel\\Desktop", Token::legacy().hkcu().join("\\"));
    crate::win32::registry::set(&desktop, "LogPixels", 4, &144u32.to_le_bytes());
    let id = f.shell.notices().banners[1].notice.id;
    let big = f.shell.banner_rect(id).unwrap();
    assert_eq!((big.width(), big.bottom, big.right), (panel::Scale(150).px(banner::WIDTH), 700 - TASKBAR_HEIGHT - 12, 1024 - 12));
    f.shell.paint(&mut surface, Layer::Top, &[]);
    crate::win32::registry::delete_value(&desktop, "LogPixels");
}

#[test]
fn do_not_disturb_holds_notices_in_the_list_silently_but_lets_priority_and_alarms_through() {
    let mut f = fixture("notice-dnd");
    let now = crate::shell::now();
    f.shell.set_dnd(true);
    assert!(f.shell.notice_prefs().dnd, "kept");
    f.shell.post_notice(program_notice("TRAYW.EXE", "Held"));
    f.shell.tick_notice(now);
    assert!(f.shell.notices().banners.is_empty());
    assert_eq!((f.shell.notices().count(), f.shell.notify.sounds), (1, 0));
    // An alarm, and a sender the user gave priority, come through.
    f.shell.post_notice(program_notice("CLOCK.EXE", "Alarm").urgent());
    let app = notice::App::program("CHAT.EXE");
    f.shell.set_app_prefs(&app, &notice::AppPrefs { priority: true, ..notice::AppPrefs::default() });
    f.shell.post_notice(program_notice("CHAT.EXE", "From the boss"));
    f.shell.tick_notice(now);
    assert_eq!(banner_titles(&f.shell), ["Alarm", "From the boss"]);
    // Cards waiting when it comes on go no further, but those it lets
    // through.
    f.shell.set_dnd(false);
    for title in ["One", "Two", "Three"] {
        f.shell.post_notice(program_notice("TRAYW.EXE", title));
    }
    f.shell.post_notice(program_notice("CHAT.EXE", "Boss again"));
    f.shell.set_dnd(true);
    f.shell.tick_notice(now);
    assert_eq!(banner_titles(&f.shell), ["Alarm", "From the boss", "Boss again"]);
    assert!(f.shell.notices().waiting.is_empty());
    assert_eq!(f.shell.notices().count(), 7, "the others in the list");
    // The bell says it, in words.
    assert!(f.shell.bell_tip().contains("Do not disturb: On"), "{}", f.shell.bell_tip());
    // Off: notices come again.
    f.shell.set_dnd(false);
    f.shell.post_notice(program_notice("TRAYW.EXE", "Free"));
    f.shell.tick_notice(now + Duration::from_secs(60));
    assert_eq!(banner_titles(&f.shell), ["Free"]);
}

#[test]
fn do_not_disturb_comes_on_by_itself_at_set_hours_and_while_a_program_is_full_screen() {
    let mut f = fixture("notice-dnd-auto");
    let now = crate::shell::now();
    // A program full screen: held.
    f.shell.set_full_screen(true);
    assert_eq!(f.shell.quiet_now(), Some(notice::Quiet::FullScreen));
    f.shell.post_notice(program_notice("TRAYW.EXE", "During the film"));
    f.shell.tick_notice(now);
    assert!(f.shell.notices().banners.is_empty());
    // Turned off by the user while the film goes on: off until it ends.
    f.shell.set_dnd(false);
    assert_eq!(f.shell.quiet_now(), None);
    f.shell.set_full_screen(false);
    f.shell.tick_notice(now);
    f.shell.set_full_screen(true);
    assert_eq!(f.shell.quiet_now(), Some(notice::Quiet::FullScreen), "the next film holds them again");
    // The rule can be turned off.
    let prefs = notice::Prefs { full_screen: false, ..f.shell.notice_prefs() };
    f.shell.set_notice_prefs(&prefs);
    assert_eq!(f.shell.quiet_now(), None);
    // Set hours round now.
    let t = crate::win32::clock::local_now();
    let minute = t.hour * 60 + t.minute;
    let hours = notice::Hours { from: (minute + 1440 - 60) % 1440, to: (minute + 60) % 1440 };
    f.shell.set_notice_prefs(&notice::Prefs { scheduled: true, hours, ..prefs });
    assert_eq!(f.shell.quiet_now(), Some(notice::Quiet::Hours { until: hours.to }));
}

#[test]
fn the_bell_opens_the_centre_by_mouse_and_win_n_and_the_keyboard_uses_and_clears() {
    let mut f = fixture("notice-centre");
    let now = crate::shell::now();
    f.shell.post_notice(program_notice("TRAYW.EXE", "Download done").token(9).action(notice::Action::Program));
    f.shell.post_notice(notice::Notice::new(notice::App::bluetooth(), "Keyboard connected", "").glyph(icons::Builtin::Keyboard).action(notice::Action::Settings(settings::Section::Bluetooth)));
    f.shell.tick_notice(now);
    f.shell.take_notice_events();
    // The bell: right of the clock, inside the notification area.
    let bell = f.shell.bell_rect().expect("the bell");
    let tray = f.shell.tray_rect();
    assert_eq!((bell.right, bell.top, bell.bottom), (tray.right, tray.top, tray.bottom));
    assert_eq!(f.shell.clock_rect().right, bell.left);
    assert_eq!(f.shell.bell_tip(), "2 new notifications");
    // A click opens the centre; the cards go into it.
    click(&mut f.shell, center(bell));
    let centre = f.shell.centre().expect("open").rect;
    assert!(f.shell.notices().banners.is_empty());
    // Seen: the bell counts none as new, though both stay in the list.
    assert_eq!((f.shell.bell_tip().as_str(), f.shell.notices().count()), ("No new notifications", 2));
    assert_eq!(centre.bottom, 700 - TASKBAR_HEIGHT - 8);
    assert!(centre.right <= 1024 - 8);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    // Clicking the program's notice: its program hears it, it leaves.
    let row = f.shell.centre_items().into_iter().find(|i| matches!(i.id, centre::Id::Notice(_)) && i.name.starts_with("Keyboard")).unwrap().rect;
    click(&mut f.shell, (row.left + 6, row.top + 6));
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Bluetooth), "its page opened");
    assert!(f.shell.centre().is_none());
    // Win+N: open, the keyboard in it (the desktop sends the keys to the
    // shell, not to the program in front).
    f.shell.focus_program();
    assert!(!f.shell.wants_keyboard());
    assert!(logo(&mut f.shell, 'n', false));
    assert!(f.shell.centre().is_some());
    assert!(f.shell.wants_keyboard());
    assert_eq!(f.shell.spoken().as_deref(), Some("Clear all, link"));
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Tab);
    assert_eq!(f.shell.spoken().as_deref(), Some("Download done. Some text, button, Now"));
    press(&mut f.shell, Key::Enter);
    // (Its card went into the centre when it opened: timed out, then
    // clicked there.)
    assert_eq!(f.shell.take_notice_events(), [(9, notice::Event::TimedOut), (9, notice::Event::Clicked)]);
    assert_eq!(f.shell.notices().count(), 0);
    // Esc closes; Win+N again closes too.
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.centre().is_none());
    logo(&mut f.shell, 'n', false);
    logo(&mut f.shell, 'n', false);
    assert!(f.shell.centre().is_none());
    // Delete clears; Clear all clears the rest.
    f.shell.post_notice(program_notice("A.EXE", "One"));
    f.shell.post_notice(program_notice("B.EXE", "Two"));
    f.shell.post_notice(program_notice("B.EXE", "Three"));
    logo(&mut f.shell, 'n', false);
    for _ in 0..3 {
        press(&mut f.shell, Key::Tab);
    }
    press(&mut f.shell, Key::Delete);
    assert_eq!(f.shell.notices().count(), 2);
    let clear_all = f.shell.centre_items().into_iter().find(|i| i.id == centre::Id::ClearAll).unwrap().rect;
    click(&mut f.shell, center(clear_all));
    assert_eq!(f.shell.notices().count(), 0);
    // A click elsewhere closes it; one panel at a time.
    click(&mut f.shell, (300, 300));
    assert!(f.shell.centre().is_none());
    logo(&mut f.shell, 'n', false);
    logo(&mut f.shell, 'a', false);
    assert!(f.shell.centre().is_none() && f.shell.quick.is_some());
}

#[test]
fn win_shift_v_moves_the_keyboard_to_the_cards_without_taking_it_before() {
    let mut f = fixture("notice-keys");
    let now = crate::shell::now();
    f.shell.post_notice(program_notice("TRAYW.EXE", "First").choice("Open", notice::Action::Settings(settings::Section::Sound)));
    f.shell.tick_notice(now);
    // A card never takes the keyboard: keys go where they went (to the
    // program in front).
    f.shell.focus_program();
    assert!(!f.shell.notify.has_keyboard() && !f.shell.wants_keyboard());
    assert!(f.shell.key(Key::Char('v'), Mods { logo: true, shift: true, ..Mods::default() }));
    assert!(f.shell.notify.has_keyboard() && f.shell.wants_keyboard());
    assert_eq!(f.shell.spoken().as_deref(), Some("TRAYW: First. Some text, button, notification"));
    // Held while the keyboard is on it.
    assert!(!f.shell.tick_notice(now + Duration::from_secs(60)));
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Tab);
    assert_eq!(f.shell.spoken().as_deref(), Some("Open, button"));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Sound));
    assert!(!f.shell.notify.has_keyboard(), "no cards left");
    // Esc gives the keyboard back; the card goes in its time.
    f.shell.post_notice(program_notice("TRAYW.EXE", "Second"));
    f.shell.tick_notice(now);
    f.shell.key(Key::Char('V'), Mods { logo: true, shift: true, ..Mods::default() });
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.notify.has_keyboard());
    assert!(f.shell.tick_notice(now + Duration::from_secs(60)));
    // Delete closes the card it is on.
    f.shell.post_notice(program_notice("TRAYW.EXE", "Third"));
    f.shell.tick_notice(now);
    f.shell.key(Key::Char('v'), Mods { logo: true, shift: true, ..Mods::default() });
    press(&mut f.shell, Key::Delete);
    assert!(f.shell.notices().banners.is_empty());
}

#[test]
fn the_list_survives_a_restart_and_each_user_has_their_own_choices() {
    let mut f = fixture("notice-keep");
    f.shell.post_notice(program_notice("TRAYW.EXE", "Kept"));
    f.shell.post_notice(updates::Toast::new("Updates are ready", "OTW 0.9.0.").notice());
    f.shell.tick_notice(crate::shell::now());
    // Another shell on the same drive (a restart): the list is back.
    let volume = f.shell.volume.clone();
    let mut again = Shell::new(volume, Vec::new());
    again.set_screen(1024, 700);
    again.tick_notice(crate::shell::now());
    let titles: Vec<String> = again.notices().list.iter().map(|n| n.title.clone()).collect();
    assert_eq!(titles, ["Updates are ready", "Kept"]);
    assert_eq!(again.notices().list[0].action, notice::Action::Settings(settings::Section::Updates));
    assert!(again.notices().banners.is_empty(), "no cards again for what came before");
    // Kept where Windows keeps them.
    let hkcu = Token::legacy().hkcu().join("\\");
    again.set_app_prefs(&notice::App::program("TRAYW.EXE"), &notice::AppPrefs { enabled: false, ..notice::AppPrefs::default() });
    let key = format!("{hkcu}\\{}\\trayw.exe", notifications::APPS_KEY);
    assert_eq!(crate::win32::registry::query(&key, "Enabled").map(|(_, d)| d), Some(0u32.to_le_bytes().to_vec()));
    again.set_notice_prefs(&notice::Prefs { seconds: 30, on: true, ..notice::Prefs::default() });
    let duration = format!("{hkcu}\\{}", notifications::ACCESSIBILITY_KEY);
    assert_eq!(crate::win32::registry::query(&duration, "MessageDuration").map(|(_, d)| d), Some(30u32.to_le_bytes().to_vec()));
    // Turned off: its notices come no more.
    assert_eq!(again.post_notice(program_notice("TRAYW.EXE", "Not shown")), 0);
    // "Show notifications for" makes cards stay longer.
    let now = crate::shell::now();
    again.post_notice(program_notice("OTHER.EXE", "Long"));
    again.tick_notice(now);
    assert!(!again.tick_notice(now + Duration::from_secs(29)));
    assert!(again.tick_notice(now + Duration::from_secs(30)));
}

#[test]
fn the_notifications_page_lists_the_senders_and_changes_their_choices() {
    let mut f = fixture("notice-settings");
    f.shell.post_notice(program_notice("TRAYW.EXE", "Hi"));
    // The bell's right button opens the page.
    let bell = f.shell.bell_rect().unwrap();
    right_click(&mut f.shell, center(bell));
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Notifications));
    let page = f.shell.settings().unwrap().notifications.as_ref().expect("the page");
    let names: Vec<&str> = page.apps.iter().map(|(a, _)| a.name.as_str()).collect();
    assert_eq!(names, ["OTW updates", "Bluetooth", "Network", "Screenshots", "TRAYW"]);
    // TRAYW's cards off: its notices go to the list only.
    let chip = page.items().into_iter().find(|i| i.id == notify_page::Id::AppBanners(4)).unwrap().rect;
    click(&mut f.shell, center(chip));
    assert!(!f.shell.app_prefs("trayw.exe").banners);
    f.shell.post_notice(program_notice("TRAYW.EXE", "Quiet"));
    f.shell.tick_notice(crate::shell::now());
    assert!(!banner_titles(&f.shell).contains(&"Quiet".to_string()));
    // Do not disturb from the page shows on the bell's tip.
    let dnd = f.shell.settings().unwrap().notifications.as_ref().unwrap().items().into_iter().find(|i| i.id == notify_page::Id::Dnd).unwrap().rect;
    click(&mut f.shell, center(dnd));
    assert!(f.shell.notice_prefs().dnd);
    f.shell.tick_notice(crate::shell::now());
    assert!(f.shell.bell_tip().contains("Do not disturb"));
    // ms-settings:notifications names the page.
    assert_eq!(settings::section_of_page("notifications").0, Some(settings::Section::Notifications));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Foreground, &[]);
    f.shell.paint(&mut surface, Layer::Top, &[]);
}
