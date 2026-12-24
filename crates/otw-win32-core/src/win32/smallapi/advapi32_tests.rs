//! ADVAPI32's SID helpers against Windows' answers to `api1941.c`
//! (testdata/api1941-windows.txt), and RegDeleteKeyValue, as a 32-bit and
//! a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, lines, put};
use crate::win32::GuestMemory;

const ADVAPI: &str = "ADVAPI32.dll";
const HKCU: u32 = 0x8000_0001;
const SID: u32 = 0x2000;
const SID2: u32 = 0x2100;
const AUTHORITY: u32 = 0x1F00;
const KEY: u32 = 0x1000;
const VALUE: u32 = 0x1100;
const SLOT: u32 = 0x1200;
const DATA: u32 = 0x1300;

fn error(ctx: &crate::win32::ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

#[test]
fn sids_are_measured_and_started_as_windows_does() {
    // "GetSidLengthRequired 0 -> 8; 2 -> 16; 15 -> 68"
    let measured: Vec<(u32, u32)> = lines("GetSidLengthRequired ")[0]["GetSidLengthRequired ".len()..]
        .split("; ")
        .map(|part| {
            let (n, length) = part.split_once(" -> ").unwrap();
            (n.parse().unwrap(), length.parse().unwrap())
        })
        .collect();
    assert_eq!(measured.len(), 3);
    let initialized = lines("InitializeSid 2 ")[0];
    let bytes = initialized.rsplit("bytes=").next().unwrap();
    let expected: Vec<u8> = (0..bytes.len() / 2).map(|i| u8::from_str_radix(&bytes[2 * i..2 * i + 2], 16).unwrap()).collect();
    for (ctx, mut m) in both() {
        for &(n, length) in &measured {
            assert_eq!(api(&ctx, &mut m, ADVAPI, "GetSidLengthRequired", &[n]), length, "{n}");
        }
        // SECURITY_NT_AUTHORITY, over bytes 0x77.
        let _ = m.write_bytes(AUTHORITY, &[0, 0, 0, 0, 0, 5]);
        let _ = m.write_bytes(SID, &[0x77; 16]);
        assert_eq!(api(&ctx, &mut m, ADVAPI, "InitializeSid", &[SID, AUTHORITY, 2]), 1);
        assert_eq!(m.read_bytes(SID, 16).unwrap(), expected);
        ctx.shared.borrow_mut().last_error = 0xDEAD;
        assert_eq!(api(&ctx, &mut m, ADVAPI, "InitializeSid", &[SID2, AUTHORITY, 16]), 0);
        assert_eq!(error(&ctx), 87);
        assert_eq!(lines("InitializeSid 16 -> ret=0 err=87").len(), 1);
    }
}

#[test]
fn equal_prefix_sid_leaves_out_the_last_subauthority() {
    for (ctx, mut m) in both() {
        let sid = |m: &mut super::super::testing::Sparse, va: u32, subs: &[u32]| {
            let mut bytes = vec![1, subs.len() as u8, 0, 0, 0, 0, 0, 5];
            bytes.extend(subs.iter().flat_map(|s| s.to_le_bytes()));
            let _ = m.write_bytes(va, &bytes);
        };
        sid(&mut m, SID, &[21, 1, 2, 1001]);
        sid(&mut m, SID2, &[21, 1, 2, 500]);
        assert_eq!(api(&ctx, &mut m, ADVAPI, "EqualPrefixSid", &[SID, SID2]), 1);
        sid(&mut m, SID2, &[21, 1, 3, 1001]);
        assert_eq!(api(&ctx, &mut m, ADVAPI, "EqualPrefixSid", &[SID, SID2]), 0);
        sid(&mut m, SID2, &[21, 1, 2]);
        assert_eq!(api(&ctx, &mut m, ADVAPI, "EqualPrefixSid", &[SID, SID2]), 0, "another count");
    }
}

#[test]
fn reg_delete_key_value_deletes_a_subkeys_value() {
    for (ctx, mut m) in both() {
        for wide in [true, false] {
            let s = if wide { "W" } else { "A" };
            put(&mut m, KEY, "Software\\OTW1941", wide);
            put(&mut m, VALUE, "v", wide);
            assert_eq!(api(&ctx, &mut m, ADVAPI, &format!("RegCreateKeyEx{s}"), &[HKCU, KEY, 0, 0, 0, 0xF003F, 0, SLOT, 0]), 0);
            let key = m.read_u32(SLOT).unwrap();
            let _ = m.write_u32(DATA, 7);
            assert_eq!(api(&ctx, &mut m, ADVAPI, &format!("RegSetValueEx{s}"), &[key, VALUE, 0, 4, DATA, 4]), 0);
            assert_eq!(api(&ctx, &mut m, ADVAPI, &format!("RegDeleteKeyValue{s}"), &[HKCU, KEY, VALUE]), 0, "{s}");
            assert_eq!(api(&ctx, &mut m, ADVAPI, &format!("RegQueryValueEx{s}"), &[key, VALUE, 0, 0, 0, 0]), 2, "{s}: gone");
            assert_eq!(api(&ctx, &mut m, ADVAPI, &format!("RegDeleteKeyValue{s}"), &[HKCU, KEY, VALUE]), 2, "{s}: not there");
            // A NULL subkey: the key's own value.
            assert_eq!(api(&ctx, &mut m, ADVAPI, &format!("RegSetValueEx{s}"), &[key, VALUE, 0, 4, DATA, 4]), 0);
            assert_eq!(api(&ctx, &mut m, ADVAPI, &format!("RegDeleteKeyValue{s}"), &[key, 0, VALUE]), 0, "{s}");
            put(&mut m, KEY, "Software\\NoSuch1941", wide);
            assert_eq!(api(&ctx, &mut m, ADVAPI, &format!("RegDeleteKeyValue{s}"), &[HKCU, KEY, VALUE]), 2, "{s}: no such key");
            api(&ctx, &mut m, ADVAPI, "RegCloseKey", &[key]);
        }
    }
}
