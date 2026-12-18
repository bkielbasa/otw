//! A 32-bit msvcrt.dll program's arguments (#756): ARGV32.EXE
//! (scripts/guests/argv.c, built by scripts/build-argv-guest.sh) takes
//! them from `__getmainargs`, `__wgetmainargs` and the variables `__argc`,
//! `__argv` and `__wargv`, as MinGW's and older Visual C++'s start-up code
//! does, and checks that they are the command line split as the C
//! run-time splits it (quotes, backslashes before a quote), not the whole
//! line as `argv[0]`. It then converts wide text in the C locale
//! (setlocale; wcstombs, printf's `%ls`: "C" fails past U+00FF, ".ACP"
//! best-fits, #782) and reads a variable `_putenv` set in the code page
//! with getenv, `_wgetenv` and GetEnvironmentVariableW (#783). Narrow
//! text goes wide in the locale too (mbstowcs, swprintf's `%hs`: "C"
//! gives 0x80 as U+0080, ".ACP" as the euro sign, ".OCP" in code page
//! 437, #785, #787), and sprintf, `_snprintf` format as printf does
//! (`%ls` in the locale, `%.2f`, `%I64d`, #786). Exit code: 0, else
//! 100 * the first failed check + the number failed.

use std::{cell::RefCell, rc::Rc};

use otw_vm::{vm::Vm, win32::SharedState};

const ARGV32_EXE: &[u8] = include_bytes!("../binaries/guests/ARGV32.EXE");

#[test]
fn a_32_bit_msvcrt_program_gets_its_command_line_split_into_arguments() {
    let drive = std::env::temp_dir().join(format!("otw-argv-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drive);
    std::fs::create_dir_all(drive.join("OTW")).unwrap();
    std::fs::write(drive.join("OTW/ARGV32.EXE"), ARGV32_EXE).unwrap();
    std::env::set_var("OTW_DRIVE_C", &drive);
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let line = r#""C:\OTW\ARGV32.EXE" "a b" c\"d e\\ Żółw.txt"#;
    let vm = Vm::from_drive(b"C:\\OTW\\ARGV32.EXE", line.as_bytes(), shared).unwrap();
    let code = vm.run().expect("it exits cleanly").exit_code;
    let _ = std::fs::remove_dir_all(&drive);
    assert_eq!(code, 0, "100 * first failed check + failed checks");
}
