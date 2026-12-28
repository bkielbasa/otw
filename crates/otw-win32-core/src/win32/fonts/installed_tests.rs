//! Installing and removing fonts (#2445) on a test's own drive and
//! registry: both scopes, a restart and a log-on, replacing, removing,
//! OTW's own fonts protected, every refusal, and fonts a program
//! installed itself. The fonts are made here (`installed::testing`) or
//! are OTW's own, read from `fonts/`.

use super::installed::{self, testing, Refusal, Scope, State, User};
use super::*;
use crate::win32::{crt, registry};

const HKCU: &str = "HKEY_USERS\\S-1-5-21-2445-1001";
const MACHINE_KEY: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts";

fn alice() -> User {
    User { hkcu: HKCU.into(), local: "C:\\Users\\Alice\\AppData\\Local".into() }
}

fn user_key() -> String {
    format!("{HKCU}\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts")
}

fn host(guest: &str) -> PathBuf {
    crt::host_path(guest.as_bytes()).expect("on the drive")
}

fn value(key: &str, name: &str) -> Option<String> {
    registry::query(key, name).map(|(_, data)| String::from_utf8_lossy(&data).into_owned())
}

fn shipped(name: &str) -> Vec<u8> {
    std::fs::read(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts")).join(name)).expect("one of OTW's fonts")
}

/// The family's faces in the fonts in use.
fn faces_of(family: &str) -> Vec<usize> {
    let db = db();
    db.family_index(family).map(|f| db.families[f].faces.clone()).unwrap_or_default()
}

#[test]
fn value_names_and_paths_are_windows() {
    let _drive = crt::TestDir::drive("fonts-windows-names");
    let pair = testing::collection(&[shipped("Gelasio-Regular.ttf"), shipped("Gelasio-Bold.ttf")]);
    let files = [
        ("otw2445user.ttf", shipped("Carlito-Regular.ttf")),
        ("otw2445all.ttf", shipped("Carlito-Bold.ttf")),
        ("otw2445copy.ttf", shipped("Carlito-Italic.ttf")),
        ("otw2445pair.ttc", pair),
        // The full name (name 4), not the family and style: Liberation
        // Sans' style is Regular, DejaVu Sans' Book.
        ("otw2445lib.ttf", shipped("LiberationSans-Regular.ttf")),
        ("otw2445dv.ttf", shipped("DejaVuSans.ttf")),
        ("otw2445inc.ttf", shipped("Inconsolata-SemiExpanded.ttf")),
        // Another font in a file of a name that is taken.
        ("otw2445user_0.ttf", shipped("Caladea-Bold.ttf")),
    ];
    let mut replayed = 0;
    for line in include_str!("testdata/fontinst2445-windows.txt").lines() {
        let Some((hive, rest)) = line.split_once(" Fonts: \"") else { continue };
        let (name, data) = rest.split_once("\" type 1 = \"").expect("a value");
        let data = data.trim_end_matches('"');
        let file = data.rsplit('\\').next().unwrap();
        let bytes = &files.iter().find(|(f, _)| *f == file).expect("a file of the probe's").1;
        let checked = installed::check(bytes).expect("a font");
        assert_eq!(checked.value_name(), name, "{file}");
        // Where OTW puts it, and what it writes: as Windows.
        let user = alice();
        let (folder, written) = match hive {
            "HKCU" => (user.folder(), format!("{}\\{file}", user.folder())),
            _ => (installed::MACHINE_FOLDER.to_string(), file.to_string()),
        };
        assert_eq!(data.replace("%LOCALAPPDATA%", &user.local), written, "{line}");
        assert!(folder.ends_with(if hive == "HKCU" { "\\AppData\\Local\\Microsoft\\Windows\\Fonts" } else { "\\WINDOWS\\Fonts" }));
        replayed += 1;
    }
    assert_eq!(replayed, 8);
    // Carlito is OTW's own: not installed over.
    assert_eq!(installed::install("otw2445user.ttf", &files[0].1, Scope::User, &alice(), true), Err(Refusal::BuiltIn("Carlito Regular".into())));
}

#[test]
fn a_font_is_installed_for_the_user_or_for_everyone_and_in_use_at_once() {
    let _drive = crt::TestDir::drive("fonts-install");
    let user = alice();
    let carlito = faces_of("Carlito");
    let (files, faces, families) = (db().files.len(), db().faces.len(), db().families.len());
    assert!(faces_of("Probe Sans").is_empty());

    let mine = installed::install("C:\\Users\\Alice\\Downloads\\ProbeSans.ttf", &testing::font("Probe Sans", "Regular", false, &[]), Scope::User, &user, false).unwrap();
    assert_eq!(mine.value, "Probe Sans (TrueType)");
    assert_eq!(mine.path, "C:\\Users\\Alice\\AppData\\Local\\Microsoft\\Windows\\Fonts\\ProbeSans.ttf");
    assert!(mine.drawable && host(&mine.path).is_file());
    assert_eq!(value(&user_key(), &mine.value).as_deref(), Some(mine.path.as_str()), "the full path, under HKCU");
    assert_eq!(value(MACHINE_KEY, &mine.value), None);

    let everyones = installed::install("ProbeSans-Bold.ttf", &testing::font("Probe Sans", "Bold", false, &[]), Scope::Machine, &user, false).unwrap();
    assert_eq!(everyones.path, "C:\\WINDOWS\\Fonts\\ProbeSans-Bold.ttf");
    assert!(host(&everyones.path).is_file());
    assert_eq!(value(MACHINE_KEY, "Probe Sans Bold (TrueType)").as_deref(), Some("ProbeSans-Bold.ttf"), "the bare file name, under HKLM");
    assert_eq!(installed::test_broadcasts(), 2, "programs are told each time");

    // In use at once, after what was there: nothing moved.
    let db = db();
    assert_eq!((db.files.len(), db.faces.len(), db.families.len()), (files + 2, faces + 2, families + 1));
    assert_eq!(faces_of("Carlito"), carlito);
    assert_eq!(faces_of("Probe Sans"), [faces, faces + 1]);
    assert_eq!(db.best_match(db.family_index("Probe Sans").unwrap(), 700, 5, 0), Some(faces + 1));
    assert_eq!(db.face_data(faces).glyph_index('A' as u32), 1, "its glyphs are read");
    assert_eq!(installed::families(db), ["Probe Sans"], "enumerated beside Windows' families");
    let listed = installed::list(db, Some(&user));
    let probe = listed.iter().find(|f| f.family == "Probe Sans").unwrap();
    assert_eq!((probe.state, probe.faces.clone(), probe.files.clone()), (State::ForUser, vec![faces, faces + 1], vec![mine.path.clone(), everyones.path.clone()]));
    let carlito = listed.iter().find(|f| f.family == "Carlito").unwrap();
    assert_eq!((carlito.state, carlito.files.len(), carlito.faces.len()), (State::BuiltIn, 0, 4));
    assert!(!listed.iter().any(|f| f.family == "Arial" || f.family == "OTW Caption Icons"), "no stand-in names");
}

#[test]
fn installed_fonts_are_there_after_a_restart_and_a_user_s_own_only_for_them() {
    let _drive = crt::TestDir::drive("fonts-restart");
    let user = alice();
    installed::install("mine.ttf", &testing::font("Probe Mine", "Regular", false, &[]), Scope::User, &user, false).unwrap();
    installed::install("ours.ttf", &testing::font("Probe Ours", "Regular", false, &[]), Scope::Machine, &user, false).unwrap();
    // A restart: the fonts of the start, then both keys read.
    forget_changes();
    assert!(faces_of("Probe Mine").is_empty() && faces_of("Probe Ours").is_empty());
    assert!(installed::load(None, false), "at the start: everyone's");
    assert!(faces_of("Probe Mine").is_empty() && faces_of("Probe Ours").len() == 1);
    assert!(installed::load(Some(&user), false), "Alice logs on");
    assert_eq!((faces_of("Probe Mine").len(), faces_of("Probe Ours").len()), (1, 1));
    assert!(!installed::load(Some(&user), false), "nothing new");
    // Another user logs on: Alice's own font is not theirs.
    let bob = User { hkcu: "HKEY_USERS\\S-1-5-21-2445-1002".into(), local: "C:\\Users\\Bob\\AppData\\Local".into() };
    assert!(installed::load(Some(&bob), false));
    assert!(faces_of("Probe Mine").is_empty() && faces_of("Probe Ours").len() == 1);
    assert!(installed::list(db(), Some(&bob)).iter().any(|f| f.family == "Probe Ours" && f.state == State::ForEveryone));
}

#[test]
fn the_same_font_again_asks_and_then_takes_the_other_s_place() {
    let _drive = crt::TestDir::drive("fonts-replace");
    let user = alice();
    let font = testing::font("Probe Sans", "Regular", false, &[]);
    let first = installed::install("ProbeSans.ttf", &font, Scope::User, &user, false).unwrap();
    let face = faces_of("Probe Sans")[0];
    assert_eq!(installed::install("Other Name.ttf", &font, Scope::User, &user, false), Err(Refusal::Exists("Probe Sans".into())));
    assert_eq!(installed::install("Other Name.ttf", &font, Scope::Machine, &user, false), Err(Refusal::Exists("Probe Sans".into())), "for everyone too");
    assert_eq!(faces_of("Probe Sans"), [face], "refused: nothing changed");
    // Replaced, for everyone this time: one value, one file, one face.
    let second = installed::install("Other Name.ttf", &font, Scope::Machine, &user, true).unwrap();
    assert_eq!(second.path, "C:\\WINDOWS\\Fonts\\Other Name.ttf");
    assert!(!host(&first.path).exists() && host(&second.path).is_file());
    assert_eq!(value(&user_key(), &first.value), None);
    assert_eq!(installed::registered(Some(&user)).len(), 1);
    let now = faces_of("Probe Sans");
    assert!(now.len() == 1 && now[0] > face, "the new face, after the old one's place");
    assert!(db().faces[face].family.is_empty(), "the old one has no name");
    // Another font's file of the same name is not written over.
    let bold = installed::install("Other Name.ttf", &testing::font("Probe Sans", "Bold", false, &[]), Scope::Machine, &user, false).unwrap();
    assert_eq!(bold.path, "C:\\WINDOWS\\Fonts\\Other Name_0.ttf");
    assert_eq!(std::fs::read(host(&second.path)).unwrap(), font);
}

#[test]
fn an_installed_font_is_removed_and_otw_s_own_are_not() {
    let _drive = crt::TestDir::drive("fonts-remove");
    let user = alice();
    let (families, carlito) = (db().families.len(), faces_of("Carlito"));
    let font = installed::install("ProbeSans.ttf", &testing::font("Probe Sans", "Regular", false, &[]), Scope::User, &user, false).unwrap();
    let family = db().family_index("Probe Sans").unwrap();
    assert_eq!(installed::remove(&font.path, &user), Ok(()));
    assert!(!host(&font.path).exists());
    assert_eq!(value(&user_key(), &font.value), None);
    assert_eq!(installed::test_broadcasts(), 2, "told when installed and when removed");
    let db = db();
    assert_eq!(db.family_index("Probe Sans"), None);
    assert!(db.families[family].faces.is_empty() && db.families[family].name.is_empty(), "its place stays, with no name");
    assert_eq!((db.families.len(), faces_of("Carlito")), (families + 1, carlito), "nothing else moved");
    assert!(installed::families(db).is_empty() && !installed::list(db, Some(&user)).iter().any(|f| f.family.is_empty() || f.family == "Probe Sans"));
    assert_eq!(installed::remove(&font.path, &user), Err(Refusal::NotInstalled));
    // Installed again: a family again.
    installed::install("ProbeSans.ttf", &testing::font("Probe Sans", "Regular", false, &[]), Scope::User, &user, false).unwrap();
    assert_eq!(faces_of("Probe Sans").len(), 1);

    // OTW's own.
    assert_eq!(installed::remove("C:\\WINDOWS\\Fonts\\Carlito-Regular.ttf", &user), Err(Refusal::BuiltIn("Carlito-Regular.ttf".into())));
    assert_eq!(installed::remove("C:\\WINDOWS\\FONTS\\OTWCAPTION.TTF", &user), Err(Refusal::NotInstalled));
    assert_eq!(installed::install("x.ttf", &shipped("Carlito-Bold.ttf"), Scope::User, &user, true), Err(Refusal::BuiltIn("Carlito Bold".into())));
    assert_eq!(faces_of("Carlito").len(), 4);
}

#[test]
fn a_windows_name_a_font_stood_in_for_is_the_installed_font_s_and_back() {
    let _drive = crt::TestDir::drive("fonts-alias");
    let user = alice();
    let family = db().family_index("Arial").unwrap();
    let liberation = db().families[family].faces.clone();
    assert!(db().faces[liberation[0]].family == "Liberation Sans");
    let font = installed::install("arial.ttf", &testing::font("Arial", "Regular", false, &[]), Scope::User, &user, false).unwrap();
    assert_eq!(db().family_index("Arial"), Some(family), "the same family");
    let own = faces_of("Arial");
    assert!(own.len() == 1 && db().faces[own[0]].family == "Arial");
    assert_eq!(faces_of("Liberation Sans"), liberation);
    installed::remove(&font.path, &user).unwrap();
    assert_eq!((db().family_index("Arial"), faces_of("Arial")), (Some(family), liberation), "Liberation Sans stands in again");
}

#[test]
fn what_is_not_a_font_is_refused_before_anything_is_copied() {
    let _drive = crt::TestDir::drive("fonts-refusals");
    let user = alice();
    let good = testing::font("Probe Sans", "Regular", false, &[]);
    let refused = |name: &str, bytes: &[u8]| installed::install(name, bytes, Scope::User, &user, false).unwrap_err();
    assert_eq!(refused("big.ttf", &vec![0; installed::MAX_FONT_BYTES + 1]), Refusal::TooBig);
    assert_eq!(refused("short.ttf", b"\0\x01\0\0"), Refusal::NotAFont);
    assert_eq!(refused("program.ttf", b"MZ\x90\0\x03\0\0\0\x04\0\0\0\xff\xff\0\0"), Refusal::NotAFont);
    assert_eq!(refused("cut.ttf", &good[..40]), Refusal::Damaged, "its table directory is cut short");
    assert_eq!(refused("cut.ttf", &good[..good.len() - 8]), Refusal::Damaged, "a table ends after the file");
    let mut outside = good.clone();
    outside[12 + 8..12 + 12].copy_from_slice(&0xFFFF_FFF0u32.to_be_bytes());
    assert_eq!(refused("outside.ttf", &outside), Refusal::Damaged, "a table's place wraps around");
    for table in ["name", "cmap", "head"] {
        assert_eq!(refused("less.ttf", &testing::font("Probe Sans", "Regular", false, &[table])), Refusal::MissingTable(table));
    }
    assert_eq!(refused("nameless.ttf", &testing::font(" ", "Regular", false, &[])), Refusal::NoName);
    let mut magic = good.clone();
    let head = table_directory(&good, 0)[b"head"].0;
    magic[head + 12] = 0;
    assert_eq!(refused("magic.ttf", &magic), Refusal::Damaged);
    let mut none = testing::collection(&[good.clone()]);
    none[8..12].copy_from_slice(&0u32.to_be_bytes());
    assert_eq!(refused("none.ttc", &none), Refusal::NotAFont);
    let mut many = testing::collection(&[good.clone()]);
    many[8..12].copy_from_slice(&0x4000_0000u32.to_be_bytes());
    assert_eq!(refused("many.ttc", &many), Refusal::NotAFont);
    for name in ["font.exe", "font", ".ttf", "NUL.ttf", "com1.ttf", "a<b.ttf", "trailing .ttf", "C:\\x\\"] {
        assert_eq!(refused(name, &good), Refusal::BadFileName, "{name}");
    }
    assert!(Refusal::MissingTable("cmap").message().contains("'cmap'") && Refusal::Exists("Probe Sans".into()).message() == "Probe Sans is already installed.");
    // Nothing was written, named or told.
    assert!(!host(&user.folder()).exists() && installed::registered(Some(&user)).is_empty() && installed::test_broadcasts() == 0);
    assert!(faces_of("Probe Sans").is_empty());

    // A path is only its last part: the file lands in the fonts folder.
    let font = installed::install("..\\..\\..\\WINDOWS\\system32\\evil.ttf", &good, Scope::User, &user, false).unwrap();
    assert_eq!(font.path, format!("{}\\evil.ttf", user.folder()));
    assert!(!host("C:\\WINDOWS\\system32\\evil.ttf").exists());
}

#[test]
fn a_damaged_font_never_panics() {
    let good = shipped("tahoma.ttf");
    let small = testing::font("Probe Sans", "Bold Italic", false, &[]);
    let pair = testing::collection(&[small.clone(), testing::font("Probe Sans", "Regular", false, &[])]);
    assert_eq!(installed::check(&pair).unwrap().value_name(), "Probe Sans Bold Italic & Probe Sans (TrueType)");
    let postscript = testing::font("Probe Serif", "Regular", true, &[]);
    for font in [&small, &pair, &postscript] {
        for cut in 0..font.len() {
            let _ = installed::check(&font[..cut]);
        }
        // Every byte of the headers and directories set to its worst.
        for at in 0..font.len().min(400) {
            for worst in [0u8, 0x7F, 0xFF] {
                let mut bad = font.clone();
                bad[at] = worst;
                if installed::check(&bad).is_ok_and(|font| font.drawable) {
                    // What passes is listed and parsed without a panic.
                    let _ = crate::win32::ttfont::parse_faces(bad);
                }
            }
        }
    }
    for cut in (0..good.len()).step_by(997) {
        let _ = installed::check(&good[..cut]);
    }
}

#[test]
fn a_font_with_postscript_outlines_is_installed_and_drawn() {
    let _drive = crt::TestDir::drive("fonts-otf");
    let user = alice();
    let face = db().faces.len();
    let font = installed::install("Probe.otf", &testing::font("Probe Serif", "Regular", true, &[]), Scope::User, &user, false).unwrap();
    assert_eq!((font.value.as_str(), font.drawable), ("Probe Serif (OpenType)", true));
    assert!(host(&font.path).is_file() && value(&user_key(), &font.value).is_some());
    assert_eq!(faces_of("Probe Serif"), [face], "in use at once");
    let listed = installed::list(db(), Some(&user));
    let probe = listed.iter().find(|f| f.family == "Probe Serif").expect("listed");
    assert_eq!((probe.state, probe.faces.clone(), probe.files.clone()), (State::ForUser, vec![face], vec![font.path.clone()]));
    // Its glyph is drawn from the installed file's `CFF ` table.
    let data = db().face_data(face);
    let glyph = data.glyph_index('A' as u32);
    assert!(data.is_cff());
    assert_eq!((glyph, data.bounds(glyph), data.horizontal(glyph).0), (1, (50, 0, 500, 700), 600));
    assert!(render(&data, &[(glyph, 0.0, 0.0)], [0.02, 0.0, 0.0, 0.02]).coverage.iter().any(|&c| c == 255));
    // After a restart too.
    forget_changes();
    assert!(faces_of("Probe Serif").is_empty());
    assert!(installed::load(Some(&user), false));
    assert_eq!(faces_of("Probe Serif").len(), 1);
    assert_eq!(installed::remove(&font.path, &user), Ok(()));
    assert!(!host(&font.path).exists() && faces_of("Probe Serif").is_empty() && installed::registered(Some(&user)).is_empty());
}

#[test]
fn a_font_without_outlines_is_installed_though_otw_does_not_draw_it() {
    let _drive = crt::TestDir::drive("fonts-no-outlines");
    let user = alice();
    let faces = db().faces.len();
    let font = installed::install("Probe.otf", &testing::font("Probe Serif", "Regular", true, &["CFF "]), Scope::User, &user, false).unwrap();
    assert_eq!((font.value.as_str(), font.drawable), ("Probe Serif (OpenType)", false));
    assert!(host(&font.path).is_file() && value(&user_key(), &font.value).is_some());
    assert_eq!(db().faces.len(), faces, "no face of it is listed");
    let listed = installed::list(db(), Some(&user));
    let probe = listed.iter().find(|f| f.family == "Probe Serif").expect("listed by its value's name");
    assert_eq!((probe.state, probe.faces.len(), probe.files.clone()), (State::ForUser, 0, vec![font.path.clone()]));
    assert!(!installed::load(Some(&user), false), "a restart finds nothing to draw either");
    assert_eq!(installed::remove(&font.path, &user), Ok(()));
    assert!(!host(&font.path).exists() && installed::registered(Some(&user)).is_empty());
}

#[test]
fn fonts_a_program_installed_itself_are_read_when_it_says_so_and_at_the_start() {
    let _drive = crt::TestDir::drive("fonts-program");
    let user = alice();
    let write = |guest: &str, family: &str| {
        let at = crt::host_path_to_write(guest.as_bytes()).unwrap();
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, testing::font(family, "Regular", false, &[])).unwrap();
    };
    // A value under HKLM with a bare name, one with a path elsewhere,
    // one under HKCU, and a file only copied into the folder.
    write("C:\\WINDOWS\\Fonts\\setup1.ttf", "Setup One");
    registry::set(MACHINE_KEY, "Setup One Regular (TrueType)", 1, b"setup1.ttf");
    write("C:\\Program Files\\App\\fonts\\setup2.ttf", "Setup Two");
    registry::set(MACHINE_KEY, "Setup Two (TrueType)", 1, b"C:\\Program Files\\App\\fonts\\setup2.ttf");
    write("C:\\Users\\Alice\\fonts\\setup3.ttf", "Setup Three");
    registry::set(&user_key(), "Setup Three (TrueType)", 1, b"C:\\Users\\Alice\\fonts\\setup3.ttf");
    write("C:\\WINDOWS\\Fonts\\copied.ttf", "Setup Copied");
    // Not fonts OTW reads: a bitmap font, a value of another type.
    registry::set(MACHINE_KEY, "MS Sans Serif 8,10,12,14,18,24", 1, b"SSERIFE.FON");
    registry::set(MACHINE_KEY, "Odd (TrueType)", 4, &7u32.to_le_bytes());
    assert_eq!(installed::registered(Some(&user)).len(), 3);
    let has = |family: &str| faces_of(family).len();
    assert_eq!(has("Setup One") + has("Setup Two") + has("Setup Three") + has("Setup Copied"), 0, "nobody said so yet");

    assert!(installed::program_told(Some(&user)), "WM_FONTCHANGE to every window");
    assert_eq!((has("Setup One"), has("Setup Two"), has("Setup Three"), has("Setup Copied")), (1, 1, 1, 1));
    assert_eq!(installed::test_broadcasts(), 0, "OTW does not say it again");
    let listed = installed::list(db(), Some(&user));
    let state = |family: &str| listed.iter().find(|f| f.family == family).map(|f| (f.state, f.files.clone())).unwrap();
    assert_eq!(state("Setup Two"), (State::ForEveryone, vec!["C:\\Program Files\\App\\fonts\\setup2.ttf".to_string()]));
    assert_eq!(state("Setup Three").0, State::ForUser);
    assert_eq!(state("Setup Copied"), (State::ForEveryone, vec!["C:\\WINDOWS\\Fonts\\copied.ttf".to_string()]));

    // The next start finds them too.
    forget_changes();
    assert!(installed::load(Some(&user), false));
    assert_eq!((has("Setup One"), has("Setup Two"), has("Setup Three"), has("Setup Copied")), (1, 1, 1, 1));

    // An uninstaller deletes one and says so; another program's word
    // (with no user's key) takes nothing else out.
    std::fs::remove_file(host("C:\\WINDOWS\\Fonts\\setup1.ttf")).unwrap();
    registry::delete_value(MACHINE_KEY, "Setup One Regular (TrueType)");
    assert!(installed::program_told(None));
    assert_eq!((has("Setup One"), has("Setup Two"), has("Setup Three"), has("Setup Copied")), (0, 1, 1, 1));

    // Removing a font registered where its program keeps it leaves the
    // file; a copied one is deleted.
    installed::remove("C:\\Program Files\\App\\fonts\\setup2.ttf", &user).unwrap();
    assert!(host("C:\\Program Files\\App\\fonts\\setup2.ttf").is_file() && value(MACHINE_KEY, "Setup Two (TrueType)").is_none() && has("Setup Two") == 0);
    installed::remove("C:\\WINDOWS\\Fonts\\copied.ttf", &user).unwrap();
    assert!(!host("C:\\WINDOWS\\Fonts\\copied.ttf").exists() && has("Setup Copied") == 0);
}

#[test]
fn every_top_level_window_is_told_the_fonts_changed() {
    let messages = installed::change_messages(&[(0x1_0010, 7), (0x1_0020, 9)]);
    assert_eq!(messages.len(), 2);
    for ((pid, message), (hwnd, of)) in messages.iter().zip([(0x1_0010, 7), (0x1_0020, 9)]) {
        assert_eq!((*pid, message.hwnd, message.message, message.wparam, message.lparam), (of, hwnd, 0x001D, 0, 0));
        assert!(matches!(message.kind, crate::win32::xmsg::Kind::Notify) && message.data.is_none(), "nobody is waited for");
    }
}

#[test]
fn a_change_is_a_new_generation_for_what_a_font_measured() {
    let _drive = crt::TestDir::drive("fonts-generation");
    let state = crate::win32::ttfont::State::default();
    let before = state.generation();
    installed::install("ProbeSans.ttf", &testing::font("Probe Sans", "Regular", false, &[]), Scope::User, &alice(), false).unwrap();
    assert_ne!(state.generation(), before);
    assert!(!change(&[], &[]), "no change: the same fonts");
}
