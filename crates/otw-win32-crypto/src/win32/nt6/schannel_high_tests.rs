//! A 64-bit program's SecHandles, SCH_CREDENTIALS and TLS_PARAMETERS,
//! package and target names, SecBufferDescs, their buffers and the outs
//! above 4 GiB (#2157): the package cut each to its low half. A TLS 1.2
//! handshake with a rustls server in the test's process, a record each way
//! and the shutdown, the program's memory below 4 GiB and above it: the
//! same statuses and buffers (the records' bytes differ, the handshake's
//! randoms being random), nothing written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::io::{Read, Write};
use std::sync::Arc;

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{CipherSuite, NamedGroup};

use super::super::certstore::high_tests::{both, Twin};
use super::{attr, buffer, SCH_CREDENTIALS, TLS_PARAMETERS};
use crate::win32::GuestMemoryAt;

const SERVER: &[u8] = include_bytes!("testdata/schannel1626/server.der");
const SERVER_KEY: &[u8] = include_bytes!("testdata/schannel1626/server.key.der");
const CA: &[u8] = include_bytes!("testdata/schannel1626/ca.der");
/// .NET 8's credential flags (manual validation among them) and ISC_REQ_*
/// flags (ISC_REQ_ALLOCATE_MEMORY among them).
const NET_FLAGS: u64 = 0x0060_0018;
const ISC_NET: u64 = 0xC11C;
const ALLOCATE: u64 = 0x100;
const SEC_I_CONTINUE_NEEDED: u64 = 0x0009_0312;

fn server() -> rustls::ServerConnection {
    let mut provider = rustls_rustcrypto::provider();
    provider.cipher_suites.retain(|c| c.suite() == CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384);
    provider.kx_groups.retain(|g| g.name() == NamedGroup::secp384r1);
    let chain = vec![CertificateDer::from(SERVER.to_vec()), CertificateDer::from(CA.to_vec())];
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(SERVER_KEY.to_vec()));
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS12])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .unwrap();
    rustls::ServerConnection::new(Arc::new(config)).unwrap()
}

fn written(server: &mut rustls::ServerConnection) -> Vec<u8> {
    let mut out = Vec::new();
    while server.wants_write() {
        server.write_tls(&mut out).unwrap();
    }
    out
}

fn exchange(server: &mut rustls::ServerConnection, bytes: &[u8]) -> Vec<u8> {
    let mut input = bytes;
    while !input.is_empty() {
        if server.read_tls(&mut input).is_err() || server.process_new_packets().is_err() {
            break;
        }
    }
    written(server)
}

fn secur32(t: &mut Twin, name: &str, args: &[u64]) -> u64 {
    t.call("SECUR32.dll", name, args)
}

/// A SecBufferDesc above of `(type, size, data)` buffers, its array above.
fn desc(t: &mut Twin, list: &[(u32, u32, u64)]) -> u64 {
    let array = t.room(16 * list.len());
    for (i, &(kind, size, data)) in list.iter().enumerate() {
        let at = array + 16 * i as u64;
        t.m().write_u32_at(at, size).unwrap();
        t.m().write_u32_at(at + 4, kind).unwrap();
        t.m().write_u64_at(at + 8, data).unwrap();
    }
    t.pointers(&[(list.len() as u64) << 32, array])
}

/// The buffers of a SecBufferDesc: (type, size, data).
fn buffers(t: &mut Twin, desc: u64) -> Vec<(u32, u32, u64)> {
    let (count, array) = (t.u32_at(desc + 4), t.ptr_at(desc + 8));
    (0..u64::from(count)).map(|i| { let at = array + 16 * i; (t.u32_at(at + 4), t.u32_at(at), t.ptr_at(at + 8)) }).collect()
}

fn shown(t: &mut Twin, desc: u64) -> String {
    let list = buffers(t, desc);
    list.iter().map(|&(kind, _, data)| format!("{kind}@{}", t.place(data))).collect::<Vec<_>>().join(" ")
}

/// InitializeSecurityContextW with the SecHandles at `credential` and
/// `context` (none the first time), everything above.
fn initialize(t: &mut Twin, credential: u64, context: u64, first: bool, flags: u64, input: u64, output: u64) -> (u64, u32, u64) {
    let target = t.wide("localhost");
    let (attributes, expiry) = (t.put(&0x5555u32.to_le_bytes()), t.put(&0x1111u64.to_le_bytes()));
    let (old, new) = if first { (0, context) } else { (context, 0) };
    let status = secur32(t, "InitializeSecurityContextW", &[credential, old, target, flags, 0, 0, input, 0, new, output, attributes, expiry]);
    (status, t.u32_at(attributes), t.ptr_at(expiry))
}

#[test]
fn a_tls_session_whose_handles_and_buffers_are_above_4_gib_is_whole() {
    let lines = both(|t| {
        let mut lines = Vec::new();
        // The packages: the count and the list's pointer written whole.
        let (count, list) = (t.put(&[0xEE; 4]), t.put(&[0xEE; 8]));
        let status = secur32(t, "EnumerateSecurityPackagesW", &[count, list]);
        let packages = t.ptr_at(list);
        lines.push(format!("packages {status:#x} {} {}", t.u32_at(count), t.place(packages)));
        assert_eq!(secur32(t, "FreeContextBuffer", &[packages]), 0);
        let (name, info) = (t.wide("Schannel"), t.put(&[0xEE; 8]));
        let status = secur32(t, "QuerySecurityPackageInfoW", &[name, info]);
        let block = t.ptr_at(info);
        lines.push(format!("package-info {status:#x} {}", t.place(block)));
        // Credentials: SCH_CREDENTIALS with a TLS_PARAMETERS above.
        let parameters = t.structure(TLS_PARAMETERS, &[]);
        let credentials = t.structure(SCH_CREDENTIALS, &[(0, 5), (8, NET_FLAGS), (9, 1), (10, parameters)]);
        let package = t.wide("Microsoft Unified Security Protocol Provider");
        let (credential, context, expiry) = (t.room(16), t.room(16), t.room(8));
        let status = secur32(t, "AcquireCredentialsHandleW", &[0, package, 2, 0, credentials, 0, 0, credential, expiry]);
        lines.push(format!("acquire {status:#x} expiry={:#x} mark={:#x}", t.ptr_at(expiry), t.ptr_at(credential + 8)));
        // The ClientHello into the program's own buffer above.
        let mut server = server();
        let hello_at = t.room(4096);
        let output = desc(t, &[(buffer::TOKEN, 4096, hello_at), (buffer::ALERT, 0, 0)]);
        let (status, attributes, _) = initialize(t, credential, context, true, ISC_NET & !ALLOCATE, 0, output);
        let (_, size, data) = buffers(t, output)[0];
        let hello = t.bytes_at(data, size as usize);
        lines.push(format!("isc hello {status:#x} attrs={attributes:#x} {} first={:?}", shown(t, output), &hello[..2]));
        assert_eq!(status, SEC_I_CONTINUE_NEEDED);
        let mut flight = exchange(&mut server, &hello);
        // The server's flights from buffers above; the tokens OTW's.
        for step in 1.. {
            assert!(step < 8, "{lines:?}");
            // Fixed room so a 1-2 byte ECDSA DER padding difference between
            // the two handshakes never shifts subsequent bump offsets.
            let data = t.room(flight.len().max(4096));
            t.m().write_bytes_at(data, &flight).unwrap();
            let input = desc(t, &[(buffer::TOKEN, flight.len() as u32, data), (buffer::EMPTY, 0, 0)]);
            let output = desc(t, &[(buffer::TOKEN, 0, 0), (buffer::ALERT, 0, 0)]);
            let (status, _, _) = initialize(t, credential, context, false, ISC_NET, input, output);
            lines.push(format!("isc {step} {status:#x} in={} out={}", shown(t, input), shown(t, output)));
            let (_, size, token) = buffers(t, output)[0];
            let token = if token == 0 {
                Vec::new()
            } else {
                let bytes = t.bytes_at(token, size as usize);
                assert_eq!(secur32(t, "FreeContextBuffer", &[token]), 0);
                bytes
            };
            match status {
                0 => break,
                SEC_I_CONTINUE_NEEDED => flight = exchange(&mut server, &token),
                other => panic!("{other:#x} {lines:?}"),
            }
        }
        // The stream sizes into a buffer above.
        let sizes = t.room(20);
        let status = secur32(t, "QueryContextAttributesW", &[context, u64::from(attr::STREAM_SIZES), sizes]);
        let (header, trailer) = (t.u32_at(sizes), t.u32_at(sizes + 4));
        lines.push(format!("sizes {status:#x} header={header} trailer={trailer}"));
        // A record to the server: the buffers above.
        let base = t.room(header as usize + 4 + trailer as usize);
        t.m().write_bytes_at(base + u64::from(header), b"ping").unwrap();
        let message = desc(t, &[(buffer::HEADER, header, base), (buffer::DATA, 4, base + u64::from(header)), (buffer::TRAILER, trailer, base + u64::from(header) + 4), (buffer::EMPTY, 0, 0)]);
        let status = secur32(t, "EncryptMessage", &[context, 0, message, 0]);
        let total: u32 = buffers(t, message).iter().take(3).map(|b| b.1).sum();
        let record = t.bytes_at(base, total as usize);
        exchange(&mut server, &record);
        let mut plain = [0; 4];
        server.reader().read_exact(&mut plain).unwrap();
        lines.push(format!("encrypt {status:#x} {} server-read={}", shown(t, message), String::from_utf8_lossy(&plain)));
        // A record from it, decrypted in place above.
        server.writer().write_all(b"pong").unwrap();
        let record = written(&mut server);
        let data = t.room(record.len().max(256));
        t.m().write_bytes_at(data, &record).unwrap();
        let message = desc(t, &[(buffer::DATA, record.len() as u32, data), (buffer::EMPTY, 0, 0), (buffer::EMPTY, 0, 0), (buffer::EMPTY, 0, 0)]);
        let status = secur32(t, "DecryptMessage", &[context, message, 0, 0]);
        let list = buffers(t, message);
        let plain = list.iter().find(|b| b.0 == buffer::DATA).map(|&(_, size, at)| t.bytes_at(at, size as usize)).unwrap_or_default();
        lines.push(format!("decrypt {status:#x} {} {}", shown(t, message), String::from_utf8_lossy(&plain)));
        // The shutdown token from a buffer above, then the handles closed.
        let control = t.put(&1u32.to_le_bytes());
        let token = desc(t, &[(buffer::TOKEN, 4, control)]);
        let status = secur32(t, "ApplyControlToken", &[context, token]);
        lines.push(format!("shutdown {status:#x}"));
        lines.push(format!("delete {:#x} free {:#x}", secur32(t, "DeleteSecurityContext", &[context]), secur32(t, "FreeCredentialsHandle", &[credential])));
        lines.push(format!("again {:#x}", secur32(t, "DeleteSecurityContext", &[context])));
        // A block above is none of the package's: freeing it is nothing.
        let mine = t.base + 0x10;
        lines.push(format!("free-mine {:#x}", secur32(t, "FreeContextBuffer", &[mine])));
        lines
    });
    assert!(lines.iter().any(|l| l.starts_with("encrypt 0x0 ") && l.ends_with("server-read=ping")), "{lines:?}");
    assert!(lines.iter().any(|l| l.starts_with("decrypt 0x0 ") && l.ends_with(" pong")), "{lines:?}");
}
