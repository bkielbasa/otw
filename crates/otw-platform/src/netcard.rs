//! A network card as the system reports it, and how its addresses are
//! set: what the kernel's TCP/IP stack and the library (Settings, IP
//! Helper) say to each other.

#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;

use core::net::Ipv4Addr;

/// A card and its state now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardStatus {
    /// The driver's name ("virtio-net", "e1000e", ...).
    pub driver: String,
    pub mac: [u8; 6],
    /// A cable in and the link negotiated.
    pub link: bool,
    /// Bits per second, when the card says.
    pub speed: Option<u64>,
    /// Whether its address comes from DHCP.
    pub dhcp: bool,
    /// Its address and prefix length.
    pub address: Option<(Ipv4Addr, u8)>,
    pub gateway: Option<Ipv4Addr>,
    /// The name servers in use.
    pub dns: Vec<Ipv4Addr>,
    /// The DHCP server that gave the address.
    pub dhcp_server: Option<Ipv4Addr>,
    /// The lease's domain name (DHCP option 15): the card's DNS suffix
    /// when none is set by hand.
    pub dhcp_domain: Option<String>,
    /// The lease's proxy auto-config address (DHCP option 252, WPAD's),
    /// which detection asks before DNS (#528).
    pub wpad: Option<String>,
    /// Frames received and sent.
    pub received: u64,
    pub sent: u64,
}

/// How a card's addresses are set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardConfig {
    /// From DHCP; else `address` and `gateway`.
    pub dhcp: bool,
    pub address: Option<(Ipv4Addr, u8)>,
    pub gateway: Option<Ipv4Addr>,
    /// The name servers chosen (empty: DHCP's).
    pub dns: Vec<Ipv4Addr>,
}

/// DHCP option 15, the domain name.
pub const OPTION_DOMAIN_NAME: u8 = 15;
/// DHCP option 252: the proxy auto-config script's address (WPAD).
pub const OPTION_WPAD: u8 = 252;
/// The options a DHCP client asks for (its parameter request list):
/// subnet mask, router, name servers, domain name and WPAD's script, the
/// way Windows asks for 252 to find its proxy.
pub const PARAMETER_REQUEST_LIST: &[u8] = &[1, 3, 6, OPTION_DOMAIN_NAME, OPTION_WPAD];

/// A DHCP option's text (a domain name, WPAD's URL): servers end it with
/// NULs or not (ISC dhcpd's and Windows' do, dnsmasq's don't), so
/// trailing NULs and spaces go. None for an empty one, or one that is not
/// printable ASCII (a URL or a name never is anything else; a server that
/// sends something else is not to be followed).
pub fn dhcp_text(data: &[u8]) -> Option<String> {
    let end = data.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    let text = core::str::from_utf8(&data[..end]).ok()?.trim();
    if text.is_empty() || !text.bytes().all(|b| (0x21..0x7F).contains(&b)) {
        return None;
    }
    Some(text.to_string())
}

/// WPAD's script address from option 252: an http(s) URL only (Windows
/// ignores anything else there).
pub fn dhcp_wpad(data: &[u8]) -> Option<String> {
    let text = dhcp_text(data)?;
    let lower = text.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://")).then_some(text)
}

impl CardConfig {
    pub fn automatic() -> Self {
        Self { dhcp: true, ..Self::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dhcp_texts_lose_their_nul_and_garbage_is_refused() {
        assert_eq!(dhcp_text(b"corp.example").as_deref(), Some("corp.example"));
        assert_eq!(dhcp_text(b"corp.example\0").as_deref(), Some("corp.example"));
        assert_eq!(dhcp_text(b"corp.example\0\0\0").as_deref(), Some("corp.example"));
        assert_eq!(dhcp_text(b""), None);
        assert_eq!(dhcp_text(b"\0"), None);
        assert_eq!(dhcp_text(b"a\0b"), None, "a NUL inside");
        assert_eq!(dhcp_text(b"bad name"), None);
        assert_eq!(dhcp_text(&[0xC3, 0x28]), None, "not UTF-8");
        assert_eq!(dhcp_text("caf\u{e9}.example".as_bytes()), None);
        assert_eq!(dhcp_wpad(b"http://wpad.corp.example/wpad.dat\0").as_deref(), Some("http://wpad.corp.example/wpad.dat"));
        assert_eq!(dhcp_wpad(b"HTTPS://10.0.0.1:8443/proxy.pac").as_deref(), Some("HTTPS://10.0.0.1:8443/proxy.pac"));
        assert_eq!(dhcp_wpad(b"ftp://x/wpad.dat"), None);
        assert_eq!(dhcp_wpad(b"wpad.dat"), None);
        assert!(PARAMETER_REQUEST_LIST.contains(&OPTION_WPAD) && PARAMETER_REQUEST_LIST.starts_with(&[1, 3, 6]));
    }
}
