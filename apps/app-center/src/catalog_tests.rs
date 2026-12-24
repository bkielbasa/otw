use super::*;
use crate::otw_repo::tests::{index_json, program_json, publish, repo};
use crate::repos::{Change, Repository, COMMUNITY, OTW};
use crate::source::tests::{fake_source, temp_dir};

const A: &str = "http://192.168.1.3:8766";
const B: &str = "https://apps.example.test/b";

/// The built-in list as a build with no catalogue address starts it: OTW's
/// catalogue not published (the published default would be fetched).
fn unpublished() -> Repositories {
    let mut repos = Repositories::new();
    repos.list[0] = Repository::otw_at(None, None, true);
    repos
}

/// The community catalogue switched on, and two added repositories: A
/// has Hello and 7zip.7zip (the community's id too), B has Hello.
fn three(cache: &std::path::Path) -> (Source<crate::source::tests::FakeFetch>, Repositories) {
    let mut src = fake_source(cache);
    publish(&mut src.fetch, A, 1, &index_json(1, &[program_json("OtwTestApp", "1.0", b"a"), program_json("7zip.7zip", "99", b"z")]));
    publish(&mut src.fetch, B, 2, &index_json(1, &[program_json("OtwTestApp", "2.0", b"b")]));
    let mut repos = unpublished();
    repos.apply(&Change::Switch(COMMUNITY.into(), true)).unwrap();
    repos.list.push(repo("Dev PC", A, 1));
    repos.list.push(repo("Mac", B, 2));
    (src, repos)
}

#[test]
fn search_goes_across_every_repository_switched_on_labelled() {
    let cache = temp_dir("catalog-merged");
    let (src, repos) = three(&cache);
    let c = load(&src, &repos, false, 10, &mut |_| {}).unwrap();
    let hits = crate::search::search(&c.index, "otwtestapp");
    let labels: Vec<(&str, &str, &str)> = hits
        .iter()
        .map(|h| (h.package.id.as_str(), h.package.latest_version.as_str(), h.package.repo_name()))
        .collect();
    assert_eq!(labels, [("OtwTestApp", "1.0", "Dev PC"), ("OtwTestApp", "2.0", "Mac")]);
    // The same id in the community catalogue and in A: both, labelled.
    let both = c.index.all_of("7zip.7zip");
    assert_eq!(both.len(), 2);
    assert_eq!(both[0].repo_name(), crate::repos::COMMUNITY_NAME);
    assert_eq!(both[1].repo_name(), "Dev PC");
    assert_ne!(both[0].key(), both[1].key());
    assert_eq!(c.index.by_key(&both[1].key()).unwrap().latest_version, "99");
    assert_eq!(c.index.get_in("otwtestapp", Some(B)).unwrap().latest_version, "2.0");
    assert!(c.index.get_in("otwtestapp", None).is_none());
    let states: Vec<RepoState> = c.statuses.iter().map(|s| s.state).collect();
    assert_eq!(states, [RepoState::Unpublished, RepoState::Ok, RepoState::Ok, RepoState::Ok]);
    assert_eq!(Catalog::note(&c.statuses), None);
    assert_eq!(empty_text(&c.statuses), None);
    std::fs::remove_dir_all(cache).unwrap();
}

#[test]
fn one_repository_down_costs_only_its_own_programs() {
    let cache = temp_dir("catalog-down");
    let (mut src, repos) = three(&cache);
    src.fetch.files.remove(&format!("{B}/index.json"));
    // A signed with the wrong key.
    publish(&mut src.fetch, A, 9, &index_json(2, &[program_json("OtwTestApp", "1.0", b"a")]));
    let c = load(&src, &repos, false, 10, &mut |_| {}).unwrap();
    assert!(c.index.get_in("7zip.7zip", None).is_some(), "the community catalogue is used");
    assert!(c.index.packages.iter().all(|p| p.repo.is_none()));
    assert_eq!(c.statuses[2].state, RepoState::Failed);
    assert!(c.statuses[2].text.contains("signature is not valid"));
    assert!(c.statuses[3].text.starts_with("Could not be reached"));
    let note = Catalog::note(&c.statuses).unwrap();
    assert!(note.contains("Dev PC, Mac") && note.contains("Repositories"), "{note}");
    // The community catalogue down: the added ones still are used.
    let (mut src, repos) = three(&cache);
    src.fetch.files.remove(&format!("{}/source2.msix", crate::source::tests::BASE));
    let _ = std::fs::remove_file(cache.join("index.db"));
    let c = load(&src, &repos, true, 10, &mut |_| {}).unwrap();
    assert_eq!(c.index.packages.len(), 3);
    assert_eq!(c.statuses[1].state, RepoState::Failed);
    std::fs::remove_dir_all(cache).unwrap();
}

#[test]
fn a_repository_switched_off_is_not_asked() {
    let cache = temp_dir("catalog-off");
    let (src, mut repos) = three(&cache);
    repos.apply(&Change::Switch(A.into(), false)).unwrap();
    repos.apply(&Change::Switch(COMMUNITY.into(), false)).unwrap();
    let c = load(&src, &repos, false, 10, &mut |_| {}).unwrap();
    assert_eq!(c.index.packages.len(), 1);
    assert_eq!(c.index.packages[0].repo_name(), "Mac");
    let asked = src.fetch.requests.borrow().clone();
    assert!(asked.iter().all(|u| u.starts_with(B)), "{asked:?}");
    assert_eq!((c.statuses[1].state, c.statuses[2].state), (RepoState::Off, RepoState::Off));
    std::fs::remove_dir_all(cache).unwrap();
}

#[test]
fn without_an_address_only_otw_s_catalogue_is_on_and_it_is_not_published_yet() {
    let cache = temp_dir("catalog-default");
    let src = fake_source(&cache);
    let c = load(&src, &unpublished(), false, 10, &mut |_| {}).unwrap();
    assert!(c.index.packages.is_empty());
    assert!(src.fetch.requests.borrow().is_empty(), "nothing is fetched");
    assert_eq!(c.statuses.len(), 2);
    assert_eq!((c.statuses[0].id.as_str(), c.statuses[0].state), (OTW, RepoState::Unpublished));
    assert_eq!(c.statuses[0].text, crate::repos::NOT_PUBLISHED);
    assert_eq!((c.statuses[1].id.as_str(), c.statuses[1].state), (COMMUNITY, RepoState::Off));
    // No error and no note: nothing failed.
    assert_eq!(Catalog::note(&c.statuses), None);
    let (title, text) = empty_text(&c.statuses).unwrap();
    assert_eq!(title, "No apps to show yet");
    assert!(text.contains("not published yet") && text.contains("switch on the Community catalogue") && text.contains("add a repository"), "{text}");
    // Switched off too: it says so.
    let mut off = unpublished();
    off.apply(&Change::Switch(OTW.into(), false)).unwrap();
    let c = load(&src, &off, false, 10, &mut |_| {}).unwrap();
    assert!(empty_text(&c.statuses).unwrap().1.contains("switched off"));
    // Published (a later release): fetched and verified like any other.
    let mut published = unpublished();
    published.list[0] = Repository {
        key: crate::otw_repo::tests::public(5),
        ..Repository::otw_at(Some(A), Some(&crate::repos::key_hex(&crate::otw_repo::tests::public(5))), true)
    };
    let mut src = fake_source(&cache);
    publish(&mut src.fetch, A, 5, &index_json(1, &[program_json("OtwTestApp", "1.0", b"a")]));
    let c = load(&src, &published, false, 10, &mut |_| {}).unwrap();
    assert_eq!(c.index.packages[0].repo_name(), crate::repos::OTW_NAME);
    assert_eq!(c.index.packages[0].repo_id(), Some(OTW));
    std::fs::remove_dir_all(cache).unwrap();
}
