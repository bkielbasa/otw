//! Wi-Fi and the internet check.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Wi-Fi and the internet check (#497) ─────────────────────────────────

/// A simulated Wi-Fi card (no cable), joining in one poll.
fn wifi_only() -> std::sync::Arc<crate::platform::wifi::Simulated> {
    use crate::platform::wifi;
    let radio = std::sync::Arc::new(wifi::Simulated::neighbourhood());
    radio.set_steps(1);
    wifi::set_test_radio(Some(radio.clone()));
    crate::platform::bluetooth::set_test_status(None);
    crate::win32::netcfg::set_test_cards(Some(Vec::new()));
    network::forget_tray();
    radio
}

fn end_wifi() {
    crate::platform::wifi::set_test_radio(None);
    no_radios();
}

/// The internet check answering `answer` at once.
fn checked(answer: crate::win32::netcfg::ncsi::Connectivity) -> crate::win32::netcfg::ncsi::Monitor {
    use crate::win32::netcfg::ncsi;
    let probe: ncsi::Probe = std::sync::Arc::new(move |_, _| answer.clone());
    ncsi::Monitor::new(
        probe,
        Box::new(|job| {
            job();
            true
        }),
    )
}

fn net_row(shell: &Shell, name: &str) -> quick::Id {
    shell.quick.as_ref().expect("open").items().into_iter().find(|i| matches!(i.id, quick::Id::Net(net_panel::Part::Row(_))) && i.name == name).unwrap_or_else(|| panic!("row {name}")).id
}

/// Time passing for the shell: `n` ticks a second apart from `start`.
fn net_ticks(shell: &mut Shell, start: Instant, n: u64) {
    for s in 0..n {
        shell.tick_net(start + Duration::from_secs(s));
    }
}

#[test]
fn wifi_is_joined_from_the_network_icon_remembered_across_a_restart_and_joined_again_by_itself() {
    use crate::platform::wifi::{self, State};
    let mut f = fixture("wifi-join");
    let radio = wifi_only();
    let icon = f.shell.tray_icon_rect_of(tray::TrayIcon::Network).expect("a Wi-Fi card: the network icon");
    assert_eq!(f.shell.network_icon(), Some(wlan::Shown::Disconnected));
    assert_eq!(f.shell.network_tip(), "Not connected: no Wi-Fi network joined");
    click(&mut f.shell, center(icon));
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Network);
    // A wrong password, then the right one, by mouse and keys.
    let cafe = net_row(&f.shell, "Cafe Guest");
    let at = center(quick_item(&f.shell, cafe));
    click(&mut f.shell, at);
    type_text(&mut f.shell, "latte123");
    press(&mut f.shell, Key::Enter);
    let start = crate::shell::now();
    net_ticks(&mut f.shell, start, 3);
    f.shell.refresh_panel();
    let quick = f.shell.quick.as_ref().expect("still open");
    assert!(quick.items().iter().any(|i| i.name == "The password for Cafe Guest is not correct."));
    assert!(f.shell.wifi_profiles().is_empty(), "a refused password is not kept");
    type_text(&mut f.shell, "espresso1");
    press(&mut f.shell, Key::Enter);
    net_ticks(&mut f.shell, start, 3);
    assert!(matches!(wifi::status().state, State::Connected(ref link) if link.ssid == "Cafe Guest"));
    let kept = f.shell.wifi_profiles();
    assert_eq!(kept.len(), 1);
    assert_eq!((kept[0].ssid.as_str(), &kept[0].credential, kept[0].auto), ("Cafe Guest", &wifi::Credential::Password("espresso1".into()), true));
    network::forget_tray();
    assert!(matches!(f.shell.network_icon(), Some(wlan::Shown::Wifi { bars: 1, .. })));
    // The password is not in the file as typed.
    let stored = std::fs::read(disk(&f, "WINDOWS/system32/config/WLANSVC")).unwrap();
    assert!(!stored.windows(9).any(|w| w == b"espresso1"));
    // The network goes and comes back: joined again by itself.
    wifi::request(wifi::Request::Disconnect);
    let later = start + wlan::AUTO_EVERY * 2;
    net_ticks(&mut f.shell, later, 3);
    assert!(matches!(wifi::status().state, State::Connected(ref link) if link.ssid == "Cafe Guest"));
    // A restart reads it back from drive C.
    let again = Shell::new(Some(Volume::Host(f.root.join("C"))), Vec::new());
    assert_eq!(again.wifi_profiles(), kept);
    // Left by hand: not joined again by itself until chosen.
    f.shell.refresh_panel();
    let disconnect = quick_item(&f.shell, quick::Id::Net(net_panel::Part::Disconnect));
    click(&mut f.shell, center(disconnect));
    net_ticks(&mut f.shell, later + wlan::AUTO_EVERY * 2, 3);
    assert_eq!(wifi::status().state, State::Disconnected);
    drop(radio);
    end_wifi();
}

/// The network's notices (#497 through #499's one notice system), the
/// newest first.
fn network_notices(shell: &Shell) -> Vec<notice::Notice> {
    shell.notices().list.iter().filter(|n| n.app.id == notice::NETWORK).cloned().collect()
}

#[test]
fn a_sign_in_page_is_announced_once_and_its_notice_opens_it() {
    use crate::platform::wifi;
    use crate::win32::netcfg::ncsi::Connectivity;
    let mut f = fixture("wifi-portal");
    let _radio = wifi_only();
    let url = "http://portal.train/login";
    f.shell.set_network_check(checked(Connectivity::SignIn { url: url.into() }));
    f.shell.net_ask(net_panel::Ask::Join { attempt: wlan::next_attempt(), ssid: "TrainWiFi".into(), security: wifi::Security::Open, credential: Some(wifi::Credential::None), hidden: false, auto: false });
    let start = crate::shell::now();
    net_ticks(&mut f.shell, start, 3);
    assert_eq!(f.shell.connectivity(), Connectivity::SignIn { url: url.into() });
    assert_eq!(crate::win32::netcfg::ncsi::current(), Connectivity::SignIn { url: url.into() }, "programs are told too");
    network::forget_tray();
    assert!(matches!(f.shell.network_icon(), Some(wlan::Shown::Wifi { reach: wlan::Reach::SignIn, .. })));
    assert_eq!(f.shell.network_tip(), "TrainWiFi: no internet (the network needs you to sign in)");
    let told = network_notices(&f.shell);
    assert_eq!(told.len(), 1, "told");
    assert_eq!((told[0].app.name.as_str(), told[0].title.as_str()), ("Network", "Sign in to TrainWiFi"));
    assert_eq!(told[0].action, notice::Action::Open(url.into()));
    assert!(matches!(told[0].glyph, Art::Wifi { badge: crate::shell::icons::Badge::NoInternet, .. }), "the network's icon, as on the taskbar: {:?}", told[0].glyph);
    // Once per network, not at every check.
    net_ticks(&mut f.shell, start + Duration::from_secs(60), 3);
    assert_eq!(network_notices(&f.shell).len(), 1);
    // Its card's click: the page, here without a browser to open it in.
    f.shell.tick_notice(crate::shell::now());
    let card = f.shell.banner_rect(told[0].id).expect("a card");
    let mut surface = crate::win32::gfx::Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    click(&mut f.shell, (card.left + 20, card.top + 20));
    assert!(f.shell.settings().is_none(), "not the Updates page");
    assert!(f.shell.dialog.as_ref().is_some_and(|d| d.lines.join(" ").contains("no program associated with 'http://portal.train/login'")));
    end_wifi();
}

#[test]
fn with_a_browser_the_sign_in_page_opens_by_itself() {
    use crate::platform::wifi;
    use crate::win32::netcfg::ncsi::Connectivity;
    use crate::win32::registry;
    let mut f = fixture("wifi-portal-browser");
    let program = "C:\\Program Files\\Mozilla Firefox\\firefox.exe";
    std::fs::create_dir_all(disk(&f, "Program Files/Mozilla Firefox")).unwrap();
    std::fs::write(disk(&f, "Program Files/Mozilla Firefox/firefox.exe"), b"MZ").unwrap();
    let caps = "Software\\Clients\\StartMenuInternet\\Firefox-1\\Capabilities";
    registry::set_string("HKEY_LOCAL_MACHINE\\Software\\RegisteredApplications", "Firefox-1", caps.as_bytes());
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}"), "ApplicationName", b"Firefox");
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\URLAssociations"), "http", b"Firefox-1URL");
    registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Firefox-1URL\\shell\\open\\command", "", format!("\"{program}\" -osint -url \"%1\"").as_bytes());
    registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\http\\shell\\open\\command", "", format!("\"{program}\" -osint -url \"%1\"").as_bytes());
    let _radio = wifi_only();
    f.shell.set_network_check(checked(Connectivity::SignIn { url: "http://portal.train/".into() }));
    f.shell.net_ask(net_panel::Ask::Join { attempt: wlan::next_attempt(), ssid: "TrainWiFi".into(), security: wifi::Security::Open, credential: Some(wifi::Credential::None), hidden: false, auto: false });
    net_ticks(&mut f.shell, crate::shell::now(), 3);
    let launch = f.shell.take_launch().expect("the browser opens");
    assert!(launch.path.to_ascii_lowercase().ends_with("firefox.exe"), "{}", launch.path);
    assert!(launch.arguments.contains("http://portal.train/"), "{}", launch.arguments);
    end_wifi();
}

#[test]
fn no_internet_is_told_apart_from_no_network_on_the_icon_and_in_its_tip() {
    use crate::platform::netcard::CardStatus;
    use crate::win32::netcfg::ncsi::{Connectivity, Limit};
    let mut f = fixture("no-internet");
    crate::platform::wifi::set_test_radio(None);
    let card = CardStatus { driver: "virtio-net".into(), link: true, address: Some((std::net::Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() };
    crate::win32::netcfg::set_test_cards(Some(vec![card.clone()]));
    network::forget_tray();
    f.shell.set_network_check(checked(Connectivity::Local(Limit::NoWayOut)));
    net_ticks(&mut f.shell, crate::shell::now(), 1);
    assert_eq!(f.shell.network_icon(), Some(wlan::Shown::Cable(wlan::Reach::NoInternet)));
    assert_eq!(f.shell.network_tip(), "Ethernet: no internet");
    // The panel says why and offers to check again.
    let at = center(f.shell.tray_icon_rect_of(tray::TrayIcon::Network).unwrap());
    click(&mut f.shell, at);
    let quick = f.shell.quick.as_ref().unwrap();
    assert!(quick.items().iter().any(|i| i.id == quick::Id::Net(net_panel::Part::CheckAgain)));
    // The cable out: no network, a different icon and words.
    crate::win32::netcfg::set_test_cards(Some(vec![CardStatus { link: false, address: None, ..card }]));
    network::forget_tray();
    net_ticks(&mut f.shell, crate::shell::now(), 1);
    assert_eq!(f.shell.connectivity(), Connectivity::NoNetwork);
    assert_eq!(f.shell.network_icon(), Some(wlan::Shown::Disconnected));
    assert_eq!(f.shell.network_tip(), "Not connected: no cable");
    no_radios();
}

#[test]
fn a_metered_connection_holds_back_update_checks_for_wifi_and_for_the_cable() {
    use crate::platform::netcard::CardStatus;
    use crate::platform::wifi;
    let mut f = fixture("metered");
    let _radio = wifi_only();
    f.shell.net_ask(net_panel::Ask::Join { attempt: wlan::next_attempt(), ssid: "TrainWiFi".into(), security: wifi::Security::Open, credential: Some(wifi::Credential::None), hidden: false, auto: false });
    net_ticks(&mut f.shell, crate::shell::now(), 3);
    assert!(!f.shell.on_metered());
    let told = crate::win32::netcfg::status::metered;
    assert!(!told(), "programs are told it is not (#574)");
    f.shell.net_ask(net_panel::Ask::Metered { network: Some(("TrainWiFi".into(), wifi::Security::Open)), on: true });
    assert!(f.shell.on_metered() && f.shell.updates.metered);
    assert!(told(), "programs are told (NLM's cost, the connectivity hint)");
    // A hotspot that says it is metered is, unasked.
    f.shell.net_ask(net_panel::Ask::Join { attempt: wlan::next_attempt(), ssid: "Pixel hotspot".into(), security: wifi::Security::Wpa3Personal, credential: Some(wifi::Credential::Password("hotspot123".into())), hidden: false, auto: true });
    net_ticks(&mut f.shell, crate::shell::now(), 3);
    assert!(f.shell.on_metered());
    // A cable in use instead: its own setting, off by default.
    wifi::request(wifi::Request::Power(false));
    let card = CardStatus { driver: "virtio-net".into(), link: true, address: Some((std::net::Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() };
    crate::win32::netcfg::set_test_cards(Some(vec![card]));
    assert!(!f.shell.on_metered());
    f.shell.net_ask(net_panel::Ask::Metered { network: None, on: true });
    assert!(f.shell.cable_metered() && f.shell.on_metered() && told());
    f.shell.net_ask(net_panel::Ask::Metered { network: None, on: false });
    assert!(!told());
    end_wifi();
}

#[test]
fn airplane_mode_turns_wifi_off_and_back_on_as_it_was() {
    use crate::platform::wifi;
    let mut f = fixture("wifi-airplane");
    let _radio = wifi_only();
    f.shell.panel_outcome(quick::Outcome::Airplane(true));
    assert!(!wifi::status().powered);
    network::forget_tray();
    assert_eq!(f.shell.network_icon(), Some(wlan::Shown::Airplane));
    f.shell.panel_outcome(quick::Outcome::Airplane(false));
    assert!(wifi::status().powered, "it was on before");
    // Off before: stays off.
    wifi::request(wifi::Request::Power(false));
    f.shell.panel_outcome(quick::Outcome::Airplane(true));
    f.shell.panel_outcome(quick::Outcome::Airplane(false));
    assert!(!wifi::status().powered);
    end_wifi();
}

#[test]
fn a_sign_in_page_found_on_the_logon_screen_is_told_after_logging_on() {
    // Seen in the VM: the check ran (and found the portal) while the
    // first-account screen was up, and nothing was told after logging on.
    use crate::win32::netcfg::ncsi::Connectivity;
    use crate::platform::netcard::CardStatus;
    let mut f = fixture("portal-logon");
    with_accounts(&mut f);
    crate::platform::wifi::set_test_radio(None);
    let card = CardStatus { driver: "virtio-net".into(), link: true, address: Some((std::net::Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() };
    crate::win32::netcfg::set_test_cards(Some(vec![card]));
    network::forget_tray();
    f.shell.set_network_check(checked(Connectivity::SignIn { url: "http://portal.hotel.test/login".into() }));
    let start = crate::shell::now();
    net_ticks(&mut f.shell, start, 2);
    assert!(network_notices(&f.shell).is_empty(), "not over the logon screen");
    assert_eq!(f.shell.network_icon(), None);
    create_first(&mut f, "tester", "pass1234");
    assert!(f.shell.login.is_none());
    net_ticks(&mut f.shell, start + Duration::from_secs(5), 1);
    let told = network_notices(&f.shell);
    assert_eq!(told.len(), 1, "told now");
    assert_eq!((told[0].title.as_str(), &told[0].action), ("Sign in to the network", &notice::Action::Open("http://portal.hotel.test/login".into())));
    let cable = icons::network(wlan::Shown::Cable(wlan::Reach::SignIn), crate::platform::wifi::status().present);
    assert_eq!(told[0].glyph, cable, "the cable's icon, as on the taskbar");
    // The cable out and in again: told again.
    let card = CardStatus { driver: "virtio-net".into(), link: true, address: Some((std::net::Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() };
    crate::win32::netcfg::set_test_cards(Some(vec![CardStatus { link: false, address: None, ..card.clone() }]));
    net_ticks(&mut f.shell, start + Duration::from_secs(10), 1);
    assert_eq!(network_notices(&f.shell).len(), 1);
    crate::win32::netcfg::set_test_cards(Some(vec![card]));
    net_ticks(&mut f.shell, start + Duration::from_secs(20), 1);
    let told = network_notices(&f.shell);
    assert_eq!(told.len(), 2, "told again");
    assert_eq!(told[0].title, "Sign in to the network");
    end_accounts();
    no_radios();
}
