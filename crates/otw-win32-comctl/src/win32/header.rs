//! COMCTL32's header control (SysHeader32, #534): a row of column
//! titles, each a button a program may click (HDS_BUTTONS) and whose
//! right edge, its divider, a user drags to make the column wider or
//! narrower. A report-view list view makes one as its child and lays its
//! columns out under it; a program may make one of its own.
//!
//! As on Windows, the header tells its parent what happens with
//! WM_NOTIFY and an NMHEADER (HDN_*: an item clicked, a divider dragged
//! (HDN_BEGINTRACK, HDN_TRACK, HDN_ENDTRACK), an item about to change and
//! changed (HDN_ITEMCHANGING, which the parent may refuse, and
//! HDN_ITEMCHANGED)), in the parent's character set: always Unicode to a
//! list view, which hands them on to its own parent (`comctl32`).
//!
//! Its filter row and checkboxes (#608), and what Vista added (#619): a
//! split item's drop-down part (HDF_SPLITBUTTON, HDN_DROPDOWN), the
//! overflow button (HDS_OVERFLOW, HDN_OVERFLOWCLICK) and a keyboard focus
//! (HDM_SETFOCUSEDITEM, HDN_ITEMKEYDOWN).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    comctl32::{Controls, ListFont, ListText},
    gfx::Rect,
    unicode,
    user,
    x64::{Layout, View, F},
    ApiContext, GuestMemory,
};

/// HDITEM: mask, cxy, pszText, hbm, cchTextMax, fmt, lParam, iImage,
/// iOrder, type, pvFilter, state.
pub const HDITEM: Layout = Layout::new(&[F::D, F::D, F::P, F::P, F::D, F::D, F::P, F::D, F::D, F::D, F::P, F::D]);
/// NMHEADER: NMHDR (hwndFrom, idFrom, code; as a structure of its own,
/// pointer-aligned after it), iItem, iButton, pitem.
pub const NMHEADER: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::D, F::P]);
/// NMHEADER's fields.
pub const NMH_CODE: usize = 2;
pub const NMH_ITEM: usize = 4;
pub const NMH_BUTTON: usize = 5;
pub const NMH_PITEM: usize = 6;
/// HDITEM's fields.
const HDI_F_MASK: usize = 0;
const HDI_F_CXY: usize = 1;
const HDI_F_TEXT: usize = 2;
const HDI_F_BITMAP: usize = 3;
const HDI_F_CCH: usize = 4;
const HDI_F_FMT: usize = 5;
const HDI_F_LPARAM: usize = 6;
const HDI_F_IMAGE: usize = 7;
const HDI_F_ORDER: usize = 8;
const HDI_F_TYPE: usize = 9;
const HDI_F_FILTER: usize = 10;
const HDI_F_STATE: usize = 11;
/// HDTEXTFILTER: pszText, cchTextMax (#608).
const HDTEXTFILTER: Layout = Layout::new(&[F::P, F::D]);
/// NMHDFILTERBTNCLICK: NMHDR, iItem, rc (#608).
pub const NMHDFILTERBTNCLICK: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::A(4)]);
/// HDLAYOUT: the rectangle to lay the header out in, and the WINDOWPOS
/// to fill.
const HDLAYOUT: Layout = Layout::new(&[F::P, F::P]);
/// NMCUSTOMDRAW: NMHDR, dwDrawStage, hdc, rc, dwItemSpec, uItemState,
/// lItemlParam (#607).
pub const NMCUSTOMDRAW: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::P, F::A(4), F::P, F::D, F::P]);
pub const NMCD_STAGE: usize = 4;
pub const NMCD_HDC: usize = 5;
pub const NMCD_RECT: usize = 6;
pub const NMCD_ITEM: usize = 7;
pub const NMCD_STATE: usize = 8;
pub const NMCD_LPARAM: usize = 9;
/// NMHDDISPINFO: NMHDR, iItem, mask, pszText, cchTextMax, iImage, lParam
/// (#607).
pub const NMHDDISPINFO: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::D, F::P, F::D, F::D, F::P]);
pub const NMHDI_ITEM: usize = 4;
pub const NMHDI_MASK: usize = 5;
pub const NMHDI_TEXT: usize = 6;
pub const NMHDI_CCH: usize = 7;
pub const NMHDI_IMAGE: usize = 8;
pub const NMHDI_LPARAM: usize = 9;

/// HDITEM's mask.
pub const HDI_WIDTH: u32 = 0x1;
pub const HDI_TEXT: u32 = 0x2;
pub const HDI_FORMAT: u32 = 0x4;
pub const HDI_LPARAM: u32 = 0x8;
pub const HDI_BITMAP: u32 = 0x10;
pub const HDI_IMAGE: u32 = 0x20;
pub const HDI_ORDER: u32 = 0x80;
pub const HDI_FILTER: u32 = 0x100;
pub const HDI_STATE: u32 = 0x200;
/// HDN_GETDISPINFO's answer: keep what was given (no more callbacks).
pub const HDI_DI_SETITEM: u32 = 0x10;
/// LPSTR_TEXTCALLBACK's and I_IMAGECALLBACK's value.
pub const CALLBACK: u32 = u32::MAX;

/// HDITEM's fmt: where the title goes, the sort arrows, an image.
pub const HDF_LEFT: u32 = 0;
pub const HDF_RIGHT: u32 = 1;
pub const HDF_CENTER: u32 = 2;
pub const HDF_JUSTIFYMASK: u32 = 3;
pub const HDF_SORTDOWN: u32 = 0x200;
pub const HDF_SORTUP: u32 = 0x400;
pub const HDF_IMAGE: u32 = 0x800;
pub const HDF_STRING: u32 = 0x4000;
/// The parent draws the item (WM_DRAWITEM, ODT_HEADER).
pub const HDF_OWNERDRAW: u32 = 0x8000;
/// A checkbox before the title (with HDS_CHECKBOXES), ticked (#608).
pub const HDF_CHECKBOX: u32 = 0x40;
pub const HDF_CHECKED: u32 = 0x80;
/// A drop-down part at the item's right (HDN_DROPDOWN, #619).
pub const HDF_SPLITBUTTON: u32 = 0x0100_0000;
/// HDITEM.state: the item has the keyboard focus (#619).
pub const HDIS_FOCUSED: u32 = 0x1;

/// HDITEM.type: what an item's filter is (#608), and that it has none.
pub const HDFT_ISSTRING: u32 = 0;
pub const HDFT_ISNUMBER: u32 = 1;
pub const HDFT_ISDATE: u32 = 2;
pub const HDFT_HASNOVALUE: u32 = 0x8000;

/// The header's styles.
pub const HDS_BUTTONS: u32 = 0x2;
pub const HDS_HIDDEN: u32 = 0x8;
/// Titles are dragged sideways to reorder the items (#605).
pub const HDS_DRAGDROP: u32 = 0x40;
pub const HDS_FULLDRAG: u32 = 0x80;
/// A row of filters under the titles (#608).
pub const HDS_FILTERBAR: u32 = 0x100;
/// HDF_CHECKBOX items show their checkbox (#608).
pub const HDS_CHECKBOXES: u32 = 0x400;
pub const HDS_NOSIZING: u32 = 0x800;
/// An overflow button at the right when the items do not fit
/// (HDN_OVERFLOWCLICK, #619).
pub const HDS_OVERFLOW: u32 = 0x1000;

/// HDHITTESTINFO's flags.
pub const HHT_NOWHERE: u32 = 0x1;
pub const HHT_ONHEADER: u32 = 0x2;
pub const HHT_ONDIVIDER: u32 = 0x4;
pub const HHT_ONDIVOPEN: u32 = 0x8;
pub const HHT_ONFILTER: u32 = 0x10;
pub const HHT_ONFILTERBUTTON: u32 = 0x20;
pub const HHT_ABOVE: u32 = 0x100;
pub const HHT_BELOW: u32 = 0x200;
pub const HHT_TORIGHT: u32 = 0x400;
pub const HHT_TOLEFT: u32 = 0x800;
pub const HHT_ONITEMSTATEICON: u32 = 0x1000;
pub const HHT_ONDROPDOWN: u32 = 0x2000;
pub const HHT_ONOVERFLOW: u32 = 0x4000;

/// The messages (HDM_FIRST 0x1200).
pub const HDM_GETITEMCOUNT: u32 = 0x1200;
pub const HDM_INSERTITEMA: u32 = 0x1201;
pub const HDM_DELETEITEM: u32 = 0x1202;
pub const HDM_GETITEMA: u32 = 0x1203;
pub const HDM_SETITEMA: u32 = 0x1204;
pub const HDM_LAYOUT: u32 = 0x1205;
pub const HDM_HITTEST: u32 = 0x1206;
pub const HDM_GETITEMRECT: u32 = 0x1207;
pub const HDM_SETIMAGELIST: u32 = 0x1208;
pub const HDM_GETIMAGELIST: u32 = 0x1209;
pub const HDM_INSERTITEMW: u32 = 0x120A;
pub const HDM_GETITEMW: u32 = 0x120B;
pub const HDM_SETITEMW: u32 = 0x120C;
pub const HDM_ORDERTOINDEX: u32 = 0x120F;
pub const HDM_GETORDERARRAY: u32 = 0x1211;
pub const HDM_SETORDERARRAY: u32 = 0x1212;
pub const HDM_SETHOTDIVIDER: u32 = 0x1213;
pub const HDM_SETBITMAPMARGIN: u32 = 0x1214;
pub const HDM_GETBITMAPMARGIN: u32 = 0x1215;
pub const HDM_SETFILTERCHANGETIMEOUT: u32 = 0x1216;
pub const HDM_EDITFILTER: u32 = 0x1217;
pub const HDM_CLEARFILTER: u32 = 0x1218;
/// The drop-down and overflow buttons' rectangles, the keyboard focus
/// (#619).
pub const HDM_GETITEMDROPDOWNRECT: u32 = 0x1219;
pub const HDM_GETOVERFLOWRECT: u32 = 0x121A;
pub const HDM_GETFOCUSEDITEM: u32 = 0x121B;
pub const HDM_SETFOCUSEDITEM: u32 = 0x121C;
const CCM_SETUNICODEFORMAT: u32 = 0x2005;
const CCM_GETUNICODEFORMAT: u32 = 0x2006;
const CCM_SETVERSION: u32 = 0x2007;
const CCM_GETVERSION: u32 = 0x2008;

/// The notifications, Unicode (HDN_FIRST - 20 - n); the ANSI ones are 20
/// above (HDN_FIRST - n).
pub const HDN_ITEMCHANGINGW: u32 = -320i32 as u32;
pub const HDN_ITEMCHANGEDW: u32 = -321i32 as u32;
pub const HDN_ITEMCLICKW: u32 = -322i32 as u32;
pub const HDN_ITEMDBLCLICKW: u32 = -323i32 as u32;
pub const HDN_DIVIDERDBLCLICKW: u32 = -325i32 as u32;
pub const HDN_BEGINTRACKW: u32 = -326i32 as u32;
pub const HDN_ENDTRACKW: u32 = -327i32 as u32;
pub const HDN_TRACKW: u32 = -328i32 as u32;
pub const HDN_GETDISPINFOW: u32 = -329i32 as u32;
pub const HDN_BEGINDRAG: u32 = -310i32 as u32;
pub const HDN_ENDDRAG: u32 = -311i32 as u32;
/// The filters (#608): one changed (typed, after the timeout; cleared),
/// its button clicked, its edit begun and ended; a checkbox clicked.
pub const HDN_FILTERCHANGE: u32 = -312i32 as u32;
pub const HDN_FILTERBTNCLICK: u32 = -313i32 as u32;
pub const HDN_BEGINFILTEREDIT: u32 = -314i32 as u32;
pub const HDN_ENDFILTEREDIT: u32 = -315i32 as u32;
pub const HDN_ITEMSTATEICONCLICK: u32 = -316i32 as u32;
/// A key pressed on the focused item (iButton: its virtual key), a
/// drop-down part clicked, the overflow button clicked (iItem: the first
/// item not shown whole) (#619).
pub const HDN_ITEMKEYDOWN: u32 = -317i32 as u32;
pub const HDN_DROPDOWN: u32 = -318i32 as u32;
pub const HDN_OVERFLOWCLICK: u32 = -319i32 as u32;
/// Custom drawing (#607): NM_CUSTOMDRAW's stages and answers.
pub const NM_CUSTOMDRAW: u32 = -12i32 as u32;
pub const CDDS_PREPAINT: u32 = 0x1;
pub const CDDS_POSTPAINT: u32 = 0x2;
pub const CDDS_ITEM: u32 = 0x10000;
pub const CDDS_ITEMPREPAINT: u32 = CDDS_ITEM | CDDS_PREPAINT;
pub const CDDS_ITEMPOSTPAINT: u32 = CDDS_ITEM | CDDS_POSTPAINT;
pub const CDRF_NEWFONT: u32 = 0x2;
pub const CDRF_SKIPDEFAULT: u32 = 0x4;
pub const CDRF_NOTIFYPOSTPAINT: u32 = 0x10;
pub const CDRF_NOTIFYITEMDRAW: u32 = 0x20;
pub const CDIS_SELECTED: u32 = 0x1;
/// WM_DRAWITEM's control type for a header item.
pub const ODT_HEADER: u32 = 100;
/// A right click (plain NMHDR).
pub const NM_RCLICK: u32 = -5i32 as u32;
pub const NM_RELEASEDCAPTURE: u32 = -16i32 as u32;

/// The ANSI code of a Unicode HDN_* one: HDN_ITEMCHANGINGA is -300,
/// HDN_ITEMCHANGINGW -320, down to HDN_GETDISPINFO (-309, -329). The
/// codes between (HDN_BEGINDRAG -310 to HDN_OVERFLOWCLICK -319) are one
/// for both.
pub fn ansi_code(wide: u32) -> u32 {
    if (-329..=-320).contains(&(wide as i32)) { wide.wrapping_add(20) } else { wide }
}

/// The Unicode code of an ANSI HDN_* one (any other unchanged).
pub fn wide_code(code: u32) -> u32 {
    if (-309..=-300).contains(&(code as i32)) { code.wrapping_sub(20) } else { code }
}

/// How near a divider (each side of it) the pointer grabs it at most
/// (Windows: 8, see `Header::hit`).
const DIVIDER_WIDTH: i32 = 8;
/// The default bitmap margin (3 * SM_CXEDGE).
const BITMAP_MARGIN: i32 = 6;
/// Where a title starts in from its item's edge.
const TEXT_MARGIN: i32 = 5;
/// The sort arrow's width and the room beside it.
const ARROW: i32 = 7;
/// How far a title is dragged before it moves (SM_CXDRAG).
const DRAG_DISTANCE: i32 = 4;
const VK_ESCAPE: u32 = 0x1B;
const VK_SPACE: u32 = 0x20;
const VK_END: u32 = 0x23;
const VK_HOME: u32 = 0x24;
const VK_LEFT: u32 = 0x25;
const VK_RIGHT: u32 = 0x27;
/// A split item's drop-down part, at its right, and the room its
/// divider keeps right of it (#619).
pub const DROPDOWN: i32 = 16;
const DROPDOWN_DIVIDER: i32 = 3;
/// The overflow button's width, at the header's right (#619).
pub const OVERFLOW: i32 = 16;
/// A filter's button: its width at the right of its cell (#608), from
/// the filter row's top to the header's bottom (#1288, Windows' 17 in
/// every font and theme: HDN_FILTERBTNCLICK's 83, 22, 100, 45 for an
/// item of 100 in a header 45 high, hd1288-windows.txt).
pub const FILTER_BUTTON: i32 = 17;
/// A checkbox's size, and its room before the title (#608).
const CHECKBOX: i32 = 13;
/// How long after the last key a filter being typed changes (Windows'
/// default), and its timer.
const FILTER_TIMEOUT: u32 = 1000;
const FILTER_TIMER: u32 = 0x4846;
const EN_CHANGE: u32 = 0x300;
const EN_KILLFOCUS: u32 = 0x200;

const WM_NOTIFY: u32 = 0x004E;

/// One item (a column's title).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeaderItem {
    /// Its title, as UTF-16 (a W program's whole, #717).
    pub text: Vec<u16>,
    pub width: i32,
    pub fmt: u32,
    /// Its lParam, pointer-sized: a 64-bit program's whole (#2082).
    pub lparam: u64,
    pub image: i32,
    pub bitmap: u32,
    pub state: u32,
    /// What the parent gives when asked (HDN_GETDISPINFO): HDI_TEXT for
    /// LPSTR_TEXTCALLBACK, HDI_IMAGE for I_IMAGECALLBACK (#607).
    pub callback: u32,
    /// Its filter (HDI_FILTER, #608).
    pub filter: Filter,
}

/// An item's filter (#608): a string, a number or a date (HDFT_*), or
/// none (HDFT_HASNOVALUE with the type).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filter {
    pub kind: u32,
    /// A string's text, as UTF-16.
    pub text: Vec<u16>,
    pub number: i32,
    /// A SYSTEMTIME's eight words.
    pub date: [u16; 8],
}

impl Default for Filter {
    fn default() -> Self {
        Self { kind: HDFT_ISSTRING | HDFT_HASNOVALUE, text: Vec::new(), number: 0, date: [0; 8] }
    }
}

impl Filter {
    fn has_value(&self) -> bool {
        self.kind & HDFT_HASNOVALUE == 0
    }

    /// Whether it has no value (HDFT_HASNOVALUE).
    pub fn has_no_value(&self) -> bool {
        !self.has_value()
    }

    /// What its cell shows: the text, the number, the date (yyyy-mm-dd);
    /// nothing without a value.
    pub fn shown(&self) -> Vec<u16> {
        if !self.has_value() {
            return Vec::new();
        }
        match self.kind & 0xF {
            HDFT_ISNUMBER => format!("{}", self.number).encode_utf16().collect(),
            HDFT_ISDATE => format!("{:04}-{:02}-{:02}", self.date[0], self.date[1], self.date[3]).encode_utf16().collect(),
            _ => self.text.clone(),
        }
    }

    /// What its cell shows on the screen: a date in the locale's short
    /// date, as the date picker that edits it shows it (#626); the rest
    /// as `shown`.
    pub fn shown_in(&self, ctx: &ApiContext) -> Vec<u16> {
        if self.kind & 0xF != HDFT_ISDATE || !self.has_value() {
            return self.shown();
        }
        let short = crate::win32::monthcal::locale(ctx, 0x1F);
        crate::win32::datetime::format_fields(ctx, &crate::win32::datetime::parse_format(&short), &self.date).encode_utf16().collect()
    }

    /// A date typed as yyyy-mm-dd (or with '/' or '.'): a SYSTEMTIME's
    /// eight words, its day of the week counted (#619).
    pub fn parse_date(text: &str) -> Option<[u16; 8]> {
        let parts: Vec<&str> = text.split(['-', '/', '.']).collect();
        let [year, month, day] = parts.as_slice() else { return None };
        let (year, month, day) = (year.trim().parse::<u16>().ok()?, month.trim().parse::<u16>().ok()?, day.trim().parse::<u16>().ok()?);
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        if !(1601..=30827).contains(&year) || !(1..=12).contains(&month) || day == 0 || day > days[month as usize - 1] {
            return None;
        }
        // Sakamoto's day of the week: 0 is Sunday, as SYSTEMTIME has it.
        const T: [u32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
        let y = u32::from(year) - u32::from(month < 3);
        let weekday = (y + y / 4 - y / 100 + y / 400 + T[month as usize - 1] + u32::from(day)) % 7;
        Some([year, month, weekday as u16, day, 0, 0, 0, 0])
    }

    /// The filter typed as `text`: a string's text, a number (its
    /// digits, an optional sign); none when empty or not a number. A date
    /// (yyyy-mm-dd, #619): none when empty, kept as it was while it is
    /// not a whole date yet.
    pub fn typed(&self, text: &[u16]) -> Filter {
        let kind = self.kind & !HDFT_HASNOVALUE;
        let typed = String::from_utf16_lossy(text);
        let trimmed = typed.trim();
        match kind {
            HDFT_ISNUMBER => match trimmed.parse::<i32>() {
                Ok(number) => Filter { kind, number, ..Filter::default() },
                Err(_) => Filter { kind: kind | HDFT_HASNOVALUE, ..Filter::default() },
            },
            HDFT_ISDATE if trimmed.is_empty() => Filter { kind: kind | HDFT_HASNOVALUE, ..Filter::default() },
            HDFT_ISDATE => match Filter::parse_date(trimmed) {
                Some(date) => Filter { kind, date, ..Filter::default() },
                None => self.clone(),
            },
            _ if text.is_empty() => Filter { kind: kind | HDFT_HASNOVALUE, ..Filter::default() },
            _ => Filter { kind, text: text.to_vec(), ..Filter::default() },
        }
    }

    /// No value, its type kept (HDM_CLEARFILTER).
    pub fn cleared(&self) -> Filter {
        Filter { kind: (self.kind & 0xF) | HDFT_HASNOVALUE, ..Filter::default() }
    }
}

/// A filter being typed in place (#608): its Edit control and item;
/// `ending` once it is being ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilterEdit {
    pub hwnd: u32,
    pub item: usize,
    pub ending: bool,
}

/// What the left button is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    /// Pressed on an item (HDS_BUTTONS): it is clicked when let go on it;
    /// with HDS_DRAGDROP it is dragged once the pointer goes
    /// `DRAG_DISTANCE` sideways from `from` (unless the parent `refused`
    /// HDN_BEGINDRAG).
    Press { item: usize, inside: bool, from: i32, refused: bool },
    /// Dragging item `item`'s title (#605), grabbed `grab` right of its
    /// left edge, the pointer at `x`.
    Move { item: usize, grab: i32, x: i32 },
    /// Dragging item `item`'s divider; the pointer is `offset` left of
    /// it; its width so far.
    Track { item: usize, offset: i32, width: i32 },
}

/// A header control's state.
#[derive(Clone, Debug, Default)]
pub struct Header {
    pub items: Vec<HeaderItem>,
    /// The items left to right, by index (HDM_GETORDERARRAY).
    pub order: Vec<usize>,
    pub images: u32,
    pub drag: Option<Drag>,
    pub bitmap_margin: Option<i32>,
    /// CCM_SETUNICODEFORMAT's answer, over the parent's character set.
    pub unicode: Option<bool>,
    pub version: u32,
    /// HDM_SETFILTERCHANGETIMEOUT's (#608).
    pub filter_timeout: Option<u32>,
    /// The filter being typed (#608).
    pub filter_edit: Option<FilterEdit>,
    /// The item with the keyboard focus (HDM_SETFOCUSEDITEM, #619).
    pub focus: usize,
    /// The item under the pointer: its drop-down part shown (#619).
    pub hot: Option<usize>,
}

impl Header {
    /// Insert an item at `index` (at the end past them) and at `order`
    /// left to right (its index's place without one); where it went.
    pub fn insert(&mut self, index: usize, item: HeaderItem, order: Option<usize>) -> usize {
        let at = index.min(self.items.len());
        self.items.insert(at, item);
        for slot in &mut self.order {
            if *slot >= at {
                *slot += 1;
            }
        }
        let place = order.unwrap_or(at).min(self.order.len());
        self.order.insert(place, at);
        at
    }

    pub fn remove(&mut self, index: usize) -> bool {
        if index >= self.items.len() {
            return false;
        }
        self.items.remove(index);
        if self.focus >= self.items.len() {
            self.focus = self.items.len().saturating_sub(1);
        }
        self.order.retain(|&slot| slot != index);
        for slot in &mut self.order {
            if *slot > index {
                *slot -= 1;
            }
        }
        true
    }

    /// Item `index`'s place left to right.
    pub fn order_of(&self, index: usize) -> Option<usize> {
        self.order.iter().position(|&slot| slot == index)
    }

    /// Where a title dropped at `x` goes, as a place between the items
    /// left to right (0 before the first, the count after the last): the
    /// divider nearest it, an item's left half being before it.
    pub fn drop_place(&self, x: i32, height: i32) -> usize {
        let rects = self.rects(height);
        self.order.iter().position(|&index| x < (rects[index].left + rects[index].right) / 2).unwrap_or(self.order.len())
    }

    /// The order item `index` takes dropped at `place` (HDN_ENDDRAG's
    /// iOrder): a place right of where it is counts it out.
    pub fn order_at(&self, index: usize, place: usize) -> usize {
        let from = self.order_of(index).unwrap_or(0);
        let to = if place > from { place - 1 } else { place };
        to.min(self.order.len().saturating_sub(1))
    }

    /// Put item `index` at `order` left to right, the others keeping
    /// theirs between them.
    pub fn move_to(&mut self, index: usize, order: usize) {
        if let Some(from) = self.order_of(index) {
            self.order.remove(from);
            self.order.insert(order.min(self.order.len()), index);
        }
    }

    /// Each item's rectangle, by index, `height` high.
    pub fn rects(&self, height: i32) -> Vec<Rect> {
        let mut rects = vec![Rect::new(0, 0, 0, height); self.items.len()];
        let mut x = 0;
        for &index in &self.order {
            let width = self.items[index].width.max(0);
            rects[index] = Rect::new(x, 0, x + width, height);
            x += width;
        }
        rects
    }

    /// What (x, y) is on (HHT_*) and which item, -1 for none; the header
    /// `size` big. A divider is grabbed in the last part of the item it
    /// ends and the first part of what comes after it (the next item, or
    /// the header's empty rest): a quarter of that item's (or the
    /// rest's) width, 8 at most. After an item of no width it is
    /// HHT_ONDIVOPEN, but for the first pixel.
    ///
    /// Windows Server 2022 and 2025, comctl32 version 5
    /// (`scripts/windows-oracle/tabs917.c`, run 50482346371; kept as
    /// `testdata/tabs917-windows.txt`), a header 360 wide: items 60 and
    /// 80 "0:2,0 52:4,0 68:2,1 132:4,1 148:1,-1"; 60, 10, 80 "0:2,0
    /// 52:4,0 62:2,1 68:4,1 78:2,2 142:4,2 158:1,-1"; 60, 0, 80 "0:2,0
    /// 52:4,0 60:4,1 61:8,1 68:2,2 ..."; 300 and 52 (8 left over)
    /// "... 344:4,1 354:1,-1".
    pub fn hit(&self, x: i32, y: i32, size: (i32, i32)) -> (u32, i32) {
        let outside = if x < 0 { HHT_TOLEFT } else if x >= size.0 { HHT_TORIGHT } else { 0 } | if y < 0 { HHT_ABOVE } else if y >= size.1 { HHT_BELOW } else { 0 };
        if outside != 0 {
            return (outside, -1);
        }
        let rects = self.rects(size.1);
        let margin = |width: i32| (width / 4).min(DIVIDER_WIDTH);
        // The divider of the item before a part that starts at `start`.
        let divider = |before: usize, start: i32| (if self.items[before].width <= 0 && x > start { HHT_ONDIVOPEN } else { HHT_ONDIVIDER }, before as i32);
        for (place, &index) in self.order.iter().enumerate() {
            let rect = rects[index];
            if !(x >= rect.left && x < rect.right) {
                continue;
            }
            let margin = margin(rect.width());
            if place > 0 && x < rect.left + margin {
                return divider(self.order[place - 1], rect.left);
            }
            if x >= rect.right - margin {
                return (HHT_ONDIVIDER, index as i32);
            }
            return (HHT_ONHEADER, index as i32);
        }
        if let Some(&last) = self.order.last() {
            let right = rects[last].right;
            if x >= right && x < right + margin(size.0 - right) {
                return divider(last, right);
            }
        }
        (HHT_NOWHERE, -1)
    }

    /// The items' width together.
    pub fn total_width(&self) -> i32 {
        self.items.iter().map(|item| item.width.max(0)).sum()
    }

    /// An HDF_SPLITBUTTON item's drop-down part (#619): the right of its
    /// title, `title_height` high.
    pub fn dropdown_rect(&self, index: usize, title_height: i32) -> Option<Rect> {
        let item = self.items.get(index)?;
        if item.fmt & HDF_SPLITBUTTON == 0 {
            return None;
        }
        let rect = self.rects(title_height)[index];
        Some(Rect::new((rect.right - DROPDOWN).max(rect.left), 0, rect.right, title_height))
    }

    /// The overflow button (HDS_OVERFLOW, #619): at the right of a
    /// header `width` wide when the items do not fit in it.
    pub fn overflow_rect(&self, width: i32, title_height: i32) -> Option<Rect> {
        (self.total_width() > width).then(|| Rect::new((width - OVERFLOW).max(0), 0, width, title_height))
    }

    /// The first item left to right not shown whole left of `left` (the
    /// overflow button's): HDN_OVERFLOWCLICK's iItem (#619).
    pub fn first_hidden(&self, left: i32) -> Option<usize> {
        let rects = self.rects(0);
        self.order.iter().copied().find(|&index| rects[index].right > left)
    }

    /// `hit` in a header whose filter row starts at `bar` (HDS_FILTERBAR)
    /// and which shows `checkboxes` (HDS_CHECKBOXES) (#608): in the
    /// filter row, an item's filter (HHT_ONFILTER) or its button at the
    /// cell's right (HHT_ONFILTERBUTTON); on an HDF_CHECKBOX title's
    /// checkbox, HHT_ONITEMSTATEICON. With `overflow` (HDS_OVERFLOW) its
    /// button when shown is HHT_ONOVERFLOW, and an HDF_SPLITBUTTON item's
    /// drop-down part HHT_ONDROPDOWN, its divider a few pixels at its
    /// right (#619).
    pub fn hit_in(&self, x: i32, y: i32, size: (i32, i32), bar: Option<i32>, checkboxes: bool, overflow: bool) -> (u32, i32) {
        let rects = self.rects(size.1);
        let title_height = bar.unwrap_or(size.1);
        if overflow && y >= 0 && y < title_height {
            if self.overflow_rect(size.0, title_height).is_some_and(|button| button.contains(x, y)) {
                return (HHT_ONOVERFLOW, -1);
            }
        }
        if let Some(top) = bar {
            if y >= top && y < size.1 && x >= 0 && x < size.0 {
                // A divider is grabbed there too, but only right of it:
                // its button reaches the item's right (#1288,
                // hd1288-windows.txt: items of 100 and 120, "0-82
                // filter, 83-99 button, 100-107 divider 0, 108-202
                // filter 1").
                let (flags, item) = self.hit(x, y, size);
                if flags & (HHT_ONDIVIDER | HHT_ONDIVOPEN) != 0 && x >= rects[item as usize].right {
                    return (flags, item);
                }
                return match self.order.iter().find(|&&i| x >= rects[i].left && x < rects[i].right) {
                    Some(&index) if x >= rects[index].right - FILTER_BUTTON => (HHT_ONFILTERBUTTON, index as i32),
                    Some(&index) => (HHT_ONFILTER, index as i32),
                    None => (flags, item),
                };
            }
        }
        let (flags, item) = self.hit(x, y, size);
        if flags & (HHT_ONHEADER | HHT_ONDIVIDER | HHT_ONDIVOPEN) != 0 && item >= 0 && y < title_height {
            let rect = rects[item as usize];
            if let Some(part) = self.dropdown_rect(item as usize, title_height) {
                if x >= rect.left && part.contains(x, y) && x < rect.right - DROPDOWN_DIVIDER {
                    return (HHT_ONDROPDOWN, item);
                }
            }
        }
        if flags == HHT_ONHEADER && checkboxes && self.items[item as usize].fmt & HDF_CHECKBOX != 0 {
            let rect = rects[item as usize];
            let title = Rect::new(rect.left, rect.top, rect.right, bar.unwrap_or(rect.bottom));
            if checkbox_rect(title).contains(x, y) {
                return (HHT_ONITEMSTATEICON, item);
            }
        }
        (flags, item)
    }
}

/// Where an HDF_CHECKBOX item's checkbox is in its title's rectangle
/// (#608): at its left, in its middle.
pub fn checkbox_rect(title: Rect) -> Rect {
    Rect::sized(title.left + 4, title.top + (title.height() - CHECKBOX) / 2, CHECKBOX, CHECKBOX)
}

/// An item's filter cell (#608): its part of the filter row left of its
/// button, and the button.
pub fn filter_cells(rect: Rect, top: i32, bottom: i32) -> (Rect, Rect) {
    let button_left = (rect.right - FILTER_BUTTON).max(rect.left);
    (Rect::new(rect.left, top, button_left, bottom), Rect::new(button_left, top, rect.right, bottom))
}

/// Where a filter row starting at `top` ends as Windows draws it (#1288,
/// `testdata/hd1288b-windows.txt`): its cells' black line at twice the
/// top, so a row as high as the titles and a pixel; in a header of even
/// height a row of the background is left under it (44 high: the line
/// at 42), the buttons reaching the bottom.
pub fn filter_row_bottom(top: i32) -> i32 {
    2 * top + 1
}

/// What an empty filter cell shows in COLOR_GRAYTEXT where Windows shows
/// words of its own (#1357): OTW's own short prompt, not Microsoft's.
pub const FILTER_PROMPT: &str = "Type a filter";

/// Where a filter's text goes in its cell (`cell`, left of its button,
/// from the row's top), a line `line` high (tmHeight), as Windows draws
/// it (#1288, `testdata/hd1288b-windows.txt`): 6 in from the cell's
/// left, up to 6 before its button (the Edit's right), in the middle of the row down to
/// [`filter_row_bottom`] (version 6 paints its window colour behind the
/// text, as wide as the text: 6 to 28 for "abc" in the system font, rows
/// 22 to 37 of a row 20 to 41; Segoe UI 9 in a header 44 high from 24).
pub fn filter_text_slot(cell: Rect, line: i32) -> Rect {
    let top = cell.top + (filter_row_bottom(cell.top) - cell.top - line) / 2;
    Rect::new(cell.left + 6, top, (cell.right - 6).max(cell.left + 6), top + line)
}

pub fn with_header<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut Header) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<Controls>().headers.entry(hwnd).or_default())
}

/// Whether `hwnd` is a header (one whose state there is).
pub fn is_header(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.ext.find::<Controls>().is_some_and(|c| c.headers.contains_key(&hwnd))
}

fn client_size(ctx: &ApiContext, hwnd: u32) -> (i32, i32) {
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

fn style_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.style)
}

/// The height a header is laid out at (HDM_LAYOUT) and a list view's
/// rows start at: see [`height_of`]; drawn themed in comctl32 version 6
/// unless SetWindowTheme(L"", L"") took its theme off (#1278).
pub fn layout_height(ctx: &ApiContext, hwnd: u32) -> i32 {
    let text = ListFont::of(ctx, hwnd).header_height();
    height_of(text, crate::win32::uxtheme::draws_themed(ctx, hwnd), style_of(ctx, hwnd) & HDS_FILTERBAR != 0)
}

/// A themed header's titles are at least this high (#1278).
pub const THEMED_HEIGHT: i32 = 24;

/// A header's height from its font's (`text`, the font's height and 4),
/// as Windows makes it (#1278, `scripts/windows-oracle/lv1066.c` round
/// lv1278, run 50886428204, `testdata/lv1278-windows.txt` and
/// `lv1278v6-windows.txt`): the titles are `text` high, in a themed
/// version 6 header at least [`THEMED_HEIGHT`] (system font 24, Segoe UI
/// 9 24, Tahoma 8 24, Arial -20 27; themed off 20, 19, 17, 27 as in
/// version 5); a filter row (HDS_FILTERBAR, #608) adds `text` and a
/// pixel (39, 45 themed, for Segoe UI 9). Image lists, HDS_BUTTONS,
/// HDS_FLAT and items do not change it.
pub fn height_of(text: i32, themed: bool, filter_bar: bool) -> i32 {
    let titles = if themed { text.max(THEMED_HEIGHT) } else { text };
    if filter_bar { titles + text + 1 } else { titles }
}

/// Where the filter row starts (HDS_FILTERBAR, #608): see [`filter_top`].
fn bar_top(ctx: &ApiContext, hwnd: u32) -> Option<i32> {
    (style_of(ctx, hwnd) & HDS_FILTERBAR != 0).then(|| filter_top(client_size(ctx, hwnd).1))
}

/// Where an HDS_FILTERBAR header `height` high starts its filter row,
/// the titles above it, as Windows has it (#1288,
/// `scripts/windows-oracle/lv1066.c` round hd1288, run 51021001453,
/// `testdata/hd1288-windows.txt`): half of the height less a pixel,
/// whatever the font, theme, image list or HDS_BUTTONS, and in a window
/// higher or lower than HDM_LAYOUT's (45 high, themed: 22; 40: 19; 61:
/// 30). The themed titles' 24 do not count: HDM_HITTEST finds the
/// filters from 22 in a themed Segoe UI 9 header 45 high.
pub fn filter_top(height: i32) -> i32 {
    (height - 1).div_euclid(2)
}

/// Where HDM_EDITFILTER's Edit goes in an item's filter cell (`cell`,
/// left of its button, from the row's `top`), as Windows puts it
/// (#1288, `testdata/hd1288-windows.txt`): 6 in from each side, 2 under
/// the row's top, down to twice the top less 2 (header 45 high: 6, 24,
/// 77, 42 in an item of 100).
pub fn filter_edit_rect(cell: Rect) -> Rect {
    Rect::new(cell.left + 6, cell.top + 2, (cell.right - 6).max(cell.left + 7), (2 * cell.top - 2).max(cell.top + 3))
}

/// What (x, y) in the header is on, its filter row and checkboxes
/// counted (#608).
fn hit_at(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> (u32, i32) {
    let size = client_size(ctx, hwnd);
    let style = style_of(ctx, hwnd);
    let bar = bar_top(ctx, hwnd);
    with_header(ctx, hwnd, |h| h.hit_in(x, y, size, bar, style & HDS_CHECKBOXES != 0, style & HDS_OVERFLOW != 0))
}

/// The overflow button if it is shown (HDS_OVERFLOW and the items do not
/// fit), in the header's client (#619).
fn overflow_button(ctx: &ApiContext, hwnd: u32) -> Option<Rect> {
    if style_of(ctx, hwnd) & HDS_OVERFLOW == 0 {
        return None;
    }
    let size = client_size(ctx, hwnd);
    let title_height = bar_top(ctx, hwnd).unwrap_or(size.1);
    with_header(ctx, hwnd, |h| h.overflow_rect(size.0, title_height))
}

/// HDN_ITEMSTATEICONCLICK for item `index` (its format in an HDITEM,
/// #608): a checkbox clicked, or Space on the focused item (#619).
fn state_icon_click(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) {
    let fmt = with_header(ctx, hwnd, |h| h.items[index].fmt);
    notify_with(ctx, memory, hwnd, HDN_ITEMSTATEICONCLICK, index as i32, 0, |memory, block| {
        let hditem = block + NMHEADER.size(memory.ptr_size() == 8);
        let view = View::new(memory, &HDITEM, hditem);
        view.set(memory, HDI_F_MASK, HDI_FORMAT);
        view.set(memory, HDI_F_FMT, fmt);
        Some(u64::from(hditem))
    });
}

/// A key on the header with the focus (#619): the parent told
/// (HDN_ITEMKEYDOWN, the focused item, the key in iButton); Left, Right,
/// Home and End move the focus along the items left to right, Space
/// clicks the focused item's checkbox (HDS_CHECKBOXES), Escape stops a
/// drag.
fn key_down(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, key: u32) {
    if key == VK_ESCAPE {
        stop_drag(ctx, memory, hwnd);
        let _ = release_capture(ctx, memory, hwnd);
    }
    let Some((focus, order)) = with_header(ctx, hwnd, |h| (!h.items.is_empty()).then(|| (h.focus.min(h.items.len() - 1), h.order.clone()))) else { return };
    notify(ctx, memory, hwnd, HDN_ITEMKEYDOWN, focus as i32, key, None);
    // The parent may have closed its window there (Escape).
    if ctx.shared.borrow().gui.window(hwnd).is_none() {
        return;
    }
    let place = order.iter().position(|&i| i == focus).unwrap_or(0);
    let to = match key {
        VK_LEFT => Some(place.saturating_sub(1)),
        VK_RIGHT => Some((place + 1).min(order.len() - 1)),
        VK_HOME => Some(0),
        VK_END => Some(order.len() - 1),
        _ => None,
    };
    if let Some(to) = to {
        if order[to] != focus {
            with_header(ctx, hwnd, |h| h.focus = order[to]);
            invalidate(ctx, hwnd);
        }
    }
    let checkbox = style_of(ctx, hwnd) & HDS_CHECKBOXES != 0 && with_header(ctx, hwnd, |h| h.items[focus].fmt & HDF_CHECKBOX != 0);
    if key == VK_SPACE && checkbox {
        state_icon_click(ctx, memory, hwnd, focus);
    }
}

/// The pointer over the header at (x, y) (None: gone): the item it is
/// over is hot, its drop-down part shown (HDF_SPLITBUTTON, #619); the
/// header is told when the pointer leaves (WM_MOUSELEAVE).
fn track_hot(ctx: &ApiContext, hwnd: u32, at: Option<(i32, i32)>) {
    let size = client_size(ctx, hwnd);
    let title_height = bar_top(ctx, hwnd).unwrap_or(size.1);
    let (old, new, split) = with_header(ctx, hwnd, |h| {
        let rects = h.rects(title_height);
        let new = at.and_then(|(x, y)| h.order.iter().copied().find(|&i| rects[i].contains(x, y)));
        let split = [h.hot, new].iter().flatten().any(|&i| h.items.get(i).is_some_and(|item| item.fmt & HDF_SPLITBUTTON != 0));
        (core::mem::replace(&mut h.hot, new), new, split)
    });
    if new.is_some() {
        ctx.shared.borrow_mut().gui.mouse_leave = hwnd;
    }
    // (Themed, the hot item looks hot: drawn again, #488.)
    if old != new && (split || crate::win32::uxtheme::draws_themed(ctx, hwnd)) {
        invalidate(ctx, hwnd);
    }
}

/// An item's state in the theme's HP_HEADERITEM: HIS_NORMAL, HIS_HOT,
/// HIS_PRESSED, or HIS_SORTEDNORMAL/HOT/PRESSED for a sorted one
/// (HDF_SORTUP, HDF_SORTDOWN).
fn theme_item_state(fmt: u32, pressed: bool, hot: bool) -> i32 {
    let base = if pressed {
        3
    } else if hot {
        2
    } else {
        1
    };
    if fmt & (HDF_SORTUP | HDF_SORTDOWN) != 0 {
        base + 3
    } else {
        base
    }
}

/// Whether the header tells its parent in Unicode: always to a list view
/// (comctl32's list view answers WM_NOTIFYFORMAT so), else as the
/// parent's window procedure takes its text, unless CCM_SETUNICODEFORMAT
/// said.
pub fn notifies_wide(ctx: &ApiContext, hwnd: u32) -> bool {
    if let Some(set) = with_header(ctx, hwnd, |h| h.unicode) {
        return set;
    }
    let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
    let list = ctx.shared.borrow().gui.window(parent).is_some_and(|w| w.class.eq_ignore_ascii_case("SysListView32"));
    list || crate::win32::controls::notifies_wide(ctx, parent)
}

/// Send the parent WM_NOTIFY with an NMHEADER of item `item` (button
/// `button`) and, if `change` is given, an HDITEM of those fields
/// (mask, width); its answer. `code` is the Unicode code, sent ANSI to a
/// parent that takes ANSI.
pub fn notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, item: i32, button: u32, change: Option<(u32, i32)>) -> u32 {
    notify_with(ctx, memory, hwnd, code, item, button, |memory, block| {
        let (mask, width) = change?;
        let x64 = memory.ptr_size() == 8;
        let hditem = block + NMHEADER.size(x64);
        let view = View::new(memory, &HDITEM, hditem);
        view.set(memory, HDI_F_MASK, mask);
        view.set(memory, HDI_F_CXY, width as u32);
        Some(u64::from(hditem))
    })
}

/// `notify` with the HDITEM `pitem` gives (None: no HDITEM), whole: a
/// 64-bit program's own above 4 GiB (#2082; NMHEADER's pitem at 32 on
/// x64).
fn notify_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, item: i32, button: u32, pitem: impl FnOnce(&mut dyn GuestMemory, u32) -> Option<u64>) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(w) if w.parent != 0 => (w.parent, w.id),
        _ => return 0,
    };
    let code = if notifies_wide(ctx, hwnd) { code } else { ansi_code(code) };
    let x64 = memory.ptr_size() == 8;
    let size = NMHEADER.size(x64) + HDITEM.size(x64);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let pitem = pitem(memory, block).unwrap_or(0);
    let view = View::new(memory, &NMHEADER, block);
    for (field, value) in [(0, hwnd), (1, id), (NMH_CODE, code), (NMH_ITEM, item as u32), (NMH_BUTTON, button)] {
        view.set(memory, field, value);
    }
    view.set_wide(memory, NMH_PITEM, pitem);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    result
}

/// Send the parent a plain NMHDR notification (NM_RCLICK).
fn notify_plain(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(w) if w.parent != 0 => (w.parent, w.id),
        _ => return 0,
    };
    let x64 = memory.ptr_size() == 8;
    let size = crate::win32::x64::NMHDR.size(x64);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, code].into_iter().enumerate() {
        view.set(memory, field, value);
    }
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    result
}

/// An HDITEM's fields the mask names, as a change to an item.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub mask: u32,
    /// The title, as UTF-16.
    pub text: Option<Vec<u16>>,
    pub width: i32,
    pub fmt: u32,
    pub lparam: u64,
    pub image: i32,
    pub bitmap: u32,
    pub order: i32,
    pub state: u32,
    /// pszText was LPSTR_TEXTCALLBACK: the parent gives it (#607).
    pub text_callback: bool,
    /// HDI_FILTER's filter (#608).
    pub filter: Option<Filter>,
}

impl Change {
    /// Read an HDITEM (its text in `wide` or ANSI characters).
    /// The HDITEM, its text and filter whole: a 64-bit program's may be
    /// above 4 GiB (#2076).
    pub fn read(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Self {
        let view = View::new_at(memory, &HDITEM, va);
        let mask = view.get32(memory, HDI_F_MASK);
        let text_callback = mask & HDI_TEXT != 0 && view.get32(memory, HDI_F_TEXT) == CALLBACK;
        let text = (mask & HDI_TEXT != 0).then(|| {
            let at = view.get(memory, HDI_F_TEXT);
            // LPSTR_TEXTCALLBACK (asked for when shown) and no text: none
            // kept.
            if at < 0x10000 || at as u32 == CALLBACK {
                Vec::new()
            } else {
                read_units(memory, at, wide)
            }
        });
        let filter = (mask & HDI_FILTER != 0).then(|| {
            let (kind, at) = (view.get32(memory, HDI_F_TYPE), view.get(memory, HDI_F_FILTER));
            read_filter(memory, kind, at, wide)
        });
        Self {
            mask,
            filter,
            text,
            width: view.get32(memory, HDI_F_CXY) as i32,
            fmt: view.get32(memory, HDI_F_FMT),
            // (Whole, #2082.)
            lparam: view.get(memory, HDI_F_LPARAM),
            image: view.get32(memory, HDI_F_IMAGE) as i32,
            bitmap: view.get32(memory, HDI_F_BITMAP),
            order: view.get32(memory, HDI_F_ORDER) as i32,
            state: view.get32(memory, HDI_F_STATE),
            text_callback,
        }
    }

    /// Apply to `item`.
    pub fn apply(&self, item: &mut HeaderItem) {
        if self.mask & HDI_WIDTH != 0 {
            item.width = self.width;
        }
        if let Some(text) = &self.text {
            item.text = text.clone();
        }
        if self.mask & HDI_TEXT != 0 {
            item.callback = if self.text_callback { item.callback | HDI_TEXT } else { item.callback & !HDI_TEXT };
        }
        if self.mask & HDI_IMAGE != 0 {
            item.callback = if self.image == CALLBACK as i32 { item.callback | HDI_IMAGE } else { item.callback & !HDI_IMAGE };
        }
        if self.mask & HDI_FORMAT != 0 {
            item.fmt = self.fmt;
        }
        if self.mask & HDI_LPARAM != 0 {
            item.lparam = self.lparam;
        }
        if self.mask & HDI_IMAGE != 0 {
            item.image = self.image;
        }
        if self.mask & HDI_BITMAP != 0 {
            item.bitmap = self.bitmap;
        }
        if self.mask & HDI_STATE != 0 {
            item.state = self.state;
        }
        if let Some(filter) = &self.filter {
            item.filter = filter.clone();
        }
    }

    /// Write it as an HDITEM at `va` (zeroed first; its text in a buffer
    /// after it, `wide` or ANSI): the item a list view sends its header.
    pub fn write(&self, memory: &mut dyn GuestMemory, va: u32, wide: bool) {
        let x64 = memory.ptr_size() == 8;
        let size = HDITEM.size(x64);
        let _ = memory.write_bytes(va, &vec![0u8; size as usize]);
        let view = View::new(memory, &HDITEM, va);
        view.set(memory, HDI_F_MASK, self.mask);
        view.set(memory, HDI_F_CXY, self.width as u32);
        view.set(memory, HDI_F_FMT, self.fmt);
        view.set_wide(memory, HDI_F_LPARAM, self.lparam);
        view.set(memory, HDI_F_IMAGE, self.image as u32);
        view.set(memory, HDI_F_ORDER, self.order as u32);
        view.set(memory, HDI_F_STATE, self.state);
        if let Some(text) = &self.text {
            let at = va + size;
            let length = if wide {
                unicode::write_wide(memory, at, text, true);
                text.len()
            } else {
                let bytes = unicode::wide_to_ansi(text);
                let _ = memory.write_bytes(at, &[bytes.as_slice(), b"\0"].concat());
                bytes.len()
            };
            view.set(memory, HDI_F_TEXT, at);
            view.set(memory, HDI_F_CCH, length as u32 + 1);
        }
    }

    /// How much room `write` needs.
    pub fn room(&self, x64: bool) -> u32 {
        // (An ANSI form is never longer than two bytes a unit.)
        HDITEM.size(x64) + 2 * (self.text.as_ref().map_or(0, |t| t.len() as u32) + 1)
    }
}

/// A string of an A or W message as UTF-16: a W program's whole, an A
/// one's through the code page (#717).
/// (At its whole address: a 64-bit program's may be above 4 GiB, #2076.)
fn read_units(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if va < 0x10000 {
        Vec::new()
    } else if wide {
        unicode::read_wstr_at(memory, va)
    } else {
        unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, va))
    }
}

/// Text into an A or W message's buffer of `capacity` characters, cut to
/// it: UTF-16 for W, the code page's for A. (The buffer whole, #2076.)
fn write_units(memory: &mut dyn GuestMemory, va: u64, capacity: usize, text: &[u16], wide: bool) {
    if va == 0 || capacity == 0 {
        return;
    }
    if wide {
        unicode::write_wide_at(memory, va, &text[..text.len().min(capacity - 1)], true);
    } else {
        let mut bytes = unicode::wide_to_ansi(text);
        bytes.truncate(capacity - 1);
        bytes.push(0);
        let _ = memory.write_bytes_at(va, &bytes);
    }
}

/// An HDITEM's filter (#608): its type and what pvFilter points at (a
/// string's HDTEXTFILTER, a number, a SYSTEMTIME); none without
/// pvFilter or with HDFT_HASNOVALUE.
fn read_filter(memory: &mut dyn GuestMemory, kind: u32, at: u64, wide: bool) -> Filter {
    let mut filter = Filter { kind, ..Filter::default() };
    if at == 0 {
        filter.kind |= HDFT_HASNOVALUE;
        return filter;
    }
    if kind & HDFT_HASNOVALUE != 0 {
        return filter;
    }
    // (pvFilter and its text whole, #2076.)
    match kind & 0xF {
        HDFT_ISNUMBER => filter.number = memory.read_bytes_at(at, 4).map_or(0, |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        HDFT_ISDATE => {
            for (i, word) in filter.date.iter_mut().enumerate() {
                *word = memory.read_bytes_at(at + 2 * i as u64, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
            }
        }
        _ => {
            let text = View::new_at(memory, &HDTEXTFILTER, at).get(memory, 0);
            filter.text = read_units(memory, text, wide);
        }
    }
    filter
}

/// Fill an HDITEM's filter (#608): its type, and when pvFilter is given
/// the value there (a string into its HDTEXTFILTER's buffer, cut to
/// cchTextMax).
fn write_filter(memory: &mut dyn GuestMemory, view: &View, filter: &Filter, wide: bool) {
    view.set(memory, HDI_F_TYPE, filter.kind);
    // (pvFilter and its buffer whole, #2076.)
    let at = view.get(memory, HDI_F_FILTER);
    if at == 0 {
        return;
    }
    match filter.kind & 0xF {
        HDFT_ISNUMBER => {
            if filter.has_value() {
                let _ = memory.write_bytes_at(at, &filter.number.to_le_bytes());
            }
        }
        HDFT_ISDATE => {
            if filter.has_value() {
                let bytes: Vec<u8> = filter.date.iter().flat_map(|w| w.to_le_bytes()).collect();
                let _ = memory.write_bytes_at(at, &bytes);
            }
        }
        _ => {
            let text_filter = View::new_at(memory, &HDTEXTFILTER, at);
            let (buffer, capacity) = (text_filter.get(memory, 0), text_filter.get32(memory, 1));
            write_units(memory, buffer, capacity as usize, &filter.text, wide);
        }
    }
}

/// Fill an HDITEM with what its mask asks of `item` (index `index`).
fn get_item(memory: &mut dyn GuestMemory, va: u64, item: &HeaderItem, order: usize, wide: bool) {
    // (The HDITEM and its buffer whole, #2076.)
    let view = View::new_at(memory, &HDITEM, va);
    let mask = view.get32(memory, HDI_F_MASK);
    if mask & HDI_WIDTH != 0 {
        view.set(memory, HDI_F_CXY, item.width as u32);
    }
    if mask & HDI_TEXT != 0 {
        let (at, capacity) = (view.get(memory, HDI_F_TEXT), view.get32(memory, HDI_F_CCH));
        write_units(memory, at, capacity as usize, &item.text, wide);
    }
    if mask & HDI_FORMAT != 0 {
        view.set(memory, HDI_F_FMT, item.fmt);
    }
    if mask & HDI_LPARAM != 0 {
        view.set_wide(memory, HDI_F_LPARAM, item.lparam);
    }
    if mask & HDI_IMAGE != 0 {
        view.set(memory, HDI_F_IMAGE, item.image as u32);
    }
    if mask & HDI_BITMAP != 0 {
        view.set(memory, HDI_F_BITMAP, item.bitmap);
    }
    if mask & HDI_ORDER != 0 {
        view.set(memory, HDI_F_ORDER, order as u32);
    }
    if mask & HDI_STATE != 0 {
        view.set(memory, HDI_F_STATE, item.state);
    }
    if mask & HDI_FILTER != 0 {
        write_filter(memory, &view, &item.filter, wide);
    }
}

fn invalidate(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

/// HDM_SETITEM: the parent is asked (HDN_ITEMCHANGING, which it may
/// refuse with TRUE), the item changed, and the parent told
/// (HDN_ITEMCHANGED), both with the caller's HDITEM, as Windows does.
/// FALSE when refused or there is no such item.
pub fn set_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, change: &Change, pitem: u64) -> bool {
    if with_header(ctx, hwnd, |h| index >= h.items.len()) {
        return false;
    }
    if notify_with(ctx, memory, hwnd, HDN_ITEMCHANGINGW, index as i32, 0, |_, _| Some(pitem)) != 0 {
        return false;
    }
    let changed = with_header(ctx, hwnd, |h| {
        let Some(item) = h.items.get_mut(index) else { return false };
        change.apply(item);
        if change.mask & HDI_ORDER != 0 {
            h.move_to(index, change.order.max(0) as usize);
        }
        if change.mask & HDI_STATE != 0 && change.state & HDIS_FOCUSED != 0 {
            h.focus = index;
        }
        true
    });
    if !changed {
        return false;
    }
    invalidate(ctx, hwnd);
    notify_with(ctx, memory, hwnd, HDN_ITEMCHANGEDW, index as i32, 0, |_, _| Some(pitem));
    true
}

/// The header's procedure.
pub fn header_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    // An HDITEM lParam whole, as the program's SendMessage gives it: a
    // 64-bit program's may be above 4 GiB (#2076). OTW's own are below.
    let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
    match msg {
        // WM_CREATE: the state, empty.
        0x0001 => {
            with_header(ctx, hwnd, |_| ());
            0
        }
        HDM_GETITEMCOUNT => with_header(ctx, hwnd, |h| h.items.len() as u32),
        HDM_INSERTITEMA | HDM_INSERTITEMW => {
            if at == 0 {
                return u32::MAX;
            }
            let change = Change::read(memory, at, msg == HDM_INSERTITEMW);
            let mut item = HeaderItem { image: -1, ..HeaderItem::default() };
            change.apply(&mut item);
            let order = (change.mask & HDI_ORDER != 0 && change.order >= 0).then_some(change.order as usize);
            let at = with_header(ctx, hwnd, |h| h.insert(wparam as usize, item, order));
            invalidate(ctx, hwnd);
            at as u32
        }
        HDM_DELETEITEM => {
            let removed = with_header(ctx, hwnd, |h| h.remove(wparam as usize));
            invalidate(ctx, hwnd);
            u32::from(removed)
        }
        HDM_GETITEMA | HDM_GETITEMW => {
            if at == 0 || with_header(ctx, hwnd, |h| wparam as usize >= h.items.len()) {
                return 0;
            }
            // A callback's text or image: asked of the parent (#607).
            let mut item = display_item(ctx, memory, hwnd, wparam as usize);
            let (order, focused) = with_header(ctx, hwnd, |h| (h.order_of(wparam as usize).unwrap_or(0), h.focus == wparam as usize));
            // HDIS_FOCUSED: the item with the keyboard focus (#619).
            item.state = (item.state & !HDIS_FOCUSED) | if focused { HDIS_FOCUSED } else { 0 };
            get_item(memory, at, &item, order, msg == HDM_GETITEMW);
            1
        }
        HDM_SETITEMA | HDM_SETITEMW => {
            if at == 0 {
                return 0;
            }
            let change = Change::read(memory, at, msg == HDM_SETITEMW);
            // (The notifications' pitem the program's HDITEM, whole,
            // #2082.)
            u32::from(set_item(ctx, memory, hwnd, wparam as usize, &change, at))
        }
        // HDM_LAYOUT, HDM_HITTEST, HDM_GETITEMRECT: the HDLAYOUT (prc 0,
        // pwpos 8 on x64), its RECT and WINDOWPOS, the HDHITTESTINFO (pt
        // 0, flags 8, iItem 12) and the RECT whole (#2082).
        HDM_LAYOUT => {
            if at == 0 {
                return 0;
            }
            let layout = View::new_at(memory, &HDLAYOUT, at);
            let (rect_va, pos_va) = (layout.get(memory, 0), layout.get(memory, 1));
            let Some(rect) = crate::win32::gdi::read_rect_at(memory, rect_va) else { return 0 };
            let hidden = style_of(ctx, hwnd) & HDS_HIDDEN != 0;
            let height = if hidden { 0 } else { layout_height(ctx, hwnd) };
            let pos = View::new_at(memory, &crate::win32::x64::WINDOWPOS, pos_va);
            for (field, value) in [(0, hwnd), (1, 0), (2, rect.left as u32), (3, rect.top as u32), (4, rect.width() as u32), (5, height as u32), (6, 0x4)] {
                pos.set(memory, field, value);
            }
            let _ = crate::win32::gdi::write_rect_at(memory, rect_va, Rect::new(rect.left, rect.top + height, rect.right, rect.bottom));
            1
        }
        HDM_HITTEST => {
            use crate::win32::GuestMemoryAt;
            if at == 0 {
                return u32::MAX;
            }
            let (x, y) = (memory.read_u32_at(at).unwrap_or(0) as i32, memory.read_u32_at(at + 4).unwrap_or(0) as i32);
            let (flags, item) = hit_at(ctx, hwnd, x, y);
            let _ = memory.write_u32_at(at + 8, flags);
            let _ = memory.write_u32_at(at + 12, item as u32);
            item as u32
        }
        HDM_GETITEMRECT => {
            let height = client_size(ctx, hwnd).1;
            let Some(rect) = with_header(ctx, hwnd, |h| h.rects(height).get(wparam as usize).copied()) else { return 0 };
            if at == 0 {
                return 0;
            }
            let _ = crate::win32::gdi::write_rect_at(memory, at, rect);
            1
        }
        HDM_SETIMAGELIST => {
            let old = with_header(ctx, hwnd, |h| core::mem::replace(&mut h.images, lparam));
            invalidate(ctx, hwnd);
            old
        }
        HDM_GETIMAGELIST => with_header(ctx, hwnd, |h| h.images),
        HDM_ORDERTOINDEX => with_header(ctx, hwnd, |h| h.order.get(wparam as usize).map_or(wparam, |&i| i as u32)),
        HDM_GETORDERARRAY => {
            // Room for the items at least, as Windows takes it.
            let order = with_header(ctx, hwnd, |h| h.order.clone());
            // (The array whole, #2082.)
            use crate::win32::GuestMemoryAt;
            if (wparam as usize) < order.len() || at == 0 {
                return 0;
            }
            for (place, index) in order.into_iter().enumerate() {
                let _ = memory.write_u32_at(at + 4 * place as u64, index as u32);
            }
            1
        }
        HDM_SETORDERARRAY => {
            use crate::win32::GuestMemoryAt;
            let count = with_header(ctx, hwnd, |h| h.items.len());
            if wparam as usize != count || at == 0 {
                return 0;
            }
            let order: Vec<usize> = (0..count).map(|place| memory.read_u32_at(at + 4 * place as u64).unwrap_or(0) as usize).collect();
            let mut sorted = order.clone();
            sorted.sort_unstable();
            if sorted != (0..count).collect::<Vec<_>>() {
                return 0;
            }
            with_header(ctx, hwnd, |h| h.order = order);
            invalidate(ctx, hwnd);
            1
        }
        HDM_SETHOTDIVIDER => 0,
        HDM_SETBITMAPMARGIN => with_header(ctx, hwnd, |h| h.bitmap_margin.replace(wparam as i32).unwrap_or(BITMAP_MARGIN)) as u32,
        HDM_GETBITMAPMARGIN => with_header(ctx, hwnd, |h| h.bitmap_margin.unwrap_or(BITMAP_MARGIN)) as u32,
        CCM_SETUNICODEFORMAT => {
            let old = notifies_wide(ctx, hwnd);
            with_header(ctx, hwnd, |h| h.unicode = Some(wparam != 0));
            u32::from(old)
        }
        CCM_GETUNICODEFORMAT => u32::from(notifies_wide(ctx, hwnd)),
        CCM_SETVERSION => with_header(ctx, hwnd, |h| core::mem::replace(&mut h.version, wparam)),
        CCM_GETVERSION => with_header(ctx, hwnd, |h| h.version),
        // HDM_SETFILTERCHANGETIMEOUT: how long after a key a filter
        // being typed changes; the old one (#608), whatever MSDN says
        // (the index of the filter), as Windows answers Wine's tests: 0
        // changes nothing, a negative one is kept (#619).
        HDM_SETFILTERCHANGETIMEOUT => with_header(ctx, hwnd, |h| {
            let old = h.filter_timeout.unwrap_or(FILTER_TIMEOUT);
            if lparam != 0 {
                h.filter_timeout = Some(lparam);
            }
            old
        }),
        // HDM_EDITFILTER: a filter being typed ends (its text dropped
        // when lParam says), item wParam's is edited; TRUE when it is, as
        // on Windows even without HDS_FILTERBAR (Wine's tests, #619).
        HDM_EDITFILTER => {
            end_filter_edit(ctx, memory, hwnd, lparam == 0);
            u32::from(begin_filter_edit(ctx, memory, hwnd, wparam as usize) != 0)
        }
        // HDM_CLEARFILTER: item wParam's filter, or all (-1), emptied;
        // the parent told once (HDN_FILTERCHANGE).
        HDM_CLEARFILTER => {
            let all = wparam as i32 == -1;
            let editing = with_header(ctx, hwnd, |h| h.filter_edit.map(|e| e.item));
            if editing.is_some_and(|item| all || item == wparam as usize) {
                end_filter_edit(ctx, memory, hwnd, false);
            }
            let cleared = with_header(ctx, hwnd, |h| {
                let count = h.items.len();
                for (index, item) in h.items.iter_mut().enumerate() {
                    if all || index == wparam as usize {
                        item.filter = item.filter.cleared();
                    }
                }
                all || (wparam as usize) < count
            });
            if !cleared {
                return 0;
            }
            invalidate(ctx, hwnd);
            notify(ctx, memory, hwnd, HDN_FILTERCHANGE, wparam as i32, 0, None);
            1
        }
        // HDM_GETITEMDROPDOWNRECT: an HDF_SPLITBUTTON item's drop-down
        // part, in the header's parent's client as MSDN has it (#619).
        HDM_GETITEMDROPDOWNRECT => {
            let size = client_size(ctx, hwnd);
            let title_height = bar_top(ctx, hwnd).unwrap_or(size.1);
            let Some(part) = with_header(ctx, hwnd, |h| h.dropdown_rect(wparam as usize, title_height)) else { return 0 };
            if at == 0 {
                return 0;
            }
            let (x, y) = ctx.shared.borrow().gui.window(hwnd).map_or((0, 0), |w| (w.x, w.y));
            let _ = crate::win32::gdi::write_rect_at(memory, at, part.offset(x, y));
            1
        }
        // HDM_GETOVERFLOWRECT: the overflow button when it is shown, in
        // screen coordinates (#619).
        HDM_GETOVERFLOWRECT => {
            let Some(button) = overflow_button(ctx, hwnd) else { return 0 };
            if at == 0 {
                return 0;
            }
            let (ox, oy) = user::client_screen_origin(&ctx.shared.borrow().gui, hwnd);
            let _ = crate::win32::gdi::write_rect_at(memory, at, button.offset(ox, oy));
            1
        }
        // HDM_GETFOCUSEDITEM, HDM_SETFOCUSEDITEM (lParam): the item with
        // the keyboard focus (#619).
        HDM_GETFOCUSEDITEM => with_header(ctx, hwnd, |h| h.focus as u32),
        HDM_SETFOCUSEDITEM => {
            let set = with_header(ctx, hwnd, |h| (lparam as usize) < h.items.len() && {
                h.focus = lparam as usize;
                true
            });
            if set {
                invalidate(ctx, hwnd);
            }
            u32::from(set)
        }
        0x121D..=0x12FF => 0,
        // WM_SETFOCUS, WM_KILLFOCUS: the focused item's rectangle shown
        // or not (#619).
        0x0007 | 0x0008 => {
            invalidate(ctx, hwnd);
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // WM_MOUSELEAVE: no item hot (#619).
        0x02A3 => {
            track_hot(ctx, hwnd, None);
            0
        }
        // WM_COMMAND from the filter's edit (#608): typing restarts the
        // timeout; losing the focus ends it, its text kept.
        0x0111 => {
            let Some(edit) = with_header(ctx, hwnd, |h| h.filter_edit) else { return 0 };
            if lparam != edit.hwnd {
                return 0;
            }
            match wparam >> 16 {
                EN_CHANGE => {
                    // A negative one waits as long as a timer can (as
                    // SetTimer takes it).
                    let timeout = with_header(ctx, hwnd, |h| h.filter_timeout.unwrap_or(FILTER_TIMEOUT));
                    filter_timer(ctx, memory, hwnd, Some(timeout.min(0x7FFF_FFFF)));
                }
                EN_KILLFOCUS => {
                    end_filter_edit(ctx, memory, hwnd, true);
                }
                _ => {}
            }
            0
        }
        // WM_NOTIFY from a date filter's picker (#626): a date picked
        // restarts the timeout; the focus leaving ends it, its date kept.
        WM_NOTIFY => {
            let Some(edit) = with_header(ctx, hwnd, |h| h.filter_edit) else { return 0 };
            if lparam == 0 || View::new(memory, &crate::win32::x64::NMHDR, lparam).get32(memory, 0) != edit.hwnd {
                return 0;
            }
            match View::new(memory, &crate::win32::x64::NMHDR, lparam).get32(memory, 2) {
                crate::win32::datetime::DTN_DATETIMECHANGE => {
                    let timeout = with_header(ctx, hwnd, |h| h.filter_timeout.unwrap_or(FILTER_TIMEOUT));
                    filter_timer(ctx, memory, hwnd, Some(timeout.min(0x7FFF_FFFF)));
                }
                crate::win32::datetime::NM_KILLFOCUS => {
                    end_filter_edit(ctx, memory, hwnd, true);
                }
                _ => {}
            }
            0
        }
        // WM_TIMER: the filter typed so far is taken (HDN_FILTERCHANGE).
        0x0113 if wparam == FILTER_TIMER => {
            filter_timer(ctx, memory, hwnd, None);
            take_typed_filter(ctx, memory, hwnd);
            0
        }
        0x000F => {
            paint(ctx, memory, hwnd);
            0
        }
        0x0014 => 1, // WM_ERASEBKGND
        // WM_STYLECHANGED (#634): drawn in the new style (HDS_FILTERBAR's
        // row, HDS_CHECKBOXES, HDS_BUTTONS...), a list's laid out again.
        0x007D => {
            invalidate(ctx, hwnd);
            crate::win32::comctl32::header_restyled(ctx, memory, hwnd);
            0
        }
        // WM_SETFONT: kept (DefWindowProc), and drawn in.
        0x0030 => {
            let result = user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam);
            invalidate(ctx, hwnd);
            result
        }
        // WM_SETCURSOR over a divider: the sizing arrow.
        0x0020 if wparam == hwnd && lparam & 0xFFFF == 1 => {
            let (sx, sy) = ctx.shared.borrow().gui.cursor;
            let (ox, oy) = user::client_screen_origin(&ctx.shared.borrow().gui, hwnd);
            let (flags, _) = hit_at(ctx, hwnd, sx - ox, sy - oy);
            let tracking = with_header(ctx, hwnd, |h| matches!(h.drag, Some(Drag::Track { .. })));
            if (tracking || flags & (HHT_ONDIVIDER | HHT_ONDIVOPEN) != 0) && style_of(ctx, hwnd) & HDS_NOSIZING == 0 {
                let shape = crate::win32::cursor::Shape::from_id(crate::win32::cursor::IDC_SIZEWE);
                if let Some(shape) = shape {
                    ctx.shared.borrow().gui.shown.set_cursor_handle(shape.handle());
                    return 1;
                }
            }
            user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam)
        }
        // WM_LBUTTONDOWN, WM_LBUTTONDBLCLK
        0x0201 | 0x0203 => {
            let (x, y) = point(lparam);
            let size = client_size(ctx, hwnd);
            let (flags, item) = hit_at(ctx, hwnd, x, y);
            let style = style_of(ctx, hwnd);
            // #619: the overflow button: HDN_OVERFLOWCLICK with the first
            // item not shown whole.
            if flags == HHT_ONOVERFLOW {
                let left = overflow_button(ctx, hwnd).map_or(size.0, |b| b.left);
                let first = with_header(ctx, hwnd, |h| h.first_hidden(left)).map_or(-1, |i| i as i32);
                notify(ctx, memory, hwnd, HDN_OVERFLOWCLICK, first, 0, None);
                return 0;
            }
            if item < 0 {
                return 0;
            }
            let index = item as usize;
            // #619: a drop-down part clicked: HDN_DROPDOWN, no click.
            if flags == HHT_ONDROPDOWN {
                notify(ctx, memory, hwnd, HDN_DROPDOWN, item, 0, None);
                return 0;
            }
            // #608: a checkbox clicked (the parent ticks it), a filter's
            // button clicked (HDN_FILTERBTNCLICK; TRUE: the filter
            // changed), a filter edited in place.
            if flags == HHT_ONITEMSTATEICON {
                state_icon_click(ctx, memory, hwnd, index);
                return 0;
            }
            if flags == HHT_ONFILTERBUTTON {
                end_filter_edit(ctx, memory, hwnd, true);
                let rect = with_header(ctx, hwnd, |h| h.rects(size.1)[index]);
                let (_, button) = filter_cells(rect, bar_top(ctx, hwnd).unwrap_or(0), size.1);
                if filter_button_click(ctx, memory, hwnd, index, button) != 0 {
                    notify(ctx, memory, hwnd, HDN_FILTERCHANGE, item, 0, None);
                }
                return 0;
            }
            if flags == HHT_ONFILTER {
                if with_header(ctx, hwnd, |h| h.filter_edit.map(|e| e.item)) != Some(index) {
                    begin_filter_edit(ctx, memory, hwnd, index);
                }
                return 0;
            }
            if msg == 0x0203 {
                if flags & (HHT_ONDIVIDER | HHT_ONDIVOPEN) != 0 {
                    notify(ctx, memory, hwnd, HDN_DIVIDERDBLCLICKW, item, 0, None);
                } else if flags & HHT_ONHEADER != 0 {
                    notify(ctx, memory, hwnd, HDN_ITEMDBLCLICKW, item, 0, None);
                }
                return 0;
            }
            if flags & (HHT_ONDIVIDER | HHT_ONDIVOPEN) != 0 && style & HDS_NOSIZING == 0 {
                let (right, width) = with_header(ctx, hwnd, |h| (h.rects(size.1)[index].right, h.items[index].width));
                if notify(ctx, memory, hwnd, HDN_BEGINTRACKW, item, 0, Some((HDI_WIDTH, width))) == 0 {
                    with_header(ctx, hwnd, |h| h.drag = Some(Drag::Track { item: index, offset: right - x, width }));
                    capture(ctx, hwnd);
                }
            } else if flags & HHT_ONHEADER != 0 && style & (HDS_BUTTONS | HDS_DRAGDROP) != 0 {
                with_header(ctx, hwnd, |h| h.drag = Some(Drag::Press { item: index, inside: true, from: x, refused: false }));
                capture(ctx, hwnd);
                invalidate(ctx, hwnd);
            }
            0
        }
        // WM_MOUSEMOVE
        0x0200 => {
            let (x, y) = point(lparam);
            let size = client_size(ctx, hwnd);
            track_hot(ctx, hwnd, Some((x, y)));
            match with_header(ctx, hwnd, |h| h.drag) {
                // HDS_DRAGDROP: a title dragged sideways far enough moves
                // once the parent agrees (HDN_BEGINDRAG answered FALSE;
                // a list view refuses without LVS_EX_HEADERDRAGDROP).
                Some(Drag::Press { item, from, refused: false, .. }) if style_of(ctx, hwnd) & HDS_DRAGDROP != 0 && (x - from).abs() >= DRAG_DISTANCE => {
                    if notify(ctx, memory, hwnd, HDN_BEGINDRAG, item as i32, 0, None) == 0 {
                        let left = with_header(ctx, hwnd, |h| h.rects(size.1).get(item).map_or(0, |r| r.left));
                        with_header(ctx, hwnd, |h| h.drag = Some(Drag::Move { item, grab: from - left, x }));
                    } else {
                        let inside = with_header(ctx, hwnd, |h| h.hit(x, y, size)) == (HHT_ONHEADER, item as i32);
                        with_header(ctx, hwnd, |h| h.drag = Some(Drag::Press { item, inside, from, refused: true }));
                    }
                    invalidate(ctx, hwnd);
                }
                Some(Drag::Press { item, inside, from, refused }) => {
                    let now = with_header(ctx, hwnd, |h| h.hit(x, y, size)) == (HHT_ONHEADER, item as i32);
                    if now != inside {
                        with_header(ctx, hwnd, |h| h.drag = Some(Drag::Press { item, inside: now, from, refused }));
                        invalidate(ctx, hwnd);
                    }
                }
                Some(Drag::Move { item, grab, .. }) => {
                    with_header(ctx, hwnd, |h| h.drag = Some(Drag::Move { item, grab, x }));
                    invalidate(ctx, hwnd);
                }
                Some(Drag::Track { item, offset, .. }) => {
                    let left = with_header(ctx, hwnd, |h| h.rects(size.1).get(item).map_or(0, |r| r.left));
                    let width = (x + offset - left).max(0);
                    with_header(ctx, hwnd, |h| h.drag = Some(Drag::Track { item, offset, width }));
                    // HDN_TRACK: TRUE ends the drag where it is.
                    if notify(ctx, memory, hwnd, HDN_TRACKW, item as i32, 0, Some((HDI_WIDTH, width))) != 0 {
                        stop_drag(ctx, memory, hwnd);
                        let _ = release_capture(ctx, memory, hwnd);
                        return 0;
                    }
                    // HDS_FULLDRAG: the column follows as it is dragged.
                    let current = with_header(ctx, hwnd, |h| h.items.get(item).map(|i| i.width));
                    if style_of(ctx, hwnd) & HDS_FULLDRAG != 0 && current != Some(width) {
                        resize(ctx, memory, hwnd, item, width);
                    }
                }
                None => {}
            }
            0
        }
        // WM_LBUTTONUP
        0x0202 => {
            let drag = with_header(ctx, hwnd, |h| h.drag.take());
            match drag {
                Some(Drag::Press { item, .. }) => {
                    invalidate(ctx, hwnd);
                    let (x, y) = point(lparam);
                    let size = client_size(ctx, hwnd);
                    if style_of(ctx, hwnd) & HDS_BUTTONS != 0 && with_header(ctx, hwnd, |h| h.hit(x, y, size)) == (HHT_ONHEADER, item as i32) {
                        notify(ctx, memory, hwnd, HDN_ITEMCLICKW, item as i32, 0, None);
                    }
                }
                // A title dropped (#605): HDN_ENDDRAG with the order it
                // goes to, which the parent may refuse (TRUE); then it
                // moves there. No click.
                Some(Drag::Move { item, .. }) => {
                    let (x, _) = point(lparam);
                    let height = client_size(ctx, hwnd).1;
                    let order = with_header(ctx, hwnd, |h| h.order_at(item, h.drop_place(x, height)));
                    let refused = notify_with(ctx, memory, hwnd, HDN_ENDDRAG, item as i32, 0, |memory, block| {
                        let hditem = block + NMHEADER.size(memory.ptr_size() == 8);
                        let view = View::new(memory, &HDITEM, hditem);
                        view.set(memory, HDI_F_MASK, HDI_ORDER);
                        view.set(memory, HDI_F_ORDER, order as u32);
                        Some(u64::from(hditem))
                    }) != 0;
                    if !refused {
                        with_header(ctx, hwnd, |h| h.move_to(item, order));
                    }
                    invalidate(ctx, hwnd);
                }
                Some(Drag::Track { item, width, .. }) => {
                    // HDN_ENDTRACK, then the width set (HDN_ITEMCHANGING,
                    // HDN_ITEMCHANGED) whether or not it moved, as
                    // Windows does: WinForms takes a column's new width
                    // (ColumnWidthChanged) from that HDN_ITEMCHANGED, the
                    // ones during the drag being ignored.
                    notify(ctx, memory, hwnd, HDN_ENDTRACKW, item as i32, 0, Some((HDI_WIDTH, width)));
                    resize(ctx, memory, hwnd, item, width);
                }
                None => {}
            }
            // Then the mouse let go: NM_RELEASEDCAPTURE, where WinForms
            // raises ColumnClick for the LVN_COLUMNCLICK it was told of.
            if release_capture(ctx, memory, hwnd) {
                notify_plain(ctx, memory, hwnd, NM_RELEASEDCAPTURE);
            }
            0
        }
        // WM_RBUTTONUP: NM_RCLICK.
        0x0205 => {
            notify_plain(ctx, memory, hwnd, NM_RCLICK);
            0
        }
        // WM_CAPTURECHANGED, Escape: a drag stops where it is.
        0x0215 => {
            if ctx.shared.borrow().gui.capture != hwnd {
                stop_drag(ctx, memory, hwnd);
            }
            0
        }
        // WM_KEYDOWN (#619).
        0x0100 => {
            key_down(ctx, memory, hwnd, wparam);
            0
        }
        0x0002 => {
            ctx.shared.borrow_mut().gui.ext.get_mut::<Controls>().headers.remove(&hwnd);
            0
        }
        // WM_SETREDRAW is the header's own in comctl32 version 6: its
        // WS_VISIBLE stays, where DefWindowProc's (version 5's header)
        // takes it (#2303, vis2303.c `controls`).
        user::WM_SETREDRAW if ctx.shared.borrow().uxtheme.themed => 0,
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// Set item `item`'s width as HDM_SETITEM does (the parent asked and
/// told).
fn resize(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, item: usize, width: i32) {
    let change = Change { mask: HDI_WIDTH, width, ..Change::default() };
    let x64 = memory.ptr_size() == 8;
    let pitem = user::scratch(ctx, change.room(x64));
    if pitem == 0 {
        return;
    }
    change.write(memory, pitem, true);
    set_item(ctx, memory, hwnd, item, &change, u64::from(pitem));
    user::free_scratch(ctx, pitem);
}

/// A drag ended other than by letting go: a pressed item is let go
/// without a click, a divider dragged ends where it is (HDN_ENDTRACK).
fn stop_drag(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    match with_header(ctx, hwnd, |h| h.drag.take()) {
        Some(Drag::Track { item, width, .. }) => {
            notify(ctx, memory, hwnd, HDN_ENDTRACKW, item as i32, 0, Some((HDI_WIDTH, width)));
        }
        Some(Drag::Press { .. } | Drag::Move { .. }) => invalidate(ctx, hwnd),
        None => {}
    }
}

/// Send the parent HDN_FILTERBTNCLICK (NMHDFILTERBTNCLICK: the item and
/// its button's rectangle, #608); its answer.
fn filter_button_click(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, button: Rect) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(w) if w.parent != 0 => (w.parent, w.id),
        _ => return 0,
    };
    let size = NMHDFILTERBTNCLICK.size(memory.ptr_size() == 8);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, &NMHDFILTERBTNCLICK, block);
    for (field, value) in [(0, hwnd), (1, id), (2, HDN_FILTERBTNCLICK), (4, index as u32)] {
        view.set(memory, field, value);
    }
    let _ = crate::win32::gdi::write_rect(memory, view.at(5), button);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    result
}

/// Start (`Some(ms)`) or stop the timer of a filter being typed (#608).
fn filter_timer(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, timeout: Option<u32>) {
    let thread = memory.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.timers.retain(|t| !(t.hwnd == hwnd && t.id == u64::from(FILTER_TIMER)));
    if let Some(interval) = timeout {
        let due = shared.ticks() + u64::from(interval);
        shared.gui.timers.push(crate::win32::GuestTimer { hwnd, thread, id: u64::from(FILTER_TIMER), interval, proc_va: 0, due });
    }
}

/// The filter being typed taken as its item's (#608): the parent told
/// (HDN_FILTERCHANGE) when it changed. Whether it did.
fn take_typed_filter(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> bool {
    let Some(edit) = with_header(ctx, hwnd, |h| h.filter_edit) else { return false };
    // A date's picker (#626): its date as yyyy-mm-dd, none unchecked.
    let text = if crate::win32::datetime::is_date_picker(ctx, edit.hwnd) {
        let (st, valid) = crate::win32::datetime::with_picker(ctx, edit.hwnd, |p| (p.st, p.valid));
        if valid { format!("{:04}-{:02}-{:02}", st[0], st[1], st[3]).encode_utf16().collect() } else { Vec::new() }
    } else {
        // (What was typed whole, #717.)
        let Some(text) = ctx.shared.borrow().gui.window(edit.hwnd).map(crate::win32::controls::edit_units) else { return false };
        text
    };
    let changed = with_header(ctx, hwnd, |h| {
        let Some(item) = h.items.get_mut(edit.item) else { return false };
        let typed = item.filter.typed(&text);
        typed != item.filter && {
            item.filter = typed;
            true
        }
    });
    if changed {
        invalidate(ctx, hwnd);
        notify(ctx, memory, hwnd, HDN_FILTERCHANGE, edit.item as i32, 0, None);
    }
    changed
}

/// Edit item `index`'s filter in place (HDS_FILTERBAR, #608): an Edit
/// control over its cell with its value, all of it selected, the focus
/// in it (only digits for a number); the parent told
/// (HDN_BEGINFILTEREDIT). Enter or the focus leaving keep what was
/// typed, Escape drops it; typing changes the filter after the timeout
/// (HDM_SETFILTERCHANGETIMEOUT). The edit, or 0.
pub fn begin_filter_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> u32 {
    let size = client_size(ctx, hwnd);
    // Without HDS_FILTERBAR Windows edits it all the same (HDM_EDITFILTER
    // answers TRUE, Wine's tests): where the row would be (#619).
    let top = bar_top(ctx, hwnd).unwrap_or(filter_top(size.1));
    let Some((rect, filter)) = with_header(ctx, hwnd, |h| h.items.get(index).map(|item| (h.rects(size.1)[index], item.filter.clone()))) else { return 0 };
    let (cell, _) = filter_cells(rect, top, size.1);
    // A date is picked with a date picker, as Windows does (#626).
    if filter.kind & 0xF == HDFT_ISDATE {
        return begin_date_filter_edit(ctx, memory, hwnd, index, cell, &filter);
    }
    // WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | ES_AUTOHSCROLL (Windows'
    // 54000080, #1288), ES_NUMBER for a number.
    let number = if filter.kind & 0xF == HDFT_ISNUMBER { 0x2000 } else { 0 };
    let place = filter_edit_rect(cell);
    let params = user::CreateParams {
        class: "Edit".into(),
        title: unicode::wide_to_ansi(&filter.shown()),
        title_wide: Some(filter.shown()),
        style: 0x5400_0000 | 0x80 | number,
        x: place.left,
        y: place.top,
        width: place.width(),
        height: place.height(),
        parent: hwnd,
        ..Default::default()
    };
    let edit = user::create_window(ctx, memory, params);
    if edit == 0 {
        return 0;
    }
    // comctl32 subclasses it as a label's edit: Enter and Escape end it.
    let proc_va = ctx.builtin_proc("OTW_LabelEditProc");
    let font = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font);
    if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(edit) {
        if proc_va != 0 {
            window.wndproc = proc_va;
        }
        window.font = font;
    }
    with_header(ctx, hwnd, |h| h.filter_edit = Some(FilterEdit { hwnd: edit, item: index, ending: false }));
    notify(ctx, memory, hwnd, HDN_BEGINFILTEREDIT, index as i32, 0, None);
    if ctx.shared.borrow().gui.window(edit).is_none() {
        return 0;
    }
    user::set_focus(ctx, memory, edit);
    user::send(ctx, memory, edit, 0x00B1, 0, u32::MAX); // EM_SETSEL: all of it
    edit
}

/// A date filter edited with a date picker over its cell (#626): the
/// filter's date in it (today's without one), its first field picked;
/// a date picked changes the filter after the timeout, Enter or the
/// focus leaving keep it, Escape drops it.
fn begin_date_filter_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize, cell: Rect, filter: &Filter) -> u32 {
    let params = user::CreateParams {
        class: "SysDateTimePick32".into(),
        // WS_CHILD | WS_VISIBLE, the short date with its century.
        style: 0x5000_0000 | crate::win32::datetime::DTS_SHORTDATECENTURYFORMAT,
        x: cell.left + 1,
        y: cell.top + 1,
        width: (cell.width() - 2).max(1),
        height: (cell.height() - 2).max(1),
        parent: hwnd,
        ..Default::default()
    };
    let picker = user::create_window(ctx, memory, params);
    if picker == 0 {
        return 0;
    }
    let font = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font);
    user::send(ctx, memory, picker, 0x0030, font, 0);
    if filter.has_value() {
        let date = filter.date;
        crate::win32::datetime::with_picker(ctx, picker, |p| {
            if let Some(day) = crate::win32::monthcal::date_of(&date) {
                p.st = crate::win32::monthcal::with_date(&p.st, day);
            }
        });
        crate::win32::datetime::refresh(ctx, memory, picker);
    }
    with_header(ctx, hwnd, |h| h.filter_edit = Some(FilterEdit { hwnd: picker, item: index, ending: false }));
    notify(ctx, memory, hwnd, HDN_BEGINFILTEREDIT, index as i32, 0, None);
    if ctx.shared.borrow().gui.window(picker).is_none() {
        return 0;
    }
    user::set_focus(ctx, memory, picker);
    picker
}

/// End the filter being typed (#608): what was typed taken when `save`
/// (HDN_FILTERCHANGE if it changed), the parent told
/// (HDN_ENDFILTEREDIT), the edit gone, the focus back to the header's
/// parent if the edit had it. Whether one was being typed.
pub fn end_filter_edit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, save: bool) -> bool {
    if ctx.shared.borrow().gui.window(hwnd).is_none() {
        return false;
    }
    let edit = with_header(ctx, hwnd, |h| match &mut h.filter_edit {
        Some(edit) if !edit.ending => {
            edit.ending = true;
            Some(*edit)
        }
        _ => None,
    });
    let Some(edit) = edit else { return false };
    filter_timer(ctx, memory, hwnd, None);
    if save {
        take_typed_filter(ctx, memory, hwnd);
    }
    notify(ctx, memory, hwnd, HDN_ENDFILTEREDIT, edit.item as i32, 0, None);
    with_header(ctx, hwnd, |h| h.filter_edit = None);
    if ctx.shared.borrow().gui.focus_hwnd == edit.hwnd {
        let parent = ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.parent);
        user::set_focus(ctx, memory, if parent != 0 { parent } else { hwnd });
    }
    if ctx.shared.borrow().gui.window(edit.hwnd).is_some() {
        user::destroy_window(ctx, memory, edit.hwnd);
    }
    invalidate(ctx, hwnd);
    true
}

/// Item `index` as it is shown: a callback's text or image asked of the
/// parent (HDN_GETDISPINFO, in its character set), kept when it answers
/// HDI_DI_SETITEM, as Windows does (#607).
pub fn display_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: usize) -> HeaderItem {
    let Some(mut item) = with_header(ctx, hwnd, |h| h.items.get(index).cloned()) else { return HeaderItem::default() };
    if item.callback == 0 {
        return item;
    }
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(w) if w.parent != 0 => (w.parent, w.id),
        _ => return item,
    };
    let wide = notifies_wide(ctx, hwnd);
    const CAPACITY: u32 = 260;
    let x64 = memory.ptr_size() == 8;
    let size = NMHDDISPINFO.size(x64);
    let block = user::scratch(ctx, size + 2 * CAPACITY);
    if block == 0 {
        return item;
    }
    let _ = memory.write_bytes(block, &vec![0u8; (size + 2 * CAPACITY) as usize]);
    let view = View::new(memory, &NMHDDISPINFO, block);
    let code = if wide { HDN_GETDISPINFOW } else { ansi_code(HDN_GETDISPINFOW) };
    for (field, value) in [(0, hwnd), (1, id), (2, code), (NMHDI_ITEM, index as u32), (NMHDI_MASK, item.callback), (NMHDI_TEXT, block + size), (NMHDI_CCH, CAPACITY), (NMHDI_IMAGE, item.image as u32)] {
        view.set(memory, field, value);
    }
    view.set_wide(memory, NMHDI_LPARAM, item.lparam);
    user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    let mask = view.get32(memory, NMHDI_MASK);
    if item.callback & HDI_TEXT != 0 {
        // (Whole: a 64-bit parent may point it at its own text above
        // 4 GiB, #2076.)
        let at = view.get(memory, NMHDI_TEXT);
        item.text = if at < 0x10000 || at as u32 == CALLBACK { Vec::new() } else { read_units(memory, at, wide) };
    }
    if item.callback & HDI_IMAGE != 0 {
        item.image = view.get32(memory, NMHDI_IMAGE) as i32;
    }
    user::free_scratch(ctx, block);
    if mask & HDI_DI_SETITEM != 0 {
        item.callback = 0;
        let kept = item.clone();
        with_header(ctx, hwnd, |h| {
            if let Some(slot) = h.items.get_mut(index) {
                *slot = kept;
            }
        });
    }
    item
}

fn point(lparam: u32) -> (i32, i32) {
    ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32)
}

fn capture(ctx: &ApiContext, hwnd: u32) {
    ctx.shared.borrow_mut().gui.capture = hwnd;
}

fn release_capture(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> bool {
    let had = {
        let mut shared = ctx.shared.borrow_mut();
        let had = shared.gui.capture == hwnd;
        if had {
            shared.gui.capture = 0;
        }
        had
    };
    if had {
        user::send(ctx, memory, hwnd, 0x0215, 0, 0);
    }
    had
}

/// Where a title goes in `rect`: its text `text_width` wide cut to fit
/// with an ellipsis, at the left, the right or in the middle, the sort
/// arrow's room kept on its right.
pub fn title_layout(rect: Rect, fmt: u32, text_width: i32, image: Option<i32>, margin: i32) -> (i32, i32, Option<Rect>) {
    let mut left = rect.left + TEXT_MARGIN;
    if let Some(width) = image {
        left = rect.left + margin + width + margin / 2;
    }
    let arrow = fmt & (HDF_SORTUP | HDF_SORTDOWN) != 0;
    let right = rect.right - TEXT_MARGIN - if arrow { ARROW + 2 * TEXT_MARGIN } else { 0 };
    let room = (right - left).max(0);
    let shown = text_width.min(room);
    let x = match fmt & HDF_JUSTIFYMASK {
        HDF_RIGHT => right - shown,
        HDF_CENTER => left + (room - shown) / 2,
        _ => left,
    };
    let arrow = arrow.then(|| {
        let at = (x + shown + 2 * TEXT_MARGIN).min(rect.right - TEXT_MARGIN - ARROW);
        Rect::new(at, rect.top, at + ARROW, rect.bottom)
    });
    (x, room, arrow)
}

/// Send the parent NM_CUSTOMDRAW at `stage` (#607): an NMCUSTOMDRAW of
/// the header's `hdc`, `rect`, item `item` (its state and lParam); the
/// parent's answer (CDRF_*).
fn custom_draw(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, stage: u32, rect: Rect, item: (u32, u32, u64)) -> u32 {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(w) if w.parent != 0 => (w.parent, w.id),
        _ => return 0,
    };
    let size = NMCUSTOMDRAW.size(memory.ptr_size() == 8);
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, &NMCUSTOMDRAW, block);
    for (field, value) in [(0, hwnd), (1, id), (2, NM_CUSTOMDRAW), (NMCD_STAGE, stage), (NMCD_HDC, hdc), (NMCD_ITEM, item.0), (NMCD_STATE, item.1)] {
        view.set(memory, field, value);
    }
    // (lItemlParam the item's whole, #2082: at 72 on x64.)
    view.set_wide(memory, NMCD_LPARAM, item.2);
    let _ = crate::win32::gdi::write_rect(memory, view.at(NMCD_RECT), rect);
    let result = user::send(ctx, memory, parent, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    result
}

/// Send the parent WM_DRAWITEM for an HDF_OWNERDRAW item (ODT_HEADER,
/// ODA_DRAWENTIRE, ODS_SELECTED when pressed; its lParam the item data),
/// as Windows does (#607).
fn draw_item(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, index: usize, rect: Rect, pressed: bool, data: u64) {
    let (parent, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(w) if w.parent != 0 => (w.parent, w.id),
        _ => return,
    };
    let dis = user::scratch(ctx, 80);
    if dis == 0 {
        return;
    }
    let _ = memory.write_bytes(dis, &[0u8; 80]);
    let view = View::new(memory, &crate::win32::x64::DRAWITEMSTRUCT, dis);
    for (field, value) in [(0, ODT_HEADER), (1, id), (2, index as u32), (3, 1), (4, u32::from(pressed)), (5, hwnd), (6, hdc)] {
        view.set(memory, field, value);
    }
    // (itemData the item's lParam whole, #2082.)
    view.set_wide(memory, 8, data);
    let _ = crate::win32::gdi::write_rect(memory, view.at(7), rect);
    user::send(ctx, memory, parent, 0x002B, id, dis);
    user::free_scratch(ctx, dis);
}

/// The DC's font and text colour (as Rgb) after the parent's custom
/// drawing changed them (CDRF_NEWFONT); `set` puts the header's first.
pub(crate) fn dc_font_colour(ctx: &ApiContext, hdc: u32, set: Option<(u32, u32)>) -> (u32, u32) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(dc) = shared.gdi.dcs.get_mut(&hdc) else { return set.unwrap_or_default() };
    if let Some((font, colour)) = set {
        dc.attrs.font = font;
        dc.attrs.text_color = crate::win32::gfx::rgb_to_colorref(colour);
    }
    (dc.attrs.font, crate::win32::gfx::colorref_to_rgb(dc.attrs.text_color))
}

/// Paint the header: each item a raised cell with its title (and sort
/// arrow, image), the pressed one sunk; the rest of the header a cell of
/// its own. The parent custom-draws it (NM_CUSTOMDRAW: the whole, then
/// each item with CDRF_NOTIFYITEMDRAW, which it may draw itself,
/// CDRF_SKIPDEFAULT, or in its own font and colour, CDRF_NEWFONT) and
/// draws HDF_OWNERDRAW items (WM_DRAWITEM) (#607). A title being dragged
/// (#605) follows the pointer, a line where it would go.
fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    use crate::win32::gdi::sys_color;
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let (width, height) = client_size(ctx, hwnd);
    let client = Rect::new(0, 0, width, height);
    let font = ListFont::of(ctx, hwnd);
    // The titles over the filter row (HDS_FILTERBAR, #608).
    let bar = bar_top(ctx, hwnd);
    let title_height = bar.unwrap_or(height);
    let count = with_header(ctx, hwnd, |h| h.items.len());
    // Callbacks answered first (HDN_GETDISPINFO), as Windows asks them.
    let shown: Vec<HeaderItem> = (0..count).map(|index| display_item(ctx, memory, hwnd, index)).collect();
    let mut header = with_header(ctx, hwnd, |h| h.clone());
    header.items = shown;
    let rects = header.rects(title_height);
    let style = style_of(ctx, hwnd);
    let pressed = match header.drag {
        Some(Drag::Press { item, inside: true, .. }) if style & HDS_BUTTONS != 0 => Some(item),
        _ => None,
    };
    let (image_size, _) = crate::win32::comctl32::list_image(ctx, header.images, -1);
    let margin = header.bitmap_margin.unwrap_or(BITMAP_MARGIN);
    let flags = custom_draw(ctx, memory, hwnd, hdc, CDDS_PREPAINT, client, (0, 0, 0));
    if flags & CDRF_SKIPDEFAULT != 0 {
        user::end_paint(ctx, hwnd, hdc);
        user::free_scratch(ctx, ps);
        return;
    }
    let right = rects.iter().map(|r| r.right).max().unwrap_or(0);
    // In a themed program each item is the theme's HP_HEADERITEM in its
    // state (normal, hot, pressed, sorted), the space after them too (as
    // high as the header, beside the filter row too, #1288), the titles
    // in its colour and not pushed when pressed (#488).
    let themed = crate::win32::uxtheme::draws_themed(ctx, hwnd);
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            p.fill(client, sys_color(15));
            if right < width {
                if themed {
                    crate::win32::uxtheme::draw::part(p, crate::win32::uxtheme::look::Class::Header, 1, 1, Rect::new(right, 0, width, height));
                } else {
                    p.raised_button(Rect::new(right, 0, width, height));
                }
            }
        });
    }
    for &index in &header.order {
        let item = &header.items[index];
        let rect = rects[index];
        let down = pressed == Some(index);
        let item_flags = if flags & CDRF_NOTIFYITEMDRAW != 0 {
            dc_font_colour(ctx, hdc, Some((font.handle(), sys_color(18))));
            custom_draw(ctx, memory, hwnd, hdc, CDDS_ITEMPREPAINT, rect, (index as u32, if down { CDIS_SELECTED } else { 0 }, item.lparam))
        } else {
            0
        };
        if item_flags & CDRF_SKIPDEFAULT != 0 {
            continue;
        }
        let item_state = theme_item_state(item.fmt, down, header.hot == Some(index));
        let themed_ink = {
            let mut shared = ctx.shared.borrow_mut();
            user::with_painter(&mut shared, hwnd, true, |p| {
                if themed {
                    crate::win32::uxtheme::draw::part(p, crate::win32::uxtheme::look::Class::Header, 1, item_state, rect).map(|l| l.text)
                } else {
                    if down {
                        p.sunken(rect)
                    } else {
                        p.raised_button(rect)
                    }
                    None
                }
            })
            .flatten()
        };
        // HDS_CHECKBOXES: an HDF_CHECKBOX item's checkbox before its
        // title (#608).
        let checkbox = style & HDS_CHECKBOXES != 0 && item.fmt & HDF_CHECKBOX != 0;
        if checkbox && item.fmt & HDF_OWNERDRAW == 0 {
            let mut shared = ctx.shared.borrow_mut();
            user::with_painter(&mut shared, hwnd, true, |p| crate::win32::comctl32::paint_checkbox(p, checkbox_rect(rect), item.fmt & HDF_CHECKED != 0));
        }
        let mut title = if checkbox { Rect::new(rect.left + 4 + CHECKBOX, rect.top, rect.right, rect.bottom) } else { rect };
        // HDF_SPLITBUTTON: the title left of its drop-down part, which is
        // shown while the item is hot (#619).
        if let Some(part) = header.dropdown_rect(index, title_height) {
            title.right = part.left.max(title.left);
            if header.hot == Some(index) && item.fmt & HDF_OWNERDRAW == 0 {
                let mut shared = ctx.shared.borrow_mut();
                user::with_painter(&mut shared, hwnd, true, |p| {
                    p.vline(part.left, part.top + 3, part.bottom - 3, sys_color(16));
                    p.vline(part.left + 1, part.top + 3, part.bottom - 3, sys_color(20));
                    let (cx, cy) = (part.left + 1 + part.width() / 2, part.top + part.height() / 2 - 1);
                    for row in 0..3 {
                        p.hline(cx - 3 + row, cx + 3 - row, cy + row, sys_color(18));
                    }
                });
            }
        }
        if item.fmt & HDF_OWNERDRAW != 0 {
            draw_item(ctx, memory, hwnd, hdc, index, rect, down, item.lparam);
        } else {
            let (item_font, colour) = if item_flags & CDRF_NEWFONT != 0 {
                let (handle, colour) = dc_font_colour(ctx, hdc, None);
                (ListFont::of_handle(ctx, handle).like(&ListFont::of(ctx, hwnd)), colour)
            } else {
                (ListFont::of(ctx, hwnd), themed_ink.unwrap_or(sys_color(18)))
            };
            draw_title(ctx, memory, hwnd, hdc, &item_font, item, title, colour, i32::from(down && !themed), (header.images, image_size, margin));
        }
        if item_flags & CDRF_NOTIFYPOSTPAINT != 0 {
            custom_draw(ctx, memory, hwnd, hdc, CDDS_ITEMPOSTPAINT, rect, (index as u32, 0, item.lparam));
        }
    }
    // The filter row (#608), as Windows draws it (#1288,
    // `testdata/hd1288b-windows.txt`): each item's cell on the button
    // face (version 5: the window's colour) over a black line, its
    // filter's text in its slot, its button raised at its right with a
    // funnel.
    if let Some(top) = bar {
        let full = header.rects(height);
        let version6 = ctx.shared.borrow().uxtheme.themed;
        let line = font.text_height();
        let bottom = filter_row_bottom(top).min(height);
        let cells: Vec<(Rect, Rect, Rect, Vec<u16>, i32, bool)> = header
            .order
            .iter()
            .map(|&index| {
                let (cell, button) = filter_cells(full[index], top, height);
                let shown = header.items[index].filter.shown_in(ctx);
                let prompt = shown.is_empty() && header.filter_edit.map(|e| e.item) != Some(index);
                let text = if prompt { FILTER_PROMPT.encode_utf16().collect() } else { shown };
                let slot = filter_text_slot(cell, line);
                let fitted = font.fit(&text, slot.width());
                let width = font.width(&fitted);
                (cell, button, slot, fitted, width, prompt)
            })
            .collect();
        {
            let mut shared = ctx.shared.borrow_mut();
            user::with_painter(&mut shared, hwnd, true, |p| {
                for (cell, button, slot, text, width, _) in &cells {
                    p.fill(Rect::new(cell.left, top, cell.right, bottom - 1), sys_color(if version6 { 15 } else { 5 }));
                    p.hline(cell.left, cell.right, bottom - 1, 0x000000);
                    // Version 6 puts the text on the window's colour, as
                    // wide as it is.
                    if version6 && !text.is_empty() {
                        p.fill(Rect::new(slot.left, slot.top, (slot.left + width).min(slot.right), slot.bottom), sys_color(5));
                    }
                    p.fill(*button, sys_color(15));
                    p.edge(*button, sys_color(22), sys_color(20), sys_color(21), sys_color(16));
                    // The funnel: a triangle narrowing down, a stem.
                    let (cx, cy) = (button.left + button.width() / 2, button.top + button.height() / 2 - 3);
                    for row in 0..4 {
                        p.hline(cx - 4 + row, cx + 4 - row, cy + row, sys_color(18));
                    }
                    p.vline(cx, cy + 4, cy + 7, sys_color(18));
                }
            });
        }
        let texts: Vec<ListText> = cells
            .iter()
            .filter(|(_, _, _, text, _, _)| !text.is_empty())
            .map(|(_, _, slot, text, _, prompt)| ListText { x: slot.left, y: slot.top, text: text.clone(), clip: *slot, color: sys_color(if *prompt { 17 } else { 8 }) })
            .collect();
        crate::win32::comctl32::draw_texts(ctx, memory, hwnd, hdc, &font, &texts);
    }
    // HDS_OVERFLOW: the overflow button over the items that do not fit,
    // a chevron on it; the focused item's rectangle while the header has
    // the focus (#619).
    let overflow = if style & HDS_OVERFLOW != 0 { header.overflow_rect(width, title_height) } else { None };
    let focus = (ctx.shared.borrow().gui.focus_hwnd == hwnd).then(|| rects.get(header.focus).copied()).flatten();
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            if let Some(button) = overflow {
                p.fill(button, sys_color(15));
                p.raised_button(button);
                let (cx, cy) = (button.left + button.width() / 2 - 3, button.top + button.height() / 2);
                for arrow in [0, 4] {
                    for i in 0..3 {
                        p.vline(cx + arrow + i, cy - 2 + i, cy + 3 - i, sys_color(18));
                    }
                }
            }
            if let Some(rect) = focus {
                let inner = Rect::new(rect.left + 3, rect.top + 3, rect.right - 3, rect.bottom - 3);
                for x in (inner.left..inner.right).step_by(2) {
                    p.pixel(x, inner.top, sys_color(18));
                    p.pixel(x, inner.bottom - 1, sys_color(18));
                }
                for y in (inner.top..inner.bottom).step_by(2) {
                    p.pixel(inner.left, y, sys_color(18));
                    p.pixel(inner.right - 1, y, sys_color(18));
                }
            }
        });
    }
    // A title being dragged: a copy of it under the pointer, and a line
    // at the divider where it would drop.
    if let Some(Drag::Move { item, grab, x }) = header.drag {
        let place = header.drop_place(x, height);
        let at = header.order.get(place).map_or(right, |&i| rects[i].left);
        let rect = rects[item];
        let copy = Rect::new(x - grab, 0, x - grab + rect.width(), title_height);
        {
            let mut shared = ctx.shared.borrow_mut();
            user::with_painter(&mut shared, hwnd, true, |p| {
                p.fill(copy, sys_color(16));
                p.raised_button(copy);
                p.fill(Rect::new(at - 1, 0, at + 1, title_height), sys_color(13));
            });
        }
        draw_title(ctx, memory, hwnd, hdc, &font, &header.items[item], copy, sys_color(14), 0, (header.images, image_size, margin));
    }
    if flags & CDRF_NOTIFYPOSTPAINT != 0 {
        custom_draw(ctx, memory, hwnd, hdc, CDDS_POSTPAINT, client, (0, 0, 0));
    }
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

/// Draw an item's title in `rect` (pushed `push` pixels when pressed):
/// its image, its text cut to fit by its format in `font` and `colour`,
/// its sort arrow.
#[allow(clippy::too_many_arguments)]
fn draw_title(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, hdc: u32, font: &ListFont, item: &HeaderItem, rect: Rect, colour: u32, push: i32, (images, image_size, margin): (u32, Option<(i32, i32)>, i32)) {
    use crate::win32::gdi::sys_color;
    let height = rect.height();
    let image = (item.fmt & HDF_IMAGE != 0 && item.image >= 0).then(|| crate::win32::comctl32::list_image(ctx, images, item.image).1).flatten();
    let (x, room, arrow) = title_layout(rect, item.fmt, font.width(&item.text), image.as_ref().and(image_size.map(|s| s.0)), margin);
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            if let (Some(image), Some((_, ih))) = (&image, image_size) {
                crate::win32::comctl32::paint_image(p, rect.left + margin + push, rect.top + (height - ih) / 2 + push, image);
            }
            // The sort arrow: a small triangle, its point up (ascending)
            // or down.
            if let Some(at) = arrow {
                let up = item.fmt & HDF_SORTUP != 0;
                let middle = at.top + at.height() / 2;
                for row in 0..4 {
                    let (y, half) = if up { (middle - 2 + row, row) } else { (middle + 1 - row, row) };
                    p.hline(at.left + 3 - half, at.left + 4 + half, y, sys_color(16));
                }
            }
        });
    }
    let clip = Rect::new(rect.left + 1, rect.top, (rect.right - 2).max(rect.left + 1), rect.bottom);
    let text = ListText { x: x + push, y: font.text_top(rect.top, height) + push, text: font.fit(&item.text, room), clip, color: colour };
    crate::win32::comctl32::draw_texts(ctx, memory, hwnd, hdc, font, &[text]);
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    use crate::win32::comctl32::units;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn header_of(widths: &[i32]) -> Header {
        let mut header = Header::default();
        for (i, &width) in widths.iter().enumerate() {
            header.insert(i, HeaderItem { text: units(&format!("C{i}")), width, ..HeaderItem::default() }, None);
        }
        header
    }

    #[test]
    fn items_lie_left_to_right_in_their_order() {
        let mut header = header_of(&[100, 50, 80]);
        assert_eq!(header.rects(20), vec![Rect::new(0, 0, 100, 20), Rect::new(100, 0, 150, 20), Rect::new(150, 0, 230, 20)]);
        // An item put first (HDI_ORDER 0) is drawn first; the others keep
        // their indices, moved up one.
        let at = header.insert(1, HeaderItem { width: 10, ..HeaderItem::default() }, Some(0));
        assert_eq!(at, 1);
        assert_eq!(header.order, vec![1, 0, 2, 3]);
        assert_eq!(header.rects(20)[1], Rect::new(0, 0, 10, 20));
        assert_eq!(header.rects(20)[0], Rect::new(10, 0, 110, 20));
        assert!(header.remove(1));
        assert_eq!(header.order, vec![0, 1, 2]);
        assert!(!header.remove(3));
    }

    /// A divider is grabbed up to `DIVIDER_WIDTH` either side of it:
    /// right of an item's end it is that item's (the next one's left
    /// part), and past the last item; an item of no width has an open
    /// divider; a narrow item's dividers take a quarter of it each.
    #[test]
    fn a_hit_test_finds_titles_and_dividers() {
        let header = header_of(&[100, 50, 0]);
        let size = (300, 20);
        assert_eq!(header.hit(40, 5, size), (HHT_ONHEADER, 0));
        assert_eq!(header.hit(91, 5, size), (HHT_ONHEADER, 0));
        assert_eq!(header.hit(92, 5, size), (HHT_ONDIVIDER, 0));
        assert_eq!(header.hit(107, 5, size), (HHT_ONDIVIDER, 0), "the next item's left part");
        assert_eq!(header.hit(108, 5, size), (HHT_ONHEADER, 1));
        assert_eq!(header.hit(145, 5, size), (HHT_ONDIVIDER, 1));
        assert_eq!(header.hit(152, 5, size), (HHT_ONDIVOPEN, 2), "past the last, of no width");
        assert_eq!(header.hit(200, 5, size), (HHT_NOWHERE, -1));
        assert_eq!(header.hit(-1, 5, size), (HHT_TOLEFT, -1));
        assert_eq!(header.hit(10, 25, size), (HHT_BELOW, -1));
        assert_eq!(header_of(&[15]).hit(11, 5, size), (HHT_ONHEADER, 0));
        assert_eq!(header_of(&[15]).hit(12, 5, size), (HHT_ONDIVIDER, 0), "a narrow item's last quarter");
    }

    /// #918: HDM_HITTEST along a header 360 wide, for every set of item
    /// widths tabs917 printed on Windows (Server 2022 and 2025, comctl32
    /// version 5, run 50482346371): where the answer changes, as
    /// "x:flags,item".
    #[test]
    fn hdm_hittest_answers_along_a_header_as_windows_does() {
        const ORACLE: &str = include_str!("testdata/tabs917-windows.txt");
        let mut seen = 0;
        for line in ORACLE.lines().filter_map(|l| l.trim_start().strip_prefix("items ")) {
            let (widths, windows) = line.split_once(" (flags, item): ").unwrap();
            let widths: Vec<i32> = widths.trim_end_matches(", HDS_BUTTONS").split(' ').map(|w| w.parse().unwrap()).collect();
            let header = header_of(&widths);
            let mut ours = Vec::new();
            let mut last = (u32::MAX, -9);
            for x in 0..360 {
                let now = header.hit(x, 10, (360, 20));
                if now != last {
                    ours.push(format!("{x}:{:x},{}", now.0, now.1));
                    last = now;
                }
            }
            assert_eq!(ours.join(" "), windows, "items {widths:?}");
            seen += 1;
        }
        assert_eq!(seen, 11);
    }

    #[test]
    fn hdn_codes_go_between_unicode_and_ansi() {
        assert_eq!(ansi_code(HDN_ITEMCLICKW), -302i32 as u32);
        assert_eq!(ansi_code(HDN_ITEMCHANGINGW), -300i32 as u32);
        assert_eq!(ansi_code(HDN_TRACKW), -308i32 as u32);
        assert_eq!(ansi_code(HDN_BEGINDRAG), HDN_BEGINDRAG);
        assert_eq!(ansi_code(NM_RCLICK), NM_RCLICK);
        assert_eq!(wide_code(-306i32 as u32), HDN_BEGINTRACKW);
        assert_eq!(wide_code(HDN_ENDDRAG), HDN_ENDDRAG);
        assert_eq!(wide_code(HDN_TRACKW), HDN_TRACKW);
    }

    #[test]
    fn structures_have_windows_layouts() {
        // HDITEM: 48 bytes on 32-bit, 72 on 64-bit (pvFilter at 56).
        assert_eq!((HDITEM.size(false), HDITEM.size(true)), (48, 72));
        // NMHEADER: iItem after the 24-byte NMHDR on 64-bit, pitem at 32.
        assert_eq!((NMHEADER.size(false), NMHEADER.size(true)), (24, 40));
        let mut memory = crate::win32::nt6::testing::Sparse::new(8);
        let view = View::new(&memory, &NMHEADER, 0x1000);
        assert_eq!((view.at(NMH_ITEM), view.at(NMH_BUTTON), view.at(NMH_PITEM)), (0x1018, 0x101C, 0x1020));
        let item = View::new(&memory, &HDITEM, 0x2000);
        assert_eq!((item.at(HDI_F_TEXT), item.at(HDI_F_FMT), item.at(HDI_F_LPARAM), item.at(HDI_F_ORDER), item.at(HDI_F_STATE)), (0x2008, 0x201C, 0x2020, 0x202C, 0x2040));
        view.set(&mut memory, NMH_ITEM, 3);
        assert_eq!(memory.read_u32(0x1018), Some(3));
    }

    /// A title is cut to its room; right-aligned and centred ones sit
    /// right and in the middle; a sort arrow takes room on the right.
    #[test]
    fn titles_are_placed_by_their_format() {
        let rect = Rect::new(100, 0, 200, 20);
        assert_eq!(title_layout(rect, HDF_LEFT, 30, None, 6), (105, 90, None));
        assert_eq!(title_layout(rect, HDF_RIGHT, 30, None, 6).0, 195 - 30);
        assert_eq!(title_layout(rect, HDF_CENTER, 30, None, 6).0, 105 + 30);
        let (x, room, arrow) = title_layout(rect, HDF_SORTUP, 30, None, 6);
        assert_eq!((x, room), (105, 90 - 17));
        let arrow = arrow.unwrap();
        assert_eq!((arrow.left, arrow.width()), (105 + 30 + 10, ARROW));
        assert_eq!(title_layout(rect, HDF_LEFT, 30, Some(16), 6).0, 100 + 6 + 16 + 3, "an image first");
    }

    /// #488: a themed program's header draws each item as the theme's
    /// HP_HEADERITEM in its state (the hot one hot), the space after
    /// them as a normal item; unthemed (or themed off) the classic
    /// outlines in the same places. Pressed and sorted items take the
    /// pressed and sorted states.
    #[test]
    fn a_themed_header_draws_the_themes_items() {
        use crate::win32::uxtheme::look::{self, Class};
        assert_eq!((theme_item_state(0, false, false), theme_item_state(0, false, true), theme_item_state(0, true, true)), (1, 2, 3));
        assert_eq!((theme_item_state(HDF_SORTUP, false, false), theme_item_state(HDF_SORTDOWN, false, true), theme_item_state(HDF_SORTUP, true, false)), (4, 5, 6));
        let paint_with = |themed: bool, off: bool| {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let mut memory = crate::win32::nt6::testing::Sparse::new(4);
            let hwnd = 0x400;
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "SysHeader32".into(), width: 300, height: 24, visible: true, ..Default::default() });
            if off {
                ctx.shared.borrow_mut().uxtheme.unthemed_windows.insert(hwnd);
            }
            with_header(&ctx, hwnd, |h| {
                *h = header_of(&[100, 60, 80]);
                h.hot = Some(1);
            });
            header_proc(&ctx, &mut memory, hwnd, 0x000F, 0, 0);
            let surface = ctx.shared.borrow().gdi.surfaces[&hwnd].clone();
            surface
        };
        let at = |s: &crate::win32::gfx::Surface, x: i32, y: i32| s.get(x, y).unwrap() & 0xFF_FFFF;
        let s = paint_with(true, false);
        let (normal, hot) = (look::look(Class::Header, 1, 1).unwrap(), look::look(Class::Header, 1, 2).unwrap());
        assert_eq!(at(&s, 1, 2), normal.fill.unwrap(), "a normal item's face");
        assert_eq!(at(&s, 99, 2), normal.border.unwrap(), "its line on the right");
        assert_eq!(at(&s, 50, 23), normal.border.unwrap(), "and below");
        assert_eq!(at(&s, 101, 2), hot.fill.unwrap(), "the hot item");
        assert_eq!(at(&s, 290, 2), normal.fill.unwrap(), "the space after the items");
        for (themed, off) in [(false, false), (true, true)] {
            let s = paint_with(themed, off);
            assert_eq!(at(&s, 0, 2), crate::win32::gdi::sys_color(16), "themed {themed}, off {off}: the classic outline");
            assert_eq!(at(&s, 101, 2), crate::win32::gdi::sys_color(15), "no hot face");
        }
    }
}
