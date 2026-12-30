//! Cryptography: CryptoAPI (`cryptapi`, `cryptkey`), Authenticode and trust (`trust`), NT 6's WinTrust and crypt functions, DPAPI and the Credential Manager (`nt6::...`).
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
    pub use ::otw_win32_net::win32::{inet, winsock, ws2, firewall};

    pub mod cryptapi;
    pub mod cng_agree;
    pub mod cng_cipher;
    pub mod cng_context;
    pub mod cng_curve;
    pub mod cng_dsa;
    pub mod cng_crypt;
    pub mod cng_hmac;
    pub mod cng_kdf;
    pub mod cng_keys;
    pub mod crypt32_oid;
    pub mod crypt32_oidfunc;
    pub mod crypt32_private;
    pub mod crypt32_string;
    pub mod crypt32_text;
    pub mod cryptkey;
    pub mod register;
    pub mod trust;

    /// NT 6's functions: the core's, and this crate's.
    pub mod nt6 {
        #[allow(unused_imports)]
        use crate::platform as std;
        #[allow(unused_imports)]
        use crate::platform::prelude::*;
        pub use otw_win32_core::win32::nt6::*;
        pub mod wintrust;
        pub mod crypt;
        pub mod dpapi;
        pub mod credman;
        pub mod certstore;
        pub mod certctl;
        pub mod certprov;
        pub mod certreg;
        pub mod certfind;
        pub mod certkeys;
        pub mod cryptmsg;
        pub mod chain;
        pub mod catadmin;
        pub mod certprops;
        pub mod certusage;
        pub mod certtime;
        pub mod ncrypt;
        pub mod schannel;
        // VS Code's certificate calls (#2197).
        pub mod certverify;
        // PKCS #12 files (#2634).
        pub mod pfx;
        // WinSCard with no reader (#2954).
        pub mod scard;

        // What the core's `nt6` imports for its children (`super::...`).
        #[allow(unused_imports)]
        use std::collections::{HashMap, HashSet};
        #[allow(unused_imports)]
        use crate::{
            kernel::pe::ImportName,
            win32::{ApiContext, ApiOutcome, GuestMemory},
        };
    }

    // What the core's `win32` imports for its children (`super::...`).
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
    win32::dlls::register(&[
        &win32::winsock::DLL,
        &win32::cryptapi::DLL,
    ]);
}
