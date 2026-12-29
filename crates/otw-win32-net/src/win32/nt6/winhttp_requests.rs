//! WinHTTP's requests (#527): sessions (`WinHttpOpen`), connections
//! (`WinHttpConnect`), requests (`WinHttpOpenRequest`,
//! `WinHttpAddRequestHeaders`, `WinHttpSendRequest`, `WinHttpWriteData`,
//! `WinHttpReceiveResponse`, `WinHttpQueryHeaders`,
//! `WinHttpQueryDataAvailable`, `WinHttpReadData`), their options
//! (`WinHttpSetOption`, `WinHttpQueryOption`, `WinHttpSetTimeouts`), the
//! status callback (`WinHttpSetStatusCallback`) and URLs
//! (`WinHttpCrackUrl`, `WinHttpCreateUrl`), over OTW's HTTP client
//! (`win32::inet::client`: proxies, CONNECT tunnels, TLS, redirects, the
//! body's framing). Firefox's desktop launcher downloads the stub
//! installer with them (asynchronously), .NET asks them for its proxy.
//!
//! A request is sent once its body is all there: at `WinHttpSendRequest`
//! when it has the whole body (the usual GET), else at
//! `WinHttpReceiveResponse` after the program wrote the rest
//! (`WinHttpWriteData`). The response's head is read with it, and given
//! to the program from `WinHttpReceiveResponse` on.
//!
//! Proxies: `WINHTTP_ACCESS_TYPE_DEFAULT_PROXY` is the machine's
//! (`netsh winhttp set proxy`, `WinHttpSettings`), `_NAMED_PROXY` the one
//! named, `_AUTOMATIC_PROXY` the user's Internet settings (their script,
//! or their proxy server), as Windows 8.1 has it; `WINHTTP_OPTION_PROXY`
//! on a session or a request replaces it (what a program does with
//! `WinHttpGetProxyForUrl`'s answer).
//!
//! A session opened with `WINHTTP_FLAG_ASYNC` is asynchronous: each of
//! `WinHttpSendRequest`, `WinHttpWriteData`, `WinHttpReceiveResponse`,
//! `WinHttpQueryDataAvailable` and `WinHttpReadData` returns at once, and
//! its work is done on the handle's callback thread
//! (`OTW_WinHttpCallbacks`), one operation after the other, each ending
//! in its notification to the status callback (when the program asked
//! for it): `SENDREQUEST_COMPLETE`, `WRITE_COMPLETE` (the count written),
//! `HEADERS_AVAILABLE`, `DATA_AVAILABLE` (the count) or `READ_COMPLETE`
//! (the buffer and the count read), or `REQUEST_ERROR` with a
//! `WINHTTP_ASYNC_RESULT`. Closing a handle ends with `HANDLE_CLOSING`,
//! after which nothing more is called. The callback thread goes on in the
//! callback as its own code (`own_code`), returning into the thread's
//! entry, which goes on with the next operation: a callback that calls
//! WinHTTP again (most do: `WinHttpReceiveResponse` on
//! `SENDREQUEST_COMPLETE`, `WinHttpReadData` on `DATA_AVAILABLE`) queues
//! its next operation behind it. Synchronous handles call no callback.
//!
//! Authentication (`auth`, #641, #651), WebSockets (`websocket`, #640) and the
//! asynchronous proxy resolver (`resolver`, #639) are this module's
//! children: they are more handles and operations of the same kind.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use super::fail;
use crate::win32::inet::client::{self, Body, Proxy, Settings};
use crate::win32::inet::http::{self, Headers, ResponseHead};
use crate::win32::inet::tls::Lenience;
use crate::win32::inet::url::{self, HttpUrl};
use crate::win32::inet::errors;
use crate::win32::netcfg::proxy::WinHttpDefault;
use crate::win32::{callback_stacks, own_code, ApiContext, GuestMemory, GuestMemoryAt};

/// The entry of a handle's callback thread.
pub const CALLBACK_THREAD: &str = "OTW_WinHttpCallbacks";

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_WINHTTP_INVALID_OPTION: u32 = 12009;
const ERROR_WINHTTP_INCORRECT_HANDLE_TYPE: u32 = 12018;
const ERROR_WINHTTP_INCORRECT_HANDLE_STATE: u32 = 12019;
const ERROR_WINHTTP_CONNECTION_ERROR: u32 = 12030;
const ERROR_WINHTTP_SECURE_FAILURE: u32 = 12175;
const ERROR_WINHTTP_INVALID_URL: u32 = 12005;
const ERROR_WINHTTP_UNRECOGNIZED_SCHEME: u32 = 12006;

/// WINHTTP_ACCESS_TYPE_*.
const DEFAULT_PROXY: u32 = 0;
const NO_PROXY: u32 = 1;
const NAMED_PROXY: u32 = 3;
const AUTOMATIC_PROXY: u32 = 4;
/// WINHTTP_FLAG_ASYNC (WinHttpOpen), WINHTTP_FLAG_SECURE (WinHttpOpenRequest).
pub const FLAG_ASYNC: u32 = 0x1000_0000;
pub const FLAG_SECURE: u32 = 0x0080_0000;
/// WINHTTP_IGNORE_REQUEST_TOTAL_LENGTH: the body's length is not known.
const IGNORE_TOTAL_LENGTH: u32 = 0;

/// WINHTTP_OPTION_*.
pub const OPTION_CALLBACK: u32 = 1;
pub const OPTION_RESOLVE_TIMEOUT: u32 = 2;
pub const OPTION_CONNECT_TIMEOUT: u32 = 3;
pub const OPTION_SEND_TIMEOUT: u32 = 5;
pub const OPTION_RECEIVE_TIMEOUT: u32 = 6;
pub const OPTION_RECEIVE_RESPONSE_TIMEOUT: u32 = 7;
pub const OPTION_HANDLE_TYPE: u32 = 9;
pub const OPTION_PARENT_HANDLE: u32 = 21;
pub const OPTION_EXTENDED_ERROR: u32 = 24;
pub const OPTION_SECURITY_FLAGS: u32 = 31;
pub const OPTION_URL: u32 = 34;
pub const OPTION_SECURITY_KEY_BITNESS: u32 = 36;
pub const OPTION_PROXY: u32 = 38;
pub const OPTION_USER_AGENT: u32 = 41;
pub const OPTION_CONTEXT_VALUE: u32 = 45;
pub const OPTION_DISABLE_FEATURE: u32 = 63;
pub const OPTION_REDIRECT_POLICY: u32 = 88;
pub const OPTION_HTTP_PROTOCOL_USED: u32 = 134;
pub const OPTION_UPGRADE_TO_WEB_SOCKET: u32 = 114;
pub const OPTION_USERNAME: u32 = 0x1000;
pub const OPTION_PASSWORD: u32 = 0x1001;
pub const OPTION_PROXY_USERNAME: u32 = 0x1002;
pub const OPTION_PROXY_PASSWORD: u32 = 0x1003;
/// WINHTTP_DISABLE_REDIRECTS; WINHTTP_OPTION_REDIRECT_POLICY_NEVER.
const DISABLE_REDIRECTS: u32 = 2;
const REDIRECT_POLICY_NEVER: u32 = 0;
/// WINHTTP_HANDLE_TYPE_*.
pub const TYPE_SESSION: u32 = 1;
pub const TYPE_CONNECT: u32 = 2;
pub const TYPE_REQUEST: u32 = 3;
pub const TYPE_PROXY_RESOLVER: u32 = 4;
pub const TYPE_WEBSOCKET: u32 = 5;

/// WINHTTP_CALLBACK_STATUS_* (each is also its WINHTTP_CALLBACK_FLAG_*).
pub const STATUS_HANDLE_CLOSING: u32 = 0x0000_0800;
pub const STATUS_HEADERS_AVAILABLE: u32 = 0x0002_0000;
pub const STATUS_DATA_AVAILABLE: u32 = 0x0004_0000;
pub const STATUS_READ_COMPLETE: u32 = 0x0008_0000;
pub const STATUS_WRITE_COMPLETE: u32 = 0x0010_0000;
pub const STATUS_REQUEST_ERROR: u32 = 0x0020_0000;
pub const STATUS_SENDREQUEST_COMPLETE: u32 = 0x0040_0000;
pub const STATUS_GETPROXYFORURL_COMPLETE: u32 = 0x0100_0000;
pub const STATUS_CLOSE_COMPLETE: u32 = 0x0200_0000;
pub const STATUS_SHUTDOWN_COMPLETE: u32 = 0x0400_0000;
/// WINHTTP_ASYNC_RESULT's dwResult: which call failed (API_*).
pub const API_RECEIVE_RESPONSE: u32 = 1;
pub const API_QUERY_DATA_AVAILABLE: u32 = 2;
pub const API_READ_DATA: u32 = 3;
pub const API_WRITE_DATA: u32 = 4;
pub const API_SEND_REQUEST: u32 = 5;
pub const API_GET_PROXY_FOR_URL: u32 = 6;

/// A handle's second lane of operations (a WebSocket's sends and closes,
/// next to its receives), in the callback thread's argument.
const LANE: u32 = 0x8000_0000;
/// The bytes of a handle's block for notifications' information, per lane.
const INFO_BLOCK: u32 = 32;

/// WinHTTP's own scheme numbers (INTERNET_SCHEME_HTTP 1, _HTTPS 2).
const SCHEME_HTTP: i32 = 1;
const SCHEME_HTTPS: i32 = 2;

/// The defaults of WinHttpSetTimeouts' values (ms).
const DEFAULT_CONNECT_MS: u32 = 60_000;
const DEFAULT_SEND_MS: u32 = 30_000;
const DEFAULT_RECEIVE_MS: u32 = 30_000;
/// The most one read gives (programs read until it gives nothing).
const READ_LARGEST: usize = 1 << 20;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WinHttpCloseHandle" | CALLBACK_THREAD => 1,
        "WinHttpReceiveResponse" | "WinHttpQueryDataAvailable" => 2,
        "WinHttpConnect" | "WinHttpAddRequestHeaders" | "WinHttpWriteData" | "WinHttpReadData" | "WinHttpSetOption" | "WinHttpQueryOption"
        | "WinHttpSetStatusCallback" | "WinHttpCrackUrl" | "WinHttpCreateUrl" => 4,
        "WinHttpOpen" | "WinHttpSetTimeouts" => 5,
        "WinHttpQueryHeaders" => 6,
        "WinHttpOpenRequest" | "WinHttpSendRequest" => 7,
        _ => return auth::arg_count(name).or_else(|| websocket::arg_count(name)).or_else(|| resolver::arg_count(name)),
    })
}

pub(crate) mod auth;
mod resolver;
mod websocket;
pub use websocket::{wait_due as receive_due, wait_ready as receive_ready, waiting as receives_waiting};

// ── Handles ──

pub struct Session {
    pub agent: String,
    pub proxy: Proxy,
}

pub struct Connect {
    pub session: u32,
    pub host: String,
    /// 0: the scheme's.
    pub port: u16,
}

/// Where a request is.
pub enum Stage {
    /// Opened: headers may be added.
    Opened,
    /// Sent (WinHttpSendRequest), its body being written
    /// (WinHttpWriteData) up to `total` bytes (None: not known).
    Writing { body: Vec<u8>, total: Option<u64> },
    /// The request sent and the response's head read, before
    /// WinHttpReceiveResponse.
    Sent(Box<Answer>),
    /// WinHttpReceiveResponse done: the head is the program's, and the
    /// body is read.
    Answered(Box<Answer>),
    /// Busy on another thread (a call waiting for the network).
    Busy,
}

pub struct Answer {
    pub head: ResponseHead,
    pub url: HttpUrl,
    pub body: Body,
}

pub struct Request {
    pub connect: u32,
    pub session: u32,
    pub verb: String,
    pub url: HttpUrl,
    pub version: String,
    pub headers: Headers,
    /// WINHTTP_OPTION_PROXY set on the request.
    pub proxy: Option<Proxy>,
    pub stage: Stage,
    /// Credentials for the server and the proxy (#641).
    pub auth: auth::Auth,
    /// WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET: the key sent, once sent (#640).
    pub upgrade: Option<String>,
}

pub enum Item {
    Session(Session),
    Connect(Connect),
    Request(Request),
    WebSocket(websocket::Socket),
    Resolver(resolver::Resolver),
}

impl Item {
    pub fn kind(&self) -> u32 {
        match self {
            Item::Session(_) => TYPE_SESSION,
            Item::Connect(_) => TYPE_CONNECT,
            Item::Request(_) => TYPE_REQUEST,
            Item::WebSocket(_) => TYPE_WEBSOCKET,
            Item::Resolver(_) => TYPE_PROXY_RESOLVER,
        }
    }

    pub fn parent(&self) -> u32 {
        match self {
            Item::Session(_) => 0,
            Item::Connect(connect) => connect.session,
            Item::Request(request) => request.connect,
            Item::WebSocket(socket) => socket.connect,
            Item::Resolver(resolver) => resolver.session,
        }
    }
}

/// An operation of an asynchronous handle, for its callback thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Send,
    Write(u32),
    Receive,
    QueryData,
    Read { buffer: u64, size: u32 },
    Close,
    /// The resolver's question (WinHttpGetProxyForUrlEx).
    Resolve(super::winhttp::ProxyQuery),
    /// A WebSocket's: a message (or part) of a buffer type sent, a
    /// receive into the program's buffer, a close or shutdown (on the
    /// second lane but the receive).
    WsSend { kind: u32, data: Vec<u8> },
    WsReceive { buffer: u64, size: u32 },
    WsClose { status: u16, reason: Vec<u8> },
    WsShutdown { status: u16, reason: Vec<u8> },
}

impl Op {
    /// The lane it goes on (0, or LANE).
    fn lane(&self) -> u32 {
        match self {
            Op::WsSend { .. } | Op::WsClose { .. } | Op::WsShutdown { .. } => LANE,
            _ => 0,
        }
    }
}

pub struct Entry {
    pub item: Item,
    pub context: u64,
    /// The status callback (WinHttpSetStatusCallback) and the
    /// notifications it wants.
    pub callback: u64,
    pub notify: u32,
    /// DWORD options set (timeouts, security flags, redirect policy...),
    /// looked up from the handle up through its parents.
    pub options: BTreeMap<u32, u32>,
    pub asynchronous: bool,
    /// Its operations waiting for its callback thread, and whether that
    /// thread runs.
    pub queue: VecDeque<Op>,
    pub worker: bool,
    /// The second lane's (a WebSocket's sends), and whether its thread runs.
    pub send_queue: VecDeque<Op>,
    pub send_worker: bool,
    /// Closed (WinHttpCloseHandle), its HANDLE_CLOSING still to come.
    pub closing: bool,
    /// A block of the program's memory for the notifications'
    /// information (a count, WINHTTP_ASYNC_RESULT, the handle).
    pub info: u32,
}

/// The process's WinHTTP handles.
#[derive(Default)]
pub struct Handles {
    next: u32,
    pub entries: BTreeMap<u32, Entry>,
}

impl Handles {
    pub fn add(&mut self, item: Item, inherit: Option<u32>) -> u32 {
        // HINTERNETs look like Windows' (small multiples of 4).
        self.next = if self.next == 0 { 0x00DD_0004 } else { self.next + 4 };
        // A child gets its parent's callback and asynchronous mode.
        let (callback, notify, asynchronous) = inherit.and_then(|p| self.entries.get(&p)).map_or((0, 0, false), |p| (p.callback, p.notify, p.asynchronous));
        let entry = Entry {
            item,
            context: 0,
            callback,
            notify,
            options: BTreeMap::new(),
            asynchronous,
            queue: VecDeque::new(),
            worker: false,
            send_queue: VecDeque::new(),
            send_worker: false,
            closing: false,
            info: 0,
        };
        self.entries.insert(self.next, entry);
        self.next
    }

    /// An open handle (not one being closed).
    pub fn get(&self, handle: u32) -> Option<&Entry> {
        self.entries.get(&handle).filter(|e| !e.closing)
    }

    pub fn get_mut(&mut self, handle: u32) -> Option<&mut Entry> {
        self.entries.get_mut(&handle).filter(|e| !e.closing)
    }

    /// An option set on the handle or one of its parents.
    pub fn option(&self, handle: u32, option: u32) -> Option<u32> {
        let mut at = handle;
        for _ in 0..3 {
            let entry = self.entries.get(&at)?;
            if let Some(&value) = entry.options.get(&option) {
                return Some(value);
            }
            at = entry.item.parent();
        }
        None
    }

    fn request_mut(&mut self, handle: u32) -> Result<&mut Request, u32> {
        match self.get_mut(handle).map(|e| &mut e.item) {
            Some(Item::Request(request)) => Ok(request),
            Some(_) => Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE),
            None => Err(ERROR_INVALID_HANDLE),
        }
    }
}

/// A HINTERNET a program hands back, whole: OTW's are below 4 GiB, so one
/// above is none of them (u32::MAX, never one: they are multiples of 4),
/// though its low half may be one, which it must not close or use (OTW's
/// choice: ERROR_INVALID_HANDLE, as for any handle it never gave, #2028).
pub fn handle_arg(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn with_handles<R>(ctx: &ApiContext, f: impl FnOnce(&mut Handles) -> R) -> R {
    f(ctx.shared.borrow_mut().ext.get_mut::<Handles>())
}

/// A session's connect timeout in milliseconds (WinHttpGetProxyForUrl's
/// wait for a script), or None when `handle` is no session.
pub fn session_connect_ms(ctx: &ApiContext, handle: u32) -> Option<u32> {
    with_handles(ctx, |handles| match handles.get(handle).map(|e| &e.item) {
        Some(Item::Session(_)) => Some(handles.option(handle, OPTION_CONNECT_TIMEOUT).unwrap_or(DEFAULT_CONNECT_MS)),
        _ => None,
    })
}

fn program(ctx: &ApiContext) -> String {
    let shared = ctx.shared.borrow();
    if !shared.program_path.is_empty() {
        return crate::win32::unicode::ansi_to_string(&shared.program_path);
    }
    drop(shared);
    ctx.modules.borrow().first().map(|m| m.name.clone()).unwrap_or_default()
}

/// A timeout in milliseconds (0 and -1: a long wait).
fn timeout(ms: u32) -> Duration {
    match ms {
        0 | u32::MAX => Duration::from_secs(600),
        ms => Duration::from_millis(u64::from(ms)),
    }
}

/// WinINet's error, as WinHTTP names it: a reset connection is a
/// connection error, a certificate refused a secure failure.
pub fn winhttp_error(code: u32) -> u32 {
    match code {
        errors::CONNECTION_RESET => ERROR_WINHTTP_CONNECTION_ERROR,
        errors::SEC_CERT_DATE_INVALID | errors::SEC_CERT_CN_INVALID | errors::INVALID_CA | errors::SEC_INVALID_CERT | errors::SEC_CERT_REVOKED => {
            ERROR_WINHTTP_SECURE_FAILURE
        }
        code => code,
    }
}

/// The proxy of WINHTTP_ACCESS_TYPE_* `access` (with the proxy and
/// bypass lists named), or None for an access type that is not one.
pub fn proxy_of(access: u32, list: String, bypass: String) -> Option<Proxy> {
    Some(match access {
        NO_PROXY => Proxy::Direct,
        NAMED_PROXY if list.is_empty() => return None,
        NAMED_PROXY => Proxy::Named { list, bypass },
        DEFAULT_PROXY => {
            let default = WinHttpDefault::load();
            match default.proxy {
                Some(list) => Proxy::Named { list, bypass: default.bypass.unwrap_or_default() },
                None => Proxy::Direct,
            }
        }
        AUTOMATIC_PROXY => Proxy::preconfigured(true),
        _ => return None,
    })
}

/// What a request's connection is made with.
fn settings(handles: &Handles, handle: u32, request: &Request) -> Settings {
    let proxy = request.proxy.clone().unwrap_or_else(|| match handles.get(request.session).map(|e| &e.item) {
        Some(Item::Session(session)) => session.proxy.clone(),
        _ => Proxy::Direct,
    });
    let option = |option: u32, default: u32| handles.option(handle, option).unwrap_or(default);
    let follow = option(OPTION_REDIRECT_POLICY, 1) != REDIRECT_POLICY_NEVER && option(OPTION_DISABLE_FEATURE, 0) & DISABLE_REDIRECTS == 0;
    Settings {
        proxy,
        connect_timeout: timeout(option(OPTION_CONNECT_TIMEOUT, DEFAULT_CONNECT_MS)),
        receive_timeout: timeout(option(OPTION_RECEIVE_TIMEOUT, DEFAULT_RECEIVE_MS)),
        lenience: Lenience::from_flags(option(OPTION_SECURITY_FLAGS, 0), 0),
        program: String::new(),
        follow_redirects: follow,
        proxy_authorization: None,
        connect: client::ConnectStyle::WinHttp,
    }
}

fn set_stage(ctx: &ApiContext, handle: u32, stage: Stage) -> bool {
    with_handles(ctx, |handles| match handles.request_mut(handle) {
        Ok(request) => {
            request.stage = stage;
            true
        }
        Err(_) => false,
    })
}

// ── The work of each call (the same synchronously and on a callback thread) ──

/// Send the request, its body all there, and read the response's head.
fn exchange(ctx: &ApiContext, handle: u32) -> Result<(), u32> {
    let prepared = with_handles(ctx, |handles| {
        let settings = match handles.get(handle).map(|e| &e.item) {
            Some(Item::Request(request)) => settings(handles, handle, request),
            Some(_) => return Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE),
            None => return Err(ERROR_INVALID_HANDLE),
        };
        let request = handles.request_mut(handle)?;
        let body = match core::mem::replace(&mut request.stage, Stage::Busy) {
            Stage::Writing { body, .. } => body,
            other => {
                request.stage = other;
                return Err(ERROR_WINHTTP_INCORRECT_HANDLE_STATE);
            }
        };
        let mut headers = request.headers.clone();
        // A WebSocket's handshake (#640): a new key each time.
        if request.upgrade.is_some() {
            let key = crate::win32::inet::websocket::new_key();
            headers.set("Upgrade", "websocket");
            headers.set("Connection", "Upgrade");
            headers.set("Sec-WebSocket-Key", &key);
            headers.set("Sec-WebSocket-Version", "13");
            request.upgrade = Some(key);
        }
        // Credentials (#641, #651): what the program gave, answered in
        // `auth` and `inet::handshake`.
        let credentials = request.auth.clone();
        let outgoing = client::Request { verb: request.verb.clone(), url: request.url.clone(), version: request.version.clone(), headers, body };
        Ok((outgoing, settings, credentials))
    });
    let (outgoing, mut settings, credentials) = prepared?;
    settings.program = program(ctx);
    let policy = with_handles(ctx, |handles| handles.option(handle, auth::OPTION_AUTOLOGON_POLICY)).unwrap_or(auth::AUTOLOGON_MEDIUM);
    let local = crate::win32::netcfg::host_name();
    let logged_on = auth::logged_on_identity(ctx, &local);
    let single_host = auth::single_host(ctx);
    let trace = std::env::var_os("OTW_TRACE_NET").is_some();
    if trace {
        eprintln!("[winhttp] {} {}", outgoing.verb, outgoing.url.text());
    }
    let exchanged = crate::win32::slow::blocking(ctx, move || {
        // The proxy's name, for NTLM, only when there is something to
        // answer it with.
        let wanted = credentials.proxy.is_some() || logged_on.is_some();
        let proxy_host = if wanted { settings.proxy.for_url(&outgoing.url).map(|(host, _)| host) } else { None };
        let (mut server, mut proxy) = auth::sides(&credentials, &outgoing.url.host, proxy_host, policy, &|| logged_on.clone(), &local);
        server.single_host = single_host.clone();
        proxy.single_host = single_host;
        crate::win32::inet::handshake::exchange(outgoing, settings, &server, &proxy)
    });
    match exchanged {
        Ok(response) => {
            if trace {
                eprintln!("[winhttp] {} from {}", response.head.status, response.url.text());
            }
            with_handles(ctx, |handles| {
                if let Ok(request) = handles.request_mut(handle) {
                    request.auth.after(&response.head);
                }
            });
            let answer = Box::new(Answer { head: response.head, url: response.url, body: response.body });
            if set_stage(ctx, handle, Stage::Sent(answer)) { Ok(()) } else { Err(errors::OPERATION_CANCELLED) }
        }
        Err(code) => {
            if trace {
                eprintln!("[winhttp] failed: {code}");
            }
            set_stage(ctx, handle, Stage::Opened);
            Err(winhttp_error(code))
        }
    }
}

/// WinHttpSendRequest's work: the request goes once its body is all
/// there (else at WinHttpReceiveResponse).
fn send_work(ctx: &ApiContext, handle: u32) -> Result<(), u32> {
    let complete = with_handles(ctx, |handles| match &handles.request_mut(handle)?.stage {
        Stage::Writing { body, total } => Ok(total.is_some_and(|total| body.len() as u64 >= total)),
        _ => Err(ERROR_WINHTTP_INCORRECT_HANDLE_STATE),
    })?;
    if complete { exchange(ctx, handle) } else { Ok(()) }
}

/// WinHttpReceiveResponse's work: the request sent (if it was not yet),
/// its response's head the program's.
fn receive_work(ctx: &ApiContext, handle: u32) -> Result<(), u32> {
    let writing = with_handles(ctx, |handles| Ok::<_, u32>(matches!(handles.request_mut(handle)?.stage, Stage::Writing { .. })))?;
    if writing {
        exchange(ctx, handle)?;
    }
    with_handles(ctx, |handles| {
        let request = handles.request_mut(handle)?;
        match core::mem::replace(&mut request.stage, Stage::Busy) {
            Stage::Sent(answer) => {
                request.stage = Stage::Answered(answer);
                Ok(())
            }
            other => {
                request.stage = other;
                Err(ERROR_WINHTTP_INCORRECT_HANDLE_STATE)
            }
        }
    })
}

/// Take a request's answer out, to read its body without the lock.
fn take_answer(ctx: &ApiContext, handle: u32) -> Result<Box<Answer>, u32> {
    with_handles(ctx, |handles| {
        let request = handles.request_mut(handle)?;
        match core::mem::replace(&mut request.stage, Stage::Busy) {
            Stage::Answered(answer) => Ok(answer),
            other => {
                request.stage = other;
                Err(ERROR_WINHTTP_INCORRECT_HANDLE_STATE)
            }
        }
    })
}

/// WinHttpQueryDataAvailable's work: the bytes received, or, when there
/// are none yet, those that come next (0 at the end).
fn available_work(ctx: &ApiContext, handle: u32) -> Result<u32, u32> {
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
    result.map(|count| count as u32).map_err(winhttp_error)
}

/// WinHttpReadData's work: up to `size` bytes of the body, what was
/// received first (waiting only when nothing was), none at its end.
fn read_work(ctx: &ApiContext, handle: u32, size: u32) -> Result<Vec<u8>, u32> {
    let mut answer = take_answer(ctx, handle)?;
    let mut out = vec![0u8; (size as usize).min(READ_LARGEST)];
    let (mut answer, result, out) = if answer.body.buffered() > 0 || answer.body.ended() || out.is_empty() {
        let taken = answer.body.take(&mut out);
        (answer, Ok(taken), out)
    } else {
        crate::win32::slow::blocking(ctx, move || {
            let result = answer.body.available().map(|_| answer.body.take(&mut out));
            (answer, result, out)
        })
    };
    if result.is_err() {
        // The connection failed: nothing more comes.
        answer.body = Body::complete(&[]);
    }
    if !set_stage(ctx, handle, Stage::Answered(answer)) {
        return Err(errors::OPERATION_CANCELLED);
    }
    let count = result.map_err(winhttp_error)?;
    let mut out = out;
    out.truncate(count);
    Ok(out)
}

/// WinHttpWriteData's work: more of the body.
fn write_work(ctx: &ApiContext, handle: u32, data: &[u8]) -> Result<u32, u32> {
    with_handles(ctx, |handles| match &mut handles.request_mut(handle)?.stage {
        Stage::Writing { body, .. } => {
            body.extend_from_slice(data);
            Ok(data.len() as u32)
        }
        _ => Err(ERROR_WINHTTP_INCORRECT_HANDLE_STATE),
    })
}

// ── Asynchronous handles: their callback thread ──

/// Whether `handle` is asynchronous.
fn asynchronous(ctx: &ApiContext, handle: u32) -> bool {
    with_handles(ctx, |handles| handles.get(handle).is_some_and(|e| e.asynchronous))
}

/// Queue `op` for the handle's callback thread, starting the thread if
/// none runs. Where the runner cannot start one, the operations are done
/// (and their callbacks made) here.
fn queue(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, op: Op) {
    let lane = op.lane();
    let start = with_handles(ctx, |handles| {
        let Some(entry) = handles.entries.get_mut(&handle) else { return false };
        let (queue, worker) = if lane == LANE { (&mut entry.send_queue, &mut entry.send_worker) } else { (&mut entry.queue, &mut entry.worker) };
        queue.push_back(op);
        !core::mem::replace(worker, true)
    });
    if !start {
        return;
    }
    let entry = ctx.builtin_proc(CALLBACK_THREAD);
    if entry == 0 || crate::win32::dll_notices::own_thread(ctx, memory, entry, handle | lane, callback_stacks::WAITING_STACK).is_none() {
        callback_loop(ctx, memory, handle | lane);
    }
}

/// The next operation of a callback thread (`key`: the handle and its
/// lane), or None when its queue is empty (the thread ends: one is
/// started for the next).
fn next_op(ctx: &ApiContext, key: u32) -> Option<Op> {
    let handle = key & !LANE;
    with_handles(ctx, |handles| {
        let entry = handles.entries.get_mut(&handle)?;
        let (queue, worker) = if key & LANE != 0 { (&mut entry.send_queue, &mut entry.send_worker) } else { (&mut entry.queue, &mut entry.worker) };
        let op = queue.pop_front();
        if op.is_none() {
            *worker = false;
            // Closed while it ran (with no HANDLE_CLOSING to make).
            if entry.closing && !entry.worker && !entry.send_worker {
                handles.entries.remove(&handle);
            }
        }
        op
    })
}

/// Put `op` back first in its lane's queue (its thread comes back for it).
fn requeue(ctx: &ApiContext, key: u32, op: Op) {
    with_handles(ctx, |handles| {
        if let Some(entry) = handles.entries.get_mut(&(key & !LANE)) {
            let (queue, worker) = if key & LANE != 0 { (&mut entry.send_queue, &mut entry.send_worker) } else { (&mut entry.queue, &mut entry.worker) };
            queue.push_front(op);
            *worker = true;
        }
    });
}

/// A callback to make: the function and its five arguments (handle,
/// context, status, information, its length).
type Call = (u64, [u64; 5]);

/// The callback for notification `status` of `handle`, if the program
/// asked for it, its information written in the handle's block
/// (`write` there, at its start: the bytes and the length given; or
/// `at`: information elsewhere, a read's buffer).
fn notification(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u32, status: u32, info: Info) -> Option<Call> {
    let handle = key & !LANE;
    let (callback, notify, context, block) = with_handles(ctx, |handles| {
        let entry = handles.entries.get(&handle)?;
        Some((entry.callback, entry.notify, entry.context, entry.info))
    })?;
    let block = if block != 0 {
        block
    } else {
        let block = super::alloc(ctx, 2 * INFO_BLOCK);
        with_handles(ctx, |handles| handles.entries.get_mut(&handle).map(|entry| entry.info = block));
        block
    };
    // Each lane its own: their notifications may be under way at once.
    let block = if key & LANE != 0 && block != 0 { block + INFO_BLOCK } else { block };
    let invalid = if memory.ptr_size() == 8 { u64::MAX } else { u64::from(u32::MAX) };
    if callback == 0 || callback == invalid || notify & status == 0 {
        return None;
    }
    let (at, length) = match info {
        Info::None => (0, 0),
        Info::At(at, length) => (at, length),
        Info::Count(count) => {
            let _ = memory.write_u32(block, count);
            (u64::from(block), 4)
        }
        Info::Error(api, code) => {
            // WINHTTP_ASYNC_RESULT: dwResult (a DWORD_PTR), dwError.
            let size = memory.ptr_size();
            let _ = memory.write_ptr(block, u64::from(api));
            let _ = memory.write_u32(block + size, code);
            (u64::from(block), u64::from(size + 4).next_multiple_of(u64::from(size)))
        }
        Info::Handle => {
            let size = memory.ptr_size();
            let _ = memory.write_ptr(block, u64::from(handle));
            (u64::from(block), u64::from(size))
        }
        // WINHTTP_WEB_SOCKET_STATUS: dwBytesTransferred, eBufferType.
        Info::WebSocket(count, kind) => {
            let _ = memory.write_u32(block, count);
            let _ = memory.write_u32(block + 4, kind);
            (u64::from(block), 8)
        }
        // WINHTTP_WEB_SOCKET_ASYNC_RESULT: WINHTTP_ASYNC_RESULT (no call
        // of its own: 0), then the operation.
        Info::WebSocketError(operation, code) => {
            let size = memory.ptr_size();
            let _ = memory.write_ptr(block, 0);
            let _ = memory.write_u32(block + size, code);
            let at = 2 * size;
            let _ = memory.write_u32(block + at, operation);
            (u64::from(block), u64::from(at + 4).next_multiple_of(u64::from(size)))
        }
    };
    Some((callback, [u64::from(handle), context, u64::from(status), at, length]))
}

/// A notification's information.
enum Info {
    None,
    At(u64, u64),
    Count(u32),
    Error(u32, u32),
    Handle,
    WebSocket(u32, u32),
    WebSocketError(u32, u32),
}

/// Do `op` for `handle`: its callback, if the program wants it.
fn perform(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u32, op: Op) -> Option<Call> {
    let handle = key & !LANE;
    let error = |api: u32, code: u32| (STATUS_REQUEST_ERROR, Info::Error(api, code));
    let trace = std::env::var_os("OTW_TRACE_NET").is_some();
    if trace {
        eprintln!("[winhttp] {handle:#x}: {op:?}");
    }
    let (status, info) = match op {
        Op::Close => {
            let call = notification(ctx, memory, handle, STATUS_HANDLE_CLOSING, Info::Handle);
            with_handles(ctx, |handles| handles.entries.remove(&handle));
            return call;
        }
        Op::Send => match send_work(ctx, handle) {
            Ok(()) => (STATUS_SENDREQUEST_COMPLETE, Info::None),
            Err(code) => error(API_SEND_REQUEST, code),
        },
        Op::Write(count) => (STATUS_WRITE_COMPLETE, Info::Count(count)),
        Op::Receive => match receive_work(ctx, handle) {
            Ok(()) => (STATUS_HEADERS_AVAILABLE, Info::None),
            Err(code) => error(API_RECEIVE_RESPONSE, code),
        },
        Op::QueryData => match available_work(ctx, handle) {
            Ok(count) => (STATUS_DATA_AVAILABLE, Info::Count(count)),
            Err(code) => error(API_QUERY_DATA_AVAILABLE, code),
        },
        Op::Read { buffer, size } => match read_work(ctx, handle, size) {
            Ok(bytes) => {
                if !bytes.is_empty() {
                    let _ = memory.write_bytes_at(buffer, &bytes);
                }
                (STATUS_READ_COMPLETE, Info::At(buffer, bytes.len() as u64))
            }
            Err(code) => error(API_READ_DATA, code),
        },
        Op::Resolve(query) => match resolver::resolve_work(ctx, handle, query) {
            Ok(()) => (STATUS_GETPROXYFORURL_COMPLETE, Info::None),
            Err(code) => error(API_GET_PROXY_FOR_URL, code),
        },
        op @ (Op::WsSend { .. } | Op::WsReceive { .. } | Op::WsClose { .. } | Op::WsShutdown { .. }) => websocket::perform(ctx, memory, handle, op),
    };
    if trace {
        let detail = match &info {
            Info::Error(api, code) => format!(" (call {api}, error {code})"),
            Info::Count(count) => format!(" ({count})"),
            Info::At(_, length) => format!(" ({length})"),
            Info::WebSocket(count, kind) => format!(" ({count}, type {kind})"),
            Info::WebSocketError(operation, code) => format!(" (operation {operation}, error {code})"),
            _ => String::new(),
        };
        eprintln!("[winhttp] {handle:#x}: status {status:#x}{detail}");
    }
    // Closed meanwhile: nothing but HANDLE_CLOSING comes.
    if with_handles(ctx, |handles| handles.get(handle).is_none()) {
        return None;
    }
    notification(ctx, memory, key, status, info)
}

/// Call `callback` from here (a runner that cannot say where a thread is).
fn call_back(memory: &mut dyn GuestMemory, (callback, args): Call) {
    if memory.ptr_size() == 8 {
        let _ = memory.call_guest_at(callback, &args);
    } else {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let _ = memory.call_guest(callback as u32, &narrow);
    }
}

/// The handle's operations done, each callback called from here.
fn callback_loop(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) {
    while let Some(op) = next_op(ctx, handle) {
        if let Some(call) = perform(ctx, memory, handle, op) {
            call_back(memory, call);
        }
    }
}

/// `OTW_WinHttpCallbacks(handle)`: the handle's callback thread. It does
/// the next operation and goes on in its callback, as its own code, which
/// returns here (`own_code`): then the next, until none is left, and the
/// thread ends.
pub fn callback_thread(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> u32 {
    let thread = memory.current_thread();
    let (start, handle) = match own_code::running(ctx, thread) {
        Some(running) => (running.start, running.state[0] as u32),
        None => match own_code::start(memory) {
            Some(start) => (start, handle),
            None => {
                callback_loop(ctx, memory, handle);
                return 0;
            }
        },
    };
    let back = u64::from(ctx.builtin_proc(CALLBACK_THREAD));
    websocket::on_cpu(ctx, thread); // (Its call made again, #2249.)
    // The callback ran on a stack lent for it; the work is done on the
    // thread's own (#2595).
    if callback_stacks::leave(ctx, memory, start, back, handle) {
        return 0;
    }
    while let Some(op) = next_op(ctx, handle) {
        // A WebSocket receive with nothing to receive yet: the thread comes
        // off the CPU (the runner's threads share one), and is called
        // again to try once more; where it cannot, it waits here.
        if websocket::off_cpu(ctx, memory, handle, &op) {
            requeue(ctx, handle, op);
            own_code::keep(ctx, thread, own_code::Running { start, state: [u64::from(handle), 0] });
            return 0;
        }
        let Some(call) = perform(ctx, memory, handle, op) else { continue };
        own_code::keep(ctx, thread, own_code::Running { start, state: [u64::from(handle), 0] });
        if back != 0 && callback_stacks::enter(ctx, memory, start, call.0, &call.1, back) {
            return 0;
        }
        call_back(memory, call);
    }
    own_code::forget(ctx, thread);
    own_code::finish(memory, start, 0);
    0
}

// ── The calls ──

/// Wide text at a whole address (a 64-bit program's may be above 4 GiB,
/// #2028).
fn read_wide(memory: &mut dyn GuestMemory, va: u64) -> String {
    super::read_text_at(memory, va, true)
}

/// Wide text of `length` characters (or up to its NUL when the length is
/// 0 or -1).
fn read_counted(memory: &mut dyn GuestMemory, va: u64, length: u32) -> String {
    if va == 0 {
        return String::new();
    }
    if length == 0 || length == u32::MAX {
        return read_wide(memory, va);
    }
    let bytes = memory.read_bytes_at(va, length.min(1 << 20) as usize * 2).unwrap_or_default();
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    // (Values, `p`; every address whole, `w`: a 64-bit program's may be
    // above 4 GiB; a HINTERNET whole too, `h`: OTW's fit 32 bits, one
    // above is none of them, `handle_arg`, #2028.)
    let p = |i: usize| a[i] as u32;
    let w = |i: usize| a[i];
    let h = |i: usize| handle_arg(a[i]);
    let result = |r: Result<(), u32>| match r {
        Ok(()) => 1,
        Err(code) => fail(ctx, code),
    };
    Some(match name {
        // (agent, access type, proxy, bypass, flags)
        "WinHttpOpen" => {
            let list = read_wide(memory, w(2));
            let bypass = read_wide(memory, w(3));
            let Some(proxy) = proxy_of(p(1), list, bypass) else {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            };
            let session = Session { agent: read_wide(memory, w(0)), proxy };
            with_handles(ctx, |handles| {
                let handle = handles.add(Item::Session(session), None);
                if let Some(entry) = handles.entries.get_mut(&handle) {
                    entry.asynchronous = p(4) & FLAG_ASYNC != 0;
                }
                u64::from(handle)
            })
        }
        // (session, server, port, reserved)
        "WinHttpConnect" => {
            let host = read_wide(memory, w(1));
            let session = h(0);
            let connect = with_handles(ctx, |handles| match handles.get(session).map(|e| &e.item) {
                Some(Item::Session(_)) if host.is_empty() => Err(ERROR_WINHTTP_INVALID_URL),
                Some(Item::Session(_)) => Ok(handles.add(Item::Connect(Connect { session, host, port: p(2) as u16 }), Some(session))),
                Some(_) => Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            });
            match connect {
                Ok(handle) => u64::from(handle),
                Err(code) => fail(ctx, code),
            }
        }
        // (connection, verb, object, version, referrer, accept types, flags)
        "WinHttpOpenRequest" => {
            let verb = read_wide(memory, w(1));
            let mut object = read_wide(memory, w(2));
            if object.is_empty() {
                object = "/".into();
            } else if !object.starts_with('/') && !object.contains("://") {
                object.insert(0, '/');
            }
            let version = read_wide(memory, w(3));
            let referrer = read_wide(memory, w(4));
            let mut accept = Vec::new();
            if w(5) != 0 {
                let size = u64::from(memory.ptr_size());
                for i in 0..64 {
                    // (The array's strings whole too.)
                    let item = memory.read_ptr_at(w(5) + i * size).unwrap_or(0);
                    if item == 0 {
                        break;
                    }
                    accept.push(read_wide(memory, item));
                }
            }
            let secure = p(6) & FLAG_SECURE != 0;
            let connect = h(0);
            let opened = with_handles(ctx, |handles| {
                let (session, host, port) = match handles.get(connect).map(|e| &e.item) {
                    Some(Item::Connect(c)) => (c.session, c.host.clone(), c.port),
                    Some(_) => return Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE),
                    None => return Err(ERROR_INVALID_HANDLE),
                };
                let mut headers = Headers::default();
                if let Some(Item::Session(s)) = handles.get(session).map(|e| &e.item) {
                    if !s.agent.is_empty() {
                        headers.set("User-Agent", &s.agent);
                    }
                }
                if !accept.is_empty() {
                    headers.set("Accept", &accept.join(", "));
                }
                if !referrer.is_empty() {
                    headers.set("Referer", &referrer);
                }
                let port = if port == 0 { if secure { 443 } else { 80 } } else { port };
                let url = HttpUrl { secure, host, port, user: String::new(), password: String::new(), object: url::escape_spaces(&object) };
                let request = Request {
                    connect,
                    session,
                    verb: if verb.is_empty() { "GET".into() } else { verb },
                    url,
                    version: if version.is_empty() { "HTTP/1.1".into() } else { version },
                    headers,
                    proxy: None,
                    stage: Stage::Opened,
                    auth: auth::Auth::default(),
                    upgrade: None,
                };
                Ok(handles.add(Item::Request(request), Some(connect)))
            });
            match opened {
                Ok(handle) => u64::from(handle),
                Err(code) => fail(ctx, code),
            }
        }
        // (request, headers, length, modifiers): WINHTTP_ADDREQ_FLAG_*
        // are WinINet's HTTP_ADDREQ_FLAG_*.
        "WinHttpAddRequestHeaders" => {
            let text = read_counted(memory, w(1), p(2));
            if text.trim().is_empty() {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            result(with_handles(ctx, |handles| {
                handles.request_mut(h(0))?.headers.add_lines(&text, p(3)).map_err(|e| match e {
                    http::HeaderError::Exists => errors::HEADER_ALREADY_EXISTS,
                    http::HeaderError::NotFound => errors::HEADER_NOT_FOUND,
                    http::HeaderError::Invalid => ERROR_INVALID_PARAMETER,
                })
            }))
        }
        // (request, headers, their length, optional data, its length,
        // total length, context)
        "WinHttpSendRequest" => {
            let handle = h(0);
            let extra = read_counted(memory, w(1), p(2));
            let first = if w(3) != 0 && p(4) != 0 { memory.read_bytes_at(w(3), p(4).min(64 << 20) as usize).unwrap_or_default() } else { Vec::new() };
            let total = if p(5) == IGNORE_TOTAL_LENGTH && p(4) == 0 { Some(0) } else { Some(u64::from(p(5).max(p(4)))) };
            let prepared = with_handles(ctx, |handles| {
                let entry = handles.get_mut(handle).ok_or(ERROR_INVALID_HANDLE)?;
                entry.context = a[6];
                let Item::Request(request) = &mut entry.item else {
                    return Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE);
                };
                if matches!(request.stage, Stage::Busy) {
                    return Err(ERROR_WINHTTP_INCORRECT_HANDLE_STATE);
                }
                let mut headers = request.headers.clone();
                if !extra.is_empty() {
                    headers.add_lines(&extra, http::ADD).map_err(|_| ERROR_INVALID_PARAMETER)?;
                }
                // The body's length, when more of it is written later.
                if total.is_some_and(|total| total > first.len() as u64) {
                    headers.set("Content-Length", &total.unwrap_or(0).to_string());
                }
                request.headers = headers;
                request.stage = Stage::Writing { body: first, total };
                Ok(())
            });
            if let Err(code) = prepared {
                return Some(fail(ctx, code));
            }
            if asynchronous(ctx, handle) {
                queue(ctx, memory, handle, Op::Send);
                1
            } else {
                result(send_work(ctx, handle))
            }
        }
        // (request, buffer, count, &written)
        "WinHttpWriteData" => {
            let handle = h(0);
            let data = memory.read_bytes_at(w(1), p(2).min(64 << 20) as usize).unwrap_or_default();
            match write_work(ctx, handle, &data) {
                Ok(written) => {
                    if asynchronous(ctx, handle) {
                        queue(ctx, memory, handle, Op::Write(written));
                    } else if w(3) != 0 {
                        let _ = memory.write_u32_at(w(3), written);
                    }
                    1
                }
                Err(code) => fail(ctx, code),
            }
        }
        // (request, reserved)
        "WinHttpReceiveResponse" => {
            let handle = h(0);
            if let Err(code) = with_handles(ctx, |handles| handles.request_mut(handle).map(|_| ())) {
                return Some(fail(ctx, code));
            }
            if asynchronous(ctx, handle) {
                queue(ctx, memory, handle, Op::Receive);
                1
            } else {
                result(receive_work(ctx, handle))
            }
        }
        // (request, &available): asynchronously the count comes with
        // DATA_AVAILABLE.
        "WinHttpQueryDataAvailable" => {
            let handle = h(0);
            if asynchronous(ctx, handle) {
                if let Err(code) = with_handles(ctx, |handles| handles.request_mut(handle).map(|_| ())) {
                    return Some(fail(ctx, code));
                }
                queue(ctx, memory, handle, Op::QueryData);
                return Some(1);
            }
            match available_work(ctx, handle) {
                Ok(count) => {
                    if w(1) != 0 {
                        let _ = memory.write_u32_at(w(1), count);
                    }
                    1
                }
                Err(code) => fail(ctx, code),
            }
        }
        // (request, buffer, count, &read)
        "WinHttpReadData" => {
            let handle = h(0);
            if w(3) != 0 {
                let _ = memory.write_u32_at(w(3), 0);
            }
            if asynchronous(ctx, handle) {
                if let Err(code) = with_handles(ctx, |handles| handles.request_mut(handle).map(|_| ())) {
                    return Some(fail(ctx, code));
                }
                queue(ctx, memory, handle, Op::Read { buffer: a[1], size: p(2) });
                return Some(1);
            }
            match read_work(ctx, handle, p(2)) {
                Ok(bytes) => {
                    if !bytes.is_empty() && memory.write_bytes_at(w(1), &bytes).is_none() {
                        return Some(fail(ctx, ERROR_INVALID_PARAMETER));
                    }
                    if w(3) != 0 {
                        let _ = memory.write_u32_at(w(3), bytes.len() as u32);
                    }
                    1
                }
                Err(code) => fail(ctx, code),
            }
        }
        // (request, info level and flags, name, buffer, &length, &index)
        "WinHttpQueryHeaders" => result(query_headers(ctx, memory, h(0), p(1), w(2), w(3), w(4), w(5))),
        "WinHttpCloseHandle" => {
            let handle = h(0);
            // An asynchronous handle whose callback wants HANDLE_CLOSING
            // gets it last, on its callback thread; others go now.
            let later = with_handles(ctx, |handles| {
                let entry = handles.get_mut(handle)?;
                // A WebSocket's waits end.
                if let Item::WebSocket(socket) = &entry.item {
                    socket.connection.cancel();
                }
                let later = entry.asynchronous && entry.callback != 0 && entry.notify & STATUS_HANDLE_CLOSING != 0;
                if later || entry.worker || entry.send_worker {
                    // Its threads end once their operations under way are
                    // done (HANDLE_CLOSING last, when wanted).
                    entry.closing = true;
                    entry.queue.clear();
                    entry.send_queue.clear();
                } else {
                    handles.entries.remove(&handle);
                }
                Some(later)
            });
            match later {
                Some(true) => {
                    queue(ctx, memory, handle, Op::Close);
                    1
                }
                Some(false) => 1,
                None => fail(ctx, ERROR_INVALID_HANDLE),
            }
        }
        // (handle, callback, notification flags, reserved): the callback
        // before, or WINHTTP_INVALID_STATUS_CALLBACK.
        "WinHttpSetStatusCallback" => {
            let previous = with_handles(ctx, |handles| {
                let entry = handles.get_mut(h(0))?;
                entry.notify = p(2);
                Some(core::mem::replace(&mut entry.callback, a[1]))
            });
            match previous {
                Some(previous) => previous,
                None => {
                    fail(ctx, ERROR_INVALID_HANDLE);
                    if memory.ptr_size() == 8 { u64::MAX } else { u64::from(u32::MAX) }
                }
            }
        }
        // (handle, resolve, connect, send, receive): -1 is infinite.
        "WinHttpSetTimeouts" => {
            if (1..=4).any(|i| (p(i) as i32) < -1) {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            result(with_handles(ctx, |handles| {
                let entry = handles.get_mut(h(0)).ok_or(ERROR_INVALID_HANDLE)?;
                for (option, i) in [(OPTION_RESOLVE_TIMEOUT, 1), (OPTION_CONNECT_TIMEOUT, 2), (OPTION_SEND_TIMEOUT, 3), (OPTION_RECEIVE_TIMEOUT, 4)] {
                    entry.options.insert(option, p(i));
                }
                Ok(())
            }))
        }
        // (handle, option, buffer, length)
        "WinHttpSetOption" => result(set_option(ctx, memory, h(0), p(1), w(2), p(3))),
        // (handle, option, buffer, &length)
        "WinHttpQueryOption" => result(query_option(ctx, memory, h(0), p(1), w(2), w(3))),
        // (url, length, flags, URL_COMPONENTS)
        "WinHttpCrackUrl" => {
            let scheme = |number: i32| match number {
                url::SCHEME_HTTP => Some(SCHEME_HTTP),
                url::SCHEME_HTTPS => Some(SCHEME_HTTPS),
                _ => None,
            };
            if w(0) == 0 || w(3) == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            if !read_counted(memory, w(0), p(1)).contains(':') {
                return Some(fail(ctx, ERROR_WINHTTP_UNRECOGNIZED_SCHEME));
            }
            result(super::inet::crack_url_as_at(memory, w(0), p(1), p(2), w(3), true, scheme))
        }
        // (URL_COMPONENTS, flags, buffer, &length in characters)
        "WinHttpCreateUrl" => result(create_url(memory, w(0), w(2), w(3))),
        CALLBACK_THREAD => u64::from(callback_thread(ctx, memory, p(0))),
        _ => return auth::call(ctx, memory, name, a).or_else(|| websocket::call(ctx, memory, name, a)).or_else(|| resolver::call(ctx, memory, name, a)),
    })
}

/// WinHttpQueryHeaders: WINHTTP_QUERY_* are HttpQueryInfo's levels and
/// flags; the header's name for WINHTTP_QUERY_CUSTOM comes on its own.
#[allow(clippy::too_many_arguments)]
fn query_headers(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, info: u32, name: u64, buffer: u64, length: u64, index_at: u64) -> Result<(), u32> {
    use super::inet::{header_info, write_header_info_at, HeaderSource};
    if length == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let index = if index_at != 0 { memory.read_u32_at(index_at).unwrap_or(0) as usize } else { 0 };
    let custom = read_wide(memory, name);
    let (text, indexed) = with_handles(ctx, |handles| {
        let entry = handles.get(handle).ok_or(ERROR_INVALID_HANDLE)?;
        let Item::Request(request) = &entry.item else {
            return Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE);
        };
        let head = match &request.stage {
            Stage::Answered(answer) => Some(&answer.head),
            _ => None,
        };
        header_info(&HeaderSource { verb: &request.verb, url: &request.url, version: &request.version, headers: &request.headers, head }, info, &custom, index)
    })?;
    write_header_info_at(memory, &text, info, buffer, length, true)?;
    if indexed && index_at != 0 {
        let _ = memory.write_u32_at(index_at, index as u32 + 1);
    }
    Ok(())
}

/// WINHTTP_PROXY_INFO at `at`: its proxy (it and its strings whole).
fn read_proxy_info(memory: &mut dyn GuestMemory, at: u64) -> Option<Proxy> {
    let size = u64::from(memory.ptr_size());
    let access = memory.read_u32_at(at)?;
    let list_at = memory.read_ptr_at(at + size).unwrap_or(0);
    let bypass_at = memory.read_ptr_at(at + 2 * size).unwrap_or(0);
    proxy_of(access, read_wide(memory, list_at), read_wide(memory, bypass_at))
}

/// WinHttpSetOption on a handle (or, with none, the process's: taken).
fn set_option(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, option: u32, buffer: u64, length: u32) -> Result<(), u32> {
    if handle == 0 {
        return Ok(());
    }
    if !with_handles(ctx, |handles| handles.get(handle).is_some()) {
        return Err(ERROR_INVALID_HANDLE);
    }
    match option {
        OPTION_CONTEXT_VALUE => {
            let value = memory.read_ptr_at(buffer).unwrap_or(0);
            with_handles(ctx, |handles| handles.get_mut(handle).map(|e| e.context = value).ok_or(ERROR_INVALID_HANDLE))
        }
        OPTION_PROXY => {
            let proxy = read_proxy_info(memory, buffer).ok_or(ERROR_INVALID_PARAMETER)?;
            with_handles(ctx, |handles| match handles.get_mut(handle).map(|e| &mut e.item) {
                Some(Item::Session(session)) => {
                    session.proxy = proxy;
                    Ok(())
                }
                Some(Item::Request(request)) => {
                    request.proxy = Some(proxy);
                    Ok(())
                }
                Some(_) => Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            })
        }
        OPTION_USER_AGENT => {
            let agent = read_counted(memory, buffer, length);
            with_handles(ctx, |handles| match handles.get_mut(handle).map(|e| &mut e.item) {
                Some(Item::Session(session)) => {
                    session.agent = agent;
                    Ok(())
                }
                Some(_) => Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            })
        }
        // Names and passwords, answering a challenge (#641).
        OPTION_USERNAME..=OPTION_PROXY_PASSWORD => {
            let text = read_counted(memory, buffer, length);
            auth::set_option(ctx, handle, option, text)
        }
        // A request's upgrade to a WebSocket (#640): no value.
        OPTION_UPGRADE_TO_WEB_SOCKET => with_handles(ctx, |handles| {
            let request = handles.request_mut(handle)?;
            if request.upgrade.is_none() {
                request.upgrade = Some(String::new());
            }
            Ok(())
        }),
        OPTION_HANDLE_TYPE | OPTION_PARENT_HANDLE | OPTION_URL | OPTION_CALLBACK | OPTION_SECURITY_KEY_BITNESS | OPTION_HTTP_PROTOCOL_USED => {
            Err(errors::OPTION_NOT_SETTABLE)
        }
        // A DWORD option (timeouts, security flags, the redirect policy,
        // features, protocols...): kept, the ones OTW uses used.
        _ => {
            if buffer == 0 || length < 4 {
                // A pointer-sized option or one with no value (a client
                // certificate of NULL): taken.
                return Ok(());
            }
            let value = memory.read_u32_at(buffer).unwrap_or(0);
            with_handles(ctx, |handles| {
                let entry = handles.get_mut(handle).ok_or(ERROR_INVALID_HANDLE)?;
                entry.options.insert(option, value);
                Ok(())
            })
        }
    }
}

/// WinHttpQueryOption on a handle.
fn query_option(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, option: u32, buffer: u64, length: u64) -> Result<(), u32> {
    enum Value {
        Number(u32),
        Pointer(u64),
        Text(String),
        Proxy(u32, Option<String>, Option<String>),
    }
    if length == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let value = with_handles(ctx, |handles| {
        let entry = handles.get(handle).ok_or(ERROR_INVALID_HANDLE)?;
        let request = match &entry.item {
            Item::Request(request) => Some(request),
            _ => None,
        };
        let secure = request.is_some_and(|r| r.url.secure);
        Ok::<_, u32>(match option {
            OPTION_HANDLE_TYPE => Value::Number(entry.item.kind()),
            OPTION_PARENT_HANDLE => Value::Pointer(u64::from(entry.item.parent())),
            OPTION_CONTEXT_VALUE => Value::Pointer(entry.context),
            OPTION_CALLBACK => Value::Pointer(entry.callback),
            OPTION_EXTENDED_ERROR | OPTION_HTTP_PROTOCOL_USED => Value::Number(0),
            OPTION_USER_AGENT => match &entry.item {
                Item::Session(session) => Value::Text(session.agent.clone()),
                _ => return Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE),
            },
            OPTION_USERNAME..=OPTION_PROXY_PASSWORD => match &entry.item {
                Item::Request(request) => Value::Text(request.auth.option(option)),
                _ => return Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE),
            },
            OPTION_URL => match &entry.item {
                Item::Request(request) => match &request.stage {
                    Stage::Answered(answer) | Stage::Sent(answer) => Value::Text(answer.url.text()),
                    _ => Value::Text(request.url.text()),
                },
                _ => return Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE),
            },
            // SECURITY_FLAG_SECURE and SECURITY_FLAG_STRENGTH_STRONG for
            // https, with the program's own.
            OPTION_SECURITY_FLAGS => {
                let own = handles.option(handle, option).unwrap_or(0);
                Value::Number(own | if secure { 0x1 | 0x2000_0000 } else { 0 })
            }
            OPTION_SECURITY_KEY_BITNESS => Value::Number(if secure { 256 } else { 0 }),
            OPTION_PROXY => {
                let proxy = request.and_then(|r| r.proxy.clone()).or_else(|| {
                    let session = request.map_or(handle, |r| r.session);
                    match handles.get(session).map(|e| &e.item) {
                        Some(Item::Session(s)) => Some(s.proxy.clone()),
                        _ => None,
                    }
                });
                match proxy {
                    Some(Proxy::Named { list, bypass }) => Value::Proxy(NAMED_PROXY, Some(list), Some(bypass).filter(|b| !b.is_empty())),
                    _ => Value::Proxy(NO_PROXY, None, None),
                }
            }
            OPTION_CONNECT_TIMEOUT => Value::Number(handles.option(handle, option).unwrap_or(DEFAULT_CONNECT_MS)),
            OPTION_SEND_TIMEOUT => Value::Number(handles.option(handle, option).unwrap_or(DEFAULT_SEND_MS)),
            OPTION_RECEIVE_TIMEOUT | OPTION_RECEIVE_RESPONSE_TIMEOUT => Value::Number(handles.option(handle, option).unwrap_or(DEFAULT_RECEIVE_MS)),
            OPTION_RESOLVE_TIMEOUT => Value::Number(handles.option(handle, option).unwrap_or(0)),
            // Measured (#651): MEDIUM until the program sets it.
            auth::OPTION_AUTOLOGON_POLICY => Value::Number(handles.option(handle, option).unwrap_or(auth::AUTOLOGON_MEDIUM)),
            _ => match handles.option(handle, option) {
                Some(value) => Value::Number(value),
                None => return Err(ERROR_WINHTTP_INVALID_OPTION),
            },
        })
    })?;
    let size = memory.ptr_size();
    match value {
        Value::Number(number) => super::inet::write_option_checked_at(memory, buffer, length, &number.to_le_bytes()),
        Value::Pointer(pointer) => {
            let bytes = if size == 8 { pointer.to_le_bytes().to_vec() } else { (pointer as u32).to_le_bytes().to_vec() };
            super::inet::write_option_checked_at(memory, buffer, length, &bytes)
        }
        Value::Text(text) => {
            // In bytes, without the NUL (with it, when asking for room).
            let units = text.encode_utf16().count() as u32;
            let room = memory.read_u32_at(length).unwrap_or(0);
            if buffer == 0 || room < (units + 1) * 2 {
                let _ = memory.write_u32_at(length, (units + 1) * 2);
                return Err(ERROR_INSUFFICIENT_BUFFER);
            }
            super::write_text_at(memory, buffer, &text, true);
            let _ = memory.write_u32_at(length, units * 2);
            Ok(())
        }
        // WINHTTP_PROXY_INFO, its strings GlobalAlloc'd for the caller.
        Value::Proxy(access, list, bypass) => {
            let room = memory.read_u32_at(length).unwrap_or(0);
            let _ = memory.write_u32_at(length, 3 * size);
            if buffer == 0 || room < 3 * size {
                return Err(ERROR_INSUFFICIENT_BUFFER);
            }
            let text = |memory: &mut dyn GuestMemory, t: Option<String>| -> u64 {
                let Some(t) = t else { return 0 };
                let va = super::alloc(ctx, (t.encode_utf16().count() as u32 + 1) * 2);
                if va != 0 {
                    super::write_text(memory, va, &t, true);
                }
                u64::from(va)
            };
            let list = text(memory, list);
            let bypass = text(memory, bypass);
            let _ = memory.write_u32_at(buffer, access);
            let _ = memory.write_ptr_at(buffer + u64::from(size), list);
            let _ = memory.write_ptr_at(buffer + 2 * u64::from(size), bypass);
            Ok(())
        }
    }
}

/// (pointer, length) offsets of URL_COMPONENTS' parts: scheme, host,
/// user, password, path, extra; and of nScheme and nPort.
fn url_fields(size: u32) -> ([(u32, u32); 6], u32, u32) {
    let field = |slot: u32| {
        if size == 8 {
            (8 + slot * 16, 16 + slot * 16)
        } else {
            let at = 4 + slot * 8 + if slot >= 1 { 4 } else { 0 } + if slot >= 2 { 4 } else { 0 };
            (at, at + 4)
        }
    };
    let (scheme_number, port) = if size == 8 { (20, 36) } else { (12, 24) };
    ([field(0), field(1), field(2), field(3), field(4), field(5)], scheme_number, port)
}

/// The URL URL_COMPONENTS at `at` make, or None when it has no host.
pub fn url_of_components(memory: &mut dyn GuestMemory, at: u64) -> Option<String> {
    let size = memory.ptr_size();
    let (fields, scheme_at, port_at) = url_fields(size);
    let mut parts: Vec<String> = Vec::new();
    for (pointer_at, length_at) in fields {
        // (Its parts' pointers whole, as the structure is.)
        let pointer = memory.read_ptr_at(at + u64::from(pointer_at)).unwrap_or(0);
        let length = memory.read_u32_at(at + u64::from(length_at)).unwrap_or(0);
        parts.push(if pointer == 0 { String::new() } else { read_counted(memory, pointer, length) });
    }
    let [scheme, host, user, password, path, extra]: [String; 6] = parts.try_into().ok()?;
    let number = memory.read_u32_at(at + u64::from(scheme_at)).unwrap_or(0) as i32;
    let scheme = if scheme.is_empty() {
        match number {
            SCHEME_HTTPS => "https".to_string(),
            _ => "http".to_string(),
        }
    } else {
        scheme.to_ascii_lowercase()
    };
    if host.is_empty() {
        return None;
    }
    let port = memory.read_bytes_at(at + u64::from(port_at), 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    let default = match scheme.as_str() {
        "https" => 443,
        "http" => 80,
        _ => 0,
    };
    let mut text = format!("{scheme}://");
    if !user.is_empty() {
        text.push_str(&user);
        if !password.is_empty() {
            text.push(':');
            text.push_str(&password);
        }
        text.push('@');
    }
    text.push_str(&host);
    if port != 0 && port != default {
        text.push_str(&format!(":{port}"));
    }
    if !path.is_empty() && !path.starts_with('/') {
        text.push('/');
    }
    text.push_str(&path);
    text.push_str(&extra);
    Some(text)
}

/// WinHttpCreateUrl: the URL in `buffer`, `*length` characters of room
/// (the length written without its NUL, or the room needed with it).
fn create_url(memory: &mut dyn GuestMemory, components: u64, buffer: u64, length: u64) -> Result<(), u32> {
    if components == 0 || length == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let text = url_of_components(memory, components).ok_or(ERROR_INVALID_PARAMETER)?;
    let units = text.encode_utf16().count() as u32;
    let room = memory.read_u32_at(length).unwrap_or(0);
    if buffer == 0 || room < units + 1 {
        let _ = memory.write_u32_at(length, units + 1);
        return Err(ERROR_INSUFFICIENT_BUFFER);
    }
    super::write_text_at(memory, buffer, &text, true);
    let _ = memory.write_u32_at(length, units);
    Ok(())
}

#[cfg(all(test, feature = "std"))]
mod tests;

#[cfg(all(test, feature = "std"))]
mod high_tests;
