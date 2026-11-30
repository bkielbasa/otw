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

/// Whether a program's exit code says it failed. Installers end with
/// Windows Installer's codes, some of which are not failures: the user
/// cancelled (1602, ERROR_INSTALL_USEREXIT), a restart is needed or was
/// started (3010, 1641), a newer version is installed already (1638).
pub fn exit_is_failure(code: u32) -> bool {
    !matches!(code, 0 | 1602 | 1638 | 1641 | 3010)
}

#[cfg(test)]
mod tests {
    #[test]
    fn installer_codes_that_are_not_failures() {
        for code in [0, 1602, 1638, 1641, 3010] {
            assert!(!super::exit_is_failure(code), "{code}");
        }
        for code in [1, 1603, 0xC000_0005] {
            assert!(super::exit_is_failure(code), "{code}");
        }
    }
}
