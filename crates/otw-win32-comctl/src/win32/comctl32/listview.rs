//! The list view (SysListView32): its items, selection and notifications.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── List view (SysListView32) ───────────────────────────────────────────

pub(super) const ROW_HEIGHT: i32 = 16;
pub(super) const HEADER_HEIGHT: i32 = 18;
/// The views (LVS_TYPEMASK of the style, or LVM_SETVIEW's LV_VIEW_*).
pub(super) const LVS_ICON: u32 = 0;
pub(super) const LVS_REPORT: u32 = 1;
pub(super) const LVS_SMALLICON: u32 = 2;
pub(super) const LVS_LIST: u32 = 3;
pub(super) const LVIF_IMAGE: u32 = 0x2;
/// An item's image the parent gives when asked (LVN_GETDISPINFO).
pub(super) const I_IMAGECALLBACK: i32 = -1;
/// What a large icon's cell is wider and higher than its image list's
/// images while the system's icon metrics are as Windows has them
/// (SM_CXICONSPACING and SM_CYICONSPACING, 75, less SM_CXICON;
/// Windows, lvicon927.c: a spacing of 43 x 43 with no image list, 59 with
/// images of 16, 75 with 32, 91 with 48). A list keeps what the system
/// said when it last took it (`ListView::icon_gap`, #1201).
pub(super) const ICON_SPACING: i32 = 43;
/// The narrowest column of a list view, less its image (Windows: 96
/// with no image list, 112 with images of 16).
pub(super) const LIST_COLUMN: i32 = 96;
pub(super) const LVS_AUTOARRANGE: u32 = 0x100;
pub(super) const LVS_ALIGNLEFT: u32 = 0x800;
pub(super) const LVS_EX_CHECKBOXES: u32 = 0x4;
/// Lines between a report's rows and columns (`grid_lines`, #2325).
pub(super) const LVS_EX_GRIDLINES: u32 = 0x1;
/// LVCOLUMN's fmt: where a column's texts go (#606).
pub(super) const LVCFMT_RIGHT: u32 = 0x1;
pub(super) const LVCFMT_CENTER: u32 = 0x2;
pub(super) const LVCFMT_JUSTIFYMASK: u32 = 0x3;
/// LVCOLUMN's mask: iOrder, the column's place left to right (#605).
pub(super) const LVCF_ORDER: u32 = 0x20;
pub(super) const LVS_NOCOLUMNHEADER: u32 = 0x4000;
pub(super) const LVIS_FOCUSED: u32 = 0x1;
pub(super) const LVIS_SELECTED: u32 = 0x2;
pub(super) const LVIS_STATEIMAGEMASK: u32 = 0xF000;
pub(super) const LVN_ITEMCHANGED: u32 = -101i32 as u32;
/// An item's state about to change; the parent's nonzero answer
/// refuses it (sent before a check box's toggle, #1237).
pub(super) const LVN_ITEMCHANGING: u32 = -100i32 as u32;
/// An item dragged with the left or the right button (#741).
pub(super) const LVN_BEGINDRAG: u32 = -109i32 as u32;
pub(super) const LVN_BEGINRDRAG: u32 = -111i32 as u32;
/// A virtual list's rows from one to another changed state
/// (NMLVODSTATECHANGE, #765).
pub(super) const LVN_ODSTATECHANGED: u32 = -115i32 as u32;
/// A drag on no item: a marquee may start (a plain NMHDR; non-zero
/// refuses it, #764).
pub(super) const LVN_MARQUEEBEGIN: u32 = -156i32 as u32;
pub(super) const LVS_SINGLESEL: u32 = 0x4;
pub(super) const MK_SHIFT: u32 = 0x4;
pub(super) const MK_CONTROL: u32 = 0x8;
pub(super) const NM_CLICK: u32 = -2i32 as u32;
pub(super) const NM_DBLCLK: u32 = -3i32 as u32;
pub(super) const NM_RETURN: u32 = -4i32 as u32;
/// An item opened: double-clicked, or Enter pressed on it.
pub(super) const LVN_ITEMACTIVATE: u32 = -114i32 as u32;
/// A key went down in the list (NMLVKEYDOWN: the virtual key).
pub(super) const LVN_KEYDOWN: u32 = -155i32 as u32;
const LVN_GETDISPINFOA: u32 = -150i32 as u32;
const LVN_GETDISPINFOW: u32 = -177i32 as u32;
/// The list asks its parent for every item (LVM_SETITEMCOUNT says how many).
pub(super) const LVS_OWNERDATA: u32 = 0x1000;
/// `pszText` of an item whose text the parent gives when asked.
pub(super) const LPSTR_TEXTCALLBACK: u32 = u32::MAX;

#[derive(Clone, Debug, Default)]
pub(super) struct ListItem {
    /// Text of the item and its subitems, as UTF-16 (a W program's
    /// whole, #717).
    pub(super) texts: Vec<Vec<u16>>,
    /// Which of them the parent gives when asked (LVN_GETDISPINFO): bit
    /// `n` for subitem `n`. Subitems never given a text are asked for too,
    /// as Windows does.
    pub(super) callback: u64,
    /// Which subitems were given a text of their own.
    pub(super) given: u64,
    pub(super) state: u32,
    /// Its lParam, pointer-sized: a 64-bit program's whole (#2082).
    pub(super) lparam: u64,
    /// Its image in the list's image lists (LVIF_IMAGE).
    pub(super) image: i32,
    /// Where it is in large or small icons (#977): Windows' point of the
    /// item, the top left of a large icon's image (of a small icon's
    /// cell), in the items' coordinates; None until it takes a place
    /// (`place_icons`), and again in the other of the two views.
    pub(super) place: Option<(i32, i32)>,
    /// The subitems it shows under its label in tiles, in their order
    /// (LVM_SETTILEINFO, #2407).
    pub(super) columns: Vec<u32>,
    /// The tile view's lines, and its label margin's left and right
    /// together, when its lines of text were last measured
    /// (`listview_tile`); None until they are, and again when its text
    /// or its columns are set.
    pub(super) tile_lines: Option<(i32, i32)>,
}

impl ListItem {
    /// Set subitem `sub`'s text, or make the parent give it (None).
    pub(super) fn set_text(&mut self, sub: usize, value: Option<Vec<u16>>) {
        self.tile_lines = None;
        if self.texts.len() <= sub {
            self.texts.resize(sub + 1, Vec::new());
        }
        let bit = 1u64 << sub.min(63);
        match value {
            Some(value) => {
                self.texts[sub] = value;
                self.callback &= !bit;
                self.given |= bit;
            }
            None => {
                self.texts[sub].clear();
                self.callback |= bit;
                self.given &= !bit;
            }
        }
    }

    pub(super) fn is_callback(&self, sub: usize) -> bool {
        let bit = 1u64 << sub.min(63);
        self.callback & bit != 0 || (sub > 0 && self.given & bit == 0)
    }
}

/// A list view's rows. A list that keeps its items has one ListItem a
/// row. A virtual one (LVS_OWNERDATA) keeps, as Windows does, only how
/// many rows its owner has, which are selected (in ranges, #765) and the
/// other states (focus, ...) of the rows that have one: the owner gives
/// the rest when asked (LVN_GETDISPINFO), so 100 million rows cost
/// nothing, all of them selected included (#356).
#[derive(Clone, Debug, Default)]
pub(super) struct Rows {
    pub(super) kept: Vec<ListItem>,
    /// LVS_OWNERDATA: the owner's rows.
    pub(super) virtual_rows: Option<VirtualRows>,
    /// Bumped whenever rows come, go or move: a sort that called the
    /// program finds out whether the rows it sorted are still those
    /// (#712).
    generation: u64,
}

/// A virtual list's rows: their count, the selected ones and the states
/// but LVIS_SELECTED not 0.
#[derive(Clone, Debug, Default)]
pub(super) struct VirtualRows {
    count: usize,
    states: std::collections::BTreeMap<usize, u32>,
    pub(super) selected: crate::win32::listselect::Ranges,
}

impl VirtualRows {
    pub(super) fn state(&self, index: usize) -> u32 {
        self.states.get(&index).copied().unwrap_or(0) | if self.selected.contains(index) { LVIS_SELECTED } else { 0 }
    }
}

impl Rows {
    /// A virtual list's row: everything asked of the owner, its image too
    /// (Windows asks it with the label, as for I_IMAGECALLBACK, in every
    /// view; `lvimg1920.c` round 1992, #1992).
    fn owner_row(state: u32) -> ListItem {
        ListItem { callback: u64::MAX, state, image: I_IMAGECALLBACK, ..ListItem::default() }
    }

    pub(super) fn is_virtual(&self) -> bool {
        self.virtual_rows.is_some()
    }

    pub(super) fn len(&self) -> usize {
        match &self.virtual_rows {
            Some(rows) => rows.count,
            None => self.kept.len(),
        }
    }

    pub(super) fn get(&self, index: usize) -> Option<ListItem> {
        match &self.virtual_rows {
            Some(rows) => (index < rows.count).then(|| Rows::owner_row(rows.state(index))),
            None => self.kept.get(index).cloned(),
        }
    }

    pub(super) fn state(&self, index: usize) -> Option<u32> {
        match &self.virtual_rows {
            Some(rows) => (index < rows.count).then(|| rows.state(index)),
            None => self.kept.get(index).map(|item| item.state),
        }
    }

    /// Set row `index`'s state; its old one, or None past the rows.
    pub(super) fn set_state(&mut self, index: usize, state: u32) -> Option<u32> {
        match &mut self.virtual_rows {
            Some(rows) => {
                if index >= rows.count {
                    return None;
                }
                let old = rows.state(index);
                let rest = state & !LVIS_SELECTED;
                if rest == 0 {
                    rows.states.remove(&index);
                } else {
                    rows.states.insert(index, rest);
                }
                if state & LVIS_SELECTED != 0 {
                    rows.selected.add(index, index + 1);
                } else {
                    rows.selected.remove(index, index + 1);
                }
                Some(old)
            }
            None => self.kept.get_mut(index).map(|item| core::mem::replace(&mut item.state, state)),
        }
    }

    /// The rows whose state may have bits other than LVIS_SELECTED, with
    /// it: every row of a list that keeps its items, only those with one
    /// of a virtual list (whose selection is in ranges: `selected_count`,
    /// `next`).
    pub(super) fn states(&self) -> Vec<(usize, u32)> {
        match &self.virtual_rows {
            Some(rows) => rows.states.keys().map(|&i| (i, rows.state(i))).collect(),
            None => self.kept.iter().map(|item| item.state).enumerate().collect(),
        }
    }

    /// How many rows are selected (LVM_GETSELECTEDCOUNT).
    pub(super) fn selected_count(&self) -> usize {
        match &self.virtual_rows {
            Some(rows) => rows.selected.count(),
            None => self.kept.iter().filter(|item| item.state & LVIS_SELECTED != 0).count(),
        }
    }

    /// The selected rows, at most `limit` of them, in order.
    pub(super) fn selected(&self, limit: usize) -> Vec<usize> {
        match &self.virtual_rows {
            Some(rows) => rows.selected.iter().flat_map(|(s, e)| s..e).take(limit).collect(),
            None => self.kept.iter().enumerate().filter(|(_, item)| item.state & LVIS_SELECTED != 0).map(|(i, _)| i).take(limit).collect(),
        }
    }

    /// A virtual list's selected rows, to change in ranges (#765).
    pub(super) fn selection_mut(&mut self) -> Option<(&mut crate::win32::listselect::Ranges, usize)> {
        self.virtual_rows.as_mut().map(|rows| (&mut rows.selected, rows.count))
    }

    /// The first row from `start` on with any of the `wanted` state bits
    /// (all rows when 0).
    pub(super) fn next(&self, start: usize, wanted: u32) -> Option<usize> {
        if wanted == 0 {
            return (start < self.len()).then_some(start);
        }
        match &self.virtual_rows {
            Some(rows) => {
                let selected = if wanted & LVIS_SELECTED != 0 { rows.selected.next_from(start).filter(|&i| i < rows.count) } else { None };
                let other = rows.states.range(start..).find(|(_, s)| **s & wanted != 0).map(|(&i, _)| i);
                match (selected, other) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                }
            }
            None => self.kept.iter().enumerate().skip(start).find(|(_, item)| item.state & wanted != 0).map(|(i, _)| i),
        }
    }

    /// Insert a row at `at` (at the end if past it); where it went. A
    /// virtual list counts one row more, which Windows answers as at
    /// `at` (lv1066.c round lv1524 b, "rW c6 i2": 2) or past the end the
    /// last.
    pub(super) fn insert(&mut self, at: usize, item: ListItem) -> usize {
        self.generation += 1;
        match &mut self.virtual_rows {
            Some(rows) => {
                rows.count += 1;
                at.min(rows.count - 1)
            }
            None => {
                let at = at.min(self.kept.len());
                self.kept.insert(at, item);
                at
            }
        }
    }

    /// Remove row `index`; the rows after it move up one.
    pub(super) fn remove(&mut self, index: usize) -> bool {
        self.generation += 1;
        match &mut self.virtual_rows {
            Some(rows) => {
                if index >= rows.count {
                    return false;
                }
                rows.count -= 1;
                let after = rows.states.split_off(&index);
                rows.states.extend(after.into_iter().filter(|(i, _)| *i != index).map(|(i, s)| (i - 1, s)));
                rows.selected.delete_row(index);
                true
            }
            None => index < self.kept.len() && {
                self.kept.remove(index);
                true
            },
        }
    }

    pub(super) fn clear(&mut self) {
        self.generation += 1;
        self.kept.clear();
        if let Some(rows) = &mut self.virtual_rows {
            *rows = VirtualRows::default();
        }
    }

    /// LVM_SETITEMCOUNT on a virtual list: `count` rows, the states of
    /// those past them gone.
    pub(super) fn set_virtual_count(&mut self, count: usize) {
        self.generation += 1;
        let rows = self.virtual_rows.get_or_insert_with(Default::default);
        rows.count = count;
        let _ = rows.states.split_off(&count);
        rows.selected.truncate(count);
        self.kept = Vec::new();
    }

    /// Row `index` of a list that keeps its items, to change.
    pub(super) fn kept_mut(&mut self, index: usize) -> Option<&mut ListItem> {
        if self.is_virtual() { None } else { self.kept.get_mut(index) }
    }

    /// The labels of a list that keeps its items (None: the parent's).
    pub(super) fn labels(&self) -> impl Iterator<Item = Option<&[u16]>> {
        self.kept.iter().map(|item| (!item.is_callback(0)).then(|| item.texts.first().map_or(&[][..], |t| &t[..])))
    }

    /// Put the kept rows in `order` (row `i` becomes row `order[i]`'s),
    /// which names each row once (#712).
    fn reorder(&mut self, order: &[usize]) {
        debug_assert_eq!(order.len(), self.kept.len());
        let mut old: Vec<Option<ListItem>> = core::mem::take(&mut self.kept).into_iter().map(Some).collect();
        self.kept = order.iter().filter_map(|&i| old.get_mut(i).and_then(Option::take)).collect();
        // Anything not named stays, after (never so: `order` is whole).
        self.kept.extend(old.into_iter().flatten());
        self.generation += 1;
    }
}

/// A list view: columns, rows, checkboxes and one selection, in report
/// view or as icons (large, small, a list), with its image lists.
#[derive(Clone, Debug, Default)]
pub struct ListView {
    /// Its tiles (LV_VIEW_TILE, #2407).
    pub(super) tile: super::listview_tile::TileState,
    /// The columns' titles (UTF-16) and widths.
    pub(super) columns: Vec<(Vec<u16>, i32)>,
    pub(super) items: Rows,
    pub(super) ex_style: u32,
    /// LVM_SETCALLBACKMASK's: the bits of an item's state the parent is
    /// asked for (`listview_state`, #2356).
    pub(super) callback_mask: u32,
    /// LVM_SETEXTENDEDLISTVIEWSTYLE was sent, whatever it changed:
    /// version 5's report rows start 2 under the header from then on
    /// (#1276, `rows_gap`).
    pub(super) ex_style_sent: bool,
    pub(super) top: usize,
    /// A report view scrolled sideways: the pixels left of its client
    /// area (its horizontal scroll bar's position, #881).
    pub(super) left: i32,
    /// Image lists: LVSIL_NORMAL, LVSIL_SMALL, LVSIL_STATE.
    pub(super) images: [u32; 3],
    /// LVM_SETVIEW's view (LV_VIEW_*), over the style's.
    pub(super) view: Option<u32>,
    /// Its column header (SysHeader32, #534), once made.
    pub(super) header: u32,
    /// The label being edited (#532).
    pub(super) edit: Option<LabelEdit>,
    /// An item clicked again on its label (LVS_EDITLABELS), edited when
    /// no double click follows: pressed (false), then let go there and
    /// waiting for the double-click time (true).
    pub(super) slow_click: Option<(usize, bool)>,
    /// LVM_SETBKCOLOR's, LVM_SETTEXTCOLOR's and LVM_SETTEXTBKCOLOR's
    /// colours (COLORREFs; CLR_NONE, CLR_DEFAULT), else the system's.
    pub(super) bk_colour: Option<u32>,
    pub(super) text_colour: Option<u32>,
    pub(super) text_bk_colour: Option<u32>,
    /// An LVM_SORTITEMS(EX) calling the program (#712): another one
    /// meanwhile fails.
    pub(super) sorting: bool,
    /// The selection mark (LVM_GETSELECTIONMARK): where a Shift click's
    /// range starts (#743).
    pub(super) mark: Option<usize>,
    /// The marquee being dragged on no item (#764): its frame on the
    /// client, drawn dotted over the items.
    pub(super) marquee: Option<crate::win32::gfx::Rect>,
    /// WM_UPDATEUISTATE set UISF_HIDEFOCUS (#1263): no focus rectangle.
    pub(super) hide_focus: bool,
    /// An icon view scrolled (#898): in list view the columns left of its
    /// client area, in large and small icons the pixels above it.
    pub(super) scrolled: i32,
    /// Large and small icons scrolled across (#927): the pixels left of
    /// the client area.
    pub(super) scrolled_across: i32,
    /// A list view's column width as LVM_SETCOLUMNWIDTH set it (#918).
    pub(super) list_column: Option<i32>,
    /// LVM_SETICONSPACING's spacing of large icons, each way (#918).
    pub(super) icon_spacing: (Option<i32>, Option<i32>),
    /// The client area the items added since the list was last asked
    /// where its items are take their places in (#977): Windows places
    /// them when it is next asked (`settle_icons`), with the room as it
    /// was before the bars they bring.
    pub(super) room: Option<(i32, i32)>,
    /// The view its items were last laid out in: large and small icons
    /// take new places when it changes from one to the other (#977).
    pub(super) shown_view: Option<u32>,
    /// A list view's column as measured when the view changed from large
    /// icons (#976): the small images, the widest label and 12; or as
    /// labels inserted widened it (#1285: `grow_list_column`).
    pub(super) measured_column: Option<i32>,
    /// Whether large and small icons' bars (across, down) have been
    /// shown (#978: a bar that never was keeps a window's first range).
    pub(super) bars_shown: [bool; 2],
    /// The range a large or small icons' bar (across, down) was last
    /// given while not shown (#989: a view that fits its client area but
    /// reaches left of or above it, Windows' 0..146 page 147).
    pub(super) bars_set: [Option<(i32, u32)>; 2],
    /// Large and small icons' view rectangle (#989): their items' bounds
    /// and the origin (left, top, right, bottom, in the items'
    /// coordinates), what it was taken from (the items' extent, the
    /// window's room and the view) and each bar's way then (`IconBar`).
    /// Taken again only when those change, not when the view scrolls.
    pub(super) view_rect: Option<((i32, i32, i32, i32), (Option<(i32, i32, i32, i32)>, (i32, i32), u32), [IconBar; 2])>,
    /// Large and small icons' items' extent when the view rectangle was
    /// last taken (#1085: what version 5's LVM_GETVIEWRECT answers,
    /// scrolled; LVA_SNAPTOGRID leaves it).
    pub(super) view_extent: Option<(i32, i32, i32, i32)>,
    /// Version 6's large icons: the origin across their view rectangle was
    /// last taken at, where its labels were seen (#1332: `kept_view_v6`).
    pub(super) view_seen: i32,
    /// A version 6 list view's view rectangle's size (#1085: its columns
    /// and the rows of one, as they were when its items were last
    /// counted or its images or font set, a change of the window's size
    /// leaving it) and that count.
    pub(super) list_view: Option<((i32, i32), usize)>,
    /// LVA_SNAPTOGRID moved the items since the bars last followed
    /// them: the view rectangle stays as it was (#989).
    pub(super) snapped: bool,
    /// The cell large and small icons added look for a free one from
    /// (#977): the one after the last found, from the first again once
    /// an item is moved or deleted or the icons are arranged.
    pub(super) free_slot: i64,
    /// Version 6's large and small icons (#1308): the cells they were
    /// last laid out in, and whether the program put an item somewhere
    /// (LVM_SETITEMPOSITION without LVS_AUTOARRANGE) since they were
    /// last arranged. Laid out again in other cells, items not put
    /// anywhere go in the order of their indexes (`arrange_icons`).
    pub(super) arranged_cell: Option<(i32, i32)>,
    pub(super) moved: bool,
    /// LVM_ARRANGE arranged version 6's large icons and their bars have
    /// not followed yet: the origin goes to the start of a view that
    /// fits (`sync_list_scroll`, #2326).
    pub(super) arranged_now: bool,
    /// Version 5's large and small icons under LVS_AUTOARRANGE stay
    /// where they were arranged when images or check boxes are given,
    /// until something arranges them again (`hold_arrangement`, #1253,
    /// #1319): the view they are held in.
    pub(super) arrangement_held: Option<u32>,
    /// Version 5's large icons so held keep the bars they had too
    /// (`hold_arrangement`, #1317).
    pub(super) bars_held: bool,
    /// The window's size when they were so held: a WM_SIZE that leaves
    /// it (the bars a change of view brings or takes) keeps them held
    /// (`held_after_size`, #1509).
    pub(super) held_window: Option<(i32, i32)>,
    /// Version 5's large and small icons under LVS_AUTOARRANGE stay
    /// where they were arranged as the view scrolls, until something
    /// arranges them again (`hold_while_scrolled`, #1207).
    pub(super) scroll_held: bool,
    /// Version 5's large and small icons come to the other of the two
    /// views in the order of their places in the view they were placed
    /// in (`note_view`, #1317): the order the next arrangement takes,
    /// empty for none.
    pub(super) carried_order: Vec<usize>,
    /// The window's size when it was made, and whether it has had
    /// another since (`view_rect_answer`, #1207).
    pub(super) made_size: Option<(i32, i32)>,
    pub(super) resized: bool,
    /// The height the parent gave the rows it draws
    /// (`listview_ownerdraw`, #2845).
    pub(super) owner_height: Option<i32>,
    /// Where the list was when its scroll bars last followed it: down
    /// (the top row, or the icons' pixels) and across (the report's
    /// pixels, or the list view's columns). The bars move by what the
    /// list moved since, not to where it is (`sync_list_scroll`).
    pub(super) synced: (i32, i32),
    /// What its bars were asked to move by since then (down, across):
    /// `move_list`.
    pub(super) asked: (i32, i32),
    /// An item an icon view brings into view when its bars next follow
    /// it (LVM_ENSUREVISIBLE, the keys: its place needs the labels).
    pub(super) reveal: Option<usize>,
    /// The wheel's turn not yet a notch (`wheel_notches`, #2411).
    pub(super) wheel_kept: i32,
    /// That item was found by a typed character: version 6's icon views
    /// bring it to the top (`revealed`, #2395).
    pub(super) reveal_top: bool,
    /// What was typed into it (`listview_search`, #2377).
    pub(super) typed: Typed,
    /// The widths of an icon view's labels, in font `.0`: their cells'
    /// width and how far the items reach. Kept while no label, image
    /// list or font changes (`listview_proc`), so that a list filled
    /// item by item measures each label once.
    pub(super) widths: Option<(u32, Vec<i32>)>,
    /// Large icons' labels as measured in font `.0` (#975), kept as the
    /// widths are, and not measured again when the spacing changes
    /// (Windows' labels stay as they were after LVM_SETICONSPACING).
    pub(super) boxes: Option<(u32, Vec<LabelBox>)>,
    /// Version 6's small icons' rows as last measured (#1087;
    /// `measure_small_rows`): whether the list had the Explorer theme
    /// then.
    pub(super) small_rows: bool,
    /// Version 6's small icons start at their points across (LVM_GETORIGIN's
    /// x 0), not 2 right of them (-2; #1213, `retake_small_left`).
    pub(super) small_flush: bool,
    /// The first cell each of version 6's small icons, in their order,
    /// may take under LVS_AUTOARRANGE (#1214; `place_small_again`):
    /// none but where the items were placed again past the cells others
    /// still took.
    pub(super) small_from: Vec<usize>,
    /// Version 6's small icons are to be placed again past where the
    /// items still are when next arranged (#1214): small or state
    /// images given, check boxes turned on or off.
    pub(super) small_again: bool,
    /// The list has had an item (#1306): version 6's icons have no
    /// origin of their own before their first (`sync_list_scroll`).
    pub(super) had_items: bool,
    /// What the large icons' spacing was last taken from (#1084, #1125;
    /// `measure_icon_spacing`): the size it is `ICON_SPACING` more than,
    /// None for none. Not the large image list's as it is now: one taken
    /// away leaves the spacing, version 6 takes it from the large images
    /// only in the large icon view, and its height can be the state
    /// images' (43 x 56 with check boxes and no images).
    pub(super) spaced_by: Option<(i32, i32)>,
    /// What the large icons' spacing is more than `spaced_by` (#1201;
    /// `take_icon_gap`): SM_CXICONSPACING less SM_CXICON, and the same
    /// down, as the system had them when the list last took them; None
    /// (`ICON_SPACING`) for a list that never did.
    pub(super) icon_gap: Option<(i32, i32)>,
    /// The state image list LVS_EX_CHECKBOXES made, while the list has
    /// it (#1201; `note_check_boxes`): the list's to destroy.
    pub(super) box_images: u32,
    /// The sizes of the large, small and state images as version 6
    /// keeps them for the large icons' spacing (#1125; `note_images`):
    /// a list's when it is given, left when it is taken away, the lists'
    /// as they are (0 for none) at a change of view.
    pub(super) image_rooms: [(i32, i32); 3],
    /// What LVM_GETITEMSPACING(TRUE) answers while a version 6 list is
    /// in large icons (#1187; `measure_small_in_icons`): the width from
    /// the view it came from and the height as last measured there.
    /// None: as made, `LIST_COLUMN` and the font's cell and 1.
    pub(super) small_in_icons: Option<(i32, i32)>,
    /// The state images' room in the width of version 6's small icons
    /// and list view (#1205; `count_state`): their width and 3 as they
    /// were at the last change of view or small images given, 0 with
    /// none then.
    pub(super) state_counted: i32,
    /// Sixteen of the font's characters as the list last counted them
    /// for the small icons' and a list view's width (#1205;
    /// `count_column`); None: `LIST_COLUMN`, the icon title font's.
    pub(super) column_base: Option<i32>,
    /// Version 5: whether the icon view the list was last in is small
    /// icons (#1205; `note_view`): it measures its column where that
    /// changes.
    pub(super) small_placed: bool,
    /// What LVM_GETITEMSPACING(TRUE) answers across while a version 6
    /// list is in report view (#1205; `note_view`): the width it
    /// answered in the view it came from, or the one it measures coming
    /// from large icons. None: the small icons'.
    pub(super) report_width: Option<i32>,
    /// The font the list made for itself, the icon title font, while no
    /// other is set (#1123; `own_font`); 0 once a program's font is.
    pub(super) own_font: u32,
}

/// A large or small icons' scroll bar's way (#989; `ListView::view_rect`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum IconBar {
    /// Not shown: its range as it was (`sync_list_scroll`).
    #[default]
    Hidden,
    /// Not shown, but given the view's range, which its page holds.
    Set,
    /// Shown.
    Shown,
}

/// A large icon's label as Windows measures it (#975): its box's width
/// (the text and 4), and its lines when its item is not the focused one
/// (`folded`, 2 at most) and when it is (`lines`); 0 and 0 for a label
/// that stays on one line, LVS_NOLABELWRAP's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct LabelBox {
    pub(super) width: i32,
    pub(super) folded: i32,
    pub(super) lines: i32,
}

/// A label edited in place (LVM_EDITLABEL): its Edit control and item;
/// `ending` once LVN_ENDLABELEDIT is on its way (the edit losing the focus
/// meanwhile ends nothing more).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LabelEdit {
    pub(super) hwnd: u32,
    pub(super) item: usize,
    pub(super) ending: bool,
}

impl ListView {
    /// Whether `sub` is an item's (0) or a column's subitem.
    pub(super) fn is_subitem(&self, sub: usize) -> bool {
        sub == 0 || sub < self.columns.len()
    }

    /// Rows moved: the label being edited and the item clicked again
    /// follow their items (`new` gives a row's new index).
    pub(super) fn remap(&mut self, new: impl Fn(usize) -> usize) {
        if let Some(edit) = &mut self.edit {
            edit.item = new(edit.item);
        }
        if let Some((item, _)) = &mut self.slow_click {
            *item = new(*item);
        }
        self.mark = self.mark.map(&new);
    }
}

pub(super) const LVS_NOSCROLL: u32 = 0x2000;
pub(super) const LVS_NOLABELWRAP: u32 = 0x80;
/// LVM_ARRANGE's LVA_SNAPTOGRID.
pub(super) const LVA_SNAPTOGRID: u32 = 5;
pub(super) const LVS_SORTASCENDING: u32 = 0x10;
pub(super) const LVS_SORTDESCENDING: u32 = 0x20;
pub(super) const LVS_OWNERDRAWFIXED: u32 = 0x400;

pub(super) fn list_style(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.style)
}

/// Whether a list keeps its items in its labels' order
/// (LVS_SORTASCENDING, LVS_SORTDESCENDING; neither a virtual nor an
/// LVS_OWNERDRAWFIXED one, as Wine's LISTVIEW_InsertItemT), and which way:
/// Some(descending) (#712).
pub(super) fn label_order(ctx: &ApiContext, hwnd: u32) -> Option<bool> {
    let style = list_style(ctx, hwnd);
    (style & (LVS_SORTASCENDING | LVS_SORTDESCENDING) != 0 && style & (LVS_OWNERDATA | LVS_OWNERDRAWFIXED) == 0).then_some(style & LVS_SORTDESCENDING != 0)
}

/// Whether a list refuses a label the parent gives (LPSTR_TEXTCALLBACK):
/// a sorted one does, its insert and its set failing (#712).
pub(super) fn refuses_callback_label(ctx: &ApiContext, hwnd: u32) -> bool {
    list_style(ctx, hwnd) & (LVS_SORTASCENDING | LVS_SORTDESCENDING) != 0
}

/// Whether LVM_INSERTITEM takes an LVITEM at `item` (its iItem `index`,
/// its iSubItem `sub`), as Wine's LISTVIEW_InsertItemT and its tests
/// (#725): a virtual list takes any (the item goes last); no LVITEM and a
/// subitem fail (-1, Windows' too in Wine's test_create); a negative
/// index fails unless the list puts the item where its label sorts
/// (`sorted`); an index past the end is the end.
pub(super) fn insert_index_valid(virtual_list: bool, sorted: bool, item: u32, index: i32, sub: u32) -> bool {
    virtual_list || (item != 0 && sub == 0 && (index >= 0 || sorted))
}

/// Where row `i` is once row `from` moved to `to`.
pub(super) fn moved(i: usize, from: usize, to: usize) -> usize {
    if i == from {
        to
    } else if from < to && i > from && i <= to {
        i - 1
    } else if to < from && i >= to && i < from {
        i + 1
    } else {
        i
    }
}

/// A sorted list's item `index`, its label changed, goes where an item
/// inserted with that label would, among the others (#712).
pub(super) fn resort_label(ctx: &ApiContext, hwnd: u32, index: usize) {
    let Some(descending) = label_order(ctx, hwnd) else { return };
    with_list(ctx, hwnd, |list| {
        if list.items.is_virtual() || index >= list.items.kept.len() {
            return;
        }
        let item = list.items.kept.remove(index);
        let label = item.texts.first().cloned().unwrap_or_default();
        let to = crate::win32::listsort::sorted_place(list.items.labels(), &label, descending);
        list.items.kept.insert(to, item);
        if to != index {
            list.items.generation += 1;
            list.remap(|i| moved(i, index, to));
        }
    });
}

/// LVM_SORTITEMS(lParamSort, PFNLVCOMPARE) and LVM_SORTITEMSEX (#712):
/// the program's `compare(a, b, lParamSort)` orders the items, given their
/// lParams, or (`by_index`) their indexes as they were before the sort
/// (Wine sorts a copy and the program may read the items by them, which
/// stay where they were until the end). The items take their states
/// (selection, focus) along. Fails for a virtual list, without a
/// function, during another sort, when a call fails, and when the
/// function changed the rows meanwhile; 1 or no item is sorted.
/// The function, lParamSort and the items' lParams are pointer-sized: a
/// 64-bit program's are called and passed whole (#2082).
pub(super) fn sort_items(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, compare: u64, lparam_sort: u64, by_index: bool) -> u32 {
    if compare == 0 {
        return 0;
    }
    let Some((params, generation)) = with_list(ctx, hwnd, |list| {
        (!list.items.is_virtual() && !list.sorting).then(|| (list.items.kept.iter().map(|item| item.lparam).collect::<Vec<u64>>(), list.items.generation))
    }) else {
        return 0;
    };
    if params.len() < 2 {
        return 1;
    }
    with_list(ctx, hwnd, |list| list.sorting = true);
    let x64 = memory.ptr_size() == 8;
    let mut order: Vec<usize> = (0..params.len()).collect();
    let sorted = crate::win32::listsort::merge_sort(&mut order, |a, b| {
        let (a, b) = if by_index { (a as u64, b as u64) } else { (params[a], params[b]) };
        let answer = if x64 {
            memory.call_guest_at(compare, &[a, b, lparam_sort]).map(|r| r as u32)
        } else {
            memory.call_guest(compare as u32, &[a as u32, b as u32, lparam_sort as u32])
        };
        answer.map(|r| r as i32).ok_or(())
    });
    // The program may have destroyed the list meanwhile.
    if !is_window(ctx, hwnd) {
        return 0;
    }
    let done = with_list(ctx, hwnd, |list| {
        list.sorting = false;
        if sorted.is_err() || list.items.generation != generation || list.items.kept.len() != order.len() {
            return false;
        }
        // (Large and small icons' places stay where they were, the items
        // sorted into them in order, as before #977 they were laid out
        // by their index; not measured.)
        let places: Vec<Option<(i32, i32)>> = list.items.kept.iter().map(|item| item.place).collect();
        list.items.reorder(&order);
        for (item, place) in list.items.kept.iter_mut().zip(places) {
            item.place = place;
        }
        let mut new = vec![0; order.len()];
        for (to, &from) in order.iter().enumerate() {
            new[from] = to;
        }
        list.remap(|i| new.get(i).copied().unwrap_or(i));
        true
    });
    invalidate_control(ctx, hwnd);
    u32::from(done)
}

pub(super) fn with_list<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut ListView) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<Controls>().list_views.entry(hwnd).or_default())
}

/// Read an LVITEM's text (pszText at 20), in either character set.
fn item_text(memory: &mut dyn GuestMemory, item: u64, wide: bool) -> Option<Vec<u16>> {
    let va = lvi_text_at(memory, item);
    (va >= 0x10000 && va as u32 != LPSTR_TEXTCALLBACK).then(|| text_at(memory, va, wide))
}

/// An LVITEM's text as the list keeps it: `None` for LPSTR_TEXTCALLBACK
/// (the parent gives it when asked), else the text (empty without one).
/// The LVITEM and its text whole: a 64-bit program's may be above 4 GiB
/// (#2076).
pub(super) fn item_text_or_callback(memory: &mut dyn GuestMemory, item: u64, wide: bool) -> Option<Vec<u16>> {
    if lvi_at(memory, item, 5) == LPSTR_TEXTCALLBACK {
        None
    } else {
        Some(item_text(memory, item, wide).unwrap_or_default())
    }
}

/// Subitem `sub` of item `index`'s text: kept, or asked of the parent
/// (LVN_GETDISPINFO, in the parent's character set).
pub(super) fn display_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, sub: usize) -> Vec<u16> {
    display_text_of(ctx, memory, hwnd, index, sub, MEASURED_TEXT)
}

/// [`display_text`] asked with a cchTextMax of `capacity`: what the
/// program gave LVM_GETITEM and LVM_GETITEMTEXT, [`DRAWN_TEXT`] for a
/// text being drawn, else [`MEASURED_TEXT`].
pub(super) fn display_text_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, sub: usize, capacity: u32) -> Vec<u16> {
    let Some(item) = with_list(ctx, hwnd, |list| list.items.get(index)) else {
        return Vec::new();
    };
    if !item.is_callback(sub) {
        return item.texts.get(sub).cloned().unwrap_or_default();
    }
    ask_parent(ctx, memory, hwnd, index, sub, LVIF_TEXT, item.lparam, capacity).0
}

/// LVN_GETDISPINFO's cchTextMax when the list asks for a text to
/// measure it: an item's rectangles, a hit test (Windows, #2306; lv2222.c
/// "notify list LVN_GETDISPINFOA item 2 sub 0 mask 1 max 264", both
/// versions).
pub(super) const MEASURED_TEXT: u32 = 264;

/// LVN_GETDISPINFO's cchTextMax when the list asks for a text to draw
/// it (lv2222.c, in a paint: "mask 1 max 260").
pub(super) const DRAWN_TEXT: u32 = 260;

/// LVIF_INDENT: what a list that asks its parent for its items
/// (LVS_OWNERDATA) asks of a row before it lays it out.
pub(super) const LVIF_INDENT: u32 = 0x10;

/// LVIS_OVERLAYMASK: the bits of an item's state that version 6's list
/// of LVS_OWNERDATA asks its parent for (`asked_state`).
pub(super) const ASKED_STATE: u32 = 0x0F00;

/// LVN_GETDISPINFO of item `index` for `mask` alone, a text asked with
/// a cchTextMax of `capacity`: the text and image given.
pub(super) fn ask_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, mask: u32, capacity: u32) -> (Vec<u16>, i32) {
    let lparam = with_list(ctx, hwnd, |list| list.items.get(index)).map_or(0, |item| item.lparam);
    ask_parent(ctx, memory, hwnd, index, 0, mask, lparam, capacity)
}

/// What the parent gave an LVN_GETDISPINFO: the text, the image (not
/// given: I_IMAGECALLBACK) and the state as it left them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Asked {
    pub(super) text: Vec<u16>,
    pub(super) image: i32,
    pub(super) state: u32,
}

/// LVN_GETDISPINFO of subitem `sub` of item `index` for `mask`, its
/// LVIF_STATE with a stateMask of `state_mask`, a text with a cchTextMax
/// of `capacity`.
#[allow(clippy::too_many_arguments)]
pub(super) fn ask_row(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, sub: usize, mask: u32, state_mask: u32, capacity: u32) -> Asked {
    let lparam = with_list(ctx, hwnd, |list| list.items.get(index)).map_or(0, |item| item.lparam);
    ask_parent_of(ctx, memory, hwnd, index, sub, mask, state_mask, lparam, capacity)
}

/// A report row of a list that asks its parent for its items is asked
/// its indent (LVIF_INDENT alone) before the list lays it out (#2306;
/// lv2222.c "ownerdata", both versions: "item 0 sub 0 mask 10 max -1"
/// for each of LVIR_BOUNDS, LVIR_ICON and LVIR_LABEL, and before a hit
/// test's text). The answer is not used: the rows have no indent here.
pub(super) fn ask_indent(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) {
    if with_list(ctx, hwnd, |list| list.items.is_virtual() && index < list.items.len()) {
        ask_item(ctx, memory, hwnd, index, LVIF_INDENT, DRAWN_TEXT);
    }
}

/// LVN_ODCACHEHINT (NMLVCACHEHINT: NMHDR, iFrom, iTo): a list that asks
/// its parent for its items is about to ask for rows `from` to `to`
/// (#2306; lv2222.c "ownerdata": "LVN_ODCACHEHINT from 0 to 10" before
/// each paint's LVN_GETDISPINFO, of ten whole rows shown; "from 0 to 9"
/// of version 6's nine).
pub(super) fn notify_cache_hint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, (from, to): (usize, usize)) {
    const LVN_ODCACHEHINT: u32 = -113i32 as u32;
    notify_two(ctx, memory, hwnd, LVN_ODCACHEHINT, (from as u32, to as u32));
}

/// Version 6's LVN_BEGINSCROLL and LVN_ENDSCROLL (NMLVSCROLL: NMHDR, dx,
/// dy), one after the other, of a view that moved by `dx` and `dy` to
/// bring an item into view (#2395; lv2398.c "icon": "LVN_BEGINSCROLL dx
/// 0 dy 129", "LVN_ENDSCROLL dx 0 dy 129" for a typed character, the
/// same for LVM_ENSUREVISIBLE and End, Home and Page Down; pixels in
/// the icon views, columns in the list view, "dx 2 dy 0"; none when
/// nothing moves, none in version 5).
pub(super) fn notify_scrolled(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, (dx, dy): (i32, i32)) {
    const LVN_BEGINSCROLL: u32 = -180i32 as u32;
    const LVN_ENDSCROLL: u32 = -181i32 as u32;
    for code in [LVN_BEGINSCROLL, LVN_ENDSCROLL] {
        if user::is_window(ctx, hwnd) {
            notify_two(ctx, memory, hwnd, code, (dx as u32, dy as u32));
        }
    }
}

/// A notification of two ints after its header.
fn notify_two(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, (from, to): (u32, u32)) {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return,
    };
    let header = crate::win32::x64::NMHDR.size(memory.ptr_size() == 8);
    let block = ctx.shared.borrow_mut().heap.alloc(header + 8).unwrap_or(0);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &vec![0u8; (header + 8) as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, code].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    for (at, value) in [(0, from), (4, to)] {
        let _ = memory.write_u32(block + header + at, value);
    }
    user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
}

/// Item `index`'s image: its own, or asked of the parent when it is
/// I_IMAGECALLBACK (LVN_GETDISPINFO with LVIF_IMAGE alone; Windows,
/// `scripts/windows-oracle/lvimg1920.c`).
pub(super) fn display_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> i32 {
    match with_list(ctx, hwnd, |list| list.items.get(index)) {
        Some(item) if item.image == I_IMAGECALLBACK => ask_parent(ctx, memory, hwnd, index, 0, LVIF_IMAGE, item.lparam, DRAWN_TEXT).1,
        Some(item) => item.image,
        None => 0,
    }
}

/// Item `index`'s label and image as a row draws them: what the parent
/// keeps asked in one LVN_GETDISPINFO, LVIF_TEXT and LVIF_IMAGE together
/// (Windows: mask 3 for an LPSTR_TEXTCALLBACK, I_IMAGECALLBACK item, 2
/// for an image alone, lvimg1920.c), none when it keeps neither. A row
/// of a list that asks its parent for its items is asked `more` with
/// them (a report row its indent, and version 6 its state: lv2222.c
/// "ownerdata", "mask 13 max 260" and version 6's "mask 1b max 260").
/// (A paint's, with the state's bits the parent keeps: `drawn_row`.)
///
/// Asked with a cchTextMax of `capacity`:
/// [`MEASURED_TEXT`] where LVSCW_AUTOSIZE measures the first column
/// (#2326; lv2325.c "asks", a list that keeps its items, both versions:
/// "item 1 sub 0 mask 3 max 264" for a text and an image the parent
/// keeps, "item 2 sub 0 mask 1 max 264" for a text, "item 3 sub 0 mask 2
/// max -1" for an image alone, nothing for an item that has both).
pub(super) fn display_label_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, more: u32, capacity: u32) -> (Vec<u16>, i32) {
    let Some(item) = with_list(ctx, hwnd, |list| list.items.get(index)) else {
        return (Vec::new(), 0);
    };
    let mask = if item.is_callback(0) { LVIF_TEXT } else { 0 } | if item.image == I_IMAGECALLBACK { LVIF_IMAGE } else { 0 };
    if mask == 0 {
        return (item.texts.first().cloned().unwrap_or_default(), item.image);
    }
    let more = if with_list(ctx, hwnd, |list| list.items.is_virtual()) { more } else { 0 };
    let (text, image) = ask_parent(ctx, memory, hwnd, index, 0, mask | more, item.lparam, capacity);
    let text = if mask & LVIF_TEXT != 0 { text } else { item.texts.first().cloned().unwrap_or_default() };
    (text, if mask & LVIF_IMAGE != 0 { image } else { item.image })
}

/// LVN_GETDISPINFO of subitem `sub` of item `index` for `mask`
/// (LVIF_TEXT, LVIF_IMAGE), in the parent's character set: the text and
/// image it gives (an image it does not give: I_IMAGECALLBACK). An answer
/// with LVIF_DI_SETITEM is kept: the list asks no more for it (Windows,
/// lvimg1920.c: the image given so drawn and got after, until
/// LVM_SETITEM makes it I_IMAGECALLBACK again).
///
/// cchTextMax is `capacity` (at most the 32,768 characters a text can
/// be), the room of the buffer pszText points at.
#[allow(clippy::too_many_arguments)]
fn ask_parent(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, sub: usize, mask: u32, item_lparam: u64, capacity: u32) -> (Vec<u16>, i32) {
    let asked = ask_parent_of(ctx, memory, hwnd, index, sub, mask, 0, item_lparam, capacity);
    (asked.text, asked.image)
}

/// [`ask_parent`] with the item's state too: LVIF_STATE in `mask` is
/// asked with a stateMask of `state_mask` (#2356; lv2356.c: "mask 8 max
/// -1 statemask ff00"), and the state comes back as the parent left it.
#[allow(clippy::too_many_arguments)]
fn ask_parent_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, sub: usize, mask: u32, state_mask: u32, item_lparam: u64, capacity: u32) -> Asked {
    const LVIF_DI_SETITEM: u32 = 0x1000;
    let none = || Asked { text: Vec::new(), image: I_IMAGECALLBACK, state: 0 };
    let room = capacity.clamp(1, 0x8000);
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return none(),
    };
    let wide = crate::win32::controls::sends_wide(ctx, hwnd);
    // NMLVDISPINFO: NMHDR, then an LVITEM; and a buffer for the text.
    let x64 = memory.ptr_size() == 8;
    let header = crate::win32::x64::NMHDR.size(x64);
    let size = header + crate::win32::x64::LVITEM.size(x64);
    let block = ctx.shared.borrow_mut().heap.alloc(size + room * 2).unwrap_or(0);
    if block == 0 {
        return none();
    }
    let _ = memory.write_bytes(block, &vec![0u8; (size + room * 2) as usize]);
    let buffer = block + size;
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, if wide { LVN_GETDISPINFOW } else { LVN_GETDISPINFOA }].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let lvitem = block + header;
    for (field, value) in [(0, mask), (1, index as u32), (2, sub as u32), (5, buffer), (6, room), (7, I_IMAGECALLBACK as u32)] {
        set_lvi(memory, lvitem, field, value);
    }
    // An item's state is asked for the bits the parent keeps
    // (`asked_state`: "mask 1b max 260 statemask f00" in a paint of
    // version 6's list of LVS_OWNERDATA, "mask 8 max -1 statemask ff00"
    // under LVM_SETCALLBACKMASK).
    if mask & LVIF_STATE != 0 {
        set_lvi(memory, lvitem, 4, state_mask);
    }
    // (The item's lParam whole, #2082.)
    set_lvi_param_at(memory, u64::from(lvitem), item_lparam);
    user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    // The parent may point pszText at text of its own: a 64-bit
    // program's whole, above 4 GiB (#2082).
    let va = lvi_text_at(memory, u64::from(lvitem));
    let value = if mask & LVIF_TEXT == 0 || va == 0 || va as u32 == LPSTR_TEXTCALLBACK { Vec::new() } else { text_at(memory, va, wide) };
    let image = lvi(memory, lvitem, 7) as i32;
    let answered = lvi(memory, lvitem, 0);
    let state = lvi(memory, lvitem, 3);
    ctx.shared.borrow_mut().heap.free(block);
    if answered & LVIF_DI_SETITEM != 0 {
        with_list(ctx, hwnd, |list| {
            if let Some(item) = list.items.kept_mut(index) {
                if mask & LVIF_TEXT != 0 {
                    item.set_text(sub, Some(value.clone()));
                }
                if mask & LVIF_IMAGE != 0 && sub == 0 {
                    item.image = image;
                }
            }
        });
    }
    Asked { text: value, image, state }
}

/// LVITEM field `index` in the process's layout: mask, iItem, iSubItem,
/// state, stateMask, pszText, cchTextMax, iImage, lParam, ...
pub(super) fn lvi(memory: &mut dyn GuestMemory, item: u32, index: usize) -> u32 {
    lvi_at(memory, u64::from(item), index)
}

/// [`lvi`] of an LVITEM at a whole address: a 64-bit program's may be
/// above 4 GiB (#2076).
pub(super) fn lvi_at(memory: &mut dyn GuestMemory, item: u64, index: usize) -> u32 {
    crate::win32::x64::View::new_at(memory, &crate::win32::x64::LVITEM, item).get32(memory, index)
}

/// An LVITEM's pszText, whole (LPSTR_TEXTCALLBACK is -1: its low half
/// says so).
pub(super) fn lvi_text_at(memory: &mut dyn GuestMemory, item: u64) -> u64 {
    crate::win32::x64::View::new_at(memory, &crate::win32::x64::LVITEM, item).get(memory, 5)
}

/// LVCOLUMN field `index`: mask, fmt, cx, pszText, ... (the LVCOLUMN at
/// a whole address, #2076).
pub(super) fn lvc_at(memory: &mut dyn GuestMemory, column: u64, index: usize) -> u32 {
    crate::win32::x64::View::new_at(memory, &crate::win32::x64::LVCOLUMN, column).get32(memory, index)
}

/// An LVCOLUMN's pszText, whole.
pub(super) fn lvc_text_at(memory: &mut dyn GuestMemory, column: u64) -> u64 {
    crate::win32::x64::View::new_at(memory, &crate::win32::x64::LVCOLUMN, column).get(memory, 3)
}

pub(super) fn set_lvi(memory: &mut dyn GuestMemory, item: u32, index: usize, value: u32) {
    set_lvi_at(memory, u64::from(item), index, value);
}

pub(super) fn set_lvi_at(memory: &mut dyn GuestMemory, item: u64, index: usize, value: u32) {
    crate::win32::x64::View::new_at(memory, &crate::win32::x64::LVITEM, item).set(memory, index, value);
}

/// An LVITEM's lParam, pointer-sized: a 64-bit program's whole (at 40
/// in its layout, #2082).
pub(super) fn lvi_param_at(memory: &mut dyn GuestMemory, item: u64) -> u64 {
    crate::win32::x64::View::new_at(memory, &crate::win32::x64::LVITEM, item).get(memory, 8)
}

/// Set an LVITEM's lParam whole (#2082).
pub(super) fn set_lvi_param_at(memory: &mut dyn GuestMemory, item: u64, value: u64) {
    crate::win32::x64::View::new_at(memory, &crate::win32::x64::LVITEM, item).set_wide(memory, 8, value);
}

/// Write `value` into a caller buffer of `capacity` characters: UTF-16
/// for a W caller, the code page's for an A one; the characters written.
pub(super) fn put_text(memory: &mut dyn GuestMemory, va: u32, capacity: u32, value: &[u16], wide: bool) -> u32 {
    put_text_at(memory, u64::from(va), capacity, value, wide)
}

/// [`put_text`] into a buffer at a whole address (#2076).
pub(super) fn put_text_at(memory: &mut dyn GuestMemory, va: u64, capacity: u32, value: &[u16], wide: bool) -> u32 {
    if va == 0 || capacity == 0 {
        return 0;
    }
    if wide {
        let count = value.len().min(capacity as usize - 1);
        unicode::write_wide_at(memory, va, &value[..count], true);
        count as u32
    } else {
        let mut bytes = unicode::wide_to_ansi(value);
        bytes.truncate(capacity as usize - 1);
        let count = bytes.len();
        bytes.push(0);
        let _ = memory.write_bytes_at(va, &bytes);
        count as u32
    }
}

/// Tell the parent about a list view event (WM_NOTIFY with NMLISTVIEW).
pub(super) fn list_notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, item: i32, new_state: u32, old_state: u32) {
    notify_list(ctx, memory, hwnd, code, item, 0, new_state, old_state);
}

/// NM_CLICK, NM_DBLCLK, NM_RCLICK, LVN_ITEMACTIVATE (an
/// NMITEMACTIVATE), LVN_BEGINDRAG and LVN_BEGINRDRAG (an NMLISTVIEW) of
/// item `item` (-1: none) at client point `at` (ptAction); the parent's
/// answer.
pub(super) fn notify_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, item: i32, at: (i32, i32)) -> u32 {
    // A click's iSubItem is the column under it (`click_subitem`), the
    // double click's LVN_ITEMACTIVATE's too (#1526; lv1526 "rF Ud":
    // "NM_DBLCLK item 1 sub 1", "LVN_ITEMACTIVATE item 1 sub 1").
    let sub = if matches!(code, NM_CLICK | NM_DBLCLK | LVN_ITEMACTIVATE | crate::win32::header::NM_RCLICK) {
        let column = (view_of(ctx, hwnd) == LVS_REPORT).then(|| {
            let columns = with_list(ctx, hwnd, |list| list.columns.clone());
            report_layout(ctx, hwnd, &columns).column_at(at.0)
        });
        click_subitem(column, ctx.shared.borrow().uxtheme.themed)
    } else {
        0
    };
    notify_list_at(ctx, memory, hwnd, code, item, sub as u32, 0, 0, at, None)
}

/// NM_CLICK's iSubItem (NM_DBLCLK's and NM_RCLICK's too): in report
/// view (`column`: the column at the click's x, if any) the column
/// clicked, whether or not an item is under the click, and -1 past the
/// last column; 0 in the other views. Windows (#844: Server 2022 and
/// 2025, the MIRROR guest's run 50333635996), of a list with columns 60
/// and 80 wide: on an item's label 0, 0; on its row in the second
/// column -1, 1; below the rows there -1, 1 and in the first column
/// -1, 0; on its row past the columns -1, -1. Version 6 (`v6`) past the
/// columns 0 (#1526; lv1066.c round lv1526, run 51253222556, columns of
/// 100 and 80, x 210: version 5 "NM_CLICK item -1 sub -1", version 6
/// "item -1 sub 0").
pub(super) fn click_subitem(column: Option<Option<usize>>, v6: bool) -> i32 {
    match column {
        Some(Some(column)) => column as i32,
        Some(None) => if v6 { 0 } else { -1 },
        None => 0,
    }
}

/// What a press in the list is on.
pub(super) enum Pressed {
    Item(usize),
    Nothing,
    /// The report view's scroll bar, which stepped or paged.
    Scrolled,
}

/// The item under client point (x, y) pressed; in report view the
/// scroll bar's arrows step and its track pages.
pub(super) fn pressed_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, x: i32, y: i32) -> Pressed {
    let view = view_of(ctx, hwnd);
    // The other views' items are where LVM_HITTEST finds their parts,
    // not the rest of their cells (#1526; lv1066.c round lv1526, run
    // 51253222556, both versions: a list view's cell past its label's
    // text, "hit 1/1", and small icons right of the label, "hit -1/1",
    // select nothing).
    if view != LVS_REPORT {
        let (hit, _, flags) = hit_test(ctx, memory, hwnd, x, y, false);
        return if hit >= 0 && flags & 0xE != 0 { Pressed::Item(hit as usize) } else { Pressed::Nothing };
    }
    let header = rows_top(ctx, hwnd);
    let row_height = row_height(ctx, hwnd);
    let (top, total) = with_list(ctx, hwnd, |list| (list.top, list.items.len()));
    if y < header {
        return Pressed::Scrolled;
    }
    let index = top + ((y - header) / row_height) as usize;
    if index >= total {
        return Pressed::Nothing;
    }
    // Without LVS_EX_FULLROWSELECT (or LVS_OWNERDRAWFIXED) only the
    // item's checkbox, image and label's text are it: a press right of
    // the label or in another column is on no item (Wine's
    // LISTVIEW_HitTest with `select`, #776). With it the row's columns
    // are, not past them (#1526; lv1526 "rF" x 210 past columns of 100
    // and 80: "NM_CLICK item -1", nothing selected, both versions):
    // where LVM_HITTEST finds the item.
    if hit_test(ctx, memory, hwnd, x, y, false).0 == index as i32 { Pressed::Item(index) } else { Pressed::Nothing }
}

/// Whether a report view's whole row is its item, for pressing and hit
/// tests: LVS_EX_FULLROWSELECT or LVS_OWNERDRAWFIXED (Wine's
/// `is_fullrow`).
pub(super) fn full_row(ctx: &ApiContext, hwnd: u32) -> bool {
    let owner_draw = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.style & LVS_OWNERDRAWFIXED != 0);
    owner_draw || with_list(ctx, hwnd, |list| list.ex_style & LVS_EX_FULLROWSELECT != 0)
}

/// WM_NOTIFY with an NMLISTVIEW of item `item` (-1: none) and subitem
/// `sub` (LVN_COLUMNCLICK's column), in the process's layout; the
/// parent's answer.
#[allow(clippy::too_many_arguments)]
pub(super) fn notify_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, item: i32, sub: u32, new_state: u32, old_state: u32) -> u32 {
    notify_list_at(ctx, memory, hwnd, code, item, sub, new_state, old_state, (0, 0), None)
}

/// WM_NOTIFY with an NMLISTVIEW of item `item` whose lParam is `lparam`
/// (LVN_INSERTITEM's is 0, #1524), the rest 0; the parent's answer.
pub(super) fn notify_item_param(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, item: i32, lparam: u64) -> u32 {
    notify_list_at(ctx, memory, hwnd, code, item, 0, 0, 0, (0, 0), Some(lparam))
}

/// (The NMLISTVIEW's lParam the item's whole, #2082: on x64 at 56 of 64
/// bytes, iItem at 24, ptAction at 44.)
#[allow(clippy::too_many_arguments)]
fn notify_list_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, item: i32, sub: u32, new_state: u32, old_state: u32, at: (i32, i32), lparam: Option<u64>) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) => (window.parent, window.id),
        None => return 0,
    };
    if parent == 0 {
        return 0;
    }
    let lparam = if let Some(lparam) = lparam {
        lparam
    } else if item < 0 {
        0
    } else { with_list(ctx, hwnd, |list| list.items.get(item as usize).map(|i| i.lparam).unwrap_or(0)) };
    let x64 = memory.ptr_size() == 8;
    let size = crate::win32::x64::NMLISTVIEW.size(x64);
    let block = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::NMLISTVIEW, block);
    let changed = if matches!(code, LVN_ITEMCHANGED | LVN_ITEMCHANGING) { 8 } else { 0 };
    for (index, value) in [(0, hwnd), (1, id), (2, code), (4, item as u32), (5, sub), (6, new_state), (7, old_state), (8, changed), (9, at.0 as u32), (10, at.1 as u32)] {
        view.set(memory, index, value);
    }
    view.set_wide(memory, 11, lparam);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
    result
}

/// Send LVN_KEYDOWN (NMLVKEYDOWN: NMHDR, WORD wVKey, UINT flags).
pub(super) fn list_key_down(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, key: u32) {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return,
    };
    let x64 = memory.ptr_size() == 8;
    let header = crate::win32::x64::NMHDR.size(x64);
    let block = ctx.shared.borrow_mut().heap.alloc(header + 8).unwrap_or(0);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &vec![0u8; (header + 8) as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, LVN_KEYDOWN].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let _ = memory.write_bytes(block + header, &(key as u16).to_le_bytes());
    user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
}

/// LVN_ODSTATECHANGED (NMLVODSTATECHANGE: NMHDR, iFrom, iTo, uNewState,
/// uOldState): a virtual list's rows `from` to `to` changed state (#765).
pub(super) fn notify_od_state(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, (from, to): (usize, usize), new_state: u32, old_state: u32) {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return,
    };
    let header = crate::win32::x64::NMHDR.size(memory.ptr_size() == 8);
    let block = ctx.shared.borrow_mut().heap.alloc(header + 16).unwrap_or(0);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &vec![0u8; (header + 16) as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, LVN_ODSTATECHANGED].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    for (at, value) in [(0, from as u32), (4, to as u32), (8, new_state), (12, old_state)] {
        let _ = memory.write_u32(block + header + at, value);
    }
    user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
}

/// A plain NMHDR notification (LVN_MARQUEEBEGIN); the parent's answer.
pub(super) fn notify_hdr(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return 0,
    };
    let size = crate::win32::x64::NMHDR.size(memory.ptr_size() == 8);
    let block = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, code].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
    result
}

/// Version 6's undocumented code (#1525).
pub(super) const NM_CODE_189: u32 = -189i32 as u32;

/// The size of code -189's structure: the header, the DWORD, rounded up
/// to the pointer size.
pub(super) fn size_189(x64: bool) -> u32 {
    (crate::win32::x64::NMHDR.size(x64) + 4).next_multiple_of(if x64 { 8 } else { 4 })
}

/// Version 6's undocumented notification, code -189: the header and a
/// DWORD `kind` after it, the structure 16 bytes in 32-bit programs and
/// 32 in 64-bit ones (header, the DWORD, padding). Windows' list sends it
/// as a click's (or right click's) NM_CLICK (NM_RCLICK) of a check box's
/// state image is told, kind 1, and, with Ctrl alone held, for a click
/// on an item's image or label once the button is let go, before the
/// selection changes, kind 2 (lv1066.c round lv1525, Windows Server
/// 2025: only that DWORD after the header was the notification's own;
/// the rest of what the parent saw there was the stack's, in both
/// widths). The parent's answer does not matter. Only version 6.
pub(super) fn notify_189(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, kind: u32) {
    if !ctx.shared.borrow().uxtheme.themed {
        return;
    }
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return,
    };
    let x64 = memory.ptr_size() == 8;
    let header = crate::win32::x64::NMHDR.size(x64);
    let size = size_189(x64);
    let block = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
    if block == 0 {
        return;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let nmhdr = crate::win32::x64::View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, NM_CODE_189].into_iter().enumerate() {
        nmhdr.set(memory, field, value);
    }
    let _ = memory.write_u32(block + header, kind);
    user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    ctx.shared.borrow_mut().heap.free(block);
}

/// LVM_SETITEMSTATE of every row (-1) of a virtual list, as Windows'
/// (Wine's test_ownerdata): selecting them all keeps one range of all
/// the rows (#765); clearing a state clears it from the rows that have
/// it. The parent hears of it once, of row -1 (uNewState the state set,
/// uOldState LVIS_SELECTED when a deselection took some, LVIS_FOCUSED
/// when the focus went, the row that had it told first, #1243); deselecting with nothing selected is TRUE and
/// silent. The focus on every row, or a selection of every row of an
/// LVS_SINGLESEL list, is FALSE; other states on every row too, as a
/// virtual list keeps them only for the rows that have one.
pub(super) fn set_virtual_states(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, state: u32, mask: u32) -> u32 {
    let set = state & mask;
    if set & LVIS_FOCUSED != 0 || (set & LVIS_SELECTED != 0 && single_selection(ctx, hwnd)) || set & !LVIS_SELECTED != 0 {
        return 0;
    }
    let (old, notify, rows) = with_list(ctx, hwnd, |list| {
        let had_selection = list.items.selected_count() > 0;
        let mut old = 0;
        let mut rows = Vec::new();
        for (i, s) in list.items.states() {
            let rest = s & !LVIS_SELECTED & mask;
            old |= rest;
            if rest != 0 {
                let selected = s & LVIS_SELECTED;
                list.items.set_state(i, (s & !mask) | selected);
                rows.push((i, rest));
            }
        }
        if let Some((selected, count)) = list.items.selection_mut() {
            if mask & LVIS_SELECTED != 0 {
                if set & LVIS_SELECTED != 0 {
                    selected.clear();
                    selected.add(0, count);
                } else {
                    selected.clear();
                    if had_selection {
                        old |= LVIS_SELECTED;
                    }
                }
            }
        }
        (old, set != 0 || old != 0, rows)
    });
    // (Each row that lost a state but the selection told first: lv1243
    // "rW s-1=0/1" "1 0/1", then "-1 0/1".)
    for (row, lost) in rows {
        list_notify(ctx, memory, hwnd, LVN_ITEMCHANGED, row as i32, 0, lost);
        indent_after_change(ctx, memory, hwnd, row);
    }
    // (A deselection is told after LVN_ODCACHEHINT of the rows shown,
    // #2357.)
    if old & LVIS_SELECTED != 0 {
        hint_shown_rows(ctx, memory, hwnd);
    }
    if notify {
        list_notify(ctx, memory, hwnd, LVN_ITEMCHANGED, -1, set, old);
    }
    invalidate_control(ctx, hwnd);
    1
}

pub(super) fn invalidate_control(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

pub(super) fn client_size(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    ctx.shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|window| {
            let (l, t, r, b) = user::nc_insets(window);
            (window.width - l - r, window.height - t - b)
        })
        .unwrap_or((0, 0))
}
