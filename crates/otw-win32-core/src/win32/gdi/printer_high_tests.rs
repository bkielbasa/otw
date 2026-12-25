//! The printer's calls and GDI's packed DIBs, region data and bitmap bits
//! take a 64-bit program's pointers whole (#2126, #2028): CreateDC's and
//! CreateIC's DEVMODE, WINSPOOL's names, buffers, outs and DEVMODEs, the
//! packed DIB of CreateDIBPatternBrushPt, ExtCreateRegion's XFORM and
//! RGNDATA, and GetBitmapBits'/SetBitmapBits' bits were read and written
//! at their low halves. Every pointer is at 0x8_0000_0000 or above (the
//! first at its start, its low half 0); nothing lands in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::printer::{self, Page, DMPAPER_LETTER, DM_IN_BUFFER, DM_OUT_BUFFER, HANDLE, NAME};
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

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

fn gdi32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    call(ctx, m, "GDI32.dll", name, args)
}

fn put(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    m.write_bytes_at(at, bytes).unwrap();
    at
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// CreateDCA and CreateICA for the printer read its DEVMODE whole: Letter
/// in landscape is 3300 by 2550 dots, not the default A4's.
#[test]
fn create_dc_reads_the_printers_devmode_whole() {
    let (ctx, mut m) = x64();
    let device = put(&mut m, HEAP + 0x100, b"OTW PDF\0");
    let devmode = HEAP;
    printer::write_devmode(&mut m, devmode, false, Page { paper: DMPAPER_LETTER, landscape: true });
    for name in ["CreateDCA", "CreateICA"] {
        let dc = gdi32(&ctx, &mut m, name, &[0, device, 0, devmode]);
        assert_ne!(dc, 0, "{name}");
        assert_eq!((gdi32(&ctx, &mut m, "GetDeviceCaps", &[dc, 8]), gdi32(&ctx, &mut m, "GetDeviceCaps", &[dc, 10])), (3300, 2550), "{name}");
    }
    low_half_untouched(&m);
}

/// GetDefaultPrinterW, OpenPrinterW (its HANDLE out pointer-sized),
/// DocumentPropertiesW and EnumPrintersW with every pointer above 4 GiB.
#[test]
fn winspool_reads_and_writes_every_pointer_whole() {
    let (ctx, mut m) = x64();
    let (buffer, size) = (HEAP, HEAP + 0x100);
    m.write_u32_at(size, 64).unwrap();
    assert_eq!(call(&ctx, &mut m, "winspool.drv", "GetDefaultPrinterW", &[buffer, size]), 1);
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr_at(&mut m, buffer)), NAME);
    assert_eq!(m.read_u32_at(size), Some(NAME.len() as u32 + 1));
    let handle = HEAP + 0x200;
    m.write_u64_at(handle, u64::MAX).unwrap();
    assert_eq!(call(&ctx, &mut m, "winspool.drv", "OpenPrinterW", &[buffer, handle, 0]), 1);
    assert_eq!(m.read_u64_at(handle), Some(u64::from(HANDLE)), "a HANDLE, 8 bytes");
    // The input's Letter in landscape, given back in the out.
    let (out, input) = (HEAP + 0x1000, HEAP + 0x2000);
    printer::write_devmode(&mut m, input, true, Page { paper: DMPAPER_LETTER, landscape: true });
    let mode = u64::from(DM_IN_BUFFER | DM_OUT_BUFFER);
    assert_eq!(call(&ctx, &mut m, "winspool.drv", "DocumentPropertiesW", &[0, u64::from(HANDLE), buffer, out, input, mode]), 1);
    assert!(printer::is_wide(&mut m, out));
    assert_eq!(printer::read_devmode(&mut m, out, true, Page::default()), Page { paper: DMPAPER_LETTER, landscape: true });
    // PRINTER_INFO_4 (name, server, attributes): the name's pointer whole,
    // into the buffer above 4 GiB.
    let (list, needed, count) = (HEAP + 0x3000, HEAP + 0x300, HEAP + 0x304);
    assert_eq!(call(&ctx, &mut m, "winspool.drv", "EnumPrintersW", &[2, 0, 4, list, 0x1000, needed, count]), 1);
    assert_eq!(m.read_u32_at(count), Some(1));
    let name = m.read_u64_at(list).unwrap();
    assert!(name > list && name < list + 0x1000, "pPrinterName in the buffer: {name:#x}");
    assert_eq!(String::from_utf16_lossy(&unicode::read_wstr_at(&mut m, name)), NAME);
    low_half_untouched(&m);
}

/// A packed 2 by 1, 32 bits a pixel DIB at `at`.
fn packed_dib(m: &mut High, at: u64) -> u64 {
    let mut bytes: Vec<u8> = [40i32, 2, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&32u16.to_le_bytes());
    bytes.extend_from_slice(&[0; 24]);
    bytes.extend_from_slice(&[0x10, 0x20, 0x30, 0, 0x40, 0x50, 0x60, 0]);
    put(m, at, &bytes)
}

#[test]
fn pattern_brushes_regions_and_bitmap_bits_are_read_and_written_whole() {
    let (ctx, mut m) = x64();
    let dib = packed_dib(&mut m, HEAP);
    assert_ne!(gdi32(&ctx, &mut m, "CreateDIBPatternBrushPt", &[dib, 0]), 0, "the packed DIB read whole");
    // RGNDATA: dwSize 32, RDH_RECTANGLES, one rectangle, then (2, 3)-(6, 7).
    let header: Vec<u8> = [32u32, 1, 1, 16, 2, 3, 6, 7, 2, 3, 6, 7].iter().flat_map(|v| v.to_le_bytes()).collect();
    let data = put(&mut m, HEAP + 0x1000, &header);
    let region = gdi32(&ctx, &mut m, "ExtCreateRegion", &[0, 48, data]);
    assert_ne!(region, 0);
    assert_eq!((gdi32(&ctx, &mut m, "PtInRegion", &[region, 3, 4]), gdi32(&ctx, &mut m, "PtInRegion", &[region, 1, 1])), (1, 0));
    // An XFORM moving it by (10, 0).
    let xform: Vec<u8> = [1.0f32, 0.0, 0.0, 1.0, 10.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    let xform = put(&mut m, HEAP + 0x1100, &xform);
    let moved = gdi32(&ctx, &mut m, "ExtCreateRegion", &[xform, 48, data]);
    assert_eq!((gdi32(&ctx, &mut m, "PtInRegion", &[moved, 13, 4]), gdi32(&ctx, &mut m, "PtInRegion", &[moved, 3, 4])), (1, 0));
    // A 2 by 1 bitmap's bits in and out.
    let bitmap = gdi32(&ctx, &mut m, "CreateBitmap", &[2, 1, 1, 32, 0]);
    let bits = put(&mut m, HEAP + 0x2000, &[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(gdi32(&ctx, &mut m, "SetBitmapBits", &[bitmap, 8, bits]), 8);
    let back = HEAP + 0x2100;
    assert_eq!(gdi32(&ctx, &mut m, "GetBitmapBits", &[bitmap, 8, back]), 8);
    assert_eq!(m.read_bytes_at(back, 8).unwrap(), vec![1, 2, 3, 4, 5, 6, 7, 8]);
    low_half_untouched(&m);
}
