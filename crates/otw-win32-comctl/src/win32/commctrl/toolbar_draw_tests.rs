//! Tests of a toolbar's hot button, custom draw and background.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{HOT_BUTTONS, TB_HWND, TB_PARENT, centre, count, hot_toolbar, pixel, repaint, solid_list};

// ── #751: the hot button and custom drawing ───────────────────────

/// #751, as Wine's TOOLBAR_MouseMove and TOOLBAR_SetHotItemEx: in a
/// flat toolbar the button under the pointer is hot, the parent told
/// first (TBN_HOTITEMCHANGE: the old and new commands, HICF_MOUSE with
/// HICF_ENTERING from none, HICF_LEAVING to none); a separator is no
/// button, a disabled one is told but never hot; the toolbar watches
/// the pointer leave (TME_LEAVE) and WM_MOUSELEAVE makes none hot.
/// The parent may refuse. Both layouts.
#[test]
fn a_flat_toolbar_makes_the_button_under_the_pointer_hot() {
    for ptr in [4u32, 8] {
        let (ctx, mut program) = hot_toolbar(ptr, TBSTYLE_FLAT, &HOT_BUTTONS);
        let rects: Vec<Rect> = (0..4).map(|i| program.rect_of(&ctx, i)).collect();
        assert_eq!(program.hot_item(&ctx), -1);
        let (x, y) = centre(rects[0]);
        program.move_to(&ctx, x, y);
        assert_eq!(program.hot_item(&ctx), 0, "{ptr}");
        assert_eq!(program.hot, [(0, 101, HICF_MOUSE | HICF_ENTERING)], "{ptr}");
        assert_eq!(ctx.shared.borrow().gui.mouse_leave, TB_HWND, "it watches the pointer leave");
        // The same button again: nothing new.
        program.move_to(&ctx, x + 1, y);
        assert_eq!(program.hot.len(), 1);
        // Over the separator: none.
        let (x, y) = centre(rects[1]);
        program.move_to(&ctx, x, y);
        assert_eq!((program.hot_item(&ctx), program.hot[1]), (-1, (101, 0, HICF_MOUSE | HICF_LEAVING)), "{ptr}");
        // The disabled button: told, not hot.
        let (x, y) = centre(rects[2]);
        program.move_to(&ctx, x, y);
        assert_eq!((program.hot_item(&ctx), program.hot[2]), (-1, (0, 103, HICF_MOUSE | HICF_ENTERING)), "{ptr}");
        let (x, y) = centre(rects[3]);
        program.move_to(&ctx, x, y);
        assert_eq!(program.hot_item(&ctx), 3);
        // The pointer leaves.
        program.send(&ctx, 0x02A3, 0, 0);
        assert_eq!((program.hot_item(&ctx), *program.hot.last().unwrap()), (-1, (104, 0, HICF_MOUSE | HICF_LEAVING)), "{ptr}");
        // The parent refuses: none stays.
        program.refuse_hot = true;
        program.move_to(&ctx, x, y);
        assert_eq!(program.hot_item(&ctx), -1, "refused");
    }
}

/// #751: a toolbar neither flat nor themed has no hot button
/// (TB_GETHOTITEM -1, nothing told) but still watches the pointer
/// leave; a themed program's toolbar has one, flat or not.
#[test]
fn only_a_flat_or_themed_toolbar_has_a_hot_button() {
    let (ctx, mut program) = hot_toolbar(4, 0, &HOT_BUTTONS);
    let (x, y) = centre(program.rect_of(&ctx, 0));
    program.move_to(&ctx, x, y);
    assert_eq!((program.hot_item(&ctx), program.hot.len()), (-1, 0));
    assert_eq!(ctx.shared.borrow().gui.mouse_leave, TB_HWND);
    ctx.shared.borrow_mut().uxtheme.themed = true;
    program.move_to(&ctx, x, y);
    assert_eq!(program.hot_item(&ctx), 0, "themed");
}

/// #751, as Wine's TOOLBAR_SetHotItem: TB_SETHOTITEM gives the old hot
/// index (-1: none) and tells the parent (HICF_OTHER); an index past
/// the buttons changes nothing; -1 makes none hot. TB_SETHOTITEM2
/// takes the reason. With anchor highlighting (TB_SETANCHORHIGHLIGHT)
/// the hot button stays when the pointer leaves the buttons. Buttons
/// inserted or deleted before it keep it on the same button.
#[test]
fn tb_sethotitem_and_anchor_highlighting() {
    let (ctx, mut program) = hot_toolbar(4, TBSTYLE_FLAT, &HOT_BUTTONS);
    assert_eq!(program.send(&ctx, 0x448, 3, 0) as i32, -1, "none was hot");
    assert_eq!((program.hot_item(&ctx), program.hot[0]), (3, (0, 104, HICF_OTHER | HICF_ENTERING)));
    assert_eq!(program.send(&ctx, 0x448, 9, 0), 3, "past the buttons: the hot one");
    assert_eq!(program.hot_item(&ctx), 3);
    assert_eq!(program.send(&ctx, 0x45E, 0, HICF_MOUSE), 3, "TB_SETHOTITEM2");
    assert_eq!(program.hot[1], (104, 101, HICF_MOUSE));
    // A button inserted before it, then deleted.
    crate::win32::x64::write_struct(&mut program, &TBBUTTON, 0x2_2000, &[0, 99, TBSTATE_ENABLED as u32, 0, 0, 0, u32::MAX]);
    program.send(&ctx, 0x443, 0, 0x2_2000);
    assert_eq!(program.hot_item(&ctx), 1, "the same button");
    program.send(&ctx, 0x416, 0, 0);
    assert_eq!(program.hot_item(&ctx), 0);
    assert_eq!(program.send(&ctx, 0x448, u32::MAX, 0), 0);
    assert_eq!(program.hot_item(&ctx), -1);
    // Anchored: the separator and leaving keep it.
    assert_eq!(program.send(&ctx, 0x449, 1, 0), 0, "TB_SETANCHORHIGHLIGHT");
    assert_eq!(program.send(&ctx, 0x44A, 0, 0), 1);
    let rects: Vec<Rect> = (0..2).map(|i| program.rect_of(&ctx, i)).collect();
    let (x, y) = centre(rects[0]);
    program.move_to(&ctx, x, y);
    let (x, y) = centre(rects[1]);
    program.move_to(&ctx, x, y);
    program.send(&ctx, 0x02A3, 0, 0);
    assert_eq!(program.hot_item(&ctx), 0, "anchored");
}

/// #751, as Wine's TOOLBAR_DrawFrame: a flat toolbar's hot button is
/// raised (BDR_RAISEDINNER: white top and left, shadow bottom and
/// right), the others flat; its image comes from the hot list
/// (TB_SETHOTIMAGELIST). Themed, the hot button is the theme's
/// TP_BUTTON in TS_HOT.
#[test]
fn the_hot_button_is_raised_and_shows_its_hot_image() {
    let (ctx, mut program) = hot_toolbar(4, TBSTYLE_FLAT, &HOT_BUTTONS);
    let (normal, hot) = (solid_list(&ctx, &mut program, &[0x0000FF, 0x0000FF, 0x0000FF]), solid_list(&ctx, &mut program, &[0xFF0000, 0xFF0000, 0xFF0000]));
    program.send(&ctx, 0x430, 0, normal);
    program.send(&ctx, 0x434, 0, hot);
    let r = program.rect_of(&ctx, 0);
    let s = program.paint(&ctx);
    assert_eq!((pixel(&s, r.left, r.top), pixel(&s, r.right - 1, r.bottom - 1)), (sys_color(15), sys_color(15)), "not hot: flat");
    let (cx, cy) = centre(r);
    assert_eq!(pixel(&s, cx, cy), 0x0000FF, "its image");
    program.move_to(&ctx, cx, cy);
    let s = program.paint(&ctx);
    assert_eq!((pixel(&s, r.left, r.top + 3), pixel(&s, r.left + 3, r.top)), (sys_color(20), sys_color(20)), "white top and left");
    assert_eq!((pixel(&s, r.right - 1, r.top + 3), pixel(&s, r.left + 3, r.bottom - 1)), (sys_color(16), sys_color(16)), "shadow right and bottom");
    assert_eq!(pixel(&s, cx, cy), 0xFF0000, "the hot image");
    let other = program.rect_of(&ctx, 3);
    assert_eq!(pixel(&s, centre(other).0, centre(other).1), 0x0000FF, "the others' images");
    // Themed: the theme's hot button under the image.
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let s = program.paint(&ctx);
    use crate::win32::uxtheme::look;
    let mut want = Surface::new(r.width(), r.height(), 32);
    let mut p = user::Painter { surface: &mut want, clip: crate::win32::gfx::Region::from_rect(Rect::new(0, 0, r.width(), r.height())), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    p.fill(Rect::new(0, 0, r.width(), r.height()), sys_color(15));
    crate::win32::uxtheme::draw::draw(&mut p, &look::look(look::Class::Toolbar, 1, 2).unwrap(), Rect::new(0, 0, r.width(), r.height()));
    for (x, y) in [(1, r.height() / 2), (r.width() / 2, 1), (2, 2), (r.width() - 2, r.height() - 2)] {
        assert_eq!(pixel(&s, r.left + x, r.top + y), pixel(&want, x, y), "the theme's at {x}, {y}");
    }
    assert_ne!(pixel(&want, 2, 2), sys_color(15), "the theme's hot look shows");
}

/// #751, as Wine's TOOLBAR_Refresh and TOOLBAR_DrawButton: painting
/// asks the parent NM_CUSTOMDRAW with an NMTBCUSTOMDRAW: the whole
/// (CDDS_PREPAINT, the client rectangle, nothing else); answered
/// CDRF_NOTIFYITEMDRAW, each button but separators (CDDS_ITEMPREPAINT:
/// its rectangle, command, CDIS_* state and dwData, the system's
/// colours, its text rectangle, TRANSPARENT and OPAQUE); post-paints
/// when asked for; a skipped button (CDRF_SKIPDEFAULT) gets none.
/// Both layouts.
#[test]
fn a_toolbar_asks_its_parent_to_custom_draw() {
    use crate::win32::header::{CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT, CDRF_SKIPDEFAULT};
    assert_eq!((NMTBCUSTOMDRAW.size(false), NMTBCUSTOMDRAW.size(true)), (112, 160));
    assert_eq!((NMTBHOTITEM.size(false), NMTBHOTITEM.size(true)), (24, 40));
    for ptr in [4u32, 8] {
        let mut buttons = HOT_BUTTONS;
        buttons[3].2 |= TBSTATE_CHECKED;
        let (ctx, mut program) = hot_toolbar(ptr, TBSTYLE_FLAT, &buttons);
        let rects: Vec<Rect> = (0..4).map(|i| program.rect_of(&ctx, i)).collect();
        let (x, y) = centre(rects[0]);
        program.move_to(&ctx, x, y);
        program.paint(&ctx);
        assert_eq!(program.drawn, [(CDDS_PREPAINT, 0, 0, Rect::new(0, 0, 600, 40), 0)], "{ptr}: the whole only");
        program.drawn.clear();
        program.answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT);
        program.answers.insert(CDDS_ITEMPREPAINT, CDRF_NOTIFYPOSTPAINT);
        program.paint(&ctx);
        let client = Rect::new(0, 0, 600, 40);
        assert_eq!(
            program.drawn,
            [
                (CDDS_PREPAINT, 0, 0, client, 0),
                (CDDS_ITEMPREPAINT, 101, CDIS_HOT, rects[0], 0x11),
                (CDDS_ITEMPOSTPAINT, 101, CDIS_HOT, rects[0], 0x11),
                (CDDS_ITEMPREPAINT, 103, CDIS_DISABLED, rects[2], 0x33),
                (CDDS_ITEMPOSTPAINT, 103, CDIS_DISABLED, rects[2], 0x33),
                (CDDS_ITEMPREPAINT, 104, CDIS_CHECKED, rects[3], 0x44),
                (CDDS_ITEMPOSTPAINT, 104, CDIS_CHECKED, rects[3], 0x44),
                (CDDS_POSTPAINT, 0, 0, client, 0),
            ],
            "{ptr}"
        );
        let (colours, text_rect, mode, hl_mode) = program.given[0];
        assert_eq!(colours, ItemColours::default(), "{ptr}");
        assert_eq!(colours.text, crate::win32::gfx::rgb_to_colorref(sys_color(18)));
        assert_eq!((mode, hl_mode), (1, 2), "TRANSPARENT, OPAQUE");
        assert!(rects[0].contains(text_rect.left, text_rect.top), "{text_rect:?} in {:?}", rects[0]);
        program.drawn.clear();
        program.answers.insert(CDDS_ITEMPREPAINT, CDRF_SKIPDEFAULT | CDRF_NOTIFYPOSTPAINT);
        program.paint(&ctx);
        assert!(program.drawn.iter().all(|d| d.0 != CDDS_ITEMPOSTPAINT), "skipped: no post-paint");
    }
}

/// #751: what the parent answers changes the drawing: CDRF_SKIPDEFAULT
/// at CDDS_PREPAINT draws no buttons (the checked one's pattern gone)
/// and asks no more; at CDDS_ITEMPREPAINT that button alone; its
/// clrText colours the label; TBCDRF_HILITEHOTTRACK fills the hot
/// button with clrHighlightHotTrack and writes its label in
/// clrTextHighlight; TBCDRF_NOEDGES leaves the hot button flat; a
/// changed clrBtnFace is the checked button's face.
#[test]
fn custom_draw_answers_change_how_buttons_are_drawn() {
    use crate::win32::gfx::rgb_to_colorref;
    use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW, CDRF_SKIPDEFAULT};
    let buttons = [(-2, 1, TBSTATE_ENABLED, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Open", 0), (-2, 2, TBSTATE_ENABLED | TBSTATE_CHECKED, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Save", 0)];
    let (ctx, mut program) = hot_toolbar(4, TBSTYLE_FLAT | TBSTYLE_LIST, &buttons);
    let (open, save) = (program.rect_of(&ctx, 0), program.rect_of(&ctx, 1));
    let s = program.paint(&ctx);
    assert!(count(&s, open, sys_color(18)) > 10, "its label in button text");
    assert!(count(&s, save, sys_color(20)) > 50, "the checked one's pattern");
    program.answers.insert(CDDS_PREPAINT, CDRF_SKIPDEFAULT | CDRF_NOTIFYITEMDRAW);
    let s = program.paint(&ctx);
    assert_eq!((count(&s, open, sys_color(18)), count(&s, save, 0xE0E0E0)), (0, 0), "no buttons drawn");
    assert_eq!(program.drawn.iter().filter(|d| d.0 == CDDS_ITEMPREPAINT).count(), 0, "nor asked about");
    program.answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
    // clrText and clrBtnFace.
    program.colours = vec![(TBCD_TEXT, rgb_to_colorref(0xCC0000)), (TBCD_BTNFACE, rgb_to_colorref(0x00CC00))];
    let s = program.paint(&ctx);
    assert!(count(&s, open, 0xCC0000) > 10 && count(&s, open, sys_color(18)) == 0, "the parent's text colour");
    assert!(count(&s, save, 0x00CC00) > 50, "the parent's face colour");
    // TBCDRF_HILITEHOTTRACK on the hot button.
    let (x, y) = centre(open);
    program.move_to(&ctx, x, y);
    program.colours = vec![(TBCD_HOTTRACK, rgb_to_colorref(0x0000CC)), (TBCD_TEXT_HIGHLIGHT, rgb_to_colorref(0xFFFF00))];
    program.answers.insert(CDDS_ITEMPREPAINT, TBCDRF_HILITEHOTTRACK);
    let s = program.paint(&ctx);
    assert!(count(&s, open, 0x0000CC) > 50, "clrHighlightHotTrack behind it");
    assert!(count(&s, open, 0xFFFF00) > 10, "its label in clrTextHighlight");
    assert_eq!(count(&s, save, 0x0000CC), 0, "only the hot one");
    // TBCDRF_NOEDGES: no raised frame.
    program.colours.clear();
    program.answers.insert(CDDS_ITEMPREPAINT, 0);
    let s = program.paint(&ctx);
    assert_eq!(pixel(&s, open.right - 1, open.top + 3), sys_color(16), "raised");
    program.answers.insert(CDDS_ITEMPREPAINT, TBCDRF_NOEDGES);
    let s = program.paint(&ctx);
    assert_eq!(pixel(&s, open.right - 1, open.top + 3), sys_color(15), "TBCDRF_NOEDGES");
    // CDRF_SKIPDEFAULT for a button: it alone is not drawn.
    program.answers.insert(CDDS_ITEMPREPAINT, CDRF_SKIPDEFAULT);
    let s = program.paint(&ctx);
    assert_eq!(count(&s, open, sys_color(18)) + count(&s, save, 0xE0E0E0), 0, "neither drawn");
}

// ── #769: erase stages, a transparent background, marked buttons ─

/// #769, as Wine's TOOLBAR_DoEraseBackground: a TBSTYLE_CUSTOMERASE
/// toolbar asks its parent CDDS_PREERASE (only the DC, the rest
/// zero) before CDDS_PREPAINT, and CDDS_POSTERASE after the
/// background when answered CDRF_NOTIFYPOSTERASE; CDRF_SKIPDEFAULT
/// leaves the background to the parent. Without the style, no erase
/// stages. Both layouts.
#[test]
fn a_custom_erase_toolbar_asks_its_parent_around_the_background() {
    use crate::win32::header::{CDDS_PREPAINT, CDRF_SKIPDEFAULT};
    let zero = Rect::new(0, 0, 0, 0);
    for ptr in [4u32, 8] {
        let (ctx, mut program) = hot_toolbar(ptr, TBSTYLE_FLAT, &HOT_BUTTONS);
        repaint(&ctx, &mut program);
        assert_eq!(program.drawn.iter().map(|d| d.0).collect::<Vec<_>>(), [CDDS_PREPAINT], "{ptr}: no erase stages");

        let (ctx, mut program) = hot_toolbar(ptr, TBSTYLE_FLAT | TBSTYLE_CUSTOMERASE, &HOT_BUTTONS);
        repaint(&ctx, &mut program);
        assert_eq!(program.drawn[..2], [(CDDS_PREERASE, 0, 0, zero, 0), (CDDS_PREPAINT, 0, 0, Rect::new(0, 0, 600, 40), 0)], "{ptr}");
        program.drawn.clear();
        program.answers.insert(CDDS_PREERASE, CDRF_NOTIFYPOSTERASE);
        repaint(&ctx, &mut program);
        assert_eq!(program.drawn.iter().map(|d| d.0).collect::<Vec<_>>(), [CDDS_PREERASE, CDDS_POSTERASE, CDDS_PREPAINT], "{ptr}");
        assert_eq!(program.drawn[1], (CDDS_POSTERASE, 0, 0, zero, 0));
        // Skipped: the parent erased; what was there stays.
        program.drawn.clear();
        program.answers.insert(CDDS_PREERASE, CDRF_SKIPDEFAULT | CDRF_NOTIFYPOSTERASE);
        ctx.shared.borrow_mut().gdi.surfaces.get_mut(&TB_PARENT).unwrap().put(590, 30, 0x123456);
        let s = repaint(&ctx, &mut program);
        assert_eq!(pixel(&s, 590, 30), 0x123456, "{ptr}: not erased");
        assert_eq!(program.drawn.iter().map(|d| d.0).collect::<Vec<_>>(), [CDDS_PREERASE, CDDS_PREPAINT], "{ptr}: no CDDS_POSTERASE");
        program.answers.clear();
        let s = repaint(&ctx, &mut program);
        assert_eq!(pixel(&s, 590, 30), sys_color(15), "{ptr}: erased");
    }
}

/// #769: a TBSTYLE_TRANSPARENT toolbar's parent draws its background
/// under it: WM_ERASEBKGND on the toolbar's DC with its origin moved
/// by the toolbar's place in the parent (Wine's OffsetWindowOrgEx),
/// put back after; in a themed program WM_PRINTCLIENT too (as
/// DrawThemeParentBackground). Its buttons are drawn over it. A
/// toolbar without the style is the face colour and asks nothing,
/// unless themed (#780: Wine's TOOLBAR_IsThemed): then the parent
/// draws under it all the same, but not when SetWindowTheme turned
/// its theme off.
#[test]
fn a_transparent_toolbars_parent_draws_its_background() {
    for (transparent, themed) in [(true, false), (true, true), (false, false), (false, true)] {
        let style = TBSTYLE_FLAT | TBSTYLE_LIST | if transparent { TBSTYLE_TRANSPARENT } else { 0 };
        let (ctx, mut program) = hot_toolbar(4, style, &[(-2, 1, TBSTATE_ENABLED | TBSTATE_CHECKED, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Open", 0)]);
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        {
            let mut shared = ctx.shared.borrow_mut();
            let window = shared.gui.window_mut(TB_HWND).unwrap();
            window.x = 20;
            window.y = 30;
        }
        program.background = Some((ctx.clone(), 0x336699));
        let open = program.rect_of(&ctx, 0);
        if !transparent && themed {
            ctx.shared.borrow_mut().uxtheme.unthemed_windows.insert(TB_HWND);
            repaint(&ctx, &mut program);
            assert_eq!(program.erases, [], "themed off");
            ctx.shared.borrow_mut().uxtheme.unthemed_windows.clear();
        }
        let s = repaint(&ctx, &mut program);
        let at = |x: i32, y: i32| pixel(&s, 20 + x, 30 + y);
        let label = format!("transparent {transparent} themed {themed}");
        if !transparent && !themed {
            assert_eq!(program.erases, [], "{label}");
            assert_eq!(at(590, 30), sys_color(15), "{label}");
            continue;
        }
        let mut wanted = vec![(0x0014, (20, 30))];
        if themed {
            wanted.push((0x0318, (20, 30)));
        }
        assert_eq!(program.erases, wanted, "{label}");
        assert_eq!(at(590, 30), 0x336699, "{label}: the parent's colour beside the buttons");
        assert_eq!(at(0, 39), 0x336699, "{label}: to the toolbar's corner");
        assert_ne!(at(-1, -1), 0x336699, "{label}: nothing outside the toolbar");
        assert!(count(&s, open.offset(20, 30), sys_color(18)) > 10, "{label}: its label over it");
        assert!(program.erases.len() < 3);
    }
}

/// #780, #2342 (every style replayed in `toolbar_style_tests`): a
/// TBSTYLE_FLAT toolbar is TBSTYLE_TRANSPARENT whatever its place; one
/// made with neither CCS_TOP nor CCS_NOMOVEY gets CCS_TOP.
#[test]
fn a_flat_toolbar_is_made_transparent() {
    for (given, wanted) in [
        (TBSTYLE_FLAT, TBSTYLE_FLAT | TBSTYLE_TRANSPARENT | CCS_TOP),
        (TBSTYLE_FLAT | TBSTYLE_LIST | CCS_NORESIZE, TBSTYLE_FLAT | TBSTYLE_LIST | CCS_NORESIZE | TBSTYLE_TRANSPARENT | CCS_TOP),
        (TBSTYLE_FLAT | CCS_TOP, TBSTYLE_FLAT | TBSTYLE_TRANSPARENT | CCS_TOP),
        (TBSTYLE_FLAT | CCS_NOMOVEY, TBSTYLE_FLAT | TBSTYLE_TRANSPARENT | CCS_NOMOVEY),
        (TBSTYLE_FLAT | CCS_TOP | CCS_NOMOVEY, TBSTYLE_FLAT | TBSTYLE_TRANSPARENT | CCS_TOP | CCS_NOMOVEY),
        (TBSTYLE_LIST, TBSTYLE_LIST | CCS_TOP),
    ] {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: TB_HWND, class: "ToolbarWindow32".into(), style: 0x5000_0000 | given, ..Default::default() });
        toolbar_proc(&ctx, &mut memory, TB_HWND, user::WM_NCCREATE, 0, 0);
        assert_eq!(style_of(&ctx, TB_HWND), 0x5000_0000 | wanted, "{given:#x}");
    }
}

/// #779, #780: a flat toolbar in a rebar's band (made transparent at
/// creation) shows the band's colour round its buttons: the rebar's
/// WM_ERASEBKGND on the toolbar's DC fills the band with its clrBack
/// where the toolbar is.
#[test]
fn a_flat_toolbar_in_a_band_shows_the_bands_colour() {
    let buttons = [(-2, 1, TBSTATE_ENABLED, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Open", 0)];
    let (ctx, mut program) = hot_toolbar(4, TBSTYLE_FLAT | TBSTYLE_LIST, &buttons);
    toolbar_proc(&ctx, &mut program, TB_HWND, user::WM_NCCREATE, 0, 0);
    {
        let mut shared = ctx.shared.borrow_mut();
        let window = shared.gui.window_mut(TB_HWND).unwrap();
        (window.x, window.y) = (20, 2);
    }
    // The toolbar's band first: it takes the room the other leaves
    // (Wine's REBAR_FindBandToGrow), the other at the bar's end.
    crate::win32::rebar::test_band(&ctx, TB_PARENT, TB_HWND, (300, 60), 0xCC8833);
    crate::win32::rebar::test_band(&ctx, TB_PARENT, 0, (10, 60), 0x00AA00);
    program.background = Some((ctx.clone(), 0));
    program.rebar = true;
    let open = program.rect_of(&ctx, 0);
    let s = repaint(&ctx, &mut program);
    assert_eq!(program.erases, [(0x0014, (20, 2))]);
    let at = |x: i32, y: i32| pixel(&s, 20 + x, 2 + y);
    assert_eq!((at(590, 30), at(0, 39)), (0xCC8833, 0xCC8833), "the band's colour beside the buttons");
    assert_ne!(pixel(&s, 5, 50), 0x00AA00, "the rebar's own pixels not drawn on");
    assert!(count(&s, open.offset(20, 2), sys_color(18)) > 10, "its label over it");
}

/// #769, as Wine's TOOLBAR_MarkButton, TOOLBAR_DrawString and
/// TOOLBAR_DrawImage: TB_MARKBUTTON marks a button (TBSTATE_MARKED,
/// TB_ISBUTTONHIGHLIGHTED) and takes the mark off; the parent sees
/// CDIS_MARKED; its label is drawn in clrTextHighlight on clrMark and
/// its image blended half with the highlight colour, but with
/// TBCDRF_NOMARK as any other. An unknown command is refused.
#[test]
fn a_marked_button_is_highlighted() {
    use crate::win32::gfx::rgb_to_colorref;
    use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW};
    let buttons = [(0, 1, TBSTATE_ENABLED, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Open", 0), (0, 2, TBSTATE_ENABLED, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Save", 0)];
    let (ctx, mut program) = hot_toolbar(4, TBSTYLE_FLAT | TBSTYLE_LIST, &buttons);
    let blue = solid_list(&ctx, &mut program, &[0x0000FF]);
    program.send(&ctx, 0x430, 0, blue);
    assert_eq!(program.send(&ctx, 0x406, 2, 1), 1, "TB_MARKBUTTON");
    assert_eq!(program.send(&ctx, 0x406, 99, 1), 0, "no such button");
    // (TBSTATE_MARKED itself, #2222.)
    assert_eq!(program.send(&ctx, 0x40E, 2, 0), 0x80, "TB_ISBUTTONHIGHLIGHTED");
    assert_eq!(program.send(&ctx, 0x40E, 1, 0), 0);
    assert_eq!(program.send(&ctx, 0x412, 2, 0) as u8, TBSTATE_ENABLED | TBSTATE_MARKED, "TB_GETSTATE");
    program.answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
    program.colours = vec![(TBCD_MARK, rgb_to_colorref(0x00AA00)), (TBCD_TEXT_HIGHLIGHT, rgb_to_colorref(0xFFFF00))];
    let (open, save) = (program.rect_of(&ctx, 0), program.rect_of(&ctx, 1));
    let s = repaint(&ctx, &mut program);
    let states: Vec<u32> = program.drawn.iter().filter(|d| d.0 == CDDS_ITEMPREPAINT).map(|d| d.2).collect();
    assert_eq!(states, [0, CDIS_MARKED]);
    assert!(count(&s, save, 0x00AA00) > 20, "clrMark behind its label");
    assert!(count(&s, save, 0xFFFF00) > 10, "its label in clrTextHighlight");
    assert_eq!(count(&s, open, 0x00AA00) + count(&s, open, 0xFFFF00), 0, "the other plain");
    let half = |a: u32, b: u32| ((a >> 16 & 0xFF) + (b >> 16 & 0xFF)) / 2 << 16 | ((a >> 8 & 0xFF) + (b >> 8 & 0xFF)) / 2 << 8 | ((a & 0xFF) + (b & 0xFF)) / 2;
    let blended = half(0x0000FF, sys_color(13));
    assert!(count(&s, save, blended) >= 16 * 15, "its image blended with the highlight");
    assert!(count(&s, open, 0x0000FF) >= 16 * 15, "the other's image as it is");
    // TBCDRF_NOMARK: as any other.
    program.answers.insert(CDDS_ITEMPREPAINT, TBCDRF_NOMARK);
    let s = repaint(&ctx, &mut program);
    assert_eq!(count(&s, save, 0x00AA00) + count(&s, save, 0xFFFF00) + count(&s, save, blended), 0, "TBCDRF_NOMARK");
    assert!(count(&s, save, 0x0000FF) >= 16 * 15);
    // The mark off.
    program.answers.remove(&CDDS_ITEMPREPAINT);
    assert_eq!(program.send(&ctx, 0x406, 2, 0), 1);
    assert_eq!(program.send(&ctx, 0x40E, 2, 0), 0);
    let s = repaint(&ctx, &mut program);
    assert_eq!(count(&s, save, 0x00AA00), 0, "unmarked");
}

/// #769: TBCDRF_BLENDICON blends a button's image half with what is
/// under it (the face here); TBCDRF_USECDCOLORS makes a themed
/// program's toolbar use the parent's clrText, which it otherwise
/// leaves for the theme's (unthemed it is always used).
#[test]
fn blendicon_and_usecdcolors_answers() {
    use crate::win32::gfx::rgb_to_colorref;
    use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW};
    let buttons = [(0, 1, TBSTATE_ENABLED, BTNS_AUTOSIZE | BTNS_SHOWTEXT, "Open", 0)];
    let (ctx, mut program) = hot_toolbar(4, TBSTYLE_FLAT | TBSTYLE_LIST, &buttons);
    let list = solid_list(&ctx, &mut program, &[0x0000FF]);
    program.send(&ctx, 0x430, 0, list);
    let open = program.rect_of(&ctx, 0);
    program.answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
    program.answers.insert(CDDS_ITEMPREPAINT, TBCDRF_BLENDICON);
    let s = repaint(&ctx, &mut program);
    let half = ((sys_color(15) >> 16 & 0xFF) / 2) << 16 | ((sys_color(15) >> 8 & 0xFF) / 2) << 8 | ((sys_color(15) & 0xFF) + 0xFF) / 2;
    assert!(count(&s, open, half) >= 16 * 15, "half the face");
    assert_eq!(count(&s, open, 0x0000FF), 0);
    // clrText: unthemed it shows; themed only with TBCDRF_USECDCOLORS.
    program.colours = vec![(TBCD_TEXT, rgb_to_colorref(0xCC0000))];
    program.answers.insert(CDDS_ITEMPREPAINT, 0);
    let s = repaint(&ctx, &mut program);
    assert!(count(&s, open, 0xCC0000) > 10, "unthemed: the parent's colour");
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let s = repaint(&ctx, &mut program);
    assert_eq!(count(&s, open, 0xCC0000), 0, "themed: the theme's");
    assert!(count(&s, open, sys_color(18)) > 10);
    program.answers.insert(CDDS_ITEMPREPAINT, TBCDRF_USECDCOLORS);
    let s = repaint(&ctx, &mut program);
    assert!(count(&s, open, 0xCC0000) > 10, "TBCDRF_USECDCOLORS");
}
