//! `WinVerifyTrust` on a `WINTRUST_FILE_INFO` (#3071): an open `hFile` is
//! checked itself without moving its position, and `pcwszFilePath` is the
//! fallback when `hFile` is not an open readable file.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{call, call32, read_wide, wide, x64, x86, Sparse};
use super::{
    codes, layout, ACTIONS, FILE_INFO, PROVIDER_CERT, WINTRUST_DATA, WTD_CHOICE_FILE,
    WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY,
};
use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::crt::TestDir;
use crate::win32::{ApiContext, GuestMemory};

const SIGNED32: &[u8] = include_bytes!("../../trust/testdata/signed32.exe");
const SIGNED64: &[u8] = include_bytes!("../../trust/testdata/signed64.exe");

const DATA: u32 = 0x6000_0000;
const OUT: u32 = 0x6100_0000;
const GENERIC_READ: u32 = 0x8000_0000;
const FILE_SHARE_READ: u32 = 1;
const OPEN_EXISTING: u32 = 3;

fn is_wide(memory: &Sparse) -> bool {
    memory.1 == 8
}

fn write_ptr(memory: &mut Sparse, at: u32, value: u64) {
    if is_wide(memory) {
        memory.write_bytes(at, &value.to_le_bytes()).unwrap();
    } else {
        memory.write_u32(at, value as u32).unwrap();
    }
}

fn invalid_handle(memory: &Sparse) -> u64 {
    if is_wide(memory) {
        u64::MAX
    } else {
        u64::from(u32::MAX)
    }
}

fn kernel32(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    if is_wide(memory) {
        let outcome = SystemCalls::call(
            ctx,
            memory,
            "KERNEL32.dll",
            &ImportName::ByName(name.into()),
            &Args::new(args.to_vec(), true),
            0,
        )
        .unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    } else {
        let narrow: Vec<u32> = args.iter().map(|&v| v as u32).collect();
        call32(ctx, memory, "KERNEL32.dll", name, &narrow)
    }
}

fn open_read(ctx: &ApiContext, memory: &mut Sparse, at: u32, guest_path: &str) -> u64 {
    memory.write_bytes(at, &wide(guest_path)).unwrap();
    let handle = kernel32(
        ctx,
        memory,
        "CreateFileW",
        &[
            u64::from(at),
            u64::from(GENERIC_READ),
            u64::from(FILE_SHARE_READ),
            0,
            u64::from(OPEN_EXISTING),
            0x80,
            0,
        ],
    );
    assert_ne!(handle, invalid_handle(memory), "CreateFileW({guest_path})");
    handle
}

/// Lay out `WINTRUST_FILE_INFO` and `WINTRUST_DATA` for `(path, handle)`
/// and call `WinVerifyTrust`; returns `(hresult, state_handle)`.
fn verify_file(
    ctx: &ApiContext,
    memory: &mut Sparse,
    path: Option<&str>,
    handle: u64,
    state_action: u32,
) -> (u64, u32) {
    let w = is_wide(memory);
    memory.write_bytes(DATA, &ACTIONS[0]).unwrap();
    let path_va = match path {
        Some(text) => {
            let va = DATA + 0x400;
            memory.write_bytes(va, &wide(text)).unwrap();
            u64::from(va)
        }
        None => 0,
    };
    let info = DATA + 0x100;
    let (f, f_size) = layout(FILE_INFO, w);
    memory.write_bytes(info, &vec![0u8; f_size]).unwrap();
    memory.write_u32(info, f_size as u32).unwrap();
    write_ptr(memory, info + f[1] as u32, path_va);
    write_ptr(memory, info + f[2] as u32, handle);

    let data = DATA + 0x200;
    let (d, d_size) = layout(WINTRUST_DATA, w);
    memory.write_bytes(data, &vec![0u8; d_size]).unwrap();
    memory.write_u32(data, d_size as u32).unwrap();
    memory.write_u32(data + d[3] as u32, 2).unwrap(); // WTD_UI_NONE
    memory.write_u32(data + d[5] as u32, WTD_CHOICE_FILE).unwrap();
    write_ptr(memory, data + d[6] as u32, u64::from(info));
    memory.write_u32(data + d[7] as u32, state_action).unwrap();

    let result = call(ctx, memory, "WinVerifyTrust", &[invalid_handle(memory), u64::from(DATA), u64::from(data)]);
    let state = memory.read_u32(data + d[8] as u32).unwrap();
    (result, state)
}

#[test]
fn signed_file_passed_by_handle_alone_is_checked_and_keeps_signer_state() {
    let drive = TestDir::drive("wintrust-handle-only-3071");
    std::fs::write(drive.join("signed32.exe"), SIGNED32).unwrap();
    std::fs::write(drive.join("signed64.exe"), SIGNED64).unwrap();
    let mut tampered = SIGNED64.to_vec();
    tampered[0x400] ^= 1;
    std::fs::write(drive.join("tampered.exe"), &tampered).unwrap();

    crate::win32::trust::trust_test_root();
    let cases: [(fn() -> (ApiContext, Sparse), &str); 2] =
        [(x86, "C:\\signed32.exe"), (x64, "C:\\signed64.exe")];
    for (make, guest_path) in cases {
        let (ctx, mut memory) = make();
        let w = is_wide(&memory);
        let handle = open_read(&ctx, &mut memory, DATA + 0x1000, guest_path);

        let (result, state) = verify_file(&ctx, &mut memory, None, handle, WTD_STATEACTION_VERIFY);
        assert_eq!(result, 0, "{guest_path} by hFile only");
        assert_ne!(state, 0);

        let provider = call(&ctx, &mut memory, "WTHelperProvDataFromStateData", &[u64::from(state)]);
        let signer = call(&ctx, &mut memory, "WTHelperGetProvSignerFromChain", &[provider, 0, 0, 0]);
        let cert = call(&ctx, &mut memory, "WTHelperGetProvCertFromChain", &[signer, 0]);
        let context = memory.read_u32(cert as u32 + layout(PROVIDER_CERT, w).0[1] as u32).unwrap();
        assert_eq!(
            call(&ctx, &mut memory, "CertGetNameStringW", &[u64::from(context), 4, 0, 0, u64::from(OUT), 64]),
            16
        );
        assert_eq!(read_wide(&mut memory, OUT), "OTW Test Signer");

        let d = layout(WINTRUST_DATA, w).0;
        memory.write_u32(DATA + 0x200 + d[7] as u32, WTD_STATEACTION_CLOSE).unwrap();
        assert_eq!(call(&ctx, &mut memory, "WinVerifyTrust", &[0, u64::from(DATA), u64::from(DATA + 0x200)]), 0);
        assert_eq!(call(&ctx, &mut memory, "WTHelperProvDataFromStateData", &[u64::from(state)]), 0);

        // The low two bits of a handle are the caller's (#1383).
        assert_eq!(verify_file(&ctx, &mut memory, None, handle | 1, 0).0, 0);

        let bad = open_read(&ctx, &mut memory, DATA + 0x1200, "C:\\tampered.exe");
        assert_eq!(
            verify_file(&ctx, &mut memory, None, bad, 0).0,
            u64::from(codes::TRUST_E_BAD_DIGEST)
        );

        assert_eq!(kernel32(&ctx, &mut memory, "CloseHandle", &[handle]), 1);
        assert_eq!(kernel32(&ctx, &mut memory, "CloseHandle", &[bad]), 1);
    }
    crate::win32::trust::TEST_ROOTS.with(|r| r.borrow_mut().clear());
}

#[test]
fn checking_an_open_handle_reads_from_start_and_leaves_its_position_alone() {
    let drive = TestDir::drive("wintrust-handle-pos-3071");
    std::fs::write(drive.join("signed32.exe"), SIGNED32).unwrap();

    crate::win32::trust::trust_test_root();
    let (ctx, mut memory) = x86();
    let handle = open_read(&ctx, &mut memory, DATA + 0x1000, "C:\\signed32.exe");

    assert_eq!(kernel32(&ctx, &mut memory, "SetFilePointer", &[handle, 123, 0, 0]), 123);
    assert_eq!(verify_file(&ctx, &mut memory, None, handle, 0).0, 0);
    assert_eq!(kernel32(&ctx, &mut memory, "SetFilePointer", &[handle, 0, 0, 1]), 123);

    let read_out = OUT + 0x200;
    let count_out = OUT + 0x300;
    assert_eq!(
        kernel32(&ctx, &mut memory, "ReadFile", &[handle, u64::from(read_out), 16, u64::from(count_out), 0]),
        1
    );
    assert_eq!(memory.read_u32(count_out).unwrap(), 16);
    assert_eq!(memory.read_bytes(read_out, 16).unwrap(), &SIGNED32[123..139]);

    assert_eq!(kernel32(&ctx, &mut memory, "CloseHandle", &[handle]), 1);
    crate::win32::trust::TEST_ROOTS.with(|r| r.borrow_mut().clear());
}

#[test]
fn open_handle_wins_over_the_path_and_invalid_handles_fall_back_to_it() {
    let drive = TestDir::drive("wintrust-fallback-3071");
    std::fs::write(drive.join("signed64.exe"), SIGNED64).unwrap();
    let mut tampered = SIGNED64.to_vec();
    tampered[0x400] ^= 1;
    std::fs::write(drive.join("tampered64.exe"), &tampered).unwrap();

    crate::win32::trust::trust_test_root();
    let (ctx, mut memory) = x64();
    let good = open_read(&ctx, &mut memory, DATA + 0x1000, "C:\\signed64.exe");
    let bad = open_read(&ctx, &mut memory, DATA + 0x1200, "C:\\tampered64.exe");

    // Valid hFile wins over a missing or different pcwszFilePath.
    assert_eq!(verify_file(&ctx, &mut memory, Some("C:\\missing.exe"), good, 0).0, 0);
    assert_eq!(verify_file(&ctx, &mut memory, Some("C:\\tampered64.exe"), good, 0).0, 0);
    assert_eq!(
        verify_file(&ctx, &mut memory, Some("C:\\signed64.exe"), bad, 0).0,
        u64::from(codes::TRUST_E_BAD_DIGEST)
    );

    assert_eq!(kernel32(&ctx, &mut memory, "CloseHandle", &[good]), 1);
    assert_eq!(kernel32(&ctx, &mut memory, "CloseHandle", &[bad]), 1);

    // A handle opened without read permission is not readable: falls back
    // to pcwszFilePath when given, and FILE_NOT_FOUND when none is.
    memory.write_bytes(DATA + 0x1400, &wide("C:\\tampered64.exe")).unwrap();
    let write_only = kernel32(&ctx, &mut memory, "CreateFileW", &[u64::from(DATA + 0x1400), 0x4000_0000, 3, 0, u64::from(OPEN_EXISTING), 0x80, 0]);
    assert_ne!(write_only, invalid_handle(&memory));

    // NULL, INVALID_HANDLE_VALUE, closed, write-only, or unknown handle:
    // fall back to pcwszFilePath when given, and FILE_NOT_FOUND when none is.
    for non_file in [0, invalid_handle(&memory), good, write_only, 0x1234] {
        assert_eq!(
            verify_file(&ctx, &mut memory, Some("C:\\signed64.exe"), non_file, 0).0,
            0,
            "fallback to path for hFile={non_file:#x}"
        );
        assert_eq!(
            verify_file(&ctx, &mut memory, None, non_file, 0).0,
            u64::from(codes::FILE_NOT_FOUND),
            "no path for hFile={non_file:#x}"
        );
    }
    assert_eq!(kernel32(&ctx, &mut memory, "CloseHandle", &[write_only]), 1);
    crate::win32::trust::TEST_ROOTS.with(|r| r.borrow_mut().clear());
}
