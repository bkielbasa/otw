//! NtNotifyChangeMultipleKeys and NtNotifyChangeKey (#2083): GIO's
//! g_win32_registry_key_watch finds the first in NTDLL and gets
//! STATUS_PENDING for an asynchronous watch of an open key (Microsoft's
//! documented answer while nothing has changed); the IO_STATUS_BLOCK and
//! the APC are left alone.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;

const NAME: u32 = 0x1_0100;
const OUT: u32 = 0x1_0300;
const IOSB: u32 = 0x1_0400;

/// A process of `wide` pointers with key HKCU\Software\OtwNotify2083
/// open: its context, memory and the key.
fn open(wide: bool) -> (ApiContext, Sparse, crate::win32::crt::TestDir, u32) {
    let drive = crate::win32::crt::TestDir::drive(&format!("notify2083{}", if wide { "w" } else { "n" }));
    ::std::fs::create_dir_all(drive.join("WINDOWS")).unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().needs_nt = true;
    let mut m = Sparse::new(if wide { 8 } else { 4 });
    let path: Vec<u8> = "Software\\OtwNotify2083\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    m.write_bytes(NAME, &path).unwrap();
    let created = crate::win32::dispatch_with_memory(&ctx, &mut m, "ADVAPI32.dll", &ImportName::ByName("RegCreateKeyExW".into()), &[0x8000_0001, NAME, 0, 0, 0, 0xF003F, 0, OUT, 0], 0);
    assert_eq!(created.unwrap().value, 0);
    let key = m.read_u32(OUT).unwrap();
    (ctx, m, drive, key)
}

/// GLib's call: (key, 0, NULL, NULL, apc, context, &iosb,
/// REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET, TRUE, NULL, 0,
/// asynchronous).
fn glib_watch(ctx: &ApiContext, m: &mut Sparse, key: u64, asynchronous: u64) -> u32 {
    let args = [key, 0, 0, 0, 0x7000_1000, 0x7000_2000, u64::from(IOSB), 5, 1, 0, 0, asynchronous];
    call(ctx, m, "NtNotifyChangeMultipleKeys", &args).unwrap().wide.unwrap() as u32
}

#[test]
fn ntdll_has_the_notify_calls_glib_looks_up() {
    for name in ["NtNotifyChangeMultipleKeys", "ZwNotifyChangeMultipleKeys", "NtNotifyChangeKey", "ZwNotifyChangeKey"] {
        assert!(crate::win32::has_implementation("ntdll.dll", &ImportName::ByName(name.into())), "{name}");
    }
    assert_eq!(arg_count("NtNotifyChangeMultipleKeys"), Some(12));
    assert_eq!(arg_count("NtNotifyChangeKey"), Some(10));
}

#[test]
fn an_asynchronous_watch_of_an_open_key_is_pending_and_leaves_the_status_block() {
    for wide in [false, true] {
        let (ctx, mut m, _drive, key) = open(wide);
        m.write_bytes(IOSB, &[0xCC; 16]).unwrap();
        assert_eq!(glib_watch(&ctx, &mut m, u64::from(key), 1), STATUS_PENDING, "wide {wide}");
        assert_eq!(m.read_bytes(IOSB, 16).unwrap(), [0xCC; 16]);
        // A second watch of the key while the first is pending.
        assert_eq!(glib_watch(&ctx, &mut m, u64::from(key), 1), STATUS_PENDING);
        // NtNotifyChangeKey: (key, event, apc, context, iosb, filter,
        // tree, buffer, size, asynchronous).
        let args = [u64::from(key), 0, 0x7000_1000, 0x7000_2000, u64::from(IOSB), 4, 0, 0, 0, 1];
        assert_eq!(call(&ctx, &mut m, "NtNotifyChangeKey", &args).unwrap().wide, Some(u64::from(STATUS_PENDING)));
    }
}

#[test]
fn a_watch_of_no_key_or_a_synchronous_one_is_refused() {
    let (ctx, mut m, _drive, key) = open(true);
    assert_eq!(glib_watch(&ctx, &mut m, 0x1234, 1), STATUS_INVALID_HANDLE);
    assert_eq!(glib_watch(&ctx, &mut m, 0, 1), STATUS_INVALID_HANDLE);
    // Only the low byte of the BOOLEAN counts.
    assert_eq!(glib_watch(&ctx, &mut m, u64::from(key), 0x100), STATUS_NOT_IMPLEMENTED);
    assert_eq!(glib_watch(&ctx, &mut m, u64::from(key), 0), STATUS_NOT_IMPLEMENTED);
}
