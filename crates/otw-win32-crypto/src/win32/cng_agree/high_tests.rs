//! BCRYPT's key agreement takes a 64-bit program's pointers whole (#2102):
//! the helpers here take the call's narrow argument list, and an ECDH
//! provider's name, the key pairs' and secrets' outs, the blobs, their
//! types and sizes, and BCryptDeriveKey's KDF name, output and size were
//! read and written at the pointers' low halves (BCryptOpenAlgorithmProvider
//! of "ECDH_P256" named above 4 GiB with a low half of 0 read no name, and
//! no ECDH provider was opened). Each call is made as the program makes
//! it, every pointer at 0x8_0000_0000 and up; a handle (a pointer) is 8
//! bytes; what a call gives up there is what it gives a buffer below
//! 4 GiB; nothing is written in the low 64 KiB.
//!
//! The SDK's x64 layouts relied on: BCRYPT_ECCKEY_BLOB { dwMagic 0, cbKey
//! 4 }, X, Y and d after it (no pointers); BCryptBufferDesc and
//! BCryptBuffer as in cng_keys/high_tests.rs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
/// Below 4 GiB, to compare with.
const LOW: u64 = 0x5000_0000;
/// BCRYPT_ECDH_PUBLIC_P256_MAGIC ('ECK1') and the private ('ECK2').
const P256_PUBLIC: u32 = 0x314B_4345;
const P256_PRIVATE: u32 = 0x324B_4345;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn bcrypt(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u32 {
    let outcome = SystemCalls::call(ctx, m, "bcrypt.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    outcome.unwrap_or_else(|| panic!("{name} not handled")).value
}

fn wide(m: &mut High, at: u64, text: &str) -> u64 {
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(at, &bytes).unwrap();
    at
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// A handle written 8 bytes at `at` (its high half not left as it was).
fn handle_at(m: &mut High, at: u64) -> u64 {
    let handle = m.read_u64_at(at).unwrap();
    assert!(handle != 0 && handle < 1 << 32, "a handle, written whole at {at:#x}: {handle:#x}");
    handle
}

#[test]
fn an_ecdh_providers_keys_blobs_and_secrets_are_read_and_written_whole() {
    let (ctx, mut m) = x64();
    // The name at the heap's start: its low half 0.
    let name = wide(&mut m, HEAP, "ECDH_P256");
    m.write_u64_at(HEAP + 0x100, u64::MAX).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptOpenAlgorithmProvider", &[HEAP + 0x100, name, 0, 0]), 0);
    let p256 = handle_at(&mut m, HEAP + 0x100);
    let algorithm = wide(&mut m, HEAP + 0x180, "AlgorithmName");
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptGetProperty", &[p256, algorithm, HEAP + 0x1C0, 64, HEAP + 0x1B8, 0]), 0);
    assert_eq!(m.read_bytes_at(HEAP + 0x1C0, 20), m.read_bytes_at(name, 20), "an ECDH provider of its own");
    // Two key pairs, their handles 8 bytes up there.
    for out in [HEAP + 0x200, HEAP + 0x208] {
        m.write_u64_at(out, u64::MAX).unwrap();
        assert_eq!(bcrypt(&ctx, &mut m, "BCryptGenerateKeyPair", &[p256, out, 256, 0]), 0);
        let key = handle_at(&mut m, out);
        assert_eq!(bcrypt(&ctx, &mut m, "BCryptFinalizeKeyPair", &[key, 0]), 0);
    }
    let (a, b) = (m.read_u64_at(HEAP + 0x200).unwrap(), m.read_u64_at(HEAP + 0x208).unwrap());
    // BCryptExportKey: the blob type read, the size and the blob written
    // whole; the size first with no output.
    let private = wide(&mut m, HEAP + 0x300, "ECCPRIVATEBLOB");
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptExportKey", &[a, 0, private, 0, 0, HEAP + 0x380, 0]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x380), Some(8 + 3 * 32));
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptExportKey", &[a, 0, private, HEAP + 0x400, 256, HEAP + 0x388, 0]), 0);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptExportKey", &[a, 0, private, LOW, 256, LOW + 0x200, 0]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x400), Some(P256_PRIVATE));
    assert_eq!(m.read_bytes_at(HEAP + 0x400, 104), m.read_bytes_at(LOW, 104));
    // b's public blob, imported from up there: its handle 8 bytes.
    let public = wide(&mut m, HEAP + 0x500, "ECCPUBLICBLOB");
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptExportKey", &[b, 0, public, HEAP + 0x600, 256, HEAP + 0x580, 0]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x600), Some(P256_PUBLIC));
    m.write_u64_at(HEAP + 0x700, u64::MAX).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptImportKeyPair", &[p256, 0, public, HEAP + 0x700, HEAP + 0x600, 72, 0]), 0);
    let b_public = handle_at(&mut m, HEAP + 0x700);
    // The private one too, from its blob above 4 GiB: the same key.
    m.write_u64_at(HEAP + 0x708, u64::MAX).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptImportKeyPair", &[p256, 0, private, HEAP + 0x708, HEAP + 0x400, 104, 0]), 0);
    let a_copy = handle_at(&mut m, HEAP + 0x708);
    // Agreement of a with b's public key, and of a's copy: their secrets'
    // handles 8 bytes; TRUNCATE's output and size written whole, the same
    // secret both ways and as a buffer below 4 GiB gets it.
    let truncate = wide(&mut m, HEAP + 0x800, "TRUNCATE");
    let mut outputs = Vec::new();
    for (key, out) in [(a, HEAP + 0x900), (a_copy, HEAP + 0x908)] {
        m.write_u64_at(out, u64::MAX).unwrap();
        assert_eq!(bcrypt(&ctx, &mut m, "BCryptSecretAgreement", &[key, b_public, out, 0]), 0);
        let secret = handle_at(&mut m, out);
        let at = HEAP + 0xA00 + (out - HEAP - 0x900) * 0x10;
        assert_eq!(bcrypt(&ctx, &mut m, "BCryptDeriveKey", &[secret, truncate, 0, at, 32, HEAP + 0xB00, 0]), 0);
        assert_eq!(m.read_u32_at(HEAP + 0xB00), Some(32));
        outputs.push(m.read_bytes_at(at, 32).unwrap());
    }
    assert_eq!(outputs[0], outputs[1]);
    m.write_u64_at(LOW + 0x300, 0).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptSecretAgreement", &[a, b_public, LOW + 0x300, 0]), 0);
    let secret = m.read_u64_at(LOW + 0x300).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptDeriveKey", &[secret, truncate, 0, LOW + 0x400, 32, LOW + 0x500, 0]), 0);
    assert_eq!(m.read_bytes_at(LOW + 0x400, 32).as_ref(), Some(&outputs[0]));
    // A NULL output: the size only, written whole.
    m.write_u32_at(HEAP + 0xB08, 0).unwrap();
    let secret = m.read_u64_at(HEAP + 0x900).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptDeriveKey", &[secret, truncate, 0, 0, 0, HEAP + 0xB08, 0]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0xB08), Some(32));
    // NULL outs are bad parameters; a pointer whose low half is 0 is none.
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptGenerateKeyPair", &[p256, 0, 256, 0]), 0xC000_000D);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptSecretAgreement", &[a, b_public, 0, 0]), 0xC000_000D);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptExportKey", &[a, 0, private, 0, 0, 0, 0]), 0xC000_000D);
    low_half_untouched(&m);
}

#[test]
fn a_derivations_parameters_are_read_whole() {
    let (ctx, mut m) = x64();
    let name = wide(&mut m, HEAP, "ECDH_P256");
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptOpenAlgorithmProvider", &[HEAP + 0x100, name, 0, 0]), 0);
    let p256 = m.read_u64_at(HEAP + 0x100).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptGenerateKeyPair", &[p256, HEAP + 0x200, 256, 0]), 0);
    let key = m.read_u64_at(HEAP + 0x200).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptFinalizeKeyPair", &[key, 0]), 0);
    let hash = wide(&mut m, HEAP + 0x300, "HASH");
    // KDF_HASH_ALGORITHM (0) "SHA256" in a BCryptBufferDesc above 4 GiB,
    // and the same below: one result, 32 bytes (SHA1's default 20).
    let sha256: Vec<u8> = "SHA256".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let derive = |m: &mut High, desc: u64, out: u64| {
        m.write_u32_at(desc, 0).unwrap();
        m.write_u32_at(desc + 4, 1).unwrap();
        m.write_u64_at(desc + 8, desc + 0x20).unwrap();
        m.write_u32_at(desc + 0x20, sha256.len() as u32).unwrap();
        m.write_u32_at(desc + 0x24, 0).unwrap();
        m.write_u64_at(desc + 0x28, desc + 0x40).unwrap();
        m.write_bytes_at(desc + 0x40, &sha256).unwrap();
        assert_eq!(bcrypt(&ctx, m, "BCryptSecretAgreement", &[key, key, out, 0]), 0);
        let secret = m.read_u64_at(out).unwrap();
        assert_eq!(bcrypt(&ctx, m, "BCryptDeriveKey", &[secret, hash, desc, out + 0x10, 64, out + 8, 0]), 0);
        assert_eq!(m.read_u32_at(out + 8), Some(32));
        m.read_bytes_at(out + 0x10, 32).unwrap()
    };
    let high = derive(&mut m, HEAP + 0x1000, HEAP + 0x2000);
    let low = derive(&mut m, LOW, LOW + 0x1000);
    assert_eq!(high, low);
    low_half_untouched(&m);
}
