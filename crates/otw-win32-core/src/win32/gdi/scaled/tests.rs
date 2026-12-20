//! Blits in scaled mappings (#1035), replayed from what Windows drew:
//! `scripts/windows-oracle/caps1032.c blit`, run 50516154052 of
//! bkielbasa/otw on Windows Server 2025 (10.0.26100) and Server 2022
//! (10.0.20348), which printed the same; kept as
//! `testdata/caps1032-blit-windows.txt`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{nt6::testing::Sparse, ApiContext, GuestMemory},
};

const BW: i32 = 200;
const SW: i32 = 64;
const BMI: u32 = 0x00F0_0000;
const SRC_BMI: u32 = 0x00F0_0200;
const OUT_BITS: u32 = 0x00F0_0100;
const POINTS: u32 = 0x00F0_0400;
/// The source's pixels, for StretchDIBits and SetDIBitsToDevice.
const SRC_PIXELS: u32 = 0x0100_0000;
/// The destination's pixels as GetDIBits gives them.
const PIXELS: u32 = 0x0200_0000;
const BLEND: u32 = 0x00FF_0000;

fn call(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    call(ctx, memory, "GDI32.dll", name, args)
}

/// A BITMAPINFO of a top-down 32-bit DIB `size` square, at `va`.
fn bitmap_info(memory: &mut Sparse, va: u32, size: i32) {
    let mut bmi: Vec<u8> = [40u32, size as u32, (-size) as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
    bmi.extend(1u16.to_le_bytes());
    bmi.extend(32u16.to_le_bytes());
    bmi.extend([0u8; 24]);
    memory.write_bytes(va, &bmi);
}

/// A memory DC with a top-down 32-bit DIB section `size` square, and
/// the section.
fn section(ctx: &ApiContext, memory: &mut Sparse, size: i32, bmi: u32) -> (u32, u32) {
    let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    bitmap_info(memory, bmi, size);
    let bitmap = gdi(ctx, memory, "CreateDIBSection", &[dc, bmi, 0, OUT_BITS, 0, 0]);
    gdi(ctx, memory, "SelectObject", &[dc, bitmap]);
    (dc, bitmap)
}

/// A mapping of the probe's: (window origin, window extent, viewport
/// origin, viewport extent, the source's viewport origin).
type Mapping = ((i32, i32), (i32, i32), (i32, i32), (i32, i32), (i32, i32));

fn mapping(name: &str) -> Mapping {
    match name {
        "x1.5y2.5" => ((0, 0), (20, 20), (0, 0), (30, 50), (0, 0)),
        "x2y3" => ((0, 0), (1, 1), (0, 0), (2, 3), (0, 0)),
        "x4/3y9/7" => ((1, 2), (3, 7), (5, 6), (4, 9), (5, 6)),
        "yflip" => ((0, 0), (20, 20), (0, 190), (30, -50), (0, 60)),
        "xflip" => ((0, 0), (20, 20), (190, 0), (-30, 50), (60, 0)),
        "x0.5y0.75" => ((0, 0), (4, 4), (10, 10), (2, 3), (10, 10)),
        other => panic!("mapping {other}"),
    }
}

fn set_map(ctx: &ApiContext, m: &mut Sparse, dc: u32, map: Mapping, source: bool) {
    let (wo, we, vo, ve, svo) = map;
    let vo = if source { svo } else { vo };
    gdi(ctx, m, "SetMapMode", &[dc, 8]);
    gdi(ctx, m, "SetWindowOrgEx", &[dc, wo.0 as u32, wo.1 as u32, 0]);
    gdi(ctx, m, "SetWindowExtEx", &[dc, we.0 as u32, we.1 as u32, 0]);
    gdi(ctx, m, "SetViewportExtEx", &[dc, ve.0 as u32, ve.1 as u32, 0]);
    gdi(ctx, m, "SetViewportOrgEx", &[dc, vo.0 as u32, vo.1 as u32, 0]);
}

fn unmap(ctx: &ApiContext, m: &mut Sparse, dc: u32) {
    gdi(ctx, m, "SetMapMode", &[dc, 1]);
    gdi(ctx, m, "SetWindowOrgEx", &[dc, 0, 0, 0]);
    gdi(ctx, m, "SetViewportOrgEx", &[dc, 0, 0, 0]);
}

struct Bench {
    ctx: ApiContext,
    m: Sparse,
    dc: u32,
    bitmap: u32,
    src: u32,
    mask: u32,
}

impl Bench {
    fn new() -> Bench {
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let (src, src_bitmap) = section(&ctx, &mut m, SW, SRC_BMI);
        let pixels: Vec<u8> = (0..SW * SW).flat_map(|i| (((i % SW) << 16 | (i / SW) << 8 | 1) as u32).to_le_bytes()).collect();
        m.write_bytes(SRC_PIXELS, &pixels);
        gdi(&ctx, &mut m, "SetDIBits", &[src, src_bitmap, 0, SW as u32, SRC_PIXELS, SRC_BMI, 0]);
        let (dc, bitmap) = section(&ctx, &mut m, BW, BMI);
        let mask = gdi(&ctx, &mut m, "CreateBitmap", &[SW as u32, SW as u32, 1, 1, 0]);
        let mask_dc = gdi(&ctx, &mut m, "CreateCompatibleDC", &[0]);
        gdi(&ctx, &mut m, "SelectObject", &[mask_dc, mask]);
        gdi(&ctx, &mut m, "PatBlt", &[mask_dc, 0, 0, SW as u32, SW as u32, 0x00FF_0062]);
        gdi(&ctx, &mut m, "DeleteDC", &[mask_dc]);
        let brush = gdi(&ctx, &mut m, "CreateSolidBrush", &[0x0080_0000]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, brush]);
        Bench { ctx, m, dc, bitmap, src, mask }
    }

    fn clear(&mut self) {
        let dc = self.dc;
        self.gdi("PatBlt", &[dc, 0, 0, BW as u32, BW as u32, 0x00FF_0062]);
    }

    fn gdi(&mut self, name: &str, args: &[u32]) -> u32 {
        gdi(&self.ctx, &mut self.m, name, args)
    }

    fn call(&mut self, which: &str) -> u32 {
        let (dc, src) = (self.dc, self.src);
        match which {
            "PatBlt" => self.gdi("PatBlt", &[dc, 3, 5, 11, 9, 0x00F0_0021]),
            "BitBlt" => self.gdi("BitBlt", &[dc, 3, 5, 11, 9, src, 2, 3, 0x00CC_0020]),
            "StretchBlt" => self.gdi("StretchBlt", &[dc, 3, 5, 11, 9, src, 2, 3, 7, 5, 0x00CC_0020]),
            "StretchBlt-negh" => self.gdi("StretchBlt", &[dc, 3, 14, 11, (-9i32) as u32, src, 2, 3, 7, 5, 0x00CC_0020]),
            "MaskBlt" => {
                let mask = self.mask;
                self.gdi("MaskBlt", &[dc, 3, 5, 11, 9, src, 2, 3, mask, 0, 0, 0xCCCC_0020])
            }
            "PlgBlt" => {
                let points: Vec<u8> = [3u32, 5, 14, 5, 3, 14].iter().flat_map(|v| v.to_le_bytes()).collect();
                self.m.write_bytes(POINTS, &points);
                self.gdi("PlgBlt", &[dc, POINTS, src, 2, 3, 7, 5, 0, 0, 0])
            }
            "TransparentBlt" => self.gdi("GdiTransparentBlt", &[dc, 3, 5, 11, 9, src, 2, 3, 7, 5, 0x00FE_FEFE]),
            "AlphaBlend" => self.gdi("GdiAlphaBlend", &[dc, 3, 5, 11, 9, src, 2, 3, 7, 5, BLEND]),
            "StretchDIBits" => {
                (self.gdi("StretchDIBits", &[dc, 3, 5, 11, 9, 2, 3, 7, 5, SRC_PIXELS, SRC_BMI, 0, 0x00CC_0020]) != 0) as u32
            }
            "SetDIBitsToDevice" => {
                (self.gdi("SetDIBitsToDevice", &[dc, 3, 5, 11, 9, 2, 3, 0, SW as u32, SRC_PIXELS, SRC_BMI, 0]) != 0) as u32
            }
            "OffsetClipRgn" => {
                let region = self.gdi("CreateRectRgn", &[20, 20, 60, 60]);
                self.gdi("SelectClipRgn", &[dc, region]);
                self.gdi("DeleteObject", &[region]);
                (self.gdi("OffsetClipRgn", &[dc, 4, 6]) != 0) as u32
            }
            other => panic!("call {other}"),
        }
    }

    /// What the probe prints of the destination: its painted box and
    /// count, and where its top row's and left column's pixels came from.
    fn report(&mut self, sourced: bool) -> String {
        let (dc, bitmap) = (self.dc, self.bitmap);
        self.gdi("GetDIBits", &[dc, bitmap, 0, BW as u32, PIXELS, BMI, 0]);
        let bytes = self.m.read_bytes(PIXELS, (BW * BW * 4) as usize).unwrap();
        let px = |x: i32, y: i32| u32::from_le_bytes(bytes[((y * BW + x) * 4) as usize..][..4].try_into().unwrap()) & 0xFF_FFFF;
        let (mut l, mut t, mut r, mut b, mut n) = (BW, BW, -1, -1, 0);
        for y in 0..BW {
            for x in 0..BW {
                if px(x, y) != 0xFF_FFFF {
                    n += 1;
                    (l, t, r, b) = (l.min(x), t.min(y), r.max(x), b.max(y));
                }
            }
        }
        if n == 0 {
            return " nothing".into();
        }
        let mut out = format!(" box {l} {t} {} {} n {n}", r + 1, b + 1);
        if sourced {
            let from = |p: u32| if p & 0xFF == 1 { format!(" {},{}", (p >> 16) & 0xFF, (p >> 8) & 0xFF) } else { " -".into() };
            out += "\n  top";
            for x in l..=r {
                out += &from(px(x, t));
            }
            out += "\n  left";
            for y in t..=b {
                out += &from(px(l, y));
            }
        }
        out
    }

    /// One line of the probe's: the call in the mapping on `variant`'s
    /// DCs, as it prints it.
    fn case(&mut self, which: &str, map: &str, variant: &str) -> String {
        self.clear();
        let (dc, src) = (self.dc, self.src);
        let mapped = (map != "text").then(|| mapping(map));
        if let Some(map) = mapped {
            if variant != "source" {
                set_map(&self.ctx, &mut self.m, dc, map, false);
            }
            if variant != "dest" {
                set_map(&self.ctx, &mut self.m, src, map, true);
            }
        }
        let ret = self.call(which);
        unmap(&self.ctx, &mut self.m, dc);
        unmap(&self.ctx, &mut self.m, src);
        if which == "OffsetClipRgn" {
            self.gdi("PatBlt", &[dc, 0, 0, BW as u32, BW as u32, 0x00F0_0021]);
            self.gdi("SelectClipRgn", &[dc, 0]);
        }
        let sourced = which != "PatBlt" && which != "OffsetClipRgn";
        format!("blit {which} {map} {variant} ret {}{}", (ret != 0) as u32, self.report(sourced))
    }
}

/// Each blit of the probe's lands where Windows put it, from the source
/// pixels Windows took.
#[test]
fn blits_in_scaled_mappings_are_where_windows_puts_them() {
    let text = include_str!("../../testdata/caps1032-blit-windows.txt");
    let mut cases: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.starts_with("blit ") {
            cases.push(line.into());
        } else {
            let last = cases.last_mut().unwrap();
            last.push('\n');
            last.push_str(line);
        }
    }
    let mut bench = Bench::new();
    let mut wrong = Vec::new();
    for want in &cases {
        let f: Vec<&str> = want.split(' ').collect();
        let got = bench.case(f[1], f[2], f[3].lines().next().unwrap());
        if &got != want {
            wrong.push(format!("windows:\n{want}\notw:\n{got}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// The rules the replay above pins, one by one (Windows' numbers from
/// the same run).
#[test]
fn a_mapped_point_is_rounded_and_an_extent_is_its_corners_difference() {
    let mut bench = Bench::new();
    // x 1.5, y 2.5: 3 is 4.5, so 5; 5 is 12.5, so 13; the far corner 21, 35.
    assert_eq!(bench.case("PatBlt", "x1.5y2.5", "dest"), "blit PatBlt x1.5y2.5 dest ret 1 box 5 13 21 35 n 352");
    // y flipped: from 177.5 (178) up to 155, PatBlt's rectangle normalised.
    assert_eq!(bench.case("PatBlt", "yflip", "dest"), "blit PatBlt yflip dest ret 1 box 5 155 21 178 n 368");
    // A flipped StretchBlt destination is reflected and one further on.
    assert!(bench.case("StretchBlt", "xflip", "dest").starts_with("blit StretchBlt xflip dest ret 1 box 170 13 187 35 n 374\n  top 8,3 8,3 7,3"));
    // SetDIBitsToDevice: the point mapped, the size kept; ySrc from the bottom.
    assert!(bench.case("SetDIBitsToDevice", "x2y3", "dest").starts_with("blit SetDIBitsToDevice x2y3 dest ret 1 box 6 15 17 24 n 99\n  top 2,52"));
    // OffsetClipRgn: 4, 6 by x 0.5 and y 0.75 is 2, 5 (4.5 rounded up).
    assert_eq!(bench.case("OffsetClipRgn", "x0.5y0.75", "dest"), "blit OffsetClipRgn x0.5y0.75 dest ret 1 box 22 25 62 65 n 1600");
    // A BitBlt from a DC that maps its size larger stretches (shrinks) it.
    assert!(bench.case("BitBlt", "x2y3", "source").starts_with("blit BitBlt x2y3 source ret 1 box 3 5 14 14 n 99"));
    // TransparentBlt and AlphaBlend fail on a flipped source.
    assert_eq!(bench.case("TransparentBlt", "xflip", "source"), "blit TransparentBlt xflip source ret 0 nothing");
    assert_eq!(bench.case("AlphaBlend", "yflip", "both"), "blit AlphaBlend yflip both ret 0 nothing");
}

/// caps1032b `plg` (#1045): PlgBlt, TransparentBlt and StretchBlt of
/// sources 3 to 8 square onto 1 to 24 square in seven mappings of the
/// destination (flips, fractional scales): where they land and which
/// source pixels their top row and left column take. (672 cases a call,
/// in three tests that run side by side: in one they took 5-9 s, #937.)
#[test]
fn plg_blits_take_windows_source_pixels() {
    blits_take_windows_source_pixels("PlgBlt");
}

#[test]
fn transparent_blits_take_windows_source_pixels() {
    blits_take_windows_source_pixels("TransparentBlt");
}

#[test]
fn stretch_blits_take_windows_source_pixels() {
    blits_take_windows_source_pixels("StretchBlt");
}

/// The `plg` cases of `call`.
fn blits_take_windows_source_pixels(call: &str) {
    let text = include_str!("../../testdata/caps1032b-plg-windows.txt");
    let mut cases: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.starts_with("plg ") {
            cases.push(line.into());
        } else {
            let last = cases.last_mut().unwrap();
            last.push('\n');
            last.push_str(line);
        }
    }
    cases.retain(|case| case.split(' ').nth(1) == Some(call));
    assert_eq!(cases.len(), 672, "{call}");
    let mut bench = Bench::new();
    let mut wrong = Vec::new();
    for want in &cases {
        let f: Vec<&str> = want.split(' ').collect();
        let (map, w, sw): (&str, i32, i32) = (f[2], f[3].parse().unwrap(), f[5].parse().unwrap());
        let (we, ve, vo) = match map {
            "text" => ((1, 1), (1, 1), (0, 0)),
            "x1.5" => ((2, 2), (3, 3), (0, 0)),
            "x4/3" => ((3, 3), (4, 4), (0, 0)),
            "x0.5" => ((2, 2), (1, 1), (0, 0)),
            "xflip" => ((1, 1), (-1, 1), (190, 0)),
            "yflip" => ((1, 1), (1, -1), (0, 190)),
            "xflip1.5" => ((2, 2), (-3, 3), (190, 0)),
            other => panic!("map {other}"),
        };
        bench.clear();
        let (dc, src) = (bench.dc, bench.src);
        set_map(&bench.ctx, &mut bench.m, dc, ((0, 0), we, vo, ve, (0, 0)), false);
        let ret = match call {
            "PlgBlt" => {
                let points: Vec<u8> = [3, 5, 3 + w, 5, 3, 5 + w].iter().flat_map(|v: &i32| v.to_le_bytes()).collect();
                bench.m.write_bytes(POINTS, &points);
                bench.gdi("PlgBlt", &[dc, POINTS, src, 2, 3, sw as u32, sw as u32, 0, 0, 0])
            }
            "TransparentBlt" => bench.gdi("GdiTransparentBlt", &[dc, 3, 5, w as u32, w as u32, src, 2, 3, sw as u32, sw as u32, 0x00FE_FEFE]),
            _ => bench.gdi("StretchBlt", &[dc, 3, 5, w as u32, w as u32, src, 2, 3, sw as u32, sw as u32, 0x00CC_0020]),
        };
        unmap(&bench.ctx, &mut bench.m, dc);
        let got = format!("plg {call} {map} {w} from {sw} ret {}{}", (ret != 0) as u32, bench.report(true));
        if &got != want {
            wrong.push(format!("windows:\n{want}\notw:\n{got}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} differ:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}
