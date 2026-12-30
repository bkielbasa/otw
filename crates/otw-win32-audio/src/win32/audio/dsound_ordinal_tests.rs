//! DSOUND's functions imported by ordinal (#2976): PDFsam ended with
//! "unimplemented import DSOUND.dll!#1" once a merge was done, when JavaFX's
//! media library made its DirectSound device for the sound.

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86};

/// Windows' export table (the file says of which run).
const EXPORTS: &str = include_str!("../../../../../scripts/api-inventory/exports/x64/dsound.dll.txt");

#[test]
fn each_ordinal_is_the_function_windows_has_there() {
    let mut here = 0;
    for line in EXPORTS.lines().filter(|line| !line.starts_with('#')) {
        let (ordinal, name) = line.split_once(' ').unwrap();
        let expected = super::dsound::dll_arg_count(name).is_some().then_some(name);
        assert_eq!(super::dsound::ordinal_name(ordinal.parse().unwrap()), expected, "#{ordinal}");
        here += usize::from(expected.is_some());
    }
    assert_eq!(here, 9);
    assert_eq!(super::dsound::ordinal_name(0), None);
    assert_eq!(super::dsound::ordinal_name(13), None);
}

#[test]
fn both_widths_reach_it_by_ordinal() {
    // GetDeviceID(NULL, NULL): it answers as by name, and is known to take
    // two arguments, before the call too.
    let ordinal = ImportName::Ordinal(9);
    let named = ImportName::ByName("GetDeviceID".into());
    let (ctx, mut memory) = x64();
    assert_eq!(crate::win32::x64::arg_count(&ctx, "DSOUND.dll", &ordinal), Some(2));
    let mut call = |name: &ImportName| SystemCalls::call(&ctx, &mut memory, "DSOUND.dll", name, &Args::from_wide(&[0, 0], true), 0).map(|o| o.value);
    let by_name = call(&named);
    assert!(by_name.is_some());
    assert_eq!(call(&ordinal), by_name);

    let (ctx, mut memory) = x86();
    assert_eq!(crate::win32::arg_count("DSOUND.dll", &ordinal), Some(2));
    let mut call = |name: &ImportName| SystemCalls::call(&ctx, &mut memory, "DSOUND.dll", name, &Args::from_wide(&[0, 0], false), 0).map(|o| o.value);
    let by_name = call(&named);
    assert!(by_name.is_some());
    assert_eq!(call(&ordinal), by_name);
}

/// The ordinals are DSOUND's alone: WINMM's #1 and AVRT's are not these.
#[test]
fn another_dlls_ordinals_are_not_dsounds() {
    for dll in ["WINMM.dll", "avrt.dll", "KERNEL32.dll"] {
        assert_eq!(super::function_of(dll, &ImportName::Ordinal(1)), None, "{dll}");
    }
}
