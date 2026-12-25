//! CRYPT32's CertCompareCertificateName, CertGetIntendedKeyUsage and
//! CryptVerifyCertificateSignatureEx (#2197: VS Code's Code.exe imports
//! them; Chromium's certificate code calls them), for 32- and 64-bit
//! programs, their pointers whole.
//!
//! As measured on Windows (`scripts/windows-oracle/vsc2197.c`, section
//! `cert`, run 51809591962; Server 2025 and 2022, x86 and x64 alike; the
//! core's `nt6/testdata/vsc2197-windows.txt`):
//!
//! - CertCompareCertificateName(encoding, name, name): whether the two
//!   blobs are the same bytes, nothing more (a PrintableString and a
//!   UTF8String of the same text differ, so do cases; two empty names, or
//!   two equal blobs that are no DER, are the same; the encoding is not
//!   looked at). The last error is left alone.
//! - CertGetIntendedKeyUsage(encoding, CERT_INFO, buffer, size): the
//!   buffer's `size` bytes zeroed, then the key usage extension's bits
//!   (as many as fit): TRUE. FALSE, with the last error 0, for a
//!   certificate without that extension, one whose bits are all 0 or do
//!   not decode as a BIT STRING, and a size of 0 (nothing written then).
//! - CryptVerifyCertificateSignatureEx(provider, encoding, subject type,
//!   subject, issuer type, issuer, flags, extra): TRUE (the last error 0)
//!   when the issuer's key signed the subject: the subject an encoded
//!   certificate (CRYPT_VERIFY_CERT_SIGN_SUBJECT_BLOB) or a certificate's
//!   context (_SUBJECT_CERT), the issuer a CERT_PUBLIC_KEY_INFO
//!   (_ISSUER_PUBKEY) or a certificate's context (_ISSUER_CERT); flags
//!   are not looked at. FALSE with: a type other than these (and
//!   _ISSUER_NULL) E_INVALIDARG; an encoding other than X509_ASN_ENCODING
//!   ERROR_FILE_NOT_FOUND (no such encoder); a subject that is no signed
//!   structure CRYPT_E_ASN1_EOD; a key of another algorithm than the
//!   signature's, or an RSA key of another size than the signature,
//!   STATUS_INVALID_PARAMETER; a signature that does not check
//!   STATUS_INVALID_SIGNATURE (an NTSTATUS, as BCrypt answers).
//!
//! OTW checks the signature algorithms `trust::x509::signed_by` checks.
//! A CRL subject is read as a certificate's context is (CRL_CONTEXT has
//! the same layout); a chain as the issuer (_ISSUER_CHAIN) is
//! E_INVALIDARG in OTW (not measured).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::certstore::encode_public_key_info;
use super::wintrust::{context_certificate, dword_field, layout, pointer_field, read_blob, F, CERT_INFO};
use super::{fail, set_error};
use crate::win32::trust::{der, x509};
use crate::win32::{ApiContext, GuestMemory};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const E_INVALIDARG: u32 = 0x8007_0057;
const CRYPT_E_ASN1_EOD: u32 = 0x8009_3102;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_INVALID_SIGNATURE: u32 = 0xC000_A000;
const X509_ASN_ENCODING: u32 = 1;

const SUBJECT_BLOB: u64 = 1;
const SUBJECT_CERT: u64 = 2;
const SUBJECT_CRL: u64 = 3;
const ISSUER_PUBKEY: u64 = 1;
const ISSUER_CERT: u64 = 2;

/// The key usage extension's OID, 2.5.29.15.
const KEY_USAGE: &str = "2.5.29.15";
/// CERT_INFO's cExtension and rgExtension (their fields in `CERT_INFO`,
/// its `Align` marks not counted).
const EXTENSION_COUNT: usize = 24;
const EXTENSIONS: usize = 25;
/// CERT_EXTENSION: pszObjId, fCritical, Value (cbData, pbData).
const EXTENSION: &[F] = &[F::P, F::D, F::D, F::P];

/// rsaEncryption and id-ecPublicKey's OIDs (DER contents).
const RSA_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];
const EC_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
/// The arcs the RSA (pkcs-1) and ECDSA (ecdsa-with-*) signature
/// algorithms are under.
const RSA_ARC: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01];
const ECDSA_ARC: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CertCompareCertificateName" => 3,
        "CertGetIntendedKeyUsage" => 4,
        "CryptVerifyCertificateSignatureEx" => 8,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(match name {
        "CertCompareCertificateName" => {
            let first = read_blob(memory, arg(1));
            let second = read_blob(memory, arg(2));
            u64::from(first == second)
        }
        "CertGetIntendedKeyUsage" => {
            let (info, buffer, size) = (arg(1), arg(2), arg(3) as u32);
            let usage = extension(memory, info, KEY_USAGE).and_then(|value| key_usage_bits(&value));
            set_error(ctx, 0);
            if size == 0 || buffer == 0 {
                return Some(0);
            }
            let _ = memory.fill_bytes_at(buffer, 0, size as usize);
            match usage {
                Some(bits) => {
                    let _ = memory.write_bytes_at(buffer, &bits[..bits.len().min(size as usize)]);
                    1
                }
                None => 0,
            }
        }
        _ => match verify(memory, a) {
            Ok(()) => {
                set_error(ctx, 0);
                1
            }
            Err(error) => fail(ctx, error),
        },
    })
}

/// The value of the extension `oid` in the CERT_INFO at `info`.
fn extension(memory: &mut dyn GuestMemory, info: u64, oid: &str) -> Option<Vec<u8>> {
    if info == 0 {
        return None;
    }
    let count = dword_field(memory, info, CERT_INFO, EXTENSION_COUNT).min(256);
    let list = pointer_field(memory, info, CERT_INFO, EXTENSIONS);
    let (_, size) = layout(EXTENSION, memory.ptr_size() == 8);
    (0..u64::from(count)).find_map(|i| {
        let at = list + i * size as u64;
        let oid_at = pointer_field(memory, at, EXTENSION, 0);
        (super::read_text_at(memory, oid_at, false) == oid).then(|| {
            let length = dword_field(memory, at, EXTENSION, 2);
            let data = pointer_field(memory, at, EXTENSION, 3);
            if data == 0 || length > 0x1_0000 {
                Vec::new()
            } else {
                memory.read_bytes_at(data, length as usize).unwrap_or_default()
            }
        })
    })
}

/// A key usage extension's bits: the BIT STRING's bytes, none for one
/// that does not decode or whose bits are all 0.
pub fn key_usage_bits(value: &[u8]) -> Option<Vec<u8>> {
    let bits = der::parse(value).filter(|t| t.tag == der::BIT_STRING)?;
    let bytes = bits.value.get(1..)?;
    bytes.iter().any(|&b| b != 0).then(|| bytes.to_vec())
}

/// CryptVerifyCertificateSignatureEx's answer: Err(last error).
fn verify(memory: &mut dyn GuestMemory, a: &[u64]) -> Result<(), u32> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let (encoding, subject_type, subject, issuer_type, issuer) = (arg(1) as u32, arg(2), arg(3), arg(4), arg(5));
    let subject = match subject_type {
        SUBJECT_BLOB if subject != 0 => read_blob(memory, subject),
        SUBJECT_CERT | SUBJECT_CRL if subject != 0 => context_certificate(memory, subject),
        _ => return Err(E_INVALIDARG),
    };
    let key = match issuer_type {
        ISSUER_PUBKEY if issuer != 0 => encode_public_key_info(memory, issuer).unwrap_or_default(),
        ISSUER_CERT if issuer != 0 => {
            let certificate = context_certificate(memory, issuer);
            crate::win32::trust::pkcs7::Certificate::parse(&certificate).map(|c| c.public_key_info.to_vec()).unwrap_or_default()
        }
        _ => return Err(E_INVALIDARG),
    };
    if encoding & 0xFFFF != X509_ASN_ENCODING {
        return Err(ERROR_FILE_NOT_FOUND);
    }
    check(&subject, &key)
}

/// Whether the SubjectPublicKeyInfo `key` signed the signed structure
/// `subject`, as CryptVerifyCertificateSignatureEx answers it.
pub fn check(subject: &[u8], key: &[u8]) -> Result<(), u32> {
    let (_, algorithm, signature) = x509::signed_parts(subject).ok_or(CRYPT_E_ASN1_EOD)?;
    let algorithm = der::parse(algorithm).filter(|t| t.tag == der::OID).map(|t| t.value).ok_or(CRYPT_E_ASN1_EOD)?;
    let (key_algorithm, key_bits) = key_parts(key).ok_or(STATUS_INVALID_PARAMETER)?;
    let family_matches = (key_algorithm == RSA_KEY && algorithm.starts_with(RSA_ARC)) || (key_algorithm == EC_KEY && algorithm.starts_with(ECDSA_ARC));
    if !family_matches {
        return Err(STATUS_INVALID_PARAMETER);
    }
    if key_algorithm == RSA_KEY && rsa_modulus_length(key_bits) != Some(signature.len()) {
        return Err(STATUS_INVALID_PARAMETER);
    }
    if x509::signed_by(subject, key) {
        Ok(())
    } else {
        Err(STATUS_INVALID_SIGNATURE)
    }
}

/// A SubjectPublicKeyInfo's algorithm OID and its key's bits.
fn key_parts(spki: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut fields = der::parse(spki)?.children();
    let algorithm = fields.next(der::SEQUENCE)?;
    let oid = algorithm.children().next(der::OID)?.value;
    let bits = fields.next(der::BIT_STRING)?.value.get(1..)?;
    Some((oid, bits))
}

/// An RSAPublicKey's modulus length in bytes (without a leading 0).
fn rsa_modulus_length(key: &[u8]) -> Option<usize> {
    let modulus = der::parse(key)?.children().next(der::INTEGER)?.value;
    let start = modulus.iter().position(|&b| b != 0)?;
    Some(modulus.len() - start)
}

#[cfg(test)]
#[path = "certverify_tests.rs"]
mod tests;
