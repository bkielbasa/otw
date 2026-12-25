//! ADVAPI32's CryptoAPI: a provider context (any of the base providers),
//! hash objects for SHA-1, SHA-256, SHA-384, SHA-512 and MD5, and RSA
//! public keys that check signatures (`cryptkey`). Installers check what
//! they unpacked against the hashes in their manifests this way (WiX's
//! Burn: SHA-1); Firefox's updater checks an update's signature (#148):
//! CRYPT32's `CryptImportPublicKeyInfo` makes a key of its certificate,
//! SHA-384 hashes the archive, `CryptVerifySignature` checks.
//!
//! BCRYPT's hashing (CNG: an algorithm provider, hash objects) on the same
//! hashes, and CRYPT32's `CryptBinaryToString` (Base64, hex): Firefox
//! hashes a UserChoice with them when it makes itself the default browser.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::{
    cryptkey::{self, Key, CALG_MD5, CALG_SHA1, CALG_SHA_256, CALG_SHA_384, CALG_SHA_512},
    hash::{base64, Md5},
    security::sha256::Sha256,
    ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt,
};

const HP_ALGID: u32 = 1;
const HP_HASHVAL: u32 = 2;
const HP_HASHSIZE: u32 = 4;

/// CryptGetKeyParam's parameters.
const KP_ALGID: u32 = 7;
const KP_BLOCKLEN: u32 = 8;
const KP_KEYLEN: u32 = 9;

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_MORE_DATA: u32 = 234;
const NTE_BAD_ALGID: u32 = 0x8009_0008;
const NTE_BAD_TYPE: u32 = 0x8009_000A;
/// (0x8009000B is NTE_BAD_KEY_STATE: `fib2152.c crypt hashdata-after-set`
/// gave this one, #2152.)
const NTE_BAD_HASH_STATE: u32 = 0x8009_000C;
const NTE_BAD_FLAGS: u32 = 0x8009_0009;
const NTE_BAD_KEYSET: u32 = 0x8009_0016;
/// CryptSignHash's key specs: AT_KEYEXCHANGE, AT_SIGNATURE.
const AT_KEYEXCHANGE: u32 = 1;
const AT_SIGNATURE: u32 = 2;
/// CRYPT_E_BAD_ENCODE: an encoding other than X.509's.
const CRYPT_E_BAD_ENCODE: u32 = 0x8009_2002;

/// SHA-1, in the core since its tests hash pictures with it (#405).
pub use crate::win32::hash::{sha1, Sha1};

/// A hash being computed, or its value once it was read.
#[derive(Clone, Debug)]
enum Hasher {
    Sha1(Sha1),
    Sha256(Sha256),
    Sha384(sha2::Sha384),
    Sha512(sha2::Sha512),
    Md5(Md5),
}

#[derive(Clone, Debug)]
struct Hash {
    algorithm: u32,
    hasher: Hasher,
    /// Set when the value was read: no more data may be added.
    value: Option<Vec<u8>>,
}

impl Hash {
    fn new(algorithm: u32) -> Option<Self> {
        use sha2::Digest;
        let hasher = match algorithm {
            CALG_SHA1 => Hasher::Sha1(Sha1::new()),
            CALG_SHA_256 => Hasher::Sha256(Sha256::new()),
            CALG_SHA_384 => Hasher::Sha384(sha2::Sha384::new()),
            CALG_SHA_512 => Hasher::Sha512(sha2::Sha512::new()),
            CALG_MD5 => Hasher::Md5(Md5::default()),
            _ => return None,
        };
        Some(Self { algorithm, hasher, value: None })
    }

    fn size(&self) -> u32 {
        match self.algorithm {
            CALG_SHA1 => 20,
            CALG_SHA_256 => 32,
            CALG_SHA_384 => 48,
            CALG_SHA_512 => 64,
            _ => 16,
        }
    }

    fn update(&mut self, data: &[u8]) -> bool {
        use sha2::Digest;
        if self.value.is_some() {
            return false;
        }
        match &mut self.hasher {
            Hasher::Sha1(h) => h.update(data),
            Hasher::Sha256(h) => h.update(data),
            Hasher::Sha384(h) => h.update(data),
            Hasher::Sha512(h) => h.update(data),
            Hasher::Md5(h) => h.update(data),
        }
        true
    }

    fn value(&mut self) -> Vec<u8> {
        use sha2::Digest;
        if self.value.is_none() {
            self.value = Some(match self.hasher.clone() {
                Hasher::Sha1(h) => h.finish().to_vec(),
                Hasher::Sha256(h) => h.finish().to_vec(),
                Hasher::Sha384(h) => h.finalize().to_vec(),
                Hasher::Sha512(h) => h.finalize().to_vec(),
                Hasher::Md5(h) => h.finish().to_vec(),
            });
        }
        self.value.clone().unwrap_or_default()
    }
}

#[derive(Debug, Default)]
pub struct CryptState {
    providers: HashMap<u32, ()>,
    hashes: HashMap<u32, Hash>,
    /// RSA public keys (CryptImportPublicKeyInfo).
    keys: HashMap<u32, Key>,
    /// CNG algorithm providers: their algorithm (a CALG).
    algorithms: HashMap<u32, u32>,
}

/// CRYPT32's functions served here, with their argument counts.
fn crypt32_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CryptBinaryToStringA" | "CryptBinaryToStringW" => 5,
        "CryptImportPublicKeyInfo" => 4,
        "CryptImportPublicKeyInfoEx" => 7,
        // CRYPT32's private thread-local slots (CRYPTNET.DLL, SCHANNEL.DLL).
        "I_CryptAllocTls" => 0,
        "I_CryptGetTls" | "I_CryptDetachTls" => 1,
        "I_CryptSetTls" | "I_CryptFreeTls" => 2,
        _ => return None,
    })
}

/// I_CryptAllocTls and the others: KERNEL32's thread-local storage under
/// CRYPT32's names, as Windows' are. I_CryptDetachTls gives the thread's
/// value and clears it; I_CryptFreeTls takes a second, unused argument.
fn crypt_tls(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let mut kernel32 = |function: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName(function.into()), args, 0)
            .map_or(0, |outcome| outcome.value)
    };
    match name {
        "I_CryptAllocTls" => kernel32("TlsAlloc", &[]),
        "I_CryptGetTls" => kernel32("TlsGetValue", &args[..1]),
        "I_CryptSetTls" => kernel32("TlsSetValue", &args[..2]),
        "I_CryptFreeTls" => kernel32("TlsFree", &args[..1]),
        _ => {
            let value = kernel32("TlsGetValue", &args[..1]);
            kernel32("TlsSetValue", &[args[0], 0]);
            value
        }
    }
}

/// The functions of `dll` served here, with their argument counts.
pub fn serves(dll: &str, name: &str) -> Option<usize> {
    // On the stack: looked at on every system call (#390).
    match crate::win32::AsciiLower::new(dll).as_str() {
        "advapi32.dll" => arg_count(name),
        "bcrypt.dll" => cng_arg_count(name),
        "crypt32.dll" => crypt32_arg_count(name)
            .or_else(|| crate::win32::register::arg_count(dll, name))
            .or_else(|| crate::win32::crypt32_private::arg_count(name))
            .or_else(|| crate::win32::crypt32_string::arg_count(name))
            .or_else(|| crate::win32::crypt32_oid::arg_count(name))
            .or_else(|| crate::win32::crypt32_oidfunc::arg_count(name)),
        "wintrust.dll" => crate::win32::register::arg_count(dll, name),
        _ => None,
    }
}

fn cng_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "BCryptDestroyHash" | "BCryptGetFipsAlgorithmMode" => 1,
        "BCryptCloseAlgorithmProvider" => 2,
        "BCryptOpenAlgorithmProvider" | "BCryptHashData" | "BCryptFinishHash" => 4,
        "BCryptDuplicateHash" => 5,
        "BCryptGetProperty" => 6,
        "BCryptCreateHash" | "BCryptHash" => 7,
        // The symmetric keys, KDFs and HMACs (#1611).
        // The configuration contexts (#1884).
        _ => return crate::win32::cng_keys::arg_count(name).or_else(|| crate::win32::cng_context::arg_count(name)),
    })
}

const STATUS_SUCCESS: u32 = 0;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_BUFFER_TOO_SMALL: u32 = 0xC000_0023;
const STATUS_NOT_SUPPORTED: u32 = 0xC000_00BB;
const STATUS_NOT_FOUND: u32 = 0xC000_0225;

/// A CNG algorithm name's CALG (`MD5`, `SHA1`, `SHA256`, `SHA384`, `SHA512`).
fn cng_algorithm(name: &str) -> Option<u32> {
    match name.to_ascii_uppercase().as_str() {
        "MD5" => Some(CALG_MD5),
        "SHA1" => Some(CALG_SHA1),
        "SHA256" => Some(CALG_SHA_256),
        "SHA384" => Some(CALG_SHA_384),
        "SHA512" => Some(CALG_SHA_512),
        _ => None,
    }
}

/// The algorithm of a provider handle: one BCryptOpenAlgorithmProvider
/// gave, or one of Windows 10's pseudo-handles (BCRYPT_MD5_ALG_HANDLE
/// 0x21, SHA1 0x31, SHA256 0x41, SHA384 0x51, SHA512 0x61), which need no
/// opening: .NET 8 hashes with them (SHA256.HashData, IncrementalHash).
pub(crate) fn provider_algorithm(ctx: &ApiContext, handle: u32) -> Option<u32> {
    match handle {
        0x21 => Some(CALG_MD5),
        0x31 => Some(CALG_SHA1),
        0x41 => Some(CALG_SHA_256),
        0x51 => Some(CALG_SHA_384),
        0x61 => Some(CALG_SHA_512),
        _ => ctx.shared.borrow().ext.get::<CryptState>().algorithms.get(&handle).copied(),
    }
}

fn wide_text(memory: &mut dyn GuestMemory, va: u64) -> String {
    if va == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, va))
}

/// BCRYPT's hashing. Every function returns an NTSTATUS.
fn cng(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    if let Some(status) = crate::win32::cng_context::call(ctx, memory, name, args) {
        return status;
    }
    // The rest take a provider, hash, key or secret first: OTW's are
    // below 4 GiB, so one above is none of them, though its low half may
    // be one, which it must not use or destroy (STATUS_INVALID_HANDLE, as
    // BCRYPT documents for a handle that is not valid, #2028).
    if !matches!(name, "BCryptOpenAlgorithmProvider" | "BCryptGetFipsAlgorithmMode") && crate::win32::x64::whole_arg(ctx, args, 0) > u64::from(u32::MAX) {
        return STATUS_INVALID_HANDLE;
    }
    if let Some(status) = crate::win32::cng_keys::call(ctx, memory, name, args) {
        return status;
    }
    // A 64-bit program's buffers and outs whole: they may be above 4 GiB
    // (#2065).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    match name {
        // (&enabled): FIPS mode is off, as on a Windows with no
        // FipsAlgorithmPolicy set. The .NET Framework asks before its
        // first use of cryptography (CryptoConfig.AllowOnlyFipsAlgorithms).
        "BCryptGetFipsAlgorithmMode" => {
            if arg(0) == 0 {
                return STATUS_INVALID_PARAMETER;
            }
            let _ = memory.write_bytes_at(arg(0), &[0]);
            STATUS_SUCCESS
        }
        // (&algorithm, id, implementation, flags): the hashes; HMAC and
        // the ciphers are `cng_keys`'.
        "BCryptOpenAlgorithmProvider" => {
            let Some(algorithm) = cng_algorithm(&wide_text(memory, arg(1))) else {
                return STATUS_NOT_FOUND;
            };
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().algorithms.insert(handle, algorithm);
            let _ = memory.write_ptr_at(arg(0), u64::from(handle));
            STATUS_SUCCESS
        }
        "BCryptCloseAlgorithmProvider" => match ctx.shared.borrow_mut().ext.get_mut::<CryptState>().algorithms.remove(&args[0]) {
            Some(_) => STATUS_SUCCESS,
            None => STATUS_INVALID_HANDLE,
        },
        // (object, property, out, out size, &size, flags): of a provider
        // or of a hash.
        "BCryptGetProperty" => {
            let algorithm = provider_algorithm(ctx, args[0]).or_else(|| ctx.shared.borrow().ext.get::<CryptState>().hashes.get(&args[0]).map(|h| h.algorithm));
            let Some(algorithm) = algorithm else {
                return STATUS_INVALID_HANDLE;
            };
            let value: u32 = match wide_text(memory, arg(1)).as_str() {
                "HashDigestLength" => Hash::new(algorithm).map_or(0, |h| h.size()),
                // The caller's buffer for the hash object (not used).
                "ObjectLength" | "BlockLength" | "HashBlockLength" => 64,
                _ => return STATUS_NOT_SUPPORTED,
            };
            if arg(4) != 0 {
                let _ = memory.write_u32_at(arg(4), 4);
            }
            if arg(2) == 0 {
                return STATUS_SUCCESS;
            }
            if args[3] < 4 {
                return STATUS_BUFFER_TOO_SMALL;
            }
            let _ = memory.write_u32_at(arg(2), value);
            STATUS_SUCCESS
        }
        // (algorithm, &hash, object, object size, secret, secret size,
        // flags): a keyed hash (HMAC) is `cng_hmac`'s.
        "BCryptCreateHash" => {
            let Some(algorithm) = provider_algorithm(ctx, args[0]) else {
                return STATUS_INVALID_HANDLE;
            };
            // A secret needs an HMAC provider (`cng_hmac`'s).
            if args[5] != 0 {
                return STATUS_INVALID_PARAMETER;
            }
            let Some(hash) = Hash::new(algorithm) else {
                return STATUS_NOT_SUPPORTED;
            };
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(handle, hash);
            let _ = memory.write_ptr_at(arg(1), u64::from(handle));
            STATUS_SUCCESS
        }
        // (algorithm, secret, secret size, input, input size, out, out
        // size): a hash in one call (Windows 10), as .NET 8's
        // SHA256.HashData makes it (ILSpy names its single-instance mutex
        // with it, #58). The size must be the digest's; no keyed hash.
        "BCryptHash" => {
            let Some(mut hash) = provider_algorithm(ctx, args[0]).and_then(Hash::new) else {
                return STATUS_INVALID_HANDLE;
            };
            if arg(2) != 0 {
                return STATUS_INVALID_PARAMETER;
            }
            if args[6] != hash.size() {
                return STATUS_INVALID_PARAMETER;
            }
            let data = if args[4] == 0 { Vec::new() } else { memory.read_bytes_at(arg(3), args[4] as usize).unwrap_or_default() };
            hash.update(&data);
            let _ = memory.write_bytes_at(arg(5), &hash.value());
            STATUS_SUCCESS
        }
        // (hash, &copy, object, object size, flags)
        "BCryptDuplicateHash" => {
            let Some(hash) = ctx.shared.borrow().ext.get::<CryptState>().hashes.get(&args[0]).cloned() else {
                return STATUS_INVALID_HANDLE;
            };
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(handle, hash);
            let _ = memory.write_ptr_at(arg(1), u64::from(handle));
            STATUS_SUCCESS
        }
        // (hash, data, size, flags)
        "BCryptHashData" => {
            let data = memory.read_bytes_at(arg(1), args[2] as usize).unwrap_or_default();
            match ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.get_mut(&args[0]).map(|hash| hash.update(&data)) {
                Some(true) => STATUS_SUCCESS,
                Some(false) => STATUS_INVALID_PARAMETER,
                None => STATUS_INVALID_HANDLE,
            }
        }
        // (hash, out, size, flags): the size is the digest's.
        "BCryptFinishHash" => {
            let Some(mut hash) = ctx.shared.borrow().ext.get::<CryptState>().hashes.get(&args[0]).cloned() else {
                return STATUS_INVALID_HANDLE;
            };
            if args[2] != hash.size() {
                return STATUS_INVALID_PARAMETER;
            }
            let value = hash.value();
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(args[0], hash);
            let _ = memory.write_bytes_at(arg(1), &value);
            STATUS_SUCCESS
        }
        "BCryptDestroyHash" => match ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.remove(&args[0]) {
            Some(_) => STATUS_SUCCESS,
            None => STATUS_INVALID_HANDLE,
        },
        _ => STATUS_NOT_SUPPORTED,
    }
}

const CRYPT_STRING_BASE64: u32 = 0x1;
const CRYPT_STRING_HEX: u32 = 0x4;
const CRYPT_STRING_HEXRAW: u32 = 0xC;
const CRYPT_STRING_NOCR: u32 = 0x8000_0000;
const CRYPT_STRING_NOCRLF: u32 = 0x4000_0000;

/// What `CryptBinaryToString` makes of `bytes` with `flags`, or None for
/// a format not served.
pub fn binary_to_string(bytes: &[u8], flags: u32) -> Option<String> {
    let eol = if flags & CRYPT_STRING_NOCRLF != 0 {
        ""
    } else if flags & CRYPT_STRING_NOCR != 0 {
        "\n"
    } else {
        "\r\n"
    };
    let mut out = String::new();
    match flags & 0xFFFF {
        // In lines of 64 characters, each ended.
        CRYPT_STRING_BASE64 => {
            for line in base64(bytes).as_bytes().chunks(64) {
                out.push_str(core::str::from_utf8(line).unwrap_or_default());
                out.push_str(eol);
            }
        }
        CRYPT_STRING_HEXRAW => {
            out.extend(bytes.iter().map(|b| format!("{b:02x}")));
            out.push_str(eol);
        }
        // Bytes separated by spaces, 16 to a line.
        CRYPT_STRING_HEX => {
            for line in bytes.chunks(16) {
                out.push_str(&line.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "));
                out.push_str(eol);
            }
        }
        _ => return None,
    }
    Some(out)
}

/// CryptBinaryToString(bytes, size, flags, out, &length): without `out`,
/// the length needed with the terminator; with it, the length written
/// without.
fn binary_to_string_api(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, args: &[u32]) -> u32 {
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        0
    };
    // A 64-bit program's buffers whole (#2065).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let (out, length) = (arg(3), arg(4));
    if length == 0 {
        return fail(87); // ERROR_INVALID_PARAMETER
    }
    let bytes = memory.read_bytes_at(arg(0), args[1] as usize).unwrap_or_default();
    let Some(text) = binary_to_string(&bytes, args[2]) else {
        return fail(87);
    };
    let needed = text.len() as u32 + 1;
    if out == 0 {
        let _ = memory.write_u32_at(length, needed);
        return 1;
    }
    if memory.read_u32_at(length).unwrap_or(0) < needed {
        let _ = memory.write_u32_at(length, needed);
        return fail(234); // ERROR_MORE_DATA
    }
    if wide {
        let units: Vec<u16> = text.encode_utf16().collect();
        crate::win32::unicode::write_wide_at(memory, out, &units, true);
    } else {
        let _ = memory.write_bytes_at(out, &[text.as_bytes(), b"\0"].concat());
    }
    let _ = memory.write_u32_at(length, needed - 1);
    1
}

/// CRYPT32's CryptImportPublicKeyInfo(provider, encoding, &info, &key)
/// and CryptImportPublicKeyInfoEx(provider, encoding, &info, algorithm,
/// flags, aux, &key): a key of a CERT_PUBLIC_KEY_INFO (an algorithm
/// identifier, then the key's bits), as a certificate's CERT_INFO holds
/// it. RSA keys only.
fn import_public_key_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], ex: bool) -> u32 {
    // A 64-bit program's CERT_PUBLIC_KEY_INFO and out whole (#2065).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let (provider, encoding, info) = (args[0], args[1], arg(2));
    let (algorithm, out) = if ex { (args[3], arg(6)) } else { (0, arg(3)) };
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        0
    };
    if !ctx.shared.borrow().ext.get::<CryptState>().providers.contains_key(&provider) {
        return fail(ERROR_INVALID_HANDLE);
    }
    // X509_ASN_ENCODING, with or without PKCS_7_ASN_ENCODING.
    if encoding & 0xFFFF != 1 {
        return fail(CRYPT_E_BAD_ENCODE);
    }
    if info == 0 || out == 0 {
        return fail(ERROR_INVALID_PARAMETER);
    }
    // { LPSTR pszObjId; CRYPT_OBJID_BLOB Parameters { cbData, pbData } }
    // Algorithm, then CRYPT_BIT_STRING PublicKey { cbData, pbData,
    // cUnusedBits }; pointers of the process's size, whole.
    let p = u64::from(memory.ptr_size());
    let oid_at = memory.read_ptr_at(info).unwrap_or(0);
    let oid = read_ansi(memory, oid_at);
    let size = memory.read_u32_at(info + 3 * p).unwrap_or(0);
    let bits_at = memory.read_ptr_at(info + 4 * p).unwrap_or(0);
    if bits_at == 0 || size > 0x1_0000 {
        return fail(cryptkey::CRYPT_E_ASN1_BADTAG);
    }
    let bits = memory.read_bytes_at(bits_at, size as usize).unwrap_or_default();
    let key = match cryptkey::import_public_key_info(&oid, &bits, algorithm) {
        Ok(key) => key,
        Err(code) => return fail(code),
    };
    let handle = new_handle(ctx);
    ctx.shared.borrow_mut().ext.get_mut::<CryptState>().keys.insert(handle, key);
    let _ = memory.write_ptr_at(out, u64::from(handle));
    1
}

/// A terminated ANSI string (an OID's dotted text).
fn read_ansi(memory: &mut dyn GuestMemory, at: u64) -> String {
    let mut text = Vec::new();
    while at != 0 && text.len() < 256 {
        match memory.read_bytes_at(at + text.len() as u64, 1).and_then(|b| b.first().copied()) {
            Some(0) | None => break,
            Some(byte) => text.push(byte),
        }
    }
    String::from_utf8_lossy(&text).into_owned()
}

/// A function `serves` names for `dll`.
pub fn dispatch_for(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = serves(dll, name)?;
    if args.len() < count {
        return None;
    }
    if cng_arg_count(name).is_some() {
        return Some(ApiOutcome::new(cng(ctx, memory, name, args), count));
    }
    if crate::win32::register::arg_count(dll, name).is_some() {
        return crate::win32::register::call(ctx, memory, dll, name, args);
    }
    if crate::win32::crypt32_private::arg_count(name).is_some() {
        return crate::win32::crypt32_private::call(ctx, memory, name, args);
    }
    if crate::win32::crypt32_string::arg_count(name).is_some() {
        return crate::win32::crypt32_string::call(ctx, memory, name, args);
    }
    if crate::win32::crypt32_oid::arg_count(name).is_some() {
        return crate::win32::crypt32_oid::call(ctx, memory, name, args);
    }
    if crate::win32::crypt32_oidfunc::arg_count(name).is_some() {
        return crate::win32::crypt32_oidfunc::call(ctx, memory, name, args);
    }
    match name {
        "CryptBinaryToStringA" => Some(ApiOutcome::new(binary_to_string_api(ctx, memory, false, args), count)),
        "CryptBinaryToStringW" => Some(ApiOutcome::new(binary_to_string_api(ctx, memory, true, args), count)),
        "CryptImportPublicKeyInfo" => Some(ApiOutcome::new(import_public_key_info(ctx, memory, args, false), count)),
        "CryptImportPublicKeyInfoEx" => Some(ApiOutcome::new(import_public_key_info(ctx, memory, args, true), count)),
        "I_CryptAllocTls" | "I_CryptGetTls" | "I_CryptDetachTls" | "I_CryptSetTls" | "I_CryptFreeTls" => {
            Some(ApiOutcome::new(crypt_tls(ctx, memory, name, args), count))
        }
        _ => dispatch(ctx, memory, name, args),
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CryptVerifySignatureA" | "CryptVerifySignatureW" | "CryptImportKey" | "CryptExportKey" | "CryptSignHashA" | "CryptSignHashW" => 6,
        "CryptSetHashParam" => 4,
        "CryptAcquireContextW" | "CryptAcquireContextA" | "CryptCreateHash" | "CryptGetHashParam" | "CryptGetKeyParam"
        | "CryptGetDefaultProviderW" | "CryptGetDefaultProviderA" => 5,
        "CryptHashData" | "CryptDuplicateHash" => 4,
        "CryptGenRandom" => 3,
        "CryptReleaseContext" => 2,
        "CryptDestroyHash" | "CryptDestroyKey" => 1,
        _ => return None,
    })
}

/// The provider Windows names as the default of a provider type
/// (HKLM\SOFTWARE\Microsoft\Cryptography\Defaults\Provider Types; the
/// names Windows 11 gave: otw-win32-core's testdata/netfx443-windows.txt).
fn default_provider(kind: u32) -> Option<&'static str> {
    Some(match kind {
        1 => "Microsoft Strong Cryptographic Provider",               // PROV_RSA_FULL
        3 => "Microsoft Base DSS Cryptographic Provider",             // PROV_DSS
        12 => "Microsoft RSA SChannel Cryptographic Provider",        // PROV_RSA_SCHANNEL
        13 => "Microsoft Enhanced DSS and Diffie-Hellman Cryptographic Provider", // PROV_DSS_DH
        24 => "Microsoft Enhanced RSA and AES Cryptographic Provider", // PROV_RSA_AES
        _ => return None,
    })
}

fn new_handle(ctx: &ApiContext) -> u32 {
    // None of BCRYPT's pseudo-handles (0x201 is DES_ECB's, #1611).
    crate::win32::cng_keys::new_handle(ctx)
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        Some(ApiOutcome::new(0, count))
    };
    // A 64-bit program's buffers and outs whole: they may be above 4 GiB
    // (#2065).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    // The rest take a provider, hash or key first: OTW's are below 4 GiB,
    // so one above is none of them, though its low half may be one, which
    // it must not use, release or destroy (ERROR_INVALID_HANDLE, as for
    // any handle it never gave, #2028).
    if !matches!(name, "CryptAcquireContextW" | "CryptAcquireContextA" | "CryptGetDefaultProviderW" | "CryptGetDefaultProviderA") && arg(0) > u64::from(u32::MAX) {
        return fail(ERROR_INVALID_HANDLE);
    }
    match name {
        // (&provider, container, provider name, type, flags): any type of
        // provider hashes; CRYPT_DELETEKEYSET (0x10) deletes nothing.
        "CryptAcquireContextW" | "CryptAcquireContextA" => {
            if args[4] & 0x10 != 0 {
                return ok(1);
            }
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().providers.insert(handle, ());
            let _ = memory.write_ptr_at(arg(0), u64::from(handle));
            ok(1)
        }
        // (type, reserved, flags, name, &size in bytes): the default
        // provider's name; with no buffer, its size. The .NET Framework
        // asks for PROV_RSA_FULL's before it hashes.
        "CryptGetDefaultProviderW" | "CryptGetDefaultProviderA" => {
            let Some(provider) = default_provider(args[0]) else {
                return fail(87); // ERROR_INVALID_PARAMETER, the size left alone
            };
            let bytes: Vec<u8> = if name.ends_with('W') {
                provider.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
            } else {
                provider.bytes().chain([0]).collect()
            };
            let room = memory.read_u32_at(arg(4)).unwrap_or(0);
            let _ = memory.write_u32_at(arg(4), bytes.len() as u32);
            if arg(3) == 0 {
                return ok(1);
            }
            if (room as usize) < bytes.len() {
                return fail(234); // ERROR_MORE_DATA
            }
            let _ = memory.write_bytes_at(arg(3), &bytes);
            ok(1)
        }
        "CryptReleaseContext" => {
            if ctx.shared.borrow_mut().ext.get_mut::<CryptState>().providers.remove(&args[0]).is_none() {
                return fail(ERROR_INVALID_HANDLE);
            }
            ok(1)
        }
        // (provider, length, buffer): the system's random bytes (VLC's
        // vlc_rand_bytes, for its random play order and its keys).
        "CryptGenRandom" => {
            if !ctx.shared.borrow().ext.get::<CryptState>().providers.contains_key(&args[0]) {
                return fail(ERROR_INVALID_HANDLE);
            }
            if crate::win32::nt::write_random(memory, arg(2), u64::from(args[1])).is_none() {
                return fail(87); // ERROR_INVALID_PARAMETER
            }
            ok(1)
        }
        // (provider, algorithm, key, flags, &hash)
        "CryptCreateHash" => {
            if !ctx.shared.borrow().ext.get::<CryptState>().providers.contains_key(&args[0]) {
                return fail(ERROR_INVALID_HANDLE);
            }
            let Some(hash) = Hash::new(args[1]) else {
                return fail(NTE_BAD_ALGID);
            };
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(handle, hash);
            let _ = memory.write_ptr_at(arg(4), u64::from(handle));
            ok(1)
        }
        // (hash, reserved, flags, &copy)
        "CryptDuplicateHash" => {
            let Some(hash) = ctx.shared.borrow().ext.get::<CryptState>().hashes.get(&args[0]).cloned() else {
                return fail(ERROR_INVALID_HANDLE);
            };
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(handle, hash);
            let _ = memory.write_ptr_at(arg(3), u64::from(handle));
            ok(1)
        }
        // (hash, data, length, flags)
        "CryptHashData" => {
            let data = memory.read_bytes_at(arg(1), args[2] as usize).unwrap_or_default();
            let mut shared = ctx.shared.borrow_mut();
            let Some(hash) = shared.ext.get_mut::<CryptState>().hashes.get_mut(&args[0]) else {
                drop(shared);
                return fail(ERROR_INVALID_HANDLE);
            };
            if !hash.update(&data) {
                drop(shared);
                return fail(NTE_BAD_HASH_STATE);
            }
            ok(1)
        }
        // (hash, parameter, data, &length, flags)
        "CryptGetHashParam" => {
            let Some(mut hash) = ctx.shared.borrow().ext.get::<CryptState>().hashes.get(&args[0]).cloned() else {
                return fail(ERROR_INVALID_HANDLE);
            };
            let bytes = match args[1] {
                HP_ALGID => hash.algorithm.to_le_bytes().to_vec(),
                HP_HASHSIZE => hash.size().to_le_bytes().to_vec(),
                HP_HASHVAL => hash.value(),
                _ => return fail(NTE_BAD_TYPE),
            };
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(args[0], hash);
            let room = memory.read_u32_at(arg(3)).unwrap_or(0) as usize;
            let _ = memory.write_u32_at(arg(3), bytes.len() as u32);
            if arg(2) == 0 {
                return ok(1);
            }
            if room < bytes.len() {
                return fail(ERROR_MORE_DATA);
            }
            let _ = memory.write_bytes_at(arg(2), &bytes);
            ok(1)
        }
        // (hash, parameter, data, flags) (#2152, `fib2152.c crypt`): the
        // value HP_HASHVAL gives, set (no data may be hashed after it, as
        // after a value read); no other parameter of a plain hash's
        // (HP_HMAC_INFO is an HMAC's): NTE_BAD_TYPE. A NULL hash or data:
        // ERROR_INVALID_PARAMETER.
        "CryptSetHashParam" => {
            if args[0] == 0 || arg(2) == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let Some(mut hash) = ctx.shared.borrow().ext.get::<CryptState>().hashes.get(&args[0]).cloned() else {
                return fail(ERROR_INVALID_HANDLE);
            };
            if args[3] != 0 {
                return fail(NTE_BAD_FLAGS);
            }
            if args[1] != HP_HASHVAL {
                return fail(NTE_BAD_TYPE);
            }
            hash.value = Some(memory.read_bytes_at(arg(2), hash.size() as usize).unwrap_or_default());
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(args[0], hash);
            ok(1)
        }
        // (hash, key spec, description, flags, signature, &length)
        // (#2152): the provider's key pair of that spec signs; OTW's
        // providers hold none, as a CRYPT_VERIFYCONTEXT one holds none:
        // NTE_BAD_KEYSET, the length left alone. A spec other than
        // AT_KEYEXCHANGE and AT_SIGNATURE: NTE_BAD_ALGID; a flag other
        // than CRYPT_NOHASHOID, CRYPT_TYPE2_FORMAT and CRYPT_X931_FORMAT:
        // NTE_BAD_FLAGS; a NULL hash: ERROR_INVALID_PARAMETER.
        "CryptSignHashA" | "CryptSignHashW" => {
            if args[0] == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            if !ctx.shared.borrow().ext.get::<CryptState>().hashes.contains_key(&args[0]) {
                return fail(ERROR_INVALID_HANDLE);
            }
            if args[3] & !0x7 != 0 {
                return fail(NTE_BAD_FLAGS);
            }
            if args[1] != AT_KEYEXCHANGE && args[1] != AT_SIGNATURE {
                return fail(NTE_BAD_ALGID);
            }
            fail(NTE_BAD_KEYSET)
        }
        // (hash, signature, length, key, description, flags): the
        // signature, little-endian, is the key's RSA PKCS#1 v1.5 signature
        // of the hash's value. The hash is finished by it.
        "CryptVerifySignatureA" | "CryptVerifySignatureW" => {
            let Some(mut hash) = ctx.shared.borrow().ext.get::<CryptState>().hashes.get(&args[0]).cloned() else {
                return fail(ERROR_INVALID_HANDLE);
            };
            let Some(key) = ctx.shared.borrow().ext.get::<CryptState>().keys.get(&args[3]).cloned() else {
                return fail(ERROR_INVALID_HANDLE);
            };
            if arg(1) == 0 || args[2] > 0x1_0000 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let signature = memory.read_bytes_at(arg(1), args[2] as usize).unwrap_or_default();
            let digest = hash.value();
            let algorithm = hash.algorithm;
            ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.insert(args[0], hash);
            match cryptkey::verify_signature(&key, algorithm, &digest, &signature, args[5]) {
                Ok(()) => ok(1),
                Err(code) => fail(code),
            }
        }
        // (provider, blob, length, key to decrypt it with, flags, &key):
        // RSA public keys (`cryptkey::import_key_blob`).
        "CryptImportKey" => {
            if !ctx.shared.borrow().ext.get::<CryptState>().providers.contains_key(&args[0]) {
                return fail(ERROR_INVALID_HANDLE);
            }
            if arg(1) == 0 || args[2] > 0x1_0000 || arg(5) == 0 {
                return fail(ERROR_INVALID_PARAMETER);
            }
            let blob = memory.read_bytes_at(arg(1), args[2] as usize).unwrap_or_default();
            match cryptkey::import_key_blob(&blob) {
                Ok(key) => {
                    let handle = new_handle(ctx);
                    ctx.shared.borrow_mut().ext.get_mut::<CryptState>().keys.insert(handle, key);
                    let _ = memory.write_ptr_at(arg(5), u64::from(handle));
                    ok(1)
                }
                Err(code) => fail(code),
            }
        }
        // (key, key to encrypt it with, blob type, flags, data, &length):
        // a public key's PUBLICKEYBLOB.
        "CryptExportKey" => {
            let Some(key) = ctx.shared.borrow().ext.get::<CryptState>().keys.get(&args[0]).cloned() else {
                return fail(ERROR_INVALID_HANDLE);
            };
            if args[2] != u32::from(cryptkey::PUBLICKEYBLOB) {
                return fail(cryptkey::NTE_BAD_TYPE);
            }
            let blob = cryptkey::public_key_blob(&key);
            let room = memory.read_u32_at(arg(5)).unwrap_or(0) as usize;
            let _ = memory.write_u32_at(arg(5), blob.len() as u32);
            if arg(4) == 0 {
                return ok(1);
            }
            if room < blob.len() {
                return fail(ERROR_MORE_DATA);
            }
            let _ = memory.write_bytes_at(arg(4), &blob);
            ok(1)
        }
        // (key, parameter, data, &length, flags)
        "CryptGetKeyParam" => {
            let Some(key) = ctx.shared.borrow().ext.get::<CryptState>().keys.get(&args[0]).cloned() else {
                return fail(ERROR_INVALID_HANDLE);
            };
            let value = match args[1] {
                KP_ALGID => key.algorithm,
                KP_KEYLEN | KP_BLOCKLEN => key.bits(),
                _ => return fail(NTE_BAD_TYPE),
            };
            let room = memory.read_u32_at(arg(3)).unwrap_or(0);
            let _ = memory.write_u32_at(arg(3), 4);
            if arg(2) == 0 {
                return ok(1);
            }
            if room < 4 {
                return fail(ERROR_MORE_DATA);
            }
            let _ = memory.write_u32_at(arg(2), value);
            ok(1)
        }
        "CryptDestroyKey" => {
            if ctx.shared.borrow_mut().ext.get_mut::<CryptState>().keys.remove(&args[0]).is_none() {
                return fail(ERROR_INVALID_HANDLE);
            }
            ok(1)
        }
        "CryptDestroyHash" => {
            if ctx.shared.borrow_mut().ext.get_mut::<CryptState>().hashes.remove(&args[0]).is_none() {
                return fail(ERROR_INVALID_HANDLE);
            }
            ok(1)
        }
        _ => None,
    }
}

/// Cryptography (#401): CryptoAPI and CNG by name (ADVAPI32, BCRYPT,
/// CRYPT32), and `nt6`'s WinTrust and newer CRYPT32 functions,
/// registered with the core; Authenticode for the elevation prompt.
pub struct Crypto;

/// What `leaves` registers.
pub static DLL: Crypto = Crypto;

impl crate::win32::dlls::Dll for Crypto {
    fn name(&self) -> &'static str {
        "crypto"
    }

    fn order(&self) -> u8 {
        80
    }

    fn arg_count32(&self, dll: &str, name: &str) -> crate::win32::dlls::Answer<usize> {
        serves(dll, name).map(Some)
    }

    fn call32(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], _caller: u32) -> crate::win32::dlls::Answer<ApiOutcome> {
        serves(dll, name).map(|_| dispatch_for(ctx, memory, dll, name, args))
    }

    fn nt6_arg_count(&self, name: &str) -> Option<usize> {
        use crate::win32::nt6::{credman, crypt, dpapi, ncrypt, wintrust};
        wintrust::arg_count(name)
            .or_else(|| crypt::arg_count(name))
            .or_else(|| dpapi::arg_count(name))
            .or_else(|| credman::arg_count(name))
            .or_else(|| ncrypt::arg_count(name))
    }

    fn nt6_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
        use crate::win32::nt6::{credman, crypt, dpapi, ncrypt, wintrust};
        wintrust::call(ctx, memory, name, a)
            .or_else(|| crypt::call(ctx, memory, name, a))
            .or_else(|| dpapi::call(ctx, memory, name, a))
            .or_else(|| credman::call(ctx, memory, name, a))
            .or_else(|| ncrypt::call(ctx, memory, name, a))
    }

    fn nt6_for_32_bit(&self, name: &str) -> bool {
        // The stores too: Windows 9x programs open them (IE5's setup runs
        // `rundll32` on a DLL that calls CertOpenSystemStoreA, #388).
        // DPAPI and the Credential Manager (#1053): written for both.
        use crate::win32::nt6::{credman, crypt, dpapi, ncrypt, wintrust};
        wintrust::FUNCTIONS.contains(&name)
            || crypt::arg_count(name).is_some()
            || dpapi::arg_count(name).is_some()
            || credman::arg_count(name).is_some()
            || ncrypt::FUNCTIONS.contains(&name)
    }

    fn publisher(&self, file: &[u8]) -> Option<String> {
        crate::win32::trust::publisher(file)
    }
}

#[cfg(test)]
#[path = "cryptapi_high_tests.rs"]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::Sparse;

    #[test]
    fn cryptography_reaches_it_through_the_dll_registry() {
        // CryptoAPI registers with the core (#401): ADVAPI32's, BCRYPT's
        // and CRYPT32's functions by name, `nt6`'s WinTrust for 32-bit
        // programs too; the providers in the leaf's state.
        use crate::kernel::pe::ImportName;
        use crate::win32::nt6::testing::{call32, x86};
        let (ctx, mut m) = x86();
        assert_eq!(crate::win32::arg_count("ADVAPI32.dll", &ImportName::ByName("CryptAcquireContextA".into())), Some(5));
        assert_eq!(crate::win32::arg_count("crypt32.dll", &ImportName::ByName("CryptBinaryToStringA".into())), Some(5));
        assert_eq!(call32(&ctx, &mut m, "ADVAPI32.dll", "CryptAcquireContextA", &[0x100, 0, 0, 1, 0xF000_0000]), 1);
        assert_ne!(m.read_u32(0x100), Some(0));
        assert!(ctx.shared.borrow().ext.find::<CryptState>().is_some(), "the provider, in the leaf's state");
        assert_eq!(crate::win32::arg_count("wintrust.dll", &ImportName::ByName("WinVerifyTrust".into())), Some(3));
        assert!(crate::win32::dlls::registry::nt6_for_32_bit("WinVerifyTrust"));
        assert!(crate::win32::dlls::registry::nt6_arg_count("CertOpenStore").is_some());
        // The system stores open, empty, for 32-bit programs too (#388).
        let _ = m.write_bytes(0x200, b"MY\0");
        let store = call32(&ctx, &mut m, "CRYPT32.dll", "CertOpenSystemStoreA", &[0, 0x200]) as u32;
        assert_ne!(store, 0);
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CertEnumCertificatesInStore", &[store, 0]), 0);
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CertDuplicateStore", &[store]), u64::from(store));
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CertCloseStore", &[store, 0]), 1);
        m.write_u32(0x400, 0xDEAD).unwrap();
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "I_CertProtectFunction", &[3, 0, 0, 0, 0, 0x400, 0x404]), 1);
        assert_eq!(m.read_u32(0x400), Some(0));
        let _ = m.write_bytes(0x300, b"\0");
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "CertOpenSystemStoreA", &[0, 0x300]), 0);
        // CRYPT32's thread-local slots (CRYPTNET.DLL's DllMain, #388).
        let slot = call32(&ctx, &mut m, "CRYPT32.dll", "I_CryptAllocTls", &[]) as u32;
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "I_CryptSetTls", &[slot, 0x1234]), 1);
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "I_CryptGetTls", &[slot]), 0x1234);
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "I_CryptDetachTls", &[slot]), 0x1234);
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "I_CryptGetTls", &[slot]), 0);
        assert_eq!(call32(&ctx, &mut m, "CRYPT32.dll", "I_CryptFreeTls", &[slot, 0]), 1);
        // Not a signed file: no publisher.
        assert_eq!(crate::win32::dlls::registry::publisher(b"MZ"), None);
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn sha1_matches_its_test_vectors() {
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(hex(&sha1(long)), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
        // In pieces that do not line up with the blocks.
        let mut pieces = Sha1::new();
        for chunk in vec![b'a'; 1000].chunks(37) {
            pieces.update(chunk);
        }
        assert_eq!(hex(&pieces.finish()), hex(&sha1(&[b'a'; 1000])));
    }

    #[test]
    fn hashes_through_the_api() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
        assert_eq!(call(&mut memory, "CryptAcquireContextW", &[0x100, 0, 0, 24, 0xF000_0000]), 1);
        let provider = memory.read_u32(0x100).unwrap();
        assert_eq!(call(&mut memory, "CryptCreateHash", &[provider, CALG_SHA1, 0, 0, 0x104]), 1);
        let hash = memory.read_u32(0x104).unwrap();
        let _ = memory.write_bytes(0x200, b"abc");
        assert_eq!(call(&mut memory, "CryptHashData", &[hash, 0x200, 3, 0]), 1);
        let _ = memory.write_u32(0x108, 20);
        assert_eq!(call(&mut memory, "CryptGetHashParam", &[hash, HP_HASHVAL, 0x300, 0x108, 0]), 1);
        assert_eq!(hex(&memory.read_bytes(0x300, 20).unwrap()), "a9993e364706816aba3e25717850c26c9cd0d89d");
        // Finished: no more data.
        assert_eq!(call(&mut memory, "CryptHashData", &[hash, 0x200, 3, 0]), 0);
        assert_eq!(call(&mut memory, "CryptDestroyHash", &[hash]), 1);
        assert_eq!(call(&mut memory, "CryptCreateHash", &[provider, 0x1234, 0, 0, 0x104]), 0);
        assert_eq!(call(&mut memory, "CryptReleaseContext", &[provider, 0]), 1);
    }

    #[test]
    fn crypt_gen_random_fills_the_buffer_from_a_provider() {
        // VLC's vlc_rand_bytes: CryptAcquireContext(CRYPT_VERIFYCONTEXT),
        // CryptGenRandom, CryptReleaseContext.
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch_for(&ctx, memory, "ADVAPI32.dll", name, args).unwrap().value;
        assert_eq!(call(&mut memory, "CryptAcquireContextW", &[0x100, 0, 0, 1, 0xF000_0040]), 1);
        let provider = memory.read_u32(0x100).unwrap();
        let _ = memory.write_bytes(0x200, &[0; 64]);
        assert_eq!(call(&mut memory, "CryptGenRandom", &[provider, 64, 0x200]), 1);
        let first = memory.read_bytes(0x200, 64).unwrap();
        assert_ne!(first, vec![0; 64], "random bytes, not zeros");
        assert_eq!(call(&mut memory, "CryptGenRandom", &[provider, 64, 0x200]), 1);
        assert_ne!(memory.read_bytes(0x200, 64).unwrap(), first, "different each time");
        // Not a provider: ERROR_INVALID_HANDLE.
        assert_eq!(call(&mut memory, "CryptGenRandom", &[0x1234, 8, 0x200]), 0);
        assert_eq!(ctx.shared.borrow().last_error, ERROR_INVALID_HANDLE);
        assert_eq!(call(&mut memory, "CryptReleaseContext", &[provider, 0]), 1);
    }

    fn put_wide(memory: &mut Sparse, at: u32, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        crate::win32::unicode::write_wide(memory, at, &units, true);
    }

    #[test]
    fn the_default_providers_are_windows_own() {
        // The .NET Framework 4.8 asks for PROV_RSA_FULL's (#443): first
        // the size, then the name. What Windows answered:
        // scripts/windows-oracle/netfx443.c.
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap();
        let windows = include_str!("../../../otw-win32-core/src/win32/testdata/netfx443-windows.txt");
        let mut seen = 0;
        for line in windows.lines().filter_map(|l| l.strip_prefix("prov ")).filter(|l| !l.starts_with("small")) {
            // "type sized ok error size n got ok error room n name"
            let parts: Vec<&str> = line.splitn(12, ' ').collect();
            let kind: u32 = parts[0].parse().unwrap();
            let (sized, sized_error, size) = (parts[2].parse::<u32>().unwrap(), u32::from_str_radix(parts[3], 16).unwrap(), parts[5].parse::<u32>().unwrap());
            let (got, got_error, room) = (parts[7].parse::<u32>().unwrap(), u32::from_str_radix(parts[8], 16).unwrap(), parts[10].parse::<u32>().unwrap());
            let name = parts.get(11).copied().unwrap_or("");
            let _ = memory.write_u32(0x100, 0);
            assert_eq!(call(&mut memory, "CryptGetDefaultProviderW", &[kind, 0, 1, 0, 0x100]).value, sized, "{line}");
            if sized == 0 {
                assert_eq!(ctx.shared.borrow().last_error, sized_error, "{line}");
            }
            assert_eq!(memory.read_u32(0x100), Some(size), "{line}");
            let _ = memory.write_u32(0x100, 512);
            assert_eq!(call(&mut memory, "CryptGetDefaultProviderW", &[kind, 0, 1, 0x200, 0x100]).value, got, "{line}");
            if got == 0 {
                assert_eq!(ctx.shared.borrow().last_error, got_error, "{line}");
            }
            assert_eq!(memory.read_u32(0x100), Some(room), "{line}");
            if got != 0 {
                let wide: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                assert_eq!(memory.read_bytes(0x200, wide.len()).unwrap(), wide, "{line}");
            }
            seen += 1;
        }
        assert_eq!(seen, 6);
        // Too small ("prov small 0 234 size 80"): ERROR_MORE_DATA and the size.
        let _ = memory.write_u32(0x100, 10);
        assert_eq!(call(&mut memory, "CryptGetDefaultProviderW", &[1, 0, 1, 0x200, 0x100]).value, 0);
        assert_eq!(ctx.shared.borrow().last_error, 234);
        assert_eq!(memory.read_u32(0x100), Some(80));
        let _ = memory.write_u32(0x100, 100);
        assert_eq!(call(&mut memory, "CryptGetDefaultProviderA", &[24, 0, 1, 0x400, 0x100]).value, 1);
        assert_eq!(memory.read_bytes(0x400, 54).unwrap(), b"Microsoft Enhanced RSA and AES Cryptographic Provider\0");
    }

    #[test]
    fn fips_mode_is_off() {
        // The .NET Framework 4.8 asks before it hashes (#443).
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let _ = memory.write_bytes(0x100, &[0xAA]);
        let outcome = dispatch_for(&ctx, &mut memory, "bcrypt.dll", "BCryptGetFipsAlgorithmMode", &[0x100]).unwrap();
        assert_eq!((outcome.value, outcome.arg_count), (0, 1));
        assert_eq!(memory.read_bytes(0x100, 1), Some(vec![0]));
        assert_eq!(dispatch_for(&ctx, &mut memory, "bcrypt.dll", "BCryptGetFipsAlgorithmMode", &[0]).unwrap().value, STATUS_INVALID_PARAMETER);
    }

    #[test]
    fn cng_hashes_in_one_call_and_with_the_pseudo_handles() {
        // .NET 8's SHA256.HashData: BCryptHash with BCRYPT_SHA256_ALG_HANDLE
        // (0x41), no provider opened (ILSpy's single-instance mutex name,
        // #58); IncrementalHash makes a hash on the same handle.
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(8);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch_for(&ctx, memory, "bcrypt.dll", name, args).unwrap().value;
        let text = b"abc";
        let _ = memory.write_bytes(0x200, text);
        assert_eq!(call(&mut memory, "BCryptHash", &[0x41, 0, 0, 0x200, 3, 0x300, 32]), 0);
        assert_eq!(hex(&memory.read_bytes(0x300, 32).unwrap()), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(call(&mut memory, "BCryptHash", &[0x31, 0, 0, 0x200, 3, 0x300, 20]), 0);
        assert_eq!(hex(&memory.read_bytes(0x300, 20).unwrap()), "a9993e364706816aba3e25717850c26c9cd0d89d");
        // Nothing to hash: the empty input's digest.
        assert_eq!(call(&mut memory, "BCryptHash", &[0x21, 0, 0, 0, 0, 0x300, 16]), 0);
        assert_eq!(hex(&memory.read_bytes(0x300, 16).unwrap()), "d41d8cd98f00b204e9800998ecf8427e");
        // The wrong size, a key, an unknown handle.
        assert_eq!(call(&mut memory, "BCryptHash", &[0x41, 0, 0, 0x200, 3, 0x300, 20]), STATUS_INVALID_PARAMETER);
        // A secret on a plain hash: STATUS_INVALID_PARAMETER (bcrypt1611.c).
        assert_eq!(call(&mut memory, "BCryptHash", &[0x41, 0x200, 3, 0x200, 3, 0x300, 32]), STATUS_INVALID_PARAMETER);
        assert_eq!(call(&mut memory, "BCryptHash", &[0x99, 0, 0, 0x200, 3, 0x300, 32]), STATUS_INVALID_HANDLE);
        // A hash made on a pseudo-handle, and its properties.
        assert_eq!(call(&mut memory, "BCryptCreateHash", &[0x41, 0x104, 0, 0, 0, 0, 0x20]), 0);
        let hash = memory.read_u32(0x104).unwrap();
        assert_eq!(call(&mut memory, "BCryptHashData", &[hash, 0x200, 3, 0]), 0);
        assert_eq!(call(&mut memory, "BCryptFinishHash", &[hash, 0x340, 32, 0]), 0);
        assert_eq!(hex(&memory.read_bytes(0x340, 32).unwrap()), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        put_wide(&mut memory, 0x500, "HashDigestLength");
        assert_eq!(call(&mut memory, "BCryptGetProperty", &[0x61, 0x500, 0x108, 4, 0x10C, 0]), 0);
        assert_eq!(memory.read_u32(0x108), Some(64));
    }

    #[test]
    fn cng_hashes_md5_as_firefox_asks() {
        // Firefox's UserChoice hash: open MD5, make a hash, hash the
        // bytes, finish into 16 bytes.
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch_for(&ctx, memory, "bcrypt.dll", name, args).unwrap().value;
        put_wide(&mut memory, 0x400, "MD5");
        assert_eq!(call(&mut memory, "BCryptOpenAlgorithmProvider", &[0x100, 0x400, 0, 0]), 0);
        let algorithm = memory.read_u32(0x100).unwrap();
        put_wide(&mut memory, 0x500, "HashDigestLength");
        assert_eq!(call(&mut memory, "BCryptGetProperty", &[algorithm, 0x500, 0x108, 4, 0x10C, 0]), 0);
        assert_eq!(memory.read_u32(0x108), Some(16));
        assert_eq!(call(&mut memory, "BCryptCreateHash", &[algorithm, 0x104, 0, 0, 0, 0, 0]), 0);
        let hash = memory.read_u32(0x104).unwrap();
        let text = b"The quick brown fox jumps over the lazy dog";
        let _ = memory.write_bytes(0x200, &text[..10]);
        let _ = memory.write_bytes(0x240, &text[10..]);
        assert_eq!(call(&mut memory, "BCryptHashData", &[hash, 0x200, 10, 0]), 0);
        assert_eq!(call(&mut memory, "BCryptHashData", &[hash, 0x240, text.len() as u32 - 10, 0]), 0);
        // The size must be the digest's.
        assert_eq!(call(&mut memory, "BCryptFinishHash", &[hash, 0x300, 20, 0]), STATUS_INVALID_PARAMETER);
        assert_eq!(call(&mut memory, "BCryptFinishHash", &[hash, 0x300, 16, 0]), 0);
        assert_eq!(hex(&memory.read_bytes(0x300, 16).unwrap()), "9e107d9d372bb6826bd81d3542a419d6");
        assert_eq!(call(&mut memory, "BCryptDestroyHash", &[hash]), 0);
        assert_eq!(call(&mut memory, "BCryptDestroyHash", &[hash]), STATUS_INVALID_HANDLE);
        assert_eq!(call(&mut memory, "BCryptCloseAlgorithmProvider", &[algorithm, 0]), 0);
        // (RC4 is `cng_keys`' since #1611.)
        put_wide(&mut memory, 0x400, "NOSUCHALG");
        assert_eq!(call(&mut memory, "BCryptOpenAlgorithmProvider", &[0x100, 0x400, 0, 0]), STATUS_NOT_FOUND);
        // Each DLL's own: CryptoAPI's names stay ADVAPI32's.
        assert!(serves("bcrypt.dll", "CryptCreateHash").is_none());
        assert!(serves("advapi32.dll", "BCryptCreateHash").is_none());
    }

    #[test]
    fn binary_to_string_writes_base64_as_crypt32_does() {
        // Lines end in CR LF, unless told otherwise.
        assert_eq!(binary_to_string(b"foo", CRYPT_STRING_BASE64).unwrap(), "Zm9v\r\n");
        assert_eq!(binary_to_string(b"foo", CRYPT_STRING_BASE64 | CRYPT_STRING_NOCR).unwrap(), "Zm9v\n");
        assert_eq!(binary_to_string(&[0xAB; 8], CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF).unwrap(), "q6urq6urq6s=");
        assert_eq!(binary_to_string(&[1, 0xFE], CRYPT_STRING_HEXRAW | CRYPT_STRING_NOCRLF).unwrap(), "01fe");
        assert!(binary_to_string(b"x", 0x7).is_none());

        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch_for(&ctx, memory, "crypt32.dll", name, args).unwrap().value;
        let _ = memory.write_bytes(0x200, &[0xAB; 8]);
        let flags = CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF;
        // Asked for the length: with the terminator.
        let _ = memory.write_u32(0x100, 0);
        assert_eq!(call(&mut memory, "CryptBinaryToStringW", &[0x200, 8, flags, 0, 0x100]), 1);
        assert_eq!(memory.read_u32(0x100), Some(13));
        // Too small a buffer.
        let _ = memory.write_u32(0x100, 12);
        assert_eq!(call(&mut memory, "CryptBinaryToStringW", &[0x200, 8, flags, 0x300, 0x100]), 0);
        // Written: the length without it.
        let _ = memory.write_u32(0x100, 13);
        assert_eq!(call(&mut memory, "CryptBinaryToStringW", &[0x200, 8, flags, 0x300, 0x100]), 1);
        assert_eq!(memory.read_u32(0x100), Some(12));
        assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut memory, 0x300)), "q6urq6urq6s=");
    }

    #[test]
    fn sha_384_and_512_through_the_api() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
        assert_eq!(call(&mut memory, "CryptAcquireContextW", &[0x100, 0, 0, 24, 0xF000_0000]), 1);
        let provider = memory.read_u32(0x100).unwrap();
        let _ = memory.write_bytes(0x200, b"abc");
        for (algorithm, size, expected) in [
            (CALG_SHA_384, 48, "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"),
            (
                CALG_SHA_512,
                64,
                "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
            ),
        ] {
            assert_eq!(call(&mut memory, "CryptCreateHash", &[provider, algorithm, 0, 0, 0x104]), 1);
            let hash = memory.read_u32(0x104).unwrap();
            // In two pieces.
            assert_eq!(call(&mut memory, "CryptHashData", &[hash, 0x200, 1, 0]), 1);
            assert_eq!(call(&mut memory, "CryptHashData", &[hash, 0x201, 2, 0]), 1);
            let _ = memory.write_u32(0x108, 4);
            assert_eq!(call(&mut memory, "CryptGetHashParam", &[hash, HP_HASHSIZE, 0x300, 0x108, 0]), 1);
            assert_eq!(memory.read_u32(0x300), Some(size));
            let _ = memory.write_u32(0x108, size);
            assert_eq!(call(&mut memory, "CryptGetHashParam", &[hash, HP_HASHVAL, 0x300, 0x108, 0]), 1);
            assert_eq!(hex(&memory.read_bytes(0x300, size as usize).unwrap()), expected);
            assert_eq!(call(&mut memory, "CryptDestroyHash", &[hash]), 1);
        }
    }

    /// The test signer's certificate and a MAR it signed
    /// (trust/testdata/mkmar.py; the key was not kept).
    const MAR_CERTIFICATE: &[u8] = include_bytes!("trust/testdata/test-mar.der");
    const SIGNED_MAR: &[u8] = include_bytes!("trust/testdata/signed.mar");

    /// A process calling as Firefox's updater does, 64-bit (`x64::call`,
    /// the path a 64-bit import takes) or 32-bit (`call32`).
    struct Updater {
        ctx: ApiContext,
        memory: Sparse,
    }

    const PROVIDER_OUT: u32 = 0x100;
    const PROVIDER_NAME: u32 = 0x180;
    const OUT: u32 = 0x110;
    const CERT_BLOB: u32 = 0x200;
    const CERT_BYTES: u32 = 0x1000;
    const BUFFER: u32 = 0x4000;
    const SIGNATURE: u32 = 0x8000;

    impl Updater {
        fn new(wide: bool) -> Self {
            let (ctx, memory) = if wide { crate::win32::nt6::testing::x64() } else { crate::win32::nt6::testing::x86() };
            Self { ctx, memory }
        }

        fn wide(&self) -> bool {
            self.memory.1 == 8
        }

        fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
            if self.wide() {
                let args = crate::kernel::syscall::Args::new(args.to_vec(), true);
                let import = crate::kernel::pe::ImportName::ByName(name.into());
                let outcome = crate::win32::x64::call(&self.ctx, &mut self.memory, dll, &import, &args, 0);
                let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
                outcome.wide.unwrap_or(u64::from(outcome.value))
            } else {
                let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
                crate::win32::nt6::testing::call32(&self.ctx, &mut self.memory, dll, name, &narrow)
            }
        }

        fn pointer(&mut self, at: u32) -> u64 {
            if self.wide() {
                u64::from_le_bytes(self.memory.read_bytes(at, 8).unwrap().try_into().unwrap())
            } else {
                u64::from(self.memory.read_u32(at).unwrap())
            }
        }

        fn last_error(&self) -> u32 {
            self.ctx.shared.borrow().last_error
        }

        /// The certificate's CERT_CONTEXT, from CryptQueryObject
        /// (CERT_QUERY_OBJECT_BLOB, CERT_QUERY_CONTENT_FLAG_CERT,
        /// CERT_QUERY_FORMAT_FLAG_BINARY, ..., &context).
        fn certificate_context(&mut self, certificate: &[u8]) -> u64 {
            let p = self.memory.1;
            let _ = self.memory.write_bytes(CERT_BYTES, certificate);
            let _ = self.memory.write_u32(CERT_BLOB, certificate.len() as u32);
            let _ = self.memory.write_u32(CERT_BLOB + p, CERT_BYTES);
            assert_eq!(self.call("CRYPT32.dll", "CryptQueryObject", &[2, u64::from(CERT_BLOB), 2, 2, 0, 0, 0, 0, 0, 0, u64::from(OUT)]), 1);
            self.pointer(OUT)
        }

        /// &context->pCertInfo->SubjectPublicKeyInfo.
        fn public_key_info(&mut self, context: u64) -> u64 {
            let info = self.pointer(context as u32 + if self.wide() { 24 } else { 12 });
            info + if self.wide() { 96 } else { 56 }
        }

        /// cryptox.c's CryptoAPI_InitCryptoContext and
        /// CryptoAPI_LoadPublicKey: a provider, the certificate through
        /// CryptQueryObject, a key of its SubjectPublicKeyInfo.
        fn load_public_key(&mut self, certificate: &[u8]) -> (u64, u64) {
            let _ = self.memory.write_bytes(PROVIDER_NAME, b"Microsoft Enhanced RSA and AES Cryptographic Provider\0");
            // PROV_RSA_AES, CRYPT_VERIFYCONTEXT.
            let args = [u64::from(PROVIDER_OUT), 0, u64::from(PROVIDER_NAME), 24, 0xF000_0000];
            assert_eq!(self.call("ADVAPI32.dll", "CryptAcquireContextA", &args), 1);
            let provider = self.pointer(PROVIDER_OUT);
            let context = self.certificate_context(certificate);
            let public_key_info = self.public_key_info(context);
            let encoding = 0x0001_0001; // PKCS_7_ASN_ENCODING | X509_ASN_ENCODING
            let imported = self.call("CRYPT32.dll", "CryptImportPublicKeyInfo", &[provider, encoding, public_key_info, u64::from(OUT)]);
            assert_eq!(imported, 1, "error {:#x}", self.last_error());
            let key = self.pointer(OUT);
            assert_eq!(self.call("CRYPT32.dll", "CertFreeCertificateContext", &[context]), 1);
            (provider, key)
        }

        fn hash_data(&mut self, hash: u64, data: &[u8]) {
            let _ = self.memory.write_bytes(BUFFER, data);
            assert_eq!(self.call("ADVAPI32.dll", "CryptHashData", &[hash, u64::from(BUFFER), data.len() as u64, 0]), 1);
        }

        /// mar_verify.c's mar_verify_extracted_signatures with cryptox.c's
        /// CryptoAPI functions: SHA-384 of the MAR without its
        /// signatures' bytes, read as it reads them, and each signature,
        /// turned little-endian, checked with CryptVerifySignatureA.
        fn verify_mar(&mut self, provider: u64, key: u64, mar: &[u8]) -> bool {
            let be = |at: usize| u32::from_be_bytes(mar[at..at + 4].try_into().unwrap()) as usize;
            let count = be(16);
            assert_eq!(self.call("ADVAPI32.dll", "CryptCreateHash", &[provider, u64::from(CALG_SHA_384), 0, 0, u64::from(OUT)]), 1);
            let hash = self.pointer(OUT);
            // "MAR1", the index's offset, the file's size, the number of signatures.
            self.hash_data(hash, &mar[..20]);
            let mut at = 20;
            let mut signatures = Vec::new();
            for _ in 0..count {
                self.hash_data(hash, &mar[at..at + 4]); // algorithm
                self.hash_data(hash, &mar[at + 4..at + 8]); // length
                let length = be(at + 4);
                signatures.push(mar[at + 8..at + 8 + length].to_vec());
                at += 8 + length;
            }
            for block in mar[at..].chunks(256) {
                self.hash_data(hash, block);
            }
            let mut verified = true;
            for signature in signatures {
                let reversed: Vec<u8> = signature.iter().rev().copied().collect();
                let _ = self.memory.write_bytes(SIGNATURE, &reversed);
                let args = [hash, u64::from(SIGNATURE), reversed.len() as u64, key, 0, 0];
                verified &= self.call("ADVAPI32.dll", "CryptVerifySignatureA", &args) == 1;
            }
            assert_eq!(self.call("ADVAPI32.dll", "CryptDestroyHash", &[hash]), 1);
            verified
        }

        fn key_param(&mut self, key: u64, parameter: u32) -> Option<u32> {
            let _ = self.memory.write_u32(OUT + 8, 4);
            let args = [key, u64::from(parameter), u64::from(OUT), u64::from(OUT + 8), 0];
            (self.call("ADVAPI32.dll", "CryptGetKeyParam", &args) == 1).then(|| self.memory.read_u32(OUT).unwrap())
        }
    }

    #[test]
    fn firefoxs_updater_verifies_a_signed_mar_and_refuses_a_changed_one() {
        for wide in [true, false] {
            let mut updater = Updater::new(wide);
            let (provider, key) = updater.load_public_key(MAR_CERTIFICATE);
            assert!(updater.verify_mar(provider, key, SIGNED_MAR), "64-bit: {wide}, error {:#x}", updater.last_error());
            // A byte of a file in it, of the index, of the header (the
            // index's offset), or of the signature itself.
            for at in [SIGNED_MAR.len() - 60, SIGNED_MAR.len() - 1, 5, 300] {
                let mut changed = SIGNED_MAR.to_vec();
                changed[at] ^= 0x01;
                assert!(!updater.verify_mar(provider, key, &changed), "changed at {at}, 64-bit: {wide}");
                assert_eq!(updater.last_error(), cryptkey::NTE_BAD_SIGNATURE);
            }
            // The key: RSA, 4096 bits.
            assert_eq!(updater.key_param(key, KP_KEYLEN), Some(4096));
            assert_eq!(updater.key_param(key, KP_ALGID), Some(cryptkey::CALG_RSA_KEYX));
            assert_eq!(updater.call("ADVAPI32.dll", "CryptDestroyKey", &[key]), 1);
            // Gone.
            assert_eq!(updater.call("ADVAPI32.dll", "CryptDestroyKey", &[key]), 0);
            assert_eq!(updater.last_error(), ERROR_INVALID_HANDLE);
            assert_eq!(updater.call("ADVAPI32.dll", "CryptReleaseContext", &[provider, 0]), 1);
        }
    }

    #[test]
    fn import_public_key_info_ex_and_its_failures() {
        let mut updater = Updater::new(true);
        let (provider, _) = updater.load_public_key(MAR_CERTIFICATE);
        let context = updater.certificate_context(MAR_CERTIFICATE);
        let info = updater.public_key_info(context);
        // The Ex form, asking for a signature key.
        let args = [provider, 0x0001_0001, info, u64::from(cryptkey::CALG_RSA_SIGN), 0, 0, u64::from(OUT)];
        assert_eq!(updater.call("CRYPT32.dll", "CryptImportPublicKeyInfoEx", &args), 1);
        let key = updater.pointer(OUT);
        assert_eq!(updater.key_param(key, KP_ALGID), Some(cryptkey::CALG_RSA_SIGN));
        assert_eq!(updater.key_param(key, 99), None);
        assert_eq!(updater.last_error(), NTE_BAD_TYPE);
        // Not a provider; not X.509's encoding.
        assert_eq!(updater.call("CRYPT32.dll", "CryptImportPublicKeyInfo", &[0x4321, 0x0001_0001, info, u64::from(OUT)]), 0);
        assert_eq!(updater.last_error(), ERROR_INVALID_HANDLE);
        assert_eq!(updater.call("CRYPT32.dll", "CryptImportPublicKeyInfo", &[provider, 0x0001_0000, info, u64::from(OUT)]), 0);
        assert_eq!(updater.last_error(), CRYPT_E_BAD_ENCODE);
        // A key that is not RSA: the OID made id-ecPublicKey's.
        let _ = updater.memory.write_bytes(0x7000, b"1.2.840.10045.2.1\0");
        let _ = updater.memory.write_bytes(info as u32, &0x7000u64.to_le_bytes());
        assert_eq!(updater.call("CRYPT32.dll", "CryptImportPublicKeyInfo", &[provider, 0x0001_0001, info, u64::from(OUT)]), 0);
        assert_eq!(updater.last_error(), cryptkey::NTE_BAD_ALGID);
        // A signature check with a hash that is not one.
        assert_eq!(updater.call("ADVAPI32.dll", "CryptVerifySignatureA", &[0x4321, u64::from(SIGNATURE), 512, key, 0, 0]), 0);
        assert_eq!(updater.last_error(), ERROR_INVALID_HANDLE);
    }
}
