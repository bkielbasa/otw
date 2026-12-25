//! MSI.DLL's argument counts the Win32 metadata showed wrong (#2207): a
//! 32-bit stdcall function pops its arguments' stack dwords, so ESP after
//! the call is 4 past the return address plus 4 for each.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::abi32::call_return;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::x86;

/// Where a 32-bit program's ESP is after its call of `msi.dll!name` with
/// `args` on its stack, ESP at the return address at 0x0010_0000.
fn esp_after(name: &str, args: &[u32]) -> u64 {
    let (ctx, mut m) = x86();
    let import = ImportName::ByName(name.into());
    assert_eq!(SystemCalls::arg_count(&ctx, "msi.dll", &import), Some(args.len()), "{name}: the stack slots read");
    let outcome = SystemCalls::call(&ctx, &mut m, "msi.dll", &import, &Args::narrow(args), 0).unwrap_or_else(|| panic!("{name} not handled"));
    call_return(0x0010_0000, &outcome).2
}

fn popped(n: u64) -> u64 {
    0x0010_0000 + 4 + 4 * n
}

#[test]
fn msi_get_language_pops_its_session_handle() {
    assert_eq!(esp_after("MsiGetLanguage", &[0x1234]), popped(1));
}

#[test]
fn msi_determine_applicable_patches_pops_three() {
    // (package path, count, patch info)
    assert_eq!(esp_after("MsiDetermineApplicablePatchesW", &[0x2000, 0, 0x3000]), popped(3));
}

#[test]
fn msi_get_patch_info_ex_pops_seven() {
    // (patch, product, sid, context, property, buffer, &length)
    assert_eq!(esp_after("MsiGetPatchInfoExW", &[0x2000, 0x2100, 0, 1, 0x2200, 0x2300, 0x2400]), popped(7));
}
