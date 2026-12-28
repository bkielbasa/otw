//! The picture viewer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[test]
fn a_picture_opens_in_the_viewer_which_goes_through_its_folder_copies_edits_and_deletes() {
    // #616: a double click on a .png said there was no program for it.
    let mut f = fixture("viewer");
    let a = picture_file(&f, "My Documents/Pics/a.png", 40, 30, 0x112233);
    let b = picture_file(&f, "My Documents/Pics/b.png", 20, 10, 0x445566);
    std::fs::write(disk(&f, "My Documents/Pics/notes.txt"), b"x").unwrap();
    // In the folder window: a double click on it.
    f.shell.explore(parse_path("\\My Documents\\Pics"));
    let at = f.shell.explorer.as_ref().unwrap().entries.iter().position(|e| e.name == "a.png").unwrap();
    f.shell.explorer.as_mut().unwrap().selected = Some(at);
    press(&mut f.shell, Key::Enter);
    let viewer = f.shell.viewer().expect("the viewer");
    let names: Vec<&str> = viewer.files.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["a.png", "b.png"]);
    assert_eq!(viewer.picture.as_ref().unwrap().pixels, a.pixels);
    assert!(f.shell.viewer_focused() && f.shell.has_focus() && f.shell.wants_keyboard());
    assert!(f.shell.take_launch().is_none(), "no program started");
    // The keyboard: on to the next picture.
    press(&mut f.shell, Key::Right);
    assert_eq!(f.shell.viewer().unwrap().picture.as_ref().unwrap().pixels, b.pixels);
    assert!(f.shell.viewer_spoken().unwrap().starts_with("Pictures, b.png, 20 by 10 pixels"));
    // Ctrl+C: the picture on the clipboard, as a screenshot is.
    let before = capture::clipboard_sequence(&super::super::clipboard());
    ctrl(&mut f.shell, 'c');
    assert_ne!(capture::clipboard_sequence(&super::super::clipboard()), before, "put on the clipboard");
    assert_eq!(f.shell.viewer().unwrap().message.as_deref(), Some("Copied to the clipboard."));
    // E: the markup window on it, in front with the keyboard.
    press(&mut f.shell, Key::Char('e'));
    assert_eq!(f.shell.markup().unwrap().path, "C:\\My Documents\\Pics\\b.png");
    assert!(f.shell.markup_focused() && !f.shell.viewer_focused());
    f.shell.close_markup();
    // A click on the viewer gives it the keyboard back.
    let caption = f.shell.viewer().unwrap().caption_rect();
    click(&mut f.shell, (caption.left + 40, caption.top + 10));
    assert!(f.shell.viewer_focused());
    // Delete: asked as the folder window asks, then to the Recycle Bin;
    // the viewer goes on to what is left.
    press(&mut f.shell, Key::Delete);
    assert_eq!(f.shell.dialog_title(), Some("Delete File"));
    press(&mut f.shell, Key::Enter);
    assert!(!disk(&f, "My Documents/Pics/b.png").exists());
    assert_eq!(f.shell.bin_items().len(), 1);
    let viewer = f.shell.viewer().unwrap();
    assert_eq!((viewer.files.len(), viewer.name()), (1, "a.png"));
    assert_eq!(viewer.picture.as_ref().unwrap().pixels, a.pixels);
    // The last one deleted: it closes.
    press(&mut f.shell, Key::Delete);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.viewer().is_none() && !f.shell.viewer_focused());
}

/// #2058: the viewer in use over a program's window closed (its window on
/// Windows is its own process's): that window gets the foreground back,
/// as Task Manager's does; one not in use when it closes hands nothing on.
#[test]
fn the_viewer_closed_over_the_program_in_use_hands_the_keyboard_back() {
    let mut f = fixture("viewer-hand-on");
    picture_file(&f, "My Documents/a.png", 4, 4, 0);
    f.shell.focus_program();
    f.shell.open_path(parse_path("\\My Documents\\a.png"), 0);
    assert!(f.shell.viewer_focused() && f.shell.has_focus());
    f.shell.close_viewer();
    assert!(!f.shell.has_focus() && f.shell.take_hand_on());
    f.shell.open_path(parse_path("\\My Documents\\a.png"), 0);
    f.shell.focus_program();
    f.shell.close_viewer();
    assert!(!f.shell.take_hand_on(), "the program had it already");
}

#[test]
fn a_program_registered_for_pictures_keeps_them_and_paint_keeps_bmp() {
    let mut f = fixture("viewer-assoc");
    picture_file(&f, "My Documents/a.png", 4, 4, 0);
    picture_file(&f, "My Documents/c.bmp", 4, 4, 0);
    // A fresh OTW: the viewer opens .png; Paint (in WIN.INI) has .bmp.
    f.shell.open_path(parse_path("\\My Documents\\a.png"), 0);
    assert!(f.shell.viewer().is_some());
    f.shell.close_viewer();
    f.shell.open_path(parse_path("\\My Documents\\c.bmp"), 0);
    assert!(f.shell.viewer().is_none());
    let launch = f.shell.take_launch().expect("Paint");
    assert!(launch.path.eq_ignore_ascii_case("\\WINDOWS\\MSPAINT.EXE"), "{}", launch.path);
    // IrfanView installed, registered for .png: it opens them now.
    let program = "C:\\Program Files\\IrfanView\\i_view32.exe";
    std::fs::create_dir_all(disk(&f, "Program Files/IrfanView")).unwrap();
    std::fs::write(disk(&f, "Program Files/IrfanView/i_view32.exe"), b"MZ").unwrap();
    crate::win32::registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\.png", "", b"IrfanView.png");
    crate::win32::registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\IrfanView.png\\shell\\open\\command", "", format!("\"{program}\" \"%1\"").as_bytes());
    f.shell.open_path(parse_path("\\My Documents\\a.png"), 0);
    assert!(f.shell.viewer().is_none());
    let launch = f.shell.take_launch().expect("IrfanView");
    assert_eq!(launch.path, "\\Program Files\\IrfanView\\i_view32.exe");
    // Its program gone (uninstalled, the class left behind): the viewer
    // again.
    std::fs::remove_file(disk(&f, "Program Files/IrfanView/i_view32.exe")).unwrap();
    f.shell.open_path(parse_path("\\My Documents\\a.png"), 0);
    assert!(f.shell.viewer().is_some());
}

#[test]
fn a_programs_shell_execute_of_a_picture_opens_the_viewer_and_default_apps_offers_it() {
    // #1031: what a program hands ShellExecute with nothing registered
    // comes as a request for the viewer, which shows it as a double click
    // would; a program there for the kind keeps it.
    use crate::win32::explorer::{self, Request};
    let mut f = fixture("viewer-execute");
    crate::win32::prompt::attach_host();
    let a = picture_file(&f, "My Documents/a.png", 6, 4, 0x123456);
    assert!(explorer::ask(Request::Picture("C:\\My Documents\\a.png".into())));
    f.shell.poll_prompts();
    let viewer = f.shell.viewer().expect("the viewer");
    assert_eq!(viewer.path(), "C:\\My Documents\\a.png");
    assert_eq!(viewer.picture.as_ref().unwrap().pixels, a.pixels);
    assert!(f.shell.viewer_focused() && f.shell.take_launch().is_none());
    f.shell.close_viewer();
    // A file that is not there, or no picture: nothing.
    explorer::ask(Request::Picture("C:\\My Documents\\gone.png".into()));
    f.shell.poll_prompts();
    assert!(f.shell.viewer().is_none());
    // IrfanView installed for .png: Default apps offers it and the viewer.
    let program = "C:\\Program Files\\IrfanView\\i_view32.exe";
    std::fs::create_dir_all(disk(&f, "Program Files/IrfanView")).unwrap();
    std::fs::write(disk(&f, "Program Files/IrfanView/i_view32.exe"), b"MZ").unwrap();
    crate::win32::registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\.png", "", b"IrfanView.png");
    crate::win32::registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\IrfanView.png\\shell\\open\\command", "", format!("\"{program}\" \"%1\"").as_bytes());
    f.shell.open_settings(settings::Section::Apps);
    let page = f.shell.settings.as_mut().unwrap().apps.as_mut().unwrap();
    // Every kind of picture is listed, the viewer among its choices.
    for ext in crate::win32::assoc::PICTURE_EXTENSIONS {
        let kind = page.kinds.iter().find(|k| k.ext == ext).unwrap_or_else(|| panic!("{ext} listed"));
        assert_eq!(kind.choices.last().map(|h| h.name.as_str()), Some("Picture viewer"), "{ext}");
    }
    // .gif: nothing else opens it, so the viewer does.
    let gif = page.kinds.iter().find(|k| k.ext == ".gif").unwrap();
    assert_eq!(gif.current.as_ref().map(|h| h.name.as_str()), Some("Picture viewer"));
    page.show_kind(".png");
    let kind = page.kinds.iter().find(|k| k.ext == ".png").unwrap();
    let names: Vec<&str> = kind.choices.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["I_view32", "Picture viewer"]);
    assert_eq!(kind.current.as_ref().map(|h| h.name.as_str()), Some("I_view32"));
    // The program's request now changes nothing: IrfanView keeps .png.
    explorer::ask(Request::Picture("C:\\My Documents\\a.png".into()));
    f.shell.poll_prompts();
    assert!(f.shell.viewer().is_none());
    // The viewer chosen: it opens .png over IrfanView, from a double click
    // and from a program's request.
    let page = f.shell.settings.as_mut().unwrap().apps.as_mut().unwrap();
    let at = center(page.choice_rect(1));
    click(&mut f.shell, at);
    let page = f.shell.settings.as_ref().unwrap().apps.as_ref().unwrap();
    let kind = page.kinds.iter().find(|k| k.ext == ".png").unwrap();
    assert_eq!(kind.current.as_ref().map(|h| h.name.as_str()), Some("Picture viewer"));
    f.shell.open_path(parse_path("\\My Documents\\a.png"), 0);
    assert!(f.shell.viewer().is_some() && f.shell.take_launch().is_none());
    f.shell.close_viewer();
    explorer::ask(Request::Picture("C:\\My Documents\\a.png".into()));
    f.shell.poll_prompts();
    assert!(f.shell.viewer().is_some());
}

#[test]
fn the_viewer_and_the_markup_window_take_the_wheel_over_programs_and_the_one_used_last_is_in_front() {
    let mut f = fixture("viewer-front");
    picture_file(&f, "My Documents/big.png", 3000, 2000, 0x808080);
    f.shell.open_path(parse_path("\\My Documents\\big.png"), 0);
    let room = f.shell.viewer().unwrap().room();
    let (x, y) = center(room);
    assert!(f.shell.top_window_at(x, y), "the desktop gives it the wheel");
    let fit = f.shell.viewer().unwrap().percent();
    f.shell.set_modifiers(Mods { ctrl: true, ..Mods::default() });
    assert!(f.shell.wheel(x, y, 1));
    f.shell.set_modifiers(Mods::default());
    assert_eq!(f.shell.viewer().unwrap().percent(), crate::shell::zoom::step(fit, true));
    // Edit: the markup window, in front, takes the wheel and the keys.
    press(&mut f.shell, Key::Char('e'));
    let markup = f.shell.markup().unwrap().rect;
    assert!(markup.contains(x, y));
    f.shell.set_modifiers(Mods { ctrl: true, ..Mods::default() });
    f.shell.wheel(x, y, 1);
    f.shell.set_modifiers(Mods::default());
    assert_ne!(f.shell.markup().unwrap().zoom, crate::shell::zoom::Zoom::Fit);
    // Both are shown to Alt+Print Screen's window picking, front first.
    let own = f.shell.own_windows();
    assert!(own[0].title.ends_with("- Markup") && own[1].title == "big.png - Pictures", "{:?}", own.iter().map(|t| &t.title).collect::<Vec<_>>());
}

/// #2442: R turns what shows and Ctrl+S saves it turned as a new PNG
/// beside the file (none written over, the file itself untouched); F11
/// puts the picture on the whole screen and Escape brings the window back.
#[test]
fn the_viewer_turns_a_picture_saves_a_copy_beside_it_and_shows_it_on_the_whole_screen() {
    let mut f = fixture("viewer-turn");
    let mut picture = Surface::new(4, 2, 32);
    picture.pixels = vec![1, 2, 3, 4, 5, 6, 7, 8];
    std::fs::create_dir_all(disk(&f, "My Documents/Pics")).unwrap();
    let original = capture::png_file(&picture);
    std::fs::write(disk(&f, "My Documents/Pics/a.png"), &original).unwrap();
    f.shell.open_path(parse_path("\\My Documents\\Pics\\a.png"), 0);
    press(&mut f.shell, Key::Char('r'));
    assert_eq!(f.shell.viewer().unwrap().turned, 1);
    ctrl(&mut f.shell, 's');
    assert_eq!(f.shell.viewer().unwrap().message.as_deref(), Some("Saved a copy as a (copy).png."));
    let copy = capture::from_png(&std::fs::read(disk(&f, "My Documents/Pics/a (copy).png")).unwrap()).unwrap();
    assert_eq!((copy.width, copy.height), (2, 4));
    assert_eq!(copy.pixels, vec![5, 1, 6, 2, 7, 3, 8, 4]);
    assert_eq!(std::fs::read(disk(&f, "My Documents/Pics/a.png")).unwrap(), original, "the file is as it was");
    // Again: another name.
    ctrl(&mut f.shell, 's');
    assert_eq!(f.shell.viewer().unwrap().message.as_deref(), Some("Saved a copy as a (copy) (2).png."));
    assert!(disk(&f, "My Documents/Pics/a (copy) (2).png").exists());
    // F11: the whole screen; Escape: the window again, still open.
    let window = f.shell.viewer().unwrap().rect;
    press(&mut f.shell, Key::F11);
    assert_eq!(f.shell.viewer().unwrap().rect, Rect::sized(0, 0, f.shell.screen.0, f.shell.screen.1));
    press(&mut f.shell, Key::Escape);
    assert_eq!(f.shell.viewer().map(|v| v.rect), Some(window));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.viewer().is_none());
}

/// #2442: an icon file opens from the folder window (its largest image);
/// a file that is no picture, one cut short and one whose picture is too
/// large each say why in the window, and the folder's next picture still
/// shows.
#[test]
fn an_icon_file_opens_and_a_damaged_or_too_large_picture_says_why() {
    use crate::shell::viewer::load::{Kind, Problem};
    let mut f = fixture("viewer-problems");
    let good = picture_file(&f, "My Documents/Pics/e good.png", 6, 4, 0x336699);
    // A 2 x 2 icon, 32 bits a pixel, all of one opaque colour.
    let mut ico = vec![0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 32, 0];
    ico.extend_from_slice(&(40u32 + 16 + 8).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend_from_slice(&40u32.to_le_bytes());
    ico.extend_from_slice(&2u32.to_le_bytes());
    ico.extend_from_slice(&4u32.to_le_bytes());
    ico.extend_from_slice(&[1, 0, 32, 0]);
    ico.extend_from_slice(&[0; 24]);
    for _ in 0..4 {
        ico.extend_from_slice(&[0x33, 0x22, 0x11, 0xFF]);
    }
    ico.extend_from_slice(&[0; 8]);
    std::fs::write(disk(&f, "My Documents/Pics/a icon.ico"), ico).unwrap();
    let png = std::fs::read(disk(&f, "My Documents/Pics/e good.png")).unwrap();
    std::fs::write(disk(&f, "My Documents/Pics/b cut.png"), &png[..png.len() / 2]).unwrap();
    std::fs::write(disk(&f, "My Documents/Pics/c text.jpg"), b"not a picture, whatever its name").unwrap();
    // A PNG whose header says 8000 x 8000: refused before it is decoded.
    let mut huge = png.clone();
    huge[16..20].copy_from_slice(&8000u32.to_be_bytes());
    huge[20..24].copy_from_slice(&8000u32.to_be_bytes());
    std::fs::write(disk(&f, "My Documents/Pics/d huge.png"), huge).unwrap();
    f.shell.explore(parse_path("\\My Documents\\Pics"));
    let at = f.shell.explorer.as_ref().unwrap().entries.iter().position(|e| e.name == "a icon.ico").unwrap();
    f.shell.explorer.as_mut().unwrap().selected = Some(at);
    press(&mut f.shell, Key::Enter);
    let viewer = f.shell.viewer().expect("the viewer opens an icon file");
    assert_eq!(viewer.files.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["a icon.ico", "b cut.png", "c text.jpg", "d huge.png", "e good.png"]);
    let icon = viewer.picture.as_ref().expect("the icon's image");
    assert_eq!((icon.width, icon.height, icon.pixels[0]), (2, 2, 0x112233));
    for (name, problem) in [("b cut.png", Problem::Broken(Kind::Png)), ("c text.jpg", Problem::NotPicture), ("d huge.png", Problem::TooLarge { width: 8000, height: 8000 })] {
        press(&mut f.shell, Key::Right);
        let viewer = f.shell.viewer().unwrap();
        assert_eq!((viewer.name(), viewer.problem.as_ref(), viewer.picture.is_none()), (name, Some(&problem), true));
        assert!(f.shell.viewer_spoken().unwrap().contains(&problem.words()), "{name}");
    }
    press(&mut f.shell, Key::Right);
    let viewer = f.shell.viewer().unwrap();
    assert_eq!(viewer.picture.as_ref().unwrap().pixels, good.pixels);
    assert!(viewer.problem.is_none());
}
