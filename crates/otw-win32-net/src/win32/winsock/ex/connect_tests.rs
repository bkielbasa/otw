//! ConnectEx and DisconnectEx (#1531): `bind1246.c ex1531`'s connect
//! cases replayed in a 32-bit and a 64-bit process, the listener a host
//! socket on loopback.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::Read;
use std::net::{SocketAddrV4, TcpListener, TcpStream};
use std::time::Duration;

use super::tests::{host_listener, outbound_sockets_permitted, P, ADDRESS, DEAD, FLAGS, N, TEXT, VALUE};
use crate::win32::GuestMemory;

const ANY: SocketAddrV4 = SocketAddrV4::new(std::net::Ipv4Addr::UNSPECIFIED, 0);

/// ConnectEx(s, to, 16, data, &n, ov).
fn connect_ex(p: &mut P, s: u32, to: SocketAddrV4, data: &[u8], ov: u32) {
    p.put_address(ADDRESS, to);
    p.m.write_bytes(TEXT, data).unwrap();
    p.m.write_u32(N, DEAD).unwrap();
    let ret = p.ms("ConnectEx", &[u64::from(s), u64::from(ADDRESS), 16, u64::from(TEXT), data.len() as u64, u64::from(N), u64::from(ov)]);
    p.x_bool(ret);
}

fn disconnect_ex(p: &mut P, s: u32, flags: u64, ov: u32) {
    let ret = p.ms("DisconnectEx", &[u64::from(s), u64::from(ov), flags, 0]);
    p.x_bool(ret);
}

/// The host side of the connection the guest made, within `limit`.
fn accepted_within(l: &TcpListener, limit: Duration) -> Option<TcpStream> {
    let started = std::time::Instant::now();
    l.set_nonblocking(true).unwrap();
    let stream = loop {
        match l.accept() {
            Ok((c, _)) => break Some(c),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if started.elapsed() >= limit {
                    break None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("accept: {error}"),
        }
    };
    l.set_nonblocking(false).unwrap();
    if let Some(c) = &stream {
        c.set_nonblocking(false).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    }
    stream
}

/// The host side of the connection the guest made.
fn accepted(l: &TcpListener) -> TcpStream {
    accepted_within(l, Duration::from_secs(5)).expect("timed out waiting for guest connection")
}

fn peer_read(c: &mut TcpStream) -> i32 {
    std::thread::sleep(Duration::from_millis(50));
    let mut buffer = [0; 64];
    c.read(&mut buffer).map_or(-2, |n| n as i32)
}

/// A port on loopback no one listens on, and no one can take while the
/// connection returned with it lives: its own end's port (a connect to it
/// is refused). A listener's port let go was free for the next bind of
/// port 0 (#1647): a test's listener, or the guest socket itself, bound
/// to it and connected to itself, and the connect meant to be refused (or
/// cancelled) succeeded.
fn closed_port() -> (SocketAddrV4, (TcpListener, TcpStream, TcpStream)) {
    let (l, address) = host_listener();
    let near = TcpStream::connect(address).unwrap();
    let far = l.accept().unwrap().0;
    let std::net::SocketAddr::V4(port) = near.local_addr().unwrap() else { unreachable!() };
    (port, (l, near, far))
}

fn close(p: &mut P, s: u32) {
    p.ws2("closesocket", &[u64::from(s)]);
}

fn connects(x64: bool) {
    let mut p = P::new(x64);
    let (l, lsa) = host_listener();
    let s = p.socket(1, 0x53);
    let ov = p.fresh(0);
    connect_ex(&mut p, s, lsa, b"", ov);
    p.x_line("connect-unbound", ov);
    p.check("connect-unbound");
    p.bind(s, ANY);
    // The port bind gave (the probe's cport): the connection comes from it
    // (#1548).
    let own = p.name(s, false).unwrap().port();
    assert_ne!(own, 0);
    let ov = p.fresh(0);
    connect_ex(&mut p, s, lsa, b"", ov);
    p.x_line("connect", ov);
    p.pkt(ov, 1000, true);
    p.check("connect");
    let mut c = accepted(&l);
    assert_eq!(c.peer_addr().unwrap().port(), own);
    p.names("ex-connect-names before", s, lsa.port(), own);
    p.connect_time("time", s);
    let r = p.ws2("setsockopt", &[u64::from(s), 0xFFFF, 0x7010, 0, 0]);
    p.say(&format!("update={}/0 ", r as i32));
    p.names("after", s, lsa.port(), own);
    p.m.write_bytes(VALUE, b"y").unwrap();
    assert_eq!(p.ws2("send", &[u64::from(s), u64::from(VALUE), 1, 0]), 1);
    let r = peer_read(&mut c);
    p.say(&format!("peer={r}"));
    p.check("connect-names");
    let ov = p.fresh(0);
    connect_ex(&mut p, s, lsa, b"", ov);
    p.x_line("connect-connected", ov);
    p.check("connect-connected");

    // DisconnectEx of it, then of one not connected.
    let ov = p.fresh(0);
    disconnect_ex(&mut p, s, 0, ov);
    p.x_line("disconnect", ov);
    p.pkt(ov, 1000, true);
    p.check("disconnect");
    let r = peer_read(&mut c);
    p.line = format!("ex-disconnect-after peer={r} ");
    p.m.write_bytes(VALUE, b"w").unwrap();
    let r = p.ws2("send", &[u64::from(s), u64::from(VALUE), 1, 0]) as i32;
    let error = if r < 0 { p.ws2("WSAGetLastError", &[]) } else { 0 };
    p.say(&format!("send={r}/{error} "));
    let ov = p.fresh(0);
    disconnect_ex(&mut p, s, 0, ov);
    let (ret, gle) = (p.ret, p.gle);
    p.say(&format!("again={ret}/{gle} "));
    p.pkt(ov, 1000, true);
    p.check("disconnect-after");
    close(&mut p, s);
    drop(c);
    let s = p.socket(1, 0x53);
    p.bind(s, ANY);
    let own = p.name(s, false).unwrap().port();
    let ov = p.fresh(0);
    disconnect_ex(&mut p, s, 0, ov);
    p.x_line("disconnect-not-connected", ov);
    p.check("disconnect-not-connected");

    // With first data.
    let ov = p.fresh(0);
    connect_ex(&mut p, s, lsa, b"hi", ov);
    p.x_line("connect-data", ov);
    p.pkt(ov, 1000, true);
    p.check("connect-data");
    let mut c = accepted(&l);
    assert_eq!(c.peer_addr().unwrap().port(), own);
    let mut got = [0; 64];
    let n = c.read(&mut got).unwrap();
    p.line = format!("ex-connect-data-peer got={}", String::from_utf8_lossy(&got[..n]));
    p.check("connect-data-peer");

    // DisconnectEx with TF_REUSE_SOCKET (the peer closed first), then
    // ConnectEx again, bound no more.
    drop(c);
    std::thread::sleep(Duration::from_millis(100));
    let ov = p.fresh(0);
    disconnect_ex(&mut p, s, 0x123, ov);
    p.x_line("disconnect-bad-flags", ov);
    p.check("disconnect-bad-flags");
    let ov = p.fresh(0);
    p.m.write_u32(N, DEAD).unwrap();
    disconnect_ex(&mut p, s, 2, ov);
    p.x_line("disconnect-reuse", ov);
    p.pkt(ov, 3000, false);
    p.check("disconnect-reuse");
    p.names("ex-reuse-names", s, 0, 0);
    p.check("reuse-names-peer");
    let ov = p.fresh(0);
    connect_ex(&mut p, s, lsa, b"", ov);
    p.x_line("connect-reused", ov);
    p.pkt(ov, 3000, false);
    p.check("connect-reused");
    // Still bound to its port: the connection comes from it again.
    assert_eq!(p.name(s, false).unwrap().port(), own);
    assert_eq!(accepted(&l).peer_addr().unwrap().port(), own);
    close(&mut p, s);

    // No one listens.
    let (dead, _held) = closed_port();
    let s = p.socket(1, 0x53);
    p.bind(s, ANY);
    let ov = p.fresh(0);
    connect_ex(&mut p, s, dead, b"", ov);
    p.x_line("connect-refused", ov);
    p.pkt(ov, 5000, false);
    p.check("connect-refused");
    p.m.write_u32(N, DEAD).unwrap();
    let ret = p.ws2("WSAGetOverlappedResult", &[u64::from(s), u64::from(ov), u64::from(N), 0, u64::from(FLAGS)]);
    let error = if ret != 0 { 0 } else { p.ws2("WSAGetLastError", &[]) };
    let n = p.m.read_u32(N).unwrap();
    p.line = format!("ex-connect-refused-result ret={ret} gle={error} n={n} ");
    p.names("names", s, 0, 0);
    p.connect_time("time", s);
    let ov = p.fresh(0);
    connect_ex(&mut p, s, lsa, b"", ov);
    let (ret, gle) = (p.ret, p.gle);
    p.say(&format!("again={ret}/{gle} "));
    p.pkt(ov, 3000, false);
    p.check("connect-refused-result");
    drop(accepted(&l));
    close(&mut p, s);

    // Cancelled, and the socket closed under it.
    let s = p.socket(1, 0x53);
    p.bind(s, ANY);
    let ov = p.fresh(0);
    connect_ex(&mut p, s, dead, b"", ov);
    p.x_line("connect-cancel", ov);
    let cancel = p.k32("CancelIoEx", &[u64::from(s), u64::from(ov)]);
    p.say(&format!("cancel={cancel} "));
    p.pkt(ov, 3000, false);
    p.check("connect-cancel");
    close(&mut p, s);
    let s = p.socket(1, 0x53);
    p.bind(s, ANY);
    let ov = p.fresh(0);
    connect_ex(&mut p, s, dead, b"", ov);
    p.x_line("connect-close", ov);
    close(&mut p, s);
    p.pkt(ov, 3000, false);
    p.check("connect-close");
    let u = p.socket(2, 0);
    p.bind(u, SocketAddrV4::new([127, 0, 0, 1].into(), 0));
    let ov = p.fresh(0);
    connect_ex(&mut p, u, lsa, b"", ov);
    p.x_line("connect-udp", ov);
    p.check("connect-udp");
    close(&mut p, u);
}

/// A socket shut for sending and receiving, then used again
/// (DisconnectEx with TF_REUSE_SOCKET), sends and receives on its next
/// connection: that end was the old one's (#2639).
#[test]
fn a_reused_socket_sends_and_receives_though_it_was_shut_before() {
    if !outbound_sockets_permitted() {
        return;
    }
    for x64 in [false, true] {
        let mut p = P::new(x64);
        let (l, lsa) = host_listener();
        let (l2, lsa2) = host_listener();
        let s = p.socket(1, 0x53);
        p.bind(s, ANY);
        let own = p.name(s, false).unwrap().port();
        let ov = p.fresh(0);
        connect_ex(&mut p, s, lsa, b"", ov);
        p.line.clear();
        p.pkt(ov, 1000, false);
        assert!(p.line.starts_with("pkt ok=1 "), "{}", p.line);
        drop(accepted(&l));
        assert_eq!(p.ws2("recv", &[u64::from(s), u64::from(VALUE), 1, 0]), 0, "the peer's end");
        assert_eq!(p.ws2("shutdown", &[u64::from(s), 2]), 0);
        let ov = p.fresh(0);
        disconnect_ex(&mut p, s, 2, ov);
        p.line.clear();
        p.pkt(ov, 3000, false);
        assert!(p.line.starts_with("pkt ok=1 "), "{}", p.line);
        // Connect the reused socket to a second listener so the new
        // connection uses a fresh 4-tuple on macOS while keeping `own`.
        let ov = p.fresh(0);
        connect_ex(&mut p, s, lsa2, b"", ov);
        p.line.clear();
        p.pkt(ov, 3000, false);
        assert!(p.line.starts_with("pkt ok=1 "), "{}", p.line);
        assert_eq!(p.name(s, false).unwrap().port(), own);
        let mut c = accepted(&l2);
        assert_eq!(c.peer_addr().unwrap().port(), own);
        p.m.write_bytes(VALUE, b"y").unwrap();
        assert_eq!(p.ws2("send", &[u64::from(s), u64::from(VALUE), 1, 0]), 1, "64-bit {x64}");
        let mut got = [0; 1];
        c.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"y");
        std::io::Write::write_all(&mut c, b"z").unwrap();
        assert_eq!(p.ws2("recv", &[u64::from(s), u64::from(VALUE), 1, 0]), 1);
        assert_eq!(p.m.read_bytes(VALUE, 1).unwrap(), b"z");
        close(&mut p, s);
    }
}

/// A reused socket's connect the host found in use is tried again for a
/// while (its old connection to the same peer still closing, #1677); any
/// other failure, or a socket not reused, ends the ConnectEx at once.
#[test]
fn a_reused_sockets_connect_is_tried_again_while_its_old_connection_closes() {
    use super::connect::{again, REUSED_WAIT};
    const WSAEADDRINUSE: u32 = 10048;
    const WSAECONNREFUSED: u32 = 10061;
    assert!(again(true, Some(WSAEADDRINUSE), Duration::ZERO));
    assert!(again(true, Some(WSAEADDRINUSE), REUSED_WAIT - Duration::from_millis(1)));
    assert!(!again(true, Some(WSAEADDRINUSE), REUSED_WAIT));
    assert!(!again(false, Some(WSAEADDRINUSE), Duration::ZERO));
    assert!(!again(true, Some(WSAECONNREFUSED), Duration::ZERO));
    assert!(!again(true, None, Duration::ZERO));
}

/// A ConnectEx of socket `s` (bound to loopback) to a peer its port has a
/// connection with in TIME_WAIT (Windows' WSAEADDRINUSE, `binds`), on the
/// test's clock (a tenth of a second a pause): the pauses made, each
/// without the process's lock, and how the OVERLAPPED ended.
fn connect_in_use(p: &mut P, s: u32, reused: bool) -> (u32, Vec<bool>, u64) {
    use crate::win32::winsock::WinSockState;
    let own = p.name(s, false).unwrap();
    let peer = SocketAddrV4::new([127, 0, 0, 3].into(), 7);
    if reused {
        // (As DisconnectEx(TF_REUSE_SOCKET) leaves it: bound, its name kept.)
        let _ = super::connect::disconnected(&p.ctx, s, true);
    }
    // (As a port the program chose: OTW keeps Windows' record of its pairs.)
    p.ctx.shared.borrow_mut().ext.get_mut::<WinSockState>().entry(s).unwrap().host_shared = true;
    crate::win32::winsock::binds::closed_first(own, peer);
    p.put_address(ADDRESS, peer);
    let ov = p.fresh(0);
    let clock = crate::win32::winsock::retry::tests::Steps::new(Duration::from_millis(100));
    let released = {
        let (_hold, _scope) = crate::win32::slow::testing::enter(&p.ctx, "ConnectEx");
        let args = [s, ADDRESS, 16, TEXT, 0, N, ov];
        let outcome = super::connect::connect_ex_timed(&p.ctx, &mut p.m, &args, 7, &clock);
        assert_eq!(outcome.value, 0, "FALSE, pending");
        crate::win32::slow::take_released()
    };
    p.pkt(ov, 1000, false);
    let internal = p.internal(ov);
    (clock.pauses.get(), released, internal)
}

/// A reused socket's ConnectEx the address is in use for tries again for
/// `REUSED_WAIT` (1 s), pausing without the process's lock, then ends
/// with STATUS_ADDRESS_ALREADY_EXISTS (#1736); a socket not reused ends
/// so at once.
#[test]
fn a_reused_sockets_connect_ex_pauses_without_the_lock() {
    if !outbound_sockets_permitted() {
        return;
    }
    let mut p = P::new(false);
    let s = p.socket(1, 0x53);
    p.bind(s, SocketAddrV4::new([127, 0, 0, 1].into(), 0));
    assert_eq!(connect_in_use(&mut p, s, true), (10, vec![true; 10], 0xC000_020A));
    close(&mut p, s);
    let s = p.socket(1, 0x53);
    p.bind(s, SocketAddrV4::new([127, 0, 0, 1].into(), 0));
    assert_eq!(connect_in_use(&mut p, s, false), (0, vec![], 0xC000_020A));
    close(&mut p, s);
}

#[test]
fn connectex_and_disconnectex_end_as_on_windows_32() {
    if outbound_sockets_permitted() {
        connects(false);
    }
}

#[test]
fn connectex_and_disconnectex_end_as_on_windows_64() {
    if outbound_sockets_permitted() {
        connects(true);
    }
}

#[test]
fn accepted_within_returns_none_instead_of_hanging_when_no_peer_connects() {
    if !outbound_sockets_permitted() {
        return;
    }
    let (l, _) = host_listener();
    assert!(accepted_within(&l, Duration::ZERO).is_none());
}
