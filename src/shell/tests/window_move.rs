//! A window of the shell's dragged (#2272): what the desktop is told of
//! each move, and that composing just that part again gives the pixels a
//! whole frame does; and that it is drawn once and then copied (#2517).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::shell::window_move::Held;
use crate::win32::gfx::Region;

const SCREEN: (i32, i32) = (1024, 700);

/// The shell as the desktop paints it over `background`, `within` of it:
/// how many glyphs that drew.
fn paint_over(shell: &Shell, frame: &mut Surface, background: &Surface, within: &Region) -> usize {
    for rect in &within.rects {
        for y in rect.top..rect.bottom {
            let row = (y * frame.width) as usize;
            let (left, right) = (row + rect.left as usize, row + rect.right as usize);
            frame.pixels[left..right].copy_from_slice(&background.pixels[left..right]);
        }
    }
    let before = glyphs::DRAWN.get();
    shell.paint_within(frame, Layer::Foreground, &[], within.clone());
    shell.paint_within(frame, Layer::Top, &[], within.clone());
    glyphs::DRAWN.get() - before
}

/// What a drag cost.
#[derive(Debug, Default)]
struct Cost {
    /// The pixels of the parts composed, all steps.
    composed: usize,
    /// The glyphs drawn for each step's frame.
    glyphs: Vec<usize>,
    /// The same with every window drawn in full, as before #2517.
    in_full: Vec<usize>,
}

impl Cost {
    /// The windows were drawn for the first step, and copied after it:
    /// what is left is not theirs (the taskbar's clock).
    fn assert_drawn_once(&self, name: &str) {
        println!("{name}: glyphs a frame {:?}, in full {:?}", self.glyphs, self.in_full);
        // (The clock only where the part reaches the taskbar, #2995.)
        assert!(self.glyphs[0] <= self.in_full[0] && self.glyphs[0] + CLOCK > self.in_full[0], "{name}: drawn for the first frame");
        assert!(self.glyphs[1..].iter().all(|&n| n <= CLOCK), "{name}: {self:?}");
        assert!(self.in_full.iter().all(|&n| n > CLOCK), "{name}: {self:?}");
    }
}

/// More glyphs than the taskbar's clock has.
const CLOCK: usize = 20;

/// Press at `from`, move by `steps`: each step told as this window's move
/// (`rect` says where it is), and the frame composed in part the same as
/// a whole one with every window drawn in full, the background painted
/// once, before the drag.
fn dragged(name: &str, shell: &mut Shell, from: (i32, i32), steps: &[(i32, i32)], rect: impl Fn(&Shell) -> Rect) -> Cost {
    // (A caret stands still between two paints.)
    shell.caret_clock = Some(1_000_000);
    shell.pointer_move(from.0, from.1);
    assert_eq!(shell.pointer_down(from.0, from.1, Button::Left, false, &[]), PointerOutcome::Handled, "{name}");
    assert!(shell.window_held(), "{name}: held at {from:?}");
    let size = shell.screen;
    let screen = Rect::new(0, 0, size.0, size.1);
    let new = || Surface::new(size.0, size.1, 24);
    let mut background = new();
    shell.paint(&mut background, Layer::Background, &[]);
    let mut frame = new();
    paint_over(shell, &mut frame, &background, &Region::from_rect(screen));
    let mut cost = Cost::default();
    let mut at = from;
    for &(dx, dy) in steps {
        at = (at.0 + dx, at.1 + dy);
        let was = rect(shell);
        let moved = shell.pointer_moved(at.0, at.1);
        let is = rect(shell);
        assert_eq!(moved, Moved::Window(was, is), "{name} at {at:?}");
        let part = Region::from_rect(was).union_rect(&is).intersect_rect(&screen);
        cost.composed += part.rects.iter().map(|r| (r.width() * r.height()) as usize).sum::<usize>();
        cost.glyphs.push(paint_over(shell, &mut frame, &background, &part));
        let caret = shell.caret_frame(&frame);
        let mut whole_background = new();
        shell.paint(&mut whole_background, Layer::Background, &[]);
        assert!(whole_background.pixels == background.pixels, "{name} at {at:?}: the background changed");
        let mut whole = new();
        let (in_full, whole_caret) = shell.without_pictures(|| (paint_over(shell, &mut whole, &background, &Region::from_rect(screen)), shell.caret_frame(&whole)));
        assert!(whole.pixels == frame.pixels, "{name} at {at:?}: {}", frame_difference(shell, &whole, &frame));
        assert_eq!(caret, whole_caret, "{name} at {at:?}: the caret, to blink");
        cost.in_full.push(in_full);
        if (was.width(), was.height()) == (is.width(), is.height()) {
            assert!(shell.picture_sizes().contains(&(is.width(), is.height())), "{name} at {at:?}");
        } else {
            assert!(shell.picture_sizes().is_empty(), "{name} at {at:?}: sized, no picture");
        }
    }
    shell.pointer_up(at.0, at.1, Button::Left, false);
    assert!(!shell.window_held(), "{name}: let go");
    assert!(shell.picture_sizes().is_empty(), "{name}: the memory given back");
    cost
}

/// Over the screen, then past its left edge, its right one and the
/// taskbar.
const STEPS: [(i32, i32); 7] = [(9, 4), (-30, 11), (3, -7), (0, 25), (-560, 2), (1000, 130), (-7, 90)];

/// A point of the caption `rect`, left of its middle.
fn hold(rect: Rect) -> (i32, i32) {
    (rect.left + rect.width() / 3, (rect.top + rect.bottom) / 2)
}

/// Settings on its About page with many rows of text, opened.
fn open_about(shell: &mut Shell) {
    shell.open_settings(settings::Section::About);
    let window = shell.settings.as_mut().unwrap();
    window.about = Some(about::Page::new(window.content_rect(), about::tests::long_rows()));
}

fn settings_rect(shell: &Shell) -> Rect {
    shell.settings().unwrap().rect
}

fn settings_caption(shell: &Shell) -> (i32, i32) {
    hold(shell.settings().map(|w| w.on_screen(w.caption_rect())).unwrap())
}

#[test]
fn settings_dragged_and_sized_changes_only_where_it_was_and_is() {
    let mut f = fixture("move-settings");
    f.shell.open_settings_home();
    let from = settings_caption(&f.shell);
    let cost = dragged("Settings", &mut f.shell, from, &STEPS, settings_rect);
    // Less than the screen's pixels each step.
    assert!(cost.composed < STEPS.len() * (SCREEN.0 * SCREEN.1) as usize, "{cost:?}");
    cost.assert_drawn_once("Settings");
    // (Back in the middle, its border on the screen.)
    f.shell.close_settings();
    f.shell.open_settings_home();
    let r = settings_rect(&f.shell);
    let sized = dragged("Settings' border", &mut f.shell, (r.right - 1, r.bottom - 1), &[(-14, -9), (6, 3)], settings_rect);
    // (But for the clock: the part does not reach the taskbar, #2995.)
    assert!(sized.glyphs.iter().zip(&sized.in_full).all(|(n, full)| n <= full && n + CLOCK > *full), "drawn for each size: {sized:?}");
}

/// The page the owner's numbers come from, at the scales a laptop has: a
/// frame drew every line of it again.
#[test]
fn settings_about_is_drawn_once_a_drag_at_every_scale() {
    for dpi in [96, 120, 144] {
        let mut f = fixture(&format!("move-about-{dpi}"));
        crate::win32::dpi::set_shell_dpi(dpi);
        f.shell.set_screen(1600, 1000);
        open_about(&mut f.shell);
        let from = settings_caption(&f.shell);
        let cost = dragged(&format!("About at {dpi}"), &mut f.shell, from, &[(9, 4), (-31, 13), (-900, 0), (1500, 251)], settings_rect);
        cost.assert_drawn_once("About");
        assert!(cost.in_full[1] > 400, "{cost:?}");
    }
}

#[test]
fn the_folder_window_dragged_and_sized_changes_only_where_it_was_and_is() {
    let mut f = fixture("move-folder");
    let at = center(f.shell.icon_hit(0));
    double_click(&mut f.shell, at);
    let rect = |shell: &Shell| shell.explorer.as_ref().unwrap().rect;
    let r = rect(&f.shell);
    dragged("its border", &mut f.shell, (r.right - 1, r.bottom - 1), &[(14, 9), (-60, -30)], rect);
    let r = rect(&f.shell);
    dragged("the folder window", &mut f.shell, (r.left + r.width() / 3, r.top + 14), &STEPS, rect).assert_drawn_once("the folder window");
}

#[test]
fn the_windows_on_top_dragged_change_only_where_they_were_and_are() {
    let mut f = fixture("move-top");
    f.shell.open_task_manager();
    let caption = f.shell.taskmgr.as_ref().map(|w| w.on_screen(w.caption_rect())).unwrap();
    dragged("Task Manager", &mut f.shell, hold(caption), &STEPS, |shell| shell.taskmgr.as_ref().unwrap().rect).assert_drawn_once("Task Manager");
    f.shell.close_task_manager();

    f.shell.open_markup_with("C:\\none.png", patterned(300, 200));
    let caption = f.shell.markup().unwrap().caption_rect();
    dragged("the markup window", &mut f.shell, hold(caption), &STEPS, |shell| shell.markup().unwrap().rect).assert_drawn_once("the markup window");
}

/// A picture no two rows or columns of which are alike.
fn patterned(width: i32, height: i32) -> Surface {
    let mut image = Surface::new(width, height, 32);
    for (i, p) in image.pixels.iter_mut().enumerate() {
        *p = (i as u32).wrapping_mul(0x9E37_79B1) & 0xFF_FFFF;
    }
    image
}

/// The viewer's corners are rounded: what is behind it, Settings here,
/// shows there, wherever the viewer is, and is not drawn again either.
#[test]
fn the_picture_viewer_dragged_over_settings_shows_what_is_behind_its_corners() {
    let mut f = fixture("move-viewer");
    let file = disk(&f, "My Documents/Pics/a.png");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, capture::png_file(&patterned(1200, 500))).unwrap();
    open_about(&mut f.shell);
    f.shell.open_path(parse_path("\\My Documents\\Pics\\a.png"), 0);
    assert!(f.shell.viewer_focused());
    assert_eq!(f.shell.window_in_use(), Some(ShellWindow::Settings), "painted under it each frame");
    let rect = |shell: &Shell| shell.viewer().unwrap().rect;
    let r = rect(&f.shell);
    let caption = f.shell.viewer().unwrap().caption_rect();
    let cost = dragged("the viewer", &mut f.shell, hold(caption), &STEPS, rect);
    // (Where the first step does not reach Settings it is drawn later.)
    assert!(r.intersect(&settings_rect(&f.shell)).width() > 0);
    cost.assert_drawn_once("the viewer");
}

#[test]
fn get_started_dragged_changes_only_where_it_was_and_is() {
    for dpi in [96, 120] {
        let mut f = fixture(&format!("move-started-{dpi}"));
        crate::win32::dpi::set_shell_dpi(dpi);
        f.shell.set_screen(SCREEN.0, SCREEN.1);
        f.shell.open_get_started();
        let caption = f.shell.get_started().map(|w| w.zoom().rect(w.caption_rect())).unwrap();
        dragged("Get started", &mut f.shell, hold(caption), &STEPS, |shell| shell.get_started().unwrap().rect).assert_drawn_once("Get started");
    }
}

#[test]
fn a_dialog_dragged_with_its_text_box_changes_only_where_it_was_and_is() {
    let mut f = fixture("move-dialog");
    f.shell.key(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    type_text(&mut f.shell, "notes");
    let rect = |shell: &Shell| shell.dialog_rect().unwrap();
    let caption = f.shell.dialog_caption_rect().unwrap();
    dragged("Run", &mut f.shell, hold(caption), &STEPS, rect).assert_drawn_once("Run");
    // Its list of suggestions hangs out of it, and goes with it.
    match &mut f.shell.dialog.as_mut().unwrap().kind {
        DialogKind::Run(run) => run.list = (0..8).map(|n| format!("notes{n}.txt")).collect(),
        _ => panic!("the Run dialog"),
    }
    let with_list = |shell: &Shell| shell.place_of(Held::Dialog).unwrap();
    assert!(with_list(&f.shell).bottom > rect(&f.shell).bottom);
    // (Back on the screen first.)
    f.shell.dialog.as_mut().unwrap().rect = Rect::sized(300, 200, rect(&f.shell).width(), rect(&f.shell).height());
    let caption = f.shell.dialog_caption_rect().unwrap();
    dragged("Run with its list", &mut f.shell, hold(caption), &STEPS, with_list).assert_drawn_once("Run with its list");
}

/// The caret goes on blinking in a window dragged: in its off phase it is
/// not in the copy.
#[test]
fn a_caret_blinks_in_a_window_that_is_copied() {
    let mut f = fixture("move-caret");
    f.shell.key(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    let (x, y) = hold(f.shell.dialog_caption_rect().unwrap());
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    let since = f.shell.caret_since;
    let period = u64::from(f.shell.caret_blink) * 1000;
    let screen = Region::from_rect(Rect::new(0, 0, SCREEN.0, SCREEN.1));
    let background = Surface::new(SCREEN.0, SCREEN.1, 24);
    for (step, on) in [(1, true), (2, false), (3, true)] {
        f.shell.caret_clock = Some(since + period * (step - 1) + 1);
        assert!(matches!(f.shell.pointer_moved(x + step as i32, y), Moved::Window(..)));
        let mut frame = background.clone();
        paint_over(&f.shell, &mut frame, &background, &screen);
        let caret = f.shell.caret_frame(&frame).expect("Run's box has the keyboard");
        assert_eq!(caret.on(), on, "step {step}");
        let mut full = background.clone();
        f.shell.without_pictures(|| paint_over(&f.shell, &mut full, &background, &screen));
        assert!(full.pixels == frame.pixels, "step {step}: {}", frame_difference(&f.shell, &full, &frame));
    }
}

/// What makes the window look another way draws it again: its contents
/// (the desktop says that something changed), the colours, the keyboard
/// gone to something else. Then it is copied again.
#[test]
fn a_window_that_changes_while_it_is_dragged_is_drawn_again() {
    let mut f = fixture("move-change");
    let screen = Region::from_rect(Rect::new(0, 0, SCREEN.0, SCREEN.1));
    let background = Surface::new(SCREEN.0, SCREEN.1, 24);
    f.shell.open_task_manager();
    let (x, y) = hold(f.shell.taskmgr.as_ref().map(|w| w.on_screen(w.caption_rect())).unwrap());
    f.shell.pointer_move(x, y);
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    let mut at = x;
    let mut last = None;
    let mut check = |shell: &mut Shell, what: &str, again: bool| {
        let mut frame = background.clone();
        let drawn = paint_over(shell, &mut frame, &background, &screen);
        let mut full = background.clone();
        shell.without_pictures(|| paint_over(shell, &mut full, &background, &screen));
        assert!(full.pixels == frame.pixels, "{what}: {}", frame_difference(shell, &full, &frame));
        assert_eq!(drawn > CLOCK, again, "{what}: {drawn} glyphs");
        if again {
            assert!(last.replace(full.pixels.clone()) != Some(full.pixels), "{what}: it looks another way");
        }
    };
    let mut step = |shell: &mut Shell| {
        at += 3;
        assert!(matches!(shell.pointer_moved(at, y), Moved::Window(..)));
    };
    step(&mut f.shell);
    check(&mut f.shell, "the first move", true);
    step(&mut f.shell);
    check(&mut f.shell, "moved", false);
    check(&mut f.shell, "a program's frame, nothing moved", false);
    // Its contents.
    let window = f.shell.taskmgr.as_mut().unwrap();
    window.tab = crate::shell::taskmgr::Tab::Performance;
    f.shell.window_changed();
    assert!(f.shell.picture_sizes().is_empty());
    check(&mut f.shell, "another page", true);
    step(&mut f.shell);
    check(&mut f.shell, "moved after it", true);
    step(&mut f.shell);
    check(&mut f.shell, "and again", false);
    // The colours, and the frame of a window not in use, in a frame of
    // the drag itself.
    theme::set_mode(theme::Mode::Light);
    check(&mut f.shell, "light", true);
    theme::set_mode(theme::Mode::Dark);
    check(&mut f.shell, "dark", true);
    f.shell.taskmgr_focus = false;
    check(&mut f.shell, "without the keyboard", true);
    step(&mut f.shell);
    check(&mut f.shell, "moved without it", false);
}

/// What is not a window going with the pointer is a whole frame, or none.
#[test]
fn a_move_that_changes_more_or_nothing_is_told_as_that() {
    let mut f = fixture("move-other");
    assert!(!f.shell.window_held());
    assert_eq!(f.shell.pointer_moved(500, 300), Moved::Nothing, "over the desktop");
    f.shell.open_settings_home();
    let (x, y) = settings_caption(&f.shell);
    assert_eq!(f.shell.pointer_moved(x, y), Moved::Nothing, "over the caption, nothing held");
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    assert!(matches!(f.shell.pointer_moved(x + 5, y), Moved::Window(..)));
    // The window not in use is part of the background the desktop keeps.
    f.shell.focus_program();
    assert_eq!(f.shell.pointer_moved(x + 9, y), Moved::Shell);
    f.shell.pointer_up(x + 9, y, Button::Left, false);
    assert_eq!(f.shell.pointer_moved(x + 12, y), Moved::Nothing, "let go");
}
