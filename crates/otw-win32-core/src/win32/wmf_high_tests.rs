//! The Windows metafile calls take a 64-bit program's pointers whole
//! (#2028): metafile bits, buffers, file names, records, handle tables
//! and METAFILEPICTs above 4 GiB (the 64-bit MSYS2 runtime's heap at
//! 0x8_0000_0000, whose low half is 0) are read and written there, and
//! EnumMetaFile hands its callback the program's data whole.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::meta;
use super::tests::metafile;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const CALLBACK: u64 = 0x40_1000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn gdi(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "GDI32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    m.write_bytes_at(at, bytes).unwrap();
    at
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// A metafile of a SETBKMODE record (and its EOF).
fn small() -> Vec<u8> {
    metafile(&[(meta::SETBKMODE, vec![1])], 1)
}

#[test]
fn metafile_bits_go_in_and_out_above_4_gib() {
    let (ctx, mut m) = x64();
    let bits = small();
    // SetMetaFileBitsEx (size, bits) at the heap's start.
    put(&mut m, HEAP, &bits);
    let handle = gdi(&ctx, &mut m, "SetMetaFileBitsEx", &[bits.len() as u64, HEAP]);
    assert_ne!(handle, 0, "the bits read where they are");
    // GetMetaFileBitsEx (metafile, size, buffer): a buffer whose low half
    // is 0 is no NULL (which answers the size).
    let out = HEAP + 0x1_0000_0000;
    assert_eq!(gdi(&ctx, &mut m, "GetMetaFileBitsEx", &[handle, 0x100, out]) as usize, bits.len());
    assert_eq!(m.read_bytes_at(out, bits.len()).unwrap(), bits);
    // SetWinMetaFileBits (size, bits, reference DC, METAFILEPICT { mm,
    // xExt, yExt, hMF }) and GetWinMetaFileBits (EMF, size, buffer, map
    // mode, reference DC).
    let picture = put(&mut m, HEAP + 0x2_0000_0000, &[8, 0, 0, 0, 100, 0, 0, 0, 100, 0, 0, 0]);
    let emf = gdi(&ctx, &mut m, "SetWinMetaFileBits", &[bits.len() as u64, HEAP, 0, picture]);
    assert_ne!(emf, 0);
    let size = gdi(&ctx, &mut m, "GetWinMetaFileBits", &[emf, 0, 0, 8, 0]);
    assert!(size as usize >= 18, "{size}");
    let wmf = HEAP + 0x3_0000_0000;
    assert_eq!(gdi(&ctx, &mut m, "GetWinMetaFileBits", &[emf, size, wmf, 8, 0]), size);
    assert_eq!(m.read_bytes_at(wmf, 2).unwrap(), [1, 0], "a metafile in memory");
    low_half_untouched(&m);
}

#[test]
fn metafiles_are_made_copied_and_read_from_files_named_above_4_gib() {
    let (ctx, mut m) = x64();
    let root = crate::win32::crt::TestDir::drive("wmf2028").kept();
    // CreateMetaFileA (file name): a metafile DC writing the file.
    let made = put(&mut m, HEAP, b"C:\\made.wmf\0");
    let dc = gdi(&ctx, &mut m, "CreateMetaFileA", &[made]);
    assert_ne!(dc, 0);
    let handle = gdi(&ctx, &mut m, "CloseMetaFile", &[dc]);
    assert_ne!(handle, 0);
    // CopyMetaFileW (metafile, file name) writes the copy there.
    let copy: Vec<u8> = "C:\\copy.wmf".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let copy = put(&mut m, HEAP + 0x1_0000_0000, &copy);
    assert_ne!(gdi(&ctx, &mut m, "CopyMetaFileW", &[handle, copy]), 0);
    assert!(root.join("copy.wmf").exists(), "the copy's file");
    let copy_a = put(&mut m, HEAP + 0x2_0000_0000, b"C:\\copy_a.wmf\0");
    assert_ne!(gdi(&ctx, &mut m, "CopyMetaFileA", &[handle, copy_a]), 0);
    assert!(root.join("copy_a.wmf").exists());
    // GetMetaFileA and W read a .wmf file by a name above 4 GiB.
    std::fs::write(root.join("small.wmf"), small()).unwrap();
    let small_a = put(&mut m, HEAP + 0x3_0000_0000, b"C:\\small.wmf\0");
    assert_ne!(gdi(&ctx, &mut m, "GetMetaFileA", &[small_a]), 0);
    let small_w: Vec<u8> = "C:\\small.wmf".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let small_w = put(&mut m, HEAP + 0x4_0000_0000, &small_w);
    assert_ne!(gdi(&ctx, &mut m, "GetMetaFileW", &[small_w]), 0);
    let made_w: Vec<u8> = "C:\\made_w.wmf".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let made_w = put(&mut m, HEAP + 0x5_0000_0000, &made_w);
    let dc = gdi(&ctx, &mut m, "CreateMetaFileW", &[made_w]);
    assert_ne!(dc, 0);
    assert_ne!(gdi(&ctx, &mut m, "CloseMetaFile", &[dc]), 0);
    low_half_untouched(&m);
}

#[test]
fn records_play_into_handle_tables_above_4_gib_and_enumerations_get_their_data_whole() {
    let (ctx, mut m) = x64();
    let dc = gdi(&ctx, &mut m, "CreateCompatibleDC", &[0]);
    // PlayMetaFileRecord (DC, HANDLETABLE, record, handles): a
    // CREATEPENINDIRECT record above 4 GiB puts its pen in the table's
    // first slot (8 bytes in a 64-bit program), up there too.
    let table = put(&mut m, HEAP + 0x1_0000_0000, &[0; 8]);
    let mut record = 8u32.to_le_bytes().to_vec();
    record.extend_from_slice(&meta::CREATEPENINDIRECT.to_le_bytes());
    for word in [0u16, 1, 0, 0xFF, 0] {
        record.extend_from_slice(&word.to_le_bytes());
    }
    let record = put(&mut m, HEAP, &record);
    assert_eq!(gdi(&ctx, &mut m, "PlayMetaFileRecord", &[dc, table, record, 1]), 1);
    let pen = m.read_u64_at(table).unwrap();
    assert_ne!(pen, 0, "the pen in the table");
    assert_eq!(gdi(&ctx, &mut m, "GetObjectType", &[pen]), 1, "OBJ_PEN");
    // EnumMetaFile (DC, metafile, MFENUMPROC, data): the data, an LPARAM
    // above 4 GiB, reaches the callback whole.
    let bits = small();
    put(&mut m, HEAP + 0x100, &bits);
    let handle = gdi(&ctx, &mut m, "SetMetaFileBitsEx", &[bits.len() as u64, HEAP + 0x100]);
    m.take_calls();
    m.low.result = 1;
    assert_eq!(gdi(&ctx, &mut m, "EnumMetaFile", &[dc, handle, CALLBACK, HEAP + 0x77]), 1);
    let calls: Vec<Vec<u64>> = m.take_calls().into_iter().filter(|(at, _)| *at == CALLBACK).map(|(_, args)| args).collect();
    assert!(!calls.is_empty(), "the callback was called");
    assert!(calls.iter().all(|args| args[4] == HEAP + 0x77), "{calls:x?}");
}
