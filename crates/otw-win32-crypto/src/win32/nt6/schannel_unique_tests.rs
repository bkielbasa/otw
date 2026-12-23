//! tls-unique worked out from a handshake between a rustls client and
//! server in the test's process, checked against what the server's side
//! knows: for TLS 1.2 the client's Finished record opened with the keys of
//! the server's master secret, for TLS 1.3 the server's Finished checked
//! as its peer checks it (the HMAC of its finished key over the messages
//! before it).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{CipherSuite, DigitallySignedStruct, SignatureScheme};

use super::*;

const SERVER: &[u8] = include_bytes!("testdata/schannel1626/server.der");
const KEY: &[u8] = include_bytes!("testdata/schannel1626/server.key.der");

/// The client takes any certificate (the test's own server's).
#[derive(Debug)]
struct Any(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for Any {
    fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// A handshake over `suite`: what passed and both sides' secrets.
fn handshake(suite: CipherSuite) -> (Transcript, Arc<Secrets>, Arc<Secrets>) {
    let mut provider = rustls_rustcrypto::provider();
    provider.cipher_suites.retain(|c| c.suite() == suite);
    let provider = Arc::new(provider);
    let tls13 = matches!(suite, CipherSuite::TLS13_AES_128_GCM_SHA256 | CipherSuite::TLS13_AES_256_GCM_SHA384);
    let version: &'static rustls::SupportedProtocolVersion = if tls13 { &rustls::version::TLS13 } else { &rustls::version::TLS12 };
    let client_secrets = Arc::new(Secrets::default());
    let server_secrets = Arc::new(Secrets::default());
    let mut client_config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[version])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Any(provider.clone())))
        .with_no_client_auth();
    client_config.key_log = client_secrets.clone();
    let mut server_config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[version])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(SERVER.to_vec())], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(KEY.to_vec())))
        .unwrap();
    server_config.key_log = server_secrets.clone();
    let mut client = rustls::ClientConnection::new(Arc::new(client_config), ServerName::try_from("localhost").unwrap()).unwrap();
    let mut server = rustls::ServerConnection::new(Arc::new(server_config)).unwrap();
    let mut transcript = Transcript::default();
    for _ in 0..10 {
        if !client.is_handshaking() && !server.is_handshaking() {
            break;
        }
        let mut bytes = Vec::new();
        while client.wants_write() {
            client.write_tls(&mut bytes).unwrap();
        }
        transcript.client(&bytes);
        server.read_tls(&mut &bytes[..]).unwrap();
        server.process_new_packets().unwrap();
        let mut bytes = Vec::new();
        while server.wants_write() {
            server.write_tls(&mut bytes).unwrap();
        }
        transcript.server(&bytes);
        client.read_tls(&mut &bytes[..]).unwrap();
        client.process_new_packets().unwrap();
    }
    assert!(!client.is_handshaking() && !server.is_handshaking());
    (transcript, client_secrets, server_secrets)
}

/// The handshake bytes of the first plaintext record each way: the
/// ClientHello and the ServerHello.
fn hellos(transcript: &Transcript) -> (Vec<u8>, Vec<u8>) {
    let first = |server: bool| transcript.records.iter().find(|(s, r)| *s == server && r[0] == 22).unwrap().1[5..].to_vec();
    (first(false), first(true))
}

fn tls12(suite: CipherSuite, sha384: bool, aes256: bool) {
    let (transcript, client, server) = handshake(suite);
    let s = Suite { sha384, aes256 };
    let unique = tls_unique(&transcript, &client, false, s).unwrap();
    assert_eq!(unique.len(), 12);
    // The client's Finished as the server read it: the client's record
    // after its ChangeCipherSpec, opened with the key block of the
    // server's master secret.
    let master = server.get("CLIENT_RANDOM").unwrap();
    let (hello, server_hello) = hellos(&transcript);
    let randoms = [&server_hello[6..38], &hello[6..38]].concat();
    let length = if aes256 { 32 } else { 16 };
    let block = prf(sha384, &master, b"key expansion", &randoms, 2 * length + 8);
    let (key, salt) = (&block[..length], &block[2 * length..2 * length + 4]);
    let client_records: Vec<&Vec<u8>> = transcript.records.iter().filter(|(s, _)| !*s).map(|(_, r)| r).collect();
    let ccs = client_records.iter().position(|r| r[0] == 20).unwrap();
    let record = client_records[ccs + 1];
    let nonce = [salt, &record[5..13]].concat();
    let aad = [&[0u8; 8][..], &[22, 3, 3, 0, 16]].concat();
    let plain = open(aes256, key, &nonce, &aad, &record[13..]).expect("the client's Finished opens");
    assert_eq!(plain[..4], [20, 0, 0, 12]);
    assert_eq!(plain[4..], unique[..]);
}

fn tls13(suite: CipherSuite, sha384: bool, aes256: bool) {
    let (transcript, client, server) = handshake(suite);
    let s = Suite { sha384, aes256 };
    let unique = tls_unique(&transcript, &client, true, s).unwrap();
    assert_eq!(unique.len(), if sha384 { 48 } else { 32 });
    // The server's Finished as its peer checks it.
    let secret = server.get("SERVER_HANDSHAKE_TRAFFIC_SECRET").unwrap();
    assert_eq!(client.get("SERVER_HANDSHAKE_TRAFFIC_SECRET").unwrap(), secret);
    let messages = server_messages(&transcript, s, &secret);
    let at = messages.windows(4).position(|w| w == [20, 0, 0, unique.len() as u8]).unwrap();
    assert_eq!(messages[at + 4..at + 4 + unique.len()], unique[..]);
    let (hello, server_hello) = hellos(&transcript);
    let digest = hash(sha384, &[&hello[..], &server_hello, &messages[..at]].concat());
    let key = expand_label(sha384, &secret, "finished", if sha384 { 48 } else { 32 });
    assert_eq!(hmac(sha384, &key, &[&digest]), unique);
}

#[test]
fn tls12s_tls_unique_is_the_clients_finished() {
    tls12(CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384, true, true);
    tls12(CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256, false, false);
}

#[test]
fn tls13s_tls_unique_is_the_servers_finished() {
    tls13(CipherSuite::TLS13_AES_256_GCM_SHA384, true, true);
    tls13(CipherSuite::TLS13_AES_128_GCM_SHA256, false, false);
}

#[test]
fn records_are_kept_whole_each_way() {
    let mut t = Transcript::default();
    t.client(&[22, 3, 1, 0, 2, 1, 2, 20, 3, 3, 0, 1, 1]);
    t.server(&[22, 3, 3, 0, 1, 9]);
    assert_eq!(t.records, [(false, vec![22, 3, 1, 0, 2, 1, 2]), (false, vec![20, 3, 3, 0, 1, 1]), (true, vec![22, 3, 3, 0, 1, 9])]);
    // Before each side's ChangeCipherSpec only.
    t.client(&[22, 3, 3, 0, 1, 7]);
    assert_eq!(plaintext_messages(&t), [1, 2, 9]);
}

#[test]
fn hkdf_expand_label_is_rfc_8448s() {
    // RFC 8448 section 3: the server's handshake traffic secret and the
    // key and iv expanded from it (TLS_AES_128_GCM_SHA256).
    let unhex = |s: &str| (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect::<Vec<u8>>();
    let secret = unhex("b67b7d690cc16c4e75e54213cb2d37b4e9c912bcded9105d42befd59d391ad38");
    assert_eq!(expand_label(false, &secret, "key", 16), unhex("3fce516009c21727d0f2e4e86ee403bc"));
    assert_eq!(expand_label(false, &secret, "iv", 12), unhex("5d313eb2671276ee13000b30"));
}
