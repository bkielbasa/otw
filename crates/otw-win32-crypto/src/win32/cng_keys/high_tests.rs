//! BCRYPT's symmetric keys take a 64-bit program's pointers whole (#2028,
//! #2099): the helpers here take the call's narrow argument list, and
//! their names, values, buffers, sizes and key handles' outs were read and
//! written at the pointers' low halves. Each call is made as the program
//! makes it, with every pointer at 0x8_0000_0000 and up (the first one's
//! low half 0, which was NULL); a key's handle (BCRYPT_KEY_HANDLE, a
//! pointer) is 8 bytes; what a call gives up there is what it gives a
//! buffer below 4 GiB; nothing is written in the low 64 KiB.
//!
//! The SDK's x64 layouts relied on: BCryptBufferDesc { ulVersion 0,
//! cBuffers 4, pBuffers 8 }; BCryptBuffer { cbBuffer 0, BufferType 4,
//! pvBuffer 8 }, 16 bytes; BCRYPT_KEY_DATA_BLOB_HEADER { dwMagic 0,
//! dwVersion 4, cbKeyData 8 }, the key at 12 (no pointers).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
/// Below 4 GiB, to compare with.
const LOW: u64 = 0x5000_0000;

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

#[test]
fn a_keys_properties_generation_export_import_and_copy_are_read_and_written_whole() {
    let (ctx, mut m) = x64();
    let name = wide(&mut m, HEAP, "AES");
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptOpenAlgorithmProvider", &[HEAP + 0x100, name, 0, 0]), 0);
    let aes = m.read_u64_at(HEAP + 0x100).unwrap();
    // BCryptGetProperty: the property's name, the value and its size
    // where they are, as a buffer below 4 GiB gets them.
    let property = wide(&mut m, HEAP + 0x200, "ObjectLength");
    m.write_u64_at(HEAP + 0x300, u64::MAX).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptGetProperty", &[aes, property, HEAP + 0x300, 4, HEAP + 0x308, 0]), 0);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptGetProperty", &[aes, property, LOW, 4, LOW + 8, 0]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x300), m.read_u32_at(LOW));
    assert_eq!(m.read_u32_at(HEAP + 0x308), Some(4));
    // BCryptSetProperty: ChainingMode's value read whole.
    let (mode, ecb) = (wide(&mut m, HEAP + 0x400, "ChainingMode"), wide(&mut m, HEAP + 0x480, "ChainingModeECB"));
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptSetProperty", &[aes, mode, ecb, 32, 0]), 0);
    let (value, size) = (HEAP + 0x500, HEAP + 0x580);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptGetProperty", &[aes, mode, value, 64, size, 0]), 0);
    assert_eq!(m.read_bytes_at(value, 32), m.read_bytes_at(ecb, 32));
    // A key from a secret above 4 GiB, its handle 8 bytes there.
    let secret: Vec<u8> = (1..=16).collect();
    m.write_bytes_at(HEAP + 0x600, &secret).unwrap();
    m.write_u64_at(HEAP + 0x700, u64::MAX).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptGenerateSymmetricKey", &[aes, HEAP + 0x700, 0, 0, HEAP + 0x600, 16, 0]), 0);
    let key = m.read_u64_at(HEAP + 0x700).unwrap();
    assert!(key != 0 && key < 1 << 32, "a handle, written whole: {key:#x}");
    // BCryptExportKey: the blob's type read whole, the blob and its size
    // written whole.
    let kind = wide(&mut m, HEAP + 0x800, "KeyDataBlob");
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptExportKey", &[key, 0, kind, HEAP + 0x900, 64, HEAP + 0x980, 0]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x980), Some(28));
    assert_eq!(m.read_bytes_at(HEAP + 0x900 + 12, 16), Some(secret.clone()));
    // BCryptImportKey of it from up there, and BCryptDuplicateKey: their
    // handles 8 bytes, the same key.
    m.write_u64_at(HEAP + 0xA00, u64::MAX).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptImportKey", &[aes, 0, kind, HEAP + 0xA00, 0, 0, HEAP + 0x900, 28, 0]), 0);
    let imported = m.read_u64_at(HEAP + 0xA00).unwrap();
    assert!(imported != 0 && imported < 1 << 32 && imported != key);
    m.write_u64_at(HEAP + 0xA08, u64::MAX).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptDuplicateKey", &[imported, HEAP + 0xA08, 0, 0, 0]), 0);
    let copy = m.read_u64_at(HEAP + 0xA08).unwrap();
    assert!(copy != 0 && copy < 1 << 32);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptExportKey", &[copy, 0, kind, HEAP + 0xB00, 64, HEAP + 0xB80, 0]), 0);
    assert_eq!(m.read_bytes_at(HEAP + 0xB00 + 12, 16), Some(secret));
    // NULL &key: a bad parameter; a pointer whose low half is 0 is none.
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptDuplicateKey", &[copy, 0, 0, 0, 0]), 0xC000_000D);
    low_half_untouched(&m);
}

/// A BCryptBufferDesc of one buffer at `at` (its list and data after it).
fn parameters(m: &mut High, at: u64, kind: u32, data: &[u8]) -> u64 {
    m.write_u32_at(at, 0).unwrap();
    m.write_u32_at(at + 4, 1).unwrap();
    m.write_u64_at(at + 8, at + 0x20).unwrap();
    m.write_u32_at(at + 0x20, data.len() as u32).unwrap();
    m.write_u32_at(at + 0x24, kind).unwrap();
    m.write_u64_at(at + 0x28, at + 0x40).unwrap();
    m.write_bytes_at(at + 0x40, data).unwrap();
    at
}

#[test]
fn a_key_derivations_parameters_and_output_are_read_and_written_whole() {
    let (ctx, mut m) = x64();
    let name = wide(&mut m, HEAP, "SP800_108_CTR_HMAC");
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptOpenAlgorithmProvider", &[HEAP + 0x100, name, 0, 0]), 0);
    let kdf = m.read_u64_at(HEAP + 0x100).unwrap();
    m.write_bytes_at(HEAP + 0x200, &[7; 32]).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptGenerateSymmetricKey", &[kdf, HEAP + 0x300, 0, 0, HEAP + 0x200, 32, 0]), 0);
    let key = m.read_u64_at(HEAP + 0x300).unwrap();
    // KDF_LABEL (13): the same derivation through parameters above and
    // below 4 GiB.
    let high = parameters(&mut m, HEAP + 0x1000, 13, b"label2028");
    let low = parameters(&mut m, LOW, 13, b"label2028");
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptKeyDerivation", &[key, low, LOW + 0x100, 32, LOW + 0x200, 0]), 0);
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptKeyDerivation", &[key, high, HEAP + 0x2000, 32, HEAP + 0x2100, 0]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x2100), Some(32));
    let derived = m.read_bytes_at(HEAP + 0x2000, 32).unwrap();
    assert_eq!(Some(derived.clone()), m.read_bytes_at(LOW + 0x100, 32));
    // Without the label: another key (the parameters were read).
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptKeyDerivation", &[key, 0, HEAP + 0x3000, 32, HEAP + 0x3100, 0]), 0);
    assert_ne!(m.read_bytes_at(HEAP + 0x3000, 32), Some(derived));
    low_half_untouched(&m);
}
