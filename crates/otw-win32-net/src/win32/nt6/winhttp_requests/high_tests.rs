//! WinHTTP's calls of a 64-bit program whose strings, buffers,
//! structures and outs are above 4 GiB (#2028): read and written at their
//! whole addresses (the accept types' array and its strings,
//! WINHTTP_PROXY_INFO and URL_COMPONENTS with the pointers in them, a
//! body sent, written and read), and nothing written in the low 64 KiB.
//! The handles, OTW's, fit 32 bits. The server is a loopback one of the
//! test's own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::inet::client::tests::Server;
use crate::win32::nt6::testing::High;

const H: u64 = 0x8_0000_0000;
/// HTTP_QUERY_CUSTOM | HTTP_QUERY_FLAG_REQUEST_HEADERS, and the status.
const REQUEST_CUSTOM: u64 = 65535 | 0x8000_0000;
const STATUS_CODE: u64 = 19;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn api(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"))
}

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(at, &units).unwrap();
    at
}

fn text(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(m, at))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// WinHttpOpen, WinHttpConnect and WinHttpOpenRequest with every string
/// and the accept types above 4 GiB: the three handles.
fn open(ctx: &ApiContext, m: &mut High, host: &str, port: u16, verb: &str) -> (u64, u64, u64) {
    let agent = put(m, H, "OTW-High/1.0");
    let session = api(ctx, m, "WinHttpOpen", &[agent, u64::from(NO_PROXY), 0, 0, 0]);
    assert_ne!(session, 0);
    let host = put(m, H + 0x200, host);
    let connect = api(ctx, m, "WinHttpConnect", &[session, host, u64::from(port), 0]);
    assert_ne!(connect, 0);
    let verb = put(m, H + 0x300, verb);
    let object = put(m, H + 0x340, "/a");
    let version = put(m, H + 0x380, "HTTP/1.1");
    let referrer = put(m, H + 0x3C0, "http://r.test/");
    let accept = put(m, H + 0x400, "text/*");
    m.write_u64_at(H + 0x500, accept).unwrap();
    m.write_u64_at(H + 0x508, 0).unwrap();
    let request = api(ctx, m, "WinHttpOpenRequest", &[connect, verb, object, version, referrer, H + 0x500, 0]);
    assert_ne!(request, 0);
    (session, connect, request)
}

/// WinHttpQueryHeaders of `level` (`name` for a custom one), its buffer,
/// length and index above 4 GiB: the text and the index after.
fn header(ctx: &ApiContext, m: &mut High, request: u64, level: u64, name: &str) -> (String, u32) {
    let name = if name.is_empty() { 0 } else { put(m, H + 0x700, name) };
    m.write_u32_at(H + 0x900, 0x400).unwrap();
    m.write_u32_at(H + 0x908, 0).unwrap();
    if api(ctx, m, "WinHttpQueryHeaders", &[request, level, name, H + 0x800, H + 0x900, H + 0x908]) == 0 {
        return (String::new(), 0);
    }
    (text(m, H + 0x800), m.read_u32_at(H + 0x908).unwrap())
}

#[test]
fn a_sessions_and_requests_strings_options_and_urls_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    // WinHttpOpen with a named proxy and its bypass up there.
    let (agent, list, bypass) = (put(&mut m, H, "OTW-High/1.0"), put(&mut m, H + 0x40, "proxy.lan:8080"), put(&mut m, H + 0x80, "<local>"));
    let session = api(&ctx, &mut m, "WinHttpOpen", &[agent, u64::from(NAMED_PROXY), list, bypass, 0]);
    assert_ne!(session, 0);
    // WINHTTP_PROXY_INFO back: its strings' pointers 8 bytes each.
    let (info, length) = (H + 0x1000, H + 0x1100);
    m.write_u32_at(length, 24).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpQueryOption", &[session, u64::from(OPTION_PROXY), info, length]), 1);
    assert_eq!(m.read_u32_at(info), Some(NAMED_PROXY));
    let (list_at, bypass_at) = (m.read_u64_at(info + 8).unwrap(), m.read_u64_at(info + 16).unwrap());
    assert_eq!((text(&mut m, list_at), text(&mut m, bypass_at)), ("proxy.lan:8080".into(), "<local>".into()));
    // The agent, read back and set.
    m.write_u32_at(length, 200).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpQueryOption", &[session, u64::from(OPTION_USER_AGENT), H + 0x1200, length]), 1);
    assert_eq!((text(&mut m, H + 0x1200), m.read_u32_at(length)), ("OTW-High/1.0".into(), Some(24)));
    let other = put(&mut m, H + 0x1400, "Other/2");
    assert_eq!(api(&ctx, &mut m, "WinHttpSetOption", &[session, u64::from(OPTION_USER_AGENT), other, 7]), 1);
    m.write_u32_at(length, 200).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpQueryOption", &[session, u64::from(OPTION_USER_AGENT), H + 0x1200, length]), 1);
    assert_eq!(text(&mut m, H + 0x1200), "Other/2");
    // A context value (pointer-sized) and a DWORD, in and out whole.
    m.write_u64_at(H + 0x1500, H + 0x55).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpSetOption", &[session, u64::from(OPTION_CONTEXT_VALUE), H + 0x1500, 8]), 1);
    m.write_u32_at(length, 8).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpQueryOption", &[session, u64::from(OPTION_CONTEXT_VALUE), H + 0x1508, length]), 1);
    assert_eq!(m.read_u64_at(H + 0x1508), Some(H + 0x55));
    m.write_u32_at(H + 0x1600, 1234).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpSetOption", &[session, u64::from(OPTION_CONNECT_TIMEOUT), H + 0x1600, 4]), 1);
    m.write_u32_at(length, 4).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpQueryOption", &[session, u64::from(OPTION_CONNECT_TIMEOUT), H + 0x1604, length]), 1);
    assert_eq!(m.read_u32_at(H + 0x1604), Some(1234));
    // WinHttpSetOption(PROXY): WINHTTP_PROXY_INFO and its strings above.
    let named = put(&mut m, H + 0x1800, "other.lan:3128");
    m.write_u32_at(H + 0x1700, NAMED_PROXY).unwrap();
    m.write_u64_at(H + 0x1708, named).unwrap();
    m.write_u64_at(H + 0x1710, 0).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpSetOption", &[session, u64::from(OPTION_PROXY), H + 0x1700, 24]), 1);
    m.write_u32_at(length, 24).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpQueryOption", &[session, u64::from(OPTION_PROXY), info, length]), 1);
    let list_at = m.read_u64_at(info + 8).unwrap();
    assert_eq!(text(&mut m, list_at), "other.lan:3128");

    // A request: its verb, object, version, referrer and accept types.
    let (_, _, request) = open(&ctx, &mut m, "example.test", 0, "POST");
    let extra = put(&mut m, H + 0x600, "X-Test: 1\r\n");
    assert_eq!(api(&ctx, &mut m, "WinHttpAddRequestHeaders", &[request, extra, u64::from(u32::MAX), u64::from(http::ADD)]), 1);
    assert_eq!(header(&ctx, &mut m, request, REQUEST_CUSTOM, "X-Test"), ("1".into(), 1), "the index whole too");
    assert_eq!(header(&ctx, &mut m, request, REQUEST_CUSTOM, "Accept").0, "text/*");
    assert_eq!(header(&ctx, &mut m, request, REQUEST_CUSTOM, "Referer").0, "http://r.test/");
    assert_eq!(header(&ctx, &mut m, request, REQUEST_CUSTOM, "User-Agent").0, "OTW-High/1.0");
    m.write_u32_at(length, 200).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpQueryOption", &[request, u64::from(OPTION_URL), H + 0x1200, length]), 1);
    assert_eq!(text(&mut m, H + 0x1200), "http://example.test/a");

    // WinHttpCrackUrl: the URL and URL_COMPONENTS above, the parts'
    // pointers written whole into the URL.
    let url = "https://www.example.com:8443/a/b?c=1";
    let at = put(&mut m, H + 0xA00, url);
    let components = H + 0xB00;
    m.write_bytes_at(components, &[0; 104]).unwrap();
    m.write_u32_at(components, 104).unwrap();
    for slot in 0..6 {
        m.write_u32_at(components + 16 + slot * 16, 1).unwrap();
    }
    assert_eq!(api(&ctx, &mut m, "WinHttpCrackUrl", &[at, 0, 0, components]), 1);
    let host = m.read_u64_at(components + 24).unwrap();
    assert_eq!((host, m.read_u32_at(components + 32)), (at + 2 * 8, Some(15)));
    assert_eq!(m.read_bytes_at(components + 36, 2).unwrap(), 8443u16.to_le_bytes());
    // WinHttpCreateUrl back from them, into a buffer above.
    m.write_u32_at(H + 0xD80, 100).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpCreateUrl", &[components, 0, H + 0xD00, H + 0xD80]), 1);
    assert_eq!((text(&mut m, H + 0xD00), m.read_u32_at(H + 0xD80)), (url.into(), Some(url.len() as u32)));
    // Parts given whole (NUL-ended), the scheme by its number.
    m.write_bytes_at(components, &[0; 104]).unwrap();
    let (host, path) = (put(&mut m, H + 0xE00, "example.org"), put(&mut m, H + 0xE40, "index.html"));
    m.write_u32_at(components + 20, SCHEME_HTTPS as u32).unwrap();
    m.write_u64_at(components + 24, host).unwrap();
    m.write_u64_at(components + 72, path).unwrap();
    m.write_u32_at(H + 0xD80, 100).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpCreateUrl", &[components, 0, H + 0xD00, H + 0xD80]), 1);
    assert_eq!(text(&mut m, H + 0xD00), "https://example.org/index.html");
    low_half_untouched(&m);
}

#[test]
fn a_body_sent_written_and_read_above_4_gib_is_whole() {
    let (ctx, mut m) = x64();
    let server = Server::start(|request| {
        let body = request.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
        format!("HTTP/1.1 201 Created\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    });
    let (_, _, request) = open(&ctx, &mut m, "127.0.0.1", server.port, "POST");
    // Headers and three bytes with the request, of seven: the rest written.
    let extra = put(&mut m, H + 0x600, "X-More: 2\r\n");
    m.write_bytes_at(H + 0x2000, b"abcdefg").unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpSendRequest", &[request, extra, u64::from(u32::MAX), H + 0x2000, 3, 7, 0]), 1);
    m.write_u32_at(H + 0x3000, 0xAAAA).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpWriteData", &[request, H + 0x2003, 4, H + 0x3000]), 1);
    assert_eq!(m.read_u32_at(H + 0x3000), Some(4));
    assert_eq!(api(&ctx, &mut m, "WinHttpReceiveResponse", &[request, 0]), 1);
    assert_eq!(header(&ctx, &mut m, request, STATUS_CODE, "").0, "201");
    let seen = server.requests.lock().unwrap()[0].clone();
    assert!(seen.contains("X-More: 2\r\n") && seen.ends_with("abcdefg"), "{seen}");
    // The body, its count and what was read, all above 4 GiB.
    let mut body = Vec::new();
    loop {
        m.write_u32_at(H + 0x3008, 0xAAAA).unwrap();
        assert_eq!(api(&ctx, &mut m, "WinHttpQueryDataAvailable", &[request, H + 0x3008]), 1);
        let available = m.read_u32_at(H + 0x3008).unwrap();
        assert_ne!(available, 0xAAAA);
        assert_eq!(api(&ctx, &mut m, "WinHttpReadData", &[request, H + 0x4000, 5, H + 0x3010]), 1);
        let read = m.read_u32_at(H + 0x3010).unwrap();
        if available == 0 {
            assert_eq!(read, 0);
            break;
        }
        body.extend(m.read_bytes_at(H + 0x4000, read as usize).unwrap());
    }
    assert_eq!(body, b"abcdefg");
    low_half_untouched(&m);
}

/// Send and receive: the status.
fn round(ctx: &ApiContext, m: &mut High, request: u64) -> String {
    assert_eq!(api(ctx, m, "WinHttpSendRequest", &[request, 0, 0, 0, 0, 0, 0]), 1);
    assert_eq!(api(ctx, m, "WinHttpReceiveResponse", &[request, 0]), 1);
    header(ctx, m, request, STATUS_CODE, "").0
}

#[test]
fn a_401s_schemes_and_the_credentials_answering_it_are_whole() {
    use auth::{SCHEME_BASIC, TARGET_SERVER};
    let (ctx, mut m) = x64();
    let server = super::tests::guarded("Basic realm=\"otw\"");
    let (_, _, request) = open(&ctx, &mut m, "127.0.0.1", server.port, "GET");
    assert_eq!(round(&ctx, &mut m, request), "401");
    for at in [H + 0x960, H + 0x964, H + 0x968] {
        m.write_u32_at(at, 0xEEEE).unwrap();
    }
    assert_eq!(api(&ctx, &mut m, "WinHttpQueryAuthSchemes", &[request, H + 0x960, H + 0x964, H + 0x968]), 1);
    let outs: Vec<Option<u32>> = [H + 0x960, H + 0x964, H + 0x968].into_iter().map(|at| m.read_u32_at(at)).collect();
    assert_eq!(outs, [Some(SCHEME_BASIC), Some(SCHEME_BASIC), Some(TARGET_SERVER)]);
    // The name and password above 4 GiB: "user:pw" goes with the request.
    let (user, password) = (put(&mut m, H + 0xA00, "user"), put(&mut m, H + 0xA80, "pw"));
    assert_eq!(api(&ctx, &mut m, "WinHttpSetCredentials", &[request, u64::from(TARGET_SERVER), u64::from(SCHEME_BASIC), user, password, 0]), 1);
    assert_eq!(round(&ctx, &mut m, request), "200");
    assert!(server.requests.lock().unwrap()[1].contains("Authorization: Basic dXNlcjpwdw==\r\n"));
    low_half_untouched(&m);
}

#[test]
fn a_websockets_buffers_and_outs_above_4_gib_are_whole() {
    use websocket::{CLOSE_BUFFER, UTF8_MESSAGE};
    let (ctx, mut m) = x64();
    let (port, seen) = super::tests::echo_server(false);
    let (_, _, request) = open(&ctx, &mut m, "127.0.0.1", port, "GET");
    assert_eq!(api(&ctx, &mut m, "WinHttpSetOption", &[request, u64::from(OPTION_UPGRADE_TO_WEB_SOCKET), 0, 0]), 1);
    assert_eq!(round(&ctx, &mut m, request), "101");
    let socket = api(&ctx, &mut m, "WinHttpWebSocketCompleteUpgrade", &[request, H + 0x55]);
    assert_ne!(socket, 0);
    // Sent from above 4 GiB, received there with its count and type.
    m.write_bytes_at(H + 0x3000, b"hello high").unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpWebSocketSend", &[socket, u64::from(UTF8_MESSAGE), H + 0x3000, 10]), 0);
    let (count, kind) = (H + 0x970, H + 0x974);
    m.write_u32_at(count, 0xEEEE).unwrap();
    m.write_u32_at(kind, 0xEEEE).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpWebSocketReceive", &[socket, H + 0x5000, 100, count, kind]), 0);
    // (Echoed: the server had the frame.)
    assert_eq!(seen.lock().unwrap()[0].payload, b"hello high".to_vec());
    assert_eq!((m.read_u32_at(count), m.read_u32_at(kind)), (Some(10), Some(UTF8_MESSAGE)));
    assert_eq!(m.read_bytes_at(H + 0x5000, 10).unwrap(), b"hello high".to_vec());
    // The close's reason from above, its status and reason read back there.
    m.write_bytes_at(H + 0x3000, b"bye").unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpWebSocketClose", &[socket, 1000, H + 0x3000, 3]), 0);
    m.write_u32_at(H + 0x984, 0xEEEE).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpWebSocketQueryCloseStatus", &[socket, H + 0x980, H + 0x3100, 100, H + 0x984]), 0);
    assert_eq!(m.read_bytes_at(H + 0x980, 2).unwrap(), 1000u16.to_le_bytes());
    assert_eq!((m.read_u32_at(H + 0x984), m.read_bytes_at(H + 0x3100, 3).unwrap()), (Some(3), b"bye".to_vec()));
    assert_eq!(api(&ctx, &mut m, "WinHttpWebSocketReceive", &[socket, H + 0x5000, 10, count, kind]), 0);
    assert_eq!(m.read_u32_at(kind), Some(CLOSE_BUFFER));
    low_half_untouched(&m);
}

#[test]
fn a_proxy_resolvers_handle_and_result_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let agent = put(&mut m, H, "OTW-High/1.0");
    // WINHTTP_FLAG_ASYNC: a resolver needs an asynchronous session.
    let session = api(&ctx, &mut m, "WinHttpOpen", &[agent, u64::from(NO_PROXY), 0, 0, u64::from(FLAG_ASYNC)]);
    m.write_u64_at(H + 0x100, u64::MAX).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpCreateProxyResolver", &[session, H + 0x100]), 0);
    let resolver = m.read_u64_at(H + 0x100).unwrap();
    assert!(resolver != 0 && resolver < 1 << 32, "{resolver:#x}");
    // WinHttpGetProxyForUrlEx's URL, WINHTTP_AUTOPROXY_OPTIONS (flags
    // WINHTTP_AUTOPROXY_CONFIG_URL) and the script's name above 4 GiB:
    // an ftp URL is ERROR_WINHTTP_UNRECOGNIZED_SCHEME, at once (cut, the
    // URL would be empty, ERROR_WINHTTP_INVALID_URL).
    let url = put(&mut m, H + 0x400, "ftp://files.example/");
    let script = put(&mut m, H + 0x500, "http://127.0.0.1:9/proxy.pac");
    m.write_bytes_at(H + 0x600, &[0; 32]).unwrap();
    m.write_u32_at(H + 0x600, 2).unwrap();
    m.write_u64_at(H + 0x608, script).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpGetProxyForUrlEx", &[resolver, url, H + 0x600, 0]), 12006);
    // The script's answer, as the resolver's thread keeps it.
    with_handles(&ctx, |handles| match handles.get_mut(resolver as u32).map(|e| &mut e.item) {
        Some(Item::Resolver(r)) => r.answer = Some("PROXY p.lan:8080; DIRECT".into()),
        _ => panic!("a resolver"),
    });
    // WINHTTP_PROXY_RESULT above 4 GiB: its count and entries' pointer.
    let result = H + 0x200;
    assert_eq!(api(&ctx, &mut m, "WinHttpGetProxyResult", &[resolver, result]), 0);
    assert_eq!(m.read_u32_at(result), Some(2));
    let entries = m.read_u64_at(result + 8).unwrap();
    assert_ne!(entries, 0);
    let proxy = m.read_u64_at(entries + 16).unwrap();
    assert_eq!(text(&mut m, proxy), "p.lan");
    assert_eq!(api(&ctx, &mut m, "WinHttpFreeProxyResult", &[result]), 0);
    assert_eq!((m.read_u32_at(result), m.read_u64_at(result + 8)), (Some(0), Some(0)));
    low_half_untouched(&m);
}

/// A HINTERNET above 4 GiB whose low half is one of OTW's (Round 19 of
/// #2028): none of OTW's, so ERROR_INVALID_HANDLE (6), and the handle at
/// its low half is neither closed nor changed. WinHttpFreeProxyResult of
/// a result whose entries are above 4 GiB frees none of OTW's blocks.
#[test]
fn a_hinternet_above_4_gib_is_none_of_otws_handles() {
    let (ctx, mut m) = x64();
    let (session, connect, request) = open(&ctx, &mut m, "example.invalid", 80, "GET");
    let last_error = |ctx: &ApiContext| ctx.shared.borrow().last_error;
    for handle in [session, connect, request] {
        let alias = (1 << 32) | handle;
        assert_eq!(api(&ctx, &mut m, "WinHttpCloseHandle", &[alias]), 0);
        assert_eq!(last_error(&ctx), 6, "WinHttpCloseHandle");
        assert_eq!(api(&ctx, &mut m, "WinHttpSetTimeouts", &[alias, 1, 1, 1, 1]), 0);
        assert_eq!(last_error(&ctx), 6, "WinHttpSetTimeouts");
        assert_eq!(api(&ctx, &mut m, "WinHttpQueryAuthSchemes", &[alias, H + 0x1000, H + 0x1004, H + 0x1008]), 0);
        assert_eq!(last_error(&ctx), 6, "WinHttpQueryAuthSchemes");
        assert_eq!(api(&ctx, &mut m, "WinHttpWebSocketClose", &[alias, 1000, 0, 0]), 6);
        assert_eq!(crate::win32::nt6::winhttp::call(&ctx, &mut m, "WinHttpResetAutoProxy", &[alias, 0]), Some(6));
    }
    // The handles at the low halves are still open, as they were.
    assert_eq!(api(&ctx, &mut m, "WinHttpSetTimeouts", &[request, 1, 1, 1, 1]), 1);
    for handle in [request, connect, session] {
        assert_eq!(api(&ctx, &mut m, "WinHttpCloseHandle", &[handle]), 1);
    }
    // A WINHTTP_PROXY_RESULT whose entries are above 4 GiB, with an OTW
    // block at their low half.
    let block = ctx.shared.borrow().heap.alloc(64).unwrap();
    let result = H + 0x2000;
    m.write_u32_at(result, 1).unwrap();
    m.write_u64_at(result + 8, (1 << 32) | u64::from(block)).unwrap();
    assert_eq!(api(&ctx, &mut m, "WinHttpFreeProxyResult", &[result]), 0);
    assert!(ctx.shared.borrow().heap.size_of(block).is_some(), "OTW's block is still there");
    low_half_untouched(&m);
}
