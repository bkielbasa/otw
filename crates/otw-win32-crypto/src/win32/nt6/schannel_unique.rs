//! tls-unique (RFC 5929) for SChannel's SECPKG_ATTR_UNIQUE_BINDINGS
//! (#1654): the first Finished message of the handshake, as measured on
//! Windows (`scripts/windows-oracle/schan1626.c` round 1654 against
//! `openssl s_server -msg`): the client's for TLS 1.2, the server's for
//! TLS 1.3, its verify_data after "tls-unique:".
//!
//! rustls gives neither message, so it is worked out from what passed: the
//! handshake's records in both directions (kept until the handshake ends)
//! and the secrets rustls logs (its `KeyLog`). TLS 1.2: the PRF of the
//! master secret over the hash of the handshake messages before the
//! client's Finished. TLS 1.3: the server's handshake records decrypted
//! with its handshake traffic secret, the Finished among them read.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::Mutex;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256, Sha384};

/// The secrets a connection's rustls logs, by label.
#[derive(Debug, Default)]
pub struct Secrets(Mutex<Vec<(String, Vec<u8>)>>);

impl Secrets {
    pub fn get(&self, label: &str) -> Option<Vec<u8>> {
        let list = self.0.lock().ok()?;
        list.iter().rev().find(|(l, _)| l == label).map(|(_, s)| s.clone())
    }
}

impl rustls::KeyLog for Secrets {
    fn log(&self, label: &str, _client_random: &[u8], secret: &[u8]) {
        if let Ok(mut list) = self.0.lock() {
            list.push((label.to_string(), secret.to_vec()));
        }
    }

    fn will_log(&self, label: &str) -> bool {
        matches!(label, "CLIENT_RANDOM" | "SERVER_HANDSHAKE_TRAFFIC_SECRET")
    }
}

/// The handshake's records in the order they passed.
#[derive(Debug, Default)]
pub struct Transcript {
    /// (from the server, the record).
    records: Vec<(bool, Vec<u8>)>,
}

impl Transcript {
    /// Whole records the client sent (any number).
    pub fn client(&mut self, bytes: &[u8]) {
        self.add(false, bytes);
    }

    /// Whole records the server sent.
    pub fn server(&mut self, bytes: &[u8]) {
        self.add(true, bytes);
    }

    fn add(&mut self, server: bool, mut bytes: &[u8]) {
        while bytes.len() >= 5 {
            let length = (5 + (usize::from(bytes[3]) << 8 | usize::from(bytes[4]))).min(bytes.len());
            self.records.push((server, bytes[..length].to_vec()));
            bytes = &bytes[length..];
        }
    }
}

/// A suite's hash (SHA-384 or SHA-256) and AES key size.
#[derive(Clone, Copy, Debug)]
pub struct Suite {
    pub sha384: bool,
    pub aes256: bool,
}

fn hash(sha384: bool, data: &[u8]) -> Vec<u8> {
    if sha384 {
        Sha384::digest(data).to_vec()
    } else {
        Sha256::digest(data).to_vec()
    }
}

fn hmac(sha384: bool, key: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    if sha384 {
        let mut mac = <Hmac<Sha384> as Mac>::new_from_slice(key).expect("any key length");
        parts.iter().for_each(|p| mac.update(p));
        mac.finalize().into_bytes().to_vec()
    } else {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).expect("any key length");
        parts.iter().for_each(|p| mac.update(p));
        mac.finalize().into_bytes().to_vec()
    }
}

/// TLS 1.2's PRF (RFC 5246 section 5): P_hash of `secret` over `label`
/// and `seed`, `length` bytes.
pub fn prf(sha384: bool, secret: &[u8], label: &[u8], seed: &[u8], length: usize) -> Vec<u8> {
    let seed = [label, seed].concat();
    let mut a = hmac(sha384, secret, &[&seed]);
    let mut out = Vec::new();
    while out.len() < length {
        out.extend(hmac(sha384, secret, &[&a, &seed]));
        a = hmac(sha384, secret, &[&a]);
    }
    out.truncate(length);
    out
}

/// TLS 1.3's HKDF-Expand-Label (RFC 8446 section 7.1) with an empty
/// context.
pub fn expand_label(sha384: bool, secret: &[u8], label: &str, length: usize) -> Vec<u8> {
    let full = format!("tls13 {label}");
    let mut info = (length as u16).to_be_bytes().to_vec();
    info.push(full.len() as u8);
    info.extend(full.as_bytes());
    info.push(0);
    let mut out = Vec::new();
    let mut previous: Vec<u8> = Vec::new();
    let mut counter = 1u8;
    while out.len() < length {
        previous = hmac(sha384, secret, &[&previous, &info, &[counter]]);
        out.extend(&previous);
        counter += 1;
    }
    out.truncate(length);
    out
}

/// AES-GCM open of `sealed` (ciphertext and tag).
fn open(aes256: bool, key: &[u8], nonce: &[u8], aad: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    let nonce = aes_gcm::Nonce::from_slice(nonce);
    let payload = Payload { msg: sealed, aad };
    if aes256 {
        aes_gcm::Aes256Gcm::new_from_slice(key).ok()?.decrypt(nonce, payload).ok()
    } else {
        aes_gcm::Aes128Gcm::new_from_slice(key).ok()?.decrypt(nonce, payload).ok()
    }
}

/// The handshake messages' bytes in the plaintext handshake records
/// (TLS 1.2), each direction's up to its ChangeCipherSpec.
fn plaintext_messages(transcript: &Transcript) -> Vec<u8> {
    let mut encrypted = [false, false];
    let mut out = Vec::new();
    for (server, record) in &transcript.records {
        let side = usize::from(*server);
        match record[0] {
            20 => encrypted[side] = true,
            22 if !encrypted[side] => out.extend(&record[5..]),
            _ => {}
        }
    }
    out
}

/// TLS 1.3: the server's handshake messages, its encrypted records
/// opened with `secret` (its handshake traffic secret), up to the first
/// one that does not open with it (one under the application keys).
pub fn server_messages(transcript: &Transcript, suite: Suite, secret: &[u8]) -> Vec<u8> {
    let key = expand_label(suite.sha384, secret, "key", if suite.aes256 { 32 } else { 16 });
    let iv = expand_label(suite.sha384, secret, "iv", 12);
    let mut out = Vec::new();
    let mut sequence = 0u64;
    for (_, record) in transcript.records.iter().filter(|(server, r)| *server && r[0] == 23) {
        let mut nonce = iv.clone();
        for (n, s) in nonce[4..].iter_mut().zip(sequence.to_be_bytes()) {
            *n ^= s;
        }
        sequence += 1;
        let Some(mut plain) = open(suite.aes256, &key, &nonce, &record[..5], &record[5..]) else { break };
        while plain.last() == Some(&0) {
            plain.pop();
        }
        if plain.pop() == Some(22) {
            out.extend(plain);
        }
    }
    out
}

/// The body of the first Finished message (type 20) in `messages`.
fn finished(messages: &[u8]) -> Option<Vec<u8>> {
    let mut at = 0;
    while at + 4 <= messages.len() {
        let length = (usize::from(messages[at + 1]) << 16) | (usize::from(messages[at + 2]) << 8) | usize::from(messages[at + 3]);
        let body = messages.get(at + 4..at + 4 + length)?;
        if messages[at] == 20 {
            return Some(body.to_vec());
        }
        at += 4 + length;
    }
    None
}

/// tls-unique of a finished handshake.
pub fn tls_unique(transcript: &Transcript, secrets: &Secrets, tls13: bool, suite: Suite) -> Option<Vec<u8>> {
    if tls13 {
        let secret = secrets.get("SERVER_HANDSHAKE_TRAFFIC_SECRET")?;
        finished(&server_messages(transcript, suite, &secret))
    } else {
        // A full handshake (OTW's contexts resume no session): the
        // client's Finished is the first.
        let master = secrets.get("CLIENT_RANDOM")?;
        let digest = hash(suite.sha384, &plaintext_messages(transcript));
        Some(prf(suite.sha384, &master, b"client finished", &digest, 12))
    }
}

#[cfg(test)]
#[path = "schannel_unique_tests.rs"]
mod tests;
