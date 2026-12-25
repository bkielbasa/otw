//! SHELL32's suffixless SHGetPathFromIDList export is the ANSI function
//! (`sgp2015.c`, #2015): Total Commander 64-bit imports it to expand its
//! `%$LOCAL_APPDATA%`, and with a stub's 0 it went on with the variable
//! unexpanded and never reached its window.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::read_cstr;

const MEASURED: &str = include_str!("testdata/sgp2015-windows.txt");

/// The value of `key=` on the probe's line starting with `line`.
fn measured(line: &str, key: &str) -> String {
    let found = MEASURED.lines().find(|l| l.starts_with(line)).unwrap_or_else(|| panic!("{line}"));
    let word = found.split(' ').find_map(|w| w.strip_prefix(key).and_then(|w| w.strip_prefix('='))).unwrap_or_else(|| panic!("{key} in {found}"));
    word.to_string()
}

/// SHGetSpecialFolderLocation(NULL, csidl, &pidl): the list's address.
fn location(ctx: &ApiContext, memory: &mut Sparse, csidl: u32) -> u32 {
    let outcome = crate::win32::unicode::dispatch(ctx, memory, "shell32.dll", "SHGetSpecialFolderLocation", &[0, csidl, 0x100], 0);
    assert_eq!(outcome.map(|o| o.value), Some(0), "CSIDL {csidl:#x}");
    memory.read_u32(0x100).unwrap()
}

#[test]
fn the_suffixless_export_is_the_ansi_one_in_32_and_64_bit_processes() {
    // Windows: the same address as SHGetPathFromIDListA, x86 and x64.
    assert_eq!(MEASURED.lines().filter(|l| l.starts_with("export ")).count(), 2);
    for line in MEASURED.lines().filter(|l| l.starts_with("export ")) {
        assert!(line.contains("plain=1") && line.contains("plain_is_A=1") && line.contains("plain_is_W=0"), "{line}");
    }
    let import = ImportName::named("SHGetPathFromIDList");
    assert!(crate::win32::has_implementation("SHELL32.dll", &import), "a stub before (#2015)");
    assert_eq!(crate::win32::arg_count("SHELL32.dll", &import), Some(2));
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    assert_eq!(crate::win32::x64::arg_count(&ctx, "SHELL32.dll", &import), Some(2));
}

#[test]
fn the_suffixless_export_writes_what_the_ansi_one_writes() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    // A folder with a path (CSIDL_LOCAL_APPDATA, CSIDL_WINDOWS): 1, the
    // A function's bytes, one byte a letter (not UTF-16).
    for (key, csidl) in [("local_appdata", 0x1C), ("windows", 0x24)] {
        assert_eq!(measured(key, "ret"), "1");
        assert_eq!(measured(key, "same_as_A"), "1");
        assert_eq!(measured(key, "second_zero"), "0");
        let pidl = location(&ctx, &mut memory, csidl);
        memory.write_bytes(0x2000, &[0xCC; 64]).unwrap();
        memory.write_bytes(0x3000, &[0xCC; 64]).unwrap();
        assert_eq!(dispatch(&ctx, &mut memory, "SHGetPathFromIDList", &[pidl, 0x2000]).map(|o| o.value), Some(1), "{key}");
        assert_eq!(dispatch(&ctx, &mut memory, "SHGetPathFromIDListA", &[pidl, 0x3000]).map(|o| o.value), Some(1), "{key}");
        let plain = read_cstr(&mut memory, 0x2000);
        assert_eq!(plain, read_cstr(&mut memory, 0x3000), "{key}");
        assert!(plain.len() > 3 && plain[1] == b':', "{key}: {plain:?}");
    }
    // My Computer has no path: 0 and an empty string, as the A function.
    assert_eq!(measured("drives", "ret"), "0");
    assert_eq!(measured("drives", "first"), "0x00");
    let pidl = location(&ctx, &mut memory, 0x11);
    memory.write_bytes(0x2000, &[0xCC; 4]).unwrap();
    let plain = dispatch(&ctx, &mut memory, "SHGetPathFromIDList", &[pidl, 0x2000]).map(|o| o.value);
    let ansi = dispatch(&ctx, &mut memory, "SHGetPathFromIDListA", &[pidl, 0x3000]).map(|o| o.value);
    assert_eq!(plain, Some(0));
    assert_eq!(plain, ansi);
    assert_eq!(memory.read_bytes(0x2000, 1), Some(vec![0]));
}
