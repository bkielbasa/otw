//! The security functions programs call (ADVAPI32, SECUR32, SHELL32):
//! process tokens, SIDs, account names. They answer from the process's
//! token (`SharedState::token`), truthfully: an administrator who is not
//! elevated is not a member of Administrators, as Windows filters the
//! group. Windows 95 programs (told they run on Windows 95, which has no
//! security) still find OpenProcessToken and its kin not implemented.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::descriptor;
use super::sid::{self, Sid};
use super::token::{Token, COMPUTER};
use crate::win32::{read_cstr_at, unicode, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

mod token_info;
mod objects;
mod build_sd;
mod effective;
#[cfg(test)]
mod effective_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod token_tests;
#[cfg(test)]
mod app_container_tests;
#[cfg(test)]
mod object_tests;
#[cfg(test)]
mod acl_header_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod sd_length_tests;
#[cfg(test)]
mod inno_temp_dir_tests;
// AUTHZ.dll's access checks (#2210).
pub mod authz;
pub mod ntaccess;
#[cfg(test)]
mod authz_tests;
#[cfg(test)]
mod authz_high_tests;
pub use self::{objects::*, token_info::*};

const INSUFFICIENT_BUFFER: u32 = 122;
const MORE_DATA: u32 = 234;
const INVALID_PARAMETER: u32 = 87;
const NONE_MAPPED: u32 = 1332;
const NO_TOKEN: u32 = 1008;
const NOT_ALL_ASSIGNED: u32 = 1300;
const CALL_NOT_IMPLEMENTED: u32 = 120;
/// No value left for a token's handle (#1479).
const NO_SYSTEM_RESOURCES: u32 = crate::win32::handle_values::ERROR_NO_SYSTEM_RESOURCES;
/// ERROR_NO_SUCH_LOGON_SESSION: a token with no linked token.
const NO_SUCH_LOGON_SESSION: u32 = 1312;
const E_INVALIDARG: u32 = 0x8007_0057;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "IsUserAnAdmin" | "RevertToSelf" | "RegDisablePredefinedCache" | "RegDisablePredefinedCacheEx" => 0,
        "SetKernelObjectSecurity" => 3,
        "IsValidAcl" => 1,
        "DeleteAce" => 2,
        "GetAce" => 3,
        "GetAclInformation" => 4,
        "AddAce" => 5,
        "BuildTrusteeWithSidW" | "BuildTrusteeWithSidA" | "DeriveAppContainerSidFromAppContainerName" => 2,
        "CreateAppContainerProfile" => 6,
        "DeleteAppContainerProfile" | "AppContainerUnregisterSid" | "AppContainerFreeMemory" => 1,
        "AppContainerRegisterSid" => 3,
        "AppContainerLookupMoniker" | "GetAppContainerFolderPath" => 2,
        "GetAppContainerNamedObjectPath" => 5,
        "DeriveCapabilitySidsFromName" => 5,
        "NtCreateLowBoxToken" => 9,
        "RtlDeriveCapabilitySidsFromName" | "CreateAppContainerToken" => 3,
        "ImpersonateLoggedOnUser" | "ImpersonateSelf" | "IsTokenRestricted" => 1,
        "SetThreadToken" | "IsWellKnownSid" => 2,
        "SetTokenInformation" => 4,
        "CreateProcessAsUserW" | "CreateProcessAsUserA" => 11,
        "FreeSid" | "GetSidSubAuthorityCount" | "GetSidIdentifierAuthority" | "GetSecurityDescriptorLength" => 1,
        "GetUserNameA" | "GetUserNameW" | "EqualSid" | "GetSidSubAuthority" | "ConvertSidToStringSidA" | "ConvertSidToStringSidW"
        | "ConvertStringSidToSidA" | "ConvertStringSidToSidW" => 2,
        "OpenProcessToken" | "CheckTokenMembership" | "GetUserNameExA" | "GetUserNameExW" | "LookupPrivilegeValueA" | "LookupPrivilegeValueW"
        | "GetSecurityDescriptorOwner" | "GetSecurityDescriptorGroup" => 3,
        "OpenThreadToken" | "CreateWellKnownSid" | "GetSecurityDescriptorDacl" | "GetSecurityDescriptorSacl" => 4,
        "GetTokenInformation" => 5,
        "SetEntriesInAclW" | "SetEntriesInAclA" => 4,
        "GetEffectiveRightsFromAclW" | "GetEffectiveRightsFromAclA" => 3,
        "BuildExplicitAccessWithNameW" | "BuildExplicitAccessWithNameA" => 5,
        "BuildTrusteeWithNameW" | "BuildTrusteeWithNameA" => 2,
        "SetFileSecurityW" | "SetFileSecurityA" => 3,
        "GetFileSecurityW" | "GetFileSecurityA" => 5,
        "ConvertSecurityDescriptorToStringSecurityDescriptorW" | "ConvertSecurityDescriptorToStringSecurityDescriptorA" => 5,
        "ConvertStringSecurityDescriptorToSecurityDescriptorA" => 4,
        "SetNamedSecurityInfoW" | "SetNamedSecurityInfoA" | "SetSecurityInfo" => 7,
        "GetNamedSecurityInfoW" | "GetNamedSecurityInfoA" => 8,
        "CreateRestrictedToken" | "BuildSecurityDescriptorW" | "BuildSecurityDescriptorA" => 9,
        "DuplicateToken" | "GetUserProfileDirectoryW" | "GetUserProfileDirectoryA" => 3,
        "DuplicateTokenEx" => 6,
        "AdjustTokenPrivileges" => 6,
        "LookupAccountSidA" | "LookupAccountSidW" | "LookupAccountNameA" | "LookupAccountNameW" => 7,
        "AllocateAndInitializeSid" => 11,
        "AccessCheck" => 8,
        "MapGenericMask" => 2,
        "CreatePrivateObjectSecurity" | "ConvertToAutoInheritPrivateObjectSecurity" | "SetPrivateObjectSecurityEx" => 6,
        "CreatePrivateObjectSecurityEx" => 8,
        "CreatePrivateObjectSecurityWithMultipleInheritance" => 9,
        "SetPrivateObjectSecurity" | "GetPrivateObjectSecurity" => 5,
        "DestroyPrivateObjectSecurity" => 1,
        _ => return None,
    })
}

/// An ACL's bytes, as long as its header says it is; `acl` whole (a
/// 64-bit program's may be above 4 GiB, #2028).
fn acl_bytes(memory: &mut dyn GuestMemory, acl: impl Into<u64>) -> Vec<u8> {
    let acl = acl.into();
    let head = memory.read_bytes_at(acl, 8).unwrap_or_default();
    if head.len() < 8 {
        return head;
    }
    let size = (u16::from_le_bytes([head[2], head[3]]) as usize).max(8);
    memory.read_bytes_at(acl, size).unwrap_or(head)
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

fn fail(ctx: &ApiContext, code: u32) -> u32 {
    set_error(ctx, code);
    0
}

fn token(ctx: &ApiContext) -> Token {
    ctx.shared.borrow().token.clone()
}

/// The token a handle stands for (see `handles`).
fn token_of(ctx: &ApiContext, handle: u32) -> Option<Token> {
    super::handles::read(ctx, handle)
}

/// A token handle of the calling process (or a token pseudo-handle).
fn is_token(ctx: &ApiContext, handle: u32) -> bool {
    super::handles::target(ctx, handle).is_some() || handle == super::handles::CURRENT_THREAD_TOKEN
}

/// The (process, thread) a thread handle names: the calling thread
/// (`GetCurrentThread`), a thread of this process, or the first thread
/// of a process it started (CreateProcess's thread handle).
fn thread_of(ctx: &ApiContext, handle: u32) -> Option<(u32, u32)> {
    let shared = ctx.shared.borrow();
    if handle == u32::MAX - 1 {
        return Some((shared.pid, shared.current_thread));
    }
    match shared.sync.objects.get(&handle) {
        Some(crate::win32::sync::Object::Thread { id, .. }) => Some((shared.pid, *id)),
        Some(crate::win32::sync::Object::Process { pid, thread, .. }) => Some((*pid, thread.unwrap_or_else(|| super::handles::main_thread(*pid)))),
        _ => None,
    }
}

/// An administrator's other token (UAC's split token): the elevated one
/// of an unelevated process, the limited one of an elevated process. A
/// standard user (or the legacy user) has none.
pub fn linked(token: &Token) -> Option<Token> {
    if token.elevation_type() == super::token::ElevationType::Default {
        return None;
    }
    let mut other = token.clone();
    other.elevated = !token.elevated;
    other.virtualized = false;
    Some(other)
}

/// A program told it runs on Windows 95.
fn windows_95(ctx: &ApiContext) -> bool {
    let shared = ctx.shared.borrow();
    !shared.x64 && !shared.needs_nt
}

fn alloc(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0)
}

/// ERROR_INVALID_SECURITY_DESCR.
const INVALID_SECURITY_DESCR: u32 = 1338;
const ACCESS_DENIED: u32 = 5;
const NOACCESS: u32 = 998;
/// PRIVILEGE_SET with its one LUID_AND_ATTRIBUTES.
const PRIVILEGE_SET_SIZE: u32 = 20;

/// Where a program's security descriptor keeps its parts.
fn descriptor_parts(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: impl Into<u64>) -> Option<descriptor::Parts> {
    // (A whole address: a 64-bit program's may be above 4 GiB, #2019.)
    let va = va.into();
    if va == 0 {
        return None;
    }
    let head = memory.read_bytes_at(va, 40).or_else(|| memory.read_bytes_at(va, 20))?;
    descriptor::parts(&head, va, crate::win32::ptr_size(ctx) == 8)
}

/// The SID at `va`, a whole address (#1919).
fn read_sid(memory: &mut dyn GuestMemory, va: impl Into<u64>) -> Option<Sid> {
    let va = va.into();
    if va == 0 {
        return None;
    }
    let head = memory.read_bytes_at(va, 8)?;
    let bytes = memory.read_bytes_at(va, Sid::length(head[1].min(15) as usize))?;
    Sid::from_bytes(&bytes)
}

/// The text at `va`, a whole address (#1919).
fn read_text(memory: &mut dyn GuestMemory, va: impl Into<u64>, wide: bool) -> String {
    let va = va.into();
    if va == 0 {
        return String::new();
    }
    if wide {
        String::from_utf16_lossy(&unicode::read_wstr_at(memory, va))
    } else {
        String::from_utf8_lossy(&read_cstr_at(memory, va)).into_owned()
    }
}

/// Write `text` with its terminator (ANSI or UTF-16) at `va`, a whole
/// address.
fn write_text(memory: &mut dyn GuestMemory, va: impl Into<u64>, text: &str, wide: bool) {
    let va = va.into();
    if wide {
        let units: Vec<u16> = text.encode_utf16().collect();
        unicode::write_wide_at(memory, va, &units, true);
    } else {
        let mut bytes = unicode::string_to_cp(text);
        bytes.push(0);
        let _ = memory.write_bytes_at(va, &bytes);
    }
}

/// The (domain, name, SID_NAME_USE) LookupAccountSid gives for `sid`, as
/// LsaLookupSids names it (`lsa_lookup`, #2079); None: not mapped
/// (ERROR_NONE_MAPPED).
fn account_of_sid(token: &Token, sid: &Sid) -> Option<(String, String, u32)> {
    let account = super::lsa_lookup::account(token, sid, true);
    let domain = account.domain.as_ref().map(|(name, _)| name.clone()).unwrap_or_default();
    account.mapped().then_some((domain, account.name, account.kind))
}

fn sid_of_name(token: &Token, name: &str) -> Option<(Sid, String, u32)> {
    let short = name.rsplit_once('\\').map(|(domain, short)| (Some(domain), short)).unwrap_or((None, name));
    let (domain, short) = short;
    let ours = domain.is_none_or(|d| d.eq_ignore_ascii_case(COMPUTER) || d == ".");
    if ours && short.eq_ignore_ascii_case(&token.user.name) {
        return Some((token.user.sid.clone(), COMPUTER.into(), 1));
    }
    if let Some((sid, domain, _, kind)) = sid::well_known_named(name) {
        return Some((sid, domain.into(), kind));
    }
    if !ours {
        return None;
    }
    let accounts = super::store::load();
    if domain.is_none() && short.eq_ignore_ascii_case(COMPUTER) {
        // The computer itself: its domain SID (SidTypeDomain).
        return Some((Sid::new(5, &[21, accounts.machine[0], accounts.machine[1], accounts.machine[2]]), COMPUTER.into(), 3));
    }
    accounts.find(short).map(|a| (accounts.sid(a), COMPUTER.to_string(), 1))
}

/// SID_AND_ATTRIBUTES entries followed by their SIDs, laid out at `base`
/// for a process with `ptr`-byte pointers, after `head` bytes of header.
/// `base` is whole: a 64-bit program's buffer may be above 4 GiB (#1919).
fn sid_table(base: u64, ptr: u32, head: Vec<u8>, entries: &[(Sid, u32)]) -> Vec<u8> {
    let entry = 2 * ptr;
    let mut out = head;
    let mut sid_at = base + out.len() as u64 + u64::from(entry) * entries.len() as u64;
    let mut sids = Vec::new();
    for (sid, attributes) in entries {
        let bytes = sid.to_bytes();
        let mut record = vec![0u8; entry as usize];
        record[..ptr as usize].copy_from_slice(&sid_at.to_le_bytes()[..ptr as usize]);
        record[ptr as usize..ptr as usize + 4].copy_from_slice(&attributes.to_le_bytes());
        out.extend_from_slice(&record);
        sid_at += bytes.len() as u64;
        sids.extend_from_slice(&bytes);
    }
    out.extend_from_slice(&sids);
    out
}

/// The named capability that makes an AppContainer a less privileged
/// one (not one of ALL APPLICATION PACKAGES).
pub const LPAC_CAPABILITY: &str = "WIN://NOALLAPPPKG";

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let wide = name.ends_with('W');
    let ptr = crate::win32::ptr_size(ctx);
    // A pointer argument whole: a 64-bit program's buffers and outs may
    // be above 4 GiB (#1919).
    let w = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    // A token's handle without the right the call needs (#2335).
    if super::tokaccess::refused(ctx, name, args) {
        return Some(ApiOutcome::new(fail(ctx, ACCESS_DENIED), count));
    }
    let value = match name {
        // Windows 95 has none of these.
        "OpenProcessToken" | "GetTokenInformation" | "AdjustTokenPrivileges" | "AllocateAndInitializeSid" | "LookupPrivilegeValueA" | "LookupPrivilegeValueW"
            if windows_95(ctx) =>
        {
            fail(ctx, CALL_NOT_IMPLEMENTED)
        }
        // OpenProcessToken(process, access, &token).
        "OpenProcessToken" => {
            // (No place for the token: ERROR_NOACCESS, #2371.)
            if w(2) == 0 {
                return Some(ApiOutcome::new(fail(ctx, NOACCESS), count));
            }
            let me = ctx.shared.borrow().pid;
            let pid = if args[0] == u32::MAX { Some(me) } else { crate::win32::sync::process_id(ctx, args[0]) };
            let Some(pid) = pid else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            // The process's handle may query it (#2371), and the token's
            // has the rights asked for (`tokaccess`, #2335).
            let through = super::tokaccess::may_open_through(crate::win32::sync::access::of(ctx, args[0]), false);
            let granted = match super::tokaccess::on_open(args[1]) {
                Ok(granted) if through || args[0] == u32::MAX => granted,
                Ok(_) => return Some(ApiOutcome::new(fail(ctx, ACCESS_DENIED), count)),
                Err(error) => return Some(ApiOutcome::new(fail(ctx, error), count)),
            };
            let Some(handle) = super::handles::process_handle(ctx, pid) else {
                return Some(ApiOutcome::new(fail(ctx, NO_SYSTEM_RESOURCES), count));
            };
            super::tokaccess::keep(ctx, handle, granted);
            let _ = memory.write_ptr_at(w(2), u64::from(handle));
            1
        }
        // OpenThreadToken(thread, access, as self, &token): the token the
        // thread impersonates, as a token of its own; ERROR_NO_TOKEN when
        // it impersonates no one (callers then take the process's).
        "OpenThreadToken" => {
            let Some((pid, thread)) = thread_of(ctx, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            // The thread's handle may query it; a thread that impersonates
            // no one has none whatever is asked; then the handle has the
            // rights asked for, as OpenProcessToken's (#2371).
            if args[0] != u32::MAX - 1 && !super::tokaccess::may_open_through(crate::win32::sync::access::of(ctx, args[0]), true) {
                return Some(ApiOutcome::new(fail(ctx, ACCESS_DENIED), count));
            }
            match (super::handles::thread_token(pid, thread), super::tokaccess::on_open(args[1])) {
                (None, _) => fail(ctx, NO_TOKEN),
                // ERROR_CANT_OPEN_ANONYMOUS (pipeimp2210.c, #2210).
                (Some(token), _) if token.limits.impersonation == Some(0) => fail(ctx, 1347),
                (Some(_), Err(error)) => fail(ctx, error),
                (Some(token), Ok(granted)) => match super::handles::new_handle(ctx, token) {
                    Some(handle) => {
                        super::tokaccess::keep(ctx, handle, granted);
                        let _ = memory.write_ptr_at(w(3), u64::from(handle));
                        1
                    }
                    None => fail(ctx, NO_SYSTEM_RESOURCES),
                },
            }
        }
        // GetTokenInformation(token, class, buffer, length, &needed).
        "GetTokenInformation" => {
            let Some(token) = token_of(ctx, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            // TokenLinkedToken: a new handle to the other token.
            let found = if args[1] == 19 {
                if linked(&token).is_none() {
                    return Some(ApiOutcome::new(fail(ctx, NO_SUCH_LOGON_SESSION), count));
                }
                Some(vec![0u8; ptr as usize])
            } else {
                // (Laid out at the buffer's whole address: its SIDs'
                // pointers point into it.)
                token_information(&token, args[1], w(2), ptr)
            };
            let Some(mut bytes) = found else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            if w(4) != 0 {
                let _ = memory.write_u32_at(w(4), bytes.len() as u32);
            }
            if w(2) == 0 || (args[3] as usize) < bytes.len() {
                fail(ctx, INSUFFICIENT_BUFFER)
            } else {
                if args[1] == 19 {
                    let other = linked(&token).expect("checked above");
                    let Some(handle) = super::handles::new_handle(ctx, other) else {
                        return Some(ApiOutcome::new(fail(ctx, NO_SYSTEM_RESOURCES), count));
                    };
                    bytes = u64::from(handle).to_le_bytes()[..ptr as usize].to_vec();
                }
                let _ = memory.write_bytes_at(w(2), &bytes);
                1
            }
        }
        // SetTokenInformation(token, class, information, length): the
        // integrity level (lowered, never raised) and the default DACL.
        "SetTokenInformation" => {
            let changed = match args[1] {
                25 => {
                    let sid_at = memory.read_ptr_at(w(2)).unwrap_or(0);
                    let Some(rid) = read_sid(memory, sid_at).filter(|sid| sid.authority == 16).and_then(|sid| sid.rid()) else {
                        return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
                    };
                    if !is_token(ctx, args[0]) {
                        return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
                    }
                    if !super::handles::modify(ctx, args[0], |token| token.set_integrity(rid)) {
                        // ERROR_PRIVILEGE_NOT_HELD: raising it.
                        return Some(ApiOutcome::new(fail(ctx, 1314), count));
                    }
                    if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
                        let token = token(ctx);
                        eprintln!(
                            "[access] process {:#x}: token {:#x} at integrity {rid:#x}; the process runs at {:#x}, restricted to {:?}, {} SIDs deny-only{}; its broker intercepts {:?}",
                            ctx.shared.borrow().pid,
                            args[0],
                            token.integrity_rid(),
                            token.limits.restricting.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                            token.limits.deny_only.len(),
                            token.limits.app_container.as_ref().map_or(String::new(), |ac| format!(
                                ", in AppContainer {}{} with {} capabilities",
                                ac.package,
                                if ac.lpac { " (less privileged)" } else { "" },
                                ac.capabilities.len()
                            )),
                            crate::win32::ntfile::interceptions(ctx, memory)
                        );
                    }
                    true
                }
                6 => {
                    let acl_at = memory.read_ptr_at(w(2)).unwrap_or(0);
                    let size = memory.read_bytes_at(acl_at + 2, 2).map_or(8, |b| u16::from_le_bytes([b[0], b[1]]) as usize);
                    let acl = (acl_at != 0).then(|| memory.read_bytes_at(acl_at, size.max(8)).unwrap_or_default());
                    super::handles::modify(ctx, args[0], |token| {
                        token.limits.default_dacl = acl;
                        true
                    })
                }
                // TokenSessionId and the rest: accepted.
                _ => is_token(ctx, args[0]),
            };
            if changed {
                1
            } else {
                fail(ctx, INVALID_HANDLE)
            }
        }
        // SetThreadToken(&thread or null, token or null): the thread
        // impersonates the token (or stops).
        "SetThreadToken" => {
            let thread = if args[0] == 0 {
                let shared = ctx.shared.borrow();
                Some((shared.pid, shared.current_thread))
            } else {
                let handle = memory.read_ptr_at(w(0)).unwrap_or(0) as u32;
                thread_of(ctx, handle)
            };
            let Some((pid, thread)) = thread else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            if args[1] == 0 {
                super::handles::set_thread_token(pid, thread, None);
                return Some(ApiOutcome::new(1, count));
            }
            let Some(token) = token_of(ctx, args[1]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            if token.limits.impersonation.is_none() {
                return Some(ApiOutcome::new(fail(ctx, 1349), count)); // ERROR_BAD_TOKEN_TYPE
            }
            super::handles::set_thread_token(pid, thread, Some(token));
            1
        }
        // CreateProcessAsUser(token, then CreateProcess's ten): the new
        // process runs as the token (a sandbox's lockdown token).
        "CreateProcessAsUserW" | "CreateProcessAsUserA" => {
            // (No token: the caller's own, as CreateProcess; conpty.dll
            // starts its console host so, `condrv2307.c`, #2307.)
            if args[0] != 0 {
                let Some(mut token) = token_of(ctx, args[0]) else {
                    return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
                };
                if token.limits.impersonation.is_some() {
                    return Some(ApiOutcome::new(fail(ctx, 1349), count)); // ERROR_BAD_TOKEN_TYPE
                }
                token.limits.impersonation = None;
                ctx.shared.borrow_mut().pending_token = Some(token);
            }
            let create = if wide { "CreateProcessW" } else { "CreateProcessA" };
            let name = crate::kernel::pe::ImportName::ByName(create.into());
            // (The program's own arguments passed on: an A call's text in
            // the code page, #726.)
            let value = crate::win32::dispatch_forwarded(ctx, memory, "KERNEL32.dll", &name, &args[1..11], 0).map_or(0, |o| o.value);
            // Not taken when it failed early.
            ctx.shared.borrow_mut().pending_token = None;
            value
        }
        // ImpersonateLoggedOnUser(token): the calling thread acts as it.
        "ImpersonateLoggedOnUser" => {
            let Some(mut token) = token_of(ctx, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            token.limits.impersonation.get_or_insert(super::token::SECURITY_IMPERSONATION);
            let (pid, thread) = { let shared = ctx.shared.borrow(); (shared.pid, shared.current_thread) };
            super::handles::set_thread_token(pid, thread, Some(token));
            1
        }
        // ImpersonateSelf(level): the thread acts as the process.
        "ImpersonateSelf" => {
            let mut token = token(ctx);
            token.limits.impersonation = Some(args[0]);
            let (pid, thread) = { let shared = ctx.shared.borrow(); (shared.pid, shared.current_thread) };
            super::handles::set_thread_token(pid, thread, Some(token));
            1
        }
        "RevertToSelf" => {
            let (pid, thread) = { let shared = ctx.shared.borrow(); (shared.pid, shared.current_thread) };
            super::handles::set_thread_token(pid, thread, None);
            1
        }
        // HKEY_CURRENT_USER is looked up afresh on each open already.
        "RegDisablePredefinedCache" | "RegDisablePredefinedCacheEx" => 0,
        // (object, what, descriptor): an event's, a mutex's, a
        // semaphore's or a section's DACL is kept (#421); OTW's other
        // objects keep no descriptors of their own (a sandboxed process
        // labels its process object so).
        // A kernel object's handle, or a file's or a key's.
        "SetKernelObjectSecurity" => match set_from_descriptor(ctx, memory, any_handle_object(ctx, args[0]), args[1], w(2)) {
            0 => 1,
            code => fail(ctx, code),
        },
        // (acl, index, &ace): where the ACE is in the ACL.
        "GetAce" => match super::acl::spans(&acl_bytes(memory, w(0))) {
            Ok((spans, _)) => match spans.get(args[1] as usize) {
                Some(&(at, _)) => {
                    let _ = memory.write_ptr_at(w(2), w(0) + at as u64);
                    1
                }
                None => fail(ctx, 87),
            },
            Err(code) => fail(ctx, code),
        },
        // (acl, index)
        "DeleteAce" => {
            let mut acl = acl_bytes(memory, w(0));
            match super::acl::delete_ace(&mut acl, args[1] as usize) {
                Ok(()) => {
                    let _ = memory.write_bytes_at(w(0), &acl);
                    1
                }
                Err(code) => fail(ctx, code),
            }
        }
        // (acl, revision, index, ACEs, their length)
        "AddAce" => {
            let mut acl = acl_bytes(memory, w(0));
            let aces = memory.read_bytes_at(w(3), args[4] as usize).unwrap_or_default();
            match super::acl::add_aces(&mut acl, args[2], &aces) {
                Ok(()) => {
                    let _ = memory.write_bytes_at(w(0), &acl);
                    1
                }
                Err(code) => fail(ctx, code),
            }
        }
        // (acl, &information, its length, class): AclRevisionInformation
        // (1) or AclSizeInformation (2: ACEs, bytes used, bytes free).
        "GetAclInformation" => {
            let acl = acl_bytes(memory, w(0));
            match (super::acl::spans(&acl), args[3]) {
                (Err(code), _) => fail(ctx, code),
                (Ok(_), 1) if args[2] >= 4 => {
                    let _ = memory.write_u32_at(w(1), acl[0] as u32);
                    1
                }
                (Ok((spans, used)), 2) if args[2] >= 12 => {
                    let mut info = (spans.len() as u32).to_le_bytes().to_vec();
                    info.extend_from_slice(&(used as u32).to_le_bytes());
                    info.extend_from_slice(&((acl.len() - used) as u32).to_le_bytes());
                    let _ = memory.write_bytes_at(w(1), &info);
                    1
                }
                (Ok(_), 1 | 2) => fail(ctx, 122), // ERROR_INSUFFICIENT_BUFFER
                _ => fail(ctx, 87),
            }
        }
        // (acl): its header and entries parse, within its size.
        "IsValidAcl" => {
            let head = memory.read_bytes_at(w(0), 8).unwrap_or_default();
            let valid = head.len() == 8 && matches!(head[0], 2 | 4) && {
                let size = u16::from_le_bytes([head[2], head[3]]) as usize;
                size >= 8 && memory.read_bytes_at(w(0), size).is_some_and(|bytes| super::acl::parse(&bytes).is_ok())
            };
            if !valid {
                set_error(ctx, 1336); // ERROR_INVALID_ACL
            }
            u32::from(valid)
        }
        // (&trustee, sid): TRUSTEE_IS_SID, of an unknown kind.
        "BuildTrusteeWithSidW" | "BuildTrusteeWithSidA" => {
            // The name after the pointer and three DWORDs (aligned).
            let name = if ptr == 8 { 24 } else { 16 };
            let mut trustee = vec![0u8; name + ptr as usize];
            trustee[name..].copy_from_slice(&w(1).to_le_bytes()[..ptr as usize]);
            let _ = memory.write_bytes_at(w(0), &trustee);
            0
        }
        "IsTokenRestricted" => match token_of(ctx, args[0]) {
            Some(token) => u32::from(token.is_restricted()),
            None => fail(ctx, INVALID_HANDLE),
        },
        // CheckTokenMembership(token or 0, sid, &is member).
        "CheckTokenMembership" => {
            let Some(sid) = read_sid(memory, w(1)) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            let token = if args[0] == 0 { Some(super::handles::effective(ctx)) } else { token_of(ctx, args[0]) };
            let Some(token) = token else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            // A handle to a process's token, a primary one:
            // ERROR_NO_IMPERSONATION_TOKEN (tokacc2335.c, #2335).
            let opened = args[0] < 0xFFFF_FFF0 && matches!(super::handles::target(ctx, args[0]), Some(super::handles::Target::Process(_)));
            if token.limits.impersonation.is_none() && opened {
                return Some(ApiOutcome::new(fail(ctx, 1309), count));
            }
            let member = token.is_member(&sid);
            let _ = memory.write_u32_at(w(2), u32::from(member));
            1
        }
        "IsUserAnAdmin" => is_user_an_admin(ctx),
        // AdjustTokenPrivileges: granted only to an elevated process (the
        // call succeeds either way; ERROR_NOT_ALL_ASSIGNED says which).
        // (token, disable all, TOKEN_PRIVILEGES, length, previous, &length):
        // removing a privilege (SE_PRIVILEGE_REMOVED: a sandbox's lockdown
        // taking even SeChangeNotifyPrivilege) changes the token; enabling
        // one only an elevated token may (ERROR_NOT_ALL_ASSIGNED says so).
        "AdjustTokenPrivileges" => {
            if w(5) != 0 {
                let _ = memory.write_u32_at(w(5), 4);
            }
            if w(4) != 0 && args[3] >= 4 {
                let _ = memory.write_u32_at(w(4), 0);
            }
            let list = w(2);
            let wanted: Vec<(u32, u32)> = if list == 0 {
                Vec::new()
            } else {
                let count = memory.read_u32_at(list).unwrap_or(0).min(64);
                (0..u64::from(count)).map(|i| (memory.read_u32_at(list + 4 + 12 * i).unwrap_or(0), memory.read_u32_at(list + 12 + 12 * i).unwrap_or(0))).collect()
            };
            let removed: Vec<u32> = wanted.iter().filter(|(_, attributes)| attributes & SE_PRIVILEGE_REMOVED != 0).map(|&(luid, _)| luid).collect();
            if !removed.is_empty() {
                super::handles::modify(ctx, args[0], |token| {
                    token.limits.no_privileges = true;
                    if removed.contains(&privilege_luid(CHANGE_NOTIFY)) {
                        token.limits.no_traverse = true;
                    }
                    true
                });
            }
            // Asking for all to be disabled (no list) is no enabling either.
            let enabling = args[1] == 0 && (wanted.is_empty() || wanted.iter().any(|(_, attributes)| attributes & SE_PRIVILEGE_ENABLED != 0));
            let elevated = token_of(ctx, args[0]).unwrap_or_else(|| token(ctx)).elevated;
            set_error(ctx, if enabling && !elevated { NOT_ALL_ASSIGNED } else { 0 });
            1
        }
        // LookupPrivilegeValue(system, name, &luid): a LUID per name.
        "LookupPrivilegeValueA" | "LookupPrivilegeValueW" => {
            let text = read_text(memory, w(1), wide);
            let luid = privilege_luid(&text);
            let _ = memory.write_bytes_at(w(2), &[luid.to_le_bytes(), 0u32.to_le_bytes()].concat());
            1
        }
        // GetUserName(buffer, &size in characters, terminator included).
        "GetUserNameA" | "GetUserNameW" => {
            let name = token(ctx).user.name;
            let needed = name.encode_utf16().count() as u32 + 1;
            let capacity = memory.read_u32_at(w(1)).unwrap_or(0);
            let _ = memory.write_u32_at(w(1), needed);
            if w(0) == 0 || capacity < needed {
                fail(ctx, INSUFFICIENT_BUFFER)
            } else {
                write_text(memory, w(0), &name, wide);
                1
            }
        }
        // GetUserNameEx(format, buffer, &size): the SAM name (2) or the
        // display name (3); a computer outside a domain has no others.
        "GetUserNameExA" | "GetUserNameExW" => {
            let token = token(ctx);
            let text = match args[0] {
                2 => token.sam_name(),
                3 => token.user.name.clone(),
                _ => return Some(ApiOutcome::new(fail(ctx, NONE_MAPPED), count)),
            };
            let needed = text.encode_utf16().count() as u32 + 1;
            let capacity = memory.read_u32_at(w(2)).unwrap_or(0);
            if w(1) == 0 || capacity < needed {
                let _ = memory.write_u32_at(w(2), needed);
                fail(ctx, MORE_DATA)
            } else {
                write_text(memory, w(1), &text, wide);
                let _ = memory.write_u32_at(w(2), needed - 1);
                1
            }
        }
        // LookupAccountSid(system, sid, name, &name chars, domain, &domain
        // chars, &use).
        "LookupAccountSidA" | "LookupAccountSidW" => {
            let Some(sid) = read_sid(memory, w(1)) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            let Some((domain, account, kind)) = account_of_sid(&token(ctx), &sid) else {
                return Some(ApiOutcome::new(fail(ctx, NONE_MAPPED), count));
            };
            let (name_room, domain_room) = (memory.read_u32_at(w(3)).unwrap_or(0), memory.read_u32_at(w(5)).unwrap_or(0));
            let (name_needed, domain_needed) = (account.encode_utf16().count() as u32 + 1, domain.encode_utf16().count() as u32 + 1);
            if w(2) == 0 || w(4) == 0 || name_room < name_needed || domain_room < domain_needed {
                let _ = memory.write_u32_at(w(3), name_needed);
                let _ = memory.write_u32_at(w(5), domain_needed);
                fail(ctx, INSUFFICIENT_BUFFER)
            } else {
                write_text(memory, w(2), &account, wide);
                write_text(memory, w(4), &domain, wide);
                let _ = memory.write_u32_at(w(3), name_needed - 1);
                let _ = memory.write_u32_at(w(5), domain_needed - 1);
                if w(6) != 0 {
                    let _ = memory.write_u32_at(w(6), kind);
                }
                1
            }
        }
        // LookupAccountName(system, name, sid, &sid bytes, domain, &domain
        // chars, &use).
        "LookupAccountNameA" | "LookupAccountNameW" => {
            let text = read_text(memory, w(1), wide);
            let Some((sid, domain, kind)) = sid_of_name(&token(ctx), &text) else {
                return Some(ApiOutcome::new(fail(ctx, NONE_MAPPED), count));
            };
            let bytes = sid.to_bytes();
            let (sid_room, domain_room) = (memory.read_u32_at(w(3)).unwrap_or(0), memory.read_u32_at(w(5)).unwrap_or(0));
            let domain_needed = domain.encode_utf16().count() as u32 + 1;
            if w(2) == 0 || w(4) == 0 || (sid_room as usize) < bytes.len() || domain_room < domain_needed {
                let _ = memory.write_u32_at(w(3), bytes.len() as u32);
                let _ = memory.write_u32_at(w(5), domain_needed);
                fail(ctx, INSUFFICIENT_BUFFER)
            } else {
                let _ = memory.write_bytes_at(w(2), &bytes);
                write_text(memory, w(4), &domain, wide);
                let _ = memory.write_u32_at(w(3), bytes.len() as u32);
                let _ = memory.write_u32_at(w(5), domain_needed - 1);
                if w(6) != 0 {
                    let _ = memory.write_u32_at(w(6), kind);
                }
                1
            }
        }
        // AllocateAndInitializeSid(&authority, count, s0..s7, &sid).
        "AllocateAndInitializeSid" => {
            let authority = memory.read_bytes_at(w(0), 6).unwrap_or_default();
            let mut value = [0u8; 8];
            value[2..2 + authority.len().min(6)].copy_from_slice(&authority[..authority.len().min(6)]);
            let count_subs = (args[1] & 0xFF).min(8) as usize;
            let sid = Sid::new(u64::from_be_bytes(value), &args[2..2 + count_subs]);
            let bytes = sid.to_bytes();
            let block = alloc(ctx, bytes.len() as u32);
            let _ = memory.write_bytes(block, &bytes);
            let _ = memory.write_ptr_at(w(10), u64::from(block));
            u32::from(block != 0)
        }
        "FreeSid" => {
            ctx.shared.borrow_mut().heap.free(args[0]);
            0
        }
        // USERENV's DeriveAppContainerSidFromAppContainerName(name, &sid):
        // the AppContainer's SID (FreeSid frees it).
        "DeriveAppContainerSidFromAppContainerName" => {
            let name = read_text(memory, w(0), true);
            if w(1) == 0 || name.is_empty() {
                E_INVALIDARG
            } else {
                write_new_sid(ctx, memory, w(1), &sid::app_container(&name));
                0
            }
        }
        // CreateAppContainerProfile(name, display name, description,
        // capabilities, count, &sid): registered, with its SID;
        // HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS) when it is already.
        "CreateAppContainerProfile" => {
            let name = read_text(memory, w(0), true);
            if name.is_empty() || w(5) == 0 {
                E_INVALIDARG
            } else {
                let package = sid::app_container(&name);
                if !super::app_container::register(&package, &name) {
                    0x8007_00B7
                } else {
                    // Its profile folder, in the caller's user's profile
                    // (#396).
                    super::app_container::create_profile(&token(ctx), &name);
                    write_new_sid(ctx, memory, w(5), &package);
                    0
                }
            }
        }
        "DeleteAppContainerProfile" => {
            let name = read_text(memory, w(0), true);
            super::app_container::unregister(&sid::app_container(&name));
            super::app_container::delete_profile(&token(ctx), &name);
            0
        }
        // GetAppContainerFolderPath(package SID as text, &path): the
        // package's `AC` folder, to free with CoTaskMemFree;
        // HRESULT_FROM_WIN32(ERROR_NOT_FOUND) for a package that is not
        // registered.
        "GetAppContainerFolderPath" => {
            let package = Sid::parse(&read_text(memory, w(0), true));
            match package.and_then(|package| super::app_container::moniker(&package)) {
                _ if w(1) == 0 => E_INVALIDARG,
                Some(moniker) => {
                    let path = super::app_container::folder(&token(ctx), &moniker);
                    let units: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                    let at = alloc(ctx, units.len() as u32);
                    let _ = memory.write_bytes(at, &units);
                    let _ = memory.write_ptr_at(w(1), u64::from(at));
                    0
                }
                None => {
                    let _ = memory.write_ptr_at(w(1), 0);
                    0x8007_0490
                }
            }
        }
        // GetAppContainerNamedObjectPath(token, package SID, length,
        // buffer, &length): BOOL. Where the package's named objects are
        // (`AppContainerNamedObjects\<SID>`): the given SID's, else the
        // token's (NULL: the caller's) AppContainer's.
        "GetAppContainerNamedObjectPath" => {
            let package = match read_sid(memory, w(1)) {
                Some(package) => Some(package),
                None => {
                    let token = if args[0] == 0 { Some(token(ctx)) } else { token_of(ctx, args[0]) };
                    token.and_then(|t| t.limits.app_container.map(|ac| ac.package))
                }
            };
            let Some(package) = package else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            let path = super::app_container::named_object_path(&package);
            let units: Vec<u16> = path.encode_utf16().collect();
            let needed = units.len() as u32 + 1;
            if w(4) != 0 {
                let _ = memory.write_u32_at(w(4), needed);
            }
            if w(3) == 0 || args[2] < needed {
                return Some(ApiOutcome::new(fail(ctx, INSUFFICIENT_BUFFER), count));
            }
            unicode::write_wide_at(memory, w(3), &units, true);
            1
        }
        // KERNELBASE's AppContainerRegisterSid(sid, moniker, display name)
        // and AppContainerUnregisterSid(sid): Chromium's sandbox makes its
        // AppContainer profiles with them.
        "AppContainerRegisterSid" => match read_sid(memory, w(0)) {
            Some(package) => {
                let moniker = read_text(memory, w(1), true);
                super::app_container::register(&package, &moniker);
                // Windows makes its profile folder too (#396).
                if !moniker.is_empty() {
                    super::app_container::create_profile(&token(ctx), &moniker);
                }
                0
            }
            None => E_INVALIDARG,
        },
        "AppContainerUnregisterSid" => {
            if let Some(package) = read_sid(memory, w(0)) {
                super::app_container::unregister(&package);
            }
            0
        }
        // AppContainerLookupMoniker(sid, &moniker): its name, to free
        // with AppContainerFreeMemory; HRESULT_FROM_WIN32(ERROR_NOT_FOUND).
        "AppContainerLookupMoniker" => match read_sid(memory, w(0)).and_then(|package| super::app_container::moniker(&package)) {
            Some(moniker) if w(1) != 0 => {
                let units: Vec<u8> = moniker.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                let at = alloc(ctx, units.len() as u32);
                let _ = memory.write_bytes(at, &units);
                let _ = memory.write_ptr_at(w(1), u64::from(at));
                0
            }
            Some(_) => E_INVALIDARG,
            None => 0x8007_0490,
        },
        "AppContainerFreeMemory" => {
            ctx.shared.borrow_mut().heap.free(args[0]);
            1
        }
        // DeriveCapabilitySidsFromName(name, &group SIDs, &count, &SIDs,
        // &count): one of each, LocalFree'd (each SID and both arrays).
        "DeriveCapabilitySidsFromName" => {
            let name = read_text(memory, w(0), true);
            if name.is_empty() || (1..5).any(|i| w(i) == 0) {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            }
            let (capability, group) = sid::capability(&name);
            if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
                eprintln!("[access] capability {name}: {capability}");
            }
            for (list, count_at, sid) in [(w(1), w(2), group), (w(3), w(4), capability)] {
                let array = alloc(ctx, ptr);
                write_new_sid(ctx, memory, array, &sid);
                let _ = memory.write_ptr_at(list, u64::from(array));
                let _ = memory.write_u32_at(count_at, 1);
            }
            1
        }
        // NTDLL's RtlDeriveCapabilitySidsFromName(&UNICODE_STRING name,
        // group SID, capability SID): both written into the caller's
        // buffers (SECURITY_MAX_SID_SIZE each). Chromium's Sid::FromNamedCapability.
        "RtlDeriveCapabilitySidsFromName" => {
            // (The UNICODE_STRING, its buffer and the outs whole, #2028.)
            let length = memory.read_u16_at(w(0)).unwrap_or(0);
            let buffer = memory.read_ptr_at(w(0) + u64::from(ptr)).unwrap_or(0);
            let units: Vec<u16> = memory.read_bytes_at(buffer, length as usize).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let name = String::from_utf16_lossy(&units);
            if w(0) == 0 || name.is_empty() || w(1) == 0 || w(2) == 0 {
                return Some(ApiOutcome::new(0xC000_000D, count)); // STATUS_INVALID_PARAMETER
            }
            let (capability, group) = sid::capability(&name);
            if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
                eprintln!("[access] capability {name}: {capability}");
            }
            let _ = memory.write_bytes_at(w(1), &group.to_bytes());
            let _ = memory.write_bytes_at(w(2), &capability.to_bytes());
            0
        }
        // KERNELBASE's CreateAppContainerToken(token or NULL for the
        // process's, &SECURITY_CAPABILITIES, &new token): BOOL. Chromium's
        // AccessToken::CreateAppContainer makes the CDM's token so.
        "CreateAppContainerToken" => {
            let existing = if args[0] == 0 { Some(token(ctx)) } else { token_of(ctx, args[0]) };
            // (The SECURITY_CAPABILITIES, its SIDs and their list whole,
            // #2028.)
            let (caps, ptr) = (w(1), u64::from(ptr));
            let package = if caps == 0 { None } else { memory.read_ptr_at(caps).and_then(|at| read_sid(memory, at)) };
            let (Some(existing), Some(package)) = (existing, package) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            let list = memory.read_ptr_at(caps + ptr).unwrap_or(0);
            let listed = memory.read_u32_at(caps + 2 * ptr).unwrap_or(0).min(64);
            let mut capabilities: Vec<Sid> = (0..u64::from(listed))
                .filter_map(|i| {
                    let at = memory.read_ptr_at(list + i * 2 * ptr)?;
                    read_sid(memory, at)
                })
                .collect();
            // The capability that opts out of ALL APPLICATION PACKAGES:
            // a less privileged AppContainer.
            let opt_out = sid::capability(LPAC_CAPABILITY).0;
            let lpac = capabilities.contains(&opt_out);
            capabilities.retain(|sid| *sid != opt_out);
            let lowbox = existing.lowbox(super::token::AppContainer { package, capabilities, lpac });
            let Some(handle) = super::handles::new_handle(ctx, lowbox) else {
                return Some(ApiOutcome::new(fail(ctx, NO_SYSTEM_RESOURCES), count));
            };
            let _ = memory.write_ptr_at(w(2), u64::from(handle));
            1
        }
        // NtCreateLowBoxToken(&token, existing, access, attributes,
        // package SID, capability count, capabilities (SID_AND_ATTRIBUTES),
        // handle count, handles): the token as an AppContainer's.
        "NtCreateLowBoxToken" => {
            let (Some(existing), Some(package)) = (token_of(ctx, args[1]), read_sid(memory, w(4))) else {
                return Some(ApiOutcome::new(0xC000_000D, count)); // STATUS_INVALID_PARAMETER
            };
            let capabilities = (0..u64::from(args[5].min(64)))
                .filter_map(|i| {
                    let at = memory.read_ptr_at(w(6) + i * 2 * u64::from(ptr))?;
                    read_sid(memory, at)
                })
                .collect();
            let lowbox = existing.lowbox(super::token::AppContainer { package, capabilities, lpac: false });
            let Some(handle) = super::handles::new_handle(ctx, lowbox) else {
                return Some(ApiOutcome::new(0xC000_009A, count)); // STATUS_INSUFFICIENT_RESOURCES
            };
            let _ = memory.write_ptr_at(w(0), u64::from(handle));
            0
        }
        "EqualSid" => u32::from(matches!((read_sid(memory, w(0)), read_sid(memory, w(1))), (Some(a), Some(b)) if a == b)),
        // Pointers into the SID itself.
        // (Any index, as the arithmetic gives it: VS Code asks with one
        // that overflowed, which ended an unoptimised OTW, #2307.)
        "GetSidSubAuthority" => args[0].wrapping_add(8).wrapping_add(args[1].wrapping_mul(4)),
        "GetSidSubAuthorityCount" => args[0] + 1,
        "GetSidIdentifierAuthority" => args[0] + 2,
        // CreateWellKnownSid(type, domain, sid, &size): the WELL_KNOWN_SID_TYPEs
        // programs use.
        "CreateWellKnownSid" => {
            let Some(text) = well_known_sid(args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            let bytes = Sid::parse(text).expect("well-known SIDs parse").to_bytes();
            let capacity = memory.read_u32_at(w(3)).unwrap_or(0);
            let _ = memory.write_u32_at(w(3), bytes.len() as u32);
            if w(2) == 0 || (capacity as usize) < bytes.len() {
                fail(ctx, INSUFFICIENT_BUFFER)
            } else {
                let _ = memory.write_bytes_at(w(2), &bytes);
                1
            }
        }
        // IsWellKnownSid(sid, type): whether it is that type's SID (#1926:
        // Git's safe.directory check takes a folder owned by
        // Administrators as an elevated administrator's own).
        "IsWellKnownSid" => {
            let wanted = well_known_sid(args[1]).and_then(Sid::parse);
            u32::from(wanted.is_some() && read_sid(memory, w(0)) == wanted)
        }
        // ConvertSidToStringSid(sid, &string): LocalAlloc'd text.
        "ConvertSidToStringSidA" | "ConvertSidToStringSidW" => {
            let Some(sid) = read_sid(memory, w(0)) else {
                return Some(ApiOutcome::new(fail(ctx, 1337), count)); // ERROR_INVALID_SID
            };
            let text = sid.to_string();
            let block = alloc(ctx, (text.len() as u32 + 1) * if wide { 2 } else { 1 });
            write_text(memory, block, &text, wide);
            let _ = memory.write_ptr_at(w(1), u64::from(block));
            1
        }
        "ConvertStringSidToSidA" | "ConvertStringSidToSidW" => {
            // (Or SDDL's two letters for one, `sddl1913.c`: Chromium
            // denies "WD", everyone, the running of its temporary files,
            // and ends where that is no SID, #2801.)
            let text = read_text(memory, w(0), wide);
            let Some(sid) = descriptor::sddl_sid(&text) else {
                return Some(ApiOutcome::new(fail(ctx, 1337), count));
            };
            let bytes = sid.to_bytes();
            let block = alloc(ctx, bytes.len() as u32);
            let _ = memory.write_bytes(block, &bytes);
            let _ = memory.write_ptr_at(w(1), u64::from(block));
            1
        }
        // (descriptor, &owner or &group, &defaulted)
        "GetSecurityDescriptorOwner" | "GetSecurityDescriptorGroup" => {
            let Some(parts) = descriptor_parts(ctx, memory, w(0)) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_SECURITY_DESCR), count));
            };
            let (sid, defaulted) = if name.ends_with("Owner") {
                (parts.owner, parts.control & descriptor::SE_OWNER_DEFAULTED != 0)
            } else {
                (parts.group, parts.control & descriptor::SE_GROUP_DEFAULTED != 0)
            };
            let _ = memory.write_ptr_at(w(1), sid);
            if w(2) != 0 {
                let _ = memory.write_u32_at(w(2), defaulted as u32);
            }
            1
        }
        // (descriptor, &present, &acl, &defaulted)
        // AccessCheck(descriptor, client token, desired access,
        // &GENERIC_MAPPING, privilege set, &its length, &granted, &status):
        // TRUE with the verdict in *status (FALSE: ERROR_ACCESS_DENIED),
        // FALSE when the call itself is wrong. LibreOffice asks it whether
        // it may write to its folders and files as it starts (#482).
        // (descriptor, client token, desired access, &GENERIC_MAPPING,
        // privilege set, &its length, &granted, &verdict): NtAccessCheck
        // with its statuses as errors (`ntaccess`, #2335).
        "AccessCheck" => {
            let whole: Vec<u64> = (0..8).map(w).collect();
            match ntaccess::win32(ctx, memory, &whole) {
                Ok(()) => 1,
                Err(code) => fail(ctx, code),
            }
        }
        // MapGenericMask(&mask, &GENERIC_MAPPING), no result: each generic
        // bit set becomes its rights and is cleared, every other bit
        // stays, the reserved and MAXIMUM_ALLOWED ones too (#1885,
        // tbird1885.c: 0xFFFFFFFF became 0x0FFFFFFF). Thunderbird imports it.
        "MapGenericMask" => {
            if let (Some(mask), Some(words)) = (memory.read_u32_at(w(0)), memory.read_bytes_at(w(1), 16)) {
                let word = |i: usize| u32::from_le_bytes([words[i * 4], words[i * 4 + 1], words[i * 4 + 2], words[i * 4 + 3]]);
                let mapping = super::object_acl::Mapping { read: word(0), write: word(1), execute: word(2), all: word(3) };
                let _ = memory.write_u32_at(w(0), mapping.map(mask));
            }
            0
        }
        "CreatePrivateObjectSecurity"
        | "CreatePrivateObjectSecurityEx"
        | "CreatePrivateObjectSecurityWithMultipleInheritance"
        | "SetPrivateObjectSecurity"
        | "SetPrivateObjectSecurityEx"
        | "GetPrivateObjectSecurity"
        | "DestroyPrivateObjectSecurity"
        | "ConvertToAutoInheritPrivateObjectSecurity" => match private_object(ctx, memory, name, args) {
            Ok(()) => {
                set_error(ctx, 0);
                1
            }
            Err(code) => fail(ctx, code),
        },
        "GetSecurityDescriptorDacl" | "GetSecurityDescriptorSacl" => {
            let Some(parts) = descriptor_parts(ctx, memory, w(0)) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_SECURITY_DESCR), count));
            };
            let (present, defaulted, acl) = if name.ends_with("Dacl") {
                (descriptor::SE_DACL_PRESENT, descriptor::SE_DACL_DEFAULTED, parts.dacl)
            } else {
                (descriptor::SE_SACL_PRESENT, descriptor::SE_SACL_DEFAULTED, parts.sacl)
            };
            let is_present = parts.control & present != 0;
            let _ = memory.write_u32_at(w(1), is_present as u32);
            // The other two are left alone when there is no list.
            if is_present {
                let _ = memory.write_ptr_at(w(2), acl);
                if w(3) != 0 {
                    let _ = memory.write_u32_at(w(3), (parts.control & defaulted != 0) as u32);
                }
            }
            1
        }
        "GetSecurityDescriptorLength" => match descriptor_parts(ctx, memory, w(0)) {
            Some(parts) => {
                // (Its parts at their whole addresses, #2028.)
                let mut sid_length = |at: u64| memory.read_bytes_at(at + 1, 1).map_or(0, |n| Sid::length(n[0] as usize) as u32);
                let [owner, group] = [parts.owner, parts.group].map(|at| if at == 0 { 0 } else { sid_length(at) });
                // (An ACL's AclSize, of one that is there.)
                let mut acl_size = |at: u64, present: u16| {
                    if at == 0 || parts.control & present == 0 {
                        return 0;
                    }
                    memory.read_bytes_at(at + 2, 2).map_or(0, |b| u32::from(u16::from_le_bytes([b[0], b[1]])))
                };
                let sacl = acl_size(parts.sacl, descriptor::SE_SACL_PRESENT);
                let dacl = acl_size(parts.dacl, descriptor::SE_DACL_PRESENT);
                descriptor::length(parts.control, crate::win32::ptr_size(ctx), [owner, group, sacl, dacl])
            }
            None => 0,
        },
        // BuildExplicitAccessWithName(&EXPLICIT_ACCESS, trustee name,
        // permissions, mode, inheritance): a trustee by name
        // (TRUSTEE_IS_NAME, of unknown type), not one of several.
        "BuildExplicitAccessWithNameW" | "BuildExplicitAccessWithNameA" => {
            for (offset, value) in [(0, args[2]), (4, args[3]), (8, args[4])] {
                let _ = memory.write_u32_at(w(0) + offset, value);
            }
            // (The TRUSTEE after three DWORDs, aligned.)
            build_trustee(memory, w(0) + if ptr == 8 { 16 } else { 12 }, ptr, 1, w(1));
            0
        }
        // BuildTrusteeWithName(&TRUSTEE, name).
        "BuildTrusteeWithNameW" | "BuildTrusteeWithNameA" => {
            build_trustee(memory, w(0), ptr, 1, w(1));
            0
        }
        // The security of files and other named objects: what Windows
        // would show for a file, folder or key (its DACL with what is
        // handed down to it, its owner, its label, #452); for a kernel
        // object the DACL kept for it.
        // (name, object type, information, &owner, &group, &DACL, &SACL,
        // &descriptor): the error is the value.
        "GetNamedSecurityInfoW" | "GetNamedSecurityInfoA" => {
            // (The name whole: a 64-bit program's may be above 4 GiB, #2007.)
            let text = read_text(memory, crate::win32::x64::whole_arg(ctx, args, 0), wide);
            if args[1] == SE_FILE_OBJECT && file_missing(ctx, &text) {
                return Some(ApiOutcome::new(2, count)); // ERROR_FILE_NOT_FOUND
            }
            let object = named_object(ctx, &text, args[1]);
            // (The outs whole, #2007.)
            let out = [3, 4, 5, 6, 7].map(|i| crate::win32::x64::whole_arg(ctx, args, i));
            crate::win32::nt::security_info(ctx, memory, object.as_ref(), args[2], out)
        }
        // (name or handle, object type, information, owner, group, DACL,
        // SACL): the owner, DACL and label are kept on the object
        // (`set_security`, #421, #452); the group and an audit SACL are
        // not. The error is the value.
        "SetNamedSecurityInfoW" | "SetNamedSecurityInfoA" => {
            let text = read_text(memory, w(0), wide);
            let object = named_object(ctx, &text, args[1]);
            set_security(ctx, memory, object, args[2], [w(3), w(5), w(6)], None)
        }
        "SetSecurityInfo" => {
            let object = handle_object(ctx, args[0], args[1]);
            set_security(ctx, memory, object, args[2], [w(3), w(5), w(6)], None)
        }
        // (name, information, descriptor): TRUE, or FALSE and the error.
        "SetFileSecurityW" | "SetFileSecurityA" => {
            let text = read_text(memory, w(0), wide);
            let object = named_object(ctx, &text, SE_FILE_OBJECT);
            match set_from_descriptor(ctx, memory, object, args[1], w(2)) {
                0 => 1,
                code => fail(ctx, code),
            }
        }
        // (descriptor, revision, information, &string, &length): the
        // parts asked for as SDDL, in a LocalAlloc'd string (icacls-like
        // programs print a file's descriptor so, #452).
        "ConvertSecurityDescriptorToStringSecurityDescriptorW" | "ConvertSecurityDescriptorToStringSecurityDescriptorA" => {
            let wide = name.ends_with('W');
            let Some(text) = copy_descriptor(ctx, memory, w(0)).and_then(|bytes| descriptor::to_sddl(&bytes, args[2])) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_SECURITY_DESCR), count));
            };
            let units = text.chars().count() as u32 + 1;
            let block = alloc(ctx, if wide { units * 2 } else { units });
            write_text(memory, block, &text, wide);
            let _ = memory.write_ptr_at(w(3), u64::from(block));
            if w(4) != 0 {
                let _ = memory.write_u32_at(w(4), units);
            }
            1
        }
        // (string, revision, &descriptor, &size): the ANSI one (the wide
        // one is `modern`'s).
        "ConvertStringSecurityDescriptorToSecurityDescriptorA" => {
            let text = read_text(memory, w(0), false);
            let Some(bytes) = descriptor::from_sddl(&text) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_ACL), count));
            };
            let block = alloc(ctx, bytes.len() as u32);
            let _ = memory.write_bytes(block, &bytes);
            let _ = memory.write_ptr_at(w(2), u64::from(block));
            if w(3) != 0 {
                let _ = memory.write_u32_at(w(3), bytes.len() as u32);
            }
            1
        }
        // (name, information, descriptor buffer, its length, &needed):
        // the self-relative descriptor GetNamedSecurityInfo would give;
        // too small a buffer, ERROR_INSUFFICIENT_BUFFER and the size.
        "GetFileSecurityW" | "GetFileSecurityA" => {
            let text = read_text(memory, w(0), wide);
            if file_missing(ctx, &text) {
                return Some(ApiOutcome::new(fail(ctx, 2), count));
            }
            let object = named_object(ctx, &text, SE_FILE_OBJECT);
            let bytes = shown_descriptor(ctx, object.as_ref(), args[1]);
            let _ = memory.write_u32_at(w(4), bytes.len() as u32);
            if args[3] < bytes.len() as u32 || w(2) == 0 {
                return Some(ApiOutcome::new(fail(ctx, 122), count));
            }
            let _ = memory.write_bytes_at(w(2), &bytes);
            1
        }
        // (count, EXPLICIT_ACCESS entries, old ACL, &new ACL): the error
        // is the value. The new ACL is LocalAlloc'd, for the program to free.
        // (ACL, &TRUSTEE, &mask): the error is the value.
        "GetEffectiveRightsFromAclW" | "GetEffectiveRightsFromAclA" => effective::effective_rights(ctx, memory, args, wide),
        "SetEntriesInAclW" | "SetEntriesInAclA" => match set_entries_in_acl(ctx, memory, args, wide) {
            Ok(acl) => {
                let _ = memory.write_ptr_at(w(3), u64::from(acl));
                0
            }
            Err(code) => code,
        },
        // A self-relative descriptor of trustees and entries (#1884).
        "BuildSecurityDescriptorW" | "BuildSecurityDescriptorA" => build_sd::build_security_descriptor(ctx, memory, args, wide),
        // (token, flags, disable count, SID_AND_ATTRIBUTES, delete count,
        // privileges, restrict count, SID_AND_ATTRIBUTES, &new token): a
        // new primary token the access checks hold to what was taken away
        // (`Token::restricted`).
        "CreateRestrictedToken" => {
            let Some(token) = token_of(ctx, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            // DISABLE_MAX_PRIVILEGE, SANDBOX_INERT, LUA_TOKEN, WRITE_RESTRICTED.
            if args[1] & !0xF != 0 || w(8) == 0 {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            }
            // (The SID_AND_ATTRIBUTES lists and their SIDs whole, #2028.)
            let mut sids = |count: u32, at: u64| -> Option<Vec<Sid>> {
                (0..u64::from(count.min(256)))
                    .map(|index| {
                        let sid_at = memory.read_ptr_at(at + index * 2 * u64::from(ptr))?;
                        read_sid(memory, sid_at)
                    })
                    .collect()
            };
            let (Some(deny_only), Some(restricting)) = (sids(args[2], w(3)), sids(args[6], w(7))) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            let new = token.restricted(&deny_only, args[1] & 1 != 0 || args[4] != 0, &restricting);
            let Some(handle) = super::handles::new_handle(ctx, new) else {
                return Some(ApiOutcome::new(fail(ctx, NO_SYSTEM_RESOURCES), count));
            };
            let _ = memory.write_ptr_at(w(8), u64::from(handle));
            1
        }
        // DuplicateToken(token, level, &new) and DuplicateTokenEx(token,
        // access, attributes, level, type, &new): a new token, the same as
        // the old, primary (type 1) or impersonating at the level asked.
        "DuplicateToken" | "DuplicateTokenEx" => {
            let (out, level, primary) = if name == "DuplicateToken" { (w(2), args[1], false) } else { (w(5), args[3], args[4] == 1) };
            let Some(mut token) = token_of(ctx, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            if out == 0 {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            }
            token.limits.impersonation = (!primary).then_some(level);
            // DuplicateToken's handle may impersonate and query;
            // DuplicateTokenEx's has what was asked, the source's when
            // that is nothing (`tokaccess`, #2335, #2371).
            let granted = if name == "DuplicateToken" {
                super::tokaccess::TOKEN_IMPERSONATE | super::tokaccess::TOKEN_QUERY
            } else {
                let source = super::tokaccess::granted(ctx, args[0]).unwrap_or(super::tokaccess::TOKEN_ALL_ACCESS);
                match super::tokaccess::on_duplicate(source, args[1]) {
                    Ok(granted) => granted,
                    Err(error) => return Some(ApiOutcome::new(fail(ctx, error), count)),
                }
            };
            let Some(handle) = super::handles::new_handle(ctx, token) else {
                return Some(ApiOutcome::new(fail(ctx, NO_SYSTEM_RESOURCES), count));
            };
            super::tokaccess::keep(ctx, handle, granted);
            let _ = memory.write_ptr_at(out, u64::from(handle));
            1
        }
        // GetUserProfileDirectory(token, buffer, &size in characters): the
        // token's user's profile folder (C:\Users\<name>); the A one's in
        // the code page, a character it lacks as its best fit ("Łukasz"
        // as "Lukasz" in 1252), as Windows converts it (#716).
        "GetUserProfileDirectoryW" | "GetUserProfileDirectoryA" => {
            if w(2) == 0 {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            }
            let Some(token) = token_of(ctx, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            let profile = super::profile::Folders::of(&token).profile;
            let units: Vec<u16> = profile.encode_utf16().collect();
            let ansi = if wide { Vec::new() } else { crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, &units) };
            let needed = if wide { units.len() } else { ansi.len() } as u32 + 1;
            let room = memory.read_u32_at(w(2)).unwrap_or(0);
            let _ = memory.write_u32_at(w(2), needed);
            if w(1) == 0 || room < needed {
                return Some(ApiOutcome::new(fail(ctx, INSUFFICIENT_BUFFER), count));
            }
            let bytes: Vec<u8> = if wide {
                units.iter().chain([&0]).flat_map(|u| u.to_le_bytes()).collect()
            } else {
                ansi.into_iter().chain([0]).collect()
            };
            let _ = memory.write_bytes_at(w(1), &bytes);
            1
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

/// A WELL_KNOWN_SID_TYPE (winnt.h) that needs no domain: its SID.
fn well_known_sid(kind: u32) -> Option<&'static str> {
    Some(match kind {
        0 => sid::NULL,
        1 => sid::EVERYONE,
        2 => "S-1-2-0",           // WinLocalSid
        3 => "S-1-3-0",           // WinCreatorOwnerSid
        4 => "S-1-3-1",           // WinCreatorGroupSid
        7 => "S-1-5",             // WinNtAuthoritySid
        9 => "S-1-5-2",           // WinNetworkSid
        10 => "S-1-5-3",          // WinBatchSid
        11 => sid::INTERACTIVE,   // WinInteractiveSid
        12 => "S-1-5-6",          // WinServiceSid
        13 => "S-1-5-7",          // WinAnonymousSid
        17 => sid::AUTHENTICATED_USERS,
        18 => sid::RESTRICTED,    // WinRestrictedCodeSid
        22 => sid::LOCAL_SYSTEM,
        23 => "S-1-5-19",         // WinLocalServiceSid
        24 => "S-1-5-20",         // WinNetworkServiceSid
        25 => "S-1-5-32",         // WinBuiltinDomainSid
        26 => sid::ADMINISTRATORS,
        27 => sid::USERS,
        28 => "S-1-5-32-546",     // WinBuiltinGuestsSid
        65 => sid::UNTRUSTED_INTEGRITY,
        66 => sid::LOW_INTEGRITY,
        67 => sid::MEDIUM_INTEGRITY,
        68 => sid::HIGH_INTEGRITY,
        69 => sid::SYSTEM_INTEGRITY,
        84 => "S-1-15-2-1",       // WinBuiltinAnyPackageSid
        _ => return None,
    })
}
