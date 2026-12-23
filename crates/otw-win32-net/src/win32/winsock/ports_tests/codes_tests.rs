//! The WSA error codes WinSock sets, against the numbers Microsoft documents
//! (Windows Sockets Error Codes, Winsock2.h) and the calls that set the
//! connection ones (#1532).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::winsock::tests::{invoke, last_error, outbound_sockets_permitted, put_sockaddr, started};
use crate::win32::winsock::*;
use std::net::TcpListener;

/// Every code the module defines has the documented value. WSAENOTCONN
/// was 10056 (WSAEISCONN's) and WSAESHUTDOWN 10057 (WSAENOTCONN's).
#[test]
fn the_error_codes_have_the_documented_values() {
    let documented: [(u32, u32); 25] = [
        (WSAEINTR, 10004),
        (WSAEACCES, 10013),
        (WSAEFAULT, 10014),
        (WSAEINVAL, 10022),
        (WSAEWOULDBLOCK, 10035),
        (WSAENOTSOCK, 10038),
        (WSAEDESTADDRREQ, 10039),
        (WSAEPROTONOSUPPORT, 10043),
        (WSAEOPNOTSUPP, 10045),
        (WSAEAFNOSUPPORT, 10047),
        (WSAEADDRINUSE, 10048),
        (WSAEADDRNOTAVAIL, 10049),
        (WSAENETDOWN, 10050),
        (WSAECONNABORTED, 10053),
        (WSAECONNRESET, 10054),
        (WSAENOBUFS, 10055),
        (WSAEISCONN, 10056),
        (WSAENOTCONN, 10057),
        (WSAESHUTDOWN, 10058),
        (WSAETIMEDOUT, 10060),
        (WSAECONNREFUSED, 10061),
        (WSAHOST_NOT_FOUND, 11001),
        (WSATRY_AGAIN, 11002),
        (WSAVERNOTSUPPORTED, 10092),
        (WSANOTINITIALISED, 10093),
    ];
    for (ours, documented) in documented {
        assert_eq!(ours, documented);
    }
    assert_eq!(WSATYPE_NOT_FOUND, 10109);
}

/// send, recv, getpeername and shutdown on a socket that is not connected
/// fail with WSAENOTCONN, 10057.
#[test]
fn an_unconnected_socket_fails_with_wsaenotconn() {
    let (ctx, mut memory) = started();
    let s = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    memory.write_bytes(0x3000, b"x");
    for (call, args) in [
        ("send", vec![s, 0x3000, 1, 0]),
        ("recv", vec![s, 0x3000, 1, 0]),
        ("getpeername", vec![s, 0x2000, 0x2100]),
        ("shutdown", vec![s, 1]),
    ] {
        assert_eq!(invoke(&ctx, &mut memory, call, &args).value, u32::MAX, "{call}");
        assert_eq!(last_error(&ctx), 10057, "{call}");
    }
}

/// connect on a connected socket fails with WSAEISCONN, 10056, and send
/// after shutdown(SD_SEND) with WSAESHUTDOWN, 10058.
#[test]
fn a_connected_socket_connects_no_more_and_sends_no_more_after_shutdown() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (ctx, mut memory) = started();
    put_sockaddr(&mut memory, 0x2000, &format!("127.0.0.1:{port}"));
    memory.write_bytes(0x3000, b"x");
    let s = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    assert_eq!(invoke(&ctx, &mut memory, "connect", &[s, 0x2000, 16]).value, 0);
    assert_eq!(invoke(&ctx, &mut memory, "connect", &[s, 0x2000, 16]).value, u32::MAX);
    assert_eq!(last_error(&ctx), 10056);
    assert_eq!(invoke(&ctx, &mut memory, "send", &[s, 0x3000, 1, 0]).value, 1);
    assert_eq!(invoke(&ctx, &mut memory, "shutdown", &[s, 1]).value, 0);
    assert_eq!(invoke(&ctx, &mut memory, "send", &[s, 0x3000, 1, 0]).value, u32::MAX);
    assert_eq!(last_error(&ctx), 10058);
}
