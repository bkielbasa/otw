//! The list view's large and small icons (and a list view's cells, laid
//! out the same way): their cells and spacing, an item's parts in them
//! and what a hit test finds.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::listview_cells as cells;
use super::*;

/// An item's parts in an icon view: in its cell `at` (a list view's), at
/// its point `point` (Windows' place of the item in large and small
/// icons: a large icon's image's top left, a small icon's cell's), with
/// its image (of an image list of `image` size, if there is one) and its
/// label: `label` is a large icon's label's box (its width and lines),
/// else its text's width; under the image in large icons, beside it
/// otherwise, `row` a line high.
///
/// Windows' (#918, #927, #976, #977; lvicon927.c, run 50481418143, the
/// system font, whose rows are 16):
/// * Large icons: the icon rectangle is the image and 8 either side (as
///   much as half the spacing `spacing` leaves beside the image, when
///   less: 16 26 of the image at 21 and a spacing of 10), 4 higher than
///   the image; the label's box is in the middle of the image 2 under
///   the icon, a line and a pixel high (lines of 16 when it breaks into
///   more); the item is both (13 0 29 4, 3 6 40 23 of a spacing of 43
///   with no image list; 13 0 61 36, 19 38 56 55 of 75 with images of
///   32).
/// * Small icons: the image at the point, as high as the cell, nothing
///   without an image list; the label its text and 4 right of it (0 0 16
///   17, 16 0 53 17 with images of 16; 0 0 0 16, 0 0 37 16 without).
/// * A list view: the item is its whole cell, the image at its left (as
///   wide as the image list's, nothing without one), the label the rest
///   (bounds 0 0 96 16, icon 0 0 0 16, label 0 0 96 16).
fn icon_item_rects(view: u32, at: crate::win32::gfx::Rect, point: (i32, i32), image: Option<(i32, i32)>, spacing: i32, label: (i32, i32), row: i32) -> ItemRects {
    use crate::win32::gfx::Rect;
    let (iw, ih) = image.unwrap_or((0, 0));
    if view == LVS_ICON {
        let margin = ((spacing - iw) / 2).min(8);
        let icon = Rect::new(point.0 - margin, point.1 - 2, point.0 + iw + margin, point.1 + ih + 2);
        // (Lines of 15 with the system font's rows of 16, and 2; one line
        // that does not wrap, LVS_NOLABELWRAP's, 15: Windows, lv977.c,
        // run 50496805347.)
        let (width, lines) = label;
        let height = if lines == 0 { row - 1 } else { lines * (row - 1) + 2 };
        let label = Rect::sized(point.0 + iw / 2 - width / 2, icon.bottom + 2, width, height);
        let bounds = icon.union(&label);
        return ItemRects { bounds, icon, label, select: bounds, state: None, text: label };
    }
    let text_width = label.0;
    if view == LVS_LIST {
        let icon = Rect::new(at.left, at.top, at.left + iw, at.bottom);
        let label = Rect::new(icon.right, at.top, at.right.max(icon.right), at.bottom);
        // (What is painted behind the text; a hit test finds the label
        // as `list_label_hit` says, #1277. #886's LABELS guests, run
        // 50394543470, measured LVIR_LABEL text and 12 wide in a column
        // fitted to the text: the cell's rest.)
        let text = Rect::new(label.left, label.top, (label.left + text_width + LIST_LABEL_PADDING).min(label.right), label.bottom);
        return ItemRects { bounds: at, icon, label, select: at, state: None, text };
    }
    // (#886, the same run: LVIR_LABEL is its text and 4 wide in small
    // icons.)
    let icon = Rect::new(point.0, point.1, point.0 + iw, point.1 + at.height());
    let label = Rect::new(icon.right, point.1, icon.right + text_width + 4, point.1 + at.height());
    let select = icon.union(&label);
    ItemRects { bounds: select, icon, label, select, state: None, text: label }
}

/// Where item `index` is in an icon view (LVS_ICON, LVS_SMALLICON,
/// LVS_LIST) whose cells are `cell` in size, `per_line` to a line: large
/// and small icons go left to right, then down (`down` false; with
/// LVS_ALIGNLEFT down, then right); a list goes down, then right.
pub(super) fn icon_cell(index: usize, per_line: i32, down: bool, cell: (i32, i32)) -> crate::win32::gfx::Rect {
    let (index, per_line) = (index as i32, per_line.max(1));
    let (column, row) = if down { (index / per_line, index % per_line) } else { (index % per_line, index / per_line) };
    crate::win32::gfx::Rect::sized(column * cell.0, row * cell.1, cell.0, cell.1)
}

/// A spacing LVM_SETICONSPACING set (#918), if it is one: a half of -1
/// is kept and LVM_GETITEMSPACING answers 65535 for it.
///
/// Not followed: Windows then lays the large icons out in cells of 65535
/// that way (lv1066.c round lv1187: "Vicon K" puts items at 32767,2,
/// 32767,65537, ...); OTW's cells stay the images'.
fn set_spacing(kept: Option<i32>) -> Option<i32> {
    kept.filter(|&v| v > 0)
}

/// LVM_GETITEMSPACING's and LVM_SETICONSPACING's answer for `view`'s
/// cells `cell`: MAKELONG(cx, cy), 65535 for a half of the large icons'
/// spacing set to -1, with images or not (Windows, lvicon927.c, run
/// 50481418143: "65535 x 65535" after MAKELPARAM(-1, -1) in a 64-bit
/// version 5 program, "60 x 65535" after 60 x -1; lv1066.c round
/// lv1187, run 50840327198: "Vicon L32 P K" 60 x 65535). A whole -1
/// keeps no half (`LVM_SETICONSPACING`, #1187).
pub(super) fn icon_spacing_answer(ctx: &ApiContext, hwnd: u32, view: u32, cell: (i32, i32)) -> u32 {
    let kept = with_list(ctx, hwnd, |list| list.icon_spacing);
    let way = |kept: Option<i32>, cell: i32| if view == LVS_ICON && kept == Some(-1) { 0xFFFF } else { cell as u32 & 0xFFFF };
    way(kept.0, cell.0) | way(kept.1, cell.1) << 16
}

/// Take the large icons' spacing from the images again (#1084; Windows
/// Server 2022 and 2025, `scripts/windows-oracle/lv1066.c` rounds lv1084
/// and lv1084b, runs 50804595342 and 50804930302). LVM_GETITEMSPACING's
/// large spacing is a number the list keeps, the images and 43, 43 x 43
/// as made, and a line of either icon view's bars is half of it.
/// Version 5 takes it from the large images when LVM_SETIMAGELIST gives
/// some, in any view, and keeps it when they are taken away or the view
/// changes ("L32: small large 75 x 75 ... line 37", "L0: icon large 59
/// x 59"). Version 6 takes it from the large images given only in the
/// large icon view ("L32: small large 43 x 43 ... line 21"), and again
/// at each change of view from the images of the view it comes to, 43
/// with none (`entering`): the large ones in the large icon view, the
/// small ones in the others ("Vicon: icon large 75 x 75", "Vsmall: small
/// large 43 x 43", and "Vlist: list large 75 x 75" with small images of
/// 32). So a version 6 small icon list with images of 16 scrolls a line
/// of 21 where version 5's scrolls 29. Fonts, themes, small images and
/// LVM_ARRANGE change nothing. LVM_SETICONSPACING's -1 after a spacing
/// was set takes the images' again ("LVM_SETICONSPACING -1: ... large 75
/// x 75" in both versions with both lists of 32; not measured: which
/// list version 6 then looks at outside the large icon view, taken here
/// as the view's, as at a change of view).
///
/// Version 6 does not look at the lists then but at sizes it keeps of
/// them (#1125; lv1066.c rounds lv1125 and lv1125b, run 50810622124,
/// `testdata/lv1125v6-windows.txt`): a list's from when it is given,
/// left when it is taken away ("Vsmall S16 S0 T" ends 59 x 59), check
/// boxes' 13 from when they are turned on, and all three the lists' as
/// they are at a change of view ("Vsmall X16 X0 Vlist" 43 x 43). The
/// spacing is the view's images and 43 wide, and the higher of them and
/// the state images and 43 high (`state`: "Vsmall S16 X32 T" 59 x 75,
/// "Vsmall C1 T" 43 x 56, "Vicon L16 X32 T" 59 x 75), taken at a change
/// of view, at LVM_SETICONSPACING's -1 after a set spacing ("Vsmall S16
/// L32 P R" 59 x 59, "Vicon L32 L0 P R" 75 x 75) and at WM_SETTINGCHANGE
/// (`settings_measure_spacing`); large images given in the large icon
/// view set it without the state images ("Vicon X32 L16" 59 x 59).
/// Version 5's changes at none of these but the large images.
///
/// The 43 is SM_CXICONSPACING less SM_CXICON as the system has them at
/// that moment (`take_icon_gap`, #1201): version 6 asks the system each
/// time it takes the spacing, version 5 only at WM_SETTINGCHANGE.
pub(super) fn measure_icon_spacing(ctx: &ApiContext, hwnd: u32, entering: bool, state: bool) {
    let v6 = ctx.shared.borrow().uxtheme.themed;
    let view = view_of(ctx, hwnd);
    if v6 {
        take_icon_gap(ctx, hwnd);
    }
    if !v6 {
        let images = with_list(ctx, hwnd, |list| list.images[0]);
        let size = list_image(ctx, images, -1).0;
        if size.is_some() || entering {
            with_list(ctx, hwnd, |list| list.spaced_by = size);
        }
        return;
    }
    if entering {
        for which in 0..3 {
            note_images(ctx, hwnd, which, true);
        }
    }
    with_list(ctx, hwnd, |list| {
        let (width, height) = list.image_rooms[if view == LVS_ICON { 0 } else { 1 }];
        let height = if state { height.max(list.image_rooms[2].1) } else { height };
        list.spaced_by = Some((width, height)).filter(|&size| size != (0, 0));
    });
}

/// Take what a large icon's cell is wider and higher than its images
/// from the system as it is now (#1201): SM_CXICONSPACING less
/// SM_CXICON, SM_CYICONSPACING less SM_CYICON. Windows Server 2025 and
/// 2022 (`scripts/windows-oracle/lv1066.c` rounds lv1125, lv1201 and
/// lv1201b, runs 50810622124, 50833985995 and 50836355499, the runs
/// with G, which sets the system's icon metrics and tells no window;
/// `testdata/lv1201*-windows.txt`): after SPI_SETICONMETRICS
/// of 90 x 100 a list answers 58 x 68 with no images and 90 x 100 with
/// images of 32, and after 10 x 20, which the system keeps as 32 x 32,
/// 0 x 0 and 32 x 32.
///
/// A list takes it as it is made ("G1 Vicon" 58 x 68, the G before the
/// list), and both versions at WM_SETTINGCHANGE
/// of the fonts and metrics (`settings_measure_spacing`: "Vsmall G1 T"
/// 58 x 68, and the same after Ti, Tn and Tx; not after Tw, Th, Ts or
/// Tc, WM_THEMECHANGED or WM_SYSCOLORCHANGE). Version 6 takes it each
/// time it takes the spacing (`measure_icon_spacing`): at a change of
/// view ("Vicon G1 Vsmall" 58 x 68, "Vsmall G1 Mlist"), large images
/// given in the large icon view ("Vicon L32 G1 L16" 74 x 84) and
/// LVM_SETICONSPACING's -1 after a set spacing ("Vsmall G1 P R" 58 x
/// 68). Version 5 keeps what it took at the last WM_SETTINGCHANGE over
/// all of those ("Vicon G1 Vsmall Vicon" stays 43 x 43, "Vicon L32 G1
/// L16" 59 x 59, and "Vicon G1 T L16 G0 L32" ends 90 x 100 where
/// version 6's ends 75 x 75; "G1 Vicon G0 L32" 90 x 100 and 75 x 75).
/// Small and state images, check boxes, fonts and themes take nothing
/// in either.
///
/// Not followed: a list of large icons with no images while the
/// system's spacing is the icons' size has cells of 0 x 0, and Windows'
/// program ends there with an exception (lv1066.c, `runs1201b`); OTW
/// lays such a list out in cells of a pixel.
pub(super) fn take_icon_gap(ctx: &ApiContext, hwnd: u32) {
    let spacing = user::icon_metrics(&ctx.shared.borrow().gui).spacing;
    // (Large icons' labels are broken again in the room the new spacing
    // leaves, #1309: "Vicon L32 G3 T", a spacing of 32, has "Item 0" on
    // two lines 28 wide, 2 37 30 69, in both versions; "G0 T" one line.)
    let gap = Some((spacing.0 - user::ICON_SIZE, spacing.1 - user::ICON_SIZE));
    with_list(ctx, hwnd, |list| {
        if list.icon_gap != gap {
            list.boxes = None;
        }
        list.icon_gap = gap;
    });
}

/// A large icon's cell: LVM_SETICONSPACING's spacing each way, else the
/// images the spacing was last taken from (`image`) and what the system
/// said then (`gap`).
pub(super) fn large_cell(image: Option<(i32, i32)>, gap: Option<(i32, i32)>, spacing: (Option<i32>, Option<i32>)) -> (i32, i32) {
    let (iw, ih) = image.unwrap_or((0, 0));
    let gap = gap.unwrap_or((ICON_SPACING, ICON_SPACING));
    (set_spacing(spacing.0).unwrap_or(iw + gap.0), set_spacing(spacing.1).unwrap_or(ih + gap.1))
}

/// The list's large icons' cell as it keeps it (`large_cell`).
pub(super) fn large_cell_of(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    with_list(ctx, hwnd, |list| large_cell(list.spaced_by, list.icon_gap, list.icon_spacing))
}

/// Whether WM_SETTINGCHANGE(wparam, lparam) takes version 6's large
/// icons' spacing again (#1125): of nothing named, the icon title font,
/// the non-client metrics or the icon metrics, whatever the list's font
/// ("Vsmall F G1 Ti" 58 x 68); not of the wallpaper, the icon spacings
/// by themselves or a named setting ("ImmersiveColorSet"), nor
/// WM_THEMECHANGED or WM_SYSCOLORCHANGE.
pub(super) fn settings_measure_spacing(wparam: u32, lparam: u32) -> bool {
    const SPI_SETNONCLIENTMETRICS: u32 = 0x002A;
    const SPI_SETICONMETRICS: u32 = 0x002E;
    matches!(wparam, SPI_SETICONTITLELOGFONT | SPI_SETNONCLIENTMETRICS | SPI_SETICONMETRICS) || (wparam == 0 && lparam == 0)
}

/// The cell size of an icon view: a large icon's spacing
/// (`large_cell`, with `ICON_SPACING` for what the system says: a
/// list's own is `large_cell_of`); a list view's column (LVM_SETCOLUMNWIDTH's or the
/// measured `column`, else its image, the widest label and 12,
/// `LIST_COLUMN` and the image at least); a small icon's the same
/// column, else `LIST_COLUMN` and the image (#976: Windows' small icons
/// are 96 apart with no image list, 112 with images of 16, 128 with 32,
/// whatever their labels); the last two a `row` of text high, or the
/// image and a pixel (17 with images of 16).
pub(super) fn icon_cell_size(view: u32, image: Option<(i32, i32)>, widest: i32, row: i32, spacing: (Option<i32>, Option<i32>), column: Option<i32>) -> (i32, i32) {
    let (iw, ih) = image.unwrap_or((0, 0));
    if view == LVS_ICON {
        return large_cell(image, None, spacing);
    }
    let height = if image.is_some() { row.max(ih + 1) } else { row };
    if view == LVS_LIST {
        return (column.unwrap_or(iw + (widest + LIST_LABEL_PADDING).max(LIST_COLUMN)), height);
    }
    debug_assert!(view == LVS_SMALLICON);
    (column.unwrap_or(iw + LIST_COLUMN), height)
}

/// What a small icon's or a list view's cell is wider than
/// `icon_cell_size` has it (#1205), while no column is set or measured:
/// by sixteen of the font's characters as last counted where they are
/// not `LIST_COLUMN` (`base`), and by the state images' room as version
/// 6 last counted it (`state`). A list view's labels make up for the
/// first where they are the wider (`widest`).
pub(super) fn counted_room(view: u32, widest: i32, base: Option<i32>, state: i32) -> i32 {
    let base = base.unwrap_or(LIST_COLUMN);
    let labels = if view == LVS_LIST { widest + LIST_LABEL_PADDING } else { 0 };
    labels.max(base) - labels.max(LIST_COLUMN) + state
}

/// An icon view's items: their labels (asked of the parent when it keeps
/// them), images and states.
pub(super) fn icon_items(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> Vec<(Vec<u16>, i32, u32)> {
    let count = with_list(ctx, hwnd, |list| list.items.len());
    let mut items = Vec::new();
    for index in 0..count {
        let Some(item) = with_list(ctx, hwnd, |list| list.items.get(index)) else { break };
        let label = if item.is_callback(0) { display_text(ctx, memory, hwnd, index, 0) } else { item.texts.first().cloned().unwrap_or_default() };
        items.push((label, item.image, item.state));
    }
    items
}

/// [`icon_items`] as a paint draws them: what the parent keeps of each
/// item, its label and its image, asked in one LVN_GETDISPINFO, in the
/// order the view paints (`backwards`: the last item first), as Windows
/// does (`lvimg1920.c` round 1992: mask 3 for both, 2 for the image, 1 for
/// the label; a virtual list's items both, #1992).
pub(super) fn drawn_icon_items(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, backwards: bool) -> Vec<(Vec<u16>, i32, u32)> {
    let count = with_list(ctx, hwnd, |list| list.items.len());
    let mut items = vec![(Vec::new(), 0, 0); count];
    let order: Vec<usize> = if backwards { (0..count).rev().collect() } else { (0..count).collect() };
    for index in order {
        if with_list(ctx, hwnd, |list| list.items.state(index)).is_none() {
            continue;
        }
        // (With the state's bits the parent keeps, #2356: `drawn_row`.)
        items[index] = drawn_row(ctx, memory, hwnd, index, false);
    }
    items
}

/// How an icon view lays its items out: the cells, the images' size,
/// a label's height, the client's size and the image list it shows.
pub(super) struct IconLayout {
    pub(super) view: u32,
    pub(super) cell: (i32, i32),
    /// Its image list's images (None without one).
    image: Option<(i32, i32)>,
    row: i32,
    pub(super) size: (i32, i32),
    pub(super) list: u32,
    /// Where the items start down: under the header when it is shown
    /// in this view (LVS_EX_HEADERINALLVIEWS, #627).
    pub(super) top: i32,
    /// How far the view is scrolled (#898): the pixels of its items left
    /// of and above its client area.
    pub(super) origin: (i32, i32),
    /// The items of a line, and whether the lines go down (a list view's
    /// columns, LVS_ALIGNLEFT's) or across (the rows of icons): where the
    /// items of a list view go, and large and small icons that have no
    /// place of their own (a virtual list's).
    pub(super) per_line: i32,
    pub(super) down: bool,
    /// Each large or small icon's place (#977), Windows' point of it
    /// (`ListItem::place`); None: its cell by its index.
    pub(super) places: Vec<Option<(i32, i32)>>,
    /// Large icons' labels (#975), and the focused item, whose label
    /// shows all its lines while the list has the focus.
    boxes: Vec<LabelBox>,
    unfolded: Option<usize>,
    /// Version 6's small icons (#1066): whether the list has the Explorer
    /// theme, and its items' bounds' height (`small_icon_rows_v6`).
    v6: Option<(bool, i32)>,
    /// The state images outside large icons (#1219): the size of the
    /// state list's images while the list has one, `state_room`.
    state: Option<(i32, i32)>,
    /// Large icons' state images (#1237, #1245): the size of the state
    /// list's images while the list has one.
    pub(super) large_state: Option<(i32, i32)>,
    /// The state list, and whether it is the check boxes' own.
    pub(super) state_list: u32,
    pub(super) check_boxes: bool,
    pub(super) themed: bool,
    /// A list view (LVS_LIST) of version 6 with the Explorer theme,
    /// whose labels are hit to their cells' ends (`list_label_hit`).
    explorer: bool,
    /// The items that show a state image (an index other than 0):
    /// version 5's small icons have one left of them.
    pub(super) stated: Vec<bool>,
    /// Version 6's small icons start at their points across, not 2
    /// right of them (`retake_small_left`, #1213).
    pub(super) flush: bool,
    /// Version 6's large icons: the state images' height the list keeps
    /// (`note_images`), which its icon rectangles are as high as with
    /// none (#1208); 0 otherwise.
    kept_state: i32,
    /// The tiles of a list in the tile view (#2407), laid out as large
    /// icons in cells of the tile's size (`listview_tile`).
    pub(super) tile: Option<TileLayout>,
}

/// Version 6's small icons (#1066): an item's bounds' height and the
/// rows' pitch for a font whose cells are `text` high (tmHeight) and
/// small images `image` high (0 without a list). A row is the text and
/// 4, or the image and 1; with the Explorer theme (SetWindowTheme
/// "Explorer") the bounds are the image alone when the image and 1 are
/// at least the text and 4, else the text and 4, and the rows a pixel
/// more. Windows Server 2022 and 2025 (`scripts/windows-oracle/
/// lv1066.c`, runs 50547136013 and 50548981909, fonts with cells of 12
/// to 32, images of 0 to 48): Segoe UI 9 (15) with images of 16 rows of
/// 19, bounds 19 high (Explorer: 20 and 19), with images of 32 33 and 33
/// (Explorer 33 and 32), with images of 18 19 and 19 (Explorer 19 and
/// 18); Tahoma 8 (13) with images of 16 17 and 17 (Explorer 17 and 16).
pub(super) fn small_icon_rows_v6(text: i32, image: i32, explorer: bool) -> (i32, i32) {
    let text_room = text + 4;
    match explorer {
        true if image + 1 >= text_room => (image, image + 1),
        true => (text_room, text_room + 1),
        false => (text_room.max(image + 1), text_room.max(image + 1)),
    }
}

/// Version 6's small icons (#1087): the bounds' height and the rows'
/// pitch where the rows were measured with the Explorer theme or without
/// it (`measured`) and the list has it now or not (`explorer`). Windows
/// measures the rows when the list is made, at WM_SETFONT and at the
/// changes `measure_small_rows` names, not when the theme changes; the
/// bounds follow the theme at once, a pixel less than the rows with it.
/// Windows Server 2022 and 2025 (`scripts/windows-oracle/lv1066.c`
/// rounds lv1087, lv1087b and lv1087c, runs 50595958751, 50596318848
/// and 50596489553): a list in its own font (the icon title font,
/// Segoe UI 9, cell 15) made and then given the Explorer theme has rows
/// of 19 and bounds 18 high; WM_SETFONT of that font or of none measures
/// 20 and 19; given the theme after WM_SETFONT and losing it again, rows
/// of 20 and bounds 20.
pub(super) fn small_icon_rows_now(text: i32, image: i32, measured: bool, explorer: bool) -> (i32, i32) {
    let pitch = small_icon_rows_v6(text, image, measured).1;
    (pitch - i32::from(explorer), pitch)
}

/// Measure version 6's small icons' rows again (#1087): with the theme
/// the list has now (`small_icon_rows_now`). Windows does at WM_SETFONT
/// (of any font, or none); LVM_SETIMAGELIST of small images of another
/// height than the last (not of another list of the same height, nor of
/// none) or of another state list (none too); LVS_EX_CHECKBOXES turned
/// on, and WM_THEMECHANGED while they are on; a change of view (the
/// style's or LVM_SETVIEW's); WM_SETTINGCHANGE of the icon title font,
/// the non-client metrics, the icon metrics or nothing named
/// (`settings_measure_spacing`; #1205, round lv1205). Not at
/// WM_THEMECHANGED itself, SetWindowTheme, the normal list, other
/// extended styles, WM_SIZE, items added or arranged,
/// LVM_SETICONSPACING, WM_SYSCOLORCHANGE or WM_SETTINGCHANGE of other
/// settings (runs 50596318848 and 50596489553, lv1087b and lv1087c).
pub(super) fn measure_small_rows(ctx: &ApiContext, hwnd: u32) {
    measure_small_rows_alone(ctx, hwnd);
    measure_small_in_icons(ctx, hwnd);
}

/// `measure_small_rows` without the large icons' answer: small images
/// given do not measure that ("Vicon L32 S16" stays 96 x 16).
pub(super) fn measure_small_rows_alone(ctx: &ApiContext, hwnd: u32) {
    let explorer = explorer_themed(ctx, hwnd);
    with_list(ctx, hwnd, |list| list.small_rows = explorer);
}

/// Measure what LVM_GETITEMSPACING(TRUE) answers while a version 6 list
/// is in large icons (#1187's first point; Windows Server 2025 and
/// 2022, lv1066.c rounds lv1125 and lv1124, runs 50810622124 and
/// 50814177245, `testdata/lv1125v6-windows.txt` and
/// `lv1124v6-windows.txt`). It is not the small icons' cell: as made 96
/// x 16 in the list's own font (cells of 15) whatever small images it
/// is given ("Vicon S32 T", "Vicon S32 F" stay 96 x 16). The height is
/// the font's cell and 1, or the large or state images' height the list
/// keeps and 1 when that is more, measured at a change of view to large
/// icons ("Vsmall S16 L32 Vicon" 112 x 33), WM_SETFONT of any font or
/// none ("Vicon L32 F" 96 x 33, "Vicon L32 L0 F" too: the kept size), a
/// state list given or taken away ("Vicon L32 X16" 33, "Vicon X32 X0"
/// stays 33), LVS_EX_CHECKBOXES turned on ("Vicon L32 C1" 33) and
/// WM_SETTINGCHANGE of the four kinds `settings_measure_spacing` names
/// while the list has its own font ("Vicon L32 Tn" 33, "Vicon F L32 T"
/// 16); not when large or small images are given, at WM_THEMECHANGED,
/// WM_SYSCOLORCHANGE, SetWindowTheme, LVM_SETICONSPACING or check boxes
/// turned off. The width is what the list answered in the view it came
/// from (`note_view`: "Vsmall S16 Vicon" 112 x 16, and still after S0,
/// S32, T and F there), 96 as made. Version 5 answers the small icons'
/// cell in every view ("Vicon S16" 112 x 17 at once).
pub(super) fn measure_small_in_icons(ctx: &ApiContext, hwnd: u32) {
    if !ctx.shared.borrow().uxtheme.themed || view_of(ctx, hwnd) != LVS_ICON {
        return;
    }
    let cell = ListFont::of(ctx, hwnd).text_height();
    with_list(ctx, hwnd, |list| {
        // (As made: sixteen of the characters of the font it was made in,
        // #1225: "G2 Vicon" 144 with Arial -20 the system's.)
        let width = list.small_in_icons.map_or(list.column_base.unwrap_or(LIST_COLUMN), |kept| kept.0);
        let height = cell.max(list.image_rooms[0].1).max(list.image_rooms[2].1) + 1;
        list.small_in_icons = Some((width, height));
    });
}

/// LVM_GETITEMSPACING(TRUE)'s answer of a list in `view`. Version 5
/// answers the small icons' cell in every view. Version 6 answers it in
/// small icons; in large icons a spacing of its own
/// (`measure_small_in_icons`); in list view that view's column and row
/// (#1205: "Vsmall Vlist" 51 x 16, "Vlist S16" 112 x 17, "Vlist X32" 96
/// x 33, and LVM_GETCOLUMNWIDTH the same there); in report view a row
/// of the text and 4 or the images and 1, with no pixel more for the
/// Explorer theme ("Vsmall E T" 96 x 20 and then "Mreport" 96 x 19,
/// "Vreport E S32" 128 x 33), and the width the list answered before it
/// came there (`note_view`). Windows Server 2025 and 2022, lv1066.c
/// rounds lv1124, lv1125b and lv1205.
pub(super) fn small_answer(ctx: &ApiContext, hwnd: u32, view: u32) -> (i32, i32) {
    let font = ListFont::of(ctx, hwnd);
    let small = |font: &ListFont| IconLayout::of(ctx, hwnd, LVS_SMALLICON, font, &[icon_widest(ctx, hwnd, LVS_SMALLICON, font)]).cell;
    if !ctx.shared.borrow().uxtheme.themed {
        return small(&font);
    }
    match view {
        LVS_ICON if tile_on(ctx, hwnd) => tile_small_answer(ctx, hwnd, &font),
        LVS_ICON => with_list(ctx, hwnd, |list| list.small_in_icons.unwrap_or((list.column_base.unwrap_or(LIST_COLUMN), font.text_height() + 1))),
        LVS_LIST => IconLayout::of(ctx, hwnd, LVS_LIST, &font, &[icon_widest(ctx, hwnd, LVS_LIST, &font)]).cell,
        LVS_REPORT => {
            let width = with_list(ctx, hwnd, |list| list.report_width).unwrap_or_else(|| small(&font).0);
            (width, small_icon_rows_v6(font.cell(), row_images(ctx, hwnd).map_or(0, |i| i.1), false).1)
        }
        _ => small(&font),
    }
}

/// When version 6's small icons take where they start across again
/// (`retake_small_left`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Retake {
    /// An item is added: the Explorer theme holds them at their points
    /// as the list has it.
    Added,
    /// A change of view, WM_SETTINGCHANGE, LVM_SETICONSPACING,
    /// LVM_ARRANGE: the Explorer theme only where the rows were measured
    /// with it.
    Again,
    /// The state list is taken away: 2 right again where nothing else
    /// holds them, never back to their points.
    Back,
}

/// Version 6's small icons take where they start across again (#1213):
/// at their points (LVM_GETORIGIN's x 0) while the list has the small
/// images' room, a state list or the Explorer theme (`Retake`), else 2
/// right of them (-2). Windows does as items are added, at a change of
/// view, WM_SETTINGCHANGE of any setting, LVM_SETICONSPACING and
/// LVM_ARRANGE; not as small or state images are given, nor at
/// WM_SETFONT, WM_THEMECHANGED, SetWindowTheme or WM_SYSCOLORCHANGE.
/// Windows Server 2025 (`scripts/windows-oracle/lv1066.c` rounds lv1066,
/// lv1124, lv1125, lv1186, lv1201, lv1205 and lv1219: "Vsmall S16" -2
/// until "T", "P", "A" or "Vlist Vsmall" make it 0; "Vsmall E T" 0, "Vsmall
/// F E T" and "Vsmall E Tw" -2; "Vsmall X16 Vlist Vsmall X0" 0, then -2;
/// a list given the theme and then its items 0).
pub(super) fn retake_small_left(ctx: &ApiContext, hwnd: u32, how: Retake) {
    let explorer = explorer_themed(ctx, hwnd);
    with_list(ctx, hwnd, |list| {
        let themed = explorer && (how == Retake::Added || list.small_rows);
        let flush = list.image_rooms[1] != (0, 0) || list.images[2] != 0 || themed;
        list.small_flush = flush && (list.small_flush || how != Retake::Back);
    });
}

impl IconLayout {
    /// The layout of a view whose labels are `widths` wide in its font.
    ///
    /// A list view's items go down its columns, as many as fit above
    /// its horizontal bar; with LVS_NOSCROLL one item in each column
    /// (bounds 96 0 192 16 for the second of 30). Large and small icons
    /// are each at a place of their own (`place_icons`).
    pub(super) fn of(ctx: &ApiContext, hwnd: u32, view: u32, font: &ListFont, widths: &[i32]) -> Self {
        // (A list in tiles is laid out as large icons in its tiles,
        // #2407.)
        let tile = if view == LVS_ICON { TileLayout::of(ctx, hwnd, font) } else { None };
        Self::laid(ctx, hwnd, view, font, widths, tile)
    }

    /// The large icons' layout whatever the list shows: their spacing
    /// is the same in tiles ("spacing 75 75" with tiles of 260 x 36).
    pub(super) fn of_large(ctx: &ApiContext, hwnd: u32, font: &ListFont) -> Self {
        Self::laid(ctx, hwnd, LVS_ICON, font, &[], None)
    }

    fn laid(ctx: &ApiContext, hwnd: u32, view: u32, font: &ListFont, widths: &[i32], tile: Option<(TileLayout, Option<(i32, i32)>)>) -> Self {
        let tiled = tile.is_some();
        let (lists, scrolled, scrolled_across, spacing, column, places, stated, box_images, flush) = with_list(ctx, hwnd, |list| {
            let places = if matches!(view, LVS_ICON | LVS_SMALLICON) { list.items.kept.iter().map(|item| item.place).collect() } else { Vec::new() };
            let stated = list.items.kept.iter().map(|item| item.state & LVIS_STATEIMAGEMASK != 0).collect();
            (list.images, list.scrolled, list.scrolled_across, list.icon_spacing, list.list_column.or(list.measured_column), places, stated, list.box_images, list.small_flush)
        });
        let themed = ctx.shared.borrow().uxtheme.themed;
        let state = if view == LVS_ICON { None } else { list_image(ctx, lists[2], -1).0 };
        let large_state = if view == LVS_ICON && !tiled { list_image(ctx, lists[2], -1).0 } else { None };
        let (state_list, check_boxes) = (lists[2], lists[2] != 0 && lists[2] == box_images);
        let list = lists[if view == LVS_ICON { 0 } else { 1 }];
        // (Version 6's small icons are the images and `LIST_COLUMN`
        // apart after large icons too, where version 5's take the
        // column measured on leaving them: "Vicon S16 Vsmall" 112 x 19
        // and 67 x 17, lv1124.)
        let column = if view == LVS_SMALLICON && ctx.shared.borrow().uxtheme.themed { with_list(ctx, hwnd, |list| list.list_column) } else { column };
        // (The small images' room stays when their list is taken away,
        // #1124.)
        // (Version 6's large icons keep the large and state images'
        // rooms too, #1208: lv1124 "Vicon L32 L0" at 21,2, bounds 0 0 74
        // 54 with no large images; "Vicon X32 X0" icon 0 0 42 36 with no
        // state list, "Vicon X32 X16" 36 high; lv1201 "Vicon X32 C1 C0"
        // 17.)
        // (Version 5's too, in any view: `kept_large_images`, #1508.)
        let rooms = with_list(ctx, hwnd, |list| list.image_rooms);
        let image = match view {
            LVS_ICON => cells::kept_large_images(list_image(ctx, list, -1).0, rooms[0]),
            _ => small_room(ctx, hwnd),
        };
        let kept_state = if view == LVS_ICON && themed && !tiled { rooms[2].1 } else { 0 };
        // (The rows are as high as the state images too, #1205.)
        let tall = if view == LVS_ICON { None } else { row_images(ctx, hwnd) };
        let v6 = (view == LVS_SMALLICON && ctx.shared.borrow().uxtheme.themed).then(|| {
            let explorer = explorer_themed(ctx, hwnd);
            let measured = with_list(ctx, hwnd, |list| list.small_rows);
            (explorer, small_icon_rows_now(font.cell(), tall.map_or(0, |i| i.1), measured, explorer))
        });
        let row = match v6 {
            Some((_, (_, pitch))) => pitch,
            None if view == LVS_ICON => font.icon_label_row(),
            None => font.row_height(tall),
        };
        let v6 = v6.map(|(explorer, (bounds, _))| (explorer, bounds));
        // (Large icons are as far apart as the images their spacing was
        // last taken from say, #1084.)
        // (A list view's labels count where its column is measured, as
        // they are inserted or at a change of view, not as they are now:
        // `grow_list_column`, #1285.)
        let widest = if view == LVS_LIST { 0 } else { widths.iter().copied().max().unwrap_or(0) };
        let mut cell = if view == LVS_ICON { large_cell_of(ctx, hwnd) } else { icon_cell_size(view, image, widest, row, spacing, column) };
        if view != LVS_ICON && column.is_none() {
            let (base, state) = with_list(ctx, hwnd, |list| (list.column_base, list.state_counted));
            cell.0 += counted_room(view, widest, base, state);
        }
        // (Version 6's large icons with a state list are as much further
        // apart across as their state images and 3, #1245: `state_room`.)
        if let (LVS_ICON, true, Some((state_width, _))) = (view, themed, large_state) {
            cell.0 += state_width + 3;
        }
        // (Tiles: cells of the tile's size, the large images.)
        let (tile, image, cell) = match tile {
            Some((tile, images)) => {
                let size = (tile.size.0.max(1), tile.size.1.max(1));
                (Some(tile), images, size)
            }
            None => (None, image, cell),
        };
        let top = header_height(ctx, hwnd);
        let (width, height) = client_size(ctx, hwnd);
        let style = list_style(ctx, hwnd);
        if view == LVS_LIST {
            // A list view's columns are as high as fit above its horizontal
            // bar, whether the bar is there or not (#898: 4 rows of 16 in a
            // client area 96 high, the fifth item in a second column; run
            // 50468784227).
            let reserved = if style & (user::WS_HSCROLL | LVS_NOSCROLL) == 0 { user::bar_width(ctx, hwnd) } else { 0 };
            let size = (width, height - top - reserved);
            let per_line = if style & LVS_NOSCROLL != 0 { 1 } else { (size.1 / cell.1.max(1)).max(1) };
            return Self { view, cell, image, row, size, list, top, origin: (scrolled * cell.0, 0), per_line, down: true, places, boxes: Vec::new(), unfolded: None, v6, state, large_state: None, state_list, check_boxes, themed, explorer: themed && explorer_themed(ctx, hwnd), stated, flush, kept_state, tile: None };
        }
        let down = style & LVS_ALIGNLEFT != 0;
        let room = columns_room(ctx, hwnd, room_without_bars(ctx, hwnd));
        // (Version 6's large icons arranged in rows beside the bar they
        // bring, as those added are, #1332: `arranged_beside_bar`.)
        let room = arranged_beside_bar(ctx, hwnd, view, room, cell, down, places.len());
        let per_line = slots_per_line(room, cell, down);
        let (boxes, unfolded) = if view == LVS_ICON && !tiled {
            let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd;
            (label_boxes(ctx, hwnd, font), with_list(ctx, hwnd, |list| list.items.next(0, LVIS_FOCUSED)).filter(|_| focused))
        } else {
            (Vec::new(), None)
        };
        Self { view, cell, image, row, size: (width, height - top), list, top, origin: (scrolled_across, scrolled), per_line, down, places, boxes, unfolded, v6, state, large_state, state_list, check_boxes, themed, explorer: false, stated, flush, kept_state, tile }
    }

    /// A large icon's point in its cell `at`: its image's corner, in the
    /// middle of the cell 2 under its top (Windows' LVM_GETITEMPOSITION:
    /// 21,2 for a cell of 43 at 0,0); a small icon's is the cell's
    /// corner.
    pub(super) fn point_in(&self, at: crate::win32::gfx::Rect) -> (i32, i32) {
        if self.tile.is_some() {
            return TileLayout::point_in(at);
        }
        match self.view {
            LVS_ICON => (at.left + (self.spacing().0 - self.image.map_or(0, |i| i.0)) / 2, at.top + 2),
            _ => (at.left, at.top),
        }
    }

    /// Where item `index` goes when arranged into cell `at`: its
    /// `point_in`, but version 5's large icons no further left than
    /// `lead` right of the cell's left while an item shows a state image
    /// (`stated_lead`, #1253, #1271).
    ///
    /// Version 5's small icons with a state image go as far right of the
    /// cell's left as the state images are wide, their bounds from it
    /// (#1333; lv1066.c rounds lv1125, lv1201 and lv1205, runs
    /// 50810622124, 50833985995 and 50827234073: "Vsmall C1 T" at 16,0
    /// 16,17 16,34 with bounds 0 0 53 17, "Vicon L32 C1 Vsmall" 32,0 with
    /// check boxes of 32; "Vsmall X16 T", whose items show none, at 0,0).
    pub(super) fn arranged_point(&self, index: usize, at: crate::win32::gfx::Rect, lead: Option<i32>) -> (i32, i32) {
        let point = self.point_in(at);
        let stated = self.stated.get(index).copied().unwrap_or(false);
        if let (LVS_SMALLICON, false, Some((width, _)), true) = (self.view, self.themed, self.state, stated) {
            return (point.0 + width, point.1);
        }
        match lead {
            Some(lead) => (point.0.max(at.left + lead), point.1),
            None => point,
        }
    }

    /// Item `index`'s point in the items' coordinates (before the view
    /// is scrolled): its place, else its cell's by its index.
    pub(super) fn point(&self, index: usize) -> (i32, i32) {
        match self.places.get(index) {
            Some(Some(place)) => *place,
            _ => self.point_in(icon_cell(index, self.per_line, self.down, self.cell)),
        }
    }

    /// Item `index`'s cell in the items' coordinates.
    fn content_cell(&self, index: usize) -> crate::win32::gfx::Rect {
        if self.view == LVS_LIST {
            return icon_cell(index, self.per_line, self.down, self.cell);
        }
        let (x, y) = self.point(index);
        if let Some(tile) = &self.tile {
            return tile.cell_at((x, y));
        }
        if self.view == LVS_ICON {
            return crate::win32::gfx::Rect::sized(x - (self.spacing().0 - self.image.map_or(0, |i| i.0)) / 2, y - 2, self.cell.0, self.cell.1);
        }
        crate::win32::gfx::Rect::sized(x, y, self.cell.0, self.cell.1)
    }

    /// Item `index`'s cell where the view is scrolled to.
    pub(super) fn cell_of(&self, index: usize) -> crate::win32::gfx::Rect {
        self.content_cell(index).offset(-self.origin.0, self.top - self.origin.1)
    }

    /// How far apart down two items are of one row for Home and End
    /// (`end_towards`, #2410): the large icons' images' height (0 with
    /// no image list), a small icon's row.
    pub(super) fn row_apart(&self) -> i32 {
        match self.view {
            // (Tiles: a tile's height, not measured apart.)
            LVS_ICON if self.tile.is_some() => self.cell.1,
            LVS_ICON => self.image.map_or(0, |image| image.1),
            _ => self.cell.1,
        }
    }

    /// The columns `count` items of a list view take.
    pub(super) fn columns(&self, count: usize) -> i32 {
        (count as i32 + self.per_line - 1) / self.per_line
    }

    /// Item `index`'s label `text_width` wide: a large icon's box, its
    /// width and lines (`label_box`; 0 lines: one that stays on one
    /// line), else its text's width.
    fn label(&self, index: usize, text_width: i32) -> (i32, i32) {
        if self.view != LVS_ICON {
            return (text_width, 1);
        }
        if text_width == 0 {
            return (empty_icon_label(self.spacing().0), 1);
        }
        match self.boxes.get(index) {
            Some(label) => (label.width, if self.unfolded == Some(index) { label.lines } else { label.folded }),
            None => ((text_width + 4).min(self.spacing().0.max(1)), 1),
        }
    }

    /// The lines item `index`'s label `text` is drawn on: a large icon's
    /// as it breaks (`label_box`; when not focused 2 at most, the last
    /// cut with "...", or the one line of words that do not break).
    pub(super) fn label_lines(&self, index: usize, text: &[u16], font: &ListFont) -> Vec<Vec<u16>> {
        let Some(label) = self.boxes.get(index).filter(|label| self.view == LVS_ICON && label.lines > 1) else { return vec![text.to_vec()] };
        let room = label.width - 4;
        let width = |piece: &[u16]| if piece.is_empty() { 0 } else { font.line_width(piece) };
        if self.unfolded == Some(index) {
            return piece_lines(&width, text, room);
        }
        let mut lines = word_lines(&width, text, room);
        if lines.len() > label.folded as usize {
            let rest = lines.split_off(label.folded.max(1) as usize - 1).join(&u16::from(b' '));
            lines.push(font.fit(&rest, room));
        }
        lines
    }

    /// Item `index`'s parts, its label `text_width` wide, with its point
    /// at `point` (the items' coordinates).
    pub(super) fn item_at(&self, index: usize, point: (i32, i32), text_width: i32) -> ItemRects {
        if let Some(tile) = &self.tile {
            return tile.item_at(index, point, self.image);
        }
        let at =if self.view == LVS_LIST { icon_cell(index, self.per_line, self.down, self.cell) } else { crate::win32::gfx::Rect::sized(point.0, point.1, self.cell.0, self.cell.1) };
        let rects = icon_item_rects(self.view, at, point, self.image, self.spacing().0, self.label(index, text_width), self.row);
        let rects = self.with_state(index, at, rects);
        let Some((explorer, height)) = self.v6 else { return rects };
        // Version 6's small icons (#1066; lv1066.c, run 50547136013): the
        // bounds 2 under the point, `small_icon_rows_v6` high; with the
        // Explorer theme the image's rectangle is 4 wider (20 for images
        // of 16, 4 with none), the label after it; all 2 right of the
        // point where the list last took its place across with nothing
        // that holds it there (`retake_small_left`, #1213). "One" in
        // Segoe UI 9 with images of 16: bounds 0 2 42 21 (Explorer 0 2
        // 46 21), icon 0 2 16 21 (0 2 20 21); without images 2 2 28 21
        // (0 2 30 21, the theme given before the items).
        use crate::win32::gfx::Rect;
        let top = point.1 + 2;
        let iw = self.image.map_or(0, |i| i.0);
        let x = point.0 + if self.flush { 0 } else { 2 };
        // (#1219: the state images and 3 at the icon rectangle's left,
        // after the Explorer theme's 4, `state_room`.)
        let room = self.state_room();
        let icon = Rect::new(x, top, x + room + iw + if explorer { 4 } else { 0 }, top + height);
        let label = Rect::new(icon.right, top, icon.right + rects.label.width(), top + height);
        let bounds = icon.union(&label);
        // (Hit only as high as the state images, in the middle: above and
        // under them the image is, from the rectangle's left; #1237,
        // lv1237b: "Vsmall C1" the state image 5..18 down of 2..21, the
        // image above and under it.)
        let state = self.state.map(|(_, high)| {
            let from = top + (height - high).max(0) / 2;
            Rect::new(x, from, x + room, from + high.min(height))
        });
        ItemRects { bounds, icon, label, select: bounds, state, text: label }
    }

    /// What the state images take before an item's image (#1219): their
    /// width while the list has a state list (the program's or the check
    /// boxes'), and 3 in version 6; 0 without one.
    ///
    /// Windows Server 2025 and 2022 (`scripts/windows-oracle/lv1066.c`
    /// rounds lv1205 and lv1219, runs 50827234073 and 50844082241,
    /// `testdata/lv1205*-windows.txt` and `lv1219*-windows.txt`): version
    /// 6's small icons' icon rectangle is the state images, 3 and the
    /// small images' room ("Vsmall X16" 2 2 21 21, "Vsmall S16 X16" 2 2
    /// 37 21, "Vsmall S16 C1" 2 2 34 21 with check boxes of 13, "Vsmall
    /// E S16 X16" 2 2 41 21 with the Explorer theme's 4), the label after
    /// it, whatever the items' state image index ("I0" the same); a list
    /// view's items are as far right in their cells ("Vlist S16 X16"
    /// icon 19 0 35 17 in a cell 0 0 112 17 and LVM_GETITEMPOSITION
    /// 19,0; version 5 16 0 32 17 and 16,0). No state list, none ("Vsmall
    /// C1 X0" 2 2 2 21).
    ///
    /// Version 6's large icons take it before their image too (#1245;
    /// `lv1066.c` round lv1245, run 50863640659): the state images and 3
    /// ("Vicon L32 C1" 16 with check boxes of 13, "Vicon L32 X48 I1" 51),
    /// whatever the item's index; version 5's none (`with_state`).
    fn state_room(&self) -> i32 {
        match (self.view, self.large_state) {
            (LVS_ICON, Some((width, _))) if self.themed => width + 3,
            (LVS_ICON, _) => 0,
            _ => self.state.map_or(0, |(width, _)| width + if self.themed { 3 } else { 0 }),
        }
    }

    /// The spacing of the items' cells, LVM_GETITEMSPACING's: their
    /// cells without version 6's large icons' `state_room` (#1245:
    /// "Vicon C1" 43 x 43 where the items are 59 apart across).
    pub(super) fn spacing(&self) -> (i32, i32) {
        (self.cell.0 - if self.view == LVS_ICON { self.state_room() } else { 0 }, self.cell.1)
    }

    /// Item `index`'s state image in a list view or version 5's small
    /// icons (#1219; lv1219, run 50844082241). A list view's items take
    /// the state images' room at their cells' left (`state_room`), where
    /// the image is drawn and hit (LVHT_ONITEMSTATEICON from the cell's
    /// left, whatever the item's index: "Vlist X16" 0..16), and their
    /// selection starts at their image ("Vlist S16 X16" select 16 0 112
    /// 17 in version 5, 19 0 112 17 in version 6). Version 5's small
    /// icons stay where they are with the state image left of their
    /// point, in their bounds but not their selection, and only while
    /// the item has a state image ("Vsmall X16 I1" bounds -16 0 37 17,
    /// select 0 0 37 17; "I0" 0 0 37 17; "Vsmall C1" -16 with check boxes
    /// of 16, "Vsmall L32 C1" -32 with check boxes of 32).
    ///
    /// Version 5's large icons (#1237; lv1066.c round lv1237b, run
    /// 50851880483, LVM_HITTEST row by row) hit the state image left of
    /// the image, their bottoms level, whatever the item's index: "Vicon
    /// L32 X16 I1" 5..21 across and 18..34 down of an image at 21,2 of 32,
    /// "Vicon C1" 5..21 and -14..2 with no images (the image's point 21,2),
    /// "Vicon L32 X48" -27..21 and -14..34. While the item has a state
    /// image its bounds reach as far left of the icon's or the label's
    /// left as the state images are wide, their top where it was (#1253;
    /// lv1245, run 50863640659, `testdata/lv1245-windows.txt`: "Vicon L32
    /// C1" -19 0 61 55 of an icon 13 0 61 36, "Vicon L32 X48 I1" -35,
    /// "Vicon C1" -13 of a label 3 6 40 23, "Vicon L32 C1 n" -30 of a
    /// label 2 38 72 70; "I0" and "C0" 13).
    ///
    /// Version 6's large icons with a state list (#1245; `lv1066.c`
    /// round lv1245, run 50863640659, Server 2025 and 2022 the same but
    /// for the theme's boxes' ink; `testdata/lv1245v6-windows.txt`) are
    /// laid out otherwise, whatever the item's index: the state image at
    /// the item's point (LVM_GETITEMPOSITION, where the image would be
    /// without it), in the middle of the image's height or from its top
    /// when taller, the image after it and 3 (`state_room`); the icon
    /// rectangle from the cell's left to the image's right and as much
    /// again, as high as the image or the state image and 4; the label 1
    /// under it, in its middle ("Vicon L32 C1": the state image 21 11 34
    /// 24, the image at 37,2, icon 0 0 90 36, label 26 37 63 54; "Vicon
    /// L32 X48 I1" 21 2 69 50, 72,2, 0 0 125 52, 44 53 81 70; "Vicon L32
    /// C1 P" of a spacing of 60 x 40 14 11 27 24, 30,2, 0 0 76 36).
    ///
    /// Version 6's large icons without a state list are laid out the same
    /// way, with no state image (#1208; `lv1066.c` rounds lv1085, lv1125,
    /// lv1201, lv1205, lv1245 and lv1273, `testdata/lv1085v6-windows.txt`,
    /// `lv1124v6`, `lv1201v6`, `lv1205v6`, `lv1273v6`): the icon rectangle
    /// the image and as much of the spacing as is left either side of it
    /// (`(spacing - image) / 2` each, so an odd spacing's cell less a
    /// pixel), 4 higher than the image; the label 1 under it, in its
    /// middle (`v6_label_left`, #1353); the bounds and the select bounds
    /// both ("Vicon" of 43 with no images at 21,2: bounds 0 0 42 22,
    /// icon 0 0 42 4, label 2 5 39 22; "Vicon L32" of 75: 0 0 74 54, 0 0
    /// 74 36, 18 37 55 54; "Vicon L32 P" of 60: 0 0 60 54 at 14,2;
    /// "Vicon L16" of 59: 0 0 58 38; "Vicon L32 t4", a label of two lines
    /// 70 wide: 2 37 72 69; "Vicon t4" wider than the icon, 43: label 0 5
    /// 43 37). Version 5's are
    /// `icon_item_rects`' (13 0 61 55 of 75).
    fn with_state(&self, index: usize, at: crate::win32::gfx::Rect, rects: ItemRects) -> ItemRects {
        use crate::win32::gfx::Rect;
        if let (LVS_ICON, true) = (self.view, self.themed) {
            let (iw, ih) = self.image.unwrap_or((0, 0));
            let beside = (self.spacing().0 - iw) / 2;
            let top = at.top - 2;
            let high = self.large_state.map_or(0, |(_, height)| height).max(self.kept_state);
            let icon = Rect::new(at.left - beside, top, at.left + beside + iw + self.state_room(), top + ih.max(high) + 4);
            let (label_width, label_height) = (rects.label.width(), rects.label.height());
            let label = Rect::sized(icon.left + (icon.width() - label_width).div_euclid(2), icon.bottom + 1, label_width, label_height);
            let bounds = icon.union(&label);
            let state = self.large_state.map(|(width, height)| Rect::sized(at.left, at.top + (ih - height).max(0) / 2, width, height));
            return ItemRects { bounds, icon, label, select: bounds, state, text: label };
        }
        if let (LVS_ICON, Some((width, height))) = (self.view, self.large_state) {
            let iw = self.image.map_or(0, |i| i.0);
            let (left, bottom) = (rects.icon.left + (rects.icon.width() - iw) / 2, rects.icon.bottom - 2);
            // (#1253: the bounds reach the state images' width further
            // left, from the icon's or the label's left, while the item
            // has a state image; their top and the rest stay.)
            let bounds = if self.stated.get(index).copied().unwrap_or(false) { Rect::new(rects.bounds.left - width, rects.bounds.top, rects.bounds.right, rects.bounds.bottom) } else { rects.bounds };
            return ItemRects { bounds, state: Some(Rect::new(left - width, bottom - height, left, bottom)), ..rects };
        }
        let Some((width, _)) = self.state else { return rects };
        match self.view {
            LVS_LIST => {
                let room = self.state_room();
                let icon = rects.icon.offset(room, 0);
                let label = Rect::new(icon.right, at.top, at.right.max(icon.right), at.bottom);
                let text = Rect::new(label.left, label.top, (label.left + rects.text.width()).min(label.right), label.bottom);
                let state = Some(Rect::new(at.left, at.top, at.left + width, at.bottom));
                // (The select bounds from the image, but from the cell's
                // left under version 6's Explorer theme: #1277, lv1277
                // "Explorer, state images" select 0 0 224 17 where the
                // icon is 19 0 19 17.)
                let select = if self.explorer { at } else { Rect::new(icon.left, at.top, at.right, at.bottom) };
                ItemRects { bounds: at, icon, label, select, state, text }
            }
            LVS_SMALLICON if !self.themed && self.stated.get(index).copied().unwrap_or(false) => {
                let state = Rect::new(rects.icon.left - width, rects.icon.top, rects.icon.left, rects.icon.bottom);
                ItemRects { bounds: rects.bounds.union(&state), state: Some(state), ..rects }
            }
            _ => rects,
        }
    }

    /// Where item `index`'s state image is drawn, and its index in the
    /// state list (#1219): at the state images' left, in version 6's
    /// small icons after the Explorer theme's 4 ("Vsmall E S16 X16 I1"
    /// drawn at 6 and the small image at 25, of an icon rectangle 2 2 41
    /// 21); nothing for state image index 0.
    pub(super) fn state_image_at(&self, rects: &ItemRects, state: u32) -> Option<(i32, i32, i32)> {
        let index = ((state & LVIS_STATEIMAGEMASK) >> 12) as i32;
        if index == 0 {
            return None;
        }
        // (Large icons: where it is hit, #1237 and #1245; version 5's
        // with no large images from the image's top, where it is hit
        // above it, #1253: lv1245 "Vicon S16 X16 I1" ink at 5..21 from 2
        // down to the label, hit from -14 to 2.)
        if let (LVS_ICON, Some(at)) = (self.view, rects.state) {
            let top = if self.themed || self.image.is_some() { at.top } else { rects.icon.top + 2 };
            return Some((at.left, top, index - 1));
        }
        let (at, (_, height)) = (rects.state?, self.state?);
        let x = at.left + if matches!(self.v6, Some((true, _))) { 4 } else { 0 };
        Some((x, rects.icon.top + (rects.icon.height() - height).max(0) / 2, index - 1))
    }

    /// The room item `index` at `point` takes among the cells, for where
    /// the others go: its bounds, in version 6's small icons where they
    /// would be without the 2 under the point (#1066; lv1066.c, run
    /// 50547136013: rows of 19 whose bounds are 19 high from 2, one item
    /// to a row).
    pub(super) fn place_bounds(&self, index: usize, point: (i32, i32), text_width: i32) -> crate::win32::gfx::Rect {
        // (Not version 5's state image left of a small icon, #1219: the
        // items stay where they are, lv1219 "Vsmall C1" at 0,0 0,16.)
        let bounds = self.item_at(index, point, text_width).select;
        if self.v6.is_some() { bounds.offset(0, -2) } else { bounds }
    }

    /// What a hit test finds item `index` by: its parts, but in version
    /// 6's small icons with the Explorer theme the image and label as
    /// without it, and down to the next row (#1066; lv1066.c, run
    /// 50547136013: Segoe UI 9, images of 16, the image 0..16 and the
    /// label 16..42 across, 2..22 down where the bounds are 0 2 46 21).
    /// The state images are hit before them (#1219, lv1219, run
    /// 50844082241: "Vsmall E S16 X16" 2..21 the state image, 21..37 the
    /// image, 37..74 the label, as without the theme); version 6's list
    /// view hits its items' images and labels 3 left of their rectangles,
    /// right after the state images ("Vlist S16 X16": the state image
    /// 0..16, the image 16..32, the label 32..69, where the icon
    /// rectangle is 19 0 35 17).
    /// A list view's labels are hit as `list_label_hit` says.
    pub(super) fn hit_item(&self, index: usize, text_width: i32) -> ItemRects {
        use crate::win32::gfx::Rect;
        let rects = self.item(index, text_width);
        // (A tile: its icon rectangle and its lines of text, #2407.)
        if self.tile.is_some() {
            return rects;
        }
        // (Version 6's large icons with a state list, #1245, lv1245: the
        // image 8 either side of it, as when without, down to the label;
        // the label as far right of its rectangle as half the
        // `state_room`: "Vicon L32 C1" the image
        // 29..77 on rows 0..36, the label 34..71 where its rectangle is
        // 26 37 63 54; "Vicon L32 X16 I1" 32..80 and 37..74 of 28 37 65 54.)
        if let (LVS_ICON, true, Some(state)) = (self.view, self.themed, rects.state.filter(|_| self.large_state.is_some())) {
            let iw = self.image.map_or(0, |i| i.0);
            let beside = ((self.spacing().0 - iw) / 2).min(8);
            let room = self.state_room();
            let image = state.left + room;
            let icon = Rect::new(image - beside, rects.icon.top, image + iw + beside, rects.label.top.max(rects.icon.bottom));
            return ItemRects { icon, text: rects.label.offset(room / 2, 0), ..rects };
        }
        // (Large icons' image down to their label, 2 under the icon
        // rectangle: #1237, lv1237b, "Vicon L32 C1" the image 13..61 on
        // rows 34..37 of an icon rectangle 13 0 61 36, the label from 38.)
        // Version 6's are hit only so far either side of the image, as
        // version 5's, not across the whole icon rectangle (#1208; lv1273
        // "Vicon L32": "hits at y 27: -20:-1/1 13:0/2 61:-1/1" of an icon
        // rectangle 0 0 74 36).
        if self.view == LVS_ICON {
            let (left, right) = match self.themed {
                true => {
                    let iw = self.image.map_or(0, |i| i.0);
                    let beside = ((self.spacing().0 - iw) / 2).min(8);
                    let image = rects.icon.left + (rects.icon.width() - iw) / 2;
                    (image - beside, image + iw + beside)
                }
                false => (rects.icon.left, rects.icon.right),
            };
            let icon = Rect::new(left, rects.icon.top, right, rects.label.top.max(rects.icon.bottom));
            return ItemRects { icon, ..rects };
        }
        if self.view == LVS_LIST {
            let shift = if self.themed && self.state.is_some() { -3 } else { 0 };
            let text = list_label_hit(rects.text.offset(shift, 0), rects.label.right, text_width, self.explorer);
            return ItemRects { icon: rects.icon.offset(shift, 0), text, ..rects };
        }
        let Some((true, _)) = self.v6 else { return rects };
        let iw = self.image.map_or(0, |i| i.0);
        let (top, bottom) = (rects.bounds.top, rects.bounds.top + self.cell.1);
        // (The image from the rectangle's left, where the state image is
        // not: #1237, lv1237b "Vsmall E S16 C1" 2..34 above and under it.)
        let left = rects.icon.left + self.state_room();
        let icon = Rect::new(rects.icon.left, top, left + iw, bottom);
        let text = Rect::new(left + iw, top, left + iw + rects.label.width(), bottom);
        ItemRects { icon, text, ..rects }
    }

    /// Item `index`'s parts in the items' coordinates.
    pub(super) fn content_item(&self, index: usize, text_width: i32) -> ItemRects {
        self.item_at(index, self.point(index), text_width)
    }

    /// Where large or small icons whose labels are `widths` wide reach,
    /// in the items' coordinates: the left and top of the bounds furthest
    /// left and up, and 2 pixels past the right of the item furthest
    /// right and the bottom of the lowest (Windows: 30 small icons 16
    /// high, one to a row, give a vertical range of 0 to 481, run
    /// 50468784227; 12 large icons three to a row of 43, the last's label
    /// 43 wide, a view rectangle of 131 by 154, run 50481418143). None
    /// for no items.
    ///
    /// Version 6's small icons reach 4 past them (#1066; lv1066.c, run
    /// 50547136013: 8 items in rows of 19, the last's bounds ending at
    /// 154, LVM_GETVIEWRECT 0 0 55 158 and SB_VERT 0..157).
    pub(super) fn extent(&self, widths: &[i32]) -> Option<(i32, i32, i32, i32)> {
        let past = if self.v6.is_some() { 4 } else { 2 };
        let mut extent: Option<(i32, i32, i32, i32)> = None;
        for (index, &width) in widths.iter().enumerate() {
            // (Without version 5's state image left of a small icon,
            // #1219: its bar stays, lv1219 "Vsmall C1" SB_VERT 0..481.)
            let b = self.content_item(index, width).select;
            extent = Some(match extent {
                None => (b.left, b.top, b.right + past, b.bottom + past),
                Some(e) => (e.0.min(b.left), e.1.min(b.top), e.2.max(b.right + past), e.3.max(b.bottom + past)),
            });
        }
        extent
    }

    /// Version 6's view rectangle of large or small icons whose labels
    /// are `widths` wide, in the items' coordinates (#1085; lv1066.c's
    /// round lv1085, run 50818262551): large icons' icon rectangles and
    /// their labels 2 past them each way (six in two columns of 75, bounds
    /// 0 0 149 204: 0 0 149 206; #1312, round lv1312, run 51009484825:
    /// labels 43 wide reach 2 past the bounds' left and right, 40 items in
    /// three columns of 43, bounds 0 0 128 581, -2 0 130 583); small icons
    /// from their points to 4 past their bounds (bounds 0 2 53 116: 0 0 57
    /// 120; with no images, 2 right of the points, 2 2 39 154: 0 0 43 158).
    /// None for no items.
    pub(super) fn view_v6(&self, widths: &[i32]) -> Option<(i32, i32, i32, i32)> {
        self.view_v6_seen(widths, self.origin.0)
    }

    /// `view_v6` with large icons' labels where the client saw them at
    /// the origin `seen` across (#1332: `kept_view_v6`).
    pub(super) fn view_v6_seen(&self, widths: &[i32], seen: i32) -> Option<(i32, i32, i32, i32)> {
        let mut view: Option<(i32, i32, i32, i32)> = None;
        for (index, &width) in widths.iter().enumerate() {
            // (Its labels where the client sees them now, #1353.)
            let rects = if self.view == LVS_ICON && self.themed && self.tile.is_none() { v6_label_seen(self.content_item(index, width), -seen) } else { self.content_item(index, width) };
            let b = rects.bounds;
            let r = if self.tile.is_some() {
                // (Tiles, #2407: from 2 above the places to 4 past the
                // bounds, "view 2 -1 262 435" of twelve tiles of 260 x
                // 36 in a column from 2,1, the last's bounds 2 397 258
                // 431.)
                (b.left, self.point(index).1 - 2, b.right + 4, b.bottom + 4)
            } else if self.view == LVS_ICON {
                let (icon, label) = (rects.icon, rects.label);
                (icon.left.min(label.left - 2), b.top, icon.right.max(label.right + 2), b.bottom + 2)
            } else {
                // (With images, from the bounds' left, 2 right of the
                // point too: `small_view_left`, #1358.)
                let point = self.point(index);
                (small_view_left(self.image.is_some(), point.0, b.left), point.1, b.right + 4, b.bottom + 4)
            };
            view = Some(view.map_or(r, |v| (v.0.min(r.0), v.1.min(r.1), v.2.max(r.2), v.3.max(r.3))));
        }
        view
    }

    /// The origin across the layout was taken at.
    pub(super) fn origin_x(&self) -> i32 {
        self.origin.0
    }

    /// Whether these are version 6's small icons.
    pub(super) fn small_v6(&self) -> bool {
        self.v6.is_some()
    }

    /// Item `index`'s parts, its label `text_width` wide.
    pub(super) fn item(&self, index: usize, text_width: i32) -> ItemRects {
        let rects = self.content_item(index, text_width);
        let (dx, dy) = (-self.origin.0, self.top - self.origin.1);
        let rects = if self.view == LVS_ICON && self.themed && self.tile.is_none() { v6_label_seen(rects, dx) } else { rects };
        ItemRects {
            bounds: rects.bounds.offset(dx, dy),
            icon: rects.icon.offset(dx, dy),
            label: rects.label.offset(dx, dy),
            select: rects.select.offset(dx, dy),
            state: rects.state.map(|s| s.offset(dx, dy)),
            text: rects.text.offset(dx, dy),
        }
    }

    /// Where item `index`'s image is drawn: inside its icon rectangle
    /// (large icons: at the item's point, 2 under the rectangle's top;
    /// version 6's small icons at its right, after the Explorer theme's 4
    /// and the state images, #1219: "Vsmall E S16" drawn at 6 of an icon
    /// rectangle 2 2 22 21, "Vsmall S16 X16" at 21 of 2 2 37 21; lv1219,
    /// run 50844082241).
    pub(super) fn image_at(&self, rects: &ItemRects) -> (i32, i32) {
        if self.tile.is_some() {
            return TileLayout::image_at(rects, self.image);
        }
        let iw = self.image.map_or(0, |i| i.0);
        // (Version 6's large icons with a state list: after the state
        // image and 3, at the icon rectangle's top and 2, however tall the
        // state images; #1245, lv1245 "Vicon L32 X48 I1" ink at 72..103
        // from 2 down.)
        if let (LVS_ICON, true, Some(state)) = (self.view, self.themed, rects.state.filter(|_| self.large_state.is_some())) {
            return (state.left + self.state_room(), rects.icon.top + 2);
        }
        if self.view == LVS_ICON {
            (rects.icon.left + (rects.icon.width() - iw) / 2, rects.icon.top + 2)
        } else {
            let left = if self.v6.is_some() { rects.icon.right - iw } else { rects.icon.left };
            // (Version 5's small icons at the icon rectangle's top in a
            // row the font makes taller, #1319: lv1298 "Vsmall o1 Fa p",
            // an image of 16 in 0 0 16 24, its first row at 0.)
            if self.view == LVS_SMALLICON && self.v6.is_none() {
                return (left, rects.icon.top);
            }
            (left, rects.icon.top + (rects.icon.height() - self.image.map_or(0, |i| i.1)).max(0) / 2)
        }
    }

    /// A tile's highlight, the rectangle of its lines of text and the
    /// lines as they are drawn (`TileLayout`); None outside tiles.
    pub(super) fn tile_highlight(&self, index: usize, rects: &ItemRects) -> Option<crate::win32::gfx::Rect> {
        self.tile.as_ref().map(|tile| tile.highlight(index, rects, self.image))
    }

    pub(super) fn tile_block(&self, index: usize, rects: &ItemRects) -> Option<crate::win32::gfx::Rect> {
        self.tile.as_ref().map(|tile| tile.block_rect(index, rects))
    }

    pub(super) fn tile_texts(&self, index: usize, rects: &ItemRects, colour: u32, grey: u32) -> Option<Vec<ListText>> {
        self.tile.as_ref().map(|tile| tile.texts(index, rects, colour, grey))
    }

    /// Whether the state list is the check boxes' own (drawn as check
    /// boxes, not as the list's images): version 5's are drawn 2 into
    /// their images ("Vlist C1" ink at 2..14 of 0..16), version 6's at
    /// their left (1..11 of 0..13, the theme's box; lv1219).
    pub(super) fn check_box_left(&self, x: i32) -> Option<i32> {
        self.check_boxes.then_some(x + if self.themed { 0 } else { 2 })
    }

    /// Where the check box of a state image drawn at `x`, `y` goes: 13
    /// square at `check_box_left`, in the middle of the icon rectangle's
    /// height; version 5's large icons' 2 into the image and as big as it
    /// less 3 (#1253; lv1245, run 50863640659: "Vicon L32 C1" ink at
    /// -9..20 and 4..33 of check boxes of 32 drawn at -11,2, "Vicon L16
    /// C1" 7..20 and 4..17 of 16 at 5,2).
    pub(super) fn check_box_at(&self, rects: &ItemRects, x: i32, y: i32) -> Option<crate::win32::gfx::Rect> {
        use crate::win32::gfx::Rect;
        let left = self.check_box_left(x)?;
        if let (LVS_ICON, false, Some((width, height))) = (self.view, self.themed, self.large_state) {
            return Some(Rect::new(left, y + 2, x + width - 1, y + height - 1));
        }
        Some(Rect::sized(left, rects.icon.top + (rects.icon.height() - 13).max(0) / 2, 13, 13))
    }
}

/// The list's client area as it would be without its scroll bars, under
/// its header.
pub(super) fn room_without_bars(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    let room = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), |w| {
        let (l, t, r, b) = w.metrics.nc_insets_for(w.style & !(user::WS_VSCROLL | user::WS_HSCROLL), w.ex_style, false);
        (w.width - l - r, w.height - t - b)
    });
    (room.0, room.1 - header_height(ctx, hwnd))
}

/// The room `room` (a client area under its header) of large and small
/// icons for their lines: version 6's LVS_ALIGNLEFT columns are as high
/// as fit above the horizontal bar, whether the bar is there or not, as a
/// list view's are (#1307; Windows Server 2025, `scripts/windows-oracle/
/// lv1066.c` rounds lv1084 and lv1085, runs 50804595342 and 50818262551:
/// in a client 86 high, small icons three of 19 to a column, "items 12: 0
/// 2 395 59", where version 5's go five of 17; 30 large icons of 43 one
/// to a column, SB_HORZ 0..1290, where version 5's go two, 0..646).
/// Version 5's, and any with LVS_NOSCROLL, take the room as it is.
fn columns_room(ctx: &ApiContext, hwnd: u32, room: (i32, i32)) -> (i32, i32) {
    let style = list_style(ctx, hwnd);
    if !ctx.shared.borrow().uxtheme.themed || style & (LVS_ALIGNLEFT | LVS_NOSCROLL) != LVS_ALIGNLEFT {
        return room;
    }
    (room.0, room_without_bars(ctx, hwnd).1 - user::bar_width(ctx, hwnd))
}

/// The room large and small icons added take their places in: the
/// client area under its header as it is now (`columns_room`).
pub(super) fn icon_room(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    let (width, height) = client_size(ctx, hwnd);
    columns_room(ctx, hwnd, (width, height - header_height(ctx, hwnd)))
}

/// How many cells of `cell` a line of a client area `room` holds: across
/// for rows, down with LVS_ALIGNLEFT (`down`).
pub(super) fn slots_per_line(room: (i32, i32), cell: (i32, i32), down: bool) -> i32 {
    if down { room.1 / cell.1.max(1) } else { room.0 / cell.0.max(1) }.max(1)
}
