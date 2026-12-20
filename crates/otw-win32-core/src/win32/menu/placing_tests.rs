//! Tests of where a tracked popup menu is placed.

use super::place_tracked;

#[test]
fn a_tracked_menu_keeps_to_its_point_and_stays_above_the_taskbar() {
    let screen = (1920, 1080);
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
        assert!(y + 50 <= 1080 - 28, "{flags:#x}: {y}");
        assert_eq!(x, 1768.min(1920 - 120));
    }
    // Running past the bottom of the work area: turned upward.
    assert_eq!(place_tracked(300, 1000, (100, 200), screen, 0), (300, 800));
    // Too tall for either way: as low as it goes, never off the top.
    assert_eq!(place_tracked(300, 100, (100, 1000), screen, 0), (300, 52));
    assert_eq!(place_tracked(300, 100, (100, 2000), screen, 0).1, 0);
}
