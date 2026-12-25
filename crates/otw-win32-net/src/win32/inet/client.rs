//! Connections and exchanges: a request sent over a new connection
//! (directly, or through the proxy), the response's head read, redirects
//! followed, and the body read as the program asks for it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream};
use std::time::Duration;

use super::http::{self, Framing, Headers, ResponseHead};
use super::tls::{Lenience, TlsStream};
use super::url::HttpUrl;
use super::{errors, Wire};

/// How long a connection is waited for, and data on it, unless the
/// program says otherwise (INTERNET_OPTION_CONNECT_TIMEOUT,
/// INTERNET_OPTION_RECEIVE_TIMEOUT).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
pub const RECEIVE_TIMEOUT: Duration = Duration::from_secs(30);
/// How many redirects are followed.
pub const REDIRECTS: usize = 10;
/// The most a response's head may have.
const HEAD_LIMIT: usize = 256 * 1024;

/// A TCP connection.
pub struct Tcp(pub TcpStream);

fn io_code(error: &std::io::Error) -> u32 {
    match error.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => errors::TIMEOUT,
        std::io::ErrorKind::ConnectionReset => errors::CONNECTION_RESET,
        _ => errors::CONNECTION_ABORTED,
    }
}

impl Wire for Tcp {
    fn send(&mut self, data: &[u8]) -> Result<(), u32> {
        self.0.write_all(data).map_err(|e| io_code(&e))
    }

    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, u32> {
        loop {
            match self.0.read(buffer) {
                Ok(count) => return Ok(count),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(io_code(&e)),
            }
        }
    }

    fn set_timeout(&mut self, timeout: Option<Duration>) {
        let _ = self.0.set_read_timeout(timeout);
    }
}

/// Which proxy a session uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Proxy {
    Direct,
    /// A proxy list and a bypass list, as WinINet takes them.
    Named { list: String, bypass: String },
    /// A proxy auto-config script's choice for each URL (#42), and what
    /// to do when the script cannot be fetched or run.
    AutoConfig { script: String, fallback: Box<Proxy> },
    /// "Automatically detect settings" (#528): the script WPAD finds
    /// (DHCP's option 252, then DNS), else `fallback`.
    AutoDetect { fallback: Box<Proxy> },
}

impl Proxy {
    /// The user's settings (INTERNET_OPEN_TYPE_PRECONFIG): when
    /// `autoproxy` allows it (not
    /// INTERNET_OPEN_TYPE_PRECONFIG_WITH_NO_AUTOPROXY), the script WPAD
    /// finds if they turned on "Automatically detect settings", then
    /// their proxy auto-config script if they set one, then the proxy
    /// server they named, or none, each when the one before fails, as
    /// WinINet falls back.
    pub fn preconfigured(autoproxy: bool) -> Proxy {
        let settings = crate::win32::netcfg::proxy::ProxySettings::load();
        let named = match settings.server {
            Some(list) if settings.enabled => Proxy::Named { list, bypass: settings.bypass.unwrap_or_default() },
            _ => Proxy::Direct,
        };
        let scripted = match settings.autoconfig {
            Some(script) if autoproxy => Proxy::AutoConfig { script, fallback: Box::new(named) },
            _ => named,
        };
        if settings.auto_detect && autoproxy {
            Proxy::AutoDetect { fallback: Box::new(scripted) }
        } else {
            scripted
        }
    }

    /// The proxy a request for `url` goes through.
    pub fn for_url(&self, url: &HttpUrl) -> Option<(String, u16)> {
        match self {
            Proxy::Direct => None,
            Proxy::Named { list, bypass } => crate::win32::netcfg::proxy::proxy_for(list, bypass, url.secure, &url.host),
            // The script's first HTTP proxy (it is fetched directly).
            Proxy::AutoConfig { script, fallback } => match super::autoproxy::proxy_list_for(script, &url.text(), "", CONNECT_TIMEOUT) {
                Ok(list) => list.and_then(|list| list.split(';').find_map(crate::win32::pac::host_port)),
                Err(_) => fallback.for_url(url),
            },
            Proxy::AutoDetect { fallback } => match super::autoproxy::detect() {
                Some(script) => Proxy::AutoConfig { script, fallback: fallback.clone() }.for_url(url),
                None => fallback.for_url(url),
            },
        }
    }
}

/// What a session and its request say about connecting.
#[derive(Clone, Debug)]
pub struct Settings {
    pub proxy: Proxy,
    pub connect_timeout: Duration,
    pub receive_timeout: Duration,
    pub lenience: Lenience,
    /// The program, for the firewall's rules.
    pub program: String,
    pub follow_redirects: bool,
    /// Proxy-Authorization's value for the proxy (its CONNECT and the
    /// requests it is sent), when the program gave credentials for it
    /// (WinHTTP, #641).
    pub proxy_authorization: Option<String>,
    /// How a tunnel is asked for.
    pub connect: ConnectStyle,
}

/// A tunnel's CONNECT as WinHTTP or WinINet sends it (measured,
/// `scripts/windows-oracle/auth651.c` and `auth1005.cpp`, #1023).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ConnectStyle {
    /// HTTP/1.1 with Host (and Proxy-Authorization).
    #[default]
    WinHttp,
    /// HTTP/1.0 with the session's User-Agent, Host, `Content-Length: 0`,
    /// `Proxy-Connection: Keep-Alive` and, for a request that is not to
    /// come from a cache, `Pragma: no-cache`. The proxy's connection is
    /// used again only when its 407 says `Keep-Alive` (in Connection or
    /// Proxy-Connection): HTTP/1.0's rule, whatever version the proxy
    /// answers in (measured: an HTTP/1.1 407 without it, each step of
    /// NTLM on a connection of its own; with it, all on one).
    WinInet { user_agent: Option<String>, no_cache: bool },
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            proxy: Proxy::Direct,
            connect_timeout: CONNECT_TIMEOUT,
            receive_timeout: RECEIVE_TIMEOUT,
            lenience: Lenience::default(),
            program: String::new(),
            follow_redirects: true,
            proxy_authorization: None,
            connect: ConnectStyle::WinHttp,
        }
    }
}

/// The address of `host`.
fn address(host: &str, port: u16) -> Result<SocketAddrV4, u32> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        return Ok(SocketAddrV4::new(ip, port));
    }
    if host.eq_ignore_ascii_case("localhost") {
        return Ok(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
    }
    let found = crate::win32::netcfg::resolver::resolve(host);
    found.first().map(|&ip| SocketAddrV4::new(ip, port)).ok_or(errors::NAME_NOT_RESOLVED)
}

/// A TCP connection to `host:port`.
fn tcp(host: &str, port: u16, settings: &Settings) -> Result<Tcp, u32> {
    let address = address(host, port)?;
    let any = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0);
    if !crate::win32::firewall::check_outbound(&settings.program, crate::win32::firewall::Transport::Tcp, any, address) {
        return Err(errors::CANNOT_CONNECT);
    }
    if std::env::var_os("OTW_TRACE_NET").is_some() {
        eprintln!("[wininet] connect to {host} ({address})");
    }
    let stream = TcpStream::connect_timeout(&SocketAddr::V4(address), settings.connect_timeout).map_err(|e| match e.kind() {
        std::io::ErrorKind::TimedOut => errors::TIMEOUT,
        _ => errors::CANNOT_CONNECT,
    })?;
    let _ = stream.set_nodelay(true);
    // (What comes for it wakes the threads that wait for sockets: a
    // WebSocket's receive off the CPU, #2249.)
    std::net_watch::watch(&stream, crate::win32::kobj::socket_activity);
    let mut wire = Tcp(stream);
    wire.set_timeout(Some(settings.receive_timeout));
    Ok(wire)
}

/// A connection for a request to `url`, and whether the request goes to
/// an http proxy (and so names the whole URL).
pub fn open(url: &HttpUrl, settings: &Settings) -> Result<(Box<dyn Wire>, bool), u32> {
    match connect(url, settings, false, None)? {
        Opened::Wire(wire, via_proxy) => Ok((wire, via_proxy)),
        Opened::Refused(..) => Err(errors::CANNOT_CONNECT),
    }
}

/// A connection made, or the proxy's answer refusing its tunnel (a 407
/// asking for credentials, which WinHTTP gives the program as the
/// request's response) with the connection and what came after its head.
enum Opened {
    Wire(Box<dyn Wire>, bool),
    Refused(ResponseHead, Box<dyn Wire>, Vec<u8>),
}

/// A connection kept open after a response, for the next request of an
/// authentication handshake (NTLM's messages go over one connection,
/// #651): to the server (or to an http proxy forwarding requests), or to
/// a proxy that refused a tunnel, the CONNECT to be sent again on it.
pub struct Kept {
    wire: Box<dyn Wire>,
    via_proxy: bool,
    tunnel_pending: bool,
    /// The server the request was for: host, port, secure.
    target: (String, u16, bool),
}

/// How a response's connection could serve the next request.
#[derive(Clone, Debug)]
struct Reuse {
    via_proxy: bool,
    tunnel_pending: bool,
    target: (String, u16, bool),
}

fn target_of(url: &HttpUrl) -> (String, u16, bool) {
    (url.host.to_ascii_lowercase(), url.port, url.secure)
}

/// Whether a response leaves its connection open (HTTP/1.1 unless it
/// says `close`; HTTP/1.0 when it says `keep-alive`).
pub fn keeps_alive(head: &ResponseHead) -> bool {
    let says = |word: &str| {
        ["Connection", "Proxy-Connection"].iter().any(|name| {
            (0..head.headers.count(name)).filter_map(|i| head.headers.nth(name, i)).any(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(word)))
        })
    };
    if head.version.eq_ignore_ascii_case("HTTP/1.0") { says("keep-alive") } else { !says("close") }
}

/// Whether a proxy's answer to a CONNECT leaves its connection open: as
/// any answer for WinHTTP's HTTP/1.1 CONNECT; for WinINet's HTTP/1.0
/// one only when it says `keep-alive` (#1023).
fn tunnel_kept(head: &ResponseHead, style: &ConnectStyle) -> bool {
    match style {
        ConnectStyle::WinHttp => keeps_alive(head),
        ConnectStyle::WinInet { .. } => keeps_alive(&ResponseHead { version: "HTTP/1.0".into(), ..head.clone() }),
    }
}

/// A CONNECT's bytes for `authority`, in `style`.
fn connect_bytes(authority: &str, style: &ConnectStyle, authorization: Option<&str>) -> Vec<u8> {
    let mut headers = Headers::default();
    let version = match style {
        ConnectStyle::WinHttp => {
            headers.set("Host", authority);
            "HTTP/1.1"
        }
        ConnectStyle::WinInet { user_agent, no_cache } => {
            if let Some(agent) = user_agent {
                headers.set("User-Agent", agent);
            }
            headers.set("Host", authority);
            headers.set("Content-Length", "0");
            headers.set("Proxy-Connection", "Keep-Alive");
            if *no_cache {
                headers.set("Pragma", "no-cache");
            }
            "HTTP/1.0"
        }
    };
    if let Some(authorization) = authorization {
        headers.set("Proxy-Authorization", authorization);
    }
    http::request_bytes("CONNECT", authority, version, &headers, &[])
}

/// A connection for a request to `url`. Through an http proxy an https
/// request goes in a CONNECT tunnel, and so does a plain one that
/// `tunnel`s: a WebSocket's upgrade (#652), which a proxy forwarding
/// requests would not pass on (as WinHTTP does for ws://). A connection
/// `kept` from the request before is used again.
fn connect(url: &HttpUrl, settings: &Settings, tunnel: bool, kept: Option<Kept>) -> Result<Opened, u32> {
    if let Some(kept) = kept.filter(|k| k.target == target_of(url)) {
        if kept.tunnel_pending {
            return open_tunnel(kept.wire, url, settings);
        }
        return Ok(Opened::Wire(kept.wire, kept.via_proxy));
    }
    let proxy = settings.proxy.for_url(url);
    let Some((proxy_host, proxy_port)) = proxy else {
        let wire = tcp(&url.host, url.port, settings)?;
        if url.secure {
            return Ok(Opened::Wire(Box::new(TlsStream::connect(wire, &url.host, settings.lenience)?), false));
        }
        return Ok(Opened::Wire(Box::new(wire), false));
    };
    let wire = tcp(&proxy_host, proxy_port, settings)?;
    if !url.secure && !tunnel {
        return Ok(Opened::Wire(Box::new(wire), true));
    }
    open_tunnel(Box::new(wire), url, settings)
}

/// https (or a WebSocket) through the proxy: a tunnel, asked for on the
/// connection to the proxy.
fn open_tunnel(mut wire: Box<dyn Wire>, url: &HttpUrl, settings: &Settings) -> Result<Opened, u32> {
    let authority = format!("{}:{}", url.host, url.port);
    wire.send(&connect_bytes(&authority, &settings.connect, settings.proxy_authorization.as_deref()))?;
    let (head, rest) = read_head(&mut wire)?;
    if head.status == 407 {
        return Ok(Opened::Refused(head, wire, rest));
    }
    if head.status / 100 != 2 {
        return Err(errors::CANNOT_CONNECT);
    }
    if !url.secure {
        // ws:// through the tunnel: the request as to the server itself.
        return Ok(Opened::Wire(wire, false));
    }
    Ok(Opened::Wire(Box::new(TlsStream::connect(wire, &url.host, settings.lenience)?), false))
}

/// Whether `request` asks to switch to another protocol (a WebSocket's
/// `Upgrade: websocket`), which needs a connection of its own to the
/// server: through a proxy, a tunnel.
fn upgrades(request: &Request) -> bool {
    request.headers.get("Upgrade").is_some_and(|value| !value.trim().is_empty())
}

/// Read a response's head; the bytes of the body read with it.
fn read_head(wire: &mut dyn Wire) -> Result<(ResponseHead, Vec<u8>), u32> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        if let Some(end) = http::head_end(&bytes) {
            let head = http::parse_head(&bytes[..end]).ok_or(errors::INVALID_SERVER_RESPONSE)?;
            let rest = bytes.split_off(end);
            // 1xx: an interim response; the real one follows.
            if head.status / 100 == 1 && head.status != 101 {
                bytes = rest;
                continue;
            }
            return Ok((head, rest));
        }
        if bytes.len() > HEAD_LIMIT {
            return Err(errors::INVALID_SERVER_RESPONSE);
        }
        let count = wire.receive(&mut buffer)?;
        if count == 0 {
            return Err(if bytes.is_empty() { errors::CONNECTION_RESET } else { errors::INVALID_SERVER_RESPONSE });
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
}

/// A request to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub verb: String,
    pub url: HttpUrl,
    pub version: String,
    /// The program's headers and WinINet's own (User-Agent, Accept,
    /// Referer); Host and Content-Length are added here.
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl Request {
    /// The request's bytes, for a connection straight to the server or
    /// (`via_proxy`) to an http proxy.
    pub fn bytes(&self, via_proxy: bool) -> Vec<u8> {
        let mut headers = Headers::default();
        headers.0.push(("Host".into(), self.url.host_header()));
        for (name, value) in &self.headers.0 {
            if !name.eq_ignore_ascii_case("Host") && !name.eq_ignore_ascii_case("Content-Length") {
                headers.0.push((name.clone(), value.clone()));
            }
        }
        let verb = self.verb.to_ascii_uppercase();
        if !self.body.is_empty() || verb == "POST" || verb == "PUT" {
            headers.0.push(("Content-Length".into(), self.body.len().to_string()));
        }
        if via_proxy && self.headers.get("Proxy-Connection").is_none() {
            headers.0.push(("Proxy-Connection".into(), "Keep-Alive".into()));
        }
        let target = if via_proxy { self.url.text() } else { self.url.object.clone() };
        http::request_bytes(&self.verb, &target, &self.version, &headers, &self.body)
    }
}

/// A response: its head, where it came from (after redirects), and its
/// body.
pub struct Response {
    pub head: ResponseHead,
    pub url: HttpUrl,
    pub body: Body,
    /// The server's certificate when the request went over TLS to it
    /// (not a proxy's 407 to a CONNECT): NTLM's channel bindings.
    pub server_certificate: Option<Vec<u8>>,
}

/// Whether a response is a redirect to follow.
pub fn redirect_target(head: &ResponseHead) -> Option<String> {
    matches!(head.status, 301 | 302 | 303 | 307 | 308).then(|| head.headers.get("Location").map(str::to_string)).flatten()
}

/// Send `request` and read the response's head, following redirects
/// when the settings say so.
pub fn exchange(request: Request, settings: &Settings) -> Result<Response, u32> {
    exchange_kept(request, settings, None)
}

/// `exchange`, over the connection `kept` from the request before when
/// it is to the same server.
pub fn exchange_kept(mut request: Request, settings: &Settings, mut kept: Option<Kept>) -> Result<Response, u32> {
    for _ in 0..=REDIRECTS {
        let (mut wire, via_proxy) = match connect(&request.url, settings, upgrades(&request), kept.take())? {
            Opened::Wire(wire, via_proxy) => (wire, via_proxy),
            Opened::Refused(head, wire, rest) => {
                // The proxy's 407, as the response (its body read as any).
                let framing = Framing::of("CONNECT", &head);
                let reuse = (tunnel_kept(&head, &settings.connect) && !matches!(framing, Framing::UntilClose)).then(|| Reuse { via_proxy: true, tunnel_pending: true, target: target_of(&request.url) });
                let mut body = Body { wire: Some(wire), framing, raw: rest, decoded: VecDeque::new(), ended: false, reuse };
                body.decode_raw()?;
                return Ok(Response { head, url: request.url, body, server_certificate: None });
            }
        };
        let mut sent = request.clone();
        if via_proxy {
            if let Some(authorization) = &settings.proxy_authorization {
                sent.headers.set("Proxy-Authorization", authorization);
            }
        }
        wire.send(&sent.bytes(via_proxy))?;
        let (head, rest) = read_head(&mut wire)?;
        let server_certificate = wire.server_certificate();
        if head.status == 101 {
            // Switching protocols (a WebSocket, #640): the connection is
            // the program's from here, as it is.
            let body = Body { wire: Some(wire), framing: Framing::UntilClose, raw: rest, decoded: VecDeque::new(), ended: false, reuse: None };
            return Ok(Response { head, url: request.url, body, server_certificate });
        }
        if settings.follow_redirects {
            if let Some(location) = redirect_target(&head) {
                if std::env::var_os("OTW_TRACE_NET").is_some() {
                    eprintln!("[wininet] {} {} -> {location}", head.status, request.url.text());
                }
                request.url = request.url.join(&location).map_err(|_| errors::REDIRECT_FAILED)?;
                // 303, and 301/302 after a POST, as browsers do: a GET.
                let verb = request.verb.to_ascii_uppercase();
                if head.status == 303 || (matches!(head.status, 301 | 302) && verb == "POST") {
                    request.verb = "GET".into();
                    request.body.clear();
                    request.headers.remove("Content-Type");
                }
                continue;
            }
        }
        let framing = Framing::of(&request.verb, &head);
        // Kept for a challenge's answer only: other connections close
        // at the body's end, as before.
        let challenged = matches!(head.status, 401 | 407);
        let reuse = (challenged && keeps_alive(&head) && !matches!(framing, Framing::UntilClose)).then(|| Reuse { via_proxy, tunnel_pending: false, target: target_of(&request.url) });
        let mut body = Body { wire: Some(wire), framing, raw: rest, decoded: VecDeque::new(), ended: false, reuse };
        body.decode_raw()?;
        return Ok(Response { head, url: request.url, body, server_certificate });
    }
    Err(errors::REDIRECT_FAILED)
}

/// A response's body, decoded from its framing as it is read.
pub struct Body {
    wire: Option<Box<dyn Wire>>,
    framing: Framing,
    /// Bytes received and not yet decoded.
    raw: Vec<u8>,
    /// The body's bytes, not yet read by the program.
    decoded: VecDeque<u8>,
    ended: bool,
    /// Whether the connection can serve the next request once the body
    /// is read (kept open at the body's end then).
    reuse: Option<Reuse>,
}

/// The most of a body read through to keep its connection.
const DRAIN_LIMIT: usize = 1 << 20;

impl Body {
    /// A body that is all there.
    pub fn complete(bytes: &[u8]) -> Body {
        Body { wire: None, framing: Framing::Length(0), raw: Vec::new(), decoded: bytes.iter().copied().collect(), ended: true, reuse: None }
    }

    /// The connection of a 101 (Switching Protocols) answer and the bytes
    /// already received on it, for the protocol switched to.
    pub fn upgraded(self) -> Option<(Box<dyn Wire>, Vec<u8>)> {
        let mut rest: Vec<u8> = self.decoded.into_iter().collect();
        rest.extend_from_slice(&self.raw);
        Some((self.wire?, rest))
    }

    fn decode_raw(&mut self) -> Result<(), u32> {
        let raw = core::mem::take(&mut self.raw);
        match &mut self.framing {
            Framing::Length(left) => {
                let take = (*left).min(raw.len() as u64) as usize;
                self.decoded.extend(&raw[..take]);
                *left -= take as u64;
                if *left == 0 {
                    self.end();
                }
            }
            Framing::Chunked(decoder) => {
                decoder.feed(&raw, &mut self.decoded).map_err(|_| errors::INVALID_SERVER_RESPONSE)?;
                if decoder.done() {
                    self.end();
                }
            }
            Framing::UntilClose => self.decoded.extend(&raw),
        }
        Ok(())
    }

    fn end(&mut self) {
        self.ended = true;
        if self.reuse.is_none() {
            self.wire = None;
        }
    }

    /// The connection, the rest of the body read through (and dropped),
    /// for the next request of a handshake; None when it closes or the
    /// body is too long.
    pub fn keep(mut self) -> Option<Kept> {
        let reuse = self.reuse.take()?;
        let mut drained = self.decoded.len();
        self.decoded.clear();
        while !self.ended {
            self.fill().ok()?;
            drained += self.decoded.len();
            self.decoded.clear();
            if drained > DRAIN_LIMIT {
                return None;
            }
        }
        if !self.raw.is_empty() {
            return None;
        }
        let wire = self.wire.take()?;
        Some(Kept { wire, via_proxy: reuse.via_proxy, tunnel_pending: reuse.tunnel_pending, target: reuse.target })
    }

    /// Bytes ready to be read without waiting.
    pub fn buffered(&self) -> usize {
        self.decoded.len()
    }

    /// Whether all of the body has been received.
    pub fn ended(&self) -> bool {
        self.ended
    }

    /// Receive more of the body (waiting for it).
    pub fn fill(&mut self) -> Result<(), u32> {
        if self.ended {
            return Ok(());
        }
        let Some(wire) = self.wire.as_mut() else {
            self.ended = true;
            return Ok(());
        };
        let mut buffer = vec![0u8; 64 * 1024];
        let count = wire.receive(&mut buffer)?;
        if count == 0 {
            // The connection ended: all there is (a short body too).
            self.reuse = None;
            self.end();
            return Ok(());
        }
        buffer.truncate(count);
        self.raw = buffer;
        self.decode_raw()
    }

    /// Take up to `out.len()` bytes already received.
    pub fn take(&mut self, out: &mut [u8]) -> usize {
        let count = out.len().min(self.decoded.len());
        for (slot, byte) in out.iter_mut().zip(self.decoded.drain(..count)) {
            *slot = byte;
        }
        count
    }

    /// Read `out.len()` bytes, or up to the body's end (InternetReadFile
    /// on a synchronous handle).
    pub fn read(&mut self, out: &mut [u8]) -> Result<usize, u32> {
        let mut done = 0;
        while done < out.len() {
            if self.decoded.is_empty() {
                if self.ended {
                    break;
                }
                self.fill()?;
                continue;
            }
            done += self.take(&mut out[done..]);
        }
        Ok(done)
    }

    /// How many bytes can be read: those received, or, when there are
    /// none yet, those that come next (0 at the end).
    pub fn available(&mut self) -> Result<usize, u32> {
        while self.decoded.is_empty() && !self.ended {
            self.fill()?;
        }
        Ok(self.decoded.len())
    }
}

#[cfg(all(test, feature = "std"))]
pub mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// A local HTTP server for tests: answers each connection with what
    /// `respond` makes of the request (its head and body), and keeps the
    /// requests it got.
    pub struct Server {
        pub port: u16,
        pub requests: Arc<Mutex<Vec<String>>>,
    }

    impl Server {
        pub fn start(respond: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static) -> Server {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let kept = requests.clone();
            let respond = Arc::new(respond);
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { break };
                    let respond = respond.clone();
                    let kept = kept.clone();
                    std::thread::spawn(move || {
                        let request = read_request(&mut stream);
                        kept.lock().unwrap().push(request.clone());
                        let _ = stream.write_all(&respond(&request));
                    });
                }
            });
            Server { port, requests }
        }

        pub fn url(&self, path: &str) -> String {
            format!("http://127.0.0.1:{}{path}", self.port)
        }
    }

    /// A request's head and body (by its Content-Length).
    pub fn read_request(stream: &mut impl Read) -> String {
        let mut bytes = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            if let Some(end) = http::head_end(&bytes) {
                let head = String::from_utf8_lossy(&bytes[..end]).to_string();
                let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                if bytes.len() >= end + length {
                    return String::from_utf8_lossy(&bytes).to_string();
                }
            }
            match stream.read(&mut buffer) {
                Ok(0) | Err(_) => return String::from_utf8_lossy(&bytes).to_string(),
                Ok(count) => bytes.extend_from_slice(&buffer[..count]),
            }
        }
    }

    fn get(url: &str) -> Request {
        Request { verb: "GET".into(), url: HttpUrl::parse(url).unwrap(), version: "HTTP/1.1".into(), headers: Headers::default(), body: Vec::new() }
    }

    #[test]
    fn a_request_gets_its_response_and_body() {
        let server = Server::start(|_| b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nContent-Type: text/plain\r\n\r\nhello world".to_vec());
        let mut response = exchange(get(&server.url("/a?b=1")), &Settings::default()).unwrap();
        assert_eq!(response.head.status, 200);
        assert_eq!(response.head.headers.get("content-type"), Some("text/plain"));
        let mut out = [0u8; 64];
        assert_eq!(response.body.read(&mut out).unwrap(), 11);
        assert_eq!(&out[..11], b"hello world");
        assert_eq!(response.body.read(&mut out).unwrap(), 0);
        let request = server.requests.lock().unwrap()[0].clone();
        assert!(request.starts_with("GET /a?b=1 HTTP/1.1\r\nHost: 127.0.0.1:"), "{request}");
    }

    #[test]
    fn chunked_and_until_close_bodies_are_read_whole() {
        let server = Server::start(|request| {
            if request.starts_with("GET /chunked") {
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n".to_vec()
            } else {
                let mut big = b"HTTP/1.0 200 OK\r\n\r\n".to_vec();
                big.extend((0..300_000u32).map(|i| (i % 251) as u8));
                big
            }
        });
        let mut response = exchange(get(&server.url("/chunked")), &Settings::default()).unwrap();
        assert_eq!(response.body.available().unwrap(), 11);
        let mut out = vec![0u8; 100];
        assert_eq!(response.body.read(&mut out).unwrap(), 11);
        assert_eq!(&out[..11], b"hello world");
        let mut response = exchange(get(&server.url("/big")), &Settings::default()).unwrap();
        let mut all = Vec::new();
        let mut piece = vec![0u8; 7000];
        loop {
            let count = response.body.read(&mut piece).unwrap();
            if count == 0 {
                break;
            }
            all.extend_from_slice(&piece[..count]);
        }
        assert_eq!(all.len(), 300_000);
        assert!(all.iter().enumerate().all(|(i, &b)| b == (i % 251) as u8));
    }

    #[test]
    fn redirects_are_followed_and_a_post_becomes_a_get_after_303() {
        let server = Server::start(|request| {
            if request.starts_with("POST /submit") {
                b"HTTP/1.1 303 See Other\r\nLocation: /done\r\nContent-Length: 0\r\n\r\n".to_vec()
            } else if request.starts_with("GET /dir/old") {
                b"HTTP/1.1 302 Found\r\nLocation: new\r\nContent-Length: 0\r\n\r\n".to_vec()
            } else {
                let path = request.split(' ').nth(1).unwrap_or("").to_string();
                format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{path}", path.len()).into_bytes()
            }
        });
        let mut response = exchange(get(&server.url("/dir/old")), &Settings::default()).unwrap();
        assert_eq!(response.url.object, "/dir/new");
        let mut out = [0u8; 32];
        let count = response.body.read(&mut out).unwrap();
        assert_eq!(&out[..count], b"/dir/new");
        let mut post = get(&server.url("/submit"));
        post.verb = "POST".into();
        post.body = b"x=1".to_vec();
        let response = exchange(post, &Settings::default()).unwrap();
        assert_eq!((response.head.status, response.url.object.as_str()), (200, "/done"));
        let requests = server.requests.lock().unwrap().clone();
        assert!(requests.iter().any(|r| r.starts_with("POST /submit") && r.contains("Content-Length: 3") && r.ends_with("x=1")));
        assert!(requests.iter().any(|r| r.starts_with("GET /done")));
        // Not followed when the program says so.
        let settings = Settings { follow_redirects: false, ..Settings::default() };
        let response = exchange(get(&server.url("/dir/old")), &settings).unwrap();
        assert_eq!(response.head.status, 302);
    }

    #[test]
    fn an_http_proxy_gets_the_whole_url() {
        let proxy = Server::start(|_| b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec());
        let settings = Settings { proxy: Proxy::Named { list: format!("127.0.0.1:{}", proxy.port), bypass: String::new() }, ..Settings::default() };
        // A name the proxy resolves: the client does not.
        let response = exchange(get("http://far.example.invalid/x"), &settings).unwrap();
        assert_eq!(response.head.status, 200);
        let request = proxy.requests.lock().unwrap()[0].clone();
        assert!(request.starts_with("GET http://far.example.invalid/x HTTP/1.1\r\nHost: far.example.invalid\r\n"), "{request}");
    }

    #[test]
    fn a_websocket_through_an_http_proxy_goes_in_a_connect_tunnel() {
        // #652: a ws:// upgrade through a proxy opens a CONNECT tunnel
        // first and sends the request in it as to the server (its path,
        // no Proxy-Connection), as wss:// does; a plain GET still goes to
        // the proxy with the whole URL.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let first = read_request(&mut stream);
                kept.lock().unwrap().push(first.clone());
                if !first.starts_with("CONNECT ") {
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
                    continue;
                }
                let _ = stream.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n");
                let tunnelled = read_request(&mut stream);
                kept.lock().unwrap().push(tunnelled);
                let _ = stream.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n");
            }
        });
        let settings = Settings {
            proxy: Proxy::Named { list: format!("127.0.0.1:{port}"), bypass: String::new() },
            proxy_authorization: Some("Basic dXNlcjpwdw==".into()),
            ..Settings::default()
        };
        let mut upgrade = get("http://ws.example.invalid:8080/echo");
        upgrade.headers.set("Upgrade", "websocket");
        upgrade.headers.set("Connection", "Upgrade");
        let response = exchange(upgrade, &settings).unwrap();
        assert_eq!(response.head.status, 101);
        assert!(response.body.upgraded().is_some(), "the tunnel is the WebSocket's connection");
        let requests = seen.lock().unwrap().clone();
        assert_eq!(requests.len(), 2, "{requests:?}");
        assert!(requests[0].starts_with("CONNECT ws.example.invalid:8080 HTTP/1.1\r\nHost: ws.example.invalid:8080\r\n"), "{}", requests[0]);
        assert!(requests[0].contains("Proxy-Authorization: Basic dXNlcjpwdw==\r\n"), "{}", requests[0]);
        let tunnelled = &requests[1];
        assert!(tunnelled.starts_with("GET /echo HTTP/1.1\r\nHost: ws.example.invalid:8080\r\n"), "{tunnelled}");
        assert!(tunnelled.contains("Upgrade: websocket\r\n"), "{tunnelled}");
        assert!(!tunnelled.contains("Proxy-"), "the server is not told of the proxy: {tunnelled}");
        // Without the upgrade: the proxy forwards it.
        seen.lock().unwrap().clear();
        assert_eq!(exchange(get("http://ws.example.invalid:8080/page"), &settings).unwrap().head.status, 200);
        assert!(seen.lock().unwrap()[0].starts_with("GET http://ws.example.invalid:8080/page HTTP/1.1\r\n"));
    }

    /// A local HTTPS server (the test authority's certificate for
    /// localhost and 127.0.0.1) answering every request with `body`.
    pub fn tls_server(body: &'static [u8]) -> u16 {
        use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
        let provider = Arc::new(rustls_rustcrypto::provider());
        let certificate = CertificateDer::from(include_bytes!("testdata/server.der").to_vec());
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(include_bytes!("testdata/server.key.der").to_vec()));
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate], key)
            .unwrap();
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let config = config.clone();
                std::thread::spawn(move || {
                    let connection = rustls::ServerConnection::new(config).unwrap();
                    let mut tls = rustls::StreamOwned::new(connection, stream);
                    let request = read_request(&mut tls);
                    if request.is_empty() {
                        return;
                    }
                    let mut response = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
                    response.extend_from_slice(body);
                    let _ = tls.write_all(&response);
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                });
            }
        });
        port
    }

    /// Trust the test authority (the extra roots' file on the test's
    /// drive).
    pub fn trust_test_authority(drive: &std::path::Path) {
        let folder = drive.join("ProgramData").join("OTW");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("ca-certificates.crt"), include_bytes!("testdata/ca.pem")).unwrap();
    }

    #[test]
    fn https_is_tls_over_the_connection_with_the_certificate_checked() {
        let drive = crate::win32::netcfg::tests::Drive::new("inet-tls");
        let port = tls_server(b"secret");
        // The test authority is not one of Mozilla's: refused.
        assert_eq!(exchange(get(&format!("https://localhost:{port}/")), &Settings::default()).err(), Some(errors::INVALID_CA));
        // Unless the program says it does not mind.
        let lenient = Settings { lenience: Lenience::from_flags(0x100, 0), ..Settings::default() };
        assert_eq!(exchange(get(&format!("https://localhost:{port}/")), &lenient).unwrap().head.status, 200);
        trust_test_authority(&drive.0);
        for host in ["localhost", "127.0.0.1"] {
            let mut response = exchange(get(&format!("https://{host}:{port}/s")), &Settings::default()).unwrap();
            assert_eq!(response.head.status, 200);
            let mut out = [0u8; 16];
            let count = response.body.read(&mut out).unwrap();
            assert_eq!(&out[..count], b"secret");
        }
    }

    #[test]
    fn failures_are_wininet_errors() {
        // Nothing listens there.
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert_eq!(exchange(get(&format!("http://127.0.0.1:{port}/")), &Settings::default()).err(), Some(errors::CANNOT_CONNECT));
        let server = Server::start(|_| b"SPDY nonsense\r\n\r\n".to_vec());
        assert_eq!(exchange(get(&server.url("/")), &Settings::default()).err(), Some(errors::INVALID_SERVER_RESPONSE));
        let server = Server::start(|_| Vec::new());
        assert_eq!(exchange(get(&server.url("/")), &Settings::default()).err(), Some(errors::CONNECTION_RESET));
    }
}
