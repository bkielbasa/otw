//! A socket bound before it connects connects from the port it was bound
//! to (#1548), as on Windows (`bind1246.c ex1531`, `connect-names`: the
//! port bind gave is getsockname's before and after the connection, and
//! the one the peer sees). Sockets never bound get a port the system
//! picks, as before.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use std::net::{TcpListener, UdpSocket};

use super::tests::{invoke, last_error, outbound_sockets_permitted, put_sockaddr, started, TestMemory};
use super::*;

const TO: u32 = 0x2000;
const NAME: u32 = 0x5100;
const LEN: u32 = 0x5110;

/// getsockname's port.
fn name(ctx: &ApiContext, memory: &mut TestMemory, s: u32) -> u16 {
    memory.write_u32(LEN, 16);
    assert_eq!(invoke(ctx, memory, "getsockname", &[s, NAME, LEN]).value, 0);
    let b = memory.read_bytes(NAME + 2, 2).unwrap();
    u16::from_be_bytes([b[0], b[1]])
}

/// A port of loopback no one listens on (for a connect to be refused).
fn unused_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// A port of loopback for a guest socket to bind, and the host socket
/// holding it meanwhile (SO_REUSEADDR and SO_REUSEPORT, as OTW's binds of
/// a chosen port: the guest's shares it, and no other socket of the host
/// gets it before or after). It is free in Windows' table of the sockets
/// too, where a socket of a test running beside this one may hold
/// 0.0.0.0 and the port while the host gives it out for 127.0.0.1 (#1734):
/// one whose connect from its bound port failed keeps the port there with
/// no host socket (as on Windows, its name kept: `ex`'s
/// `connect-refused`), and macOS lets a socket with SO_REUSEADDR (std's
/// listeners, this holder) have 127.0.0.1 and a port another socket has
/// bound to 0.0.0.0.
fn free_port() -> (u16, TcpListener) {
    free_port_from(|| std::shared_port::tcp_listener("127.0.0.1:0".parse().unwrap(), true).unwrap())
}

/// `free_port` of the host sockets `pick` gives.
fn free_port_from(mut pick: impl FnMut() -> TcpListener) -> (u16, TcpListener) {
    loop {
        let holder = pick();
        let port = holder.local_addr().unwrap().port();
        if binds::check(false, SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port), binds::Reuse::Default).is_ok() {
            return (port, holder);
        }
    }
}

/// The cause of #1734: a socket bound to 0.0.0.0 whose connect from its
/// port was refused keeps the port in Windows' table, its host socket
/// gone; the host has it free, another socket's bind of 0.0.0.0 and it is
/// WSAEADDRINUSE. `free_port` passes over such a port.
#[test]
fn free_port_passes_over_a_port_a_socket_keeps_after_its_connect_failed() {
    if !outbound_sockets_permitted() {
        return;
    }
    let (ctx, mut memory) = started();
    let s = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    bind(&ctx, &mut memory, s, "0.0.0.0:0");
    let kept = name(&ctx, &mut memory, s);
    let dead: SocketAddr = format!("127.0.0.1:{}", unused_port()).parse().unwrap();
    assert_eq!(connect(&ctx, &mut memory, s, dead), SOCKET_ERROR);
    // Free on the host, not to another socket of the process.
    let offered = std::shared_port::tcp_listener(format!("127.0.0.1:{kept}").parse().unwrap(), true).unwrap();
    let t = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    put_sockaddr(&mut memory, TO, &format!("0.0.0.0:{kept}"));
    assert_eq!(invoke(&ctx, &mut memory, "bind", &[t, TO, 16]).value, SOCKET_ERROR);
    assert_eq!(last_error(&ctx), WSAEADDRINUSE);
    let mut picks = vec![offered];
    let (port, _holder) = free_port_from(|| picks.pop().unwrap_or_else(|| std::shared_port::tcp_listener("127.0.0.1:0".parse().unwrap(), true).unwrap()));
    assert_ne!(port, kept);
}

fn bind(ctx: &ApiContext, memory: &mut TestMemory, s: u32, address: &str) {
    put_sockaddr(memory, TO, address);
    assert_eq!(invoke(ctx, memory, "bind", &[s, TO, 16]).value, 0, "bind {address}: {}", last_error(ctx));
}

fn connect(ctx: &ApiContext, memory: &mut TestMemory, s: u32, to: SocketAddr) -> u32 {
    put_sockaddr(memory, TO, &to.to_string());
    invoke(ctx, memory, "connect", &[s, TO, 16]).value
}

#[test]
fn a_tcp_socket_bound_to_a_chosen_port_connects_from_it() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (ctx, mut memory) = started();
    let s = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    let (port, _holder) = free_port();
    bind(&ctx, &mut memory, s, &format!("0.0.0.0:{port}"));
    assert_eq!(name(&ctx, &mut memory, s), port);
    assert_eq!(connect(&ctx, &mut memory, s, listener.local_addr().unwrap()), 0);
    let (_peer, from) = listener.accept().unwrap();
    assert_eq!(from.port(), port);
    assert_eq!(name(&ctx, &mut memory, s), port);
}

#[test]
fn port_zero_is_assigned_at_bind_and_the_connection_comes_from_it() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (ctx, mut memory) = started();
    let s = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    bind(&ctx, &mut memory, s, "0.0.0.0:0");
    let port = name(&ctx, &mut memory, s);
    assert_ne!(port, 0);
    assert_eq!(connect(&ctx, &mut memory, s, listener.local_addr().unwrap()), 0);
    assert_eq!(listener.accept().unwrap().1.port(), port);
    assert_eq!(name(&ctx, &mut memory, s), port);
}

#[test]
fn a_socket_never_bound_connects_from_a_port_the_system_picks() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (ctx, mut memory) = started();
    let s = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    assert_eq!(connect(&ctx, &mut memory, s, listener.local_addr().unwrap()), 0);
    let from = listener.accept().unwrap().1.port();
    assert_ne!(from, 0);
    assert_eq!(name(&ctx, &mut memory, s), from);
}

#[test]
fn a_bound_socket_whose_connect_is_refused_keeps_its_port() {
    if !outbound_sockets_permitted() {
        return;
    }
    let (ctx, mut memory) = started();
    let s = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    bind(&ctx, &mut memory, s, "127.0.0.1:0");
    let port = name(&ctx, &mut memory, s);
    let dead: SocketAddr = format!("127.0.0.1:{}", unused_port()).parse().unwrap();
    assert_eq!(connect(&ctx, &mut memory, s, dead), SOCKET_ERROR);
    assert_eq!(last_error(&ctx), WSAECONNREFUSED);
    assert_eq!(name(&ctx, &mut memory, s), port);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    assert_eq!(connect(&ctx, &mut memory, s, listener.local_addr().unwrap()), 0);
    assert_eq!(listener.accept().unwrap().1.port(), port);
}

#[test]
fn a_udp_socket_bound_to_a_port_sends_from_it_once_connected() {
    if !outbound_sockets_permitted() {
        return;
    }
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let (ctx, mut memory) = started();
    let s = invoke(&ctx, &mut memory, "socket", &[2, 2, 0]).value;
    bind(&ctx, &mut memory, s, "127.0.0.1:0");
    let port = name(&ctx, &mut memory, s);
    assert_eq!(connect(&ctx, &mut memory, s, peer.local_addr().unwrap()), 0);
    memory.write_bytes(0x3000, b"u");
    assert_eq!(invoke(&ctx, &mut memory, "send", &[s, 0x3000, 1, 0]).value, 1);
    let mut got = [0; 4];
    assert_eq!(peer.recv_from(&mut got).unwrap().1.port(), port);
    assert_eq!(name(&ctx, &mut memory, s), port);
}
