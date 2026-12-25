//! NCRYPT's refusals against `fib2152.c ncrypt` (Server 2025), and
//! BCryptVerifySignature's and CryptoAPI's hash and signing calls against
//! `bcrypt` and `crypt` (`../testdata/fib2152-windows.txt`), through the
//! DLLs a program imports them from.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::{self, Sparse};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../testdata/fib2152-windows.txt");

fn windows(section: &str, case: &str) -> &'static str {
    let prefix = format!("x64 {section} {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}"))
}

fn call(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

const VALUE: u64 = 0x1000;
const LEN: u64 = 0x1100;
const OUT: u64 = 0x1200;
const BACK: u64 = 0x1300;
const NAME: u64 = 0x1400;

fn x64() -> (ApiContext, Sparse) {
    let (ctx, mut m) = testing::x64();
    let value: Vec<u8> = (0..64).collect();
    m.write_bytes(VALUE as u32, &value).unwrap();
    (ctx, m)
}

#[test]
fn ncrypt_has_no_handles_of_its_own() {
    let (ctx, mut m) = x64();
    let free = call(&ctx, &mut m, "ncrypt.dll", "NCryptFreeObject", &[0]);
    assert_eq!(format!("0x{free:08x}"), windows("ncrypt", "free-zero"));
    m.write_u32_at(LEN, 0).unwrap();
    let sign = call(&ctx, &mut m, "ncrypt.dll", "NCryptSignHash", &[0, 0, VALUE, 32, 0, 0, LEN, 0]);
    assert_eq!(format!("0x{sign:08x} len {}", m.read_u32_at(LEN).unwrap()), windows("ncrypt", "sign-zero"));
}

#[test]
fn bcrypt_verify_signature_refuses_keys_that_do_not_sign() {
    let (ctx, mut m) = x64();
    let verify = |m: &mut Sparse, key: u64, hash: u64, signature: u64| {
        let status = call(&ctx, m, "bcrypt.dll", "BCryptVerifySignature", &[key, 0, hash, 32, signature, 64, 0]);
        format!("0x{status:08x}")
    };
    assert_eq!(verify(&mut m, 0, VALUE, VALUE), windows("bcrypt", "verify-null-key"));
    // An AES key (BCRYPT_AES_ALG_HANDLE's pseudo-handle, 0x1A1).
    let made = call(&ctx, &mut m, "bcrypt.dll", "BCryptGenerateSymmetricKey", &[0x1A1, OUT, 0, 0, VALUE, 16, 0]);
    assert_eq!(format!("0x{made:08x}"), windows("bcrypt", "aes-key"));
    let key = m.read_u64_at(OUT).unwrap();
    assert_eq!(verify(&mut m, key, VALUE, VALUE), windows("bcrypt", "verify-aes-key"));
    assert_eq!(verify(&mut m, key, 0, 0), windows("bcrypt", "verify-aes-key-nulls"));
    // An ECDH P-256 key pair.
    let units: Vec<u8> = "ECDH_P256\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes(NAME as u32, &units).unwrap();
    assert_eq!(call(&ctx, &mut m, "bcrypt.dll", "BCryptOpenAlgorithmProvider", &[OUT, NAME, 0, 0]), 0);
    let provider = m.read_u64_at(OUT).unwrap();
    assert_eq!(call(&ctx, &mut m, "bcrypt.dll", "BCryptGenerateKeyPair", &[provider, OUT, 256, 0]), 0);
    let pair = m.read_u64_at(OUT).unwrap();
    assert_eq!(call(&ctx, &mut m, "bcrypt.dll", "BCryptFinalizeKeyPair", &[pair, 0]), 0);
    assert_eq!(verify(&mut m, pair, VALUE, VALUE), windows("bcrypt", "verify-ecdh-key"));
}

/// A CryptoAPI call's "ret R err 0xE" as the probe prints it.
fn answer(ctx: &ApiContext, ret: u64) -> String {
    format!("ret {ret} err {:#x}", ctx.shared.borrow().last_error)
}

#[test]
fn a_hashs_value_is_set_and_no_key_signs_it() {
    let (ctx, mut m) = x64();
    // (SetLastError(0) before each, as the probe: the error is the
    // thread's.)
    let advapi = |m: &mut Sparse, name: &str, args: &[u64]| {
        call(&ctx, m, "KERNEL32.dll", "SetLastError", &[0]);
        call(&ctx, m, "ADVAPI32.dll", name, args)
    };
    // PROV_RSA_AES, CRYPT_VERIFYCONTEXT; a SHA-256 hash.
    assert_eq!(advapi(&mut m, "CryptAcquireContextW", &[OUT, 0, 0, 24, 0xF000_0000]), 1);
    let provider = m.read_u64_at(OUT).unwrap();
    assert_eq!(advapi(&mut m, "CryptCreateHash", &[provider, 0x800C, 0, 0, OUT]), 1);
    let hash = m.read_u64_at(OUT).unwrap();
    let set = |m: &mut Sparse, hash: u64, parameter: u64, data: u64, flags: u64| {
        let ret = advapi(m, "CryptSetHashParam", &[hash, parameter, data, flags]);
        answer(&ctx, ret)
    };
    assert_eq!(set(&mut m, hash, 2, VALUE, 0), windows("crypt", "sethash-hashval"));
    m.write_u32_at(LEN, 64).unwrap();
    let got = advapi(&mut m, "CryptGetHashParam", &[hash, 2, BACK, LEN, 0]);
    let same = m.read_bytes(BACK as u32, 32) == m.read_bytes(VALUE as u32, 32);
    assert_eq!(format!("ret {got} len {} same {}", m.read_u32_at(LEN).unwrap(), u8::from(same)), windows("crypt", "gethash-after-set"));
    let ret = advapi(&mut m, "CryptHashData", &[hash, VALUE, 4, 0]);
    assert_eq!(answer(&ctx, ret), windows("crypt", "hashdata-after-set"));
    assert_eq!(set(&mut m, hash, 2, VALUE, 0), windows("crypt", "sethash-again"));
    for (case, parameter, flags) in [("sethash-param-99", 0x99, 0), ("sethash-flags-1", 2, 1), ("sethash-hmac-info", 5, 0), ("sethash-hashsize", 4, 0), ("sethash-algid", 1, 0)] {
        assert_eq!(set(&mut m, hash, parameter, VALUE, flags), windows("crypt", case), "{case}");
    }
    assert_eq!(set(&mut m, 0, 2, VALUE, 0), windows("crypt", "sethash-null-hash"));
    assert_eq!(set(&mut m, hash, 2, 0, 0), windows("crypt", "sethash-null-data"));
    // An MD5 hash given data, then its value.
    assert_eq!(advapi(&mut m, "CryptCreateHash", &[provider, 0x8003, 0, 0, OUT]), 1);
    let md5 = m.read_u64_at(OUT).unwrap();
    assert_eq!(advapi(&mut m, "CryptHashData", &[md5, VALUE, 4, 0]), 1);
    let ret = set(&mut m, md5, 2, VALUE, 0);
    m.write_u32_at(LEN, 64).unwrap();
    advapi(&mut m, "CryptGetHashParam", &[md5, 2, BACK, LEN, 0]);
    let same = m.read_bytes(BACK as u32, 16) == m.read_bytes(VALUE as u32, 16);
    assert_eq!(format!("{ret} len {} same {}", m.read_u32_at(LEN).unwrap(), u8::from(same)), windows("crypt", "sethash-after-data"));

    // CryptSignHashW (hash, spec, description, flags, signature, &length).
    let sign = |m: &mut Sparse, hash: u64, spec: u64, description: u64, flags: u64, out: u64| {
        m.write_u32_at(LEN, 64).unwrap();
        let ret = advapi(m, "CryptSignHashW", &[hash, spec, description, flags, out, LEN]);
        answer(&ctx, ret)
    };
    let length = |m: &mut Sparse| format!(" len {}", m.read_u32_at(LEN).unwrap());
    let line = sign(&mut m, hash, 2, 0, 0, 0) + &length(&mut m);
    assert_eq!(line, windows("crypt", "sign-signature"));
    let line = sign(&mut m, hash, 1, 0, 0, BACK) + &length(&mut m);
    assert_eq!(line, windows("crypt", "sign-keyexchange"));
    assert_eq!(sign(&mut m, hash, 7, 0, 0, BACK), windows("crypt", "sign-spec-7"));
    assert_eq!(sign(&mut m, hash, 2, NAME, 0, BACK), windows("crypt", "sign-description"));
    assert_eq!(sign(&mut m, hash, 2, 0, 0x80, BACK), windows("crypt", "sign-flags-80"));
    assert_eq!(sign(&mut m, 0, 2, 0, 0, BACK), windows("crypt", "sign-null-hash"));
}
