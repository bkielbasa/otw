//! Windows' table of binds (#1575): `bind1246.c ra1575`'s `ra-bind`,
//! `ra-child` and `ra-opt` lines (`testdata/ra1575-windows.txt`, Server
//! 2025 and 2022, 32-bit and 64-bit printed the same) replayed against
//! the registry, and the binds and connects of OTW's own sockets.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::{Ipv4Addr, SocketAddrV4, TcpListener};
use std::time::Instant;

use super::*;
use crate::win32::winsock::tests::{invoke, last_error, outbound_sockets_permitted, put_sockaddr, started, TestMemory};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/ra1575-windows.txt");

fn reuse(name: &str) -> Reuse {
    match name {
        "none" => Reuse::Default,
        "reuse" => Reuse::Shared,
        "excl" => Reuse::Exclusive,
        _ => panic!("{name}"),
    }
}

fn ip(name: &str) -> Ipv4Addr {
    match name {
        "any" => Ipv4Addr::UNSPECIFIED,
        "lo" => Ipv4Addr::new(127, 0, 0, 1),
        "lo2" => Ipv4Addr::new(127, 0, 0, 2),
        _ => panic!("{name}"),
    }
}

/// `OPTION/ADDRESS` of a line.
fn socket(field: &str, port: u16) -> (SocketAddrV4, Reuse) {
    let (option, address) = field.split_once('/').unwrap();
    (SocketAddrV4::new(ip(address), port), reuse(option))
}

/// A `key=value` field of a line.
fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.split_whitespace().find_map(|word| word.strip_prefix(key).and_then(|rest| rest.strip_prefix('=')))
}

const PORT: u16 = 5000;
const PEER: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 1), 6000);
const OTHER_PEER: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 1), 6001);

/// What the registry says of a line's second bind and connects, as the
/// probe prints it (`ret=R` and, after a bind let through, `same=` and
/// `other=`).
fn ours(state: &str, first: &str, second: &str) -> String {
    let mut registry = Registry::new();
    let now = Instant::now();
    let udp = state == "udp";
    let (held, held_reuse) = socket(first, PORT);
    match state {
        "tcp-bound" | "tcp-listen" | "udp" => {
            registry.hold(udp, held, held_reuse);
        }
        // Bound to any address and port 0, then connected.
        "tcp-conn" => {
            let id = registry.hold(false, held, held_reuse);
            registry.connected(id, Some(PEER));
        }
        // This side closed first: in TIME_WAIT, holding the port for no bind.
        "tcp-timewait" => registry.closed_first(SocketAddrV4::new(Ipv4Addr::LOCALHOST, PORT), PEER, now),
        // An accepted socket (its listener closed), or its connection in
        // TIME_WAIT: no bind is refused for it.
        "tcp-accepted" | "tcp-timewait-accepted" => {}
        _ => panic!("{state}"),
    }
    let (new, new_reuse) = socket(second, PORT);
    let code = |refused: bool| if refused { WSAEADDRINUSE } else { 0 };
    match registry.check(udp, new, new_reuse) {
        Err(code) => format!("ret={code}"),
        Ok(()) if matches!(state, "tcp-conn" | "tcp-timewait") => {
            format!("ret=0 same={} other={}", code(registry.pair_in_use(new, PEER, now)), code(registry.pair_in_use(new, OTHER_PEER, now)))
        }
        Ok(()) if state.starts_with("tcp-") && state.contains("accepted") => format!("ret=0 other={}", code(registry.pair_in_use(new, OTHER_PEER, now))),
        Ok(()) => "ret=0".into(),
    }
}

#[test]
fn binds_of_a_port_in_use_are_let_through_and_refused_as_on_windows() {
    let mut replayed = 0;
    for line in WINDOWS.lines().filter(|line| line.starts_with("ra-bind ") || line.starts_with("ra-child ")) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let (state, first, second) = (words[1], words[2], words[3]);
        let mut windows = words[4].to_string();
        for key in ["same", "other"] {
            if let Some(value) = field(line, key) {
                windows.push_str(&format!(" {key}={value}"));
            }
        }
        assert_eq!(ours(state, first, second), windows, "{line}");
        replayed += 1;
    }
    assert_eq!(replayed, 162 + 72 + 108, "every line replayed");
}

#[test]
fn a_connection_in_time_wait_holds_its_pair_for_two_minutes() {
    let mut registry = Registry::new();
    let now = Instant::now();
    let local = SocketAddrV4::new(Ipv4Addr::LOCALHOST, PORT);
    registry.closed_first(local, PEER, now);
    assert!(registry.pair_in_use(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, PORT), PEER, now + Duration::from_secs(119)));
    assert!(!registry.pair_in_use(local, PEER, now + Duration::from_secs(120)));
    assert!(!registry.pair_in_use(SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 2), PORT), PEER, now));
}

#[test]
fn a_released_hold_refuses_nothing() {
    let mut registry = Registry::new();
    let held = SocketAddrV4::new(Ipv4Addr::LOCALHOST, PORT);
    let id = registry.hold(false, held, Reuse::Exclusive);
    assert_eq!(registry.check(false, held, Reuse::Default), Err(WSAEADDRINUSE));
    assert_eq!(registry.check(true, held, Reuse::Default), Ok(()), "UDP and TCP ports are apart");
    assert_eq!(registry.check(false, SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0), Reuse::Default), Ok(()), "port 0 is any free one");
    registry.release(id);
    assert_eq!(registry.check(false, held, Reuse::Default), Ok(()));
}

/// `ra-opt`'s setsockopt sequences: each call's result and what
/// getsockopt reads after.
#[test]
fn so_reuseaddr_and_so_exclusiveaddruse_are_set_as_on_windows() {
    let cases: [(&str, &[(u32, bool)]); 6] = [
        ("fresh", &[]),
        ("reuse-then-excl", &[(SO_REUSEADDR, true), (SO_EXCLUSIVEADDRUSE, true)]),
        ("excl-then-reuse", &[(SO_EXCLUSIVEADDRUSE, true), (SO_REUSEADDR, true)]),
        ("reuse-off-then-excl", &[(SO_REUSEADDR, true), (SO_REUSEADDR, false), (SO_EXCLUSIVEADDRUSE, true)]),
        ("excl-off-then-reuse", &[(SO_EXCLUSIVEADDRUSE, true), (SO_EXCLUSIVEADDRUSE, false), (SO_REUSEADDR, true)]),
        ("after-bind", &[(SO_REUSEADDR, true), (SO_EXCLUSIVEADDRUSE, true)]),
    ];
    for kind in ["tcp", "udp"] {
        for (label, calls) in cases {
            let line = WINDOWS.lines().find(|line| line.starts_with(&format!("ra-opt {kind} {label} "))).unwrap();
            let mut state = Reuse::Default;
            let mut results = Vec::new();
            for &(option, on) in calls {
                match set_option(state, option, on) {
                    Ok(now) => {
                        state = now;
                        results.push(0);
                    }
                    Err(code) => results.push(code),
                }
            }
            let windows: Vec<u32> = if label == "after-bind" {
                vec![field(line, "reuse").unwrap().parse().unwrap(), field(line, "excl").unwrap().parse().unwrap()]
            } else {
                (1..=calls.len()).map(|n| field(line, &format!("set{n}")).unwrap().parse().unwrap()).collect()
            };
            assert_eq!(results, windows, "{line}");
            let got = format!("get-reuse=0/0/0x{:x}/4 get-excl=0/0/0x{:x}/4", get_option(state, SO_REUSEADDR), get_option(state, SO_EXCLUSIVEADDRUSE));
            assert!(line.contains(&got), "{line}: {got}");
        }
    }
}

const TO: u32 = 0x2000;
const VALUE: u32 = 0x2100;
const LEN: u32 = 0x2110;
const NAME: u32 = 0x2200;

fn tcp(ctx: &ApiContext, memory: &mut TestMemory) -> u32 {
    invoke(ctx, memory, "socket", &[2, 1, 0]).value
}

fn set(ctx: &ApiContext, memory: &mut TestMemory, s: u32, option: u32, value: u32) -> u32 {
    memory.write_u32(VALUE, value);
    let r = invoke(ctx, memory, "setsockopt", &[s, 0xFFFF, option, VALUE, 4]).value;
    if r == 0 { 0 } else { last_error(ctx) }
}

fn bind_to(ctx: &ApiContext, memory: &mut TestMemory, s: u32, address: SocketAddrV4) -> u32 {
    put_sockaddr(memory, TO, &address.to_string());
    let r = invoke(ctx, memory, "bind", &[s, TO, 16]).value;
    if r == 0 { 0 } else { last_error(ctx) }
}

fn connect_to(ctx: &ApiContext, memory: &mut TestMemory, s: u32, address: SocketAddrV4) -> u32 {
    put_sockaddr(memory, TO, &address.to_string());
    let r = invoke(ctx, memory, "connect", &[s, TO, 16]).value;
    if r == 0 { 0 } else { last_error(ctx) }
}

fn port_of(ctx: &ApiContext, memory: &mut TestMemory, s: u32) -> u16 {
    memory.write_u32(LEN, 16);
    assert_eq!(invoke(ctx, memory, "getsockname", &[s, NAME, LEN]).value, 0);
    let b = memory.read_bytes(NAME + 2, 2).unwrap();
    u16::from_be_bytes([b[0], b[1]])
}

fn host_listener() -> (TcpListener, SocketAddrV4) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = super::super::ipv4(listener.local_addr().unwrap()).unwrap();
    (listener, address)
}

/// Sockets of the program share a port as Windows' table says: two with
/// SO_REUSEADDR on one address, the wildcard beside a specific one; the
/// others refused with its errors (`ra-bind tcp-listen reuse/lo ...`).
#[test]
fn the_programs_sockets_share_a_port_as_windows_lets_them() {
    if !outbound_sockets_permitted() {
        return;
    }
    let (ctx, mut memory) = started();
    let lo = |port| SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    let first = tcp(&ctx, &mut memory);
    assert_eq!(set(&ctx, &mut memory, first, SO_REUSEADDR, 1), 0);
    assert_eq!(bind_to(&ctx, &mut memory, first, lo(0)), 0);
    assert_eq!(invoke(&ctx, &mut memory, "listen", &[first, 5]).value, 0);
    let port = port_of(&ctx, &mut memory, first);
    let second = tcp(&ctx, &mut memory);
    assert_eq!(set(&ctx, &mut memory, second, SO_REUSEADDR, 1), 0);
    assert_eq!(bind_to(&ctx, &mut memory, second, lo(port)), 0, "both with SO_REUSEADDR");
    assert_eq!(port_of(&ctx, &mut memory, second), port);
    let plain = tcp(&ctx, &mut memory);
    assert_eq!(bind_to(&ctx, &mut memory, plain, lo(port)), WSAEADDRINUSE);
    let exclusive = tcp(&ctx, &mut memory);
    assert_eq!(set(&ctx, &mut memory, exclusive, SO_EXCLUSIVEADDRUSE, 1), 0);
    assert_eq!(bind_to(&ctx, &mut memory, exclusive, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)), WSAEADDRINUSE);
    let wildcard = tcp(&ctx, &mut memory);
    assert_eq!(bind_to(&ctx, &mut memory, wildcard, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)), 0, "the wildcard beside 127.0.0.1");
    // Closed, the sockets let the port go.
    for s in [first, second, wildcard] {
        assert_eq!(invoke(&ctx, &mut memory, "closesocket", &[s]).value, 0);
    }
    assert_eq!(bind_to(&ctx, &mut memory, plain, lo(port)), 0, "{}", last_error(&ctx));
}

/// A listener and a socket that connects out from its port, both with
/// SO_REUSEADDR (hole punching): the peer sees the port.
#[test]
fn a_socket_with_so_reuseaddr_connects_from_a_listeners_port() {
    if !outbound_sockets_permitted() {
        return;
    }
    let (peer, peer_address) = host_listener();
    let (ctx, mut memory) = started();
    let listener = tcp(&ctx, &mut memory);
    assert_eq!(set(&ctx, &mut memory, listener, SO_REUSEADDR, 1), 0);
    assert_eq!(bind_to(&ctx, &mut memory, listener, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)), 0);
    assert_eq!(invoke(&ctx, &mut memory, "listen", &[listener, 5]).value, 0);
    let port = port_of(&ctx, &mut memory, listener);
    let out = tcp(&ctx, &mut memory);
    assert_eq!(set(&ctx, &mut memory, out, SO_REUSEADDR, 1), 0);
    assert_eq!(bind_to(&ctx, &mut memory, out, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)), 0);
    assert_eq!(connect_to(&ctx, &mut memory, out, peer_address), 0);
    let (_stream, from) = peer.accept().unwrap();
    assert_eq!(from.port(), port);
}

/// A connection this side closed first is in TIME_WAIT: a socket bound to
/// its port connects to another peer, to the same one it fails with
/// WSAEADDRINUSE (`ra-bind tcp-timewait ...`: same=10048 other=0), after a
/// closesocket and after a shutdown alike.
#[test]
fn a_bound_connect_to_the_peer_of_a_connection_in_time_wait_is_refused_as_on_windows() {
    if !outbound_sockets_permitted() {
        return;
    }
    for shut_first in [false, true] {
        let (peer, peer_address) = host_listener();
        let (_other, other_address) = host_listener();
        let (ctx, mut memory) = started();
        let any = |port| SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port);
        let first = tcp(&ctx, &mut memory);
        assert_eq!(bind_to(&ctx, &mut memory, first, any(0)), 0);
        let port = port_of(&ctx, &mut memory, first);
        assert_eq!(connect_to(&ctx, &mut memory, first, peer_address), 0);
        let (accepted, _) = peer.accept().unwrap();
        if shut_first {
            assert_eq!(invoke(&ctx, &mut memory, "shutdown", &[first, 1]).value, 0);
        }
        assert_eq!(invoke(&ctx, &mut memory, "closesocket", &[first]).value, 0);
        drop(accepted);
        let second = tcp(&ctx, &mut memory);
        assert_eq!(bind_to(&ctx, &mut memory, second, any(port)), 0, "TIME_WAIT holds the port for no bind");
        assert_eq!(connect_to(&ctx, &mut memory, second, peer_address), WSAEADDRINUSE, "shutdown first: {shut_first}");
        assert_eq!(port_of(&ctx, &mut memory, second), port, "the name stays");
        assert_eq!(connect_to(&ctx, &mut memory, second, other_address), 0, "{}", last_error(&ctx));
    }
}

/// A port the host picked (bind to port 0) has its pairs checked by the
/// host alone: OTW's record of a TIME_WAIT (one a reset may have ended)
/// refuses none of its connections.
#[test]
fn a_port_the_host_picked_is_not_refused_by_a_recorded_time_wait() {
    if !outbound_sockets_permitted() {
        return;
    }
    let (peer, peer_address) = host_listener();
    let (ctx, mut memory) = started();
    let s = tcp(&ctx, &mut memory);
    assert_eq!(bind_to(&ctx, &mut memory, s, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)), 0);
    let port = port_of(&ctx, &mut memory, s);
    super::closed_first(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port), peer_address);
    assert_eq!(connect_to(&ctx, &mut memory, s, peer_address), 0, "{}", last_error(&ctx));
    drop(peer);
}

/// setsockopt and getsockopt of SO_REUSEADDR with short buffers (`ra-opt
/// tcp lengths`: one=0 zero=0 null=10014, get-one=0/0/0x1/1).
#[test]
fn so_reuseaddr_takes_a_byte_and_reads_into_one() {
    let line = WINDOWS.lines().find(|line| line.starts_with("ra-opt tcp lengths ")).unwrap();
    let (ctx, mut memory) = started();
    let s = tcp(&ctx, &mut memory);
    memory.write_bytes(VALUE, &[1]);
    let one = invoke(&ctx, &mut memory, "setsockopt", &[s, 0xFFFF, SO_REUSEADDR, VALUE, 1]).value;
    let zero = invoke(&ctx, &mut memory, "setsockopt", &[s, 0xFFFF, SO_REUSEADDR, VALUE, 0]).value;
    let null = invoke(&ctx, &mut memory, "setsockopt", &[s, 0xFFFF, SO_REUSEADDR, 0, 4]).value;
    let null_error = last_error(&ctx);
    let ours = format!("one={} zero={} null={}", one, zero, if null == 0 { 0 } else { null_error });
    assert!(line.contains(&ours), "{line}: {ours}");
    memory.write_bytes(VALUE, &[0x55, 0x55, 0x55, 0x55]);
    memory.write_u32(LEN, 1);
    assert_eq!(invoke(&ctx, &mut memory, "getsockopt", &[s, 0xFFFF, SO_REUSEADDR, VALUE, LEN]).value, 0);
    let got = format!("get-one=0/0/0x{:x}/{}", memory.read_bytes(VALUE, 1).unwrap()[0], memory.read_u32(LEN).unwrap());
    assert!(line.contains(&got), "{line}: {got}");
    assert_eq!(memory.read_bytes(VALUE + 1, 1).unwrap()[0], 0x55, "one byte written");
}
