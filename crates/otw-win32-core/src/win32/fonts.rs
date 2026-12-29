//! TrueType fonts (OTW's own set: C:\WINDOWS\FONTS on bare metal, `fonts/`
//! on a host, or the folders OTW_FONT_DIRS names): a font
//! database of families and faces built from the files' tables, glyph
//! lookup and metrics, outlines, and a rasteriser — what DirectWrite
//! (`win32::dwrite`) serves to programs. OpenType fonts with CFF outlines
//! (`.otf`) are read by `cff` and drawn through the same outlines (#2443);
//! collections (`.ttc`, `.otc`) are included face by face.
//!
//! Inside the guest the files appear as `C:\WINDOWS\FONTS\<name>`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

pub mod cff;
mod files;
#[cfg(test)]
mod files_tests;
mod index;
#[cfg(test)]
mod hostile_tests;
pub mod installed;
#[cfg(test)]
mod installed_tests;
pub mod limits;
mod live;
#[cfg(any(test, feature = "testing"))]
pub use live::forget_changes;
pub use live::{change, generation};
mod names;
#[cfg(test)]
mod names_tests;
mod own_values;
#[cfg(test)]
mod own_values_tests;
pub use files::{Disk, FontFiles};
pub use names::name_table_with_families;
pub use own_values::own_values;
use index::Stamp;
use limits::Trace;

#[derive(Debug)]
pub struct FontFile {
    pub path: PathBuf,
    /// The file's name in the guest's fonts folder.
    pub guest_name: String,
    pub size: u64,
    /// A font OTW carries itself (no host file).
    pub embedded: Option<&'static [u8]>,
}

/// OTW's own stand-in for the icon fonts Windows draws caption buttons
/// with (built by `scripts/build-caption-font.py`).
static CAPTION_FONT: &[u8] = include_bytes!("../../../../binaries/fonts/OTWCAPTION.TTF");

#[derive(Clone, Debug, Default)]
pub struct Face {
    pub file: usize,
    pub index: u32,
    pub family: String,
    pub face_name: String,
    pub full_name: String,
    pub postscript: String,
    pub win_family: String,
    pub win_subfamily: String,
    pub weight: u32,
    pub stretch: u32,
    /// 0 normal, 1 oblique, 2 italic.
    pub style: u32,
    pub symbol: bool,
    pub units_per_em: u16,
    /// DirectWrite's ascent and descent (see `describe`).
    pub ascent: u16,
    pub descent: u16,
    /// The OS/2 Windows ascent and descent (GDI's cell), else hhea's.
    pub win_ascent: u16,
    pub win_descent: u16,
    pub line_gap: i16,
    pub cap_height: u16,
    pub x_height: u16,
    pub underline_position: i16,
    pub underline_thickness: u16,
    pub strikeout_position: i16,
    pub strikeout_thickness: u16,
    pub glyph_count: u16,
    /// A variable font's named instance other than its default one
    /// (#392): its axis values, user units, one per `fvar` axis (none
    /// for the default instance and a font that does not vary).
    pub instance: Vec<f32>,
}

#[derive(Clone, Debug)]
pub struct Family {
    pub name: String,
    pub faces: Vec<usize>,
}

pub struct FontDb {
    pub files: Vec<FontFile>,
    pub faces: Vec<Face>,
    pub families: Vec<Family>,
    data: Mutex<HashMap<usize, Arc<Vec<u8>>>>,
    parsed: Mutex<HashMap<usize, Arc<FaceData>>>,
    /// Where the files are read from.
    io: Arc<dyn FontFiles>,
    /// Tables read alone, of files not read whole (`table`).
    tables: Mutex<Tables>,
}

/// A table's place in its file and its bytes.
pub type Table = (usize, Arc<Vec<u8>>);

/// Tables read alone and the table directories they were found in, by
/// file and face index in it.
#[derive(Default)]
struct Tables {
    directories: HashMap<(usize, u32), Arc<HashMap<[u8; 4], (usize, usize)>>>,
    read: HashMap<(usize, u32, [u8; 4]), Option<Table>>,
}

/// The fonts, found once; after a font was installed or removed, the
/// database that took their place (`live`, #2445).
pub fn db() -> &'static FontDb {
    static DB: OnceLock<FontDb> = OnceLock::new();
    live::current().unwrap_or_else(|| DB.get_or_init(build))
}

fn font_dirs() -> Vec<PathBuf> {
    let named = std::env::var_os("OTW_FONT_DIRS").map(|dirs| std::env::split_paths(&dirs).collect());
    // This crate's unit tests read OTW's own set whatever the host's
    // environment names, as the runner does: the test program started by
    // itself on a build host (whose shell names DejaVu and Liberation),
    // not through scripts/cargo.sh, which drops the name, laid dialogs
    // out in the host's fonts, and three dialog-font tests failed (#878).
    // (And the unit tests of the crates above, #932: otw-vm's test
    // program started by itself drew 😀 as a box, with no Noto Emoji among
    // the host's fonts.)
    #[cfg(any(test, feature = "testing"))]
    let named: Option<Vec<PathBuf>> =
        named.filter(|_| !crate::unit_tests() || runner_keeps_font_dirs(std::env::var_os("OTW_HOST_FONT_DIRS").as_deref().and_then(|v| v.to_str())));
    font_dirs_for(named, own_fonts_dir())
}

/// Whether `host` is in (or under) one of the folders fonts are read
/// from. Nothing is read: asked on every file a program opens to write
/// (`crt::shown_only`).
pub fn is_in_font_dirs(host: &std::path::Path) -> bool {
    font_dirs().iter().any(|dir| host.starts_with(dir))
}

/// The folders fonts are read from: those OTW_FONT_DIRS names, else OTW's
/// own set. On a host that is `fonts/` beside the sources, the files bare
/// metal has in C:\WINDOWS\FONTS, and never the host's own fonts (#389:
/// a menu laid out in mini2's DejaVu and Liberation had its rows in other
/// places than on the Mac and bare metal, and clicks tuned on one host
/// missed on the other).
fn font_dirs_for(named: Option<Vec<PathBuf>>, own: PathBuf) -> Vec<PathBuf> {
    named.unwrap_or_else(|| vec![own])
}

/// Whether the runner (`otw-vm --run`) keeps an OTW_FONT_DIRS its
/// environment set, given OTW_HOST_FONT_DIRS: only when that is "1", as
/// `scripts/cargo.sh` does for tests. The build hosts' nix shell names
/// the host's DejaVu and Liberation alone there; a runner started in it
/// read those and none of OTW's set, so no Droid Sans Fallback to link
/// to, and every Chinese or Japanese character was a box (#774), while
/// the same program under `cargo.sh test` drew them.
pub fn runner_keeps_font_dirs(host_font_dirs: Option<&str>) -> bool {
    host_font_dirs == Some("1")
}

/// The font files under `dir`, in name order, with their sizes and write
/// times as the folder lists them (nothing of a file is read).
fn walk(dir: &std::path::Path, out: &mut Vec<(PathBuf, Stamp)>, depth: usize) {
    if depth > 8 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    // A link (a host's) is what it links to.
    let listed = |e: &std::fs::DirEntry| e.metadata().ok().filter(|m| !m.file_type().is_symlink()).or_else(|| std::fs::metadata(e.path()).ok());
    let mut entries: Vec<_> = entries.flatten().filter_map(|e| Some((e.path(), listed(&e)?))).collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (path, metadata) in entries {
        if metadata.is_dir() {
            walk(&path, out, depth + 1);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| ["ttf", "ttc", "otf", "otc"].iter().any(|kind| e.eq_ignore_ascii_case(kind)))
        {
            let written = metadata.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| (d.as_nanos() / 100) as u64);
            out.push((path, Stamp { size: metadata.len(), written }));
        }
    }
}

fn be16(data: &[u8], at: usize) -> u16 {
    data.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]])).unwrap_or(0)
}

fn be32(data: &[u8], at: usize) -> u32 {
    data.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0)
}

/// The tables of the face at `offset` (its table directory): tag → (offset, length).
pub(crate) fn table_directory(data: &[u8], offset: usize) -> HashMap<[u8; 4], (usize, usize)> {
    let count = be16(data, offset + 4) as usize;
    let mut tables = HashMap::new();
    for index in 0..count.min(64) {
        let at = offset + 12 + index * 16;
        let Some(tag) = data.get(at..at + 4) else { break };
        tables.insert([tag[0], tag[1], tag[2], tag[3]], (be32(data, at + 8) as usize, be32(data, at + 12) as usize));
    }
    tables
}

/// The best English name with this ID.
pub fn name_string(data: &[u8], table: (usize, usize), id: u16) -> Option<String> {
    let (at, _) = table;
    let count = be16(data, at + 2) as usize;
    let strings = at + be16(data, at + 4) as usize;
    let mut best: Option<(u32, String)> = None;
    for index in 0..count.min(limits::MAX_NAMES) {
        let record = at + 6 + index * 12;
        if record + 12 > data.len() {
            break;
        }
        let (platform, encoding, language, name_id) = (be16(data, record), be16(data, record + 2), be16(data, record + 4), be16(data, record + 6));
        if name_id != id {
            continue;
        }
        let (length, offset) = (be16(data, record + 8) as usize, be16(data, record + 10) as usize);
        let rank = match (platform, encoding) {
            (3, 1) | (3, 10) if language == 0x409 => 0,
            (3, 1) | (3, 10) => 2,
            (0, _) => 3,
            (1, 0) => if language == 0 { 1 } else { 4 },
            _ => continue,
        };
        if best.as_ref().is_some_and(|(r, _)| rank >= *r) {
            continue;
        }
        // (A record whose text is outside the file is passed over.)
        let Some(bytes) = data.get(strings + offset..strings + offset + length) else { continue };
        let text = if platform == 1 {
            bytes.iter().map(|&b| b as char).collect()
        } else {
            let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&units)
        };
        best = Some((rank, text));
    }
    best.map(|(_, t)| t)
}

pub(crate) fn describe(data: &[u8], file: usize, offset: usize, index: u32) -> Option<Face> {
    let tables = table_directory(data, offset);
    if !(tables.contains_key(b"glyf") && tables.contains_key(b"loca")) && !tables.contains_key(b"CFF ") && !tables.contains_key(b"CFF2") {
        return None; // no outlines OTW draws (a bitmap-only font)
    }
    let name = *tables.get(b"name")?;
    let head = tables.get(b"head")?.0;
    let hhea = tables.get(b"hhea")?.0;
    let maxp = tables.get(b"maxp")?.0;
    let named = |id: u16| name_string(data, name, id).map(limits::short_name);
    let win_family = named(1)?;
    let win_subfamily = named(2).unwrap_or_else(|| "Regular".into());
    let family = named(16).unwrap_or_else(|| win_family.clone());
    let face_name = named(17).unwrap_or_else(|| win_subfamily.clone());
    let full_name = named(4).unwrap_or_else(|| format!("{family} {face_name}"));
    let postscript = named(6).unwrap_or_else(|| full_name.replace(' ', ""));
    let units_per_em = be16(data, head + 18).max(16);
    let mut face = Face {
        file,
        index,
        family,
        face_name,
        full_name,
        postscript,
        win_family,
        win_subfamily,
        weight: 400,
        stretch: 5,
        style: 0,
        units_per_em,
        ascent: be16(data, hhea + 4),
        descent: (be16(data, hhea + 6) as i16).unsigned_abs(),
        win_ascent: be16(data, hhea + 4),
        win_descent: (be16(data, hhea + 6) as i16).unsigned_abs(),
        line_gap: be16(data, hhea + 8) as i16,
        glyph_count: be16(data, maxp + 4),
        // (The em is any 16 bits: seven of it, or it as a signed number,
        // do not fit in them, #2473.)
        underline_position: -((units_per_em / 10) as i16),
        underline_thickness: units_per_em / 20,
        strikeout_position: (units_per_em / 4) as i16,
        strikeout_thickness: units_per_em / 20,
        cap_height: (u32::from(units_per_em) * 7 / 10) as u16,
        x_height: units_per_em / 2,
        symbol: false,
        instance: Vec::new(),
    };
    if let Some(&(os2, length)) = tables.get(b"OS/2") {
        face.weight = (be16(data, os2 + 4) as u32).clamp(1, 999);
        face.stretch = (be16(data, os2 + 6) as u32).clamp(1, 9);
        let selection = be16(data, os2 + 62);
        face.style = if selection & 1 != 0 { 2 } else if selection & 0x200 != 0 { 1 } else { 0 };
        face.strikeout_thickness = be16(data, os2 + 26);
        face.strikeout_position = be16(data, os2 + 28) as i16;
        // DirectWrite uses the OS/2 Windows metrics for ascent and descent,
        // or the typographic ones of a font that asks for them
        // (USE_TYPO_METRICS: Inconsolata's Windows descent is half an em
        // deep, its line one em).
        let (win_ascent, win_descent) = (be16(data, os2 + 74), be16(data, os2 + 76));
        let (typo_ascent, typo_descent, typo_gap) = (be16(data, os2 + 68) as i16, be16(data, os2 + 70) as i16, be16(data, os2 + 72) as i16);
        if win_ascent != 0 {
            face.win_ascent = win_ascent;
            face.win_descent = win_descent;
        }
        if selection & 0x80 != 0 && typo_ascent > 0 && typo_descent <= 0 {
            face.ascent = typo_ascent as u16;
            face.descent = typo_descent.unsigned_abs();
            face.line_gap = typo_gap;
        } else if win_ascent != 0 {
            face.ascent = win_ascent;
            face.descent = win_descent;
        }
        if length >= 96 && be16(data, os2) >= 2 {
            face.x_height = be16(data, os2 + 86);
            face.cap_height = be16(data, os2 + 88);
        }
    } else {
        let mac_style = be16(data, head + 44);
        if mac_style & 1 != 0 {
            face.weight = 700;
        }
        if mac_style & 2 != 0 {
            face.style = 2;
        }
    }
    if let Some(&(post, _)) = tables.get(b"post") {
        face.underline_position = be16(data, post + 8) as i16;
        face.underline_thickness = be16(data, post + 10);
    }
    if let Some(&(cmap, _)) = tables.get(b"cmap") {
        let count = be16(data, cmap + 2) as usize;
        let mut unicode = false;
        let mut symbol = false;
        for record in 0..count {
            let at = cmap + 4 + record * 8;
            match (be16(data, at), be16(data, at + 2)) {
                (3, 0) => symbol = true,
                (3, 1) | (3, 10) | (0, _) => unicode = true,
                _ => {}
            }
        }
        face.symbol = symbol && !unicode;
        if !unicode && !symbol {
            return None;
        }
    }
    Some(face)
}

/// The faces of the font at `offset`: `describe`'s, then for a variable
/// font each named instance of `fvar` at other axis values than the
/// default's, as a face of its own (#392), as Windows lists Bahnschrift
/// Light and SemiBold beside Bahnschrift.
pub fn describe_all(data: &[u8], file: usize, offset: usize, index: u32) -> Vec<Face> {
    let Some(base) = describe(data, file, offset, index) else { return Vec::new() };
    let tables = table_directory(data, offset);
    // (A `CFF2` font is its default instance alone: `cff`.)
    let fvar = tables.get(b"fvar").filter(|_| !tables.contains_key(b"CFF2")).and_then(|&(at, length)| data.get(at..at + length)).unwrap_or_default();
    let axes = crate::win32::fontvar::axes(fvar);
    let defaults: Vec<f32> = axes.iter().map(|a| a.default).collect();
    let mut seen = vec![defaults];
    let mut faces = vec![base.clone()];
    for instance in crate::win32::fontvar::instances(fvar).into_iter().take(limits::MAX_INSTANCES) {
        if seen.contains(&instance.values) {
            continue;
        }
        let Some(&name) = tables.get(b"name") else { break };
        let named = |id: u16| name_string(data, name, id).map(limits::short_name);
        let Some(subfamily) = named(instance.name_id) else { continue };
        let mut face = vary(&base, data, &tables, &instance.values);
        let family = base.family.clone();
        face.full_name = if subfamily.eq_ignore_ascii_case("Regular") { family.clone() } else { format!("{family} {subfamily}") };
        face.postscript = instance.postscript_name_id.and_then(named).unwrap_or_else(|| {
            // The variations PostScript prefix (name 25), else the
            // family's part of the default's name.
            let prefix = named(25).unwrap_or_else(|| base.postscript.split('-').next().unwrap_or_default().to_string());
            format!("{prefix}-{}", subfamily.replace(' ', ""))
        });
        // GDI's names: the family alone for Regular, Italic, Bold and
        // Bold Italic, else the family with the instance's name and a
        // Regular (or Italic) style.
        let ribbi = ["Regular", "Italic", "Bold", "Bold Italic"].iter().any(|r| r.eq_ignore_ascii_case(&subfamily));
        (face.win_family, face.win_subfamily) = if ribbi {
            (base.win_family.clone(), subfamily.clone())
        } else if let Some(upright) = subfamily.strip_suffix(" Italic") {
            (format!("{family} {upright}"), "Italic".into())
        } else {
            (format!("{family} {subfamily}"), "Regular".into())
        };
        face.face_name = subfamily;
        face.family = family;
        seen.push(instance.values);
        faces.push(face);
    }
    faces
}

/// A face's description at other axis values `values` (user units, one
/// per axis) of its variable font: the weight, width and slant of the
/// `wght`, `wdth`, `ital` and `slnt` axes, and the font-wide metrics
/// `MVAR` varies (the ascent and descent DirectWrite and GDI use, the
/// x and cap heights, the underline and strikeout). Its names stay.
pub fn vary(face: &Face, data: &[u8], tables: &HashMap<[u8; 4], (usize, usize)>, values: &[f32]) -> Face {
    let table = |tag: &[u8; 4]| tables.get(tag).and_then(|&(at, length)| data.get(at..at + length));
    let axes = table(b"fvar").map(crate::win32::fontvar::axes).unwrap_or_default();
    let mut out = face.clone();
    if axes.is_empty() {
        return out;
    }
    let defaults: Vec<f32> = axes.iter().map(|a| a.default).collect();
    let values: Vec<f32> = axes.iter().enumerate().map(|(i, a)| values.get(i).copied().unwrap_or(a.default).clamp(a.min, a.max)).collect();
    out.instance = if values == defaults { Vec::new() } else { values.clone() };
    for (axis, &value) in axes.iter().zip(&values) {
        match &axis.tag {
            b"wght" => out.weight = value.round().clamp(1.0, 999.0) as u32,
            b"wdth" => out.stretch = crate::win32::fontvar::stretch_of_width(value),
            b"ital" if value >= 0.5 => out.style = 2,
            b"ital" if face.style == 2 => out.style = 0,
            b"slnt" if value != 0.0 && out.style == 0 => out.style = 1,
            _ => {}
        }
    }
    let Some(mvar) = table(b"MVAR") else { return out };
    let avar = table(b"avar");
    let from = crate::win32::fontvar::normalize(&axes, avar, if face.instance.is_empty() { &defaults } else { &face.instance });
    let to = crate::win32::fontvar::normalize(&axes, avar, &values);
    // Each value's change from the face's own: what MVAR adds at the
    // new coordinates less what it added at the face's.
    let delta = |tag: &[u8; 4]| {
        limits::design(crate::win32::fontvar::metric_delta(mvar, tag, &to).round() - crate::win32::fontvar::metric_delta(mvar, tag, &from).round())
    };
    let add = |v: u16, d: i32| (i32::from(v) + d).clamp(0, 0xFFFF) as u16;
    let add_signed = |v: i16, d: i32| (i32::from(v) + d).clamp(-0x8000, 0x7FFF) as i16;
    if let Some(os2) = table(b"OS/2") {
        let selection = be16(os2, 62);
        let (win_ascent, typo_ascent, typo_descent) = (be16(os2, 74), be16(os2, 68) as i16, be16(os2, 70) as i16);
        if win_ascent != 0 {
            out.win_ascent = add(out.win_ascent, delta(b"hcla"));
            out.win_descent = add(out.win_descent, delta(b"hcld"));
        }
        // The ascent and descent `describe` took: the typographic ones
        // (their descent negative), else the Windows ones.
        if selection & 0x80 != 0 && typo_ascent > 0 && typo_descent <= 0 {
            out.ascent = add(out.ascent, delta(b"hasc"));
            out.descent = add(out.descent, -delta(b"hdsc"));
            out.line_gap = add_signed(out.line_gap, delta(b"hlgp"));
        } else if win_ascent != 0 {
            out.ascent = add(out.ascent, delta(b"hcla"));
            out.descent = add(out.descent, delta(b"hcld"));
        }
        if os2.len() >= 96 && be16(os2, 0) >= 2 {
            out.x_height = add(out.x_height, delta(b"xhgt"));
            out.cap_height = add(out.cap_height, delta(b"cpht"));
        }
        out.strikeout_position = add_signed(out.strikeout_position, delta(b"stro"));
        out.strikeout_thickness = add(out.strikeout_thickness, delta(b"strs"));
    }
    if table(b"post").is_some() {
        out.underline_position = add_signed(out.underline_position, delta(b"undo"));
        out.underline_thickness = add(out.underline_thickness, delta(b"unds"));
    }
    out
}

/// Windows names programs ask for, and what stands in for them: the first
/// that is there. The first of each is in OTW's own set of fonts
/// (scripts/fonts.manifest; docs/fonts.md says why each); the others are
/// what a Linux host may have instead. A name is a family, else a face's
/// Windows family or full name (with its styles: "Selawik Light" is that
/// face alone).
pub const ALIASES: &[(&str, &[&str])] = &[
    // Metric-compatible: text lays out as with Windows' fonts.
    ("Arial", &["Liberation Sans", "Arimo", "DejaVu Sans", "Noto Sans"]),
    ("Times New Roman", &["Liberation Serif", "Tinos", "DejaVu Serif", "Noto Serif"]),
    ("Courier New", &["Liberation Mono", "Cousine", "DejaVu Sans Mono", "Noto Sans Mono"]),
    ("Calibri", &["Carlito", "Noto Sans", "DejaVu Sans"]),
    ("Calibri Light", &["Carlito", "Noto Sans", "DejaVu Sans"]),
    ("Cambria", &["Caladea", "Noto Serif", "DejaVu Serif"]),
    ("Cambria Math", &["Caladea", "Noto Serif", "DejaVu Serif"]),
    ("Segoe UI", &["Selawik", "Noto Sans", "DejaVu Sans", "Liberation Sans"]),
    ("Segoe UI Light", &["Selawik Light", "Selawik", "Noto Sans", "DejaVu Sans"]),
    ("Segoe UI Semilight", &["Selawik Semilight", "Selawik", "Noto Sans", "DejaVu Sans"]),
    ("Segoe UI Semibold", &["Selawik Semibold", "Selawik", "Noto Sans", "DejaVu Sans"]),
    ("Segoe UI Black", &["Selawik Bold", "Selawik", "Noto Sans", "DejaVu Sans"]),
    // Wine's Tahoma has Tahoma's metrics; it is "Tahoma" itself, so this
    // is for hosts without it.
    ("Tahoma", &["DejaVu Sans", "Noto Sans", "Liberation Sans"]),
    // 90 of the 95 ASCII advance widths are Microsoft Sans Serif's (Wine's
    // Tahoma has none of them: width1377.c round 1261, #1261).
    ("Microsoft Sans Serif", &["Liberation Sans", "Tahoma", "DejaVu Sans", "Noto Sans"]),
    // Advance widths as Windows' (Georgia's; Consolas' 0.55 em), line
    // spacing not.
    ("Georgia", &["Gelasio", "DejaVu Serif", "Noto Serif", "Liberation Serif"]),
    ("Consolas", &["Inconsolata SemiExpanded", "DejaVu Sans Mono", "Liberation Mono", "Noto Sans Mono"]),
    // No free font has these metrics: the closest in shape and width.
    ("Verdana", &["DejaVu Sans", "Noto Sans", "Liberation Sans"]),
    ("Trebuchet MS", &["DejaVu Sans", "Noto Sans", "Liberation Sans"]),
    ("Lucida Sans Unicode", &["DejaVu Sans", "Noto Sans", "Liberation Sans"]),
    ("Lucida Console", &["DejaVu Sans Mono", "Liberation Mono"]),
    ("Segoe UI Symbol", &["DejaVu Sans", "Noto Sans Symbols"]),
    ("Segoe UI Emoji", &["Noto Emoji", "DejaVu Sans"]),
    // Chinese and Japanese: Droid Sans Fallback; Korean: Nanum Gothic
    // (Droid Sans Fallback has 3 of the 11,172 Hangul syllables).
    ("MS Gothic", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("MS PGothic", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("MS UI Gothic", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("MS Mincho", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("MS PMincho", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("Meiryo", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("Meiryo UI", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("Yu Gothic", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("Yu Gothic UI", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("Yu Mincho", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("SimSun", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("NSimSun", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("SimHei", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("Microsoft YaHei", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("Microsoft YaHei UI", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("DengXian", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("PMingLiU", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("MingLiU", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("Microsoft JhengHei", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("Microsoft JhengHei UI", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("Malgun Gothic", &["NanumGothic", "Nanum Gothic", "Droid Sans Fallback"]),
    ("Gulim", &["NanumGothic", "Nanum Gothic", "Droid Sans Fallback"]),
    ("Dotum", &["NanumGothic", "Nanum Gothic", "Droid Sans Fallback"]),
    ("Batang", &["NanumGothic", "Nanum Gothic", "Droid Sans Fallback"]),
    // The same, by the names localized programs use.
    ("ＭＳ ゴシック", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("ＭＳ Ｐゴシック", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("ＭＳ 明朝", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("メイリオ", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("宋体", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("新宋体", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("黑体", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("微软雅黑", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("新細明體", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("細明體", &["Droid Sans Fallback", "WenQuanYi Micro Hei"]),
    ("굴림", &["NanumGothic", "Nanum Gothic", "Droid Sans Fallback"]),
    ("돋움", &["NanumGothic", "Nanum Gothic", "Droid Sans Fallback"]),
    ("바탕", &["NanumGothic", "Nanum Gothic", "Droid Sans Fallback"]),
    ("맑은 고딕", &["NanumGothic", "Nanum Gothic", "Droid Sans Fallback"]),
    ("Segoe Fluent Icons", &["OTW Caption Icons"]),
    ("Segoe MDL2 Assets", &["OTW Caption Icons"]),
];

/// Names that stand for other names before a font is looked for: Windows'
/// own FontSubstitutes, and its raster fonts, which OTW has no form of.
pub const SUBSTITUTES: &[(&str, &str)] = &[
    // HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\FontSubstitutes.
    ("MS Shell Dlg", "Microsoft Sans Serif"),
    ("MS Shell Dlg 2", "Tahoma"),
    ("Helv", "MS Sans Serif"),
    ("Helvetica", "Arial"),
    ("Times", "Times New Roman"),
    ("Tms Rmn", "MS Serif"),
    ("Courier", "Courier New"),
    // Raster fonts.
    ("MS Sans Serif", "Microsoft Sans Serif"),
    ("System", "Microsoft Sans Serif"),
    ("MS Serif", "Times New Roman"),
    ("Fixedsys", "Courier New"),
    ("Terminal", "Courier New"),
];

/// What a name stands for after `SUBSTITUTES` (the name itself when
/// nothing).
pub fn substitute(name: &str) -> &str {
    let mut name = name;
    for _ in 0..4 {
        match SUBSTITUTES.iter().find(|(from, _)| from.eq_ignore_ascii_case(name)) {
            Some((_, to)) => name = to,
            None => break,
        }
    }
    name
}

/// FontSubstitutes as OTW writes it into the registry: the table above,
/// and each Windows name with the font of OTW's set standing in for it.
pub fn registry_substitutes() -> Vec<(&'static str, &'static str)> {
    let mut out: Vec<(&str, &str)> = SUBSTITUTES.to_vec();
    out.extend(
        ALIASES
            .iter()
            .filter(|(name, targets)| name.is_ascii() && !OWN_NAMES.contains(name) && targets[0] != "OTW Caption Icons")
            .map(|(name, targets)| (*name, targets[0])),
    );
    out
}

/// Windows names that a font of OTW's set has itself (Wine's Tahoma).
const OWN_NAMES: &[&str] = &["Tahoma"];

/// The faces standing for `target`: a family's, else those whose Windows
/// family or full name it is, or begins (with their styles).
fn target_faces(faces: &[Face], families: &[Family], target: &str) -> Vec<usize> {
    if let Some(family) = families.iter().find(|f| f.name.eq_ignore_ascii_case(target)) {
        return family.faces.clone();
    }
    let styled = |name: &str| {
        name.eq_ignore_ascii_case(target)
            || (name.len() > target.len() && name.is_char_boundary(target.len()) && name[..target.len()].eq_ignore_ascii_case(target) && name.as_bytes()[target.len()] == b' ')
    };
    (0..faces.len()).filter(|&i| styled(&faces[i].win_family) || styled(&faces[i].full_name)).collect()
}

/// The families of these faces, by name, and the Windows names standing
/// for them (`ALIASES`) that are not there themselves.
/// The faces grouped by family name, in name order.
fn families_by_name(faces: &[Face]) -> Vec<Family> {
    let mut by_family: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, face) in faces.iter().enumerate() {
        by_family.entry(face.family.clone()).or_default().push(index);
    }
    let mut families: Vec<Family> = by_family.into_iter().map(|(name, faces)| Family { name, faces }).collect();
    families.sort_by_key(|f| f.name.to_lowercase());
    families
}

fn families_of(faces: &[Face]) -> Vec<Family> {
    let mut families = families_by_name(faces);
    for (alias, targets) in ALIASES {
        if families.iter().any(|f| f.name.eq_ignore_ascii_case(alias)) {
            continue;
        }
        if let Some(found) = targets.iter().map(|t| target_faces(faces, &families, t)).find(|found| !found.is_empty()) {
            families.push(Family { name: alias.to_string(), faces: found });
        }
    }
    families
}

fn build() -> FontDb {
    FontDb::load_with(&font_dirs(), Arc::new(Disk), index_path().as_deref())
}

/// Where the faces of the fonts folder are kept between starts (#1993):
/// beside the registry, in drive C:'s C:\WINDOWS. None in unit tests
/// (each lists the fonts afresh).
fn index_path() -> Option<PathBuf> {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return None;
    }
    Some(crate::win32::crt::windows_folder(&crate::win32::crt::drive_root()).join("OTWFONTS.IDX"))
}

/// OTW's own set of fonts: on bare metal drive C:'s C:\WINDOWS\FONTS, on a
/// host `fonts/` beside the sources (the same files).
fn own_fonts_dir() -> PathBuf {
    #[cfg(not(feature = "std"))]
    return crate::win32::crt::drive_root().join("WINDOWS").join("FONTS");
    #[allow(unreachable_code)]
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("fonts")
}

impl FontDb {
    /// The fonts of these folders.
    pub fn load(dirs: &[PathBuf]) -> FontDb {
        Self::load_with(dirs, Arc::new(Disk), None)
    }

    /// The fonts of these folders, their files read through `io`. With
    /// an `index` (#1993), a file it has at the same size and write time
    /// is not read: its faces are the index's; the others' headers are
    /// read, and the index is written again when it changed.
    pub fn load_with(dirs: &[PathBuf], io: Arc<dyn FontFiles>, index: Option<&std::path::Path>) -> FontDb {
    let mut paths = Vec::new();
    for dir in dirs {
        walk(dir, &mut paths, 0);
    }
    let kept_bytes = index.and_then(|at| io.read(at)).unwrap_or_default();
    let kept = index::decode(&kept_bytes).unwrap_or_default();
    let mut now = index::Index::new();
    let mut files = Vec::new();
    let mut faces = Vec::new();
    let mut names: HashMap<String, usize> = HashMap::new();
    for (path, stamp) in paths {
        let file = files.len();
        let key = path.to_string_lossy().into_owned();
        let found: Vec<Face> = match kept.get(&key) {
            Some((was, listed)) if *was == stamp => listed.iter().map(|face| Face { file, ..face.clone() }).collect(),
            _ => {
                let Some(data) = files::read_headers(&*io, &path, stamp.size) else { continue };
                limits::faces(&data, file)
            }
        };
        if index.is_some() {
            now.insert(key, (stamp, found.clone()));
        }
        if found.is_empty() {
            continue;
        }
        let size = stamp.size;
        // A unique name in the guest's fonts folder.
        let base = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().to_uppercase();
        let count = names.entry(base.clone()).or_insert(0);
        *count += 1;
        let guest_name = if *count == 1 { base } else { format!("{count}_{base}") };
        files.push(FontFile { path, guest_name, size, embedded: None });
        faces.extend(found);
    }
    {
        let file = files.len();
        if let Some(face) = describe(CAPTION_FONT, file, 0, 0) {
            files.push(FontFile { path: PathBuf::new(), guest_name: "OTWCAPTION.TTF".into(), size: CAPTION_FONT.len() as u64, embedded: Some(CAPTION_FONT) });
            faces.push(face);
        }
    }
    if let Some(at) = index {
        let bytes = index::encode(&now);
        if bytes != kept_bytes {
            io.write(at, &bytes);
        }
    }
    let families = families_of(&faces);
    if std::env::var_os("OTW_TRACE_FONTS").is_some() {
        eprintln!("[fonts] {} files, {} faces, {} families", files.len(), faces.len(), families.len());
    }
    FontDb { files, faces, families, data: Mutex::new(HashMap::new()), parsed: Mutex::new(HashMap::new()), io, tables: Mutex::new(Tables::default()) }
    }

    /// A database of font files a program handed over (their bytes, and
    /// a name for each): a DirectWrite custom font collection's. Nothing
    /// is read from disk; the families are the faces' own (no aliases).
    /// Files with no face DirectWrite reads stay, with no faces.
    pub fn from_bytes(files: Vec<(String, Arc<Vec<u8>>)>) -> FontDb {
        let mut db = FontDb { files: Vec::new(), faces: Vec::new(), families: Vec::new(), data: Mutex::new(HashMap::new()), parsed: Mutex::new(HashMap::new()), io: Arc::new(Disk), tables: Mutex::new(Tables::default()) };
        for (name, data) in files {
            let file = db.files.len();
            db.faces.extend(limits::faces(&data, file));
            db.files.push(FontFile { path: PathBuf::new(), guest_name: name, size: data.len() as u64, embedded: None });
            db.data.lock().expect("font cache").insert(file, data);
        }
        db.families = families_by_name(&db.faces);
        db
    }

    /// A whole font file, read once. The read is done with the cache
    /// unlocked (a thread asking for another file, of any process, does
    /// not wait for it); when two threads read the same file at once, the
    /// first to finish is kept.
    pub fn file_data(&self, file: usize) -> Arc<Vec<u8>> {
        if let Some(data) = self.data.lock().expect("font cache").get(&file) {
            return data.clone();
        }
        let bytes = self.files.get(file).and_then(|f| match f.embedded {
            Some(bytes) => Some(bytes.to_vec()),
            None => self.io.read(&f.path),
        });
        let bytes = Arc::new(bytes.unwrap_or_default());
        self.data.lock().expect("font cache").entry(file).or_insert(bytes).clone()
    }

    /// A face's tables, cmap and metrics, parsed once (its file read first
    /// when it was not yet). The cache is shared by all processes and
    /// locked on its own, and neither the read nor the parse is done with
    /// it locked; the first parse to finish is kept.
    pub fn face_data(&self, face: usize) -> Arc<FaceData> {
        if let Some(data) = self.cached_face_data(face) {
            return data;
        }
        let info = &self.faces[face];
        let file = self.file_data(info.file);
        let parsed = Arc::new(FaceData::parse(file, info.index).at(&info.instance));
        self.parsed.lock().expect("font cache").entry(face).or_insert(parsed).clone()
    }

    /// A face's data, when it was read and parsed already.
    pub fn cached_face_data(&self, face: usize) -> Option<Arc<FaceData>> {
        self.parsed.lock().expect("font cache").get(&face).cloned()
    }

    /// Table `tag` of `face`'s font: its place in the file and its bytes
    /// (those `FaceData::table` has), each read once. A file not read
    /// whole yet stays so: its table directory and the table are read
    /// alone (#1993: Firefox asks every face it lists for its tables and
    /// whether it varies, and that read every font file whole at its
    /// start). None when the face has no such table.
    pub fn table(&self, face: usize, tag: &[u8; 4]) -> Option<Table> {
        let info = self.faces.get(face)?;
        let key = (info.file, info.index, *tag);
        if let Some(found) = self.tables.lock().expect("font cache").read.get(&key) {
            return found.clone();
        }
        let file = self.files.get(info.file)?;
        let whole = self.data.lock().expect("font cache").get(&info.file).cloned();
        // A file in memory (read, OTW's own, a program's bytes) is not
        // read again.
        let in_memory = whole.is_some() || file.embedded.is_some() || file.path.as_os_str().is_empty();
        // (A table the file has no room for is none, before memory is
        // taken for it.)
        let fits = |&(at, length): &(usize, usize)| (at + length) as u64 <= file.size;
        let found = if in_memory {
            let data = whole.unwrap_or_else(|| self.file_data(info.file));
            let offset = if data.starts_with(b"ttcf") { be32(&data, 12 + info.index as usize * 4) as usize } else { 0 };
            table_directory(&data, offset).get(tag).and_then(|&(at, length)| Some((at, Arc::new(data.get(at..at + length)?.to_vec()))))
        } else {
            let cached = self.tables.lock().expect("font cache").directories.get(&(info.file, info.index)).cloned();
            let directory = match cached {
                Some(directory) => directory,
                None => {
                    let directory = Arc::new(files::read_directory(&*self.io, &file.path, file.size, info.index).unwrap_or_default());
                    self.tables.lock().expect("font cache").directories.insert((info.file, info.index), directory.clone());
                    directory
                }
            };
            directory.get(tag).copied().filter(fits).and_then(|(at, length)| Some((at, Arc::new(files::read_span(&*self.io, &file.path, at, length)?))))
        };
        self.tables.lock().expect("font cache").read.entry(key).or_insert(found).clone()
    }

    /// `table`'s answer when it reads nothing (the table was read, or
    /// its file is in memory); None when it would read.
    pub fn cached_table(&self, face: usize, tag: &[u8; 4]) -> Option<Option<Table>> {
        let info = self.faces.get(face)?;
        if let Some(found) = self.tables.lock().expect("font cache").read.get(&(info.file, info.index, *tag)) {
            return Some(found.clone());
        }
        let in_memory = self.data.lock().expect("font cache").contains_key(&info.file);
        in_memory.then(|| self.table(face, tag))
    }

    /// Whether `face`'s font varies: an `fvar` axis with a range
    /// (DirectWrite's HasVariations), from that table alone.
    pub fn varies(&self, face: usize) -> bool {
        self.axes(face).iter().any(|a| a.min < a.max)
    }

    /// The `fvar` axes of `face`'s font, from that table alone.
    pub fn axes(&self, face: usize) -> Vec<Axis> {
        self.table(face, b"fvar").map(|(_, fvar)| crate::win32::fontvar::axes(&fvar)).unwrap_or_default()
    }

    /// A database of OTW's own caption font alone, nothing read or parsed
    /// yet (for tests).
    #[cfg(any(test, feature = "testing"))]
    pub fn caption_only() -> Self {
        let face = describe(CAPTION_FONT, 0, 0, 0).expect("the caption font");
        let file = FontFile { path: PathBuf::new(), guest_name: "OTWCAPTION.TTF".into(), size: CAPTION_FONT.len() as u64, embedded: Some(CAPTION_FONT) };
        let faces = vec![face];
        let families = families_of(&faces);
        FontDb { files: vec![file], faces, families, data: Mutex::new(HashMap::new()), parsed: Mutex::new(HashMap::new()), io: Arc::new(Disk), tables: Mutex::new(Tables::default()) }
    }

    /// A family by its name, or by the name it stands for (`substitute`).
    /// (No name is no family's: only a removed font's has none, #2475.)
    pub fn family_index(&self, name: &str) -> Option<usize> {
        if name.is_empty() {
            return None;
        }
        let find = |name: &str| self.families.iter().position(|f| f.name.eq_ignore_ascii_case(name));
        find(name).or_else(|| find(substitute(name)))
    }

    /// The face of a family closest to a weight, stretch and style.
    pub fn best_match(&self, family: usize, weight: u32, stretch: u32, style: u32) -> Option<usize> {
        let faces = &self.families.get(family)?.faces;
        faces.iter().copied().min_by_key(|&f| {
            let face = &self.faces[f];
            let style_cost = if face.style == style { 0 } else if face.style != 0 && style != 0 { 1 } else { 4 };
            (style_cost * 10_000 + (face.stretch as i32 - stretch as i32).unsigned_abs() * 1000 + (face.weight as i32 - weight as i32).unsigned_abs()) as u32
        })
    }

    /// The face of `face`'s font at axis values `values` (user units, one
    /// per axis; none: the default instance): the named instance's
    /// there, else the font's default one (#392).
    pub fn instance_face(&self, face: usize, values: &[f32]) -> usize {
        let Some(of) = self.faces.get(face) else { return face };
        if values == of.instance.as_slice() {
            return face;
        }
        let siblings = || (0..self.faces.len()).filter(|&i| self.faces[i].file == of.file && self.faces[i].index == of.index);
        siblings().find(|&i| self.faces[i].instance == values).or_else(|| siblings().find(|&i| self.faces[i].instance.is_empty())).unwrap_or(face)
    }

    /// Where a guest fonts-folder name is on the host.
    pub fn host_path(&self, guest_name: &str) -> Option<PathBuf> {
        (0..self.files.len())
            .find(|&i| self.files[i].embedded.is_none() && self.files[i].guest_name.eq_ignore_ascii_case(guest_name) && self.has_file(i))
            .map(|i| self.files[i].path.clone())
    }
}

pub use crate::win32::fontvar::Axis;

// ── One face's data ──────────────────────────────────────────────────────

pub struct FaceData {
    pub data: Arc<Vec<u8>>,
    pub tables: HashMap<[u8; 4], (usize, usize)>,
    cmap: HashMap<u32, u16>,
    loca: Vec<u32>,
    glyf: usize,
    advances: Vec<u16>,
    bearings: Vec<i16>,
    /// Each glyph's advance height and top side bearing (`vmtx`), when
    /// the font has vertical metrics.
    vertical: Vec<(u16, i16)>,
    pub units_per_em: u16,
    /// The vertical origin and advance height of a font without `vmtx`.
    pub vertical_origin: i32,
    pub advance_height: u32,
    /// The normalized coordinates of the variable font's instance this
    /// face is (none: its default one), which `outline`, `horizontal`
    /// and `glyph_metrics` draw and measure at (#392).
    pub coords: Vec<f32>,
    /// The font's programs run for a size, with the glyphs its glyph
    /// programs fitted so far (`hinted_outline`).
    hints: Mutex<HashMap<(i32, crate::win32::tthint::Mode), (Arc<crate::win32::tthint::Size>, HashMap<u16, Option<Arc<crate::win32::tthint::Outline>>>)>>,
    /// The outlines OTW fits itself, of a face without programs that
    /// stands in for a hinted one (`ttfont::autofit`).
    pub(crate) fits: Mutex<crate::win32::ttfont::autofit::FitCache>,
    /// The glyphs text drew in this face, rasterised once
    /// (`ttfont::glyph_cache`, #1780).
    pub(crate) drawn: Mutex<crate::win32::ttfont::glyph_cache::Drawn>,
    /// The outlines of a face that has CFF ones instead of `glyf` (#2443).
    cff: Option<cff::Outlines>,
}

impl FaceData {
    pub fn parse(data: Arc<Vec<u8>>, index: u32) -> Self {
        let offset = if data.starts_with(b"ttcf") { be32(&data, 12 + index as usize * 4) as usize } else { 0 };
        let tables = table_directory(&data, offset);
        let table = |tag: &[u8; 4]| tables.get(tag).copied().unwrap_or((0, 0));
        let (head, _) = table(b"head");
        let (maxp, _) = table(b"maxp");
        let (hhea, _) = table(b"hhea");
        let (hmtx, _) = table(b"hmtx");
        let (loca, _) = table(b"loca");
        let glyphs = be16(&data, maxp + 4) as usize;
        let long = be16(&data, head + 50) != 0;
        let loca: Vec<u32> = (0..=glyphs)
            .filter(|_| loca != 0) // (none: no `glyf` outlines)
            .map(|i| if long { be32(&data, loca + i * 4) } else { be16(&data, loca + i * 2) as u32 * 2 })
            .collect();
        let metrics = (be16(&data, hhea + 34) as usize).max(1);
        let mut advances = Vec::with_capacity(glyphs);
        let mut bearings = Vec::with_capacity(glyphs);
        for glyph in 0..glyphs {
            if glyph < metrics {
                advances.push(be16(&data, hmtx + glyph * 4));
                bearings.push(be16(&data, hmtx + glyph * 4 + 2) as i16);
            } else {
                advances.push(*advances.last().unwrap_or(&0));
                bearings.push(be16(&data, hmtx + metrics * 4 + (glyph - metrics) * 2) as i16);
            }
        }
        let ascent = be16(&data, hhea + 4) as i16 as i32;
        let descent = be16(&data, hhea + 6) as i16 as i32;
        let cmap = parse_cmap(&data, table(b"cmap").0);
        let mut vertical = Vec::new();
        if let (Some(&(vhea, _)), Some(&(vmtx, length))) = (tables.get(b"vhea"), tables.get(b"vmtx")) {
            let metrics = (be16(&data, vhea + 34) as usize).clamp(1, glyphs.max(1));
            if length >= metrics * 4 {
                for glyph in 0..glyphs {
                    let advance = be16(&data, vmtx + glyph.min(metrics - 1) * 4);
                    let tsb = if glyph < metrics { be16(&data, vmtx + glyph * 4 + 2) } else { be16(&data, vmtx + metrics * 4 + (glyph - metrics) * 2) };
                    vertical.push((advance, tsb as i16));
                }
            }
        }
        FaceData {
            cff: cff::Outlines::of(&data, &tables),
            units_per_em: be16(&data, head + 18).max(16),
            glyf: table(b"glyf").0,
            data,
            tables,
            cmap,
            loca,
            advances,
            bearings,
            vertical,
            vertical_origin: ascent,
            advance_height: (ascent - descent).max(1) as u32,
            coords: Vec::new(),
            hints: Mutex::new(HashMap::new()),
            fits: Mutex::new(Default::default()),
            drawn: Mutex::new(Default::default()),
        }
    }

    /// This face as its variable font's instance at axis values `values`
    /// (user units, one per axis; none: the default instance).
    pub fn at(mut self, values: &[f32]) -> Self {
        self.coords = if values.is_empty() { Vec::new() } else { self.normalize(values) };
        if self.coords.iter().all(|&c| c == 0.0) {
            self.coords.clear();
        }
        self
    }

    pub fn glyph_index(&self, code_point: u32) -> u16 {
        self.cmap.get(&code_point).copied().unwrap_or(0)
    }

    pub fn glyph_count(&self) -> usize {
        self.advances.len()
    }

    /// Every character the face maps, with its glyph.
    pub fn characters(&self) -> &HashMap<u32, u16> {
        &self.cmap
    }

    /// The glyph's advance width and left side bearing, in font units,
    /// at the face's instance.
    pub fn horizontal(&self, glyph: u16) -> (u16, i16) {
        if self.coords.is_empty() {
            return self.default_horizontal(glyph);
        }
        let metrics = self.glyph_metrics_at(glyph, &self.coords);
        (metrics[1].clamp(0, 0xFFFF) as u16, metrics[0].clamp(-0x8000, 0x7FFF) as i16)
    }

    /// The glyph's advance width and left side bearing at the default
    /// instance (`hmtx`'s).
    fn default_horizontal(&self, glyph: u16) -> (u16, i16) {
        let g = glyph as usize;
        (self.advances.get(g).copied().unwrap_or(0), self.bearings.get(g).copied().unwrap_or(0))
    }

    /// The glyph's bounding box in font units (x min, y min, x max, y max).
    pub fn bounds(&self, glyph: u16) -> (i16, i16, i16, i16) {
        if let Some(cff) = &self.cff {
            return cff.bounds(&self.data, glyph);
        }
        let g = glyph as usize;
        let (Some(&start), Some(&end)) = (self.loca.get(g), self.loca.get(g + 1)) else { return (0, 0, 0, 0) };
        if end <= start {
            return (0, 0, 0, 0);
        }
        let at = self.glyf + start as usize;
        let d = &self.data;
        (be16(d, at + 2) as i16, be16(d, at + 4) as i16, be16(d, at + 6) as i16, be16(d, at + 8) as i16)
    }

    /// DWRITE_GLYPH_METRICS: left side bearing, advance, right side
    /// bearing, top side bearing, advance height, bottom side bearing,
    /// vertical origin; at the face's instance.
    pub fn glyph_metrics(&self, glyph: u16) -> [i32; 7] {
        self.glyph_metrics_at(glyph, &self.coords)
    }

    /// The glyph's vertical origin (y) and advance height at the default
    /// instance: `vmtx`'s (the origin its top side bearing above the
    /// glyph's box), else the font's ascent and its ascent less descent.
    fn vertical(&self, glyph: u16) -> (i32, i32) {
        match self.vertical.get(glyph as usize) {
            Some(&(advance, tsb)) => (self.bounds(glyph).3 as i32 + tsb as i32, advance as i32),
            None => (self.vertical_origin, self.advance_height as i32),
        }
    }

    /// `glyph_metrics` at the default instance.
    fn default_metrics(&self, glyph: u16) -> [i32; 7] {
        let g = glyph as usize;
        let advance = self.advances.get(g).copied().unwrap_or(0) as i32;
        let (x_min, y_min, x_max, y_max) = self.bounds(glyph);
        let lsb = self.bearings.get(g).copied().unwrap_or(x_min) as i32;
        let rsb = advance - lsb - (x_max as i32 - x_min as i32);
        let (origin, height) = self.vertical(glyph);
        let tsb = origin - y_max as i32;
        let bsb = y_min as i32 - (origin - height);
        [lsb, advance, rsb, tsb, height, bsb, origin]
    }

    /// The glyph's advance width in pixels at `ppem` pixels per em as the
    /// font's own instructions leave it (`tthint`: what GDI measures);
    /// None for a font without programs, a variable font's instance, or
    /// a size at which the font turns its instructions off.
    pub fn hinted_advance(&self, ppem: i32, glyph: u16) -> Option<i32> {
        self.hinted_outline(ppem, glyph, crate::win32::tthint::Mode::BlackAndWhite).map(|outline| outline.advance)
    }

    /// The device advance of the font's `hdmx` record for `ppem` pixels
    /// per em, where it has one.
    pub fn hdmx_advance(&self, ppem: i32, glyph: u16) -> Option<i32> {
        let table = self.table(b"hdmx")?;
        let (records, size) = (be16(table, 2) as usize, be32(table, 4) as usize);
        if size < self.glyph_count() + 2 || !(0..=255).contains(&ppem) {
            return None;
        }
        (0..records.min(256)).map(|r| 8 + r * size).find(|&at| table.get(at).copied() == Some(ppem as u8)).and_then(|at| table.get(at + 2 + glyph as usize)).map(|&w| w as i32)
    }

    /// The glyph's width in pixels at `ppem` whole pixels per em as GDI
    /// measures an upright, unstretched font, and DirectWrite's
    /// GDI-compatible (classic) measuring with it (#905): the `hdmx`
    /// record's, else what the instructions leave, else the design width
    /// scaled and rounded.
    pub fn device_advance(&self, ppem: i32, glyph: u16) -> i32 {
        self.hdmx_advance(ppem, glyph)
            .or_else(|| self.hinted_advance(ppem, glyph))
            .unwrap_or_else(|| (self.horizontal(glyph).0 as f32 * (ppem as f32 / f32::from(self.units_per_em.max(1)))).round() as i32)
    }

    /// The glyph's width in pixels at `ppem` pixels per em as GDI's
    /// CLEARTYPE_NATURAL_QUALITY measures it (#903; DirectWrite's
    /// GDI_NATURAL rounds every font as one with instructions, #967): the
    /// design width scaled to 64ths of a pixel,
    /// which a font with instructions rounds up from 30 64ths and a font
    /// without them (Selawik) from 32. Measured on Windows for the 17
    /// faces OTW ships at 46 heights (`ttfont/testdata/
    /// fontnatural-windows.txt`): all but one of 74290 widths, DejaVu
    /// Sans' X at 24 pixels (17 for its 16.44).
    pub fn natural_advance(&self, ppem: f32, glyph: u16) -> i32 {
        let sixty_fourths = (f64::from(self.horizontal(glyph).0) * f64::from(ppem) * 64.0 / f64::from(self.units_per_em.max(1)) + 0.5).floor() as i64;
        let instructed = self.table(b"fpgm").is_some_and(|t| !t.is_empty()) || self.table(b"prep").is_some_and(|t| !t.is_empty());
        ((sixty_fourths + if instructed { 34 } else { 32 }) >> 6) as i32
    }

    /// The glyph as the font's own instructions leave it at `ppem` pixels
    /// per em: its grid-fitted outline (what Windows' rasteriser draws),
    /// its advance and its dropout rule; None as for `hinted_advance`.
    /// `mode`: what it is fitted for (`tthint::Mode`); GDI's widths are
    /// those of the black-and-white outline. Each size's programs
    /// run once and each glyph's once.
    pub fn hinted_outline(&self, ppem: i32, glyph: u16, mode: crate::win32::tthint::Mode) -> Option<Arc<crate::win32::tthint::Outline>> {
        use crate::win32::tthint;
        let table = |tag: &[u8; 4]| self.table(tag).unwrap_or(&[]);
        let (fpgm, prep, glyf) = (table(b"fpgm"), table(b"prep"), table(b"glyf"));
        if (fpgm.is_empty() && prep.is_empty()) || glyf.is_empty() || !self.coords.is_empty() || !(1..=4096).contains(&ppem) {
            return None;
        }
        let os2 = table(b"OS/2");
        let source = tthint::Source {
            upem: self.units_per_em as i32,
            glyf,
            loca: &self.loca,
            advances: &self.advances,
            bearings: &self.bearings,
            cvt: table(b"cvt "),
            fpgm,
            prep,
            maxp: table(b"maxp"),
            typo: (be16(os2, 68) as i16 as i32, be16(os2, 70) as i16 as i32),
        };
        // Nothing runs with the cache locked; of two threads at the same
        // size or glyph, the first to finish is kept.
        let key = (ppem, mode);
        let cached = self.hints.lock().expect("hint cache").get(&key).map(|(size, outlines)| (size.clone(), outlines.get(&glyph).cloned()));
        let size = match cached {
            Some((_, Some(outline))) => return outline,
            Some((size, None)) => size,
            None => {
                let size = Arc::new(tthint::Size::new(&source, ppem, mode));
                let mut cache = self.hints.lock().expect("hint cache");
                // A program asking for many sizes (a zooming view) does not keep them all.
                if cache.len() >= 64 {
                    cache.clear();
                }
                cache.entry(key).or_insert((size, HashMap::new())).0.clone()
            }
        };
        // ClearType with the black-and-white widths: as wide as that
        // outline's advance.
        let outline = size.outline(&source, glyph).map(Arc::new);
        if let Some((_, outlines)) = self.hints.lock().expect("hint cache").get_mut(&key) {
            outlines.insert(glyph, outline.clone());
        }
        outline
    }

    pub fn table(&self, tag: &[u8; 4]) -> Option<&[u8]> {
        let &(at, length) = self.tables.get(tag)?;
        self.data.get(at..at + length)
    }

    /// The glyph's contours in font units (x right, y up): points with an
    /// on-curve flag; at the face's instance.
    pub fn outline(&self, glyph: u16) -> Vec<Vec<(f32, f32, bool)>> {
        self.outline_at(glyph, &self.coords)
    }

    /// The axes of a variable font (none of another).
    pub fn axes(&self) -> Vec<crate::win32::fontvar::Axis> {
        self.table(b"fvar").map(crate::win32::fontvar::axes).unwrap_or_default()
    }

    /// Axis values (user units, one per axis) as the normalized
    /// coordinates `outline_at` and `glyph_metrics_at` take.
    pub fn normalize(&self, values: &[f32]) -> Vec<f32> {
        crate::win32::fontvar::normalize(&self.axes(), self.table(b"avar"), values)
    }

    /// The glyph's contours at normalized coordinates `coords` of a
    /// variable font's axes (none, or all 0: its default instance).
    pub fn outline_at(&self, glyph: u16, coords: &[f32]) -> Vec<Vec<(f32, f32, bool)>> {
        let mut contours = Vec::new();
        let mut trace = Trace::new(coords, 0.0);
        self.outline_into(glyph, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], &mut contours, 0, &mut trace);
        trace.finish(contours)
    }

    /// The glyph's contours at `ppem` pixels per em in 64ths of a pixel,
    /// as Windows' rasteriser scales a font without instructions (#966,
    /// scripts/windows-oracle/selawik966.py): each point of a component
    /// on its own to the nearest 64th, halves up, then the component's
    /// transform and its offset, scaled and rounded the same way.
    pub fn outline_in_64ths(&self, glyph: u16, ppem: i32) -> Vec<Vec<(f32, f32, bool)>> {
        let mut contours = Vec::new();
        let snap = ppem as f64 * 64.0 / (self.units_per_em as f64).max(1.0);
        let mut trace = Trace::new(&self.coords, snap);
        self.outline_into(glyph, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], &mut contours, 0, &mut trace);
        trace.finish(contours)
    }

    /// The glyph's advance width at `coords`: `HVAR`'s, else what `gvar`
    /// moves its phantom points by.
    pub fn advance_at(&self, glyph: u16, coords: &[f32]) -> i32 {
        let advance = self.default_horizontal(glyph).0 as i32;
        if coords.iter().all(|&c| c == 0.0) {
            return advance;
        }
        let delta = match self.table(b"HVAR").and_then(|hvar| crate::win32::fontvar::advance_delta(hvar, glyph, coords)) {
            Some(delta) => delta,
            None => {
                let [left, right, ..] = self.phantom_deltas(glyph, coords);
                right - left
            }
        };
        limits::design(advance as f32 + delta).max(0)
    }

    /// What `gvar` moves the glyph's phantom points by at `coords`: the
    /// left and right ones' x, the top and bottom ones' y.
    fn phantom_deltas(&self, glyph: u16, coords: &[f32]) -> [f32; 4] {
        let mut contours = Vec::new();
        self.outline_into(glyph, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], &mut contours, 0, &mut Trace::new(coords, 0.0))
    }

    /// The glyph's vertical origin and advance height at `coords`: the
    /// top phantom point's move, and `VVAR`'s change of the height, else
    /// what `gvar` moves the top and bottom phantom points apart by.
    fn vertical_at(&self, glyph: u16, coords: &[f32]) -> (i32, i32) {
        let (origin, height) = self.vertical(glyph);
        let [.., top, bottom] = self.phantom_deltas(glyph, coords);
        let delta = self
            .table(b"VVAR")
            .filter(|_| !self.vertical.is_empty())
            .and_then(|vvar| crate::win32::fontvar::vertical_advance_delta(vvar, glyph, coords))
            .unwrap_or(top - bottom);
        (limits::design(origin as f32 + top), limits::design(height as f32 + delta).max(0))
    }

    /// `glyph_metrics` at `coords`: the bearings of the glyph's outline
    /// there, its advance and its vertical origin and advance height.
    pub fn glyph_metrics_at(&self, glyph: u16, coords: &[f32]) -> [i32; 7] {
        let mut metrics = self.default_metrics(glyph);
        if coords.iter().all(|&c| c == 0.0) || self.table(b"gvar").is_none() && self.table(b"HVAR").is_none() && self.table(b"VVAR").is_none() {
            return metrics;
        }
        let advance = self.advance_at(glyph, coords);
        let (origin, height) = self.vertical_at(glyph, coords);
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y, _) in self.outline_at(glyph, coords).iter().flatten() {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        metrics[1] = advance;
        metrics[4] = height;
        metrics[6] = origin;
        if x0 <= x1 {
            let (x0, y0, x1, y1) = (limits::design(x0), limits::design(y0), limits::design(x1), limits::design(y1));
            metrics[0] = x0;
            metrics[2] = advance - x1;
            metrics[3] = origin - y1;
            metrics[5] = y0 - (origin - height);
        } else {
            metrics[2] = advance - metrics[0];
            let (default_origin, default_height) = self.vertical(glyph);
            metrics[3] += origin - default_origin;
            metrics[5] += (default_origin - default_height) - (origin - height);
        }
        metrics
    }

    /// The glyph's phantom points (left and right side, top and bottom),
    /// which `gvar` varies after the glyph's own.
    fn phantoms(&self, glyph: u16) -> [(f32, f32); 4] {
        let (advance, lsb) = self.default_horizontal(glyph);
        let left = (i32::from(self.bounds(glyph).0) - i32::from(lsb)) as f32;
        let (top, height) = self.vertical(glyph);
        [(left, 0.0), (left + advance as f32, 0.0), (0.0, top as f32), (0.0, (top - height) as f32)]
    }

    /// The `gvar` deltas of a glyph's points (its own, then its phantom
    /// points) at `trace`'s coordinates, if it varies there.
    fn deltas(&self, glyph: u16, trace: &mut Trace, points: &[(f32, f32)], ends: &[usize]) -> Option<Vec<(f32, f32)>> {
        let coords = trace.coords;
        if coords.iter().all(|&c| c == 0.0) {
            return None;
        }
        let mut all = points.to_vec();
        all.extend_from_slice(&self.phantoms(glyph));
        let gvar = self.table(b"gvar")?;
        if !trace.deltas(crate::win32::fontvar::variations(gvar, glyph) * (all.len() + coords.len())) {
            return None;
        }
        crate::win32::fontvar::glyph_deltas(gvar, glyph, coords, &all, ends)
    }

    /// The glyph's contours, through `m`, into `out`; what `gvar` moves
    /// its phantom points by (`phantom_deltas`). `trace`: at which
    /// coordinates and rounding, and what the glyph may cost: contours
    /// that go backwards, a glyph cut short by the file's end and
    /// components without end refuse it whole (#2473).
    fn outline_into(&self, glyph: u16, m: [f32; 6], out: &mut Vec<Vec<(f32, f32, bool)>>, depth: u32, trace: &mut Trace) -> [f32; 4] {
        if let Some(cff) = &self.cff {
            cff.outline_into(&self.data, glyph, m, trace, out);
            return [0.0; 4];
        }
        let snap = trace.snap;
        let snapped = |v: f32| if snap > 0.0 { (v as f64 * snap + 0.5).floor() as f32 } else { v };
        let g = glyph as usize;
        let phantom = |d: &[(f32, f32)], at: usize| [d[at].0, d[at + 1].0, d[at + 2].1, d[at + 3].1];
        let (Some(&start), Some(&end)) = (self.loca.get(g), self.loca.get(g + 1)) else { return [0.0; 4] };
        if !trace.component(depth) {
            return [0.0; 4];
        }
        if end <= start {
            // An empty glyph varies its phantom points only.
            let deltas = self.deltas(glyph, trace, &[], &[]);
            return deltas.map_or([0.0; 4], |d| phantom(&d, 0));
        }
        let d = &self.data;
        let at = self.glyf + start as usize;
        let contours = be16(d, at) as i16;
        let transform = |x: f32, y: f32| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
        if contours >= 0 {
            let contours = contours as usize;
            let ends: Vec<usize> = (0..contours).map(|i| be16(d, at + 10 + i * 2) as usize).collect();
            let points = ends.last().map(|e| e + 1).unwrap_or(0);
            if ends.windows(2).any(|e| e[1] < e[0]) || !trace.points(points) {
                trace.refuse();
                return [0.0; 4];
            }
            let instructions = be16(d, at + 10 + contours * 2) as usize;
            let mut p = at + 12 + contours * 2 + instructions;
            let mut flags = Vec::with_capacity(points);
            while flags.len() < points {
                let flag = d.get(p).copied().unwrap_or(0);
                p += 1;
                flags.push(flag);
                if flag & 8 != 0 {
                    let repeat = d.get(p).copied().unwrap_or(0);
                    p += 1;
                    for _ in 0..repeat {
                        flags.push(flag);
                    }
                }
            }
            flags.truncate(points);
            let mut xs = Vec::with_capacity(points);
            let mut value = 0i32;
            for &flag in &flags {
                if flag & 2 != 0 {
                    let delta = d.get(p).copied().unwrap_or(0) as i32;
                    p += 1;
                    value += if flag & 16 != 0 { delta } else { -delta };
                } else if flag & 16 == 0 {
                    value += be16(d, p) as i16 as i32;
                    p += 2;
                }
                xs.push(value);
            }
            let mut ys = Vec::with_capacity(points);
            value = 0;
            for &flag in &flags {
                if flag & 4 != 0 {
                    let delta = d.get(p).copied().unwrap_or(0) as i32;
                    p += 1;
                    value += if flag & 32 != 0 { delta } else { -delta };
                } else if flag & 32 == 0 {
                    value += be16(d, p) as i16 as i32;
                    p += 2;
                }
                ys.push(value);
            }
            if points > 0 && p > d.len() {
                trace.refuse();
                return [0.0; 4];
            }
            let mut placed: Vec<(f32, f32)> = xs.iter().zip(&ys).map(|(&x, &y)| (x as f32, y as f32)).collect();
            let mut moved = [0.0; 4];
            if let Some(deltas) = self.deltas(glyph, trace, &placed, &ends) {
                for (point, delta) in placed.iter_mut().zip(&deltas) {
                    point.0 += delta.0;
                    point.1 += delta.1;
                }
                moved = phantom(&deltas, points);
            }
            let mut first = 0;
            for end in ends {
                let mut contour = Vec::new();
                for i in first..=end.min(points.saturating_sub(1)) {
                    let (x, y) = transform(snapped(placed[i].0), snapped(placed[i].1));
                    contour.push((x, y, flags[i] & 1 != 0));
                }
                first = end + 1;
                if !contour.is_empty() {
                    out.push(contour);
                }
            }
            moved
        } else {
            // A composite: components with offsets and transforms.
            let mut components = Vec::new();
            let mut p = at + 10;
            loop {
                let flags = be16(d, p);
                let component = be16(d, p + 2);
                p += 4;
                let (dx, dy) = if flags & 1 != 0 {
                    let v = (be16(d, p) as i16 as f32, be16(d, p + 2) as i16 as f32);
                    p += 4;
                    v
                } else {
                    let v = (d.get(p).copied().unwrap_or(0) as i8 as f32, d.get(p + 1).copied().unwrap_or(0) as i8 as f32);
                    p += 2;
                    v
                };
                let f2dot14 = |v: u16| v as i16 as f32 / 16384.0;
                let mut c = [1.0, 0.0, 0.0, 1.0];
                if flags & 8 != 0 {
                    let s = f2dot14(be16(d, p));
                    c = [s, 0.0, 0.0, s];
                    p += 2;
                } else if flags & 0x40 != 0 {
                    c = [f2dot14(be16(d, p)), 0.0, 0.0, f2dot14(be16(d, p + 2))];
                    p += 4;
                } else if flags & 0x80 != 0 {
                    c = [f2dot14(be16(d, p)), f2dot14(be16(d, p + 2)), f2dot14(be16(d, p + 4)), f2dot14(be16(d, p + 6))];
                    p += 8;
                }
                components.push((flags, component, (dx, dy), c));
                if !trace.points(1) {
                    return [0.0; 4];
                }
                if flags & 0x20 == 0 || p >= d.len() {
                    break;
                }
            }
            // A variable composite's points are its components' offsets:
            // gvar moves them (without inferring any left out).
            let offsets: Vec<(f32, f32)> = components.iter().map(|c| c.2).collect();
            let deltas = self.deltas(glyph, trace, &offsets, &[]);
            for (i, &(flags, component, (dx, dy), c)) in components.iter().enumerate() {
                let (dx, dy) = match &deltas {
                    Some(deltas) => (dx + deltas[i].0, dy + deltas[i].1),
                    None => (dx, dy),
                };
                // Only offsets (ARGS_ARE_XY_VALUES); point matching is rare.
                let (dx, dy) = if flags & 2 != 0 { (snapped(dx), snapped(dy)) } else { (0.0, 0.0) };
                let inner = [
                    m[0] * c[0] + m[2] * c[1],
                    m[1] * c[0] + m[3] * c[1],
                    m[0] * c[2] + m[2] * c[3],
                    m[1] * c[2] + m[3] * c[3],
                    m[0] * dx + m[2] * dy + m[4],
                    m[1] * dx + m[3] * dy + m[5],
                ];
                self.outline_into(component, inner, out, depth + 1, trace);
                if trace.refused() {
                    return [0.0; 4];
                }
            }
            deltas.map_or([0.0; 4], |d| phantom(&d, components.len()))
        }
    }
}

fn parse_cmap(data: &[u8], cmap: usize) -> HashMap<u32, u16> {
    let mut map = HashMap::new();
    if cmap == 0 {
        return map;
    }
    let count = be16(data, cmap + 2) as usize;
    let mut subtables: Vec<(u32, usize)> = Vec::new();
    for record in 0..count {
        let at = cmap + 4 + record * 8;
        let (platform, encoding) = (be16(data, at), be16(data, at + 2));
        let offset = cmap + be32(data, at + 4) as usize;
        let rank = match (platform, encoding) {
            (3, 10) => 0,
            (0, 4) | (0, 6) => 1,
            (3, 1) => 2,
            (0, _) => 3,
            (3, 0) => 4,
            _ => continue,
        };
        subtables.push((rank, offset));
    }
    subtables.sort();
    let Some(&(rank, at)) = subtables.first() else { return map };
    // Segments and groups may overlap: 32,767 of them over all of U+0000
    // to U+FFFF would be two billion characters (#2473).
    let mut left = limits::MAX_CHARACTERS;
    match be16(data, at) {
        4 => {
            let segments = be16(data, at + 6) as usize / 2;
            let ends = at + 14;
            let starts = ends + segments * 2 + 2;
            let deltas = starts + segments * 2;
            let ranges = deltas + segments * 2;
            for s in 0..segments {
                let (end, start) = (be16(data, ends + s * 2) as u32, be16(data, starts + s * 2) as u32);
                let delta = be16(data, deltas + s * 2);
                let range = be16(data, ranges + s * 2) as usize;
                if start > end {
                    continue;
                }
                for c in start..=end {
                    if left == 0 {
                        return map;
                    }
                    left -= 1;
                    let glyph = if range == 0 {
                        (c as u16).wrapping_add(delta)
                    } else {
                        let at = ranges + s * 2 + range + (c - start) as usize * 2;
                        let g = be16(data, at);
                        if g == 0 { 0 } else { g.wrapping_add(delta) }
                    };
                    if glyph != 0 {
                        map.insert(c, glyph);
                        // A symbol font's characters are at U+F0xx.
                        if rank == 4 && (0xF000..=0xF0FF).contains(&c) {
                            map.insert(c - 0xF000, glyph);
                        }
                    }
                }
            }
        }
        12 => {
            let groups = be32(data, at + 12) as usize;
            for g in 0..groups.min(1 << 16) {
                let record = at + 16 + g * 12;
                let (start, end, glyph) = (be32(data, record), be32(data, record + 4), be32(data, record + 8));
                // (Characters Unicode does not have, and glyphs past the
                // last a font can have, are none.)
                for c in start..=end.min(start.saturating_add(0x10000)).min(limits::LAST_CHARACTER) {
                    if left == 0 {
                        return map;
                    }
                    left -= 1;
                    let Ok(glyph) = u16::try_from(glyph.saturating_add(c - start)) else { break };
                    map.insert(c, glyph);
                }
            }
        }
        6 => {
            let (first, count) = (be16(data, at + 6) as u32, be16(data, at + 8) as u32);
            for i in 0..count {
                map.insert(first + i, be16(data, at + 10 + i as usize * 2));
            }
        }
        0 => {
            for c in 0..256u32 {
                let g = data.get(at + 6 + c as usize).copied().unwrap_or(0) as u16;
                if g != 0 {
                    map.insert(c, g);
                }
            }
        }
        _ => {}
    }
    map
}

// ── Rasterising ──────────────────────────────────────────────────────────

/// Coverage accumulation (signed area per cell, summed along rows).
struct Raster {
    w: usize,
    h: usize,
    a: Vec<f32>,
}

impl Raster {
    fn new(w: usize, h: usize) -> Self {
        Raster { w, h, a: vec![0.0; w * h + 4] }
    }

    fn line(&mut self, p0: (f32, f32), p1: (f32, f32)) {
        if (p0.1 - p1.1).abs() <= f32::EPSILON {
            return;
        }
        let (dir, p0, p1) = if p0.1 < p1.1 { (1.0, p0, p1) } else { (-1.0, p1, p0) };
        let dxdy = (p1.0 - p0.0) / (p1.1 - p0.1);
        let mut x = p0.0;
        let y0 = p0.1.max(0.0) as usize;
        if p0.1 < 0.0 {
            x -= p0.1 * dxdy;
        }
        let w = self.w as f32;
        for y in y0..self.h.min(p1.1.ceil().max(0.0) as usize) {
            let linestart = y * self.w;
            let dy = ((y + 1) as f32).min(p1.1) - (y as f32).max(p0.1);
            let xnext = x + dxdy * dy;
            let d = dy * dir;
            let (x0, x1) = if x < xnext { (x, xnext) } else { (xnext, x) };
            let (x0, x1) = (x0.clamp(0.0, w - 1.0), x1.clamp(0.0, w - 1.0));
            let x0floor = x0.floor();
            let x0i = x0floor as usize;
            let x1ceil = x1.ceil();
            let x1i = x1ceil as usize;
            if x1i <= x0i + 1 {
                let xmf = 0.5 * (x0 + x1) - x0floor;
                self.a[linestart + x0i] += d - d * xmf;
                self.a[linestart + x0i + 1] += d * xmf;
            } else {
                let s = (x1 - x0).recip();
                let x0f = x0 - x0floor;
                let a0 = 0.5 * s * (1.0 - x0f) * (1.0 - x0f);
                let x1f = x1 - x1ceil + 1.0;
                let am = 0.5 * s * x1f * x1f;
                self.a[linestart + x0i] += d * a0;
                if x1i == x0i + 2 {
                    self.a[linestart + x0i + 1] += d * (1.0 - a0 - am);
                } else {
                    let a1 = s * (1.5 - x0f);
                    self.a[linestart + x0i + 1] += d * (a1 - a0);
                    for xi in x0i + 2..x1i - 1 {
                        self.a[linestart + xi] += d * s;
                    }
                    let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                    self.a[linestart + x1i - 1] += d * (1.0 - a2 - am);
                }
                self.a[linestart + x1i] += d * am;
            }
            x = xnext;
        }
    }

    fn quad(&mut self, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32)) {
        let dev = ((p0.0 - 2.0 * p1.0 + p2.0).powi(2) + (p0.1 - 2.0 * p1.1 + p2.1).powi(2)).sqrt();
        if dev < 0.333 {
            self.line(p0, p2);
            return;
        }
        // (At most 256 lines: a curve that bends further than any raster
        // is wide.)
        let n = 1 + ((3.0 * dev).sqrt().sqrt().floor() as usize).min(255);
        let mut p = p0;
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let mt = 1.0 - t;
            let q = (mt * mt * p0.0 + 2.0 * mt * t * p1.0 + t * t * p2.0, mt * mt * p0.1 + 2.0 * mt * t * p1.1 + t * t * p2.1);
            self.line(p, q);
            p = q;
        }
    }

    fn coverage(&self) -> Vec<u8> {
        let mut acc = 0.0f32;
        let mut out = Vec::with_capacity(self.w * self.h);
        for (i, a) in self.a.iter().take(self.w * self.h).enumerate() {
            if i % self.w == 0 {
                acc = 0.0;
            }
            acc += a;
            out.push((acc.abs().min(1.0) * 255.0 + 0.5) as u8);
        }
        out
    }
}

/// Draw contours (already in device pixels, y down) into a raster.
fn fill(raster: &mut Raster, contours: &[Vec<(f32, f32, bool)>]) {
    for contour in contours {
        if contour.len() < 2 {
            continue;
        }
        // Start at an on-curve point (or between two off-curve ones).
        let n = contour.len();
        let start = contour.iter().position(|p| p.2);
        let (first, offset) = match start {
            Some(i) => ((contour[i].0, contour[i].1), i),
            None => (((contour[0].0 + contour[1].0) / 2.0, (contour[0].1 + contour[1].1) / 2.0), 0),
        };
        let mut current = first;
        let mut control: Option<(f32, f32)> = None;
        for k in 1..=n {
            let p = contour[(offset + k) % n];
            let point = (p.0, p.1);
            if p.2 {
                match control.take() {
                    Some(c) => raster.quad(current, c, point),
                    None => raster.line(current, point),
                }
                current = point;
            } else if let Some(c) = control {
                let mid = ((c.0 + point.0) / 2.0, (c.1 + point.1) / 2.0);
                raster.quad(current, c, mid);
                current = mid;
                control = Some(point);
            } else {
                control = Some(point);
            }
        }
        match control {
            Some(c) => raster.quad(current, c, first),
            None => raster.line(current, first),
        }
    }
}

/// Coverage (one byte per pixel, row by row) of contours already in
/// pixels of a `width` × `height` box (x right, y down from its corner).
pub fn coverage(contours: &[Vec<(f32, f32, bool)>], width: usize, height: usize) -> Vec<u8> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    // A spare column: the accumulator spills a cell to the right.
    let mut raster = Raster::new(width + 2, height);
    fill(&mut raster, contours);
    let full = raster.coverage();
    let mut out = Vec::with_capacity(width * height);
    for row in 0..height {
        out.extend_from_slice(&full[row * (width + 2)..row * (width + 2) + width]);
    }
    out
}

/// A run of glyphs drawn: its pixel bounds and coverage (one byte per
/// pixel, row by row).
#[derive(Clone, Debug, Default)]
pub struct Rendered {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub coverage: Vec<u8>,
}

/// Draw glyphs at their positions (device pixels, the baseline's y) with
/// a 2×2 transform of font units to pixels (font y up).
pub fn render(face: &FaceData, glyphs: &[(u16, f32, f32)], scale: [f32; 4]) -> Rendered {
    render_at(face, glyphs, scale, &face.coords)
}

/// `render` of a variable font's instance at normalized coordinates
/// `coords`.
pub fn render_at(face: &FaceData, glyphs: &[(u16, f32, f32)], scale: [f32; 4], coords: &[f32]) -> Rendered {
    let mut contours: Vec<Vec<(f32, f32, bool)>> = Vec::new();
    for &(glyph, x, y) in glyphs {
        for contour in face.outline_at(glyph, coords) {
            contours.push(
                contour
                    .into_iter()
                    .map(|(fx, fy, on)| (x + scale[0] * fx + scale[2] * fy, y - (scale[1] * fx + scale[3] * fy), on))
                    .collect(),
            );
        }
    }
    let points = contours.iter().flatten();
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in points {
        x0 = x0.min(p.0);
        y0 = y0.min(p.1);
        x1 = x1.max(p.0);
        y1 = y1.max(p.1);
    }
    // (Nowhere near a surface, or nowhere at all: nothing to draw.)
    let near = [x0, y0, x1, y1].iter().all(|v| v.abs() <= 16_777_216.0);
    if x0 > x1 || y0 > y1 || !near || (x1 - x0) > 4096.0 || (y1 - y0) > 4096.0 {
        return Rendered { left: 0, top: 0, right: 0, bottom: 0, coverage: Vec::new() };
    }
    let (left, top) = (x0.floor() as i32, y0.floor() as i32);
    let (right, bottom) = (x1.ceil() as i32 + 1, y1.ceil() as i32 + 1);
    let (w, h) = ((right - left) as usize + 1, (bottom - top) as usize);
    let shifted: Vec<Vec<(f32, f32, bool)>> =
        contours.into_iter().map(|c| c.into_iter().map(|(x, y, on)| (x - left as f32, y - top as f32, on)).collect()).collect();
    let mut raster = Raster::new(w, h);
    fill(&mut raster, &shifted);
    let full = raster.coverage();
    let width = (right - left) as usize;
    let mut coverage = Vec::with_capacity(width * h);
    for row in 0..h {
        coverage.extend_from_slice(&full[row * w..row * w + width]);
    }
    Rendered { left, top, right, bottom, coverage }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn a_host_reads_otws_own_fonts_not_its_own() {
        // #167: on macOS the host's font folders did not exist, and every
        // program's text was drawn with no font (blank dialogs). #389: on
        // mini2 they were DejaVu and Liberation only, and menus came out
        // with other row heights than on the Mac and bare metal. Every
        // run now reads the set bare metal has, whatever the host holds.
        let own = own_fonts_dir();
        assert_eq!(own, std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("fonts"));
        assert_eq!(font_dirs_for(None, own.clone()), vec![own.clone()]);
        // #878: so do this crate's unit tests, whatever OTW_FONT_DIRS
        // names where the test program runs (unless told to keep it).
        if std::env::var_os("OTW_HOST_FONT_DIRS").is_none_or(|v| v != "1") {
            assert_eq!(font_dirs(), vec![own.clone()]);
        }
        let db = FontDb::load(&font_dirs_for(None, own.clone()));
        for family in ["Tahoma", "Selawik", "Liberation Sans", "DejaVu Sans"] {
            assert!(db.families.iter().any(|f| f.name == family), "{family} in OTW's own set");
        }
        // Segoe UI, what Windows 10 programs ask for, is Selawik there.
        let segoe = db.families.iter().find(|f| f.name == "Segoe UI").expect("Segoe UI stands in");
        assert!(segoe.faces.iter().all(|&i| db.faces[i].family == "Selawik"), "{:?}", segoe.faces);
    }

    #[test]
    fn the_runner_reads_otws_own_fonts_unless_told_to_keep_the_hosts() {
        // #774: `otw-vm --run` in the build hosts' nix shell read only its
        // OTW_FONT_DIRS (DejaVu and Liberation): a Latin face linked to no
        // font with 漢字 in it, and Notepad++'s caption, tab and menus had
        // boxes for them. The runner drops that, as scripts/cargo.sh does.
        assert!(!runner_keeps_font_dirs(None));
        assert!(!runner_keeps_font_dirs(Some("0")));
        assert!(!runner_keeps_font_dirs(Some("")));
        assert!(runner_keeps_font_dirs(Some("1")));

        let own = own_fonts_dir();
        let scratch = crate::win32::crt::TestDir::new("host-fonts").kept();
        std::fs::create_dir_all(&scratch).unwrap();
        for file in ["DejaVuSans.ttf", "LiberationSans-Regular.ttf"] {
            std::fs::copy(own.join(file), scratch.join(file)).unwrap();
        }
        // Whether a linked font of a Latin face has the character.
        let linked_has = |db: &FontDb, code: u32| {
            crate::win32::fontlink::links("Liberation Sans", false).into_iter().any(|name| {
                db.family_index(name)
                    .and_then(|f| db.best_match(f, 400, 5, 0))
                    .is_some_and(|face| crate::win32::fontlink::covers(name, &db.face_data(face), code))
            })
        };
        let host = FontDb::load(&font_dirs_for(Some(vec![scratch.clone()]), own.clone()));
        let otw = FontDb::load(&font_dirs_for(None, own));
        for code in [0x6F22, 0x5B57, 0x30D5] {
            assert!(!linked_has(&host, code), "{code:X}: the host's two families have no CJK");
            assert!(linked_has(&otw, code), "{code:X}: OTW's set links it to Droid Sans Fallback");
        }
        // What was right in the same runs: Polish in the face itself.
        assert!(host.face_data(host.family_index("Liberation Sans").and_then(|f| host.best_match(f, 400, 5, 0)).unwrap()).glyph_index(0x105) != 0);
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn otw_font_dirs_names_exactly_the_folders_read() {
        // A test that asks for other fonts names them; OTW's own set is
        // then not added.
        let own = own_fonts_dir();
        let scratch = crate::win32::crt::TestDir::new("named-fonts").kept();
        let named = vec![scratch.join("a"), scratch.join("b")];
        assert_eq!(font_dirs_for(Some(named.clone()), own.clone()), named);
        std::fs::create_dir_all(&named[0]).unwrap();
        std::fs::copy(own.join("DejaVuSans.ttf"), named[0].join("host.ttf")).unwrap();
        let db = FontDb::load(&font_dirs_for(Some(named), own));
        let read: Vec<_> = db.files.iter().filter(|f| f.embedded.is_none()).map(|f| f.path.clone()).collect();
        assert_eq!(read, vec![scratch.join("a").join("host.ttf")]);
        assert!(!db.faces.iter().any(|f| f.family == "Tahoma" || f.family == "Selawik"), "none of OTW's own set");
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn a_square_fills_its_pixels() {
        let mut raster = Raster::new(8, 8);
        let square = vec![vec![(2.0, 2.0, true), (6.0, 2.0, true), (6.0, 6.0, true), (2.0, 6.0, true)]];
        fill(&mut raster, &square);
        let coverage = raster.coverage();
        assert_eq!(coverage[3 * 8 + 3], 255);
        assert_eq!(coverage[0], 0);
        assert_eq!(coverage[3 * 8 + 6], 0);
    }

    /// A face as `describe` makes it: family (name ID 16, else 1), Windows
    /// family (1), full name (4) and weight.
    fn face(family: &str, win_family: &str, full_name: &str, weight: u32) -> Face {
        Face { family: family.into(), win_family: win_family.into(), full_name: full_name.into(), weight, stretch: 5, ..Face::default() }
    }

    /// The faces of OTW's set (scripts/fonts.manifest), named as their
    /// files name them.
    fn the_set() -> Vec<Face> {
        vec![
            face("Liberation Sans", "Liberation Sans", "Liberation Sans", 400),
            face("Liberation Serif", "Liberation Serif", "Liberation Serif", 400),
            face("Liberation Mono", "Liberation Mono", "Liberation Mono", 400),
            face("Carlito", "Carlito", "Carlito", 400),
            face("Carlito", "Carlito", "Carlito Bold", 700),
            face("Caladea", "Caladea", "Caladea", 400),
            face("Gelasio", "Gelasio", "Gelasio Regular", 400),
            face("Selawik", "Selawik", "Selawik", 400),
            face("Selawik", "Selawik", "Selawik Bold", 700),
            face("Selawik", "Selawik Light", "Selawik Light", 300),
            face("Selawik", "Selawik Semilight", "Selawik Semilight", 300),
            face("Selawik", "Selawik Semibold", "Selawik Semibold", 600),
            face("Inconsolata", "Inconsolata SemiExpanded", "Inconsolata SemiExpanded", 400),
            face("Inconsolata", "Inconsolata SemiExpanded Bold", "Inconsolata SemiExpanded Bold", 700),
            face("Tahoma", "Tahoma", "Tahoma", 400),
            face("Tahoma", "Tahoma", "Tahoma Bold", 700),
            face("Symbol", "Symbol", "Symbol", 400),
            face("DejaVu Sans", "DejaVu Sans", "DejaVu Sans", 400),
            face("DejaVu Sans Mono", "DejaVu Sans Mono", "DejaVu Sans Mono", 400),
            face("DejaVu Serif", "DejaVu Serif", "DejaVu Serif", 400),
            face("Droid Sans Fallback", "Droid Sans Fallback", "Droid Sans Fallback", 400),
            face("NanumGothic", "NanumGothic", "NanumGothic", 400),
            face("Noto Emoji", "Noto Emoji", "Noto Emoji Regular", 400),
        ]
    }

    fn db_of(faces: Vec<Face>) -> FontDb {
        let families = families_of(&faces);
        FontDb { files: Vec::new(), faces, families, data: Mutex::new(HashMap::new()), parsed: Mutex::new(HashMap::new()), io: Arc::new(Disk), tables: Mutex::new(Tables::default()) }
    }

    /// The full names of the faces a name finds.
    fn found(db: &FontDb, name: &str) -> Vec<String> {
        let Some(family) = db.family_index(name) else { return Vec::new() };
        let mut names: Vec<String> = db.families[family].faces.iter().map(|&f| db.faces[f].full_name.clone()).collect();
        names.sort();
        names
    }

    #[test]
    fn windows_names_find_the_fonts_standing_in_for_them() {
        let db = db_of(the_set());
        assert_eq!(found(&db, "Arial"), ["Liberation Sans"]);
        assert_eq!(found(&db, "times new roman"), ["Liberation Serif"]);
        assert_eq!(found(&db, "Courier New"), ["Liberation Mono"]);
        assert_eq!(found(&db, "Calibri"), ["Carlito", "Carlito Bold"]);
        assert_eq!(found(&db, "Calibri Light"), ["Carlito", "Carlito Bold"]);
        assert_eq!(found(&db, "Cambria"), ["Caladea"]);
        assert_eq!(found(&db, "Georgia"), ["Gelasio Regular"]);
        assert_eq!(found(&db, "Segoe UI"), ["Selawik", "Selawik Bold", "Selawik Light", "Selawik Semibold", "Selawik Semilight"]);
        // A Segoe UI weight with a family of its own is that face alone.
        assert_eq!(found(&db, "Segoe UI Semibold"), ["Selawik Semibold"]);
        assert_eq!(found(&db, "Segoe UI Light"), ["Selawik Light"]);
        assert_eq!(found(&db, "Segoe UI Semilight"), ["Selawik Semilight"]);
        // Inconsolata SemiExpanded, with its bold (a Windows family of its own).
        assert_eq!(found(&db, "Consolas"), ["Inconsolata SemiExpanded", "Inconsolata SemiExpanded Bold"]);
        assert_eq!(found(&db, "Microsoft Sans Serif"), ["Liberation Sans"], "its advances (#1261)");
        assert_eq!(found(&db, "Verdana"), ["DejaVu Sans"]);
        assert_eq!(found(&db, "Lucida Console"), ["DejaVu Sans Mono"]);
        assert_eq!(found(&db, "Segoe UI Emoji"), ["Noto Emoji Regular"]);
        for cjk in ["MS Gothic", "SimSun", "Microsoft YaHei", "PMingLiU", "Meiryo", "ＭＳ ゴシック", "宋体"] {
            assert_eq!(found(&db, cjk), ["Droid Sans Fallback"], "{cjk}");
        }
        for korean in ["Malgun Gothic", "Gulim", "맑은 고딕"] {
            assert_eq!(found(&db, korean), ["NanumGothic"], "{korean}");
        }
        // Real fonts of the set are themselves, not stand-ins.
        assert_eq!(found(&db, "Tahoma"), ["Tahoma", "Tahoma Bold"]);
        assert_eq!(found(&db, "Symbol"), ["Symbol"]);
        assert!(db.family_index("Wingdings").is_none(), "not in this set: no stand-in with other letters");
    }

    #[test]
    fn substituted_names_find_their_fonts() {
        assert_eq!(substitute("MS Shell Dlg 2"), "Tahoma");
        assert_eq!(substitute("ms shell dlg"), "Microsoft Sans Serif");
        assert_eq!(substitute("Helv"), "Microsoft Sans Serif", "Helv, MS Sans Serif, Microsoft Sans Serif");
        assert_eq!(substitute("Tms Rmn"), "Times New Roman");
        assert_eq!(substitute("Helvetica"), "Arial");
        assert_eq!(substitute("Calibri"), "Calibri");
        let db = db_of(the_set());
        assert_eq!(found(&db, "MS Shell Dlg 2"), ["Tahoma", "Tahoma Bold"]);
        assert_eq!(found(&db, "MS Shell Dlg"), ["Liberation Sans"]);
        assert_eq!(found(&db, "Helvetica"), ["Liberation Sans"]);
        assert_eq!(found(&db, "Courier"), ["Liberation Mono"]);
    }

    #[test]
    fn without_the_set_a_host_font_stands_in() {
        let db = db_of(vec![face("DejaVu Sans", "DejaVu Sans", "DejaVu Sans", 400), face("DejaVu Sans Mono", "DejaVu Sans Mono", "DejaVu Sans Mono", 400)]);
        assert_eq!(found(&db, "Calibri"), ["DejaVu Sans"]);
        assert_eq!(found(&db, "Segoe UI Semibold"), ["DejaVu Sans"]);
        assert_eq!(found(&db, "Consolas"), ["DejaVu Sans Mono"]);
        assert_eq!(found(&db, "MS Shell Dlg 2"), ["DejaVu Sans"], "Tahoma's stand-in");
        assert!(db.family_index("SimSun").is_none());
    }

    /// The manifest's fonts: (file, Windows family).
    fn manifest_fonts() -> Vec<(String, String)> {
        include_str!("../../../../scripts/fonts.manifest")
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("font "))
            .map(|l| {
                let fields: Vec<&str> = l.split('|').map(str::trim).collect();
                (fields[3].to_string(), fields[4].to_string())
            })
            .collect()
    }

    #[test]
    fn each_windows_name_has_a_font_of_the_set_first() {
        let families: Vec<String> = manifest_fonts().into_iter().map(|(_, family)| family).collect();
        let in_set = |name: &str| families.iter().any(|f| f == name || name.strip_prefix(f.as_str()).is_some_and(|rest| rest.starts_with(' ')));
        for (alias, targets) in ALIASES {
            if targets[0] == "OTW Caption Icons" || OWN_NAMES.contains(alias) {
                continue;
            }
            assert!(in_set(targets[0]), "{alias}: {} is not in scripts/fonts.manifest", targets[0]);
        }
        for (name, value) in registry_substitutes() {
            assert!(name.is_ascii() && value.is_ascii(), "{name}");
        }
        for own in OWN_NAMES {
            assert!(families.iter().any(|f| f == own), "{own}");
        }
    }

    #[test]
    fn the_committed_fonts_folder_is_the_manifests_set() {
        // fonts/ is what scripts/fetch-fonts.py installs: the manifest's fonts,
        // its licenses in LICENSES with the index, and nothing else.
        let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("fonts");
        let listed = |path: &std::path::Path| -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(path).unwrap().map(|e| e.unwrap()).filter(|e| e.file_type().unwrap().is_file()).map(|e| e.file_name().into_string().unwrap()).collect();
            names.sort();
            names
        };
        let mut fonts: Vec<String> = manifest_fonts().into_iter().map(|(file, _)| file).collect();
        fonts.sort();
        assert_eq!(listed(&dir), fonts, "fonts/ differs from scripts/fonts.manifest: run scripts/fetch-fonts.py");
        let mut licenses: Vec<String> = include_str!("../../../../scripts/fonts.manifest")
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("license "))
            .map(|l| l.split('|').nth(3).unwrap().trim().to_string())
            .chain(["FONTS.TXT".to_string()])
            .collect();
        licenses.sort();
        assert_eq!(listed(&dir.join("LICENSES")), licenses);
        for file in &fonts {
            let head = std::fs::read(dir.join(file)).unwrap();
            assert!(if file.ends_with(".otf") { head.starts_with(b"OTTO") } else { head.starts_with(&[0, 1, 0, 0]) || head.starts_with(b"true") }, "{file}: not a font");
        }
    }

    #[test]
    fn the_manifest_pins_every_source() {
        let text = include_str!("../../../../scripts/fonts.manifest");
        let mut sources = Vec::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let fields: Vec<&str> = line.split('|').map(str::trim).collect();
            match fields[0] {
                "source" => {
                    assert_eq!(fields.len(), 6, "{line}");
                    assert!(fields[4].len() == 64 && fields[4].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{line}");
                    assert!(fields[5].starts_with("https://"), "{line}");
                    sources.push(fields[1]);
                }
                "font" | "license" => assert!(sources.contains(&fields[1]), "{line}: no such source"),
                _ => panic!("{line}"),
            }
        }
        // Every font has a license (its source id's first part: carlito-*).
        let licensed: Vec<&str> = text.lines().filter(|l| l.trim().starts_with("license ")).map(|l| l.split('|').nth(1).unwrap().trim().split('-').next().unwrap()).collect();
        for line in text.lines().filter(|l| l.trim().starts_with("font ")) {
            let source = line.split('|').nth(1).unwrap().trim();
            assert!(licensed.contains(&source.split('-').next().unwrap()), "{line}: no license");
        }
        // The file names fit C:\WINDOWS\FONTS and are unique.
        let files: Vec<String> = manifest_fonts().into_iter().map(|(file, _)| file.to_ascii_uppercase()).collect();
        let mut unique = files.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), files.len());
        assert!(files.iter().all(|f| f.ends_with(".TTF") || f.ends_with(".OTF")));
    }

    // ── Variable fonts (#374) ──

    fn noto_emoji() -> FaceData {
        let path = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("fonts").join("NotoEmoji-Regular.ttf");
        FaceData::parse(Arc::new(std::fs::read(path).unwrap()), 0)
    }

    fn points(contours: &[Vec<(f32, f32, bool)>]) -> Vec<(f32, f32)> {
        contours.iter().flatten().map(|&(x, y, _)| (x, y)).collect()
    }

    fn near(got: &[(f32, f32)], want: &[(f32, f32)], within: f32) -> bool {
        got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g.0 - w.0).abs() <= within && (g.1 - w.1).abs() <= within)
    }

    #[test]
    fn a_variable_fonts_glyphs_at_a_weight_are_the_instance_fonttools_makes() {
        // Noto Emoji's '#' and U+1F600 at weights 700, 300 and 550, as
        // fontTools' instancer makes them (fontTools.varLib.instancer;
        // it rounds each variation's inferred deltas: within half a unit).
        let data = noto_emoji();
        assert_eq!(data.axes().len(), 1);
        let hash = data.glyph_index(u32::from('#'));
        assert_eq!(hash, 4);
        let at_700 = [(946.0, 135.0), (1004.0, 452.0), (818.0, 452.0), (818.0, 614.0), (1034.0, 614.0), (1071.0, 794.0), (874.0, 794.0), (874.0, 957.0), (1100.0, 957.0), (1161.0, 1276.0), (1332.0, 1276.0), (1271.0, 957.0), (1426.0, 957.0), (1487.0, 1276.0), (1655.0, 1276.0), (1594.0, 957.0), (1782.0, 957.0), (1782.0, 794.0), (1564.0, 794.0), (1527.0, 614.0), (1729.0, 614.0), (1729.0, 452.0), (1497.0, 452.0), (1436.0, 135.0), (1265.0, 135.0), (1326.0, 452.0), (1174.0, 452.0), (1114.0, 135.0), (1204.0, 614.0), (1358.0, 614.0), (1394.0, 794.0), (1241.0, 794.0)];
        let at_300 = [(990.0, 135.0), (1060.0, 498.0), (828.0, 498.0), (828.0, 536.0), (1066.0, 536.0), (1132.0, 874.0), (890.0, 874.0), (890.0, 912.0), (1138.0, 912.0), (1209.0, 1277.0), (1249.0, 1277.0), (1178.0, 912.0), (1497.0, 912.0), (1567.0, 1277.0), (1607.0, 1277.0), (1537.0, 912.0), (1772.0, 912.0), (1772.0, 874.0), (1530.0, 874.0), (1465.0, 536.0), (1710.0, 536.0), (1710.0, 498.0), (1458.0, 498.0), (1388.0, 135.0), (1348.0, 135.0), (1418.0, 498.0), (1100.0, 498.0), (1030.0, 135.0), (1106.0, 536.0), (1425.0, 536.0), (1490.0, 874.0), (1172.0, 874.0)];
        assert_eq!(data.normalize(&[700.0]), [1.0]);
        assert_eq!(data.normalize(&[300.0]), [-1.0]);
        assert!(near(&points(&data.outline_at(hash, &data.normalize(&[700.0]))), &at_700, 0.5));
        assert!(near(&points(&data.outline_at(hash, &data.normalize(&[300.0]))), &at_300, 0.5));
        assert_eq!(data.outline_at(hash, &[0.0]), data.outline(hash), "the default instance: the glyph as it is");
        let face = data.glyph_index(0x1F600);
        let at_550 = [(1300.0, -342.5), (1076.0, -342.5), (693.5, -185.0), (409.0, 98.0), (250.0, 477.5), (250.0, 700.0), (250.0, 922.5), (409.0, 1302.0), (693.5, 1585.0), (1076.0, 1742.5), (1300.0, 1742.5), (1524.0, 1742.5), (1906.5, 1585.0), (2191.0, 1302.0), (2350.0, 922.5), (2350.0, 700.0), (2350.0, 478.0), (2191.0, 98.0), (1906.5, -185.0), (1524.0, -342.5)];
        let got = points(&data.outline_at(face, &data.normalize(&[550.0])));
        assert_eq!(got.len(), 124);
        assert!(near(&got[..20], &at_550, 0.5), "{:?}", &got[..20]);
        // Its metrics: the instance's box, the advance (HVAR: the same at
        // every weight in this font).
        let metrics = data.glyph_metrics_at(hash, &[1.0]);
        assert_eq!(metrics[..3], [818, 2600, 2600 - 1782]);
        assert_eq!(data.advance_at(hash, &[1.0]), 2600);
    }

    #[test]
    fn gvar_moves_a_glyphs_points_infers_the_rest_and_changes_its_advance() {
        let data = FaceData::parse(Arc::new(crate::win32::fontvar::test_font::variable_font()), 0);
        let square = [(0.0, 0.0), (0.0, 500.0), (500.0, 500.0), (500.0, 0.0)];
        assert_eq!(points(&data.outline(1)), square);
        // At 900 (+1): points 0 and 2 as given, 1 and 3 inferred from
        // them; the right phantom point 100 further.
        let heavy = data.normalize(&[900.0]);
        assert_eq!(points(&data.outline_at(1, &heavy)), [(0.0, 0.0), (0.0, 550.0), (600.0, 550.0), (600.0, 0.0)]);
        assert_eq!(data.advance_at(1, &heavy), 700);
        assert_eq!(data.glyph_metrics_at(1, &heavy), [0, 700, 100, 250, 1000, 200, 800]);
        // Half way (650): half the deltas.
        let half = data.normalize(&[650.0]);
        assert_eq!(half, [0.5]);
        assert_eq!(points(&data.outline_at(1, &half)), [(0.0, 0.0), (0.0, 525.0), (550.0, 525.0), (550.0, 0.0)]);
        assert_eq!(data.advance_at(1, &half), 650);
        // Towards 100 the square has no variation.
        assert_eq!(points(&data.outline_at(1, &data.normalize(&[100.0]))), square);
        assert_eq!(data.advance_at(1, &data.normalize(&[100.0])), 600);
        // The composite: its component 10 right, moved back towards 100
        // (a shared tuple, every point); at 900 the component varies.
        let placed: Vec<(f32, f32)> = square.iter().map(|&(x, y)| (x + 10.0, y)).collect();
        assert_eq!(points(&data.outline(2)), placed);
        assert_eq!(points(&data.outline_at(2, &data.normalize(&[100.0]))), square);
        assert_eq!(points(&data.outline_at(2, &data.normalize(&[250.0]))), [(5.0, 0.0), (5.0, 500.0), (505.0, 500.0), (505.0, 0.0)]);
        assert_eq!(points(&data.outline_at(2, &heavy)), [(10.0, 0.0), (10.0, 550.0), (610.0, 550.0), (610.0, 0.0)]);
        // Drawn: a wider square at 900.
        let plain = render(&data, &[(1, 0.0, 10.0)], [0.01, 0.0, 0.0, 0.01]);
        let wide = render_at(&data, &[(1, 0.0, 10.0)], [0.01, 0.0, 0.0, 0.01], &heavy);
        assert_eq!((plain.right - plain.left, wide.right - wide.left), (6, 7));
    }

    fn full_variable_font() -> Arc<Vec<u8>> {
        Arc::new(crate::win32::fontvar::test_font::full_variable_font())
    }

    #[test]
    fn a_variable_fonts_named_instances_are_faces_of_their_own() {
        let data = full_variable_font();
        let faces = describe_all(&data, 3, 0, 0);
        let names: Vec<(&str, &str, &str, &str, &str, u32)> = faces
            .iter()
            .map(|f| (f.face_name.as_str(), f.full_name.as_str(), f.postscript.as_str(), f.win_family.as_str(), f.win_subfamily.as_str(), f.weight))
            .collect();
        // The default (Regular, 400) once, then the other instances:
        // GDI's family the instance's name unless it is Regular, Italic,
        // Bold or Bold Italic.
        assert_eq!(
            names,
            [
                ("Regular", "Test Var Regular", "TestVar-Regular", "Test Var", "Regular", 400),
                ("Thin", "Test Var Thin", "TestVar-Thin", "Test Var Thin", "Regular", 100),
                ("Bold", "Test Var Bold", "TestVar-Bold", "Test Var", "Bold", 700),
                ("Black", "Test Var Black", "TestVar-Heavy", "Test Var Black", "Regular", 900),
            ]
        );
        assert!(faces.iter().all(|f| f.family == "Test Var" && f.file == 3 && f.index == 0));
        assert_eq!(faces.iter().map(|f| f.instance.clone()).collect::<Vec<_>>(), [vec![], vec![100.0], vec![700.0], vec![900.0]]);
        assert!(describe_all(&crate::win32::fontvar::test_font::variable_font(), 0, 0, 0).is_empty(), "no name table: no face");
    }

    #[test]
    fn mvar_varies_an_instances_ascent_and_x_height() {
        let data = full_variable_font();
        let faces = describe_all(&data, 0, 0, 0);
        let metrics = |f: &Face| (f.ascent, f.descent, f.win_ascent, f.win_descent, f.x_height, f.cap_height);
        // Towards 900 the Windows ascent grows by up to 100 and the
        // x-height by up to 50; towards 100 nothing varies.
        assert_eq!(metrics(&faces[0]), (900, 250, 900, 250, 450, 650));
        assert_eq!(metrics(&faces[1]), (900, 250, 900, 250, 450, 650), "Thin");
        assert_eq!(metrics(&faces[2]), (960, 250, 960, 250, 480, 650), "Bold, 0.6 of the way");
        assert_eq!(metrics(&faces[3]), (1000, 250, 1000, 250, 500, 650), "Black");
        // Varied from an instance to other values: from its own.
        let tables = table_directory(&data, 0);
        let back = vary(&faces[3], &data, &tables, &[400.0]);
        assert_eq!((metrics(&back), back.weight, back.instance.clone()), (metrics(&faces[0]), 400, vec![]));
        let half = vary(&faces[0], &data, &tables, &[650.0]);
        assert_eq!((metrics(&half), half.weight, half.instance.clone()), ((950, 250, 950, 250, 475, 650), 650, vec![650.0]));
    }

    #[test]
    fn a_font_database_lists_the_instances_in_one_family_and_draws_each() {
        let db = FontDb::from_bytes(vec![("TESTVAR.TTF".into(), full_variable_font())]);
        assert_eq!(db.faces.len(), 4);
        assert_eq!(db.families.len(), 1);
        assert_eq!(db.families[0].faces, [0, 1, 2, 3]);
        let bold = db.best_match(0, 700, 5, 0).unwrap();
        assert_eq!(db.faces[bold].face_name, "Bold");
        assert_eq!(db.best_match(0, 400, 5, 0), Some(0));
        // Axis values to the face of their instance: a named one's, else
        // the default's.
        assert_eq!(db.instance_face(0, &[700.0]), bold);
        assert_eq!(db.instance_face(bold, &[]), 0);
        assert_eq!(db.instance_face(bold, &[650.0]), 0);
        assert_eq!(db.instance_face(bold, &[700.0]), bold);
        // Bold's data draws and measures glyphs at 700 (0.6): the square
        // 60 wider and 30 taller, its advance 60 more.
        let data = db.face_data(bold);
        assert_eq!(data.coords, data.normalize(&[700.0]));
        assert!(near(&points(&data.outline(1)), &[(0.0, 0.0), (0.0, 530.0), (560.0, 530.0), (560.0, 0.0)], 0.01));
        assert_eq!(data.horizontal(1), (660, 0));
        assert_eq!(data.glyph_metrics(1), data.glyph_metrics_at(1, &data.normalize(&[700.0])));
        let drawn = render(&data, &[(1, 0.0, 10.0)], [0.01, 0.0, 0.0, 0.01]);
        let at_700 = render_at(&db.face_data(0), &[(1, 0.0, 10.0)], [0.01, 0.0, 0.0, 0.01], &data.coords);
        assert_eq!((drawn.left, drawn.right, drawn.coverage.clone()), (at_700.left, at_700.right, at_700.coverage));
        assert!(drawn.right > render(&db.face_data(0), &[(1, 0.0, 10.0)], [0.01, 0.0, 0.0, 0.01]).right);
        // The default's at the default.
        let regular = db.face_data(0);
        assert!(regular.coords.is_empty());
        assert_eq!(regular.horizontal(1), (600, 0));
        assert_eq!(points(&regular.outline(1)), [(0.0, 0.0), (0.0, 500.0), (500.0, 500.0), (500.0, 0.0)]);
        // At the default's values an instance is the default.
        assert!(FaceData::parse(full_variable_font(), 0).at(&[400.0]).coords.is_empty());
    }

    #[test]
    fn vmtx_gives_vertical_metrics_and_vvar_varies_the_advance_height() {
        let data = FaceData::parse(full_variable_font(), 0);
        // The square's top 100 below its vertical origin, 1000 high.
        assert_eq!(data.glyph_metrics(1), [0, 600, 100, 100, 1000, 400, 600]);
        // At 900: 40 higher (VVAR), its top 50 further up.
        assert_eq!(data.glyph_metrics_at(1, &[1.0]), [0, 700, 100, 50, 1040, 440, 600]);
        assert_eq!(data.glyph_metrics_at(2, &[1.0])[4], 1000, "glyph 2's height does not vary");
        // An empty glyph: its origin the top side bearing.
        assert_eq!(data.glyph_metrics(0)[3..], [100, 1000, 900, 100]);
    }

    /// An sfnt of these tables.
    fn sfnt(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut out = vec![0, 1, 0, 0];
        out.extend_from_slice(&(tables.len() as u16).to_be_bytes());
        out.extend_from_slice(&[0; 6]);
        let mut at = 12 + 16 * tables.len();
        let mut body = Vec::new();
        for (tag, data) in tables {
            out.extend_from_slice(*tag);
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&(at as u32).to_be_bytes());
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            body.extend_from_slice(data);
            while body.len() % 4 != 0 {
                body.push(0);
            }
            at = 12 + 16 * tables.len() + body.len();
        }
        out.extend_from_slice(&body);
        out
    }

    /// A font of no glyphs, named "Test", with this OS/2 fsSelection,
    /// Windows ascent and descent, and typographic ascent and descent.
    fn font_with_metrics(selection: u16, win: (u16, u16), typo: (i16, i16)) -> Vec<u8> {
        let name = {
            let text: Vec<u8> = "Test".encode_utf16().flat_map(u16::to_be_bytes).collect();
            let mut t = vec![0, 0, 0, 1, 0, 18];
            for v in [3u16, 1, 0x409, 1, text.len() as u16, 0] {
                t.extend_from_slice(&v.to_be_bytes());
            }
            t.extend_from_slice(&text);
            t
        };
        let mut head = vec![0u8; 54];
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        let mut hhea = vec![0u8; 36];
        hhea[4..6].copy_from_slice(&900u16.to_be_bytes());
        hhea[6..8].copy_from_slice(&(-300i16).to_be_bytes());
        let mut os2 = vec![0u8; 96];
        os2[0..2].copy_from_slice(&4u16.to_be_bytes());
        os2[4..6].copy_from_slice(&400u16.to_be_bytes());
        os2[6..8].copy_from_slice(&5u16.to_be_bytes());
        os2[62..64].copy_from_slice(&selection.to_be_bytes());
        os2[68..70].copy_from_slice(&typo.0.to_be_bytes());
        os2[70..72].copy_from_slice(&typo.1.to_be_bytes());
        os2[74..76].copy_from_slice(&win.0.to_be_bytes());
        os2[76..78].copy_from_slice(&win.1.to_be_bytes());
        sfnt(&[(b"OS/2", os2), (b"glyf", vec![0; 4]), (b"head", head), (b"hhea", hhea), (b"loca", vec![0; 4]), (b"maxp", vec![0, 0, 0x50, 0, 0, 0]), (b"name", name)])
    }

    #[test]
    fn a_font_asking_for_its_typographic_metrics_gets_them() {
        // Inconsolata's: USE_TYPO_METRICS, a line of 859 + 190 where the
        // Windows metrics say 1004 + 454.
        let data = font_with_metrics(0x40 | 0x80, (1004, 454), (859, -190));
        let face = describe(&data, 0, 0, 0).expect("a face");
        assert_eq!(face.family, "Test");
        assert_eq!((face.ascent, face.descent), (859, 190));
        assert_eq!((face.win_ascent, face.win_descent), (1004, 454), "GDI's cell stays");
        // Without the flag, the Windows metrics (DejaVu, Liberation...).
        let face = describe(&font_with_metrics(0x40, (1004, 454), (859, -190)), 0, 0, 0).unwrap();
        assert_eq!((face.ascent, face.descent), (1004, 454));
        assert_eq!((face.win_ascent, face.win_descent), (1004, 454));
    }
}
