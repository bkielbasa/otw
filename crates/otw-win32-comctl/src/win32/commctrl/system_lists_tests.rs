//! SHELL32's SHGetImageList (#1850): Inno Setup 6's setup imports it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::{x64, x86, Sparse};

/// What Windows printed (`scripts/windows-oracle/shil1850.c`, x86; x64
/// printed the same).
const WINDOWS: &str = include_str!("../testdata/shil1850-windows.txt");

const IID_IIMAGELIST: [u8; 16] = [0x26, 0x59, 0xEB, 0x46, 0x2E, 0x58, 0x17, 0x40, 0x9F, 0xDF, 0xE8, 0x99, 0x8D, 0xAA, 0x09, 0x50];
const IID_IIMAGELIST2: [u8; 16] = [0x83, 0x9D, 0x2B, 0x19, 0xFC, 0x50, 0x7B, 0x45, 0x90, 0xA0, 0x2B, 0x82, 0xA8, 0xB5, 0xDA, 0xE1];
const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_ISTREAM: [u8; 16] = [0x0C, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IIDS: u32 = 0x200;
const FILEINFO: u32 = 0x1000;
const OUT: u32 = 0x300;
const SIZE: u32 = 0x310;

fn api(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    if memory.1 == 8 {
        let args = crate::kernel::syscall::Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
        let outcome = crate::win32::x64::call(ctx, memory, dll, &ImportName::ByName(name.into()), &args, 0);
        outcome.unwrap_or_else(|| panic!("{name} not handled")).value
    } else {
        crate::win32::nt6::testing::call32(ctx, memory, dll, name, args) as u32
    }
}

/// The probe's program, printing what it printed but the lists' image
/// counts (OTW's system image lists start empty).
fn probe((ctx, mut memory): (ApiContext, Sparse)) -> Vec<String> {
    let m = &mut memory;
    for (i, iid) in [IID_IIMAGELIST, IID_IIMAGELIST2, IID_IUNKNOWN, IID_ISTREAM].iter().enumerate() {
        let _ = m.write_bytes(IIDS + 16 * i as u32, iid);
    }
    let path: Vec<u8> = "C:\\\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes(0x180, &path);
    // SHGFI_SYSICONINDEX | SHGFI_LARGEICON, then | SHGFI_SMALLICON.
    let big = api(&ctx, m, "SHELL32.dll", "SHGetFileInfoW", &[0x180, 0, FILEINFO, 700, 0x4000]);
    let little = api(&ctx, m, "SHELL32.dll", "SHGetFileInfoW", &[0x180, 0, FILEINFO, 700, 0x4001]);
    let made = |h: u32| if h != 0 { "made" } else { "NULL" };
    let mut lines = vec![format!("SHGetFileInfo large {} small {}", made(big), made(little))];
    let get = |m: &mut Sparse, list: u32, iid: u32| {
        let _ = m.write_ptr(OUT, 0x5555);
        let hr = api(&ctx, m, "SHELL32.dll", "SHGetImageList", &[list, IIDS + 16 * iid, OUT]);
        let p = m.read_u32(OUT).unwrap_or(0);
        (hr, p, if p == 0x5555 { "untouched" } else if p != 0 { "set" } else { "NULL" })
    };
    for list in 0..=6u32 {
        let (hr, p, shown) = get(m, list, 0);
        let (mut cx, mut cy) = (-1, -1);
        if hr == 0 && p != 0 {
            api(&ctx, m, "COMCTL32.dll", "ImageList_GetIconSize", &[p, SIZE, SIZE + 4]);
            cx = m.read_u32(SIZE).unwrap() as i32;
            cy = m.read_u32(SIZE + 4).unwrap() as i32;
        }
        lines.push(format!(
            "SHGetImageList({list}, IImageList) -> hr={hr:08x} err=0 p={shown} large={} small={} icon={cx}x{cy}",
            u8::from(p == big),
            u8::from(p == little)
        ));
        let (hr, q, _) = get(m, list, 0);
        lines.push(format!("  again -> hr={hr:08x} same={}", u8::from(p == q)));
        for (iid, name) in [(1, "IImageList2"), (2, "IUnknown")] {
            let (hr, q, shown) = get(m, list, iid);
            lines.push(format!("  {name} -> hr={hr:08x} p={shown} same={}", u8::from(p == q)));
        }
        let (hr, _, shown) = get(m, list, 3);
        lines.push(format!("  IStream -> hr={hr:08x} p={shown}"));
    }
    lines
}

fn as_on_windows(made: (ApiContext, Sparse)) {
    let ours = probe(made);
    // (The lists' counts left out; and SHGetImageList(-1), which Windows
    // answers S_OK, is not served.)
    let windows: Vec<String> = WINDOWS
        .lines()
        .filter(|line| !line.starts_with("SHGetImageList(-1)") && !line.is_empty())
        .map(|line| line.split(" count>0=").next().unwrap().to_string())
        .collect();
    assert_eq!(ours, windows);
}

#[test]
fn the_system_image_lists_of_a_32_bit_program_are_as_on_windows() {
    as_on_windows(x86());
}

#[test]
fn the_system_image_lists_of_a_64_bit_program_are_as_on_windows() {
    as_on_windows(x64());
}

/// An empty path asked by attributes alone (#2057) grows both the small and
/// large system image lists by one (from 50 to 51) and reuses that slot on
/// repeat W and A asks.
#[test]
fn an_empty_path_by_attributes_grows_the_system_image_lists_once() {
    for (ctx, mut m) in [x86(), x64()] {
        let ptr = m.1;
        let _ = m.write_bytes(0x180, &[0, 0]);
        let small = api(&ctx, &mut m, "SHELL32.dll", "SHGetFileInfoW", &[0x180, 0, FILEINFO, 700, 0x4001]);
        let large = api(&ctx, &mut m, "SHELL32.dll", "SHGetFileInfoW", &[0x180, 0, FILEINFO, 700, 0x4000]);
        assert_eq!(api(&ctx, &mut m, "COMCTL32.dll", "ImageList_GetImageCount", &[small]), 50);
        assert_eq!(api(&ctx, &mut m, "COMCTL32.dll", "ImageList_GetImageCount", &[large]), 50);

        let _ = m.write_bytes(FILEINFO, &[0xCC; 700]);
        assert_eq!(api(&ctx, &mut m, "SHELL32.dll", "SHGetFileInfoW", &[0x180, 0x80, FILEINFO, 700, 0x0110]), 1);
        assert_eq!((m.read_u32(FILEINFO + ptr), m.read_u32(FILEINFO + ptr + 4)), (Some(50), Some(0)));
        assert_eq!(api(&ctx, &mut m, "COMCTL32.dll", "ImageList_GetImageCount", &[small]), 51);
        assert_eq!(api(&ctx, &mut m, "COMCTL32.dll", "ImageList_GetImageCount", &[large]), 51);

        let _ = m.write_bytes(FILEINFO, &[0xCC; 400]);
        assert_eq!(api(&ctx, &mut m, "SHELL32.dll", "SHGetFileInfoA", &[0x180, 0x80, FILEINFO, 352, 0x4011]), small);
        assert_eq!((m.read_u32(FILEINFO + ptr), m.read_u32(FILEINFO + ptr + 4)), (Some(50), Some(0)));
        assert_eq!(api(&ctx, &mut m, "COMCTL32.dll", "ImageList_GetImageCount", &[small]), 51);
        assert_eq!(api(&ctx, &mut m, "COMCTL32.dll", "ImageList_GetImageCount", &[large]), 51);
    }
}
