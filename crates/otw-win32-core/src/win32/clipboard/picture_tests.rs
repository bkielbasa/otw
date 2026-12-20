//! Tests of metafile pictures on the clipboard against what Windows does (#658).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{global, user32, wide};

// ── Metafile pictures (#658) ────────────────────────────────────────
//
// Windows 95 Paint's Copy puts a picture on the clipboard as a
// CF_METAFILEPICT (a metafile it records, MM_ANISOTROPIC, extents in
// HIMETRIC); WordPad's Paste reads it through OLE (OleGetClipboard,
// GetData with TYMED_MFPICT) and draws it at the size it wants. What
// Windows does at each step was measured with
// scripts/windows-oracle/clip658.c (Windows Server 2025, 10.0.26100,
// a 1024 x 768 screen); its output is testdata/clip658-windows.txt.

const WINDOWS_658: &str = include_str!("../testdata/clip658-windows.txt");

/// A pixel grid of the measurement: `section` its "== N." part,
/// `label` the line before it (up to the canvas size).
fn windows_grid(section: u32, label: &str) -> Vec<String> {
    let start = WINDOWS_658.find(&format!("== {section}.")).unwrap_or_else(|| panic!("section {section}"));
    let text = &WINDOWS_658[start..];
    let end = text[3..].find("\n== ").map_or(text.len(), |e| e + 3);
    let mut lines = text[..end].lines().skip_while(|l| l.trim() != format!("{label} 64x48"));
    assert!(lines.next().is_some(), "{label} in section {section}");
    lines.take(48).map(|l| l.trim().to_owned()).collect()
}

fn gdi658(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    use crate::kernel::pe::ImportName;
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

fn ole658(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    use crate::kernel::pe::ImportName;
    crate::win32::ole::dispatch(ctx, memory, "ole32.dll", &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name} not handled")).value
}

/// A process of a 32- or 64-bit program on the measured screen.
fn paint_process(ptr_size: u32) -> (ApiContext, crate::win32::nt6::testing::Sparse) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    (ctx, crate::win32::nt6::testing::Sparse::new(ptr_size))
}

/// The probe's picture, drawn into `dc` (a metafile DC with its own
/// 32 x 24 window when `window`): white, a red rectangle with no
/// outline, a blue line, and a 4 x 2 DIB stretched over the bottom
/// right quarter.
fn draw_picture(ctx: &ApiContext, memory: &mut dyn GuestMemory, dc: u32, window: bool) {
    let g = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| gdi658(ctx, memory, name, args);
    if window {
        g(memory, "SetMapMode", &[dc, 8]);
        g(memory, "SetWindowOrgEx", &[dc, 0, 0, 0]);
        g(memory, "SetWindowExtEx", &[dc, 32, 24, 0]);
    }
    let mut dib = Vec::new();
    for v in [40u32, 4, 2] {
        dib.extend_from_slice(&v.to_le_bytes());
    }
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.resize(40, 0);
    // Bottom-up: green, green, yellow, yellow; black, black, white, white.
    let pixels: Vec<u8> = [0x00FF00u32, 0x00FF00, 0xFFFF00, 0xFFFF00, 0, 0, 0xFFFFFF, 0xFFFFFF].iter().flat_map(|p| p.to_le_bytes()).collect();
    memory.write_bytes(0x00E0_0000, &dib).unwrap();
    memory.write_bytes(0x00E0_0100, &pixels).unwrap();
    g(memory, "PatBlt", &[dc, 0, 0, 32, 24, 0x00FF_0062]);
    let red = g(memory, "CreateSolidBrush", &[0x0000_00FF]);
    let blue = g(memory, "CreatePen", &[0, 1, 0x00FF_0000]);
    let old_brush = g(memory, "SelectObject", &[dc, red]);
    let null_pen = g(memory, "GetStockObject", &[8]);
    let old_pen = g(memory, "SelectObject", &[dc, null_pen]);
    g(memory, "Rectangle", &[dc, 2, 2, 15, 11]);
    g(memory, "SelectObject", &[dc, blue]);
    g(memory, "MoveToEx", &[dc, 0, 20, 0]);
    g(memory, "LineTo", &[dc, 16, 20]);
    g(memory, "StretchDIBits", &[dc, 16, 12, 16, 12, 0, 0, 4, 2, 0x00E0_0100, 0x00E0_0000, 0, 0x00CC_0020]);
    g(memory, "SelectObject", &[dc, old_brush]);
    g(memory, "SelectObject", &[dc, old_pen]);
    g(memory, "DeleteObject", &[red]);
    g(memory, "DeleteObject", &[blue]);
}

/// Paint's Copy: the picture recorded into a metafile DC, given the
/// clipboard as a METAFILEPICT (MM_ANISOTROPIC, its 32 x 24 pixels
/// in HIMETRIC at 96 dpi, or no extents). Returns the METAFILEPICT
/// and its metafile.
fn paint_copy(ctx: &ApiContext, memory: &mut dyn GuestMemory, extents: (i32, i32)) -> (u32, u32) {
    let dc = gdi658(ctx, memory, "CreateMetaFileA", &[0]);
    draw_picture(ctx, memory, dc, true);
    let metafile = gdi658(ctx, memory, "CloseMetaFile", &[dc]);
    assert_ne!(metafile, 0);
    let mut picture = Vec::new();
    for v in [8, extents.0, extents.1] {
        picture.extend_from_slice(&v.to_le_bytes());
    }
    if memory.ptr_size() == 8 {
        picture.extend_from_slice(&[0; 4]);
        picture.extend_from_slice(&u64::from(metafile).to_le_bytes());
    } else {
        picture.extend_from_slice(&metafile.to_le_bytes());
    }
    let handle = global(ctx, memory, &picture);
    user32(ctx, memory, "OpenClipboard", &[0x10]);
    user32(ctx, memory, "EmptyClipboard", &[]);
    assert_eq!(user32(ctx, memory, "SetClipboardData", &[CF_METAFILEPICT, handle]), handle);
    user32(ctx, memory, "CloseClipboard", &[]);
    (handle, metafile)
}

/// A METAFILEPICT's fields, as the program's bitness lays them out.
fn picture_at(memory: &mut dyn GuestMemory, handle: u32) -> (i32, i32, i32, u32) {
    let x64 = memory.ptr_size() == 8;
    let b = memory.read_bytes(handle, if x64 { 24 } else { 16 }).unwrap();
    let at = |i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    (at(0), at(4), at(8), at(if x64 { 16 } else { 12 }) as u32)
}

/// The formats EnumClipboardFormats lists, in its order.
fn listed(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u32> {
    let mut out = Vec::new();
    let mut cf = 0;
    loop {
        cf = user32(ctx, memory, "EnumClipboardFormats", &[cf]);
        if cf == 0 {
            return out;
        }
        out.push(cf);
    }
}

/// A white 64 x 48 DIB section in a memory DC.
fn canvas658(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let dc = gdi658(ctx, memory, "CreateCompatibleDC", &[0]);
    let mut bmi = Vec::new();
    for v in [40u32, 64, (-48i32) as u32] {
        bmi.extend_from_slice(&v.to_le_bytes());
    }
    bmi.extend_from_slice(&1u16.to_le_bytes());
    bmi.extend_from_slice(&32u16.to_le_bytes());
    bmi.resize(40, 0);
    memory.write_bytes(0x00F0_0000, &bmi).unwrap();
    let bitmap = gdi658(ctx, memory, "CreateDIBSection", &[dc, 0x00F0_0000, 0, 0x00F0_0100, 0, 0]);
    gdi658(ctx, memory, "SelectObject", &[dc, bitmap]);
    gdi658(ctx, memory, "PatBlt", &[dc, 0, 0, 64, 48, 0x00FF_0062]);
    dc
}

/// Compare a grid with Windows', showing both where they differ.
fn same_grid(ours: Vec<String>, windows: Vec<String>, what: &str) {
    if ours != windows {
        let rows: Vec<String> = ours.iter().zip(&windows).enumerate().map(|(y, (a, b))| format!("{y:2} {a} {b}{}", if a != b { " <" } else { "" })).collect();
        panic!("{what}: OTW (left) and Windows (right) differ\n{}", rows.join("\n"));
    }
}

/// The canvas as the probe prints it (its pixels, whatever mapping
/// a metafile left the DC in), a letter a pixel.
fn grid(ctx: &ApiContext, memory: &mut dyn GuestMemory, dc: u32) -> Vec<String> {
    gdi658(ctx, memory, "SaveDC", &[dc]);
    gdi658(ctx, memory, "SetMapMode", &[dc, 1]);
    gdi658(ctx, memory, "SetWindowOrgEx", &[dc, 0, 0, 0]);
    gdi658(ctx, memory, "SetViewportOrgEx", &[dc, 0, 0, 0]);
    let rows = (0..48)
        .map(|y| {
            (0..64)
                .map(|x| match gdi658(ctx, memory, "GetPixel", &[dc, x, y]) {
                    0xFFFFFF => '.',
                    0x0000FF => 'R',
                    0xFF0000 => 'B',
                    0x00FF00 => 'G',
                    0x000000 => 'K',
                    0x00FFFF => 'Y',
                    _ => '?',
                })
                .collect()
        })
        .collect();
    gdi658(ctx, memory, "RestoreDC", &[dc, (-1i32) as u32]);
    rows
}

/// A METAFILEPICT drawn as an OLE container draws it in a box of the
/// canvas: MM_ANISOTROPIC, the viewport the box, the metafile's own
/// window.
fn play_picture(ctx: &ApiContext, memory: &mut dyn GuestMemory, picture: (i32, i32, i32, u32), at: (u32, u32), size: (u32, u32)) -> Vec<String> {
    let dc = canvas658(ctx, memory);
    gdi658(ctx, memory, "SaveDC", &[dc]);
    gdi658(ctx, memory, "SetMapMode", &[dc, picture.0 as u32]);
    gdi658(ctx, memory, "SetViewportOrgEx", &[dc, at.0, at.1, 0]);
    gdi658(ctx, memory, "SetViewportExtEx", &[dc, size.0, size.1, 0]);
    assert_eq!(gdi658(ctx, memory, "PlayMetaFile", &[dc, picture.3]), 1);
    gdi658(ctx, memory, "RestoreDC", &[dc, (-1i32) as u32]);
    grid(ctx, memory, dc)
}

fn play_enhanced(ctx: &ApiContext, memory: &mut dyn GuestMemory, emf: u32, at: (i32, i32), size: (i32, i32)) -> Vec<String> {
    let dc = canvas658(ctx, memory);
    let rect: Vec<u8> = [at.0, at.1, at.0 + size.0, at.1 + size.1].iter().flat_map(|v| v.to_le_bytes()).collect();
    memory.write_bytes(0x00E1_0000, &rect).unwrap();
    assert_eq!(gdi658(ctx, memory, "PlayEnhMetaFile", &[dc, emf, 0x00E1_0000]), 1);
    grid(ctx, memory, dc)
}

/// An enhanced metafile's frame (HIMETRIC).
fn frame_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, emf: u32) -> [i32; 4] {
    assert_eq!(gdi658(ctx, memory, "GetEnhMetaFileHeader", &[emf, 108, 0x00E2_0000]), 108);
    let b = memory.read_bytes(0x00E2_0000 + 24, 16).unwrap();
    core::array::from_fn(|i| i32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]))
}

#[test]
fn a_metafile_picture_on_the_clipboard_is_read_back_as_given_and_draws_at_any_size() {
    for ptr_size in [4, 8] {
        let (ctx, mut memory) = paint_process(ptr_size);
        let m = &mut memory;
        let (handle, metafile) = paint_copy(&ctx, m, (847, 635));
        user32(&ctx, m, "OpenClipboard", &[0x10]);
        // The picture, and the enhanced metafile Windows makes of it;
        // no DIB, bitmap, DIBV5 or palette.
        assert_eq!(listed(&ctx, m), [CF_METAFILEPICT, CF_ENHMETAFILE], "{ptr_size}");
        for cf in [CF_DIB, CF_BITMAP, CF_DIBV5, 9] {
            assert_eq!(user32(&ctx, m, "IsClipboardFormatAvailable", &[cf]), 0, "{cf}");
            assert_eq!(user32(&ctx, m, "GetClipboardData", &[cf]), 0, "{cf}");
        }
        // GetClipboardData gives the METAFILEPICT and metafile given.
        assert_eq!(user32(&ctx, m, "GetClipboardData", &[CF_METAFILEPICT]), handle);
        let picture = picture_at(m, handle);
        assert_eq!(picture, (8, 847, 635, metafile));
        for (at, size) in [((0, 0), (64, 48)), ((8, 6), (16, 12)), ((0, 0), (48, 24))] {
            let label = format!("CF_METAFILEPICT at {},{} {}x{}", at.0, at.1, size.0, size.1);
            same_grid(play_picture(&ctx, m, picture, at, size), windows_grid(1, &label), &format!("{label}, {ptr_size}-byte pointers"));
        }
        // The enhanced metafile: its frame the extents, drawn the same.
        let emf = user32(&ctx, m, "GetClipboardData", &[CF_ENHMETAFILE]);
        assert_eq!(gdi658(&ctx, m, "GetObjectType", &[emf]), 13, "OBJ_ENHMETAFILE");
        assert_eq!(frame_of(&ctx, m, emf), [0, 0, 847, 635]);
        // At half its size, below its rectangle: its line and DIB.
        // (Played under a scaling world transform: its null-pen
        // rectangle and its pen as Windows scales them, #1036.)
        for (at, size) in [((8, 6), (16, 12))] {
            let label = format!("CF_ENHMETAFILE at {},{} {}x{}", at.0, at.1, size.0, size.1);
            same_grid(play_enhanced(&ctx, m, emf, at, size), windows_grid(1, &label), &label);
        }
        // Emptying the clipboard deletes the metafile with its picture.
        user32(&ctx, m, "EmptyClipboard", &[]);
        assert_eq!(gdi658(&ctx, m, "GetObjectType", &[metafile]), 0, "the metafile went with the picture");
        user32(&ctx, m, "CloseClipboard", &[]);
    }
}

#[test]
fn a_metafile_picture_without_extents_still_draws_where_it_is_asked_to() {
    let (ctx, mut memory) = paint_process(4);
    let m = &mut memory;
    let (handle, metafile) = paint_copy(&ctx, m, (0, 0));
    user32(&ctx, m, "OpenClipboard", &[0x10]);
    assert_eq!(listed(&ctx, m), [CF_METAFILEPICT, CF_ENHMETAFILE]);
    assert_eq!(user32(&ctx, m, "GetClipboardData", &[CF_METAFILEPICT]), handle);
    let picture = picture_at(m, handle);
    assert_eq!(picture, (8, 0, 0, metafile));
    for (at, size) in [((0, 0), (64, 48)), ((8, 6), (16, 12)), ((0, 0), (48, 24))] {
        let label = format!("CF_METAFILEPICT at {},{} {}x{}", at.0, at.1, size.0, size.1);
        same_grid(play_picture(&ctx, m, picture, at, size), windows_grid(2, &label), &format!("{label}"));
    }
    user32(&ctx, m, "CloseClipboard", &[]);
}

#[test]
fn wordpads_paste_reads_the_picture_through_ole_as_a_metafilepict() {
    for ptr_size in [4, 8] {
        let (ctx, mut memory) = paint_process(ptr_size);
        let m = &mut memory;
        paint_copy(&ctx, m, (847, 635));
        let layout = OleLayout { x64: ptr_size == 8 };
        assert_eq!(ole658(&ctx, m, "OleGetClipboard", &[0x100]), 0);
        let object = m.read_ptr(0x100).unwrap() as u32;
        // Each format listed in its own medium.
        assert_eq!(ole658(&ctx, m, "DataObj_EnumFormatEtc", &[object, 1, 0x110]), 0);
        let enumerator = m.read_ptr(0x110).unwrap() as u32;
        assert_eq!(ole658(&ctx, m, "EnumFmt_Next", &[enumerator, 3, 0x200, 0x120]), 1, "S_FALSE: two of three");
        assert_eq!(m.read_u32(0x120), Some(2));
        let size = layout.formatetc_size();
        assert_eq!(layout.read_formatetc(m, 0x200), (CF_METAFILEPICT, TYMED_MFPICT));
        assert_eq!(layout.read_formatetc(m, 0x200 + size), (CF_ENHMETAFILE, TYMED_ENHMF));
        // (format, medium asked for, QueryGetData, GetData, medium
        // given), as Windows answers.
        let asked = [
            (CF_METAFILEPICT, TYMED_MFPICT, 0, 0, TYMED_MFPICT),
            (CF_METAFILEPICT, TYMED_HGLOBAL, 0, 0x8004_0069, 0),
            (CF_METAFILEPICT, TYMED_ENHMF, 0, 0x8004_0069, 0),
            (CF_ENHMETAFILE, TYMED_ENHMF, 0, 0, TYMED_ENHMF),
            (CF_ENHMETAFILE, TYMED_HGLOBAL, 0, 0x8004_0069, 0),
            (CF_ENHMETAFILE, TYMED_MFPICT, 0, 0x8004_0069, 0),
            (CF_DIB, TYMED_HGLOBAL, 0x8004_006A, 0x8004_0064, 0),
            (CF_BITMAP, TYMED_GDI, 0x8004_006A, 0x8004_0064, 0),
            (CF_METAFILEPICT, TYMED_MFPICT | TYMED_HGLOBAL | TYMED_ENHMF, 0, 0, TYMED_MFPICT),
        ];
        for (cf, tymed, query, get, given) in asked {
            m.write_bytes(0x300, &layout.formatetc(cf, tymed)).unwrap();
            layout.write_medium(m, 0x400, 0, 0);
            assert_eq!(ole658(&ctx, m, "DataObj_QueryGetData", &[object, 0x300]), query, "QueryGetData {cf} {tymed}");
            assert_eq!(ole658(&ctx, m, "DataObj_GetData", &[object, 0x300, 0x400]), get, "GetData {cf} {tymed}");
            let (medium, handle, release) = layout.read_medium(m, 0x400);
            assert_eq!((medium, release), (given, 0), "{cf} {tymed}");
            if medium == TYMED_MFPICT {
                let picture = picture_at(m, handle);
                assert_eq!((picture.0, picture.1, picture.2), (8, 847, 635));
                if tymed == TYMED_MFPICT {
                    // WordPad draws it at its own size.
                    same_grid(play_picture(&ctx, m, picture, (8, 6), (32, 24)), windows_grid(1, "OLE MFPICT at 8,6 32x24"), &format!("{ptr_size}"));
                }
                ole658(&ctx, m, "ReleaseStgMedium", &[0x400]);
                assert_eq!(gdi658(&ctx, m, "GetObjectType", &[picture.3]), 0, "ReleaseStgMedium deletes the metafile");
            } else if medium == TYMED_ENHMF {
                assert_eq!(frame_of(&ctx, m, handle), [0, 0, 847, 635]);
                ole658(&ctx, m, "ReleaseStgMedium", &[0x400]);
                assert_eq!(gdi658(&ctx, m, "GetObjectType", &[handle]), 0, "and the enhanced metafile");
            }
        }
    }
}

#[test]
fn an_enhanced_metafile_on_the_clipboard_is_also_a_metafilepict_of_its_frame() {
    // (frame given, extents and the metafile window Windows makes)
    for (section, frame) in [(3, Some([0, 0, 847, 635])), (4, None)] {
        let (ctx, mut memory) = paint_process(4);
        let m = &mut memory;
        let rect = frame.map_or(0, |f: [i32; 4]| {
            let bytes: Vec<u8> = f.iter().flat_map(|v| v.to_le_bytes()).collect();
            m.write_bytes(0x00E3_0000, &bytes).unwrap();
            0x00E3_0000
        });
        let dc = gdi658(&ctx, m, "CreateEnhMetaFileA", &[0, 0, rect, 0]);
        draw_picture(&ctx, m, dc, false);
        let emf = gdi658(&ctx, m, "CloseEnhMetaFile", &[dc]);
        // Without one, Windows' frame is the bounds in 0.01 mm of a
        // 271 x 203 mm screen (#1039).
        let expected_frame = frame_of(&ctx, m, emf);
        assert_eq!(expected_frame, if section == 3 { [0, 0, 847, 635] } else { [0, 0, 820, 608] });
        user32(&ctx, m, "OpenClipboard", &[0x10]);
        user32(&ctx, m, "EmptyClipboard", &[]);
        assert_eq!(user32(&ctx, m, "SetClipboardData", &[CF_ENHMETAFILE, emf]), emf);
        assert_eq!(listed(&ctx, m), [CF_ENHMETAFILE, CF_METAFILEPICT]);
        for cf in [CF_DIB, CF_BITMAP] {
            assert_eq!(user32(&ctx, m, "GetClipboardData", &[cf]), 0, "{cf}");
        }
        let handle = user32(&ctx, m, "GetClipboardData", &[CF_METAFILEPICT]);
        let picture = picture_at(m, handle);
        assert_eq!((picture.0, picture.1, picture.2), (8, expected_frame[2], expected_frame[3]), "section {section}");
        assert_eq!(gdi658(&ctx, m, "GetObjectType", &[picture.3]), 9, "OBJ_METAFILE");
        // (Section 4's window is 31 x 23: at 48 x 24 its rectangle's
        // bottom falls between pixels, #1036.)
        for (at, size) in [((0, 0), (64, 48)), ((8, 6), (16, 12)), ((0, 0), (48, 24))] {
            let label = format!("CF_METAFILEPICT at {},{} {}x{}", at.0, at.1, size.0, size.1);
            same_grid(play_picture(&ctx, m, picture, at, size), windows_grid(section, &label), &format!("{label}, section {section}"));
        }
        // The enhanced metafile itself, as given.
        assert_eq!(user32(&ctx, m, "GetClipboardData", &[CF_ENHMETAFILE]), emf);
        // At half its size, below its rectangle: its line and DIB.
        // (Under a scaling world transform, #1036.)
        for (at, size) in [((8, 6), (16, 12))] {
            let label = format!("CF_ENHMETAFILE at {},{} {}x{}", at.0, at.1, size.0, size.1);
            same_grid(play_enhanced(&ctx, m, emf, at, size), windows_grid(section, &label), &format!("{label}, section {section}"));
        }
        user32(&ctx, m, "CloseClipboard", &[]);
    }
}

#[test]
fn query_get_data_asks_only_for_the_format_not_the_medium() {
    // Section 6 of the measurement: text and a DIB put there with
    // SetClipboardData; QueryGetData says S_OK for a medium GetData
    // refuses (DV_E_TYMED), DV_E_CLIPFORMAT for a format not there.
    let (ctx, mut memory) = paint_process(4);
    let m = &mut memory;
    let text = global(&ctx, m, &wide("abc"));
    user32(&ctx, m, "OpenClipboard", &[0x10]);
    user32(&ctx, m, "EmptyClipboard", &[]);
    user32(&ctx, m, "SetClipboardData", &[CF_UNICODETEXT, text]);
    user32(&ctx, m, "CloseClipboard", &[]);
    let layout = OleLayout { x64: false };
    assert_eq!(ole658(&ctx, m, "OleGetClipboard", &[0x100]), 0);
    let object = m.read_u32(0x100).unwrap();
    for (cf, tymed, query, get) in [(CF_UNICODETEXT, TYMED_HGLOBAL, 0, 0), (CF_UNICODETEXT, TYMED_GDI, 0, 0x8004_0069), (CF_METAFILEPICT, TYMED_MFPICT, 0x8004_006A, 0x8004_0064)] {
        m.write_bytes(0x300, &layout.formatetc(cf, tymed)).unwrap();
        layout.write_medium(m, 0x400, 0, 0);
        assert_eq!(ole658(&ctx, m, "DataObj_QueryGetData", &[object, 0x300]), query, "QueryGetData {cf} {tymed}");
        assert_eq!(ole658(&ctx, m, "DataObj_GetData", &[object, 0x300, 0x400]), get, "GetData {cf} {tymed}");
    }
}

#[test]
fn a_recorded_picture_played_with_no_mapping_draws_at_its_window_size() {
    let (ctx, mut memory) = paint_process(4);
    let m = &mut memory;
    let dc = gdi658(&ctx, m, "CreateMetaFileA", &[0]);
    draw_picture(&ctx, m, dc, true);
    let metafile = gdi658(&ctx, m, "CloseMetaFile", &[dc]);
    let canvas = canvas658(&ctx, m);
    assert_eq!(gdi658(&ctx, m, "PlayMetaFile", &[canvas, metafile]), 1);
    same_grid(grid(&ctx, m, canvas), windows_grid(5, "MM_TEXT"), "MM_TEXT");
}

#[test]
fn a_kept_picture_comes_back_as_a_new_metafilepict_and_each_metafile_has_its_medium() {
    // What the clipboard keeps of a METAFILEPICT (its mode, extents
    // and metafile bytes) makes a METAFILEPICT and metafile of the
    // same; the media OLE gives the formats in.
    let (ctx, mut memory) = paint_process(4);
    let m = &mut memory;
    let (handle, _) = paint_copy(&ctx, m, (847, 635));
    let kept = stored(&ctx, &ClipFormat::Standard(CF_METAFILEPICT)).unwrap();
    assert_eq!(picture_bytes(&ctx, m, handle), Some(kept.clone()));
    let (mode, x, y, bits) = split_picture(&kept).unwrap();
    assert_eq!((mode, x, y), (8, 847, 635));
    assert!(crate::win32::wmf::is_metafile(bits));
    let again = picture_handle(&ctx, m, &kept).unwrap();
    assert_eq!(picture_bytes(&ctx, m, again), Some(kept));
    assert_eq!(tymed_of(CF_METAFILEPICT), TYMED_MFPICT);
    assert_eq!(tymed_of(CF_ENHMETAFILE), TYMED_ENHMF);
    assert_eq!(tymed_of(CF_BITMAP), TYMED_GDI);
    assert_eq!(tymed_of(CF_DIB), TYMED_HGLOBAL);
    assert_eq!(synthesized(&[CF_METAFILEPICT]), [CF_METAFILEPICT, CF_ENHMETAFILE]);
    assert_eq!(synthesized(&[CF_ENHMETAFILE]), [CF_ENHMETAFILE, CF_METAFILEPICT]);
}
