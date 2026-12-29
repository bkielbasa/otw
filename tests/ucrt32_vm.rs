//! A 32-bit program on the Universal C Runtime (#153, #160), in the
//! headless runner: `UCRT32.EXE` (scripts/guests/ucrt32.c, built by
//! scripts/build-ucrt-guest.sh with llvm-mingw) imports ucrtbase through
//! the api-ms-win-crt-* API sets, as 32-bit Firefox does, and checks what
//! the 32-bit convention makes its own: doubles on the x87 stack, doubles
//! and 64-bit integers in two stack slots, a 32-bit `va_list`, callbacks
//! into the program, errno per thread from a failed open, and a registered
//! wait's callback on a thread of its own (#237), and `system` running the
//! command prompt `%ComSpec%` names, the 32-bit one in SysWOW64 (#659), and
//! `cmd.exe` found on its PATH, whose first folder is System32: the 32-bit
//! one too (#671). Each failed
//! check is a bit of its exit code and a line of its output.

#[path = "common/test_dir.rs"]
mod test_dir;
#[path = "common/limited.rs"]
mod limited;

use limited::Limited;

use std::fs;

const UCRT32_EXE: &[u8] = include_bytes!("../binaries/guests/UCRT32.EXE");

#[test]
fn a_32_bit_program_on_the_universal_c_runtime_runs_its_checks() {
    let drive = test_dir::TestDir::new("ucrt32");
    fs::create_dir_all(drive.join("OTW")).unwrap();
    fs::write(drive.join("OTW/UCRT32.EXE"), UCRT32_EXE).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("OTW/UCRT32.EXE"))
        .env("OTW_DRIVE_C", &drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env_remove("OTW_IDLE_EXIT")
        .env_remove("OTW_INPUT")
        .output_in_time();
    let _ = fs::remove_dir_all(&drive);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stdout.contains("ucrt32 done: 0"), "checks failed:\n{stdout}\n{stderr}");
    // The handler atexit registered runs as the program exits.
    assert!(stdout.contains("atexit ran"), "{stdout}");
    assert!(stdout.contains("guest exited with status 0x00000000"), "{stdout}\n{stderr}");
}
