//! A 64-bit program's CERT_ENHKEY_USAGE blocks, sizes, OIDs and lists
//! above 4 GiB are read and written at their whole addresses (#2153).
//! VS Code's extension host (Chromium's trust store) asked
//! CertGetEnhancedKeyUsage for the usages of each root into a block of its
//! heap at 0x734c_008c_d340: OTW wrote the block at 0x008c_d340, inside
//! Code.exe's code, and the program read its own block as it was, a freed
//! slot PartitionAlloc had poisoned with 0xbadbad00 (the crash's
//! `reading 0xbadbad00badbad68`). The blocks are laid out as the 64-bit
//! answers measured on Windows (`testdata/chain1610-r1685-windows.txt`,
//! replayed below 4 GiB by `certusage::tests`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

/// The extension host's block, its low half inside Code.exe's image.
const BLOCK: u64 = 0x734c_008c_d340;
const SIZE: u64 = 0x734c_008c_d300;
const LOW: u32 = BLOCK as u32;

const SERVER: &str = "1.3.6.1.5.5.7.3.1";
const CLIENT: &str = "1.3.6.1.5.5.7.3.2";
const EMAIL: &str = "1.3.6.1.5.5.7.3.4";

/// PartitionAlloc's poison of a slot in its thread cache.
const POISON: [u8; 4] = 0xbadb_ad00u32.to_le_bytes();

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "CRYPT32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    m.write_bytes_at(BLOCK - 0x100, &POISON.repeat(0x100)).unwrap();
    (ctx, m)
}

/// The server certificate's context (its bytes below 4 GiB, as OTW's
/// contexts are).
fn server(ctx: &ApiContext, m: &mut High) -> u64 {
    let der = include_bytes!("testdata/chain1610/server.der");
    m.write_bytes(0x7000_0000, der).unwrap();
    let context = call(ctx, m, "CertCreateCertificateContext", &[1, 0x7000_0000, der.len() as u64]);
    assert_ne!(context, 0);
    context
}

/// Nothing written at the low halves of the block and the size.
fn low_halves_untouched(m: &High) {
    let written: Vec<u32> = (LOW - 0x100..LOW + 0x300).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// The OIDs of a 64-bit CERT_ENHKEY_USAGE at `at`, read whole, and where
/// its list is from the block's start.
fn usages(m: &mut High, at: u64) -> (u64, Vec<String>) {
    let count = m.read_u32_at(at).unwrap();
    assert_eq!(m.read_u32_at(at + 4), Some(0), "the count's padding");
    let list = m.read_u64_at(at + 8).unwrap();
    let texts = (0..u64::from(count))
        .map(|i| {
            let text = m.read_u64_at(list + 8 * i).unwrap();
            assert!(text > at && text < at + 0x200, "a text in the block: {text:#x}");
            String::from_utf8(crate::win32::read_cstr_at(m, text)).unwrap()
        })
        .collect();
    (list.wrapping_sub(at), texts)
}

#[test]
fn a_certificates_usages_are_written_in_a_block_above_4_gib() {
    let (ctx, mut m) = x64();
    let context = server(&ctx, &mut m);
    // The size asked for: the measured 42, at the whole address.
    m.write_u32_at(SIZE, 0x5555).unwrap();
    assert_eq!(call(&ctx, &mut m, "CertGetEnhancedKeyUsage", &[context, 0, 0, SIZE]), 1);
    assert_eq!(m.read_u32_at(SIZE), Some(42));
    // The block, in a slot that held PartitionAlloc's poison.
    assert_eq!(call(&ctx, &mut m, "CertGetEnhancedKeyUsage", &[context, 0, BLOCK, SIZE]), 1);
    assert_eq!(m.read_u32_at(SIZE), Some(42), "enough room: the size left alone");
    assert_ne!(m.read_bytes_at(BLOCK, 4), Some(POISON.to_vec()), "the block is written");
    assert_eq!(usages(&mut m, BLOCK), (16, vec![SERVER.to_string()]), "measured: count=1 list=16 24:{SERVER}");
    assert_eq!(m.read_u64_at(BLOCK + 16), Some(BLOCK + 24));
    // The extension's alone, as CryptDecodeObject lays it out (each text
    // on 8 bytes, the size rounded up and written back).
    m.write_u32_at(SIZE, 0x100).unwrap();
    assert_eq!(call(&ctx, &mut m, "CertGetEnhancedKeyUsage", &[context, 2, BLOCK, SIZE]), 1);
    assert_eq!(m.read_u32_at(SIZE), Some(48));
    assert_eq!(usages(&mut m, BLOCK), (16, vec![SERVER.to_string()]));
    // Too little room: ERROR_MORE_DATA, the size needed at the whole
    // address, the block untouched.
    m.write_bytes_at(BLOCK, &POISON).unwrap();
    m.write_u32_at(SIZE, 41).unwrap();
    assert_eq!(call(&ctx, &mut m, "CertGetEnhancedKeyUsage", &[context, 0, BLOCK, SIZE]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 234);
    assert_eq!(m.read_u32_at(SIZE), Some(42));
    assert_eq!(m.read_bytes_at(BLOCK, 4), Some(POISON.to_vec()));
    low_halves_untouched(&m);
}

#[test]
fn usages_set_and_added_are_read_from_above_4_gib() {
    let (ctx, mut m) = x64();
    let context = server(&ctx, &mut m);
    // A CERT_ENHKEY_USAGE of the program's: the block, its list and its
    // texts all above 4 GiB.
    let (list, client, email) = (BLOCK + 0x40, BLOCK + 0x80, BLOCK + 0xC0);
    m.write_bytes_at(client, &[CLIENT.as_bytes(), &[0]].concat()).unwrap();
    m.write_bytes_at(email, &[EMAIL.as_bytes(), &[0]].concat()).unwrap();
    m.write_u64_at(list, client).unwrap();
    m.write_u64_at(list + 8, email).unwrap();
    m.write_u32_at(BLOCK, 2).unwrap();
    m.write_u32_at(BLOCK + 4, 0).unwrap();
    m.write_u64_at(BLOCK + 8, list).unwrap();
    assert_eq!(call(&ctx, &mut m, "CertSetEnhancedKeyUsage", &[context, BLOCK]), 1);
    // An OID added from above 4 GiB goes first.
    let server_oid = BLOCK + 0x100;
    m.write_bytes_at(server_oid, &[SERVER.as_bytes(), &[0]].concat()).unwrap();
    assert_eq!(call(&ctx, &mut m, "CertAddEnhancedKeyUsageIdentifier", &[context, server_oid]), 1);
    // The property alone, read back into a block above 4 GiB.
    let out = BLOCK + 0x200;
    m.write_u32_at(SIZE, 0x100).unwrap();
    assert_eq!(call(&ctx, &mut m, "CertGetEnhancedKeyUsage", &[context, 4, out, SIZE]), 1);
    assert_eq!(usages(&mut m, out).1, [SERVER, CLIENT, EMAIL]);
    // And one removed by an OID above 4 GiB.
    assert_eq!(call(&ctx, &mut m, "CertRemoveEnhancedKeyUsageIdentifier", &[context, email]), 1);
    m.write_u32_at(SIZE, 0x100).unwrap();
    assert_eq!(call(&ctx, &mut m, "CertGetEnhancedKeyUsage", &[context, 4, out, SIZE]), 1);
    assert_eq!(usages(&mut m, out).1, [SERVER, CLIENT]);
    low_halves_untouched(&m);
}

#[test]
fn valid_usages_take_their_list_and_outs_above_4_gib() {
    let (ctx, mut m) = x64();
    let context = server(&ctx, &mut m);
    let (contexts, count_at, out) = (BLOCK + 0x80, BLOCK + 0x90, BLOCK + 0x100);
    m.write_u64_at(contexts, context).unwrap();
    m.write_u32_at(count_at, 0x5555).unwrap();
    // The size first, then the OIDs: one pointer and its text.
    assert_eq!(call(&ctx, &mut m, "CertGetValidUsages", &[1, contexts, count_at, 0, SIZE]), 1);
    assert_eq!(m.read_u32_at(count_at), Some(1));
    let size = m.read_u32_at(SIZE).unwrap();
    assert_eq!(size, 8 + SERVER.len() as u32 + 1);
    assert_eq!(call(&ctx, &mut m, "CertGetValidUsages", &[1, contexts, count_at, out, SIZE]), 1);
    let text = m.read_u64_at(out).unwrap();
    assert_eq!(text, out + 8);
    assert_eq!(crate::win32::read_cstr_at(&mut m, text), SERVER.as_bytes());
    low_halves_untouched(&m);
}
