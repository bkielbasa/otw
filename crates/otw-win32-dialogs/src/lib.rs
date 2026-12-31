//! COMDLG32's common dialogs (`comdlg32`, `filedlg`, `fontdlg`, `finddlg`,
//! `pagesetup`, `printdlg`) and OTW's built-in programs (`apps`).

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
    pub use ::otw_win32_controls::win32::{controls, menu, uxtheme};
    #[cfg(test)]
    pub use ::otw_win32_comctl::win32::{comctl32, commctrl};

    pub mod apps;
    pub mod comdlg32;
    pub mod filedlg;
    pub mod filedlg_kept;
    pub mod filedlg_place;
    pub mod fontdlg;
    pub mod fontdlg_build;
    pub mod fontdlg_lists;
    pub mod finddlg;
    pub mod pagesetup;
    pub mod printdlg;
    pub mod printdlg_ui;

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
    win32::dlls::register(&[
        &win32::apps::DLL,
        &win32::controls::DLL,
        &otw_win32_comctl::win32::comctl32::DLL,
        &otw_win32_dwrite::win32::usp10::DLL,
    ]);
}
