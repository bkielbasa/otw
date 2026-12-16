//! The [`System`] of a Windows machine (or OTW): the uninstall registry
//! through ADVAPI32, installers started with `ShellExecuteExW` (which asks
//! for an administrator's rights where the installer's manifest wants
//! them) and waited for.

use crate::batch::{self, BatchEvent, ResultsReader};
use crate::error::{Error, Result};
use crate::manifest::Arch;
use crate::select::Preferences;
use crate::source::{Http, Source, DEFAULT_SOURCE};
use crate::upgrade::{Elevated, InstalledApp, Launch, RegValue, Scope, System};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, REG_DWORD, REG_EXPAND_SZ, REG_SZ,
};
use windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};

/// ShellExecuteEx's error when the user declined the elevation prompt.
const ERROR_CANCELLED: i32 = 1223;
/// WaitForSingleObject's "still running".
const WAIT_TIMEOUT: u32 = 258;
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

/// Starts a program through the shell; its process handle.
fn start(program: &str, args: &str, elevate: bool) -> Result<isize> {
    let verb = wide("runas");
    let file = wide(program);
    let params = wide(args);
    // SAFETY: a zeroed SHELLEXECUTEINFOW is valid (all pointers null).
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    info.lpVerb = if elevate {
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
        let e = std::io::Error::last_os_error();
        return Err(if e.raw_os_error() == Some(ERROR_CANCELLED) {
            Error::Declined
        } else {
            Error::Launch(format!("{program} could not be started: {e}"))
        });
    }
    if info.hProcess == 0 {
        return Err(Error::Launch(format!(
            "{program} did not start a process to wait for"
        )));
    }
    Ok(info.hProcess)
}

/// Waits for a process (calling `tick` every 200 ms meanwhile), closes its
/// handle and gives its exit code.
fn wait(process: isize, tick: &mut dyn FnMut()) -> u32 {
    let mut code = 0u32;
    // SAFETY: process is ours (SEE_MASK_NOCLOSEPROCESS) until closed here.
    unsafe {
        while WaitForSingleObject(process, 200) == WAIT_TIMEOUT {
            tick();
        }
        GetExitCodeProcess(process, &mut code);
        CloseHandle(process);
    }
    code
}

/// Runs a program through the shell and waits for it to end.
pub fn run(launch: &Launch) -> Result<u32> {
    let process = start(&launch.program, &launch.args, launch.elevate)?;
    Ok(wait(process, &mut || {}))
}

fn quote_arg(s: &str) -> String {
    format!("\"{}\"", s.replace('"', ""))
}

/// Runs installers that need an administrator's rights with one elevation
/// prompt: this program again, elevated, as the batch helper ([`batch`]),
/// told only the packages, versions and programs; it finds, copies and
/// checks each installer itself. Its results file is read while it runs.
pub fn run_elevated(
    items: &[Elevated],
    downloads: &Path,
    report: &mut dyn FnMut(BatchEvent),
) -> Result<()> {
    let entries: Vec<_> = items.iter().map(|i| i.entry.clone()).collect();
    let plan_text = batch::write_plan(&entries)?;
    let exe = std::env::current_exe()?;
    let dir = std::env::temp_dir().join(format!("AppCenter-batch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let plan = dir.join("plan.tsv");
    let results = dir.join("results.tsv");
    std::fs::write(&plan, plan_text)?;
    let args = format!(
        "--run-batch {} {} {}",
        quote_arg(&plan.display().to_string()),
        quote_arg(&results.display().to_string()),
        quote_arg(&downloads.display().to_string())
    );
    let process = start(&exe.display().to_string(), &args, true);
    let process = match process {
        Ok(p) => p,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    let mut reader = ResultsReader::new();
    let mut poll = |report: &mut dyn FnMut(BatchEvent)| {
        if let Ok(text) = std::fs::read_to_string(&results) {
            for event in reader.read(&text) {
                report(event);
            }
        }
    };
    wait(process, &mut || poll(report));
    poll(report);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// Who may use the helper's folder: the system and administrators, full
/// control, inherited by what is in it; nobody else (protected: nothing
/// inherited from the folder above).
const SAFE_FOLDER_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

/// A new folder only administrators can write, for the helper's copies of
/// the installers: in the Windows folder's Temp, made with
/// [`SAFE_FOLDER_SDDL`] from the start. A folder of that name that is
/// there already (someone made it first) is never used.
///
/// The DACL is what protects it, on Windows and on OTW alike: OTW holds
/// every token to it (#530) and keeps it on the drive across restarts and
/// renames (#536), so a folder made this way under `C:\ProgramData` would
/// be as safe. The Windows folder's Temp stays: only administrators may
/// make anything there in the first place, by place as well as by DACL.
fn safe_folder() -> Result<PathBuf> {
    let mut buf = [0u16; 260];
    // SAFETY: buf has the room its length says.
    let n = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err(Error::Launch(
            "the Windows folder could not be found".into(),
        ));
    }
    let base = PathBuf::from(String::from_utf16_lossy(&buf[..n])).join("Temp");
    std::fs::create_dir_all(&base)?;
    let sddl = wide(SAFE_FOLDER_SDDL);
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: sddl is NUL-terminated; descriptor is written on success.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(Error::Launch(format!(
            "the installers' folder could not be secured: {}",
            std::io::Error::last_os_error()
        )));
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let mut result = Err(Error::Launch(
        "no new folder could be made for the installers".into(),
    ));
    for attempt in 0..16 {
        let dir = base.join(format!("AppCenter-{}-{attempt}", std::process::id()));
        let name = wide(&dir.display().to_string());
        // SAFETY: name is NUL-terminated; attributes outlives the call.
        if unsafe { CreateDirectoryW(name.as_ptr(), &attributes) } != 0 {
            result = Ok(dir);
            break;
        }
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() != Some(ERROR_ALREADY_EXISTS as i32) {
            result = Err(e.into());
            break;
        }
    }
    // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
    unsafe { LocalFree(descriptor) };
    result
}

/// The batch helper's side ([`batch::run_helper`]): its own package index
/// (downloaded again, trusting the compiled-in root certificates only),
/// the safe folder, and the installers run with its rights. Its exit code
/// is how many failed.
pub fn run_batch_helper(args: &batch::HelperArgs) -> u32 {
    let safe = match safe_folder() {
        Ok(dir) => dir,
        Err(_) => return u32::MAX,
    };
    let load = || {
        let src = Source::new(DEFAULT_SOURCE, Http::trusted(), safe.join("index"));
        let (index, _) = src.index(true)?;
        Ok((src, index))
    };
    let failed = batch::run_helper(args, load, &Preferences::default(), &safe, &mut Windows);
    let _ = std::fs::remove_dir_all(&safe);
    match failed {
        Ok(failed) => failed as u32,
        Err(_) => u32::MAX,
    }
}

/// When this program was started as the batch helper, does that work and
/// gives the exit code; `None` otherwise.
pub fn helper_main() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    let helper = batch::helper_args(&args)?;
    Some(run_batch_helper(&helper).min(i32::MAX as u32) as i32)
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

    fn run_elevated(
        &mut self,
        items: &[Elevated],
        downloads: &Path,
        report: &mut dyn FnMut(BatchEvent),
    ) -> Result<()> {
        run_elevated(items, downloads, report)
    }
}
