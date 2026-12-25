//! The LSA calls of a 64-bit program whose object attributes, handle out,
//! SID, LSA_UNICODE_STRINGs (and their Buffers) and outs are above 4 GiB
//! (#2028): read and written whole, nothing written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::High;
use crate::win32::security::sid::Sid;
use crate::win32::security::token::Token;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let import = crate::win32::ImportName::ByName(name.into());
    let outcome = SystemCalls::call(ctx, m, "ADVAPI32.dll", &import, &Args::new(args.to_vec(), true), 0).unwrap_or_else(|| panic!("{name}"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn lsa_calls_take_their_structures_above_4_gib_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    // (An account of this test's own: the rights are kept in the registry.)
    let me = Sid::parse("S-1-5-21-7-8-9-2028").unwrap();
    ctx.shared.borrow_mut().token = Token::user("Alice", me.clone(), true, "C:\\Users\\Alice", true);
    let mut m = High::new();
    let (attributes, handle) = (HEAP, HEAP + 0x40);
    m.write_bytes_at(attributes, &[0; 48]).unwrap();
    m.write_u64_at(handle, 0xcdcd_cdcd).unwrap();
    // POLICY_CREATE_ACCOUNT | POLICY_LOOKUP_NAMES | POLICY_VIEW_LOCAL_INFORMATION.
    assert_eq!(call(&ctx, &mut m, "LsaOpenPolicy", &[0, attributes, 0x811, handle]), 0);
    let policy = m.read_u64_at(handle).unwrap();
    assert!(policy != 0 && policy != 0xcdcd_cdcd, "{policy:#x}");
    // The SID, an LSA_UNICODE_STRING and its text, all above 4 GiB.
    let (sid, strings, text) = (HEAP + 0x100, HEAP + 0x200, HEAP + 0x1_0000_0300);
    m.write_bytes_at(sid, &me.to_bytes()).unwrap();
    let right: Vec<u8> = "SeLockMemoryPrivilege".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(text, &right).unwrap();
    let length = right.len() as u16;
    m.write_bytes_at(strings, &[length.to_le_bytes(), (length + 2).to_le_bytes(), [0; 2], [0; 2]].concat()).unwrap();
    m.write_u64_at(strings + 8, text).unwrap();
    assert_eq!(call(&ctx, &mut m, "LsaAddAccountRights", &[policy, sid, strings, 1]), 0);
    // Enumerated into outs up there: the list and its count.
    let (list, count) = (HEAP + 0x400, HEAP + 0x410);
    assert_eq!(call(&ctx, &mut m, "LsaEnumerateAccountRights", &[policy, sid, list, count]), 0);
    let n = m.read_u32_at(count).unwrap();
    let block = m.read_u64_at(list).unwrap();
    let names: Vec<String> = (0..u64::from(n))
        .map(|i| {
            let at = block + i * 16;
            let length = u16::from_le_bytes(m.read_bytes_at(at, 2).unwrap().try_into().unwrap()) as usize;
            let buffer = m.read_u64_at(at + 8).unwrap();
            let units: Vec<u16> = m.read_bytes_at(buffer, length).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&units)
        })
        .collect();
    assert!(names.iter().any(|n| n == "SeLockMemoryPrivilege"), "{names:?}");
    // Taken away again, by the string up there.
    assert_eq!(call(&ctx, &mut m, "LsaRemoveAccountRights", &[policy, sid, 0, strings, 1]), 0);
    // LsaQueryInformationPolicy's buffer out up there
    // (PolicyAccountDomainInformation, 5).
    let info = HEAP + 0x500;
    assert_eq!(call(&ctx, &mut m, "LsaQueryInformationPolicy", &[policy, 5, info]), 0);
    assert_ne!(m.read_u64_at(info), Some(0));
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// LsaFreeMemory and NETAPI32's buffer calls given a pointer above 4 GiB
/// whose low half is one of OTW's blocks (Round 18 of #2028): none of
/// OTW's, so that block is not freed, sized or moved.
#[test]
fn a_buffer_above_4_gib_is_none_of_otws_blocks() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let netapi = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| {
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(ctx, m, "NETAPI32.dll", &import, &Args::new(args.to_vec(), true), 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    };
    let out = HEAP + 0x100;
    assert_eq!(netapi(&ctx, &mut m, "NetApiBufferAllocate", &[24, out]), 0);
    let block = m.read_u64_at(out).unwrap();
    assert!(block != 0 && block < 1 << 32);
    let alias = (1 << 32) | block;
    assert_eq!(netapi(&ctx, &mut m, "NetApiBufferFree", &[alias]), 0);
    assert_eq!(call(&ctx, &mut m, "LsaFreeMemory", &[alias]), 0);
    let size = HEAP + 0x200;
    assert_eq!(netapi(&ctx, &mut m, "NetApiBufferSize", &[alias, size]), 87, "no buffer of OTW's");
    m.write_u64_at(HEAP + 0x300, u64::MAX).unwrap();
    assert_eq!(netapi(&ctx, &mut m, "NetApiBufferReallocate", &[alias, 64, HEAP + 0x300]), 87);
    assert_eq!(m.read_u64_at(HEAP + 0x300), Some(u64::MAX), "no new buffer");
    assert_eq!(netapi(&ctx, &mut m, "NetApiBufferSize", &[block, size]), 0, "OTW's block is still there");
    assert_eq!(m.read_u32_at(size), Some(24));
    assert_eq!(netapi(&ctx, &mut m, "NetApiBufferFree", &[block]), 0);
    assert_eq!(netapi(&ctx, &mut m, "NetApiBufferSize", &[block, size]), 87, "freed");
}
