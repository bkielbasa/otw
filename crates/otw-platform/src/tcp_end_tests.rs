use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use super::*;

fn pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let c = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (a, _) = listener.accept().unwrap();
    (a, c)
}

/// `done` asked until it holds, for five seconds at most (the host's
/// loopback carries things when it does).
fn until(mut done: impl FnMut() -> bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(5) {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    false
}

#[test]
fn the_peers_fin_is_seen_behind_data_not_read() {
    let (mut a, mut c) = pair();
    assert!(!peer_closed(&a), "open");
    c.write_all(b"ab").unwrap();
    let mut one = [0u8; 1];
    assert!(until(|| a.peek(&mut one).is_ok_and(|n| n == 1)));
    assert!(!peer_closed(&a), "data, no FIN yet");
    drop(c);
    if !cfg!(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios")) {
        return;
    }
    assert!(until(|| peer_closed(&a)), "the FIN behind the data");
    let mut got = [0u8; 8];
    assert_eq!(a.read(&mut got).unwrap(), 2, "the data is still there");
    assert_eq!(&got[..2], b"ab");
    assert_eq!(a.read(&mut got).unwrap(), 0);
    assert!(peer_closed(&a));
}

#[test]
fn a_shutdown_for_sending_is_a_fin_too() {
    let (a, c) = pair();
    c.shutdown(std::net::Shutdown::Write).unwrap();
    if cfg!(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios")) {
        assert!(until(|| peer_closed(&a)));
    }
    // (Its own shutdown is not the peer's.)
    let (a, _c) = pair();
    a.shutdown(std::net::Shutdown::Write).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    assert!(!peer_closed(&a));
}

#[cfg(unix)]
#[test]
fn a_stream_closed_after_reset_on_close_resets_the_peer() {
    let (mut a, mut c) = pair();
    c.write_all(b"unsent?").unwrap();
    reset_on_close(&c).unwrap();
    drop(c);
    let mut got = [0u8; 16];
    let mut error = None;
    assert!(until(|| match a.read(&mut got) {
        Err(e) => {
            error = Some(e.kind());
            true
        }
        // (What the loopback carried before the reset, on some hosts.)
        Ok(n) => n == 0,
    }));
    assert_eq!(error, Some(std::io::ErrorKind::ConnectionReset));
}

#[cfg(unix)]
#[test]
fn a_reset_behind_data_not_read_is_seen_once() {
    let (a, mut c) = pair();
    c.write_all(b"data").unwrap();
    let mut four = [0u8; 4];
    assert!(until(|| a.peek(&mut four).is_ok_and(|n| n == 4)));
    assert!(!reset_seen(&a));
    reset_on_close(&c).unwrap();
    drop(c);
    assert!(until(|| reset_seen(&a)), "the reset");
    assert!(!reset_seen(&a), "said once");
}
