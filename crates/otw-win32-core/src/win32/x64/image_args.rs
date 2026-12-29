//! Arguments that name a module or a place in one (#2652).
//!
//! A program linked above 4 GiB without relocations runs there and is
//! known to the subsystem at a low view of the same memory, whose address
//! need not be the high one's low half (`kernel::link_base`): the module
//! handle 0x1_0000_0000 cut to 32 bits is NULL. The functions here take
//! such an argument through its low half, so the dispatch gives them the
//! low view instead. Functions that read the whole argument themselves
//! (`vmem::images::internal_address`) are not here, and neither is any
//! argument that is not an image's: by its number alone an integer with
//! something left in its upper half looks like an address up there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::memory::GuestMemory;
use crate::win32::vmem::images;
use crate::win32::ApiContext;

const GWLP_HINSTANCE: i32 = -6;
pub(super) const GCLP_HMODULE: i32 = -16;
const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u64 = 4;

/// Which arguments of `name` are module handles, resource handles or
/// addresses in a module.
fn image_args(name: &str, args: &[u64]) -> &'static [usize] {
    let second = args.get(1).map_or(0, |&value| value as i32);
    match name {
        // ── Modules ──
        "GetModuleFileNameA" | "GetModuleFileNameW" | "GetProcAddress" | "GetProcAddressForCaller" | "FreeLibrary"
        | "FreeLibraryAndExitThread" | "DisableThreadLibraryCalls" => &[0],
        "FreeLibraryWhenCallbackReturns" => &[1],
        "GetModuleHandleExA" | "GetModuleHandleExW"
            if args.first().is_some_and(|flags| flags & GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS != 0) => &[1],
        // ── Resources: the module's, and what FindResource gave ──
        "LoadResource" | "SizeofResource" => &[0, 1],
        "LockResource" | "FreeResource" => &[0],
        "LoadAcceleratorsA" | "LoadAcceleratorsW" | "LoadIconMetric" | "LoadIconWithScaleDown" | "ImageList_LoadImageA"
        | "ImageList_LoadImageW" | "CreateMappedBitmap" => &[0],
        "PlaySoundA" | "PlaySoundW" => &[1],
        "CreateToolbarEx" => &[4],
        // ── The module that owns a window, a class, an icon or a hook ──
        "CreateIcon" | "CreateCursor" | "ExtractIconA" | "ExtractIconW" | "DuplicateIcon" => &[0],
        "UnregisterClassA" | "UnregisterClassW" => &[1],
        "SetWindowsHookExA" | "SetWindowsHookExW" => &[2],
        "SetWindowLongPtrA" | "SetWindowLongPtrW" if second == GWLP_HINSTANCE => &[2],
        "SetClassLongPtrA" | "SetClassLongPtrW" if second == GCLP_HMODULE => &[2],
        _ => &[],
    }
}

/// `args` with each image address in the high view of the program at its
/// place in the low one; None where there is none (nearly every call).
pub(super) fn in_low_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<Vec<u64>> {
    if !args.iter().any(|&value| value > u64::from(u32::MAX)) {
        return None;
    }
    let mut lowered: Option<Vec<u64>> = None;
    for &index in image_args(name, args) {
        let Some(&value) = args.get(index).filter(|&&value| value > u64::from(u32::MAX)) else { continue };
        if let Some(at) = images::image_at(ctx, memory, value) {
            lowered.get_or_insert_with(|| args.to_vec())[index] = u64::from(at.low);
        }
    }
    lowered
}

/// Whether a function's result is a module's base or an address in a
/// module's image, given where the program runs: the high view of a
/// program mapped twice (#1470, `vmem::images::public_address`).
pub(super) fn returns_image_address(name: &str, args: &[u64]) -> bool {
    let index = args.get(1).map_or(0, |&value| value as i32);
    match name {
        "GetModuleHandleA" | "GetModuleHandleW" | "LoadLibraryA" | "LoadLibraryW" | "LoadLibraryExA" | "LoadLibraryExW"
        | "GetProcAddress" | "FindResourceA" | "FindResourceW" | "FindResourceExA" | "FindResourceExW" | "LoadResource"
        | "LockResource" | "ImageNtHeader" => true,
        "GetWindowLongPtrA" | "GetWindowLongPtrW" | "SetWindowLongPtrA" | "SetWindowLongPtrW" => index == GWLP_HINSTANCE,
        "GetClassLongPtrA" | "GetClassLongPtrW" | "SetClassLongPtrA" | "SetClassLongPtrW" => index == GCLP_HMODULE,
        _ => false,
    }
}

#[cfg(test)]
#[path = "image_args_tests.rs"]
mod tests;
