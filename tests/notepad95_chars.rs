//! Genuine Windows 95 Notepad, an ANSI program, gets a typed character
//! in its code page (#691): its message loop's GetMessageA gives "’éż" as
//! 0x92, 0xE9 and 'z' (1252 lacks ż; Windows converts WM_CHAR with
//! WideCharToMultiByte, which gives its best fit, #707), and its EDIT
//! (made by CreateWindowExA) holds that: the ż is not kept behind the 'z'
//! as a Unicode program's would be.
//!
//! Under the Polish layout (#696) it gets them in Windows-1250, the code
//! page of the input language, as Windows converts WM_CHAR for an ANSI
//! window: "ążźł€" as 0xB9, 0xBF, 0x9F, 0xB3 and 0x80; its EDIT keeps the
//! letters (they reach the clipboard whole) and its ANSI text, what
//! Notepad saves, is those 1250 bytes.

#[path = "common/test_dir.rs"]
mod test_dir;

mod common;

use std::{cell::RefCell, fs, rc::Rc};

use otw_vm::{kernel::pe::PeImage, vm::Vm, win32::SharedState};

#[test]
fn notepad_gets_typed_characters_in_its_code_page() {
    if !common::have(common::NOTEPAD) {
        return;
    }
    // (One test: the runs share the process's environment.)
    // US English: Windows-1252.
    let (text, wide) = run("w 2; k 0 #8217; k 0 #233; k 0 #380; w 2", "us");
    assert_eq!(text, [0x92, 0xE9, b'z'], "{text:x?}");
    assert!(!wide.contains(&0x017C), "no ż behind the 'z': {wide:x?}");
    // Polish: Windows-1250, the letters kept.
    let (text, wide) = run("w 2; l 0x04150415; w 1; k 0 #261; k 0 #380; k 0 #378; k 0 #322; k 0 #8364; w 2", "pl");
    assert_eq!(text, [0xB9, 0xBF, 0x9F, 0xB3, 0x80], "{text:x?}");
    assert_eq!(String::from_utf16_lossy(&wide), "ążźł€");
}

/// Run Notepad with `input` typed: its EDIT's ANSI text and its UTF-16 text.
fn run(input: &str, tag: &str) -> (Vec<u8>, Vec<u16>) {
    std::env::set_var("OTW_IDLE_EXIT", "3");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    let drive = test_dir::TestDir::new(&format!("np95chars-{tag}"));
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_INPUT", input);
    let bytes = fs::read(format!("{}/binaries/win95/NOTEPAD.EXE", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let vm = Vm::with_modules_shared(vec![("NOTEPAD.EXE".into(), PeImage::parse(bytes).unwrap())], shared.clone(), "NOTEPAD.EXE".into()).unwrap();
    assert_eq!(vm.run().expect("Notepad exits cleanly").exit_code, 0);
    let state = shared.borrow();
    let edit = state.gui.windows.iter().find(|w| w.class.eq_ignore_ascii_case("Edit")).expect("Notepad's EDIT");
    (edit.text.clone(), edit.control.wide.clone())
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
