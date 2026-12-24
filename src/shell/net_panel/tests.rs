//! The Network page against a fake Wi-Fi card: each state the issue (#497)
//! names, by mouse and by keyboard.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::platform::wifi::{Link, Network, Status};
use crate::shell::panel::Scale;
use crate::shell::quick::{Snapshot, Tile, DEFAULT_TILES};
use crate::win32::netcfg::ncsi::Limit;
use std::net::Ipv4Addr;

const SCREEN: (i32, i32) = (1024, 768);
const TASKBAR: i32 = 34;

fn anchor() -> Rect {
    Rect::sized(900, SCREEN.1 - 25, 16, 16)
}

fn heard(ssid: &str, n: u8, signal: i8, security: Security) -> Network {
    Network { ssid: ssid.into(), bssid: [2, 0, 0, 0, 0, n], signal, security, frequency: 5180, metered: false }
}

/// What the fake card hears: a home (two access points), a train, a café,
/// a hidden network.
fn nearby() -> Vec<Network> {
    vec![
        heard("HomeNet", 1, -48, Security::Wpa3Personal),
        heard("HomeNet", 2, -71, Security::Wpa3Personal),
        heard("TrainWiFi", 3, -60, Security::Open),
        heard("Cafe Guest", 4, -78, Security::Wpa2Personal),
        heard("", 5, -66, Security::Wpa2Personal),
    ]
}

fn radio(powered: bool, state: State) -> Status {
    Status { present: true, adapter: "Fake Wi-Fi".into(), mac: [2, 0x57, 0x49, 0x46, 0x49, 1], powered, networks: if powered { nearby() } else { Vec::new() }, state, ..Status::default() }
}

fn joined(ssid: &str, security: Security) -> State {
    State::Connected(Link { ssid: ssid.into(), bssid: [2, 0, 0, 0, 0, 1], signal: -48, security, frequency: 5180, rate: 866, metered: false })
}

fn home_known() -> Known {
    Known { ssid: "HomeNet".into(), security: Security::Wpa3Personal, auto: true, ..Known::default() }
}

fn snap(wifi: Status) -> Snapshot {
    Snapshot { net: NetSnap { wifi, connectivity: Connectivity::Unknown, ..NetSnap::default() }, clock: crate::shell::clock::tests::clock_text(), ..Snapshot::default() }
}

fn open(view: View, snap: Snapshot, keyboard: bool) -> Quick {
    Quick::open(view, anchor(), SCREEN, TASKBAR, Scale::NORMAL, snap, DEFAULT_TILES.to_vec(), keyboard)
}

fn ids(quick: &Quick) -> Vec<Id> {
    quick.items().iter().filter(|i| i.role.focusable()).map(|i| i.id).collect()
}

fn item(quick: &Quick, id: Id) -> Item<Id> {
    quick.items().into_iter().find(|i| i.id == id).unwrap_or_else(|| panic!("{id:?} shown"))
}

fn has(quick: &Quick, id: Id) -> bool {
    quick.items().iter().any(|i| i.id == id)
}

fn center(r: Rect) -> (i32, i32) {
    (r.left + r.width() / 2, r.top + r.height() / 2)
}

fn click(quick: &mut Quick, id: Id) -> Outcome {
    let (x, y) = center(item(quick, id).rect);
    quick.press(x, y, crate::shell::now())
}

fn key(quick: &mut Quick, k: Key) -> Outcome {
    quick.key(k, Mods::default(), crate::shell::now())
}

fn type_text(quick: &mut Quick, text: &str) {
    for ch in text.chars() {
        key(quick, Key::Char(ch));
    }
}

/// The rows, by name, in the order shown.
fn rows(quick: &Quick) -> Vec<String> {
    quick.items().iter().filter(|i| matches!(i.id, Id::Net(Part::Row(_)))).map(|i| i.name.clone()).collect()
}

fn row(quick: &Quick, name: &str) -> Id {
    quick.items().iter().find(|i| matches!(i.id, Id::Net(Part::Row(_))) && i.name == name).unwrap_or_else(|| panic!("row {name}")).id
}

fn notes(quick: &Quick) -> Vec<String> {
    quick.items().iter().filter(|i| matches!(i.id, Id::Net(Part::Note(_)))).map(|i| i.name.clone()).collect()
}

/// The attempt number of the join an outcome asks.
fn attempt_of(outcome: &Outcome) -> u32 {
    match outcome {
        Outcome::Net(Ask::Join { attempt, .. }) => *attempt,
        other => panic!("a join: {other:?}"),
    }
}

#[test]
fn without_a_wifi_card_wifi_is_not_shown_at_all() {
    let cable = CardStatus { driver: "virtio-net".into(), link: true, address: Some((Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() };
    let quick = open(View::Main, Snapshot { cards: vec![cable.clone()], ..snap(Status::default()) }, false);
    assert!(has(&quick, Id::Tile(Tile::Network)) && !has(&quick, Id::Tile(Tile::Wifi)));
    assert!(!has(&quick, Id::Tile(Tile::Airplane)), "no radio: no airplane mode");
    let page = open(View::Network, Snapshot { cards: vec![cable], ..snap(Status::default()) }, false);
    assert!(!has(&page, net(Part::WifiSwitch)));
    assert!(rows(&page).is_empty());
}

#[test]
fn the_wifi_tile_and_switch_show_the_radio_as_it_is_while_it_changes_and_say_when_it_does_not() {
    let start = crate::shell::now();
    let mut quick = open(View::Main, snap(radio(true, State::Disconnected)), false);
    assert_eq!(ids(&quick)[..2], [Id::Tile(Tile::Wifi), Id::More(Tile::Wifi)], "Wi-Fi in place of the cable's tile");
    assert!(has(&quick, Id::Tile(Tile::Airplane)));
    assert_eq!(panel::describe(&item(&quick, Id::Tile(Tile::Wifi))), "Wi-Fi, toggle button, On, not connected");
    assert_eq!(click(&mut quick, Id::Tile(Tile::Wifi)), Outcome::Net(Ask::Radio(Request::Power(false))));
    assert_eq!(quick.wifi_state(), "Turning off…");
    assert!(!item(&quick, Id::Tile(Tile::Wifi)).enabled, "not twice");
    assert!(!quick.show(snap(radio(true, State::Disconnected)), start), "not yet: still changing");
    assert!(quick.show(snap(radio(false, State::Disconnected)), start));
    assert_eq!(quick.wifi_state(), "Off");
    // On again, and the card never follows: after a while it says why.
    assert_eq!(click(&mut quick, Id::Tile(Tile::Wifi)), Outcome::Net(Ask::Radio(Request::Power(true))));
    assert!(!quick.tick(start));
    assert!(quick.tick(start + crate::shell::quick::CHANGE_TIMEOUT + Duration::from_secs(1)));
    assert_eq!(quick.wifi_state(), "Off", "never the wished-for state");
    // The arrow: the page, where the switch says why.
    assert_eq!(click(&mut quick, Id::More(Tile::Wifi)), Outcome::Redraw);
    assert_eq!(quick.view, View::Network);
    assert!(notes(&quick).iter().any(|n| n.starts_with("Wi-Fi didn't turn on")));
    assert_eq!(panel::describe(&item(&quick, net(Part::WifiSwitch))), "Wi-Fi, switch, Off");
    assert!(notes(&quick).contains(&"Wi-Fi is off. Turn it on to see the networks nearby.".to_owned()));
    assert_eq!(click(&mut quick, net(Part::WifiSwitch)), Outcome::Net(Ask::Radio(Request::Power(true))));
}

#[test]
fn networks_show_once_per_name_known_first_then_by_signal_and_hidden_ones_last() {
    let mut s = snap(radio(true, State::Disconnected));
    s.net.known = vec![Known { ssid: "Cafe Guest".into(), security: Security::Wpa2Personal, auto: true, ..Known::default() }];
    let quick = open(View::Network, s, false);
    assert_eq!(rows(&quick), ["Cafe Guest", "HomeNet", "TrainWiFi", "Hidden network"]);
    let spoken: Vec<String> = quick.items().iter().filter(|i| matches!(i.id, Id::Net(Part::Row(_)))).map(panel::describe).collect();
    assert_eq!(
        spoken,
        [
            "Cafe Guest, button, Secured, WPA2-Personal, weak signal, saved",
            "HomeNet, button, Secured, WPA3-Personal, excellent signal",
            "TrainWiFi, button, Open, strong signal",
            "Hidden network, button, Asks for its name, strong signal",
        ]
    );
    assert!(notes(&quick).contains(&"Networks nearby".to_owned()));
}

#[test]
fn while_nothing_is_heard_it_says_it_is_looking_and_it_asks_for_scans_while_open() {
    let start = crate::shell::now();
    let mut quick = open(View::Network, snap(Status { networks: Vec::new(), scanning: true, ..radio(true, State::Disconnected) }), false);
    assert!(notes(&quick).contains(&"Looking for networks…".to_owned()));
    assert!(quick.net_scan_due(start), "at once");
    assert!(!quick.net_scan_due(start + SCAN_EVERY / 2));
    assert!(quick.net_scan_due(start + SCAN_EVERY));
    let height = quick.rect.height();
    quick.show(snap(radio(true, State::Disconnected)), start);
    assert_eq!(rows(&quick).len(), 4);
    assert_eq!(quick.rect.height(), height, "the list's room was kept: nothing jumped");
    // Not on the first page, nor with the radio off.
    quick.go(View::Main);
    assert!(!quick.net_scan_due(start + SCAN_EVERY * 3));
}

#[test]
fn a_refresh_never_moves_the_row_under_the_pointer_or_the_keyboard() {
    let mut quick = open(View::Network, snap(radio(true, State::Disconnected)), false);
    assert_eq!(rows(&quick), ["HomeNet", "TrainWiFi", "Cafe Guest", "Hidden network"]);
    let cafe = item(&quick, row(&quick, "Cafe Guest")).rect;
    let (x, y) = center(cafe);
    quick.hover(x, y);
    // The café gets the strongest: sorted it would be first.
    let mut wifi = radio(true, State::Disconnected);
    wifi.networks[3].signal = -30;
    quick.show(snap(wifi.clone()), crate::shell::now());
    assert_eq!(item(&quick, row(&quick, "Cafe Guest")).rect, cafe, "still under the pointer");
    assert_eq!(rows(&quick)[2], "Cafe Guest");
    // The pointer goes: the next refresh sorts it.
    quick.hover(quick.rect.left + 2, quick.rect.top + 2);
    wifi.networks[3].signal = -31;
    quick.show(snap(wifi.clone()), crate::shell::now());
    assert_eq!(rows(&quick)[0], "Cafe Guest");
    // The keyboard on a row keeps it too, and a network that went is gone.
    quick.focus = Focus { id: Some(row(&quick, "TrainWiFi")), ring: true };
    let at = rows(&quick).iter().position(|r| r == "TrainWiFi").unwrap();
    wifi.networks[2].signal = -20;
    wifi.networks.remove(4);
    quick.show(snap(wifi), crate::shell::now());
    assert_eq!(rows(&quick).iter().position(|r| r == "TrainWiFi"), Some(at));
    assert!(!rows(&quick).contains(&"Hidden network".to_owned()));
}

#[test]
fn a_wrong_password_is_said_in_words_and_what_was_typed_stays_to_be_fixed() {
    let mut quick = open(View::Network, snap(radio(true, State::Disconnected)), false);
    let cafe = row(&quick, "Cafe Guest");
    assert_eq!(click(&mut quick, cafe), Outcome::Redraw);
    assert_eq!(quick.focus.id, Some(net(Part::Password)), "typing goes to the password at once");
    assert_eq!(panel::describe(&item(&quick, net(Part::Auto))), "Connect automatically, toggle button, On", "on for a secured network");
    type_text(&mut quick, "espresso");
    assert_eq!(quick.net.password.text, "espresso");
    // Never in what a screen reader says.
    assert_eq!(panel::describe(&item(&quick, net(Part::Password))), "Password, edit");
    let outcome = key(&mut quick, Key::Enter);
    let attempt = attempt_of(&outcome);
    assert_eq!(outcome, Outcome::Net(Ask::Join { attempt, ssid: "Cafe Guest".into(), security: Security::Wpa2Personal, credential: Some(Credential::Password("espresso".into())), hidden: false, auto: true }));
    assert_eq!(panel::describe(&item(&quick, net(Part::Connect))), "Connecting…, button, unavailable");
    // The card says no.
    let failed = Status { failure: Some((attempt, Failure::WrongPassword)), ..radio(true, State::Disconnected) };
    quick.show(snap(failed.clone()), crate::shell::now());
    assert!(notes(&quick).contains(&"The password for Cafe Guest is not correct.".to_owned()));
    assert_eq!(quick.net.password.text, "espresso", "kept");
    assert_eq!(quick.focus.id, Some(net(Part::Password)));
    // Fixed: the old text is chosen, so typing replaces it.
    type_text(&mut quick, "espresso1");
    let outcome = key(&mut quick, Key::Enter);
    let attempt = attempt_of(&outcome);
    assert!(matches!(&outcome, Outcome::Net(Ask::Join { credential: Some(Credential::Password(p)), .. }) if p == "espresso1"));
    // Joined: it goes up to the top, the row closed.
    quick.show(snap(Status { failure: Some((attempt - 1, Failure::WrongPassword)), ..radio(true, joined("Cafe Guest", Security::Wpa2Personal)) }), crate::shell::now());
    assert_eq!(item(&quick, net(Part::Current)).name, "Cafe Guest");
    assert!(!rows(&quick).contains(&"Cafe Guest".to_owned()));
    assert_eq!(quick.net.open, None);
    assert_eq!(quick.net.password.text, "", "the password is not kept in the panel");
    assert_eq!(quick.focus.id, Some(net(Part::Disconnect)), "the keyboard follows the network up");
    // Its name and state end before its buttons.
    let current = item(&quick, net(Part::Current)).rect;
    let disconnect = item(&quick, net(Part::Disconnect)).rect;
    assert!(current.left + quick.scale.px(36) + quick.current_text_room(current) <= disconnect.left);
}

#[test]
fn a_password_too_short_or_missing_is_caught_before_asking_and_shows_on_asking() {
    let mut quick = open(View::Network, snap(radio(true, State::Disconnected)), true);
    let home = row(&quick, "HomeNet");
    quick.focus.id = Some(home);
    assert_eq!(key(&mut quick, Key::Enter), Outcome::Redraw);
    assert_eq!(quick.focus.id, Some(net(Part::Password)));
    assert_eq!(key(&mut quick, Key::Enter), Outcome::Redraw);
    assert!(notes(&quick).contains(&"Type the password for HomeNet.".to_owned()));
    type_text(&mut quick, "short");
    key(&mut quick, Key::Enter);
    assert!(notes(&quick).iter().any(|n| n.contains("WPA3-Personal passwords have at least 8 characters")));
    // Shown as typed on asking (Tab to the eye, Space).
    key(&mut quick, Key::Tab);
    assert_eq!(quick.focus.id, Some(net(Part::Reveal)));
    key(&mut quick, Key::Char(' '));
    assert!(quick.net.reveal);
    assert_eq!(panel::describe(&item(&quick, net(Part::Password))), "Password, edit, short");
    // Esc closes the row first, the focus back on it; a second Esc the panel.
    assert_eq!(key(&mut quick, Key::Escape), Outcome::Redraw);
    assert_eq!((quick.net.open, quick.focus.id), (None, Some(home)));
    assert_eq!(key(&mut quick, Key::Escape), Outcome::Close);
}

#[test]
fn an_open_network_warns_and_is_not_joined_by_itself_unless_asked() {
    let mut quick = open(View::Network, snap(radio(true, State::Disconnected)), false);
    let id = row(&quick, "TrainWiFi");
    click(&mut quick, id);
    assert!(notes(&quick).iter().any(|n| n.contains("other people nearby might see what you send")));
    assert!(!has(&quick, net(Part::Password)));
    assert_eq!(item(&quick, net(Part::Auto)).state, "Off");
    assert_eq!(quick.focus.id, Some(net(Part::Connect)));
    let outcome = click(&mut quick, net(Part::Connect));
    let attempt = attempt_of(&outcome);
    assert_eq!(outcome, Outcome::Net(Ask::Join { attempt, ssid: "TrainWiFi".into(), security: Security::Open, credential: Some(Credential::None), hidden: false, auto: false }));
    // Cancel while joining: the radio is told to stop.
    assert_eq!(click(&mut quick, net(Part::Cancel)), Outcome::Net(Ask::Radio(Request::Disconnect)));
    assert_eq!(quick.net.open, None);
}

#[test]
fn a_hidden_network_asks_for_its_name_security_and_password_in_place() {
    let mut quick = open(View::Network, snap(radio(true, State::Disconnected)), false);
    let id = row(&quick, "Hidden network");
    click(&mut quick, id);
    assert_eq!(quick.focus.id, Some(net(Part::Name)));
    assert_eq!(click(&mut quick, net(Part::Connect)), Outcome::Redraw);
    assert!(notes(&quick).contains(&"Type the network's name.".to_owned()));
    assert_eq!(quick.focus.id, Some(net(Part::Name)));
    type_text(&mut quick, "Secret Lab");
    assert_eq!(item(&quick, net(Part::SecurityChoice)).state, "WPA2-Personal");
    click(&mut quick, net(Part::SecurityChoice));
    assert_eq!(item(&quick, net(Part::SecurityChoice)).state, "WPA3-Personal");
    click(&mut quick, net(Part::Password));
    type_text(&mut quick, "secret42!");
    let outcome = key(&mut quick, Key::Enter);
    let attempt = attempt_of(&outcome);
    assert_eq!(outcome, Outcome::Net(Ask::Join { attempt, ssid: "Secret Lab".into(), security: Security::Wpa3Personal, credential: Some(Credential::Password("secret42!".into())), hidden: true, auto: true }));
    // An enterprise network asks the user name too.
    let mut quick = open(View::Network, snap(radio(true, State::Disconnected)), false);
    let id = row(&quick, "Hidden network");
    click(&mut quick, id);
    type_text(&mut quick, "Corp");
    for _ in 0..3 {
        click(&mut quick, net(Part::SecurityChoice));
    }
    assert_eq!(item(&quick, net(Part::SecurityChoice)).state, "WPA2-Enterprise");
    click(&mut quick, net(Part::Password));
    type_text(&mut quick, "pw");
    key(&mut quick, Key::Enter);
    assert!(notes(&quick).contains(&"Type your user name for this network.".to_owned()));
    assert_eq!(quick.focus.id, Some(net(Part::User)));
    type_text(&mut quick, "alice");
    assert!(matches!(key(&mut quick, Key::Enter), Outcome::Net(Ask::Join { credential: Some(Credential::User { .. }), .. })));
}

#[test]
fn a_remembered_network_joins_with_its_password_kept_and_a_changed_one_is_asked() {
    let mut s = snap(radio(true, State::Disconnected));
    s.net.known = vec![home_known()];
    let mut quick = open(View::Network, s.clone(), false);
    assert_eq!(rows(&quick)[0], "HomeNet");
    let id = row(&quick, "HomeNet");
    click(&mut quick, id);
    assert!(!has(&quick, net(Part::Password)), "the password is remembered");
    let outcome = click(&mut quick, net(Part::Connect));
    let attempt = attempt_of(&outcome);
    assert!(matches!(outcome, Outcome::Net(Ask::Join { credential: None, auto: true, .. })));
    // The network's password changed: now it is asked.
    quick.show(Snapshot { net: NetSnap { wifi: Status { failure: Some((attempt, Failure::WrongPassword)), ..s.net.wifi.clone() }, ..s.net.clone() }, ..s.clone() }, crate::shell::now());
    assert!(has(&quick, net(Part::Password)));
    assert_eq!(quick.focus.id, Some(net(Part::Password)));
    type_text(&mut quick, "new password");
    assert!(matches!(key(&mut quick, Key::Enter), Outcome::Net(Ask::Join { credential: Some(Credential::Password(_)), .. })));
}

#[test]
fn the_joined_network_is_on_top_with_disconnect_and_its_properties_metered_and_forget() {
    let mut s = snap(radio(true, joined("HomeNet", Security::Wpa3Personal)));
    s.net.known = vec![home_known()];
    s.net.connectivity = Connectivity::Internet;
    let wifi_card = CardStatus { mac: s.net.wifi.mac, link: true, dhcp: true, address: Some((Ipv4Addr::new(192, 168, 1, 23), 24)), ..CardStatus::default() };
    s.cards = vec![wifi_card];
    let mut quick = open(View::Network, s.clone(), false);
    assert!(!has(&quick, net(Part::Cable(0))), "the Wi-Fi card is not a cable");
    assert_eq!(panel::describe(&item(&quick, net(Part::Current))), "HomeNet, text, Connected, internet, secured");
    assert_eq!(rows(&quick), ["TrainWiFi", "Cafe Guest", "Hidden network"], "not twice");
    assert_eq!(click(&mut quick, net(Part::CurrentMore)), Outcome::Redraw);
    let details = notes(&quick);
    for line in ["Security: WPA3-Personal", "Signal: excellent signal (-48 dBm), 5 GHz", "Speed: 866 Mbit/s", "Address: 192.168.1.23/24"] {
        assert!(details.contains(&line.to_owned()), "{line}: {details:?}");
    }
    assert_eq!(click(&mut quick, net(Part::Metered)), Outcome::Net(Ask::Metered { network: Some(("HomeNet".into(), Security::Wpa3Personal)), on: true }));
    assert_eq!(click(&mut quick, net(Part::Forget)), Outcome::Net(Ask::Forget { ssid: "HomeNet".into(), security: Security::Wpa3Personal }));
    let mut quick = open(View::Network, s, false);
    assert_eq!(click(&mut quick, net(Part::Disconnect)), Outcome::Net(Ask::Disconnect { ssid: "HomeNet".into() }));
    // The tile says which network.
    quick.go(View::Main);
    assert_eq!(item(&quick, Id::Tile(Tile::Wifi)).state, "HomeNet");
}

#[test]
fn no_internet_and_a_sign_in_page_are_said_in_plain_words_with_what_to_do() {
    let mut s = snap(radio(true, joined("TrainWiFi", Security::Open)));
    s.net.connectivity = Connectivity::SignIn { url: "http://portal.train/login".into() };
    let mut quick = open(View::Network, s.clone(), false);
    assert_eq!(item(&quick, net(Part::Current)).state, "Connected: sign in to use the internet");
    assert!(notes(&quick).iter().any(|n| n.starts_with("Sign in to TrainWiFi: it needs you to sign in")));
    assert_eq!(panel::describe(&item(&quick, net(Part::SignIn))), "Sign in to TrainWiFi, opens http://portal.train/login in the browser, button");
    assert_eq!(click(&mut quick, net(Part::SignIn)), Outcome::Net(Ask::SignIn("http://portal.train/login".into())));
    s.net.connectivity = Connectivity::Local(Limit::NoNames);
    let mut quick = open(View::Network, s.clone(), false);
    assert_eq!(item(&quick, net(Part::Current)).state, "Connected, no internet");
    assert!(notes(&quick).iter().any(|n| n.contains("its name servers (DNS) don't answer")));
    assert_eq!(click(&mut quick, net(Part::CheckAgain)), Outcome::Net(Ask::CheckAgain));
    // Through a proxy: said, and a silent proxy named.
    s.net.proxy = Some("proxy.lan:3128".into());
    s.net.connectivity = Connectivity::Local(Limit::Proxy("proxy.lan:3128".into()));
    let quick = open(View::Network, s, false);
    let said = notes(&quick);
    assert!(said.iter().any(|n| n.starts_with("The proxy server proxy.lan:3128 doesn't answer")));
    assert!(said.contains(&"The internet is reached through the proxy proxy.lan:3128.".to_owned()));
}

#[test]
fn no_internet_is_said_by_the_connection_in_use() {
    // Seen in a VM: Wi-Fi joined without internet, the cable out, and the
    // words sat under the cable.
    let mut s = snap(radio(true, joined("HomeNet", Security::Wpa3Personal)));
    s.net.connectivity = Connectivity::Local(Limit::NoWayOut);
    let cable = CardStatus { driver: "virtio-net".into(), link: false, ..CardStatus::default() };
    s.cards = vec![cable.clone()];
    let quick = open(View::Network, s.clone(), false);
    let check = item(&quick, net(Part::CheckAgain)).rect;
    assert!(check.top > item(&quick, net(Part::Current)).rect.bottom, "under the Wi-Fi network");
    // The cable in: under the cable, above Wi-Fi.
    s.cards = vec![CardStatus { link: true, address: Some((Ipv4Addr::new(10, 0, 2, 15), 24)), ..cable }];
    let quick = open(View::Network, s, false);
    let check = item(&quick, net(Part::CheckAgain)).rect;
    assert!(check.top > item(&quick, net(Part::Cable(0))).rect.bottom && check.bottom < item(&quick, net(Part::WifiSwitch)).rect.top);
}

#[test]
fn airplane_mode_keeps_wifi_off_and_is_turned_off_from_the_page() {
    let mut s = snap(radio(false, State::Disconnected));
    s.airplane = true;
    let mut quick = open(View::Network, s.clone(), false);
    assert!(notes(&quick).contains(&"Airplane mode is on: Wi-Fi stays off.".to_owned()));
    assert!(!item(&quick, net(Part::WifiSwitch)).enabled);
    assert_eq!(click(&mut quick, net(Part::WifiSwitch)), Outcome::Nothing);
    assert_eq!(click(&mut quick, net(Part::AirplaneOff)), Outcome::Airplane(false));
    quick.go(View::Main);
    assert!(!item(&quick, Id::Tile(Tile::Wifi)).enabled);
    assert_eq!(item(&quick, Id::Tile(Tile::Airplane)).state, "On");
}

#[test]
fn a_cable_and_wifi_at_once_both_show_and_the_cable_has_its_properties() {
    let mut s = snap(radio(true, joined("HomeNet", Security::Wpa3Personal)));
    s.net.connectivity = Connectivity::Internet;
    let cable = CardStatus {
        driver: "virtio-net".into(),
        mac: [0x52, 0x54, 0, 0x12, 0x34, 0x56],
        link: true,
        speed: Some(1_000_000_000),
        dhcp: true,
        address: Some((Ipv4Addr::new(10, 0, 2, 15), 24)),
        gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
        dns: vec![Ipv4Addr::new(10, 0, 2, 3)],
        ..CardStatus::default()
    };
    s.cards = vec![cable.clone()];
    let mut quick = open(View::Network, s.clone(), false);
    assert_eq!(panel::describe(&item(&quick, net(Part::Cable(0)))), "Ethernet, text, Connected, internet");
    assert!(has(&quick, net(Part::Current)));
    click(&mut quick, net(Part::CableMore(0)));
    let said = notes(&quick);
    for line in ["Address: 10.0.2.15/24 (automatic)", "Router: 10.0.2.2", "Name servers: 10.0.2.3", "Speed: 1 Gbit/s", "Hardware address: 52-54-00-12-34-56 (virtio-net)"] {
        assert!(said.contains(&line.to_owned()), "{line}: {said:?}");
    }
    assert_eq!(click(&mut quick, net(Part::CableMetered(0))), Outcome::Net(Ask::Metered { network: None, on: true }));
    // Unplugged: in words.
    s.cards = vec![CardStatus { link: false, address: None, ..cable }];
    let quick = open(View::Network, s, false);
    assert_eq!(item(&quick, net(Part::Cable(0))).state, "No cable");
}

#[test]
fn the_keyboard_reaches_every_part_and_the_arrows_scroll_a_long_list() {
    let mut wifi = radio(true, State::Disconnected);
    wifi.networks = (0..12).map(|n| heard(&format!("Net {n:02}"), n, -40 - n as i8 * 3, Security::Wpa2Personal)).collect();
    let mut quick = open(View::Network, snap(wifi), true);
    let slots = quick.net_slots();
    assert!(slots >= 3 && slots <= MAX_ROWS, "{slots}");
    assert_eq!(rows(&quick).len(), slots);
    assert!(notes(&quick).iter().any(|n| n.starts_with(&format!("1-{slots} of 12"))));
    // Tab: back, the switch, the rows, the link.
    let mut order = Vec::new();
    for _ in 0..slots + 3 {
        order.push(quick.focus.id.unwrap());
        key(&mut quick, Key::Tab);
    }
    assert_eq!(order[..2], [Id::Back, net(Part::WifiSwitch)]);
    assert_eq!(order[slots + 2], Id::Link(Section::Network));
    // Down past the last row shown scrolls.
    quick.focus = Focus { id: Some(row(&quick, &format!("Net {:02}", slots - 1))), ring: true };
    assert_eq!(key(&mut quick, Key::Down), Outcome::Redraw);
    assert_eq!(quick.net.scroll, 1);
    assert_eq!(item(&quick, quick.focus.id.unwrap()).name, format!("Net {slots:02}"));
    assert_eq!(rows(&quick)[0], "Net 01");
    // Up at the top scrolls back.
    quick.focus.id = Some(row(&quick, "Net 01"));
    key(&mut quick, Key::Up);
    assert_eq!((quick.net.scroll, rows(&quick)[0].as_str()), (0, "Net 00"));
    // The wheel too.
    let (x, y) = center(quick.rect);
    assert!(quick.wheel(x, y, -1));
    assert_eq!(quick.net.scroll, 1);
}

#[test]
fn every_state_fits_on_the_screen_and_paints_at_every_scale() {
    let mut states = Vec::new();
    for (wifi, connectivity) in [
        (radio(true, State::Disconnected), Connectivity::NoNetwork),
        (radio(false, State::Disconnected), Connectivity::NoNetwork),
        (radio(true, State::Connecting { ssid: "HomeNet".into() }), Connectivity::Checking),
        (radio(true, joined("HomeNet", Security::Wpa3Personal)), Connectivity::SignIn { url: "http://portal/".into() }),
        (radio(true, joined("HomeNet", Security::Wpa3Personal)), Connectivity::Local(Limit::NoWayOut)),
        (Status::default(), Connectivity::Internet),
    ] {
        let mut s = snap(wifi);
        s.net.connectivity = connectivity;
        s.airplane = !s.net.wifi.powered;
        s.cards = vec![CardStatus { driver: "e1000".into(), link: true, address: Some((Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() }];
        states.push(s);
    }
    for scale in [Scale(100), Scale(150), Scale(200)] {
        for screen in [(640, 480), (1024, 768), (1920, 1080)] {
            for s in &states {
                let mut quick = Quick::open(View::Network, Rect::sized(screen.0 - 80, screen.1 - 25, 16, 16), screen, TASKBAR, scale, s.clone(), DEFAULT_TILES.to_vec(), true);
                // Open a row and the details too, where there are.
                if let Some(id) = quick.items().iter().find(|i| matches!(i.id, Id::Net(Part::Row(_)))).map(|i| i.id) {
                    let (x, y) = center(item(&quick, id).rect);
                    quick.press(x, y, crate::shell::now());
                }
                let r = quick.rect;
                assert!(r.left >= 0 && r.right <= screen.0 && r.top >= 0 && r.bottom <= screen.1 - TASKBAR, "{scale:?} {screen:?}: {r:?}");
                let items = quick.items();
                for (i, a) in items.iter().enumerate().filter(|(_, a)| a.role.focusable()) {
                    assert!(a.rect.left >= r.left && a.rect.right <= r.right, "{scale:?} {screen:?}: {:?}", a.id);
                    for b in items[i + 1..].iter().filter(|b| b.role.focusable()) {
                        let overlap = a.rect.left < b.rect.right && b.rect.left < a.rect.right && a.rect.top < b.rect.bottom && b.rect.top < a.rect.bottom;
                        assert!(!overlap, "{scale:?} {screen:?}: {:?} and {:?}", a.id, b.id);
                    }
                }
                let mut surface = crate::win32::gfx::Surface::new(screen.0, screen.1, 24);
                let mut p = Painter { surface: &mut surface, clip: crate::win32::gfx::Region::from_rect(Rect::sized(0, 0, screen.0, screen.1)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
                quick.paint(&mut p);
            }
        }
    }
}

#[test]
fn the_signal_is_drawn_as_a_fan_of_four_steps_told_apart_by_shape() {
    let pixels = wifi_pixels(16);
    for ring in 0..4u8 {
        assert!(pixels.iter().filter(|(_, _, r)| *r == ring).count() >= 2, "ring {ring}");
    }
    // Each step lights more of the fan.
    let lit = |bars: u8| pixels.iter().filter(|(_, _, r)| *r < bars).count();
    assert!(lit(1) < lit(2) && lit(2) < lit(3) && lit(3) < lit(4) && lit(4) == pixels.len());
    // The icon: a badge for no internet, a cross for disconnected.
    use crate::shell::wlan::{Reach, Shown};
    let differs = |a: Shown, b: Shown| icons::network(a, true).pixels != icons::network(b, true).pixels;
    assert!(differs(Shown::Wifi { bars: 4, reach: Reach::Internet }, Shown::Wifi { bars: 4, reach: Reach::NoInternet }));
    assert!(differs(Shown::Wifi { bars: 2, reach: Reach::Internet }, Shown::Wifi { bars: 3, reach: Reach::Internet }));
    assert!(differs(Shown::Cable(Reach::Internet), Shown::Cable(Reach::SignIn)));
    assert!(differs(Shown::Disconnected, Shown::Connecting));
    assert!(differs(Shown::Airplane, Shown::Disconnected));
}
