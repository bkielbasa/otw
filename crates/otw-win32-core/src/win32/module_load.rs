//! One load: what `LoadLibrary` has found, read and parsed for the DLLs
//! that come with the one asked for, so that each is done once (#3046).
//!
//! What a DLL needs is looked for before anything of it is mapped
//! (`missing_dependency`), and again as each import is loaded. A [`Load`]
//! keeps what the first look found until the DLL is loaded from it. It
//! lives as long as the one call of LoadLibrary: nothing here answers a
//! later load. A file a DllMain of the same load changed or removed is
//! seen by its size and time, and looked for again.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::{Bitness, FoundDll};
use crate::kernel::pe::PeImage;
use crate::win32::{sxs, ApiContext};

/// What a search is for: the places looked at, in order (they say the
/// name, and every folder that decides which file it is), the kind of DLL
/// taken, and whether a big one is read in parts.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Key {
    places: Vec<Vec<u8>>,
    wanted: Option<Bitness>,
    in_parts: bool,
}

impl Key {
    pub(super) fn of(ctx: &ApiContext, requested: &str, wanted: Option<Bitness>, in_parts: bool) -> Self {
        Self { places: super::search(ctx, requested, wanted), wanted, in_parts }
    }

    pub(super) fn places(&self) -> &[Vec<u8>] {
        &self.places
    }
}

/// A DLL found for one that needs it, not loaded yet.
pub(super) struct Dependency {
    pub(super) found: FoundDll,
    pub(super) image: Arc<PeImage>,
    /// What its own manifest depends on.
    pub(super) own: Option<Arc<sxs::Context>>,
}

#[derive(Default)]
pub(super) struct Load {
    found: HashMap<Key, Dependency>,
    /// The guest paths of the DLLs whose own needs are known to be there.
    checked: HashSet<Vec<u8>>,
}

impl Load {
    /// What an earlier look of this load found for `key`.
    pub(super) fn kept(&self, key: &Key) -> Option<&Dependency> {
        self.found.get(key)
    }

    pub(super) fn keep(&mut self, key: Key, dependency: Dependency) {
        self.found.insert(key, dependency);
    }

    /// The same, to load it: only while its file is as it was read.
    pub(super) fn take(&mut self, key: &Key) -> Option<Dependency> {
        let dependency = self.found.remove(key)?;
        if dependency.found.unchanged() {
            return Some(dependency);
        }
        self.checked.remove(&dependency.found.guest);
        None
    }

    /// Whether what the DLL at `guest` needs has been looked for.
    pub(super) fn is_checked(&self, guest: &[u8]) -> bool {
        self.checked.contains(guest)
    }

    /// Everything the DLLs at `guests` need is there.
    pub(super) fn checked(&mut self, guests: HashSet<Vec<u8>>) {
        self.checked.extend(guests);
    }
}

#[cfg(all(test, feature = "std"))]
#[path = "module_load_tests.rs"]
mod tests;

/// The file work of loading, counted for the tests.
#[derive(Clone, Copy)]
pub(super) enum Work {
    /// A walk of the search order.
    Search,
    /// A file opened to be read.
    Read,
    /// A file's headers, imports and exports parsed.
    Parse,
}

#[cfg(test)]
thread_local! {
    static DONE: std::cell::Cell<[u32; 3]> = const { std::cell::Cell::new([0; 3]) };
}

#[cfg_attr(not(test), allow(unused_variables))]
pub(super) fn count(work: Work) {
    #[cfg(test)]
    DONE.with(|done| {
        let mut now = done.get();
        now[work as usize] += 1;
        done.set(now);
    });
}

/// The searches, reads and parses of this thread since the last call.
#[cfg(test)]
pub(super) fn done() -> [u32; 3] {
    DONE.with(|done| done.replace([0; 3]))
}
