//! Screenshots, and Markup.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Screenshots (#504) ───────────────────────────────────────────────────

/// A 1024x700 screen, each pixel a colour of its own, with a program's
/// window in use at (100,100) 300x200 and one behind it.
fn screen_shot() -> capture::Frozen {
    let (w, h) = (1024, 700);
    let mut image = Surface::new(w, h, 32);
    for y in 0..h {
        for x in 0..w {
            image.pixels[(y * w + x) as usize] = ((x & 0xFF) as u32) << 16 | ((y & 0xFF) as u32) << 8 | ((x >> 8) << 4 | (y >> 8)) as u32;
        }
    }
    capture::Frozen {
        image,
        pointer: (500, 400),
        shape: cursor::Shape::Arrow,
        windows: vec![
            capture::Target { rect: Rect::sized(600, 300, 200, 100), title: "A tooltip".into() },
            capture::Target { rect: Rect::sized(100, 100, 300, 200), title: "Untitled - Notepad".into() },
            capture::Target { rect: Rect::sized(50, 50, 600, 500), title: "Behind".into() },
        ],
        active: Some(1),
        monitors: vec![Rect::sized(0, 0, w, h)],
    }
}

/// The screenshots saved, by name.
fn screenshots_saved(f: &Fixture) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(disk(f, "My Documents/Screenshots"))
        .map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

fn saved_picture(f: &Fixture, name: &str) -> Surface {
    capture::from_png(&std::fs::read(disk(f, &format!("My Documents/Screenshots/{name}"))).unwrap()).expect("a PNG")
}

/// The part of the screen shot at `rect`, as the picture should be.
fn expected(frozen: &capture::Frozen, rect: Rect) -> Vec<u32> {
    let mut out = Vec::new();
    for y in rect.top..rect.bottom {
        for x in rect.left..rect.right {
            out.push(frozen.image.pixels[(y * frozen.image.width + x) as usize]);
        }
    }
    out
}

/// Two paints are the same picture; where they are not, says where: the
/// box of the pixels that differ and the first of them (#909), which a
/// dump of two million pixels does not.
fn assert_same_picture(got: &Surface, want: &Surface) {
    assert_eq!((got.width, got.height), (want.width, want.height));
    let w = got.width as usize;
    let differing: Vec<usize> = (0..got.pixels.len()).filter(|&i| got.pixels[i] != want.pixels[i]).collect();
    let Some(&first) = differing.first() else { return };
    let (xs, ys) = (differing.iter().map(|i| i % w), differing.iter().map(|i| i / w));
    panic!(
        "{} pixels differ, in x {}..={} y {}..={}; the first at ({}, {}): {:#010x} against {:#010x}",
        differing.len(),
        xs.clone().min().unwrap(),
        xs.max().unwrap(),
        ys.clone().min().unwrap(),
        ys.max().unwrap(),
        first % w,
        first / w,
        got.pixels[first],
        want.pixels[first]
    );
}

/// #909: the taskbar's clock is painted from the time, so two paints of
/// the shell either side of a minute's change are not the same picture.
/// A test's own clock stands still (`fixture`), and the two are.
#[test]
fn the_tests_clock_stands_still_between_two_paints_of_the_shell() {
    let f = fixture("still-clock");
    let now = crate::win32::clock::now_us();
    let first = paint_top(&f.shell);
    std::thread::sleep(std::time::Duration::from_millis(2));
    assert_eq!(crate::win32::clock::now_us(), now);
    assert_same_picture(&paint_top(&f.shell), &first);
    // A minute on, the clock reads otherwise, and nothing else does.
    crate::win32::clock::set_now_us(now + 60_000_000);
    let later = paint_top(&f.shell);
    let clock = f.shell.clock_rect();
    let differ: Vec<(i32, i32)> = (0..later.height).flat_map(|y| (0..later.width).map(move |x| (x, y))).filter(|&(x, y)| later.get(x, y) != first.get(x, y)).collect();
    assert!(!differ.is_empty(), "the minute shows");
    assert!(differ.iter().all(|&(x, y)| clock.contains(x, y)), "only the clock changed: {clock:?}, {:?}", differ.first());
    crate::win32::clock::set_now_us(now);
    assert_same_picture(&paint_top(&f.shell), &first);
}

/// #1055: the tray's speaker and the quick settings' volume slider are
/// painted from the master volume, and the tests of one process share the
/// system's mixer: another test turning it down and muting it between two
/// paints changed the night light test's frame. A shell test's mixer is
/// its own: what another thread does to the system's does not reach it.
#[test]
fn a_shell_tests_mixer_is_its_own_and_another_tests_volume_does_not_show() {
    let mut f = fixture("own-mixer");
    let speaker = f.shell.speaker_icon_rect().expect("the speaker");
    click(&mut f.shell, center(speaker));
    assert!(f.shell.quick.is_some(), "the slider shows");
    let first = paint_top(&f.shell);
    let master = || crate::audio::mixer::with(|m| (m.volume, m.muted));
    // Another test (thread) turns the system's mixer down and mutes it,
    // as the sound tests do; then puts it back.
    let elsewhere = |volume, muted| {
        std::thread::spawn(move || {
            let _sound = crate::win32::audio::TEST_MIXER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            crate::audio::mixer::with(|m| {
                let was = (m.volume, m.muted);
                m.set_master(volume, muted);
                was
            })
        })
        .join()
        .unwrap()
    };
    let was = elsewhere(0.1, true);
    assert_eq!(master(), (1.0, false), "the test's own");
    assert_same_picture(&paint_top(&f.shell), &first);
    elsewhere(was.0, was.1);
    // Its own changes do show.
    crate::audio::mixer::with(|m| m.set_master(0.1, true));
    let quiet = paint_top(&f.shell);
    assert_ne!(quiet.pixels, first.pixels);
    assert!(frame_difference(&f.shell, &first, &quiet).contains("Speaker"), "{}", frame_difference(&f.shell, &first, &quiet));
}

#[test]
fn print_screen_freezes_the_screen_a_drag_takes_a_region_and_it_is_copied_saved_and_noticed() {
    // Its two paints have the tray's speaker, drawn from the mixer: a
    // sound test muting the system's between the two changed 22 or 34
    // pixels of the speaker (its waves, x 856..=862 y 680..=691) and
    // nothing else (#909). The test's own mixer (`fixture`) keeps still.
    let mut f = fixture("shot-region");
    // A program is in use.
    f.shell.focus_program();
    let mut plain = Surface::new(1024, 700, 32);
    f.shell.paint(&mut plain, Layer::Top, &[]);
    // Print Screen: the desktop is asked for the screen; nothing else yet.
    assert!(f.shell.key(Key::PrintScreen, Mods::default()));
    assert!(f.shell.wants_screen() && !f.shell.capturing());
    // The screen is composed as it was: nothing of the capture is drawn
    // while it is taken. Then the overlay comes up over it, with the
    // keyboard and the pointer.
    let mut taken = Surface::new(1024, 700, 32);
    f.shell.paint(&mut taken, Layer::Top, &[]);
    assert_same_picture(&taken, &plain);
    let frozen = screen_shot();
    f.shell.screen_taken(frozen.clone());
    assert!(f.shell.capturing() && f.shell.wants_keyboard());
    // The program in use stays in use: it has the keyboard again after.
    assert!(!f.shell.has_focus());
    assert_eq!(f.shell.cursor(700, 600, true), Some(cursor::Shape::Cross));
    assert_eq!(f.shell.capture_spoken().unwrap(), "Screen capture, region. Drag to select an area, or press an arrow key for one to move with the keys. Tab for the toolbar, Escape cancels.");
    // A drag: the region, its pixels exact.
    f.shell.pointer_down(120, 150, Button::Left, true, &[]);
    assert!(f.shell.pointer_move(319, 249));
    f.shell.pointer_up(319, 249, Button::Left, true);
    assert!(!f.shell.capturing());
    let names = screenshots_saved(&f);
    assert_eq!(names.len(), 1);
    assert!(names[0].starts_with("Screenshot ") && names[0].ends_with(".png"), "{names:?}");
    let picture = saved_picture(&f, &names[0]);
    let rect = Rect::new(120, 150, 320, 250);
    assert_eq!((picture.width, picture.height), (200, 100));
    assert_eq!(picture.pixels, expected(&frozen, rect));
    // On the clipboard: CF_DIB (programs get CF_BITMAP from it) and PNG.
    let (dib, png) = super::super::clipboard().with(|c| {
        let find = |f: crate::win32::clipboard::ClipFormat| c.entries.iter().find(|(k, _)| *k == f).map(|(_, d)| d.clone());
        (find(crate::win32::clipboard::ClipFormat::Standard(crate::win32::clipboard::CF_DIB)), find(crate::win32::clipboard::ClipFormat::Named("PNG".into())))
    });
    if let (Some(dib), Some(png)) = (dib, png) {
        // (Another test may have used the clipboard since.)
        if dib.len() == 40 + 200 * 100 * 3 {
            assert_eq!(crate::win32::clipboard::dib_to_surface(&dib).unwrap().pixels, picture.pixels);
            assert_eq!(capture::from_png(&png).unwrap().pixels, picture.pixels);
        }
    }
    // The notice: its thumbnail, open on a click, Copy and Save as.
    let listed = &f.shell.notices().list[0];
    assert_eq!(listed.app, notice::App::screenshots());
    assert_eq!(listed.title, "Screenshot copied and saved");
    assert_eq!(listed.text, format!("My Documents\\Screenshots\\{} (200 \u{d7} 100). Click to open it.", names[0]));
    let guest = format!("C:\\My Documents\\Screenshots\\{}", names[0]);
    assert_eq!(listed.action, notice::Action::OpenFile(guest.clone()));
    assert_eq!(listed.choices.iter().map(|c| (c.label.as_str(), c.action.clone())).collect::<Vec<_>>(), [("Edit", notice::Action::Edit(guest.clone())), ("Copy", notice::Action::CopyPicture(guest.clone())), ("Copy path", notice::Action::CopyPath(guest.clone())), ("Save as...", notice::Action::SaveAs(guest))]);
    let thumb = listed.picture.as_ref().expect("a thumbnail");
    assert_eq!((thumb.width, thumb.height), (200, 100), "a small picture as it is");
    assert!(!listed.sound);
    // The region is offered next time.
    f.shell.key(Key::PrintScreen, Mods::default());
    f.shell.screen_taken(screen_shot());
    assert_eq!(f.shell.capture_session().unwrap().selection, Some(rect));
    assert!(f.shell.key(Key::Escape, Mods::default()));
    assert!(!f.shell.capturing());
    assert_eq!(screenshots_saved(&f).len(), 1, "Esc: nothing taken");
}

#[test]
fn alt_print_screen_takes_the_window_in_use_and_win_print_screen_every_screen_at_once() {
    let mut f = fixture("shot-keys");
    f.shell.focus_program();
    f.shell.key(Key::PrintScreen, Mods { alt: true, ..Mods::default() });
    // At once: the keyboard stays with the program.
    assert!(!f.shell.wants_keyboard());
    let frozen = screen_shot();
    f.shell.screen_taken(frozen.clone());
    assert!(!f.shell.capturing(), "no overlay");
    let names = screenshots_saved(&f);
    assert_eq!(saved_picture(&f, &names[0]).pixels, expected(&frozen, Rect::sized(100, 100, 300, 200)));
    assert!(f.shell.notices().list[0].text.contains("(300 \u{d7} 200)"));
    // Win+Print Screen: the whole screen.
    f.shell.key(Key::PrintScreen, Mods { logo: true, ..Mods::default() });
    f.shell.screen_taken(frozen.clone());
    let names = screenshots_saved(&f);
    assert_eq!(names.len(), 2, "a second name, not the first written over: {names:?}");
    let whole = names.iter().map(|n| saved_picture(&f, n)).find(|p| p.width == 1024).expect("the whole screen");
    assert_eq!(whole.pixels, frozen.image.pixels);
    // With the shell's own window in use (Settings), Alt+Print Screen takes it.
    f.shell.open_settings(settings::Section::Display);
    f.shell.focus_settings();
    let settings_rect = f.shell.settings.as_ref().unwrap().rect;
    f.shell.key(Key::PrintScreen, Mods { alt: true, ..Mods::default() });
    f.shell.screen_taken(frozen);
    assert!(f.shell.notices().list[0].text.contains(&format!("({} \u{d7} {})", settings_rect.width(), settings_rect.height())));
}

/// #2442: Settings, Clipboard has the screenshots' two switches. With
/// "Print Screen opens the capture bar" off, Print Screen takes the whole
/// screen at once, the keyboard left with the program; with "Save
/// screenshots" off it is on the clipboard alone, and the notice says so.
#[test]
fn settings_switches_make_print_screen_copy_the_whole_screen_and_keep_it_off_the_disk() {
    use crate::shell::screenshots::Prefs;
    let mut f = fixture("shot-prefs");
    assert_eq!(f.shell.screenshot_prefs(), Prefs { save: true, overlay: true });
    f.shell.open_settings(settings::Section::Clipboard);
    f.shell.focus_settings();
    let page = f.shell.settings().unwrap().clipboard.as_ref().unwrap();
    assert_eq!(page.shots, Prefs::default());
    let (save, overlay) = (page.save_rect(), page.overlay_rect());
    // The bar off: by the mouse.
    f.shell.pointer_down(overlay.left + 100, overlay.top + 12, Button::Left, true, &[]);
    f.shell.pointer_up(overlay.left + 100, overlay.top + 12, Button::Left, true);
    assert_eq!(f.shell.screenshot_prefs(), Prefs { save: true, overlay: false });
    assert!(!f.shell.settings().unwrap().clipboard.as_ref().unwrap().shots.overlay, "the page shows it");
    f.shell.close_settings();
    f.shell.focus_program();
    assert!(f.shell.key(Key::PrintScreen, Mods::default()));
    assert!(f.shell.wants_screen() && !f.shell.wants_keyboard(), "at once: the program keeps the keyboard");
    let frozen = screen_shot();
    f.shell.screen_taken(frozen.clone());
    assert!(!f.shell.capturing(), "no overlay");
    let names = screenshots_saved(&f);
    assert_eq!(names.len(), 1);
    assert_eq!(saved_picture(&f, &names[0]).pixels, frozen.image.pixels, "the whole screen, without the pointer");
    assert_eq!(f.shell.notices().list[0].title, "Screenshot copied and saved");
    // Win+Shift+S is the overlay still; Escape takes nothing.
    assert!(f.shell.key(Key::Char('s'), Mods { logo: true, shift: true, ..Mods::default() }));
    f.shell.screen_taken(frozen.clone());
    assert!(f.shell.capturing());
    assert!(f.shell.key(Key::Escape, Mods::default()));
    assert!(!f.shell.capturing());
    assert_eq!(screenshots_saved(&f).len(), 1);
    // Saving off: the clipboard alone.
    f.shell.open_settings(settings::Section::Clipboard);
    f.shell.focus_settings();
    f.shell.pointer_down(save.left + 100, save.top + 12, Button::Left, true, &[]);
    f.shell.pointer_up(save.left + 100, save.top + 12, Button::Left, true);
    assert_eq!(f.shell.screenshot_prefs(), Prefs { save: false, overlay: false });
    f.shell.close_settings();
    f.shell.focus_program();
    f.shell.key(Key::PrintScreen, Mods { alt: true, ..Mods::default() });
    f.shell.screen_taken(frozen.clone());
    assert_eq!(screenshots_saved(&f).len(), 1, "nothing more on the disk");
    let listed = &f.shell.notices().list[0];
    assert_eq!(listed.title, "Screenshot copied");
    assert_eq!(listed.text, "300 \u{d7} 200. It is on the clipboard: paste it where you need it.");
    assert_eq!(listed.action, notice::Action::Nothing, "no file to open");
    assert!(listed.choices.is_empty() && listed.picture.is_some());
    let dib = f.shell.clip_system().with(|c| c.entries.iter().find(|(k, _)| *k == crate::win32::clipboard::ClipFormat::Standard(crate::win32::clipboard::CF_DIB)).map(|(_, d)| d.clone()));
    // (Another test may have used the clipboard since.)
    if let Some(dib) = dib.filter(|d| d.len() == 40 + 300 * 200 * 3) {
        assert_eq!(crate::win32::clipboard::dib_to_surface(&dib).unwrap().pixels, expected(&frozen, Rect::sized(100, 100, 300, 200)));
    }
    // "Then edit" edits a file: saved whatever the switch says.
    let shot = capture::Shot { rect: Rect::sized(0, 0, 40, 30), what: "Region".into(), pointer: false };
    f.shell.finish_capture(&frozen, &shot, true);
    assert_eq!(screenshots_saved(&f).len(), 2);
    assert!(f.shell.markup().is_some());
}

/// #2442: a screenshot's file is named by the time it was taken; another
/// in the same second gets a number, and none is written over.
#[test]
fn screenshots_taken_in_the_same_second_get_a_number_and_none_is_written_over() {
    let f = fixture("shot-names");
    let at = crate::win32::clock::SystemTime { year: 2026, month: 12, weekday: 1, day: 28, hour: 9, minute: 5, second: 3, millis: 0 };
    let (first, shown) = f.shell.save_screenshot(b"one", at).unwrap();
    assert_eq!(first, "C:\\My Documents\\Screenshots\\Screenshot 2026-12-28 090503.png");
    assert_eq!(shown, "My Documents\\Screenshots\\Screenshot 2026-12-28 090503.png");
    let (second, _) = f.shell.save_screenshot(b"two", at).unwrap();
    assert_eq!(second, "C:\\My Documents\\Screenshots\\Screenshot 2026-12-28 090503 (2).png");
    let (third, _) = f.shell.save_screenshot(b"three", at).unwrap();
    assert_eq!(third, "C:\\My Documents\\Screenshots\\Screenshot 2026-12-28 090503 (3).png");
    let later = crate::win32::clock::SystemTime { second: 4, ..at };
    assert_eq!(f.shell.save_screenshot(b"four", later).unwrap().0, "C:\\My Documents\\Screenshots\\Screenshot 2026-12-28 090504.png");
    assert_eq!(std::fs::read(disk(&f, "My Documents/Screenshots/Screenshot 2026-12-28 090503.png")).unwrap(), b"one");
    assert_eq!(std::fs::read(disk(&f, "My Documents/Screenshots/Screenshot 2026-12-28 090503 (2).png")).unwrap(), b"two");
    assert_eq!(screenshots_saved(&f).len(), 4);
}

#[test]
fn win_shift_s_opens_the_overlay_the_keyboard_alone_takes_a_window_and_the_choices_are_kept() {
    let mut f = fixture("shot-keyboard");
    f.shell.focus_program();
    let win_shift = Mods { logo: true, shift: true, ..Mods::default() };
    assert!(!f.shell.wants_keyboard());
    assert!(f.shell.key(Key::Char('S'), win_shift));
    // The keyboard is the overlay's from the key on, before the screen is
    // taken: the desktop, asking right after it, tells the program that
    // had it that Shift came up. (In a VM it asked before, Paint kept
    // Shift down, and its next Ctrl+V pasted nothing.)
    assert!(f.shell.wants_keyboard() && !f.shell.capturing());
    f.shell.screen_taken(screen_shot());
    assert!(f.shell.capturing());
    // W: window mode; the window in front first, the arrows go on.
    press(&mut f.shell, Key::Char('w'));
    let spoken = f.shell.capture_spoken().unwrap();
    assert!(spoken.starts_with("Screen capture, window. "), "{spoken}");
    let session = f.shell.capture_session().unwrap();
    // (The pointer at (500,400) is over the window behind.)
    assert_eq!(session.window, Some(2));
    press(&mut f.shell, Key::Up);
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.capturing());
    let names = screenshots_saved(&f);
    assert_eq!(saved_picture(&f, &names[0]).pixels, expected(&screen_shot(), Rect::sized(100, 100, 300, 200)));
    // Window mode is what the overlay opens in next time, from the
    // registry.
    assert_eq!(f.shell.capture_options().mode, capture::Mode::Window);
    f.shell.key(Key::PrintScreen, Mods::default());
    f.shell.screen_taken(screen_shot());
    assert_eq!(f.shell.capture_session().unwrap().options.mode, capture::Mode::Window);
    // Programs' keys are not taken by the overlay's letters elsewhere:
    // Esc closes it, and a W after goes nowhere near it.
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.capturing() && !f.shell.wants_screen());
}

#[test]
fn a_delay_counts_down_without_the_keyboard_and_takes_the_screen_again_when_the_time_is_up() {
    let mut f = fixture("shot-delay");
    f.shell.key(Key::PrintScreen, Mods::default());
    f.shell.screen_taken(screen_shot());
    // D: three seconds; a drag picks the region.
    press(&mut f.shell, Key::Char('d'));
    f.shell.pointer_down(10, 400, Button::Left, true, &[]);
    f.shell.pointer_up(59, 449, Button::Left, true);
    assert!(!f.shell.capturing() && screenshots_saved(&f).is_empty(), "not yet");
    assert_eq!(f.shell.capture_countdown(), Some(3));
    // The programs have the keyboard meanwhile (a menu can be opened).
    f.shell.focus_program();
    assert!(!f.shell.wants_keyboard());
    let now = crate::shell::now();
    f.shell.capture_tick(now + Duration::from_millis(1100));
    assert_eq!(f.shell.capture_countdown(), Some(2));
    // The countdown is drawn, and never in the picture: the screen is
    // taken once it is gone.
    let mut with = Surface::new(1024, 700, 32);
    f.shell.paint(&mut with, Layer::Top, &[]);
    assert!(f.shell.capture_tick(now + Duration::from_secs(4)));
    assert!(f.shell.wants_screen() && f.shell.capture_countdown().is_none());
    let mut without = Surface::new(1024, 700, 32);
    f.shell.paint(&mut without, Layer::Top, &[]);
    assert_ne!(with.pixels, without.pixels);
    // The screen now (a menu opened): that is what is saved.
    let mut later = screen_shot();
    for p in &mut later.image.pixels {
        *p ^= 0x00FF_00FF;
    }
    f.shell.screen_taken(later.clone());
    let names = screenshots_saved(&f);
    assert_eq!(saved_picture(&f, &names[0]).pixels, expected(&later, Rect::new(10, 400, 60, 450)));
    // A countdown is called off by Print Screen, or a click on it.
    f.shell.start_capture(screenshots::After::AllScreens, 5);
    assert!(f.shell.key(Key::PrintScreen, Mods::default()));
    assert!(f.shell.capture_countdown().is_none() && !f.shell.wants_screen());
    f.shell.start_capture(screenshots::After::AllScreens, 5);
    let (pill, _) = capture::countdown(Rect::sized(0, 0, 1024, 700), 5, panel::Scale::NORMAL);
    click(&mut f.shell, center(pill));
    assert!(f.shell.capture_countdown().is_none());
    assert_eq!(screenshots_saved(&f).len(), 1);
}

#[test]
fn the_notice_opens_copies_and_saves_the_screenshot_as_png_or_bmp() {
    let mut f = fixture("shot-notice");
    f.shell.key(Key::PrintScreen, Mods { logo: true, ..Mods::default() });
    let frozen = screen_shot();
    f.shell.screen_taken(frozen.clone());
    let names = screenshots_saved(&f);
    let guest = format!("C:\\My Documents\\Screenshots\\{}", names[0]);
    // Its card shows the thumbnail.
    assert!(f.shell.tick_notice(crate::shell::now()));
    let id = f.shell.notices().banners[0].notice.id;
    let card = f.shell.banner_rect(id).unwrap();
    assert!(card.height() > 100, "the card has room for the picture: {card:?}");
    // Save as: a path to type; .bmp saves a bitmap.
    let save = f.shell.banner_parts().into_iter().find(|i| i.name == "Save as...").unwrap().rect;
    click(&mut f.shell, center(save));
    assert_eq!(f.shell.dialog_title(), Some("Save screenshot as"));
    let DialogKind::SaveAs { edit, .. } = &f.shell.dialog.as_ref().unwrap().kind else { panic!("the save dialog") };
    assert_eq!(edit.text, guest);
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "C:\\My Documents\\shot.bmp");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.dialog.is_none());
    let bmp = std::fs::read(disk(&f, "My Documents/shot.bmp")).unwrap();
    assert_eq!(&bmp[..2], b"BM");
    assert_eq!(crate::win32::clipboard::dib_to_surface(&bmp[14..]).unwrap().pixels, frozen.image.pixels);
    // A name without .png gets it; a file there already is not written
    // over: the dialog stays and says so.
    f.shell.screenshot_action(notice::Action::SaveAs(guest.clone()));
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "C:\\My Documents\\copy");
    press(&mut f.shell, Key::Enter);
    assert_eq!(capture::from_png(&std::fs::read(disk(&f, "My Documents/copy.png")).unwrap()).unwrap().pixels, frozen.image.pixels);
    f.shell.screenshot_action(notice::Action::SaveAs(guest.clone()));
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "C:\\My Documents\\copy.png");
    press(&mut f.shell, Key::Enter);
    let dialog = f.shell.dialog.as_ref().expect("still asking");
    assert!(dialog.lines.join(" ").contains("'copy.png' already exists"), "{:?}", dialog.lines);
    press(&mut f.shell, Key::Escape);
    // Copy path: its path, as text, one click.
    f.shell.screenshot_action(notice::Action::CopyPath(guest.clone()));
    assert_eq!(launcher::clipboard_text().as_deref(), Some(guest.as_str()));
    // Open: nothing else opens .png files here, so the shell's picture
    // viewer (#616); its O opens the folder with it chosen.
    f.shell.screenshot_action(notice::Action::OpenFile(guest.clone()));
    let viewer = f.shell.viewer().expect("the picture viewer");
    assert_eq!(viewer.path(), guest);
    assert_eq!(viewer.picture.as_ref().unwrap().pixels, frozen.image.pixels);
    press(&mut f.shell, Key::Char('o'));
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\My Documents\\Screenshots"));
    let explorer = f.shell.explorer.as_ref().unwrap();
    assert_eq!(explorer.entries[explorer.selected.unwrap()].name, names[0]);
    f.shell.close_viewer();
    // A file gone: said so.
    std::fs::remove_file(disk(&f, &format!("My Documents/Screenshots/{}", names[0]))).unwrap();
    f.shell.screenshot_action(notice::Action::CopyPicture(guest));
    assert_eq!(f.shell.dialog_title(), Some("Screenshots"));
}

#[test]
fn a_standard_user_saves_screenshots_in_their_pictures_and_save_as_where_they_may_not_says_so_and_stays() {
    // (In a VM a standard user's Save as to C:\ said "Access is denied" in a
    // message: the dialog was gone and the name typed with it.)
    let mut f = fixture("shot-standard");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    add_account("Bob", "pw", AccountType::Standard);
    log_on_as(&mut f, 1, "pw");
    f.shell.key(Key::PrintScreen, Mods { logo: true, ..Mods::default() });
    f.shell.screen_taken(screen_shot());
    let dir = disk(&f, "Users/Bob/Pictures/Screenshots");
    let names: Vec<String> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names.len(), 1, "in Bob's own Pictures");
    let guest = format!("C:\\Users\\Bob\\Pictures\\Screenshots\\{}", names[0]);
    f.shell.screenshot_action(notice::Action::SaveAs(guest));
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "C:\\shot.bmp");
    press(&mut f.shell, Key::Enter);
    let dialog = f.shell.dialog.as_ref().expect("the dialog stays");
    assert!(matches!(dialog.kind, DialogKind::SaveAs { .. }));
    assert!(dialog.lines.join(" ").contains("administrator's permission to save in C:\\"), "{:?}", dialog.lines);
    assert!(!disk(&f, "shot.bmp").exists());
    // Another folder, his own: saved.
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "C:\\Users\\Bob\\Documents\\shot.bmp");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.dialog.is_none());
    assert_eq!(&std::fs::read(disk(&f, "Users/Bob/Documents/shot.bmp")).unwrap()[..2], b"BM");
    end_accounts();
}

#[test]
fn the_quick_settings_screenshot_tile_closes_the_panel_and_opens_the_overlay_over_the_screen_without_it() {
    let mut f = fixture("shot-tile");
    let speaker = f.shell.tray_icon_rect_of(tray::TrayIcon::Speaker).expect("the speaker");
    click(&mut f.shell, center(speaker));
    let panel = f.shell.quick.as_ref().unwrap().rect;
    let mut before = Surface::new(1024, 700, 32);
    f.shell.paint(&mut before, Layer::Top, &[]);
    let tile = quick_item(&f.shell, quick::Id::Tile(quick::Tile::Screenshot));
    click(&mut f.shell, center(tile));
    // The panel is gone before the screen is taken: it is not in it.
    assert!(f.shell.quick.is_none());
    assert!(f.shell.wants_screen());
    let mut screen = Surface::new(1024, 700, 32);
    f.shell.paint(&mut screen, Layer::Top, &[]);
    let inside = |s: &Surface| (panel.top..panel.bottom).flat_map(|y| (panel.left..panel.right).map(move |x| (x, y))).map(|(x, y)| s.pixels[(y * 1024 + x) as usize]).collect::<Vec<_>>();
    assert_ne!(inside(&before), inside(&screen), "the panel was drawn there, and is no longer");
    let mut plain = Surface::new(1024, 700, 32);
    fixture("shot-tile-plain").shell.paint(&mut plain, Layer::Top, &[]);
    // (Above the taskbar the speaker's tooltip, from the click that opened
    // the panel, may show: not the panel's.)
    let differ: Vec<(i32, i32)> = (panel.top..panel.bottom - 24).flat_map(|y| (panel.left..panel.right).map(move |x| (x, y))).filter(|&(x, y)| screen.pixels[(y * 1024 + x) as usize] != plain.pixels[(y * 1024 + x) as usize]).collect();
    assert!(differ.is_empty(), "nothing of it on the screen taken: {} differ, first {:?} last {:?} in {panel:?}", differ.len(), differ.first(), differ.last());
    f.shell.screen_taken(screen_shot());
    assert!(f.shell.capturing());
}

#[test]
fn the_launchers_take_a_screenshot_starts_the_overlay_or_the_full_screen() {
    let mut f = fixture("shot-launcher");
    f.shell.launcher_do(launcher::model::Do::Screenshot(capture::Mode::Window, 0));
    assert!(f.shell.wants_screen());
    f.shell.screen_taken(screen_shot());
    assert_eq!(f.shell.capture_session().unwrap().options.mode, capture::Mode::Window);
    press(&mut f.shell, Key::Escape);
    f.shell.launcher_do(launcher::model::Do::Screenshot(capture::Mode::Screen, 5));
    assert_eq!(f.shell.capture_countdown(), Some(5));
    assert!(f.shell.capture_tick(crate::shell::now() + Duration::from_secs(6)));
    f.shell.screen_taken(screen_shot());
    assert!(!f.shell.capturing());
    assert_eq!(screenshots_saved(&f).len(), 1);
}

#[test]
fn no_screenshot_over_the_log_on_or_locked_screen() {
    let mut f = fixture("shot-secure");
    f.shell.security_options();
    assert!(f.shell.secure_shown());
    f.shell.key(Key::PrintScreen, Mods::default());
    assert!(!f.shell.wants_screen());
}

// ── Markup (#615); a screenshot's notice after a restart (#617) ─────────

/// The clipboard's "PNG", as a picture, when it has one.
fn clipboard_png() -> Option<Surface> {
    use crate::win32::clipboard::ClipFormat;
    super::super::clipboard().with(|c| c.entries.iter().find(|(k, _)| *k == ClipFormat::Named("PNG".into())).map(|(_, d)| d.clone())).and_then(|png| capture::from_png(&png))
}

/// Whether the clipboard still holds the markup's picture as it put it
/// there (another test may have used it since): then its PNG is `picture`.
fn clipboard_follows(f: &Fixture, guest: &str, picture: &Surface) {
    let Some((path, sequence)) = f.shell.screenshots.copied.clone() else { panic!("copied") };
    assert_eq!(path, guest);
    if sequence == capture::clipboard_sequence(&super::super::clipboard()) {
        if let Some(png) = clipboard_png() {
            if sequence == capture::clipboard_sequence(&super::super::clipboard()) {
                assert_eq!(png.pixels, picture.pixels);
            }
        }
    }
}

#[test]
fn the_notices_edit_opens_the_markup_whose_blur_goes_over_the_file_its_thumbnail_and_the_clipboard() {
    let mut f = fixture("markup-notice");
    f.shell.key(Key::PrintScreen, Mods { logo: true, ..Mods::default() });
    let frozen = screen_shot();
    f.shell.screen_taken(frozen.clone());
    let names = screenshots_saved(&f);
    let guest = format!("C:\\My Documents\\Screenshots\\{}", names[0]);
    // The card's buttons: Edit first.
    assert!(f.shell.tick_notice(crate::shell::now()));
    let id = f.shell.notices().banners[0].notice.id;
    let card = f.shell.banner_rect(id).unwrap();
    let labels: Vec<String> = f.shell.banner_parts().into_iter().filter(|i| i.rect.height() < card.height() && i.name != "Dismiss").map(|i| i.name).collect();
    assert_eq!(labels, ["Edit", "Copy", "Copy path", "Save as..."]);
    let edit = f.shell.banner_parts().into_iter().find(|i| i.name == "Edit").unwrap().rect;
    click(&mut f.shell, center(edit));
    // (Used, the notice goes, as with its other buttons.)
    assert!(f.shell.notices().list.is_empty());
    let editor = f.shell.markup().expect("the markup window");
    assert_eq!(editor.path, guest);
    assert_eq!(editor.doc.picture().pixels, frozen.image.pixels);
    assert!(f.shell.wants_keyboard() && f.shell.has_focus());
    assert!(editor.rect.left >= 0 && editor.rect.right <= 1024 && editor.rect.bottom <= 700 - TASKBAR_HEIGHT, "{:?}", editor.rect);
    // A blur from the keyboard alone: B, an arrow key makes one in the
    // middle, Enter keeps it.
    press(&mut f.shell, Key::Char('b'));
    press(&mut f.shell, Key::Right);
    press(&mut f.shell, Key::Enter);
    let spoken = f.shell.markup_spoken().unwrap();
    assert!(spoken.starts_with(&format!("Markup, {}, 1024 by 700 pixels, 1 change, not saved. Blur, pixelate.", names[0])), "{spoken}");
    let edited = f.shell.markup().unwrap().doc.picture().clone();
    let blurred = Rect::sized(256, 175, 512, 350);
    assert_ne!(edited.pixels[(300 * 1024 + 300) as usize], frozen.image.pixels[(300 * 1024 + 300) as usize]);
    // The clipboard held the screenshot: once the picture stays still it
    // holds the blurred one (never the clear one).
    assert_ne!(f.shell.screenshots.copied_version, f.shell.markup().unwrap().doc.version());
    f.shell.capture_tick(crate::shell::now() + Duration::from_secs(1));
    assert_eq!(f.shell.screenshots.copied_version, f.shell.markup().unwrap().doc.version());
    clipboard_follows(&f, &guest, &edited);
    // Ctrl+S: over the file; its pixels under the blur are gone.
    f.shell.key(Key::Char('s'), Mods { ctrl: true, ..Mods::default() });
    let saved = saved_picture(&f, &names[0]);
    assert_eq!(saved.pixels, edited.pixels);
    for y in 0..700 {
        for x in 0..1024 {
            let at = (y * 1024 + x) as usize;
            if !blurred.contains(x, y) {
                assert_eq!(saved.pixels[at], frozen.image.pixels[at], "outside the blur at {x}, {y}");
            } else {
                // A block of 87 pixels (a quarter of its height).
                let corner = (((y - 175) / 87 * 87 + 175) * 1024 + (x - 256) / 87 * 87 + 256) as usize;
                assert_eq!(saved.pixels[at], saved.pixels[corner], "one colour a block at {x}, {y}");
            }
        }
    }
    assert!(!f.shell.markup().unwrap().doc.dirty());
    // Copy, Ctrl+C: CF_DIB and PNG of it.
    f.shell.key(Key::Char('c'), Mods { ctrl: true, ..Mods::default() });
    clipboard_follows(&f, &guest, &edited);
    // Saved: Esc closes at once, and the keyboard is no longer its.
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.markup().is_none() && !f.shell.markup_focused());
}

#[test]
fn the_overlays_then_edit_opens_the_markup_a_mouse_line_and_closing_with_changes_asks() {
    let mut f = fixture("markup-overlay");
    f.shell.focus_program();
    f.shell.key(Key::PrintScreen, Mods::default());
    let frozen = screen_shot();
    f.shell.screen_taken(frozen.clone());
    // E: then edit, kept for next time.
    press(&mut f.shell, Key::Char('e'));
    f.shell.pointer_down(120, 150, Button::Left, true, &[]);
    f.shell.pointer_move(319, 249);
    f.shell.pointer_up(319, 249, Button::Left, true);
    assert!(!f.shell.capturing());
    assert!(f.shell.capture_options().edit);
    let names = screenshots_saved(&f);
    let region = expected(&frozen, Rect::new(120, 150, 320, 250));
    let editor = f.shell.markup().expect("the markup window, at once");
    assert_eq!(editor.doc.picture().pixels, region);
    // In front of the program in use, with the keyboard.
    assert!(f.shell.has_focus() && f.shell.markup_focused());
    // A line by the mouse on the picture; Shift held makes it straight.
    let (x0, y0) = editor.to_screen((20, 20));
    let (x1, y1) = editor.to_screen((150, 80));
    f.shell.pointer_move(x0, y0);
    assert_eq!(f.shell.cursor(x0, y0, true), Some(cursor::Shape::Cross));
    f.shell.pointer_down(x0, y0, Button::Left, true, &[]);
    f.shell.pointer_move(x0 + 30, y0 + 40);
    assert!(f.shell.modifiers(Mods { shift: true, ..Mods::default() }), "Shift while drawing: redrawn");
    f.shell.pointer_move(x1, y1);
    f.shell.pointer_up(x1, y1, Button::Left, true);
    f.shell.modifiers(Mods::default());
    let editor = f.shell.markup().unwrap();
    assert!(matches!(editor.doc.last(), Some(markup::Mark::Stroke { points, .. }) if points == &vec![(20, 20), (150, 80)]), "{:?}", editor.doc.last());
    // A click on a program's window: the keyboard is the program's again;
    // a click on the window: its again.
    f.shell.pointer_down(1000, 10, Button::Left, true, &[]);
    f.shell.pointer_up(1000, 10, Button::Left, true);
    f.shell.focus_program();
    assert!(!f.shell.markup_focused() && !f.shell.key(Key::Char('h'), Mods::default()));
    let caption = f.shell.markup().unwrap().caption_rect();
    click(&mut f.shell, (caption.left + 40, caption.top + 5));
    assert!(f.shell.markup_focused());
    // Dragged by its caption, it moves.
    let rect = f.shell.markup().unwrap().rect;
    f.shell.pointer_down(caption.left + 40, caption.top + 5, Button::Left, false, &[]);
    f.shell.pointer_move(caption.left + 10, caption.top + 25);
    f.shell.pointer_up(caption.left + 10, caption.top + 25, Button::Left, false);
    assert_eq!(f.shell.markup().unwrap().rect, rect.offset(-30, 20));
    // Esc with a change: asked; N closes it, the file as it was taken.
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.markup().unwrap().asking);
    press(&mut f.shell, Key::Char('n'));
    assert!(f.shell.markup().is_none());
    assert_eq!(saved_picture(&f, &names[0]).pixels, region);
}

#[test]
fn the_markups_save_as_writes_the_edited_picture_and_edits_that_file_from_then_on() {
    let mut f = fixture("markup-save-as");
    f.shell.key(Key::PrintScreen, Mods { logo: true, ..Mods::default() });
    f.shell.screen_taken(screen_shot());
    let names = screenshots_saved(&f);
    let guest = format!("C:\\My Documents\\Screenshots\\{}", names[0]);
    f.shell.screenshot_action(notice::Action::Edit(guest.clone()));
    // A crop from the keyboard, then Ctrl+Shift+S.
    press(&mut f.shell, Key::Char('c'));
    f.shell.key(Key::Left, Mods { shift: true, ctrl: true, ..Mods::default() });
    f.shell.key(Key::Char('S'), Mods { shift: true, ctrl: true, ..Mods::default() });
    assert_eq!(f.shell.dialog_title(), Some("Save screenshot as"));
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "C:\\My Documents\\edited.bmp");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.dialog.is_none());
    let bmp = std::fs::read(disk(&f, "My Documents/edited.bmp")).unwrap();
    let back = capture::from_file(&bmp).unwrap();
    assert_eq!((back.width, back.height), (1014, 700));
    assert_eq!(back.pixels, f.shell.markup().unwrap().doc.picture().pixels);
    // The screenshot itself is as taken; the window edits the copy now.
    assert_eq!(saved_picture(&f, &names[0]).width, 1024);
    let editor = f.shell.markup().unwrap();
    assert_eq!((editor.path.as_str(), editor.doc.dirty()), ("C:\\My Documents\\edited.bmp", false));
    // Opening another picture while it has changes: it stays, and says so.
    press(&mut f.shell, Key::Char('p'));
    press(&mut f.shell, Key::Enter);
    press(&mut f.shell, Key::Right);
    press(&mut f.shell, Key::Enter);
    f.shell.screenshot_action(notice::Action::Edit(guest));
    let editor = f.shell.markup().unwrap();
    assert_eq!(editor.path, "C:\\My Documents\\edited.bmp");
    assert!(editor.message.as_deref().is_some_and(|m| m.starts_with("Save or close edited.bmp first")));
    // Ctrl+S writes a bitmap over the bitmap.
    ctrl(&mut f.shell, 's');
    let bmp = std::fs::read(disk(&f, "My Documents/edited.bmp")).unwrap();
    assert_eq!(&bmp[..2], b"BM");
    assert_eq!(capture::from_file(&bmp).unwrap().pixels, f.shell.markup().unwrap().doc.picture().pixels);
}

#[test]
fn a_screenshots_notice_keeps_its_buttons_and_gets_its_thumbnail_back_after_a_restart() {
    let mut f = fixture("notice-shot-restart");
    f.shell.key(Key::PrintScreen, Mods { logo: true, ..Mods::default() });
    f.shell.screen_taken(screen_shot());
    f.shell.tick_notice(crate::shell::now());
    let before = f.shell.notices().list[0].clone();
    assert!(before.picture.is_some());
    // A restart: the list comes back with the buttons, without pictures.
    let mut again = Shell::new(f.shell.volume.clone(), Vec::new());
    again.set_screen(1024, 700);
    again.tick_notice(crate::shell::now());
    let back = again.notices().list[0].clone();
    assert_eq!((back.title.as_str(), &back.choices, &back.action), (before.title.as_str(), &before.choices, &before.action));
    assert!(back.picture.is_none());
    // Made again from its file, once.
    assert!(again.capture_tick(crate::shell::now()));
    assert_eq!(again.notices().list[0].picture, before.picture);
    assert!(!again.capture_tick(crate::shell::now()));
    // Its buttons work as before: Edit opens it. Saved with a blur, the
    // notice shows it as it is now.
    let edit = back.choices.iter().find(|c| c.label == "Edit").unwrap().action.clone();
    again.screenshot_action(edit);
    assert!(again.markup().is_some());
    press(&mut again, Key::Char('b'));
    press(&mut again, Key::Down);
    ctrl(&mut again, 's');
    let thumbnail = capture::thumbnail(again.markup().unwrap().doc.picture(), (300, 120));
    assert_ne!(Some(&thumbnail), before.picture.as_ref());
    assert_eq!(again.notices().list[0].picture.as_ref(), Some(&thumbnail));
    // The file gone: no picture, and no trying again and again.
    let names = screenshots_saved(&f);
    std::fs::remove_file(disk(&f, &format!("My Documents/Screenshots/{}", names[0]))).unwrap();
    let mut third = Shell::new(f.shell.volume.clone(), Vec::new());
    third.set_screen(1024, 700);
    third.tick_notice(crate::shell::now());
    assert!(!third.capture_tick(crate::shell::now()));
    assert!(third.notices().list[0].picture.is_none());
    assert_eq!(third.notices().list[0].choices.len(), 4);
}
