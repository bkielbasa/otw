//! Shell icons: OTW's own (drawn from shapes, `icon_art`), and the genuine
//! icons stored in program files (`RT_GROUP_ICON` / `RT_ICON` resources).
//! The older 16-pixel pixel art is gone (#1822): what the shell shows of
//! its own is an [`Art`], what a program has is a [`Bitmap`], and a place
//! that shows either takes a [`Picture`].

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{win32::icon, win32::user::Painter};

/// A decoded icon; `None` pixels are transparent.
pub use crate::win32::icon::IconImage as Bitmap;

/// A window's own icon image with the planes it was made of, which say
/// what its pixels draw over what is under them (#2111).
pub use crate::win32::user::icon_shown::Shown;

/// OTW's own icons, drawn from shapes (`icon_art`, #1815, #1822): the
/// shell draws these wherever it shows one of its own.
pub use crate::shell::icon_art::{Art, Badge, Page, Picture};

/// Draw OTW's `art` `size` pixels square at (x, y), a symbol in the text's
/// colour.
pub fn show(p: &mut Painter<'_>, art: Art, x: i32, y: i32, size: i32) {
    crate::shell::icon_art::draw(p, art, x, y, size, crate::win32::theme::text());
}

/// The network symbol of the notification area for what it shows
/// (`wlan::shown`): a cable, Wi-Fi's fan with its signal (lit arcs, the
/// rest dim, so the level is told by shape), airplane mode; a "!" on amber
/// when the internet is not there, a cross when not connected.
/// `wifi`: the computer has Wi-Fi (its fan, crossed, for disconnected).
pub fn network(shown: super::wlan::Shown, wifi: bool) -> Art {
    use super::wlan::{Reach, Shown};
    let badge = |reach: Reach| if matches!(reach, Reach::NoInternet | Reach::SignIn) { Badge::NoInternet } else { Badge::None };
    match shown {
        Shown::Airplane => Art::Airplane,
        Shown::Cable(reach) => Art::Wired(badge(reach)),
        Shown::Wifi { bars, reach } => Art::Wifi { bars: bars.clamp(1, 4), badge: badge(reach) },
        Shown::Connecting => Art::Wifi { bars: 0, badge: Badge::None },
        Shown::Disconnected if wifi => Art::Wifi { bars: 0, badge: Badge::Off },
        Shown::Disconnected => Art::Wired(Badge::Off),
    }
}

/// Draw `bitmap` scaled to `size` pixels square with its top-left at (x, y).
pub fn draw(p: &mut Painter<'_>, bitmap: &Bitmap, x: i32, y: i32, size: i32, selected: bool) {
    // Zoomed (#1802): drawn at its size on the screen from the bitmap.
    if p.zoom.active() {
        let (zoom, side) = (p.zoom, p.zoom.size(size));
        return p.unzoomed(|p| draw(p, bitmap, zoom.map_x(x), zoom.map_y(y), side, selected));
    }
    for dy in 0..size {
        let sy = dy * bitmap.height / size;
        for dx in 0..size {
            let sx = dx * bitmap.width / size;
            let Some(mut rgb) = bitmap.pixels[(sy * bitmap.width + sx) as usize] else {
                continue;
            };
            if selected && (dx + dy) % 2 == 0 {
                // Selected icons are dithered with the accent.
                rgb = crate::win32::theme::accent();
            }
            p.pixel(x + dx, y + dy, rgb);
        }
    }
}

/// [`draw`] of an icon with the planes OTW keeps of it (a notification-area
/// icon, #2141): the same place and size (nearest neighbour), each pixel
/// what its planes draw over what is under it, as DrawIconEx's DI_NORMAL
/// (where the AND mask is 1 what is under XOR its colour; a 32-bit icon's
/// alpha blended). Without planes, [`draw`].
pub fn draw_with_planes(p: &mut Painter<'_>, bitmap: &Bitmap, planes: Option<&crate::win32::user::icon_planes::IconPlanes>, x: i32, y: i32, size: i32) {
    let Some(planes) = planes.filter(|planes| planes.width > 0 && planes.height > 0) else {
        return draw(p, bitmap, x, y, size, false);
    };
    if p.zoom.active() {
        let (zoom, side) = (p.zoom, p.zoom.size(size));
        return p.unzoomed(|p| draw_with_planes(p, bitmap, Some(planes), zoom.map_x(x), zoom.map_y(y), side));
    }
    for dy in 0..size {
        let sy = dy * planes.height / size;
        for dx in 0..size {
            let sx = dx * planes.width / size;
            let under = p.under(x + dx, y + dy);
            p.pixel(x + dx, y + dy, planes.pixel(sx, sy, under, crate::win32::user::icon_planes::DI_NORMAL));
        }
    }
}

/// Draw the shortcut arrow over an icon drawn at (x, y) with `size`, in
/// its lower left corner.
pub fn draw_shortcut_overlay(p: &mut Painter<'_>, x: i32, y: i32, size: i32) {
    let side = shortcut_side(size);
    show(p, Art::Shortcut, x, y + size - side, side);
}

/// The side of the shortcut arrow over an icon of `size`.
pub fn shortcut_side(size: i32) -> i32 {
    (size * 3 / 8).max(8)
}

/// The icon of one of OTW's own programs (#2412), by its file's name:
/// their files are a few hundred bytes with no icon in them, so a
/// program file of that name without one shows by this.
pub fn own_program(name: &str) -> Option<Art> {
    match name.to_ascii_uppercase().as_str() {
        "NOTEPAD.EXE" => Some(Art::Notepad),
        "CALC.EXE" => Some(Art::Calculator),
        _ => None,
    }
}

// ── Icons inside PE files ────────────────────────────────────────────────

/// The program's first icon at `size` (16 or 32), decoded.
pub fn from_pe(bytes: &[u8], size: i32) -> Option<Bitmap> {
    from_pe_at(bytes, size, 0)
}

/// Icon `index` of a program file (32- or 64-bit) at `size`, as a
/// shortcut's icon location names it: the index-th icon group, or with a
/// negative index the group with the resource id -`index`.
pub fn from_pe_at(bytes: &[u8], size: i32, index: i32) -> Option<Bitmap> {
    use crate::kernel::resources;
    const RT_ICON: u32 = 3;
    const RT_GROUP_ICON: u32 = 14;
    let image = crate::kernel::pe::PeImage::parse(bytes.to_vec()).ok()?;
    let name = if index < 0 {
        index.unsigned_abs()
    } else {
        *resources::names(&image, RT_GROUP_ICON).get(index as usize)?
    };
    let group = resources::find(&image, RT_GROUP_ICON, Some(name))?;
    let id = icon::pick(group, size)?;
    let bitmap = icon::decode_dib(resources::find(&image, RT_ICON, Some(id))?)?;
    Some(icon::scale(&bitmap, size))
}

#[cfg(test)]
pub(crate) mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn otws_own_programs_show_by_their_own_icons() {
        assert_eq!(own_program("notepad.exe"), Some(Art::Notepad));
        assert_eq!(own_program("CALC.EXE"), Some(Art::Calculator));
        assert_eq!(own_program("WORDPAD.EXE"), None);
    }

    /// An icon group naming one 2x2 icon `id`, and that icon: a 32-bit
    /// DIB of `color` with an all-opaque mask.
    pub(crate) fn icon_resources(group: u32, id: u32, color: u32) -> Vec<(u32, u32, Vec<u8>)> {
        let mut dib = Vec::new();
        for value in [40u32, 2, 4] {
            dib.extend(value.to_le_bytes());
        }
        dib.extend(1u16.to_le_bytes());
        dib.extend(32u16.to_le_bytes());
        dib.extend([0u8; 24]);
        for _ in 0..4 {
            dib.extend((color | 0xFF00_0000).to_le_bytes());
        }
        dib.extend([0u8; 8]); // AND mask: two rows of 4 bytes
        let mut entry = vec![2u8, 2, 0, 0, 1, 0, 32, 0];
        entry.extend((dib.len() as u32).to_le_bytes());
        entry.extend((id as u16).to_le_bytes());
        let mut directory = vec![0u8, 0, 1, 0, 1, 0];
        directory.extend(entry);
        vec![(14, group, directory), (3, id, dib)]
    }

    #[test]
    fn a_64_bit_programs_icons_are_read_by_index_or_id() {
        // Firefox is a 64-bit program: its shortcut shows its own icon.
        let mut resources = icon_resources(1, 1, 0xFF0000);
        resources.extend(icon_resources(32, 2, 0x00FF00));
        for is64 in [true, false] {
            let bytes = crate::kernel::resources::testing::image_with(is64, &resources);
            let first = from_pe(&bytes, 16).expect("an icon");
            assert_eq!((first.width, first.height), (16, 16));
            assert_eq!(first.pixels[0], Some(0xFF0000));
            // Index 1: the second group; -32: the group with id 32.
            for index in [1, -32] {
                let second = from_pe_at(&bytes, 32, index).expect("the second icon");
                assert_eq!(second.pixels[0], Some(0x00FF00), "{index}");
            }
            assert!(from_pe_at(&bytes, 32, 2).is_none());
        }
    }

    #[test]
    fn program_icons_are_read_from_pe_resources() {
        let Some(bytes) = crate::test_binary("win95/NOTEPAD.EXE") else {
            return;
        };
        let large = from_pe(&bytes, 32).expect("Notepad has an icon");
        assert_eq!((large.width, large.height), (32, 32));
        let opaque = large.pixels.iter().filter(|p| p.is_some()).count();
        assert!(
            opaque > 200 && opaque < 1024,
            "icon has a transparent outline, {opaque} opaque pixels"
        );
        let small = from_pe(&bytes, 16).unwrap();
        assert_eq!(small.width, 16);
    }
}
