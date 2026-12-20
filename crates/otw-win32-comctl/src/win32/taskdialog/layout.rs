//! Where a task dialog's parts are: its layout, its width, its buttons' widths and the panel that scrolls.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Where a task dialog's parts go in its client area.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub client: (i32, i32),
    pub icon: Option<Rect>,
    pub main: Option<Rect>,
    pub content: Option<Rect>,
    /// The expanded information, while it is shown.
    pub expanded: Option<Rect>,
    pub progress: Option<Rect>,
    pub verification: Option<Rect>,
    pub expander: Option<Rect>,
    pub radios: Vec<Rect>,
    /// The command links.
    pub links: Vec<Rect>,
    /// The buttons of the row.
    pub buttons: Vec<Rect>,
    pub footer_icon: Option<Rect>,
    pub footer: Option<Rect>,
    /// A dialog too high for the work area scrolls (`layout_within`).
    pub scroll: Option<Scroll>,
}

/// How a dialog too high for the work area scrolls (#991).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scroll {
    /// The vertical scroll bar.
    pub bar: Rect,
    /// How high what scrolls is, and how much of it shows (its
    /// SCROLLINFO: max total - 1, page).
    pub total: i32,
    pub page: i32,
    /// Whether the content alone scrolls, in its own panel; else the
    /// whole client area.
    pub content: bool,
}

impl Layout {
    /// Every part from `y` down moved `dy`.
    fn shift_below(&mut self, y: i32, dy: i32) {
        let moved = |r: &mut Rect| {
            if r.top >= y {
                *r = r.offset(0, dy);
            }
        };
        for r in [&mut self.icon, &mut self.main, &mut self.expanded, &mut self.progress, &mut self.verification, &mut self.expander, &mut self.footer_icon, &mut self.footer].into_iter().flatten() {
            moved(r);
        }
        for r in self.radios.iter_mut().chain(&mut self.links).chain(&mut self.buttons) {
            moved(r);
        }
    }
}

/// A scroll bar's width.
const SCROLL_BAR: i32 = 17;
pub(super) const WM_VSCROLL: u32 = 0x0115;
pub(super) const SB_THUMBTRACK: u32 = 5;
/// How far a scroll bar's arrow scrolls a dialog.
const SCROLL_LINE: i32 = 10;
/// The lowest panel the content scrolls in; lower, the whole client
/// area scrolls instead (#1010; `taskdlg.c` round 1010, run 50509623542:
/// a panel 40 high on Windows Server 2025 and 2022, none of 39).
const LEAST_PAGE: i32 = 40;

/// What of a dialog is there besides what its configuration says: its
/// icons, and whether its expanded information is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    pub icon: bool,
    pub footer_icon: bool,
    pub open: bool,
}

/// The margin round the dialog's parts, and between its icon and its
/// texts.
const MARGIN: i32 = 10;
const ICON: i32 = 32;
/// Between the main instruction and the content, and above and below
/// the radio buttons.
const GAP: i32 = 15;
const BUTTON_HEIGHT: i32 = 23;
const BUTTON_GAP: i32 = 6;
/// A button is no narrower, and its label has this much round it.
const BUTTON_WIDTH: i32 = 68;
const BUTTON_PADDING: i32 = 36;
/// Buttons that need widths this close to one another are as wide as
/// the widest of them.
const BUTTON_ALIKE: i32 = 12;
/// Above and below the row of buttons, in its panel (the first pixel is
/// the line between the panels).
const ROW_MARGIN: i32 = 9;
const RADIO_HEIGHT: i32 = 17;
const RADIO_PITCH: i32 = 22;
/// The verification box: this much wider than its label, this high.
const CHECK_PADDING: i32 = 29;
const CHECK_HEIGHT: i32 = 20;
/// The expander: as much wider than the wider of its two labels, this
/// high.
const EXPANDER_HEIGHT: i32 = 21;
const BAR_HEIGHT: i32 = 15;
/// The footer's icon, 2 further in than the texts, and where the
/// footer's text begins beside it.
const FOOTER_ICON: i32 = 16;
const FOOTER_TEXT: i32 = 35;
/// Between what is at the left of the buttons' row and the buttons.
const ROW_GAP: i32 = 22;
/// The client area is this wide at 96 dpi unless the buttons need more
/// or the program asks for a width.
pub(super) const CLIENT_WIDTH: i32 = 350;

/// The buttons' widths from their labels' (#907, `taskdlg.c`, run
/// 50482663237): a label and 36, 68 at least; then, from the widest
/// down, every button that needs no less than 12 below a width gets
/// that width ("OK" 68 beside "The first" 79: both 79; beside "The
/// firsti" 82: 68 and 82; buttons needing 68, 79 and 91: 68, 91, 91).
pub fn button_widths(labels: &[i32]) -> Vec<i32> {
    let mut widths: Vec<i32> = labels.iter().map(|w| (w + BUTTON_PADDING).max(BUTTON_WIDTH)).collect();
    let mut order: Vec<usize> = (0..widths.len()).collect();
    order.sort_by_key(|&i| core::cmp::Reverse(widths[i]));
    let mut at = 0;
    while at < order.len() {
        let widest = widths[order[at]];
        while at < order.len() && widths[order[at]] >= widest - BUTTON_ALIKE {
            widths[order[at]] = widest;
            at += 1;
        }
    }
    widths
}

/// Lay a dialog out as Windows does at 96 dpi (#907, #906; `taskdlg.c`,
/// runs 50480684908 to 50482663237, testdata/taskdialog-windows.txt):
/// `measure(text, main instruction's font, room)` is a text's size
/// wrapped into `room` pixels.
///
/// - the icon, 32 square, 10 from the left and the top; the texts 10
///   right of it (10 from the left without one) and 10 from the right;
/// - the main instruction 10 from the top, the content 15 below it (15
///   from the top without a main instruction); with an expander that
///   opens here, 10 and, while it is open, the expanded information;
///   the progress bar 15 below, 15 high; the radio buttons 15 below (10
///   below the bar), 10 further in and 10 further from the right, 17
///   high and 22 apart; the command links 15 below, one under another;
///   the panel ends 15 below the last of them (10 below the bar or the
///   links), and no less than 10 below the icon;
/// - the row of buttons 9 below that and 9 above the end of its panel,
///   23 high, at the right, 6 apart (`button_widths`); at the left of
///   the row the verification box, its label and 29 wide, 20 high, 1
///   below the buttons' top, or the expander, 21 high, there; with both
///   the expander at the buttons' top and the box under it, and the
///   panel ends 9 below the box; no row without anything in it;
/// - the footer 11 below the row's panel and 9 above the end, beside
///   its icon (16 square, 12 from the left; the text 35 from it);
/// - with TDF_EXPAND_FOOTER_AREA the expanded information below all
///   that, 11 below and 9 above the end;
/// - the client area 350 wide, cxWidth dialog units of 2 pixels if the
///   program gives one, or what the row needs: 10, the wider of the
///   verification box and the expander, 22, the buttons, 10.
///
/// Without cxWidth, Windows makes a dialog wider (#961; `taskdlg.c`
/// round 959, runs 50496667160 and 50497380981): see `client_width`.
/// A command link is as high as its BCM_GETIDEALSIZE for its width
/// (`controls::command_link_ideal`, its title in the main
/// instruction's font and its note in the content's).
pub fn layout(config: &Config, shown: Shown, measure: &dyn Fn(&[u16], bool, i32) -> (i32, i32)) -> Layout {
    let single = |text: &[u16]| measure(text, false, i32::MAX).0;
    let labels: Vec<i32> = config.row_buttons().iter().map(|(_, label)| single(&label_shown(label))).collect();
    let widths = button_widths(&labels);
    let row: i32 = widths.iter().sum::<i32>() + BUTTON_GAP * (widths.len() as i32 - 1).max(0);
    let check = if config.verification.is_empty() { 0 } else { single(&label_shown(&config.verification)) + CHECK_PADDING };
    let expander = if config.expanded.is_empty() {
        0
    } else {
        let (collapsed, expanded) = config.expander_labels();
        single(&label_shown(&collapsed)).max(single(&label_shown(&expanded))) + CHECK_PADDING
    };
    let wanted = if config.width != 0 { config.width as i32 * 2 } else { CLIENT_WIDTH };
    let least = wanted.max(MARGIN + check.max(expander) + ROW_GAP + row + MARGIN);
    if config.width != 0 {
        return layout_at(config, shown, measure, least);
    }
    let left = if shown.icon { MARGIN + ICON + MARGIN } else { MARGIN };
    let mut width = least;
    if config.flags & TDF_SIZE_TO_CONTENT != 0 {
        let text = measure(&config.main, true, i32::MAX).0.max(single(&config.content));
        width = width.max((text + left + 2 * MARGIN).min(WIDEST_TO_CONTENT));
    }
    if config.links() {
        let widest = config.buttons.iter().map(|(_, label)| {
            let (title, note) = link_parts(label);
            controls::command_link_ideal(&title, &note, controls::command_link_padding(false, !config.links_without_glyph()), i32::MAX, &|t| measure(t, true, i32::MAX).0, &|t| single(t)).0
        });
        width = width.max(widest.max().unwrap_or(0).min(WIDEST_LINKS));
    }
    let high = layout_at(config, shown, measure, width.max(WIDEST_TO_CONTENT)).client.1;
    width = width.max(width_for_height(high));
    if config.links() {
        width = width.min(WIDEST_LINKS).max(least);
    }
    layout_at(config, shown, measure, width)
}

/// The dialog laid out no higher than `tallest` (its client area in the
/// work area; #991, `taskdlg.c` round 991, runs 50504412777 and 50505114731, dialogs 9912
/// to 9918 on work areas 720 and 728 high, client areas 681 and 689):
/// as wide as its whole height asks (`width_for_height`), and then
/// - with content (and expanded information shown in its area, #1010:
///   `content_panel`) higher than what is too much, it alone scrolls: its
///   text broken into 17 less, shown in a panel that much lower than it
///   (at least `LEAST_PAGE`), a scroll bar 17 wide right of it as high as
///   the panel, the parts below moved up;
/// - otherwise the whole client area scrolls, laid out 17 narrower, the
///   scroll bar along its right edge.
pub fn layout_within(config: &Config, shown: Shown, measure: &dyn Fn(&[u16], bool, i32) -> (i32, i32), tallest: i32) -> Layout {
    let plan = layout(config, shown, measure);
    if plan.client.1 <= tallest {
        return plan;
    }
    let width = plan.client.0;
    let too_much = plan.client.1 - tallest;
    if content_panel(config, &plan).is_some_and(|panel| panel.height() > too_much) {
        let mut plan = layout_at_inset(config, shown, measure, width, SCROLL_BAR);
        let panel = content_panel(config, &plan).unwrap_or_default();
        let too_much = plan.client.1 - tallest;
        let page = panel.height() - too_much;
        if page >= LEAST_PAGE {
            plan.shift_below(panel.bottom, -too_much);
            plan.client.1 = tallest;
            plan.scroll = Some(Scroll { bar: Rect::sized(panel.right, panel.top, SCROLL_BAR, page), total: panel.height(), page, content: true });
            return plan;
        }
    }
    let mut plan = layout_at(config, shown, measure, width - SCROLL_BAR);
    let total = plan.client.1;
    plan.client = (width, tallest);
    plan.scroll = Some(Scroll { bar: Rect::sized(width - SCROLL_BAR, 0, SCROLL_BAR, tallest), total, page: tallest, content: false });
    plan
}

/// What scrolls in a panel of its own in a dialog too high for the work
/// area: the content and, shown in the content's area (not
/// TDF_EXPAND_FOOTER_AREA), the expanded information 10 below it, the
/// content's place kept without content (#1010; `taskdlg.c` round 1010,
/// runs 50509448493 and 50509623542, dialogs 10102 to 10104: a line of content and 60 lines
/// of expanded information scroll 925 in a panel at 46; without content
/// 910, the information at 56; in the footer's area the whole client
/// area scrolls).
fn content_panel(config: &Config, plan: &Layout) -> Option<Rect> {
    let expanded = plan.expanded.filter(|_| config.flags & TDF_EXPAND_FOOTER_AREA == 0);
    match (plan.content, expanded) {
        (Some(content), Some(expanded)) => Some(Rect::new(content.left, content.top, content.right, expanded.bottom)),
        (Some(content), None) => Some(content),
        (None, Some(expanded)) => Some(Rect::new(expanded.left, expanded.top - MARGIN, expanded.right, expanded.bottom)),
        (None, None) => None,
    }
}

/// Where a scroll bar's code (SB_*) and thumb take a dialog scrolled
/// `pos` of `total` with `page` showing: an arrow 10, a page the page,
/// SB_TOP and SB_BOTTOM the ends, no further than `total - page` (#991;
/// run 50505114731: 10, then a page and SB_BOTTOM 321 of 900 by 579,
/// 179 of 860 by 681).
pub fn scrolled(pos: i32, code: u32, thumb: i32, total: i32, page: i32) -> i32 {
    let next = match code {
        0 => pos - SCROLL_LINE,
        1 => pos + SCROLL_LINE,
        2 => pos - page,
        3 => pos + page,
        4 | 5 => thumb,
        6 => 0,
        7 => total,
        _ => pos,
    };
    next.clamp(0, (total - page).max(0))
}

/// TDF_SIZE_TO_CONTENT's widest: the text's width, 20 and where it
/// begins (10, 52 beside the icon), no wider than this (#961; `taskdlg.c`
/// round 959, run 50496667160: content 369 wide, 399; 493, 523; 555
/// and more, 556; beside the icon 307, 379).
const WIDEST_TO_CONTENT: i32 = 556;
/// With command links: as wide as the widest link's ideal width (its
/// title or note on a line and what surrounds it: a note 369 wide is
/// 409, without the arrows 383), and as high as the rule of
/// `width_for_height` asks, but no wider than this (run 50496667160).
const WIDEST_LINKS: i32 = 540;

/// The width Windows gives a dialog as high as `height` (#961, #992;
/// `taskdlg.c` round 959, run 50497380981: a dialog laid out first
/// 556 wide, then made as wide as its height there asks, its texts
/// wrapped again in that width): the whole square root of 210 times the
/// height, in steps of 5/3 of a pixel. The widths it gives keep to
/// that lattice (ending in 0, 1 or 3 modulo 5) and every one of the 124
/// distinct heights from 221 to 672 measured is exact, where the closest
/// smooth rule, round(sqrt(576.8 (h - 4)) + 4), was a pixel off for one
/// in four.
pub fn width_for_height(height: i32) -> i32 {
    if height <= 0 {
        return 0;
    }
    let units = (210 * height as u64).isqrt();
    (units * 5 / 3) as i32
}

/// A command link's title and its note: a button's text up to its first
/// line feed, and after it.
pub fn link_parts(label: &[u16]) -> (Vec<u16>, Vec<u16>) {
    match label.iter().position(|&u| u == u16::from(b'\n')) {
        Some(at) => (label[..at].to_vec(), label[at + 1..].to_vec()),
        None => (label.to_vec(), Vec::new()),
    }
}

/// The dialog's parts laid out `client_w` wide.
fn layout_at(config: &Config, shown: Shown, measure: &dyn Fn(&[u16], bool, i32) -> (i32, i32), client_w: i32) -> Layout {
    layout_at_inset(config, shown, measure, client_w, 0)
}

/// The dialog's parts laid out `client_w` wide, the content `inset`
/// narrower (for a scroll bar beside it).
fn layout_at_inset(config: &Config, shown: Shown, measure: &dyn Fn(&[u16], bool, i32) -> (i32, i32), client_w: i32, inset: i32) -> Layout {
    let single = |text: &[u16]| measure(text, false, i32::MAX).0;
    let labels: Vec<i32> = config.row_buttons().iter().map(|(_, label)| single(&label_shown(label))).collect();
    let widths = button_widths(&labels);
    let row: i32 = widths.iter().sum::<i32>() + BUTTON_GAP * (widths.len() as i32 - 1).max(0);
    let check = if config.verification.is_empty() { 0 } else { single(&label_shown(&config.verification)) + CHECK_PADDING };
    let expander = if config.expanded.is_empty() {
        0
    } else {
        let (collapsed, expanded) = config.expander_labels();
        single(&label_shown(&collapsed)).max(single(&label_shown(&expanded))) + CHECK_PADDING
    };
    let below = config.flags & TDF_EXPAND_FOOTER_AREA != 0;
    let left = if shown.icon { MARGIN + ICON + MARGIN } else { MARGIN };
    let room = client_w - left - MARGIN;
    let mut out = Layout { icon: shown.icon.then(|| Rect::sized(MARGIN, MARGIN, ICON, ICON)), ..Layout::default() };
    let block = |text: &[u16], big: bool, x: i32, y: i32| -> Rect {
        let room = client_w - x - MARGIN;
        Rect::sized(x, y, room, if text.is_empty() { 0 } else { measure(text, big, room).1 })
    };
    let mut y = MARGIN;
    if !config.main.is_empty() {
        let rect = block(&config.main, true, left, y);
        y = rect.bottom + GAP;
        out.main = Some(rect);
    } else {
        y += 5;
    }
    // (Without content its place is still there, nothing high.)
    let content = {
        let room = client_w - left - MARGIN - inset;
        Rect::sized(left, y, room, if config.content.is_empty() { 0 } else { measure(&config.content, false, room).1 })
    };
    y = content.bottom;
    out.content = (!config.content.is_empty()).then_some(content);
    if expander > 0 && !below {
        y += MARGIN;
        if shown.open {
            // (In the content's panel, as narrow as the content.)
            let room = client_w - left - MARGIN - inset;
            let rect = Rect::sized(left, y, room, if config.expanded.is_empty() { 0 } else { measure(&config.expanded, false, room).1 });
            y = rect.bottom;
            out.expanded = Some(rect);
        }
    }
    // What the next part is below the last, and the panel's end below
    // the last of all.
    let (mut gap, mut end) = (GAP, GAP);
    if config.bar().is_some() {
        let rect = Rect::sized(left, y + GAP, room, BAR_HEIGHT);
        y = rect.bottom;
        out.progress = Some(rect);
        (gap, end) = (MARGIN, MARGIN);
    }
    if !config.radios.is_empty() {
        y += gap;
        for _ in &config.radios {
            out.radios.push(Rect::sized(left + MARGIN, y, room - 2 * MARGIN, RADIO_HEIGHT));
            y += RADIO_PITCH;
        }
        y -= RADIO_PITCH - RADIO_HEIGHT;
        (gap, end) = (GAP, GAP);
    }
    if config.links() {
        y += gap;
        let padding = controls::command_link_padding(false, !config.links_without_glyph());
        for (_, label) in &config.buttons {
            let (title, note) = link_parts(label);
            let height = controls::command_link_ideal(&title, &note, padding, room, &|t| measure(t, true, i32::MAX).0, &|t| single(t)).1;
            out.links.push(Rect::sized(left, y, room, height));
            y += height;
        }
        end = MARGIN;
    }
    y += end;
    if shown.icon {
        y = y.max(MARGIN + ICON + MARGIN);
    }
    // The row's panel.
    if !widths.is_empty() || check > 0 || expander > 0 {
        let top = y + ROW_MARGIN;
        let mut bottom = if widths.is_empty() { top } else { top + BUTTON_HEIGHT };
        if expander > 0 {
            let rect = Rect::sized(MARGIN, top + i32::from(check == 0), expander, EXPANDER_HEIGHT);
            bottom = bottom.max(rect.bottom);
            out.expander = Some(rect);
        }
        if check > 0 {
            let rect = Rect::sized(MARGIN, out.expander.map_or(top + 1, |e| e.bottom), check, CHECK_HEIGHT);
            bottom = bottom.max(rect.bottom);
            out.verification = Some(rect);
        }
        let mut x = client_w - MARGIN - row;
        for width in widths {
            out.buttons.push(Rect::sized(x, top, width, BUTTON_HEIGHT));
            x += width + BUTTON_GAP;
        }
        y = bottom + ROW_MARGIN;
    }
    if !config.footer.is_empty() {
        let top = y + ROW_MARGIN + 2;
        let rect = block(&config.footer, false, if shown.footer_icon { FOOTER_TEXT } else { MARGIN }, top);
        let mut bottom = rect.bottom;
        if shown.footer_icon {
            let icon = Rect::sized(MARGIN + 2, top, FOOTER_ICON, FOOTER_ICON);
            bottom = bottom.max(icon.bottom);
            out.footer_icon = Some(icon);
        }
        out.footer = Some(rect);
        y = bottom + ROW_MARGIN;
    }
    if expander > 0 && below && shown.open {
        let rect = block(&config.expanded, false, MARGIN, y + ROW_MARGIN + 2);
        y = rect.bottom + ROW_MARGIN;
        out.expanded = Some(rect);
    }
    out.client = (client_w, y);
    out
}
