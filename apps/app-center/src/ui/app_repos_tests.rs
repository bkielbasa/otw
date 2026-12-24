use super::*;
use crate::otw_repo::tests::{index_json, program_json, repo};
use crate::otw_repo::{parse_index, RepoState, RepoStatus};
use crate::repos::{Repositories, COMMUNITY, NOT_PUBLISHED, OTW};

const A: &str = "http://192.168.1.3:8766";
const B: &str = "https://apps.example.test/b";

fn status(id: &str, state: RepoState, programs: usize) -> RepoStatus {
    RepoStatus {
        id: id.into(),
        name: id.into(),
        builtin: !id.contains("://"),
        state,
        text: match state {
            RepoState::Unpublished => NOT_PUBLISHED.into(),
            RepoState::Failed => "Could not be reached: refused".into(),
            _ => "ok".into(),
        },
        at: Some(1),
        programs,
    }
}

/// The window loaded with what `statuses` say and `packages`.
fn loaded(packages: Vec<Package>, statuses: Vec<RepoStatus>) -> App {
    let (mut app, _) = App::new(PathBuf::from("d"), Preferences::default());
    app.on_event(Event::Repositories {
        list: {
            let mut list = Repositories::new();
            list.list[0] = crate::repos::Repository::otw_at(None, None, true);
            list
        },
        damaged: None,
        statuses,
    });
    app.on_event(Event::IndexLoaded(Ok((Index { packages }, IndexOrigin::Downloaded))));
    app
}

fn two_repos() -> Vec<Package> {
    let a = parse_index(index_json(1, &[program_json("OtwTestApp", "1.0", b"a")]).as_bytes(), A).unwrap();
    let b = parse_index(index_json(1, &[program_json("OtwTestApp", "2.0", b"b")]).as_bytes(), B).unwrap();
    let mut out = a.packages(&repo("Dev PC", A, 1));
    out.extend(b.packages(&repo("Mac", B, 2)));
    out
}

#[test]
fn with_nothing_to_list_the_start_page_says_what_to_do() {
    let app = loaded(Vec::new(), vec![status(OTW, RepoState::Unpublished, 0), status(COMMUNITY, RepoState::Off, 0)]);
    let (title, detail, _) = app.list_placeholder().unwrap();
    assert_eq!(title, "No apps to show yet");
    assert!(detail.contains("not published yet") && detail.contains("Community catalogue") && detail.contains("add a repository"), "{detail}");
    match app.details_view() {
        DetailsView::Placeholder { title, button, .. } => {
            assert_eq!(title, "No apps to show yet");
            assert_eq!(button.unwrap().action, Action::ShowPage(Page::Repositories));
        }
        other => panic!("{other:?}"),
    }
    // No error and no note: OTW's catalogue is simply not there yet.
    assert_ne!(app.status_line().kind, Kind::Error);
    assert_ne!(app.status_line().kind, Kind::Warning);
}

#[test]
fn results_say_their_repository_and_the_same_id_twice_is_listed_twice() {
    let mut app = loaded(two_repos(), vec![status(A, RepoState::Ok, 1), status(B, RepoState::Ok, 1)]);
    // No featured winget app: the repositories' programs are listed.
    assert_eq!(app.row_count(), 2);
    let rows: Vec<(String, String)> = (0..2).map(|i| app.row(i).unwrap()).map(|r| (r.version, r.repo)).collect();
    assert_eq!(rows, [("1.0".to_string(), "Dev PC".to_string()), ("2.0".into(), "Mac".into())]);
    // Their details are kept apart (one key each).
    app.select_row(1);
    let fx = app.timer(Timer::Details);
    let Effect::FetchDetails { package } = &fx[0] else { panic!("{fx:?}") };
    assert_eq!(package.repo_name(), "Mac");
    let details = crate::details::Details::new(*package.manifest.clone().unwrap(), &[], &Preferences::default());
    app.on_event(Event::DetailsLoaded { id: package.key(), result: Ok(details) });
    let DetailsView::Package(v) = app.details_view() else { panic!() };
    assert!(v.facts.iter().any(|f| f.label == "Repository" && f.value == "Mac"), "{:?}", v.facts);
    assert_eq!(v.buttons[0].label, "Install");
    // Install (Ctrl+Enter, the first button): the effect, then how it went.
    let fx = app.press_first_button();
    let Effect::Install { package } = &fx[0] else { panic!("{fx:?}") };
    assert_eq!(package.key(), format!("OtwTestApp@{B}"));
    assert!(app.busy());
    app.on_event(Event::InstallStep { key: package.key(), text: "Downloading...".into() });
    assert_eq!(app.status_line().text, "Downloading...");
    assert!(app.action(&Action::Install).is_empty(), "not twice at once");
    app.on_event(Event::InstallFinished { key: package.key(), result: Ok("OtwTestApp app 2.0 is installed, from Mac.".into()) });
    let DetailsView::Package(v) = app.details_view() else { panic!() };
    assert_eq!(v.notice.unwrap().title, "Installed");
    // The other one's details were never asked for.
    app.select_row(0);
    let DetailsView::Package(v) = app.details_view() else { panic!() };
    assert!(v.loading);
}

#[test]
fn a_repository_that_failed_is_a_quiet_note_and_the_page_is_one_tab_away() {
    let mut app = loaded(two_repos(), vec![status(A, RepoState::Ok, 1), status(B, RepoState::Failed, 0)]);
    let s = app.status_line();
    assert_eq!(s.kind, Kind::Warning);
    assert!(s.text.contains(B) && s.text.contains("Repositories"), "{}", s.text);
    // Ctrl+Tab from Installed, or the tab: the Repositories page.
    app.show_page(Page::Installed);
    app.next_page();
    assert_eq!(app.page(), Page::Repositories);
    app.next_page();
    assert_eq!(app.page(), Page::Discover);
    app.show_page(Page::Repositories);
    // Enter with nothing focused focuses the first control; then presses it.
    assert!(app.activate_focus().is_empty());
    assert_eq!(app.repos.focus, Some(Action::RepoRefresh));
    assert_eq!(app.activate_focus(), [Effect::LoadIndex { refresh: true }]);
    // A change made: the index is loaded again (once).
    app.on_event(Event::IndexLoaded(Ok((Index::default(), IndexOrigin::Downloaded))));
    assert_eq!(app.on_event(Event::ReposChanged(Ok(()))), [Effect::LoadIndex { refresh: true }]);
}

#[test]
fn otw_s_catalogue_says_where_each_program_was_checked_in_results_and_details() {
    use crate::otw_repo::tests::CATALOGUE_INDEX;
    let otw = crate::repos::Repository::otw_at(Some(B), Some(&crate::repos::key_hex(&crate::otw_repo::tests::public(4))), true);
    let packages = parse_index(CATALOGUE_INDEX.as_bytes(), B).unwrap().packages(&otw);
    let mut app = loaded(packages, vec![status(OTW, RepoState::Ok, 3)]);
    let rows: Vec<(String, String)> = (0..app.row_count()).map(|i| app.row(i).unwrap()).map(|r| (r.id.clone(), r.subtitle())).collect();
    assert_eq!(
        rows,
        [
            ("Example.Setup".to_string(), "Example · OTW catalogue · not tested on OTW".to_string()),
            ("Example.Tool".into(), "Example · OTW catalogue · checked on OTW 0.5".into()),
            ("Example.Viewer".into(), "Example · OTW catalogue · checked on OTW 0.5".into()),
        ]
    );
    let facts = |app: &mut App, row: usize| {
        app.select_row(row);
        let fx = app.timer(Timer::Details);
        let Effect::FetchDetails { package } = &fx[0] else { panic!("{fx:?}") };
        let details = crate::details::Details::new(*package.manifest.clone().unwrap(), &[], &Preferences::default());
        app.on_event(Event::DetailsLoaded { id: package.key(), result: Ok(details) });
        let DetailsView::Package(v) = app.details_view() else { panic!() };
        v.facts.into_iter().map(|f| (f.label, f.value)).filter(|(l, _)| ["On OTW", "Checked on", "Notes"].contains(&l.as_str())).collect::<Vec<_>>()
    };
    let pair = |l: &str, v: &str| (l.to_string(), v.to_string());
    assert_eq!(facts(&mut app, 1), [pair("On OTW", "Works"), pair("Checked on", "OTW 0.5")]);
    assert_eq!(
        facts(&mut app, 2),
        [pair("On OTW", "Works, with notes"), pair("Checked on", "OTW 0.5"), pair("Notes", "Its settings window is slow to open.")]
    );
    assert_eq!(facts(&mut app, 0), [pair("On OTW", "Listed, not tested on OTW")]);
}

#[test]
fn a_result_without_a_check_reads_as_before() {
    let app = loaded(two_repos(), vec![status(A, RepoState::Ok, 1), status(B, RepoState::Ok, 1)]);
    let r = app.row(0).unwrap();
    assert_eq!((r.checked.as_deref(), r.subtitle().as_str()), (None, "Tester · Dev PC"));
    let mut no_publisher = r.clone();
    no_publisher.publisher.clear();
    assert_eq!(no_publisher.subtitle(), "1.0 · Dev PC");
}
