//! The Components page without the shell (#3051): the helper's status
//! text, the rows and their sizes, the states with a helper that is a
//! test's (a failed check, cancel, going on after one, no network), and
//! the page's layout, keys and drawing down to 1024x768 at 200 %.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::{Duration, Instant};

use super::model::{Helper, List, Model, RowState, NO_ANSWER, STALL};
use super::page::{self, bar, can_install, room_text, state_text, Outcome, Page, Target, NO_NETWORK, ROW, ROW_LEAST};
use super::status::{self, Progress, State};
use crate::shell::get_started::window::Window;
use crate::shell::panel::Scale;
use crate::shell::{Key, Mods};
use crate::win32::gfx::{Rect, Region, Surface};
use crate::win32::user::Painter;

const MIB: u64 = 1 << 20;

/// What the helper's `look` says: the five rows, the x86 runtime there
/// already, 2 GiB free.
const LOOK: &str = "state=done\nfree=2147483648\n\
component=vcredist-x64\tMicrosoft Visual C++ Redistributable (x64)\taka.ms (Microsoft)\t26214400\t94371840\thttps://aka.ms/VCRedistLicense\t1\t0\n\
component=vcredist-x86\tMicrosoft Visual C++ Redistributable (x86)\taka.ms (Microsoft)\t14680064\t62914560\thttps://aka.ms/VCRedistLicense\t1\t1\n\
component=dotnet-desktop\tMicrosoft .NET Desktop Runtime 10 (x64)\taka.ms (Microsoft)\t62914560\t314572800\thttps://github.com/dotnet/core/blob/main/license-information.md\t0\t0\n\
component=webview2\tMicrosoft Edge WebView2 Runtime\tgo.microsoft.com (Microsoft)\t199229440\t943718400\thttps://www.microsoft.com/servicesagreement\t0\t0\n\
component=firefox\tMozilla Firefox\tdownload.mozilla.org (Mozilla)\t78643200\t367001600\thttps://www.mozilla.org/about/legal/terms/firefox/\t0\t0\n\
end\n";

/// A helper that is started and cancelled on paper, and says what the
/// test wrote.
#[derive(Default)]
struct Fake {
    started: Vec<(u64, String)>,
    cancelled: Vec<u64>,
    text: Option<String>,
    refuse: Option<String>,
}

impl Helper for Fake {
    fn start(&mut self, run: u64, job: &str) -> Result<(), String> {
        if let Some(why) = &self.refuse {
            return Err(why.clone());
        }
        self.started.push((run, job.to_string()));
        Ok(())
    }

    fn status(&self) -> Option<String> {
        self.text.clone()
    }

    fn cancel(&mut self, run: u64) {
        self.cancelled.push(run);
    }
}

impl Fake {
    /// The helper writes `text` for run `run`.
    fn says(&mut self, run: u64, text: &str) {
        self.text = Some(format!("run={run}\n{text}"));
    }
}

/// The page opened and the helper's look read.
fn ready(helper: &mut Fake, now: Instant) -> Model {
    let mut model = Model::default();
    model.ask(helper, now);
    helper.says(1, LOOK);
    assert!(model.tick(helper, now));
    model
}

fn states(model: &Model) -> Vec<RowState> {
    model.rows.iter().map(|r| r.state.clone()).collect()
}

fn ticked(model: &Model) -> Vec<&str> {
    model.rows.iter().filter(|r| r.selected).map(|r| r.id.as_str()).collect()
}

#[test]
fn the_helpers_status_is_read_only_when_whole() {
    let said = status::parse(&format!("run=4\n{LOOK}")).unwrap();
    assert_eq!((said.run.as_str(), said.state, said.free), ("4", State::Done, Some(2 << 30)));
    assert_eq!(said.components.len(), 5);
    let vc = &said.components[0];
    assert_eq!((vc.id.as_str(), vc.site.as_str(), vc.download, vc.needs, vc.terms.as_str(), vc.ticked, vc.installed), ("vcredist-x64", "aka.ms (Microsoft)", 25 * MIB, 90 * MIB, "https://aka.ms/VCRedistLicense", true, false));
    assert!(said.components[1].installed && !said.components[4].ticked);
    // Not written to its end yet, or of no run or state: not read.
    assert_eq!(status::parse("run=4\nstate=done\n"), None);
    assert_eq!(status::parse("state=done\nend\n"), None);
    assert_eq!(status::parse("run=4\nstate=odd\nend\n"), None);
    // Rows: each state, a line that is not one skipped.
    let said = status::parse("run=5\nstate=running\nrow=a\twaiting\t0\t\t\nrow=b\tdownloading\t5\t9\t\nrow=c\tdownloading\t5\t\t\nrow=d\tchecking\t0\t\t\nrow=e\tinstalling\t0\t\t\nrow=f\tinstalled\t0\t\t\nrow=g\tfailed\t0\t\tnot signed\nrow=h\tcancelled\t0\t\t\nrow=i\todd\t0\t\t\nrow=short\nbeat=3\nlater=x\nend\n").unwrap();
    let progress: Vec<Progress> = said.rows.iter().map(|(_, p)| p.clone()).collect();
    assert_eq!(
        progress,
        [Progress::Waiting, Progress::Downloading { done: 5, total: Some(9) }, Progress::Downloading { done: 5, total: None }, Progress::Checking, Progress::Installing, Progress::Installed, Progress::Failed("not signed".into()), Progress::Cancelled]
    );
}

#[test]
fn the_rows_are_the_helpers_and_the_runtimes_are_ticked_at_first() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let mut model = Model::default();
    assert_eq!(model.list, List::NotAsked);
    model.ask(&mut helper, now);
    assert_eq!((model.list.clone(), helper.started.clone()), (List::Asking, vec![(1, "look".to_string())]));
    helper.says(1, LOOK);
    assert!(model.tick(&mut helper, now));
    assert_eq!(model.list, List::Ready);
    assert_eq!(model.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Microsoft Visual C++ Redistributable (x64)", "Microsoft Visual C++ Redistributable (x86)", "Microsoft .NET Desktop Runtime 10 (x64)", "Microsoft Edge WebView2 Runtime", "Mozilla Firefox"]);
    // The one installed already says so and has no box; of the others only
    // the Visual C++ runtime is ticked.
    assert_eq!(states(&model), [RowState::NotInstalled, RowState::Installed, RowState::NotInstalled, RowState::NotInstalled, RowState::NotInstalled]);
    assert!(!model.rows[1].installable() && !model.toggle(1));
    assert_eq!(ticked(&model), ["vcredist-x64"]);
    assert!(!model.busy() && !model.started());
    // Nothing was asked of the helper but to look.
    assert_eq!(helper.started.len(), 1);
}

#[test]
fn the_ticked_rows_say_how_much_they_need_against_what_is_free() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let mut model = ready(&mut helper, now);
    assert_eq!((model.needed(), model.free), (90 * MIB, Some(2 << 30)));
    assert_eq!(room_text(&model), "Needed for the ticked rows: 90 MiB. Free on drive C: 2 GiB.");
    assert_eq!(state_text(&model.rows[0]), "about 25 MiB");
    // A cleared box skips its component: nothing needed, nothing to install.
    assert!(model.toggle(0));
    assert_eq!(model.needed(), 0);
    assert!(model.selected().is_empty() && !can_install(&model, true));
    // More than drive C: has: said, and Install waits for a row unticked.
    for row in [0, 2, 3, 4] {
        model.toggle(row);
    }
    assert_eq!(model.needed(), (90 + 300 + 900 + 350) * MIB);
    model.free = Some(1 << 30);
    assert!(!model.room() && !can_install(&model, true));
    assert_eq!(room_text(&model), "Needed for the ticked rows: 1.6 GiB. Drive C: has only 1 GiB free: untick a row.");
    model.toggle(3);
    assert!(model.room() && can_install(&model, true));
    // A helper that did not say how much is free does not stop Install.
    model.free = None;
    model.toggle(3);
    assert!(can_install(&model, true));
    assert_eq!(room_text(&model), "Needed for the ticked rows: 1.6 GiB.");
}

#[test]
fn install_starts_one_helper_for_the_whole_list_and_each_row_says_how_it_goes() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let mut model = ready(&mut helper, now);
    model.toggle(4);
    let rows = model.selected();
    assert!(model.install(&mut helper, &rows, now));
    // One start: one request for an administrator's rights.
    assert_eq!(helper.started[1..], [(2, "install vcredist-x64 firefox".to_string())]);
    assert_eq!(states(&model)[0], RowState::Waiting);
    assert_eq!(states(&model)[4], RowState::Waiting);
    assert!(model.installing() && !model.toggle(2), "the boxes hold while it works");
    assert!(!model.install(&mut helper, &[2], now), "one helper at a time");
    helper.says(2, "state=running\nrow=vcredist-x64\tdownloading\t1048576\t4194304\t\nrow=firefox\twaiting\t0\t\t\nbeat=0\nend\n");
    assert!(model.tick(&mut helper, now));
    assert_eq!(states(&model)[0], RowState::Downloading { done: MIB, total: Some(4 * MIB) });
    assert_eq!(state_text(&model.rows[0]), "Downloading 1 of 4 MiB (25%)");
    assert_eq!(bar(&model.rows[0].state), Some(250));
    helper.says(2, "state=running\nrow=vcredist-x64\tchecking\t0\t\t\nrow=firefox\twaiting\t0\t\t\nbeat=0\nend\n");
    model.tick(&mut helper, now);
    assert_eq!(state_text(&model.rows[0]), "Checking its signature...");
    helper.says(2, "state=running\nrow=vcredist-x64\tinstalled\t0\t\t\nrow=firefox\tinstalling\t0\t\t\nbeat=3\nend\n");
    model.tick(&mut helper, now);
    assert_eq!((states(&model)[0].clone(), states(&model)[4].clone()), (RowState::Installed, RowState::Installing));
    // Done: what is installed and free now is the helper's last word.
    let after = LOOK.replace("\t1\t0\n", "\t1\t1\n").replace("mozilla.org/about/legal/terms/firefox/\t0\t0", "mozilla.org/about/legal/terms/firefox/\t0\t1").replace("free=2147483648", "free=1073741824");
    helper.says(2, &format!("row=vcredist-x64\tinstalled\t0\t\t\nrow=firefox\tinstalled\t0\t\t\nbeat=9\n{after}"));
    assert!(model.tick(&mut helper, now));
    assert!(!model.busy());
    assert_eq!(states(&model), [RowState::Installed, RowState::Installed, RowState::NotInstalled, RowState::NotInstalled, RowState::Installed]);
    assert_eq!((model.free, model.needed()), (Some(1 << 30), 0));
    assert!(ticked(&model).is_empty() && model.message.is_none());
}

#[test]
fn a_file_that_fails_its_check_fails_its_row_with_why_and_retry_asks_for_it_alone() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let mut model = ready(&mut helper, now);
    model.toggle(4);
    let rows = model.selected();
    model.install(&mut helper, &rows, now);
    let why = "the file from aka.ms (Microsoft) has no good signature of Microsoft Corporation (error 0x800B0100); it was deleted, not run";
    helper.says(2, &format!("state=done\nrow=vcredist-x64\tfailed\t0\t\t{why}\nrow=firefox\tinstalled\t0\t\t\nend\n"));
    model.tick(&mut helper, now);
    assert_eq!(states(&model)[0], RowState::Failed(why.into()));
    assert_eq!(states(&model)[4], RowState::Installed);
    assert!(model.started() && !model.busy());
    assert_eq!(state_text(&model.rows[0]), "Not installed");
    // Still ticked, with its box, and with a Retry of its own.
    assert_eq!(ticked(&model), ["vcredist-x64"]);
    let page = Page::default();
    assert!(page.targets(&model, true).contains(&Target::Retry(0)));
    assert!(model.install(&mut helper, &[0], now));
    assert_eq!(helper.started[2], (3, "install vcredist-x64".to_string()));
    assert_eq!(states(&model)[0], RowState::Waiting);
}

#[test]
fn cancel_asks_the_helper_to_stop_and_the_rows_left_can_be_installed_later() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let mut model = ready(&mut helper, now);
    assert!(!model.cancel(&mut helper), "nothing to cancel");
    model.toggle(2);
    model.toggle(4);
    let rows = model.selected();
    model.install(&mut helper, &rows, now);
    helper.says(2, "state=running\nrow=vcredist-x64\tinstalling\t0\t\t\nrow=dotnet-desktop\twaiting\t0\t\t\nrow=firefox\twaiting\t0\t\t\nbeat=1\nend\n");
    model.tick(&mut helper, now);
    assert!(model.cancel(&mut helper));
    assert_eq!(helper.cancelled, [2]);
    assert!(model.cancelling() && !model.cancel(&mut helper), "asked once");
    assert_eq!(helper.cancelled, [2]);
    // The installer that ran ended first; the others were not started.
    helper.says(2, "state=done\nrow=vcredist-x64\tinstalled\t0\t\t\nrow=dotnet-desktop\tcancelled\t0\t\t\nrow=firefox\tcancelled\t0\t\t\nbeat=4\nend\n");
    model.tick(&mut helper, now);
    assert!(!model.busy() && !model.cancelling());
    assert_eq!(states(&model), [RowState::Installed, RowState::Installed, RowState::Cancelled, RowState::NotInstalled, RowState::Cancelled]);
    assert_eq!(state_text(&model.rows[2]), "Cancelled");
    // Going on: they are still ticked, and Install takes them up again.
    assert_eq!(ticked(&model), ["dotnet-desktop", "firefox"]);
    let rows = model.selected();
    assert!(model.install(&mut helper, &rows, now));
    assert_eq!(helper.started[2], (3, "install dotnet-desktop firefox".to_string()));
}

#[test]
fn opened_again_the_page_shows_what_is_still_missing() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let mut model = ready(&mut helper, now);
    model.toggle(4);
    let rows = model.selected();
    model.install(&mut helper, &rows, now);
    helper.says(2, "state=done\nrow=vcredist-x64\tinstalled\t0\t\t\nrow=firefox\tfailed\t0\t\tnetwork error\nend\n");
    model.tick(&mut helper, now);
    // The page opens again: what the helper finds now, and the failed
    // row keeps its tick and why.
    model.ask(&mut helper, now);
    assert_eq!(helper.started[2], (3, "look".to_string()));
    helper.says(3, &LOOK.replace("VCRedistLicense\t1\t0", "VCRedistLicense\t1\t1"));
    model.tick(&mut helper, now);
    assert_eq!(states(&model), [RowState::Installed, RowState::Installed, RowState::NotInstalled, RowState::NotInstalled, RowState::Failed("network error".into())]);
    assert_eq!(ticked(&model), ["firefox"]);
    // A new session (the machine was turned off half-way): the rows are
    // the helper's, the missing ones not installed.
    let mut helper = Fake::default();
    let model = ready(&mut helper, now);
    assert_eq!(states(&model)[0], RowState::NotInstalled);
    // Something removed since: its row is back.
    let mut model = model;
    model.ask(&mut helper, now);
    helper.says(2, &LOOK.replace("VCRedistLicense\t1\t1", "VCRedistLicense\t1\t0"));
    model.tick(&mut helper, now);
    assert_eq!(states(&model)[1], RowState::NotInstalled);
}

/// The page opened for a program that lacks something does not say what
/// became of an Install before it (seen in a VM, #2969).
#[test]
fn a_row_asked_for_clears_what_the_last_install_said() {
    let mut model = ready(&mut Fake::default(), crate::shell::now());
    model.message = Some("You did not allow the changes, so nothing was installed.".into());
    model.want("firefox");
    assert_eq!((model.message.as_deref(), ticked(&model)), (None, vec!["firefox"]));
}

#[test]
fn a_refused_request_installs_nothing_says_so_and_keeps_the_ticks() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let mut model = ready(&mut helper, now);
    let rows = model.selected();
    model.install(&mut helper, &rows, now);
    helper.says(2, &format!("row=vcredist-x64\tcancelled\t0\t\t\nerror=You did not allow the changes, so nothing was installed.\n{}", LOOK.replace("state=done", "state=failed")));
    model.tick(&mut helper, now);
    assert_eq!(states(&model)[0], RowState::NotInstalled);
    assert_eq!(model.message.as_deref(), Some("You did not allow the changes, so nothing was installed."));
    assert_eq!(ticked(&model), ["vcredist-x64"]);
    assert_eq!(Page::default().note(&model, true), Some(("You did not allow the changes, so nothing was installed.".into(), true)));
    // The next Install clears it.
    let rows = model.selected();
    model.install(&mut helper, &rows, now);
    assert!(model.message.is_none());
}

#[test]
fn a_helper_that_cannot_start_or_stops_answering_is_said_not_waited_for() {
    let now = crate::shell::now();
    // The App Center is gone: the page says so and Retry asks again.
    let mut helper = Fake { refuse: Some("The App Center is not installed.".into()), ..Fake::default() };
    let mut model = Model::default();
    model.ask(&mut helper, now);
    assert_eq!(model.list, List::Failed("The App Center is not installed.".into()));
    assert_eq!(Page::default().targets(&model, true), [Target::RetryList, Target::Skip]);
    helper.refuse = None;
    model.ask(&mut helper, now);
    assert_eq!(model.list, List::Asking);
    // It never answers: given up after the stall, not before.
    assert!(!model.tick(&mut helper, now + STALL - Duration::from_secs(1)));
    assert!(model.tick(&mut helper, now + STALL));
    assert_eq!(model.list, List::Failed(NO_ANSWER.into()));
    // An install whose helper goes quiet fails its rows; one that keeps
    // beating goes on.
    let mut helper = Fake::default();
    let mut model = ready(&mut helper, now);
    let rows = model.selected();
    model.install(&mut helper, &rows, now);
    helper.says(2, "state=running\nrow=vcredist-x64\tinstalling\t0\t\t\nbeat=1\nend\n");
    model.tick(&mut helper, now);
    let later = now + STALL - Duration::from_secs(1);
    helper.says(2, "state=running\nrow=vcredist-x64\tinstalling\t0\t\t\nbeat=2\nend\n");
    model.tick(&mut helper, later);
    assert!(!model.tick(&mut helper, later + STALL - Duration::from_secs(1)));
    assert_eq!(states(&model)[0], RowState::Installing);
    assert!(model.tick(&mut helper, later + STALL));
    assert_eq!(states(&model)[0], RowState::Failed(NO_ANSWER.into()));
    assert!(!model.busy());
    // An older run's file is not this run's.
    let rows = model.selected();
    model.install(&mut helper, &rows, now);
    assert!(!model.tick(&mut helper, now));
    assert_eq!(states(&model)[0], RowState::Waiting);
}

#[test]
fn without_a_network_the_page_says_so_and_install_waits_for_one() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let model = ready(&mut helper, now);
    let page = Page::default();
    assert!(!can_install(&model, false));
    assert_eq!(page.note(&model, false), Some((NO_NETWORK.into(), true)));
    // The rows are there all the same (looking needs no network), and
    // Skip; nothing was fetched.
    assert_eq!(page.targets(&model, false), [Target::Check(0), Target::Terms(0), Target::Terms(1), Target::Check(2), Target::Terms(2), Target::Check(3), Target::Terms(3), Target::Check(4), Target::Terms(4), Target::Skip]);
    assert_eq!(page.focused(&model, false), Target::Skip);
    assert_eq!(helper.started, [(1, "look".to_string())]);
    // The network is there: Install is, and is where the keyboard starts.
    assert!(can_install(&model, true));
    assert_eq!(page.note(&model, true), None);
    assert_eq!(page.targets(&model, true).iter().rev().take(2).collect::<Vec<_>>(), [&Target::Skip, &Target::Install]);
    assert_eq!(page.focused(&model, true), Target::Install);
}

#[test]
fn a_program_that_lacks_a_component_gets_its_row_ticked_alone() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    // Asked for before the rows are known.
    let mut model = Model::default();
    model.want("vcredist-x86");
    model.ask(&mut helper, now);
    helper.says(1, &LOOK.replace("VCRedistLicense\t1\t1", "VCRedistLicense\t1\t0"));
    model.tick(&mut helper, now);
    assert_eq!(ticked(&model), ["vcredist-x86"]);
    // And once they are.
    model.want("dotnet-desktop");
    assert_eq!(ticked(&model), ["dotnet-desktop"]);
    // One that is installed already, or no component: nothing ticked.
    let mut model = ready(&mut helper, now);
    model.want("vcredist-x86");
    assert!(ticked(&model).is_empty());
    model.want("no-such");
    assert!(ticked(&model).is_empty());
}

fn inside(outer: Rect, inner: Rect) -> bool {
    inner.left >= outer.left && inner.top >= outer.top && inner.right <= outer.right && inner.bottom <= outer.bottom && inner.width() > 0 && inner.height() > 0
}

fn apart(a: Rect, b: Rect) -> bool {
    a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top
}

fn window(screen: (i32, i32), scale: Scale) -> Window {
    Window::sized(screen, scale, page::WIDTH, page::HEIGHT)
}

/// The screens the page must be whole on: the usual one, a big one
/// scaled, the smallest, and 1024x768 at 200 %.
const SCREENS: [((i32, i32), Scale); 4] = [((1024, 768), Scale::NORMAL), ((1920, 1080), Scale(150)), ((800, 600), Scale::NORMAL), ((1024, 768), Scale(200))];

#[test]
fn every_row_the_room_lines_and_both_buttons_fit_on_each_screen() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let model = ready(&mut helper, now);
    let page = Page::default();
    let n = model.rows.len();
    for (screen, scale) in SCREENS {
        let window = window(screen, scale);
        let on_screen = Rect::new(0, 0, screen.0, screen.1 - crate::shell::taskbar_height());
        assert!(inside(on_screen, window.rect), "{screen:?} {scale:?}: {:?}", window.rect);
        let body = window.body();
        let height = page.row_height(&window, n);
        assert!((ROW_LEAST..=ROW).contains(&height), "{screen:?} {scale:?}: {height}");
        for i in 0..n {
            let row = page.row_rect(&window, i, n);
            assert!(inside(body, row), "{screen:?} {scale:?} row {i}");
            let (check, state, terms, retry) = (page.check_rect(&window, i, n), page.state_rect(&window, i, n), page.terms_rect(&window, &model, i), page.retry_rect(&window, i, n));
            assert!(inside(row, check) && inside(row, state) && inside(row, terms) && inside(row, retry), "{screen:?} {scale:?} row {i}: {terms:?} in {row:?}");
            assert!(apart(check, terms) && apart(terms, state) && apart(check, state));
            if i > 0 {
                assert_eq!(page.row_rect(&window, i - 1, n).bottom, row.top);
            }
        }
        // Under the last row: the lines, then Install and Skip side by side.
        let last = page.row_rect(&window, n - 1, n);
        let (foot, install, skip) = (page.foot_rect(&window), page.install_rect(&window), page.skip_rect(&window));
        assert!(inside(body, foot) && foot.top >= last.bottom, "{screen:?} {scale:?}: {foot:?} under {last:?}");
        assert!(inside(body, install) && inside(body, skip) && apart(install, skip) && install.top >= foot.bottom);
    }
    // Where there is the room a row is as tall as Get started's.
    assert_eq!(page.row_height(&window((1024, 768), Scale::NORMAL), n), ROW);
}

#[test]
fn the_keyboard_alone_ticks_installs_cancels_and_skips() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let mut model = ready(&mut helper, now);
    let mut page = Page::default();
    let none = Mods::default();
    // It starts on Install: Enter installs what is ticked.
    assert_eq!(page.key(Key::Enter, none, &model, true), Outcome::Install);
    // Tab goes on to Skip, then round to the first row's box; Shift+Tab
    // back.
    assert_eq!(page.key(Key::Tab, none, &model, true), Outcome::Redraw);
    assert_eq!(page.focused(&model, true), Target::Skip);
    page.key(Key::Tab, none, &model, true);
    assert_eq!(page.focused(&model, true), Target::Check(0));
    assert_eq!(page.key(Key::Char(' '), none, &model, true), Outcome::Toggle(0));
    page.key(Key::Down, none, &model, true);
    assert_eq!(page.focused(&model, true), Target::Terms(0));
    assert_eq!(page.key(Key::Enter, none, &model, true), Outcome::Terms(0));
    assert_eq!(page.note(&model, true), Some(("Terms: https://aka.ms/VCRedistLicense".into(), false)), "the address is spelled out");
    page.key(Key::Tab, Mods { shift: true, ..none }, &model, true);
    page.key(Key::Up, none, &model, true);
    assert_eq!(page.focused(&model, true), Target::Skip);
    assert_eq!(page.key(Key::Enter, none, &model, true), Outcome::Skip);
    // Esc and Alt+F4 close the window from anywhere.
    assert_eq!(page.key(Key::Escape, none, &model, true), Outcome::Close);
    assert_eq!(page.key(Key::F4, Mods { alt: true, ..none }, &model, true), Outcome::Close);
    // While it installs: Cancel is there but never where the keyboard
    // lands by itself, the boxes are not, and Skip still is.
    let rows = model.selected();
    model.install(&mut helper, &rows, now);
    let mut page = Page::default();
    assert_eq!(page.targets(&model, true), [Target::Terms(0), Target::Terms(1), Target::Terms(2), Target::Terms(3), Target::Terms(4), Target::Cancel, Target::Skip]);
    assert_eq!(page.focused(&model, true), Target::Skip);
    page.key(Key::Up, none, &model, true);
    assert_eq!(page.key(Key::Enter, none, &model, true), Outcome::Cancel);
    model.cancel(&mut helper);
    assert!(!page.targets(&model, true).contains(&Target::Cancel));
    assert_eq!(page.note(&Model::default(), true), None);
    assert!(page.note(&model, true).is_some_and(|(text, failed)| text.starts_with("Stopping") && !failed));
    // Still asking what is installed: only Skip.
    assert_eq!(page.targets(&Model::default(), true), [Target::Skip]);
}

#[test]
fn presses_reach_the_parts_at_every_scale() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let model = ready(&mut helper, now);
    for (screen, scale) in SCREENS {
        let mut window = window(screen, scale);
        let mut page = Page::default();
        let n = model.rows.len();
        let at = |w: &Window, r: Rect| {
            let r = w.zoom().rect(r);
            ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
        };
        let (x, y) = at(&window, page.check_rect(&window, 2, n));
        assert_eq!(page.click(&mut window, x, y, &model, true), Outcome::Toggle(2), "{screen:?} {scale:?}");
        // The installed row has no box to press.
        let (x, y) = at(&window, page.check_rect(&window, 1, n));
        assert_eq!(page.click(&mut window, x, y, &model, true), Outcome::Nothing);
        let (x, y) = at(&window, page.terms_rect(&window, &model, 4));
        assert_eq!(page.click(&mut window, x, y, &model, true), Outcome::Terms(4));
        let (x, y) = at(&window, page.install_rect(&window));
        assert_eq!(page.click(&mut window, x, y, &model, true), Outcome::Install);
        assert_eq!(page.click(&mut window, x, y, &model, false), Outcome::Nothing, "no network: Install is not pressed");
        let (x, y) = at(&window, page.skip_rect(&window));
        assert_eq!(page.click(&mut window, x, y, &model, false), Outcome::Skip);
        let (x, y) = at(&window, window.close_rect());
        assert_eq!(page.click(&mut window, x, y, &model, true), Outcome::Close);
        // The caption drags the window.
        let (x, y) = at(&window, Rect::new(window.caption_rect().left + 40, window.caption_rect().top, window.caption_rect().left + 60, window.caption_rect().bottom));
        assert_eq!(page.click(&mut window, x, y, &model, true), Outcome::Nothing);
        assert!(window.drag.is_some());
        assert_eq!(page.click(&mut window, -5, -5, &model, true), Outcome::Nothing);
    }
}

fn painted(page: &Page, window: &Window, model: &Model, online: bool, screen: (i32, i32)) -> Surface {
    let mut surface = Surface::new(screen.0, screen.1, 24);
    let clip = Region::from_rect(surface.bounds());
    let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    page.paint(&mut p, window, model, online, true);
    surface
}

/// The pixels of `rect` (on the screen) that differ between two paints.
fn differing(a: &Surface, b: &Surface, rect: Rect) -> usize {
    (rect.top..rect.bottom).flat_map(|y| (rect.left..rect.right).map(move |x| (x, y))).filter(|&(x, y)| a.get(x, y) != b.get(x, y)).count()
}

#[test]
fn it_draws_inside_its_frame_and_each_state_shows() {
    let now = crate::shell::now();
    for (screen, scale) in [((1024, 768), Scale::NORMAL), ((1024, 768), Scale(200))] {
        let window = window(screen, scale);
        let page = Page::default();
        let blank = Surface::new(screen.0, screen.1, 24);
        let asking = painted(&page, &window, &Model::default(), true, screen);
        // Nothing outside the window; all of it inside.
        let everywhere = Rect::new(0, 0, screen.0, screen.1);
        assert_eq!(differing(&asking, &blank, everywhere), differing(&asking, &blank, window.rect));
        assert!(differing(&asking, &blank, window.rect) > 0);
        let mut helper = Fake::default();
        let mut model = ready(&mut helper, now);
        let n = model.rows.len();
        let rows = painted(&page, &window, &model, true, screen);
        let on_screen = |r: Rect| window.zoom().rect(r);
        // A box on each row that can be installed, none on the installed
        // one; the size, the link, the lines and Install.
        assert!(differing(&rows, &asking, on_screen(page.check_rect(&window, 0, n))) > 0);
        assert_eq!(differing(&rows, &asking, on_screen(page.check_rect(&window, 1, n))), 0);
        assert!(differing(&rows, &asking, on_screen(page.state_rect(&window, 0, n))) > 0);
        assert!(differing(&rows, &asking, on_screen(page.terms_rect(&window, &model, 0))) > 0);
        assert!(differing(&rows, &asking, on_screen(page.foot_rect(&window))) > 0);
        assert!(differing(&rows, &asking, on_screen(page.install_rect(&window))) > 0);
        // A tick cleared shows, and changes the line of what is needed.
        model.toggle(0);
        let cleared = painted(&page, &window, &model, true, screen);
        assert!(differing(&cleared, &rows, on_screen(page.check_rect(&window, 0, n))) > 0);
        assert!(differing(&cleared, &rows, on_screen(page.foot_rect(&window))) > 0);
        model.toggle(0);
        // No network: said under the rows, which stay as they are.
        let offline = painted(&page, &window, &model, false, screen);
        assert!(differing(&offline, &rows, on_screen(page.foot_rect(&window))) > 0);
        assert_eq!(differing(&offline, &rows, on_screen(page.row_rect(&window, 2, n))), 0);
        // Installing: progress where the size was; the other rows stay.
        let ticked = model.selected();
        model.install(&mut helper, &ticked, now);
        helper.says(2, "state=running\nrow=vcredist-x64\tdownloading\t30\t40\t\nbeat=0\nend\n");
        model.tick(&mut helper, now);
        let installing = painted(&page, &window, &model, true, screen);
        assert!(differing(&installing, &rows, on_screen(page.state_rect(&window, 0, n))) > 0);
        assert_eq!(differing(&installing, &rows, on_screen(page.row_rect(&window, 3, n))), 0);
        assert!(differing(&installing, &rows, on_screen(page.install_rect(&window))) > 0, "Cancel is where Install was");
        // Failed: why is written and Retry is there.
        helper.says(2, "state=done\nrow=vcredist-x64\tfailed\t0\t\tnot signed by Microsoft Corporation\nend\n");
        model.tick(&mut helper, now);
        let failed = painted(&page, &window, &model, true, screen);
        assert!(differing(&failed, &rows, on_screen(page.retry_rect(&window, 0, n))) > 0);
        assert!(differing(&failed, &rows, on_screen(page.row_rect(&window, 0, n))) > 0);
    }
}
