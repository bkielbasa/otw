//! DllMain(DLL_PROCESS_ATTACH)'s third argument for a DLL loaded with the
//! program, against what Windows passes (#1999; `apc1999.c`, output in
//! `testdata/attach1999-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const WINDOWS: &str = include_str!("testdata/attach1999-windows.txt");

/// `dll: reserved WHAT: VALUE` in the section of `system`.
fn windows(system: &str, line: &str) -> String {
    let section = WINDOWS.split("== ").find(|section| section.starts_with(system)).unwrap();
    section.lines().find_map(|text| text.strip_prefix(&format!("{line}: "))).unwrap().to_string()
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

#[test]
fn an_imported_dll_is_given_a_context_and_a_loaded_one_null() {
    for system in ["windows-2025-x64", "windows-2025-x86", "windows-2022-x64", "windows-2022-x86"] {
        assert_eq!(windows(system, "imported: reserved is NULL"), "0", "{system}");
        assert_eq!(windows(system, "imported: reserved is in the stack"), "1", "{system}");
        assert_eq!(windows(system, "imported: reserved first argument is the entry point"), "1", "{system}");
        assert_eq!(windows(system, "loaded: reserved is NULL"), "1", "{system}");
    }
}

#[test]
fn the_x64_context_has_windows_flags_and_the_entry_point_in_rcx() {
    let context = attach_context(true, 0x1_4000_1000);
    assert_eq!(context.len(), 0x4D0);
    assert!(context.len() as u64 <= ATTACH_CONTEXT_SPACE);
    assert_eq!(format!("{:#010x}", word(&context, 0x30)), windows("windows-2025-x64", "imported: reserved ContextFlags"));
    assert_eq!(format!("{:#010x}", word(&context, 0x30)), windows("windows-2022-x64", "imported: reserved ContextFlags"));
    assert_eq!(u64::from_le_bytes(context[0x80..0x88].try_into().unwrap()), 0x1_4000_1000);
}

#[test]
fn the_x86_context_has_server_2025_flags_and_the_entry_point_in_eax() {
    let context = attach_context(false, 0x0040_1000);
    assert_eq!(context.len(), 0x2CC);
    assert_eq!(format!("{:#010x}", word(&context, 0)), windows("windows-2025-x86", "imported: reserved ContextFlags"));
    assert_eq!(word(&context, 0xB0), 0x0040_1000);
    // Eip: no RtlUserThreadStart in OTW.
    assert_eq!(word(&context, 0xB8), 0);
}
