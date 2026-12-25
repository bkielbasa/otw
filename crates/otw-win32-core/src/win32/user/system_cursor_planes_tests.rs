//! GetIconInfo and GetIconInfoExW of the system's cursors (#2142),
//! replayed from Windows: `scripts/windows-oracle/icon2141.c`, run
//! 51767466918 of bkielbasa/otw on Windows Server 2025 and 2022 (x64),
//! alike there; kept as `testdata/icon2141-windows.txt` (Server 2025).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::icon_loaded_tests::{process, INFO};
use super::icon_planes::{icon_info, DI_NORMAL};
use super::system_cursor_planes::{planes, WINDOWS};
use crate::win32::cursor::{self, Shape};
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};

const MEASURED: &str = include_str!("../testdata/icon2141-windows.txt");

/// Where OTW's art points elsewhere than Windows' cursor does: placed in
/// the square as near as it fits, its own hot spot answered.
const ART_ELSEWHERE: [u32; 4] = [cursor::IDC_UPARROW, cursor::IDC_SIZEWE, cursor::IDC_SIZENS, cursor::IDC_NO];

/// The words of Windows' `what` line (`GetIconInfo` or `ExW`) of system
/// cursor `id`.
fn measured(id: u32, what: &str) -> Vec<&'static str> {
    let mut lines = MEASURED.lines().skip_while(|line| !(line.starts_with("IDC_") && line.ends_with(&format!(" {id}: handle made"))));
    assert!(lines.next().is_some(), "{id} measured");
    lines.take_while(|line| line.starts_with(' ')).find(|line| line.trim_start().starts_with(&format!("{what} "))).unwrap().split_whitespace().collect()
}

fn after<'a>(words: &[&'a str], key: &str) -> &'a str {
    words[words.iter().position(|w| *w == key).unwrap() + 1]
}

fn hot_of(text: &str) -> (u32, u32) {
    let (x, y) = text.split_once(',').unwrap();
    (x.parse().unwrap(), y.parse().unwrap())
}

/// A bitmap's "WxH Nbpp" as the probe prints it, or "none".
fn bitmap_text(ctx: &ApiContext, handle: u32) -> String {
    if handle == 0 {
        return "none".into();
    }
    let shared = ctx.shared.borrow();
    let surface = shared.gdi.bitmap_surface(handle).expect("a bitmap");
    format!("{}x{} {}bpp", surface.width, surface.height, surface.bits_per_pixel)
}

#[test]
fn get_icon_info_of_a_system_cursor_answers_as_windows() {
    let (ctx, mut memory) = process(4);
    let read = |memory: &mut Sparse, at: u32| memory.read_u32(INFO + at).unwrap();
    for (id, _, _, _) in WINDOWS {
        let handle = Shape::from_id(id).unwrap().handle();
        // GetIconInfo: fIcon, hot spot, the mask and colour bitmaps.
        memory.write_bytes(INFO, &[0xAB; 20]);
        assert!(icon_info(&ctx, &mut memory, handle, u64::from(INFO), None), "{id}");
        let words = measured(id, "GetIconInfo");
        let hot = (read(&mut memory, 4), read(&mut memory, 8));
        let art = Shape::of_handle(handle).image().unwrap().hot;
        if ART_ELSEWHERE.contains(&id) {
            // As near as the art fits: moved by what Windows' hot spot is
            // past the art's, none where it is short of it.
            let windows = hot_of(after(&words, "hot"));
            assert_ne!(hot, windows, "{id}: OTW's art points elsewhere");
            let near = |w: u32, a: i32| a as u32 + (w as i32 - a).max(0) as u32;
            assert_eq!(hot, (near(windows.0, art.0), near(windows.1, art.1)), "{id}");
        } else {
            assert_eq!(hot, hot_of(after(&words, "hot")), "{id}: Windows' hot spot");
        }
        assert_eq!(read(&mut memory, 0), after(&words, "fIcon").parse::<u32>().unwrap(), "{id}");
        let (mask, colour) = (read(&mut memory, 12), read(&mut memory, 16));
        let at = words.iter().position(|w| *w == "mask").unwrap();
        assert_eq!(bitmap_text(&ctx, mask), format!("{} {}", words[at + 1], words[at + 2]), "{id}: the mask");
        let colour_words = &words[words.iter().position(|w| *w == "colour").unwrap() + 1..];
        assert_eq!(bitmap_text(&ctx, colour), colour_words.join(" "), "{id}: the colour bitmap");
        // GetIconInfoExW: where it came from.
        let size = (16 + 2 * 4 + 2 + 2 * 260 * 2usize).next_multiple_of(4);
        memory.write_bytes(INFO, &vec![0xAB; size]);
        memory.write_u32(INFO, size as u32);
        assert!(icon_info(&ctx, &mut memory, handle, u64::from(INFO), Some(true)), "{id} ExW");
        let words = measured(id, "ExW");
        assert_eq!((read(&mut memory, 8), read(&mut memory, 12)), hot, "{id}: ExW's hot spot as GetIconInfo's");
        let w_res_id = memory.read_bytes(INFO + 24, 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as u32).unwrap();
        assert_eq!(w_res_id, after(&words, "wResID").parse::<u32>().unwrap(), "{id}");
        let module: Vec<u16> = memory.read_bytes(INFO + 26, 520).unwrap().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        assert_eq!(format!("\"{}\"", String::from_utf16_lossy(&module)), after(&words, "mod"), "{id}");
    }
}

/// The planes are OTW's art, its hot spot where Windows' is: the arrow's
/// tip black at (0, 0) and see-through beside it; the I-beam monochrome,
/// its art moved right so its hot spot is Windows' (8, 9).
#[test]
fn a_system_cursors_planes_are_its_art_where_windows_points() {
    const UNDER: u32 = 0x00_FF00;
    let arrow = planes(Shape::Arrow.handle()).unwrap();
    assert_eq!((arrow.width, arrow.height, arrow.mono, arrow.hot), (32, 32, false, Some((0, 0))));
    assert_eq!(arrow.pixel(0, 0, UNDER, DI_NORMAL), 0, "its black tip");
    assert_eq!(arrow.pixel(31, 0, UNDER, DI_NORMAL), UNDER, "see-through");
    let ibeam = planes(Shape::IBeam.handle()).unwrap();
    let art = Shape::IBeam.image().unwrap();
    assert_eq!((ibeam.mono, ibeam.hot), (true, Some((8, 9))));
    let (dx, dy) = (8 - art.hot.0, 9 - art.hot.1);
    for (y, row) in art.rows.iter().enumerate() {
        for (x, c) in row.bytes().enumerate() {
            let shown = ibeam.pixel(x as i32 + dx, y as i32 + dy, UNDER, DI_NORMAL);
            match c {
                b'X' => assert_eq!(shown, 0, "({x}, {y})"),
                b'.' => assert_eq!(shown, 0xFF_FFFF, "({x}, {y})"),
                _ => assert_eq!(shown, UNDER, "({x}, {y})"),
            }
        }
    }
    // Any other handle: none.
    assert!(planes(0x1234).is_none());
    assert!(planes(Shape::DragCopy.handle()).is_none(), "OLE's drag cursors are not USER32's");
}
