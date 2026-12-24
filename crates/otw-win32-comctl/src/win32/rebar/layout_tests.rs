//! Tests of the layout: headers, rows, the bar's place and size, RBN_CHILDSIZE and RBN_AUTOBREAK.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{add, bands, bar, child_window, header_of, insert, mouse, placed_of, recorded, rects, spans, three, width_of, window_of, window_rect};

/// #731: a band's header (Wine's test_bandinfo): a lone band's label
/// with 4 pixels before and after it; with a second band both get a
/// gripper (2 + 3 + 4 pixels); RBBS_NOGRIPPER and RBBS_HIDETITLE
/// take theirs out; RBBIM_HEADERSIZE fixes the width and shows as
/// style 0x40000000.
#[test]
fn a_bands_header_holds_its_gripper_and_label() {
    let (ctx, mut memory, hwnd) = bar();
    let abc = width_of(&ctx, "ABC");
    insert(&ctx, &mut memory, hwnd, 0, "ABC", 0, (15, 20));
    assert_eq!(header_of(&ctx, &mut memory, hwnd, 0), (4 + abc + 4, RBBS_CHILDEDGE), "a lone band: no gripper");
    insert(&ctx, &mut memory, hwnd, 0, "", 0, (0, 0));
    assert_eq!(header_of(&ctx, &mut memory, hwnd, 0).0, 9 + abc + 4, "a gripper once there are two");
    assert_eq!(header_of(&ctx, &mut memory, hwnd, 1).0, 9, "a gripper alone");
    let rebar = with_rebar(&ctx, hwnd, |r| r.clone());
    let mut band = rebar.bands[0].clone();
    band.style = RBBS_NOGRIPPER;
    assert_eq!(header(&rebar, &band).width, 4 + abc + 4);
    band.style = RBBS_HIDETITLE;
    assert_eq!(header(&rebar, &band), Header { gripper: true, image: false, text: false, width: 9, height: 0 });
    band.style = RBBS_FIXEDSIZE;
    assert!(!header(&rebar, &band).gripper, "a fixed band cannot be moved");
    // RB_SETBARINFO's image list: a band's RBBIM_IMAGE in its header,
    // 2 pixels after it.
    let list = crate::win32::commctrl::add_image_list(&ctx, &mut memory, crate::win32::commctrl::ImageList::new(16, 16, 0, 1, 1));
    for (at, value) in [(0x2_6000, 12), (0x2_6004, RBIM_IMAGELIST), (0x2_6008, list)] {
        let _ = memory.write_u32(at, value);
    }
    assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x0404, 0, 0x2_6000), 1, "RB_SETBARINFO");
    let _ = memory.write_u32(0x2_6008, 0);
    rebar_proc(&ctx, &mut memory, hwnd, 0x0403, 0, 0x2_6000);
    assert_eq!(memory.read_u32(0x2_6008), Some(list), "RB_GETBARINFO");
    let info = 0x2_1000;
    let v = View::new(&memory, &REBARBANDINFO, info);
    v.set(&mut memory, 1, RBBIM_IMAGE);
    v.set(&mut memory, 7, 0);
    rebar_proc(&ctx, &mut memory, hwnd, 0x040B, 1, info);
    assert_eq!(header_of(&ctx, &mut memory, hwnd, 1).0, 9 + 16 + 2);
    // RBBIM_HEADERSIZE.
    let info = 0x2_1000;
    let v = View::new(&memory, &REBARBANDINFO, info);
    v.set(&mut memory, 1, RBBIM_HEADERSIZE);
    v.set(&mut memory, 19, 50);
    rebar_proc(&ctx, &mut memory, hwnd, 0x040B, 0, info);
    assert_eq!(header_of(&ctx, &mut memory, hwnd, 0), (50, RBBS_FIXEDHEADER | RBBS_CHILDEDGE));
}

/// #731: the child is placed after the header, RB_GETBANDBORDERS
/// gives the header's width on the left; a band without a header
/// keeps its child at the border as before. RB_GETRECT follows the
/// layout; the bar is as tall as a label when its band is.
#[test]
fn a_bands_child_starts_after_its_header() {
    let (ctx, mut memory, hwnd) = bar();
    let child = 0x900;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: 0x800, width: 10, height: 10, visible: true, ..Default::default() });
    insert(&ctx, &mut memory, hwnd, 0, "", child, (100, 22));
    assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.y)), Some((BORDER, BORDER)), "no header: as before");
    let label = "Address";
    let info = 0x2_1000;
    crate::win32::unicode::write_wide(&mut memory, 0x2_2000, &label.encode_utf16().collect::<Vec<u16>>(), true);
    let v = View::new(&memory, &REBARBANDINFO, info);
    v.set(&mut memory, 1, RBBIM_TEXT);
    v.set(&mut memory, 5, 0x2_2000);
    rebar_proc(&ctx, &mut memory, hwnd, 0x040B, 0, info);
    let header = 4 + width_of(&ctx, label) + 4;
    assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.width)), Some((header, 400 - header - POST_CHILD)));
    rebar_proc(&ctx, &mut memory, hwnd, 0x0422, 0, 0x2_5000);
    assert_eq!(memory.read_u32(0x2_5000), Some(header as u32), "RB_GETBANDBORDERS");
    rebar_proc(&ctx, &mut memory, hwnd, 0x0409, 0, 0x2_5000);
    assert_eq!((memory.read_u32(0x2_5008), memory.read_u32(0x2_500C)), (Some(400), Some(26)), "RB_GETRECT");
    let rebar = with_rebar(&ctx, hwnd, |r| r.clone());
    let placed = place(&rebar, 400);
    let Parts { gripper, text, .. } = parts(&rebar, &placed[0]);
    assert_eq!((gripper, text), (None, Rect::new(4, 1, header - 4, 25)));
}

/// #750: WM_SETFONT gives the bar a font (REBAR_SetFont): WM_GETFONT
/// gives it back, the bands' labels are measured again in it, the
/// headers widen and the bar is as tall as a line of it; WM_SETFONT(0)
/// goes back to the GUI face.
#[test]
fn a_rebar_measures_its_labels_in_the_font_wm_setfont_gives() {
    let (ctx, mut memory, hwnd) = bar();
    insert(&ctx, &mut memory, hwnd, 0, "Address", 0, (100, 10));
    let small = header_of(&ctx, &mut memory, hwnd, 0).0;
    assert_eq!(small, 4 + width_of(&ctx, "Address") + 4);
    let lf = crate::win32::gdi::LogFont { height: -30, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"MS Sans Serif".to_vec() };
    let big = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
    rebar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, big, 1);
    assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x0031, 0, 0), big, "WM_GETFONT");
    let face = ctx.shared.borrow().gdi.font(big).face();
    let wide = FaceLine::new(&ctx, face, &"Address".encode_utf16().collect::<Vec<u16>>()).width(face);
    assert!(wide > small - 8);
    assert_eq!(header_of(&ctx, &mut memory, hwnd, 0).0, 4 + wide + 4);
    assert_eq!(rebar_proc(&ctx, &mut memory, hwnd, 0x041B, 0, 0) as i32, face.height.max(10 + 2 * BORDER), "RB_GETBARHEIGHT");
    rebar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, 0, 1);
    assert_eq!(header_of(&ctx, &mut memory, hwnd, 0).0, small, "the default again");
    // A band added after WM_SETFONT is measured in the font.
    rebar_proc(&ctx, &mut memory, hwnd, user::WM_SETFONT, big, 1);
    insert(&ctx, &mut memory, hwnd, RBBS_NOGRIPPER, "Address", 0, (10, 10));
    assert_eq!(header_of(&ctx, &mut memory, hwnd, 1).0, 4 + wide + 4);
}

/// #790, as Wine's REBAR_Layout: RBBS_BREAK starts a new row; with
/// RBS_BANDBORDERS 2 pixels between bands and between rows; the last
/// band of each row to the bar's end; rows all as tall as the
/// tallest band, each its own with RBS_VARHEIGHT.
#[test]
fn bands_go_in_rows_with_space_for_their_borders() {
    let sizes = [(100, 20, 0), (100, 20, 0), (50, 10, RBBS_BREAK)];
    // 100 + the border either side.
    let w = 104;
    assert_eq!(rects(&bands(0, &sizes), 400), [(0, Rect::new(0, 0, w, 24)), (0, Rect::new(w, 0, 400, 24)), (1, Rect::new(0, 24, 400, 48))], "no borders");
    let bordered = bands(RBS_BANDBORDERS, &sizes);
    assert_eq!(rects(&bordered, 400), [(0, Rect::new(0, 0, w, 24)), (0, Rect::new(w + 2, 0, 400, 24)), (1, Rect::new(0, 26, 400, 50))]);
    assert_eq!(height(&bordered, 400), 50);
    let varying = bands(RBS_BANDBORDERS | RBS_VARHEIGHT, &sizes);
    assert_eq!(rects(&varying, 400)[2], (1, Rect::new(0, 26, 400, 40)), "its own height");
    assert_eq!(height(&varying, 400), 40);
    // A hidden band breaks nothing.
    let mut hidden = bands(0, &[(100, 20, 0), (50, 10, RBBS_BREAK | RBBS_HIDDEN), (50, 10, 0)]);
    assert_eq!(place(&hidden, 400).iter().map(|p| p.row).collect::<Vec<_>>(), [0, 0]);
    hidden.bands[1].style &= !RBBS_HIDDEN;
    assert_eq!(place(&hidden, 400).iter().map(|p| p.row).collect::<Vec<_>>(), [0, 1, 1]);
}

/// #790: a band that does not fit beside the row's bands at their
/// smallest (cxMinChild, the header and the border, the 2 pixels
/// between with RBS_BANDBORDERS) starts a new row (Wine's soft
/// break).
#[test]
fn a_band_that_does_not_fit_goes_to_the_next_row() {
    let rows = |style: u32, width: i32| place(&bands(style, &[(150, 20, 0), (150, 20, 0), (150, 20, 0)]), width).iter().map(|p| p.row).collect::<Vec<_>>();
    assert_eq!(rows(0, 462), [0, 0, 0], "154 x 3 fits");
    assert_eq!(rows(0, 461), [0, 0, 1]);
    // 2 + 154 + 2 + 154, then 154: Wine counts the 2 before the
    // first row's first band, not before the band it checks.
    assert_eq!(rows(RBS_BANDBORDERS, 466), [0, 0, 0]);
    assert_eq!(rows(RBS_BANDBORDERS, 465), [0, 0, 1]);
    assert_eq!(rows(0, 200), [0, 1, 2], "one a row");
}

/// #791, as Wine's REBAR_Layout: each band of a row as wide as its cx
/// (at least its smallest); the space left goes to the last band
/// wider than the row's first at its smallest that is not fixed, else
/// to the last as small; too wide, the bands are shrunk from the
/// right.
#[test]
fn a_rows_bands_take_their_widths_as_windows_lays_them_out() {
    let (ctx, _, hwnd) = three(0, 0);
    assert_eq!(spans(&ctx, hwnd), [(0, 63, 0x41), (63, 126, 0x42), (126, 400, 0x43)], "the last takes the rest");
    let (ctx, _, hwnd) = three(0, 100);
    assert_eq!(spans(&ctx, hwnd), [(0, 274, 0x41), (274, 337, 0x42), (337, 400, 0x43)], "the first, wider than the smallest, takes it");
    let mut rebar = bands(0, &[]);
    for _ in 0..3 {
        rebar.bands.push(Band { min_cx: 50, min_cy: 20, cx: 300, ..Band::new() });
    }
    let widths: Vec<i32> = place(&rebar, 400).iter().map(|p| p.rect.width()).collect();
    assert_eq!(widths, [274, 63, 63], "shrunk from the right");
}

/// #792, as Wine's REBAR_ForceResize: a bar sizes itself across its
/// parent at its top, 2 pixels down without CCS_NODIVIDER; at its
/// bottom with CCS_BOTTOM; where it is with CCS_NOMOVEY; with
/// CCS_NOPARENTALIGN as wide as it is, where it is (2 pixels down
/// without CCS_NODIVIDER); with CCS_NORESIZE not at all, its bands
/// laid out in its own width. WS_BORDER adds an etched edge round it.
#[test]
fn a_rebar_places_itself_as_its_common_control_styles_say() {
    let placed = |style: u32| {
        let (ctx, mut p, hwnd) = recorded(style, (10, 50), (200, 30));
        add(&ctx, &mut p, hwnd, 0, "", 0, (50, 20), 0, 0, 1);
        let band = rebar_proc(&ctx, &mut p, hwnd, 0x0409, 0, 0x2_5000);
        assert_eq!(band, 1);
        (window_rect(&ctx, hwnd), crate::win32::gdi::read_rect(&mut p, 0x2_5000).unwrap().right)
    };
    assert_eq!(placed(0), (Rect::new(0, 2, 400, 26), 400), "CCS_TOP: the divider's 2 pixels above");
    assert_eq!(placed(CCS_NODIVIDER), (Rect::new(0, 0, 400, 24), 400));
    assert_eq!(placed(CCS_NODIVIDER | CCS_BOTTOM), (Rect::new(0, 276, 400, 300), 400));
    assert_eq!(placed(CCS_NODIVIDER | CCS_NOMOVEY), (Rect::new(0, 50, 400, 74), 400));
    assert_eq!(placed(CCS_NODIVIDER | CCS_NOPARENTALIGN), (Rect::new(10, 50, 210, 74), 200));
    assert_eq!(placed(CCS_NOPARENTALIGN), (Rect::new(10, 52, 210, 76), 200), "moved down by the divider");
    assert_eq!(placed(CCS_NODIVIDER | CCS_NORESIZE), (Rect::new(10, 50, 210, 80), 200), "its own size");
    assert_eq!(placed(CCS_NODIVIDER | WS_BORDER), (Rect::new(-2, -2, 402, 26), 400), "the edges outside the client");
    let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER | WS_BORDER, (0, 0), (400, 30));
    add(&ctx, &mut p, hwnd, 0, "", 0, (50, 20), 0, 0, 1);
    assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(user::client_size), Some((400, 24)));
}

#[test]
fn a_rebar_tells_its_parent_when_its_height_changes() {
    let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
    add(&ctx, &mut p, hwnd, RBBS_FIXEDSIZE, "", 0, (150, 20), 0, 0, 1);
    assert_eq!(p.codes(), [RBN_HEIGHTCHANGE]);
    add(&ctx, &mut p, hwnd, RBBS_FIXEDSIZE, "", 0, (150, 20), 0, 0, 2);
    assert_eq!(p.codes(), [RBN_HEIGHTCHANGE], "it fits beside");
    add(&ctx, &mut p, hwnd, RBBS_FIXEDSIZE, "", 0, (150, 20), 0, 0, 3);
    assert_eq!(p.codes(), [RBN_HEIGHTCHANGE, RBN_HEIGHTCHANGE], "wrapped");
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x041B, 0, 0), 48, "RB_GETBARHEIGHT");
}

/// #792, as Wine's REBAR_SizeToHeight: RB_SIZETORECT breaks rows from
/// the last band back to fill a taller rectangle; an
/// RBBS_VARIABLEHEIGHT band's child grows in cyIntegral's steps up to
/// cyMaxChild.
#[test]
fn rb_sizetorect_breaks_rows_and_grows_variable_height_bands() {
    let (ctx, mut p, hwnd) = three(0, 0);
    let _ = crate::win32::gdi::write_rect(&mut p, 0x2_5000, Rect::new(0, 0, 400, 72));
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x0417, 0, 0x2_5000), 1);
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 3, "three rows");
    assert_eq!(window_rect(&ctx, hwnd).height(), 72);
    assert_eq!(p.codes(), [RBN_HEIGHTCHANGE]);
    // A variable-height band: 20, then steps of 10 up to 60.
    let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER | RBS_VARHEIGHT, (0, 0), (400, 30));
    let child = 0x900;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: 0x800, style: 0x4000_0000, width: 10, height: 10, visible: true, ..Default::default() });
    add(&ctx, &mut p, hwnd, RBBS_VARIABLEHEIGHT, "", child, (50, 20), 0, 0, 1);
    let v = View::new(&p, &REBARBANDINFO, 0x2_1000);
    for (field, value) in [(1, RBBIM_CHILDSIZE), (9, 50), (10, 20), (14, 20), (15, 60), (16, 10)] {
        v.set(&mut p, field, value);
    }
    rebar_proc(&ctx, &mut p, hwnd, 0x040B, 0, 0x2_1000);
    assert_eq!(window_rect(&ctx, hwnd).height(), 24);
    let _ = crate::win32::gdi::write_rect(&mut p, 0x2_5000, Rect::new(0, 0, 400, 50));
    rebar_proc(&ctx, &mut p, hwnd, 0x0417, 0, 0x2_5000);
    assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| w.height), Some(40), "20 and two steps of 10");
    assert_eq!(window_rect(&ctx, hwnd).height(), 44);
    let _ = crate::win32::gdi::write_rect(&mut p, 0x2_5000, Rect::new(0, 0, 400, 200));
    rebar_proc(&ctx, &mut p, hwnd, 0x0417, 0, 0x2_5000);
    assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| w.height), Some(60), "at most cyMaxChild");
    v.set(&mut p, 1, RBBIM_CHILDSIZE);
    rebar_proc(&ctx, &mut p, hwnd, 0x041C, 0, 0x2_1000);
    assert_eq!((v.get32(&mut p, 14), v.get32(&mut p, 15), v.get32(&mut p, 16)), (60, 60, 10), "RB_GETBANDINFO's cyChild, cyMaxChild, cyIntegral");
}

/// #792: an RBS_AUTOSIZE bar sized (WM_SIZE) lays its bands out to
/// fill its height and tells its parent RBN_AUTOSIZE with the
/// rectangle it was given and the one it has.
#[test]
fn an_autosize_rebar_fills_its_height_when_sized() {
    let (ctx, mut p, hwnd) = three(CCS_NORESIZE | RBS_AUTOSIZE, 0);
    ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().height = 72;
    p.seen.clear();
    rebar_proc(&ctx, &mut p, hwnd, user::WM_SIZE, 0, (72 << 16) | 400);
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 3, "three rows");
    assert!(p.codes().contains(&RBN_AUTOSIZE), "{:?}", p.codes());
    assert_eq!(p.autosize.map(|a| (a.1, a.2)), Some((Rect::new(0, 0, 400, 72), Rect::new(0, 0, 400, 72))));
}

/// #792, as Wine's REBAR_CalcVertBand: a CCS_VERT bar lays its bands
/// out top to bottom down its parent's height, as wide as their
/// height across; a band's child centred across it below the header;
/// RBBS_NOVERT bands hidden there. RB_GETRECT gives the layout's
/// coordinates, swapped, as Windows.
#[test]
fn a_vertical_rebar_lays_its_bands_out_top_to_bottom() {
    let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER | CCS_VERT, (0, 0), (30, 300));
    let child = 0x900;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: child, parent: 0x800, style: 0x4000_0000, width: 10, height: 10, visible: true, ..Default::default() });
    add(&ctx, &mut p, hwnd, 0, "", child, (50, 20), 0, 0, 1);
    add(&ctx, &mut p, hwnd, 0, "", 0, (50, 20), 0, 0, 2);
    add(&ctx, &mut p, hwnd, RBBS_NOVERT, "", 0, (50, 20), 0, 0, 3);
    assert_eq!(window_rect(&ctx, hwnd), Rect::new(0, 0, 24, 300), "down the parent's height");
    let placed: Vec<Rect> = with_rebar(&ctx, hwnd, |r| placed(r).iter().map(|p| p.rect).collect());
    assert_eq!(placed, [Rect::new(0, 0, 24, 63), Rect::new(0, 63, 24, 300)], "the RBBS_NOVERT band hidden");
    rebar_proc(&ctx, &mut p, hwnd, 0x0409, 1, 0x2_5000);
    assert_eq!(crate::win32::gdi::read_rect(&mut p, 0x2_5000), Some(Rect::new(63, 0, 300, 24)), "RB_GETRECT swapped");
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x0409, 2, 0x2_5000), 0, "hidden");
    assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.y, w.width, w.height)), Some((2, 9, 20, 63 - 9 - BORDER)));
    let rebar = with_rebar(&ctx, hwnd, |r| r.clone());
    let first = &placed_of(&rebar)[0];
    assert_eq!(parts(&rebar, first).gripper, Some(Rect::new(2, 2, 22, 5)), "a flat gripper at its top");
    // Dragged down its column.
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONDOWN, (10, 66));
    mouse(&ctx, &mut p, hwnd, WM_MOUSEMOVE, (10, 116));
    mouse(&ctx, &mut p, hwnd, WM_LBUTTONUP, (10, 116));
    let moved: Vec<Rect> = with_rebar(&ctx, hwnd, |r| placed_of(r).iter().map(|p| p.rect).collect());
    assert_eq!(moved, [Rect::new(0, 0, 24, 113), Rect::new(0, 113, 24, 300)]);
}

/// #800, as Wine's REBAR_MoveChildWindows: each layout tells the
/// parent RBN_CHILDSIZE for every band's child, even when nothing
/// moved: uBand, wID, the child's rectangle and the band's past its
/// header. The child goes where the parent leaves rcChild.
#[test]
fn a_bands_child_goes_where_rbn_childsize_leaves_it() {
    let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
    let child = 0x900;
    child_window(&ctx, child, "Static", 10);
    add(&ctx, &mut p, hwnd, 0, "Aa", 0, (0, 20), 150, 0, 1);
    add(&ctx, &mut p, hwnd, 0, "", child, (50, 20), 0, 0, 7);
    let rebar = with_rebar(&ctx, hwnd, |r| r.clone());
    let band = &placed(&rebar)[1];
    let c = parts(&rebar, band).child;
    let past = Rect::new(band.rect.left + band.header.width, band.rect.top, band.rect.right, band.rect.bottom);
    assert!(band.header.width > 0);
    assert_eq!(p.child_sizes.last(), Some(&(1, 7, c, past)));
    assert_eq!(window_of(&ctx, child), (c.left, c.top, c.width(), c.height()));
    let sent = p.child_sizes.len();
    rebar_proc(&ctx, &mut p, hwnd, user::WM_SIZE, 0, 0);
    assert_eq!(p.child_sizes.len(), sent + 1, "again though nothing moved");
    p.child_rect = Some(Rect::new(200, 4, 300, 18));
    rebar_proc(&ctx, &mut p, hwnd, user::WM_SIZE, 0, 0);
    assert_eq!(window_of(&ctx, child), (200, 4, 100, 14), "the parent's rectangle");
    // A bar without children tells nothing.
    let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
    add(&ctx, &mut p, hwnd, 0, "Aa", 0, (0, 20), 150, 0, 1);
    assert!(p.child_sizes.is_empty());
    // A CCS_VERT bar's band past its header is below it.
    let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER | CCS_VERT, (0, 0), (30, 300));
    child_window(&ctx, child, "Static", 10);
    add(&ctx, &mut p, hwnd, 0, "Aa", child, (20, 50), 0, 0, 3);
    let rebar = with_rebar(&ctx, hwnd, |r| r.clone());
    let band = &placed(&rebar)[0];
    let (_, _, _, rect) = p.child_sizes.last().copied().unwrap();
    assert_eq!(rect, Rect::new(band.rect.left, band.rect.top + band.header.width, band.rect.right, band.rect.bottom));
}

/// #800, as Wine's REBAR_MoveChildWindows: a combo box (or
/// ComboBoxEx) in a band keeps its own height, centred in the child's
/// rectangle.
#[test]
fn a_combo_box_in_a_band_keeps_its_height_centred() {
    for class in ["ComboBox", "ComboBoxEx32"] {
        let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
        let child = 0x900;
        child_window(&ctx, child, class, 21);
        add(&ctx, &mut p, hwnd, 0, "", child, (100, 40), 0, 0, 1);
        let (_, _, c, _) = p.child_sizes.last().copied().unwrap();
        assert_eq!(c.height(), 40);
        assert_eq!(window_of(&ctx, child), (c.left, (c.top + c.bottom - 21) / 2, c.width(), 21), "{class}");
    }
}

/// #800: RBN_AUTOBREAK (comctl32 6) before a break appears because a
/// band does not fit: uBand, wID, the message that laid the bar out,
/// the band's style, fAutoBreak TRUE. Not again while the break
/// stays, nor for RBBS_BREAK; again when it comes back. Cleared by
/// the parent, the band stays in its row.
#[test]
fn a_break_that_appears_is_told_with_rbn_autobreak() {
    let (ctx, mut p, hwnd) = recorded(CCS_NODIVIDER, (0, 0), (400, 30));
    add(&ctx, &mut p, hwnd, 0, "", 0, (200, 20), 0, 0, 1);
    add(&ctx, &mut p, hwnd, 0, "", 0, (250, 20), 0, 0, 2);
    assert_eq!(p.breaks, [(1, 2, 0x040A, RBBS_CHILDEDGE, 1)], "RB_INSERTBANDW broke the row");
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 2);
    rebar_proc(&ctx, &mut p, hwnd, user::WM_SIZE, 0, 0);
    assert_eq!(p.breaks.len(), 1, "the break is there already");
    // Wide enough: one row; narrow again: the break comes back.
    ctx.shared.borrow_mut().gui.window_mut(0x800).unwrap().width = 600;
    rebar_proc(&ctx, &mut p, hwnd, user::WM_SIZE, 0, 0);
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 1);
    ctx.shared.borrow_mut().gui.window_mut(0x800).unwrap().width = 400;
    rebar_proc(&ctx, &mut p, hwnd, user::WM_SIZE, 0, 0);
    assert_eq!(p.breaks.last(), Some(&(1, 2, user::WM_SIZE, RBBS_CHILDEDGE, 1)));
    // Refused: the third band stays in the second row, shrunk.
    p.refuse = vec![3];
    add(&ctx, &mut p, hwnd, 0, "", 0, (200, 20), 0, 0, 3);
    assert_eq!(p.breaks.last(), Some(&(2, 3, 0x040A, RBBS_CHILDEDGE, 1)));
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 2);
    assert_eq!(with_rebar(&ctx, hwnd, |r| (r.bands[1].row, r.bands[2].row)), (1, 1));
    // RBBS_BREAK's row is the program's: nothing asked.
    let asked = p.breaks.len();
    add(&ctx, &mut p, hwnd, RBBS_BREAK, "", 0, (20, 20), 0, 0, 4);
    assert_eq!(p.breaks.len(), asked + 1, "only the third band, refused again");
    assert_eq!(rebar_proc(&ctx, &mut p, hwnd, 0x040D, 0, 0), 3);
}
