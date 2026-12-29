//! PKCS #12 files (RFC 7292, #2634): certificates with their private keys,
//! encrypted with a password, as PFXImportCertStore reads them. The file is
//! a SEQUENCE of its version, the "authenticated safe" (parts of PKCS #7
//! data or encrypted data, each holding bags) and a MAC over it made from
//! the password. Read here: the certificates with their friendly names,
//! encrypted with the PKCS #12 schemes (3DES, RC2, RC4 with SHA-1) or
//! PBES2 (PBKDF2 with HMAC-SHA1 or SHA-2; AES-CBC, 3DES), and which of
//! them have a private key in the file. The keys themselves are not
//! decrypted: OTW has nowhere to keep one (#1762).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::der::{self, Reader, Tlv};
use super::pkcs7::oids;
use crate::win32::cng_cipher::{cbc, Block, Des, Rc2, Rc4};
use crate::win32::cng_kdf::{pbkdf2, HashAlg, Hmac};

/// pkcs7-encryptedData.
const ENCRYPTED_DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x06];
/// pkcs-12PbeIds, 1.2.840.113549.1.12.1: the scheme's number follows.
const PBE: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x01];
/// The bag types, 1.2.840.113549.1.12.10.1: the bag's number follows.
const BAG: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x0A, 0x01];
const KEY_BAG: u8 = 1;
const SHROUDED_KEY_BAG: u8 = 2;
const CERTIFICATE_BAG: u8 = 3;
const PBES2: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x05, 0x0D];
const PBKDF2: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x05, 0x0C];
/// digestAlgorithm, 1.2.840.113549.2: hmacWithSHA1 is 7, SHA-256 9,
/// SHA-384 10, SHA-512 11.
const HMAC: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x02];
const DES_EDE3_CBC: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x03, 0x07];
/// aes, 2.16.840.1.101.3.4.1: CBC is 2, 22 and 42 for 128, 192, 256 bits.
const AES: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01];
/// x509Certificate of a certificate bag.
const X509_CERTIFICATE: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x16, 0x01];
const FRIENDLY_NAME: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x14];
const LOCAL_KEY_ID: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x15];

/// More rounds than any program makes a file with: a file asking for more
/// is refused rather than hashed for minutes.
const MOST_ROUNDS: u64 = 10_000_000;

/// What the bytes derived from the password are for (RFC 7292, B.3).
const KEY: u8 = 1;
const IV: u8 = 2;
const MAC: u8 = 3;

/// Why a file is not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// It is no PKCS #12 file of version 3, or a part of it does not decode.
    Decode,
    /// The MAC is not one the password makes (or of a hash not known).
    Mac,
    /// A part does not decrypt with the password, or its cipher is not
    /// known.
    Decrypt,
    /// What it holds as a certificate is none.
    Certificate,
}

/// A file taken apart, nothing decrypted.
#[derive(Clone, Copy, Debug)]
pub struct Pfx<'a> {
    version: &'a [u8],
    kind: &'a [u8],
    /// The authenticated safe: what the MAC is over.
    safe: &'a [u8],
    mac: Option<MacData<'a>>,
}

#[derive(Clone, Copy, Debug)]
struct MacData<'a> {
    algorithm: &'a [u8],
    digest: &'a [u8],
    salt: &'a [u8],
    rounds: u64,
}

/// A certificate of the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Certificate {
    pub der: Vec<u8>,
    /// Its friendly name, UTF-16.
    pub name: Option<Vec<u16>>,
    /// The file has a private key for it (one of the same identifier).
    pub has_key: bool,
}

/// A bag of a decrypted part.
#[derive(Clone, Debug)]
struct Bag {
    number: u8,
    value: Vec<u8>,
    name: Option<Vec<u16>>,
    key_id: Option<Vec<u8>>,
}

/// A DER INTEGER that is a count.
fn number(value: &[u8]) -> Option<u64> {
    if value.is_empty() || value[0] & 0x80 != 0 {
        return None;
    }
    value.iter().try_fold(0u64, |n, &b| n.checked_mul(256).map(|n| n | u64::from(b)))
}

fn rounds(count: Option<Tlv<'_>>) -> Option<u64> {
    number(count?.value).filter(|n| (1..=MOST_ROUNDS).contains(n))
}

/// A ContentInfo: its type and its `[0]` content.
fn content_info<'a>(info: &Tlv<'a>) -> Option<(&'a [u8], Tlv<'a>)> {
    let mut parts = info.children();
    let kind = parts.next(der::OID)?.value;
    Some((kind, parts.next(der::context(0))?.children().next_any()?))
}

/// An AlgorithmIdentifier: its OID and its parameters.
fn algorithm<'a>(identifier: &Tlv<'a>) -> Option<(&'a [u8], Option<Tlv<'a>>)> {
    let mut parts = identifier.children();
    Some((parts.next(der::OID)?.value, parts.next_any()))
}

/// The SEQUENCE `bytes` start with.
fn sequence(bytes: &[u8]) -> Option<Tlv<'_>> {
    der::parse(bytes).filter(|t| t.tag == der::SEQUENCE)
}

/// `bytes` taken apart, whatever follows them; None when they are not laid
/// out as a PKCS #12 file.
pub fn parse(bytes: &[u8]) -> Option<Pfx<'_>> {
    let mut parts = sequence(bytes)?.children();
    let version = parts.next(der::INTEGER)?.value;
    let (kind, content) = content_info(&parts.next(der::SEQUENCE)?)?;
    let mac = if parts.is_empty() {
        None
    } else {
        let mut mac = parts.next(der::SEQUENCE)?.children();
        let mut digest = mac.next(der::SEQUENCE)?.children();
        let (algorithm, _) = algorithm(&digest.next(der::SEQUENCE)?)?;
        let digest = digest.next(der::OCTET_STRING)?.value;
        let salt = mac.next(der::OCTET_STRING)?.value;
        let rounds = if mac.is_empty() { 1 } else { number(mac.next(der::INTEGER)?.value)? };
        Some(MacData { algorithm, digest, salt, rounds })
    };
    Some(Pfx { version, kind, safe: content.value, mac })
}

/// A password as the PKCS #12 schemes take it: UTF-16, big-endian, with
/// its NUL; none at all is no bytes.
fn wide(password: Option<&[u16]>) -> Vec<u8> {
    password.map(|p| p.iter().chain([&0]).flat_map(|c| c.to_be_bytes()).collect()).unwrap_or_default()
}

/// RFC 7292's appendix B.2: `length` bytes for `purpose`.
fn derive(alg: HashAlg, password: &[u8], salt: &[u8], purpose: u8, rounds: u64, length: usize) -> Vec<u8> {
    let v = alg.block();
    let filled = |bytes: &[u8]| -> Vec<u8> { bytes.iter().copied().cycle().take(bytes.len().div_ceil(v) * v).collect() };
    let mut i = [filled(salt), filled(password)].concat();
    let mut out = Vec::with_capacity(length + alg.size());
    while out.len() < length {
        let mut a = alg.digest(&[vec![purpose; v], i.clone()].concat());
        for _ in 1..rounds {
            a = alg.digest(&a);
        }
        // Each block of I plus the hash (repeated to a block) plus 1.
        for block in i.chunks_exact_mut(v) {
            let mut carry = 1u16;
            for (n, byte) in block.iter_mut().enumerate().rev() {
                carry += u16::from(*byte) + u16::from(a[n % a.len()]);
                *byte = carry as u8;
                carry >>= 8;
            }
        }
        out.extend(a);
    }
    out.truncate(length);
    out
}

fn hash_of(oid: &[u8]) -> Option<HashAlg> {
    Some(match oid {
        oids::SHA1 => HashAlg::Sha1,
        oids::SHA256 => HashAlg::Sha256,
        oids::SHA384 => HashAlg::Sha384,
        oids::SHA512 => HashAlg::Sha512,
        _ => return None,
    })
}

/// The passwords `password` stands for: none and an empty one are the same
/// to Windows, while files are made with either (which differ).
fn meant(password: Option<&[u16]>) -> Vec<Option<&[u16]>> {
    match password {
        None | Some(&[]) => vec![Some(&[]), None],
        some => vec![some],
    }
}

impl MacData<'_> {
    fn made_by(&self, safe: &[u8], password: Option<&[u16]>) -> bool {
        let Some(alg) = hash_of(self.algorithm) else { return false };
        if !(1..=MOST_ROUNDS).contains(&self.rounds) {
            return false;
        }
        let key = derive(alg, &wide(password), self.salt, MAC, self.rounds, alg.size());
        Hmac::mac(alg, &key, &[safe]) == self.digest
    }
}

impl Pfx<'_> {
    pub fn has_mac(&self) -> bool {
        self.mac.is_some()
    }

    /// Whether `password` is the file's: it made the MAC, or in a file
    /// without one decrypts the parts.
    pub fn verify(&self, password: Option<&[u16]>) -> Result<(), Error> {
        self.supported()?;
        match &self.mac {
            Some(mac) if meant(password).into_iter().any(|p| mac.made_by(self.safe, p)) => Ok(()),
            Some(_) => Err(Error::Mac),
            None => self.bags(password, false).map(|_| ()),
        }
    }

    /// The file's certificates, in its order, decrypted with `password`
    /// (the MAC is not looked at); `plain`: only those not encrypted.
    pub fn certificates(&self, password: Option<&[u16]>, plain: bool) -> Result<Vec<Certificate>, Error> {
        self.supported()?;
        let bags = self.bags(password, plain)?;
        let has_key = |id: &Option<Vec<u8>>| id.is_some() && bags.iter().any(|b| matches!(b.number, KEY_BAG | SHROUDED_KEY_BAG) && b.key_id == *id);
        bags.iter()
            .filter(|b| b.number == CERTIFICATE_BAG)
            .map(|b| Ok(Certificate { der: certificate(&b.value)?, name: b.name.clone(), has_key: has_key(&b.key_id) }))
            .collect()
    }

    fn supported(&self) -> Result<(), Error> {
        if self.version == [3] && self.kind == oids::DATA {
            Ok(())
        } else {
            Err(Error::Decode)
        }
    }

    /// The bags of all the parts (`plain`: of those not encrypted).
    fn bags(&self, password: Option<&[u16]>, plain: bool) -> Result<Vec<Bag>, Error> {
        let mut out = Err(Error::Decrypt);
        for password in meant(password) {
            out = self.bags_with(password, plain);
            if out.is_ok() {
                break;
            }
        }
        out
    }

    fn bags_with(&self, password: Option<&[u16]>, plain: bool) -> Result<Vec<Bag>, Error> {
        let mut out = Vec::new();
        let mut parts = sequence(self.safe).ok_or(Error::Decode)?.children();
        while !parts.is_empty() {
            let (kind, content) = parts.next(der::SEQUENCE).and_then(|info| content_info(&info)).ok_or(Error::Decode)?;
            match kind {
                oids::DATA if content.tag == der::OCTET_STRING => bags(content.value, &mut out)?,
                ENCRYPTED_DATA if plain => {}
                ENCRYPTED_DATA => {
                    let (scheme, data) = encrypted_content(&content).ok_or(Error::Decode)?;
                    bags(&decrypt(&scheme, data, password).ok_or(Error::Decrypt)?, &mut out)?;
                }
                // (Enveloped to a public key: no password opens it.)
                _ => return Err(Error::Decode),
            }
        }
        Ok(out)
    }
}

/// An EncryptedData: its scheme (an AlgorithmIdentifier) and its bytes.
fn encrypted_content<'a>(data: &Tlv<'a>) -> Option<(Tlv<'a>, &'a [u8])> {
    let mut parts = data.children();
    parts.next(der::INTEGER)?;
    let mut content = parts.next(der::SEQUENCE)?.children();
    content.next(der::OID).filter(|t| t.value == oids::DATA)?;
    Some((content.next(der::SEQUENCE)?, content.next(0x80)?.value))
}

/// The bags of a SafeContents, added to `out`.
fn bags(contents: &[u8], out: &mut Vec<Bag>) -> Result<(), Error> {
    let mut list = sequence(contents).ok_or(Error::Decode)?.children();
    while !list.is_empty() {
        let mut bag = list.next(der::SEQUENCE).ok_or(Error::Decode)?.children();
        let kind = bag.next(der::OID).ok_or(Error::Decode)?.value;
        let value = bag.next(der::context(0)).ok_or(Error::Decode)?.value.to_vec();
        let (name, key_id) = attributes(bag.next(der::SET));
        if let Some(&[number]) = kind.strip_prefix(BAG) {
            out.push(Bag { number, value, name, key_id });
        }
    }
    Ok(())
}

/// A bag's attributes: its friendly name and its key identifier.
fn attributes(set: Option<Tlv<'_>>) -> (Option<Vec<u16>>, Option<Vec<u8>>) {
    let (mut name, mut key_id) = (None, None);
    let mut list = set.map_or(Reader::new(&[]), |s| s.children());
    while let Some(attribute) = list.next(der::SEQUENCE) {
        let mut parts = attribute.children();
        let (Some(kind), Some(values)) = (parts.next(der::OID), parts.next(der::SET)) else { continue };
        let Some(value) = values.children().next_any() else { continue };
        match (kind.value, value.tag) {
            // (With its NUL in a file PFXExportCertStoreEx wrote.)
            (FRIENDLY_NAME, der::BMP_STRING) => name = Some(value.value.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect()),
            (LOCAL_KEY_ID, der::OCTET_STRING) => key_id = Some(value.value.to_vec()),
            _ => {}
        }
    }
    (name, key_id)
}

/// The X.509 certificate a certificate bag holds.
fn certificate(bag: &[u8]) -> Result<Vec<u8>, Error> {
    let read = || -> Option<&[u8]> {
        let mut parts = sequence(bag)?.children();
        parts.next(der::OID).filter(|t| t.value == X509_CERTIFICATE)?;
        Some(parts.next(der::context(0))?.children().next(der::OCTET_STRING)?.value)
    };
    let bytes = read().ok_or(Error::Decode)?;
    if sequence(bytes).is_none() || super::pkcs7::Certificate::parse(bytes).is_none() {
        return Err(Error::Certificate);
    }
    Ok(bytes.to_vec())
}

/// `data` decrypted as `scheme` (an AlgorithmIdentifier) says; None for a
/// scheme not known or a last block without its padding.
fn decrypt(scheme: &Tlv<'_>, data: &[u8], password: Option<&[u16]>) -> Option<Vec<u8>> {
    let (oid, parameters) = algorithm(scheme)?;
    let parameters = parameters.filter(|t| t.tag == der::SEQUENCE)?;
    let mut out = data.to_vec();
    let (cipher, mut iv) = if oid == PBES2 {
        pbes2(&parameters, password)?
    } else {
        let &[scheme] = oid.strip_prefix(PBE)? else { return None };
        let mut parts = parameters.children();
        let salt = parts.next(der::OCTET_STRING)?.value;
        let rounds = rounds(parts.next(der::INTEGER))?;
        let password = wide(password);
        let bytes = |purpose: u8, length: usize| derive(HashAlg::Sha1, &password, salt, purpose, rounds, length);
        let cipher = match scheme {
            // RC4 of 128 and 40 bits: a stream, no padding.
            1 | 2 => {
                Rc4::new(&bytes(KEY, if scheme == 1 { 16 } else { 5 })).apply(&mut out);
                return Some(out);
            }
            3 => triple_des(&bytes(KEY, 24)),
            4 => {
                let key = bytes(KEY, 16);
                triple_des(&[&key[..], &key[..8]].concat())
            }
            5 => Block::Rc2(Rc2::new(&bytes(KEY, 16), 128)),
            6 => Block::Rc2(Rc2::new(&bytes(KEY, 5), 40)),
            _ => return None,
        };
        (cipher, bytes(IV, 8))
    };
    let size = cipher.size();
    if out.is_empty() || out.len() % size != 0 || iv.len() != size {
        return None;
    }
    cbc(&cipher, &mut out, &mut iv, true);
    let pad = usize::from(*out.last()?);
    if pad == 0 || pad > size || out[out.len() - pad..].iter().any(|&b| usize::from(b) != pad) {
        return None;
    }
    out.truncate(out.len() - pad);
    Some(out)
}

fn triple_des(key: &[u8]) -> Block {
    Block::Des3(Box::new([Des::new(&key[..8]), Des::new(&key[8..16]), Des::new(&key[16..24])]))
}

/// PBES2 (RFC 8018): the cipher with its key from PBKDF2, and its IV. The
/// password is taken as UTF-8, without a NUL.
fn pbes2(parameters: &Tlv<'_>, password: Option<&[u16]>) -> Option<(Block, Vec<u8>)> {
    let mut parts = parameters.children();
    let (kdf, kdf_parameters) = algorithm(&parts.next(der::SEQUENCE)?)?;
    let (cipher, cipher_parameters) = algorithm(&parts.next(der::SEQUENCE)?)?;
    if kdf != PBKDF2 {
        return None;
    }
    let mut parts = kdf_parameters?.children();
    let salt = parts.next(der::OCTET_STRING)?.value;
    let rounds = rounds(parts.next(der::INTEGER))?;
    parts.optional(der::INTEGER); // the key's length, as the cipher has it
    let prf = match parts.next(der::SEQUENCE) {
        None => HashAlg::Sha1,
        Some(prf) => match algorithm(&prf)?.0.strip_prefix(HMAC)? {
            [7] => HashAlg::Sha1,
            [9] => HashAlg::Sha256,
            [10] => HashAlg::Sha384,
            [11] => HashAlg::Sha512,
            _ => return None,
        },
    };
    let des = cipher == DES_EDE3_CBC;
    let length = match cipher.strip_prefix(AES) {
        Some([2]) => 16,
        Some([22]) => 24,
        Some([42]) => 32,
        _ if des => 24,
        _ => return None,
    };
    let iv = cipher_parameters.filter(|t| t.tag == der::OCTET_STRING)?.value.to_vec();
    let password = String::from_utf16_lossy(password.unwrap_or(&[]));
    let key = pbkdf2(prf, password.as_bytes(), salt, rounds, length);
    Some((if des { triple_des(&key) } else { Block::aes(&key)? }, iv))
}

#[cfg(test)]
#[path = "pkcs12_tests.rs"]
pub(crate) mod tests;
