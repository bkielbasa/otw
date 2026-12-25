//! A virtual list's images and the icon views' images the parent keeps
//! (#1992): an LVS_OWNERDATA list asks its owner each item's image with
//! its label (OTW drew image 0 and never asked), and the list, small and
//! large icon views ask a row's label and I_IMAGECALLBACK image in one
//! LVN_GETDISPINFO (OTW asked the label, then the image).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::icon::IconImage;

/// What Windows printed (`scripts/windows-oracle/lvimg1920.c views1992`,
/// comctl32 version 6, run 51661825719; x86 and x64 alike).
const WINDOWS: &str = include_str!("../../testdata/lvimg1992-windows.txt");

const LVN_GETDISPINFOW: i32 = -177;
const LVN_GETDISPINFOA: i32 = -150;
const SMALL: u32 = 0x7992;
const LARGE: u32 = 0x7993;
const SOLID: [u32; 4] = [0xFF_0000, 0x00_FF00, 0x00_00FF, 0xFF_FF00];
const LVS_ICON: u32 = 0;
const LVS_REPORT: u32 = 1;
const LVS_SMALLICON: u32 = 2;
const LVS_LIST: u32 = 3;
const LVS_OWNERDATA: u32 = 0x1000;

/// The probe's list in `view`: columns Name and Type, small and large
/// image lists of four solid images, and five items: the owner's
/// (LVM_SETITEMCOUNT) or the probe's own (a text with no LVIF_IMAGE; a
/// text with I_IMAGECALLBACK; LPSTR_TEXTCALLBACK with I_IMAGECALLBACK;
/// LPSTR_TEXTCALLBACK with image 1; a text with I_IMAGENONE).
fn probe_list(ptr: u32, view: u32) -> (ApiContext, Program, u32) {
    use crate::win32::nt6::testing::wide;
    let (ctx, mut program, list) = program_list(ptr, view);
    fill(&ctx, &mut program, list, &[("Name", 150), ("Type", 150)], &[]);
    for (handle, size, which) in [(SMALL, 16, 1), (LARGE, 32, 0)] {
        let images = (0..4).map(|i| IconImage { width: size, height: size, pixels: vec![Some(SOLID[i]); (size * size) as usize] }.into()).collect();
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(handle, crate::win32::commctrl::ImageList { width: size as i32, height: size as i32, images, ..Default::default() });
        send(&ctx, &mut program, list, 0x1003, which, handle);
    }
    if view & LVS_OWNERDATA != 0 {
        send(&ctx, &mut program, list, 0x102F, 5, 0);
    } else {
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
            let lvitem = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
            for (field, value) in [(0, mask), (1, index as u32), (2, 0), (5, text), (7, image as u32)] {
                lvitem.set(&mut program, field, value);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x104D, 0, item), index as u32);
        }
    }
    program.take();
    (ctx, program, list)
}

/// LVM_GETITEMW with LVIF_IMAGE of each item: the images.
fn images(ctx: &ApiContext, program: &mut Program, list: u32) -> Vec<i32> {
    (0..5u32)
        .map(|index| {
            let item = 0x5_2000;
            let lvitem = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, item);
            for (field, value) in [(0, 2), (1, index), (2, 0), (7, 77)] {
                lvitem.set(program, field, value);
            }
            assert_eq!(listview_proc(ctx, program, list, 0x104B, 0, item), 1);
            lvitem.get32(program, 7) as i32
        })
        .collect()
}

/// A WM_PAINT into a bitmap: the image drawn in the middle of each item's
/// LVIR_ICON, by number ("white" for none), and the LVN_GETDISPINFO that
/// asked an image, as (item, mask).
fn painted(ctx: &ApiContext, program: &mut Program, list: u32) -> (Vec<String>, Vec<(i32, i32)>) {
    let gdi = |program: &mut Program, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(ctx, program, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap().value;
    let dc = gdi(program, "CreateCompatibleDC", &[0]);
    let bitmap = gdi(program, "CreateBitmap", &[400, 300, 1, 32, 0]);
    gdi(program, "SelectObject", &[dc, bitmap]);
    program.take();
    send(ctx, program, list, 0x000F, dc, 0);
    let asked = image_asks(program);
    let centres: Vec<(i32, i32)> = (0..5)
        .map(|i| {
            let (left, top, right, bottom) = super::list_icons::lv_rect(ctx, program, list, i, 1);
            ((left + right) / 2, (top + bottom) / 2)
        })
        .collect();
    program.take();
    let shared = ctx.shared.borrow();
    let surface = shared.gdi.bitmap_surface(bitmap).unwrap();
    let colours = centres
        .into_iter()
        .map(|(x, y)| match surface.get(x, y).unwrap() & 0xFF_FFFF {
            0xFF_FFFF => "white".to_string(),
            colour => SOLID.iter().position(|&c| c == colour).map_or(format!("{colour:06x}"), |i| i.to_string()),
        })
        .collect();
    (colours, asked)
}

/// The LVN_GETDISPINFO the list sent that asked an image, as (item, mask).
fn image_asks(program: &mut Program) -> Vec<(i32, i32)> {
    program.take().into_iter().filter(|s| (s.0 == LVN_GETDISPINFOW || s.0 == LVN_GETDISPINFOA) && s.1 & 2 != 0).map(|s| (s.2, s.1)).collect()
}

/// A paint of a view in the probe's output: the images drawn (by number,
/// "white" for none) and the notifications that asked an image, as
/// (item, mask; for a virtual list's only LVIF_TEXT and LVIF_IMAGE).
fn windows_paint(view: &str, paint: &str) -> (Vec<String>, Vec<(i32, i32)>) {
    let start = WINDOWS.find(&format!("view {view}:\n")).unwrap_or_else(|| panic!("{view}"));
    let section = &WINDOWS[start..];
    let at = section.find(&format!("\n{paint}\n")).unwrap_or_else(|| panic!("{view} {paint}")) + paint.len() + 2;
    let (mut drawn, mut asked) = (Vec::new(), Vec::new());
    for line in section[at..].lines().take_while(|l| l.starts_with("  ") || l.starts_with(" item ")) {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words[0] == "GETDISPINFOW" {
            let mask = i32::from_str_radix(words[6], 16).unwrap();
            if mask & 2 != 0 {
                asked.push((words[2].parse().unwrap(), mask & 3));
            }
        } else if words[0] == "item" {
            let colour = words.last().unwrap();
            drawn.push(match colour.find('(') {
                Some(open) if !colour.starts_with("white") => colour[open + 1..colour.len() - 1].to_string(),
                _ => "white".to_string(),
            });
        }
    }
    (drawn, asked)
}

/// An LVS_OWNERDATA list in each view asks its owner for every item's
/// image (LVM_GETITEM: LVIF_IMAGE alone; a paint: with the label, once
/// an item) and draws the answer; an answer with LVIF_DI_SETITEM is not
/// kept (there is no item to keep it in). As Windows, both layouts.
#[test]
fn a_virtual_list_asks_its_owner_for_the_images_in_every_view() {
    for (view, name) in [(LVS_REPORT, "ownerdata report"), (LVS_LIST, "ownerdata list"), (LVS_SMALLICON, "ownerdata smallicon"), (LVS_ICON, "ownerdata icon")] {
        for ptr in [4u32, 8] {
            let (ctx, mut program, list) = probe_list(ptr, view | LVS_OWNERDATA);
            program.dispinfo = ("cb".into(), 2, 0);
            assert_eq!(images(&ctx, &mut program, list), [2; 5], "{name} {ptr}");
            assert_eq!(image_asks(&mut program), (0..5).map(|i| (i, 2)).collect::<Vec<_>>(), "{name} {ptr}: LVM_GETITEM");
            for (paint, answer, extra) in [("paint:", 2, 0), ("paint (answers 3 with LVIF_DI_SETITEM):", 3, 0x1000), ("paint again (answers 0):", 0, 0)] {
                program.dispinfo = ("cb".into(), answer, extra);
                let (drawn, asked) = painted(&ctx, &mut program, list);
                let (windows_drawn, windows_asked) = windows_paint(name, paint);
                assert_eq!(drawn, windows_drawn, "{name} {ptr} {paint}");
                // (Each item's image with its label, once.)
                let mut items: Vec<i32> = asked.iter().map(|&(item, mask)| {
                    assert_eq!(mask & 3, 3, "{name} {ptr} {paint}: item {item}");
                    item
                }).collect();
                items.sort();
                let mut windows_items: Vec<i32> = windows_asked.iter().map(|&(item, mask)| {
                    assert_eq!(mask, 3);
                    item
                }).collect();
                windows_items.sort();
                assert_eq!(items, windows_items, "{name} {ptr} {paint}");
            }
        }
    }
}

/// The list, small and large icon views ask each row's label and image
/// the parent keeps in one LVN_GETDISPINFO (mask 3 for both, 2 for the
/// image alone), in the order they paint (the icon views from the last
/// item), and draw the image given; LVIF_DI_SETITEM keeps it. As Windows,
/// both layouts.
#[test]
fn the_icon_views_ask_a_rows_label_and_image_together() {
    for (view, name) in [(LVS_LIST, "list"), (LVS_SMALLICON, "smallicon"), (LVS_ICON, "icon")] {
        for ptr in [4u32, 8] {
            let (ctx, mut program, list) = probe_list(ptr, view);
            program.dispinfo = ("cb".into(), 2, 0);
            assert_eq!(images(&ctx, &mut program, list), [0, 2, 2, 1, -2], "{name} {ptr}");
            program.take();
            for (paint, answer, extra) in [("paint:", 2, 0), ("paint (answers 3 with LVIF_DI_SETITEM):", 3, 0x1000), ("paint again (answers 0):", 0, 0)] {
                program.dispinfo = ("cb".into(), answer, extra);
                let (drawn, asked) = painted(&ctx, &mut program, list);
                let (windows_drawn, windows_asked) = windows_paint(name, paint);
                assert_eq!(drawn, windows_drawn, "{name} {ptr} {paint}");
                assert_eq!(asked, windows_asked, "{name} {ptr} {paint}");
            }
        }
    }
}
