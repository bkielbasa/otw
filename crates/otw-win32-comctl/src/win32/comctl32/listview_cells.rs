//! Where in their cells and in which cells version 5's large icons go
//! as they are arranged while an item shows a state image (#1271), with
//! the large images taken away (#1508) and held through a change of view
//! (#1509).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::gfx::Rect;

impl IconLayout {
    /// Version 5's large icons while an item shows a state image: how
    /// far right of their cells' left the items' points go at least (the
    /// lead), and the state images' width (`stated_cell`); (None, 0)
    /// otherwise. Each item, its point where it would be with none
    /// (`point_in`), goes as far right as item 0 needs for its state
    /// image to start no further left than the cell: left of its icon
    /// rectangle, and left of its label where that is the wider, check
    /// boxes counting 19 where they are narrower (16). Those that show
    /// none go there too, and the others whatever their labels.
    ///
    /// Windows Server 2025 and 2022 (`scripts/windows-oracle/lv1066.c`
    /// rounds lv1245 and lv1271, runs 50863640659 and 51222985404,
    /// `testdata/lv1245-windows.txt` and `lv1271-windows.txt`): "Vicon
    /// L32 C1" at 40 in cells of 50, 59, 60, 70, 75, 80, 90 and 100 (the
    /// icon rectangle 32..80, check boxes of 32), 44 in 120 (its own
    /// point there), 37 in 43 (an icon rectangle 42 wide, 32..74); "Vicon
    /// C1" (no images, a label 37 wide left of the icon) 37 in 43 to 70,
    /// the label 19..56 and the bounds from 3, but 40, 45 and 50, their
    /// own points, in 80, 90 and 100; "Vicon L16 C1" 29 in 43 to 70;
    /// "Vicon X16 I1 T" 34, a program's state list of 16 (the label from
    /// 16, the bounds from 0); "Vicon X48 I1 P4" all at 66 in cells of 90,
    /// item 0's alone showing one; "Vicon L32 C1 n P", item 0's label of
    /// two lines 70 wide, all at 51 in cells of 60.
    pub(super) fn stated_lead(&self, widths: &[i32]) -> (Option<i32>, i32) {
        let Some((state, _)) = self.large_state else { return (None, 0) };
        if self.view != LVS_ICON || self.themed || !self.stated.iter().any(|stated| *stated) {
            return (None, 0);
        }
        let room = if self.check_boxes { state.max(19) } else { state };
        let at = Rect::sized(0, 0, self.cell.0, self.cell.1);
        let point = self.point_in(at);
        // (Item 0's: "Item 20" to "Item 29", wider, go where "Item 0"
        // leaves room for.)
        let rects = self.item_at(0, point, widths.first().copied().unwrap_or(0));
        let icon = state - (rects.icon.left - point.0);
        let lead = if rects.label.left < rects.icon.left { icon.max(room - (rects.label.left - point.0)) } else { icon };
        (Some(lead), state)
    }
}

/// Version 6's small icons placed again (`place_small_again`) take their
/// place across (LVM_GETORIGIN x 0, `retake_small_left`) where the
/// widest item's bounds, 2 right of a point 2 right of the view's left,
/// and the view's 4 past them, reach the client's last 2 pixels:
/// `widest` and 10 more than the client is wide (#1264, the view past
/// the client as lv1358 has it, `small_view_left`).
///
/// Windows Server 2025 and 2022 (`scripts/windows-oracle/lv1066.c`
/// rounds lv1205 and lv1271, runs 50827234073 and 51222985404,
/// `testdata/lv1205v6-windows.txt` and `lv1271v6-windows.txt`), 30 items
/// in a client 129 wide: item 0's bounds 120 wide or more from 0 ("Vsmall
/// S32 X48", "S48 X32", "S16 X64" placed past where they were, "X48 S32"),
/// 112 or less from 2 ("Vsmall S24 X48", "S32 X40", "S16 X48").
pub(super) fn wide_small_flush(ctx: &ApiContext, hwnd: u32, layout: &IconLayout, widths: &[i32]) {
    let widest = (0..layout.places.len()).map(|index| layout.place_bounds(index, (0, 0), widths.get(index).copied().unwrap_or(0)).width()).max().unwrap_or(0);
    if widest + 10 > client_size(ctx, hwnd).0 {
        with_list(ctx, hwnd, |list| list.small_flush = true);
    }
}

/// The cell `at` as `arrange_icons` holds it against the one placed
/// before (that one's bounds, with its state image): as far right of
/// where it is as the item's state image is wide (`state`, 0 for an
/// item with none), so that bounds reaching into it no further across
/// than that leave it to the item, and bounds reaching down into the
/// next row take that row's cells from it.
///
/// Windows Server 2025 (`scripts/windows-oracle/lv1066.c` round lv1245,
/// run 50863640659, `testdata/lv1245-windows.txt`): "Vicon L32 C1 P",
/// check boxes of 32 and bounds 0 0 80 55 in cells of 60 x 40, two to a
/// row, at 40,2 100,2 40,82 100,82 40,162: item 1 takes the cell beside
/// item 0's bounds, which reach 20 into it, and the rows go every other
/// one, item 1's bounds (60..140 x 0..55) reaching the cells of the row
/// under it held from 32 and 92. With no state list ("Vicon L32 P",
/// lv1124, bounds 6 0 54 55) the cell is where it is and no row is
/// skipped: 14,2 74,2 14,42 74,42 14,82 (#1271).
pub(super) fn stated_cell(at: Rect, state: i32) -> Rect {
    at.offset(state, 0)
}

/// The large images a large icon is laid out with: the large list's
/// (`given`), else the size of the large list last given (`kept`, the
/// list's `image_rooms[0]`, (0, 0) for none), in both versions. Taken
/// away (LVSIL_NORMAL set to 0), the images' size stays for the points,
/// the bounds and each arrangement after, through changes of view too.
///
/// Windows Server 2025 and 2022 (`scripts/windows-oracle/lv1066.c`
/// rounds lv1125 and lv1508, runs 50810622124 and 51228686247,
/// `testdata/lv1125-windows.txt` and `lv1508-windows.txt`), version 5:
/// "Vicon L32 L0 T" at 21,2 21,152 (32 in cells of 75) with bounds 13 0
/// 61 55, not 37; "Vicon L32 L0 P R" 14,2 74,2 in cells of 60 x 40;
/// "Vicon L32 L0 P8" 5,2; "Vicon L48 L0 T" 21 in 91, "Vicon L48 L16 L0
/// T" 21 in 59 (the last list's); "Vicon L32 L0 Vsmall Vicon T" and
/// "Vsmall L32 L0 Vicon T" 21 (#1508). Version 6 the same (lv1124
/// "Vicon L32 L0" bounds 0 0 74 54, #1208).
pub(super) fn kept_large_images(given: Option<(i32, i32)>, kept: (i32, i32)) -> Option<(i32, i32)> {
    given.or(Some(kept).filter(|&size| size != (0, 0)))
}

/// Whether version 5's large icons held where they were (`hold_arrangement`)
/// stay held when the window's style sets the view `view` (WM_STYLECHANGED):
/// to large icons only what was held in large icons (`held`), from the
/// large icons themselves or through the list and report views; the
/// other views keep what they hold. Through small icons the items take
/// new places (`note_view`) and are arranged.
///
/// Windows Server 2025 and 2022 (`scripts/windows-oracle/lv1066.c`
/// rounds lv1124, lv1205 and lv1508, runs 50814177245, 50827234073 and
/// 51228686247), version 5: "Vicon L32 Vicon", "Vicon L32 Vreport
/// Vicon", "Vicon L32 Vlist Vicon", "Vicon L32 Vreport Vlist Vicon" and
/// "Vicon L32 C1 Vreport Vicon" stay in the cells of 43 (21,2 64,2 107,2
/// 21,45 64,45) with a spacing of 75, until T or LVM_ARRANGE ("Vicon L32
/// Vicon T" and "a" 21,2 21,152 21,302); "Vicon L32 Vsmall Vicon" at
/// 21,2 21,152 21,302 (#1509).
pub(super) fn held_through_view(view: u32, held: Option<u32>) -> bool {
    view != LVS_ICON || held == Some(LVS_ICON)
}

/// What stays held (`held`, `hold_arrangement`) after WM_SIZE in view
/// `view`: large icons held in large icons are let go by a size of the
/// window (`window`) other than the one they were held at (`at`), not
/// by the client area the bars of a change of view leave it ("Vicon L32
/// Vreport Vicon", `held_through_view`, #1509); small icons held stay
/// (#1319).
pub(super) fn held_after_size(held: Option<u32>, view: u32, at: Option<(i32, i32)>, window: Option<(i32, i32)>) -> Option<u32> {
    held.filter(|&held| held != view || view != LVS_ICON || at == window)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    /// Images of 32 placed as `arrange_icons` places them in cells of 60
    /// x 40, two to a row, `offset` right of the cell's left, with a state
    /// image `state` wide: each item's bounds from 8 and the state image
    /// left of its point to 40 right of it, 55 high; the points.
    fn arranged(offset: i32, state: i32) -> Vec<(i32, i32)> {
        let cell = |slot: i32| Rect::new(slot % 2 * 60, slot / 2 * 40, slot % 2 * 60 + 60, slot / 2 * 40 + 40);
        let (mut slot, mut before, mut points) = (0, None::<Rect>, Vec::new());
        for _ in 0..5 {
            while before.is_some_and(|shown| !stated_cell(cell(slot), state).intersect(&shown).is_empty()) {
                slot += 1;
            }
            let point = (cell(slot).left + offset, cell(slot).top + 2);
            before = Some(Rect::new(point.0 - 8 - state, point.1 - 2, point.0 + 40, point.1 + 53));
            points.push(point);
            slot += 1;
        }
        points
    }

    #[test]
    fn a_state_image_takes_the_rows_its_items_reach_not_the_cells_beside() {
        // lv1245 "Vicon L32 C1 P": bounds 0 0 80 55 at 40,2.
        assert_eq!(arranged(40, 32), [(40, 2), (100, 2), (40, 82), (100, 82), (40, 162)]);
        // lv1124 "Vicon L32 P": bounds 6 0 54 55 at 14,2.
        assert_eq!(arranged(14, 0), [(14, 2), (74, 2), (14, 42), (74, 42), (14, 82)]);
    }

    #[test]
    fn large_images_taken_away_leave_their_size() {
        // lv1508 "Vicon L32 L0 T": 32 in cells of 75, at 21.
        assert_eq!(kept_large_images(None, (32, 32)), Some((32, 32)));
        assert_eq!(kept_large_images(Some((16, 16)), (32, 32)), Some((16, 16)));
        // A list never given any: none ("Vicon" at 21 in 43).
        assert_eq!(kept_large_images(None, (0, 0)), None);
    }

    #[test]
    fn large_icons_held_stay_held_back_in_large_icons() {
        // lv1508 "Vicon L32 Vreport Vicon": held in large icons.
        assert!(held_through_view(LVS_ICON, Some(LVS_ICON)));
        // Small icons held, the view to large icons: arranged.
        assert!(!held_through_view(LVS_ICON, Some(LVS_SMALLICON)));
        assert!(!held_through_view(LVS_ICON, None));
        // ("Vsmall S16 Vreport Vsmall" stays.)
        assert!(held_through_view(LVS_REPORT, Some(LVS_SMALLICON)));
        assert!(held_through_view(LVS_SMALLICON, Some(LVS_SMALLICON)));
    }

    #[test]
    fn large_icons_held_go_with_a_size_of_the_window_not_of_the_client() {
        let at = Some((150, 120));
        // The bars of report view gone back in large icons: held.
        assert_eq!(held_after_size(Some(LVS_ICON), LVS_ICON, at, at), Some(LVS_ICON));
        // The window made another size: arranged.
        assert_eq!(held_after_size(Some(LVS_ICON), LVS_ICON, at, Some((400, 300))), None);
        // Small icons held stay through a size in large icons and their own.
        assert_eq!(held_after_size(Some(LVS_SMALLICON), LVS_ICON, at, Some((400, 300))), Some(LVS_SMALLICON));
        assert_eq!(held_after_size(Some(LVS_SMALLICON), LVS_SMALLICON, at, Some((400, 300))), Some(LVS_SMALLICON));
    }
}
