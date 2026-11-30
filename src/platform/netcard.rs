//! A network card as the system reports it, and how its addresses are
//! set: what the kernel's TCP/IP stack and the library (Settings, IP
//! Helper) say to each other.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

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

impl CardConfig {
    pub fn automatic() -> Self {
        Self { dhcp: true, ..Self::default() }
    }
}
