use ::std::net::{SocketAddr, UdpSocket};
use ::std::time::{Duration, Instant};

use super::*;

const TO: &str = "192.0.2.7:53";

/// Only an ICMP port unreachable is a report: another code (host
/// unreachable), a time exceeded, a local error are not.
#[test]
fn only_a_port_unreachable_is_a_report() {
    let to: SocketAddr = TO.parse().unwrap();
    assert_eq!(report(ORIGIN_ICMP, 3, 3, to), Some(to));
    assert_eq!(report(ORIGIN_ICMP, 3, 1, to), None);
    assert_eq!(report(ORIGIN_ICMP, 11, 0, to), None);
    assert_eq!(report(1, 3, 3, to), None, "SO_EE_ORIGIN_LOCAL");
}

#[test]
fn a_refusal_is_an_icmp_error_a_timeout_is_not() {
    assert!(is_icmp_error(&io::ErrorKind::ConnectionRefused.into()));
    assert!(!is_icmp_error(&io::ErrorKind::TimedOut.into()));
    assert!(!is_icmp_error(&io::ErrorKind::WouldBlock.into()));
}

/// The reports `take` has for `socket` until `count` came, ten seconds at
/// most (the host's loopback answers when it does).
fn reports(socket: &UdpSocket, count: usize) -> Option<Vec<SocketAddr>> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut got = Vec::new();
    while got.len() < count && Instant::now() < deadline {
        got.extend(take(socket)?);
        std::thread::sleep(Duration::from_millis(1));
    }
    Some(got)
}

/// An unconnected socket's two datagrams to a loopback port no one has
/// (UDP port 1): two reports of it, in order, on Linux; none to ask
/// elsewhere.
#[test]
fn an_unconnected_sockets_datagrams_to_a_closed_port_are_reported_each() {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    watch(&socket);
    let nobody: SocketAddr = "127.0.0.1:1".parse().unwrap();
    let other: SocketAddr = "127.0.0.2:1".parse().unwrap();
    socket.send_to(b"a", nobody).unwrap();
    // (The first's report may fail this send, nothing sent: as WinSock
    // does, the send is made again.)
    let mut got = Vec::new();
    match socket.send_to(b"b", other) {
        Err(error) if is_icmp_error(&error) => {
            got.extend(take(&socket).unwrap_or_default());
            let _ = socket.send_to(b"b", other);
        }
        _ => {}
    }
    let got = reports(&socket, 2 - got.len()).map(|more| [got, more].concat());
    if !cfg!(target_os = "linux") {
        assert_eq!(got, None);
        return;
    }
    assert_eq!(got, Some(vec![nobody, other]));
    // The errno the system set is no report: taken, nothing more.
    socket.set_nonblocking(true).unwrap();
    let mut buffer = [0u8; 8];
    match socket.recv_from(&mut buffer) {
        Err(error) if is_icmp_error(&error) => assert_eq!(take(&socket), Some(Vec::new())),
        Err(error) => assert_eq!(error.kind(), io::ErrorKind::WouldBlock),
        Ok(got) => panic!("{got:?}"),
    }
}
