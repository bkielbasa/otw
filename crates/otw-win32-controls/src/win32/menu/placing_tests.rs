//! Tests of where a tracked popup menu is placed.

use super::place_tracked;

#[test]
fn a_tracked_menu_keeps_to_its_point_and_stays_above_the_taskbar() {
    let screen = (crate::win32::gfx::Rect::new(0, 0, 1920, 1080 - crate::win32::user::TASKBAR_HEIGHT), (1920, 1080));
    // Anywhere with room: at the point, or aligned to it.
    assert_eq!(place_tracked(500, 400, (120, 60), screen, 0), (500, 400));
    // #821, as Windows (run 50310332519 of the MIRROR guest): a
    // mirrored owner turns TPM_LEFTALIGN and TPM_RIGHTALIGN round; a
    // 164 wide menu tracked at 300 is at 136..300, with
    // TPM_RIGHTALIGN at 300..464; TPM_LAYOUTRTL moves nothing.
    use super::{bar_popup_left, tracked_align};
    assert_eq!(place_tracked(300, 200, (164, 60), screen, tracked_align(0, true)), (136, 200));
    assert_eq!(place_tracked(300, 200, (164, 60), screen, tracked_align(0x8, true)), (300, 200));
    assert_eq!(place_tracked(300, 200, (164, 60), screen, tracked_align(0x8000, false)), (300, 200));
    assert_eq!(tracked_align(0x4 | 0x100, true), 0x4 | 0x100, "TPM_CENTERALIGN stays");
    // #822: a mirrored window's menu bar popup ends at its item's
    // right (File at 380..412: 285..412), its window menu at the
    // client area's right.
    let item = crate::win32::gfx::Rect::new(380, 150, 412, 169);
    assert_eq!(bar_popup_left(true, item, 127), 285);
    assert_eq!(bar_popup_left(false, item, 127), 380);
    assert_eq!(place_tracked(500, 400, (120, 60), screen, 0x8 | 0x20), (380, 340));
    assert_eq!(place_tracked(500, 400, (120, 60), screen, 0x4 | 0x10), (440, 370));
    // At a notification-area icon (the pointer on the taskbar): above
    // the taskbar, not under it, whatever the program's flags.
    for flags in [0, 0x2, 0x20 | 0x2] {
        let (x, y) = place_tracked(1768, 1066, (120, 50), screen, flags);
        assert!(y + 50 <= 1080 - crate::win32::user::TASKBAR_HEIGHT, "{flags:#x}: {y}");
        assert_eq!(x, 1768.min(1920 - 120));
    }
    // Running past the bottom of the work area: turned upward.
    assert_eq!(place_tracked(300, 1000, (100, 200), screen, 0), (300, 800));
    // Too tall for either way: as low as it goes, never off the top.
    assert_eq!(place_tracked(300, 100, (100, 1000), screen, 0), (300, 1080 - crate::win32::user::TASKBAR_HEIGHT - 1000));
    assert_eq!(place_tracked(300, 100, (100, 2000), screen, 0).1, 0);
}

/// #1540, as Windows Server 2022 (scripts/windows-oracle/spi1590.c round
/// `wa`, run 51343604689, `testdata/spi1590-windows.txt`): each menu
/// TrackPopupMenu opened, with the runner's work area (0 0 1024 728) and
/// three a program set, is where Windows put it: inside the work area
/// when the point is in it (turned upward at its bottom, moved in at its
/// right), else inside the screen.
#[test]
fn a_tracked_menu_keeps_inside_the_work_area_its_point_is_in() {
    use crate::win32::gfx::Rect;
    const ORACLE: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/spi1590-windows.txt");
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit() && c != '-').filter_map(|w| w.parse().ok()).collect() };
    let wa = ORACLE.split("== spi1590 wa ").nth(1).unwrap().split("== spi1590 ").next().unwrap();
    let first = wa.lines().next().unwrap();
    let runner = numbers(first.split(" work ").nth(1).unwrap());
    let mut work = Rect::new(runner[0], runner[1], runner[2], runner[3]);
    let mut count = 0;
    for line in wa.lines() {
        if let Some(rest) = line.strip_prefix("== ").filter(|l| l.contains(" set ")) {
            let r = numbers(rest.split(" set ").nth(1).unwrap().split(" r=").next().unwrap());
            work = Rect::new(r[0], r[1], r[2], r[3]);
        }
        let Some(rest) = line.strip_prefix("  track ") else { continue };
        let (asked, placed) = rest.split_once(" -> ").unwrap();
        let point = numbers(asked.rsplit(" at ").next().unwrap().split(" flags=").next().unwrap());
        let flags = u32::from_str_radix(asked.split(" flags=").nth(1).unwrap().trim_start_matches("0x"), 16).unwrap();
        // (The menu tracked is the last popup listed; a submenu opened
        // from it is placed by the menu loop, not here.)
        let popup = numbers(placed.rsplit(" popup=").next().unwrap());
        let got = place_tracked(point[0], point[1], (popup[2], popup[3]), (work, (1024, 768)), flags);
        if !work.contains(point[0], point[1]) && point[1] >= 768 - crate::win32::user::TASKBAR_HEIGHT {
            // (A point on OTW's taskbar, which is drawn over programs'
            // windows: the menu above it, #556, where Windows' ends at
            // the point over its own taskbar.)
            assert_eq!(got, (popup[0], 768 - crate::win32::user::TASKBAR_HEIGHT - popup[3]), "{line}");
            continue;
        }
        assert_eq!(got, (popup[0], popup[1]), "work area {work:?}: {line}");
        count += 1;
    }
    assert_eq!(count, 4 * 16 - 3);
}
