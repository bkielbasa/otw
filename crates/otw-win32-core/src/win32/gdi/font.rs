//! Fonts: the families enumerated, LOGFONT and TEXTMETRIC as the guest sees them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Run `draw` on the surface behind `hdc`. Returns `None` for DCs without a
/// surface (information contexts) or invalid handles.
/// EnumFontFamilies(Ex): call `callback(ENUMLOGFONTEX*, NEWTEXTMETRICEX*,
/// type, lparam)` for each font family (matching `filter`, a face name, if
/// given), with Unicode structures when `wide`.
pub fn enum_font_families(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    filter: Option<Vec<u8>>,
    callback: u32,
    lparam: u32,
    wide: bool,
) -> u32 {
    let filter = filter.filter(|face| !face.is_empty()).map(|face| face.to_ascii_lowercase());
    // (face, pitch-and-family, type) — TRUETYPE_FONTTYPE 4, RASTER 1.
    let mut families: Vec<(Vec<u8>, u8, u32)> = [
        (&b"Arial"[..], 0x22, 4),
        (b"Courier New", 0x31, 4),
        (b"MS Sans Serif", 0x22, 1),
        (b"Times New Roman", 0x12, 4),
        (b"System", 0x22, 1),
        (b"Wingdings", 0x02, 4),
    ]
    .into_iter()
    .map(|(face, pitch, kind)| (face.to_vec(), pitch, kind))
    .collect();
    // TrueType families beyond these: fonts a program added, and any
    // family of the fonts folder asked for by name.
    for face in crate::win32::ttfont::more_families(ctx, filter.as_deref()) {
        if !families.iter().any(|(known, _, _)| known.eq_ignore_ascii_case(&face)) {
            families.push((face, 0x22, 4));
        }
    }
    let buffer = ctx.shared.borrow_mut().heap.alloc(512).unwrap_or(0);
    if buffer == 0 {
        return 0;
    }
    let widen = |bytes: &[u8]| -> Vec<u8> { bytes.iter().flat_map(|&b| [b, 0]).collect() };
    let mut result = 1;
    for (face, pitch, kind) in families {
        let face = &face[..];
        if filter.as_ref().is_some_and(|filter| face.to_ascii_lowercase() != *filter) {
            continue;
        }
        let font = LogFont {
            height: 16,
            width: 7,
            escapement: 0,
            weight: 400,
            italic: false,
            underline: false,
            strike: false,
            charset: 0,
            pitch,
            quality: 0,
            face: face.to_vec(),
        };
        let logfont = logfont_bytes(&font);
        let mut full = face.to_vec();
        full.resize(64, 0);
        let mut style = b"Regular".to_vec();
        style.resize(32, 0);
        let mut tm = textmetric_bytes(&font);
        let (elf, tm, tm_offset) = if wide {
            // ENUMLOGFONTEXW: LOGFONTW, then full name, style and script.
            let mut elf = logfont[..28].to_vec();
            elf.extend(widen(&logfont[28..60]));
            elf.extend(widen(&full));
            elf.extend(widen(&style));
            elf.resize(348, 0);
            // TEXTMETRICW has WCHAR first/last/default/break characters.
            let mut wide_tm = tm[..44].to_vec();
            wide_tm.extend(widen(&tm[44..48]));
            wide_tm.extend_from_slice(&tm[48..53]);
            wide_tm.resize(100, 0);
            (elf, wide_tm, 352)
        } else {
            let mut elf = logfont;
            elf.extend_from_slice(&full);
            elf.extend_from_slice(&style);
            elf.resize(156, 0);
            tm.extend_from_slice(&[0u8; 24]);
            tm.truncate(80);
            (elf, tm, 160)
        };
        let _ = memory.write_bytes(buffer, &elf);
        let _ = memory.write_bytes(buffer + tm_offset, &tm);
        let lparam = crate::win32::x64::whole(ctx, lparam);
        match memory.call_guest_wide(callback, &[u64::from(buffer), u64::from(buffer + tm_offset), u64::from(kind), lparam]) {
            Some(value) => {
                let value = value as u32;
                result = value;
                if value == 0 {
                    break;
                }
            }
            None => break,
        }
    }
    ctx.shared.borrow_mut().heap.free(buffer);
    result
}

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
        face: face_bytes[..end].to_vec(),
    })
}

pub(super) fn logfont_bytes(font: &LogFont) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(60);
    for value in [
        font.height,
        font.width,
        font.escapement,
        font.escapement,
        font.weight,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[
        font.italic as u8,
        font.underline as u8,
        font.strike as u8,
        font.charset,
        0,
        0,
        font.quality,
        font.pitch,
    ]);
    let mut face = font.face.clone();
    face.truncate(31);
    face.resize(32, 0);
    bytes.extend_from_slice(&face);
    bytes
}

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
    let internal = (face.height - (font.cell_height() as f32 / 1.2) as i32).max(0);
    let (height, ascent) = device.cell();
    let mut bytes = Vec::with_capacity(56);
    for value in [
        height,
        ascent,
        height - ascent,
        device.logical_y(internal),
        0,
        device.logical_x(face.average_width()),
        device.logical_x(face.max_width()),
        if face.bold { 700 } else { 400 },
        0,
        96,
        96,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0x20, 0xFF, 0x1F, 0x20]);
    // A raster face's tmCharSet is its own charset, not the one asked for:
    // Terminal's is 255 (OEM) whatever the charset asked, every other
    // raster face's 0 (measured: scripts/windows-oracle/raster1290.c,
    // raster1290-windows.txt: MS Sans Serif, System, Courier, MS Serif,
    // Fixedsys at DEFAULT_CHARSET give tmcs 0, Terminal 255).
    let charset = if !font.raster() {
        font.charset
    } else if crate::win32::unicode::ansi_to_string(&font.face).trim().eq_ignore_ascii_case("Terminal") {
        255
    } else {
        0
    };
    bytes.extend_from_slice(&[
        font.italic as u8,
        font.underline as u8,
        font.strike as u8,
        0x22,
        charset,
    ]);
    bytes.resize(56, 0);
    bytes
}
