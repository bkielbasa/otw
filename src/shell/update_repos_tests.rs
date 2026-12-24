//! The repositories' part of the Updates page (#1769).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::shell::updates::{view, Page};
use crate::win32::gfx::Rect;

const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const LAN: &str = "http://192.168.1.3:8765/releases";

fn key() -> [u8; 32] {
    repos::parse_key(KEY).unwrap()
}

fn typed(form: &mut AddForm, field: usize, text: &str) {
    form.fields[field] = Edit::new(text, false);
}

/// The page with the releases and one added repository.
fn page() -> Page {
    let mut updates = Updates::new();
    updates.repos.apply(&Change::Add { name: "Dev PC".into(), base: LAN.into(), key: key() }).unwrap();
    Page::new(Rect::new(200, 100, 840, 700), view(&updates, true, true))
}

fn tab(page: &mut Page, back: bool) -> Option<Focus> {
    page.key(Key::Tab, Mods { shift: back, ..Mods::default() });
    page.focus
}

#[test]
fn tab_goes_through_the_page_in_order_and_round() {
    let mut page = page();
    assert_eq!(page.order(), [Focus::Check, Focus::AppRepos, Focus::Switch(0), Focus::Switch(1), Focus::Remove(1), Focus::Add]);
    let forward: Vec<Option<Focus>> = (0..7).map(|_| tab(&mut page, false)).collect();
    assert_eq!(forward, [Some(Focus::Check), Some(Focus::AppRepos), Some(Focus::Switch(0)), Some(Focus::Switch(1)), Some(Focus::Remove(1)), Some(Focus::Add), Some(Focus::Check)]);
    assert_eq!(tab(&mut page, true), Some(Focus::Add));
    // From nothing, Shift+Tab: the last.
    page.focus = None;
    assert_eq!(tab(&mut page, true), Some(Focus::Add));
    // The main button, when there is one, after Check now; the form's
    // fields and buttons instead of Add.
    let rows = &page.view.repos;
    assert_eq!(order(false, true, rows, true), [
        Focus::Main,
        Focus::AppRepos,
        Focus::Switch(0),
        Focus::Switch(1),
        Focus::Remove(1),
        Focus::Field(NAME),
        Focus::Field(ADDRESS),
        Focus::Field(KEY_FIELD),
        Focus::GetKey,
        Focus::Confirm,
        Focus::Cancel
    ]);
    assert_eq!(step(&[], None, false), None);
}

#[test]
fn enter_and_space_press_what_has_the_keyboard() {
    let mut page = page();
    page.focus = Some(Focus::Switch(0));
    assert_eq!(page.key(Key::Char(' '), Mods::default()), Outcome::Change(Change::Switch(repos::BUILTIN.into(), false)));
    page.focus = Some(Focus::Switch(1));
    assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Change(Change::Switch(LAN.into(), false)));
    page.focus = Some(Focus::Remove(1));
    assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Change(Change::Remove(LAN.into())));
    page.focus = Some(Focus::Check);
    assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Act(Action::CheckNow));
    // Add opens the form, the name field has the keyboard; Escape closes it.
    page.focus = Some(Focus::Add);
    assert_eq!(page.key(Key::Enter, Mods::default()), Outcome::Redraw);
    assert!(page.form.is_some() && page.focus == Some(Focus::Field(NAME)));
    assert!(page.text_box().is_some());
    page.key(Key::Char('D'), Mods::default());
    assert_eq!(page.form.as_ref().unwrap().fields[NAME].text, "D");
    assert_eq!(page.key(Key::Escape, Mods::default()), Outcome::Redraw);
    assert!(page.form.is_none() && page.focus == Some(Focus::Add));
    // Without the form, Escape is the window's (it closes Settings).
    assert_eq!(page.key(Key::Escape, Mods::default()), Outcome::Nothing);
}

#[test]
fn every_part_of_the_page_is_where_it_is_drawn() {
    let mut page = page();
    page.focus = Some(Focus::Add);
    page.key(Key::Enter, Mods::default());
    let center = |r: Rect| (r.left + r.width() / 2, r.top + r.height() / 2);
    for focus in page.order() {
        let (x, y) = center(page.focus_rect(focus));
        assert_eq!(page.hit(x, y), Some(focus), "{focus:?}");
    }
    // Nothing overlaps: each is hit at its own centre only.
    let rects: Vec<Rect> = page.order().iter().map(|&f| page.focus_rect(f)).collect();
    for (i, a) in rects.iter().enumerate() {
        for b in &rects[i + 1..] {
            assert!(a.intersect(b).is_empty(), "{a:?} {b:?}");
        }
    }
    // A click on Cancel closes the form.
    let (x, y) = center(page.cancel_rect());
    assert_eq!(page.click(x, y), Outcome::Redraw);
    assert!(page.form.is_none());
}

#[test]
fn the_add_form_shows_the_key_s_fingerprint_to_compare() {
    let mut form = AddForm::new();
    assert!(form.note().unwrap().0.contains("64 hex digits"));
    typed(&mut form, KEY_FIELD, KEY);
    assert_eq!(form.note(), Some((String::from("Key fingerprint: 0011 2233 4455 6677"), false)));
    typed(&mut form, KEY_FIELD, &KEY[..10]);
    assert_eq!(form.note(), Some((String::from("A key is 64 hex digits; this has 10."), true)));
}

const KEY_FIELD: usize = super::KEY;

#[test]
fn get_key_fills_the_key_from_the_repository_and_shows_its_fingerprint() {
    let mut form = AddForm::new();
    // The address first.
    assert_eq!(form.get_key(), Outcome::Redraw);
    assert!(form.note().unwrap().1, "an error: only \"http://\" is typed");
    typed(&mut form, ADDRESS, &format!("{LAN}/"));
    assert_eq!(form.get_key(), Outcome::Probe(LAN.into()));
    assert_eq!(form.note().unwrap().0, "Asking the repository for its key...");
    form.probed(LAN, Ok(Info { name: "Dev PC".into(), key: key() }));
    assert_eq!(form.fields[KEY_FIELD].text, KEY);
    assert_eq!(form.fields[NAME].text, "Dev PC");
    assert_eq!(form.note().unwrap().0, "It says it is \"Dev PC\", key fingerprint 0011 2233 4455 6677. Compare it with what its publisher printed, then Add.");
    // Nothing is added by itself: Add makes the change to agree to.
    assert_eq!(form.confirm(), Outcome::Change(Change::Add { name: "Dev PC".into(), base: LAN.into(), key: key() }));
    // A name typed is kept; an answer for another address is ignored.
    let mut form = AddForm::new();
    typed(&mut form, NAME, "Mine");
    typed(&mut form, ADDRESS, LAN);
    form.get_key();
    form.probed("http://elsewhere/releases", Ok(Info { name: "Other".into(), key: key() }));
    assert!(form.fields[KEY_FIELD].text.is_empty());
    form.get_key();
    form.probed(LAN, Ok(Info { name: "Dev PC".into(), key: key() }));
    assert_eq!(form.fields[NAME].text, "Mine");
    // No answer: why.
    form.probed(LAN, Err("network error: unreachable".into()));
    assert_eq!(form.note(), Some((String::from("Could not get the key: network error: unreachable."), true)));
}

#[test]
fn add_needs_a_name_an_address_and_a_key() {
    let mut form = AddForm::new();
    assert_eq!(form.confirm(), Outcome::Redraw);
    assert!(form.error.as_deref().unwrap().contains("needs a name"));
    typed(&mut form, NAME, "Dev PC");
    typed(&mut form, ADDRESS, "192.168.1.3:8765");
    form.confirm();
    assert!(form.error.as_deref().unwrap().contains("http://"));
    typed(&mut form, ADDRESS, LAN);
    form.confirm();
    assert!(form.error.as_deref().unwrap().contains("64 hex digits"));
    typed(&mut form, KEY_FIELD, &KEY.to_ascii_uppercase());
    assert_eq!(form.confirm(), Outcome::Change(Change::Add { name: "Dev PC".into(), base: LAN.into(), key: key() }));
    // Editing a field forgets the error.
    form.error = Some("x".into());
    assert!(form.edit(NAME, Key::Char('!'), Mods::default()));
    assert_eq!(form.error, None);
}

#[test]
fn the_administrator_is_told_what_changes() {
    let mut list = Repositories::new();
    list.apply(&Change::Add { name: "Dev PC".into(), base: LAN.into(), key: key() }).unwrap();
    assert_eq!(describe(&Change::Switch(repos::BUILTIN.into(), false), &list), "Switches the update repository OTW releases off");
    assert_eq!(describe(&Change::Remove(LAN.into()), &list), "Removes the update repository Dev PC");
    assert_eq!(describe(&Change::Add { name: "Mac".into(), base: "http://mac/r".into(), key: key() }, &list), "Adds the update repository Mac, key 0011 2233 4455 6677 (http://mac/r)");
}

#[test]
fn each_repository_s_row_says_how_its_last_look_went() {
    let mut updates = Updates::new();
    updates.repos.apply(&Change::Add { name: "Dev PC".into(), base: LAN.into(), key: key() }).unwrap();
    updates.looked.push(Looked { id: LAN.into(), at: 0, result: "Could not be reached: timed out".into(), failed: true });
    let rows = rows(&updates);
    assert_eq!(rows[0].last, "Not checked yet");
    assert!(rows[0].builtin && rows[0].enabled && !rows[0].failed);
    assert_eq!(rows[1].last, "Last checked Thu 1 Jan 1970, 00:00 UTC: Could not be reached: timed out");
    assert!(rows[1].failed && !rows[1].builtin);
    assert_eq!((rows[1].name.as_str(), rows[1].address.as_str()), ("Dev PC", LAN));
}
