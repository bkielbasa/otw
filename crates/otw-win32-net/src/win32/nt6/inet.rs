//! WININET.dll: HTTP and HTTPS sessions for 32- and 64-bit programs
//! (#75) — `InternetOpen`, `InternetConnect`, `HttpOpenRequest`,
//! `HttpAddRequestHeaders`, `HttpSendRequest(Ex)`, `InternetWriteFile`,
//! `HttpEndRequest`, `HttpQueryInfo`, `InternetReadFile`,
//! `InternetQueryDataAvailable`, `InternetOpenUrl`, `InternetCrackUrl`,
//! `InternetCloseHandle` and the options — over OTW's client
//! (`win32::inet`). The connection state and the proxy settings programs
//! read (Firefox's system proxy service) are the user's, in
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`.
//!
//! Every handle works synchronously: a call that waits for the network
//! returns once it is done (with the program's other threads going on
//! meanwhile), also on a session opened with INTERNET_FLAG_ASYNC, which
//! Windows allows. The status callback is kept, not called.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::Duration;

use super::{fail, win32};
use crate::win32::inet::client::{self, Proxy, Settings};
use crate::win32::inet::handles::{self, Answer, Connect, Entry, Item, Request, Session, Stage};
use crate::win32::inet::handshake;
use crate::win32::inet::http::{self, Headers};
use crate::win32::inet::tls::Lenience;
use crate::win32::inet::url::{self, HttpUrl};
use crate::win32::inet::errors;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

pub mod alert;
mod canon;
#[cfg(test)]
mod canon_tests;
mod credentials;
pub mod dialog;
mod remember;
#[cfg(test)]
mod high_tests;

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_INTERNET_INCORRECT_HANDLE_TYPE: u32 = errors::INCORRECT_HANDLE_TYPE;

/// INTERNET_FLAG_*.
const FLAG_SECURE: u32 = 0x0080_0000;
const FLAG_NO_AUTO_REDIRECT: u32 = 0x0020_0000;
const FLAG_PRAGMA_NOCACHE: u32 = 0x100;
/// INTERNET_FLAG_RELOAD.
const FLAG_RELOAD: u32 = 0x8000_0000;
/// INTERNET_OPTION_*.
const OPTION_CALLBACK: u32 = 1;
const OPTION_CONNECT_TIMEOUT: u32 = 2;
const OPTION_SEND_TIMEOUT: u32 = 5;
const OPTION_RECEIVE_TIMEOUT: u32 = 6;
const OPTION_DATA_SEND_TIMEOUT: u32 = 7;
const OPTION_DATA_RECEIVE_TIMEOUT: u32 = 8;
const OPTION_HANDLE_TYPE: u32 = 9;
const OPTION_READ_BUFFER_SIZE: u32 = 12;
const OPTION_WRITE_BUFFER_SIZE: u32 = 13;
const OPTION_PARENT_HANDLE: u32 = 21;
const OPTION_REQUEST_FLAGS: u32 = 23;
const OPTION_SECURITY_FLAGS: u32 = 31;
const OPTION_URL: u32 = 34;
const OPTION_PROXY: u32 = 38;
const OPTION_VERSION: u32 = 40;
const OPTION_USER_AGENT: u32 = 41;
const OPTION_CONTEXT_VALUE: u32 = 45;
const OPTION_CONNECTED_STATE: u32 = 50;
const OPTION_PER_CONNECTION: u32 = 75;
const OPTION_USERNAME: u32 = 28;
const OPTION_PASSWORD: u32 = 29;
const OPTION_PROXY_USERNAME: u32 = 43;
const OPTION_PROXY_PASSWORD: u32 = 44;
/// HTTP_QUERY_FLAG_*.
const QUERY_FLAG_REQUEST_HEADERS: u32 = 0x8000_0000;
const QUERY_FLAG_SYSTEMTIME: u32 = 0x4000_0000;
const QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
const QUERY_FLAG_NUMBER64: u32 = 0x0800_0000;

pub use crate::win32::netcfg::proxy::ProxySettings;

/// An INTERNET_PER_CONN_OPTION's value.
#[derive(Debug, PartialEq, Eq)]
pub enum OptionValue {
    Number(u32),
    Text(Option<String>),
    Time(u64),
}

/// A per-connection option (INTERNET_PER_CONN_*), or None for one that is
/// not.
pub fn per_connection(settings: &ProxySettings, option: u32) -> Option<OptionValue> {
    Some(match option {
        1 | 10 => OptionValue::Number(settings.flags()), // FLAGS, FLAGS_UI
        2 => OptionValue::Text(settings.server.clone()),
        3 => OptionValue::Text(settings.bypass.clone()),
        4 => OptionValue::Text(settings.autoconfig.clone()),
        5 => OptionValue::Number(settings.autodiscovery_flags()), // AUTODISCOVERY_FLAGS
        6 => OptionValue::Text(None), // AUTOCONFIG_SECONDARY_URL
        7 => OptionValue::Number(0),  // AUTOCONFIG_RELOAD_DELAY_MINS
        8 => OptionValue::Time(0),    // AUTOCONFIG_LAST_DETECT_TIME
        9 => OptionValue::Text(None), // AUTOCONFIG_LAST_DETECT_URL
        _ => return None,
    })
}

/// The functions, for the 32-bit programs' list (`NT6_FOR_32_BIT`).
pub const FUNCTIONS: &[&str] = &[
    "InternetOpenW",
    "InternetOpenA",
    "InternetConnectW",
    "InternetConnectA",
    "HttpOpenRequestW",
    "HttpOpenRequestA",
    "HttpSendRequestW",
    "HttpSendRequestA",
    "HttpSendRequestExW",
    "HttpSendRequestExA",
    "HttpEndRequestW",
    "HttpEndRequestA",
    "InternetWriteFile",
    "HttpQueryInfoW",
    "HttpQueryInfoA",
    "HttpAddRequestHeadersW",
    "HttpAddRequestHeadersA",
    "InternetReadFile",
    "InternetReadFileExW",
    "InternetReadFileExA",
    "InternetQueryDataAvailable",
    "InternetCloseHandle",
    "InternetSetOptionW",
    "InternetSetOptionA",
    "InternetQueryOptionW",
    "InternetQueryOptionA",
    "InternetOpenUrlW",
    "InternetOpenUrlA",
    "InternetCrackUrlW",
    "InternetCrackUrlA",
    "InternetCanonicalizeUrlW",
    "InternetCanonicalizeUrlA",
    "InternetCombineUrlW",
    "InternetCombineUrlA",
    "InternetSetStatusCallback",
    "InternetSetStatusCallbackW",
    "InternetSetStatusCallbackA",
    "InternetGetLastResponseInfoW",
    "InternetGetLastResponseInfoA",
    "InternetAttemptConnect",
    "InternetCheckConnectionW",
    "InternetCheckConnectionA",
    "InternetGetConnectedState",
    "InternetGetConnectedStateExW",
    "InternetGetConnectedStateExA",
    "InternetErrorDlg",
];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "InternetCloseHandle" | "InternetAttemptConnect" => 1,
        "InternetGetConnectedState" | "InternetSetStatusCallback" | "InternetSetStatusCallbackW" | "InternetSetStatusCallbackA" => 2,
        "InternetGetLastResponseInfoW" | "InternetGetLastResponseInfoA" | "InternetCheckConnectionW" | "InternetCheckConnectionA" => 3,
        "InternetQueryOptionW" | "InternetQueryOptionA" | "InternetGetConnectedStateExW" | "InternetGetConnectedStateExA" | "HttpAddRequestHeadersW"
        | "HttpAddRequestHeadersA" | "InternetReadFile" | "InternetQueryDataAvailable" | "InternetSetOptionW" | "InternetSetOptionA"
        | "InternetWriteFile" | "HttpEndRequestW" | "HttpEndRequestA" | "InternetReadFileExW" | "InternetReadFileExA" | "InternetCrackUrlW"
        | "InternetCrackUrlA" | "InternetCanonicalizeUrlW" | "InternetCanonicalizeUrlA" => 4,
        "InternetOpenW" | "InternetOpenA" | "HttpSendRequestW" | "HttpSendRequestA" | "HttpQueryInfoW" | "HttpQueryInfoA" | "HttpSendRequestExW"
        | "HttpSendRequestExA" | "InternetErrorDlg" | "InternetCombineUrlW" | "InternetCombineUrlA" => 5,
        "InternetOpenUrlW" | "InternetOpenUrlA" => 6,
        "InternetConnectW" | "InternetConnectA" | "HttpOpenRequestW" | "HttpOpenRequestA" => 8,
        _ => return None,
    })
}

/// Whether the machine has a network connection: an address of its own
/// to reach the internet from.
fn connected() -> bool {
    crate::win32::winsock::local_ipv4().is_some()
}

/// Text of `length` units (or up to its NUL when the length is 0 or -1).
/// (`va` whole: a 64-bit program's may be above 4 GiB, #2028.)
fn read_counted(memory: &mut dyn GuestMemory, va: u64, length: u32, wide: bool) -> String {
    if va == 0 {
        return String::new();
    }
    if length == 0 || length == u32::MAX {
        return super::read_text_at(memory, va, wide);
    }
    let length = length.min(1 << 20) as usize;
    if wide {
        let bytes = memory.read_bytes_at(va, length * 2).unwrap_or_default();
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        String::from_utf16_lossy(&units)
    } else {
        let bytes = memory.read_bytes_at(va, length).unwrap_or_default();
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }
}

fn with_handles<R>(ctx: &ApiContext, f: impl FnOnce(&mut handles::Handles) -> R) -> R {
    f(ctx.shared.borrow_mut().ext.get_mut::<handles::Handles>())
}

fn program(ctx: &ApiContext) -> String {
    let shared = ctx.shared.borrow();
    if !shared.program_path.is_empty() {
        return crate::win32::unicode::ansi_to_string(&shared.program_path);
    }
    drop(shared);
    ctx.modules.borrow().first().map(|m| m.name.clone()).unwrap_or_default()
}

/// A timeout option in milliseconds as a duration (0 and -1: a long
/// wait rather than none at all).
fn timeout(value: Option<u32>, default: Duration) -> Duration {
    match value {
        None => default,
        Some(0) | Some(u32::MAX) => Duration::from_secs(600),
        Some(ms) => Duration::from_millis(u64::from(ms)),
    }
}

/// What a request's connection is made with.
fn settings(handles: &handles::Handles, handle: u32, request: &Request) -> Settings {
    let (proxy, agent) = match handles.get(request.session).map(|e| &e.item) {
        Some(Item::Session(session)) => (session.proxy.clone(), (!session.agent.is_empty()).then(|| session.agent.clone())),
        _ => (Proxy::Direct, None),
    };
    let security = handles.option(handle, OPTION_SECURITY_FLAGS).unwrap_or(0);
    Settings {
        proxy,
        connect_timeout: timeout(handles.option(handle, OPTION_CONNECT_TIMEOUT), client::CONNECT_TIMEOUT),
        receive_timeout: timeout(
            handles.option(handle, OPTION_RECEIVE_TIMEOUT).or_else(|| handles.option(handle, OPTION_DATA_RECEIVE_TIMEOUT)),
            client::RECEIVE_TIMEOUT,
        ),
        lenience: Lenience::from_flags(security, request.flags),
        program: String::new(),
        follow_redirects: request.flags & FLAG_NO_AUTO_REDIRECT == 0,
        proxy_authorization: None,
        // WinINet's CONNECT (#1023): measured with INTERNET_FLAG_RELOAD,
        // whose requests through a proxy say `Pragma: no-cache`.
        connect: client::ConnectStyle::WinInet { user_agent: agent, no_cache: request.flags & (FLAG_RELOAD | FLAG_PRAGMA_NOCACHE) != 0 },
    }
}

/// Send request `handle` with `extra` headers and `body`; FALSE with the
/// error when it could not be.
fn send(ctx: &ApiContext, handle: u32, extra: &str, body: Vec<u8>) -> u64 {
    let prepared = with_handles(ctx, |handles| {
        let Some(entry) = handles.get(handle) else {
            return Err(ERROR_INVALID_HANDLE);
        };
        let Item::Request(request) = &entry.item else {
            return Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE);
        };
        if matches!(request.stage, Stage::Busy) {
            return Err(errors::INCORRECT_HANDLE_STATE);
        }
        let mut headers = request.headers.clone();
        if !extra.is_empty() {
            headers.add_lines(extra, http::ADD).map_err(|_| ERROR_INVALID_PARAMETER)?;
        }
        let settings = settings(handles, handle, request);
        let outgoing = client::Request { verb: request.verb.clone(), url: request.url.clone(), version: request.version.clone(), headers, body };
        // The answer the request got before: sent again after its 401 or
        // 407, it answers that challenge at once (#1005).
        let last = match &request.stage {
            Stage::Answered(answer) => Some((answer.head.status, handshake::challenges_of(&answer.head))),
            _ => None,
        };
        let proxy_given = (!request.proxy_user.is_empty()).then(|| handshake::Credentials { user: request.proxy_user.clone(), password: request.proxy_password.clone(), scheme: None });
        Ok((outgoing, settings, last, proxy_given))
    });
    let (outgoing, mut settings, last, proxy_given) = match prepared {
        Ok(prepared) => prepared,
        Err(code) => return fail(ctx, code),
    };
    settings.program = program(ctx);
    set_stage(ctx, handle, Stage::Busy);
    if std::env::var_os("OTW_TRACE_NET").is_some() {
        eprintln!("[wininet] {} {}", outgoing.verb, outgoing.url.text());
    }
    // The connection's name and password (InternetConnect's, or
    // INTERNET_OPTION_USERNAME and _PASSWORD) answer a server's challenge
    // by themselves, as WinHTTP's options do (measured with NTLM, #651);
    // the proxy's, those kept for the process and the logged-on user's
    // as `credentials` says (#1005).
    let local = crate::win32::netcfg::host_name();
    let logged_on = crate::win32::nt6::winhttp_requests::auth::logged_on_identity(ctx, &local);
    let single_host = crate::win32::nt6::winhttp_requests::auth::single_host(ctx);
    let kept = ctx.shared.borrow().ext.find::<credentials::Kept>().cloned().unwrap_or_default();
    let token = ctx.shared.borrow().token.clone();
    let url = outgoing.url.clone();
    let sent_url = outgoing.url.clone();
    let result = crate::win32::slow::blocking(ctx, move || {
        let challenged = |status: u16| last.as_ref().filter(|(s, _)| *s == status).map(|(_, c)| c.clone());
        let server_given = credentials::Given {
            credentials: (!url.user.is_empty()).then(|| handshake::Credentials { user: url.user.clone(), password: url.password.clone(), scheme: None }),
            last_challenges: challenged(401),
            host: url.host.clone(),
        };
        let mut server = credentials::side(server_given, kept.server(&url.host, url.port, &url.object), logged_on.clone(), false, &local);
        server.single_host = single_host.clone();
        let proxy_at = if matches!(settings.proxy, Proxy::Direct) { None } else { settings.proxy.for_url(&url) };
        let proxy_key = proxy_at.as_ref().map(|(host, port)| format!("{host}:{port}"));
        let proxy = match &proxy_at {
            Some((host, _)) => {
                let given = credentials::Given { credentials: proxy_given, last_challenges: challenged(407), host: host.clone() };
                // Kept for the process, else remembered by the user
                // (#1022: answers the 407, not sent at once).
                let kept = kept.proxy(proxy_key.as_deref().unwrap_or("")).or_else(|| remember::proxy(&token, host));
                handshake::Side { single_host, ..credentials::side(given, kept, logged_on, true, &local) }
            }
            None => handshake::Side::default(),
        };
        handshake::exchange_used(outgoing, settings, &server, &proxy).map(|(response, used)| (response, used, server.credentials, proxy.credentials, proxy_key))
    });
    match result {
        Ok((response, used, server_credentials, proxy_credentials, proxy_key)) => {
            // Credentials that worked are kept for the process (measured).
            let status = response.head.status;
            {
                let mut shared = ctx.shared.borrow_mut();
                let kept = shared.ext.get_mut::<credentials::Kept>();
                if let (Some(scheme), Some(credentials), true) = (used.server, &server_credentials, status != 401) {
                    kept.keep_server(&sent_url.host, sent_url.port, &sent_url.object, credentials, scheme);
                }
                if let (Some(scheme), Some(credentials), Some(key), true) = (used.proxy, &proxy_credentials, &proxy_key, status != 407) {
                    kept.keep_proxy(key, credentials, scheme);
                }
            }
            if std::env::var_os("OTW_TRACE_NET").is_some() {
                eprintln!("[wininet] {} from {}", response.head.status, response.url.text());
            }
            let answer = Box::new(Answer { head: response.head, url: response.url, body: response.body });
            if !set_stage(ctx, handle, Stage::Answered(answer)) {
                return fail(ctx, errors::OPERATION_CANCELLED);
            }
            1
        }
        Err(code) => {
            if std::env::var_os("OTW_TRACE_NET").is_some() {
                eprintln!("[wininet] failed: {code}");
            }
            set_stage(ctx, handle, Stage::Opened);
            fail(ctx, code)
        }
    }
}

/// InternetErrorDlg for `request`'s answer and `error`: the
/// credentials typed in go in the request's (server's or proxy's) name
/// and password; going on past a certificate's problem adds its
/// SECURITY_FLAG_IGNORE_ flag to the request's (`dialog::alert`, #1021).
fn error_dialog(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, handle: u32, error: u32, flags: u32) -> u32 {
    let found = with_handles(ctx, |handles| match handles.get(handle).map(|e| &e.item) {
        Some(Item::Request(request)) => {
            let head = match &request.stage {
                Stage::Answered(answer) => Some(answer.head.clone()),
                _ => None,
            };
            Some((head, request.url.clone(), request.session))
        }
        _ => None,
    });
    // A handle that is no request's (a NULL one is measured: `alert`).
    if handle != 0 && found.is_none() {
        return ERROR_INVALID_HANDLE;
    }
    let decision = dialog::decide(hwnd, found.is_some(), found.as_ref().and_then(|(head, ..)| head.as_ref().map(|h| h.status)), error, flags);
    let proxy = match decision {
        dialog::Decision::Return(code) => return code,
        dialog::Decision::Alert(error) => {
            let result = alert::show(ctx, memory, hwnd, error);
            let ignore = alert::ignore_flag(error);
            if result == 0 && ignore != 0 && flags & alert::FLAGS_CHANGE_OPTIONS != 0 {
                with_handles(ctx, |handles| {
                    if let Some(entry) = handles.get_mut(handle).filter(|e| matches!(&e.item, Item::Request(r) if r.url.secure)) {
                        *entry.options.entry(OPTION_SECURITY_FLAGS).or_insert(0) |= ignore;
                    }
                });
            }
            return result;
        }
        dialog::Decision::Ask { proxy } => proxy,
    };
    let Some((head, url, session)) = found else { return ERROR_INVALID_HANDLE };
    let head = head.unwrap_or_default();
    let port = url.port;
    let challenges = handshake::challenges_of(&head);
    let realm = |scheme: u32| challenges.iter().find(|c| handshake::scheme_of(c) == scheme).map(|c| c.param("realm").unwrap_or("").to_string());
    let kind = if let Some(realm) = realm(handshake::SCHEME_BASIC) {
        dialog::Kind::Basic { realm, plain: !url.secure || proxy }
    } else if let Some(realm) = realm(handshake::SCHEME_DIGEST) {
        dialog::Kind::Digest { realm }
    } else {
        dialog::Kind::Other
    };
    // The proxy's name: the one the request went through.
    let host = if proxy {
        let proxy_setting = with_handles(ctx, |handles| match handles.get(session).map(|e| &e.item) {
            Some(Item::Session(session)) => session.proxy.clone(),
            _ => Proxy::Direct,
        });
        crate::win32::slow::blocking(ctx, move || proxy_setting.for_url(&url).map(|(host, _)| host)).unwrap_or_default()
    } else {
        url.host.clone()
    };
    let name = program(ctx);
    let file = name.rsplit(['\\', '/']).next().unwrap_or(&name);
    let program_name = file.rsplit_once('.').map_or(file, |(stem, _)| stem).to_string();
    // What the Remember box keeps, and what it kept before (#1022).
    let asker = match (&kind, proxy) {
        (_, true) => remember::Asker::Proxy { host: &host },
        (dialog::Kind::Basic { realm, .. } | dialog::Kind::Digest { realm }, false) => remember::Asker::Server { host: &host, port, realm: Some(realm) },
        (dialog::Kind::Other, false) => remember::Asker::Server { host: &host, port, realm: None },
    };
    let token = ctx.shared.borrow().token.clone();
    let (user, password, remembered) = remember::filled_in(&token, &asker).unwrap_or_default();
    let prompt = dialog::Prompt { program: program_name, host: host.clone(), kind: kind.clone(), remember: proxy || remembered, user, password };
    let Some(answer) = dialog::ask(ctx, memory, hwnd, &prompt) else { return 0 };
    remember::keep(&token, &asker, &answer.user, &answer.password, answer.remember);
    let dialog::Answer { user, password, .. } = answer;
    with_handles(ctx, |handles| {
        if let Some(Item::Request(request)) = handles.get_mut(handle).map(|e| &mut e.item) {
            if proxy {
                request.proxy_user = user;
                request.proxy_password = password;
            } else {
                request.url.user = user;
                request.url.password = password;
            }
        }
    });
    dialog::ERROR_INTERNET_FORCE_RETRY
}

/// Whether `hwnd` is InternetErrorDlg's dialog; its OK and Cancel end it.
pub fn dialog_command(ctx: &ApiContext, hwnd: u32, id: u32, code: u32) -> bool {
    if alert::is_alert(ctx, hwnd) {
        alert::command(ctx, hwnd, id, code);
        return true;
    }
    if !dialog::is_credentials_dialog(ctx, hwnd) {
        return false;
    }
    dialog::command(ctx, hwnd, id, code);
    true
}

/// Put a request in `stage`; false when it was closed meanwhile.
fn set_stage(ctx: &ApiContext, handle: u32, stage: Stage) -> bool {
    with_handles(ctx, |handles| match handles.get_mut(handle).map(|e| &mut e.item) {
        Some(Item::Request(request)) => {
            request.stage = stage;
            true
        }
        _ => false,
    })
}

/// Take a request's answer out, to read its body without the lock.
fn take_answer(ctx: &ApiContext, handle: u32) -> Result<Box<Answer>, u32> {
    with_handles(ctx, |handles| {
        let Some(entry) = handles.get_mut(handle) else {
            return Err(ERROR_INVALID_HANDLE);
        };
        let Item::Request(request) = &mut entry.item else {
            return Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE);
        };
        match core::mem::replace(&mut request.stage, Stage::Busy) {
            Stage::Answered(answer) => Ok(answer),
            other => {
                request.stage = other;
                Err(errors::INCORRECT_HANDLE_STATE)
            }
        }
    })
}

/// The most `read_body` reads in one call.
const READ_LARGEST: usize = 1 << 20;

/// Read up to `count` bytes of a request's body (waiting for them, but not
/// past its end).
fn read_body(ctx: &ApiContext, handle: u32, count: usize) -> Result<Vec<u8>, u32> {
    let mut answer = take_answer(ctx, handle)?;
    // At most a megabyte a call: the count is the program's buffer, which
    // may be gigabytes (or garbage), and WinINet returns fewer bytes than
    // asked for; programs read until it returns none (#348).
    let out = vec![0u8; count.min(READ_LARGEST)];
    let count = out.len();
    let (mut answer, result, mut out) = if answer.body.buffered() >= count || answer.body.ended() {
        let mut out = out;
        let taken = answer.body.take(&mut out);
        (answer, Ok(taken), out)
    } else {
        crate::win32::slow::blocking(ctx, move || {
            let mut out = out;
            let result = answer.body.read(&mut out);
            (answer, result, out)
        })
    };
    if result.is_err() {
        // The connection failed: nothing more comes.
        answer.body = client::Body::complete(&[]);
    }
    if !set_stage(ctx, handle, Stage::Answered(answer)) {
        return Err(errors::OPERATION_CANCELLED);
    }
    out.truncate(result?);
    Ok(out)
}

/// How many bytes can be read from a request's body without waiting
/// (waiting for some when there are none yet).
fn available(ctx: &ApiContext, handle: u32) -> Result<usize, u32> {
    let mut answer = take_answer(ctx, handle)?;
    let (answer, result) = if answer.body.buffered() > 0 || answer.body.ended() {
        let count = answer.body.buffered();
        (answer, Ok(count))
    } else {
        crate::win32::slow::blocking(ctx, move || {
            let result = answer.body.available();
            (answer, result)
        })
    };
    if !set_stage(ctx, handle, Stage::Answered(answer)) {
        return Err(errors::OPERATION_CANCELLED);
    }
    result
}

/// Open a request (HttpOpenRequest, or InternetOpenUrl's own).
fn open_request(ctx: &ApiContext, connect: Option<u32>, session: u32, verb: &str, url: HttpUrl, version: &str, headers: Headers, flags: u32, context: u64) -> u32 {
    // The connect handle's proxy credentials are the request's
    // (measured: queried on the request, #1005).
    let (proxy_user, proxy_password) = with_handles(ctx, |handles| match connect.and_then(|c| handles.get(c)).map(|e| &e.item) {
        Some(Item::Connect(c)) => (c.proxy_user.clone(), c.proxy_password.clone()),
        _ => (String::new(), String::new()),
    });
    let request = Request {
        connect,
        session,
        verb: if verb.is_empty() { "GET".into() } else { verb.to_string() },
        url,
        version: if version.is_empty() { "HTTP/1.1".into() } else { version.to_string() },
        headers,
        flags,
        stage: Stage::Opened,
        proxy_user,
        proxy_password,
    };
    with_handles(ctx, |handles| handles.add(Item::Request(request), context))
}

/// The headers WinINet adds to every request of a session.
fn session_headers(handles: &handles::Handles, session: u32, flags: u32) -> Headers {
    let mut headers = Headers::default();
    if let Some(Item::Session(session)) = handles.get(session).map(|e| &e.item) {
        if !session.agent.is_empty() {
            headers.set("User-Agent", &session.agent);
        }
    }
    if flags & FLAG_PRAGMA_NOCACHE != 0 {
        headers.set("Pragma", "no-cache");
    }
    headers
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    // (Values by `p`; a 64-bit program's pointers whole, `a`; its
    // HINTERNETs whole too, `h`: one above 4 GiB is none of OTW's,
    // `handles::handle_arg`, #2028.)
    let p = |i: usize| a[i] as u32;
    let h = |i: usize| handles::handle_arg(a[i]);
    let wide = name.ends_with('W');
    Some(match name {
        // (&flags, name, name length, reserved): whether the internet is
        // reached, as the internet check found (#577); the connection is
        // INTERNET_CONNECTION_LAN 2 on a network, INTERNET_CONNECTION_OFFLINE
        // 0x20 without one.
        "InternetGetConnectedState" | "InternetGetConnectedStateExW" | "InternetGetConnectedStateExA" => {
            let status = crate::win32::netcfg::status::now();
            let online = status.internet();
            if a[0] != 0 {
                let _ = memory.write_u32_at(a[0], if status.on_network { 2 } else { 0x20 });
            }
            if name != "InternetGetConnectedState" && a[1] != 0 && p(2) != 0 {
                let text = "LAN Connection";
                let room = p(2).saturating_sub(1).min(super::text_units(text, wide)) as usize;
                let truncated: String = text.chars().take(room).collect();
                super::write_text_at(memory, a[1], &truncated, wide);
            }
            u64::from(online)
        }
        "InternetAttemptConnect" => 0,
        // (url, flags, reserved): whether the server can be reached; the
        // machine's connection is what is looked at.
        "InternetCheckConnectionW" | "InternetCheckConnectionA" => {
            if crate::win32::netcfg::status::now().internet() {
                1
            } else {
                fail(ctx, errors::CANNOT_CONNECT)
            }
        }
        // (&error, buffer, &length): FTP's and Gopher's last answer; HTTP
        // has none.
        "InternetGetLastResponseInfoW" | "InternetGetLastResponseInfoA" => {
            if a[0] != 0 {
                let _ = memory.write_u32_at(a[0], 0);
            }
            if a[1] != 0 && a[2] != 0 && memory.read_u32_at(a[2]).unwrap_or(0) > 0 {
                super::write_text_at(memory, a[1], "", wide);
            }
            if a[2] != 0 {
                let _ = memory.write_u32_at(a[2], 0);
            }
            1
        }
        // (agent, access type, proxy, bypass, flags)
        "InternetOpenW" | "InternetOpenA" => {
            let agent = super::read_text_at(memory, a[0], wide);
            let proxy = match p(1) {
                // INTERNET_OPEN_TYPE_PROXY: the proxy named.
                3 => {
                    let list = super::read_text_at(memory, a[2], wide);
                    let bypass = super::read_text_at(memory, a[3], wide);
                    if list.is_empty() { Proxy::Direct } else { Proxy::Named { list, bypass } }
                }
                // DIRECT.
                1 => Proxy::Direct,
                // PRECONFIG (with the user's script), and
                // PRECONFIG_WITH_NO_AUTOPROXY: the user's.
                0 | 4 => Proxy::preconfigured(p(1) == 0),
                _ => return Some(fail(ctx, ERROR_INVALID_PARAMETER)),
            };
            let session = Session { agent, proxy, flags: p(4), callback: 0 };
            with_handles(ctx, |handles| handles.add(Item::Session(session), 0)) as u64
        }
        // (session, server, port, user, password, service, flags, context)
        "InternetConnectW" | "InternetConnectA" => {
            let session = h(0);
            match with_handles(ctx, |h| h.get(session).map(|e| e.item.kind())) {
                None => return Some(fail(ctx, ERROR_INVALID_HANDLE)),
                Some(handles::TYPE_INTERNET) => {}
                Some(_) => return Some(fail(ctx, ERROR_INTERNET_INCORRECT_HANDLE_TYPE)),
            }
            // INTERNET_SERVICE_HTTP 3 only (FTP 1 and Gopher 2 are gone
            // from Windows too).
            if p(5) != 3 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let host = super::read_text_at(memory, a[1], wide);
            if host.is_empty() {
                return Some(fail(ctx, errors::INVALID_URL));
            }
            let connect = Connect {
                session,
                host,
                port: p(2) as u16,
                user: super::read_text_at(memory, a[3], wide),
                password: super::read_text_at(memory, a[4], wide),
                proxy_user: String::new(),
                proxy_password: String::new(),
                flags: p(6),
            };
            with_handles(ctx, |handles| handles.add(Item::Connect(connect), a[7])) as u64
        }
        // (connection, verb, object, version, referrer, accept types,
        // flags, context)
        "HttpOpenRequestW" | "HttpOpenRequestA" => {
            let handle = h(0);
            let found = with_handles(ctx, |handles| match handles.get(handle).map(|e| &e.item) {
                Some(Item::Connect(c)) => Ok((c.session, c.host.clone(), c.port, c.user.clone(), c.password.clone(), c.flags)),
                Some(_) => Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            });
            let (session, host, port, user, password, connect_flags) = match found {
                Ok(found) => found,
                Err(code) => return Some(fail(ctx, code)),
            };
            let verb = super::read_text_at(memory, a[1], wide);
            let mut object = super::read_text_at(memory, a[2], wide);
            if object.is_empty() {
                object = "/".into();
            } else if !object.starts_with('/') && !object.contains("://") {
                object.insert(0, '/');
            }
            let version = super::read_text_at(memory, a[3], wide);
            let referrer = super::read_text_at(memory, a[4], wide);
            let mut accept = Vec::new();
            if a[5] != 0 {
                // (The accept types' array and its strings whole.)
                let size = u64::from(memory.ptr_size());
                for i in 0..64 {
                    let item = memory.read_ptr_at(a[5] + i * size).unwrap_or(0);
                    if item == 0 {
                        break;
                    }
                    accept.push(super::read_text_at(memory, item, wide));
                }
            }
            let flags = p(6) | connect_flags;
            let secure = flags & FLAG_SECURE != 0;
            let port = if port == 0 { if secure { 443 } else { 80 } } else { port };
            let url = HttpUrl { secure, host, port, user, password, object: url::escape_spaces(&object) };
            let mut headers = with_handles(ctx, |handles| session_headers(handles, session, flags));
            if !accept.is_empty() {
                headers.set("Accept", &accept.join(", "));
            }
            if !referrer.is_empty() {
                headers.set("Referer", &referrer);
            }
            open_request(ctx, Some(handle), session, &verb, url, &version, headers, flags, a[7]) as u64
        }
        // (request, headers, length, modifiers)
        "HttpAddRequestHeadersW" | "HttpAddRequestHeadersA" => {
            let text = read_counted(memory, a[1], p(2), wide);
            let handle = h(0);
            let result = with_handles(ctx, |handles| match handles.get_mut(handle).map(|e| &mut e.item) {
                Some(Item::Request(request)) => request.headers.add_lines(&text, p(3)).map_err(|e| match e {
                    http::HeaderError::Exists => errors::HEADER_ALREADY_EXISTS,
                    http::HeaderError::NotFound => errors::HEADER_NOT_FOUND,
                    http::HeaderError::Invalid => ERROR_INVALID_PARAMETER,
                }),
                Some(_) => Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            });
            match result {
                Ok(()) => 1,
                Err(code) => fail(ctx, code),
            }
        }
        // (request, headers, length, optional data, its length)
        "HttpSendRequestW" | "HttpSendRequestA" => {
            let extra = read_counted(memory, a[1], p(2), wide);
            let body = if a[3] != 0 && p(4) != 0 { memory.read_bytes_at(a[3], p(4).min(64 << 20) as usize).unwrap_or_default() } else { Vec::new() };
            send(ctx, h(0), &extra, body)
        }
        // (request, INTERNET_BUFFERS in, out, flags, context): the body
        // follows (InternetWriteFile), and HttpEndRequest sends it all.
        "HttpSendRequestExW" | "HttpSendRequestExA" => {
            let handle = h(0);
            let (mut extra, mut first) = (String::new(), Vec::new());
            if a[1] != 0 {
                // INTERNET_BUFFERS (dwStructSize, Next, lpcszHeader,
                // dwHeadersLength, dwHeadersTotal, lpvBuffer,
                // dwBufferLength, ...): its pointers whole.
                let (buffers, size) = (a[1], u64::from(memory.ptr_size()));
                let header = memory.read_ptr_at(buffers + 2 * size).unwrap_or(0);
                let header_length = memory.read_u32_at(buffers + 3 * size).unwrap_or(0);
                extra = read_counted(memory, header, header_length, wide);
                let buffer = memory.read_ptr_at(buffers + 3 * size + 8).unwrap_or(0);
                let length = memory.read_u32_at(buffers + 4 * size + 8).unwrap_or(0);
                if buffer != 0 && length != 0 {
                    first = memory.read_bytes_at(buffer, length.min(64 << 20) as usize).unwrap_or_default();
                }
            }
            let result = with_handles(ctx, |handles| match handles.get_mut(handle).map(|e| &mut e.item) {
                Some(Item::Request(request)) => {
                    if !extra.is_empty() {
                        let _ = request.headers.add_lines(&extra, http::ADD);
                    }
                    request.stage = Stage::Writing(first);
                    Ok(())
                }
                Some(_) => Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            });
            match result {
                Ok(()) => 1,
                Err(code) => fail(ctx, code),
            }
        }
        // (request, buffer, count, &written)
        "InternetWriteFile" => {
            let data = memory.read_bytes_at(a[1], p(2).min(64 << 20) as usize).unwrap_or_default();
            let handle = h(0);
            let result = with_handles(ctx, |handles| match handles.get_mut(handle).map(|e| &mut e.item) {
                Some(Item::Request(Request { stage: Stage::Writing(body), .. })) => {
                    body.extend_from_slice(&data);
                    Ok(())
                }
                Some(Item::Request(_)) => Err(errors::INCORRECT_HANDLE_STATE),
                Some(_) => Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            });
            match result {
                Ok(()) => {
                    if a[3] != 0 {
                        let _ = memory.write_u32_at(a[3], data.len() as u32);
                    }
                    1
                }
                Err(code) => fail(ctx, code),
            }
        }
        // (request, buffers out, flags, context)
        "HttpEndRequestW" | "HttpEndRequestA" => {
            let handle = h(0);
            let body = with_handles(ctx, |handles| match handles.get_mut(handle).map(|e| &mut e.item) {
                Some(Item::Request(request)) => match core::mem::replace(&mut request.stage, Stage::Opened) {
                    Stage::Writing(body) => Ok(body),
                    other => {
                        request.stage = other;
                        Err(errors::INCORRECT_HANDLE_STATE)
                    }
                },
                Some(_) => Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            });
            match body {
                Ok(body) => send(ctx, handle, "", body),
                Err(code) => fail(ctx, code),
            }
        }
        // (session, url, headers, length, flags, context)
        "InternetOpenUrlW" | "InternetOpenUrlA" => {
            let session = h(0);
            let agent_headers = with_handles(ctx, |handles| match handles.get(session).map(|e| e.item.kind()) {
                Some(handles::TYPE_INTERNET) => Ok(session_headers(handles, session, p(4))),
                Some(_) => Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            });
            let mut headers = match agent_headers {
                Ok(headers) => headers,
                Err(code) => return Some(fail(ctx, code)),
            };
            let text = super::read_text_at(memory, a[1], wide);
            let url = match HttpUrl::parse(&text) {
                Ok(url) => url,
                Err(url::SCHEME_UNKNOWN) => return Some(fail(ctx, errors::INVALID_URL)),
                Err(_) => return Some(fail(ctx, errors::UNRECOGNIZED_SCHEME)),
            };
            let extra = read_counted(memory, a[2], p(3), wide);
            if headers.add_lines(&extra, http::ADD).is_err() {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let handle = open_request(ctx, None, session, "GET", url, "", headers, p(4), a[5]);
            if send(ctx, handle, "", Vec::new()) == 0 {
                let error = ctx.shared.borrow().last_error;
                with_handles(ctx, |handles| handles.close(handle));
                return Some(fail(ctx, error));
            }
            handle as u64
        }
        // (request, buffer, count, &read)
        "InternetReadFile" => {
            if a[3] != 0 {
                let _ = memory.write_u32_at(a[3], 0);
            }
            match read_body(ctx, h(0), p(2) as usize) {
                Ok(bytes) => {
                    if !bytes.is_empty() && memory.write_bytes_at(a[1], &bytes).is_none() {
                        return Some(fail(ctx, ERROR_INVALID_PARAMETER));
                    }
                    if a[3] != 0 {
                        let _ = memory.write_u32_at(a[3], bytes.len() as u32);
                    }
                    1
                }
                Err(code) => fail(ctx, code),
            }
        }
        // (request, INTERNET_BUFFERS, flags, context): the buffer's length
        // in, what was read out.
        "InternetReadFileExW" | "InternetReadFileExA" => {
            let size = u64::from(memory.ptr_size());
            let buffer_at = a[1] + 3 * size + 8;
            let length_at = a[1] + 4 * size + 8;
            let buffer = memory.read_ptr_at(buffer_at).unwrap_or(0);
            let length = memory.read_u32_at(length_at).unwrap_or(0);
            match read_body(ctx, h(0), length as usize) {
                Ok(bytes) => {
                    let _ = memory.write_bytes_at(buffer, &bytes);
                    let _ = memory.write_u32_at(length_at, bytes.len() as u32);
                    1
                }
                Err(code) => fail(ctx, code),
            }
        }
        // (request, &available, flags, context)
        "InternetQueryDataAvailable" => match available(ctx, h(0)) {
            Ok(count) => {
                if a[1] != 0 {
                    let _ = memory.write_u32_at(a[1], count as u32);
                }
                1
            }
            Err(code) => fail(ctx, code),
        },
        // (request, info level and flags, buffer, &length, &index)
        "HttpQueryInfoW" | "HttpQueryInfoA" => match query_info(ctx, memory, h(0), p(1), a[2], a[3], a[4], wide) {
            Ok(()) => 1,
            Err(code) => fail(ctx, code),
        },
        // (window, request, error, flags, &data): the credential dialog
        // for a 401 or a 407 (#1005; `dialog`).
        "InternetErrorDlg" => error_dialog(ctx, memory, p(0), h(1), p(2), p(3)) as u64, // guard: values (a window, the request whole, an error, flags)
        "InternetCloseHandle" => {
            if with_handles(ctx, |handles| handles.close(h(0))) {
                1
            } else {
                fail(ctx, ERROR_INVALID_HANDLE)
            }
        }
        // (handle, callback): the one before; kept, not called.
        "InternetSetStatusCallback" | "InternetSetStatusCallbackW" | "InternetSetStatusCallbackA" => {
            let invalid = if memory.ptr_size() == 8 { u64::MAX } else { u64::from(u32::MAX) };
            let handle = h(0);
            let previous = with_handles(ctx, |handles| {
                let entry = handles.get_mut(handle)?;
                let previous = core::mem::replace(&mut entry.callback, a[1]);
                if let Item::Session(session) = &mut entry.item {
                    session.callback = a[1];
                }
                Some(previous)
            });
            match previous {
                Some(previous) => previous,
                None => {
                    fail(ctx, ERROR_INVALID_HANDLE);
                    invalid
                }
            }
        }
        // (url, length, flags, URL_COMPONENTS)
        "InternetCrackUrlW" | "InternetCrackUrlA" => match crack_url(memory, a[0], p(1), p(2), a[3], wide) {
            Ok(()) => 1,
            Err(code) => fail(ctx, code),
        },
        // (handle, option, buffer, length): the global options (a NULL
        // handle, such as INTERNET_OPTION_SETTINGS_CHANGED after a proxy
        // change) are taken, and a handle's are kept.
        "InternetSetOptionW" | "InternetSetOptionA" => {
            if a[0] == 0 {
                return Some(1);
            }
            match set_option(ctx, memory, h(0), p(1), a[2], p(3), wide) {
                Ok(()) => 1,
                Err(code) => fail(ctx, code),
            }
        }
        // (handle, option, buffer, &length)
        "InternetQueryOptionW" | "InternetQueryOptionA" => {
            if a[3] == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            if a[0] != 0 {
                return Some(match query_handle_option(ctx, memory, h(0), p(1), a[2], a[3], wide) {
                    Ok(()) => 1,
                    Err(code) => fail(ctx, code),
                });
            }
            let room = memory.read_u32_at(a[3]).unwrap_or(0);
            let size = memory.ptr_size();
            match p(1) {
                // INTERNET_OPTION_PER_CONNECTION_OPTION: a list of options.
                OPTION_PER_CONNECTION => {
                    let list_size = if size == 8 { 32 } else { 20 };
                    if room < list_size || a[2] == 0 {
                        let _ = memory.write_u32_at(a[3], list_size);
                        return Some(fail(ctx, ERROR_INSUFFICIENT_BUFFER));
                    }
                    let settings = ProxySettings::load();
                    match fill_option_list(ctx, memory, a[2], &settings, wide) {
                        Ok(()) => 1,
                        Err(code) => fail(ctx, code),
                    }
                }
                // INTERNET_STATE_CONNECTED 1 or INTERNET_STATE_DISCONNECTED 2.
                OPTION_CONNECTED_STATE => write_option(ctx, memory, a[2], a[3], &(if connected() { 1u32 } else { 2 }).to_le_bytes()),
                // 1.2.
                OPTION_VERSION => write_option(ctx, memory, a[2], a[3], &[1, 0, 0, 0, 2, 0, 0, 0]),
                OPTION_PROXY => {
                    let settings = ProxySettings::load();
                    match (&settings.server, settings.enabled) {
                        (Some(server), true) => write_proxy_info(ctx, memory, a[2], a[3], 3, server, settings.bypass.as_deref().unwrap_or(""), wide),
                        _ => write_proxy_info(ctx, memory, a[2], a[3], 1, "", settings.bypass.as_deref().unwrap_or(""), wide),
                    }
                }
                // The rest are options of sessions and requests, which need
                // a handle.
                _ => fail(ctx, ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
            }
        }
        _ => return canon::call(ctx, memory, name, a),
    })
}

/// INTERNET_PROXY_INFO (access type, proxy, bypass) and its strings.
#[allow(clippy::too_many_arguments)]
fn write_proxy_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, buffer: u64, length: u64, access: u32, proxy: &str, bypass: &str, wide: bool) -> u64 {
    let room = memory.read_u32_at(length).unwrap_or(0);
    let size = memory.ptr_size();
    let unit = if wide { 2 } else { 1 };
    let header = if size == 8 { 24 } else { 12 };
    let proxy_at = header;
    let bypass_at = proxy_at + (super::text_units(proxy, wide) + 1) * unit;
    let needed = bypass_at + (super::text_units(bypass, wide) + 1) * unit;
    if room < needed || buffer == 0 {
        let _ = memory.write_u32_at(length, needed);
        return fail(ctx, ERROR_INSUFFICIENT_BUFFER);
    }
    // (The strings' pointers into the buffer, whole.)
    let (size, proxy_at, bypass_at) = (u64::from(size), u64::from(proxy_at), u64::from(bypass_at));
    let _ = memory.write_u32_at(buffer, access);
    let _ = memory.write_ptr_at(buffer + size, buffer + proxy_at);
    let _ = memory.write_ptr_at(buffer + 2 * size, buffer + bypass_at);
    super::write_text_at(memory, buffer + proxy_at, proxy, wide);
    super::write_text_at(memory, buffer + bypass_at, bypass, wide);
    let _ = memory.write_u32_at(length, needed);
    1
}

/// InternetSetOption on a handle.
fn set_option(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, option: u32, buffer: u64, length: u32, wide: bool) -> Result<(), u32> {
    let text = |memory: &mut dyn GuestMemory| read_counted(memory, buffer, length / if wide { 2 } else { 1 }, wide);
    // A name or password: its length counts characters (measured:
    // InternetSetOptionW(.., L"Domain\\User", 11) gives all of it, #1005).
    let credential = |memory: &mut dyn GuestMemory| read_counted(memory, buffer, length, wide);
    match option {
        OPTION_USER_AGENT => {
            let agent = text(memory);
            with_handles(ctx, |handles| match handles.get_mut(handle).map(|e| &mut e.item) {
                Some(Item::Session(session)) => {
                    session.agent = agent;
                    Ok(())
                }
                Some(_) => Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            })
        }
        OPTION_CONTEXT_VALUE => {
            let value = memory.read_ptr_at(buffer).unwrap_or(0);
            with_handles(ctx, |handles| handles.get_mut(handle).map(|e| e.context = value).ok_or(ERROR_INVALID_HANDLE))
        }
        OPTION_PROXY => {
            // (INTERNET_PROXY_INFO's string pointers whole.)
            let size = u64::from(memory.ptr_size());
            let access = memory.read_u32_at(buffer).unwrap_or(1);
            let list_at = memory.read_ptr_at(buffer + size).unwrap_or(0);
            let bypass_at = memory.read_ptr_at(buffer + 2 * size).unwrap_or(0);
            let (list, bypass) = (super::read_text_at(memory, list_at, wide), super::read_text_at(memory, bypass_at, wide));
            let proxy = match access {
                3 if !list.is_empty() => Proxy::Named { list, bypass },
                0 | 4 => Proxy::preconfigured(access == 0),
                _ => Proxy::Direct,
            };
            with_handles(ctx, |handles| match handles.get_mut(handle).map(|e| &mut e.item) {
                Some(Item::Session(session)) => {
                    session.proxy = proxy;
                    Ok(())
                }
                Some(_) => Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            })
        }
        // Username and password of a connection.
        OPTION_USERNAME | OPTION_PASSWORD => {
            let value = credential(memory);
            with_handles(ctx, |handles| match handles.get_mut(handle).map(|e| &mut e.item) {
                Some(Item::Connect(connect)) => {
                    if option == OPTION_USERNAME { connect.user = value } else { connect.password = value }
                    Ok(())
                }
                // On a request: its own (#651).
                Some(Item::Request(request)) => {
                    if option == OPTION_USERNAME { request.url.user = value } else { request.url.password = value }
                    Ok(())
                }
                Some(_) => Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            })
        }
        // The proxy's username and password (#1005): on a request or its
        // connect handle, not on a session (measured).
        OPTION_PROXY_USERNAME | OPTION_PROXY_PASSWORD => {
            let value = credential(memory);
            let user = option == OPTION_PROXY_USERNAME;
            with_handles(ctx, |handles| match handles.get_mut(handle).map(|e| &mut e.item) {
                Some(Item::Connect(connect)) => {
                    if user { connect.proxy_user = value } else { connect.proxy_password = value }
                    Ok(())
                }
                Some(Item::Request(request)) => {
                    if user { request.proxy_user = value } else { request.proxy_password = value }
                    Ok(())
                }
                Some(_) => Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            })
        }
        // A DWORD option (timeouts, buffer sizes, security flags, the
        // decoding and connection limits): kept, the ones OTW uses used.
        _ => {
            let value = if buffer != 0 && length >= 4 { memory.read_u32_at(buffer).unwrap_or(0) } else { 0 };
            with_handles(ctx, |handles| {
                let entry = handles.get_mut(handle).ok_or(ERROR_INVALID_HANDLE)?;
                if length == 4 {
                    // SECURITY_FLAGS are added to, not replaced.
                    let value = if option == OPTION_SECURITY_FLAGS { value | entry.options.get(&option).copied().unwrap_or(0) } else { value };
                    entry.options.insert(option, value);
                }
                Ok(())
            })
        }
    }
}

/// InternetQueryOption on a handle.
fn query_handle_option(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, option: u32, buffer: u64, length: u64, wide: bool) -> Result<(), u32> {
    enum Value {
        Number(u32),
        Pointer(u64),
        Text(String),
    }
    let value = with_handles(ctx, |handles| {
        let entry: &Entry = handles.get(handle).ok_or(ERROR_INVALID_HANDLE)?;
        Ok::<_, u32>(match option {
            OPTION_HANDLE_TYPE => Value::Number(entry.item.kind()),
            OPTION_PARENT_HANDLE => Value::Pointer(u64::from(entry.item.parent())),
            OPTION_CONTEXT_VALUE => Value::Pointer(entry.context),
            OPTION_CALLBACK => Value::Pointer(entry.callback),
            OPTION_USER_AGENT => match &entry.item {
                Item::Session(session) => Value::Text(session.agent.clone()),
                _ => return Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
            },
            OPTION_URL => match &entry.item {
                Item::Request(request) => match &request.stage {
                    Stage::Answered(answer) if !answer.url.host.is_empty() => Value::Text(answer.url.text()),
                    _ => Value::Text(request.url.text()),
                },
                _ => return Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
            },
            OPTION_REQUEST_FLAGS => match &entry.item {
                Item::Request(_) => Value::Number(0),
                _ => return Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
            },
            OPTION_SECURITY_FLAGS => match &entry.item {
                // SECURITY_FLAG_SECURE and 128-bit strength for https.
                Item::Request(request) => {
                    let secure = if request.url.secure { 0x1 | 0x2000_0000 } else { 0 };
                    Value::Number(secure | entry.options.get(&option).copied().unwrap_or(0))
                }
                _ => return Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
            },
            // The credentials (#1005): empty when none were given
            // (measured).
            OPTION_USERNAME | OPTION_PASSWORD | OPTION_PROXY_USERNAME | OPTION_PROXY_PASSWORD => {
                let (user, password, proxy_user, proxy_password) = match &entry.item {
                    Item::Connect(c) => (&c.user, &c.password, &c.proxy_user, &c.proxy_password),
                    Item::Request(r) => (&r.url.user, &r.url.password, &r.proxy_user, &r.proxy_password),
                    Item::Session(_) => return Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
                };
                Value::Text(match option {
                    OPTION_USERNAME => user,
                    OPTION_PASSWORD => password,
                    OPTION_PROXY_USERNAME => proxy_user,
                    _ => proxy_password,
                }.clone())
            }
            OPTION_CONNECTED_STATE => Value::Number(if connected() { 1 } else { 2 }),
            OPTION_CONNECT_TIMEOUT => Value::Number(handles.option(handle, option).unwrap_or(60_000)),
            OPTION_SEND_TIMEOUT | OPTION_RECEIVE_TIMEOUT | OPTION_DATA_SEND_TIMEOUT | OPTION_DATA_RECEIVE_TIMEOUT => {
                Value::Number(handles.option(handle, option).unwrap_or(30_000))
            }
            OPTION_READ_BUFFER_SIZE | OPTION_WRITE_BUFFER_SIZE => Value::Number(handles.option(handle, option).unwrap_or(4096)),
            _ => match handles.option(handle, option) {
                Some(value) => Value::Number(value),
                None => return Err(errors::INVALID_OPTION),
            },
        })
    })?;
    match value {
        Value::Number(number) => write_option_checked_at(memory, buffer, length, &number.to_le_bytes()),
        Value::Pointer(pointer) => {
            let bytes = if memory.ptr_size() == 8 { pointer.to_le_bytes().to_vec() } else { (pointer as u32).to_le_bytes().to_vec() };
            write_option_checked_at(memory, buffer, length, &bytes)
        }
        Value::Text(text) => {
            let unit = if wide { 2 } else { 1 };
            let units = super::text_units(&text, wide);
            let room = memory.read_u32_at(length).unwrap_or(0);
            if buffer == 0 || room < (units + 1) * unit {
                let _ = memory.write_u32_at(length, (units + 1) * unit);
                return Err(ERROR_INSUFFICIENT_BUFFER);
            }
            super::write_text_at(memory, buffer, &text, wide);
            // The length in characters, without the NUL.
            let _ = memory.write_u32_at(length, units);
            Ok(())
        }
    }
}

pub fn write_option_checked(memory: &mut dyn GuestMemory, buffer: u32, length: u32, bytes: &[u8]) -> Result<(), u32> {
    write_option_checked_at(memory, u64::from(buffer), u64::from(length), bytes)
}

/// The option's bytes at `buffer` with `*length` bytes of room, and their
/// length back in `*length`; both places whole.
pub fn write_option_checked_at(memory: &mut dyn GuestMemory, buffer: u64, length: u64, bytes: &[u8]) -> Result<(), u32> {
    let room = memory.read_u32_at(length).unwrap_or(0);
    let _ = memory.write_u32_at(length, bytes.len() as u32);
    if buffer == 0 || (room as usize) < bytes.len() {
        return Err(ERROR_INSUFFICIENT_BUFFER);
    }
    let _ = memory.write_bytes_at(buffer, bytes);
    Ok(())
}

fn write_option(ctx: &ApiContext, memory: &mut dyn GuestMemory, buffer: u64, length: u64, bytes: &[u8]) -> u64 {
    match write_option_checked_at(memory, buffer, length, bytes) {
        Ok(()) => 1,
        Err(code) => fail(ctx, code),
    }
}

/// HttpQueryInfo: a header of the response (or, with
/// HTTP_QUERY_FLAG_REQUEST_HEADERS, of the request) as text, a number or
/// a SYSTEMTIME.
#[allow(clippy::too_many_arguments)]
fn query_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, info: u32, buffer: u64, length: u64, index_at: u64, wide: bool) -> Result<(), u32> {
    if length == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let level = info & 0xFFFF;
    let index = if index_at != 0 { memory.read_u32_at(index_at).unwrap_or(0) as usize } else { 0 };
    let custom = if level == http::QUERY_CUSTOM { super::read_text_at(memory, buffer, wide) } else { String::new() };
    let found: Result<(String, bool), u32> = with_handles(ctx, |handles| {
        let entry = handles.get(handle).ok_or(ERROR_INVALID_HANDLE)?;
        let Item::Request(request) = &entry.item else {
            return Err(ERROR_INTERNET_INCORRECT_HANDLE_TYPE);
        };
        let head = match &request.stage {
            Stage::Answered(answer) => Some(&answer.head),
            _ => None,
        };
        header_info(&HeaderSource { verb: &request.verb, url: &request.url, version: &request.version, headers: &request.headers, head }, info, &custom, index)
    });
    let (text, indexed) = found?;
    write_header_info_at(memory, &text, info, buffer, length, wide)?;
    if indexed && index_at != 0 {
        let _ = memory.write_u32_at(index_at, index as u32 + 1);
    }
    Ok(())
}

/// What a request has for HttpQueryInfo and WinHttpQueryHeaders: what it
/// sends, and the response's head once there is one.
pub struct HeaderSource<'a> {
    pub verb: &'a str,
    pub url: &'a HttpUrl,
    pub version: &'a str,
    pub headers: &'a Headers,
    pub head: Option<&'a http::ResponseHead>,
}

/// The text of info level `info` (with its HTTP_QUERY_FLAG_REQUEST_HEADERS)
/// of a request (`custom`: the header named for HTTP_QUERY_CUSTOM,
/// `index`: which of the headers so named), and whether it was a header
/// (whose index goes up).
pub fn header_info(source: &HeaderSource, info: u32, custom: &str, index: usize) -> Result<(String, bool), u32> {
    let level = info & 0xFFFF;
    let header_named = |headers: &Headers, name: &str| headers.nth(name, index).map(str::to_string).ok_or(errors::HEADER_NOT_FOUND);
    if info & QUERY_FLAG_REQUEST_HEADERS != 0 {
        let mut headers = Headers::default();
        headers.0.push(("Host".into(), source.url.host_header()));
        headers.0.extend(source.headers.0.iter().cloned());
        return match level {
            http::QUERY_REQUEST_METHOD => Ok((source.verb.to_string(), false)),
            http::QUERY_RAW_HEADERS_CRLF => {
                let first = format!("{} {} {}\r\n", source.verb, source.url.object, source.version);
                Ok((format!("{first}{}\r\n", headers.text()), false))
            }
            http::QUERY_CUSTOM => Ok((header_named(&headers, custom)?, true)),
            level => Ok((header_named(&headers, http::query_header(level).ok_or(errors::HEADER_NOT_FOUND)?)?, true)),
        };
    }
    let Some(head) = source.head else {
        return Err(errors::INCORRECT_HANDLE_STATE);
    };
    Ok(match level {
        http::QUERY_STATUS_CODE => (head.status.to_string(), false),
        http::QUERY_STATUS_TEXT => (head.reason.clone(), false),
        http::QUERY_VERSION => (head.version.clone(), false),
        http::QUERY_REQUEST_METHOD => (source.verb.to_string(), false),
        http::QUERY_RAW_HEADERS => (head.raw.iter().map(|l| format!("{l}\0")).collect::<String>() + "\0", false),
        http::QUERY_RAW_HEADERS_CRLF => (head.raw.iter().map(|l| format!("{l}\r\n")).collect::<String>() + "\r\n", false),
        http::QUERY_CUSTOM => (header_named(&head.headers, custom)?, true),
        level => (header_named(&head.headers, http::query_header(level).ok_or(errors::HEADER_NOT_FOUND)?)?, true),
    })
}

/// Write what `header_info` found as `info`'s flags ask: a number
/// (HTTP_QUERY_FLAG_NUMBER, _NUMBER64), a SYSTEMTIME or text, into
/// `buffer` with `*length` bytes of room; the length written (or needed,
/// with ERROR_INSUFFICIENT_BUFFER) back in `*length`, in bytes.
pub fn write_header_info(memory: &mut dyn GuestMemory, text: &str, info: u32, buffer: u32, length: u32, wide: bool) -> Result<(), u32> {
    write_header_info_at(memory, text, info, u64::from(buffer), u64::from(length), wide)
}

/// [`write_header_info`] with the buffer and the length's places whole.
pub fn write_header_info_at(memory: &mut dyn GuestMemory, text: &str, info: u32, buffer: u64, length: u64, wide: bool) -> Result<(), u32> {
    let room = memory.read_u32_at(length).unwrap_or(0);
    if info & (QUERY_FLAG_NUMBER | QUERY_FLAG_NUMBER64) != 0 {
        let number: u64 = text.trim().parse().map_err(|_| errors::INVALID_SERVER_RESPONSE)?;
        let bytes = if info & QUERY_FLAG_NUMBER64 != 0 { number.to_le_bytes().to_vec() } else { (number as u32).to_le_bytes().to_vec() };
        write_option_checked_at(memory, buffer, length, &bytes)?;
    } else if info & QUERY_FLAG_SYSTEMTIME != 0 {
        let [year, month, day, weekday, hour, minute, second] = http::parse_date(text).ok_or(errors::INVALID_SERVER_RESPONSE)?;
        let bytes: Vec<u8> = [year, month, weekday, day, hour, minute, second, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        write_option_checked_at(memory, buffer, length, &bytes)?;
    } else {
        let units: Vec<u16> = if wide { text.encode_utf16().collect() } else { crate::win32::unicode::string_to_cp(text).into_iter().map(u16::from).collect() };
        let unit = if wide { 2 } else { 1 };
        let needed = (units.len() as u32 + 1) * unit;
        if buffer == 0 || room < needed {
            let _ = memory.write_u32_at(length, needed);
            return Err(ERROR_INSUFFICIENT_BUFFER);
        }
        let mut bytes: Vec<u8> = if wide { units.iter().flat_map(|u| u.to_le_bytes()).collect() } else { units.iter().map(|&u| u as u8).collect() };
        bytes.extend(core::iter::repeat_n(0, unit as usize));
        let _ = memory.write_bytes_at(buffer, &bytes);
        let _ = memory.write_u32_at(length, units.len() as u32 * unit);
    }
    Ok(())
}

/// InternetCrackUrl: URL_COMPONENTS filled in, each part pointed at in
/// the URL (a NULL pointer with a length) or copied into the caller's
/// buffer.
fn crack_url(memory: &mut dyn GuestMemory, url_at: u64, length: u32, flags: u32, components: u64, wide: bool) -> Result<(), u32> {
    crack_url_as_at(memory, url_at, length, flags, components, wide, Some)
}

/// InternetCrackUrl's work, for WinHttpCrackUrl too: `scheme` gives the
/// number the caller's API has for a URL's scheme (WinINet's own), or
/// None for one it does not take (ERROR_INTERNET_UNRECOGNIZED_SCHEME).
#[allow(clippy::too_many_arguments)]
pub fn crack_url_as(
    memory: &mut dyn GuestMemory,
    url_at: u32,
    length: u32,
    flags: u32,
    components: u32,
    wide: bool,
    scheme: impl Fn(i32) -> Option<i32>,
) -> Result<(), u32> {
    crack_url_as_at(memory, u64::from(url_at), length, flags, u64::from(components), wide, scheme)
}

/// [`crack_url_as`] with the URL, URL_COMPONENTS and the pointers in it
/// whole (a 64-bit program's may be above 4 GiB).
#[allow(clippy::too_many_arguments)]
pub fn crack_url_as_at(
    memory: &mut dyn GuestMemory,
    url_at: u64,
    length: u32,
    flags: u32,
    components: u64,
    wide: bool,
    scheme: impl Fn(i32) -> Option<i32>,
) -> Result<(), u32> {
    if url_at == 0 || components == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    // The URL in the caller's units: UTF-16 units, or bytes.
    let units: Vec<u16> = if wide {
        if length == 0 {
            crate::win32::unicode::read_wstr_at(memory, url_at)
        } else {
            let bytes = memory.read_bytes_at(url_at, length.min(1 << 20) as usize * 2).unwrap_or_default();
            bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
        }
    } else if length == 0 {
        crate::win32::read_cstr_at(memory, url_at).into_iter().map(u16::from).collect()
    } else {
        memory.read_bytes_at(url_at, length.min(1 << 20) as usize).unwrap_or_default().into_iter().map(u16::from).collect()
    };
    let cracked = url::crack(&units).ok_or(errors::UNRECOGNIZED_SCHEME)?;
    let scheme_number = scheme(cracked.scheme_number).ok_or(errors::UNRECOGNIZED_SCHEME)?;
    let size = memory.ptr_size();
    let unit = if wide { 2 } else { 1 };
    // (pointer offset, length offset) of each part, in URL_COMPONENTS.
    // In a 32-bit one nScheme follows the scheme's length and nPort the
    // host's; in a 64-bit one they fill the pointers' alignment.
    let field = |slot: u64| {
        if size == 8 {
            (8 + slot * 16, 16 + slot * 16)
        } else {
            let at = 4 + slot * 8 + if slot >= 1 { 4 } else { 0 } + if slot >= 2 { 4 } else { 0 };
            (at, at + 4)
        }
    };
    let decode = flags & (0x1000_0000 | 0x8000_0000) != 0; // ICU_DECODE, ICU_ESCAPE
    let mut result = Ok(());
    let parts = [(0u64, cracked.scheme), (1, cracked.host), (2, cracked.user), (3, cracked.password), (4, cracked.path), (5, cracked.extra)];
    for (slot, span) in parts {
        let (pointer_at, length_at) = field(slot);
        let (pointer_at, length_at) = (components + pointer_at, components + length_at);
        // (The caller's buffer, and the parts pointed at in the URL, whole.)
        let pointer = memory.read_ptr_at(pointer_at).unwrap_or(0);
        let room = memory.read_u32_at(length_at).unwrap_or(0);
        let text = &units[span.start..span.start + span.len];
        if pointer == 0 {
            if room != 0 {
                let at = if span.len == 0 { 0 } else { url_at + span.start as u64 * unit };
                let _ = memory.write_ptr_at(pointer_at, at);
                let _ = memory.write_u32_at(length_at, span.len as u32);
            }
            continue;
        }
        let text: Vec<u16> = if decode && slot >= 4 { url::unescape(text) } else { text.to_vec() };
        if room <= text.len() as u32 {
            let _ = memory.write_u32_at(length_at, text.len() as u32 + 1);
            result = Err(ERROR_INSUFFICIENT_BUFFER);
            continue;
        }
        let mut bytes: Vec<u8> = if wide { text.iter().flat_map(|u| u.to_le_bytes()).collect() } else { text.iter().map(|&u| u as u8).collect() };
        bytes.extend(core::iter::repeat_n(0, unit as usize));
        let _ = memory.write_bytes_at(pointer, &bytes);
        let _ = memory.write_u32_at(length_at, text.len() as u32);
    }
    // nScheme after the scheme's length; nPort after the host's.
    let (scheme_number_at, port_at) = if size == 8 { (20, 36) } else { (12, 24) };
    let _ = memory.write_u32_at(components + scheme_number_at, scheme_number as u32);
    let _ = memory.write_bytes_at(components + port_at, &cracked.port.to_le_bytes());
    result
}

/// Fill an INTERNET_PER_CONN_OPTION_LIST's options (dwSize, pszConnection,
/// dwOptionCount, dwOptionError, pOptions). Strings are GlobalAlloc'd, for
/// the program to free.
fn fill_option_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: u64, settings: &ProxySettings, wide: bool) -> Result<(), u32> {
    // (The list and its pOptions whole.)
    let size = u64::from(memory.ptr_size());
    let count = memory.read_u32_at(list + 2 * size).unwrap_or(0);
    let options = memory.read_ptr_at(list + 2 * size + 8).unwrap_or(0);
    if count == 0 || options == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    // INTERNET_PER_CONN_OPTION: dwOption, then the value union (aligned
    // as a pointer in a 64-bit process; FILETIME-sized in a 32-bit one).
    let entry = if size == 8 { 16 } else { 12 };
    let value_at = if size == 8 { 8 } else { 4 };
    for index in 0..count.min(64) {
        let at = options + u64::from(index) * entry;
        let option = memory.read_u32_at(at).unwrap_or(0);
        let Some(value) = per_connection(settings, option) else {
            let _ = memory.write_u32_at(list + 2 * size + 4, index);
            return Err(ERROR_INVALID_PARAMETER);
        };
        match value {
            OptionValue::Number(number) => {
                let _ = memory.write_u64_at(at + value_at, number as u64);
            }
            OptionValue::Time(time) => {
                let _ = memory.write_u64_at(at + value_at, time);
            }
            OptionValue::Text(text) => {
                let pointer = match text {
                    Some(text) => {
                        let bytes = (super::text_units(&text, wide) + 1) * if wide { 2 } else { 1 };
                        let block = win32(ctx, memory, "KERNEL32.dll", "GlobalAlloc", &[0, bytes]);
                        super::write_text(memory, block, &text, wide);
                        block as u64
                    }
                    None => 0,
                };
                let _ = memory.write_ptr_at(at + value_at, pointer);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{call, last_error, read_wide, wide as wide_text, x64};
    use super::*;

    #[test]
    fn flags_follow_the_settings() {
        let mut settings = ProxySettings::default();
        assert_eq!(settings.flags(), 1);
        settings.server = Some("proxy:8080".into());
        assert_eq!(settings.flags(), 1, "a server not enabled is not used");
        settings.enabled = true;
        settings.autoconfig = Some("http://wpad/wpad.dat".into());
        assert_eq!(settings.flags(), 7);
        assert_eq!(per_connection(&settings, 2), Some(OptionValue::Text(Some("proxy:8080".into()))));
        assert_eq!(per_connection(&settings, 11), None);
        // "Automatically detect settings" (#528): PROXY_TYPE_AUTO_DETECT,
        // and AUTO_PROXY_FLAG_USER_SET | ALWAYS_DETECT.
        assert_eq!(per_connection(&settings, 5), Some(OptionValue::Number(0)));
        settings.auto_detect = true;
        assert_eq!(per_connection(&settings, 1), Some(OptionValue::Number(15)));
        assert_eq!(per_connection(&settings, 10), Some(OptionValue::Number(15)));
        assert_eq!(per_connection(&settings, 5), Some(OptionValue::Number(3)));
    }

    #[test]
    fn a_tunnel_is_asked_for_as_wininet_does() {
        // #1023: HTTP/1.0 with the session's agent, Pragma for a request
        // not to come from a cache.
        let mut handles = handles::Handles::default();
        let session = handles.add(Item::Session(Session { agent: "probe".into(), proxy: Proxy::Direct, flags: 0, callback: 0 }), 0);
        let request = |flags| Request {
            connect: None,
            session,
            verb: "GET".into(),
            url: HttpUrl::parse("https://example.invalid/").unwrap(),
            version: "HTTP/1.1".into(),
            headers: Headers::default(),
            flags,
            stage: Stage::Opened,
            proxy_user: String::new(),
            proxy_password: String::new(),
        };
        for (flags, no_cache) in [(0, false), (FLAG_RELOAD, true), (FLAG_PRAGMA_NOCACHE, true)] {
            let handle = handles.add(Item::Request(request(flags)), 0);
            let Some(Item::Request(r)) = handles.get(handle).map(|e| &e.item) else { unreachable!() };
            assert_eq!(settings(&handles, handle, r).connect, client::ConnectStyle::WinInet { user_agent: Some("probe".into()), no_cache });
        }
    }

    #[test]
    fn option_list_is_filled_in_place() {
        let (ctx, mut memory) = x64();
        // The list: dwSize, pszConnection, count 2, error, pOptions.
        let (list, options) = (0x1000u32, 0x1100u32);
        let _ = memory.write_u32(list, 32);
        let _ = memory.write_u32(list + 16, 2);
        let _ = memory.write_ptr(list + 24, options as u64);
        let _ = memory.write_u32(options, 1); // INTERNET_PER_CONN_FLAGS
        let _ = memory.write_u32(options + 16, 9); // AUTOCONFIG_LAST_DETECT_URL
        let _ = memory.write_ptr(options + 24, 0xDEAD);
        fill_option_list(&ctx, &mut memory, u64::from(list), &ProxySettings::default(), true).unwrap();
        assert_eq!(memory.read_u32(options + 8), Some(1)); // PROXY_TYPE_DIRECT
        assert_eq!(memory.read_ptr(options + 24), Some(0));
        // An option that is not one.
        let _ = memory.write_u32(options + 16, 77);
        assert_eq!(fill_option_list(&ctx, &mut memory, u64::from(list), &ProxySettings::default(), true), Err(ERROR_INVALID_PARAMETER));
        assert_eq!(memory.read_u32(list + 20), Some(1));
    }

    #[test]
    fn global_options_need_room_and_handle_options_a_handle() {
        let (ctx, mut memory) = x64();
        let _ = memory.write_u32(0x100, 4);
        assert_eq!(call(&ctx, &mut memory, "InternetQueryOptionW", &[0, 40, 0x200, 0x100]), 0);
        assert_eq!(last_error(&ctx), ERROR_INSUFFICIENT_BUFFER);
        assert_eq!(memory.read_u32(0x100), Some(8));
        assert_eq!(call(&ctx, &mut memory, "InternetQueryOptionW", &[0, 40, 0x200, 0x100]), 1);
        assert_eq!(memory.read_u32(0x200), Some(1));
        assert_eq!(call(&ctx, &mut memory, "InternetQueryOptionW", &[0x55, 40, 0x200, 0x100]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
        let _ = memory.write_u32(0x100, 64);
        assert_eq!(call(&ctx, &mut memory, "InternetQueryOptionW", &[0, 31, 0x200, 0x100]), 0);
        assert_eq!(last_error(&ctx), ERROR_INTERNET_INCORRECT_HANDLE_TYPE);
    }

    #[test]
    fn a_session_keeps_its_options_and_callback() {
        let (ctx, mut m) = x64();
        let _ = m.write_bytes(0x3000, &wide_text("InetBgDL/1.0"));
        // INTERNET_OPEN_TYPE_PRECONFIG, as the stub installer's InetBgDL.
        let session = call(&ctx, &mut m, "InternetOpenW", &[0x3000, 0, 0, 0, 0]) as u32;
        assert_ne!(session, 0);
        assert_eq!(call(&ctx, &mut m, "InternetSetStatusCallbackW", &[session as u64, 0x4010_0000]), 0);
        assert_eq!(call(&ctx, &mut m, "InternetSetStatusCallbackW", &[session as u64, 0x4020_0000]), 0x4010_0000);
        assert_eq!(call(&ctx, &mut m, "InternetSetStatusCallbackW", &[0x99, 0]), u64::MAX);
        // CONNECT_TIMEOUT and RECEIVE_TIMEOUT, then read back.
        let _ = m.write_u32(0x100, 30_000);
        assert_eq!(call(&ctx, &mut m, "InternetSetOptionW", &[session as u64, 2, 0x100, 4]), 1);
        let _ = m.write_u32(0x104, 4);
        assert_eq!(call(&ctx, &mut m, "InternetQueryOptionW", &[session as u64, 2, 0x108, 0x104]), 1);
        assert_eq!(m.read_u32(0x108), Some(30_000));
        let _ = m.write_u32(0x104, 4);
        assert_eq!(call(&ctx, &mut m, "InternetQueryOptionW", &[session as u64, 50, 0x108, 0x104]), 1);
        let _ = m.write_u32(0x104, 4);
        assert_eq!(call(&ctx, &mut m, "InternetQueryOptionW", &[session as u64, 9, 0x108, 0x104]), 1);
        assert_eq!(m.read_u32(0x108), Some(handles::TYPE_INTERNET));
        let _ = m.write_u32(0x104, 64);
        assert_eq!(call(&ctx, &mut m, "InternetQueryOptionW", &[session as u64, OPTION_USER_AGENT as u64, 0x200, 0x104]), 1);
        assert_eq!(read_wide(&mut m, 0x200), "InetBgDL/1.0");
        assert_eq!(m.read_u32(0x104), Some(12));
        assert_eq!(call(&ctx, &mut m, "InternetCloseHandle", &[session as u64]), 1);
        assert_eq!(call(&ctx, &mut m, "InternetCloseHandle", &[session as u64]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
    }

    #[test]
    fn urls_are_cracked_in_place_or_into_buffers() {
        let (ctx, mut m) = x64();
        let url = "https://download.mozilla.org/?os=win64&lang=en-US&product=firefox-latest";
        let _ = m.write_bytes(0x1000, &wide_text(url));
        // URL_COMPONENTS (104 bytes): pointers NULL, lengths 1: in place.
        let c = 0x2000;
        let _ = m.write_u32(c, 104);
        for length_at in [16, 32, 48, 64, 80, 96] {
            let _ = m.write_u32(c + length_at, 1);
        }
        assert_eq!(call(&ctx, &mut m, "InternetCrackUrlW", &[0x1000, 0, 0x8000_0000, c as u64]), 1);
        assert_eq!(m.read_u32(c + 20), Some(url::SCHEME_HTTPS as u32));
        assert_eq!(m.read_u64(c + 24), Some(0x1000 + 8 * 2), "the host, in place");
        assert_eq!(m.read_u32(c + 32), Some(20));
        assert_eq!(m.read_u32(c + 36).map(|v| v & 0xFFFF), Some(443));
        assert_eq!(m.read_u32(c + 80), Some(1), "the path: /");
        assert_eq!(m.read_u32(c + 96), Some(43));
        // Into a buffer for the host, too small then right.
        let _ = m.write_u64(c + 24, 0x3000);
        let _ = m.write_u32(c + 32, 5);
        assert_eq!(call(&ctx, &mut m, "InternetCrackUrlW", &[0x1000, 0, 0, c as u64]), 0);
        assert_eq!(last_error(&ctx), ERROR_INSUFFICIENT_BUFFER);
        assert_eq!(m.read_u32(c + 32), Some(21));
        assert_eq!(call(&ctx, &mut m, "InternetCrackUrlW", &[0x1000, 0, 0, c as u64]), 1);
        assert_eq!(read_wide(&mut m, 0x3000), "download.mozilla.org");
        // A 32-bit program's (60 bytes, ANSI).
        let (ctx, mut m) = (ApiContext::default(), crate::win32::nt6::testing::Sparse::new(4));
        let _ = m.write_bytes(0x1000, b"http://example.com:8080/a.exe\0");
        let _ = m.write_u32(c, 60);
        for length_at in [8, 20, 32, 40, 48, 56] {
            let _ = m.write_u32(c + length_at, 1);
        }
        assert_eq!(call(&ctx, &mut m, "InternetCrackUrlA", &[0x1000, 0, 0, c as u64]), 1);
        assert_eq!(m.read_u32(c + 12), Some(url::SCHEME_HTTP as u32));
        assert_eq!((m.read_u32(c + 16), m.read_u32(c + 20)), (Some(0x1007), Some(11)));
        assert_eq!(m.read_u32(c + 24).map(|v| v & 0xFFFF), Some(8080));
        assert_eq!((m.read_u32(c + 44), m.read_u32(c + 48)), (Some(0x1000 + 23), Some(6)));
        assert_eq!(call(&ctx, &mut m, "InternetCrackUrlA", &[0x1100, 0, 0, c as u64]), 0);
    }

    #[test]
    fn calls_on_handles_that_are_not_there_fail_as_windows_does() {
        let (ctx, mut m) = x64();
        assert_eq!(call(&ctx, &mut m, "InternetConnectW", &[0x99, 0, 443, 0, 0, 3, 0, 0]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
        let _ = m.write_bytes(0x3000, &wide_text("agent"));
        let session = call(&ctx, &mut m, "InternetOpenW", &[0x3000, 1, 0, 0, 0]);
        assert_eq!(call(&ctx, &mut m, "HttpOpenRequestW", &[session, 0, 0, 0, 0, 0, 0, 0]), 0);
        assert_eq!(last_error(&ctx), ERROR_INTERNET_INCORRECT_HANDLE_TYPE);
        assert_eq!(call(&ctx, &mut m, "InternetReadFile", &[session, 0x100, 4, 0x200]), 0);
        assert_eq!(last_error(&ctx), ERROR_INTERNET_INCORRECT_HANDLE_TYPE);
        let _ = m.write_bytes(0x3100, &wide_text("ftp://example.com/f"));
        assert_eq!(call(&ctx, &mut m, "InternetOpenUrlW", &[session, 0x3100, 0, 0, 0, 0]), 0);
        assert_eq!(last_error(&ctx), errors::UNRECOGNIZED_SCHEME);
        // Global options are taken (a proxy change announced).
        assert_eq!(call(&ctx, &mut m, "InternetSetOptionW", &[0, 39, 0, 0]), 1);
        assert_eq!(call(&ctx, &mut m, "InternetSetOptionW", &[0x55, 39, 0, 0]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
    }
}

/// Against a local server: the calls Firefox's installer (its ping) and
/// its stub installer (InetBgDL's download) make, from 32- and 64-bit
/// programs.
#[cfg(all(test, feature = "std"))]
mod server_tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    use super::super::testing::{wide as wide_text, Sparse};
    use super::*;
    use crate::kernel::pe::ImportName;
    use crate::win32::inet::client::tests::{tls_server, trust_test_authority, Server};

    /// Call `name` as a program of `ptr_size` would.
    fn api(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
        if m.ptr_size() == 4 {
            let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            let outcome = crate::kernel::syscall::SystemCalls::call(ctx, m, "WININET.dll", &ImportName::ByName(name.into()), &crate::kernel::syscall::Args::narrow(&narrow), 0)
                .unwrap_or_else(|| panic!("{name} not handled for 32-bit programs"));
            u64::from(outcome.value)
        } else {
            super::super::testing::call(ctx, m, name, args)
        }
    }

    fn text(m: &mut Sparse, at: u32, value: &str, wide: bool) -> u64 {
        if wide {
            let _ = m.write_bytes(at, &wide_text(value));
        } else {
            let mut bytes = value.as_bytes().to_vec();
            bytes.push(0);
            let _ = m.write_bytes(at, &bytes);
        }
        u64::from(at)
    }

    fn ping(ptr_size: u32, wide: bool) {
        let server = Server::start(|request| {
            if request.starts_with("POST /submit/telemetry") {
                b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nDate: Sun, 06 Nov 1994 08:49:37 GMT\r\nContent-Length: 2\r\n\r\nok".to_vec()
            } else {
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec()
            }
        });
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        let mut m = Sparse::new(ptr_size);
        let suffix = if wide { "W" } else { "A" };
        let f = |n: &str| format!("{n}{suffix}");
        let agent = text(&mut m, 0x1000, "NSIS_Inetc (Mozilla)", wide);
        let session = api(&ctx, &mut m, &f("InternetOpen"), &[agent, 1, 0, 0, 0]);
        assert_ne!(session, 0);
        let host = text(&mut m, 0x1100, "127.0.0.1", wide);
        let connect = api(&ctx, &mut m, &f("InternetConnect"), &[session, host, u64::from(server.port), 0, 0, 3, 0, 0]);
        assert_ne!(connect, 0);
        let verb = text(&mut m, 0x1200, "POST", wide);
        let object = text(&mut m, 0x1300, "/submit/telemetry/abc/install/Firefox/1", wide);
        let request = api(&ctx, &mut m, &f("HttpOpenRequest"), &[connect, verb, object, 0, 0, 0, 0x8440_0000, 0]);
        assert_ne!(request, 0);
        let headers = text(&mut m, 0x1400, "Content-Type: application/json\r\n", wide);
        assert_eq!(api(&ctx, &mut m, &f("HttpAddRequestHeaders"), &[request, headers, u64::MAX & 0xFFFF_FFFF, 0x2000_0000]), 1);
        let _ = m.write_bytes(0x2000, b"{\"ping\":1}");
        assert_eq!(api(&ctx, &mut m, &f("HttpSendRequest"), &[request, 0, 0, 0x2000, 10]), 1);
        // The status as a number.
        let _ = m.write_u32(0x3000, 4);
        assert_eq!(api(&ctx, &mut m, &f("HttpQueryInfo"), &[request, 19 | 0x2000_0000, 0x3004, 0x3000, 0]), 1);
        assert_eq!(m.read_u32(0x3004), Some(200));
        // A header as text: too small, then right.
        let _ = m.write_u32(0x3000, 4);
        assert_eq!(api(&ctx, &mut m, &f("HttpQueryInfo"), &[request, 1, 0x3100, 0x3000, 0]), 0);
        let unit = if wide { 2 } else { 1 };
        assert_eq!(m.read_u32(0x3000), Some(11 * unit));
        assert_eq!(api(&ctx, &mut m, &f("HttpQueryInfo"), &[request, 1, 0x3100, 0x3000, 0]), 1);
        assert_eq!(m.read_u32(0x3000), Some(10 * unit));
        // The date as a SYSTEMTIME.
        let _ = m.write_u32(0x3000, 16);
        assert_eq!(api(&ctx, &mut m, &f("HttpQueryInfo"), &[request, 9 | 0x4000_0000, 0x3200, 0x3000, 0]), 1);
        assert_eq!(m.read_u32(0x3200), Some(1994 | (11 << 16)));
        // A header that is not there.
        let _ = m.write_u32(0x3000, 64);
        assert_eq!(api(&ctx, &mut m, &f("HttpQueryInfo"), &[request, 33, 0x3100, 0x3000, 0]), 0);
        assert_eq!(ctx.shared.borrow().last_error, errors::HEADER_NOT_FOUND);
        assert_eq!(api(&ctx, &mut m, "InternetQueryDataAvailable", &[request, 0x3300, 0, 0]), 1);
        assert_eq!(m.read_u32(0x3300), Some(2));
        // (A count of 4 GiB, a buffer the program says it has: what the
        // body has is read, with no 4 GiB buffer of OTW's, #348.)
        assert_eq!(api(&ctx, &mut m, "InternetReadFile", &[request, 0x3400, 0xFFFF_FFFF, 0x3500]), 1);
        assert_eq!((m.read_u32(0x3500), m.read_bytes(0x3400, 2)), (Some(2), Some(b"ok".to_vec())));
        assert_eq!(api(&ctx, &mut m, "InternetReadFile", &[request, 0x3400, 100, 0x3500]), 1);
        assert_eq!(m.read_u32(0x3500), Some(0), "the end");
        let sent = server.requests.lock().unwrap()[0].clone();
        assert!(sent.starts_with("POST /submit/telemetry/abc/install/Firefox/1 HTTP/1.1\r\n"), "{sent}");
        assert!(sent.contains("User-Agent: NSIS_Inetc (Mozilla)\r\n") && sent.contains("Content-Type: application/json\r\n"), "{sent}");
        assert!(sent.ends_with("\r\n\r\n{\"ping\":1}"), "{sent}");
        for handle in [request, connect, session] {
            assert_eq!(api(&ctx, &mut m, "InternetCloseHandle", &[handle]), 1);
        }
    }

    #[test]
    fn the_installers_ping_is_sent_from_32_and_64_bit_programs() {
        ping(4, true);
        ping(8, true);
        ping(4, false);
    }

    /// InetBgDL's download: InternetOpenUrl with a Range header, through a
    /// redirect, over https; the length as a number; the body read in a
    /// loop.
    fn download(ptr_size: u32) {
        let drive = crate::win32::netcfg::tests::Drive::new(&format!("inet-dl-{ptr_size}"));
        trust_test_authority(&drive.0);
        let secure = tls_server(b"MZ the full installer");
        let redirect = Server::start(move |_| format!("HTTP/1.1 302 Found\r\nLocation: https://localhost:{secure}/firefox.exe\r\nContent-Length: 0\r\n\r\n").into_bytes());
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        let mut m = Sparse::new(ptr_size);
        let agent = text(&mut m, 0x1000, "Mozilla/5.0 (Windows NT; Win64; x64) InetBgDL", true);
        let session = api(&ctx, &mut m, "InternetOpenW", &[agent, 0, 0, 0, 0]);
        let url = text(&mut m, 0x1100, &redirect.url("/?os=win64&lang=en-US&product=firefox-latest"), true);
        let range = text(&mut m, 0x1400, "Range: bytes=0-\r\n", true);
        let request = api(&ctx, &mut m, "InternetOpenUrlW", &[session, url, range, u64::from(u32::MAX), 0x8480_0000, 0]);
        assert_ne!(request, 0, "error {}", ctx.shared.borrow().last_error);
        let _ = m.write_u32(0x3000, 4);
        assert_eq!(api(&ctx, &mut m, "HttpQueryInfoW", &[request, 5 | 0x2000_0000, 0x3004, 0x3000, 0]), 1);
        assert_eq!(m.read_u32(0x3004), Some(21));
        let _ = m.write_u32(0x3000, 256);
        assert_eq!(api(&ctx, &mut m, "InternetQueryOptionW", &[request, 34, 0x3100, 0x3000]), 1);
        assert_eq!(super::super::testing::read_wide(&mut m, 0x3100), format!("https://localhost:{secure}/firefox.exe"));
        let mut body = Vec::new();
        loop {
            assert_eq!(api(&ctx, &mut m, "InternetReadFile", &[request, 0x4000, 8, 0x3500]), 1);
            let count = m.read_u32(0x3500).unwrap();
            if count == 0 {
                break;
            }
            body.extend(m.read_bytes(0x4000, count as usize).unwrap());
        }
        assert_eq!(body, b"MZ the full installer");
        assert!(redirect.requests.lock().unwrap()[0].contains("Range: bytes=0-\r\n"));
        assert_eq!(api(&ctx, &mut m, "InternetCloseHandle", &[request]), 1);
        assert_eq!(api(&ctx, &mut m, "InternetCloseHandle", &[session]), 1);
    }

    #[test]
    fn a_download_follows_its_redirect_to_https_in_32_and_64_bit_programs() {
        download(4);
        download(8);
    }

    #[test]
    fn a_body_is_sent_with_send_request_ex_and_write_file() {
        let server = Server::start(|_| b"HTTP/1.1 201 Created\r\nContent-Length: 0\r\n\r\n".to_vec());
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let session = api(&ctx, &mut m, "InternetOpenW", &[0, 1, 0, 0, 0]);
        let host = text(&mut m, 0x1100, "localhost", true);
        let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, u64::from(server.port), 0, 0, 3, 0, 0]);
        let verb = text(&mut m, 0x1200, "PUT", true);
        let object = text(&mut m, 0x1300, "upload", true);
        let request = api(&ctx, &mut m, "HttpOpenRequestW", &[connect, verb, object, 0, 0, 0, 0, 0]);
        assert_eq!(api(&ctx, &mut m, "HttpSendRequestExW", &[request, 0, 0, 0, 0]), 1);
        let _ = m.write_bytes(0x2000, b"part one,part two");
        assert_eq!(api(&ctx, &mut m, "InternetWriteFile", &[request, 0x2000, 9, 0x2100]), 1);
        assert_eq!(api(&ctx, &mut m, "InternetWriteFile", &[request, 0x2009, 8, 0x2100]), 1);
        assert_eq!(m.read_u32(0x2100), Some(8));
        assert_eq!(api(&ctx, &mut m, "HttpEndRequestW", &[request, 0, 0, 0]), 1);
        let _ = m.write_u32(0x3000, 4);
        assert_eq!(api(&ctx, &mut m, "HttpQueryInfoW", &[request, 19 | 0x2000_0000, 0x3004, 0x3000, 0]), 1);
        assert_eq!(m.read_u32(0x3004), Some(201));
        let sent = server.requests.lock().unwrap()[0].clone();
        assert!(sent.starts_with("PUT /upload HTTP/1.1\r\nHost: localhost:"), "{sent}");
        assert!(sent.contains("Content-Length: 17\r\n") && sent.ends_with("part one,part two"), "{sent}");
    }

    /// A server wanting NTLM (any third message taken; its connections
    /// kept): the Authorization headers it got, by connection.
    fn ntlm_server() -> (u16, std::sync::Arc<std::sync::Mutex<Vec<(usize, String)>>>) {
        use std::io::Write;
        const TYPE2: &str = "TlRMTVNTUAACAAAADAAMADgAAAA1goriASNFZ4mrze8AAAAAAAAAADAAMABEAAAABgBwFwAAAA9EAG8AbQBhAGkAbgACAAwARABvAG0AYQBpAG4AAQAMAFMAZQByAHYAZQByAAcACAAAwLIdG27VAQAAAAA=";
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = seen.clone();
        std::thread::spawn(move || {
            for (connection, stream) in listener.incoming().enumerate() {
                let Ok(mut stream) = stream else { break };
                let kept = kept.clone();
                std::thread::spawn(move || loop {
                    let request = crate::win32::inet::client::tests::read_request(&mut stream);
                    if request.is_empty() {
                        return;
                    }
                    let auth = request.lines().find_map(|l| l.strip_prefix("Authorization: ")).unwrap_or("").to_string();
                    kept.lock().unwrap().push((connection, auth.clone()));
                    let reply = if auth.starts_with("NTLM TlRMTVNTUAAB") {
                        format!("HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: NTLM {TYPE2}\r\nContent-Length: 0\r\n\r\n")
                    } else if auth.starts_with("NTLM TlRMTVNTUAAD") {
                        "HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nwelcome".to_string()
                    } else {
                        "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: NTLM\r\nContent-Length: 6\r\n\r\ndenied".to_string()
                    };
                    if stream.write_all(reply.as_bytes()).is_err() {
                        return;
                    }
                });
            }
        });
        (port, seen)
    }

    #[test]
    fn a_connections_name_and_password_answer_ntlm_by_themselves() {
        // Measured on Windows (#651, `auth651.c`'s WinINet rounds): with
        // InternetConnect's name and password, or the request's
        // INTERNET_OPTION_USERNAME and _PASSWORD, HttpSendRequest answers
        // an NTLM challenge itself; the program gets the page.
        for options in [false, true] {
            let (port, seen) = ntlm_server();
            let ctx = ApiContext::default();
            let mut m = Sparse::new(8);
            let session = api(&ctx, &mut m, "InternetOpenW", &[0, 1, 0, 0, 0]);
            let host = text(&mut m, 0x1100, "localhost", true);
            let user = text(&mut m, 0x1400, "Domain\\User", true);
            let password = text(&mut m, 0x1500, "SecREt01", true);
            let (u, p) = if options { (0, 0) } else { (user, password) };
            let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, u64::from(port), u, p, 3, 0, 0]);
            let verb = text(&mut m, 0x1200, "GET", true);
            let object = text(&mut m, 0x1300, "inet", true);
            let request = api(&ctx, &mut m, "HttpOpenRequestW", &[connect, verb, object, 0, 0, 0, 0, 0]);
            if options {
                assert_eq!(api(&ctx, &mut m, "InternetSetOptionW", &[request, 28, user, 11]), 1);
                assert_eq!(api(&ctx, &mut m, "InternetSetOptionW", &[request, 29, password, 8]), 1);
            }
            assert_eq!(api(&ctx, &mut m, "HttpSendRequestW", &[request, 0, 0, 0, 0]), 1);
            let _ = m.write_u32(0x3000, 4);
            assert_eq!(api(&ctx, &mut m, "HttpQueryInfoW", &[request, 19 | 0x2000_0000, 0x3004, 0x3000, 0]), 1);
            assert_eq!(m.read_u32(0x3004), Some(200), "options: {options}");
            let seen = seen.lock().unwrap().clone();
            assert_eq!(seen.len(), 3, "{seen:?}");
            assert!(seen[0].1.is_empty() && seen[1].1.starts_with("NTLM TlRMTVNTUAAB") && seen[2].1.starts_with("NTLM TlRMTVNTUAAD"), "{seen:?}");
            assert!(seen.iter().all(|(c, _)| *c == seen[0].0), "one connection: {seen:?}");
        }
    }

    /// A server (or proxy) wanting Basic: `challenge` until the header
    /// `answer` carries a name and password, then the page.
    fn basic_server(answer: &'static str, challenge: &'static str) -> Server {
        Server::start(move |request| {
            let given = request.lines().find_map(|l| l.strip_prefix(answer).and_then(|v| v.strip_prefix(": "))).unwrap_or("");
            if given.starts_with("Basic ") && given.len() > 8 {
                b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 7\r\n\r\nwelcome".to_vec()
            } else {
                format!("{challenge}Connection: close\r\nContent-Length: 6\r\n\r\ndenied").into_bytes()
            }
        })
    }

    fn status(ctx: &ApiContext, m: &mut Sparse, request: u64) -> u32 {
        let _ = m.write_u32(0x3000, 4);
        assert_eq!(api(ctx, m, "HttpQueryInfoW", &[request, 19 | 0x2000_0000, 0x3004, 0x3000, 0]), 1);
        m.read_u32(0x3004).unwrap()
    }

    fn header_of(request: &str, name: &str) -> String {
        request.lines().find_map(|l| l.strip_prefix(name).and_then(|v| v.strip_prefix(": "))).unwrap_or("").to_string()
    }

    /// A text option of a handle, as InternetQueryOptionW gives it.
    fn text_option(ctx: &ApiContext, m: &mut Sparse, handle: u64, option: u64) -> String {
        let _ = m.write_u32(0x3100, 256);
        assert_eq!(api(ctx, m, "InternetQueryOptionW", &[handle, option, 0x3200, 0x3100]), 1, "option {option}");
        super::super::testing::read_wide(m, 0x3200)
    }

    fn get(ctx: &ApiContext, m: &mut Sparse, connect: u64, object: &str) -> u64 {
        let verb = text(m, 0x1200, "GET", true);
        let object = text(m, 0x1300, object, true);
        api(ctx, m, "HttpOpenRequestW", &[connect, verb, object, 0, 0, 0, 0, 0])
    }

    /// A session through the proxy at `port`.
    fn through_proxy(ctx: &ApiContext, m: &mut Sparse, port: u16) -> u64 {
        let proxy = text(m, 0x1000, &format!("127.0.0.1:{port}"), true);
        let bypass = text(m, 0x1080, "<-loopback>", true);
        api(ctx, m, "InternetOpenW", &[0, 3, proxy, bypass, 0])
    }

    #[test]
    fn a_proxys_407_is_answered_with_the_proxy_options() {
        // Measured (#1005, `auth1005.cpp`): INTERNET_OPTION_PROXY_USERNAME
        // and _PASSWORD on the session fail
        // (ERROR_INTERNET_INCORRECT_HANDLE_TYPE); on the connect handle
        // they are its requests'; the first request goes bare, its 407
        // is answered with them. A later request through the proxy, any
        // session, sends Basic at once.
        let proxy = basic_server("Proxy-Authorization", "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"proxy\"\r\n");
        let ctx = ApiContext::default();
        let mut m = Sparse::new(8);
        let session = through_proxy(&ctx, &mut m, proxy.port);
        let user = text(&mut m, 0x1400, "Domain\\User", true);
        let password = text(&mut m, 0x1500, "SecREt01", true);
        assert_eq!(api(&ctx, &mut m, "InternetSetOptionW", &[session, 43, user, 11]), 0);
        assert_eq!(super::super::testing::last_error(&ctx), ERROR_INTERNET_INCORRECT_HANDLE_TYPE);
        let host = text(&mut m, 0x1100, "example.test", true);
        let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, 80, 0, 0, 3, 0, 0]);
        assert_eq!(api(&ctx, &mut m, "InternetSetOptionW", &[connect, 43, user, 11]), 1);
        assert_eq!(api(&ctx, &mut m, "InternetSetOptionW", &[connect, 44, password, 8]), 1);
        let request = get(&ctx, &mut m, connect, "/p1");
        assert_eq!(text_option(&ctx, &mut m, request, 43), "Domain\\User");
        assert_eq!(text_option(&ctx, &mut m, request, 28), "", "no server name");
        assert_eq!(api(&ctx, &mut m, "HttpSendRequestW", &[request, 0, 0, 0, 0]), 1);
        assert_eq!(status(&ctx, &mut m, request), 200);
        let seen = proxy.requests.lock().unwrap().clone();
        let answers: Vec<String> = seen.iter().map(|r| header_of(r, "Proxy-Authorization")).collect();
        assert_eq!(answers, ["", "Basic RG9tYWluXFVzZXI6U2VjUkV0MDE="], "{seen:?}");
        assert!(seen[0].starts_with("GET http://example.test/p1 HTTP/1.1"), "{seen:?}");

        let session = through_proxy(&ctx, &mut m, proxy.port);
        let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, 80, 0, 0, 3, 0, 0]);
        let request = get(&ctx, &mut m, connect, "/p2");
        assert_eq!(api(&ctx, &mut m, "HttpSendRequestW", &[request, 0, 0, 0, 0]), 1);
        assert_eq!(status(&ctx, &mut m, request), 200);
        let seen = proxy.requests.lock().unwrap().clone();
        assert_eq!(seen.len(), 3, "kept: Basic at once {seen:?}");
        assert_eq!(header_of(&seen[2], "Proxy-Authorization"), "Basic RG9tYWluXFVzZXI6U2VjUkV0MDE=");
    }

    #[test]
    fn what_the_remember_box_kept_serves_a_later_process() {
        // Measured (#1022, `auth1005.cpp` "w86"): a later process of the
        // user answers the proxy's 407 with the proxy's entry, its first
        // request going bare; a server's Basic entry it does not send by
        // itself (its dialog is filled in with it instead).
        use super::remember::{self, Asker};
        let _drive = crate::win32::crt::TestDir::drive("inet-remembered");
        let alice = remember::tests::alice();
        let proxy = basic_server("Proxy-Authorization", "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"proxy\"\r\n");
        let server = basic_server("Authorization", "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"otw1005\"\r\n");
        // What the first process's dialogs kept.
        remember::keep(&alice, &Asker::Proxy { host: "127.0.0.1" }, "Domain\\User", "SecREt01", false);
        remember::keep(&alice, &Asker::Server { host: "127.0.0.1", port: server.port, realm: Some("otw1005") }, "Domain\\User", "SecREt01", true);
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = alice.clone();
        let mut m = Sparse::new(8);
        let session = through_proxy(&ctx, &mut m, proxy.port);
        let host = text(&mut m, 0x1100, "example.test", true);
        let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, 80, 0, 0, 3, 0, 0]);
        let request = get(&ctx, &mut m, connect, "/r1");
        assert_eq!(api(&ctx, &mut m, "HttpSendRequestW", &[request, 0, 0, 0, 0]), 1);
        assert_eq!(status(&ctx, &mut m, request), 200);
        let seen = proxy.requests.lock().unwrap().clone();
        let answers: Vec<String> = seen.iter().map(|r| header_of(r, "Proxy-Authorization")).collect();
        assert_eq!(answers, ["", "Basic RG9tYWluXFVzZXI6U2VjUkV0MDE="], "{seen:?}");
        assert!(remember::tests::MEASURED.contains("later: GET http://example.test/r1 bare, 407, again with Proxy-Authorization: Basic RG9tYWluXFVzZXI6U2VjUkV0MDE=, 200"));
        assert_eq!(text_option(&ctx, &mut m, request, 43), "", "not the program's");

        let session = api(&ctx, &mut m, "InternetOpenW", &[0, 1, 0, 0, 0]);
        let host = text(&mut m, 0x1100, "127.0.0.1", true);
        let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, u64::from(server.port), 0, 0, 3, 0, 0]);
        let request = get(&ctx, &mut m, connect, "/r1");
        assert_eq!(api(&ctx, &mut m, "HttpSendRequestW", &[request, 0, 0, 0, 0]), 1);
        assert_eq!(status(&ctx, &mut m, request), 401);
        assert_eq!(server.requests.lock().unwrap().len(), 1, "nothing sent again");
        // Another user's process: nothing of alice's.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = crate::win32::security::Token::user("bob", crate::win32::security::sid::Sid::new(5, &[21, 11, 22, 33, 1002]), false, "C:\\Users\\bob", false);
        let session = through_proxy(&ctx, &mut m, proxy.port);
        let host = text(&mut m, 0x1100, "example.test", true);
        let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, 80, 0, 0, 3, 0, 0]);
        let request = get(&ctx, &mut m, connect, "/r1");
        assert_eq!(api(&ctx, &mut m, "HttpSendRequestW", &[request, 0, 0, 0, 0]), 1);
        assert_eq!(status(&ctx, &mut m, request), 407);
    }

    #[test]
    fn a_servers_basic_credentials_are_kept_for_the_process() {
        // Measured: after Basic worked for /dir/a, a request from another
        // session without credentials sends it at once below /dir/, and
        // answers the 401 with it elsewhere.
        let server = basic_server("Authorization", "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"otw\"\r\n");
        let ctx = ApiContext::default();
        let mut m = Sparse::new(8);
        let session = api(&ctx, &mut m, "InternetOpenW", &[0, 1, 0, 0, 0]);
        let host = text(&mut m, 0x1100, "localhost", true);
        let user = text(&mut m, 0x1400, "Domain\\User", true);
        let password = text(&mut m, 0x1500, "SecREt01", true);
        let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, u64::from(server.port), user, password, 3, 0, 0]);
        let request = get(&ctx, &mut m, connect, "/dir/a");
        assert_eq!(api(&ctx, &mut m, "HttpSendRequestW", &[request, 0, 0, 0, 0]), 1);
        assert_eq!(status(&ctx, &mut m, request), 200);
        let session = api(&ctx, &mut m, "InternetOpenW", &[0, 1, 0, 0, 0]);
        let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, u64::from(server.port), 0, 0, 3, 0, 0]);
        for object in ["/dir/b", "/other"] {
            let request = get(&ctx, &mut m, connect, object);
            assert_eq!(api(&ctx, &mut m, "HttpSendRequestW", &[request, 0, 0, 0, 0]), 1);
            assert_eq!(status(&ctx, &mut m, request), 200, "{object}");
        }
        let seen = server.requests.lock().unwrap().clone();
        let answers: Vec<String> = seen.iter().map(|r| header_of(r, "Authorization")).collect();
        let basic = "Basic RG9tYWluXFVzZXI6U2VjUkV0MDE=";
        assert_eq!(answers, ["", basic, basic, "", basic], "{seen:?}");
    }

    #[test]
    fn a_request_sent_again_after_its_401_answers_at_once() {
        // Measured: after a 401 (here bare, no credentials), the name and
        // password set on the request (as InternetErrorDlg sets them) go
        // with the first request of the next send: Basic's header, or
        // NTLM's first message.
        let server = basic_server("Authorization", "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"otw\"\r\n");
        let (ntlm_port, ntlm_seen) = ntlm_server();
        for (port, ntlm) in [(server.port, false), (ntlm_port, true)] {
            let ctx = ApiContext::default();
            let mut m = Sparse::new(8);
            let session = api(&ctx, &mut m, "InternetOpenW", &[0, 1, 0, 0, 0]);
            let host = text(&mut m, 0x1100, "127.0.0.1", true);
            let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, u64::from(port), 0, 0, 3, 0, 0]);
            let request = get(&ctx, &mut m, connect, "/again");
            assert_eq!(api(&ctx, &mut m, "HttpSendRequestW", &[request, 0, 0, 0, 0]), 1);
            assert_eq!(status(&ctx, &mut m, request), 401);
            let user = text(&mut m, 0x1400, "Domain\\User", true);
            let password = text(&mut m, 0x1500, "SecREt01", true);
            assert_eq!(api(&ctx, &mut m, "InternetSetOptionW", &[request, 28, user, 11]), 1);
            assert_eq!(api(&ctx, &mut m, "InternetSetOptionW", &[request, 29, password, 8]), 1);
            assert_eq!(api(&ctx, &mut m, "HttpSendRequestW", &[request, 0, 0, 0, 0]), 1);
            assert_eq!(status(&ctx, &mut m, request), 200, "ntlm: {ntlm}");
        }
        let seen = server.requests.lock().unwrap().clone();
        let answers: Vec<String> = seen.iter().map(|r| header_of(r, "Authorization")).collect();
        assert_eq!(answers, ["", "Basic RG9tYWluXFVzZXI6U2VjUkV0MDE="], "{seen:?}");
        let seen = ntlm_seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 3, "{seen:?}");
        assert!(seen[0].1.is_empty() && seen[1].1.starts_with("NTLM TlRMTVNTUAAB") && seen[2].1.starts_with("NTLM TlRMTVNTUAAD"), "{seen:?}");
    }

    #[test]
    fn internet_error_dlg_asks_only_for_a_401_or_a_407() {
        // Measured: a NULL window, ERROR_INVALID_PARAMETER; NO_UI, or an
        // answer that is no 401 or 407: ERROR_SUCCESS, no dialog.
        let server = Server::start(|_| b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 2\r\n\r\nok".to_vec());
        let denied = basic_server("Authorization", "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"otw\"\r\n");
        let ctx = ApiContext::default();
        let mut m = Sparse::new(8);
        let session = api(&ctx, &mut m, "InternetOpenW", &[0, 1, 0, 0, 0]);
        let host = text(&mut m, 0x1100, "127.0.0.1", true);
        assert_eq!(api(&ctx, &mut m, "InternetErrorDlg", &[0x10, session, 0, 7, 0]), u64::from(ERROR_INVALID_HANDLE));
        let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, u64::from(server.port), 0, 0, 3, 0, 0]);
        let request = get(&ctx, &mut m, connect, "/");
        assert_eq!(api(&ctx, &mut m, "HttpSendRequestW", &[request, 0, 0, 0, 0]), 1);
        assert_eq!(api(&ctx, &mut m, "InternetErrorDlg", &[0x10, request, 0, 7, 0]), 0);
        let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, u64::from(denied.port), 0, 0, 3, 0, 0]);
        let request = get(&ctx, &mut m, connect, "/");
        assert_eq!(api(&ctx, &mut m, "HttpSendRequestW", &[request, 0, 0, 0, 0]), 1);
        assert_eq!(api(&ctx, &mut m, "InternetErrorDlg", &[0, request, 12014, 7, 0]), 87);
        assert_eq!(api(&ctx, &mut m, "InternetErrorDlg", &[0x10, request, 12014, 7 | 8, 0]), 0);
        assert_eq!(text_option(&ctx, &mut m, request, 28), "", "nothing changed");
        // Other errors (#1021): what Windows returns without a dialog; an
        // alert with no one to answer it is cancelled, and the request's
        // security flags stay as they were.
        let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, u64::from(server.port), 0, 0, 3, 0, 0]);
        let request = get(&ctx, &mut m, connect, "/");
        assert_eq!(api(&ctx, &mut m, "HttpSendRequestW", &[request, 0, 0, 0, 0]), 1);
        assert_eq!(api(&ctx, &mut m, "InternetErrorDlg", &[0x10, request, 12053, 7, 0]), 120);
        assert_eq!(api(&ctx, &mut m, "InternetErrorDlg", &[0x10, request, 12002, 0, 0]), 1223);
        assert_eq!(api(&ctx, &mut m, "InternetErrorDlg", &[0x10, 0, 12014, 7, 0]), 87);
        assert_eq!(api(&ctx, &mut m, "InternetErrorDlg", &[0x10, 0, 12043, 7, 0]), 0);
        assert_eq!(api(&ctx, &mut m, "InternetErrorDlg", &[0x10, request, 12045, 7, 0]), 1223);
        assert_eq!(api(&ctx, &mut m, "InternetErrorDlg", &[0x10, request, 12061, 7, 0]), 0);
    }
}
