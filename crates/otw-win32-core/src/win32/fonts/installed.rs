//! Fonts a user or a program installed (#2445), beside OTW's own set.
//!
//! As on Windows 10 and later (measured: scripts/windows-oracle/
//! fontinst2445.c): a font installed for the user is a file in
//! `%LOCALAPPDATA%\Microsoft\Windows\Fonts` and a value of
//! `HKCU\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts` named after
//! the font's full name, "Carlito Italic (TrueType)", holding the file's
//! full path (the file keeps its name, or gets `_0` after it when
//! another font's file has it);
//! one installed for everyone is a file in `C:\WINDOWS\Fonts` and a
//! value of the same key under HKLM holding the bare file name. Both
//! keys are read when OTW starts and when a user logs on ([`load`]), and
//! again when a program says the fonts changed (WM_FONTCHANGE,
//! [`program_told`]), so a font a setup program registered itself, or
//! copied into `C:\WINDOWS\Fonts`, is there too.
//!
//! Font files are untrusted: [`check`] reads a file's table directories
//! and names with every offset checked and refuses what is not a font
//! before anything is copied. OTW's own fonts (scripts/fonts.manifest)
//! cannot be replaced or removed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::path::PathBuf;

pub use super::limits::MAX_FONT_BYTES;
use super::{limits, live, name_string, FontDb};
use crate::win32::{crt, registry, unicode};

const FONTS_KEY: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts";
/// Where fonts for everyone are.
pub const MACHINE_FOLDER: &str = "C:\\WINDOWS\\Fonts";
pub const WM_FONTCHANGE: u32 = 0x001D;
const REG_SZ: u32 = 1;

/// Whom a font is installed for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The user alone: their own fonts folder and `HKEY_CURRENT_USER`.
    User,
    /// Everyone: `C:\WINDOWS\Fonts` and `HKEY_LOCAL_MACHINE`.
    Machine,
}

/// The user fonts are installed for: their registry key
/// (`HKEY_USERS\<SID>`) and their `%LOCALAPPDATA%`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub hkcu: String,
    pub local: String,
}

impl User {
    /// The user's own fonts folder.
    pub fn folder(&self) -> String {
        format!("{}\\Microsoft\\Windows\\Fonts", self.local.trim_end_matches('\\'))
    }

    fn key(&self) -> String {
        format!("{}\\{FONTS_KEY}", self.hkcu)
    }
}

fn machine_key() -> String {
    format!("HKEY_LOCAL_MACHINE\\{FONTS_KEY}")
}

/// Why a font was not installed or removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Larger than [`MAX_FONT_BYTES`].
    TooBig,
    /// Not a TrueType or OpenType font file at all.
    NotAFont,
    /// A font file cut short or with a table outside it.
    Damaged,
    /// A font without a table every font has (`name`, `cmap`, `head`).
    MissingTable(&'static str),
    /// A font that does not say what it is called.
    NoName,
    /// A file name that is not one (a path, a device, another type).
    BadFileName,
    /// The same font is installed: its name. Asked again with `replace`,
    /// it takes the other's place.
    Exists(String),
    /// One of OTW's own fonts: its name.
    BuiltIn(String),
    /// The file or folder could not be written.
    CannotWrite,
    /// Not an installed font.
    NotInstalled,
}

impl Refusal {
    /// What the user is told.
    pub fn message(&self) -> String {
        match self {
            Self::TooBig => "This file is too big to be a font (more than 64 MB).".into(),
            Self::NotAFont => "This file is not a TrueType or OpenType font.".into(),
            Self::Damaged => "This font file is damaged: part of it is missing.".into(),
            Self::MissingTable(table) => format!("This font file is damaged: it has no '{table}' table."),
            Self::NoName => "This font does not say what it is called.".into(),
            Self::BadFileName => "A font file's name must end in .ttf, .ttc or .otf.".into(),
            Self::Exists(name) => format!("{name} is already installed."),
            Self::BuiltIn(name) => format!("{name} is one of OTW's own fonts and cannot be changed."),
            Self::CannotWrite => "The font could not be copied to the fonts folder.".into(),
            Self::NotInstalled => "This font is not installed.".into(),
        }
    }
}

/// What a font file's face says about itself (its `name` table).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Names {
    pub family: String,
    pub style: String,
    pub full: String,
    pub version: String,
    pub copyright: String,
}

/// A font file that passed [`check`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    /// Its faces (one, or a collection's).
    pub faces: Vec<Names>,
    /// PostScript outlines (`OTTO`), not TrueType ones.
    pub postscript: bool,
    /// Whether OTW draws it (it lists at least one face of it).
    pub drawable: bool,
}

impl Checked {
    /// The name of its registry value, as Windows' own installer writes
    /// it (measured, fontinst2445.c): each face's full name (name 4:
    /// "Carlito Regular", "Liberation Sans", "DejaVu Sans" whose style
    /// is Book), a collection's joined by " & " ("Gelasio Regular &
    /// Gelasio Bold"), then " (TrueType)". Not measured: " (OpenType)"
    /// for PostScript outlines (OTW had no such font for a runner to
    /// install then).
    pub fn value_name(&self) -> String {
        let names: Vec<&str> = self.faces.iter().map(|f| f.full.as_str()).collect();
        format!("{} ({})", names.join(" & "), if self.postscript { "OpenType" } else { "TrueType" })
    }

    /// The font's name for the user: its faces' full names.
    pub fn title(&self) -> String {
        self.faces.iter().map(|f| f.full.as_str()).collect::<Vec<_>>().join(" & ")
    }
}

/// Whether `bytes` are a font file OTW installs: an sfnt (TrueType or
/// OpenType) or a collection of them, each face's table directory and
/// tables inside the file (`limits::sound`, which every font read
/// passes), with `name`, `cmap` and `head` tables and a family name.
/// Nothing is drawn and no outline is read; no offset or count of the
/// file is trusted.
pub fn check(bytes: &[u8]) -> Result<Checked, Refusal> {
    let sound = limits::sound(bytes)?;
    let postscript = sound.iter().any(|face| face.postscript);
    let mut faces = Vec::new();
    let mut drawable = false;
    for (index, limits::SoundFace { offset, .. }) in sound.into_iter().enumerate() {
        let tables = super::table_directory(bytes, offset);
        let table = |tag: &'static str| tables.get(tag.as_bytes()).copied().ok_or(Refusal::MissingTable(tag));
        let name = table("name")?;
        table("cmap")?;
        if name.1 < 6 {
            return Err(Refusal::Damaged);
        }
        let text = |id: u16| name_string(bytes, name, id).map(|t| t.trim().to_string()).filter(|t| !t.is_empty() && !t.contains(['\\', '\0']));
        let Some(family) = text(1).or_else(|| text(16)) else { return Err(Refusal::NoName) };
        let style = text(2).or_else(|| text(17)).unwrap_or_else(|| "Regular".into());
        let full = text(4).unwrap_or_else(|| if style.eq_ignore_ascii_case("Regular") { family.clone() } else { format!("{family} {style}") });
        faces.push(Names { family, style, full, version: text(5).unwrap_or_default(), copyright: text(0).unwrap_or_default() });
        drawable |= super::describe(bytes, 0, offset, index as u32).is_some();
    }
    Ok(Checked { faces, postscript, drawable })
}

/// The file name a font is kept under: `name`'s last part, when it is a
/// plain file name ending in .ttf, .ttc or .otf.
pub fn file_name(name: &str) -> Result<String, Refusal> {
    let last = name.rsplit(['\\', '/', ':']).next().unwrap_or_default().trim();
    let (stem, extension) = last.rsplit_once('.').ok_or(Refusal::BadFileName)?;
    let font = ["ttf", "ttc", "otf"].iter().any(|e| extension.eq_ignore_ascii_case(e));
    let plain = !stem.is_empty() && stem != "." && !stem.ends_with([' ', '.']) && last.len() <= 120 && !last.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c));
    const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "COM", "LPT"];
    let device = DEVICES.iter().any(|d| {
        let first = stem.split('.').next().unwrap_or_default();
        first.eq_ignore_ascii_case(d) || (matches!(*d, "COM" | "LPT") && first.len() == 4 && first.get(..3).is_some_and(|port| port.eq_ignore_ascii_case(d)) && first.as_bytes()[3].is_ascii_digit())
    });
    if font && plain && !device {
        Ok(last.to_string())
    } else {
        Err(Refusal::BadFileName)
    }
}

/// OTW's own font files (scripts/fonts.manifest), upper case.
fn shipped() -> &'static [String] {
    static SHIPPED: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    SHIPPED.get_or_init(|| {
        include_str!("../../../../../scripts/fonts.manifest")
            .lines()
            .filter_map(|line| {
                let fields: Vec<&str> = line.split('|').map(str::trim).collect();
                (fields.len() >= 4 && fields[0] == "font").then(|| fields[3].to_uppercase())
            })
            .collect()
    })
}

/// Whether file `file` of `db` is one of OTW's own fonts: the ones it
/// carries itself and the files of its set in the folders it reads at
/// its start.
pub fn built_in(db: &FontDb, file: usize) -> bool {
    let Some(info) = db.files.get(file) else { return false };
    let name = info.path.file_name().map(|n| n.to_string_lossy().to_uppercase()).unwrap_or_default();
    info.embedded.is_some() || info.path.as_os_str().is_empty() || (shipped().contains(&name) && super::is_in_font_dirs(&info.path))
}

/// The GDI families (name 1) of the fonts in `db` that are not OTW's
/// own: what font enumeration lists beside Windows' families.
pub fn families(db: &FontDb) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for face in db.faces.iter().filter(|f| !f.win_family.is_empty() && !built_in(db, f.file)) {
        if !out.iter().any(|n| n.eq_ignore_ascii_case(&face.win_family)) {
            out.push(face.win_family.clone());
        }
    }
    out
}

/// The path a program sees file `file` of the system's fonts at: OTW's
/// own in the fonts folder, an installed one where it is (a user's own
/// in their profile, one a program registered in that program's folder,
/// #2475).
pub fn guest_path(db: &FontDb, file: usize) -> Option<String> {
    let info = db.files.get(file)?;
    let own = if of_the_start(db, file) { None } else { crt::guest_path_of(&info.path) };
    Some(own.map_or_else(|| format!("C:\\WINDOWS\\FONTS\\{}", info.guest_name), |path| String::from_utf8_lossy(&path).into_owned()))
}

/// The file of the system's fonts at the guest path `guest`, which is
/// `host` on the host: the inverse of [`guest_path`]. OTW's own are found
/// by their names alone, whatever folder the program says they are in.
pub fn file_at(db: &FontDb, guest: &str, host: Option<&std::path::Path>) -> Option<usize> {
    let name = guest.rsplit(['\\', '/']).next().unwrap_or_default();
    let there = |file: &usize| host.is_some_and(|host| db.files[*file].embedded.is_none() && db.files[*file].path.as_path() == host);
    let named = |file: &usize| of_the_start(db, *file) && db.files[*file].guest_name.eq_ignore_ascii_case(name);
    let find = |is: &dyn Fn(&usize) -> bool| (0..db.files.len()).find(|file| is(file) && db.has_file(*file));
    find(&there).or_else(|| find(&named))
}

/// The user a process runs as: where their fonts are.
fn user_of(ctx: &crate::win32::ApiContext) -> User {
    User { hkcu: "HKEY_CURRENT_USER".into(), local: crate::win32::env::get(ctx, "LOCALAPPDATA").unwrap_or_default() }
}

/// The installed fonts for a program run with no shell before it
/// (`otw-vm --run`), read as the shell reads them at its start: everyone's
/// and those of the program's user. Whether there are any.
pub fn load_for(ctx: &crate::win32::ApiContext) -> bool {
    load(Some(&user_of(ctx)), false)
}

/// Whether `db` has file `file` from its start, not from [`load`].
fn of_the_start(db: &FontDb, file: usize) -> bool {
    db.files.get(file).is_some_and(|f| f.embedded.is_some() || f.path.as_os_str().is_empty() || super::is_in_font_dirs(&f.path))
}

fn host(guest: &str) -> Option<PathBuf> {
    crt::host_path(unicode::string_to_ansi(guest).as_slice())
}

fn same_path(a: &str, b: &str) -> bool {
    a.replace('/', "\\").eq_ignore_ascii_case(&b.replace('/', "\\"))
}

/// A font named in the registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registered {
    pub scope: Scope,
    /// The value's name: "Carlito Italic (TrueType)".
    pub value: String,
    /// The font file's full path.
    pub path: String,
}

/// The TrueType and OpenType fonts the registry names: everyone's, then
/// `user`'s. A bare file name is a file of `C:\WINDOWS\Fonts`. The values
/// OTW has there for its own fonts (`own_values`, #2803) are left out:
/// they are not installed fonts.
pub fn registered(user: Option<&User>) -> Vec<Registered> {
    let own = super::own_values();
    let own = &own;
    let read = |key: String, scope: Scope| {
        registry::values(&key).into_iter().filter(|(_, kind, _)| *kind == REG_SZ).filter_map(move |(value, _, data)| {
            let file = unicode::ansi_to_string(&data);
            let file = file.trim_end_matches('\0').trim();
            file_name(file).ok()?;
            if own.iter().any(|(name, its)| name.eq_ignore_ascii_case(&value) && its.eq_ignore_ascii_case(file)) {
                return None;
            }
            let path = if file.contains(['\\', '/']) { file.to_string() } else { format!("{MACHINE_FOLDER}\\{file}") };
            Some(Registered { scope, value, path })
        })
    };
    let mut out: Vec<Registered> = read(machine_key(), Scope::Machine).collect();
    if let Some(user) = user {
        out.extend(read(user.key(), Scope::User));
    }
    out
}

/// The font files of the drive's own `C:\WINDOWS\Fonts` (a program's
/// setup copied them there), as host paths.
fn machine_folder_files() -> Vec<PathBuf> {
    let Some(folder) = host(MACHINE_FOLDER) else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(&folder) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| file_name(&n.to_string_lossy()).is_ok())).collect();
    files.sort();
    files
}

/// Make the fonts in use those the registry names (everyone's and
/// `user`'s) and the files of `C:\WINDOWS\Fonts`, beside OTW's own: at
/// the start and when a user logs on. With `only_more` (a program said
/// the fonts changed) nothing another user or the start brought is taken
/// out, only fonts whose files are gone. Whether anything changed.
pub fn load(user: Option<&User>, only_more: bool) -> bool {
    let db = super::db();
    let mut wanted: Vec<PathBuf> = registered(user).iter().filter_map(|r| host(&r.path)).collect();
    wanted.extend(machine_folder_files());
    let gone: Vec<PathBuf> = (0..db.files.len())
        .filter(|&file| db.has_file(file) && !of_the_start(db, file))
        .map(|file| db.files[file].path.clone())
        .filter(|path| if only_more { std::fs::metadata(path).is_err() } else { !wanted.contains(path) })
        .collect();
    live::change(&wanted, &gone)
}

/// A program said the fonts changed (WM_FONTCHANGE to every window): the
/// fonts it registered or copied into `C:\WINDOWS\Fonts` are read, for
/// every program. `user` is the program's.
pub fn program_told(user: Option<&User>) -> bool {
    load(user, true)
}

/// A program sent `message` to every window: when it is WM_FONTCHANGE,
/// [`program_told`] for the program's user.
pub fn program_broadcast(ctx: &crate::win32::ApiContext, message: u32) {
    if message == WM_FONTCHANGE {
        program_told(Some(&user_of(ctx)));
    }
}

/// A font installed: its registry value's name and its file's path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub value: String,
    pub path: String,
    /// Whether OTW draws it (one it cannot draw, such as a font of
    /// bitmaps without outlines, is installed all the same, for programs
    /// that draw it themselves).
    pub drawable: bool,
}

/// Install the font file `bytes`, called `name` where it came from, for
/// `user` or for everyone: checked ([`check`]), copied into the fonts
/// folder, named in the registry, in use at once and programs told. The
/// same font installed already (its value's name, in either key) is
/// refused with [`Refusal::Exists`] unless `replace`; one of OTW's own
/// always.
pub fn install(name: &str, bytes: &[u8], scope: Scope, user: &User, replace: bool) -> Result<Installed, Refusal> {
    let checked = check(bytes)?;
    let file = file_name(name)?;
    let value = checked.value_name();
    let db = super::db();
    let own = |face: &Names| {
        db.faces.iter().any(|f| built_in(db, f.file) && !f.family.is_empty() && f.full_name.eq_ignore_ascii_case(&face.full))
    };
    if let Some(face) = checked.faces.iter().find(|f| own(f)) {
        return Err(Refusal::BuiltIn(face.full.clone()));
    }
    let before: Vec<Registered> = registered(Some(user)).into_iter().filter(|r| r.value.eq_ignore_ascii_case(&value)).collect();
    if !before.is_empty() && !replace {
        return Err(Refusal::Exists(checked.title()));
    }
    let mut gone = Vec::new();
    for old in &before {
        gone.extend(unregister(old, user));
    }
    let folder = match scope {
        Scope::User => user.folder(),
        Scope::Machine => MACHINE_FOLDER.to_string(),
    };
    // Another font's file of the same name stays: this one gets `_0`
    // after its name, as on Windows (measured: `otw2445user_0.ttf`).
    let (stem, extension) = file.rsplit_once('.').expect("checked");
    let free = |name: &String| host(&format!("{folder}\\{name}")).is_some_and(|p| !p.exists());
    let Some(file) = (0..1000).map(|n| if n == 0 { file.clone() } else { format!("{stem}_{}.{extension}", n - 1) }).find(free) else {
        return Err(Refusal::CannotWrite);
    };
    let path = format!("{folder}\\{file}");
    let Some(target) = crt::host_path_to_write(unicode::string_to_ansi(&path).as_slice()) else { return Err(Refusal::CannotWrite) };
    if let Some(parent) = target.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::write(&target, bytes).is_err() {
        return Err(Refusal::CannotWrite);
    }
    let (key, data) = match scope {
        Scope::User => (user.key(), path.clone()),
        Scope::Machine => (machine_key(), file),
    };
    registry::set(&key, &value, REG_SZ, &unicode::string_to_ansi(&data));
    registry::flush();
    live::change(&[target], &gone);
    tell_programs();
    Ok(Installed { value, path, drawable: checked.drawable })
}

/// Take a font out of the registry and delete its file where it is in a
/// fonts folder (a font registered where a program keeps it stays a
/// file). The host paths no longer fonts.
fn unregister(font: &Registered, user: &User) -> Vec<PathBuf> {
    let key = match font.scope {
        Scope::User => user.key(),
        Scope::Machine => machine_key(),
    };
    registry::delete_value(&key, &font.value);
    // An Arial installed for everyone had the name of OTW's stand-in,
    // which has it back.
    if font.scope == Scope::Machine {
        if let Some((value, file)) = super::own_values().into_iter().find(|(value, _)| value.eq_ignore_ascii_case(&font.value)) {
            registry::set(&key, &value, REG_SZ, file.as_bytes());
        }
    }
    let Some(path) = host(&font.path) else { return Vec::new() };
    let folder = font.path.rsplit_once(['\\', '/']).map_or("", |(folder, _)| folder);
    if same_path(folder, MACHINE_FOLDER) || same_path(folder, &user.folder()) {
        let _ = std::fs::remove_file(&path);
    }
    vec![path]
}

/// Remove the installed font whose file is `path` (a full path): out of
/// the registry (both keys), its file deleted, out of use at once and
/// programs told. One of OTW's own is refused.
pub fn remove(path: &str, user: &User) -> Result<(), Refusal> {
    let db = super::db();
    let target = host(path).ok_or(Refusal::NotInstalled)?;
    let file = (0..db.files.len()).find(|&i| db.has_file(i) && db.files[i].path == target);
    let name = path.rsplit(['\\', '/']).next().unwrap_or_default();
    let in_machine_folder = path.rsplit_once(['\\', '/']).is_some_and(|(folder, _)| same_path(folder, MACHINE_FOLDER));
    if file.is_some_and(|file| built_in(db, file)) || (in_machine_folder && shipped().contains(&name.to_uppercase())) {
        return Err(Refusal::BuiltIn(name.to_string()));
    }
    let named: Vec<Registered> = registered(Some(user)).into_iter().filter(|r| same_path(&r.path, path)).collect();
    let mut gone = Vec::new();
    for font in &named {
        gone.extend(unregister(font, user));
    }
    if named.is_empty() {
        // A file a program copied into the fonts folder, in no key.
        if !(in_machine_folder && file.is_some()) {
            return Err(Refusal::NotInstalled);
        }
        let _ = std::fs::remove_file(&target);
        gone.push(target);
    }
    registry::flush();
    live::change(&[], &gone);
    tell_programs();
    Ok(())
}

/// Where a family of the list is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// One of OTW's own.
    BuiltIn,
    /// Installed for the user.
    ForUser,
    /// Installed for everyone.
    ForEveryone,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::BuiltIn => "Built in",
            Self::ForUser => "Installed for me",
            Self::ForEveryone => "Installed for everyone",
        }
    }
}

/// A family of the fonts list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub family: String,
    pub state: State,
    /// Its faces in the database, regular first; none for a font OTW
    /// does not draw (it has no preview).
    pub faces: Vec<usize>,
    /// The installed files it comes from (full paths): what Remove
    /// removes. None for a built-in family.
    pub files: Vec<String>,
}

/// The font families for the Settings page, by name: OTW's own, those
/// installed for everyone and those installed for `user`. A Windows name
/// a font only stands in for (Arial) is not listed.
pub fn list(db: &FontDb, user: Option<&User>) -> Vec<Listed> {
    let named: Vec<(Registered, Option<PathBuf>)> = registered(user).into_iter().map(|r| { let at = host(&r.path); (r, at) }).collect();
    let mut out: Vec<Listed> = Vec::new();
    let mut used: Vec<usize> = Vec::new();
    for family in &db.families {
        let mut faces: Vec<usize> = family.faces.iter().copied().filter(|&i| db.faces[i].family.eq_ignore_ascii_case(&family.name)).collect();
        if faces.is_empty() || family.name == "OTW Caption Icons" {
            continue;
        }
        faces.sort_by_key(|&i| (db.faces[i].style != 0, db.faces[i].weight.abs_diff(400), db.faces[i].stretch.abs_diff(5)));
        let mut state = State::BuiltIn;
        let mut files = Vec::new();
        let mut seen = Vec::new();
        for &face in &faces {
            let file = db.faces[face].file;
            if seen.contains(&file) || built_in(db, file) {
                continue;
            }
            seen.push(file);
            let info = &db.files[file];
            let (scope, path) = match named.iter().position(|(_, at)| at.as_ref() == Some(&info.path)) {
                Some(index) => {
                    used.push(index);
                    (named[index].0.scope, named[index].0.path.clone())
                }
                None => (Scope::Machine, format!("{MACHINE_FOLDER}\\{}", info.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())),
            };
            if scope == Scope::User || state == State::BuiltIn {
                state = if scope == Scope::User { State::ForUser } else { State::ForEveryone };
            }
            files.push(path);
        }
        out.push(Listed { family: family.name.clone(), state, faces, files });
    }
    // Registered fonts OTW does not draw.
    for (index, (font, at)) in named.iter().enumerate() {
        let known = at.as_ref().is_some_and(|at| (0..db.files.len()).any(|i| db.has_file(i) && db.files[i].path == *at));
        if used.contains(&index) || known || at.as_ref().is_none_or(|at| !at.exists()) {
            continue;
        }
        let family = font.value.rsplit_once(" (").map_or(font.value.as_str(), |(name, _)| name).to_string();
        let state = if font.scope == Scope::User { State::ForUser } else { State::ForEveryone };
        out.push(Listed { family, state, faces: Vec::new(), files: vec![font.path.clone()] });
    }
    out.sort_by_key(|f| f.family.to_lowercase());
    out
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static TEST_BROADCASTS: core::cell::Cell<u32> = const { core::cell::Cell::new(0) };
}

/// How many times this thread's unit test told programs the fonts
/// changed.
#[cfg(any(test, feature = "testing"))]
pub fn test_broadcasts() -> u32 {
    TEST_BROADCASTS.with(core::cell::Cell::get)
}

/// WM_FONTCHANGE for each of `targets` (a top-level window and its
/// process), as a notification: nobody is waited for.
pub fn change_messages(targets: &[(u32, u32)]) -> Vec<(u32, crate::win32::xmsg::Message)> {
    use crate::win32::xmsg;
    targets
        .iter()
        .map(|&(hwnd, pid)| {
            (pid, xmsg::Message { id: 0, high: (0, 0), from: 0, thread: 0, hwnd, message: WM_FONTCHANGE, wparam: 0, lparam: 0, wide: true, kind: xmsg::Kind::Notify, data: None })
        })
        .collect()
}

/// Tell every running program's top-level windows that the fonts changed
/// (WM_FONTCHANGE), as Windows' installer does.
pub fn tell_programs() {
    use crate::win32::{kobj, xmsg};
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_BROADCASTS.with(|b| b.set(b.get() + 1));
    }
    let targets = kobj::with(|k| k.broadcast_targets(0, false));
    for (pid, message) in change_messages(&targets) {
        xmsg::deliver_to(pid, message);
    }
}

/// Font files made in test code.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    /// A font file of one face called `family` `style` ("Regular",
    /// "Bold", "Italic"): two glyphs, the missing one and a triangle for
    /// "A", 1000 units an em. With `postscript`, an `OTTO` file with the
    /// same triangle in a `CFF ` table; without the tables of `omit`.
    pub fn font(family: &str, style: &str, postscript: bool, omit: &[&str]) -> Vec<u8> {
        let be = |values: &[u16]| values.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
        let mac_style = u16::from(style.contains("Bold")) | u16::from(style.contains("Italic")) << 1;
        let mut head = be(&[1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 0x000B, 1000]);
        head.extend_from_slice(&[0; 16]);
        head.extend(be(&[0, 0, 500, 700, mac_style, 8, 2, 0, 0]));
        let mut hhea = be(&[1, 0, 800, (-200i16) as u16, 0, 600, 0, 0, 500, 1, 0, 0]);
        hhea.extend(be(&[0, 0, 0, 0, 0, 2]));
        let mut maxp = be(&[1, 0, 2, 3, 1, 0, 0, 1]);
        maxp.resize(32, 0);
        let hmtx = be(&[600, 0, 600, 50]);
        let mut glyf = be(&[1, 50, 0, 500, 700, 2, 0]);
        glyf.extend_from_slice(&[1, 1, 1]);
        glyf.extend(be(&[50, 450, (-225i16) as u16, 0, 0, 700]));
        glyf.push(0);
        let loca = be(&[0, 0, (glyf.len() / 2) as u16]);
        let mut cmap = be(&[0, 1, 3, 1, 0, 12]);
        cmap.extend(be(&[4, 32, 0, 4, 4, 1, 0, 0x41, 0xFFFF, 0, 0x41, 0xFFFF, 1u16.wrapping_sub(0x41), 1, 0, 0]));
        let full = if style == "Regular" { family.to_string() } else { format!("{family} {style}") };
        let strings: [(u16, String); 6] =
            [(0, "Made in a test".into()), (1, family.into()), (2, style.into()), (4, full.clone()), (5, "Version 1.0".into()), (6, full.replace(' ', ""))];
        let mut name = be(&[0, strings.len() as u16, (6 + 12 * strings.len()) as u16]);
        let mut text = Vec::new();
        for (id, string) in &strings {
            let units: Vec<u8> = string.encode_utf16().flat_map(u16::to_be_bytes).collect();
            name.extend(be(&[3, 1, 0x409, *id, units.len() as u16, text.len() as u16]));
            text.extend(units);
        }
        name.extend(text);
        let mut tables: Vec<(&str, Vec<u8>)> = vec![("cmap", cmap), ("head", head), ("hhea", hhea), ("hmtx", hmtx), ("maxp", maxp), ("name", name)];
        if postscript {
            use crate::win32::fonts::cff::build::{cff, charstring, Dict, Spec};
            let glyphs = vec![charstring("endchar"), charstring("50 0 rmoveto 450 hlineto -225 700 rlineto endchar")];
            tables.insert(0, ("CFF ", cff(&Spec { glyphs, fonts: vec![Dict { default_width: 600, ..Dict::default() }], ..Spec::default() })));
        } else {
            tables.insert(1, ("glyf", glyf));
            tables.insert(5, ("loca", loca));
        }
        tables.retain(|(tag, _)| !omit.contains(tag));
        let tables: Vec<(String, Vec<u8>)> = tables.into_iter().map(|(tag, table)| (tag.to_string(), table)).collect();
        assemble(if postscript { b"OTTO" } else { &[0, 1, 0, 0] }, &tables)
    }

    /// `font`'s table `tag`.
    pub fn table(font: &[u8], tag: &str) -> Vec<u8> {
        tables(font).into_iter().find(|(t, _)| t == tag).expect("a table of the font").1
    }

    /// `font` (of one face) with `new`'s tables in the place of its own
    /// of those tags, or beside them.
    pub fn with_tables(font: &[u8], new: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut all = tables(font);
        for (tag, table) in new {
            all.retain(|(t, _)| t != tag);
            all.push((tag.to_string(), table.clone()));
        }
        all.sort();
        assemble(&font[..4], &all)
    }

    fn tables(font: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut found: Vec<(String, Vec<u8>)> = crate::win32::fonts::table_directory(font, 0)
            .into_iter()
            .map(|(tag, (at, length))| (String::from_utf8_lossy(&tag).into_owned(), font[at..at + length].to_vec()))
            .collect();
        found.sort();
        found
    }

    /// A font file of these tables.
    fn assemble(version: &[u8], tables: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut out = version.to_vec();
        out.extend_from_slice(&(tables.len() as u16).to_be_bytes());
        out.extend_from_slice(&[0; 6]);
        let mut at = 12 + 16 * tables.len();
        let mut body = Vec::new();
        for (tag, table) in tables {
            out.extend_from_slice(tag.as_bytes());
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&(at as u32).to_be_bytes());
            out.extend_from_slice(&(table.len() as u32).to_be_bytes());
            body.extend_from_slice(table);
            body.resize(body.len() + (4 - table.len() % 4) % 4, 0);
            at = 12 + 16 * tables.len() + body.len();
        }
        out.extend(body);
        out
    }

    /// Font files as one collection (their tables kept, at new places).
    pub fn collection(fonts: &[Vec<u8>]) -> Vec<u8> {
        let be32 = |data: &[u8], at: usize| u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize;
        let mut out = b"ttcf\0\x01\0\0".to_vec();
        out.extend_from_slice(&(fonts.len() as u32).to_be_bytes());
        let mut at = 12 + 4 * fonts.len();
        for font in fonts {
            out.extend_from_slice(&(at as u32).to_be_bytes());
            at += font.len();
        }
        let mut base = 12 + 4 * fonts.len();
        for font in fonts {
            let mut font = font.clone();
            let count = u16::from_be_bytes([font[4], font[5]]) as usize;
            for record in 0..count {
                let place = 12 + record * 16 + 8;
                let moved = (be32(&font, place) + base) as u32;
                font[place..place + 4].copy_from_slice(&moved.to_be_bytes());
            }
            base += font.len();
            out.extend(font);
        }
        out
    }
}
