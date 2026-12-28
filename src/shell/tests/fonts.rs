//! The Fonts page of Settings and the font preview (#2445), on a test's
//! own drive and registry, with fonts made in test code.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::shell::fonts_page::{self, Id, Outcome, View};
use crate::win32::fonts::installed::{self, testing, State};

fn page(f: &Fixture) -> &fonts_page::Page {
    f.shell.settings().expect("Settings is open").fonts.as_ref().expect("the Fonts page")
}

/// The frame with the Settings window (it has the keyboard) in it.
fn paint_page(f: &Fixture) -> Surface {
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Foreground, &[]);
    surface
}

fn part(f: &Fixture, id: Id) -> panel::Item<Id> {
    page(f).items().into_iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no {id:?}"))
}

fn press_part(f: &mut Fixture, id: Id) {
    let rect = part(f, id).rect;
    click(&mut f.shell, center(rect));
}

/// A font file made here, on the test's drive.
fn font_file(f: &Fixture, path: &str, family: &str, style: &str, postscript: bool) {
    let at = disk(f, path);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, testing::font(family, style, postscript, &[])).unwrap();
}

/// Every part in sight is inside the page.
fn laid_out_inside(f: &Fixture) {
    let page = page(f);
    for item in page.items() {
        assert!(page.rect.contains(item.rect.left, item.rect.top) && item.rect.right <= page.rect.right && item.rect.bottom <= page.rect.bottom, "{:?}: {item:?}", page.view);
    }
}

fn open_fonts(f: &mut Fixture) {
    f.shell.open_settings(settings::Section::Fonts);
    assert_eq!(f.shell.settings().unwrap().section, settings::Section::Fonts);
}

fn find(f: &mut Fixture, text: &str) {
    press_part(f, Id::Search);
    type_text(&mut f.shell, text);
}

#[test]
fn the_fonts_page_lists_the_families_and_where_they_are_from_and_finds_them_by_name() {
    let mut f = fixture("fonts-list");
    open_fonts(&mut f);
    let p = page(&f);
    assert_eq!(p.view, View::List);
    let carlito = p.families.iter().find(|x| x.family == "Carlito").expect("OTW's own fonts are listed");
    assert_eq!((carlito.state, carlito.state.label(), carlito.faces.len()), (State::BuiltIn, "Built in", 4));
    assert!(!p.families.iter().any(|x| x.family == "Arial" || x.family == "Segoe UI"), "not the Windows names they stand in for");
    let names: Vec<String> = p.families.iter().map(|x| x.family.to_lowercase()).collect();
    assert!(names.windows(2).all(|w| w[0] <= w[1]), "by name");
    // The list: as many rows as fit, each a family and where it is from.
    let rows: Vec<_> = p.items().into_iter().filter(|i| matches!(i.id, Id::Row(_))).collect();
    assert!(rows.len() == p.visible_rows() && rows.len() < p.families.len() && rows.len() >= 4);
    assert_eq!(panel::describe(&rows[0]), format!("{}, button, Built in", p.families[0].family));
    laid_out_inside(&f);
    // The wheel goes through them, to the last and no further.
    let shown = p.visible_rows();
    let page_mut = |f: &mut Fixture, lines: i32| f.shell.settings.as_mut().unwrap().fonts.as_mut().unwrap().wheel(lines);
    page_mut(&mut f, -10_000);
    assert_eq!(page(&f).first, page(&f).families.len() - shown);
    laid_out_inside(&f);
    page_mut(&mut f, 10_000);
    assert_eq!(page(&f).first, 0);
    // Found by a part of its name, in any case.
    find(&mut f, "CARL");
    assert_eq!(page(&f).search.text, "CARL");
    let found: Vec<&str> = page(&f).found().iter().map(|&i| page(&f).families[i].family.as_str()).collect();
    assert_eq!(found, ["Carlito"]);
    assert_eq!(part(&f, Id::Row(0)).name, "Carlito");
    assert!(f.shell.settings().unwrap().text_box().is_some(), "the search box has the keyboard");
    // Its line is drawn in the font itself: its own glyphs, not the
    // shell's face.
    let db = crate::win32::fonts::db();
    let face = db.face_data(carlito_face(&f));
    let glyphs = fonts_page::sample_glyphs(&face, "The quick", 17, 400);
    assert_eq!(glyphs.len(), 9);
    assert!(glyphs.iter().all(|g| g.0 != 0) && glyphs.windows(2).all(|w| w[0].1 < w[1].1));
    assert!(fonts_page::sample_glyphs(&face, fonts_page::SAMPLE, 17, 60).len() < 12, "cut where the row ends");
    let before = paint_page(&f);
    find(&mut f, "zzz");
    assert!(page(&f).found().is_empty());
    let after = paint_page(&f);
    let row = part_rect_before(&before, &after);
    assert!(row, "the family's row and its line are gone from the frame");
    // Windows' link to the page.
    assert_eq!(settings::section_of_page("fonts"), (Some(settings::Section::Fonts), false));
}

fn carlito_face(f: &Fixture) -> usize {
    page(f).families.iter().find(|x| x.family == "Carlito").unwrap().faces[0]
}

/// Whether two frames differ.
fn part_rect_before(a: &Surface, b: &Surface) -> bool {
    (0..700).any(|y| (0..1024).any(|x| a.get(x, y) != b.get(x, y)))
}

/// The line in a font is of characters it has (#2518): Droid Sans
/// Fallback, without Latin letters, was a row of boxes.
#[test]
fn a_family_s_line_is_of_characters_its_font_has() {
    let mut f = fixture("fonts-sample");
    open_fonts(&mut f);
    let db = crate::win32::fonts::db();
    let samples: Vec<(&str, String)> = page(&f)
        .families
        .iter()
        .filter_map(|listed| {
            let face = db.face_data(*listed.faces.first()?);
            let sample = fonts_page::sample_for(&face, fonts_page::SAMPLE);
            let lacking: Vec<char> = sample.chars().filter(|&c| face.glyph_index(c as u32) == 0).collect();
            assert!(lacking.is_empty() && !sample.is_empty(), "{}: {sample:?} without {lacking:?}", listed.family);
            Some((listed.family.as_str(), sample.into_owned()))
        })
        .collect();
    let of = |family: &str| samples.iter().find(|(name, _)| *name == family).unwrap().1.as_str();
    assert_eq!(of("Carlito"), fonts_page::SAMPLE);
    assert_eq!(of("Droid Sans Fallback"), "天地人山水火木金土日月春夏秋冬");
    // The user's own words stay, whatever the font has.
    let droid = page(&f).families.iter().find(|x| x.family == "Droid Sans Fallback").unwrap().faces[0];
    assert_eq!(fonts_page::sample_for(&db.face_data(droid), "Hello"), "Hello");
    // Its style's name in the details, too.
    assert_eq!(fonts_page::readable(&db.face_data(droid), "Regular"), "天地人山水火木金土日月春夏秋冬");
}

#[test]
fn a_family_s_details_have_its_styles_its_facts_and_a_sample_the_user_types() {
    let mut f = fixture("fonts-details");
    open_fonts(&mut f);
    find(&mut f, "carlito");
    press_part(&mut f, Id::Row(0));
    let p = page(&f);
    assert_eq!((p.view, p.family.as_deref()), (View::Details, Some("Carlito")));
    let shown = p.shown.as_ref().unwrap();
    assert_eq!((shown.title.as_str(), shown.state.as_str()), ("Carlito", "Built in - 4 styles"));
    let styles: Vec<&str> = shown.styles.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(styles, ["Regular", "Bold", "Italic", "Bold Italic"]);
    assert!(shown.styles.iter().all(|(_, face)| face.is_some()));
    assert!(shown.facts.iter().any(|fact| fact.starts_with("Version ")), "{:?}", shown.facts);
    assert!(p.items().iter().all(|i| !matches!(i.id, Id::Remove | Id::ForMe)), "OTW's own: nothing to remove");
    // The sample at several sizes, the smallest first, inside the page.
    let sizes = p.sample_sizes();
    assert!(sizes.len() >= 3 && sizes[0].0 == 12 && sizes.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 + w[0].0 < w[1].1));
    assert!(sizes.iter().all(|&(size, top)| top + size <= p.rect.bottom));
    laid_out_inside(&f);
    let before = paint_page(&f);
    // The user's own words.
    press_part(&mut f, Id::Sample);
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "Zażółć");
    assert_eq!(page(&f).sample_text(), "Zażółć");
    assert!(part_rect_before(&before, &paint_page(&f)), "the samples are drawn again");
    assert_eq!(page(&f).spoken().as_deref(), Some("Sample text, edit, Zażółć"));
    // An empty box: the usual line again.
    ctrl(&mut f.shell, 'a');
    press(&mut f.shell, Key::Delete);
    assert_eq!(page(&f).sample_text(), fonts_page::SAMPLE);
    // Escape goes back to the list, the search kept; again closes.
    press(&mut f.shell, Key::Escape);
    assert_eq!((page(&f).view, page(&f).search.text.as_str()), (View::List, "carlito"));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.settings().is_none());
}

#[test]
fn add_fonts_installs_the_marked_files_and_remove_asks_first() {
    let mut f = fixture("fonts-add");
    font_file(&f, "Stuff/ProbeSans.ttf", "Probe Sans", "Regular", false);
    font_file(&f, "Stuff/ProbeSans-Bold.ttf", "Probe Sans", "Bold", false);
    std::fs::write(disk(&f, "Stuff/notes.txt"), b"not a font").unwrap();
    std::fs::write(disk(&f, "Stuff/broken.ttf"), b"not a font either").unwrap();
    std::fs::create_dir_all(disk(&f, "Stuff/More")).unwrap();
    open_fonts(&mut f);
    press_part(&mut f, Id::Add);
    assert_eq!(page(&f).view, View::Chooser);
    f.shell.fonts_outcome(Outcome::Open(parse_path("C:\\Stuff")));
    let chooser = page(&f).chooser.clone().unwrap();
    let names: Vec<&str> = chooser.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["More", "broken.ttf", "ProbeSans.ttf", "ProbeSans-Bold.ttf"], "folders and font files");
    assert!(chooser.title.eq_ignore_ascii_case("C:\\Stuff") && chooser.can_go_up);
    assert!(!part(&f, Id::ForMe).enabled, "nothing marked yet");
    laid_out_inside(&f);
    // Several at once.
    press_part(&mut f, Id::Entry(2));
    press_part(&mut f, Id::Entry(3));
    press_part(&mut f, Id::Entry(1));
    press_part(&mut f, Id::Entry(1));
    assert_eq!(page(&f).chooser.as_ref().unwrap().marked, [2, 3]);
    assert_eq!(panel::describe(&part(&f, Id::Entry(2))), "ProbeSans.ttf, toggle button, chosen");
    assert!(part(&f, Id::ForMe).enabled && part(&f, Id::ForEveryone).enabled, "the legacy user has every right");
    paint_page(&f);
    press_part(&mut f, Id::ForMe);
    let user = f.shell.fonts_user();
    assert_eq!(installed::registered(Some(&user)).len(), 2);
    let p = page(&f);
    assert_eq!((p.view, p.message.as_deref()), (View::List, Some("Installed 2 fonts.")));
    let probe = p.families.iter().find(|x| x.family == "Probe Sans").expect("listed at once");
    assert_eq!((probe.state, probe.state.label(), probe.faces.len(), probe.files.len()), (State::ForUser, "Installed for me", 2, 2));
    assert!(disk(&f, "Stuff/ProbeSans.ttf").exists(), "the file it came from stays");

    // The same file again: asked, then replaced.
    press_part(&mut f, Id::Add);
    f.shell.fonts_outcome(Outcome::Open(parse_path("C:\\Stuff")));
    press_part(&mut f, Id::Entry(2));
    press_part(&mut f, Id::ForMe);
    let p = page(&f);
    assert_eq!(p.replace.as_ref().map(|r| (r.name.as_str(), r.files.len())), Some(("Probe Sans", 1)));
    assert_eq!(part(&f, Id::Replace).name, "Replace Probe Sans");
    laid_out_inside(&f);
    paint_page(&f);
    press_part(&mut f, Id::Replace);
    assert_eq!((page(&f).replace.is_none(), page(&f).message.as_deref()), (true, Some("Installed Probe Sans (TrueType).")));
    assert_eq!(installed::registered(Some(&user)).len(), 2);

    // What is no font is said, and nothing is installed.
    press_part(&mut f, Id::Add);
    f.shell.fonts_outcome(Outcome::Open(parse_path("C:\\Stuff")));
    press_part(&mut f, Id::Entry(1));
    press_part(&mut f, Id::ForMe);
    assert_eq!(page(&f).message.as_deref(), Some("broken.ttf: This file is not a TrueType or OpenType font."));
    assert_eq!(installed::registered(Some(&user)).len(), 2);

    // Remove asks first.
    assert_eq!(page(&f).view, View::List);
    find(&mut f, "probe");
    press_part(&mut f, Id::Row(0));
    assert!(page(&f).shown.as_ref().unwrap().facts.iter().any(|fact| fact.starts_with("File: ") && fact.ends_with("ProbeSans.ttf")));
    press_part(&mut f, Id::Remove);
    assert!(page(&f).asking && installed::registered(Some(&user)).len() == 2);
    laid_out_inside(&f);
    press_part(&mut f, Id::No);
    assert!(!page(&f).asking);
    press_part(&mut f, Id::Remove);
    press_part(&mut f, Id::Yes);
    let p = page(&f);
    assert_eq!((p.view, p.message.as_deref()), (View::List, Some("Removed Probe Sans.")));
    assert!(!p.families.iter().any(|x| x.family == "Probe Sans") && installed::registered(Some(&user)).is_empty());
}

#[test]
fn opening_a_font_file_shows_its_preview_with_install() {
    let mut f = fixture("fonts-preview");
    font_file(&f, "Stuff/ProbeSerif.ttf", "Probe Serif", "Regular", false);
    font_file(&f, "Stuff/ProbeSlab.otf", "Probe Slab", "Regular", true);
    std::fs::write(disk(&f, "Stuff/ProbeMono.otf"), testing::font("Probe Mono", "Regular", true, &["CFF "])).unwrap();
    std::fs::write(disk(&f, "Stuff/broken.ttc"), b"ttcf\0\x01\0\0\0\0\0\x09").unwrap();
    // A double click in the folder window opens it.
    f.shell.open_path(parse_path("C:\\Stuff\\ProbeSerif.ttf"), 0);
    assert_eq!(f.shell.settings().expect("Settings opens").section, settings::Section::Fonts);
    let p = page(&f);
    assert_eq!(p.view, View::Preview);
    let shown = p.shown.as_ref().unwrap();
    assert_eq!((shown.title.as_str(), shown.state.as_str()), ("Probe Serif", "Not installed"));
    assert_eq!(shown.facts, ["File: ProbeSerif.ttf", "Version 1.0", "Made in a test"]);
    assert!(shown.styles.len() == 1 && shown.styles[0].1.is_some(), "drawn from the file, not installed");
    assert!(part(&f, Id::ForMe).enabled && !p.sample_sizes().is_empty());
    laid_out_inside(&f);
    paint_page(&f);
    press_part(&mut f, Id::ForMe);
    assert_eq!(page(&f).message.as_deref(), Some("Installed Probe Serif (TrueType)."));
    assert!(page(&f).families.iter().any(|x| x.family == "Probe Serif" && x.state == State::ForUser));
    // Opened again: already installed.
    f.shell.open_path(parse_path("C:\\Stuff\\ProbeSerif.ttf"), 0);
    assert_eq!(page(&f).shown.as_ref().unwrap().state, "Already installed");
    assert!(!part(&f, Id::ForMe).enabled && !part(&f, Id::ForEveryone).enabled);

    // PostScript outlines: previewed and installed as any other.
    f.shell.open_path(parse_path("C:\\Stuff\\ProbeSlab.otf"), 0);
    let shown = page(&f).shown.as_ref().unwrap();
    assert!(shown.title == "Probe Slab" && shown.styles[0].1.as_ref().is_some_and(|face| face.is_cff()));
    let empty = paint_page(&f);
    press_part(&mut f, Id::Sample);
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "AAA");
    let (size, top) = page(&f).sample_sizes()[2];
    let left = page(&f).rect.left + 18 + 30;
    let typed = paint_page(&f);
    let changed = (top..top + size).any(|y| (left..left + 2 * size).any(|x| typed.get(x, y) != empty.get(x, y)));
    assert!(changed, "the sample is drawn in the font's own glyphs");
    press_part(&mut f, Id::ForEveryone);
    assert_eq!(page(&f).message.as_deref(), Some("Installed Probe Slab (OpenType)."));
    let slab = page(&f).families.iter().find(|x| x.family == "Probe Slab").expect("listed");
    assert_eq!((slab.state, slab.faces.len()), (State::ForEveryone, 1));

    // No outlines at all: installed, said not to be previewed.
    f.shell.open_path(parse_path("C:\\Stuff\\ProbeMono.otf"), 0);
    let shown = page(&f).shown.as_ref().unwrap();
    assert!(shown.title == "Probe Mono" && shown.styles[0].1.is_none());
    assert!(page(&f).items().iter().all(|i| i.id != Id::Sample), "no sample to type");
    paint_page(&f);
    press_part(&mut f, Id::ForEveryone);
    assert_eq!(page(&f).message.as_deref(), Some("Probe Mono (OpenType) is installed for programs that draw it themselves; OTW cannot preview it."));
    let mono = page(&f).families.iter().find(|x| x.family == "Probe Mono").expect("listed");
    assert_eq!((mono.state, mono.faces.len()), (State::ForEveryone, 0));
    find(&mut f, "probe mono");
    paint_page(&f);
    press_part(&mut f, Id::Row(0));
    assert!(part(&f, Id::Remove).enabled);
    paint_page(&f);

    // No font at all: said, nothing to install.
    f.shell.open_path(parse_path("C:\\Stuff\\broken.ttc"), 0);
    let p = page(&f);
    assert_eq!((p.view, p.shown.is_none()), (View::Preview, true));
    assert_eq!(p.message.as_deref(), Some("broken.ttc: This font file is damaged: part of it is missing."));
    assert!(!part(&f, Id::ForMe).enabled);
    paint_page(&f);
    press_part(&mut f, Id::Back);
    assert_eq!(page(&f).view, View::List);
}
