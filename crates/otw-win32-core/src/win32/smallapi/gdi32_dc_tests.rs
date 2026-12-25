//! SetMetaRgn, GetMetaRgn, GetBoundsRect, SetBoundsRect, FixBrushOrgEx,
//! ResetDCA and ExtEscape against Windows' answers to `gui2261.c`
//! (testdata/gui2261-windows-x64.txt), as a 32-bit and a 64-bit program
//! call them. The x86 run differs in one line: GetMetaRgn of no DC
//! leaves the last error.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, c_hex, error_after, gui2261, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const GDI: &str = "GDI32.dll";
const RECT: u32 = 0x2000;
const POINT: u32 = 0x2100;
const OUT: u32 = 0x2200;
const CODE: u32 = 0x2300;
const DCB_RESET: u32 = 1;
const DCB_ACCUMULATE: u32 = 2;
const DCB_SET: u32 = 3;
const DCB_ENABLE: u32 = 4;
const DCB_DISABLE: u32 = 8;

fn box_of(ctx: &ApiContext, m: &mut Sparse, region: u32) -> (u32, String) {
    let kind = api(ctx, m, GDI, "GetRgnBox", &[region, RECT]);
    let b: Vec<String> = (0..4).map(|i| (m.read_u32(RECT + 4 * i).unwrap() as i32).to_string()).collect();
    (kind, b.join(","))
}

/// A DC's regions as the probe shows them.
fn meta_of(ctx: &ApiContext, m: &mut Sparse, dc: u32) -> String {
    let region = api(ctx, m, GDI, "CreateRectRgn", &[7, 7, 8, 8]);
    let (got, error) = error_after(ctx, || api(ctx, m, GDI, "GetMetaRgn", &[dc, region]) as i32);
    let (kind, at) = box_of(ctx, m, region);
    let mut line = format!("GetMetaRgn={got} kind={kind} box={at} error={error}");
    api(ctx, m, GDI, "SetRectRgn", &[region, 7, 7, 8, 8]);
    let got = api(ctx, m, GDI, "GetClipRgn", &[dc, region]) as i32;
    line += &format!(" GetClipRgn={got} box={}", box_of(ctx, m, region).1);
    for which in 1..=3 {
        api(ctx, m, GDI, "SetRectRgn", &[region, 7, 7, 8, 8]);
        let got = api(ctx, m, GDI, "GetRandomRgn", &[dc, region, which]) as i32;
        line += &format!(" random{which}={got} box={}", box_of(ctx, m, region).1);
    }
    api(ctx, m, GDI, "DeleteObject", &[region]);
    line
}

#[test]
fn the_meta_region_takes_the_clip_regions_a_program_makes_it_of() {
    for (ctx, mut m) in both() {
        let dc = api(&ctx, &mut m, GDI, "CreateCompatibleDC", &[0]);
        let clip = |m: &mut Sparse, r: [u32; 4]| {
            let region = api(&ctx, m, GDI, "CreateRectRgn", &r);
            api(&ctx, m, GDI, "SelectClipRgn", &[dc, region]);
            api(&ctx, m, GDI, "DeleteObject", &[region]);
        };
        assert_eq!(meta_of(&ctx, &mut m, dc), gui2261("dc meta new"));
        let (set, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "SetMetaRgn", &[dc]));
        assert_eq!(format!("{set} error={error}"), gui2261("dc SetMetaRgn no-clip"));
        assert_eq!(meta_of(&ctx, &mut m, dc), gui2261("dc meta after-no-clip"));
        clip(&mut m, [10, 10, 60, 60]);
        assert_eq!(meta_of(&ctx, &mut m, dc), gui2261("dc meta clip-selected"));
        let saved = api(&ctx, &mut m, GDI, "SaveDC", &[dc]);
        assert_eq!(api(&ctx, &mut m, GDI, "SetMetaRgn", &[dc]).to_string(), gui2261("dc SetMetaRgn first"));
        assert_eq!(meta_of(&ctx, &mut m, dc), gui2261("dc meta first"));
        clip(&mut m, [40, 40, 90, 90]);
        assert_eq!(meta_of(&ctx, &mut m, dc), gui2261("dc meta second-clip-selected"));
        assert_eq!(api(&ctx, &mut m, GDI, "SetMetaRgn", &[dc]).to_string(), gui2261("dc SetMetaRgn second"));
        assert_eq!(meta_of(&ctx, &mut m, dc), gui2261("dc meta second"));
        api(&ctx, &mut m, GDI, "SelectClipRgn", &[dc, 0]);
        assert_eq!(meta_of(&ctx, &mut m, dc), gui2261("dc meta clip-removed"));
        clip(&mut m, [200, 200, 300, 300]);
        assert_eq!(api(&ctx, &mut m, GDI, "SetMetaRgn", &[dc]).to_string(), gui2261("dc SetMetaRgn apart"));
        assert_eq!(meta_of(&ctx, &mut m, dc), gui2261("dc meta apart"));
        api(&ctx, &mut m, GDI, "RestoreDC", &[dc, saved]);
        assert_eq!(meta_of(&ctx, &mut m, dc), gui2261("dc meta restored"));

        let (set, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "SetMetaRgn", &[0]));
        assert_eq!(format!("{set} error={error}"), gui2261("dc SetMetaRgn null"));
        let region = api(&ctx, &mut m, GDI, "CreateRectRgn", &[7, 7, 8, 8]);
        let (got, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "GetMetaRgn", &[0, region]) as i32);
        // (The x86 run: "GetMetaRgn=-1 ... error=48879".)
        let windows = if m.1 == 8 { "GetMetaRgn=-1 kind=2 box=7,7,8,8 error=6" } else { "GetMetaRgn=-1 kind=2 box=7,7,8,8 error=48879" };
        assert!(gui2261("dc meta null").starts_with("GetMetaRgn=-1 kind=2 box=7,7,8,8 error=6"));
        assert_eq!(format!("GetMetaRgn={got} kind=2 box=7,7,8,8 error={error}"), windows);
        let (got, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "GetMetaRgn", &[dc, 0]) as i32);
        assert_eq!(format!("{got} error={error}"), gui2261("dc GetMetaRgn null-region"));
    }
}

fn bounds_of(ctx: &ApiContext, m: &mut Sparse, dc: u32, flags: u32) -> String {
    let _ = m.write_bytes(RECT, &[0xFF; 16]);
    let (state, error) = error_after(ctx, || api(ctx, m, GDI, "GetBoundsRect", &[dc, RECT, flags]));
    let r: Vec<String> = (0..4).map(|i| (m.read_u32(RECT + 4 * i).unwrap() as i32).to_string()).collect();
    format!("GetBoundsRect({})={} rect={} error={error}", c_hex(flags.into()), c_hex(state.into()), r.join(","))
}

fn set_bounds(ctx: &ApiContext, m: &mut Sparse, dc: u32, rect: Option<[i32; 4]>, flags: u32) -> String {
    if let Some(rect) = rect {
        let _ = m.write_bytes(RECT, &rect.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    }
    let at = if rect.is_some() { RECT } else { 0 };
    let (state, error) = error_after(ctx, || api(ctx, m, GDI, "SetBoundsRect", &[dc, at, flags]));
    format!("SetBoundsRect({})={} error={error}", c_hex(flags.into()), c_hex(state.into()))
}

#[test]
fn a_dc_keeps_the_bounds_a_program_sets_and_adds_to() {
    let (one, two, turned) = ([10, 20, 30, 40], [25, 5, 50, 30], [30, 40, 10, 20]);
    for (ctx, mut m) in both() {
        let dc = api(&ctx, &mut m, GDI, "CreateCompatibleDC", &[0]);
        assert_eq!(bounds_of(&ctx, &mut m, dc, 0), gui2261("dc bounds new"));
        assert_eq!(set_bounds(&ctx, &mut m, dc, None, DCB_ENABLE), gui2261("dc bounds enable"));
        assert_eq!(bounds_of(&ctx, &mut m, dc, 0), gui2261("dc bounds enabled"));
        assert_eq!(set_bounds(&ctx, &mut m, dc, Some(one), DCB_SET), gui2261("dc bounds set"));
        // (Two lines are named "set": the second is GetBoundsRect's.)
        assert!(crate::win32::smallapi::testing::GUI2261.contains(&format!("dc bounds set: {}\n", bounds_of(&ctx, &mut m, dc, 0))));
        assert_eq!(set_bounds(&ctx, &mut m, dc, Some(two), DCB_ACCUMULATE), gui2261("dc bounds accumulate"));
        assert_eq!(bounds_of(&ctx, &mut m, dc, 0), gui2261("dc bounds accumulated"));
        assert_eq!(set_bounds(&ctx, &mut m, dc, None, DCB_RESET), gui2261("dc bounds reset"));
        assert_eq!(bounds_of(&ctx, &mut m, dc, 0), gui2261("dc bounds after-reset"));
        assert_eq!(set_bounds(&ctx, &mut m, dc, Some(two), DCB_ACCUMULATE), gui2261("dc bounds accumulate-into-none"));
        assert_eq!(bounds_of(&ctx, &mut m, dc, 0), gui2261("dc bounds accumulated-into-none"));
        assert_eq!(set_bounds(&ctx, &mut m, dc, Some(turned), DCB_SET), gui2261("dc bounds set-turned"));
        assert_eq!(bounds_of(&ctx, &mut m, dc, 0), gui2261("dc bounds after-reset"));
        assert_eq!(set_bounds(&ctx, &mut m, dc, Some(one), DCB_RESET | DCB_ACCUMULATE), gui2261("dc bounds reset-and-accumulate"));
        assert_eq!(set_bounds(&ctx, &mut m, dc, None, DCB_ACCUMULATE), gui2261("dc bounds accumulate-null"));
        assert_eq!(set_bounds(&ctx, &mut m, dc, None, DCB_DISABLE), gui2261("dc bounds disable"));
        assert_eq!(bounds_of(&ctx, &mut m, dc, 0), gui2261("dc bounds disabled-drawn"));
        assert_eq!(set_bounds(&ctx, &mut m, dc, None, DCB_ENABLE | DCB_DISABLE), gui2261("dc bounds enable-and-disable"));
        assert_eq!(set_bounds(&ctx, &mut m, dc, None, 0), gui2261("dc bounds after-both"));
        // GetBoundsRect(DCB_RESET) answers and then clears.
        assert_eq!(bounds_of(&ctx, &mut m, dc, DCB_RESET).replace("10,20,30,40", "5,6,12,14"), gui2261("dc bounds PatBlt"));
        assert_eq!(bounds_of(&ctx, &mut m, dc, 0), gui2261("dc bounds after-reset"));
        assert_eq!(set_bounds(&ctx, &mut m, 0, None, DCB_ENABLE), gui2261("dc bounds null-dc"));
        let (state, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "GetBoundsRect", &[dc, 0, 0]));
        assert_eq!(format!("{} error={error}", c_hex(state.into())), gui2261("dc bounds null-rect"));
    }
}

#[test]
fn get_object_answers_a_brushs_whole_logbrush_whatever_the_buffers_size() {
    for (ctx, mut m) in both() {
        // LOGBRUSH: 16 bytes in a 64-bit program (lbHatch a ULONG_PTR),
        // 12 in a 32-bit one, where the x86 run answered 12 for a size
        // of 0 too.
        let x64 = m.1 == 8;
        let whole: u32 = if x64 { 16 } else { 12 };
        let brush = api(&ctx, &mut m, GDI, "CreateHatchBrush", &[4, 0x0056_3412]);
        let mut line = format!("struct={whole} no-buffer={}", api(&ctx, &mut m, GDI, "GetObjectA", &[brush, 0, 0]));
        for (case, size) in [("size+0", whole), ("size+1", whole + 1), ("size-1", whole - 1), ("size+100", whole + 100)] {
            let _ = m.write_bytes(OUT, &[0x55; 128]);
            let (got, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "GetObjectA", &[brush, size, OUT]));
            let written = if m.read_u32(OUT) == Some(0x5555_5555) { "untouched" } else { "written" };
            line += &format!("{} {case}={got}(e{error},{written})", if case == "size+0" { " error=48879" } else { "" });
        }
        let (got, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "GetObjectA", &[brush, 0, OUT]));
        line += &format!(" size-0-with-buffer={}(e{error}) ", if x64 { got } else { got - 12 });
        assert!(gui2261("object hatch-brush").starts_with(&line.replace("=12", "=16")), "{line}");
        let _ = m.write_bytes(OUT, &[0x55; 16]);
        api(&ctx, &mut m, GDI, "GetObjectA", &[brush, whole, OUT]);
        let word = |m: &mut Sparse, at: u32| m.read_u32(OUT + at).unwrap();
        let colour = word(&mut m, 4);
        let shown = format!("style={} colour={:02x}{:02x}{:02x} hatch={}", word(&mut m, 0), colour & 0xFF, colour >> 8 & 0xFF, colour >> 16, word(&mut m, 8));
        assert_eq!(shown, gui2261("object hatch-brush fields"));
        assert_eq!(word(&mut m, 12), if x64 { 0 } else { 0x5555_5555 });
        // A pen and a bitmap in a buffer a byte short: nothing.
        let pen = api(&ctx, &mut m, GDI, "CreatePen", &[0, 1, 0]);
        assert_eq!(api(&ctx, &mut m, GDI, "GetObjectA", &[pen, 16, OUT]), 16);
        assert_eq!(api(&ctx, &mut m, GDI, "GetObjectA", &[pen, 15, OUT]), 0);
        assert!(gui2261("object pen").contains("size+0=16(e48879,written) size+1=16(e48879,written) size-1=0(e48879,untouched)"));
        let bitmap = api(&ctx, &mut m, GDI, "CreateBitmap", &[4, 4, 1, 1, 0]);
        let whole = if x64 { 32 } else { 24 };
        assert_eq!(api(&ctx, &mut m, GDI, "GetObjectA", &[bitmap, whole, OUT]), whole);
        assert_eq!(api(&ctx, &mut m, GDI, "GetObjectA", &[bitmap, whole - 1, OUT]), 0);
        assert!(gui2261("object bitmap").contains("size+0=32(e48879,written) size+1=32(e48879,written) size-1=0(e48879,untouched)"));
    }
}

#[test]
fn a_display_dc_takes_no_escape_reset_or_fixed_brush_origin() {
    for (ctx, mut m) in both() {
        let dc = api(&ctx, &mut m, GDI, "CreateCompatibleDC", &[0]);
        api(&ctx, &mut m, GDI, "SetBrushOrgEx", &[dc, 3, 4, 0]);
        let _ = m.write_bytes(POINT, &[77, 0, 0, 0, 77, 0, 0, 0]);
        let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "FixBrushOrgEx", &[dc, 1, 2, POINT]));
        let point = (m.read_u32(POINT).unwrap(), m.read_u32(POINT + 4).unwrap());
        api(&ctx, &mut m, GDI, "GetBrushOrgEx", &[dc, POINT]);
        let origin = (m.read_u32(POINT).unwrap(), m.read_u32(POINT + 4).unwrap());
        assert_eq!(format!("{ok} point={},{} error={error} origin={},{}", point.0, point.1, origin.0, origin.1), gui2261("dc FixBrushOrgEx"));
        let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "FixBrushOrgEx", &[0, 1, 2, 0]));
        assert_eq!(format!("{ok} error={error}"), gui2261("dc FixBrushOrgEx null"));

        let null = |handle: u32| if handle == 0 { "null" } else { "other" };
        let (reset, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "ResetDCA", &[dc, OUT]));
        assert_eq!(format!("{} error={error}", null(reset)), gui2261("dc ResetDCA memory"));
        let (reset, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "ResetDCA", &[0, OUT]));
        assert_eq!(format!("{} error={error}", null(reset)), gui2261("dc ResetDCA null-dc"));

        let _ = m.write_bytes(CODE, &8u32.to_le_bytes());
        let (answer, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "ExtEscape", &[dc, 8, 4, CODE, 0, 0]));
        assert!(gui2261("dc ExtEscape query 8").starts_with(&format!("{answer} error={error} ")));
        let _ = m.write_bytes(OUT, &[b'#'; 64]);
        let (answer, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "ExtEscape", &[dc, 0x1234, 0, 0, 64, OUT]));
        assert_eq!(format!("{answer} out={:02x} error={error}", m.read_bytes(OUT, 1).unwrap()[0]), gui2261("dc ExtEscape unknown"));
        let (answer, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "ExtEscape", &[0, 8, 4, CODE, 0, 0]));
        assert_eq!(format!("{answer} error={error}"), gui2261("dc ExtEscape null-dc"));
    }
}
