//! Wi-Fi as the system reports it: the radio, the networks it hears, the
//! one it is joined to and why a join failed. What a Wi-Fi driver (#18)
//! gives the library (the taskbar's network panel, Settings, later the
//! WLAN API), as `bluetooth` is for Bluetooth. Nothing here waits: a
//! request is a wish, the status says what came of it.
//!
//! Until a driver exists, `Simulated` is a radio that behaves as one would
//! (it hears a few networks, takes time to join, turns a wrong password
//! down): the tests' fake card, and a radio for trying the panel in a VM
//! (the kernel's OTW_WIFI=simulated). Without a kernel (Linux), tests
//! describe the radio with `set_test_status`.

#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;

/// How a network is secured, as its beacon says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Security {
    /// No password, nothing encrypted.
    #[default]
    Open,
    /// Enhanced Open (OWE): no password, but encrypted.
    Owe,
    Wep,
    Wpa2Personal,
    /// WPA3-Personal (SAE), or WPA2/WPA3 transition.
    Wpa3Personal,
    Wpa2Enterprise,
    Wpa3Enterprise,
}

impl Security {
    /// In words, as Windows names them.
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Owe => "Enhanced Open",
            Self::Wep => "WEP",
            Self::Wpa2Personal => "WPA2-Personal",
            Self::Wpa3Personal => "WPA3-Personal",
            Self::Wpa2Enterprise => "WPA2-Enterprise",
            Self::Wpa3Enterprise => "WPA3-Enterprise",
        }
    }

    /// Whether others nearby could read what is sent (no encryption).
    pub fn open(self) -> bool {
        self == Self::Open
    }

    /// Whether joining takes a password (or, for enterprise networks, a
    /// user name and password).
    pub fn needs_password(self) -> bool {
        !matches!(self, Self::Open | Self::Owe)
    }

    pub fn enterprise(self) -> bool {
        matches!(self, Self::Wpa2Enterprise | Self::Wpa3Enterprise)
    }

    /// The shortest password the network takes (WPA: 8 characters; WEP: 5).
    pub fn shortest_password(self) -> usize {
        match self {
            Self::Open | Self::Owe => 0,
            Self::Wep => 5,
            Self::Wpa2Enterprise | Self::Wpa3Enterprise => 1,
            Self::Wpa2Personal | Self::Wpa3Personal => 8,
        }
    }

    /// From its name (`label`, or the short keys a profile keeps).
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Open, Self::Owe, Self::Wep, Self::Wpa2Personal, Self::Wpa3Personal, Self::Wpa2Enterprise, Self::Wpa3Enterprise]
            .into_iter()
            .find(|s| s.label().eq_ignore_ascii_case(text.trim()) || s.key().eq_ignore_ascii_case(text.trim()))
    }

    /// A short key for storing it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Owe => "owe",
            Self::Wep => "wep",
            Self::Wpa2Personal => "wpa2psk",
            Self::Wpa3Personal => "wpa3sae",
            Self::Wpa2Enterprise => "wpa2",
            Self::Wpa3Enterprise => "wpa3",
        }
    }
}

/// A network the radio hears: one access point of it (a network with the
/// same name on several access points is heard several times).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Network {
    /// Its name (SSID); empty for a hidden network.
    pub ssid: String,
    /// The access point's address.
    pub bssid: [u8; 6],
    /// Signal strength (dBm, -30 strong to -90 hardly).
    pub signal: i8,
    pub security: Security,
    /// MHz (2412-2484: 2.4 GHz; 5180-5885: 5 GHz; 5955-7115: 6 GHz).
    pub frequency: u32,
    /// It says it is metered (a phone's hotspot: the Microsoft vendor
    /// element of its beacon, or Android's DHCP option).
    pub metered: bool,
}

/// The radio's connection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Disconnected,
    /// Joining `ssid` (associating, the handshake).
    Connecting { ssid: String },
    Connected(Link),
}

/// The network the radio is joined to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Link {
    pub ssid: String,
    pub bssid: [u8; 6],
    pub signal: i8,
    pub security: Security,
    pub frequency: u32,
    /// The rate it sends at, Mbit/s.
    pub rate: u32,
    pub metered: bool,
}

/// Why a join did not work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The handshake failed: the password is not the network's.
    WrongPassword,
    /// No access point of that name answered.
    NotFound,
    /// The access point turned the radio away (full, or not allowed).
    Refused,
    /// Nothing came of it in time.
    TimedOut,
}

/// The radio and its networks now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// A Wi-Fi card is there (and set up).
    pub present: bool,
    /// What it is ("Intel Wi-Fi 6 AX200").
    pub adapter: String,
    /// Its hardware address: the network card (`netcard`) with this one is
    /// the Wi-Fi's.
    pub mac: [u8; 6],
    /// The radio is on.
    pub powered: bool,
    /// Looking for networks now.
    pub scanning: bool,
    /// What the last scans heard, every access point.
    pub networks: Vec<Network>,
    pub state: State,
    /// The last join that failed: the number its request had, and why.
    pub failure: Option<(u32, Failure)>,
}

/// What joining takes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Credential {
    #[default]
    None,
    /// A personal network's password (passphrase).
    Password(String),
    /// An enterprise network's user name and password.
    User { name: String, password: String },
}

/// What the user (or the system) asks of the radio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Radio on or off.
    Power(bool),
    /// Look for networks now.
    Scan,
    /// Join a network. `attempt` is the caller's number for it, which a
    /// failure gives back. `hidden`: it does not announce itself, so ask
    /// for it by name.
    Connect { attempt: u32, ssid: String, security: Security, credential: Credential, hidden: bool },
    Disconnect,
}

/// Wi-Fi as the kernel provides it. Nothing here waits.
pub trait Wifi: Send + Sync {
    fn status(&self) -> Status;
    fn request(&self, request: Request);
}

/// The signal in four steps (0: none, 4: full), as the taskbar shows it.
pub fn bars(signal: i8) -> u8 {
    match signal {
        s if s >= -55 => 4,
        s if s >= -67 => 3,
        s if s >= -75 => 2,
        s if s >= -85 => 1,
        _ => 0,
    }
}

/// The signal in words.
pub fn strength(signal: i8) -> &'static str {
    match bars(signal) {
        4 => "excellent signal",
        3 => "strong signal",
        2 => "fair signal",
        1 => "weak signal",
        _ => "very weak signal",
    }
}

/// The band of a frequency, in words ("5 GHz").
pub fn band(frequency: u32) -> &'static str {
    match frequency {
        0 => "",
        f if f < 3000 => "2.4 GHz",
        f if f < 5925 => "5 GHz",
        _ => "6 GHz",
    }
}

// ── A radio without hardware ────────────────────────────────────────────

/// A network the simulated radio hears, and its password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Station {
    pub network: Network,
    pub password: String,
}

/// A radio that behaves as one would, without hardware: it hears its
/// `stations`, joins in `steps` polls of its status, and turns a wrong
/// password down. Tests drive it; the kernel offers one with
/// OTW_WIFI=simulated.
pub struct Simulated {
    inner: crate::sync::Mutex<Sim>,
}

struct Sim {
    status: Status,
    stations: Vec<Station>,
    /// Polls a join takes.
    steps: u32,
    /// The join under way: its request, and polls left.
    joining: Option<(Request, u32)>,
}

impl Simulated {
    pub fn new(stations: Vec<Station>) -> Self {
        let status = Status {
            present: true,
            adapter: "Simulated Wi-Fi".into(),
            mac: [0x02, 0x57, 0x49, 0x46, 0x49, 0x01],
            powered: true,
            ..Status::default()
        };
        // On, it has heard the air already (a radio scans by itself).
        let networks = stations.iter().map(|s| s.network.clone()).collect();
        Self { inner: crate::sync::Mutex::new(Sim { status: Status { networks, ..status }, stations, steps: 2, joining: None }) }
    }

    /// A few networks of a home, a café and a train, for trying the panel.
    pub fn neighbourhood() -> Self {
        let station = |ssid: &str, n: u8, signal: i8, security: Security, frequency: u32, password: &str| Station {
            network: Network { ssid: ssid.into(), bssid: [0x02, 0, 0, 0, 0, n], signal, security, frequency, metered: false },
            password: password.into(),
        };
        let mut phone = station("Pixel hotspot", 9, -70, Security::Wpa3Personal, 2437, "hotspot123");
        phone.network.metered = true;
        Self::new(vec![
            station("HomeNet", 1, -48, Security::Wpa3Personal, 5180, "correct horse"),
            station("HomeNet", 2, -71, Security::Wpa3Personal, 2412, "correct horse"),
            station("TrainWiFi", 3, -60, Security::Open, 2462, ""),
            station("Cafe Guest", 4, -78, Security::Wpa2Personal, 2437, "espresso1"),
            station("", 5, -66, Security::Wpa2Personal, 5240, "secret42"),
            phone,
        ])
    }

    /// How many polls a join takes.
    pub fn set_steps(&self, steps: u32) {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).steps = steps;
    }

    /// Change what the radio hears (a network comes, goes, fades).
    pub fn set_stations(&self, stations: Vec<Station>) {
        let mut sim = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        sim.stations = stations;
        if sim.status.powered {
            sim.status.networks = sim.stations.iter().map(|s| s.network.clone()).collect();
        }
    }
}

impl Sim {
    fn heard(&self) -> Vec<Network> {
        self.stations.iter().map(|s| s.network.clone()).collect()
    }

    /// One poll: a join under way goes a step on.
    fn step(&mut self) {
        let Some((request, left)) = self.joining.take() else { return };
        if left > 1 {
            self.joining = Some((request, left - 1));
            return;
        }
        let Request::Connect { attempt, ssid, security: _, credential, hidden } = request else { return };
        // The strongest access point of the name.
        let found = self.stations.iter().filter(|s| s.network.ssid == ssid || (hidden && s.network.ssid.is_empty())).max_by_key(|s| s.network.signal).cloned();
        let Some(station) = found else {
            self.status.state = State::Disconnected;
            self.status.failure = Some((attempt, Failure::NotFound));
            return;
        };
        let given = match &credential {
            Credential::None => "",
            Credential::Password(p) => p.as_str(),
            Credential::User { password, .. } => password.as_str(),
        };
        if station.network.security.needs_password() && given != station.password {
            self.status.state = State::Disconnected;
            self.status.failure = Some((attempt, Failure::WrongPassword));
            return;
        }
        let n = &station.network;
        self.status.state = State::Connected(Link {
            ssid,
            bssid: n.bssid,
            signal: n.signal,
            security: n.security,
            frequency: n.frequency,
            rate: if n.frequency >= 5000 { 866 } else { 144 },
            metered: n.metered,
        });
    }
}

impl Wifi for Simulated {
    fn status(&self) -> Status {
        let mut sim = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        sim.step();
        if sim.status.powered {
            // A connected network's signal follows what is heard.
            let heard = sim.heard();
            if let State::Connected(link) = &mut sim.status.state {
                if let Some(n) = heard.iter().find(|n| n.bssid == link.bssid) {
                    link.signal = n.signal;
                } else if !heard.iter().any(|n| n.ssid == link.ssid) {
                    // Out of reach.
                    sim.status.state = State::Disconnected;
                }
            }
        }
        sim.status.clone()
    }

    fn request(&self, request: Request) {
        let mut sim = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        match request {
            Request::Power(on) => {
                sim.status.powered = on;
                sim.joining = None;
                sim.status.state = State::Disconnected;
                sim.status.networks = if on { sim.heard() } else { Vec::new() };
            }
            Request::Scan if sim.status.powered => sim.status.networks = sim.heard(),
            Request::Scan => {}
            Request::Connect { ref ssid, .. } if sim.status.powered => {
                sim.status.state = State::Connecting { ssid: ssid.clone() };
                let steps = sim.steps.max(1);
                sim.joining = Some((request, steps));
            }
            Request::Connect { attempt, .. } => sim.status.failure = Some((attempt, Failure::NotFound)),
            Request::Disconnect => {
                sim.joining = None;
                sim.status.state = State::Disconnected;
            }
        }
    }
}

// ── The radio this computer has ─────────────────────────────────────────

#[cfg(feature = "std")]
thread_local! {
    static TEST_RADIO: ::std::cell::RefCell<Option<::std::sync::Arc<dyn Wifi>>> = const { ::std::cell::RefCell::new(None) };
    static TEST_REQUESTS: ::std::cell::RefCell<Vec<Request>> = const { ::std::cell::RefCell::new(Vec::new()) };
}

/// Make this the radio this thread sees (tests; Linux has no kernel to
/// ask): a fixed status (None: no radio).
#[cfg(feature = "std")]
pub fn set_test_status(status: Option<Status>) {
    set_test_radio(status.map(|s| ::std::sync::Arc::new(Fixed(s)) as ::std::sync::Arc<dyn Wifi>));
}

/// Make `radio` (a `Simulated` one, say) the radio this thread sees.
#[cfg(feature = "std")]
pub fn set_test_radio(radio: Option<::std::sync::Arc<dyn Wifi>>) {
    TEST_RADIO.with(|r| *r.borrow_mut() = radio);
}

/// The requests made on this thread so far (tests), taken.
#[cfg(feature = "std")]
pub fn take_test_requests() -> Vec<Request> {
    TEST_REQUESTS.with(|r| core::mem::take(&mut *r.borrow_mut()))
}

/// A radio whose status stays as it was given.
#[cfg(feature = "std")]
struct Fixed(Status);

#[cfg(feature = "std")]
impl Wifi for Fixed {
    fn status(&self) -> Status {
        self.0.clone()
    }
    fn request(&self, _request: Request) {}
}

/// The radio and its networks (no radio: `present` false).
pub fn status() -> Status {
    #[cfg(not(feature = "std"))]
    {
        crate::system().wifi().map(|w| w.status()).unwrap_or_default()
    }
    #[cfg(feature = "std")]
    {
        TEST_RADIO.with(|r| r.borrow().as_ref().map(|w| w.status())).unwrap_or_default()
    }
}

/// Ask the radio something (nothing without one).
pub fn request(request: Request) {
    #[cfg(not(feature = "std"))]
    {
        if let Some(w) = crate::system().wifi() {
            w.request(request);
        }
    }
    #[cfg(feature = "std")]
    {
        TEST_REQUESTS.with(|r| r.borrow_mut().push(request.clone()));
        let radio = TEST_RADIO.with(|r| r.borrow().clone());
        if let Some(radio) = radio {
            radio.request(request);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connect(attempt: u32, ssid: &str, password: &str) -> Request {
        Request::Connect { attempt, ssid: ssid.into(), security: Security::Wpa3Personal, credential: Credential::Password(password.into()), hidden: false }
    }

    #[test]
    fn the_signal_comes_in_four_bars_and_words() {
        assert_eq!([-40, -60, -70, -80, -90].map(bars), [4, 3, 2, 1, 0]);
        assert_eq!(strength(-60), "strong signal");
        assert_eq!(band(2437), "2.4 GHz");
        assert_eq!(band(5180), "5 GHz");
        assert_eq!(band(6115), "6 GHz");
        assert_eq!(Security::parse("wpa3-personal"), Some(Security::Wpa3Personal));
        assert_eq!(Security::parse("wpa2psk"), Some(Security::Wpa2Personal));
        assert!(Security::Owe.needs_password() == false && !Security::Owe.open());
    }

    #[test]
    fn the_simulated_radio_joins_turns_a_wrong_password_down_and_goes_off() {
        let radio = Simulated::neighbourhood();
        assert_eq!(radio.status().networks.len(), 6, "on, it has heard the air");
        // A network goes: heard gone at the next scan.
        let mut stations = radio.inner.lock().unwrap().stations.clone();
        let gone = stations.pop().unwrap();
        radio.set_stations(stations.clone());
        radio.request(Request::Scan);
        assert_eq!(radio.status().networks.len(), 5);
        stations.push(gone);
        radio.set_stations(stations);
        radio.request(connect(1, "HomeNet", "wrong"));
        assert_eq!(radio.status().state, State::Connecting { ssid: "HomeNet".into() });
        let status = radio.status();
        assert_eq!((status.state, status.failure), (State::Disconnected, Some((1, Failure::WrongPassword))));
        radio.request(connect(2, "HomeNet", "correct horse"));
        radio.status();
        let State::Connected(link) = radio.status().state else { panic!("joined") };
        assert_eq!((link.ssid.as_str(), link.signal, link.bssid[5]), ("HomeNet", -48, 1), "the strongest access point");
        radio.request(connect(3, "Nowhere", "x"));
        radio.status();
        assert_eq!(radio.status().failure, Some((3, Failure::NotFound)));
        radio.request(Request::Power(false));
        let status = radio.status();
        assert!(!status.powered && status.networks.is_empty() && status.state == State::Disconnected);
        radio.request(connect(4, "HomeNet", "correct horse"));
        assert_eq!(radio.status().failure, Some((4, Failure::NotFound)), "off: nothing joins");
    }
}
