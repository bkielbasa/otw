//! TB_ADDBITMAP as Windows answers it (#2554), replaying
//! `testdata/npp2554-add-windows.txt` (`npp2554.c`, run 52387855603,
//! Windows Server 2025), and a toolbar filled as Notepad++ fills its own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::{count, hot_toolbar, labelled_toolbar, repaint, TbProgram};
use super::*;

type Memory = crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../testdata/npp2554-add-windows.txt");
const TBADDBITMAP: u32 = 0x2_6000;
const MODULE: u32 = 0x40_0000;

/// The probe's picture, 4 x 4 and again beside and below itself.
const PICTURE: [Rgb; 16] = [
    0xC0C0C0, 0x808080, 0xDFDFDF, 0xFFFFFF, 0x000000, 0xFF0000, 0xC0C0C0, 0x123456, 0xC0C0C0, 0x00FF00, 0xF0F0F0, 0x808080, 0xFFFFFF, 0x0000FF, 0xDFDFDF, 0xC0C0C0,
];

/// A display bitmap of it.
fn picture(ctx: &ApiContext, w: i32, h: i32) -> u32 {
    let mut surface = Surface::new(w, h, 24);
    for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
        surface.put(x, y, PICTURE[(y % 4 * 4 + x % 4) as usize]);
    }
    gdi::insert_bitmap(ctx, surface)
}

/// The picture as a DIB of 32 bits, its columns' alpha 0xFF and 0x80 by
/// turns.
fn alpha_dib() -> Vec<u8> {
    let mut data = Vec::new();
    for value in [40u32, 4, 4, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        data.extend(value.to_le_bytes());
    }
    for row in PICTURE.chunks(4).rev() {
        data.extend(row.iter().enumerate().flat_map(|(x, colour)| (colour | if x % 2 == 0 { 0xFF00_0000 } else { 0x8000_0000 }).to_le_bytes()));
    }
    data
}

/// A display bitmap of one colour.
fn plain(ctx: &ApiContext, side: i32, colour: Rgb) -> u32 {
    let mut surface = Surface::new(side, side, 24);
    surface.pixels.fill(colour);
    gdi::insert_bitmap(ctx, surface)
}

/// TB_ADDBITMAP(count, { instance, id }).
fn add(ctx: &ApiContext, memory: &mut Memory, hwnd: u32, count: u32, instance: u32, id: u32) -> u32 {
    memory.write_u32(TBADDBITMAP, instance).unwrap();
    memory.write_u32(TBADDBITMAP + 4, id).unwrap();
    toolbar_proc(ctx, memory, hwnd, 0x413, count, TBADDBITMAP)
}

/// The toolbar's images (TB_GETIMAGELIST's).
fn images(ctx: &ApiContext, memory: &mut Memory, hwnd: u32) -> ImageList {
    let list = toolbar_proc(ctx, memory, hwnd, 0x431, 0, 0);
    ctx.shared.borrow().ext.get::<ImageLists>().get(&list).cloned().unwrap()
}

/// Every kept line: the answers and how many images the list has.
#[test]
fn bitmaps_are_counted_and_cut_as_windows_does() {
    let (mut ctx, mut memory, mut hwnd) = labelled_toolbar(4, 0);
    let mut named: HashMap<String, u32> = HashMap::new();
    let mut checked = 0;
    for line in WINDOWS.lines().filter(|l| !l.starts_with('#')) {
        if !line.starts_with(' ') {
            (ctx, memory, hwnd) = labelled_toolbar(4, 0);
            toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, 5 | 5 << 16);
            // The bitmap resource 308: 24 bits, 5 x 5.
            let mut data = Vec::new();
            for value in [40u32, 5, 5, 1 | 24 << 16, 0, 0, 0, 0, 0, 0] {
                data.extend(value.to_le_bytes());
            }
            data.extend([0x40; 80]);
            user::resource_module(&mut memory, MODULE, 2, 308, &data);
            named.clear();
            continue;
        }
        if let Some(want) = line.trim_start().strip_prefix("style 01: | ") {
            let list = images(&ctx, &mut memory, hwnd);
            let seen: Vec<String> = list.images[0].pixels.chunks(5).map(|row| row.iter().map(|p| format!("{:06X}", p.unwrap_or(0x010203))).collect::<Vec<_>>().join(" ")).collect();
            assert_eq!(seen.join(" | "), want, "{line}");
            checked += 1;
            continue;
        }
        if let Some(want) = line.trim_start().strip_prefix("image 0: | ") {
            let list = images(&ctx, &mut memory, hwnd);
            let kept = list.images[0].alpha.as_ref().expect("kept by its alpha");
            let seen: Vec<String> = kept.pixels.chunks(5).map(|row| row.iter().map(|p| format!("{:06X}", list_image::over(p & 0xFF_FFFF, p >> 24, 0xF0F0F0))).collect::<Vec<_>>().join(" ")).collect();
            assert_eq!(seen.join(" | "), want, "{line}");
            checked += 1;
            continue;
        }
        let (what, answer) = line.trim_start().strip_prefix("add ").unwrap().split_once(", count ").unwrap();
        let (count, answer) = answer.split_once(": ").unwrap();
        if what.contains("TB_SETBITMAPSIZE") {
            toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, 6 | 6 << 16);
        }
        let (instance, id) = match what.split(' ').next().unwrap() {
            "NULL" => (0, 0),
            "0x1234" => (0, 0x1234),
            "resource" => (MODULE, what.split(' ').nth(1).unwrap().parse().unwrap()),
            "one" => (0, picture(&ctx, 4, 4)),
            "loaded" => {
                ctx.shared.borrow_mut().uxtheme.themed = true;
                user::resource_module(&mut memory, MODULE, 2, 132, &alpha_dib());
                let load = ImportName::ByName("LoadImageA".into());
                (0, crate::win32::dispatch_with_memory(&ctx, &mut memory, "USER32.dll", &load, &[MODULE, 132, 0, 5, 5, 0x1020], 0).unwrap().value)
            }
            "D" => (0, picture(&ctx, 6, 6)),
            name @ ("A" | "B" | "C") => (0, *named.entry(name.into()).or_insert_with(|| picture(&ctx, 5, 5))),
            size => {
                let (w, h) = size.split_once('x').unwrap();
                (0, picture(&ctx, w.parse().unwrap(), h.parse().unwrap()))
            }
        };
        let first = add(&ctx, &mut memory, hwnd, count.parse().unwrap(), instance, id);
        let list = images(&ctx, &mut memory, hwnd);
        assert_eq!(format!("{first}; list 1, {} images of {}x{}", list.images.len(), list.width, list.height), answer, "{line}");
        checked += 1;
    }
    assert_eq!(checked, 31, "every line replayed");
}

/// Notepad++'s own toolbar (#2554): a bitmap for each button and none for
/// each separator, the buttons' images numbered without the separators.
/// The button after the separator shows its own picture, and what a
/// bitmap smaller than the images leaves is the button's face.
#[test]
fn a_separators_missing_bitmap_takes_no_image() {
    let buttons = [(0, 10, TBSTATE_ENABLED, 0, "", 0), (0, 0, 0, BTNS_SEP, "", 0), (1, 11, TBSTATE_ENABLED, 0, "", 0)];
    let (ctx, mut program) = hot_toolbar(4, TBSTYLE_FLAT, &buttons);
    program.send(&ctx, 0x420, 0, 20 | 20 << 16);
    for bitmap in [plain(&ctx, 20, 0x208040), 0, plain(&ctx, 16, 0x804020)] {
        program.write_u32(TBADDBITMAP, 0).unwrap();
        program.write_u32(TBADDBITMAP + 4, bitmap).unwrap();
        program.send(&ctx, 0x413, 1, TBADDBITMAP);
    }
    let seen = repaint(&ctx, &mut program);
    let colours = |program: &mut TbProgram, index: u32| {
        let r = program.rect_of(&ctx, index);
        [0x208040, 0x804020, 0].map(|colour| count(&seen, r, colour))
    };
    assert_eq!(colours(&mut program, 0), [400, 0, 0], "the first button's picture");
    assert_eq!(colours(&mut program, 2), [0, 256, 0], "the button's after the separator, no black round it");
}

/// The button face's colour is see through, a grey of the program's
/// bitmap is not; a resource's 0xC0C0C0 is.
#[test]
fn the_faces_colour_is_see_through() {
    let (ctx, mut memory, hwnd) = labelled_toolbar(4, 0);
    toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, 2 | 2 << 16);
    let mut data = Vec::new();
    for value in [40u32, 2, 2, 1 | 24 << 16, 0, 0, 0, 0, 0, 0] {
        data.extend(value.to_le_bytes());
    }
    data.extend([0xC0; 16]);
    user::resource_module(&mut memory, MODULE, 2, 5, &data);
    let (face, grey) = (plain(&ctx, 2, sys_color(15)), plain(&ctx, 2, 0xC0C0C0));
    for (instance, id) in [(0, face), (0, grey), (MODULE, 5)] {
        add(&ctx, &mut memory, hwnd, 1, instance, id);
    }
    let list = images(&ctx, &mut memory, hwnd);
    let shown: Vec<Option<Rgb>> = list.images.iter().map(|image| image.pixels[0]).collect();
    assert_eq!(shown, [None, Some(0xC0C0C0), None]);
}
