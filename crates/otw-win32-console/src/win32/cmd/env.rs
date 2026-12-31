//! The interpreter's environment: variables by case-insensitive name,
//! keeping the case they were set with, listed in sorted order.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

/// Environment variables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Env {
    /// By upper-case name: the name as set and the value.
    vars: BTreeMap<String, (String, String)>,
}

impl Env {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_pairs(pairs: &[(String, String)]) -> Self {
        let mut env = Self::new();
        for (name, value) in pairs {
            // The hidden per-drive directories (`=C:`) are kept apart.
            if !name.is_empty() && !name.starts_with('=') {
                env.set(name, value);
            }
        }
        env
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.vars.get(&name.to_uppercase()).map(|(_, value)| value.as_str())
    }

    pub fn contains(&self, name: &str) -> bool {
        self.vars.contains_key(&name.to_uppercase())
    }

    /// Set a variable; an empty value removes it, as `set name=` does.
    pub fn set(&mut self, name: &str, value: &str) {
        if value.is_empty() {
            self.remove(name);
            return;
        }
        let key = name.to_uppercase();
        // Setting a variable again keeps the case it was first set with.
        let shown = match self.vars.get(&key) {
            Some((existing, _)) => existing.clone(),
            None => name.to_string(),
        };
        self.vars.insert(key, (shown, value.to_string()));
    }

    pub fn remove(&mut self, name: &str) {
        self.vars.remove(&name.to_uppercase());
    }

    /// Every variable, sorted by name.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.vars.values().map(|(name, value)| (name.as_str(), value.as_str()))
    }

    /// The variables whose names start with `prefix`, sorted.
    pub fn with_prefix<'a>(&'a self, prefix: &str) -> impl Iterator<Item = (&'a str, &'a str)> {
        let prefix = prefix.to_uppercase();
        self.vars
            .iter()
            .filter(move |(key, _)| key.starts_with(&prefix))
            .map(|(_, (name, value))| (name.as_str(), value.as_str()))
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn names_are_case_insensitive_and_keep_their_case() {
        let mut env = Env::new();
        env.set("Path", "C:\\x");
        env.set("PATH", "C:\\y");
        assert_eq!(env.get("path"), Some("C:\\y"));
        assert_eq!(env.iter().collect::<Vec<_>>(), vec![("Path", "C:\\y")]);
        env.set("path", "");
        assert!(!env.contains("PATH"));
    }

    #[test]
    fn listing_is_sorted_and_filtered_by_prefix() {
        let env = Env::from_pairs(&[
            ("b".to_string(), "2".to_string()),
            ("A".to_string(), "1".to_string()),
            ("=C:".to_string(), "C:\\".to_string()),
            ("bb".to_string(), "3".to_string()),
        ]);
        assert_eq!(env.iter().map(|(n, _)| n).collect::<Vec<_>>(), vec!["A", "b", "bb"]);
        assert_eq!(env.with_prefix("B").map(|(n, _)| n).collect::<Vec<_>>(), vec!["b", "bb"]);
    }
}
