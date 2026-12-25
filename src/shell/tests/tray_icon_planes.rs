//! Programs' notification-area and balloon icons drawn by the planes OTW
//! keeps of their handles (#2141): where the AND mask is 1 the taskbar
//! XOR the icon's colour shows, as DrawIconEx draws it on Windows
//! (`scripts/windows-oracle/icon2081.c`), in the place the icon always
//! had.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const LIT: u32 = 0x12_3456;
const HANDLE: u32 = 0x50_0001;

/// `side` square of [`LIT`], its AND mask 1 in its right half.
fn planes(side: i32) -> crate::win32::user::icon_planes::IconPlanes {
    let points = || (0..side * side).map(move |at| at % side);
    crate::win32::user::icon_planes::IconPlanes {
        width: side,
        height: side,
        and: points().map(|x| x >= side / 2).collect(),
        image: vec![LIT; (side * side) as usize],
        alpha: false,
        premultiplied: false,
        mono: false,
        hot: None,
    }
}

/// The image OTW decodes of [`planes`]: its left half shown.
fn image(side: i32) -> Bitmap {
    Bitmap { width: side, height: side, pixels: (0..side * side).map(|at| (at % side < side / 2).then_some(LIT)).collect() }
}

#[test]
fn a_programs_tray_and_balloon_icons_draw_by_their_planes_where_they_always_were() {
    use crate::win32::notifyicon::{self, Balloon, TrayIcon};
    use crate::win32::user::icon_planes::remember_icon_planes;
    let _placed = super::tray_icons::TRAY_PLACED.lock().unwrap_or_else(::std::sync::PoisonError::into_inner);
    let mut f = fixture("tray-icon-planes");
    let ctx = crate::win32::ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.tray.push(TrayIcon { hwnd: 0x100, id: 1, icon: HANDLE, tip: "Player".into(), ..TrayIcon::default() });
        shared.gui.icons.insert(HANDLE, crate::win32::icon::Icon { large: image(32), small: image(16) });
    }
    let mut bridge = tray_bridge::Bridge::default();
    let mut gather = |shell: &mut Shell| {
        ctx.shared.borrow_mut().gui.tray_requests.balloons.push(Balloon { hwnd: 0x100, id: 1, title: "Done".into(), text: "Ready".into(), flags: 0 });
        bridge.begin(vec![(10, 0)]);
        bridge.add_state(10, "PLAYER.EXE", &mut ctx.shared.borrow_mut(), 0x1000, "");
        bridge.finish(shell);
        let rect = shell.program_icon_rects()[0];
        let surface = paint_top(shell);
        let at = |x: i32| surface.get(x, rect.top + rect.height() / 2).map(|p| p & 0xFF_FFFF);
        let notice = shell.notices().list.first().cloned().expect("the balloon");
        (rect, at(rect.left + rect.width() / 4), at(rect.left + rect.width() * 3 / 4), notice)
    };
    // No planes: the image alone, the taskbar where the mask is 1.
    let (rect, left, bar, notice) = gather(&mut f.shell);
    assert_eq!(left, Some(LIT));
    assert_ne!(bar, Some(LIT));
    assert!(notice.icon_planes.is_none() && matches!(notice.icon_picture(), icons::Picture::Bitmap(_)));
    // Its planes: the taskbar XOR its colour there, at the same place and
    // size; the balloon's icon with them.
    remember_icon_planes(&ctx, HANDLE, planes(32));
    let (again, left, right, notice) = gather(&mut f.shell);
    assert_eq!(again, rect, "the layout as it was");
    assert_eq!((left, right), (Some(LIT), bar.map(|bar| bar ^ LIT)));
    assert_eq!(notice.icon_planes.as_ref().map(|p| p.width), Some(32));
    assert!(matches!(notice.icon_picture(), icons::Picture::Shown(_)));
    notifyicon::publish(Vec::new(), None, 0, &[]);
}

#[test]
fn a_tray_icon_with_planes_is_drawn_at_its_size_over_what_is_under_it() {
    const UNDER: u32 = 0x00_FF00;
    let mut surface = crate::win32::gfx::Surface::new(40, 40, 32);
    surface.pixels.iter_mut().for_each(|p| *p = UNDER);
    let mut p = Painter { clip: crate::win32::gfx::Region::from_rect(surface.bounds()), surface: &mut surface, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    // A 32-pixel icon drawn 20 square (1.25 times 16): nearest neighbour,
    // as `icons::draw` places it.
    icons::draw_with_planes(&mut p, &image(16), Some(&planes(32)), 4, 4, 20);
    let at = |x: i32, y: i32| surface.get(x, y).map(|p| p & 0xFF_FFFF);
    assert_eq!([at(3, 4), at(4, 4), at(13, 4), at(14, 4), at(23, 23), at(24, 4)], [Some(UNDER), Some(LIT), Some(LIT), Some(LIT ^ UNDER), Some(LIT ^ UNDER), Some(UNDER)]);
    // Without planes: `icons::draw` (nothing where the image has none).
    let mut surface = crate::win32::gfx::Surface::new(40, 40, 32);
    surface.pixels.iter_mut().for_each(|p| *p = UNDER);
    let mut p = Painter { clip: crate::win32::gfx::Region::from_rect(surface.bounds()), surface: &mut surface, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    icons::draw_with_planes(&mut p, &image(16), None, 4, 4, 20);
    assert_eq!([surface.get(4, 4), surface.get(14, 4)].map(|p| p.map(|p| p & 0xFF_FFFF)), [Some(LIT), Some(UNDER)]);
}
