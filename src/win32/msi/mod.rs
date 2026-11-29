//! Windows Installer: packages (`.msi`) read and installed by OTW itself.
//!
//! - [`cfb`]: the compound file a package is.
//! - [`db`]: its tables, strings and summary information.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod cfb;
pub mod db;
pub mod cond;
pub mod format;
pub mod engine;
pub mod products;
#[cfg(test)]
pub mod testing;
#[cfg(test)]
mod engine_tests;
pub mod api;
pub mod msiexec;
