//! OTW's built-in console and cmd runner.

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

pub use win32::console::register_hooks;

pub mod win32 {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    pub use otw_win32_core::win32::*;
    #[cfg(test)]
    pub use otw_win32_crt::win32::{msvcrt, msvcrt64, ucrt};

    pub mod cmd;
    pub mod console;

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
    win32::console::register_hooks();
    otw_win32_crt::register_hooks();
    win32::dlls::register(&[&win32::console::DLL, &otw_win32_crt::win32::ucrt::DLL]);
}

#[cfg(test)]
#[path = "win32/spawn_std_tests.rs"]
mod spawn_std_tests;
#[cfg(test)]
#[path = "win32/std_close_tests.rs"]
mod std_close_tests;
#[cfg(test)]
#[path = "win32/no_handle_tests.rs"]
mod no_handle_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use otw_win32_core::win32::dlls::Dll;

    #[test]
    fn registered_console_hooks_and_dll_serve_console_and_reg() {
        assert_eq!(win32::console::DLL.console_arg_count("AllocConsole"), Some(0));
        assert_eq!(win32::console::DLL.console_intercepts("AllocConsole"), true);
    }

    #[test]
    fn stage_console_and_window_proc_route_through_registry() {
        assert_eq!(win32::route::Stage::Console.serves("KERNEL32.dll", &kernel::pe::ImportName::named("AllocConsole")), true);
        let ctx = win32::ApiContext::default();
        let mut mem = win32::nt6::testing::Sparse::new(4);
        assert!(win32::dlls::registry::window_proc(&ctx, &mut mem, "OTW_ConsoleProc", 0, 0, 0, 0).is_some());
    }
}
