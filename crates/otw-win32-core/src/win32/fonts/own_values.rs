//! What `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts` says of
//! the fonts OTW has itself (#2803): for each style of a Windows family
//! that GDI enumerates, the file of OTW's set drawn for it.
//!
//! On Windows every enumerated face of its own fonts is in that key by
//! its full name, `Segoe UI Bold (TrueType)` = `segoeuib.ttf`, a file of
//! the fonts folder (measured: scripts/windows-oracle/fontreg2803.c), and
//! programs that draw text themselves find a font's file there. Qt's
//! FreeType font database (MuseScore 4) is one: a face it finds no value
//! for is no font at all, and with the key empty its texts came out in the
//! only fonts it had, the ones the program brought.
//!
//! Two things are not as on Windows. The files are OTW's stand-ins under
//! their own names (`SELAWKB.TTF`), as a program opens what the value
//! says. And a value names one face: Windows names a collection's faces
//! together (`Cambria & Cambria Math (TrueType)`), and the place of a name
//! is the face's number in the file, but OTW's files have one face each.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::ALIASES;
use crate::win32::gdi::truetype_styles;

/// The files of OTW's set (scripts/fonts.manifest) behind a name of
/// `ALIASES` or a Windows name the set has itself, as they are called in
/// the guest's fonts folder: regular, bold, bold italic and italic. A
/// style the set lacks is the file GDI makes it from.
const FILES: &[(&str, [&str; 4])] = &[
    ("Liberation Sans", ["LIBERATIONSANS-REGULAR.TTF", "LIBERATIONSANS-BOLD.TTF", "LIBERATIONSANS-BOLDITALIC.TTF", "LIBERATIONSANS-ITALIC.TTF"]),
    ("Liberation Serif", ["LIBERATIONSERIF-REGULAR.TTF", "LIBERATIONSERIF-BOLD.TTF", "LIBERATIONSERIF-BOLDITALIC.TTF", "LIBERATIONSERIF-ITALIC.TTF"]),
    ("Liberation Mono", ["LIBERATIONMONO-REGULAR.TTF", "LIBERATIONMONO-BOLD.TTF", "LIBERATIONMONO-BOLDITALIC.TTF", "LIBERATIONMONO-ITALIC.TTF"]),
    ("Carlito", ["CARLITO-REGULAR.TTF", "CARLITO-BOLD.TTF", "CARLITO-BOLDITALIC.TTF", "CARLITO-ITALIC.TTF"]),
    ("Caladea", ["CALADEA-REGULAR.TTF", "CALADEA-BOLD.TTF", "CALADEA-BOLDITALIC.TTF", "CALADEA-ITALIC.TTF"]),
    ("Gelasio", ["GELASIO-REGULAR.TTF", "GELASIO-BOLD.TTF", "GELASIO-BOLDITALIC.TTF", "GELASIO-ITALIC.TTF"]),
    ("Selawik", ["SELAWK.TTF", "SELAWKB.TTF", "SELAWKB.TTF", "SELAWK.TTF"]),
    ("Selawik Light", ["SELAWKL.TTF"; 4]),
    ("Selawik Semilight", ["SELAWKSL.TTF"; 4]),
    ("Selawik Semibold", ["SELAWKSB.TTF"; 4]),
    ("Selawik Bold", ["SELAWKB.TTF"; 4]),
    (
        "Inconsolata SemiExpanded",
        ["INCONSOLATA-SEMIEXPANDED.TTF", "INCONSOLATA-SEMIEXPANDEDBOLD.TTF", "INCONSOLATA-SEMIEXPANDEDBOLD.TTF", "INCONSOLATA-SEMIEXPANDED.TTF"],
    ),
    ("DejaVu Sans", ["DEJAVUSANS.TTF", "DEJAVUSANS-BOLD.TTF", "DEJAVUSANS-BOLDOBLIQUE.TTF", "DEJAVUSANS-OBLIQUE.TTF"]),
    ("DejaVu Sans Mono", ["DEJAVUSANSMONO.TTF", "DEJAVUSANSMONO-BOLD.TTF", "DEJAVUSANSMONO-BOLDOBLIQUE.TTF", "DEJAVUSANSMONO-OBLIQUE.TTF"]),
    ("Droid Sans Fallback", ["DROIDSANSFALLBACKFULL.TTF"; 4]),
    ("NanumGothic", ["NANUMGOTHIC-REGULAR.TTF"; 4]),
    ("Noto Emoji", ["NOTOEMOJI-REGULAR.TTF"; 4]),
    ("Tahoma", ["TAHOMA.TTF", "TAHOMABD.TTF", "TAHOMABD.TTF", "TAHOMA.TTF"]),
    ("Symbol", ["SYMBOL.TTF"; 4]),
    ("Wingdings", ["WINGDING.TTF"; 4]),
];

/// The file of OTW's set for a style of the Windows family `family`. None
/// for the icon fonts, whose stand-in OTW carries itself: it is no file.
fn file_of(family: &str, bold: bool, italic: bool) -> Option<&'static str> {
    let files = |name: &str| FILES.iter().find(|(n, _)| *n == name).map(|(_, files)| files);
    let stand_in = || ALIASES.iter().find(|(name, _)| *name == family).and_then(|(_, targets)| files(targets[0]));
    let place = match (bold, italic) {
        (false, false) => 0,
        (true, false) => 1,
        (true, true) => 2,
        (false, true) => 3,
    };
    files(family).or_else(stand_in).map(|files| files[place])
}

/// The Fonts key's values for OTW's own fonts: a value's name, and the
/// bare name of a file of the fonts folder.
pub fn own_values() -> Vec<(String, &'static str)> {
    truetype_styles().into_iter().filter_map(|style| Some((format!("{} (TrueType)", style.full), file_of(style.family, style.bold, style.italic)?))).collect()
}
