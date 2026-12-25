//! ChooseColorA/W of a 64-bit program whose CHOOSECOLOR and custom
//! colours are above 4 GiB (#2143): the structure read in its 72-byte
//! layout (hwndOwner at 8, rgbResult at 24, lpCustColors at 32, Flags at
//! 40) at its whole address, the custom colours read and written there,
//! and nothing written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::High;

const CC: u64 = 0x8_0000_1000;
const COLORS: u64 = 0x8_0000_2000;

/// The built-in window procedures and classes, a screen and a 64-bit
/// process.
fn context() -> ApiContext {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().x64 = true;
    ctx
}

/// A key pressed and let go (Enter, Escape); a script step keeps the
/// dialog waiting for it.
fn key(ctx: &ApiContext, vk: u32) {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.input.push_back(crate::win32::RawInput::Key { vk, down: true, ch: Some(vk), origin: None, given: None });
    shared.gui.input.push_back(crate::win32::RawInput::Key { vk, down: false, ch: None, origin: None, given: None });
    shared.gui.script = Some(["t 30"].map(String::from).into());
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// ChooseColorW (through ChooseColorA) and ChooseColorA: CC_RGBINIT's
/// colour taken from rgbResult at 24 and given back there on OK (Enter);
/// on Cancel (Escape) FALSE and rgbResult as it was; either way the 16
/// custom colours written back at lpCustColors, above 4 GiB. (Read at
/// the 32-bit offsets, a 64-bit CHOOSECOLOR's Flags were its
/// lpCustColors' high half and the colours were cut to the low 64 KiB.)
#[test]
fn a_choosecolor_above_4_gib_is_read_and_answered_in_its_x64_layout() {
    for name in ["ChooseColorW", "ChooseColorA"] {
        for (vk, chosen) in [(0x0D, 1), (0x1B, 0)] {
            let ctx = context();
            let mut m = High::new();
            let view = View::new_at(&m, &CHOOSECOLOR, CC);
            assert_eq!(CHOOSECOLOR.size(true), 72);
            let _ = m.write_bytes_at(CC, &[0; 72]);
            view.set(&mut m, 0, 72);
            view.set(&mut m, 3, 0x00_00FF);
            view.set_wide(&mut m, 4, COLORS);
            view.set(&mut m, 5, CC_RGBINIT);
            for i in 0..16u64 {
                let _ = m.write_u32_at(COLORS + 4 * i, 0x10_2030 + i as u32);
            }
            key(&ctx, vk);
            let outcome = SystemCalls::call(&ctx, &mut m, "COMDLG32.dll", &ImportName::ByName(name.into()), &Args::new(vec![CC], true), 0);
            assert_eq!(outcome.map(|o| o.value), Some(chosen), "{name} {vk:#x}");
            assert_eq!(view.get32(&mut m, 3), 0x00_00FF, "{name}: the colour at rgbResult");
            let colors: Vec<u32> = (0..16u64).map(|i| m.read_u32_at(COLORS + 4 * i).unwrap()).collect();
            assert_eq!(colors, (0..16).map(|i| 0x10_2030 + i).collect::<Vec<u32>>(), "{name}: written back where they are");
            low_half_untouched(&m);
        }
    }
}
