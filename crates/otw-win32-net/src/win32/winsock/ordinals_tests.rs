//! WS2_32 and WSOCK32 export ordinals (#1967), against the ones every
//! Windows gives the same function (`ord1967.c` on Server 2022 and 2025,
//! 64-bit and 32-bit: testdata/ord1967-windows.txt). libcurl in OBS
//! Studio imports WS2_32 by ordinal; its #10 (ioctlsocket, FIONBIO) ran
//! WSOCK32's #10, inet_addr, and its socket pair never started.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::{last_error, put_sockaddr, started, TestMemory};
use super::*;

const WINDOWS: &str = include_str!("testdata/ord1967-windows.txt");

fn measured() -> Vec<(&'static str, u16, &'static str)> {
    WINDOWS
        .lines()
        .map(|line| {
            let mut parts = line.split(' ');
            let (dll, ordinal, name) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap());
            (dll, ordinal.parse().unwrap(), name)
        })
        .collect()
}

#[test]
fn every_ordinal_names_the_function_windows_has_there() {
    let rows = measured();
    assert_eq!(rows.iter().filter(|r| r.0 == "ws2_32.dll").count(), 49);
    for (dll, ordinal, name) in rows {
        if let Some(ours) = ordinal_name(dll, ordinal) {
            assert_eq!(ours, name, "{dll} #{ordinal}");
        }
        // What OTW has by name it has at Windows' ordinal too.
        if arg_count(name).is_some() {
            assert_eq!(ordinal_name(dll, ordinal), Some(name), "{dll} #{ordinal}");
        }
    }
}

#[test]
fn ws2_32_and_wsock32_differ_at_ten_to_twelve() {
    for (ordinal, ws2, wsock) in [(10, "ioctlsocket", "inet_addr"), (11, "inet_addr", "inet_ntoa"), (12, "inet_ntoa", "ioctlsocket")] {
        assert_eq!(ordinal_name("WS2_32.dll", ordinal), Some(ws2));
        assert_eq!(ordinal_name("WSOCK32.dll", ordinal), Some(wsock));
    }
    // WS2_32's ordinals past the classic ones move between versions.
    assert_eq!(ordinal_name("ws2_32.dll", 1107), None);
    assert_eq!(ordinal_name("wsock32.dll", 1107), Some("WSARecvEx"));
    assert_eq!(ordinal_name("ws2_32.dll", 1141), None);
    assert_eq!(ordinal_name("wsock32.dll", 1141), Some("AcceptEx"));
}

#[test]
fn libcurls_socket_pair_makes_its_listener_non_blocking_through_ws2_32_ten() {
    // curl's Curl_socketpair on Windows: socket, SO_EXCLUSIVEADDRUSE,
    // bind to 127.0.0.1:0, getsockname, listen, a second socket, connect,
    // then curlx_nonblock(listener) = ioctlsocket(FIONBIO, 1) by ordinal.
    let (ctx, mut memory) = started();
    let by_ordinal = |memory: &mut TestMemory, ordinal: u16, args: &[u32]| {
        let name = ordinal_name("WS2_32.dll", ordinal).unwrap();
        assert_eq!(crate::win32::arg_count("WS2_32.dll", &ImportName::Ordinal(ordinal)), arg_count(name), "#{ordinal}");
        dispatch(&ctx, memory, &ImportName::ByName(name.into()), args).unwrap().value
    };
    put_sockaddr(&mut memory, 0x2000, "127.0.0.1:0");
    let listener = by_ordinal(&mut memory, 23, &[2, 1, 6]);
    assert_ne!(listener, SOCKET_ERROR);
    memory.write_bytes(0x2100, &1u32.to_le_bytes());
    assert_eq!(by_ordinal(&mut memory, 10, &[listener, FIONBIO, 0x2100]), 0, "error {}", last_error(&ctx));
    assert!(ctx.shared.borrow().ext.get::<WinSockState>().sockets[&listener].nonblocking);
    // And #11 is inet_addr.
    memory.write_bytes(0x2200, b"127.0.0.1\0");
    assert_eq!(by_ordinal(&mut memory, 11, &[0x2200]), u32::from_le_bytes([127, 0, 0, 1]));
}
