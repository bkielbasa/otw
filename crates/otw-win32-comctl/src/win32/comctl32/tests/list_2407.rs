//! #2407: a list view's large icons with image lists above 32 x 32 (48,
//! 64, 96, 128 and 256 pixels, and 48 x 32 and 32 x 48), against
//! Windows' lines (`scripts/windows-oracle/lv2410.c` section "images",
//! run 51939081007, Windows Server 2025 x64, comctl32 6.16;
//! `testdata/lv2410imagesv6-windows.txt`).
//!
//! Each kept part is replayed: the probe's list (580 x 400, large
//! icons, small images of 16, the large image list given before its 12
//! items Alpha, Beta, ...), then the spacing, the view rectangle, the
//! origin, the bars, four items' rectangles and every item's place are
//! compared with the lines.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_2410::plain;
use super::list_icons::{lv_position, lv_rect};
use super::*;

const V6: &str = include_str!("../../testdata/lv2410imagesv6-windows.txt");

const NAMES: [&str; 8] = ["Alpha", "Beta", "Charlie with a long name", "Delta", "Echo", "Fox", "Golf", "Hotel"];

/// An image list of four images `width` x `height`.
fn sized_images(ctx: &ApiContext, handle: u32, (width, height): (i32, i32)) -> u32 {
    use crate::win32::{commctrl::{ImageList, ImageLists}, icon::IconImage};
    let mut list = ImageList::new(width, height, 0x18, 4, 1);
    list.push((0..4).map(|_| IconImage { width, height, pixels: vec![Some(0x13_3557); (width * height) as usize] }).collect::<Vec<_>>());
    ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().insert(handle, list);
    handle
}

/// The probe's list of a part: its 12 items after the image list.
fn made(ptr_size: u32, size: (i32, i32)) -> (ApiContext, Program, u32) {
    let (ctx, mut program, list) = plain(ptr_size, true, 0, (580, 400), 0, (0, 16));
    listview_proc(&ctx, &mut program, list, 0x1003, 0, sized_images(&ctx, 0x00A1_0030, size));
    for index in 0..12u32 {
        let (at, buffer) = (0x5_1000, 0x5_2000);
        program.write_bytes(buffer, &crate::win32::nt6::testing::wide(NAMES[index as usize % 8])).unwrap();
        let item = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, at);
        for (field, value) in [(0, 3), (1, index), (2, 0), (5, buffer), (7, index % 3)] {
            item.set(&mut program, field, value);
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x104D, 0, at), index);
    }
    listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
    (ctx, program, list)
}

/// The probe's `geometry` line.
pub(super) fn geometry(ctx: &ApiContext, program: &mut Program, list: u32) -> String {
    let (width, height) = client_size(ctx, list);
    let large = listview_proc(ctx, program, list, 0x1033, 0, 0);
    let small = listview_proc(ctx, program, list, 0x1033, 1, 0);
    let mut line = format!("client {width} {height} spacing {} {} small {} {}", large & 0xFFFF, large >> 16, small & 0xFFFF, small >> 16);
    let at = 0x5_3000;
    program.write_bytes(at, &[0; 16]).unwrap();
    let four = |program: &mut Program| (0..4).map(|i| (program.read_u32(at + i * 4).unwrap() as i32).to_string()).collect::<Vec<_>>().join(" ");
    if listview_proc(ctx, program, list, 0x1022, 0, at) != 0 {
        line.push_str(&format!(" view {}", four(program)));
    } else {
        line.push_str(" view none");
    }
    if listview_proc(ctx, program, list, 0x1029, 0, at) != 0 {
        line.push_str(&format!(" origin {} {}", program.read_u32(at).unwrap() as i32, program.read_u32(at + 4).unwrap() as i32));
    } else {
        line.push_str(" origin none");
    }
    line.push_str(&format!(" per page {} top {}", listview_proc(ctx, program, list, 0x1028, 0, 0) as i32, listview_proc(ctx, program, list, 0x1027, 0, 0) as i32));
    let window = ctx.shared.borrow().gui.window(list).map(|w| (w.style, w.scroll)).unwrap();
    for (tag, bar, style) in [("v", 1, user::WS_VSCROLL), ("h", 0, user::WS_HSCROLL)] {
        let (min, max, pos, page) = window.1[bar];
        if window.0 & style != 0 {
            line.push_str(&format!(" {tag} {min}..{max} page {page} pos {pos}"));
        } else {
            line.push_str(&format!(" {tag} -"));
        }
    }
    line
}

/// The probe's `item_line`.
pub(super) fn item_line(ctx: &ApiContext, program: &mut Program, list: u32, index: u32) -> String {
    let (_, (x, y)) = lv_position(ctx, program, list, index);
    let mut line = format!("item {index} at {x},{y}");
    for (part, tag) in [(0, "bounds"), (1, "icon"), (2, "label"), (3, "select")] {
        let (left, top, right, bottom) = lv_rect(ctx, program, list, index, part);
        line.push_str(&format!(" {tag} {left} {top} {right} {bottom}"));
    }
    line
}

fn replay(ptr_size: u32) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut parts = 0;
    let mut made_list: Option<(ApiContext, Program, u32)> = None;
    let mut heading = "";
    for line in V6.lines().filter(|l| l.starts_with("  ")) {
        if let Some(rest) = line.strip_prefix("  icons ") {
            let words: Vec<&str> = rest.split(' ').collect();
            made_list = Some(made(ptr_size, (words[0].parse().unwrap(), words[2].parse().unwrap())));
            heading = line.trim();
            parts += 1;
            continue;
        }
        let (ctx, program, list) = made_list.as_mut().unwrap();
        let line = line.trim();
        let ours = if line.starts_with("client ") {
            geometry(ctx, program, *list)
        } else if let Some(rest) = line.strip_prefix("item ") {
            item_line(ctx, program, *list, rest.split(' ').next().unwrap().parse().unwrap())
        } else {
            assert!(line.starts_with("places: "), "{line}");
            let places: Vec<String> = (0..12).map(|i| lv_position(ctx, program, *list, i).1).map(|(x, y)| format!("{x},{y}")).collect();
            format!("places: {}", places.join(" "))
        };
        if ours != line {
            wrong.push(format!("{ptr_size} {heading}:\n  Windows: {line}\n  OTW:     {ours}"));
        }
    }
    assert_eq!(parts, 7);
    wrong
}

#[test]
fn large_icons_of_48_to_256_pixels_are_placed_as_windows_places_them() {
    let wrong: Vec<String> = [4, 8].into_iter().flat_map(replay).collect();
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn the_spacing_of_large_icons_is_their_image_and_43() {
    for (size, spacing) in [((48, 48), (91, 91)), ((96, 96), (139, 139)), ((256, 256), (299, 299)), ((48, 32), (91, 75))] {
        let (ctx, mut program, list) = made(8, size);
        let got = listview_proc(&ctx, &mut program, list, 0x1033, 0, 0);
        assert_eq!(((got & 0xFFFF) as i32, (got >> 16) as i32), spacing, "{size:?}");
    }
}
