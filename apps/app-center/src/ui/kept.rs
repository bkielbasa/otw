//! Drawing objects made once and used by every paint (#1780): the
//! window's brushes by colour and its smoothed discs by size and colour.
//! A GDI call costs tens of microseconds in OTW, and a paint made, used
//! and deleted a brush for each of its fifty fills and a bitmap and a DC
//! for each rounded corner's disc. The window uses a handful of each; a
//! store that somehow fills up lets all go (their `Drop` frees them) and
//! starts again.

use std::collections::HashMap;
use std::hash::Hash;

/// What a window keeps, by key, at most `most` at once.
pub struct Kept<K, V> {
    most: usize,
    map: HashMap<K, V>,
}

impl<K: Eq + Hash + Clone, V> Kept<K, V> {
    pub fn new(most: usize) -> Self {
        Kept {
            most: most.max(1),
            map: HashMap::new(),
        }
    }

    /// The value for `key`, made by `make` the first time; None when
    /// `make` could not make one (nothing kept: it is tried again).
    pub fn get_or_make(&mut self, key: K, make: impl FnOnce() -> Option<V>) -> Option<&V> {
        if !self.map.contains_key(&key) {
            let value = make()?;
            if self.map.len() >= self.most {
                self.map.clear();
            }
            self.map.insert(key.clone(), value);
        }
        self.map.get(&key)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
#[path = "kept_tests.rs"]
mod tests;
