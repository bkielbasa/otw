//! The Credential Manager's calls of a 64-bit program whose CREDENTIAL,
//! its strings, secret and attributes, the target names and the outs are
//! above 4 GiB (#2028): read and written at their whole addresses (the
//! block's and the list's pointers 8 bytes), W and A, and nothing written
//! in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::dpapi::tests::alice;
use super::Layout;
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::High;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const H: u64 = 0x8_0000_0000;
const CRED: u64 = H;
const ATTRS: u64 = H + 0x100;
const OUT: u64 = H + 0x200;
const COUNT: u64 = H + 0x210;
const TYPES: u64 = H + 0x300;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().token = alice();
    (ctx, High::new())
}

fn advapi(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = crate::win32::x64::call(ctx, m, "advapi32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, text: &str, wide: bool) -> u64 {
    let mut bytes: Vec<u8> = if wide { text.encode_utf16().flat_map(u16::to_le_bytes).collect() } else { text.as_bytes().to_vec() };
    bytes.extend(core::iter::repeat_n(0, if wide { 2 } else { 1 }));
    m.write_bytes_at(at, &bytes).unwrap();
    at
}

fn wide_text(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(m, at))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// A CREDENTIAL (generic) at CRED, every pointer in it above 4 GiB.
fn write_credential(m: &mut High, target: &str, user: &str, blob: &[u8], wide: bool) {
    let layout = Layout { wide: true };
    let (f, size) = layout.credential();
    let field = |i: usize| CRED + u64::from(f[i]);
    m.write_bytes_at(CRED, &vec![0; size as usize]).unwrap();
    m.write_u32_at(CRED + 4, 1).unwrap();
    let target = put(m, H + 0x1000, target, wide);
    m.write_u64_at(field(0), target).unwrap();
    let comment = put(m, H + 0x1100, "high comment", wide);
    m.write_u64_at(field(1), comment).unwrap();
    let user = put(m, H + 0x1200, user, wide);
    m.write_u64_at(field(9), user).unwrap();
    m.write_bytes_at(H + 0x1300, blob).unwrap();
    m.write_u32_at(field(3), blob.len() as u32).unwrap();
    m.write_u64_at(field(4), H + 0x1300).unwrap();
    m.write_u32_at(field(5), 2).unwrap();
    // One attribute: its keyword and value above too.
    let (af, _) = layout.attribute();
    m.write_u32_at(field(6), 1).unwrap();
    m.write_u64_at(field(7), ATTRS).unwrap();
    let keyword = put(m, H + 0x1400, "high:attr", wide);
    m.write_u64_at(ATTRS, keyword).unwrap();
    m.write_bytes_at(H + 0x1500, b"xyz").unwrap();
    m.write_u32_at(ATTRS + u64::from(af[1]), 3).unwrap();
    m.write_u64_at(ATTRS + u64::from(af[2]), H + 0x1500).unwrap();
}

#[test]
fn a_64_bit_programs_credentials_and_outs_above_4_gib_are_whole() {
    let _drive = TestDir::drive("credman-high");
    let (ctx, mut m) = x64();
    let layout = Layout { wide: true };
    let (f, _) = layout.credential();
    for (suffix, wide) in [("W", true), ("A", false)] {
        let call = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| advapi(ctx, m, &format!("{name}{suffix}"), args);
        let target = format!("high2028/{suffix}");
        write_credential(&mut m, &target, "highuser", b"secret", wide);
        assert_eq!(call(&ctx, &mut m, "CredWrite", &[CRED, 0]), 1, "{suffix}");
        // CredRead: the name above, the block's pointer written whole.
        let name = put(&mut m, H + 0x2000, &target, wide);
        m.write_u64_at(OUT, u64::MAX).unwrap();
        assert_eq!(call(&ctx, &mut m, "CredRead", &[name, 1, 0, OUT]), 1);
        let block = m.read_u64_at(OUT).unwrap();
        assert!(block != 0 && block < 1 << 32, "{block:#x}");
        // (Read back as W to compare.)
        let read = put(&mut m, H + 0x2100, &target, true);
        assert_eq!(advapi(&ctx, &mut m, "CredReadW", &[read, 1, 0, OUT]), 1);
        let block = m.read_u64_at(OUT).unwrap();
        let pointer = |m: &mut High, i: usize| m.read_u64_at(block + u64::from(f[i])).unwrap();
        let (user, secret) = (pointer(&mut m, 9), pointer(&mut m, 4));
        assert_eq!(wide_text(&mut m, user), "highuser");
        assert_eq!(m.read_bytes_at(secret, 6).unwrap(), b"secret".to_vec());
        let comment = pointer(&mut m, 1);
        assert_eq!(wide_text(&mut m, comment), "high comment");
        let attributes = pointer(&mut m, 7);
        let keyword = m.read_u64_at(attributes).unwrap();
        assert_eq!(wide_text(&mut m, keyword), "high:attr");
        // CredEnumerate: the filter above, the count and list whole.
        let filter = put(&mut m, H + 0x2200, &format!("high2028/{suffix}*"), wide);
        m.write_u32_at(COUNT, 0xEEEE).unwrap();
        m.write_u64_at(OUT + 8, u64::MAX).unwrap();
        assert_eq!(call(&ctx, &mut m, "CredEnumerate", &[filter, 0, COUNT, OUT + 8]), 1);
        assert_eq!(m.read_u32_at(COUNT), Some(1));
        let list = m.read_u64_at(OUT + 8).unwrap();
        assert!(list != 0 && list < 1 << 32, "{list:#x}");
        // CredDelete by the name above: then it is gone.
        assert_eq!(call(&ctx, &mut m, "CredDelete", &[name, 1, 0]), 1);
        assert_eq!(call(&ctx, &mut m, "CredRead", &[name, 1, 0, OUT]), 0);
    }
    // CredGetSessionTypes: the persists' array above 4 GiB.
    m.write_bytes_at(TYPES, &[0xEE; 32]).unwrap();
    assert_eq!(advapi(&ctx, &mut m, "CredGetSessionTypes", &[8, TYPES]), 1);
    let persists: Vec<u32> = (0..8).map(|i| m.read_u32_at(TYPES + 4 * i).unwrap()).collect();
    assert!(persists.iter().all(|&p| p <= 3), "{persists:?}");
    assert_eq!(advapi(&ctx, &mut m, "CredGetSessionTypes", &[8, 0]), 0, "NULL is NULL; a low half of 0 is not");
    low_half_untouched(&m);
}

/// CredFree of a pointer above 4 GiB whose low half is one of OTW's blocks
/// (Round 19 of #2028): none of OTW's buffers, so that block stays; the
/// block itself is freed.
#[test]
fn cred_free_above_4_gib_frees_none_of_otws_blocks() {
    let (ctx, mut m) = x64();
    let block = ctx.shared.borrow().heap.alloc(64).unwrap();
    advapi(&ctx, &mut m, "CredFree", &[(1 << 32) | u64::from(block)]);
    assert!(ctx.shared.borrow().heap.size_of(block).is_some(), "OTW's block is still there");
    advapi(&ctx, &mut m, "CredFree", &[u64::from(block)]);
    assert!(ctx.shared.borrow().heap.size_of(block).is_none(), "freed");
    low_half_untouched(&m);
}
