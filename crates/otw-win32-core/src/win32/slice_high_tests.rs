//! Functions whose arm hands the call's whole argument list to a handler
//! (`"GetLongPathNameW" => path_name_api(ctx, memory, name, args)`), of a
//! 64-bit program whose strings, structures and outs are above 4 GiB
//! (#2375). The handlers took an element of the list as the address, cut
//! to its low half, as FormatMessage did (#2302); neither
//! `high-pointer-guard.py` nor OTW_TRACE_HIGH saw the shape. Each is read
//! and written at its whole address, and nothing lands in the low 64 KiB
//! (the low halves of the addresses used here).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

/// The program's heap: its first block has a low half of 0.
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

fn low_half_untouched(m: &High, what: &str) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "{what}: written at the low halves: {written:x?}");
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect()
}

/// GetLongPathName and GetShortPathName, W and A (Node's `realpath`, its
/// paths in its heap): the path at an address whose low half is 0 was
/// taken for no path (ERROR_INVALID_PARAMETER), any other read at its low
/// half; the answer is the one the same path below 4 GiB gets, written
/// where the program said.
#[test]
fn the_path_name_functions_read_and_write_above_4_gib() {
    for name in ["GetLongPathNameW", "GetShortPathNameW", "GetLongPathNameA", "GetShortPathNameA"] {
        let text = if name.ends_with('W') { wide("C:\\") } else { b"C:\\\0".to_vec() };
        let units = |bytes: Vec<u8>| -> Vec<u8> { if name.ends_with('W') { bytes.chunks(2).take_while(|c| **c != [0u8, 0]).flatten().copied().collect() } else { bytes.into_iter().take_while(|&b| b != 0).collect() } };
        // Below 4 GiB (above the first 64 KiB).
        let (ctx, mut m) = x64();
        let (path, buffer) = (0x2_0000u64, 0x2_1000u64);
        m.write_bytes_at(path, &text).unwrap();
        m.write_bytes_at(buffer, &[0xAA; 64]).unwrap();
        let low = call(&ctx, &mut m, "KERNEL32.dll", name, &[path, buffer, 30]);
        let low_text = units(m.read_bytes_at(buffer, 64).unwrap());
        let low_error = ctx.shared.borrow().last_error;
        // Above it, the path where the low half is 0.
        let (ctx, mut m) = x64();
        let (path, buffer) = (HEAP, HEAP + 0x1000);
        m.write_bytes_at(path, &text).unwrap();
        m.write_bytes_at(buffer, &[0xAA; 64]).unwrap();
        let high = call(&ctx, &mut m, "KERNEL32.dll", name, &[path, buffer, 30]);
        assert_eq!((high, ctx.shared.borrow().last_error), (low, low_error), "{name}");
        assert_eq!(units(m.read_bytes_at(buffer, 64).unwrap()), low_text, "{name}");
        assert!(high != 0 || low_error != 87, "{name}: the path was read ({low_error})");
        low_half_untouched(&m, name);
    }
}

/// SystemParametersInfo's pvParam above 4 GiB: the work area, the
/// non-client metrics (cbSize read there), a DWORD of the table, the
/// caret's timeout, the hover time, the icon title's wrap and font and
/// the icon metrics, A and W.
#[test]
fn system_parameters_are_read_and_written_above_4_gib() {
    let (ctx, mut m) = x64();
    let data = HEAP + 0x100;
    for name in ["SystemParametersInfoA", "SystemParametersInfoW"] {
        // SPI_GETWORKAREA: a RECT with a right and a bottom.
        m.write_bytes_at(data, &[0xAA; 16]).unwrap();
        assert_eq!(call(&ctx, &mut m, "USER32.dll", name, &[0x30, 0, data, 0]), 1, "{name}");
        let rect: Vec<i32> = (0..4).map(|i| m.read_u32_at(data + 4 * i).unwrap() as i32).collect();
        assert!(rect[0] == 0 && rect[1] == 0 && rect[2] > 0 && rect[3] > 0, "{name}: {rect:?}");
        // The DWORDs: SPI_GETCARETWIDTH 1, SPI_GETCARETTIMEOUT 5000,
        // SPI_GETMOUSEHOVERTIME, SPI_GETWHEELSCROLLLINES 3,
        // SPI_GETFONTSMOOTHING 1, SPI_GETDRAGFULLWINDOWS,
        // SPI_GETICONTITLEWRAP.
        for (action, expected) in [(0x2006, Some(1)), (0x2022, Some(5000)), (0x66, None), (0x68, Some(3)), (0x4A, Some(1)), (0x26, None), (0x19, None)] {
            m.write_u32_at(data, 0xAAAA_AAAA).unwrap();
            assert_eq!(call(&ctx, &mut m, "USER32.dll", name, &[action, 0, data, 0]), 1, "{name} {action:#x}");
            let value = m.read_u32_at(data).unwrap();
            assert_ne!(value, 0xAAAA_AAAA, "{name} {action:#x}: written");
            if let Some(expected) = expected {
                assert_eq!(value, expected, "{name} {action:#x}");
            }
        }
    }
    // SPI_GETNONCLIENTMETRICS (A: 340 bytes) and SPI_GETICONMETRICS (A:
    // 76), each saying its size where it is.
    for (action, size) in [(0x29u64, 340u32), (0x2D, 76)] {
        m.write_bytes_at(data, &[0; 400]).unwrap();
        m.write_u32_at(data, size).unwrap();
        assert_eq!(call(&ctx, &mut m, "USER32.dll", "SystemParametersInfoA", &[action, u64::from(size), data, 0]), 1, "{action:#x}");
        assert_eq!(m.read_u32_at(data), Some(size), "{action:#x}");
        assert!(m.read_bytes_at(data + 4, size as usize - 4).unwrap().iter().any(|&b| b != 0), "{action:#x}: filled");
    }
    // SPI_SETCARETTIMEOUT keeps pvParam's value; the GET gives it back.
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "SystemParametersInfoA", &[0x2023, 0, 1234, 0]), 1);
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "SystemParametersInfoA", &[0x2022, 0, data, 0]), 1);
    assert_eq!(m.read_u32_at(data), Some(1234));
    low_half_untouched(&m, "SystemParametersInfo");
}

/// SHGetFileInfoW and A by name alone (SHGFI_USEFILEATTRIBUTES with
/// SHGFI_TYPENAME): the path read and the SHFILEINFO written above 4 GiB,
/// the path's block the one whose low half is 0 (taken for no path).
#[test]
fn shell_file_info_is_read_and_written_above_4_gib() {
    for (name, is_wide) in [("SHGetFileInfoW", true), ("SHGetFileInfoA", false)] {
        let (ctx, mut m) = x64();
        let (path, info) = (HEAP, HEAP + 0x1000);
        m.write_bytes_at(path, &if is_wide { wide("C:\\nothing\\notes.txt") } else { b"C:\\nothing\\notes.txt\0".to_vec() }).unwrap();
        m.write_bytes_at(info, &[0xAA; 700]).unwrap();
        assert_eq!(call(&ctx, &mut m, "SHELL32.dll", name, &[path, 0x80, info, 700, 0x410]), 1, "{name}");
        // hIcon 8 bytes, iIcon, dwAttributes, szDisplayName[260], szTypeName[80].
        assert_eq!(m.read_u64_at(info), Some(0), "{name}: no icon asked");
        let type_at = info + 16 + 260 * if is_wide { 2 } else { 1 };
        let kind = if is_wide { String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut m, type_at)) } else { String::from_utf8_lossy(&crate::win32::read_cstr_at(&mut m, type_at)).into_owned() };
        assert!(!kind.is_empty() && kind.is_ascii(), "{name}: the type's name, {kind:?}");
        low_half_untouched(&m, name);
    }
}

/// ExtCreatePen's LOGBRUSH and style entries above 4 GiB: a geometric
/// PS_USERSTYLE pen of two entries is made (read at their low halves the
/// entries were all 0, which Windows refuses), and GetObject gives the
/// entries back.
#[test]
fn ext_create_pen_reads_its_brush_and_entries_above_4_gib() {
    let (ctx, mut m) = x64();
    let (brush, entries, out) = (HEAP, HEAP + 0x100, HEAP + 0x200);
    // LOGBRUSH: BS_SOLID, a colour, lbHatch (8 bytes).
    m.write_bytes_at(brush, &[0; 16]).unwrap();
    m.write_u32_at(brush + 4, 0x0012_3456).unwrap();
    m.write_u32_at(entries, 4).unwrap();
    m.write_u32_at(entries + 4, 2).unwrap();
    // PS_GEOMETRIC | PS_USERSTYLE, width 3.
    let pen = call(&ctx, &mut m, "GDI32.dll", "ExtCreatePen", &[0x1_0007, 3, brush, 2, entries]);
    assert_ne!(pen, 0, "the pen is made (error {})", ctx.shared.borrow().last_error);
    // EXTLOGPEN: style, width, brush style, colour, hatch (8), count, entries.
    m.write_bytes_at(out, &[0xAA; 64]).unwrap();
    let size = call(&ctx, &mut m, "GDI32.dll", "GetObjectW", &[pen, 64, out]);
    assert!(size >= 32, "an EXTLOGPEN with two entries, {size}");
    assert_eq!((m.read_u32_at(out), m.read_u32_at(out + 4), m.read_u32_at(out + 12)), (Some(0x1_0007), Some(3), Some(0x0012_3456)));
    low_half_untouched(&m, "ExtCreatePen");
}

/// A share that answers for its volume alone.
struct Share;

impl crate::win32::netfs::Redirector for Share {
    fn add_connection(&self, _: &crate::win32::netfs::Caller, _: Option<char>, _: &str, _: Option<&str>, _: Option<&str>) -> Result<(), u32> {
        Err(50)
    }
    fn cancel_connection(&self, _: &str, _: bool) -> Result<(), u32> {
        Err(50)
    }
    fn connection_of(&self, _: char) -> Option<String> {
        None
    }
    fn connections(&self) -> Vec<(Option<char>, String)> {
        Vec::new()
    }
    fn info(&self, _: &crate::win32::netfs::Caller, _: &str) -> Result<crate::win32::netfs::Entry, u32> {
        Err(50)
    }
    fn list(&self, _: &crate::win32::netfs::Caller, _: &str) -> Result<Vec<crate::win32::netfs::Entry>, u32> {
        Err(50)
    }
    fn read(&self, _: &crate::win32::netfs::Caller, _: &str) -> Result<Vec<u8>, u32> {
        Err(50)
    }
    fn write(&self, _: &crate::win32::netfs::Caller, _: &str, _: &[u8]) -> Result<(), u32> {
        Err(50)
    }
    fn create_dir(&self, _: &crate::win32::netfs::Caller, _: &str) -> Result<(), u32> {
        Err(50)
    }
    fn remove(&self, _: &crate::win32::netfs::Caller, _: &str, _: bool) -> Result<(), u32> {
        Err(50)
    }
    fn rename(&self, _: &crate::win32::netfs::Caller, _: &str, _: &str, _: bool) -> Result<(), u32> {
        Err(50)
    }
    fn set_attributes(&self, _: &crate::win32::netfs::Caller, _: &str, _: u32) -> Result<(), u32> {
        Err(50)
    }
    fn volume(&self, _: &crate::win32::netfs::Caller, _: &str) -> Result<crate::win32::netfs::Volume, u32> {
        Ok(crate::win32::netfs::Volume { label: "DATA".into(), serial: 0x1234_ABCD, file_system: "NTFS".into(), flags: 0x3, max_component: 255, ..Default::default() })
    }
}

static SHARE: Share = Share;

/// GetVolumeInformationA of a share's root with every buffer and out
/// above 4 GiB (the label's block the one whose low half is 0, taken for
/// no buffer): the redirector's answer is written where the program said.
#[test]
fn a_shares_volume_information_is_written_above_4_gib() {
    let (ctx, mut m) = x64();
    let (label, root, serial, component, flags, system) = (HEAP, HEAP + 0x100, HEAP + 0x200, HEAP + 0x208, HEAP + 0x210, HEAP + 0x300);
    m.write_bytes_at(root, b"\\\\srv\\data\\\0").unwrap();
    m.write_bytes_at(label, &[0xAA; 32]).unwrap();
    m.write_bytes_at(serial, &[0xAA; 24]).unwrap();
    m.write_bytes_at(system, &[0xAA; 32]).unwrap();
    crate::win32::netfs::use_for_tests(Some(&SHARE));
    let answer = call(&ctx, &mut m, "KERNEL32.dll", "GetVolumeInformationA", &[root, label, 32, serial, component, flags, system, 32]);
    crate::win32::netfs::use_for_tests(None);
    assert_eq!(answer, 1);
    assert_eq!(crate::win32::read_cstr_at(&mut m, label), b"DATA");
    assert_eq!(crate::win32::read_cstr_at(&mut m, system), b"NTFS");
    assert_eq!((m.read_u32_at(serial), m.read_u32_at(component), m.read_u32_at(flags)), (Some(0x1234_ABCD), Some(255), Some(3)));
    // (Each a DWORD: what follows it stays.)
    assert_eq!(m.read_u32_at(serial + 4), Some(0xAAAA_AAAA));
    low_half_untouched(&m, "GetVolumeInformationA");
}

/// DlgDirSelectEx and DlgDirList with their buffer above 4 GiB: the A
/// form's is emptied when nothing is selected, the W form's path is made
/// capitals where it is (no folder in it: the current directory stays).
#[test]
fn the_dialog_directory_functions_use_their_buffer_above_4_gib() {
    let (ctx, mut m) = x64();
    let buffer = HEAP + 0x40;
    m.write_bytes_at(buffer, &[0xAA; 32]).unwrap();
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "DlgDirSelectExA", &[0, buffer, 16, 5]), 0);
    assert_eq!(m.read_bytes_at(buffer, 2), Some(vec![0, 0xAA]), "emptied where it is");
    m.write_bytes_at(buffer, &wide("*.nothing")).unwrap();
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "DlgDirListW", &[0, buffer, 0, 0, 0]), 1);
    assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut m, buffer)), "*.NOTHING");
    low_half_untouched(&m, "DlgDir");
}
