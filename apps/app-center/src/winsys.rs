//! The [`System`] of a Windows machine (or OTW): the uninstall registry
//! through ADVAPI32, installers started with `ShellExecuteExW` (which asks
//! for an administrator's rights where the installer's manifest wants
//! them) and waited for.

use crate::error::{Error, Result};
use crate::manifest::Arch;
use crate::upgrade::{InstalledApp, Launch, RegValue, Scope, System};
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, REG_DWORD, REG_EXPAND_SZ, REG_SZ,
};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const UNINSTALL: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
const UNINSTALL_32: &str = "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open(root: HKEY, path: &str, flags: u32) -> Option<HKEY> {
    let mut key: HKEY = 0;
    let path = wide(path);
    // SAFETY: path is NUL-terminated; key is written on success.
    let status = unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ | flags, &mut key) };
    (status == 0).then_some(key)
}

fn subkeys(key: HKEY) -> Vec<String> {
    let mut out = Vec::new();
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        // SAFETY: name has len characters of room.
        let status = unsafe {
            RegEnumKeyExW(
                key,
                index,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status != 0 {
            break;
        }
        out.push(String::from_utf16_lossy(&name[..len as usize]));
    }
    out
}

fn values(key: HKEY) -> Vec<(String, RegValue)> {
    let mut out = Vec::new();
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut name_len = name.len() as u32;
        let mut data = vec![0u8; 4096];
        let mut data_len = data.len() as u32;
        let mut kind = 0u32;
        // SAFETY: the buffers have the room their lengths say.
        let status = unsafe {
            RegEnumValueW(
                key,
                index,
                name.as_mut_ptr(),
                &mut name_len,
                std::ptr::null(),
                &mut kind,
                data.as_mut_ptr(),
                &mut data_len,
            )
        };
        if status == 234 {
            // ERROR_MORE_DATA: a value too long to matter here.
            continue;
        }
        if status != 0 {
            break;
        }
        let name = String::from_utf16_lossy(&name[..name_len as usize]);
        let data = &data[..(data_len as usize).min(data.len())];
        let value = match kind {
            REG_SZ | REG_EXPAND_SZ => {
                let units: Vec<u16> = data
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
                RegValue::Text(String::from_utf16_lossy(&units[..end]))
            }
            REG_DWORD if data.len() >= 4 => {
                RegValue::Dword(u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
            }
            _ => continue,
        };
        out.push((name, value));
    }
    out
}

fn read_view(
    root: HKEY,
    path: &str,
    flags: u32,
    scope: Scope,
    arch: Option<Arch>,
    out: &mut Vec<InstalledApp>,
) {
    let Some(list) = open(root, path, flags) else {
        return;
    };
    for name in subkeys(list) {
        if let Some(key) = open(list, &name, flags) {
            if let Some(app) = InstalledApp::from_values(&name, &values(key), scope, arch.clone()) {
                out.push(app);
            }
            // SAFETY: opened above.
            unsafe { RegCloseKey(key) };
        }
    }
    // SAFETY: opened above.
    unsafe { RegCloseKey(list) };
}

/// The machine's installed programs: its own view, its 32-bit view
/// (WOW6432Node) and the user's.
pub fn installed_apps() -> Vec<InstalledApp> {
    let mut out = Vec::new();
    read_view(
        HKEY_LOCAL_MACHINE,
        UNINSTALL,
        KEY_WOW64_64KEY,
        Scope::Machine,
        None,
        &mut out,
    );
    if cfg!(target_pointer_width = "64") {
        read_view(
            HKEY_LOCAL_MACHINE,
            UNINSTALL_32,
            0,
            Scope::Machine,
            Some(Arch::X86),
            &mut out,
        );
    }
    read_view(HKEY_CURRENT_USER, UNINSTALL, 0, Scope::User, None, &mut out);
    out
}

/// Runs a program through the shell and waits for it to end.
pub fn run(launch: &Launch) -> Result<u32> {
    let verb = wide("runas");
    let file = wide(&launch.program);
    let params = wide(&launch.args);
    // SAFETY: a zeroed SHELLEXECUTEINFOW is valid (all pointers null).
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    info.lpVerb = if launch.elevate {
        verb.as_ptr()
    } else {
        std::ptr::null()
    };
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = SW_SHOWNORMAL;
    // SAFETY: every string lives across the call.
    let ok = unsafe { ShellExecuteExW(&mut info) };
    if ok == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    if info.hProcess == 0 {
        return Err(Error::Http(format!(
            "{} did not start a process to wait for",
            launch.program
        )));
    }
    let mut code = 0u32;
    // SAFETY: hProcess is ours (SEE_MASK_NOCLOSEPROCESS) until closed here.
    unsafe {
        WaitForSingleObject(info.hProcess, INFINITE);
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
    }
    Ok(code)
}

/// This machine.
pub struct Windows;

impl System for Windows {
    fn installed_apps(&self) -> Vec<InstalledApp> {
        installed_apps()
    }

    fn run(&mut self, launch: &Launch) -> Result<u32> {
        run(launch)
    }
}
