//! The system stores CRYPT32 keeps in the registry (#1718), as Windows
//! keeps them (`scripts/windows-oracle/chain1610.c` round r1718): a store of
//! the current user's or the machine's location is the key
//! `Software\Microsoft\SystemCertificates\NAME` of HKEY_CURRENT_USER or
//! HKEY_LOCAL_MACHINE, made with its `Certificates`, `CRLs` and `CTLs`
//! subkeys; each certificate is a subkey of `Certificates` named by its
//! SHA-1 hash (upper-case hex) whose `Blob` (REG_BINARY) is the certificate
//! as a serialized store's element: its SHA-1 hash property, then the
//! certificate, after the key provider's information or the friendly name
//! a program set on it (#1746, round r1746: written again when set; a
//! store opened from the Blob has them). So what a program adds is there for the next store opened,
//! in this process or another, and a certificate an installer writes to
//! the registry itself is in the store too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::registry;

/// CERT_SYSTEM_STORE_CURRENT_USER and _LOCAL_MACHINE (dwFlags' bits 16 to 23).
const CURRENT_USER: u32 = 1;
const LOCAL_MACHINE: u32 = 2;
const REG_BINARY: u32 = 3;
/// CERT_SHA1_HASH_PROP_ID and CERT_CERT_PROP_ID, as a serialized element's ids.
const SHA1_ELEMENT: u32 = 3;
const CERT_ELEMENT: u32 = 0x20;

/// The key of the system store `name` in `location` (CertOpenStore's
/// flags' location), if Windows keeps that location's stores in the
/// registry of the user or the machine.
pub fn key(location: u32, name: &str) -> Option<String> {
    match location {
        CURRENT_USER => Some(format!("HKEY_CURRENT_USER\\Software\\Microsoft\\SystemCertificates\\{name}")),
        LOCAL_MACHINE => Some(format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\SystemCertificates\\{name}")),
        _ => None,
    }
}

/// Whether the store's key is there.
pub fn exists(key: &str) -> bool {
    registry::key_exists(key)
}

/// Make the store's key, as CertOpenStore makes a store it is given the
/// name of.
pub fn create(key: &str) {
    for part in ["Certificates", "CRLs", "CTLs"] {
        registry::create_key(&format!("{key}\\{part}"));
    }
}

/// Remove the store (CERT_STORE_DELETE_FLAG).
pub fn delete(key: &str) {
    registry::delete_key(key);
}

fn certificate_key(key: &str, der: &[u8]) -> String {
    let hash: String = crate::win32::hash::sha1(der).iter().map(|b| format!("{b:02X}")).collect();
    format!("{key}\\Certificates\\{hash}")
}

/// The `Blob` of a certificate: its SHA-1 hash, then itself.
pub fn blob(der: &[u8]) -> Vec<u8> {
    blob_with(der, &[])
}

/// The `Blob` of a certificate with properties: those (newest first, the
/// key provider's information as a serialized store keeps it), its SHA-1
/// hash, then itself (chain1610 round r1746).
pub fn blob_with(der: &[u8], properties: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let sha1 = crate::win32::hash::sha1(der).to_vec();
    let elements = properties.iter().map(|(id, data)| (*id, data.as_slice())).chain([(SHA1_ELEMENT, sha1.as_slice()), (CERT_ELEMENT, der)]);
    for (id, data) in elements {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
    }
    out
}

/// A `Blob`'s elements, in order: (property id, data), the certificate's
/// CERT_CERT_PROP_ID among them.
pub fn elements(blob: &[u8]) -> Vec<(u32, Vec<u8>)> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 12 <= blob.len() {
        let word = |i: usize| u32::from_le_bytes([blob[i], blob[i + 1], blob[i + 2], blob[i + 3]]);
        let (id, size) = (word(at), word(at + 8) as usize);
        let Some(data) = blob.get(at + 12..at + 12 + size) else { break };
        out.push((id, data.to_vec()));
        at += 12 + size;
    }
    out
}

/// The certificate of a `Blob`: its CERT_CERT_PROP_ID element.
pub fn certificate_of(blob: &[u8]) -> Option<Vec<u8>> {
    elements(blob).into_iter().find(|(id, _)| *id == CERT_ELEMENT).map(|(_, data)| data)
}

/// The certificates the store's key holds.
pub fn certificates(key: &str) -> Vec<Vec<u8>> {
    entries(key).into_iter().map(|(der, _)| der).collect()
}

/// The certificates the store's key holds, each with the properties its
/// `Blob` has before it (the SHA-1 hash among them), in order.
pub fn entries(key: &str) -> Vec<(Vec<u8>, Vec<(u32, Vec<u8>)>)> {
    let folder = format!("{key}\\Certificates");
    registry::subkeys(&folder)
        .iter()
        .filter_map(|name| registry::query(&format!("{folder}\\{name}"), "Blob"))
        .filter_map(|(_, blob)| {
            let elements = elements(&blob);
            let der = elements.iter().find(|(id, _)| *id == CERT_ELEMENT)?.1.clone();
            crate::win32::trust::pkcs7::Certificate::parse(&der)?;
            Some((der, elements.into_iter().filter(|(id, _)| *id != CERT_ELEMENT).collect()))
        })
        .collect()
}

/// Keep a certificate added to the store.
pub fn add(key: &str, der: &[u8]) {
    add_with(key, der, &[]);
}

/// Keep a certificate of the store with its properties (`blob_with`).
pub fn add_with(key: &str, der: &[u8], properties: &[(u32, Vec<u8>)]) {
    registry::set(&certificate_key(key, der), "Blob", REG_BINARY, &blob_with(der, properties));
}

/// Let go of a certificate deleted from the store.
pub fn remove(key: &str, der: &[u8]) {
    registry::delete_key(&certificate_key(key, der));
}

/// The roots a program added to the ROOT stores chains end at: the
/// machine's and the current user's (round r1718: trusted at once, by a
/// chain built in this process or another, and no more once deleted).
pub fn added_roots() -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    for location in [LOCAL_MACHINE, CURRENT_USER] {
        for der in key(location, "ROOT").map(|k| certificates(&k)).unwrap_or_default() {
            if !out.contains(&der) {
                out.push(der);
            }
        }
    }
    out
}

/// The certificates a program put in the machine's Disallowed store:
/// distrusted wherever a chain meets them (round r1718).
pub fn disallowed() -> Vec<Vec<u8>> {
    key(LOCAL_MACHINE, "Disallowed").map(|k| certificates(&k)).unwrap_or_default()
}

#[cfg(test)]
#[path = "certreg_tests.rs"]
mod tests;
