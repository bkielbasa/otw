//! COMCTL32's month calendar (SysMonthCal32, #626): one month or a grid
//! of them, each a title (its month and year, the arrows that move the
//! months on the first row's ends), the days' short names and six weeks
//! of days, the previous and next months' days in grey; under the grid
//! the "Today:" link. A click picks a day (MCN_SELCHANGE, MCN_SELECT), a
//! range with MCS_MULTISELECT (up to MCM_SETMAXSELCOUNT days); the keys
//! move the selection. MCS_DAYSTATE asks the parent which days are bold
//! (MCN_GETDAYSTATE). It is also the date picker's drop-down
//! (`datetime`), a popup that tells the picker.
//!
//! comctl32 6's other views (#633): a click on the title zooms out to the
//! year's twelve months, a decade's years and a century's decades (each
//! with the one before and after, in grey), a click on one of them back
//! in (MCN_VIEWCHANGE each time); MCM_SETCURRENTVIEW changes it too, and
//! MCM_GETCALENDARGRIDINFO says where each part is and what it shows.
//!
//! Laid out as comctl32 6 lays it out: seven columns as wide as two
//! digits and a margin, ten rows as high as the font (the title two, the
//! days' names one, the days six, "Today:" one), as Wine's tests find on
//! Windows (monthcal.c test_hittest_v6). What they tell of the messages
//! (MCM_SETCURSEL, MCM_SETTODAY, MCM_SETFIRSTDAYOFWEEK,
//! MCM_SETMAXSELCOUNT, MCM_SETSELRANGE, MCM_GETMONTHRANGE,
//! MCM_SETDAYSTATE, MCM_SETMONTHDELTA, the notifications a click sends)
//! is followed here.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    clock::calendar::Date,
    comctl32::{units, ListFont, ListText},
    gdi::sys_color,
    gfx::Rect,
    user,
    x64::{Layout, View, F},
    ApiContext, GuestMemory, GuestMemoryAt,
};

/// A SYSTEMTIME's eight words: year, month, day of the week (0 Sunday),
/// day, hour, minute, second, milliseconds.
pub type St = [u16; 8];

pub const MCM_GETCURSEL: u32 = 0x1001;
pub const MCM_SETCURSEL: u32 = 0x1002;
pub const MCM_GETMAXSELCOUNT: u32 = 0x1003;
pub const MCM_SETMAXSELCOUNT: u32 = 0x1004;
pub const MCM_GETSELRANGE: u32 = 0x1005;
pub const MCM_SETSELRANGE: u32 = 0x1006;
pub const MCM_GETMONTHRANGE: u32 = 0x1007;
pub const MCM_SETDAYSTATE: u32 = 0x1008;
pub const MCM_GETMINREQRECT: u32 = 0x1009;
pub const MCM_SETCOLOR: u32 = 0x100A;
pub const MCM_GETCOLOR: u32 = 0x100B;
pub const MCM_SETTODAY: u32 = 0x100C;
pub const MCM_GETTODAY: u32 = 0x100D;
pub const MCM_HITTEST: u32 = 0x100E;
pub const MCM_SETFIRSTDAYOFWEEK: u32 = 0x100F;
pub const MCM_GETFIRSTDAYOFWEEK: u32 = 0x1010;
pub const MCM_GETRANGE: u32 = 0x1011;
pub const MCM_SETRANGE: u32 = 0x1012;
pub const MCM_GETMONTHDELTA: u32 = 0x1013;
pub const MCM_SETMONTHDELTA: u32 = 0x1014;
pub const MCM_GETMAXTODAYWIDTH: u32 = 0x1015;
pub const MCM_GETCURRENTVIEW: u32 = 0x1016;
pub const MCM_GETCALENDARCOUNT: u32 = 0x1017;
pub const MCM_GETCALENDARGRIDINFO: u32 = 0x1018;
pub const MCM_GETCALID: u32 = 0x101B;
pub const MCM_SETCALID: u32 = 0x101C;
pub const MCM_SIZERECTTOMIN: u32 = 0x101D;
pub const MCM_SETCALENDARBORDER: u32 = 0x101E;
pub const MCM_GETCALENDARBORDER: u32 = 0x101F;
pub const MCM_SETCURRENTVIEW: u32 = 0x1020;
const CCM_SETUNICODEFORMAT: u32 = 0x2005;
const CCM_GETUNICODEFORMAT: u32 = 0x2006;

pub const MCN_VIEWCHANGE: u32 = -750i32 as u32;
pub const MCN_SELCHANGE: u32 = -749i32 as u32;
pub const MCN_GETDAYSTATE: u32 = -747i32 as u32;
pub const MCN_SELECT: u32 = -746i32 as u32;

pub const MCS_DAYSTATE: u32 = 0x1;
pub const MCS_MULTISELECT: u32 = 0x2;
pub const MCS_WEEKNUMBERS: u32 = 0x4;
pub const MCS_NOTODAYCIRCLE: u32 = 0x8;
pub const MCS_NOTODAY: u32 = 0x10;
pub const MCS_NOTRAILINGDATES: u32 = 0x40;
pub const MCS_SHORTDAYSOFWEEK: u32 = 0x80;
pub const MCS_NOSELCHANGEONNAV: u32 = 0x100;

pub const MCSC_BACKGROUND: u32 = 0;
pub const MCSC_TEXT: u32 = 1;
pub const MCSC_TITLEBK: u32 = 2;
pub const MCSC_TITLETEXT: u32 = 3;
pub const MCSC_MONTHBK: u32 = 4;
pub const MCSC_TRAILINGTEXT: u32 = 5;

pub const MCHT_NOWHERE: u32 = 0;
pub const MCHT_TITLE: u32 = 0x0001_0000;
pub const MCHT_CALENDAR: u32 = 0x0002_0000;
pub const MCHT_TODAYLINK: u32 = 0x0003_0000;
pub const MCHT_NEXT: u32 = 0x0100_0000;
pub const MCHT_PREV: u32 = 0x0200_0000;
pub const MCHT_TITLEMONTH: u32 = MCHT_TITLE | 1;
pub const MCHT_TITLEYEAR: u32 = MCHT_TITLE | 2;
pub const MCHT_TITLEBTNNEXT: u32 = MCHT_TITLE | MCHT_NEXT | 3;
pub const MCHT_TITLEBTNPREV: u32 = MCHT_TITLE | MCHT_PREV | 3;
pub const MCHT_CALENDARDATE: u32 = MCHT_CALENDAR | 1;
pub const MCHT_CALENDARDATENEXT: u32 = MCHT_CALENDARDATE | MCHT_NEXT;
pub const MCHT_CALENDARDATEPREV: u32 = MCHT_CALENDARDATE | MCHT_PREV;
pub const MCHT_CALENDARDAY: u32 = MCHT_CALENDAR | 2;
pub const MCHT_CALENDARWEEKNUM: u32 = MCHT_CALENDAR | 3;

pub const GDTR_MIN: u32 = 1;
pub const GDTR_MAX: u32 = 2;
pub const GMR_VISIBLE: u32 = 0;
pub const GMR_DAYSTATE: u32 = 1;
pub const MCMV_MONTH: u32 = 0;
pub const MCMV_YEAR: u32 = 1;
pub const MCMV_DECADE: u32 = 2;
pub const MCMV_CENTURY: u32 = 3;

pub const MCGIP_CALENDARCONTROL: u32 = 0;
pub const MCGIP_NEXT: u32 = 1;
pub const MCGIP_PREV: u32 = 2;
pub const MCGIP_FOOTER: u32 = 3;
pub const MCGIP_CALENDAR: u32 = 4;
pub const MCGIP_CALENDARHEADER: u32 = 5;
pub const MCGIP_CALENDARBODY: u32 = 6;
pub const MCGIP_CALENDARROW: u32 = 7;
pub const MCGIP_CALENDARCELL: u32 = 8;
pub const MCGIF_DATE: u32 = 1;
pub const MCGIF_RECT: u32 = 2;
pub const MCGIF_NAME: u32 = 4;

const WM_NOTIFY: u32 = 0x004E;
/// The space between the calendars of a grid (Wine's).
const PADDING: i32 = 6;

/// NMSELCHANGE (and NMSELECT): NMHDR, stSelStart, stSelEnd.
pub const NMSELCHANGE: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::Bytes(16), F::Bytes(16)]);
/// NMDAYSTATE: NMHDR, stStart, cDayState, prgDayState.
pub const NMDAYSTATE: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::Bytes(16), F::D, F::P]);
/// MCHITTESTINFO: cbSize, pt, uHit, st, and from Vista rc, iOffset, iRow,
/// iCol (no pointers: one layout).
pub const MCHITTESTINFO: Layout = Layout::new(&[F::D, F::A(2), F::D, F::Bytes(16), F::A(4), F::D, F::D, F::D]);
/// NMVIEWCHANGE: NMHDR, dwOldView, dwNewView.
pub const NMVIEWCHANGE: Layout = Layout::new(&[F::P, F::P, F::D, F::AlignP, F::D, F::D]);
/// MCGRIDINFO: cbSize, dwPart, dwFlags, iCalendar, iRow, iCol,
/// bSelected, stStart, stEnd, rc, pszName, cchName.
pub const MCGRIDINFO: Layout = Layout::new(&[F::D, F::D, F::D, F::D, F::D, F::D, F::D, F::Bytes(16), F::Bytes(16), F::A(4), F::P, F::P]);
/// MCHITTESTINFO_V1_SIZE: up to its `st`.
pub const MCHITTESTINFO_V1_SIZE: u32 = 32;

/// Read a SYSTEMTIME.
pub fn read_st(memory: &mut dyn GuestMemory, va: u32) -> Option<St> {
    read_st_at(memory, u64::from(va))
}

/// Write a SYSTEMTIME.
pub fn write_st(memory: &mut dyn GuestMemory, va: u32, st: &St) {
    write_st_at(memory, u64::from(va), st);
}

/// [`read_st`] at a whole address: a 64-bit program's may be above 4 GiB
/// (#2028).
pub fn read_st_at(memory: &mut dyn GuestMemory, va: u64) -> Option<St> {
    let bytes = memory.read_bytes_at(va, 16)?;
    let mut st = [0u16; 8];
    for (i, word) in st.iter_mut().enumerate() {
        *word = u16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]);
    }
    Some(st)
}

/// [`write_st`] at a whole address (#2028).
pub fn write_st_at(memory: &mut dyn GuestMemory, va: u64, st: &St) {
    let bytes: Vec<u8> = st.iter().flat_map(|w| w.to_le_bytes()).collect();
    let _ = memory.write_bytes_at(va, &bytes);
}

/// The calendar date of a SYSTEMTIME, if it is a day there is.
pub fn date_of(st: &St) -> Option<Date> {
    Date::new(i64::from(st[0]), i64::from(st[1]), i64::from(st[3]))
}

/// `st` with its date set to `date`, its day of the week counted.
pub fn with_date(st: &St, date: Date) -> St {
    let mut out = *st;
    out[0] = date.year as u16;
    out[1] = date.month as u16;
    out[3] = date.day as u16;
    out[2] = u16::from(date.weekday());
    out
}

/// A date (day of the week counted) at midnight.
pub fn st_of(date: Date) -> St {
    with_date(&[0; 8], date)
}

/// Whether a SYSTEMTIME's time of day is one there is.
pub fn valid_time(st: &St) -> bool {
    st[4] < 24 && st[5] < 60 && st[6] < 60 && st[7] < 1000
}

/// The order of two SYSTEMTIMEs, their date and time (not the day of the
/// week).
pub fn compare(a: &St, b: &St) -> core::cmp::Ordering {
    let key = |s: &St| [s[0], s[1], s[3], s[4], s[5], s[6], s[7]];
    key(a).cmp(&key(b))
}

/// The order of two SYSTEMTIMEs' dates alone.
fn compare_dates(a: &St, b: &St) -> core::cmp::Ordering {
    [a[0], a[1], a[3]].cmp(&[b[0], b[1], b[3]])
}

/// Today, on the computer's clock (local time).
pub fn local_today() -> St {
    let now = crate::win32::clock::local_now();
    [now.year, now.month, now.weekday, now.day, now.hour, now.minute, now.second, now.millis]
}

/// A locale value: the user's own (their region settings), else en-US's.
pub fn locale(ctx: &ApiContext, lctype: u32) -> String {
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    crate::win32::clock::format::user_locale_value(&hkcu, lctype).or_else(|| crate::win32::modern::locale_value(lctype)).unwrap_or_default()
}

/// The first day of the week as the locale numbers it (0 Monday to 6
/// Sunday, LOCALE_IFIRSTDAYOFWEEK).
fn locale_first_day(ctx: &ApiContext) -> u32 {
    locale(ctx, 0x100C).trim().parse::<u32>().ok().filter(|&d| d < 7).unwrap_or(6)
}

/// The colours a calendar starts with (Wine's, Windows' system colours).
pub fn default_colours() -> [u32; 6] {
    let c = |index: u32| crate::win32::gfx::rgb_to_colorref(sys_color(index));
    // Background, text, title background, title text, month background,
    // trailing text.
    [c(5), c(8), c(2), c(5), c(5), c(17)]
}

/// What the left button is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    /// On a day: the selection runs from `anchor` to the day under it.
    Day { anchor: Date },
    /// On the "Today:" link.
    Today,
}

/// A month calendar's state.
#[derive(Clone, Debug)]
pub struct MonthCal {
    /// The selection's first and last days (the same without
    /// MCS_MULTISELECT); their time of day is MCM_SETCURSEL's.
    pub sel: (St, St),
    /// MCM_SETMAXSELCOUNT's (with MCS_MULTISELECT).
    pub max_sel: u32,
    /// MCM_SETTODAY's, as given; else the clock's.
    pub today: Option<St>,
    /// The first month shown (top left): year and month.
    pub first: (i64, i64),
    /// MCM_SETRANGE's limits.
    pub range: [Option<St>; 2],
    /// MCM_SETMONTHDELTA's (0: as many as are shown).
    pub delta: i32,
    pub colours: [u32; 6],
    /// MCM_SETFIRSTDAYOFWEEK's (0 Monday to 6 Sunday), else the locale's.
    pub first_day: Option<u32>,
    /// Bold days by month shown (MCN_GETDAYSTATE, MCM_SETDAYSTATE): the
    /// month before the first, those shown, the one after.
    pub day_states: Vec<u32>,
    /// The months day states were asked for (first month, count).
    asked: Option<((i64, i64), usize)>,
    /// The styles fixed at creation (MCS_DAYSTATE, MCS_MULTISELECT).
    pub fixed: u32,
    /// Where notifications go: the creator's (CREATESTRUCT's
    /// hwndParent), a date picker's for its drop-down.
    pub notify: u32,
    /// Shown by a date picker: a click outside closes it.
    pub drop_down: bool,
    pub border: i32,
    pub unicode: Option<bool>,
    /// MCMV_MONTH, MCMV_YEAR, MCMV_DECADE or MCMV_CENTURY (#633).
    pub view: u32,
    /// The cell the keyboard moved to in the year, decade or century
    /// view (a day in it; #643); none: the selection's.
    pub focus: Option<Date>,
    press: Option<Press>,
}

impl Default for MonthCal {
    fn default() -> Self {
        let today = local_today();
        let day = with_date(&today, date_of(&today).unwrap_or_default());
        Self {
            sel: (day, day),
            max_sel: 7,
            today: None,
            first: (i64::from(day[0]), i64::from(day[1])),
            range: [None, None],
            delta: 0,
            colours: default_colours(),
            first_day: None,
            day_states: Vec::new(),
            asked: None,
            fixed: 0,
            notify: 0,
            drop_down: false,
            border: 4,
            unicode: None,
            view: MCMV_MONTH,
            focus: None,
            press: None,
        }
    }
}

/// The first and last day a calendar can show (Windows' limits).
const MIN: Date = Date { year: 1601, month: 1, day: 1 };
const MAX: Date = Date { year: 9999, month: 12, day: 31 };

impl MonthCal {
    fn multi(&self) -> bool {
        self.fixed & MCS_MULTISELECT != 0
    }

    /// Whether a date is within MCM_SETRANGE's limits.
    pub fn in_range(&self, date: Date) -> bool {
        let st = st_of(date);
        let after_min = self.range[0].is_none_or(|min| compare_dates(&st, &min).is_ge());
        let before_max = self.range[1].is_none_or(|max| compare_dates(&st, &max).is_le());
        after_min && before_max && (MIN..=MAX).contains(&date)
    }

    /// The date kept within the limits.
    fn clamp(&self, date: Date) -> Date {
        let mut date = date.clamp(MIN, MAX);
        if let Some(min) = self.range[0].and_then(|m| date_of(&m)) {
            date = date.max(min);
        }
        if let Some(max) = self.range[1].and_then(|m| date_of(&m)) {
            date = date.min(max);
        }
        date
    }

    /// The selection's first day.
    pub fn cursel(&self) -> Date {
        date_of(&self.sel.0).unwrap_or_default()
    }

    /// The day weeks start on, 0 Sunday.
    fn week_start(&self, ctx: &ApiContext) -> u8 {
        ((self.first_day.unwrap_or_else(|| locale_first_day(ctx)) + 1) % 7) as u8
    }

    /// Month `index` shown (0 the first): year and month.
    fn month(&self, index: i64) -> (i64, i64) {
        let at = self.first.0 * 12 + self.first.1 - 1 + index;
        (at.div_euclid(12), at.rem_euclid(12) + 1)
    }

    /// The first day of month `index`'s grid of six weeks: the 1st's
    /// week's first day, a whole week earlier when the 1st starts one (as
    /// Windows shows it).
    fn grid_start(&self, index: i64, week_start: u8) -> Date {
        let (year, month) = self.month(index);
        let first = Date { year, month, day: 1 };
        let offset = (i64::from(first.weekday()) - i64::from(week_start)).rem_euclid(7);
        first.add_days(-if offset == 0 { 7 } else { offset })
    }

    /// The years calendar `index` shows in the year, decade or century
    /// view: its first and how many.
    pub fn period(&self, index: i64) -> (i64, i64) {
        let year = self.first.0;
        match self.view {
            MCMV_DECADE => (year.div_euclid(10) * 10 + 10 * index, 10),
            MCMV_CENTURY => (year.div_euclid(100) * 100 + 100 * index, 100),
            _ => (year + index, 1),
        }
    }

    /// What cell `k` (0 to 11, four across, three down) of calendar
    /// `index` is in a view other than the month's: its first and last
    /// day, whether it is outside the calendar's period (a decade's year
    /// before and after, a century's decade), and its label.
    pub fn view_cell(&self, ctx: &ApiContext, index: i64, k: i64) -> (Date, Date, bool, String) {
        let (start, _) = self.period(index);
        let clamp = |d: Date| d.clamp(MIN, MAX);
        match self.view {
            MCMV_DECADE => {
                let year = start - 1 + k;
                (clamp(Date { year, month: 1, day: 1 }), clamp(Date { year, month: 12, day: 31 }), k == 0 || k == 11, format!("{year}"))
            }
            MCMV_CENTURY => {
                let decade = start - 10 + 10 * k;
                (clamp(Date { year: decade, month: 1, day: 1 }), clamp(Date { year: decade + 9, month: 12, day: 31 }), k == 0 || k == 11, format!("{decade}-{}", decade + 9))
            }
            _ => {
                let first = Date { year: start, month: k + 1, day: 1 };
                // LOCALE_SABBREVMONTHNAME1..12.
                (clamp(first), clamp(first.last_of_month()), false, locale(ctx, 0x44 + k as u32))
            }
        }
    }

    /// Calendar `index`'s title: "December 2026", "2026", "2020-2029",
    /// "2000-2099".
    pub fn title_text(&self, index: i64) -> String {
        let (start, span) = self.period(index);
        match self.view {
            MCMV_YEAR => format!("{start}"),
            MCMV_DECADE | MCMV_CENTURY => format!("{start}-{}", start + span - 1),
            _ => {
                let (year, month) = self.month(index);
                format!("{} {year}", crate::win32::clock::format::month_name(month))
            }
        }
    }

    /// Calendar `index`'s first and last day.
    pub fn calendar_range(&self, index: i64) -> (Date, Date) {
        if self.view == MCMV_MONTH {
            let (year, month) = self.month(index);
            let first = Date { year, month, day: 1 };
            return (first, first.last_of_month());
        }
        let (start, span) = self.period(index);
        (Date { year: start, month: 1, day: 1 }.clamp(MIN, MAX), Date { year: start + span - 1, month: 12, day: 31 }.clamp(MIN, MAX))
    }

    /// The years a cell of the view spans: a month's year 1 (its unit a
    /// month), a decade view's year 1, a century view's decade 10.
    fn cell_years(&self) -> i64 {
        if self.view == MCMV_CENTURY {
            10
        } else {
            1
        }
    }

    /// The years a calendar of the view spans.
    fn period_years(&self) -> i64 {
        match self.view {
            MCMV_DECADE => 10,
            MCMV_CENTURY => 100,
            _ => 1,
        }
    }

    /// The first day of the cell `date` is in, in the year, decade or
    /// century view.
    fn cell_start(&self, date: Date) -> Date {
        match self.view {
            MCMV_YEAR => Date { day: 1, ..date },
            MCMV_CENTURY => Date { year: date.year.div_euclid(10) * 10, month: 1, day: 1 },
            _ => Date { year: date.year, month: 1, day: 1 },
        }
    }

    /// The cell the keyboard is on (#643): the one it moved to, else the
    /// selection's when one of the `count` calendars shows it, else the
    /// first calendar's first.
    pub fn view_focus(&self, count: i64) -> Date {
        if let Some(focus) = self.focus {
            return self.cell_start(focus);
        }
        let (first, _) = self.period(0);
        let (last, span) = self.period(count - 1);
        let sel = self.cursel();
        if (first..last + span).contains(&sel.year) {
            self.cell_start(sel)
        } else {
            Date { year: first, month: 1, day: 1 }
        }
    }

    /// The cell `cells` on from `date`'s (a month, a year or a decade
    /// each) in the year, decade or century view.
    fn move_cells(&self, date: Date, cells: i64) -> Date {
        let date = self.cell_start(date);
        if self.view == MCMV_YEAR {
            date.add_months(cells)
        } else {
            Date { year: date.year + cells * self.cell_years(), ..date }
        }
    }

    /// Show the year, decade or century `date` is in (the calendars
    /// moved by whole periods, as little as it takes).
    fn show_period(&mut self, date: Date, count: i64) {
        let span = self.period_years();
        let start = date.year.div_euclid(span) * span;
        let (first, _) = self.period(0);
        let (last, _) = self.period(count - 1);
        if start < first {
            self.first.0 = start;
        } else if start > last {
            self.first.0 = start - span * (count - 1);
        }
    }

    /// Show the month of `date` (if it is not shown), the first moved as
    /// little as it takes.
    fn show(&mut self, date: Date, count: i64) {
        let index = (date.year * 12 + date.month - 1) - (self.first.0 * 12 + self.first.1 - 1);
        if index < 0 {
            self.first = (date.year, date.month);
        } else if index >= count {
            let at = date.year * 12 + date.month - 1 - (count - 1);
            self.first = (at.div_euclid(12), at.rem_euclid(12) + 1);
        }
    }
}

pub fn with_cal<R>(ctx: &ApiContext, hwnd: u32, f: impl FnOnce(&mut MonthCal) -> R) -> R {
    let mut shared = ctx.shared.borrow_mut();
    f(shared.gui.ext.get_mut::<crate::win32::comctl32::Controls>().month_cals.entry(hwnd).or_default())
}

pub fn is_month_cal(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.ext.find::<crate::win32::comctl32::Controls>().is_some_and(|c| c.month_cals.contains_key(&hwnd))
}

fn style_of(ctx: &ApiContext, hwnd: u32) -> u32 {
    ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.style)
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

fn invalidate(ctx: &ApiContext, hwnd: u32) {
    let mut shared = ctx.shared.borrow_mut();
    user::invalidate(&mut shared.gui, hwnd, None, true, false);
    shared.gui.mark_dirty();
}

/// How a calendar is laid out in its font: a day's cell, one month's
/// size (title, days' names, six weeks), the "Today:" row's height, the
/// grid of months that fits the client and where it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub cell: (i32, i32),
    /// The week numbers' column (MCS_WEEKNUMBERS), else 0.
    pub weeks: i32,
    /// One month: (7 cells and the week numbers) x 9 rows.
    pub month: (i32, i32),
    /// "Today:"'s row (none with MCS_NOTODAY).
    pub today: i32,
    /// Months across and down.
    pub dims: (i32, i32),
    /// The grid's top left.
    pub origin: (i32, i32),
}

impl Geometry {
    /// For a font measuring "00" `digits` wide, its widest short day
    /// name `names`, `row` high, in `style`, a client `size` big.
    pub fn new(digits: i32, names: i32, row: i32, style: u32, size: (i32, i32)) -> Self {
        let cell = ((2 * digits + 4).max(names + 6), row);
        let weeks = if style & MCS_WEEKNUMBERS != 0 { cell.0 } else { 0 };
        let month = (7 * cell.0 + weeks, 9 * row);
        let today = if style & MCS_NOTODAY != 0 { 0 } else { row };
        let across = ((size.0 + PADDING) / (month.0 + PADDING)).max(1);
        let down = ((size.1 - today + PADDING) / (month.1 + PADDING)).max(1);
        // Twelve months at most.
        let (across, down) = (across.min(12), down.min((12 / across).max(1)));
        let width = across * month.0 + (across - 1) * PADDING;
        let height = down * month.1 + (down - 1) * PADDING + today;
        let origin = (((size.0 - width) / 2).max(0), ((size.1 - height) / 2).max(0));
        Self { cell, weeks, month, today, dims: (across, down), origin }
    }

    pub fn count(&self) -> i64 {
        i64::from(self.dims.0 * self.dims.1)
    }

    /// Month `index`'s rectangle (title to its last week).
    pub fn month_rect(&self, index: i64) -> Rect {
        let index = index as i32;
        let (col, row) = (index % self.dims.0, index / self.dims.0);
        Rect::sized(self.origin.0 + col * (self.month.0 + PADDING), self.origin.1 + row * (self.month.1 + PADDING), self.month.0, self.month.1)
    }

    /// Month `index`'s title row.
    pub fn title(&self, index: i64) -> Rect {
        let m = self.month_rect(index);
        Rect::new(m.left, m.top, m.right, m.top + 2 * self.cell.1)
    }

    /// The arrow that shows earlier months (the first month's title's
    /// left), and later ones (the first row's last month's right).
    pub fn prev_button(&self) -> Rect {
        let t = self.title(0);
        let side = 2 * self.cell.1 - 8;
        Rect::sized(t.left + 4, t.top + 4, side, side)
    }

    pub fn next_button(&self) -> Rect {
        let t = self.title(i64::from(self.dims.0 - 1));
        let side = 2 * self.cell.1 - 8;
        Rect::sized(t.right - 4 - side, t.top + 4, side, side)
    }

    /// Day cell (row, col) of month `index`.
    pub fn day_cell(&self, index: i64, row: i32, col: i32) -> Rect {
        let m = self.month_rect(index);
        Rect::sized(m.left + self.weeks + col * self.cell.0, m.top + (3 + row) * self.cell.1, self.cell.0, self.cell.1)
    }

    /// Month `index`'s body: under its title, the days' names and weeks
    /// (or another view's cells).
    pub fn body(&self, index: i64) -> Rect {
        let m = self.month_rect(index);
        Rect::new(m.left, m.top + 2 * self.cell.1, m.right, m.bottom)
    }

    /// Cell `k` (0 to 11: four across, three down) of calendar `index`
    /// in the year, decade or century view.
    pub fn view_cell(&self, index: i64, k: i64) -> Rect {
        let b = self.body(index);
        let (w, h) = (b.width() / 4, b.height() / 3);
        let k = k as i32;
        Rect::sized(b.left + (k % 4) * w, b.top + (k / 4) * h, w, h)
    }

    /// The "Today:" row, under the grid's bottom left month.
    pub fn today_rect(&self) -> Option<Rect> {
        (self.today > 0).then(|| {
            let m = self.month_rect(i64::from((self.dims.1 - 1) * self.dims.0));
            Rect::new(m.left, m.bottom, m.right, m.bottom + self.today)
        })
    }

    /// The least a window shows one month in: its client, and a border
    /// (WS_BORDER) around.
    pub fn min_size(&self, border: bool) -> (i32, i32) {
        let b = if border { 2 } else { 0 };
        (self.month.0 + b, self.month.1 + self.today + b)
    }
}

/// The calendar's geometry in its font and style, for a client `size`.
pub fn geometry(ctx: &ApiContext, hwnd: u32, size: Option<(i32, i32)>) -> Geometry {
    let font = ListFont::of(ctx, hwnd);
    let names = (0..7).map(|d| font.width(&units(&day_name(ctx, d)))).max().unwrap_or(0);
    Geometry::new(font.width(&units("00")), names, font.text_height(), style_of(ctx, hwnd), size.unwrap_or_else(|| client_size(ctx, hwnd)))
}

/// The short name of a day (0 Sunday) a calendar shows over its column:
/// LOCALE_SSHORTESTDAYNAME ("Su").
fn day_name(ctx: &ApiContext, weekday: u8) -> String {
    // The locale numbers them from Monday.
    locale(ctx, 0x60 + (u32::from(weekday) + 6) % 7)
}

/// The "Today:" text: the word and today's short date.
fn today_text(ctx: &ApiContext, today: &St) -> Vec<u16> {
    let date = crate::win32::datetime::format_fields(ctx, &crate::win32::datetime::parse_format(&locale(ctx, 0x1F)), today);
    units(&format!("Today: {date}"))
}

/// Today as the calendar has it.
fn today_of(ctx: &ApiContext, hwnd: u32) -> St {
    with_cal(ctx, hwnd, |c| c.today).unwrap_or_else(local_today)
}

/// What is at (x, y): an MCHT_ code, the date there (if any), the month
/// it is in (its index), the day's row and column, and the part's
/// rectangle.
pub struct Hit {
    pub code: u32,
    pub date: Option<Date>,
    pub month: i64,
    pub row: i32,
    pub col: i32,
    pub rect: Rect,
}

/// Which part of a title's text ("May 2020", from `left`: the month's
/// name `month` wide, a space, the year `year` wide) is at client x:
/// the month's name (true), the year (false) or neither.
///
/// The text reads left to right on the screen in a mirrored
/// (WS_EX_LAYOUTRTL) calendar too, at the same place, so in its client
/// coordinates, which run from the right, the year comes first.
/// Windows Server 2022 and 2025 (the MIRROR guest's run 50469810356,
/// #845), a calendar 176 wide showing May 2020, MCM_HITTEST along its
/// title: unmirrored the month at 60..83 and the year at 87..115;
/// mirrored the year at 60..88 and the month at 92..115. The arrows
/// keep their client places (earlier months at 5..27, the screen's
/// right there).
fn title_part(left: i32, month: i32, space: i32, year: i32, mirrored: bool, x: i32) -> Option<bool> {
    let (first, second) = if mirrored { (year, month) } else { (month, year) };
    if (left..left + first).contains(&x) {
        Some(!mirrored)
    } else if (left + first + space..left + first + space + second).contains(&x) {
        Some(mirrored)
    } else {
        None
    }
}

pub fn hit_test(ctx: &ApiContext, hwnd: u32, x: i32, y: i32) -> Hit {
    let g = geometry(ctx, hwnd, None);
    let style = style_of(ctx, hwnd);
    let cal = with_cal(ctx, hwnd, |c| c.clone());
    let week_start = cal.week_start(ctx);
    let nowhere = Hit { code: MCHT_NOWHERE, date: None, month: -1, row: -1, col: -1, rect: Rect::new(0, 0, 0, 0) };
    if g.today_rect().is_some_and(|r| r.contains(x, y)) {
        return Hit { code: MCHT_TODAYLINK, date: date_of(&today_of(ctx, hwnd)), rect: g.today_rect().unwrap(), ..nowhere };
    }
    for index in 0..g.count() {
        let m = g.month_rect(index);
        if !m.contains(x, y) {
            continue;
        }
        let title = g.title(index);
        if title.contains(x, y) {
            let code = if index == 0 && g.prev_button().contains(x, y) {
                MCHT_TITLEBTNPREV
            } else if index == i64::from(g.dims.0 - 1) && g.next_button().contains(x, y) {
                MCHT_TITLEBTNNEXT
            } else if cal.view != MCMV_MONTH {
                MCHT_TITLE
            } else {
                // The month's name, then its year, in the title's middle.
                let font = ListFont::of(ctx, hwnd);
                let (year, month) = cal.month(index);
                let name = crate::win32::clock::format::month_name(month);
                let (nw, yw, space) = (font.width(&units(&name)), font.width(&units(&format!("{year}"))), font.width(&units(" ")));
                let left = title.left + (title.width() - nw - space - yw) / 2;
                let mirrored = ctx.shared.borrow().gui.window(hwnd).is_some_and(user::rtl::mirrored);
                match title_part(left, nw, space, yw, mirrored, x) {
                    Some(true) => MCHT_TITLEMONTH,
                    Some(false) => MCHT_TITLEYEAR,
                    None => MCHT_TITLE,
                }
            };
            return Hit { code, month: index, rect: title, ..nowhere };
        }
        // The year, decade and century views: twelve cells.
        if cal.view != MCMV_MONTH {
            let Some(k) = (0..12).find(|&k| g.view_cell(index, k).contains(x, y)) else {
                return Hit { code: MCHT_CALENDAR, month: index, ..nowhere };
            };
            let (first, _, outside, _) = cal.view_cell(ctx, index, k);
            let code = match (outside, k) {
                (true, 0) => MCHT_CALENDARDATEPREV,
                (true, _) => MCHT_CALENDARDATENEXT,
                _ => MCHT_CALENDARDATE,
            };
            return Hit { code, date: Some(first), month: index, row: (k / 4) as i32, col: (k % 4) as i32, rect: g.view_cell(index, k) };
        }
        let row_of = |y: i32| (y - m.top) / g.cell.1;
        let r = row_of(y);
        if r == 2 {
            let col = (x - m.left - g.weeks).div_euclid(g.cell.0);
            return Hit { code: if x < m.left + g.weeks { MCHT_CALENDARWEEKNUM } else { MCHT_CALENDARDAY }, month: index, col: col.clamp(0, 6), rect: Rect::new(m.left, m.top + 2 * g.cell.1, m.right, m.top + 3 * g.cell.1), ..nowhere };
        }
        let row = r - 3;
        if !(0..6).contains(&row) {
            return Hit { code: MCHT_CALENDAR, month: index, ..nowhere };
        }
        if x < m.left + g.weeks {
            return Hit { code: MCHT_CALENDARWEEKNUM, month: index, row, rect: Rect::sized(m.left, m.top + (3 + row) * g.cell.1, g.weeks, g.cell.1), ..nowhere };
        }
        let col = ((x - m.left - g.weeks) / g.cell.0).clamp(0, 6);
        let date = cal.grid_start(index, week_start).add_days(i64::from(row * 7 + col));
        let (year, month) = cal.month(index);
        let mut code = MCHT_CALENDARDATE;
        if (date.year, date.month) < (year, month) {
            code |= MCHT_PREV;
        } else if (date.year, date.month) > (year, month) {
            code |= MCHT_NEXT;
        }
        // The first and last months' other days are not shown with
        // MCS_NOTRAILINGDATES.
        let trailing = code != MCHT_CALENDARDATE;
        let hidden = trailing && (style & MCS_NOTRAILINGDATES != 0 || (index != 0 && code & MCHT_PREV != 0) || (index != g.count() - 1 && code & MCHT_NEXT != 0));
        if hidden {
            return Hit { code: MCHT_CALENDAR, month: index, row, col, ..nowhere };
        }
        return Hit { code, date: Some(date), month: index, row, col, rect: g.day_cell(index, row, col) };
    }
    nowhere
}

/// Send the notify window a notification with an NMHDR of `size` bytes
/// that `fill` fills after the header; its answer.
fn send_notify(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32, size: u32, fill: impl FnOnce(&mut dyn GuestMemory, u32)) -> u32 {
    let target = with_cal(ctx, hwnd, |c| c.notify);
    let (target, id) = match ctx.shared.borrow().gui.window(hwnd) {
        Some(w) => (if target != 0 { target } else { w.parent }, w.id),
        None => return 0,
    };
    if target == 0 || ctx.shared.borrow().gui.window(target).is_none() {
        return 0;
    }
    let block = user::scratch(ctx, size);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block, &vec![0u8; size as usize]);
    let view = View::new(memory, &crate::win32::x64::NMHDR, block);
    for (field, value) in [hwnd, id, code].into_iter().enumerate() {
        view.set(memory, field, value);
    }
    fill(memory, block);
    let result = user::send(ctx, memory, target, WM_NOTIFY, id, block);
    user::free_scratch(ctx, block);
    result
}

/// MCN_SELCHANGE or MCN_SELECT with the selection.
fn notify_selection(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, code: u32) {
    let sel = with_cal(ctx, hwnd, |c| c.sel);
    let size = NMSELCHANGE.size(memory.ptr_size() == 8);
    send_notify(ctx, memory, hwnd, code, size, |memory, block| {
        let view = View::new(memory, &NMSELCHANGE, block);
        // The days alone, as Windows gives them.
        let (start, end) = (date_of(&sel.0).map(st_of).unwrap_or(sel.0), date_of(&sel.1).map(st_of).unwrap_or(sel.1));
        write_st(memory, view.at(4), &start);
        write_st(memory, view.at(5), &end);
    });
}

/// Ask for the bold days of the months shown (MCS_DAYSTATE,
/// MCN_GETDAYSTATE) when they are not the ones last asked for.
fn ask_day_states(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    if with_cal(ctx, hwnd, |c| c.fixed & MCS_DAYSTATE == 0) {
        return;
    }
    let count = geometry(ctx, hwnd, None).count() as usize + 2;
    let (first, asked, start) = with_cal(ctx, hwnd, |c| {
        let (year, month) = c.month(-1);
        (c.first, c.asked, Date { year, month, day: 1 })
    });
    if asked == Some((first, count)) {
        return;
    }
    with_cal(ctx, hwnd, |c| {
        c.asked = Some((first, count));
        c.day_states = vec![0; count];
    });
    let x64 = memory.ptr_size() == 8;
    let size = NMDAYSTATE.size(x64);
    let states = user::scratch(ctx, 4 * count as u32);
    if states == 0 {
        return;
    }
    let _ = memory.write_bytes(states, &vec![0u8; 4 * count]);
    send_notify(ctx, memory, hwnd, MCN_GETDAYSTATE, size, |memory, block| {
        let view = View::new(memory, &NMDAYSTATE, block);
        write_st(memory, view.at(4), &st_of(start));
        view.set(memory, 5, count as u32);
        view.set(memory, 6, states);
    });
    let got: Vec<u32> = (0..count as u32).map(|i| memory.read_u32(states + 4 * i).unwrap_or(0)).collect();
    with_cal(ctx, hwnd, |c| c.day_states = got);
    user::free_scratch(ctx, states);
}

/// The months shown changed: asked for their bold days, redrawn.
fn months_changed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    ask_day_states(ctx, memory, hwnd);
    invalidate(ctx, hwnd);
}

/// Select `date` (from `anchor` with MCS_MULTISELECT, up to the most
/// days that may be): its month shown. Whether the selection changed.
fn select(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, anchor: Date, date: Date) -> bool {
    let count = geometry(ctx, hwnd, None).count();
    let (changed, moved) = with_cal(ctx, hwnd, |c| {
        let date = c.clamp(date);
        let anchor = if c.multi() { c.clamp(anchor) } else { date };
        // At most max_sel days from the anchor.
        let span = i64::from(c.max_sel.max(1)) - 1;
        let end = if date >= anchor { date.min(anchor.add_days(span)) } else { date.max(anchor.add_days(-span)) };
        let (lo, hi) = if end >= anchor { (anchor, end) } else { (end, anchor) };
        let old = c.sel;
        c.sel = (with_date(&c.sel.0, lo), with_date(&c.sel.1, hi));
        let first = c.first;
        c.show(end, count);
        (old != c.sel, first != c.first)
    });
    if moved {
        months_changed(ctx, memory, hwnd);
    } else {
        invalidate(ctx, hwnd);
    }
    changed
}

/// Show the months `delta` on (the arrows, PageUp and PageDown): the
/// selection moves with them unless MCS_NOSELCHANGEONNAV.
fn scroll(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, forward: bool) {
    let count = geometry(ctx, hwnd, None).count();
    let style = style_of(ctx, hwnd);
    let delta = with_cal(ctx, hwnd, |c| i64::from(if c.delta != 0 { c.delta } else { count as i32 }));
    let delta = if forward { delta } else { -delta };
    // The other views: as many years, decades or centuries as shown.
    let view = with_cal(ctx, hwnd, |c| c.view);
    if view != MCMV_MONTH {
        let span = match view {
            MCMV_DECADE => 10,
            MCMV_CENTURY => 100,
            _ => 1,
        };
        let step = if forward { count * span } else { -count * span };
        let moved = with_cal(ctx, hwnd, |c| {
            let year = c.first.0 + step;
            let (lo, hi) = (c.range[0].and_then(|s| date_of(&s)).unwrap_or(MIN), c.range[1].and_then(|s| date_of(&s)).unwrap_or(MAX));
            // Not wholly past the limits.
            let (start, _) = MonthCal { first: (year, c.first.1), view: c.view, ..MonthCal::default() }.period(0);
            let end = start + count * span - 1;
            if end < lo.year || start > hi.year {
                return false;
            }
            c.first.0 = year;
            true
        });
        if moved {
            invalidate(ctx, hwnd);
        }
        return;
    }
    let moved = with_cal(ctx, hwnd, |c| {
        let (year, month) = c.month(delta);
        let first_day = Date { year, month, day: 1 };
        let last = Date { year, month, day: 1 }.add_months(count - 1).last_of_month();
        // Not past the limits.
        if !c.in_range(first_day) && !c.in_range(last) && (first_day > c.clamp(first_day) || last < c.clamp(last)) {
            return false;
        }
        c.first = (year, month);
        true
    });
    if !moved {
        return;
    }
    if style & MCS_NOSELCHANGEONNAV == 0 && !with_cal(ctx, hwnd, |c| c.multi()) {
        let date = with_cal(ctx, hwnd, |c| c.clamp(c.cursel().add_months(delta)));
        if with_cal(ctx, hwnd, |c| {
            let old = c.sel;
            c.sel = (with_date(&c.sel.0, date), with_date(&c.sel.1, date));
            old != c.sel
        }) {
            notify_selection(ctx, memory, hwnd, MCN_SELCHANGE);
        }
    }
    months_changed(ctx, memory, hwnd);
}

/// Show `view` (MCMV_MONTH to MCMV_CENTURY) from `first` (the year and
/// month calendar 0 starts at): the parent told when it is another
/// (MCN_VIEWCHANGE).
fn set_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, view: u32, first: (i64, i64)) {
    let old = with_cal(ctx, hwnd, |c| {
        c.first = first;
        c.focus = None;
        core::mem::replace(&mut c.view, view)
    });
    if old != view {
        let size = NMVIEWCHANGE.size(memory.ptr_size() == 8);
        send_notify(ctx, memory, hwnd, MCN_VIEWCHANGE, size, |memory, block| {
            let v = View::new(memory, &NMVIEWCHANGE, block);
            v.set(memory, 4, old);
            v.set(memory, 5, view);
        });
    }
    months_changed(ctx, memory, hwnd);
}

/// A click on the title: a view out (the month's year, the year's
/// decade, the decade's century), from calendar `index`'s.
fn zoom_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, index: i64) {
    let (view, first) = with_cal(ctx, hwnd, |c| {
        let first = if c.view == MCMV_MONTH { c.month(index) } else { (c.period(index).0, c.first.1) };
        (c.view, first)
    });
    if view < MCMV_CENTURY {
        set_view(ctx, memory, hwnd, view + 1, first);
    }
}

/// A click on a cell of the year, decade or century view: a view in, at
/// the month, year or decade clicked.
fn zoom_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, date: Date) {
    let (view, month) = with_cal(ctx, hwnd, |c| (c.view, c.first.1));
    match view {
        MCMV_YEAR => {
            set_view(ctx, memory, hwnd, MCMV_MONTH, (date.year, date.month));
            // The months as the month view lays them, the one clicked first
            // unless that passes the limit.
            let count = geometry(ctx, hwnd, None).count();
            with_cal(ctx, hwnd, |c| c.show(date, count));
            months_changed(ctx, memory, hwnd);
        }
        MCMV_DECADE | MCMV_CENTURY => set_view(ctx, memory, hwnd, view - 1, (date.year, month)),
        _ => {}
    }
}

/// A click on a day (or "Today:"): selected, its month shown. Without
/// MCS_MULTISELECT the parent hears when the button is let go.
fn press_day(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, date: Date, today: bool) {
    let anchor = date;
    let changed = select(ctx, memory, hwnd, anchor, date);
    with_cal(ctx, hwnd, |c| c.press = Some(if today { Press::Today } else { Press::Day { anchor } }));
    if changed && with_cal(ctx, hwnd, |c| c.multi()) {
        notify_selection(ctx, memory, hwnd, MCN_SELCHANGE);
    }
}

/// The calendar's procedure.
pub fn month_cal_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    // A SYSTEMTIME, RECT, MCHITTESTINFO, MCGRIDINFO or array lParam
    // whole, as the program's SendMessage gives it: a 64-bit program's
    // may be above 4 GiB, its low half anything (#2028). OTW's own are
    // below.
    let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
    match msg {
        // WM_CREATE: the styles fixed from now on, notifications to the
        // creator (CREATESTRUCT's hwndParent), today selected.
        0x0001 => {
            let style = style_of(ctx, hwnd);
            let creator = if at != 0 { View::new_at(memory, &CREATESTRUCT, at).get32(memory, 3) } else { 0 };
            with_cal(ctx, hwnd, |c| {
                c.fixed = style & (MCS_DAYSTATE | MCS_MULTISELECT);
                if c.fixed & MCS_MULTISELECT == 0 {
                    c.max_sel = 1;
                }
                if c.notify == 0 {
                    c.notify = creator;
                }
            });
            ask_day_states(ctx, memory, hwnd);
            0
        }
        MCM_GETCURSEL => {
            if at == 0 || with_cal(ctx, hwnd, |c| c.multi()) {
                return 0;
            }
            let st = with_cal(ctx, hwnd, |c| c.sel.0);
            write_st_at(memory, at, &st);
            1
        }
        MCM_SETCURSEL => {
            let Some(st) = (at != 0).then(|| read_st_at(memory, at)).flatten() else { return 0 };
            if with_cal(ctx, hwnd, |c| c.multi()) {
                return 0;
            }
            // The date must be one there is (its time is not looked at);
            // the same as now is TRUE even past the limits (Wine's tests).
            let Some(date) = date_of(&st).filter(|d| (MIN..=MAX).contains(d)) else { return 0 };
            let same = with_cal(ctx, hwnd, |c| c.cursel() == date);
            if !same && !with_cal(ctx, hwnd, |c| c.in_range(date)) {
                return 0;
            }
            let count = geometry(ctx, hwnd, None).count();
            let moved = with_cal(ctx, hwnd, |c| {
                let day = with_date(&st, date);
                c.sel = (day, day);
                let first = c.first;
                c.show(date, count);
                first != c.first
            });
            if moved {
                months_changed(ctx, memory, hwnd);
            }
            invalidate(ctx, hwnd);
            1
        }
        MCM_GETMAXSELCOUNT => with_cal(ctx, hwnd, |c| c.max_sel),
        MCM_SETMAXSELCOUNT => {
            if wparam as i32 <= 0 {
                return 0;
            }
            with_cal(ctx, hwnd, |c| c.multi() && {
                c.max_sel = wparam;
                true
            }) as u32
        }
        MCM_GETSELRANGE => {
            if at == 0 || !with_cal(ctx, hwnd, |c| c.multi()) {
                return 0;
            }
            let (a, b) = with_cal(ctx, hwnd, |c| c.sel);
            write_st_at(memory, at, &a);
            write_st_at(memory, at + 16, &b);
            1
        }
        MCM_SETSELRANGE => {
            if at == 0 || !with_cal(ctx, hwnd, |c| c.multi()) {
                return 0;
            }
            let (Some(a), Some(b)) = (read_st_at(memory, at), read_st_at(memory, at + 16)) else { return 0 };
            let (Some(da), Some(db)) = (date_of(&a), date_of(&b)) else { return 0 };
            // Swapped when the first is later; no more days than may be.
            let ((lo, dlo), (hi, dhi)) = if da <= db { ((a, da), (b, db)) } else { ((b, db), (a, da)) };
            let count = geometry(ctx, hwnd, None).count();
            let ok = with_cal(ctx, hwnd, |c| {
                if dhi.days() - dlo.days() >= i64::from(c.max_sel) || !c.in_range(dlo) || !c.in_range(dhi) {
                    return None;
                }
                c.sel = (with_date(&lo, dlo), with_date(&hi, dhi));
                let first = c.first;
                c.show(dlo, count);
                Some(first != c.first)
            });
            match ok {
                Some(moved) => {
                    if moved {
                        months_changed(ctx, memory, hwnd);
                    }
                    invalidate(ctx, hwnd);
                    1
                }
                None => 0,
            }
        }
        MCM_GETMONTHRANGE => {
            let count = geometry(ctx, hwnd, None).count();
            let week_start = with_cal(ctx, hwnd, |c| c.clone()).week_start(ctx);
            let (first, last, n) = with_cal(ctx, hwnd, |c| {
                if wparam == GMR_DAYSTATE {
                    let first = c.grid_start(0, week_start);
                    let last = c.grid_start(count - 1, week_start).add_days(41);
                    (first, last, count + 2)
                } else {
                    let (y0, m0) = c.month(0);
                    let (y1, m1) = c.month(count - 1);
                    (Date { year: y0, month: m0, day: 1 }, Date { year: y1, month: m1, day: 1 }.last_of_month(), count)
                }
            });
            if at != 0 {
                write_st_at(memory, at, &st_of(first));
                write_st_at(memory, at + 16, &st_of(last));
            }
            n as u32
        }
        MCM_SETDAYSTATE => {
            let count = geometry(ctx, hwnd, None).count() as u32 + 2;
            if with_cal(ctx, hwnd, |c| c.fixed & MCS_DAYSTATE == 0) || wparam != count || at == 0 {
                return 0;
            }
            let states: Vec<u32> = (0..count).map(|i| memory.read_u32_at(at + 4 * u64::from(i)).unwrap_or(0)).collect();
            with_cal(ctx, hwnd, |c| c.day_states = states);
            invalidate(ctx, hwnd);
            1
        }
        MCM_GETMINREQRECT => {
            if at == 0 {
                return 0;
            }
            let g = geometry(ctx, hwnd, None);
            let (w, h) = g.min_size(style_of(ctx, hwnd) & 0x0080_0000 != 0);
            let _ = crate::win32::gdi::write_rect_at(memory, at, Rect::new(0, 0, w, h));
            1
        }
        MCM_SETCOLOR => {
            if wparam > MCSC_TRAILINGTEXT {
                return u32::MAX;
            }
            let old = with_cal(ctx, hwnd, |c| core::mem::replace(&mut c.colours[wparam as usize], lparam));
            invalidate(ctx, hwnd);
            old
        }
        MCM_GETCOLOR => {
            if wparam > MCSC_TRAILINGTEXT {
                return u32::MAX;
            }
            with_cal(ctx, hwnd, |c| c.colours[wparam as usize])
        }
        // MCM_SETTODAY: kept as given (no date is refused, Wine's tests);
        // NULL: the clock's again.
        MCM_SETTODAY => {
            let today = if at == 0 { None } else { read_st_at(memory, at) };
            with_cal(ctx, hwnd, |c| c.today = today);
            invalidate(ctx, hwnd);
            0
        }
        MCM_GETTODAY => {
            if at == 0 {
                return 0;
            }
            let today = today_of(ctx, hwnd);
            write_st_at(memory, at, &today);
            1
        }
        MCM_HITTEST => {
            if at == 0 {
                return u32::MAX;
            }
            let size = memory.read_u32_at(at).unwrap_or(0);
            if size < MCHITTESTINFO_V1_SIZE {
                return u32::MAX;
            }
            let view = View::new_at(memory, &MCHITTESTINFO, at);
            let (x, y) = (memory.read_u32_at(view.at_whole(1)).unwrap_or(0) as i32, memory.read_u32_at(view.at_whole(1) + 4).unwrap_or(0) as i32);
            let hit = hit_test(ctx, hwnd, x, y);
            view.set(memory, 2, hit.code);
            if let Some(date) = hit.date {
                write_st_at(memory, view.at_whole(3), &st_of(date));
            }
            // From Vista: the part's rectangle, the month, row and column.
            if size >= MCHITTESTINFO.size(false) && hit.code != MCHT_NOWHERE {
                let _ = crate::win32::gdi::write_rect_at(memory, view.at_whole(4), hit.rect);
                view.set(memory, 5, hit.month as u32);
                view.set(memory, 6, hit.row as u32);
                view.set(memory, 7, hit.col as u32);
            }
            hit.code
        }
        // MCM_SETFIRSTDAYOFWEEK(0, day: 0 Monday to 6 Sunday, -1 the
        // locale's): the old one (LOWORD) and whether it was set (HIWORD).
        MCM_SETFIRSTDAYOFWEEK => {
            let old = month_cal_proc(ctx, memory, hwnd, MCM_GETFIRSTDAYOFWEEK, 0, 0);
            let day = lparam as i32;
            with_cal(ctx, hwnd, |c| c.first_day = if day < 0 { None } else { Some((day as u32).min(6)) });
            months_changed(ctx, memory, hwnd);
            old
        }
        MCM_GETFIRSTDAYOFWEEK => match with_cal(ctx, hwnd, |c| c.first_day) {
            Some(day) => day | 1 << 16,
            None => locale_first_day(ctx),
        },
        MCM_GETRANGE => {
            let range = with_cal(ctx, hwnd, |c| c.range);
            let mut flags = 0;
            for (i, limit) in range.iter().enumerate() {
                if at != 0 {
                    write_st_at(memory, at + 16 * i as u64, &limit.unwrap_or([0; 8]));
                }
                if limit.is_some() {
                    flags |= 1 << i;
                }
            }
            flags
        }
        MCM_SETRANGE => set_range_at(ctx, memory, hwnd, wparam, at) as u32,
        MCM_GETMONTHDELTA => {
            let count = geometry(ctx, hwnd, None).count() as i32;
            with_cal(ctx, hwnd, |c| if c.delta != 0 { c.delta } else { count }) as u32
        }
        MCM_SETMONTHDELTA => with_cal(ctx, hwnd, |c| core::mem::replace(&mut c.delta, wparam as i32)) as u32,
        MCM_GETMAXTODAYWIDTH => {
            let font = ListFont::of(ctx, hwnd);
            let today = today_of(ctx, hwnd);
            let cell = geometry(ctx, hwnd, None).cell.0;
            (font.width(&today_text(ctx, &today)) + cell) as u32
        }
        // The views (#633): the month view shows the selection's month
        // again; MCN_VIEWCHANGE when it is another.
        MCM_GETCURRENTVIEW => with_cal(ctx, hwnd, |c| c.view),
        MCM_SETCURRENTVIEW => {
            if lparam > MCMV_CENTURY {
                return 0;
            }
            let first = with_cal(ctx, hwnd, |c| c.first);
            set_view(ctx, memory, hwnd, lparam, first);
            if lparam == MCMV_MONTH {
                let count = geometry(ctx, hwnd, None).count();
                with_cal(ctx, hwnd, |c| {
                    let cur = c.cursel();
                    c.show(cur, count);
                });
                months_changed(ctx, memory, hwnd);
            }
            1
        }
        MCM_GETCALENDARCOUNT => geometry(ctx, hwnd, None).count() as u32,
        // The Gregorian calendar alone.
        MCM_GETCALID => 1,
        MCM_SETCALID => 0,
        MCM_GETCALENDARGRIDINFO => grid_info(ctx, memory, hwnd, at) as u32,
        // MCM_SIZERECTTOMIN: the rectangle made as small as whole months
        // fill.
        MCM_SIZERECTTOMIN => {
            let Some(rect) = (at != 0).then(|| crate::win32::gdi::read_rect_at(memory, at)).flatten() else { return 0 };
            let g = geometry(ctx, hwnd, Some((rect.width().max(0), rect.height().max(0))));
            let border = if style_of(ctx, hwnd) & 0x0080_0000 != 0 { 2 } else { 0 };
            let (across, down) = g.dims;
            let width = across * g.month.0 + (across - 1) * PADDING + border;
            let height = down * g.month.1 + (down - 1) * PADDING + g.today + border;
            let _ = crate::win32::gdi::write_rect_at(memory, at, Rect::new(rect.left, rect.top, rect.left + width, rect.top + height));
            1
        }
        MCM_SETCALENDARBORDER => {
            with_cal(ctx, hwnd, |c| c.border = if wparam != 0 { lparam as i32 } else { 4 });
            invalidate(ctx, hwnd);
            0
        }
        MCM_GETCALENDARBORDER => with_cal(ctx, hwnd, |c| c.border) as u32,
        CCM_SETUNICODEFORMAT => {
            let old = month_cal_proc(ctx, memory, hwnd, CCM_GETUNICODEFORMAT, 0, 0);
            with_cal(ctx, hwnd, |c| c.unicode = Some(wparam != 0));
            old
        }
        CCM_GETUNICODEFORMAT => with_cal(ctx, hwnd, |c| c.unicode).unwrap_or(true) as u32,
        0x1000..=0x10FF => 0,
        // WM_SETFONT, WM_GETFONT.
        0x0030 => {
            if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(hwnd) {
                window.font = wparam;
            }
            months_changed(ctx, memory, hwnd);
            0
        }
        0x0031 => ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.font),
        // WM_STYLECHANGING: MCS_MULTISELECT and MCS_DAYSTATE stay as
        // created (Wine's test_daystate and test_maxselday, #634).
        0x007C => {
            if wparam as i32 == -16 && at != 0 {
                let fixed = MCS_DAYSTATE | MCS_MULTISELECT;
                let (old, new) = (memory.read_u32_at(at).unwrap_or(0), memory.read_u32_at(at + 4).unwrap_or(0));
                let _ = memory.write_u32_at(at + 4, (new & !fixed) | (old & fixed));
            }
            0
        }
        // WM_STYLECHANGED: laid out again (MCS_WEEKNUMBERS, MCS_NOTODAY
        // and the rest change the months' size), as WM_SIZE does.
        0x007D => month_cal_proc(ctx, memory, hwnd, 0x0005, 0, 0),
        // WM_SIZE: as many months as fit.
        0x0005 => {
            let count = geometry(ctx, hwnd, None).count();
            with_cal(ctx, hwnd, |c| {
                let cur = c.cursel();
                let first = c.first;
                c.show(cur, count);
                if c.first != first {
                    c.first = first;
                    c.show(cur, count);
                }
            });
            months_changed(ctx, memory, hwnd);
            0
        }
        // WM_MOUSEACTIVATE: a date picker's drop-down does not take the
        // activation (MA_NOACTIVATE).
        0x0021 if with_cal(ctx, hwnd, |c| c.drop_down) => 3,
        // WM_LBUTTONDOWN, WM_LBUTTONDBLCLK.
        0x0201 | 0x0203 => {
            let (x, y) = point(lparam);
            let (w, h) = client_size(ctx, hwnd);
            let drop_down = with_cal(ctx, hwnd, |c| c.drop_down);
            if drop_down && (!(0..w).contains(&x) || !(0..h).contains(&y)) {
                // Outside a drop-down: its picker closes it.
                let picker = with_cal(ctx, hwnd, |c| c.notify);
                crate::win32::datetime::close_drop_down(ctx, memory, picker);
                return 0;
            }
            let hit = hit_test(ctx, hwnd, x, y);
            let view = with_cal(ctx, hwnd, |c| c.view);
            match hit.code {
                MCHT_TITLEBTNPREV | MCHT_TITLEBTNNEXT => scroll(ctx, memory, hwnd, hit.code == MCHT_TITLEBTNNEXT),
                // The title: a view out (#633).
                MCHT_TITLE | MCHT_TITLEMONTH | MCHT_TITLEYEAR => zoom_out(ctx, memory, hwnd, hit.month),
                MCHT_TODAYLINK => {
                    if let Some(date) = hit.date {
                        if view != MCMV_MONTH {
                            set_view(ctx, memory, hwnd, MCMV_MONTH, (date.year, date.month));
                        }
                        press_day(ctx, memory, hwnd, date, true);
                    }
                }
                // A month, year or decade: a view in.
                code if view != MCMV_MONTH && code & !(MCHT_PREV | MCHT_NEXT) == MCHT_CALENDARDATE => {
                    if let Some(date) = hit.date {
                        zoom_in(ctx, memory, hwnd, date);
                    }
                }
                code if code & !(MCHT_PREV | MCHT_NEXT) == MCHT_CALENDARDATE => {
                    if let Some(date) = hit.date.filter(|d| with_cal(ctx, hwnd, |c| c.in_range(*d))) {
                        press_day(ctx, memory, hwnd, date, false);
                    }
                }
                _ => {}
            }
            if with_cal(ctx, hwnd, |c| c.press.is_some()) && !drop_down {
                ctx.shared.borrow_mut().gui.capture = hwnd;
            }
            0
        }
        // WM_MOUSEMOVE: a range follows the pointer (MCS_MULTISELECT).
        0x0200 => {
            let Some(Press::Day { anchor }) = with_cal(ctx, hwnd, |c| c.press) else { return 0 };
            let (x, y) = point(lparam);
            let hit = hit_test(ctx, hwnd, x, y);
            if let Some(date) = hit.date.filter(|_| hit.code & !(MCHT_PREV | MCHT_NEXT) == MCHT_CALENDARDATE) {
                if with_cal(ctx, hwnd, |c| c.multi()) && select(ctx, memory, hwnd, anchor, date) {
                    notify_selection(ctx, memory, hwnd, MCN_SELCHANGE);
                }
            }
            0
        }
        // WM_LBUTTONUP: the parent hears of the day picked: MCN_SELCHANGE
        // (without MCS_MULTISELECT, which told it as it went), then
        // MCN_SELECT (Wine's tests).
        0x0202 => {
            let Some(_) = with_cal(ctx, hwnd, |c| c.press.take()) else { return 0 };
            let drop_down = with_cal(ctx, hwnd, |c| c.drop_down);
            if !drop_down && ctx.shared.borrow().gui.capture == hwnd {
                ctx.shared.borrow_mut().gui.capture = 0;
            }
            if !with_cal(ctx, hwnd, |c| c.multi()) {
                notify_selection(ctx, memory, hwnd, MCN_SELCHANGE);
            }
            notify_selection(ctx, memory, hwnd, MCN_SELECT);
            0
        }
        // WM_KEYDOWN: see key_down.
        0x0100 => {
            key_down(ctx, memory, hwnd, wparam);
            0
        }
        // WM_GETDLGCODE: DLGC_WANTARROWS.
        0x0087 => 0x1,
        0x000F => {
            paint(ctx, memory, hwnd);
            0
        }
        0x0014 => 1,
        0x0002 => {
            let drop_down = with_cal(ctx, hwnd, |c| c.drop_down);
            if !drop_down && ctx.shared.borrow().gui.capture == hwnd {
                ctx.shared.borrow_mut().gui.capture = 0;
            }
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::comctl32::Controls>().month_cals.remove(&hwnd);
            0
        }
        _ => user::def_window_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}

/// CREATESTRUCT: lpCreateParams, hInstance, hMenu, hwndParent, cy, cx, y,
/// x, style, lpszName, lpszClass, dwExStyle.
const CREATESTRUCT: Layout = Layout::new(&[F::P, F::P, F::P, F::P, F::D, F::D, F::D, F::D, F::D, F::P, F::P, F::D]);

/// MCM_SETRANGE(GDTR_MIN | GDTR_MAX, SYSTEMTIME[2]): the limits given,
/// the others none; a limit that is not a date fails; a minimum after
/// the maximum swaps them. The selection kept within them.
pub fn set_range(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, flags: u32, lparam: u32) -> bool {
    set_range_at(ctx, memory, hwnd, flags, u64::from(lparam))
}

/// [`set_range`] with the limits at a whole address (#2028).
pub fn set_range_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, flags: u32, limits: u64) -> bool {
    if limits == 0 {
        return false;
    }
    let read = |memory: &mut dyn GuestMemory, i: u64| (flags & (1 << i) != 0).then(|| read_st_at(memory, limits + 16 * i)).flatten();
    let (min, max) = (read(memory, 0), read(memory, 1));
    let valid = |st: &Option<St>| st.as_ref().is_none_or(|s| date_of(s).is_some() && valid_time(s));
    if !valid(&min) || !valid(&max) {
        return false;
    }
    let fix = |st: Option<St>| st.map(|s| with_date(&s, date_of(&s).unwrap()));
    let (mut min, mut max) = (fix(min), fix(max));
    if let (Some(a), Some(b)) = (min, max) {
        if compare(&a, &b).is_gt() {
            (min, max) = (Some(b), Some(a));
        }
    }
    with_cal(ctx, hwnd, |c| {
        c.range = [min, max];
        let (a, b) = (c.clamp(date_of(&c.sel.0).unwrap_or_default()), c.clamp(date_of(&c.sel.1).unwrap_or_default()));
        c.sel = (with_date(&c.sel.0, a), with_date(&c.sel.1, b));
    });
    invalidate(ctx, hwnd);
    true
}

/// WM_KEYDOWN (#643: the views too). In the month view the arrows move
/// the selection a day or a week, PageUp and PageDown a month (with
/// Ctrl as many as are shown), Home and End to the month's ends, Enter
/// picks it (MCN_SELECT), Ctrl+Up shows its year. In the year, decade and
/// century views see [`view_key`].
fn key_down(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, key: u32) {
    let ctrl = ctx.shared.borrow().gui.keys[0x11] & 0x80 != 0;
    let view = with_cal(ctx, hwnd, |c| c.view);
    if view != MCMV_MONTH && key != 0x1B {
        view_key(ctx, memory, hwnd, key, ctrl);
        return;
    }
    let cur = with_cal(ctx, hwnd, |c| c.cursel());
    let count = geometry(ctx, hwnd, None).count();
    let target = match key {
        // Ctrl+Up: out to the year view, the selection's month's.
        0x26 if ctrl => {
            let index = with_cal(ctx, hwnd, |c| (cur.year * 12 + cur.month) - (c.first.0 * 12 + c.first.1));
            zoom_out(ctx, memory, hwnd, index.clamp(0, count - 1));
            return;
        }
        0x25 => cur.add_days(-1),
        0x27 => cur.add_days(1),
        0x26 => cur.add_days(-7),
        0x28 => cur.add_days(7),
        0x21 => cur.add_months(if ctrl { -count } else { -1 }),
        0x22 => cur.add_months(if ctrl { count } else { 1 }),
        0x24 => cur.first_of_month(),
        0x23 => cur.last_of_month(),
        0x0D => {
            notify_selection(ctx, memory, hwnd, MCN_SELECT);
            return;
        }
        // Escape on a drop-down: its picker closes it.
        0x1B if with_cal(ctx, hwnd, |c| c.drop_down) => {
            let picker = with_cal(ctx, hwnd, |c| c.notify);
            crate::win32::datetime::close_drop_down(ctx, memory, picker);
            return;
        }
        _ => return,
    };
    if select(ctx, memory, hwnd, target, target) {
        notify_selection(ctx, memory, hwnd, MCN_SELCHANGE);
    }
}

/// A key in the year, decade or century view (#643), as comctl32 6's
/// calendar takes it: the arrows move the cell the keyboard is on (Left
/// and Right one, Up and Down a row of four), PageUp and PageDown a year,
/// decade or century (with Ctrl as many as are shown), Home and End to
/// the period's first and last cell; the calendars follow it. Enter and
/// Ctrl+Down zoom in on it (a month, year or decade), Ctrl+Up out. A
/// cell past MCM_SETRANGE's limits is not gone to.
fn view_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, key: u32, ctrl: bool) {
    let count = geometry(ctx, hwnd, None).count();
    let cal = with_cal(ctx, hwnd, |c| c.clone());
    let focus = cal.view_focus(count);
    // A period's cells: twelve months, ten years, ten decades.
    let period = if cal.view == MCMV_YEAR { 12 } else { 10 };
    let target = match key {
        0x0D | 0x28 if key == 0x0D || ctrl => {
            zoom_in(ctx, memory, hwnd, focus);
            return;
        }
        0x26 if ctrl => {
            let (start, _) = cal.period(0);
            let index = (focus.year - start).div_euclid(cal.period_years()).clamp(0, count - 1);
            zoom_out(ctx, memory, hwnd, index);
            return;
        }
        0x25 => cal.move_cells(focus, -1),
        0x27 => cal.move_cells(focus, 1),
        0x26 => cal.move_cells(focus, -4),
        0x28 => cal.move_cells(focus, 4),
        0x21 => cal.move_cells(focus, -period * if ctrl { count } else { 1 }),
        0x22 => cal.move_cells(focus, period * if ctrl { count } else { 1 }),
        0x24 | 0x23 => {
            let span = cal.period_years();
            let start = Date { year: focus.year.div_euclid(span) * span, month: 1, day: 1 };
            if key == 0x24 {
                start
            } else {
                cal.move_cells(start, period - 1)
            }
        }
        _ => return,
    };
    let moved = with_cal(ctx, hwnd, |c| {
        // Not a cell wholly past the limits.
        let end = c.move_cells(target, 1).add_days(-1);
        if !c.in_range(target) && !c.in_range(end) && (target > c.clamp(target) || end < c.clamp(end)) {
            return false;
        }
        c.focus = Some(target);
        c.show_period(target, count);
        true
    });
    if moved {
        invalidate(ctx, hwnd);
    }
}

fn point(lparam: u32) -> (i32, i32) {
    ((lparam & 0xFFFF) as i16 as i32, (lparam >> 16) as i16 as i32)
}

/// MCM_GETCALENDARGRIDINFO (#633): where a part is (MCGIF_RECT), the
/// days it covers (MCGIF_DATE) and its text (MCGIF_NAME): the control,
/// the arrows, "Today:", a calendar, its title, its body, a row of it
/// and a cell (in the month view row -1 is the days' names). FALSE for
/// another cbSize or a part there is not.
fn grid_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, info: u64) -> bool {
    if info == 0 {
        return false;
    }
    let x64 = memory.ptr_size() == 8;
    if memory.read_u32_at(info).unwrap_or(0) != MCGRIDINFO.size(x64) {
        return false;
    }
    // (The MCGRIDINFO and its pszName whole, #2028.)
    let view = View::new_at(memory, &MCGRIDINFO, info);
    let get = |memory: &mut dyn GuestMemory, i: usize| view.get32(memory, i);
    let (part, flags, index, row, col) = (get(memory, 1), get(memory, 2), get(memory, 3) as i32 as i64, get(memory, 4) as i32, get(memory, 5) as i32);
    let g = geometry(ctx, hwnd, None);
    let cal = with_cal(ctx, hwnd, |c| c.clone());
    let count = g.count();
    let (width, height) = client_size(ctx, hwnd);
    let week_start = cal.week_start(ctx);
    let calendar = (0..count).contains(&index);
    let (sel_lo, sel_hi) = (date_of(&cal.sel.0).unwrap_or_default(), date_of(&cal.sel.1).unwrap_or_default());
    // (rect, days, name, selected)
    let found: Option<(Rect, Option<(Date, Date)>, String, bool)> = match part {
        MCGIP_CALENDARCONTROL => Some((Rect::new(0, 0, width, height), Some((cal.calendar_range(0).0, cal.calendar_range(count - 1).1)), String::new(), false)),
        MCGIP_NEXT => Some((g.next_button(), None, String::new(), false)),
        MCGIP_PREV => Some((g.prev_button(), None, String::new(), false)),
        MCGIP_FOOTER => g.today_rect().map(|r| {
            let today = today_of(ctx, hwnd);
            let day = date_of(&today);
            (r, day.map(|d| (d, d)), String::from_utf16_lossy(&today_text(ctx, &today)), false)
        }),
        MCGIP_CALENDAR if calendar => Some((g.month_rect(index), Some(cal.calendar_range(index)), cal.title_text(index), false)),
        MCGIP_CALENDARHEADER if calendar => Some((g.title(index), Some(cal.calendar_range(index)), cal.title_text(index), false)),
        MCGIP_CALENDARBODY if calendar => Some((g.body(index), Some(cal.calendar_range(index)), String::new(), false)),
        MCGIP_CALENDARROW if calendar && cal.view == MCMV_MONTH && (0..6).contains(&row) => {
            let start = cal.grid_start(index, week_start).add_days(i64::from(row) * 7);
            let rect = g.day_cell(index, row, 0).union(&g.day_cell(index, row, 6));
            Some((rect, Some((start, start.add_days(6))), String::new(), false))
        }
        MCGIP_CALENDARROW if calendar && cal.view != MCMV_MONTH && (0..3).contains(&row) => {
            let k = i64::from(row) * 4;
            let rect = g.view_cell(index, k).union(&g.view_cell(index, k + 3));
            Some((rect, Some((cal.view_cell(ctx, index, k).0, cal.view_cell(ctx, index, k + 3).1)), String::new(), false))
        }
        MCGIP_CALENDARCELL if calendar && cal.view == MCMV_MONTH && (-1..6).contains(&row) && (0..7).contains(&col) => {
            if row < 0 {
                Some((g.day_cell(index, -1, col), None, day_name(ctx, (week_start + col as u8) % 7), false))
            } else {
                let date = cal.grid_start(index, week_start).add_days(i64::from(row * 7 + col));
                Some((g.day_cell(index, row, col), Some((date, date)), format!("{}", date.day), (sel_lo..=sel_hi).contains(&date)))
            }
        }
        MCGIP_CALENDARCELL if calendar && cal.view != MCMV_MONTH && (0..3).contains(&row) && (0..4).contains(&col) => {
            let k = i64::from(row * 4 + col);
            let (lo, hi, _, name) = cal.view_cell(ctx, index, k);
            Some((g.view_cell(index, k), Some((lo, hi)), name, (lo..=hi).contains(&sel_lo)))
        }
        _ => None,
    };
    let Some((rect, days, name, selected)) = found else { return false };
    view.set(memory, 6, u32::from(selected));
    if flags & MCGIF_DATE != 0 {
        if let Some((lo, hi)) = days {
            write_st_at(memory, view.at_whole(7), &st_of(lo));
            write_st_at(memory, view.at_whole(8), &st_of(hi));
        }
    }
    if flags & MCGIF_RECT != 0 {
        let _ = crate::win32::gdi::write_rect_at(memory, view.at_whole(9), rect);
    }
    if flags & MCGIF_NAME != 0 {
        let (text, cch) = (view.get(memory, 10), view.get(memory, 11) as u32);
        if text != 0 && cch > 0 {
            let mut units: Vec<u16> = name.encode_utf16().take(cch as usize - 1).collect();
            units.push(0);
            crate::win32::unicode::write_wide_at(memory, text, &units, false);
        }
    }
    true
}

/// Light blue: the selected days' fill, and a darker one for today's
/// frame (comctl32 6's look).
const SELECTED: u32 = 0xCCE8FF;
const TODAY_FRAME: u32 = 0x0066CC;

/// Paint the calendar: the months, each its title, its days' names and
/// its weeks; the selection filled, today framed (unless
/// MCS_NOTODAYCIRCLE), bold days (MCS_DAYSTATE) drawn twice; the other
/// months' days in the trailing colour; the arrows; "Today:".
fn paint(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) {
    ask_day_states(ctx, memory, hwnd);
    let ps = user::scratch(ctx, 80);
    let hdc = user::begin_paint(ctx, memory, hwnd, ps);
    let (width, height) = client_size(ctx, hwnd);
    let g = geometry(ctx, hwnd, None);
    let font = ListFont::of(ctx, hwnd);
    let style = style_of(ctx, hwnd);
    let cal = with_cal(ctx, hwnd, |c| c.clone());
    let week_start = cal.week_start(ctx);
    let colour = |index: u32| crate::win32::gfx::colorref_to_rgb(cal.colours[index as usize]);
    let today = today_of(ctx, hwnd);
    let today_date = date_of(&today);
    let (sel_lo, sel_hi) = (date_of(&cal.sel.0).unwrap_or_default(), date_of(&cal.sel.1).unwrap_or_default());
    let mut texts: Vec<ListText> = Vec::new();
    let mut bold: Vec<ListText> = Vec::new();
    let centred = |text: Vec<u16>, cell: Rect, color: u32| ListText { x: cell.left + (cell.width() - font.width(&text)) / 2, y: font.text_top(cell.top, cell.height()), clip: cell, text, color };
    let mut fills: Vec<(Rect, u32)> = vec![(Rect::new(0, 0, width, height), colour(MCSC_BACKGROUND))];
    let mut frames: Vec<Rect> = Vec::new();
    let mut lines: Vec<(i32, i32, i32)> = Vec::new();
    for index in 0..g.count() {
        let m = g.month_rect(index);
        fills.push((Rect::new(m.left, m.top + 2 * g.cell.1, m.right, m.bottom), colour(MCSC_MONTHBK)));
        let (year, month) = cal.month(index);
        texts.push(centred(cal.title_text(index).encode_utf16().collect(), g.title(index), colour(MCSC_TEXT)));
        // The year, decade and century views (#633): twelve cells, the
        // selection's filled, today's framed, those outside in grey.
        if cal.view != MCMV_MONTH {
            for k in 0..12 {
                let cell = g.view_cell(index, k);
                let (lo, hi, outside, label) = cal.view_cell(ctx, index, k);
                if (lo..=hi).contains(&cal.focus.unwrap_or(sel_lo)) {
                    fills.push((cell, SELECTED));
                }
                if today_date.is_some_and(|t| (lo..=hi).contains(&t)) && style & MCS_NOTODAYCIRCLE == 0 {
                    frames.push(cell);
                }
                let color = if outside || (!cal.in_range(lo) && !cal.in_range(hi)) { colour(MCSC_TRAILINGTEXT) } else { colour(MCSC_TEXT) };
                texts.push(centred(label.encode_utf16().collect(), cell, color));
            }
            continue;
        }
        for col in 0..7 {
            let weekday = (week_start + col as u8) % 7;
            let cell = g.day_cell(index, -1, col);
            texts.push(centred(day_name(ctx, weekday).encode_utf16().collect(), cell, colour(MCSC_TEXT)));
        }
        lines.push((m.left + g.weeks, m.right, m.top + 3 * g.cell.1 - 1));
        let start = cal.grid_start(index, week_start);
        for row in 0..6 {
            if g.weeks > 0 {
                let first = start.add_days(i64::from(row) * 7);
                let (week, _) = crate::win32::clock::calendar::Weeks::ISO.number(first);
                let cell = Rect::sized(m.left, m.top + (3 + row) * g.cell.1, g.weeks, g.cell.1);
                texts.push(centred(format!("{week}").encode_utf16().collect(), cell, colour(MCSC_TRAILINGTEXT)));
            }
            for col in 0..7 {
                let date = start.add_days(i64::from(row * 7 + col));
                let other = (date.year, date.month) != (year, month);
                let before = (date.year, date.month) < (year, month);
                if other && (style & MCS_NOTRAILINGDATES != 0 || (before && index != 0) || (!before && index != g.count() - 1)) {
                    continue;
                }
                let cell = g.day_cell(index, row, col);
                if (sel_lo..=sel_hi).contains(&date) {
                    fills.push((cell, SELECTED));
                }
                if today_date == Some(date) && style & MCS_NOTODAYCIRCLE == 0 {
                    frames.push(cell);
                }
                let color = if other || !cal.in_range(date) { colour(MCSC_TRAILINGTEXT) } else { colour(MCSC_TEXT) };
                let text = centred(format!("{}", date.day).encode_utf16().collect(), cell, color);
                // A bold day (MCN_GETDAYSTATE): its month's bit.
                let slot = (date.year * 12 + date.month) - (cal.first.0 * 12 + cal.first.1) + 1;
                let state = usize::try_from(slot).ok().and_then(|s| cal.day_states.get(s)).copied().unwrap_or(0);
                if state & (1 << (date.day - 1)) != 0 {
                    bold.push(ListText { x: text.x + 1, y: text.y, text: text.text.clone(), clip: text.clip, color: text.color });
                }
                texts.push(text);
            }
        }
    }
    let today_row = g.today_rect();
    if let Some(row) = today_row {
        let text = today_text(ctx, &today);
        texts.push(ListText { x: row.left + g.cell.0 / 4 + if style & MCS_NOTODAYCIRCLE == 0 { g.cell.0 / 2 + 4 } else { 0 }, y: font.text_top(row.top, row.height()), clip: row, text, color: colour(MCSC_TEXT) });
    }
    let (prev, next) = (g.prev_button(), g.next_button());
    {
        let mut shared = ctx.shared.borrow_mut();
        user::with_painter(&mut shared, hwnd, true, |p| {
            for (rect, color) in &fills {
                p.fill(*rect, *color);
            }
            for (x0, x1, y) in &lines {
                p.hline(*x0 + 4, *x1 - 4, *y, sys_color(16));
            }
            for frame in &frames {
                p.outline(*frame, TODAY_FRAME);
            }
            // The arrows: a small triangle pointing left, and right.
            for (button, left) in [(prev, true), (next, false)] {
                let (cx, cy) = (button.left + button.width() / 2, button.top + button.height() / 2);
                for i in 0..4 {
                    let x = if left { cx - 2 + i } else { cx + 1 - i };
                    p.vline(x, cy - i, cy + i + 1, sys_color(8));
                }
            }
            // Before "Today:", today's frame as a sample.
            if let Some(row) = today_row.filter(|_| style & MCS_NOTODAYCIRCLE == 0) {
                let sample = Rect::sized(row.left + g.cell.0 / 4, row.top + 3, g.cell.0 / 2, (row.height() - 6).max(2));
                p.outline(sample, TODAY_FRAME);
            }
        });
    }
    crate::win32::comctl32::draw_texts(ctx, memory, hwnd, hdc, &font, &texts);
    crate::win32::comctl32::draw_texts(ctx, memory, hwnd, hdc, &font, &bold);
    user::end_paint(ctx, hwnd, hdc);
    user::free_scratch(ctx, ps);
}

#[cfg(test)]
mod calendar_high_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// #626: a calendar in a font 16 high whose "00" is 14 wide is
    /// comctl32 6's: cells 32 x 16, a month 224 x 144, "Today:" 16 more;
    /// two months side by side need twice that and the padding; they are
    /// centred in a larger client.
    #[test]
    fn a_month_is_seven_cells_by_ten_rows() {
        let g = Geometry::new(14, 15, 16, 0, (224, 160));
        assert_eq!((g.cell, g.month, g.today, g.dims, g.origin), ((32, 16), (224, 144), 16, (1, 1), (0, 0)));
        assert_eq!(g.min_size(true), (226, 162), "with a border: Windows 10's 227 x 162 near enough");
        // Wine's test_hittest_v6: a day is a seventh of the width and a
        // tenth of the height; the middle is the third week's.
        assert_eq!(g.day_cell(0, 2, 0), Rect::sized(0, 80, 32, 16));
        let two = Geometry::new(14, 15, 16, 0, (2 * 224 + PADDING, 160));
        assert_eq!(two.dims, (2, 1));
        assert_eq!(two.month_rect(1).left, 224 + PADDING);
        let centred = Geometry::new(14, 15, 16, 0, (300, 200));
        assert_eq!(centred.origin, (38, 20));
        // Week numbers: a column more; no "Today:".
        let weeks = Geometry::new(14, 15, 16, MCS_WEEKNUMBERS | MCS_NOTODAY, (300, 200));
        assert_eq!((weeks.weeks, weeks.month.0, weeks.today), (32, 256, 0));
    }

    /// #845: a mirrored calendar's title reads "May 2020" on the screen
    /// as an unmirrored one's, so along its client x the year is first.
    /// Windows' spans (run 50469810356): the name 23 wide, a space of
    /// 4, the year 28, from 60.
    #[test]
    fn a_mirrored_calendars_title_has_its_year_first_along_x() {
        let along = |mirrored: bool| {
            let mut changes = Vec::new();
            let mut last = None;
            for x in 50..125 {
                let part = title_part(60, 23, 4, 28, mirrored, x);
                if Some(part) != last {
                    changes.push((x, part));
                    last = Some(part);
                }
            }
            changes
        };
        assert_eq!(along(false), [(50, None), (60, Some(true)), (83, None), (87, Some(false)), (115, None)]);
        assert_eq!(along(true), [(50, None), (60, Some(false)), (88, None), (92, Some(true)), (115, None)]);
    }
}
