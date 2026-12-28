//! The loader, jobs, locks, threads and settings against Windows' answers
//! to `ntdll2255 obj`, as a 32-bit and a 64-bit program call them. (A
//! module's resources: `ldr2255_tests.rs`.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{answer, both, call, counted, header, status, unicode, Sparse, ROUND2};
use super::*;

const A: u64 = 0x1_0000;
const OUT: u64 = 0x2_0000;
const TEXT: u64 = 0x3_0000;
const NONE: u64 = 0x7770;
/// The current process, as each program's GetCurrentProcess says it.
fn me(m: &Sparse) -> u64 {
    if m.1 == 8 { u64::MAX } else { 0xFFFF_FFFF }
}

fn k32(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u32 {
    win32(ctx, m, K32, name, args) as u32
}

#[test]
fn a_function_is_found_in_a_system_dll() {
    for (mut ctx, mut m, _) in both() {
        // (Where GetProcAddress makes its thunks.)
        std::rc::Rc::make_mut(&mut ctx.builtin).insert("__dynamic_base".into(), 0x7000_0000);
        unicode(&mut m, TEXT, "ntdll.dll");
        assert_eq!(status(&ctx, &mut m, "LdrGetDllHandleEx", &[0, 0, 0, TEXT, OUT]), 0);
        let ntdll = m.read_ptr_at(OUT).unwrap();
        assert_ne!(ntdll, 0);
        assert_eq!(status(&ctx, &mut m, "LdrGetDllHandle", &[0, 0, TEXT, OUT]), 0);
        assert_eq!(m.read_ptr_at(OUT), Some(ntdll));
        // (Flags: no reference, pinned, not both.)
        let flags = [1, 2, 3, 4].map(|flags| status(&ctx, &mut m, "LdrGetDllHandleEx", &[flags, 0, 0, TEXT, OUT]));
        assert_eq!(flags, [0, 0, STATUS_INVALID_PARAMETER, STATUS_INVALID_PARAMETER]);
        // One not loaded: the handle stays.
        unicode(&mut m, TEXT, "nothere2255.dll");
        m.write_ptr_at(OUT, 1).unwrap();
        assert_eq!((status(&ctx, &mut m, "LdrGetDllHandleEx", &[0, 0, 0, TEXT, OUT]), m.read_ptr_at(OUT)), (STATUS_DLL_NOT_FOUND, Some(1)));

        let mut find = |module: u64, name: Option<&[u8]>, ordinal: u64| {
            if let Some(name) = name {
                counted(&mut m, TEXT, name, name.len() as u16);
            }
            m.write_ptr_at(OUT, 1).unwrap();
            let got = status(&ctx, &mut m, "LdrGetProcedureAddress", &[module, if name.is_some() { TEXT } else { 0 }, ordinal, OUT]);
            (got, m.read_ptr_at(OUT).unwrap())
        };
        let (got, close) = find(ntdll, Some(b"NtClose"), 0);
        assert!(got == 0 && close > 1);
        // (One function under two names.)
        assert_eq!(find(ntdll, Some(b"ZwClose"), 0), (0, close));
        assert_eq!(find(ntdll, Some(b"NoSuchFunction"), 0), (STATUS_ENTRYPOINT_NOT_FOUND, 0));
        assert_eq!(find(ntdll, None, 0xFFF0), (STATUS_ORDINAL_NOT_FOUND, 0));
        assert_eq!(find(ntdll, None, 0), (STATUS_INVALID_PARAMETER, 1));
        assert_eq!(find(0x10_0000, Some(b"NtClose"), 0).0, STATUS_DLL_NOT_FOUND);
        let calls = [ntdll, 0x10_0000].map(|module| status(&ctx, &mut m, "LdrDisableThreadCalloutsForDll", &[module]));
        assert_eq!(calls, [0, STATUS_DLL_NOT_FOUND]);

        // Its path, or as much of it as there is room for.
        counted(&mut m, A, b"", 600);
        assert_eq!(status(&ctx, &mut m, "LdrGetDllFullName", &[ntdll, A]), 0);
        let (length, _, buffer) = header(&mut m, A);
        let path = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut m, buffer));
        assert!(path.to_ascii_lowercase().ends_with("\\ntdll.dll") && usize::from(length) == 2 * path.len(), "{path}");
        set_counted(&mut m, A, 0, 6, buffer);
        assert_eq!((status(&ctx, &mut m, "LdrGetDllFullName", &[ntdll, A]), header(&mut m, A).0), (STATUS_BUFFER_TOO_SMALL, 6));
        assert_eq!(status(&ctx, &mut m, "LdrGetDllFullName", &[0x10_0000, A]), STATUS_DLL_NOT_FOUND);
    }
}

#[test]
fn an_images_sections_and_headers_are_found() {
    for (ctx, mut m, _) in both() {
        // "MZ", its headers at 0x80: one section at 0x1000, 0x200 bytes of
        // the file from 0x400.
        let nt = A + 0x80;
        m.write_bytes_at(A, &[0; 0x400]).unwrap();
        m.write_bytes_at(A, b"MZ").unwrap();
        m.write_u32_at(A + 0x3C, 0x80).unwrap();
        m.write_bytes_at(nt, b"PE\0\0").unwrap();
        m.write_bytes_at(nt + 6, &[1, 0]).unwrap();
        m.write_bytes_at(nt + 20, &[0xE0, 0]).unwrap();
        let section = nt + 24 + 0xE0;
        for (at, value) in [(8, 0x200), (12, 0x1000), (16, 0x200), (20, 0x400)] {
            m.write_u32_at(section + at, value).unwrap();
        }
        let sections = [0x1000, 0x1005, 0x10, 0x1200].map(|rva| call(&ctx, &mut m, "RtlImageRvaToSection", &[nt, A, rva]));
        assert_eq!(sections, [section, section, 0, 0]);
        assert_eq!(call(&ctx, &mut m, "RtlImageRvaToVa", &[nt, A, 0x1005, OUT]), A + 0x405);
        assert_eq!(m.read_ptr_at(OUT), Some(section));
        assert_eq!(call(&ctx, &mut m, "RtlImageRvaToVa", &[nt, A, 0x10, 0]), 0);

        let mut headers = |flags: u64, base: u64, size: u64| {
            let got = status(&ctx, &mut m, "RtlImageNtHeaderEx", &[flags, base, size, OUT]);
            (got, m.read_ptr_at(OUT).unwrap())
        };
        let (whole, found) = headers(0, A, 0x10_0000);
        assert_eq!(found, nt);
        let others = [(0, A, 0x20), (1, A, 0), (0, A + 4, 0x10_0000), (4, A, 0x10_0000)].map(|(flags, base, size)| headers(flags, base, size).0);
        assert_eq!(
            format!("{whole:08X} 1 small {:08X} unchecked {:08X} none {:08X} flag {:08X}", others[0], others[1], others[2], others[3]),
            answer(ROUND2, "obj RtlImageNtHeaderEx")
        );
    }
}

#[test]
fn a_job_is_asked_and_ended_natively() {
    for (ctx, mut m, _) in both() {
        ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        let job = u64::from(crate::win32::sandbox::call(&ctx, &mut m, K32, "CreateJobObjectW", &[0, 0]).unwrap().value);
        // JOBOBJECT_BASIC_LIMIT_INFORMATION: at most 3 processes.
        let size = if m.1 == 8 { 64 } else { 48 };
        let count_at = if m.1 == 8 { 40 } else { 28 };
        m.write_bytes_at(A, &vec![0; size]).unwrap();
        m.write_u32_at(A + 16, 8).unwrap();
        m.write_u32_at(A + count_at, 3).unwrap();
        let mut set = |class: u64, length: u64| status(&ctx, &mut m, "NtSetInformationJobObject", &[job, class, A, length]);
        assert_eq!((set(2, size as u64), set(2, 4), set(999, size as u64)), (0, STATUS_INFO_LENGTH_MISMATCH, STATUS_INVALID_INFO_CLASS));
        m.write_bytes_at(A, &vec![0; size]).unwrap();
        let mut query = |job: u64, class: u64, length: u64| status(&ctx, &mut m, "NtQueryInformationJobObject", &[job, class, A, length, OUT]);
        let (length, class, handle, got) = (query(job, 2, 4), query(job, 999, size as u64), query(NONE, 2, size as u64), query(job, 2, size as u64));
        assert_eq!(
            format!(
                "{got:08X} {:X} {} {} length {length:08X} class {class:08X} handle {handle:08X}",
                m.read_u32_at(A + 16).unwrap(), m.read_u32_at(A + count_at).unwrap(), u8::from(m.read_u32_at(OUT) == Some(size as u32))
            ),
            answer(ROUND2, "obj NtQueryInformationJobObject")
        );
        let process = me(&m);
        let before = status(&ctx, &mut m, "NtIsProcessInJob", &[process, job]);
        let assigned = status(&ctx, &mut m, "NtAssignProcessToJobObject", &[job, process]);
        let after = status(&ctx, &mut m, "NtIsProcessInJob", &[process, job]);
        let bad = status(&ctx, &mut m, "NtAssignProcessToJobObject", &[NONE, process]);
        assert_eq!([before, assigned, after, bad], [STATUS_PROCESS_NOT_IN_JOB, 0, STATUS_PROCESS_IN_JOB, STATUS_INVALID_HANDLE]);
        assert_eq!(status(&ctx, &mut m, "NtTerminateJobObject", &[NONE, 1]), STATUS_INVALID_HANDLE);
    }
}

#[test]
fn settings_and_pointers() {
    for (ctx, mut m, _) in both() {
        let ptr = u64::from(m.1);
        for (user, function) in [(1, "GetUserDefaultLCID"), (0, "GetSystemDefaultLCID")] {
            assert_eq!(status(&ctx, &mut m, "NtQueryDefaultLocale", &[user, OUT]), 0);
            assert_eq!(m.read_u32_at(OUT), Some(k32(&ctx, &mut m, function, &[])));
        }
        for (name, function) in [("NtQueryDefaultUILanguage", "GetUserDefaultUILanguage"), ("NtQueryInstallUILanguage", "GetSystemDefaultUILanguage")] {
            m.write_u32_at(OUT, 0xEEEE_EEEE).unwrap();
            assert_eq!(status(&ctx, &mut m, name, &[OUT]), 0);
            assert_eq!(m.read_u32_at(OUT), Some(0xEEEE_0000 | k32(&ctx, &mut m, function, &[]) & 0xFFFF));
        }
        let mut state = |flags: u64| {
            let got = status(&ctx, &mut m, "NtSetThreadExecutionState", &[flags, OUT]);
            (got, m.read_u32_at(OUT).unwrap())
        };
        let (first, second, bad) = (state(0x8000_0001), state(0x8000_0000), state(0x100));
        assert_eq!(format!("{:08X} {:08X} {:08X} {:08X} bad {:08X}", first.0, first.1, second.0, second.1, bad.0), answer(ROUND2, "obj NtSetThreadExecutionState"));
        // SystemPowerCapabilities.
        assert_eq!(status(&ctx, &mut m, "NtPowerInformation", &[4, 0, 0, OUT, 0x100]), 0);
        assert_eq!(status(&ctx, &mut m, "NtPowerInformation", &[4, 0, 0, OUT, 4]), STATUS_BUFFER_TOO_SMALL);

        for (encode, decode) in [("RtlEncodePointer", "RtlDecodePointer"), ("RtlEncodeSystemPointer", "RtlDecodeSystemPointer")] {
            let pointer = if ptr == 8 { 0x7FF6_1234_5678 } else { 0x1234_5678 };
            let encoded = call(&ctx, &mut m, encode, &[pointer]);
            assert_eq!(call(&ctx, &mut m, decode, &[encoded]), pointer);
        }
        // A list of one.
        call(&ctx, &mut m, "RtlInitializeSListHead", &[A]);
        assert_eq!(call(&ctx, &mut m, "RtlFirstEntrySList", &[A]), 0);
        call(&ctx, &mut m, "RtlInterlockedPushEntrySList", &[A, A + 0x40]);
        assert_eq!(call(&ctx, &mut m, "RtlFirstEntrySList", &[A]), A + 0x40);

        assert_eq!(status(&ctx, &mut m, "RtlFlsAlloc", &[0, OUT]), 0);
        let index = u64::from(m.read_u32_at(OUT).unwrap());
        assert_eq!(k32(&ctx, &mut m, "FlsSetValue", &[index, 5]), 1);
        assert_eq!(status(&ctx, &mut m, "RtlFlsFree", &[index]), 0);
    }
}

#[test]
fn files_are_asked_for_and_locked() {
    for (ctx, mut m, _) in both() {
        let ptr = u64::from(m.1);
        let _drive = crate::win32::crt::TestDir::drive(&format!("objects2255-{ptr}"));
        ::std::fs::write(crate::win32::crt::drive_root().join("a.bin"), [1; 64]).unwrap();
        super::super::testing::text(&mut m, TEXT, "C:\\a.bin", true);
        assert_eq!(status(&ctx, &mut m, "RtlDoesFileExists_U", &[TEXT]) & 0xFF, 1);
        super::super::testing::text(&mut m, TEXT + 0x100, "C:\\b.bin", true);
        assert_eq!(status(&ctx, &mut m, "RtlDoesFileExists_U", &[TEXT + 0x100]) & 0xFF, 0);
        // The current directory: bytes, without the terminator or with it.
        let length = status(&ctx, &mut m, "RtlGetCurrentDirectory_U", &[600, OUT]);
        assert_eq!(length as usize, 2 * crate::win32::unicode::read_wstr_at(&mut m, OUT).len());
        assert_eq!(status(&ctx, &mut m, "RtlGetCurrentDirectory_U", &[4, OUT]), length + 2);

        // GENERIC_READ | GENERIC_WRITE, shared, OPEN_EXISTING.
        let open = |m: &mut Sparse| u64::from(k32(&ctx, m, "CreateFileW", &[TEXT, 0xC000_0000, 3, 0, 3, 0, 0]));
        let (file, other) = (open(&mut m), open(&mut m));
        m.write_u64_at(A, 8).unwrap();
        m.write_u64_at(A + 8, 16).unwrap();
        let mut lock = |file: u64| {
            m.write_bytes_at(OUT, &[0x11; 16]).unwrap();
            let got = status(&ctx, &mut m, "NtLockFile", &[file, 0, 0, 0, OUT, A, A + 8, 0, 1, 1]);
            (got, m.read_u32_at(OUT).unwrap())
        };
        assert_eq!(lock(file), (0, 0));
        assert_eq!(lock(other), (STATUS_LOCK_NOT_GRANTED, 0x1111_1111));
        assert_eq!(lock(NONE), (STATUS_INVALID_HANDLE, 0x1111_1111));
        assert_eq!(status(&ctx, &mut m, "NtUnlockFile", &[file, OUT, A, A + 8, 0]), 0);
        assert_eq!(status(&ctx, &mut m, "NtCancelIoFile", &[file, OUT]), 0);
        assert_eq!(status(&ctx, &mut m, "NtCancelIoFile", &[NONE, OUT]), STATUS_INVALID_HANDLE);
        for file in [file, other] {
            k32(&ctx, &mut m, "CloseHandle", &[file]);
        }
    }
}

#[test]
fn a_thread_is_not_made_in_no_process() {
    // (That one runs needs the kernel's threads: `nt6::remotethread`.)
    for (ctx, mut m, _) in both() {
        assert_eq!(status(&ctx, &mut m, "NtCreateThreadEx", &[OUT, 0x1F_FFFF, 0, NONE, A, 0, 0, 0, 0, 0, 0]), STATUS_INVALID_HANDLE);
        assert_eq!(status(&ctx, &mut m, "RtlCreateUserThread", &[NONE, 0, 0, 0, 0, 0, A, 0, OUT, OUT + 8]), STATUS_INVALID_HANDLE);
    }
}
