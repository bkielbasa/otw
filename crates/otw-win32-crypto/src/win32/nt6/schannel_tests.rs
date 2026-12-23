//! SChannel's client (#1626) replayed against what Windows answered:
//! `scripts/windows-oracle/schan1626.c` against `openssl s_server` with the
//! certificates of `testdata/schannel1626`, run 51319674979 (Windows Server
//! 2025, rounds 1626 to 1626c), kept as `testdata/schan1626-windows.txt`
//! (64-bit) and `testdata/schan1626-x86-windows.txt` (32-bit). The tests
//! make the probe's calls through OTW against a rustls server in the
//! test's own process with the same certificates and key (and the same
//! protocol, suite and group as each `openssl s_server` the probe met), and
//! print what the probe printed: the lines that do not depend on the
//! server's own record sizes are compared whole.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::{Read, Write};
use std::sync::Arc;

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{CipherSuite, NamedGroup};

use super::super::schannel::{self, attr, buffer};
use super::super::testing::{call, x64, x86, Sparse};
use super::super::wintrust::{layout, F};
use crate::win32::{ApiContext, GuestMemory};

const X64: &str = include_str!("testdata/schan1626-windows.txt");
const X86: &str = include_str!("testdata/schan1626-x86-windows.txt");
const SERVER: &[u8] = include_bytes!("testdata/schannel1626/server.der");
const SERVER_KEY: &[u8] = include_bytes!("testdata/schannel1626/server.key.der");
const CA: &[u8] = include_bytes!("testdata/schannel1626/ca.der");
const RSA: &[u8] = include_bytes!("testdata/schannel1626/rsa.der");
const RSA_KEY: &[u8] = include_bytes!("testdata/schannel1626/rsa.key.der");

/// .NET 8's credential flags: SCH_CRED_MANUAL_CRED_VALIDATION,
/// SCH_CRED_NO_DEFAULT_CREDS, SCH_SEND_AUX_RECORD, SCH_USE_STRONG_CRYPTO.
const NET_FLAGS: u32 = 0x0060_0018;
/// The probe's (and .NET's) ISC_REQ_* flags.
const ISC_NET: u32 = 0xC11C;

/// The lines of the probe's section `name` (`== handshake NAME ...`, or
/// `== NAME`).
fn section(text: &'static str, name: &str) -> Vec<&'static str> {
    let mut lines = text.lines().skip_while(|l| !(l.starts_with("== ") && (l[3..] == *name || l[3..].starts_with(&format!("handshake {name} ")))));
    let mut out: Vec<&str> = lines.next().into_iter().collect();
    out.extend(lines.take_while(|l| !l.starts_with("== ")));
    assert!(!out.is_empty(), "no section {name}");
    out
}

/// The lines of `section` from the one starting with `from` through the
/// one after the one starting with `to`.
fn between(lines: &[&'static str], from: &str, to: &str) -> Vec<String> {
    let start = lines.iter().position(|l| l.starts_with(from)).unwrap_or_else(|| panic!("no {from}"));
    let end = start + lines[start..].iter().position(|l| l.starts_with(to)).unwrap_or_else(|| panic!("no {to}"));
    lines[start..=end + 1].iter().map(|l| l.to_string()).collect()
}

fn wide_string(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// How a test server is made, as the probe's `openssl s_server`s were.
#[derive(Clone, Copy)]
struct Server {
    tls13: bool,
    suite: CipherSuite,
    group: NamedGroup,
    rsa: bool,
    chain: bool,
    alpn: bool,
}

const ECDSA13: Server =
    Server { tls13: true, suite: CipherSuite::TLS13_AES_256_GCM_SHA384, group: NamedGroup::secp256r1, rsa: false, chain: true, alpn: true };
const ECDSA12: Server = Server {
    tls13: false,
    suite: CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
    group: NamedGroup::secp384r1,
    rsa: false,
    chain: true,
    alpn: true,
};

fn server(s: Server) -> rustls::ServerConnection {
    let mut provider = rustls_rustcrypto::provider();
    provider.cipher_suites.retain(|c| c.suite() == s.suite);
    provider.kx_groups.retain(|g| g.name() == s.group);
    let (chain, key) = if s.rsa {
        (vec![CertificateDer::from(RSA.to_vec())], RSA_KEY)
    } else if s.chain {
        (vec![CertificateDer::from(SERVER.to_vec()), CertificateDer::from(CA.to_vec())], SERVER_KEY)
    } else {
        (vec![CertificateDer::from(SERVER.to_vec())], SERVER_KEY)
    };
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.to_vec()));
    let version: &'static rustls::SupportedProtocolVersion = if s.tls13 { &rustls::version::TLS13 } else { &rustls::version::TLS12 };
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[version])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .unwrap();
    if s.alpn {
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    }
    rustls::ServerConnection::new(Arc::new(config)).unwrap()
}

/// Give the server `bytes`; what it sends back (an alert, if it failed).
fn exchange(server: &mut rustls::ServerConnection, bytes: &[u8]) -> Vec<u8> {
    let mut input = bytes;
    while !input.is_empty() {
        if server.read_tls(&mut input).is_err() || server.process_new_packets().is_err() {
            break;
        }
    }
    written(server)
}

fn written(server: &mut rustls::ServerConnection) -> Vec<u8> {
    let mut out = Vec::new();
    while server.wants_write() {
        server.write_tls(&mut out).unwrap();
    }
    out
}

/// The lengths of the records in `bytes`.
fn records(bytes: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 5 <= bytes.len() {
        let length = 5 + (usize::from(bytes[at + 3]) << 8 | usize::from(bytes[at + 4]));
        out.push(length);
        at += length;
    }
    out
}

/// A process making the probe's calls.
struct Probe {
    ctx: ApiContext,
    m: Sparse,
    next: u32,
    credential: u32,
    context: u32,
}

impl Probe {
    fn new(wide: bool) -> Self {
        let (ctx, m) = if wide { x64() } else { x86() };
        let mut probe = Self { ctx, m, next: 0x7000_0000, credential: 0, context: 0 };
        probe.credential = probe.room(16);
        probe.context = probe.room(16);
        probe
    }

    fn wide(&self) -> bool {
        self.m.ptr_size() == 8
    }

    fn put(&mut self, bytes: &[u8]) -> u32 {
        let at = self.next;
        self.m.write_bytes(at, bytes).unwrap();
        self.next += (bytes.len() as u32 + 15) & !15;
        at
    }

    fn room(&mut self, size: usize) -> u32 {
        self.put(&vec![0; size.max(8)])
    }

    fn wide_text(&mut self, text: &str) -> u32 {
        self.put(&super::super::testing::wide(text))
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        call(&self.ctx, &mut self.m, name, args) as u32
    }

    fn bytes(&mut self, at: u32, size: usize) -> Vec<u8> {
        self.m.read_bytes(at, size).unwrap()
    }

    /// A SecBufferDesc of `(type, size, data)` buffers.
    fn desc(&mut self, list: &[(u32, u32, u32)]) -> u32 {
        let (f, size) = layout(&[F::D, F::D, F::P], self.wide());
        let array = self.room(size * list.len());
        for (i, &(kind, cb, data)) in list.iter().enumerate() {
            let at = array + (i * size) as u32;
            self.m.write_u32(at, cb).unwrap();
            self.m.write_u32(at + f[1] as u32, kind).unwrap();
            self.m.write_ptr(at + f[2] as u32, u64::from(data)).unwrap();
        }
        let desc = self.room(size);
        self.m.write_u32(desc, 0).unwrap();
        self.m.write_u32(desc + f[1] as u32, list.len() as u32).unwrap();
        self.m.write_ptr(desc + f[2] as u32, u64::from(array)).unwrap();
        desc
    }

    /// The buffers of a SecBufferDesc: (type, size, data).
    fn read_desc(&mut self, desc: u32) -> Vec<(u32, u32, u32)> {
        let (f, size) = layout(&[F::D, F::D, F::P], self.wide());
        let count = self.m.read_u32(desc + f[1] as u32).unwrap();
        let array = self.m.read_ptr(desc + f[2] as u32).unwrap() as u32;
        (0..count)
            .map(|i| {
                let at = array + i * size as u32;
                (self.m.read_u32(at + f[1] as u32).unwrap(), self.m.read_u32(at).unwrap(), self.m.read_ptr(at + f[2] as u32).unwrap() as u32)
            })
            .collect()
    }

    /// The buffers as the probe printed them (`show_buffers`).
    fn show(&mut self, label: &str, desc: u32, base: Option<u32>) -> String {
        let mut out = format!("  {label}:");
        for (kind, size, data) in self.read_desc(desc) {
            let name = match kind {
                buffer::EMPTY => "EMPTY".to_string(),
                buffer::DATA => "DATA".into(),
                buffer::TOKEN => "TOKEN".into(),
                buffer::EXTRA => "EXTRA".into(),
                buffer::TRAILER => "TRAILER".into(),
                buffer::HEADER => "HEADER".into(),
                buffer::MISSING => "MISSING".into(),
                buffer::ALERT => "ALERT".into(),
                buffer::APPLICATION_PROTOCOLS => "ALPN".into(),
                other => other.to_string(),
            };
            out += &format!(" {name}/{size}");
            match (base, data) {
                (_, 0) => out += "@null",
                (Some(base), data) => out += &format!("@{}", data as i64 - base as i64),
                (None, _) => {}
            }
        }
        out
    }

    /// AcquireCredentialsHandleW with SCH_CREDENTIALS (`sch`) or
    /// SCHANNEL_CRED and `flags`.
    fn acquire(&mut self, sch: bool, flags: u32, usage: u32) -> (u32, u64) {
        let wide = self.wide();
        let data = if sch {
            let (f, size) = layout(&[F::D, F::D, F::D, F::P, F::P, F::D, F::P, F::D, F::D, F::D, F::P], wide);
            let at = self.room(size);
            self.m.write_u32(at, 5).unwrap();
            self.m.write_u32(at + f[8] as u32, flags).unwrap();
            at
        } else {
            let (f, size) = layout(&[F::D, F::D, F::P, F::P, F::D, F::P, F::D, F::P, F::D, F::D, F::D, F::D, F::D, F::D], wide);
            let at = self.room(size);
            self.m.write_u32(at, 4).unwrap();
            self.m.write_u32(at + f[12] as u32, flags).unwrap();
            at
        };
        self.acquire_with("Microsoft Unified Security Protocol Provider", data, usage)
    }

    fn acquire_with(&mut self, package: &str, data: u32, usage: u32) -> (u32, u64) {
        let name = self.wide_text(package);
        let expiry = self.put(&0x1111u64.to_le_bytes());
        let status = self.call(
            "AcquireCredentialsHandleW",
            &[0, u64::from(name), u64::from(usage), 0, u64::from(data), 0, 0, u64::from(self.credential), u64::from(expiry)],
        );
        (status, self.m.read_u64(expiry).unwrap())
    }

    /// InitializeSecurityContextW; (status, attributes, expiry).
    fn initialize(&mut self, first: bool, target: Option<&str>, flags: u32, input: u32, output: u32) -> (u32, u32, u64) {
        let target = target.map_or(0, |t| self.wide_text(t));
        let attributes = self.put(&0x5555u32.to_le_bytes());
        let expiry = self.put(&0x1111u64.to_le_bytes());
        let (old, new) = if first { (0, self.context) } else { (self.context, 0) };
        let status = self.call(
            "InitializeSecurityContextW",
            &[
                u64::from(self.credential),
                u64::from(old),
                u64::from(target),
                u64::from(flags),
                0,
                0,
                u64::from(input),
                0,
                u64::from(new),
                u64::from(output),
                u64::from(attributes),
                u64::from(expiry),
            ],
        );
        (status, self.m.read_u32(attributes).unwrap(), self.m.read_u64(expiry).unwrap())
    }

    /// The output token of a [TOKEN, ALERT] output desc, freed.
    fn token(&mut self, output: u32) -> Vec<u8> {
        let (_, size, data) = self.read_desc(output)[0];
        let token = if data == 0 { Vec::new() } else { self.bytes(data, size as usize) };
        if data != 0 {
            assert_eq!(self.call("FreeContextBuffer", &[u64::from(data)]), 0);
        }
        token
    }

    fn output(&mut self) -> u32 {
        self.desc(&[(buffer::TOKEN, 0, 0), (buffer::ALERT, 0, 0)])
    }

    /// QueryContextAttributesW into a buffer of `size`; (status, bytes).
    fn query(&mut self, attribute: u32, size: usize) -> (u32, Vec<u8>) {
        let out = self.room(size);
        let status = self.call("QueryContextAttributesW", &[u64::from(self.context), u64::from(attribute), u64::from(out)]);
        (status, self.bytes(out, size))
    }

    fn pointer(&self, bytes: &[u8]) -> u32 {
        u32_at(bytes, 0)
    }

    fn name(&mut self, context: u32) -> String {
        let out = self.room(128);
        self.call("CertGetNameStringA", &[u64::from(context), 4, 0, 0, u64::from(out), 128]);
        super::super::read_text(&mut self.m, out, false)
    }

    /// The probe's `show_store` lines for a certificate context.
    fn store_lines(&mut self, context: u32) -> Vec<String> {
        let (f, _) = layout(&[F::D, F::P, F::D, F::P, F::P], self.wide());
        let size = |p: &mut Self, c: u32| p.m.read_u32(c + f[2] as u32).unwrap();
        let store = self.m.read_ptr(context + f[4] as u32).unwrap() as u32;
        let encoding = self.m.read_u32(context).unwrap();
        let name = self.name(context);
        let mut out = vec![format!("    context encoding {encoding} size {} name '{name}' store {}", size(self, context), if store != 0 { "set" } else { "null" })];
        let mut previous = 0;
        let mut count = 0;
        loop {
            let next = self.call("CertEnumCertificatesInStore", &[u64::from(store), u64::from(previous)]);
            if next == 0 {
                break;
            }
            let name = self.name(next);
            out.push(format!("    store[{count}] size {} name '{name}'{}", size(self, next), if next == context { " (the context)" } else { "" }));
            count += 1;
            previous = next;
        }
        out.push(format!("    store holds {count}"));
        out
    }

    /// The probe's `attributes` lines (STREAM_SIZES to CONNECTION_INFO_EX).
    fn attributes(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let status = |out: &mut Vec<String>, name: &str, number: u32, value: u32| out.push(format!("  query {name} ({number}): {value:08X}"));
        let (s, z) = self.query(attr::STREAM_SIZES, 20);
        status(&mut out, "STREAM_SIZES", 4, s);
        out.push(format!("    header {} trailer {} max {} buffers {} block {}", u32_at(&z, 0), u32_at(&z, 4), u32_at(&z, 8), u32_at(&z, 12), u32_at(&z, 16)));
        let (s, c) = self.query(attr::CONNECTION_INFO, 28);
        status(&mut out, "CONNECTION_INFO", 90, s);
        let d = |i: usize| u32_at(&c, 4 * i);
        out.push(format!("    protocol {:08X} cipher {:08X} strength {} hash {:08X} strength {} exch {:08X} strength {}", d(0), d(1), d(2), d(3), d(4), d(5), d(6)));
        let (s, c) = self.query(attr::CIPHER_INFO, 680);
        status(&mut out, "CIPHER_INFO", 100, s);
        let w = |at: usize| wide_string(&c[at..at + 128]);
        out.push(format!(
            "    version {} protocol {:08X} suite {:04X} base {:04X} '{}' cipher '{}' len {} block {} hash '{}' len {} exchange '{}' min {} max {} certificate '{}' keytype {}",
            u32_at(&c, 0), u32_at(&c, 4), u32_at(&c, 8), u32_at(&c, 12), w(16), w(144), u32_at(&c, 272), u32_at(&c, 276), w(280),
            u32_at(&c, 408), w(412), u32_at(&c, 540), u32_at(&c, 544), w(548), u32_at(&c, 676)
        ));
        let (s, a) = self.query(attr::APPLICATION_PROTOCOL, 264);
        status(&mut out, "APPLICATION_PROTOCOL", 35, s);
        let size = a[8] as usize;
        out.push(format!("    status {} ext {} size {} '{}'", u32_at(&a, 0), u32_at(&a, 4), size, String::from_utf8_lossy(&a[9..9 + size])));
        let (s, r) = self.query(attr::REMOTE_CERT_CONTEXT, 8);
        status(&mut out, "REMOTE_CERT_CONTEXT", 83, s);
        let remote = self.pointer(&r);
        out.extend(self.store_lines(remote));
        let (s, r) = self.query(attr::REMOTE_CERT_CONTEXT, 8);
        status(&mut out, "REMOTE_CERT_CONTEXT again", 83, s);
        let again = self.pointer(&r);
        let (f, _) = layout(&[F::D, F::P, F::D, F::P, F::P], self.wide());
        let store_of = |p: &mut Self, c: u32| p.m.read_ptr(c + f[4] as u32).unwrap();
        let same = store_of(self, again) == store_of(self, remote);
        out.push(format!("    again {}, same store {}", if again == remote { "the same context" } else { "another context" }, if same { "yes" } else { "no" }));
        self.call("CertFreeCertificateContext", &[u64::from(again)]);
        self.call("CertFreeCertificateContext", &[u64::from(remote)]);
        let (s, r) = self.query(attr::REMOTE_CERT_CHAIN, 8);
        status(&mut out, "REMOTE_CERT_CHAIN", 103, s);
        let chain = self.pointer(&r);
        out.extend(self.store_lines(chain));
        self.call("CertFreeCertificateContext", &[u64::from(chain)]);
        let local = self.put(&1u64.to_le_bytes());
        let s = self.call("QueryContextAttributesW", &[u64::from(self.context), u64::from(attr::LOCAL_CERT_CONTEXT), u64::from(local)]);
        status(&mut out, "LOCAL_CERT_CONTEXT", 84, s);
        out.push(if self.wide() { format!("    local {:016X}", self.m.read_u64(local).unwrap()) } else { format!("    local {:08X}", self.m.read_u32(local).unwrap()) });
        let (s, l) = self.query(attr::ISSUER_LIST_EX, 16);
        status(&mut out, "ISSUER_LIST_EX", 89, s);
        let list = if self.wide() { u32_at(&l, 8) } else { u32_at(&l, 4) };
        out.push(format!("    issuers {} list {}", u32_at(&l, 0), if list != 0 { "set" } else { "null" }));
        let (s, x) = self.query(attr::CONNECTION_INFO_EX, 404);
        status(&mut out, "CONNECTION_INFO_EX", 110, s);
        out.push(format!(
            "    version {} protocol {:08X} cipher '{}' {} hash '{}' {} exchange '{}' {}",
            u32_at(&x, 0), u32_at(&x, 4), wide_string(&x[8..136]), u32_at(&x, 136), wide_string(&x[140..268]), u32_at(&x, 268), wide_string(&x[272..400]),
            u32_at(&x, 400)
        ));
        out
    }
}

/// A handshake as the probe made it: the first call (with ALPN if
/// `alpn`), the server's flight given 3 bytes, 10 bytes, its first record
/// and 3 bytes, then whole. The probe's lines it can compare whole.
struct Run {
    lines: Vec<String>,
    server: rustls::ServerConnection,
    /// The records the server sent after the client's last token.
    after: Vec<u8>,
    /// The server's first record came apart from the rest of its flight
    /// (rustls's TLS 1.2 server sends the flight as one record), so the
    /// call with it and 3 bytes was made.
    cut_record: bool,
}

/// SEC_APPLICATION_PROTOCOLS offering h2 and http/1.1.
fn alpn_buffer() -> Vec<u8> {
    let list = b"\x02h2\x08http/1.1";
    let mut out = (6 + list.len() as u32).to_le_bytes().to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend((list.len() as u16).to_le_bytes());
    out.extend(list);
    out
}

fn handshake(p: &mut Probe, s: Server, sch: bool, cred_flags: u32, isc_flags: u32, alpn: bool, target: Option<&str>) -> Result<Run, u32> {
    let mut lines = Vec::new();
    let (status, expiry) = p.acquire(sch, cred_flags, 2);
    assert_eq!((status, expiry), (0, schannel::NEVER));
    let mut server = server(s);
    let input = if alpn {
        let bytes = alpn_buffer();
        let at = p.put(&bytes);
        p.desc(&[(buffer::APPLICATION_PROTOCOLS, bytes.len() as u32, at)])
    } else {
        0
    };
    let output = p.output();
    let (status, attrs, expiry) = p.initialize(true, target, isc_flags, input, output);
    lines.push(format!("  ISC 0: {status:08X} attrs {attrs:08X} expiry {expiry:016X}"));
    let hello = p.token(output);
    assert_eq!((hello[0], hello[5]), (22, 1), "a ClientHello");
    // Before the handshake: no attributes.
    assert_eq!(p.query(attr::STREAM_SIZES, 20).0, schannel::SEC_E_INVALID_HANDLE);
    assert_eq!(p.query(attr::REMOTE_CERT_CONTEXT, 8).0, schannel::SEC_E_INVALID_HANDLE);
    let mut flight = exchange(&mut server, &hello);
    let mut step = 1;
    let mut cut_record = false;
    loop {
        let first = records(&flight)[0];
        let cuts: Vec<usize> = match step {
            1 => {
                cut_record = first + 3 < flight.len();
                vec![3, 10, first + 3]
            }
            _ => vec![],
        };
        let mut done = false;
        for given in cuts.iter().copied().filter(|&g| g < flight.len()).chain([flight.len()]) {
            let data = p.put(&flight[..given]);
            let input = p.desc(&[(buffer::TOKEN, given as u32, data), (buffer::EMPTY, 0, 0)]);
            let output = p.output();
            let (status, attrs, expiry) = p.initialize(false, target, isc_flags, input, output);
            lines.push(format!("  ISC {step}: {status:08X} attrs {attrs:08X} expiry {expiry:016X}"));
            lines.push(p.show("in", input, Some(data)));
            let token = p.token(output);
            step += 1;
            match status {
                schannel::SEC_E_INCOMPLETE_MESSAGE => continue,
                schannel::SEC_I_CONTINUE_NEEDED | schannel::SEC_E_OK => {}
                other => return Err(other),
            }
            let extra = p.read_desc(input)[1];
            let left = if extra.0 == buffer::EXTRA { extra.1 as usize } else { 0 };
            let reply = exchange(&mut server, &token);
            flight = [&flight[given - left..], &reply[..]].concat();
            done = status == schannel::SEC_E_OK;
            break;
        }
        if done {
            return Ok(Run { lines, server, after: flight, cut_record });
        }
        assert!(step < 12, "the handshake ends");
    }
}

/// The probe's lines of a handshake that do not depend on the records'
/// sizes: each call's status, attributes and expiry and the buffers of the
/// cut calls (the 3-byte one whole, the others' kinds).
fn compare_handshake(measured: &[&str], run: &Run) {
    let isc = |lines: &[&str]| lines.iter().filter(|l| l.starts_with("  ISC ") && !l.starts_with("  ISC shutdown") && !l.starts_with("  ISC after")).map(|l| l.to_string()).collect::<Vec<_>>();
    let ours: Vec<String> = run.lines.iter().filter(|l| l.starts_with("  ISC ")).cloned().collect();
    let theirs = isc(measured);
    // The first calls (the first, the cuts) and the last.
    let cuts = if run.cut_record { 4 } else { 3 };
    assert_eq!(ours[..cuts], theirs[..cuts]);
    let tail = |l: &String| l.split_once(": ").unwrap().1.to_string();
    assert_eq!(tail(ours.last().unwrap()), tail(theirs.last().unwrap()));
    // In a header: two bytes missing, the second buffer MISSING.
    assert!(run.lines.contains(&"  in: TOKEN/3@0 MISSING/2@null".to_string()), "{:?}", run.lines);
    let shape = |l: &str| l.split(' ').map(|w| w.split('/').next().unwrap().to_string()).collect::<Vec<_>>();
    let in_lines = |lines: Vec<String>| lines.into_iter().filter(|l| l.starts_with("  in: TOKEN")).take(cuts - 1).map(|l| shape(&l)).collect::<Vec<_>>();
    assert_eq!(in_lines(run.lines.clone()), in_lines(measured.iter().map(|l| l.to_string()).collect()));
    // A record and 3 bytes: the 3 bytes left.
    if run.cut_record {
        assert!(run.lines.iter().any(|l| l.starts_with("  in: TOKEN/") && l.ends_with(" EXTRA/3@null")));
    }
}

/// The probe's sections whose server OTW's test server copies, and the
/// calls it made.
struct Case {
    name: &'static str,
    server: Server,
    sch: bool,
    cred_flags: u32,
    isc_flags: u32,
    alpn: bool,
    target: Option<&'static str>,
}

fn cases() -> Vec<Case> {
    let ecdsa13 = ECDSA13;
    let ecdsa12 = ECDSA12;
    let c = |name, server, alpn| Case { name, server, sch: true, cred_flags: NET_FLAGS, isc_flags: ISC_NET, alpn, target: Some("localhost") };
    vec![
        c("net13", ecdsa13, true),
        c("net12", ecdsa12, true),
        c("aes128-13", Server { suite: CipherSuite::TLS13_AES_128_GCM_SHA256, ..ecdsa13 }, false),
        c("aes128-12", Server { suite: CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256, ..ecdsa12 }, false),
        c("p256-12", Server { group: NamedGroup::secp256r1, ..ecdsa12 }, false),
        c("leafonly13", Server { chain: false, ..ecdsa13 }, false),
        c("rsa13", Server { rsa: true, ..ecdsa13 }, false),
        c("rsa12", Server { rsa: true, suite: CipherSuite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384, ..ecdsa12 }, false),
        c("noalpn-server13", Server { alpn: false, ..ecdsa13 }, true),
        Case { target: None, ..c("notarget13", ecdsa13, false) },
        Case { cred_flags: 0x10, isc_flags: ISC_NET | 0x8_0000, ..c("ctxmanual13", ecdsa13, false) },
    ]
}

#[test]
fn handshakes_and_attributes_are_windows_for_each_server() {
    for wide in [true, false] {
        let text = if wide { X64 } else { X86 };
        for case in cases() {
            let mut p = Probe::new(wide);
            let measured = section(text, case.name);
            let run = handshake(&mut p, case.server, case.sch, case.cred_flags, case.isc_flags, case.alpn, case.target)
                .unwrap_or_else(|code| panic!("{}: {code:08X}", case.name));
            compare_handshake(&measured, &run);
            let ours = p.attributes();
            let theirs = between(&measured, "  query STREAM_SIZES", "  query CONNECTION_INFO_EX");
            assert_eq!(ours, theirs, "{} ({})", case.name, if wide { "x64" } else { "x86" });
        }
    }
}

#[test]
fn the_endpoint_binding_is_the_server_certificates_hash() {
    let measured = section(X64, "net13");
    let line = measured.iter().find(|l| l.starts_with("    bindings (85)")).unwrap();
    let bytes = schannel::endpoint_bindings(SERVER);
    let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
    assert_eq!(*line, format!("    bindings ({}): {}", bytes.len(), hex.join(" ")));
    // Asked of a context: SecPkgContext_Bindings, the block freed with
    // FreeContextBuffer.
    for wide in [true, false] {
        let mut p = Probe::new(wide);
        handshake(&mut p, ECDSA13, true, NET_FLAGS, ISC_NET, false, Some("localhost")).unwrap();
        let (status, out) = p.query(attr::ENDPOINT_BINDINGS, 16);
        assert_eq!(status, 0);
        assert_eq!(u32_at(&out, 0), 85);
        let at = if wide { u32_at(&out, 8) } else { u32_at(&out, 4) };
        assert_eq!(p.bytes(at, 85), bytes);
        assert_eq!(p.call("FreeContextBuffer", &[u64::from(at)]), 0);
        // No tls-unique: rustls does not give its Finished message.
        assert_eq!(p.query(attr::UNIQUE_BINDINGS, 16).0, schannel::SEC_E_UNSUPPORTED_FUNCTION);
    }
}

#[test]
fn sizes_session_and_lifespan_are_windows() {
    let mut p = Probe::new(true);
    handshake(&mut p, ECDSA13, true, NET_FLAGS, ISC_NET, false, Some("localhost")).unwrap();
    // SecPkgContext_Sizes as measured for TLS 1.3 (net13's attribute 0).
    let (status, sizes) = p.query(attr::SIZES, 16);
    assert_eq!((status, sizes), (0, [0xF0, 0x3F, 0, 0, 0x10, 0, 0, 0, 0x10, 0, 0, 0, 0x16, 0, 0, 0].to_vec()));
    // The server certificate's validity, 2025 to 2035.
    let (status, life) = p.query(attr::LIFESPAN, 16);
    assert_eq!(status, 0);
    assert_eq!(life, [0x00, 0x40, 0xBA, 0x19, 0xE0, 0x5B, 0xDB, 0x01, 0x00, 0x40, 0x51, 0x26, 0xA1, 0x91, 0xE6, 0x01]);
    assert_eq!(p.query(attr::SESSION_INFO, 40), (0, vec![0; 40]));
    // What Windows does not answer.
    assert_eq!(p.query(7, 16).0, schannel::SEC_E_UNSUPPORTED_FUNCTION);
    let mut p = Probe::new(true);
    handshake(&mut p, ECDSA12, true, NET_FLAGS, ISC_NET, false, Some("localhost")).unwrap();
    assert_eq!(u32_at(&p.query(attr::SIZES, 16).1, 12), 0x1D);
}

/// Encrypt `plain` with the probe's [HEADER, DATA, TRAILER, EMPTY]
/// buffers; (status, buffers line, the record).
fn encrypt(p: &mut Probe, plain: &[u8], header: u32, trailer: u32, count: usize) -> (u32, String, Vec<u8>) {
    let base = p.room(plain.len() + 200);
    p.m.write_bytes(base + header, plain).unwrap();
    let mut list = vec![
        (buffer::HEADER, header, base),
        (buffer::DATA, plain.len() as u32, base + header),
        (buffer::TRAILER, trailer, base + header + plain.len() as u32),
        (buffer::EMPTY, 0, 0),
    ];
    list.truncate(count);
    let desc = p.desc(&list);
    let status = p.call("EncryptMessage", &[u64::from(p.context), 0, u64::from(desc), 0]);
    let line = p.show("buffers", desc, Some(base));
    let total: u32 = p.read_desc(desc).iter().take(3).map(|b| b.1).sum();
    let record = p.bytes(base, total as usize);
    (status, line, record)
}

/// DecryptMessage of `bytes` in [DATA, EMPTY x3]; (status, buffers line,
/// the buffers, where the data went).
fn decrypt(p: &mut Probe, bytes: &[u8]) -> (u32, String, Vec<(u32, u32, u32)>, u32) {
    let base = p.put(bytes);
    let desc = p.desc(&[(buffer::DATA, bytes.len() as u32, base), (buffer::EMPTY, 0, 0), (buffer::EMPTY, 0, 0), (buffer::EMPTY, 0, 0)]);
    let status = p.call("DecryptMessage", &[u64::from(p.context), u64::from(desc), 0, 0]);
    let line = p.show("buffers", desc, Some(base));
    let list = p.read_desc(desc);
    (status, line, list, base)
}

/// The request and the reply as the probe made them, the reply decrypted
/// as a reader does; the lines whose sizes are the records' own are
/// checked by their rule.
fn request_and_reply(tls13: bool) {
    let name = if tls13 { "net13" } else { "net12" };
    let measured = section(X64, name);
    let mut p = Probe::new(true);
    let server_kind = if tls13 { ECDSA13 } else { ECDSA12 };
    let Run { mut server, mut after, .. } = handshake(&mut p, server_kind, true, NET_FLAGS, ISC_NET, true, Some("localhost")).unwrap();
    let (header, trailer) = if tls13 { (5, 44) } else { (13, 16) };
    let (status, line, record) = encrypt(&mut p, b"GET / HTTP/1.0\r\n\r\n", header, trailer, 4);
    assert_eq!(status, 0);
    let expected = measured.iter().skip_while(|l| !l.starts_with("  EncryptMessage request")).nth(1).unwrap();
    assert_eq!(line, *expected);
    after.extend(exchange(&mut server, &record));
    let mut request = Vec::new();
    let _ = server.reader().read_to_end(&mut request);
    assert_eq!(request, b"GET / HTTP/1.0\r\n\r\n");
    server.writer().write_all(b"HTTP/1.0 200 ok\r\nContent-type: text/html\r\n\r\n<HTML><BODY>").unwrap();
    server.send_close_notify();
    after.extend(written(&mut server));
    // Cut in a record's header, then in the record.
    let (status, line, _, _) = decrypt(&mut p, &after[..3]);
    assert_eq!(status, schannel::SEC_E_INCOMPLETE_MESSAGE);
    let missing = if tls13 { 2 } else { 10 };
    assert_eq!(line, format!("  buffers: MISSING/{missing}@0 MISSING/{missing}@null EMPTY/0@null EMPTY/0@null"));
    let first = records(&after)[0];
    let (status, line, _, _) = decrypt(&mut p, &after[..10]);
    assert_eq!(status, schannel::SEC_E_INCOMPLETE_MESSAGE);
    let missing = if tls13 { first - 10 } else { 3 };
    assert_eq!(line, format!("  buffers: MISSING/{missing}@0 MISSING/{missing}@null EMPTY/0@null EMPTY/0@null"));
    let mut plain = Vec::new();
    let mut statuses = Vec::new();
    let mut have = after.clone();
    while !have.is_empty() {
        let (status, line, list, base) = decrypt(&mut p, &have);
        statuses.push(status);
        let given = have.len() as u32;
        let length = records(&have)[0] as u32;
        match status {
            schannel::SEC_E_OK => {
                let size = list[1].1;
                let mut want = format!("  buffers: HEADER/{header}@0 DATA/{size}@{header} TRAILER/{}@{}", given - header - size, header + size);
                want += &if given > length { format!(" EXTRA/{}@{length}", given - length) } else { " EMPTY/0@null".to_string() };
                assert_eq!(line, want);
                plain.extend(p.bytes(list[1].2, size as usize));
                have = have[length as usize..].to_vec();
            }
            schannel::SEC_I_RENEGOTIATE => {
                // A ticket: the whole buffer back, the record marked as a
                // handshake one, for InitializeSecurityContext.
                assert!(tls13);
                assert_eq!(line, format!("  buffers: HEADER/5@0 DATA/0@5 TRAILER/{}@5 EXTRA/{given}@0", given - 5));
                let back = p.bytes(base, given as usize);
                assert_eq!(back[0], 22);
                let data = p.put(&back);
                let input = p.desc(&[(buffer::TOKEN, given, data), (buffer::EMPTY, 0, 0)]);
                let output = p.desc(&[(buffer::TOKEN, 0, 0)]);
                let (status, attrs, _) = p.initialize(false, Some("localhost"), 0x811C, input, output);
                assert_eq!((status, attrs), (0, 0x811C));
                let left = given - length;
                let want = if left > 0 { format!("  in: TOKEN/{given}@0 EXTRA/{left}@null") } else { format!("  in: TOKEN/{given}@0 EMPTY/0@null") };
                assert_eq!(p.show("in", input, Some(data)), want);
                assert_eq!(p.show("out", output, None), "  out: TOKEN/0@null");
                have = back[length as usize..].to_vec();
            }
            schannel::SEC_I_CONTEXT_EXPIRED => {
                // close_notify: the buffers as they were.
                assert_eq!(line, format!("  buffers: DATA/{given}@0 EMPTY/0@null EMPTY/0@null EMPTY/0@null"));
                break;
            }
            other => panic!("DecryptMessage {other:08X}"),
        }
    }
    assert_eq!(plain, b"HTTP/1.0 200 ok\r\nContent-type: text/html\r\n\r\n<HTML><BODY>");
    assert_eq!(*statuses.last().unwrap(), schannel::SEC_I_CONTEXT_EXPIRED);
    // The tickets before the data, as openssl's were (rustls's server may
    // send its two in one record).
    statuses.dedup();
    let mut windows: Vec<u32> = measured
        .iter()
        .filter(|l| l.starts_with("  DecryptMessage"))
        .map(|l| u32::from_str_radix(&l[17..25], 16).unwrap())
        .filter(|&s| s != schannel::SEC_E_INCOMPLETE_MESSAGE)
        .collect();
    windows.dedup();
    assert_eq!(statuses, windows);

    // The encrypt cases, as Windows answered them.
    let cases = measured.iter().skip_while(|l| !l.starts_with("  EncryptMessage short trailer")).copied().collect::<Vec<_>>();
    let status_of = |label: &str| cases.iter().find(|l| l.starts_with(label)).map(|l| u32::from_str_radix(&l[l.len() - 8..], 16).unwrap()).unwrap();
    let ten = b"0123456789";
    let (status, line, _) = encrypt(&mut p, ten, header, trailer - 1, 4);
    assert_eq!(status, status_of("  EncryptMessage short trailer"));
    if status == 0 {
        assert_eq!(line, cases[1]);
    }
    assert_eq!(encrypt(&mut p, ten, header - 1, trailer, 4).0, status_of("  EncryptMessage short header"));
    let (status, line, record) = encrypt(&mut p, ten, header, trailer + 40, 3);
    assert_eq!(status, status_of("  EncryptMessage three buffers"));
    assert_eq!(line, *cases.iter().skip_while(|l| !l.starts_with("  EncryptMessage three")).nth(1).unwrap());
    assert_eq!(records(&record), [record.len()]);
    // An empty message: Windows makes an empty record, OTW none (rustls
    // makes none), a header and a trailer of nothing.
    let (status, line, _) = encrypt(&mut p, b"", header, trailer, 3);
    assert_eq!(status, status_of("  EncryptMessage empty"));
    assert_eq!(line, format!("  buffers: HEADER/0@0 DATA/0@{header} TRAILER/0@{header}"));
    let big = vec![b'x'; 16385];
    assert_eq!(encrypt(&mut p, &big, header, trailer, 4).0, status_of("  EncryptMessage max+1"));
    let base = p.room(64);
    let desc = p.desc(&[(buffer::EMPTY, 0, 0), (buffer::DATA, 10, base), (buffer::TRAILER, trailer, base + 10), (buffer::EMPTY, 0, 0)]);
    assert_eq!(p.call("EncryptMessage", &[u64::from(p.context), 0, u64::from(desc), 0]), status_of("  EncryptMessage no header"));

    // The shutdown: a close_notify token, then nothing more.
    let control = p.put(&1u32.to_le_bytes());
    let input = p.desc(&[(buffer::TOKEN, 4, control)]);
    assert_eq!(p.call("ApplyControlToken", &[u64::from(p.context), u64::from(input)]), 0);
    let output = p.desc(&[(buffer::TOKEN, 0, 0)]);
    let (status, attrs, _) = p.initialize(false, Some("localhost"), ISC_NET, 0, output);
    assert_eq!(format!("  ISC shutdown {status:08X} attrs {attrs:08X}"), *measured.iter().find(|l| l.starts_with("  ISC shutdown")).unwrap());
    let token = p.token(output);
    assert_eq!(records(&token), [token.len()]);
    // TLS 1.3's alert is encrypted as data; TLS 1.2's is an alert record.
    let shown = measured.iter().skip_while(|l| !l.starts_with("  ISC shutdown")).find(|l| l.starts_with("  token ")).unwrap();
    assert!(shown.starts_with(&format!("  token {}: [{} 0303 {}", token.len(), token[0], token.len() - 5)), "{shown}");
    let (status, _, _) = p.initialize(false, Some("localhost"), ISC_NET, 0, output);
    assert_eq!(format!("  ISC after shutdown {status:08X}"), *measured.iter().find(|l| l.starts_with("  ISC after shutdown")).unwrap());
    assert_eq!(encrypt(&mut p, b"x", header, trailer, 4).0, schannel::SEC_I_CONTEXT_EXPIRED);
    assert_eq!(p.call("DeleteSecurityContext", &[u64::from(p.context)]), 0);
    assert_eq!(p.query(attr::STREAM_SIZES, 20).0, schannel::SEC_E_INVALID_HANDLE);
}

#[test]
fn tls13_records_tickets_and_shutdown_are_windows() {
    request_and_reply(true);
}

#[test]
fn tls12_records_and_shutdown_are_windows() {
    request_and_reply(false);
}

#[test]
fn packages_are_windows_tls_ones() {
    for (wide, text) in [(true, X64), (false, X86)] {
        let measured = section(text, "packages");
        let mut p = Probe::new(wide);
        let (f, size) = layout(&[F::D, F::D, F::D, F::P, F::P], wide);
        let line = |p: &mut Probe, at: u32| {
            let caps = p.m.read_u32(at).unwrap();
            let version = p.m.read_u32(at + 4).unwrap();
            let name = p.m.read_ptr(at + f[3] as u32).unwrap() as u32;
            let comment = p.m.read_ptr(at + f[4] as u32).unwrap() as u32;
            format!(
                "package '{}' caps {caps:08X} version {} rpcid {} maxtoken {} comment '{}'",
                super::super::testing::read_wide(&mut p.m, name),
                version & 0xFFFF,
                version >> 16,
                p.m.read_u32(at + 8).unwrap(),
                super::super::testing::read_wide(&mut p.m, comment)
            )
        };
        let count = p.room(4);
        let list = p.room(8);
        assert_eq!(p.call("EnumerateSecurityPackagesW", &[u64::from(count), u64::from(list)]), 0);
        let first = p.m.read_ptr(list).unwrap() as u32;
        let ours: Vec<String> = (0..p.m.read_u32(count).unwrap()).map(|i| line(&mut p, first + i * size as u32)).collect();
        let theirs: Vec<String> = measured.iter().filter(|l| l.starts_with("package '") && l.contains("Schannel Security Package")).take(3).map(|l| l.to_string()).collect();
        assert_eq!(ours, theirs);
        assert_eq!(p.call("FreeContextBuffer", &[u64::from(first)]), 0);
        // QuerySecurityPackageInfoW of each name the probe asked.
        for (i, l) in measured.iter().enumerate().filter(|(_, l)| l.starts_with("QuerySecurityPackageInfoW '")) {
            let name = l.split('\'').nth(1).unwrap();
            let status = u32::from_str_radix(&l[l.len() - 8..], 16).unwrap();
            let asked = p.wide_text(name);
            let out = p.room(8);
            assert_eq!(p.call("QuerySecurityPackageInfoW", &[u64::from(asked), u64::from(out)]), status, "{name}");
            if status == 0 {
                let info = p.m.read_ptr(out).unwrap() as u32;
                assert_eq!(line(&mut p, info), measured[i + 1]);
                p.call("FreeContextBuffer", &[u64::from(info)]);
            }
        }
    }
}

#[test]
fn credentials_are_acquired_as_windows_does() {
    let measured = section(X64, "acquire");
    let status = |label: &str| measured.iter().find(|l| l.starts_with(label)).map(|l| u32::from_str_radix(&l[l.len() - 8..], 16).unwrap()).unwrap();
    for wide in [true, false] {
        let mut p = Probe::new(wide);
        assert_eq!(p.acquire(true, NET_FLAGS, 2), (0, schannel::NEVER));
        assert_eq!(p.call("FreeCredentialsHandle", &[u64::from(p.credential)]), 0);
        assert_eq!(p.call("FreeCredentialsHandle", &[u64::from(p.credential)]), schannel::SEC_E_INVALID_HANDLE);
        assert_eq!(p.acquire(false, NET_FLAGS, 2), (0, schannel::NEVER));
        assert_eq!(p.acquire(true, NET_FLAGS, 1).0, 0);
        assert_eq!(p.acquire_with("Microsoft Unified Security Protocol Provider", 0, 2).0, status("AcquireCredentialsHandleW no data"));
        let bad = p.put(&99u32.to_le_bytes());
        assert_eq!(p.acquire_with("Microsoft Unified Security Protocol Provider", bad, 2).0, status("AcquireCredentialsHandleW version 99"));
        assert_eq!(p.acquire_with("No Such Package", 0, 2).0, status("AcquireCredentialsHandleW unknown package"));
        assert_eq!(p.acquire_with("Default TLS SSP", 0, 2).0, status("AcquireCredentialsHandleW Default TLS SSP"));
    }
}

/// A handshake's first failing status.
fn failure(s: Server, sch: bool, cred_flags: u32, isc_flags: u32) -> u32 {
    let mut p = Probe::new(true);
    match handshake(&mut p, s, sch, cred_flags, isc_flags, false, Some("localhost")) {
        Ok(_) => 0,
        Err(code) => code,
    }
}

fn last_status(name: &str) -> u32 {
    let measured = section(X64, name);
    let line = measured.iter().filter(|l| l.starts_with("  ISC ")).last().unwrap();
    u32::from_str_radix(&line.split_whitespace().nth(2).unwrap()[..8], 16).unwrap()
}

#[test]
fn an_untrusted_chain_fails_unless_the_program_checks_it() {
    // SChannel checks it itself without SCH_CRED_MANUAL_CRED_VALIDATION:
    // the test root is in no store.
    assert_eq!(failure(ECDSA13, true, 0x10, ISC_NET), last_status("auto13"));
    assert_eq!(failure(ECDSA12, true, 0x10, ISC_NET), last_status("auto12"));
    assert_eq!(last_status("auto13"), schannel::SEC_E_UNTRUSTED_ROOT);
}

#[test]
fn what_windows_does_not_offer_ends_the_handshake() {
    // ChaCha20 and X25519 only: the server's handshake_failure.
    let chacha = Server { suite: CipherSuite::TLS13_CHACHA20_POLY1305_SHA256, ..ECDSA13 };
    assert_eq!(failure(chacha, true, NET_FLAGS, ISC_NET), last_status("chacha13"));
    let x25519 = Server { group: NamedGroup::X25519, ..ECDSA13 };
    assert_eq!(failure(x25519, true, NET_FLAGS, ISC_NET), last_status("x25519-13"));
    let x25519 = Server { group: NamedGroup::X25519, ..ECDSA12 };
    assert_eq!(failure(x25519, true, NET_FLAGS, ISC_NET), last_status("x25519-12"));
    // SCHANNEL_CRED offers TLS 1.2 only: a TLS 1.3 server's
    // protocol_version alert.
    assert_eq!(failure(ECDSA13, false, 0x18, ISC_NET), last_status("old13"));
}

#[test]
fn alpn_lists_and_record_lengths_are_read_as_sspi_gives_them() {
    assert_eq!(schannel::alpn_protocols(&alpn_buffer()), [b"h2".to_vec(), b"http/1.1".to_vec()]);
    assert_eq!(schannel::alpn_protocols(&[]), Vec::<Vec<u8>>::new());
    // Other negotiation extensions (NPN, 1) are not ALPN's.
    let mut npn = alpn_buffer();
    npn[4] = 1;
    assert!(schannel::alpn_protocols(&npn).is_empty());
    assert_eq!(schannel::record_length(&[22, 3, 3], 5), Err(2));
    assert_eq!(schannel::record_length(&[23, 3, 3, 0, 10, 1, 2, 3, 4, 5], 5), Err(5));
    assert_eq!(schannel::record_length(&[23, 3, 3, 0, 10, 1, 2, 3, 4, 5], 13), Err(3));
    assert_eq!(schannel::record_length(&[23, 3, 3, 0, 1, 9, 8], 5), Ok(6));
}

#[test]
fn the_remote_certificate_store_holds_the_sent_chain_in_order() {
    let mut p = Probe::new(true);
    let context = schannel::remote_context(&p.ctx, &mut p.m, &[SERVER.to_vec(), CA.to_vec()]);
    assert_eq!(
        p.store_lines(context),
        [
            "    context encoding 1 size 480 name 'localhost' store set",
            "    store[0] size 480 name 'localhost' (the context)",
            "    store[1] size 447 name 'OTW Test TLS CA 1626'",
            "    store holds 2"
        ]
    );
}

/// The whole CERT_CHAIN_PARA (as .NET passes it), CERT_CHAIN_CONTEXT,
/// CERT_SIMPLE_CHAIN, CERT_CHAIN_POLICY_PARA, CERT_CHAIN_POLICY_STATUS and
/// SSL_EXTRA_CERT_CHAIN_POLICY_PARA (`chain_tests`).
const CHAIN_PARA: &[F] = &[F::D, F::Align, F::D, F::Align, F::D, F::P, F::Align, F::Align, F::D, F::Align, F::D, F::P, F::Align, F::D, F::D, F::D, F::P, F::P, F::D];
const CHAIN_CONTEXT: &[F] = &[F::D, F::D, F::D, F::D, F::P, F::D, F::P, F::D, F::D, F::D, F::G];
const SIMPLE_CHAIN: &[F] = &[F::D, F::D, F::D, F::D, F::P, F::P, F::D, F::D];
const POLICY_PARA: &[F] = &[F::D, F::D, F::P];
const POLICY_STATUS: &[F] = &[F::D, F::D, F::D, F::D, F::P];
const SSL_EXTRA_PARA: &[F] = &[F::D, F::D, F::D, F::P];

#[test]
fn the_servers_certificate_context_builds_a_chain_the_ssl_policy_takes() {
    // .NET's SslStream after the handshake: the remote context, a chain
    // built through its store (the CA the server sent), the SSL policy
    // for the host. The test root stands in for one of the machine's.
    let root = include_bytes!("testdata/schannel1626/root.der").to_vec();
    crate::win32::trust::TEST_ROOTS.with(|r| *r.borrow_mut() = vec![root]);
    for wide in [true, false] {
        let mut p = Probe::new(wide);
        handshake(&mut p, ECDSA13, true, NET_FLAGS, ISC_NET, true, Some("localhost")).unwrap();
        let (status, out) = p.query(attr::REMOTE_CERT_CONTEXT, 8);
        assert_eq!(status, 0);
        let context = p.pointer(&out);
        let (f, _) = layout(&[F::D, F::P, F::D, F::P, F::P], wide);
        let store = p.m.read_ptr(context + f[4] as u32).unwrap();
        let (offsets, size) = layout(CHAIN_PARA, wide);
        let para = p.room(size);
        p.m.write_u32(para + offsets[0] as u32, size as u32).unwrap();
        let chain_out = p.room(8);
        let ok = p.call("CertGetCertificateChain", &[0, u64::from(context), 0, store, u64::from(para), 0, 0, u64::from(chain_out)]);
        assert_eq!(ok, 1);
        let chain = p.m.read_ptr(chain_out).unwrap() as u32;
        let (c, _) = layout(CHAIN_CONTEXT, wide);
        // TrustStatus.dwErrorStatus: none.
        assert_eq!(p.m.read_u32(chain + c[1] as u32).unwrap(), 0);
        let chains = p.m.read_ptr(chain + c[4] as u32).unwrap() as u32;
        let simple = p.m.read_ptr(chains).unwrap() as u32;
        let (s, _) = layout(SIMPLE_CHAIN, wide);
        assert_eq!(p.m.read_u32(simple + s[3] as u32).unwrap(), 3, "localhost, the CA, the root");
        for (host, error) in [("localhost", 0), ("wrong.example", 0x800B_010F)] {
            let name = p.wide_text(host);
            let (e, size) = layout(SSL_EXTRA_PARA, wide);
            let extra = p.room(size);
            p.m.write_u32(extra, size as u32).unwrap();
            p.m.write_u32(extra + e[1] as u32, 2).unwrap(); // AUTHTYPE_SERVER
            p.m.write_ptr(extra + e[3] as u32, u64::from(name)).unwrap();
            let (q, size) = layout(POLICY_PARA, wide);
            let policy = p.room(size);
            p.m.write_u32(policy, size as u32).unwrap();
            p.m.write_ptr(policy + q[2] as u32, u64::from(extra)).unwrap();
            let (r, size) = layout(POLICY_STATUS, wide);
            let result = p.room(size);
            p.m.write_u32(result, size as u32).unwrap();
            assert_eq!(p.call("CertVerifyCertificateChainPolicy", &[4, u64::from(chain), u64::from(policy), u64::from(result)]), 1);
            assert_eq!(p.m.read_u32(result + r[1] as u32).unwrap(), error, "{host}");
        }
        p.call("CertFreeCertificateChain", &[u64::from(chain)]);
        p.call("CertFreeCertificateContext", &[u64::from(context)]);
    }
    crate::win32::trust::TEST_ROOTS.with(|r| r.borrow_mut().clear());
}
