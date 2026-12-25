//! A report list's images the parent keeps (I_IMAGECALLBACK, #1920):
//! WinSCP's file panels set the shell's system image lists on their list
//! views and answer each row's image through LVN_GETDISPINFO, and OTW
//! never asked, so no row had an icon.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::icon::IconImage;

/// What Windows printed (`scripts/windows-oracle/lvimg1920.c`, comctl32
/// version 6, run 51639616396; x86 and x64 alike).
const WINDOWS: &str = include_str!("../../testdata/lvimg1920-windows.txt");

const LVN_GETDISPINFOW: i32 = -177;
const LVN_GETDISPINFOA: i32 = -150;
const IMAGES: u32 = 0x7920;
/// The images' colours: 0 red, 1 green, 2 blue, 3 yellow.
const SOLID: [u32; 4] = [0xFF_0000, 0x00_FF00, 0x00_00FF, 0xFF_FF00];

/// The probe's list: columns Name and Type, a small image list of four
/// solid images, and its five items: a text with no LVIF_IMAGE; a text
/// with I_IMAGECALLBACK; LPSTR_TEXTCALLBACK with I_IMAGECALLBACK;
/// LPSTR_TEXTCALLBACK with image 1; a text with I_IMAGENONE.
fn probe_list(ptr: u32) -> (ApiContext, Program, u32) {
    use crate::win32::nt6::testing::wide;
    let (ctx, mut program, list) = program_list(ptr, LVS_REPORT);
    fill(&ctx, &mut program, list, &[("Name", 150), ("Type", 150)], &[]);
    let images = (0..4).map(|i| IconImage { width: 16, height: 16, pixels: vec![Some(SOLID[i]); 256] }.into()).collect();
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(IMAGES, crate::win32::commctrl::ImageList { width: 16, height: 16, images, ..Default::default() });
    send(&ctx, &mut program, list, 0x1003, 1, IMAGES);
    for (index, (mask, label, image)) in [(1, Some("no image"), 0), (3, Some("callback"), -1), (3, None, -1), (3, None, 1), (3, Some("none"), -2)].into_iter().enumerate() {
        let text = match label {
            Some(label) => {
                let at = 0x6_8000 + 0x100 * index as u32;
                program.write_bytes(at, &wide(label)).unwrap();
                at
            }
            None => LPSTR_TEXTCALLBACK,
        };
        let item = 0x5_1000;
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
        for (field, value) in [(0, mask), (1, index as u32), (2, 0), (5, text), (7, image as u32)] {
            view.set(&mut program, field, value);
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x104D, 0, item), index as u32);
    }
    program.take();
    (ctx, program, list)
}

/// LVM_GETITEMW with LVIF_IMAGE of each item: the images.
fn images(ctx: &ApiContext, program: &mut Program, list: u32) -> Vec<i32> {
    (0..5u32)
        .map(|index| {
            let item = 0x5_2000;
            let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, item);
            for (field, value) in [(0, 2), (1, index), (2, 0), (7, 77)] {
                view.set(program, field, value);
            }
            assert_eq!(listview_proc(ctx, program, list, 0x104B, 0, item), 1);
            view.get32(program, 7) as i32
        })
        .collect()
}

/// A WM_PAINT into a bitmap: the colour in the middle of each item's
/// LVIR_ICON (as the probe's GetPixel), by the images' numbers ("white"
/// for the background).
fn painted(ctx: &ApiContext, program: &mut Program, list: u32) -> Vec<String> {
    let gdi = |program: &mut Program, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(ctx, program, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap().value;
    let dc = gdi(program, "CreateCompatibleDC", &[0]);
    let bitmap = gdi(program, "CreateBitmap", &[300, 200, 1, 32, 0]);
    gdi(program, "SelectObject", &[dc, bitmap]);
    send(ctx, program, list, 0x000F, dc, 0);
    let centres: Vec<(i32, i32)> = (0..5)
        .map(|i| {
            let (left, top, right, bottom) = super::list_icons::lv_rect(ctx, program, list, i, 1);
            ((left + right) / 2, (top + bottom) / 2)
        })
        .collect();
    let shared = ctx.shared.borrow();
    let surface = shared.gdi.bitmap_surface(bitmap).unwrap();
    centres
        .into_iter()
        .map(|(x, y)| match surface.get(x, y).unwrap() & 0xFF_FFFF {
            0xFF_FFFF => "white".to_string(),
            colour => SOLID.iter().position(|&c| c == colour).map_or(format!("{colour:06x}"), |i| i.to_string()),
        })
        .collect()
}

/// The LVN_GETDISPINFO the list sent (W, or A to the test's ANSI
/// parent): (item, mask).
fn asked(program: &mut Program) -> Vec<(i32, i32)> {
    program.take().into_iter().filter(|s| s.0 == LVN_GETDISPINFOW || s.0 == LVN_GETDISPINFOA).map(|s| (s.2, s.1)).collect()
}

/// The probe's notifications in a part of its output, as (item, mask).
fn windows_asked(part: &str) -> Vec<(i32, i32)> {
    let start = WINDOWS.find(part).unwrap_or_else(|| panic!("{part}")) + part.len();
    let rest = &WINDOWS[start..];
    rest.lines()
        .skip(1)
        .take_while(|l| l.starts_with("  GETDISPINFOW"))
        .map(|l| {
            let words: Vec<&str> = l.split_whitespace().collect();
            (words[2].parse().unwrap(), i32::from_str_radix(words[6], 16).unwrap())
        })
        .collect()
}

/// As Windows: LVM_GETITEM asks the parent for an I_IMAGECALLBACK image
/// alone (mask LVIF_IMAGE) and gives its answer; an item inserted
/// without LVIF_IMAGE has image 0, I_IMAGENONE stays -2. A paint asks
/// each row's label and image together (mask 3 for both, 2 for the
/// image alone), then its other column's text, and draws the image the
/// parent gave. Both layouts.
#[test]
fn an_image_the_parent_keeps_is_asked_and_drawn() {
    for ptr in [4u32, 8] {
        let (ctx, mut program, list) = probe_list(ptr);
        program.dispinfo = ("cb".into(), 2, 0);
        assert_eq!(images(&ctx, &mut program, list), [0, 2, 2, 1, -2], "{ptr}");
        let get = WINDOWS.find("\nget:\n").unwrap();
        assert!(WINDOWS[get..].contains("item 0 -> 1 iImage 0\n  GETDISPINFOW item 1 sub 0 mask 0002"));
        assert_eq!(asked(&mut program), [(1, 2), (2, 2)], "{ptr}: LVM_GETITEM");
        assert_eq!(painted(&ctx, &mut program, list), ["0", "2", "2", "1", "white"], "{ptr}");
        // (The first paint, after the first LVM_GETITEMs.)
        let mut windows = windows_asked(" item 4 -> 1 iImage -2\npaint:");
        assert_eq!(windows, [(0, 1), (1, 2), (1, 1), (2, 3), (2, 1), (3, 1), (3, 1), (4, 1)]);
        windows.retain(|&(_, mask)| mask & 2 != 0);
        let mut ours = asked(&mut program);
        ours.retain(|&(_, mask)| mask & 2 != 0);
        assert_eq!(ours, windows, "{ptr}: the images asked as a paint draws");
    }
}

/// An answer with LVIF_DI_SETITEM is kept: drawn and got after without
/// asking, until LVM_SETITEM makes the image I_IMAGECALLBACK again
/// (Windows: round 2 of lvimg1920.c).
#[test]
fn an_image_given_with_lvif_di_setitem_is_kept() {
    for ptr in [4u32, 8] {
        let (ctx, mut program, list) = probe_list(ptr);
        program.dispinfo = ("cb".into(), 3, 0x1000);
        assert_eq!(painted(&ctx, &mut program, list), ["0", "3", "3", "1", "white"], "{ptr}");
        program.take();
        program.dispinfo = ("cb".into(), 0, 0);
        assert_eq!(painted(&ctx, &mut program, list), ["0", "3", "3", "1", "white"], "{ptr}");
        assert_eq!(images(&ctx, &mut program, list), [0, 3, 3, 1, -2], "{ptr}");
        assert!(asked(&mut program).iter().all(|&(_, mask)| mask & 2 == 0), "{ptr}: no image asked");
        // LVM_SETITEMW: item 1's image I_IMAGECALLBACK again.
        let item = 0x5_3000;
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
        for (field, value) in [(0, 2), (1, 1), (2, 0), (7, u32::MAX)] {
            view.set(&mut program, field, value);
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x104C, 0, item), 1);
        program.dispinfo = ("cb".into(), 0, 0x1000);
        assert_eq!(painted(&ctx, &mut program, list), ["0", "0", "3", "1", "white"], "{ptr}");
        let images_asked: Vec<_> = asked(&mut program).into_iter().filter(|&(_, mask)| mask & 2 != 0).collect();
        assert_eq!(images_asked, [(1, 2)], "{ptr}");
    }
    assert!(WINDOWS.contains("set item 1 image I_IMAGECALLBACK again:\npaint:\n  GETDISPINFOW item 1 sub 0 mask 0002"));
    assert!(WINDOWS.contains("round 2: answers 3 with LVIF_DI_SETITEM\npaint:\n"));
}
