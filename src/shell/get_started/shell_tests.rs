//! Get started (#2439) in the shell: shown once after a user's first
//! sign-in, opened from the Menu and Settings, and the App Center's helper
//! started and read as time passes (its status file written by the test).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::shell::get_started::model::{Catalogue, RowState};
use crate::shell::get_started::status::Step;
use crate::shell::get_started::{self, window::TITLE};

/// The App Center on the fixture's drive.
pub(super) fn app_center(f: &Fixture) {
    std::fs::create_dir_all(disk(f, "Program Files/App Center")).unwrap();
    std::fs::write(disk(f, "Program Files/App Center/app-center-gui.exe"), b"MZ").unwrap();
}

/// What the helper would write for Alice, and a moment later the shell's
/// next look.
pub(super) fn says(f: &mut Fixture, text: &str) {
    let file = disk(f, "Users/Alice/AppData/Local/AppCenter/get-started.txt");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
    crate::shell::test_time::pass(Duration::from_millis(300));
    f.shell.poll_prompts();
}

/// Past the Components page, which a first sign-in shows first (#3051):
/// its helper asked what is installed, and Skip (where the keyboard is
/// until it answers) leads on to the programs.
pub(super) fn past_components(f: &mut Fixture) {
    assert!(f.shell.components_open(), "the Components page shows first");
    let asked = f.shell.take_launch().expect("its helper is started");
    assert!(asked.arguments.starts_with("--components ") && asked.arguments.ends_with(" look"), "{}", asked.arguments);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.get_started().is_some() && !f.shell.components_open());
}

pub(super) fn paint_layer(shell: &Shell, layer: Layer) -> Surface {
    let mut surface = Surface::new(1024, 700, 24);
    shell.paint(&mut surface, layer, &[]);
    surface
}

pub(super) fn on_screen(f: &Fixture,part: impl Fn(&get_started::window::Window) -> Rect) -> (i32, i32) {
    let window = f.shell.get_started().expect("Get started is open");
    center(window.zoom().rect(part(window)))
}

#[test]
fn get_started_shows_once_after_each_users_first_sign_in() {
    let mut f = fixture("get-started-first");
    app_center(&f);
    with_accounts(&mut f);
    assert!(f.shell.get_started().is_none(), "not over the first-account screen");
    create_first(&mut f, "Alice", "secret");
    assert!(f.shell.get_started().is_some() && f.shell.get_started_focused() && f.shell.wants_keyboard());
    assert!(get_started::shown(&f.shell.user_key()));
    past_components(&mut f);
    // The App Center is asked what its catalogue lists, as her program.
    let asked = f.shell.take_launch().expect("the helper is started");
    assert!(asked.path.eq_ignore_ascii_case("\\Program Files\\App Center\\app-center-gui.exe"), "{}", asked.path);
    assert_eq!(
        asked.arguments,
        "--starter \"C:\\Users\\Alice\\AppData\\Local\\AppCenter\\get-started.txt\" 1 offer Mozilla.Firefox Mozilla.Thunderbird TheDocumentFoundation.LibreOffice VideoLAN.VLC 7zip.7zip Notepad++.Notepad++"
    );
    assert!(asked.token.is_none(), "not elevated");
    // Skip: it goes, and does not come back when she signs in again.
    let skip = on_screen(&f, |w| w.skip_rect());
    click(&mut f.shell, skip);
    assert!(f.shell.get_started().is_none());
    log_on_as(&mut f, 0, "secret");
    assert!(f.shell.get_started().is_none() && f.shell.take_launch().is_none());
    // Each user has their own first time.
    add_account("Bob", "pw", AccountType::Standard);
    log_on_as(&mut f, 1, "pw");
    assert_eq!(f.shell.user().unwrap().user.name, "Bob");
    assert!(f.shell.get_started().is_some() && f.shell.get_started_focused());
    past_components(&mut f);
    assert!(f.shell.take_launch().unwrap().arguments.contains("\\Users\\Bob\\AppData\\Local\\AppCenter\\get-started.txt\" 1 offer "));
    // Escape skips too; logging off takes the window with the session.
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.get_started().is_none());
    log_on_as(&mut f, 1, "pw");
    assert!(f.shell.get_started().is_none());
    log_on_as(&mut f, 0, "secret");
    assert!(f.shell.get_started().is_none());
    end_accounts();
}

#[test]
fn get_started_is_not_shown_or_listed_without_the_app_center() {
    let mut f = fixture("get-started-none");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    assert!(f.shell.get_started().is_none() && f.shell.take_launch().is_none());
    // Not counted as shown: it shows once the App Center is there.
    assert!(!get_started::shown(&f.shell.user_key()));
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "All programs");
    assert!(f.shell.menu_item_rect(TITLE).is_none());
    press(&mut f.shell, Key::Escape);
    press(&mut f.shell, Key::Escape);
    f.shell.open_settings(settings::Section::About);
    assert!(!f.shell.settings().unwrap().about.as_ref().unwrap().rows.iter().any(|(label, _)| label == TITLE));
    app_center(&f);
    log_on_as(&mut f, 0, "secret");
    assert!(f.shell.get_started().is_some());
    end_accounts();
}

#[test]
fn get_started_opens_from_the_menu_and_from_settings() {
    let mut f = fixture("get-started-menu");
    app_center(&f);
    // (No accounts: nobody signs in, nothing shows by itself.)
    assert!(f.shell.get_started().is_none());
    let buttons = f.shell.dock_groups(&[]).len();
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "All programs");
    click_item(&mut f.shell, TITLE);
    assert!(f.shell.get_started().is_some() && f.shell.get_started_focused());
    assert!(!f.shell.grid_open());
    assert!(f.shell.take_launch().unwrap().arguments.contains(" 1 offer Mozilla.Firefox "));
    // It has a button on the taskbar while it is open, and draws over the
    // desktop.
    assert_eq!(f.shell.dock_groups(&[]).len(), buttons + 1);
    let rect = f.shell.get_started().unwrap().rect;
    let frame = paint_layer(&f.shell, Layer::Foreground);
    assert!(f.shell.top_window_at(rect.left + 5, rect.top + 5));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.get_started().is_none() && !f.shell.top_window_at(rect.left + 5, rect.top + 5));
    assert_eq!(f.shell.dock_groups(&[]).len(), buttons);
    let without = paint_layer(&f.shell, Layer::Foreground);
    assert!((rect.top..rect.bottom).any(|y| frame.get(rect.left + 20, y) != without.get(rect.left + 20, y)));
    // Settings' About page has a row for it: a press there opens it.
    f.shell.open_settings(settings::Section::About);
    let row = {
        let window = f.shell.settings().unwrap();
        let page = window.about.as_ref().unwrap();
        let index = page.rows.iter().position(|(label, _)| label == TITLE).expect("the row is there");
        window.on_screen(Rect::new(page.rect.left + 20, page.row_top(index), page.rect.left + 200, page.row_bottom(index)))
    };
    click(&mut f.shell, center(row));
    assert!(f.shell.get_started().is_some() && f.shell.get_started_focused());
    // Escape goes back to Settings, which it was opened over.
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.get_started().is_none() && f.shell.focus == Focus::Settings);
    f.shell.close_settings();
    // A press elsewhere leaves it open, without the keyboard; one on it
    // gives the keyboard back.
    f.shell.open_get_started();
    click(&mut f.shell, (1000, 5));
    assert!(f.shell.get_started().is_some() && !f.shell.get_started_focused());
    let body = on_screen(&f, |w| Rect::new(w.body().left + 4, w.body().top + 4, w.body().left + 8, w.body().top + 8));
    click(&mut f.shell, body);
    assert!(f.shell.get_started_focused());
}

#[test]
fn get_started_installs_through_the_app_center_and_says_how_it_goes() {
    let mut f = fixture("get-started-install");
    app_center(&f);
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    past_components(&mut f);
    assert!(f.shell.take_launch().unwrap().arguments.contains(" 1 offer "));
    assert_eq!(f.shell.get_started.model.catalogue, Catalogue::Asking);
    // No network: the helper says so; the window offers Retry (Enter).
    says(&mut f, "run=1\nstate=failed\nerror=OTW catalogue: Could not be reached\nend\n");
    assert_eq!(f.shell.get_started.model.catalogue, Catalogue::Failed("OTW catalogue: Could not be reached".into()));
    assert!(f.shell.take_launch().is_none());
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.take_launch().unwrap().arguments.contains(" 2 offer "));
    // The catalogue lists two of the six, one installed already: two rows.
    says(&mut f, "run=2\nstate=done\nprogram=Mozilla.Firefox\tFirefox\t162.0.2\t0\nprogram=VideoLAN.VLC\tVLC media player\t3.0.24\t1\nend\n");
    let rows = |f: &Fixture| f.shell.get_started.model.rows.iter().map(|r| (r.category, r.state.clone())).collect::<Vec<_>>();
    assert_eq!(rows(&f), [("Web browser", RowState::NotInstalled), ("Media player", RowState::Installed)]);
    // Install: the App Center installs it, as her program.
    let install = on_screen(&f, |w| w.button_rect(0));
    click(&mut f.shell, install);
    assert_eq!(rows(&f)[0].1, RowState::Waiting);
    crate::shell::test_time::pass(Duration::from_millis(300));
    f.shell.poll_prompts();
    let started = f.shell.take_launch().expect("the helper is started");
    assert!(started.arguments.ends_with("\\get-started.txt\" 3 install Mozilla.Firefox"), "{}", started.arguments);
    assert!(started.token.is_none());
    says(&mut f, "run=3\nstate=running\nstep=downloading\ndone=1048576\ntotal=4194304\nbeat=0\nend\n");
    assert_eq!(rows(&f)[0].1, RowState::Installing { step: Some(Step::Downloading), done: 1 << 20, total: Some(4 << 20) });
    // The window closed meanwhile: the install goes on.
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.get_started().is_none());
    says(&mut f, "run=3\nstate=done\nstep=installing\ndone=4194304\ntotal=4194304\nbeat=4\nend\n");
    assert_eq!(rows(&f)[0].1, RowState::Installed);
    assert!(f.shell.take_launch().is_none());
    // Logging off forgets it all.
    f.shell.log_off();
    assert!(f.shell.get_started.model.rows.is_empty());
    assert_eq!(f.shell.get_started.model.catalogue, Catalogue::NotAsked);
    end_accounts();
}
