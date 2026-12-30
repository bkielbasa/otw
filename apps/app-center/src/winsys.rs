//! The [`System`] of a Windows machine (or OTW): the uninstall registry
//! through ADVAPI32, installers started with `ShellExecuteExW` (which asks
//! for an administrator's rights where the installer's manifest wants
//! them) and waited for.

use crate::batch::{self, BatchEvent, ResultsReader};
use crate::error::{Error, Result};
use crate::select::Preferences;
use crate::source::{Http, Source, DEFAULT_SOURCE};
use crate::uninstall;
use crate::upgrade::{Elevated, InstalledApp, Launch, RegValue, System};
use installed_programs::{Hive, Program, Registry};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW,
    RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_DWORD,
    REG_EXPAND_SZ, REG_SZ,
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

/// The registry through ADVAPI32, for [`installed_programs`]. The
/// machine's keys are opened in the 64-bit view (KEY_WOW64_64KEY), where
/// `WOW6432Node` is the 32-bit one by name.
pub struct WinRegistry;

impl WinRegistry {
    fn open(hive: Hive, path: &str) -> Option<HKEY> {
        match hive {
            Hive::LocalMachine => open(HKEY_LOCAL_MACHINE, path, KEY_WOW64_64KEY),
            Hive::CurrentUser => open(HKEY_CURRENT_USER, path, 0),
        }
    }
}

impl Registry for WinRegistry {
    fn subkeys(&self, hive: Hive, path: &str) -> Vec<String> {
        let Some(key) = WinRegistry::open(hive, path) else {
            return Vec::new();
        };
        let out = subkeys(key);
        // SAFETY: opened above.
        unsafe { RegCloseKey(key) };
        out
    }

    fn values(&self, hive: Hive, path: &str) -> Vec<(String, RegValue)> {
        let Some(key) = WinRegistry::open(hive, path) else {
            return Vec::new();
        };
        let out = values(key);
        // SAFETY: opened above.
        unsafe { RegCloseKey(key) };
        out
    }
}

/// The machine's installed programs, as Settings → Apps lists them: its
/// own view, its 32-bit view (WOW6432Node) and the user's.
pub fn installed_programs() -> Vec<Program> {
    installed_programs::list(&WinRegistry)
}

/// [`installed_programs`], as the updater knows them.
pub fn installed_apps() -> Vec<InstalledApp> {
    installed_programs().iter().map(InstalledApp::from).collect()
}

/// Uninstalls through the shell (ShellExecuteEx, "runas" for a program
/// installed for everyone), looking at the registry through ADVAPI32.
pub struct Uninstaller;

impl uninstall::Host for Uninstaller {
    fn registry(&self) -> &dyn Registry {
        &WinRegistry
    }

    fn run(&mut self, launch: &Launch) -> Result<u32> {
        run(launch)
    }

    fn sleep(&mut self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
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
        // The repositories in the administrators' list (#1803), each index
        // checked against the key there; the plan names only which.
        let (repos, _) = crate::repos::load_file(std::path::Path::new(crate::repos::FILE));
        let catalog = crate::catalog::load(&src, &repos, true, crate::catalog::now(), &mut |_| {})?;
        Ok((src, catalog.index))
    };
    let failed = batch::run_helper(args, load, &Preferences::default(), &safe, &mut Windows);
    let _ = std::fs::remove_dir_all(&safe);
    match failed {
        Ok(failed) => failed as u32,
        Err(_) => u32::MAX,
    }
}

/// Changes the administrators' list of app repositories (#1803): this
/// program again, elevated (User Account Control asks), with
/// `--repo-change` and the change; it checks every field again and writes
/// [`crate::repos::FILE`]. `Ok` once written; [`Error::Declined`] when
/// the user said no.
pub fn change_repos_elevated(change: &crate::repos::Change) -> Result<()> {
    let exe = std::env::current_exe()?;
    let args: Vec<String> = std::iter::once("--repo-change".to_string())
        .chain(change.to_args().iter().map(|a| quote_arg(a)))
        .collect();
    let process = start(&exe.display().to_string(), &args.join(" "), true)?;
    match wait(process, &mut || {}) {
        0 => Ok(()),
        code => Err(Error::Launch(format!(
            "the list of app repositories was not changed (the helper ended with {code}; is {} damaged?)",
            crate::repos::FILE
        ))),
    }
}

/// The `--repo-change` helper's side: the change, checked, made in the
/// administrators' file. Its exit code: 0 made, 1 refused.
fn run_repo_helper(args: &[String]) -> i32 {
    let made = crate::repos::Change::from_args(args)
        .and_then(|change| crate::repos::change_file(std::path::Path::new(crate::repos::FILE), &change));
    match made {
        Ok(_) => 0,
        Err(why) => {
            eprintln!("app-center: {why}");
            1
        }
    }
}

/// When this program was started as the batch helper, does that work and
/// gives the exit code; `None` otherwise.
pub fn helper_main() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--repo-change") {
        return Some(run_repo_helper(&args[2..]));
    }
    let helper = batch::helper_args(&args)?;
    Some(run_batch_helper(&helper).min(i32::MAX as u32) as i32)
}

/// The components' helpers (#3051).
#[path = "winsys_components.rs"]
pub mod components;

/// This machine.
pub struct Windows;

/// Where `app`'s uninstall key is: the hive and the key's path.
fn uninstall_key(app: &InstalledApp) -> (Hive, String) {
    let view = uninstall::view_of(app.scope, app.arch.as_ref());
    (view.hive, format!("{}\\{}", view.path, app.key))
}

/// Sets values of an uninstall key (text and DWORD values).
fn set_values(hive: Hive, path: &str, values: &[(String, RegValue)]) -> Result<()> {
    let wpath = wide(path);
    let (root, flags) = match hive {
        Hive::LocalMachine => (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        Hive::CurrentUser => (HKEY_CURRENT_USER, 0),
    };
    let mut key: HKEY = 0;
    // SAFETY: wpath is NUL-terminated; key is written on success.
    let status = unsafe { RegOpenKeyExW(root, wpath.as_ptr(), 0, KEY_SET_VALUE | flags, &mut key) };
    if status != 0 {
        return Err(Error::Io(std::io::Error::from_raw_os_error(status as i32)));
    }
    let mut result = Ok(());
    for (name, value) in values {
        let wname = wide(name);
        let (kind, data): (u32, Vec<u8>) = match value {
            RegValue::Text(t) => (REG_SZ, wide(t).iter().flat_map(|u| u.to_le_bytes()).collect()),
            RegValue::Dword(d) => (REG_DWORD, d.to_le_bytes().to_vec()),
        };
        // SAFETY: the name is NUL-terminated and data is data.len() bytes.
        let status = unsafe {
            RegSetValueExW(key, wname.as_ptr(), 0, kind, data.as_ptr(), data.len() as u32)
        };
        if status != 0 {
            result = Err(Error::Io(std::io::Error::from_raw_os_error(status as i32)));
            break;
        }
    }
    // SAFETY: opened above.
    unsafe { RegCloseKey(key) };
    result
}

/// This user's uninstall keys.
const USER_UNINSTALL: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall";

impl System for Windows {
    fn installed_apps(&self) -> Vec<InstalledApp> {
        installed_apps()
    }

    fn create_uninstall_key(&mut self, key: &str, values: &[(String, RegValue)]) -> Result<()> {
        let path = format!("{USER_UNINSTALL}\\{key}");
        let wpath = wide(&path);
        let mut handle: HKEY = 0;
        // SAFETY: wpath is NUL-terminated; handle is written on success.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                wpath.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut handle,
                std::ptr::null_mut(),
            )
        };
        if status != 0 {
            return Err(Error::Io(std::io::Error::from_raw_os_error(status as i32)));
        }
        // SAFETY: created above.
        unsafe { RegCloseKey(handle) };
        set_values(Hive::CurrentUser, &path, values)
    }

    fn delete_uninstall_key(&mut self, key: &str) -> Result<()> {
        let wpath = wide(&format!("{USER_UNINSTALL}\\{key}"));
        // SAFETY: wpath is NUL-terminated.
        let status = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wpath.as_ptr()) };
        if status != 0 {
            return Err(Error::Io(std::io::Error::from_raw_os_error(status as i32)));
        }
        Ok(())
    }

    fn uninstall_values(&self, app: &InstalledApp) -> Vec<(String, RegValue)> {
        let (hive, path) = uninstall_key(app);
        WinRegistry.values(hive, &path)
    }

    fn set_uninstall_values(
        &mut self,
        app: &InstalledApp,
        values: &[(String, RegValue)],
    ) -> Result<()> {
        let (hive, path) = uninstall_key(app);
        set_values(hive, &path, values)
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
