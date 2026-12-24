//! A 64-bit program's buffers and outs above 4 GiB with no low mirror
//! reach ADVAPI32's token and account functions whole (#1919): the 64-bit
//! MSYS2 runtime asks for its user's SID and name into its heap at
//! 0x8_0000_0000, whose low half is 0. What a call gives is at the whole
//! address (the SIDs' pointers too), and nothing is written at the low
//! halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemoryAt};

/// The MSYS2 runtime's heap: its low half is 0.
const HEAP: u64 = 0x8_0000_0000;

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn wide(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&unicode::read_wstr_at(m, at))
}

#[test]
fn the_token_user_its_sid_and_account_reach_buffers_above_4_gib() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let advapi = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, "ADVAPI32.dll", name, args);
    // OpenProcessToken(current process, TOKEN_QUERY, &token).
    assert_eq!(advapi(&mut m, "OpenProcessToken", &[u64::MAX, 8, HEAP + 0x100]), 1);
    let token = m.read_u64_at(HEAP + 0x100).unwrap();
    assert_ne!(token, 0);
    // GetTokenInformation(TokenUser) into a buffer above 4 GiB: the SID's
    // pointer points into that buffer, whole.
    assert_eq!(advapi(&mut m, "GetTokenInformation", &[token, 1, HEAP + 0x200, 256, HEAP + 0x108]), 1);
    let needed = m.read_u32_at(HEAP + 0x108).unwrap();
    let sid = m.read_u64_at(HEAP + 0x200).unwrap();
    assert_eq!(sid, HEAP + 0x210);
    let length = advapi(&mut m, "GetLengthSid", &[sid]);
    assert_eq!(u64::from(needed), 16 + length);
    // RtlLengthSid agrees.
    assert_eq!(call(&ctx, &mut m, "ntdll.dll", "RtlLengthSid", &[sid]), length);
    // LookupAccountSidW(system, sid, name, &chars, domain, &chars, &use).
    let _ = m.write_u32_at(HEAP + 0x110, 64);
    let _ = m.write_u32_at(HEAP + 0x114, 64);
    assert_eq!(advapi(&mut m, "LookupAccountSidW", &[0, sid, HEAP + 0x400, HEAP + 0x110, HEAP + 0x500, HEAP + 0x114, HEAP + 0x118]), 1);
    let account = wide(&mut m, HEAP + 0x400);
    assert!(!account.is_empty());
    assert_eq!(m.read_u32_at(HEAP + 0x110).unwrap() as usize, account.encode_utf16().count());
    assert_eq!(m.read_u32_at(HEAP + 0x118), Some(1), "SidTypeUser");
    // GetUserNameW(buffer, &chars): the same account.
    let _ = m.write_u32_at(HEAP + 0x11C, 64);
    assert_eq!(advapi(&mut m, "GetUserNameW", &[HEAP + 0x600, HEAP + 0x11C]), 1);
    assert_eq!(wide(&mut m, HEAP + 0x600), account);
    // CopySid into a buffer above 4 GiB, then RtlEqualSid.
    assert_eq!(advapi(&mut m, "CopySid", &[64, HEAP + 0x700, sid]), 1);
    assert_eq!(call(&ctx, &mut m, "ntdll.dll", "RtlEqualSid", &[sid, HEAP + 0x700]) & 0xFF, 1);
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
