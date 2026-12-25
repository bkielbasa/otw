//! `modern`'s KERNEL32, NTDLL, ADVAPI32, USER32, DWM and SHLWAPI calls of a
//! 64-bit program whose strings, structures and outs are above 4 GiB
//! (#2080): read and written at their whole addresses, a pointer given
//! back whole, and nothing written in the low 64 KiB.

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

/// KERNEL32's, NTDLL's and ADVAPI32's: the computer's name and its size,
/// the product type, the session, the WOW64 folder in both forms, two
/// strings compared (each at an address whose low half is 0, which was
/// NULL), a locale's name, the redirector's old value, the version, UAC,
/// an SDDL string's descriptor and its size, and a PE header's address
/// given back whole.
#[test]
fn kernel_ntdll_and_advapi_strings_and_outs_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    let k32 = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| call(ctx, m, "KERNEL32.dll", name, args);
    let (buffer, size) = (HEAP + 0x100, HEAP + 0x80);
    m.write_u32_at(size, 64).unwrap();
    assert_eq!(k32(&ctx, &mut m, "GetComputerNameW", &[buffer, size]), 1);
    assert_eq!((text(&mut m, buffer), m.read_u32_at(size)), (crate::win32::security::token::COMPUTER.to_owned(), Some(3)));
    let product = HEAP + 0x84;
    assert_eq!(k32(&ctx, &mut m, "GetProductInfo", &[10, 0, 0, 0, product]), 1);
    assert_eq!(m.read_u32_at(product), Some(0x30));
    let session = HEAP + 0x88;
    assert_eq!(k32(&ctx, &mut m, "ProcessIdToSessionId", &[4, session]), 1);
    assert_eq!(m.read_u32_at(session), Some(1));
    let folder = HEAP + 0x200;
    let length = k32(&ctx, &mut m, "GetSystemWow64DirectoryW", &[folder, 260]);
    assert_eq!(text(&mut m, folder), crate::win32::crt::SYSWOW64);
    assert_eq!(length as usize, crate::win32::crt::SYSWOW64.len());
    let ansi = HEAP + 0x400;
    k32(&ctx, &mut m, "GetSystemWow64DirectoryA", &[ansi, 260]);
    assert_eq!(crate::win32::read_cstr_at(&mut m, ansi), crate::win32::crt::SYSWOW64.as_bytes());
    // "abc" and "ABD" without case: less.
    let (a, b) = (put(&mut m, HEAP + 0x1_0000, "abc"), put(&mut m, HEAP + 0x2_0000, "ABD"));
    assert_eq!(k32(&ctx, &mut m, "CompareStringOrdinal", &[a, 0xFFFF_FFFF, b, 0xFFFF_FFFF, 1]), 1);
    assert_eq!(k32(&ctx, &mut m, "CompareStringOrdinal", &[a, 3, a, 3, 0]), 2);
    // LOCALE_SENGLANGUAGE of en-US.
    let language = HEAP + 0x600;
    assert_eq!(k32(&ctx, &mut m, "GetLocaleInfoW", &[0x409, 0x1001, language, 85]), 8);
    assert_eq!(text(&mut m, language), "English");
    let old = HEAP + 0x90;
    m.write_u64_at(old, u64::MAX).unwrap();
    assert_eq!(k32(&ctx, &mut m, "Wow64DisableWow64FsRedirection", &[old]), 1);
    assert_eq!(m.read_u64_at(old), Some(0));
    // RTL_OSVERSIONINFOW: its size first.
    let version = HEAP + 0x800;
    m.write_u32_at(version, 276).unwrap();
    assert_eq!(call(&ctx, &mut m, "ntdll.dll", "RtlGetVersion", &[version]), 0);
    assert_eq!(m.read_u32_at(version + 4), Some(crate::win32::unicode::os_version(&ctx).major));
    let enabled = HEAP + 0x98;
    assert_eq!(call(&ctx, &mut m, "KERNEL32.dll", "CheckElevationEnabled", &[enabled]), 0);
    assert_eq!(m.read_u32_at(enabled), Some(1));
    // A descriptor with an empty DACL: its pointer and size whole.
    let (sddl, descriptor, length) = (put(&mut m, HEAP + 0xA00, "D:"), HEAP + 0xA40, HEAP + 0xA48);
    m.write_u64_at(descriptor, u64::MAX).unwrap();
    let advapi = "ADVAPI32.dll";
    assert_eq!(call(&ctx, &mut m, advapi, "ConvertStringSecurityDescriptorToSecurityDescriptorW", &[sddl, 1, descriptor, length]), 1);
    let block = m.read_u64_at(descriptor).unwrap();
    assert!(block != 0 && block < 0x1_0000_0000, "a block of OTW's heap, written whole: {block:#x}");
    assert!(m.read_u32_at(length).unwrap() >= 20);
    // ImageNtHeader of an image at 0x8_4000_0000: e_lfanew 0x80.
    let base = HEAP + 0x4000_0000;
    m.write_u32_at(base + 0x3C, 0x80).unwrap();
    assert_eq!(call(&ctx, &mut m, "dbghelp.dll", "ImageNtHeader", &[base]), base + 0x80);
    low_half_untouched(&m);
}

/// USER32's, DWM's and SHLWAPI's: a window's layering outs, the
/// colorization colour, composition, a service's NULL out, and the Path
/// helpers, each reading and writing its path up there.
#[test]
fn user_dwm_and_path_calls_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    // No layering: no key, opaque, no flags (the alpha a BYTE).
    let (key, alpha, flags) = (HEAP, HEAP + 8, HEAP + 16);
    m.write_bytes_at(HEAP, &[0xAA; 24]).unwrap();
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "GetLayeredWindowAttributes", &[0x1234, key, alpha, flags]), 1);
    assert_eq!((m.read_u32_at(key), m.read_bytes_at(alpha, 2), m.read_u32_at(flags)), (Some(0), Some(vec![255, 0xAA]), Some(0)));
    let (colour, opaque) = (HEAP + 0x20, HEAP + 0x24);
    assert_eq!(call(&ctx, &mut m, "dwmapi.dll", "DwmGetColorizationColor", &[colour, opaque]), 0);
    assert_eq!((m.read_u32_at(colour), m.read_u32_at(opaque)), (Some(crate::win32::theme::colorization_color()), Some(1)));
    let composed = HEAP + 0x28;
    assert_eq!(call(&ctx, &mut m, "dwmapi.dll", "DwmIsCompositionEnabled", &[composed]), 0);
    assert_eq!(m.read_u32_at(composed), Some(1));
    let service = HEAP + 0x30;
    m.write_u64_at(service, u64::MAX).unwrap();
    call(&ctx, &mut m, "SHLWAPI.dll", "IUnknown_QueryService", &[0, HEAP + 0x40, HEAP + 0x50, service]);
    assert_eq!(m.read_u64_at(service), Some(0));
    // ColorRGBToHLS of pure red: hue 0, luminance and saturation 120, 240.
    let (h, l, s) = (HEAP + 0x60, HEAP + 0x62, HEAP + 0x64);
    call(&ctx, &mut m, "SHLWAPI.dll", "ColorRGBToHLS", &[0xFF, h, l, s]);
    assert_eq!((m.read_bytes_at(h, 2), m.read_bytes_at(l, 2), m.read_bytes_at(s, 2)), (Some(vec![0, 0]), Some(vec![120, 0]), Some(vec![240, 0])));
    let shlwapi = |ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]| call(ctx, m, "SHLWAPI.dll", name, args);
    // Each path at an address whose low half is 0.
    let path = |m: &mut High, text: &str| put(m, HEAP + 0x1_0000, text);
    let p = path(&mut m, "C:\\dir\\name.txt");
    assert_eq!(shlwapi(&ctx, &mut m, "PathIsRelativeW", &[p]), 0);
    assert_eq!(shlwapi(&ctx, &mut m, "PathGetDriveNumberW", &[p]), 2);
    assert_eq!(shlwapi(&ctx, &mut m, "PathIsRootW", &[p]), 0);
    let root = path(&mut m, "C:\\");
    assert_eq!(shlwapi(&ctx, &mut m, "PathIsRootW", &[root]), 1);
    let p = path(&mut m, "C:\\dir\\name.txt");
    shlwapi(&ctx, &mut m, "PathRemoveExtensionW", &[p]);
    assert_eq!(text(&mut m, p), "C:\\dir\\name");
    shlwapi(&ctx, &mut m, "PathStripPathW", &[p]);
    assert_eq!(text(&mut m, p), "name");
    let spec = put(&mut m, HEAP + 0x2_0000, "*.txt;*.doc");
    let p = path(&mut m, "notes.DOC");
    assert_eq!(shlwapi(&ctx, &mut m, "PathMatchSpecW", &[p, spec]), 1);
    let (out, p) = (HEAP + 0x3_0000, path(&mut m, "C:\\a\\.\\b\\..\\c"));
    assert_eq!(shlwapi(&ctx, &mut m, "PathCanonicalizeW", &[out, p]), 1);
    assert_eq!(text(&mut m, out), "C:\\a\\c");
    assert_eq!(shlwapi(&ctx, &mut m, "PathCompactPathExW", &[out, p, 260, 0]), 1);
    assert_eq!(text(&mut m, out), "C:\\a\\.\\b\\..\\c");
    low_half_untouched(&m);
}

/// The calls whose pointer went on, cut, to a helper (#2084): a scroll
/// bar's SCROLLBARINFO (the same as at a low address), SendInput's INPUTs
/// at an address whose low half is 0 (which was NULL: 0 typed), the drop
/// point's POINT, and GetStartupInfoW's and A's STARTUPINFO at its x64
/// offsets (cb 104, dwFlags at 60, wShowWindow at 64).
#[test]
fn calls_handing_their_pointers_to_helpers_take_them_whole() {
    let (ctx, mut m) = x64();
    let style = crate::win32::user::WS_CHILD | crate::win32::user::WS_HSCROLL | crate::win32::user::WS_VSCROLL;
    let window = crate::win32::GuestWindow { hwnd: 0x10, class: "MirrorCtl".into(), x: 10, y: 40, width: 150, height: 100, style, scroll: [(0, 100, 0, 10); 2], ..Default::default() };
    ctx.shared.borrow_mut().gui.windows.push(window);
    const OBJID_HSCROLL: u64 = 0xFFFF_FFFA;
    let (high, low) = (HEAP + 0x100, 0x2_0000u64);
    for at in [high, low] {
        m.write_u32_at(at, 60).unwrap();
        assert_eq!(call(&ctx, &mut m, "USER32.dll", "GetScrollBarInfo", &[0x10, OBJID_HSCROLL, at]), 1);
    }
    let (high_info, low_info) = (m.read_bytes_at(high, 60).unwrap(), m.read_bytes_at(low, 60).unwrap());
    assert_eq!(high_info, low_info);
    let word = |i: usize| i32::from_le_bytes(high_info[4 + 4 * i..8 + 4 * i].try_into().unwrap());
    assert!(word(2) > word(0) && word(3) > word(1), "a bar's rectangle: {high_info:?}");
    // Two INPUT_KEYBOARDs of 40 bytes, at HEAP itself.
    let mut inputs = vec![0u8; 80];
    for (i, flags) in [(0usize, 0u32), (1, 2)] {
        inputs[40 * i..40 * i + 4].copy_from_slice(&1u32.to_le_bytes());
        inputs[40 * i + 8..40 * i + 10].copy_from_slice(&0x41u16.to_le_bytes());
        inputs[40 * i + 12..40 * i + 16].copy_from_slice(&flags.to_le_bytes());
    }
    m.write_bytes_at(HEAP, &inputs).unwrap();
    assert_eq!(call(&ctx, &mut m, "USER32.dll", "SendInput", &[2, HEAP, 40]), 2);
    assert_eq!(ctx.shared.borrow().last_error, 0);
    // A drop at (5, 7) in the client area.
    let block = crate::win32::clipboard::dropfiles(&["C:\\a.txt"], (5, 7), true);
    let drop = ctx.shared.borrow_mut().heap.alloc(block.len() as u32).unwrap();
    m.write_bytes(drop, &block).unwrap();
    let point = HEAP + 0x200;
    assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "DragQueryPoint", &[u64::from(drop), point]), 1);
    assert_eq!(m.read_bytes_at(point, 8), Some(vec![5, 0, 0, 0, 7, 0, 0, 0]));
    // Started with SW_SHOWMINIMIZED.
    ctx.shared.borrow_mut().startup_show = Some(2);
    for (name, at) in [("GetStartupInfoW", HEAP + 0x300), ("GetStartupInfoA", HEAP + 0x400)] {
        m.write_bytes_at(at, &[0xEE; 104]).unwrap();
        call(&ctx, &mut m, "KERNEL32.dll", name, &[at]);
        assert_eq!(m.read_u32_at(at), Some(104), "{name}'s cb");
        assert_eq!(m.read_u32_at(at + 60), Some(crate::win32::sync::STARTF_USESHOWWINDOW), "{name}'s dwFlags");
        assert_eq!(m.read_bytes_at(at + 64, 2), Some(vec![2, 0]), "{name}'s wShowWindow");
    }
    low_half_untouched(&m);
}

/// UpdateLayeredWindowIndirect's UPDATELAYEREDWINDOWINFO of a 64-bit
/// program: its pointers 8 bytes wide, crKey at 48 and dwFlags at 64,
/// each read whole.
#[test]
fn a_64_bit_update_layered_window_info_has_its_pointers_whole() {
    let mut info = vec![0u8; 80];
    info[..4].copy_from_slice(&80u32.to_le_bytes());
    for (at, value) in [(16, HEAP + 0x10), (24, HEAP + 0x20), (40, HEAP + 0x30), (56, HEAP + 0x40)] {
        info[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    info[32..36].copy_from_slice(&0x5_0000u32.to_le_bytes());
    info[48..52].copy_from_slice(&0x00FF_00FFu32.to_le_bytes());
    info[64..68].copy_from_slice(&2u32.to_le_bytes());
    let layered = super::Layered::from_info(7, &info, true).unwrap();
    let whole = super::Layered {
        window: 7,
        position: HEAP + 0x10,
        size: HEAP + 0x20,
        source: 0x5_0000,
        source_point: HEAP + 0x30,
        key: 0x00FF_00FF,
        blend: HEAP + 0x40,
        flags: 2,
    };
    assert_eq!(layered, whole);
}
