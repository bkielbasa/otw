//! Where a raster font's tmOverhang counts (#1486): DrawText's DT_CENTER,
//! DT_RIGHT, DT_WORDBREAK and DT_CALCRECT, the tabbed functions, and the
//! OPAQUE background of ExtTextOut with lpDx. `testdata/ovh1486-windows.txt`
//! is what scripts/windows-oracle/hfont1255.c round ovh1486 printed on
//! Windows Server 2025 (run 51212092545; Server 2022 the same): MS Sans
//! Serif and the System font at their strikes and twice up, regular,
//! bold, italic and bold italic. The controls' lines are replayed by
//! controls/overhang_label_tests.rs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::test_support::*;
use super::*;

const WINDOWS: &str = include_str!("testdata/ovh1486-windows.txt");

/// The cases the probe measured: face and height.
const CASES: [(&str, i32); 4] = [("MS Sans Serif", 13), ("MS Sans Serif", 26), ("System", 16), ("System", 32)];

const STYLES: [&str; 4] = ["regular", "bold", "italic", "bolditalic"];

/// Windows' lines of a case and style of a kind ("align", "wb", ...), each
/// from after the kind.
fn windows(face: &str, height: i32, style: &str, kind: &str) -> Vec<Vec<i32>> {
    let head = format!("ovh {face} h {height} style {style} {kind} ");
    let lines: Vec<Vec<i32>> = WINDOWS.lines().filter_map(|l| l.strip_prefix(&head)).map(numbers).collect();
    assert!(!lines.is_empty(), "{head}");
    lines
}

/// The numbers of a line, its words dropped.
fn numbers(line: &str) -> Vec<i32> {
    line.split(' ').filter_map(|w| w.parse().ok()).collect()
}

/// A LOGFONT of a case in a style.
fn logfont(face: &str, height: i32, style: &str) -> LogFont {
    let mut font = LogFont::named(face.as_bytes(), height, if style.starts_with("bold") { 700 } else { 400 });
    (font.charset, font.italic) = (1, style.ends_with("italic"));
    font
}

const W: i32 = 440;
const H: i32 = 128;
const TEXT: u32 = 0x900;
const RECT: u32 = 0xA80;
const DX: u32 = 0xC00;

/// A DC of a `W` by `H` section with a case's font selected, black text
/// on a white background, transparent.
struct Probe<'a> {
    ctx: &'a ApiContext,
    memory: &'a mut Reads,
    dc: u32,
    bits: u32,
    height: i32,
    overhang: i32,
}

impl<'a> Probe<'a> {
    fn new(ctx: &'a ApiContext, memory: &'a mut Reads, face: &str, height: i32, style: &str) -> Self {
        let (dc, bits) = section_dc(ctx, memory, W as u32, &vec![0x00FF_FFFF; (W * H) as usize], 0x1_0000);
        memory.write_bytes(0x200, &font::logfont_bytes(&logfont(face, height, style)));
        let handle = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
        gdi(ctx, memory, "SelectObject", &[dc, handle]);
        gdi(ctx, memory, "SetBkMode", &[dc, 1]);
        gdi(ctx, memory, "GetTextMetricsA", &[dc, 0xA00]);
        let tm = words(memory, 0xA00, 9);
        Probe { ctx, memory, dc, bits, height: tm[0] as i32, overhang: tm[8] as i32 }
    }

    fn fill(&mut self, colour: u32) {
        let bytes: Vec<u8> = (0..W * H).flat_map(|_| colour.to_le_bytes()).collect();
        self.memory.write_bytes(self.bits, &bytes);
    }

    /// The left and right (one past) of the pixels in rows `rows` that
    /// `differs` picks; -1 -1 for none.
    fn span(&mut self, rows: core::ops::Range<i32>, differs: impl Fn(u32) -> bool) -> (i32, i32) {
        let pixels = words(self.memory, self.bits, (W * H) as usize);
        let xs: Vec<i32> = rows.flat_map(|y| (0..W).map(move |x| (x, y))).filter(|&(x, y)| differs(pixels[(y * W + x) as usize] & 0xFF_FFFF)).map(|(x, _)| x).collect();
        (xs.iter().copied().min().unwrap_or(-1), xs.iter().copied().max().map_or(-1, |r| r + 1))
    }

    fn text(&mut self, text: &str) -> (u32, u32) {
        self.memory.write_bytes(TEXT, text.as_bytes());
        (TEXT, text.len() as u32)
    }

    fn extent(&mut self, text: &str) -> i32 {
        let (va, n) = self.text(text);
        gdi(self.ctx, self.memory, "GetTextExtentPoint32A", &[self.dc, va, n, 0xB00]);
        words(self.memory, 0xB00, 1)[0] as i32
    }

    fn user(&mut self, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(self.ctx, self.memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
    }

    /// DrawTextA of `text` in `rect` (left, top, right, bottom); the
    /// rectangle as it is after.
    fn draw_text(&mut self, text: &str, rect: [i32; 4], format: u32) -> [i32; 4] {
        let bytes: Vec<u8> = rect.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.memory.write_bytes(RECT, &bytes);
        let (va, n) = self.text(text);
        self.user("DrawTextA", &[self.dc, va, n, RECT, format]);
        let out = words(self.memory, RECT, 4);
        [out[0] as i32, out[1] as i32, out[2] as i32, out[3] as i32]
    }

    /// The ink's left in rows from `top` one line down.
    fn ink_left(&mut self, top: i32) -> i32 {
        let h = self.height;
        self.span(top..top + h, |p| p != 0xFF_FFFF).0
    }

    /// The ink's left of `text` drawn by TextOut at (8, 8), from 8.
    fn reference(&mut self, text: &str) -> i32 {
        self.fill(0xFF_FFFF);
        let (va, n) = self.text(text);
        gdi(self.ctx, self.memory, "TextOutA", &[self.dc, 8, 8, va, n]);
        self.ink_left(8) - 8
    }
}

const DT_CENTER: u32 = 0x1;
const DT_RIGHT: u32 = 0x2;
const DT_WORDBREAK: u32 = 0x10;
const DT_SINGLELINE: u32 = 0x20;
const DT_CALCRECT: u32 = 0x400;
const DT_NOPREFIX: u32 = 0x800;

/// OTW's numbers of the lines `drawtext_kinds` replays, as Windows
/// prints them: "align", "multi", "calc", "wb" and "wbnarrow".
fn drawtext_lines(probe: &mut Probe<'_>) -> Vec<(String, Vec<i32>)> {
    let (h, ov) = (probe.height, probe.overhang);
    let (refh, refi) = (probe.reference("Hello"), probe.reference("Hi"));
    let mut lines = Vec::new();
    for (left, width) in [(8, 200), (8, 201), (9, 200)] {
        for format in [0, DT_CENTER, DT_RIGHT] {
            probe.fill(0xFF_FFFF);
            probe.draw_text("Hello", [left, 8, left + width, 8 + 2 * h], format | DT_SINGLELINE | DT_NOPREFIX);
            lines.push((format!("align {left} {width} {format}"), vec![left, width, probe.ink_left(8) - refh]));
        }
    }
    for format in [DT_CENTER, DT_RIGHT] {
        probe.fill(0xFF_FFFF);
        probe.draw_text("Hello\nHi", [8, 8, 208, 8 + 3 * h], format | DT_NOPREFIX);
        lines.push((format!("multi {format}"), vec![probe.ink_left(8) - refh, probe.ink_left(8 + h) - refi]));
    }
    let one = probe.draw_text("Hello", [0; 4], DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
    let two = probe.draw_text("Hello\nHi", [0; 4], DT_CALCRECT | DT_NOPREFIX);
    let three = probe.draw_text("Hi\nHello\nab", [0; 4], DT_CALCRECT | DT_NOPREFIX);
    lines.push(("calc".into(), vec![one[2], two[2], two[3], three[2], three[3]]));
    let hw = probe.extent("Hello World");
    let wb: Vec<i32> = (-2..=ov + 2)
        .flat_map(|k| {
            let out = probe.draw_text("Hello World", [0, 0, hw + k, 0], DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
            [hw + k, out[3] / h, out[2]]
        })
        .collect();
    lines.push(("wb".into(), wb));
    let narrow = probe.extent("Hello") + ov;
    let out = probe.draw_text("Hello World", [0, 0, narrow, 0], DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
    lines.push(("wbnarrow".into(), vec![narrow, out[2], out[3]]));
    lines
}

/// Windows' numbers of the same lines (the origins of "align", the
/// format as a flag).
fn drawtext_windows(face: &str, height: i32, style: &str) -> Vec<Vec<i32>> {
    let mut lines: Vec<Vec<i32>> = windows(face, height, style, "align").into_iter().map(|l| vec![l[0], l[1], l[2]]).collect();
    lines.extend(windows(face, height, style, "multi"));
    for kind in ["calc", "wb", "wbnarrow"] {
        lines.extend(windows(face, height, style, kind));
    }
    lines
}

/// DrawText places a raster font's line by DT_CENTER and DT_RIGHT, breaks
/// it by DT_WORDBREAK and measures it by DT_CALCRECT with tmOverhang
/// counted once a line, as Windows does: every origin of "Hello" left,
/// centred and right in three rectangles, of "Hello\nHi" centred and
/// right, DT_CALCRECT of one, two and three lines, and where "Hello World"
/// breaks, in all 16 cases (1116 numbers, all).
#[test]
fn drawtext_counts_a_raster_fonts_overhang_once_a_line() {
    let (ctx, mut memory) = setup();
    let (mut checked, mut wrong) = (0, Vec::new());
    for (face, height) in CASES {
        for style in STYLES {
            let theirs = drawtext_windows(face, height, style);
            let ours = drawtext_lines(&mut Probe::new(&ctx, &mut memory, face, height, style));
            assert_eq!(ours.len(), theirs.len());
            for ((name, ours), theirs) in ours.iter().zip(&theirs) {
                if ours != theirs {
                    wrong.push(format!("{face} {height} {style} {name}: ours {ours:?} windows {theirs:?}"));
                }
                checked += ours.len();
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(checked, 1116);
}

/// GetTabbedTextExtent and TabbedTextOut count no overhang (MS Sans Serif
/// 13 bold's "Hello", 29, is 29), where DrawText's DT_EXPANDTABS counts it
/// once (its stops, 8 tmAveCharWidth apart, are not OTW's yet: #1497).
#[test]
fn the_tabbed_functions_count_no_overhang() {
    let (ctx, mut memory) = setup();
    let (mut checked, mut wrong) = (0, Vec::new());
    for (face, height) in CASES {
        for style in STYLES {
            let tabs =&windows(face, height, style, "tabs")[0];
            // calc W draw L R tte TAB ONE tto TAB L R ONE
            let theirs = [tabs[3], tabs[4], tabs[5], tabs[8]];
            let mut probe = Probe::new(&ctx, &mut memory, face, height, style);
            let tabbed = |probe: &mut Probe<'_>, name: &str, text: &str| {
                let (va, n) = probe.text(text);
                let args = if name == "TabbedTextOutA" { vec![probe.dc, 8, 8, va, n, 0, 0, 8] } else { vec![probe.dc, va, n, 0, 0] };
                probe.user(name, &args) & 0xFFFF
            };
            let ours = [
                tabbed(&mut probe, "GetTabbedTextExtentA", "ab\tHello"),
                tabbed(&mut probe, "GetTabbedTextExtentA", "Hello"),
                tabbed(&mut probe, "TabbedTextOutA", "ab\tHello"),
                tabbed(&mut probe, "TabbedTextOutA", "Hello"),
            ]
            .map(|v| v as i32);
            // A line with a tab: its stop is 8 base units, of the letters'
            // GetTextExtentPoint, the overhang once (#1498).
            for (i, (o, t)) in ours.iter().zip(&theirs).enumerate() {
                if o == t {
                    checked += 1;
                } else {
                    wrong.push(format!("{face} {height} {style} [{i}]: ours {o} windows {t}"));
                }
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(checked, 64);
}

/// The default tab stops of a raster font with an overhang: 8 times the
/// 52 letters' GetTextExtentPoint (the overhang once) by 26, plus 1,
/// halved. MS Sans Serif 26's letters are 646 (12 upright: 96), italic
/// 646 + 12 (13: 104), bold italic 698 + 13 (14: 112); at 13 italic 323 +
/// 6 stays 6 (48); the System font 32 italic's 858 + 15 stays 17 (#1498).
#[test]
fn a_raster_fonts_default_tab_stops_count_its_overhang_once() {
    let (ctx, mut memory) = setup();
    for (face, height, style, letters, stop) in [
        ("MS Sans Serif", 26, "regular", 646, 96),
        ("MS Sans Serif", 26, "bold", 699, 104),
        ("MS Sans Serif", 26, "italic", 658, 104),
        ("MS Sans Serif", 26, "bolditalic", 711, 112),
        ("MS Sans Serif", 13, "italic", 329, 48),
        ("MS Sans Serif", 13, "bolditalic", 382, 56),
        ("System", 32, "italic", 873, 136),
    ] {
        let mut probe = Probe::new(&ctx, &mut memory, face, height, style);
        let (va, n) = probe.text("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz");
        gdi(&ctx, probe.memory, "GetTextExtentPointA", &[probe.dc, va, n, 0xB00]);
        assert_eq!(words(probe.memory, 0xB00, 1)[0] as i32, letters, "{face} {height} {style}");
        assert_eq!(crate::win32::user::tab_default(&ctx, probe.dc), stop, "{face} {height} {style}");
    }
}

/// OTW's numbers of the "dx" line: the OPAQUE ExtTextOut of "Hello" at 8
/// with lpDx its widths, 2 more and none (what changed on gray), clipped
/// to its extent (the ink's right without and with lpDx, the background
/// with ETO_OPAQUE), then the white background alone with lpDx 2 more, 2
/// less and the last 20 more.
fn dx_line(probe: &mut Probe<'_>) -> Vec<i32> {
    let (ctx, dc) = (probe.ctx, probe.dc);
    let widths: Vec<i32> = b"Hello"
        .iter()
        .map(|&c| {
            gdi(ctx, probe.memory, "GetCharWidth32A", &[dc, c as u32, c as u32, 0xB10]);
            words(probe.memory, 0xB10, 1)[0] as i32
        })
        .collect();
    let ext = probe.extent("Hello");
    let all = 0..H;
    let out = |probe: &mut Probe<'_>, options: u32, clip: bool, dx: Option<Vec<i32>>, opaque: bool, white_only: bool| {
        probe.fill(if opaque { 0x80_8080 } else { 0xFF_FFFF });
        gdi(ctx, probe.memory, "SetBkMode", &[dc, if opaque { 2 } else { 1 }]);
        gdi(ctx, probe.memory, "SetBkColor", &[dc, 0xFF_FFFF]);
        let rect: Vec<u8> = [8, 8, 8 + ext, 8 + probe.height].iter().flat_map(|v: &i32| v.to_le_bytes()).collect();
        probe.memory.write_bytes(RECT, &rect);
        let dx_va = dx.map_or(0, |dx| {
            probe.memory.write_bytes(DX, &dx.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
            DX
        });
        let (va, n) = probe.text("Hello");
        gdi(ctx, probe.memory, "ExtTextOutA", &[dc, 8, 8, options, if clip { RECT } else { 0 }, va, n, dx_va]);
        let fill = if opaque { 0x80_8080 } else { 0xFF_FFFF };
        if white_only { probe.span(all.clone(), |p| p == 0xFF_FFFF) } else { probe.span(all.clone(), |p| p != fill) }
    };
    let more: Vec<i32> = widths.iter().map(|w| w + 2).collect();
    let less: Vec<i32> = widths.iter().map(|w| w - 2).collect();
    let last: Vec<i32> = widths.iter().enumerate().map(|(i, w)| w + if i == 4 { 20 } else { 0 }).collect();
    let bg = out(probe, 0, false, Some(widths.clone()), true, false);
    let bg2 = out(probe, 0, false, Some(more.clone()), true, false);
    let nodx = out(probe, 0, false, None, true, false);
    let clip = out(probe, 4, true, None, false, false);
    let dxclip = out(probe, 4, true, Some(widths), false, false);
    let clipop = out(probe, 4 | 2, true, None, true, false);
    let white = [more, less, last].map(|dx| out(probe, 0, false, Some(dx), true, true));
    let mut line = vec![bg.0, bg.1, bg2.0, bg2.1, nodx.0, nodx.1, clip.1, dxclip.1, clipop.0, clipop.1];
    line.extend(white.iter().flat_map(|w| [w.0, w.1]));
    line
}

/// The OPAQUE background of ExtTextOut with lpDx in a raster font is
/// Windows': to the sum of lpDx or, further, to the last glyph's end from
/// its place and the shear past it, and the emboldening's column, upright
/// regular faces too (2 less than MS Sans Serif 13's widths: 16, #1495);
/// ETO_CLIPPED cuts the overhanging ink at the rectangle.
#[test]
fn an_opaque_background_with_lpdx_reaches_as_on_windows() {
    let (ctx, mut memory) = setup();
    let (mut checked, mut wrong) = (0, Vec::new());
    for (face, height) in CASES {
        for style in STYLES {
            let theirs = windows(face, height, style, "dx").remove(0);
            let ours = dx_line(&mut Probe::new(&ctx, &mut memory, face, height, style));
            assert_eq!(ours.len(), theirs.len());
            for (i, (o, t)) in ours.iter().zip(&theirs).enumerate() {
                if o == t {
                    checked += 1;
                } else {
                    wrong.push(format!("{face} {height} {style} dx[{i}]: ours {o} windows {t}"));
                }
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(checked, 16 * 16);
}

/// What an upright regular face draws is as before: no overhang, so
/// DrawText places and breaks its lines by the extent, and lpDx's
/// background is its cell (`text::dx_reach`) where lpDx is at least as
/// wide as each glyph (and with no lpDx: the cell); a short lpDx reaches
/// the last glyph's end (#1495).
#[test]
fn an_upright_regular_raster_font_changes_nothing() {
    for (face, height) in CASES {
        let font = logfont(face, height, "regular");
        assert_eq!(font.face().overhang(), 0, "{face} {height}");
        assert_eq!(font.face().shear_overhang(), 0, "{face} {height}");
    }
    // lpDx as wide as each glyph or wider, none, the last 20 wider.
    // (MS Sans Serif 13's "Hello": 8 6 2 2 6.)
    for (steps, last, cell) in [(vec![8, 6, 2, 2, 6], 6, 24), (vec![10, 8, 4, 4, 8], 6, 34), (vec![], 0, 0), (vec![9], 9, 9), (vec![8, 6, 2, 2, 26], 6, 44)] {
        assert_eq!(text::dx_reach(&steps, last, cell, (0, 0)), cell);
    }
    // Short: its widths 2 less (14) to the 'o's end, at 10 6 wide: 16.
    assert_eq!(text::dx_reach(&[6, 4, 0, 0, 4], 6, 14, (0, 0)), 16);
    assert_eq!(text::dx_reach(&[3], 9, 3, (0, 0)), 9);
    // Bold: the last glyph's end and the column; italic: and the shear.
    assert_eq!(text::dx_reach(&[7, 5, 1, 1, 5], 7, 19, (1, 0)), 22);
    assert_eq!(text::dx_reach(&[6, 4, 0, 0, 4], 6, 14, (6, 6)), 22);
    assert_eq!(text::dx_reach(&[8, 6, 2, 2, 26], 6, 44, (7, 6)), 45);
}
