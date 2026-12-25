//! NtOpenSymbolicLinkObject on the names in `\Device` (#1894), replayed
//! against what `msys1894.c link` printed on Windows
//! (`testdata/msys1894-windows.txt`, Server 2025 x64; Server 2022 and the
//! x86 builds printed the same). The MSYS2 runtime asks it of a device's
//! native name to learn whether the device is there: a device object is
//! no link (STATUS_OBJECT_TYPE_MISMATCH), so it is; with
//! STATUS_OBJECT_NAME_NOT_FOUND bash said "/dev/null: No such device or
//! address".

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/msys1894-windows.txt");
const OUT: u32 = 0x1000;
const ATTRIBUTES: u32 = 0x1100;
const NAME: u32 = 0x1200;
const TEXT: u32 = 0x1300;

/// OBJECT_ATTRIBUTES naming `name`, OBJ_CASE_INSENSITIVE, no root.
fn attributes(memory: &mut Sparse, name: &str) -> u64 {
    let ptr = memory.ptr_size() as usize;
    let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    memory.write_bytes(TEXT, &units).unwrap();
    let mut string = vec![0u8; 2 * ptr];
    string[..2].copy_from_slice(&(units.len() as u16).to_le_bytes());
    string[2..4].copy_from_slice(&(units.len() as u16 + 2).to_le_bytes());
    string[ptr..ptr + 4].copy_from_slice(&TEXT.to_le_bytes());
    memory.write_bytes(NAME, &string).unwrap();
    let mut head = vec![0u8; 6 * ptr];
    head[..4].copy_from_slice(&(6 * ptr as u32).to_le_bytes());
    head[2 * ptr..2 * ptr + 4].copy_from_slice(&NAME.to_le_bytes());
    head[3 * ptr..3 * ptr + 4].copy_from_slice(&0x40u32.to_le_bytes());
    memory.write_bytes(ATTRIBUTES, &head).unwrap();
    u64::from(ATTRIBUTES)
}

/// Windows' `link NAME access N: status S ...` lines for names in
/// `\Device`: (name, access, status). (Not `\Device\Serial0`: the
/// runner has a serial port, OTW has none.)
fn device_lines() -> Vec<(String, u64, u32)> {
    WINDOWS
        .lines()
        .filter_map(|line| line.strip_prefix("link "))
        .filter(|rest| rest[..7].eq_ignore_ascii_case("\\device") && !rest.starts_with("\\Device\\Serial0 "))
        .map(|rest| {
            let (name, tail) = rest.split_once(" access ").unwrap();
            let (access, tail) = tail.split_once(": status 0x").unwrap();
            (name.to_string(), access.parse().unwrap(), u32::from_str_radix(&tail[..8], 16).unwrap())
        })
        .collect()
}

#[test]
fn device_objects_are_no_links_as_on_windows() {
    let lines = device_lines();
    assert!(lines.len() >= 16, "the \\Device lines: {lines:?}");
    for ptr in [8, 4] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        ctx.shared.borrow_mut().needs_nt = true;
        let mut memory = Sparse::new(ptr);
        for (name, access, status) in &lines {
            let a = attributes(&mut memory, name);
            let _ = memory.write_bytes(OUT, &[0x34, 0x12, 0, 0, 0, 0, 0, 0]);
            let got = crate::win32::nt::call(&ctx, &mut memory, "NtOpenSymbolicLinkObject", &[u64::from(OUT), *access, a]).unwrap().wide.unwrap() as u32;
            assert_eq!(got, *status, "{name} access {access} ({ptr}-byte pointers)");
        }
    }
}
