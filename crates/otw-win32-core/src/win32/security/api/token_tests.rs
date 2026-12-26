//! Tests of tokens: their information, duplicates, linked and restricted tokens, impersonation, names and SIDs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::*;

/// WELL_KNOWN_SID_TYPE numbers as winnt.h has them (Mozilla's
/// maintenance service asks for WinInteractiveSid, 11, and Firefox for
/// WinMediumLabelSid, 67).
#[test]
fn well_known_sid_types_follow_winnt_h() {
    use super::{sid, well_known_sid};
    assert_eq!(well_known_sid(11), Some(sid::INTERACTIVE));
    assert_eq!(well_known_sid(13), Some("S-1-5-7"));
    assert_eq!(well_known_sid(27), Some(sid::USERS));
    assert_eq!(well_known_sid(66), Some(sid::LOW_INTEGRITY));
    assert_eq!(well_known_sid(67), Some(sid::MEDIUM_INTEGRITY));
    assert_eq!(well_known_sid(68), Some(sid::HIGH_INTEGRITY));
    assert_eq!(well_known_sid(84), Some("S-1-15-2-1"));
    assert_eq!(well_known_sid(1000), None);
    assert!((0..100).filter_map(well_known_sid).all(|text| super::Sid::parse(text).is_some()));
}

/// IsWellKnownSid, as Git's safe.directory check asks it of a folder's
/// owner (WinBuiltinAdministratorsSid, 26) before CheckTokenMembership
/// (#1926): TRUE only for that type's SID.
#[test]
fn is_well_known_sid_names_the_types_sid_only() {
    let ctx = ApiContext::default();
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, args: &[u32]| dispatch(&ctx, m, "IsWellKnownSid", args).unwrap().value;
    m.write_bytes(0x1000, &Sid::parse("S-1-5-32-544").unwrap().to_bytes()).unwrap();
    m.write_bytes(0x1100, &Sid::parse("S-1-5-21-7-8-9-1000").unwrap().to_bytes()).unwrap();
    assert_eq!(call(&mut m, &[0x1000, 26]), 1);
    assert_eq!(call(&mut m, &[0x1000, 27]), 0);
    assert_eq!(call(&mut m, &[0x1100, 26]), 0);
    assert_eq!(call(&mut m, &[0x1000, 1000]), 0);
}

#[test]
fn token_user_points_at_its_sid() {
    let token = alice(false);
    for ptr in [4u32, 8] {
        let bytes = token_information(&token, 1, 0x1000, ptr).unwrap();
        let entry = 2 * ptr as usize;
        assert_eq!(bytes.len(), entry + Sid::length(5));
        let mut address = [0u8; 8];
        address[..ptr as usize].copy_from_slice(&bytes[..ptr as usize]);
        assert_eq!(u64::from_le_bytes(address), 0x1000 + entry as u64);
        assert_eq!(Sid::from_bytes(&bytes[entry..]).unwrap(), token.user.sid);
    }
}

#[test]
fn token_logon_sid_is_the_sessions_logon_sid_and_one_of_its_groups() {
    // #441: Chromium's sandbox adds what TokenLogonSid gives to its
    // restricting SIDs (USER_LIMITED and the like); the session's
    // named objects grant it. A TOKEN_GROUPS of one, SE_GROUP_LOGON_ID.
    for elevated in [false, true] {
        let token = alice(elevated);
        for ptr in [4u32, 8] {
            let bytes = token_information(&token, 28, 0x3000, ptr).unwrap();
            assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()), 1);
            let entry = &bytes[ptr as usize..];
            let mut address = [0u8; 8];
            address[..ptr as usize].copy_from_slice(&entry[..ptr as usize]);
            let sid_at = (u64::from_le_bytes(address) - 0x3000) as usize;
            assert_eq!(u32::from_le_bytes(entry[ptr as usize..ptr as usize + 4].try_into().unwrap()), 0xC000_0007);
            assert_eq!(Sid::from_bytes(&bytes[sid_at..]).unwrap(), super::super::object_acl::logon_sid());
        }
        assert!(token.groups().contains(&(super::super::object_acl::logon_sid(), 0xC000_0007)));
    }
    // A logon of its own (an administrator elevated over the shoulder):
    // another logon SID.
    let mut other = alice(true);
    other.separate_logon = true;
    assert_ne!(other.logon_sid(), super::super::object_acl::logon_sid());
}

#[test]
fn token_groups_list_administrators_deny_only_when_not_elevated() {
    for (elevated, attributes) in [(false, super::super::token::GROUP_USE_FOR_DENY_ONLY), (true, 0xF)] {
        let token = alice(elevated);
        let bytes = token_information(&token, 2, 0x2000, 4).unwrap();
        let count = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        assert_eq!(count, token.groups().len());
        // The second entry is Administrators.
        let entry = &bytes[4 + 8..4 + 16];
        let sid_at = u32::from_le_bytes(entry[..4].try_into().unwrap()) - 0x2000;
        assert_eq!(u32::from_le_bytes(entry[4..8].try_into().unwrap()), attributes);
        assert_eq!(Sid::from_bytes(&bytes[sid_at as usize..]).unwrap().to_string(), sid::ADMINISTRATORS);
    }
}

#[test]
fn elevation_is_reported() {
    let dword = |token: &Token, class| u32::from_le_bytes(token_information(token, class, 0, 4).unwrap()[..4].try_into().unwrap());
    assert_eq!(dword(&alice(false), 20), 0);
    assert_eq!(dword(&alice(true), 20), 1);
    assert_eq!(dword(&alice(false), 18), 3);
    assert_eq!(dword(&alice(true), 18), 2);
    let mut virtualized = alice(false);
    virtualized.virtualized = true;
    assert_eq!(dword(&virtualized, 24), 1);
    assert_eq!(dword(&alice(false), 24), 0);
    assert!(token_information(&alice(false), 99, 0, 4).is_none());
    let label = token_information(&alice(true), 25, 0, 8).unwrap();
    assert_eq!(Sid::from_bytes(&label[16..]).unwrap().to_string(), sid::HIGH_INTEGRITY);
}

#[test]
fn access_check_as_libreoffice_makes_it() {
    // #482: LibreOffice duplicates its process token and asks
    // AccessCheck, with the file mapping, whether it may write.
    use crate::win32::nt6::testing::Sparse;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().token = alice(false);
    let mut memory = Sparse::new(8);
    let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
    assert_eq!(call(&ctx, &mut memory, "OpenProcessToken", &[0xFFFF_FFFF, 0xA, 0x100]), 1);
    let process = memory.read_u32(0x100).unwrap();
    assert_eq!(call(&ctx, &mut memory, "DuplicateToken", &[process, 2, 0x108]), 1);
    let token = memory.read_u32(0x108).unwrap();
    // GENERIC_MAPPING for files; a privilege set of 20 bytes.
    for (i, word) in [0x0012_0089u32, 0x0012_0116, 0x0012_00A0, 0x001F_01FF].into_iter().enumerate() {
        memory.write_u32(0x200 + 4 * i as u32, word).unwrap();
    }
    memory.write_u32(0x220, 20).unwrap();
    let check = |memory: &mut Sparse, descriptor: &[u8], desired: u32| {
        memory.write_bytes(0x400, descriptor).unwrap();
        let result = call(&ctx, memory, "AccessCheck", &[0x400, token, desired, 0x200, 0x240, 0x220, 0x230, 0x234]);
        (result, memory.read_u32(0x230).unwrap(), memory.read_u32(0x234).unwrap())
    };
    // A NULL DACL, as OTW gives a file's: FILE_GENERIC_WRITE granted
    // (asked as its rights: a generic one is ERROR_GENERIC_NOT_MAPPED,
    // and a descriptor has an owner and a group, #2335).
    let system = Sid::parse(sid::LOCAL_SYSTEM).unwrap();
    let open = descriptor::self_relative(Some(&system), Some(&system), Some(&[]));
    assert_eq!(check(&mut memory, &open, 0x0012_0116), (1, 0x0012_0116, 1));
    assert_eq!(check(&mut memory, &open, 0x4000_0000).0, 0);
    assert_eq!(ctx.shared.borrow().last_error, 1360);
    assert_eq!(check(&mut memory, &descriptor::self_relative(None, None, Some(&[])), 0x0012_0116).0, 0);
    assert_eq!(ctx.shared.borrow().last_error, 1338);
    // A DACL that grants someone else only: denied, and said so.
    let other = super::super::acl::build(&[super::super::acl::Ace::new(0, 0, 0x1000_0000, Sid::parse("S-1-5-21-1-1-1-500").unwrap())]);
    let closed = descriptor::self_relative(Some(&system), Some(&system), Some(&other));
    assert_eq!(check(&mut memory, &closed, 0x0012_0116), (1, 0, 0));
    assert_eq!(ctx.shared.borrow().last_error, 5);
    // Too small a privilege set: how big it must be.
    memory.write_u32(0x220, 4).unwrap();
    assert_eq!(check(&mut memory, &open, 0x0012_0116).0, 0);
    assert_eq!(memory.read_u32(0x220), Some(20));
    assert_eq!(call(&ctx, &mut memory, "AccessCheck", &[0x400, 0x1234, 1, 0x200, 0x240, 0x220, 0x230, 0x234]), 0, "not a token");
}

#[test]
fn a_duplicated_token_names_the_same_user_and_profile() {
    use crate::win32::nt6::testing::Sparse;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().token = alice(false);
    let mut memory = Sparse::new(8);
    let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
    // (TOKEN_QUERY | TOKEN_DUPLICATE: a duplicate needs the second.)
    assert_eq!(call(&ctx, &mut memory, "OpenProcessToken", &[0xFFFF_FFFF, 0xA, 0x100]), 1);
    let process = memory.read_u32(0x100).unwrap();
    // Qt duplicates its token for access checks (SecurityImpersonation).
    assert_eq!(call(&ctx, &mut memory, "DuplicateToken", &[process, 2, 0x108]), 1);
    let copy = memory.read_u32(0x108).unwrap();
    assert!(is_token(&ctx, copy) && copy != process);
    // (DuplicateToken's handle may impersonate and query, not be
    // duplicated: ERROR_ACCESS_DENIED, #2335.)
    assert_eq!(call(&ctx, &mut memory, "DuplicateTokenEx", &[copy, 0, 0, 2, 2, 0x110]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 5);
    assert_eq!(call(&ctx, &mut memory, "DuplicateTokenEx", &[process, 0, 0, 2, 2, 0x110]), 1);
    // Its user's profile folder; too small a buffer says how big.
    memory.write_u32(0x200, 4).unwrap();
    assert_eq!(call(&ctx, &mut memory, "GetUserProfileDirectoryW", &[copy, 0x300, 0x200]), 0);
    assert_eq!(memory.read_u32(0x200), Some(15));
    assert_eq!(call(&ctx, &mut memory, "GetUserProfileDirectoryW", &[copy, 0x300, 0x200]), 1);
    let text: Vec<u16> = memory.read_bytes(0x300, 28).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    assert_eq!(String::from_utf16(&text).unwrap(), "C:\\Users\\Alice");
    assert_eq!(call(&ctx, &mut memory, "DuplicateToken", &[0x1234, 2, 0x108]), 0);
}

#[test]
fn a_users_profile_folder_is_whole_to_w_callers_and_a_best_fit_to_a_ones() {
    // #716: "Łukasz Żółw" is "Lukasz Zólw" in 1252, in characters of
    // the code page: its length too.
    use crate::win32::nt6::testing::Sparse;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().token = Token::user("Łukasz Żółw", Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\Łukasz Żółw", false);
    let mut memory = Sparse::new(8);
    let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
    assert_eq!(call(&ctx, &mut memory, "OpenProcessToken", &[0xFFFF_FFFF, 8, 0x100]), 1);
    let token = memory.read_u32(0x100).unwrap();
    memory.write_u32(0x200, 4).unwrap();
    assert_eq!(call(&ctx, &mut memory, "GetUserProfileDirectoryA", &[token, 0x300, 0x200]), 0);
    assert_eq!(memory.read_u32(0x200), Some(21));
    assert_eq!(call(&ctx, &mut memory, "GetUserProfileDirectoryA", &[token, 0x300, 0x200]), 1);
    assert_eq!(crate::win32::read_cstr(&mut memory, 0x300), b"C:\\Users\\Lukasz Z\xf3lw");
    memory.write_u32(0x200, 64).unwrap();
    assert_eq!(call(&ctx, &mut memory, "GetUserProfileDirectoryW", &[token, 0x300, 0x200]), 1);
    assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut memory, 0x300)), "C:\\Users\\Łukasz Żółw");
}

#[test]
fn an_administrators_tokens_are_linked_a_standard_users_are_not() {
    use crate::win32::nt6::testing::Sparse;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut memory = Sparse::new(8);
    let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
    let dword = |memory: &mut Sparse, va: u32| memory.read_u32(va).unwrap();
    // Alice, not elevated: her linked token is her elevated one.
    ctx.shared.borrow_mut().token = alice(false);
    assert_eq!(call(&ctx, &mut memory, "OpenProcessToken", &[0xFFFF_FFFF, 8, 0x100]), 1);
    let process = dword(&mut memory, 0x100);
    assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[process, 19, 0x200, 8, 0x300]), 1);
    assert_eq!(dword(&mut memory, 0x300), 8);
    let linked = dword(&mut memory, 0x200);
    assert_ne!(linked, process);
    assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[linked, 20, 0x400, 4, 0x300]), 1);
    assert_eq!(dword(&mut memory, 0x400), 1, "the linked token is elevated");
    assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[linked, 18, 0x400, 4, 0x300]), 1);
    assert_eq!(dword(&mut memory, 0x400), 2);
    // So a program can tell she is an administrator: through the linked
    // token she is in Administrators; through hers, not (deny only).
    let admins = Sid::parse(sid::ADMINISTRATORS).unwrap().to_bytes();
    memory.write_bytes(0x500, &admins);
    assert_eq!(call(&ctx, &mut memory, "CheckTokenMembership", &[linked, 0x500, 0x600]), 1);
    assert_eq!(dword(&mut memory, 0x600), 1);
    assert_eq!(call(&ctx, &mut memory, "CheckTokenMembership", &[0, 0x500, 0x600]), 1);
    assert_eq!(dword(&mut memory, 0x600), 0);
    // The linked token's own linked token is the limited one again.
    assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[linked, 19, 0x200, 8, 0x300]), 1);
    let back = dword(&mut memory, 0x200);
    assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[back, 20, 0x400, 4, 0x300]), 1);
    assert_eq!(dword(&mut memory, 0x400), 0);
    // A standard user has none: ERROR_NO_SUCH_LOGON_SESSION.
    ctx.shared.borrow_mut().token = Token::user("Bob", Sid::parse("S-1-5-21-7-8-9-1001").unwrap(), false, "C:\\Users\\Bob", false);
    assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[process, 19, 0x200, 8, 0x300]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 1312);
    assert!(linked_token_of_legacy_is_none());
}

fn linked_token_of_legacy_is_none() -> bool {
    linked(&Token::legacy()).is_none()
}

#[test]
fn a_sandbox_makes_a_restricted_low_token_and_impersonates_it() {
    use crate::win32::nt6::testing::Sparse;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let pid = ctx.shared.borrow().pid;
    ctx.shared.borrow_mut().token = alice(false);
    let mut memory = Sparse::new(8);
    let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
    assert_eq!(call(&ctx, &mut memory, "OpenProcessToken", &[0xFFFF_FFFF, 0xF01FF, 0x100]), 1);
    let process = memory.read_u32(0x100).unwrap();
    // CreateRestrictedToken(process, DISABLE_MAX_PRIVILEGE, Users
    // deny-only, no privileges, RESTRICTED restricting).
    memory.write_bytes(0x400, &Sid::parse(sid::USERS).unwrap().to_bytes());
    memory.write_bytes(0x440, &Sid::parse(sid::RESTRICTED).unwrap().to_bytes());
    memory.write_u64(0x300, 0x400);
    memory.write_u64(0x310, 0x440);
    assert_eq!(call(&ctx, &mut memory, "CreateRestrictedToken", &[process, 1, 1, 0x300, 0, 0, 1, 0x310, 0x108]), 1);
    let restricted = memory.read_u32(0x108).unwrap();
    assert_eq!(call(&ctx, &mut memory, "IsTokenRestricted", &[restricted]), 1);
    assert_eq!(call(&ctx, &mut memory, "IsTokenRestricted", &[process]), 0);
    // TokenRestrictedSids: one, RESTRICTED.
    assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[restricted, 11, 0x800, 0x100, 0x200]), 1);
    assert_eq!(memory.read_u32(0x800), Some(1));
    let at = memory.read_u64(0x808).unwrap() as u32;
    assert_eq!(read_sid(&mut memory, at).unwrap().to_string(), sid::RESTRICTED);
    // Its integrity level lowered to low; raising it again is refused.
    let label = |memory: &mut Sparse, text: &str| {
        memory.write_bytes(0x500, &Sid::parse(text).unwrap().to_bytes());
        memory.write_u64(0x600, 0x500);
        memory.write_u32(0x608, 0x20);
    };
    label(&mut memory, sid::LOW_INTEGRITY);
    assert_eq!(call(&ctx, &mut memory, "SetTokenInformation", &[restricted, 25, 0x600, 16]), 1);
    label(&mut memory, sid::HIGH_INTEGRITY);
    assert_eq!(call(&ctx, &mut memory, "SetTokenInformation", &[restricted, 25, 0x600, 16]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 1314);
    let token = super::super::handles::read(&ctx, restricted).unwrap();
    assert_eq!(token.integrity_rid(), super::super::token::LOW);
    assert!(!token.is_member(&Sid::parse(sid::USERS).unwrap()));
    // The process's own token is untouched.
    assert_eq!(ctx.shared.borrow().token, alice(false));
    // A primary token cannot be impersonated; its impersonation copy can.
    assert_eq!(call(&ctx, &mut memory, "SetThreadToken", &[0, restricted]), 0);
    assert_eq!(call(&ctx, &mut memory, "DuplicateTokenEx", &[restricted, 0, 0, 2, 2, 0x110]), 1);
    let impersonation = memory.read_u32(0x110).unwrap();
    assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[impersonation, 8, 0x800, 4, 0x200]), 1);
    assert_eq!(memory.read_u32(0x800), Some(2), "TokenImpersonation");
    assert_eq!(call(&ctx, &mut memory, "OpenThreadToken", &[0xFFFF_FFFE, 8, 1, 0x118]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 1008);
    assert_eq!(call(&ctx, &mut memory, "SetThreadToken", &[0, impersonation]), 1);
    assert_eq!(super::super::handles::effective(&ctx).integrity_rid(), super::super::token::LOW);
    assert_eq!(call(&ctx, &mut memory, "OpenThreadToken", &[0xFFFF_FFFE, 8, 1, 0x118]), 1);
    assert_eq!(call(&ctx, &mut memory, "RevertToSelf", &[]), 1);
    assert_eq!(super::super::handles::effective(&ctx), alice(false));
    // The process lowers its own token (as a sandboxed process does).
    label(&mut memory, sid::UNTRUSTED_INTEGRITY);
    assert_eq!(call(&ctx, &mut memory, "SetTokenInformation", &[process, 25, 0x600, 16]), 1);
    assert_eq!(ctx.shared.borrow().token.integrity_rid(), super::super::token::UNTRUSTED);
    super::super::handles::process_ended(pid);
}

#[test]
fn a_parent_sets_its_suspended_childs_first_thread_token() {
    use crate::win32::nt6::testing::Sparse;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let child = crate::win32::tid::next_id();
    ctx.shared.borrow_mut().token = alice(false);
    let mut memory = Sparse::new(8);
    let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
    assert_eq!(call(&ctx, &mut memory, "DuplicateTokenEx", &[super::super::handles::CURRENT_PROCESS_TOKEN, 0, 0, 2, 2, 0x110]), 1);
    let impersonation = memory.read_u32(0x110).unwrap();
    // CreateProcess's thread handle: the child's first thread.
    let thread = crate::win32::sync::open_process(&ctx, child);
    memory.write_u64(0x120, u64::from(thread));
    assert_eq!(call(&ctx, &mut memory, "SetThreadToken", &[0x120, impersonation]), 1);
    assert!(super::super::handles::thread_token(child, super::super::handles::main_thread(child)).is_some());
    // The parent's own thread is not impersonating.
    assert_eq!(super::super::handles::effective(&ctx), alice(false));
    super::super::handles::process_ended(child);
    assert!(super::super::handles::thread_token(child, super::super::handles::main_thread(child)).is_none());
}

/// A 64-bit program's calls reach these, not a stub elsewhere: a
/// broker gives its suspended child's thread a token and reads it back
/// (Chromium's CheckImpersonationToken).
#[test]
fn a_64_bit_broker_sets_and_reads_its_childs_thread_token() {
    use crate::win32::nt6::testing::Sparse;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let child = crate::win32::tid::next_id();
    ctx.shared.borrow_mut().token = alice(false);
    let mut memory = Sparse::new(8);
    let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]| {
        let args = crate::kernel::syscall::Args::new(args.to_vec(), true);
        crate::win32::x64::call(ctx, memory, "ADVAPI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), &args, 0).unwrap().value
    };
    assert_eq!(call(&ctx, &mut memory, "DuplicateTokenEx", &[u64::from(super::super::handles::CURRENT_PROCESS_TOKEN), 0, 0, 2, 2, 0x110]), 1);
    let token = memory.read_u64(0x110).unwrap();
    let thread = crate::win32::sync::open_process(&ctx, child);
    memory.write_u64(0x120, u64::from(thread));
    assert_eq!(call(&ctx, &mut memory, "SetThreadToken", &[0x120, token]), 1);
    assert_eq!(call(&ctx, &mut memory, "OpenThreadToken", &[u64::from(thread), 8, 1, 0x128]), 1);
    let read = memory.read_u64(0x128).unwrap();
    assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[read, 9, 0x200, 4, 0x208]), 1);
    assert_eq!(memory.read_u32(0x200), Some(2), "SecurityImpersonation");
    // The calling thread's own impersonation comes and goes.
    assert_eq!(call(&ctx, &mut memory, "SetThreadToken", &[0, token]), 1);
    assert_eq!(super::super::handles::effective(&ctx).limits.impersonation, Some(2));
    assert_eq!(call(&ctx, &mut memory, "RevertToSelf", &[]), 1);
    assert_eq!(super::super::handles::effective(&ctx), alice(false));
    super::super::handles::process_ended(child);
}

/// Chromium's USER_LOCKDOWN: CreateRestrictedToken(DISABLE_MAX_PRIVILEGE)
/// leaves SeChangeNotifyPrivilege, which it then removes with
/// AdjustTokenPrivileges (AccessToken::RemoveAllPrivileges needs a
/// whole TOKEN_PRIVILEGES to read, and no ERROR_NOT_ALL_ASSIGNED).
#[test]
fn a_lockdown_token_has_its_last_privilege_removed() {
    use crate::win32::nt6::testing::Sparse;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().token = alice(false);
    let mut memory = Sparse::new(8);
    let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
    let count = |ctx: &ApiContext, memory: &mut Sparse, token: u32| {
        assert_eq!(call(ctx, memory, "GetTokenInformation", &[token, 3, 0x800, 0x200, 0x200]), 1);
        memory.read_u32(0x800).unwrap()
    };
    assert!(count(&ctx, &mut memory, super::super::handles::CURRENT_PROCESS_TOKEN) > 1);
    assert_eq!(call(&ctx, &mut memory, "CreateRestrictedToken", &[super::super::handles::CURRENT_PROCESS_TOKEN, 1, 0, 0, 0, 0, 0, 0, 0x108]), 1);
    let lockdown = memory.read_u32(0x108).unwrap();
    assert_eq!(count(&ctx, &mut memory, lockdown), 1, "SeChangeNotifyPrivilege only");
    // Its LUID and attributes, read back and removed.
    let luid = memory.read_u32(0x804).unwrap();
    assert_eq!(luid, privilege_luid("SeChangeNotifyPrivilege"));
    memory.write_u32(0x900, 1);
    memory.write_u64(0x904, u64::from(luid));
    memory.write_u32(0x90C, SE_PRIVILEGE_REMOVED);
    assert_eq!(call(&ctx, &mut memory, "AdjustTokenPrivileges", &[lockdown, 0, 0x900, 16, 0, 0]), 1);
    assert_eq!(ctx.shared.borrow().last_error, 0);
    assert_eq!(count(&ctx, &mut memory, lockdown), 0);
    // The process's own token keeps its privileges; enabling one
    // unelevated is not all assigned.
    assert!(count(&ctx, &mut memory, super::super::handles::CURRENT_PROCESS_TOKEN) > 1);
    memory.write_u32(0x90C, SE_PRIVILEGE_ENABLED);
    assert_eq!(call(&ctx, &mut memory, "AdjustTokenPrivileges", &[super::super::handles::CURRENT_PROCESS_TOKEN, 0, 0x900, 16, 0, 0]), 1);
    assert_eq!(ctx.shared.borrow().last_error, NOT_ALL_ASSIGNED);
}

#[test]
fn names_and_sids_are_looked_up() {
    let token = alice(false);
    assert_eq!(account_of_sid(&token, &token.user.sid), Some(("OTW".into(), "Alice".into(), 1)));
    assert_eq!(account_of_sid(&token, &Sid::parse(sid::ADMINISTRATORS).unwrap()), Some(("BUILTIN".into(), "Administrators".into(), 4)));
    assert_eq!(sid_of_name(&token, "OTW\\alice").unwrap().0, token.user.sid);
    assert_eq!(sid_of_name(&token, "Alice").unwrap().0, token.user.sid);
    assert_eq!(sid_of_name(&token, "BUILTIN\\Users").unwrap().0.to_string(), sid::USERS);
    assert!(sid_of_name(&token, "ELSEWHERE\\Alice").is_none());
}

/// MapGenericMask as Windows has it (#1885, tbird1885.c, the files'
/// GENERIC_MAPPING): each generic bit becomes its rights and goes, every
/// other bit stays.
#[test]
fn map_generic_mask_maps_and_clears_only_the_generic_bits() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    for (i, word) in [0x0012_0089u32, 0x0012_0116, 0x0012_00A0, 0x001F_01FF].into_iter().enumerate() {
        memory.write_u32(0x200 + 4 * i as u32, word).unwrap();
    }
    for (mask, mapped) in [
        (0x8000_0000u32, 0x0012_0089u32), (0x4000_0000, 0x0012_0116), (0x2000_0000, 0x0012_00A0), (0x1000_0000, 0x001F_01FF),
        (0xF000_0000, 0x001F_01FF), (0x0200_0000, 0x0200_0000), (0x0100_0000, 0x0100_0000), (0x0C00_0000, 0x0C00_0000),
        (0x00E0_0000, 0x00E0_0000), (0x0000_FFFF, 0x0000_FFFF), (0xFFFF_FFFF, 0x0FFF_FFFF), (0x8000_0001, 0x0012_0089), (0, 0),
    ] {
        memory.write_u32(0x100, mask).unwrap();
        let outcome = dispatch(&ctx, &mut memory, "MapGenericMask", &[0x100, 0x200]).unwrap();
        assert_eq!(outcome.arg_count, 2);
        assert_eq!(memory.read_u32(0x100), Some(mapped), "{mask:#010x}");
    }
}
