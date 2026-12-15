//! A .NET 8 WPF program (OtwWpf, scripts/guests/dotnet/wpf) on the
//! runner (#58): CoreCLR, WPF's native libraries (wpfgfx_cor3 on its
//! software renderer, DirectWriteForwarder over OTW's DirectWrite) and its
//! first window: a TextBlock, shapes and a button. The program writes what
//! happened to a report file.
//!
//! Every piece of WPF text goes through DirectWrite's text analyzer
//! (#439): with it, the program's text is measured, its layout ends and
//! its window is shown; Escape closes it. (What WPF draws in it is not
//! checked yet: its content does not show on OTW, #58.)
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
fn a_wpf_program_measures_its_text_shows_its_window_and_closes_on_escape() {
    let Some(folder) = program_folder() else {
        return;
    };
    std::env::set_var("OTW_STUB_MISSING", "1");
    let drive = std::env::temp_dir().join(format!("otw-dotnet-wpf-{}", std::process::id()));
    let _ = fs::remove_dir_all(&drive);
    fs::create_dir_all(drive.join("TEMP")).unwrap();
    copy_folder(&folder, &drive.join(APP));
    let fonts = std::env::var_os("OTW_FONTS_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fonts"));
    std::env::set_var("OTW_FONT_DIRS", &fonts);
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    std::env::set_var("OTW_IDLE_EXIT", "60");
    // The window titled "OTW WPF" at (40, 40); Escape closes it.
    std::env::set_var("OTW_INPUT", format!("f OTW 60; t 5; s {}; k 27; t 30", drive.join("shot.ppm").display()));
    // The program runs on a thread of its own: after its window has
    // closed, CoreCLR's shutdown does not end yet on OTW (a thread it
    // suspends is inside a callback, #459). The test reads the report
    // as it grows and ends when it has what it looks for.
    let program = format!("C:\\{APP}\\{APP}.exe");
    std::thread::spawn(move || {
        let shared = Rc::new(RefCell::new(SharedState::default()));
        NestedLauncher::new().install(&shared);
        let vm = Vm::from_drive(program.as_bytes(), format!("\"{program}\" C:\\TEMP\\report.txt").as_bytes(), shared).unwrap();
        let exit = vm.run().map(|e| e.exit_code);
        eprintln!("exit {exit:?}");
    });
    let report_path = drive.join("TEMP/report.txt");
    let started = std::time::Instant::now();
    let report = loop {
        let report = fs::read_to_string(&report_path).unwrap_or_default();
        let done = report.lines().any(|l| l == "closed") || report.contains("NotImplementedException");
        if done || started.elapsed() > std::time::Duration::from_secs(900) {
            break report;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    };
    eprintln!("report:\n{report}");
    // Past DirectWrite's text analyzer (#439): no NotImplementedException
    // out of Itemize, GetGlyphs or GetGlyphPlacements.
    assert!(!report.contains("NotImplementedException"), "{report}");
    let lines: Vec<&str> = report.lines().collect();
    for expected in ["started", "window", "shown", "closed"] {
        assert!(lines.contains(&expected), "{expected:?} in {report}");
    }
    // The program logs each exception its dispatcher meets and goes on:
    // none (#457, #466: UIAutomationCore's reserved values for
    // AutomationPeer and the COM context .NET wraps them in; #460:
    // SetMessageExtraInfo for the dispatcher's queue).
    assert!(!lines.iter().any(|l| l.starts_with("exception")), "{report}");
    // Its title, as GetWindowTextW reads it (#461: it was "???").
    assert!(lines.contains(&"title OTW WPF"), "{report}");
    // Where each element is and its size (x, y, width, height): the text
    // blocks measured, so laid out at their text's size.
    let place = |name: &str| -> [i32; 4] {
        let line = lines.iter().find(|l| l.split(' ').next() == Some(name)).unwrap_or_else(|| panic!("{name} in {report}"));
        line.split(' ').skip(1).map(|n| n.parse().unwrap()).collect::<Vec<i32>>().try_into().unwrap()
    };
    // "Hello from WPF" at 24 DIPs, "Clicks: 0" at 16: a line of text each.
    let [_, _, width, height] = place("text");
    assert!((120..260).contains(&width) && (24..40).contains(&height), "{:?}", place("text"));
    let [_, _, width, height] = place("label");
    assert!((40..100).contains(&width) && (16..28).contains(&height), "{:?}", place("label"));
    // The canvas's children where the program put them: (40, 40) plus the
    // frame, plus their Canvas.Left and Top.
    let [cx, cy, ..] = place("canvas");
    assert_eq!(place("rectangle"), [cx + 10, cy + 60, 80, 60]);
    assert_eq!(place("button"), [cx + 10, cy + 145, 100, 30]);
    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
