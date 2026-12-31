//! USER32's built-in controls and dialog manager (`controls`), menus and
//! accelerators (`menu`), and UxTheme visual styles (`uxtheme`).

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;
#[allow(unused_imports)]
#[macro_use]
extern crate otw_platform as otw_platform_macros;

pub use ::otw_platform as platform;
#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub use ::otw_win32_core::kernel;
#[allow(unused_imports)]
pub use ::otw_win32_core::{acpi, archive, audio, fat32, filesystem, ntfs, update};

pub mod win32 {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    pub use otw_win32_core::win32::*;

    pub mod controls;
    pub mod menu;
    pub mod uxtheme;

    #[allow(unused_imports)]
    use std::{
        cell::RefCell,
        collections::{HashMap, VecDeque},
        rc::Rc,
    };
    #[allow(unused_imports)]
    use crate::kernel::{
        image::Image,
        pe::{ImportName, PeImage},
        syscall::{ImportPolicy, SystemCalls},
    };
}

#[cfg(test)]
#[global_allocator]
static TEST_HEAP: otw_platform::sized::TestHeap = otw_platform::sized::TestHeap;

#[cfg(test)]
otw_win32_core::before_unit_tests! {
    win32::menu::register_hooks();
    otw_win32_crt::register_hooks();
    win32::dlls::register(&[
        &win32::controls::DLL,
        &otw_win32_dwrite::win32::usp10::DLL,
        &otw_win32_crt::win32::ucrt::DLL,
    ]);
}
