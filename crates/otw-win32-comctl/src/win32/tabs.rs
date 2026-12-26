//! The tab control (`SysTabControl32`), a property sheet's too (#732): a row of
//! tabs along the top, each with a label, an image index and an
//! application value. Owner-drawn tab controls (`TCS_OWNERDRAWFIXED`) have
//! their parent draw each tab through WM_DRAWITEM; the others are drawn
//! here. Selecting a tab with the mouse sends TCN_SELCHANGING and
//! TCN_SELCHANGE. TCITEM is read in the process's layout.
//!
//! Tabs that do not fit in the one row are scrolled (#917): the control
//! makes an up-down child (`msctls_updown32`, UDS_HORZ, id 1) at its
//! right end, whose position is the first tab shown; its UDN_DELTAPOS is
//! handed on to the control's parent, and its WM_HSCROLL
//! (SB_THUMBPOSITION), or a program's own, scrolls the tabs. A tab
//! selected out of view is brought into it. What Windows does is
//! measured: `scripts/windows-oracle/tabs917.c`, kept as
//! `testdata/tabs917-windows.txt` (Windows Server 2022 and 2025,
//! comctl32 version 5, run 50482346371).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    gdi::{self, sys_color},
    gfx::Rect,
    unicode, user,
    x64::{Layout, View, F},
    ApiContext, GuestMemory,
};

/// TCITEM: mask, dwState, dwStateMask, pszText, cchTextMax, iImage, lParam.
const TCITEM: Layout = Layout::new(&[F::D, F::D, F::D, F::P, F::D, F::D, F::P]);

const TCIF_TEXT: u32 = 0x1;
const TCIF_IMAGE: u32 = 0x2;
const TCIF_PARAM: u32 = 0x8;
const TCIF_STATE: u32 = 0x10;

const TCS_FLATBUTTONS: u32 = 0x0008;
const TCS_BOTTOM: u32 = 0x0002;
const TCS_BUTTONS: u32 = 0x0100;
const TCS_VERTICAL: u32 = 0x0080;
const TCS_MULTILINE: u32 = 0x0200;
const TCS_FIXEDWIDTH: u32 = 0x0400;
const TCS_FORCELABELLEFT: u32 = 0x0020;
const TCS_FORCEICONLEFT: u32 = 0x0010;
const TCS_FOCUSNEVER: u32 = 0x8000;
const TCS_OWNERDRAWFIXED: u32 = 0x2000;

const TCN_SELCHANGE: u32 = -551i32 as u32;
const TCN_SELCHANGING: u32 = -552i32 as u32;
const WM_NOTIFY: u32 = 0x004E;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_HSCROLL: u32 = 0x0114;
const SB_THUMBPOSITION: u32 = 4;

/// The up-down that scrolls the tabs: 40 x 20 at the control's client
/// right, its bottom 2 above the tabs' (Windows, tabs917: "up-down shown
/// at 80,0..120,20" for tabs 2..22 high, "80,10..120,30" for 2..32),
/// WS_CHILD | WS_VISIBLE | UDS_HORZ, id 1.
const SCROLL_WIDTH: i32 = 40;
const SCROLL_HEIGHT: i32 = 20;
const SCROLL_STYLE: u32 = 0x5000_0000 | crate::win32::updown::UDS_HORZ;
const SCROLL_ID: u32 = 1;

/// Space either side of a label, and above and below it: the padding a
/// control starts with (TCM_SETPADDING's).
const PADDING: i32 = 6;
const PADDING_Y: i32 = 3;
/// A tab's height over its font's, and over its images', for a vertical
/// padding `y`: twice the padding (no less than 2) less 1, and less 3
/// (#968: Windows, `scripts/windows-oracle/tabs968.c`, run 50496630221,
/// kept as `testdata/tabs968-windows.txt`: 21 in the default font, 16
/// high; 18 in DEFAULT_GUI_FONT, 13; 35 with images 32 high; #980,
/// `tabs980.c`, run 50504304986, `testdata/tabs980-windows.txt`: in
/// DEFAULT_GUI_FONT 16 high for a padding of 0, 1 or 2, 18 for 3, 20 for
/// 4, 36 for 12; with images 16 high 17 for 0, 23 for 5).
fn over_font(y: i32) -> i32 {
    2 * y.max(2) - 1
}
fn over_image(y: i32) -> i32 {
    2 * y.max(2) - 3
}
/// A TCS_FIXEDWIDTH tab's width without TCM_SETITEMSIZE (96 in the
/// default font, DEFAULT_GUI_FONT and Tahoma 8 and 18).
const FIXED_WIDTH: i32 = 96;
/// The least width of a tab: this many of its font's average character
/// widths and the padding either side (54 in the default font, 7 wide;
/// 42 in DEFAULT_GUI_FONT, 5; 36, 78 and 120 for 4, 11 and 18).
const MIN_WIDTH_CHARS: i32 = 6;
/// The space between TCS_BUTTONS buttons, and with TCS_FLATBUTTONS; a
/// button is this much higher than a tab.
const BUTTON_GAP: i32 = 3;
const FLAT_BUTTON_GAP: i32 = 10;
const BUTTON_OVER_TAB: i32 = 3;
/// The display area is this far in from the client area's sides.
const DISPLAY_INSET: i32 = 4;
const TCS_RAGGEDRIGHT: u32 = 0x0800;
const TCN_KEYDOWN: u32 = -550i32 as u32;
const TCN_FOCUSCHANGE: u32 = -554i32 as u32;
const NM_CLICK: u32 = -2i32 as u32;
const NM_RELEASEDCAPTURE: u32 = -16i32 as u32;
const WM_LBUTTONUP: u32 = 0x0202;

mod classic;
mod rows;
#[cfg(test)]
mod tests_2222;
#[cfg(test)]
mod tests_2304;

#[derive(Clone, Debug, Default)]
struct Tab {
    /// The label, as UTF-16 (a W program's names whole, #708).
    text: Vec<u16>,
    image: i32,
    lparam: u64,
    state: u32,
}

#[derive(Clone, Debug)]
pub struct Tabs {
    tabs: Vec<Tab>,
    current: i32,
    focus: i32,
    /// The TCS_BUTTONS button the left mouse button went down on.
    pressed: Option<usize>,
    image_list: u32,
    /// TCM_SETITEMSIZE: width (fixed-width tabs; 96 at first, which is
    /// what the first TCM_SETITEMSIZE answers in every style) and height.
    item_size: (i32, i32),
    /// TCM_SETMINTABWIDTH's minimum (None: the font's, as at first), and
    /// whether the font's is in use (-1 was set).
    min_width: Option<i32>,
    min_default: bool,
    extended: u32,
    /// TCM_SETPADDING: space either side of a label (and above it).
    padding: (i32, i32),
    /// The padding the tabs are laid out with (#980): TCM_SETPADDING
    /// only keeps a padding for later. Inserting or deleting a tab lays
    /// the tabs out again with its horizontal padding (`laid_pad`), and a
    /// new font, label, image list or least width works out the least
    /// width and the height again with both (`recalc_pad`); TCM_SETPADDING
    /// itself changes nothing. Comctl32 version 5 works TCM_SETMINTABWIDTH
    /// out when the tabs are next asked for (`recalc_pending`), with the
    /// padding there is then, version 6 at once.
    laid_pad: i32,
    recalc_pad: (i32, i32),
    recalc_pending: bool,
    /// The first tab shown, while the tabs are scrolled (#917), and the
    /// one the tabs were last laid out from (#969).
    first: usize,
    laid_first: usize,
    /// The up-down that scrolls them (0: never needed yet), and whether
    /// it is shown: it is hidden, not destroyed, when the tabs fit again.
    updown: u32,
    scrolling: bool,
    /// The tab under the pointer, in a themed program (TIS_HOT, #488).
    hot: Option<usize>,
    /// The tabs selected since the rows of a TCS_MULTILINE control were
    /// last laid out, oldest first, each once (#2304, `rows::steps`).
    picked: Vec<usize>,
}

impl Default for Tabs {
    fn default() -> Self {
        Self { tabs: Vec::new(), current: -1, focus: -1, pressed: None, image_list: 0, item_size: (FIXED_WIDTH, 0),min_width: None, min_default: true, extended: 0, padding: (PADDING, PADDING_Y), laid_pad: PADDING, recalc_pad: (PADDING, PADDING_Y), recalc_pending: false, first: 0, laid_first: 0, updown: 0, scrolling: false, hot: None, picked: Vec::new() }
    }
}

fn with_tabs<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut Tabs) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().tab_controls.entry(hwnd).or_default())
}

impl Tabs {
    /// The horizontal padding the tabs are laid out with and the padding
    /// their least width and height were worked out with (a version 5
    /// TCM_SETMINTABWIDTH not yet worked out: the padding now).
    fn pads(&self) -> (i32, (i32, i32)) {
        if self.recalc_pending {
            (self.padding.0, self.padding)
        } else {
            (self.laid_pad, self.recalc_pad)
        }
    }

    /// The tabs laid out again (a tab inserted or deleted).
    fn relay(&mut self) {
        self.laid_pad = self.padding.0;
        self.picked.clear();
    }

    /// The rows from the display area outwards, as `rows::steps` has
    /// them: the tabs selected since they were laid out, then the one
    /// selected now.
    fn picks(&self) -> Vec<usize> {
        let mut picks = self.picked.clone();
        if let Ok(current) = usize::try_from(self.current) {
            picks.retain(|&tab| tab != current);
            picks.push(current);
        }
        picks
    }

    /// The selection as it is kept among the tabs selected (after
    /// `current` changed).
    fn pick(&mut self) {
        self.picked = self.picks();
    }

    /// The least width and height worked out again, and the tabs laid
    /// out (a new font, label, image list or least width).
    fn recalc(&mut self) {
        self.recalc_pad = self.padding;
        self.laid_pad = self.padding.0;
        self.recalc_pending = false;
        self.picked.clear();
    }

    /// A version 5 TCM_SETMINTABWIDTH worked out, as the tabs are asked
    /// for (TCM_GETITEMRECT, TCM_HITTEST, a paint, a click, a key): the
    /// tabs968 probe's TCM_SETMINTABWIDTH -1 then TCM_SETPADDING 0, 0 left
    /// tabs without padding, 42 wide in the default font and 19 high, and
    /// later paddings changed nothing.
    fn settle(&mut self) {
        if self.recalc_pending {
            self.recalc();
        }
    }
}

fn style(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map(|w| w.style).unwrap_or(0)
}

/// The control's font's height and average character width, as
/// GetTextMetrics has them; the System font's (16, 7) for a control
/// given none, as Windows' (tabs917: "the font 16 high").
fn font_metrics(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
    let shared = ctx.shared.borrow();
    let font = shared.gui.window(hwnd).map_or(0, |w| w.font);
    if let Some(truetype) = crate::win32::ttfont::handle_font(&shared, font) {
        let tm = truetype.text_metrics();
        return (tm.height, tm.average_width);
    }
    let face = if font == 0 {
        gdi::LogFont { height: 16, width: 0, escapement: 0, weight: 700, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"System".to_vec() }.face()
    } else {
        shared.gdi.font(font).face()
    };
    (face.height, face.average_width())
}

/// The least width of a tab in the control's font with a horizontal
/// padding `pad` (TCM_SETMINTABWIDTH's first answer with 6).
fn default_min_width(ctx: &ApiContext, hwnd: u32, pad: i32) -> i32 {
    MIN_WIDTH_CHARS * font_metrics(ctx, hwnd).1 + 2 * pad
}

/// A tab's height: TCM_SETITEMSIZE's, else the font's and 5, or the
/// images' and 3 when that is more (with the padding the control starts
/// with; `over_font`).
fn tab_height(ctx: &ApiContext, hwnd: u32, tabs: &Tabs) -> i32 {
    if tabs.item_size.1 > 0 {
        return tabs.item_size.1;
    }
    let y = tabs.pads().1 .1;
    let image = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&tabs.image_list).map_or(0, |list| list.height);
    (font_metrics(ctx, hwnd).0 + over_font(y)).max(if tabs.image_list != 0 { image + over_image(y) } else { 0 })
}

/// Where the tabs start down: 2, or with TCS_BOTTOM 2 above the client
/// area's bottom (#969: "TCS_BOTTOM, 120 x 60: tabs 2,37..56,58").
fn tab_top(ctx: &ApiContext, hwnd: u32, height: i32) -> i32 {
    let (style, client) = {
        let shared = ctx.shared.borrow();
        shared.gui.window(hwnd).map_or((0, 0), |w| (w.style, user::client_size(w).1))
    };
    if style & TCS_BOTTOM != 0 && style & TCS_BUTTONS == 0 { client - 2 - height } else { 2 }
}

/// A TCS_FIXEDWIDTH tab's width: TCM_SETITEMSIZE's, 96 until it is sent;
/// a width of 0 makes tabs 0 wide (tab2222, "sizes fixed width": after
/// TCM_SETITEMSIZE 0 "2,2,2,23 2,2,2,23 2,2,2,23").
fn fixed_width(style: u32, tabs: &Tabs) -> Option<i32> {
    (style & TCS_FIXEDWIDTH != 0).then(|| tabs.item_size.0.max(0))
}

/// Each label's width in the control's font.
fn label_widths(ctx: &ApiContext, hwnd: u32, tabs: &Tabs) -> Vec<i32> {
    let (font, draw_text) = {
        let shared = ctx.shared.borrow();
        (shared.gui.window(hwnd).map(|w| w.font).unwrap_or(0), shared.uxtheme.themed)
    };
    // A label is as wide as GetTextExtentPoint32W measures it in the
    // control's font (TrueType, or the bitmap face with what it lacks
    // linked); comctl32 version 6 draws it with DrawText and sizes the
    // tab by DT_CALCRECT's width, a kerned line's (#866: LABELS guest,
    // run 50367668728: "AVATAR To office" in DejaVu Sans 16, a tab 148
    // wide in version 5 and 140 in version 6, the padding 12 in both).
    // (A control given no font has the System font, 16 high and bold, in
    // both versions: tab2222, "font 'System' height 16 weight 700",
    // "General" with an image a tab 85 wide and "Advanced settings" 131;
    // #2238.)
    tabs.tabs
        .iter()
        .map(|tab| {
            if font == 0 && !crate::win32::ttfont::beyond_bitmap(&tab.text) {
                return crate::win32::gfx::system_face().text_width(&unicode::wide_to_ansi(&tab.text));
            }
            match draw_text.then(|| crate::win32::gdi::font_draw_text_width(ctx, font, &tab.text)).flatten() {
                Some(width) => width,
                None => crate::win32::ttfont::font_text_width(ctx, font, &tab.text),
            }
        })
        .collect()
}

/// A tab's height as it is laid out: a TCS_BUTTONS button is 3 higher
/// than a tab, but as high as TCM_SETITEMSIZE says when it says (tab2222,
/// "sizes buttons": 24 high, then "80 x 28: 2,0,56,28").
fn row_height(ctx: &ApiContext, hwnd: u32, tabs: &Tabs) -> i32 {
    let height = tab_height(ctx, hwnd, tabs);
    if style(ctx, hwnd) & TCS_BUTTONS != 0 && tabs.item_size.1 <= 0 {
        height + BUTTON_OVER_TAB
    } else {
        height
    }
}

/// How many rows of tabs there are (TCM_GETROWCOUNT): none without tabs.
fn row_count(ctx: &ApiContext, hwnd: u32, tabs: &Tabs) -> i32 {
    let mut tops: Vec<i32> = places(ctx, hwnd, tabs).iter().map(|r| r.top).collect();
    tops.sort_unstable();
    tops.dedup();
    tops.len() as i32
}

/// What the tabs take of the client area above the display area (below
/// it with TCS_BOTTOM), and what is left free at the other three sides:
/// 4 at each side, and the rows of tabs; buttons are 3 apart and their
/// rows end 1 above the display area. Windows (tab2222, a control 300 x
/// 150): "display 4,4,296,146" without tabs, "4,25,296,146" with one row
/// 21 high, "4,46,296,146" with two and "4,88,296,146" with four;
/// buttons 24 high "4,28,296,146", in two rows "4,55,296,146", in four
/// "4,109,296,146"; TCS_BOTTOM "4,4,296,125" and in two rows
/// "4,4,296,104".
fn strip(ctx: &ApiContext, hwnd: u32, tabs: &Tabs) -> (i32, i32) {
    let rows = row_count(ctx, hwnd, tabs);
    let height = row_height(ctx, hwnd, tabs);
    let taken = if rows == 0 {
        DISPLAY_INSET
    } else if style(ctx, hwnd) & TCS_BUTTONS != 0 {
        rows * (height + BUTTON_GAP) + 1
    } else {
        rows * height + DISPLAY_INSET
    };
    (taken, DISPLAY_INSET)
}

/// The display area in a control whose client area is `client`
/// (TCM_ADJUSTRECT, FALSE), or the client area for a display area
/// (TRUE).
fn adjusted(ctx: &ApiContext, hwnd: u32, tabs: &Tabs, r: Rect, larger: bool) -> Rect {
    let (taken, inset) = strip(ctx, hwnd, tabs);
    let style = style(ctx, hwnd);
    let (above, below) = if style & TCS_BOTTOM != 0 && style & TCS_BUTTONS == 0 { (inset, taken) } else { (taken, inset) };
    if larger {
        Rect::new(r.left - inset, r.top - above, r.right + inset, r.bottom + below)
    } else {
        Rect::new(r.left + inset, r.top + above, r.right - inset, r.bottom - below)
    }
}

/// Each tab's rectangle were the tabs not scrolled, left to right along
/// the top: the label in the control's font, the padding either side,
/// and the image; no narrower than the least width. TCS_BUTTONS buttons
/// start at the top, 3 higher than tabs and 3 apart (TCS_FLATBUTTONS:
/// 10). Windows (#968, tabs968: labels 8, 44 and 128 wide in the
/// default font make tabs 54, 56 and 140 wide and 21 high).
fn places(ctx: &ApiContext, hwnd: u32, tabs: &Tabs) -> Vec<Rect> {
    let style = style(ctx, hwnd);
    let widths = label_widths(ctx, hwnd, tabs);
    let height = tab_height(ctx, hwnd, tabs);
    let icon_width = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&tabs.image_list).map_or(16, |list| list.width);
    let (pad, recalc_pad) = tabs.pads();
    let least = match tabs.min_width {
        Some(least) if !tabs.min_default => least.max(0),
        _ => default_min_width(ctx, hwnd, recalc_pad.0),
    };
    let buttons = style & TCS_BUTTONS != 0;
    let (top, height, gap) = if buttons {
        (0, row_height(ctx, hwnd, tabs), if style & TCS_FLATBUTTONS != 0 { FLAT_BUTTON_GAP } else { BUTTON_GAP })
    } else {
        (tab_top(ctx, hwnd, height), height, 0)
    };
    let natural: Vec<i32> = tabs
        .tabs
        .iter()
        .zip(widths)
        .map(|(tab, label)| {
            fixed_width(style, tabs).unwrap_or_else(|| {
                // An image takes its width and one more padding (the
                // label's padding either side, and between image and label).
                let image = if tabs.image_list != 0 && tab.image >= 0 { icon_width + pad } else { 0 };
                (label + 2 * pad + image).max(least)
            })
        })
        .collect();
    if style & TCS_MULTILINE != 0 {
        // Rows of tabs (#2238, `rows`): the selected tab's row next to
        // the display area; rows of buttons from the top, 3 apart, and
        // from the client area's left.
        let (client, client_height) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), user::client_size);
        let shape = rows::Shape { start: if buttons { 0 } else { 2 }, limit: client - 2, gap, justify: style & (TCS_RAGGEDRIGHT | TCS_FIXEDWIDTH) == 0 };
        let (laid, edges) = rows::laid(&natural, &shape);
        let steps = rows::steps(&laid, &if buttons { Vec::new() } else { tabs.picks() });
        let count = laid.len() as i32;
        let mut rects = vec![Rect::new(0, 0, 0, 0); natural.len()];
        for (row, (tabs_of, step)) in laid.iter().zip(steps).enumerate() {
            let from_edge = count - 1 - step as i32;
            let y = if buttons {
                row as i32 * (height + BUTTON_GAP)
            } else if style & TCS_BOTTOM != 0 {
                client_height - 2 - height - from_edge * height
            } else {
                2 + from_edge * height
            };
            for &index in &tabs_of.tabs {
                rects[index] = Rect::new(edges[index].0, y, edges[index].1, y + height);
            }
        }
        return rects;
    }
    let mut x = 2;
    natural
        .into_iter()
        .map(|width| {
            let rect = Rect::new(x, top, x + width, top + height);
            x += width + gap;
            rect
        })
        .collect()
}

/// Each tab's rectangle (TCM_GETITEMRECT): its place, moved left while
/// the tabs are scrolled so that the first one shown starts at 2 (#917:
/// six tabs 54 wide scrolled by one, "tabs -52,2..2,22 2,2..56,22 ...").
fn rects(ctx: &ApiContext, hwnd: u32, tabs: &Tabs) -> Vec<Rect> {
    let mut rects = places(ctx, hwnd, tabs);
    let by = if tabs.scrolling { rects.get(tabs.laid_first).map_or(0, |r| r.left - 2) } else { 0 };
    for rect in &mut rects {
        rect.left -= by;
        rect.right -= by;
    }
    rects
}

/// The last tab that can be the first one shown, when the tabs need
/// scrolling in a client area `width` wide (None: they fit). They need
/// it when the last one's end is at or past the client area's (three
/// tabs ending at 152: an up-down in a control 152 wide, none in one
/// 153 wide), and can scroll until the last one ends left of the up-down
/// (six tabs 54 wide: "range 0..5" in 120, "0..4" in 200, "0..3" in 250,
/// "0..2" in 300).
fn scroll_range(places: &[Rect], width: i32) -> Option<usize> {
    let end = places.last()?.right;
    if end < width {
        return None;
    }
    let room = width - SCROLL_WIDTH;
    Some(places.iter().position(|r| end - (r.left - 2) <= room).unwrap_or(places.len() - 1))
}

/// The first tab to show so that tab `selected` is in view, from
/// `first`: itself when it is before the first one; else the tabs
/// scrolled on by as few as bring its end left of the up-down (six tabs
/// 54 wide in a control 200 wide, from the start: tab 1 stays, tab 2
/// scrolls by one, tab 4 by three; going back from the end, tab 4 stays
/// and tab 3 becomes the first).
fn first_showing(places: &[Rect], first: usize, selected: usize, width: i32) -> usize {
    if selected <= first {
        return selected;
    }
    let room = width - SCROLL_WIDTH;
    (first..selected).find(|&k| places[selected].right - (places[k].left - 2) <= room).unwrap_or(selected)
}

fn client_width(ctx: &ApiContext, hwnd: u32) -> i32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| user::client_size(w).0)
}

/// Keep the up-down in step with the tabs and the control's size (#917):
/// made the first time the tabs do not fit (not with TCS_MULTILINE or
/// TCS_BUTTONS), put at the client area's right end, its range the tabs
/// that can be first; hidden where it was when they fit again.
///
/// The tabs are laid out from the first tab shown as it was, and only
/// then is it brought into the new range, so that after tabs past the
/// range are deleted or the control is made wider the rectangles keep
/// the old scroll (none when that tab is gone) until the next change,
/// as Windows' do (#969: tabs917, "scrolled by 3, then tabs deleted from
/// the end, then the control made wider"). When they fit again after a
/// resize (`sized`) the first tab shown and the up-down's position go
/// back to 0; after a deletion both stay, and the tabs scroll from
/// there when they no longer fit.
fn sync_scroll(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, sized: bool) {
    use crate::win32::updown::{UDM_SETPOS32, UDM_SETRANGE32};
    if ctx.shared.borrow().gui.window(hwnd).is_none() {
        return;
    }
    let tabs = with_tabs(ctx, hwnd, |t| t.clone());
    let width = client_width(ctx, hwnd);
    // (One row of buttons scrolls as tabs do: tab2222, "scrolled buttons",
    // six in a control 200 wide, "child msctls_updown32 id 1 at
    // 160,4,200,24"; #2238. Six TCS_FIXEDWIDTH buttons in a control 120
    // x 28 had none, tabs917: "TCS_BUTTONS, 120 x 28: ... no up-down";
    // the two measured cases differ in TCS_FIXEDWIDTH and in the
    // control's height, and it is the style that is taken to tell here.)
    let flags = style(ctx, hwnd);
    let fixed_buttons = flags & (TCS_BUTTONS | TCS_FIXEDWIDTH) == TCS_BUTTONS | TCS_FIXEDWIDTH;
    let range = if flags & TCS_MULTILINE != 0 || fixed_buttons { None } else { scroll_range(&places(ctx, hwnd, &tabs), width) };
    let mut updown = if ctx.shared.borrow().gui.window(tabs.updown).is_some_and(|w| w.parent == hwnd) { tabs.updown } else { 0 };
    with_tabs(ctx, hwnd, |t| t.laid_first = t.first);
    let Some(last) = range else {
        if updown != 0 && tabs.scrolling {
            user::show_window(ctx, memory, updown, 0);
        }
        with_tabs(ctx, hwnd, |t| {
            t.scrolling = false;
            if sized {
                t.first = 0;
            }
            t.updown = updown;
        });
        if sized && updown != 0 {
            user::send(ctx, memory, updown, UDM_SETPOS32, 0, 0);
        }
        return;
    };
    // At the client area's right, its bottom 2 above the tabs' bottom;
    // with TCS_BOTTOM its top 2 under their top ("TCS_BOTTOM, 120 x 60:
    // tabs 2,37..56,58 ...; up-down shown at 80,39..120,59").
    let height = row_height(ctx, hwnd, &tabs);
    let y = if style(ctx, hwnd) & (TCS_BOTTOM | TCS_BUTTONS) == TCS_BOTTOM { tab_top(ctx, hwnd, height) + 2 } else { height - SCROLL_HEIGHT };
    let x = width - SCROLL_WIDTH;
    if updown == 0 {
        let params = user::CreateParams { class: "msctls_updown32".into(), style: SCROLL_STYLE, parent: hwnd, x, y, width: SCROLL_WIDTH, height: SCROLL_HEIGHT, menu: SCROLL_ID, ..Default::default() };
        updown = user::create_window(ctx, memory, params);
        if updown == 0 {
            return;
        }
    } else {
        // SWP_NOZORDER | SWP_NOACTIVATE, then SW_SHOWNA.
        user::set_window_pos(ctx, memory, updown, 0, x, y, SCROLL_WIDTH, SCROLL_HEIGHT, 0x14);
        if !tabs.scrolling {
            user::show_window(ctx, memory, updown, 8);
        }
    }
    let first = tabs.first.min(last);
    with_tabs(ctx, hwnd, |t| {
        t.updown = updown;
        t.scrolling = true;
        t.first = first;
    });
    user::send(ctx, memory, updown, UDM_SETRANGE32, 0, last as u32);
    user::send(ctx, memory, updown, UDM_SETPOS32, 0, first as u32);
}

/// Scroll the tabs so that `first` is the first one shown, the up-down
/// told.
fn scroll_to(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, first: usize) {
    let updown = with_tabs(ctx, hwnd, |t| {
        t.first = first;
        t.laid_first = first;
        t.updown
    });
    user::send(ctx, memory, updown, crate::win32::updown::UDM_SETPOS32, 0, first as u32);
    invalidate(ctx, hwnd);
}

/// Bring the selected tab into view (a click, a key, TCM_SETCURSEL).
fn show_selected(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let current = with_tabs(ctx, hwnd, |t| t.current);
    show_tab(ctx, memory, hwnd, current);
}

/// Bring tab `shown` into view: the selected one, or the button with the
/// focus, which TCM_SETCURFOCUS and the arrows move without selecting
/// (tab2222, "scrolled buttons").
fn show_tab(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, shown: i32) {
    let tabs = with_tabs(ctx, hwnd, |t| t.clone());
    if !tabs.scrolling || shown < 0 {
        return;
    }
    let places = places(ctx, hwnd, &tabs);
    let selected = shown as usize;
    if selected >= places.len() {
        return;
    }
    let first = first_showing(&places, tabs.first, selected, client_width(ctx, hwnd));
    if first != tabs.first {
        scroll_to(ctx, memory, hwnd, first);
    }
}

/// Where a tab's image starts in its rectangle `rect`: the padding in,
/// but no less than 2 (#980, tabs980: with a padding of 0, 1 or 2 the
/// label's hit zone starts 3 past the tab's left, with 3 4, with 16 17).
fn image_start(tabs: &Tabs, rect: &Rect) -> i32 {
    rect.left + tabs.pads().0.max(2)
}

/// Whether the tabs are wider than they need: TCS_FIXEDWIDTH ones, and
/// those of a TCS_MULTILINE control's rows stretched to its width.
fn stretched(style: u32, tabs: &Tabs, rects: &[Rect]) -> bool {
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
fn starts(tabs: &Tabs, style: u32, tab: &Tab, rect: &Rect, label: i32, icon_width: i32, stretched: bool) -> (i32, i32) {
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

/// A TCITEM's text (LPSTR_TEXTCALLBACK, -1: none kept), at its whole
/// address: a 64-bit program's may be above 4 GiB (#2076).
fn read_text(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if va == 0 || va as u32 == u32::MAX {
        return Vec::new();
    }
    if wide {
        unicode::read_wstr_at(memory, va)
    } else {
        unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, va))
    }
}

/// What a TCITEM at `info` (whole, #2076) sets in `tab`.
fn apply(memory: &mut dyn GuestMemory, tab: &mut Tab, info: u64, wide: bool) {
    let v = View::new_at(memory, &TCITEM, info);
    let mask = v.get32(memory, 0);
    if mask & TCIF_TEXT != 0 {
        let text = v.get(memory, 3);
        tab.text = read_text(memory, text, wide);
    }
    if mask & TCIF_IMAGE != 0 {
        tab.image = v.get32(memory, 5) as i32;
    }
    if mask & TCIF_PARAM != 0 {
        tab.lparam = v.get(memory, 6);
    }
    if mask & TCIF_STATE != 0 {
        let state_mask = v.get32(memory, 2);
        tab.state = (tab.state & !state_mask) | (v.get32(memory, 1) & state_mask);
    }
}

/// `tab` into the TCITEM at `info`, as its mask asks; the TCITEM and its
/// buffer whole (#2076).
fn fill(memory: &mut dyn GuestMemory, tab: &Tab, info: u64, wide: bool) {
    let v = View::new_at(memory, &TCITEM, info);
    let mask = v.get32(memory, 0);
    if mask & TCIF_TEXT != 0 {
        let (buffer, capacity) = (v.get(memory, 3), v.get32(memory, 4) as usize);
        if buffer != 0 && capacity > 0 {
            if wide {
                let mut units = tab.text.clone();
                units.truncate(capacity - 1);
                unicode::write_wide_at(memory, buffer, &units, true);
            } else {
                let mut bytes = unicode::wide_to_ansi(&tab.text);
                bytes.truncate(capacity - 1);
                bytes.push(0);
                let _ = memory.write_bytes_at(buffer, &bytes);
            }
        }
    }
    if mask & TCIF_IMAGE != 0 {
        v.set(memory, 5, tab.image as u32);
    }
    if mask & TCIF_PARAM != 0 {
        v.set_wide(memory, 6, tab.lparam);
    }
    if mask & TCIF_STATE != 0 {
        let state_mask = v.get32(memory, 2);
        v.set(memory, 1, tab.state & state_mask);
    }
}

fn invalidate(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

/// Send a bare NMHDR notification to the parent.
fn notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) => (window.parent, window.id),
        None => return 0,
    };
    if parent == 0 {
        return 0;
    }
    let block = user::scratch(ctx, 32);
    let view = View::new(memory, &crate::win32::x64::NMHDR, block);
    view.set(memory, 0, hwnd);
    view.set(memory, 1, id);
    view.set(memory, 2, code);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    result
}

fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let tabs = with_tabs(ctx, hwnd, |t| t.clone());
    let style = style(ctx, hwnd);
    let (width, height, parent, id) = ctx
        .shared
        .borrow()
        .gui
        .window(hwnd)
        .map(|w| {
            let (cw, ch) = user::client_size(w);
            (cw, ch, w.parent, w.id)
        })
        .unwrap_or_default();
    let rects = rects(ctx, hwnd, &tabs);
    // (The body starts 2 above the display area: under the rows of tabs.)
    let strip = strip(ctx, hwnd, &tabs).0 - 2;
    let (font, truetype) = {
        let shared = ctx.shared.borrow();
        let font = shared.gui.window(hwnd).map(|w| w.font).unwrap_or(0);
        (font, crate::win32::ttfont::handle_font(&shared, font))
    };
    let owner_drawn = style & TCS_OWNERDRAWFIXED != 0;
    // Each tab's image (#766): its padding in, in the middle of the tab's
    // height; the label after it and one more padding.
    let images: Vec<Option<crate::win32::commctrl::ListImage>> = tabs.tabs.iter().map(|tab| tab_image(ctx, &tabs, tab)).collect();
    let icon_width = crate::win32::comctl32::list_image(ctx, tabs.image_list, -1).0.map_or(16, |(w, _)| w);
    let widths = label_widths(ctx, hwnd, &tabs);
    let wide = stretched(style, &tabs, &rects);
    // (TCS_BOTTOM: the strip under the body, the selected tab grown
    // down into it.)
    let buttons = style & TCS_BUTTONS != 0;
    let bottom = style & TCS_BOTTOM != 0 && !buttons;
    // The classic picture (#2304, `classic`): what a tab shows starts
    // where it does in the tab's own rectangle, selected or not, and
    // stands 2 nearer the edge in the selected tab; the theme's tab is
    // drawn, and its label placed, in the grown rectangle as before.
    let themed = crate::win32::uxtheme::draws_themed(ctx, hwnd) && style & (TCS_BUTTONS | TCS_VERTICAL) == 0 && !bottom;
    let tab_rect = |index: usize, rect: &Rect| if buttons { *rect } else { classic::grown(rect, index as i32 == tabs.current, bottom) };
    let place = |index: usize, tab: &Tab, rect: &Rect| starts(&tabs, style, tab, if themed { rect } else { &rects[index] }, widths[index], icon_width, wide);
    let label_x = |index: usize, tab: &Tab, r: &Rect| place(index, tab, r).1;
    // (The System font's line: 3 down a tab and 2 more or less in the
    // selected one, 4 down a button.)
    let label_y = |index: usize, r: &Rect| match (themed, buttons, index as i32 == tabs.current && bottom) {
        (true, ..) => r.top + 3,
        (false, true, _) => r.top + 4,
        (false, false, false) => r.top + 3,
        (false, false, true) => r.top + 6,
    };
    let body = if bottom { Rect::new(0, 0, width, (height - strip).max(2)) } else { Rect::new(0, strip, width, height.max(strip + 2)) };
    // In a themed program the tabs and the page are the theme's
    // (TABP_TOPTABITEM, TABP_PANE, #488): the tab in its state, the
    // label in its colour. Tabs at the bottom, at the side or as buttons
    // keep the classic look.
    let focused = ctx.shared.borrow().gui.focus_hwnd == hwnd && style & TCS_FOCUSNEVER == 0;
    let disabled = ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.disabled);
    let tab_state = |index: usize| theme_tab_state(index as i32 == tabs.current, disabled, tabs.hot == Some(index));
    let label_colours: Vec<u32> = (0..tabs.tabs.len())
        .map(|index| if themed { crate::win32::uxtheme::look::look(crate::win32::uxtheme::look::Class::Tab, TABP_TOPTABITEM, tab_state(index)).map_or(sys_color(18), |l| l.text) } else { sys_color(18) })
        .collect();
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            use crate::win32::uxtheme::{draw, look::Class};
            p.fill(Rect::new(0, 0, width, height), sys_color(15));
            if themed {
                draw::part(p, Class::Tab, TABP_PANE, 1, body);
            } else if !buttons {
                // The body's raised edge, open under the selected tab.
                classic::body(p, body);
            }
            // (The selected tab last: over its neighbours; buttons as
            // they come.)
            let mut order: Vec<usize> = (0..tabs.tabs.len()).collect();
            if !buttons {
                order.sort_by_key(|&index| index as i32 == tabs.current);
            }
            for index in order {
                let (tab, rect) = (&tabs.tabs[index], &rects[index]);
                let r = tab_rect(index, rect);
                let selected = index as i32 == tabs.current;
                if themed {
                    draw::part(p, Class::Tab, TABP_TOPTABITEM, tab_state(index), r);
                } else if buttons {
                    let flat = style & TCS_FLATBUTTONS != 0;
                    classic::button(p, r, selected, flat);
                    if flat && index + 1 < tabs.tabs.len() {
                        classic::separator(p, r);
                    }
                } else {
                    classic::tab(p, r, selected, bottom, width);
                }
                if let (false, Some(image)) = (owner_drawn, &images[index]) {
                    let top = if themed { r.top + (r.height() - image.height) / 2 } else { classic::image_top(rect, image.height, selected, bottom, buttons) };
                    crate::win32::comctl32::paint_image(p, place(index, tab, &r).0, top, image);
                }
                if !owner_drawn && truetype.is_none() && !crate::win32::ttfont::beyond_bitmap(&tab.text) {
                    // (No font: the System font, as the tabs are measured.)
                    if font == 0 {
                        p.text_in(crate::win32::gfx::system_face(), label_x(index, tab, &r), label_y(index, &r), &unicode::wide_to_ansi(&tab.text), label_colours[index]);
                    } else {
                        p.text(label_x(index, tab, &r), label_y(index, &r), &unicode::wide_to_ansi(&tab.text), label_colours[index], false);
                    }
                }
            }
            // The focus rectangle: the selected tab's, the button's that
            // has the focus.
            let at = if buttons { tabs.focus } else { tabs.current };
            if let (true, false, false, Some(rect)) = (focused, themed, owner_drawn, usize::try_from(at).ok().and_then(|at| rects.get(at))) {
                classic::focus(p, *rect, buttons);
            }
        });
    }
    if let (Some(truetype), false) = (&truetype, owner_drawn) {
        // Labels in a TrueType font: drawn with that face, as GDI draws
        // it, in the middle of the tab.
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = font;
        }
        let height = truetype.text_metrics().height;
        // (Version 6's label is DrawText's line, version 5's TextOut's.)
        let draw_text = crate::win32::uxtheme::themed(ctx);
        for (index, (tab, rect)) in tabs.tabs.iter().zip(&rects).enumerate() {
            let r = tab_rect(index, rect);
            let y = r.top + (r.height() - height) / 2;
            let colour = crate::win32::gfx::rgb_to_colorref(label_colours[index]);
            if draw_text {
                crate::win32::gdi::draw_text_line(ctx, memory, hdc, label_x(index, tab, &r), y, &tab.text, colour, None);
            } else {
                crate::win32::ttfont::draw_text_at(ctx, memory, hdc, label_x(index, tab, &r), y, &tab.text, colour);
            }
        }
    } else if !owner_drawn {
        // Labels in the bitmap face with characters it lacks: drawn as
        // TextOutW draws them (`gdi::mixed`), where the face would be.
        if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
            dc.attrs.font = font;
        }
        for (index, (tab, rect)) in tabs.tabs.iter().zip(&rects).enumerate() {
            if crate::win32::ttfont::beyond_bitmap(&tab.text) {
                let r = tab_rect(index, rect);
                crate::win32::ttfont::draw_text_at(ctx, memory, hdc, label_x(index, tab, &r), r.top + 3, &tab.text, crate::win32::gfx::rgb_to_colorref(label_colours[index]));
            }
        }
    }
    if style & TCS_OWNERDRAWFIXED != 0 && parent != 0 {
        // (The selected tab's last, as it is drawn; buttons' as they
        // come: tab2304, "owner draw": "item 1", "item 2", then "state 1
        // ... item 0"; `classic::owner_rect`.)
        let mut order: Vec<usize> = (0..tabs.tabs.len()).collect();
        if !buttons {
            order.sort_by_key(|&index| index as i32 == tabs.current);
        }
        for index in order {
            let (tab, rect) = (&tabs.tabs[index], &rects[index]);
            let selected = index as i32 == tabs.current;
            let dis = user::scratch(ctx, 80);
            let _ = memory.write_bytes(dis, &[0u8; 80]);
            let view = View::new(memory, &crate::win32::x64::DRAWITEMSTRUCT, dis);
            // ODT_TAB, ODA_DRAWENTIRE, ODS_SELECTED.
            for (field, value) in [(0, 101), (1, id), (2, index as u32), (3, 1), (4, u32::from(selected)), (5, hwnd), (6, hdc)] {
                view.set(memory, field, value);
            }
            let _ = gdi::write_rect(memory, view.at(7), classic::owner_rect(rect, selected, buttons));
            view.set_wide(memory, 8, tab.lparam);
            user::send(ctx, memory, parent, 0x002B, id, dis);
            user::free_scratch(ctx, dis);
        }
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

/// TABP_TOPTABITEM and TABP_PANE (vssym32.h).
const TABP_TOPTABITEM: i32 = 5;
const TABP_PANE: i32 = 9;

/// A tab's state in the theme: TIS_SELECTED, TIS_DISABLED, TIS_HOT or
/// TIS_NORMAL.
fn theme_tab_state(selected: bool, disabled: bool, hot: bool) -> i32 {
    if selected {
        3
    } else if disabled {
        4
    } else if hot {
        2
    } else {
        1
    }
}

/// The image a tab shows: its iImage of the control's image list.
fn tab_image(ctx: &ApiContext, tabs: &Tabs, tab: &Tab) -> Option<crate::win32::commctrl::ListImage> {
    if tabs.image_list == 0 || tab.image < 0 {
        return None;
    }
    crate::win32::comctl32::list_image(ctx, tabs.image_list, tab.image).1
}

/// TCN_KEYDOWN, before the key does anything (tab2222: "tab key 39,
/// notify tab TCN_KEYDOWN, notify tab TCN_SELCHANGING, ..."): an
/// NMTCKEYDOWN, which is packed, the key right after the NMHDR and the
/// flags 2 on.
fn notify_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, vk: u32, flags: u32) {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(window) if window.parent != 0 => (window.parent, window.id),
        _ => return,
    };
    let header = crate::win32::x64::NMHDR.size(memory.ptr_size() == 8);
    let block = user::scratch(ctx, 40);
    let _ = memory.write_bytes(block, &[0u8; 40]);
    let view = View::new(memory, &crate::win32::x64::NMHDR, block);
    view.set(memory, 0, hwnd);
    view.set(memory, 1, id);
    view.set(memory, 2, TCN_KEYDOWN);
    let _ = memory.write_bytes(block + header, &(vk as u16).to_le_bytes());
    let _ = memory.write_u32(block + header + 2, flags);
    user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
}

/// Give button `index` the focus (TCS_BUTTONS: TCM_SETCURFOCUS, the
/// arrows, Home and End), the parent told TCN_FOCUSCHANGE, and bring it
/// into view; nothing is selected (tab2222, "scrolled buttons": "notify
/// tab TCN_FOCUSCHANGE", "focus 4: count 6 current 0 focus 4").
fn focus_button(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: i32) {
    if with_tabs(ctx, hwnd, |t| core::mem::replace(&mut t.focus, index)) == index {
        return;
    }
    notify(ctx, memory, hwnd, TCN_FOCUSCHANGE);
    invalidate(ctx, hwnd);
    show_tab(ctx, memory, hwnd, index);
}

/// Select a tab as a click does: TCN_SELCHANGING (which may refuse), then
/// TCN_SELCHANGE.
fn click(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: i32) {
    if index == with_tabs(ctx, hwnd, |t| t.current) {
        return;
    }
    if notify(ctx, memory, hwnd, TCN_SELCHANGING) != 0 {
        return;
    }
    with_tabs(ctx, hwnd, |t| {
        t.pick();
        t.current = index;
        t.focus = index;
    });
    invalidate(ctx, hwnd);
    show_selected(ctx, memory, hwnd);
    notify(ctx, memory, hwnd, TCN_SELCHANGE);
}

/// The tab a key selects from tab `current` of `count`, or None when
/// it selects none: Right the next and Left the one before, stopping at
/// the ends; Home the first, End the last. In a mirrored
/// (WS_EX_LAYOUTRTL) tab control, whose tabs run from its right, Left
/// and Right are the other way round, so each still goes to the tab on
/// that side of the screen. Up and Down do nothing.
///
/// Windows Server 2022 and 2025, comctl32 version 5 (the MIRROR guest's
/// run 50470740686, #845), four tabs: from tab 1 Right gives 2, Left 0,
/// Home 0, End 3; from 3 Right stays, from 0 Left stays; mirrored from
/// tab 1 Right gives 0 and Left 2, from 3 Right gives 2 and Left stays,
/// from 0 Left gives 1 and Right stays, Home 0 and End 3 as before.
/// Each change is told with TCN_SELCHANGE.
fn key_tab(vk: u32, current: i32, count: usize, mirrored: bool) -> Option<i32> {
    let last = count as i32 - 1;
    if last < 0 {
        return None;
    }
    let step = |by: i32| Some(current + by).filter(|to| (0..=last).contains(to));
    let to = match vk {
        0x24 => Some(0),
        0x23 => Some(last),
        0x25 => step(if mirrored { 1 } else { -1 }),
        0x27 => step(if mirrored { -1 } else { 1 }),
        _ => None,
    };
    to.filter(|&to| to != current)
}

fn hit(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> i32 {
    hit_flags(ctx, hwnd, x, y).0
}

/// The tab at a point and TCM_HITTEST's flags for it: TCHT_NOWHERE (1)
/// off the tabs; TCHT_ONITEMLABEL (4) on a tab's label, which is the
/// text's width less one from one past its start, the tab's whole
/// height; TCHT_ONITEM (6) on the rest of a tab. Windows, tabs917: tabs
/// 54 wide labelled "Tab N" (36 wide, the padding 6): "0:-1,1 2:0,6
/// 9:0,4 44:0,6 56:1,6 63:1,4 98:1,6 ..."; along y, "2:0,4 23:-1,1".
/// TCHT_ONITEMICON (2) on a tab's image: from one past the padding to
/// its end (#969, tabs968: images 16 wide, "2:0,6 9:0,2 24:0,6 31:0,4").
/// An owner-drawn tab (TCS_OWNERDRAWFIXED) is TCHT_ONITEM all over
/// (#980, tabs980: "2:0,6 44:1,6 86:2,6").
fn hit_flags(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> (i32, u32) {
    let tabs = with_tabs(ctx, hwnd, |t| t.clone());
    let Some(index) = rects(ctx, hwnd, &tabs).iter().position(|r| r.contains(x, y)) else { return (-1, 1) };
    if style(ctx, hwnd) & TCS_OWNERDRAWFIXED != 0 {
        return (index as i32, 6);
    }
    let all = rects(ctx, hwnd, &tabs);
    let rect = all[index];
    let label = label_widths(ctx, hwnd, &tabs)[index];
    let icon_width = ctx.shared.borrow().ext.get::<crate::win32::commctrl::ImageLists>().get(&tabs.image_list).map_or(16, |list| list.width);
    let style = style(ctx, hwnd);
    let (icon, start) = starts(&tabs, style, &tabs.tabs[index], &rect, label, icon_width, stretched(style, &tabs, &all));
    let on_icon = tabs.image_list != 0 && tabs.tabs[index].image >= 0 && x > icon && x < icon + icon_width;
    (index as i32, if on_icon { 2 } else if x > start && x < start + label { 4 } else { 6 })
}

// ── For a property sheet's tab control (#732) ──────────────────────────

/// Insert a tab labelled `text` (UTF-16, whole) at `at`, as
/// TCM_INSERTITEMW does.
pub fn insert_tab(ctx: &ApiContext, hwnd: u32, at: usize, text: Vec<u16>) {
    with_tabs(ctx, hwnd, |t| {
        let at = at.min(t.tabs.len());
        t.tabs.insert(at, Tab { text, image: -1, ..Tab::default() });
        t.relay();
        if t.current < 0 {
            t.current = 0;
        } else if t.current >= at as i32 && t.tabs.len() > 1 {
            t.current += 1;
        }
    });
    invalidate(ctx, hwnd);
}

/// Give the control image list `list` (TCM_SETIMAGELIST) and each tab
/// its image, by `images` in tab order (TCITEM.iImage, -1: none; #766).
pub fn set_images(ctx: &ApiContext, hwnd: u32, list: u32, images: &[i32]) {
    with_tabs(ctx, hwnd, |t| {
        t.image_list = list;
        t.recalc();
        for (tab, &image) in t.tabs.iter_mut().zip(images) {
            tab.image = image;
        }
    });
    invalidate(ctx, hwnd);
}

/// Take tab `at` out, as TCM_DELETEITEM does.
pub fn delete_tab(ctx: &ApiContext, hwnd: u32, at: usize) {
    with_tabs(ctx, hwnd, |t| {
        if at >= t.tabs.len() {
            return;
        }
        t.tabs.remove(at);
        t.relay();
        let at = at as i32;
        if t.current == at {
            t.current = -1;
        } else if t.current > at {
            t.current -= 1;
        }
    });
    invalidate(ctx, hwnd);
}

/// Select a tab without notifications, as TCM_SETCURSEL does.
pub fn select_tab(ctx: &ApiContext, hwnd: u32, index: usize) {
    let changed = with_tabs(ctx, hwnd, |t| {
        if index >= t.tabs.len() || t.current == index as i32 {
            return false;
        }
        t.pick();
        t.current = index as i32;
        t.focus = index as i32;
        true
    });
    if changed {
        invalidate(ctx, hwnd);
    }
}

/// The tabs' labels, left to right.
pub fn tab_texts(ctx: &ApiContext, hwnd: u32) -> Vec<Vec<u16>> {
    with_tabs(ctx, hwnd, |t| t.tabs.iter().map(|tab| tab.text.clone()).collect())
}

/// Each tab's image (TCITEM.iImage, -1: none) and the image list.
pub fn tab_images(ctx: &ApiContext, hwnd: u32) -> (u32, Vec<i32>) {
    with_tabs(ctx, hwnd, |t| (t.image_list, t.tabs.iter().map(|tab| tab.image).collect()))
}

/// Each tab's rectangle in the control's client area.
pub fn tab_rects(ctx: &ApiContext, hwnd: u32) -> Vec<Rect> {
    let tabs = with_tabs(ctx, hwnd, |t| t.clone());
    rects(ctx, hwnd, &tabs)
}

/// The selected tab (-1: none).
pub fn current_tab(ctx: &ApiContext, hwnd: u32) -> i32 {
    with_tabs(ctx, hwnd, |t| t.current)
}

/// How much taller and wider than its display area the control is, as
/// TCM_ADJUSTRECT(TRUE) grows a rectangle: (left, top, right, bottom).
pub fn frame_insets(ctx: &ApiContext, hwnd: u32) -> (i32, i32, i32, i32) {
    let tabs = with_tabs(ctx, hwnd, |t| t.clone());
    let strip = tab_height(ctx, hwnd, &tabs) + 2;
    if style(ctx, hwnd) & TCS_BOTTOM != 0 {
        return (2, 2, 2, strip + 2);
    }
    (2, strip + 2, 2, 2)
}

pub fn tab_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let wide = matches!(msg, 0x133C..=0x133E);
    // A TCITEM lParam whole, as the program's SendMessage gives it: a
    // 64-bit program's may be above 4 GiB (#2076).
    let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
    // (TCM_GETITEMRECT, TCM_HITTEST, a paint, a press, a key: a version 5
    // TCM_SETMINTABWIDTH is worked out now, #980.)
    if matches!(msg, 0x130A | 0x130D | user::WM_PAINT | WM_LBUTTONDOWN | user::WM_KEYDOWN) {
        with_tabs(ctx, hwnd, Tabs::settle);
    }
    match msg {
        // TCM_GETIMAGELIST, TCM_SETIMAGELIST
        0x1302 => with_tabs(ctx, hwnd, |t| t.image_list),
        0x1303 => {
            let old = with_tabs(ctx, hwnd, |t| {
                t.recalc();
                std::mem::replace(&mut t.image_list, lparam)
            });
            sync_scroll(ctx, memory, hwnd, false);
            invalidate(ctx, hwnd);
            old
        }
        // TCM_GETITEMCOUNT
        0x1304 => with_tabs(ctx, hwnd, |t| t.tabs.len() as u32),
        // TCM_GETITEMA/W
        0x1305 | 0x133C => match with_tabs(ctx, hwnd, |t| t.tabs.get(wparam as usize).cloned()) {
            Some(tab) => {
                fill(memory, &tab, at, wide);
                1
            }
            None => 0,
        },
        // TCM_SETITEMA/W
        0x1306 | 0x133D => {
            let Some(mut tab) = with_tabs(ctx, hwnd, |t| t.tabs.get(wparam as usize).cloned()) else { return 0 };
            apply(memory, &mut tab, at, wide);
            with_tabs(ctx, hwnd, |t| {
                t.tabs[wparam as usize] = tab;
                t.recalc();
            });
            sync_scroll(ctx, memory, hwnd, false);
            invalidate(ctx, hwnd);
            1
        }
        // TCM_INSERTITEMA/W: the new index. The first tab is selected.
        0x1307 | 0x133E => {
            let mut tab = Tab { image: -1, ..Tab::default() };
            apply(memory, &mut tab, at, wide);
            let at = with_tabs(ctx, hwnd, |t| {
                let at = (wparam as usize).min(t.tabs.len());
                t.tabs.insert(at, tab);
                t.relay();
                if t.current < 0 {
                    t.current = 0;
                } else if t.current >= at as i32 && t.tabs.len() > 1 {
                    t.current += 1;
                }
                // (The tab with the focus is the selected one: the
                // first tab put in has both, "1 tabs: ... selected 0,
                // focus 0" in tabs917.)
                t.focus = t.current;
                at as u32
            });
            sync_scroll(ctx, memory, hwnd, false);
            invalidate(ctx, hwnd);
            at
        }
        // TCM_DELETEITEM
        0x1308 => {
            let buttons = style(ctx, hwnd) & TCS_BUTTONS != 0;
            let removed = with_tabs(ctx, hwnd, |t| {
                let index = wparam as usize;
                if index >= t.tabs.len() {
                    return false;
                }
                t.tabs.remove(index);
                t.relay();
                let index = index as i32;
                // (The focus goes with the selection: with the selected
                // tab deleted there is neither; buttons keep theirs where
                // it was otherwise. tab2222: "TCM_DELETEITEM 1 ... 1
                // deleted: count 5 current -1 focus -1"; "sizes buttons",
                // "0 deleted: count 1 current -1 focus 1"; #2238.)
                if t.current == index {
                    t.current = -1;
                    t.focus = -1;
                } else if t.current > index {
                    t.current -= 1;
                }
                if !buttons {
                    t.focus = t.current;
                }
                true
            });
            sync_scroll(ctx, memory, hwnd, false);
            invalidate(ctx, hwnd);
            u32::from(removed)
        }
        // TCM_DELETEALLITEMS
        0x1309 => {
            with_tabs(ctx, hwnd, |t| {
                t.tabs.clear();
                t.current = -1;
                t.focus = -1;
            });
            sync_scroll(ctx, memory, hwnd, true);
            invalidate(ctx, hwnd);
            1
        }
        // TCM_GETITEMRECT
        0x130A => {
            let tabs = with_tabs(ctx, hwnd, |t| t.clone());
            match rects(ctx, hwnd, &tabs).get(wparam as usize) {
                Some(rect) => {
                    // (The RECT whole, #2082.)
                    let _ = gdi::write_rect_at(memory, at, *rect);
                    1
                }
                None => 0,
            }
        }
        // TCM_GETCURSEL, TCM_SETCURSEL (no notifications)
        0x130B => with_tabs(ctx, hwnd, |t| t.current as u32),
        // (A tab selected out of view is scrolled into it, #917.)
        // (-1 selects none; a tab there is not answers -1 and changes
        // nothing. Buttons keep their focus unless it was on the selected
        // one. tab2222: "TCM_SETCURSEL 7 0 -> -1", "TCM_SETCURSEL -1 0 ->
        // 0 ... none selected: count 3 current -1 focus -1"; "scrolled
        // buttons", "selected 5: count 6 current 5 focus 4"; #2238.)
        0x130C => {
            let to = wparam as i32;
            let buttons = style(ctx, hwnd) & TCS_BUTTONS != 0;
            let old = with_tabs(ctx, hwnd, |t| {
                if to != -1 && wparam as usize >= t.tabs.len() {
                    return None;
                }
                let old = t.current;
                t.pick();
                t.current = to;
                if !buttons || t.focus == old {
                    t.focus = to;
                }
                Some(old)
            });
            let Some(old) = old else { return -1i32 as u32 };
            if old != with_tabs(ctx, hwnd, |t| t.current) {
                show_selected(ctx, memory, hwnd);
            }
            invalidate(ctx, hwnd);
            old as u32
        }
        // TCM_HITTEST (TCHITTESTINFO: point, flags)
        // (Whole, #2082.)
        0x130D => {
            use crate::win32::GuestMemoryAt;
            let x = memory.read_u32_at(at).unwrap_or(0) as i32;
            let y = memory.read_u32_at(at + 4).unwrap_or(0) as i32;
            let (index, flags) = hit_flags(ctx, hwnd, x, y);
            let _ = memory.write_u32_at(at + 8, flags);
            index as u32
        }
        // TCM_SETITEMEXTRA
        0x130E => 1,
        // TCM_ADJUSTRECT (larger, RECT*): window rect <-> display area.
        // (`strip`: 4 in from each side and the rows of tabs, #2238.)
        0x1328 => {
            let tabs = with_tabs(ctx, hwnd, |t| t.clone());
            // (The RECT whole, #2082.)
            if let Some(r) = gdi::read_rect_at(memory, at) {
                let _ = gdi::write_rect_at(memory, at, adjusted(ctx, hwnd, &tabs, r, wparam != 0));
            }
            0
        }
        // TCM_SETITEMSIZE: the old size.
        0x1329 => {
            let (cx, cy) = ((lparam & 0xFFFF) as i32, (lparam >> 16) as i32);
            let old = with_tabs(ctx, hwnd, |t| {
                let old = t.item_size;
                t.item_size = (cx, cy);
                old
            });
            sync_scroll(ctx, memory, hwnd, false);
            invalidate(ctx, hwnd);
            (old.0 as u32 & 0xFFFF) | ((old.1 as u32) << 16)
        }
        // TCM_SETPADDING: kept for the next layout (#980, tabs980: sent
        // after the tabs nothing changes until a tab is inserted, which
        // lays them out with its horizontal padding, or a label, font or
        // image list changes, which takes the least width and the height
        // from it as well).
        0x132B => {
            with_tabs(ctx, hwnd, |t| t.padding = ((lparam & 0xFFFF) as i32, (lparam >> 16) as i32));
            sync_scroll(ctx, memory, hwnd, false);
            invalidate(ctx, hwnd);
            0
        }
        // TCM_GETROWCOUNT (none without tabs; TCS_MULTILINE's rows)
        0x132C => {
            let tabs = with_tabs(ctx, hwnd, |t| t.clone());
            row_count(ctx, hwnd, &tabs) as u32
        }
        // TCM_GETCURFOCUS, TCM_SETCURFOCUS
        0x132F => with_tabs(ctx, hwnd, |t| t.focus as u32),
        // (Without TCS_BUTTONS the tab with the focus is the selected
        // one: it is selected as a click selects it. Windows, tabs917:
        // "TCM_SETCURFOCUS 5" tells the parent TCN_SELCHANGING and
        // TCN_SELCHANGE and tab 5 is selected.)
        0x1330 => {
            if style(ctx, hwnd) & TCS_BUTTONS != 0 {
                // (A button there is: the parent told, #2238.)
                if (wparam as usize) < with_tabs(ctx, hwnd, |t| t.tabs.len()) {
                    focus_button(ctx, memory, hwnd, wparam as i32);
                } else {
                    with_tabs(ctx, hwnd, |t| t.focus = wparam as i32);
                }
            } else if (wparam as usize) < with_tabs(ctx, hwnd, |t| t.tabs.len()) {
                click(ctx, memory, hwnd, wparam as i32);
            }
            0
        }
        // TCM_SETMINTABWIDTH: the old minimum, the font's until one is
        // set; -1 the font's again, version 5 still answering the one
        // set before, version 6 the font's (#968, tabs968: "0->54 -1->0
        // 20->0 ..." and "0->54 -1->0 20->54 ...").
        // The tabs are laid out again with the padding then, in version
        // 6 at once, in version 5 when they are next asked for (#980).
        0x1331 => {
            let font = default_min_width(ctx, hwnd, with_tabs(ctx, hwnd, |t| t.pads().1 .0));
            let themed = crate::win32::uxtheme::themed(ctx);
            let old = with_tabs(ctx, hwnd, |t| {
                if themed {
                    t.recalc();
                } else {
                    t.recalc_pending = true;
                }
                let old = t.min_width.unwrap_or(font);
                if lparam as i32 == -1 {
                    t.min_default = true;
                    if themed {
                        t.min_width = None;
                    }
                } else {
                    (t.min_width, t.min_default) = (Some(lparam as i32), false);
                }
                old
            });
            sync_scroll(ctx, memory, hwnd, false);
            invalidate(ctx, hwnd);
            old as u32
        }
        // TCM_SETEXTENDEDSTYLE, TCM_GETEXTENDEDSTYLE
        0x1334 => with_tabs(ctx, hwnd, |t| {
            let old = t.extended;
            let mask = if wparam == 0 { u32::MAX } else { wparam };
            t.extended = (t.extended & !mask) | (lparam & mask);
            old
        }),
        0x1335 => with_tabs(ctx, hwnd, |t| t.extended),
        0x1300..=0x13FF => 0,
        user::WM_PAINT => {
            paint(ctx, memory, hwnd);
            0
        }
        user::WM_ERASEBKGND => 1,
        // (Not from the up-down's left on, where it covers the tabs:
        // tabs917, "200 wide, from 0 a click at 165,12: selected 0".)
        WM_LBUTTONDOWN => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
            let index = hit(ctx, hwnd, x, y);
            let covered = with_tabs(ctx, hwnd, |t| t.scrolling) && x >= client_width(ctx, hwnd) - SCROLL_WIDTH;
            // (A button is selected as the mouse button comes up on it.)
            if style(ctx, hwnd) & TCS_BUTTONS != 0 {
                with_tabs(ctx, hwnd, |t| t.pressed = usize::try_from(index).ok().filter(|_| !covered));
            } else if index >= 0 && !covered {
                click(ctx, memory, hwnd, index);
            }
            0
        }
        // The mouse button up: NM_CLICK, wherever it is and whether the
        // tab was selected or the parent refused (tab2222, "tab left
        // click 259 12: TCN_SELCHANGING, TCN_SELCHANGE, NM_CLICK", "the
        // display clicked: NM_CLICK"). A button it went down on is
        // selected now, after NM_CLICK, and NM_RELEASEDCAPTURE follows
        // ("scrolled buttons": "NM_CLICK, TCN_SELCHANGING, TCN_SELCHANGE,
        // NM_RELEASEDCAPTURE"); #2238.
        WM_LBUTTONUP => {
            let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
            let pressed = with_tabs(ctx, hwnd, |t| t.pressed.take());
            notify(ctx, memory, hwnd, NM_CLICK);
            if let Some(index) = pressed.filter(|&index| hit(ctx, hwnd, x, y) == index as i32) {
                click(ctx, memory, hwnd, index as i32);
                notify(ctx, memory, hwnd, NM_RELEASEDCAPTURE);
            }
            0
        }
        // WM_RBUTTONUP: NM_RCLICK ("tab right click 30 10: notify tab
        // NM_RCLICK"), and the context menu unless the parent took it.
        0x0205 => {
            if notify(ctx, memory, hwnd, -5i32 as u32) != 0 {
                return 0;
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // WM_MOUSEMOVE, WM_MOUSELEAVE: in a themed program the tab under
        // the pointer is hot (#488).
        0x0200 | 0x02A3 => {
            if crate::win32::uxtheme::draws_themed(ctx, hwnd) {
                let (x, y) = ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32);
                let index = if msg == 0x0200 { hit(ctx, hwnd, x, y) } else { -1 };
                let hot = usize::try_from(index).ok();
                if with_tabs(ctx, hwnd, |t| core::mem::replace(&mut t.hot, hot)) != hot {
                    invalidate(ctx, hwnd);
                }
                if hot.is_some() {
                    ctx.shared.borrow_mut().gui.mouse_leave = hwnd;
                }
            }
            0
        }
        user::WM_KEYDOWN => {
            let mirrored = ctx.shared.borrow().gui.window(hwnd).is_some_and(user::rtl::mirrored);
            let (current, focus, count) = with_tabs(ctx, hwnd, |t| (t.current, t.focus, t.tabs.len()));
            // (The parent is told the key first. The arrows, Home and End
            // move the focus among buttons and select nothing; Space
            // selects the one with the focus. tab2222, "scrolled
            // buttons": "tab key 39: TCN_KEYDOWN, TCN_FOCUSCHANGE, right:
            // ... current -1 focus 3", "tab key 32: TCN_KEYDOWN,
            // TCN_SELCHANGING, TCN_SELCHANGE"; #2238.)
            notify_key(ctx, memory, hwnd, wparam, lparam);
            if style(ctx, hwnd) & TCS_BUTTONS != 0 {
                if let Some(to) = key_tab(wparam, focus, count, mirrored) {
                    focus_button(ctx, memory, hwnd, to);
                } else if wparam == 0x20 && (0..count as i32).contains(&focus) {
                    click(ctx, memory, hwnd, focus);
                }
            } else if let Some(to) = key_tab(wparam, current, count, mirrored) {
                click(ctx, memory, hwnd, to);
            }
            0
        }
        // WM_GETDLGCODE: DLGC_WANTARROWS | DLGC_WANTCHARS, so that a
        // dialog leaves the arrows to it.
        0x0087 => 0x1 | 0x80,
        // WM_CREATE: the parent asked which notifications it wants
        // (WM_NOTIFYFORMAT, NF_QUERY), as every tab control made does
        // (#2304; tab2304 and tab2222: "WM_NOTIFYFORMAT from
        // <SysTabControl32> NF_QUERY", versions 5 and 6).
        0x0001 => {
            let answer = user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            if parent != 0 {
                user::send(ctx, memory, parent, 0x0055, hwnd, 3);
            }
            answer
        }
        // WM_GETFONT: the stock System font until it is given one
        // (tab2304: "font 'System' height 16 weight 700, the stock
        // system font 1").
        0x0031 => match ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font) {
            0 => gdi::STOCK_BASE + 13 * 4,
            font => font,
        },
        // (The rows of a TCS_MULTILINE control are in their own order
        // again.)
        user::WM_SIZE => {
            with_tabs(ctx, hwnd, |t| t.picked.clear());
            sync_scroll(ctx, memory, hwnd, true);
            invalidate(ctx, hwnd);
            0
        }
        // WM_SETFONT: the labels' widths change, and the least width and
        // height are worked out again; the font it has (the System font
        // it starts with too) changes nothing (#980, tabs980: "0, 3, then
        // WM_SETFONT SYSTEM_FONT" as before it).
        // (The System font is the one a control without a font is
        // measured in.)
        0x0030 => {
            let now = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font);
            let wparam = if wparam == gdi::STOCK_BASE + 13 * 4 { 0 } else { wparam };
            if wparam != now {
                with_tabs(ctx, hwnd, Tabs::recalc);
            }
            let answer = user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            sync_scroll(ctx, memory, hwnd, false);
            answer
        }
        // The up-down's UDN_DELTAPOS goes on to the parent, whose answer
        // is the control's (#917: "the parent: WM_NOTIFY UDN_DELTAPOS
        // from msctls_updown32 (id 1, wParam 1): position 0, delta 1").
        WM_NOTIFY => {
            let from = View::new(memory, &crate::win32::x64::NMHDR, lparam).get32(memory, 0);
            let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
            if from != 0 && from == with_tabs(ctx, hwnd, |t| t.updown) && parent != 0 {
                return user::send(ctx, memory, parent, WM_NOTIFY, wparam, lparam);
            }
            0
        }
        // WM_HSCROLL, the up-down's or a program's own: SB_THUMBPOSITION
        // with a tab that can be the first one shown scrolls to it; the
        // up-down is given the position in any case, which it keeps
        // within its range ("SB_THUMBPOSITION 3, lParam 0" scrolls to
        // tab 3; "SB_THUMBPOSITION 9 from the up-down" leaves the tabs
        // and the up-down is at 5, the end of its range).
        WM_HSCROLL => {
            let (code, position) = (wparam & 0xFFFF, (wparam >> 16) as i16 as i32);
            let tabs = with_tabs(ctx, hwnd, |t| t.clone());
            if code == SB_THUMBPOSITION && tabs.scrolling {
                let last = scroll_range(&places(ctx, hwnd, &tabs), client_width(ctx, hwnd)).unwrap_or(0);
                if (0..=last as i32).contains(&position) {
                    scroll_to(ctx, memory, hwnd, position as usize);
                } else {
                    user::send(ctx, memory, tabs.updown, crate::win32::updown::UDM_SETPOS32, 0, position as u32);
                }
            }
            0
        }
        user::WM_DESTROY => {
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().tab_controls.remove(&hwnd);
            0
        }
        // WM_SETREDRAW is the tab control's own: its WS_VISIBLE stays, where
        // DefWindowProc's takes it (#2303, vis2303.c `controls`).
        user::WM_SETREDRAW => 0,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn a_tabs_image_takes_its_width_and_a_padding() {
        // Notepad++: padding 16, an image list of 16x16 icons, and room
        // in the tab for its pin and close buttons beside the label.
        let ctx = ApiContext::default();
        let hwnd = 0x400;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTabControl32".into(), style: TCS_OWNERDRAWFIXED, ..Default::default() });
        let list = 0x00A1_0001;
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(list, crate::win32::commctrl::ImageList { width: 16, height: 16, ..Default::default() });
        let text: Vec<u16> = "new 1".encode_utf16().collect();
        let label = crate::win32::gfx::system_face().text_width(b"new 1");
        // (The padding sent before the tabs: they are laid out with it,
        // the least width is the one the control started with, #980.)
        let mut tabs = Tabs { padding: (16, 0), laid_pad: 16, image_list: list, ..Tabs::default() };
        tabs.tabs.push(Tab { text: text.clone(), image: 0, ..Tab::default() });
        tabs.tabs.push(Tab { text, image: -1, ..Tab::default() });
        let rects = rects(&ctx, hwnd, &tabs);
        let least = default_min_width(&ctx, hwnd, PADDING);
        assert_eq!(rects[0].width(), (label + 16 + 3 * 16).max(least));
        assert_eq!(rects[1].width(), (label + 2 * 16).max(least));
        assert_eq!(rects[1].left, rects[0].right);
    }

    /// #481: a tab control given a TrueType font with WM_SETFONT makes
    /// each tab as wide as its label measures in that font
    /// (GetTextExtentPoint32), and a raster font keeps the bitmap face's
    /// widths.
    #[test]
    fn tab_widths_follow_a_truetype_fonts_advances() {
        let ctx = ApiContext::default();
        let hwnd = 0x400;
        let font = |face: &str| {
            let lf = gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() };
            ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Font(lf))
        };
        let (dejavu, raster) = (font("DejaVu Sans"), font("MS Sans Serif"));
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTabControl32".into(), font: dejavu, ..Default::default() });
        let mut tabs = Tabs::default();
        for text in ["General", "Mmm", "il"] {
            tabs.tabs.push(Tab { text: text.encode_utf16().collect(), image: -1, ..Tab::default() });
        }
        let Some(truetype) = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), dejavu).filter(|f| f.face.win_family == "DejaVu Sans") else {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        };
        // (Each no narrower than six of the font's average widths and
        // the padding, #968.)
        let least = 6 * truetype.text_metrics().average_width + 2 * PADDING;
        assert_eq!(default_min_width(&ctx, hwnd, PADDING), least);
        let widths: Vec<i32> = rects(&ctx, hwnd, &tabs).iter().map(|r| r.width()).collect();
        let expected: Vec<i32> = tabs.tabs.iter().map(|t| (truetype.ansi_width(&unicode::wide_to_ansi(&t.text)) + 2 * PADDING).max(least)).collect();
        assert_eq!(widths, expected);
        // DejaVu Sans at 16, as Windows hints it (#888): M 13, m 15, i 3,
        // l 3.
        assert_eq!(widths[1..], [(13 + 30 + 2 * PADDING).max(least), least]);
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().font = raster;
        let face = ctx.shared.borrow().gdi.font(raster).face();
        let least = 6 * face.average_width() + 2 * PADDING;
        let widths: Vec<i32> = rects(&ctx, hwnd, &tabs).iter().map(|r| r.width()).collect();
        assert_eq!(widths, tabs.tabs.iter().map(|t| (face.text_width(&unicode::wide_to_ansi(&t.text)) + 2 * PADDING).max(least)).collect::<Vec<_>>());
    }

    /// #708: Notepad++ names its tabs with TCM_SETITEMW and reads them back
    /// with TCM_GETITEMW to draw them itself: "Żółw ąę 😀 漢字.txt" comes
    /// back whole, not through the code page; an ANSI reader gets the code
    /// page's form. A tab is as wide as its label measures, the characters
    /// a font lacks linked.
    #[test]
    fn a_tabs_unicode_label_comes_back_whole_and_is_measured_as_drawn() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let hwnd = 0x400;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTabControl32".into(), style: TCS_OWNERDRAWFIXED, ..Default::default() });
        let name = "\u{17B}\u{F3}\u{142}w \u{105}\u{119} \u{1F600} \u{6F22}\u{5B57}.txt";
        let units: Vec<u16> = name.encode_utf16().collect();
        unicode::write_wide(&mut memory, 0x800, &units, true);
        // TCITEM: mask TCIF_TEXT, pszText.
        let _ = memory.write_u32(0x700, TCIF_TEXT);
        let _ = memory.write_u32(0x70C, 0x800);
        tab_proc(&ctx, &mut memory, hwnd, 0x133E, 0, 0x700); // TCM_INSERTITEMW
        let _ = memory.write_u32(0x70C, 0x900);
        let _ = memory.write_u32(0x710, 64);
        tab_proc(&ctx, &mut memory, hwnd, 0x133C, 0, 0x700); // TCM_GETITEMW
        assert_eq!(unicode::read_wstr(&mut memory, 0x900), units);
        tab_proc(&ctx, &mut memory, hwnd, 0x1305, 0, 0x700); // TCM_GETITEMA
        assert_eq!(crate::win32::read_cstr(&mut memory, 0x900), unicode::wide_to_ansi(&units));
        let tabs = with_tabs(&ctx, hwnd, |t| t.clone());
        let width = rects(&ctx, hwnd, &tabs)[0].width();
        assert_eq!(width, (crate::win32::ttfont::font_text_width(&ctx, 0, &units) + 2 * PADDING).max(default_min_width(&ctx, hwnd, PADDING)));
    }
    /// #845: the arrow keys, Home and End select tabs; a mirrored tab
    /// control's Left and Right are turned round. The answers are
    /// Windows' (the MIRROR guest, run 50470740686).
    #[test]
    fn the_arrow_keys_select_tabs_and_a_mirrored_control_turns_them_round() {
        const LEFT: u32 = 0x25;
        const RIGHT: u32 = 0x27;
        // (from, key, unmirrored, mirrored): None where it stays.
        for (from, key, plain, mirrored) in [
            (1, RIGHT, Some(2), Some(0)),
            (1, LEFT, Some(0), Some(2)),
            (1, 0x24, Some(0), Some(0)),
            (1, 0x23, Some(3), Some(3)),
            (3, RIGHT, None, Some(2)),
            (3, LEFT, Some(2), None),
            (0, LEFT, None, Some(1)),
            (0, RIGHT, Some(1), None),
            (1, 0x28, None, None),
            (0, 0x24, None, None),
        ] {
            assert_eq!(key_tab(key, from, 4, false), plain, "from {from}, key {key:#x}");
            assert_eq!(key_tab(key, from, 4, true), mirrored, "mirrored, from {from}, key {key:#x}");
        }
        assert_eq!(key_tab(RIGHT, -1, 0, false), None, "no tabs");

        // Through the window: the selection moves and the parent hears
        // TCN_SELCHANGING, then TCN_SELCHANGE.
        for (ex_style, after_right) in [(0, 2), (user::rtl::WS_EX_LAYOUTRTL, 0)] {
            let ctx = ApiContext::default();
            let mut memory = crate::win32::nt6::testing::Sparse::new(4);
            let hwnd = 0x400;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTabControl32".into(), ex_style, ..Default::default() });
            for at in 0..4 {
                insert_tab(&ctx, hwnd, at, "Tab".encode_utf16().collect());
            }
            tab_proc(&ctx, &mut memory, hwnd, 0x130C, 1, 0); // TCM_SETCURSEL
            tab_proc(&ctx, &mut memory, hwnd, user::WM_KEYDOWN, RIGHT, 0);
            assert_eq!(tab_proc(&ctx, &mut memory, hwnd, 0x130B, 0, 0), after_right, "ex style {ex_style:#x}");
            assert_eq!(tab_proc(&ctx, &mut memory, hwnd, 0x132F, 0, 0), after_right, "the focus goes with it");
            tab_proc(&ctx, &mut memory, hwnd, user::WM_KEYDOWN, 0x23, 0);
            assert_eq!(tab_proc(&ctx, &mut memory, hwnd, 0x130B, 0, 0), 3, "End");
            assert_eq!(tab_proc(&ctx, &mut memory, hwnd, 0x0087, 0, 0) & 1, 1, "DLGC_WANTARROWS");
        }
    }

    /// #866: comctl32 version 6 (a program with the manifest for it)
    /// sizes a tab by its label as DrawText measures it, kerned; version
    /// 5 by GetTextExtentPoint32W (Windows, LABELS and LABELS6 guests,
    /// run 50367668728: "AVATAR To office" in DejaVu Sans 16 makes a tab
    /// 148 wide in version 5 and 140 in version 6, 12 more than the
    /// text's 136 and 128).
    #[test]
    fn a_tab_is_as_wide_as_draw_text_measures_its_label_in_version_6() {
        let ctx = ApiContext::default();
        let lf = crate::win32::gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"DejaVu Sans".to_vec() };
        let font = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
        if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), font).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        }
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let hwnd = 0x400;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTabControl32".into(), font, ..Default::default() });
        let units: Vec<u16> = "AVATAR To office".encode_utf16().collect();
        unicode::write_wide(&mut memory, 0x800, &units, true);
        let _ = memory.write_u32(0x700, TCIF_TEXT);
        let _ = memory.write_u32(0x70C, 0x800);
        tab_proc(&ctx, &mut memory, hwnd, 0x133E, 0, 0x700); // TCM_INSERTITEMW
        let tabs = with_tabs(&ctx, hwnd, |t| t.clone());
        let extent = crate::win32::ttfont::font_text_width(&ctx, font, &units);
        let drawn = crate::win32::gdi::font_draw_text_width(&ctx, font, &units).unwrap();
        assert!(drawn < extent, "the line is kerned: {drawn} for {extent}");
        assert_eq!(rects(&ctx, hwnd, &tabs)[0].width(), extent + 2 * PADDING);
        ctx.shared.borrow_mut().uxtheme.themed = true;
        assert_eq!(rects(&ctx, hwnd, &tabs)[0].width(), drawn + 2 * PADDING);
    }

    // ── Tabs that do not fit: the up-down (#917) ──

    const ORACLE: &str = include_str!("testdata/tabs917-windows.txt");
    const PARENT: u32 = 0x100;
    const PARENT_PROC: u32 = 0x40_9000;
    const UDN_DELTAPOS: u32 = crate::win32::updown::UDN_DELTAPOS;

    /// A program whose window holds the tab control: its memory, and
    /// what its window procedure was told, worded as tabs917 prints it.
    struct Host {
        memory: crate::win32::nt6::testing::Sparse,
        log: Vec<String>,
        /// What it answers UDN_DELTAPOS.
        refuse: u32,
    }

    impl GuestMemory for Host {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            assert_eq!(func, PARENT_PROC);
            let (msg, wparam, lparam) = (args[1], args[2], args[3]);
            if msg != WM_NOTIFY {
                return Some(0);
            }
            let header = View::new(&self.memory, &crate::win32::x64::NMHDR, lparam);
            let (id, code) = (header.get32(self, 1), header.get32(self, 2));
            if code == UDN_DELTAPOS {
                let view = View::new(&self.memory, &crate::win32::updown::NMUPDOWN, lparam);
                let (position, delta) = (view.get32(self, 4) as i32, view.get32(self, 5) as i32);
                self.log.push(format!("the parent: WM_NOTIFY UDN_DELTAPOS from msctls_updown32 (id {id}, wParam {wparam}): position {position}, delta {delta}"));
                return Some(self.refuse);
            }
            if code == TCN_SELCHANGING || code == TCN_SELCHANGE {
                self.log.push(format!("the parent: {}", if code == TCN_SELCHANGE { "TCN_SELCHANGE" } else { "TCN_SELCHANGING" }));
            }
            Some(0)
        }
    }

    const TEXT: u32 = 0x7_0000;
    const BLOCK: u32 = 0x7_1000;

    /// A tab control `size` big at (10, 10) of the program's window
    /// (mirrored: a WS_EX_LAYOUTRTL one), with TCM_SETITEMSIZE `item`
    /// (unless 0, 0) and `count` tabs labelled `label`.
    fn control(ptr_size: u32, mirrored: bool, style: u32, size: (i32, i32), count: usize, item: (i32, i32)) -> (ApiContext, Host, u32) {
        const PROCS: [(u32, &str); 2] = [(0x7000_0300, "OTW_TabProc"), (0x7000_0304, "OTW_UpDownProc")];
        let ctx = ApiContext {
            builtin: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
            procs: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (va, name.to_string())).collect()),
            ..ApiContext::default()
        };
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        let ex_style = if mirrored { user::rtl::WS_EX_LAYOUTRTL } else { 0 };
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, x: 100, y: 100, width: 400, height: 300, visible: true, class: "Program".into(), ex_style, ..Default::default() });
        ctx.shared.borrow_mut().gui.active_hwnd = PARENT;
        let mut host = Host { memory: crate::win32::nt6::testing::Sparse::new(ptr_size), log: Vec::new(), refuse: 0 };
        let params = user::CreateParams { class: "SysTabControl32".into(), style: 0x5000_0000 | style, parent: PARENT, x: 10, y: 10, width: size.0, height: size.1, menu: 64, ..Default::default() };
        let tabs = user::create_window(&ctx, &mut host, params);
        assert_ne!(tabs, 0);
        if item != (0, 0) {
            user::send(&ctx, &mut host, tabs, 0x1329, 0, item.0 as u32 | (item.1 as u32) << 16);
        }
        for at in 0..count {
            insert(&ctx, &mut host, tabs, at);
        }
        host.log.clear();
        (ctx, host, tabs)
    }

    /// A label 36 wide in the control's font, as tabs917's "Tab 0" is in
    /// Windows' (the labels' places in TCS_FIXEDWIDTH tabs follow from
    /// it).
    fn label(ctx: &ApiContext) -> Vec<u16> {
        label_of(ctx, 36)
    }

    /// A label `wide` pixels wide in the control's font (font 0).
    fn label_of(ctx: &ApiContext, wide: usize) -> Vec<u16> {
        // (The System font's, which a control without a font has, #2238.)
        let _ = ctx;
        let width = |text: &[u16]| crate::win32::gfx::system_face().text_width(&unicode::wide_to_ansi(text));
        let letters: Vec<(u16, i32)> = ('a'..='z').chain('A'..='Z').chain(" .,:;!|".chars()).map(|c| (c as u16, width(&[c as u16]))).collect();
        // The letters' widths add up: any that make it.
        let mut made: Vec<Option<Vec<u16>>> = vec![None; wide + 1];
        made[0] = Some(Vec::new());
        for total in 1..=wide {
            made[total] = letters.iter().filter(|l| l.1 > 0 && l.1 as usize <= total).find_map(|&(c, w)| {
                made[total - w as usize].clone().map(|mut text| {
                    text.push(c);
                    text
                })
            });
        }
        let text = made[wide].clone().unwrap_or_else(|| panic!("a label {wide} wide"));
        assert_eq!(width(&text), wide as i32);
        text
    }

    /// TCM_INSERTITEMW of a tab at `at`.
    fn insert(ctx: &ApiContext, host: &mut Host, tabs: u32, at: usize) {
        let text = label(ctx);
        unicode::write_wide(host, TEXT, &text, true);
        let view = View::new(host, &TCITEM, BLOCK);
        view.set(host, 0, TCIF_TEXT);
        view.set(host, 3, TEXT);
        assert_eq!(user::send(ctx, host, tabs, 0x133E, at as u32, BLOCK), at as u32);
    }

    fn updown_of(ctx: &ApiContext, tabs: u32) -> Option<crate::win32::GuestWindow> {
        ctx.shared.borrow().gui.windows.iter().find(|w| w.parent == tabs && w.class.eq_ignore_ascii_case("msctls_updown32")).cloned()
    }

    /// The control as tabs917's `dump_tabs` prints it.
    fn state(ctx: &ApiContext, host: &mut Host, tabs: u32) -> String {
        use core::fmt::Write;
        let (cw, ch) = ctx.shared.borrow().gui.window(tabs).map(user::client_size).unwrap();
        let answer = |host: &mut Host, msg: u32| user::send(ctx, host, tabs, msg, 0, 0) as i32;
        let mut line = format!("client {cw} x {ch}, selected {}, focus {}, rows {}; tabs", answer(host, 0x130B), answer(host, 0x132F), answer(host, 0x132C));
        for index in 0..answer(host, 0x1304) as u32 {
            assert_eq!(user::send(ctx, host, tabs, 0x130A, index, BLOCK), 1);
            let r = gdi::read_rect(host, BLOCK).unwrap();
            write!(line, " {},{}..{},{}", r.left, r.top, r.right, r.bottom).unwrap();
        }
        let Some(ud) = updown_of(ctx, tabs) else { return line + "; no up-down" };
        user::send(ctx, host, ud.hwnd, crate::win32::updown::UDM_GETRANGE32, BLOCK, BLOCK + 4);
        let (low, high) = (host.read_u32(BLOCK).unwrap() as i32, host.read_u32(BLOCK + 4).unwrap() as i32);
        let position = user::send(ctx, host, ud.hwnd, crate::win32::updown::UDM_GETPOS32, 0, 0) as i32;
        write!(line, "; up-down {} at {},{}..{},{} style {:08x} ex {:08x} id {} range {low}..{high} position {position}", if ud.visible { "shown" } else { "hidden" }, ud.x, ud.y, ud.x + ud.width, ud.y + ud.height, user::full_style(&ud), ud.ex_style, ud.id).unwrap();
        line
    }

    /// TCM_HITTEST along x at `y`, as tabs917 prints where it changes.
    fn hits(ctx: &ApiContext, host: &mut Host, tabs: u32, y: i32, to: i32) -> String {
        let mut line = String::new();
        let mut last = (-9, u32::MAX);
        for x in 0..to {
            let _ = host.write_u32(BLOCK, x as u32);
            let _ = host.write_u32(BLOCK + 4, y as u32);
            let item = user::send(ctx, host, tabs, 0x130D, 0, BLOCK) as i32;
            let now = (item, host.read_u32(BLOCK + 8).unwrap());
            if now != last {
                line += &format!(" {x}:{},{:x}", now.0, now.1);
                last = now;
            }
        }
        line.trim_start().to_string()
    }

    /// TCM_HITTEST along y at `x`, from -1, as tabs917 prints it.
    fn hits_down(ctx: &ApiContext, host: &mut Host, tabs: u32, x: i32, to: i32) -> String {
        let mut line = String::new();
        let mut last = (-9, u32::MAX);
        for y in -1..to {
            let _ = host.write_u32(BLOCK, x as u32);
            let _ = host.write_u32(BLOCK + 4, y as u32);
            let item = user::send(ctx, host, tabs, 0x130D, 0, BLOCK) as i32;
            let now = (item, host.read_u32(BLOCK + 8).unwrap());
            if now != last {
                line += &format!(" {y}:{},{:x}", now.0, now.1);
                last = now;
            }
        }
        line.trim_start().to_string()
    }

    /// A walk through the lines tabs917 printed for one window.
    struct Replay {
        lines: Vec<&'static str>,
        at: usize,
    }

    impl Replay {
        /// The lines of the unmirrored window, or the WS_EX_LAYOUTRTL one.
        fn new(mirrored: bool) -> Self {
            let start = ORACLE.find("a WS_EX_LAYOUTRTL window at").unwrap();
            let block = if mirrored { &ORACLE[start..] } else { &ORACLE[..start] };
            Self { lines: block.lines().collect(), at: 0 }
        }

        /// The next line that starts with `label`: what follows it, and
        /// what the parent was told since the line before.
        fn next(&mut self, label: &str) -> (&'static str, Vec<String>) {
            let mut told = Vec::new();
            while let Some(line) = self.lines.get(self.at) {
                self.at += 1;
                let line = line.trim_start();
                if let Some(rest) = line.strip_prefix(label).and_then(|rest| rest.strip_prefix(": ")) {
                    return (rest, told);
                }
                if line.starts_with("the parent:") {
                    told.push(line.to_string());
                } else if !line.starts_with("the tab control:") && !line.starts_with("a click 5 inside") {
                    told.clear();
                }
            }
            panic!("no line \"{label}\" left");
        }

        /// The control is as the next line labelled `label` says, and
        /// the parent was told what the lines before it say (with
        /// `told`: the program printed it there).
        fn expect(&mut self, label: &str, ctx: &ApiContext, host: &mut Host, tabs: u32, told: bool) {
            let (line, parent) = self.next(label);
            let ours = state(ctx, host, tabs);
            // A hidden up-down's range and position are what they were.
            let cut = |text: &str| if text.contains("up-down hidden") { text.split(" range").next().unwrap().to_string() } else { text.to_string() };
            assert_eq!(cut(&ours), cut(line), "{label} (line {})", self.at);
            let log = core::mem::take(&mut host.log);
            if told {
                assert_eq!(log, parent, "{label} (line {})", self.at);
            }
        }
    }

    fn resize(ctx: &ApiContext, host: &mut Host, tabs: u32, width: i32) {
        // SWP_NOMOVE | SWP_NOZORDER
        user::set_window_pos(ctx, host, tabs, 0, 0, 0, width, 28, 0x6);
    }

    /// A click on the up-down, 5 inside its client right or left.
    fn press(ctx: &ApiContext, host: &mut Host, tabs: u32, right: bool) {
        let ud = updown_of(ctx, tabs).expect("an up-down").hwnd;
        let at = (if right { SCROLL_WIDTH - 5 } else { 5 }) as u32 | 10 << 16;
        user::send(ctx, host, ud, WM_LBUTTONDOWN, 1, at);
        user::send(ctx, host, ud, 0x0202, 0, at);
    }

    fn click_tab(ctx: &ApiContext, host: &mut Host, tabs: u32, x: i32) {
        user::send(ctx, host, tabs, WM_LBUTTONDOWN, 1, x as u32 | 12 << 16);
        user::send(ctx, host, tabs, 0x0202, 0, x as u32 | 12 << 16);
    }

    fn key(ctx: &ApiContext, host: &mut Host, tabs: u32, vk: u32) {
        user::send(ctx, host, tabs, user::WM_KEYDOWN, vk, 0);
        user::send(ctx, host, tabs, 0x0101, vk, 0);
    }

    /// #917: a tab control whose tabs do not fit scrolls them with an
    /// up-down, as Windows' does: every line tabs917 printed of it on
    /// Windows Server 2022 and 2025 (comctl32 version 5, run
    /// 50482346371), in an unmirrored and in a WS_EX_LAYOUTRTL window,
    /// in both layouts. When the up-down comes (the last tab's end at or
    /// past the client area's) and goes (hidden where it was); its place
    /// by the control's width and the tabs' height, its style, id and
    /// range; a click on its buttons (UDN_DELTAPOS handed to the parent,
    /// the tabs a tab further); which tab TCM_SETCURSEL, the keys, a
    /// click on a tab cut off by the up-down and TCM_SETCURFOCUS scroll
    /// to; WM_HSCROLL from the program; tabs deleted while scrolled;
    /// TCM_HITTEST's label; the default tab size (#968); TCS_BOTTOM, and
    /// what Windows shows after the tabs scrolled past the new range are
    /// deleted or the control is made wider (#969: its rectangles and its
    /// up-down disagree there until the next change). Left out:
    /// TCS_MULTILINE's rows.
    #[test]
    fn tabs_that_do_not_fit_scroll_with_an_up_down_as_windows_does() {
        for (ptr_size, mirrored) in [(4, false), (8, false), (4, true), (8, true)] {
            let mut replay = Replay::new(mirrored);
            let r = &mut replay;

            // One more tab at a time.
            let (ctx, mut host, tabs) = control(ptr_size, mirrored, TCS_FIXEDWIDTH, (220, 28), 0, (50, 20));
            for count in 1..=6 {
                insert(&ctx, &mut host, tabs, count - 1);
                r.expect(&format!("{count} tabs"), &ctx, &mut host, tabs, false);
            }
            for y in [12, 1, 23] {
                assert_eq!(hits(&ctx, &mut host, tabs, y, 220), r.next(&format!("TCM_HITTEST along x at y {y} (item, flags)")).0, "y {y}");
            }
            for count in [5, 4, 3] {
                user::send(&ctx, &mut host, tabs, 0x1308, count, 0);
                r.expect(&format!("{count} tabs"), &ctx, &mut host, tabs, false);
            }

            // The control's width against the tabs' end.
            let (ctx, mut host, tabs) = control(ptr_size, mirrored, TCS_FIXEDWIDTH, (220, 28), 3, (50, 20));
            for width in (146..=158).rev() {
                resize(&ctx, &mut host, tabs, width);
                r.expect(&format!("{width} wide"), &ctx, &mut host, tabs, false);
            }
            for width in 147..=158 {
                resize(&ctx, &mut host, tabs, width);
                r.expect(&format!("back to {width} wide"), &ctx, &mut host, tabs, false);
            }
            for width in 150..=154 {
                let (ctx, mut host, tabs) = control(ptr_size, mirrored, TCS_FIXEDWIDTH, (width, 28), 3, (50, 20));
                r.expect(&format!("{width} wide"), &ctx, &mut host, tabs, false);
            }

            // Which tab a selection scrolls to.
            for width in [200, 250, 300] {
                let (ctx, mut host, tabs) = control(ptr_size, mirrored, TCS_FIXEDWIDTH, (width, 28), 6, (54, 20));
                r.expect(&format!("{width} wide, at first"), &ctx, &mut host, tabs, false);
                for select in [1, 2, 3, 4, 5, 4, 3, 2, 1, 0, 5, 2, 0, 3, 0, 4] {
                    user::send(&ctx, &mut host, tabs, 0x130C, select, 0);
                    r.expect(&format!("{width} wide, TCM_SETCURSEL {select}"), &ctx, &mut host, tabs, false);
                }
                user::send(&ctx, &mut host, tabs, 0x130C, 0, 0);
                for x in [width - 45, width - 35] {
                    click_tab(&ctx, &mut host, tabs, x);
                    r.expect(&format!("{width} wide, from 0 a click at {x},12"), &ctx, &mut host, tabs, false);
                    user::send(&ctx, &mut host, tabs, 0x130C, 0, 0);
                }
                user::send(&ctx, &mut host, tabs, user::WM_KEYDOWN, 0x23, 0);
                r.expect(&format!("{width} wide, End"), &ctx, &mut host, tabs, false);
                user::send(&ctx, &mut host, tabs, user::WM_KEYDOWN, 0x25, 0);
                user::send(&ctx, &mut host, tabs, user::WM_KEYDOWN, 0x25, 0);
                r.expect(&format!("{width} wide, Left twice"), &ctx, &mut host, tabs, false);
            }

            // The up-down's place by the tabs' height (item height 0:
            // the font's, 21, #968).
            for (width, height, item) in [(120, 28, 0), (120, 28, 16), (120, 28, 21), (120, 28, 30), (120, 60, 30), (120, 60, 40), (120, 60, 0), (200, 28, 0), (200, 100, 12), (200, 100, 60)] {
                let (ctx, mut host, tabs) = control(ptr_size, mirrored, TCS_FIXEDWIDTH, (width, height), 6, (54, item));
                r.expect(&format!("control {width} x {height}, item height {item}"), &ctx, &mut host, tabs, false);
            }
            // Labels 36 wide in tabs of the least width, 54 (#968).
            for width in [120, 380] {
                let (ctx, mut host, tabs) = control(ptr_size, mirrored, 0, (width, 28), 6, (0, 0));
                r.expect(&format!("labels \"Tab N\" in the default font, {width} x 28"), &ctx, &mut host, tabs, false);
                if width == 380 {
                    assert_eq!(font_metrics(&ctx, tabs).0, 16, "the font 16 high");
                    assert_eq!(hits(&ctx, &mut host, tabs, 12, 380), r.next("TCM_HITTEST along x at y 12 (item, flags)").0);
                    for x in [20, 70] {
                        assert_eq!(hits_down(&ctx, &mut host, tabs, x, 28), r.next(&format!("TCM_HITTEST along y at x {x} (item, flags)")).0);
                    }
                }
            }
            let (ctx, _, tabs) = control(ptr_size, mirrored, TCS_FIXEDWIDTH | TCS_MULTILINE, (120, 60), 6, (54, 0));
            assert!(r.next("TCS_MULTILINE, 120 x 60").0.ends_with("; no up-down"));
            assert!(updown_of(&ctx, tabs).is_none(), "TCS_MULTILINE");
            let (ctx, mut host, tabs) = control(ptr_size, mirrored, TCS_FIXEDWIDTH | TCS_BUTTONS, (120, 28), 6, (54, 0));
            r.expect("TCS_BUTTONS, 120 x 28", &ctx, &mut host, tabs, false);
            // (#969: the tabs along the bottom, the up-down 2 under their
            // top.)
            let (ctx, mut host, tabs) = control(ptr_size, mirrored, TCS_FIXEDWIDTH | TCS_BOTTOM, (120, 60), 6, (54, 0));
            r.expect("TCS_BOTTOM, 120 x 60", &ctx, &mut host, tabs, false);

            // The up-down's buttons.
            let (ctx, mut host, tabs) = control(ptr_size, mirrored, TCS_FIXEDWIDTH, (120, 28), 6, (54, 20));
            r.expect("at first", &ctx, &mut host, tabs, false);
            assert_eq!(hits(&ctx, &mut host, tabs, 12, 120), r.next("TCM_HITTEST along x at y 12 (item, flags)").0);
            for _ in 0..7 {
                press(&ctx, &mut host, tabs, true);
                r.expect("then", &ctx, &mut host, tabs, true);
            }
            assert_eq!(hits(&ctx, &mut host, tabs, 12, 120), r.next("TCM_HITTEST along x at y 12 (item, flags)").0);
            for _ in 0..7 {
                press(&ctx, &mut host, tabs, false);
                r.expect("then", &ctx, &mut host, tabs, true);
            }

            // The selection brought into view.
            for select in [1, 2, 3, 4, 5, 4, 3, 2, 1, 0, 5, 0, 3] {
                user::send(&ctx, &mut host, tabs, 0x130C, select, 0);
                r.expect(&format!("TCM_SETCURSEL {select}"), &ctx, &mut host, tabs, true);
            }
            for _ in 0..6 {
                press(&ctx, &mut host, tabs, true);
            }
            r.expect("at the end", &ctx, &mut host, tabs, true);
            for _ in 0..6 {
                press(&ctx, &mut host, tabs, false);
            }
            r.expect("at the start", &ctx, &mut host, tabs, true);
            user::send(&ctx, &mut host, tabs, 0x130C, 3, 0);
            r.expect("TCM_SETCURSEL 3 again (already selected)", &ctx, &mut host, tabs, true);
            user::send(&ctx, &mut host, tabs, 0x1330, 5, 0);
            r.expect("TCM_SETCURFOCUS 5", &ctx, &mut host, tabs, true);
            user::send(&ctx, &mut host, tabs, 0x130C, 0, 0);
            r.expect("TCM_SETCURSEL 0", &ctx, &mut host, tabs, true);

            // The keys.
            for (vk, name) in [(0x27, "Right"), (0x27, "Right"), (0x27, "Right"), (0x27, "Right"), (0x27, "Right"), (0x25, "Left"), (0x25, "Left"), (0x25, "Left"), (0x25, "Left"), (0x25, "Left"), (0x23, "End"), (0x24, "Home")] {
                key(&ctx, &mut host, tabs, vk);
                r.expect(name, &ctx, &mut host, tabs, true);
            }

            // A click on the tab the up-down cuts off.
            for _ in 0..3 {
                click_tab(&ctx, &mut host, tabs, 70);
                r.expect("then", &ctx, &mut host, tabs, true);
            }

            // WM_HSCROLL from the program.
            let ud = updown_of(&ctx, tabs).unwrap().hwnd;
            user::send(&ctx, &mut host, tabs, 0x130C, 0, 0);
            r.expect("TCM_SETCURSEL 0", &ctx, &mut host, tabs, true);
            for (name, code, position, from) in [
                ("SB_THUMBPOSITION 3, lParam 0", SB_THUMBPOSITION, 3, 0),
                ("SB_THUMBPOSITION 1 from the up-down", SB_THUMBPOSITION, 1, ud),
                ("SB_THUMBPOSITION 9 from the up-down", SB_THUMBPOSITION, 9, ud),
                ("SB_LINERIGHT from the up-down", 1, 0, ud),
                ("SB_THUMBPOSITION 0 from the up-down", SB_THUMBPOSITION, 0, ud),
            ] {
                user::send(&ctx, &mut host, tabs, WM_HSCROLL, code | position << 16, from);
                r.expect(name, &ctx, &mut host, tabs, true);
            }
            user::send(&ctx, &mut host, ud, crate::win32::updown::UDM_SETPOS32, 0, 2);
            r.expect("UDM_SETPOS32 2 on the up-down", &ctx, &mut host, tabs, true);
            user::send(&ctx, &mut host, ud, crate::win32::updown::UDM_SETPOS32, 0, 0);

            // Tabs deleted while scrolled.
            user::send(&ctx, &mut host, tabs, WM_HSCROLL, SB_THUMBPOSITION | 3 << 16, ud);
            r.expect("scrolled to 3", &ctx, &mut host, tabs, true);
            for index in [5, 4, 3, 2] {
                user::send(&ctx, &mut host, tabs, 0x1308, index, 0);
                r.expect(&format!("tab {index} deleted"), &ctx, &mut host, tabs, true);
            }
            // (#969: the tabs laid out from the first shown before, gone
            // or not; the up-down's position kept while it is hidden.)
            for at in 2..6 {
                insert(&ctx, &mut host, tabs, at);
            }
            r.expect("six tabs again", &ctx, &mut host, tabs, false);
            user::send(&ctx, &mut host, tabs, WM_HSCROLL, SB_THUMBPOSITION | 3 << 16, ud);
            r.expect("scrolled to 3", &ctx, &mut host, tabs, true);
            for width in [200, 280, 330, 400, 120] {
                resize(&ctx, &mut host, tabs, width);
                r.expect(&format!("{width} wide"), &ctx, &mut host, tabs, false);
            }
            user::send(&ctx, &mut host, tabs, 0x1309, 0, 0);
            r.expect("TCM_DELETEALLITEMS", &ctx, &mut host, tabs, false);

            // The mirrored window's own lines: the up-down is mirrored
            // with the control, its client right the screen's left.
            if mirrored {
                let (ctx, mut host, tabs) = control(ptr_size, mirrored, TCS_FIXEDWIDTH, (120, 28), 6, (54, 20));
                assert!(r.lines.iter().any(|l| l.trim_start() == "the control's ex style 00400000; the up-down on the screen at 0..40 of the control's 0..120"));
                let ud = updown_of(&ctx, tabs).unwrap().hwnd;
                let (left, own) = {
                    let shared = ctx.shared.borrow();
                    (user::window_screen_origin(&shared.gui, ud).0, user::window_screen_origin(&shared.gui, tabs).0)
                };
                assert_eq!(left - own, 0, "at the control's left on the screen");
                r.expect("at first", &ctx, &mut host, tabs, false);
                for right in [true, true, false] {
                    press(&ctx, &mut host, tabs, right);
                    r.expect("then", &ctx, &mut host, tabs, true);
                }
                user::send(&ctx, &mut host, tabs, 0x130C, 5, 0);
                r.expect("TCM_SETCURSEL 5", &ctx, &mut host, tabs, true);
            }
        }
    }

    // ── The tabs' default size (#968) ──

    const ORACLE968: &str = include_str!("testdata/tabs968-windows.txt");
    const ORACLE968_V6: &str = include_str!("testdata/tabs968v6-windows.txt");

    /// The text widths tabs968's labels have on Windows ("text 8" ...).
    const WIDTHS968: [usize; 7] = [8, 16, 36, 44, 52, 73, 128];

    /// A control 1000 x 60 with tabs968's seven labels, as wide as
    /// Windows' in OTW's font; `themed`: comctl32 version 6.
    fn control968(style: u32, themed: bool) -> (ApiContext, Host, u32) {
        let (ctx, mut host, tabs) = control(4, false, style, (1000, 60), 0, (0, 0));
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        for (at, &wide) in WIDTHS968.iter().enumerate() {
            let text = label_of(&ctx, wide);
            unicode::write_wide(&mut host, TEXT, &text, true);
            let view = View::new(&mut host, &TCITEM, BLOCK);
            view.set(&mut host, 0, TCIF_TEXT);
            view.set(&mut host, 3, TEXT);
            user::send(&ctx, &mut host, tabs, 0x133E, at as u32, BLOCK);
        }
        (ctx, host, tabs)
    }

    /// The tabs as tabs968 prints them: " [2 2..56,23 text 8] ...".
    fn tabs968(ctx: &ApiContext, host: &mut Host, tabs: u32) -> String {
        let texts = tab_texts(ctx, tabs);
        let mut line = String::new();
        for (index, text) in texts.iter().enumerate() {
            assert_eq!(user::send(ctx, host, tabs, 0x130A, index as u32, BLOCK), 1);
            let r = gdi::read_rect(host, BLOCK).unwrap();
            line += &format!(" [{} {}..{},{} text {}]", r.left, r.top, r.right, r.bottom, crate::win32::gfx::system_face().text_width(&unicode::wide_to_ansi(text)));
        }
        line
    }

    /// The next line of `oracle` that starts with `label` (trimmed), and
    /// its tabs: what follows "rows 1;".
    fn line968<'a>(oracle: &'a str, from: &mut usize, label: &str) -> &'a str {
        let lines: Vec<&str> = oracle.lines().collect();
        while *from < lines.len() {
            let line = lines[*from].trim_start();
            *from += 1;
            if let Some(rest) = line.strip_prefix(label).and_then(|r| r.strip_prefix(": ")) {
                return rest.split_once("rows 1;").map_or(rest, |(_, tabs)| tabs);
            }
        }
        panic!("no line {label:?}");
    }

    /// #968: a tab is its label and the padding either side (6), but no
    /// narrower than six of its font's average widths and the padding
    /// (54 in the default font); as high as the font and 5 (21). The
    /// least width follows TCM_SETMINTABWIDTH, and -1 brings the font's
    /// back; its answers differ in version 5 and 6. A TCS_FIXEDWIDTH tab
    /// without TCM_SETITEMSIZE is 96 wide, its label in the middle
    /// (TCS_FORCELABELLEFT: at the padding); TCS_BUTTONS buttons are 3
    /// higher and 3 apart, 10 with TCS_FLATBUTTONS. Windows: tabs968
    /// (Server 2025, comctl32 5 and 6, run 50496630221).
    #[test]
    fn a_tabs_default_size_is_windows() {
        let at = &mut 0;
        let (ctx, mut host, tabs) = control968(0, false);
        assert_eq!(font_metrics(&ctx, tabs), (16, 7), "the default font: 16 high, 7 average");
        assert_eq!(tabs968(&ctx, &mut host, tabs), line968(ORACLE968, at, "the default font"));
        assert_eq!(hits(&ctx, &mut host, tabs, 12, 400), line968(ORACLE968, at, "TCM_HITTEST along x at y 12 (item, flags)"));
        // TCM_SETMINTABWIDTH's answers, then the tabs with each.
        let sequence = [0, -1, 20, 80, 100, -1, 0];
        for (oracle, themed) in [(ORACLE968, false), (ORACLE968_V6, true)] {
            let (ctx, mut host, tabs) = control968(0, themed);
            let answers: Vec<String> = sequence.iter().map(|&m| format!("{m}->{}", user::send(&ctx, &mut host, tabs, 0x1331, 0, m as u32) as i32)).collect();
            let mut from = 0;
            assert_eq!(answers.join(" "), line968(oracle, &mut from, "TCM_SETMINTABWIDTH answers (the old one)"), "themed {themed}");
            for &m in &sequence[..sequence.len() - 1] {
                user::send(&ctx, &mut host, tabs, 0x1331, 0, m as u32);
                assert_eq!(tabs968(&ctx, &mut host, tabs), line968(oracle, &mut from, &format!("TCM_SETMINTABWIDTH {m}")), "themed {themed}, {m}");
                if m == 0 {
                    assert_eq!(hits(&ctx, &mut host, tabs, 12, 200), line968(oracle, &mut from, "TCM_HITTEST along x at y 12 (item, flags)"));
                }
            }
        }
        // The styles.
        let at = &mut ORACLE968.lines().position(|l| l.starts_with("  styles, the default font")).unwrap();
        for (name, style, along) in [
            ("TCS_BUTTONS", TCS_BUTTONS, 0),
            ("TCS_FLATBUTTONS | TCS_BUTTONS", TCS_FLATBUTTONS | TCS_BUTTONS, 0),
            ("TCS_FIXEDWIDTH", TCS_FIXEDWIDTH, 500),
            ("TCS_FORCELABELLEFT | TCS_FIXEDWIDTH", TCS_FORCELABELLEFT | TCS_FIXEDWIDTH, 500),
        ] {
            let (ctx, mut host, tabs) = control968(style, false);
            assert_eq!(tabs968(&ctx, &mut host, tabs), line968(ORACLE968, at, name), "{name}");
            if along != 0 {
                assert_eq!(hits(&ctx, &mut host, tabs, 12, along), line968(ORACLE968, at, "TCM_HITTEST along x at y 12 (item, flags)"), "{name}");
            }
        }
    }

    /// #968, #969: an image list makes each tab with an image its image's
    /// width and a padding wider, as high as the images and 3 when that
    /// is more than the font's height and 5 (32 high: 35), and TCM_HITTEST
    /// answers TCHT_ONITEMICON (2) on the image, one past the padding to
    /// its end. Windows: tabs968's "images" lines (16 x 16, 32 x 32,
    /// 8 x 8, 16 x 30; TCM_SETMINTABWIDTH 0).
    #[test]
    fn a_tabs_image_is_hit_and_sized_as_on_windows() {
        let lines: Vec<&str> = ORACLE968.lines().skip_while(|l| l.trim_start() != "images:").collect();
        let mut at = 0;
        for (width, height) in [(16, 16), (32, 32), (8, 8), (16, 30)] {
            let (ctx, mut host, tabs) = control968(0, false);
            let list = 0x00A1_0001;
            ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(list, crate::win32::commctrl::ImageList { width, height, ..Default::default() });
            user::send(&ctx, &mut host, tabs, 0x1303, 0, list);
            with_tabs(&ctx, tabs, |t| t.tabs.iter_mut().for_each(|tab| tab.image = 0));
            for step in ["", "TCM_SETMINTABWIDTH 0"] {
                if !step.is_empty() {
                    user::send(&ctx, &mut host, tabs, 0x1331, 0, 0);
                }
                let label = if step.is_empty() { format!("an image list {width} x {height}, every tab image 0") } else { step.to_string() };
                let ours = tabs968(&ctx, &mut host, tabs);
                // (Past the up-down Windows' layout and OTW's agree too;
                // the probe printed what it laid out.)
                let theirs = line968(&lines.join("\n"), &mut at, &label).to_string();
                assert_eq!(ours, theirs, "{width} x {height}: {label}");
                let line = lines.iter().skip(at).find(|l| l.trim_start().starts_with("TCM_HITTEST along x")).unwrap();
                let windows = line.split_once(": ").unwrap().1;
                let ours = hits(&ctx, &mut host, tabs, 12, 1000);
                assert!(ours.starts_with(windows), "{width} x {height} {label}:\n ours {ours}\n Windows {windows}");
                if (width, height) != (16, 16) {
                    break;
                }
            }
        }
    }

    /// #968: in every font tabs968 set on Windows (Tahoma 8 to 24,
    /// Segoe UI, Arial, DEFAULT_GUI_FONT) a tab is no narrower than six
    /// of the font's average widths and the padding, and as high as the
    /// font and 5; and so in OTW for a TrueType font of its own.
    #[test]
    fn a_tabs_least_width_and_height_follow_its_font() {
        let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
        let mut fonts = 0;
        for line in ORACLE968.lines().skip_while(|l| !l.starts_with("  TCM_SETMINTABWIDTH's first answer")).skip(1).take_while(|l| l.starts_with("    ")) {
            // "Tahoma -24: answered 54 before WM_SETFONT, 78 after: font 29 high, 11 average ...; [2 2..80,36 text 13] ..."
            let (head, tabs) = line.split_once("rows 1;").unwrap();
            let after = numbers(head.split_once("before WM_SETFONT, ").unwrap().1);
            let (least, height, average) = (after[0], after[1], after[2]);
            assert_eq!(least, 6 * average + 2 * PADDING, "{line}");
            for tab in tabs.split('[').skip(1) {
                let n = numbers(tab);
                let (width, tab_height, text) = (n[2] - n[0], n[3] - n[1], n[4]);
                assert_eq!((width, tab_height), ((text + 2 * PADDING).max(least), height + over_font(PADDING_Y)), "{line}");
            }
            fonts += 1;
        }
        assert_eq!(fonts, 8);
        // OTW, in DejaVu Sans 16 (when the fonts folder has it).
        let ctx = ApiContext::default();
        let lf = gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"DejaVu Sans".to_vec() };
        let font = ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Font(lf));
        let Some(truetype) = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), font).filter(|f| f.face.win_family == "DejaVu Sans") else {
            eprintln!("skipping: DejaVu Sans is not in the fonts folder");
            return;
        };
        let hwnd = 0x400;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTabControl32".into(), font, ..Default::default() });
        let tm = truetype.text_metrics();
        let mut tabs = Tabs::default();
        tabs.tabs.push(Tab { text: "i".encode_utf16().collect(), image: -1, ..Tab::default() });
        let r = rects(&ctx, hwnd, &tabs)[0];
        assert_eq!((r.width(), r.height()), (6 * tm.average_width + 2 * PADDING, tm.height + over_font(PADDING_Y)));
    }

    const ORACLE980: &str = include_str!("testdata/tabs980-windows.txt");
    const ORACLE980_V6: &str = include_str!("testdata/tabs980v6-windows.txt");

    /// tabs980's lines, read in order as the replay asks for them.
    struct Replay980 {
        lines: Vec<&'static str>,
        at: usize,
        themed: bool,
    }

    /// A tab as tabs980 prints it: its rectangle and its label's width.
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Tab980 {
        rect: Rect,
        text: i32,
    }

    /// What a line says that does not hang on the font's own widths: the
    /// tabs' top and height over the font, the room beside the widest
    /// label (twice the padding), and the first tab's width over six
    /// average widths when it is held to the least width.
    fn shape980(font: (i32, i32), tabs: &[Tab980]) -> (i32, i32, i32, Option<i32>) {
        let first = tabs[0];
        let last = tabs[tabs.len() - 1];
        let room = last.rect.width() - last.text;
        let least = (first.rect.width() - first.text > room).then(|| first.rect.width() - 6 * font.1);
        (first.rect.top, first.rect.height() - font.0, room, least)
    }

    fn numbers980(text: &str) -> Vec<i32> {
        text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect()
    }

    impl Replay980 {
        fn new(themed: bool) -> Self {
            Self { lines: if themed { ORACLE980_V6 } else { ORACLE980 }.lines().collect(), at: 0, themed }
        }

        /// The next line labelled `label`: the font's height and average
        /// width and the tabs.
        fn tabs(&mut self, label: &str) -> ((i32, i32), Vec<Tab980>) {
            while self.at < self.lines.len() {
                let line = self.lines[self.at].trim_start();
                self.at += 1;
                if let Some(rest) = line.strip_prefix(label).and_then(|r| r.strip_prefix(": font ")) {
                    let (font, tabs) = rest.split_once(';').unwrap();
                    let f = numbers980(font);
                    let tabs = tabs
                        .split('[')
                        .skip(1)
                        .map(|t| {
                            let n = numbers980(t);
                            Tab980 { rect: Rect::new(n[0], n[1], n[2], n[3]), text: n[4] }
                        })
                        .collect();
                    return ((f[0], f[1]), tabs);
                }
            }
            panic!("no line {label:?}");
        }

        /// The hits line right after the last tabs line.
        fn hits(&mut self) -> &'static str {
            let line = self.lines[self.at].trim_start().strip_prefix("hits: ").expect("a hits line");
            self.at += 1;
            line
        }

        /// The control's tabs as OTW lays them out, against the next line
        /// labelled `label`: the same, in the default font (whose labels
        /// the replay makes as wide as Windows'), else the same shape.
        fn check(&mut self, label: &str, ctx: &ApiContext, host: &mut Host, tabs: u32, hits_too: bool) {
            let (font, theirs) = self.tabs(label);
            let widths = label_widths(ctx, tabs, &with_tabs(ctx, tabs, |t| t.clone()));
            let ours: Vec<Tab980> = (0..theirs.len())
                .map(|i| {
                    assert_eq!(user::send(ctx, host, tabs, 0x130A, i as u32, BLOCK), 1);
                    Tab980 { rect: gdi::read_rect(host, BLOCK).unwrap(), text: widths[i] }
                })
                .collect();
            let what = format!("version {}: {label}", if self.themed { 6 } else { 5 });
            if font == (16, 7) {
                assert_eq!(ours, theirs, "{what}");
            } else {
                // (OTW's labels are Windows' widths in the default font
                // only: in another the first tab may be held to the least
                // width in one and not the other.)
                let metrics = font_metrics(ctx, tabs);
                let (mine, windows) = (shape980(metrics, &ours), shape980(font, &theirs));
                assert_eq!((mine.0, mine.1, mine.2), (windows.0, windows.1, windows.2), "{what} (top, height over the font, room)");
                let first = ours[0];
                let unheld = first.text + mine.2;
                match windows.3 {
                    Some(least) => assert_eq!(first.rect.width(), unheld.max(6 * metrics.1 + least), "{what}: the least width"),
                    None => assert!(first.rect.width() >= unheld, "{what}: the first tab"),
                }
            }
            if hits_too {
                let windows = self.hits();
                let ours = hits(ctx, host, tabs, 12, 400);
                if font == (16, 7) {
                    assert_eq!(ours, windows, "{what}: TCM_HITTEST");
                } else {
                    // Where the first tab's label or image is first hit.
                    let first = |line: &str| line.split(' ').find(|h| h.ends_with(",4") || h.ends_with(",2")).map(|h| h.split(':').next().unwrap().parse::<i32>().unwrap());
                    assert_eq!(first(&ours), first(windows), "{what}: TCM_HITTEST's first label or image\n ours {ours}\n Windows {windows}");
                }
            }
        }
    }

    /// A control 1000 x 60 without tabs, in version 5 or 6.
    fn make980(style: u32, themed: bool) -> (ApiContext, Host, u32) {
        let (ctx, host, tabs) = control(4, false, style, (1000, 60), 0, (0, 0));
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        (ctx, host, tabs)
    }

    /// TCM_INSERTITEMW (TCM_SETITEMW with `set`) of a label `wide`
    /// pixels wide in the default font at `at`, with image `image`.
    fn item980(ctx: &ApiContext, host: &mut Host, tabs: u32, at: usize, wide: usize, image: Option<i32>, set: bool) {
        let text = label_of(ctx, wide);
        unicode::write_wide(host, TEXT, &text, true);
        let view = View::new(host, &TCITEM, BLOCK);
        view.set(host, 0, TCIF_TEXT | if image.is_some() { TCIF_IMAGE } else { 0 });
        view.set(host, 3, TEXT);
        view.set(host, 5, image.unwrap_or(-1) as u32);
        user::send(ctx, host, tabs, if set { 0x133D } else { 0x133E }, at as u32, BLOCK);
    }

    fn fill980(ctx: &ApiContext, host: &mut Host, tabs: u32, image: Option<i32>) {
        for (at, &wide) in WIDTHS968.iter().enumerate() {
            item980(ctx, host, tabs, at, wide, image, false);
        }
    }

    fn pad980(ctx: &ApiContext, host: &mut Host, tabs: u32, (x, y): (i32, i32)) {
        user::send(ctx, host, tabs, 0x132B, 0, x as u32 | (y as u32) << 16);
    }

    fn images980(ctx: &ApiContext, host: &mut Host, tabs: u32) {
        let list = 0x00A1_0001;
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(list, crate::win32::commctrl::ImageList { width: 16, height: 16, ..Default::default() });
        user::send(ctx, host, tabs, 0x1303, 0, list);
    }

    fn font980(ctx: &ApiContext, height: i32, face: &str) -> u32 {
        let lf = gdi::LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() };
        ctx.shared.borrow_mut().gdi.insert(gdi::GdiObject::Font(lf))
    }

    const SYSTEM_FONT980: u32 = gdi::STOCK_BASE + 13 * 4;
    const GUI_FONT980: u32 = gdi::STOCK_BASE + 17 * 4;

    /// #980: TCM_SETPADDING only keeps a padding. Sent after the tabs it
    /// changes nothing until a tab is inserted (the tabs laid out with
    /// its horizontal padding, the least width and the height as they
    /// were) or a label, the font or the image list changes (the least
    /// width, six average widths and twice the padding, and the height,
    /// the font's and twice the vertical padding less 1, no less than
    /// 2, worked out again too). Comctl32 version 5 works a
    /// TCM_SETMINTABWIDTH out when the tabs are next asked for, with the
    /// padding then; version 6 at once. Sent before the tabs, the padding
    /// widens them and moves their labels (no less than 2 in) but leaves
    /// the least width and height until the font changes. Windows:
    /// tabs980 (Server 2025, comctl32 5 and 6, run 50504304986), every
    /// line replayed.
    #[test]
    fn tcm_setpadding_acts_when_windows_lays_the_tabs_out() {
        for themed in [false, true] {
            let mut r = Replay980::new(themed);
            // After the tabs.
            for pad in [(0, 0), (2, 2), (6, 3), (10, 5), (20, 1), (16, 0), (16, 8)] {
                let (ctx, mut host, tabs) = make980(0, themed);
                let host = &mut host;
                fill980(&ctx, host, tabs, None);
                pad980(&ctx, host, tabs, pad);
                let name = format!("{}, {}", pad.0, pad.1);
                r.check(&name, &ctx, host, tabs, true);
                item980(&ctx, host, tabs, 0, 28, None, false);
                r.check(&format!("{name}, then a tab inserted first"), &ctx, host, tabs, false);
                item980(&ctx, host, tabs, 1, 62, None, true);
                r.check(&format!("{name}, then tab 1 renamed"), &ctx, host, tabs, false);
                resize(&ctx, host, tabs, 900);
                r.check(&format!("{name}, then resized"), &ctx, host, tabs, false);
                user::send(&ctx, host, tabs, 0x0030, GUI_FONT980, 1);
                r.check(&format!("{name}, then WM_SETFONT DEFAULT_GUI_FONT"), &ctx, host, tabs, true);
                images980(&ctx, host, tabs);
                r.check(&format!("{name}, then an image list 16 x 16"), &ctx, host, tabs, false);
            }
            // TCM_SETMINTABWIDTH and TCM_SETPADDING after the tabs.
            let (ctx, mut host, tabs) = make980(0, themed);
            let host = &mut host;
            let min = |host: &mut Host, m: i32| user::send(&ctx, host, tabs, 0x1331, 0, m as u32);
            fill980(&ctx, host, tabs, None);
            min(host, -1);
            r.check("TCM_SETMINTABWIDTH -1", &ctx, host, tabs, false);
            min(host, -1);
            r.check("TCM_SETMINTABWIDTH -1 twice", &ctx, host, tabs, false);
            pad980(&ctx, host, tabs, (10, 5));
            r.check("then TCM_SETPADDING 10, 5", &ctx, host, tabs, false);
            let (ctx, mut host, tabs) = make980(0, themed);
            let host = &mut host;
            let min = |host: &mut Host, m: i32| user::send(&ctx, host, tabs, 0x1331, 0, m as u32);
            fill980(&ctx, host, tabs, None);
            min(host, 0);
            pad980(&ctx, host, tabs, (10, 5));
            r.check("TCM_SETMINTABWIDTH 0, TCM_SETPADDING 10, 5", &ctx, host, tabs, false);
            min(host, -1);
            r.check("then TCM_SETMINTABWIDTH -1", &ctx, host, tabs, true);
            let (ctx, mut host, tabs) = make980(0, themed);
            let host = &mut host;
            let min = |host: &mut Host, m: i32| user::send(&ctx, host, tabs, 0x1331, 0, m as u32);
            fill980(&ctx, host, tabs, None);
            pad980(&ctx, host, tabs, (10, 5));
            min(host, 30);
            r.check("TCM_SETPADDING 10, 5, TCM_SETMINTABWIDTH 30", &ctx, host, tabs, false);
            min(host, -1);
            r.check("then TCM_SETMINTABWIDTH -1", &ctx, host, tabs, false);
            let (ctx, mut host, tabs) = make980(0, themed);
            let host = &mut host;
            fill980(&ctx, host, tabs, None);
            user::send(&ctx, host, tabs, 0x1331, 0, u32::MAX);
            pad980(&ctx, host, tabs, (10, 5));
            r.check("TCM_SETMINTABWIDTH -1 once, TCM_SETPADDING 10, 5", &ctx, host, tabs, true);
            // Before the tabs.
            for pad in [(0, 3), (1, 3), (2, 3), (3, 3), (4, 3), (5, 3), (7, 3), (8, 3), (12, 3), (16, 3), (6, 0), (6, 1), (6, 2), (6, 4), (6, 5), (6, 6), (6, 8), (6, 12), (16, 0), (0, 0)] {
                let name = format!("{}, {}", pad.0, pad.1);
                let (ctx, mut host, tabs) = make980(0, themed);
                let host = &mut host;
                let big = font980(&ctx, -24, "Tahoma");
                pad980(&ctx, host, tabs, pad);
                fill980(&ctx, host, tabs, None);
                r.check(&name, &ctx, host, tabs, true);
                user::send(&ctx, host, tabs, 0x0030, SYSTEM_FONT980, 1);
                r.check(&format!("{name}, then WM_SETFONT SYSTEM_FONT"), &ctx, host, tabs, true);
                user::send(&ctx, host, tabs, 0x0030, GUI_FONT980, 1);
                r.check(&format!("{name}, then WM_SETFONT DEFAULT_GUI_FONT"), &ctx, host, tabs, false);
                user::send(&ctx, host, tabs, 0x0030, big, 1);
                r.check(&format!("{name}, then WM_SETFONT Tahoma -24"), &ctx, host, tabs, false);
                let (ctx, mut host, tabs) = make980(0, themed);
                let host = &mut host;
                pad980(&ctx, host, tabs, pad);
                user::send(&ctx, host, tabs, 0x0030, GUI_FONT980, 0);
                fill980(&ctx, host, tabs, None);
                r.check(&format!("{name}, WM_SETFONT DEFAULT_GUI_FONT, then the tabs"), &ctx, host, tabs, false);
                let (ctx, mut host, tabs) = make980(0, themed);
                let host = &mut host;
                user::send(&ctx, host, tabs, 0x0030, GUI_FONT980, 0);
                pad980(&ctx, host, tabs, pad);
                fill980(&ctx, host, tabs, None);
                r.check(&format!("WM_SETFONT DEFAULT_GUI_FONT, {name}, then the tabs"), &ctx, host, tabs, true);
            }
            // With images and styles.
            for pad in [(0, 0), (6, 3), (10, 5), (16, 0)] {
                let name = format!("{}, {}", pad.0, pad.1);
                let (ctx, mut host, tabs) = make980(0, themed);
                let host = &mut host;
                pad980(&ctx, host, tabs, pad);
                images980(&ctx, host, tabs);
                fill980(&ctx, host, tabs, Some(0));
                r.check(&format!("{name}, an image list 16 x 16"), &ctx, host, tabs, true);
                let (ctx, mut host, tabs) = make980(0, themed);
                let host = &mut host;
                images980(&ctx, host, tabs);
                fill980(&ctx, host, tabs, Some(0));
                pad980(&ctx, host, tabs, pad);
                r.check(&format!("an image list 16 x 16, the tabs, then {name}"), &ctx, host, tabs, true);
                for (style_name, style) in [("TCS_BUTTONS", TCS_BUTTONS), ("TCS_FLATBUTTONS | TCS_BUTTONS", TCS_FLATBUTTONS | TCS_BUTTONS), ("TCS_FIXEDWIDTH", TCS_FIXEDWIDTH), ("TCS_OWNERDRAWFIXED", TCS_OWNERDRAWFIXED), ("TCS_OWNERDRAWFIXED | TCS_FOCUSNEVER", TCS_OWNERDRAWFIXED | 0x8000)] {
                    let (ctx, mut host, tabs) = make980(style, themed);
                    let host = &mut host;
                    pad980(&ctx, host, tabs, pad);
                    fill980(&ctx, host, tabs, None);
                    r.check(&format!("{name}, {style_name}"), &ctx, host, tabs, false);
                }
                // Notepad++'s way, roughly.
                let (ctx, mut host, tabs) = make980(TCS_OWNERDRAWFIXED | 0x8000, themed);
                let host = &mut host;
                user::send(&ctx, host, tabs, 0x0030, GUI_FONT980, 0);
                images980(&ctx, host, tabs);
                pad980(&ctx, host, tabs, pad);
                fill980(&ctx, host, tabs, Some(0));
                r.check(&format!("TCS_OWNERDRAWFIXED, DEFAULT_GUI_FONT, an image list 16 x 16, {name}, then the tabs"), &ctx, host, tabs, true);
            }
        }
    }

    /// #980, tabs968's own TCM_SETPADDING lines: after TCM_SETMINTABWIDTH
    /// -1 version 5 took the padding sent next (0, 0: tabs as wide as
    /// their labels, 42 at least, 19 high) and none after it; version 6
    /// none.
    #[test]
    fn tabs968s_padding_after_the_tabs_is_windows() {
        for (oracle, themed) in [(ORACLE968, false), (ORACLE968_V6, true)] {
            let (ctx, mut host, tabs) = control968(0, themed);
            for m in [0, -1, 20, 80, 100, -1, 0] {
                user::send(&ctx, &mut host, tabs, 0x1331, 0, m as u32);
            }
            for m in [0, -1, 20, 80, 100] {
                user::send(&ctx, &mut host, tabs, 0x1331, 0, m as u32);
                tabs968(&ctx, &mut host, tabs);
            }
            user::send(&ctx, &mut host, tabs, 0x1331, 0, u32::MAX);
            let mut from = 0;
            for (x, y) in [(0, 0), (2, 2), (10, 5), (20, 1), (6, 3)] {
                user::send(&ctx, &mut host, tabs, 0x132B, 0, x | y << 16);
                assert_eq!(tabs968(&ctx, &mut host, tabs), line968(oracle, &mut from, &format!("TCM_SETPADDING {x}, {y}")), "themed {themed}");
                if (x, y) == (10, 5) {
                    assert_eq!(hits(&ctx, &mut host, tabs, 12, 300), line968(oracle, &mut from, "TCM_HITTEST along x at y 12 (item, flags)"), "themed {themed}");
                }
            }
        }
    }

    /// #917: the parent's answer to the up-down's UDN_DELTAPOS is the
    /// tab control's: refused, the tabs stay.
    #[test]
    fn a_parent_that_refuses_the_up_downs_step_keeps_the_tabs_in_place() {
        let (ctx, mut host, tabs) = control(4, false, TCS_FIXEDWIDTH, (120, 28), 6, (54, 20));
        host.refuse = 1;
        press(&ctx, &mut host, tabs, true);
        assert_eq!(host.log.len(), 1, "asked once");
        assert_eq!(tab_rects(&ctx, tabs)[0].left, 2);
        host.refuse = 0;
        press(&ctx, &mut host, tabs, true);
        assert_eq!(tab_rects(&ctx, tabs)[0].left, -52);
    }

    /// #918: TCM_HITTEST on a label answers TCHT_ONITEMLABEL, on the
    /// rest of a tab TCHT_ONITEM. Windows (tabs917, tabs labelled
    /// "Tab N", 36 wide): "0:-1,1 2:0,6 9:0,4 44:0,6 56:1,6 ...", the
    /// label from one past the padding (6) for the text's width less
    /// one; the MIRROR guest's "TCM_HITTEST at 10,12: tab 0 (flags 4)".
    #[test]
    fn tcm_hittest_tells_a_tabs_label_from_the_rest_of_it() {
        let (ctx, mut host, tabs) = control(4, false, 0, (380, 28), 2, (0, 0));
        let first = tab_rects(&ctx, tabs)[0];
        // (No narrower than six average widths and the padding, #968.)
        assert_eq!((first.left, first.right), (2, 2 + 54));
        let windows = ORACLE.lines().find(|l| l.contains("0:-1,1 2:0,6 9:0,4 44:0,6 56:1,6")).expect("the labelled tabs' line");
        assert!(windows.contains("(item, flags): 0:-1,1 2:0,6 9:0,4 44:0,6 56:1,6"));
        assert_eq!(hits(&ctx, &mut host, tabs, 12, first.right), "0:-1,1 2:0,6 9:0,4 44:0,6");
        // Along y the label is the tab's height: "2:0,4 23:-1,1".
        let _ = host.write_u32(BLOCK, 20);
        for (y, expected) in [(1, (-1, 1)), (2, (0, 4)), (first.bottom - 1, (0, 4)), (first.bottom, (-1, 1))] {
            let _ = host.write_u32(BLOCK + 4, y as u32);
            let item = user::send(&ctx, &mut host, tabs, 0x130D, 0, BLOCK) as i32;
            assert_eq!((item, host.read_u32(BLOCK + 8).unwrap()), expected, "y {y}");
        }
    }

    // ── Themed (#488) ──

    /// #488: in a themed program the tabs and the page are the theme's
    /// parts: the selected tab the white TABP_TOPTABITEM with its accent
    /// line along the top, the one under the pointer hot, the others
    /// normal; the page TABP_PANE's frame. SetWindowTheme(hwnd, "", "")
    /// and an unthemed program keep the classic raised edges, at the
    /// same places.
    #[test]
    fn a_themed_tab_control_draws_the_themes_tabs_and_page() {
        use crate::win32::uxtheme::look::{self, Class};
        let paint_with = |themed: bool, off: bool, hot_at: Option<usize>| {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let mut memory = crate::win32::nt6::testing::Sparse::new(4);
            let hwnd = 0x400;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysTabControl32".into(), width: 300, height: 120, visible: true, ..Default::default() });
            if off {
                ctx.shared.borrow_mut().uxtheme.unthemed_windows.insert(hwnd);
            }
            for at in 0..3 {
                insert_tab(&ctx, hwnd, at, "Tab".encode_utf16().collect());
            }
            let now = with_tabs(&ctx, hwnd, |t| t.clone());
            let rects = super::rects(&ctx, hwnd, &now);
            if let Some(index) = hot_at {
                let r = rects[index];
                let at = (r.left + 2) as u32 | ((r.top + 4) as u32) << 16;
                tab_proc(&ctx, &mut memory, hwnd, 0x0200, 0, at);
                assert_eq!(ctx.shared.borrow().gui.mouse_leave, if themed && !off { hwnd } else { 0 }, "WM_MOUSELEAVE asked for");
            }
            tab_proc(&ctx, &mut memory, hwnd, user::WM_PAINT, 0, 0);
            let surface = ctx.shared.borrow().gdi.surfaces[&hwnd].clone();
            (surface, rects, ctx, memory)
        };
        let at = |s: &crate::win32::gfx::Surface, x: i32, y: i32| s.get(x, y).unwrap() & 0xFF_FFFF;
        let (s, rects, ctx, mut memory) = paint_with(true, false, Some(1));
        let selected = look::look(Class::Tab, TABP_TOPTABITEM, 3).unwrap();
        // The selected tab: grown 2 each side, its top line the accent.
        let r = rects[0];
        assert_eq!(at(&s, r.left + 1, r.top - 1), selected.glyph_color, "the accent line along its top");
        assert_eq!(at(&s, r.left + 1, r.bottom - 2), selected.fill.unwrap(), "its face");
        assert_eq!(at(&s, r.left - 2, r.bottom - 2), selected.border.unwrap(), "its side");
        // The hot one and the normal one.
        let (hot, normal) = (rects[1], rects[2]);
        assert_eq!(at(&s, hot.left + 3, hot.bottom - 2), look::FACE_HOT, "hot");
        assert_eq!(at(&s, normal.left + 3, normal.bottom - 2), look::TAB, "normal");
        assert_eq!(at(&s, normal.left + 3, normal.top), look::LINE, "outlined");
        // The page's frame, and its field inside.
        assert_eq!(at(&s, 0, 100), look::LINE, "the pane's left side");
        assert_eq!(at(&s, 5, 100), look::FIELD, "the pane's inside");
        // The pointer leaving: no tab hot.
        tab_proc(&ctx, &mut memory, 0x400, 0x02A3, 0, 0);
        assert_eq!(with_tabs(&ctx, 0x400, |t| t.hot), None);
        // Themed off, and unthemed: the classic look in the same places.
        for (themed, off) in [(true, true), (false, false)] {
            let (s, classic, ..) = paint_with(themed, off, Some(1));
            assert_eq!(classic, rects, "the same layout");
            assert_eq!(at(&s, hot.left + 3, hot.bottom - 2), sys_color(15), "themed {themed}, off {off}: the face");
            // (#2304, `classic`: a tab's left side and the page's are
            // COLOR_3DHILIGHT; the selected tab's right side lies over
            // its neighbour's left.)
            assert_eq!(at(&s, normal.left, normal.bottom - 2), sys_color(20), "the classic tab's light left side");
            assert_eq!(at(&s, hot.left, hot.bottom - 2), sys_color(16), "the selected tab's right side over the next tab");
            assert_eq!(at(&s, 0, 100), sys_color(20), "the classic page's edge");
        }
    }
}
