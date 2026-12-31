//! OTW's built-in C and C++ runtimes (UCRT, MSVCRT, MSVCRT20, CRTDLL, NTDLL CRT).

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

pub use win32::ucrt::register_hooks;

pub mod win32 {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    pub use otw_win32_core::win32::*;

    pub(crate) mod crt_getc;
    pub mod crt_heap64;
    pub(crate) mod crt_math64;
    pub mod cxx;
    pub mod msvcrt;
    pub(crate) mod msvcrt20;
    pub mod msvcrt64;
    pub(crate) mod ntdll_crt;
    pub mod ucrt;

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
    win32::ucrt::register_hooks();
    win32::dlls::register(&[&win32::ucrt::DLL]);
}

#[cfg(test)]
#[path = "win32/crt_getc_tests.rs"]
mod crt_getc_tests;
#[cfg(test)]
#[path = "win32/crt_heap64_tests.rs"]
mod crt_heap64_tests;
#[cfg(test)]
#[path = "win32/crt_math64_tests.rs"]
mod crt_math64_tests;
#[cfg(test)]
#[path = "win32/crt_pool_tests.rs"]
mod crt_pool_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::pe::ImportName;
    use otw_win32_core::win32::{
        dlls::{registry, Dll},
        nt6::testing::Sparse,
        route::{self, Stage},
        ApiContext,
    };

    #[test]
    fn registered_crt_hooks_and_dll_forward_calls() {
        assert_eq!(win32::ucrt::DLL.ucrt_arg_count64("strlen"), Some(1));
        assert_eq!(win32::ucrt::DLL.msvcrt20_arg_count("atol"), Some(1));
        assert!(win32::ucrt::DLL.ntdll_crt_serves64("ntdll.dll", "strlen"));
        assert!(!win32::ucrt::DLL.ntdll_crt_serves64("ntdll.dll", "fopen"));

        assert_eq!(registry::ucrt_arg_count64("strlen"), Some(1));
        assert_eq!(registry::msvcrt20_arg_count("atol"), Some(1));
        assert!(registry::ntdll_crt_serves64("ntdll.dll", "strlen"));

        let ctx = ApiContext::default();
        let mem = Sparse::new(8);
        let hooks = registry::crt();

        assert!(!hooks.in_msvcrt_call(&ctx, &mem));
        assert!(!win32::ucrt::hooks::is_adopted(&ctx));

        hooks.program_call_leave(&ctx, 1, true);
        assert!(hooks.in_msvcrt_call(&ctx, &mem));
        assert!(!win32::ucrt::hooks::is_adopted(&ctx));

        {
            let _mark = registry::program_call(&ctx, 1);
            assert!(!hooks.in_msvcrt_call(&ctx, &mem));
            assert!(!win32::ucrt::hooks::is_adopted(&ctx));
        }

        assert!(hooks.in_msvcrt_call(&ctx, &mem));
        assert!(!win32::ucrt::hooks::is_adopted(&ctx));
    }

    #[test]
    fn crt_stages_and_part_answers_route_through_registry() {
        let abs = ImportName::ByName("abs".into());
        let missing = ImportName::ByName("NoSuchCrtFunction".into());

        assert!(Stage::Ucrt.serves("ucrtbase.dll", &abs));
        assert!(Stage::Ucrt.serves("api-ms-win-crt-math-l1-1-0.dll", &abs));
        assert!(!Stage::Ucrt.serves("kernel32.dll", &abs));

        assert!(Stage::Msvcrt.serves("msvcrt.dll", &abs));
        assert!(!Stage::Msvcrt.serves("ucrtbase.dll", &abs));

        assert!(Stage::NtdllCrt64.serves("ntdll.dll", &abs));
        assert!(!Stage::NtdllCrt64.serves("ntdll.dll", &missing));
        assert!(Stage::NtdllCrt32.serves("ntdll.dll", &abs));
        assert!(!Stage::NtdllCrt32.serves("ntdll.dll", &missing));

        let (ctx64, mut mem64) = otw_win32_core::win32::nt6::testing::x64();
        let (ctx32, mut mem32) = otw_win32_core::win32::nt6::testing::x86();
        let minus_five = [(-5i32 as u32) as u64];

        assert_eq!(route::part_answers(Stage::Ucrt, &ctx64, &mut mem64, "ucrtbase.dll", &abs, &minus_five), Some(true));
        assert_eq!(route::part_answers(Stage::Ucrt, &ctx32, &mut mem32, "ucrtbase.dll", &abs, &minus_five), Some(true));
        assert_eq!(route::part_answers(Stage::Ucrt, &ctx64, &mut mem64, "ucrtbase.dll", &missing, &minus_five), Some(false));
        assert_eq!(route::part_answers(Stage::Ucrt, &ctx64, &mut mem64, "kernel32.dll", &abs, &minus_five), Some(false));

        assert_eq!(route::part_answers(Stage::Msvcrt, &ctx64, &mut mem64, "msvcrt.dll", &abs, &minus_five), Some(true));
        assert_eq!(route::part_answers(Stage::Msvcrt, &ctx32, &mut mem32, "msvcrt.dll", &abs, &minus_five), Some(true));
        assert_eq!(route::part_answers(Stage::Msvcrt, &ctx64, &mut mem64, "msvcrt.dll", &missing, &minus_five), Some(false));
        assert_eq!(route::part_answers(Stage::Msvcrt, &ctx64, &mut mem64, "kernel32.dll", &abs, &minus_five), Some(false));

        assert_eq!(route::part_answers(Stage::NtdllCrt64, &ctx64, &mut mem64, "ntdll.dll", &abs, &minus_five), Some(true));
        assert_eq!(route::part_answers(Stage::NtdllCrt64, &ctx64, &mut mem64, "ntdll.dll", &missing, &minus_five), Some(false));
        assert_eq!(route::part_answers(Stage::NtdllCrt64, &ctx64, &mut mem64, "kernel32.dll", &abs, &minus_five), Some(false));

        assert_eq!(route::part_answers(Stage::NtdllCrt32, &ctx32, &mut mem32, "ntdll.dll", &abs, &minus_five), Some(true));
        assert_eq!(route::part_answers(Stage::NtdllCrt32, &ctx32, &mut mem32, "ntdll.dll", &missing, &minus_five), Some(false));
        assert_eq!(route::part_answers(Stage::NtdllCrt32, &ctx32, &mut mem32, "kernel32.dll", &abs, &minus_five), Some(false));
    }
}
