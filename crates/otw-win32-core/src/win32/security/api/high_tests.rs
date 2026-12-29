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
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};
use super::super::{descriptor, sid::{self, Sid}};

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

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide_at(m, at, &units, true);
    at
}

fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// An absolute 64-bit SECURITY_DESCRIPTOR at `at` (SE_DACL_PRESENT, no
/// owner, group or SACL) whose DACL is at `dacl`: its pointers are
/// addresses, which a cut call would read at their low halves.
fn absolute_descriptor(m: &mut High, at: u64, dacl: u64) {
    // (Revision, Sbz1, Control, 4 bytes of padding, then the owner,
    // group, SACL and DACL pointers.)
    let mut bytes = vec![1, 0, 0x04, 0x00];
    bytes.extend_from_slice(&[0; 28]);
    bytes.extend_from_slice(&dacl.to_le_bytes());
    let _ = m.write_bytes_at(at, &bytes);
}

/// The SIDs, the ACLs and the trustees (#2028): every in and out above
/// 4 GiB is used whole. BuildExplicitAccessWithName puts a 64-bit
/// EXPLICIT_ACCESS's TRUSTEE at 16 (after three DWORDs, aligned), where
/// SetEntriesInAcl reads it; it was put at 12.
#[test]
fn sids_acls_and_trustees_above_4_gib_are_used_whole() {
    use super::super::acl;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let advapi = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, "ADVAPI32.dll", name, args);
    // AllocateAndInitializeSid(&SECURITY_NT_AUTHORITY, 2, 32, 544, 0 x6, &sid).
    let _ = m.write_bytes_at(HEAP, &[0, 0, 0, 0, 0, 5]);
    assert_eq!(advapi(&mut m, "AllocateAndInitializeSid", &[HEAP, 2, 32, 544, 0, 0, 0, 0, 0, 0, HEAP + 0x10]), 1);
    let admins = m.read_u64_at(HEAP + 0x10).unwrap();
    assert_ne!(admins, 0);
    // CreateWellKnownSid(WinBuiltinAdministratorsSid, NULL, sid, &size).
    let _ = m.write_u32_at(HEAP + 0x18, 68);
    assert_eq!(advapi(&mut m, "CreateWellKnownSid", &[26, 0, HEAP + 0x40, HEAP + 0x18]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x18), Some(16));
    assert_eq!(advapi(&mut m, "EqualSid", &[admins, HEAP + 0x40]), 1);
    assert_eq!(advapi(&mut m, "IsWellKnownSid", &[HEAP + 0x40, 26]), 1);
    // GetSidSubAuthority with an index that is no index (VS Code's, #2307)
    // is the arithmetic's answer, not the end of OTW.
    assert_eq!(advapi(&mut m, "GetSidSubAuthority", &[0x1000, 0xFFFF_FFFF]) as u32, 0x1004);
    assert_eq!(advapi(&mut m, "GetSidSubAuthority", &[0x1000, 1]) as u32, 0x100C);
    // CreateProcessAsUserW with no token is CreateProcessW (conpty.dll
    // starts its console host so; Windows: `condrv2307.c`), here of
    // nothing, which is not the token's fault; a handle that is no token
    // is.
    assert_eq!(advapi(&mut m, "CreateProcessAsUserW", &[0; 11]), 0);
    assert_ne!(ctx.shared.borrow().last_error, 6);
    assert_eq!(advapi(&mut m, "CreateProcessAsUserW", &[0x1234, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 6);
    // ConvertSidToStringSidW(sid, &text), ConvertStringSidToSidW(text, &sid).
    assert_eq!(advapi(&mut m, "ConvertSidToStringSidW", &[HEAP + 0x40, HEAP + 0x20]), 1);
    let text = m.read_u64_at(HEAP + 0x20).unwrap();
    assert_eq!(wide(&mut m, text), "S-1-5-32-544");
    let users = put(&mut m, HEAP + 0x100, "S-1-5-32-545");
    assert_eq!(advapi(&mut m, "ConvertStringSidToSidW", &[users, HEAP + 0x28]), 1);
    let users = m.read_u64_at(HEAP + 0x28).unwrap();
    assert_eq!(advapi(&mut m, "IsWellKnownSid", &[users, 27]), 1);
    // SDDL's two letters name a SID here too; two that name none are
    // ERROR_INVALID_SID (`sddl1913-windows.txt`; Chromium's "WD", #2801).
    let everyone = put(&mut m, HEAP + 0x100, "WD");
    assert_eq!(advapi(&mut m, "ConvertStringSidToSidW", &[everyone, HEAP + 0x28]), 1);
    let everyone = m.read_u64_at(HEAP + 0x28).unwrap();
    assert_eq!(advapi(&mut m, "IsWellKnownSid", &[everyone, 1]), 1);
    let none = put(&mut m, HEAP + 0x100, "QQ");
    assert_eq!(advapi(&mut m, "ConvertStringSidToSidW", &[none, HEAP + 0x28]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 1337);
    // CheckTokenMembership(NULL, sid, &is member): written whole.
    let _ = m.write_u32_at(HEAP + 0x30, 7);
    assert_eq!(advapi(&mut m, "CheckTokenMembership", &[0, HEAP + 0x40, HEAP + 0x30]), 1);
    assert!(m.read_u32_at(HEAP + 0x30).unwrap() <= 1);
    // An ACL above 4 GiB: InitializeAcl, AddAce, GetAclInformation,
    // GetAce, IsValidAcl, DeleteAce.
    let list = HEAP + 0x200;
    assert_eq!(advapi(&mut m, "InitializeAcl", &[list, 64, 2]), 1);
    let one = acl::build(&[acl::Ace::new(0, 0, 0x1000_0000, Sid::parse(sid::EVERYONE).unwrap())]);
    let _ = m.write_bytes_at(HEAP + 0x300, &one[8..]);
    assert_eq!(advapi(&mut m, "AddAce", &[list, 2, u64::from(u32::MAX), HEAP + 0x300, (one.len() - 8) as u64]), 1);
    assert_eq!(advapi(&mut m, "GetAclInformation", &[list, HEAP + 0x340, 12, 2]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x340), Some(1), "one ACE");
    assert_eq!(advapi(&mut m, "GetAce", &[list, 0, HEAP + 0x348]), 1);
    assert_eq!(m.read_u64_at(HEAP + 0x348), Some(list + 8), "the ACE's whole address");
    assert_eq!(advapi(&mut m, "IsValidAcl", &[list]), 1);
    assert_eq!(advapi(&mut m, "DeleteAce", &[list, 0]), 1);
    assert_eq!(advapi(&mut m, "GetAclInformation", &[list, HEAP + 0x340, 12, 2]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x340), Some(0), "none left");
    // MapGenericMask(&GENERIC_READ, &mapping).
    let _ = m.write_u32_at(HEAP + 0x350, 0x8000_0000);
    for (i, word) in [1u32, 2, 4, 8].into_iter().enumerate() {
        let _ = m.write_u32_at(HEAP + 0x360 + 4 * i as u64, word);
    }
    advapi(&mut m, "MapGenericMask", &[HEAP + 0x350, HEAP + 0x360]);
    assert_eq!(m.read_u32_at(HEAP + 0x350), Some(1));
    // BuildTrusteeWithSidW(&trustee, sid): the SID's whole address at 24.
    advapi(&mut m, "BuildTrusteeWithSidW", &[HEAP + 0x400, HEAP + 0x40]);
    assert_eq!(m.read_u64_at(HEAP + 0x400 + 24), Some(HEAP + 0x40));
    // BuildExplicitAccessWithNameW(&entry, name, GENERIC_ALL,
    // GRANT_ACCESS, no inheritance): its TRUSTEE at 16, the name at 40.
    let me = put(&mut m, HEAP + 0x600, "CURRENT_USER");
    advapi(&mut m, "BuildExplicitAccessWithNameW", &[HEAP + 0x500, me, 0x1000_0000, 1, 0]);
    assert_eq!(m.read_u32_at(HEAP + 0x500 + 16 + 12), Some(1), "TRUSTEE_IS_NAME");
    assert_eq!(m.read_u64_at(HEAP + 0x500 + 40), Some(me));
    // SetEntriesInAclW(1, entries, no old ACL, &new): the user's ACE.
    assert_eq!(advapi(&mut m, "SetEntriesInAclW", &[1, HEAP + 0x500, 0, HEAP + 0x38]), 0);
    let made = m.read_u64_at(HEAP + 0x38).unwrap();
    let entries = acl::parse(&super::acl_bytes(&mut m, made)).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].sid.as_ref(), Some(&ctx.shared.borrow().token.user.sid));
    nothing_low(&m);
}

/// The descriptors, private objects and tokens (#2028): a descriptor
/// above 4 GiB and its DACL above 4 GiB (SetKernelObjectSecurity's and
/// SetNamedSecurityInfo's), AccessCheck's ins and outs, the private
/// objects' descriptors and mappings, restricted, duplicated and
/// AppContainer tokens, capability SIDs and profile folders.
#[test]
fn descriptors_private_objects_and_tokens_above_4_gib_are_used_whole() {
    use super::super::acl;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let advapi = |m: &mut High, name: &str, args: &[u64]| call(&ctx, m, "ADVAPI32.dll", name, args);
    let dacl = acl::build(&[acl::Ace::new(0, 0, 0x1000_0000, Sid::parse(sid::EVERYONE).unwrap())]);
    let _ = m.write_bytes_at(HEAP + 0x2000, &dacl);
    let descriptor = HEAP + 0x1000;
    absolute_descriptor(&mut m, descriptor, HEAP + 0x2000);
    // Its parts, its length, its text.
    assert_eq!(advapi(&mut m, "GetSecurityDescriptorDacl", &[descriptor, HEAP + 0x60, HEAP + 0x68, HEAP + 0x70]), 1);
    assert_eq!((m.read_u32_at(HEAP + 0x60), m.read_u64_at(HEAP + 0x68)), (Some(1), Some(HEAP + 0x2000)));
    let _ = m.write_u64_at(HEAP + 0x78, 7);
    assert_eq!(advapi(&mut m, "GetSecurityDescriptorOwner", &[descriptor, HEAP + 0x78, HEAP + 0x80]), 1);
    assert_eq!(m.read_u64_at(HEAP + 0x78), Some(0), "no owner");
    // (An absolute header's five pointers of 8 bytes, #2544.)
    assert_eq!(advapi(&mut m, "GetSecurityDescriptorLength", &[descriptor]) as usize, 40 + dacl.len());
    assert_eq!(advapi(&mut m, "ConvertSecurityDescriptorToStringSecurityDescriptorW", &[descriptor, 1, 4, HEAP + 0x50, HEAP + 0x58]), 1);
    let text = m.read_u64_at(HEAP + 0x50).unwrap();
    assert_eq!(wide(&mut m, text), "D:(A;;GA;;;WD)");
    // SetKernelObjectSecurity(event, DACL_SECURITY_INFORMATION, the
    // descriptor): its DACL read at its whole address and kept.
    let name = put(&mut m, HEAP + 0x100, "Otw2028HighSecurity");
    let event = call(&ctx, &mut m, "KERNEL32.dll", "CreateEventW", &[0, 1, 0, name]);
    assert_ne!(event, 0);
    let _ = m.write_bytes_at(HEAP + 0x2000, &acl::build(&[acl::Ace::new(0, 0, 0x1000_0000, Sid::parse(sid::USERS).unwrap())]));
    assert_eq!(advapi(&mut m, "SetKernelObjectSecurity", &[event, 4, descriptor]), 1);
    let shown = |m: &mut High| {
        // GetSecurityInfo(event, SE_KERNEL_OBJECT, DACL, .., &descriptor).
        assert_eq!(advapi(m, "GetSecurityInfo", &[event, 6, 4, 0, 0, 0, 0, HEAP + 0x90]), 0);
        let given = m.read_u64_at(HEAP + 0x90).unwrap();
        assert_eq!(advapi(m, "ConvertSecurityDescriptorToStringSecurityDescriptorW", &[given, 1, 4, HEAP + 0x50, 0]), 1);
        let text = m.read_u64_at(HEAP + 0x50).unwrap();
        wide(m, text)
    };
    assert!(shown(&mut m).contains("(A;;GA;;;BU)"), "{}", shown(&mut m));
    // SetNamedSecurityInfoW(name, SE_KERNEL_OBJECT, DACL, .., DACL, ..).
    let _ = m.write_bytes_at(HEAP + 0x2000, &dacl);
    assert_eq!(advapi(&mut m, "SetNamedSecurityInfoW", &[name, 6, 4, 0, 0, HEAP + 0x2000, 0]), 0);
    assert!(shown(&mut m).contains("(A;;GA;;;WD)"), "{}", shown(&mut m));
    // OpenProcessToken, DuplicateToken(Ex), AccessCheck(descriptor,
    // token, 1, &mapping, &privileges, &its length, &granted, &status).
    assert_eq!(advapi(&mut m, "OpenProcessToken", &[u64::MAX, 0xA, HEAP + 0x98]), 1);
    let process = m.read_u64_at(HEAP + 0x98).unwrap();
    assert_eq!(advapi(&mut m, "DuplicateToken", &[process, 2, HEAP + 0xA0]), 1);
    let token = m.read_u64_at(HEAP + 0xA0).unwrap();
    assert_eq!(advapi(&mut m, "DuplicateTokenEx", &[process, 0xF01FF, 0, 2, 1, HEAP + 0xA8]), 1);
    assert_ne!(m.read_u64_at(HEAP + 0xA8), Some(0));
    for (i, word) in [1u32, 2, 4, 0x1F_01FF].into_iter().enumerate() {
        let _ = m.write_u32_at(HEAP + 0xB0 + 4 * i as u64, word);
    }
    let _ = m.write_u32_at(HEAP + 0xC0, 20);
    // (AccessCheck wants a descriptor with an owner and a group, #2335:
    // above 4 GiB too, for this call.)
    let everyone = Sid::parse(sid::EVERYONE).unwrap().to_bytes();
    let _ = m.write_bytes_at(HEAP + 0x4000, &everyone);
    for part in [8, 16] {
        let _ = m.write_u64_at(descriptor + part, HEAP + 0x4000);
    }
    assert_eq!(advapi(&mut m, "AccessCheck", &[descriptor, token, 1, HEAP + 0xB0, HEAP + 0xD0, HEAP + 0xC0, HEAP + 0xC4, HEAP + 0xC8]), 1);
    assert_eq!((m.read_u32_at(HEAP + 0xC4), m.read_u32_at(HEAP + 0xC8)), (Some(1), Some(1)), "granted");
    for part in [8, 16] {
        let _ = m.write_u64_at(descriptor + part, 0);
    }
    // CreatePrivateObjectSecurity(NULL, creator, &new, FALSE, NULL,
    // &mapping), GetPrivateObjectSecurity, DestroyPrivateObjectSecurity.
    assert_eq!(advapi(&mut m, "CreatePrivateObjectSecurity", &[0, descriptor, HEAP + 0xE0, 0, 0, HEAP + 0xB0]), 1);
    let made = m.read_u64_at(HEAP + 0xE0).unwrap();
    assert_ne!(made, 0);
    assert_eq!(advapi(&mut m, "GetPrivateObjectSecurity", &[made, 4, HEAP + 0x3000, 256, HEAP + 0xE8]), 1);
    let needed = m.read_u32_at(HEAP + 0xE8).unwrap() as usize;
    let bytes = m.read_bytes_at(HEAP + 0x3000, needed).unwrap();
    assert!(descriptor::to_sddl(&bytes, 4).unwrap().contains(";;;WD)"), "{:?}", descriptor::to_sddl(&bytes, 4));
    assert_eq!(advapi(&mut m, "DestroyPrivateObjectSecurity", &[HEAP + 0xE0]), 1);
    // CreateRestrictedToken(token, 0, 1 SID to deny, its
    // SID_AND_ATTRIBUTES, .., &new).
    let _ = m.write_u32_at(HEAP + 0x18, 68);
    assert_eq!(advapi(&mut m, "CreateWellKnownSid", &[27, 0, HEAP + 0x700, HEAP + 0x18]), 1);
    let _ = m.write_u64_at(HEAP + 0x780, HEAP + 0x700);
    assert_eq!(advapi(&mut m, "CreateRestrictedToken", &[process, 0, 1, HEAP + 0x780, 0, 0, 0, 0, HEAP + 0xF0]), 1);
    assert_ne!(m.read_u64_at(HEAP + 0xF0), Some(0));
    // SetThreadToken(&GetCurrentThread(), impersonation token).
    let _ = m.write_u64_at(HEAP + 0xF8, u64::MAX - 1);
    assert_eq!(advapi(&mut m, "SetThreadToken", &[HEAP + 0xF8, token]), 1);
    assert_eq!(advapi(&mut m, "RevertToSelf", &[]), 1);
    // GetUserProfileDirectoryW(token, buffer, &characters).
    let _ = m.write_u32_at(HEAP + 0x108, 260);
    assert_eq!(call(&ctx, &mut m, "USERENV.dll", "GetUserProfileDirectoryW", &[process, HEAP + 0x800, HEAP + 0x108]), 1);
    let profile = wide(&mut m, HEAP + 0x800);
    assert!(profile.starts_with("C:\\"), "{profile}");
    assert_eq!(m.read_u32_at(HEAP + 0x108), Some(profile.encode_utf16().count() as u32 + 1));
    // DeriveCapabilitySidsFromName(name, &groups, &count, &SIDs, &count).
    let capability = put(&mut m, HEAP + 0x900, "internetClient");
    assert_eq!(call(&ctx, &mut m, "KERNELBASE.dll", "DeriveCapabilitySidsFromName", &[capability, HEAP + 0x980, HEAP + 0x988, HEAP + 0x990, HEAP + 0x998]), 1);
    assert_eq!((m.read_u32_at(HEAP + 0x988), m.read_u32_at(HEAP + 0x998)), (Some(1), Some(1)));
    // RtlDeriveCapabilitySidsFromName(&UNICODE_STRING, group, capability).
    let _ = m.write_bytes_at(HEAP + 0xA00, &[28, 0, 30, 0, 0, 0, 0, 0]);
    let _ = m.write_u64_at(HEAP + 0xA08, capability);
    assert_eq!(call(&ctx, &mut m, "ntdll.dll", "RtlDeriveCapabilitySidsFromName", &[HEAP + 0xA00, HEAP + 0xA40, HEAP + 0xA80]), 0);
    let derived = super::read_sid(&mut m, HEAP + 0xA80).expect("a capability SID");
    assert_eq!(derived.authority, 15);
    // DeriveAppContainerSidFromAppContainerName(name, &sid), then
    // GetAppContainerNamedObjectPath(NULL, sid, length, buffer, &length).
    let package = put(&mut m, HEAP + 0xB00, "otw.high2028");
    assert_eq!(call(&ctx, &mut m, "USERENV.dll", "DeriveAppContainerSidFromAppContainerName", &[package, HEAP + 0xB80]), 0);
    let package = m.read_u64_at(HEAP + 0xB80).unwrap();
    assert_eq!(call(&ctx, &mut m, "KERNELBASE.dll", "GetAppContainerNamedObjectPath", &[0, package, 128, HEAP + 0xC00, HEAP + 0xB88]), 1);
    assert!(wide(&mut m, HEAP + 0xC00).contains("AppContainerNamedObjects"));
    // CreateAppContainerToken(NULL, &SECURITY_CAPABILITIES, &token).
    let _ = m.write_u64_at(HEAP + 0xD00, package);
    assert_eq!(call(&ctx, &mut m, "KERNELBASE.dll", "CreateAppContainerToken", &[0, HEAP + 0xD00, HEAP + 0xD40]), 1);
    assert_ne!(m.read_u64_at(HEAP + 0xD40), Some(0));
    nothing_low(&m);
}
