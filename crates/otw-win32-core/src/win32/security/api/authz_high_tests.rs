//! AUTHZ's calls of a 64-bit program whose outs, SIDs, request, reply and
//! descriptor are above 4 GiB with no low mirror (the 64-bit MSYS2
//! runtime's heap at 0x8_0000_0000, #2210): each is read and written at
//! its whole address, nothing at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};
use super::super::{sid::Sid, token::Token};

const HEAP: u64 = 0x8_0000_0000;

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "AUTHZ.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

/// A self-relative descriptor: owner `owner`, a DACL allowing `mask` to
/// Everyone.
fn descriptor(owner: &Sid, mask: u32) -> Vec<u8> {
    let everyone = Sid::parse("S-1-1-0").unwrap().to_bytes();
    let owner = owner.to_bytes();
    let ace_size = 8 + everyone.len();
    let acl_size = 8 + ace_size;
    let mut sd = vec![1, 0];
    // SE_SELF_RELATIVE | SE_DACL_PRESENT.
    sd.extend_from_slice(&0x8004u16.to_le_bytes());
    sd.extend_from_slice(&20u32.to_le_bytes());
    sd.extend_from_slice(&0u32.to_le_bytes());
    sd.extend_from_slice(&0u32.to_le_bytes());
    sd.extend_from_slice(&(20 + owner.len() as u32).to_le_bytes());
    sd.extend_from_slice(&owner);
    sd.extend_from_slice(&[2, 0]);
    sd.extend_from_slice(&(acl_size as u16).to_le_bytes());
    sd.extend_from_slice(&1u16.to_le_bytes());
    sd.extend_from_slice(&[0, 0]);
    sd.extend_from_slice(&[0, 0]);
    sd.extend_from_slice(&(ace_size as u16).to_le_bytes());
    sd.extend_from_slice(&mask.to_le_bytes());
    sd.extend_from_slice(&everyone);
    sd
}

#[test]
fn a_64_bit_programs_authz_calls_above_4_gib_reach_their_whole_addresses() {
    let ctx = ApiContext::default();
    let user = Sid::parse("S-1-5-21-7-8-9-1000").unwrap();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.pid = crate::win32::tid::next_id();
        shared.token = Token::user("Alice", user.clone(), false, "C:\\Users\\Alice", false);
    }
    let mut m = High::new();
    // AuthzInitializeResourceManager(NO_AUDIT, ..., &manager).
    assert_eq!(call(&ctx, &mut m, "AuthzInitializeResourceManager", &[1, 0, 0, 0, 0, HEAP]), 1);
    let rm = m.read_u64_at(HEAP).unwrap();
    assert_ne!(rm, 0);
    // A context from the user's SID above 4 GiB, its handle written there:
    // (flags, SID, manager, &expiration, LUID, groups argument, &context).
    let _ = m.write_bytes_at(HEAP + 0x100, &user.to_bytes());
    assert_eq!(call(&ctx, &mut m, "AuthzInitializeContextFromSid", &[0, HEAP + 0x100, rm, 0, 0, 0, HEAP + 0x10]), 1);
    let context = m.read_u64_at(HEAP + 0x10).unwrap();
    assert_ne!(context, 0);
    // And one from the process's token (its pseudo-handle -4).
    assert_eq!(call(&ctx, &mut m, "AuthzInitializeContextFromToken", &[0, u64::MAX - 3, rm, 0, 0, 0, HEAP + 0x18]), 1);
    let from_token = m.read_u64_at(HEAP + 0x18).unwrap();
    assert_ne!(from_token, 0);
    // The descriptor, the request and the reply, its pointers to the
    // granted rights and the error, all above 4 GiB.
    let _ = m.write_bytes_at(HEAP + 0x200, &descriptor(&user, 0x0012_0089));
    let _ = m.write_u32_at(HEAP + 0x300, 0x0200_0000);
    let _ = m.write_u32_at(HEAP + 0x400, 1);
    let _ = m.write_u64_at(HEAP + 0x408, HEAP + 0x500);
    let _ = m.write_u64_at(HEAP + 0x418, HEAP + 0x508);
    for handle in [context, from_token] {
        let _ = m.write_u32_at(HEAP + 0x500, 0xDEAD_BEEF);
        let _ = m.write_u32_at(HEAP + 0x508, 0xDEAD_BEEF);
        assert_eq!(call(&ctx, &mut m, "AuthzAccessCheck", &[0, handle, HEAP + 0x300, 0, HEAP + 0x200, 0, 0, HEAP + 0x400, 0]), 1);
        // Everyone's read and the owner's READ_CONTROL | WRITE_DAC.
        assert_eq!(m.read_u32_at(HEAP + 0x500), Some(0x0016_0089));
        assert_eq!(m.read_u32_at(HEAP + 0x508), Some(0));
    }
    // Nothing landed at the low halves.
    assert!(m.low.read_bytes(0, 0x600).unwrap().iter().all(|&b| b == 0));
    assert_eq!(call(&ctx, &mut m, "AuthzFreeContext", &[context]), 1);
    assert_eq!(call(&ctx, &mut m, "AuthzFreeContext", &[from_token]), 1);
    assert_eq!(call(&ctx, &mut m, "AuthzFreeResourceManager", &[rm]), 1);
}
