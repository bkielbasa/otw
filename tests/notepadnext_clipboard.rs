//! The clipboard between a Qt program and the rest of the system (#21):
//! NotepadNext (64-bit Qt 6) pastes Unicode text another program left on
//! the clipboard, accents and emoji intact, and copies it back.
//!
//! Qt goes through OLE: OleSetClipboard with a data object of its own on
//! Ctrl+C, OleGetClipboard and IDataObject::GetData(CF_UNICODETEXT) on
//! Ctrl+V. It also asks to hear of clipboard changes with
//! AddClipboardFormatListener (WM_CLIPBOARDUPDATE).
//!
//! Neither installer is distributed with OTW. Put `vc_redist.x64.exe` and
//! `NotepadNext-v0.14-Installer.exe` in the repository root or in
//! `binaries/apps/` to run this test.

#[path = "common/stubs.rs"]
mod stubs;
#[path = "common/notepadnext.rs"]
mod notepadnext;

use std::{cell::RefCell, fs, rc::Rc};

use notepadnext::PROGRAM;

use otw_vm::{
    vm::{NestedLauncher, Vm},
    win32::clipboard::{ClipFormat, CF_TEXT, CF_UNICODETEXT},
    win32::SharedState,
};

const TEXT: &str = "Zażółć gęślą jaźń 😀";

#[test]
#[ignore = "runs real installers and NotepadNext; `make test-real`"]
fn notepadnext_pastes_and_copies_unicode_text() {
    let _stubs = stubs::Watch::start();
    let Some((drive, kept)) = notepadnext::installed("clipboard") else {
        return;
    };
    let shared = Rc::new(RefCell::new(SharedState::default()));
    {
        // What another program copied: its Unicode text, and the ANSI form
        // Windows would synthesise.
        let mut state = shared.borrow_mut();
        let wide: Vec<u8> = TEXT.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        state.clipboard.entries.push((ClipFormat::Standard(CF_UNICODETEXT), wide));
        state.clipboard.entries.push((ClipFormat::Standard(CF_TEXT), b"Za?\xF3? g??l? ja?? ??".to_vec()));
        state.clipboard.generation += 1;
    }
    // Paste twice, select all, copy; the idle exit then ends it.
    std::env::set_var("OTW_IDLE_EXIT", "20");
    std::env::set_var(
        "OTW_INPUT",
        "f New 120; t 10; kd 0x11; k 0x56 #22; t 1; k 0x56 #22; t 1; k 0x41 #1; t 1; k 0x43 #3; ku 0x11; t 3",
    );
    NestedLauncher::new().install(&shared);
    let vm = Vm::from_drive(PROGRAM.as_bytes(), format!("\"{PROGRAM}\"").as_bytes(), shared.clone()).unwrap();
    let _ = vm.run().expect("it exits cleanly");
    std::env::remove_var("OTW_IDLE_EXIT");

    let state = shared.borrow();
    let wide = state
        .clipboard
        .entries
        .iter()
        .find(|(f, _)| *f == ClipFormat::Standard(CF_UNICODETEXT))
        .map(|(_, b)| b.clone());
    eprintln!("clipboard after the run: {:?}", state.clipboard.entries.iter().map(|(f, b)| (f.clone(), b.len())).collect::<Vec<_>>());
    let units: Vec<u16> = wide
        .expect("NotepadNext copied Unicode text")
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|u| *u != 0)
        .collect();
    assert_eq!(String::from_utf16_lossy(&units), format!("{TEXT}{TEXT}"), "pasted twice, then copied");
    drop(state);
    if !kept {
        let _ = fs::remove_dir_all(&drive);
    }
}
