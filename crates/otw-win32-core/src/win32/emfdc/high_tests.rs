//! A 64-bit program drawing on a metafile DC with its points, counts,
//! types, text, advances, rectangles, BITMAPINFO and bits above 4 GiB
//! (#2064): the metafile DC's arms read them whole, and the metafile
//! calls' names, frames, descriptions and buffers too. Nothing is
//! written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::emf::{self, emr, Record};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory};

const HEAP: u64 = 0x8_0000_0000;

fn gdi32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "GDI32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    m.write_bytes_at(at, bytes).unwrap();
    at
}

fn ints(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn a_metafile_dc_takes_a_64_bit_programs_buffers_above_4_gib_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    // CreateEnhMetaFileW(reference, no file, frame, "Prog\0Title\0\0").
    let frame = put(&mut m, HEAP, &ints(&[0, 0, 1000, 1000]));
    let mut description = wide("Prog");
    description.extend(wide("Title"));
    description.extend([0, 0]);
    let description = put(&mut m, HEAP + 0x20, &description);
    let dc = gdi32(&ctx, &mut m, "CreateEnhMetaFileW", &[0, 0, frame, description]);
    assert_ne!(dc, 0);
    // The Poly* family's points, counts and types.
    let points = put(&mut m, HEAP + 0x100, &ints(&[1, 2, 30, 40, 50, 6]));
    assert_eq!(gdi32(&ctx, &mut m, "Polyline", &[dc, points, 3]), 1);
    assert_eq!(gdi32(&ctx, &mut m, "Polygon", &[dc, points, 3]), 1);
    let counts = put(&mut m, HEAP + 0x140, &ints(&[2]));
    assert_eq!(gdi32(&ctx, &mut m, "PolyPolyline", &[dc, points, counts, 1]), 1);
    let types = put(&mut m, HEAP + 0x160, &[6, 2, 2]);
    assert_eq!(gdi32(&ctx, &mut m, "PolyDraw", &[dc, points, types, 3]), 1);
    // TextOutW's text, ExtTextOutW's rectangle, text and advances.
    let text = put(&mut m, HEAP + 0x180, &wide("Hi"));
    assert_eq!(gdi32(&ctx, &mut m, "TextOutW", &[dc, 5, 6, text, 2]), 1);
    let rect = put(&mut m, HEAP + 0x1A0, &ints(&[1, 1, 90, 20]));
    let dx = put(&mut m, HEAP + 0x1C0, &ints(&[7, 8]));
    assert_eq!(gdi32(&ctx, &mut m, "ExtTextOutW", &[dc, 5, 6, 4, rect, text, 2, dx]), 1);
    // SetDIBitsToDevice's BITMAPINFO and bits: 2 by 2, 32 bits a pixel.
    let mut header = ints(&[40, 2, 2]);
    header.extend(1u16.to_le_bytes());
    header.extend(32u16.to_le_bytes());
    header.extend([0; 24]);
    let info = put(&mut m, HEAP + 0x200, &header);
    let bits = put(&mut m, HEAP + 0x240, &[0x11; 16]);
    assert_eq!(gdi32(&ctx, &mut m, "SetDIBitsToDevice", &[dc, 0, 0, 2, 2, 0, 0, 0, 2, bits, info, 0]), 2);
    // GdiComment's data.
    let comment = put(&mut m, HEAP + 0x280, b"note");
    assert_eq!(gdi32(&ctx, &mut m, "GdiComment", &[dc, 4, comment]), 1);
    let hemf = gdi32(&ctx, &mut m, "CloseEnhMetaFile", &[dc]);
    assert_ne!(hemf, 0);
    // The file, its header and description, into buffers up there.
    let size = gdi32(&ctx, &mut m, "GetEnhMetaFileBits", &[hemf, 0, 0]);
    let file_at = HEAP + 0x1000;
    assert_eq!(gdi32(&ctx, &mut m, "GetEnhMetaFileBits", &[hemf, size, file_at]), size);
    let file = m.read_bytes_at(file_at, size as usize).unwrap();
    let header_at = HEAP + 0x3000;
    assert_eq!(gdi32(&ctx, &mut m, "GetEnhMetaFileHeader", &[hemf, 108, header_at]), 108);
    assert_eq!(m.read_bytes_at(header_at, 108).unwrap(), file[..108]);
    let text_at = HEAP + 0x3100;
    assert_eq!(gdi32(&ctx, &mut m, "GetEnhMetaFileDescriptionW", &[hemf, 32, text_at]), 12);
    assert_eq!(m.read_bytes_at(text_at, 10), Some(wide("Prog")));
    let records: Vec<Record> = emf::records(&file).into_iter().map(|(_, r)| Record::parse(r)).collect();
    let header = emf::Header::parse(&file).unwrap();
    assert_eq!(header.frame, [0, 0, 1000, 1000], "the frame, read whole");
    let polys: Vec<_> = records.iter().filter_map(|r| if let Record::Poly { points, .. } = r { Some(points.clone()) } else { None }).collect();
    assert_eq!(polys, vec![vec![(1, 2), (30, 40), (50, 6)]; 2]);
    assert!(records.iter().any(|r| matches!(r, Record::PolyPoly { counts, points, .. } if *counts == [2] && points[1] == (30, 40))));
    assert!(records.iter().any(|r| matches!(r, Record::PolyDraw { types, .. } if *types == [6, 2, 2])));
    let texts: Vec<_> = records.iter().filter_map(|r| if let Record::Text(t) = r { Some((t.chars.clone(), t.rect, t.dx.clone())) } else { None }).collect();
    assert_eq!(texts.len(), 2);
    assert_eq!(texts[0].0, [u16::from(b'H'), u16::from(b'i')]);
    assert_eq!((texts[1].1, texts[1].2.clone()), ([1, 1, 90, 20], vec![7, 8]));
    assert!(records.iter().any(|r| matches!(r, Record::DiBits(d) if d.kind == emr::SETDIBITSTODEVICE && d.dib.as_ref().is_some_and(|dib| dib.bits == [0x11; 16]))));
    assert!(records.iter().any(|r| matches!(r, Record::Comment(data) if data == b"note")));
    // SetEnhMetaFileBits from the bytes up there: the same file.
    let again = gdi32(&ctx, &mut m, "SetEnhMetaFileBits", &[size, file_at]);
    assert_ne!(again, 0);
    assert_eq!(gdi32(&ctx, &mut m, "GetEnhMetaFileBits", &[again, size, HEAP + 0x4000]), size);
    assert_eq!(m.read_bytes_at(HEAP + 0x4000, size as usize), Some(file));
    low_half_untouched(&m);
}

/// PlayEnhMetaFileRecord with a 64-bit program's handle table and records
/// above 4 GiB (#2080): the objects the records make are kept in the
/// table's 8-byte slots up there, and drawn with from there.
#[test]
fn a_64_bit_programs_handle_table_above_4_gib_is_whole() {
    use crate::win32::GuestMemoryAt;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let dc = gdi32(&ctx, &mut m, "CreateCompatibleDC", &[0]);
    let bitmap = gdi32(&ctx, &mut m, "CreateBitmap", &[40, 40, 1, 32, 0]);
    gdi32(&ctx, &mut m, "SelectObject", &[dc, bitmap]);
    gdi32(&ctx, &mut m, "PatBlt", &[dc, 0, 0, 40, 40, 0x00FF_0062]);
    let (table, record) = (put(&mut m, HEAP + 0x1_0000, &[0; 24]), HEAP + 0x2_0000);
    let records = [
        Record::CreateBrush { handle: 1, style: 0, color: 0xFF, hatch: 0 },
        Record::Value { kind: emr::SELECTOBJECT, value: 1 },
        Record::Rect { kind: emr::RECTANGLE, rect: [2, 2, 5, 5] },
    ];
    for rec in &records {
        put(&mut m, record, &rec.bytes());
        assert_eq!(gdi32(&ctx, &mut m, "PlayEnhMetaFileRecord", &[dc, table, record, 3]), 1);
    }
    // The brush made: in the table's second 8-byte slot, up there.
    let brush = m.read_u64_at(table + 8).unwrap();
    assert_ne!(brush, 0);
    assert_eq!(m.read_u64_at(table + 16), Some(0));
    assert_eq!(gdi32(&ctx, &mut m, "GetObjectType", &[brush]), 2);
    assert_eq!(gdi32(&ctx, &mut m, "GetPixel", &[dc, 3, 3]), 0xFF);
    assert_eq!(gdi32(&ctx, &mut m, "GetPixel", &[dc, 6, 6]), 0xFF_FFFF);
    low_half_untouched(&m);
}
