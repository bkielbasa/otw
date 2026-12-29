//! OTW's own fonts in the registry's Fonts key (#2803): the values'
//! names as Windows has them, their files the ones GDI draws with, and an
//! installed font of the same name in their place.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::installed::{self, testing, Scope, User};
use super::{own_values, FontDb};
use crate::win32::gdi::{truetype_styles, LogFont};
use crate::win32::{crt, registry, ttfont, unicode, ApiContext};

const WINDOWS: &str = include_str!("testdata/fontreg2803-windows.txt");
const KEY: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts";

/// The families whose stand-in is in no file (`OTWCAPTION.TTF`).
const ICONS: [&str; 2] = ["Segoe Fluent Icons", "Segoe MDL2 Assets"];

fn value(name: &str) -> Option<String> {
    registry::query(KEY, name).map(|(_, data)| String::from_utf8_lossy(&data).trim_end_matches('\0').to_string())
}

fn user() -> User {
    User { hkcu: "HKEY_USERS\\S-1-5-21-2803-1001".into(), local: "C:\\Users\\Alice\\AppData\\Local".into() }
}

/// The file of `db` a LOGFONT of this style selects.
fn drawn_with(ctx: &ApiContext, db: &FontDb, family: &str, weight: i32, italic: bool) -> String {
    let lf = LogFont {
        height: -32,
        width: 0,
        escapement: 0,
        weight,
        italic,
        underline: false,
        strike: false,
        charset: 1,
        pitch: 0,
        quality: 1,
        orientation: 0,
        out_precision: 3,
        clip_precision: 2,
        face: unicode::string_to_ansi(family),
    };
    let font = ttfont::Font::realize(&ctx.shared.borrow().ttfont, &lf).expect("a font");
    db.files[font.face.file].guest_name.clone()
}

/// Every style Windows finds in the key by its full name, OTW has there by
/// that name too: the value Windows has, where it is of one face.
#[test]
fn each_enumerated_style_has_its_value_by_its_full_name_as_on_windows() {
    let ours = own_values();
    let mut replayed = 0;
    for line in WINDOWS.lines().filter(|l| !l.starts_with('#')) {
        let parts: Vec<&str> = line.split('"').collect();
        let [_, family, _, full, by, name, _] = parts[..] else { panic!("{line}") };
        assert_eq!(by, ": by full ", "{line}");
        let found = ours.iter().filter(|(value, _)| *value == format!("{full} (TrueType)")).count();
        assert_eq!(found, usize::from(!ICONS.contains(&family)), "{line}");
        if !name.contains('&') {
            assert_eq!(name, format!("{full} (TrueType)"));
        }
        assert!(truetype_styles().iter().any(|s| s.family == family && s.full == full), "{line}");
        replayed += 1;
    }
    // Nothing more than Windows has.
    assert_eq!((replayed, truetype_styles().len(), ours.len()), (85, 85, 83));
}

/// The way Qt's FreeType font database goes (MuseScore 4): the style's
/// value, a file of the fonts folder that opens, and it is the font GDI
/// draws the style with.
#[test]
fn a_value_s_file_is_there_and_is_the_font_gdi_draws_the_style_with() {
    let _drive = crt::TestDir::drive("fonts-own-values");
    let ctx = ApiContext::default();
    let db = super::db();
    for style in truetype_styles().into_iter().filter(|s| !ICONS.contains(&s.family)) {
        let file = value(&format!("{} (TrueType)", style.full)).unwrap_or_else(|| panic!("no value for {}", style.full));
        assert_eq!(file, drawn_with(&ctx, db, style.family, i32::from(style.weight), style.italic), "{}", style.full);
        // (What opening it in C:\WINDOWS\Fonts opens, `crt::paths`.)
        assert!(db.host_path(&file).is_some_and(|host| host.is_file()), "{}: {file}", style.full);
    }
    assert_eq!(value("Segoe UI (TrueType)").as_deref(), Some("SELAWK.TTF"));
    assert_eq!(value("Segoe UI Bold (TrueType)").as_deref(), Some("SELAWKB.TTF"));
}

/// The values are no installed fonts: nothing is read for them, Settings
/// lists none, and a font of the name is installed without a question,
/// takes the value and gives it back.
#[test]
fn an_installed_font_takes_the_value_of_the_stand_in_and_gives_it_back() {
    let _drive = crt::TestDir::drive("fonts-own-values-installed");
    let user = user();
    assert_eq!(value("Arial (TrueType)").as_deref(), Some("LIBERATIONSANS-REGULAR.TTF"));
    assert_eq!(installed::registered(Some(&user)), []);
    assert!(!installed::load(Some(&user), false), "no new font");
    let arial = installed::install("own-arial.ttf", &testing::font("Arial", "Regular", false, &[]), Scope::Machine, &user, false).unwrap();
    assert_eq!(arial.value, "Arial (TrueType)");
    assert_eq!(value("Arial (TrueType)").as_deref(), Some("own-arial.ttf"));
    assert_eq!(installed::registered(None).len(), 1);
    installed::remove(&arial.path, &user).unwrap();
    assert_eq!(value("Arial (TrueType)").as_deref(), Some("LIBERATIONSANS-REGULAR.TTF"));
    assert_eq!(installed::registered(None), []);
    // Another font in a file called as one of OTW's is an installed one.
    let probe = installed::install("tahoma.ttf", &testing::font("Probe Sans", "Regular", false, &[]), Scope::Machine, &user, false).unwrap();
    assert_eq!(installed::registered(None).iter().map(|r| r.value.as_str()).collect::<Vec<_>>(), [probe.value.as_str()]);
}
