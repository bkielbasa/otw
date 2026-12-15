//! A .NET 8 WPF program (OtwWpf, scripts/guests/dotnet/wpf) on the
//! runner (#58): CoreCLR, WPF's native libraries (wpfgfx_cor3 on its
//! software renderer, DirectWriteForwarder over OTW's DirectWrite) and its
//! first window: a TextBlock, shapes and a button. The program writes what
//! happened to a report file.
//!
//! WPF does not show its window on OTW yet: this test pins how far it
//! gets. Every piece of WPF text goes through DirectWrite's text analyzer
//! (#439): with it, the program's text is measured and its layout ends.
//!
//! The program is self-contained (it carries Microsoft's .NET runtime), so
//! it is built, not kept in the repository: scripts/build-dotnet-guests.sh
//! puts it in target/dotnet (or name the folder with OTW_DOTNET_GUESTS).
//! Without it and without a .NET SDK to build it, the test says "skipping"
//! and passes.

use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use otw_vm::{vm::{NestedLauncher, Vm}, win32::SharedState};

const APP: &str = "OtwWpf";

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
#[ignore = "runs a .NET 8 WPF program (CoreCLR's JIT under the emulator): slow; `make test-real`"]
fn a_wpf_program_measures_its_text_with_directwrite() {
    let Some(folder) = program_folder() else {
        return;
    };
    std::env::set_var("OTW_STUB_MISSING", "1");
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(900));
        eprintln!("did not finish in 15 minutes");
        std::process::exit(1);
    });
    let drive = std::env::temp_dir().join(format!("otw-dotnet-wpf-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(drive.join("TEMP")).unwrap();
    copy_folder(&folder, &drive.join(APP));
    let fonts = std::env::var_os("OTW_FONTS_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fonts"));
    std::env::set_var("OTW_FONT_DIRS", &fonts);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_IDLE_EXIT", "60");
    let shot = drive.join("shot.ppm");
    std::env::set_var("OTW_INPUT", format!("f OTW 240; t 5; s {}; k 27; t 30", shot.display()));
    let shared = Rc::new(RefCell::new(SharedState::default()));
    NestedLauncher::new().install(&shared);
    let program = format!("C:\\{APP}\\{APP}.exe");
    let vm = Vm::from_drive(program.as_bytes(), format!("\"{program}\" C:\\TEMP\\report.txt").as_bytes(), shared).unwrap();
    let exit = vm.run().map(|e| e.exit_code);

    let report = fs::read_to_string(drive.join("TEMP/report.txt")).unwrap_or_default();
    eprintln!("exit {exit:?}\nreport:\n{report}");
    for recorded in otw_vm::win32::stubs::recorded().iter() {
        eprintln!("stubbed {}", recorded.2);
    }
    // Past the text analyzer: no NotImplementedException out of
    // DirectWrite's Itemize, GetGlyphs or GetGlyphPlacements.
    assert!(report.contains("window"), "{report}");
    assert!(!report.contains("NotImplementedException"), "{report}");
    assert!(!report.contains("TextAnalyzer"), "{report}");
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
