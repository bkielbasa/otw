//! GetCharWidthFloatW/A of a TrueType font give the advance in
//! sixteenths of a unit (#2210): Windows Server 2025 and 2022, 64- and
//! 32-bit alike, printed `gdi2210.c`'s lines in
//! `testdata/gdi2210-windows.txt` (run 51832224732): in a memory and a
//! screen DC, for Lucida Console, Consolas, Courier New, Arial and Tahoma
//! at -16 and -32, every character's float width is its GetCharWidth32
//! over 16 (Lucida Console -16's 'A': 10 pixels, 0.625), while
//! GetCharABCWidthsFloat's are whole units. mintty, Git for Windows'
//! terminal, makes its cells 16 times GetCharWidthFloatW of 'A' wide:
//! OTW's whole widths made them sixteen characters wide.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::{dc_with_font, dejavu_present, gdi};
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestMemory;

const WINDOWS: &str = include_str!("testdata/gdi2210-windows.txt");

fn value<'a>(line: &'a str, name: &str) -> &'a str {
    let field = line.split_whitespace().find(|w| w.starts_with(&format!("{name}="))).unwrap_or_else(|| panic!("{name}: {line}"));
    field.split_once(':').map(|(_, v)| v).unwrap_or_else(|| panic!("{line}"))
}

#[test]
fn windows_gives_a_truetype_fonts_float_widths_in_sixteenths() {
    let lines: Vec<&str> = WINDOWS.lines().filter(|l| l.starts_with("char mem ") || l.starts_with("char screen ")).collect();
    assert_eq!(lines.len(), 5 * 3 * 7);
    for line in lines {
        let float: f32 = value(line, "floatW").parse().unwrap();
        let whole: f32 = value(line, "width32").parse().unwrap();
        assert_eq!(float * 16.0, whole, "{line}");
        // The ABC widths are whole units: A + B + C is the advance.
        let abc: Vec<f32> = value(line, "abcfloat").split(',').map(|v| v.parse().unwrap()).collect();
        assert_eq!(abc.iter().sum::<f32>(), whole, "{line}");
    }
}

#[test]
fn otws_truetype_float_widths_are_sixteenths_of_the_whole_ones() {
    if !dejavu_present() {
        return;
    }
    let ctx = crate::win32::ApiContext::default();
    let mut memory = Sparse::new(4);
    for height in [-16, -32] {
        let hdc = dc_with_font(&ctx, &mut memory, height, "DejaVu Sans");
        assert_eq!(gdi(&ctx, &mut memory, "GetCharWidth32W", &[hdc, 'A' as u32, 'D' as u32, 0x400]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "GetCharWidthFloatW", &[hdc, 'A' as u32, 'D' as u32, 0x500]), 1);
        assert_eq!(gdi(&ctx, &mut memory, "GetCharABCWidthsFloatW", &[hdc, 'A' as u32, 'A' as u32, 0x600]), 1);
        let whole: Vec<i32> = memory.read_bytes(0x400, 16).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let float: Vec<f32> = memory.read_bytes(0x500, 16).unwrap().chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let abc: Vec<f32> = memory.read_bytes(0x600, 12).unwrap().chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        for (w, f) in whole.iter().zip(&float) {
            assert_eq!(*f, *w as f32 / 16.0, "height {height}");
        }
        assert_eq!(abc.iter().sum::<f32>(), whole[0] as f32, "the ABC widths stay whole");
    }
}
