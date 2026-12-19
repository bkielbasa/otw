//! TLS for WinINet's https: rustls, without std, over any [`Wire`] (a TCP
//! connection, or a tunnel through a proxy), with RustCrypto's pure-Rust
//! primitives (no C or assembly, so it builds for the UEFI kernels too;
//! the x86_64 kernel's target has no SSE, so `baremetal/.cargo/config.toml`
//! makes them use their portable code) and Mozilla's root certificates
//! compiled in (`webpki-roots`, as the App Center has). Certificates in
//! `C:\ProgramData\OTW\ca-certificates.crt` (PEM) are trusted too: a
//! company's own authority, or a test server's. Every program of every
//! user trusts them, so only an elevated process may change that file,
//! as only an administrator may add a root to Windows' machine store
//! (`C:\ProgramData\OTW` is an administrators' folder, `access`, #531).
//! There are no per-user roots.
//!
//! The certificate checks a program turns off (`SECURITY_FLAG_IGNORE_*`,
//! `INTERNET_FLAG_IGNORE_CERT_*`) are turned off one by one: an unknown
//! authority, a name that does not match, a date out of range.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;
use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{UnbufferedClientConnection, WebPkiServerVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::unbuffered::{ConnectionState, EncodeError, EncryptError, UnbufferedStatus};
use rustls::{CertificateError, DigitallySignedStruct, RootCertStore, SignatureScheme};

use super::{errors, Wire};

/// The extra roots' file, on drive C:.
pub const EXTRA_ROOTS: &str = "C:\\ProgramData\\OTW\\ca-certificates.crt";

/// Certificate checks a program turned off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lenience {
    pub unknown_ca: bool,
    pub wrong_name: bool,
    pub bad_date: bool,
}

impl Lenience {
    /// From SECURITY_FLAG_* (INTERNET_OPTION_SECURITY_FLAGS) and
    /// INTERNET_FLAG_* (a request's flags).
    pub fn from_flags(security: u32, request: u32) -> Self {
        Self {
            unknown_ca: security & 0x100 != 0,
            wrong_name: security & 0x1000 != 0 || request & 0x1000 != 0,
            bad_date: security & 0x2000 != 0 || request & 0x2000 != 0,
        }
    }

    fn any(&self) -> bool {
        self.unknown_ca || self.wrong_name || self.bad_date
    }
}

#[derive(Debug)]
struct Clock;

impl rustls::time_provider::TimeProvider for Clock {
    fn current_time(&self) -> Option<UnixTime> {
        let secs = crate::win32::clock::now_secs();
        (secs > 0).then(|| UnixTime::since_unix_epoch(core::time::Duration::from_secs(secs as u64)))
    }
}

/// The certificates in PEM text.
pub fn pem_certificates(text: &str) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut body: Option<String> = None;
    for line in text.lines().map(str::trim) {
        if line == "-----BEGIN CERTIFICATE-----" {
            body = Some(String::new());
        } else if line == "-----END CERTIFICATE-----" {
            if let Some(der) = body.take().and_then(|b| base64_decode(&b)) {
                out.push(der);
            }
        } else if let Some(body) = body.as_mut() {
            body.push_str(line);
        }
    }
    out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::new();
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        bits = (bits << 6) | u32::from(value(c)?);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

/// The roots trusted: Mozilla's, and the extra file's.
pub fn roots() -> RootCertStore {
    let mut store = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let text = crate::win32::crt::host_path(EXTRA_ROOTS.as_bytes()).and_then(|path| std::fs::read(path).ok());
    if let Some(text) = text.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()) {
        for der in pem_certificates(&text) {
            let _ = store.add(CertificateDer::from(der));
        }
    }
    store
}

/// Checks certificates as the web PKI does, but for what the program
/// turned off.
#[derive(Debug)]
struct Lenient {
    inner: Arc<WebPkiServerVerifier>,
    lenience: Lenience,
}

impl ServerCertVerifier for Lenient {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match self.inner.verify_server_cert(end_entity, intermediates, server_name, ocsp, now) {
            Err(rustls::Error::InvalidCertificate(error)) if ignored(&error, self.lenience) => Ok(ServerCertVerified::assertion()),
            other => other,
        }
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

fn ignored(error: &CertificateError, lenience: Lenience) -> bool {
    match error {
        CertificateError::UnknownIssuer => lenience.unknown_ca,
        CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => lenience.wrong_name,
        CertificateError::Expired | CertificateError::ExpiredContext { .. } | CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
            lenience.bad_date
        }
        _ => false,
    }
}

/// The WinINet error for a TLS failure.
pub fn error_code(error: &rustls::Error) -> u32 {
    match error {
        rustls::Error::InvalidCertificate(error) => match error {
            CertificateError::UnknownIssuer | CertificateError::BadSignature => errors::INVALID_CA,
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => errors::SEC_CERT_CN_INVALID,
            CertificateError::Expired | CertificateError::ExpiredContext { .. } | CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                errors::SEC_CERT_DATE_INVALID
            }
            CertificateError::Revoked => errors::SEC_CERT_REVOKED,
            _ => errors::SEC_INVALID_CERT,
        },
        _ => errors::SECURITY_CHANNEL_ERROR,
    }
}

fn config(lenience: Lenience) -> Result<Arc<rustls::ClientConfig>, u32> {
    let provider = Arc::new(rustls_rustcrypto::provider());
    let builder = rustls::ClientConfig::builder_with_details(provider.clone(), Arc::new(Clock))
        .with_safe_default_protocol_versions()
        .map_err(|_| errors::SECURITY_CHANNEL_ERROR)?;
    let roots = Arc::new(roots());
    let config = if lenience.any() {
        let inner = WebPkiServerVerifier::builder_with_provider(roots, provider).build().map_err(|_| errors::SECURITY_CHANNEL_ERROR)?;
        builder.dangerous().with_custom_certificate_verifier(Arc::new(Lenient { inner, lenience })).with_no_client_auth()
    } else {
        builder.with_root_certificates(roots).with_no_client_auth()
    };
    Ok(Arc::new(config))
}

/// A TLS connection over `wire`.
pub struct TlsStream<W: Wire> {
    wire: W,
    conn: UnbufferedClientConnection,
    incoming: Vec<u8>,
    used: usize,
    outgoing: Vec<u8>,
    plain: VecDeque<u8>,
    peer_closed: bool,
}

/// What a turn of the connection is for.
enum Goal<'a> {
    Handshake,
    Send(&'a [u8]),
    Receive,
}

impl<W: Wire> TlsStream<W> {
    /// Make the TLS handshake with `host` over `wire`.
    pub fn connect(wire: W, host: &str, lenience: Lenience) -> Result<Self, u32> {
        let name = ServerName::try_from(host.to_string()).map_err(|_| errors::SEC_CERT_CN_INVALID)?;
        let conn = UnbufferedClientConnection::new(config(lenience)?, name).map_err(|e| error_code(&e))?;
        let mut stream = Self { wire, conn, incoming: vec![0; 16 * 1024 + 512], used: 0, outgoing: Vec::new(), plain: VecDeque::new(), peer_closed: false };
        stream.turn(Goal::Handshake)?;
        Ok(stream)
    }

    /// Run the connection until `goal` is met.
    fn turn(&mut self, goal: Goal<'_>) -> Result<(), u32> {
        let mut sent = false;
        loop {
            let mut need_read = false;
            let mut finished = false;
            let Self { wire, conn, incoming, used, outgoing, plain, peer_closed } = self;
            let UnbufferedStatus { mut discard, state } = conn.process_tls_records(&mut incoming[..*used]);
            match state.map_err(|e| error_code(&e))? {
                ConnectionState::ReadTraffic(mut traffic) => {
                    while let Some(record) = traffic.next_record() {
                        let record = record.map_err(|e| error_code(&e))?;
                        discard += record.discard;
                        plain.extend(record.payload.iter());
                    }
                }
                ConnectionState::EncodeTlsData(mut encode) => {
                    let start = outgoing.len();
                    outgoing.resize(start + 2048, 0);
                    loop {
                        match encode.encode(&mut outgoing[start..]) {
                            Ok(written) => {
                                outgoing.truncate(start + written);
                                break;
                            }
                            Err(EncodeError::InsufficientSize(size)) => outgoing.resize(start + size.required_size, 0),
                            Err(_) => return Err(errors::SECURITY_CHANNEL_ERROR),
                        }
                    }
                }
                ConnectionState::TransmitTlsData(transmit) => {
                    wire.send(outgoing)?;
                    outgoing.clear();
                    transmit.done();
                }
                ConnectionState::BlockedHandshake => need_read = true,
                ConnectionState::WriteTraffic(mut traffic) => match goal {
                    Goal::Handshake => finished = true,
                    Goal::Send(data) if !sent => {
                        for piece in data.chunks(16 * 1024) {
                            let mut buffer = vec![0u8; piece.len() + 256];
                            let written = loop {
                                match traffic.encrypt(piece, &mut buffer) {
                                    Ok(written) => break written,
                                    Err(EncryptError::InsufficientSize(size)) => buffer.resize(size.required_size, 0),
                                    Err(_) => return Err(errors::SECURITY_CHANNEL_ERROR),
                                }
                            };
                            wire.send(&buffer[..written])?;
                        }
                        sent = true;
                        finished = true;
                    }
                    Goal::Send(_) => finished = true,
                    Goal::Receive if !plain.is_empty() || *peer_closed => finished = true,
                    Goal::Receive => need_read = true,
                },
                ConnectionState::PeerClosed | ConnectionState::Closed => {
                    *peer_closed = true;
                    finished = true;
                }
                _ => return Err(errors::SECURITY_CHANNEL_ERROR),
            }
            if discard > 0 {
                incoming.copy_within(discard..*used, 0);
                *used -= discard;
            }
            if matches!(goal, Goal::Receive) && !plain.is_empty() {
                return Ok(());
            }
            if finished {
                return Ok(());
            }
            if need_read {
                if *used == incoming.len() {
                    let grown = incoming.len() * 2;
                    incoming.resize(grown, 0);
                }
                let read = wire.receive(&mut incoming[*used..])?;
                if read == 0 {
                    // The connection ended without a close_notify: the
                    // end of the data for a reader (servers do this);
                    // a handshake cut short.
                    if matches!(goal, Goal::Receive) {
                        *peer_closed = true;
                        return Ok(());
                    }
                    return Err(errors::CONNECTION_RESET);
                }
                *used += read;
            }
        }
    }
}

impl<W: Wire> Wire for TlsStream<W> {
    fn send(&mut self, data: &[u8]) -> Result<(), u32> {
        if data.is_empty() {
            return Ok(());
        }
        self.turn(Goal::Send(data))
    }

    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, u32> {
        if self.plain.is_empty() && !self.peer_closed {
            self.turn(Goal::Receive)?;
        }
        let count = buffer.len().min(self.plain.len());
        for (slot, byte) in buffer.iter_mut().zip(self.plain.drain(..count)) {
            *slot = byte;
        }
        Ok(count)
    }

    fn set_timeout(&mut self, timeout: Option<core::time::Duration>) {
        self.wire.set_timeout(timeout);
    }

    fn server_certificate(&self) -> Option<Vec<u8>> {
        self.conn.peer_certificates()?.first().map(|c| c.as_ref().to_vec())
    }
}

/// Random bytes for the UEFI kernels' TLS (rustls's keys and nonces):
/// the system's source (`nt::fill_random`).
#[cfg(target_os = "uefi")]
fn uefi_random(bytes: &mut [u8]) -> Result<(), getrandom::Error> {
    crate::win32::nt::fill_random(bytes, 0x7153);
    Ok(())
}
#[cfg(target_os = "uefi")]
getrandom::register_custom_getrandom!(uefi_random);

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn only_an_administrator_may_add_a_trusted_root() {
        // #531: a standard user's programs, and an administrator's
        // unelevated ones, may read the extra roots but not write, replace
        // or delete them, so no root every program trusts comes from a
        // place a user may write.
        use crate::win32::security::{access, Decision, FileOp, Sid, Token};
        let none = |_: &str| false;
        let standard = Token::user("Bob", Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\Bob", false);
        let unelevated = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\Alice", false);
        for token in [&standard, &unelevated] {
            assert_eq!(access::file(token, FileOp::Read, EXTRA_ROOTS, &none), Decision::Allow);
            for op in [FileOp::Write, FileOp::Delete] {
                assert_eq!(access::file(token, op, EXTRA_ROOTS, &none), Decision::Deny, "{op:?}");
            }
            assert!(!access::may_change_security(token, &crate::win32::security::object_acl::file(EXTRA_ROOTS).unwrap()));
        }
        let elevated = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\Alice", true);
        assert_eq!(access::file(&elevated, FileOp::Write, EXTRA_ROOTS, &none), Decision::Allow);
    }

    #[test]
    fn pem_certificates_are_read() {
        let text = "junk\n-----BEGIN CERTIFICATE-----\nTWFu\nTWE=\n-----END CERTIFICATE-----\n-----BEGIN CERTIFICATE-----\nAAEC\n-----END CERTIFICATE-----\n";
        assert_eq!(pem_certificates(text), vec![b"ManMa".to_vec(), vec![0, 1, 2]]);
    }

    #[test]
    fn lenience_follows_the_flags_and_maps_errors() {
        let l = Lenience::from_flags(0x100, 0x2000);
        assert!(l.unknown_ca && l.bad_date && !l.wrong_name);
        assert!(ignored(&CertificateError::UnknownIssuer, l));
        assert!(ignored(&CertificateError::Expired, l));
        assert!(!ignored(&CertificateError::NotValidForName, l));
        assert!(!ignored(&CertificateError::Revoked, Lenience { unknown_ca: true, wrong_name: true, bad_date: true }));
        assert_eq!(error_code(&rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer)), errors::INVALID_CA);
        assert_eq!(error_code(&rustls::Error::InvalidCertificate(CertificateError::NotValidForName)), errors::SEC_CERT_CN_INVALID);
        assert_eq!(error_code(&rustls::Error::DecryptError), errors::SECURITY_CHANNEL_ERROR);
        assert!(roots().roots.len() > 100, "Mozilla's roots are there");
    }
}
