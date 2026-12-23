use super::*;

fn io(kind: io::ErrorKind) -> io::Error {
    io::Error::new(kind, "x")
}

/// An error that wraps another, as the HTTP library's transport error
/// wraps the socket's.
#[derive(Debug)]
struct Wrapper(io::Error);

impl std::fmt::Display for Wrapper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "wrapped")
    }
}

impl StdError for Wrapper {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(&self.0)
    }
}

#[test]
fn a_failed_name_lookup_is_told_whatever_the_error_inside() {
    assert_eq!(classify(&io(io::ErrorKind::Other), true), Reason::NoName);
}

#[test]
fn the_sockets_error_says_refused_no_route_timed_out_or_broken() {
    use io::ErrorKind as K;
    for (kind, reason) in [
        (K::ConnectionRefused, Reason::Refused),
        (K::TimedOut, Reason::TimedOut),
        (K::WouldBlock, Reason::TimedOut),
        (K::NetworkUnreachable, Reason::NoRoute),
        (K::HostUnreachable, Reason::NoRoute),
        (K::ConnectionReset, Reason::Broken),
        (K::UnexpectedEof, Reason::Broken),
        (K::PermissionDenied, Reason::Other),
    ] {
        assert_eq!(classify(&io(kind), false), reason, "{kind:?}");
        // Found under the library's own error too.
        assert_eq!(classify(&Wrapper(io(kind)), false), reason, "{kind:?} wrapped");
    }
}

#[test]
fn a_certificate_refused_for_its_dates_or_its_issuer_is_told_apart_from_other_tls_failures() {
    use rustls::CertificateError as C;
    let tls = |e: rustls::Error| Wrapper(io::Error::new(io::ErrorKind::InvalidData, e));
    assert_eq!(classify(&tls(rustls::Error::InvalidCertificate(C::Expired)), false), Reason::Certificate(CertProblem::Expired));
    assert_eq!(classify(&tls(rustls::Error::InvalidCertificate(C::NotValidYet)), false), Reason::Certificate(CertProblem::NotValidYet));
    assert_eq!(classify(&tls(rustls::Error::InvalidCertificate(C::UnknownIssuer)), false), Reason::Certificate(CertProblem::Untrusted));
    assert_eq!(classify(&tls(rustls::Error::DecryptError), false), Reason::Tls);
    assert_eq!(classify(&rustls::Error::InvalidCertificate(C::Expired), false), Reason::Certificate(CertProblem::Expired));
}

#[test]
fn hosts_and_dates() {
    assert_eq!(host_of("https://cdn.winget.microsoft.com/cache/source2.msix"), "cdn.winget.microsoft.com");
    assert_eq!(host_of("http://user@example.test:8080/x?y"), "example.test");
    assert_eq!(host_of("example.test"), "example.test");
    assert_eq!(date_text(0), "1 January 1970");
    assert_eq!(date_text(1_798_027_200), "23 December 2026");
}

#[test]
fn each_reason_says_what_happened_in_plain_words() {
    let host = "cdn.winget.microsoft.com";
    let now = 1_798_027_200;
    let (title, detail) = explain(Reason::NoName, host, now);
    assert!(title.contains("name servers") && detail.contains(host) && detail.contains("Settings → Network"));
    assert!(explain(Reason::Refused, host, now).0.contains("refused"));
    assert!(explain(Reason::NoRoute, host, now).1.contains("no route"));
    assert!(explain(Reason::TimedOut, host, now).0.contains("did not answer"));
    assert!(explain(Reason::Status(503), host, now).1.contains("HTTP 503"));
    // A certificate refused for its dates names the clock's date.
    let (title, detail) = explain(Reason::Certificate(CertProblem::NotValidYet), host, 1_577_836_800);
    assert!(title.contains("certificate") && detail.contains("1 January 2020") && detail.contains("Date and time"));
    assert!(explain(Reason::Certificate(CertProblem::Expired), host, now).1.contains("23 December 2026"));
    assert!(!explain(Reason::Certificate(CertProblem::Untrusted), host, now).1.contains("clock"));
    // Nothing says "tls" or library words.
    for reason in [Reason::Tls, Reason::Broken, Reason::Other] {
        let (t, d) = explain(reason, host, now);
        assert!(!t.to_lowercase().contains("tls") && !d.to_lowercase().contains("tls"), "{reason:?}");
    }
}

// ── Through the HTTP client, against servers on this machine ────────────

use crate::error::Error;
use crate::source::{Fetch, Http};
use std::net::TcpListener;
use std::time::Duration;

fn quick() -> Http {
    Http::with_timeouts(Duration::from_millis(500), Duration::from_millis(300))
}

fn reason_of(result: crate::error::Result<crate::source::Response>) -> Reason {
    match result {
        Err(Error::Network { reason, .. }) => reason,
        Err(other) => panic!("not a network failure: {other}"),
        Ok(_) => panic!("answered"),
    }
}

#[test]
fn a_server_that_never_answers_times_out() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // Taken, and held without a word (the TLS handshake waits).
    let held = std::thread::spawn(move || listener.accept().map(|(s, _)| {
        std::thread::sleep(Duration::from_millis(800));
        drop(s)
    }));
    assert_eq!(reason_of(quick().open(&format!("https://127.0.0.1:{port}/source2.msix"))), Reason::TimedOut);
    let _ = held.join();
}

#[test]
fn a_closed_port_is_refused() {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    assert_eq!(reason_of(quick().open(&format!("http://127.0.0.1:{port}/"))), Reason::Refused);
}

#[test]
fn a_server_that_answers_no_tls_fails_the_handshake() {
    use std::io::Write;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            std::thread::sleep(Duration::from_millis(200));
        }
    });
    let reason = reason_of(quick().open(&format!("https://127.0.0.1:{port}/")));
    assert!(matches!(reason, Reason::Tls | Reason::Broken), "{reason:?}");
    let _ = server.join();
}

#[test]
fn a_name_no_one_knows_is_a_failed_lookup() {
    // `.invalid` is never a name (RFC 2606): failed by any resolver, or
    // by none at all.
    assert_eq!(reason_of(quick().open("https://no-such-host.invalid/")), Reason::NoName);
}

#[test]
fn an_http_error_is_the_servers_answer() {
    use std::io::{Read, Write};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        if let Ok((mut s, _)) = listener.accept() {
            let mut b = [0u8; 1024];
            let _ = s.read(&mut b);
            let _ = s.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    assert_eq!(reason_of(quick().open(&format!("http://127.0.0.1:{port}/"))), Reason::Status(503));
    let _ = server.join();
}
