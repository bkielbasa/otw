//! A 64-bit program's CryptoAPI and CNG buffers and outs above 4 GiB are
//! read and written whole (#2065): CryptAcquireContextA wrote the
//! provider's handle at its out's low half. Nothing is written in the low
//! 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    m.write_bytes_at(HEAP, &[0xAA; 0x800]).unwrap();
    (ctx, m)
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// SHA-256 of "abc".
const ABC: [u8; 4] = [0xBA, 0x78, 0x16, 0xBF];

#[test]
fn cryptoapi_handles_hashes_and_lengths_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let advapi = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| call(ctx, m, "ADVAPI32.dll", name, args);
    // The provider's handle: 8 bytes at the whole address.
    let provider_out = HEAP;
    assert_eq!(advapi(&ctx, &mut m, "CryptAcquireContextA", &[provider_out, 0, 0, 24, 0xF000_0000]), 1);
    let provider = m.read_u64_at(provider_out).unwrap();
    assert!(provider != 0 && provider < 0x1_0000_0000, "a handle, written whole: {provider:#x}");
    // PROV_RSA_FULL's default provider's name, its size first.
    let (name, size) = (HEAP + 0x40, HEAP + 0x30);
    m.write_u32_at(size, 0).unwrap();
    assert_eq!(advapi(&ctx, &mut m, "CryptGetDefaultProviderA", &[1, 0, 1, 0, size]), 1);
    let needed = m.read_u32_at(size).unwrap();
    assert!(needed > 10);
    assert_eq!(advapi(&ctx, &mut m, "CryptGetDefaultProviderA", &[1, 0, 1, name, size]), 1);
    assert_eq!(m.read_bytes_at(name, 9), Some(b"Microsoft".to_vec()));
    // A SHA-256 hash of data up there, its value and size outs.
    let hash_out = HEAP + 0x100;
    assert_eq!(advapi(&ctx, &mut m, "CryptCreateHash", &[provider, 0x800C, 0, 0, hash_out]), 1);
    let hash = m.read_u64_at(hash_out).unwrap();
    let data = HEAP + 0x120;
    m.write_bytes_at(data, b"abc").unwrap();
    assert_eq!(advapi(&ctx, &mut m, "CryptHashData", &[hash, data, 3, 0]), 1);
    let copy_out = HEAP + 0x130;
    assert_eq!(advapi(&ctx, &mut m, "CryptDuplicateHash", &[hash, 0, 0, copy_out]), 1);
    assert_ne!(m.read_u64_at(copy_out), Some(0xAAAA_AAAA_AAAA_AAAA));
    let (value, length) = (HEAP + 0x140, HEAP + 0x180);
    m.write_u32_at(length, 32).unwrap();
    assert_eq!(advapi(&ctx, &mut m, "CryptGetHashParam", &[hash, 2, value, length, 0]), 1);
    assert_eq!((m.read_bytes_at(value, 4), m.read_u32_at(length)), (Some(ABC.to_vec()), Some(32)));
    // Random bytes up there.
    let random = HEAP + 0x200;
    assert_eq!(advapi(&ctx, &mut m, "CryptGenRandom", &[provider, 16, random]), 1);
    assert_ne!(m.read_bytes_at(random, 16), Some(vec![0xAA; 16]));
    // CRYPT32's CryptBinaryToStringA: base64 of "abc", no line break.
    let (text, text_length) = (HEAP + 0x240, HEAP + 0x280);
    m.write_u32_at(text_length, 0).unwrap();
    assert_eq!(call(&ctx, &mut m, "CRYPT32.dll", "CryptBinaryToStringA", &[data, 3, 0x4000_0001, 0, text_length]), 1);
    assert_eq!(m.read_u32_at(text_length), Some(5));
    assert_eq!(call(&ctx, &mut m, "CRYPT32.dll", "CryptBinaryToStringA", &[data, 3, 0x4000_0001, text, text_length]), 1);
    assert_eq!((m.read_bytes_at(text, 5), m.read_u32_at(text_length)), (Some(b"YWJj\0".to_vec()), Some(4)));
    low_half_untouched(&m);
}

#[test]
fn cng_algorithm_hash_and_property_outs_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let bcrypt = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| call(ctx, m, "bcrypt.dll", name, args);
    let fips = HEAP;
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptGetFipsAlgorithmMode", &[fips]), 0);
    assert_eq!(m.read_bytes_at(fips, 2), Some(vec![0, 0xAA]));
    let id = HEAP + 0x20;
    m.write_bytes_at(id, &wide("SHA256")).unwrap();
    let algorithm_out = HEAP + 0x40;
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptOpenAlgorithmProvider", &[algorithm_out, id, 0, 0]), 0);
    let algorithm = m.read_u64_at(algorithm_out).unwrap();
    assert!(algorithm != 0 && algorithm < 0x1_0000_0000);
    // HashDigestLength: 32, with its size out.
    let property = HEAP + 0x60;
    m.write_bytes_at(property, &wide("HashDigestLength")).unwrap();
    let (out, out_size) = (HEAP + 0xA0, HEAP + 0xA8);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptGetProperty", &[algorithm, property, out, 4, out_size, 0]), 0);
    assert_eq!((m.read_u32_at(out), m.read_u32_at(out_size)), (Some(32), Some(4)));
    // A hash in one call, and one made, fed, duplicated and finished.
    let data = HEAP + 0xC0;
    m.write_bytes_at(data, b"abc").unwrap();
    let digest = HEAP + 0x100;
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptHash", &[algorithm, 0, 0, data, 3, digest, 32]), 0);
    assert_eq!(m.read_bytes_at(digest, 4), Some(ABC.to_vec()));
    let hash_out = HEAP + 0x140;
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptCreateHash", &[algorithm, hash_out, 0, 0, 0, 0, 0]), 0);
    let hash = m.read_u64_at(hash_out).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptHashData", &[hash, data, 3, 0]), 0);
    let copy_out = HEAP + 0x150;
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptDuplicateHash", &[hash, copy_out, 0, 0, 0]), 0);
    let copy = m.read_u64_at(copy_out).unwrap();
    let finished = HEAP + 0x180;
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptFinishHash", &[copy, finished, 32, 0]), 0);
    assert_eq!(m.read_bytes_at(finished, 4), Some(ABC.to_vec()));
    // An HMAC in one call (BCRYPT_HMAC_SHA256_ALG_HANDLE): the secret,
    // the data and the out up there.
    let (secret, message, mac) = (HEAP + 0x200, HEAP + 0x220, HEAP + 0x260);
    m.write_bytes_at(secret, b"key").unwrap();
    let text = b"The quick brown fox jumps over the lazy dog";
    m.write_bytes_at(message, text).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptHash", &[0xB1, secret, 3, message, text.len() as u64, mac, 32]), 0);
    assert_eq!(m.read_bytes_at(mac, 4), Some(vec![0xF7, 0xBC, 0x83, 0xF4]));
    low_half_untouched(&m);
}

/// BCryptDeriveKeyPBKDF2(alg, password, cb, salt, cb, iterations, key,
/// cb, flags): cIterations a ULONGLONG the subsystem takes as two halves,
/// the buffers before it and the key after it whole (#2094: every one was
/// read at its low half, and a key whose low half is 0 was NULL). RFC
/// 6070's second case: "password", "salt", 2 iterations of HMAC-SHA1.
#[test]
fn pbkdf2_password_salt_and_key_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let bcrypt = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| call(ctx, m, "bcrypt.dll", name, args);
    let (id, algorithm_out) = (HEAP + 0x20, HEAP + 0x40);
    m.write_bytes_at(id, &wide("SHA1")).unwrap();
    // BCRYPT_ALG_HANDLE_HMAC_FLAG.
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptOpenAlgorithmProvider", &[algorithm_out, id, 0, 8]), 0);
    let algorithm = m.read_u64_at(algorithm_out).unwrap();
    let (password, salt, key) = (HEAP + 0x100, HEAP + 0x200, 0x9_0000_0000);
    m.write_bytes_at(password, b"password").unwrap();
    m.write_bytes_at(salt, b"salt").unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptDeriveKeyPBKDF2", &[algorithm, password, 8, salt, 4, 2, key, 20, 0]), 0);
    assert_eq!(m.read_bytes_at(key, 4), Some(vec![0xEA, 0x6C, 0x01, 0x4D]));
    // A NULL key is a bad parameter.
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptDeriveKeyPBKDF2", &[algorithm, password, 8, salt, 4, 2, 0, 20, 0]) as u32, 0xC000_000D);
    low_half_untouched(&m);
}

/// #2152: a hash's value set from above 4 GiB, a signature's length
/// there, a key's hash and signature there, a certificate's validity
/// there.
#[test]
fn a_hashs_value_signatures_and_validity_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let advapi = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| call(ctx, m, "ADVAPI32.dll", name, args);
    assert_eq!(advapi(&ctx, &mut m, "CryptAcquireContextW", &[HEAP, 0, 0, 24, 0xF000_0000]), 1);
    let provider = m.read_u64_at(HEAP).unwrap();
    assert_eq!(advapi(&ctx, &mut m, "CryptCreateHash", &[provider, 0x800C, 0, 0, HEAP + 8]), 1);
    let hash = m.read_u64_at(HEAP + 8).unwrap();
    let (value, back, length) = (HEAP + 0x100, HEAP + 0x200, HEAP + 0x300);
    m.write_bytes_at(value, &[0x5C; 32]).unwrap();
    assert_eq!(advapi(&ctx, &mut m, "CryptSetHashParam", &[hash, 2, value, 0]), 1);
    m.write_u32_at(length, 32).unwrap();
    assert_eq!(advapi(&ctx, &mut m, "CryptGetHashParam", &[hash, 2, back, length, 0]), 1);
    assert_eq!(m.read_bytes_at(back, 32), Some(vec![0x5C; 32]), "the value read whole");
    // No key signs it; the length left as it was.
    m.write_u32_at(length, 64).unwrap();
    assert_eq!(advapi(&ctx, &mut m, "CryptSignHashW", &[hash, 2, 0, 0, back, length]), 0);
    assert_eq!(m.read_u32_at(length), Some(64));
    // BCryptVerifySignature of an AES key: its hash and signature there.
    let bcrypt = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| call(ctx, m, "bcrypt.dll", name, args);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptGenerateSymmetricKey", &[0x1A1, HEAP + 0x10, 0, 0, value, 16, 0]), 0);
    let key = m.read_u64_at(HEAP + 0x10).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptVerifySignature", &[key, 0, value, 32, back, 64, 0]) as u32, 0xC000_00BB);
    // CertVerifyTimeValidity: the time and the CERT_INFO up there.
    let (time, info) = (HEAP + 0x400, HEAP + 0x500);
    m.write_u64_at(time, 5).unwrap();
    m.write_u64_at(info + 0x40, 10).unwrap();
    m.write_u64_at(info + 0x48, 20).unwrap();
    assert_eq!(call(&ctx, &mut m, "CRYPT32.dll", "CertVerifyTimeValidity", &[time, info]) as u32, u32::MAX, "before NotBefore");
    low_half_untouched(&m);
}

/// A provider, hash or key above 4 GiB whose low half is one of OTW's
/// (Round 19 of #2028): none of OTW's, so ERROR_INVALID_HANDLE (6) or
/// STATUS_INVALID_HANDLE, and the one at its low half is neither used,
/// released nor destroyed.
#[test]
fn a_crypto_handle_above_4_gib_is_none_of_otws() {
    let (ctx, mut m) = x64();
    let advapi = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| call(ctx, m, "ADVAPI32.dll", name, args);
    let bcrypt = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| call(ctx, m, "bcrypt.dll", name, args) as u32;
    let alias = |handle: u64| (1 << 32) | handle;
    let last_error = |ctx: &ApiContext| ctx.shared.borrow().last_error;
    assert_eq!(advapi(&ctx, &mut m, "CryptAcquireContextA", &[HEAP, 0, 0, 24, 0xF000_0000]), 1);
    let provider = m.read_u64_at(HEAP).unwrap();
    assert_eq!(advapi(&ctx, &mut m, "CryptCreateHash", &[provider, 0x800C, 0, 0, HEAP + 8]), 1);
    let hash = m.read_u64_at(HEAP + 8).unwrap();
    let data = HEAP + 0x20;
    m.write_bytes_at(data, b"abc").unwrap();
    assert_eq!(advapi(&ctx, &mut m, "CryptHashData", &[alias(hash), data, 3, 0]), 0);
    assert_eq!(last_error(&ctx), 6, "CryptHashData");
    assert_eq!(advapi(&ctx, &mut m, "CryptDestroyHash", &[alias(hash)]), 0);
    assert_eq!(advapi(&ctx, &mut m, "CryptReleaseContext", &[alias(provider), 0]), 0);
    assert_eq!(last_error(&ctx), 6, "CryptReleaseContext");
    // Still there: the hash takes "abc" and gives SHA-256's value.
    assert_eq!(advapi(&ctx, &mut m, "CryptHashData", &[hash, data, 3, 0]), 1);
    let (value, length) = (HEAP + 0x40, HEAP + 0x80);
    m.write_u32_at(length, 32).unwrap();
    assert_eq!(advapi(&ctx, &mut m, "CryptGetHashParam", &[hash, 2, value, length, 0]), 1);
    assert_eq!(m.read_bytes_at(value, 4), Some(ABC.to_vec()));
    assert_eq!(advapi(&ctx, &mut m, "CryptDestroyHash", &[hash]), 1);
    assert_eq!(advapi(&ctx, &mut m, "CryptReleaseContext", &[provider, 0]), 1);
    // BCRYPT's algorithm and hash.
    let id = HEAP + 0x100;
    m.write_bytes_at(id, &wide("SHA256")).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptOpenAlgorithmProvider", &[HEAP + 0x140, id, 0, 0]), 0);
    let algorithm = m.read_u64_at(HEAP + 0x140).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptCreateHash", &[algorithm, HEAP + 0x150, 0, 0, 0, 0, 0]), 0);
    let bhash = m.read_u64_at(HEAP + 0x150).unwrap();
    const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptHashData", &[alias(bhash), data, 3, 0]), STATUS_INVALID_HANDLE);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptDestroyHash", &[alias(bhash)]), STATUS_INVALID_HANDLE);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptCloseAlgorithmProvider", &[alias(algorithm), 0]), STATUS_INVALID_HANDLE);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptHashData", &[bhash, data, 3, 0]), 0);
    let finished = HEAP + 0x180;
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptFinishHash", &[bhash, finished, 32, 0]), 0);
    assert_eq!(m.read_bytes_at(finished, 4), Some(ABC.to_vec()));
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptDestroyHash", &[bhash]), 0);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptCloseAlgorithmProvider", &[algorithm, 0]), 0);
    low_half_untouched(&m);
}
