//! WinHTTP's authentication (#641): a server's 401 and a proxy's 407.
//!
//! A program answers a challenge the documented way: it reads the
//! response's status, asks `WinHttpQueryAuthSchemes` which schemes the
//! server (or the proxy) offers and which one it named first, gives a
//! name and password for one with `WinHttpSetCredentials`, and sends the
//! request again. The credentials then go with every send of the request
//! (`Authorization`, or `Proxy-Authorization` for the proxy: on a CONNECT
//! too, for https through it). Credentials given as options instead
//! (`WINHTTP_OPTION_USERNAME`, `_PASSWORD`, `_PROXY_USERNAME`,
//! `_PROXY_PASSWORD`) are sent only when a challenge asks for them, and
//! WinHTTP answers it itself: the program gets the answer to the request
//! sent again.
//!
//! OTW answers Basic. A challenge that offers only NTLM, Negotiate or
//! Digest is refused cleanly: `WinHttpQueryAuthSchemes` names no scheme
//! OTW cannot answer (it fails when none is left), and
//! `WinHttpSetCredentials` refuses one with ERROR_NOT_SUPPORTED; the
//! program keeps the 401 as the request's answer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// WINHTTP_AUTH_SCHEME_*.
pub const SCHEME_BASIC: u32 = 0x1;
pub const SCHEME_NTLM: u32 = 0x2;
pub const SCHEME_PASSPORT: u32 = 0x4;
pub const SCHEME_DIGEST: u32 = 0x8;
pub const SCHEME_NEGOTIATE: u32 = 0x10;
/// WINHTTP_AUTH_TARGET_*.
pub const TARGET_SERVER: u32 = 0;
pub const TARGET_PROXY: u32 = 1;
/// The schemes OTW answers.
const ANSWERED: u32 = SCHEME_BASIC;

const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_OPERATION: u32 = 4317;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WinHttpQueryAuthSchemes" => 4,
        "WinHttpSetCredentials" => 6,
        _ => return None,
    })
}

/// A name and password for a server or a proxy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Credentials {
    pub user: String,
    pub password: String,
    /// The scheme WinHttpSetCredentials named: sent with every request;
    /// None for credentials given as options, sent when challenged.
    pub scheme: Option<u32>,
}

impl Credentials {
    /// The header's value for Basic.
    pub fn basic(&self) -> String {
        format!("Basic {}", crate::win32::hash::base64(format!("{}:{}", self.user, self.password).as_bytes()))
    }

    /// The header's value to send before any challenge.
    pub fn preemptive(&self) -> Option<String> {
        (self.scheme == Some(SCHEME_BASIC)).then(|| self.basic())
    }

    /// The header's value to answer a challenge with.
    pub fn when_challenged(&self) -> Option<String> {
        self.scheme.is_none().then(|| self.basic())
    }
}

/// A request's credentials: for the server, for the proxy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Auth {
    pub server: Option<Credentials>,
    pub proxy: Option<Credentials>,
}

impl Auth {
    /// WINHTTP_OPTION_USERNAME... as the program set it ("" when not).
    pub fn option(&self, option: u32) -> String {
        let credentials = if option >= OPTION_PROXY_USERNAME { &self.proxy } else { &self.server };
        let Some(credentials) = credentials else { return String::new() };
        if option == OPTION_USERNAME || option == OPTION_PROXY_USERNAME { credentials.user.clone() } else { credentials.password.clone() }
    }
}

/// The schemes a challenge's header values offer (WINHTTP_AUTH_SCHEME_*),
/// in their order.
pub fn offered(values: &[&str]) -> Vec<u32> {
    let mut schemes = Vec::new();
    for value in values {
        let name = value.trim().split(|c: char| c.is_whitespace() || c == ',').next().unwrap_or("").to_ascii_lowercase();
        let scheme = match name.as_str() {
            "basic" => SCHEME_BASIC,
            "ntlm" => SCHEME_NTLM,
            "passport1.4" => SCHEME_PASSPORT,
            "digest" => SCHEME_DIGEST,
            "negotiate" => SCHEME_NEGOTIATE,
            _ => continue,
        };
        if !schemes.contains(&scheme) {
            schemes.push(scheme);
        }
    }
    schemes
}

/// A response's challenge: (the schemes OTW can answer, the first of
/// them, the target), the server's for a 401, the proxy's for a 407.
pub fn challenge(head: &ResponseHead) -> Option<(u32, u32, u32)> {
    let (header, target) = match head.status {
        407 => ("Proxy-Authenticate", TARGET_PROXY),
        _ => ("WWW-Authenticate", TARGET_SERVER),
    };
    let values: Vec<&str> = (0..head.headers.count(header)).filter_map(|i| head.headers.nth(header, i)).collect();
    let usable: Vec<u32> = offered(&values).into_iter().filter(|s| s & ANSWERED != 0).collect();
    let first = *usable.first()?;
    Some((usable.iter().fold(0, |all, s| all | s), first, target))
}

/// Whether a response challenges with Basic.
fn offers_basic(head: &ResponseHead) -> bool {
    challenge(head).is_some_and(|(supported, _, _)| supported & SCHEME_BASIC != 0)
}

/// Send `request` and read the answer's head; a 401 or 407 answered with
/// the credentials given as options (`challenged`: the server's, the
/// proxy's), once each, as WinHTTP does by itself.
pub fn exchange_answering(mut request: client::Request, mut settings: Settings, challenged: (Option<String>, Option<String>)) -> Result<client::Response, u32> {
    let (mut server, mut proxy) = challenged;
    loop {
        let response = client::exchange(request.clone(), &settings)?;
        let status = response.head.status;
        if status == 401 && request.headers.get("Authorization").is_none() && offers_basic(&response.head) {
            if let Some(value) = server.take() {
                request.headers.set("Authorization", &value);
                continue;
            }
        }
        if status == 407 && settings.proxy_authorization.is_none() && offers_basic(&response.head) {
            if let Some(value) = proxy.take() {
                settings.proxy_authorization = Some(value);
                continue;
            }
        }
        return Ok(response);
    }
}

/// WINHTTP_OPTION_USERNAME... on a request (taken on other handles).
pub fn set_option(ctx: &ApiContext, handle: u32, option: u32, text: String) -> Result<(), u32> {
    with_handles(ctx, |handles| {
        let Some(Item::Request(request)) = handles.get_mut(handle).map(|e| &mut e.item) else { return Ok(()) };
        let slot = if option >= OPTION_PROXY_USERNAME { &mut request.auth.proxy } else { &mut request.auth.server };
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
    let result = |r: Result<(), u32>| match r {
        Ok(()) => 1,
        Err(code) => fail(ctx, code),
    };
    Some(match name {
        // (request, &supported, &first, &target)
        "WinHttpQueryAuthSchemes" => {
            if p(1) == 0 || p(2) == 0 || p(3) == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let found = with_handles(ctx, |handles| match handles.get(p(0)).map(|e| &e.item) {
                Some(Item::Request(request)) => match &request.stage {
                    Stage::Answered(answer) => challenge(&answer.head).ok_or(ERROR_INVALID_OPERATION),
                    _ => Err(ERROR_WINHTTP_INCORRECT_HANDLE_STATE),
                },
                Some(_) => Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            });
            result(found.map(|(supported, first, target)| {
                let _ = memory.write_u32(p(1), supported);
                let _ = memory.write_u32(p(2), first);
                let _ = memory.write_u32(p(3), target);
            }))
        }
        // (request, target, scheme, user, password, params)
        "WinHttpSetCredentials" => {
            let (target, scheme) = (p(1), p(2));
            if target > TARGET_PROXY || ![SCHEME_BASIC, SCHEME_NTLM, SCHEME_PASSPORT, SCHEME_DIGEST, SCHEME_NEGOTIATE].contains(&scheme) {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let user = read_wide(memory, p(3));
            let password = read_wide(memory, p(4));
            result(with_handles(ctx, |handles| {
                let request = handles.request_mut(p(0))?;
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
