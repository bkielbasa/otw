//! The keyboard-layout calls take a 64-bit program's pointers whole
//! (#2028): LoadKeyboardLayout read the KLID at its low half (one whose
//! low half is 0 was read at 0), GetKeyboardLayoutName wrote the name
//! there, GetKeyboardLayoutList its HKLs (an array whose low half is 0
//! was none). Only the arguments' widths changed: the layouts answered
//! are as before. Every pointer is at 0x8_0000_0000 or above; nothing
//! lands in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;
use crate::win32::GuestMemoryAt;

const HEAP: u64 = 0x8_0000_0000;

/// `name` called as a 64-bit program calls it: the narrow arguments, the
/// whole ones in flight.
fn user32(ctx: &ApiContext, m: &mut High, name: &str, whole: &[u64]) -> u32 {
    let narrow: Vec<u32> = whole.iter().map(|&value| value as u32).collect();
    crate::win32::x64::as_call(ctx, whole, || dispatch(ctx, m, name, &narrow)).unwrap_or_else(|| panic!("{name} not handled")).value
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn layout_names_and_lists_are_read_and_written_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let klid = HEAP;
    unicode::write_wide_at(&mut m, klid, &"00000409".encode_utf16().collect::<Vec<_>>(), true);
    assert_eq!(user32(&ctx, &mut m, "LoadKeyboardLayoutW", &[klid, 0]), 0x0409_0409);
    m.write_bytes_at(HEAP + 0x40, b"00000409\0").unwrap();
    assert_eq!(user32(&ctx, &mut m, "LoadKeyboardLayoutA", &[HEAP + 0x40, 0]), 0x0409_0409);
    let expected = kbdlayout::klid_text(kbdlayout::of(layout(&ctx)).klid);
    let name = HEAP + 0x100;
    assert_eq!(user32(&ctx, &mut m, "GetKeyboardLayoutNameW", &[name]), 1);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr_at(&mut m, name)), expected);
    assert_eq!(user32(&ctx, &mut m, "GetKeyboardLayoutNameA", &[name + 0x40]), 1);
    assert_eq!(crate::win32::read_cstr_at(&mut m, name + 0x40), expected.as_bytes());
    // The list into an array at an address whose low half is 0.
    let array = HEAP + 0x1_0000_0000;
    let count = user32(&ctx, &mut m, "GetKeyboardLayoutList", &[0, 0]);
    assert!(count >= 1);
    assert_eq!(user32(&ctx, &mut m, "GetKeyboardLayoutList", &[u64::from(count), array]), count);
    let hkls: Vec<u64> = (0..u64::from(count)).map(|i| m.read_u64_at(array + 8 * i).unwrap()).collect();
    assert!(hkls.contains(&0x0409_0409), "{hkls:x?}");
    low_half_untouched(&m);
}
