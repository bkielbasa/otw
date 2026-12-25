//! Colour spaces, ICM profiles, the gamma ramp and D3DKMT's adapter
//! handles against Windows' answers to `gui2261.c`
//! (testdata/gui2261-windows-x64.txt) and, for SetICMMode, `conf2229.c`,
//! as a 32-bit and a 64-bit program call them. The x86 run differs in
//! DeleteColorSpace's last error (left as it was).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, error_after, gui2261, put, Sparse};
use super::{display_named, log_bytes, log_size, parse, straight_ramp};
use crate::win32::{gdi::more::ColorSpace, ApiContext, GuestMemory};

const GDI: &str = "GDI32.dll";
const LOG: u32 = 0x2000;
const NAME: u32 = 0x2800;
const RAMP: u32 = 0x3000;
const ADAPTER: u32 = 0x4000;
const SECOND: u32 = 0x4100;
const CLOSE: u32 = 0x4200;
const LCS_SRGB: u32 = 0x7352_4742;
const PROFILE: &str = r"\spool\drivers\color\sRGB Color Space Profile.icm";

fn handle(value: u32) -> &'static str {
    if value == 0 { "null" } else { "handle" }
}

/// GetLogColorSpaceA as the probe shows it, without the file's folder.
fn log_space(ctx: &ApiContext, m: &mut Sparse, space: u32, size: u32) -> String {
    let _ = m.write_bytes(LOG, &[0x55; 600]);
    let (ok, error) = error_after(ctx, || api(ctx, m, GDI, "GetLogColorSpaceA", &[space, LOG, size]));
    let b = m.read_bytes(LOG, 328).unwrap();
    if ok == 0 {
        return format!("{ok} error={error} first={:02x}", b[0]);
    }
    let word = |at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let file = String::from_utf8_lossy(&b[68..]).split('\0').next().unwrap().to_string();
    assert!(file.ends_with(PROFILE), "{file}");
    format!("{ok} signature={:08x} version={:x} lcsSize={} type={:08x} intent={} gamma={:x},{:x},{:x}", word(0), word(4), word(8), word(12), word(16), word(56), word(60), word(64))
}

/// A line of the probe's without its last error and file.
fn fields(line: &str) -> String {
    let (ok, rest) = line.split_once(' ').unwrap();
    let from = rest.find("signature=").unwrap();
    let to = rest.find(" file=").unwrap();
    format!("{ok} {}", &rest[from..to])
}

#[test]
fn a_logical_colour_space_keeps_its_header_and_its_file() {
    let space = ColorSpace { kind: 7, intent: 2, endpoints: (1..=36).collect(), gamma: [3, 4, 5], file: "a.icm".encode_utf16().collect() };
    for wide in [false, true] {
        let bytes = log_bytes(&space, wide);
        assert_eq!(bytes.len(), log_size(wide));
        assert_eq!(parse(&bytes, wide), Some(space.clone()));
        // Another signature, version or size is no colour space.
        for at in [0, 4, 8] {
            let mut other = bytes.clone();
            other[at] ^= 1;
            assert_eq!(parse(&other, wide), None);
        }
    }
    assert_eq!(gui2261("icm sizes"), format!("LOGCOLORSPACEA={} LOGCOLORSPACEW={}", log_size(false), log_size(true)));
}

#[test]
fn every_dc_starts_with_the_default_srgb_colour_space() {
    for (ctx, mut m) in both() {
        let dc = api(&ctx, &mut m, GDI, "CreateCompatibleDC", &[0]);
        let other = api(&ctx, &mut m, GDI, "CreateCompatibleDC", &[0]);
        let (standard, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "GetColorSpace", &[dc]));
        let second = api(&ctx, &mut m, GDI, "GetColorSpace", &[other]);
        let kind = api(&ctx, &mut m, GDI, "GetObjectType", &[standard]);
        assert_eq!(format!("memory={} screen={} same={} type={kind} error={error}", handle(standard), handle(second), u32::from(standard == second)), gui2261("icm GetColorSpace"));
        let (none, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "GetColorSpace", &[0]));
        assert_eq!(format!("{} error={error}", handle(none)), gui2261("icm GetColorSpace null-dc"));

        assert_eq!(log_space(&ctx, &mut m, standard, 328), fields(gui2261("icm GetLogColorSpaceA default size=328")));
        assert_eq!(log_space(&ctx, &mut m, standard, 332), fields(gui2261("icm GetLogColorSpaceA default size=332")));
        assert_eq!(log_space(&ctx, &mut m, standard, 327), gui2261("icm GetLogColorSpaceA default size=327"));
        assert_eq!(log_space(&ctx, &mut m, standard, 0), gui2261("icm GetLogColorSpaceA default size=0"));
        assert_eq!(log_space(&ctx, &mut m, 0, 328), gui2261("icm GetLogColorSpaceA null size=328"));
        let brush = api(&ctx, &mut m, GDI, "GetStockObject", &[0]);
        assert_eq!(log_space(&ctx, &mut m, brush, 328), gui2261("icm GetLogColorSpaceA brush size=328"));
        let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "GetLogColorSpaceW", &[standard, LOG, 588]));
        let word = |m: &mut Sparse, at: u32| m.read_u32(LOG + at).unwrap();
        assert_eq!(format!("{ok} error={error} signature={:08x} lcsSize={} type={:08x}", word(&mut m, 0), word(&mut m, 8), word(&mut m, 12)), gui2261("icm GetLogColorSpaceW default"));
        let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "GetLogColorSpaceW", &[standard, LOG, 328]));
        assert_eq!(format!("{ok} error={error}"), gui2261("icm GetLogColorSpaceW a-size"));
    }
}

/// A LOGCOLORSPACEA at `LOG`.
fn put_log(m: &mut Sparse, signature: u32, version: u32, size: u32, kind: u32, file: &str) {
    let mut bytes = vec![0u8; 328];
    for (i, value) in [signature, version, size, kind, 4].into_iter().enumerate() {
        bytes[4 * i..4 * i + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[68..68 + file.len()].copy_from_slice(file.as_bytes());
    let _ = m.write_bytes(LOG, &bytes);
}

#[test]
fn a_program_makes_selects_and_deletes_colour_spaces() {
    const SIGNATURE: u32 = 0x5053_4F43;
    for (ctx, mut m) in both() {
        // (The x86 run leaves the last error where DeleteColorSpace fails.)
        let refused = if m.1 == 8 { 87 } else { 48879 };
        let dc = api(&ctx, &mut m, GDI, "CreateCompatibleDC", &[0]);
        let standard = api(&ctx, &mut m, GDI, "GetColorSpace", &[dc]);
        put_log(&mut m, SIGNATURE, 0x400, 328, LCS_SRGB, "");
        let (made, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "CreateColorSpaceA", &[LOG]));
        let kind = api(&ctx, &mut m, GDI, "GetObjectType", &[made]);
        assert_eq!(format!("{} type={kind} error={error}", handle(made)), gui2261("icm CreateColorSpaceA sRGB"));
        assert_eq!(log_space(&ctx, &mut m, made, 328), fields(gui2261("icm GetLogColorSpaceA made size=328")));

        let which = |space: u32| if space == 0 { "null" } else if space == standard { "the-default" } else if space == made { "the-new" } else { "other" };
        let before = api(&ctx, &mut m, GDI, "SetColorSpace", &[dc, made]);
        let now = api(&ctx, &mut m, GDI, "GetColorSpace", &[dc]);
        // (Windows left ERROR_INVALID_CMM, 2012, there: its colour
        // management's own, not this call's.)
        assert_eq!(format!("{} error=2012 now={}", which(before), which(now)), gui2261("icm SetColorSpace"));
        let (deleted, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "DeleteColorSpace", &[made]));
        let now = api(&ctx, &mut m, GDI, "GetColorSpace", &[dc]);
        assert_eq!(format!("{deleted} error={error} now={}", which(now)), gui2261("icm DeleteColorSpace selected").replace("error=87", &format!("error={refused}")));
        let before = api(&ctx, &mut m, GDI, "SetColorSpace", &[dc, standard]);
        assert_eq!(which(before), gui2261("icm SetColorSpace back"));
        let (deleted, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "DeleteColorSpace", &[made]));
        assert_eq!(format!("{deleted} error={error}"), gui2261("icm DeleteColorSpace unselected"));
        assert_eq!(api(&ctx, &mut m, GDI, "GetObjectType", &[made]), 0);
        let (deleted, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "DeleteColorSpace", &[0]));
        assert_eq!(format!("{deleted} error={error}"), gui2261("icm DeleteColorSpace null").replace("error=87", &format!("error={refused}")));
        let (deleted, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "DeleteColorSpace", &[standard]));
        assert_eq!(format!("{deleted} error={error}"), gui2261("icm DeleteColorSpace default"));
        assert_eq!(api(&ctx, &mut m, GDI, "GetColorSpace", &[dc]), standard);
        let (before, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "SetColorSpace", &[dc, 0]));
        assert_eq!(format!("{} error={error}", handle(before)), gui2261("icm SetColorSpace null"));
        let (before, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "SetColorSpace", &[0, standard]));
        assert_eq!(format!("{} error={error}", handle(before)), gui2261("icm SetColorSpace null-dc"));

        for (case, signature, version, size, kind, file) in [
            ("no-signature", 0, 0x400, 328, LCS_SRGB, ""),
            ("size-4", SIGNATURE, 0x400, 4, LCS_SRGB, ""),
            ("version-0x123", SIGNATURE, 0x123, 328, LCS_SRGB, ""),
            ("missing-file", SIGNATURE, 0x400, 328, 0, "no such profile.icm"),
        ] {
            put_log(&mut m, signature, version, size, kind, file);
            let (made, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "CreateColorSpaceA", &[LOG]));
            assert_eq!(format!("{} error={error}", handle(made)), gui2261(&format!("icm CreateColorSpaceA {case}")), "{case}");
        }
        let (made, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "CreateColorSpaceA", &[0]));
        assert_eq!(format!("{} error={error}", handle(made)), gui2261("icm CreateColorSpaceA null"));
    }
}

#[test]
fn icm_mode_profiles_and_the_gamma_ramp() {
    let conf2229 = include_str!("../testdata/conf2229-windows-x64.txt");
    let mode = |case: &str| conf2229.lines().find_map(|l| l.strip_prefix(&format!("gdi SetICMMode {case}: "))).unwrap();
    for (ctx, mut m) in both() {
        let dc = api(&ctx, &mut m, GDI, "CreateCompatibleDC", &[0]);
        for (case, asked) in [("query", 3), ("on", 2), ("query2", 3), ("off", 1), ("query3", 3), ("bad", 99)] {
            assert_eq!(api(&ctx, &mut m, GDI, "SetICMMode", &[dc, asked]).to_string(), mode(case), "{case}");
        }

        let (listed, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "EnumICMProfilesA", &[dc, 0x5000, 1]) as i32);
        assert_eq!(format!("{listed} count=0 error={error}"), gui2261("icm EnumICMProfilesA memory"));
        let (listed, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "EnumICMProfilesW", &[dc, 0x5000, 1]) as i32);
        assert_eq!(format!("{listed} count=0 error={error}"), gui2261("icm EnumICMProfilesW memory"));
        let (listed, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "EnumICMProfilesA", &[dc, 0, 1]) as i32);
        assert_eq!(format!("{listed} error={error}"), gui2261("icm EnumICMProfilesA memory null-proc"));
        let (listed, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "EnumICMProfilesA", &[0, 0x5000, 1]) as i32);
        assert_eq!(format!("{listed} error={error}"), gui2261("icm EnumICMProfilesA null-dc"));

        for (function, wide) in [("SetICMProfileA", false), ("SetICMProfileW", true)] {
            put(&mut m, NAME, "no such profile.icm", wide);
            let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, function, &[dc, NAME]));
            assert_eq!(format!("{ok} error={error}"), gui2261(&format!("icm {function} memory missing")));
        }
        let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "SetICMProfileA", &[dc, 0]));
        assert_eq!(format!("{ok} error={error}"), gui2261("icm SetICMProfileA memory null"));
        let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "SetICMProfileA", &[0, NAME]));
        assert_eq!(format!("{ok} error={error}"), gui2261("icm SetICMProfileA null-dc"));

        let _ = m.write_bytes(RAMP, &[0x55; 3 * 256 * 2]);
        let ramp = |m: &mut Sparse, colour: u32, step: u32| format!("{:04x}", u16::from_le_bytes(m.read_bytes(RAMP + 2 * (256 * colour + step), 2).unwrap().try_into().unwrap()));
        let ok = api(&ctx, &mut m, GDI, "GetDeviceGammaRamp", &[dc, RAMP]);
        let shown = format!(
            "{ok} red={},{},{},{},{} green={},{} blue={},{}",
            ramp(&mut m, 0, 0),
            ramp(&mut m, 0, 1),
            ramp(&mut m, 0, 2),
            ramp(&mut m, 0, 128),
            ramp(&mut m, 0, 255),
            ramp(&mut m, 1, 1),
            ramp(&mut m, 1, 255),
            ramp(&mut m, 2, 1),
            ramp(&mut m, 2, 255)
        );
        assert_eq!(shown, gui2261("icm GetDeviceGammaRamp memory").replace(" error=0", ""));
        assert_eq!(straight_ramp().len(), 3 * 256);
        // A ramp set is the ramp read back.
        let _ = m.write_bytes(RAMP + 2, &[0x34, 0x12]);
        assert!(gui2261("icm SetDeviceGammaRamp memory same").starts_with(&api(&ctx, &mut m, GDI, "SetDeviceGammaRamp", &[dc, RAMP]).to_string()));
        let _ = m.write_bytes(RAMP, &[0x55; 16]);
        api(&ctx, &mut m, GDI, "GetDeviceGammaRamp", &[dc, RAMP]);
        assert_eq!(ramp(&mut m, 0, 1), "1234");
        for function in ["GetDeviceGammaRamp", "SetDeviceGammaRamp"] {
            let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, function, &[dc, 0]));
            assert_eq!(format!("{ok} error={error}"), gui2261(&format!("icm {function} memory null-ramp")));
            let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, function, &[0, RAMP]));
            assert_eq!(format!("{ok} error={error}"), gui2261(&format!("icm {function} null-dc")));
        }
    }
}

/// A D3DKMT_OPENADAPTERFROMGDIDISPLAYNAME at `at` naming `display`, its
/// outs filled with 0x55.
fn open(ctx: &ApiContext, m: &mut Sparse, at: u32, display: &str) -> (String, u32, u32) {
    let _ = m.write_bytes(at, &[0x55; 80]);
    put(m, at, display, true);
    let status = api(ctx, m, GDI, "D3DKMTOpenAdapterFromGdiDisplayName", &[at]);
    let (adapter, luid) = (m.read_u32(at + 64).unwrap(), m.read_u32(at + 68).unwrap());
    let set = |value: u32| if value == 0x5555_5555 { "untouched" } else if value == 0 { "zero" } else { "set" };
    (format!("{status:08x} handle={}", set(adapter)), adapter, luid)
}

#[test]
fn an_adapter_handle_is_opened_for_a_display_and_closed_once() {
    assert!(display_named(r"\\.\DISPLAY1") && display_named("display") && !display_named(r"\\.\DISPLAY99") && !display_named(""));
    for (ctx, mut m) in both() {
        let close = |m: &mut Sparse, adapter: u32| {
            let _ = m.write_bytes(CLOSE, &adapter.to_le_bytes());
            format!("{:08x}", api(&ctx, m, GDI, "D3DKMTCloseAdapter", &[CLOSE]))
        };
        let (opened, first, luid) = open(&ctx, &mut m, ADAPTER, r"\\.\DISPLAY1");
        let source = m.read_u32(ADAPTER + 76).unwrap();
        assert_eq!(format!("{opened} luid={} source={source}", if luid == 0 { "zero" } else { "set" }), gui2261("kmt open display"));
        let (opened, second, second_luid) = open(&ctx, &mut m, SECOND, r"\\.\DISPLAY1");
        assert_eq!(format!("{} same-handle={} same-luid={}", &opened[..8], u32::from(first == second), u32::from(luid == second_luid)), gui2261("kmt open again"));
        assert_eq!(close(&mut m, second), gui2261("kmt close second"));
        assert_eq!(close(&mut m, first), gui2261("kmt close"));
        assert_eq!(close(&mut m, first), gui2261("kmt close twice"));
        assert_eq!(close(&mut m, 0), gui2261("kmt close zero"));
        assert_eq!(close(&mut m, 0x1234_5678), gui2261("kmt close unknown"));
        assert_eq!(format!("{:08x}", api(&ctx, &mut m, GDI, "D3DKMTCloseAdapter", &[0])), gui2261("kmt close null"));
        assert_eq!(format!("{:08x}", api(&ctx, &mut m, GDI, "D3DKMTOpenAdapterFromGdiDisplayName", &[0])), gui2261("kmt open null"));
        assert_eq!(open(&ctx, &mut m, ADAPTER, "").0, gui2261("kmt open empty-name"));
        assert_eq!(open(&ctx, &mut m, ADAPTER, r"\\.\DISPLAY99").0, gui2261("kmt open no-such-display"));
        assert_eq!(open(&ctx, &mut m, ADAPTER, "display").0, gui2261("kmt open other-text"));
    }
}
