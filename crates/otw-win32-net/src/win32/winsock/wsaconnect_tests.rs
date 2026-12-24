//! WSAConnect (#1884): connect, with the connect data and QoS left aside,
//! as `api1884.c` round `wsac-*` printed (Server 2025 and 2022, x64 and
//! x86 alike): 0 with caller data, callee data (its length set to 0), a
//! QoS or a group QoS; WSAEISCONN once connected, WSAECONNREFUSED where
//! no one listens, WSAEFAULT for a name shorter than an IPv4 address's or
//! none, WSAENOTSOCK for no socket.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use std::net::TcpListener;

use super::tests::{invoke, last_error, outbound_sockets_permitted, put_sockaddr, started, TestMemory};
use super::*;

const TO: u32 = 0x2000;
const CALLER: u32 = 0x2100;
const CALLEE: u32 = 0x2200;
const QOS: u32 = 0x2300;

fn wsa_connect(ctx: &ApiContext, memory: &mut TestMemory, s: u32, name: u32, len: u32, data: [u32; 4]) -> (i32, u32) {
    let r = invoke(ctx, memory, "WSAConnect", &[s, name, len, data[0], data[1], data[2], data[3]]);
    assert_eq!(r.arg_count, 7);
    (r.value as i32, if r.value == 0 { 0 } else { last_error(ctx) })
}

fn socket(ctx: &ApiContext, memory: &mut TestMemory) -> u32 {
    let s = invoke(ctx, memory, "socket", &[2, 1, 6]).value;
    assert_ne!(s, u32::MAX);
    s
}

#[test]
fn wsa_connect_connects_with_its_data_and_qos_left_aside() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (ctx, mut memory) = started();
    put_sockaddr(&mut memory, TO, &format!("127.0.0.1:{port}"));
    // A WSABUF of callee data: 16 bytes asked for.
    memory.write_u32(CALLEE, 16);
    memory.write_u32(CALLEE + 4, 0x2400);
    for (label, data) in [("plain", [0; 4]), ("callerdata", [CALLER, 0, 0, 0]), ("calleedata", [0, CALLEE, 0, 0]), ("qos", [0, 0, QOS, 0]), ("gqos", [0, 0, 0, QOS])] {
        let s = socket(&ctx, &mut memory);
        assert_eq!(wsa_connect(&ctx, &mut memory, s, TO, 16, data), (0, 0), "{label}");
        if label == "plain" {
            assert_eq!(wsa_connect(&ctx, &mut memory, s, TO, 16, data), (-1, 10056), "again: WSAEISCONN");
        }
        let _ = listener.accept().unwrap();
        invoke(&ctx, &mut memory, "closesocket", &[s]);
    }
    assert_eq!(memory.read_u32(CALLEE).unwrap(), 0, "no callee data on TCP");
}

#[test]
fn wsa_connect_fails_as_connect_does() {
    if !outbound_sockets_permitted() {
        return;
    }
    let (ctx, mut memory) = started();
    let s = socket(&ctx, &mut memory);
    put_sockaddr(&mut memory, TO, "127.0.0.1:9");
    assert_eq!(wsa_connect(&ctx, &mut memory, s, TO, 8, [0; 4]), (-1, 10014), "short: WSAEFAULT");
    assert_eq!(wsa_connect(&ctx, &mut memory, s, 0, 16, [0; 4]), (-1, 10014), "no name: WSAEFAULT");
    assert_eq!(wsa_connect(&ctx, &mut memory, 0x7777, TO, 16, [0; 4]), (-1, 10038), "WSAENOTSOCK");
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    put_sockaddr(&mut memory, TO, &format!("127.0.0.1:{port}"));
    assert_eq!(wsa_connect(&ctx, &mut memory, s, TO, 16, [0; 4]), (-1, 10061), "WSAECONNREFUSED");
}
