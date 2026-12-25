//! `xp_user`'s USER32, GDI32, SHELL32, UI Automation and ADVAPI32 calls of
//! a 64-bit program whose buffers, structures and outs are above 4 GiB
//! (#2080): read and written at their whole addresses (COMBOBOXINFO,
//! SHSTOCKICONINFO, TRACKMOUSEEVENT and SHFILEOPSTRUCT at their x64
//! offsets), and nothing written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn call(ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

fn put(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(at, &units).unwrap();
    at
}

fn text(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(m, at))
}

/// USER32's and GDI32's: a buffer's case changed in place (at an address
/// whose low half is 0), a key's name, an accelerator table's entries,
/// a combo box's COMBOBOXINFO (its windows 8 bytes each from 40), a
/// TME_QUERY's answer and the system palette's entries.
#[test]
fn user_and_gdi_buffers_and_structures_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let user32 = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| call(ctx, m, "USER32.dll", name, args);
    let buffer = put(&mut m, HEAP + 0x1_0000, "MiXeD");
    assert_eq!(user32(&ctx, &mut m, "CharUpperBuffW", &[buffer, 5]), 5);
    assert_eq!(text(&mut m, buffer), "MIXED");
    assert_eq!(user32(&ctx, &mut m, "CharLowerBuffW", &[buffer, 3]), 3);
    assert_eq!(text(&mut m, buffer), "mixED");
    // The A key's scan code.
    let name = HEAP + 0x100;
    assert_eq!(user32(&ctx, &mut m, "GetKeyNameTextW", &[0x1E << 16, name, 32]), 1);
    assert_eq!(text(&mut m, name), "A");
    // ACCEL: FVIRTKEY | FCONTROL, Ctrl+S, command 100.
    let accel = HEAP + 0x2_0000;
    m.write_bytes_at(accel, &[0x09, 0, 0x53, 0, 100, 0]).unwrap();
    let table = user32(&ctx, &mut m, "CreateAcceleratorTableW", &[accel, 1]) as u32;
    assert_eq!(ctx.shared.borrow().gui.accelerators.get(&table), Some(&vec![(0x09, 0x53, 100)]));
    // A drop-down list 150 x 24 with its list window.
    let mut combo = crate::win32::GuestWindow { hwnd: 0x300, class: "ComboBox".into(), style: 3, width: 150, height: 24, ..Default::default() };
    combo.control.combo_list = 0x330;
    ctx.shared.borrow_mut().gui.windows.push(combo);
    let info = HEAP + 0x3_0000;
    m.write_bytes_at(info, &[0xAA; 64]).unwrap();
    m.write_u32_at(info, 64).unwrap();
    assert_eq!(user32(&ctx, &mut m, "GetComboBoxInfo", &[0x300, info]), 1);
    let rect: Vec<u32> = (0..4).map(|i| m.read_u32_at(info + 4 + 4 * i).unwrap()).collect();
    assert_eq!((rect[0], rect[1], rect[2]), (3, 3, 130));
    assert_eq!(m.read_u32_at(info + 36), Some(0));
    assert_eq!((m.read_u64_at(info + 40), m.read_u64_at(info + 48), m.read_u64_at(info + 56)), (Some(0x300), Some(0), Some(0x330)));
    // TRACKMOUSEEVENT (64-bit: hwndTrack at 8, dwHoverTime at 16): nothing
    // tracked.
    let track = HEAP + 0x400;
    m.write_bytes_at(track, &[0xAA; 24]).unwrap();
    m.write_u32_at(track, 24).unwrap();
    m.write_u32_at(track + 4, 0x4000_0000).unwrap();
    assert_eq!(user32(&ctx, &mut m, "TrackMouseEvent", &[track]), 1);
    assert_eq!((m.read_u32_at(track + 4), m.read_u64_at(track + 8), m.read_u32_at(track + 16)), (Some(0), Some(0), Some(0)));
    let entries = HEAP + 0x500;
    assert_eq!(call(&ctx, &mut m, "GDI32.dll", "GetSystemPaletteEntries", &[0, 0, 2, entries]), 2);
    assert_eq!(m.read_bytes_at(entries, 4), Some(vec![0, 0, 0, 0]), "black first");
    low_half_untouched(&m);
}

/// SHELL32's, UI Automation's and ADVAPI32's: the desktop folder and the
/// allocator, SHSTOCKICONINFO (hIcon 8 bytes, the index at 16, the path
/// at 24), SHFileOperationW's list read up there (a file that is not
/// there: an error, not nothing done), the reserved UIA objects and
/// IsTextUnicode's text and out.
#[test]
fn shell_uia_and_advapi_outs_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let shell32 = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| call(ctx, m, "SHELL32.dll", name, args);
    let (desktop, malloc) = (HEAP, HEAP + 8);
    assert_eq!(shell32(&ctx, &mut m, "SHGetDesktopFolder", &[desktop]), 0);
    assert_eq!(shell32(&ctx, &mut m, "SHGetMalloc", &[malloc]), 0);
    for out in [desktop, malloc] {
        let object = m.read_u64_at(out).unwrap();
        assert!(object != 0 && object < 0x1_0000_0000, "an object of OTW's, written whole: {object:#x}");
    }
    // SIID_INFO with SHGSI_SYSICONINDEX: imageres.dll's -IDI_INFORMATION.
    let info = HEAP + 0x1_0000;
    m.write_bytes_at(info, &[0xAA; 64]).unwrap();
    m.write_u32_at(info, 544).unwrap();
    assert_eq!(shell32(&ctx, &mut m, "SHGetStockIconInfo", &[79, 0x4000, info]), 0);
    assert_eq!(m.read_u64_at(info + 8), Some(0), "no SHGSI_ICON: no icon, all 8 bytes");
    assert_eq!(m.read_u32_at(info + 20), Some((-32516i32) as u32));
    assert_eq!(text(&mut m, info + 24), "imageres.dll");
    // FO_DELETE of a file that is not there.
    let from = HEAP + 0x2_0000;
    m.write_bytes_at(from, &"C:\\otw-2080-not-there.txt\0\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()).unwrap();
    let op = HEAP + 0x3_0000;
    m.write_bytes_at(op, &[0; 56]).unwrap();
    m.write_u32_at(op + 8, 3).unwrap();
    m.write_u64_at(op + 16, from).unwrap();
    m.write_u32_at(op + 36, 0xAAAA).unwrap();
    assert_ne!(shell32(&ctx, &mut m, "SHFileOperationW", &[op]), 0, "the list read whole");
    assert_eq!(m.read_u32_at(op + 36), Some(0), "fAnyOperationsAborted at 36");
    // UI Automation's reserved objects, their IUnknown and no provider.
    let uia = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| call(ctx, m, "UIAutomationCore.dll", name, args);
    let mixed = HEAP + 0x100;
    assert_eq!(uia(&ctx, &mut m, "UiaGetReservedMixedAttributeValue", &[mixed]), 0);
    let object = m.read_u64_at(mixed).unwrap();
    assert!(object != 0 && object < 0x1_0000_0000);
    let (iid, found) = (HEAP + 0x120, HEAP + 0x140);
    m.write_bytes_at(iid, &[0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]).unwrap();
    assert_eq!(uia(&ctx, &mut m, "UiaReserved_QueryInterface", &[object, iid, found]), 0);
    assert_eq!(m.read_u64_at(found), Some(object));
    let provider = HEAP + 0x150;
    m.write_u64_at(provider, u64::MAX).unwrap();
    uia(&ctx, &mut m, "UiaHostProviderFromHwnd", &[0x300, provider]);
    assert_eq!(m.read_u64_at(provider), Some(0));
    // "Hi" in UTF-16: Unicode.
    let (unicode_text, result) = (HEAP + 0x4_0000, HEAP + 0x160);
    m.write_bytes_at(unicode_text, &[b'H', 0, b'i', 0]).unwrap();
    m.write_u32_at(result, 0xFFFF).unwrap();
    assert_eq!(call(&ctx, &mut m, "ADVAPI32.dll", "IsTextUnicode", &[unicode_text, 4, result]), 1);
    assert_eq!(m.read_u32_at(result), Some(1));
    low_half_untouched(&m);
}

/// EnumResourceNames (round 16c): the type's name read above 4 GiB (it
/// was read at its low half, so no type was found), the callback above
/// 4 GiB called with the type and the program's lParam whole. The module, a PE32+
/// image of one named type "OTW8" holding one resource named "OTW8".
#[test]
fn resource_names_are_enumerated_from_a_type_name_and_to_a_callback_above_4_gib() {
    let (ctx, mut m) = x64();
    let module = 0x40_0000u64;
    m.write_u32_at(module + 0x3c, 0x80).unwrap();
    m.write_bytes_at(module + 0x80, b"PE\0\0").unwrap();
    m.write_bytes_at(module + 0x98, &0x20bu16.to_le_bytes()).unwrap();
    m.write_u32_at(module + 0x104, 16).unwrap(); // NumberOfRvaAndSizes
    m.write_u32_at(module + 0x118, 0x1000).unwrap(); // the resource directory's RVA
    let root = module + 0x1000;
    // The root: one named entry, the type; its names' directory at 0x18.
    m.write_bytes_at(root + 12, &[1, 0, 0, 0]).unwrap();
    m.write_u32_at(root + 16, 0x8000_0040).unwrap();
    m.write_u32_at(root + 20, 0x8000_0018).unwrap();
    // The type's directory: one named entry, the resource.
    m.write_bytes_at(root + 0x18 + 12, &[1, 0, 0, 0]).unwrap();
    m.write_u32_at(root + 0x18 + 16, 0x8000_0040).unwrap();
    m.write_u32_at(root + 0x18 + 20, 0x8000_0060).unwrap();
    // IMAGE_RESOURCE_DIR_STRING_U "OTW8".
    m.write_bytes_at(root + 0x40, &4u16.to_le_bytes()).unwrap();
    m.write_bytes_at(root + 0x42, &"OTW8".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()).unwrap();
    let kind = put(&mut m, HEAP + 0x1_0000_0000, "otw8");
    let (callback, data) = (0x8_4000_2000u64, 0x8_1234_5678u64);
    m.low.result = 1;
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "EnumResourceNamesW", &[module, kind, callback, data]), 1);
    // (The callback reached through x64's thunk for it.)
    let (_, args) = m.low.calls.last().cloned().expect("the callback called");
    assert_eq!((args[0], args[1], args[3]), (module, kind, data));
    low_half_untouched(&m);
}
