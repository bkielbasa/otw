//! NTDLL's image header helpers on an image of the test's own, and
//! RtlLengthRequiredSid against Windows' answers to `conf2229.c`
//! (testdata/conf2229-windows-x64.txt), as a 32-bit and a 64-bit program
//! call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, Sparse};
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("../testdata/conf2229-windows-x64.txt");
const NTDLL: &str = "ntdll.dll";
const BASE: u32 = 0x10_0000;
const SIZE: u32 = 0x8000;
const LFANEW: u32 = 0x80;

/// An image at BASE with its headers (PE32+ when `wide`), an import
/// directory at RVA 0x2010 (0x28 bytes, in .rdata: file offset 0x610)
/// and relocations at RVA 0x3000 (0x40 bytes, in .reloc: 0x800).
fn image(m: &mut Sparse, wide: bool) {
    let _ = m.write_bytes(BASE, &vec![0; 0x1000]);
    let _ = m.write_bytes(BASE, b"MZ");
    let _ = m.write_u32(BASE + 0x3C, LFANEW);
    let nt = BASE + LFANEW;
    let _ = m.write_bytes(nt, b"PE\0\0");
    let optional_size: u16 = if wide { 0xF0 } else { 0xE0 };
    let _ = m.write_bytes(nt + 6, &3u16.to_le_bytes());
    let _ = m.write_bytes(nt + 20, &optional_size.to_le_bytes());
    let optional = nt + 24;
    let _ = m.write_bytes(optional, &(if wide { 0x20Bu16 } else { 0x10B }).to_le_bytes());
    let (count_at, table) = if wide { (optional + 108, optional + 112) } else { (optional + 92, optional + 96) };
    let _ = m.write_u32(count_at, 16);
    for (entry, rva, size) in [(1u32, 0x2010u32, 0x28u32), (5, 0x3000, 0x40)] {
        let _ = m.write_u32(table + 8 * entry, rva);
        let _ = m.write_u32(table + 8 * entry + 4, size);
    }
    let sections = optional + u32::from(optional_size);
    for (index, (address, raw)) in [(0x1000u32, 0x400u32), (0x2000, 0x600), (0x3000, 0x800)].into_iter().enumerate() {
        let header = sections + 40 * index as u32;
        let _ = m.write_u32(header + 8, 0x800);
        let _ = m.write_u32(header + 12, address);
        let _ = m.write_u32(header + 16, 0x200);
        let _ = m.write_u32(header + 20, raw);
    }
}

#[test]
fn the_nt_headers_are_found_where_the_dos_header_says() {
    for (ctx, mut m) in both() {
        let wide = m.1 == 8;
        image(&mut m, wide);
        assert_eq!(api(&ctx, &mut m, NTDLL, "RtlImageNtHeader", &[BASE]), BASE + LFANEW);
        assert_eq!(api(&ctx, &mut m, NTDLL, "RtlImageNtHeader", &[0]), 0);
        let _ = m.write_bytes(BASE + LFANEW, b"PX");
        assert_eq!(api(&ctx, &mut m, NTDLL, "RtlImageNtHeader", &[BASE]), 0, "no PE signature");
        image(&mut m, wide);
        let _ = m.write_bytes(BASE, b"X");
        assert_eq!(api(&ctx, &mut m, NTDLL, "RtlImageNtHeader", &[BASE]), 0, "no MZ");
        assert_eq!(api(&ctx, &mut m, NTDLL, "RtlImageNtHeader", &[BASE + SIZE]), 0, "zeros");
    }
}

#[test]
fn a_directory_is_its_rva_in_an_image_and_its_raw_data_in_a_file() {
    const SIZE_OUT: u32 = 0x9000;
    for (ctx, mut m) in both() {
        let wide = m.1 == 8;
        image(&mut m, wide);
        let entry = |m: &mut Sparse, base: u32, as_image: u32, entry: u32| {
            let _ = m.write_u32(SIZE_OUT, 0xDEAD);
            let at = api(&ctx, m, NTDLL, "RtlImageDirectoryEntryToData", &[base, as_image, entry, SIZE_OUT]);
            (at, m.read_u32(SIZE_OUT).unwrap())
        };
        assert_eq!(entry(&mut m, BASE, 1, 1), (BASE + 0x2010, 0x28));
        assert_eq!(entry(&mut m, BASE, 0, 1), (BASE + 0x610, 0x28));
        assert_eq!(entry(&mut m, BASE, 1, 5), (BASE + 0x3000, 0x40));
        assert_eq!(entry(&mut m, BASE, 0, 5), (BASE + 0x800, 0x40));
        for missing in [0, 2, 15, 16, 200] {
            assert_eq!(entry(&mut m, BASE, 1, missing), (0, 0xDEAD), "entry {missing}");
            assert_eq!(entry(&mut m, BASE, 0, missing), (0, 0xDEAD), "entry {missing}");
        }
        assert_eq!(entry(&mut m, 0, 1, 1), (0, 0xDEAD));
        assert_eq!(entry(&mut m, BASE + 1, 1, 1), (BASE + 0x2010, 0x28), "a data file's handle");
    }
}

#[test]
fn a_sids_length_is_8_and_4_for_each_sub_authority() {
    let mut checked = 0;
    for (ctx, mut m) in both() {
        for line in WINDOWS.lines().filter_map(|l| l.strip_prefix("rtl RtlLengthRequiredSid ")) {
            let (count, length) = line.split_once(": ").unwrap();
            assert_eq!(api(&ctx, &mut m, NTDLL, "RtlLengthRequiredSid", &[count.parse().unwrap()]).to_string(), length, "{line}");
            checked += 1;
        }
    }
    assert_eq!(checked, 16);
}
