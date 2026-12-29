//! BCRYPT's elliptic curve keys: ECDH's key agreement (#1701) and, sharing
//! the providers, pairs, blobs and properties, ECDSA's (#2867, whose
//! signatures are `cng_dsa`'s). The ECDH providers (ECDH_P256,
//! ECDH_P384, ECDH_P521 and the generic ECDH with its ECCCurveName; their
//! pseudo-handles 0x2a1, 0x2b1, 0x2c1 and 0x291), their key pairs
//! (BCryptGenerateKeyPair, BCryptFinalizeKeyPair, BCryptImportKeyPair,
//! BCryptExportKey of the ECC public, private and full blobs), their
//! properties, BCryptSecretAgreement, BCryptDestroySecret and
//! BCryptDeriveKey with TRUNCATE, HASH, HMAC, TLS_PRF and
//! SP800_56A_CONCAT. The .NET runtime's ECDiffieHellman goes through them.
//! `cng_keys` hands its calls here first; the curves are `cng_curve`'s,
//! the KDFs `cng_kdf`'s. Every status, size and layout is what Windows
//! answered in scripts/windows-oracle/bcrypt1611.c rounds k, l and m
//! (testdata bcrypt1611-windows-x86.txt and -x64.txt), ECDSA's in
//! ecdsa2867.c (testdata ecdsa2867-windows.txt).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::cng_curve::{Curve, CURVES};
use crate::win32::cng_dsa;
use crate::win32::cng_kdf::{self, HashAlg};
use crate::win32::cng_keys::{bytes_at, dwords, new_handle, parameters, wide_bytes, wide_z_at};
use crate::win32::cng_keys::{STATUS_ACCESS_DENIED, STATUS_BUFFER_TOO_SMALL, STATUS_INVALID_HANDLE, STATUS_INVALID_PARAMETER, STATUS_NOT_SUPPORTED, STATUS_SUCCESS};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// Argument `index` whole (`x64::whole_arg`): the helpers here take the
/// call's narrow list, and its pointers are a 64-bit program's (#2102).
fn whole(ctx: &ApiContext, args: &[u32], index: usize) -> u64 {
    crate::win32::x64::whole_arg(ctx, args, index)
}

/// BCRYPT_ECDH_PUBLIC_GENERIC_MAGIC ('ECKP') and the private ('ECKV').
const GENERIC_PUBLIC: u32 = 0x504B_4345;
const GENERIC_PRIVATE: u32 = 0x564B_4345;
/// BCRYPT_NO_KEY_VALIDATION, KDF_USE_SECRET_AS_HMAC_KEY_FLAG.
const NO_KEY_VALIDATION: u32 = 0x8;
const SECRET_AS_HMAC_KEY: u32 = 0x1;
/// The generic provider's KeyLengths before it has a curve.
const GENERIC_KEY_LENGTHS: [u32; 3] = [112, 528, 1];

/// KDF_* parameter types.
const KDF_HASH_ALGORITHM: u32 = 0;
const KDF_SECRET_PREPEND: u32 = 1;
const KDF_SECRET_APPEND: u32 = 2;
const KDF_HMAC_KEY: u32 = 3;
const KDF_TLS_PRF_LABEL: u32 = 4;
const KDF_TLS_PRF_SEED: u32 = 5;
const KDF_TLS_PRF_PROTOCOL: u32 = 7;
const KDF_ALGORITHMID: u32 = 8;
const KDF_PARTYUINFO: u32 = 9;
const KDF_PARTYVINFO: u32 = 10;
const KDF_SUPPPUBINFO: u32 = 11;
const KDF_SUPPPRIVINFO: u32 = 12;

/// The protocols TLS_PRF takes TLS 1.0's PRF for (none given too): SSL 2
/// and 3, TLS 1.0 and 1.1, DTLS 1.0 and 0. Every other value measured
/// (TLS 1.2 and 1.3, DTLS 1.2, 0x305, 0x3ff, 0x1234, 0xfe00, 0xfefc) took
/// TLS 1.2's.
const TLS10_PROTOCOLS: [u32; 6] = [0, 0x200, 0x300, 0x301, 0x302, 0xFEFF];

/// An ECDH or ECDSA (`dsa`) provider: a named curve's or the generic one
/// (its curve once ECCCurveName is set: the curve and the name as given).
#[derive(Clone, Debug)]
pub struct EcProvider {
    pub named: Option<Curve>,
    pub curve: Option<(Curve, String)>,
    pub pseudo: bool,
    pub dsa: bool,
}

impl EcProvider {
    fn of(named: Option<Curve>, pseudo: bool, dsa: bool) -> Self {
        EcProvider { named, curve: named.map(|c| (c, c.name().to_string())), pseudo, dsa }
    }
}

/// The AlgorithmName of a named curve's (or the generic) provider and keys.
fn algorithm_name(named: Option<Curve>, dsa: bool) -> &'static str {
    match (named, dsa) {
        (None, false) => "ECDH",
        (None, true) => "ECDSA",
        (Some(c), false) => c.algorithm(),
        (Some(Curve::P256), true) => "ECDSA_P256",
        (Some(Curve::P384), true) => "ECDSA_P384",
        (Some(Curve::P521), true) => "ECDSA_P521",
    }
}

/// The provider a name opens: (ECDSA's, its curve). The case counts.
fn named_algorithm(name: &str) -> Option<(bool, Option<Curve>)> {
    [false, true].into_iter().find_map(|dsa| [None].into_iter().chain(CURVES.map(Some)).find(|&c| algorithm_name(c, dsa) == name).map(|c| (dsa, c)))
}

/// A blob's magic, and the generic one, of ECDH or ECDSA.
fn magics(curve: Curve, private: bool, dsa: bool) -> (u32, u32) {
    match (dsa, private) {
        (false, false) => (curve.magic(false), GENERIC_PUBLIC),
        (false, true) => (curve.magic(true), GENERIC_PRIVATE),
        (true, false) => (cng_dsa::magic(curve, false), cng_dsa::GENERIC_PUBLIC),
        (true, true) => (cng_dsa::magic(curve, true), cng_dsa::GENERIC_PRIVATE),
    }
}

/// An ECDH key: made by BCryptGenerateKeyPair (finalized later) or
/// imported. `curve_name` None for a full blob's explicit curve on the
/// generic provider (ECCCurveName refused).
#[derive(Clone, Debug)]
pub struct EcKey {
    pub named: Option<Curve>,
    pub curve: Option<Curve>,
    pub curve_name: Option<String>,
    pub finalized: bool,
    /// The private key, big-endian (None: a public key).
    pub d: Option<Vec<u8>>,
    pub x: Vec<u8>,
    pub y: Vec<u8>,
    pub dsa: bool,
}

/// A secret of BCryptSecretAgreement: the shared x coordinate,
/// big-endian. SP800_56A_CONCAT uses it up (every later derivation
/// STATUS_INVALID_PARAMETER).
#[derive(Clone, Debug)]
pub struct Secret {
    pub z: Vec<u8>,
    pub curve: Curve,
    pub used: bool,
}

#[derive(Debug, Default)]
pub struct AgreeState {
    pub providers: HashMap<u32, EcProvider>,
    pub keys: HashMap<u32, EcKey>,
    pub secrets: HashMap<u32, Secret>,
}

fn state<T>(ctx: &ApiContext, f: impl FnOnce(&mut AgreeState) -> T) -> T {
    f(ctx.shared.borrow_mut().ext.get_mut::<AgreeState>())
}

/// BCRYPT_ECDH_P256_ALG_HANDLE 0x2a1, P384 0x2b1, P521 0x2c1, ECDH 0x291;
/// ECDSA's 0x2e1, 0x2f1, 0x301 and 0xf1.
fn pseudo(handle: u32) -> Option<EcProvider> {
    let (named, dsa) = match handle {
        0x2A1 => (Some(Curve::P256), false),
        0x2B1 => (Some(Curve::P384), false),
        0x2C1 => (Some(Curve::P521), false),
        0x291 => (None, false),
        0x2E1 => (Some(Curve::P256), true),
        0x2F1 => (Some(Curve::P384), true),
        0x301 => (Some(Curve::P521), true),
        0xF1 => (None, true),
        _ => return None,
    };
    Some(EcProvider::of(named, true, dsa))
}

fn provider(ctx: &ApiContext, handle: u32) -> Option<EcProvider> {
    state(ctx, |s| s.providers.get(&handle).cloned()).or_else(|| pseudo(handle))
}

pub fn key(ctx: &ApiContext, handle: u32) -> Option<EcKey> {
    state(ctx, |s| s.keys.get(&handle).cloned())
}

/// A new handle for `value`, written pointer-sized at the whole `out`.
fn store<T>(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, put: impl FnOnce(&mut AgreeState, u32, T), value: T) -> u32 {
    let handle = new_handle(ctx);
    state(ctx, |s| put(s, handle, value));
    let _ = memory.write_ptr_at(out, u64::from(handle));
    STATUS_SUCCESS
}

/// The functions served here, with their argument counts.
pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "BCryptDestroySecret" => 1,
        "BCryptFinalizeKeyPair" => 2,
        "BCryptGenerateKeyPair" | "BCryptSecretAgreement" => 4,
        "BCryptImportKeyPair" | "BCryptDeriveKey" => 7,
        "BCryptSignHash" => 8,
        _ => return None,
    })
}

/// A BCRYPT call `cng_keys` hands over: Some(status) when it is this
/// module's (its own functions; the shared ones for its handles).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    let mine_key = |h: u32| state(ctx, |s| s.keys.contains_key(&h));
    Some(match name {
        "BCryptOpenAlgorithmProvider" => return open(ctx, memory, args),
        "BCryptCloseAlgorithmProvider" if provider(ctx, args[0]).is_some() => match state(ctx, |s| s.providers.remove(&args[0])) {
            Some(_) => STATUS_SUCCESS,
            None => STATUS_INVALID_HANDLE,
        },
        "BCryptGenerateKeyPair" => generate(ctx, memory, args),
        "BCryptFinalizeKeyPair" => finalize(ctx, args),
        "BCryptImportKeyPair" => import(ctx, memory, args),
        "BCryptExportKey" if mine_key(args[0]) => export(ctx, memory, args),
        "BCryptDestroyKey" if mine_key(args[0]) => {
            state(ctx, |s| s.keys.remove(&args[0]));
            STATUS_SUCCESS
        }
        "BCryptSecretAgreement" => agree(ctx, memory, args),
        "BCryptDestroySecret" => match state(ctx, |s| s.secrets.remove(&args[0])) {
            Some(_) => STATUS_SUCCESS,
            None => STATUS_INVALID_HANDLE,
        },
        "BCryptDeriveKey" => derive(ctx, memory, args),
        // No symmetric keys of an ECDH provider; an ECDH key encrypts
        // nothing (the size not written).
        "BCryptImportKey" | "BCryptGenerateSymmetricKey" if provider(ctx, args[0]).is_some() => STATUS_NOT_SUPPORTED,
        "BCryptSignHash" => cng_dsa::sign_hash(ctx, memory, args),
        "BCryptVerifySignature" => match key(ctx, args[0]) {
            Some(k) if k.dsa => cng_dsa::verify_signature(ctx, memory, &k, args),
            // An ECDH key signs nothing (`fib2152.c bcrypt
            // verify-ecdh-key`, #2152).
            Some(_) => STATUS_NOT_SUPPORTED,
            None => return None,
        },
        "BCryptEncrypt" | "BCryptDecrypt" | "BCryptDuplicateKey" | "BCryptKeyDerivation" if mine_key(args[0]) => STATUS_NOT_SUPPORTED,
        _ => return None,
    })
}

/// (&algorithm, id, implementation, flags): the ECDH and ECDSA names, case
/// exact ("ecdh_p256", "Ecdh": STATUS_NOT_SUPPORTED), no flags.
fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> Option<u32> {
    // (The name whole: one above 4 GiB was read at its low half, and an
    // ECDH provider was not opened here, #2102.)
    let (out, name) = (whole(ctx, args, 0), wide_z_at(memory, whole(ctx, args, 1)));
    let p = match named_algorithm(&name) {
        Some((dsa, named)) => EcProvider::of(named, false, dsa),
        None if named_algorithm(&name.to_ascii_uppercase()).is_some() => return Some(STATUS_NOT_SUPPORTED),
        None => return None,
    };
    if args[3] != 0 || out == 0 {
        return Some(STATUS_INVALID_PARAMETER);
    }
    let handle = new_handle(ctx);
    state(ctx, |s| s.providers.insert(handle, p));
    let _ = memory.write_ptr_at(out, u64::from(handle));
    Some(STATUS_SUCCESS)
}

/// A property of an ECDH provider, key or secret (a secret has none:
/// STATUS_INVALID_HANDLE); None for other handles.
pub fn property(ctx: &ApiContext, handle: u32, name: &str) -> Option<Result<Vec<u8>, u32>> {
    if state(ctx, |s| s.secrets.contains_key(&handle)) {
        return Some(Err(STATUS_INVALID_HANDLE));
    }
    if let Some(k) = key(ctx, handle) {
        let algorithm = algorithm_name(k.named, k.dsa);
        let Some(c) = k.curve else {
            // A generic key with no curve yet: only its name.
            return Some(if name == "AlgorithmName" { Ok(wide_bytes(algorithm)) } else { Err(STATUS_INVALID_PARAMETER) });
        };
        return Some(match name {
            "KeyLength" | "KeyStrength" => Ok(dwords(&[c.bits()])),
            "AlgorithmName" => Ok(wide_bytes(algorithm)),
            "ECCCurveName" => k.curve_name.as_deref().map(wide_bytes).ok_or(STATUS_INVALID_PARAMETER),
            "ECCParameters" => Ok(c.parameters()),
            "SignatureLength" if k.dsa => Ok(dwords(&[2 * c.size() as u32])),
            "PublicKeyLength" if k.dsa => Ok(dwords(&[c.bits()])),
            _ => Err(STATUS_NOT_SUPPORTED),
        });
    }
    let p = provider(ctx, handle)?;
    let curve = p.curve.as_ref();
    Some(match name {
        "KeyLengths" => Ok(dwords(&curve.map_or(GENERIC_KEY_LENGTHS, |(c, _)| [c.bits(), c.bits(), 0]))),
        "AlgorithmName" => Ok(wide_bytes(algorithm_name(p.named, p.dsa))),
        "ECCCurveName" => curve.map(|(_, n)| wide_bytes(n)).ok_or(STATUS_INVALID_PARAMETER),
        "ECCParameters" => curve.map(|(c, _)| c.parameters()).ok_or(STATUS_INVALID_PARAMETER),
        _ => Err(STATUS_NOT_SUPPORTED),
    })
}

/// ECCCurveName's value: UTF-16 with its NUL (none, or an empty name:
/// STATUS_INVALID_PARAMETER); the curve and the name as given.
fn curve_value(memory: &mut dyn GuestMemory, va: u64, len: u32) -> Result<(Curve, String), u32> {
    let raw = crate::win32::cng_keys::bytes_at(memory, va, len);
    let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let Some(end) = units.iter().position(|&u| u == 0) else {
        return Err(STATUS_INVALID_PARAMETER);
    };
    let name = String::from_utf16_lossy(&units[..end]);
    match Curve::from_name(&name) {
        Some(c) => Ok((c, name)),
        // Windows' other curves (Curve25519, the Brainpool curves) are
        // taken there; OTW has only the NIST ones.
        None if name == "curve25519" || name.starts_with("brainpool") => Err(STATUS_NOT_SUPPORTED),
        None => Err(STATUS_INVALID_PARAMETER),
    }
}

/// BCryptSetProperty on an ECDH provider or key (after the flags'
/// check): ECCCurveName of the generic provider or of its key before it
/// has one (a named provider's or key's, a finalized one's, another
/// name: STATUS_NOT_SUPPORTED; a pseudo-handle STATUS_ACCESS_DENIED).
pub fn set_property(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, name: &str, va: u64, len: u32) -> Option<u32> {
    if state(ctx, |s| s.secrets.contains_key(&handle)) {
        return Some(STATUS_INVALID_HANDLE);
    }
    if let Some(k) = key(ctx, handle) {
        if name != "ECCCurveName" || k.curve.is_some() || k.finalized {
            return Some(STATUS_NOT_SUPPORTED);
        }
        return Some(match curve_value(memory, va, len) {
            Ok((c, given)) => {
                state(ctx, |s| {
                    if let Some(k) = s.keys.get_mut(&handle) {
                        k.curve = Some(c);
                        k.curve_name = Some(given);
                    }
                });
                STATUS_SUCCESS
            }
            Err(status) => status,
        });
    }
    let p = provider(ctx, handle)?;
    if p.pseudo {
        return Some(STATUS_ACCESS_DENIED);
    }
    if name != "ECCCurveName" || p.named.is_some() {
        return Some(STATUS_NOT_SUPPORTED);
    }
    Some(match curve_value(memory, va, len) {
        Ok(curve) => {
            state(ctx, |s| s.providers.insert(handle, EcProvider { curve: Some(curve), ..p }));
            STATUS_SUCCESS
        }
        Err(status) => status,
    })
}

/// A handle not an ECDH provider's: another provider's
/// STATUS_NOT_SUPPORTED, none STATUS_INVALID_HANDLE.
fn not_ecdh(ctx: &ApiContext, handle: u32) -> u32 {
    if crate::win32::cng_keys::provider(ctx, handle).is_some() || crate::win32::cryptapi::provider_algorithm(ctx, handle).is_some() {
        STATUS_NOT_SUPPORTED
    } else {
        STATUS_INVALID_HANDLE
    }
}

/// (algorithm, &key, length, flags): the curve's bits or 0; the generic
/// provider's key gets its curve later unless the provider has one.
fn generate(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let Some(p) = provider(ctx, args[0]) else {
        return not_ecdh(ctx, args[0]);
    };
    let out = whole(ctx, args, 1);
    if args[3] != 0 || out == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let curve = p.curve.as_ref().map(|(c, _)| *c);
    if args[2] != 0 && curve.map(Curve::bits) != Some(args[2]) {
        return STATUS_INVALID_PARAMETER;
    }
    let k = EcKey { named: p.named, curve, curve_name: p.curve.map(|(_, n)| n), finalized: false, d: None, x: Vec::new(), y: Vec::new(), dsa: p.dsa };
    store(ctx, memory, out, |s, h, k| drop(s.keys.insert(h, k)), k)
}

/// A random private key of `curve` (1..n).
fn random_key(curve: Curve) -> (Vec<u8>, (Vec<u8>, Vec<u8>)) {
    let mut d = vec![0u8; curve.size()];
    loop {
        crate::win32::nt::fill_random(&mut d, 0xECD4);
        if curve == Curve::P521 {
            d[0] &= 1;
        }
        if let Some(point) = curve.public_of(&d) {
            return (d, point);
        }
    }
}

/// (key, flags): once, a key with a curve.
fn finalize(ctx: &ApiContext, args: &[u32]) -> u32 {
    let Some(k) = key(ctx, args[0]).filter(|k| !k.finalized) else {
        return STATUS_INVALID_HANDLE;
    };
    if args[1] != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let Some(curve) = k.curve else {
        return STATUS_INVALID_PARAMETER;
    };
    let (d, (x, y)) = random_key(curve);
    state(ctx, |s| s.keys.insert(args[0], EcKey { finalized: true, d: Some(d), x, y, ..k }));
    STATUS_SUCCESS
}

/// A blob type's (private, full).
fn blob_kind(kind: &str) -> Option<(bool, bool)> {
    Some(match kind {
        "ECCPUBLICBLOB" | "PUBLICBLOB" => (false, false),
        "ECCPRIVATEBLOB" | "PRIVATEBLOB" => (true, false),
        "ECCFULLPUBLICBLOB" => (false, true),
        "ECCFULLPRIVATEBLOB" => (true, true),
        _ => return None,
    })
}

/// A blob's key on the provider `p`: its curve and (x, y, d), or the
/// status (a wrong magic, size or curve STATUS_INVALID_PARAMETER).
fn parse_blob(p: &EcProvider, blob: &[u8], private: bool, full: bool) -> Result<(Curve, Option<String>, Vec<u8>, Vec<u8>, Option<Vec<u8>>), u32> {
    let dword = |at: usize| blob.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let magic = dword(0).ok_or(STATUS_INVALID_PARAMETER)?;
    let given = p.curve.as_ref().map(|(c, _)| *c);
    let (curve, at) = if full {
        // The curve its parameters name (OTW: one of the three).
        let c = CURVES
            .into_iter()
            .find(|&c| {
                let (own, generic) = magics(c, private, p.dsa);
                (magic == own || magic == generic) && blob.get(4..4 + c.parameters().len()) == Some(&c.parameters()[..])
            })
            .ok_or(STATUS_INVALID_PARAMETER)?;
        (c, 4 + c.parameters().len())
    } else {
        let named = CURVES.into_iter().find(|&c| magics(c, private, p.dsa).0 == magic);
        let c = match named {
            Some(c) => c,
            None if magic == magics(Curve::P256, private, p.dsa).1 => given.ok_or(STATUS_INVALID_PARAMETER)?,
            None => return Err(STATUS_INVALID_PARAMETER),
        };
        if dword(4) != Some(c.size() as u32) {
            return Err(STATUS_INVALID_PARAMETER);
        }
        (c, 8)
    };
    if given.is_some_and(|g| g != curve) {
        return Err(STATUS_INVALID_PARAMETER);
    }
    let n = curve.size();
    let part = |i: usize| blob.get(at + i * n..at + (i + 1) * n).map(<[u8]>::to_vec).ok_or(STATUS_INVALID_PARAMETER);
    let (x, y) = (part(0)?, part(1)?);
    let d = if private { Some(part(2)?) } else { None };
    // An explicit curve on the generic provider has no name.
    let name = match (&p.curve, full) {
        (Some((_, name)), _) => Some(name.clone()),
        (None, false) => Some(curve.name().to_string()),
        (None, true) => None,
    };
    Ok((curve, name, x, y, d))
}

/// (algorithm, import key, blob type, &key, blob, blob size, flags): the
/// ECC blobs (a longer blob taken). Checked unless BCRYPT_NO_KEY_VALIDATION:
/// the point on the curve, a private key's point its own (zeros: computed).
fn import(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let Some(p) = provider(ctx, args[0]) else {
        return not_ecdh(ctx, args[0]);
    };
    let out = whole(ctx, args, 3);
    if out == 0 || args[6] & !NO_KEY_VALIDATION != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let Some((private, full)) = blob_kind(&wide_z_at(memory, whole(ctx, args, 2))) else {
        return STATUS_NOT_SUPPORTED;
    };
    let validate = args[6] & NO_KEY_VALIDATION == 0;
    let blob = bytes_at(memory, whole(ctx, args, 4), args[5]);
    let (curve, curve_name, mut x, mut y, d) = match parse_blob(&p, &blob, private, full) {
        Ok(parts) => parts,
        Err(status) => return status,
    };
    match &d {
        Some(d) => {
            // OTW: the private key checked unvalidated too (Windows'
            // unvalidated zero and order not measured).
            let Some((px, py)) = curve.public_of(d) else {
                return STATUS_INVALID_PARAMETER;
            };
            if x.iter().chain(&y).all(|&b| b == 0) {
                (x, y) = (px, py);
            } else if validate && (x != px || y != py) {
                return STATUS_INVALID_PARAMETER;
            }
        }
        None if validate && !curve.on_curve(&x, &y) => return STATUS_INVALID_PARAMETER,
        None => {}
    }
    let k = EcKey { named: p.named, curve: Some(curve), curve_name, finalized: true, d, x, y, dsa: p.dsa };
    store(ctx, memory, out, |s, h, k| drop(s.keys.insert(h, k)), k)
}

/// A key's blob: the legacy or full form, private with its key.
fn blob_of(k: &EcKey, curve: Curve, private: bool, full: bool) -> Vec<u8> {
    let mut blob = magics(curve, private, k.dsa).0.to_le_bytes().to_vec();
    if full {
        blob.extend_from_slice(&curve.parameters());
    } else {
        blob.extend_from_slice(&(curve.size() as u32).to_le_bytes());
    }
    blob.extend_from_slice(&k.x);
    blob.extend_from_slice(&k.y);
    if let (true, Some(d)) = (private, &k.d) {
        blob.extend_from_slice(d);
    }
    blob
}

/// (key, export key, blob type, out, out size, &size, flags): the size
/// first; a public key's private blob STATUS_INVALID_PARAMETER with its
/// public blob's size written.
fn export(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let Some(k) = key(ctx, args[0]) else {
        return STATUS_INVALID_HANDLE;
    };
    let Some(curve) = k.curve else {
        return STATUS_INVALID_PARAMETER;
    };
    if !k.finalized {
        return STATUS_INVALID_HANDLE;
    }
    if args[6] != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let Some((private, full)) = blob_kind(&wide_z_at(memory, whole(ctx, args, 2))) else {
        return STATUS_NOT_SUPPORTED;
    };
    let (out, size_at) = (whole(ctx, args, 3), whole(ctx, args, 5));
    if size_at == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let missing = private && k.d.is_none();
    let blob = blob_of(&k, curve, private && !missing, full);
    let _ = memory.write_u32_at(size_at, blob.len() as u32);
    if missing {
        return STATUS_INVALID_PARAMETER;
    }
    if out == 0 {
        return STATUS_SUCCESS;
    }
    if (args[4] as usize) < blob.len() {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let _ = memory.write_bytes_at(out, &blob);
    STATUS_SUCCESS
}

/// (private key, public key, &secret, flags): the keys of one curve (the
/// private key with itself too); another kind of key STATUS_INVALID_PARAMETER.
fn agree(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let Some(a) = key(ctx, args[0]).filter(|k| k.finalized) else {
        return STATUS_INVALID_HANDLE;
    };
    let Some(b) = key(ctx, args[1]).filter(|k| k.finalized) else {
        return if crate::win32::cng_keys::key(ctx, args[1]).is_some() { STATUS_INVALID_PARAMETER } else { STATUS_INVALID_HANDLE };
    };
    if a.dsa || b.dsa {
        return STATUS_NOT_SUPPORTED;
    }
    let out = whole(ctx, args, 2);
    if args[3] != 0 || out == 0 || a.curve != b.curve {
        return STATUS_INVALID_PARAMETER;
    }
    // Two public keys (Windows faults) or a point off the curve imported
    // unvalidated (Windows multiplies it anyway): OTW refuses them.
    let (Some(curve), Some(d)) = (a.curve, a.d.as_ref()) else {
        return STATUS_INVALID_PARAMETER;
    };
    let Some(z) = curve.agree(d, &b.x, &b.y) else {
        return STATUS_INVALID_PARAMETER;
    };
    store(ctx, memory, out, |s, h, v| drop(s.secrets.insert(h, v)), Secret { z, curve, used: false })
}

/// KDF_HASH_ALGORITHM's hash: its NUL required (else
/// STATUS_INVALID_PARAMETER), the name exact (else STATUS_NOT_SUPPORTED).
fn hash_param(params: &[(u32, Vec<u8>)], default: HashAlg) -> Result<HashAlg, u32> {
    let Some((_, raw)) = params.iter().find(|(t, _)| *t == KDF_HASH_ALGORITHM) else {
        return Ok(default);
    };
    let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let Some(end) = units.iter().position(|&u| u == 0) else {
        return Err(STATUS_INVALID_PARAMETER);
    };
    let name = String::from_utf16_lossy(&units[..end]);
    HashAlg::from_name(&name).filter(|h| h.name() == name).ok_or(STATUS_NOT_SUPPORTED)
}

/// SP800_56A_CONCAT's hash: the curve's (the one named not used).
fn concat_hash(curve: Curve) -> HashAlg {
    match curve {
        Curve::P256 => HashAlg::Sha256,
        Curve::P384 => HashAlg::Sha384,
        Curve::P521 => HashAlg::Sha512,
    }
}

/// A derivation's bytes, and whether they use the secret up.
fn derived(s: &Secret, kdf: &str, params: &[(u32, Vec<u8>)], cap: usize, flags: u32) -> Result<(Vec<u8>, bool), u32> {
    let first = |t: u32| params.iter().find(|(k, _)| *k == t).map(|(_, v)| v.clone());
    let all = |t: u32| params.iter().filter(|(k, _)| *k == t).flat_map(|(_, v)| v.clone()).collect::<Vec<u8>>();
    let z = &s.z;
    // The size of a NULL or empty output: the whole result's.
    let fit = |out: Vec<u8>| if cap == 0 || cap >= out.len() { out } else { out[..cap].to_vec() };
    Ok(match kdf {
        // The secret little-endian; a shorter output its most
        // significant bytes.
        "TRUNCATE" => {
            let le: Vec<u8> = z.iter().rev().copied().collect();
            let keep = if cap == 0 { le.len() } else { cap.min(le.len()) };
            (le[le.len() - keep..].to_vec(), false)
        }
        // hash(prepends || Z || appends), SHA1 by default.
        "HASH" => {
            let h = hash_param(params, HashAlg::Sha1)?;
            (fit(h.digest(&[all(KDF_SECRET_PREPEND), z.clone(), all(KDF_SECRET_APPEND)].concat())), false)
        }
        // HMAC(KDF_HMAC_KEY, prepends || Z || appends), or keyed with Z
        // under KDF_USE_SECRET_AS_HMAC_KEY_FLAG (not both, not neither).
        "HMAC" => {
            let h = hash_param(params, HashAlg::Sha1)?;
            // The size first: a NULL output's before the key is looked at.
            if cap == 0 {
                return Ok((vec![0; h.size()], false));
            }
            let key = match (first(KDF_HMAC_KEY), flags & SECRET_AS_HMAC_KEY != 0) {
                (Some(k), false) => k,
                (None, true) => z.clone(),
                _ => return Err(STATUS_INVALID_PARAMETER),
            };
            (fit(cng_kdf::Hmac::mac(h, &key, &[&all(KDF_SECRET_PREPEND), z, &all(KDF_SECRET_APPEND)])), false)
        }
        // A 48-byte master secret of Z: the label and a 64-byte seed
        // required, the protocol 4 bytes; TLS 1.2's PRF with its hash
        // (SHA256 by default) for every protocol but the old ones.
        "TLS_PRF" => {
            let (Some(label), Some(seed)) = (first(KDF_TLS_PRF_LABEL), first(KDF_TLS_PRF_SEED)) else {
                return Err(STATUS_INVALID_PARAMETER);
            };
            let protocol = match first(KDF_TLS_PRF_PROTOCOL) {
                None => 0,
                Some(v) if v.len() == 4 => u32::from_le_bytes([v[0], v[1], v[2], v[3]]),
                Some(_) => return Err(STATUS_INVALID_PARAMETER),
            };
            if seed.len() != 64 || (cap != 0 && cap != 48) {
                return Err(STATUS_INVALID_PARAMETER);
            }
            let out = if TLS10_PROTOCOLS.contains(&protocol) {
                cng_kdf::tls1_prf(z, &label, &seed, 48)
            } else {
                cng_kdf::tls12_prf(hash_param(params, HashAlg::Sha256)?, z, &label, &seed, 48)
            };
            (out, false)
        }
        // SP 800-56A with the curve's hash: AlgorithmID, PartyUInfo and
        // PartyVInfo required (the first of each), SuppPubInfo and
        // SuppPrivInfo optional; any length (NULL: the hash's); an output
        // uses the secret up.
        "SP800_56A_CONCAT" => {
            let (Some(id), Some(u), Some(v)) = (first(KDF_ALGORITHMID), first(KDF_PARTYUINFO), first(KDF_PARTYVINFO)) else {
                return Err(STATUS_INVALID_PARAMETER);
            };
            let h = concat_hash(s.curve);
            let other = [id, u, v, first(KDF_SUPPPUBINFO).unwrap_or_default(), first(KDF_SUPPPRIVINFO).unwrap_or_default()].concat();
            (cng_kdf::concat_kdf(h, z, &other, if cap == 0 { h.size() } else { cap }), cap != 0)
        }
        // Every HKDF call on an ECDH secret was refused.
        "HKDF" => return Err(STATUS_INVALID_PARAMETER),
        _ => return Err(STATUS_NOT_SUPPORTED),
    })
}

/// (secret, KDF name, parameters, out, out size, &size, flags): a NULL or
/// empty output gives the size.
fn derive(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let Some(s) = state(ctx, |st| st.secrets.get(&args[0]).cloned()) else {
        return STATUS_INVALID_HANDLE;
    };
    let (kdf_at, at, size_at) = (whole(ctx, args, 1), whole(ctx, args, 3), whole(ctx, args, 5));
    if kdf_at == 0 || size_at == 0 || args[6] & !SECRET_AS_HMAC_KEY != 0 || s.used {
        return STATUS_INVALID_PARAMETER;
    }
    let kdf = wide_z_at(memory, kdf_at);
    let params = parameters(memory, whole(ctx, args, 2));
    let cap = if at == 0 { 0 } else { args[4] as usize };
    let (derived_bytes, uses_up) = match derived(&s, &kdf, &params, cap, args[6]) {
        Ok(done) => done,
        Err(status) => return status,
    };
    if cap != 0 {
        let _ = memory.write_bytes_at(at, &derived_bytes);
    }
    if uses_up {
        state(ctx, |st| st.secrets.get_mut(&args[0]).map(|s| s.used = true));
    }
    let _ = memory.write_u32_at(size_at, derived_bytes.len() as u32);
    STATUS_SUCCESS
}

#[cfg(test)]
#[path = "cng_agree_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "cng_agree/high_tests.rs"]
mod high_tests;
