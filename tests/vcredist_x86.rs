//! Both Visual C++ 2015-2022 Redistributables, x64 and x86, on one drive
//! (#37, #465): as on 64-bit Windows, the 64-bit runtime goes to the
//! system folder and the 32-bit one, under the same file names, to
//! `C:\WINDOWS\SysWOW64`; the x86 packages' registry keys go to the 32-bit
//! view (`HKLM\SOFTWARE\WOW6432Node`). Installing the x86 one after the
//! x64 one leaves the 64-bit DLLs alone, a 64-bit program loads the
//! 64-bit `msvcp140.dll` and a 32-bit one the 32-bit DLL, and taking the
//! x86 one away leaves the x64 one installed.
//!
//! Neither installer is distributed with OTW. Put `vc_redist.x64.exe` and
//! `vc_redist.x86.exe` (https://aka.ms/vs/17/release/vc_redist.x86.exe)
//! in the repository root or in `binaries/apps/` to run this test.

#[path = "common/stubs.rs"]
mod stubs;

use std::{cell::RefCell, fs, path::{Path, PathBuf}, rc::Rc};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const X64: &str = "vc_redist.x64.exe";
const X86: &str = "vc_redist.x86.exe";

fn find(name: &str) -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join(name), root.join("binaries/apps").join(name)].into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {name} is not present");
    }
    found
}

fn accounts(drive: &Path) {
    use otw_vm::win32::security::accounts::{AccountType, Accounts};
    let mut accounts = Accounts::new([1, 2, 3]);
    accounts.iterations = 3;
    accounts.create("admin", "pw", AccountType::Administrator, &[7; 16]).unwrap();
    let sam = drive.join("WINDOWS/system32/config/SAM");
    fs::create_dir_all(sam.parent().unwrap()).unwrap();
    fs::write(sam, accounts.serialize()).unwrap();
}

/// Run `program` (a guest path) with `command_line`; its exit code.
fn run(program: &str, command_line: &str) -> u32 {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(program.as_bytes(), command_line.as_bytes(), shared).unwrap();
    vm.run().expect("it exits cleanly").exit_code
}

fn install(name: &str, arguments: &str) -> u32 {
    run(&format!("C:\\{name}"), &format!("\"C:\\{name}\" {arguments}"))
}

/// Burn's logs (the bundles' and their packages') in the temporary
/// folders, for a failure's message.
fn logs(drive: &Path) -> String {
    let mut text = String::new();
    for dir in [drive.join("TEMP"), drive.join("Users/admin/AppData/Local/Temp")] {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "log")).collect();
        paths.sort();
        for path in paths {
            let bytes = fs::read(&path).unwrap_or_default();
            // Package logs are UTF-16.
            let log = if bytes.starts_with(&[0xFF, 0xFE]) {
                String::from_utf16_lossy(&bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
            } else {
                String::from_utf8_lossy(&bytes).into_owned()
            };
            let tail: Vec<&str> = log.lines().rev().take(60).collect();
            text.push_str(&format!("\n==== {} ====\n", path.display()));
            for line in tail.into_iter().rev() {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    text
}

const RUNTIME: [&str; 5] = ["vcruntime140.dll", "msvcp140.dll", "msvcp140_1.dll", "msvcp140_2.dll", "concrt140.dll"];
const RUNTIMES: &str = "SOFTWARE\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes";

fn is64(path: &Path) -> bool {
    let bytes = fs::read(path).unwrap_or_else(|_| panic!("{} was not installed", path.display()));
    otw_vm::kernel::pe::PeImage::parse(bytes).unwrap().is64
}

fn installed(key: &str) -> bool {
    otw_vm::win32::registry::query(&format!("HKEY_LOCAL_MACHINE\\{key}"), "Installed").is_some_and(|(_, data)| data == 1u32.to_le_bytes())
}

#[test]
#[ignore = "runs real installers; `make test-real`"]
fn vcredist_x64_and_x86_install_side_by_side_and_both_load() {
    let (Some(x64), Some(x86)) = (find(X64), find(X86)) else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(1200));
        eprintln!("the installers did not finish in 20 minutes");
        std::process::exit(1);
    });
    let drive = std::env::temp_dir().join(format!("otw-vcredist-x86-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(&drive).unwrap();
    accounts(&drive);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_IDLE_EXIT", "40");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_USER", "admin");
    std::env::set_var("OTW_UNELEVATED", "1");
    std::env::set_var("OTW_ELEVATE", "yes");
    fs::copy(&x64, drive.join(X64)).unwrap();
    fs::copy(&x86, drive.join(X86)).unwrap();

    assert_eq!(install(X64, "/install /quiet /norestart"), 0, "{}", logs(&drive));
    assert_eq!(install(X86, "/install /quiet /norestart"), 0, "{}", logs(&drive));
    let system = drive.join("WINDOWS/SYSTEM");
    let wow64 = drive.join("WINDOWS/SysWOW64");
    for dll in RUNTIME {
        assert!(is64(&system.join(dll)), "the system folder's {dll} is still the x64 one");
        assert!(!is64(&wow64.join(dll)), "SysWOW64's {dll} is the x86 one");
    }
    // Each runtime's key in its own view.
    assert!(installed(&format!("{RUNTIMES}\\x64")), "the x64 runtime's key");
    assert!(installed(&format!("SOFTWARE\\WOW6432Node\\Microsoft\\VisualStudio\\14.0\\VC\\Runtimes\\x86")), "the x86 runtime's key in WOW6432Node");
    assert!(!installed(&format!("{RUNTIMES}\\x86")), "no x86 key in the 64-bit view");

    // Each kind of program loads its own runtime.
    for (guest, file, expect64) in [("VCRT64.EXE", "vcrt64.txt", true), ("VCRT32.EXE", "vcrt32.txt", false)] {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("binaries/guests").join(guest);
        fs::copy(&source, drive.join(guest)).unwrap();
        // (Where the unelevated administrator may write.)
        fs::create_dir_all(drive.join("ProgramData")).unwrap();
        let code = run(&format!("C:\\{guest}"), &format!("C:\\{guest} C:\\ProgramData\\{file}"));
        let report = fs::read_to_string(drive.join("ProgramData").join(file)).unwrap_or_default();
        assert_eq!(code, 0, "{guest}: {report}");
        let folder = if expect64 { "C:\\WINDOWS\\SYSTEM\\msvcp140.dll" } else { "C:\\WINDOWS\\SysWOW64\\msvcp140.dll" };
        assert!(report.lines().next().is_some_and(|l| l.eq_ignore_ascii_case(folder)), "{guest} loaded {report}");
    }

    // The x86 one goes; the x64 one stays.
    assert_eq!(install(X86, "/uninstall /quiet /norestart"), 0, "{}", logs(&drive));
    for dll in RUNTIME {
        assert!(!wow64.join(dll).exists(), "SysWOW64's {dll} was removed");
        assert!(is64(&system.join(dll)), "the x64 {dll} stays");
    }
    assert!(installed(&format!("{RUNTIMES}\\x64")));
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
