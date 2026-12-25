//! A 64-bit program's out pointers, buffers and in pointers above 4 GiB
//! (#1690): each kind the flat API writes (handles, counts, BOOLs, rects,
//! arrays, structures, strings) and reads (points, strings, pixels) at its
//! whole address.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::High;

/// Where the program's heap is: above 4 GiB.
const HEAP: u64 = 0x2_0000_0000;

fn x64() -> ApiContext {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx
}

fn gdip(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u32 {
    let outcome = call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} is not offered"));
    outcome.wide.unwrap_or(u64::from(outcome.value)) as u32
}

fn dword(m: &mut High, at: u64) -> u32 {
    read_dword(m, at).unwrap()
}

fn floats(m: &mut High, at: u64, n: usize) -> Vec<f32> {
    m.read_bytes_at(at, 4 * n).unwrap().chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

fn put_floats(m: &mut High, at: u64, values: &[f32]) {
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = m.write_bytes_at(at, &bytes);
}

#[test]
fn handles_counts_rects_and_arrays_go_to_a_64_bit_programs_outs_above_4_gib() {
    let (ctx, mut m) = (x64(), High::new());
    // GdiplusStartup: the token whole; its input read there too.
    let _ = m.write_bytes_at(HEAP + 0x100, &1u32.to_le_bytes());
    assert_eq!(gdip(&ctx, &mut m, "GdiplusStartup", &[HEAP, HEAP + 0x100, 0]), OK);
    assert_eq!(read_pointer(&mut m, HEAP), 1);
    // A handle and an array of REALs.
    assert_eq!(gdip(&ctx, &mut m, "GdipCreateMatrix", &[HEAP + 8]), OK);
    let matrix = read_pointer(&mut m, HEAP + 8);
    assert!(matches!(get(&ctx, matrix as u32), Some(Object::Matrix(_))));
    assert_eq!(gdip(&ctx, &mut m, "GdipGetMatrixElements", &[matrix, HEAP + 0x200]), OK);
    assert_eq!(floats(&mut m, HEAP + 0x200, 6), [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    assert_eq!(gdip(&ctx, &mut m, "GdipIsMatrixIdentity", &[matrix, HEAP + 0x220]), OK);
    assert_eq!(dword(&mut m, HEAP + 0x220), 1, "a BOOL");
    // A path from points read above 4 GiB; its count, bounds and points
    // written there.
    assert_eq!(gdip(&ctx, &mut m, "GdipCreatePath", &[0, HEAP + 0x10]), OK);
    let path = read_pointer(&mut m, HEAP + 0x10);
    put_floats(&mut m, HEAP + 0x300, &[10.0, 20.0, 40.0, 60.0]);
    assert_eq!(gdip(&ctx, &mut m, "GdipAddPathLine2", &[path, HEAP + 0x300, 2]), OK);
    assert_eq!(gdip(&ctx, &mut m, "GdipGetPointCount", &[path, HEAP + 0x18]), OK);
    assert_eq!(dword(&mut m, HEAP + 0x18), 2);
    assert_eq!(gdip(&ctx, &mut m, "GdipGetPathWorldBounds", &[path, HEAP + 0x400, 0, 0]), OK);
    assert_eq!(floats(&mut m, HEAP + 0x400, 4), [10.0, 20.0, 30.0, 40.0]);
    assert_eq!(gdip(&ctx, &mut m, "GdipGetPathPoints", &[path, HEAP + 0x500, 2]), OK);
    assert_eq!(floats(&mut m, HEAP + 0x500, 4), [10.0, 20.0, 40.0, 60.0]);
    // PathData: its count written there, its arrays' pointers read whole.
    let _ = m.write_bytes_at(HEAP + 0x608, &(HEAP + 0x700).to_le_bytes());
    let _ = m.write_bytes_at(HEAP + 0x610, &(HEAP + 0x800).to_le_bytes());
    assert_eq!(gdip(&ctx, &mut m, "GdipGetPathData", &[path, HEAP + 0x600]), OK);
    assert_eq!(dword(&mut m, HEAP + 0x600), 2);
    assert_eq!(floats(&mut m, HEAP + 0x700, 4), [10.0, 20.0, 40.0, 60.0]);
    assert_eq!(m.read_bytes_at(HEAP + 0x800, 2).unwrap(), [0, 1], "a start and a line");
    // Nothing went to the outs' low halves.
    assert_eq!(m.low.read_bytes(0, 0x900), Some(vec![0; 0x900]));
}

#[test]
fn strings_and_structures_go_to_and_come_from_a_64_bit_programs_buffers_above_4_gib() {
    let (ctx, mut m) = (x64(), High::new());
    // A family by a name read above 4 GiB, its name written there.
    let name: Vec<u8> = "Arial".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes_at(HEAP + 0x100, &name);
    assert_eq!(gdip(&ctx, &mut m, "GdipCreateFontFamilyFromName", &[HEAP + 0x100, 0, HEAP]), OK);
    let family = read_pointer(&mut m, HEAP);
    assert_eq!(gdip(&ctx, &mut m, "GdipGetFamilyName", &[family, HEAP + 0x200, 0]), OK);
    assert_eq!(read_wide(&mut m, HEAP + 0x200), "Arial".encode_utf16().collect::<Vec<_>>());
    // ImageCodecInfo: the array and the strings after it, their pointers
    // whole (CodecName at 32 of a 104-byte entry).
    assert_eq!(gdip(&ctx, &mut m, "GdipGetImageEncodersSize", &[HEAP + 8, HEAP + 0xC]), OK);
    let (count, size) = (dword(&mut m, HEAP + 8), dword(&mut m, HEAP + 0xC));
    assert!(count > 0 && size > 0);
    assert_eq!(gdip(&ctx, &mut m, "GdipGetImageEncoders", &[u64::from(count), u64::from(size), HEAP + 0x1000]), OK);
    let codec_name = read_pointer(&mut m, HEAP + 0x1000 + 32);
    assert!(codec_name > HEAP + 0x1000 && codec_name < HEAP + 0x1000 + u64::from(size), "{codec_name:#x}");
    assert!(!read_wide(&mut m, codec_name).is_empty());
}

#[test]
fn a_64_bit_programs_pixels_above_4_gib_are_read_and_locked_whole() {
    let (ctx, mut m) = (x64(), High::new());
    // A bitmap over the program's pixels above 4 GiB (one ARGB pixel).
    let _ = m.write_bytes_at(HEAP + 0x100, &0xFF11_2233u32.to_le_bytes());
    assert_eq!(gdip(&ctx, &mut m, "GdipCreateBitmapFromScan0", &[1, 1, 4, u64::from(image::FORMAT_32BPP_ARGB), HEAP + 0x100, HEAP]), OK);
    let bitmap = read_pointer(&mut m, HEAP);
    assert_eq!(gdip(&ctx, &mut m, "GdipBitmapGetPixel", &[bitmap, 0, 0, HEAP + 8]), OK);
    assert_eq!(dword(&mut m, HEAP + 8), 0xFF11_2233);
    // SetPixel writes the program's pixels back there.
    assert_eq!(gdip(&ctx, &mut m, "GdipBitmapSetPixel", &[bitmap, 0, 0, 0xFF44_5566]), OK);
    assert_eq!(dword(&mut m, HEAP + 0x100), 0xFF44_5566);
    // LockBits into the program's own buffer above 4 GiB
    // (ImageLockModeRead | ImageLockModeUserInputBuf): BitmapData read
    // and written there, the pixels copied into the buffer.
    let data = HEAP + 0x200;
    let _ = m.write_bytes_at(data + 8, &4u32.to_le_bytes());
    let _ = m.write_bytes_at(data + 16, &(HEAP + 0x300).to_le_bytes());
    let rect: Vec<u8> = [0u32, 0, 1, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
    let _ = m.write_bytes_at(HEAP + 0x280, &rect);
    assert_eq!(gdip(&ctx, &mut m, "GdipBitmapLockBits", &[bitmap, HEAP + 0x280, 1 | 4, u64::from(image::FORMAT_32BPP_ARGB), data]), OK);
    assert_eq!((dword(&mut m, data), dword(&mut m, data + 4), dword(&mut m, data + 8)), (1, 1, 4));
    assert_eq!(read_pointer(&mut m, data + 16), HEAP + 0x300, "Scan0 whole");
    assert_eq!(dword(&mut m, HEAP + 0x300), 0xFF44_5566);
    assert_eq!(gdip(&ctx, &mut m, "GdipBitmapUnlockBits", &[bitmap, data]), OK);
}

/// A private collection's font memory above 4 GiB goes to GDI32 whole
/// (#1710).
#[test]
fn a_64_bit_programs_private_font_memory_above_4_gib_is_added_whole() {
    let (ctx, mut m) = (x64(), High::new());
    let _ = m.write_bytes_at(HEAP + 0x100, &1u32.to_le_bytes());
    assert_eq!(gdip(&ctx, &mut m, "GdiplusStartup", &[HEAP, HEAP + 0x100, 0]), OK);
    assert_eq!(gdip(&ctx, &mut m, "GdipNewPrivateFontCollection", &[HEAP + 8]), OK);
    let collection = read_pointer(&mut m, HEAP + 8);
    let caption = include_bytes!("../../../../../binaries/fonts/OTWCAPTION.TTF");
    let font = HEAP + 0x1_0000;
    let _ = m.write_bytes_at(font, caption);
    // Its low half holds no font: a cut address fails (GenericError).
    assert_eq!(gdip(&ctx, &mut m, "GdipPrivateAddMemoryFont", &[collection, font, caption.len() as u64]), OK);
}

/// An object or a block above 4 GiB whose low half is one of OTW's (Round
/// 19 of #2028): none of OTW's, so InvalidParameter, and the brush,
/// matrix and image at its low half are neither deleted nor read; GdipFree
/// of it frees none of GdipAlloc's blocks.
#[test]
fn an_object_above_4_gib_is_none_of_otws() {
    let (ctx, mut m) = (x64(), High::new());
    let alias = |handle: u64| (1 << 32) | handle;
    assert_eq!(gdip(&ctx, &mut m, "GdipCreateSolidFill", &[0xFF00_FF00, HEAP]), OK);
    let brush = read_pointer(&mut m, HEAP);
    assert_eq!(gdip(&ctx, &mut m, "GdipCreateMatrix", &[HEAP + 8]), OK);
    let matrix = read_pointer(&mut m, HEAP + 8);
    assert_eq!(gdip(&ctx, &mut m, "GdipCreateBitmapFromScan0", &[4, 3, 0, 0x26_200A, 0, HEAP + 0x10]), OK);
    let image = read_pointer(&mut m, HEAP + 0x10);
    for (name, object) in [("GdipDeleteBrush", brush), ("GdipDeleteMatrix", matrix), ("GdipDisposeImage", image)] {
        assert_eq!(gdip(&ctx, &mut m, name, &[alias(object)]), INVALID_PARAMETER, "{name}");
    }
    assert_eq!(gdip(&ctx, &mut m, "GdipGetBrushType", &[alias(brush), HEAP + 0x20]), INVALID_PARAMETER);
    // Still there.
    assert_eq!(gdip(&ctx, &mut m, "GdipGetBrushType", &[brush, HEAP + 0x20]), OK);
    assert_eq!(dword(&mut m, HEAP + 0x20), 0, "BrushTypeSolidColor");
    assert_eq!(gdip(&ctx, &mut m, "GdipIsMatrixIdentity", &[matrix, HEAP + 0x24]), OK);
    assert_eq!(gdip(&ctx, &mut m, "GdipGetImageWidth", &[image, HEAP + 0x28]), OK);
    assert_eq!(dword(&mut m, HEAP + 0x28), 4);
    for (name, object) in [("GdipDeleteBrush", brush), ("GdipDeleteMatrix", matrix), ("GdipDisposeImage", image)] {
        assert_eq!(gdip(&ctx, &mut m, name, &[object]), OK, "{name}");
    }
    // GdipAlloc's block.
    let block = gdip(&ctx, &mut m, "GdipAlloc", &[64]);
    assert_ne!(block, 0);
    gdip(&ctx, &mut m, "GdipFree", &[alias(u64::from(block))]);
    assert!(ctx.shared.borrow().heap.size_of(block).is_some(), "GdipAlloc's block is still there");
    gdip(&ctx, &mut m, "GdipFree", &[u64::from(block)]);
    assert!(ctx.shared.borrow().heap.size_of(block).is_none(), "freed");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
