//! The run-time library's strings, SIDs, ACLs and descriptors as the
//! MSYS2 runtime calls them (#1894), for 32- and 64-bit processes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

fn process(ptr: u32) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = ptr == 8;
    ctx.shared.borrow_mut().needs_nt = true;
    (ctx, Sparse::new(ptr))
}

fn rtl(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    crate::win32::nt::call(ctx, memory, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap()
}

/// A UNICODE_STRING at `at` of `text`, its buffer (of `room` bytes) at `buffer`.
fn ustring(memory: &mut Sparse, at: u32, text: &str, buffer: u32, room: u16) {
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    memory.write_bytes(buffer, &units).unwrap();
    write_counted(memory, u64::from(at), units.len() as u16, room, u64::from(buffer));
}

fn text_of(memory: &mut Sparse, at: u32) -> String {
    String::from_utf16_lossy(&unicode_string(memory, u64::from(at)))
}

#[test]
fn counted_strings_change_case_copy_and_append() {
    for ptr in [4, 8] {
        let (ctx, mut memory) = process(ptr);
        assert_eq!(rtl(&ctx, &mut memory, "RtlUpcaseUnicodeChar", &[u64::from(b'a')]), u64::from(b'A'));
        assert_eq!(rtl(&ctx, &mut memory, "RtlUpcaseUnicodeChar", &[0xDF]), 0xDF, "ß stays");
        ustring(&mut memory, 0x100, "C:\\Git\\usr", 0x1000, 40);
        // Upper case into a buffer of its own, from the heap.
        assert_eq!(rtl(&ctx, &mut memory, "RtlUpcaseUnicodeString", &[0x200, 0x100, 1]), 0);
        assert_eq!(text_of(&mut memory, 0x200), "C:\\GIT\\USR");
        assert_eq!(rtl(&ctx, &mut memory, "RtlDowncaseUnicodeString", &[0x200, 0x100, 1]), 0);
        assert_eq!(text_of(&mut memory, 0x200), "c:\\git\\usr");
        // Into the destination's own buffer: too small.
        ustring(&mut memory, 0x300, "", 0x2000, 4);
        assert_eq!(rtl(&ctx, &mut memory, "RtlUpcaseUnicodeString", &[0x300, 0x100, 0]), 0xC000_0023);
        // A copy is cut to the room there is.
        assert_eq!(rtl(&ctx, &mut memory, "RtlCopyUnicodeString", &[0x300, 0x100]), 0);
        assert_eq!(text_of(&mut memory, 0x300), "C:");
        // Appends.
        ustring(&mut memory, 0x400, "/usr", 0x3000, 20);
        memory.write_bytes(0x3800, &crate::win32::nt6::testing::guest_string("W", "/bin")).unwrap();
        assert_eq!(rtl(&ctx, &mut memory, "RtlAppendUnicodeToString", &[0x400, 0x3800]), 0);
        assert_eq!(text_of(&mut memory, 0x400), "/usr/bin");
        ustring(&mut memory, 0x500, "/bash.exe", 0x3A00, 18);
        assert_eq!(rtl(&ctx, &mut memory, "RtlAppendUnicodeStringToString", &[0x400, 0x500]), 0xC000_0023);
        assert_eq!(text_of(&mut memory, 0x400), "/usr/bin", "left as it was");
        // Prefixes, with case or without.
        ustring(&mut memory, 0x600, "c:\\git", 0x3C00, 12);
        assert_eq!(rtl(&ctx, &mut memory, "RtlPrefixUnicodeString", &[0x600, 0x100, 1]), 1);
        assert_eq!(rtl(&ctx, &mut memory, "RtlPrefixUnicodeString", &[0x600, 0x100, 0]), 0);
        memory.write_bytes(0x3E00, b"MSYS2\0").unwrap();
        assert_eq!(rtl(&ctx, &mut memory, "RtlCreateUnicodeStringFromAsciiz", &[0x700, 0x3E00]), 1);
        assert_eq!(text_of(&mut memory, 0x700), "MSYS2");
    }
}

/// S-1-5-21-1-2-3-1001 at `at`.
fn user_sid(memory: &mut Sparse, at: u32) {
    let mut sid = vec![1, 5, 0, 0, 0, 0, 0, 5];
    for sub in [21u32, 1, 2, 3, 1001] {
        sid.extend_from_slice(&sub.to_le_bytes());
    }
    memory.write_bytes(at, &sid).unwrap();
}

#[test]
fn sids_are_measured_copied_compared_and_written_out() {
    for ptr in [4, 8] {
        let (ctx, mut memory) = process(ptr);
        user_sid(&mut memory, 0x100);
        assert_eq!(rtl(&ctx, &mut memory, "RtlLengthSid", &[0x100]), 28);
        assert_eq!(rtl(&ctx, &mut memory, "RtlSubAuthorityCountSid", &[0x100]), 0x101);
        assert_eq!(rtl(&ctx, &mut memory, "RtlIdentifierAuthoritySid", &[0x100]), 0x102);
        assert_eq!(rtl(&ctx, &mut memory, "RtlSubAuthoritySid", &[0x100, 4]), 0x100 + 8 + 16);
        assert_eq!(rtl(&ctx, &mut memory, "RtlCopySid", &[27, 0x200, 0x100]), 0xC000_0023);
        assert_eq!(rtl(&ctx, &mut memory, "RtlCopySid", &[28, 0x200, 0x100]), 0);
        assert_eq!(rtl(&ctx, &mut memory, "RtlEqualSid", &[0x100, 0x200]), 1);
        memory.write_u32(0x200 + 24, 1002).unwrap();
        assert_eq!(rtl(&ctx, &mut memory, "RtlEqualSid", &[0x100, 0x200]), 0);
        assert_eq!(rtl(&ctx, &mut memory, "RtlEqualPrefixSid", &[0x100, 0x200]), 1, "the same domain");
        // RtlInitializeSid: the head; the sub-authorities are the caller's.
        memory.write_bytes(0x300, &[0, 0, 0, 0, 0, 5]).unwrap();
        assert_eq!(rtl(&ctx, &mut memory, "RtlInitializeSid", &[0x400, 0x300, 2]), 0);
        assert_eq!(memory.read_bytes(0x400, 8).unwrap(), [1, 2, 0, 0, 0, 0, 0, 5]);
        assert_eq!(rtl(&ctx, &mut memory, "RtlConvertSidToUnicodeString", &[0x500, 0x100, 1]), 0);
        assert_eq!(text_of(&mut memory, 0x500), "S-1-5-21-1-2-3-1001");
    }
}

#[test]
fn an_acl_takes_aces_until_it_is_full() {
    for ptr in [4, 8] {
        let (ctx, mut memory) = process(ptr);
        user_sid(&mut memory, 0x100);
        assert_eq!(rtl(&ctx, &mut memory, "RtlCreateAcl", &[0x1000, 8 + 36 + 36, 2]), 0);
        assert_eq!(rtl(&ctx, &mut memory, "RtlAddAccessAllowedAce", &[0x1000, 2, 0x1F_01FF, 0x100]), 0);
        assert_eq!(rtl(&ctx, &mut memory, "RtlAddAccessDeniedAceEx", &[0x1000, 2, 0x3, 0x40000, 0x100]), 0);
        assert_eq!(rtl(&ctx, &mut memory, "RtlAddAccessAllowedAceEx", &[0x1000, 2, 0, 1, 0x100]), 0xC000_0099);
        assert_eq!(memory.read_bytes(0x1004, 2).unwrap(), [2, 0], "two ACEs");
        assert_eq!(rtl(&ctx, &mut memory, "RtlGetAce", &[0x1000, 1, 0x2000]), 0);
        let ace = memory.read_ptr(0x2000).unwrap() as u32;
        assert_eq!(ace, 0x1000 + 8 + 36);
        assert_eq!(memory.read_bytes(ace, 8).unwrap(), [1, 3, 36, 0, 0, 0, 4, 0], "denied, inherited flags, size, mask");
        assert_eq!(rtl(&ctx, &mut memory, "RtlGetAce", &[0x1000, 2, 0x2000]), 0xC000_000D);
        // Full: no free ACE.
        assert_eq!(rtl(&ctx, &mut memory, "RtlFirstFreeAce", &[0x1000, 0x2000]), 1);
        assert_eq!(memory.read_ptr(0x2000), Some(0));
    }
}

#[test]
fn a_security_descriptor_is_made_and_read_with_booleans() {
    for ptr in [4, 8] {
        let (ctx, mut memory) = process(ptr);
        user_sid(&mut memory, 0x100);
        assert_eq!(rtl(&ctx, &mut memory, "RtlCreateAcl", &[0x1000, 64, 2]), 0);
        assert_eq!(rtl(&ctx, &mut memory, "RtlCreateSecurityDescriptor", &[0x800, 2]), 0xC000_0059);
        assert_eq!(rtl(&ctx, &mut memory, "RtlCreateSecurityDescriptor", &[0x800, 1]), 0);
        assert_eq!(rtl(&ctx, &mut memory, "RtlSetDaclSecurityDescriptor", &[0x800, 1, 0x1000, 0]), 0);
        assert_eq!(rtl(&ctx, &mut memory, "RtlSetOwnerSecurityDescriptor", &[0x800, 0x100, 0]), 0);
        memory.write_bytes(0x900, &[0xAA; 16]).unwrap();
        assert_eq!(rtl(&ctx, &mut memory, "RtlGetDaclSecurityDescriptor", &[0x800, 0x900, 0x908, 0x904]), 0);
        assert_eq!(memory.read_bytes(0x900, 2).unwrap(), [1, 0xAA], "one byte: present");
        assert_eq!(memory.read_ptr(0x908), Some(0x1000));
        assert_eq!(rtl(&ctx, &mut memory, "RtlGetOwnerSecurityDescriptor", &[0x800, 0x908, 0x904]), 0);
        assert_eq!(memory.read_ptr(0x908), Some(0x100));
        assert_eq!(rtl(&ctx, &mut memory, "RtlGetControlSecurityDescriptor", &[0x800, 0x910, 0x914]), 0);
        let control = memory.read_bytes(0x910, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap();
        assert_ne!(control & 0x4, 0, "SE_DACL_PRESENT");
        // SE_DACL_PROTECTED set, then cleared; SE_SELF_RELATIVE may not be.
        assert_eq!(rtl(&ctx, &mut memory, "RtlSetControlSecurityDescriptor", &[0x800, 0x1000, 0x1000]), 0);
        assert_eq!(rtl(&ctx, &mut memory, "RtlGetControlSecurityDescriptor", &[0x800, 0x910, 0x914]), 0);
        assert_ne!(memory.read_bytes(0x910, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap() & 0x1000, 0);
        assert_eq!(rtl(&ctx, &mut memory, "RtlSetControlSecurityDescriptor", &[0x800, 0x8000, 0x8000]), 0xC000_000D);
    }
}

#[test]
fn an_objects_dacl_is_set_and_read_back_by_handle() {
    // The MSYS2 runtime gives the objects it makes their DACL with
    // NtSetSecurityObject; kept as SetKernelObjectSecurity keeps it.
    for ptr in [4, 8] {
        let (ctx, mut memory) = process(ptr);
        // A named event: a shared kernel object, which keeps a DACL (#421).
        let name: Vec<u8> = format!("Otw1894Security{ptr}\0").encode_utf16().flat_map(u16::to_le_bytes).collect();
        memory.write_bytes(0x2800, &name).unwrap();
        let event = crate::win32::nt6::win32(&ctx, &mut memory, "KERNEL32.dll", "CreateEventW", &[0, 1, 0, 0x2800]);
        assert_ne!(event, 0);
        let given = crate::win32::security::descriptor::from_sddl("D:P(A;;GA;;;WD)").unwrap();
        memory.write_bytes(0x3000, &given).unwrap();
        assert_eq!(rtl(&ctx, &mut memory, "NtSetSecurityObject", &[u64::from(event), 4, 0x3000]), 0);
        // Too small a buffer tells how much it takes.
        assert_eq!(rtl(&ctx, &mut memory, "NtQuerySecurityObject", &[u64::from(event), 4, 0x4000, 0, 0x3F00]), 0xC000_0023);
        let needed = memory.read_u32(0x3F00).unwrap();
        assert!(needed >= 20, "{needed}");
        assert_eq!(rtl(&ctx, &mut memory, "NtQuerySecurityObject", &[u64::from(event), 4, 0x4000, u64::from(needed), 0x3F00]), 0);
        let bytes = memory.read_bytes(0x4000, needed as usize).unwrap();
        assert_eq!(crate::win32::security::descriptor::to_sddl(&bytes, 4).unwrap(), "D:P(A;;GA;;;WD)");
    }
}

/// NTDLL's critical section calls are KERNEL32's, with an NTSTATUS
/// (TryEnter a BOOLEAN): the MSYS2 runtime enters one itself (#1988).
#[test]
fn ntdlls_critical_section_calls_are_kernel32s() {
    for ptr in [4, 8] {
        let (ctx, mut m) = process(ptr);
        let cs = 0x3000u64;
        m.write_bytes(cs as u32, &[0xAB; 40]).unwrap();
        assert_eq!(rtl(&ctx, &mut m, "RtlInitializeCriticalSection", &[cs]), 0, "{ptr}");
        assert_eq!(rtl(&ctx, &mut m, "RtlEnterCriticalSection", &[cs]), 0, "{ptr}");
        assert_eq!(rtl(&ctx, &mut m, "RtlTryEnterCriticalSection", &[cs]), 1, "its owner enters again: {ptr}");
        assert_eq!(rtl(&ctx, &mut m, "RtlLeaveCriticalSection", &[cs]), 0, "{ptr}");
        assert_eq!(rtl(&ctx, &mut m, "RtlLeaveCriticalSection", &[cs]), 0, "{ptr}");
        assert_eq!(rtl(&ctx, &mut m, "RtlDeleteCriticalSection", &[cs]), 0, "{ptr}");
        assert_eq!(rtl(&ctx, &mut m, "RtlInitializeCriticalSectionAndSpinCount", &[cs, 4000]), 0, "{ptr}");
    }
}
