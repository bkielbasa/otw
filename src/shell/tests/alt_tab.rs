//! Alt+Tab's switcher.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Alt+Tab's switcher (#841) ────────────────────────────────────────────

fn switcher_task(label: &str, hwnd: u32, active: bool) -> Task {
    Task { label: label.into(), active, flashing: false, program: "NOTEPAD.EXE".into(), window: (7, hwnd), minimized: false, ..Default::default() }
}

#[test]
fn alt_tab_switches_between_the_taskbars_windows() {
    // What the bare-metal desktop does (`Desktop::draw`, `key_event`): it
    // lists the windows each frame, and gives the shell Alt+Tab's keys.
    let mut f = fixture("switcher");
    f.shell.focus_program();
    // Two programs' windows, the second in front; a third minimized
    // (still listed: its taskbar button is there).
    let tasks = [switcher_task("Notes", 0x10, true), switcher_task("Prompt", 0x20, true), switcher_task("Minimized", 0x30, false)];
    f.shell.observe_tasks(&tasks);
    assert!(f.shell.switcher_allowed() && !f.shell.switcher_open());
    assert_eq!(f.shell.switcher_spoken(), None);
    // Alt+Tab: the switcher shows, the window used before picked.
    assert!(f.shell.switcher_tab(false));
    assert!(f.shell.switcher_open());
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Notes, 2 of 3"));
    // Let go at once: that window (the desktop brings it to the front).
    assert_eq!(f.shell.switcher_commit(), Some((7, 0x10)));
    assert!(!f.shell.switcher_open());
    assert_eq!(f.shell.switcher_commit(), None);
    // It is in front now; Alt+Tab, Tab: on to the minimized one.
    let tasks = [switcher_task("Prompt", 0x20, true), switcher_task("Minimized", 0x30, false), switcher_task("Notes", 0x10, true)];
    f.shell.observe_tasks(&tasks);
    f.shell.switcher_tab(false);
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Prompt, 2 of 3"));
    assert!(f.shell.switcher_tab(false));
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Minimized, 3 of 3"));
    // Shift+Tab and the arrows move; Esc gives up: nothing to switch to.
    assert!(f.shell.switcher_tab(true));
    assert!(f.shell.switcher_key(Key::Right) && f.shell.switcher_key(Key::Home) && !f.shell.switcher_key(Key::Home));
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Notes, 1 of 3"));
    assert!(f.shell.switcher_cancel());
    assert_eq!(f.shell.switcher_commit(), None);
    f.shell.switcher_tab(false);
    f.shell.switcher_tab(false);
    assert_eq!(f.shell.switcher_commit(), Some((7, 0x30)), "the minimized window: the desktop brings it back");
    // The window in use is minimized (nothing is in use then): it goes
    // behind the others, so Alt+Tab picks the one used before it, not
    // the one just put away.
    let tasks = [switcher_task("Prompt", 0x20, true), switcher_task("Notes", 0x10, true), switcher_task("Minimized", 0x30, true)];
    f.shell.observe_tasks(&tasks);
    let mut put_away = tasks.clone();
    put_away[2] = Task { active: false, minimized: true, ..put_away[2].clone() };
    f.shell.focus_desktop();
    f.shell.observe_tasks(&put_away);
    f.shell.switcher_tab(false);
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Notes, 1 of 3"));
    f.shell.switcher_tab(true);
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Minimized, 3 of 3"));
    f.shell.switcher_cancel();
    f.shell.focus_program();

    // The shell's folder window is one of them: picked, it comes to the
    // front here (brought back if minimized), not through the desktop.
    f.shell.explore(parse_path(setup::WINDOWS));
    let tasks = [switcher_task("Prompt", 0x20, true)];
    f.shell.observe_tasks(&tasks);
    assert!(f.shell.foreground_explorer());
    f.shell.switcher_tab(false);
    assert_eq!(f.shell.switcher_commit(), Some((7, 0x20)));
    assert!(!f.shell.foreground_explorer(), "the program has the keyboard");
    f.shell.observe_tasks(&tasks);
    f.shell.explorer.as_mut().unwrap().minimized = true;
    f.shell.switcher_tab(false);
    assert_eq!(f.shell.switcher_commit(), None);
    assert!(f.shell.foreground_explorer() && !f.shell.explorer.as_ref().unwrap().minimized);

    // No windows at all: nothing shows.
    let mut none = fixture("switcher-none");
    none.shell.observe_tasks(&[]);
    assert!(!none.shell.switcher_tab(false));
    assert!(!none.shell.switcher_open());
    // Not on the log-on screen.
    none.shell.login = Some(login::Login::setup());
    assert!(!none.shell.switcher_allowed());
}

#[test]
fn the_switcher_shows_each_window_with_its_icon_and_title_and_marks_the_one_picked() {
    const NOTES: &str = "Zapiski \u{17C}";
    let mut f = fixture("switcher-paint");
    f.shell.focus_program();
    let tasks = [switcher_task(NOTES, 0x10, true), switcher_task("\u{17B}\u{F3}\u{142}w - Prompt", 0x20, true), switcher_task("Minimized", 0x30, false)];
    f.shell.observe_tasks(&tasks);
    let paint = |shell: &Shell| {
        let mut surface = Surface::new(1024, 700, 24);
        shell.paint(&mut surface, Layer::Top, &tasks);
        surface
    };
    let without = paint(&f.shell);
    f.shell.switcher_tab(false);
    // (Drawn a moment after Alt+Tab, #854: not yet.)
    assert!(!f.shell.switcher_drawn());
    let not_yet = paint(&f.shell);
    assert!((0..700 - TASKBAR_HEIGHT).all(|y| (0..1024).all(|x| not_yet.get(x, y) == without.get(x, y))));
    f.shell.switcher.reveal();
    let shown = paint(&f.shell);
    // In the middle of the screen, above the taskbar; the rest as before.
    let s = panel::Scale::NORMAL;
    let rect = switcher::rect(3, (1024, 700), TASKBAR_HEIGHT, s);
    assert_eq!(rect.left + rect.right, 1024);
    // (Above the taskbar: its clock may tick between two paints.)
    for y in 0..700 - TASKBAR_HEIGHT {
        for x in 0..1024 {
            let same = without.get(x, y) == shown.get(x, y);
            assert!(same || rect.contains(x, y), "changed outside the switcher at {x},{y}");
        }
    }
    assert_eq!(shown.get(rect.left + 20, rect.top + 4), Some(theme::surface()));
    // Most recently used first: Prompt (in use), Notes (picked), then
    // the minimized one. The picked cell is filled and has its bar; its
    // title is bold and white, the others' dim; each has its icon.
    let cell = |index| switcher::cell(rect, index, 3, s).inflate(-3, -3);
    let title_at = |index: usize, label: &str, bold: bool| {
        let c = cell(index);
        (c.left + (c.width() - glyphs::width_sized(label, bold, 13)) / 2, c.top + 10 + 32 + 8)
    };
    assert_eq!(shown.get(cell(1).left + 6, cell(1).top + 6), Some(theme::selection()));
    assert_eq!(shown.get(cell(0).left + 6, cell(0).top + 6), Some(theme::surface()));
    let mid = cell(1).left + cell(1).width() / 2;
    assert_eq!(shown.get(mid, cell(1).bottom - 3), Some(theme::on_accent()), "the bar under the picked one");
    let (x, y) = title_at(1, NOTES, true);
    assert!(shows_as_unicode_in(&shown, x, y, NOTES, theme::on_accent(), true));
    let polish = "\u{17B}\u{F3}\u{142}w - Prompt";
    let (x, y) = title_at(0, polish, false);
    assert!(shows_as_unicode(&shown, x, y, polish, theme::text_secondary()));
    let icon_changed = |index: usize| {
        let c = cell(index);
        let (left, top) = (c.left + (c.width() - 32) / 2, c.top + 10);
        (top..top + 32).any(|y| (left..left + 32).any(|x| shown.get(x, y) != Some(if index == 1 { theme::selection() } else { theme::surface() })))
    };
    assert!(icon_changed(0) && icon_changed(1) && icon_changed(2));
    // Tab: the next cell is the picked one, and the line under the cells
    // has its whole title.
    f.shell.switcher_tab(false);
    let next = paint(&f.shell);
    assert_eq!(next.get(cell(2).left + 6, cell(2).top + 6), Some(theme::selection()));
    assert_eq!(next.get(cell(1).left + 6, cell(1).top + 6), Some(theme::surface()));
    // Let go: gone.
    f.shell.switcher_commit();
    let gone = paint(&f.shell);
    assert!((rect.top..rect.bottom).all(|y| (rect.left..rect.right).all(|x| gone.get(x, y) == without.get(x, y))));
}

/// #854: a click on a window's cell switches to it; one on the switcher
/// but on no window does nothing; one anywhere else puts the switcher
/// away and is whoever's it lands on.
#[test]
fn a_click_on_a_switcher_cell_switches_to_its_window() {
    let mut f = fixture("switcher-click");
    f.shell.focus_program();
    let tasks = [switcher_task("Notes", 0x10, true), switcher_task("Prompt", 0x20, true), switcher_task("Third", 0x30, true)];
    f.shell.observe_tasks(&tasks);
    // Shown: Third (in use), Notes (picked), Prompt.
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let layout = f.shell.switcher_layout();
    assert_eq!((layout.columns, layout.rect), (3, switcher::rect(3, (1024, 700), TASKBAR_HEIGHT, panel::Scale::NORMAL)));
    let middle = |index: usize| {
        let c = layout.cell(index).unwrap();
        (c.left + c.width() / 2, c.top + c.height() / 2)
    };
    // On the frame, beside the cells: nothing, and it stays.
    assert_eq!(f.shell.switcher_click(layout.rect.left + 2, layout.rect.top + 2, true), switcher::Click::Inside);
    assert!(f.shell.switcher_open());
    // The right button on a cell: nothing either.
    let (x, y) = middle(2);
    assert_eq!(f.shell.switcher_click(x, y, false), switcher::Click::Inside);
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Notes, 2 of 3"));
    // The left one: that window, and the switcher goes. Its release is
    // the shell's, not the window's under it.
    assert_eq!(f.shell.switcher_click(x, y, true), switcher::Click::Window(Some((7, 0x20))));
    assert!(!f.shell.switcher_open());
    assert_eq!(f.shell.pointer_up(x, y, Button::Left, true), PointerOutcome::Handled);
    // The window in use's own cell: it stays the one in use.
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let (x, y) = middle(0);
    assert_eq!(f.shell.switcher_click(x, y, true), switcher::Click::Window(Some((7, 0x30))));
    f.shell.pointer_up(x, y, Button::Left, true);
    // Off the switcher: it goes, nothing is switched to, and the press
    // goes on to what is there.
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    assert_eq!(f.shell.switcher_click(layout.rect.left - 5, layout.rect.top, true), switcher::Click::Outside);
    assert!(!f.shell.switcher_open());
    assert_eq!(f.shell.switcher_commit(), None);
    // Not drawn yet (a moment after Alt+Tab): a press where a cell will
    // be is not the switcher's.
    f.shell.switcher_tab(false);
    assert!(f.shell.switcher_open() && !f.shell.switcher_drawn());
    assert_eq!(f.shell.switcher_click(x, y, true), switcher::Click::Outside);
    assert!(!f.shell.switcher_open());
    // The shell's folder window's cell: it comes to the front here.
    f.shell.explore(parse_path(setup::WINDOWS));
    f.shell.focus_program();
    f.shell.observe_tasks(&tasks);
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let layout = f.shell.switcher_layout();
    let folder = f.shell.switcher.shown().iter().position(|i| i.entry == switcher::Entry::Explorer).unwrap();
    let c = layout.cell(folder).unwrap();
    assert_eq!(f.shell.switcher_click(c.left + 4, c.top + 4, true), switcher::Click::Window(None));
    assert!(f.shell.foreground_explorer());
}

/// #854: Ctrl+Alt+Tab's switcher is drawn at once; Alt+Esc goes to the
/// next window with no switcher; the wheel goes on through the windows
/// of one that is drawn.
#[test]
fn the_switcher_stays_cycles_and_follows_the_wheel() {
    let mut f = fixture("switcher-more");
    f.shell.focus_program();
    let tasks = [switcher_task("Notes", 0x10, true), switcher_task("Prompt", 0x20, true), switcher_task("Third", 0x30, true)];
    f.shell.observe_tasks(&tasks);
    // Ctrl+Alt+Tab.
    assert!(f.shell.switcher_tab(false));
    assert!(!f.shell.switcher_drawn());
    assert!(f.shell.switcher_stay() && f.shell.switcher_drawn());
    assert!(!f.shell.switcher_stay(), "drawn already");
    // The wheel towards the user: the next window; away: back.
    assert!(f.shell.wheel(10, 10, -1));
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Prompt, 3 of 3"));
    assert!(f.shell.wheel(10, 10, 2));
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Third, 1 of 3"));
    assert!(f.shell.switcher_cancel());
    assert!(!f.shell.switcher_cancel());
    // Alt+Tab let go at once and put away: the screen never changed.
    f.shell.switcher_tab(false);
    assert!(!f.shell.switcher_cancel());
    // Alt+Esc: the window used before, no switcher; Alt+Shift+Esc: the
    // one used longest ago.
    assert_eq!(f.shell.switcher_cycle(false), (true, Some((7, 0x10))));
    assert!(!f.shell.switcher_open());
    let tasks = [switcher_task("Prompt", 0x20, true), switcher_task("Third", 0x30, true), switcher_task("Notes", 0x10, true)];
    f.shell.observe_tasks(&tasks);
    assert_eq!(f.shell.switcher_cycle(true), (true, Some((7, 0x30))));
    // The folder window is one of them: it comes to the front here.
    f.shell.explore(parse_path(setup::WINDOWS));
    f.shell.observe_tasks(&tasks);
    assert!(f.shell.foreground_explorer());
    assert_eq!(f.shell.switcher_cycle(false), (true, Some((7, 0x30))));
    assert!(!f.shell.foreground_explorer());
    f.shell.observe_tasks(&tasks);
    assert_eq!(f.shell.switcher_cycle(true), (true, None));
    assert!(f.shell.foreground_explorer());
    // Nothing to go to.
    let mut none = fixture("switcher-more-none");
    none.shell.observe_tasks(&[]);
    assert_eq!(none.shell.switcher_cycle(false), (false, None));
    assert!(!none.shell.switcher_open());
}

/// #870: a window shows by its own icon (the one it set with WM_SETICON,
/// or its class's), on its taskbar button and in the switcher, with and
/// without pictures; one with none by its program's file's, read from
/// where the program is (Notepad++'s, in its folder under Program Files,
/// showed the icon every program without one has).
#[test]
fn a_window_shows_by_its_own_icon_or_its_programs_wherever_that_is() {
    let mut f = fixture("switcher-icons");
    f.shell.focus_program();
    // A program outside the system folder whose file has an icon (blue).
    std::fs::create_dir_all(disk(&f, "Program Files/Editor")).unwrap();
    std::fs::write(disk(&f, "Program Files/Editor/editor.exe"), crate::kernel::resources::testing::image_with(true, &icons::tests::icon_resources(1, 1, 0x0000FF))).unwrap();
    let solid = |size: i32, color: u32| Bitmap { width: size, height: size, pixels: vec![Some(color); (size * size) as usize] };
    let tasks = [
        // Its own icon: red small, green large.
        // (A program of its own: windows of one program share a taskbar
        // button, #1797.)
        Task { icon: Some((solid(16, 0xFF0000).into(), solid(32, 0x00FF00).into())), path: "C:\\Program Files\\Own\\own.exe".into(), program: "own.exe".into(), ..switcher_task("Own", 0x10, false) },
        // None of its own: its file's, by its whole path.
        Task { path: "C:\\Program Files\\Editor\\editor.exe".into(), program: "editor.exe".into(), ..switcher_task("File", 0x20, false) },
        // A file that is not there: the icon every program has.
        Task { path: "C:\\Gone\\gone.exe".into(), program: "gone.exe".into(), ..switcher_task("Gone", 0x30, true) },
    ];
    let generic = icons::Picture::Art(Art::Program);
    let pixel = |icon: icons::Picture| icon.bitmap().map(|b| b.pixels[0]);
    assert_eq!(pixel(f.shell.window_icon(tasks[0].icon.as_ref(), "editor.exe", &tasks[0].path, 16)), Some(Some(0xFF0000)));
    assert_eq!(pixel(f.shell.window_icon(tasks[0].icon.as_ref(), "editor.exe", &tasks[0].path, 32)), Some(Some(0x00FF00)));
    assert_eq!(pixel(f.shell.window_icon(None, "editor.exe", &tasks[1].path, 16)), Some(Some(0x0000FF)));
    assert_eq!(pixel(f.shell.window_icon(None, "editor.exe", &tasks[1].path, 32)), Some(Some(0x0000FF)));
    assert_eq!(f.shell.window_icon(None, "gone.exe", &tasks[2].path, 16), generic);
    assert_eq!(f.shell.window_icon(None, "", "", 16), generic);
    // A program in the system folder is found by its name, as before.
    assert_eq!(f.shell.window_icon(None, "NOTEPAD.EXE", "", 16), f.shell.icon_for(&parse_path("\\WINDOWS\\NOTEPAD.EXE"), false, 16, 0).0);

    // The taskbar's buttons: green (the large icon, drawn at 24 since
    // #1816), then blue.
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &tasks);
    // (After the pinned Explorer and Settings, #1797.)
    let rects: Vec<Rect> = f.shell.dock_button_rects(&tasks).into_iter().skip(2).map(|(_, r)| r).collect();
    let has = |surface: &Surface, r: Rect, color: u32| (r.top..r.bottom).any(|y| (r.left..r.right).any(|x| surface.get(x, y) == Some(color)));
    assert!(has(&surface, rects[0], 0x00FF00) && !has(&surface, rects[0], 0xFF0000) && !has(&surface, rects[0], 0x0000FF));
    assert!(has(&surface, rects[1], 0x0000FF) && !has(&surface, rects[1], 0xFF0000));
    assert!(!has(&surface, rects[2], 0x0000FF) && !has(&surface, rects[2], 0xFF0000));

    // The switcher without pictures: each cell its large icon.
    f.shell.observe_tasks(&tasks);
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &tasks);
    let layout = f.shell.switcher_layout();
    // (Shown: Gone, in use, first; then Own and File.)
    let cell = |index: usize| layout.cell(index).unwrap();
    assert!(has(&surface, cell(1), 0x00FF00) && !has(&surface, cell(1), 0xFF0000), "Own: its large icon");
    assert!(has(&surface, cell(2), 0x0000FF), "File: its program's");
    assert!(!has(&surface, cell(0), 0x0000FF) && !has(&surface, cell(0), 0x00FF00));
    f.shell.switcher_cancel();

    // With pictures: the small icon beside the title, and the large one
    // in the room of a window there is no picture of.
    f.shell.set_switcher_pictured(true);
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let room = f.shell.switcher_picture_room().unwrap();
    f.shell.set_switcher_pictures(vec![((7, 0x10), switcher::Picture { width: 4, height: 4, pixels: vec![0x123456; 16] })]);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &tasks);
    let layout = f.shell.switcher_layout();
    let cell = |index: usize| layout.cell(index).unwrap().inflate(-3, -3);
    let line = |index: usize| Rect::sized(cell(index).left, cell(index).top + 5 + room.1 + 8, cell(index).width(), 16);
    let above = |index: usize| Rect::new(cell(index).left, cell(index).top, cell(index).right, line(index).top);
    assert!(has(&surface, line(1), 0xFF0000) && !has(&surface, above(1), 0x00FF00), "Own: its picture, and its small icon on the line");
    assert!(has(&surface, above(1), 0x123456));
    assert!(has(&surface, line(2), 0x0000FF) && has(&surface, above(2), 0x0000FF), "File: no picture, its program's icon twice");
}

/// #870: the folder window is the shell's own, so the desktop has no
/// surface to make its picture of: the shell draws one, also while the
/// window is minimized; and a program's minimized window keeps the
/// picture it had.
#[test]
fn the_switcher_shows_the_folder_window_and_a_minimized_window_as_they_looked() {
    let mut f = fixture("switcher-own-pictures");
    f.shell.set_switcher_pictured(true);
    f.shell.explore(parse_path(setup::WINDOWS));
    let tasks = [switcher_task("Notes", 0x10, true), switcher_task("Prompt", 0x20, false)];
    f.shell.observe_tasks(&tasks);
    assert!(f.shell.switcher_pictures_wanted().is_empty());
    f.shell.set_switcher_pictures(Vec::new());
    assert_eq!(f.shell.switcher.picture(switcher::Entry::Explorer), None, "not showing: none made");
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let room = f.shell.switcher_picture_room().unwrap();
    let green = switcher::Picture::of(&vec![0x00C000; 320 * 180], 320, 180, room).unwrap();
    let red = switcher::Picture::of(&vec![0xC00000; 320 * 180], 320, 180, room).unwrap();
    f.shell.set_switcher_pictures(vec![((7, 0x10), green.clone()), ((7, 0x20), red.clone())]);
    // The folder window as the shell paints it, scaled to fit the room.
    let rect = f.shell.explorer.as_ref().unwrap().rect;
    let mut whole = Surface::new(1024, 700, 24);
    f.shell.paint(&mut whole, Layer::Foreground, &tasks);
    let expected = switcher::Picture::sampled(rect.width(), rect.height(), room, |x, y| whole.get(rect.left + x, rect.top + y).unwrap()).unwrap();
    let picture = f.shell.switcher.picture(switcher::Entry::Explorer).cloned().expect("the folder window's picture");
    assert_eq!(picture, expected);
    assert!(picture.width == room.0 || picture.height == room.1);
    let colors: std::collections::HashSet<u32> = picture.pixels.iter().copied().collect();
    assert!(colors.len() > 8, "a window with a caption, a list and icons, not a blank: {}", colors.len());
    // It shows in its cell.
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &tasks);
    let layout = f.shell.switcher_layout();
    let at = f.shell.switcher.shown().iter().position(|i| i.entry == switcher::Entry::Explorer).unwrap();
    let cell = layout.cell(at).unwrap().inflate(-3, -3);
    let (left, top) = (cell.left + (cell.width() - room.0) / 2 + (room.0 - picture.width) / 2, cell.top + 5 + (room.1 - picture.height) / 2);
    assert!((0..picture.height).all(|y| (0..picture.width).all(|x| surface.get(left + x, top + y) == Some(picture.pixels[(y * picture.width + x) as usize]))));

    // Prompt is minimized while the switcher shows: the desktop draws
    // only Notes now; Prompt keeps its picture, and is not asked for.
    let mut put_away = tasks.clone();
    put_away[1].minimized = true;
    f.shell.observe_tasks(&put_away);
    f.shell.set_switcher_pictures(vec![((7, 0x10), green.clone())]);
    assert_eq!(f.shell.switcher.picture(switcher::Entry::Window(7, 0x20)), Some(&red));
    assert!(f.shell.switcher_pictures_wanted().is_empty());
    assert_eq!(f.shell.switcher.picture(switcher::Entry::Explorer), Some(&picture), "made once");
    f.shell.switcher_cancel();

    // Shown again with Prompt minimized all along: the desktop is asked
    // for what it last showed, and gives it from its surface.
    f.shell.switcher_tab(false);
    assert_eq!(f.shell.switcher_pictures_wanted(), [(7, 0x20)]);
    f.shell.set_switcher_pictures(vec![((7, 0x10), green.clone()), ((7, 0x20), red.clone())]);
    assert!(f.shell.switcher_pictures_wanted().is_empty());
    f.shell.set_switcher_pictures(vec![((7, 0x10), green)]);
    assert_eq!(f.shell.switcher.picture(switcher::Entry::Window(7, 0x20)), Some(&red));
    f.shell.switcher_cancel();

    // The folder window minimized: as it would look.
    f.shell.explorer.as_mut().unwrap().minimized = true;
    f.shell.observe_tasks(&put_away);
    f.shell.switcher_tab(false);
    f.shell.set_switcher_pictures(Vec::new());
    assert_eq!(f.shell.switcher.picture(switcher::Entry::Explorer).map(|p| (p.width, p.height)), Some((picture.width, picture.height)));
    f.shell.switcher_cancel();
    // Without pictures (the hosted runner) none is made.
    f.shell.set_switcher_pictured(false);
    f.shell.switcher_tab(false);
    f.shell.set_switcher_pictures(Vec::new());
    assert_eq!(f.shell.switcher.picture(switcher::Entry::Explorer), None);
}

/// #854: where the desktop gives the windows' pictures each cell shows
/// its window as it looks (one it has no picture of: its icon), and with
/// more windows than fit a bar says which rows show.
#[test]
fn the_switcher_shows_the_windows_pictures_and_scrolls() {
    let mut f = fixture("switcher-pictures");
    f.shell.focus_program();
    f.shell.set_switcher_pictured(true);
    let tasks = [switcher_task("Notes", 0x10, true), switcher_task("Prompt", 0x20, true), switcher_task("Trzeci \u{17C}", 0x30, true)];
    f.shell.observe_tasks(&tasks);
    assert_eq!(f.shell.switcher_picture_room(), None, "not showing: no pictures wanted");
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let s = panel::Scale::NORMAL;
    let room = f.shell.switcher_picture_room().unwrap();
    assert_eq!(room, switcher::picture_room(s));
    // Notes' window: 320 by 180, green; Prompt's: 100 by 200, red.
    let green = switcher::Picture::of(&vec![0x00C000; 320 * 180], 320, 180, room).unwrap();
    let red = switcher::Picture::of(&vec![0xC00000; 100 * 200], 100, 200, room).unwrap();
    assert_eq!(((green.width, green.height), (red.width, red.height)), ((160, 90), (45, 90)));
    f.shell.set_switcher_pictures(vec![((7, 0x10), green), ((7, 0x20), red)]);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &tasks);
    let layout = f.shell.switcher_layout();
    assert_eq!(layout, switcher::layout(3, 0, true, (1024, 700), TASKBAR_HEIGHT, s));
    // Shown: Third (in use, no picture given), Notes (picked), Prompt.
    let inner = |index: usize| layout.cell(index).unwrap().inflate(-3, -3);
    let middle = |index: usize| (inner(index).left + inner(index).width() / 2, inner(index).top + 5 + room.1 / 2);
    let (x, y) = middle(1);
    assert_eq!(surface.get(x, y), Some(0x00C000), "Notes' picture");
    assert_eq!(surface.get(x - 79, y - 44), Some(0x00C000));
    assert_eq!(surface.get(x - 81, y), Some(theme::border()), "its outline");
    assert_eq!(surface.get(inner(1).left + 1, y), Some(theme::selection()), "the picked cell");
    let (x, y) = middle(2);
    assert_eq!(surface.get(x, y), Some(0xC00000), "Prompt's, narrower, in the middle of its room");
    assert_eq!(surface.get(x - 40, y), Some(theme::surface()));
    // Third has no picture: its icon in the middle of the room, and each
    // cell its small icon and title on a line under it.
    let (x, y) = middle(0);
    assert!((y - 16..y + 16).any(|y| (x - 16..x + 16).any(|x| surface.get(x, y) != Some(theme::surface()))));
    assert_eq!(surface.get(x - 70, y - 40), Some(theme::surface()), "no picture");
    let line = inner(0).top + 5 + room.1 + 8;
    let left = inner(0).left + (inner(0).width() - room.0) / 2;
    assert!(shows_as_unicode(&surface, left + 22, line + 1, "Trzeci \u{17C}", theme::text_secondary()));
    assert!((line..line + 16).any(|y| (left..left + 16).any(|x| surface.get(x, y) != Some(theme::surface()))), "its small icon");
    // A click on a picture switches to its window.
    let (x, y) = middle(2);
    assert_eq!(f.shell.switcher_click(x, y, true), switcher::Click::Window(Some((7, 0x20))));
    f.shell.pointer_up(x, y, Button::Left, true);
    // Put away: the pictures are not kept.
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    assert_eq!(f.shell.switcher.picture(switcher::Entry::Window(7, 0x10)), None);
    f.shell.switcher_cancel();

    // Thirty windows: five to a row and four rows of the six show; End
    // scrolls to the last rows, and the bar says so.
    let many: Vec<Task> = (0..30).map(|i| switcher_task(&format!("Window {i}"), 0x100 + i, true)).collect();
    f.shell.observe_tasks(&many);
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let layout = f.shell.switcher_layout();
    assert_eq!((layout.columns, layout.rows, layout.total_rows, layout.first_row), (5, 4, 6, 0));
    assert!(layout.rect.top >= 0 && layout.rect.bottom <= 700 - TASKBAR_HEIGHT);
    let mut top = Surface::new(1024, 700, 24);
    f.shell.paint(&mut top, Layer::Top, &many);
    let (track, part) = layout.scroll_bar(s).unwrap();
    assert_eq!((top.get(track.left + 1, track.top + 1), top.get(track.left + 1, track.bottom - 2)), (Some(theme::text_secondary()), Some(theme::border())));
    assert!(f.shell.switcher_key(Key::End));
    let layout = f.shell.switcher_layout();
    assert_eq!(layout.first_row, 2);
    let mut end = Surface::new(1024, 700, 24);
    f.shell.paint(&mut end, Layer::Top, &many);
    assert_eq!((end.get(track.left + 1, track.top + 1), end.get(track.left + 1, track.bottom - 2)), (Some(theme::border()), Some(theme::text_secondary())));
    // The last window is in the last row shown, picked; a click on the
    // first cell shown is on the eleventh window.
    let last = layout.cell(29).unwrap().inflate(-3, -3);
    assert_eq!(end.get(last.left + 1, last.top + 8), Some(theme::selection()));
    assert_eq!(layout.cell(9), None);
    let first = layout.cell(10).unwrap();
    assert_eq!(first.top, layout.rect.top + 12);
    let shown: Vec<(u32, u32)> = f.shell.switcher.shown().iter().filter_map(|i| if let switcher::Entry::Window(pid, hwnd) = i.entry { Some((pid, hwnd)) } else { None }).collect();
    assert_eq!(f.shell.switcher_click(first.left + 4, first.top + 4, true), switcher::Click::Window(Some(shown[10])));
}
