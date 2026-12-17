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
    /// The options of the DHCP server's last answer for the card, by
    /// code, as sent: its lease's ACK, or with an address set by hand
    /// the ACK to its DHCPINFORM (#638). What dhcpcsvc's
    /// DhcpRequestParams gives programs (#637).
    pub dhcp_options: Vec<(u8, Vec<u8>)>,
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

impl CardStatus {
    /// DHCP option `code` as the server sent it, if it did.
    pub fn dhcp_option(&self, code: u8) -> Option<&[u8]> {
        self.dhcp_options.iter().find(|(c, _)| *c == code).map(|(_, data)| data.as_slice())
    }
}

// ── DHCPINFORM (#638) ────────────────────────────────────────────────────
//
// A card whose address is set by hand asks the DHCP server for the
// network's options alone (WPAD's 252, the domain name) with a DHCPINFORM,
// as Windows does (RFC 2131 3.4); the server answers with a DHCPACK
// without a lease.

/// The DHCP server's and client's UDP ports.
pub const DHCP_SERVER_PORT: u16 = 67;
pub const DHCP_CLIENT_PORT: u16 = 68;
/// DHCP message types (option 53).
pub const DHCPACK: u8 = 5;
pub const DHCPINFORM: u8 = 8;
const MAGIC_COOKIE: [u8; 4] = [0x63, 0x82, 0x53, 0x63];
/// The fixed part of a BOOTP message, before the magic cookie.
const BOOTP_FIXED: usize = 236;

/// A DHCPINFORM from `mac` at `address`: the UDP payload, broadcast to
/// port 67. It names the client (61, the hardware address; 12, `host`),
/// its vendor class as Windows' ("MSFT 5.0", 60) and asks for
/// [`PARAMETER_REQUEST_LIST`]; padded to BOOTP's 300 bytes, which some
/// servers want.
pub fn inform_packet(mac: [u8; 6], address: Ipv4Addr, xid: u32, host: Option<&str>) -> Vec<u8> {
    let mut packet = vec![0u8; BOOTP_FIXED];
    packet[0] = 1; // BOOTREQUEST
    packet[1] = 1; // Ethernet
    packet[2] = 6;
    packet[4..8].copy_from_slice(&xid.to_be_bytes());
    // ciaddr: the address it has (the reply comes to it, unicast).
    packet[12..16].copy_from_slice(&address.octets());
    packet[28..34].copy_from_slice(&mac);
    packet.extend_from_slice(&MAGIC_COOKIE);
    packet.extend_from_slice(&[53, 1, DHCPINFORM]);
    packet.extend_from_slice(&[61, 7, 1]);
    packet.extend_from_slice(&mac);
    if let Some(host) = host.filter(|h| !h.is_empty() && h.len() < 256) {
        packet.extend_from_slice(&[12, host.len() as u8]);
        packet.extend_from_slice(host.as_bytes());
    }
    packet.extend_from_slice(&[60, 8]);
    packet.extend_from_slice(b"MSFT 5.0");
    packet.extend_from_slice(&[55, PARAMETER_REQUEST_LIST.len() as u8]);
    packet.extend_from_slice(PARAMETER_REQUEST_LIST);
    packet.push(255);
    if packet.len() < 300 {
        packet.resize(300, 0);
    }
    packet
}

/// A DHCP message's options (after the magic cookie), by code; an option
/// sent in pieces (RFC 3396) is put together. None if it is no DHCP
/// message or its options run past its end.
pub fn dhcp_options(payload: &[u8]) -> Option<Vec<(u8, Vec<u8>)>> {
    if payload.len() < BOOTP_FIXED + 4 || payload[BOOTP_FIXED..BOOTP_FIXED + 4] != MAGIC_COOKIE {
        return None;
    }
    let mut options: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut at = BOOTP_FIXED + 4;
    while at < payload.len() {
        let code = payload[at];
        match code {
            0 => at += 1,
            255 => break,
            _ => {
                let length = *payload.get(at + 1)? as usize;
                let data = payload.get(at + 2..at + 2 + length)?;
                match options.iter_mut().find(|(c, _)| *c == code) {
                    Some((_, kept)) => kept.extend_from_slice(data),
                    None => options.push((code, data.to_vec())),
                }
                at += 2 + length;
            }
        }
    }
    Some(options)
}

/// The server's answer to the DHCPINFORM `xid` from `mac`: a DHCPACK's
/// options (its message type left out), or None for anything else (another
/// client's, another exchange's, a NAK).
pub fn inform_ack(payload: &[u8], xid: u32, mac: [u8; 6]) -> Option<Vec<(u8, Vec<u8>)>> {
    if payload.len() < BOOTP_FIXED || payload[0] != 2 || payload[4..8] != xid.to_be_bytes() || payload[28..34] != mac {
        return None;
    }
    let mut options = dhcp_options(payload)?;
    let kind = options.iter().position(|(c, _)| *c == 53)?;
    if options[kind].1.as_slice() != [DHCPACK] {
        return None;
    }
    options.remove(kind);
    Some(options)
}

/// How many DHCPINFORMs are sent without an answer before the card goes
/// without the options, and the wait after the first (doubled after each),
/// as Windows retries.
pub const INFORM_TRIES: u8 = 4;
pub const INFORM_FIRST_WAIT_US: u64 = 4_000_000;

/// What [`Informer::step`] says to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InformStep {
    /// Nothing now.
    Wait,
    /// The network changed (another address or router, the cable out and
    /// in, back to DHCP): the options learnt go, and any exchange stops.
    Forget,
    /// Send a DHCPINFORM with this transaction id.
    Send(u32),
    /// No answer after [`INFORM_TRIES`]: stop listening.
    GiveUp,
}

/// When a card set by hand asks with DHCPINFORM: once for each network it
/// is on (its address and router, with the cable in), again on a change,
/// retried while unanswered.
#[derive(Debug, Default)]
pub struct Informer {
    /// The network asked about (None: not set by hand, or no link).
    network: Option<(Ipv4Addr, Option<Ipv4Addr>)>,
    xid: u32,
    tries: u8,
    next_us: u64,
    answered: bool,
}

impl Informer {
    pub const fn new() -> Self {
        Self { network: None, xid: 0, tries: 0, next_us: 0, answered: false }
    }

    /// What to do at `now_us`, the card being on `network` (its address
    /// and router while set by hand with a link, else None); `xid_seed`
    /// becomes the transaction id of a new exchange.
    pub fn step(&mut self, now_us: u64, network: Option<(Ipv4Addr, Option<Ipv4Addr>)>, xid_seed: u32) -> InformStep {
        if network != self.network {
            *self = Self { network, xid: xid_seed, tries: 0, next_us: now_us, answered: false };
            return InformStep::Forget;
        }
        if network.is_none() || self.answered || self.tries > INFORM_TRIES || now_us < self.next_us {
            return InformStep::Wait;
        }
        if self.tries == INFORM_TRIES {
            self.tries += 1;
            return InformStep::GiveUp;
        }
        self.next_us = now_us + (INFORM_FIRST_WAIT_US << self.tries);
        self.tries += 1;
        InformStep::Send(self.xid)
    }

    /// The exchange being waited for, if one is: its transaction id.
    pub fn waiting(&self) -> Option<u32> {
        (self.network.is_some() && !self.answered && self.tries > 0 && self.tries <= INFORM_TRIES).then_some(self.xid)
    }

    /// Its answer came: no more INFORMs on this network.
    pub fn answered(&mut self) {
        self.answered = true;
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

    const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];

    #[test]
    fn an_inform_is_a_bootp_request_from_the_address_set_by_hand() {
        // #638: what Windows sends with an address set by hand (RFC 2131
        // 4.4.3): ciaddr set, no lease asked for, the options asked for.
        let packet = inform_packet(MAC, Ipv4Addr::new(10, 0, 2, 15), 0x1234_5678, Some("otw"));
        assert_eq!(packet.len(), 300, "padded to BOOTP's minimum");
        assert_eq!(&packet[0..4], &[1, 1, 6, 0], "BOOTREQUEST, Ethernet");
        assert_eq!(&packet[4..8], &[0x12, 0x34, 0x56, 0x78]);
        assert_eq!(&packet[8..12], &[0; 4], "secs, flags: a unicast answer");
        assert_eq!(&packet[12..16], &[10, 0, 2, 15], "ciaddr");
        assert_eq!(&packet[16..28], &[0; 12], "yiaddr, siaddr, giaddr");
        assert_eq!(&packet[28..34], &MAC);
        assert_eq!(&packet[236..240], &MAGIC_COOKIE);
        let options = dhcp_options(&packet).unwrap();
        let find = |code: u8| options.iter().find(|(c, _)| *c == code).map(|(_, d)| d.clone());
        assert_eq!(options[0], (53, vec![DHCPINFORM]), "the message type first");
        assert_eq!(find(61).unwrap(), [&[1u8][..], &MAC].concat());
        assert_eq!(find(12).unwrap(), b"otw");
        assert_eq!(find(60).unwrap(), b"MSFT 5.0");
        assert_eq!(find(55).unwrap(), PARAMETER_REQUEST_LIST);
        assert!(find(50).is_none() && find(51).is_none(), "no address or lease time asked for");
        assert!(dhcp_options(&inform_packet(MAC, Ipv4Addr::new(10, 0, 2, 15), 1, None)).unwrap().iter().all(|(c, _)| *c != 12));
        assert!(dhcp_options(&inform_packet(MAC, Ipv4Addr::new(10, 0, 2, 15), 1, Some(""))).unwrap().iter().all(|(c, _)| *c != 12));
    }

    /// A server's reply: `kind` (option 53), to `xid` and `mac`, with
    /// `options` after.
    fn reply(kind: u8, xid: u32, mac: [u8; 6], options: &[(u8, &[u8])]) -> Vec<u8> {
        let mut packet = vec![0u8; BOOTP_FIXED];
        packet[0] = 2;
        packet[1] = 1;
        packet[2] = 6;
        packet[4..8].copy_from_slice(&xid.to_be_bytes());
        packet[28..34].copy_from_slice(&mac);
        packet.extend_from_slice(&MAGIC_COOKIE);
        packet.extend_from_slice(&[53, 1, kind]);
        for (code, data) in options {
            packet.extend_from_slice(&[*code, data.len() as u8]);
            packet.extend_from_slice(data);
        }
        packet.extend_from_slice(&[255, 0, 0, 0]);
        packet
    }

    #[test]
    fn the_acks_options_are_kept_as_sent() {
        let wpad: &[u8] = b"http://10.0.2.2:8123/wpad.dat\0";
        let ack = reply(DHCPACK, 7, MAC, &[(54, &[10, 0, 2, 2]), (252, wpad), (15, b"corp.example")]);
        let options = inform_ack(&ack, 7, MAC).unwrap();
        assert_eq!(options, [(54, vec![10, 0, 2, 2]), (252, wpad.to_vec()), (15, b"corp.example".to_vec())], "53 left out, 252's NUL kept");
        let status = CardStatus { dhcp_options: options, ..CardStatus::default() };
        assert_eq!(status.dhcp_option(252), Some(wpad));
        assert_eq!(status.dhcp_option(3), None);
        // Not ours: another exchange, another card, a NAK, a request.
        assert_eq!(inform_ack(&ack, 8, MAC), None);
        assert_eq!(inform_ack(&ack, 7, [2, 0, 0, 0, 0, 1]), None);
        assert_eq!(inform_ack(&reply(6, 7, MAC, &[]), 7, MAC), None);
        let mut request = ack.clone();
        request[0] = 1;
        assert_eq!(inform_ack(&request, 7, MAC), None);
        assert_eq!(inform_ack(&ack[..200], 7, MAC), None);
        // An option cut short is a broken message; pieces are joined
        // (RFC 3396); pads are skipped.
        let mut cut = reply(DHCPACK, 7, MAC, &[]);
        cut.truncate(cut.len() - 4);
        cut.extend_from_slice(&[252, 10, b'h']);
        assert_eq!(dhcp_options(&cut), None);
        let split = reply(DHCPACK, 7, MAC, &[(252, b"http://a/"), (0, b""), (252, b"wpad.dat")]);
        let options = dhcp_options(&split).unwrap();
        assert_eq!(options.iter().find(|(c, _)| *c == 252).unwrap().1, b"http://a/wpad.dat");
    }

    #[test]
    fn an_inform_goes_once_per_network_and_is_retried_while_unanswered() {
        let net = Some((Ipv4Addr::new(10, 0, 2, 15), Some(Ipv4Addr::new(10, 0, 2, 2))));
        let mut informer = Informer::new();
        // Not set by hand (or no link): nothing.
        assert_eq!(informer.step(0, None, 1), InformStep::Wait);
        assert_eq!(informer.waiting(), None);
        // Set by hand: the old options go, then one INFORM at once.
        assert_eq!(informer.step(10, net, 42), InformStep::Forget);
        assert_eq!(informer.step(10, net, 99), InformStep::Send(42));
        assert_eq!(informer.waiting(), Some(42));
        assert_eq!(informer.step(11, net, 99), InformStep::Wait);
        // Unanswered: again after 4 s, 8 s, 16 s, then it gives up.
        assert_eq!(informer.step(10 + 4_000_000, net, 99), InformStep::Send(42));
        assert_eq!(informer.step(10 + 4_000_000 + 7_999_999, net, 99), InformStep::Wait);
        assert_eq!(informer.step(10 + 12_000_000, net, 99), InformStep::Send(42));
        assert_eq!(informer.step(10 + 28_000_000, net, 99), InformStep::Send(42));
        assert_eq!(informer.waiting(), Some(42));
        assert_eq!(informer.step(10 + 60_000_000, net, 99), InformStep::GiveUp);
        assert_eq!(informer.waiting(), None);
        assert_eq!(informer.step(10 + 600_000_000, net, 99), InformStep::Wait, "given up for this network");
        // A new network (another address; the cable out and in): asked anew.
        let other = Some((Ipv4Addr::new(192, 168, 1, 20), Some(Ipv4Addr::new(192, 168, 1, 1))));
        assert_eq!(informer.step(700_000_000, other, 7), InformStep::Forget);
        assert_eq!(informer.step(700_000_000, other, 8), InformStep::Send(7));
        informer.answered();
        assert_eq!(informer.waiting(), None);
        assert_eq!(informer.step(900_000_000, other, 8), InformStep::Wait, "answered: once");
        assert_eq!(informer.step(900_000_001, None, 8), InformStep::Forget, "unplugged");
        assert_eq!(informer.step(900_000_002, other, 9), InformStep::Forget);
        assert_eq!(informer.step(900_000_002, other, 10), InformStep::Send(9), "plugged in again: asked again");
    }
}
