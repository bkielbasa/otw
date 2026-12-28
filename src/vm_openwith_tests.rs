//! The two command lines programs show the Open with picker by (#2463),
//! run to their end: OTW's own `OpenWith.exe` and `rundll32
//! shell32.dll,OpenAs_RunDLL`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{crt::TestDir, explorer::{self, Request}, prompt};

/// Built-in program `path` run with `line` as CreateProcess starts it (for
/// a program for Windows 95, or for Windows NT): its exit code.
fn run(path: &str, line: &str, by_nt: bool) -> u32 {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    {
        let mut shared = shared.borrow_mut();
        shared.current_dir = b"C:\\Docs".to_vec();
        shared.started_by_nt = by_nt;
    }
    let vm = Vm::from_drive(path.as_bytes(), line.as_bytes(), shared).unwrap_or_else(|_| panic!("{line} starts"));
    vm.run().unwrap().exit_code
}

fn drive(tag: &str) -> TestDir {
    let drive = TestDir::drive(tag);
    crate::win32::crt::prepare_drive();
    fs::create_dir_all(drive.join("Docs")).unwrap();
    fs::write(drive.join("Docs/plan b.a41"), b"x").unwrap();
    drive
}

/// With no shell to ask, OpenWith.exe ends at once with a failure: the
/// 32-bit kinds and the 64-bit one.
#[test]
fn openwith_exe_without_a_shell_ends_with_a_failure() {
    let _drive = drive("vm-openwith");
    for (path, by_nt) in [("C:\\WINDOWS\\SYSTEM\\OpenWith.exe", false), ("C:\\WINDOWS\\SysWOW64\\OpenWith.exe", true), ("C:\\WINDOWS\\SYSTEM\\OpenWith.exe", true)] {
        assert_eq!(run(path, "OpenWith.exe \"C:\\Docs\\plan b.a41\"", by_nt), 1, "{path}, for NT {by_nt}");
        assert_eq!(explorer::take_next(), None);
    }
}

/// `rundll32 shell32.dll,OpenAs_RunDLL FILE` through rundll32's own path
/// (the DLL loaded, the entry found and called): the picker is asked for.
#[test]
fn rundll32_openas_rundll_asks_for_the_picker() {
    let _drive = drive("vm-openas");
    prompt::attach_host();
    for (path, by_nt) in [("C:\\WINDOWS\\SYSTEM\\rundll32.exe", false), ("C:\\WINDOWS\\SysWOW64\\rundll32.exe", true), ("C:\\WINDOWS\\SYSTEM\\rundll32.exe", true)] {
        for entry in ["OpenAs_RunDLL", "OpenAs_RunDLLA"] {
            for file in ["C:\\Docs\\plan b.a41", "\"C:\\Docs\\plan b.a41\""] {
                let line = format!("rundll32.exe shell32.dll,{entry} {file}");
                assert_eq!(run(path, &line, by_nt), 0, "{line}, for NT {by_nt}");
                assert_eq!(explorer::take_next(), Some(Request::OpenWith { file: "C:\\Docs\\plan b.a41".into(), exec: true }), "{line}, for NT {by_nt}");
            }
        }
    }
}
