use super::*;
use crate::net_failure::{CertProblem, Reason};

fn loading() -> App {
    let (app, effects) = App::new(PathBuf::from("d"), Preferences::default());
    assert_eq!(effects, vec![Effect::LoadIndex { refresh: false }]);
    app
}

fn failed(reason: Reason) -> Error {
    Error::Network {
        reason,
        url: "https://cdn.winget.microsoft.com/cache/source2.msix".into(),
        detail: "x".into(),
    }
}

fn placeholder(app: &App) -> (String, String, Option<ButtonView>) {
    match app.details_view() {
        DetailsView::Placeholder { title, detail, button, .. } => (title, detail, button),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_load_that_shows_no_progress_says_it_still_waits_and_may_be_tried_again() {
    let mut app = loading();
    app.set_time(STALL_MS - 1);
    assert_eq!(app.load_stalled(), None);
    assert!(placeholder(&app).2.is_none(), "no button while it goes on");
    // Progress counts as a sign of life.
    app.on_event(Event::IndexProgress(IndexProgress::Downloading { done: 1, total: Some(10) }));
    app.set_time(2 * STALL_MS - 2);
    assert_eq!(app.load_stalled(), None);
    app.set_time(2 * STALL_MS + 4_000);
    assert_eq!(app.load_stalled(), Some((STALL_MS + 4_001) / 1000));
    let (title, detail, button) = placeholder(&app);
    assert!(title.contains("Still waiting") && detail.contains("24 s"), "{title}: {detail}");
    let (list_title, _, _) = app.list_placeholder().unwrap();
    assert_eq!(list_title, title);
    let button = button.expect("Try again");
    assert_eq!(button.action, Action::RefreshIndex);
    // Trying again starts another load beside the stalled one.
    assert_eq!(app.action(&button.action), vec![Effect::LoadIndex { refresh: true }]);
    assert_eq!(app.load_stalled(), None);
    assert!(app.action(&Action::RefreshIndex).is_empty(), "not again while the new one goes on");
    // The stalled one fails late: the new one is still waited for.
    app.on_event(Event::IndexLoaded(Err(failed(Reason::TimedOut))));
    assert!(matches!(app.index_state(), IndexState::Loading(_)));
    // The new one fails too: now it is said why.
    app.on_event(Event::IndexLoaded(Err(failed(Reason::TimedOut))));
    match app.index_state() {
        IndexState::Failed(m) => assert_eq!(m.title, "The server did not answer"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn each_failure_of_the_network_is_shown_with_its_reason_and_a_retry() {
    for (reason, title) in [
        (Reason::NoName, "No answer from the name servers"),
        (Reason::Refused, "The server refused the connection"),
        (Reason::NoRoute, "No way to the internet"),
        (Reason::TimedOut, "The server did not answer"),
        (Reason::Certificate(CertProblem::NotValidYet), "The server's certificate was refused"),
    ] {
        let mut app = loading();
        app.on_event(Event::IndexLoaded(Err(failed(reason))));
        let (shown, detail, button) = placeholder(&app);
        assert_eq!(shown, title);
        assert!(detail.contains("cdn.winget.microsoft.com"), "{detail}");
        assert_eq!(button.map(|b| b.action), Some(Action::RefreshIndex), "{reason:?}");
        assert_eq!(app.list_placeholder().unwrap().0, title);
    }
}

#[test]
fn a_certificate_refused_for_its_dates_shows_the_clocks_date() {
    let m = format::friendly_error_at(&failed(Reason::Certificate(CertProblem::Expired)), 4_102_444_800);
    assert!(m.detail.contains("1 January 2100"), "{}", m.detail);
}
