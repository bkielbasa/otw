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
