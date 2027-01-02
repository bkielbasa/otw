//! Tests of mapping modes, bitmaps as GetObject and GetBitmapBits give them, the printer's DC and the display's depth.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{Reads, WHITE, blend, colour_dc, gdi, mono, row, section_dc, setup, words};

#[test]
fn anisotropic_mapping_scales() {
    let attrs = DcAttrs {
        map_mode: 8,
        window_ext: (100, 100),
        viewport_ext: (200, 50),
        ..DcAttrs::default()
    };
    assert_eq!(attrs.lp_to_dp(10, 10), (20, 5));
    assert_eq!(attrs.dp_to_lp(20, 5), (10, 10));
}

#[test]
fn a_logical_point_maps_to_the_nearest_pixel() {
    // A 32 x 24 window on a 1-pixel viewport (a metafile's own window
    // played onto an MM_TEXT DC): Windows puts (16, 20) at pixel
    // (1, 1), a half and five sixths rounded, where cutting the
    // fraction off gave (0, 0) and lost the line drawn there (#658,
    // section 5 of testdata/clip658-windows.txt).
    let attrs = DcAttrs { map_mode: 8, window_ext: (32, 24), viewport_ext: (1, 1), ..DcAttrs::default() };
    assert_eq!(attrs.lp_to_dp(0, 20), (0, 1));
    assert_eq!(attrs.lp_to_dp(16, 20), (1, 1));
    assert_eq!(attrs.lp_to_dp(15, 11), (0, 0));
    // A half rounds up, negative ones too; a flipped axis the same.
    assert_eq!((scale_round(1, 1, 2), scale_round(-1, 1, 2), scale_round(-3, 1, 2)), (1, 0, -1));
    assert_eq!((scale_round(1, -1, 2), scale_round(1, 1, -2), scale_round(5, 3, 4)), (0, 0, 4));
}

/// In a 64-bit process BITMAP's bmBits is 8 bytes at offset 24
/// (BITMAP is 32 bytes), and DIBSECTION is 104.
#[test]
fn get_object_lays_a_bitmap_out_for_a_64_bit_process() {
    let ctx = ApiContext::default();
    let mut memory = Reads(crate::win32::nt6::testing::Sparse::new(8), 0);
    let (_, bits) = section_dc(&ctx, &mut memory, 2, &[0, 0], 0x1000);
    let section = ctx.shared.borrow().gdi.objects.iter().find_map(|(handle, object)| matches!(object, GdiObject::Bitmap(Bitmap { dib: Some(_), .. })).then_some(*handle)).unwrap();
    assert_eq!(gdi(&ctx, &mut memory, "GetObjectA", &[section, 0, 0]), 32, "a BITMAP without room for more");
    assert_eq!(gdi(&ctx, &mut memory, "GetObjectA", &[section, 200, 0x3000]), 104);
    assert_eq!(memory.read_bytes(0x3000 + 18, 2).unwrap(), [32, 0], "bmBitsPixel");
    assert_eq!(memory.read_bytes(0x3000 + 24, 8).unwrap(), (bits as u64).to_le_bytes(), "bmBits");
    assert_eq!(words(&mut memory, 0x3000 + 32, 2), [40, 2], "the BITMAPINFOHEADER after it");
}

#[test]
fn bitmap_bits_of_24_bit_and_monochrome_bitmaps_are_rows_of_16_bit_words() {
    let (ctx, mut memory) = setup();
    let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let colour = gdi(&ctx, &mut memory, "CreateBitmap", &[1, 2, 1, 24, 0]);
    gdi(&ctx, &mut memory, "SelectObject", &[dc, colour]);
    gdi(&ctx, &mut memory, "SetPixelV", &[dc, 0, 1, 0x0033_2211]);
    // 3 bytes a row, padded to 4.
    assert_eq!(gdi(&ctx, &mut memory, "GetBitmapBits", &[colour, 0, 0]), 8);
    assert_eq!(gdi(&ctx, &mut memory, "GetBitmapBits", &[colour, 8, 0x1000]), 8);
    assert_eq!(memory.read_bytes(0x1000, 8).unwrap(), [0, 0, 0, 0, 0x33, 0x22, 0x11, 0]);
    // 18 pixels of 1 bit: 3 bytes, padded to 4.
    let mask = mono(&ctx, &mut memory, &["100000000000000001"]);
    assert_eq!(gdi(&ctx, &mut memory, "GetBitmapBits", &[mask, u32::MAX, 0x2000]), 4);
    assert_eq!(memory.read_bytes(0x2000, 4).unwrap(), [0x80, 0x00, 0x40, 0x00]);
    assert_eq!(gdi(&ctx, &mut memory, "SetBitmapBits", &[mask, 0, 0]), 0, "no bits");
    assert_eq!(gdi(&ctx, &mut memory, "GetBitmapBits", &[0x1234, 4, 0x2000]), 0, "not a bitmap");
}

/// #644: CreateDC of the printer, "OTW PDF", with a DEVMODEW for
/// landscape: GetDeviceCaps answers for that page at 300 dpi
/// (DT_RASPRINTER, its size in mm and dots, no unprintable edge);
/// without a DEVMODE (CreateDCA, CreateICA) A4 portrait; another
/// printer is none. DeleteDC forgets the page.
#[test]
fn the_printers_dc_answers_for_its_page() {
    let (ctx, mut memory) = setup();
    memory.write_bytes(0x100, b"WINSPOOL\0");
    memory.write_bytes(0x200, b"OTW PDF\0");
    // A DEVMODEW, as CreateDCW passes it on: told apart by its size.
    printer::write_devmode(&mut memory, 0x400, true, printer::Page { paper: printer::DMPAPER_A4, landscape: true });
    let dc = gdi(&ctx, &mut memory, "CreateDCA", &[0x100, 0x200, 0, 0x400]);
    assert_ne!(dc, 0);
    let caps = |memory: &mut Reads, dc: u32, index: u32| gdi(&ctx, memory, "GetDeviceCaps", &[dc, index]) as i32;
    assert_eq!((caps(&mut memory, dc, 2), caps(&mut memory, dc, 88), caps(&mut memory, dc, 90)), (2, 300, 300));
    assert_eq!((caps(&mut memory, dc, 8), caps(&mut memory, dc, 10)), (3507, 2480), "landscape A4 in dots");
    assert_eq!((caps(&mut memory, dc, 4), caps(&mut memory, dc, 6)), (297, 210));
    assert_eq!((caps(&mut memory, dc, 110), caps(&mut memory, dc, 111), caps(&mut memory, dc, 112)), (3507, 2480, 0));
    memory.write_bytes(0x300, b"OTW PDF\0");
    let ic = gdi(&ctx, &mut memory, "CreateICA", &[0, 0x300, 0, 0]);
    assert_eq!((caps(&mut memory, ic, 8), caps(&mut memory, ic, 10)), (2480, 3507), "A4 portrait");
    memory.write_bytes(0x300, b"HP LaserJet\0");
    assert_eq!(gdi(&ctx, &mut memory, "CreateDCA", &[0, 0x300, 0, 0]), 0, "no other printer");
    gdi(&ctx, &mut memory, "DeleteDC", &[dc]);
    assert!(!ctx.shared.borrow().gdi.printers.contains_key(&dc));
}

/// #268: the display is 32 bits a pixel, and a bitmap compatible with
/// it keeps the alpha a program puts in it, so AlphaBlend with
/// AC_SRC_ALPHA uses it.
#[test]
fn the_display_is_32_bits_a_pixel_and_its_compatible_bitmaps_keep_alpha() {
    let (ctx, mut memory) = setup();
    memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(&ctx, &mut memory, "CreateDCA", &[0x100, 0, 0, 0]);
    assert_eq!(gdi(&ctx, &mut memory, "GetDeviceCaps", &[screen, 12]), 32, "BITSPIXEL");
    assert_eq!(gdi(&ctx, &mut memory, "GetDeviceCaps", &[screen, 14]), 1, "PLANES");
    assert_eq!(gdi(&ctx, &mut memory, "GetDeviceCaps", &[screen, 108]), 24, "COLORRES");
    // A 2x1 top-down 32-bit BI_RGB DIB: half-transparent red
    // (premultiplied) and a transparent pixel.
    let header: Vec<u8> = [40u32, 2, (-1i32) as u32].iter().flat_map(|v| v.to_le_bytes()).chain([1u16, 32].iter().flat_map(|v| v.to_le_bytes())).chain([0u8; 24]).collect();
    memory.write_bytes(0x1800, &header);
    memory.write_bytes(0x1900, &[0x00, 0x00, 0x80, 0x80, 0, 0, 0, 0]);
    let compatible = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[screen, 2, 1]);
    assert_eq!(gdi(&ctx, &mut memory, "GetObjectA", &[compatible, 24, 0x2000]), 24);
    assert_eq!(memory.read_bytes(0x2000 + 18, 2).unwrap(), [32, 0], "bmBitsPixel");
    assert_eq!(gdi(&ctx, &mut memory, "SetDIBits", &[screen, compatible, 0, 1, 0x1900, 0x1800, 0]), 1);
    let source = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[screen]);
    gdi(&ctx, &mut memory, "SelectObject", &[source, compatible]);
    let dst = colour_dc(&ctx, &mut memory, 2, 1, WHITE);
    assert_eq!(gdi(&ctx, &mut memory, "GdiAlphaBlend", &[dst, 0, 0, 2, 1, source, 0, 0, 2, 1, blend(255, 1)]), 1);
    let [pink, kept] = row(&ctx, &mut memory, dst, 0, 2)[..] else { unreachable!() };
    assert_eq!(pink & 0xFF, 0xFF, "red over white: {pink:06x}");
    assert!((0x7E..=0x80).contains(&(pink >> 8 & 0xFF)) && (0x7E..=0x80).contains(&(pink >> 16)), "half of white's green and blue: {pink:06x}");
    assert_eq!(kept, WHITE, "a transparent pixel leaves the white");
    // GetDIBits gives the alpha back.
    assert_eq!(gdi(&ctx, &mut memory, "GetDIBits", &[screen, compatible, 0, 1, 0x1A00, 0x1800, 0]), 1);
    assert_eq!(memory.read_bytes(0x1A00, 8).unwrap(), [0x00, 0x00, 0x80, 0x80, 0, 0, 0, 0]);
    // CreateDIBitmap makes the same 32-bit bitmap; with a monochrome
    // DC, both make monochrome ones.
    let made = gdi(&ctx, &mut memory, "CreateDIBitmap", &[screen, 0x1800, 4, 0x1900, 0x1800, 0]);
    assert_eq!(gdi(&ctx, &mut memory, "GetObjectA", &[made, 24, 0x2000]), 24);
    assert_eq!(memory.read_bytes(0x2000 + 18, 2).unwrap(), [32, 0]);
    let mono_dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
    let mono_bitmap = gdi(&ctx, &mut memory, "CreateCompatibleBitmap", &[mono_dc, 2, 1]);
    assert_eq!(gdi(&ctx, &mut memory, "GetObjectA", &[mono_bitmap, 24, 0x2000]), 24);
    assert_eq!(memory.read_bytes(0x2000 + 18, 2).unwrap(), [1, 0]);
}

const MONITORDC: &str = include_str!("../testdata/monitordc2697-windows.txt");

/// #2697, #2815: CreateDC and CreateIC of a monitor's device name, "DISPLAY"
/// and other names in either place, replayed in both widths against what
/// Windows answered (monitordc2697.c, enummon2815.c), the last error and
/// EnumDisplayMonitors too.
#[test]
fn create_dc_answers_for_device_names_as_windows_does() {
    use std::fmt::Write;
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    use crate::win32::nt6::testing::High;
    // (Above 0xFFFF: an atom's numbers are left as they are by the W
    // wrappers.)
    const AT: [u64; 3] = [0x2_0000, 0x2_1000, 0x2_2000];
    const CALLBACK: u64 = 0x40_5000;
    const DATA: u64 = 0x5_6789;
    let call = |ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64], x64: bool| {
        SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), x64), 0).unwrap().value
    };
    let describe_enum = |ctx: &ApiContext, m: &mut High, dc: u32, x64: bool| -> (u32, u32, String) {
        m.low.result = 1;
        m.peeks.clear();
        m.seen.clear();
        m.peeks.push((CALLBACK, 2, None, 16));
        call(ctx, m, "KERNEL32.dll", "SetLastError", &[0xDEAD_BEEF], x64);
        let ret = call(ctx, m, "USER32.dll", "EnumDisplayMonitors", &[u64::from(dc), 0, CALLBACK, DATA], x64);
        let err = call(ctx, m, "KERNEL32.dll", "GetLastError", &[], x64);
        let mut text = String::new();
        for (_, cb_args, bytes) in &m.seen {
            assert_eq!((cb_args[0], cb_args[3]), (0x0001_0001, DATA));
            let v = |i: usize| i32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
            write!(text, "monitor{{dc={} rect={},{},{},{}}} ", u32::from(cb_args[1] != 0), v(0), v(1), v(2), v(3)).unwrap();
        }
        write!(text, "monitors={}", m.seen.len()).unwrap();
        (ret, err, text)
    };
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        {
            let mut m = High::new();
            let get_dc_line = MONITORDC.lines().find_map(|l| l.strip_prefix("GetDC(NULL) ")).unwrap();
            let screen = call(&ctx, &mut m, "USER32.dll", "GetDC", &[0], x64);
            let (ret, err, text) = describe_enum(&ctx, &mut m, screen, x64);
            assert_eq!((ret, err, text.as_str()), (1, 0xDEAD_BEEF, get_dc_line), "GetDC(NULL), x64 {x64}");
            call(&ctx, &mut m, "USER32.dll", "ReleaseDC", &[0, u64::from(screen)], x64);
        }
        let mut seen = 0;
        for line in MONITORDC.lines().filter_map(|l| l.strip_prefix("CreateDCW driver=")) {
            let (asked, answer) = line.split_once(" -> ").unwrap();
            let (driver, rest) = asked.split_once(" device=").unwrap();
            let (device, port) = rest.split_once(" port=").unwrap_or((rest, "NULL"));
            for name in ["CreateDCA", "CreateDCW", "CreateICA", "CreateICW"] {
                // (Fresh: a 64-bit thread's last error is in its memory.)
                let mut memory = High::new();
                let mut args = vec![0u64; 4];
                for (i, text) in [driver, device, port].into_iter().enumerate() {
                    if text == "NULL" {
                        continue;
                    }
                    let text = if text == "\"\"" { "" } else { text };
                    let bytes: Vec<u8> = if name.ends_with('W') {
                        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
                    } else {
                        text.bytes().chain([0]).collect()
                    };
                    memory.write_bytes_at(AT[i], &bytes).unwrap();
                    args[i] = AT[i];
                }
                call(&ctx, &mut memory, "KERNEL32.dll", "SetLastError", &[0xDEAD_BEEF], x64);
                let dc = call(&ctx, &mut memory, "GDI32.dll", name, &args, x64);
                let error = call(&ctx, &mut memory, "KERNEL32.dll", "GetLastError", &[], x64);
                if dc == 0 {
                    assert_eq!(format!("0 error={error}"), answer, "{name} {asked}, x64 {x64}");
                } else {
                    let expected = if name.starts_with("CreateIC") {
                        format!("1 error={error} monitors=0")
                    } else {
                        answer.to_string()
                    };
                    let (enum_ret, enum_err, mon_text) = describe_enum(&ctx, &mut memory, dc, x64);
                    let expected_ret = u32::from(expected.ends_with("monitors=1"));
                    assert_eq!(format!("1 error={error} {mon_text}"), expected, "{name} {asked}, x64 {x64}");
                    assert_eq!((enum_ret, enum_err), (expected_ret, 0xDEAD_BEEF), "{name} {asked} EnumDisplayMonitors ret/error, x64 {x64}");
                    call(&ctx, &mut memory, "GDI32.dll", "DeleteDC", &[u64::from(dc)], x64);
                }
            }
            seen += 1;
        }
        assert!(seen > 60, "{seen} lines");
    }
}

/// #2815: EnumDisplayMonitors across NULL, window, memory, printer, metafile
/// and invalid/released/deleted DCs, held against enummon2815.c (run
/// 53295935706, Windows Server 2022 and 2025, x86 and x64).
#[test]
fn enum_display_monitors_lists_monitors_only_for_screen_and_window_dcs() {
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    use crate::win32::{nt6::testing::High, GuestWindow};
    const CALLBACK: u64 = 0x40_6000;
    const DATA: u64 = 0x1234_5678;
    const TOP: u32 = 0x1_0010;
    const PAINT: u64 = 0x3_0000;
    let call = |ctx: &ApiContext, m: &mut High, dll: &str, name: &str, args: &[u64], x64: bool| {
        SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), x64), 0).unwrap().value
    };
    let check = |ctx: &ApiContext, m: &mut High, x64: bool, label: &str, hdc: u64, cb_res: u64| -> (u32, Vec<u64>) {
        m.low.result = cb_res;
        m.low.calls.clear();
        call(ctx, m, "KERNEL32.dll", "SetLastError", &[0xDEAD_BEEF], x64);
        let ret = call(ctx, m, "USER32.dll", "EnumDisplayMonitors", &[hdc, 0, CALLBACK, DATA], x64);
        let err = call(ctx, m, "KERNEL32.dll", "GetLastError", &[], x64);
        assert_eq!(err, 0xDEAD_BEEF, "{label} GetLastError, x64 {x64}");
        let dcs: Vec<u64> = m.low.calls.iter().map(|(_, a)| a[1]).collect();
        (ret, dcs)
    };
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.gui.screen = (1024, 768);
            shared.gui.windows.push(GuestWindow {
                hwnd: TOP,
                title: "w".into(),
                x: 10,
                y: 20,
                width: 200,
                height: 150,
                style: 0x9000_0000,
                visible: true,
                ..Default::default()
            });
        }
        let mut m = High::new();
        m.write_bytes_at(0x2_0000, b"DISPLAY\0").unwrap();
        m.write_bytes_at(0x2_0100, b"WINSPOOL\0").unwrap();
        m.write_bytes_at(0x2_0200, b"OTW PDF\0").unwrap();

        // NULL: lists the monitor with hdcMonitor == NULL; stops and returns 0 when callback returns 0.
        assert_eq!(check(&ctx, &mut m, x64, "NULL", 0, 1), (1, vec![0]));
        assert_eq!(check(&ctx, &mut m, x64, "NULL cb=0", 0, 0), (0, vec![0]));

        // GetDC(0) and GetWindowDC(0): list with non-null hdcMonitor; 0 after ReleaseDC.
        for getter in ["GetDC", "GetWindowDC"] {
            let dc = call(&ctx, &mut m, "USER32.dll", getter, &[0], x64);
            let (ret, dcs) = check(&ctx, &mut m, x64, getter, u64::from(dc), 1);
            assert_eq!((ret, dcs.len(), dcs[0] != 0), (1, 1, true), "{getter}(0), x64 {x64}");
            call(&ctx, &mut m, "USER32.dll", "ReleaseDC", &[0, u64::from(dc)], x64);
            assert_eq!(check(&ctx, &mut m, x64, "released screen DC", u64::from(dc), 1), (0, vec![]));
        }

        // Window DCs (GetDC, GetWindowDC, BeginPaint): list while live; 0 after ReleaseDC / EndPaint.
        for getter in ["GetDC", "GetWindowDC"] {
            let dc = call(&ctx, &mut m, "USER32.dll", getter, &[u64::from(TOP)], x64);
            let (ret, dcs) = check(&ctx, &mut m, x64, getter, u64::from(dc), 1);
            assert_eq!((ret, dcs.len(), dcs[0] != 0), (1, 1, true), "{getter}(TOP), x64 {x64}");
            call(&ctx, &mut m, "USER32.dll", "ReleaseDC", &[u64::from(TOP), u64::from(dc)], x64);
            assert_eq!(check(&ctx, &mut m, x64, "released window DC", u64::from(dc), 1), (0, vec![]));
        }
        call(&ctx, &mut m, "USER32.dll", "InvalidateRect", &[u64::from(TOP), 0, 1], x64);
        let paint_dc = call(&ctx, &mut m, "USER32.dll", "BeginPaint", &[u64::from(TOP), PAINT], x64);
        let (ret, dcs) = check(&ctx, &mut m, x64, "BeginPaint", u64::from(paint_dc), 1);
        assert_eq!((ret, dcs.len(), dcs[0] != 0), (1, 1, true));
        call(&ctx, &mut m, "USER32.dll", "EndPaint", &[u64::from(TOP), PAINT], x64);
        assert_eq!(check(&ctx, &mut m, x64, "after EndPaint", u64::from(paint_dc), 1), (0, vec![]));

        // Memory DCs, printer DC/IC, metafile DCs, deleted DC, invalid HDCs: all return 0 and list none.
        let disp = call(&ctx, &mut m, "GDI32.dll", "CreateDCA", &[0x2_0000, 0, 0, 0], x64);
        if x64 {
            assert_eq!(check(&ctx, &mut m, x64, "dirty high bits on valid HDC", (1u64 << 35) | u64::from(disp), 1), (0, vec![]));
        }
        let mem0 = call(&ctx, &mut m, "GDI32.dll", "CreateCompatibleDC", &[0], x64);
        let mems = call(&ctx, &mut m, "GDI32.dll", "CreateCompatibleDC", &[u64::from(disp)], x64);
        let pdc = call(&ctx, &mut m, "GDI32.dll", "CreateDCA", &[0x2_0100, 0x2_0200, 0, 0], x64);
        let pic = call(&ctx, &mut m, "GDI32.dll", "CreateICA", &[0, 0x2_0200, 0, 0], x64);
        let emf = call(&ctx, &mut m, "GDI32.dll", "CreateEnhMetaFileA", &[0, 0, 0, 0], x64);
        let wmf = call(&ctx, &mut m, "GDI32.dll", "CreateMetaFileA", &[0], x64);
        for (label, bad) in [("mem(0)", mem0), ("mem(disp)", mems), ("printer DC", pdc), ("printer IC", pic), ("emf DC", emf), ("wmf DC", wmf), ("invalid", 0x1234_5678)] {
            assert_eq!(check(&ctx, &mut m, x64, label, u64::from(bad), 1), (0, vec![]), "{label}, x64 {x64}");
        }
        call(&ctx, &mut m, "GDI32.dll", "DeleteDC", &[u64::from(disp)], x64);
        assert_eq!(check(&ctx, &mut m, x64, "deleted DISPLAY DC", u64::from(disp), 1), (0, vec![]));

        // Window DC after DestroyWindow: returns 0 and lists none.
        let win_dc = call(&ctx, &mut m, "USER32.dll", "GetDC", &[u64::from(TOP)], x64);
        call(&ctx, &mut m, "USER32.dll", "DestroyWindow", &[u64::from(TOP)], x64);
        assert_eq!(check(&ctx, &mut m, x64, "after DestroyWindow", u64::from(win_dc), 1), (0, vec![]));
    }
}
