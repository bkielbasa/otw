//! The system's cursors (LoadCursor(NULL, IDC_*): one shared handle each,
//! drawn from OTW's own art) as GetIconInfo, GetIconInfoEx and DrawIcon
//! see them (#2142). Measured (`scripts/windows-oracle/icon2141.c`, run
//! 51767466918, Windows Server 2025 and 2022 alike, 96 DPI): each answers
//! TRUE, fIcon 0, a 32 x 32 1-bit mask and 32-bit colour bitmap (IDC_IBEAM
//! and IDC_CROSS monochrome: a mask 32 x 64, no colour bitmap), wResID its
//! IDC number and szModName "USER32" (IDC_WAIT and IDC_APPSTARTING,
//! animated: 0 and nothing), at the hot spots in [`WINDOWS`].
//!
//! The planes are OTW's art (`cursor::Shape::image`) in a 32 x 32 square,
//! placed so that its hot spot is Windows' where the art fits there; where
//! it would be cut off at the top or left (IDC_SIZEWE, IDC_SIZENS, IDC_NO,
//! IDC_UPARROW, whose art points elsewhere) as near as it fits, its hot
//! spot where the art's is: what GetIconInfo gives is what OTW shows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::icon_planes::{IconOrigin, IconPlanes};
use crate::win32::cursor::{self, Shape};

/// The system cursors' side at 96 DPI (SM_CXCURSOR, measured).
pub const SIDE: i32 = 32;

/// Windows' hot spot of each system cursor, whether it is monochrome and
/// whether it is animated (no resource id or module), as measured.
pub const WINDOWS: [(u32, (i32, i32), bool, bool); 14] = [
    (cursor::IDC_ARROW, (0, 0), false, false),
    (cursor::IDC_IBEAM, (8, 9), true, false),
    (cursor::IDC_WAIT, (16, 16), false, true),
    (cursor::IDC_CROSS, (16, 16), true, false),
    (cursor::IDC_UPARROW, (4, 0), false, false),
    (cursor::IDC_SIZENWSE, (8, 8), false, false),
    (cursor::IDC_SIZENESW, (8, 8), false, false),
    (cursor::IDC_SIZEWE, (11, 4), false, false),
    (cursor::IDC_SIZENS, (4, 11), false, false),
    (cursor::IDC_SIZEALL, (11, 11), false, false),
    (cursor::IDC_NO, (8, 8), false, false),
    (cursor::IDC_HAND, (6, 0), false, false),
    (cursor::IDC_APPSTARTING, (0, 8), false, true),
    (cursor::IDC_HELP, (0, 0), false, false),
    // (LoadCursor(NULL, IDC_SIZE) and IDC_ICON are NULL on Windows; OTW
    // gives IDC_SIZEALL's and IDC_ARROW's handles, which answer as those.)
];

fn measured(handle: u32) -> Option<(u32, (i32, i32), bool, bool)> {
    let id = Shape::system_id(handle)?;
    WINDOWS.iter().find(|m| m.0 == id).copied()
}

/// The planes of system cursor `handle`; None for any other handle.
pub fn planes(handle: u32) -> Option<IconPlanes> {
    let (_, hot, mono, _) = measured(handle)?;
    let art = Shape::of_handle(handle).image()?;
    let (ox, oy) = ((hot.0 - art.hot.0).max(0), (hot.1 - art.hot.1).max(0));
    let count = (SIDE * SIDE) as usize;
    let (mut and, mut image) = (vec![true; count], vec![0u32; count]);
    for (y, row) in art.rows.iter().enumerate() {
        for (x, c) in row.bytes().enumerate() {
            let colour = match c {
                b'X' => 0,
                b'.' => 0xFF_FFFF,
                _ => continue,
            };
            let (px, py) = (x as i32 + ox, y as i32 + oy);
            if px >= SIDE || py >= SIDE {
                continue;
            }
            let at = (py * SIDE + px) as usize;
            and[at] = false;
            // (A colour one opaque where it shows, see-through by its
            // alpha 0 elsewhere.)
            image[at] = if mono { colour } else { 0xFF00_0000 | colour };
        }
    }
    Some(IconPlanes { width: SIDE, height: SIDE, and, image, alpha: !mono, premultiplied: false, mono, hot: Some((art.hot.0 + ox, art.hot.1 + oy)) })
}

/// Where system cursor `handle` came from, as GetIconInfoEx says: its
/// IDC number and USER32, an animated one nothing.
pub fn origin(handle: u32) -> Option<IconOrigin> {
    let (id, _, _, animated) = measured(handle)?;
    if animated {
        return Some(IconOrigin::default());
    }
    Some(IconOrigin { id: id as u16, module: "USER32".encode_utf16().collect(), name: Vec::new() })
}
