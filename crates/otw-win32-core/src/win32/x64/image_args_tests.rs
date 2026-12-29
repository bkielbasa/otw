//! What a program linked at 0x1_0000_0000 without relocations gives and is
//! given: its module handle has a low half of 0 (#2652).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::SEPARATE_BASE as VIEW;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{Calls, Sparse};
use crate::win32::vmem::images::public_base_tests::lay_out_program;

const HIGH: u64 = 0x1_0000_0000;
const CLASS: u32 = 0x10_0000;
const INFO: u32 = 0x10_1000;

fn program() -> (ApiContext, Sparse) {
    let (mut ctx, mut memory) = crate::win32::nt6::testing::x64();
    ctx.image_base = VIEW;
    lay_out_program(&mut memory, VIEW, HIGH);
    let module = crate::win32::LoadedModule { name: "peazip.exe".into(), image_base: VIEW, size: 0x6000, ..Default::default() };
    ctx.modules.borrow_mut().push(module);
    (ctx, memory)
}

fn user32(ctx: &ApiContext, memory: &mut Calls, name: &str, args: &[u64]) -> u64 {
    let args = crate::kernel::syscall::Args::new(args.to_vec(), true);
    let outcome = crate::win32::x64::call(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), &args, 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

#[test]
fn only_a_functions_image_arguments_move_to_the_low_view() {
    let (ctx, mut memory) = program();
    let (high, low) = (HIGH + 0x1050, u64::from(VIEW) + 0x1050);
    let mut given = |name: &str, args: &[u64]| in_low_view(&ctx, &mut memory, name, args);
    assert_eq!(given("GetProcAddress", &[HIGH, high]), Some(vec![u64::from(VIEW), high]), "the name's pointer stays whole");
    assert_eq!(given("SizeofResource", &[HIGH, high]), Some(vec![u64::from(VIEW), low]));
    // FROM_ADDRESS alone makes GetModuleHandleEx's name an address.
    assert_eq!(given("GetModuleHandleExW", &[6, high, HIGH]), Some(vec![6, low, HIGH]));
    assert_eq!(given("GetModuleHandleExW", &[2, high, HIGH]), None);
    // An index with something left in its upper half is an index.
    assert_eq!(given("SetWindowLongPtrW", &[5, 0xFFFF_FFFA, HIGH]), Some(vec![5, 0xFFFF_FFFA, u64::from(VIEW)]));
    assert_eq!(given("SetWindowLongPtrW", &[5, 0xFFFF_FFEB, HIGH]), None, "GWLP_USERDATA is the program's own");
    assert_eq!(given("ShowWindow", &[5, HIGH + 5]), None);
    // Not in the image; the low view as it is; no such argument.
    assert_eq!(given("FreeLibrary", &[HIGH + 0x6000]), None);
    assert_eq!(given("FreeLibrary", &[u64::from(VIEW)]), None);
    assert_eq!(given("FreeLibrary", &[]), None);
}

#[test]
fn a_class_and_a_window_keep_the_programs_module() {
    let (ctx, memory) = program();
    let mut memory = Calls::new(memory);
    // (Its window procedure answers 1: WM_NCCREATE goes on.)
    memory.result = 1;
    memory.write_bytes(CLASS,b"TApplication\0").unwrap();
    // WNDCLASSEXA: hInstance at 24, lpszMenuName 56 (in the image),
    // lpszClassName 64; 80 bytes.
    let menu = HIGH + 0x5000;
    let kept_name = crate::win32::read_cstr_at(&mut memory, menu);
    memory.write_u32(INFO, 80).unwrap();
    memory.write_u64(INFO + 8, 0x40_1000).unwrap();
    memory.write_u64(INFO + 24, HIGH).unwrap();
    memory.write_u64(INFO + 56, menu).unwrap();
    memory.write_u64(INFO + 64, CLASS.into()).unwrap();
    assert_ne!(user32(&ctx, &mut memory, "RegisterClassExA", &[INFO.into()]), 0);
    let kept = ctx.shared.borrow().gui.classes.iter().find(|c| c.name == "TApplication").map(|c| c.instance);
    assert_eq!(kept, Some(VIEW), "where the subsystem finds its resources");
    let out = INFO + 0x100;
    memory.write_u32(out, 80).unwrap();
    assert_ne!(user32(&ctx, &mut memory, "GetClassInfoExA", &[HIGH, CLASS.into(), out.into()]), 0);
    assert_eq!(memory.read_u64(out + 24), Some(HIGH));
    // (The menu's name is the class's own copy, #2709.)
    let copy = memory.read_u64(out + 56).unwrap();
    assert_ne!(copy, menu);
    assert_eq!(crate::win32::read_cstr_at(&mut memory, copy), kept_name);

    // (The program has no such menu to give the window.)
    ctx.shared.borrow_mut().gui.classes.iter_mut().filter(|c| c.name == "TApplication").for_each(|c| c.menu = Default::default());
    let window = user32(&ctx, &mut memory, "CreateWindowExA", &[0, CLASS.into(), 0, 0x8000_0000, 0, 0, 9, 9, 0, 0, HIGH, 0]);
    assert_ne!(window, 0);
    assert_eq!(ctx.shared.borrow().gui.window(window as u32).map(|w| w.instance), Some(VIEW));
    const GWLP_HINSTANCE: u64 = -6i64 as u64;
    assert_eq!(user32(&ctx, &mut memory, "GetWindowLongPtrW", &[window, GWLP_HINSTANCE]), HIGH);
    assert_eq!(user32(&ctx, &mut memory, "SetWindowLongPtrW", &[window, GWLP_HINSTANCE, HIGH]), HIGH);
    assert_eq!(user32(&ctx, &mut memory, "GetWindowLongPtrW", &[window, GWLP_HINSTANCE]), HIGH);
}
