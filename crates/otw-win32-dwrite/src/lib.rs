//! DirectWrite: fonts, text layout and glyph runs (`win32::dwrite`), COLR colour glyphs (`win32::colr`),
//! and Uniscribe (`win32::usp10`), whose itemizing and breaking share DirectWrite's text analyzer;
//! and Windows' own ICU's converters (`win32::icu`), text between Unicode and the code pages.
//!
//! A DLL family outside the Win32 core (#405): it registers with the core
//! (`win32::dlls::registry`), which never names it. Its modules keep the
//! paths they had in `otw-vm` (`crate::win32::...`): this crate's `win32`
//! is the core's, with its own modules beside (a module declared here wins
//! over the glob), and `otw-vm` re-exports them where they were.

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;
// `format!`, `vec!`, ... and without std `eprintln!` and the like: the
// macros `otw-platform` exports at its root.
#[allow(unused_imports)]
#[macro_use]
extern crate otw_platform as otw_platform_macros;

/// What OTW needs from the system it runs on; every module names it `std`.
pub use ::otw_platform as platform;
#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The kernel below (the crate `otw-kernel`).
pub use ::otw_win32_core::kernel;
// The file-system/update layer beside the kernel (the crate `otw-fs`).
#[allow(unused_imports)]
pub use ::otw_win32_core::{acpi, archive, audio, fat32, filesystem, ntfs, update};

/// The Win32 environment subsystem: the core's, and this crate's modules.
pub mod win32 {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    pub use otw_win32_core::win32::*;
    #[cfg(test)]
    pub use ::otw_win32_controls::win32::controls;

    pub mod dwrite;
    pub mod colr;
    pub mod usp10;
    pub mod icu;
}

/// The tests run on a heap that, like the bare-metal kernel's, refuses a
/// block too large to give, and counts a thread's allocations (#348).
#[cfg(test)]
#[global_allocator]
static TEST_HEAP: otw_platform::sized::TestHeap = otw_platform::sized::TestHeap;

// Before `main`, as a constructor, the unit tests turn on the core's
// per-test state (`otw_win32_core::testing`: `cfg(test)` is a crate's
// own) and register this crate's DLLs, and those of the leaves it uses,
// as a `Vm` does.
#[cfg(test)]
otw_win32_core::before_unit_tests! {
    ::otw_win32_controls::win32::menu::register_hooks();
    win32::dlls::register(&[
        &win32::dwrite::DLL,
        &win32::usp10::DLL,
        &win32::icu::DLL,
        &win32::dwrite::d2d::DLL,
        &win32::controls::DLL,
    ]);
}
