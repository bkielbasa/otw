//! WinHTTP's authentication (#641, #651): a server's 401 and a proxy's
//! 407.
//!
//! A program answers a challenge the documented way: it reads the
//! response's status, asks `WinHttpQueryAuthSchemes` which schemes the
//! server (or the proxy) offers and which one it named first, gives a
//! name and password for one with `WinHttpSetCredentials`, and sends the
//! request again. Those credentials go with that send only (Windows sends
//! the request after it bare again; measured), as their header at once
//! (`Authorization`, or `Proxy-Authorization` for the proxy: on a CONNECT
//! too, for https through it): Basic's, Digest's from the challenge the
//! request got, or NTLM's (Negotiate's) first message and the rest of its
//! handshake. Credentials given as options instead
//! (`WINHTTP_OPTION_USERNAME`, `_PASSWORD`, `_PROXY_USERNAME`,
//! `_PROXY_PASSWORD`) are sent only when a challenge asks for them, and
//! WinHTTP answers it itself: the program gets the answer to the request
//! sent again. With neither, the logged-on user's credentials answer an
//! NTLM or Negotiate challenge when `WINHTTP_OPTION_AUTOLOGON_POLICY`
//! allows them for the host (`autologon`). The handshakes themselves are
//! `inet::handshake`'s.
//!
//! OTW answers Basic, Digest (MD5), NTLM and Negotiate (as NTLM: no
//! Kerberos). Passport is not answered: `WinHttpQueryAuthSchemes` leaves
//! it out (as Windows does, measured) and `WinHttpSetCredentials`
//! refuses it with ERROR_NOT_SUPPORTED.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::inet::challenges::Challenge;
use crate::win32::inet::handshake::{self, Side};
use crate::win32::inet::ntlm;

pub use crate::win32::inet::handshake::{Credentials, SCHEME_BASIC, SCHEME_DIGEST, SCHEME_NEGOTIATE, SCHEME_NTLM, SCHEME_PASSPORT};
/// WINHTTP_AUTH_TARGET_*.
pub const TARGET_SERVER: u32 = 0;
pub const TARGET_PROXY: u32 = 1;
/// The schemes OTW answers.
const ANSWERED: u32 = SCHEME_BASIC | SCHEME_NTLM | SCHEME_DIGEST | SCHEME_NEGOTIATE;

/// WINHTTP_OPTION_AUTOLOGON_POLICY and its levels.
pub const OPTION_AUTOLOGON_POLICY: u32 = 77;
pub const AUTOLOGON_MEDIUM: u32 = 0;
pub const AUTOLOGON_LOW: u32 = 1;
pub const AUTOLOGON_HIGH: u32 = 2;

const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_OPERATION: u32 = 4317;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WinHttpQueryAuthSchemes" => 4,
        "WinHttpSetCredentials" => 6,
        _ => return None,
    })
}

/// A request's credentials and the challenges it got last: for the
/// server, for the proxy.
#[derive(Clone, Debug, Default)]
pub struct Auth {
    pub server: Option<Credentials>,
    pub proxy: Option<Credentials>,
    pub server_challenges: Vec<Challenge>,
    pub proxy_challenges: Vec<Challenge>,
}

impl Auth {
    /// WINHTTP_OPTION_USERNAME... as the program set it ("" when not).
    pub fn option(&self, option: u32) -> String {
        let credentials = if option >= OPTION_PROXY_USERNAME { &self.proxy } else { &self.server };
        let Some(credentials) = credentials.as_ref().filter(|c| c.scheme.is_none()) else { return String::new() };
        if option == OPTION_USERNAME || option == OPTION_PROXY_USERNAME { credentials.user.clone() } else { credentials.password.clone() }
    }

    /// After a send: credentials given for a scheme are spent, and the
    /// response's challenges kept (Digest's nonce).
    pub fn after(&mut self, head: &ResponseHead) {
        for slot in [&mut self.server, &mut self.proxy] {
            if slot.as_ref().is_some_and(|c| c.scheme.is_some()) {
                *slot = None;
            }
        }
        match head.status {
            401 => self.server_challenges = handshake::challenges_of(head),
            407 => self.proxy_challenges = handshake::challenges_of(head),
            _ => {}
        }
    }
}

/// The schemes a challenge's header values offer (WINHTTP_AUTH_SCHEME_*),
/// in their order.
pub fn offered(values: &[&str]) -> Vec<u32> {
    let mut schemes = Vec::new();
    for challenge in crate::win32::inet::challenges::parse(values) {
        let scheme = handshake::scheme_of(&challenge);
        if scheme != 0 && !schemes.contains(&scheme) {
            schemes.push(scheme);
        }
    }
    schemes
}

/// A response's challenge: (the schemes OTW can answer, the first of
/// them, the target), the server's for a 401, the proxy's for a 407.
pub fn challenge(head: &ResponseHead) -> Option<(u32, u32, u32)> {
    let target = if head.status == 407 { TARGET_PROXY } else { TARGET_SERVER };
    let header = handshake::challenge_header(head.status);
    let values: Vec<&str> = (0..head.headers.count(header)).filter_map(|i| head.headers.nth(header, i)).collect();
    let usable: Vec<u32> = offered(&values).into_iter().filter(|s| s & ANSWERED != 0).collect();
    let first = *usable.first()?;
    Some((usable.iter().fold(0, |all, s| all | s), first, target))
}

/// Whether the autologon policy lets the logged-on user's credentials go
/// to `host` (measured on Windows, `scripts/windows-oracle/auth651.c`):
/// the computer itself (localhost, a loopback address) always, whatever
/// the policy; LOW anywhere; MEDIUM (the default) to the intranet, a name
/// without dots (an address or a dotted name is not: measured); HIGH
/// nowhere else.
pub fn autologon(host: &str, policy: u32) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let loopback = host.eq_ignore_ascii_case("localhost") || host == "::1" || host.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_loopback());
    loopback
        || match policy {
            AUTOLOGON_LOW => true,
            AUTOLOGON_MEDIUM => !host.contains('.') && !host.contains(':'),
            AUTOLOGON_HIGH => false,
            // Another value: as HIGH.
            _ => false,
        }
}

/// The logged-on user's NTLM identity (default credentials): their name,
/// the computer's name as the domain (measured: Windows sends the
/// machine's host name for a local account), and the NT hash the logon
/// session keeps; none for a program running as someone else, or with
/// nobody logged on with a password.
pub fn logged_on_identity(ctx: &ApiContext, local: &str) -> Option<ntlm::Identity> {
    let name = ctx.shared.borrow().token.user.name.clone();
    let session = crate::win32::security::store::session()?;
    if !session.user.name.eq_ignore_ascii_case(&name) {
        return None;
    }
    let nt_hash = crate::win32::security::store::logon_secret()?;
    Some(ntlm::Identity { user: name, domain: local.to_lowercase(), nt_hash })
}

/// NTLM's MsvAvSingleHost for this process (#1024): its integrity level
/// and the machine's 64 random bytes, which Windows keeps per machine:
/// OTW's come from the random part of the computer's account SIDs (the
/// user's SID without its RID), the same for every user and process of
/// an installation.
pub fn single_host(ctx: &ApiContext) -> Vec<u8> {
    let (integrity, sid) = {
        let shared = ctx.shared.borrow();
        (shared.token.integrity_rid(), shared.token.user.sid.clone())
    };
    let machine: Vec<u8> = if sid.authority == 5 && sid.sub.len() == 5 && sid.sub[0] == 21 { sid.sub[1..4].iter().flat_map(|w| w.to_le_bytes()).collect() } else { Vec::new() };
    ntlm::single_host_data(integrity, &machine_id(&machine))
}

/// 64 bytes that stand for the machine whose account SIDs have `machine`.
pub fn machine_id(machine: &[u8]) -> [u8; 64] {
    use sha2::Digest;
    let mut id = [0u8; 64];
    for (half, out) in id.chunks_mut(32).enumerate() {
        let mut hash = sha2::Sha256::new();
        hash.update(b"OTW MsvAvSingleHost");
        hash.update([half as u8]);
        hash.update(machine);
        out.copy_from_slice(&hash.finalize());
    }
    id
}

/// The two sides of a request's exchange: what the program gave, the
/// logged-on user's identity where the policy allows it.
pub fn sides(auth: &Auth, server_host: &str, proxy_host: Option<String>, policy: u32, logged_on: &dyn Fn() -> Option<ntlm::Identity>, local: &str) -> (Side, Side) {
    let side = |credentials: &Option<Credentials>, challenges: &Vec<Challenge>, host: &str| Side {
        credentials: credentials.clone(),
        default_identity: if autologon(host, policy) { logged_on() } else { None },
        last_challenges: challenges.clone(),
        host: host.to_string(),
        local: local.to_string(),
        spnego: false,
        logon_anywhere: false,
        single_host: Vec::new(),
    };
    let proxy_host = proxy_host.unwrap_or_default();
    // Negotiate with default credentials goes in SPNEGO to a server, as
    // raw NTLM to a proxy (measured, #1006).
    let server = Side { spnego: true, ..side(&auth.server, &auth.server_challenges, server_host) };
    (server, side(&auth.proxy, &auth.proxy_challenges, &proxy_host))
}

/// WINHTTP_OPTION_USERNAME... on a request (taken on other handles).
pub fn set_option(ctx: &ApiContext, handle: u32, option: u32, text: String) -> Result<(), u32> {
    with_handles(ctx, |handles| {
        let Some(Item::Request(request)) = handles.get_mut(handle).map(|e| &mut e.item) else { return Ok(()) };
        let slot = if option >= OPTION_PROXY_USERNAME { &mut request.auth.proxy } else { &mut request.auth.server };
        // Options replace credentials given for one scheme.
        if slot.as_ref().is_some_and(|c| c.scheme.is_some()) {
            *slot = None;
        }
        let credentials = slot.get_or_insert_with(Credentials::default);
        if option == OPTION_USERNAME || option == OPTION_PROXY_USERNAME {
            credentials.user = text;
        } else {
            credentials.password = text;
        }
        Ok(())
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    // (The request whole: one above 4 GiB is none of OTW's, #2028.)
    let h = |i: usize| super::handle_arg(a[i]);
    let result = |r: Result<(), u32>| match r {
        Ok(()) => 1,
        Err(code) => fail(ctx, code),
    };
    Some(match name {
        // (request, &supported, &first, &target)
        "WinHttpQueryAuthSchemes" => {
            // (The outs whole: a 64-bit program's may be above 4 GiB, #2028.)
            if a[1] == 0 || a[2] == 0 || a[3] == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let found = with_handles(ctx, |handles| match handles.get(h(0)).map(|e| &e.item) {
                Some(Item::Request(request)) => match &request.stage {
                    Stage::Answered(answer) => challenge(&answer.head).ok_or(ERROR_INVALID_OPERATION),
                    _ => Err(ERROR_WINHTTP_INCORRECT_HANDLE_STATE),
                },
                Some(_) => Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            });
            result(found.map(|(supported, first, target)| {
                let _ = memory.write_u32_at(a[1], supported);
                let _ = memory.write_u32_at(a[2], first);
                let _ = memory.write_u32_at(a[3], target);
            }))
        }
        // (request, target, scheme, user, password, params)
        "WinHttpSetCredentials" => {
            let (target, scheme) = (p(1), p(2));
            if target > TARGET_PROXY || ![SCHEME_BASIC, SCHEME_NTLM, SCHEME_PASSPORT, SCHEME_DIGEST, SCHEME_NEGOTIATE].contains(&scheme) {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            // A NULL name: the logged-on user's (NTLM and Negotiate).
            let user = if a[3] == 0 { String::new() } else { read_wide(memory, a[3]) };
            let password = if a[4] == 0 { String::new() } else { read_wide(memory, a[4]) };
            result(with_handles(ctx, |handles| {
                let request = handles.request_mut(h(0))?;
                if scheme & ANSWERED == 0 {
                    return Err(ERROR_NOT_SUPPORTED);
                }
                let credentials = Credentials { user, password, scheme: Some(scheme) };
                if target == TARGET_PROXY {
                    request.auth.proxy = Some(credentials);
                } else {
                    request.auth.server = Some(credentials);
                }
                Ok(())
            }))
        }
        _ => return None,
    })
}
