//! A .NET 8 console program (OtwGcStress, scripts/guests/dotnet/gcstress)
//! whose threads allocate, call the system and check their objects while
//! the GC runs (#468): every object must still hold what was put in it.
//! On the bare-metal kernel the threads run on several processors at once;
//! here, under the runner, one at a time.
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

const APP: &str = "OtwGcStress";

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
fn objects_keep_their_contents_while_threads_allocate_and_the_gc_runs() {
    let Some(folder) = program_folder() else {
        return;
    };
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(900));
        eprintln!("did not finish in 15 minutes");
        std::process::exit(1);
    });
    let drive = std::env::temp_dir().join(format!("otw-dotnet-gcstress-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(drive.join("TEMP")).unwrap();
    copy_folder(&folder, &drive.join(APP));
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_DEBUG_STRINGS", "1");
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let program = format!("C:\\{APP}\\{APP}.exe");
    // Four threads for 20 seconds (OTW_GCSTRESS_ARGS to change).
    let args = std::env::var("OTW_GCSTRESS_ARGS").unwrap_or_else(|_| "4 20".into());
    let command = format!("\"{program}\" {args}");
    let vm = Vm::from_drive(program.as_bytes(), command.as_bytes(), shared).unwrap();
    let exit = vm.run().expect("it exits").exit_code;
    // 0: every check found its object as it was left ("gcstress: done
    // errors=0" in the log).
    assert_eq!(exit, 0, "the program's exit code");
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
