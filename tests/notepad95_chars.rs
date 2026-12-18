//! Genuine Windows 95 Notepad, an ANSI program, gets a typed character
//! in its code page (#691): its message loop's GetMessageA gives "’éż" as
//! 0x92, 0xE9 and '?' (1252 lacks ż), as Windows does, and its EDIT
//! (made by CreateWindowExA) holds that: the ż is not kept behind the '?'
//! as a Unicode program's would be.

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
    std::env::set_var("OTW_IDLE_EXIT", "3");
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    let drive = test_dir::TestDir::new("np95chars");
    std::env::set_var("OTW_DRIVE_C", &drive);
    std::env::set_var("OTW_INPUT", "w 2; k 0 #8217; k 0 #233; k 0 #380; w 2");
    let bytes = fs::read(format!("{}/binaries/win95/NOTEPAD.EXE", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let vm = Vm::with_modules_shared(vec![("NOTEPAD.EXE".into(), PeImage::parse(bytes).unwrap())], shared.clone(), "NOTEPAD.EXE".into()).unwrap();
    assert_eq!(vm.run().expect("Notepad exits cleanly").exit_code, 0);
    let state = shared.borrow();
    let edit = state.gui.windows.iter().find(|w| w.class.eq_ignore_ascii_case("Edit")).expect("Notepad's EDIT");
    assert_eq!(edit.text, [0x92, 0xE9, b'?'], "{:x?}", edit.text);
    assert!(!edit.control.wide.contains(&0x017C), "no ż behind the '?': {:x?}", edit.control.wide);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
