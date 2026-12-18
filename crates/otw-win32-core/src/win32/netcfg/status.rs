//! What programs are told of the network: whether it reaches the
//! internet, and what it costs (#577, #574).
//!
//! Windows answers both from the Network List Manager, which takes them
//! from NCSI's probes and from the user's "metered connection" switch;
//! every API a program may ask agrees with it:
//! - `INetworkListManager::GetConnectivity` / `IsConnectedToInternet`
//!   (`NLM_CONNECTIVITY_*`), `INetworkCostManager::GetCost`
//!   (`NLM_CONNECTION_COST_*`);
//! - IP Helper's `GetNetworkConnectivityHint`
//!   (`NL_NETWORK_CONNECTIVITY_HINT`: a level and a cost);
//! - WinINet's `InternetGetConnectedState` (online only with the
//!   internet), SENSAPI's `IsNetworkAlive` (any network).
//!
//! Here they are all read from one [`Status`]: the internet check's last
//! answer (`ncsi::current`), whether a card has a link and an address,
//! and whether the connection in use is metered, which the shell
//! publishes ([`set_metered`]: it knows the Wi-Fi network's setting);
//! where nobody has (the headless runner), the cable's
//! `DefaultMediaCost`, as Windows keeps it, decides.
//!
//! Before the internet check has answered (or where nothing checks), a
//! network with an address counts as reaching the internet: programs
//! then try, as they did before there was a check.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicU8, Ordering};

use super::ncsi::{self, Connectivity};
use super::CardStatus;
use crate::win32::registry;

/// Windows' default cost of each kind of connection (1 unrestricted,
/// 2 metered); the shell's switch for the cable writes `Ethernet` here.
pub const MEDIA_COST: &str = r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\NetworkList\DefaultMediaCost";

// NLM_CONNECTIVITY.
pub const NLM_CONNECTIVITY_DISCONNECTED: u32 = 0;
pub const NLM_CONNECTIVITY_IPV4_NOTRAFFIC: u32 = 0x1;
pub const NLM_CONNECTIVITY_IPV6_NOTRAFFIC: u32 = 0x2;
pub const NLM_CONNECTIVITY_IPV4_LOCALNETWORK: u32 = 0x20;
pub const NLM_CONNECTIVITY_IPV4_INTERNET: u32 = 0x40;

// NLM_CONNECTION_COST.
pub const NLM_CONNECTION_COST_UNKNOWN: u32 = 0;
pub const NLM_CONNECTION_COST_UNRESTRICTED: u32 = 0x1;
pub const NLM_CONNECTION_COST_FIXED: u32 = 0x2;
pub const NLM_CONNECTION_COST_VARIABLE: u32 = 0x4;

// NL_NETWORK_CONNECTIVITY_LEVEL_HINT.
pub const LEVEL_UNKNOWN: u32 = 0;
pub const LEVEL_NONE: u32 = 1;
pub const LEVEL_LOCAL_ACCESS: u32 = 2;
pub const LEVEL_INTERNET_ACCESS: u32 = 3;
pub const LEVEL_CONSTRAINED_INTERNET_ACCESS: u32 = 4;

// NL_NETWORK_CONNECTIVITY_COST_HINT.
pub const COST_HINT_UNKNOWN: u32 = 0;
pub const COST_HINT_UNRESTRICTED: u32 = 1;
pub const COST_HINT_FIXED: u32 = 2;

/// The network as programs see it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// The internet check's last answer.
    pub connectivity: Connectivity,
    /// A card has a link and an address.
    pub on_network: bool,
    /// The connection in use is metered.
    pub metered: bool,
}

/// `NL_NETWORK_CONNECTIVITY_HINT`: 12 bytes, the same for 32- and 64-bit
/// programs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hint {
    pub level: u32,
    pub cost: u32,
    pub approaching_data_limit: bool,
    pub over_data_limit: bool,
    pub roaming: bool,
}

impl Hint {
    pub fn bytes(&self) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[..4].copy_from_slice(&self.level.to_le_bytes());
        out[4..8].copy_from_slice(&self.cost.to_le_bytes());
        out[8] = u8::from(self.approaching_data_limit);
        out[9] = u8::from(self.over_data_limit);
        out[10] = u8::from(self.roaming);
        out
    }

    /// The three 4-byte words a 32-bit caller's stack holds it in (a
    /// structure passed by value).
    pub fn words(&self) -> [u32; 3] {
        let b = self.bytes();
        [0, 4, 8].map(|i| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]))
    }
}

impl Status {
    /// Whether the internet is reached (or, unchecked, may be).
    pub fn internet(&self) -> bool {
        if !self.on_network {
            return false;
        }
        match self.connectivity {
            Connectivity::Internet => true,
            Connectivity::Unknown | Connectivity::Checking => self.on_network,
            _ => false,
        }
    }

    /// `INetworkListManager::GetConnectivity`'s answer: OTW's network is
    /// IPv4 alone.
    pub fn nlm_connectivity(&self) -> u32 {
        if !self.on_network || self.connectivity == Connectivity::NoNetwork {
            NLM_CONNECTIVITY_DISCONNECTED
        } else if self.internet() {
            NLM_CONNECTIVITY_IPV4_INTERNET
        } else {
            // No internet, or a sign-in page in the way (Windows says the
            // same of one, and a web-hijack property beside).
            NLM_CONNECTIVITY_IPV4_LOCALNETWORK
        }
    }

    /// `INetworkCostManager::GetCost`'s answer: a metered connection is
    /// `FIXED` (what Windows' switch sets); no network costs nothing known.
    pub fn nlm_cost(&self) -> u32 {
        if self.nlm_connectivity() == NLM_CONNECTIVITY_DISCONNECTED {
            NLM_CONNECTION_COST_UNKNOWN
        } else if self.metered {
            NLM_CONNECTION_COST_FIXED
        } else {
            NLM_CONNECTION_COST_UNRESTRICTED
        }
    }

    /// `GetNetworkConnectivityHint`'s answer.
    pub fn hint(&self) -> Hint {
        let level = match self.nlm_connectivity() {
            NLM_CONNECTIVITY_DISCONNECTED => LEVEL_NONE,
            NLM_CONNECTIVITY_IPV4_INTERNET => LEVEL_INTERNET_ACCESS,
            _ if matches!(self.connectivity, Connectivity::SignIn { .. }) => LEVEL_CONSTRAINED_INTERNET_ACCESS,
            _ => LEVEL_LOCAL_ACCESS,
        };
        let cost = match self.nlm_cost() {
            NLM_CONNECTION_COST_UNKNOWN => COST_HINT_UNKNOWN,
            NLM_CONNECTION_COST_FIXED => COST_HINT_FIXED,
            _ => COST_HINT_UNRESTRICTED,
        };
        Hint { level, cost, ..Hint::default() }
    }
}

/// Whether one of `cards` has a link and an address.
pub fn on_network(cards: &[CardStatus]) -> bool {
    cards.iter().any(|c| c.link && c.address.is_some())
}

/// What tells one network (its cards' addresses) from another: a change
/// of it is what `NotifyAddrChange` waits for.
pub fn addresses(cards: &[CardStatus]) -> String {
    cards
        .iter()
        .filter(|c| c.link && c.address.is_some())
        .map(|c| format!("{:02x?} {:?} {:?}", c.mac, c.address, c.gateway))
        .collect::<Vec<_>>()
        .join("; ")
}

/// The network now.
pub fn now() -> Status {
    Status { connectivity: ncsi::current(), on_network: on_network(&super::cards()), metered: metered() }
}

// ── Metered: the shell says ──────────────────────────────────────────────

/// 0: nobody said; 1: not metered; 2: metered.
static METERED: AtomicU8 = AtomicU8::new(0);
#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_METERED: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// The shell says whether the connection in use is metered (the cable's
/// switch, or the Wi-Fi network's).
pub fn set_metered(on: bool) {
    let value = if on { 2 } else { 1 };
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_METERED.with(|c| c.set(value));
    }
    METERED.store(value, Ordering::Relaxed);
}

/// Whether the connection in use is metered: as the shell said, else
/// the cable's `DefaultMediaCost` (2: metered).
pub fn metered() -> bool {
    #[cfg(any(test, feature = "testing"))]
    let said = if crate::unit_tests() { TEST_METERED.with(|c| c.get()) } else { METERED.load(Ordering::Relaxed) };
    #[cfg(not(any(test, feature = "testing")))]
    let said = METERED.load(Ordering::Relaxed);
    match said {
        1 => false,
        2 => true,
        _ => cable_metered(),
    }
}

/// Whether the cable counts as metered (`DefaultMediaCost\Ethernet` 2).
pub fn cable_metered() -> bool {
    registry::query(MEDIA_COST, "Ethernet").and_then(|(_, d)| Some(u32::from_le_bytes(d.get(..4)?.try_into().ok()?))) == Some(2)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::netcfg::ncsi::Limit;

    fn status(connectivity: Connectivity, on_network: bool, metered: bool) -> Status {
        Status { connectivity, on_network, metered }
    }

    #[test]
    fn the_internet_checks_answer_is_what_programs_are_told() {
        // (connectivity, NLM_CONNECTIVITY, hint level, internet)
        let cases = [
            (Connectivity::Internet, NLM_CONNECTIVITY_IPV4_INTERNET, LEVEL_INTERNET_ACCESS, true),
            (Connectivity::Local(Limit::NoWayOut), NLM_CONNECTIVITY_IPV4_LOCALNETWORK, LEVEL_LOCAL_ACCESS, false),
            (Connectivity::Local(Limit::NoNames), NLM_CONNECTIVITY_IPV4_LOCALNETWORK, LEVEL_LOCAL_ACCESS, false),
            (Connectivity::SignIn { url: "http://portal/".into() }, NLM_CONNECTIVITY_IPV4_LOCALNETWORK, LEVEL_CONSTRAINED_INTERNET_ACCESS, false),
            (Connectivity::NoNetwork, NLM_CONNECTIVITY_DISCONNECTED, LEVEL_NONE, false),
            // Not checked yet, or nothing checks (the runner): a network
            // with an address may reach it.
            (Connectivity::Unknown, NLM_CONNECTIVITY_IPV4_INTERNET, LEVEL_INTERNET_ACCESS, true),
            (Connectivity::Checking, NLM_CONNECTIVITY_IPV4_INTERNET, LEVEL_INTERNET_ACCESS, true),
        ];
        for (connectivity, nlm, level, internet) in cases {
            let s = status(connectivity.clone(), true, false);
            assert_eq!((s.nlm_connectivity(), s.hint().level, s.internet()), (nlm, level, internet), "{connectivity:?}");
        }
        // No address: disconnected, whatever the last check said.
        for connectivity in [Connectivity::Unknown, Connectivity::Internet] {
            let s = status(connectivity, false, false);
            assert_eq!((s.nlm_connectivity(), s.hint().level, s.internet()), (NLM_CONNECTIVITY_DISCONNECTED, LEVEL_NONE, false));
        }
    }

    #[test]
    fn a_metered_connection_costs_fixed_and_no_network_costs_nothing_known() {
        let s = status(Connectivity::Internet, true, true);
        assert_eq!((s.nlm_cost(), s.hint().cost), (NLM_CONNECTION_COST_FIXED, COST_HINT_FIXED));
        let s = status(Connectivity::Local(Limit::NoWayOut), true, false);
        assert_eq!((s.nlm_cost(), s.hint().cost), (NLM_CONNECTION_COST_UNRESTRICTED, COST_HINT_UNRESTRICTED));
        let s = status(Connectivity::NoNetwork, false, true);
        assert_eq!((s.nlm_cost(), s.hint().cost), (NLM_CONNECTION_COST_UNKNOWN, COST_HINT_UNKNOWN));
    }

    #[test]
    fn the_hint_is_twelve_bytes_and_three_stack_words() {
        let hint = Hint { level: LEVEL_INTERNET_ACCESS, cost: COST_HINT_FIXED, roaming: true, ..Hint::default() };
        assert_eq!(hint.bytes(), [3, 0, 0, 0, 2, 0, 0, 0, 0, 0, 1, 0]);
        assert_eq!(hint.words(), [3, 2, 0x0001_0000]);
    }

    #[test]
    fn metered_is_what_the_shell_said_else_the_cables_media_cost() {
        // On a drive of its own: the registry of the drive the test
        // process's other tests share would say "metered" to each of them
        // that asks meanwhile (#876).
        let _drive = crate::win32::crt::TestDir::drive("metered");
        registry::delete_value(MEDIA_COST, "Ethernet");
        assert!(!metered(), "nobody said, no media cost");
        registry::set(MEDIA_COST, "Ethernet", 4, &2u32.to_le_bytes());
        assert!(metered(), "the cable's DefaultMediaCost");
        set_metered(false);
        assert!(!metered(), "the shell said (a Wi-Fi network that is not)");
        set_metered(true);
        registry::set(MEDIA_COST, "Ethernet", 4, &1u32.to_le_bytes());
        assert!(metered());
    }

    #[test]
    fn a_network_is_a_card_with_a_link_and_an_address() {
        let up = CardStatus { link: true, address: Some(([10, 0, 2, 15].into(), 24)), ..CardStatus::default() };
        let unplugged = CardStatus { link: false, ..up.clone() };
        let no_lease = CardStatus { address: None, ..up.clone() };
        assert!(on_network(&[unplugged.clone(), up.clone()]));
        assert!(!on_network(&[unplugged.clone(), no_lease]));
        assert_eq!(addresses(&[unplugged]), "");
        assert!(addresses(&[up]).contains("10.0.2.15"));
    }
}
