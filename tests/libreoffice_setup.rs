//! LibreOffice's installer (the official Windows x86_64 MSI) installs
//! through Windows Installer, from an administrator's unelevated session,
//! as a user does it (#482): `msiexec /i` on the package, the user agrees
//! to elevate (User Account Control), a progress window shows the install
//! going, and a message box says it is done.
//!
//! The package keeps its 6000 files in one cabinet folder that unpacks to
//! 1.5 GB: it is unpacked a block at a time, each file written as it is
//! complete, and the package is cached without its cabinet.
//!
//! Then LibreOffice starts from the installed drive (soffice.exe starts
//! soffice.bin) and shows its Start Center.
//!
//! The installer is not distributed with OTW. Put
//! `LibreOffice_26.8.3_Win_x86-64.msi` (from
//! https://download.documentfoundation.org/libreoffice/stable/26.8.3/win/x86_64/)
//! in the repository root or in `binaries/apps/` to run this test.

#[path = "common/stubs.rs"]
mod stubs;

#[path = "common/test_dir.rs"]
mod test_dir;

use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    rc::Rc,
    time::{Duration, Instant},
};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const NAME: &str = "LibreOffice_26.8.3_Win_x86-64.msi";

fn installer() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join(NAME), root.join("binaries/apps").join(NAME)].into_iter().find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: {NAME} is not present");
    }
    found
}

/// A screenshot: its width and pixels (0xRRGGBB).
fn read_ppm(path: &Path) -> (usize, Vec<u32>) {
    let bytes = fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut fields = Vec::new();
    let mut at = 0;
    while fields.len() < 4 {
        while bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while !bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        fields.push(String::from_utf8_lossy(&bytes[start..at]).into_owned());
    }
    let width: usize = fields[1].parse().unwrap();
    let pixels = bytes[at + 1..].chunks_exact(3).map(|c| (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect();
    (width, pixels)
}

/// The pixels of a screenshot in a rectangle `[x, y, w, h]`.
fn area((width, pixels): &(usize, Vec<u32>), [x, y, w, h]: [usize; 4]) -> Vec<u32> {
    (y..y + h).flat_map(|row| (x..x + w).map(move |column| row * width + column)).map(|i| pixels[i]).collect()
}

/// Start LibreOffice from the installed `drive` in the headless runner
/// (`otw-vm --run`) and wait for its Start Center: its screenshot, the
/// runner's log and the functions it had stubbed.
fn start_center(drive: &Path) -> ((usize, Vec<u32>), String, String) {
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let (shot, log, report) = (out.join("libreoffice_start.ppm"), out.join("libreoffice_start.log"), out.join("libreoffice_stubs.txt"));
    let _ = fs::remove_file(&shot);
    let _ = fs::remove_file(&report);
    // The Start Center: a sidebar of buttons and, right of it, a grey
    // (#666666) area with the welcome picture, maximized. Waited for until
    // most of that area is grey, then the screen is taken and OTW ends.
    let script = format!("t 20; p 210 80 790 570 666666 300000 600; s {}; q", shot.display());
    let mut child = Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("Program Files/LibreOffice/program/soffice.exe"))
        .env("OTW_DRIVE_C", drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_USER", "admin")
        .env("OTW_STUB_MISSING", "1")
        .env("OTW_STUB_REPORT", &report)
        .env("OTW_INPUT", script)
        .env_remove("OTW_IDLE_EXIT")
        .env_remove("OTW_UNELEVATED")
        .env_remove("OTW_ELEVATE")
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log).unwrap())
        .spawn()
        .expect("otw-vm starts");
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(900) && child.try_wait().unwrap().is_none() {
        std::thread::sleep(Duration::from_secs(1));
    }
    let _ = child.kill();
    let _ = child.wait();
    let trace = fs::read_to_string(&log).unwrap_or_default();
    assert!(shot.is_file(), "no Start Center in 15 minutes; the runner's log ends:\n{}", tail(&trace));
    (read_ppm(&shot), trace, fs::read_to_string(&report).unwrap_or_default())
}

fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(40)..].join("\n")
}

fn accounts(drive: &std::path::Path) {
    use otw_vm::win32::security::accounts::{AccountType, Accounts};
    let mut accounts = Accounts::new([1, 2, 3]);
    accounts.iterations = 3;
    accounts.create("admin", "pw", AccountType::Administrator, &[7; 16]).unwrap();
    let sam = drive.join("WINDOWS/system32/config/SAM");
    fs::create_dir_all(sam.parent().unwrap()).unwrap();
    fs::write(sam, accounts.serialize()).unwrap();
}

#[test]
#[ignore = "runs a real installer and LibreOffice; `make test-real`"]
fn libreoffice_installs_through_msiexec_and_shows_its_start_center() {
    let Some(setup) = installer() else {
        return;
    };
    let _stubs = stubs::Watch::start();
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(1200));
        eprintln!("the installer and LibreOffice did not finish in 20 minutes");
        std::process::exit(1);
    });
    // OTW_LIBREOFFICE_DRIVE keeps the installed drive there (to start
    // LibreOffice from it afterwards).
    let keep = std::env::var_os("OTW_LIBREOFFICE_DRIVE").map(PathBuf::from);
    let drive = test_dir::TestDir::users_or_new(keep.clone(), "libreoffice");
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(&drive).unwrap();
    accounts(&drive);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_IDLE_EXIT", "30");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_USER", "admin");
    std::env::set_var("OTW_UNELEVATED", "1");
    std::env::set_var("OTW_ELEVATE", "yes");
    // The message box at the end: Enter closes it.
    let mut script = String::from("t 5");
    for _ in 0..400 {
        script.push_str("; t 3; k 13");
    }
    std::env::set_var("OTW_INPUT", script);
    fs::copy(&setup, drive.join(NAME)).unwrap();

    let started = std::time::Instant::now();
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let command = format!("msiexec /i \"C:\\{NAME}\"");
    let vm = Vm::from_drive(b"C:\\WINDOWS\\SYSTEM\\msiexec.exe", command.as_bytes(), shared).unwrap();
    let code = vm.run().expect("msiexec exits cleanly").exit_code;
    eprintln!("msiexec returned {code} after {:?}", started.elapsed());
    assert_eq!(code, 0);

    let program = drive.join("Program Files/LibreOffice/program");
    for file in ["soffice.exe", "soffice.bin", "swriter.exe", "mergedlo.dll", "bootstrap.ini"] {
        assert!(program.join(file).is_file(), "{file} was not installed");
    }
    // The whole of mergedlo.dll, from the one cabinet folder the package's
    // files are in.
    assert!(fs::metadata(program.join("mergedlo.dll")).unwrap().len() > 50 << 20);
    // The Visual C++ runtime, both of them, from the last third of the
    // 1.5 GB cabinet folder, where LZX translates no CALLs (#482): their
    // export tables are whole.
    for dir in ["WINDOWS/SYSTEM", "WINDOWS/SysWOW64"] {
        let path = drive.join(dir).join("msvcp140.dll");
        let bytes = fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        if let Err(e) = otw_vm::kernel::pe::PeImage::parse(bytes) {
            panic!("{}: {e}", path.display());
        }
    }
    // Cached without its cabinet, as Windows Installer caches it. (The
    // product's own folder beside it holds its shortcuts' icons, #38.)
    let cached: Vec<u64> = fs::read_dir(drive.join("WINDOWS/Installer")).unwrap().flatten().map(|e| e.metadata().unwrap()).filter(|m| m.is_file()).map(|m| m.len()).collect();
    assert!(cached.len() == 1 && cached[0] < 50 << 20, "the cached package: {cached:?}");
    let apps = otw_vm::shell::apps::installed("HKEY_USERS\\.DEFAULT");
    assert!(apps.iter().any(|a| a.name.starts_with("LibreOffice")), "not listed in Apps: {apps:?}");
    // The deferred reg_dlls ran regsvr32 on the SharePoint support DLLs
    // (#673), whose DllRegisterServer imports OLEAUT32's LoadTypeLib and
    // RegisterTypeLib by ordinal (#681): both registered. Their type
    // library (SYS_WIN64 in both DLLs) names the 64-bit one, registered
    // last; the 32-bit one's class is in the 32-bit view.
    let text = |path: &str| {
        otw_vm::win32::registry::query(path, "").map(|(_, data)| String::from_utf8_lossy(&data).trim_end_matches('\0').to_string())
    };
    let classes = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";
    let program_dir = "C:\\Program Files\\LibreOffice\\program";
    let typelib = format!("{classes}\\TypeLib\\{{580411ED-80EC-4834-BA1F-2EB07A49C80B}}\\0.1");
    assert_eq!(text(&typelib).as_deref(), Some("LibreOffice SharePoint Client Support Type Library v.0.1"));
    assert_eq!(text(&format!("{typelib}\\409\\win64")), Some(format!("{program_dir}\\spsupp_x64.dll")));
    let class = "CLSID\\{F1924D0C-9B35-4A46-BCDE-CFEF2CE67A17}\\InprocServer32";
    assert_eq!(text(&format!("{classes}\\{class}")), Some(format!("{program_dir}\\spsupp_x64.dll")));
    assert_eq!(text(&format!("{classes}\\WOW6432Node\\{class}")), Some(format!("{program_dir}\\spsupp_x86.dll")));
    assert_eq!(text(&format!("{classes}\\LOSPSupport.OpenDocuments\\CurVer")).as_deref(), Some("LOSPSupport.OpenDocuments.5"));

    // LibreOffice starts and shows its Start Center (#482). On the way:
    // mergedlo.dll imports from 81 DLLs; soffice.bin's pipe thread waits
    // in GetOverlappedResult off the CPU; FindFirstFile finds "." in an
    // empty folder (the extension manager's cache); libxml2's _dup'd
    // descriptors keep their files (the help's stylesheets).
    let (screen, trace, stubbed) = start_center(&drive);
    let grey = area(&screen, [210, 80, 790, 570]).into_iter().filter(|&p| p == 0x666666).count();
    assert!(grey > 790 * 570 * 8 / 10, "the Start Center's grey area: {grey} pixels\n{}", tail(&trace));
    let sidebar = area(&screen, [0, 45, 195, 520]);
    // Dark, as LibreOffice is with Windows' dark app mode (#2713), under
    // light labels.
    let brightness = |p: u32| (p >> 16) + (p >> 8 & 0xFF) + (p & 0xFF);
    let dark = sidebar.iter().filter(|&&p| brightness(p) < 3 * 0x40).count();
    let drawn = sidebar.iter().filter(|&&p| brightness(p) > 3 * 0x80).count();
    assert!(dark > sidebar.len() / 2, "the sidebar is dark: {dark} of {}", sidebar.len());
    assert!(drawn > 1000, "the sidebar's buttons (icons and labels): {drawn} light pixels");
    assert!(!trace.contains("guest execution error"), "{}", tail(&trace));
    stubs::check(stubbed.lines().filter_map(|line| line.rsplit(' ').next()));
    if keep.is_none() {
        let _ = fs::remove_dir_all(&drive);
    }
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
