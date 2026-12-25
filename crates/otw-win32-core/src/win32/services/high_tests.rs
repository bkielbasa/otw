//! ADVAPI32's service calls of a 64-bit program whose names, structures,
//! buffers and outs are above 4 GiB (#2080): read and written at their
//! whole addresses, QUERY_SERVICE_CONFIG's and SERVICE_DESCRIPTION's
//! pointers into the buffer whole, ControlServiceEx's status at 16 of its
//! SERVICE_CONTROL_STATUS_REASON_PARAMS, and nothing written in the low
//! 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

/// A drive C: of the test's own (its registry with it).
struct Drive(std::path::PathBuf);

impl Drop for Drive {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn drive(tag: &str) -> Drive {
    let root = std::env::temp_dir().join(format!("otw-services-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("WINDOWS/SYSTEM")).unwrap();
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
    Drive(root)
}

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = pid;
        shared.token = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\Alice", true);
        shared.x64 = true;
    }
    (ctx, High::new())
}

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "ADVAPI32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(at, &units).unwrap();
    at
}

fn text(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(m, at))
}

#[test]
fn an_installers_service_calls_above_4_gib_are_whole() {
    let _drive = drive("high");
    let (ctx, mut m) = x64();
    let error = |ctx: &ApiContext| ctx.shared.borrow().last_error;
    // Each name at an address whose low half is 0.
    let database = put(&mut m, HEAP + 0x1_0000, "ServicesActive");
    let scm = call(&ctx, &mut m, "OpenSCManagerW", &[0, database, u64::from(SC_MANAGER_ALL_ACCESS)]);
    assert_ne!(scm, 0, "error {}", error(&ctx));
    let (name, display) = (put(&mut m, HEAP + 0x2_0000, "HighSvc2080"), put(&mut m, HEAP + 0x3_0000, "High Service"));
    let (path, tag) = (put(&mut m, HEAP + 0x4_0000, "C:\\Program Files\\High\\svc.exe"), HEAP + 0x5_0000);
    m.write_u32_at(tag, 0xAAAA).unwrap();
    let all = u64::from(SERVICE_ALL_ACCESS);
    let service = call(&ctx, &mut m, "CreateServiceW", &[scm, name, display, all, 0x10, 3, 1, path, 0, tag, 0, 0, 0]);
    assert_ne!(service, 0, "error {}", error(&ctx));
    assert_eq!(m.read_u32_at(tag), Some(0));
    assert_eq!(config(&find("HighSvc2080").unwrap()).unwrap().display_name, "High Service");
    assert_ne!(call(&ctx, &mut m, "OpenServiceW", &[scm, name, all]), 0);
    // QUERY_SERVICE_CONFIGW (64-bit): its string pointers at 16 and 56
    // into the buffer, whole.
    let (buffer, needed) = (HEAP + 0x6_0000, HEAP + 0x5_0010);
    assert_eq!(call(&ctx, &mut m, "QueryServiceConfigW", &[service, buffer, 0x400, needed]), 1, "error {}", error(&ctx));
    let (binary, shown) = (m.read_u64_at(buffer + 16).unwrap(), m.read_u64_at(buffer + 56).unwrap());
    assert!(binary > buffer && binary < buffer + 0x400, "{binary:#x}");
    assert_eq!((text(&mut m, binary), text(&mut m, shown)), ("C:\\Program Files\\High\\svc.exe".to_owned(), "High Service".to_owned()));
    // SERVICE_DESCRIPTIONW's pointer up there, and back into the buffer.
    let (description, info) = (put(&mut m, HEAP + 0x7_0000, "Runs high."), HEAP + 0x7_1000);
    m.write_u64_at(info, description).unwrap();
    assert_eq!(call(&ctx, &mut m, "ChangeServiceConfig2W", &[service, 1, info]), 1);
    let given = HEAP + 0x8_0000;
    assert_eq!(call(&ctx, &mut m, "QueryServiceConfig2W", &[service, 1, given, 0x200, needed]), 1);
    assert_eq!(m.read_u64_at(given), Some(given + 8));
    assert_eq!(text(&mut m, given + 8), "Runs high.");
    // SERVICE_STATUS_PROCESS: stopped.
    let status = HEAP + 0x9_0000;
    assert_eq!(call(&ctx, &mut m, "QueryServiceStatusEx", &[service, 0, status, 36, needed]), 1);
    assert_eq!((m.read_u32_at(status), m.read_u32_at(status + 4)), (Some(0x10), Some(SERVICE_STOPPED)));
    // ControlServiceExW of a service that does not run: the status at 16.
    let params = HEAP + 0xA_0000;
    m.write_bytes_at(params, &[0xAA; 52]).unwrap();
    assert_eq!(call(&ctx, &mut m, "ControlServiceExW", &[service, u64::from(SERVICE_CONTROL_STOP), 1, params]), 0);
    assert_eq!(error(&ctx), ERROR_SERVICE_NOT_ACTIVE);
    assert_eq!((m.read_u32_at(params + 16), m.read_u32_at(params + 20)), (Some(0x10), Some(SERVICE_STOPPED)));
    // The key name of its display name, its size in characters.
    let (key, size) = (HEAP + 0xB_0000, HEAP + 0xB_1000);
    m.write_u32_at(size, 0x40).unwrap();
    assert_eq!(call(&ctx, &mut m, "GetServiceKeyNameW", &[scm, display, key, size]), 1);
    assert_eq!((text(&mut m, key), m.read_u32_at(size)), ("HighSvc2080".to_owned(), Some(11)));
    assert_eq!(call(&ctx, &mut m, "DeleteService", &[service]), 1);
    assert_eq!(call(&ctx, &mut m, "CloseServiceHandle", &[service]), 1);
    assert_eq!(call(&ctx, &mut m, "CloseServiceHandle", &[scm]), 1);
    low_half_untouched(&m);
}

/// SERVICE_CONTROL_STATUS_REASON_PARAMS of a 32-bit program: its status
/// at 8, after dwReason and pszComment (the SDK's layout; it was read at
/// 12).
#[test]
fn a_32_bit_control_service_ex_writes_the_status_at_8() {
    let _drive = drive("reason32");
    let ctx = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = pid;
        shared.token = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\Alice", true);
    }
    let mut m = crate::win32::nt6::testing::Sparse::new(4);
    let call32 = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, m, "ADVAPI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
    };
    let scm = call32(&mut m, "OpenSCManagerW", &[0, 0, SC_MANAGER_ALL_ACCESS]);
    let name: Vec<u8> = "LowSvc2080".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes(0x1000, &name).unwrap();
    let path: Vec<u8> = "C:\\svc.exe".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes(0x1100, &path).unwrap();
    let service = call32(&mut m, "CreateServiceW", &[scm, 0x1000, 0x1000, SERVICE_ALL_ACCESS, 0x10, 3, 1, 0x1100, 0, 0, 0, 0, 0]);
    assert_ne!(service, 0);
    m.write_bytes(0x2000, &[0xAA; 44]).unwrap();
    assert_eq!(call32(&mut m, "ControlServiceExW", &[service, SERVICE_CONTROL_STOP, 1, 0x2000]), 0);
    assert_eq!((m.read_u32(0x2008), m.read_u32(0x200C)), (Some(0x10), Some(SERVICE_STOPPED)));
    call32(&mut m, "DeleteService", &[service]);
    call32(&mut m, "CloseServiceHandle", &[service]);
}
