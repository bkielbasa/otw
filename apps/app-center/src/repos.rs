//! App repositories (#1803): where the App Center finds programs, as a
//! package manager lists its sources.
//!
//! Two are built in (#1804), switched off and on, never removed:
//!
//! - **OTW catalogue**, OTW's own, in OTW's signed format
//!   ([`crate::otw_repo`]) at [`OTW_CATALOGUE_URL`] with
//!   [`OTW_CATALOGUE_KEY`]; on by default. Until it is published (the
//!   constants are `None`) it says so and is passed over without a request.
//! - **Community catalogue**, winget's
//!   ([`crate::source::DEFAULT_SOURCE`]), whose programs nobody checked on
//!   OTW; off by default.
//!
//! Administrators add others: a name, a base address serving OTW's format
//! and the Ed25519 public key its index is signed with.
//!
//! The list's text is the one OTW's update repositories use
//! (`crates/otw-fs/src/update/repos.rs`, Settings → Updates), in a file of
//! its own, [`FILE`], in `C:\ProgramData\OTW` (only administrators and the
//! system may change it, #531):
//!
//! ```text
//! otw=on
//! community=off
//! repo=on <64 hex digits> http://192.168.1.3:8766 Dev PC
//! ```
//!
//! The same rules for names, addresses and keys, the same "a damaged file
//! is the built-in ones as they start" ([`Repositories::load`]). The code is
//! not shared with `otw-fs`: that crate is GPL-2.0 and built for the
//! kernel, the App Center is MIT and a Windows program.

use crate::hash::{sha256_hex, to_hex};
use std::path::PathBuf;

/// Where the list is kept on Windows (and OTW).
pub const FILE: &str = "C:\\ProgramData\\OTW\\app-repositories.txt";
/// OTW's own catalogue: its id and name.
pub const OTW: &str = "otw";
pub const OTW_NAME: &str = "OTW catalogue";
/// Where OTW's catalogue is published and the key its index is signed
/// with (64 hex digits), set by the owner when it was first published
/// (docs/app-catalogue.md, "Publishing"). The key never changes: every
/// later index is checked with it.
const PUBLISHED_URL: Option<&str> = Some("https://bkielbasa.github.io/otw/apps");
const PUBLISHED_KEY: Option<&str> = Some("22628bcb927fe3076bf0023e600390a34db71d0c655625c305c8997a06bae843");
/// The catalogue this App Center reads: the published one, unless the
/// build was given `OTW_CATALOGUE_URL` and `OTW_CATALOGUE_KEY` (a
/// development build pointed at a test catalogue, #1804; empty is unset).
pub const OTW_CATALOGUE_URL: Option<&str> = built_or(option_env!("OTW_CATALOGUE_URL"), PUBLISHED_URL);
pub const OTW_CATALOGUE_KEY: Option<&str> = built_or(option_env!("OTW_CATALOGUE_KEY"), PUBLISHED_KEY);

/// `from_build` when it was given and is not empty, else `published`.
pub const fn built_or(from_build: Option<&'static str>, published: Option<&'static str>) -> Option<&'static str> {
    match from_build {
        Some(v) if !v.is_empty() => Some(v),
        _ => published,
    }
}
/// The winget community catalogue: its id and name.
pub const COMMUNITY: &str = "community";
pub const COMMUNITY_NAME: &str = "Community catalogue (winget, not checked on OTW)";
/// What the Repositories page says of it.
pub const COMMUNITY_NOTE: &str =
    "Programs from winget's community catalogue: thousands, but none of them was tried on OTW.";
/// What OTW's catalogue says while it is not published.
pub const NOT_PUBLISHED: &str = "Not published yet: OTW's own catalogue comes with a later release.";
/// The longest name and address taken.
pub const MAX_NAME: usize = 40;
pub const MAX_BASE: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    pub name: String,
    /// The base address, without a '/' at its end (the built-in one's is
    /// empty: the winget source given to the program).
    pub base: String,
    pub key: [u8; 32],
    pub enabled: bool,
    pub kind: Kind,
}

/// Which of the built-in ones, or an added one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Otw,
    Community,
    Added,
}

impl Repository {
    /// OTW's catalogue, at the address and with the key built in.
    pub fn otw(enabled: bool) -> Self {
        Self::otw_at(OTW_CATALOGUE_URL, OTW_CATALOGUE_KEY, enabled)
    }

    /// OTW's catalogue at `url` with `key` (`None`: not published).
    pub fn otw_at(url: Option<&str>, key: Option<&str>, enabled: bool) -> Self {
        let key = key.and_then(|k| parse_key(k).ok());
        let base = url.and_then(|u| parse_base(u).ok()).filter(|_| key.is_some());
        Self {
            name: OTW_NAME.into(),
            base: base.unwrap_or_default(),
            key: key.unwrap_or([0; 32]),
            enabled,
            kind: Kind::Otw,
        }
    }

    pub fn community(enabled: bool) -> Self {
        Self {
            name: COMMUNITY_NAME.into(),
            base: String::new(),
            key: [0; 32],
            enabled,
            kind: Kind::Community,
        }
    }

    /// Built in: it can be switched off, not removed.
    pub fn builtin(&self) -> bool {
        self.kind != Kind::Added
    }

    /// Whether there is something to fetch: OTW's catalogue only once
    /// its address and key are set.
    pub fn published(&self) -> bool {
        self.kind != Kind::Otw || !self.base.is_empty()
    }

    /// What names it in changes, in the App Center's records and on the
    /// command line: "otw", "community", or its base address.
    pub fn id(&self) -> &str {
        match self.kind {
            Kind::Otw => OTW,
            Kind::Community => COMMUNITY,
            Kind::Added => &self.base,
        }
    }

    /// Its id in plan files and folder names: 16 hex digits of its
    /// address's SHA-256 (an address has ':' and '/').
    pub fn short_id(&self) -> String {
        short_id(self.id())
    }

    pub fn fingerprint(&self) -> String {
        fingerprint(&self.key)
    }
}

/// 16 hex digits of the SHA-256 of a repository's id.
pub fn short_id(id: &str) -> String {
    sha256_hex(id.as_bytes())[..16].to_string()
}

/// A key to compare by eye: the SHA-256 of the key, all 64 hex digits, in
/// groups of four ("82e0 ada2 8b11 c098 ..."); its first four groups are
/// what Settings → Updates shows for the same key.
pub fn fingerprint(key: &[u8; 32]) -> String {
    let hex = sha256_hex(key);
    hex.as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A key typed or read: 64 hex digits (spaces between groups allowed).
pub fn parse_key(text: &str) -> Result<[u8; 32], String> {
    let digits: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.len() != 64 {
        return Err(format!("A key is 64 hex digits; this has {}.", digits.chars().count()));
    }
    let mut key = [0u8; 32];
    for (i, pair) in digits.as_bytes().chunks(2).enumerate() {
        let pair = std::str::from_utf8(pair).map_err(|_| String::from("A key is 64 hex digits (0-9, a-f)."))?;
        if !pair.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("A key is 64 hex digits (0-9, a-f).".into());
        }
        key[i] = u8::from_str_radix(pair, 16).map_err(|_| String::from("A key is 64 hex digits (0-9, a-f)."))?;
    }
    Ok(key)
}

pub fn key_hex(key: &[u8; 32]) -> String {
    to_hex(key)
}

/// A base address that may be added: `http://` or `https://`, a host,
/// printable ASCII without spaces or quotes (it goes on the elevated
/// helper's command line); the trailing '/' dropped.
pub fn parse_base(text: &str) -> Result<String, String> {
    let text = text.trim();
    let after = text
        .strip_prefix("http://")
        .or_else(|| text.strip_prefix("https://"))
        .ok_or("The address starts with http:// or https://.")?;
    let rest = after.trim_end_matches('/');
    // The scheme and what follows it, without the trailing '/'s.
    let base = &text[..text.len() - after.len() + rest.len()];
    if rest.split('/').next().is_none_or(str::is_empty) {
        return Err("The address has no computer name.".into());
    }
    if base.len() > MAX_BASE || !base.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\')) {
        return Err(format!(
            "The address may not have spaces or other special characters (at most {MAX_BASE})."
        ));
    }
    Ok(base.to_string())
}

/// A repository's name: 1 to [`MAX_NAME`] characters, none of them
/// control characters or quotes.
pub fn parse_name(text: &str) -> Result<String, String> {
    let name = text.trim();
    if name.is_empty() {
        return Err("The repository needs a name.".into());
    }
    if name.chars().count() > MAX_NAME || name.chars().any(|c| c.is_control() || c == '"') {
        return Err(format!("A name is at most {MAX_NAME} characters, on one line, without quotes."));
    }
    Ok(name.to_string())
}

/// A change to the list (an administrator's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Add { name: String, base: String, key: [u8; 32] },
    /// The repository of this id ([`Repository::id`]).
    Remove(String),
    Switch(String, bool),
}

impl Change {
    /// What the change does, in a sentence: the confirmation and the
    /// command line say it, with an added key's whole fingerprint.
    pub fn describe(&self, list: &Repositories) -> String {
        let name_of = |id: &str| {
            list.find(id)
                .map(|i| list.list[i].name.clone())
                .unwrap_or_else(|| id.to_string())
        };
        match self {
            Change::Add { name, base, key } => format!(
                "Add the app repository \"{name}\" at {base}, signed with the key of fingerprint {}",
                fingerprint(key)
            ),
            Change::Remove(id) => format!("Remove the app repository \"{}\" ({id})", name_of(id)),
            Change::Switch(id, on) => format!(
                "Switch the app repository \"{}\" {}",
                name_of(id),
                if *on { "on" } else { "off" }
            ),
        }
    }

    /// The elevated helper's arguments after `--repo-change`.
    pub fn to_args(&self) -> Vec<String> {
        match self {
            Change::Add { name, base, key } => vec!["add".into(), key_hex(key), base.clone(), name.clone()],
            Change::Remove(id) => vec!["remove".into(), id.clone()],
            Change::Switch(id, on) => vec![if *on { "on" } else { "off" }.into(), id.clone()],
        }
    }

    /// The change in the elevated helper's arguments, every field checked
    /// again (the helper trusts nothing it is told).
    pub fn from_args(args: &[String]) -> Result<Change, String> {
        match args {
            [verb, key, base, name] if verb == "add" => Ok(Change::Add {
                key: parse_key(key)?,
                base: parse_base(base)?,
                name: parse_name(name)?,
            }),
            [verb, id] if verb == "remove" => Ok(Change::Remove(parse_id(id)?)),
            [verb, id] if verb == "on" || verb == "off" => Ok(Change::Switch(parse_id(id)?, verb == "on")),
            _ => Err("not a change to the list of app repositories".into()),
        }
    }
}

fn parse_id(id: &str) -> Result<String, String> {
    if id == OTW || id == COMMUNITY {
        Ok(id.into())
    } else {
        parse_base(id)
    }
}

/// The repositories, the built-in ones first (OTW's, the community's).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repositories {
    pub list: Vec<Repository>,
}

impl Default for Repositories {
    fn default() -> Self {
        Self::new()
    }
}

impl Repositories {
    /// The built-in ones: OTW's catalogue on, the community's off.
    pub fn new() -> Self {
        Self {
            list: vec![Repository::otw(true), Repository::community(false)],
        }
    }

    /// The community catalogue's place in the list.
    pub fn community(&mut self) -> &mut Repository {
        let at = self.list.iter().position(|r| r.kind == Kind::Community).unwrap_or(1);
        &mut self.list[at]
    }

    /// The list in `bytes` ([`FILE`]'s text), or why it is damaged.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let text = std::str::from_utf8(bytes).map_err(|_| String::from("not text"))?;
        let mut list = Self::new();
        for (number, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let damaged = || format!("line {} is damaged", number + 1);
            let switch = |word: &str| match word {
                "on" => Ok(true),
                "off" => Ok(false),
                _ => Err(damaged()),
            };
            if let Some(state) = line.strip_prefix("otw=") {
                list.list[0].enabled = switch(state)?;
            } else if let Some(state) = line.strip_prefix("community=") {
                list.list[1].enabled = switch(state)?;
            } else if let Some(rest) = line.strip_prefix("repo=") {
                let mut words = rest.splitn(4, ' ');
                let (Some(state), Some(key), Some(base), Some(name)) =
                    (words.next(), words.next(), words.next(), words.next())
                else {
                    return Err(damaged());
                };
                let enabled = switch(state)?;
                let key = parse_key(key).map_err(|_| damaged())?;
                let base = parse_base(base).map_err(|_| damaged())?;
                let name = parse_name(name).map_err(|_| damaged())?;
                if list.find(&base).is_some() {
                    return Err(damaged());
                }
                list.list.push(Repository {
                    name,
                    base,
                    key,
                    enabled,
                    kind: Kind::Added,
                });
            } else {
                return Err(damaged());
            }
        }
        Ok(list)
    }

    /// The list kept (`None`: there is no file): a damaged one is the
    /// built-in ones as they start (OTW's on), with why.
    pub fn load(bytes: Option<&[u8]>) -> (Self, Option<String>) {
        match bytes.map(Self::parse) {
            None => (Self::new(), None),
            Some(Ok(list)) => (list, None),
            Some(Err(why)) => (
                Self::new(),
                Some(format!(
                    "The list of app repositories could not be read ({why}): only OTW's catalogue is used."
                )),
            ),
        }
    }

    /// The text kept.
    pub fn text(&self) -> String {
        let on = |enabled: bool| if enabled { "on" } else { "off" };
        let mut text = String::from(
            "# The App Center's repositories (App Center > Repositories). Administrators change them there.\n",
        );
        for repo in &self.list {
            if repo.kind == Kind::Otw {
                text.push_str(&format!("otw={}\n", on(repo.enabled)));
            } else if repo.kind == Kind::Community {
                text.push_str(&format!("community={}\n", on(repo.enabled)));
            } else {
                text.push_str(&format!(
                    "repo={} {} {} {}\n",
                    on(repo.enabled),
                    key_hex(&repo.key),
                    repo.base,
                    repo.name
                ));
            }
        }
        text
    }

    /// The repository of `id` ("otw", "community" or a base address, a '/'
    /// at the end or not).
    pub fn find(&self, id: &str) -> Option<usize> {
        let id = id.trim_end_matches('/');
        self.list.iter().position(|r| r.id() == id)
    }

    /// The repository a user names: its id, or its name (any case).
    pub fn find_named(&self, what: &str) -> Option<usize> {
        self.find(what).or_else(|| {
            let hits: Vec<usize> = (0..self.list.len())
                .filter(|&i| self.list[i].name.eq_ignore_ascii_case(what.trim()))
                .collect();
            match hits[..] {
                [one] => Some(one),
                _ => None,
            }
        })
    }

    /// The one whose [`Repository::short_id`] is `short`.
    pub fn find_short(&self, short: &str) -> Option<usize> {
        self.list.iter().position(|r| r.short_id() == short)
    }

    /// Make `change`; the built-in ones cannot be removed.
    pub fn apply(&mut self, change: &Change) -> Result<(), String> {
        match change {
            Change::Add { name, base, key } => {
                let (name, base) = (parse_name(name)?, parse_base(base)?);
                if self.find(&base).is_some() {
                    return Err(format!("{base} is in the list already."));
                }
                self.list.push(Repository {
                    name,
                    base,
                    key: *key,
                    enabled: true,
                    kind: Kind::Added,
                });
            }
            Change::Remove(id) => {
                let at = self.find(id).ok_or("That repository is not in the list.")?;
                if self.list[at].builtin() {
                    return Err(format!("The {} cannot be removed; it can be switched off.", self.list[at].name));
                }
                self.list.remove(at);
            }
            Change::Switch(id, on) => {
                let at = self.find(id).ok_or("That repository is not in the list.")?;
                self.list[at].enabled = *on;
            }
        }
        Ok(())
    }
}

/// Where the list is: [`FILE`] on Windows; elsewhere (the tests, a
/// developer's computer) `APP_CENTER_REPOS`, else
/// `$XDG_CONFIG_HOME/app-center/app-repositories.txt` or `~/.config/...`.
/// Windows takes no variable: what an elevated App Center trusts is the
/// administrators' file.
pub fn list_file() -> PathBuf {
    if cfg!(windows) {
        return PathBuf::from(FILE);
    }
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(file) = env("APP_CENTER_REPOS") {
        return file;
    }
    let dir = env("XDG_CONFIG_HOME")
        .or_else(|| env("HOME").map(|h| h.join(".config")))
        .unwrap_or_else(std::env::temp_dir);
    dir.join("app-center").join("app-repositories.txt")
}

/// The list in its file, and why it was not read if it was damaged.
pub fn load_file(path: &std::path::Path) -> (Repositories, Option<String>) {
    let bytes = std::fs::read(path).ok();
    Repositories::load(bytes.as_deref())
}

/// Writes the list whole, through a temporary file beside it.
pub fn save_file(path: &std::path::Path, list: &Repositories) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, list.text())?;
    std::fs::rename(&tmp, path)
}

/// Makes `change` in the list at `path` (its writer: the elevated helper,
/// or a command line with the rights to write it).
pub fn change_file(path: &std::path::Path, change: &Change) -> Result<Repositories, String> {
    let (mut list, damaged) = load_file(path);
    if let Some(why) = damaged {
        return Err(why);
    }
    list.apply(change)?;
    save_file(path, &list).map_err(|e| format!("{} could not be written: {e}", path.display()))?;
    Ok(list)
}

#[cfg(test)]
#[path = "repos_tests.rs"]
mod tests;
