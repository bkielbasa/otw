//! Shell behaviour driven through pointer and key input, on a temporary
//! drive C: set up like a fresh install.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

struct Fixture {
    shell: Shell,
    root: std::path::PathBuf,
    /// The test's own mixer: the speaker and the volume slider painted
    /// from it (#1055).
    _mixer: crate::audio::mixer::OwnMixer,
    /// And its own recorder: the microphone's level and mute (#1176).
    _recorder: crate::audio::input::OwnRecorder,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn fixture(tag: &str) -> Fixture {
    // The taskbar has a clock: the test's own stands still, so that two
    // paints of the shell show the same minute (#909).
    crate::win32::clock::stop();
    // The master volume too: the tray's speaker and the quick settings'
    // slider are painted from it, and a sound test elsewhere in the run
    // muting the system's mixer between two paints changed the frame
    // (#909, #1055). Before the shell starts: it sets the kept volume.
    let mixer = crate::audio::mixer::own_for_test();
    // The recorder too: the volume is kept once neither it nor the mixer
    // has changed for a moment, and a test elsewhere setting the system's
    // microphone level in between kept the mute from being saved (#1176).
    let recorder = crate::audio::input::own_for_test();
    let root = crate::win32::crt::TestDir::new(&format!("shell-{tag}")).kept();
    let source = root.join("source");
    std::fs::create_dir_all(&source).unwrap();
    // The genuine programs when present (for their icons); the shell only
    // needs the files to exist otherwise.
    for name in ["NOTEPAD.EXE", "MSPAINT.EXE"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("binaries/win95")
            .join(name);
        let bytes = std::fs::read(path).unwrap_or_else(|_| b"MZ".to_vec());
        std::fs::write(source.join(name), bytes).unwrap();
    }
    let volume = Volume::Host(root.join("C"));
    setup::install(&volume, Some(&source)).unwrap();
    // The registry (the user's background) on the test's own drive C:.
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.join("C")));
    let mut shell = Shell::new(Some(volume), Vec::new());
    shell.set_screen(1024, 700);
    Fixture { shell, root, _mixer: mixer, _recorder: recorder }
}

/// Where two paints of the shell differ, for an assert's message: the
/// box around the differing pixels, how many, a few of them (x, y, one
/// colour, the other) and which of the shell's parts they fall in (the
/// tray's icons, the open quick settings, the taskbar), so a frame that
/// changed between paints names what changed it (#1055).
fn frame_difference(shell: &Shell, a: &Surface, b: &Surface) -> String {
    if (a.width, a.height) != (b.width, b.height) {
        return format!("sizes {}x{} and {}x{}", a.width, a.height, b.width, b.height);
    }
    let differ: Vec<(i32, i32)> = (0..a.height)
        .flat_map(|y| (0..a.width).map(move |x| (x, y)))
        .filter(|&(x, y)| a.get(x, y) != b.get(x, y))
        .collect();
    let Some(&(x0, y0)) = differ.first() else { return "the same".to_owned() };
    let (mut left, mut top, mut right, mut bottom) = (x0, y0, x0, y0);
    for &(x, y) in &differ {
        (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x), bottom.max(y));
    }
    let samples: Vec<String> = differ.iter().step_by((differ.len() / 4).max(1)).take(4).map(|&(x, y)| format!("({x},{y}) {:06x} vs {:06x}", a.get(x, y).unwrap_or_default(), b.get(x, y).unwrap_or_default())).collect();
    let mut parts: Vec<(String, Rect)> = shell.tray_icons().into_iter().map(|(icon, rect)| (format!("{icon:?}"), rect)).collect();
    if let Some(quick) = shell.quick.as_ref() {
        parts.extend(quick.items().into_iter().map(|item| (format!("quick {:?}", item.id), item.rect)));
        parts.push(("the quick settings".to_owned(), quick.rect));
    }
    parts.push(("the taskbar".to_owned(), Rect::new(0, shell.screen.1 - TASKBAR_HEIGHT, shell.screen.0, shell.screen.1)));
    let within: Vec<&str> = parts.iter().filter(|(_, r)| differ.iter().any(|&(x, y)| r.contains(x, y))).map(|(name, _)| name.as_str()).collect();
    format!("{} pixels differ in ({left},{top})-({right},{bottom}), e.g. {}; in {}", differ.len(), samples.join(", "), if within.is_empty() { "none of the shell's named parts".to_owned() } else { within.join(", ") })
}

fn center(rect: Rect) -> (i32, i32) {
    (rect.left + rect.width() / 2, rect.top + rect.height() / 2)
}

/// A click by a user who has looked at the security question that is up,
/// if one is (`question`'s tests are about one who has not).
fn click(shell: &mut Shell, (x, y): (i32, i32)) {
    shell.question_looked_at();
    shell.pointer_move(x, y);
    shell.pointer_down(x, y, Button::Left, false, &[]);
    shell.pointer_up(x, y, Button::Left, false);
}

fn right_click(shell: &mut Shell, (x, y): (i32, i32)) {
    shell.pointer_down(x, y, Button::Right, false, &[]);
    shell.pointer_up(x, y, Button::Right, false);
}

fn hover_item(shell: &mut Shell, label: &str) {
    let rect = shell
        .menu_item_rect(label)
        .unwrap_or_else(|| panic!("menu item {label} is open"));
    let (x, y) = center(rect);
    shell.pointer_move(x, y);
}

fn click_item(shell: &mut Shell, label: &str) {
    let rect = shell
        .menu_item_rect(label)
        .unwrap_or_else(|| panic!("menu item {label} is open"));
    click(shell, center(rect));
}

/// A key, pressed as [`click`] clicks.
fn press(shell: &mut Shell, key: Key) {
    shell.question_looked_at();
    shell.key(key, Mods::default());
}

fn ctrl(shell: &mut Shell, ch: char) {
    shell.key(
        Key::Char(ch),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
}

fn type_text(shell: &mut Shell, text: &str) {
    for ch in text.chars() {
        press(shell, Key::Char(ch));
    }
}

fn disk(fixture: &Fixture, path: &str) -> std::path::PathBuf {
    fixture.root.join("C").join(path)
}

fn double_click(shell: &mut Shell, at: (i32, i32)) {
    click(shell, at);
    click(shell, at);
}

fn run_dialog(f: &mut Fixture, text: &str, mods: Mods) {
    // Win+R, as on Windows.
    f.shell.key(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    ctrl(&mut f.shell, 'a');
    press(&mut f.shell, Key::Backspace);
    type_text(&mut f.shell, text);
    f.shell.key(Key::Enter, mods);
}

/// The fixture's drive as drive C: for the subsystem (this thread), with
/// the real account store on it.
fn with_accounts(f: &mut Fixture) {
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(f.root.join("C")));
    f.shell.enable_accounts(Box::new(DriveAccounts));
}

fn create_first(f: &mut Fixture, name: &str, password: &str) {
    type_text(&mut f.shell, name);
    press(&mut f.shell, Key::Tab);
    type_text(&mut f.shell, password);
    press(&mut f.shell, Key::Tab);
    type_text(&mut f.shell, password);
    press(&mut f.shell, Key::Enter);
}

fn end_accounts() {
    crate::win32::security::store::end_session();
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
}

/// A program whose manifest asks for an administrator, at `path` on the
/// fixture's drive.
fn admin_program(f: &Fixture, path: &str) {
    use crate::kernel::resources::{testing as pe, RT_MANIFEST};
    let file = disk(f, path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let bytes = pe::image_with(false, &[(RT_MANIFEST, 1, pe::manifest_text("requireAdministrator").into_bytes())]);
    std::fs::write(file, bytes).unwrap();
}

/// Another account, made in the store directly.
fn add_account(name: &str, password: &str, kind: AccountType) {
    let mut accounts = crate::win32::security::store::load();
    accounts.create(name, password, kind, b"salt").unwrap();
    crate::win32::security::store::save(&accounts).unwrap();
}

fn log_on_as(f: &mut Fixture, index: usize, password: &str) {
    f.shell.log_off();
    f.shell.take_session_end();
    for _ in 0..index {
        press(&mut f.shell, Key::Down);
    }
    type_text(&mut f.shell, password);
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.login_shown(), "logged on");
}

/// Where an entry's row is in the folder window.
fn row_at(shell: &Shell, name: &str) -> (i32, i32) {
    let e = shell.explorer.as_ref().expect("a folder window");
    let index = e.entries.iter().position(|entry| entry.name == name).unwrap_or_else(|| panic!("{name} is listed"));
    let rows = shell.rows_rect(e);
    (rows.left + 40, rows.top + (index - e.scroll) as i32 * ROW_HEIGHT + 8)
}

fn ctrl_click(shell: &mut Shell, at: (i32, i32)) {
    shell.set_modifiers(Mods { ctrl: true, ..Mods::default() });
    click(shell, at);
    shell.set_modifiers(Mods::default());
}

fn finish_jobs(shell: &mut Shell) {
    for _ in 0..10_000 {
        if shell.job.is_none() || shell.job.as_ref().is_some_and(|w| w.waiting) {
            return;
        }
        shell.tick();
    }
    panic!("the job does not end");
}

/// A program on the fixture's drive, registered as installed by `key` in
/// `root`'s uninstall keys.
fn installed_program(f: &Fixture, root: &str, key: &str, program: &str) {
    let file = disk(f, &program[3..].replace('\\', "/"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"MZ").unwrap();
    let uninstall = format!("{}\\uninstall.exe", program.rsplit_once('\\').unwrap().0);
    std::fs::write(disk(f, &uninstall[3..].replace('\\', "/")), b"MZ").unwrap();
    let path = format!("{root}\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{key}");
    crate::win32::registry::set_string(&path, "DisplayName", key.as_bytes());
    crate::win32::registry::set_string(&path, "DisplayIcon", format!("{program},0").as_bytes());
    crate::win32::registry::set_string(&path, "UninstallString", format!("\"{uninstall}\" /S").as_bytes());
}

fn no_radios() {
    crate::platform::bluetooth::set_test_status(None);
    crate::win32::netcfg::set_test_cards(None);
    bluetooth::forget_tray();
    network::forget_tray();
}

fn logo(shell: &mut Shell, ch: char, alt: bool) -> bool {
    shell.key(Key::Char(ch), Mods { logo: true, alt, ..Mods::default() })
}

fn quick_item(shell: &Shell, id: quick::Id) -> Rect {
    shell.quick.as_ref().expect("a panel is open").items().into_iter().find(|i| i.id == id).unwrap_or_else(|| panic!("{id:?} shown")).rect
}

fn files(list: &[(String, String, bool)]) -> Vec<&str> {
    list.iter().map(|l| l.0.as_str()).collect()
}

fn paint_top(shell: &Shell) -> Surface {
    let mut surface = Surface::new(1024, 700, 24);
    shell.paint(&mut surface, Layer::Top, &[]);
    surface
}

/// Whether the text drawn at `(x, y)` (13 pixels) is `text` drawn as
/// Unicode: drawn again over its background, nothing changes, and it is
/// not what the ANSI code page made of it ('?' for each character it
/// lacks) drawn there.
fn shows_as_unicode(surface: &Surface, x: i32, y: i32, text: &str, colour: crate::win32::gfx::Rgb) -> bool {
    shows_as_unicode_in(surface, x, y, text, colour, false)
}

/// `shows_as_unicode`, regular or bold.
fn shows_as_unicode_in(surface: &Surface, x: i32, y: i32, text: &str, colour: crate::win32::gfx::Rgb, bold: bool) -> bool {
    let strip = Rect::new(x, y, x + glyphs::width_sized(text, bold, 13), y + 13);
    let background = surface.get(strip.right + 1, strip.top).unwrap();
    let pixels = |s: &Surface| (strip.top..strip.bottom).flat_map(|y| (strip.left..strip.right).map(move |x| (x, y))).map(|(x, y)| s.get(x, y)).collect::<Vec<_>>();
    let redrawn = |text: &str| {
        let mut again = surface.clone();
        let clip = Region::from_rect(again.bounds());
        let mut p = Painter { surface: &mut again, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        p.fill(strip, background);
        p.utext(x, y, text, colour, bold);
        pixels(&again)
    };
    let ansi = crate::win32::unicode::ansi_to_string(&crate::win32::unicode::string_to_ansi(text));
    pixels(surface) == redrawn(text) && pixels(surface) != redrawn(&ansi)
}

/// A picture file of `colour`, `w` by `h`, written as a PNG at `path`
/// of drive C:.
fn picture_file(f: &Fixture, path: &str, w: i32, h: i32, colour: u32) -> Surface {
    let mut picture = Surface::new(w, h, 32);
    picture.pixels.fill(colour);
    let file = disk(f, path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let bytes = if path.ends_with(".bmp") { capture::bmp_file(&picture) } else { capture::png_file(&picture) };
    std::fs::write(file, bytes).unwrap();
    picture
}

mod accounts_and_uac;
mod alt_tab;
mod apps_and_associations;
mod desktop;
mod dialog_move;
mod dialog_under;
mod drag_and_drop;
#[path = "../get_started/shell_tests.rs"]
mod get_started_page;
#[path = "../get_started/order_tests.rs"]
mod get_started_order;
#[path = "../get_started/components/shell_tests.rs"]
mod components_page;
mod install_otw;
mod job_under;
mod hung_answers;
mod logon_startup;
mod menu_grid;
mod default_apps;
mod notice_banners;
mod fonts;
mod open_with;
mod own_programs;
mod painted_parts;
mod picture_viewer;
mod power_and_windows;
mod question_keys;
mod run_dialog;
mod run_names;
mod scaling;
mod scaling_windows;
mod screenshots_markup;
mod secure_screens;
mod settings_window;
mod task_manager;
mod taskbar_buttons;
mod test_bridge;
mod text_boxes;
mod tray_icon_planes;
mod tray_icons;
mod wifi_and_internet;
mod window_move;
mod zip_folders;
