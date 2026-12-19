//! Answering a server's 401 and a proxy's 407 (#641, #651), for WinHTTP
//! and WinINet: Basic, Digest, NTLM, and Negotiate as NTLM.
//!
//! Each side (the server, the proxy) has what the program gave for it:
//! - credentials for one scheme (`WinHttpSetCredentials`): sent with the
//!   request at once, Basic and Digest (from the challenge the request
//!   got before) as their header, NTLM and Negotiate as the first of
//!   their messages;
//! - credentials for any scheme (WinHTTP's `WINHTTP_OPTION_USERNAME` and
//!   `_PASSWORD`, WinINet's `InternetConnect` name and password): sent
//!   when a challenge asks, for the scheme Windows prefers among those
//!   offered: Negotiate, then NTLM, then Digest, then Basic (measured);
//! - the logged-on user's (default credentials), when the autologon
//!   policy allows them for the host: answered when the first scheme
//!   offered is NTLM or Negotiate (measured: with Basic named first,
//!   Windows does not log on by itself).
//!
//! NTLM's three messages go over one connection: the client's first
//! message, the challenge in the 401 (or 407) on the same connection, the
//! client's answer on it again (for a proxy's tunnel, the CONNECT sent
//! three times; WinINet's HTTP/1.0 CONNECT keeps the proxy's connection
//! only when its 407 says Keep-Alive, else each step goes on a new one,
//! as on Windows: `client::ConnectStyle`, #1023). Over https NTLM's
//! AUTHENTICATE carries the server certificate's channel bindings
//! (#1024). Negotiate is answered with raw NTLM messages under the
//! `Negotiate` scheme, which is what Windows sends with a name and
//! password on a machine with no Kerberos (measured); with default
//! credentials the messages go in SPNEGO, as Windows sends them
//! (`spnego`, #1006), and the NEGOTIATE message names the computer and
//! its workgroup (`ntlm::negotiate_default`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::challenges::{self, Challenge};
use super::client::{self, Settings};
use super::http::ResponseHead;
use super::{digest, ntlm, spnego};

/// WINHTTP_AUTH_SCHEME_*.
pub const SCHEME_BASIC: u32 = 0x1;
pub const SCHEME_NTLM: u32 = 0x2;
pub const SCHEME_PASSPORT: u32 = 0x4;
pub const SCHEME_DIGEST: u32 = 0x8;
pub const SCHEME_NEGOTIATE: u32 = 0x10;

/// The scheme of a challenge (WINHTTP_AUTH_SCHEME_*), 0 for one OTW
/// does not know.
pub fn scheme_of(challenge: &Challenge) -> u32 {
    match challenge.scheme.to_ascii_lowercase().as_str() {
        "basic" => SCHEME_BASIC,
        "ntlm" => SCHEME_NTLM,
        "passport1.4" => SCHEME_PASSPORT,
        "digest" => SCHEME_DIGEST,
        "negotiate" => SCHEME_NEGOTIATE,
        _ => 0,
    }
}

fn scheme_name(scheme: u32) -> &'static str {
    match scheme {
        SCHEME_NEGOTIATE => "Negotiate",
        SCHEME_NTLM => "NTLM",
        SCHEME_DIGEST => "Digest",
        _ => "Basic",
    }
}

/// The challenge header of a 401 (the server's) or a 407 (the proxy's).
pub fn challenge_header(status: u16) -> &'static str {
    if status == 407 { "Proxy-Authenticate" } else { "WWW-Authenticate" }
}

/// A response's challenges.
pub fn challenges_of(head: &ResponseHead) -> Vec<Challenge> {
    let header = challenge_header(head.status);
    let values: Vec<&str> = (0..head.headers.count(header)).filter_map(|i| head.headers.nth(header, i)).collect();
    challenges::parse(&values)
}

/// A name and password, and the scheme they were given for (None: any).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Credentials {
    pub user: String,
    pub password: String,
    pub scheme: Option<u32>,
}

/// What one side (the server or the proxy) can answer with.
#[derive(Clone, Debug, Default)]
pub struct Side {
    pub credentials: Option<Credentials>,
    /// The logged-on user's identity, when it may be used (autologon).
    pub default_identity: Option<ntlm::Identity>,
    /// The challenges of the response the request got before (Digest's
    /// nonce for credentials given for it).
    pub last_challenges: Vec<Challenge>,
    /// The host the side is (the server's or the proxy's): NTLM's
    /// service name.
    pub host: String,
    /// The computer's host name: NTLM's workstation, the domain of a name
    /// without one.
    pub local: String,
    /// Negotiate with the logged-on user's credentials goes in SPNEGO:
    /// to a server, not to a proxy (measured, WinHTTP and WinINet).
    pub spnego: bool,
    /// The logged-on user's credentials answer NTLM and Negotiate
    /// wherever the challenge names them (WinINet: measured with Basic
    /// named first), not only when named first (WinHTTP).
    pub logon_anywhere: bool,
    /// NTLM's MsvAvSingleHost value (`ntlm::single_host_data`), sent as
    /// Windows sends it (#1024); none when empty.
    pub single_host: Vec<u8>,
}

/// Where a side's handshake is.
enum Step {
    Idle,
    /// NTLM's first message sent under `scheme`; in SPNEGO for the
    /// logged-on user's credentials under Negotiate.
    Ntlm { scheme: u32, negotiate: Vec<u8>, identity: ntlm::Identity, spnego: bool, logged_on: bool },
    Done,
}

/// A request's method and URI, for Digest.
struct Target {
    method: String,
    uri: String,
}

impl Side {
    fn identity(&self, credentials: &Credentials) -> ntlm::Identity {
        ntlm::Identity::new(&credentials.user, &credentials.password, &self.local)
    }

    fn digest(&self, credentials: &Credentials, challenges: &[Challenge], target: &Target) -> Option<String> {
        // Windows reads the first Digest challenge only.
        let challenge = challenges.iter().find(|c| scheme_of(c) == SCHEME_DIGEST)?;
        if !digest::answerable(challenge) {
            return None;
        }
        let cnonce = digest::new_cnonce();
        let answer = digest::Answer { user: &credentials.user, password: &credentials.password, method: &target.method, uri: &target.uri, cnonce: &cnonce, nc: 1 };
        digest::authorization(challenge, &answer)
    }

    /// NTLM's first message for `identity`; `logged_on` when it is the
    /// logged-on user's (default credentials): then the NEGOTIATE
    /// message names the computer and its workgroup, and under Negotiate
    /// goes in SPNEGO (measured).
    fn start_ntlm(&self, scheme: u32, identity: ntlm::Identity, logged_on: bool, step: &mut Step) -> String {
        let negotiate = if logged_on { ntlm::negotiate_default(&netbios_name(&self.local), ntlm::WORKGROUP) } else { ntlm::negotiate() };
        let spnego = self.spnego && logged_on && scheme == SCHEME_NEGOTIATE;
        let token = if spnego { spnego::init_token(&negotiate) } else { negotiate.clone() };
        let header = format!("{} {}", scheme_name(scheme), crate::win32::hash::base64(&token));
        *step = Step::Ntlm { scheme, negotiate, identity, spnego, logged_on };
        header
    }

    /// The header sent with the request before any challenge: for
    /// credentials given for one scheme. The scheme answered with the
    /// program's credentials goes in `used`.
    fn at_once(&self, target: &Target, step: &mut Step, used: &mut Option<u32>) -> Option<String> {
        let credentials = self.credentials.as_ref()?;
        let header = match credentials.scheme? {
            SCHEME_BASIC => basic(credentials),
            SCHEME_DIGEST => self.digest(credentials, &self.last_challenges, target)?,
            scheme @ (SCHEME_NTLM | SCHEME_NEGOTIATE) => {
                let logged_on = credentials.user.is_empty();
                let identity = if logged_on { self.default_identity.clone()? } else { self.identity(credentials) };
                if !logged_on {
                    *used = Some(scheme);
                }
                return Some(self.start_ntlm(scheme, identity, logged_on, step));
            }
            _ => return None,
        };
        *used = credentials.scheme;
        *step = Step::Done;
        Some(header)
    }

    /// The header answering a response's challenges, and whether the
    /// connection is to be kept for it.
    /// `certificate` is the server's when the answer came over TLS from
    /// it: NTLM's channel bindings.
    fn answer(&self, offered: &[Challenge], target: &Target, step: &mut Step, used: &mut Option<u32>, certificate: Option<&[u8]>) -> Option<(String, bool)> {
        match core::mem::replace(step, Step::Done) {
            Step::Done => None,
            Step::Ntlm { scheme, negotiate, identity, spnego, logged_on } => {
                if !logged_on {
                    *used = Some(scheme);
                }
                let token = offered.iter().find(|c| scheme_of(c) == scheme).and_then(|c| c.token.as_deref())?;
                let token = base64_decode(token)?;
                // In SPNEGO the CHALLENGE comes in the server's
                // NegTokenResp; a raw one is not taken (measured).
                let challenge = if spnego { spnego::parse_response(&token)?.token? } else { token };
                let mut context = ntlm::context_for(&self.host, &self.local);
                context.channel_bindings = certificate.map_or([0; 16], ntlm::channel_bindings);
                context.single_host = self.single_host.clone();
                let (message, session) = ntlm::authenticate_keyed(&negotiate, &challenge, &identity, &context)?;
                let message = if spnego { spnego::response_token(&message, &session.client_signature(&spnego::mech_type_list(), 0)) } else { message };
                Some((format!("{} {}", scheme_name(scheme), crate::win32::hash::base64(&message)), true))
            }
            Step::Idle => {
                let has = |scheme: u32| offered.iter().any(|c| scheme_of(c) == scheme);
                if let Some(credentials) = &self.credentials {
                    let schemes = match credentials.scheme {
                        Some(scheme) => vec![scheme],
                        None => vec![SCHEME_NEGOTIATE, SCHEME_NTLM, SCHEME_DIGEST, SCHEME_BASIC],
                    };
                    for scheme in schemes.into_iter().filter(|&s| has(s)) {
                        match scheme {
                            SCHEME_NEGOTIATE | SCHEME_NTLM if !credentials.user.is_empty() => {
                                return Some((self.start_ntlm(scheme, self.identity(credentials), false, step), true));
                            }
                            SCHEME_DIGEST => {
                                if let Some(header) = self.digest(credentials, offered, target) {
                                    *used = Some(SCHEME_DIGEST);
                                    return Some((header, false));
                                }
                            }
                            SCHEME_BASIC => {
                                *used = Some(SCHEME_BASIC);
                                return Some((basic(credentials), false));
                            }
                            _ => {}
                        }
                    }
                }
                let identity = self.default_identity.clone()?;
                let scheme = if self.logon_anywhere {
                    [SCHEME_NEGOTIATE, SCHEME_NTLM].into_iter().find(|&s| has(s))?
                } else {
                    offered.iter().map(scheme_of).find(|&s| s != 0)?
                };
                matches!(scheme, SCHEME_NEGOTIATE | SCHEME_NTLM).then(|| (self.start_ntlm(scheme, identity, true, step), true))
            }
        }
    }
}

/// The computer's NetBIOS name from its host name: the first label, 15
/// characters at most, in upper case.
fn netbios_name(local: &str) -> String {
    local.split('.').next().unwrap_or("").chars().take(15).collect::<String>().to_uppercase()
}

fn basic(credentials: &Credentials) -> String {
    format!("Basic {}", crate::win32::hash::base64(format!("{}:{}", credentials.user, credentials.password).as_bytes()))
}

/// Base64 (RFC 4648), padding optional; None for anything else.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut bits = 0u32;
    let mut count = 0;
    let mut out = Vec::new();
    for c in text.trim().bytes().filter(|&c| c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

/// How many requests one exchange may take: NTLM's three on each side.
const ROUNDS: usize = 8;

/// Which scheme each side answered with the program's credentials
/// (not the logged-on user's), if any: WinINet keeps those that worked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Used {
    pub server: Option<u32>,
    pub proxy: Option<u32>,
}

/// Send `request` and read the answer's head, answering the server's and
/// the proxy's challenges with what each side has.
pub fn exchange(request: client::Request, settings: Settings, server: &Side, proxy: &Side) -> Result<client::Response, u32> {
    exchange_used(request, settings, server, proxy).map(|(response, _)| response)
}

/// `exchange`, saying which credentials were sent.
pub fn exchange_used(mut request: client::Request, mut settings: Settings, server: &Side, proxy: &Side) -> Result<(client::Response, Used), u32> {
    let target = Target { method: request.verb.clone(), uri: request.url.object.clone() };
    let (mut server_step, mut proxy_step) = (Step::Idle, Step::Idle);
    let mut used = Used::default();
    if request.headers.get("Authorization").is_none() {
        if let Some(header) = server.at_once(&target, &mut server_step, &mut used.server) {
            request.headers.set("Authorization", &header);
        }
    } else {
        server_step = Step::Done;
    }
    if settings.proxy_authorization.is_none() {
        settings.proxy_authorization = proxy.at_once(&target, &mut proxy_step, &mut used.proxy);
    } else {
        proxy_step = Step::Done;
    }
    let mut kept = None;
    for _ in 0..ROUNDS {
        let response = send(&request, &settings, kept.take())?;
        let (side, step, used_side) = match response.head.status {
            401 => (server, &mut server_step, &mut used.server),
            407 => (proxy, &mut proxy_step, &mut used.proxy),
            _ => return Ok((response, used)),
        };
        let offered = challenges_of(&response.head);
        let certificate = response.server_certificate.as_deref().filter(|_| response.head.status == 401);
        let Some((header, keep)) = side.answer(&offered, &target, step, used_side, certificate) else {
            return Ok((response, used));
        };
        if std::env::var_os("OTW_TRACE_NET").is_some() {
            eprintln!("[auth] {} answered: {}", response.head.status, header.split(' ').next().unwrap_or(""));
        }
        if response.head.status == 407 {
            settings.proxy_authorization = Some(header);
        } else {
            request.headers.set("Authorization", &header);
        }
        kept = if keep { response.body.keep() } else { None };
    }
    send(&request, &settings, kept).map(|response| (response, used))
}

/// One request, on the connection `kept` if there is one; on a new
/// connection when the kept one turns out closed (a server may close a
/// connection it said it would keep).
fn send(request: &client::Request, settings: &Settings, kept: Option<client::Kept>) -> Result<client::Response, u32> {
    let again = kept.is_some();
    match client::exchange_kept(request.clone(), settings, kept) {
        Err(_) if again => client::exchange_kept(request.clone(), settings, None),
        result => result,
    }
}

#[cfg(all(test, feature = "std"))]
#[path = "handshake_tests.rs"]
mod tests;
