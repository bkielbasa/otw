//! Shell32's plain `SHGetFileInfo` export (#2198): on Windows the same
//! function as SHGetFileInfoA (windows-oracle `nat2198.c`'s `shgfi`
//! line, testdata/nat2198-windows.txt). Double Commander (64-bit) imports
//! it by that name and stopped at its first call.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};

const ORACLE: &str = include_str!("testdata/nat2198-windows.txt");
const SHGFI_DISPLAYNAME: u64 = 0x200;

#[test]
fn the_plain_name_answers_as_shgetfileinfoa_for_64_and_32_bit_callers() {
    assert!(ORACLE.contains("shgfi plain: found, same as SHGetFileInfoA"));
    let _drive = crate::win32::crt::TestDir::drive("shgfi2198");
    for x64 in [true, false] {
        let ptr = if x64 { 8 } else { 4 };
        let ctx = ApiContext::default();
        let mut m = Sparse::new(ptr);
        m.write_bytes(0x1800, b"C:\\\0").unwrap();
        // SHFILEINFOA: hIcon, iIcon, dwAttributes, then the name.
        let name_at = 0x6000 + 8 + ptr;
        let mut names = Vec::new();
        for name in ["SHGetFileInfoA", "SHGetFileInfo"] {
            m.write_bytes(0x6000, &[0; 400]).unwrap();
            let args = [0x1800, 0, 0x6000, 352, SHGFI_DISPLAYNAME];
            let args = if x64 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.map(|a| a as u32)) };
            let outcome = SystemCalls::call(&ctx, &mut m, "SHELL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name} handled"));
            assert_eq!(outcome.value, 1, "{name}, {ptr}-byte pointers");
            names.push(crate::win32::read_cstr_at(&mut m, u64::from(name_at)));
        }
        assert!(!names[0].is_empty());
        assert_eq!(names[0], names[1], "{ptr}-byte pointers");
    }
}
