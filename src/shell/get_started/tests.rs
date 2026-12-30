//! The Get started page without the shell: the helper's status text, the
//! picks matched to a catalogue, the rows' states with a helper that is a
//! test's, and the window's layout, keys and drawing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::{Duration, Instant};

use super::model::{rows, Catalogue, Helper, Model, RowState, NO_ANSWER, STALL};
use super::picks::{Pick, PICKS};
use super::status::{self, Offer, State, Step};
use super::window::{bar, state_text, Outcome, Target, Window, ROW};
use crate::shell::panel::Scale;
use crate::shell::{Key, Mods};
use crate::win32::gfx::{Rect, Region, Surface};
use crate::win32::user::Painter;

const TEST_PICKS: &[Pick] = &[
    Pick { category: "Web browser", ids: &["A.A"] },
    Pick { category: "Mail", ids: &["B.B", "B.Alt"] },
    Pick { category: "Office", ids: &["C.C"] },
];

/// A helper that starts nothing: what it was asked, and the status text
/// the test gives it.
#[derive(Default)]
struct Fake {
    started: Vec<(u64, String)>,
    text: Option<String>,
    /// Why it cannot start, when it cannot.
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
}

fn offer(id: &str, installed: bool) -> Offer {
    Offer { id: id.into(), name: format!("{id} app"), version: "1.0".into(), installed }
}

/// A model whose catalogue answered: A.A and C.C not installed, B.Alt
/// installed.
fn ready(helper: &mut Fake, now: Instant) -> Model {
    let mut model = Model::new(TEST_PICKS);
    model.ask(helper, now);
    helper.text = Some("run=1\nstate=done\nprogram=A.A\tAlpha\t1.0\t0\nprogram=B.Alt\tBeta\t2.0\t1\nprogram=C.C\tGamma\t3.0\t0\nend\n".into());
    assert!(model.tick(helper, now));
    assert_eq!(model.catalogue, Catalogue::Ready);
    model
}

fn states(model: &Model) -> Vec<RowState> {
    model.rows.iter().map(|r| r.state.clone()).collect()
}

#[test]
fn the_helpers_status_is_read_only_when_whole() {
    let said = status::parse("run=7\nstate=running\nstep=downloading\ndone=10\ntotal=40\nbeat=0\nlater=thing\nend\n").unwrap();
    assert_eq!((said.run.as_str(), said.state, said.step, said.done, said.total), ("7", State::Running, Some(Step::Downloading), 10, Some(40)));
    let said = status::parse("run=7\r\nstate=failed\r\nstep=installing\r\ndone=40\r\nerror=the installer ended with 5\r\nend\r\n").unwrap();
    assert_eq!((said.state, said.step, said.total, said.error.as_deref()), (State::Failed, Some(Step::Installing), None, Some("the installer ended with 5")));
    let said = status::parse("run=3\nstate=done\nprogram=Mozilla.Firefox\tFirefox\t162.0.2\t1\nprogram=A.B\tTab here\t1\t0\nprogram=\tno id\t1\t0\nprogram=short\nend\n").unwrap();
    assert_eq!(said.programs, [Offer { id: "Mozilla.Firefox".into(), name: "Firefox".into(), version: "162.0.2".into(), installed: true }, Offer { id: "A.B".into(), name: "Tab here".into(), version: "1".into(), installed: false }]);
    // Not written to its end, empty, no run, no state, a state not known.
    for text in ["run=7\nstate=running\n", "", "end\n", "run=7\nend\n", "state=done\nend\n", "run=7\nstate=paused\nend\n"] {
        assert_eq!(status::parse(text), None, "{text:?}");
    }
}

#[test]
fn the_picks_the_catalogue_lists_become_rows_and_the_others_are_hidden() {
    // B.B is not listed, its second choice is; C.C is not listed at all.
    let listed = [offer("a.a", false), offer("B.Alt", true), offer("Z.Z", false)];
    let found = rows(TEST_PICKS, &listed);
    assert_eq!(found.iter().map(|r| (r.category, r.id.as_str())).collect::<Vec<_>>(), [("Web browser", "a.a"), ("Mail", "B.Alt")]);
    // What is installed says so and is not ticked; the rest is.
    assert_eq!((found[0].state.clone(), found[0].selected, found[0].installable()), (RowState::NotInstalled, true, true));
    assert_eq!((found[1].state.clone(), found[1].selected, found[1].installable()), (RowState::Installed, false, false));
    // The preferred id wins when both are listed.
    assert_eq!(rows(TEST_PICKS, &[offer("B.Alt", false), offer("B.B", false)])[0].id, "B.B");
    assert!(rows(TEST_PICKS, &[]).is_empty());
    // The shipped table: six kinds, each with an id, none twice.
    assert_eq!(PICKS.iter().map(|p| p.category).collect::<Vec<_>>(), ["Web browser", "Mail", "Office", "Media player", "Archiver", "Text editor"]);
    let ids: Vec<&str> = PICKS.iter().flat_map(|p| p.ids.iter().copied()).collect();
    assert!(PICKS.iter().all(|p| !p.ids.is_empty()) && ids.iter().all(|id| !id.contains([' ', '\t', '"'])));
    assert!(ids.iter().enumerate().all(|(i, id)| !ids[..i].contains(id)), "{ids:?}");
}

#[test]
fn a_row_goes_from_install_through_progress_to_installed() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let mut model = Model::new(TEST_PICKS);
    assert_eq!(model.catalogue, Catalogue::NotAsked);
    model.ask(&mut helper, now);
    assert_eq!(helper.started, [(1, "offer A.A B.B B.Alt C.C".to_string())]);
    assert_eq!(model.catalogue, Catalogue::Asking);
    // Nothing said yet, or only that it runs: nothing changes.
    assert!(!model.tick(&mut helper, now));
    helper.text = Some("run=1\nstate=running\nend\n".into());
    assert!(!model.tick(&mut helper, now) && model.rows.is_empty());
    let mut model = ready(&mut Fake::default(), now);
    let mut helper = Fake { text: Some("run=1\nstate=done\nend\n".into()), ..Fake::default() };
    assert_eq!(states(&model), [RowState::NotInstalled, RowState::Installed, RowState::NotInstalled]);
    assert!(!model.busy() && !model.started());
    // Install: it waits until the next look, then the helper is started.
    assert!(model.install(0));
    assert!(!model.install(0), "asked for already");
    assert!(!model.install(1), "installed already");
    assert_eq!(model.rows[0].state, RowState::Waiting);
    assert!(model.busy() && model.started());
    assert!(model.tick(&mut helper, now));
    assert_eq!(helper.started, [(2, "install A.A".to_string())]);
    assert_eq!(model.rows[0].state, RowState::Installing { step: None, done: 0, total: None });
    // The file still says the last run's end: not this one's.
    assert!(!model.tick(&mut helper, now));
    helper.text = Some("run=2\nstate=running\nstep=downloading\ndone=10\ntotal=40\nbeat=0\nend\n".into());
    assert!(model.tick(&mut helper, now));
    assert_eq!(model.rows[0].state, RowState::Installing { step: Some(Step::Downloading), done: 10, total: Some(40) });
    assert!(!model.tick(&mut helper, now), "the same text again");
    helper.text = Some("run=2\nstate=running\nstep=installing\ndone=40\ntotal=40\nbeat=1\nend\n".into());
    assert!(model.tick(&mut helper, now));
    assert_eq!(model.rows[0].state, RowState::Installing { step: Some(Step::Installing), done: 40, total: Some(40) });
    helper.text = Some("run=2\nstate=done\nstep=installing\ndone=40\ntotal=40\nbeat=2\nend\n".into());
    assert!(model.tick(&mut helper, now));
    assert_eq!((model.rows[0].state.clone(), model.rows[0].selected), (RowState::Installed, false));
    assert!(!model.busy());
    assert_eq!(helper.started.len(), 1, "nothing more is started");
}

#[test]
fn a_failed_install_says_why_and_retry_installs_it() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let mut model = ready(&mut helper, now);
    model.install(2);
    model.tick(&mut helper, now);
    assert_eq!(helper.started.last().unwrap(), &(2, "install C.C".to_string()));
    helper.text = Some("run=2\nstate=failed\nstep=downloading\ndone=3\nbeat=0\nerror=the download stopped early\nend\n".into());
    assert!(model.tick(&mut helper, now));
    assert_eq!(model.rows[2].state, RowState::Failed("the download stopped early".into()));
    assert!(model.rows[2].installable() && !model.busy());
    // Retry is Install again: a new run.
    assert!(model.install(2));
    model.tick(&mut helper, now);
    assert_eq!(helper.started.last().unwrap(), &(3, "install C.C".to_string()));
    assert_eq!(model.rows[2].state, RowState::Installing { step: None, done: 0, total: None });
    helper.text = Some("run=3\nstate=done\nend\n".into());
    model.tick(&mut helper, now);
    assert_eq!(model.rows[2].state, RowState::Installed);
    // A failure that does not say why still fails; a helper that cannot
    // be started fails the row at once.
    let mut model = ready(&mut helper, now);
    model.install(0);
    model.tick(&mut helper, now);
    let run = helper.started.last().unwrap().0;
    helper.text = Some(format!("run={run}\nstate=failed\nend\n"));
    model.tick(&mut helper, now);
    assert!(matches!(model.rows[0].state, RowState::Failed(_)));
    helper.refuse = Some("The App Center is not installed.".into());
    model.install(0);
    assert!(model.tick(&mut helper, now));
    assert_eq!(model.rows[0].state, RowState::Failed("The App Center is not installed.".into()));
    assert!(!model.busy());
}

#[test]
fn install_all_selected_installs_the_ticked_rows_one_after_the_other() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let mut model = ready(&mut helper, now);
    assert_eq!(model.selected(), [0, 2]);
    // An installed row cannot be ticked; the others can be unticked.
    assert!(!model.toggle(1));
    assert!(model.toggle(2) && model.selected() == [0]);
    assert!(model.toggle(2));
    assert!(model.install_selected());
    assert_eq!(states(&model), [RowState::Waiting, RowState::Installed, RowState::Waiting]);
    assert!(model.selected().is_empty() && !model.install_selected());
    model.tick(&mut helper, now);
    assert_eq!(helper.started.len(), 2, "one helper at a time");
    assert_eq!(model.rows[2].state, RowState::Waiting);
    // The catalogue is not asked again under them.
    model.ask(&mut helper, now);
    assert_eq!(helper.started.len(), 2);
    // The first fails: the second still gets its turn.
    helper.text = Some("run=2\nstate=failed\nerror=declined\nend\n".into());
    model.tick(&mut helper, now);
    assert_eq!(helper.started.last().unwrap(), &(3, "install C.C".to_string()));
    assert_eq!(states(&model), [RowState::Failed("declined".into()), RowState::Installed, RowState::Installing { step: None, done: 0, total: None }]);
    helper.text = Some("run=3\nstate=done\nend\n".into());
    model.tick(&mut helper, now);
    assert_eq!(model.rows[2].state, RowState::Installed);
    assert!(!model.busy());
    // Asked again when idle (the window opened again): the rows stay
    // until the answer, which may say more is installed.
    model.ask(&mut helper, now);
    assert_eq!(helper.started.last().unwrap().1, "offer A.A B.B B.Alt C.C");
    assert_eq!((model.catalogue.clone(), model.rows.len()), (Catalogue::Ready, 3));
    helper.text = Some("run=4\nstate=failed\nerror=no network\nend\n".into());
    model.tick(&mut helper, now);
    assert_eq!((model.catalogue.clone(), model.rows.len()), (Catalogue::Ready, 3), "what was read stays");
}

#[test]
fn without_a_network_the_page_says_so_and_retry_asks_again() {
    let start = crate::shell::now();
    let mut helper = Fake::default();
    let mut model = Model::new(TEST_PICKS);
    model.ask(&mut helper, start);
    // The helper says it could not reach the catalogue.
    helper.text = Some("run=1\nstate=failed\nerror=OTW catalogue: Could not be reached (no address for the name)\nend\n".into());
    assert!(model.tick(&mut helper, start));
    assert_eq!(model.catalogue, Catalogue::Failed("OTW catalogue: Could not be reached (no address for the name)".into()));
    assert!(model.rows.is_empty() && !model.busy());
    assert!(!model.tick(&mut helper, start + STALL * 10), "nothing runs: nothing times out");
    // Retry: asked again, and this time it answers.
    model.ask(&mut helper, start);
    assert_eq!((helper.started.len(), model.catalogue.clone()), (2, Catalogue::Asking));
    helper.text = Some("run=2\nstate=done\nprogram=A.A\tAlpha\t1.0\t0\nend\n".into());
    model.tick(&mut helper, start);
    assert_eq!((model.catalogue.clone(), model.rows.len()), (Catalogue::Ready, 1));
    // A helper that never says anything (it hangs, or never started) is
    // given up after a minute; each look before that returns at once.
    let mut helper = Fake::default();
    let mut model = Model::new(TEST_PICKS);
    model.ask(&mut helper, start);
    assert!(!model.tick(&mut helper, start + STALL - Duration::from_secs(1)));
    assert_eq!(model.catalogue, Catalogue::Asking);
    assert!(model.tick(&mut helper, start + STALL));
    assert_eq!(model.catalogue, Catalogue::Failed(NO_ANSWER.into()));
    assert!(!model.busy());
    // The App Center is not there at all.
    helper.refuse = Some("The App Center is not installed.".into());
    model.ask(&mut helper, start);
    assert_eq!(model.catalogue, Catalogue::Failed("The App Center is not installed.".into()));
    assert!(!model.busy());
}

#[test]
fn an_install_that_keeps_saying_something_goes_on_and_a_silent_one_is_given_up() {
    let start = crate::shell::now();
    let mut helper = Fake::default();
    let mut model = ready(&mut helper, start);
    model.install(0);
    model.tick(&mut helper, start);
    // An installer that takes ten minutes: the beat changes, the row stays.
    let mut now = start;
    for beat in 0..20 {
        now += Duration::from_secs(30);
        helper.text = Some(format!("run=2\nstate=running\nstep=installing\ndone=40\ntotal=40\nbeat={beat}\nend\n"));
        model.tick(&mut helper, now);
        assert_eq!(model.rows[0].state, RowState::Installing { step: Some(Step::Installing), done: 40, total: Some(40) }, "beat {beat}");
    }
    // Then nothing new for a minute.
    assert!(!model.tick(&mut helper, now + STALL - Duration::from_secs(1)));
    assert!(model.tick(&mut helper, now + STALL));
    assert_eq!(model.rows[0].state, RowState::Failed(NO_ANSWER.into()));
    assert!(!model.busy() && model.rows[0].installable());
}

#[test]
fn a_row_says_its_state_in_words_and_a_bar() {
    assert_eq!(state_text(&RowState::NotInstalled), "");
    assert_eq!(state_text(&RowState::Waiting), "Waiting for its turn");
    assert_eq!(state_text(&RowState::Installing { step: None, done: 0, total: None }), "Starting...");
    let downloading = RowState::Installing { step: Some(Step::Downloading), done: 12 << 20, total: Some(60 << 20) };
    assert_eq!(state_text(&downloading), "Downloading 12 of 60 MiB (20%)");
    assert_eq!(bar(&downloading), Some(200));
    let unknown = RowState::Installing { step: Some(Step::Downloading), done: 12 << 20, total: None };
    assert_eq!((state_text(&unknown).as_str(), bar(&unknown)), ("Downloading 12 MiB", Some(0)));
    // More than the catalogue said: the bar is full, not past its end.
    assert_eq!(bar(&RowState::Installing { step: Some(Step::Downloading), done: 90, total: Some(60) }), Some(1000));
    let installing = RowState::Installing { step: Some(Step::Installing), done: 60, total: Some(60) };
    assert_eq!((state_text(&installing).as_str(), bar(&installing)), ("Installing...", Some(1000)));
    assert_eq!((state_text(&RowState::Installed).as_str(), bar(&RowState::Installed)), ("Installed", None));
    assert_eq!(state_text(&RowState::Failed("declined".into())), "Failed: declined");
    assert_eq!(bar(&RowState::Failed("declined".into())), None);
}

fn inside(outer: Rect, inner: Rect) -> bool {
    inner.left >= outer.left && inner.top >= outer.top && inner.right <= outer.right && inner.bottom <= outer.bottom && inner.width() > 0 && inner.height() > 0
}

fn apart(a: Rect, b: Rect) -> bool {
    a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top
}

#[test]
fn the_window_has_room_for_every_row_and_its_buttons_do_not_overlap() {
    for (screen, scale) in [((1024, 700), Scale::NORMAL), ((1920, 1080), Scale(150)), ((800, 600), Scale::NORMAL)] {
        let window = Window::new(screen, scale, PICKS.len());
        let on_screen = Rect::new(0, 0, screen.0, screen.1 - crate::shell::taskbar_height());
        assert!(inside(on_screen, window.rect), "{screen:?} {scale:?}: {:?}", window.rect);
        // In the middle.
        assert!((window.rect.left - (screen.0 - window.rect.right)).abs() <= 1);
        let body = window.body();
        assert!(inside(window.area(), body) && inside(window.area(), window.caption_rect()) && inside(window.caption_rect(), window.close_rect()));
        for i in 0..PICKS.len() {
            let row = window.row_rect(i);
            assert!(inside(body, row), "row {i}");
            assert_eq!(row.height(), ROW);
            assert!(inside(row, window.check_rect(i)) && inside(row, window.button_rect(i)) && inside(row, window.state_rect(i)));
            assert!(apart(window.check_rect(i), window.state_rect(i)) && apart(window.state_rect(i), window.button_rect(i)));
            if i > 0 {
                assert_eq!(window.row_rect(i - 1).bottom, row.top);
            }
        }
        // The buttons at the bottom are under the last row, side by side.
        let last = window.row_rect(PICKS.len() - 1);
        let (all, skip) = (window.install_all_rect(), window.skip_rect());
        assert!(inside(body, all) && inside(body, skip) && apart(all, skip));
        assert!(all.top >= last.bottom && all.right <= skip.left);
        assert!(inside(body, window.retry_rect()) && apart(window.retry_rect(), skip));
    }
}

#[test]
fn presses_and_keys_reach_the_parts_that_can_be_used_now() {
    let now = crate::shell::now();
    let mut helper = Fake::default();
    let mut model = ready(&mut helper, now);
    let mut window = Window::new((1920, 1080), Scale(150), PICKS.len());
    let at = |w: &Window, r: Rect| {
        let r = w.zoom().rect(r);
        ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
    };
    // Rows that can be installed have a tick and a button; the installed
    // one has neither.
    assert_eq!(window.targets(&model), [Target::Check(0), Target::Button(0), Target::Check(2), Target::Button(2), Target::Components, Target::InstallAll, Target::Skip]);
    // "Components..." leads to the page of what programs need (#3051).
    let (x, y) = at(&window, window.components_rect());
    assert_eq!(window.click(x, y, &model), Outcome::Components);
    assert!(apart(window.components_rect(), window.install_all_rect()) && inside(window.body(), window.components_rect()));
    let (x, y) = at(&window, window.button_rect(1));
    assert_eq!(window.hit(x, y, &model), None);
    assert_eq!(window.click(x, y, &model), Outcome::Nothing);
    let (x, y) = at(&window, window.check_rect(2));
    assert_eq!(window.click(x, y, &model), Outcome::Toggle(2));
    let (x, y) = at(&window, window.button_rect(0));
    assert_eq!(window.click(x, y, &model), Outcome::Install(0));
    let (x, y) = at(&window, window.install_all_rect());
    assert_eq!(window.click(x, y, &model), Outcome::InstallAll);
    let (x, y) = at(&window, window.skip_rect());
    assert_eq!(window.click(x, y, &model), Outcome::Close);
    let (x, y) = at(&window, window.close_rect());
    assert_eq!(window.click(x, y, &model), Outcome::Close);
    assert_eq!(window.hit(window.rect.right + 5, window.rect.top + 5, &model), None);
    // The caption moves it, not off the screen's top.
    let before = window.rect;
    let (x, y) = (before.left + 40, before.top + 8);
    assert_eq!(window.click(x, y, &model), Outcome::Nothing);
    assert!(window.drag_to(x + 30, y - 2000, (1920, 1080)));
    assert_eq!((window.rect.left, window.rect.top, window.rect.width()), (before.left + 30, 0, before.width()));
    window.drag = None;
    assert!(!window.drag_to(0, 0, (1920, 1080)));
    // Keys: Enter is "Install all selected" at first; Tab and the arrows
    // go round; Space presses; Escape and Alt+F4 close.
    let mut window = Window::new((1024, 700), Scale::NORMAL, PICKS.len());
    assert_eq!(window.focused(&model), Target::InstallAll);
    assert_eq!(window.key(Key::Enter, Mods::default(), &model), Outcome::InstallAll);
    assert_eq!(window.key(Key::Tab, Mods::default(), &model), Outcome::Redraw);
    assert_eq!(window.focused(&model), Target::Skip);
    window.key(Key::Down, Mods::default(), &model);
    assert_eq!(window.focused(&model), Target::Check(0));
    assert_eq!(window.key(Key::Char(' '), Mods::default(), &model), Outcome::Toggle(0));
    window.key(Key::Tab, Mods::default(), &model);
    assert_eq!(window.key(Key::Enter, Mods::default(), &model), Outcome::Install(0));
    window.key(Key::Tab, Mods { shift: true, ..Mods::default() }, &model);
    window.key(Key::Up, Mods::default(), &model);
    assert_eq!(window.focused(&model), Target::Skip);
    assert_eq!(window.key(Key::Enter, Mods::default(), &model), Outcome::Close);
    assert_eq!(window.key(Key::Escape, Mods::default(), &model), Outcome::Close);
    assert_eq!(window.key(Key::F4, Mods { alt: true, ..Mods::default() }, &model), Outcome::Close);
    assert_eq!(window.key(Key::F4, Mods::default(), &model), Outcome::Nothing);
    // The row with the keyboard is installing now: the keyboard is on the
    // main button again, and nothing ticked leaves only Skip.
    window.focus = Some(Target::Button(0));
    model.install_selected();
    assert_eq!(window.targets(&model), [Target::Components, Target::Skip]);
    assert_eq!(window.focused(&model), Target::Skip);
    // The catalogue could not be read: Retry, then Skip.
    let mut failed = Model::new(TEST_PICKS);
    helper.refuse = Some("no".into());
    failed.ask(&mut helper, now);
    assert_eq!(window.targets(&failed), [Target::Retry, Target::Components, Target::Skip]);
    assert_eq!(window.key(Key::Enter, Mods::default(), &failed), Outcome::Retry);
    let (x, y) = at(&window, window.retry_rect());
    assert_eq!(window.click(x, y, &failed), Outcome::Retry);
    // Still asking: only Skip.
    assert_eq!(window.targets(&Model::new(TEST_PICKS)), [Target::Components, Target::Skip]);
}

fn painted(window: &Window, model: &Model, screen: (i32, i32)) -> Surface {
    let mut surface = Surface::new(screen.0, screen.1, 24);
    let clip = Region::from_rect(surface.bounds());
    let mut p = Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    window.paint(&mut p, model, true);
    surface
}

/// The pixels of `rect` (on the screen) that differ between two paints.
fn differing(a: &Surface, b: &Surface, rect: Rect) -> usize {
    (rect.top..rect.bottom).flat_map(|y| (rect.left..rect.right).map(move |x| (x, y))).filter(|&(x, y)| a.get(x, y) != b.get(x, y)).count()
}

#[test]
fn it_draws_inside_its_frame_and_each_state_shows() {
    let now = crate::shell::now();
    for (screen, scale) in [((1024, 700), Scale::NORMAL), ((1920, 1080), Scale(150))] {
        let window = Window::new(screen, scale, PICKS.len());
        let blank = Surface::new(screen.0, screen.1, 24);
        let mut helper = Fake::default();
        let asking = painted(&window, &Model::new(TEST_PICKS), screen);
        // Nothing outside the window; all of it inside.
        let everywhere = Rect::new(0, 0, screen.0, screen.1);
        assert_eq!(differing(&asking, &blank, everywhere), differing(&asking, &blank, window.rect));
        assert!(differing(&asking, &blank, window.rect) > 0);
        let mut model = ready(&mut helper, now);
        let rows = painted(&window, &model, screen);
        let on_screen = |r: Rect| window.zoom().rect(r);
        // The rows that can be installed have a tick and a button, the
        // installed one no tick.
        assert!(differing(&rows, &asking, on_screen(window.button_rect(0))) > 0);
        assert!(differing(&rows, &asking, on_screen(window.check_rect(2))) > 0);
        assert_eq!(differing(&rows, &asking, on_screen(window.check_rect(1))), 0);
        assert!(differing(&rows, &asking, on_screen(window.install_all_rect())) > 0);
        // Installing: a bar where the state is, and no button.
        model.install(0);
        model.tick(&mut helper, now);
        helper.text = Some("run=2\nstate=running\nstep=downloading\ndone=30\ntotal=40\nbeat=0\nend\n".into());
        model.tick(&mut helper, now);
        let installing = painted(&window, &model, screen);
        assert!(differing(&installing, &rows, on_screen(window.state_rect(0))) > 0);
        assert_eq!(differing(&installing, &asking, on_screen(window.button_rect(0))), 0);
        assert_eq!(differing(&installing, &rows, on_screen(window.row_rect(2))), 0, "the other rows stay");
        // Failed: its button is back (Retry), and why is written.
        helper.text = Some("run=2\nstate=failed\nerror=declined\nend\n".into());
        model.tick(&mut helper, now);
        let failed = painted(&window, &model, screen);
        assert!(differing(&failed, &asking, on_screen(window.button_rect(0))) > 0);
        assert!(differing(&failed, &rows, on_screen(window.state_rect(0))) > 0);
        // The catalogue could not be read: a line and Retry, no rows.
        let mut none = Model::new(TEST_PICKS);
        helper.refuse = Some("The App Center is not installed.".into());
        none.ask(&mut helper, now);
        let unread = painted(&window, &none, screen);
        assert!(differing(&unread, &asking, on_screen(window.retry_rect())) > 0);
        assert_eq!(differing(&unread, &asking, on_screen(window.row_rect(3))), 0);
    }
}
