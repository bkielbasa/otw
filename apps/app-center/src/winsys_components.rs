//! The components' helpers on a Windows machine (or OTW), for
//! [`crate::components`] (#3051): the registry and the folders a component
//! is found by, the room on drive C:, the Authenticode check of a file
//! that is held open from the check until its installer ends, and the one
//! request for an administrator's rights.

use super::{open, quote_arg, safe_folder, start, values, wait, wide};
use crate::components::{self, Component, Elevate, Event, EventReader, Host};
use crate::error::Result;
use crate::source::Http;
use crate::upgrade::RegValue;
use std::path::Path;
use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
use windows_sys::Win32::Security::WinTrust::{
    WTHelperGetProvCertFromChain, WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData,
    WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0,
    WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceExW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, OPEN_EXISTING,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
};

/// Where an administrator may name a test source: `Source` (text) under
/// this key of `HKEY_LOCAL_MACHINE`, which only administrators can write.
const TEST_KEY: &str = "SOFTWARE\\OTW\\Components";
/// TRUST_E_NOSIGNATURE, for a signature without a signer to name.
const NO_SIGNATURE: u32 = 0x800B_0100;

fn text_value(root: HKEY, key: &str, flags: u32, name: &str) -> Option<String> {
    let key = open(root, key, flags)?;
    let found = values(key).into_iter().find_map(|(n, value)| match value {
        RegValue::Text(text) if n.eq_ignore_ascii_case(name) => Some(text),
        _ => None,
    });
    // SAFETY: opened above.
    unsafe { RegCloseKey(key) };
    found
}

/// A file held open for reading with only reading shared: until it is
/// dropped nobody can write to the file, rename it or delete it.
struct Held(isize);

impl Held {
    fn open(path: &[u16]) -> Result<Held> {
        // SAFETY: path is NUL-terminated.
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                0,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Held(handle))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: ours since open.
        unsafe { CloseHandle(self.0) };
    }
}

/// The Authenticode check of the held file at `path`: the name of its
/// signer when WinVerifyTrust accepts the signature and its chain, else
/// WinVerifyTrust's error.
fn signer(path: &[u16], held: &Held) -> std::result::Result<String, u32> {
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: path.as_ptr(),
        hFile: held.0,
        pgKnownSubject: std::ptr::null_mut(),
    };
    // SAFETY: a zeroed WINTRUST_DATA is valid (null pointers, no choice).
    let mut data: WINTRUST_DATA = unsafe { std::mem::zeroed() };
    data.cbStruct = std::mem::size_of::<WINTRUST_DATA>() as u32;
    data.dwUIChoice = WTD_UI_NONE;
    data.fdwRevocationChecks = WTD_REVOKE_NONE;
    data.dwUnionChoice = WTD_CHOICE_FILE;
    data.Anonymous = WINTRUST_DATA_0 { pFile: &mut file };
    data.dwStateAction = WTD_STATEACTION_VERIFY;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: data and what it points to live across the calls; the state
    // is closed below whatever the answer.
    let code = unsafe { WinVerifyTrust(0, &mut action, &mut data as *mut _ as *mut _) } as u32;
    let name = (code == 0)
        .then(|| {
            // SAFETY: the state WinVerifyTrust kept; each pointer is
            // checked before it is followed; the buffer has its length.
            unsafe {
                let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
                if provider.is_null() {
                    return None;
                }
                let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
                if signer.is_null() {
                    return None;
                }
                let certificate = WTHelperGetProvCertFromChain(signer, 0);
                if certificate.is_null() || (*certificate).pCert.is_null() {
                    return None;
                }
                let mut name = [0u16; 512];
                let n = CertGetNameStringW(
                    (*certificate).pCert,
                    CERT_NAME_SIMPLE_DISPLAY_TYPE,
                    0,
                    std::ptr::null(),
                    name.as_mut_ptr(),
                    name.len() as u32,
                ) as usize;
                (n > 1).then(|| String::from_utf16_lossy(&name[..n - 1]))
            }
        })
        .flatten();
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: as above.
    unsafe { WinVerifyTrust(0, &mut action, &mut data as *mut _ as *mut _) };
    match (code, name) {
        (0, Some(name)) => Ok(name),
        (0, None) => Err(NO_SIGNATURE),
        (code, _) => Err(code),
    }
}

/// This machine, for the components.
pub struct Machine;

impl Host for Machine {
    fn value(&self, key: &str, value: &str, user: bool) -> Option<String> {
        [KEY_WOW64_64KEY, KEY_WOW64_32KEY]
            .into_iter()
            .find_map(|view| text_value(HKEY_LOCAL_MACHINE, key, view, value))
            .or_else(|| user.then(|| text_value(HKEY_CURRENT_USER, key, 0, value)).flatten())
    }

    fn folders(&self, under: &str) -> Vec<String> {
        let Some(base) = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")) else {
            return Vec::new();
        };
        let Ok(entries) = std::fs::read_dir(Path::new(&base).join(under)) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    }

    fn free(&self) -> Option<u64> {
        let root = wide("C:\\");
        let mut free = 0u64;
        // SAFETY: root is NUL-terminated; free is written on success.
        let ok = unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
        (ok != 0).then_some(free)
    }

    fn test_source(&self) -> Option<String> {
        text_value(HKEY_LOCAL_MACHINE, TEST_KEY, KEY_WOW64_64KEY, "Source").filter(|s| !s.trim().is_empty())
    }

    fn run_checked(&mut self, file: &Path, component: &Component, started: &mut dyn FnMut()) -> Result<u32> {
        let name = file.display().to_string();
        let path = wide(&name);
        // Held from before the check until the installer has ended: the
        // bytes checked are the bytes that run.
        let held = Held::open(&path)?;
        components::accept(signer(&path, &held).as_ref().map(String::as_str).map_err(|code| *code), component)?;
        started();
        let process = start(&name, component.silent, false)?;
        let code = wait(process, &mut || {});
        drop(held);
        Ok(code)
    }
}

/// The page's side of the one request: this program again, elevated, as
/// the components' helper, told ids only; its results file is read while
/// it runs, and a cancel asked of this side is passed on as a file.
pub struct Elevated;

impl Elevate for Elevated {
    fn run(&mut self, ids: &[String], cancel: &dyn Fn() -> bool, report: &mut dyn FnMut(Event)) -> Result<()> {
        components::plan(ids)?;
        let exe = std::env::current_exe()?;
        let dir = std::env::temp_dir().join(format!("AppCenter-components-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let results = dir.join("results.tsv");
        let stop = dir.join("cancel");
        let args = format!(
            "{} {} {} {}",
            components::HELPER_ARG,
            quote_arg(&results.display().to_string()),
            quote_arg(&stop.display().to_string()),
            ids.join(" ")
        );
        let process = match start(&exe.display().to_string(), &args, true) {
            Ok(process) => process,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(e);
            }
        };
        let mut reader = EventReader::default();
        let mut poll = |report: &mut dyn FnMut(Event)| {
            if let Ok(text) = std::fs::read_to_string(&results) {
                for event in reader.read(&text) {
                    report(event);
                }
            }
        };
        let mut ticks = 0u32;
        wait(process, &mut || {
            if cancel() && !stop.exists() {
                let _ = std::fs::write(&stop, b"");
            }
            poll(report);
            // (A tick is 200 ms: a beat a second while it works.)
            ticks += 1;
            if ticks % 5 == 0 {
                report(Event::Beat);
            }
        });
        poll(report);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}

/// The elevated helper's side ([`components::run_helper`]): the safe
/// folder, the publishers' addresses over HTTPS with the compiled-in
/// roots, each file checked and run with its rights. Its exit code is how
/// many components were not installed.
fn run_helper(args: &components::HelperArgs) -> u32 {
    let Ok(safe) = safe_folder() else {
        return u32::MAX;
    };
    let failed = components::run_helper(args, &Http::trusted(), &mut Machine, &safe);
    let _ = std::fs::remove_dir_all(&safe);
    failed.map(|n| n as u32).unwrap_or(u32::MAX)
}

/// When this program was started for the components (the page's helper,
/// or the elevated one), does that work and gives the exit code; `None`
/// otherwise.
pub fn main() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(helper) = components::helper_args(&args) {
        return Some(run_helper(&helper).min(i32::MAX as u32) as i32);
    }
    let args = match components::parse_args(&args)? {
        Ok(args) => args,
        Err(_) => return Some(2),
    };
    // What failed is in the status file, for the page to show (as
    // `starter::main`).
    components::run(&Machine, &mut Elevated, &args);
    Some(0)
}
