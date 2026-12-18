//! A program's view of keyboard layouts (#505): KBDLANG.EXE (built from
//! scripts/guests/kbdlang.c by scripts/build-kbdlang-guest.sh) checks
//! GetKeyboardLayout, GetKeyboardLayoutList, LoadKeyboardLayoutA,
//! ActivateKeyboardLayout (WM_INPUTLANGCHANGE to its window and, from
//! DefWindowProc, its child), GetKeyboardLayoutNameA, ToUnicodeEx (AltGr,
//! a dead key), VkKeyScanExW and WM_INPUTLANGCHANGEREQUEST taken and
//! refused, as Windows answers them; then a switch by the user (`l HKL`
//! of the script: what the desktop sends) reaches it as
//! WM_INPUTLANGCHANGEREQUEST and WM_INPUTLANGCHANGE. It ends with 0 when
//! every check passed and the user's switch came, 1 when it did not, else
//! 100 times the first failed check plus the number failed.

use std::{cell::RefCell, rc::Rc};

use otw_vm::{
    kernel::pe::PeImage,
    vm::Vm,
    win32::SharedState,
};

const KBDLANG_EXE: &[u8] = include_bytes!("../binaries/guests/KBDLANG.EXE");

#[test]
fn a_program_sees_keyboard_layouts_and_the_users_switch_as_on_windows() {
    std::env::set_var("OTW_HOST_CLIPBOARD", "0");
    let shared = Rc::new(RefCell::new(SharedState::default()));
    // The user switches to Polish, types ą, and presses Esc.
    shared.borrow_mut().gui.script = Some(["l 0x04150415", "k 0x41 #261", "k 0x1B"].into_iter().map(String::from).collect());
    let image = PeImage::parse(KBDLANG_EXE.to_vec()).unwrap();
    let vm = Vm::with_modules_shared(vec![("KBDLANG.EXE".to_string(), image)], shared.clone(), "KBDLANG.EXE".to_string()).expect("maps");
    let exit = vm.run().expect("runs to ExitProcess").exit_code;
    assert_eq!(exit, 0, "100 * first failed check + failed checks; 1: the user's switch never came");
    assert_eq!(shared.borrow().gui.keyboard_layout, 0x0415_0415, "its layout is the one the user picked");
}

#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
