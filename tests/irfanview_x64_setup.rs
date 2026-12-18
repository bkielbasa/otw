//! The IrfanView 4.76 64-bit installer, the same Unicode MFC wizard built
//! for x64, installs on OTW's 64-bit support: the
//! wizard pages are clicked through, the payload zip is unpacked into
//! `C:\Program Files\IrfanView` (the registry's program files folder), the INI file is written and the Start Menu shortcuts are
//! saved through IShellLinkW / IPersistFile.
//!
//! Then the installed IrfanView starts with a picture on its command line
//! and shows it, and its Print Preview's up-downs step the margins
//! and the copies (`common/irfanview.rs`, #644), and its toolbar shows a
//! button's tooltip on hover (#729).
//!
//! The installer is not distributed with OTW. Put `iview476_x64_setup.exe` in
//! the repository root or in `binaries/apps/` to run this test.

#[path = "common/test_dir.rs"]
mod test_dir;

#[path = "common/stubs.rs"]
mod stubs;
#[path = "common/irfanview.rs"]
mod irfanview;
#[path = "common/tooltip.rs"]
mod tooltip;

use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};

use otw_vm::{kernel::pe::PeImage, vm::Vm, win32::SharedState};

fn installer() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let found = [root.join("iview476_x64_setup.exe"), root.join("binaries/apps/iview476_x64_setup.exe")]
        .into_iter()
        .find(|path| path.is_file());
    if found.is_none() {
        eprintln!("skipping: iview476_x64_setup.exe is not present");
    }
    found
}

/// A 64x48 24-bit BMP filled with one colour.
fn solid_bmp(colour: u32) -> Vec<u8> {
    let (w, h) = (64u32, 48u32);
    let stride = w * 3;
    let size = stride * h;
    let mut bmp = Vec::new();
    bmp.extend_from_slice(b"BM");
    for value in [54 + size, 0, 54, 40, w, h] {
        bmp.extend_from_slice(&value.to_le_bytes());
    }
    bmp.extend_from_slice(&1u16.to_le_bytes());
    bmp.extend_from_slice(&24u16.to_le_bytes());
    for value in [0, size, 2835, 2835, 0, 0] {
        bmp.extend_from_slice(&value.to_le_bytes());
    }
    for _ in 0..w * h {
        bmp.extend_from_slice(&[colour as u8, (colour >> 8) as u8, (colour >> 16) as u8]);
    }
    bmp
}

#[test]
#[ignore = "runs a real installer; `make test-real`"]
fn irfanview_64_installs_and_shows_a_picture() {
    let Some(setup) = installer() else {
        return;
    };
    // Functions OTW lacks: stubbed, as on bare metal, and checked (#88).
    let _stubs = stubs::Watch::start();
    let drive = test_dir::TestDir::new("irfanview64");
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_IDLE_EXIT", "3");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    // Next on the welcome, associations, what's new and ready pages; then
    // Done on the last page (with "Start IrfanView" unchecked first, so the
    // test does not depend on launching).
    const NEXT: &str = "m 613 535; d; u; w 3";
    std::env::set_var(
        "OTW_INPUT",
        format!("w 3; {NEXT}; {NEXT}; {NEXT}; {NEXT}; w 30; m 302 433; d; u; w 1; m 545 535; d; u; w 5"),
    );

    let image = PeImage::parse(fs::read(&setup).unwrap()).unwrap();
    assert!(image.is64);
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let vm = Vm::with_modules_shared(
        vec![("IVIEW476_SETUP.EXE".into(), image)],
        shared.clone(),
        "IVIEW476_SETUP.EXE".into(),
    )
    .unwrap();
    assert_eq!(vm.run().expect("setup exits cleanly").exit_code, 0);

    let install = drive.join("Program Files/IrfanView");
    for file in ["i_view64.exe", "iv_uninstall.exe", "i_view64.ini", "Plugins/Effects.dll"] {
        assert!(install.join(file).is_file(), "{file} was not installed");
    }
    assert_eq!(fs::metadata(install.join("i_view64.exe")).unwrap().len(), 2_558_104);

    let desktop = drive.join("WINDOWS/Desktop");
    let link = otw_vm::win32::lnk::read(&fs::read(desktop.join("IrfanView 64 Thumbnails.lnk")).unwrap()).unwrap();
    assert_eq!(link.target, "C:\\Program Files\\IrfanView\\i_view64.exe");
    assert_eq!(link.arguments, "/thumbs");
    let menu = drive.join("WINDOWS/Start Menu/Programs/IrfanView");
    // On Windows 10 the installer adds "Uninstall IrfanView.lnk": it leaves
    // the uninstall shortcut out on Windows 8 only (issue #43). From its
    // code (iview476_x64_setup.exe, disassembled):
    // - its version helper (0x140003830) zeroes a 276-byte
    //   RTL_OSVERSIONINFOW, calls ntdll!RtlGetVersion through
    //   GetProcAddress and, for a major version of 10 or more, answers 11
    //   if the build is 22000 or later and 10 otherwise; below 10 it asks
    //   VerifyVersionInfoW for 6.2 (answering 8), 6.1 (7), 6.0 (6), 5.1...
    //   (the installer has no supportedOS manifest, so on Windows 10
    //   VerifyVersionInfo itself would say 6.2: hence RtlGetVersion);
    // - before saving the shortcut (0x1400079c2) it skips it only when
    //   that answer is exactly 8 (`cmp eax, 8; je`).
    // OTW tells 64-bit programs 10.0.19045, so: 10, and 9 entries. (With
    // RtlGetVersion missing, the zeroed structure sent it down the
    // VerifyVersionInfo path to 8, the 8 entries this test used to expect.)
    assert_eq!(fs::read_dir(&menu).unwrap().count(), 9);
    let uninstall = otw_vm::win32::lnk::read(&fs::read(menu.join("Uninstall IrfanView.lnk")).unwrap()).unwrap();
    assert_eq!(uninstall.target, "C:\\Program Files\\IrfanView\\iv_uninstall.exe");

    // Start IrfanView on a picture.
    const COLOUR: u32 = 0x3366CC;
    fs::write(drive.join("PICTURE.BMP"), solid_bmp(COLOUR)).unwrap();
    std::env::set_var("OTW_INPUT", "w 3");
    let image = PeImage::parse(fs::read(install.join("i_view64.exe")).unwrap()).unwrap();
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let vm = Vm::with_modules_shared(
        vec![("i_view64.exe".into(), image)],
        shared.clone(),
        "\"C:\\Program Files\\IrfanView\\i_view64.exe\" C:\\PICTURE.BMP".into(),
    )
    .unwrap();
    vm.set_program_path(b"C:\\Program Files\\IrfanView\\i_view64.exe");
    assert_eq!(vm.run().expect("IrfanView exits cleanly").exit_code, 0);
    let state = shared.borrow();
    let main = state
        .gui
        .windows
        .iter()
        .find(|w| w.title == "PICTURE.BMP - IrfanView" && w.parent == 0)
        .expect("IrfanView's main window, titled with the picture");
    let surface = &state.gdi.surfaces[&main.hwnd];
    let shown = surface.pixels.iter().filter(|&&p| p == COLOUR).count();
    assert!(shown >= 60 * 44, "the picture is drawn ({shown} pixels)");
    drop(state);

    // Its Print Preview: the up-downs stepped by mouse and keyboard (#644).
    irfanview::print_preview(&drive, &install, "i_view64.exe", "C:\\Program Files\\IrfanView\\i_view64.exe");
    // Its toolbar's tooltips (#729).
    irfanview::toolbar_tip(&drive, &install, "i_view64.exe", "C:\\Program Files\\IrfanView\\i_view64.exe", tooltip::point((60, 52)));

    let _ = fs::remove_dir_all(&drive);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
