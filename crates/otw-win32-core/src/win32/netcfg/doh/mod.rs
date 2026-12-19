//! DNS over HTTPS (RFC 8484, #526): names asked of a name server over
//! HTTPS instead of plain UDP, per server, as Windows' DNS Client does.
//!
//! What Windows keeps, and where (measured, `scripts/windows-oracle/
//! doh526.ps1`, testdata `doh526-windows.txt`):
//!
//! - `HKLM\SYSTEM\CurrentControlSet\Services\Dnscache\Parameters\
//!   DohWellKnownServers\<address>`: a server's template (`Template`,
//!   REG_SZ) and switches (`Flags`, REG_QWORD: 4 fall back to plain UDP,
//!   8 upgrade to DoH). Windows ships twelve, template only; `netsh dns
//!   add|set encryption` writes both values, `delete` takes the values
//!   and leaves the key.
//! - `...\Dnscache\Parameters\EnableAutoDoh` (REG_DWORD): the
//!   computer's switch, 0 no DoH at all, 1 (or none) where asked, 2 every
//!   listed server upgraded.
//! - `...\Dnscache\InterfaceSpecificParameters\{card}\
//!   DohInterfaceSettings\Doh\<address>`: a card's own setting for a
//!   server (SetInterfaceDnsSettings, the Settings app's): `DohFlags`
//!   (REG_QWORD: 1 the listed template, 2 its own `DohTemplate`, 4 fall
//!   back; one of 1 and 2 turns DoH on) and `DohTemplate` (REG_SZ).
//!
//! Lookups (Windows Server 2025, a card whose server is 1.1.1.1): upgraded
//! without fallback and the certificate not the template's, the lookup
//! fails at once with DNS_ERROR_RCODE_SERVER_FAILURE (WSATRY_AGAIN from
//! getaddrinfo), and no plain question goes; with fallback it is answered
//! in plain text.
//!
//! The question goes as an `application/dns-message` body (POST), or as
//! `?dns=` base64url (GET) when the template says `{?dns}` (RFC 6570's
//! form-style query, as RFC 8484 4.1 writes the templates). The server is
//! reached at the name server's own address, its certificate checked
//! against the template's host name, so a DoH server's name never needs
//! a lookup itself. The way there (TLS over TCP) is the network leaf's
//! ([`Transport`], registered with the core as the redirector is): the
//! core has no TLS.
//!
//! A server set to DoH without fallback fails closed: when its DoH server
//! cannot be reached, its certificate is wrong or it does not answer DNS,
//! no plain-text question is sent. With fallback, the plain lookup is
//! made and the trace (`OTW_TRACE_NET`) says why.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

pub mod message;
pub mod netsh;

#[cfg(test)]
mod tests;

/// How long a DoH exchange may take (connection, TLS, answer).
pub const TIMEOUT: Duration = Duration::from_secs(5);

/// The DoH templates Windows knows for the public resolvers it ships
/// (measured: `DohWellKnownServers` of Windows Server 2022 and 2025, the
/// same twelve) — the providers' documented addresses: Cloudflare
/// (developers.cloudflare.com/1.1.1.1/encryption/dns-over-https), Google
/// Public DNS (developers.google.com/speed/public-dns/docs/doh) and Quad9
/// (quad9.net/service/service-addresses-and-features).
pub const WELL_KNOWN: [(&str, &str); 12] = [
    ("1.1.1.1", "https://cloudflare-dns.com/dns-query"),
    ("1.0.0.1", "https://cloudflare-dns.com/dns-query"),
    ("2606:4700:4700::1111", "https://cloudflare-dns.com/dns-query"),
    ("2606:4700:4700::1001", "https://cloudflare-dns.com/dns-query"),
    ("8.8.8.8", "https://dns.google/dns-query"),
    ("8.8.4.4", "https://dns.google/dns-query"),
    ("2001:4860:4860::8888", "https://dns.google/dns-query"),
    ("2001:4860:4860::8844", "https://dns.google/dns-query"),
    ("9.9.9.9", "https://dns.quad9.net/dns-query"),
    ("149.112.112.112", "https://dns.quad9.net/dns-query"),
    ("2620:fe::fe", "https://dns.quad9.net/dns-query"),
    ("2620:fe::9", "https://dns.quad9.net/dns-query"),
];

/// The DNS Client's settings.
pub const PARAMETERS: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\Dnscache\Parameters";
/// One key per server address under it: `Template` (REG_SZ) and `Flags`
/// (REG_QWORD, [`FLAG_UDP_FALLBACK`] | [`FLAG_AUTO_UPGRADE`]; the shipped
/// entries have none).
pub const SERVERS: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\Dnscache\Parameters\DohWellKnownServers";
/// `{guid}\DohInterfaceSettings\Doh\<address>`: `DohFlags` (REG_QWORD)
/// and `DohTemplate` (REG_SZ), a card's own setting for a server.
pub const INTERFACES: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\Dnscache\InterfaceSpecificParameters";
/// `netsh dns add encryption ... udpfallback=yes`.
pub const FLAG_UDP_FALLBACK: u64 = 0x4;
/// `... autoupgrade=yes`.
pub const FLAG_AUTO_UPGRADE: u64 = 0x8;
/// `EnableAutoDoh` (REG_DWORD) under [`PARAMETERS`]: `netsh dns add
/// global doh=no|yes|auto` writes 0, 1, 2.
pub const ENABLE_AUTO_DOH: &str = "EnableAutoDoh";

const REG_SZ: u32 = 1;
const REG_DWORD: u32 = 4;
const REG_QWORD: u32 = 11;

/// A server's encryption settings (`netsh dns ... encryption`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub server: IpAddr,
    pub template: String,
    /// Its lookups go over DoH.
    pub auto_upgrade: bool,
    /// When DoH fails, plain text is tried.
    pub udp_fallback: bool,
}

impl Entry {
    pub fn flags(&self) -> u64 {
        (if self.auto_upgrade { FLAG_AUTO_UPGRADE } else { 0 }) | if self.udp_fallback { FLAG_UDP_FALLBACK } else { 0 }
    }
}

fn text_value(path: &str, name: &str) -> Option<String> {
    crate::win32::registry::query(path, name).map(|(_, data)| String::from_utf8_lossy(&data).trim_end_matches('\0').to_string())
}

fn number_value(path: &str, name: &str) -> Option<u64> {
    crate::win32::registry::query(path, name).map(|(_, data)| {
        let mut bytes = [0u8; 8];
        for (to, from) in bytes.iter_mut().zip(data.iter()) {
            *to = *from;
        }
        u64::from_le_bytes(bytes)
    })
}

/// The settings of `server`, if it has any (a key without a template, as
/// `netsh dns delete encryption` leaves it, has none).
pub fn entry(server: IpAddr) -> Option<Entry> {
    let key = format!("{SERVERS}\\{server}");
    let template = text_value(&key, "Template")?;
    let flags = number_value(&key, "Flags").unwrap_or(0);
    Some(Entry { server, template, auto_upgrade: flags & FLAG_AUTO_UPGRADE != 0, udp_fallback: flags & FLAG_UDP_FALLBACK != 0 })
}

/// Every server's settings, in the order `netsh dns show encryption`
/// lists them (measured: IPv4 addresses by their in_addr read as a
/// little-endian number, greatest first, then IPv6 addresses in byte
/// order).
pub fn entries() -> Vec<Entry> {
    let mut all: Vec<Entry> = crate::win32::registry::subkeys(SERVERS).iter().filter_map(|name| name.parse::<IpAddr>().ok()).filter_map(entry).collect();
    all.sort_by_key(|e| match e.server {
        IpAddr::V4(v4) => (0u8, u128::MAX - u32::from_le_bytes(v4.octets()) as u128),
        IpAddr::V6(v6) => (1u8, u128::from_be_bytes(v6.octets())),
    });
    all
}

/// Keep a server's settings, as netsh writes them.
pub fn save(entry: &Entry) {
    let key = format!("{SERVERS}\\{}", entry.server);
    crate::win32::registry::set(&key, "Template", REG_SZ, entry.template.as_bytes());
    crate::win32::registry::set(&key, "Flags", REG_QWORD, &entry.flags().to_le_bytes());
    crate::win32::registry::flush();
}

/// Forget a server's settings: its values go, its key stays (as `netsh
/// dns delete encryption` leaves it).
pub fn delete(server: IpAddr) {
    let key = format!("{SERVERS}\\{server}");
    crate::win32::registry::delete_value(&key, "Template");
    crate::win32::registry::delete_value(&key, "Flags");
    crate::win32::registry::flush();
}

/// The computer's DoH switch (`netsh dns add global doh=`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Global {
    /// DoH is never used.
    No,
    /// Where a server or a card says so (the default).
    #[default]
    Yes,
    /// Every server with a template only over DoH.
    Auto,
}

pub fn global() -> Global {
    match number_value(PARAMETERS, ENABLE_AUTO_DOH) {
        Some(0) => Global::No,
        Some(2) => Global::Auto,
        _ => Global::Yes,
    }
}

pub fn set_global(global: Global) {
    let value: u32 = match global {
        Global::No => 0,
        Global::Yes => 1,
        Global::Auto => 2,
    };
    crate::win32::registry::set(PARAMETERS, ENABLE_AUTO_DOH, REG_DWORD, &value.to_le_bytes());
    crate::win32::registry::flush();
}

/// A card's own setting for one of its servers (Settings > Network's).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardSetting {
    pub mode: Mode,
    /// A template of its own (None: the server's entry's).
    pub template: Option<String>,
}

/// DohFlags' bits (netioapi.h's DNS_DOH_SERVER_SETTINGS_*): DoH with
/// the server's own (well-known) template, with the card's template, and
/// plain text when DoH fails.
pub const CARD_AUTO_TEMPLATE: u64 = 0x1;
pub const CARD_MANUAL_TEMPLATE: u64 = 0x2;
pub const CARD_FALLBACK: u64 = 0x4;

/// Measured (SetInterfaceDnsSettings, then a lookup): one of the two
/// template bits turns DoH on, both or neither leave it off; the fallback
/// bit counts only with one.
fn card_mode(flags: u64) -> Mode {
    match flags & (CARD_AUTO_TEMPLATE | CARD_MANUAL_TEMPLATE) {
        CARD_AUTO_TEMPLATE | CARD_MANUAL_TEMPLATE if flags & CARD_FALLBACK != 0 => Mode::OnWithFallback,
        CARD_AUTO_TEMPLATE | CARD_MANUAL_TEMPLATE => Mode::On,
        _ => Mode::Off,
    }
}

fn card_flags(setting: &CardSetting) -> u64 {
    let template = if setting.template.is_some() { CARD_MANUAL_TEMPLATE } else { CARD_AUTO_TEMPLATE };
    template | if setting.mode == Mode::OnWithFallback { CARD_FALLBACK } else { 0 }
}

/// The key of card `guid`'s setting for `server` (Windows writes the GUID
/// in small letters there).
fn card_key(guid: &str, server: Ipv4Addr) -> String {
    format!("{INTERFACES}\\{}\\DohInterfaceSettings\\Doh\\{server}", guid.to_ascii_lowercase())
}

/// What card `guid` says of `server`, if it turns DoH on (DohFlags that
/// leave it off say nothing: the server's entry decides).
pub fn card_setting(guid: &str, server: Ipv4Addr) -> Option<CardSetting> {
    let key = card_key(guid, server);
    let flags = number_value(&key, "DohFlags")?;
    let mode = card_mode(flags);
    let template = text_value(&key, "DohTemplate").filter(|t| !t.is_empty() && flags & CARD_MANUAL_TEMPLATE != 0);
    (mode != Mode::Off).then_some(CardSetting { mode, template })
}

/// Keep what card `guid` says of `server`, as SetInterfaceDnsSettings
/// writes it (Off: its key goes; a template of its own: DohTemplate and
/// the manual bit, else the automatic bit and no DohTemplate).
pub fn save_card_setting(guid: &str, server: Ipv4Addr, setting: &CardSetting) {
    let key = card_key(guid, server);
    if setting.mode == Mode::Off {
        crate::win32::registry::delete_key(&key);
    } else {
        crate::win32::registry::set(&key, "DohFlags", REG_QWORD, &card_flags(setting).to_le_bytes());
        match &setting.template {
            Some(template) => crate::win32::registry::set(&key, "DohTemplate", REG_SZ, template.as_bytes()),
            None => crate::win32::registry::delete_value(&key, "DohTemplate"),
        }
    }
    crate::win32::registry::flush();
}

/// How `server` is asked through card `guid`: the card's setting, else
/// the server's entry, as the computer's switch allows; and the template.
pub fn server(guid: Option<&str>, address: Ipv4Addr) -> Server {
    let entry = entry(IpAddr::V4(address));
    let card = guid.and_then(|g| card_setting(g, address));
    let template = card.as_ref().and_then(|c| c.template.clone()).or_else(|| entry.as_ref().map(|e| e.template.clone()));
    let mode = match global() {
        Global::No => Mode::Off,
        global => match (&card, &entry) {
            (Some(card), _) => card.mode,
            (None, Some(e)) if e.auto_upgrade => if e.udp_fallback { Mode::OnWithFallback } else { Mode::On },
            // Measured: auto upgrades every server with a template, its
            // udpfallback still allowing plain text.
            (None, Some(e)) if global == Global::Auto => if e.udp_fallback { Mode::OnWithFallback } else { Mode::On },
            _ => Mode::Off,
        },
    };
    Server { address, mode, template }
}

/// The name servers lookups go to now, and how: the first card's (as
/// DHCP gave them, else as set by hand).
pub fn servers() -> Vec<Server> {
    let Some(card) = super::cards().into_iter().next() else {
        return Vec::new();
    };
    let guid = super::guid(&card.mac);
    let addresses = if card.dns.is_empty() { super::load(&guid).config.dns } else { card.dns.clone() };
    addresses.into_iter().map(|address| server(Some(&guid), address)).collect()
}

/// A DoH server's URI template, read for a question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    /// The host name the certificate must be for (and Host's value).
    pub host: String,
    pub port: u16,
    /// The path and any query, without the `{?dns}` expression.
    pub path: String,
    /// Asked with GET and `dns=` (the template has `{?dns}` or
    /// `{&dns}`), else with POST.
    pub get: bool,
}

/// A question, as it goes to a DoH server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub get: bool,
    /// The request's target (path and query).
    pub target: String,
    /// POST's body: the DNS message.
    pub body: Vec<u8>,
}

impl Template {
    /// An `https://host[:port]/path[{?dns}]` template; None for anything
    /// else (Windows keeps `http://` templates too, but a question in
    /// plain HTTP would be no better than UDP: OTW treats it as a DoH
    /// server it cannot reach).
    pub fn parse(text: &str) -> Option<Template> {
        let text = text.trim();
        let rest = text.get(..8).filter(|s| s.eq_ignore_ascii_case("https://")).map(|_| &text[8..])?;
        let (authority, path) = rest.find(['/', '{', '?']).map_or((rest, "/"), |at| (&rest[..at], &rest[at..]));
        if authority.is_empty() || authority.contains('@') {
            return None;
        }
        let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
            let (host, after) = bracketed.split_once(']')?;
            (host, after.strip_prefix(':'))
        } else {
            match authority.rsplit_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (authority, None),
            }
        };
        let port = match port {
            Some(port) => port.parse::<u16>().ok().filter(|&p| p != 0)?,
            None => 443,
        };
        if host.is_empty() || host.contains(|c: char| c.is_whitespace() || c == '/') {
            return None;
        }
        let mut path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
        let mut get = false;
        for expression in ["{?dns}", "{&dns}"] {
            if let Some(at) = path.find(expression) {
                path.replace_range(at..at + expression.len(), "");
                get = true;
            }
        }
        if path.contains(['{', '}']) {
            return None;
        }
        Some(Template { host: host.to_ascii_lowercase(), port, path, get })
    }

    /// The request that asks `question` (a DNS message).
    pub fn request(&self, question: &[u8]) -> Request {
        if self.get {
            let join = if self.path.contains('?') { '&' } else { '?' };
            Request { get: true, target: format!("{}{join}dns={}", self.path, message::base64url(question)), body: Vec::new() }
        } else {
            Request { get: false, target: self.path.clone(), body: question.to_vec() }
        }
    }
}

/// The way to a DoH server, which the network leaf provides.
pub trait Transport: Sync {
    /// Send `request` to `server` (at the template's port) over TLS, the
    /// certificate checked against the template's host name; the body of
    /// a 200 answer of type `application/dns-message`. Err: why not, for
    /// the trace.
    fn exchange(&self, server: IpAddr, template: &Template, request: &Request, timeout: Duration) -> Result<Vec<u8>, String>;
}

/// The transport the leaves registered, if any.
pub fn transport() -> Option<&'static dyn Transport> {
    crate::win32::dlls::registry::doh_transport()
}

/// What a server's lookups go over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Plain UDP (and TCP).
    #[default]
    Off,
    /// DoH only: fails closed.
    On,
    /// DoH, then plain text when DoH fails.
    OnWithFallback,
}

/// A name server and how it is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub address: Ipv4Addr,
    pub mode: Mode,
    /// The template (None: none known for it, so DoH cannot be used).
    pub template: Option<String>,
}

/// What DoH made of a lookup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// No server asks over DoH: the plain lookup.
    Plain,
    /// A DoH server's answer: the addresses (none: no such name or no
    /// such record) and how long it may be kept.
    Answered { addresses: Vec<Ipv4Addr>, ttl: u32 },
    /// DoH failed where plain text is allowed: the plain lookup.
    Fallback,
    /// DoH failed where it is required: no answer, nothing sent in plain
    /// text.
    Failed,
}

/// Ask `servers` for `name`'s IPv4 addresses over DoH where they say so;
/// `notes` gets what happened, for the trace.
pub fn ask(name: &str, servers: &[Server], transport: Option<&dyn Transport>, timeout: Duration, notes: &mut Vec<String>) -> Decision {
    if servers.iter().all(|s| s.mode == Mode::Off) {
        return Decision::Plain;
    }
    let mut plain = false;
    for server in servers {
        let fallback = match server.mode {
            Mode::Off => {
                plain = true;
                continue;
            }
            Mode::On => false,
            Mode::OnWithFallback => true,
        };
        let failed = |why: String, notes: &mut Vec<String>| {
            notes.push(format!("DoH to {}: {why}{}", server.address, if fallback { "; falling back to plain DNS" } else { "; no fallback" }));
        };
        let Some(template) = server.template.as_deref().and_then(Template::parse) else {
            failed(format!("no usable template ({:?})", server.template.as_deref().unwrap_or("")), notes);
            plain |= fallback;
            continue;
        };
        let Some(question) = message::query(name, message::TYPE_A) else {
            return Decision::Answered { addresses: Vec::new(), ttl: 0 };
        };
        let Some(transport) = transport else {
            failed("no HTTPS client".into(), notes);
            plain |= fallback;
            continue;
        };
        let body = match transport.exchange(IpAddr::V4(server.address), &template, &template.request(&question), timeout) {
            Ok(body) => body,
            Err(why) => {
                failed(why, notes);
                plain |= fallback;
                continue;
            }
        };
        match message::parse(&body, name, message::TYPE_A) {
            Ok(answer) => {
                notes.push(format!("DoH to {} ({}): {} address(es), ttl {}", server.address, template.host, answer.v4.len(), answer.ttl));
                return Decision::Answered { addresses: answer.v4, ttl: answer.ttl };
            }
            // The server's word: the name is not there (no other server
            // is asked, as for a plain answer).
            Err(message::Failure::NoSuchName { ttl }) => {
                notes.push(format!("DoH to {} ({}): no such name", server.address, template.host));
                return Decision::Answered { addresses: Vec::new(), ttl: ttl.unwrap_or(0) };
            }
            Err(failure) => {
                failed(format!("{failure:?}"), notes);
                plain |= fallback;
            }
        }
    }
    if plain { Decision::Fallback } else { Decision::Failed }
}
