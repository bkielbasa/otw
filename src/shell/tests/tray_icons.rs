//! Programs' notification-area icons and the overflow behind ^.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Programs' notification-area icons (#556) ──────────────────────────────

fn program_icon(tip: &str, own_tip: bool) -> TrayItem {
    TrayItem { icon: None, tip: tip.into(), own_tip, ..TrayItem::default() }
}

#[test]
fn the_keyboard_on_a_programs_icon_is_its_key_select_and_context_menu() {
    let mut f = fixture("tray-program-keys");
    f.shell.set_tray(vec![program_icon("Player", false), program_icon("Chat", false)]);
    let second = center(f.shell.tray_icon_rect(1));
    // NIM_SETFOCUS (or Win+B and the arrows): the keyboard on the icon.
    assert!(f.shell.focus_program_icon(1));
    assert!(f.shell.wants_keyboard());
    assert_eq!(f.shell.spoken().as_deref(), Some("Chat, notification area icon"));
    // Enter: its program's NIN_KEYSELECT, at the icon; the keyboard goes
    // to the program (its menu).
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_tray_events(), [(1, TrayEvent::KeySelect, second)]);
    assert_eq!(f.shell.tray_focus, None);
    // Space too; the menu key and Shift+F10: WM_CONTEXTMENU.
    f.shell.focus_program_icon(0);
    press(&mut f.shell, Key::Char(' '));
    f.shell.focus_program_icon(0);
    press(&mut f.shell, Key::Apps);
    f.shell.focus_program_icon(0);
    f.shell.key(Key::F10, Mods { shift: true, ..Mods::default() });
    let first = center(f.shell.tray_icon_rect(0));
    assert_eq!(f.shell.take_tray_events(), [(0, TrayEvent::KeySelect, first), (0, TrayEvent::ContextKey, first), (0, TrayEvent::ContextKey, first)]);
    // F10 alone is not the menu key.
    f.shell.focus_program_icon(0);
    press(&mut f.shell, Key::F10);
    assert!(f.shell.take_tray_events().is_empty());
    // Win+B reaches the programs' icons with the arrows.
    press(&mut f.shell, Key::Escape);
    logo(&mut f.shell, 'b', false);
    press(&mut f.shell, Key::End);
    press(&mut f.shell, Key::Left);
    press(&mut f.shell, Key::Left);
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Program(1)));
    // An icon that went: no focus on it.
    f.shell.set_tray(vec![program_icon("Player", false)]);
    assert_eq!(f.shell.tray_focus, None);
    assert!(!f.shell.focus_program_icon(1));
}

#[test]
fn the_pointer_over_a_programs_icon_moves_and_opens_its_own_popup() {
    let mut f = fixture("tray-program-hover");
    f.shell.set_tray(vec![program_icon("Shell's tip", false), program_icon("Own tip", true)]);
    let (a, b) = (center(f.shell.tray_icon_rect(0)), center(f.shell.tray_icon_rect(1)));
    // Over the first: WM_MOUSEMOVE only (the shell shows its tip).
    f.shell.pointer_move(a.0, a.1);
    assert_eq!(f.shell.take_tray_events(), [(0, TrayEvent::Move, a)]);
    // Onto the one that draws its own: NIN_POPUPOPEN, then the move.
    f.shell.pointer_move(b.0, b.1);
    assert_eq!(f.shell.take_tray_events(), [(1, TrayEvent::PopupOpen, b), (1, TrayEvent::Move, b)]);
    // ... and no tip of the shell's over it.
    // (Sampled below the tip's text line: the box's own colour.)
    let tray = f.shell.tray_rect();
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert_ne!(surface.get(b.0, tray.top - 10), Some(theme::raised()), "no tooltip");
    // Off it: NIN_POPUPCLOSE.
    f.shell.pointer_move(300, 300);
    assert_eq!(f.shell.take_tray_events(), [(1, TrayEvent::PopupClose, (300, 300))]);
    // Over the first again: its tip is the shell's.
    f.shell.pointer_move(a.0, a.1);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert_eq!(surface.get(a.0, tray.top - 10), Some(theme::raised()), "tooltip");
    // Clicked, its tip goes (the program's menu shows instead) until the
    // pointer leaves the icon.
    f.shell.pointer_down(a.0, a.1, Button::Right, false, &[]);
    f.shell.pointer_up(a.0, a.1, Button::Right, false);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert_ne!(surface.get(a.0, tray.top - 10), Some(theme::raised()), "no tooltip after the click");
    f.shell.pointer_move(300, 300);
    f.shell.pointer_move(a.0, a.1);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert_eq!(surface.get(a.0, tray.top - 10), Some(theme::raised()), "back once the pointer came again");
}

#[test]
fn a_programs_notice_shows_and_says_how_it_ended() {
    use std::time::Duration;
    let mut f = fixture("tray-notice");
    let now = crate::shell::now();
    let balloon = |token: u64, title: &str, text: &str| notifications::balloon_notice("CHAT.EXE", token, title, text, 0, None);
    f.shell.show_notice(balloon(1, "Download done", "file.zip is ready"), None);
    // Shown at the next tick, painted above the taskbar.
    assert!(f.shell.tick_notice(now));
    assert_eq!(f.shell.take_notice_events(), [(1, notice::Event::Shown)]);
    let id = f.shell.notices().banners[0].notice.id;
    let rect = f.shell.banner_rect(id).unwrap();
    assert_eq!(rect.bottom, 700 - TASKBAR_HEIGHT - 8);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert_eq!(surface.get(rect.left + 30, rect.bottom - 4), Some(theme::surface()));
    // A click on it: clicked.
    let outcome = f.shell.pointer_down(rect.left + 100, rect.top + 40, Button::Left, false, &[]);
    assert_eq!(outcome, PointerOutcome::Handled);
    assert_eq!(f.shell.take_notice_events(), [(1, notice::Event::Clicked)]);
    assert!(f.shell.notices().banners.is_empty());
    // Its time up: timed out; the right button dismisses one the same way.
    f.shell.show_notice(balloon(2, "", "Text only"), None);
    f.shell.tick_notice(now);
    assert!(!f.shell.tick_notice(now + Duration::from_secs(notice::DEFAULT_SECONDS - 1)));
    assert!(f.shell.tick_notice(now + Duration::from_secs(notice::DEFAULT_SECONDS)));
    assert_eq!(f.shell.take_notice_events(), [(2, notice::Event::Shown), (2, notice::Event::TimedOut)]);
    f.shell.show_notice(balloon(3, "", "Right"), None);
    f.shell.tick_notice(now);
    f.shell.pointer_down(rect.left + 100, rect.top + 30, Button::Right, false, &[]);
    assert_eq!(f.shell.take_notice_events(), [(3, notice::Event::Shown), (3, notice::Event::Closed)]);
    // A newer one of its icon replaces it on the screen; taken back, it is
    // hidden.
    f.shell.show_notice(balloon(4, "", "Four"), None);
    f.shell.show_notice(balloon(5, "", "Five"), Some(4));
    assert!(f.shell.hide_notice(5));
    assert_eq!(f.shell.take_notice_events(), [(4, notice::Event::Hidden), (5, notice::Event::Hidden), (5, notice::Event::Forgotten)]);
    // Those that timed out and the replaced one are in the list to read.
    let titles: Vec<String> = f.shell.notices().list.iter().map(|n| n.lines().0.to_owned()).collect();
    assert_eq!(titles, ["Four", "Right", "Text only"]);
}

#[test]
fn the_program_icons_slots_say_where_each_icon_is_and_a_new_one_goes_beside_the_clock() {
    let mut f = fixture("tray-program-slots");
    for count in 0..4 {
        let slots = f.shell.program_icon_slots();
        // Where the taskbar shows each of `count` icons.
        let shown = f.shell.program_icon_rects();
        assert_eq!(shown, (0..count).map(|i| slots.rect(i, count)).collect::<Vec<_>>(), "{count} icons");
        // One more: last, where the slots said it would be (#564).
        f.shell.set_tray((0..=count).map(|i| program_icon(&format!("{i}"), false)).collect());
        assert_eq!(f.shell.program_icon_rects().last(), Some(&slots.rect(count, count + 1)), "the icon after {count}");
        assert_eq!(f.shell.program_icon_slots(), slots, "the last slot stays beside the clock");
        // The clock, then the bell (#499), right of the last slot.
        let bell = f.shell.bell_rect().expect("the bell");
        assert!(slots.rect(count, count + 1).right <= f.shell.clock_rect().left && f.shell.clock_rect().right <= bell.left, "{count} icons");
    }
}

/// The tests of the bridge publish where the icons are (one list for
/// the process): one at a time.
pub(super) static TRAY_PLACED: ::std::sync::Mutex<()> = ::std::sync::Mutex::new(());

#[test]
fn the_bridge_gathers_programs_icons_and_routes_what_the_user_does_back() {
    use crate::win32::notifyicon::{self, Balloon, TrayIcon, TrayInput};
    use tray_bridge::{Bridge, Delivery, Owner};
    let _placed = TRAY_PLACED.lock().unwrap_or_else(::std::sync::PoisonError::into_inner);
    let mut f = fixture("tray-bridge");
    let mut player = crate::win32::GuiState::default();
    player.tray.push(TrayIcon { hwnd: 0x100, id: 1, callback: 0x8001, tip: "Player".into(), ..TrayIcon::default() });
    player.tray.push(TrayIcon { hwnd: 0x100, id: 2, tip: "Hidden".into(), hidden: true, ..TrayIcon::default() });
    let mut chat = crate::win32::GuiState::default();
    chat.tray.push(TrayIcon { hwnd: 0x200, id: 7, callback: 0x8002, version: 4, tip: "Chat".into(), guid: Some([9; 16]), ..TrayIcon::default() });
    chat.tray_requests.balloons.push(Balloon { hwnd: 0x200, id: 7, title: "New message".into(), text: "Hi".into(), flags: 0 });
    chat.tray_requests.focus = Some((0x200, 7));
    let mut bridge = Bridge::default();
    let programs = vec![(10, 0), (20, 3)];
    assert!(bridge.stale(&programs));
    bridge.begin(programs.clone());
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    bridge.add(20, "CHAT.EXE", &mut chat, 0x2000, "");
    bridge.finish(&mut f.shell);
    assert!(!bridge.stale(&programs));
    // Shown: both, not the hidden one; the chat's own tip; its balloon a
    // notice; the keyboard on its icon (NIM_SETFOCUS).
    assert_eq!(f.shell.tray.iter().map(|t| (t.tip.as_str(), t.own_tip)).collect::<Vec<_>>(), [("Player", false), ("Chat", true)]);
    let chat_owner = Owner { program: 20, pid: 0x2000, hwnd: 0x200, id: 7 };
    assert_eq!(bridge.owner(1), Some(chat_owner));
    let waiting = |shell: &Shell| shell.notices().waiting.back().map(|(n, ..)| (n.app.name.clone(), n.text.clone()));
    assert_eq!(waiting(&f.shell), Some(("CHAT".to_string(), "Hi".to_string())));
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Program(1)));
    assert!(chat.take_tray_requests() == notifyicon::Requests::default(), "taken");
    // Where they are, for Shell_NotifyIconGetRect (by GUID too).
    let rect = f.shell.tray_icon_rect(1);
    assert_eq!(notifyicon::placed(0x2000, 0x200, 7, None), Some(rect));
    assert_eq!(notifyicon::placed(0x2000, 0, 0, Some([9; 16])), Some(rect));
    // A right click on the player's icon: for its program, by the user.
    let at = center(f.shell.tray_icon_rect(0));
    let up = bridge.click(0, TrayEvent::Up(Button::Right), at).unwrap();
    assert_eq!(up, Delivery { owner: Owner { program: 10, pid: 0x1000, hwnd: 0x100, id: 1 }, input: TrayInput::Mouse(0x205), at, user: true, keyboard: false });
    assert!(bridge.click(5, TrayEvent::Up(Button::Left), at).is_none());
    // Enter on the chat's icon, and the notice shown then clicked.
    press(&mut f.shell, Key::Enter);
    f.shell.tick_notice(crate::shell::now());
    let rect = f.shell.banner_rect(f.shell.notices().banners[0].notice.id).unwrap();
    f.shell.pointer_down(rect.left + 100, rect.top + 40, Button::Left, false, &[]);
    let delivered: Vec<(TrayInput, bool, bool)> = bridge.take(&mut f.shell).into_iter().map(|d| (d.input, d.user, d.keyboard)).collect();
    assert_eq!(delivered, [(TrayInput::KeySelect, true, true), (TrayInput::BalloonShow, false, false), (TrayInput::BalloonClick, true, false)]);
    // The player (version 0) gets WM_RBUTTONUP.
    for d in [up] {
        assert!(player.tray_input(d.owner.hwnd, d.owner.id, d.input, d.at));
    }
    assert_eq!(player.queue.iter().map(|m| m.lparam).collect::<Vec<_>>(), [0x205]);
    // A balloon taken back hides its notice; a program that ended takes
    // its icons and notice with it.
    chat.tray_requests.balloons.push(Balloon { hwnd: 0x200, id: 7, text: "Again".into(), ..Balloon::default() });
    bridge.begin(vec![(10, 0), (20, 4)]);
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    bridge.add(20, "CHAT.EXE", &mut chat, 0x2000, "");
    bridge.finish(&mut f.shell);
    assert_eq!(waiting(&f.shell).map(|(_, t)| t), Some("Again".to_string()));
    let _ = f.shell.take_notice_events();
    bridge.begin(vec![(10, 0)]);
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    bridge.finish(&mut f.shell);
    assert_eq!(f.shell.tray.len(), 1);
    assert!(f.shell.notices().waiting.is_empty() && f.shell.notices().banners.is_empty());
    assert_eq!(f.shell.notices().list[0].text, "Again", "kept to read");
    let hidden: Vec<(Owner, TrayInput)> = bridge.take(&mut f.shell).into_iter().map(|d| (d.owner, d.input)).collect();
    assert_eq!(hidden, [(chat_owner, TrayInput::BalloonHide)]);
    notifyicon::publish(Vec::new(), None, 0, &[]);
}

#[test]
fn the_bridge_shows_a_programs_toasts_and_hands_what_the_user_does_back() {
    // #584: a WinRT toast is a notice from its AppUserModelID (named by
    // its program); its buttons, a click, the user closing it and its
    // time running out go back as Activated and Dismissed; one of the same
    // tag replaces it silently; Hide and the history take it back.
    use crate::win32::notifyicon;
    use crate::win32::toasts::{self, Activation, Event, Request, Toast};
    use tray_bridge::{Bridge, ToastDelivery};
    let _placed = TRAY_PLACED.lock().unwrap_or_else(::std::sync::PoisonError::into_inner);
    let mut f = fixture("tray-toasts");
    let mut chat = crate::win32::GuiState::default();
    let action = |label: &str, arguments: &str, activation| toasts::Action { label: label.into(), arguments: arguments.into(), activation };
    let toast = Toast {
        key: 0x40,
        app_id: "Chat.App".into(),
        title: "New message".into(),
        lines: vec!["Hi".into(), "there".into()],
        launch: "open".into(),
        actions: vec![action("Reply", "reply", Activation::Foreground), action("Web", "https://example.com/", Activation::Protocol)],
        tag: "m1".into(),
        ..Toast::default()
    };
    let mut bridge = Bridge::default();
    let step = |bridge: &mut Bridge, shell: &mut Shell, chat: &mut crate::win32::GuiState| {
        bridge.begin(vec![(20, chat.tray_generation())]);
        bridge.add(20, "CHAT.EXE", chat, 0x2000, "");
        bridge.finish(shell);
        shell.tick_notice(crate::shell::now());
    };
    chat.toast_request(Request::Show(toast.clone()));
    step(&mut bridge, &mut f.shell, &mut chat);
    let card = f.shell.notices().banners[0].notice.clone();
    assert_eq!((card.app.id.as_str(), card.app.name.as_str(), card.title.as_str(), card.text.as_str()), ("Chat.App", "CHAT", "New message", "Hi\nthere"));
    assert_eq!(card.choices.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["Reply", "Web"]);
    // Showing is not heard.
    assert!(bridge.take(&mut f.shell).is_empty() && bridge.take_toast_events().is_empty());
    // Its first button: Activated with the button's arguments.
    let reply = f.shell.banner_parts().into_iter().find(|i| i.id == banner::Id::Choice(card.id, 0)).unwrap().rect;
    let (x, y) = center(reply);
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    assert!(bridge.take(&mut f.shell).is_empty(), "no icon input");
    let activated = ToastDelivery { program: 20, pid: 0x2000, event: Event::Activated(0x40, "reply".into()) };
    assert_eq!(bridge.take_toast_events(), [activated]);
    assert_eq!(f.shell.notices().count(), 0, "used: out of the list");
    // Another, clicked: its launch arguments. One of its tag after it
    // replaces it, silently.
    chat.toast_request(Request::Show(Toast { key: 0x41, ..toast.clone() }));
    step(&mut bridge, &mut f.shell, &mut chat);
    chat.toast_request(Request::Show(Toast { key: 0x42, title: "Newer".into(), ..toast.clone() }));
    step(&mut bridge, &mut f.shell, &mut chat);
    assert_eq!(f.shell.notices().list.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(), ["Newer"]);
    bridge.take(&mut f.shell);
    assert!(bridge.take_toast_events().is_empty(), "nothing heard of the replaced one");
    let id = f.shell.notices().banners[0].notice.id;
    let (x, y) = center(f.shell.banner_rect(id).unwrap());
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    bridge.take(&mut f.shell);
    assert_eq!(bridge.take_toast_events(), [ToastDelivery { program: 20, pid: 0x2000, event: Event::Activated(0x42, "open".into()) }]);
    // Closed by the user (the right button): UserCanceled; its time up:
    // TimedOut.
    chat.toast_request(Request::Show(Toast { key: 0x43, tag: String::new(), ..toast.clone() }));
    step(&mut bridge, &mut f.shell, &mut chat);
    let id = f.shell.notices().banners[0].notice.id;
    let (x, y) = center(f.shell.banner_rect(id).unwrap());
    f.shell.pointer_down(x, y, Button::Right, false, &[]);
    bridge.take(&mut f.shell);
    assert_eq!(bridge.take_toast_events(), [ToastDelivery { program: 20, pid: 0x2000, event: Event::Dismissed(0x43, toasts::USER_CANCELED) }]);
    chat.toast_request(Request::Show(Toast { key: 0x44, tag: String::new(), long: true, ..toast.clone() }));
    step(&mut bridge, &mut f.shell, &mut chat);
    let now = crate::shell::now();
    f.shell.tick_notice(now);
    assert!(!f.shell.tick_notice(now + Duration::from_secs(toasts::LONG_SECONDS - 1)), "long: 25 seconds");
    f.shell.tick_notice(now + Duration::from_secs(toasts::LONG_SECONDS));
    bridge.take(&mut f.shell);
    assert_eq!(bridge.take_toast_events(), [ToastDelivery { program: 20, pid: 0x2000, event: Event::Dismissed(0x44, toasts::TIMED_OUT) }]);
    // Both are in the list; Hide takes one back, the history the other
    // (nothing heard: the program heard its Hide itself).
    assert_eq!(f.shell.notices().count(), 2);
    chat.toast_request(Request::Hide(0x43));
    chat.toast_request(Request::Remove { app_id: "Chat.App".into(), tag: None, group: None });
    step(&mut bridge, &mut f.shell, &mut chat);
    assert_eq!(f.shell.notices().count(), 0);
    bridge.take(&mut f.shell);
    assert!(bridge.take_toast_events().is_empty());
    // SuppressPopup: into the list, no card.
    chat.toast_request(Request::Show(Toast { key: 0x45, suppress_popup: true, ..toast.clone() }));
    step(&mut bridge, &mut f.shell, &mut chat);
    assert!(f.shell.notices().banners.is_empty() && f.shell.notices().waiting.is_empty());
    assert_eq!(f.shell.notices().count(), 1);
    // An ExpirationTime ahead (#1016): there until then, then gone from
    // the list, its program told nothing (measured, exp1016.cpp).
    let soon = crate::win32::clock::now_us() + 3_600_000_000;
    chat.toast_request(Request::Show(Toast { key: 0x46, tag: "exp".into(), suppress_popup: true, expires_us: soon, ..toast.clone() }));
    step(&mut bridge, &mut f.shell, &mut chat);
    assert_eq!(f.shell.notices().count(), 2);
    assert!(!f.shell.expire_notices(soon - 1));
    assert_eq!(f.shell.notices().count(), 2);
    assert!(f.shell.expire_notices(soon));
    assert_eq!(f.shell.notices().count(), 1);
    // The clock past it as the notices tick (the step's own tick may
    // already take it).
    chat.toast_request(Request::Show(Toast { key: 0x47, tag: "past".into(), suppress_popup: true, expires_us: 1, ..toast }));
    step(&mut bridge, &mut f.shell, &mut chat);
    f.shell.tick_notice(now + Duration::from_secs(60));
    assert_eq!(f.shell.notices().count(), 1);
    bridge.take(&mut f.shell);
    // (A card's timing out is heard as on Windows, which the probe saw
    // too; the expiry itself is not.)
    let heard = bridge.take_toast_events();
    assert!(heard.iter().all(|d| matches!(d.event, Event::Dismissed(_, toasts::TIMED_OUT))), "{heard:?}");
    notifyicon::publish(Vec::new(), None, 0, &[]);
}

#[test]
fn a_programs_toast_shows_its_pictures_from_its_files() {
    // #1015: the app logo is the card's icon (a circle when asked), the
    // hero (else the inline picture) is under the text; a picture that
    // is not there leaves the toast as it is, without it (Windows shows
    // such a toast too: pic1015.cpp).
    use crate::win32::notifyicon;
    use crate::win32::toasts::{Request, Toast};
    use tray_bridge::Bridge;
    let _placed = TRAY_PLACED.lock().unwrap_or_else(::std::sync::PoisonError::into_inner);
    let mut f = fixture("tray-toast-pictures");
    picture_file(&f, "Pics/logo.png", 64, 64, 0x2040C0);
    picture_file(&f, "Pics/hero.bmp", 400, 200, 0x80FF00);
    picture_file(&f, "Pics/inline.png", 30, 20, 0x0000FF);
    let mut chat = crate::win32::GuiState::default();
    let mut bridge = Bridge::default();
    let mut show = |shell: &mut Shell, toast: Toast| {
        chat.toast_request(Request::Show(toast));
        bridge.begin(vec![(20, chat.tray_generation())]);
        bridge.add(20, "CHAT.EXE", &mut chat, 0x2000, "");
        bridge.finish(shell);
        shell.notices().list.first().cloned().unwrap()
    };
    let toast = Toast { key: 1, app_id: "Chat.App".into(), title: "Hi".into(), logo: "file:///C:/Pics/logo.png".into(), hero: "C:\\Pics\\hero.bmp".into(), inline: "file:///C:/Pics/inline.png".into(), ..Toast::default() };
    let n = show(&mut f.shell, toast.clone());
    let icon = n.icon.expect("the logo");
    assert_eq!((icon.width, icon.height, icon.pixels[0]), (48, 48, Some(0x2040C0)));
    let picture = n.picture.expect("the hero");
    assert_eq!((picture.width, picture.height, picture.pixels[0]), (300, 150, Some(0x80FF00)), "the hero, twice as wide as tall");
    // Round; no hero there: the inline picture.
    let n = show(&mut f.shell, Toast { key: 2, logo_circle: true, hero: "file:///C:/Pics/gone.png".into(), ..toast.clone() });
    assert_eq!(n.icon.unwrap().pixels[0], None, "a circle's corner");
    assert_eq!(n.picture.map(|p| (p.width, p.height, p.pixels[0])), Some((30, 20, Some(0x0000FF))));
    // Nothing a program without a package can use: none, the toast shown.
    let n = show(&mut f.shell, Toast { key: 3, logo: "ms-appx:///logo.png".into(), hero: "https://example.com/a.png".into(), inline: "Pics/inline.png".into(), ..toast });
    assert_eq!((n.title.as_str(), n.icon.is_none(), n.picture.is_none()), ("Hi", true, true));
    notifyicon::publish(Vec::new(), None, 0, &[]);
}

#[test]
fn the_bridge_keeps_a_busy_programs_icons_and_what_is_for_them_until_it_gives_its_lock_up() {
    use crate::win32::notifyicon::{self, TrayIcon, TrayInput};
    use tray_bridge::{Bridge, Delivery, Owner};
    let _placed = TRAY_PLACED.lock().unwrap_or_else(::std::sync::PoisonError::into_inner);
    let mut f = fixture("tray-bridge-busy");
    let mut player = crate::win32::GuiState::default();
    player.tray.push(TrayIcon { hwnd: 0x100, id: 1, callback: 0x8001, tip: "Player".into(), ..TrayIcon::default() });
    let mut chat = crate::win32::GuiState::default();
    chat.tray.push(TrayIcon { hwnd: 0x200, id: 7, callback: 0x8002, tip: "Chat".into(), guid: Some([9; 16]), ..TrayIcon::default() });
    let mut bridge = Bridge::default();
    bridge.begin(vec![(10, 0), (20, 0)]);
    assert!(!bridge.announce(10, false));
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    bridge.add(20, "CHAT.EXE", &mut chat, 0x2000, "");
    bridge.finish(&mut f.shell);
    // The chat changed its icons while its lock is busy, and someone came
    // to the desktop (TaskbarCreated due): its icons stay as they were,
    // the player hears it now, the chat later.
    let programs = vec![(10, 0), (20, 1)];
    assert!(bridge.stale(&programs));
    assert_eq!(bridge.waiting_on(&programs), None, "the chat's change is news");
    bridge.begin(programs.clone());
    assert!(bridge.announce(10, true));
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    bridge.busy(20, 0x2000, true);
    bridge.finish(&mut f.shell);
    assert_eq!(f.shell.tray.iter().map(|t| t.tip.as_str()).collect::<Vec<_>>(), ["Player", "Chat"]);
    let chat_owner = Owner { program: 20, pid: 0x2000, hwnd: 0x200, id: 7 };
    assert_eq!(bridge.owner(1), Some(chat_owner));
    assert_eq!(notifyicon::placed(0x2000, 0, 0, Some([9; 16])), Some(f.shell.tray_icon_rect(1)), "its GUID kept");
    // Stale while the chat is busy, but only for it: gathered again once
    // it gives its lock up; and then it hears TaskbarCreated.
    assert!(bridge.stale(&programs));
    assert_eq!(bridge.waiting_on(&programs), Some(vec![20]));
    assert_eq!(bridge.waiting_on(&[(10, 1), (20, 1)]), None, "the player's change is news");
    bridge.begin(programs.clone());
    assert!(!bridge.announce(10, false));
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    assert!(bridge.announce(20, false), "owed from before");
    bridge.add(20, "CHAT.EXE", &mut chat, 0x2000, "");
    bridge.finish(&mut f.shell);
    assert!(!bridge.stale(&programs));
    assert!(!bridge.announce(20, false), "told once");
    // Input for its icon while busy waits, in order; a move after a move
    // replaces it; the keyboard went to it already.
    let at = (1, 2);
    let d = |input, keyboard| Delivery { owner: chat_owner, input, at, user: true, keyboard };
    assert!(!bridge.owes(20));
    bridge.owe(d(TrayInput::Mouse(0x200), false));
    bridge.owe(d(TrayInput::Mouse(0x200), false));
    bridge.owe(d(TrayInput::KeySelect, true));
    bridge.owe(d(TrayInput::Mouse(0x200), false));
    assert!(bridge.owes(20) && !bridge.owes(10));
    let owed: Vec<(TrayInput, bool)> = bridge.take_owed().into_iter().map(|d| (d.input, d.keyboard)).collect();
    assert_eq!(owed, [(TrayInput::Mouse(0x200), false), (TrayInput::KeySelect, false), (TrayInput::Mouse(0x200), false)]);
    assert!(!bridge.owes(20));
    // A program that ended takes what waited for it.
    bridge.owe(d(TrayInput::KeySelect, false));
    bridge.begin(vec![(10, 0), (20, 2)]);
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    bridge.busy(20, 0x2000, true);
    bridge.finish(&mut f.shell);
    bridge.begin(vec![(10, 0)]);
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    bridge.finish(&mut f.shell);
    assert!(!bridge.owes(20));
    assert!(!bridge.stale(&[(10, 0)]), "nothing owed to a program that is gone");
    notifyicon::publish(Vec::new(), None, 0, &[]);
}

// ── The overflow: programs' icons behind ^ (#500) ─────────────────────────

/// A program's icon its executable and `uID` tell apart (as TRAYW.EXE's
/// copies, one id each).
fn trayw_icon(id: u32, own_tip: bool) -> TrayItem {
    TrayItem { tip: format!("OTW tray test {id}"), own_tip, exe: "C:\\TRAYW.EXE".into(), id, ..TrayItem::default() }
}

/// The user's kept choice for TRAYW.EXE's icon `id`: IsPromoted, if kept.
fn promoted_kept(shell: &Shell, id: u32) -> Option<u32> {
    let who = notify_settings::Identity::new("C:\\TRAYW.EXE", id, None).unwrap();
    let key = format!("{}\\{}\\{}", shell.user_key(), notify_settings::KEY, who.key_name());
    let (_, data) = crate::win32::registry::query(&key, "IsPromoted")?;
    Some(u32::from_le_bytes(data[..4].try_into().unwrap()))
}

#[test]
fn new_programs_icons_go_behind_the_chevron_and_work_there_as_on_the_taskbar() {
    let mut f = fixture("overflow-grid");
    let width = f.shell.tray_rect().width();
    f.shell.set_tray(vec![trayw_icon(1, false), trayw_icon(2, true), trayw_icon(3, false)]);
    // Behind ^, which shows first in the notification area; the taskbar
    // gives them no slot; each kept, not promoted.
    let chevron = f.shell.chevron_rect().expect("^ shows");
    assert_eq!(f.shell.tray_icons().first(), Some(&(tray::TrayIcon::Chevron, chevron)));
    assert_eq!(f.shell.tray_rect().width(), width + TRAY_SLOT, "one slot, for ^");
    assert_eq!(f.shell.bar_count(), 0);
    assert_eq!((1..=3).map(|id| promoted_kept(&f.shell, id)).collect::<Vec<_>>(), [Some(0); 3]);
    // Where they are (Shell_NotifyIconGetRect): at ^ while it is closed.
    assert_eq!(f.shell.program_icon_rects(), vec![chevron; 3]);
    let _ = f.shell.take_program_icons_moved();
    // ^'s tip; a click opens the grid above it, the icons in a row.
    f.shell.pointer_move(center(chevron).0, center(chevron).1);
    assert_eq!(f.shell.hover_target(), Some(overflow::HOVER));
    click(&mut f.shell, center(chevron));
    let (grid, cells) = f.shell.overflow_grid().expect("open");
    assert!(grid.bottom < f.shell.screen.1 - TASKBAR_HEIGHT);
    assert_eq!(cells.len(), 3);
    assert_eq!(f.shell.program_icon_rects(), cells.iter().map(|c| c.1).collect::<Vec<_>>(), "at their cells while open");
    assert!(f.shell.take_program_icons_moved(), "published again");
    assert!(f.shell.wants_keyboard());
    // ^'s tip is not over its own grid.
    let tray_top = f.shell.tray_rect().top;
    assert_ne!(paint_top(&f.shell).get(center(chevron).0, tray_top - 10), Some(theme::raised()));
    // A click, a double click, a right click on one: for its program, as
    // on the taskbar; the right button's menu closes the grid.
    let first = center(cells[0].1);
    assert_eq!(f.shell.pointer_down(first.0, first.1, Button::Left, false, &[]), PointerOutcome::Tray(0, TrayEvent::Down(Button::Left)));
    assert_eq!(f.shell.pointer_up(first.0, first.1, Button::Left, false), PointerOutcome::Tray(0, TrayEvent::Up(Button::Left)));
    assert_eq!(f.shell.pointer_down(first.0, first.1, Button::Left, false, &[]), PointerOutcome::Tray(0, TrayEvent::DoubleClick(Button::Left)));
    assert_eq!(f.shell.pointer_up(first.0, first.1, Button::Left, false), PointerOutcome::Tray(0, TrayEvent::Up(Button::Left)));
    assert!(f.shell.overflow_open(), "a left click keeps it open");
    let third = center(cells[2].1);
    assert_eq!(f.shell.pointer_down(third.0, third.1, Button::Right, false, &[]), PointerOutcome::Tray(2, TrayEvent::Down(Button::Right)));
    assert_eq!(f.shell.pointer_up(third.0, third.1, Button::Right, false), PointerOutcome::Tray(2, TrayEvent::Up(Button::Right)));
    assert!(!f.shell.overflow_open(), "its program's menu comes instead");
    // Hovering: the program hears the move (and the popup, for the one
    // drawing its own tip); the shell's tip shows above the cell.
    click(&mut f.shell, center(chevron));
    let _ = f.shell.take_tray_events();
    let (_, cells) = f.shell.overflow_grid().unwrap();
    let (a, b) = (center(cells[0].1), center(cells[1].1));
    f.shell.pointer_move(a.0, a.1);
    assert_eq!(f.shell.take_tray_events(), [(0, TrayEvent::Move, a)]);
    assert_eq!(paint_top(&f.shell).get(a.0, cells[0].1.top - 10), Some(theme::raised()), "its tip above it");
    f.shell.pointer_move(b.0, b.1);
    assert_eq!(f.shell.take_tray_events(), [(1, TrayEvent::PopupOpen, b), (1, TrayEvent::Move, b)]);
    // A click anywhere else closes it; so does ^ again.
    click(&mut f.shell, (300, 300));
    assert!(!f.shell.overflow_open());
    click(&mut f.shell, center(chevron));
    click(&mut f.shell, center(chevron));
    assert!(!f.shell.overflow_open());
    // A program's menu coming up closes it too.
    click(&mut f.shell, center(chevron));
    assert!(f.shell.program_menu_shown());
    assert!(!f.shell.overflow_open());
    // An icon nothing tells apart (no executable) shows on the taskbar.
    f.shell.set_tray(vec![program_icon("Anonymous", false), trayw_icon(1, false)]);
    assert!(f.shell.on_bar(0) && !f.shell.on_bar(1));
    assert_eq!(f.shell.tray_icons().iter().filter(|(i, _)| matches!(i, tray::TrayIcon::Program(_))).count(), 1);
    // None hidden: no ^.
    f.shell.set_tray(vec![program_icon("Anonymous", false)]);
    assert!(f.shell.chevron_rect().is_none());
}

#[test]
fn dragging_an_icon_out_of_the_grid_keeps_it_on_the_taskbar_and_onto_the_chevron_hides_it_across_restarts() {
    let mut f = fixture("overflow-drag");
    let icons = vec![trayw_icon(1, false), trayw_icon(2, false)];
    f.shell.set_tray(icons.clone());
    let chevron = f.shell.chevron_rect().unwrap();
    click(&mut f.shell, center(chevron));
    let (_, cells) = f.shell.overflow_grid().unwrap();
    let from = center(cells[1].1);
    // Pressed, moved a little: still a click (its program hears it).
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    f.shell.pointer_move(from.0 + 3, from.1);
    assert_eq!(f.shell.pointer_up(from.0 + 3, from.1, Button::Left, false), PointerOutcome::Tray(1, TrayEvent::Up(Button::Left)));
    // Dragged onto the taskbar: no button up for the program; kept on the
    // taskbar, the grid closed, ^ still there for the other.
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    assert!(f.shell.pointer_move(from.0 + 10, from.1 - 10));
    assert!(f.shell.pointer_move(chevron.right + 40, 690));
    assert_eq!(f.shell.pointer_up(chevron.right + 40, 690, Button::Left, false), PointerOutcome::Handled);
    assert!(!f.shell.overflow_open());
    assert!(f.shell.on_bar(1) && !f.shell.on_bar(0));
    assert_eq!(promoted_kept(&f.shell, 2), Some(1));
    assert_eq!(f.shell.hover_target(), None, "no tip left from where the drag began");
    let on_bar = f.shell.tray_icon_rect(1);
    assert!(on_bar.top > 700 - TASKBAR_HEIGHT && on_bar.left > f.shell.chevron_rect().unwrap().right);
    assert_eq!(f.shell.tray_icon_at(center(on_bar).0, center(on_bar).1), Some(tray::TrayIcon::Program(1)));
    // A restart (a new shell, the programs adding their icons again):
    // the choice kept.
    let mut again = Shell::new(Some(Volume::Host(f.root.join("C"))), Vec::new());
    again.set_screen(1024, 700);
    again.set_tray(icons.clone());
    assert!(again.on_bar(1) && !again.on_bar(0));
    // Dragged from the taskbar: the grid opens to drop it into; dropped on
    // ^, hidden again and the grid closes.
    let at = center(again.tray_icon_rect(1));
    again.pointer_down(at.0, at.1, Button::Left, false, &[]);
    assert!(again.pointer_move(at.0 - 8, at.1 - 8));
    assert!(again.overflow_open(), "opened for the drag");
    let chevron = center(again.chevron_rect().unwrap());
    again.pointer_move(chevron.0, chevron.1);
    again.pointer_up(chevron.0, chevron.1, Button::Left, false);
    assert!(!again.on_bar(1) && !again.overflow_open());
    assert_eq!(promoted_kept(&again, 2), Some(0));
    // Esc puts a dragged icon back where it was; dropped elsewhere it
    // stays too.
    let chevron = again.chevron_rect().unwrap();
    click(&mut again, center(chevron));
    let (_, cells) = again.overflow_grid().unwrap();
    let from = center(cells[0].1);
    again.pointer_down(from.0, from.1, Button::Left, false, &[]);
    again.pointer_move(from.0, from.1 - 30);
    press(&mut again, Key::Escape);
    again.pointer_up(chevron.right + 40, 690, Button::Left, false);
    assert!(!again.on_bar(0));
    again.pointer_down(from.0, from.1, Button::Left, false, &[]);
    again.pointer_move(300, 300);
    again.pointer_up(300, 300, Button::Left, false);
    assert!(!again.on_bar(0), "dropped on the desktop: back behind ^");
}

#[test]
fn settings_taskbar_lists_every_program_that_showed_an_icon_and_its_switch_moves_it() {
    let mut f = fixture("overflow-settings");
    assert_eq!(settings::section_of_page("taskbar"), (Some(settings::Section::Taskbar), false));
    f.shell.set_tray(vec![trayw_icon(1, false), trayw_icon(2, false)]);
    // ^'s right button opens the page.
    let chevron = f.shell.chevron_rect().unwrap();
    right_click(&mut f.shell, center(chevron));
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Taskbar));
    let page = |f: &Fixture| f.shell.settings().unwrap().taskbar.as_ref().expect("shown").rows.clone();
    assert_eq!(page(&f).iter().map(|r| (r.name.as_str(), r.promoted)).collect::<Vec<_>>(), [("TRAYW.EXE, icon 1", false), ("TRAYW.EXE, icon 2", false)]);
    assert!(page(&f)[0].detail.starts_with("OTW tray test 1"));
    // Its switch: on the taskbar at once.
    let switch = f.shell.settings().unwrap().taskbar.as_ref().unwrap().switch_rect(1).unwrap();
    click(&mut f.shell, center(switch));
    assert!(f.shell.on_bar(1) && !f.shell.on_bar(0));
    assert!(page(&f)[1].promoted);
    // The programs exited: their icons go, nothing is left on the taskbar,
    // and the page still lists them (they showed one once).
    f.shell.set_tray(Vec::new());
    assert!(f.shell.chevron_rect().is_none());
    assert_eq!(page(&f).len(), 2);
    // The keyboard: Shift+Tab back to the first row's switch, Space
    // shows it.
    f.shell.focus_settings();
    f.shell.key(Key::Tab, Mods { shift: true, ..Mods::default() });
    press(&mut f.shell, Key::Char(' '));
    assert_eq!(promoted_kept(&f.shell, 1), Some(1));
    // "Always show all icons on the taskbar": no ^, every icon shows; off
    // again, the choices are as they were.
    let mut icons = vec![trayw_icon(1, false), trayw_icon(2, false), trayw_icon(3, false)];
    f.shell.set_tray(icons.clone());
    assert!(!f.shell.on_bar(2));
    let all = f.shell.settings().unwrap().taskbar.as_ref().unwrap().show_all_rect();
    click(&mut f.shell, center(all));
    assert!(f.shell.chevron_rect().is_none() && (0..3).all(|i| f.shell.on_bar(i)));
    let explorer = format!("{}\\{}", f.shell.user_key(), notify_settings::EXPLORER);
    assert_eq!(crate::win32::registry::query(&explorer, "EnableAutoTray").map(|(_, d)| d), Some(vec![0, 0, 0, 0]));
    click(&mut f.shell, center(all));
    icons.pop();
    f.shell.set_tray(icons);
    assert!(f.shell.on_bar(0) && f.shell.on_bar(1));
    assert!(f.shell.chevron_rect().is_none(), "nothing hidden");
}

#[test]
fn the_keyboard_reaches_the_chevron_and_every_hidden_icon() {
    let mut f = fixture("overflow-keys");
    f.shell.set_tray((1..=5).map(|id| trayw_icon(id, false)).collect());
    // Win+B: on ^ first.
    logo(&mut f.shell, 'b', false);
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Chevron));
    assert_eq!(f.shell.spoken().as_deref(), Some("Show hidden icons, button, collapsed"));
    // Enter: the grid (three wide), the keyboard on its first icon.
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.overflow_open());
    assert_eq!(f.shell.spoken().as_deref(), Some("OTW tray test 1, notification area icon"));
    // The arrows move in the grid; the focused one's ring and tip show.
    press(&mut f.shell, Key::Right);
    press(&mut f.shell, Key::Down);
    assert_eq!(f.shell.spoken().as_deref(), Some("OTW tray test 5, notification area icon"));
    let (tip, cell) = f.shell.overflow_focused().expect("its ring shows");
    assert_eq!(tip, "OTW tray test 5");
    assert_eq!(paint_top(&f.shell).get(cell.left - 2, cell.top + 4), Some(theme::ring()));
    // Enter: its NIN_KEYSELECT, at its cell; the grid closes and the
    // keyboard is its program's.
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_tray_events(), [(4, TrayEvent::KeySelect, center(cell))]);
    assert!(!f.shell.overflow_open() && f.shell.tray_focus.is_none());
    // The menu key: WM_CONTEXTMENU; Esc goes back to ^.
    logo(&mut f.shell, 'b', false);
    press(&mut f.shell, Key::Char(' '));
    press(&mut f.shell, Key::Apps);
    let first = f.shell.take_tray_events();
    assert_eq!(first.iter().map(|e| (e.0, e.1)).collect::<Vec<_>>(), [(0, TrayEvent::ContextKey)]);
    logo(&mut f.shell, 'b', false);
    press(&mut f.shell, Key::Enter);
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.overflow_open());
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Chevron));
    // NIM_SETFOCUS on a hidden icon: the grid, the keyboard on it.
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.focus_program_icon(2));
    assert_eq!(f.shell.spoken().as_deref(), Some("OTW tray test 3, notification area icon"));
    // Shift+F10 on ^: the page where icons are chosen.
    press(&mut f.shell, Key::Escape);
    f.shell.key(Key::F10, Mods { shift: true, ..Mods::default() });
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Taskbar));
}

#[test]
fn a_hidden_icon_calling_attention_lights_the_chevron_once_and_the_first_run_hint_shows_once() {
    use std::time::Duration;
    let mut f = fixture("overflow-attention");
    f.shell.set_tray(vec![program_icon("On the taskbar", false), trayw_icon(1, false)]);
    // The first icon behind ^: the hint above it, said once for the user.
    let hint = f.shell.hint_rect().expect("the hint shows");
    assert!(hint.bottom < 700 - TASKBAR_HEIGHT);
    assert_eq!(paint_top(&f.shell).get(hint.left + 20, hint.bottom - 3), Some(theme::raised()));
    let shown = f.shell.overflow.hint.unwrap();
    assert!(!f.shell.tick_overflow(shown + overflow::HINT - Duration::from_millis(1)));
    assert!(f.shell.tick_overflow(shown + overflow::HINT));
    assert!(f.shell.hint_rect().is_none());
    let mut again = Shell::new(Some(Volume::Host(f.root.join("C"))), Vec::new());
    again.set_screen(1024, 700);
    again.set_tray(vec![trayw_icon(1, false)]);
    assert!(again.hint_rect().is_none(), "once per user");
    // A program's notice up there (its balloon at start, most likely):
    // the hint waits until it goes, then shows its full time.
    let now = crate::shell::now();
    f.shell.overflow.hint = Some(now);
    f.shell.show_notice(super::super::notifications::balloon_notice("TRAYW.EXE", 9, "TRAYW", "The icon is in the notification area", 0, None), None);
    f.shell.tick_notices_now();
    assert!(f.shell.hint_rect().is_none(), "not under the notice");
    let later = now + overflow::HINT + Duration::from_secs(5);
    assert!(!f.shell.tick_overflow(later));
    assert!(f.shell.hide_notice(9));
    assert!(f.shell.hint_rect().is_some());
    assert!(!f.shell.tick_overflow(later + overflow::HINT - Duration::from_millis(1)), "its time from when the notice went");
    // A click dismisses it at once.
    f.shell.overflow.hint = Some(crate::shell::now());
    click(&mut f.shell, (300, 300));
    assert!(f.shell.hint_rect().is_none());
    // A balloon from the hidden icon: ^ lights up once, for a moment.
    f.shell.program_icon_attention(0);
    assert!(f.shell.overflow.flash.is_none(), "not for an icon on the taskbar");
    f.shell.program_icon_attention(1);
    let lit = f.shell.overflow.flash.expect("lit");
    let chevron = f.shell.chevron_rect().unwrap();
    assert_eq!(paint_top(&f.shell).get(chevron.left - 2, chevron.top + 8), Some(theme::taskbar_flash()));
    f.shell.program_icon_attention(1);
    assert_eq!(f.shell.overflow.flash, Some(lit), "not again while lit");
    assert!(f.shell.tick_overflow(lit + overflow::FLASH));
    assert!(f.shell.overflow.flash.is_none());
    assert_ne!(paint_top(&f.shell).get(chevron.left - 2, chevron.top + 8), Some(theme::taskbar_flash()));
}

#[test]
fn the_grid_of_hidden_icons_and_the_notification_centre_are_never_open_together() {
    let mut f = fixture("overflow-centre");
    f.shell.set_tray(vec![trayw_icon(1, false)]);
    f.shell.open_centre(false);
    assert!(f.shell.notify.centre.is_some());
    let chevron = center(f.shell.chevron_rect().unwrap());
    click(&mut f.shell, chevron);
    assert!(f.shell.overflow_open() && f.shell.notify.centre.is_none(), "^ closes the centre");
    f.shell.open_centre(false);
    assert!(f.shell.notify.centre.is_some() && !f.shell.overflow_open(), "the bell closes the grid");
}

#[test]
fn the_slots_published_for_new_icons_start_after_the_chevron_and_carry_the_kept_choices() {
    use crate::win32::notifyicon::{normal_path, Kept};
    let mut f = fixture("overflow-slots");
    // Two new icons: both behind ^, none on the taskbar; a new one would
    // be at ^ (#599).
    f.shell.set_tray(vec![trayw_icon(1, false), trayw_icon(2, false)]);
    let slots = f.shell.program_icon_slots();
    assert!(!slots.show_all && slots.kept.is_empty());
    assert_eq!(Some(slots.chevron(0)), f.shell.chevron_rect());
    assert!(!slots.on_bar("C:\\TRAYW.EXE", 3, None));
    // The second kept on the taskbar: its slot is the last, ^ a slot
    // further left, and a new copy's icon 2 goes on the taskbar too.
    let key = f.shell.overflow.keys[1].clone().unwrap();
    f.shell.promote_key(&key, true);
    let slots = f.shell.program_icon_slots();
    assert_eq!(slots.rect(0, 1), f.shell.tray_icon_rect(1));
    assert_eq!(Some(slots.chevron(1)), f.shell.chevron_rect());
    assert_eq!(slots.kept, [Kept { exe: normal_path("C:\\TRAYW.EXE"), id: 2, guid: None }]);
    assert!(slots.on_bar("c:\\trayw.exe", 2, None) && !slots.on_bar("C:\\TRAYW.EXE", 1, None));
    assert!(!slots.grid_open);
    // "Always show all icons on the taskbar": every new icon shows.
    f.shell.set_show_all_icons(true);
    let slots = f.shell.program_icon_slots();
    assert!(slots.show_all && slots.on_bar("C:\\OTHER.EXE", 1, None));
    assert_eq!(f.shell.program_icon_rects(), [slots.rect(0, 2), slots.rect(1, 2)]);
}

#[test]
fn the_bridge_keeps_each_programs_choice_by_its_executable_and_publishes_where_hidden_icons_are() {
    use crate::win32::notifyicon::{self, Balloon, TrayIcon};
    use tray_bridge::Bridge;
    let _placed = TRAY_PLACED.lock().unwrap_or_else(::std::sync::PoisonError::into_inner);
    let mut f = fixture("overflow-bridge");
    let mut first = crate::win32::GuiState::default();
    first.tray.push(TrayIcon { hwnd: 0x100, id: 1, callback: 0x8001, tip: "First".into(), ..TrayIcon::default() });
    let mut second = crate::win32::GuiState::default();
    second.tray.push(TrayIcon { hwnd: 0x200, id: 2, callback: 0x8001, tip: "Second".into(), ..TrayIcon::default() });
    let mut bridge = Bridge::default();
    bridge.begin(vec![(10, 0), (20, 0)]);
    bridge.add(10, "TRAYW.EXE", &mut first, 0x1000, "C:\\TRAYW.EXE");
    bridge.add(20, "TRAYW.EXE", &mut second, 0x2000, "C:\\TRAYW.EXE");
    bridge.finish(&mut f.shell);
    // Told apart by their program and uID: both behind ^, which is where
    // Shell_NotifyIconGetRect says they are.
    assert_eq!(f.shell.tray.iter().map(|t| (t.exe.as_str(), t.id)).collect::<Vec<_>>(), [("C:\\TRAYW.EXE", 1), ("C:\\TRAYW.EXE", 2)]);
    let chevron = f.shell.chevron_rect().unwrap();
    assert_eq!(notifyicon::placed(0x1000, 0x100, 1, None), Some(chevron));
    // The grid opens: published again at the next step, at their cells.
    click(&mut f.shell, center(chevron));
    let _ = bridge.take(&mut f.shell);
    let (_, cells) = f.shell.overflow_grid().unwrap();
    assert_eq!(notifyicon::placed(0x2000, 0x200, 2, None), Some(cells[1].1));
    // The second shown on the taskbar: there, and the first's choice
    // stays its own.
    f.shell.close_overflow();
    let key = f.shell.overflow.keys[1].clone().unwrap();
    f.shell.promote_key(&key, true);
    let _ = bridge.take(&mut f.shell);
    assert_eq!(notifyicon::placed(0x2000, 0x200, 2, None), Some(f.shell.tray_icon_rect(1)));
    assert!(f.shell.tray_icon_rect(1).left > chevron.left);
    assert_eq!(notifyicon::placed(0x1000, 0x100, 1, None), f.shell.chevron_rect());
    // A balloon from the hidden one lights ^ up.
    first.tray_requests.balloons.push(Balloon { hwnd: 0x100, id: 1, title: "Hi".into(), text: "There".into(), flags: 0 });
    bridge.begin(vec![(10, 1), (20, 0)]);
    bridge.add(10, "TRAYW.EXE", &mut first, 0x1000, "C:\\TRAYW.EXE");
    bridge.add(20, "TRAYW.EXE", &mut second, 0x2000, "C:\\TRAYW.EXE");
    bridge.finish(&mut f.shell);
    assert!(f.shell.overflow.flash.is_some());
    notifyicon::publish(Vec::new(), None, 0, &[]);
}

#[test]
fn programs_icons_keep_their_order_as_their_windows_come_to_the_front() {
    use tray_bridge::{steady_order, Owner};
    let icon = |program: u64, id: u32| Owner { program, pid: program as u32, hwnd: 0x10, id };
    let (a, b, c) = (icon(1, 1), icon(2, 1), icon(3, 1));
    // B's window came to the front: the desktop gathers A, C, B; the
    // taskbar keeps A, B, C.
    let now = [a, c, b];
    assert_eq!(steady_order(&[a, b, c], &now).iter().map(|&i| now[i]).collect::<Vec<_>>(), [a, b, c]);
    // A new program's icon goes last; a second icon of A after A's.
    let (d, a2) = (icon(4, 1), icon(1, 2));
    let now = [d, b, a, a2, c];
    assert_eq!(steady_order(&[a, b, c], &now).iter().map(|&i| now[i]).collect::<Vec<_>>(), [a, a2, b, c, d]);
    // One gone: the others stay in order.
    let now = [c, a];
    assert_eq!(steady_order(&[a, b, c], &now).iter().map(|&i| now[i]).collect::<Vec<_>>(), [a, c]);
}
