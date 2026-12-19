//! The computer's network settings, kept where Windows keeps them, and
//! the network cards they apply to.
//!
//! Each card's addresses: automatic (DHCP) or set by hand, and its name
//! servers, under `HKLM\SYSTEM\CurrentControlSet\Services\Tcpip\
//! Parameters\Interfaces\{guid}` (`EnableDHCP`, `IPAddress`, `SubnetMask`,
//! `DefaultGateway`, `NameServer`, `Domain`); the computer's name under
//! `Control\ComputerName` and `Tcpip\Parameters` (`Hostname`). The kernel
//! applies them to its TCP/IP stack at start-up and when Settings changes
//! them; IP Helper's functions describe the cards from here and from what
//! the kernel says of them (`cards`).
//!
//! Name resolution (`resolver`) asks the `hosts` file first, then a cache,
//! then the name servers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::Ipv4Addr;

pub use crate::platform::netcard::{CardConfig, CardStatus};
use crate::win32::registry;

pub mod doh;
pub mod hosts;
pub mod ncsi;
pub mod proxy;
pub mod resolver;
pub mod status;
pub mod watch;

pub const TCPIP: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters";
pub const COMPUTER_NAME: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\ComputerName\ComputerName";
pub const ACTIVE_COMPUTER_NAME: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\ComputerName\ActiveComputerName";
/// The name a computer has until it is given one.
pub const DEFAULT_NAME: &str = "OTW";

const REG_SZ: u32 = 1;
const REG_DWORD: u32 = 4;
const REG_MULTI_SZ: u32 = 7;

/// A card's interface GUID, as Windows names an interface's key: made
/// from its hardware address, so it stays the same across restarts.
pub fn guid(mac: &[u8; 6]) -> String {
    format!("{{4F54572D-0000-4000-8000-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}", mac[0], mac[1], mac[2], mac[3], mac[4], mac[5])
}

/// A GUID's 16 bytes in memory (GUID's layout: the first three fields
/// little-endian).
pub fn guid_bytes(text: &str) -> [u8; 16] {
    let hex: String = text.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let mut raw = [0u8; 16];
    for (i, byte) in raw.iter_mut().enumerate() {
        *byte = hex.get(i * 2..i * 2 + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0);
    }
    let mut out = raw;
    out[0..4].copy_from_slice(&[raw[3], raw[2], raw[1], raw[0]]);
    out[4..6].copy_from_slice(&[raw[5], raw[4]]);
    out[6..8].copy_from_slice(&[raw[7], raw[6]]);
    out
}

pub fn interface_key(guid: &str) -> String {
    format!("{TCPIP}\\Interfaces\\{guid}")
}

/// The mask of a prefix length.
pub fn mask(prefix: u8) -> Ipv4Addr {
    let bits = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix.min(32) as u32) };
    Ipv4Addr::from(bits)
}

/// The prefix length of a mask, if it is one (ones, then zeros).
pub fn prefix(mask: Ipv4Addr) -> Option<u8> {
    let bits = u32::from(mask);
    let ones = bits.leading_ones();
    (bits.checked_shl(ones).unwrap_or(0) == 0).then_some(ones as u8)
}

/// A card's settings: its addresses and its DNS suffix.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub config: CardConfig,
    pub suffix: String,
}

impl Settings {
    /// What is wrong with these settings, if anything.
    pub fn check(&self) -> Result<(), String> {
        if !self.config.dhcp {
            let Some((address, prefix)) = self.config.address else {
                return Err("Type the computer's address.".into());
            };
            if !(1..=30).contains(&prefix) {
                return Err("The subnet mask is not one a network has.".into());
            }
            if address.is_unspecified() || address.is_broadcast() || address.is_loopback() || address.is_multicast() {
                return Err(format!("{address} cannot be this computer's address."));
            }
            let net = |ip: Ipv4Addr| u32::from(ip) & u32::from(mask(prefix));
            let host = u32::from(address) & !u32::from(mask(prefix));
            if host == 0 || host == !u32::from(mask(prefix)) {
                return Err(format!("{address} is the network's own address, not a computer's."));
            }
            if let Some(gateway) = self.config.gateway {
                if net(gateway) != net(address) {
                    return Err(format!("The gateway {gateway} is not on the network of {address}/{prefix}."));
                }
                if gateway == address {
                    return Err("The gateway is another computer: not this one's own address.".into());
                }
            }
        }
        if self.suffix.contains(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '.')) {
            return Err("A DNS suffix has letters, digits, hyphens and dots only.".into());
        }
        Ok(())
    }
}

fn text(path: &str, value: &str) -> Option<String> {
    registry::query(path, value).map(|(kind, data)| {
        let text = String::from_utf8_lossy(&data).into_owned();
        // A REG_MULTI_SZ's strings, one per line.
        if kind == REG_MULTI_SZ { text.split('\0').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n") } else { text }
    })
}

fn addresses(text: &str) -> Vec<Ipv4Addr> {
    text.split([',', ' ', '\n', ';']).filter_map(|s| s.trim().parse().ok()).collect()
}

fn multi(values: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for value in values {
        out.extend_from_slice(value.as_bytes());
        out.push(0);
    }
    out.push(0);
    out
}

/// A card's settings, as kept (automatic until set).
pub fn load(guid: &str) -> Settings {
    let key = interface_key(guid);
    let dhcp = registry::query(&key, "EnableDHCP").is_none_or(|(_, d)| d.iter().any(|&b| b != 0));
    let first = |name: &str| text(&key, name).and_then(|t| addresses(&t).first().copied());
    let address = first("IPAddress").filter(|a| !a.is_unspecified()).map(|a| (a, first("SubnetMask").and_then(prefix).unwrap_or(24)));
    Settings {
        config: CardConfig {
            dhcp,
            address: if dhcp { None } else { address },
            gateway: if dhcp { None } else { first("DefaultGateway") },
            dns: text(&key, "NameServer").map(|t| addresses(&t)).unwrap_or_default(),
        },
        suffix: text(&key, "Domain").unwrap_or_default().trim().to_string(),
    }
}

/// Keep a card's settings.
pub fn save(guid: &str, settings: &Settings) {
    let key = interface_key(guid);
    let config = &settings.config;
    registry::set(&key, "EnableDHCP", REG_DWORD, &u32::from(config.dhcp).to_le_bytes());
    let (address, netmask) = match (config.dhcp, config.address) {
        (false, Some((address, prefix))) => (address.to_string(), mask(prefix).to_string()),
        _ => ("0.0.0.0".to_string(), "0.0.0.0".to_string()),
    };
    registry::set(&key, "IPAddress", REG_MULTI_SZ, &multi(&[address]));
    registry::set(&key, "SubnetMask", REG_MULTI_SZ, &multi(&[netmask]));
    let gateways: Vec<String> = config.gateway.filter(|_| !config.dhcp).map(|g| g.to_string()).into_iter().collect();
    registry::set(&key, "DefaultGateway", REG_MULTI_SZ, &multi(&gateways));
    let servers: Vec<String> = config.dns.iter().map(|s| s.to_string()).collect();
    registry::set(&key, "NameServer", REG_SZ, servers.join(",").as_bytes());
    registry::set(&key, "Domain", REG_SZ, settings.suffix.as_bytes());
    registry::flush();
}

/// What DHCP gave a card, kept as Windows keeps it (`DhcpIPAddress`, ...)
/// for programs that read the registry rather than ask.
pub fn record_dhcp(guid: &str, status: &CardStatus) {
    let key = interface_key(guid);
    let Some((address, prefix)) = status.address.filter(|_| status.dhcp) else {
        return;
    };
    let previous = text(&key, "DhcpIPAddress");
    if previous.as_deref() == Some(&address.to_string()) {
        return;
    }
    registry::set(&key, "DhcpIPAddress", REG_SZ, address.to_string().as_bytes());
    registry::set(&key, "DhcpSubnetMask", REG_SZ, mask(prefix).to_string().as_bytes());
    let gateways: Vec<String> = status.gateway.map(|g| g.to_string()).into_iter().collect();
    registry::set(&key, "DhcpDefaultGateway", REG_MULTI_SZ, &multi(&gateways));
    let servers: Vec<String> = status.dns.iter().map(|s| s.to_string()).collect();
    registry::set(&key, "DhcpNameServer", REG_SZ, servers.join(" ").as_bytes());
    if let Some(server) = status.dhcp_server {
        registry::set(&key, "DhcpServer", REG_SZ, server.to_string().as_bytes());
    }
    registry::set(&key, "DhcpDomain", REG_SZ, status.dhcp_domain.as_deref().unwrap_or("").as_bytes());
}

/// Each card's lease, recorded (the kernel's task, now and then).
pub fn record_leases() {
    for card in cards() {
        record_dhcp(&guid(&card.mac), &card);
    }
}

// ── The cards ────────────────────────────────────────────────────────────

#[cfg(feature = "std")]
thread_local! {
    /// Cards a test describes (Linux has no kernel to ask).
    static TEST_CARDS: std::cell::RefCell<Option<Vec<CardStatus>>> = const { std::cell::RefCell::new(None) };
}

/// Make these the cards this thread sees (tests).
#[cfg(feature = "std")]
pub fn set_test_cards(cards: Option<Vec<CardStatus>>) {
    TEST_CARDS.with(|c| *c.borrow_mut() = cards);
}

/// The network cards and their state.
pub fn cards() -> Vec<CardStatus> {
    #[cfg(not(feature = "std"))]
    {
        crate::platform::system().network().map(|n| n.cards()).unwrap_or_default()
    }
    #[cfg(feature = "std")]
    {
        if let Some(cards) = TEST_CARDS.with(|c| c.borrow().clone()) {
            return cards;
        }
        // On Linux: the host's address, as one card.
        local_ipv4()
            .map(|address| CardStatus {
                driver: "Host network".into(),
                mac: [0x52, 0x54, 0x00, 0x12, 0x34, 0x56],
                link: true,
                speed: Some(1_000_000_000),
                dhcp: true,
                address: Some((address, 24)),
                ..CardStatus::default()
            })
            .into_iter()
            .collect()
    }
}

/// Set card `index`'s addresses now (the kernel's stack takes them).
pub fn apply(index: usize, config: &CardConfig) -> Result<(), String> {
    #[cfg(not(feature = "std"))]
    {
        let network = crate::platform::system().network().ok_or("This computer has no network card OTW drives.")?;
        network.configure(index, config).map_err(|e| format!("The network card did not take the settings ({e:?})."))
    }
    #[cfg(feature = "std")]
    {
        TEST_CARDS.with(|c| {
            let mut cards = c.borrow_mut();
            let card = cards.as_mut().and_then(|cards| cards.get_mut(index)).ok_or("No such network card.")?;
            card.dhcp = config.dhcp;
            if !config.dhcp {
                card.address = config.address;
                card.gateway = config.gateway;
            }
            if !config.dns.is_empty() {
                card.dns = config.dns.clone();
            }
            Ok(())
        })
    }
}

// ── The computer's name ──────────────────────────────────────────────────

/// The computer's name (NetBIOS: 15 characters at most).
pub fn computer_name() -> String {
    text(ACTIVE_COMPUTER_NAME, "ComputerName")
        .or_else(|| text(COMPUTER_NAME, "ComputerName"))
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| DEFAULT_NAME.to_string())
}

/// The computer's DNS host name (its name, in lower case as Windows
/// keeps `Hostname`).
pub fn host_name() -> String {
    text(TCPIP, "Hostname").map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(computer_name)
}

/// The primary DNS suffix (`Tcpip\Parameters\Domain`), else the first
/// card's.
pub fn dns_suffix() -> String {
    let own = text(TCPIP, "Domain").unwrap_or_default().trim().to_string();
    if !own.is_empty() {
        return own;
    }
    let Some(card) = cards().into_iter().next() else {
        return String::new();
    };
    // The card's own (Settings'), else the domain its lease named.
    let own = load(&guid(&card.mac)).suffix;
    if own.is_empty() {
        card.dhcp_domain.unwrap_or_default()
    } else {
        own
    }
}

/// The proxy auto-config script's address a DHCP server handed out
/// (option 252), the first card's that has one: what WPAD asks before DNS
/// (#528). As Windows, the kernel asks DHCP for it with each lease and,
/// with an address set by hand, with a DHCPINFORM (#638).
pub fn dhcp_wpad() -> Option<String> {
    cards().into_iter().filter(|c| c.address.is_some()).find_map(|c| c.wpad)
}

/// Whether `name` can be a computer's name.
pub fn check_computer_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 15 {
        return Err("A computer's name has 1 to 15 letters, digits or hyphens.".into());
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || name.starts_with('-') || name.ends_with('-') {
        return Err("A computer's name has letters, digits and hyphens only (not at either end).".into());
    }
    if name.chars().all(|c| c.is_ascii_digit()) {
        return Err("A computer's name cannot be only digits.".into());
    }
    Ok(())
}

/// Rename the computer (at once, as OTW has no services to restart).
pub fn set_computer_name(name: &str) -> Result<(), String> {
    check_computer_name(name)?;
    let upper = name.to_ascii_uppercase();
    registry::set(COMPUTER_NAME, "ComputerName", REG_SZ, upper.as_bytes());
    registry::set(ACTIVE_COMPUTER_NAME, "ComputerName", REG_SZ, upper.as_bytes());
    registry::set(TCPIP, "Hostname", REG_SZ, name.as_bytes());
    registry::set(TCPIP, "NV Hostname", REG_SZ, name.as_bytes());
    registry::flush();
    #[cfg(not(feature = "std"))]
    if let Some(network) = crate::platform::system().network() {
        network.set_host_name(name);
    }
    Ok(())
}

/// At start-up: the hosts file where programs look for it, the computer's
/// name for DHCP, and each card's saved settings applied, before the
/// kernel's DHCP client may ask for a lease.
pub fn start() {
    hosts::ensure_file();
    #[cfg(not(feature = "std"))]
    if let Some(network) = crate::platform::system().network() {
        network.set_host_name(&host_name());
    }
    for (index, card) in cards().iter().enumerate() {
        let settings = load(&guid(&card.mac));
        if !settings.config.dhcp || !settings.config.dns.is_empty() {
            if let Err(why) = apply(index, &settings.config) {
                eprintln!("OTW: the network settings were not applied: {why}");
            }
        }
    }
    release_dhcp();
}

/// Every card has its saved settings: the kernel's DHCP client, held since
/// the stack started (before drive C: could be read), may now ask for a
/// lease for the cards that want one (#41).
fn release_dhcp() {
    #[cfg(not(feature = "std"))]
    if let Some(network) = crate::platform::system().network() {
        network.settings_applied();
    }
    #[cfg(all(test, feature = "std"))]
    {
        let cards = cards();
        TEST_RELEASED.with(|r| *r.borrow_mut() = Some(cards));
    }
}

#[cfg(all(test, feature = "std"))]
thread_local! {
    /// The cards as they were when DHCP was released (tests).
    static TEST_RELEASED: std::cell::RefCell<Option<Vec<CardStatus>>> = const { std::cell::RefCell::new(None) };
}

/// The cards when `start` released DHCP, if it did (tests).
#[cfg(all(test, feature = "std"))]
fn released_with() -> Option<Vec<CardStatus>> {
    TEST_RELEASED.with(|r| r.borrow().clone())
}

#[cfg(any(test, feature = "testing"))]
#[allow(unused_imports, dead_code)]
pub mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// A drive C: of a test's own (its registry and hosts file).
    pub struct Drive(pub std::path::PathBuf);

    impl Drive {
        pub fn new(tag: &str) -> Self {
            let root = std::env::temp_dir().join(format!("otw-net-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
            Self(root)
        }
    }

    impl Drop for Drive {
        fn drop(&mut self) {
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
            set_test_cards(None);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// QEMU's user network, as DHCP gives it.
    pub fn qemu_card() -> CardStatus {
        CardStatus {
            driver: "virtio-net".into(),
            mac: [0x52, 0x54, 0x00, 0x12, 0x34, 0x56],
            link: true,
            speed: None,
            dhcp: true,
            address: Some((Ipv4Addr::new(10, 0, 2, 15), 24)),
            gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
            dns: vec![Ipv4Addr::new(10, 0, 2, 3)],
            dhcp_server: Some(Ipv4Addr::new(10, 0, 2, 2)),
            received: 120,
            sent: 80,
            dhcp_domain: None,
            wpad: None,
            dhcp_options: Vec::new(),
        }
    }

    #[test]
    fn masks_and_prefixes() {
        assert_eq!(mask(24), Ipv4Addr::new(255, 255, 255, 0));
        assert_eq!(mask(0), Ipv4Addr::UNSPECIFIED);
        assert_eq!(mask(32), Ipv4Addr::BROADCAST);
        assert_eq!(prefix(Ipv4Addr::new(255, 255, 240, 0)), Some(20));
        assert_eq!(prefix(Ipv4Addr::new(255, 0, 255, 0)), None, "not a mask");
        assert_eq!(prefix(Ipv4Addr::BROADCAST), Some(32));
        assert_eq!(guid(&[0x52, 0x54, 0, 0x12, 0x34, 0x56]), "{4F54572D-0000-4000-8000-525400123456}");
        let bytes = guid_bytes("{4F54572D-0000-4000-8000-525400123456}");
        assert_eq!(&bytes[..4], &[0x2D, 0x57, 0x54, 0x4F]);
        assert_eq!(&bytes[8..], &[0x80, 0, 0x52, 0x54, 0, 0x12, 0x34, 0x56]);
    }

    #[test]
    fn settings_are_kept_where_windows_keeps_them_and_switch_between_dhcp_and_static() {
        let _drive = Drive::new("store");
        let g = guid(&qemu_card().mac);
        assert_eq!(load(&g), Settings { config: CardConfig::automatic(), suffix: String::new() }, "automatic until set");
        let fixed = Settings {
            config: CardConfig {
                dhcp: false,
                address: Some((Ipv4Addr::new(10, 0, 2, 50), 24)),
                gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
                dns: vec![Ipv4Addr::new(10, 0, 2, 3), Ipv4Addr::new(1, 1, 1, 1)],
            },
            suffix: "example.lan".into(),
        };
        save(&g, &fixed);
        assert_eq!(load(&g), fixed);
        let key = interface_key(&g);
        assert_eq!(registry::query(&key, "EnableDHCP").unwrap().1, 0u32.to_le_bytes());
        assert_eq!(registry::query(&key, "IPAddress").unwrap(), (REG_MULTI_SZ, b"10.0.2.50\0".to_vec()));
        assert_eq!(registry::query(&key, "SubnetMask").unwrap().1, b"255.255.255.0\0");
        assert_eq!(registry::query(&key, "NameServer").unwrap().1, b"10.0.2.3,1.1.1.1");
        // Back to DHCP: the static address goes, the chosen name servers stay.
        let automatic = Settings { config: CardConfig { dhcp: true, dns: fixed.config.dns.clone(), ..CardConfig::default() }, suffix: String::new() };
        save(&g, &automatic);
        assert_eq!(load(&g), automatic);
        assert_eq!(registry::query(&key, "IPAddress").unwrap().1, b"0.0.0.0\0");
    }

    #[test]
    fn settings_that_cannot_work_are_refused() {
        let at = |a: [u8; 4], p: u8, g: Option<[u8; 4]>| Settings {
            config: CardConfig { dhcp: false, address: Some((Ipv4Addr::from(a), p)), gateway: g.map(Ipv4Addr::from), dns: vec![] },
            suffix: String::new(),
        };
        assert!(at([10, 0, 2, 50], 24, Some([10, 0, 2, 2])).check().is_ok());
        assert!(at([10, 0, 2, 50], 24, None).check().is_ok(), "no gateway: this network only");
        assert!(at([10, 0, 2, 50], 24, Some([10, 0, 3, 2])).check().unwrap_err().contains("not on the network"));
        assert!(at([10, 0, 2, 0], 24, None).check().unwrap_err().contains("network's own"));
        assert!(at([10, 0, 2, 255], 24, None).check().is_err());
        assert!(at([127, 0, 0, 5], 8, None).check().is_err());
        assert!(at([10, 0, 2, 50], 31, None).check().is_err());
        assert!(Settings { config: CardConfig { dhcp: false, ..CardConfig::default() }, suffix: String::new() }.check().is_err());
        assert!(Settings { config: CardConfig::automatic(), suffix: "a b".into() }.check().is_err());
        assert!(Settings { config: CardConfig::automatic(), suffix: "corp.example".into() }.check().is_ok());
    }

    #[test]
    fn the_computer_has_a_name_to_change() {
        let _drive = Drive::new("name");
        assert_eq!(computer_name(), DEFAULT_NAME);
        assert_eq!(host_name(), DEFAULT_NAME);
        set_computer_name("office-pc").unwrap();
        assert_eq!(computer_name(), "OFFICE-PC");
        assert_eq!(host_name(), "office-pc");
        assert!(set_computer_name("").is_err());
        assert!(set_computer_name("a name").is_err());
        assert!(set_computer_name("sixteen-letters1").is_err());
        assert!(set_computer_name("-pc").is_err());
        assert!(set_computer_name("1234").is_err());
        assert_eq!(computer_name(), "OFFICE-PC", "unchanged by a refused name");
    }

    /// #41: the kernel holds DHCP until the saved settings are applied, so a
    /// card set by hand is told its address before DHCP may ask for one.
    #[test]
    fn dhcp_is_released_only_after_the_saved_settings_are_applied() {
        let _drive = Drive::new("release");
        set_test_cards(Some(vec![qemu_card()]));
        let g = guid(&qemu_card().mac);
        let fixed = CardConfig { dhcp: false, address: Some((Ipv4Addr::new(10, 0, 2, 50), 24)), gateway: Some(Ipv4Addr::new(10, 0, 2, 2)), dns: vec![] };
        save(&g, &Settings { config: fixed, suffix: String::new() });
        assert_eq!(released_with(), None, "not before start-up");
        start();
        let cards = released_with().expect("start-up releases DHCP");
        assert!(!cards[0].dhcp, "the card was already set by hand when DHCP was released");
        assert_eq!(cards[0].address, Some((Ipv4Addr::new(10, 0, 2, 50), 24)));
    }

    #[test]
    fn dhcp_is_released_for_a_card_with_automatic_settings_too() {
        let _drive = Drive::new("release-auto");
        set_test_cards(Some(vec![qemu_card()]));
        start();
        let cards = released_with().expect("start-up releases DHCP");
        assert!(cards[0].dhcp);
    }

    #[test]
    fn a_static_address_takes_effect_on_the_card() {
        let _drive = Drive::new("apply");
        set_test_cards(Some(vec![qemu_card()]));
        let config = CardConfig { dhcp: false, address: Some((Ipv4Addr::new(10, 0, 2, 50), 24)), gateway: Some(Ipv4Addr::new(10, 0, 2, 2)), dns: vec![Ipv4Addr::new(9, 9, 9, 9)] };
        apply(0, &config).unwrap();
        let card = &cards()[0];
        assert!(!card.dhcp);
        assert_eq!(card.address, Some((Ipv4Addr::new(10, 0, 2, 50), 24)));
        assert_eq!(card.dns, vec![Ipv4Addr::new(9, 9, 9, 9)]);
        assert!(apply(3, &config).is_err());
        // Saved settings are applied at start-up.
        save(&guid(&qemu_card().mac), &Settings { config: CardConfig { dns: vec![Ipv4Addr::new(8, 8, 8, 8)], ..CardConfig::automatic() }, suffix: String::new() });
        start();
        assert_eq!(cards()[0].dns, vec![Ipv4Addr::new(8, 8, 8, 8)]);
        // What DHCP gave is recorded.
        record_dhcp(&guid(&qemu_card().mac), &qemu_card());
        assert_eq!(registry::query(&interface_key(&guid(&qemu_card().mac)), "DhcpIPAddress").unwrap().1, b"10.0.2.15");
    }

    #[test]
    fn a_leases_domain_and_wpad_script_are_what_detection_starts_from() {
        // #528: the lease's option 15 is the suffix when none is set, and
        // its option 252 is WPAD's script, while the card has the lease.
        let _drive = Drive::new("dhcp-wpad");
        set_test_cards(Some(vec![qemu_card()]));
        assert_eq!(dhcp_wpad(), None);
        assert_eq!(dns_suffix(), "");
        let leased = CardStatus { dhcp_domain: Some("corp.example".into()), wpad: Some("http://10.0.2.2:8080/wpad.dat".into()), ..qemu_card() };
        set_test_cards(Some(vec![leased.clone()]));
        assert_eq!(dhcp_wpad().as_deref(), Some("http://10.0.2.2:8080/wpad.dat"));
        assert_eq!(dns_suffix(), "corp.example");
        // Recorded as Windows records the lease's domain.
        record_dhcp(&guid(&leased.mac), &leased);
        assert_eq!(registry::query(&interface_key(&guid(&leased.mac)), "DhcpDomain").unwrap().1, b"corp.example");
        // A suffix set by hand wins over the lease's.
        save(&guid(&leased.mac), &Settings { config: CardConfig::automatic(), suffix: "own.example".into() });
        assert_eq!(dns_suffix(), "own.example");
        // No address (unplugged): no script from DHCP.
        set_test_cards(Some(vec![CardStatus { address: None, ..leased.clone() }]));
        assert_eq!(dhcp_wpad(), None);
        // Set by hand: the script its DHCPINFORM learnt (#638), if any.
        set_test_cards(Some(vec![CardStatus { dhcp: false, ..leased.clone() }]));
        assert_eq!(dhcp_wpad().as_deref(), Some("http://10.0.2.2:8080/wpad.dat"));
        set_test_cards(Some(vec![CardStatus { dhcp: false, wpad: None, ..leased }]));
        assert_eq!(dhcp_wpad(), None);
    }
}

/// The machine's own IPv4 address, the one it reaches the internet from
/// (asking the network which way it would go; nothing is sent). None
/// without a network.
pub fn local_ipv4() -> Option<Ipv4Addr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:53").ok()?;
    match socket.local_addr().ok()? {
        std::net::SocketAddr::V4(address) if !address.ip().is_unspecified() && !address.ip().is_loopback() => Some(*address.ip()),
        _ => None,
    }
}
