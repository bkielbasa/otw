#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── The date and time picker and the month calendar (#626) ──

/// A SYSTEMTIME's date and day of the week: year, month, weekday, day.
pub(super) fn day4(program: &mut Program, va: u32) -> [u16; 4] {
    let st = get_st(program, va);
    [st[0], st[1], st[2], st[3]]
}

/// A control of `class` in the program's window.
pub(super) fn program_control(ptr_size: u32, class: &str, style: u32, size: (i32, i32)) -> (ApiContext, Program, u32) {
    let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
    user::destroy_window(&ctx, &mut program, list);
    let params = user::CreateParams { class: class.into(), style: 0x5000_0000 | style, parent: PARENT, x: 10, y: 20, width: size.0, height: size.1, ..Default::default() };
    let hwnd = user::create_window(&ctx, &mut program, params);
    assert_ne!(hwnd, 0);
    program.take();
    (ctx, program, hwnd)
}

pub(super) const ST: u32 = 0x7_7000;

pub(super) fn put_st(program: &mut Program, va: u32, st: [u16; 8]) {
    crate::win32::monthcal::write_st(program, va, &st);
}

pub(super) fn get_st(program: &mut Program, va: u32) -> [u16; 8] {
    crate::win32::monthcal::read_st(program, va).unwrap()
}

fn title(ctx: &ApiContext, hwnd: u32) -> String {
    ctx.shared.borrow().gui.window(hwnd).unwrap().title.clone()
}

fn change(date: &str, weekday: i32) -> Seen {
    Seen(-759, 0, weekday, Some(date.into()))
}

/// #626: DTM_SETSYSTEMTIME and DTM_GETSYSTEMTIME as Windows answers
/// them (Wine's tests): a date or time that is not one fails and is
/// not taken; a year out of those there are, or a date out of the
/// range, is TRUE but not taken; the day of the week is counted;
/// GDT_NONE without DTS_SHOWNONE fails; no notification. WM_GETTEXT
/// reads the short date, WM_SETTEXT fails. Both layouts.
#[test]
fn a_picker_takes_valid_dates_alone() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", 0, (200, 24));
        let set = |program: &mut Program, flag: u32, st: [u16; 8]| {
            put_st(program, ST, st);
            send(&ctx, program, dtp, DTM_SETSYSTEMTIME, flag, ST)
        };
        let base = [2026, 12, 0, 17, 10, 20, 30, 400];
        assert_eq!(set(&mut program, GDT_VALID, base), 1, "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETSYSTEMTIME, 0, 0x7_7100), GDT_VALID);
        assert_eq!(get_st(&mut program, 0x7_7100), [2026, 12, 4, 17, 10, 20, 30, 400], "{ptr_size}: a Thursday");
        assert_eq!(title(&ctx, dtp), "12/17/2026");
        for (what, bad) in [("month", [2026, 13, 0, 1, 0, 0, 0, 0]), ("day", [2026, 2, 0, 30, 0, 0, 0, 0]), ("hour", [2026, 1, 0, 1, 24, 0, 0, 0]), ("minute", [2026, 1, 0, 1, 0, 60, 0, 0]), ("ms", [2026, 1, 0, 1, 0, 0, 0, 1000])] {
            assert_eq!(set(&mut program, GDT_VALID, bad), 0, "{ptr_size}: {what}");
        }
        assert_eq!(set(&mut program, GDT_VALID, [0, 1, 0, 1, 0, 0, 0, 0]), 1, "{ptr_size}: year 0, TRUE");
        assert_eq!(set(&mut program, GDT_NONE, base), 0, "{ptr_size}: no DTS_SHOWNONE");
        send(&ctx, &mut program, dtp, DTM_GETSYSTEMTIME, 0, 0x7_7100);
        assert_eq!(get_st(&mut program, 0x7_7100)[..2], [2026, 12], "{ptr_size}: none taken");
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETSYSTEMTIME, 0, 0), GDT_ERROR);
        // WM_GETTEXT reads it; WM_SETTEXT is CB_ERR.
        assert_eq!(send(&ctx, &mut program, dtp, 0x000C, 0, 0), u32::MAX);
        assert_eq!(send(&ctx, &mut program, dtp, 0x000D, 32, 0x7_7200), 10);
        assert_eq!(program.read_bytes(0x7_7200, 11).unwrap(), b"12/17/2026\0");
        assert_eq!(program.take(), vec![], "{ptr_size}: no DTN_DATETIMECHANGE");
    }
}

/// #626: DTM_SETRANGE and DTM_GETRANGE: the limits given (flags
/// back), none zeroed; a limit that is not a date fails; a minimum
/// after the maximum swaps them; a date past them is TRUE but not
/// taken, the date now kept within them. Both layouts.
#[test]
fn a_pickers_range_keeps_its_date() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", 0, (200, 24));
        put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
        send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
        let range = 0x7_7300;
        assert_eq!(send(&ctx, &mut program, dtp, DTM_SETRANGE, 0, range), 1, "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETRANGE, 0, range), 0);
        assert_eq!(program.read_bytes(range, 32).unwrap(), vec![0; 32]);
        put_st(&mut program, range, [2027, 1, 0, 1, 0, 0, 0, 0]);
        put_st(&mut program, range + 16, [2026, 1, 0, 1, 0, 0, 0, 0]);
        assert_eq!(send(&ctx, &mut program, dtp, DTM_SETRANGE, GDTR_MIN | GDTR_MAX, range), 1);
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETRANGE, 0, range), GDTR_MIN | GDTR_MAX);
        assert_eq!((get_st(&mut program, range)[0], get_st(&mut program, range + 16)[0]), (2026, 2027), "{ptr_size}: swapped");
        put_st(&mut program, ST, [2028, 3, 0, 1, 0, 0, 0, 0]);
        assert_eq!(send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST), 1, "{ptr_size}: past it, TRUE");
        assert_eq!(title(&ctx, dtp), "12/17/2026", "not taken");
        put_st(&mut program, range, [2027, 6, 0, 1, 0, 0, 0, 0]);
        assert_eq!(send(&ctx, &mut program, dtp, DTM_SETRANGE, GDTR_MIN, range), 1);
        assert_eq!(title(&ctx, dtp), "6/1/2027", "{ptr_size}: kept within");
        put_st(&mut program, range, [2027, 13, 0, 1, 0, 0, 0, 0]);
        assert_eq!(send(&ctx, &mut program, dtp, DTM_SETRANGE, GDTR_MIN, range), 0, "not a date");
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETRANGE, 0, range), GDTR_MIN);
    }
}

/// #626: DTM_SETFORMAT's picture ('quoted' text, a 12-hour hour at
/// midnight: Wine's "'hh' hh" is "hh 12"), NULL the style's again;
/// DTS_LONGDATEFORMAT, DTS_TIMEFORMAT; the calendar's colours
/// (DTM_SETMCCOLOR the old one; ~0 past MCSC_TRAILINGTEXT), font and
/// style kept; no calendar until it drops down; DTM_GETIDEALSIZE.
/// Both layouts.
#[test]
fn a_pickers_format_and_calendar_settings() {
    use crate::win32::nt6::testing::wide;
    for ptr_size in [4, 8] {
        let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", 0, (200, 24));
        put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
        send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
        program.write_bytes(0x7_7400, &wide("'hh' hh")).unwrap();
        assert_eq!(send(&ctx, &mut program, dtp, DTM_SETFORMATW, 0, 0x7_7400), 1);
        assert_eq!(title(&ctx, dtp), "hh 12", "{ptr_size}");
        program.write_bytes(0x7_7400, b"dd MMM yyyy\0").unwrap();
        send(&ctx, &mut program, dtp, DTM_SETFORMATA, 0, 0x7_7400);
        assert_eq!(title(&ctx, dtp), "17 Dec 2026");
        assert_eq!(send(&ctx, &mut program, dtp, DTM_SETFORMATW, 0, 0), 1);
        assert_eq!(title(&ctx, dtp), "12/17/2026", "{ptr_size}: the style's again");
        for (style, text) in [(DTS_LONGDATEFORMAT, "Thursday, December 17, 2026"), (DTS_TIMEFORMAT, "12:00:00 AM")] {
            let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", style, (200, 24));
            put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
            send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
            assert_eq!(title(&ctx, dtp), text, "{ptr_size}");
        }
        let text = crate::win32::gfx::rgb_to_colorref(crate::win32::gdi::sys_color(8));
        assert_eq!(send(&ctx, &mut program, dtp, DTM_SETMCCOLOR, MCSC_TEXT, 0xFF), text, "{ptr_size}: the old one");
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETMCCOLOR, MCSC_TEXT, 0), 0xFF);
        assert_eq!(send(&ctx, &mut program, dtp, DTM_SETMCCOLOR, 6, 0xFF), u32::MAX);
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETMCFONT, 0, 0), 0);
        send(&ctx, &mut program, dtp, DTM_SETMCFONT, 0x1234, 0);
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETMCFONT, 0, 0), 0x1234);
        assert_eq!(send(&ctx, &mut program, dtp, DTM_SETMCSTYLE, 0, MCS_WEEKNUMBERS), 0);
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETMCSTYLE, 0, 0), MCS_WEEKNUMBERS);
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETMONTHCAL, 0, 0), 0, "{ptr_size}: not dropped down");
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETIDEALSIZE, 0, 0x7_7500), 1);
        let (cx, cy) = (program.read_u32(0x7_7500).unwrap() as i32, program.read_u32(0x7_7504).unwrap() as i32);
        assert!(cx > ListFont::of(&ctx, dtp).width(&units("12/17/2026")) + 17 && cy >= ListFont::of(&ctx, dtp).text_height(), "{ptr_size}: {cx} x {cy}");
        assert_eq!(program.take(), vec![]);
    }
}

/// #717: a picture's quoted text past the code page ("'Zażółć 漢字'
/// yyyy-MM-dd", as WinForms' CustomFormat gives DTM_SETFORMATW) is
/// the picker's text whole, the date after it; the A message's goes
/// through the code page. Both layouts.
#[test]
fn a_pickers_quoted_text_past_the_code_page_is_its_text_whole() {
    use crate::win32::nt6::testing::wide;
    for ptr_size in [4, 8] {
        let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", 0, (300, 24));
        put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
        send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
        program.write_bytes(0x7_7400, &wide("'Zażółć 漢字' yyyy-MM-dd")).unwrap();
        assert_eq!(send(&ctx, &mut program, dtp, DTM_SETFORMATW, 0, 0x7_7400), 1);
        assert_eq!(title(&ctx, dtp), "Zażółć 漢字 2026-12-17", "{ptr_size}");
        // Its date is still the one field after the text: Up steps the year.
        send(&ctx, &mut program, dtp, 0x0007, 0, 0);
        send(&ctx, &mut program, dtp, 0x0100, 0x26, 0);
        assert_eq!(title(&ctx, dtp), "Zażółć 漢字 2027-12-17", "{ptr_size}");
        program.write_bytes(0x7_7400, b"'Caf\xe9' yyyy\0").unwrap();
        send(&ctx, &mut program, dtp, DTM_SETFORMATA, 0, 0x7_7400);
        assert_eq!(title(&ctx, dtp), "Café 2027", "{ptr_size}: the A message's in the code page");
    }
}

/// #626: the keyboard: the focus picks the first field (NM_SETFOCUS);
/// Up and Down step it round, Right and Left pick the next and the one
/// before (round), Home and End its lowest and highest; digits typed
/// into a field take it and move on when no more can follow (a month
/// "1" then "5": 15 is none, so 5); each change is
/// DTN_DATETIMECHANGE; losing the focus is NM_KILLFOCUS. Both layouts.
#[test]
fn a_pickers_fields_are_edited_by_the_keyboard() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", 0, (200, 24));
        put_st(&mut program, ST, [2026, 12, 0, 17, 9, 0, 0, 0]);
        send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
        user::set_focus(&ctx, &mut program, dtp);
        assert_eq!(program.take(), vec![Seen(-7, 0, 0, None)], "{ptr_size}");
        let key = |program: &mut Program, vk: u32| send(&ctx, program, dtp, 0x0100, vk, 0);
        let char = |program: &mut Program, ch: char| send(&ctx, program, dtp, 0x0102, ch as u32, 0);
        key(&mut program, 0x26);
        assert_eq!(title(&ctx, dtp), "1/17/2026", "{ptr_size}: December up: January, round");
        key(&mut program, 0x27);
        key(&mut program, 0x28);
        assert_eq!(title(&ctx, dtp), "1/16/2026");
        key(&mut program, 0x23);
        assert_eq!(title(&ctx, dtp), "1/31/2026", "End: the month's last");
        key(&mut program, 0x24);
        key(&mut program, 0x27);
        key(&mut program, 0x26);
        assert_eq!(title(&ctx, dtp), "1/1/2027", "{ptr_size}: Home, then the year up");
        key(&mut program, 0x27);
        assert_eq!(program.take(), vec![change("2026-01-17", 6), change("2026-01-16", 5), change("2026-01-31", 6), change("2026-01-01", 4), change("2027-01-01", 5)], "{ptr_size}");
        // Typed: the month round to the first field again.
        for ch in ['1', '5', '0', '9', '2', '0', '2', '8'] {
            char(&mut program, ch);
        }
        assert_eq!(title(&ctx, dtp), "5/9/2028", "{ptr_size}");
        let seen = program.take();
        assert_eq!(seen.last(), Some(&change("2028-05-09", 2)), "{ptr_size}");
        user::set_focus(&ctx, &mut program, PARENT);
        assert_eq!(program.take(), vec![Seen(-8, 0, 0, None)], "{ptr_size}");
    }
}

/// #626, #635: a time's fields: a 12-hour hour keeps AM or PM, A and
/// P set it; DTS_UPDOWN's up-down control (a msctls_updown32 child at
/// the right, as high as the picker, DTM_GETDATETIMEPICKERINFO's
/// hwndUD and rcButton) steps the field picked (the picker answers its
/// UDN_DELTAPOS), and no calendar drops down (F4). The child follows
/// WM_SIZE. Both layouts.
#[test]
fn a_time_picker_steps_with_its_up_down() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", DTS_TIMEFORMAT, (200, 24));
        put_st(&mut program, ST, [2026, 12, 0, 17, 23, 5, 0, 0]);
        send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
        assert_eq!(title(&ctx, dtp), "11:05:00 PM", "{ptr_size}");
        let info = 0x7_7600;
        let _ = program.write_u32(info, DATETIMEPICKERINFO.size(ptr_size == 8));
        send(&ctx, &mut program, dtp, DTM_GETDATETIMEPICKERINFO, 0, info);
        let ud = crate::win32::x64::View::new(&program, &DATETIMEPICKERINFO, info).get32(&mut program, 6);
        let window = ctx.shared.borrow().gui.window(ud).cloned().expect("an up-down");
        assert_eq!((window.class.as_str(), window.parent, window.x, window.y, window.width, window.height), ("msctls_updown32", dtp, 183, 0, 17, 24), "{ptr_size}");
        assert_eq!(crate::win32::gdi::read_rect(&mut program, info + 24), Some(crate::win32::gfx::Rect::new(183, 0, 200, 24)), "{ptr_size}: rcButton");
        // Its upper arrow (the picker taking the focus), its lower one.
        send(&ctx, &mut program, ud, 0x0201, 0, at(8, 3));
        send(&ctx, &mut program, ud, 0x0202, 0, at(8, 3));
        assert_eq!(title(&ctx, dtp), "12:05:00 PM", "{ptr_size}: PM kept");
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, dtp);
        for _ in 0..2 {
            send(&ctx, &mut program, ud, 0x0201, 0, at(8, 20));
            send(&ctx, &mut program, ud, 0x0202, 0, at(8, 20));
        }
        assert_eq!(title(&ctx, dtp), "10:05:00 PM");
        assert_eq!(send(&ctx, &mut program, ud, crate::win32::updown::UDM_GETPOS32, 0, 0), 0, "{ptr_size}: its own value never moves");
        user::set_window_pos(&ctx, &mut program, dtp, 0, 0, 0, 250, 30, 0x6);
        let place = ctx.shared.borrow().gui.window(ud).map(|w| (w.x, w.width, w.height));
        assert_eq!(place, Some((233, 17, 30)), "{ptr_size}: WM_SIZE");
        for _ in 0..3 {
            send(&ctx, &mut program, dtp, 0x0100, 0x27, 0);
        }
        send(&ctx, &mut program, dtp, 0x0102, 'a' as u32, 0);
        assert_eq!(title(&ctx, dtp), "10:05:00 AM", "{ptr_size}: A");
        send(&ctx, &mut program, dtp, 0x0100, 0x73, 0);
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETMONTHCAL, 0, 0), 0, "{ptr_size}: no calendar");
        assert!(!program.take().iter().any(|s| s.0 == -754));
    }
}

/// #634: SetWindowLong(GWL_STYLE) on a picker: DTS_SHOWNONE stays as
/// created (Wine's test_dts_shownone); DTS_UPDOWN taken away destroys
/// its up-down (the drop-down button again), given makes one. On a
/// month calendar MCS_MULTISELECT and MCS_DAYSTATE stay as created
/// (test_daystate, test_maxselday), MCS_WEEKNUMBERS lays it out
/// again. Both layouts.
#[test]
fn a_pickers_and_a_calendars_styles_change_as_windows_lets_them() {
    use crate::win32::datetime::DTS_UPDOWN;
    for ptr_size in [4, 8] {
        let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", DTS_UPDOWN, (200, 24));
        let style = |ctx: &ApiContext| ctx.shared.borrow().gui.window(dtp).map(user::full_style).unwrap();
        let base = style(&ctx);
        user::set_style(&ctx, &mut program, dtp, -16, base | DTS_SHOWNONE);
        assert_eq!(style(&ctx) & DTS_SHOWNONE, 0, "{ptr_size}: DTS_SHOWNONE not given");
        let info = 0x7_7600;
        let _ = program.write_u32(info, DATETIMEPICKERINFO.size(ptr_size == 8));
        let ud = |program: &mut Program| {
            send(&ctx, program, dtp, DTM_GETDATETIMEPICKERINFO, 0, info);
            crate::win32::x64::View::new(program, &DATETIMEPICKERINFO, info).get32(program, 6)
        };
        let first = ud(&mut program);
        assert_ne!(first, 0, "{ptr_size}");
        user::set_style(&ctx, &mut program, dtp, -16, base & !DTS_UPDOWN);
        assert_eq!(ud(&mut program), 0, "{ptr_size}: no up-down");
        assert!(ctx.shared.borrow().gui.window(first).is_none(), "destroyed");
        user::set_style(&ctx, &mut program, dtp, -16, base);
        assert_ne!(ud(&mut program), 0, "{ptr_size}: one again");
        // Made with DTS_SHOWNONE: it cannot be taken away.
        let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", DTS_SHOWNONE, (200, 24));
        let shown = ctx.shared.borrow().gui.window(dtp).map(user::full_style).unwrap();
        user::set_style(&ctx, &mut program, dtp, -16, shown & !DTS_SHOWNONE);
        assert_eq!(ctx.shared.borrow().gui.window(dtp).map(user::full_style).unwrap() & DTS_SHOWNONE, DTS_SHOWNONE, "{ptr_size}");
        // The calendar.
        let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", MCS_DAYSTATE, (240, 170));
        let style = |ctx: &ApiContext| ctx.shared.borrow().gui.window(mc).map(user::full_style).unwrap();
        let base = style(&ctx);
        user::set_style(&ctx, &mut program, mc, -16, (base & !MCS_DAYSTATE) | MCS_MULTISELECT | MCS_WEEKNUMBERS);
        assert_eq!(style(&ctx) & (MCS_DAYSTATE | MCS_MULTISELECT | MCS_WEEKNUMBERS), MCS_DAYSTATE | MCS_WEEKNUMBERS, "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETMAXSELCOUNT, 5, 0), 0, "{ptr_size}: still one day");
        assert!(crate::win32::monthcal::geometry(&ctx, mc, None).weeks > 0, "week numbers");
    }
}

/// #626: DTS_SHOWNONE: GDT_NONE takes no date (DTM_GETSYSTEMTIME
/// GDT_NONE); the check box (a click, Space) checks and unchecks it,
/// told as DTN_DATETIMECHANGE GDT_VALID or GDT_NONE;
/// DTM_GETDATETIMEPICKERINFO's stateCheck says it. Both layouts.
#[test]
fn a_pickers_check_box_says_whether_there_is_a_date() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", DTS_SHOWNONE, (200, 24));
        put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
        send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
        assert_eq!(send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, GDT_NONE, 0), 1, "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETSYSTEMTIME, 0, ST), GDT_NONE);
        let info = 0x7_7600;
        let x64 = ptr_size == 8;
        let _ = program.write_u32(info, DATETIMEPICKERINFO.size(x64));
        let state = |program: &mut Program| {
            send(&ctx, program, dtp, DTM_GETDATETIMEPICKERINFO, 0, info);
            crate::win32::x64::View::new(program, &DATETIMEPICKERINFO, info).get32(program, 2)
        };
        assert_eq!(state(&mut program), 0, "{ptr_size}: unchecked");
        let check = crate::win32::gdi::read_rect(&mut program, info + 4).unwrap();
        program.take();
        send(&ctx, &mut program, dtp, 0x0201, 0, at(check.left + 5, check.top + 5));
        assert_eq!(state(&mut program), 0x10, "{ptr_size}: STATE_SYSTEM_CHECKED");
        send(&ctx, &mut program, dtp, 0x0100, 0x20, 0);
        let seen: Vec<Seen> = program.take().into_iter().filter(|s| s.0 == -759).collect();
        assert_eq!(seen, vec![change("2026-12-17", 4), Seen(-759, 1, 0, None)], "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETSYSTEMTIME, 0, ST), GDT_NONE);
    }
}

/// #626: the drop-down: its button (or F4) shows a popup
/// SysMonthCal32 under the picker (DTM_GETMONTHCAL, DTN_DROPDOWN) on
/// the date, with the mouse; a day clicked is the date
/// (DTN_DATETIMECHANGE, its time kept), the calendar gone
/// (DTN_CLOSEUP); a click outside closes it with no change; while it
/// is down the arrows move its day and Enter picks it. Both layouts.
#[test]
fn a_pickers_calendar_drops_down() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", 0, (200, 24));
        put_st(&mut program, ST, [2026, 12, 0, 17, 9, 30, 0, 0]);
        send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
        user::set_focus(&ctx, &mut program, dtp);
        program.take();
        send(&ctx, &mut program, dtp, 0x0201, 0, at(195, 10));
        let mc = send(&ctx, &mut program, dtp, DTM_GETMONTHCAL, 0, 0);
        assert_ne!(mc, 0, "{ptr_size}");
        assert_eq!(program.take(), vec![Seen(-754, 0, 0, None)]);
        {
            let shared = ctx.shared.borrow();
            let window = shared.gui.window(mc).unwrap();
            assert_eq!((window.class.as_str(), window.style & 0x8080_0000, window.visible), ("SysMonthCal32", 0x8080_0000, true), "{ptr_size}");
            let (px, py) = user::window_screen_origin(&shared.gui, dtp);
            let picker = shared.gui.window(dtp).unwrap();
            let ((left, top, _, _), (_, client_height)) = (user::nc_insets(picker), user::client_size(picker));
            // (#918: 2 in from the client area's left, 1 under it.)
            assert_eq!((window.x, window.y), (px + left + 2, py + top + client_height + 1), "under the picker");
            assert_eq!(shared.gui.capture, mc, "it has the mouse");
        }
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETCURSEL, 0, ST), 1);
        assert_eq!(day4(&mut program, ST), [2026, 12, 4, 17]);
        // Thursday, December 24th: the fourth week's fifth day.
        let cell = crate::win32::monthcal::geometry(&ctx, mc, None).day_cell(0, 3, 4);
        let (x, y) = (cell.left + cell.width() / 2, cell.top + cell.height() / 2);
        send(&ctx, &mut program, mc, 0x0201, 0, at(x, y));
        send(&ctx, &mut program, mc, 0x0202, 0, at(x, y));
        assert_eq!(program.take(), vec![change("2026-12-24", 4), Seen(-753, 0, 0, None)], "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, dtp, DTM_GETMONTHCAL, 0, 0), 0);
        assert!(ctx.shared.borrow().gui.window(mc).is_none() && ctx.shared.borrow().gui.capture == 0, "{ptr_size}: gone");
        send(&ctx, &mut program, dtp, DTM_GETSYSTEMTIME, 0, ST);
        assert_eq!(get_st(&mut program, ST), [2026, 12, 4, 24, 9, 30, 0, 0], "{ptr_size}: the time kept");
        // Outside: closed, no change.
        send(&ctx, &mut program, dtp, 0x0100, 0x73, 0);
        let mc = send(&ctx, &mut program, dtp, DTM_GETMONTHCAL, 0, 0);
        send(&ctx, &mut program, mc, 0x0201, 0, at(-20, -5));
        assert_eq!(program.take(), vec![Seen(-754, 0, 0, None), Seen(-753, 0, 0, None)], "{ptr_size}");
        // Keys: Right a day on, Enter picks it.
        send(&ctx, &mut program, dtp, 0x0104, 0x28, 1 << 29);
        assert_ne!(send(&ctx, &mut program, dtp, DTM_GETMONTHCAL, 0, 0), 0, "{ptr_size}: Alt+Down");
        send(&ctx, &mut program, dtp, 0x0100, 0x27, 0);
        send(&ctx, &mut program, dtp, 0x0100, 0x0D, 0);
        assert_eq!(program.take(), vec![Seen(-754, 0, 0, None), change("2026-12-25", 5), Seen(-753, 0, 0, None)], "{ptr_size}");
        // DTM_CLOSEMONTHCAL.
        send(&ctx, &mut program, dtp, 0x0100, 0x73, 0);
        send(&ctx, &mut program, dtp, DTM_CLOSEMONTHCAL, 0, 0);
        assert_eq!(program.take(), vec![Seen(-754, 0, 0, None), Seen(-753, 0, 0, None)]);
    }
}

/// #626: X fields are the parent's: their width asked
/// (DTN_FORMATQUERY), their text (DTN_FORMAT, in szDisplay), their
/// keys (DTN_WMKEYDOWN, the date it leaves taken); DTS_APPCANPARSE:
/// F2 opens an edit with the text, Enter hands it to the parent
/// (DTN_USERSTRING), whose date is taken. Both layouts.
#[test]
fn a_pickers_callback_fields_and_typed_dates_are_the_parents() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, dtp) = program_control(ptr_size, "SysDateTimePick32", DTS_APPCANPARSE, (200, 24));
        put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
        send(&ctx, &mut program, dtp, DTM_SETSYSTEMTIME, 0, ST);
        program.write_bytes(0x7_7400, b"'Q 'XX\0").unwrap();
        program.take();
        send(&ctx, &mut program, dtp, DTM_SETFORMATA, 0, 0x7_7400);
        assert_eq!(title(&ctx, dtp), "Q <XX:2026>", "{ptr_size}");
        let seen = program.take();
        assert!(seen.iter().any(|s| matches!(s.0, -742 | -755) && s.3.as_deref() == Some("XX")), "{ptr_size}: {seen:?}");
        user::set_focus(&ctx, &mut program, dtp);
        program.take();
        send(&ctx, &mut program, dtp, 0x0100, 0x26, 0);
        assert_eq!(title(&ctx, dtp), "Q <XX:2027>", "{ptr_size}");
        let seen: Vec<Seen> = program.take().into_iter().filter(|s| matches!(s.0, -744 | -757 | -759)).collect();
        assert!(matches!(seen[0], Seen(-744 | -757, 0x26, ..)), "{ptr_size}: DTN_WMKEYDOWN with Up: {seen:?}");
        assert_eq!(seen.last(), Some(&change("2027-12-17", 5)));
        // F2.
        send(&ctx, &mut program, dtp, 0x0100, 0x71, 0);
        let edit = ctx.shared.borrow().gui.focus_hwnd;
        assert_eq!(ctx.shared.borrow().gui.window(edit).map(|w| (w.class.clone(), w.parent)), Some(("Edit".into(), dtp)), "{ptr_size}");
        ctx.shared.borrow_mut().gui.window_mut(edit).unwrap().text = b"next year".to_vec();
        program.take();
        send(&ctx, &mut program, edit, 0x0100, 0x0D, 0);
        let seen: Vec<Seen> = program.take().into_iter().filter(|s| matches!(s.0, -745 | -758 | -759)).collect();
        assert_eq!(seen.iter().map(|s| s.3.clone()).collect::<Vec<_>>(), vec![Some("next year".into()), Some("2028-12-17".into())], "{ptr_size}");
        assert!(ctx.shared.borrow().gui.window(edit).is_none());
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, dtp);
    }
}

/// #626: a month calendar's settings as Windows answers them (Wine's
/// tests): the colours (the old one back, ~0 past MCSC_TRAILINGTEXT);
/// MCM_SETCURSEL takes a date (its time kept, the day of the week
/// counted), not a month 13 or the year 10000; MCM_SETTODAY is 0;
/// the month delta (the months shown, MCM_SETMONTHDELTA the old one
/// set); one day without MCS_MULTISELECT; the first day of the week
/// (the locale's, LOWORD, and whether it was set); MCM_GETMONTHRANGE
/// (the month shown, or with the other months' days and their
/// months); MCM_GETMINREQRECT ten rows. Both layouts.
#[test]
fn a_month_calendars_settings() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", 0, (240, 170));
        let colour = |index| crate::win32::gfx::rgb_to_colorref(crate::win32::gdi::sys_color(index));
        let defaults: Vec<u32> = (0..6).map(|i| send(&ctx, &mut program, mc, MCM_GETCOLOR, i, 0)).collect();
        assert_eq!(defaults, vec![colour(5), colour(8), colour(2), colour(5), colour(5), colour(17)], "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETCOLOR, MCSC_TITLEBK, 0xFF), colour(2));
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETCOLOR, 6, 0), u32::MAX);
        put_st(&mut program, ST, [2000, 11, 0, 28, 10, 0, 0, 0]);
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST), 1, "{ptr_size}");
        put_st(&mut program, ST, [0; 8]);
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETCURSEL, 0, ST), 1);
        assert_eq!(get_st(&mut program, ST), [2000, 11, 2, 28, 10, 0, 0, 0], "{ptr_size}: a Tuesday at ten");
        for bad in [[2000, 13, 0, 1, 0, 0, 0, 0], [10000, 1, 0, 1, 0, 0, 0, 0], [2000, 2, 0, 30, 0, 0, 0, 0]] {
            put_st(&mut program, ST, bad);
            assert_eq!(send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST), 0, "{ptr_size}: {bad:?}");
        }
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETCURSEL, 0, 0), 0, "NULL");
        put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETTODAY, 0, ST), 0);
        put_st(&mut program, ST, [0; 8]);
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETTODAY, 0, ST), 1);
        assert_eq!(day4(&mut program, ST), [2026, 12, 0, 17], "{ptr_size}: as given");
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETMONTHDELTA, 0, 0), 1);
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETMONTHDELTA, 2, 0), 0);
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETMONTHDELTA, 3, 0), 2);
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETMAXSELCOUNT, 0, 0), 1);
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETMAXSELCOUNT, 5, 0), 0, "{ptr_size}: not MCS_MULTISELECT");
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETFIRSTDAYOFWEEK, 0, 0), 6, "{ptr_size}: Sunday, the locale's");
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETFIRSTDAYOFWEEK, 0, 0), 6);
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETFIRSTDAYOFWEEK, 0, 0), 1 << 16);
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETFIRSTDAYOFWEEK, 0, 7), 1 << 16);
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETFIRSTDAYOFWEEK, 0, 0), 6 | 1 << 16, "past Sunday: Sunday");
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETFIRSTDAYOFWEEK, 0, u32::MAX), 6 | 1 << 16);
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETFIRSTDAYOFWEEK, 0, 0), 6);
        let range = 0x7_7300;
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETMONTHRANGE, GMR_VISIBLE, range), 1, "{ptr_size}");
        assert_eq!((day4(&mut program, range), day4(&mut program, range + 16)), ([2000, 11, 3, 1], [2000, 11, 4, 30]));
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETMONTHRANGE, GMR_DAYSTATE, range), 3);
        assert_eq!((day4(&mut program, range), day4(&mut program, range + 16)), ([2000, 10, 0, 29], [2000, 12, 6, 9]), "{ptr_size}: six weeks");
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETMONTHRANGE, GMR_VISIBLE, 0), 1, "a NULL array");
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETMINREQRECT, 0, range), 1);
        let g = crate::win32::monthcal::geometry(&ctx, mc, None);
        let row = ListFont::of(&ctx, mc).text_height();
        assert_eq!(crate::win32::gdi::read_rect(&mut program, range), Some(crate::win32::gfx::Rect::new(0, 0, 7 * g.cell.0, 10 * row)), "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETCALENDARCOUNT, 0, 0), 1);
        assert_eq!(send(&ctx, &mut program, mc, MCM_SIZERECTTOMIN, 0, 0), 0);
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETCALENDARBORDER, 1, 9), 0);
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETCALENDARBORDER, 0, 0), 9);
        assert_eq!(program.take(), vec![], "{ptr_size}");
    }
}

/// #626: MCM_HITTEST: a size short of MCHITTESTINFO_V1_SIZE fails
/// (~0); the title, its arrows, a day (with its date, a trailing one
/// MCHT_CALENDARDATEPREV), a day's name, "Today:"; the Vista fields
/// (the part's rectangle, row, column) for a full size. Both layouts.
#[test]
fn a_month_calendar_is_hit_tested() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", 0, (240, 170));
        put_st(&mut program, ST, [2000, 11, 0, 28, 0, 0, 0, 0]);
        send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST);
        let info = 0x7_7800;
        let hit = |program: &mut Program, size: u32, x: i32, y: i32| {
            let _ = program.write_bytes(info, &[0; 60]);
            let _ = program.write_u32(info, size);
            let _ = program.write_u32(info + 4, x as u32);
            let _ = program.write_u32(info + 8, y as u32);
            send(&ctx, program, mc, MCM_HITTEST, 0, info)
        };
        assert_eq!(hit(&mut program, 8, 1, 1), u32::MAX, "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, mc, MCM_HITTEST, 0, 0), u32::MAX);
        let g = crate::win32::monthcal::geometry(&ctx, mc, None);
        let t = g.title(0);
        assert_eq!(hit(&mut program, MCHITTESTINFO_V1_SIZE, t.left + 2, t.top + 1), MCHT_TITLE, "{ptr_size}");
        let prev = g.prev_button();
        assert_eq!(hit(&mut program, 32, prev.left + 2, prev.top + 2), MCHT_TITLEBTNPREV);
        let next = g.next_button();
        assert_eq!(hit(&mut program, 32, next.left + 2, next.top + 2), MCHT_TITLEBTNNEXT);
        let day = g.day_cell(0, 4, 2);
        assert_eq!(hit(&mut program, 60, day.left + 3, day.top + 3), MCHT_CALENDARDATE, "{ptr_size}");
        assert_eq!(day4(&mut program, info + 16), [2000, 11, 2, 28], "the 28th, a Tuesday");
        assert_eq!(crate::win32::gdi::read_rect(&mut program, info + 32), Some(day), "{ptr_size}: rc");
        assert_eq!((program.read_u32(info + 52).unwrap(), program.read_u32(info + 56).unwrap()), (4, 2), "row, column");
        let trailing = g.day_cell(0, 0, 0);
        assert_eq!(hit(&mut program, 32, trailing.left + 3, trailing.top + 3), MCHT_CALENDARDATEPREV, "{ptr_size}: October 29th");
        assert_eq!(day4(&mut program, info + 16), [2000, 10, 0, 29]);
        let names = g.day_cell(0, -1, 3);
        assert_eq!(hit(&mut program, 32, names.left + 3, names.top + 3), MCHT_CALENDARDAY);
        let today = g.today_rect().unwrap();
        assert_eq!(hit(&mut program, 32, today.left + 20, today.top + 3), MCHT_TODAYLINK, "{ptr_size}");
    }
}

/// #626: a click on a day: nothing told on the button going down, then
/// MCN_SELCHANGE and MCN_SELECT as it goes up (Wine's tests); the
/// arrows show the months before and after, the selection with them
/// (MCN_SELCHANGE); "Today:" picks today; Right and Enter. With
/// MCS_MULTISELECT (up to 7 days at first) the range follows the
/// pointer, told as it goes, MCN_SELECT at the end; MCM_SETSELRANGE
/// swaps, and fails past the most days. Both layouts.
#[test]
fn a_month_calendars_days_are_picked() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", 0, (240, 170));
        put_st(&mut program, ST, [2000, 11, 0, 28, 0, 0, 0, 0]);
        send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST);
        let g = crate::win32::monthcal::geometry(&ctx, mc, None);
        let centre = |r: crate::win32::gfx::Rect| at(r.left + r.width() / 2, r.top + r.height() / 2);
        send(&ctx, &mut program, mc, 0x0201, 0, centre(g.day_cell(0, 1, 3)));
        assert_eq!(program.take(), vec![], "{ptr_size}: nothing yet");
        send(&ctx, &mut program, mc, 0x0202, 0, centre(g.day_cell(0, 1, 3)));
        let sel = |date: &str| Some(format!("{date}..{date}"));
        assert_eq!(program.take(), vec![Seen(-749, 0, 0, sel("2000-11-08")), Seen(-746, 0, 0, sel("2000-11-08"))], "{ptr_size}");
        send(&ctx, &mut program, mc, 0x0201, 0, centre(g.next_button()));
        send(&ctx, &mut program, mc, 0x0202, 0, centre(g.next_button()));
        assert_eq!(program.take(), vec![Seen(-749, 0, 0, sel("2000-12-08"))], "{ptr_size}: the next month");
        put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
        send(&ctx, &mut program, mc, MCM_SETTODAY, 0, ST);
        send(&ctx, &mut program, mc, 0x0201, 0, centre(g.today_rect().unwrap()));
        send(&ctx, &mut program, mc, 0x0202, 0, centre(g.today_rect().unwrap()));
        assert_eq!(program.take(), vec![Seen(-749, 0, 0, sel("2026-12-17")), Seen(-746, 0, 0, sel("2026-12-17"))], "{ptr_size}: today");
        send(&ctx, &mut program, mc, 0x0100, 0x27, 0);
        send(&ctx, &mut program, mc, 0x0100, 0x0D, 0);
        assert_eq!(program.take(), vec![Seen(-749, 0, 0, sel("2026-12-18")), Seen(-746, 0, 0, sel("2026-12-18"))]);
        // MCS_MULTISELECT.
        let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", MCS_MULTISELECT, (240, 170));
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETMAXSELCOUNT, 0, 0), 7, "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETMAXSELCOUNT, 0, 0), 0);
        let range = 0x7_7300;
        put_st(&mut program, range, [2000, 11, 0, 10, 0, 0, 0, 0]);
        put_st(&mut program, range + 16, [2000, 11, 0, 8, 0, 0, 0, 0]);
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETSELRANGE, 0, range), 1);
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETSELRANGE, 0, range), 1);
        assert_eq!((day4(&mut program, range), day4(&mut program, range + 16)), ([2000, 11, 3, 8], [2000, 11, 5, 10]), "{ptr_size}: swapped");
        put_st(&mut program, range + 16, [2000, 11, 0, 30, 0, 0, 0, 0]);
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETSELRANGE, 0, range), 0, "more than 7 days");
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETCURSEL, 0, ST), 0, "MCS_MULTISELECT has a range");
        program.take();
        let g = crate::win32::monthcal::geometry(&ctx, mc, None);
        send(&ctx, &mut program, mc, 0x0201, 0, centre(g.day_cell(0, 2, 1)));
        send(&ctx, &mut program, mc, 0x0200, 1, centre(g.day_cell(0, 2, 3)));
        send(&ctx, &mut program, mc, 0x0202, 0, centre(g.day_cell(0, 2, 3)));
        let range = |a: &str, b: &str| Some(format!("{a}..{b}"));
        assert_eq!(program.take(), vec![Seen(-749, 0, 0, range("2000-11-13", "2000-11-13")), Seen(-749, 0, 0, range("2000-11-13", "2000-11-15")), Seen(-746, 0, 0, range("2000-11-13", "2000-11-15"))], "{ptr_size}");
    }
}

/// #626: MCS_DAYSTATE: the parent is asked which days are bold
/// (MCN_GETDAYSTATE: the month before the one shown, three months,
/// into a buffer the control gives) at creation and when the months
/// change; MCM_SETDAYSTATE takes as many months alone. Both layouts.
#[test]
fn a_month_calendar_asks_for_its_bold_days() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        user::destroy_window(&ctx, &mut program, list);
        program.take();
        let params = user::CreateParams { class: "SysMonthCal32".into(), style: 0x5000_0000 | MCS_DAYSTATE, parent: PARENT, width: 240, height: 170, ..Default::default() };
        let mc = user::create_window(&ctx, &mut program, params);
        let today = crate::win32::monthcal::local_today();
        let before = crate::win32::clock::calendar::Date { year: i64::from(today[0]), month: i64::from(today[1]), day: 1 }.add_months(-1);
        let asked = program.take();
        assert_eq!(asked.iter().filter(|s| s.0 == -747).count(), 1, "{ptr_size}: {asked:?}");
        assert_eq!(asked.iter().find(|s| s.0 == -747).unwrap().1, 3);
        assert_eq!(asked.iter().find(|s| s.0 == -747).unwrap().3, Some(format!("{:04}-{:02}-01", before.year, before.month)));
        assert_eq!(crate::win32::monthcal::with_cal(&ctx, mc, |c| c.day_states.clone()), vec![1 << 4; 3], "{ptr_size}: kept");
        put_st(&mut program, ST, [2000, 11, 0, 28, 0, 0, 0, 0]);
        send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST);
        let asked: Vec<Seen> = program.take().into_iter().filter(|s| s.0 == -747).collect();
        assert_eq!(asked, vec![Seen(-747, 3, 0, Some("2000-10-01".into()))], "{ptr_size}: another month");
        let states = 0x7_7900;
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETDAYSTATE, 3, states), 1);
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETDAYSTATE, 2, states), 0, "{ptr_size}: not the months shown");
    }
}

/// #626: a larger month calendar shows as many months as fit, side by
/// side (MCM_GETCALENDARCOUNT, MCM_GETMONTHRANGE), the selection's
/// month first; it is painted (its title, its days). Both layouts.
#[test]
fn a_month_calendar_shows_as_many_months_as_fit() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", 0, (240, 170));
        if let Some(window) = ctx.shared.borrow_mut().gui.window_mut(PARENT) {
            (window.width, window.height) = (1000, 700);
        }
        let g = crate::win32::monthcal::geometry(&ctx, mc, None);
        user::set_window_pos(&ctx, &mut program, mc, 0, 0, 0, 2 * g.month.0 + 6, g.month.1 + g.today, 0x4 | 0x10 | 0x2);
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETCALENDARCOUNT, 0, 0), 2, "{ptr_size}");
        put_st(&mut program, ST, [2000, 11, 0, 28, 0, 0, 0, 0]);
        send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST);
        let range = 0x7_7300;
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETMONTHRANGE, GMR_VISIBLE, range), 2);
        assert_eq!((day4(&mut program, range), day4(&mut program, range + 16)), ([2000, 11, 3, 1], [2000, 12, 0, 31]), "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETMONTHRANGE, GMR_DAYSTATE, range), 4);
        assert_eq!((day4(&mut program, range), day4(&mut program, range + 16)), ([2000, 10, 0, 29], [2001, 1, 6, 6]), "Wine's numbers");
        month_cal_proc(&ctx, &mut program, mc, 0x000F, 0, 0);
        let g = crate::win32::monthcal::geometry(&ctx, mc, None);
        assert!(dark_pixels(&ctx, mc, g.title(1)) > 20, "{ptr_size}: December's title");
        assert!(dark_pixels(&ctx, mc, g.day_cell(1, 2, 3)) > 3, "a day");
    }
}

/// #626: a date filter (HDFT_ISDATE) is edited with a date picker over
/// its cell (the filter's date, its month picked): digits typed move
/// field to field; each date is taken when the timeout is up
/// (N_FILTERCHANGE); Enter keeps the last one, Escape drops the
/// change; HDM_GETITEM gives the SYSTEMTIME. Both layouts.
#[test]
fn a_date_filter_is_picked_with_a_date_picker() {
    use crate::win32::header::*;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_FILTERBAR);
        let h = ListFont::of(&ctx, list).header_height();
        with_header(&ctx, header, |hd| hd.items[0].filter = Filter { kind: HDFT_ISDATE, date: [2026, 12, 4, 17, 0, 0, 0, 0], ..Filter::default() });
        send(&ctx, &mut program, header, 0x0201, 0, at(50, h + 3));
        let picker = with_header(&ctx, header, |hd| hd.filter_edit).expect("a picker").hwnd;
        assert_eq!(ctx.shared.borrow().gui.window(picker).map(|w| (w.class.clone(), w.title.clone(), w.parent)), Some(("SysDateTimePick32".into(), "12/17/2026".into(), header)), "{ptr_size}");
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, picker);
        assert_eq!(program.take(), vec![Seen(N_BEGINFILTEREDIT, 0, -1, None)]);
        for ch in ['0', '1'] {
            send(&ctx, &mut program, picker, 0x0102, ch as u32, 0);
        }
        header_proc(&ctx, &mut program, header, 0x0113, 0x4846, 0);
        assert_eq!(program.take(), vec![Seen(N_FILTERCHANGE, 0, -1, None)], "{ptr_size}: January 17th");
        for ch in ['0', '5', '2', '0', '2', '7'] {
            send(&ctx, &mut program, picker, 0x0102, ch as u32, 0);
        }
        send(&ctx, &mut program, picker, 0x0100, 0x0D, 0);
        assert_eq!(program.take(), vec![Seen(N_FILTERCHANGE, 0, -1, None), Seen(N_ENDFILTEREDIT, 0, -1, None)], "{ptr_size}");
        assert!(ctx.shared.borrow().gui.window(picker).is_none(), "gone");
        let (item, date) = (0x7_1000, 0x7_1100);
        let hditem = crate::win32::x64::View::new(&program, &HDITEM, item);
        for (field, value) in [(0, HDI_FILTER), (9, 0), (10, date)] {
            hditem.set(&mut program, field, value);
        }
        assert_eq!(send(&ctx, &mut program, header, HDM_GETITEMW, 0, item), 1);
        let words: Vec<u16> = program.read_bytes(date, 16).unwrap().chunks(2).map(|w| u16::from_le_bytes([w[0], w[1]])).collect();
        assert_eq!((hditem.get32(&mut program, 9), words), (HDFT_ISDATE, vec![2027, 1, 2, 5, 0, 0, 0, 0]), "{ptr_size}: a Tuesday");
        // Escape: the change dropped.
        send(&ctx, &mut program, header, 0x0201, 0, at(50, h + 3));
        let picker = with_header(&ctx, header, |hd| hd.filter_edit).unwrap().hwnd;
        send(&ctx, &mut program, picker, 0x0100, 0x26, 0);
        send(&ctx, &mut program, picker, 0x0100, 0x1B, 0);
        assert_eq!(program.take(), vec![Seen(N_BEGINFILTEREDIT, 0, -1, None), Seen(N_ENDFILTEREDIT, 0, -1, None)], "{ptr_size}");
        // No date: today's, and a click on its calendar's day is taken.
        with_header(&ctx, header, |hd| hd.items[0].filter = Filter { kind: HDFT_ISDATE | HDFT_HASNOVALUE, ..Filter::default() });
        send(&ctx, &mut program, header, 0x0201, 0, at(50, h + 3));
        let picker = with_header(&ctx, header, |hd| hd.filter_edit).unwrap().hwnd;
        send(&ctx, &mut program, picker, 0x0100, 0x73, 0);
        let mc = send(&ctx, &mut program, picker, DTM_GETMONTHCAL, 0, 0);
        assert_ne!(mc, 0, "{ptr_size}: F4");
        let cell = crate::win32::monthcal::geometry(&ctx, mc, None).day_cell(0, 2, 3);
        send(&ctx, &mut program, mc, 0x0201, 0, at(cell.left + 4, cell.top + 4));
        send(&ctx, &mut program, mc, 0x0202, 0, at(cell.left + 4, cell.top + 4));
        send(&ctx, &mut program, picker, 0x0100, 0x0D, 0);
        assert_eq!(program.take(), vec![Seen(N_BEGINFILTEREDIT, 0, -1, None), Seen(N_FILTERCHANGE, 0, -1, None), Seen(N_ENDFILTEREDIT, 0, -1, None)], "{ptr_size}");
        assert_eq!(with_header(&ctx, header, |hd| hd.items[0].filter.kind), HDFT_ISDATE, "a date now");
    }
}
