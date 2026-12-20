#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── The month calendar's views (#633) ──

/// #633: MCM_SETCURRENTVIEW (MCMV_YEAR to MCMV_CENTURY; another
/// fails) and MCM_GETCURRENTVIEW; MCN_VIEWCHANGE (the old view and
/// the new) each time it is another. A click on the title zooms out
/// (the month's year, the decade, the century; no further), on a
/// cell back in (a decade, a year, a month); the arrows go by years
/// in the year view; the hit test finds a view's cells (the first
/// day theirs, a decade's years outside it MCHT_CALENDARDATEPREV and
/// NEXT). Both layouts.
#[test]
fn a_month_calendar_zooms_out_and_in() {
    use crate::win32::monthcal::{MCM_GETCURRENTVIEW, MCM_SETCURRENTVIEW, MCMV_CENTURY, MCMV_DECADE, MCMV_MONTH, MCMV_YEAR, MCHT_CALENDARDATENEXT};
    const VIEWCHANGE: i32 = -750;
    for ptr_size in [4, 8] {
        let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", 0, (240, 170));
        put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
        send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST);
        program.take();
        let g = crate::win32::monthcal::geometry(&ctx, mc, None);
        let view = |program: &mut Program| send(&ctx, program, mc, MCM_GETCURRENTVIEW, 0, 0);
        let header = |program: &mut Program| grid_name(&ctx, program, mc, crate::win32::monthcal::MCGIP_CALENDARHEADER, 0, 0, 0);
        assert_eq!((view(&mut program), header(&mut program)), (MCMV_MONTH, "December 2026".to_string()), "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETCURRENTVIEW, 0, 4), 0);
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETCURRENTVIEW, 0, MCMV_YEAR), 1);
        assert_eq!((view(&mut program), header(&mut program)), (MCMV_YEAR, "2026".to_string()));
        assert_eq!(program.take(), vec![Seen(VIEWCHANGE, 0, 1, None)], "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, mc, MCM_SETCURRENTVIEW, 0, MCMV_YEAR), 1);
        assert_eq!(program.take(), vec![], "the same: not told");
        let t = g.title(0);
        let title = at(t.left + t.width() / 2, t.top + 4);
        let click = |program: &mut Program, point: u32| {
            send(&ctx, program, mc, 0x0201, 0, point);
            send(&ctx, program, mc, 0x0202, 0, point);
        };
        click(&mut program, title);
        assert_eq!((view(&mut program), header(&mut program)), (MCMV_DECADE, "2020-2029".to_string()), "{ptr_size}");
        click(&mut program, title);
        assert_eq!((view(&mut program), header(&mut program)), (MCMV_CENTURY, "2000-2099".to_string()));
        click(&mut program, title);
        assert_eq!(view(&mut program), MCMV_CENTURY, "no further");
        assert_eq!(program.take(), vec![Seen(VIEWCHANGE, 1, 2, None), Seen(VIEWCHANGE, 2, 3, None)], "{ptr_size}");
        let cell = |k: i64| {
            let r = g.view_cell(0, k);
            at(r.left + r.width() / 2, r.top + r.height() / 2)
        };
        // The century's fourth cell: the 2020s.
        click(&mut program, cell(3));
        assert_eq!((view(&mut program), header(&mut program)), (MCMV_DECADE, "2020-2029".to_string()), "{ptr_size}");
        // The hit test: 2019 before the decade, 2030 after it.
        let info = 0x7_7800;
        let hit = |program: &mut Program, point: u32| {
            let _ = program.write_u32(info, MCHITTESTINFO_V1_SIZE);
            let _ = program.write_u32(info + 4, point & 0xFFFF);
            let _ = program.write_u32(info + 8, point >> 16);
            let code = send(&ctx, program, mc, MCM_HITTEST, 0, info);
            (code, day4(program, info + 16))
        };
        assert_eq!(hit(&mut program, cell(0)), (MCHT_CALENDARDATEPREV, [2019, 1, 2, 1]), "{ptr_size}");
        assert_eq!(hit(&mut program, cell(11)), (MCHT_CALENDARDATENEXT, [2030, 1, 2, 1]));
        assert_eq!(hit(&mut program, cell(7)).0, MCHT_CALENDARDATE);
        click(&mut program, cell(7));
        assert_eq!((view(&mut program), header(&mut program)), (MCMV_YEAR, "2026".to_string()), "{ptr_size}");
        // The arrows: a year on, and back.
        let next = g.next_button();
        click(&mut program, at(next.left + 2, next.top + 2));
        assert_eq!(header(&mut program), "2027", "{ptr_size}");
        let prev = g.prev_button();
        click(&mut program, at(prev.left + 2, prev.top + 2));
        assert_eq!(header(&mut program), "2026");
        // December: the month view, the selection kept.
        click(&mut program, cell(11));
        assert_eq!((view(&mut program), header(&mut program)), (MCMV_MONTH, "December 2026".to_string()), "{ptr_size}");
        assert_eq!(program.take(), vec![Seen(VIEWCHANGE, 3, 2, None), Seen(VIEWCHANGE, 2, 1, None), Seen(VIEWCHANGE, 1, 0, None)], "{ptr_size}");
        send(&ctx, &mut program, mc, MCM_GETCURSEL, 0, ST);
        assert_eq!(day4(&mut program, ST), [2026, 12, 4, 17]);
        // MCM_SETCURRENTVIEW back to the month: the selection's.
        send(&ctx, &mut program, mc, MCM_SETCURRENTVIEW, 0, MCMV_DECADE);
        send(&ctx, &mut program, mc, MCM_SETCURRENTVIEW, 0, MCMV_MONTH);
        assert_eq!(header(&mut program), "December 2026", "{ptr_size}");
        month_cal_proc(&ctx, &mut program, mc, 0x000F, 0, 0);
    }
}

/// #643: the keyboard in the year, decade and century views:
/// Ctrl+Up zooms out (from the month view to the selection's year);
/// the arrows move the cell it is on (Left and Right one, Up and Down
/// a row of four), the calendar following it into the next or last
/// year; Home and End go to the period's first and last cell; PageUp
/// and PageDown a year, decade or century (Ctrl: as many as shown);
/// Enter and Ctrl+Down zoom in on the cell; a cell past
/// MCM_SETRANGE's limit is not gone to. The cell is drawn as
/// selected; the selection itself stays. Both layouts.
#[test]
fn a_month_calendars_views_go_by_the_keyboard() {
    use crate::win32::monthcal::{MCM_GETCURRENTVIEW, MCM_SETRANGE, MCMV_CENTURY, MCMV_DECADE, MCMV_MONTH, MCMV_YEAR};
    const VIEWCHANGE: i32 = -750;
    for ptr_size in [4, 8] {
        let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", 0, (240, 170));
        put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
        send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST);
        program.take();
        let view = |program: &mut Program| send(&ctx, program, mc, MCM_GETCURRENTVIEW, 0, 0);
        let header = |program: &mut Program| grid_name(&ctx, program, mc, crate::win32::monthcal::MCGIP_CALENDARHEADER, 0, 0, 0);
        let focus = || crate::win32::monthcal::with_cal(&ctx, mc, |c| c.view_focus(1));
        let ymd = |d: crate::win32::clock::calendar::Date| (d.year, d.month);
        let ctrl = |on: bool| ctx.shared.borrow_mut().gui.keys[0x11] = if on { 0x80 } else { 0 };
        let key = |program: &mut Program, vk: u32| {
            send(&ctx, program, mc, 0x0100, vk, 0);
        };
        let ctrl_key = |program: &mut Program, vk: u32| {
            ctrl(true);
            key(program, vk);
            ctrl(false);
        };
        // Out to the year: December 2026's cell.
        ctrl_key(&mut program, 0x26);
        assert_eq!((view(&mut program), header(&mut program), ymd(focus())), (MCMV_YEAR, "2026".to_string(), (2026, 12)), "{ptr_size}");
        key(&mut program, 0x27);
        assert_eq!((header(&mut program), ymd(focus())), ("2027".to_string(), (2027, 1)), "{ptr_size}: Right, into the next year");
        key(&mut program, 0x25);
        assert_eq!((header(&mut program), ymd(focus())), ("2026".to_string(), (2026, 12)));
        key(&mut program, 0x26);
        assert_eq!(ymd(focus()), (2026, 8), "{ptr_size}: Up, a row of four");
        key(&mut program, 0x28);
        assert_eq!(ymd(focus()), (2026, 12));
        key(&mut program, 0x24);
        assert_eq!(ymd(focus()), (2026, 1), "{ptr_size}: Home");
        key(&mut program, 0x23);
        assert_eq!(ymd(focus()), (2026, 12), "End");
        key(&mut program, 0x21);
        assert_eq!((header(&mut program), ymd(focus())), ("2025".to_string(), (2025, 12)), "{ptr_size}: PageUp");
        key(&mut program, 0x22);
        assert_eq!((header(&mut program), ymd(focus())), ("2026".to_string(), (2026, 12)));
        // Drawn as selected: August's cell after Up, not December's.
        key(&mut program, 0x26);
        month_cal_proc(&ctx, &mut program, mc, 0x000F, 0, 0);
        let g = crate::win32::monthcal::geometry(&ctx, mc, None);
        let (aug, dec) = (g.view_cell(0, 7), g.view_cell(0, 11));
        assert_eq!(list_pixel(&ctx, mc, aug.left + 2, aug.top + 2), 0xCCE8FF, "{ptr_size}");
        assert_ne!(list_pixel(&ctx, mc, dec.left + 2, dec.top + 2), 0xCCE8FF);
        // Enter: August 2026, the selection kept.
        key(&mut program, 0x0D);
        assert_eq!((view(&mut program), header(&mut program)), (MCMV_MONTH, "August 2026".to_string()), "{ptr_size}");
        send(&ctx, &mut program, mc, MCM_GETCURSEL, 0, ST);
        assert_eq!(day4(&mut program, ST), [2026, 12, 4, 17]);
        // The decade: ten years, Right past 2029 to the next.
        ctrl_key(&mut program, 0x26);
        ctrl_key(&mut program, 0x26);
        assert_eq!((view(&mut program), header(&mut program), focus().year), (MCMV_DECADE, "2020-2029".to_string(), 2026), "{ptr_size}");
        key(&mut program, 0x28);
        assert_eq!((header(&mut program), focus().year), ("2030-2039".to_string(), 2030), "{ptr_size}: Down, four years");
        key(&mut program, 0x23);
        assert_eq!(focus().year, 2039, "End");
        key(&mut program, 0x24);
        assert_eq!(focus().year, 2030, "{ptr_size}: Home");
        key(&mut program, 0x21);
        assert_eq!((header(&mut program), focus().year), ("2020-2029".to_string(), 2020), "PageUp: a decade");
        // The century: decades; PageDown a century.
        ctrl_key(&mut program, 0x26);
        assert_eq!((view(&mut program), header(&mut program), focus().year), (MCMV_CENTURY, "2000-2099".to_string(), 2020), "{ptr_size}");
        key(&mut program, 0x27);
        assert_eq!(focus().year, 2030);
        ctrl_key(&mut program, 0x22);
        assert_eq!((header(&mut program), focus().year), ("2100-2199".to_string(), 2130), "{ptr_size}: Ctrl+PageDown, as many as shown");
        // Ctrl+Down: in on the 2130s.
        ctrl_key(&mut program, 0x28);
        assert_eq!((view(&mut program), header(&mut program)), (MCMV_DECADE, "2130-2139".to_string()), "{ptr_size}");
        assert_eq!(
            program.take(),
            vec![Seen(VIEWCHANGE, 0, 1, None), Seen(VIEWCHANGE, 1, 0, None), Seen(VIEWCHANGE, 0, 1, None), Seen(VIEWCHANGE, 1, 2, None), Seen(VIEWCHANGE, 2, 3, None), Seen(VIEWCHANGE, 3, 2, None)],
            "{ptr_size}: no selection changes"
        );
        // The selection not shown: the first cell's.
        assert_eq!(focus().year, 2130, "{ptr_size}");
        // The limit: nothing after 2131.
        put_st(&mut program, ST + 16, [2131, 6, 0, 1, 0, 0, 0, 0]);
        send(&ctx, &mut program, mc, MCM_SETRANGE, 2, ST);
        key(&mut program, 0x24);
        key(&mut program, 0x27);
        assert_eq!(focus().year, 2131, "{ptr_size}");
        key(&mut program, 0x27);
        assert_eq!(focus().year, 2131, "{ptr_size}: past the limit");
        key(&mut program, 0x22);
        assert_eq!((header(&mut program), focus().year), ("2130-2139".to_string(), 2131));
    }
}

/// MCM_GETCALENDARGRIDINFO's name of a part (MCGIF_NAME), "" when
/// it fails.
fn grid_name(ctx: &ApiContext, program: &mut Program, mc: u32, part: u32, calendar: i32, row: i32, col: i32) -> String {
    let (info, name) = (0x7_7900, 0x7_7A80);
    let x64 = program.ptr_size() == 8;
    let layout = &crate::win32::monthcal::MCGRIDINFO;
    program.write_bytes(info, &vec![0; layout.size(x64) as usize]).unwrap();
    let view = crate::win32::x64::View::new(program, layout, info);
    for (field, value) in [(0, layout.size(x64)), (1, part), (2, crate::win32::monthcal::MCGIF_NAME), (3, calendar as u32), (4, row as u32), (5, col as u32), (10, name), (11, 32)] {
        view.set(program, field, value);
    }
    if send(ctx, program, mc, crate::win32::monthcal::MCM_GETCALENDARGRIDINFO, 0, info) == 0 {
        return String::new();
    }
    crate::win32::nt6::read_text(program, name, true)
}

/// #633: MCM_GETCALENDARGRIDINFO: a cbSize not MCGRIDINFO's fails;
/// the control's rectangle and days, a calendar's title, a cell's
/// day, rectangle, name and whether it is selected; the days' names
/// (row -1); a row; the arrows; in the year view a month's cell. A
/// part there is not fails. Both layouts.
#[test]
fn a_month_calendar_says_where_its_parts_are() {
    use crate::win32::monthcal::*;
    for ptr_size in [4, 8] {
        let (ctx, mut program, mc) = program_control(ptr_size, "SysMonthCal32", 0, (240, 170));
        put_st(&mut program, ST, [2026, 12, 0, 17, 0, 0, 0, 0]);
        send(&ctx, &mut program, mc, MCM_SETCURSEL, 0, ST);
        let g = geometry(&ctx, mc, None);
        let x64 = ptr_size == 8;
        assert_eq!(MCGRIDINFO.size(x64), if x64 { 96 } else { 84 });
        let info = 0x7_7900;
        let ask = |program: &mut Program, part: u32, row: i32, col: i32| {
            program.write_bytes(info, &vec![0; MCGRIDINFO.size(x64) as usize]).unwrap();
            let view = crate::win32::x64::View::new(program, &MCGRIDINFO, info);
            for (field, value) in [(0, MCGRIDINFO.size(x64)), (1, part), (2, MCGIF_DATE | MCGIF_RECT), (4, row as u32), (5, col as u32)] {
                view.set(program, field, value);
            }
            let ok = send(&ctx, program, mc, MCM_GETCALENDARGRIDINFO, 0, info);
            let rect = crate::win32::gdi::read_rect(program, view.at(9)).unwrap();
            (ok, day4(program, view.at(7)), day4(program, view.at(8)), rect, view.get32(program, 6))
        };
        let _ = program.write_u32(info, 12);
        assert_eq!(send(&ctx, &mut program, mc, MCM_GETCALENDARGRIDINFO, 0, info), 0, "{ptr_size}: cbSize");
        let control = ask(&mut program, MCGIP_CALENDARCONTROL, 0, 0);
        assert_eq!((control.0, control.1, control.2, control.3), (1, [2026, 12, 2, 1], [2026, 12, 4, 31], crate::win32::gfx::Rect::new(0, 0, 240, 170)), "{ptr_size}");
        // The third week's Thursday: the 17th, selected.
        let cell = ask(&mut program, MCGIP_CALENDARCELL, 2, 4);
        assert_eq!((cell.0, cell.1, cell.3, cell.4), (1, [2026, 12, 4, 17], g.day_cell(0, 2, 4), 1), "{ptr_size}");
        assert_eq!(ask(&mut program, MCGIP_CALENDARCELL, 2, 3).4, 0, "not selected");
        assert_eq!(grid_name(&ctx, &mut program, mc, MCGIP_CALENDARCELL, 0, 2, 4), "17");
        assert_eq!(grid_name(&ctx, &mut program, mc, MCGIP_CALENDARCELL, 0, -1, 0), "Su", "{ptr_size}: the days' names");
        let row = ask(&mut program, MCGIP_CALENDARROW, 0, 0);
        assert_eq!((row.1, row.2), ([2026, 11, 0, 29], [2026, 12, 6, 5]), "{ptr_size}: the first week");
        assert_eq!(ask(&mut program, MCGIP_NEXT, 0, 0).3, g.next_button());
        assert_eq!(ask(&mut program, MCGIP_CALENDARCELL, 6, 0).0, 0, "{ptr_size}: no seventh week");
        assert_eq!(ask(&mut program, MCGIP_CALENDARROW, 0, 0).0, 1);
        assert_eq!(grid_name(&ctx, &mut program, mc, MCGIP_CALENDAR, 1, 0, 0), "", "no second calendar");
        send(&ctx, &mut program, mc, MCM_SETCURRENTVIEW, 0, MCMV_YEAR);
        let march = ask(&mut program, MCGIP_CALENDARCELL, 0, 2);
        assert_eq!((march.1, march.2, march.3, march.4), ([2026, 3, 0, 1], [2026, 3, 2, 31], g.view_cell(0, 2), 0), "{ptr_size}");
        assert_eq!(ask(&mut program, MCGIP_CALENDARCELL, 2, 3).4, 1, "December selected");
        assert_eq!(grid_name(&ctx, &mut program, mc, MCGIP_CALENDARCELL, 0, 0, 2), "Mar", "{ptr_size}");
    }
}
