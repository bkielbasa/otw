use super::*;
use crate::otw_repo::RepoStatus;
use crate::repos::{Repository, COMMUNITY, OTW};
use crate::ui::scale::Scale;

const LAN: &str = "http://192.168.1.3:8766";
const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

fn page() -> Repos {
    let mut list = Repositories::new();
    list.list[0] = Repository::otw_at(None, None, true);
    list.list.push(Repository {
        name: "Dev PC".into(),
        base: LAN.into(),
        key: repos::parse_key(KEY).unwrap(),
        enabled: true,
        kind: RepoKind::Added,
    });
    let status = |id: &str, state, text: &str| RepoStatus {
        id: id.into(),
        name: id.into(),
        builtin: id != LAN,
        state,
        text: text.into(),
        at: Some(1_798_108_920),
        programs: 0,
    };
    let mut r = Repos::new();
    r.loaded(
        list,
        None,
        vec![
            status(OTW, RepoState::Unpublished, repos::NOT_PUBLISHED),
            status(COMMUNITY, RepoState::Off, "Switched off"),
            status(LAN, RepoState::Failed, "Refused: the signature is not valid"),
        ],
    );
    r
}

#[test]
fn the_rows_say_what_each_repository_is_and_how_it_went() {
    let v = page().view();
    assert_eq!(v.rows.len(), 3);
    let (otw, community, lan) = (&v.rows[0], &v.rows[1], &v.rows[2]);
    assert_eq!((otw.name.as_str(), otw.last.as_str()), (repos::OTW_NAME, repos::NOT_PUBLISHED));
    assert!(otw.remove.is_none() && community.remove.is_none());
    assert_eq!(community.switch.label, "Switch on");
    assert_eq!(community.switch.action, Action::RepoSwitch(COMMUNITY.into(), true));
    assert!(community.note.as_deref().unwrap().contains("none of them was tried on OTW"));
    assert_eq!(community.address, crate::source::DEFAULT_SOURCE);
    assert_eq!(lan.address, LAN);
    assert!(lan.failed);
    assert_eq!(lan.last, "Last refreshed 24 Dec 2026, 10:42 UTC: Refused: the signature is not valid");
    assert!(lan.note.as_deref().unwrap().starts_with("Key fingerprint "));
    assert_eq!(lan.remove.as_ref().unwrap().action, Action::RepoRemove(LAN.into()));
    assert_eq!(v.buttons.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(), ["Refresh", "Add a repository..."]);
}

#[test]
fn tab_goes_through_the_page_in_order() {
    let mut r = page();
    let mut seen = Vec::new();
    for _ in 0..7 {
        r.focus_next(true);
        seen.push(r.focus.clone().unwrap());
    }
    assert_eq!(
        seen,
        [
            Action::RepoRefresh,
            Action::RepoSwitch(OTW.into(), false),
            Action::RepoSwitch(COMMUNITY.into(), true),
            Action::RepoSwitch(LAN.into(), false),
            Action::RepoRemove(LAN.into()),
            Action::RepoAddForm,
            Action::RepoRefresh,
        ]
    );
    r.focus_next(false);
    assert_eq!(r.focus, Some(Action::RepoAddForm), "Shift+Tab goes back round");
    // The form open: its fields, Get key, Add, Cancel.
    r.action(&Action::RepoAddForm);
    assert_eq!(r.focus, Some(Action::RepoField(Field::Name)));
    let order = r.focusables();
    assert_eq!(
        order[order.len() - 6..],
        [
            Action::RepoField(Field::Name),
            Action::RepoField(Field::Address),
            Action::RepoField(Field::Key),
            Action::RepoGetKey,
            Action::RepoAdd,
            Action::RepoCancel,
        ]
    );
    // Escape closes the form, then (nothing left) leaves the page.
    assert!(r.escape());
    assert!(r.form.is_none());
    assert!(!r.escape());
}

#[test]
fn adding_with_get_key_shows_the_fingerprint_and_asks_first() {
    let mut r = page();
    r.action(&Action::RepoAddForm);
    let form = r.view().form.unwrap();
    assert_eq!(form.fields[1].text, "http://", "the address starts typed");
    assert!(form.fields[0].focused);
    // Typing goes to the field with the keyboard.
    r.action(&Action::RepoField(Field::Address));
    assert!(r.type_text("10.0.2.2:8766"));
    assert_eq!(r.action(&Action::RepoGetKey), [Effect::GetRepoKey { base: "http://10.0.2.2:8766".into() }]);
    assert!(r.busy());
    let key = repos::parse_key(KEY).unwrap();
    r.key_fetched("http://10.0.2.2:8766", Ok(Info { name: "Test apps".into(), key }));
    let form = r.view().form.unwrap();
    assert_eq!(form.fields[0].text, "Test apps", "the name it gave, as none was typed");
    assert_eq!(form.fields[2].text, KEY);
    let fp = repos::fingerprint(&key);
    assert_eq!(form.fingerprint.as_ref().unwrap().join(" "), fp);
    assert!(form.said.unwrap().contains("Compare the fingerprint"));
    // Add asks to be sure, with the name, the address and the whole
    // fingerprint; nothing is changed yet.
    assert!(r.action(&Action::RepoAdd).is_empty());
    let c = r.view().confirm.unwrap();
    assert!(c.text.contains("\"Test apps\"") && c.text.contains("http://10.0.2.2:8766") && c.text.contains(&fp), "{}", c.text);
    assert!(c.text.contains("administrator"));
    assert_eq!(c.fingerprint.unwrap().join(" "), fp);
    assert_eq!(r.focusables(), [Action::RepoConfirm, Action::RepoCancel]);
    let fx = r.action(&Action::RepoConfirm);
    assert_eq!(
        fx,
        [Effect::ChangeRepos(Change::Add { name: "Test apps".into(), base: "http://10.0.2.2:8766".into(), key })]
    );
    assert!(r.busy());
    assert_eq!(r.changed(Ok(())), [Effect::LoadIndex { refresh: true }]);
    assert!(r.form.is_none() && !r.busy());
}

#[test]
fn what_is_wrong_in_the_form_is_said_and_nothing_is_asked() {
    let mut r = page();
    r.action(&Action::RepoAddForm);
    assert!(r.action(&Action::RepoAdd).is_empty());
    assert!(r.view().form.unwrap().error.unwrap().contains("computer name"));
    r.action(&Action::RepoField(Field::Address));
    r.type_text("dev");
    r.action(&Action::RepoAdd);
    assert!(r.view().form.unwrap().error.unwrap().contains("key"));
    r.action(&Action::RepoField(Field::Key));
    r.type_text("0011");
    r.action(&Action::RepoAdd);
    assert!(r.view().form.unwrap().error.unwrap().contains("64 hex digits"));
    assert!(r.confirm.is_none());
    // A typed key shows its fingerprint too.
    r.form.as_mut().unwrap().key.set(KEY);
    assert!(r.view().form.unwrap().fingerprint.is_some());
    // An answer for an address no longer typed is dropped.
    r.key_fetched("http://other.test", Err("x".into()));
    assert!(r.form.as_ref().unwrap().got.is_none());
    // Get key that failed says why.
    r.action(&Action::RepoGetKey);
    r.key_fetched("http://dev", Err("http://dev/otw-apps.json: not found (404)".into()));
    assert!(r.view().form.unwrap().said.unwrap().contains("Could not get the key: http://dev/otw-apps.json"));
}

#[test]
fn switching_and_removing_ask_first_and_a_refusal_is_said() {
    let mut r = page();
    assert!(r.action(&Action::RepoSwitch(COMMUNITY.into(), true)).is_empty());
    let c = r.view().confirm.unwrap();
    assert_eq!(c.title, "Switch this repository on?");
    assert!(c.text.contains(repos::COMMUNITY_NAME));
    // Cancel: nothing happens.
    r.action(&Action::RepoCancel);
    assert!(r.confirm.is_none());
    r.action(&Action::RepoRemove(LAN.into()));
    assert_eq!(r.action(&Action::RepoConfirm), [Effect::ChangeRepos(Change::Remove(LAN.into()))]);
    // While it is being made, nothing else is asked.
    assert!(r.view().rows.iter().all(|row| !row.switch.enabled));
    assert!(r.action(&Action::RepoSwitch(OTW.into(), false)).is_empty() && r.confirm.is_none());
    assert!(r.changed(Err("the administrator's permission was not given.".into())).is_empty());
    assert_eq!(r.message, Some((Kind::Error, "Not changed: the administrator's permission was not given.".into())));
    assert_eq!(r.action(&Action::RepoRefresh), [Effect::LoadIndex { refresh: true }]);
}

#[test]
fn dates_and_fingerprints_read_well() {
    assert_eq!(utc_text(0), "1 Jan 1970, 00:00 UTC");
    assert_eq!(utc_text(951_782_400), "29 Feb 2000, 00:00 UTC");
    assert_eq!(utc_text(1_798_108_920), "24 Dec 2026, 10:42 UTC");
    let fp = repos::fingerprint(&[0; 32]);
    let [a, b] = fingerprint_lines(&fp);
    assert_eq!((a.split(' ').count(), b.split(' ').count()), (8, 8));
    assert_eq!(format!("{a} {b}"), fp);
}

/// The form's fields lie one under another inside the page at 100 % and
/// 125 %: scaled, they still do not touch, and a point in one comes back
/// in it.
#[test]
fn the_form_lays_out_at_100_and_125_percent() {
    for dpi in [96, 120] {
        let s = Scale::new(dpi);
        let l = crate::ui::layout::compute(s.logical(s.px(crate::ui::layout::MIN_WIDTH)), 600);
        let c = l.page_content;
        let rects = form_rects(c.left + 24, 200, c.width() - 48, 18);
        assert_eq!(rects.iter().map(|(f, _)| *f).collect::<Vec<_>>(), Field::ALL);
        for pair in rects.windows(2) {
            let (a, b) = (s.rect(pair[0].1), s.rect(pair[1].1));
            assert!(a.bottom < b.top, "{dpi}: {a:?} {b:?}");
        }
        for (_, r) in &rects {
            assert!(r.right <= c.right && r.left >= c.left, "{dpi}: {r:?} in {c:?}");
            let on_screen = s.rect(*r);
            let (x, y) = (on_screen.left + 2, on_screen.top + 2);
            assert!(r.contains(s.point(x), s.point(y)), "{dpi}");
        }
        // The key's box takes the 64 digits' row: the widest.
        assert!(rects[2].1.width() >= rects[1].1.width() && rects[1].1.width() >= rects[0].1.width());
    }
}

/// The page switch has room for the four pages at the least window, at
/// 100 % and 125 %, and the search box beside it.
#[test]
fn four_pages_fit_in_the_switch() {
    use crate::ui::layout::{compute, tab_cell, MIN_WIDTH, PAGES};
    for dpi in [96, 120] {
        let s = Scale::new(dpi);
        let l = compute(MIN_WIDTH, 600);
        let cells: Vec<Rect> = (0..PAGES.len()).map(|i| s.rect(tab_cell(l.tabs, i))).collect();
        assert_eq!(cells[0].left, s.px(l.tabs.left));
        assert_eq!(cells[3].right, s.px(l.tabs.right));
        for pair in cells.windows(2) {
            assert_eq!(pair[0].right, pair[1].left, "{dpi}: the cells touch");
        }
        // "Repositories" in the button font (15 px, about 7.5 px a letter).
        // "Repositories" in the bold button font (about 8.5 px a letter at
        // 100 %, measured on OTW's screen) and the selected cell's inset.
        assert!(tab_cell(l.tabs, 3).width() - 16 >= 12 * 9, "{dpi}: {:?}", tab_cell(l.tabs, 3));
        assert!(tab_cell(l.tabs, 0).width() >= 96, "{dpi}");
        assert!(l.search.width() > 200, "{dpi}: {:?}", l.search);
    }
}
