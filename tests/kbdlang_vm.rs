//! A program's view of keyboard layouts (#505): KBDLANG.EXE (built from
//! scripts/guests/kbdlang.c by scripts/build-kbdlang-guest.sh) checks
//! GetKeyboardLayout, GetKeyboardLayoutList, LoadKeyboardLayoutA,
//! ActivateKeyboardLayout (WM_INPUTLANGCHANGE to its window and, from
//! DefWindowProc, its child), GetKeyboardLayoutNameA, ToUnicodeEx (AltGr,
//! a dead key), VkKeyScanExW and WM_INPUTLANGCHANGEREQUEST taken and
//! refused, as Windows answers them; then a switch by the user (`l HKL`
//! of the script: what the desktop sends) reaches it as
//! WM_INPUTLANGCHANGEREQUEST and WM_INPUTLANGCHANGE, and one it refuses
//! leaves its layout and its keys' scan codes as they were (#692), keys
//! the desktop typed ahead in the refused layout included (#702); it
//! checks MapVirtualKeyEx, ToAsciiEx and GetKeyNameText in German and
//! Polish, and a Z's scan code in its key message (#694), German key names
//! and the keypad's comma (#701) and the new layouts' HKLs and keys (#693),
//! and a dead key typed ahead in a refused layout: its accent waits for
//! the next key in the program's (#715). It ends with 0 when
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
    // The user switches to Polish, types ą and z (scan 0x2C); F2 makes the
    // window refuse switches (#692): a switch to German leaves it Polish,
    // and the key at scan 0x2C, which the desktop typed ahead in German
    // (y, `kl`), reaches it as its own z, scan 0x2C (#702); F2 again,
    // German taken: z is scan 0x15 (#694, checked by the program); F2,
    // a switch to Polish refused, and scan 0x0D and e typed ahead in
    // Polish ('=' and e): in German the dead acute and e, é (#715); Esc.
    let script = [
        "l 0x04150415", "k 0x41 #261", "k 0x5A #122", "k 0x71", "l 0x04070407", "kl 0x2C 0x04070407", "k 0x71", "l 0x04070407", "k 0x5A #122",
        "k 0x71", "l 0x04150415", "kl 0x0D 0x04150415", "kl 0x12 0x04150415", "k 0x1B",
    ];
    shared.borrow_mut().gui.script = Some(script.into_iter().map(String::from).collect());
    let image = PeImage::parse(KBDLANG_EXE.to_vec()).unwrap();
    let vm = Vm::with_modules_shared(vec![("KBDLANG.EXE".to_string(), image)], shared.clone(), "KBDLANG.EXE".to_string()).expect("maps");
    let exit = vm.run().expect("runs to ExitProcess").exit_code;
    assert_eq!(exit, 0, "100 * first failed check + failed checks; 1: the user's switch never came");
    assert_eq!(shared.borrow().gui.keyboard_layout, 0x0407_0407, "its layout is the last one the user picked and it took");
    assert_eq!(shared.borrow().gui.shown.layout(), 0x0407_0407, "the desktop types in it");
}

#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
