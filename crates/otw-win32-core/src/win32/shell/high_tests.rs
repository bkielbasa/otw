//! SHELL32's ordinal exports in a 64-bit program whose ID lists, strings
//! and outs are above 4 GiB (#2028): read and written at their whole
//! addresses (the first list at the heap's start, whose low half 0 was
//! NULL), a pointer into the program's list given back whole, each
//! pointer out 8 bytes, and nothing written in the low 64 KiB.
//!
//! APPBARDATA (shellapi.h) in a 64-bit process: cbSize at 0, hWnd at 8,
//! uCallbackMessage at 16, uEdge at 20, rc at 24, lParam at 40.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

/// The call's value, whole when the subsystem gave it back whole.
fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
    let low = crate::win32::x64::as_call(ctx, args, || dispatch(ctx, m, name, &narrow)).unwrap_or_else(|| panic!("{name} not handled")).value;
    match crate::win32::x64::result_whole(ctx, low) {
        whole if whole as u32 == low && whole > u64::from(u32::MAX) && whole >> 32 != 0xFFFF_FFFF => whole,
        _ => u64::from(low),
    }
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// Two items, "abcd" and "xy", and the terminator: 12 bytes.
const LIST: [u8; 12] = [6, 0, b'a', b'b', b'c', b'd', 4, 0, b'x', b'y', 0, 0];

fn list_bytes(m: &mut High, at: u64, len: usize) -> Vec<u8> {
    m.read_bytes_at(at, len).unwrap()
}

#[test]
fn item_id_lists_above_4_gib_are_read_and_pointed_into_whole() {
    let (ctx, mut m) = x64();
    let list = HEAP;
    m.write_bytes_at(list, &LIST).unwrap();
    assert_eq!(call(&ctx, &mut m, "ILGetSize", &[list]), 12);
    assert_eq!(call(&ctx, &mut m, "ILGetNext", &[list]), list + 6);
    assert_eq!(call(&ctx, &mut m, "ILFindLastID", &[list]), list + 6);
    let clone = call(&ctx, &mut m, "ILClone", &[list]);
    assert!(clone != 0 && clone < 1 << 32, "{clone:#x}");
    assert_eq!(list_bytes(&mut m, clone, 12), LIST);
    assert_eq!(call(&ctx, &mut m, "ILIsEqual", &[list, clone]), 1);
    let first = call(&ctx, &mut m, "ILCloneFirst", &[list]);
    assert_eq!(list_bytes(&mut m, first, 8), [6, 0, b'a', b'b', b'c', b'd', 0, 0]);
    // The first item alone, above 4 GiB: the list's parent, and its child
    // a pointer into the list.
    let parent = HEAP + 0x1_0000;
    m.write_bytes_at(parent, &[6, 0, b'a', b'b', b'c', b'd', 0, 0]).unwrap();
    assert_eq!(call(&ctx, &mut m, "ILIsParent", &[parent, list, 1]), 1);
    assert_eq!(call(&ctx, &mut m, "ILFindChild", &[parent, list]), list + 6);
    let combined = call(&ctx, &mut m, "ILCombine", &[parent, list]);
    assert_eq!(list_bytes(&mut m, combined, 6 + 12), [&LIST[..6], &LIST[..]].concat());
    let real = HEAP + 0x2_0000;
    m.write_u64_at(real, u64::MAX).unwrap();
    assert_eq!(call(&ctx, &mut m, "SHGetRealIDL", &[0, list, real]), u64::from(S_OK));
    let copy = m.read_u64_at(real).unwrap();
    assert!(copy != 0 && copy < 1 << 32, "the list's pointer, 8 bytes: {copy:#x}");
    assert_eq!(list_bytes(&mut m, copy, 12), LIST);
    // An item appended to the program's list: a new list (the program's
    // is not OTW's to free).
    let item = HEAP + 0x3_0000;
    m.write_bytes_at(item, &[3, 0, b'z']).unwrap();
    let appended = call(&ctx, &mut m, "ILAppendID", &[list, item, 1]);
    assert_eq!(list_bytes(&mut m, appended, 15), [&LIST[..10], &[3, 0, b'z', 0, 0]].concat());
    let removed = HEAP + 0x4_0000;
    m.write_bytes_at(removed, &LIST).unwrap();
    assert_eq!(call(&ctx, &mut m, "ILRemoveLastID", &[removed]), 1);
    assert_eq!(list_bytes(&mut m, removed, 8), [6, 0, b'a', b'b', b'c', b'd', 0, 0]);
    low_half_untouched(&m);
}

#[test]
fn paths_guids_folders_and_outs_above_4_gib_are_whole() {
    let drive = crate::win32::crt::TestDir::drive("shell2028");
    let (ctx, mut m) = x64();
    // A list made from a path, its pointer 8 bytes, and its path back.
    let path = HEAP;
    m.write_bytes_at(path, b"C:\\made2028\0").unwrap();
    let pidl_out = HEAP + 0x1_0000;
    m.write_u64_at(pidl_out, u64::MAX).unwrap();
    assert_eq!(call(&ctx, &mut m, "SHILCreateFromPath", &[path, pidl_out, 0]), u64::from(S_OK));
    let pidl = m.read_u64_at(pidl_out).unwrap();
    assert!(pidl != 0 && pidl < 1 << 32, "{pidl:#x}");
    let back = HEAP + 0x2_0000;
    assert_eq!(call(&ctx, &mut m, "SHGetPathFromIDListA", &[pidl, back]), 1);
    assert_eq!(crate::win32::read_cstr_at(&mut m, back), b"C:\\made2028");
    let wide = HEAP + 0x3_0000;
    unicode::write_wide_at(&mut m, wide, &"C:\\made2028\\sub".encode_utf16().collect::<Vec<_>>(), true);
    let from_wide = call(&ctx, &mut m, "ILCreateFromPathW", &[wide]);
    assert_eq!(call(&ctx, &mut m, "SHGetPathFromIDListA", &[from_wide, back]), 1);
    assert_eq!(crate::win32::read_cstr_at(&mut m, back), b"C:\\made2028\\sub");
    // A folder and the one under it, by a wide path up there.
    assert_eq!(call(&ctx, &mut m, "SHCreateDirectoryExW", &[0, wide, 0]), 0);
    assert!(drive.join("made2028").join("sub").is_dir());
    // A CLSID's text up there and the GUID at an out whose low half is 0.
    let (text, guid) = (HEAP + 0x4_0000, 0x9_0000_0000);
    m.write_bytes_at(text, b"{25336920-03F9-11CF-8FD0-00AA00686F13}\0").unwrap();
    assert_eq!(call(&ctx, &mut m, "SHCLSIDFromString", &[text, guid]), u64::from(S_OK));
    assert_eq!(m.read_bytes_at(guid, 4), Some(vec![0x20, 0x69, 0x33, 0x25]));
    // A special folder's path.
    let folder = HEAP + 0x5_0000;
    assert_eq!(call(&ctx, &mut m, "SHGetFolderPathA", &[0, 5, 0, 0, folder]), u64::from(S_OK));
    assert!(crate::win32::read_cstr_at(&mut m, folder).starts_with(b"C:\\"));
    assert_eq!(call(&ctx, &mut m, "SHGetSpecialFolderPathA", &[0, folder + 0x400, 5, 0]), 1);
    assert_eq!(crate::win32::read_cstr_at(&mut m, folder + 0x400), crate::win32::read_cstr_at(&mut m, folder));
    let exe = HEAP + 0x6_0000;
    m.write_bytes_at(exe, b"C:\\x.EXE\0").unwrap();
    assert_eq!(call(&ctx, &mut m, "PathIsExe", &[exe]), 1);
    // Pointer outs: 8 bytes each, NULL.
    let outs = HEAP + 0x7_0000;
    let out = |m: &mut High, i: u64| {
        m.write_u64_at(outs + 8 * i, u64::MAX).unwrap();
        outs + 8 * i
    };
    let o = out(&mut m, 0);
    assert_eq!(call(&ctx, &mut m, "CIDLData_CreateFromIDArray", &[0, 0, 0, o]), u64::from(E_NOTIMPL));
    let o1 = out(&mut m, 1);
    assert_eq!(call(&ctx, &mut m, "SHCreateStdEnumFmtEtc", &[0, 0, o1]), u64::from(E_NOTIMPL));
    let o2 = out(&mut m, 2);
    assert_eq!(call(&ctx, &mut m, "SHCreateShellFolderViewEx", &[0, o2]), u64::from(E_NOTIMPL));
    let (o3, o4) = (out(&mut m, 3), out(&mut m, 4));
    assert_eq!(call(&ctx, &mut m, "Shell_GetImageLists", &[o3, o4]), 0);
    let o5 = out(&mut m, 5);
    let bad = HEAP + 0x8_0000;
    m.write_bytes_at(bad, b"not a guid\0").unwrap();
    assert_eq!(call(&ctx, &mut m, "SHCoCreateInstance", &[bad, 0, 0, guid, o5]), 0x8004_01F3);
    for i in 0..6 {
        assert_eq!(m.read_u64_at(outs + 8 * i), Some(0), "out {i}");
    }
    // DWORD and int outs.
    let (settings, index) = (HEAP + 0x9_0000, HEAP + 0xA_0000);
    m.write_u32_at(settings, 0xAAAA).unwrap();
    assert_eq!(call(&ctx, &mut m, "SHGetSetSettings", &[settings, 2, 0]), 0);
    assert!(m.read_u32_at(settings).unwrap() <= 2);
    m.write_u32_at(index, 0xAAAA).unwrap();
    assert_eq!(call(&ctx, &mut m, "SHMapPIDLToSystemImageListIndex", &[0, pidl, index]), 0);
    assert_eq!(m.read_u32_at(index), Some(0));
    low_half_untouched(&m);
}

/// ABM_GETTASKBARPOS: uEdge and rc at their 64-bit offsets, at the
/// structure's whole address.
#[test]
fn an_app_bars_data_above_4_gib_is_read_and_written_whole() {
    let (ctx, mut m) = x64();
    let data = HEAP;
    m.write_bytes_at(data, &[0xAA; 48]).unwrap();
    m.write_u32_at(data, 48).unwrap();
    assert_eq!(call(&ctx, &mut m, "SHAppBarMessage", &[5, data]), 1);
    assert_eq!(m.read_u32_at(data + 20), Some(3), "ABE_BOTTOM");
    let rect = crate::win32::gdi::read_rect_at(&mut m, data + 24).unwrap();
    assert!(rect.right > rect.left && rect.bottom > rect.top, "{rect:?}");
    assert_eq!(m.read_bytes_at(data + 40, 8), Some(vec![0xAA; 8]), "lParam untouched");
    low_half_untouched(&m);
}
