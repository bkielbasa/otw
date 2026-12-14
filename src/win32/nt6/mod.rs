//! Functions of Windows Vista and 7 (NT 6): the core's
//! (`otw_win32_core::win32::nt6`), re-exported, and the DLL families'
//! below (WinHTTP, WinINet's, IP Helper, URLMON, WinTrust, CRYPT32's
//! stores), which keep their `super::...` paths.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub use otw_win32_core::win32::nt6::*;

// What the core's `nt6` module imports for its children (`super::...`).
#[allow(unused_imports)]
use std::collections::{HashMap, HashSet};
#[allow(unused_imports)]
use crate::{
    kernel::pe::ImportName,
    win32::{ApiContext, ApiOutcome, GuestMemory},
};

pub(crate) mod crypt;
pub(crate) mod inet;
pub(crate) mod iphlp;
pub(crate) mod net;
pub(crate) mod urlmon;
pub(crate) mod winhttp;
pub(crate) mod wintrust;
