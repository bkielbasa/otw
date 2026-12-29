//! What the list view's views share of their layout: an item's parts,
//! the header and the rows, the images' rooms, the list's own font, and
//! the item rectangles and hit tests of whichever view it is in. The
//! views: `listview_report`, `listview_list`, `listview_icon` and
//! `listview_arrange`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// LVM_GETITEMRECT's parts.
pub(super) const LVIR_BOUNDS: u32 = 0;
pub(super) const LVIR_ICON: u32 = 1;
pub(super) const LVIR_LABEL: u32 = 2;
pub(super) const LVIR_SELECTBOUNDS: u32 = 3;
/// LVHITTESTINFO's flags.
pub(super) const LVHT_NOWHERE: u32 = 0x1;
pub(super) const LVHT_ONITEMICON: u32 = 0x2;
pub(super) const LVHT_ONITEMLABEL: u32 = 0x4;
pub(super) const LVHT_ONITEMSTATEICON: u32 = 0x8;
/// LVHT_ONITEMICON | LVHT_ONITEMLABEL | LVHT_ONITEMSTATEICON.
pub(super) const LVHT_ONITEM: u32 = 0xE;
const LVHT_ABOVE: u32 = 0x8;
const LVHT_BELOW: u32 = 0x10;
const LVHT_TORIGHT: u32 = 0x20;
pub(super) const LVHT_TOLEFT: u32 = 0x40;
pub(super) const LVS_EX_FULLROWSELECT: u32 = 0x20;
/// LVFINDINFO's flags: by lParam, by text (whole or its start), around
/// to the first item.
pub(super) const LVFI_PARAM: u32 = 0x1;
pub(super) const LVFI_STRING: u32 = 0x2;
pub(super) const LVFI_PARTIAL: u32 = 0x8;
pub(super) const LVFI_WRAP: u32 = 0x20;
/// LVM_SETCOLUMNWIDTH's widths that measure: the widest text, or the
/// header's (the last column: the rest of the list).
pub(super) const LVSCW_AUTOSIZE: i32 = -1;
pub(super) const LVSCW_AUTOSIZE_USEHEADER: i32 = -2;
/// What Windows adds to the widest text of an autosized column, and to
/// its header's text.
/// What LVSCW_AUTOSIZE adds to a subitem column's widest text, to the
/// first column's (`TRAILING_ITEM_PADDING`), and LVSCW_AUTOSIZE_USEHEADER
/// to the header's text; a list-mode item's label is its text and
/// `LIST_LABEL_PADDING` wide; a fitted column of comctl32 version 6 is no
/// narrower than `FITTED_MINIMUM`. Windows' (#886; LABELS guests, runs
/// 50394543470 and the one after it: in DejaVu Sans 16 a column fitted to
/// "nnnnn mm nnnnnn", 150 wide, is 158, to an empty subitem 12, to its
/// header 162; fitted to "x", 10 wide, 18 in version 5 and 25 in 6).
pub(super) const TRAILING_LABEL_PADDING: i32 = 12;
pub(super) const TRAILING_ITEM_PADDING: i32 = 8;
pub(super) const TRAILING_HEADER_PADDING: i32 = 12;
pub(super) const LIST_LABEL_PADDING: i32 = 12;
pub(super) const FITTED_MINIMUM: i32 = 25;

/// An item's parts, in the list's client coordinates (LVM_GETITEMRECT):
/// all of it, its image, its label, what is highlighted when it is
/// selected, and its checkbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ItemRects {
    pub(super) bounds: crate::win32::gfx::Rect,
    pub(super) icon: crate::win32::gfx::Rect,
    pub(super) label: crate::win32::gfx::Rect,
    pub(super) select: crate::win32::gfx::Rect,
    pub(super) state: Option<crate::win32::gfx::Rect>,
    /// Where the label's text is (and its margins): what a hit test
    /// finds the label at.
    pub(super) text: crate::win32::gfx::Rect,
}

impl ItemRects {
    pub(super) fn part(&self, code: u32) -> Option<crate::win32::gfx::Rect> {
        Some(match code {
            LVIR_BOUNDS => self.bounds,
            LVIR_ICON => self.icon,
            LVIR_LABEL => self.label,
            LVIR_SELECTBOUNDS => self.select,
            _ => return None,
        })
    }

    /// What of the item (x, y) is on (LVHT_*), if any: its checkbox,
    /// its image or its label's text.
    pub(super) fn hit(&self, x: i32, y: i32) -> Option<u32> {
        if self.state.is_some_and(|s| s.contains(x, y)) {
            Some(LVHT_ONITEMSTATEICON)
        } else if self.icon.contains(x, y) {
            Some(LVHT_ONITEMICON)
        } else if self.text.contains(x, y) {
            Some(LVHT_ONITEMLABEL)
        } else {
            None
        }
    }
}

/// The width a report view takes an empty label's text as, in every font
/// (#1249; lv1249 runs 50869902850 and 50870483110, "t0": select 2 19 49
/// 35 in Segoe UI 9, and the same 47 from the label in Arial 20, Tahoma
/// 8, Segoe UI 15 and after a small image; version 6 4 24 51 43).
pub(super) const EMPTY_LABEL_WIDTH: i32 = 39;

/// Whether the list shows its header: in report view, or in every view
/// with LVS_EX_HEADERINALLVIEWS (#627); never with LVS_NOCOLUMNHEADER.
pub(super) fn header_shown(ctx: &ApiContext, hwnd: u32) -> bool {
    let style = ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0);
    let all_views = with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_HEADERINALLVIEWS != 0);
    style & LVS_NOCOLUMNHEADER == 0 && (view_of(ctx, hwnd) == LVS_REPORT || all_views)
}

pub(super) fn header_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    if !header_shown(ctx, hwnd) {
        return 0;
    }
    // Its header's: taller with a filter row (HDS_FILTERBAR, #608), and
    // version 6's themed (#1278; a list's header stays themed when the
    // list's theme is taken off, lv1278v6-windows.txt).
    match header_of(ctx, hwnd) {
        0 => {
            let themed = ctx.shared.borrow().uxtheme.themed;
            crate::win32::header::height_of(ListFont::of(ctx, hwnd).header_height(), themed, false)
        }
        header => crate::win32::header::layout_height(ctx, header),
    }
}

/// How far under its header a report view's rows start: 2 in comctl32
/// version 5 once LVM_SETEXTENDEDLISTVIEWSTYLE was sent, whatever it set
/// (a mask that changes nothing, a style set and cleared again), when
/// (before the font, the columns or the items, in another view) and in
/// every font, with LVS_NOCOLUMNHEADER from the client's top; the header
/// and HDM_LAYOUT keep their height, and a resize, LVM_UPDATE,
/// LVM_ARRANGE or WM_SETFONT later do not take it back. Version 6's
/// start right under it (#1276; `scripts/windows-oracle/lv1066.c` round
/// lv1276, run 50889992281, `testdata/lv1276-windows.txt`: "Segoe UI
/// -12, no call, after items" header 19 and item 0 0 19 200 35,
/// "FULLROWSELECT mask only, after made" item 0 0 21 200 37).
pub(super) fn rows_gap(ctx: &ApiContext, hwnd: u32) -> i32 {
    let v5 = !ctx.shared.borrow().uxtheme.themed;
    if v5 && view_of(ctx, hwnd) == LVS_REPORT && with_list(ctx, hwnd, |list| list.ex_style_sent) {
        2
    } else {
        0
    }
}

/// Where a report view's first row starts in its client: under its
/// header (`header_height`) and `rows_gap`.
pub(super) fn rows_top(ctx: &ApiContext, hwnd: u32) -> i32 {
    header_height(ctx, hwnd) + rows_gap(ctx, hwnd)
}

/// A row's height in report view: the font's, or the small or state
/// images' (`row_images`). Version 6's rows in a TrueType font are the
/// text and 4, or the images and 1 (#1236; lv1066.c round lv1236, run
/// 50856691219: "Vreport O" in Segoe UI 9, cells of 15, rows of 19 at
/// 24, 43; "X32" 33; version 5 16 and 33), as LVM_GETITEMSPACING answers
/// them there (`small_answer`); in any font, its tmHeight (`ListFont::
/// cell`; #1294, lv1313: the system font's 16 makes rows of 20). The
/// parent's of rows it draws (#2845).
pub(super) fn row_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    listview_ownerdraw::given_height(ctx, hwnd).unwrap_or_else(|| font_row_height(ctx, hwnd, row_images(ctx, hwnd)))
}

/// The height the font and `images` give a report view's rows.
pub(super) fn font_row_height(ctx: &ApiContext, hwnd: u32, images: Option<(i32, i32)>) -> i32 {
    let font = ListFont::of(ctx, hwnd);
    if ctx.shared.borrow().uxtheme.themed {
        return small_icon_rows_v6(font.cell(), images.map_or(0, |i| i.1), false).1;
    }
    font.row_height(images)
}

/// The list's view: LVM_SETVIEW's, else its style's (LVS_TYPEMASK).
pub(super) fn view_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    let style = ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0);
    let set = ctx.shared.borrow().gui.ext.find::<Controls>().and_then(|c| c.list_views.get(&hwnd)).and_then(|l| l.view);
    set.unwrap_or(style & 3)
}

/// An image list's size and image `index` (None when there is no such
/// list or image).
pub(crate) fn list_image(ctx: &ApiContext, list: u32, index: i32) -> (Option<(i32, i32)>, Option<crate::win32::commctrl::ListImage>) {
    let shared = ctx.shared.borrow();
    let Some(lists) = shared.ext.find::<crate::win32::commctrl::ImageLists>() else { return (None, None) };
    let Some(images) = lists.get(&list) else { return (None, None) };
    let image = usize::try_from(index).ok().and_then(|i| images.images.get(i).cloned());
    (Some((images.width, images.height)), image)
}

/// The side of version 6's check boxes' state images (Windows: a large
/// spacing 43 x 56 once LVS_EX_CHECKBOXES was turned on, lv1125).
const CHECK_BOX_ROOM: i32 = 13;

/// Keep image list `which`'s (LVSIL_NORMAL, LVSIL_SMALL, LVSIL_STATE)
/// size for version 6's large spacing (`measure_icon_spacing`), when it
/// is given; with none, 0 at a change of view (`anew`) and else what it
/// was. While LVS_EX_CHECKBOXES is on the list has a state list, the
/// check boxes' (`note_check_boxes`) or one given since ("Vsmall C1 X16
/// T" 43 x 59), unless the program took it away ("Vsmall C1 X0 Vlist
/// Vsmall" ends 96 x 19 in version 6, and version 5's rows go back to
/// 16 at the X0; lv1201).
///
/// The rows are as high as these (`row_images`, #1205), so: a state
/// list given after a higher one leaves version 6's height ("Vsmall
/// X32 X16" stays 96 x 33, and after WM_SETFONT and WM_SETTINGCHANGE;
/// "Vsmall X32 X48 X16" 49), until small images of another height look
/// at the state list as it is (`state_as_it_is`: "Vsmall X32 X16 S32
/// S16" ends 131 x 19, "Vsmall X32 X0 S16" 112 x 19), check boxes or a
/// change of view ("Vsmall X32 X16 Vlist Vsmall" 115 x 19). Version 5
/// looks at its state list as it is every time ("Vsmall X32 X16" 96 x
/// 17, "Vsmall X32 X0" 96 x 16): its `anew` is always.
pub(super) fn note_images(ctx: &ApiContext, hwnd: u32, which: usize, anew: bool) {
    let images = with_list(ctx, hwnd, |list| list.images[which]);
    let size = list_image(ctx, images, -1).0;
    let v6 = ctx.shared.borrow().uxtheme.themed;
    if size.is_some() || anew {
        with_list(ctx, hwnd, |list| {
            let was = list.image_rooms[which];
            list.image_rooms[which] = size.unwrap_or((0, 0));
            if which == 2 && v6 && !anew {
                list.image_rooms[2].1 = list.image_rooms[2].1.max(was.1);
            }
        });
    }
}

/// Version 6, small images of another height given: the rows are
/// measured with the state list as it is then, whatever higher one the
/// list had before (`note_images`).
pub(super) fn state_as_it_is(ctx: &ApiContext, hwnd: u32) {
    if ctx.shared.borrow().uxtheme.themed {
        note_images(ctx, hwnd, 2, true);
    }
}

/// LVS_EX_CHECKBOXES was turned on: its state images are the ones kept
/// for version 6's large spacing, and the ones the rows are as high as
/// (#1205). Version 6's are 13; version 5's are the size of the small
/// images the list was given, else of its large images, else 16
/// (Windows, lv1066.c rounds lv1125b and lv1205: version 5's "Vsmall
/// C1" 96 x 17, "Vsmall L32 C1" 96 x 33, "Vsmall S16 L32 C1" 112 x 17,
/// "Vicon L48 C1" 96 x 49, "Vicon C1 L32" stays 96 x 17; and the column
/// it then measures, "Vicon L32 C1 Vsmall" 83 x 33). Version 6 turning
/// them on measures the rows with the small list as it is: one taken
/// away no longer makes them high, though it keeps its room across
/// ("Vsmall S32 S0 C1" 128 x 19 with the icon rectangle 48 wide, and 19
/// still after WM_SETFONT).
///
/// The check boxes are a state image list of the list's own, of two
/// images, in the place of any the program gave (#1201; Windows Server
/// 2025 and 2022, lv1066.c round lv1201, run 50833985995: after "X16
/// C1" LVM_GETIMAGELIST(LVSIL_STATE) answers another list than the
/// program's, "13 x 13 of 2" in version 6 and "16 x 16 of 2" in version
/// 5, 32 x 32 with large images of 32). Version 6 destroys the
/// program's list as it does ("given no list"), LVS_SHAREIMAGELISTS or
/// not; version 5 leaves it a list ("given 16 x 16 of 3"). So a change
/// of view after the check boxes are turned off finds no state list
/// ("Vsmall X32 C1 C0 Vlist" 43 x 43 and 51 x 16 in version 6).
pub(super) fn note_check_boxes(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let v6 = ctx.shared.borrow().uxtheme.themed;
    if v6 {
        with_list(ctx, hwnd, |list| {
            list.image_rooms[2] = (CHECK_BOX_ROOM, CHECK_BOX_ROOM);
            if list.images[1] == 0 {
                list.image_rooms[1].1 = 0;
            }
        });
    } else {
        let large = with_list(ctx, hwnd, |list| list.images[0]);
        let large = list_image(ctx, large, -1).0;
        with_list(ctx, hwnd, |list| {
            let small = Some(list.image_rooms[1]).filter(|&size| size != (0, 0));
            list.image_rooms[2] = small.or(large).unwrap_or((16, 16));
        });
    }
    let (given, size) = with_list(ctx, hwnd, |list| (list.images[2], list.image_rooms[2]));
    if v6 && given != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().remove(&given);
    }
    let mut boxes = crate::win32::commctrl::ImageList::new(size.0, size.1, 0, 2, 1);
    boxes.images = vec![boxes.blank(); 2];
    let boxes = crate::win32::commctrl::add_image_list(ctx, memory, boxes);
    with_list(ctx, hwnd, |list| (list.images[2], list.box_images) = (boxes, boxes));
}

/// LVS_EX_CHECKBOXES was turned off: version 5's rows are no longer as
/// high as the check boxes ("Vsmall C1 C0" 96 x 16, "Vicon L32 C1 C0"
/// 96 x 16); version 6 keeps what it measured ("Vicon L32 C1 C0" 96 x
/// 33).
///
/// The list destroys the state list it has then, the check boxes' or
/// one the program gave over them, and has none (#1201, lv1201: after
/// "C1 C0" and after "C1 X16 C0" LVM_GETIMAGELIST(LVSIL_STATE) answers
/// none, and the list given is "no list", in both versions; the items
/// keep their state image, 1). A state list given to a list that never
/// had check boxes stays ("X16 C0").
pub(super) fn note_no_check_boxes(ctx: &ApiContext, hwnd: u32) {
    if !ctx.shared.borrow().uxtheme.themed {
        with_list(ctx, hwnd, |list| list.image_rooms[2] = (0, 0));
    }
    let state = with_list(ctx, hwnd, |list| {
        list.box_images = 0;
        core::mem::take(&mut list.images[2])
    });
    if state != 0 {
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().remove(&state);
        retake_small_left(ctx, hwnd, Retake::Back);
    }
}

/// The list is destroyed: the check boxes' state list goes with it, if
/// the list still has it.
pub(super) fn drop_check_boxes(ctx: &ApiContext, hwnd: u32) {
    let boxes = with_list(ctx, hwnd, |list| Some(list.box_images).filter(|&boxes| boxes != 0 && boxes == list.images[2]));
    if let Some(boxes) = boxes {
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().remove(&boxes);
    }
}

/// The small images' room (#1124): the size of the small images the list
/// was last given, None for none. Not the small image list's as it is
/// now: one taken away (LVM_SETIMAGELIST of 0) leaves its room in the
/// small icon, list and report views, in both versions of comctl32, and
/// the rows as high as they were. Windows Server 2025 and 2022
/// (`scripts/windows-oracle/lv1066.c` round lv1124, run 50814177245,
/// `testdata/lv1124-windows.txt` and `lv1124v6-windows.txt`): "Vsmall
/// S16 S0" keeps a small spacing of 112 x 19, bounds 2 2 55 21 and an
/// icon rectangle 2 2 18 21 (version 5: 112 x 17, 0 0 53 17, 0 0 16
/// 17), "Vsmall S32 S0" 128 x 33, "Vlist S16 S0" 112 x 17 with the icon
/// 0 0 16 17, "Vreport S32 S0 F" rows of 33 and the icon 4 24 36 57.
/// Version 6 looks at the lists again at a change of view, by the style
/// or by LVM_SETVIEW ("Vsmall S16 S0 Vlist Vsmall" ends 96 x 19 with
/// the icon 2 2 2 21, `note_images`); version 5 never does (112 x 17
/// and 0 0 16 17 after the same steps).
pub(super) fn small_room(ctx: &ApiContext, hwnd: u32) -> Option<(i32, i32)> {
    with_list(ctx, hwnd, |list| Some(list.image_rooms[1]).filter(|&size| size != (0, 0)))
}

/// The images a row of the small icon, list and report views is as high
/// as (#1205): the small images' room, as high as the state images'
/// when that is more; None with neither. Windows Server 2025 and 2022
/// (`scripts/windows-oracle/lv1066.c` rounds lv1125b and lv1205, runs
/// 50810622124 and 50827234073): a state list of 32 makes version 6's
/// small icons 96 x 33 at once ("Vsmall X32"; 96 x 19 with one of 16,
/// whose 17 is under the text's 19), its list view's rows 33 ("Vlist
/// X32") and a report's ("Vreport S16 X32", items at 24 and 57);
/// version 5's rows are 17 with a state list of 16 and 33 with one of
/// 32 in each view ("Vsmall X16", "Vlist X16", "Vreport X16", "Vsmall
/// X32"). Version 6 keeps the state images' height when their list is
/// taken away ("Vsmall X16 X32 X0" stays 33, `note_images`); version
/// 5's rows go back ("Vsmall X32 X0" 96 x 16).
pub(super) fn row_images(ctx: &ApiContext, hwnd: u32) -> Option<(i32, i32)> {
    let (small, state) = with_list(ctx, hwnd, |list| (list.image_rooms[1], list.image_rooms[2]));
    Some((small.0, small.1.max(state.1))).filter(|&size| size.1 != 0)
}

/// Make the list's own font, the icon title font as the system has it
/// now (Segoe UI 9 until a program sets another, `user::IconMetrics`),
/// and set it as the window's: what a list with no font set measures
/// and draws in, and what WM_GETFONT answers.
///
/// Windows (#1123; `scripts/windows-oracle/lv1066.c` round lv1087,
/// `testdata/lv1087v6-windows.txt`): a list as made answers WM_GETFONT
/// with a font of 'Segoe UI' -12, SPI_GETICONTITLELOGFONT's, and
/// measures in it (string 91, rows of 19); so again after WM_SETFONT of
/// 0. After WM_SETFONT of the handle WM_GETFONT gave, GetObject of
/// WM_GETFONT's handle fails and the list measures in the system font
/// (string 115, rows of 20): the list deleted its own font as it took
/// another (`drop_own_font`).
///
/// The system's font is taken when the list is made, at WM_SETFONT of 0
/// and at WM_SETTINGCHANGE (`own_font_follows`), not at a change of
/// view (#1201; lv1066.c rounds lv1125, lv1201 and lv1201b, where G2
/// makes the system's icon title font Arial -20 and tells no window:
/// "G2 Vsmall", "Vsmall G2 F0" and "Vsmall G2 F F0" then measure a font
/// 23 high, "Vsmall G2 Vlist Vsmall" stays 15).
pub(super) fn own_font(ctx: &ApiContext, hwnd: u32) -> u32 {
    let lf = user::icon_title_font(&ctx.shared.borrow().gui);
    let font = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
        window.font = font;
    }
    with_list(ctx, hwnd, |list| list.own_font = font);
    font
}

/// Delete the list's own font, if it has one still: as it takes another
/// font and as it is destroyed.
pub(super) fn drop_own_font(ctx: &ApiContext, hwnd: u32) {
    let font = with_list(ctx, hwnd, |list| core::mem::take(&mut list.own_font));
    if font != 0 {
        ctx.shared.borrow_mut().gdi.objects.remove(&font);
    }
}

/// Whether the list's own font is no longer the system's icon title
/// font: WM_SETTINGCHANGE of the fonts and metrics
/// (`settings_measure_spacing`) then makes it again, in both versions
/// (#1201: "Vsmall G2 T" a font 23 high, and after Ti, Tn and Tx; 15
/// still after Tw, Th, Tc, WM_THEMECHANGED and WM_SYSCOLORCHANGE, and
/// a list with a font set keeps it, "Vsmall F G2 T").
pub(super) fn own_font_follows(ctx: &ApiContext, hwnd: u32) -> bool {
    let own = with_list(ctx, hwnd, |list| list.own_font);
    let shared = ctx.shared.borrow();
    match shared.gdi.objects.get(&own) {
        Some(crate::win32::gdi::GdiObject::Font(font)) => *font != user::icon_title_font(&shared.gui),
        _ => false,
    }
}

/// SystemParametersInfo's action for the icon title font, as
/// WM_SETTINGCHANGE names it.
pub(super) const SPI_SETICONTITLELOGFONT: u32 = 0x0022;

/// Whether the list has the Explorer theme (SetWindowTheme(hwnd,
/// L"Explorer", ...)).
pub(super) fn explorer_themed(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().uxtheme.window_names.get(&hwnd).and_then(|(app, _)| app.as_deref()).is_some_and(|app| app.eq_ignore_ascii_case("Explorer"))
}

/// Item `index`'s parts in the list's view (LVM_GETITEMRECT); None past
/// the items.
pub(super) fn item_rects(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> Option<ItemRects> {
    let view = view_of(ctx, hwnd);
    let font = ListFont::of(ctx, hwnd);
    if view != LVS_REPORT {
        settle_icons(ctx, hwnd);
        let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
        let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
        return widths.get(index).map(|&width| layout.item(index, width));
    }
    let (columns, top, total) = with_list(ctx, hwnd, |list| (list.columns.clone(), list.top, list.items.len()));
    if index >= total {
        return None;
    }
    let label = display_text(ctx, memory, hwnd, index, 0);
    Some(report_layout(ctx, hwnd, &columns).item(index as i32 - top as i32, font.width(&label)))
}

/// [`item_rects`] for LVM_GETITEMRECT's part `code` alone. A report
/// row's bounds, icon and label do not depend on its text, and Windows
/// does not ask the parent for it then (#2306; lv2222.c, an item whose
/// text the parent keeps: one "LVN_GETDISPINFOA item 2 sub 0 mask 1 max
/// 264" for the four parts in version 5, for LVIR_SELECTBOUNDS; none
/// for a subitem's). A row of a list that asks its parent for its items
/// is asked its indent for them (`indent`; [`ask_indent`]).
pub(super) fn item_part(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, code: u32, indent: bool) -> Option<ItemRects> {
    if view_of(ctx, hwnd) != LVS_REPORT {
        return item_rects(ctx, memory, hwnd, index);
    }
    if code == LVIR_SELECTBOUNDS {
        // (The indent first, then the text: lv2325.c "asks", both
        // versions, "item 2 sub 0 mask 10 max -1" and "item 2 sub 0
        // mask 1 max 264".)
        let (total, kept, whole_row) = with_list(ctx, hwnd, |list| (list.items.len(), !list.items.is_virtual(), list.ex_style & LVS_EX_FULLROWSELECT != 0));
        if indent && index < total {
            ask_indent(ctx, memory, hwnd, index);
        }
        // (Under LVS_EX_FULLROWSELECT it is the row, whatever the text:
        // a list that keeps its items does not ask for a text the
        // parent keeps, "kept-fullrow": "-> 1 0 38 200 55" and no
        // LVN_GETDISPINFO.)
        if !(kept && whole_row && index < total) {
            return item_rects(ctx, memory, hwnd, index);
        }
    }
    let (columns, top, total) = with_list(ctx, hwnd, |list| (list.columns.clone(), list.top, list.items.len()));
    if index >= total {
        return None;
    }
    // (Not for the bounds: lv2325.c "asks", LVIR_BOUNDS asks nothing,
    // LVIR_ICON and LVIR_LABEL "mask 10 max -1", #2326.)
    if indent && code != LVIR_BOUNDS {
        ask_indent(ctx, memory, hwnd, index);
    }
    Some(report_layout(ctx, hwnd, &columns).item(index as i32 - top as i32, 0))
}

/// LVM_HITTEST (`subitems` false) and LVM_SUBITEMHITTEST at (x, y): the
/// item there (-1 for none), its subitem and what of it is there
/// (LVHT_*). An item is hit on its checkbox, its image or its label's
/// text (a whole row with LVS_EX_FULLROWSELECT or LVS_OWNERDRAWFIXED); a subitem anywhere in
/// its cell. A miss's subitem is the column at x in the report view (-1
/// past them) and 0 in the others.
///
/// Outside the client (#1260; lv1066.c round lv1260, run 50876277559,
/// in all four views, with and without bars, a header or full-row
/// selection): version 5 answers LVHT_TOLEFT, LVHT_TORIGHT, LVHT_ABOVE
/// and LVHT_BELOW, together in the corners ("-20:-1/48" above and left);
/// version 6 LVHT_NOWHERE ("-20:-1/1"), even where an item's row goes on
/// past the client. Version 5's LVM_SUBITEMHITTEST in the report view
/// left or right of the columns finds nothing there, not a side
/// ("-20:-1/48 -1,-1.-1/1").
///
/// LVM_SUBITEMHITTEST does not stop at the client (#1265; lv1260 and
/// lv1066.c round lv1265, run 50881119493, Server 2025 and 2022 the
/// same): version 6 finds items there by their places in every view
/// (large icons with the bars, client 99 high: "y 570: 0:-1/1
/// 39,39.0/4"), and so does version 5 in a report's columns after the
/// first; there, and in version 6's report and list views, the row is
/// the distance from the first row's top over the row's height
/// truncated toward zero, so a part of a row above the first is the
/// first ("no header", "y -1: 0:-1/1 0,0.0/4"). Version 5 answers rows
/// above that too, as negative items, all but -1 ("far, x 150": "-28:-2.1/4
/// ... -130:-9.1/4", "-12:-1.1/1"). See `subitem_hit` and
/// `list_subitem_hit` for the parts.
pub(super) fn hit_test(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, x: i32, y: i32, subitems: bool) -> (i32, i32, u32) {
    let (width, height) = client_size(ctx, hwnd);
    let view = view_of(ctx, hwnd);
    let report = view == LVS_REPORT;
    let v6 = ctx.shared.borrow().uxtheme.themed;
    let (columns, top, total, ex_style) = with_list(ctx, hwnd, |list| (list.columns.clone(), list.top, list.items.len(), list.ex_style));
    let layout = report.then(|| report_layout(ctx, hwnd, &columns));
    let column = layout.as_ref().map_or(Some(0), |layout| layout.column_at(x));
    let miss = |flags: u32| (-1, column.map_or(-1, |c| c as i32), flags);
    let outside = if x < 0 { LVHT_TOLEFT } else if x >= width { LVHT_TORIGHT } else { 0 } | if y < 0 { LVHT_ABOVE } else if y >= height { LVHT_BELOW } else { 0 };
    let unclipped = subitems && (v6 || report && column.is_some_and(|c| c != 0));
    if outside != 0 && !unclipped {
        let side = v6 || subitems && column.is_none();
        return miss(if side { LVHT_NOWHERE } else { outside });
    }
    let font = ListFont::of(ctx, hwnd);
    let Some(layout) = layout else {
        settle_icons(ctx, hwnd);
        let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
        let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
        if subitems && v6 && view == LVS_LIST {
            return list_subitem_hit(&layout, &widths, x, y).unwrap_or(miss(LVHT_NOWHERE));
        }
        // A list view's item past its label in its cell is found with
        // LVHT_NOWHERE, in both versions (#1277; lv1277, "Item 12" in a
        // column of 205: "43..204:3/1"; lv1219 "Vlist": "69:0/1").
        let found = |rects: ItemRects| rects.hit(x, y).or_else(|| (view == LVS_LIST && rects.bounds.contains(x, y)).then_some(LVHT_NOWHERE));
        return widths.iter().enumerate().find_map(|(i, &w)| found(layout.hit_item(i, w)).map(|flags| (i as i32, 0, flags))).unwrap_or(miss(LVHT_NOWHERE));
    };
    let full_row = full_row(ctx, hwnd);
    // The row at y, under the header too: a list scrolled down finds
    // the rows it hides there, in both versions (lv1260, "report, bars
    // scrolled": "y 0: ... 0:2/4" in version 5, "0:1/4" in version 6).
    let (pitch, first) = (layout.row_height, layout.header + layout.gap - top as i32 * layout.row_height);
    let sub = column.filter(|&c| c != 0);
    // The row is the distance from the first row over the rows' height,
    // truncated toward zero: the row's height above the first row finds
    // it too, for both messages in both versions (#2306, lv2306 "hits":
    // rows of 17 under a header of 19, "2:-1/1 -1.0/1 3:0/2 0.0/2"; of
    // 16, "3:-1/1 4:0/4"; version 6's of 19 under 24, "5:-1/1 6:0/2";
    // scrolled to row 3, "1:1/2 2:2/2").
    let index = ((y - first) / pitch) as i64;
    let found = (0..total as i64).contains(&index) || subitems && !v6 && sub.is_some() && index < -1;
    if !found {
        return miss(LVHT_NOWHERE);
    }
    if let (true, Some(sub)) = (subitems, sub) {
        return (index as i32, sub as i32, subitem_hit(&layout, sub, ex_style, x));
    }
    let index = index as usize;
    let row = index as i32 - top as i32;
    // (A row the parent keeps: its indent, then its text, lv2222.c
    // "ownerdata" "hit 30 25": "mask 10 max -1", "mask 1 max 264".)
    ask_indent(ctx, memory, hwnd, index);
    let rects = layout.item(row, font.width(&display_text(ctx, memory, hwnd, index, 0)));
    // (The parts across, at a row truncated to from above or below it.)
    let y = y.clamp(rects.bounds.top, rects.bounds.bottom - 1);
    let in_row = rects.bounds.contains(x, y) || columns.is_empty() && x < layout.list_width;
    // A whole row's other places (#1249; lv1066.c round lv1249, run
    // 50870483110, two columns of 100, "O O w1"): version 5 finds
    // LVHT_ONITEM there ("0:0/e 2:0/4 43:0/e" to the client's end),
    // version 6 the label to the first column's end and LVHT_ONITEM
    // after it ("0:0/4 100:0/e").
    let rest_of_row = if layout.v6 && x < layout.first_end() { LVHT_ONITEMLABEL } else { LVHT_ONITEM };
    // LVM_SUBITEMHITTEST in version 6 (#1265; lv1260 and lv1265): the
    // first column's item past its parts with LVHT_NOWHERE ("90:-1/1
    // 0,0.0/1"), left of the columns the item, subitem -1, on its label
    // ("-20:-1/1 0,0.-1/4"); version 5 there finds what LVM_HITTEST does
    // ("60:-1/1 -1,-1.0/1").
    let flags = match layout.hit(&rects, x, y) {
        Some(flags) if column.unwrap_or(0) == 0 => Some(flags),
        _ if full_row && in_row => Some(rest_of_row),
        _ if subitems && v6 && column == Some(0) => Some(LVHT_NOWHERE),
        _ if subitems && v6 && column.is_none() && !columns.is_empty() && x < -layout.left => return (index as i32, -1, LVHT_ONITEMLABEL),
        _ => None,
    };
    match flags {
        Some(flags) => (index as i32, column.unwrap_or(0) as i32, flags),
        None => miss(LVHT_NOWHERE),
    }
}

/// How the list's view lays its items out, for the keys and Shift's
/// rectangle (#764): the report view's rows shown and first row; an icon
/// view's grid, items across and rows shown; the list view's items down a
/// column and columns shown.
pub(super) fn grid_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> crate::win32::listselect::Grid {
    use crate::win32::listselect::Grid;
    let view = view_of(ctx, hwnd);
    let (count, top) = with_list(ctx, hwnd, |list| (list.items.len(), list.top));
    if view == LVS_REPORT {
        return Grid { view, count, per_row: 1, per_column: visible_rows(ctx, hwnd), top };
    }
    let font = ListFont::of(ctx, hwnd);
    let widths: Vec<i32> = icon_items(ctx, memory, hwnd).iter().map(|(label, ..)| font.line_width(label)).collect();
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    // (Icons in columns, LVS_ALIGNLEFT, move as a list view's items do.)
    let lines = layout.per_line as usize;
    if layout.down {
        return Grid { view: LVS_LIST, count, per_row: (layout.size.0 / layout.cell.0.max(1)).max(1) as usize, per_column: lines, top: 0 };
    }
    Grid { view, count, per_row: lines, per_column: (layout.size.1 / layout.cell.1.max(1)).max(1) as usize, top: 0 }
}

/// Where an arrow key or a page key `vk` moves the focus from item
/// `focused` by the items' places (#2326): the arrows and the page keys
/// of the icon views (`nearest_towards`, `page_towards`) and the page
/// keys of the list view (`list_page`). The outer None: not such a key
/// or view (or no item focused, or a list whose parent keeps the
/// items): the view's grid decides (`grid_of`).
///
/// An icon view's page is its whole rows in version 5 (196 high: two
/// rows of 75, eleven of 17) and the nearest number of them in version
/// 6 (three rows of 75, ten of 19; lv2325.c "keys": the two heights
/// are all that was measured of the rounding); a list view's the
/// columns its client area shows, a third of the last one at least
/// (`list_page_columns`, #2410). Home and End of the icon views go by
/// the items' places too (`end_towards`, #2410).
pub(super) fn icon_key(ctx: &ApiContext, hwnd: u32, vk: u32, focused: Option<usize>) -> Option<Option<usize>> {
    use crate::win32::listselect::{VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, end_towards, list_page, list_page_columns, nearest_towards, page_towards};
    let from = focused?;
    let view = view_of(ctx, hwnd);
    let (count, kept) = with_list(ctx, hwnd, |list| (list.items.len(), !list.items.is_virtual()));
    let page = matches!(vk, VK_PRIOR | VK_NEXT);
    let ends = matches!(vk, VK_HOME | VK_END);
    let icons = matches!(view, LVS_ICON | LVS_SMALLICON);
    if !kept || from >= count || !(page && view == LVS_LIST || icons && (page || ends || (VK_LEFT..=VK_DOWN).contains(&vk))) {
        return None;
    }
    if icons {
        settle_icons(ctx, hwnd);
    }
    let font = ListFont::of(ctx, hwnd);
    let widths = icon_widths(ctx, hwnd, &font);
    let layout = IconLayout::of(ctx, hwnd, view, &font, &widths);
    let cell = (layout.cell.0.max(1), layout.cell.1.max(1));
    if view == LVS_LIST {
        let columns = list_page_columns(layout.size.0, cell.0);
        return Some(Some(list_page(count, (layout.per_line as usize).max(1), columns, from, vk)));
    }
    let places: Vec<(i32, i32)> = (0..count).map(|index| layout.point(index)).collect();
    // (Home and End by the items' places, the same from every item,
    // #2410.)
    if ends {
        return Some(end_towards(&places, vk, layout.row_apart()));
    }
    if !page {
        return Some(nearest_towards(&places, from, vk));
    }
    let themed = ctx.shared.borrow().uxtheme.themed;
    let rows = if themed { (2 * layout.size.1 + cell.1) / (2 * cell.1) } else { layout.size.1 / cell.1 };
    let page = rows.max(1) * cell.1;
    // (Version 6's page above or under every item is where Home and
    // End go: lv2410.c "keys", large icons with no images, Page Down
    // from item 38 of 45 is item 42, the first of the last row.)
    if themed {
        let to = places[from].1 + if vk == VK_NEXT { page } else { -page };
        if places.iter().all(|place| to > place.1) {
            return Some(end_towards(&places, VK_END, layout.row_apart()));
        }
        if places.iter().all(|place| to < place.1) {
            return Some(end_towards(&places, VK_HOME, layout.row_apart()));
        }
    }
    Some(page_towards(&places, from, vk, page, themed))
}

pub(super) fn visible_rows(ctx: &ApiContext, hwnd: u32) -> usize {
    let (_, height) = client_size(ctx, hwnd);
    ((height - rows_top(ctx, hwnd)) / row_height(ctx, hwnd)).max(1) as usize
}

/// The rows a report's client area shows any pixel of: the whole ones
/// (`visible_rows`) and the one cut by its bottom edge.
pub(super) fn rows_drawn(ctx: &ApiContext, hwnd: u32) -> usize {
    let (_, height) = client_size(ctx, hwnd);
    let row = row_height(ctx, hwnd).max(1);
    ((height - rows_top(ctx, hwnd) + row - 1) / row).max(1) as usize
}

pub(super) fn ensure_visible(ctx: &ApiContext, hwnd: u32, index: usize) {
    if view_of(ctx, hwnd) != LVS_REPORT {
        // (When the bars next follow the list: `sync_list_scroll`.)
        with_list(ctx, hwnd, |list| list.reveal = Some(index));
        return;
    }
    let rows = visible_rows(ctx, hwnd);
    with_list(ctx, hwnd, |list| {
        if index < list.top {
            list.top = index;
        } else if index >= list.top + rows {
            list.top = index + 1 - rows;
        }
    });
}
