#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::inet::client::tests::{tls_server, trust_test_authority, Server};
use crate::win32::nt6::testing::{call, call32, last_error, read_wide, wide, x64, x86, Calls, Sparse};

/// Where a test's strings go.
const TEXT: u32 = 0x1_0000;

/// A wide string in the test's memory at `at`.
fn text(m: &mut dyn GuestMemory, at: u32, t: &str) -> u64 {
    let _ = m.write_bytes(at, &wide(t));
    u64::from(at)
}

/// A server answering `body` with a Content-Type, keeping the requests.
fn hello(body: &'static str) -> Server {
    Server::start(move |_| format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nX-Two: a\r\nX-Two: b\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes())
}

/// WinHttpOpen, WinHttpConnect and WinHttpOpenRequest(verb, object) for
/// `host:port`: the three handles.
fn open(ctx: &ApiContext, m: &mut Sparse, access: u32, proxy: &str, host: &str, port: u16, verb: &str, object: &str, flags: u32) -> (u64, u64, u64) {
    let agent = text(m, TEXT, "OTW-Test/1.0");
    let proxy = if proxy.is_empty() { 0 } else { text(m, TEXT + 0x100, proxy) };
    let session = call(ctx, m, "WinHttpOpen", &[agent, u64::from(access), proxy, 0, 0]);
    assert_ne!(session, 0, "WinHttpOpen: {}", last_error(ctx));
    let host = text(m, TEXT + 0x200, host);
    let connect = call(ctx, m, "WinHttpConnect", &[session, host, u64::from(port), 0]);
    assert_ne!(connect, 0, "WinHttpConnect: {}", last_error(ctx));
    let verb = text(m, TEXT + 0x300, verb);
    let object = text(m, TEXT + 0x400, object);
    // Accept types: one, then the list's end.
    let accept = text(m, TEXT + 0x500, "text/*");
    let _ = m.write_u64(TEXT + 0x600, accept);
    let _ = m.write_u64(TEXT + 0x608, 0);
    let request = call(ctx, m, "WinHttpOpenRequest", &[connect, verb, object, 0, 0, u64::from(TEXT + 0x600), u64::from(flags)]);
    assert_ne!(request, 0, "WinHttpOpenRequest: {}", last_error(ctx));
    (session, connect, request)
}

/// WinHttpQueryHeaders of `level` as text ("" when it fails).
fn header(ctx: &ApiContext, m: &mut Sparse, request: u64, level: u32, name: &str) -> String {
    let name = if name.is_empty() { 0 } else { text(m, TEXT + 0x700, name) };
    let _ = m.write_u32(0x900, 0x400);
    if call(ctx, m, "WinHttpQueryHeaders", &[request, u64::from(level), name, 0x2000, 0x900, 0]) == 0 {
        return String::new();
    }
    let bytes = m.read_u32(0x900).unwrap();
    assert_eq!(bytes % 2, 0, "a length in bytes");
    read_wide(m, 0x2000)
}

/// The whole body, by WinHttpQueryDataAvailable and WinHttpReadData.
fn body(ctx: &ApiContext, m: &mut Sparse, request: u64) -> Vec<u8> {
    let mut all = Vec::new();
    loop {
        assert_eq!(call(ctx, m, "WinHttpQueryDataAvailable", &[request, 0x910]), 1, "{}", last_error(ctx));
        let available = m.read_u32(0x910).unwrap();
        assert_eq!(call(ctx, m, "WinHttpReadData", &[request, 0x4000, 7, 0x914]), 1, "{}", last_error(ctx));
        let read = m.read_u32(0x914).unwrap();
        assert!(read <= 7);
        if available == 0 {
            assert_eq!(read, 0);
            return all;
        }
        all.extend(m.read_bytes(0x4000, read as usize).unwrap());
    }
}

#[test]
fn a_synchronous_request_gets_its_status_headers_and_body() {
    let (ctx, mut m) = x64();
    let server = hello("hello world");
    let (session, connect, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", server.port, "GET", "/a?b=1", 0);
    let extra = text(&mut m, TEXT + 0x800, "X-Test: 1\r\n");
    assert_eq!(call(&ctx, &mut m, "WinHttpAddRequestHeaders", &[request, extra, u64::from(u32::MAX), u64::from(http::ADD)]), 1);
    // Before it is sent: the request's own headers only.
    assert_eq!(header(&ctx, &mut m, request, 19, ""), "");
    assert_eq!(last_error(&ctx), ERROR_WINHTTP_INCORRECT_HANDLE_STATE);
    assert_eq!(header(&ctx, &mut m, request, 0x8000_0000 | 65535, "X-Test"), "1");
    assert_eq!(call(&ctx, &mut m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0x55]), 1, "{}", last_error(&ctx));
    assert_eq!(call(&ctx, &mut m, "WinHttpReceiveResponse", &[request, 0]), 1);
    // The status as a number, the status line's parts and the headers.
    let _ = m.write_u32(0x900, 4);
    assert_eq!(call(&ctx, &mut m, "WinHttpQueryHeaders", &[request, u64::from(19u32 | 0x2000_0000), 0, 0x2000, 0x900, 0]), 1);
    assert_eq!(m.read_u32(0x2000), Some(200));
    assert_eq!(header(&ctx, &mut m, request, 20, ""), "OK");
    assert_eq!(header(&ctx, &mut m, request, 1, ""), "text/plain");
    assert!(header(&ctx, &mut m, request, 22, "").starts_with("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n"));
    assert_eq!(header(&ctx, &mut m, request, 65535, "x-two"), "a");
    // The size asked first: ERROR_INSUFFICIENT_BUFFER with the bytes
    // needed, its NUL counted.
    let _ = m.write_u32(0x900, 0);
    assert_eq!(call(&ctx, &mut m, "WinHttpQueryHeaders", &[request, 1, 0, 0, 0x900, 0]), 0);
    assert_eq!(last_error(&ctx), ERROR_INSUFFICIENT_BUFFER);
    assert_eq!(m.read_u32(0x900), Some(22));
    // An index walks the headers of one name.
    let name = text(&mut m, TEXT + 0x700, "X-Two");
    let _ = m.write_u32(0x904, 1);
    let _ = m.write_u32(0x900, 0x400);
    assert_eq!(call(&ctx, &mut m, "WinHttpQueryHeaders", &[request, 65535, name, 0x2000, 0x900, 0x904]), 1);
    assert_eq!(read_wide(&mut m, 0x2000), "b");
    assert_eq!(m.read_u32(0x904), Some(2));
    assert_eq!(call(&ctx, &mut m, "WinHttpQueryHeaders", &[request, 65535, name, 0x2000, 0x900, 0x904]), 0);
    assert_eq!(last_error(&ctx), errors::HEADER_NOT_FOUND);
    assert_eq!(body(&ctx, &mut m, request), b"hello world");
    let seen = server.requests.lock().unwrap()[0].clone();
    assert!(seen.starts_with("GET /a?b=1 HTTP/1.1\r\nHost: 127.0.0.1:"), "{seen}");
    for line in ["User-Agent: OTW-Test/1.0\r\n", "Accept: text/*\r\n", "X-Test: 1\r\n"] {
        assert!(seen.contains(line), "{line} in {seen}");
    }
    // Synchronous: no thread, no callback.
    for handle in [request, connect, session] {
        assert_eq!(call(&ctx, &mut m, "WinHttpCloseHandle", &[handle]), 1);
    }
    assert_eq!(call(&ctx, &mut m, "WinHttpCloseHandle", &[request]), 0);
    assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
}

#[test]
fn a_body_written_after_the_request_goes_with_it() {
    let (ctx, mut m) = x64();
    let server = Server::start(|request| {
        let body = request.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
        format!("HTTP/1.1 201 Created\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    });
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", server.port, "POST", "upload", 0);
    let _ = m.write_bytes(0x3000, b"abcdefg");
    // Three bytes with the request, of seven: the rest written.
    assert_eq!(call(&ctx, &mut m, "WinHttpSendRequest", &[request, 0, 0, 0x3000, 3, 7, 0]), 1);
    assert!(server.requests.lock().unwrap().is_empty(), "sent once its body is all there");
    assert_eq!(call(&ctx, &mut m, "WinHttpWriteData", &[request, 0x3003, 4, 0x920]), 1);
    assert_eq!(m.read_u32(0x920), Some(4));
    assert_eq!(call(&ctx, &mut m, "WinHttpReceiveResponse", &[request, 0]), 1, "{}", last_error(&ctx));
    assert_eq!(header(&ctx, &mut m, request, 19, ""), "201");
    assert_eq!(body(&ctx, &mut m, request), b"abcdefg");
    let seen = server.requests.lock().unwrap()[0].clone();
    assert!(seen.starts_with("POST /upload HTTP/1.1\r\n") && seen.contains("Content-Length: 7\r\n") && seen.ends_with("abcdefg"), "{seen}");
    // Writing after the response came: the wrong state.
    assert_eq!(call(&ctx, &mut m, "WinHttpWriteData", &[request, 0x3000, 1, 0x920]), 0);
    assert_eq!(last_error(&ctx), ERROR_WINHTTP_INCORRECT_HANDLE_STATE);
}

#[test]
fn https_checks_the_certificate_unless_the_program_says_not_to() {
    let drive = crate::win32::netcfg::tests::Drive::new("winhttp-tls");
    let (ctx, mut m) = x64();
    let port = tls_server(b"secret");
    // A test authority's certificate, not trusted: a secure failure.
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "localhost", port, "GET", "/", FLAG_SECURE);
    assert_eq!(call(&ctx, &mut m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), 0);
    assert_eq!(last_error(&ctx), ERROR_WINHTTP_SECURE_FAILURE);
    // SECURITY_FLAG_IGNORE_UNKNOWN_CA.
    let _ = m.write_u32(0x930, 0x100);
    assert_eq!(call(&ctx, &mut m, "WinHttpSetOption", &[request, u64::from(OPTION_SECURITY_FLAGS), 0x930, 4]), 1);
    assert_eq!(call(&ctx, &mut m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), 1, "{}", last_error(&ctx));
    assert_eq!(call(&ctx, &mut m, "WinHttpReceiveResponse", &[request, 0]), 1);
    assert_eq!(body(&ctx, &mut m, request), b"secret");
    // Trusted: as it is.
    trust_test_authority(&drive.0);
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", port, "GET", "/", FLAG_SECURE);
    assert_eq!(call(&ctx, &mut m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), 1, "{}", last_error(&ctx));
    assert_eq!(call(&ctx, &mut m, "WinHttpReceiveResponse", &[request, 0]), 1);
    assert_eq!(body(&ctx, &mut m, request), b"secret");
    // SECURITY_FLAG_SECURE, 128-bit strength; the key's bits.
    let _ = m.write_u32(0x900, 4);
    assert_eq!(call(&ctx, &mut m, "WinHttpQueryOption", &[request, u64::from(OPTION_SECURITY_FLAGS), 0x2000, 0x900]), 1);
    assert_eq!(m.read_u32(0x2000).map(|f| f & 0x2000_0001), Some(0x2000_0001));
}

#[test]
fn a_named_proxy_gets_the_whole_url_and_a_request_may_name_its_own() {
    let (ctx, mut m) = x64();
    let proxy = hello("via proxy");
    let named = format!("127.0.0.1:{}", proxy.port);
    // The session's proxy: a name the proxy resolves.
    let (_, _, request) = open(&ctx, &mut m, NAMED_PROXY, &named, "far.example.invalid", 0, "GET", "/x", 0);
    assert_eq!(call(&ctx, &mut m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), 1, "{}", last_error(&ctx));
    assert_eq!(call(&ctx, &mut m, "WinHttpReceiveResponse", &[request, 0]), 1);
    assert_eq!(body(&ctx, &mut m, request), b"via proxy");
    // The request's own (WINHTTP_OPTION_PROXY, as after
    // WinHttpGetProxyForUrl), on a session with none.
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "other.example.invalid", 8080, "GET", "/y", 0);
    let list = text(&mut m, TEXT + 0x900, &format!("http={named}"));
    let _ = m.write_u32(0x940, NAMED_PROXY);
    let _ = m.write_u64(0x948, list);
    let _ = m.write_u64(0x950, 0);
    assert_eq!(call(&ctx, &mut m, "WinHttpSetOption", &[request, u64::from(OPTION_PROXY), 0x940, 24]), 1);
    assert_eq!(call(&ctx, &mut m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), 1, "{}", last_error(&ctx));
    // Read back: WINHTTP_PROXY_INFO, its strings the caller's.
    let _ = m.write_u32(0x900, 24);
    assert_eq!(call(&ctx, &mut m, "WinHttpQueryOption", &[request, u64::from(OPTION_PROXY), 0x2000, 0x900]), 1);
    assert_eq!(m.read_u32(0x2000), Some(NAMED_PROXY));
    let at = m.read_u64(0x2008).unwrap() as u32;
    assert_eq!(read_wide(&mut m, at), format!("http={named}"));
    let requests = proxy.requests.lock().unwrap().clone();
    assert!(requests[0].starts_with("GET http://far.example.invalid/x HTTP/1.1\r\n"), "{requests:?}");
    assert!(requests[1].starts_with("GET http://other.example.invalid:8080/y HTTP/1.1\r\n"), "{requests:?}");
}

#[test]
fn the_default_and_automatic_proxies_are_the_machines_and_the_users() {
    let _drive = crate::win32::netcfg::tests::Drive::new("winhttp-access");
    assert_eq!(proxy_of(DEFAULT_PROXY, String::new(), String::new()), Some(Proxy::Direct));
    assert_eq!(proxy_of(AUTOMATIC_PROXY, String::new(), String::new()), Some(Proxy::Direct));
    // `netsh winhttp set proxy`: the default.
    WinHttpDefault { proxy: Some("machine:3128".into()), bypass: Some("<local>".into()) }.save();
    assert_eq!(proxy_of(DEFAULT_PROXY, String::new(), String::new()), Some(Proxy::Named { list: "machine:3128".into(), bypass: "<local>".into() }));
    // The user's settings: the automatic one (Windows 8.1's).
    let user = crate::win32::netcfg::proxy::ProxySettings { enabled: true, server: Some("user:8080".into()), ..Default::default() };
    user.save_user("HKEY_CURRENT_USER");
    assert_eq!(proxy_of(AUTOMATIC_PROXY, String::new(), String::new()), Some(Proxy::Named { list: "user:8080".into(), bypass: String::new() }));
    let script = crate::win32::netcfg::proxy::ProxySettings { autoconfig: Some("http://wpad/wpad.dat".into()), ..user };
    script.save_user("HKEY_CURRENT_USER");
    assert!(matches!(proxy_of(AUTOMATIC_PROXY, String::new(), String::new()), Some(Proxy::AutoConfig { .. })));
    // A named proxy needs its name; access type 2 is no access type.
    assert_eq!(proxy_of(NAMED_PROXY, String::new(), String::new()), None);
    assert_eq!(proxy_of(2, String::new(), String::new()), None);
}

#[test]
fn redirects_follow_the_policy_and_the_url_is_the_last_one() {
    let (ctx, mut m) = x64();
    let server = Server::start(|request| {
        if request.starts_with("GET /old") {
            b"HTTP/1.1 302 Found\r\nLocation: /new\r\nContent-Length: 0\r\n\r\n".to_vec()
        } else {
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nnew".to_vec()
        }
    });
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", server.port, "GET", "/old", 0);
    assert_eq!(call(&ctx, &mut m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), 1);
    assert_eq!(call(&ctx, &mut m, "WinHttpReceiveResponse", &[request, 0]), 1);
    assert_eq!(header(&ctx, &mut m, request, 19, ""), "200");
    let _ = m.write_u32(0x900, 0x400);
    assert_eq!(call(&ctx, &mut m, "WinHttpQueryOption", &[request, u64::from(OPTION_URL), 0x2000, 0x900]), 1);
    assert_eq!(read_wide(&mut m, 0x2000), format!("http://127.0.0.1:{}/new", server.port));
    assert_eq!(m.read_u32(0x900), Some(read_wide(&mut m, 0x2000).len() as u32 * 2), "bytes, without the NUL");
    // WINHTTP_OPTION_REDIRECT_POLICY_NEVER, and WINHTTP_DISABLE_REDIRECTS.
    for (option, value) in [(OPTION_REDIRECT_POLICY, 0), (OPTION_DISABLE_FEATURE, DISABLE_REDIRECTS)] {
        let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", server.port, "GET", "/old", 0);
        let _ = m.write_u32(0x930, value);
        assert_eq!(call(&ctx, &mut m, "WinHttpSetOption", &[request, u64::from(option), 0x930, 4]), 1);
        assert_eq!(call(&ctx, &mut m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), 1);
        assert_eq!(call(&ctx, &mut m, "WinHttpReceiveResponse", &[request, 0]), 1);
        assert_eq!(header(&ctx, &mut m, request, 19, ""), "302");
    }
}

#[test]
fn options_are_kept_per_handle_and_inherited() {
    let (ctx, mut m) = x64();
    let (session, connect, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", 1, "GET", "/", 0);
    let number = |ctx: &ApiContext, m: &mut Sparse, handle: u64, option: u32| {
        let _ = m.write_u32(0x900, 8);
        let _ = m.write_u64(0x2000, 0);
        (call(ctx, m, "WinHttpQueryOption", &[handle, u64::from(option), 0x2000, 0x900]), m.read_u64(0x2000).unwrap())
    };
    assert_eq!(number(&ctx, &mut m, session, OPTION_HANDLE_TYPE), (1, u64::from(TYPE_SESSION)));
    assert_eq!(number(&ctx, &mut m, connect, OPTION_HANDLE_TYPE), (1, u64::from(TYPE_CONNECT)));
    assert_eq!(number(&ctx, &mut m, request, OPTION_HANDLE_TYPE), (1, u64::from(TYPE_REQUEST)));
    assert_eq!(number(&ctx, &mut m, request, OPTION_PARENT_HANDLE), (1, connect));
    assert_eq!(number(&ctx, &mut m, request, OPTION_CONNECT_TIMEOUT), (1, 60_000));
    // WinHttpSetTimeouts on the session: the request's too.
    assert_eq!(call(&ctx, &mut m, "WinHttpSetTimeouts", &[session, 0, 5000, 6000, 7000]), 1);
    assert_eq!(number(&ctx, &mut m, request, OPTION_CONNECT_TIMEOUT), (1, 5000));
    assert_eq!(number(&ctx, &mut m, request, OPTION_RECEIVE_TIMEOUT), (1, 7000));
    assert_eq!(call(&ctx, &mut m, "WinHttpSetTimeouts", &[session, 0, u64::from(u32::MAX - 1), 0, 0]), 0);
    assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
    // The context value, pointer-sized.
    let _ = m.write_u64(0x930, 0x1_2345_6789);
    assert_eq!(call(&ctx, &mut m, "WinHttpSetOption", &[request, u64::from(OPTION_CONTEXT_VALUE), 0x930, 8]), 1);
    assert_eq!(number(&ctx, &mut m, request, OPTION_CONTEXT_VALUE), (1, 0x1_2345_6789));
    // The agent, as text: its length in bytes, room asked for first.
    let _ = m.write_u32(0x900, 2);
    assert_eq!(call(&ctx, &mut m, "WinHttpQueryOption", &[session, u64::from(OPTION_USER_AGENT), 0x2000, 0x900]), 0);
    assert_eq!((last_error(&ctx), m.read_u32(0x900)), (ERROR_INSUFFICIENT_BUFFER, Some(26)));
    assert_eq!(call(&ctx, &mut m, "WinHttpQueryOption", &[session, u64::from(OPTION_USER_AGENT), 0x2000, 0x900]), 1);
    assert_eq!(read_wide(&mut m, 0x2000), "OTW-Test/1.0");
    assert_eq!(call(&ctx, &mut m, "WinHttpQueryOption", &[request, u64::from(OPTION_USER_AGENT), 0x2000, 0x900]), 0);
    assert_eq!(last_error(&ctx), ERROR_WINHTTP_INCORRECT_HANDLE_TYPE);
    // One that was never set; one that cannot be.
    assert_eq!(number(&ctx, &mut m, request, 4242).0, 0);
    assert_eq!(last_error(&ctx), ERROR_WINHTTP_INVALID_OPTION);
    assert_eq!(call(&ctx, &mut m, "WinHttpSetOption", &[request, u64::from(OPTION_HANDLE_TYPE), 0x930, 4]), 0);
    assert_eq!(last_error(&ctx), errors::OPTION_NOT_SETTABLE);
    // A DWORD option kept; the process's (no handle) taken.
    let _ = m.write_u32(0x930, 0xA00);
    assert_eq!(call(&ctx, &mut m, "WinHttpSetOption", &[session, 84, 0x930, 4]), 1);
    assert_eq!(number(&ctx, &mut m, request, 84), (1, 0xA00));
    assert_eq!(call(&ctx, &mut m, "WinHttpSetOption", &[0, 80, 0x930, 4]), 1);
    assert_eq!(call(&ctx, &mut m, "WinHttpSetOption", &[0x77, 80, 0x930, 4]), 0);
    assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
    // Wrong handle types.
    let host = text(&mut m, TEXT + 0x200, "h");
    assert_eq!(call(&ctx, &mut m, "WinHttpConnect", &[request, host, 80, 0]), 0);
    assert_eq!(last_error(&ctx), ERROR_WINHTTP_INCORRECT_HANDLE_TYPE);
    assert_eq!(call(&ctx, &mut m, "WinHttpOpenRequest", &[session, 0, 0, 0, 0, 0, 0]), 0);
    assert_eq!(last_error(&ctx), ERROR_WINHTTP_INCORRECT_HANDLE_TYPE);
    assert_eq!(call(&ctx, &mut m, "WinHttpSendRequest", &[connect, 0, 0, 0, 0, 0, 0]), 0);
    assert_eq!(last_error(&ctx), ERROR_WINHTTP_INCORRECT_HANDLE_TYPE);
}

#[test]
fn failures_are_winhttp_errors() {
    let (ctx, mut m) = x64();
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", closed, "GET", "/", 0);
    assert_eq!(call(&ctx, &mut m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), 0);
    assert_eq!(last_error(&ctx), errors::CANNOT_CONNECT);
    // Nothing to receive, nothing to read.
    assert_eq!(call(&ctx, &mut m, "WinHttpReceiveResponse", &[request, 0]), 0);
    assert_eq!(last_error(&ctx), ERROR_WINHTTP_INCORRECT_HANDLE_STATE);
    assert_eq!(call(&ctx, &mut m, "WinHttpReadData", &[request, 0x4000, 10, 0x914]), 0);
    assert_eq!(last_error(&ctx), ERROR_WINHTTP_INCORRECT_HANDLE_STATE);
    assert_eq!(winhttp_error(errors::CONNECTION_RESET), ERROR_WINHTTP_CONNECTION_ERROR);
    for code in [errors::INVALID_CA, errors::SEC_CERT_CN_INVALID, errors::SEC_CERT_DATE_INVALID, errors::SEC_INVALID_CERT] {
        assert_eq!(winhttp_error(code), ERROR_WINHTTP_SECURE_FAILURE);
    }
    assert_eq!(winhttp_error(errors::TIMEOUT), errors::TIMEOUT);
}

/// An asynchronous request to `server`'s `/` with `callback` for
/// `notify`: the context, memory recording calls into the program, and
/// the request.
fn async_request(server_port: u16, notify: u32) -> (ApiContext, Calls, u64) {
    let (mut ctx, memory) = x64();
    ctx.builtin = std::rc::Rc::new([(CALLBACK_THREAD.to_string(), 0x7000_0400)].into_iter().collect());
    let mut m = Calls::new(memory);
    let c = |ctx: &ApiContext, m: &mut Calls, name: &str, args: &[u64]| crate::win32::nt6::call(ctx, m, name, args).unwrap().wide.unwrap();
    let agent = text(&mut m, TEXT, "async");
    let session = c(&ctx, &mut m, "WinHttpOpen", &[agent, u64::from(NO_PROXY), 0, 0, u64::from(FLAG_ASYNC)]);
    // The callback, set on the session, is the request's too.
    assert_eq!(c(&ctx, &mut m, "WinHttpSetStatusCallback", &[session, CALLBACK, u64::from(notify), 0]), 0);
    let host = text(&mut m, TEXT + 0x200, "127.0.0.1");
    let connect = c(&ctx, &mut m, "WinHttpConnect", &[session, host, u64::from(server_port), 0]);
    let request = c(&ctx, &mut m, "WinHttpOpenRequest", &[connect, 0, 0, 0, 0, 0, 0]);
    assert_ne!(request, 0);
    (ctx, m, request)
}

/// The program's callback (above 4 GiB: kept whole).
const CALLBACK: u64 = 0x1_4000_1230;

/// Call `name`, then run the callback thread it started (the runner
/// cannot say where the thread is: each callback is called from it): the
/// callbacks made, as (status, information, its length).
fn async_call(ctx: &ApiContext, m: &mut Calls, request: u64, name: &str, args: &[u64]) -> Vec<(u32, u64, u64)> {
    assert_eq!(crate::win32::nt6::call(ctx, m, name, args).unwrap().wide, Some(1), "{name}: {}", last_error(ctx));
    let (entry, handle) = m.threads.pop().expect("a callback thread");
    assert!(m.threads.is_empty());
    assert_eq!((entry, u64::from(handle)), (0x7000_0400, request));
    m.calls.clear();
    assert_eq!(crate::win32::nt6::call(ctx, m, CALLBACK_THREAD, &[u64::from(handle)]).unwrap().wide, Some(0));
    m.calls
        .drain(..)
        .map(|(function, args)| {
            assert_eq!(function, CALLBACK);
            assert_eq!(args[0], request);
            (args[2] as u32, args[3], args[4])
        })
        .collect()
}

#[test]
fn an_asynchronous_request_completes_through_its_callback() {
    // Firefox's desktop launcher downloads the stub installer this way:
    // each call returns at once, and the callback is told when it is done
    // (and calls the next).
    let server = hello("hello world");
    let (ctx, mut m, request) = async_request(server.port, 0xFFFF_FFFF);
    assert_eq!(async_call(&ctx, &mut m, request, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0x77]), [(STATUS_SENDREQUEST_COMPLETE, 0, 0)]);
    assert_eq!(async_call(&ctx, &mut m, request, "WinHttpReceiveResponse", &[request, 0]), [(STATUS_HEADERS_AVAILABLE, 0, 0)]);
    let available = async_call(&ctx, &mut m, request, "WinHttpQueryDataAvailable", &[request, 0]);
    assert_eq!(available.len(), 1);
    let (status, info, length) = available[0];
    assert_eq!((status, length), (STATUS_DATA_AVAILABLE, 4));
    assert_eq!(m.memory.read_u32(info as u32), Some(11));
    // The read: its buffer and the count read.
    assert_eq!(async_call(&ctx, &mut m, request, "WinHttpReadData", &[request, 0x4000, 100, 0]), [(STATUS_READ_COMPLETE, 0x4000, 11)]);
    assert_eq!(m.memory.read_bytes(0x4000, 11).unwrap(), b"hello world");
    assert_eq!(async_call(&ctx, &mut m, request, "WinHttpReadData", &[request, 0x4000, 100, 0]), [(STATUS_READ_COMPLETE, 0x4000, 0)], "the end");
    // The context given with WinHttpSendRequest, with every callback.
    assert_eq!(header_context(&ctx, request), 0x77);
    // Closed: HANDLE_CLOSING, the handle in its information; then nothing.
    let closing = async_call(&ctx, &mut m, request, "WinHttpCloseHandle", &[request]);
    assert_eq!(closing.len(), 1);
    assert_eq!((closing[0].0, closing[0].2), (STATUS_HANDLE_CLOSING, 8));
    assert_eq!(m.memory.read_u64(closing[0].1 as u32), Some(request));
    assert_eq!(crate::win32::nt6::call(&ctx, &mut m, "WinHttpReadData", &[request, 0x4000, 100, 0]).unwrap().wide, Some(0));
    assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
}

#[test]
fn an_asynchronous_body_ends_with_no_data_available() {
    // Firefox's desktop launcher reads its download in a loop of
    // WinHttpQueryDataAvailable and WinHttpReadData, both from the
    // callback, and takes DATA_AVAILABLE with a count of 0 for the end of
    // the body (then it closes the file and starts it); a REQUEST_ERROR
    // there would make it give up the download.
    let server = hello("installer");
    let (ctx, mut m, request) = async_request(server.port, 0xFFFF_FFFF);
    assert_eq!(async_call(&ctx, &mut m, request, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), [(STATUS_SENDREQUEST_COMPLETE, 0, 0)]);
    assert_eq!(async_call(&ctx, &mut m, request, "WinHttpReceiveResponse", &[request, 0]), [(STATUS_HEADERS_AVAILABLE, 0, 0)]);
    let mut body = Vec::new();
    loop {
        let available = async_call(&ctx, &mut m, request, "WinHttpQueryDataAvailable", &[request, 0]);
        assert_eq!(available.len(), 1, "{available:x?}");
        let (status, info, length) = available[0];
        assert_eq!((status, length), (STATUS_DATA_AVAILABLE, 4));
        let count = m.memory.read_u32(info as u32).unwrap();
        if count == 0 {
            break;
        }
        assert_eq!(async_call(&ctx, &mut m, request, "WinHttpReadData", &[request, 0x4000, u64::from(count), 0]), [(STATUS_READ_COMPLETE, 0x4000, u64::from(count))]);
        body.extend(m.memory.read_bytes(0x4000, count as usize).unwrap());
        assert!(body.len() <= 9, "more than the server sent");
    }
    assert_eq!(body, b"installer");
}

fn header_context(ctx: &ApiContext, request: u64) -> u64 {
    with_handles(ctx, |handles| handles.entries.get(&(request as u32)).map_or(0, |e| e.context))
}

#[test]
fn an_asynchronous_failure_is_a_request_error_and_unwanted_notifications_are_not_made() {
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (ctx, mut m, request) = async_request(closed, STATUS_REQUEST_ERROR | STATUS_HEADERS_AVAILABLE);
    // WINHTTP_ASYNC_RESULT: API_SEND_REQUEST, then the error.
    let error = async_call(&ctx, &mut m, request, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]);
    assert_eq!(error.len(), 1);
    assert_eq!((error[0].0, error[0].2), (STATUS_REQUEST_ERROR, 16));
    assert_eq!(m.memory.read_u64(error[0].1 as u32), Some(u64::from(API_SEND_REQUEST)));
    assert_eq!(m.memory.read_u32(error[0].1 as u32 + 8), Some(errors::CANNOT_CONNECT));
    // A request that worked, its SENDREQUEST_COMPLETE not asked for.
    let server = hello("x");
    let (ctx, mut m, request) = async_request(server.port, STATUS_REQUEST_ERROR | STATUS_HEADERS_AVAILABLE);
    assert_eq!(async_call(&ctx, &mut m, request, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), []);
    assert_eq!(async_call(&ctx, &mut m, request, "WinHttpReceiveResponse", &[request, 0]), [(STATUS_HEADERS_AVAILABLE, 0, 0)]);
    // Without HANDLE_CLOSING asked for: closed at once, no thread.
    assert_eq!(crate::win32::nt6::call(&ctx, &mut m, "WinHttpCloseHandle", &[request]).unwrap().wide, Some(1));
    assert!(m.threads.is_empty());
    assert!(with_handles(&ctx, |handles| handles.entries.get(&(request as u32)).is_none()));
}

#[test]
fn calls_made_while_the_callback_thread_runs_wait_their_turn_on_it() {
    // A callback that calls WinHTTP again (WinHttpReceiveResponse from
    // SENDREQUEST_COMPLETE) queues behind it: one thread does both.
    let server = hello("ok");
    let (ctx, mut m, request) = async_request(server.port, 0xFFFF_FFFF);
    let c = |ctx: &ApiContext, m: &mut Calls, name: &str, args: &[u64]| crate::win32::nt6::call(ctx, m, name, args).unwrap().wide.unwrap();
    assert_eq!(c(&ctx, &mut m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), 1);
    assert_eq!(c(&ctx, &mut m, "WinHttpReceiveResponse", &[request, 0]), 1);
    assert_eq!(c(&ctx, &mut m, "WinHttpReadData", &[request, 0x4000, 100, 0]), 1);
    assert_eq!(m.threads.len(), 1, "one thread for the handle");
    let handle = m.threads[0].1;
    assert_eq!(c(&ctx, &mut m, CALLBACK_THREAD, &[u64::from(handle)]), 0);
    let statuses: Vec<u64> = m.calls.iter().map(|(_, args)| args[2]).collect();
    assert_eq!(statuses, [u64::from(STATUS_SENDREQUEST_COMPLETE), u64::from(STATUS_HEADERS_AVAILABLE), u64::from(STATUS_READ_COMPLETE)]);
    // Done: the next call starts a thread again.
    assert_eq!(c(&ctx, &mut m, "WinHttpReadData", &[request, 0x4000, 100, 0]), 1);
    assert_eq!(m.threads.len(), 2);
}

#[test]
fn the_callback_thread_goes_on_in_the_callback_as_its_own_code() {
    // As IP Helper's and the wave devices' callback threads (#231, #245):
    // the thread goes on in the callback with (handle, context, status,
    // information, length) in RCX, RDX, R8, R9 and above the shadow
    // space, returning into its entry, which goes on with the next, and
    // the thread ends where it started when none is left.
    use crate::win32::own_code::testing::Noting;
    let server = hello("ok");
    let (mut ctx, _) = x64();
    ctx.builtin = std::rc::Rc::new([(CALLBACK_THREAD.to_string(), 0x7000_0400)].into_iter().collect());
    let mut m = Noting::new(true);
    let c = |ctx: &ApiContext, m: &mut Noting, name: &str, args: &[u64]| crate::win32::nt6::call(ctx, m, name, args).unwrap().wide.unwrap();
    let session = c(&ctx, &mut m, "WinHttpOpen", &[0, u64::from(NO_PROXY), 0, 0, u64::from(FLAG_ASYNC)]);
    let host = text(&mut m, TEXT + 0x200, "127.0.0.1");
    let connect = c(&ctx, &mut m, "WinHttpConnect", &[session, host, u64::from(server.port), 0]);
    let request = c(&ctx, &mut m, "WinHttpOpenRequest", &[connect, 0, 0, 0, 0, 0, 0]);
    assert_eq!(c(&ctx, &mut m, "WinHttpSetStatusCallback", &[request, CALLBACK, 0xFFFF_FFFF, 0]), 0);
    assert_eq!(c(&ctx, &mut m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0x99]), 1);
    assert_eq!(c(&ctx, &mut m, "WinHttpReceiveResponse", &[request, 0]), 1);
    assert_eq!(m.threads, [(0x7000_0400, request as u32)]);
    m.at_entry(0x6ad0_ff38, 0x7000_0010);
    assert_eq!(c(&ctx, &mut m, CALLBACK_THREAD, &[request]), 0);
    assert!(m.calls.is_empty(), "no call into the program from OTW's code");
    let full = m.resumed_full.clone().expect("goes on in the callback");
    assert_eq!(full.rip, CALLBACK);
    assert_eq!((full.gpr[1], full.gpr[2], full.gpr[8], full.gpr[9]), (request, 0x99, u64::from(STATUS_SENDREQUEST_COMPLETE), 0));
    let rsp = full.gpr[4] as u32;
    assert_eq!(m.read_u64(rsp), Some(0x7000_0400), "returns into the entry");
    assert_eq!(m.read_u64(rsp + 0x28), Some(0), "the fifth: the length");
    // Back from it: the next, HEADERS_AVAILABLE.
    m.returned(0);
    assert_eq!(c(&ctx, &mut m, CALLBACK_THREAD, &[0xDEAD]), 0);
    let full = m.resumed_full.clone().unwrap();
    assert_eq!((full.rip, full.gpr[8]), (CALLBACK, u64::from(STATUS_HEADERS_AVAILABLE)));
    // Back again: none left, the thread ends where it started.
    m.returned(0);
    assert_eq!(c(&ctx, &mut m, CALLBACK_THREAD, &[0xDEAD]), 0);
    let full = m.resumed_full.clone().unwrap();
    assert_eq!(full.rip, 0x7000_0010);
    assert!(crate::win32::own_code::running(&ctx, m.thread).is_none());
}

#[test]
fn a_callback_has_the_stack_the_header_reserves_the_requests_work_does_not() {
    // #2595: as measured (`pool2595.c`, `800000 WinHTTP request error`).
    // A handle may have a callback thread: each waits for the network on a
    // small stack, and is lent a large one for the callback.
    use crate::win32::own_code::testing::Noting;
    const SIZE: u32 = 0x80_0000;
    let server = hello("ok");
    let (mut ctx, _) = x64();
    ctx.builtin = std::rc::Rc::new([(CALLBACK_THREAD.to_string(), 0x7000_0400)].into_iter().collect());
    ctx.shared.borrow_mut().stack = crate::kernel::stack::Header { reserve: SIZE.into(), commit: 0x1000 };
    let mut m = Noting::new(true);
    m.room = 4 * SIZE;
    let c = |ctx: &ApiContext, m: &mut Noting, name: &str, args: &[u64]| crate::win32::nt6::call(ctx, m, name, args).unwrap().wide.unwrap();
    let session = c(&ctx, &mut m, "WinHttpOpen", &[0, u64::from(NO_PROXY), 0, 0, u64::from(FLAG_ASYNC)]);
    let host = text(&mut m, TEXT + 0x200, "127.0.0.1");
    let connect = c(&ctx, &mut m, "WinHttpConnect", &[session, host, u64::from(server.port), 0]);
    let request = c(&ctx, &mut m, "WinHttpOpenRequest", &[connect, 0, 0, 0, 0, 0, 0]);
    assert_eq!(c(&ctx, &mut m, "WinHttpSetStatusCallback", &[request, CALLBACK, 0xFFFF_FFFF, 0]), 0);
    assert_eq!(c(&ctx, &mut m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0x99]), 1);
    assert_eq!(c(&ctx, &mut m, "WinHttpReceiveResponse", &[request, 0]), 1);
    assert_eq!((&m.stacks[..], m.regions.len()), (&[0x1_0000][..], 0));
    m.at_entry(0x6ad0_ff38, 0x7000_0010);
    for status in [STATUS_SENDREQUEST_COMPLETE, STATUS_HEADERS_AVAILABLE] {
        assert_eq!(c(&ctx, &mut m, CALLBACK_THREAD, &[request]), 0);
        let full = m.resumed_full.clone().unwrap();
        assert_eq!((full.rip, full.gpr[8]), (CALLBACK, u64::from(status)));
        let &[(low, size)] = &m.regions[..] else { panic!("one stack lent: {:x?}", m.regions) };
        assert_eq!(size, SIZE);
        assert!((low..low + size).contains(&(full.gpr[4] as u32)));
        // Back from it: to its entry once more, on its own stack.
        m.returned(0);
        assert_eq!(c(&ctx, &mut m, CALLBACK_THREAD, &[0xDEAD]), 0);
        let full = m.resumed_full.take().unwrap();
        assert_eq!((full.rip, full.gpr[4]), (0x7000_0400, 0x6ad0_ff38 - 0x40));
        m.full = Some(full);
    }
    assert_eq!(c(&ctx, &mut m, CALLBACK_THREAD, &[request]), 0);
    assert_eq!(m.resumed_full.clone().unwrap().rip, 0x7000_0010, "none left: the thread ends");
}

#[test]
fn a_32_bit_program_gets_its_handles_and_callbacks_in_its_layout() {
    let (mut ctx, memory) = x86();
    ctx.builtin = std::rc::Rc::new([(CALLBACK_THREAD.to_string(), 0x7000_0400)].into_iter().collect());
    let mut m = memory;
    let server = hello("thirty-two");
    let c = |ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]| call32(ctx, m, "winhttp.dll", name, args) as u32;
    let session = c(&ctx, &mut m, "WinHttpOpen", &[0, NO_PROXY, 0, 0, 0]);
    let host = text(&mut m, TEXT, "127.0.0.1") as u32;
    let connect = c(&ctx, &mut m, "WinHttpConnect", &[session, host, u32::from(server.port), 0]);
    let request = c(&ctx, &mut m, "WinHttpOpenRequest", &[connect, 0, 0, 0, 0, 0, 0]);
    assert_eq!(c(&ctx, &mut m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), 1);
    assert_eq!(c(&ctx, &mut m, "WinHttpReceiveResponse", &[request, 0]), 1);
    let _ = m.write_u32(0x900, 4);
    assert_eq!(c(&ctx, &mut m, "WinHttpQueryHeaders", &[request, 19 | 0x2000_0000, 0, 0x2000, 0x900, 0]), 1);
    assert_eq!(m.read_u32(0x2000), Some(200));
    assert_eq!(c(&ctx, &mut m, "WinHttpReadData", &[request, 0x4000, 100, 0x914]), 1);
    assert_eq!(m.read_bytes(0x4000, 10).unwrap(), b"thirty-two");
    // An invalid handle's callback: WINHTTP_INVALID_STATUS_CALLBACK, 32 bits.
    assert_eq!(c(&ctx, &mut m, "WinHttpSetStatusCallback", &[0x55, 0x40_1000, 0, 0]), u32::MAX);
    // Asynchronous: the callback with 32-bit arguments, and
    // WINHTTP_ASYNC_RESULT of 8 bytes.
    let async_session = c(&ctx, &mut m, "WinHttpOpen", &[0, NO_PROXY, 0, 0, FLAG_ASYNC]);
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let connect = c(&ctx, &mut m, "WinHttpConnect", &[async_session, host, u32::from(closed), 0]);
    let request = c(&ctx, &mut m, "WinHttpOpenRequest", &[connect, 0, 0, 0, 0, 0, 0]);
    assert_eq!(c(&ctx, &mut m, "WinHttpSetStatusCallback", &[request, 0x40_1000, STATUS_REQUEST_ERROR, 0]), 0);
    let mut calls = Calls::new(m);
    assert_eq!(crate::win32::nt6::call(&ctx, &mut calls, "WinHttpSendRequest", &[u64::from(request), 0, 0, 0, 0, 0, 5]).unwrap().wide.map(|v| v as u32), Some(1));
    assert_eq!(calls.threads, [(0x7000_0400, request)]);
    assert_eq!(crate::win32::nt6::call(&ctx, &mut calls, CALLBACK_THREAD, &[u64::from(request)]).unwrap().wide.map(|v| v as u32), Some(0));
    assert_eq!(calls.calls.len(), 1);
    let (function, args) = calls.calls[0].clone();
    assert_eq!((function, args[0], args[1], args[2], args[4]), (0x40_1000, u64::from(request), 5, u64::from(STATUS_REQUEST_ERROR), 8));
    assert_eq!(calls.memory.read_u32(args[3] as u32), Some(API_SEND_REQUEST));
    assert_eq!(calls.memory.read_u32(args[3] as u32 + 4), Some(errors::CANNOT_CONNECT));
}

#[test]
fn urls_are_cracked_and_made_with_winhttps_scheme_numbers() {
    let (ctx, mut m) = x64();
    // URL_COMPONENTS, 64-bit: each part's pointer NULL and length 1 (the
    // part pointed at in the URL).
    let components = 0x500u32;
    let clear = |m: &mut Sparse| {
        let _ = m.write_bytes(components, &[0; 104]);
        let _ = m.write_u32(components, 104);
        for slot in 0..6 {
            let _ = m.write_u32(components + 16 + slot * 16, 1);
        }
    };
    clear(&mut m);
    let url = "https://user:pw@www.example.com:8443/a/b?c=1";
    let at = text(&mut m, TEXT, url);
    assert_eq!(call(&ctx, &mut m, "WinHttpCrackUrl", &[at, 0, 0, u64::from(components)]), 1, "{}", last_error(&ctx));
    let part = |m: &mut Sparse, slot: u32| {
        let pointer = m.read_u64(components + 8 + slot * 16).unwrap() as u32;
        let length = m.read_u32(components + 16 + slot * 16).unwrap() as usize;
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr(m, pointer)[..length])
    };
    assert_eq!([part(&mut m, 0), part(&mut m, 1), part(&mut m, 2), part(&mut m, 3), part(&mut m, 4), part(&mut m, 5)], ["https", "www.example.com", "user", "pw", "/a/b", "?c=1"]);
    assert_eq!(m.read_u32(components + 20), Some(SCHEME_HTTPS as u32));
    assert_eq!(m.read_bytes(components + 36, 2).unwrap(), 8443u16.to_le_bytes());
    // http's number; no other scheme.
    clear(&mut m);
    let at = text(&mut m, TEXT, "http://h/");
    assert_eq!(call(&ctx, &mut m, "WinHttpCrackUrl", &[at, 0, 0, u64::from(components)]), 1);
    assert_eq!(m.read_u32(components + 20), Some(SCHEME_HTTP as u32));
    assert_eq!(m.read_bytes(components + 36, 2).unwrap(), 80u16.to_le_bytes());
    for other in ["ftp://h/", "no url"] {
        let at = text(&mut m, TEXT, other);
        assert_eq!(call(&ctx, &mut m, "WinHttpCrackUrl", &[at, 0, 0, u64::from(components)]), 0, "{other}");
        assert_eq!(last_error(&ctx), ERROR_WINHTTP_UNRECOGNIZED_SCHEME);
    }
    // WinHttpCreateUrl: back from the parts (the cracked ones point into
    // the first URL, with their lengths).
    clear(&mut m);
    let at = text(&mut m, TEXT, url);
    assert_eq!(call(&ctx, &mut m, "WinHttpCrackUrl", &[at, 0, 0, u64::from(components)]), 1);
    let _ = m.write_u32(0x900, 4);
    assert_eq!(call(&ctx, &mut m, "WinHttpCreateUrl", &[u64::from(components), 0, 0x2000, 0x900]), 0);
    assert_eq!((last_error(&ctx), m.read_u32(0x900)), (ERROR_INSUFFICIENT_BUFFER, Some(url.len() as u32 + 1)));
    assert_eq!(call(&ctx, &mut m, "WinHttpCreateUrl", &[u64::from(components), 0, 0x2000, 0x900]), 1);
    assert_eq!(read_wide(&mut m, 0x2000), url);
    assert_eq!(m.read_u32(0x900), Some(url.len() as u32));
    // Parts given whole (NUL-ended), the scheme by its number, the port
    // the scheme's: left out.
    let _ = m.write_bytes(components, &[0; 104]);
    let host = text(&mut m, TEXT + 0x100, "example.org");
    let path = text(&mut m, TEXT + 0x200, "index.html");
    let _ = m.write_u32(components + 20, SCHEME_HTTPS as u32);
    let _ = m.write_u64(components + 24, host);
    let _ = m.write_bytes(components + 36, &443u16.to_le_bytes());
    let _ = m.write_u64(components + 72, path);
    let _ = m.write_u32(0x900, 100);
    assert_eq!(call(&ctx, &mut m, "WinHttpCreateUrl", &[u64::from(components), 0, 0x2000, 0x900]), 1);
    assert_eq!(read_wide(&mut m, 0x2000), "https://example.org/index.html");
}

// ── Authentication (#641) ──

/// "user:pw" in Basic.
const USER_PW: &str = "Basic dXNlcjpwdw==";

/// A server that wants `USER_PW`, offering `schemes`.
pub(super) fn guarded(schemes: &'static str) -> Server {
    Server::start(move |request| {
        if request.contains(&format!("Authorization: {USER_PW}\r\n")) {
            b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nwelcome".to_vec()
        } else {
            let mut answer = String::from("HTTP/1.1 401 Unauthorized\r\n");
            for scheme in schemes.split('|') {
                answer.push_str(&format!("WWW-Authenticate: {scheme}\r\n"));
            }
            answer.push_str("Content-Length: 6\r\n\r\ndenied");
            answer.into_bytes()
        }
    })
}

/// Send and receive: the status.
fn round(ctx: &ApiContext, m: &mut Sparse, request: u64) -> String {
    assert_eq!(call(ctx, m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), 1, "{}", last_error(ctx));
    assert_eq!(call(ctx, m, "WinHttpReceiveResponse", &[request, 0]), 1, "{}", last_error(ctx));
    header(ctx, m, request, 19, "")
}

/// WinHttpQueryAuthSchemes: (result, supported, first, target).
fn schemes(ctx: &ApiContext, m: &mut Sparse, request: u64) -> (u64, u32, u32, u32) {
    for at in [0x960, 0x964, 0x968] {
        let _ = m.write_u32(at, 0xEEEE);
    }
    let result = call(ctx, m, "WinHttpQueryAuthSchemes", &[request, 0x960, 0x964, 0x968]);
    (result, m.read_u32(0x960).unwrap(), m.read_u32(0x964).unwrap(), m.read_u32(0x968).unwrap())
}

fn set_credentials(ctx: &ApiContext, m: &mut Sparse, request: u64, target: u32, scheme: u32) -> u64 {
    let user = text(m, TEXT + 0xA00, "user");
    let password = text(m, TEXT + 0xA80, "pw");
    call(ctx, m, "WinHttpSetCredentials", &[request, u64::from(target), u64::from(scheme), user, password, 0])
}

#[test]
fn a_401_is_answered_with_the_basic_credentials_the_program_sets() {
    use auth::{SCHEME_BASIC, SCHEME_NEGOTIATE, SCHEME_NTLM, TARGET_SERVER};
    let (ctx, mut m) = x64();
    let server = guarded("Negotiate|NTLM|Basic realm=\"otw\"");
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", server.port, "GET", "/private", 0);
    // Before an answer: nothing to ask.
    assert_eq!(schemes(&ctx, &mut m, request).0, 0);
    assert_eq!(last_error(&ctx), ERROR_WINHTTP_INCORRECT_HANDLE_STATE);
    assert_eq!(round(&ctx, &mut m, request), "401");
    // All three (#651), the first named first; the server.
    assert_eq!(schemes(&ctx, &mut m, request), (1, SCHEME_NEGOTIATE | SCHEME_NTLM | SCHEME_BASIC, SCHEME_NEGOTIATE, TARGET_SERVER));
    // Passport refused cleanly, a scheme that is none refused.
    assert_eq!(set_credentials(&ctx, &mut m, request, TARGET_SERVER, auth::SCHEME_PASSPORT), 0);
    assert_eq!(last_error(&ctx), 50, "ERROR_NOT_SUPPORTED");
    assert_eq!(set_credentials(&ctx, &mut m, request, TARGET_SERVER, 0x40), 0);
    assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
    assert_eq!(set_credentials(&ctx, &mut m, request, TARGET_SERVER, SCHEME_BASIC), 1);
    // Sent again: with Authorization, and the page.
    assert_eq!(round(&ctx, &mut m, request), "200");
    assert_eq!(body(&ctx, &mut m, request), b"welcome");
    let requests = server.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    assert!(!requests[0].contains("Authorization"));
    assert!(requests[1].contains(&format!("Authorization: {USER_PW}\r\n")), "{}", requests[1]);
    // Measured (#651): the credentials went with that send only; sent
    // again, the request goes bare.
    assert_eq!(round(&ctx, &mut m, request), "401");
    assert!(!server.requests.lock().unwrap()[2].contains("Authorization"));
    // A server offering nothing OTW answers.
    let passport = guarded("Passport1.4 x|Bearer realm=\"y\"");
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", passport.port, "GET", "/", 0);
    assert_eq!(round(&ctx, &mut m, request), "401");
    assert_eq!(schemes(&ctx, &mut m, request).0, 0);
    assert_eq!(last_error(&ctx), 4317, "ERROR_INVALID_OPERATION");
    assert_eq!(auth::offered(&["Negotiate abc", "NTLM", "Digest realm=x", "Passport1.4 x", "Basic", "Bearer"]), [0x10, 0x2, 0x8, 0x4, 0x1]);
}

/// WinHttpQueryAuthSchemes of the challenges `auth651.c` measured on
/// Windows (run 50504222517): (challenge headers, supported, first), or
/// None where Windows failed with ERROR_INVALID_OPERATION.
#[test]
fn query_auth_schemes_answers_as_windows() {
    let cases: [(&'static str, Option<(u32, u32)>); 8] = [
        ("Basic realm=\"x\"|NTLM|Negotiate", Some((0x13, 0x1))),
        ("Negotiate|NTLM", Some((0x12, 0x10))),
        ("Digest realm=\"r\", nonce=\"n\"|Basic realm=\"x\"", Some((0x9, 0x8))),
        ("Digest realm=\"r\", nonce=\"n\", algorithm=SHA-256", Some((0x8, 0x8))),
        ("Negotiate, NTLM", Some((0x12, 0x10))),
        ("Basic realm=\"x\", NTLM", Some((0x3, 0x1))),
        ("Bearer realm=\"x\"", None),
        ("Passport1.4 x", None),
    ];
    let (ctx, mut m) = x64();
    for (challenge, expected) in cases {
        let server = guarded(challenge);
        let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", server.port, "GET", "/q", 0);
        assert_eq!(round(&ctx, &mut m, request), "401", "{challenge}");
        let (result, supported, first, target) = schemes(&ctx, &mut m, request);
        match expected {
            Some((s, f)) => assert_eq!((result, supported, first, target), (1, s, f, 0), "{challenge}"),
            None => assert_eq!((result, last_error(&ctx)), (0, 4317), "{challenge}"),
        }
    }
}

#[test]
fn ntlm_credentials_answer_through_the_api() {
    // NTLM end to end through WinHTTP: the program sets credentials for
    // NTLM after the 401 and gets the page; the handshake's messages went
    // on one connection.
    use crate::win32::inet::ntlm;
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = seen.clone();
    const TYPE2: &str = "TlRMTVNTUAACAAAADAAMADgAAAA1goriASNFZ4mrze8AAAAAAAAAADAAMABEAAAABgBwFwAAAA9EAG8AbQBhAGkAbgACAAwARABvAG0AYQBpAG4AAQAMAFMAZQByAHYAZQByAAcACAAAwLIdG27VAQAAAAA=";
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
    let (ctx, mut m) = x64();
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", port, "GET", "/ntlm", 0);
    assert_eq!(round(&ctx, &mut m, request), "401");
    assert_eq!(schemes(&ctx, &mut m, request), (1, auth::SCHEME_NTLM, auth::SCHEME_NTLM, auth::TARGET_SERVER));
    assert_eq!(set_credentials(&ctx, &mut m, request, auth::TARGET_SERVER, auth::SCHEME_NTLM), 1);
    assert_eq!(round(&ctx, &mut m, request), "200");
    assert_eq!(body(&ctx, &mut m, request), b"welcome");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert!(seen[1].1.starts_with("NTLM TlRMTVNTUAAB") && seen[2].1.starts_with("NTLM TlRMTVNTUAAD"), "{seen:?}");
    assert_eq!(seen[1].0, seen[2].0, "one connection");
    // The answer names the user the program gave, with the computer's
    // name as its domain (no domain given).
    let message = crate::win32::inet::handshake::base64_decode(seen[2].1.trim_start_matches("NTLM ")).unwrap();
    let user = ntlm::field(&message, 36).unwrap();
    assert_eq!(user, "user".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
}

#[test]
fn autologon_follows_the_policy_as_measured() {
    use auth::{autologon, AUTOLOGON_HIGH, AUTOLOGON_LOW, AUTOLOGON_MEDIUM};
    // The computer itself, whatever the policy.
    for policy in [AUTOLOGON_LOW, AUTOLOGON_MEDIUM, AUTOLOGON_HIGH] {
        assert!(autologon("localhost", policy) && autologon("127.0.0.1", policy));
    }
    // An address or a dotted name: LOW only.
    for host in ["10.1.0.34", "runnervm8z2it.", "www.example.com"] {
        assert!(autologon(host, AUTOLOGON_LOW), "{host}");
        assert!(!autologon(host, AUTOLOGON_MEDIUM), "{host}");
        assert!(!autologon(host, AUTOLOGON_HIGH), "{host}");
    }
    // The intranet: a name without dots, under MEDIUM.
    assert!(autologon("intranet", AUTOLOGON_MEDIUM) && !autologon("intranet", AUTOLOGON_HIGH));
    // WinHttpQueryOption: MEDIUM (0) until set, then what was set.
    let (ctx, mut m) = x64();
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", 80, "GET", "/", 0);
    let policy = u64::from(auth::OPTION_AUTOLOGON_POLICY);
    let _ = m.write_u32(0x900, 4);
    let _ = m.write_u32(0x2000, 0xEEEE);
    assert_eq!(call(&ctx, &mut m, "WinHttpQueryOption", &[request, policy, 0x2000, 0x900]), 1);
    assert_eq!(m.read_u32(0x2000), Some(AUTOLOGON_MEDIUM));
    let _ = m.write_u32(0x2004, AUTOLOGON_HIGH);
    assert_eq!(call(&ctx, &mut m, "WinHttpSetOption", &[request, policy, 0x2004, 4]), 1);
    let _ = m.write_u32(0x900, 4);
    assert_eq!(call(&ctx, &mut m, "WinHttpQueryOption", &[request, policy, 0x2000, 0x900]), 1);
    assert_eq!(m.read_u32(0x2000), Some(AUTOLOGON_HIGH));
}

#[test]
fn credentials_given_as_options_answer_the_challenge_by_themselves() {
    let (ctx, mut m) = x64();
    let server = guarded("Basic realm=\"otw\"");
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", server.port, "GET", "/", 0);
    for (option, value) in [(OPTION_USERNAME, "user"), (OPTION_PASSWORD, "pw")] {
        let at = text(&mut m, TEXT + 0xB00, value);
        assert_eq!(call(&ctx, &mut m, "WinHttpSetOption", &[request, u64::from(option), at, value.len() as u64]), 1);
    }
    let _ = m.write_u32(0x900, 0x100);
    assert_eq!(call(&ctx, &mut m, "WinHttpQueryOption", &[request, u64::from(OPTION_USERNAME), 0x2000, 0x900]), 1);
    assert_eq!(read_wide(&mut m, 0x2000), "user");
    // One call: challenged, answered, the page.
    assert_eq!(round(&ctx, &mut m, request), "200");
    assert_eq!(body(&ctx, &mut m, request), b"welcome");
    let requests = server.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2, "not sent before the challenge");
    assert!(!requests[0].contains("Authorization") && requests[1].contains(USER_PW));
    // Wrong ones: the 401 is the program's (answered once only).
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", server.port, "GET", "/", 0);
    let at = text(&mut m, TEXT + 0xB00, "nobody");
    assert_eq!(call(&ctx, &mut m, "WinHttpSetOption", &[request, u64::from(OPTION_USERNAME), at, 6]), 1);
    assert_eq!(round(&ctx, &mut m, request), "401");
    assert_eq!(server.requests.lock().unwrap().len(), 4);
}

#[test]
fn a_proxys_407_is_answered_with_proxy_credentials() {
    use auth::{SCHEME_BASIC, TARGET_PROXY};
    let (ctx, mut m) = x64();
    let proxy = Server::start(|request| {
        if request.contains(&format!("Proxy-Authorization: {USER_PW}\r\n")) {
            b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nvia proxy".to_vec()
        } else {
            b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"proxy\"\r\nContent-Length: 0\r\n\r\n".to_vec()
        }
    });
    let named = format!("127.0.0.1:{}", proxy.port);
    let (_, _, request) = open(&ctx, &mut m, NAMED_PROXY, &named, "far.example.invalid", 0, "GET", "/x", 0);
    assert_eq!(round(&ctx, &mut m, request), "407");
    assert_eq!(schemes(&ctx, &mut m, request), (1, SCHEME_BASIC, SCHEME_BASIC, TARGET_PROXY));
    assert_eq!(set_credentials(&ctx, &mut m, request, TARGET_PROXY, SCHEME_BASIC), 1);
    assert_eq!(round(&ctx, &mut m, request), "200");
    assert_eq!(body(&ctx, &mut m, request), b"via proxy");
    // As options: answered by itself.
    let (_, _, request) = open(&ctx, &mut m, NAMED_PROXY, &named, "far.example.invalid", 0, "GET", "/y", 0);
    for (option, value) in [(OPTION_PROXY_USERNAME, "user"), (OPTION_PROXY_PASSWORD, "pw")] {
        let at = text(&mut m, TEXT + 0xB00, value);
        assert_eq!(call(&ctx, &mut m, "WinHttpSetOption", &[request, u64::from(option), at, value.len() as u64]), 1);
    }
    assert_eq!(round(&ctx, &mut m, request), "200");
    let requests = proxy.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 4, "{requests:?}");
}

#[test]
fn a_proxys_407_to_a_tunnel_is_the_requests_answer_and_credentials_go_with_the_connect() {
    // https through a proxy that wants credentials: its 407 to the
    // CONNECT is what the program gets, and the CONNECT sent again
    // carries Proxy-Authorization.
    let (ctx, mut m) = x64();
    let proxy = Server::start(|_| b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"p\"\r\nContent-Length: 0\r\n\r\n".to_vec());
    let named = format!("127.0.0.1:{}", proxy.port);
    let (_, _, request) = open(&ctx, &mut m, NAMED_PROXY, &named, "secure.example.invalid", 0, "GET", "/", FLAG_SECURE);
    assert_eq!(round(&ctx, &mut m, request), "407");
    assert_eq!(set_credentials(&ctx, &mut m, request, auth::TARGET_PROXY, auth::SCHEME_BASIC), 1);
    assert_eq!(round(&ctx, &mut m, request), "407");
    let requests = proxy.requests.lock().unwrap().clone();
    assert!(requests[0].starts_with("CONNECT secure.example.invalid:443 HTTP/1.1\r\n") && !requests[0].contains("Proxy-Authorization"), "{requests:?}");
    assert!(requests[1].starts_with("CONNECT ") && requests[1].contains(&format!("Proxy-Authorization: {USER_PW}\r\n")), "{requests:?}");
}

// ── WebSockets (#640) ──

/// A WebSocket echo server: the handshake (its accept wrong when
/// `wrong_accept`), then every data frame sent back as it came, and the
/// close answered with the same status and reason. The frames it got.
pub(super) fn echo_server(wrong_accept: bool) -> (u16, std::sync::Arc<std::sync::Mutex<Vec<crate::win32::inet::websocket::Frame>>>) {
    use crate::win32::inet::websocket::{accept_for, decode, encode, CLOSE};
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let kept = kept.clone();
            std::thread::spawn(move || {
                let request = crate::win32::inet::client::tests::read_request(&mut stream);
                let key = request.lines().find_map(|l| l.strip_prefix("Sec-WebSocket-Key: ")).unwrap_or("").to_string();
                let accept = if wrong_accept { "wrong".to_string() } else { accept_for(&key) };
                let _ = write!(stream, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n");
                let mut bytes = Vec::new();
                let mut buffer = [0u8; 4096];
                loop {
                    while let Ok(Some((frame, used))) = decode(&bytes) {
                        bytes.drain(..used);
                        kept.lock().unwrap().push(frame.clone());
                        let _ = stream.write_all(&encode(frame.fin, frame.opcode, &frame.payload, None));
                        if frame.opcode == CLOSE {
                            return;
                        }
                    }
                    match stream.read(&mut buffer) {
                        Ok(0) | Err(_) => return,
                        Ok(count) => bytes.extend_from_slice(&buffer[..count]),
                    }
                }
            });
        }
    });
    (port, seen)
}

/// A request to `port` upgraded: the WebSocket handle.
fn upgrade(ctx: &ApiContext, m: &mut Sparse, port: u16) -> u64 {
    let (_, _, request) = open(ctx, m, NO_PROXY, "", "127.0.0.1", port, "GET", "/echo", 0);
    assert_eq!(call(ctx, m, "WinHttpSetOption", &[request, u64::from(OPTION_UPGRADE_TO_WEB_SOCKET), 0, 0]), 1);
    assert_eq!(round(ctx, m, request), "101");
    let socket = call(ctx, m, "WinHttpWebSocketCompleteUpgrade", &[request, 0x55]);
    assert_ne!(socket, 0, "{}", last_error(ctx));
    assert_eq!(call(ctx, m, "WinHttpCloseHandle", &[request]), 1, "the request may go");
    socket
}

/// WinHttpWebSocketReceive of `size`: (result, bytes, buffer type).
fn ws_receive(ctx: &ApiContext, m: &mut Sparse, socket: u64, size: u32) -> (u64, Vec<u8>, u32) {
    let result = call(ctx, m, "WinHttpWebSocketReceive", &[socket, 0x5000, u64::from(size), 0x970, 0x974]);
    let count = m.read_u32(0x970).unwrap();
    (result, m.read_bytes(0x5000, count as usize).unwrap_or_default(), m.read_u32(0x974).unwrap())
}

#[test]
fn a_websocket_exchanges_text_binary_fragments_and_a_close() {
    use websocket::{BINARY_FRAGMENT, BINARY_MESSAGE, CLOSE_BUFFER, UTF8_FRAGMENT, UTF8_MESSAGE};
    let (ctx, mut m) = x64();
    let (port, seen) = echo_server(false);
    let socket = upgrade(&ctx, &mut m, port);
    let _ = m.write_u32(0x900, 8);
    assert_eq!(call(&ctx, &mut m, "WinHttpQueryOption", &[socket, u64::from(OPTION_HANDLE_TYPE), 0x2000, 0x900]), 1);
    assert_eq!(m.read_u32(0x2000), Some(TYPE_WEBSOCKET));
    // Text, received in two pieces of the size asked.
    let _ = m.write_bytes(0x3000, b"hello websocket");
    assert_eq!(call(&ctx, &mut m, "WinHttpWebSocketSend", &[socket, u64::from(UTF8_MESSAGE), 0x3000, 15]), 0);
    assert_eq!(ws_receive(&ctx, &mut m, socket, 8), (0, b"hello we".to_vec(), UTF8_FRAGMENT));
    assert_eq!(ws_receive(&ctx, &mut m, socket, 8), (0, b"bsocket".to_vec(), UTF8_MESSAGE));
    // Binary in two fragments: a frame each, the second a continuation.
    let _ = m.write_bytes(0x3000, &[1, 2, 3]);
    assert_eq!(call(&ctx, &mut m, "WinHttpWebSocketSend", &[socket, u64::from(BINARY_FRAGMENT), 0x3000, 2]), 0);
    assert_eq!(call(&ctx, &mut m, "WinHttpWebSocketSend", &[socket, u64::from(UTF8_MESSAGE), 0x3002, 1]), u64::from(ERROR_INVALID_PARAMETER), "not of its kind");
    assert_eq!(call(&ctx, &mut m, "WinHttpWebSocketSend", &[socket, u64::from(BINARY_MESSAGE), 0x3002, 1]), 0);
    assert_eq!(ws_receive(&ctx, &mut m, socket, 100), (0, vec![1, 2], BINARY_FRAGMENT));
    assert_eq!(ws_receive(&ctx, &mut m, socket, 100), (0, vec![3], BINARY_MESSAGE));
    let frames: Vec<(bool, u8)> = seen.lock().unwrap().iter().map(|f| (f.fin, f.opcode)).collect();
    assert_eq!(frames, [(true, 1), (false, 2), (true, 0)]);
    // No close yet.
    assert_eq!(call(&ctx, &mut m, "WinHttpWebSocketQueryCloseStatus", &[socket, 0x980, 0x3100, 100, 0x984]), 4317);
    // Closed: ours, then the server's, its status and reason.
    let _ = m.write_bytes(0x3000, b"bye");
    assert_eq!(call(&ctx, &mut m, "WinHttpWebSocketClose", &[socket, 1000, 0x3000, 3]), 0);
    assert_eq!(call(&ctx, &mut m, "WinHttpWebSocketQueryCloseStatus", &[socket, 0x980, 0x3100, 1, 0x984]), u64::from(ERROR_INSUFFICIENT_BUFFER));
    assert_eq!(m.read_u32(0x984), Some(3));
    assert_eq!(call(&ctx, &mut m, "WinHttpWebSocketQueryCloseStatus", &[socket, 0x980, 0x3100, 100, 0x984]), 0);
    assert_eq!(m.read_bytes(0x980, 2).unwrap(), 1000u16.to_le_bytes());
    assert_eq!(m.read_bytes(0x3100, 3).unwrap(), b"bye");
    assert_eq!(call(&ctx, &mut m, "WinHttpWebSocketSend", &[socket, u64::from(UTF8_MESSAGE), 0x3000, 3]), 4317, "after the close");
    assert_eq!(ws_receive(&ctx, &mut m, socket, 10), (0, Vec::new(), CLOSE_BUFFER));
    assert_eq!(call(&ctx, &mut m, "WinHttpCloseHandle", &[socket]), 1);
    assert_eq!(call(&ctx, &mut m, "WinHttpWebSocketSend", &[socket, 0, 0x3000, 1]), u64::from(ERROR_INVALID_HANDLE));
}

#[test]
fn an_upgrade_needs_the_option_and_the_servers_right_answer() {
    let (ctx, mut m) = x64();
    let (port, _) = echo_server(true);
    // Not asked for: no WebSocket of the request.
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", port, "GET", "/", 0);
    round(&ctx, &mut m, request);
    assert_eq!(call(&ctx, &mut m, "WinHttpWebSocketCompleteUpgrade", &[request, 0]), 0);
    assert_eq!(last_error(&ctx), ERROR_WINHTTP_INCORRECT_HANDLE_STATE);
    // A wrong Sec-WebSocket-Accept.
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", port, "GET", "/", 0);
    assert_eq!(call(&ctx, &mut m, "WinHttpSetOption", &[request, u64::from(OPTION_UPGRADE_TO_WEB_SOCKET), 0, 0]), 1);
    assert_eq!(round(&ctx, &mut m, request), "101");
    assert_eq!(call(&ctx, &mut m, "WinHttpWebSocketCompleteUpgrade", &[request, 0]), 0);
    assert_eq!(last_error(&ctx), 12152);
    // The handshake's headers.
    let server = hello("no");
    let (_, _, request) = open(&ctx, &mut m, NO_PROXY, "", "127.0.0.1", server.port, "GET", "/", 0);
    assert_eq!(call(&ctx, &mut m, "WinHttpSetOption", &[request, u64::from(OPTION_UPGRADE_TO_WEB_SOCKET), 0, 0]), 1);
    assert_eq!(round(&ctx, &mut m, request), "200");
    let seen = server.requests.lock().unwrap()[0].clone();
    for line in ["Upgrade: websocket\r\n", "Connection: Upgrade\r\n", "Sec-WebSocket-Version: 13\r\n", "Sec-WebSocket-Key: "] {
        assert!(seen.contains(line), "{line} in {seen}");
    }
    assert_eq!(call(&ctx, &mut m, "WinHttpWebSocketCompleteUpgrade", &[request, 0]), 0);
    assert_eq!(last_error(&ctx), 12152);
}

/// Run the callback thread started for `param` (a handle and its lane):
/// the callbacks made, as (handle, context, status, information, length).
fn run_thread(ctx: &ApiContext, m: &mut Calls, param: u32) -> Vec<(u64, u64, u32, u64, u64)> {
    let at = m.threads.iter().position(|&(_, p)| p == param).unwrap_or_else(|| panic!("a thread for {param:#x}: {:?}", m.threads));
    m.threads.remove(at);
    m.calls.clear();
    assert_eq!(crate::win32::nt6::call(ctx, m, CALLBACK_THREAD, &[u64::from(param)]).unwrap().wide, Some(0));
    m.calls.drain(..).map(|(_, args)| (args[0], args[1], args[2] as u32, args[3], args[4])).collect()
}

#[test]
fn an_asynchronous_websocket_completes_through_the_callback_on_two_lanes() {
    use websocket::{CLOSE_BUFFER, SEND_OPERATION, UTF8_MESSAGE};
    let (port, _) = echo_server(false);
    let (ctx, mut m, request) = async_request(port, 0xFFFF_FFFF);
    let c = |ctx: &ApiContext, m: &mut Calls, name: &str, args: &[u64]| crate::win32::nt6::call(ctx, m, name, args).unwrap().wide.unwrap();
    assert_eq!(c(&ctx, &mut m, "WinHttpSetOption", &[request, u64::from(OPTION_UPGRADE_TO_WEB_SOCKET), 0, 0]), 1);
    assert_eq!(async_call(&ctx, &mut m, request, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), [(STATUS_SENDREQUEST_COMPLETE, 0, 0)]);
    assert_eq!(async_call(&ctx, &mut m, request, "WinHttpReceiveResponse", &[request, 0]), [(STATUS_HEADERS_AVAILABLE, 0, 0)]);
    let socket = c(&ctx, &mut m, "WinHttpWebSocketCompleteUpgrade", &[request, 0x66]);
    assert_ne!(socket, 0);
    // A receive first (it waits for the server), then a send: each on its
    // own lane, so the send is not held up.
    assert_eq!(c(&ctx, &mut m, "WinHttpWebSocketReceive", &[socket, 0x5000, 100, 0, 0]), 0);
    let _ = m.memory.write_bytes(0x3000, b"async hello");
    assert_eq!(c(&ctx, &mut m, "WinHttpWebSocketSend", &[socket, u64::from(UTF8_MESSAGE), 0x3000, 11]), 0);
    let sent = run_thread(&ctx, &mut m, socket as u32 | LANE);
    assert_eq!(sent.len(), 1);
    let (handle, context, status, info, length) = sent[0];
    assert_eq!((handle, context, status, length), (socket, 0x66, STATUS_WRITE_COMPLETE, 8));
    assert_eq!((m.memory.read_u32(info as u32), m.memory.read_u32(info as u32 + 4)), (Some(11), Some(UTF8_MESSAGE)));
    let received = run_thread(&ctx, &mut m, socket as u32);
    assert_eq!(received.len(), 1);
    let (_, _, status, info, _) = received[0];
    assert_eq!(status, STATUS_READ_COMPLETE);
    assert_eq!((m.memory.read_u32(info as u32), m.memory.read_u32(info as u32 + 4)), (Some(11), Some(UTF8_MESSAGE)));
    assert_eq!(m.memory.read_bytes(0x5000, 11).unwrap(), b"async hello");
    assert_ne!(info, sent[0].3, "each lane its own block");
    // The close: CLOSE_COMPLETE.
    assert_eq!(c(&ctx, &mut m, "WinHttpWebSocketClose", &[socket, 1000, 0, 0]), 0);
    let closed = run_thread(&ctx, &mut m, socket as u32 | LANE);
    assert_eq!(closed.iter().map(|c| c.2).collect::<Vec<_>>(), [STATUS_CLOSE_COMPLETE]);
    // A receive after it: the close's buffer type.
    assert_eq!(c(&ctx, &mut m, "WinHttpWebSocketReceive", &[socket, 0x5000, 100, 0, 0]), 0);
    let after = run_thread(&ctx, &mut m, socket as u32);
    assert_eq!(m.memory.read_u32(after[0].3 as u32 + 4), Some(CLOSE_BUFFER));
    // A send after it: REQUEST_ERROR with the operation.
    assert_eq!(c(&ctx, &mut m, "WinHttpWebSocketSend", &[socket, u64::from(UTF8_MESSAGE), 0x3000, 1]), 0);
    let failed = run_thread(&ctx, &mut m, socket as u32 | LANE);
    let (_, _, status, info, length) = failed[0];
    assert_eq!((status, length), (STATUS_REQUEST_ERROR, 24));
    assert_eq!((m.memory.read_u32(info as u32 + 8), m.memory.read_u32(info as u32 + 16)), (Some(4317), Some(SEND_OPERATION)));
}

// ── The asynchronous proxy resolver (#639) ──

/// A server answering every request with a proxy auto-config script.
fn script_server(script: &'static str) -> String {
    let server = Server::start(move |_| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{script}", script.len()).into_bytes());
    server.url("/proxy.pac")
}

/// WINHTTP_AUTOPROXY_OPTIONS at 0x500 for `script`, and `url` at TEXT.
fn proxy_question(m: &mut dyn GuestMemory, url: &str, script: &str) {
    text(m, TEXT, url);
    text(m, TEXT + 0x400, script);
    let _ = m.write_u32(0x500, 2); // WINHTTP_AUTOPROXY_CONFIG_URL
    let _ = m.write_u32(0x504, 0);
    let _ = m.write_ptr(0x508, u64::from(TEXT + 0x400));
}

#[test]
fn the_resolver_answers_through_the_callback_and_gives_every_entry() {
    let script = script_server("function FindProxyForURL(url, host) { return 'PROXY a.example:8080; SOCKS s.example:1080; DIRECT'; }");
    let (mut ctx, memory) = x64();
    ctx.builtin = std::rc::Rc::new([(CALLBACK_THREAD.to_string(), 0x7000_0400)].into_iter().collect());
    let mut m = Calls::new(memory);
    let c = |ctx: &ApiContext, m: &mut Calls, name: &str, args: &[u64]| crate::win32::nt6::call(ctx, m, name, args).unwrap().wide.unwrap();
    // A synchronous session has none.
    let sync = c(&ctx, &mut m, "WinHttpOpen", &[0, u64::from(NO_PROXY), 0, 0, 0]);
    assert_eq!(c(&ctx, &mut m, "WinHttpCreateProxyResolver", &[sync, 0x800]), u64::from(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE));
    let session = c(&ctx, &mut m, "WinHttpOpen", &[0, u64::from(NO_PROXY), 0, 0, u64::from(FLAG_ASYNC)]);
    assert_eq!(c(&ctx, &mut m, "WinHttpSetStatusCallback", &[session, CALLBACK, u64::from(STATUS_GETPROXYFORURL_COMPLETE | STATUS_REQUEST_ERROR), 0]), 0);
    assert_eq!(c(&ctx, &mut m, "WinHttpCreateProxyResolver", &[session, 0x800]), 0);
    let resolver = m.memory.read_u64(0x800).unwrap();
    // No answer yet.
    assert_eq!(c(&ctx, &mut m, "WinHttpGetProxyResult", &[resolver, 0x810]), u64::from(ERROR_WINHTTP_INCORRECT_HANDLE_STATE));
    proxy_question(&mut m, "http://www.example.com/", &script);
    assert_eq!(c(&ctx, &mut m, "WinHttpGetProxyForUrlEx", &[resolver, u64::from(TEXT), 0x500, 0x1234]), 997, "ERROR_IO_PENDING");
    assert_eq!(c(&ctx, &mut m, "WinHttpGetProxyForUrlEx", &[resolver, u64::from(TEXT), 0x500, 0x1234]), u64::from(ERROR_WINHTTP_INCORRECT_HANDLE_STATE), "one at a time");
    let done = run_thread(&ctx, &mut m, resolver as u32);
    assert_eq!(done, [(resolver, 0x1234, STATUS_GETPROXYFORURL_COMPLETE, 0, 0)]);
    // WINHTTP_PROXY_RESULT: three entries of 32 bytes.
    assert_eq!(c(&ctx, &mut m, "WinHttpGetProxyResult", &[resolver, 0x810]), 0);
    assert_eq!(m.memory.read_u32(0x810), Some(3));
    let entries = m.memory.read_u64(0x818).unwrap() as u32;
    let entry = |m: &mut Calls, i: u32| {
        let at = entries + i * 32;
        let text = m.memory.read_u64(at + 16).unwrap() as u32;
        let proxy = if text == 0 { String::new() } else { read_wide(&mut m.memory, text) };
        let port = m.memory.read_bytes(at + 24, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap();
        (m.memory.read_u32(at).unwrap(), m.memory.read_u32(at + 8).unwrap(), proxy, port)
    };
    assert_eq!(entry(&mut m, 0), (1, 1, "a.example".to_string(), 8080));
    assert_eq!(entry(&mut m, 1), (1, 4, "s.example".to_string(), 1080));
    assert_eq!(entry(&mut m, 2), (0, 0, String::new(), 0));
    assert_eq!(c(&ctx, &mut m, "WinHttpFreeProxyResult", &[0x810]), 0);
    assert_eq!((m.memory.read_u32(0x810), m.memory.read_u64(0x818)), (Some(0), Some(0)));
    // A script that cannot be fetched: REQUEST_ERROR, API_GET_PROXY_FOR_URL.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    proxy_question(&mut m, "http://www.example.com/", &format!("http://127.0.0.1:{closed}/x.pac"));
    assert_eq!(c(&ctx, &mut m, "WinHttpGetProxyForUrlEx", &[resolver, u64::from(TEXT), 0x500, 0]), 997);
    let failed = run_thread(&ctx, &mut m, resolver as u32);
    let (_, _, status, info, length) = failed[0];
    assert_eq!((status, length), (STATUS_REQUEST_ERROR, 16));
    assert_eq!(m.memory.read_u64(info as u32), Some(u64::from(API_GET_PROXY_FOR_URL)));
    assert_eq!(m.memory.read_u32(info as u32 + 8), Some(crate::win32::inet::autoproxy::ERROR_UNABLE_TO_DOWNLOAD_SCRIPT));
    // What is wrong with the question: at once.
    proxy_question(&mut m, "ftp://x/", &script);
    assert_eq!(c(&ctx, &mut m, "WinHttpGetProxyForUrlEx", &[resolver, u64::from(TEXT), 0x500, 0]), 12006);
    assert_eq!(c(&ctx, &mut m, "WinHttpGetProxyForUrlEx", &[session, u64::from(TEXT), 0x500, 0]), u64::from(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE));
}

#[test]
fn a_32_bit_program_gets_the_proxy_result_in_its_layout() {
    let script = script_server("function FindProxyForURL(url, host) { return 'PROXY a.example:3128'; }");
    let (mut ctx, memory) = x86();
    ctx.builtin = std::rc::Rc::new([(CALLBACK_THREAD.to_string(), 0x7000_0400)].into_iter().collect());
    let mut m = Calls::new(memory);
    let c = |ctx: &ApiContext, m: &mut Calls, name: &str, args: &[u64]| crate::win32::nt6::call(ctx, m, name, args).unwrap().wide.unwrap() as u32;
    let session = c(&ctx, &mut m, "WinHttpOpen", &[0, u64::from(NO_PROXY), 0, 0, u64::from(FLAG_ASYNC)]);
    assert_eq!(c(&ctx, &mut m, "WinHttpCreateProxyResolver", &[u64::from(session), 0x800]), 0);
    let resolver = m.memory.read_u32(0x800).unwrap();
    assert_eq!(m.memory.read_u32(0x804), Some(0), "a 32-bit handle");
    proxy_question(&mut m, "http://www.example.com/", &script);
    assert_eq!(c(&ctx, &mut m, "WinHttpGetProxyForUrlEx", &[u64::from(resolver), u64::from(TEXT), 0x500, 0]), 997);
    run_thread(&ctx, &mut m, resolver);
    assert_eq!(c(&ctx, &mut m, "WinHttpGetProxyResult", &[u64::from(resolver), 0x810]), 0);
    assert_eq!(m.memory.read_u32(0x810), Some(1));
    // pEntries at 4; an entry of 20 bytes, its text at 12, its port at 16.
    let entries = m.memory.read_u32(0x814).unwrap();
    assert_eq!((m.memory.read_u32(entries), m.memory.read_u32(entries + 8)), (Some(1), Some(1)));
    let text = m.memory.read_u32(entries + 12).unwrap();
    assert_eq!(read_wide(&mut m.memory, text), "a.example");
    assert_eq!(m.memory.read_bytes(entries + 16, 2).unwrap(), 3128u16.to_le_bytes());
}

#[test]
fn a_websocket_receive_with_nothing_yet_comes_off_the_cpu_and_is_made_again() {
    // The runner's threads share one CPU: a receive waiting for the
    // server would stop the program's other threads (the one that sends
    // what the server answers). With nothing to receive it comes off the
    // CPU and is made again when the thread next runs.
    use crate::win32::own_code::testing::Noting;
    let (port, _) = echo_server(false);
    let (mut ctx, mut m) = x64();
    ctx.builtin = std::rc::Rc::new([(CALLBACK_THREAD.to_string(), 0x7000_0400)].into_iter().collect());
    let socket = upgrade(&ctx, &mut m, port);
    let mut n = Noting::new(true);
    n.suspends = true;
    let c = |ctx: &ApiContext, n: &mut Noting, name: &str, args: &[u64]| crate::win32::nt6::call(ctx, n, name, args).unwrap().wide.unwrap();
    let receive = [socket, 0x5000, 100, 0x970, 0x974];
    assert_eq!(c(&ctx, &mut n, "WinHttpWebSocketReceive", &receive), 0);
    assert!(n.suspended, "off the CPU");
    n.suspended = false;
    // Off the CPU it waits for its connection (#2249): the scheduler's
    // looks while nothing comes do not make the call again (with no wait
    // filed, every look did, each call reading the connection for 2 ms),
    // and no time ends the wait.
    let thread = n.current_thread();
    let ready = |ctx: &ApiContext| websocket::wait_ready(&ctx.shared.borrow(), thread);
    assert!((0..50).all(|_| ready(&ctx) == Some(false)), "50 looks, the call made again by none");
    assert_eq!(websocket::wait_due(&ctx.shared.borrow(), thread), Some(None));
    assert!(websocket::waiting(&ctx), "socket activity wakes the thread that runs it");
    assert_eq!(websocket::wait_ready(&ctx.shared.borrow(), thread + 1), None, "another thread does not wait so");
    let _ = n.memory.write_bytes(0x3000, b"again");
    assert_eq!(c(&ctx, &mut n, "WinHttpWebSocketSend", &[socket, u64::from(websocket::UTF8_MESSAGE), 0x3000, 5]), 0);
    // The server's echo ends the wait (10 s at most for it to come).
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while ready(&ctx) != Some(true) {
        assert!(std::time::Instant::now() < deadline, "the echo came");
    }
    assert_eq!(c(&ctx, &mut n, "WinHttpWebSocketReceive", &receive), 0);
    assert!(!n.suspended);
    assert_eq!(ready(&ctx), None, "made again, it waits no more");
    assert_eq!((n.memory.read_u32(0x970), n.memory.read_bytes(0x5000, 5)), (Some(5), Some(b"again".to_vec())));
    // Asynchronously: its callback thread comes off the CPU, the receive
    // kept first in line, and goes on in the callback once a message came.
    with_handles(&ctx, |handles| {
        let entry = handles.entries.get_mut(&(socket as u32)).unwrap();
        (entry.asynchronous, entry.callback, entry.notify) = (true, CALLBACK, u32::MAX);
    });
    assert_eq!(c(&ctx, &mut n, "WinHttpWebSocketReceive", &[socket, 0x5000, 100, 0, 0]), 0);
    assert_eq!(n.threads, [(0x7000_0400, socket as u32)]);
    n.at_entry(0x6ad0_ff38, 0x7000_0010);
    assert_eq!(c(&ctx, &mut n, CALLBACK_THREAD, &[socket]), 0);
    assert!(n.suspended && n.resumed_full.is_none(), "no callback yet");
    let connection = with_handles(&ctx, |handles| match &handles.entries[&(socket as u32)].item {
        Item::WebSocket(socket) => socket.connection.clone(),
        _ => unreachable!(),
    });
    connection.send_frame(true, crate::win32::inet::websocket::TEXT, b"later").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(100));
    n.suspended = false;
    assert_eq!(c(&ctx, &mut n, CALLBACK_THREAD, &[0xDEAD]), 0, "made again");
    let full = n.resumed_full.clone().expect("goes on in the callback");
    assert_eq!((full.rip, full.gpr[1], full.gpr[8]), (CALLBACK, socket, u64::from(STATUS_READ_COMPLETE)));
    assert_eq!(n.memory.read_bytes(0x5000, 5).unwrap(), b"later");
}
