//! The panel's Network page (the network icon, the Wi-Fi tile's arrow):
//! the one place that answers "am I online?" for cables and Wi-Fi alike,
//! and where Wi-Fi networks are chosen and joined.
//!
//! From the top:
//! - **Airplane mode**, when it is on, with the way to turn it off.
//! - **Each cable** with its state ("Connected, internet", "No cable"), a
//!   "…" for its properties (addresses, speed, metered).
//! - **Why there is no internet**, in plain words, when a network is there
//!   but the internet is not (`ncsi`): a sign-in page to open ("Sign in to
//!   TrainWiFi"), name servers that don't answer, a proxy that doesn't.
//! - **Wi-Fi** (only with a Wi-Fi card): its On/Off switch with the
//!   radio's real state; the network joined, with Disconnect and a "…" for
//!   its properties (security, signal, band, speed, metered) and Forget;
//!   then the networks heard, known ones first, then by signal, one row
//!   per name and one for every hidden network. A click opens a row in
//!   place: "Connect automatically", a password with a button that shows
//!   it, Enter to connect, a warning for open networks, the name and
//!   security of a hidden one. A wrong password says so and keeps what was
//!   typed. The list refreshes by itself; a refresh never moves the row
//!   under the pointer or the keyboard, and the list's room stays the
//!   same, so nothing jumps.
//!
//! Like the rest of the panel it changes nothing itself: what the user
//! asks becomes an [`Ask`] for the shell.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::{Duration, Instant};

use super::icons;
use super::panel::{self, Focus, Item, Role, Scale, TEXT};
use super::quick::{Change, Id, Outcome, Quick, View};
use super::settings::Section;
use super::wlan::{self, Entry, Known};
use super::{Edit, Key, Look, Mods};
use crate::platform::netcard::CardStatus;
use crate::platform::wifi::{self, Credential, Failure, Request, Security, State};
use crate::win32::gfx::{Rect, Rgb};
use crate::win32::netcfg::ncsi::Connectivity;
use crate::win32::theme;
use crate::win32::user::Painter;

/// How often the open page asks the radio to look for networks.
pub const SCAN_EVERY: Duration = Duration::from_secs(10);
/// How long a join may take before the page says it did not work.
pub const JOIN_TIMEOUT: Duration = Duration::from_secs(30);
/// The most network rows shown at once (more scroll).
pub const MAX_ROWS: usize = 6;

// Sizes at 100 %.
const ROW_H: i32 = 40;
const CABLE_H: i32 = 44;
const CURRENT_H: i32 = 48;
const SWITCH_H: i32 = 36;
const FIELD_H: i32 = 28;
const BUTTON_H: i32 = 28;
const LINE_H: i32 = 18;
const MORE_W: i32 = 32;

// ── What it shows ───────────────────────────────────────────────────────

/// The network as the page shows it, read by the shell (with the cards
/// and airplane mode in the panel's `Snapshot`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetSnap {
    pub wifi: wifi::Status,
    pub connectivity: Connectivity,
    /// The remembered networks (no passwords).
    pub known: Vec<Known>,
    /// The cable counts as metered.
    pub cable_metered: bool,
    /// The proxy the internet is reached through ("proxy.lan:3128").
    pub proxy: Option<String>,
}

/// The page's parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Text: the `n`th of the page.
    Note(u8),
    /// Cable `n`: its row, its "…", its metered switch.
    Cable(u8),
    CableMore(u8),
    CableMetered(u8),
    AirplaneOff,
    SignIn,
    CheckAgain,
    WifiSwitch,
    /// The network joined (or being joined): its row, "…", Disconnect,
    /// Forget, Metered.
    Current,
    CurrentMore,
    Disconnect,
    Forget,
    Metered,
    /// A network's row, by its key (`wlan::key`).
    Row(u64),
    /// An opened row's controls.
    Auto,
    Name,
    SecurityChoice,
    User,
    Password,
    Reveal,
    Connect,
    Cancel,
}

fn net(part: Part) -> Id {
    Id::Net(part)
}

/// What the page asks of the shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Of the radio: on or off, a scan, disconnect.
    Radio(Request),
    /// Join a network (`credential` None: the remembered one); remember it
    /// when it works, joined by itself from then on when `auto`.
    Join { attempt: u32, ssid: String, security: Security, credential: Option<Credential>, hidden: bool, auto: bool },
    /// Leave the network joined (and don't join it again by itself until
    /// asked).
    Disconnect { ssid: String },
    Forget { ssid: String, security: Security },
    /// The Wi-Fi network (None: the cable) counts as metered or not.
    Metered { network: Option<(String, Security)>, on: bool },
    /// Open the sign-in page.
    SignIn(String),
    /// Check the internet again.
    CheckAgain,
}

/// Opened details ("…").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Details {
    Current,
    Cable(u8),
}

/// A join asked from the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joining {
    pub key: u64,
    pub ssid: String,
    pub attempt: u32,
    pub since: Instant,
}

/// The page's own state.
#[derive(Clone, Debug, Default)]
pub struct NetUi {
    /// The rows' keys in the order shown (kept across refreshes).
    pub order: Vec<u64>,
    /// The first row shown.
    pub scroll: usize,
    /// The row opened to join.
    pub open: Option<u64>,
    pub name: Edit,
    pub user: Edit,
    pub password: Edit,
    /// A hidden network's security, as chosen.
    pub security: Security,
    /// The password shown as typed.
    pub reveal: bool,
    pub auto: bool,
    pub joining: Option<Joining>,
    /// Why the opened row's join did not work (or what is missing).
    pub failed: Option<String>,
    pub details: Option<Details>,
    /// The Wi-Fi switch, on its way.
    pub switch: Option<Change>,
    pub switch_failed: Option<String>,
    pub last_scan: Option<Instant>,
}

/// The security a hidden network is asked with, in the order the choice
/// goes round.
const HIDDEN_SECURITY: [Security; 5] = [Security::Wpa2Personal, Security::Wpa3Personal, Security::Open, Security::Wpa2Enterprise, Security::Wpa3Enterprise];

/// A failure in plain words.
pub fn failure_words(failure: &Failure, ssid: &str) -> String {
    match failure {
        Failure::WrongPassword => format!("The password for {ssid} is not correct."),
        Failure::NotFound => format!("{ssid} isn't in range. Move closer to it, or check its name."),
        Failure::Refused => format!("{ssid} turned the connection down. Try again later."),
        Failure::TimedOut => format!("{ssid} didn't answer. Move closer to it, or try again."),
    }
}

/// A row's state in words.
fn row_state(entry: &Entry, known: bool, full: bool) -> String {
    let mut words = Vec::new();
    if entry.hidden() {
        words.push("Asks for its name".to_owned());
    } else if entry.security.open() {
        words.push("Open".to_owned());
    } else {
        words.push(if full { format!("Secured, {}", entry.security.label()) } else { "Secured".to_owned() });
    }
    if full {
        words.push(wifi::strength(entry.signal).to_owned());
    }
    if known {
        words.push("saved".into());
    }
    if entry.metered {
        words.push("metered".into());
    }
    words.join(", ")
}

/// A connection's state in words, by whether the internet is reached.
fn reach_words(connectivity: &Connectivity) -> &'static str {
    match connectivity {
        Connectivity::Internet => "Connected, internet",
        Connectivity::Local(_) => "Connected, no internet",
        Connectivity::SignIn { .. } => "Connected: sign in to use the internet",
        Connectivity::Checking => "Connected, checking the internet…",
        _ => "Connected",
    }
}

/// A cable's state in words.
pub fn cable_state(card: &CardStatus, connectivity: &Connectivity) -> String {
    match card {
        CardStatus { link: false, .. } => "No cable".into(),
        CardStatus { address: Some(_), .. } => reach_words(connectivity).into(),
        _ => "Getting an address…".into(),
    }
}

impl Quick {
    // ── Keeping up ───────────────────────────────────────────────────────

    /// The rows as heard now (the network joined left out), sorted.
    fn net_entries(&self) -> Vec<Entry> {
        let snap = &self.snap.net;
        if !snap.wifi.present || !snap.wifi.powered {
            return Vec::new();
        }
        let current = match &snap.wifi.state {
            State::Connected(link) => Some((link.ssid.clone(), link.security)),
            _ => None,
        };
        let entries = wlan::group(&snap.wifi.networks).into_iter().filter(|e| current.as_ref().is_none_or(|(ssid, security)| !(e.ssid == *ssid && e.security == *security))).collect();
        wlan::sort(entries, &snap.known)
    }

    /// The rows in the order shown.
    fn net_rows(&self) -> Vec<Entry> {
        let mut entries = self.net_entries();
        let order = &self.net.order;
        entries.sort_by_key(|e| order.iter().position(|&k| k == e.key()).unwrap_or(usize::MAX));
        entries
    }

    fn is_known(&self, entry: &Entry) -> bool {
        !entry.hidden() && self.snap.net.known.iter().any(|k| k.ssid == entry.ssid && k.security == entry.security)
    }

    /// The system was read again: keep the rows where the pointer and the
    /// keyboard are, follow a join and the switch.
    pub(super) fn net_follow(&mut self, now: Instant) {
        let fresh: Vec<u64> = self.net_entries().iter().map(Entry::key).collect();
        let row = |id: Option<Id>| match id {
            Some(Id::Net(Part::Row(k))) => Some(k),
            _ => None,
        };
        let pinned: Vec<u64> = [row(self.hot), row(self.focus.id), self.net.open].into_iter().flatten().collect();
        self.net.order = wlan::keep_place(&self.net.order, &fresh, &pinned);
        let wifi = self.snap.net.wifi.clone();
        if let Some(change) = self.net.switch {
            if wifi.powered == change.want || !wifi.present {
                self.net.switch = None;
            }
        }
        if let Some(joining) = self.net.joining.clone() {
            match (&wifi.state, &wifi.failure) {
                (State::Connected(link), _) if link.ssid == joining.ssid => {
                    // Joined: the row goes up to the top, closed.
                    // The keyboard on the row goes with it, to its
                    // Disconnect (seen in a VM: it fell back to Back).
                    let opened = self.net.open;
                    let on_row = match self.focus.id {
                        Some(Id::Net(Part::Row(key))) => Some(key) == opened,
                        Some(Id::Net(Part::Connect | Part::Cancel | Part::Password | Part::Reveal | Part::Auto | Part::Name | Part::User | Part::SecurityChoice)) => true,
                        _ => false,
                    };
                    self.net.joining = None;
                    self.net.open = None;
                    self.net.failed = None;
                    self.net.password = Edit::secret();
                    if on_row {
                        self.focus.id = Some(net(Part::Disconnect));
                    }
                }
                (_, Some((attempt, failure))) if *attempt == joining.attempt => {
                    self.net.joining = None;
                    self.net.failed = Some(failure_words(failure, &joining.ssid));
                    // What was typed stays, all of it chosen, to be fixed.
                    if *failure == Failure::WrongPassword {
                        self.net.password.select_all();
                        self.focus.id = Some(net(Part::Password));
                    }
                }
                _ => {}
            }
        }
        if self.net.open.is_some_and(|k| !fresh.contains(&k)) && self.net.joining.is_none() {
            self.net.open = None;
        }
        if !matches!(wifi.state, State::Connected(_)) && self.net.details == Some(Details::Current) {
            self.net.details = None;
        }
        let _ = now;
        self.net.scroll = self.net.scroll.min(fresh.len().saturating_sub(self.net_slots()));
    }

    /// Time passed: a switch the radio did not follow, a join that never
    /// ended. Whether the page changed.
    pub(super) fn net_tick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if let Some(change) = self.net.switch.filter(|c| now.duration_since(c.since) >= super::quick::CHANGE_TIMEOUT) {
            self.net.switch = None;
            self.net.switch_failed = Some(if change.want {
                "Wi-Fi didn't turn on: the Wi-Fi card isn't answering. Restart the computer, or check that the card is switched on.".into()
            } else {
                "Wi-Fi didn't turn off: the Wi-Fi card isn't answering.".into()
            });
            changed = true;
        }
        if let Some(joining) = self.net.joining.clone().filter(|j| now.duration_since(j.since) >= JOIN_TIMEOUT) {
            self.net.joining = None;
            self.net.failed = Some(failure_words(&Failure::TimedOut, &joining.ssid));
            changed = true;
        }
        changed
    }

    /// Whether to ask the radio to look for networks now (the page is
    /// open, the radio on, and it is time).
    pub fn net_scan_due(&mut self, now: Instant) -> bool {
        let wifi = &self.snap.net.wifi;
        if self.view != View::Network || !wifi.present || !wifi.powered {
            return false;
        }
        if self.net.last_scan.is_some_and(|at| now.duration_since(at) < SCAN_EVERY) {
            return false;
        }
        self.net.last_scan = Some(now);
        true
    }

    /// The Wi-Fi radio's state in words: what it is, or that it changes.
    pub fn wifi_state(&self) -> String {
        if let Some(change) = self.net.switch {
            return if change.want { "Turning on…" } else { "Turning off…" }.into();
        }
        let wifi = &self.snap.net.wifi;
        if !wifi.powered {
            return "Off".into();
        }
        match &wifi.state {
            State::Connected(link) => link.ssid.clone(),
            State::Connecting { ssid } => format!("Connecting to {ssid}…"),
            State::Disconnected => "On, not connected".into(),
        }
    }

    pub(super) fn wifi_on(&self) -> bool {
        self.snap.net.wifi.powered && self.net.switch.is_none()
    }

    // ── Layout ───────────────────────────────────────────────────────────

    /// Rows the list shows at once: as many as fit on the screen, at most
    /// `MAX_ROWS`, the same while the page is open (so the list never
    /// grows or shrinks under the pointer).
    pub(super) fn net_slots(&self) -> usize {
        let s = self.scale;
        let room = self.screen.1 - self.taskbar - 2 * s.px(panel::MARGIN);
        // Everything but the rows, with none.
        let mut items = Vec::new();
        let fixed = self.network_page_with(&mut items, 0, s.px(384) - 2 * s.px(12), 0, 0) + 2 * s.px(12) + s.px(44);
        let fit = ((room - fixed) / s.px(ROW_H)).max(1) as usize;
        fit.min(MAX_ROWS)
    }

    /// The page from `y`, between `left` and `right`. Returns the bottom.
    pub(super) fn network_page(&self, items: &mut Vec<Item<Id>>, left: i32, right: i32, y: i32) -> i32 {
        let slots = self.net_slots();
        self.network_page_with(items, left, right, y, slots)
    }

    fn network_page_with(&self, items: &mut Vec<Item<Id>>, left: i32, right: i32, mut y: i32, slots: usize) -> i32 {
        let s = self.scale;
        let line = s.px(LINE_H);
        let width = right - left;
        let snap = &self.snap.net;
        let wifi = &snap.wifi;
        let mut notes = 0u8;
        let mut note = |items: &mut Vec<Item<Id>>, y: &mut i32, text: String, state: &str| {
            let lines = panel::wrap(&text, width, TEXT, s).len().max(1) as i32;
            items.push(Item::new(net(Part::Note(notes)), Rect::sized(left, *y, width, lines * line), Role::Text, text, state));
            notes += 1;
            *y += lines * line + s.px(6);
        };
        let button = |items: &mut Vec<Item<Id>>, x: i32, y: i32, part: Part, label: &str, name: String| -> Rect {
            let w = panel::width(label, false, TEXT, s) + s.px(24);
            let r = Rect::sized(x, y, w, s.px(BUTTON_H));
            items.push(Item::new(net(part), r, Role::Button, name, ""));
            r
        };

        // Airplane mode.
        if self.snap.airplane && wifi.present {
            note(items, &mut y, "Airplane mode is on: Wi-Fi stays off.".into(), "");
            button(items, left, y, Part::AirplaneOff, "Turn off airplane mode", "Turn off airplane mode".into());
            y += s.px(BUTTON_H) + s.px(10);
        }

        // The cables.
        let cables = wlan::cables(&self.snap.cards, wifi);
        if self.snap.cards.is_empty() && !wifi.present {
            note(items, &mut y, "No network adapter was found.".into(), "");
        }
        for (n, card) in cables.iter().enumerate().take(4) {
            let n = n as u8;
            let r = Rect::sized(left, y, width, s.px(CABLE_H));
            let name = if cables.len() > 1 { format!("Ethernet {}", n + 1) } else { "Ethernet".into() };
            items.push(Item::new(net(Part::Cable(n)), r, Role::Text, name.clone(), cable_state(card, &snap.connectivity)));
            let more = Rect::sized(r.right - s.px(MORE_W) - s.px(6), r.top + (r.height() - s.px(BUTTON_H)) / 2, s.px(MORE_W), s.px(BUTTON_H));
            let open = self.net.details == Some(Details::Cable(n));
            items.push(Item::new(net(Part::CableMore(n)), more, Role::Button, format!("{name} properties"), if open { "expanded" } else { "collapsed" }));
            y += s.px(CABLE_H) + s.px(4);
            if open {
                for text in cable_details(card) {
                    note(items, &mut y, text, "detail");
                }
                let on = snap.cable_metered;
                items.push(Item::new(net(Part::CableMetered(n)), Rect::sized(left, y, width, s.px(SWITCH_H)), Role::Switch, "Metered connection", if on { "On" } else { "Off" }));
                y += s.px(SWITCH_H) + s.px(6);
            }
        }

        // Why there is no internet: by the connection in use, the cable
        // when it is in (seen in a VM: the words sat under an unplugged
        // cable while Wi-Fi was the one without internet).
        let cable_up = cables.iter().any(|c| c.link && c.address.is_some());
        if cable_up {
            y = self.net_advice(items, &mut note, left, y);
        }

        // Wi-Fi.
        if wifi.present {
            y += s.px(4);
            items.push(Item::new(net(Part::WifiSwitch), Rect::sized(left, y, width, s.px(SWITCH_H)), Role::Switch, "Wi-Fi", self.wifi_state_short()).disabled(self.net.switch.is_some() || self.snap.airplane));
            y += s.px(SWITCH_H) + s.px(6);
            if let Some(failed) = &self.net.switch_failed {
                note(items, &mut y, failed.clone(), "error");
            }
            if !wifi.powered {
                if !self.snap.airplane {
                    note(items, &mut y, "Wi-Fi is off. Turn it on to see the networks nearby.".into(), "");
                }
            } else {
                y = self.current_network(items, &mut note, left, right, y);
                if !cable_up && matches!(wifi.state, State::Connected(_)) {
                    y = self.net_advice(items, &mut note, left, y);
                }
                let rows = self.net_rows();
                let heading = if rows.is_empty() {
                    if wifi.scanning || self.net.last_scan.is_none() { "Looking for networks…" } else { "No other networks nearby." }
                } else {
                    "Networks nearby"
                };
                note(items, &mut y, heading.into(), "heading");
                let top = y;
                for entry in rows.iter().skip(self.net.scroll).take(slots) {
                    y = self.network_row(items, entry, left, right, y);
                }
                // The list's room stays the same whatever is heard.
                let shown = rows.len().saturating_sub(self.net.scroll).min(slots);
                y += (slots - shown) as i32 * s.px(ROW_H);
                if rows.len() > slots {
                    let first = self.net.scroll + 1;
                    let last = (self.net.scroll + slots).min(rows.len());
                    note(items, &mut y, format!("{first}-{last} of {}: scroll or use the arrow keys for more", rows.len()), "");
                }
                let _ = top;
            }
        }

        y += s.px(4);
        let label = "Network settings";
        items.push(Item::new(Id::Link(Section::Network), Rect::sized(left, y, panel::link_width(label, s), s.px(28)), Role::Link, label, ""));
        y + s.px(28)
    }

    /// No internet or a sign-in page, in words, with what to do; the
    /// proxy the internet is reached through. Returns the bottom.
    fn net_advice(&self, items: &mut Vec<Item<Id>>, note: &mut impl FnMut(&mut Vec<Item<Id>>, &mut i32, String, &str), left: i32, mut y: i32) -> i32 {
        let s = self.scale;
        let snap = &self.snap.net;
        let button = |items: &mut Vec<Item<Id>>, y: i32, part: Part, label: &str, name: String| {
            let w = panel::width(label, false, TEXT, s) + s.px(24);
            items.push(Item::new(net(part), Rect::sized(left, y, w, s.px(BUTTON_H)), Role::Button, name, ""));
        };
        match &snap.connectivity {
            Connectivity::SignIn { url } => {
                let cable_up = wlan::cables(&self.snap.cards, &snap.wifi).iter().any(|c| c.link && c.address.is_some());
                let network = match &snap.wifi.state {
                    State::Connected(link) if !cable_up => link.ssid.clone(),
                    _ => "the network".into(),
                };
                note(items, &mut y, format!("Sign in to {network}: it needs you to sign in on its page before you can use the internet."), "warning");
                button(items, y, Part::SignIn, &format!("Sign in to {network}"), format!("Sign in to {network}, opens {url} in the browser"));
                y += s.px(BUTTON_H) + s.px(10);
            }
            state @ Connectivity::Local(_) => {
                note(items, &mut y, state.advice().unwrap_or_default(), "warning");
                button(items, y, Part::CheckAgain, "Check again", "Check the internet connection again".into());
                y += s.px(BUTTON_H) + s.px(10);
            }
            _ => {}
        }
        if let Some(proxy) = &snap.proxy {
            note(items, &mut y, format!("The internet is reached through the proxy {proxy}."), "");
        }
        y
    }

    /// How wide the joined network's name and state may be in its row
    /// `r`: up to its buttons (seen in a VM: "Connected, checking the
    /// internet…, secured" ran under Disconnect).
    pub(super) fn current_text_room(&self, r: Rect) -> i32 {
        let s = self.scale;
        let connected = matches!(self.snap.net.wifi.state, State::Connected(_));
        let label = if connected { "Disconnect" } else { "Cancel" };
        let buttons = s.px(6) + if connected { s.px(MORE_W) + s.px(6) } else { 0 } + panel::width(label, false, TEXT, s) + s.px(20);
        r.width() - s.px(36) - buttons - s.px(8)
    }

    fn wifi_state_short(&self) -> String {
        match self.wifi_state() {
            state if self.net.switch.is_some() || state == "Off" => state,
            _ => "On".into(),
        }
    }

    /// The network joined, or being joined: its row, and its details when
    /// opened. Returns the bottom.
    fn current_network(&self, items: &mut Vec<Item<Id>>, note: &mut impl FnMut(&mut Vec<Item<Id>>, &mut i32, String, &str), left: i32, right: i32, mut y: i32) -> i32 {
        let s = self.scale;
        let width = right - left;
        let snap = &self.snap.net;
        let (ssid, state) = match &snap.wifi.state {
            State::Connected(link) => (link.ssid.clone(), {
                let mut words = reach_words(&snap.connectivity).to_owned();
                if !link.security.open() {
                    words.push_str(", secured");
                }
                words
            }),
            State::Connecting { ssid } => (ssid.clone(), "Connecting…".into()),
            State::Disconnected => return y,
        };
        let r = Rect::sized(left, y, width, s.px(CURRENT_H));
        items.push(Item::new(net(Part::Current), r, Role::Text, ssid.clone(), state));
        let h = s.px(BUTTON_H);
        let more = Rect::sized(r.right - s.px(6) - s.px(MORE_W), r.top + (r.height() - h) / 2, s.px(MORE_W), h);
        let connected = matches!(snap.wifi.state, State::Connected(_));
        let open = self.net.details == Some(Details::Current);
        if connected {
            items.push(Item::new(net(Part::CurrentMore), more, Role::Button, format!("{ssid} properties"), if open { "expanded" } else { "collapsed" }));
        }
        let label = if connected { "Disconnect" } else { "Cancel" };
        let w = panel::width(label, false, TEXT, s) + s.px(20);
        let right_edge = if connected { more.left - s.px(6) } else { r.right - s.px(6) };
        items.push(Item::new(net(Part::Disconnect), Rect::sized(right_edge - w, r.top + (r.height() - h) / 2, w, h), Role::Button, format!("{label} {ssid}"), ""));
        y += s.px(CURRENT_H) + s.px(6);
        if open {
            if let State::Connected(link) = &snap.wifi.state {
                for text in wifi_details(link, self.snap.cards.iter().find(|c| c.mac == snap.wifi.mac)) {
                    note(items, &mut y, text, "detail");
                }
                let known = snap.known.iter().find(|k| k.ssid == link.ssid && k.security == link.security);
                let on = link.metered || known.is_some_and(|k| k.metered);
                items.push(Item::new(net(Part::Metered), Rect::sized(left, y, width, s.px(SWITCH_H)), Role::Switch, "Metered connection", if on { "On" } else { "Off" }).disabled(link.metered));
                y += s.px(SWITCH_H) + s.px(4);
                if known.is_some() {
                    let label = "Forget";
                    let w = panel::width(label, false, TEXT, s) + s.px(24);
                    items.push(Item::new(net(Part::Forget), Rect::sized(left, y, w, s.px(BUTTON_H)), Role::Button, format!("Forget {}", link.ssid), ""));
                    y += s.px(BUTTON_H) + s.px(8);
                }
            }
        }
        y
    }

    /// A network's row, opened when it is the one chosen. Returns the
    /// bottom.
    fn network_row(&self, items: &mut Vec<Item<Id>>, entry: &Entry, left: i32, right: i32, mut y: i32) -> i32 {
        let s = self.scale;
        let width = right - left;
        let key = entry.key();
        let open = self.net.open == Some(key);
        let name = if entry.hidden() { "Hidden network".to_owned() } else { entry.ssid.clone() };
        let mut state = row_state(entry, self.is_known(entry), true);
        if open {
            state.push_str(", expanded");
        }
        items.push(Item::new(net(Part::Row(key)), Rect::sized(left, y, width, s.px(ROW_H)), Role::Button, name.clone(), state));
        y += s.px(ROW_H);
        if !open {
            return y;
        }
        let inner = left + s.px(12);
        let inner_w = right - inner - s.px(4);
        let line = s.px(LINE_H);
        let mut notes = 200u8;
        let mut note = |items: &mut Vec<Item<Id>>, y: &mut i32, text: String, state: &str| {
            let lines = panel::wrap(&text, inner_w, TEXT, s).len().max(1) as i32;
            items.push(Item::new(net(Part::Note(notes)), Rect::sized(inner, *y, inner_w, lines * line), Role::Text, text, state));
            notes += 1;
            *y += lines * line + s.px(6);
        };
        y += s.px(4);
        let joining = self.net.joining.as_ref().is_some_and(|j| j.key == key);
        let security = if entry.hidden() { self.net.security } else { entry.security };
        if entry.hidden() {
            items.push(Item::new(net(Part::Name), Rect::sized(inner, y, inner_w, s.px(FIELD_H)), Role::Edit, "Network name", self.net.name.text.clone()).disabled(joining));
            y += s.px(FIELD_H) + s.px(6);
            items.push(Item::new(net(Part::SecurityChoice), Rect::sized(inner, y, inner_w, s.px(BUTTON_H)), Role::Button, "Security", security.label()).disabled(joining));
            y += s.px(BUTTON_H) + s.px(6);
        }
        if security.open() {
            note(items, &mut y, "This is an open network: other people nearby might see what you send over it.".into(), "warning");
        }
        let known = self.is_known(entry);
        let ask_password = security.needs_password() && (!known || self.net.failed.is_some() || !self.net.password.text.is_empty());
        if ask_password {
            if security.enterprise() {
                items.push(Item::new(net(Part::User), Rect::sized(inner, y, inner_w, s.px(FIELD_H)), Role::Edit, "User name", self.net.user.text.clone()).disabled(joining));
                y += s.px(FIELD_H) + s.px(6);
            }
            let reveal_w = s.px(FIELD_H);
            let shown = if self.net.reveal { self.net.password.text.clone() } else { String::new() };
            items.push(Item::new(net(Part::Password), Rect::sized(inner, y, inner_w - reveal_w - s.px(4), s.px(FIELD_H)), Role::Edit, "Password", shown).disabled(joining));
            items.push(Item::new(net(Part::Reveal), Rect::sized(right - s.px(4) - reveal_w, y, reveal_w, s.px(FIELD_H)), Role::Toggle, "Show password", if self.net.reveal { "On" } else { "Off" }));
            y += s.px(FIELD_H) + s.px(6);
        }
        items.push(Item::new(net(Part::Auto), Rect::sized(inner, y, inner_w, s.px(26)), Role::Toggle, "Connect automatically", if self.net.auto { "On" } else { "Off" }).disabled(joining));
        y += s.px(26) + s.px(6);
        if let Some(failed) = &self.net.failed {
            note(items, &mut y, failed.clone(), "error");
        }
        let connect = if joining { "Connecting…" } else { "Connect" };
        let w = panel::width("Connecting…", false, TEXT, s) + s.px(24);
        items.push(Item::new(net(Part::Connect), Rect::sized(inner, y, w, s.px(BUTTON_H)), Role::Button, connect, "").disabled(joining));
        let cw = panel::width("Cancel", false, TEXT, s) + s.px(24);
        items.push(Item::new(net(Part::Cancel), Rect::sized(inner + w + s.px(8), y, cw, s.px(BUTTON_H)), Role::Button, "Cancel", ""));
        y + s.px(BUTTON_H) + s.px(10)
    }

    // ── Behaviour ────────────────────────────────────────────────────────

    /// The entry of a row's key.
    fn net_entry(&self, key: u64) -> Option<Entry> {
        self.net_entries().into_iter().find(|e| e.key() == key)
    }

    /// Turn the Wi-Fi radio on or off (the tile, the switch).
    pub(super) fn wifi_switch(&mut self, now: Instant) -> Outcome {
        let wifi = &self.snap.net.wifi;
        if self.net.switch.is_some() || !wifi.present || self.snap.airplane {
            return Outcome::Nothing;
        }
        let want = !wifi.powered;
        self.net.switch = Some(Change { want, since: now });
        self.net.switch_failed = None;
        Outcome::Net(Ask::Radio(Request::Power(want)))
    }

    /// Using a part of the page (a click, Space or Enter).
    pub(super) fn net_activate(&mut self, part: Part, now: Instant) -> Outcome {
        match part {
            Part::WifiSwitch => self.wifi_switch(now),
            Part::Row(key) => {
                if self.net.open == Some(key) {
                    if self.net.joining.is_none() {
                        self.net.open = None;
                        self.net.failed = None;
                    }
                    return self.net_relaid();
                }
                let Some(entry) = self.net_entry(key) else { return Outcome::Nothing };
                let known = self.snap.net.known.iter().find(|k| k.ssid == entry.ssid && k.security == entry.security && !entry.hidden());
                self.net.open = Some(key);
                self.net.failed = None;
                self.net.reveal = false;
                self.net.password = Edit::secret();
                self.net.user = Edit::default();
                self.net.name = Edit::default();
                self.net.security = Security::Wpa2Personal;
                // Secured networks are joined by themselves from then on;
                // open ones only when asked.
                self.net.auto = known.map_or(!entry.security.open() || entry.hidden(), |k| k.auto);
                let first = if entry.hidden() {
                    Part::Name
                } else if entry.security.enterprise() && known.is_none() {
                    Part::User
                } else if entry.security.needs_password() && known.is_none() {
                    Part::Password
                } else {
                    Part::Connect
                };
                self.focus.id = Some(net(first));
                self.net_relaid()
            }
            Part::Auto => {
                self.net.auto = !self.net.auto;
                Outcome::Redraw
            }
            Part::Reveal => {
                self.net.reveal = !self.net.reveal;
                self.net.password.set_revealed(self.net.reveal);
                Outcome::Redraw
            }
            Part::SecurityChoice => {
                let at = HIDDEN_SECURITY.iter().position(|s| *s == self.net.security).unwrap_or(0);
                self.net.security = HIDDEN_SECURITY[(at + 1) % HIDDEN_SECURITY.len()];
                self.net_relaid()
            }
            Part::Connect => self.net_connect(now),
            Part::Cancel => {
                let joining = self.net.joining.take();
                let key = self.net.open.take();
                self.net.failed = None;
                if let Some(key) = key {
                    self.focus.id = Some(net(Part::Row(key)));
                }
                self.place();
                match joining {
                    Some(_) => Outcome::Net(Ask::Radio(Request::Disconnect)),
                    None => Outcome::Redraw,
                }
            }
            Part::Disconnect => match &self.snap.net.wifi.state {
                State::Connected(link) => Outcome::Net(Ask::Disconnect { ssid: link.ssid.clone() }),
                State::Connecting { ssid } => {
                    self.net.joining = None;
                    Outcome::Net(Ask::Disconnect { ssid: ssid.clone() })
                }
                State::Disconnected => Outcome::Nothing,
            },
            Part::CurrentMore => {
                self.net.details = if self.net.details == Some(Details::Current) { None } else { Some(Details::Current) };
                self.net_relaid()
            }
            Part::CableMore(n) => {
                self.net.details = if self.net.details == Some(Details::Cable(n)) { None } else { Some(Details::Cable(n)) };
                self.net_relaid()
            }
            Part::Forget => match &self.snap.net.wifi.state {
                State::Connected(link) => {
                    self.net.details = None;
                    Outcome::Net(Ask::Forget { ssid: link.ssid.clone(), security: link.security })
                }
                _ => Outcome::Nothing,
            },
            Part::Metered => match &self.snap.net.wifi.state {
                State::Connected(link) => {
                    let on = self.snap.net.known.iter().any(|k| k.ssid == link.ssid && k.security == link.security && k.metered);
                    Outcome::Net(Ask::Metered { network: Some((link.ssid.clone(), link.security)), on: !on })
                }
                _ => Outcome::Nothing,
            },
            Part::CableMetered(_) => Outcome::Net(Ask::Metered { network: None, on: !self.snap.net.cable_metered }),
            Part::SignIn => match &self.snap.net.connectivity {
                Connectivity::SignIn { url } => Outcome::Net(Ask::SignIn(url.clone())),
                _ => Outcome::Nothing,
            },
            Part::CheckAgain => Outcome::Net(Ask::CheckAgain),
            Part::AirplaneOff => Outcome::Airplane(false),
            Part::Name | Part::User | Part::Password => Outcome::Redraw,
            Part::Note(_) | Part::Cable(_) | Part::Current => Outcome::Nothing,
        }
    }

    /// The page changed size: place it again, the focus kept.
    fn net_relaid(&mut self) -> Outcome {
        self.place();
        let items = self.items();
        self.focus.settle(&items);
        Outcome::Redraw
    }

    /// Connect the opened row: what was typed checked first.
    fn net_connect(&mut self, now: Instant) -> Outcome {
        let Some(key) = self.net.open else { return Outcome::Nothing };
        if self.net.joining.is_some() {
            return Outcome::Nothing;
        }
        let Some(entry) = self.net_entry(key) else { return Outcome::Nothing };
        let hidden = entry.hidden();
        let ssid = if hidden { self.net.name.text.trim().to_owned() } else { entry.ssid.clone() };
        let security = if hidden { self.net.security } else { entry.security };
        let say = |quick: &mut Quick, text: String, field: Part| {
            quick.net.failed = Some(text);
            quick.focus.id = Some(net(field));
            quick.net_relaid()
        };
        if ssid.is_empty() {
            return say(self, "Type the network's name.".into(), Part::Name);
        }
        let known = !hidden && self.is_known(&entry);
        let typed = self.net.password.text.clone();
        let credential = if !security.needs_password() {
            Some(Credential::None)
        } else if known && typed.is_empty() && self.net.failed.is_none() {
            // The remembered one.
            None
        } else if security.enterprise() {
            if self.net.user.text.trim().is_empty() {
                return say(self, "Type your user name for this network.".into(), Part::User);
            }
            Some(Credential::User { name: self.net.user.text.trim().to_owned(), password: typed })
        } else if typed.chars().count() < security.shortest_password() {
            let text = if typed.is_empty() {
                format!("Type the password for {ssid}.")
            } else {
                format!("That password is too short: {} passwords have at least {} characters.", security.label(), security.shortest_password())
            };
            return say(self, text, Part::Password);
        } else {
            Some(Credential::Password(typed))
        };
        let attempt = wlan::next_attempt();
        self.net.failed = None;
        self.net.joining = Some(Joining { key, ssid: ssid.clone(), attempt, since: now });
        self.place();
        Outcome::Net(Ask::Join { attempt, ssid, security, credential, hidden, auto: self.net.auto })
    }

    /// The field that has the keyboard (if it can be typed in now), where
    /// it is and where its text is.
    pub(super) fn net_text_box(&self) -> Option<(&Edit, Rect, Look)> {
        let Some(Id::Net(part @ (Part::Password | Part::User | Part::Name))) = self.focus.id else { return None };
        let item = self.items().into_iter().find(|i| i.id == net(part) && i.enabled)?;
        let edit = match part {
            Part::Password => &self.net.password,
            Part::User => &self.net.user,
            _ => &self.net.name,
        };
        Some((edit, item.rect, field_look(item.rect, self.scale)))
    }

    pub(super) fn net_text_box_mut(&mut self) -> Option<&mut Edit> {
        let Some(Id::Net(part @ (Part::Password | Part::User | Part::Name))) = self.focus.id else { return None };
        if !self.items().iter().any(|i| i.id == net(part) && i.enabled) {
            return None;
        }
        Some(match part {
            Part::Password => &mut self.net.password,
            Part::User => &mut self.net.user,
            _ => &mut self.net.name,
        })
    }

    /// A key on the page, before the panel's own keys: typing in a field,
    /// Enter to connect, Esc to close an opened row, the arrows past the
    /// list's ends to scroll it. None: the panel's keys go on.
    pub(super) fn net_key(&mut self, key: Key, mods: Mods, now: Instant) -> Option<Outcome> {
        let focused = self.focus.id;
        if let Some(Id::Net(field @ (Part::Password | Part::User | Part::Name))) = focused {
            let enabled = self.items().iter().any(|i| i.id == net(field) && i.enabled);
            match key {
                Key::Enter => return Some(self.net_connect(now)),
                Key::Escape | Key::Tab | Key::Up | Key::Down => {}
                _ if enabled => {
                    let edit = match field {
                        Part::Password => &mut self.net.password,
                        Part::User => &mut self.net.user,
                        _ => &mut self.net.name,
                    };
                    if edit.key(key, mods) {
                        self.focus.ring = true;
                        return Some(Outcome::Redraw);
                    }
                }
                _ => {}
            }
        }
        if key == Key::Escape && self.net.open.is_some() && self.net.joining.is_none() {
            let open = self.net.open.take();
            self.net.failed = None;
            self.focus = Focus { id: open.map(|k| net(Part::Row(k))), ring: true };
            return Some(self.net_relaid());
        }
        if let (Some(Id::Net(Part::Row(at))), true, Key::Up | Key::Down) = (focused, self.focus.ring, key) {
            let rows: Vec<u64> = self.net_rows().iter().map(Entry::key).collect();
            let index = rows.iter().position(|&k| k == at)?;
            let slots = self.net_slots();
            if key == Key::Down && index + 1 < rows.len() && index + 1 >= self.net.scroll + slots && self.net.open.is_none() {
                self.net.scroll += 1;
                self.focus.id = Some(net(Part::Row(rows[index + 1])));
                return Some(Outcome::Redraw);
            }
            if key == Key::Up && index > 0 && index == self.net.scroll {
                self.net.scroll -= 1;
                self.focus.id = Some(net(Part::Row(rows[index - 1])));
                return Some(Outcome::Redraw);
            }
        }
        None
    }

    /// The wheel over the page scrolls the list. Whether it took it.
    pub(super) fn net_wheel(&mut self, lines: i32) -> bool {
        let rows = self.net_rows().len();
        let max = rows.saturating_sub(self.net_slots());
        if max == 0 || lines == 0 || self.net.open.is_some() {
            return false;
        }
        self.net.scroll = (self.net.scroll as i32 - lines.signum()).clamp(0, max as i32) as usize;
        true
    }

    // ── Drawing ──────────────────────────────────────────────────────────

    pub(super) fn paint_net(&self, p: &mut Painter<'_>, item: &Item<Id>, part: Part) {
        let s = self.scale;
        let r = item.rect;
        let hot = self.hot == Some(item.id);
        let focused = self.focus.id == Some(item.id);
        match part {
            Part::Note(_) => {
                let color = match item.state.as_str() {
                    "error" => theme::error(),
                    "warning" => theme::warning(),
                    "heading" => theme::text(),
                    _ => theme::text_secondary(),
                };
                for (n, line) in panel::wrap(&item.name, r.width(), TEXT, s).iter().enumerate() {
                    panel::text(p, r.left, r.top + n as i32 * s.px(LINE_H), line, color, item.state == "heading", TEXT, s);
                }
            }
            Part::Cable(n) => {
                theme::rounded_box(p, r, s.px(6), theme::well(), theme::border());
                let card = wlan::cables(&self.snap.cards, &self.snap.net.wifi).get(n as usize).map(|c| (*c).clone()).unwrap_or_default();
                let icon = icons::network(if card.link && card.address.is_some() { wlan::Shown::Cable(wlan::Reach::of(&self.snap.net.connectivity)) } else { wlan::Shown::Disconnected }, false);
                icons::draw(p, &icon, r.left + s.px(10), r.top + (r.height() - s.px(16)) / 2, s.px(16), false);
                let room = r.width() - s.px(MORE_W) - s.px(48);
                panel::text(p, r.left + s.px(36), r.top + s.px(5), &panel::fit(&item.name, room, true, TEXT, s), theme::text(), true, TEXT, s);
                panel::text(p, r.left + s.px(36), r.top + s.px(23), &panel::fit(&item.state, room, false, TEXT, s), theme::text_secondary(), false, TEXT, s);
            }
            Part::Current => {
                theme::rounded_box(p, r, s.px(6), theme::selection(), theme::accent());
                let bars = match &self.snap.net.wifi.state {
                    State::Connected(link) => wifi::bars(link.signal),
                    _ => 0,
                };
                wifi_glyph(p, Rect::sized(r.left + s.px(10), r.top + (r.height() - s.px(18)) / 2, s.px(18), s.px(18)), bars, theme::on_accent(), 0x7C8BAA);
                let room = self.current_text_room(r);
                panel::text(p, r.left + s.px(36), r.top + s.px(7), &panel::fit(&item.name, room, true, TEXT, s), theme::on_accent(), true, TEXT, s);
                panel::text(p, r.left + s.px(36), r.top + s.px(26), &panel::fit(&item.state, room, false, TEXT, s), theme::on_accent(), false, TEXT, s);
            }
            Part::Row(key) => {
                let open = self.net.open == Some(key);
                if open || hot {
                    theme::rounded(p, r, s.px(6), if open { theme::raised() } else { theme::menu_hot() });
                }
                let entry = self.net_entry(key);
                let (bars, secured) = entry.as_ref().map_or((0, false), |e| (wifi::bars(e.signal), !e.security.open()));
                let glyph = Rect::sized(r.left + s.px(10), r.top + (r.height() - s.px(18)) / 2, s.px(18), s.px(18));
                wifi_glyph(p, glyph, bars, theme::text(), theme::border());
                if secured {
                    lock(p, Rect::sized(glyph.right - s.px(6), glyph.bottom - s.px(8), s.px(7), s.px(8)), s);
                }
                let room = r.width() - s.px(48);
                panel::text(p, r.left + s.px(36), r.top + s.px(4), &panel::fit(&item.name, room, true, TEXT, s), theme::text(), true, TEXT, s);
                // The security in words under the pointer or the keyboard;
                // short otherwise.
                let words = match &entry {
                    Some(e) => row_state(e, self.is_known(e), hot || focused),
                    None => String::new(),
                };
                panel::text(p, r.left + s.px(36), r.top + s.px(21), &panel::fit(&words, room, false, TEXT, s), theme::text_secondary(), false, TEXT, s);
            }
            Part::WifiSwitch | Part::Metered | Part::CableMetered(_) => {
                if hot {
                    theme::rounded(p, r, s.px(6), theme::menu_hot());
                }
                panel::text_in(p, r, r.left + s.px(4), &item.name, theme::text(), part == Part::WifiSwitch, s);
                let on = match part {
                    Part::WifiSwitch => self.wifi_on(),
                    _ => item.state == "On",
                };
                panel::switch(p, Rect::new(r.left, r.top, r.right - s.px(4), r.bottom), on, item.enabled, &item.state, s);
            }
            Part::Auto | Part::Reveal => {
                let on = item.state == "On";
                if part == Part::Reveal {
                    panel::face(p, r, on, hot, s);
                    eye(p, r, if on { theme::on_accent() } else { theme::text() }, s);
                } else {
                    if hot {
                        theme::rounded(p, r, s.px(4), theme::menu_hot());
                    }
                    let b = s.px(16);
                    let boxr = Rect::sized(r.left + s.px(2), r.top + (r.height() - b) / 2, b, b);
                    theme::rounded_box(p, boxr, s.px(3), if on { theme::accent_strong() } else { theme::well() }, if on { theme::accent_strong() } else { theme::text_secondary() });
                    if on {
                        tick(p, boxr, s);
                    }
                    let color = if item.enabled { theme::text() } else { theme::text_secondary() };
                    panel::text_in(p, r, boxr.right + s.px(8), &item.name, color, false, s);
                }
            }
            Part::Name | Part::User | Part::Password => {
                let edit = match part {
                    Part::Password => &self.net.password,
                    Part::User => &self.net.user,
                    _ => &self.net.name,
                };
                self.paint_field(p, r, edit, focused, &item.name);
            }
            Part::SecurityChoice => {
                panel::face(p, r, false, hot, s);
                panel::text_in(p, r, r.left + s.px(8), &format!("Security: {}", item.state), theme::text(), false, s);
                panel::chevron(p, Rect::new(r.right - s.px(24), r.top, r.right, r.bottom), panel::Point::Right, theme::text(), s);
            }
            Part::CableMore(_) | Part::CurrentMore => {
                let on_accent = part == Part::CurrentMore;
                if hot {
                    theme::rounded(p, r, s.px(6), if on_accent { theme::accent_strong() } else { theme::menu_hot() });
                }
                let color = if on_accent { theme::on_accent() } else { theme::text() };
                let (cx, cy) = (r.left + r.width() / 2, r.top + r.height() / 2);
                let dot = s.px(3).max(2);
                for dx in [-s.px(6), 0, s.px(6)] {
                    p.fill(Rect::sized(cx + dx - dot / 2, cy - dot / 2, dot, dot), color);
                }
            }
            _ => {
                // A button.
                let primary = matches!(part, Part::Connect | Part::SignIn);
                let fill = if primary && item.enabled { theme::accent_strong() } else if hot { theme::menu_hot() } else { theme::raised() };
                let on_current = part == Part::Disconnect && matches!(self.snap.net.wifi.state, State::Connected(_) | State::Connecting { .. });
                theme::rounded_box(p, r, s.px(6), fill, if primary { theme::accent_strong() } else { theme::border() });
                let label = match part {
                    Part::Disconnect => item.name.split(' ').next().unwrap_or("").to_owned(),
                    Part::Forget => "Forget".into(),
                    Part::SignIn => item.name.split(',').next().unwrap_or("").to_owned(),
                    Part::CheckAgain => "Check again".into(),
                    _ => item.name.clone(),
                };
                let color = if !item.enabled {
                    theme::text_disabled()
                } else if primary || on_current {
                    theme::on_accent()
                } else {
                    theme::text()
                };
                let w = panel::width(&label, false, TEXT, s);
                panel::text_in(p, r, r.left + (r.width() - w) / 2, &label, color, false, s);
            }
        }
    }

    /// A text field: its words (a password as dots), the caret when it has
    /// the keyboard, its name inside while it is empty.
    fn paint_field(&self, p: &mut Painter<'_>, r: Rect, edit: &Edit, focused: bool, name: &str) {
        let s = self.scale;
        theme::rounded_box(p, r, s.px(4), theme::well(), if focused { theme::accent() } else { theme::border() });
        let look = field_look(r, s);
        if edit.text.is_empty() && !focused {
            panel::text(p, look.x, look.y, name, theme::text_secondary(), false, TEXT, s);
            return;
        }
        edit.paint(p, &look, theme::text(), focused);
    }
}

/// Where a field's text is, in the field `r` (for drawing it and for
/// presses in it).
pub fn field_look(r: Rect, s: Scale) -> Look {
    let size = s.text(TEXT);
    let height = crate::win32::user::face_height(size, false);
    Look { x: r.left + s.px(8), y: r.top + (r.height() - height) / 2, width: r.width() - s.px(16), size }
}

/// A cable's properties, a line each.
fn cable_details(card: &CardStatus) -> Vec<String> {
    let mut lines = Vec::new();
    match card.address {
        Some((address, prefix)) => lines.push(format!("Address: {address}/{prefix}{}", if card.dhcp { " (automatic)" } else { "" })),
        None => lines.push("Address: none yet".into()),
    }
    if let Some(gateway) = card.gateway {
        lines.push(format!("Router: {gateway}"));
    }
    if !card.dns.is_empty() {
        let dns: Vec<String> = card.dns.iter().map(|d| d.to_string()).collect();
        lines.push(format!("Name servers: {}", dns.join(", ")));
    }
    if let Some(speed) = card.speed {
        lines.push(format!("Speed: {}", speed_words(speed)));
    }
    let m = card.mac;
    lines.push(format!("Hardware address: {:02X}-{:02X}-{:02X}-{:02X}-{:02X}-{:02X} ({})", m[0], m[1], m[2], m[3], m[4], m[5], card.driver));
    lines
}

/// A Wi-Fi network's properties, a line each.
fn wifi_details(link: &wifi::Link, card: Option<&CardStatus>) -> Vec<String> {
    let mut lines = vec![
        format!("Security: {}", link.security.label()),
        format!("Signal: {} ({} dBm), {}", wifi::strength(link.signal), link.signal, wifi::band(link.frequency)),
    ];
    if link.rate > 0 {
        lines.push(format!("Speed: {} Mbit/s", link.rate));
    }
    if let Some((address, prefix)) = card.and_then(|c| c.address) {
        lines.push(format!("Address: {address}/{prefix}"));
    }
    lines
}

fn speed_words(bits: u64) -> String {
    if bits >= 1_000_000_000 && bits % 1_000_000_000 == 0 {
        format!("{} Gbit/s", bits / 1_000_000_000)
    } else {
        format!("{} Mbit/s", bits / 1_000_000)
    }
}

/// Wi-Fi's fan in `rect`: a dot and three arcs, the first `bars` of the
/// four in `lit`, the rest in `dim` (so the level is told by shape).
pub fn wifi_glyph(p: &mut Painter<'_>, rect: Rect, bars: u8, lit: Rgb, dim: Rgb) {
    for (x, y, ring) in wifi_pixels(rect.width().min(rect.height())) {
        p.pixel(rect.left + x, rect.top + y, if ring < bars { lit } else { dim });
    }
}

/// The fan's pixels in a square of `size`: (x, y, ring 0-3).
pub fn wifi_pixels(size: i32) -> Vec<(i32, i32, u8)> {
    let mut out = Vec::new();
    let size_f = size as f32;
    let (cx, base) = (size_f / 2.0, size_f - 1.0);
    let step = size_f / 4.0;
    let thick = (step * 0.55).max(1.0);
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - cx;
            let dy = base - (y as f32 + 0.5) + 0.5;
            if dy < 0.0 {
                continue;
            }
            let d = (dx * dx + dy * dy).sqrt();
            // Inside the fan's quarter (45 degrees each side).
            if dx.abs() > dy + 0.5 {
                continue;
            }
            if d < step * 0.75 {
                out.push((x, y, 0));
                continue;
            }
            for ring in 1..4u8 {
                let outer = step * (ring as f32 + 1.0);
                if d <= outer && d > outer - thick {
                    out.push((x, y, ring));
                }
            }
        }
    }
    out
}

/// A padlock: a shackle over a body.
fn lock(p: &mut Painter<'_>, r: Rect, s: panel::Scale) {
    let body_h = r.height() * 5 / 8;
    let body = Rect::new(r.left, r.bottom - body_h, r.right, r.bottom);
    p.fill(body, theme::warning());
    let t = (s.0 / 100).max(1);
    let shackle = Rect::new(r.left + r.width() / 5, r.top, r.right - r.width() / 5, body.top + 1);
    for n in 0..t {
        p.hline(shackle.left, shackle.right - 1, shackle.top + n, theme::warning());
        p.vline(shackle.left + n, shackle.top, shackle.bottom, theme::warning());
        p.vline(shackle.right - 1 - n, shackle.top, shackle.bottom, theme::warning());
    }
}

/// An eye (show the password).
fn eye(p: &mut Painter<'_>, r: Rect, color: Rgb, s: panel::Scale) {
    let (cx, cy) = (r.left + r.width() / 2, r.top + r.height() / 2);
    let w = s.px(7);
    for dx in -w..=w {
        let h = ((w * w - dx * dx) as f32).sqrt() as i32 * 4 / 7;
        p.pixel(cx + dx, cy - h, color);
        p.pixel(cx + dx, cy + h, color);
    }
    let pupil = s.px(2).max(1);
    p.fill(Rect::new(cx - pupil, cy - pupil, cx + pupil + 1, cy + pupil + 1), color);
}

/// A tick in a check box.
fn tick(p: &mut Painter<'_>, r: Rect, s: panel::Scale) {
    let t = (s.0 / 100).max(1) + 1;
    let (x0, y0) = (r.left + r.width() / 5, r.top + r.height() / 2);
    let short = r.width() / 4;
    for i in 0..=short {
        p.fill(Rect::sized(x0 + i, y0 + i - t / 2, t, t), theme::on_accent());
    }
    let long = r.width() / 2;
    for i in 0..=long {
        p.fill(Rect::sized(x0 + short + i, y0 + short - i - t / 2, t, t), theme::on_accent());
    }
}

#[cfg(test)]
mod tests;
