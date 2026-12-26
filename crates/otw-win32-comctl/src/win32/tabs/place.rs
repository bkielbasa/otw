//! Where what a tab shows lies in it: its image and its label.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Where a tab's image starts in its rectangle `rect`: the padding in,
/// but no less than 2 (#980, tabs980: with a padding of 0, 1 or 2 the
/// label's hit zone starts 3 past the tab's left, with 3 4, with 16 17).
fn image_start(tabs: &Tabs, rect: &Rect) -> i32 {
    rect.left + tabs.pads().0.max(2)
}

/// Whether the tabs are wider than they need: TCS_FIXEDWIDTH ones, and
/// those of a TCS_MULTILINE control's rows stretched to its width.
pub(super) fn stretched(style: u32, tabs: &Tabs, rects: &[Rect]) -> bool {
    let rows = rects.first().is_some_and(|first| rects.iter().any(|r| r.top != first.top));
    fixed_width(style, tabs).is_some() || (style & TCS_MULTILINE != 0 && style & (TCS_RAGGEDRIGHT | TCS_BUTTONS) == 0 && rows)
}

/// Where a tab's image and its label start in its rectangle `rect`: the
/// image after the padding, the label after it and one more padding; in
/// a tab wider than it needs (`stretched`) the two in the middle
/// (`classic::content_start`; tabs917's TCM_HITTEST: the label of a
/// TCS_FIXEDWIDTH tab 50 wide is 8 in for a text 36 wide, of one 54 wide
/// 10 in), but with TCS_FORCELABELLEFT at the padding as ever and with
/// TCS_FORCEICONLEFT the image there and the label in the middle of the
/// rest (#2304).
pub(super) fn starts(tabs: &Tabs, style: u32, tab: &Tab, rect: &Rect, label: i32, icon_width: i32, stretched: bool) -> (i32, i32) {
    let pad = tabs.pads().0;
    let image = tabs.image_list != 0 && tab.image >= 0;
    let lead = image_start(tabs, rect);
    let after = if image { icon_width + pad } else { 0 };
    if !stretched || style & TCS_FORCELABELLEFT != 0 {
        (lead, lead + after)
    } else if style & TCS_FORCEICONLEFT != 0 {
        (lead, classic::label_after_icon(rect.left, rect.right, if image { icon_width + 2 * pad } else { 0 }, label))
    } else {
        let start = classic::content_start(rect.left, rect.right, after + label);
        (start, start + after)
    }
}

/// The rectangles `starts` places a tab's image and label in: the tabs'
/// own (never the selected tab's grown one: what it shows starts where
/// it does in the others), and in a TCS_MULTILINE control's stretched
/// rows the tab as it was before its row's odd pixels were shared out,
/// one narrower for a tab that got one.
///
/// Windows (#2353; `scripts/windows-oracle/tab2353.c`, "stretched", run
/// 51931498941, comctl32 versions 5 and 6 alike): five tabs with images
/// in a control 300 wide, the first row's 82, 63 and 62 wide stretched
/// by 29 each and the first two by one more to 2..114, 114..207 and
/// 207..298: TCM_HITTEST has their images from 23, 135 and 228 (one
/// past where they are drawn: 22, 134, 227), the middles of tabs 111, 92
/// and 91 wide; in a control 303 wide the tab 2..129 (85 and 41, and one
/// more) has its image at 28 as the one 2..127 of 300 has.
pub(super) fn inner(ctx: &ApiContext, hwnd: u32, tabs: &Tabs, rects: &[Rect]) -> Vec<Rect> {
    let style = style(ctx, hwnd);
    if style & TCS_MULTILINE == 0 || style & (TCS_RAGGEDRIGHT | TCS_FIXEDWIDTH | TCS_BUTTONS) != 0 {
        return rects.to_vec();
    }
    let client = client_width(ctx, hwnd);
    let odd = rows::odd(&natural(ctx, hwnd, tabs), &rows::Shape { start: 2, limit: client - 2, gap: 0, justify: true });
    rects.iter().zip(odd).map(|(rect, odd)| Rect::new(rect.left, rect.top, rect.right - i32::from(odd), rect.bottom)).collect()
}
