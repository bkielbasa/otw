//! #1802: the shell's windows at the screen's scale: Settings and its
//! pages, the Task Manager, the folder window and the shell's dialogs.
//! Each is laid out at 100 % and drawn through a zoom: on the screen it is
//! the scale's size, on the screen at 150 % on a small one too, and a
//! click on the last pixel drawn of a part finds that part.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::shell::panel::Scale;
use crate::shell::settings::{Section, SECTIONS};
use crate::win32::dpi;
use crate::win32::user::Zoom;

const SCREEN: (i32, i32) = (1920, 1080);
const SCALES: [(u32, i32); 2] = [(120, 125), (144, 150)];

fn scaled(tag: &str, at: u32, screen: (i32, i32)) -> Fixture {
    let mut f = fixture(tag);
    dpi::set_shell_dpi(at);
    f.shell.set_screen(screen.0, screen.1);
    f
}

fn inside(r: Rect, outer: Rect) -> bool {
    r.left >= outer.left && r.top >= outer.top && r.right <= outer.right && r.bottom <= outer.bottom
}

fn work(screen: (i32, i32)) -> Rect {
    Rect::new(0, 0, screen.0, screen.1 - taskbar_height())
}

fn last_pixel(r: Rect) -> (i32, i32) {
    (r.right - 1, r.bottom - 1)
}

/// `n` pixels at 100 % drawn from a mapped edge: the scale's size, give or
/// take the pixel the edges round to.
fn about(n: i32, want: i32) -> bool {
    (n - want).abs() <= 1
}

#[test]
fn settings_and_every_page_are_at_the_scale_and_clicked_where_drawn() {
    for (at, percent) in SCALES {
        let mut f = scaled(&format!("settings-scale-{percent}"), at, SCREEN);
        let s = Scale::from_dpi(Some(at));
        f.shell.open_settings(Section::Display);
        let w = f.shell.settings().expect("open");
        assert_eq!((w.rect.width(), w.rect.height()), (s.px(840), s.px(560)), "{percent} %");
        assert!(inside(w.rect, work(SCREEN)));
        assert_eq!(w.scale, s);
        assert_eq!(w.zoom().size(13), dpi::scale(13, at), "the text's size at {percent} %");
        assert_eq!(w.on_screen(w.area()), w.rect, "laid out edge to edge");
        let sections = w.sections.clone();
        for &section in &sections {
            // Each page: chosen by a click on its row's last pixel, laid
            // out inside the window, on the screen.
            let row = { let w = f.shell.settings().unwrap(); w.on_screen(w.nav_row(section).expect("listed")) };
            assert!(about(row.height(), s.px(28)), "{section:?}'s row {row:?}");
            click(&mut f.shell, last_pixel(row));
            let w = f.shell.settings().unwrap();
            assert_eq!(w.section, section, "{section:?} chosen at {percent} %");
            let content = w.on_screen(w.content_rect());
            assert!(inside(content, w.rect), "{section:?}'s page {content:?} in {:?}", w.rect);
        }
        // A text box (the Apps page's search), given the keyboard by a
        // click on its last pixel: on the screen where it is drawn, its
        // text at the scale.
        f.shell.open_settings(Section::Apps);
        let w = f.shell.settings().unwrap();
        let search = w.on_screen(w.apps.as_ref().expect("made").search_rect());
        click(&mut f.shell, last_pixel(search));
        let (b, _) = f.shell.text_box().expect("the search has the keyboard");
        assert_eq!((b.rect, b.look.size), (search, dpi::scale(13, at)));
        // The Apps page's tabs: the last pixel of the second one.
        let w = f.shell.settings().unwrap();
        let tab = w.on_screen(w.apps.as_ref().unwrap().tab_rect(crate::shell::apps::Tab::Defaults));
        assert!(about(tab.width(), s.px(120)) && about(tab.height(), s.px(23)), "{tab:?}");
        click(&mut f.shell, last_pixel(tab));
        assert_eq!(f.shell.settings().unwrap().apps.as_ref().unwrap().tab, crate::shell::apps::Tab::Defaults);
        // The keyboard goes through the sections in the same order.
        let w = f.shell.settings().unwrap();
        assert_eq!(w.sections, SECTIONS.iter().copied().filter(|s| sections.contains(s)).collect::<Vec<_>>());
        assert_eq!(w.step(1), sections[(sections.iter().position(|&s| s == Section::Apps).unwrap() + 1) % sections.len()]);
        // The close button's last pixel closes it.
        let close = w.on_screen(w.close_rect());
        assert!(about(close.height(), s.px(CAPTION)));
        click(&mut f.shell, last_pixel(close));
        assert!(f.shell.settings().is_none(), "closed at {percent} %");
        dpi::set_shell_dpi(96);
    }
}

/// #1843: the About page at 100, 125 and 150 % on a laptop's screen, with
/// the long rows the bug report could not read: the rows below the
/// window's bottom come into sight with the wheel over the page and with
/// Page Down, and a press right after scrolling finds what is drawn there
/// (a row, the scroll bar's track below its thumb).
#[test]
fn the_about_page_scrolls_to_every_row_at_each_scale() {
    let screen = (1366, 768);
    for (at, percent) in [(96, 100), (120, 125), (144, 150)] {
        let mut f = scaled(&format!("about-scroll-{percent}"), at, screen);
        let rows = crate::shell::about::tests::long_rows();
        f.shell.set_facts(Box::new(move || rows.clone()));
        f.shell.open_settings(Section::About);
        // (The host's rows, then the Screen row.)
        let count = f.shell.settings().unwrap().about.as_ref().unwrap().rows.len();
        let page = |f: &Fixture| f.shell.settings().unwrap().about.as_ref().expect("made").scroll;
        let (w, p) = { let w = f.shell.settings().unwrap(); (w.rect, w.about.as_ref().unwrap().rect) };
        assert!(inside(w, work(screen)));
        let rows_in_sight = |f: &Fixture| {
            let w = f.shell.settings().unwrap();
            let a = w.about.as_ref().unwrap();
            (0..a.rows.len()).filter(|&i| a.row_top(i) >= a.rect.top && a.row_bottom(i) <= a.rect.bottom).collect::<Vec<_>>()
        };
        let mut seen: Vec<usize> = rows_in_sight(&f);
        // The wheel over the middle of the page, on the screen.
        let middle = { let w = f.shell.settings().unwrap(); w.on_screen(Rect::sized(p.left + p.width() / 2, p.top + p.height() / 2, 1, 1)) };
        for _ in 0..40 {
            f.shell.wheel(middle.left, middle.top, -1);
            seen.extend(rows_in_sight(&f));
        }
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen, (0..count).collect::<Vec<_>>(), "every row reached by the wheel at {percent} %");
        let max = f.shell.settings().unwrap().about.as_ref().unwrap().max_scroll();
        assert_eq!(page(&f), max, "the end at {percent} %");
        // Right after scrolling, the last row is where a press finds it.
        let w = f.shell.settings().unwrap();
        let a = w.about.as_ref().unwrap();
        let row = w.on_screen(Rect::new(a.rect.left + 20, a.row_top(count - 1), a.rect.left + 60, a.row_bottom(count - 1)));
        let (x, y) = w.point(row.left, row.top + row.height() / 2);
        assert_eq!(a.row_at(x, y), Some(count - 1), "at {percent} %");
        // The keyboard: Home, then Page Down through to the end.
        press(&mut f.shell, Key::Home);
        assert_eq!(page(&f), 0);
        let mut seen = rows_in_sight(&f);
        for _ in 0..20 {
            press(&mut f.shell, Key::PageDown);
            seen.extend(rows_in_sight(&f));
        }
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), count, "every row reached by Page Down at {percent} %");
        // The scroll bar: a press on its track's last pixel, on the
        // screen, below the thumb.
        press(&mut f.shell, Key::Home);
        assert!(max > 0, "longer than the window at {percent} %");
        let w = f.shell.settings().unwrap();
        let (track, _) = w.about.as_ref().unwrap().scroll_bar().expect("a scroll bar");
        let track = w.on_screen(track);
        click(&mut f.shell, last_pixel(track));
        assert!(page(&f) > 0, "paged down by its track at {percent} %");
        assert_eq!(f.shell.settings().unwrap().section, Section::About, "still About");
        dpi::set_shell_dpi(96);
    }
}

#[test]
fn settings_is_painted_over_the_whole_of_its_rectangle() {
    let mut f = scaled("settings-scale-paint", 120, SCREEN);
    f.shell.open_settings(Section::About);
    let rect = f.shell.settings().unwrap().rect;
    let mut surface = Surface::new(SCREEN.0, SCREEN.1, 24);
    f.shell.paint(&mut surface, Layer::Foreground, &[]);
    let outline = crate::win32::theme::frame_outline(true);
    // Its border on its last column and row, and the face inside.
    assert_eq!(surface.get(rect.right - 1, rect.top + rect.height() / 2), Some(outline));
    assert_eq!(surface.get(rect.left + rect.width() / 2, rect.bottom - 1), Some(outline));
    assert_eq!(surface.get(rect.right, rect.top + rect.height() / 2), Some(0), "nothing past it");
    dpi::set_shell_dpi(96);
}

#[test]
fn settings_fits_a_small_screen_at_150_percent() {
    let screen = (1366, 768);
    let mut f = scaled("settings-scale-small", 144, screen);
    f.shell.open_settings(Section::Updates);
    let w = f.shell.settings().unwrap();
    // As wide as at 100 % times 1.5; as tall as the work area lets it
    // (the list of sections closes up, #598, the pages scroll).
    assert!(inside(w.rect, work(screen)), "{:?}", w.rect);
    assert_eq!(w.rect.width(), 1260);
    assert_eq!(w.rect.height(), screen.1 - taskbar_height());
    assert!(w.area().height() >= crate::shell::settings::MIN_SIZE.1, "laid out at least as tall as its smallest");
    let last = *w.sections.last().unwrap();
    let row = w.on_screen(w.nav_row(last).unwrap());
    assert!(inside(row, w.rect));
    click(&mut f.shell, last_pixel(row));
    assert_eq!(f.shell.settings().unwrap().section, last);
    // Resized, it gets no smaller than its smallest at the scale.
    assert_eq!(crate::shell::settings::Window::min_size(), (930, 630));
    dpi::set_shell_dpi(96);
}

#[test]
fn the_task_manager_is_at_the_scale_and_clicked_where_drawn() {
    for (at, percent) in SCALES {
        let mut f = scaled(&format!("taskmgr-scale-{percent}"), at, SCREEN);
        let s = Scale::from_dpi(Some(at));
        f.shell.open_task_manager();
        let w = f.shell.task_manager().unwrap();
        assert_eq!((w.rect.width(), w.rect.height()), (s.px(760), s.px(500)));
        assert!(inside(w.rect, work(SCREEN)));
        assert_eq!(w.zoom().size(13), dpi::scale(13, at));
        let tab = w.on_screen(w.tab_rect(crate::shell::taskmgr::Tab::Performance));
        assert!(about(tab.width(), s.px(106)));
        assert!(inside(tab, w.rect));
        click(&mut f.shell, last_pixel(tab));
        assert_eq!(f.shell.task_manager().unwrap().tab, crate::shell::taskmgr::Tab::Performance, "{percent} %");
        let w = f.shell.task_manager().unwrap();
        let close = w.on_screen(w.close_rect());
        click(&mut f.shell, last_pixel(close));
        assert!(f.shell.task_manager().is_none(), "closed at {percent} %");
        dpi::set_shell_dpi(96);
    }
}

#[test]
fn the_shells_dialogs_are_at_the_scale_and_answered_where_drawn() {
    for (at, percent) in SCALES {
        let mut f = scaled(&format!("dialog-scale-{percent}"), at, SCREEN);
        let s = Scale::from_dpi(Some(at));
        f.shell.message("Explorer", "There is no program associated with this file.");
        let dialog = f.shell.dialog.as_ref().unwrap();
        assert_eq!(dialog.rect.width(), s.px(340));
        assert!(inside(dialog.rect, work(SCREEN)));
        assert_eq!(dialog.zoom().size(13), dpi::scale(13, at));
        let ok = f.shell.dialog_button_rect("OK").unwrap();
        assert!(about(ok.width(), s.px(75)) && about(ok.height(), s.px(23)), "{ok:?}");
        assert!(inside(ok, dialog.rect));
        click(&mut f.shell, last_pixel(ok));
        assert_eq!(f.shell.dialog_title(), None, "OK at {percent} %");
        // The Run dialog: its box on the screen, its text at the scale.
        f.shell.key(Key::Char('r'), Mods { logo: true, ..Mods::default() });
        assert_eq!(f.shell.dialog_title(), Some("Run"));
        let (b, _) = f.shell.text_box().expect("Run's box");
        assert_eq!(b.look.size, dpi::scale(13, at));
        assert!(inside(b.rect, f.shell.dialog.as_ref().unwrap().rect));
        let cancel = f.shell.dialog_button_rect("Cancel").unwrap();
        click(&mut f.shell, last_pixel(cancel));
        assert_eq!(f.shell.dialog_title(), None, "Cancel at {percent} %");
        dpi::set_shell_dpi(96);
    }
}

#[test]
fn the_folder_window_is_at_the_scale_and_clicked_where_drawn() {
    for (at, percent) in SCALES {
        let mut f = scaled(&format!("explorer-scale-{percent}"), at, SCREEN);
        let s = Scale::from_dpi(Some(at));
        f.shell.explore(Vec::new());
        let e = f.shell.explorer.as_ref().unwrap();
        assert_eq!((e.rect.width(), e.rect.height()), (s.px(560), s.px(380)));
        assert!(inside(e.rect, work(SCREEN)));
        assert!(!e.entries.is_empty(), "the computer's drives");
        // The first row: its last pixel selects it.
        let rows = f.shell.rows_rect(e);
        let row = e.on_screen(Rect::new(rows.left, rows.top, rows.right, rows.top + ROW_HEIGHT));
        assert!(about(row.height(), s.px(ROW_HEIGHT)));
        click(&mut f.shell, last_pixel(row));
        assert_eq!(f.shell.explorer.as_ref().unwrap().selected, Some(0), "{percent} %");
        // The menu bar's first menu opens below its button, on the screen.
        let e = f.shell.explorer.as_ref().unwrap();
        let file = e.on_screen(f.shell.bar_rects()[0]);
        click(&mut f.shell, last_pixel(file));
        let menu = &f.shell.menu.as_ref().expect("the File menu").menu;
        assert!(menu.rect().top >= file.bottom - 1, "below the button: {:?} {file:?}", menu.rect());
        press(&mut f.shell, Key::Escape);
        let e = f.shell.explorer.as_ref().unwrap();
        let close = e.on_screen(Shell::close_rect(e));
        click(&mut f.shell, last_pixel(close));
        assert!(f.shell.explorer.is_none(), "closed at {percent} %");
        dpi::set_shell_dpi(96);
    }
}

#[test]
fn at_100_percent_the_windows_are_where_they_were() {
    let mut f = fixture("windows-scale-100");
    f.shell.open_settings(Section::About);
    let w = f.shell.settings().unwrap();
    assert_eq!((w.zoom(), w.area()), (Zoom::NONE, w.rect));
    assert_eq!(w.point(123, 456), (123, 456));
    f.shell.open_task_manager();
    let t = f.shell.task_manager().unwrap();
    assert_eq!((t.zoom(), t.area()), (Zoom::NONE, t.rect));
    f.shell.message("Explorer", "Text");
    let d = f.shell.dialog.as_ref().unwrap();
    assert_eq!((d.zoom(), d.area(), d.rect.width()), (Zoom::NONE, d.rect, 340));
    f.shell.dialog = None;
    f.shell.explore(Vec::new());
    let e = f.shell.explorer.as_ref().unwrap();
    assert_eq!((e.zoom(), e.rect.width(), e.rect.height()), (Zoom::NONE, 560, 380));
}
