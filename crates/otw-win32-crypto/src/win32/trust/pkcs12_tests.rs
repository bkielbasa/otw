//! PKCS #12 files (#2634): the key derivation against openssl's, two files
//! openssl made (`testdata/pkcs12-openssl.txt`: a throwaway P-256 key and
//! its certificate, 3DES with a SHA-1 MAC and AES-256 with a SHA-256 one),
//! and files put together here ([`Make`], what `nt6::pfx`'s tests are made
//! of too) for each scheme.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const LEAF: &[u8] = include_bytes!("../nt6/testdata/chain1610/server.der");
const OPENSSL: &str = include_str!("testdata/pkcs12-openssl.txt");

pub(crate) fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// How a part of a file made here is encrypted.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Scheme {
    Plain,
    /// pkcs-12PbeIds' number.
    Pbe(u8),
    /// PBES2: AES-CBC's number and the HMAC's.
    Aes(u8, u8),
}

/// A certificate to put in a file: itself, its friendly name, whether the
/// file's key is its.
pub(crate) type Entry<'a> = (&'a [u8], Option<&'a str>, bool);

/// A file to make. Its key is no key: it is not decrypted.
pub(crate) struct Make<'a> {
    pub password: Option<&'a str>,
    pub certificates: Vec<Entry<'a>>,
    pub key: bool,
    pub certificate_scheme: Scheme,
    pub key_scheme: Scheme,
    pub mac: Option<HashAlg>,
}

fn sequence_of(parts: &[Vec<u8>]) -> Vec<u8> {
    der::encode(der::SEQUENCE, &parts.concat())
}

fn oid(prefix: &[u8], last: &[u8]) -> Vec<u8> {
    der::encode(der::OID, &[prefix, last].concat())
}

const SALT: &[u8] = b"salt2634";
const ROUNDS: u8 = 3;

fn encrypt(scheme: Scheme, data: &[u8], password: Option<&[u16]>) -> (Vec<u8>, Vec<u8>) {
    let rounds = der::encode(der::INTEGER, &[ROUNDS]);
    let salt = der::encode(der::OCTET_STRING, SALT);
    let (identifier, cipher, mut iv) = match scheme {
        Scheme::Plain => unreachable!(),
        Scheme::Pbe(n) => {
            let bytes = |purpose, length| derive(HashAlg::Sha1, &wide(password), SALT, purpose, ROUNDS.into(), length);
            let identifier = sequence_of(&[oid(PBE, &[n]), sequence_of(&[salt, rounds])]);
            let cipher = match n {
                1 | 2 => {
                    let mut out = data.to_vec();
                    Rc4::new(&bytes(KEY, if n == 1 { 16 } else { 5 })).apply(&mut out);
                    return (identifier, out);
                }
                3 => triple_des(&bytes(KEY, 24)),
                4 => triple_des(&[bytes(KEY, 16), bytes(KEY, 8)].concat()),
                5 => Block::Rc2(Rc2::new(&bytes(KEY, 16), 128)),
                _ => Block::Rc2(Rc2::new(&bytes(KEY, 5), 40)),
            };
            (identifier, cipher, bytes(IV, 8))
        }
        Scheme::Aes(aes, hmac) => {
            let iv = vec![0x5A; 16];
            let prf = sequence_of(&[oid(HMAC, &[hmac]), der::encode(der::NULL, &[])]);
            let kdf = sequence_of(&[oid(PBKDF2, &[]), sequence_of(&[salt, rounds, prf])]);
            let cipher = sequence_of(&[oid(AES, &[aes]), der::encode(der::OCTET_STRING, &iv)]);
            let alg = match hmac {
                7 => HashAlg::Sha1,
                9 => HashAlg::Sha256,
                10 => HashAlg::Sha384,
                _ => HashAlg::Sha512,
            };
            let length = [(2, 16), (22, 24), (42, 32)].iter().find(|(n, _)| *n == aes).unwrap().1;
            let text = String::from_utf16_lossy(password.unwrap_or(&[]));
            let key = pbkdf2(alg, text.as_bytes(), SALT, ROUNDS.into(), length);
            (sequence_of(&[oid(PBES2, &[]), sequence_of(&[kdf, cipher])]), Block::aes(&key).unwrap(), iv)
        }
    };
    let pad = cipher.size() - data.len() % cipher.size();
    let mut out = [data, &vec![pad as u8; pad]].concat();
    cbc(&cipher, &mut out, &mut iv, false);
    (identifier, out)
}

fn bag(number: u8, value: &[u8], name: Option<&str>, key_id: bool) -> Vec<u8> {
    let mut set = Vec::new();
    if let Some(name) = name {
        let text: Vec<u8> = name.encode_utf16().flat_map(u16::to_be_bytes).collect();
        set.extend(sequence_of(&[oid(FRIENDLY_NAME, &[]), der::encode(der::SET, &der::encode(der::BMP_STRING, &text))]));
    }
    if key_id {
        set.extend(sequence_of(&[oid(LOCAL_KEY_ID, &[]), der::encode(der::SET, &der::encode(der::OCTET_STRING, &[1]))]));
    }
    let mut parts = vec![oid(BAG, &[number]), der::encode(der::context(0), value)];
    if !set.is_empty() {
        parts.push(der::encode(der::SET, &set));
    }
    sequence_of(&parts)
}

/// A part of the authenticated safe holding `bags`.
fn part(scheme: Scheme, bags: &[Vec<u8>], password: Option<&[u16]>) -> Vec<u8> {
    let contents = sequence_of(bags);
    let (kind, content) = match scheme {
        Scheme::Plain => (oids::DATA, der::encode(der::OCTET_STRING, &contents)),
        _ => {
            let (identifier, data) = encrypt(scheme, &contents, password);
            let info = sequence_of(&[oid(oids::DATA, &[]), identifier, der::encode(0x80, &data)]);
            (ENCRYPTED_DATA, sequence_of(&[der::encode(der::INTEGER, &[0]), info]))
        }
    };
    sequence_of(&[oid(kind, &[]), der::encode(der::context(0), &content)])
}

impl Make<'_> {
    pub fn bytes(&self) -> Vec<u8> {
        let password = self.password.map(units);
        let password = password.as_deref();
        let mut parts = Vec::new();
        if !self.certificates.is_empty() {
            let bags: Vec<Vec<u8>> = self
                .certificates
                .iter()
                .map(|(der, name, own)| {
                    let value = der::encode(der::context(0), &der::encode(der::OCTET_STRING, der));
                    bag(CERTIFICATE_BAG, &sequence_of(&[oid(X509_CERTIFICATE, &[]), value]), *name, *own)
                })
                .collect();
            parts.push(part(self.certificate_scheme, &bags, password));
        }
        if self.key {
            let (number, value) = match self.key_scheme {
                Scheme::Plain => (KEY_BAG, sequence_of(&[])),
                scheme => {
                    let (identifier, data) = encrypt(scheme, b"no key", password);
                    (SHROUDED_KEY_BAG, sequence_of(&[identifier, der::encode(der::OCTET_STRING, &data)]))
                }
            };
            parts.push(part(Scheme::Plain, &[bag(number, &value, None, true)], password));
        }
        let safe = sequence_of(&parts);
        let content = der::encode(der::context(0), &der::encode(der::OCTET_STRING, &safe));
        let mut file = vec![der::encode(der::INTEGER, &[3]), sequence_of(&[oid(oids::DATA, &[]), content])];
        if let Some(alg) = self.mac {
            let hash = match alg {
                HashAlg::Sha256 => oids::SHA256,
                HashAlg::Sha384 => oids::SHA384,
                HashAlg::Sha512 => oids::SHA512,
                _ => oids::SHA1,
            };
            let key = derive(alg, &wide(password), SALT, MAC, ROUNDS.into(), alg.size());
            let digest = der::encode(der::OCTET_STRING, &Hmac::mac(alg, &key, &[&safe]));
            let info = sequence_of(&[sequence_of(&[oid(hash, &[]), der::encode(der::NULL, &[])]), digest]);
            file.push(sequence_of(&[info, der::encode(der::OCTET_STRING, SALT), der::encode(der::INTEGER, &[ROUNDS])]));
        }
        sequence_of(&file)
    }
}

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.chars().filter_map(|c| c.to_digit(16)).map(|d| d as u8).collect();
    digits.chunks(2).map(|d| d[0] << 4 | d[1]).collect()
}

/// `openssl kdf ... PKCS12KDF` of openssl 3.5.5, the password `smeg`.
#[test]
fn the_derivation_is_openssls() {
    let password = wide(Some(&units("smeg")));
    assert_eq!(password, hex("0073006d006500670000"));
    let salt = hex("0A58CF64530D823F");
    let cases = [
        (HashAlg::Sha1, KEY, 1, "8AAAE6297B6CB04642AB5B077851284EB7128F1A2A7FBCA3"),
        (HashAlg::Sha1, IV, 1, "79993DFE048D3B76"),
        (HashAlg::Sha512, KEY, 1000, "0BDACBDE16198F746C3924E1E24436A9C2188B8361B2F7A579213886EF1C1EBC74515509 0DF3BA41BBB40E69B8825565"),
        (HashAlg::Sha256, MAC, 1000, "35AC16A454D608FB10C8D7C6338CA85818587AED0FF771FD265957E412C2C03C26AD8FA213A9FCF3"),
    ];
    for (alg, purpose, rounds, expected) in cases {
        let expected = hex(expected);
        assert_eq!(derive(alg, &password, &salt, purpose, rounds, expected.len()), expected, "{alg:?} {purpose} {rounds}");
    }
}

#[test]
fn openssls_files_open() {
    let files: Vec<Vec<u8>> = OPENSSL.split("== ").skip(1).map(|f| hex(f.split_once('\n').unwrap().1)).collect();
    assert_eq!(files.len(), 2);
    for file in &files {
        let pfx = parse(file).unwrap();
        assert!(pfx.has_mac());
        let password = units("otw");
        assert_eq!(pfx.verify(Some(&password)), Ok(()));
        assert_eq!(pfx.verify(Some(&units("nope"))), Err(Error::Mac));
        let found = pfx.certificates(Some(&password), false).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, Some(units("otw")));
        assert!(found[0].has_key);
        assert_eq!(HashAlg::Sha1.digest(&found[0].der), hex("464c9287c9b16d5985f557b242663f62943fab1b"));
    }
}

fn made(password: Option<&str>, certificate_scheme: Scheme, mac: Option<HashAlg>) -> Vec<u8> {
    Make { password, certificates: vec![(LEAF, None, true)], key: true, certificate_scheme, key_scheme: Scheme::Pbe(3), mac }.bytes()
}

#[test]
fn each_scheme_opens_with_its_password_only() {
    let schemes = (1..=6).map(Scheme::Pbe).chain([2, 22, 42].map(|aes| Scheme::Aes(aes, 9))).chain([7, 10, 11].map(|hmac| Scheme::Aes(42, hmac)));
    for scheme in schemes {
        let file = made(Some("otw"), scheme, None);
        let pfx = parse(&file).unwrap();
        let found = pfx.certificates(Some(&units("otw")), false).unwrap();
        assert_eq!((found.len(), found[0].der.as_slice(), found[0].has_key), (1, LEAF, true), "{scheme:?}");
        assert_eq!(pfx.verify(Some(&units("otw"))), Ok(()));
        // A stream has no padding to be wrong: what it gives does not decode.
        let stream = matches!(scheme, Scheme::Pbe(1 | 2));
        assert_eq!(pfx.certificates(Some(&units("nope")), false), Err(if stream { Error::Decode } else { Error::Decrypt }), "{scheme:?}");
        assert_eq!(pfx.certificates(None, true), Ok(Vec::new()), "nothing in the clear");
    }
    assert_eq!(parse(&made(Some("otw"), Scheme::Pbe(7), None)).unwrap().verify(Some(&units("otw"))), Err(Error::Decrypt), "a scheme there is not");
}

/// Files are made with no password's bytes, or with an empty password's
/// NUL: each opens with either.
#[test]
fn no_password_and_an_empty_one_are_the_same() {
    for password in [None, Some("")] {
        for mac in [Some(HashAlg::Sha1), None] {
            let file = made(password, Scheme::Pbe(3), mac);
            let pfx = parse(&file).unwrap();
            for given in [None, Some(&[][..])] {
                assert_eq!(pfx.verify(given), Ok(()), "{password:?} {given:?}");
                assert_eq!(pfx.certificates(given, false).unwrap().len(), 1);
            }
            assert!(pfx.verify(Some(&units("x"))).is_err());
        }
    }
}

/// PFXExportCertStoreEx writes a friendly name with its NUL (the files of
/// `pfx2634.c`'s `exported`), openssl without: the same name.
#[test]
fn a_friendly_name_ends_at_its_nul() {
    for name in ["leafname", "leafname\0"] {
        let make = Make { password: None, certificates: vec![(LEAF, Some(name), false)], key: false, certificate_scheme: Scheme::Plain, key_scheme: Scheme::Plain, mac: None };
        let found = parse(&make.bytes()).unwrap().certificates(None, false).unwrap();
        assert_eq!(found[0].name, Some(units("leafname")));
    }
}

/// Counts that would hash for minutes, lengths past the end: refused.
#[test]
fn what_cannot_be_read_is_refused() {
    let file = made(Some("otw"), Scheme::Pbe(3), Some(HashAlg::Sha1));
    for end in 0..file.len() {
        assert!(parse(&file[..end]).is_none(), "{end}");
    }
    assert_eq!(rounds(der::parse(&[2, 4, 0x7F, 0xFF, 0xFF, 0xFF])), None);
    assert_eq!(rounds(der::parse(&[2, 1, 0])), None);
    assert_eq!(rounds(der::parse(&[2, 1, 0xFF])), None);
    assert_eq!(rounds(der::parse(&[2, 2, 8, 0])), Some(2048));
    // Each byte changed in turn: an answer, never a panic.
    let file = made(Some("otw"), Scheme::Plain, None);
    for at in 0..file.len() {
        let mut other = file.clone();
        other[at] ^= 0x81;
        if let Some(pfx) = parse(&other) {
            let _ = pfx.certificates(None, false);
        }
    }
}
