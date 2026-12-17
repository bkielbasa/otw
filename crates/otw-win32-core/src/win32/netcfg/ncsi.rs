//! Is there internet? The question Windows' Network Connectivity Status
//! Indicator (NCSI) answers for the taskbar and for programs, asked the
//! way it asks it.
//!
//! After every change of network, and now and then after that, two probes
//! go out:
//! - **DNS:** `dns.msftncsi.com` should be `131.107.255.255`.
//! - **Web:** `http://www.msftconnecttest.com/connecttest.txt` should
//!   answer `200` with exactly "Microsoft Connect Test" (through the
//!   user's proxy, if one is set).
//!
//! What comes back says where the computer is:
//! - the right text: **internet**;
//! - a redirect (`302 Location: …`), `511 Network Authentication
//!   Required`, or a page of something else: a **sign-in page** (a captive
//!   portal: a hotel's, a train's) holds the way out, at the redirect's
//!   address;
//! - nothing, or names that do not resolve: **no internet** (on a network,
//!   but nothing beyond its router answers), told apart by why: the name
//!   servers are silent, nothing past the router answers, or the proxy
//!   does not.
//!
//! The probes are Windows' own and kept where Windows keeps them, so an
//! administrator can point them elsewhere (a company's own server) or turn
//! them off: `HKLM\SYSTEM\CurrentControlSet\Services\NlaSvc\Parameters\
//! Internet` (`EnableActiveProbing`, `ActiveWebProbeHost`,
//! `ActiveWebProbePath`, `ActiveWebProbeContent`, `ActiveDnsProbeHost`,
//! `ActiveDnsProbeContent`). OTW also takes `host:port` in
//! `ActiveWebProbeHost`.
//!
//! Deciding is pure ([`check`] over an [`Io`], [`judge`]); a [`Monitor`]
//! runs the checks off the caller's thread and says when to check again.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::win32::registry;

pub const KEY: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\NlaSvc\Parameters\Internet";

/// How often a check is made again, by what the last one found.
pub const AGAIN_ONLINE: Duration = Duration::from_secs(600);
pub const AGAIN_OFFLINE: Duration = Duration::from_secs(15);
/// Behind a sign-in page: soon, so that signing in shows at once.
pub const AGAIN_SIGN_IN: Duration = Duration::from_secs(4);
/// How long one probe may take.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(6);

/// Where the computer is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Connectivity {
    /// Not checked (no one checks, or not yet).
    #[default]
    Unknown,
    /// A check is on its way.
    Checking,
    /// Not on any network.
    NoNetwork,
    /// On a network, but not on the internet.
    Local(Limit),
    /// A sign-in page holds the way out; `url` is where it is.
    SignIn { url: String },
    Internet,
}

/// Why a network does not reach the internet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Limit {
    /// The name servers do not answer.
    NoNames,
    /// Names are answered, nothing past the router is.
    NoWayOut,
    /// The proxy server (`host:port`) does not answer.
    Proxy(String),
    /// The proxy server asks for a user name and password.
    ProxySignIn(String),
}

impl Connectivity {
    /// Whether the internet is reached.
    pub fn online(&self) -> bool {
        *self == Self::Internet
    }

    /// Why there is no internet, in plain words with what to do; None
    /// when there is (or nobody knows yet).
    pub fn advice(&self) -> Option<String> {
        Some(match self {
            Self::Unknown | Self::Checking | Self::Internet => return None,
            Self::NoNetwork => "You're not connected to any network.".into(),
            Self::SignIn { .. } => "This network needs you to sign in before it lets you on the internet.".into(),
            Self::Local(Limit::NoNames) => "Connected to the network, but its name servers (DNS) don't answer, so no website can be found. Restart the router, or set other name servers in Network settings.".into(),
            Self::Local(Limit::NoWayOut) => "Connected to the network, but not to the internet: nothing past the router answers. Check the router's connection, or call your internet provider.".into(),
            Self::Local(Limit::Proxy(server)) => format!("The proxy server {server} doesn't answer. Check the proxy in Network settings, or turn it off."),
            Self::Local(Limit::ProxySignIn(server)) => format!("The proxy server {server} asks for a user name and password."),
        })
    }
}

/// The probes, as the registry sets them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub enabled: bool,
    /// The web probe's host (`host` or `host:port`), path and text.
    pub web_host: String,
    pub web_path: String,
    pub web_content: String,
    pub dns_host: String,
    pub dns_content: Ipv4Addr,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            web_host: "www.msftconnecttest.com".into(),
            web_path: "connecttest.txt".into(),
            web_content: "Microsoft Connect Test".into(),
            dns_host: "dns.msftncsi.com".into(),
            dns_content: Ipv4Addr::new(131, 107, 255, 255),
        }
    }
}

impl Config {
    /// What the registry sets, Windows' defaults where it is silent.
    pub fn load() -> Self {
        let text = |value: &str| {
            registry::query(KEY, value)
                .filter(|(kind, _)| matches!(kind, 1 | 2))
                .map(|(_, data)| String::from_utf8_lossy(&data).trim_end_matches('\0').trim().to_owned())
                .filter(|t| !t.is_empty())
        };
        let defaults = Self::default();
        let enabled = registry::query(KEY, "EnableActiveProbing")
            .and_then(|(_, data)| Some(u32::from_le_bytes(data.get(..4)?.try_into().ok()?)))
            .is_none_or(|v| v != 0);
        Self {
            enabled,
            web_host: text("ActiveWebProbeHost").unwrap_or(defaults.web_host),
            web_path: text("ActiveWebProbePath").map(|p| p.trim_start_matches('/').to_owned()).unwrap_or(defaults.web_path),
            web_content: text("ActiveWebProbeContent").unwrap_or(defaults.web_content),
            dns_host: text("ActiveDnsProbeHost").unwrap_or(defaults.dns_host),
            dns_content: text("ActiveDnsProbeContent").and_then(|t| t.parse().ok()).unwrap_or(defaults.dns_content),
        }
    }

    /// The web probe's host name and port.
    pub fn web_target(&self) -> (String, u16) {
        match self.web_host.rsplit_once(':') {
            Some((host, port)) if !host.is_empty() && port.parse::<u16>().is_ok() => (host.to_owned(), port.parse().unwrap()),
            _ => (self.web_host.clone(), 80),
        }
    }

    /// The web probe's address (`http://host/path`).
    pub fn web_url(&self) -> String {
        format!("http://{}/{}", self.web_host, self.web_path)
    }

    /// The web probe's request: to the host itself, or to a proxy (whose
    /// request line has the whole address).
    pub fn request(&self, proxied: bool) -> Vec<u8> {
        let target = if proxied { self.web_url() } else { format!("/{}", self.web_path) };
        format!(
            "GET {target} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Microsoft NCSI\r\nCache-Control: no-cache\r\nPragma: no-cache\r\nConnection: close\r\n\r\n",
            self.web_host
        )
        .into_bytes()
    }
}

/// An HTTP answer, as much as the probe reads of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub location: Option<String>,
    pub body: Vec<u8>,
}

/// An HTTP/1.x answer from its bytes (a body sent in chunks put back
/// together); None if it is not one.
pub fn parse_response(bytes: &[u8]) -> Option<Response> {
    let end = bytes.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&bytes[..end]);
    let mut lines = head.split("\r\n");
    let status_line = lines.next()?;
    let mut parts = status_line.split_whitespace();
    if !parts.next()?.starts_with("HTTP/") {
        return None;
    }
    let status = parts.next()?.parse().ok()?;
    let mut location = None;
    let mut chunked = false;
    let mut length = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "location" => location = Some(value.to_owned()),
            "transfer-encoding" => chunked = value.to_ascii_lowercase().contains("chunked"),
            "content-length" => length = value.parse::<usize>().ok(),
            _ => {}
        }
    }
    let rest = &bytes[end + 4..];
    let body = if chunked {
        let mut body = Vec::new();
        let mut at = rest;
        while let Some(line_end) = at.windows(2).position(|w| w == b"\r\n") {
            let size = String::from_utf8_lossy(&at[..line_end]);
            let size = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
            at = &at[line_end + 2..];
            if size == 0 || at.len() < size {
                body.extend_from_slice(&at[..size.min(at.len())]);
                break;
            }
            body.extend_from_slice(&at[..size]);
            at = at.get(size + 2..).unwrap_or(&[]);
        }
        body
    } else {
        rest[..length.unwrap_or(rest.len()).min(rest.len())].to_vec()
    };
    Some(Response { status, location, body })
}

/// Whether `bytes` hold a whole answer: the head, and the body its
/// length or its last chunk says (an answer without either ends when the
/// server closes).
pub fn complete(bytes: &[u8]) -> bool {
    let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") else { return false };
    let head = String::from_utf8_lossy(&bytes[..end]).to_ascii_lowercase();
    let body = &bytes[end + 4..];
    let status: u16 = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    if (100..200).contains(&status) || status == 204 || status == 304 {
        return true;
    }
    for line in head.split("\r\n").skip(1) {
        let Some((name, value)) = line.split_once(':') else { continue };
        match name.trim() {
            "content-length" => return value.trim().parse::<usize>().is_ok_and(|n| body.len() >= n),
            "transfer-encoding" if value.contains("chunked") => return body.ends_with(b"0\r\n\r\n"),
            _ => {}
        }
    }
    false
}

/// What the web probe got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Web {
    Answered(Response),
    /// The host (or the proxy) has no address.
    NoName,
    /// No answer: refused, cut off, or nothing in time.
    NoAnswer,
}

/// Where the computer is, from what the probes got. `proxy`: the
/// `host:port` the web probe went through.
pub fn judge(config: &Config, dns: &[Ipv4Addr], web: &Web, proxy: Option<&str>) -> Connectivity {
    match web {
        Web::Answered(r) if r.status == 200 && trimmed(&r.body) == config.web_content.as_bytes() => Connectivity::Internet,
        Web::Answered(r) if (300..400).contains(&r.status) && r.location.as_deref().is_some_and(|l| !l.is_empty()) => {
            Connectivity::SignIn { url: absolute(r.location.as_deref().unwrap_or_default(), config) }
        }
        Web::Answered(r) if r.status == 407 => Connectivity::Local(Limit::ProxySignIn(proxy.unwrap_or_default().to_owned())),
        // Network Authentication Required, or a page in place of the
        // probe's: a sign-in page that answers every address itself.
        Web::Answered(r) if r.status == 511 || r.status == 200 => Connectivity::SignIn { url: config.web_url() },
        Web::Answered(_) | Web::NoAnswer | Web::NoName if proxy.is_some() => Connectivity::Local(Limit::Proxy(proxy.unwrap_or_default().to_owned())),
        // A proxy-less answer of an error: the way out is there but the
        // probe's server is not (or a filter): not the internet as
        // Windows counts it.
        Web::Answered(_) => Connectivity::Local(Limit::NoWayOut),
        // Silent, but the name servers say every name is somewhere else
        // than it is: a sign-in page that answers names for itself.
        Web::NoAnswer if !dns.is_empty() && !dns.contains(&config.dns_content) => Connectivity::SignIn { url: config.web_url() },
        Web::NoName if dns.is_empty() => Connectivity::Local(Limit::NoNames),
        Web::NoAnswer | Web::NoName => Connectivity::Local(Limit::NoWayOut),
    }
}

fn trimmed(body: &[u8]) -> &[u8] {
    let start = body.iter().position(|b| !b.is_ascii_whitespace()).unwrap_or(body.len());
    let end = body.iter().rposition(|b| !b.is_ascii_whitespace()).map_or(start, |e| e + 1);
    &body[start..end.max(start)]
}

/// A redirect's address made whole (it may be a path on the probe's host).
fn absolute(location: &str, config: &Config) -> String {
    if location.contains("://") {
        location.to_owned()
    } else if location.starts_with('/') {
        format!("http://{}{location}", config.web_host)
    } else {
        format!("http://{}/{location}", config.web_host)
    }
}

/// The network as the probes reach it.
pub trait Io {
    /// The addresses of a name, now (no cache).
    fn resolve(&self, host: &str) -> Vec<Ipv4Addr>;
    /// Send `request` to `address:port` and read the answer to its end;
    /// None if nothing came.
    fn exchange(&self, address: Ipv4Addr, port: u16, request: &[u8]) -> Option<Vec<u8>>;
}

/// Run the probes: the DNS one, then the web one (through `proxy`, a
/// `(host, port)`, when there is one).
pub fn check(config: &Config, proxy: Option<(String, u16)>, io: &dyn Io) -> Connectivity {
    if !config.enabled {
        // Probing turned off: the network is taken to be the internet.
        return Connectivity::Internet;
    }
    let dns = io.resolve(&config.dns_host);
    let (host, port) = proxy.clone().unwrap_or_else(|| config.web_target());
    let addresses = io.resolve(&host);
    let web = match addresses.first() {
        None => Web::NoName,
        Some(&address) => match io.exchange(address, port, &config.request(proxy.is_some())).as_deref().and_then(parse_response) {
            Some(response) => Web::Answered(response),
            None => Web::NoAnswer,
        },
    };
    let proxy = proxy.map(|(h, p)| format!("{h}:{p}"));
    judge(config, &dns, &web, proxy.as_deref())
}

/// The network itself: the hosts file and the name servers, and TCP.
pub struct Network;

impl Io for Network {
    fn resolve(&self, host: &str) -> Vec<Ipv4Addr> {
        super::resolver::resolve_fresh(host)
    }

    fn exchange(&self, address: Ipv4Addr, port: u16, request: &[u8]) -> Option<Vec<u8>> {
        use std::io::{Read, Write};
        let to = std::net::SocketAddr::from((address, port));
        let mut stream = std::net::TcpStream::connect_timeout(&to, PROBE_TIMEOUT).ok()?;
        let _ = stream.set_read_timeout(Some(PROBE_TIMEOUT));
        stream.write_all(request).ok()?;
        let mut answer = Vec::new();
        let mut buffer = [0u8; 4096];
        let started = Instant::now();
        loop {
            match stream.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => answer.extend_from_slice(&buffer[..n]),
                Err(_) => break,
            }
            // Whole: not waiting for the server to close (a portal may
            // keep the connection open, and seen in a VM, the close can
            // come late), which held each check for the whole timeout.
            if answer.len() > 64 * 1024 || started.elapsed() > PROBE_TIMEOUT || complete(&answer) {
                break;
            }
        }
        (!answer.is_empty()).then_some(answer)
    }
}

/// The proxy the probe goes through for the user whose key is `hkcu`:
/// theirs if they set one, else WinHTTP's default.
pub fn proxy_of(hkcu: &str, config: &Config) -> Option<(String, u16)> {
    let (host, _) = config.web_target();
    let user = super::proxy::ProxySettings::load_user(hkcu);
    if user.enabled {
        if let Some(server) = &user.server {
            return super::proxy::proxy_for(server, user.bypass.as_deref().unwrap_or(""), false, &host);
        }
    }
    let machine = super::proxy::WinHttpDefault::load();
    super::proxy::proxy_for(machine.proxy.as_deref()?, machine.bypass.as_deref().unwrap_or(""), false, &host)
}

// ── Checking off the caller's thread ─────────────────────────────────────

/// What runs one check (the probes over the network, or a test's answer).
pub type Probe = Arc<dyn Fn(&Config, Option<(String, u16)>) -> Connectivity + Send + Sync>;
/// What starts a job on another thread; false if it could not.
pub type Spawn = Box<dyn Fn(Box<dyn FnOnce() + Send>) -> bool>;

/// Keeps the answer for a network: checks when it changes, again after a
/// while (soon behind a sign-in page), never two checks at once.
pub struct Monitor {
    probe: Probe,
    spawn: Spawn,
    /// The network checked: the cards' addresses and the Wi-Fi's name.
    network: Option<String>,
    state: Connectivity,
    /// The check on its way: where its answer goes.
    running: Option<Arc<Mutex<Option<Connectivity>>>>,
    /// When to check again.
    next: Option<Instant>,
    /// Asked to check again now.
    asked: bool,
}

impl Monitor {
    pub fn new(probe: Probe, spawn: Spawn) -> Self {
        Self { probe, spawn, network: None, state: Connectivity::Unknown, running: None, next: None, asked: false }
    }

    /// Checks over the network, each on a thread of its own.
    pub fn over_network() -> Self {
        let probe: Probe = Arc::new(|config, proxy| check(config, proxy, &Network));
        Self::new(probe, Box::new(crate::platform::parallel::detach))
    }

    pub fn state(&self) -> &Connectivity {
        &self.state
    }

    /// Check again now (after signing in, or asked to).
    pub fn again(&mut self) {
        self.asked = true;
    }

    /// The network now (None: none at all) and the proxy the probe is to
    /// go through: start a check when it changed or it is time; take a
    /// check's answer. Returns whether the answer changed.
    pub fn tick(&mut self, network: Option<String>, proxy: impl FnOnce(&Config) -> Option<(String, u16)>, now: Instant) -> bool {
        let before = self.state.clone();
        if network.is_none() {
            self.network = None;
            self.running = None;
            self.next = None;
            self.state = Connectivity::NoNetwork;
            return self.publish(before);
        }
        if let Some(slot) = &self.running {
            let answer = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
            if let Some(answer) = answer {
                self.running = None;
                self.next = Some(
                    now + match answer {
                        Connectivity::Internet => AGAIN_ONLINE,
                        Connectivity::SignIn { .. } => AGAIN_SIGN_IN,
                        _ => AGAIN_OFFLINE,
                    },
                );
                self.state = answer;
            }
        }
        let changed = network != self.network;
        if changed {
            // A new network: what the last one answered says nothing.
            self.network = network;
            self.running = None;
            self.state = Connectivity::Checking;
            super::resolver::flush();
        }
        let due = changed || self.asked || self.next.is_some_and(|at| now >= at);
        if due && self.running.is_none() {
            let config = Config::load();
            let proxy = proxy(&config);
            let slot = Arc::new(Mutex::new(None));
            let (probe, into) = (self.probe.clone(), slot.clone());
            self.running = Some(slot);
            self.next = None;
            self.asked = false;
            let job: Box<dyn FnOnce() + Send> = Box::new(move || {
                let answer = probe(&config, proxy);
                *into.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(answer);
            });
            if !(self.spawn)(job) {
                // No thread to run it on: say nothing rather than guess.
                self.running = None;
                self.state = Connectivity::Unknown;
            } else if let Some(answer) = self.running.as_ref().and_then(|slot| slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()) {
                // Done at once (a test's probe).
                self.running = None;
                self.next = Some(now + if answer.online() { AGAIN_ONLINE } else if matches!(answer, Connectivity::SignIn { .. }) { AGAIN_SIGN_IN } else { AGAIN_OFFLINE });
                self.state = answer;
            }
        }
        self.publish(before)
    }

    fn publish(&self, before: Connectivity) -> bool {
        if self.state != before {
            if !matches!(self.state, Connectivity::Checking | Connectivity::Unknown) {
                eprintln!("OTW: internet check: {:?}", self.state);
            }
            set_current(self.state.clone());
            true
        } else {
            false
        }
    }
}

// ── What programs are told ───────────────────────────────────────────────

static CURRENT: Mutex<Connectivity> = Mutex::new(Connectivity::Unknown);
#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_CURRENT: std::cell::RefCell<Connectivity> = const { std::cell::RefCell::new(Connectivity::Unknown) };
}

fn set_current(state: Connectivity) {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_CURRENT.with(|c| *c.borrow_mut() = state);
    }
    *CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = state;
}

/// The last answer (for the network-status calls programs make, #12).
pub fn current() -> Connectivity {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_CURRENT.with(|c| c.borrow().clone());
    }
    CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use std::collections::BTreeMap;

    /// A network of names and of web servers that answer with fixed bytes.
    #[derive(Default)]
    struct Fake {
        names: BTreeMap<String, Vec<Ipv4Addr>>,
        servers: BTreeMap<(Ipv4Addr, u16), Vec<u8>>,
        asked: std::cell::RefCell<Vec<String>>,
    }

    impl Fake {
        fn name(mut self, host: &str, address: [u8; 4]) -> Self {
            self.names.entry(host.into()).or_default().push(address.into());
            self
        }
        fn server(mut self, address: [u8; 4], port: u16, answer: &str) -> Self {
            self.servers.insert((address.into(), port), answer.as_bytes().to_vec());
            self
        }
    }

    impl Io for Fake {
        fn resolve(&self, host: &str) -> Vec<Ipv4Addr> {
            self.names.get(host).cloned().unwrap_or_default()
        }
        fn exchange(&self, address: Ipv4Addr, port: u16, request: &[u8]) -> Option<Vec<u8>> {
            self.asked.borrow_mut().push(String::from_utf8_lossy(request).lines().next().unwrap_or("").to_owned());
            self.servers.get(&(address, port)).cloned()
        }
    }

    const OK: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 22\r\n\r\nMicrosoft Connect Test";

    fn internet() -> Fake {
        Fake::default().name("dns.msftncsi.com", [131, 107, 255, 255]).name("www.msftconnecttest.com", [13, 107, 4, 52]).server([13, 107, 4, 52], 80, OK)
    }

    #[test]
    fn the_right_text_is_the_internet() {
        let fake = internet();
        assert_eq!(check(&Config::default(), None, &fake), Connectivity::Internet);
        assert_eq!(fake.asked.borrow()[0], "GET /connecttest.txt HTTP/1.1");
        // Sent in chunks, the same.
        let chunked = internet().server([13, 107, 4, 52], 80, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n9\r\nMicrosoft\r\nd\r\n Connect Test\r\n0\r\n\r\n");
        assert_eq!(check(&Config::default(), None, &chunked), Connectivity::Internet);
    }

    #[test]
    fn an_answer_is_whole_by_its_length_or_last_chunk_without_waiting_for_the_close() {
        // Seen in a VM: a portal's 302 was read whole at once, then the
        // probe waited its whole timeout for the server's close.
        assert!(complete(b"HTTP/1.0 302 Found\r\nLocation: http://p/\r\nContent-Length: 0\r\n\r\n"));
        assert!(complete(b"HTTP/1.1 200 OK\r\nContent-Length: 22\r\n\r\nMicrosoft Connect Test"));
        assert!(!complete(b"HTTP/1.1 200 OK\r\nContent-Length: 22\r\n\r\nMicrosoft"));
        assert!(!complete(b"HTTP/1.1 200 OK\r\nContent-Len"));
        assert!(complete(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nabcd\r\n0\r\n\r\n"));
        assert!(!complete(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nabcd\r\n"));
        assert!(complete(b"HTTP/1.1 204 No Content\r\n\r\n"));
        // Neither: to the close.
        assert!(!complete(b"HTTP/1.0 200 OK\r\n\r\nsome page"));
    }

    #[test]
    fn a_redirect_or_another_page_is_a_sign_in_page() {
        let portal = internet().server([13, 107, 4, 52], 80, "HTTP/1.1 302 Found\r\nLocation: http://portal.train/login?next=x\r\nContent-Length: 0\r\n\r\n");
        assert_eq!(check(&Config::default(), None, &portal), Connectivity::SignIn { url: "http://portal.train/login?next=x".into() });
        // A path on the probe's host.
        let relative = internet().server([13, 107, 4, 52], 80, "HTTP/1.1 307 Temporary Redirect\r\nLocation: /welcome\r\n\r\n");
        assert_eq!(check(&Config::default(), None, &relative), Connectivity::SignIn { url: "http://www.msftconnecttest.com/welcome".into() });
        // A page of its own in place of the probe's, or 511.
        let page = internet().server([13, 107, 4, 52], 80, "HTTP/1.1 200 OK\r\n\r\n<html>Welcome to TrainWiFi</html>");
        assert_eq!(check(&Config::default(), None, &page), Connectivity::SignIn { url: "http://www.msftconnecttest.com/connecttest.txt".into() });
        let required = internet().server([13, 107, 4, 52], 80, "HTTP/1.1 511 Network Authentication Required\r\n\r\n");
        assert!(matches!(check(&Config::default(), None, &required), Connectivity::SignIn { .. }));
        // Every name answered with the portal's address, which is silent
        // on the probe's port.
        let hijack = Fake::default().name("dns.msftncsi.com", [10, 0, 0, 1]).name("www.msftconnecttest.com", [10, 0, 0, 1]);
        assert!(matches!(check(&Config::default(), None, &hijack), Connectivity::SignIn { .. }));
    }

    #[test]
    fn silence_is_no_internet_told_apart_by_why() {
        // No name servers at all.
        assert_eq!(check(&Config::default(), None, &Fake::default()), Connectivity::Local(Limit::NoNames));
        // Names, but nothing answers past the router.
        let cut = Fake::default().name("dns.msftncsi.com", [131, 107, 255, 255]).name("www.msftconnecttest.com", [13, 107, 4, 52]);
        assert_eq!(check(&Config::default(), None, &cut), Connectivity::Local(Limit::NoWayOut));
        // An error page from the probe's server is not the internet either.
        let error = internet().server([13, 107, 4, 52], 80, "HTTP/1.1 503 Service Unavailable\r\n\r\n");
        assert_eq!(check(&Config::default(), None, &error), Connectivity::Local(Limit::NoWayOut));
        for state in [Connectivity::Local(Limit::NoNames), Connectivity::Local(Limit::NoWayOut), Connectivity::NoNetwork] {
            assert!(state.advice().is_some_and(|a| a.ends_with('.')), "{state:?}");
        }
        assert_eq!(Connectivity::Internet.advice(), None);
    }

    #[test]
    fn through_a_proxy_the_request_names_the_whole_address() {
        let proxied = internet().name("proxy.lan", [192, 168, 1, 9]).server([192, 168, 1, 9], 3128, OK);
        let proxy = Some(("proxy.lan".to_owned(), 3128));
        assert_eq!(check(&Config::default(), proxy.clone(), &proxied), Connectivity::Internet);
        assert_eq!(proxied.asked.borrow()[0], "GET http://www.msftconnecttest.com/connecttest.txt HTTP/1.1");
        // A silent proxy, or one that wants a password.
        assert_eq!(check(&Config::default(), proxy.clone(), &internet()), Connectivity::Local(Limit::Proxy("proxy.lan:3128".into())));
        let wants = internet().name("proxy.lan", [192, 168, 1, 9]).server([192, 168, 1, 9], 3128, "HTTP/1.1 407 Proxy Authentication Required\r\n\r\n");
        assert_eq!(check(&Config::default(), proxy, &wants), Connectivity::Local(Limit::ProxySignIn("proxy.lan:3128".into())));
    }

    #[test]
    fn the_registry_points_the_probes_elsewhere_or_turns_them_off() {
        let _drive = super::super::tests::Drive::new("ncsi");
        assert_eq!(Config::load(), Config::default());
        registry::set(KEY, "ActiveWebProbeHost", 1, b"portal.test:8080\0");
        registry::set(KEY, "ActiveWebProbePath", 1, b"/ncsi.txt\0");
        registry::set(KEY, "ActiveWebProbeContent", 1, b"Hello\0");
        let config = Config::load();
        assert_eq!(config.web_target(), ("portal.test".to_owned(), 8080));
        assert_eq!(config.web_url(), "http://portal.test:8080/ncsi.txt");
        assert!(String::from_utf8(config.request(false)).unwrap().starts_with("GET /ncsi.txt HTTP/1.1\r\nHost: portal.test:8080\r\n"));
        let fake = Fake::default().name("portal.test", [10, 0, 2, 100]).server([10, 0, 2, 100], 8080, "HTTP/1.1 200 OK\r\n\r\nHello\n");
        assert_eq!(check(&config, None, &fake), Connectivity::Internet);
        registry::set(KEY, "EnableActiveProbing", 4, &0u32.to_le_bytes());
        assert_eq!(check(&Config::load(), None, &Fake::default()), Connectivity::Internet, "probing off: taken as the internet");
    }

    fn monitor(answers: Vec<Connectivity>) -> (Monitor, Arc<Mutex<usize>>) {
        let count = Arc::new(Mutex::new(0usize));
        let seen = count.clone();
        let answers = Arc::new(answers);
        let probe: Probe = Arc::new(move |_, _| {
            let mut n = seen.lock().unwrap();
            *n += 1;
            answers[(*n - 1).min(answers.len() - 1)].clone()
        });
        // Runs the job at once, as a thread that finished in no time.
        (Monitor::new(probe, Box::new(|job| {
            job();
            true
        })), count)
    }

    #[test]
    fn the_monitor_checks_each_new_network_and_again_after_a_while() {
        let start = Instant::now();
        let portal = Connectivity::SignIn { url: "http://portal/".into() };
        let (mut m, count) = monitor(vec![portal.clone(), Connectivity::Internet]);
        assert!(m.tick(Some("cable 10.0.2.15".into()), |_| None, start));
        assert_eq!((m.state(), current()), (&portal, portal.clone()), "programs hear it too");
        // Behind a sign-in page it looks again soon, and sees the sign-in.
        assert!(!m.tick(Some("cable 10.0.2.15".into()), |_| None, start + AGAIN_SIGN_IN / 2));
        assert!(m.tick(Some("cable 10.0.2.15".into()), |_| None, start + AGAIN_SIGN_IN));
        assert_eq!(m.state(), &Connectivity::Internet);
        assert_eq!(*count.lock().unwrap(), 2);
        // Online: not again for a long while.
        assert!(!m.tick(Some("cable 10.0.2.15".into()), |_| None, start + AGAIN_SIGN_IN + AGAIN_OFFLINE));
        assert_eq!(*count.lock().unwrap(), 2);
        // The cable out: no network, at once.
        assert!(m.tick(None, |_| None, start));
        assert_eq!(m.state(), &Connectivity::NoNetwork);
        // Another network: checked anew.
        m.tick(Some("wifi HomeNet".into()), |_| None, start);
        assert_eq!(*count.lock().unwrap(), 3);
        // Asked to look again.
        m.again();
        m.tick(Some("wifi HomeNet".into()), |_| None, start);
        assert_eq!(*count.lock().unwrap(), 4);
    }

    #[test]
    fn a_check_on_its_way_says_checking_and_no_second_one_starts() {
        let jobs: Arc<Mutex<Vec<Box<dyn FnOnce() + Send>>>> = Arc::new(Mutex::new(Vec::new()));
        let held = jobs.clone();
        let probe: Probe = Arc::new(|_, _| Connectivity::Local(Limit::NoWayOut));
        let mut m = Monitor::new(probe, Box::new(move |job| {
            held.lock().unwrap().push(job);
            true
        }));
        let now = Instant::now();
        m.tick(Some("a".into()), |_| None, now);
        assert_eq!(m.state(), &Connectivity::Checking);
        m.again();
        m.tick(Some("a".into()), |_| None, now);
        assert_eq!(jobs.lock().unwrap().len(), 1, "one at a time");
        let job = jobs.lock().unwrap().pop().unwrap();
        job();
        assert!(m.tick(Some("a".into()), |_| None, now));
        assert_eq!(m.state(), &Connectivity::Local(Limit::NoWayOut));
        // No thread to run on: unknown, not a guess.
        let mut none = Monitor::new(Arc::new(|_, _| Connectivity::Internet), Box::new(|_| false));
        none.tick(Some("a".into()), |_| None, now);
        assert_eq!(none.state(), &Connectivity::Unknown);
    }
}
