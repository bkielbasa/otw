//! Windows Installer: packages (`.msi`) read and installed by OTW itself.
//!
//! - [`cfb`]: the compound file a package is.
//! - [`db`]: its tables, strings and summary information.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub use crate::win32::cfb;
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
pub mod server;
pub mod sql;

/// Whether a program's exit code says it failed. Installers end with
/// Windows Installer's codes, some of which are not failures: the user
/// cancelled (1602, ERROR_INSTALL_USEREXIT), a restart is needed or was
/// started (3010, 1641), a newer version is installed already (1638).
pub fn exit_is_failure(code: u32) -> bool {
    !matches!(code, 0 | 1602 | 1638 | 1641 | 3010)
}

use crate::{
    kernel::pe::ImportName,
    win32::{
        advpack, compression, dlls::Answer, fdi,
        jobs::{self, Action},
        msdelta, ApiContext, ApiOutcome, GuestMemory,
    },
};

/// Installing (#401): Windows Installer (MSI.DLL, MSIEXEC.EXE), CABINET's
/// FDI and ADVPACK's INF installs, registered with the core.
pub struct Installer;

/// What `leaves` registers.
pub static DLL: Installer = Installer;

/// MSIEXEC.EXE's program, imported by the built-in stub.
const MSIEXEC: &str = "OTW_MsiExec";

/// The functions that call the program back many times, run as jobs.
static JOBS: [jobs::Api; 4] = [
    jobs::Api { dll: "cabinet.dll", name: "FDICopy", ordinal: 22, args: 7, pops: 0 },
    jobs::Api { dll: "msi.dll", name: "MsiInstallProductW", ordinal: 88, args: 2, pops: 8 },
    jobs::Api { dll: "msi.dll", name: "MsiConfigureProductExW", ordinal: 190, args: 4, pops: 16 },
    jobs::Api { dll: "msi.dll", name: "MsiConfigureProductW", ordinal: 16, args: 3, pops: 12 },
];

fn msiexec(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> ApiOutcome {
    let line = crate::win32::command_line_text(ctx, memory);
    let code = msiexec::run(ctx, memory, &line);
    ApiOutcome { value: 0, wide: None, arg_count: 0, exit_code: Some(code) }
}

impl crate::win32::dlls::Dll for Installer {
    fn name(&self) -> &'static str {
        "msi"
    }

    fn order(&self) -> u8 {
        60
    }

    fn arg_count32(&self, dll: &str, name: &str) -> Answer<usize> {
        if name == MSIEXEC {
            return Some(Some(0));
        }
        if dll.eq_ignore_ascii_case("advpack.dll") {
            return Some(advpack::arg_count(name));
        }
        if dll.eq_ignore_ascii_case("cabinet.dll") {
            return Some(fdi::arg_count(name).or_else(|| compression::arg_count(name)));
        }
        if let Some(count) = msdelta::arg_count(dll, name, false) {
            return Some(Some(count));
        }
        dll.eq_ignore_ascii_case("msi.dll").then(|| api::arg_count(name))
    }

    fn call32(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], _caller: u32) -> Answer<ApiOutcome> {
        if name == MSIEXEC {
            return Some(Some(msiexec(ctx, memory)));
        }
        if dll.eq_ignore_ascii_case("advpack.dll") {
            return Some(advpack::dispatch(ctx, memory, name, args));
        }
        if dll.eq_ignore_ascii_case("cabinet.dll") {
            if compression::arg_count(name).is_some() {
                let wide: Vec<u64> = args.iter().map(|&arg| arg.into()).collect();
                return Some(compression::call(ctx, memory, name, &wide));
            }
            return Some(fdi::dispatch(ctx, memory, name, args));
        }
        if let Some(count) = msdelta::arg_count(dll, name, false) {
            return Some(Some(msdelta::call(ctx, count)));
        }
        dll.eq_ignore_ascii_case("msi.dll").then(|| api::dispatch(ctx, memory, name, args))
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> Answer<usize> {
        // (CABINET's compression, #2588, with whole addresses.)
        if let Some(count) = compression::named(dll, name).and_then(compression::arg_count) {
            return Some(Some(count));
        }
        if let Some(count) = msdelta::arg_count(dll, name.as_str()?, true) {
            return Some(Some(count));
        }
        (name.as_str()? == MSIEXEC).then_some(Some(0))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> Answer<ApiOutcome> {
        if let Some(text) = compression::named(dll, name) {
            return Some(compression::call(ctx, memory, text, args));
        }
        if let Some(count) = msdelta::arg_count(dll, name.as_str()?, true) {
            return Some(Some(msdelta::call(ctx, count)));
        }
        (name.as_str()? == MSIEXEC).then(|| Some(msiexec(ctx, memory)))
    }

    fn ordinal_arg_count(&self, dll: &str, ordinal: u16) -> Answer<usize> {
        if let Some(named) = fdi::ordinal_name(dll, ordinal) {
            return Some(fdi::arg_count(named));
        }
        if let Some(named) = compression::ordinal_name(dll, ordinal) {
            return Some(compression::arg_count(named));
        }
        api::ordinal_name(dll, ordinal).map(api::arg_count)
    }

    fn ordinal_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, ordinal: u16, args: &[u32]) -> Answer<ApiOutcome> {
        if let Some(named) = fdi::ordinal_name(dll, ordinal) {
            return Some(fdi::dispatch(ctx, memory, named, args));
        }
        if let Some(named) = compression::ordinal_name(dll, ordinal) {
            return self.call32(ctx, memory, dll, named, args, 0);
        }
        api::ordinal_name(dll, ordinal).map(|named| api::dispatch(ctx, memory, named, args))
    }

    fn jobs(&self) -> &'static [jobs::Api] {
        &JOBS
    }

    fn builtin_is64(&self, file: &str, command_line: &[u8], directory: &[u8]) -> Option<bool> {
        file.eq_ignore_ascii_case("MSIEXEC.EXE").then(|| msiexec::package_is64(command_line, directory)).flatten()
    }

    fn start_job(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, api_name: &str, args: &[u32]) -> Option<(Option<jobs::Job>, Action)> {
        match api_name {
            "FDICopy" => Some(fdi::start(ctx, memory, args)),
            _ if JOBS.iter().any(|job| job.name == api_name) => Some(api::start(ctx, memory, api_name, args)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn installing_reaches_it_through_the_dll_registry() {
        // Windows Installer, CABINET and ADVPACK register with the core
        // (#401): by name, by ordinal, their jobs, MSIEXEC.EXE's program;
        // their handles in the leaf's state.
        use crate::kernel::pe::ImportName;
        use crate::win32::nt6::testing::{call32, x86};
        let (ctx, mut m) = x86();
        let record = call32(&ctx, &mut m, "msi.dll", "MsiCreateRecord", &[2]) as u32;
        assert_ne!(record, 0);
        assert!(ctx.shared.borrow().ext.find::<super::api::MsiState>().is_some(), "the record, in the leaf's state");
        assert_eq!(call32(&ctx, &mut m, "msi.dll", "MsiRecordGetFieldCount", &[record]), 2);
        // MsiRecordGetFieldCount by its ordinal.
        assert_eq!(crate::win32::arg_count("MSI.DLL", &ImportName::Ordinal(115)), Some(1));
        assert_eq!(crate::win32::arg_count("cabinet.dll", &ImportName::Ordinal(20)), Some(9));
        assert_eq!(crate::win32::arg_count("cabinet.dll", &ImportName::ByName("FDICreate".into())), Some(9));
        assert_eq!(crate::win32::arg_count("advpack.dll", &ImportName::ByName("RegInstall".into())), Some(3));
        assert_eq!(crate::win32::arg_count("KERNEL32.dll", &ImportName::ByName("OTW_MsiExec".into())), Some(0));
        // Not theirs: as before.
        assert_eq!(crate::win32::dlls::registry::ordinal_arg_count("kernel32.dll", 20), None);
        // FDICopy and the installs run as jobs.
        assert_eq!(crate::win32::jobs::arg_count("Start:FDICopy"), Some(1));
        assert_eq!(crate::win32::jobs::arg_count("Start:MsiInstallProductW"), Some(1));
    }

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
