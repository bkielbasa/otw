//! A socket call that waits where it stands sleeps until something
//! happens to its socket (#2254): a blocking `recv`, `select` and
//! `accept`, each made by a thread that cannot come off the CPU, go on
//! when the test's own thread (their peer, which exists first) sends or
//! connects, with no sleep of theirs ended by time. No clock: the
//! sleeps are counted, the call's thread takes no slow look (a wake
//! that is missing fails the test's bounded wait for the call).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::io::Write;
use ::std::net::{TcpListener, TcpStream};
use ::std::sync::mpsc::{channel, Receiver};

use super::super::tests::outbound_sockets_permitted;
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::kobj;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const BUF: u32 = 0x10_0000;
const ADDRESS: u32 = 0x6400;
const LEN: u32 = 0x6480;
const FDS: u32 = 0x6D00;

fn ws2(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u32 {
    let outcome = crate::win32::x64::call(ctx, m, "ws2_32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).unwrap_or_else(|| panic!("{name}"));
    outcome.wide.map_or(outcome.value, |wide| wide as u32)
}

/// A 64-bit process `pid` with WinSock started; its thread cannot come
/// off the CPU, and takes no slow look.
fn process(pid: u32) -> (ApiContext, Sparse) {
    crate::win32::sync::idle::no_slow_look_on_this_thread();
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    ctx.shared.borrow_mut().pid = pid;
    assert_eq!(ws2(&ctx, &mut m, "WSAStartup", &[0x0202, 0x500]), 0);
    (ctx, m)
}

fn address(m: &mut Sparse, port: u16) {
    let [high, low] = port.to_be_bytes();
    m.write_bytes(ADDRESS, &[2, 0, high, low, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
}

/// A blocking stream socket connected to the test's listener at `port`.
fn connected(ctx: &ApiContext, m: &mut Sparse, port: u16) -> u32 {
    let s = ws2(ctx, m, "socket", &[2, 1, 6]);
    address(m, port);
    assert_eq!(ws2(ctx, m, "connect", &[u64::from(s), u64::from(ADDRESS), 16]), 0);
    s
}

/// What a call's thread did: the call's result, the bytes at BUF, its
/// sleeps a wake ended and those that ran out.
type Report = (u32, Vec<u8>, (u32, u32));

/// `call` on a host thread of its own, as process `pid`'s thread.
fn on_thread(pid: u32, call: impl FnOnce(&ApiContext, &mut Sparse) -> u32 + Send + 'static) -> Receiver<Report> {
    let (tx, rx) = channel();
    ::std::thread::spawn(move || {
        let (ctx, mut m) = process(pid);
        let before = kobj::parks_of_this_thread();
        let result = call(&ctx, &mut m);
        let after = kobj::parks_of_this_thread();
        let bytes = m.read_bytes(BUF, 8).unwrap_or_default();
        let _ = tx.send((result, bytes, (after.0 - before.0, after.1 - before.1)));
    });
    rx
}

/// Until the call's thread sleeps on socket activity (10 s at most).
fn asleep(pid: u32) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !kobj::waited_for(pid, kobj::KEY_SOCKET_WAIT) {
        assert!(std::time::Instant::now() < deadline, "the call sleeps on socket activity");
        ::std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn returns(rx: &Receiver<Report>) -> Report {
    rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the call returns once its socket has what it waits for")
}

#[test]
fn a_blocking_recv_sleeps_until_its_data_comes() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let pid = crate::win32::tid::next_id();
    let rx = on_thread(pid, move |ctx, m| {
        let s = connected(ctx, m, port);
        ws2(ctx, m, "recv", &[u64::from(s), u64::from(BUF), 8, 0])
    });
    let (mut peer, _) = listener.accept().unwrap();
    asleep(pid);
    peer.write_all(b"here").unwrap();
    let (result, bytes, (_, ran_out)) = returns(&rx);
    assert_eq!((result, &bytes[..4]), (4, &b"here"[..]));
    // It looked every millisecond.
    assert_eq!(ran_out, 0, "no sleep of the call ended by time");
}

#[test]
fn a_select_with_no_timeout_sleeps_until_a_socket_is_readable() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let pid = crate::win32::tid::next_id();
    let rx = on_thread(pid, move |ctx, m| {
        let s = connected(ctx, m, port);
        // (An fd_set: a count, then the SOCKETs, 8 bytes each.)
        m.write_bytes(FDS, &1u64.to_le_bytes()).unwrap();
        m.write_bytes(FDS + 8, &u64::from(s).to_le_bytes()).unwrap();
        ws2(ctx, m, "select", &[0, u64::from(FDS), 0, 0, 0])
    });
    let (mut peer, _) = listener.accept().unwrap();
    asleep(pid);
    peer.write_all(b"x").unwrap();
    let (result, _, (_, ran_out)) = returns(&rx);
    assert_eq!(result, 1, "one socket readable");
    // It looked every 2 ms.
    assert_eq!(ran_out, 0, "no sleep of the call ended by time");
}

#[test]
fn a_blocking_accept_sleeps_until_a_connection_comes() {
    if !outbound_sockets_permitted() {
        return;
    }
    let pid = crate::win32::tid::next_id();
    let (told, port) = channel();
    let rx = on_thread(pid, move |ctx, m| {
        let l = ws2(ctx, m, "socket", &[2, 1, 6]);
        address(m, 0);
        assert_eq!(ws2(ctx, m, "bind", &[u64::from(l), u64::from(ADDRESS), 16]), 0);
        assert_eq!(ws2(ctx, m, "listen", &[u64::from(l), 8]), 0);
        m.write_u32(LEN, 16).unwrap();
        assert_eq!(ws2(ctx, m, "getsockname", &[u64::from(l), u64::from(ADDRESS), u64::from(LEN)]), 0);
        let at = m.read_bytes(ADDRESS + 2, 2).unwrap();
        told.send(u16::from_be_bytes([at[0], at[1]])).unwrap();
        let accepted = ws2(ctx, m, "accept", &[u64::from(l), 0, 0]);
        u32::from(accepted != 0 && accepted != u32::MAX)
    });
    let port = port.recv_timeout(std::time::Duration::from_secs(10)).expect("the listener's port");
    asleep(pid);
    let _peer = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let (result, _, (_, ran_out)) = returns(&rx);
    assert_eq!(result, 1, "a connection accepted");
    assert_eq!(ran_out, 0, "no sleep of the call ended by time");
}

#[test]
fn a_close_or_cancel_by_another_thread_is_told_to_the_calls_asleep() {
    // What ends a sleeping call without anything happening to a host
    // socket moves the count the calls sleep on.
    let before = super::seen();
    super::tell();
    assert_ne!(super::seen(), before);
}
