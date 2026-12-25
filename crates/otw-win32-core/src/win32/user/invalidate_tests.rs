//! GetUpdateRgn (#1980): the update region copied into the program's
//! region, in client coordinates, and its kind. Sublime Text selects it
//! as its paint DC's clip before it blits its frame; with the stub's
//! empty region nothing of its editor reached the window.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;

const PLAIN: u32 = 0x1_0010;
const MIRRORED: u32 = 0x1_0020;

fn call(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

fn windows(ctx: &ApiContext) {
    let popup = |hwnd: u32, ex_style: u32| GuestWindow { hwnd, x: 100, y: 50, width: 300, height: 200, style: WS_POPUP | WS_VISIBLE, ex_style, visible: true, ..Default::default() };
    ctx.shared.borrow_mut().gui.windows.extend([popup(PLAIN, 0), popup(MIRRORED, rtl::WS_EX_LAYOUTRTL)]);
}

fn invalidate(ctx: &ApiContext, memory: &mut Sparse, hwnd: u32, r: [i32; 4]) {
    for (i, v) in r.iter().enumerate() {
        memory.write_u32(0x100 + i as u32 * 4, *v as u32).unwrap();
    }
    call(ctx, memory, "USER32.dll", "InvalidateRect", &[hwnd, 0x100, 0]);
}

fn rects(ctx: &ApiContext, region: u32) -> Vec<(i32, i32, i32, i32)> {
    match ctx.shared.borrow().gdi.objects.get(&region) {
        Some(crate::win32::gdi::GdiObject::Region(r)) => {
            let mut out: Vec<_> = r.rects.iter().map(|r| (r.left, r.top, r.right, r.bottom)).collect();
            out.sort();
            out
        }
        _ => panic!("no region"),
    }
}

#[test]
fn get_update_rgn_copies_the_update_region_and_says_its_kind() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    windows(&ctx);
    let region = call(&ctx, &mut memory, "GDI32.dll", "CreateRectRgn", &[0, 0, 0, 0]);
    call(&ctx, &mut memory, "USER32.dll", "ValidateRect", &[PLAIN, 0]);
    invalidate(&ctx, &mut memory, PLAIN, [0, 0, 10, 10]);
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetUpdateRgn", &[PLAIN, region, 0]), 2, "SIMPLEREGION");
    assert_eq!(rects(&ctx, region), [(0, 0, 10, 10)]);
    invalidate(&ctx, &mut memory, PLAIN, [50, 60, 70, 80]);
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetUpdateRgn", &[PLAIN, region, 0]), 3, "COMPLEXREGION");
    assert_eq!(rects(&ctx, region), [(0, 0, 10, 10), (50, 60, 70, 80)]);
    // Asking changes nothing: the window still has its update.
    assert!(!ctx.shared.borrow().gui.window(PLAIN).unwrap().update.is_empty());
    // Validated: an empty region, NULLREGION.
    call(&ctx, &mut memory, "USER32.dll", "ValidateRect", &[PLAIN, 0]);
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetUpdateRgn", &[PLAIN, region, 0]), 1, "NULLREGION");
    assert!(rects(&ctx, region).is_empty());
    // No such window, or no region: ERROR.
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetUpdateRgn", &[0x9_9990, region, 0]), 0);
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetUpdateRgn", &[PLAIN, 0x9_9990, 0]), 0);
}

#[test]
fn a_mirrored_windows_update_region_is_in_its_own_coordinates() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    windows(&ctx);
    let region = call(&ctx, &mut memory, "GDI32.dll", "CreateRectRgn", &[0, 0, 0, 0]);
    call(&ctx, &mut memory, "USER32.dll", "ValidateRect", &[MIRRORED, 0]);
    invalidate(&ctx, &mut memory, MIRRORED, [0, 0, 10, 10]);
    // Kept at the right of the surface, given as the program put it.
    assert_eq!(ctx.shared.borrow().gui.window(MIRRORED).unwrap().update.bounds().left, 290);
    assert_eq!(call(&ctx, &mut memory, "USER32.dll", "GetUpdateRgn", &[MIRRORED, region, 0]), 2);
    assert_eq!(rects(&ctx, region), [(0, 0, 10, 10)]);
}

/// #2010: RedrawWindow with RDW_INTERNALPAINT and nothing invalid is one
/// WM_PAINT (winit's request_redraw, how FigCraft and PhotoCraft ask for
/// their next frame); handed out once, and RDW_NOINTERNALPAINT takes a
/// pending one back.
#[test]
fn an_internal_paint_is_one_wm_paint_with_nothing_invalid() {
    const RDW_INTERNALPAINT: u32 = 0x2;
    const RDW_NOINTERNALPAINT: u32 = 0x10;
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    windows(&ctx);
    let thread = memory.current_thread();
    for hwnd in [PLAIN, MIRRORED] {
        call(&ctx, &mut memory, "USER32.dll", "ValidateRect", &[hwnd, 0]);
    }
    assert_eq!(next_paint(&mut ctx.shared.borrow_mut(), 0, thread), None);
    call(&ctx, &mut memory, "USER32.dll", "RedrawWindow", &[PLAIN, 0, 0, RDW_INTERNALPAINT]);
    assert!(ctx.shared.borrow().gui.window(PLAIN).unwrap().update.is_empty(), "nothing is invalidated");
    assert_eq!(next_paint(&mut ctx.shared.borrow_mut(), 0, thread), Some(PLAIN));
    assert_eq!(next_paint(&mut ctx.shared.borrow_mut(), 0, thread), None, "only once");
    // Asked for again, it comes again; taken back, it does not.
    call(&ctx, &mut memory, "USER32.dll", "RedrawWindow", &[PLAIN, 0, 0, RDW_INTERNALPAINT]);
    assert_eq!(next_paint(&mut ctx.shared.borrow_mut(), 0, thread), Some(PLAIN));
    call(&ctx, &mut memory, "USER32.dll", "RedrawWindow", &[PLAIN, 0, 0, RDW_INTERNALPAINT]);
    call(&ctx, &mut memory, "USER32.dll", "RedrawWindow", &[PLAIN, 0, 0, RDW_NOINTERNALPAINT]);
    assert_eq!(next_paint(&mut ctx.shared.borrow_mut(), 0, thread), None);
}
