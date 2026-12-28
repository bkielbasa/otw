//! NTDLL's run-time library functions the MSYS2 and Cygwin runtime
//! (msys-2.0.dll) calls as it starts (#1894): counted strings (upper
//! and lower case, copies, appends, prefixes), SIDs, ACLs and security
//! descriptors, and NtSetInformationToken. The layouts and results are
//! the Windows Driver Kit's (UNICODE_STRING, SID, ACL, ACE_HEADER,
//! SECURITY_DESCRIPTOR); what ADVAPI32 does too goes to its function
//! (a BOOLEAN written where it writes a BOOL).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::rtl::{read_counted, unicode_string, write_counted};
use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const STATUS_SUCCESS: u32 = 0;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_NO_MEMORY: u32 = 0xC000_0017;
const STATUS_BUFFER_TOO_SMALL: u32 = 0xC000_0023;
const STATUS_INVALID_SID: u32 = 0xC000_0078;
const STATUS_INVALID_ACL: u32 = 0xC000_0077;
const STATUS_ALLOTTED_SPACE_EXCEEDED: u32 = 0xC000_0099;
const STATUS_INVALID_SECURITY_DESCR: u32 = 0xC000_0079;

/// ACE types.
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
const ACCESS_DENIED_ACE_TYPE: u8 = 1;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RtlUpcaseUnicodeChar" | "RtlLengthSid" | "RtlSubAuthorityCountSid" | "RtlIdentifierAuthoritySid" => 1,
        name if critical_section(name).is_some() => if name == "RtlInitializeCriticalSectionAndSpinCount" { 2 } else { 1 },
        "RtlCopyUnicodeString" | "RtlAppendUnicodeToString" | "RtlAppendUnicodeStringToString" | "RtlCreateUnicodeStringFromAsciiz"
        | "RtlEqualSid" | "RtlEqualPrefixSid" | "RtlSubAuthoritySid" | "RtlCreateSecurityDescriptor" | "RtlFirstFreeAce" => 2,
        "RtlUpcaseUnicodeString" | "RtlDowncaseUnicodeString" | "RtlPrefixUnicodeString" | "RtlCopySid" | "RtlInitializeSid"
        | "RtlConvertSidToUnicodeString" | "RtlCreateAcl" | "RtlGetAce" | "RtlSetOwnerSecurityDescriptor"
        | "RtlSetGroupSecurityDescriptor" | "RtlGetOwnerSecurityDescriptor" | "RtlGetGroupSecurityDescriptor"
        | "RtlGetControlSecurityDescriptor" | "RtlSetControlSecurityDescriptor" | "NtSetSecurityObject" => 3,
        "NtQuerySecurityObject" => 5,
        "RtlSetDaclSecurityDescriptor" | "RtlGetDaclSecurityDescriptor" | "RtlAddAccessAllowedAce" | "NtSetInformationToken" => 4,
        "RtlAddAccessAllowedAceEx" | "RtlAddAccessDeniedAceEx" => 5,
        _ => return None,
    })
}

/// ADVAPI32's `name`: the one this layer serves itself (the descriptor
/// owner and group), else ADVAPI32's.
/// The arguments are the program's, whole (#1919): ADVAPI32's 32-bit
/// handlers find them so (`x64::with_whole`).
fn advapi(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u32 {
    if let Some(outcome) = super::call(ctx, memory, name, args) {
        return outcome.wide.map_or(outcome.value, |v| v as u32);
    }
    let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
    crate::win32::x64::with_whole(ctx, args, || {
        crate::win32::dispatch_with_memory(ctx, memory, "ADVAPI32.dll", &ImportName::ByName(name.into()), &narrow, 0).map_or(0, |o| o.value)
    })
}

/// ADVAPI32's Get/SetKernelObjectSecurity: the window stations' part
/// answers first (as an import of it is answered), then security::api.
fn kernel_security(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u32 {
    if let Some(outcome) = crate::win32::sandbox::call(ctx, memory, "ADVAPI32.dll", name, args) {
        return outcome.wide.map_or(outcome.value, |v| v as u32);
    }
    let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
    crate::win32::x64::with_whole(ctx, args, || crate::win32::nt6::win32(ctx, memory, "ADVAPI32.dll", name, &narrow))
}

/// The status of a failed Get/SetKernelObjectSecurity's error.
fn security_status(error: u32) -> u32 {
    match error {
        5 => 0xC000_0022,    // STATUS_ACCESS_DENIED
        87 => 0xC000_000D,   // STATUS_INVALID_PARAMETER
        122 => 0xC000_0023,  // STATUS_BUFFER_TOO_SMALL
        1338 => 0xC000_0079, // STATUS_INVALID_SECURITY_DESCR
        _ => 0xC000_0008,    // STATUS_INVALID_HANDLE
    }
}

fn simple_lower(unit: u16) -> u16 {
    let Some(c) = char::from_u32(unit as u32) else { return unit };
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) if (l as u32) < 0x10000 => l as u32 as u16,
        _ => unit,
    }
}

// Every address of the program's here is whole: the MSYS2 runtime's
// strings, SIDs, ACLs and descriptors are in its heap above 4 GiB (#1919).

fn write_units(memory: &mut dyn GuestMemory, va: u64, units: &[u16]) {
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    let _ = memory.write_bytes_at(va, &bytes);
}

/// `text` into the UNICODE_STRING at `target`: in a buffer allocated
/// from the process's heap (with a terminator, as Rtl allocates) or in
/// its own, if it holds it.
fn store(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: u64, text: &[u16], allocate: bool) -> u32 {
    let bytes = text.len() * 2;
    if bytes > 0xFFFE {
        return STATUS_INVALID_PARAMETER;
    }
    if allocate {
        let Some(block) = ctx.shared.borrow_mut().heap.alloc(bytes as u32 + 2) else {
            return STATUS_NO_MEMORY;
        };
        write_units(memory, u64::from(block), text);
        let _ = memory.write_bytes(block + bytes as u32, &[0, 0]);
        write_counted(memory, target, bytes as u16, bytes as u16 + 2, u64::from(block));
        return STATUS_SUCCESS;
    }
    let (_, maximum, buffer) = read_counted(memory, target);
    if (maximum as usize) < bytes {
        return STATUS_BUFFER_TOO_SMALL;
    }
    write_units(memory, buffer, text);
    write_counted(memory, target, bytes as u16, maximum, buffer);
    STATUS_SUCCESS
}

/// Append `more` to the UNICODE_STRING at `target`, in its buffer (a
/// terminator after it when there is room, as Windows writes one).
fn append(memory: &mut dyn GuestMemory, target: u64, more: &[u16]) -> u32 {
    let (length, maximum, buffer) = read_counted(memory, target);
    let total = length as usize + more.len() * 2;
    if total > maximum as usize {
        return STATUS_BUFFER_TOO_SMALL;
    }
    write_units(memory, buffer + u64::from(length), more);
    if total + 2 <= maximum as usize {
        let _ = memory.write_bytes_at(buffer + total as u64, &[0, 0]);
    }
    write_counted(memory, target, total as u16, maximum, buffer);
    STATUS_SUCCESS
}

/// The SID at `va`, whole (its bytes), when it is one.
pub(in crate::win32) fn sid_bytes(memory: &mut dyn GuestMemory, va: u64) -> Option<Vec<u8>> {
    let head = memory.read_bytes_at(va, 2)?;
    if head[0] != 1 || head[1] > 15 {
        return None;
    }
    memory.read_bytes_at(va, 8 + 4 * head[1] as usize)
}

/// The ACL at `va`: its size, its ACE count, and where its next ACE goes
/// (None: its ACEs overrun it).
fn acl_end(memory: &mut dyn GuestMemory, acl: u64) -> Option<(u16, u16, u64)> {
    let head = memory.read_bytes_at(acl, 8)?;
    let size = u16::from_le_bytes([head[2], head[3]]);
    let count = u16::from_le_bytes([head[4], head[5]]);
    let mut at = acl + 8;
    for _ in 0..count {
        let ace = memory.read_bytes_at(at, 4)?;
        let length = u16::from_le_bytes([ace[2], ace[3]]);
        if length < 4 {
            return None;
        }
        at += u64::from(length);
    }
    (at <= acl + u64::from(size)).then_some((size, count, at))
}

/// Add an ACE of `kind` (mask, SID) at the ACL's end.
pub(in crate::win32) fn add_ace(memory: &mut dyn GuestMemory, acl: u64, revision: u32, kind: u8, flags: u8, mask: u32, sid: u64) -> u32 {
    let Some(sid) = sid_bytes(memory, sid) else {
        return STATUS_INVALID_SID;
    };
    let Some((size, count, at)) = acl_end(memory, acl) else {
        return STATUS_INVALID_ACL;
    };
    let length = 8 + sid.len() as u64;
    if at + length > acl + u64::from(size) {
        return STATUS_ALLOTTED_SPACE_EXCEEDED;
    }
    let mut ace = vec![kind, flags];
    ace.extend_from_slice(&(length as u16).to_le_bytes());
    ace.extend_from_slice(&mask.to_le_bytes());
    ace.extend_from_slice(&sid);
    let _ = memory.write_bytes_at(at, &ace);
    let _ = memory.write_bytes_at(acl + 4, &(count + 1).to_le_bytes());
    // The ACL's revision is the highest of its ACEs' (ACL_REVISION 2,
    // ACL_REVISION_DS 4).
    let current = memory.read_bytes_at(acl, 1).map_or(2, |b| b[0]);
    if (revision as u8) > current {
        let _ = memory.write_bytes_at(acl, &[revision as u8]);
    }
    STATUS_SUCCESS
}

/// A scratch slot of 8 bytes in the process's heap.
fn slot(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let at = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
    let _ = memory.write_bytes(at, &[0; 8]);
    at
}

fn free(ctx: &ApiContext, at: u32) {
    ctx.shared.borrow_mut().heap.free(at);
}

/// NTDLL's critical section calls, which KERNEL32's are (the MSYS2
/// runtime calls RtlEnterCriticalSection itself, #1988; a 64-bit
/// program's contended section reaches them from OTW's own code).
fn critical_section(name: &str) -> Option<&'static str> {
    Some(match name {
        "RtlEnterCriticalSection" => "EnterCriticalSection",
        "RtlLeaveCriticalSection" => "LeaveCriticalSection",
        "RtlTryEnterCriticalSection" => "TryEnterCriticalSection",
        "RtlInitializeCriticalSection" => "InitializeCriticalSection",
        "RtlInitializeCriticalSectionAndSpinCount" => "InitializeCriticalSectionAndSpinCount",
        "RtlDeleteCriticalSection" => "DeleteCriticalSection",
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let value = |v: u64| Some(ApiOutcome::wide(v, count));
    let done = |status: u32| Some(ApiOutcome::wide(u64::from(status), count));
    if let Some(kernel) = critical_section(name) {
        let args: Vec<u32> = (0..count).map(p).collect();
        let mut outcome = crate::win32::sync::dispatch(ctx, memory, kernel, &args)?;
        // TryEnter's BOOLEAN as it is; the others an NTSTATUS, success.
        if kernel != "TryEnterCriticalSection" {
            outcome.value = 0;
        }
        outcome.wide = Some(u64::from(outcome.value));
        outcome.arg_count = count;
        return Some(outcome);
    }
    match name {
        // ── Counted strings ──
        "RtlUpcaseUnicodeChar" => value(u64::from(crate::win32::modern::simple_upper(p(0) as u16))),
        // (destination, source, allocate).
        "RtlUpcaseUnicodeString" | "RtlDowncaseUnicodeString" => {
            let text: Vec<u16> = unicode_string(memory, arg(1))
                .into_iter()
                .map(if name == "RtlUpcaseUnicodeString" { crate::win32::modern::simple_upper } else { simple_lower })
                .collect();
            done(store(ctx, memory, arg(0), &text, p(2) & 0xFF != 0))
        }
        // (destination, source or NULL): as much as fits.
        "RtlCopyUnicodeString" => {
            let (_, maximum, buffer) = read_counted(memory, arg(0));
            let mut text = if arg(1) == 0 { Vec::new() } else { unicode_string(memory, arg(1)) };
            text.truncate(maximum as usize / 2);
            write_units(memory, buffer, &text);
            let bytes = text.len() * 2;
            if bytes + 2 <= maximum as usize {
                let _ = memory.write_bytes_at(buffer + bytes as u64, &[0, 0]);
            }
            write_counted(memory, arg(0), bytes as u16, maximum, buffer);
            value(0)
        }
        // (destination, terminated text or NULL).
        "RtlAppendUnicodeToString" => {
            let more = if arg(1) == 0 { Vec::new() } else { crate::win32::unicode::read_wstr_at(memory, arg(1)) };
            done(append(memory, arg(0), &more))
        }
        "RtlAppendUnicodeStringToString" => {
            let more = unicode_string(memory, arg(1));
            done(append(memory, arg(0), &more))
        }
        // (prefix, string, case insensitive): a BOOLEAN.
        "RtlPrefixUnicodeString" => {
            let (prefix, text) = (unicode_string(memory, arg(0)), unicode_string(memory, arg(1)));
            let fold = |u: u16| if p(2) & 0xFF != 0 { crate::win32::modern::simple_upper(u) } else { u };
            let starts = prefix.len() <= text.len() && prefix.iter().zip(&text).all(|(a, b)| fold(*a) == fold(*b));
            value(u64::from(starts))
        }
        // (&string, ANSI text): a BOOLEAN; the buffer from the heap.
        "RtlCreateUnicodeStringFromAsciiz" => {
            let mut bytes = Vec::new();
            let mut at = arg(1);
            while let Some(b) = memory.read_bytes_at(at, 1).map(|b| b[0]).filter(|&b| b != 0) {
                bytes.push(b);
                at += 1;
                if bytes.len() > 0x7FFE {
                    break;
                }
            }
            let text = crate::win32::unicode::ansi_to_wide(&bytes);
            value(u64::from(store(ctx, memory, arg(0), &text, true) == STATUS_SUCCESS))
        }
        // ── SIDs ──
        "RtlLengthSid" => value(memory.read_bytes_at(arg(0) + 1, 1).map_or(0, |b| 8 + 4 * u64::from(b[0]))),
        // (sid, index): where its sub-authority is.
        "RtlSubAuthoritySid" => value(arg(0) + 8 + 4 * u64::from(p(1))),
        "RtlSubAuthorityCountSid" => value(arg(0) + 1),
        "RtlIdentifierAuthoritySid" => value(arg(0) + 2),
        // (length, destination, source).
        "RtlCopySid" => {
            let Some(sid) = sid_bytes(memory, arg(2)) else {
                return done(STATUS_INVALID_SID);
            };
            if sid.len() > p(0) as usize {
                return done(STATUS_BUFFER_TOO_SMALL);
            }
            let _ = memory.write_bytes_at(arg(1), &sid);
            done(STATUS_SUCCESS)
        }
        // (a, b): BOOLEANs. A prefix: all but the last sub-authority.
        "RtlEqualSid" | "RtlEqualPrefixSid" => {
            let (Some(x), Some(y)) = (sid_bytes(memory, arg(0)), sid_bytes(memory, arg(1))) else {
                return value(0);
            };
            let equal = if name == "RtlEqualSid" {
                x == y
            } else {
                x[1] == y[1] && x[1] > 0 && x[2..8] == y[2..8] && x[8..x.len() - 4] == y[8..y.len() - 4]
            };
            value(u64::from(equal))
        }
        // (sid, &authority (6 bytes), sub-authority count).
        "RtlInitializeSid" => {
            if p(2) > 15 {
                return done(STATUS_INVALID_PARAMETER);
            }
            let authority = memory.read_bytes_at(arg(1), 6).unwrap_or_else(|| vec![0; 6]);
            let mut head = vec![1, p(2) as u8];
            head.extend_from_slice(&authority);
            let _ = memory.write_bytes_at(arg(0), &head);
            done(STATUS_SUCCESS)
        }
        // (&string, sid, allocate): "S-1-5-…".
        "RtlConvertSidToUnicodeString" => {
            let Some(sid) = sid_bytes(memory, arg(1)).and_then(|b| crate::win32::security::sid::Sid::from_bytes(&b)) else {
                return done(STATUS_INVALID_SID);
            };
            let text: Vec<u16> = sid.to_string().encode_utf16().collect();
            done(store(ctx, memory, arg(0), &text, p(2) & 0xFF != 0))
        }
        // ── ACLs ──
        // (acl, length, revision).
        "RtlCreateAcl" => {
            if p(1) < 8 || p(1) > 0xFFFF || !(2..=4).contains(&p(2)) {
                return done(if p(1) < 8 { STATUS_BUFFER_TOO_SMALL } else { STATUS_INVALID_PARAMETER });
            }
            let mut head = vec![p(2) as u8, 0];
            head.extend_from_slice(&(p(1) as u16 & !3).to_le_bytes());
            head.extend_from_slice(&[0, 0, 0, 0]);
            let _ = memory.write_bytes_at(arg(0), &head);
            done(STATUS_SUCCESS)
        }
        // (acl, revision, mask, sid) and the Ex forms (acl, revision,
        // flags, mask, sid).
        "RtlAddAccessAllowedAce" => done(add_ace(memory, arg(0), p(1), ACCESS_ALLOWED_ACE_TYPE, 0, p(2), arg(3))),
        "RtlAddAccessAllowedAceEx" => done(add_ace(memory, arg(0), p(1), ACCESS_ALLOWED_ACE_TYPE, p(2) as u8, p(3), arg(4))),
        "RtlAddAccessDeniedAceEx" => done(add_ace(memory, arg(0), p(1), ACCESS_DENIED_ACE_TYPE, p(2) as u8, p(3), arg(4))),
        // (acl, index, &ace).
        "RtlGetAce" => {
            let Some(head) = memory.read_bytes_at(arg(0), 8) else {
                return done(STATUS_INVALID_PARAMETER);
            };
            let aces = u16::from_le_bytes([head[4], head[5]]);
            if p(1) >= u32::from(aces) {
                return done(STATUS_INVALID_PARAMETER);
            }
            let mut at = arg(0) + 8;
            for _ in 0..p(1) {
                let length = memory.read_bytes_at(at + 2, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
                if length < 4 {
                    return done(STATUS_INVALID_ACL);
                }
                at += u64::from(length);
            }
            let _ = memory.write_ptr_at(arg(2), at);
            done(STATUS_SUCCESS)
        }
        // (acl, &first free byte): a BOOLEAN.
        "RtlFirstFreeAce" => match acl_end(memory, arg(0)) {
            Some((size, _, at)) => {
                let free = if at < arg(0) + u64::from(size) { at } else { 0 };
                let _ = memory.write_ptr_at(arg(1), free);
                value(1)
            }
            None => value(0),
        },
        // ── Security descriptors (ADVAPI32's work, NTSTATUS results) ──
        // (descriptor, revision).
        "RtlCreateSecurityDescriptor" => {
            if p(1) != 1 {
                return done(0xC000_0059); // STATUS_UNKNOWN_REVISION
            }
            let made = advapi(ctx, memory, "InitializeSecurityDescriptor", &[arg(0), arg(1)]) != 0;
            done(if made { STATUS_SUCCESS } else { STATUS_INVALID_SECURITY_DESCR })
        }
        // (descriptor, present, dacl, defaulted).
        "RtlSetDaclSecurityDescriptor" => {
            let set = advapi(ctx, memory, "SetSecurityDescriptorDacl", &[arg(0), arg(1) & 0xFF, arg(2), arg(3) & 0xFF]) != 0;
            done(if set { STATUS_SUCCESS } else { STATUS_INVALID_SECURITY_DESCR })
        }
        // (descriptor, sid, defaulted).
        "RtlSetOwnerSecurityDescriptor" | "RtlSetGroupSecurityDescriptor" => {
            let function = if name == "RtlSetOwnerSecurityDescriptor" { "SetSecurityDescriptorOwner" } else { "SetSecurityDescriptorGroup" };
            let set = advapi(ctx, memory, function, &[arg(0), arg(1), arg(2) & 0xFF]) != 0;
            done(if set { STATUS_SUCCESS } else { STATUS_INVALID_SECURITY_DESCR })
        }
        // (descriptor, &present, &dacl, &defaulted): BOOLEANs.
        "RtlGetDaclSecurityDescriptor" => {
            let (present, defaulted) = (slot(ctx, memory), slot(ctx, memory));
            let got = advapi(ctx, memory, "GetSecurityDescriptorDacl", &[arg(0), u64::from(present), arg(2), u64::from(defaulted)]) != 0;
            let (is_present, is_defaulted) = (memory.read_u32(present).unwrap_or(0), memory.read_u32(defaulted).unwrap_or(0));
            free(ctx, present);
            free(ctx, defaulted);
            if !got {
                return done(STATUS_INVALID_SECURITY_DESCR);
            }
            let _ = memory.write_bytes_at(arg(1), &[u8::from(is_present != 0)]);
            if is_present != 0 && arg(3) != 0 {
                let _ = memory.write_bytes_at(arg(3), &[u8::from(is_defaulted != 0)]);
            }
            done(STATUS_SUCCESS)
        }
        // (descriptor, &sid, &defaulted): a BOOLEAN.
        "RtlGetOwnerSecurityDescriptor" | "RtlGetGroupSecurityDescriptor" => {
            let function = if name == "RtlGetOwnerSecurityDescriptor" { "GetSecurityDescriptorOwner" } else { "GetSecurityDescriptorGroup" };
            let defaulted = slot(ctx, memory);
            let got = advapi(ctx, memory, function, &[arg(0), arg(1), u64::from(defaulted)]) != 0;
            let is_defaulted = memory.read_u32(defaulted).unwrap_or(0);
            free(ctx, defaulted);
            if !got {
                return done(STATUS_INVALID_SECURITY_DESCR);
            }
            let _ = memory.write_bytes_at(arg(2), &[u8::from(is_defaulted != 0)]);
            done(STATUS_SUCCESS)
        }
        // (descriptor, &control, &revision).
        "RtlGetControlSecurityDescriptor" => {
            let Some(head) = memory.read_bytes_at(arg(0), 4) else {
                return done(STATUS_INVALID_SECURITY_DESCR);
            };
            let _ = memory.write_bytes_at(arg(1), &head[2..4]);
            let _ = memory.write_u32_at(arg(2), u32::from(head[0]));
            done(if head[0] == 1 { STATUS_SUCCESS } else { 0xC000_0059 })
        }
        // (descriptor, bits of interest, their values): only the
        // inheritance and protection bits may be set so.
        "RtlSetControlSecurityDescriptor" => {
            const SETTABLE: u16 = 0x0100 | 0x0200 | 0x0400 | 0x0800 | 0x1000 | 0x2000 | 0x4000;
            let (mask, bits) = (p(1) as u16, p(2) as u16);
            if mask & !SETTABLE != 0 || bits & !SETTABLE != 0 {
                return done(STATUS_INVALID_PARAMETER);
            }
            let Some(head) = memory.read_bytes_at(arg(0), 4) else {
                return done(STATUS_INVALID_SECURITY_DESCR);
            };
            let control = (u16::from_le_bytes([head[2], head[3]]) & !mask) | (bits & mask);
            let _ = memory.write_bytes_at(arg(0) + 2, &control.to_le_bytes());
            done(STATUS_SUCCESS)
        }
        // ── Tokens ──
        // (token, class, information, length): SetTokenInformation.
        "NtSetInformationToken" => {
            if advapi(ctx, memory, "SetTokenInformation", &[arg(0), arg(1), arg(2), arg(3)]) != 0 {
                return done(STATUS_SUCCESS);
            }
            let error = ctx.shared.borrow().last_error;
            done(match error {
                5 | 1314 => 0xC000_0061, // STATUS_PRIVILEGE_NOT_HELD
                24 => 0xC000_0004,       // STATUS_INFO_LENGTH_MISMATCH
                87 => 0xC000_0003,       // STATUS_INVALID_INFO_CLASS
                _ => 0xC000_0008,        // STATUS_INVALID_HANDLE
            })
        }
        // ── Object security ──
        // (handle, what, descriptor): SetKernelObjectSecurity.
        "NtSetSecurityObject" => {
            if kernel_security(ctx, memory, "SetKernelObjectSecurity", &[arg(0), arg(1), arg(2)]) != 0 {
                return done(STATUS_SUCCESS);
            }
            done(security_status(ctx.shared.borrow().last_error))
        }
        // (handle, what, descriptor, length, &needed): GetKernelObjectSecurity.
        "NtQuerySecurityObject" => {
            if kernel_security(ctx, memory, "GetKernelObjectSecurity", &[arg(0), arg(1), arg(2), arg(3), arg(4)]) != 0 {
                return done(STATUS_SUCCESS);
            }
            done(security_status(ctx.shared.borrow().last_error))
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "rtl_native_tests.rs"]
mod tests;
