//! Firefox's full installer, `Firefox Setup.exe`, run silently with its
//! defaults: it installs the Mozilla Maintenance Service (#72) and
//! registers its accessibility proxy with regsvr32 (#74).
//!
//! The maintenance service's installer (`maintenanceservice_installer.exe`)
//! runs `maintenanceservice.exe install`, which creates the service
//! `MozillaMaintenance` through the service control manager (OpenSCManager,
//! OpenService, CreateService, QueryServiceObjectSecurity /
//! SetServiceObjectSecurity to let users start it, ChangeServiceConfig2 for
//! its description). The installer runs
//! `regsvr32.exe /s C:\Firefox\AccessibleMarshal.dll`, a 64-bit MIDL proxy
//! DLL whose DllRegisterServer calls RPCRT4's NdrDllRegisterProxy.
//!
//! The service is then started as Windows would (`sc start`, through
//! StartService): its program's StartServiceCtrlDispatcher runs
//! ServiceMain, which registers its handler, reports itself running and,
//! given no command, logs so and stops. Firefox's uninstaller takes the
//! service away again (`Uninstall.exe` of the service, which runs
//! `maintenanceservice.exe uninstall`: DeleteService).
//!
//! `Firefox Setup.exe` named by `OTW_FIREFOX_SETUP`, in the repository root or
//! `binaries/apps/`, or its unpacked files in `FIREFOX_EXTRACTED`.

#[path = "common/stubs.rs"]
mod stubs;

#[path = "common/test_dir.rs"]
mod test_dir;

use std::{cell::RefCell, fs, path::{Path, PathBuf}, rc::Rc};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::{spawn::Leftovers, SharedState}};

const NAME: &str = "Firefox Setup.exe";
const SERVICE_KEY: &str = "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\MozillaMaintenance";
/// The 32-bit installer puts the service in its program files folder,
/// Program Files (x86), as on 64-bit Windows (#483).
const SERVICE_DIR: &str = "Program Files (x86)/Mozilla Maintenance Service";

fn installer() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let given = std::env::var_os("OTW_FIREFOX_SETUP").map(PathBuf::from);
    let found = given.into_iter().chain([root.join(NAME), root.join("binaries/apps").join(NAME)]).find(|path| path.is_file());
    if found.is_none() && std::env::var_os("FIREFOX_EXTRACTED").is_none() {
        eprintln!("skipping: {NAME} is not present");
        return None;
    }
    Some(found.unwrap_or_default())
}

/// Run `program` (a path on drive C:) with `arguments`; its exit code.
fn run(program: &str, arguments: &str) -> u32 {
    run_then(program, arguments, Leftovers::Stop)
}

/// [`run`], with what it left running stopped or waited for
/// (`leftovers`, #762).
fn run_then(program: &str, arguments: &str, leftovers: Leftovers) -> u32 {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let command = format!("\"{program}\" {arguments}");
    let vm = Vm::from_drive(program.as_bytes(), command.as_bytes(), shared).unwrap();
    vm.run_then(leftovers).expect("exits cleanly").exit_code
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn string(path: &str, value: &str) -> Option<String> {
    let (_, data) = otw_vm::win32::registry::query(path, value)?;
    Some(String::from_utf8_lossy(data.strip_suffix(&[0]).unwrap_or(&data)).into_owned())
}

fn dword(path: &str, value: &str) -> Option<u32> {
    let (_, data) = otw_vm::win32::registry::query(path, value)?;
    Some(u32::from_le_bytes(data.get(..4)?.try_into().ok()?))
}

/// A text file NSIS or Mozilla wrote: UTF-16 with its BOM, or 8-bit.
fn text(path: &Path) -> String {
    let bytes = fs::read(path).unwrap_or_default();
    match bytes.strip_prefix(&[0xFF, 0xFE]) {
        Some(utf16) => String::from_utf16_lossy(&utf16.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        None => String::from_utf8_lossy(&bytes).into_owned(),
    }
}

/// The files under `dir` named `name`.
fn find_files(dir: &Path, name: &str, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            find_files(&path, name, found);
        } else if entry.file_name().to_string_lossy().eq_ignore_ascii_case(name) {
            found.push(path);
        }
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..1800 {
        if done() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    panic!("waited 15 minutes for {what}");
}

#[test]
#[ignore = "runs a real installer; `make test-real`"]
fn firefox_installs_its_maintenance_service_and_registers_its_proxy() {
    let Some(setup) = installer() else {
        return;
    };
    // Functions OTW lacks: stubbed, as on bare metal, and checked (#88).
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(2400));
        eprintln!("the installer did not finish in 40 minutes");
        std::process::exit(1);
    });
    // Under target/tmp, to look at after a failure.
    let drive = test_dir::TestDir::at(PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("otw-firefox-service-{}", std::process::id())));
    eprintln!("drive C: {}", drive.display());
    fs::create_dir_all(&drive).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_IDLE_EXIT", "30");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    // Silent, into a folder of its own, with its defaults: the
    // maintenance service too.
    let arguments = "/S /InstallDirectoryPath=C:\\Firefox";
    let code = match std::env::var_os("FIREFOX_EXTRACTED") {
        Some(unpacked) => {
            copy_dir(Path::new(&unpacked), &drive.join("TEMP/7zS"));
            run("C:\\TEMP\\7zS\\setup.exe", arguments)
        }
        None => {
            fs::copy(&setup, drive.join(NAME)).unwrap();
            run(&format!("C:\\{NAME}"), arguments)
        }
    };
    assert_eq!(code, 0);
    assert!(drive.join("Firefox/firefox.exe").is_file(), "Firefox was not installed");

    // #74: regsvr32 registered the accessibility proxy, and the log says
    // nothing went wrong.
    // (NSIS's RegisterDLL logs "Registered: <dll>" when regsvr32 exits
    // with 0, "** ERROR Registering: <dll>" otherwise.)
    let log = text(&drive.join("Firefox/install.log"));
    assert!(log.contains("Registered: C:\\Firefox\\AccessibleMarshal.dll"), "the proxy DLL was not registered:\n{log}");
    assert!(!log.contains("ERROR Registering"), "a registration failed:\n{log}");
    let classes = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";
    let proxy_class = otw_vm::win32::registry::subkeys(&format!("{classes}\\CLSID"))
        .into_iter()
        .find(|clsid| string(&format!("{classes}\\CLSID\\{clsid}\\InprocServer32"), "").is_some_and(|dll| dll.eq_ignore_ascii_case("C:\\Firefox\\AccessibleMarshal.dll")))
        .expect("AccessibleMarshal.dll's class is registered");
    assert_eq!(string(&format!("{classes}\\CLSID\\{proxy_class}\\InprocServer32"), "ThreadingModel").as_deref(), Some("Both"));
    let interfaces: Vec<String> = otw_vm::win32::registry::subkeys(&format!("{classes}\\Interface"))
        .into_iter()
        .filter(|iid| string(&format!("{classes}\\Interface\\{iid}\\ProxyStubClsid32"), "").is_some_and(|c| c.eq_ignore_ascii_case(&proxy_class)))
        .collect();
    assert!(!interfaces.is_empty(), "no interface names AccessibleMarshal.dll's class as its proxy");

    // #72: the maintenance service is installed, in the registry where
    // Windows keeps services.
    assert!(drive.join(SERVICE_DIR).join("maintenanceservice.exe").is_file(), "the service's program was not installed");
    let image = string(SERVICE_KEY, "ImagePath").expect("the service MozillaMaintenance exists");
    assert!(image.to_ascii_lowercase().contains("mozilla maintenance service\\maintenanceservice.exe"), "{image}");
    assert_eq!(dword(SERVICE_KEY, "Type"), Some(0x10), "its own process");
    assert_eq!(dword(SERVICE_KEY, "Start"), Some(3), "started on demand");
    assert_eq!(string(SERVICE_KEY, "DisplayName").as_deref(), Some("Mozilla Maintenance Service"));
    assert!(string(SERVICE_KEY, "Description").is_some_and(|d| !d.is_empty()), "its description");
    // Users may start, stop and query it (its installer changed its
    // access list: GENERIC_READ, mapped to the service's query rights).
    let user = otw_vm::win32::security::Token::user("Bob", otw_vm::win32::security::Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\Bob", false);
    assert!(otw_vm::win32::services::service_access("MozillaMaintenance", &user, 0x10 | 0x20 | 0x1 | 0x4).is_ok(), "users may not start it: {:x?}", otw_vm::win32::services::dacl_of(&otw_vm::win32::services::security("MozillaMaintenance")).map(|d| otw_vm::win32::security::acl::parse(&d)));
    let apps = otw_vm::shell::apps::installed("HKEY_USERS\\.DEFAULT");
    assert!(apps.iter().any(|a| a.name.contains("Maintenance Service")), "{apps:?}");

    // It runs as a service: StartService starts its program, whose
    // dispatcher runs ServiceMain; with no command it logs so and stops
    // with ERROR_INVALID_FUNCTION, as on Windows ("terminated with the
    // following error: Incorrect function").
    assert_eq!(run("C:\\WINDOWS\\SYSTEM\\sc.exe", "start MozillaMaintenance"), 0, "sc start");
    wait_for("the service to stop", || otw_vm::win32::services::status("MozillaMaintenance").state == 1);
    let status = otw_vm::win32::services::status("MozillaMaintenance");
    assert_eq!((status.state, status.win32_exit_code), (1, 1), "{status:?}");
    let mut logs = Vec::new();
    find_files(&drive, "maintenanceservice.log", &mut logs);
    let log = logs.iter().map(|l| text(l)).collect::<String>();
    assert!(log.contains("Not enough command line arguments to execute a service command"), "the service's log ({logs:?}):\n{log}");

    // Its uninstaller (Firefox's) takes the service away.
    // NSIS's uninstaller goes on from a copy of itself: the run waits for
    // it (#762).
    assert_eq!(run_then("C:\\Firefox\\uninstall\\helper.exe", "/S", Leftovers::Wait), 0);
    wait_for("Firefox to be removed", || !drive.join("Firefox/firefox.exe").exists());
    wait_for("the service to be deleted", || string(SERVICE_KEY, "ImagePath").is_none());
    wait_for("the service's files to go", || !drive.join(SERVICE_DIR).join("maintenanceservice.exe").exists());
    wait_for("Apps to forget it", || !otw_vm::shell::apps::installed("HKEY_USERS\\.DEFAULT").iter().any(|a| a.name.contains("Maintenance Service")));
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
