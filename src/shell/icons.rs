//! Shell icons: a small built-in set in the Win95 style, and the genuine
//! icons stored in program files (`RT_GROUP_ICON` / `RT_ICON` resources).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{win32::gfx::Rgb, win32::icon, win32::user::Painter};

/// A decoded icon; `None` pixels are transparent.
/// A decoded icon; `None` pixels are transparent.
pub use crate::win32::icon::IconImage as Bitmap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Folder,
    Document,
    TextDocument,
    Picture,
    Program,
    Computer,
    Drive,
    Run,
    ShutDown,
    Shortcut,
    Shield,
    /// Settings: a gear.
    Settings,
    /// A person (accounts).
    User,
    /// A screen (display settings).
    Display,
    /// A brick wall (the firewall).
    Firewall,
    /// An arrow down into a circle (updates).
    Update,
    /// A clock face (date and time).
    Clock,
    /// A screen on a cable (the network, connected).
    Network,
    /// The same, crossed out (no network).
    NoNetwork,
    /// A window with a graph (Task Manager).
    Tasks,
    /// The Bluetooth rune on blue.
    Bluetooth,
    /// A loudspeaker (sound).
    Speaker,
}

const FOLDER: &str = "\
................\
................\
..ooooo.........\
.oyyyyyo........\
oyyyyyyyoooooo..\
owwwwwwwwwwwwyok\
owyyyyyyyyyyyyok\
owyyyyyyyyyyyyok\
owyyyyyyyyyyyyok\
owyyyyyyyyyyyyok\
owyyyyyyyyyyyyok\
owyyyyyyyyyyyyok\
owyyyyyyyyyyyyok\
okkkkkkkkkkkkkkk\
................\
................";

const DOCUMENT: &str = "\
..kkkkkkkkk.....\
..kwwwwwwwkk....\
..kwwwwwwwkwk...\
..kwwwwwwwkkkk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kkkkkkkkkkkk..\
................";

const TEXT_DOCUMENT: &str = "\
..kkkkkkkkk.....\
..kwwwwwwwkk....\
..kwwwwwwwkwk...\
..kwkkkkwwkkkk..\
..kwwwwwwwwwwk..\
..kwkkkkkkkkwk..\
..kwwwwwwwwwwk..\
..kwkkkkkkkkwk..\
..kwwwwwwwwwwk..\
..kwkkkkkkkkwk..\
..kwwwwwwwwwwk..\
..kwkkkkkkwwwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kkkkkkkkkkkk..\
................";

const PICTURE: &str = "\
..kkkkkkkkk.....\
..kwwwwwwwkk....\
..kwwwwwwwkwk...\
..kwwwwwwwkkkk..\
..kwccccccccwk..\
..kwccyycccBwk..\
..kwccyyccBBwk..\
..kwcccccBBBwk..\
..kwGGcccBBBwk..\
..kwGGGrrrBBwk..\
..kwGGGrrrrrwk..\
..kwccccccccwk..\
..kwwwwwwwwwwk..\
..kwwwwwwwwwwk..\
..kkkkkkkkkkkk..\
................";

const PROGRAM: &str = "\
................\
................\
.LLLLLLLLLLLLLL.\
LaaaaaaaaaaaaaaL\
LaaaaaaaaaawawaL\
LaaaaaaaaaaaaaaL\
LddddddddddddddL\
LddddddddddddddL\
LddddddddddddddL\
LddddddddddddddL\
LddddddddddddddL\
LddddddddddddddL\
LddddddddddddddL\
.LLLLLLLLLLLLLL.\
................\
................";

const COMPUTER: &str = "\
..kkkkkkkkkkkk..\
..klllllllllllk.\
..klkkkkkkkkglk.\
..klkccccccwglk.\
..klkccccccwglk.\
..klkccccccwglk.\
..klwwwwwwwwglk.\
..kllllllllllgk.\
..kgggggggggggk.\
...kkkkkkkkkkk..\
....kllllllgk...\
..kkkkkkkkkkkkk.\
.kwlllllllllllgk\
.klllllllkkkllgk\
.kgggggggggggggk\
.kkkkkkkkkkkkkkk";

const DRIVE: &str = "\
................\
................\
................\
................\
................\
................\
..kkkkkkkkkkkkk.\
.kwwwwwwwwwwwwgk\
kwllllllllllllgk\
kwllllllllllllgk\
klllllllllllGGgk\
kggggggggggggggk\
.kkkkkkkkkkkkkk.\
................\
................\
................";

const RUN: &str = "\
................\
...kkkkkkkkkkk..\
...kbbbbbbbbbk..\
...kwwwwwwwwwk..\
...kwwwwwwwwwk..\
...kwwwwwwwwwk..\
...kwwwwwwwwwk..\
...kkkkkkkkkkk..\
.......kk.......\
......kkkk......\
.....kkkkkk.....\
.......kk.......\
.......kk.......\
....kkkkkkkk....\
....kllllllk....\
....kkkkkkkk....";

const SHUT_DOWN: &str = "\
................\
..kkkkkkkkkkkk..\
..klllllllllllk.\
..klkkkkkkkkglk.\
..klkbbbbbbwglk.\
..klkbbyybbwglk.\
..klkbbyybbwglk.\
..klkbbbbbbwglk.\
..klwwwwwwwwglk.\
..kllllllllllgk.\
..kgggggggggggk.\
...kkkkkkkkkkk..\
....kllllllgk...\
..kkkkkkkkkkkkk.\
..kgggggggggggk.\
..kkkkkkkkkkkkk.";

/// The firewall: a shield in the accent, with a light edge.
const SHIELD: &str = "\
.......ww.......\
.....wwaaww.....\
...wwaaaaaaww...\
.wwaaaaaaaaaaww.\
.waaaaaawaaaaaw.\
.waaaaaawaaaaaw.\
.waaaaaawaaaaaw.\
.waaawwwwwwwaaw.\
.waaaaaawaaaaaw.\
..waaaaawaaaaw..\
..waaaaawaaaaw..\
...waaaawaaaw...\
....waaawaaw....\
.....waaaaw.....\
......waaw......\
.......ww.......";

/// A down arrow in a blue circle, for updates.
const UPDATE: &str = "\
.....aaaaaa.....\
...aaaaaaaaaa...\
..aaaaawwaaaaa..\
.aaaaaawwaaaaaa.\
.aaaaaawwaaaaaa.\
aaaaaaawwaaaaaaa\
aaaaaaawwaaaaaaa\
aaaawaawwaawaaaa\
aaaaawawwawaaaaa\
aaaaaawwwwaaaaaa\
.aaaaaawwaaaaaa.\
.aaaaaaaaaaaaaa.\
..aaawwwwwwaaa..\
...aaaaaaaaaa...\
.....aaaaaa.....\
................";

/// A gear, for Settings.
const SETTINGS: &str = "\
......llll......\
..ll..lggl..ll..\
.lggllggggllggl.\
.lggggggggggggl.\
..lggggllggggl..\
..lgggl..lgggl..\
llggl......lggll\
lgggl......lgggl\
lgggl......lgggl\
llggl......lggll\
..lgggl..lgggl..\
..lggggllggggl..\
.lggggggggggggl.\
.lggllggggllggl.\
..ll..lggl..ll..\
......llll......";

/// A person's head and shoulders, for accounts.
const USER: &str = "\
................\
......aaaa......\
.....aaaaaa.....\
....aaaaaaaa....\
....aaaaaaaa....\
....aaaaaaaa....\
.....aaaaaa.....\
......aaaa......\
................\
....aaaaaaaa....\
..aaaaaaaaaaaa..\
.aaaaaaaaaaaaaa.\
.aaaaaaaaaaaaaa.\
.aaaaaaaaaaaaaa.\
.aaaaaaaaaaaaaa.\
................";

/// A screen on its stand, for display settings.
const DISPLAY: &str = "\
................\
LLLLLLLLLLLLLLLL\
LddddddddddddddL\
LdaaaaaaaaaaaadL\
LdaaaaaaaaaaaadL\
LdaaaaaaaaaaaadL\
LdaaaaaaaaaaaadL\
LdaaaaaaaaaaaadL\
LdaaaaaaaaaaaadL\
LdaaaaaaaaaaaadL\
LddddddddddddddL\
LLLLLLLLLLLLLLLL\
......LddL......\
......LddL......\
...LLLLLLLLLL...\
................";

/// A brick wall, for the firewall.
const FIREWALL: &str = "\
................\
oooooooooooooooo\
oyyyyyyoyyyyyyyo\
oyyyyyyoyyyyyyyo\
oooooooooooooooo\
oyyyoyyyyyyyoyyo\
oyyyoyyyyyyyoyyo\
oooooooooooooooo\
oyyyyyyoyyyyyyyo\
oyyyyyyoyyyyyyyo\
oooooooooooooooo\
oyyyoyyyyyyyoyyo\
oyyyoyyyyyyyoyyo\
oooooooooooooooo\
................\
................";

/// A clock face, its hands at three.
const CLOCK: &str = "\
.....LLLLLL.....\
...LLwwwwwwLL...\
..LwwwwkwwwwwL..\
.LwwwwwkwwwwwwL.\
.LwwwwwkwwwwwwL.\
LwwwwwwkwwwwwwwL\
LwwwwwwkwwwwwwwL\
LwwwwwwkkkkkwwwL\
LwwwwwwwwwwwwwwL\
LwwwwwwwwwwwwwwL\
.LwwwwwwwwwwwwL.\
.LwwwwwwwwwwwwL.\
..LwwwwwwwwwwL..\
...LLwwwwwwLL...\
.....LLLLLL.....\
................";

/// A screen on a network cable.
const NETWORK: &str = "\
................\
..kkkkkkkkkkkk..\
..kaaaaaaaaaak..\
..kaaaaaaaaaak..\
..kaaaaaaaaaak..\
..kaaaaaaaaaak..\
..kaaaaaaaaaak..\
..kkkkkkkkkkkk..\
.......kk.......\
.....kkkkkk.....\
.......LL.......\
.......LL.......\
...LLLLLLLLLL...\
...L........L...\
..LLL......LLL..\
..LLL......LLL..";

/// A dark screen, its cable crossed out.
const NO_NETWORK: &str = "\
................\
..kkkkkkkkkkkk..\
..kddddddddddk..\
..kddddddddddk..\
..kddddddddddk..\
..kddddddddddk..\
..kddddddddddk..\
..kkkkkkkkkkkk..\
.......kk.......\
.....kkkkkk.....\
.......LL.r...r.\
.......LL..r.r..\
...LLLLLLLL.r...\
...L.......r.r..\
..LLL.....r...r.\
..LLL...........";

/// The Bluetooth rune, white on a blue oval.
const BLUETOOTH: &str = "\
................\
....aaaaaaaa....\
...aaaawaaaaa...\
...aaaawwaaaa...\
..aaaaawawaaaa..\
..aaawawaawaaa..\
..aaaawwawaaaa..\
..aaaaawwaaaaa..\
..aaaaawwaaaaa..\
..aaaawwawaaaa..\
..aaawawaawaaa..\
..aaaaawawaaaa..\
...aaaawwaaaa...\
...aaaawaaaaa...\
....aaaaaaaa....\
................";

/// A window showing a graph of the processor's load.
const TASKS: &str = "\
................\
kkkkkkkkkkkkkkkk\
kaaaaaaaaaaaaaak\
kkkkkkkkkkkkkkkk\
kddddddddddddddk\
kddddddddddGGddk\
kdddddddddGddGdk\
kddddddddGddddGk\
kddGdddddGdddddk\
kdGdGdddGddddddk\
kGdddGdGdddddddk\
kddddddGdddddddk\
kddddddddddddddk\
kkkkkkkkkkkkkkkk\
................\
................";

/// A loudspeaker with sound waves (sound).
const SPEAKER: &str = "\
................\
................\
.......k......l.\
......kk...l...l\
.....kLk....l..l\
kkkkkLLk..l..l.l\
kLLLLLLk...l.l.l\
kLLLLLLk...l.l.l\
kLLLLLLk...l.l.l\
kLLLLLLk...l.l.l\
kkkkkLLk..l..l.l\
.....kLk....l..l\
......kk...l...l\
.......k......l.\
................\
................";

/// The shortcut overlay arrow, drawn at the icon's bottom-left.
const SHORTCUT: &str = "\
kkkkkkkk\
kwwwwwwk\
kwwkkkwk\
kwwwkkwk\
kwwkwkwk\
kwkwwwwk\
kwwwwwwk\
kkkkkkkk";

fn color(code: u8) -> Option<Rgb> {
    Some(match code {
        b'k' => 0x000000,
        b'w' => 0xFFFFFF,
        b'g' => 0x808080,
        b'l' => 0xC0C0C0,
        // Folders: a warm amber rather than Win95's pure yellow.
        b'y' => 0xF4C752,
        b'o' => 0xB8862B,
        // The generic program: a dark window with an accent title bar.
        b'a' => 0x4C8DFF,
        b'd' => 0x2C2C31,
        b'L' => 0xB4B4BC,
        b'b' => 0x000080,
        b'c' => 0x00FFFF,
        b'B' => 0x0000FF,
        b'r' => 0xFF0000,
        b'G' => 0x008000,
        _ => return None,
    })
}

fn from_art(art: &str) -> Bitmap {
    let side = (art.len() as f64).sqrt() as i32;
    Bitmap {
        width: side,
        height: side,
        pixels: art.bytes().map(color).collect(),
    }
}

pub fn builtin(icon: Builtin) -> Bitmap {
    from_art(match icon {
        Builtin::Folder => FOLDER,
        Builtin::Document => DOCUMENT,
        Builtin::TextDocument => TEXT_DOCUMENT,
        Builtin::Picture => PICTURE,
        Builtin::Program => PROGRAM,
        Builtin::Computer => COMPUTER,
        Builtin::Drive => DRIVE,
        Builtin::Run => RUN,
        Builtin::ShutDown => SHUT_DOWN,
        Builtin::Shortcut => SHORTCUT,
        Builtin::Shield => SHIELD,
        Builtin::Settings => SETTINGS,
        Builtin::User => USER,
        Builtin::Display => DISPLAY,
        Builtin::Firewall => FIREWALL,
        Builtin::Update => UPDATE,
        Builtin::Clock => CLOCK,
        Builtin::Network => NETWORK,
        Builtin::NoNetwork => NO_NETWORK,
        Builtin::Tasks => TASKS,
        Builtin::Bluetooth => BLUETOOTH,
        Builtin::Speaker => SPEAKER,
    })
}

/// Draw `bitmap` scaled to `size` pixels square with its top-left at (x, y).
pub fn draw(p: &mut Painter<'_>, bitmap: &Bitmap, x: i32, y: i32, size: i32, selected: bool) {
    for dy in 0..size {
        let sy = dy * bitmap.height / size;
        for dx in 0..size {
            let sx = dx * bitmap.width / size;
            let Some(mut rgb) = bitmap.pixels[(sy * bitmap.width + sx) as usize] else {
                continue;
            };
            if selected && (dx + dy) % 2 == 0 {
                // Selected icons are dithered with the accent.
                rgb = crate::win32::theme::ACCENT;
            }
            p.pixel(x + dx, y + dy, rgb);
        }
    }
}

/// Draw the shortcut arrow over an icon drawn at (x, y) with `size`.
pub fn draw_shortcut_overlay(p: &mut Painter<'_>, x: i32, y: i32, size: i32) {
    let overlay = builtin(Builtin::Shortcut);
    let side = if size >= 32 { 10 } else { 8 };
    draw(p, &overlay, x, y + size - side, side, false);
}

// ── Icons inside PE files ────────────────────────────────────────────────

fn u16_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u16::from_le_bytes(bytes.get(offset..offset + 2)?.try_into().ok()?) as u32)
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

struct Resources<'a> {
    bytes: &'a [u8],
    image: &'a crate::kernel::pe::PeImage,
    base: usize,
}

impl Resources<'_> {
    /// Entries of the directory at `offset` (relative to the section) as
    /// (name or id, offset to data, is subdirectory).
    fn entries(&self, offset: usize) -> Vec<(u32, usize, bool)> {
        let at = self.base + offset;
        let count =
            u16_at(self.bytes, at + 12).unwrap_or(0) + u16_at(self.bytes, at + 14).unwrap_or(0);
        (0..count.min(512) as usize)
            .filter_map(|index| {
                let entry = at + 16 + index * 8;
                let name = u32_at(self.bytes, entry)?;
                let data = u32_at(self.bytes, entry + 4)?;
                Some((name, (data & 0x7FFF_FFFF) as usize, data & 0x8000_0000 != 0))
            })
            .collect()
    }

    /// Data of the first language of resource (`kind`, `name`); `None`
    /// name takes the first resource of the type.
    fn find(&self, kind: u32, name: Option<u32>) -> Option<&[u8]> {
        let (_, types, _) = self
            .entries(0)
            .into_iter()
            .find(|(id, _, dir)| *id == kind && *dir)?;
        let (_, names, _) = self
            .entries(types)
            .into_iter()
            .find(|(id, _, dir)| *dir && name.map_or(true, |n| *id == n))?;
        let (_, leaf, _) = *self.entries(names).first()?;
        let rva = u32_at(self.bytes, self.base + leaf)?;
        let size = u32_at(self.bytes, self.base + leaf + 4)? as usize;
        let offset = self.image.rva_to_offset(rva)?;
        self.bytes.get(offset..offset + size)
    }
}

/// The program's first icon at `size` (16 or 32), decoded.
pub fn from_pe(bytes: &[u8], size: i32) -> Option<Bitmap> {
    let image = crate::kernel::pe::PeImage::parse(bytes.to_vec()).ok()?;
    let pe = u32_at(bytes, 0x3C)? as usize;
    let optional = pe + 24;
    if u16_at(bytes, optional)? != 0x10B {
        return None;
    }
    let rsrc_rva = u32_at(bytes, optional + 96 + 2 * 8)?;
    if rsrc_rva == 0 {
        return None;
    }
    let resources = Resources {
        bytes,
        image: &image,
        base: image.rva_to_offset(rsrc_rva)?,
    };
    let group = resources.find(14, None)?;
    let id = icon::pick(group, size)?;
    let bitmap = icon::decode_dib(resources.find(3, Some(id))?)?;
    Some(icon::scale(&bitmap, size))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn builtin_icons_are_square() {
        for icon in [
            Builtin::Folder,
            Builtin::Computer,
            Builtin::Picture,
            Builtin::Shortcut,
            Builtin::Settings,
            Builtin::User,
            Builtin::Display,
            Builtin::Firewall,
            Builtin::Clock,
            Builtin::Network,
            Builtin::NoNetwork,
            Builtin::Tasks,
            Builtin::Bluetooth,
            Builtin::Speaker,
        ] {
            let bitmap = builtin(icon);
            assert_eq!(bitmap.pixels.len() as i32, bitmap.width * bitmap.height);
        }
        let bluetooth = builtin(Builtin::Bluetooth);
        assert_eq!((bluetooth.width, bluetooth.height), (16, 16));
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
