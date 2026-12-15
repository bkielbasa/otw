//! A .NET 8 console program (OtwEh, scripts/guests/dotnet/eh) whose
//! `finally` blocks throw while an earlier exception unwinds through them,
//! collided unwinds (#437), with invariant globalization (WPF's trigger:
//! a specific culture it does not have throws, and a finally between
//! throws again). CoreCLR runs a finally from its personality routine
//! while RtlUnwindEx unwinds; the exception it throws must be dispatched
//! from the frame being unwound outwards, as on Windows. The program notes
//! which filters, finally and catch blocks ran in its report; the test
//! compares each scenario's line with what Windows printed.
//!
//! The program is self-contained (it carries Microsoft's .NET runtime),
//! so it is built, not kept in the repository: scripts/build-dotnet-guests.sh
//! puts it in target/dotnet (or name the folder with OTW_DOTNET_GUESTS).
//! Without it and without a .NET SDK to build it, the test says
//! "skipping" and passes.

use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::SharedState,
};

const APP: &str = "OtwEh";

/// The published program's folder, built if it is not there and an SDK is.
fn program_folder() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let folder = std::env::var_os("OTW_DOTNET_GUESTS").map(PathBuf::from).unwrap_or_else(|| root.join("target/dotnet")).join(APP);
    if !folder.join(format!("{APP}.exe")).is_file() {
        let built = std::process::Command::new("bash").arg(root.join("scripts/build-dotnet-guests.sh")).status().is_ok_and(|s| s.success());
        if !built || !folder.join(format!("{APP}.exe")).is_file() {
            eprintln!("skipping: {APP} is not built and there is no .NET SDK to build it");
            return None;
        }
    }
    Some(folder)
}

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
#[ignore = "runs a .NET 8 program (CoreCLR's JIT under the emulator): slow; `make test-real`"]
fn exceptions_thrown_in_finally_blocks_while_unwinding_behave_as_on_windows() {
    let Some(folder) = program_folder() else {
        return;
    };
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(600));
        eprintln!("did not finish in 10 minutes");
        std::process::exit(1);
    });
    let drive = std::env::temp_dir().join(format!("otw-dotnet-eh-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(drive.join("TEMP")).unwrap();
    copy_folder(&folder, &drive.join(APP));
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let program = format!("C:\\{APP}\\{APP}.exe");
    // OTW_DOTNET_EH_ONLY="four five": only those scenarios (for debugging).
    let only = std::env::var("OTW_DOTNET_EH_ONLY").unwrap_or_default();
    let command = format!("\"{program}\" C:\\TEMP\\report.txt {only}");
    let vm = Vm::from_drive(program.as_bytes(), command.trim_end().as_bytes(), shared).unwrap();
    let exit = vm.run().expect("it exits").exit_code;
    let report = fs::read_to_string(drive.join("TEMP/report.txt")).unwrap_or_else(|_| format!("no report (exit {exit:#x})"));
    // What .NET 8 printed on Windows (windows-latest, 2026-12-15), with the
    // runtime's own exception handling and with DOTNET_LegacyExceptionHandling=0.
    for line in ["zero: rm1BX1", "one: rm1Am2BCX2", "two: ri1m1Ai2BY2nk", "three: rm1BAm2CX2", "four: rm1Ai2Y2BX1", "five: rAX2", "six: rAX2", "seven: rx1X2k"] {
        let name = line.split(':').next().unwrap();
        if only.is_empty() || only.split(' ').any(|n| n == name) {
            assert!(report.lines().any(|l| l == line), "{line:?} in {report}");
        }
    }
    // The program exits with 0 when every scenario it ran printed what
    // Windows printed. (After a catch, CoreCLR resumes with the nonvolatile
    // registers RtlVirtualUnwind says the frames saved: without them Main's
    // own count of failures came back wrong, and it exited with 2, #450.)
    assert_eq!(exit, 0, "the exit code, as on Windows; the report: {report}");
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
