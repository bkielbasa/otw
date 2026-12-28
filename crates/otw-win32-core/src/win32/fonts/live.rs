//! The font database while OTW runs (#2445): a font installed or removed
//! is in (or out of) it at once, for every program, without a restart.
//!
//! Everything that draws text keeps places in the database (a face's and
//! a family's number: GDI's realised fonts, DirectWrite's objects of
//! running programs, the glyph caches), so the database never moves what
//! it has: a change makes a new database with the same files, faces and
//! families at the same numbers, the new fonts after them, and what a
//! removed font had left nameless (no name finds it, no family lists it).
//! The new one takes the old one's place ([`super::db`]); the old one
//! stays for whoever still holds it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use super::{files, limits, target_faces, Face, Family, FontDb, FontFile, Tables, ALIASES};

/// The database in use once a font was installed or removed.
static CURRENT: AtomicPtr<FontDb> = AtomicPtr::new(core::ptr::null_mut());
/// Counts the changes ([`generation`]).
static GENERATION: AtomicU32 = AtomicU32::new(0);
/// One change at a time.
static CHANGING: Mutex<()> = Mutex::new(());

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// A unit test's own database (this thread only): what it installs
    /// is not in the other tests' fonts.
    static TEST_DB: core::cell::Cell<Option<&'static FontDb>> = const { core::cell::Cell::new(None) };
}

/// The database that took the first one's place, if any.
pub(super) fn current() -> Option<&'static FontDb> {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_DB.with(core::cell::Cell::get);
    }
    // Only ever a leaked database's address, or null.
    unsafe { CURRENT.load(Ordering::Acquire).as_ref() }
}

/// This thread's unit test starts again with the fonts of the start, as
/// after a restart.
#[cfg(any(test, feature = "testing"))]
pub fn forget_changes() {
    TEST_DB.with(|db| db.set(None));
}

/// Which set of fonts the database has: another number after each font
/// installed or removed (what was measured in a font is then looked up
/// again: `ttfont::State::generation`).
pub fn generation() -> u32 {
    GENERATION.load(Ordering::Relaxed)
}

/// Put the font files `add` (host paths) into the database and take
/// those of `gone` out, for every program. Whether anything changed.
pub fn change(add: &[PathBuf], gone: &[PathBuf]) -> bool {
    let _one = CHANGING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let old = super::db();
    let Some(new) = old.with_changes(add, gone) else { return false };
    let new: &'static FontDb = Box::leak(Box::new(new));
    GENERATION.fetch_add(1, Ordering::Relaxed);
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        TEST_DB.with(|db| db.set(Some(new)));
        return true;
    }
    CURRENT.store(new as *const FontDb as *mut FontDb, Ordering::Release);
    // What the old one had read is the new one's now; a removed font's
    // bytes are let go.
    old.data.lock().expect("font cache").clear();
    old.parsed.lock().expect("font cache").clear();
    *old.tables.lock().expect("font cache") = Tables::default();
    true
}

/// A face of a font that was removed: where it was, with no names.
fn nameless(face: &Face) -> Face {
    Face { family: String::new(), face_name: String::new(), full_name: String::new(), postscript: String::new(), win_family: String::new(), win_subfamily: String::new(), ..face.clone() }
}

impl FontDb {
    /// Whether family `family` still has fonts: a removed font's keeps
    /// its number, for the objects of running programs, and is in no
    /// count or list a program gets (#2475).
    pub fn has_family(&self, family: usize) -> bool {
        self.families.get(family).is_some_and(|f| !f.faces.is_empty())
    }

    /// A family for a name no font has, when Arial is not there either.
    pub fn any_family(&self) -> Option<usize> {
        (0..self.families.len()).find(|&family| self.has_family(family))
    }

    /// Whether file `file` is still one of the fonts (not removed).
    pub fn has_file(&self, file: usize) -> bool {
        self.faces.iter().any(|f| f.file == file && !f.family.is_empty())
    }

    /// This database with the font files `add` after its own and without
    /// those of `gone` (both host paths; a path in both is read again: a
    /// font replaced). Files, faces and families keep their numbers. None
    /// when nothing changes: no file of `gone` is here, and each of `add`
    /// is here already or has no face OTW draws.
    pub fn with_changes(&self, add: &[PathBuf], gone: &[PathBuf]) -> Option<FontDb> {
        let on_disk = |f: &FontFile| f.embedded.is_none() && !f.path.as_os_str().is_empty();
        let gone_files: Vec<usize> = (0..self.files.len()).filter(|&i| on_disk(&self.files[i]) && gone.contains(&self.files[i].path) && self.has_file(i)).collect();
        let mut files: Vec<FontFile> =
            self.files.iter().map(|f| FontFile { path: f.path.clone(), guest_name: f.guest_name.clone(), size: f.size, embedded: f.embedded }).collect();
        let mut faces: Vec<Face> = self.faces.iter().map(|f| if gone_files.contains(&f.file) { nameless(f) } else { f.clone() }).collect();
        let first_new = faces.len();
        for path in add {
            let here = (0..self.files.len()).any(|i| on_disk(&self.files[i]) && self.files[i].path == *path && self.has_file(i) && !gone_files.contains(&i));
            if here || files[self.files.len()..].iter().any(|f| f.path == *path) {
                continue;
            }
            let Some(size) = std::fs::metadata(path).ok().map(|m| m.len()) else { continue };
            let Some(data) = files::read_headers(&*self.io, path, size) else { continue };
            let file = files.len();
            let found = limits::faces(&data, file);
            if found.is_empty() {
                continue;
            }
            // A name of its own in the guest's fonts folder (a removed
            // font's name is free again).
            let base = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().to_uppercase();
            let taken = |name: &str| files.iter().enumerate().any(|(i, f)| f.guest_name == name && (i >= self.files.len() || (self.has_file(i) && !gone_files.contains(&i))));
            let guest_name = (1..).map(|n| if n == 1 { base.clone() } else { format!("{n}_{base}") }).find(|name| !taken(name)).expect("a free name");
            files.push(FontFile { path: path.clone(), guest_name, size, embedded: None });
            faces.extend(found);
        }
        if gone_files.is_empty() && faces.len() == first_new {
            return None;
        }
        let families = changed_families(&self.families, &faces, first_new);
        let kept = |file: &usize| !gone_files.contains(file);
        let data: HashMap<_, _> = self.data.lock().expect("font cache").iter().filter(|(file, _)| kept(*file)).map(|(k, v)| (*k, v.clone())).collect();
        let parsed: HashMap<_, _> = self.parsed.lock().expect("font cache").iter().filter(|(face, _)| kept(&self.faces[**face].file)).map(|(k, v)| (*k, v.clone())).collect();
        let tables = {
            let old = self.tables.lock().expect("font cache");
            Tables {
                directories: old.directories.iter().filter(|((file, _), _)| kept(file)).map(|(k, v)| (*k, v.clone())).collect(),
                read: old.read.iter().filter(|((file, _, _), _)| kept(file)).map(|(k, v)| (*k, v.clone())).collect(),
            }
        };
        Some(FontDb { files, faces, families, data: Mutex::new(data), parsed: Mutex::new(parsed), io: self.io.clone(), tables: Mutex::new(tables) })
    }
}

/// The families after a change, each at its number: `old`'s without the
/// faces that lost their names, the faces from `first_new` on in the
/// family of their name (a new one after the others when there is none),
/// and each Windows name ([`ALIASES`]) standing for what is there now.
/// A family that had the name of a new font only as a stand-in for it
/// (Arial: Liberation Sans) becomes the font's own; one left without
/// faces stands in again, or has no name any more.
fn changed_families(old: &[Family], faces: &[Face], first_new: usize) -> Vec<Family> {
    let mut families: Vec<Family> = old.iter().map(|f| Family { name: f.name.clone(), faces: f.faces.iter().copied().filter(|&i| !faces[i].family.is_empty()).collect() }).collect();
    for (index, face) in faces.iter().enumerate().skip(first_new) {
        match families.iter_mut().find(|f| f.name.eq_ignore_ascii_case(&face.family)) {
            Some(family) => {
                family.faces.retain(|&i| faces[i].family.eq_ignore_ascii_case(&face.family));
                family.faces.push(index);
            }
            None => families.push(Family { name: face.family.clone(), faces: vec![index] }),
        }
    }
    let own: Vec<Family> = families.iter().filter(|f| f.faces.iter().any(|&i| faces[i].family.eq_ignore_ascii_case(&f.name))).cloned().collect();
    for (alias, targets) in ALIASES {
        let at = families.iter().position(|f| f.name.eq_ignore_ascii_case(alias));
        if at.is_some_and(|at| !families[at].faces.is_empty()) {
            continue;
        }
        let Some(found) = targets.iter().map(|t| target_faces(faces, &own, t)).find(|found| !found.is_empty()) else { continue };
        match at {
            Some(at) => families[at].faces = found,
            None => families.push(Family { name: alias.to_string(), faces: found }),
        }
    }
    for family in &mut families {
        if family.faces.is_empty() {
            family.name = String::new();
        }
    }
    families
}
