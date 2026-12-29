//! An SS_ICON static (a dialog's icon, STM_SETICON) draws its icon by its
//! planes where OTW keeps them (#2111): where the AND mask is 1 the
//! background XOR the colour shows, as DrawIconEx draws it on Windows
//! (`scripts/windows-oracle/icon2081.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::Sparse;
use super::*;

#[test]
fn an_icon_static_draws_its_icons_xor_pixels_over_its_background() {
    const LIT: u32 = 0x12_3456;
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = 0x500;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd,
        class: "Static".into(),
        style: 0x5000_0003, // WS_CHILD | WS_VISIBLE | SS_ICON
        width: 40,
        height: 40,
        ..Default::default()
    });
    // 32 x 32: the AND mask 1 in the right half, LIT everywhere (the image
    // OTW decodes shows the left half only).
    let side = 32;
    let image = crate::win32::icon::IconImage { width: side, height: side, pixels: (0..side * side).map(|at| (at % side < 16).then_some(LIT)).collect() };
    let icon = 0x0050_0123;
    ctx.shared.borrow_mut().gui.icons.insert(icon, crate::win32::icon::Icon { large: image.clone(), small: image });
    let planes = crate::win32::user::icon_planes::IconPlanes {
        width: side,
        height: side,
        and: (0..side * side).map(|at| at % side >= 16).collect(),
        image: vec![LIT; (side * side) as usize],
        alpha: false,
        premultiplied: false,
        mono: false,
        hot: None,
    };
    crate::win32::user::icon_planes::remember_icon_planes(&ctx, icon, planes);
    assert_eq!(static_proc(&ctx, &mut memory, hwnd, STM_SETICON, icon, 0), 0);
    let target = ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Bitmap(gdi::Bitmap { surface: gfx::Surface::new(40, 40, 24), dib: None }));
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
    let hdc = call(&mut memory, "CreateCompatibleDC", &[0]);
    call(&mut memory, "SelectObject", &[hdc, target]);
    // (Resized by the program after it took the icon's size, #2261.)
    let mut window = ctx.shared.borrow().gui.window(hwnd).cloned().unwrap();
    (window.width, window.height) = (40, 40);
    paint_static_icon(&ctx, &mut memory, &window, hdc);
    let shared = ctx.shared.borrow();
    let s = shared.gdi.bitmap_surface(target).unwrap();
    let background = sys_color(15);
    assert_eq!(s.get(2, 2), Some(LIT));
    assert_eq!(s.get(20, 2), Some(background ^ LIT), "the background XOR its colour");
    assert_eq!(s.get(35, 35), Some(background));
}
