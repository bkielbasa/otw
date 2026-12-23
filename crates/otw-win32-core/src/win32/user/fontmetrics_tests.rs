//! #1580: the fonts of SPI_SETNONCLIENTMETRICS against Windows Server
//! 2025 (`scripts/windows-oracle/spi1590.c` round `fonts`, run
//! 51343604689, `testdata/spi1590-windows.txt`): each SET of the probe
//! again (one font or one height changed from Windows' own), then what
//! SPI_GETNONCLIENTMETRICS and GetSystemMetrics answer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::framemetrics_tests::{call, context, numbers, DATA};
use super::super::*;
use super::*;
use crate::win32::{nt6::testing::Calls, ApiContext};

const ORACLE: &str = include_str!("../testdata/spi1590-windows.txt");

/// The probe's SET lines of round `fonts`.
fn sets() -> Vec<&'static str> {
    ORACLE.split("== spi1590 fonts ").nth(1).unwrap().lines().filter(|l| l.starts_with("== ") && l.contains(" r=1 ncm ")).collect()
}

/// A LOGFONTA of `face`, `height` and `weight`.
fn logfont(face: &str, height: i32, weight: i32) -> Vec<u8> {
    let mut font = vec![0u8; 60];
    font[0..4].copy_from_slice(&height.to_le_bytes());
    font[16..20].copy_from_slice(&weight.to_le_bytes());
    font[28..28 + face.len()].copy_from_slice(face.as_bytes());
    font
}

/// Windows' own NONCLIENTMETRICSA changed as the line's tag says.
fn changed(tag: &str) -> Vec<u8> {
    let mut ansi = nonclient_metrics(&ApiContext::default().shared.borrow().gui);
    let put = |ansi: &mut Vec<u8>, at: usize, value: i32| ansi[at..at + 4].copy_from_slice(&value.to_le_bytes());
    let words: Vec<&str> = tag.split(' ').collect();
    match words[0] {
        "cap" if words[1] == "size" => {
            let size = numbers(tag);
            put(&mut ansi, 16, size[0]);
            put(&mut ansi, 20, size[1]);
            ansi[24..84].copy_from_slice(&logfont("Segoe UI", -16, 400));
        }
        "cap" | "menu" | "small" => {
            let numbered = if words[0] == "cap" { 2 } else { 1 };
            let face = words[1..words.len() - numbered].join(" ");
            let height: i32 = words[words.len() - numbered].parse().unwrap();
            let weight = if words[0] == "cap" { words[words.len() - 1].parse().unwrap() } else { 400 };
            let at = match words[0] {
                "cap" => 24,
                "small" => 92,
                _ => 160,
            };
            ansi[at..at + 60].copy_from_slice(&logfont(&face, height, weight));
        }
        "icon" => {
            let height: i32 = words[2].parse().unwrap();
            for (part, at) in [("caption", 20), ("small", 88), ("menu", 156)] {
                if words[1] == part || words[1] == "all" {
                    put(&mut ansi, at, height);
                }
            }
        }
        _ => {}
    }
    ansi
}

/// OTW's answers after the SET as the probe prints them: the sizes, then
/// the metrics the line names.
fn shown(ctx: &ApiContext, memory: &mut Calls, ansi: &[u8], line: &str) -> String {
    memory.write_bytes(DATA, ansi).unwrap();
    assert_eq!(call(ctx, memory, "SystemParametersInfoA", &[0x2A, 344, DATA, 0]), 1, "{line}");
    memory.write_u32(DATA, 344).unwrap();
    assert_eq!(call(ctx, memory, "SystemParametersInfoA", &[0x29, 344, DATA, 0]), 1);
    let at = |memory: &mut Calls, o: u32| memory.read_u32(DATA + o).unwrap() as i32;
    let sizes = [16, 20, 84, 88, 152, 156].map(|o| at(memory, o));
    let indices: Vec<u32> = said_metrics(line).iter().map(|&(i, _)| i).collect();
    let metrics: Vec<String> = indices.iter().map(|&i| format!("{i}={}", call(ctx, memory, "GetSystemMetrics", &[i]) as i32)).collect();
    format!("caption={} x {} sm={} x {} menu={} x {} | {}", sizes[0], sizes[1], sizes[2], sizes[3], sizes[4], sizes[5], metrics.join(" "))
}

fn said_metrics(line: &str) -> Vec<(u32, i32)> {
    let rest = line.split(" sm 4=").nth(1).unwrap();
    let rest = format!("4={}", rest.split(" tm=").next().unwrap());
    rest.split(' ').map(|pair| {
        let (i, v) = pair.split_once('=').unwrap();
        (i.parse().unwrap(), v.parse().unwrap())
    }).collect()
}

fn said(line: &str) -> String {
    let sizes = line.split(" ncm ").nth(1).unwrap().split(" sm 4=").next().unwrap();
    let metrics: Vec<String> = said_metrics(line).iter().map(|(i, v)| format!("{i}={v}")).collect();
    format!("{sizes} | {}", metrics.join(" "))
}

/// The fonts whose letters OTW's GDI measures otherwise than Windows.
const KNOWN_WIDTHS: [&str; 3] = ["cap Tahoma 16 700", "cap Arial 16 400", "cap Arial 16 700"];

/// #1580: every SET of the probe: the heights raised by the fonts, the
/// caption's width with them, SM_CXMIN by the caption font's letters,
/// SM_CXMENUCHECK by the menu font, SM_CXSMICON by the caption's height.
#[test]
fn the_fonts_raise_the_heights_and_make_the_metrics_windows_does() {
    let (ctx, mut memory) = context();
    let mut wrong = Vec::new();
    let lines = sets();
    for line in &lines {
        let tag = line.trim_start_matches("== ").split(" r=").next().unwrap();
        let got = shown(&ctx, &mut memory, &changed(tag), line);
        // (OTW's GDI gives Tahoma bold and Arial asked for by a cell of 16
        // letters a pixel wider or narrower on average than Windows: #1711.)
        if got != said(line) && !KNOWN_WIDTHS.contains(&tag) {
            wrong.push(format!("{tag}:\n  OTW     {got}\n  Windows {}", said(line)));
        }
    }
    assert_eq!(lines.len(), 1 + 100 + 4 + 100 + 40 + 1);
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), lines.len(), wrong.join("\n"));
}

/// #1580: Windows' own fonts, measured as OTW measures them, are what
/// Windows' metrics come from (15 high, the letters 7 wide on average:
/// SM_CXMIN's 32 after a SET), and OTW draws them in its 13 pixel face.
#[test]
fn segoe_ui_9_measures_as_windows_own_metrics_say() {
    let ctx = ApiContext::default();
    let ansi = nonclient_metrics(&ctx.shared.borrow().gui);
    let fonts = nonclient_fonts(&ctx.shared.borrow(), &ansi);
    assert_eq!(fonts, [SYSTEM_FONT_MEASURE; 3]);
    assert_eq!(menu_check_of(SYSTEM_FONT_MEASURE), MENU_CHECK);
    assert_eq!(face_for(SYSTEM_FONT_MEASURE).height, crate::win32::gfx::pick_face(13, false).height);
    assert_eq!(FrameMetrics::default().min_track().0, 136, "before any SET");
}
