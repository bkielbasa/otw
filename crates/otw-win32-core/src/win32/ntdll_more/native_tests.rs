//! The native calls over KERNEL32's against Windows' answers to
//! `conf2255 nt`: the ones a process without threads, files and modules
//! of its own can ask (what a handle that is none gets, the loader lock,
//! error modes, security descriptors, locale names, memory).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{answer, both, bytes, call, counted, header, hex, status, text, unicode, wides, words};
use crate::win32::GuestMemory;

const A: u64 = 0x1_0000;
const B: u64 = 0x2_0000;
const OUT: u64 = 0x3_0000;
const BAD: u64 = 0xDEAD_BEEC;

#[test]
fn a_handle_that_is_none_is_status_invalid_handle_and_nothing_is_written() {
    for (ctx, mut m, windows) in both() {
        let _ = m.write_bytes_at(OUT, &0xDEADu32.to_le_bytes());
        assert_eq!(status(&ctx, &mut m, "NtSuspendThread", &[0, OUT]), hex(words(windows, "nt NtSuspendThread null")[0]));
        assert_eq!(status(&ctx, &mut m, "NtResumeThread", &[BAD, OUT]), hex(words(windows, "nt NtResumeThread bad")[0]));
        assert_eq!(m.read_u32(OUT as u32), Some(0xDEAD));
        assert_eq!(status(&ctx, &mut m, "NtTerminateThread", &[BAD, 1]), hex(answer(windows, "nt NtTerminateThread closed")));
        let _ = m.write_bytes_at(A, &[0; 16]);
        assert_eq!(status(&ctx, &mut m, "NtUnlockFile", &[BAD, OUT, A, A + 8, 0]), hex(answer(windows, "nt NtUnlockFile bad")));
        assert_eq!(status(&ctx, &mut m, "NtSetIoCompletion", &[BAD, 1, 2, 0, 0]), hex(answer(windows, "nt NtSetIoCompletion bad")));
        assert_eq!(status(&ctx, &mut m, "NtCreateIoCompletion", &[0, 0x1F_0003, 0, 0]), hex(answer(windows, "nt NtCreateIoCompletion nohandle")));
        assert_eq!(status(&ctx, &mut m, "NtFlushProcessWriteBuffers", &[]), hex(answer(windows, "nt NtFlushProcessWriteBuffers")));
        // An OBJECT_ATTRIBUTES without a name.
        let _ = m.write_bytes_at(A, &[0; 48]);
        assert_eq!(status(&ctx, &mut m, "NtDeleteFile", &[A]), hex(answer(windows, "nt NtDeleteFile noname")));
    }
}

#[test]
fn the_loader_lock_gives_a_cookie_and_checks_its_flags() {
    for (ctx, mut m, windows) in both() {
        let ptr = m.1 as usize;
        let _ = m.write_bytes_at(OUT, &[0; 16]);
        assert_eq!(status(&ctx, &mut m, "LdrLockLoaderLock", &[0, OUT, OUT + 8]), 0);
        let cookie = m.read_bytes_at(OUT + 8, ptr).unwrap().iter().any(|&b| b != 0);
        assert_eq!(format!("00000000 state {} cookie={}", m.read_u32(OUT as u32).unwrap(), u8::from(cookie)), answer(windows, "nt LdrLockLoaderLock"));
        assert_eq!(status(&ctx, &mut m, "LdrUnlockLoaderLock", &[0, 0]), hex(answer(windows, "nt LdrUnlockLoaderLock zero")));
        assert_eq!(status(&ctx, &mut m, "LdrLockLoaderLock", &[2, OUT, OUT + 8]), hex(words(windows, "nt LdrLockLoaderLock try")[0]));
        assert_eq!(status(&ctx, &mut m, "LdrLockLoaderLock", &[0, 0, OUT + 8]), hex(words(windows, "nt LdrLockLoaderLock nostate")[0]));
        assert_eq!(status(&ctx, &mut m, "LdrLockLoaderLock", &[0, OUT, 0]), hex(answer(windows, "nt LdrLockLoaderLock nocookie")));
        assert_eq!(status(&ctx, &mut m, "LdrLockLoaderLock", &[8, OUT, OUT + 8]), hex(answer(windows, "nt LdrLockLoaderLock badflags")));
        assert_eq!(status(&ctx, &mut m, "LdrUnlockLoaderLock", &[8, 0]), hex(answer(windows, "nt LdrUnlockLoaderLock badflags")));
    }
}

#[test]
fn a_module_that_is_not_loaded_is_status_dll_not_found() {
    for (ctx, mut m, windows) in both() {
        assert_eq!(status(&ctx, &mut m, "LdrAddRefDll", &[0, 0x1234_0000]), hex(answer(windows, "nt LdrAddRefDll nomodule")));
        assert_eq!(status(&ctx, &mut m, "LdrAddRefDll", &[2, 0x1234_0000]), hex(answer(windows, "nt LdrAddRefDll badflags")));
        let _ = m.write_bytes_at(OUT, &0xDEADu64.to_le_bytes());
        assert_eq!(status(&ctx, &mut m, "LdrFindEntryForAddress", &[0x10, OUT]), hex(words(windows, "nt LdrFindEntryForAddress outside")[0]));
        unicode(&mut m, A, "otw-absent.dll");
        let line = words(windows, "nt LdrGetDllHandle absent");
        assert_eq!(status(&ctx, &mut m, "LdrGetDllHandle", &[0, 0, A, OUT]), hex(line[0]));
        assert_eq!(m.read_u32(OUT as u32), Some(hex(line[2])), "the entry and the module are left");
    }
}

#[test]
fn the_error_mode_is_kernel32s_shifted_and_refuses_other_bits() {
    for (ctx, mut m, windows) in both() {
        assert_eq!(status(&ctx, &mut m, "RtlGetThreadErrorMode", &[]), hex(answer(windows, "nt RtlGetThreadErrorMode")));
        let _ = m.write_bytes_at(OUT, &0xDEADu32.to_le_bytes());
        let result = status(&ctx, &mut m, "RtlSetThreadErrorMode", &[0x30, OUT]);
        let now = status(&ctx, &mut m, "RtlGetThreadErrorMode", &[]);
        assert_eq!(&format!("{result:08X} old {:X} now {now:X}", m.read_u32(OUT as u32).unwrap()), answer(windows, "nt RtlSetThreadErrorMode 30").split(" win32").next().unwrap());
        assert_eq!(status(&ctx, &mut m, "RtlSetThreadErrorMode", &[0x10, 0]), 0);
        let _ = m.write_bytes_at(OUT, &0xDEADu32.to_le_bytes());
        let result = status(&ctx, &mut m, "RtlSetThreadErrorMode", &[0x100, OUT]);
        let now = status(&ctx, &mut m, "RtlGetThreadErrorMode", &[]);
        assert_eq!(format!("{result:08X} old {:X} now {now:X}", m.read_u32(OUT as u32).unwrap()), answer(windows, "nt RtlSetThreadErrorMode 100"));
        assert_eq!(super::error_mode_to_win32(0x30), 3);
        assert_eq!(super::error_mode_to_win32(0x10), 1);
    }
}

#[test]
fn file_system_redirection_is_a_32_bit_programs() {
    for (ctx, mut m, windows) in both() {
        assert_eq!(status(&ctx, &mut m, "RtlWow64EnableFsRedirection", &[0]), hex(answer(windows, "nt RtlWow64EnableFsRedirection off")));
        assert_eq!(status(&ctx, &mut m, "RtlWow64EnableFsRedirection", &[1]), hex(answer(windows, "nt RtlWow64EnableFsRedirection on")));
        let _ = m.write_bytes_at(OUT, &0xDEADu32.to_le_bytes());
        let result = status(&ctx, &mut m, "RtlWow64EnableFsRedirectionEx", &[1, OUT]);
        assert_eq!(format!("{result:08X} old {:X}", m.read_u32(OUT as u32).unwrap()), answer(windows, "nt RtlWow64EnableFsRedirectionEx 1"));
        let _ = m.write_bytes_at(OUT, &0xDEADu32.to_le_bytes());
        let result = status(&ctx, &mut m, "RtlWow64EnableFsRedirectionEx", &[0, OUT]);
        assert_eq!(format!("{result:08X} old {:X}", m.read_u32(OUT as u32).unwrap()), answer(windows, "nt RtlWow64EnableFsRedirectionEx 0"));
    }
}

/// An absolute descriptor at A whose owner is the SID S-1-5-32-544 at B.
fn absolute(m: &mut super::super::testing::Sparse) {
    let _ = m.write_bytes_at(B, &[1, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 0x20, 2, 0, 0]);
    let ptr = m.1 as usize;
    let mut sd = vec![1u8, 0, 0, 0];
    sd.resize(if ptr == 8 { 8 } else { 4 }, 0);
    sd.extend_from_slice(&B.to_le_bytes()[..ptr]);
    sd.resize(sd.len() + 3 * ptr, 0);
    let _ = m.write_bytes_at(A, &sd);
}

#[test]
fn a_descriptor_is_made_self_relative_with_its_owner_after_the_header() {
    for (ctx, mut m, windows) in both() {
        absolute(&mut m);
        assert_eq!(call(&ctx, &mut m, "RtlValidSecurityDescriptor", &[A]).to_string(), answer(windows, "nt RtlValidSecurityDescriptor absolute"));
        for (function, case) in [("RtlMakeSelfRelativeSD", "nt RtlMakeSelfRelativeSD nosize"), ("RtlAbsoluteToSelfRelativeSD", "nt RtlAbsoluteToSelfRelativeSD small")] {
            let _ = m.write_bytes_at(OUT, &if function == "RtlMakeSelfRelativeSD" { 0u32 } else { 8 }.to_le_bytes());
            let result = status(&ctx, &mut m, function, &[A, OUT + 0x100, OUT]);
            assert_eq!(format!("{result:08X} needs {}", m.read_u32(OUT as u32).unwrap()), answer(windows, case));
        }
        let _ = m.write_bytes_at(OUT, &128u32.to_le_bytes());
        let result = status(&ctx, &mut m, "RtlAbsoluteToSelfRelativeSD", &[A, OUT + 0x100, OUT]);
        assert_eq!(format!("{result:08X} size {} {}", m.read_u32(OUT as u32).unwrap(), bytes(&mut m, OUT + 0x100, 36)), answer(windows, "nt RtlAbsoluteToSelfRelativeSD"));
        assert_eq!(call(&ctx, &mut m, "RtlValidSecurityDescriptor", &[OUT + 0x100]).to_string(), answer(windows, "nt RtlValidSecurityDescriptor relative"));
        assert_eq!(status(&ctx, &mut m, "RtlAbsoluteToSelfRelativeSD", &[OUT + 0x100, OUT + 0x200, OUT]), hex(answer(windows, "nt RtlAbsoluteToSelfRelativeSD of relative")));
        assert_eq!(status(&ctx, &mut m, "RtlMakeSelfRelativeSD", &[OUT + 0x100, OUT + 0x200, OUT]), 0);
        assert_eq!(m.read_bytes_at(OUT + 0x200, 36), m.read_bytes_at(OUT + 0x100, 36), "{}", answer(windows, "nt RtlMakeSelfRelativeSD of relative"));
        let _ = m.write_bytes_at(A, &[2]);
        assert_eq!(call(&ctx, &mut m, "RtlValidSecurityDescriptor", &[A]).to_string(), answer(windows, "nt RtlValidSecurityDescriptor revision 2"));
    }
}

#[test]
fn locale_names_and_identifiers_are_turned_into_each_other() {
    for (ctx, mut m, windows) in both() {
        for (lcid, case) in [(0x409u64, "409"), (0x415, "415")] {
            let buffer = counted(&mut m, A, b"", 40);
            let result = status(&ctx, &mut m, "RtlLcidToLocaleName", &[lcid, A, 0, 0]);
            let length = header(&mut m, A).0;
            assert_eq!(format!("{result:08X} {length} {}", wides(&mut m, buffer, usize::from(length) / 2)), answer(windows, &format!("nt RtlLcidToLocaleName {case}")));
        }
        counted(&mut m, A, b"", 40);
        assert_eq!(status(&ctx, &mut m, "RtlLcidToLocaleName", &[0x12345, A, 0, 0]), hex(answer(windows, "nt RtlLcidToLocaleName bad")));
        counted(&mut m, A, b"", 4);
        assert_eq!(status(&ctx, &mut m, "RtlLcidToLocaleName", &[0x409, A, 0, 0]), hex(answer(windows, "nt RtlLcidToLocaleName small")));
        for (name, flags, case) in [("en-US", 0u64, "en-US"), ("pl-PL", 0, "pl-PL"), ("xx-YY", 0, "bad"), ("de", 0, "neutral"), ("de", 2, "neutral allowed")] {
            text(&mut m, B, name, true);
            let _ = m.write_bytes_at(OUT, &0xDEADu32.to_le_bytes());
            let result = status(&ctx, &mut m, "RtlLocaleNameToLcid", &[B, OUT, flags]);
            assert_eq!(format!("{result:08X} {:X}", m.read_u32(OUT as u32).unwrap()), answer(windows, &format!("nt RtlLocaleNameToLcid {case}")), "{name}");
        }
    }
}

#[test]
fn memory_is_filled_cleared_and_moved() {
    for (ctx, mut m, windows) in both() {
        let _ = m.write_bytes_at(OUT, &[b'#'; 16]);
        call(&ctx, &mut m, "RtlFillMemory", &[OUT + 1, 3, u64::from(b'x')]);
        call(&ctx, &mut m, "RtlZeroMemory", &[OUT + 6, 2]);
        call(&ctx, &mut m, "RtlMoveMemory", &[OUT + 10, OUT, 4]);
        assert_eq!(bytes(&mut m, OUT, 16), answer(windows, "nt memory"));
    }
}

/// The slim lock's tries under their native names (#2485: they had code
/// for a 64-bit x86 program and no argument count, so no import of them
/// resolved): one argument, a BOOLEAN.
#[test]
fn a_slim_lock_is_tried_by_its_native_names() {
    for (ctx, mut m, _) in both() {
        let lock = A;
        let try_lock = |m: &mut super::super::testing::Sparse, name: &str| status(&ctx, m, name, &[lock]) & 0xFF;
        call(&ctx, &mut m, "RtlInitializeSRWLock", &[lock]);
        assert_eq!(try_lock(&mut m, "RtlTryAcquireSRWLockExclusive"), 1, "a free lock");
        assert_eq!(try_lock(&mut m, "RtlTryAcquireSRWLockExclusive"), 0, "held exclusively");
        assert_eq!(try_lock(&mut m, "RtlTryAcquireSRWLockShared"), 0, "held exclusively");
        call(&ctx, &mut m, "RtlReleaseSRWLockExclusive", &[lock]);
        assert_eq!(try_lock(&mut m, "RtlTryAcquireSRWLockShared"), 1, "a free lock");
        assert_eq!(try_lock(&mut m, "RtlTryAcquireSRWLockShared"), 1, "a second reader");
        assert_eq!(try_lock(&mut m, "RtlTryAcquireSRWLockExclusive"), 0, "held by readers");
        call(&ctx, &mut m, "RtlReleaseSRWLockShared", &[lock]);
        assert_eq!(try_lock(&mut m, "RtlTryAcquireSRWLockExclusive"), 0, "one reader still");
        call(&ctx, &mut m, "RtlReleaseSRWLockShared", &[lock]);
        assert_eq!(try_lock(&mut m, "RtlTryAcquireSRWLockExclusive"), 1, "free again");
        // KERNEL32's names see the same lock.
        let import = crate::kernel::pe::ImportName::ByName("TryAcquireSRWLockShared".into());
        let args = if m.1 == 8 { crate::kernel::syscall::Args::new(vec![lock], true) } else { crate::kernel::syscall::Args::narrow(&[lock as u32]) };
        let kernel32 = crate::kernel::syscall::SystemCalls::call(&ctx, &mut m, "KERNEL32.dll", &import, &args, 0).expect("TryAcquireSRWLockShared");
        assert_eq!(kernel32.value & 0xFF, 0);
    }
}

/// RtlExitUserProcess(status) ends the process with the status (#2485).
#[test]
fn rtl_exit_user_process_ends_the_process_with_its_status() {
    use crate::kernel::pe::ImportName;
    use crate::kernel::syscall::{Args, SystemCalls};
    for (ctx, mut m, _) in both() {
        let import = ImportName::ByName("RtlExitUserProcess".into());
        let (count, args) = if m.1 == 8 {
            (SystemCalls::arg_count64(&ctx, "ntdll.dll", &import), Args::new(vec![0xC000_0005], true))
        } else {
            (SystemCalls::arg_count(&ctx, "ntdll.dll", &import), Args::narrow(&[0xC000_0005]))
        };
        assert_eq!(count, Some(1), "{}-bit", m.1 * 8);
        let outcome = SystemCalls::call(&ctx, &mut m, "ntdll.dll", &import, &args, 0).expect("RtlExitUserProcess");
        assert_eq!(outcome.exit_code, Some(0xC000_0005), "{}-bit", m.1 * 8);
        assert_eq!(outcome.arg_count, 1);
    }
}
