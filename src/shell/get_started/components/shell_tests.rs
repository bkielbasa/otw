//! The Components page (#3051) in the shell: shown once after a user's
//! first sign-in, before the programs; opened from Get started, from
//! Settings and for a program that lacks a component; and the App
//! Center's helper started, read and cancelled (its status file written
//! by the test).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::get_started_page::{app_center, on_screen};
use super::*;
use crate::shell::get_started::components::model::{List, RowState};
use crate::shell::get_started::components::page::{Target, ROW_TITLE};
use crate::shell::get_started::components::{self, Then};
use crate::shell::get_started::{self, Shown};

/// What the helper's `look` says: two rows, the first ticked.
const LOOK: &str = "state=done\nfree=2147483648\n\
component=vcredist-x64\tMicrosoft Visual C++ Redistributable (x64)\taka.ms (Microsoft)\t26214400\t94371840\thttps://aka.ms/VCRedistLicense\t1\t0\n\
component=vcredist-x86\tMicrosoft Visual C++ Redistributable (x86)\taka.ms (Microsoft)\t14680064\t62914560\thttps://aka.ms/VCRedistLicense\t1\t0\n\
component=firefox\tMozilla Firefox\tdownload.mozilla.org (Mozilla)\t78643200\t367001600\thttps://www.mozilla.org/about/legal/terms/firefox/\t0\t0\n\
end\n";

/// Alice's first sign-in: the desktop, the Components page on it.
fn signed_in(tag: &str) -> Fixture {
    let mut f = fixture(tag);
    app_center(&f);
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    f
}

/// What the helper would write for Alice's run `run`, and a moment later
/// the shell's next look.
fn says(f: &mut Fixture, run: u64, text: &str) {
    let file = disk(f, "Users/Alice/AppData/Local/AppCenter/components.txt");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, format!("run={run}\n{text}")).unwrap();
    crate::shell::test_time::pass(Duration::from_millis(300));
    f.shell.poll_prompts();
}

fn states(f: &Fixture) -> Vec<RowState> {
    f.shell.get_started.components.model.rows.iter().map(|r| r.state.clone()).collect()
}

fn ticked(f: &Fixture) -> Vec<String> {
    f.shell.get_started.components.model.rows.iter().filter(|r| r.selected).map(|r| r.id.clone()).collect()
}

/// The part of the page the keyboard is on.
fn part(f: &Fixture) -> Target {
    let state = &f.shell.get_started.components;
    state.page.focused(&state.model, f.shell.components_online())
}

#[test]
fn the_page_shows_once_after_the_first_sign_in_and_skip_leads_to_the_programs() {
    let mut f = signed_in("components-first");
    assert!(f.shell.components_open() && f.shell.get_started_focused() && f.shell.wants_keyboard());
    assert!(components::shown(&f.shell.user_key()) && get_started::shown(&f.shell.user_key()));
    // The App Center is asked what is installed, as her program, out of
    // sight; nothing else is started.
    let asked = f.shell.take_launch().expect("the helper is started");
    assert!(asked.path.eq_ignore_ascii_case("\\Program Files\\App Center\\app-center-gui.exe"), "{}", asked.path);
    assert_eq!(asked.arguments, "--components \"C:\\Users\\Alice\\AppData\\Local\\AppCenter\\components.txt\" 1 look");
    assert!(asked.token.is_none(), "not elevated");
    assert!(get_started::is_helper(&crate::shell::launch::command_line(&asked.name, &asked.arguments)));
    assert!(f.shell.take_launch().is_none());
    says(&mut f, 1, LOOK);
    assert_eq!(f.shell.get_started.components.model.list, List::Ready);
    assert_eq!(ticked(&f), ["vcredist-x64", "vcredist-x86"]);
    assert!(f.shell.take_launch().is_none(), "nothing is fetched before Install");
    // Skip: on to the programs most people need, as before this page.
    f.shell.get_started.components.online = Some(true);
    press(&mut f.shell, Key::Tab);
    assert_eq!(part(&f), Target::Skip);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.get_started().is_some() && !f.shell.components_open());
    assert!(f.shell.take_launch().unwrap().arguments.contains("--starter "));
    press(&mut f.shell, Key::Escape);
    // Neither comes back by itself.
    log_on_as(&mut f, 0, "secret");
    assert!(f.shell.get_started().is_none() && f.shell.take_launch().is_none());
    end_accounts();
}

#[test]
fn escape_closes_it_at_once_and_a_user_who_saw_get_started_before_gets_it_once() {
    let mut f = signed_in("components-escape");
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.get_started().is_none() && f.shell.focus == Focus::Desktop);
    log_on_as(&mut f, 0, "secret");
    assert!(f.shell.get_started().is_none());
    // An account from before this page (Get started was shown to it,
    // this was not): the page once, and its Skip closes the window.
    let key = format!("{}\\{}", f.shell.user_key(), crate::shell::dock::pins::SAVED);
    crate::win32::registry::set(&key, "ComponentsShown", 4, &0u32.to_le_bytes());
    log_on_as(&mut f, 0, "secret");
    assert!(f.shell.components_open());
    assert_eq!(f.shell.get_started.components.then, Then::Close);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.get_started().is_none());
    log_on_as(&mut f, 0, "secret");
    assert!(f.shell.get_started().is_none());
    end_accounts();
}

#[test]
fn it_is_not_shown_without_accounts_or_the_app_center() {
    // No App Center: not shown, not counted as shown, no row in Settings.
    let mut f = fixture("components-none");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    assert!(f.shell.get_started().is_none() && !components::shown(&f.shell.user_key()));
    f.shell.open_settings(settings::Section::About);
    assert!(!f.shell.settings().unwrap().about.as_ref().unwrap().rows.iter().any(|(label, _)| label == ROW_TITLE));
    f.shell.close_settings();
    app_center(&f);
    log_on_as(&mut f, 0, "secret");
    assert!(f.shell.components_open());
    end_accounts();
    // No accounts: nobody signs in, nothing shows by itself.
    let f = fixture("components-no-accounts");
    app_center(&f);
    assert!(f.shell.get_started().is_none());
}

#[test]
fn it_opens_from_get_started_and_from_settings() {
    let mut f = fixture("components-open");
    app_center(&f);
    // Get started's "Components..." turns the window to the page; its
    // Skip turns it back.
    f.shell.open_get_started();
    let programs = f.shell.get_started().unwrap().rect;
    let button = on_screen(&f, |w| w.components_rect());
    click(&mut f.shell, button);
    assert!(f.shell.components_open() && f.shell.get_started_focused());
    assert_eq!(f.shell.get_started.components.then, Then::Programs);
    assert!(f.shell.own_windows().len() == 1, "one window, turned to the page");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.get_started().is_some_and(|w| w.rect == programs) && f.shell.get_started.shown == Shown::Programs);
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.get_started().is_none());
    // Settings' About page has a row for it: its Skip closes the window,
    // back to Settings.
    f.shell.open_settings(settings::Section::About);
    let row = {
        let window = f.shell.settings().unwrap();
        let page = window.about.as_ref().unwrap();
        let index = page.rows.iter().position(|(label, _)| label == ROW_TITLE).expect("the row is there");
        window.on_screen(Rect::new(page.rect.left + 20, page.row_top(index), page.rect.left + 200, page.row_bottom(index)))
    };
    click(&mut f.shell, center(row));
    assert!(f.shell.components_open() && f.shell.get_started_focused());
    assert_eq!(f.shell.get_started.components.then, Then::Close);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.get_started().is_none() && f.shell.focus == Focus::Settings);
    // It draws over the desktop, and has the taskbar button.
    f.shell.close_settings();
    let buttons = f.shell.dock_groups(&[]).len();
    f.shell.open_components();
    assert_eq!(f.shell.dock_groups(&[]).len(), buttons + 1);
    let rect = f.shell.get_started().unwrap().rect;
    assert!(f.shell.top_window_at(rect.left + 5, rect.top + 5));
    let with = super::get_started_page::paint_layer(&f.shell, Layer::Foreground);
    press(&mut f.shell, Key::Escape);
    let without = super::get_started_page::paint_layer(&f.shell, Layer::Foreground);
    assert!((rect.top..rect.bottom).any(|y| with.get(rect.left + 20, y) != without.get(rect.left + 20, y)));
}

#[test]
fn install_asks_the_app_center_once_and_cancel_and_closing_leave_it_working() {
    let mut f = signed_in("components-install");
    f.shell.take_launch();
    says(&mut f, 1, LOOK);
    // No network: Install is not there, the keyboard is on Skip, and
    // Enter there asks nothing of the App Center.
    f.shell.get_started.components.online = Some(false);
    assert_eq!(part(&f), Target::Skip);
    f.shell.get_started.components.online = Some(true);
    assert_eq!(part(&f), Target::Install);
    // Enter: one helper for both ticked rows, as her program (it asks for
    // an administrator's rights itself, once).
    press(&mut f.shell, Key::Enter);
    let started = f.shell.take_launch().expect("the helper is started");
    assert!(started.arguments.ends_with("\\components.txt\" 2 install vcredist-x64 vcredist-x86"), "{}", started.arguments);
    assert!(started.token.is_none());
    assert_eq!(states(&f)[..2], [RowState::Waiting, RowState::Waiting]);
    says(&mut f, 2, "state=running\nrow=vcredist-x64\tdownloading\t1048576\t4194304\t\nrow=vcredist-x86\twaiting\t0\t\t\nbeat=0\nend\n");
    assert_eq!(states(&f)[0], RowState::Downloading { done: 1 << 20, total: Some(4 << 20) });
    // Cancel (up from Skip): the helper's run is asked to stop.
    assert_eq!(part(&f), Target::Skip);
    press(&mut f.shell, Key::Up);
    assert_eq!(part(&f), Target::Cancel);
    press(&mut f.shell, Key::Enter);
    let asked = std::fs::read_to_string(disk(&f, "Users/Alice/AppData/Local/AppCenter/components.txt.cancel")).unwrap();
    assert_eq!(asked, "2");
    assert!(f.shell.get_started.components.model.cancelling());
    // The window closed meanwhile: what the helper says is still read.
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.get_started().is_none());
    says(&mut f, 2, "state=done\nrow=vcredist-x64\tinstalled\t0\t\t\nrow=vcredist-x86\tcancelled\t0\t\t\nbeat=2\nend\n");
    assert_eq!(states(&f)[..2], [RowState::Installed, RowState::Cancelled]);
    assert!(f.shell.take_launch().is_none());
    // Opened again: what is missing is still ticked, and it looks again.
    f.shell.open_components();
    assert!(f.shell.take_launch().unwrap().arguments.ends_with(" 3 look"));
    assert_eq!(ticked(&f), ["vcredist-x86"]);
    // Logging off forgets it all.
    f.shell.log_off();
    assert!(f.shell.get_started.components.model.rows.is_empty());
    end_accounts();
}

#[test]
fn a_program_that_lacks_a_component_opens_the_page_with_its_row_ticked() {
    let mut f = signed_in("components-with");
    press(&mut f.shell, Key::Escape);
    f.shell.take_launch();
    says(&mut f, 1, LOOK);
    f.shell.open_components_with(components::VC_X86);
    assert!(f.shell.components_open() && f.shell.get_started_focused());
    assert_eq!(ticked(&f), ["vcredist-x86"]);
    assert_eq!(f.shell.get_started.components.then, Then::Close);
    // Only a look: nothing downloads until Install is pressed there.
    let asked = f.shell.take_launch().unwrap();
    assert!(asked.arguments.ends_with(" 2 look"), "{}", asked.arguments);
    assert!(f.shell.take_launch().is_none());
    end_accounts();
}

/// #2969: the kernel asks for the row of the runtime a program lacks; the
/// shell opens the page at its next look, once.
#[test]
fn a_row_asked_for_from_outside_the_shell_opens_the_page_once() {
    let mut f = signed_in("components-asked");
    press(&mut f.shell, Key::Escape);
    f.shell.take_launch();
    says(&mut f, 1, LOOK);
    components::ask_for(components::VC_X64);
    components::ask_for(components::VC_X86);
    assert!(!f.shell.components_open(), "not before the shell looks");
    assert!(f.shell.poll_prompts());
    assert!(f.shell.components_open() && f.shell.get_started_focused());
    assert_eq!(ticked(&f), ["vcredist-x86"], "the last one asked for");
    assert!(f.shell.take_launch().unwrap().arguments.ends_with(" 2 look"));
    // Closed: it does not come back by itself.
    press(&mut f.shell, Key::Escape);
    f.shell.poll_prompts();
    assert!(!f.shell.components_open());
    assert!(f.shell.take_launch().is_none());
    // Behind the log-on screen it waits for a user.
    components::ask_for(components::VC_X64);
    f.shell.log_off();
    f.shell.poll_prompts();
    assert!(!f.shell.components_open());
    assert_eq!(crate::vc_runtime::component(crate::vc_runtime::Arch::X64), Some(components::VC_X64));
    assert_eq!(crate::vc_runtime::component(crate::vc_runtime::Arch::X86), Some(components::VC_X86));
    assert_eq!(crate::vc_runtime::component(crate::vc_runtime::Arch::Arm64), None);
    end_accounts();
}
