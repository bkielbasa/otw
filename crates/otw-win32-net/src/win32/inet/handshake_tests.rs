//! The handshakes against a server in the test's process that keeps its
//! connections, challenges as `auth651.c`'s server did on Windows, and
//! checks the answers as a real server would (NTLMv2's proof against the
//! password, Digest's response).

#[allow(unused_imports)]
use crate::platform as std;
use super::*;
use crate::win32::inet::client::tests::read_request;
use crate::win32::inet::client::Proxy;
use crate::win32::inet::http::Headers;
use crate::win32::inet::url::HttpUrl;
use std::io::Write;
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

/// The probe's CHALLENGE message (MS-NLMP's, with a timestamp).
const TYPE2: &str = "TlRMTVNTUAACAAAADAAMADgAAAA1goriASNFZ4mrze8AAAAAAAAAADAAMABEAAAABgBwFwAAAA9EAG8AbQBhAGkAbgACAAwARABvAG0AYQBpAG4AAQAMAFMAZQByAHYAZQByAAcACAAAwLIdG27VAQAAAAA=";
const PASSWORD: &str = "SecREt01";

/// A request the server got: the connection it came on and its text.
#[derive(Clone, Debug)]
struct Seen {
    connection: usize,
    text: String,
}

impl Seen {
    fn header(&self, name: &str) -> Option<String> {
        self.text.lines().find_map(|line| {
            let (n, v) = line.split_once(':')?;
            n.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
}

/// How the test server challenges.
#[derive(Clone)]
struct Script {
    /// The challenge headers of a request with no answer.
    challenge: &'static str,
    /// A proxy: 407 and Proxy-* headers.
    proxy: bool,
    /// Close each connection after its 401.
    close: bool,
    /// Negotiate in SPNEGO: 0 not understood, 1 answered with a
    /// NegTokenResp (the final one with the server's mechListMIC), 2
    /// answered with a raw CHALLENGE, 3 as 1 with a wrong mechListMIC.
    spnego: u8,
    /// Headers every 401 or 407 has besides the challenge (a proxy's
    /// `Proxy-Connection: Keep-Alive`).
    keep: &'static str,
}

struct TestServer {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
}

/// Whether an NTLM AUTHENTICATE message proves `PASSWORD` for its user
/// against `TYPE2`, as a server checks it.
fn ntlm_valid(message: &[u8]) -> bool {
    let field = |i: usize| ntlm::field(message, 12 + 8 * i).map(<[u8]>::to_vec);
    let (Some(nt), Some(domain), Some(user)) = (field(1), field(2), field(3)) else { return false };
    let text = |b: &[u8]| String::from_utf16_lossy(&b.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>());
    let key = ntlm::ntowf_v2(&ntlm::nt_hash(PASSWORD), &text(&user), &text(&domain));
    let challenge = ntlm::Challenge::parse(&base64_decode(TYPE2).unwrap()).unwrap();
    nt.len() > 16 && ntlm::hmac_md5(&key, &[&challenge.server_challenge, &nt[16..]])[..] == nt[..16]
}

/// Whether SPNEGO's mechListMIC signs the mechTypes with the session
/// key of `message` (an AUTHENTICATE proving `PASSWORD`), as a server
/// checks it; and the server's own mechListMIC.
fn mic_valid(message: &[u8], mic: &[u8]) -> Option<[u8; 16]> {
    let field = |i: usize| ntlm::field(message, 12 + 8 * i).map(<[u8]>::to_vec).unwrap_or_default();
    let text = |b: &[u8]| String::from_utf16_lossy(&b.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>());
    let key = ntlm::ntowf_v2(&ntlm::nt_hash(PASSWORD), &text(&field(3)), &text(&field(2)));
    let nt = field(1);
    if nt.len() < 16 {
        return None;
    }
    let base = ntlm::hmac_md5(&key, &[&nt[..16]]);
    let exported = <[u8; 16]>::try_from(ntlm::rc4(&base, &field(5))).ok()?;
    let flags = u32::from_le_bytes(message[60..64].try_into().unwrap());
    let session = ntlm::Session { flags, exported_session_key: exported };
    (session.client_signature(&spnego::mech_type_list(), 0)[..] == *mic).then(|| session.server_signature(&spnego::mech_type_list(), 0))
}

/// The server's final NegTokenResp: accept-completed and its mechListMIC.
fn accept_completed(mic: &[u8; 16]) -> String {
    let mut token = vec![0xa1, 0x1b, 0x30, 0x19, 0xa0, 0x03, 0x0a, 0x01, 0x00, 0xa3, 0x12, 0x04, 0x10];
    token.extend_from_slice(mic);
    crate::win32::hash::base64(&token)
}

/// The server's answer to one request.
fn respond(script: &Script, request: &str) -> (Vec<u8>, bool) {
    let seen = Seen { connection: 0, text: request.to_string() };
    let (deny, challenge_name) = if script.proxy { ("407 Proxy Authentication Required", "Proxy-Authenticate") } else { ("401 Unauthorized", "WWW-Authenticate") };
    let connect = request.starts_with("CONNECT ");
    let ok = |connect: bool| -> (Vec<u8>, bool) {
        if connect { (b"HTTP/1.1 200 Connection established\r\n\r\n".to_vec(), false) } else { (b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\nwelcome".to_vec(), false) }
    };
    let denied = |extra: String, close: bool| -> (Vec<u8>, bool) {
        let connection = if close { "Connection: close\r\n" } else { "" };
        let keep = script.keep;
        (format!("HTTP/1.1 {deny}\r\n{extra}{keep}{connection}Content-Length: 6\r\n\r\ndenied").into_bytes(), close)
    };
    let Some(answer) = seen.header(if script.proxy { "Proxy-Authorization" } else { "Authorization" }) else {
        return denied(script.challenge.to_string(), script.close);
    };
    let (scheme, token) = answer.split_once(' ').unwrap_or((&answer, ""));
    if scheme == "Negotiate" && script.spnego != 0 && matches!(base64_decode(token).as_deref().and_then(<[u8]>::first), Some(0x60 | 0xa1)) {
        let bytes = base64_decode(token).unwrap_or_default();
        if bytes.first() == Some(&0x60) {
            // The NegTokenInit: its mechToken must be a NEGOTIATE.
            if !bytes.windows(12).any(|w| w == b"NTLMSSP\0\x01\0\0\0") {
                return denied(script.challenge.to_string(), false);
            }
            let reply = if script.spnego == 2 { TYPE2.to_string() } else { crate::win32::hash::base64(&spnego::response_for_tests(&base64_decode(TYPE2).unwrap())) };
            return denied(format!("{challenge_name}: Negotiate {reply}\r\n"), false);
        }
        let Some(response) = spnego::parse_response(&bytes) else { return denied(script.challenge.to_string(), false) };
        let (Some(message), Some(mic)) = (response.token, response.mic) else { return denied(script.challenge.to_string(), false) };
        if let (true, Some(mut server_mic)) = (ntlm_valid(&message), mic_valid(&message, &mic)) {
            if script.spnego == 3 {
                server_mic[15] ^= 0x5a;
            }
            let token = accept_completed(&server_mic);
            return (format!("HTTP/1.1 200 OK\r\nWWW-Authenticate: Negotiate {token}\r\nContent-Length: 7\r\n\r\nwelcome").into_bytes(), false);
        }
        return denied(script.challenge.to_string(), false);
    }
    if scheme == "NTLM" || scheme == "Negotiate" {
        if token.starts_with("TlRMTVNTUAAB") {
            return denied(format!("{challenge_name}: {scheme} {TYPE2}\r\n"), false);
        }
        if ntlm_valid(&base64_decode(token).unwrap_or_default()) {
            return ok(connect);
        }
        return denied(script.challenge.to_string(), false);
    }
    if scheme == "Digest" {
        let parsed = &challenges::parse(&[&answer])[0];
        let p = |n: &str| parsed.param(n).unwrap_or("").to_string();
        let (algorithm, session) = digest::algorithm(parsed.param("algorithm")).unwrap();
        let uri = p("uri");
        let method = request.split(' ').next().unwrap();
        let cnonce = p("cnonce");
        // The name as sent (a backslash in it is not an escape).
        let user = answer.split("username=\"").nth(1).and_then(|rest| rest.split('"').next()).unwrap_or("").to_string();
        let answer = digest::Answer { user: &user, password: PASSWORD, method, uri: &uri, cnonce: &cnonce, nc: 1 };
        let qop = parsed.param("qop");
        if digest::response(algorithm, session, &p("realm"), &p("nonce"), qop, &answer) == p("response") {
            return ok(connect);
        }
        return denied(script.challenge.to_string(), false);
    }
    if scheme == "Basic" && token == crate::win32::hash::base64(format!("Domain\\User:{PASSWORD}").as_bytes()) {
        return ok(connect);
    }
    denied(script.challenge.to_string(), false)
}

fn start(script: Script) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = seen.clone();
    std::thread::spawn(move || {
        for (connection, stream) in listener.incoming().enumerate() {
            let Ok(mut stream) = stream else { break };
            let (script, kept) = (script.clone(), kept.clone());
            std::thread::spawn(move || loop {
                let request = read_request(&mut stream);
                if request.is_empty() {
                    return;
                }
                kept.lock().unwrap().push(Seen { connection, text: request.clone() });
                let (reply, close) = respond(&script, &request);
                let tunnel = request.starts_with("CONNECT ") && reply.starts_with(b"HTTP/1.1 200");
                if stream.write_all(&reply).is_err() || close {
                    return;
                }
                if tunnel {
                    // The tunnelled request: a WebSocket's upgrade.
                    let inner = read_request(&mut stream);
                    kept.lock().unwrap().push(Seen { connection, text: inner });
                    let _ = stream.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n");
                    return;
                }
            });
        }
    });
    TestServer { port, seen }
}

/// `start`'s server over TLS (the tests' certificate for localhost).
fn start_tls(script: Script) -> TestServer {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    let provider = Arc::new(rustls_rustcrypto::provider());
    let certificate = CertificateDer::from(include_bytes!("testdata/server.der").to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(include_bytes!("testdata/server.key.der").to_vec()));
    let config = rustls::ServerConfig::builder_with_provider(provider).with_safe_default_protocol_versions().unwrap().with_no_client_auth().with_single_cert(vec![certificate], key).unwrap();
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = seen.clone();
    std::thread::spawn(move || {
        for (connection, stream) in listener.incoming().enumerate() {
            let Ok(stream) = stream else { break };
            let (script, kept, config) = (script.clone(), kept.clone(), config.clone());
            std::thread::spawn(move || {
                let mut tls = rustls::StreamOwned::new(rustls::ServerConnection::new(config).unwrap(), stream);
                loop {
                    let request = read_request(&mut tls);
                    if request.is_empty() {
                        return;
                    }
                    kept.lock().unwrap().push(Seen { connection, text: request.clone() });
                    let (reply, close) = respond(&script, &request);
                    if tls.write_all(&reply).is_err() || tls.flush().is_err() || close {
                        return;
                    }
                }
            });
        }
    });
    TestServer { port, seen }
}

fn server(challenge: &'static str) -> TestServer {
    start(Script { challenge, proxy: false, close: false, spnego: 0, keep: "" })
}

fn get(server: &TestServer, path: &str) -> client::Request {
    client::Request { verb: "GET".into(), url: HttpUrl::parse(&format!("http://127.0.0.1:{}{path}", server.port)).unwrap(), version: "HTTP/1.1".into(), headers: Headers::default(), body: Vec::new() }
}

fn side(credentials: Option<Credentials>) -> Side {
    Side { credentials, host: "127.0.0.1".into(), local: "otwhost".into(), ..Side::default() }
}

fn options() -> Option<Credentials> {
    Some(Credentials { user: "Domain\\User".into(), password: PASSWORD.into(), scheme: None })
}

fn given(scheme: u32) -> Option<Credentials> {
    Some(Credentials { user: "Domain\\User".into(), password: PASSWORD.into(), scheme: Some(scheme) })
}

fn run(server: &TestServer, request: client::Request, settings: Settings, server_side: &Side, proxy_side: &Side) -> (u16, Vec<Seen>) {
    let response = exchange(request, settings, server_side, proxy_side).unwrap();
    (response.head.status, server.seen.lock().unwrap().clone())
}

fn answers(seen: &[Seen], header: &str) -> Vec<String> {
    seen.iter().map(|s| s.header(header).unwrap_or_default().split(' ').take(2).map(|p| p.chars().take(16).collect::<String>()).collect::<Vec<_>>().join(" ")).collect()
}

#[test]
fn ntlm_takes_three_requests_on_one_connection() {
    // As Windows did with the options set: the bare request, NTLM's
    // first message, its answer, all on one connection.
    let s = server("WWW-Authenticate: NTLM\r\n");
    let (status, seen) = run(&s, get(&s, "/ntlm"), Settings::default(), &side(options()), &side(None));
    assert_eq!(status, 200);
    assert_eq!(answers(&seen, "Authorization"), ["", "NTLM TlRMTVNTUAABAAAA", "NTLM TlRMTVNTUAADAAAA"]);
    assert!(seen.iter().all(|s| s.connection == seen[0].connection), "one connection: {seen:?}");
}

#[test]
fn negotiate_is_answered_with_raw_ntlm() {
    // Measured: with a name and password and no Kerberos, Windows sends
    // NTLM's messages as they are under "Negotiate".
    let s = server("WWW-Authenticate: Negotiate\r\n");
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &side(options()), &side(None));
    assert_eq!(status, 200);
    assert_eq!(answers(&seen, "Authorization"), ["", "Negotiate TlRMTVNTUAABAAAA", "Negotiate TlRMTVNTUAADAAAA"]);
}

#[test]
fn the_scheme_answered_is_the_one_windows_prefers() {
    // Measured: Negotiate over NTLM, NTLM over Digest and Basic, Digest
    // over Basic, whatever their order.
    for (challenge, expected) in [
        ("WWW-Authenticate: Basic realm=\"x\"\r\nWWW-Authenticate: NTLM\r\n", "NTLM"),
        ("WWW-Authenticate: NTLM\r\nWWW-Authenticate: Negotiate\r\n", "Negotiate"),
        ("WWW-Authenticate: Digest realm=\"r\", nonce=\"abc\", qop=\"auth\"\r\nWWW-Authenticate: NTLM\r\n", "NTLM"),
        ("WWW-Authenticate: Basic realm=\"x\"\r\nWWW-Authenticate: Digest realm=\"r\", nonce=\"abc\", qop=\"auth\"\r\n", "Digest"),
        ("WWW-Authenticate: Basic realm=\"x\", NTLM\r\n", "NTLM"),
        ("WWW-Authenticate: Basic realm=\"x\"\r\n", "Basic"),
    ] {
        let s = server(challenge);
        let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &side(options()), &side(None));
        assert_eq!(status, 200, "{challenge}");
        assert!(seen[1].header("Authorization").unwrap().starts_with(&format!("{expected} ")), "{challenge}: {seen:?}");
    }
}

#[test]
fn credentials_given_for_a_scheme_go_at_once() {
    // WinHttpSetCredentials(NTLM): its first message with the request.
    let s = server("WWW-Authenticate: NTLM\r\n");
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &side(given(SCHEME_NTLM)), &side(None));
    assert_eq!(status, 200);
    assert_eq!(answers(&seen, "Authorization"), ["NTLM TlRMTVNTUAABAAAA", "NTLM TlRMTVNTUAADAAAA"]);
    // Basic: its header.
    let s = server("WWW-Authenticate: Basic realm=\"x\"\r\n");
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &side(given(SCHEME_BASIC)), &side(None));
    assert_eq!((status, seen.len()), (200, 1));
    // Digest: from the challenge the request got before.
    let s = server("WWW-Authenticate: Digest realm=\"r\", nonce=\"abc\", qop=\"auth\"\r\n");
    let mut digest_side = side(given(SCHEME_DIGEST));
    digest_side.last_challenges = challenges::parse(&["Digest realm=\"r\", nonce=\"abc\", qop=\"auth\""]);
    let (status, seen) = run(&s, get(&s, "/dir/index.html"), Settings::default(), &digest_side, &side(None));
    assert_eq!((status, seen.len()), (200, 1));
    assert!(seen[0].header("Authorization").unwrap().contains(",uri=\"/dir/index.html\","), "{seen:?}");
}

#[test]
fn digest_answers_md5_and_leaves_sha_256() {
    let s = server("WWW-Authenticate: Digest realm=\"r\", nonce=\"abc\", qop=\"auth\", algorithm=MD5-sess, opaque=\"o\"\r\n");
    let (status, seen) = run(&s, get(&s, "/a?b=1"), Settings::default(), &side(options()), &side(None));
    assert_eq!(status, 200);
    let header = seen[1].header("Authorization").unwrap();
    assert!(header.starts_with("Digest username=\"Domain\\User\",realm=\"r\",nonce=\"abc\",uri=\"/a?b=1\",cnonce=\""), "{header}");
    assert!(header.ends_with(",qop=\"auth\",opaque=\"o\""), "{header}");
    // Measured: a SHA-256 challenge first goes unanswered, the MD5 one
    // behind it too; the program gets the 401.
    let s = server("WWW-Authenticate: Digest realm=\"r\", nonce=\"abc\", qop=\"auth\", algorithm=SHA-256\r\nWWW-Authenticate: Digest realm=\"r\", nonce=\"abc\", qop=\"auth\", algorithm=MD5\r\n");
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &side(options()), &side(None));
    assert_eq!((status, seen.len()), (401, 1));
}

#[test]
fn default_credentials_answer_when_ntlm_is_offered_first() {
    let mut logged_on = side(None);
    logged_on.default_identity = Some(ntlm::Identity::new("Domain\\User", PASSWORD, "otwhost"));
    let s = server("WWW-Authenticate: NTLM\r\n");
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &logged_on, &side(None));
    assert_eq!((status, seen.len()), (200, 3));
    // Measured: Basic named first, no logon by itself.
    let s = server("WWW-Authenticate: Basic realm=\"x\"\r\nWWW-Authenticate: NTLM\r\n");
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &logged_on, &side(None));
    assert_eq!((status, seen.len()), (401, 1));
    // WinHttpSetCredentials with no name: the logged-on user's at once.
    let mut null_name = side(Some(Credentials { user: String::new(), password: String::new(), scheme: Some(SCHEME_NTLM) }));
    null_name.default_identity = logged_on.default_identity.clone();
    let s = server("WWW-Authenticate: NTLM\r\n");
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &null_name, &side(None));
    assert_eq!((status, seen.len()), (200, 2));
}

#[test]
fn nothing_to_answer_with_leaves_the_401() {
    let s = server("WWW-Authenticate: NTLM\r\n");
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &side(None), &side(None));
    assert_eq!((status, seen.len()), (401, 1));
    // A wrong password: the handshake once, then the 401.
    let s = server("WWW-Authenticate: NTLM\r\n");
    let wrong = side(Some(Credentials { user: "Domain\\User".into(), password: "nope".into(), scheme: None }));
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &wrong, &side(None));
    assert_eq!((status, seen.len()), (401, 3));
}

#[test]
fn a_server_closing_after_its_401_gets_the_next_message_on_a_new_connection() {
    let s = start(Script { challenge: "WWW-Authenticate: NTLM\r\n", proxy: false, close: true, spnego: 0, keep: "" });
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &side(options()), &side(None));
    assert_eq!(status, 200);
    assert_ne!(seen[0].connection, seen[1].connection);
    assert_eq!(seen[1].connection, seen[2].connection);
}

fn through(proxy: &TestServer) -> Settings {
    Settings { proxy: Proxy::Named { list: format!("127.0.0.1:{}", proxy.port), bypass: String::new() }, ..Settings::default() }
}

fn proxy_side() -> Side {
    Side { credentials: options(), host: "127.0.0.1".into(), local: "otwhost".into(), ..Side::default() }
}

#[test]
fn a_proxy_gets_ntlm_on_its_connection() {
    let p = start(Script { challenge: "Proxy-Authenticate: NTLM\r\nProxy-Authenticate: Basic realm=\"proxy\"\r\n", proxy: true, close: false, spnego: 0, keep: "" });
    let request = client::Request { verb: "GET".into(), url: HttpUrl::parse("http://example.invalid/p").unwrap(), version: "HTTP/1.1".into(), headers: Headers::default(), body: Vec::new() };
    let (status, seen) = run(&p, request, through(&p), &side(None), &proxy_side());
    assert_eq!(status, 200);
    assert_eq!(answers(&seen, "Proxy-Authorization"), ["", "NTLM TlRMTVNTUAABAAAA", "NTLM TlRMTVNTUAADAAAA"]);
    assert!(seen.iter().all(|s| s.text.starts_with("GET http://example.invalid/p ") && s.connection == seen[0].connection), "{seen:?}");
}

#[test]
fn a_proxy_tunnel_is_asked_for_three_times_on_one_connection() {
    // As Windows did for https: the CONNECT, with NTLM's two messages.
    let p = start(Script { challenge: "Proxy-Authenticate: NTLM\r\n", proxy: true, close: false, spnego: 0, keep: "" });
    let mut request = client::Request { verb: "GET".into(), url: HttpUrl::parse("http://example.invalid:8080/ws").unwrap(), version: "HTTP/1.1".into(), headers: Headers::default(), body: Vec::new() };
    request.headers.set("Upgrade", "websocket");
    request.headers.set("Connection", "Upgrade");
    let (status, seen) = run(&p, request, through(&p), &side(None), &proxy_side());
    assert_eq!(status, 101);
    assert_eq!(seen.len(), 4, "{seen:?}");
    assert!(seen[..3].iter().all(|s| s.text.starts_with("CONNECT example.invalid:8080 ") && s.connection == seen[0].connection), "{seen:?}");
    assert_eq!(answers(&seen[..3], "Proxy-Authorization"), ["", "NTLM TlRMTVNTUAABAAAA", "NTLM TlRMTVNTUAADAAAA"]);
    assert!(seen[3].text.starts_with("GET /ws HTTP/1.1"), "{seen:?}");
}

#[test]
fn wininets_tunnel_keeps_the_proxys_connection_only_when_it_says_keep_alive() {
    // Measured (#1023): WinINet's CONNECT is HTTP/1.0 with its own
    // headers; after a 407 that does not say Keep-Alive it opens a new
    // connection for NTLM's next step, after one that does (either
    // header) it goes on on the same one.
    let wininet = |p: &TestServer| Settings { connect: client::ConnectStyle::WinInet { user_agent: Some("auth1005".into()), no_cache: true }, ..through(p) };
    for (keep, connections) in [("", 3), ("Proxy-Connection: Keep-Alive\r\n", 1), ("Connection: Keep-Alive\r\n", 1)] {
        let p = start(Script { challenge: "Proxy-Authenticate: NTLM\r\n", proxy: true, close: false, spnego: 0, keep });
        let mut request = client::Request { verb: "GET".into(), url: HttpUrl::parse("http://example.invalid:8080/ws").unwrap(), version: "HTTP/1.1".into(), headers: Headers::default(), body: Vec::new() };
        request.headers.set("Upgrade", "websocket");
        request.headers.set("Connection", "Upgrade");
        let (status, seen) = run(&p, request, wininet(&p), &side(None), &proxy_side());
        assert_eq!((status, seen.len()), (101, 4), "{keep:?}: {seen:?}");
        assert_eq!(answers(&seen[..3], "Proxy-Authorization"), ["", "NTLM TlRMTVNTUAABAAAA", "NTLM TlRMTVNTUAADAAAA"]);
        let mut used: Vec<usize> = seen[..3].iter().map(|s| s.connection).collect();
        used.dedup();
        assert_eq!(used.len(), connections, "{keep:?}: {seen:?}");
        assert_eq!(seen[3].connection, seen[2].connection, "the tunnel is the last CONNECT's");
        assert_eq!(seen[0].text, "CONNECT example.invalid:8080 HTTP/1.0\r\nUser-Agent: auth1005\r\nHost: example.invalid:8080\r\nContent-Length: 0\r\nProxy-Connection: Keep-Alive\r\nPragma: no-cache\r\n\r\n");
        assert!(seen[2].text.contains("\r\nPragma: no-cache\r\nProxy-Authorization: NTLM TlRMTVNTUAAD"), "{seen:?}");
    }
}

#[test]
fn base64_decodes_with_and_without_padding() {
    assert_eq!(base64_decode("TlRMTVNTUAAB"), Some(b"NTLMSSP\0\x01".to_vec()));
    assert_eq!(base64_decode("aGk="), Some(b"hi".to_vec()));
    assert_eq!(base64_decode("aGk"), Some(b"hi".to_vec()));
    assert_eq!(base64_decode("a*b"), None);
}

/// The logged-on user's side, to a server (SPNEGO) or a proxy.
fn logged_on() -> Side {
    let mut side = side(None);
    side.default_identity = Some(ntlm::Identity::new("Domain\\User", PASSWORD, "otwhost"));
    side.spnego = true;
    side
}

#[test]
fn negotiate_with_default_credentials_goes_in_spnego() {
    // Measured (#1006): the NegTokenInit with the NEGOTIATE naming the
    // computer and its workgroup, then a NegTokenResp with the
    // AUTHENTICATE and a mechListMIC; the server's final
    // accept-completed is taken.
    let s = start(Script { challenge: "WWW-Authenticate: Negotiate\r\n", proxy: false, close: false, spnego: 1, keep: "" });
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &logged_on(), &side(None));
    assert_eq!((status, seen.len()), (200, 3), "{seen:?}");
    let first = seen[1].header("Authorization").unwrap();
    let expected = spnego::init_token(&ntlm::negotiate_default("OTWHOST", ntlm::WORKGROUP));
    assert_eq!(first, format!("Negotiate {}", crate::win32::hash::base64(&expected)));
    assert!(seen[2].header("Authorization").unwrap().starts_with("Negotiate oYIB"), "{seen:?}");
    assert!(seen.iter().all(|x| x.connection == seen[0].connection), "one connection: {seen:?}");
    // Offered with NTLM behind it, still Negotiate (measured).
    let s = start(Script { challenge: "WWW-Authenticate: Negotiate\r\nWWW-Authenticate: NTLM\r\n", proxy: false, close: false, spnego: 1, keep: "" });
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &logged_on(), &side(None));
    assert_eq!((status, seen.len()), (200, 3), "{seen:?}");
    // To a proxy, raw NTLM under Negotiate, whatever the proxy speaks
    // (measured: WinHTTP and WinINet alike).
    let p = start(Script { challenge: "Proxy-Authenticate: Negotiate\r\n", proxy: true, close: false, spnego: 1, keep: "" });
    let request = client::Request { verb: "GET".into(), url: HttpUrl::parse("http://example.invalid/p").unwrap(), version: "HTTP/1.1".into(), headers: Headers::default(), body: Vec::new() };
    let to_proxy = Side { spnego: false, ..logged_on() };
    let (status, seen) = run(&p, request, through(&p), &side(None), &to_proxy);
    assert_eq!((status, seen.len()), (200, 3), "{seen:?}");
    let expected = format!("Negotiate {}", crate::win32::hash::base64(&ntlm::negotiate_default("OTWHOST", ntlm::WORKGROUP)));
    assert_eq!(seen[1].header("Proxy-Authorization").unwrap(), expected);
}

#[test]
fn winhttp_logs_on_only_when_ntlm_comes_first_wininet_wherever() {
    // Measured: WinHTTP does not log on by itself with Basic named
    // first; WinINet does, with NTLM behind it.
    let s = server("WWW-Authenticate: Basic realm=\"x\"\r\nWWW-Authenticate: NTLM\r\n");
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &logged_on(), &side(None));
    assert_eq!((status, seen.len()), (401, 1));
    let s = server("WWW-Authenticate: Basic realm=\"x\"\r\nWWW-Authenticate: NTLM\r\n");
    let wininet = Side { logon_anywhere: true, ..logged_on() };
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &wininet, &side(None));
    assert_eq!((status, seen.len()), (200, 3));
    assert!(seen[1].header("Authorization").unwrap().starts_with("NTLM TlRMTVNTUAAB"));
    // Basic alone: no logon either way.
    let s = server("WWW-Authenticate: Basic realm=\"x\"\r\n");
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &wininet, &side(None));
    assert_eq!((status, seen.len()), (401, 1));
}

#[test]
fn the_credentials_sent_are_reported() {
    let s = server("WWW-Authenticate: NTLM\r\nWWW-Authenticate: Basic realm=\"x\"\r\n");
    let (response, used) = exchange_used(get(&s, "/"), Settings::default(), &side(options()), &side(None)).unwrap();
    assert_eq!((response.head.status, used), (200, Used { server: Some(SCHEME_NTLM), proxy: None }));
    let s = server("WWW-Authenticate: Basic realm=\"x\"\r\n");
    let (_, used) = exchange_used(get(&s, "/"), Settings::default(), &side(given(SCHEME_BASIC)), &side(None)).unwrap();
    assert_eq!(used.server, Some(SCHEME_BASIC));
    // The logged-on user's are not the program's.
    let s = server("WWW-Authenticate: NTLM\r\n");
    let (response, used) = exchange_used(get(&s, "/"), Settings::default(), &logged_on(), &side(None)).unwrap();
    assert_eq!((response.head.status, used), (200, Used::default()));
}

#[test]
fn the_servers_mechlistmic_right_or_wrong_the_request_goes_on() {
    // Measured (#1024): WinHTTP gives the program the 200 whether the
    // server's final NegTokenResp signs the mechTypes rightly or not.
    for spnego in [1, 3] {
        let s = start(Script { challenge: "WWW-Authenticate: Negotiate\r\n", proxy: false, close: false, spnego, keep: "" });
        let (response, _) = exchange_used(get(&s, "/"), Settings::default(), &logged_on(), &side(None)).unwrap();
        assert_eq!(response.head.status, 200, "spnego {spnego}");
        let token = base64_decode(response.head.headers.get("WWW-Authenticate").unwrap().strip_prefix("Negotiate ").unwrap()).unwrap();
        let reply = spnego::parse_response(&token).unwrap();
        assert_eq!((reply.state, reply.mic.map(|m| m.len())), (Some(spnego::ACCEPT_COMPLETED), Some(16)));
    }
}

/// The value of pair `id` in an AUTHENTICATE header's NTLMv2 blob.
fn blob_pair(header: &str, id: u16) -> Option<Vec<u8>> {
    let token = base64_decode(header.split(' ').nth(1)?)?;
    let message = match spnego::parse_response(&token) {
        Some(response) => response.token?,
        None => token,
    };
    let nt = ntlm::field(&message, 20)?.to_vec();
    ntlm::Challenge { flags: 0, server_challenge: [0; 8], target_info: nt.get(44..)?.to_vec() }.pairs().into_iter().find(|(i, _)| *i == id).map(|(_, v)| v)
}

#[test]
fn over_https_ntlm_binds_the_servers_certificate_and_names_the_host() {
    // Measured (#1024): over https MsvAvChannelBindings is the
    // certificate's tls-server-end-point binding, over http zeros; and
    // MsvAvSingleHost goes in both, before them.
    let single_host = ntlm::single_host_data(0x2000, &[7; 64]);
    let lenient = Settings { lenience: crate::win32::inet::tls::Lenience::from_flags(0x100, 0), ..Settings::default() };
    let bound = ntlm::channel_bindings(include_bytes!("testdata/server.der"));
    for (secure, spnego) in [(true, 0), (true, 1), (false, 0)] {
        let script = Script { challenge: if spnego == 1 { "WWW-Authenticate: Negotiate\r\n" } else { "WWW-Authenticate: NTLM\r\n" }, proxy: false, close: false, spnego, keep: "" };
        let s = if secure { start_tls(script) } else { start(script) };
        let scheme = if secure { "https" } else { "http" };
        let request = client::Request { verb: "GET".into(), url: HttpUrl::parse(&format!("{scheme}://localhost:{}/", s.port)).unwrap(), version: "HTTP/1.1".into(), headers: Headers::default(), body: Vec::new() };
        let me = if spnego == 1 { logged_on() } else { side(options()) };
        let me = Side { single_host: single_host.clone(), ..me };
        let (status, seen) = run(&s, request, lenient.clone(), &me, &side(None));
        assert_eq!((status, seen.len()), (200, 3), "{secure} {spnego}: {seen:?}");
        let answer = seen[2].header("Authorization").unwrap();
        assert_eq!(blob_pair(&answer, 10).unwrap(), if secure { bound.to_vec() } else { vec![0; 16] }, "{secure} {spnego}");
        assert_eq!(blob_pair(&answer, 8).unwrap(), single_host);
    }
    // No MsvAvSingleHost when there is none to send.
    let s = server("WWW-Authenticate: NTLM\r\n");
    let (_, seen) = run(&s, get(&s, "/"), Settings::default(), &side(options()), &side(None));
    assert_eq!(blob_pair(&seen[2].header("Authorization").unwrap(), 8), None);
}

#[test]
fn a_raw_challenge_to_spnego_leaves_the_401() {
    // Measured: WinHTTP does not go on when the NegTokenInit is answered
    // with a raw CHALLENGE; the program gets the 401.
    let s = start(Script { challenge: "WWW-Authenticate: Negotiate\r\n", proxy: false, close: false, spnego: 2, keep: "" });
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &logged_on(), &side(None));
    assert_eq!((status, seen.len()), (401, 2), "{seen:?}");
}

#[test]
fn ntlm_with_default_credentials_names_the_computer_and_a_name_and_password_go_raw() {
    let s = server("WWW-Authenticate: NTLM\r\n");
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &logged_on(), &side(None));
    assert_eq!(status, 200);
    let expected = format!("NTLM {}", crate::win32::hash::base64(&ntlm::negotiate_default("OTWHOST", ntlm::WORKGROUP)));
    assert_eq!(seen[1].header("Authorization").unwrap(), expected);
    // Negotiate with a name and password: raw NTLM, the bare NEGOTIATE
    // (#651), whatever the server speaks.
    let s = start(Script { challenge: "WWW-Authenticate: Negotiate\r\n", proxy: false, close: false, spnego: 1, keep: "" });
    let (status, seen) = run(&s, get(&s, "/"), Settings::default(), &side(options()), &side(None));
    assert_eq!(status, 200);
    assert_eq!(seen[1].header("Authorization").unwrap(), format!("Negotiate {}", crate::win32::hash::base64(&ntlm::negotiate())));
}
