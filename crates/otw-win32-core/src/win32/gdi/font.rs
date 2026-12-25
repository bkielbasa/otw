//! Fonts: LOGFONT and TEXTMETRIC as the guest sees them (the families
//! enumerated: `enum_fonts`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// (`va` whole: a 64-bit program's LOGFONTA may be above 4 GiB, #2028.)
pub(super) fn read_logfont(memory: &mut dyn GuestMemory, va: u64) -> Option<LogFont> {
    let bytes = memory.read_bytes_at(va, 60)?;
    let v = |i: usize| i32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    let face_bytes = &bytes[28..60];
    let end = face_bytes.iter().position(|b| *b == 0).unwrap_or(32);
    Some(LogFont {
        height: v(0),
        width: v(4),
        escapement: v(8),
        weight: v(16),
        italic: bytes[20] != 0,
        underline: bytes[21] != 0,
        strike: bytes[22] != 0,
        charset: bytes[23],
        pitch: bytes[27],
        quality: bytes[26],
        orientation: v(12),
        out_precision: bytes[24],
        clip_precision: bytes[25],
        face: face_bytes[..end].to_vec(),
    })
}

pub(super) fn logfont_bytes(font: &LogFont) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(60);
    for value in [
        font.height,
        font.width,
        font.escapement,
        font.orientation,
        font.weight,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[
        font.italic as u8,
        font.underline as u8,
        font.strike as u8,
        font.charset,
        font.out_precision,
        font.clip_precision,
        font.quality,
        font.pitch,
    ]);
    let mut face = font.face.clone();
    face.truncate(31);
    face.resize(32, 0);
    bytes.extend_from_slice(&face);
    bytes
}

/// The System font's tmMaxCharWidth on Windows, 14 (measured: raster1290.c
/// round out1415, #1428); OTW's own face has a 15 wide permille sign,
/// which draws as it does.
const SYSTEM_MAX_WIDTH: i32 = 14;

/// TEXTMETRICA's tmFirstChar, tmLastChar, tmDefaultChar and tmBreakChar
/// of a raster font (`mixed::bitmap_first`, `bitmap_last`,
/// `bitmap_default`'s low byte, `bitmap_break`; measured:
/// scripts/windows-oracle/raster1290.c round def1395, #1395: MS Sans
/// Serif 32 255 129 32, System, Courier, MS Serif, Fixedsys and Small
/// Fonts 32 255 128 32, Terminal 0 255 96 0); 32 255 31 32 for a font
/// OTW draws in its bitmap face that is no raster font.
pub(crate) fn textmetric_chars(font: &LogFont) -> [u8; 4] {
    if !font.raster() {
        return [0x20, 0xFF, 0x1F, 0x20];
    }
    [mixed::bitmap_first(font), mixed::bitmap_last(font), mixed::bitmap_default(font) as u8, mixed::bitmap_break(font)]
}

/// TEXTMETRICW's four characters from TEXTMETRICA's (`textmetric_chars`):
/// a raster font's each byte's character in the ANSI code page, its last
/// the greatest character of its bytes from the space (OTW's controls
/// are its symbols, `unicode::SYMBOLS`) (Windows: MS Sans Serif's 32 8482
/// 129 32, System's 32 8482 8364 32, Terminal's 0 8482 96 0, at 12 and 24
/// pixels 1 8482 32 32: round def1395, #1395); another font's bytes as
/// they are.
pub(crate) fn textmetric_wide_chars(font: &LogFont, chars: [u8; 4]) -> [u16; 4] {
    if !font.raster() {
        return chars.map(u16::from);
    }
    let wide = |byte: u8| crate::win32::unicode::ansi_to_wide(&[byte]).first().copied().unwrap_or(u16::from(byte));
    let last = (chars[0].max(0x20)..=chars[1]).map(wide).max().unwrap_or(u16::from(chars[1]));
    [wide(chars[0]), last, wide(chars[2]), wide(chars[3])]
}

pub(crate) fn textmetric_bytes(font: &LogFont) -> Vec<u8> {
    textmetric_bytes_on(&DeviceFont { font: font.clone(), face: font.face(), across: 1.0, up: 1.0 })
}

/// TEXTMETRIC of a raster font as a DC realizes it: its device face's,
/// scaled back to logical units (`mapping::Back::metric_x` and
/// `metric_y`, #1441), the descent the height less
/// the ascent (measured: scripts/windows-oracle/hfont1255.c, #1255; MS
/// Sans Serif's cell of 16 two device pixels a logical unit is 8 7 1 2,
/// the average width 4 of 7, at two thirds 24 20 4 5 and 11).
pub(crate) fn textmetric_bytes_on(device: &DeviceFont) -> Vec<u8> {
    let (font, face) = (&device.font, device.face);
    // (The System font's em is its ascent: 3 over it at every size asked, #1428.)
    // A stretch's is Windows' strike's stretched (MS Sans Serif's cell of
    // 13 twice, 4; hfont1255.c, #1269).
    let (along, up) = face.stretch;
    let internal = match font.stretch() {
        _ if face.system => face.height - face.ascent,
        // (A fixed-pitch strike's own, stretched: Fixedsys' 3, #1455.)
        _ if font.fixed_stretch().is_some() => font.fixed_stretch().map_or(0, |s| s.strike.internal * s.up),
        Some(stretch) if up > 1 => stretch.strike.internal * up,
        _ => (face.height - (font.drawn_cell() as f32 / 1.2) as i32).max(0),
    };
    let (height, ascent) = device.cell();
    // (The System font italic is a column wider on average and at most,
    // each stretched: 8 and 15 of 7 and 14, twice 16 and 30; no other
    // face's widths change: hfont1255.c round ita1476, #1476.)
    let wider = if face.system && face.italic.is_some() { along } else { 0 };
    // (tmDigitizedAspectX and Y: the strike's file's 96 or 120 times the
    // stretch along and up; TrueType and unknown faces 96 96: #1494.)
    let (aspect_x, aspect_y) = match font.stretch() {
        Some(stretch) => super::aspect::digitized(&crate::win32::unicode::ansi_to_string(&font.face), stretch),
        None => (96, 96),
    };
    let mut bytes = Vec::with_capacity(56);
    for value in [
        height,
        ascent,
        height - ascent,
        device.metric_y(internal),
        0,
        device.metric_x(face.average_width() + wider),
        device.metric_x(if face.system { SYSTEM_MAX_WIDTH * along } else { face.max_width() } + wider),
        if face.bold || face.heavy { 700 } else { 400 },
        device.overhang(),
        aspect_x,
        aspect_y,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&textmetric_chars(font));
    // (tmItalic, tmUnderlined and tmStruckOut are 255 where set: round
    // str1269 and ita1476, #1476.)
    let flag = |set: bool| if set { 0xFF } else { 0 };
    bytes.extend_from_slice(&[
        flag(font.italic),
        flag(font.underline),
        flag(font.strike),
        0x22,
        font.own_charset().unwrap_or(font.charset),
    ]);
    bytes.resize(56, 0);
    bytes
}
