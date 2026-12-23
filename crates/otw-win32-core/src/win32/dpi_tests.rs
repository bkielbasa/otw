#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// An EDID 1.4 block of a panel `cm` in centimetres whose first detailed
/// timing says `mm`, its checksum made right.
fn edid(cm: (u8, u8), mm: Option<(u32, u32)>) -> Vec<u8> {
    let mut block = vec![0u8; 128];
    block[..8].copy_from_slice(&EDID_HEADER);
    block[18] = 1;
    block[19] = 4;
    block[21] = cm.0;
    block[22] = cm.1;
    if let Some((w, h)) = mm {
        // A pixel clock, then the image size's low bytes and high nibbles.
        block[54] = 0x02;
        block[55] = 0x3A;
        block[66] = (w & 0xFF) as u8;
        block[67] = (h & 0xFF) as u8;
        block[68] = (((w >> 8) as u8) << 4) | ((h >> 8) as u8 & 0xF);
    }
    let sum = block[..127].iter().fold(0u8, |s, &b| s.wrapping_add(b));
    block[127] = 0u8.wrapping_sub(sum);
    block
}

#[test]
fn scales_and_dpis_convert_both_ways() {
    assert_eq!(SCALES.map(dpi_of), [96, 120, 144, 168, 192]);
    assert_eq!([96, 120, 144, 168, 192].map(percent_of), SCALES);
    assert_eq!(percent_of(110), 115, "a custom LogPixels, to the nearest");
}

/// dpi23.c: Windows' metrics scale by MulDiv, a half away from 0.
#[test]
fn values_scale_as_windows_scales_its_metrics() {
    assert_eq!([120, 144, 168, 192, 240].map(|d| scale(17, d)), [21, 26, 30, 34, 43], "iScrollWidth");
    assert_eq!([120, 144, 168, 192, 240].map(|d| scale(22, d)), [28, 33, 39, 44, 55], "iCaptionHeight");
    assert_eq!([120, 144, 168, 192, 240].map(|d| scale(19, d)), [24, 29, 33, 38, 48], "iMenuHeight");
    assert_eq!([120, 144, 168, 192, 240].map(|d| scale(1, d)), [1, 2, 2, 2, 3], "iBorderWidth");
    assert_eq!([120, 144, 168, 192, 240].map(|d| scale(-12, d)), [-15, -18, -21, -24, -30], "a font's lfHeight");
    assert_eq!([120, 144, 168, 192, 240].map(|d| scale(75, d)), [94, 113, 131, 150, 188], "icon spacing");
    assert_eq!(unscale(26, 144), 17);
    assert_eq!(unscale(-18, 144), -12);
    assert_eq!(unscale(1920, 144), 1280);
}

#[test]
fn an_edid_gives_its_panels_size() {
    // A 15.6" panel of 344 x 194 mm (the basic size: 34 x 19 cm).
    assert_eq!(edid_size_mm(&edid((34, 19), Some((344, 194)))), Some((344, 194)));
    // Without a detailed timing: the centimetres.
    assert_eq!(edid_size_mm(&edid((34, 19), None)), Some((340, 190)));
    // A size over 255 mm takes the high nibbles (a 27" monitor).
    assert_eq!(edid_size_mm(&edid((60, 34), Some((597, 336)))), Some((597, 336)));
    // The aspect ratio where the size belongs (16 x 9): the centimetres.
    assert_eq!(edid_size_mm(&edid((34, 19), Some((16, 9)))), Some((340, 190)));
    // A projector says no size.
    assert_eq!(edid_size_mm(&edid((0, 0), None)), None);
    // Not an EDID: a wrong checksum, a wrong header, too short.
    let mut bad = edid((34, 19), Some((344, 194)));
    bad[127] ^= 1;
    assert_eq!(edid_size_mm(&bad), None);
    let mut bad = edid((34, 19), Some((344, 194)));
    bad[0] = 1;
    assert_eq!(edid_size_mm(&bad), None);
    assert_eq!(edid_size_mm(&[0u8; 64]), None);
}

#[test]
fn a_panels_dpi_is_its_pixels_over_its_size() {
    assert_eq!(panel_dpi((1920, 1080), (344, 194)), 142, "15.6 inch");
    assert_eq!(panel_dpi((1920, 1080), (309, 174)), 158, "14 inch");
    assert_eq!(panel_dpi((1920, 1080), (531, 299)), 92, "24 inch");
    assert_eq!(panel_dpi((1920, 1080), (0, 0)), 96, "no size");
}

/// Windows' Settings lists the scales a resolution holds: 1920 x 1080 up
/// to 175 %, 1366 x 768 up to 125 %.
#[test]
fn a_screen_offers_the_scales_that_leave_room() {
    assert_eq!(offered((1920, 1080)), vec![100, 125, 150, 175]);
    assert_eq!(offered((1366, 768)), vec![100, 125]);
    assert_eq!(offered((1024, 768)), vec![100]);
    assert_eq!(offered((800, 600)), vec![100]);
    assert_eq!(offered((2560, 1600)), vec![100, 125, 150, 175, 200]);
    assert_eq!(offered((3840, 2160)), SCALES.to_vec());
}

/// The rule: the largest scale whose DPI the panel reaches, no more than
/// the screen offers.
#[test]
fn the_panels_size_recommends_a_scale() {
    let fhd = (1920, 1080);
    assert_eq!(recommended(fhd, Some((344, 194))), 125, "15.6 inch laptop, 142 DPI");
    assert_eq!(recommended(fhd, Some((309, 174))), 150, "14 inch, 158 DPI");
    assert_eq!(recommended(fhd, Some((294, 165))), 150, "13.3 inch, 166 DPI");
    assert_eq!(recommended(fhd, Some((277, 156))), 175, "12.5 inch, 176 DPI");
    assert_eq!(recommended(fhd, Some((531, 299))), 100, "24 inch monitor, 92 DPI");
    assert_eq!(recommended((2560, 1440), Some((597, 336))), 100, "27 inch QHD, 109 DPI");
    assert_eq!(recommended((3840, 2160), Some((597, 336))), 150, "27 inch 4K, 163 DPI");
    assert_eq!(recommended((2560, 1600), Some((302, 189))), 200, "14 inch 2.5K, 215 DPI");
    assert_eq!(recommended((3840, 2160), Some((344, 194))), 200, "15.6 inch 4K: at most 200 %");
    assert_eq!(recommended((1366, 768), Some((294, 165))), 100, "13.3 inch HD, 118 DPI");
    assert_eq!(recommended((1280, 800), Some((150, 94))), 125, "a 7 inch panel: what 1280 x 800 holds");
    assert_eq!(recommended(fhd, None), 100, "no size known (QEMU)");
    assert_eq!(recommended((1280, 800), Some((339, 212))), 100, "QEMU's EDID: 100 DPI");
}

#[test]
fn the_kept_scale_is_one_of_the_steps() {
    assert_eq!(parse_scale("125"), Some(125));
    assert_eq!(parse_scale(" 150%\r\n"), Some(150));
    assert_eq!(parse_scale("110"), None);
    assert_eq!(parse_scale("big"), None);
}

#[test]
fn a_users_dpi_is_theirs_else_the_recommended_one() {
    assert_eq!(recommended_scale(), 100);
    assert_eq!(user_dpi(None), 96);
    set_recommended(125);
    assert_eq!(recommended_scale(), 125);
    assert_eq!(user_dpi(None), 120);
    assert_eq!(user_dpi(Some(144)), 144);
    assert_eq!(user_dpi(Some(110)), 110, "a custom scale");
    assert_eq!(user_dpi(Some(10)), 120, "not a scale: the recommended one");
    set_recommended(130);
    assert_eq!(recommended_scale(), 100, "not a step");
    assert_eq!(system_dpi(), 96, "until a log-on sets it");
    set_system_dpi(144);
    assert_eq!(system_dpi(), 144);
    set_system_dpi(1000);
    assert_eq!(system_dpi(), MOST_DPI);
    set_system_dpi(96);
}

// ── Awareness and what programs are told (dpi23.c) ───────────────────────

/// The probe's measurements, `testdata/dpi23-windows.txt`.
const MEASURED: &str = include_str!("testdata/dpi23-windows.txt");

/// The lines of the measurement's section `## name`.
fn section(name: &str) -> Vec<&'static str> {
    let start = MEASURED.find(&format!("## {name}\n")).expect("a section") + name.len() + 4;
    let rest = &MEASURED[start..];
    rest[..rest.find("\n## ").unwrap_or(rest.len())].lines().collect()
}

/// The `[dpi N]` blocks of the plain run: their DPI and lines.
fn per_dpi() -> Vec<(u32, Vec<&'static str>)> {
    let mut blocks: Vec<(u32, Vec<&'static str>)> = Vec::new();
    for line in section("plain") {
        if let Some(dpi) = line.strip_prefix("[dpi ").and_then(|rest| rest.strip_suffix(']')) {
            blocks.push((dpi.parse().unwrap(), Vec::new()));
        } else if line.starts_with('[') {
            if !blocks.is_empty() && line == "[contexts]" {
                break;
            }
        } else if let Some(block) = blocks.last_mut() {
            block.1.push(line);
        }
    }
    blocks
}

fn numbers(line: &str) -> Vec<i32> {
    line.split_whitespace().filter_map(|word| word.parse().ok()).collect()
}

fn manifest(settings: &str) -> String {
    format!(
        "<?xml version=\"1.0\"?><assembly xmlns=\"urn:schemas-microsoft-com:asm.v1\" manifestVersion=\"1.0\"><application xmlns=\"urn:schemas-microsoft-com:asm.v3\"><windowsSettings>{settings}</windowsSettings></application></assembly>"
    )
}

/// Each manifest of the probe, and what Windows made of it.
#[test]
fn a_manifest_says_the_awareness_and_fixes_it() {
    let aware = |value: &str| format!("<dpiAware xmlns=\"http://schemas.microsoft.com/SMI/2005/WindowsSettings\">{value}</dpiAware>");
    let awareness = |value: &str| format!("<dpiAwareness xmlns=\"http://schemas.microsoft.com/SMI/2016/WindowsSettings\">{value}</dpiAwareness>");
    let of = |settings: String| ProcessDpi::from_manifest(Some(&manifest(&settings)));
    assert_eq!(of(aware("true")), ProcessDpi { context: SYSTEM_AWARE, fixed: true }, "m-sys");
    assert_eq!(of(aware("true/pm")), ProcessDpi { context: PER_MONITOR, fixed: true }, "m-pm");
    assert_eq!(of(awareness("PerMonitorV2, PerMonitor")), ProcessDpi { context: PER_MONITOR_V2, fixed: true }, "m-pmv2");
    assert_eq!(of(aware("true") + &awareness("unaware")), ProcessDpi { context: UNAWARE, fixed: true }, "m-both: dpiAwareness wins");
    assert_eq!(of(aware("false")), ProcessDpi { context: UNAWARE, fixed: true }, "m-false");
    assert_eq!(of(awareness("Bogus, System")), ProcessDpi { context: SYSTEM_AWARE, fixed: true }, "the first value known");
    assert_eq!(of(String::new()), ProcessDpi::default(), "neither: unaware, not fixed");
    assert_eq!(ProcessDpi::from_manifest(None), ProcessDpi { context: UNAWARE, fixed: false });
    // The probe's own lines say the same.
    assert!(section("m-pmv2").contains(&"thread context -4 awareness 2 dpi 0"));
    assert!(section("m-both").contains(&"thread context -1 awareness 0 dpi 96"));
}

/// The calls, in the probe's orders: the first fixes the awareness.
#[test]
fn the_first_awareness_call_fixes_it() {
    let mut p = ProcessDpi::default();
    p.set_aware();
    assert_eq!(p.context, SYSTEM_AWARE, "aware");
    assert_eq!(p.set_context(PER_MONITOR_V2), Err(ERROR_ACCESS_DENIED), "then ctx4: FALSE, error 5");
    assert_eq!(p.set_awareness(2), E_ACCESSDENIED, "then sh2");
    assert!(section("aware").contains(&"SetProcessDpiAwarenessContext(-4) -> 0 error 5"));
    assert!(section("aware").contains(&"SetProcessDpiAwareness(2) -> 80070005"));
    let mut p = ProcessDpi::default();
    assert_eq!(p.set_context(UNAWARE_GDI_SCALED), Ok(()));
    p.set_aware();
    assert_eq!(p.context, UNAWARE_GDI_SCALED, "ctx5 then aware: still -5");
    let mut p = ProcessDpi::default();
    assert_eq!(p.set_context(UNAWARE), Ok(()));
    p.set_aware();
    assert_eq!(p.context, UNAWARE, "ctx1 fixes it unaware");
    for (value, context) in [(0, UNAWARE), (1, SYSTEM_AWARE), (2, PER_MONITOR)] {
        let mut p = ProcessDpi::default();
        assert_eq!(p.set_awareness(value), 0);
        assert_eq!(p.context, context, "sh{value}");
    }
    assert_eq!(ProcessDpi::default().set_awareness(3), E_INVALIDARG);
    let mut fixed = ProcessDpi { context: UNAWARE, fixed: true };
    fixed.set_aware();
    assert_eq!(fixed.context, UNAWARE, "m-false then aware: still unaware");
}

#[test]
fn a_context_is_told_its_dpi() {
    set_system_dpi(144);
    assert_eq!([-1, -2, -3, -4, -5].map(awareness_of), [0, 1, 2, 2, 0]);
    assert_eq!([-1, -2, -3, -4, -5].map(dpi_for), [96, 144, 144, 144, 96]);
    assert_eq!([-1, -2, -3, -4, -5].map(dpi_from_context), [96, 144, 0, 0, 96], "GetDpiFromDpiAwarenessContext");
    set_system_dpi(96);
    for line in section("plain").iter().filter(|l| l.starts_with("context ")) {
        let n = numbers(line);
        assert_eq!((awareness_of(n[0]) as i32, dpi_from_context(n[0]) as i32), (n[2], n[3]), "{line}");
    }
}

/// GetSystemMetricsForDpi of every metric Windows scales, at each DPI
/// the probe asked.
#[test]
fn the_metrics_at_each_dpi_are_windows() {
    let gui = crate::win32::GuiState::default();
    for (dpi, lines) in per_dpi() {
        let measured = numbers(lines.iter().find(|l| l.starts_with("metrics")).unwrap());
        for index in (0..100u32).filter(|&i| scaled_metric(i)) {
            assert_eq!(crate::win32::user::system_metric_for_dpi(&gui, index, dpi), measured[index as usize], "metric {index} at {dpi}");
        }
    }
}

/// SystemParametersInfoForDpi's NONCLIENTMETRICS and icon metrics, and
/// AdjustWindowRectExForDpi, at each DPI.
#[test]
fn the_nonclient_metrics_and_frames_at_each_dpi_are_windows() {
    use crate::kernel::memory::GuestMemory;
    use crate::win32::user::{adjust_window_rect_for_dpi, nonclient_metrics_at, IconMetrics};
    let (_ctx, mut memory) = crate::win32::nt6::testing::x64();
    for (dpi, lines) in per_dpi() {
        let ncm = numbers(lines.iter().find(|l| l.starts_with("ncm ")).unwrap());
        let ansi = nonclient_metrics_at(dpi);
        let at = |i: usize| i32::from_le_bytes([ansi[i], ansi[i + 1], ansi[i + 2], ansi[i + 3]]);
        assert_eq!([4, 8, 12, 16, 20, 84, 88, 152, 156, 340].map(at).to_vec(), ncm, "NONCLIENTMETRICS at {dpi}");
        let font = numbers(lines.iter().find(|l| l.trim_start().starts_with("caption ")).unwrap())[0];
        for offset in [24, 92, 160, 220, 280] {
            assert_eq!(at(offset), font, "a font's lfHeight at {dpi}");
        }
        let spacing = numbers(lines.iter().find(|l| l.starts_with("icon spacing")).unwrap());
        let icons = IconMetrics::at_dpi(dpi);
        assert_eq!((icons.spacing.0, icons.spacing.1, i32::from(icons.wrap)), (spacing[0], spacing[1], spacing[2]));
        assert_eq!(i32::from_le_bytes(icons.font[..4].try_into().unwrap()), font, "the icon title font");
        for line in lines.iter().filter(|l| l.starts_with("adjust ")) {
            let words: Vec<&str> = line.split_whitespace().collect();
            let style = u32::from_str_radix(words[1], 16).unwrap();
            let menu = words[3] == "1";
            let _ = memory.write_bytes(0x3000, &[0, 0, 0, 0, 0, 0, 0, 0, 100, 0, 0, 0, 100, 0, 0, 0]);
            assert_eq!(adjust_window_rect_for_dpi(&mut memory, 0x3000, style, menu, 0, dpi), 1);
            let rect: Vec<i32> = (0..4).map(|i| memory.read_u32(0x3000 + 4 * i).unwrap() as i32).collect();
            // (After "->": the style, in hex, can read as a number.)
            assert_eq!(rect, numbers(line.split("->").nth(1).unwrap())[1..5].to_vec(), "{line}");
        }
    }
}

/// What a process is told at a system DPI of 144: an unaware one 96
/// everywhere, a DPI aware one the scale; a thread of another context
/// its own.
#[test]
fn an_unaware_program_is_told_96_and_an_aware_one_the_scale() {
    use crate::win32::{GuestMemory, ImportName};
    set_system_dpi(144);
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let nt = |memory: &mut dyn GuestMemory, name: &str, args: &[u64]| crate::win32::nt::call(&ctx, memory, name, args).unwrap().wide.unwrap();
    let user = |memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).unwrap().value
    };
    let told = |memory: &mut dyn GuestMemory| {
        let dc = user(memory, "USER32.dll", "GetDC", &[0]);
        (
            nt(memory, "GetDpiForSystem", &[]) as u32,
            user(memory, "GDI32.dll", "GetDeviceCaps", &[dc, 88]),
            user(memory, "USER32.dll", "GetSystemMetrics", &[4]),
            user(memory, "USER32.dll", "GetSystemMetrics", &[2]),
            user(memory, "USER32.dll", "GetSystemMetrics", &[11]),
            nt(memory, "IsProcessDPIAware", &[]) as u32,
        )
    };
    assert_eq!(told(&mut memory), (96, 96, 23, 17, 32, 0), "unaware: as at 100 %");
    assert_eq!(nt(&mut memory, "SetProcessDPIAware", &[]), 1);
    assert_eq!(told(&mut memory), (144, 144, 34, 26, 48, 1), "system aware: 150 %");
    let _ = memory.write_u32(0x2000, 7);
    assert_eq!(nt(&mut memory, "GetProcessDpiAwareness", &[0, 0x2000]), 0);
    assert_eq!(memory.read_u32(0x2000), Some(1));
    assert_eq!(nt(&mut memory, "SetProcessDpiAwarenessContext", &[-4i64 as u64]), 0, "fixed already");
    assert_eq!(ctx.shared.borrow().last_error, ERROR_ACCESS_DENIED);
    assert_eq!(nt(&mut memory, "GetSystemMetricsForDpi", &[4, 96]) as u32, 23, "ForDpi: at the DPI asked");
    assert_eq!(nt(&mut memory, "GetSystemMetricsForDpi", &[4, 120]) as u32, 29);
    // A thread made unaware is told 96 again (dpi23.c, ctx4 thread1).
    assert_eq!(nt(&mut memory, "SetThreadDpiAwarenessContext", &[-1i64 as u64]) as u32 as i32, SYSTEM_AWARE);
    assert_eq!(told(&mut memory), (96, 96, 23, 17, 32, 0));
    set_system_dpi(96);
}

/// A window takes its thread's context when it is made.
#[test]
fn a_window_keeps_the_context_it_was_made_in() {
    set_system_dpi(120);
    let mut gui = crate::win32::GuiState::default();
    gui.ext.get_mut::<ProcessDpi>().set_aware();
    gui.ext.get_mut::<WindowContexts>().0.insert(0x10, UNAWARE);
    assert_eq!(window_context(&gui, 0x10), UNAWARE);
    assert_eq!(window_context(&gui, 0x20), SYSTEM_AWARE, "not known: the process's");
    assert_eq!(dpi_for(window_context(&gui, 0x20)), 120);
    set_system_dpi(96);
}

const FONTS_1773: &str = include_str!("testdata/dpi1773-windows.txt");

/// A line of `FONTS_1773` starting `start`, split at spaces.
fn fonts_1773(start: &str) -> Vec<Vec<&'static str>> {
    FONTS_1773.lines().filter(|l| l.starts_with(start)).map(|l| l.split(' ').collect()).collect()
}

/// The stock fonts, GetDialogBaseUnits and GetDpiFromDpiAwarenessContext
/// (#1773): at 96 DPI, unaware or aware, what Windows gave (dpi23.c round
/// fonts1773); at a system DPI of 144 an unaware program is told the same,
/// a DPI aware one DEFAULT_GUI_FONT at 8 points of 144 DPI (-16) and the
/// System, Fixedsys and Terminal fonts and base units of Windows' large
/// set, as its FNT headers measured them.
#[test]
fn an_aware_program_is_told_the_stock_fonts_at_the_scale() {
    use crate::win32::{GuestMemory, ImportName};
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let nt = |memory: &mut dyn GuestMemory, name: &str, args: &[u64]| crate::win32::nt::call(&ctx, memory, name, args).unwrap().wide.unwrap();
    let user = |memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).unwrap().value
    };
    // GetObjectA's LOGFONT of stock object `index`: height, width,
    // weight, charset, pitch and family, face.
    let logfont = |memory: &mut dyn GuestMemory, index: u32| {
        let font = user(memory, "GDI32.dll", "GetStockObject", &[index]);
        assert_eq!(user(memory, "GDI32.dll", "GetObjectA", &[font, 60, 0x3000]), 60);
        let bytes = memory.read_bytes(0x3000, 60).unwrap();
        let at = |o: usize| i32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
        let face: String = bytes[28..].iter().take_while(|&&b| b != 0).map(|&b| b as char).collect();
        (at(0), at(4), at(16), bytes[23], bytes[27], face)
    };
    let windows: Vec<(u32, (i32, i32, i32, u8, u8, String))> = fonts_1773("stock ")
        .iter()
        .map(|p| (p[1].parse().unwrap(), (p[2].parse().unwrap(), p[3].parse().unwrap(), p[4].parse().unwrap(), p[5].parse().unwrap(), p[6].parse().unwrap(), p[7].trim_matches('"').to_string())))
        .collect();
    // (A face of two words: "MS Sans Serif", "MS Shell Dlg".)
    let line_face = |index: u32| FONTS_1773.lines().find(|l| l.starts_with(&format!("stock {index} "))).unwrap().split('"').nth(1).unwrap().to_string();
    let base = u32::from_str_radix(fonts_1773("base ")[0][1], 16).unwrap();
    let at_96 = |memory: &mut dyn GuestMemory, what: &str| {
        for (index, w) in &windows {
            let ours = logfont(memory, *index);
            assert_eq!(ours, (w.0, w.1, w.2, w.3, w.4, line_face(*index)), "{what}: stock font {index}");
        }
        assert_eq!(user(memory, "USER32.dll", "GetDialogBaseUnits", &[]), base, "{what}");
    };
    set_system_dpi(96);
    at_96(&mut memory, "unaware at 96");
    set_system_dpi(144);
    at_96(&mut memory, "unaware at 144");
    assert_eq!(nt(&mut memory, "GetDpiFromDpiAwarenessContext", &[-1i64 as u64]), 96);
    assert_eq!(nt(&mut memory, "GetDpiFromDpiAwarenessContext", &[-2i64 as u64]), 144);
    assert_eq!(nt(&mut memory, "GetDpiFromDpiAwarenessContext", &[-4i64 as u64]), 0);
    assert_eq!(nt(&mut memory, "GetDpiFromDpiAwarenessContext", &[7]), 0, "no context");
    assert_eq!(nt(&mut memory, "SetProcessDPIAware", &[]), 1);
    // The large set's FNT headers: height, average width, base unit.
    let fon = |file: &str| {
        let p = fonts_1773(&format!("fon {file} "))[0].clone();
        let field = |name: &str| p[p.iter().position(|w| *w == name).unwrap() + 1].parse::<i32>().unwrap();
        (field("pixheight"), field("avg"), field("base"))
    };
    let (system, fixed, oem) = (fon("8514sys.fon"), fon("8514fix.fon"), fon("8514oem.fon"));
    assert_eq!(logfont(&mut memory, 17), (-16, 0, 400, 0, 0, "MS Shell Dlg".into()), "DEFAULT_GUI_FONT at 144");
    assert_eq!(logfont(&mut memory, 13), (system.0, system.1, 700, 0, 34, "System".into()));
    assert_eq!(logfont(&mut memory, 14), (system.0, system.1, 700, 0, 34, "System".into()));
    assert_eq!(logfont(&mut memory, 16), (fixed.0, fixed.1, 400, 0, 49, "Fixedsys".into()));
    assert_eq!(logfont(&mut memory, 10), (oem.0, oem.1, 400, 255, 49, "Terminal".into()));
    assert_eq!(logfont(&mut memory, 12), windows.iter().find(|w| w.0 == 12).map(|w| (w.1 .0, w.1 .1, w.1 .2, w.1 .3, w.1 .4, line_face(12))).unwrap(), "ANSI_VAR_FONT as at 96");
    assert_eq!(user(&mut memory, "USER32.dll", "GetDialogBaseUnits", &[]), (system.0 as u32) << 16 | system.2 as u32, "10 x 20");
    // A thread made unaware is told 96's base units again.
    assert_eq!(nt(&mut memory, "SetThreadDpiAwarenessContext", &[-1i64 as u64]) as u32 as i32, SYSTEM_AWARE);
    assert_eq!(user(&mut memory, "USER32.dll", "GetDialogBaseUnits", &[]), base);
    set_system_dpi(96);
}

/// At 96 DPI the stock fonts `gdi::stock_font` gives are the ones GDI
/// starts with, aware or not: nothing moves.
#[test]
fn the_stock_fonts_at_96_are_the_starting_ones() {
    let start = crate::win32::gdi::GdiState::default();
    let mut set = crate::win32::gdi::GdiState::default();
    set.set_stock_dpi(96);
    for index in [10u32, 13, 14, 16, 17] {
        let handle = crate::win32::gdi::STOCK_BASE + index * 4;
        assert_eq!(format!("{:?}", start.objects.get(&handle)), format!("{:?}", set.objects.get(&handle)), "stock font {index}");
    }
}
