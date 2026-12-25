//! #2234: what the three-way comparison's list view differed in, against
//! Windows' lines (`scripts/windows-oracle/lv2222.c`;
//! `testdata/lv2222-windows.txt` and `lv2222v6-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::image_list_of;
use super::*;

const V5: &str = include_str!("../../testdata/lv2222-windows.txt");
const V6: &str = include_str!("../../testdata/lv2222v6-windows.txt");

fn numbers(text: &str) -> Vec<i32> {
    text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect()
}

/// A subitem's LVIR_ICON in the report view: as wide as the small images
/// in version 5 ("item 0 sub 1 bounds 1 100 19 160 36 icon 1 100 19 116
/// 36"), empty in version 6 ("icon 1 100 24 100 43"); the probe's list
/// has small images of 16 and columns 100, 60 and 80 wide.
#[test]
fn a_subitems_icon_rectangle_is_the_small_images_wide_in_version_5() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let line = oracle.lines().find(|l| l.starts_with("    item 0 sub 1 bounds ")).unwrap();
        let n = numbers(line);
        // item, sub, then "1 l t r b" for the bounds, the icon and the label.
        let (bounds, icon) = ((n[3], n[5]), (n[8], n[10]));
        assert_eq!(icon.1 - icon.0, if v6 { 0 } else { 16 }, "{line}");
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60), ("Kind", 80)], &["alpha", "beta"]);
            let rect = 0x7_5000;
            let part = |program: &mut Program, code: u32| {
                let _ = program.write_u32(rect, code);
                let _ = program.write_u32(rect + 4, 1);
                assert_eq!(listview_proc(&ctx, program, list, 0x1038, 0, rect), 1);
                let r = crate::win32::gdi::read_rect(program, rect).unwrap();
                (r.left, r.right)
            };
            assert_eq!(part(&mut program, LVIR_ICON), (bounds.0, bounds.0), "{ptr_size} {v6}: without small images");
            let small = image_list_of(&ctx, 0x9100, 16);
            listview_proc(&ctx, &mut program, list, 0x1003, 1, small);
            assert_eq!(part(&mut program, LVIR_BOUNDS), bounds, "{ptr_size} {v6}");
            assert_eq!(part(&mut program, LVIR_ICON), icon, "{ptr_size} {v6}");
        }
    }
}

/// LVM_GETITEM of a subitem leaves iImage as the program had it ("-> 1
/// text "cb2.1" image 77", in both versions); the item's own is written.
#[test]
fn a_subitems_image_is_left_as_the_program_had_it() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        assert!(oracle.lines().any(|l| l == "    -> 1 text \"cb2.1\" image 77 param 102 state 0"));
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["alpha", "beta"]);
            let image = |program: &mut Program, sub: u32| {
                let item = 0x5_2000;
                let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, item);
                for (field, value) in [(0, LVIF_IMAGE), (1, 1), (2, sub), (7, 77)] {
                    view.set(program, field, value);
                }
                assert_eq!(listview_proc(&ctx, program, list, 0x104B, 0, item), 1);
                view.get32(program, 7) as i32
            };
            assert_eq!(image(&mut program, 1), 77, "{ptr_size} {v6}");
            assert_ne!(image(&mut program, 0), 77, "{ptr_size} {v6}: the item's own");
        }
    }
}

/// LVM_GETCOUNTPERPAGE in the icon and the small icon view is the number
/// of items ("icon:" and "smallicon:", five items: "count 5 per page 5",
/// in both versions); the report's is the rows that fit.
#[test]
fn the_icon_views_count_per_page_is_their_items() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        for section in ["icon:", "smallicon:"] {
            let line = oracle.lines().skip_while(|l| *l != section).find(|l| l.starts_with("    count ")).unwrap();
            assert!(line.starts_with("    count 5 per page 5 "), "{section} {line}");
        }
        for (view, items, per_page) in [(LVS_ICON, 5, Some(5)), (LVS_SMALLICON, 5, Some(5)), (LVS_ICON, 2, Some(2)), (LVS_REPORT, 2, None)] {
            let (ctx, mut program, list) = program_list(4, view);
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            let labels = ["a", "b", "c", "d", "e"];
            fill(&ctx, &mut program, list, &[("Name", 100)], &labels[..items]);
            let answer = listview_proc(&ctx, &mut program, list, 0x1028, 0, 0);
            match per_page {
                Some(count) => assert_eq!(answer, count, "{view} {v6}"),
                None => assert!(answer > items as u32, "{view} {v6}: the rows that fit, {answer}"),
            }
        }
    }
}
