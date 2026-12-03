//! Sub-project 1 AArch64 Win32 process execution stub.

use alloc::string::String;

#[allow(dead_code)]
pub enum Ended {
    Exited(u32),
    Terminated(u32),
    Failed(String),
    Missing(otw_vm::win32::dlls::Missing),
}

pub fn run(
    _path: &str,
    _command_line: &str,
    _token: Option<otw_vm::win32::security::Token>,
) -> Ended {
    Ended::Failed(String::from("Windows programs on ARM64 come in the next milestone."))
}

pub fn report() {}

pub fn profile_report() {}
