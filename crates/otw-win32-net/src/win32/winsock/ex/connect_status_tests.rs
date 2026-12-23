//! How connect and ConnectEx fail for a connection that times out, whose
//! address is no one's or has no route, and from a port with a
//! connection to the peer already: `bind1246.c ra1575`'s `ra-unreach`
//! and `ra-tw-connectex` lines (`testdata/ra1575-windows.txt`, #1549,
//! #1575). What the runner could not make: a host unreachable (no
//! address gave WSAEHOSTUNREACH).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::winsock::overlapped::wsa_error;
use crate::win32::winsock::tests::{invoke, last_error, put_sockaddr, started};

const WINDOWS: &str = include_str!("../testdata/ra1575-windows.txt");

fn windows(prefix: &str) -> &'static str {
    WINDOWS.lines().find(|line| line.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}"))
}

/// A `key=value` field of a line.
fn field<'a>(line: &'a str, key: &str) -> &'a str {
    line.split_whitespace().find_map(|word| word.strip_prefix(key).and_then(|rest| rest.strip_prefix('='))).unwrap_or_else(|| panic!("{key}: {line}"))
}

/// ConnectEx's status (the OVERLAPPED's Internal) and WSAGetOverlappedResult's
/// error for each WinSock error connect fails with, as Windows ended them.
#[test]
fn connectex_ends_with_windows_statuses_for_each_failure() {
    let cases = [
        ("ra-unreach blackhole-connectex ", WSAETIMEDOUT),
        ("ra-unreach zero-connectex ", WSAEADDRNOTAVAIL),
        ("ra-unreach broadcast-connectex ", WSAEADDRNOTAVAIL),
        ("ra-unreach multicast-connectex ", WSAEADDRNOTAVAIL),
        ("ra-unreach net0-connectex ", WSAENETUNREACH),
        ("ra-unreach classe-connectex ", WSAENETUNREACH),
        ("ra-tw-connectex none none ", WSAEADDRINUSE),
    ];
    for (prefix, error) in cases {
        let line = windows(prefix);
        let status = connect_status(error);
        assert_eq!(format!("0x{status:x}"), field(line, "internal"), "{line}");
        assert_eq!(format!("0/{}", wsa_error(status)), field(line, "result"), "{line}");
    }
    // The connect of each failed with the error ConnectEx's result says.
    for (label, error) in [("blackhole", WSAETIMEDOUT), ("zero", WSAEADDRNOTAVAIL), ("net0", WSAENETUNREACH), ("classe", WSAENETUNREACH)] {
        assert_eq!(field(windows(&format!("ra-unreach {label}-connect ")), "connect"), format!("-1/{error}"));
    }
    // Not measured: the NTSTATUS of a host unreachable, as Microsoft's table has it.
    assert_eq!(wsa_error(connect_status(WSAEHOSTUNREACH)), WSAEHOSTUNREACH);
}

/// The addresses Windows refuses a connection to itself, whatever the
/// network (`ra-unreach`): 0.0.0.0, broadcast and multicast
/// WSAEADDRNOTAVAIL, the rest of 0/8 and 240/4 WSAENETUNREACH, at once.
#[test]
fn a_connect_to_an_address_windows_never_routes_fails_at_once() {
    let (ctx, mut memory) = started();
    for (label, address) in [("zero", "0.0.0.0:80"), ("broadcast", "255.255.255.255:80"), ("multicast", "224.0.0.1:80"), ("net0", "0.1.2.3:80"), ("classe", "240.0.0.1:80")] {
        let line = windows(&format!("ra-unreach {label}-connect "));
        let s = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
        put_sockaddr(&mut memory, 0x2000, address);
        let r = invoke(&ctx, &mut memory, "connect", &[s, 0x2000, 16]).value as i32;
        assert_eq!(format!("{r}/{}", last_error(&ctx)), field(line, "connect"), "{line}");
        assert_eq!(field(line, "t"), "fast");
    }
    assert_eq!(super::super::super::unroutable(std::net::Ipv4Addr::new(192, 0, 2, 1)), None, "a TEST-NET address is tried");
}

/// A connect no answer comes for gives up after 21 seconds, as Windows'
/// did (`blackhole-connect`: WSAETIMEDOUT, `t=slow`; 21.0 s).
#[test]
fn a_connect_with_no_answer_gives_up_after_windows_time() {
    assert_eq!(field(windows("ra-unreach blackhole-connect "), "connect"), "-1/10060");
    assert_eq!(super::super::super::CONNECT_TIMEOUT, Duration::from_secs(21));
}
