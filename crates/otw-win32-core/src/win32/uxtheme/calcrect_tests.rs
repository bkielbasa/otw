//! DrawThemeTextEx measuring (DT_CALCRECT with DTTOPTS' DTT_CALCRECT,
//! whose rectangle is documented as an out one), as the VCL measures the
//! items of a menu it draws (#2814), for a 32- and a 64-bit program. One
//! of the two alone leaves the rectangle: `tests.rs`, theme488b.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::look::Class;
use super::{handle, S_OK};
use crate::kernel::pe::ImportName;
use crate::win32::gfx::Rect;
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{gdi, ApiContext, GuestMemory};

const TEXT: u32 = 0x3000;
const RECT: u32 = 0x3100;
const OPTIONS: u32 = 0x3200;
const DTT_CALCRECT: u32 = 0x200;
const DT_CALCRECT: u32 = 0x400;
/// DT_SINGLELINE | DT_EXPANDTABS | DT_NOCLIP.
const SINGLE: u32 = 0x160;
const MENU_POPUPITEM: u32 = 14;

fn call(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
}

#[test]
fn draw_theme_text_ex_measures_a_text_when_both_flags_say_so() {
    for (ctx, mut memory) in [x86(), x64()] {
        ctx.shared.borrow_mut().uxtheme.themed = true;
        let units: Vec<u8> = "Preferences\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        memory.write_bytes(TEXT, &units).unwrap();
        memory.write_bytes(OPTIONS, &[0; 72]).unwrap();
        // (dwSize: 72 in the 64-bit layout, 64 in the 32-bit one.)
        let size = if memory.ptr_size() == 8 { 72 } else { 64 };
        memory.write_u32(OPTIONS, size).unwrap();
        let dc = call(&ctx, &mut memory, "GDI32.dll", "CreateCompatibleDC", &[0]);
        let empty = Rect::new(5, 7, 5, 7);
        let mut measure = |options: u32, flags: u32| {
            memory.write_u32(OPTIONS + 4, options).unwrap();
            gdi::write_rect(&mut memory, RECT, empty).unwrap();
            let args = [handle(Class::Menu), dc, MENU_POPUPITEM, 1, TEXT, 11, flags, RECT, OPTIONS];
            assert_eq!(call(&ctx, &mut memory, "UxTheme.dll", "DrawThemeTextEx", &args), S_OK);
            gdi::read_rect(&mut memory, RECT).unwrap()
        };
        assert_eq!(measure(DTT_CALCRECT, SINGLE), empty);
        assert_eq!(measure(0, SINGLE | DT_CALCRECT), empty);
        let measured = measure(DTT_CALCRECT, SINGLE | DT_CALCRECT);
        // As DrawText measures it in the DC's font.
        gdi::write_rect(&mut memory, RECT, empty).unwrap();
        call(&ctx, &mut memory, "USER32.dll", "DrawTextW", &[dc, TEXT, 11, RECT, SINGLE | DT_CALCRECT]);
        assert_eq!(Some(measured), gdi::read_rect(&mut memory, RECT));
        assert_eq!((measured.left, measured.top), (5, 7));
        assert!(measured.width() > 40 && measured.height() > 8, "{measured:?}");
    }
}
