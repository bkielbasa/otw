//! SHLWAPI's memory stream, registry wrappers and ordinals, as a 32-bit
//! and a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, get, lines, ordinal_count, put};
use crate::win32::GuestMemory;

const SHLWAPI: &str = "SHLWAPI.dll";
const ADVAPI: &str = "ADVAPI32.dll";
const HKCU: u32 = 0x8000_0001;
const KEY: u32 = 0x1000;
const SLOT: u32 = 0x1200;
const DATA: u32 = 0x1300;
const NAME: u32 = 0x2000;
const COUNTS: u32 = 0x2800;
const COUNTS2: u32 = 0x2900;

/// The stream is CreateStreamOnHGlobal's, which otw-win32-com serves; this
/// crate alone answers it E_NOTIMPL, so here SHCreateMemStream fails as
/// Windows' does when it cannot make one: NULL, the memory given back.
#[test]
fn a_memory_stream_is_null_when_no_stream_can_be_made() {
    for (ctx, mut m) in both() {
        let _ = m.write_bytes(DATA, b"abcdef");
        let live = ctx.shared.borrow().heap.blocks().len();
        assert_eq!(api(&ctx, &mut m, SHLWAPI, "SHCreateMemStream", &[DATA, 6]), 0);
        assert_eq!(api(&ctx, &mut m, SHLWAPI, "SHCreateMemStream", &[0, 0]), 0);
        assert_eq!(ctx.shared.borrow().heap.blocks().len(), live, "nothing kept");
    }
    assert_eq!(lines("SHCreateMemStream abcdef -> 1; NULL,0 -> 1").len(), 1);
    assert_eq!(lines("IStream_Size -> hr=0 size=6").len(), 1);
}

#[test]
fn the_ordinals_name_the_functions_and_their_arguments() {
    for (ordinal, count) in [
        (12, 2),
        (29, 1),
        (151, 3),
        (152, 3),
        (153, 3),
        (154, 3),
        (155, 2),
        (156, 2),
        (157, 2),
        (158, 2),
        (215, 3),
        (217, 3),
        (345, 3),
        (346, 3),
        (592, 2),
        (593, 2),
        (623, 1),
        (930, 4),
        (931, 4),
    ] {
        assert_eq!(ordinal_count(SHLWAPI, ordinal), Some(count), "#{ordinal}");
    }
    for ordinal in [928, 929] {
        assert!(ordinal_count(SHLWAPI, ordinal).is_some(), "#{ordinal}");
    }
    assert_eq!(super::ordinal_name(9999), None);
}

#[test]
fn registry_wrappers_are_the_reg_calls_with_less() {
    for (ctx, mut m) in both() {
        for wide in [true, false] {
            let s = if wide { "W" } else { "A" };
            put(&mut m, KEY, "Software\\OTW1941Shl", wide);
            assert_eq!(api(&ctx, &mut m, ADVAPI, &format!("RegCreateKeyEx{s}"), &[HKCU, KEY, 0, 0, 0, 0xF003F, 0, SLOT, 0]), 0);
            let key = m.read_u32(SLOT).unwrap();
            put(&mut m, KEY, "sub", wide);
            assert_eq!(api(&ctx, &mut m, ADVAPI, &format!("RegCreateKeyEx{s}"), &[key, KEY, 0, 0, 0, 0xF003F, 0, SLOT, 0]), 0);
            put(&mut m, KEY, "val", wide);
            let _ = m.write_u32(DATA, 7);
            assert_eq!(api(&ctx, &mut m, ADVAPI, &format!("RegSetValueEx{s}"), &[key, KEY, 0, 4, DATA, 4]), 0);
            // The first subkey.
            let _ = m.write_u32(COUNTS, 64);
            assert_eq!(api(&ctx, &mut m, SHLWAPI, &format!("SHEnumKeyEx{s}"), &[key, 0, NAME, COUNTS]), 0);
            assert_eq!(get(&mut m, NAME, wide), "sub");
            assert_eq!(m.read_u32(COUNTS), Some(3));
            let _ = m.write_u32(COUNTS, 64);
            assert_eq!(api(&ctx, &mut m, SHLWAPI, &format!("SHEnumKeyEx{s}"), &[key, 1, NAME, COUNTS]), 259, "no more");
            // The first value: its name, type and data.
            let _ = m.write_u32(COUNTS, 64);
            let _ = m.write_u32(COUNTS + 4, 0);
            let _ = m.write_u32(COUNTS + 8, 4);
            assert_eq!(api(&ctx, &mut m, SHLWAPI, &format!("SHEnumValue{s}"), &[key, 0, NAME, COUNTS, COUNTS + 4, DATA, COUNTS + 8]), 0);
            assert_eq!(get(&mut m, NAME, wide), "val");
            assert_eq!((m.read_u32(COUNTS + 4), m.read_u32(DATA), m.read_u32(COUNTS + 8)), (Some(4), Some(7), Some(4)));
            // The counts: as RegQueryInfoKey's.
            let _ = m.write_bytes(COUNTS, &[0; 16]);
            let _ = m.write_bytes(COUNTS2, &[0; 48]);
            assert_eq!(api(&ctx, &mut m, SHLWAPI, &format!("SHQueryInfoKey{s}"), &[key, COUNTS, COUNTS + 4, COUNTS + 8, COUNTS + 12]), 0);
            // (key, class, &its size, reserved, &subkeys, &longest subkey
            // name, &longest class, &values, &longest value name, ...)
            let c = COUNTS2;
            assert_eq!(api(&ctx, &mut m, ADVAPI, &format!("RegQueryInfoKey{s}"), &[key, 0, 0, 0, c, c + 4, c + 8, c + 12, c + 16, 0, 0, 0]), 0);
            let ours: Vec<u32> = (0..4).map(|i| m.read_u32(COUNTS + 4 * i).unwrap()).collect();
            let reg: Vec<u32> = [0, 4, 12, 16].iter().map(|&o| m.read_u32(COUNTS2 + o).unwrap()).collect();
            assert_eq!(ours, reg, "{s}");
            assert_eq!(ours[0], 1, "one subkey");
            assert_eq!(ours[2], 1, "one value");
            api(&ctx, &mut m, ADVAPI, "RegCloseKey", &[key]);
        }
    }
}
