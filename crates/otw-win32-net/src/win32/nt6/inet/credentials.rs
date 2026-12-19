//! WinINet's credentials for a server's 401 and a proxy's 407 (#1005),
//! as measured on Windows Server 2025 with
//! `scripts/windows-oracle/auth1005.cpp` (runs 50510075663,
//! 50510747951, 50511136641):
//!
//! - a server's: InternetConnect's name and password, or the request's
//!   INTERNET_OPTION_USERNAME/PASSWORD; a proxy's:
//!   INTERNET_OPTION_PROXY_USERNAME/PASSWORD on the request or its
//!   connect handle (the request takes the connect handle's; the
//!   session refuses them, ERROR_INTERNET_INCORRECT_HANDLE_TYPE). They
//!   answer a challenge, the first request goes bare; the scheme is the
//!   one Windows prefers among those offered (NTLM before Basic);
//! - a request sent again after its 401 or 407 sends them at once, under
//!   the scheme that challenge offered (Basic's header, NTLM's first
//!   message), as after InternetErrorDlg;
//! - credentials that worked are kept for the process: a later request
//!   to the server (any session) answers its 401 with them, and sends
//!   Basic at once below the folder they worked for; a proxy's Basic
//!   goes at once to it, its NTLM answers its 407;
//! - the logged-on user's: to a proxy always, to a server in the Local
//!   intranet zone (a name without dots: `localhost`, the computer's
//!   name; not 127.0.0.1, an address, or a dotted name), for NTLM or
//!   Negotiate wherever the challenge names them (not only first);
//!   Negotiate to a server goes in SPNEGO, to a proxy as raw NTLM.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::inet::challenges::Challenge;
use crate::win32::inet::handshake::{self, Credentials, Side, SCHEME_BASIC, SCHEME_DIGEST, SCHEME_NEGOTIATE, SCHEME_NTLM};
use crate::win32::inet::ntlm;

/// Credentials that worked, kept for the process.
#[derive(Clone, Debug, Default)]
pub struct Kept {
    servers: Vec<ServerEntry>,
    proxies: Vec<ProxyEntry>,
}

#[derive(Clone, Debug)]
struct ServerEntry {
    host: String,
    port: u16,
    folder: String,
    user: String,
    password: String,
    scheme: u32,
}

#[derive(Clone, Debug)]
struct ProxyEntry {
    proxy: String,
    user: String,
    password: String,
    scheme: u32,
}

/// The folder of a request's object: up to its last `/` (with no query).
pub fn folder_of(object: &str) -> String {
    let path = object.split(['?', '#']).next().unwrap_or("");
    match path.rfind('/') {
        Some(at) => path[..=at].to_string(),
        None => "/".to_string(),
    }
}

impl Kept {
    /// What a request to `host`:`port` for `object` may answer with: Basic
    /// at once below the folder Basic worked for, else for any scheme
    /// when challenged.
    pub fn server(&self, host: &str, port: u16, object: &str) -> Option<Credentials> {
        let entry = self.servers.iter().rev().find(|e| e.host.eq_ignore_ascii_case(host) && e.port == port)?;
        let at_once = entry.scheme == SCHEME_BASIC && folder_of(object).starts_with(&entry.folder);
        Some(Credentials { user: entry.user.clone(), password: entry.password.clone(), scheme: at_once.then_some(SCHEME_BASIC) })
    }

    /// What a request through `proxy` may answer it with: Basic at once.
    pub fn proxy(&self, proxy: &str) -> Option<Credentials> {
        let entry = self.proxies.iter().rev().find(|e| e.proxy.eq_ignore_ascii_case(proxy))?;
        Some(Credentials { user: entry.user.clone(), password: entry.password.clone(), scheme: (entry.scheme == SCHEME_BASIC).then_some(SCHEME_BASIC) })
    }

    pub fn keep_server(&mut self, host: &str, port: u16, object: &str, credentials: &Credentials, scheme: u32) {
        self.servers.retain(|e| !(e.host.eq_ignore_ascii_case(host) && e.port == port));
        self.servers.push(ServerEntry {
            host: host.to_string(),
            port,
            folder: folder_of(object),
            user: credentials.user.clone(),
            password: credentials.password.clone(),
            scheme,
        });
    }

    pub fn keep_proxy(&mut self, proxy: &str, credentials: &Credentials, scheme: u32) {
        self.proxies.retain(|e| !e.proxy.eq_ignore_ascii_case(proxy));
        self.proxies.push(ProxyEntry { proxy: proxy.to_string(), user: credentials.user.clone(), password: credentials.password.clone(), scheme });
    }
}

/// Whether WinINet logs on to a server by itself: a host in the Local
/// intranet zone, a name without dots (measured: `localhost` and the
/// computer's name are; 127.0.0.1, the computer's address and its dotted
/// name are the Internet zone's).
pub fn intranet(host: &str) -> bool {
    !host.is_empty() && !host.contains('.') && !host.contains(':')
}

/// The scheme a request sent again answers at once with credentials:
/// Windows' choice among those its last challenge offered.
pub fn resend_scheme(challenges: &[Challenge]) -> Option<u32> {
    let has = |scheme: u32| challenges.iter().any(|c| handshake::scheme_of(c) == scheme);
    [SCHEME_NEGOTIATE, SCHEME_NTLM, SCHEME_DIGEST, SCHEME_BASIC].into_iter().find(|&s| has(s))
}

/// What one side of a request has: the program's name and password (if
/// any), the challenge the request got before (its status was this
/// side's), and the host.
pub struct Given {
    pub credentials: Option<Credentials>,
    pub last_challenges: Option<Vec<Challenge>>,
    pub host: String,
}

/// A side of a WinINet request: the credentials given (sent at once on a
/// request sent again after this side's challenge), else those kept;
/// the logged-on user's where Windows logs on by itself.
pub fn side(given: Given, kept: Option<Credentials>, logged_on: Option<ntlm::Identity>, proxy: bool, local: &str) -> Side {
    let mut credentials = given.credentials.filter(|c| !c.user.is_empty()).or(kept);
    let mut last_challenges = Vec::new();
    if let (Some(credentials), Some(challenges)) = (credentials.as_mut(), given.last_challenges) {
        if credentials.scheme.is_none() {
            credentials.scheme = resend_scheme(&challenges);
        }
        last_challenges = challenges;
    }
    let logs_on = proxy || intranet(&given.host);
    Side {
        credentials,
        default_identity: if logs_on { logged_on } else { None },
        last_challenges,
        host: given.host,
        local: local.to_string(),
        spnego: !proxy,
        logon_anywhere: true,
        single_host: Vec::new(),
    }
}

#[cfg(all(test, feature = "std"))]
#[path = "credentials_tests.rs"]
mod tests;
