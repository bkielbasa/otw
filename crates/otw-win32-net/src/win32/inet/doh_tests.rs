//! DNS over HTTPS against a DoH server in the test's process: TLS with
//! the tests' certificate (localhost and 127.0.0.1), canned
//! `application/dns-message` answers (#526).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::inet::client::tests::trust_test_authority;
use crate::win32::netcfg::doh::{self, message, Entry, Mode};
use crate::win32::netcfg::resolver;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::sync::{Arc, Mutex};

/// RFC 8484 4.1.1's question: www.example.com's A records.
const RFC_QUESTION: [u8; 33] = [
    0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x77, 0x77, 0x77, 0x07, 0x65, 0x78, 0x61, 0x6d, 0x70, 0x6c, 0x65, 0x03,
    0x63, 0x6f, 0x6d, 0x00, 0x00, 0x01, 0x00, 0x01,
];

/// An answer to the A question in `question`: its addresses, TTL 300.
pub fn answer_to(question: &[u8], addresses: &[[u8; 4]]) -> Vec<u8> {
    let mut out = question.to_vec();
    out[2] = 0x81;
    out[3] = 0x80;
    out[6..8].copy_from_slice(&(addresses.len() as u16).to_be_bytes());
    for address in addresses {
        out.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0x01, 0x2c, 0, 4]);
        out.extend_from_slice(address);
    }
    out
}

/// A request as the server got it: head and body.
#[derive(Clone, Debug)]
pub struct Got {
    pub head: String,
    pub body: Vec<u8>,
}

fn read_binary(stream: &mut impl Read) -> Option<Got> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        if let Some(end) = http::head_end(&bytes) {
            let head = String::from_utf8_lossy(&bytes[..end]).to_string();
            let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
            if bytes.len() >= end + length {
                return Some(Got { head, body: bytes[end..end + length].to_vec() });
            }
        }
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return None,
            Ok(count) => bytes.extend_from_slice(&buffer[..count]),
        }
    }
}

/// A DoH server over TLS on 127.0.0.1: `respond` makes the whole HTTP
/// answer from the request.
pub struct DohServer {
    pub port: u16,
    pub got: Arc<Mutex<Vec<Got>>>,
}

impl DohServer {
    pub fn start(respond: impl Fn(&Got) -> Vec<u8> + Send + Sync + 'static) -> DohServer {
        use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
        let provider = Arc::new(rustls_rustcrypto::provider());
        let certificate = CertificateDer::from(include_bytes!("testdata/server.der").to_vec());
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(include_bytes!("testdata/server.key.der").to_vec()));
        let config = rustls::ServerConfig::builder_with_provider(provider).with_safe_default_protocol_versions().unwrap().with_no_client_auth().with_single_cert(vec![certificate], key).unwrap();
        let config = Arc::new(config);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let got = Arc::new(Mutex::new(Vec::new()));
        let kept = got.clone();
        let respond = Arc::new(respond);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let (config, kept, respond) = (config.clone(), kept.clone(), respond.clone());
                std::thread::spawn(move || {
                    let mut tls = rustls::StreamOwned::new(rustls::ServerConnection::new(config).unwrap(), stream);
                    let Some(request) = read_binary(&mut tls) else { return };
                    kept.lock().unwrap().push(request.clone());
                    let _ = tls.write_all(&respond(&request));
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                });
            }
        });
        DohServer { port, got }
    }

    /// One that answers each A question with `addresses`.
    pub fn answering(addresses: &'static [[u8; 4]]) -> DohServer {
        DohServer::start(move |request| {
            let question = if request.head.starts_with("GET ") {
                let target = request.head.split_whitespace().nth(1).unwrap_or("");
                base64url_decode(target.split("dns=").nth(1).unwrap_or(""))
            } else {
                request.body.clone()
            };
            ok(&answer_to(&question, addresses))
        })
    }

    pub fn template(&self, host: &str, path: &str) -> String {
        format!("https://{host}:{}{path}", self.port)
    }
}

fn base64url_decode(text: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'-' => 62,
        _ => 63,
    };
    let (mut bits, mut count, mut out) = (0u32, 0, Vec::new());
    for c in text.bytes() {
        bits = (bits << 6) | value(c) as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    out
}

/// A 200 with a DNS message.
pub fn ok(body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 200 OK\r\nContent-Type: application/dns-message\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
    out.extend_from_slice(body);
    out
}

fn exchange(template: &str, question: &[u8]) -> Result<Vec<u8>, String> {
    let template = Template::parse(template).unwrap();
    TRANSPORT.exchange("127.0.0.1".parse().unwrap(), &template, &template.request(question), Duration::from_secs(5))
}

#[test]
fn the_requests_are_rfc_8484s_in_http_1_1() {
    let post = Template::parse("https://dnsserver.example.net/dns-query").unwrap();
    let mut expected = b"POST /dns-query HTTP/1.1\r\nHost: dnsserver.example.net\r\nAccept: application/dns-message\r\nContent-Type: application/dns-message\r\nContent-Length: 33\r\n\r\n".to_vec();
    expected.extend_from_slice(&RFC_QUESTION);
    assert_eq!(request_bytes(&post, &post.request(&RFC_QUESTION)), expected);
    let get = Template::parse("https://dnsserver.example.net/dns-query{?dns}").unwrap();
    assert_eq!(
        String::from_utf8(request_bytes(&get, &get.request(&RFC_QUESTION))).unwrap(),
        "GET /dns-query?dns=AAABAAABAAAAAAAAA3d3dwdleGFtcGxlA2NvbQAAAQAB HTTP/1.1\r\nHost: dnsserver.example.net\r\nAccept: application/dns-message\r\n\r\n"
    );
    // Another port is in Host.
    let other = Template::parse("https://doh.example:8443/q").unwrap();
    assert!(String::from_utf8_lossy(&request_bytes(&other, &other.request(&[0]))).contains("\r\nHost: doh.example:8443\r\n"));
}

#[test]
fn a_question_goes_over_tls_to_the_address_with_the_templates_name_checked() {
    let drive = crate::win32::netcfg::tests::Drive::new("doh-tls");
    let server = DohServer::answering(&[[192, 0, 2, 10], [192, 0, 2, 11]]);
    // The tests' authority is not trusted yet: refused.
    let refused = exchange(&server.template("localhost", "/dns-query"), &RFC_QUESTION).unwrap_err();
    assert_eq!(refused, "the certificate's authority is not trusted");
    trust_test_authority(&drive.0);
    for template in ["/dns-query", "/dns-query{?dns}"] {
        let body = exchange(&server.template("localhost", template), &RFC_QUESTION).unwrap();
        let answer = message::parse(&body, "www.example.com", message::TYPE_A).unwrap();
        assert_eq!(answer.v4, vec![Ipv4Addr::new(192, 0, 2, 10), Ipv4Addr::new(192, 0, 2, 11)]);
    }
    let got = server.got.lock().unwrap().clone();
    assert!(got[0].head.starts_with("POST /dns-query HTTP/1.1\r\n"), "{}", got[0].head);
    assert_eq!(got[0].body, RFC_QUESTION, "the body is the question's bytes");
    assert!(got[1].head.starts_with("GET /dns-query?dns=AAABAAABAAAAAAAAA3d3dwdleGFtcGxlA2NvbQAAAQAB HTTP/1.1\r\n"), "{}", got[1].head);
    // The certificate is checked against the template's host, not the
    // address connected to.
    assert_eq!(exchange(&server.template("doh.example.test", "/dns-query"), &RFC_QUESTION).unwrap_err(), "the certificate is for another name");
}

#[test]
fn an_answer_that_is_not_a_dns_message_is_a_failure() {
    let drive = crate::win32::netcfg::tests::Drive::new("doh-answers");
    trust_test_authority(&drive.0);
    let reply = |text: &'static str| DohServer::start(move |_| text.as_bytes().to_vec());
    for (answer, why) in [
        ("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n", "HTTP 404 Not Found"),
        ("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 6\r\n\r\n<html>", "not a DNS message (\"text/html\")"),
        ("HTTP/1.1 200 OK\r\nContent-Type: application/dns-message\r\nContent-Length: 40\r\n\r\nshort", "the answer was cut short"),
        ("SSH-2.0-OpenSSH\r\n\r\n", "not an HTTP answer"),
        ("", "the server closed the connection without an answer"),
    ] {
        let server = reply(answer);
        assert_eq!(exchange(&server.template("localhost", "/q"), &RFC_QUESTION), Err(why.to_string()), "{answer:?}");
    }
    // Chunked, and with parameters on its type: read whole.
    let server = DohServer::start(|_| b"HTTP/1.1 200 OK\r\nContent-Type: application/dns-message; charset=binary\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n".to_vec());
    assert_eq!(exchange(&server.template("localhost", "/q"), &RFC_QUESTION), Ok(b"abcde".to_vec()));
    // Nothing there.
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    assert_eq!(exchange(&format!("https://localhost:{port}/q"), &RFC_QUESTION), Err("cannot connect".to_string()));
}

#[test]
fn a_server_that_does_not_answer_times_out() {
    // It takes the connection and says nothing: the TLS handshake waits.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let kept: Vec<_> = listener.incoming().take(1).collect();
        std::thread::sleep(std::time::Duration::from_secs(5));
        drop(kept);
    });
    let template = Template::parse(&format!("https://localhost:{port}/q")).unwrap();
    let started = std::time::Instant::now();
    let result = TRANSPORT.exchange("127.0.0.1".parse().unwrap(), &template, &template.request(&RFC_QUESTION), Duration::from_millis(300));
    assert_eq!(result, Err("timed out".to_string()));
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
}

/// The first card's name server is 127.0.0.1, set to DoH at `template`.
pub fn card_with_doh(template: &str, mode: Mode) {
    let mut card = crate::win32::netcfg::tests::qemu_card();
    card.dns = vec![Ipv4Addr::LOCALHOST];
    crate::win32::netcfg::set_test_cards(Some(vec![card]));
    doh::save(&Entry { server: "127.0.0.1".parse().unwrap(), template: template.into(), auto_upgrade: mode != Mode::Off, udp_fallback: mode == Mode::OnWithFallback });
    resolver::flush();
}

#[test]
fn the_resolver_asks_the_cards_server_over_doh_and_fails_closed() {
    let drive = crate::win32::netcfg::tests::Drive::new("doh-resolver-e2e");
    trust_test_authority(&drive.0);
    let server = DohServer::answering(&[[10, 20, 30, 40]]);
    assert!(doh::transport().is_some(), "the network leaf registers its client");
    card_with_doh(&server.template("localhost", "/dns-query"), Mode::On);
    assert_eq!(resolver::lookup("intranet.doh526.test"), Ok(vec![Ipv4Addr::new(10, 20, 30, 40)]));
    assert_eq!(server.got.lock().unwrap().len(), 1);
    // Kept: not asked again.
    assert_eq!(resolver::resolve("intranet.doh526.test"), vec![Ipv4Addr::new(10, 20, 30, 40)]);
    assert_eq!(server.got.lock().unwrap().len(), 1);
    // The certificate for another name, required: fails closed (a plain
    // question would have gone to the host's resolver; none goes).
    card_with_doh(&server.template("doh.example.test", "/dns-query"), Mode::On);
    assert_eq!(resolver::lookup("other.doh526.test"), Err(resolver::ServerFailure));
    // As programs see it (measured, doh526.ps1's lookups): DnsQuery's
    // DNS_ERROR_RCODE_SERVER_FAILURE and getaddrinfo's WSATRY_AGAIN, not
    // "no such name" (9003, 11001).
    use crate::win32::nt6::testing::{call, call32, x64, x86};
    use crate::win32::GuestMemory;
    let (ctx, mut memory) = x64();
    let _ = memory.write_bytes(0x100, b"third.doh526.test\0");
    assert_eq!(call(&ctx, &mut memory, "DnsQuery_A", &[0x100, 1, 0, 0, 0x200, 0]), 9002);
    let (ctx, mut memory) = x86();
    let _ = memory.write_bytes(0x1000, b"fourth.doh526.test\0");
    assert_eq!(call32(&ctx, &mut memory, "WS2_32.dll", "getaddrinfo", &[0x1000, 0, 0, 0x1300]), 11002);
    // Answered: both find it.
    card_with_doh(&server.template("localhost", "/dns-query"), Mode::On);
    let (ctx, mut memory) = x64();
    let _ = memory.write_bytes(0x100, b"third.doh526.test\0");
    assert_eq!(call(&ctx, &mut memory, "DnsQuery_A", &[0x100, 1, 0, 0, 0x200, 0]), 0);
    let (ctx, mut memory) = x86();
    let _ = memory.write_bytes(0x1000, b"fourth.doh526.test\0");
    assert_eq!(call32(&ctx, &mut memory, "WS2_32.dll", "getaddrinfo", &[0x1000, 0, 0, 0x1300]), 0);
}
