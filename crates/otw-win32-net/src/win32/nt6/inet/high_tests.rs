//! WININET's calls of a 64-bit program whose strings, buffers,
//! structures and outs are above 4 GiB (#2028): read and written at their
//! whole addresses, the pointers given back into them whole, and nothing
//! written in the low 64 KiB. No server: the calls before a request is
//! sent.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const H: u64 = 0x8_0000_0000;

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

/// The connection state's flags and name, the last response's outs, a
/// session's agent and proxy strings, its agent read back, the global
/// version, proxy info (its string pointers into the buffer) and a
/// per-connection list.
#[test]
fn a_sessions_strings_and_options_above_4_gib_are_whole() {
    // (A drive of its own: the machine's proxy settings are its registry's.)
    let _drive = crate::win32::netcfg::tests::Drive::new("inet-high");
    let (ctx, mut m) = x64();
    let (flags, name) = (H, H + 0x10);
    m.write_u32_at(flags, 0xEEEE).unwrap();
    api(&ctx, &mut m, "InternetGetConnectedStateExW", &[flags, name, 64, 0]);
    assert!(matches!(m.read_u32_at(flags), Some(2 | 0x20)));
    assert_eq!(text(&mut m, name), "LAN Connection");
    let (error, buffer, length) = (H + 0x100, H + 0x200, H + 0x300);
    m.write_u32_at(error, 7).unwrap();
    m.write_u32_at(length, 64).unwrap();
    assert_eq!(api(&ctx, &mut m, "InternetGetLastResponseInfoW", &[error, buffer, length]), 1);
    assert_eq!((m.read_u32_at(error), m.read_u32_at(length)), (Some(0), Some(0)));
    // INTERNET_OPEN_TYPE_PROXY with its list and bypass.
    let (agent, list, bypass) = (put(&mut m, H + 0x400, "Agent/1.0"), put(&mut m, H + 0x500, "proxy:8080"), put(&mut m, H + 0x600, "<local>"));
    let session = api(&ctx, &mut m, "InternetOpenW", &[agent, 3, list, bypass, 0]);
    assert_ne!(session, 0);
    let (out, room) = (H + 0x1000, H + 0x1800);
    m.write_u32_at(room, 64).unwrap();
    assert_eq!(api(&ctx, &mut m, "InternetQueryOptionW", &[session, u64::from(OPTION_USER_AGENT), out, room]), 1);
    assert_eq!((text(&mut m, out), m.read_u32_at(room)), ("Agent/1.0".into(), Some(9)));
    // INTERNET_PROXY_INFO set on the session: its string pointers whole.
    let info = H + 0x2000;
    m.write_u32_at(info, 1).unwrap();
    m.write_u64_at(info + 8, list).unwrap();
    m.write_u64_at(info + 16, bypass).unwrap();
    assert_eq!(api(&ctx, &mut m, "InternetSetOptionW", &[session, u64::from(OPTION_PROXY), info, 24]), 1);
    // INTERNET_OPTION_CONTEXT_VALUE: the pointer-sized value whole.
    m.write_u64_at(info, H + 0x77).unwrap();
    assert_eq!(api(&ctx, &mut m, "InternetSetOptionW", &[session, u64::from(OPTION_CONTEXT_VALUE), info, 8]), 1);
    m.write_u32_at(room, 8).unwrap();
    assert_eq!(api(&ctx, &mut m, "InternetQueryOptionW", &[session, u64::from(OPTION_CONTEXT_VALUE), out, room]), 1);
    assert_eq!(m.read_u64_at(out), Some(H + 0x77));
    // The version, 1.2.
    m.write_u32_at(room, 8).unwrap();
    assert_eq!(api(&ctx, &mut m, "InternetQueryOptionW", &[0, u64::from(OPTION_VERSION), out, room]), 1);
    assert_eq!(m.read_bytes_at(out, 8), Some(vec![1, 0, 0, 0, 2, 0, 0, 0]));
    // The machine's proxy info: its strings after the 24-byte header,
    // pointed at whole.
    m.write_u32_at(room, 0x400).unwrap();
    assert_eq!(api(&ctx, &mut m, "InternetQueryOptionW", &[0, u64::from(OPTION_PROXY), out, room]), 1);
    assert_eq!(m.read_u64_at(out + 8), Some(out + 24));
    assert!(m.read_u64_at(out + 16).is_some_and(|p| p > out + 24));
    // INTERNET_PER_CONN_OPTION_LIST (32 bytes) with one option,
    // INTERNET_PER_CONN_FLAGS, at a pOptions above 4 GiB.
    let (option_list, options) = (H + 0x3000, H + 0x3100);
    m.write_bytes_at(option_list, &[0; 32]).unwrap();
    m.write_u32_at(option_list, 32).unwrap();
    m.write_u32_at(option_list + 16, 1).unwrap();
    m.write_u64_at(option_list + 24, options).unwrap();
    m.write_u32_at(options, 1).unwrap();
    m.write_u64_at(options + 8, 0xEEEE_EEEE).unwrap();
    m.write_u32_at(room, 32).unwrap();
    assert_eq!(api(&ctx, &mut m, "InternetQueryOptionW", &[0, u64::from(OPTION_PER_CONNECTION), option_list, room]), 1);
    let flags_value = m.read_u64_at(options + 8).unwrap();
    assert!(flags_value != 0xEEEE_EEEE && flags_value & 1 != 0, "PROXY_TYPE_DIRECT among {flags_value:#x}");
    assert_eq!(api(&ctx, &mut m, "InternetCloseHandle", &[session]), 1);
    low_half_untouched(&m);
}

/// A connection's host and credentials, a request's verb, object,
/// version, referrer and accept types (an array of pointers above
/// 4 GiB), a header added and the request's headers read back by name,
/// HttpSendRequestEx's INTERNET_BUFFERS and InternetWriteFile's data and
/// count, and a URL cracked in place.
#[test]
fn a_requests_strings_buffers_and_url_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let agent = put(&mut m, H, "Agent/1.0");
    let session = api(&ctx, &mut m, "InternetOpenW", &[agent, 1, 0, 0, 0]);
    let (host, user, password) = (put(&mut m, H + 0x100, "example.com"), put(&mut m, H + 0x200, "user"), put(&mut m, H + 0x300, "secret"));
    let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, 80, user, password, 3, 0, 0]);
    assert_ne!(connect, 0);
    let (verb, object, version, referrer) =
        (put(&mut m, H + 0x400, "POST"), put(&mut m, H + 0x500, "/upload"), put(&mut m, H + 0x600, "HTTP/1.1"), put(&mut m, H + 0x700, "http://referrer/"));
    let (accept, types) = (put(&mut m, H + 0x800, "text/html"), H + 0x900);
    m.write_u64_at(types, accept).unwrap();
    m.write_u64_at(types + 8, 0).unwrap();
    let request = api(&ctx, &mut m, "HttpOpenRequestW", &[connect, verb, object, version, referrer, types, 0, 0]);
    assert_ne!(request, 0);
    let header = put(&mut m, H + 0xA00, "X-Test: 1");
    assert_eq!(api(&ctx, &mut m, "HttpAddRequestHeadersW", &[request, header, u64::from(u32::MAX), u64::from(http::ADD)]), 1);
    // HttpQueryInfo(HTTP_QUERY_FLAG_REQUEST_HEADERS | HTTP_QUERY_CUSTOM),
    // the name in the buffer, its index above 4 GiB too.
    let (buffer, length, index) = (H + 0x1000, H + 0x1800, H + 0x1900);
    let custom = u64::from(QUERY_FLAG_REQUEST_HEADERS | http::QUERY_CUSTOM);
    for (name, want) in [("X-Test", "1"), ("Accept", "text/html"), ("Referer", "http://referrer/")] {
        put(&mut m, buffer, name);
        m.write_u32_at(length, 0x100).unwrap();
        m.write_u32_at(index, 0).unwrap();
        assert_eq!(api(&ctx, &mut m, "HttpQueryInfoW", &[request, custom, buffer, length, index]), 1, "{name}");
        assert_eq!(text(&mut m, buffer), want);
        assert_eq!(m.read_u32_at(length), Some(2 * want.len() as u32));
        assert_eq!(m.read_u32_at(index), Some(1));
    }
    // INTERNET_BUFFERS (64-bit: lpcszHeader at 16, dwHeadersLength at 24,
    // lpvBuffer at 32, dwBufferLength at 40), then the rest of the body.
    let (buffers, more, body, written) = (H + 0x2000, put(&mut m, H + 0x2100, "X-More: 2"), H + 0x2200, H + 0x2300);
    m.write_bytes_at(buffers, &[0; 56]).unwrap();
    m.write_u32_at(buffers, 56).unwrap();
    m.write_u64_at(buffers + 16, more).unwrap();
    m.write_u32_at(buffers + 24, 9).unwrap();
    m.write_bytes_at(body, b"hello").unwrap();
    m.write_u64_at(buffers + 32, body).unwrap();
    m.write_u32_at(buffers + 40, 5).unwrap();
    assert_eq!(api(&ctx, &mut m, "HttpSendRequestExW", &[request, buffers, 0, 0, 0]), 1);
    put(&mut m, buffer, "X-More");
    m.write_u32_at(length, 0x100).unwrap();
    assert_eq!(api(&ctx, &mut m, "HttpQueryInfoW", &[request, custom, buffer, length, 0]), 1);
    assert_eq!(text(&mut m, buffer), "2");
    assert_eq!(api(&ctx, &mut m, "InternetWriteFile", &[request, body, 5, written]), 1);
    assert_eq!(m.read_u32_at(written), Some(5));
    let kept = with_handles(&ctx, |handles| match handles.get(request as u32).map(|e| &e.item) {
        Some(Item::Request(Request { stage: Stage::Writing(body), .. })) => body.clone(),
        _ => Vec::new(),
    });
    assert_eq!(kept, b"hellohello");
    // InternetCrackUrlW in place: the host's pointer into the URL whole.
    let url = put(&mut m, H + 0x3000, "https://download.example.org/a.exe");
    let components = H + 0x3800;
    m.write_bytes_at(components, &[0; 104]).unwrap();
    m.write_u32_at(components, 104).unwrap();
    for length_at in [16, 32, 48, 64, 80, 96] {
        m.write_u32_at(components + length_at, 1).unwrap();
    }
    assert_eq!(api(&ctx, &mut m, "InternetCrackUrlW", &[url, 0, 0, components]), 1);
    assert_eq!(m.read_u64_at(components + 24), Some(url + 8 * 2));
    assert_eq!(m.read_u32_at(components + 32), Some(20));
    assert_eq!(m.read_u64_at(components + 72), Some(url + 28 * 2), "the path");
    for handle in [request, connect, session] {
        assert_eq!(api(&ctx, &mut m, "InternetCloseHandle", &[handle]), 1);
    }
    low_half_untouched(&m);
}

/// A status callback in a 64-bit image, above 4 GiB: kept whole, given
/// back whole as the one before by the next InternetSetStatusCallback and
/// by InternetQueryOption(INTERNET_OPTION_CALLBACK).
#[test]
fn a_status_callback_above_4_gib_is_kept_and_given_back_whole() {
    let (ctx, mut m) = x64();
    let agent = put(&mut m, H, "High/1.0");
    let session = api(&ctx, &mut m, "InternetOpenW", &[agent, 0, 0, 0, 0]);
    assert_ne!(session, 0);
    let (first, second) = (0x7FF6_1234_5000u64, 0x7FF6_1234_6000u64);
    let (value, length) = (H + 0x100, H + 0x108);
    for name in ["InternetSetStatusCallbackW", "InternetSetStatusCallbackA", "InternetSetStatusCallback"] {
        assert_eq!(api(&ctx, &mut m, name, &[session, first]), 0, "{name}: none before");
        assert_eq!(api(&ctx, &mut m, name, &[session, second]), first, "{name}: the one before, whole");
        m.write_u32_at(length, 8).unwrap();
        assert_eq!(api(&ctx, &mut m, "InternetQueryOptionW", &[session, u64::from(OPTION_CALLBACK), value, length]), 1);
        assert_eq!(m.read_u64_at(value), Some(second), "{name}: INTERNET_OPTION_CALLBACK");
        assert_eq!(api(&ctx, &mut m, name, &[session, 0]), second);
    }
    low_half_untouched(&m);
}

/// A HINTERNET above 4 GiB whose low half is one of OTW's (Round 19 of
/// #2028): none of OTW's, so ERROR_INVALID_HANDLE (6), and the session
/// and connection at its low half are neither closed nor read; one whose
/// low half is 0 is no NULL (the global options).
#[test]
fn a_hinternet_above_4_gib_is_none_of_otws_handles() {
    let (ctx, mut m) = x64();
    let agent = put(&mut m, H, "High/1.0");
    let session = api(&ctx, &mut m, "InternetOpenW", &[agent, 1, 0, 0, 0]);
    let host = put(&mut m, H + 0x100, "example.invalid");
    let connect = api(&ctx, &mut m, "InternetConnectW", &[session, host, 80, 0, 0, 3, 0, 0]);
    assert!(session != 0 && connect != 0);
    let last_error = |ctx: &ApiContext| ctx.shared.borrow().last_error;
    let (value, length) = (H + 0x200, H + 0x208);
    for handle in [session, connect, 0] {
        let alias = (1 << 32) | handle;
        m.write_u32_at(length, 8).unwrap();
        assert_eq!(api(&ctx, &mut m, "InternetQueryOptionW", &[alias, u64::from(OPTION_CALLBACK), value, length]), 0);
        assert_eq!(last_error(&ctx), 6, "InternetQueryOptionW");
        m.write_u32_at(value, 5000).unwrap();
        assert_eq!(api(&ctx, &mut m, "InternetSetOptionW", &[alias, 2, value, 4]), 0);
        assert_eq!(last_error(&ctx), 6, "InternetSetOptionW");
        assert_eq!(api(&ctx, &mut m, "InternetCloseHandle", &[alias]), 0);
        assert_eq!(last_error(&ctx), 6, "InternetCloseHandle");
    }
    // Still open: the connection is closed with its session.
    assert_eq!(api(&ctx, &mut m, "InternetCloseHandle", &[connect]), 1);
    assert_eq!(api(&ctx, &mut m, "InternetCloseHandle", &[session]), 1);
    low_half_untouched(&m);
}
