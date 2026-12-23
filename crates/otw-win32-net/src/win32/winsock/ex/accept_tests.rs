//! AcceptEx and GetAcceptExSockaddrs (#1531): `bind1246.c ex1531`'s
//! accept cases replayed in a 32-bit and a 64-bit process, the clients
//! host sockets on loopback.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::Write;
use std::net::SocketAddrV4;
use std::time::Duration;

use super::tests::{client, outbound_sockets_permitted, P, BUF, DEAD, FLAGS, N, TEXT, VALUE};
use crate::win32::GuestMemory;

const LOCAL: u32 = 0x6700;
const LOCAL_LENGTH: u32 = 0x6708;
const REMOTE: u32 = 0x6710;
const REMOTE_LENGTH: u32 = 0x6718;

/// AcceptEx(listener, accept, BUF, data, local, remote, &n, ov).
fn accept_ex(p: &mut P, l: u32, a: u32, data: u64, local: u64, remote: u64, ov: u32) {
    p.m.write_u32(N, DEAD).unwrap();
    let ret = p.ms("AcceptEx", &[u64::from(l), u64::from(a), u64::from(BUF), data, local, remote, u64::from(N), u64::from(ov)]);
    p.x_bool(ret);
}

/// GetAcceptExSockaddrs(BUF, data, local, remote, ...): where the
/// addresses are, their lengths and whether their ports are these.
fn addresses(p: &mut P, data: u64, local: u64, remote: u64) -> (i64, u32, u16, i64, u32, u16) {
    p.m.write_ptr(LOCAL, 0).unwrap();
    p.m.write_ptr(REMOTE, 0).unwrap();
    p.m.write_u32(LOCAL_LENGTH, DEAD).unwrap();
    p.m.write_u32(REMOTE_LENGTH, DEAD).unwrap();
    let args = [u64::from(BUF), data, local, remote, u64::from(LOCAL), u64::from(LOCAL_LENGTH), u64::from(REMOTE), u64::from(REMOTE_LENGTH)];
    p.ms("GetAcceptExSockaddrs", &args);
    let (l, r) = (p.m.read_ptr(LOCAL).unwrap() as u32, p.m.read_ptr(REMOTE).unwrap() as u32);
    let port = |p: &mut P, at: u32| p.m.read_bytes(at + 2, 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]));
    let (lp, rp) = (port(p, l), port(p, r));
    (i64::from(l) - i64::from(BUF), p.m.read_u32(LOCAL_LENGTH).unwrap(), lp, i64::from(r) - i64::from(BUF), p.m.read_u32(REMOTE_LENGTH).unwrap(), rp)
}

/// The probe's ex-accept-addrs line.
fn addrs_line(p: &mut P, label: &str, data: u64, lengths: (u64, u64), ports: (u16, u16), prefix: &str) {
    let (la, ll, lp, ra, rl, rp) = addresses(p, data, lengths.0, lengths.1);
    p.line = format!(
        "ex-{label} {prefix}local-at={la} local-len={ll} local-port={} remote-at={ra} remote-len={rl} remote-port={} ",
        u8::from(lp == ports.0),
        u8::from(rp == ports.1)
    );
    p.dump("bytes", BUF + data as u32, (lengths.0 + lengths.1) as u32 + if data == 0 { 4 } else { 0 }, ports.0, ports.1);
    p.check(label);
}

fn close(p: &mut P, s: u32) {
    p.ws2("closesocket", &[u64::from(s)]);
}

fn accepts(x64: bool) {
    let mut p = P::new(x64);
    let (l, lsa) = p.listener(0x51);
    let lport = lsa.port();

    // A connection there already, no first data.
    let (mut c, cport) = client(lsa);
    std::thread::sleep(Duration::from_millis(100));
    let a = p.socket(1, 0x52);
    let ov = p.fresh(0);
    p.m.write_bytes(BUF, &[0xcc; 256]).unwrap();
    accept_ex(&mut p, l, a, 0, 32, 32, ov);
    p.x_line("accept-ready", ov);
    p.pkt(ov, 1000, true);
    p.check("accept-ready");
    p.line = String::new();
    p.names("ex-accept-names before", a, cport, lport);
    p.connect_time("time", a);
    p.check("accept-names");
    addrs_line(&mut p, "accept-addrs", 0, (32, 32), (lport, cport), "");
    c.write_all(b"z").unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let r = p.ws2("recv", &[u64::from(a), u64::from(TEXT), 64, 0]);
    p.line = format!("ex-accept-io-before-update recv={} ", r as i32);
    let pointer = p.ptr();
    p.m.write_ptr(VALUE, u64::from(l)).unwrap();
    for (label, length) in [("update", pointer), ("update-short", 2)] {
        let r = p.ws2("setsockopt", &[u64::from(a), 0xFFFF, 0x700B, u64::from(VALUE), u64::from(length)]);
        let error = if r != 0 { p.ws2("WSAGetLastError", &[]) } else { 0 };
        p.say(&format!("{label}={}/{error} ", r as i32));
        if label == "update" {
            p.names("after", a, cport, lport);
        }
    }
    p.check("accept-io-before-update");
    close(&mut p, a);
    drop(c);

    // No connection yet.
    let a = p.socket(1, 0x52);
    let ov = p.fresh(0);
    accept_ex(&mut p, l, a, 0, 32, 32, ov);
    p.x_line("accept-pending", ov);
    let (c, _) = client(lsa);
    p.pkt(ov, 1000, true);
    p.check("accept-pending");
    close(&mut p, a);
    drop(c);

    // First data there already.
    let (mut c, cport) = client(lsa);
    c.write_all(b"hello").unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let a = p.socket(1, 0x52);
    let ov = p.fresh(0);
    p.m.write_bytes(BUF, &[0xcc; 256]).unwrap();
    accept_ex(&mut p, l, a, 64, 32, 32, ov);
    p.x_line("accept-data-ready", ov);
    p.pkt(ov, 1000, true);
    p.check("accept-data-ready");
    let data = String::from_utf8(p.m.read_bytes(BUF, 5).unwrap()).unwrap();
    addrs_line(&mut p, "accept-data-addrs", 64, (32, 32), (lport, cport), &format!("data={data} "));
    close(&mut p, a);
    drop(c);

    // First data to come: the connection is made, the accept waits.
    let a = p.socket(1, 0x52);
    let ov = p.fresh(0);
    accept_ex(&mut p, l, a, 64, 32, 32, ov);
    p.x_line("accept-data-pending", ov);
    let (mut c, _) = client(lsa);
    p.run_for(100);
    let internal = p.internal(ov);
    p.say(&format!("internal={internal:#x} "));
    p.connect_time("time", a);
    p.names("names", a, 0, 0);
    c.write_all(b"hi").unwrap();
    p.pkt(ov, 1000, true);
    p.check("accept-data-pending");
    close(&mut p, a);
    drop(c);

    // The peer closes before it sends.
    let a = p.socket(1, 0x52);
    let ov = p.fresh(0);
    accept_ex(&mut p, l, a, 64, 32, 32, ov);
    p.x_line("accept-data-closed", ov);
    let (c, _) = client(lsa);
    std::thread::sleep(Duration::from_millis(50));
    drop(c);
    p.pkt(ov, 1000, true);
    p.check("accept-data-closed");
    close(&mut p, a);

    // With an event, bound to no port.
    let (l2, l2sa) = p.listener(0);
    let a = p.socket(1, 0);
    let event = p.k32("CreateEventA", &[0, 1, 0, 0]);
    let ov = p.fresh(event);
    p.k32("SetEvent", &[u64::from(event)]);
    accept_ex(&mut p, l2, a, 0, 32, 32, ov);
    p.x_line("accept-event", ov);
    let at_call = p.k32("WaitForSingleObject", &[u64::from(event), 0]);
    p.say(&format!("event-at-call={at_call} "));
    let (c, _) = client(l2sa);
    p.run_for(100);
    let result = |p: &mut P, s: u32| {
        p.m.write_u32(N, DEAD).unwrap();
        p.m.write_u32(FLAGS, DEAD).unwrap();
        let ret = p.ws2("WSAGetOverlappedResult", &[u64::from(s), u64::from(ov), u64::from(N), 0, u64::from(FLAGS)]);
        let error = if ret != 0 { 0 } else { p.ws2("WSAGetLastError", &[]) };
        (ret, error, p.m.read_u32(N).unwrap(), p.m.read_u32(FLAGS).unwrap())
    };
    let (internal, high, now) = (p.internal(ov), p.high(ov), p.k32("WaitForSingleObject", &[u64::from(event), 0]));
    let (ret, error, n, flags) = result(&mut p, l2);
    p.say(&format!("internal={internal:#x} high={high} event={now} result={ret} gle={error} n={n} flags={flags} "));
    let (ret, error, n, _) = result(&mut p, a);
    p.say(&format!("by-accept={ret} gle={error} n={n}"));
    p.check("accept-event");
    close(&mut p, a);
    drop(c);
    close(&mut p, l2);

    // Cancelled, through the listener and through the accept socket.
    let a = p.socket(1, 0x52);
    let ov = p.fresh(0);
    accept_ex(&mut p, l, a, 0, 32, 32, ov);
    p.x_line("accept-cancel", ov);
    let cancel = p.k32("CancelIoEx", &[u64::from(l), u64::from(ov)]);
    p.say(&format!("cancel={cancel} "));
    p.pkt(ov, 1000, true);
    p.check("accept-cancel");
    let ov = p.fresh(0);
    accept_ex(&mut p, l, a, 0, 32, 32, ov);
    p.x_line("accept-cancel-by-accept", ov);
    let cancel = p.k32("CancelIoEx", &[u64::from(a), u64::from(ov)]);
    let error = if cancel != 0 { 0 } else { p.ctx.shared.borrow().last_error };
    p.say(&format!("cancel={cancel} gle={error} "));
    p.pkt(ov, 1000, true);
    p.check("accept-cancel-by-accept");
    let cancel = p.k32("CancelIo", &[u64::from(l)]);
    p.line = format!("ex-accept-cancelio cancel={cancel} ");
    p.pkt(ov, 1000, true);
    p.check("accept-cancelio");
    close(&mut p, a);

    // The accept socket closed under it.
    let a = p.socket(1, 0x52);
    let ov = p.fresh(0);
    accept_ex(&mut p, l, a, 0, 32, 32, ov);
    p.x_line("accept-close-accept", ov);
    close(&mut p, a);
    p.pkt(ov, 1000, true);
    p.check("accept-close-accept");
    let a = p.socket(1, 0x52);
    let (c, _) = client(lsa);
    let ov = p.fresh(0);
    accept_ex(&mut p, l, a, 0, 32, 32, ov);
    p.x_line("accept-after-close-accept", ov);
    p.pkt(ov, 1000, true);
    p.check("accept-after-close-accept");
    close(&mut p, a);
    drop(c);

    // What it refuses. (The guest's own connection, made for the
    // connected accept socket, waits for the next accept.)
    let b = p.socket(1, 0);
    p.bind(b, SocketAddrV4::new([127, 0, 0, 1].into(), 0));
    let a = p.socket(1, 0);
    let connected = p.ws2("socket", &[2, 1, 0]);
    p.put_address(super::tests::ADDRESS, lsa);
    assert_eq!(p.ws2("connect", &[u64::from(connected), u64::from(super::tests::ADDRESS), 16]), 0);
    let u = p.socket(2, 0);
    for (label, listener, accept) in [("accept-not-listening", b, a), ("accept-bound-accept", l, b), ("accept-connected-accept", l, connected), ("accept-udp-accept", l, u)] {
        let ov = p.fresh(0);
        accept_ex(&mut p, listener, accept, 0, 32, 32, ov);
        p.x_line(label, ov);
        p.check(label);
    }
    for s in [u, connected, a, b] {
        close(&mut p, s);
    }
    let a = p.socket(1, 0x52);
    let ov = p.fresh(0);
    accept_ex(&mut p, l, a, 0, 32, 32, ov);
    p.x_line("accept-leftover", ov);
    p.pkt(ov, 1000, true);
    p.check("accept-leftover");
    close(&mut p, a);

    // Room for the local address short of sizeof(SOCKADDR_IN) + 16.
    let a = p.socket(1, 0x52);
    let ov = p.fresh(0);
    accept_ex(&mut p, l, a, 0, 16, 32, ov);
    p.x_line("accept-short-local", ov);
    let (c, _) = client(lsa);
    p.pkt(ov, 1000, true);
    p.check("accept-short-local");
    p.names("ex-accept-short-names", a, 0, 0);
    p.check("accept-short-names-peer");
    close(&mut p, a);
    let a = p.socket(1, 0x52);
    let ov = p.fresh(0);
    accept_ex(&mut p, l, a, 0, 32, 32, ov);
    p.x_line("accept-after-short", ov);
    p.pkt(ov, 1000, true);
    p.check("accept-after-short");
    close(&mut p, a);
    drop(c);

    // The address blocks' layout with other lengths (40 and 48).
    let (c, cport) = client(lsa);
    let a = p.socket(1, 0x52);
    let ov = p.fresh(0);
    p.m.write_bytes(BUF, &[0xcc; 256]).unwrap();
    accept_ex(&mut p, l, a, 0, 40, 48, ov);
    p.x_line("accept-lengths", ov);
    p.pkt(ov, 1000, true);
    p.check("accept-lengths");
    addrs_line(&mut p, "accept-lengths-addrs", 0, (40, 48), (lport, cport), "");
    let (la, ll, _, ra, rl, _) = addresses(&mut p, 0, 32, 32);
    p.line = format!("ex-accept-lengths-other local-at={la} local-len={ll} remote-at={ra} remote-len={rl}");
    p.check("accept-lengths-other");
    close(&mut p, a);
    drop(c);

    // FILE_SKIP_COMPLETION_PORT_ON_SUCCESS: it pends and posts all the same.
    let (l3, l3sa) = p.listener(0x54);
    let modes = p.k32("SetFileCompletionNotificationModes", &[u64::from(l3), 1]);
    p.line = format!("ex-accept-skip-mode ret={modes}");
    p.check("accept-skip-mode");
    let (c, _) = client(l3sa);
    std::thread::sleep(Duration::from_millis(100));
    let a = p.socket(1, 0);
    let ov = p.fresh(0);
    accept_ex(&mut p, l3, a, 0, 32, 32, ov);
    p.x_line("accept-ready-skip", ov);
    p.pkt(ov, 1000, true);
    p.check("accept-ready-skip");
    close(&mut p, a);
    drop(c);
    close(&mut p, l3);

    // The listener closed under it.
    let a = p.socket(1, 0x52);
    let ov = p.fresh(0);
    accept_ex(&mut p, l, a, 0, 32, 32, ov);
    p.x_line("accept-close-listener", ov);
    close(&mut p, l);
    p.pkt(ov, 1000, true);
    p.check("accept-close-listener");
    close(&mut p, a);
}

#[test]
fn acceptex_accepts_and_ends_as_on_windows_32() {
    if outbound_sockets_permitted() {
        accepts(false);
    }
}

#[test]
fn acceptex_accepts_and_ends_as_on_windows_64() {
    if outbound_sockets_permitted() {
        accepts(true);
    }
}
