//! Wi-Fi's side of the shell, and the network as the taskbar shows it:
//!
//! - **Remembered networks** ([`Profile`]): kept per computer in
//!   `C:\WINDOWS\system32\config\WLANSVC`, which no program may open
//!   (`security::access`), their passwords sealed with a key of the
//!   computer's own (`WLANKEY`, beside it), as Windows keeps its WLAN
//!   profiles' keys encrypted for the system alone.
//! - **The list** the panel shows: one row per network name (several
//!   access points of one name heard once, at the strongest), hidden
//!   networks as one row, known networks first, then by signal
//!   ([`group`], [`sort`]); a refresh keeps the row under the pointer or
//!   the keyboard where it is ([`keep_place`]).
//! - **The automatic choice** ([`choose`]): the best known network that may
//!   be joined by itself, the one chosen by hand last first; never an open
//!   network the user did not ask to join by itself.
//! - **The icon and its tip** ([`shown`], [`tip`]): a cable, Wi-Fi with its
//!   signal in four steps, disconnected, airplane mode, and whether the
//!   internet is there (`netcfg::ncsi`).
//! - **Metered** connections: a Wi-Fi network the user marked (or a phone's
//!   hotspot that says so), or the cable (`DefaultMediaCost`, as Windows
//!   keeps it).
//!
//! Everything but the store is plain functions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::volume::{parse_path, Volume};
use crate::platform::netcard::CardStatus;
use crate::platform::wifi::{self, Credential, Network, Request, Security, State, Status};
use crate::win32::netcfg::ncsi::Connectivity;
use crate::win32::security::sha256;

/// Where the remembered networks are kept, and the key their passwords
/// are sealed with: the kernel's alone.
pub const STORE: &str = "C:\\WINDOWS\\system32\\config\\WLANSVC";
pub const KEY_FILE: &str = "C:\\WINDOWS\\system32\\config\\WLANKEY";
/// Whether the cable counts as metered: Windows' default cost of a kind
/// of connection (1 unrestricted, 2 metered).
pub const MEDIA_COST: &str = crate::win32::netcfg::status::MEDIA_COST;

// ── Remembered networks ─────────────────────────────────────────────────

/// A network the computer remembers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub ssid: String,
    pub security: Security,
    pub credential: Credential,
    /// Joined by itself when heard.
    pub auto: bool,
    /// Counted as metered (by the user's choice).
    pub metered: bool,
    /// It does not announce its name.
    pub hidden: bool,
    /// When the user last chose it by hand (grows with each choice): the
    /// automatic choice prefers the latest.
    pub chosen: u64,
}

impl Profile {
    /// Whether `entry` (a row of the list) is this network.
    pub fn matches(&self, entry: &Entry) -> bool {
        if entry.ssid.is_empty() {
            self.hidden && entry.security == self.security
        } else {
            entry.ssid == self.ssid && entry.security == self.security
        }
    }

    /// What the panel may know of it (not its password).
    pub fn known(&self) -> Known {
        Known { ssid: self.ssid.clone(), security: self.security, auto: self.auto, metered: self.metered, hidden: self.hidden }
    }
}

/// A remembered network as the panel sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Known {
    pub ssid: String,
    pub security: Security,
    pub auto: bool,
    pub metered: bool,
    pub hidden: bool,
}

/// `data` sealed with `key` and `nonce`: the nonce, the data XORed with
/// HMAC-SHA256(key, "enc") in counter mode, and an HMAC-SHA256 of both
/// (key, "mac") so a changed byte is noticed.
pub fn seal(key: &[u8; 32], nonce: &[u8; 16], data: &[u8]) -> Vec<u8> {
    let (enc, mac) = (sha256::hmac(key, b"enc"), sha256::hmac(key, b"mac"));
    let mut out = nonce.to_vec();
    out.extend(stream(&enc, nonce, data));
    let tag = sha256::hmac(&mac, &out);
    out.extend_from_slice(&tag);
    out
}

/// What `seal` sealed, if it is whole and `key` is the key.
pub fn open(key: &[u8; 32], sealed: &[u8]) -> Option<Vec<u8>> {
    if sealed.len() < 16 + 32 {
        return None;
    }
    let (enc, mac) = (sha256::hmac(key, b"enc"), sha256::hmac(key, b"mac"));
    let (body, tag) = sealed.split_at(sealed.len() - 32);
    if !sha256::equal(&sha256::hmac(&mac, body), tag) {
        return None;
    }
    let nonce: [u8; 16] = body[..16].try_into().ok()?;
    Some(stream(&enc, &nonce, &body[16..]))
}

fn stream(key: &[u8], nonce: &[u8; 16], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for (block, chunk) in data.chunks(32).enumerate() {
        let mut input = nonce.to_vec();
        input.extend_from_slice(&(block as u32).to_be_bytes());
        let pad = sha256::hmac(key, &input);
        out.extend(chunk.iter().zip(pad.iter()).map(|(a, b)| a ^ b));
    }
    out
}

fn credential_bytes(credential: &Credential) -> Vec<u8> {
    match credential {
        Credential::None => Vec::new(),
        Credential::Password(p) => format!("p{p}").into_bytes(),
        Credential::User { name, password } => format!("u{name}\n{password}").into_bytes(),
    }
}

fn credential_of(bytes: &[u8]) -> Credential {
    let text = String::from_utf8_lossy(bytes);
    match text.split_at_checked(1) {
        Some(("p", password)) => Credential::Password(password.to_owned()),
        Some(("u", rest)) => {
            let (name, password) = rest.split_once('\n').unwrap_or((rest, ""));
            Credential::User { name: name.to_owned(), password: password.to_owned() }
        }
        _ => Credential::None,
    }
}

/// The profiles as the store keeps them: a line each, the name in hex,
/// the credential sealed. `nonce` gives a fresh nonce for each.
pub fn serialize(profiles: &[Profile], key: &[u8; 32], mut nonce: impl FnMut() -> [u8; 16]) -> String {
    let mut text = String::from("# OTW's remembered Wi-Fi networks (the system's alone)\n");
    for p in profiles {
        let secret = seal(key, &nonce(), &credential_bytes(&p.credential));
        text.push_str(&format!(
            "ssid={};security={};auto={};metered={};hidden={};chosen={};secret={}\n",
            sha256::hex(p.ssid.as_bytes()),
            p.security.key(),
            u8::from(p.auto),
            u8::from(p.metered),
            u8::from(p.hidden),
            p.chosen,
            sha256::hex(&secret)
        ));
    }
    text
}

/// The profiles from the store's text (a line that does not read, or
/// whose secret does not open with `key`, keeps no password).
pub fn parse(text: &str, key: &[u8; 32]) -> Vec<Profile> {
    let mut profiles = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let field = |name: &str| line.split(';').find_map(|f| f.strip_prefix(name)?.strip_prefix('='));
        let Some(ssid) = field("ssid").and_then(sha256::unhex).and_then(|b| String::from_utf8(b).ok()) else { continue };
        let flag = |name: &str| field(name) == Some("1");
        let credential = field("secret").and_then(sha256::unhex).and_then(|s| open(key, &s)).map(|b| credential_of(&b)).unwrap_or_default();
        profiles.push(Profile {
            ssid,
            security: field("security").and_then(Security::parse).unwrap_or_default(),
            credential,
            auto: flag("auto"),
            metered: flag("metered"),
            hidden: flag("hidden"),
            chosen: field("chosen").and_then(|c| c.parse().ok()).unwrap_or(0),
        });
    }
    profiles
}

/// The computer's own key for the store (made the first time).
fn machine_key(volume: &Volume) -> [u8; 32] {
    let path = parse_path(KEY_FILE);
    if let Some(key) = volume.read(&path).ok().and_then(|b| sha256::unhex(String::from_utf8_lossy(&b).trim())).and_then(|b| b.try_into().ok()) {
        return key;
    }
    let key: [u8; 32] = crate::win32::security::store::random(32).try_into().expect("32 bytes");
    let _ = volume.create_dir(&parse_path("C:\\WINDOWS\\system32\\config"));
    let _ = volume.write(&path, sha256::hex(&key).as_bytes());
    key
}

/// The remembered networks.
pub fn load(volume: &Volume) -> Vec<Profile> {
    match volume.read(&parse_path(STORE)) {
        Ok(bytes) => parse(&String::from_utf8_lossy(&bytes), &machine_key(volume)),
        Err(_) => Vec::new(),
    }
}

/// Keep `profiles`.
pub fn save(volume: &Volume, profiles: &[Profile]) {
    let key = machine_key(volume);
    let text = serialize(profiles, &key, || crate::win32::security::store::random(16).try_into().expect("16 bytes"));
    let _ = volume.write(&parse_path(STORE), text.as_bytes());
}

/// `profile` remembered (in place of one of its name and security), as
/// the one chosen by hand last when `by_hand`.
pub fn remember(profiles: &mut Vec<Profile>, mut profile: Profile, by_hand: bool) {
    let latest = profiles.iter().map(|p| p.chosen).max().unwrap_or(0);
    let old = profiles.iter().position(|p| p.ssid == profile.ssid && p.security == profile.security);
    if by_hand {
        profile.chosen = latest + 1;
    } else if let Some(i) = old {
        profile.chosen = profiles[i].chosen;
    }
    match old {
        Some(i) => profiles[i] = profile,
        None => profiles.push(profile),
    }
}

/// Forget the network `ssid` (of any security).
pub fn forget(profiles: &mut Vec<Profile>, ssid: &str, security: Security) -> bool {
    let before = profiles.len();
    profiles.retain(|p| !(p.ssid == ssid && p.security == security));
    profiles.len() != before
}

// ── The list ────────────────────────────────────────────────────────────

/// A row of the list: a network name and how it is secured, at its
/// strongest access point. An empty name: every hidden network, as one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub ssid: String,
    pub security: Security,
    pub signal: i8,
    pub frequency: u32,
    /// An access point of it says it is metered.
    pub metered: bool,
    /// Access points heard.
    pub points: usize,
}

impl Entry {
    pub fn hidden(&self) -> bool {
        self.ssid.is_empty()
    }

    /// The row's key: stays the same for the same network across scans.
    pub fn key(&self) -> u64 {
        key(&self.ssid, self.security)
    }
}

/// A network's key (FNV-1a of its name and security; hidden networks
/// share one).
pub fn key(ssid: &str, security: Security) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let security = if ssid.is_empty() { "" } else { security.key() };
    for byte in ssid.bytes().chain([0]).chain(security.bytes()) {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// The networks heard as rows: one per name and security (the strongest
/// access point's signal), every hidden network in one.
pub fn group(networks: &[Network]) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for n in networks {
        let found = entries.iter_mut().find(|e| e.ssid == n.ssid && (n.ssid.is_empty() || e.security == n.security));
        match found {
            Some(e) => {
                e.points += 1;
                e.metered |= n.metered;
                if n.signal > e.signal {
                    e.signal = n.signal;
                    e.frequency = n.frequency;
                    if n.ssid.is_empty() {
                        e.security = n.security;
                    }
                }
            }
            None => entries.push(Entry { ssid: n.ssid.clone(), security: n.security, signal: n.signal, frequency: n.frequency, metered: n.metered, points: 1 }),
        }
    }
    entries
}

/// The rows in the order shown: known networks first, then by signal,
/// then by name; the hidden networks' row last.
pub fn sort(mut entries: Vec<Entry>, known: &[Known]) -> Vec<Entry> {
    let is_known = |e: &Entry| known.iter().any(|k| !e.hidden() && k.ssid == e.ssid && k.security == e.security);
    entries.sort_by(|a, b| {
        a.hidden()
            .cmp(&b.hidden())
            .then(is_known(b).cmp(&is_known(a)))
            .then(b.signal.cmp(&a.signal))
            .then_with(|| crate::win32::collate::compare(&a.ssid, &b.ssid))
    });
    entries
}

/// The rows' order after a refresh: `fresh` (sorted), but each of
/// `pinned` (the row under the pointer, the one with the keyboard, the
/// one opened) that was shown and still is stays at its place, so a row
/// never moves away from under the pointer.
pub fn keep_place(shown: &[u64], fresh: &[u64], pinned: &[u64]) -> Vec<u64> {
    let mut out: Vec<Option<u64>> = vec![None; fresh.len()];
    for &pin in pinned {
        if !fresh.contains(&pin) || out.contains(&Some(pin)) {
            continue;
        }
        if let Some(at) = shown.iter().position(|&k| k == pin) {
            let at = at.min(fresh.len() - 1);
            if out[at].is_none() {
                out[at] = Some(pin);
            }
        }
    }
    let placed: Vec<u64> = out.iter().flatten().copied().collect();
    let mut rest = fresh.iter().copied().filter(|k| !placed.contains(k));
    out.into_iter().map(|slot| slot.or_else(|| rest.next()).expect("as many as fresh")).collect()
}

// ── Joining by itself ───────────────────────────────────────────────────

/// The network to join by itself, if any: a known network heard that may
/// be joined automatically (open ones only when the user asked so), not
/// one the user just left (`skip`); the one chosen by hand last first,
/// then the strongest.
pub fn choose<'a>(entries: &[Entry], profiles: &'a [Profile], skip: &[String]) -> Option<&'a Profile> {
    profiles
        .iter()
        .filter(|p| p.auto && !skip.iter().any(|s| *s == p.ssid))
        .filter_map(|p| entries.iter().filter(|e| p.matches(e)).map(|e| e.signal).max().map(|signal| (p, signal)))
        // Too weak to hold: not by itself.
        .filter(|(_, signal)| wifi::bars(*signal) > 0)
        .max_by_key(|(p, signal)| (p.chosen, *signal))
        .map(|(p, _)| p)
}

/// The join request for a remembered network.
pub fn join(profile: &Profile, attempt: u32) -> Request {
    Request::Connect { attempt, ssid: profile.ssid.clone(), security: profile.security, credential: profile.credential.clone(), hidden: profile.hidden }
}

/// Airplane mode and the Wi-Fi radio: on turns it off (remembering it was
/// on), off turns it back on if airplane mode turned it off.
pub fn airplane(on: bool, wifi: &Status, remembered: bool) -> (Vec<Request>, bool) {
    if !wifi.present {
        return (Vec::new(), if on { false } else { remembered });
    }
    if on {
        (if wifi.powered { vec![Request::Power(false)] } else { Vec::new() }, wifi.powered)
    } else {
        (if remembered && !wifi.powered { vec![Request::Power(true)] } else { Vec::new() }, false)
    }
}

/// A number for each join asked (failures name it).
pub fn next_attempt() -> u32 {
    static NEXT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(1);
    NEXT.fetch_add(1, core::sync::atomic::Ordering::Relaxed)
}

// ── What the taskbar shows ──────────────────────────────────────────────

/// Whether the internet is reached, for the icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Not known (nobody checks, or not yet): connected, that is all.
    Unknown,
    Internet,
    NoInternet,
    SignIn,
}

impl Reach {
    pub fn of(connectivity: &Connectivity) -> Self {
        match connectivity {
            Connectivity::Internet => Self::Internet,
            Connectivity::SignIn { .. } => Self::SignIn,
            Connectivity::Local(_) => Self::NoInternet,
            _ => Self::Unknown,
        }
    }
}

/// The network icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// Not connected (no cable, Wi-Fi off or joined to nothing).
    Disconnected,
    Airplane,
    Cable(Reach),
    Wifi { bars: u8, reach: Reach },
    /// Joining a Wi-Fi network.
    Connecting,
}

/// The cards that are cables (not the Wi-Fi card).
pub fn cables<'a>(cards: &'a [CardStatus], wifi: &Status) -> Vec<&'a CardStatus> {
    cards.iter().filter(|c| !wifi.present || c.mac != wifi.mac).collect()
}

/// A cable that is connected (a link and an address).
fn cable_up(cards: &[CardStatus], wifi: &Status) -> Option<CardStatus> {
    cables(cards, wifi).into_iter().find(|c| c.link && c.address.is_some()).cloned()
}

/// What the icon shows; None when the computer has no network card and
/// no Wi-Fi (no icon).
pub fn shown(cards: &[CardStatus], wifi: &Status, connectivity: &Connectivity, airplane: bool) -> Option<Shown> {
    if cards.is_empty() && !wifi.present {
        return None;
    }
    let reach = Reach::of(connectivity);
    if cable_up(cards, wifi).is_some() {
        return Some(Shown::Cable(reach));
    }
    if airplane {
        return Some(Shown::Airplane);
    }
    Some(match &wifi.state {
        State::Connected(link) if wifi.present && wifi.powered => Shown::Wifi { bars: wifi::bars(link.signal), reach },
        State::Connecting { .. } if wifi.present && wifi.powered => Shown::Connecting,
        _ => Shown::Disconnected,
    })
}

/// The icon's tip: the state in a few words ("HomeNet, strong signal,
/// internet"). "Internet" only once the internet check answered: while it
/// runs the tip says so, and when nothing checks it names the connection
/// without claiming more than a link and an address (#1707).
pub fn tip(cards: &[CardStatus], wifi: &Status, connectivity: &Connectivity, airplane: bool) -> String {
    let Some(shown) = shown(cards, wifi, connectivity, airplane) else { return String::new() };
    let reach = |name: &str, detail: String| match connectivity {
        Connectivity::Internet => format!("{name}{detail}, internet"),
        Connectivity::Local(_) => format!("{name}{detail}: no internet"),
        Connectivity::SignIn { .. } => format!("{name}: no internet (the network needs you to sign in)"),
        Connectivity::Checking => format!("{name}{detail}, checking the internet…"),
        Connectivity::Unknown | Connectivity::NoNetwork => format!("{name}{detail}"),
    };
    match shown {
        Shown::Cable(_) => {
            let card = cable_up(cards, wifi).expect("connected");
            // The address while the internet is not known to answer: what
            // there is instead.
            let detail = match (connectivity, card.address) {
                (Connectivity::Unknown | Connectivity::Checking | Connectivity::NoNetwork, Some((address, _))) => format!(" ({address})"),
                _ => String::new(),
            };
            reach("Ethernet", detail)
        }
        Shown::Wifi { .. } => {
            let State::Connected(link) = &wifi.state else { unreachable!() };
            reach(&link.ssid, format!(", {}", wifi::strength(link.signal)))
        }
        Shown::Connecting => match &wifi.state {
            State::Connecting { ssid } => format!("Connecting to {ssid}…"),
            _ => "Connecting…".into(),
        },
        Shown::Airplane => "Airplane mode".into(),
        Shown::Disconnected => {
            let cables = cables(cards, wifi);
            let mut why = Vec::new();
            if let Some(card) = cables.first() {
                why.push(if card.link { "Ethernet: waiting for an address" } else { "no cable" });
            }
            if wifi.present {
                why.push(if wifi.powered { "no Wi-Fi network joined" } else { "Wi-Fi is off" });
            }
            let why = why.join(", ");
            if why.starts_with("Ethernet") {
                why
            } else {
                format!("Not connected: {why}")
            }
        }
    }
}

/// What identifies the network the computer is on, for the connectivity
/// check (a change means a new check): each connected card's address and
/// gateway, and the Wi-Fi network's name. None: on no network.
pub fn network_identity(cards: &[CardStatus], wifi: &Status) -> Option<String> {
    let mut parts: Vec<String> = cards
        .iter()
        .filter(|c| c.link && c.address.is_some())
        .map(|c| format!("{:02x?} {:?} {:?}", c.mac, c.address, c.gateway))
        .collect();
    if let State::Connected(link) = &wifi.state {
        parts.push(format!("wifi {}", link.ssid));
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// Whether the connection in use is metered: the cable (when it is the
/// one used) by `cable_metered`, else the Wi-Fi network by the user's
/// choice or its own announcement.
pub fn metered(cards: &[CardStatus], wifi: &Status, known: &[Known], cable_metered: bool) -> bool {
    if cable_up(cards, wifi).is_some() {
        return cable_metered;
    }
    match &wifi.state {
        State::Connected(link) => link.metered || known.iter().any(|k| k.ssid == link.ssid && k.security == link.security && k.metered),
        _ => false,
    }
}

// ── The shell's side ────────────────────────────────────────────────────

use super::net_panel::{self, Ask, NetSnap};
use super::Shell;
use crate::win32::netcfg::{self, ncsi};
use crate::win32::registry;
use std::time::{Duration, Instant};

/// How long after a failed or finished try the system tries again to join
/// a known network by itself.
pub const AUTO_EVERY: Duration = Duration::from_secs(15);

/// A join on its way: what to remember when it works.
#[derive(Clone, Debug)]
struct Pending {
    attempt: u32,
    profile: Profile,
    /// The user chose it (else the system did, by itself).
    by_hand: bool,
    since: Instant,
}

/// The shell's Wi-Fi and connectivity state.
#[derive(Default)]
pub struct Service {
    /// The remembered networks, read on first use.
    profiles: std::cell::RefCell<Option<Vec<Profile>>>,
    pending: Option<Pending>,
    /// Networks the user left: not joined by themselves again until chosen.
    skip: Vec<String>,
    /// The connectivity check (none: nobody checks, as in tests).
    monitor: Option<ncsi::Monitor>,
    /// When the system last tried to join by itself.
    auto_at: Option<Instant>,
    /// The network a sign-in page was announced for.
    announced: Option<String>,
}

impl Shell {
    /// Check the internet after each change of network (the desktop on
    /// the bare-metal kernel): the probes go out over the network.
    pub fn enable_network_check(&mut self) {
        self.net.monitor = Some(ncsi::Monitor::over_network());
    }

    /// Check the internet with `monitor` (tests give one with a fake
    /// probe).
    pub fn set_network_check(&mut self, monitor: ncsi::Monitor) {
        self.net.monitor = Some(monitor);
    }

    /// What the last check found.
    pub fn connectivity(&self) -> Connectivity {
        self.net.monitor.as_ref().map(|m| m.state().clone()).unwrap_or_default()
    }

    fn net_hkcu(&self) -> String {
        self.user.clone().unwrap_or_else(crate::win32::security::Token::legacy).hkcu().join("\\")
    }

    /// The remembered networks.
    pub fn wifi_profiles(&self) -> Vec<Profile> {
        let mut cached = self.net.profiles.borrow_mut();
        if cached.is_none() {
            *cached = Some(self.volume.as_ref().map(load).unwrap_or_default());
        }
        cached.clone().unwrap_or_default()
    }

    fn set_wifi_profiles(&self, profiles: Vec<Profile>) {
        if let Some(volume) = &self.volume {
            save(volume, &profiles);
        }
        *self.net.profiles.borrow_mut() = Some(profiles);
    }

    /// Whether the cable counts as metered (`DefaultMediaCost`).
    pub fn cable_metered(&self) -> bool {
        registry::query(MEDIA_COST, "Ethernet").and_then(|(_, d)| Some(u32::from_le_bytes(d.get(..4)?.try_into().ok()?))) == Some(2)
    }

    /// The network as the panel's Network page shows it.
    pub(super) fn net_snapshot(&self) -> NetSnap {
        let config = ncsi::Config::load();
        NetSnap {
            wifi: wifi::status(),
            connectivity: self.connectivity(),
            known: self.wifi_profiles().iter().map(Profile::known).collect(),
            cable_metered: self.cable_metered(),
            proxy: ncsi::proxy_of(&self.net_hkcu(), &config).map(|(h, p)| format!("{h}:{p}")),
        }
    }

    /// Whether the connection in use is metered, for the shell's own
    /// update check and for programs (`netcfg::status`: NLM's cost,
    /// `GetNetworkConnectivityHint`, #574).
    fn publish_metered(&mut self) {
        let metered = self.on_metered();
        self.updates.metered = metered;
        crate::win32::netcfg::status::set_metered(metered);
    }

    /// Whether the connection in use is metered now.
    pub fn on_metered(&self) -> bool {
        let known: Vec<Known> = self.wifi_profiles().iter().map(Profile::known).collect();
        metered(&netcfg::cards(), &wifi::status(), &known, self.cable_metered())
    }

    /// What the taskbar's network icon shows (None: no icon).
    pub(super) fn network_shown(&self) -> Option<Shown> {
        if self.login.is_some() {
            return None;
        }
        shown(&super::network::tray_cards(), &wifi::status(), &self.connectivity(), self.airplane_saved().0)
    }

    /// The network icon's tip.
    pub(super) fn network_tip(&self) -> String {
        tip(&super::network::tray_cards(), &wifi::status(), &self.connectivity(), self.airplane_saved().0)
    }

    /// What the Network page asked.
    pub(super) fn net_ask(&mut self, ask: Ask) {
        match ask {
            Ask::Radio(request) => wifi::request(request),
            Ask::Join { attempt, ssid, security, credential, hidden, auto } => {
                let saved = self.wifi_profiles().into_iter().find(|p| p.ssid == ssid && p.security == security);
                let credential = credential.or_else(|| saved.as_ref().map(|p| p.credential.clone())).unwrap_or_default();
                let profile = Profile { ssid: ssid.clone(), security, credential, auto, hidden, metered: saved.is_some_and(|p| p.metered), chosen: 0 };
                self.net.skip.retain(|s| *s != ssid);
                wifi::request(join(&profile, attempt));
                self.net.pending = Some(Pending { attempt, profile, by_hand: true, since: crate::shell::now() });
            }
            Ask::Disconnect { ssid } => {
                // Left by hand: not joined again by itself until chosen.
                if !self.net.skip.contains(&ssid) {
                    self.net.skip.push(ssid);
                }
                self.net.pending = None;
                wifi::request(Request::Disconnect);
            }
            Ask::Forget { ssid, security } => {
                let mut profiles = self.wifi_profiles();
                forget(&mut profiles, &ssid, security);
                self.set_wifi_profiles(profiles);
                if matches!(&wifi::status().state, State::Connected(link) if link.ssid == ssid) {
                    wifi::request(Request::Disconnect);
                }
            }
            Ask::Metered { network: Some((ssid, security)), on } => {
                let mut profiles = self.wifi_profiles();
                match profiles.iter_mut().find(|p| p.ssid == ssid && p.security == security) {
                    Some(p) => p.metered = on,
                    // Joined, not remembered (it never is for long): kept now.
                    None => profiles.push(Profile { ssid, security, metered: on, ..Profile::default() }),
                }
                self.set_wifi_profiles(profiles);
            }
            Ask::Metered { network: None, on } => {
                registry::set(MEDIA_COST, "Ethernet", 4, &(if on { 2u32 } else { 1 }).to_le_bytes());
                registry::flush();
            }
            Ask::SignIn(url) => {
                self.close_panel(false);
                self.run_command(&url, false);
                if let Some(monitor) = &mut self.net.monitor {
                    monitor.again();
                }
            }
            Ask::CheckAgain => {
                if let Some(monitor) = &mut self.net.monitor {
                    monitor.again();
                }
            }
        }
        self.publish_metered();
    }

    /// Time passed: a join's end, joining a known network by itself, the
    /// connectivity check, a sign-in page to announce. Whether the screen
    /// changed.
    pub(super) fn tick_net(&mut self, now: Instant) -> bool {
        let wifi = wifi::status();
        let airplane = self.airplane_saved().0;
        let mut changed = false;
        // A join's end.
        if let Some(pending) = self.net.pending.clone() {
            match (&wifi.state, &wifi.failure) {
                (State::Connected(link), _) if link.ssid == pending.profile.ssid => {
                    let mut profiles = self.wifi_profiles();
                    remember(&mut profiles, pending.profile.clone(), pending.by_hand);
                    self.set_wifi_profiles(profiles);
                    self.net.pending = None;
                    changed = true;
                }
                (_, Some((attempt, _))) if *attempt == pending.attempt => {
                    // Joined by itself and turned down (a password changed):
                    // not again until the user chooses it.
                    if !pending.by_hand && !self.net.skip.contains(&pending.profile.ssid) {
                        self.net.skip.push(pending.profile.ssid.clone());
                    }
                    self.net.pending = None;
                    changed = true;
                }
                _ if now.duration_since(pending.since) >= net_panel::JOIN_TIMEOUT => self.net.pending = None,
                _ => {}
            }
        }
        // Joining by itself.
        let idle = wifi.present && wifi.powered && !airplane && wifi.state == State::Disconnected && self.net.pending.is_none();
        if idle && self.net.auto_at.is_none_or(|at| now.duration_since(at) >= AUTO_EVERY) {
            self.net.auto_at = Some(now);
            let profiles = self.wifi_profiles();
            if let Some(profile) = choose(&group(&wifi.networks), &profiles, &self.net.skip) {
                let attempt = next_attempt();
                wifi::request(join(profile, attempt));
                self.net.pending = Some(Pending { attempt, profile: profile.clone(), by_hand: false, since: now });
                changed = true;
            }
        }
        // Is there internet?
        let cards = netcfg::cards();
        let identity = network_identity(&cards, &wifi);
        let hkcu = self.net_hkcu();
        let checked = match &mut self.net.monitor {
            Some(monitor) => monitor.tick(identity.clone(), |config| ncsi::proxy_of(&hkcu, config), now),
            None => false,
        };
        changed |= checked;
        // A sign-in page, told once per network (after logging on, when it
        // was found on the logon screen).
        let connectivity = self.connectivity();
        if !matches!(connectivity, Connectivity::SignIn { .. } | Connectivity::Checking | Connectivity::Unknown) {
            // Signed in, or off the network: a sign-in page after this
            // (the cable back in, the portal's time up) is told again.
            self.net.announced = None;
        }
        if let Connectivity::SignIn { url } = connectivity {
            if identity.is_some() && self.net.announced != identity && self.login.is_none() {
                self.net.announced = identity.clone();
                let name = match &wifi.state {
                    State::Connected(link) if cables(&cards, &wifi).iter().all(|c| !(c.link && c.address.is_some())) => link.ssid.clone(),
                    _ => "the network".into(),
                };
                // A notice from "Network" (#499): the network's icon as the
                // taskbar shows it; a click opens the page.
                let icon = self.network_shown().map(|shown| super::icons::network(shown, wifi.present));
                let notice = super::notice::Notice::new(super::notice::App::network(), &format!("Sign in to {name}"), "This network needs you to sign in before you can use the internet. Click to open its page.")
                    .glyph(super::icons::Builtin::Network)
                    .icon(icon)
                    .action(super::notice::Action::Open(url.clone()))
                    .seconds(super::updates::TOAST_SECONDS);
                self.post_notice(notice);
                changed = true;
                // As Windows does: the browser opens at the page by
                // itself, when there is one to open it.
                if self.url_handler(&url).is_some() {
                    self.run_command(&url, false);
                }
            }
        }
        self.publish_metered();
        changed
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::platform::wifi::Link;
    use crate::win32::netcfg::ncsi::Limit;
    use std::net::Ipv4Addr;

    fn heard(ssid: &str, n: u8, signal: i8, security: Security) -> Network {
        Network { ssid: ssid.into(), bssid: [2, 0, 0, 0, 0, n], signal, security, frequency: 2412, metered: false }
    }

    fn profile(ssid: &str, security: Security, auto: bool, chosen: u64) -> Profile {
        Profile { ssid: ssid.into(), security, credential: Credential::Password("pw".into()), auto, chosen, ..Profile::default() }
    }

    #[test]
    fn a_name_on_several_access_points_shows_once_and_hidden_networks_as_one_row() {
        let rows = group(&[
            heard("HomeNet", 1, -70, Security::Wpa3Personal),
            heard("HomeNet", 2, -45, Security::Wpa3Personal),
            heard("", 3, -60, Security::Wpa2Personal),
            heard("", 4, -50, Security::Open),
            // The same name, secured otherwise: another network.
            heard("HomeNet", 5, -80, Security::Open),
        ]);
        assert_eq!(rows.len(), 3);
        assert_eq!((rows[0].signal, rows[0].points), (-45, 2), "the strongest access point's signal");
        assert!(rows[1].hidden() && rows[1].points == 2);
        assert_ne!(rows[0].key(), rows[2].key());
        assert_eq!(key("", Security::Open), key("", Security::Wpa2Personal), "the hidden row keeps its key");
    }

    #[test]
    fn known_networks_come_first_then_the_strongest_and_hidden_last() {
        let rows = group(&[
            heard("Strong", 1, -40, Security::Wpa2Personal),
            heard("Weak", 2, -85, Security::Wpa2Personal),
            heard("", 3, -30, Security::Wpa2Personal),
            heard("Mine", 4, -75, Security::Wpa3Personal),
            heard("Also strong", 5, -40, Security::Open),
        ]);
        let known = [Known { ssid: "Mine".into(), security: Security::Wpa3Personal, ..Known::default() }];
        let names: Vec<String> = sort(rows, &known).into_iter().map(|e| e.ssid).collect();
        assert_eq!(names, ["Mine", "Also strong", "Strong", "Weak", ""]);
    }

    #[test]
    fn a_refresh_never_moves_the_row_under_the_pointer_or_the_keyboard() {
        // Shown A B C D; now sorted D A C B; the pointer is on C (third).
        assert_eq!(keep_place(&[1, 2, 3, 4], &[4, 1, 3, 2], &[3]), [4, 1, 3, 2]);
        assert_eq!(keep_place(&[1, 2, 3, 4], &[3, 4, 1, 2], &[3]), [4, 1, 3, 2], "C stays third");
        // The pointer and the keyboard on two rows.
        assert_eq!(keep_place(&[1, 2, 3], &[3, 2, 1], &[1, 3]), [1, 2, 3]);
        // A pinned row that went, a new row that came, a list that shrank.
        assert_eq!(keep_place(&[1, 2, 3], &[5, 1], &[3]), [5, 1]);
        assert_eq!(keep_place(&[1, 2, 3, 4], &[4, 3], &[4]), [3, 4], "past the end: the last place");
        assert_eq!(keep_place(&[], &[2, 1], &[]), [2, 1]);
    }

    #[test]
    fn the_automatic_choice_takes_the_last_chosen_by_hand_and_never_an_open_network_unasked() {
        let rows = group(&[heard("Home", 1, -70, Security::Wpa2Personal), heard("Work", 2, -40, Security::Wpa2Personal), heard("Cafe", 3, -30, Security::Open)]);
        let mut profiles = vec![profile("Home", Security::Wpa2Personal, true, 5), profile("Work", Security::Wpa2Personal, true, 2)];
        assert_eq!(choose(&rows, &profiles, &[]).map(|p| p.ssid.as_str()), Some("Home"), "chosen by hand last, though weaker");
        assert_eq!(choose(&rows, &profiles, &["Home".into()]).map(|p| p.ssid.as_str()), Some("Work"), "not the one just left");
        profiles[0].auto = false;
        profiles[1].auto = false;
        assert_eq!(choose(&rows, &profiles, &[]), None);
        // An open network the user joined without "Connect automatically".
        profiles.push(Profile { ssid: "Cafe".into(), security: Security::Open, auto: false, chosen: 9, ..Profile::default() });
        assert_eq!(choose(&rows, &profiles, &[]), None);
        profiles[2].auto = true;
        assert_eq!(choose(&rows, &profiles, &[]).map(|p| p.ssid.as_str()), Some("Cafe"), "asked to");
        // Not heard, or too weak: nothing.
        assert_eq!(choose(&group(&[heard("Cafe", 3, -95, Security::Open)]), &profiles, &[]), None);
        assert_eq!(choose(&[], &profiles, &[]), None);
        // A hidden network matches the hidden row of its security.
        let hidden = vec![Profile { ssid: "Secret".into(), security: Security::Wpa2Personal, auto: true, hidden: true, ..Profile::default() }];
        assert!(choose(&group(&[heard("", 7, -50, Security::Wpa2Personal)]), &hidden, &[]).is_some());
        assert_eq!(join(&hidden[0], 7), Request::Connect { attempt: 7, ssid: "Secret".into(), security: Security::Wpa2Personal, credential: Credential::None, hidden: true });
    }

    #[test]
    fn remembering_by_hand_makes_a_network_the_latest_choice() {
        let mut profiles = vec![profile("Home", Security::Wpa2Personal, true, 3)];
        remember(&mut profiles, profile("Work", Security::Wpa2Personal, true, 0), true);
        assert_eq!(profiles[1].chosen, 4);
        remember(&mut profiles, Profile { metered: true, ..profile("Home", Security::Wpa2Personal, true, 0) }, false);
        assert_eq!((profiles.len(), profiles[0].chosen, profiles[0].metered), (2, 3, true), "changed, not chosen");
        assert!(forget(&mut profiles, "Home", Security::Wpa2Personal));
        assert!(!forget(&mut profiles, "Home", Security::Wpa2Personal));
        assert_eq!(profiles.len(), 1);
    }

    #[test]
    fn passwords_are_kept_sealed_and_a_changed_byte_or_another_key_opens_nothing() {
        let key = [7u8; 32];
        let sealed = seal(&key, &[1; 16], b"correct horse battery staple, and more than one block of it");
        assert_eq!(open(&key, &sealed).as_deref(), Some(&b"correct horse battery staple, and more than one block of it"[..]));
        assert!(!sealed.windows(7).any(|w| w == b"correct"), "not in the clear");
        let mut changed = sealed.clone();
        changed[20] ^= 1;
        assert_eq!(open(&key, &changed), None);
        assert_eq!(open(&[8u8; 32], &sealed), None);
        assert_eq!(open(&key, &sealed[..20]), None);
        // The store's text: every field back, the password only with the key.
        let profiles = vec![
            Profile { ssid: "Home; Net=1".into(), security: Security::Wpa3Personal, credential: Credential::Password("pa;ss=word".into()), auto: true, metered: true, hidden: false, chosen: 4 },
            Profile { ssid: "Corp".into(), security: Security::Wpa2Enterprise, credential: Credential::User { name: "alice".into(), password: "x".into() }, hidden: true, ..Profile::default() },
            Profile { ssid: "Cafe".into(), security: Security::Open, ..Profile::default() },
        ];
        let mut n = 0u8;
        let text = serialize(&profiles, &key, || {
            n += 1;
            [n; 16]
        });
        assert!(!text.contains("pa;ss") && !text.contains("alice"), "{text}");
        assert_eq!(parse(&text, &key), profiles);
        let other: Vec<Credential> = parse(&text, &[9; 32]).into_iter().map(|p| p.credential).collect();
        assert_eq!(other, [Credential::None, Credential::None, Credential::None]);
    }

    #[test]
    fn the_store_is_on_drive_c_with_a_key_of_the_computers_own() {
        let dir = crate::win32::crt::TestDir::new("wlan-store").kept();
        let volume = Volume::Host(dir.join("C"));
        std::fs::create_dir_all(dir.join("C")).unwrap();
        assert!(load(&volume).is_empty());
        let profiles = vec![profile("Home", Security::Wpa2Personal, true, 1)];
        save(&volume, &profiles);
        assert_eq!(load(&volume), profiles);
        let stored = std::fs::read_to_string(dir.join("C/WINDOWS/system32/config/WLANSVC")).unwrap();
        assert!(!stored.contains("Home") && stored.contains(&sha256::hex(b"Home")));
        assert!(dir.join("C/WINDOWS/system32/config/WLANKEY").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn airplane_mode_turns_wifi_off_and_back_as_it_was() {
        let on = Status { present: true, powered: true, ..Status::default() };
        let off = Status { powered: false, ..on.clone() };
        assert_eq!(airplane(true, &on, false), (vec![Request::Power(false)], true));
        assert_eq!(airplane(false, &off, true), (vec![Request::Power(true)], false));
        assert_eq!(airplane(true, &off, false), (Vec::new(), false));
        assert_eq!(airplane(false, &off, false), (Vec::new(), false), "it was off: it stays off");
        assert_eq!(airplane(true, &Status::default(), false), (Vec::new(), false));
    }

    fn cable(link: bool, address: bool) -> CardStatus {
        CardStatus { driver: "virtio-net".into(), mac: [0x52, 0x54, 0, 0x12, 0x34, 0x56], link, address: address.then_some((Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() }
    }

    fn radio(state: State, powered: bool) -> Status {
        Status { present: true, mac: [2, 0x57, 0x49, 0x46, 0x49, 1], powered, state, ..Status::default() }
    }

    fn joined(ssid: &str, signal: i8) -> State {
        State::Connected(Link { ssid: ssid.into(), signal, security: Security::Wpa3Personal, ..Link::default() })
    }

    #[test]
    fn the_icon_tells_cable_wifi_and_its_signal_disconnected_airplane_and_no_internet() {
        let none = Status::default();
        let internet = Connectivity::Internet;
        let local = Connectivity::Local(Limit::NoWayOut);
        let portal = Connectivity::SignIn { url: "http://portal/".into() };
        assert_eq!(shown(&[], &none, &internet, false), None, "nothing: no icon");
        assert_eq!(shown(&[cable(true, true)], &none, &internet, false), Some(Shown::Cable(Reach::Internet)));
        assert_eq!(shown(&[cable(true, true)], &none, &local, false), Some(Shown::Cable(Reach::NoInternet)));
        assert_eq!(shown(&[cable(false, false)], &none, &Connectivity::NoNetwork, false), Some(Shown::Disconnected));
        assert_eq!(shown(&[], &radio(joined("HomeNet", -60), true), &internet, false), Some(Shown::Wifi { bars: 3, reach: Reach::Internet }));
        assert_eq!(shown(&[], &radio(joined("TrainWiFi", -80), true), &portal, false), Some(Shown::Wifi { bars: 1, reach: Reach::SignIn }));
        assert_eq!(shown(&[], &radio(State::Connecting { ssid: "X".into() }, true), &Connectivity::Checking, false), Some(Shown::Connecting));
        assert_eq!(shown(&[], &radio(State::Disconnected, false), &Connectivity::NoNetwork, true), Some(Shown::Airplane));
        // A cable and Wi-Fi at once: the cable is the one used.
        assert_eq!(shown(&[cable(true, true)], &radio(joined("HomeNet", -40), true), &internet, false), Some(Shown::Cable(Reach::Internet)));
        // The Wi-Fi card's own card is not a cable.
        let wifi_card = CardStatus { mac: [2, 0x57, 0x49, 0x46, 0x49, 1], link: true, address: Some((Ipv4Addr::new(192, 168, 1, 5), 24)), ..CardStatus::default() };
        assert_eq!(shown(&[wifi_card], &radio(joined("HomeNet", -40), true), &internet, false), Some(Shown::Wifi { bars: 4, reach: Reach::Internet }));
    }

    #[test]
    fn the_tip_says_the_state_in_a_few_words() {
        let tip_of = |cards: &[CardStatus], wifi: &Status, c: Connectivity, airplane: bool| tip(cards, wifi, &c, airplane);
        assert_eq!(tip_of(&[], &radio(joined("HomeNet", -60), true), Connectivity::Internet, false), "HomeNet, strong signal, internet");
        assert_eq!(tip_of(&[], &radio(joined("HomeNet", -60), true), Connectivity::Local(Limit::NoNames), false), "HomeNet, strong signal: no internet");
        assert_eq!(tip_of(&[], &radio(joined("TrainWiFi", -60), true), Connectivity::SignIn { url: String::new() }, false), "TrainWiFi: no internet (the network needs you to sign in)");
        assert_eq!(tip_of(&[cable(true, true)], &Status::default(), Connectivity::Internet, false), "Ethernet, internet");
        assert_eq!(tip_of(&[cable(true, true)], &Status::default(), Connectivity::Unknown, false), "Ethernet (10.0.2.15)");
        assert_eq!(tip_of(&[cable(true, true)], &Status::default(), Connectivity::Checking, false), "Ethernet (10.0.2.15), checking the internet…");
        assert_eq!(tip_of(&[cable(true, true)], &Status::default(), Connectivity::Local(Limit::NoWayOut), false), "Ethernet: no internet");
        assert_eq!(tip_of(&[], &radio(joined("HomeNet", -60), true), Connectivity::Checking, false), "HomeNet, strong signal, checking the internet…");
        assert_eq!(tip_of(&[], &radio(joined("HomeNet", -60), true), Connectivity::Unknown, false), "HomeNet, strong signal");
        assert_eq!(tip_of(&[cable(false, false)], &Status::default(), Connectivity::NoNetwork, false), "Not connected: no cable");
        assert_eq!(tip_of(&[cable(false, false)], &radio(State::Disconnected, false), Connectivity::NoNetwork, false), "Not connected: no cable, Wi-Fi is off");
        assert_eq!(tip_of(&[cable(true, false)], &Status::default(), Connectivity::NoNetwork, false), "Ethernet: waiting for an address");
        assert_eq!(tip_of(&[], &radio(State::Disconnected, false), Connectivity::NoNetwork, true), "Airplane mode");
        assert_eq!(tip_of(&[], &radio(State::Connecting { ssid: "Cafe".into() }, true), Connectivity::Checking, false), "Connecting to Cafe…");
    }

    #[test]
    fn the_tip_follows_a_cable_from_plugged_in_to_unplugged_and_never_claims_the_internet_early() {
        let steps = [
            // Plugged in, no address yet.
            (cable(true, false), Connectivity::NoNetwork, "Ethernet: waiting for an address"),
            // An address, the check not started yet.
            (cable(true, true), Connectivity::Unknown, "Ethernet (10.0.2.15)"),
            // The check is asked, no answer yet.
            (cable(true, true), Connectivity::Checking, "Ethernet (10.0.2.15), checking the internet…"),
            // The answer arrives.
            (cable(true, true), Connectivity::Internet, "Ethernet, internet"),
            // A later check fails.
            (cable(true, true), Connectivity::Local(Limit::NoNames), "Ethernet: no internet"),
            // The cable is pulled.
            (cable(false, false), Connectivity::NoNetwork, "Not connected: no cable"),
        ];
        for (card, connectivity, want) in steps {
            let text = tip(&[card], &Status::default(), &connectivity, false);
            assert_eq!(text, want, "{connectivity:?}");
            if connectivity != Connectivity::Internet {
                assert!(!text.contains("internet") || text.contains("no internet") || text.contains("checking"), "{text}");
                assert!(!text.contains("connected") || text.starts_with("Not connected"), "{text}");
            }
        }
        // Wi-Fi the same way: joined, checking, answered, failed, dropped.
        let wifi_steps = [
            (radio(State::Connecting { ssid: "Cafe".into() }, true), Connectivity::NoNetwork, "Connecting to Cafe…"),
            (radio(joined("Cafe", -60), true), Connectivity::Checking, "Cafe, strong signal, checking the internet…"),
            (radio(joined("Cafe", -60), true), Connectivity::Internet, "Cafe, strong signal, internet"),
            (radio(joined("Cafe", -60), true), Connectivity::Local(Limit::NoWayOut), "Cafe, strong signal: no internet"),
            (radio(State::Disconnected, true), Connectivity::NoNetwork, "Not connected: no Wi-Fi network joined"),
        ];
        for (wifi, connectivity, want) in wifi_steps {
            assert_eq!(tip(&[], &wifi, &connectivity, false), want, "{connectivity:?}");
        }
    }

    #[test]
    fn a_new_network_is_a_new_identity_and_metered_follows_the_connection_in_use() {
        assert_eq!(network_identity(&[cable(false, false)], &Status::default()), None);
        let home = network_identity(&[], &radio(joined("HomeNet", -60), true));
        assert!(home.as_deref().is_some_and(|i| i.contains("HomeNet")));
        assert_ne!(home, network_identity(&[], &radio(joined("Cafe", -60), true)));
        assert!(network_identity(&[cable(true, true)], &Status::default()).is_some());
        let known = [Known { ssid: "HomeNet".into(), security: Security::Wpa3Personal, metered: true, ..Known::default() }];
        assert!(metered(&[], &radio(joined("HomeNet", -60), true), &known, false));
        assert!(!metered(&[], &radio(joined("HomeNet", -60), true), &[], false));
        // A phone's hotspot says so itself.
        let hotspot = State::Connected(Link { ssid: "Pixel".into(), metered: true, ..Link::default() });
        assert!(metered(&[], &radio(hotspot, true), &[], false));
        assert!(metered(&[cable(true, true)], &radio(joined("HomeNet", -60), true), &known, true), "the cable is the one used");
        assert!(!metered(&[cable(true, true)], &radio(joined("HomeNet", -60), true), &known, false));
    }
}
