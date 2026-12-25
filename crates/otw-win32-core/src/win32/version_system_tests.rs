//! The version blocks of OTW's own system DLLs (#2046), replayed against
//! what Windows printed for `ver2046.c` (testdata/ver2046-windows.txt):
//! GetFileVersionInfoSizeW, GetFileVersionInfoW and VerQueryValueW of the
//! fixed file information, the translation and the eight usual strings.
//! OTW's version stands for Windows' (its build and the file's revision);
//! the probe's line of RtlGetVersion is not replayed. The kernel32 path
//! case is (Windows' 6.2 for a program with no manifest aside: OTW gives
//! the bare name's version).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::dispatch;
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/ver2046-windows.txt");
const NAME: u32 = 0x100;
const HANDLE: u32 = 0x80;
const BLOCK: u32 = 0x1000;
const PATH: u32 = 0x3000;
const OUT: u32 = 0x3200;
const LEN: u32 = 0x3300;

const STRINGS: [&str; 8] = ["CompanyName", "FileDescription", "FileVersion", "InternalName", "LegalCopyright", "OriginalFilename", "ProductName", "ProductVersion"];

fn wide(m: &mut Sparse, at: u32, text: &str) {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes(at, &units).unwrap();
}

/// VerQueryValueW of `path`: the value's address and length, if found.
fn query(ctx: &ApiContext, m: &mut Sparse, path: &str) -> Option<(u32, u32)> {
    wide(m, PATH, path);
    m.write_bytes(OUT, &[0; 8]).unwrap();
    let found = dispatch(ctx, m, "VerQueryValueW", &[BLOCK, PATH, OUT, LEN]).unwrap().value;
    (found != 0).then(|| (m.read_u32(OUT).unwrap(), m.read_u32(LEN).unwrap()))
}

/// The probe's `one`: its lines.
fn one(ctx: &ApiContext, m: &mut Sparse, label: &str, name: &str) -> Vec<String> {
    wide(m, NAME, name);
    m.write_u32(HANDLE, 0).unwrap();
    ctx.shared.borrow_mut().last_error = 0;
    let size = dispatch(ctx, m, "GetFileVersionInfoSizeW", &[NAME, HANDLE]).unwrap().value;
    let error = ctx.shared.borrow().last_error;
    let mut out = vec![format!("{label} size={} err={error} handle={}", if size != 0 { "nonzero" } else { "0" }, m.read_u32(HANDLE).unwrap())];
    if size == 0 {
        return out;
    }
    ctx.shared.borrow_mut().last_error = 0;
    let got = dispatch(ctx, m, "GetFileVersionInfoW", &[NAME, 0, size, BLOCK]).unwrap().value;
    out.push(format!("{label} get={got} err={}", ctx.shared.borrow().last_error));
    let (at, length) = query(ctx, m, "\\").expect("the fixed file information");
    let words: Vec<u32> = (0..13).map(|i| m.read_u32(at + 4 * i).unwrap()).collect();
    let version = |ms: u32, ls: u32| format!("{}.{}.{}.{}", ms >> 16, ms & 0xFFFF, ls >> 16, ls & 0xFFFF);
    out.push(format!(
        "{label} fixed length={length} sig=0x{:x} struc=0x{:x} file={} product={} mask=0x{:x} flags=0x{:x} os=0x{:x} type={} subtype={} date=0x{:x}:0x{:x}",
        words[0], words[1], version(words[2], words[3]), version(words[4], words[5]), words[6], words[7], words[8], words[9], words[10], words[11], words[12]
    ));
    let (at, length) = query(ctx, m, "\\VarFileInfo\\Translation").expect("a translation");
    for i in 0..length / 4 {
        let (language, code_page) = (m.read_u32(at + 4 * i).unwrap() & 0xFFFF, m.read_u32(at + 4 * i).unwrap() >> 16);
        let mut line = format!("{label} translation {language:04x}{code_page:04x} has=");
        for key in STRINGS {
            if query(ctx, m, &format!("\\StringFileInfo\\{language:04x}{code_page:04x}\\{key}")).is_some() {
                line += &format!("{key},");
            }
        }
        out.push(line);
    }
    out
}

#[test]
fn the_system_dlls_have_version_blocks_laid_out_as_windows_ones() {
    for (ctx, mut m) in [x64(), x86()] {
        ctx.shared.borrow_mut().needs_nt = true;
        let os = crate::win32::unicode::os_version(&ctx);
        let ours_version = format!("{}.{}.{}.0", os.major, os.minor, os.build);
        let windows: Vec<String> = WINDOWS
            .lines()
            .filter(|l| !l.starts_with("os "))
            .map(|l| l.replace("6.2.26100.34029", "10.0.26100.34029").replace("10.0.26100.34029", &ours_version))
            .collect();
        let mut out = Vec::new();
        for (label, name) in [
            ("kernel32", "kernel32.dll"),
            ("kernelbase", "kernelbase.dll"),
            ("ntdll", "ntdll.dll"),
            ("user32", "user32.dll"),
            ("kernel32-path", "C:\\Windows\\System32\\kernel32.dll"),
            ("missing", "nosuch2046.dll"),
        ] {
            out.extend(one(&ctx, &mut m, label, name));
        }
        assert_eq!(out, windows, "ptr={}", m.ptr_size());
        // The strings: OTW's, the version its own.
        let (at, length) = query(&ctx, &mut m, "\\StringFileInfo\\040904b0\\FileVersion").unwrap();
        let units: Vec<u16> = (0..length).map(|i| u16::from_le_bytes(m.read_bytes(at + 2 * i, 2).unwrap().try_into().unwrap())).take_while(|&u| u != 0).collect();
        assert_eq!(String::from_utf16_lossy(&units), ours_version);
    }
}

/// A 64-bit call's arguments whole: the name, the handle, the block, the
/// value's pointer and its length all above 4 GiB with a low half that
/// is some other memory (VS Code's names are in Chromium's heap there,
/// #2046), through the Ex forms too.
#[test]
fn a_64_bit_program_s_names_and_blocks_above_4_gib_are_taken_whole() {
    use crate::win32::nt6::testing::High;
    use crate::win32::GuestMemoryAt;
    const TOP: u64 = 0xC5C_0000_0000;
    let (name, handle, block, path, out, len) = (TOP + 0x200_E7A0, TOP + 0x80, TOP + 0x1_0000, TOP + 0x3000, TOP + 0x3200, TOP + 0x3300);
    let (ctx, _) = x64();
    ctx.shared.borrow_mut().needs_nt = true;
    let mut m = High::new();
    let wide = |m: &mut High, at: u64, text: &str| m.write_bytes_at(at, &text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>()).unwrap();
    wide(&mut m, name, "kernel32.dll");
    // (The low halves name nothing.)
    m.write_bytes(name as u32, &[0, 0]).unwrap();
    m.write_u32_at(handle, 7).unwrap();
    let call = |m: &mut High, fname: &str, args: &[u64]| {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        crate::win32::x64::with_whole(&ctx, args, || dispatch(&ctx, m, fname, &narrow)).unwrap().value
    };
    let size = call(&mut m, "GetFileVersionInfoSizeW", &[name, handle]);
    assert_ne!(size, 0);
    assert_eq!(m.read_u32_at(handle), Some(0));
    assert_eq!(call(&mut m, "GetFileVersionInfoSizeExW", &[2, name, handle]), size);
    assert_eq!(call(&mut m, "GetFileVersionInfoExW", &[2, name, 0, u64::from(size), block]), 1);
    assert_eq!(m.read_u32_at(block).map(|w| w & 0xFFFF), Some(size));
    wide(&mut m, path, "\\");
    assert_eq!(call(&mut m, "VerQueryValueW", &[block, path, out, len]), 1);
    let at = m.read_ptr_at(out).unwrap();
    assert!(at > block && at < block + u64::from(size), "{at:#x}");
    assert_eq!(m.read_u32_at(len), Some(52));
    assert_eq!(m.read_u32_at(at), Some(0xFEEF_04BD));
}
