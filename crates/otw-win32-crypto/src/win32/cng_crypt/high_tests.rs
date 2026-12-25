//! BCryptEncrypt and BCryptDecrypt take a 64-bit program's pointers whole
//! (#2102): the input, the padding info (BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO
//! and the nonce, data, tag and MAC context it points to), the IV, the
//! output and &result were read and written at their low halves. Each
//! call is made as the program makes it, every pointer at 0x8_0000_0000
//! and up; what a call gives up there is what it gives buffers below
//! 4 GiB; nothing is written in the low 64 KiB.
//!
//! The SDK's x64 BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO relied on: cbSize
//! 0, dwInfoVersion 4, pbNonce 8, cbNonce 16, pbAuthData 24, cbAuthData
//! 32, pbTag 40, cbTag 48, pbMacContext 56, cbMacContext 64, cbAAD 68,
//! cbData (a ULONGLONG) 72, dwFlags 80; 88 bytes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
/// Below 4 GiB, to compare with.
const LOW: u64 = 0x5000_0000;
/// BCRYPT_BLOCK_PADDING; BCRYPT_AUTH_MODE_CHAIN_CALLS_FLAG.
const PADDING: u64 = 1;
const CHAIN_CALLS: u32 = 1;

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

/// An AES key of `mode` ("ChainingModeCBC", ...), its names at `at`.
fn aes_key(ctx: &ApiContext, m: &mut High, at: u64, mode: &str) -> u64 {
    let name = wide(m, at, "AES");
    assert_eq!(bcrypt(ctx, m, "BCryptOpenAlgorithmProvider", &[at + 0x40, name, 0, 0]), 0);
    let aes = m.read_u64_at(at + 0x40).unwrap();
    let (property, value) = (wide(m, at + 0x80, "ChainingMode"), wide(m, at + 0x100, mode));
    assert_eq!(bcrypt(ctx, m, "BCryptSetProperty", &[aes, property, value, (mode.len() as u64 + 1) * 2, 0]), 0);
    m.write_bytes_at(at + 0x200, &[0x2A; 16]).unwrap();
    assert_eq!(bcrypt(ctx, m, "BCryptGenerateSymmetricKey", &[aes, at + 0x300, 0, 0, at + 0x200, 16, 0]), 0);
    m.read_u64_at(at + 0x300).unwrap()
}

#[test]
fn a_padded_cbc_encryptions_input_iv_output_and_result_are_whole() {
    let (ctx, mut m) = x64();
    let key = aes_key(&ctx, &mut m, HEAP + 0x1000, "ChainingModeCBC");
    let plain = b"pointer round 14, #2102";
    // Up there: the input at the heap's start (its low half 0).
    let run = |m: &mut High, at: u64, decrypt: bool, input: &[u8]| {
        let (data, iv, out, result) = (at, at + 0x100, at + 0x200, at + 0x300);
        m.write_bytes_at(data, input).unwrap();
        m.write_bytes_at(iv, &[7; 16]).unwrap();
        m.write_u32_at(result, u32::MAX).unwrap();
        let name = if decrypt { "BCryptDecrypt" } else { "BCryptEncrypt" };
        let status = bcrypt(&ctx, m, name, &[key, data, input.len() as u64, 0, iv, 16, out, 64, result, PADDING]);
        assert_eq!(status, 0, "{name} at {at:#x}");
        let size = m.read_u32_at(result).unwrap();
        (m.read_bytes_at(out, size as usize).unwrap(), m.read_bytes_at(iv, 16).unwrap())
    };
    let (high, high_iv) = run(&mut m, HEAP, false, plain);
    let (low, low_iv) = run(&mut m, LOW, false, plain);
    assert_eq!(high.len(), 32);
    assert_eq!((&high, &high_iv), (&low, &low_iv), "the same ciphertext, the IV buffer updated as below 4 GiB");
    assert_ne!(high_iv, vec![7; 16]);
    let (back, _) = run(&mut m, HEAP + 0x800, true, &high);
    assert_eq!(back, plain);
    // NULL &result is a bad parameter; a pointer whose low half is 0 is none.
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptEncrypt", &[key, HEAP, 16, 0, 0, 0, 0, 0, 0, 0]), 0xC000_000D);
    low_half_untouched(&m);
}

/// A BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO at `at` (x64), its nonce, data,
/// tag and MAC context after it.
fn auth_info(m: &mut High, at: u64, flags: u32) -> u64 {
    m.write_bytes_at(at, &[0; 88]).unwrap();
    m.write_u32_at(at, 88).unwrap();
    m.write_u32_at(at + 4, 1).unwrap();
    m.write_bytes_at(at + 0x100, &[0x11; 12]).unwrap();
    m.write_u64_at(at + 8, at + 0x100).unwrap();
    m.write_u32_at(at + 16, 12).unwrap();
    m.write_bytes_at(at + 0x200, b"additional").unwrap();
    m.write_u64_at(at + 24, at + 0x200).unwrap();
    m.write_u32_at(at + 32, 10).unwrap();
    m.write_u64_at(at + 40, at + 0x300).unwrap();
    m.write_u32_at(at + 48, 16).unwrap();
    m.write_u64_at(at + 56, at + 0x400).unwrap();
    m.write_u32_at(at + 64, 16).unwrap();
    m.write_u32_at(at + 80, flags).unwrap();
    at
}

#[test]
fn a_gcm_encryptions_info_and_its_buffers_are_read_and_written_whole() {
    let (ctx, mut m) = x64();
    let key = aes_key(&ctx, &mut m, HEAP + 0x8000, "ChainingModeGCM");
    let plain: Vec<u8> = (0..32).collect();
    // One call: the output and the tag where the info says, as below.
    let once = |m: &mut High, at: u64| {
        let info = auth_info(m, at, 0);
        m.write_bytes_at(at + 0x500, &plain).unwrap();
        let status = bcrypt(&ctx, m, "BCryptEncrypt", &[key, at + 0x500, 32, info, 0, 0, at + 0x600, 32, at + 0x700, 0]);
        assert_eq!(status, 0);
        assert_eq!(m.read_u32_at(at + 0x700), Some(32));
        (m.read_bytes_at(at + 0x600, 32).unwrap(), m.read_bytes_at(at + 0x300, 16).unwrap())
    };
    let high = once(&mut m, HEAP);
    assert_eq!(high, once(&mut m, LOW));
    // Chained: the first call's MAC context, cbAAD, cbData, flags and IV
    // buffer written whole; the last's tag the one call's.
    let info = auth_info(&mut m, HEAP + 0x2000, CHAIN_CALLS);
    let (data, out, iv, result) = (HEAP + 0x2500, HEAP + 0x2600, HEAP + 0x2800, HEAP + 0x2900);
    m.write_bytes_at(data, &plain).unwrap();
    let first = [key, data, 16, info, iv, 16, out, 16, result, 0];
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptEncrypt", &first), 0);
    assert_eq!(m.read_u32_at(info + 68), Some(10), "cbAAD");
    assert_eq!(m.read_u64_at(info + 72), Some(16), "cbData");
    assert_eq!(m.read_u32_at(info + 80), Some(CHAIN_CALLS | 2), "in progress");
    assert_ne!(m.read_bytes_at(info + 0x400, 16), Some(vec![0; 16]), "the MAC context");
    assert_ne!(m.read_bytes_at(iv, 16), Some(vec![0; 16]), "the next counter");
    m.write_u32_at(info + 80, 2).unwrap();
    assert_eq!(bcrypt(&ctx, &mut m, "BCryptEncrypt", &[key, data + 16, 16, info, iv, 16, out + 16, 16, result, 0]), 0);
    assert_eq!(m.read_bytes_at(out, 32), Some(high.0));
    assert_eq!(m.read_bytes_at(info + 0x300, 16), Some(high.1));
    assert_eq!(m.read_u32_at(info + 80), Some(0));
    low_half_untouched(&m);
}
