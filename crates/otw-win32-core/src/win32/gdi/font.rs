//! Fonts: LOGFONT and TEXTMETRIC as the guest sees them (the families
//! enumerated: `enum_fonts`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn read_logfont(memory: &mut dyn GuestMemory, va: u32) -> Option<LogFont> {
    let bytes = memory.read_bytes(va, 60)?;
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

pub(crate) fn textmetric_bytes(font: &LogFont) -> Vec<u8> {
    textmetric_bytes_on(&DeviceFont { font: font.clone(), face: font.face(), across: 1.0, up: 1.0 })
}

/// TEXTMETRIC of a raster font as a DC realizes it: its device face's,
/// scaled back to logical units halves up, the descent the height less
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
        Some(stretch) if up > 1 => stretch.strike.internal * up,
        _ => (face.height - (font.drawn_cell() as f32 / 1.2) as i32).max(0),
    };
    let (height, ascent) = device.cell();
    // tmOverhang of a raster face (measured: round str1269, Windows' 1 bold
    // and not System's, (tmHeight - 1) / 2 italic, System's too; the italic
    // shear is after the stretch). Bold italic has no measurement: italic
    // is taken to win.
    let overhang = if font.italic { (height - 1) / 2 } else { i32::from(face.bold && !face.system) };
    let mut bytes = Vec::with_capacity(56);
    for value in [
        height,
        ascent,
        height - ascent,
        device.logical_y(internal),
        0,
        device.logical_x(face.average_width()),
        device.logical_x(if face.system { SYSTEM_MAX_WIDTH * along } else { face.max_width() }),
        if face.bold { 700 } else { 400 },
        overhang,
        96,
        96,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0x20, 0xFF, 0x1F, 0x20]);
    bytes.extend_from_slice(&[
        font.italic as u8,
        font.underline as u8,
        font.strike as u8,
        0x22,
        font.own_charset().unwrap_or(font.charset),
    ]);
    bytes.resize(56, 0);
    bytes
}
