//! What an object directory holds (#2210, NtQueryDirectoryObject): the
//! named objects processes share, by their native names. OTW keeps one
//! table of names for every directory (`Kernel::names`, by
//! [`super::object_name`]), so a directory is the names that start with
//! its path; one in it is there while an object is below it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::{Kernel, Object};

/// The type's name of a named object, as Windows' object manager has it.
fn type_name(object: &Object) -> Option<&'static str> {
    Some(match object {
        Object::Section { .. } | Object::ReservedSection { .. } | Object::FileMapping { .. } => "Section",
        Object::Event { .. } => "Event",
        Object::Mutex { .. } => "Mutant",
        Object::Semaphore { .. } => "Semaphore",
        Object::Timer { .. } => "Timer",
        Object::Job { .. } => "Job",
        _ => return None,
    })
}

/// The native name of the object kept as `key`: `\BaseNamedObjects`' for
/// a `Global\` one, the session's directory's for one with no prefix, the
/// key itself for one made by its native name in another directory.
fn native_name(key: &str) -> String {
    if key.starts_with('\\') {
        return key.to_string();
    }
    if key.starts_with("AppContainerNamedObjects\\") {
        return format!("\\Sessions\\{}\\{key}", super::SESSION);
    }
    match key.strip_prefix("Global\\") {
        Some(name) => format!("\\BaseNamedObjects\\{name}"),
        None => format!("\\Sessions\\{}\\BaseNamedObjects\\{key}", super::SESSION),
    }
}

/// The names in the directory `path` among `objects` (key, type), and
/// `links` (native names): (name, type), sorted. (Windows gives them in
/// the order of its hash of the names.)
pub fn list<'a>(path: &str, objects: impl Iterator<Item = (&'a str, &'static str)>, links: &'a [String]) -> Vec<(String, &'static str)> {
    let mut found = std::collections::BTreeMap::new();
    let links = links.iter().map(|link| (link.as_str(), "SymbolicLink"));
    for (key, kind) in objects.chain(links) {
        let native = native_name(key);
        // (A directory's name in any case, as object names compare.)
        let Some(rest) = native.get(..path.len()).filter(|start| start.eq_ignore_ascii_case(path)).and_then(|_| native[path.len()..].strip_prefix('\\')) else {
            continue;
        };
        match rest.split_once('\\') {
            Some((inner, _)) => found.entry(inner.to_string()).or_insert("Directory"),
            None => found.entry(rest.to_string()).or_insert(kind),
        };
    }
    found.into_iter().collect()
}

impl Kernel {
    /// What the directory `path` holds: (name, type), with `links` the
    /// symbolic links' names.
    pub fn directory(&self, path: &str, links: &[String]) -> Vec<(String, &'static str)> {
        let named = self.names.iter().filter_map(|(key, id)| Some((key.as_str(), type_name(self.objects.get(id)?)?)));
        list(path, named, links)
    }

    /// The directory `path` went with its last handle (#2369): the objects
    /// named below it live on by their handles, named below `apart` from
    /// now on, which no path meets (a directory made anew by the name
    /// holds none of them).
    pub fn move_names(&mut self, path: &str, apart: &str) {
        let below = |key: &str| key.len() > path.len() && key.as_bytes()[path.len()] == b'\\' && key.get(..path.len()).is_some_and(|start| start.eq_ignore_ascii_case(path));
        let moved: Vec<String> = self.names.keys().filter(|key| below(key)).cloned().collect();
        for key in moved {
            if let Some(id) = self.names.remove(&key) {
                self.names.insert(format!("{apart}{}", &key[path.len()..]), id);
            }
        }
    }
}
