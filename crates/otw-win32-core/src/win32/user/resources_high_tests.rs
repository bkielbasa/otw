//! A 64-bit program's resource names, file paths and string buffers
//! above 4 GiB (#2171): LoadIconA/W, LoadImageA/W, LoadCursorA/W and
//! LoadBitmapA/W take a name up there whose low half is under 0x10000
//! as a name ("#1" is resource 1), not as that ID; LoadImage and
//! LoadCursorFromFile with a file's path up there load the file;
//! LoadStringA/W write the text there, and LoadStringW with no length
//! writes the text's address as 8 bytes. Each the same as from a low
//! address; nothing lands in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::icon_loaded_tests::{group, image_of, module_with, MODULE};
use super::icon_planes::icon_planes;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const LR_LOADFROMFILE: u64 = 0x10;

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// `text` at `at`, UTF-16 for a W function, else ANSI.
fn text(m: &mut High, at: u64, text: &str, wide: bool) -> u64 {
    let bytes: Vec<u8> = if wide { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() } else { [text.as_bytes(), &[0]].concat() };
    m.write_bytes_at(at, &bytes).unwrap();
    at
}

/// A RT_STRING block (strings 0 to 15) whose string 1 is `text`.
fn string_block(text: &str) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut block = vec![0u8; 2];
    block.extend((units.len() as u16).to_le_bytes());
    block.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    block.extend([0u8; 28]);
    block
}

/// A 64-bit process with a module at MODULE holding icon 1, cursor 2,
/// bitmap 5 and string 1 ("Zapisz plik").
fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let pal4 = image_of("pal4");
    let mut cursor = vec![3u8, 0, 5, 0];
    cursor.extend(&pal4);
    let mut bitmap: Vec<u8> = [40u32, 16, 16].iter().flat_map(|v| v.to_le_bytes()).collect();
    bitmap.extend(1u16.to_le_bytes());
    bitmap.extend(24u16.to_le_bytes());
    bitmap.extend([0u8; 24]);
    bitmap.extend(vec![0x55u8; 16 * 48]);
    module_with(
        &mut m.low.memory,
        &[(14, 1, group(4, pal4.len() as u32, false)), (3, 1, pal4.clone()), (12, 2, group(4, cursor.len() as u32, true)), (1, 1, cursor), (2, 5, bitmap), (6, 1, string_block("Zapisz plik"))],
    );
    (ctx, m)
}

fn size(ctx: &ApiContext, handle: u64) -> Option<(i32, i32)> {
    icon_planes(ctx, handle as u32).map(|p| (p.width, p.height))
}

#[test]
fn resource_names_above_4_gib_are_names_not_ids() {
    let module = u64::from(MODULE);
    for wide in [false, true] {
        let suffix = if wide { 'W' } else { 'A' };
        let f = |base: &str| format!("{base}{suffix}");
        let (ctx, mut m) = x64();
        // At HEAP itself (its low half 0) and just above it: an ID 0 or
        // 0x100 if cut.
        let icon = text(&mut m, HEAP, "#1", wide);
        let loaded = call(&ctx, &mut m, &f("LoadIcon"), &[module, icon]);
        assert_eq!(size(&ctx, loaded), Some((32, 32)), "{}: the module's icon", f("LoadIcon"));
        assert_eq!(size(&ctx, call(&ctx, &mut m, &f("LoadIcon"), &[module, 1])), Some((32, 32)), "by ID alike");
        let sized = call(&ctx, &mut m, &f("LoadImage"), &[module, icon, 1, 16, 16, 0]);
        assert_eq!(size(&ctx, sized), Some((16, 16)), "{}: IMAGE_ICON at 16", f("LoadImage"));
        let name = text(&mut m, HEAP + 0x100, "#2", wide);
        let cursor = call(&ctx, &mut m, &f("LoadCursor"), &[module, name]);
        assert_eq!(icon_planes(&ctx, cursor as u32).and_then(|p| p.hot), Some((3, 5)), "{}: the module's cursor", f("LoadCursor"));
        let cursor = call(&ctx, &mut m, &f("LoadImage"), &[module, name, 2, 0, 0, 0]);
        assert_eq!(icon_planes(&ctx, cursor as u32).and_then(|p| p.hot), Some((3, 5)), "{}: IMAGE_CURSOR", f("LoadImage"));
        let name = text(&mut m, HEAP + 0x200, "#5", wide);
        for function in [f("LoadBitmap"), f("LoadImage")] {
            let args: &[u64] = if function.starts_with("LoadBitmap") { &[module, name] } else { &[module, name, 0, 0, 0, 0] };
            let bitmap = call(&ctx, &mut m, &function, args);
            assert_ne!(bitmap, 0, "{function}: the module's bitmap");
            assert!(matches!(ctx.shared.borrow().gdi.objects.get(&(bitmap as u32)), Some(crate::win32::gdi::GdiObject::Bitmap(_))), "{function}");
        }
        nothing_low(&m);
    }
}

#[test]
fn files_named_above_4_gib_are_loaded() {
    let root = crate::win32::crt::TestDir::drive("resources-2171").kept();
    let dib = image_of("pal4");
    // An .ico and a .cur (its hot spot 3, 5) of the one image, and a .bmp.
    let file = |kind: u8, planes: u16, bits: u16| {
        let mut file: Vec<u8> = vec![0, 0, kind, 0, 1, 0, 16, 16, 0, 0];
        file.extend(planes.to_le_bytes());
        file.extend(bits.to_le_bytes());
        file.extend((dib.len() as u32).to_le_bytes());
        file.extend(22u32.to_le_bytes());
        file.extend(&dib);
        file
    };
    std::fs::write(root.join("app.ico"), file(1, 1, 4)).unwrap();
    std::fs::write(root.join("app.cur"), file(2, 3, 5)).unwrap();
    let mut bmp = b"BM".to_vec();
    let mut info: Vec<u8> = [40u32, 16, 16].iter().flat_map(|v| v.to_le_bytes()).collect();
    info.extend(1u16.to_le_bytes());
    info.extend(24u16.to_le_bytes());
    info.extend([0u8; 24]);
    bmp.extend((14 + info.len() as u32 + 16 * 48).to_le_bytes());
    bmp.extend([0u8; 4]);
    bmp.extend((14 + info.len() as u32).to_le_bytes());
    bmp.extend(info);
    bmp.extend(vec![0x55u8; 16 * 48]);
    std::fs::write(root.join("app.bmp"), bmp).unwrap();
    for wide in [false, true] {
        let suffix = if wide { 'W' } else { 'A' };
        let (ctx, mut m) = x64();
        let image = format!("LoadImage{suffix}");
        let ico = text(&mut m, HEAP + 0x1000, "C:\\app.ico", wide);
        assert_eq!(size(&ctx, call(&ctx, &mut m, &image, &[0, ico, 1, 16, 16, LR_LOADFROMFILE])), Some((16, 16)), "{image}: the .ico");
        let cur = text(&mut m, HEAP + 0x1100, "C:\\app.cur", wide);
        assert_ne!(call(&ctx, &mut m, &image, &[0, cur, 2, 0, 0, LR_LOADFROMFILE]), 0, "{image}: the .cur");
        assert_ne!(call(&ctx, &mut m, &format!("LoadCursorFromFile{suffix}"), &[cur]), 0, "LoadCursorFromFile{suffix}");
        let bmp = text(&mut m, HEAP + 0x1200, "C:\\app.bmp", wide);
        assert_ne!(call(&ctx, &mut m, &image, &[0, bmp, 0, 0, 0, LR_LOADFROMFILE]), 0, "{image}: the .bmp");
        let missing = text(&mut m, HEAP + 0x1300, "C:\\missing.cur", wide);
        assert_eq!(call(&ctx, &mut m, &format!("LoadCursorFromFile{suffix}"), &[missing]), 0, "no such file");
        nothing_low(&m);
    }
}

#[test]
fn load_string_writes_its_text_or_its_address_above_4_gib() {
    let module = u64::from(MODULE);
    let (ctx, mut m) = x64();
    let buffer = HEAP + 0x400;
    assert_eq!(call(&ctx, &mut m, "LoadStringW", &[module, 1, buffer, 32]), 11);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr_at(&mut m, buffer)), "Zapisz plik");
    assert_eq!(call(&ctx, &mut m, "LoadStringA", &[module, 1, buffer + 0x100, 7]), 6);
    assert_eq!(crate::win32::read_cstr_at(&mut m, buffer + 0x100), b"Zapisz", "cut to the buffer");
    // No length: the read-only text's address, pointer-sized.
    m.write_bytes_at(buffer + 0x200, &[0xEE; 16]).unwrap();
    assert_eq!(call(&ctx, &mut m, "LoadStringW", &[module, 1, buffer + 0x200, 0]), 11);
    let at = m.read_u64_at(buffer + 0x200).unwrap();
    assert!(at > u64::from(MODULE) && at < u64::from(MODULE) + 0x10_0000, "in the module: {at:#x}");
    let units: Vec<u16> = m.read_bytes_at(at, 22).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    assert_eq!(String::from_utf16_lossy(&units), "Zapisz plik");
    assert_eq!(m.read_bytes_at(buffer + 0x208, 8).unwrap(), [0xEE; 8], "8 bytes written, no more");
    nothing_low(&m);
}
