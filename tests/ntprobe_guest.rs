//! A 32-bit DLL built for Windows NT run through the built-in rundll32,
//! started as a Windows 95 program starts it (#689): `NTPROBE.DLL`
//! (scripts/guests/ntprobe.c, built by scripts/build-ntprobe-guest.sh)
//! reports the process it finds itself in. On 64-bit Windows rundll32 runs
//! such a DLL under WOW64: told Windows NT (GetVersion says 6.2 to a
//! program without a manifest), NT's environment and command interpreter,
//! System32 (SysWOW64) as its system folder and the 32-bit registry view,
//! where the CLSID it writes lands under `Classes\WOW6432Node`. The same
//! DLL marked for Windows 95 (its header's versions 4.0) gets a Windows 95
//! rundll32, as before.
//!
//! Its entry `TypeLibs` asks QueryPathOfRegTypeLib for versions of a type
//! library registered as 1.2, 1.a and 3.0 (#688): Windows takes the
//! highest registered minor of the major asked for, and the newest
//! version for 0xFFFF.0xFFFF.

#[path = "common/test_dir.rs"]
mod test_dir;
#[path = "common/limited.rs"]
mod limited;

use limited::Limited;

use std::path::Path;

const NTPROBE_DLL: &[u8] = include_bytes!("../binaries/guests/NTPROBE.DLL");

/// `dll` with its header's operating system and subsystem versions set to
/// `major`.0.
fn with_versions(dll: &[u8], major: u16) -> Vec<u8> {
    let mut dll = dll.to_vec();
    let pe = u32::from_le_bytes(dll[0x3C..0x40].try_into().unwrap()) as usize;
    let optional = pe + 24;
    for at in [optional + 40, optional + 48] {
        dll[at..at + 4].copy_from_slice(&[major.to_le_bytes(), 0u16.to_le_bytes()].concat());
    }
    dll
}

/// A drive with the built-in rundll32's placeholder, NTPROBE.DLL and its
/// Windows 95 copy OLDPROBE.DLL in `C:\OTW`.
fn drive(tag: &str) -> test_dir::TestDir {
    let drive = test_dir::TestDir::new(&format!("ntprobe-{tag}"));
    std::fs::create_dir_all(drive.join("OTW")).unwrap();
    std::fs::create_dir_all(drive.join("WINDOWS/SYSTEM")).unwrap();
    std::fs::write(drive.join("WINDOWS/SYSTEM/RUNDLL32.EXE"), b"").unwrap();
    std::fs::write(drive.join("OTW/NTPROBE.DLL"), NTPROBE_DLL).unwrap();
    std::fs::write(drive.join("OTW/OLDPROBE.DLL"), with_versions(NTPROBE_DLL, 4)).unwrap();
    drive
}

/// `rundll32 C:\OTW\{dll}.DLL,{entry} C:\OTW\{dll}.TXT` in the runner, as
/// a Windows 95 program starts it: what the entry wrote, then the run's
/// output.
fn run_entry(drive: &Path, dll: &str, entry: &str) -> String {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("WINDOWS/SYSTEM/RUNDLL32.EXE"))
        .arg("--args")
        .arg(format!("C:\\OTW\\{dll}.DLL,{entry} C:\\OTW\\{dll}.TXT"))
        .env("OTW_DRIVE_C", drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env_remove("OTW_IDLE_EXIT")
        .env_remove("OTW_INPUT")
        .output_in_time();
    let report = std::fs::read_to_string(drive.join("OTW").join(format!("{dll}.TXT"))).unwrap_or_default();
    format!(
        "{report}\n----\n{dll},{entry}\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn rundll32_runs_a_dll_for_windows_nt_as_windows_nt_s_under_wow64() {
    let drive = drive("probe");
    let nt = run_entry(&drive, "NTPROBE", "Probe");
    for line in [
        "version: 6 nt=1\r\n",
        "wow64: 1\r\n",
        "comspec: C:\\WINDOWS\\system32\\cmd.exe\r\n",
        "path: C:\\WINDOWS\\system32;",
        "programfiles: C:\\Program Files (x86)\r\n",
        "system: C:\\WINDOWS\\SYSTEM32\r\n",
        "wow6432node: 1\r\n",
    ] {
        assert!(nt.contains(line), "{line:?} in\n{nt}");
    }
    let old = run_entry(&drive, "OLDPROBE", "Probe");
    for line in ["version: 4 nt=0\r\n", "wow64: 0\r\n", "comspec: C:\\WINDOWS\\SYSTEM\\CMD.EXE\r\n", "system: C:\\WINDOWS\\SYSTEM\r\n", "wow6432node: 0\r\n"] {
        assert!(old.contains(line), "{line:?} in\n{old}");
    }
    let _ = std::fs::remove_dir_all(&drive);
}

#[test]
fn query_path_of_reg_type_lib_takes_the_highest_minor_of_the_major_asked_for() {
    let drive = drive("typelibs");
    let report = run_entry(&drive, "NTPROBE", "TypeLibs");
    let expected = "1.0: C:\\OTW\\one-ten.tlb\r\n1.2: C:\\OTW\\one-two.tlb\r\n1.b: not registered\r\n2.0: not registered\r\nffff.ffff: C:\\OTW\\three.tlb\r\n";
    assert!(report.starts_with(&format!("{expected}\n----")), "{report}");
    let _ = std::fs::remove_dir_all(&drive);
}
