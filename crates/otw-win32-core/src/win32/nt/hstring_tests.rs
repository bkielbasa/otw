//! Tests of HSTRINGs' layout.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::nt6::testing::x64;

#[test]
fn hstrings_are_laid_out_as_windows_lays_them_out() {
    // C++/WinRT makes its own strings (flags, length, two paddings,
    // then the characters' address) and passes them to
    // RoGetActivationFactory; Qt 6 ended when the class it asked for
    // could not be read.
    use crate::win32::GuestMemory;
    let (ctx, mut memory) = x64();
    // The Windows Runtime class OTW has (`winrt`).
    let class = "Windows.UI.ViewManagement.UISettings";
    let units: Vec<u8> = class.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes(0x2000, &units);
    let _ = memory.write_u32(0x1000, 0);
    let _ = memory.write_u32(0x1004, class.len() as u32);
    let _ = memory.write_u64(0x1010, 0x2000);
    assert_eq!(super::hstring_text(&mut memory, 0x1000u32), class);
    // A reference made here reads back the same way.
    let made = super::call(&ctx, &mut memory, "WindowsCreateStringReference", &[0x2000, class.len() as u64, 0x3000, 0x3100]).unwrap();
    assert_eq!(made.wide, Some(0));
    assert_eq!(memory.read_u64(0x3100), Some(0x3000));
    assert_eq!(super::hstring_text(&mut memory, 0x3000u32), class);
    // Its activation factory (the leaf `winrt`'s): `otw-vm`'s
    // `leaves::tests` (#405).
}
