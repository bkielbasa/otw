//! IrfanView's Print Preview (its dialog 1032), driven by mouse and
//! keyboard (#644): the up-down controls of a real program.
//!
//! The dialog opens only with a printer IrfanView can find
//! (GetProfileString's [windows] device=, EnumPrinters), open
//! (OpenPrinter) and ask for its page (DocumentProperties, CreateDC,
//! GetDeviceCaps): OTW's "OTW PDF". It has three up-downs: two
//! (UDS_AUTOBUDDY | UDS_ARROWKEYS, no UDS_SETBUDDYINT) left of the margin
//! edits, whose text IrfanView sets itself from UDN_DELTAPOS, 0.10 cm a
//! step; and one (UDS_SETBUDDYINT | UDS_ARROWKEYS) whose buddy, the
//! number of copies, it sets with UDM_SETBUDDY.
//!
//! The script clicks the left margin's upper arrow twice (0.20), the top
//! margin's once and presses Up twice in its edit (0.30), clicks the
//! copies' upper arrow (2), then Up, Up, Down in that edit (3), and
//! clicks Print. IrfanView writes what the dialog says to its INI's
//! [Print] section, which the test reads (StartDoc then fails: OTW's
//! printer prints nothing yet).
//!
//! Include it with `#[path = "common/irfanview.rs"] mod irfanview;`.

#![allow(dead_code)]

use std::{cell::RefCell, fs, path::Path, rc::Rc};

use otw_vm::{kernel::pe::PeImage, vm::Vm, win32::SharedState};

/// The dialog's controls by their ids (`m #id x y`: x, y in the
/// control), wherever the dialog's font laid them out: the margins'
/// up-downs 0x406 and 0x407 (16 x 20, the upper arrow at 8, 4), the top
/// margin's edit 0x71e, the copies' up-down 0x405 and edit 0x72d, Print 1.
const SCRIPT: &str = "w 3; kd 17; k 80 p; ku 17; f Print 30; w 5; \
    m #0x406 8 4; d; u; w 2; d; u; w 2; \
    m #0x407 8 4; d; u; w 2; m #0x71e 12 10; d; u; w 2; k 38; w 2; k 38; w 2; \
    m #0x405 8 4; d; u; w 2; m #0x72d 12 10; d; u; w 2; k 38; w 2; k 38; w 2; k 40; w 3; t 1; \
    m #1 40 12; d; u; t 2";

/// Run the installed IrfanView (`exe` in `install`, `program` its path
/// on C:) on C:\PICTURE.BMP, open Print Preview with Ctrl+P, step its
/// up-downs and print; check the settings it saved.
pub fn print_preview(drive: &Path, install: &Path, exe: &str, program: &str) {
    std::env::set_var("OTW_INPUT", SCRIPT);
    let image = PeImage::parse(fs::read(install.join(exe)).unwrap()).unwrap();
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let vm = Vm::with_modules_shared(vec![(exe.into(), image)], shared.clone(), format!("\"{program}\" C:\\PICTURE.BMP")).unwrap();
    vm.set_program_path(program.as_bytes());
    assert_eq!(vm.run().expect("IrfanView exits cleanly").exit_code, 0);
    let ini_name = exe.replace(".exe", ".ini");
    // IrfanView keeps its INI in %APPDATA%\IrfanView (its program
    // folder's i_view32.ini names the folder): the legacy user's
    // Application Data, 32-bit or 64-bit (#653: the 32-bit one had no
    // APPDATA and wrote to \IrfanView, which did not exist).
    let ini = fs::read(drive.join("WINDOWS/Application Data/IrfanView").join(&ini_name)).expect("IrfanView saved its settings in %APPDATA%");
    let text = if ini.starts_with(&[0xFF, 0xFE]) {
        String::from_utf16_lossy(&ini[2..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else {
        String::from_utf8_lossy(&ini).into_owned()
    };
    // The installer's settings (its language) are there too: it found
    // the same folder.
    assert!(text.lines().any(|l| l.trim() == "[Language]"), "the installer's settings in %APPDATA%: {text}");
    let print: Vec<&str> = text.lines().skip_while(|l| l.trim() != "[Print]").take_while(|l| !l.is_empty()).map(str::trim).collect();
    for line in ["Printer=OTW PDF", "SizeTxt=A4", "Orient=1", "Left=0.20", "Top=0.30", "Copies=3"] {
        assert!(print.contains(&line), "{line} in the [Print] section: {print:?}");
    }
}

/// IrfanView's toolbar tooltips (#729): its toolbar (TBSTYLE_TOOLTIPS)
/// makes its tooltip, which asks IrfanView for a button's text
/// (TTN_GETDISPINFOA) and shows it below the pointer, on COLOR_INFOBK.
/// The pointer rests on the toolbar button at the screen point `at`; the
/// screenshot is kept in `OTW_TIP_SHOTS` when that is set. Needs
/// `common/tooltip.rs` as `mod tooltip` beside this module.
pub fn toolbar_tip(drive: &Path, install: &Path, exe: &str, program: &str, at: (i32, i32)) {
    let shot = drive.join("tip.ppm");
    std::env::set_var("OTW_INPUT", format!("w 3; {}", crate::tooltip::hover(at, &shot)));
    let image = PeImage::parse(fs::read(install.join(exe)).unwrap()).unwrap();
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let vm = Vm::with_modules_shared(vec![(exe.into(), image)], shared.clone(), format!("\"{program}\" C:\\PICTURE.BMP")).unwrap();
    vm.set_program_path(program.as_bytes());
    assert_eq!(vm.run().expect("IrfanView exits cleanly").exit_code, 0);
    crate::tooltip::keep(&shot, &format!("{exe}-tip.ppm"));
    let shown = crate::tooltip::texts(&shared);
    assert_eq!(shown, ["Save as"], "the Save button's tip");
    let count = crate::tooltip::infobk_below(&shot, at);
    assert!(count > 200, "the tip's background below the pointer ({count} pixels)");
}
