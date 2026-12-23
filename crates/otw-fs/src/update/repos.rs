//! Update repositories (#1769), as a package manager has them: where OTW
//! looks for updates, each with the key its manifests must be signed with.
//!
//! The first is built in: OTW's releases ([`super::base_url`], signed with
//! [`super::release_key`]; a test build's `OTW_UPDATE_URL` and
//! `OTW_UPDATE_KEY` define it). It can be switched off, never removed.
//! Administrators add others (a developer's PC serving its builds on the
//! local network): a name, a base address laid out as GitHub's releases
//! are (`<base>/latest/download/otw-update.json` and `.sig`, the files at
//! `<base>/download/<release>/<name>`), and the Ed25519 public key its
//! manifests are signed with. A repository may also describe itself at
//! `<base>/otw-repo.json` (`{"name": ..., "key": "<64 hex digits>"}`), so
//! that the key need not be typed; the administrator compares its
//! [`fingerprint`] with what the publisher printed before adding it.
//!
//! The list is kept in [`FILE`] (`C:\ProgramData\OTW`, which only
//! administrators and the system may change, #531):
//!
//! ```text
//! builtin=on
//! repo=on <64 hex digits> http://192.168.1.3:8765/releases Dev PC
//! ```
//!
//! A damaged file counts as none: the built-in repository alone, switched
//! on ([`Repositories::load`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::json::{self, Value};
use super::sha256;

/// Where the list is kept (beside the download folder, not in it: the
/// files a manifest names are downloaded there).
pub const FILE: &str = "C:\\ProgramData\\OTW\\update-repositories.txt";
/// What a repository says about itself, at its base address.
pub const REPO_INFO: &str = "otw-repo.json";
/// The built-in repository's id and name.
pub const BUILTIN: &str = "builtin";
pub const BUILTIN_NAME: &str = "OTW releases";
/// The longest name and address taken.
pub const MAX_NAME: usize = 40;
pub const MAX_BASE: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    pub name: String,
    /// The base address, without a '/' at its end.
    pub base: String,
    pub key: [u8; 32],
    pub enabled: bool,
    pub builtin: bool,
}

impl Repository {
    /// OTW's releases.
    pub fn builtin(enabled: bool) -> Self {
        Self { name: BUILTIN_NAME.into(), base: super::base_url().into(), key: super::release_key(), enabled, builtin: true }
    }

    /// What names it in changes and in the saved looks: "builtin", or its
    /// base address.
    pub fn id(&self) -> &str {
        if self.builtin {
            BUILTIN
        } else {
            &self.base
        }
    }

    /// Its latest manifest and signature.
    pub fn manifest_urls(&self) -> (String, String) {
        super::manifest_urls(&self.base)
    }

    /// A file of its release `release`.
    pub fn file_url(&self, release: &str, name: &str) -> String {
        super::file_url(&self.base, release, name)
    }
}

/// Where a repository describes itself.
pub fn info_url(base: &str) -> String {
    format!("{}/{REPO_INFO}", base.trim_end_matches('/'))
}

/// A key's short form, to compare by eye: its first 16 hex digits in
/// groups of four ("82e0 ada2 8b11 c098"), as `scripts/dev-update-repo.sh`
/// prints it.
pub fn fingerprint(key: &[u8; 32]) -> String {
    let hex = sha256::hex(key);
    hex.as_bytes()[..16].chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" ")
}

/// A key typed or read: 64 hex digits (spaces between groups allowed).
pub fn parse_key(text: &str) -> Result<[u8; 32], String> {
    let digits: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.len() != 64 {
        return Err(format!("A key is 64 hex digits; this has {}.", digits.len()));
    }
    sha256::from_hex::<32>(&digits).ok_or_else(|| String::from("A key is 64 hex digits (0-9, a-f)."))
}

/// A base address that may be added: `http://` or `https://`, a host,
/// printable ASCII without spaces (it goes on the helper's command line);
/// the trailing '/' dropped.
pub fn parse_base(text: &str) -> Result<String, String> {
    let base = text.trim().trim_end_matches('/');
    let rest = base.strip_prefix("http://").or_else(|| base.strip_prefix("https://")).ok_or("The address starts with http:// or https://.")?;
    if rest.split('/').next().is_none_or(str::is_empty) {
        return Err("The address has no computer name.".into());
    }
    if base.len() > MAX_BASE || !base.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\')) {
        return Err(format!("The address may not have spaces or other special characters (at most {MAX_BASE})."));
    }
    Ok(base.to_string())
}

/// A repository's name: 1 to [`MAX_NAME`] characters, none of them control
/// characters.
pub fn parse_name(text: &str) -> Result<String, String> {
    let name = text.trim();
    if name.is_empty() {
        return Err("The repository needs a name.".into());
    }
    if name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(format!("A name is at most {MAX_NAME} characters, on one line."));
    }
    Ok(name.to_string())
}

/// What a repository says about itself ([`REPO_INFO`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub name: String,
    pub key: [u8; 32],
}

pub fn parse_info(bytes: &[u8]) -> Result<Info, String> {
    let text = core::str::from_utf8(bytes).map_err(|_| String::from("its otw-repo.json is not text"))?;
    let root = json::parse(text).map_err(|why| format!("its otw-repo.json is not JSON ({why})"))?;
    let name = root.get("name").and_then(Value::as_str).ok_or("its otw-repo.json has no \"name\"")?;
    let key = root.get("key").and_then(Value::as_str).ok_or("its otw-repo.json has no \"key\"")?;
    Ok(Info { name: parse_name(name)?, key: parse_key(key)? })
}

/// A change to the list (an administrator's, User Account Control first).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Add { name: String, base: String, key: [u8; 32] },
    /// The repository of this id ([`Repository::id`]).
    Remove(String),
    Switch(String, bool),
}

/// The repositories, the built-in one first.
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
    /// The built-in repository alone, switched on.
    pub fn new() -> Self {
        Self { list: vec![Repository::builtin(true)] }
    }

    /// The list in `bytes` ([`FILE`]'s text), or why it is damaged.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let text = core::str::from_utf8(bytes).map_err(|_| String::from("not text"))?;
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
            if let Some(state) = line.strip_prefix("builtin=") {
                list.list[0].enabled = switch(state)?;
            } else if let Some(rest) = line.strip_prefix("repo=") {
                let mut words = rest.splitn(4, ' ');
                let (Some(state), Some(key), Some(base), Some(name)) = (words.next(), words.next(), words.next(), words.next()) else {
                    return Err(damaged());
                };
                let enabled = switch(state)?;
                let key = parse_key(key).map_err(|_| damaged())?;
                let base = parse_base(base).map_err(|_| damaged())?;
                let name = parse_name(name).map_err(|_| damaged())?;
                if list.find(&base).is_some() {
                    return Err(damaged());
                }
                list.list.push(Repository { name, base, key, enabled, builtin: false });
            } else {
                return Err(damaged());
            }
        }
        Ok(list)
    }

    /// The list kept (`None`: there is no file): a damaged one is the
    /// built-in repository alone, with why.
    pub fn load(bytes: Option<&[u8]>) -> (Self, Option<String>) {
        match bytes.map(Self::parse) {
            None => (Self::new(), None),
            Some(Ok(list)) => (list, None),
            Some(Err(why)) => (Self::new(), Some(format!("The list of update repositories could not be read ({why}): only OTW's releases are used."))),
        }
    }

    /// The text kept.
    pub fn text(&self) -> String {
        let on = |enabled: bool| if enabled { "on" } else { "off" };
        let mut text = String::from("# OTW's update repositories (Settings > Updates). Administrators change them there.\n");
        for repo in &self.list {
            if repo.builtin {
                text.push_str(&format!("builtin={}\n", on(repo.enabled)));
            } else {
                text.push_str(&format!("repo={} {} {} {}\n", on(repo.enabled), sha256::hex(&repo.key), repo.base, repo.name));
            }
        }
        text
    }

    /// The repository of `id`.
    pub fn find(&self, id: &str) -> Option<usize> {
        self.list.iter().position(|r| r.id() == id)
    }

    /// The ones switched on, with their places in the list.
    pub fn enabled(&self) -> Vec<usize> {
        (0..self.list.len()).filter(|&i| self.list[i].enabled).collect()
    }

    /// Make `change`; the built-in repository cannot be removed.
    pub fn apply(&mut self, change: &Change) -> Result<(), String> {
        match change {
            Change::Add { name, base, key } => {
                let (name, base) = (parse_name(name)?, parse_base(base)?);
                if self.find(&base).is_some() {
                    return Err(format!("{base} is in the list already."));
                }
                self.list.push(Repository { name, base, key: *key, enabled: true, builtin: false });
            }
            Change::Remove(id) => {
                let at = self.find(id).ok_or("That repository is not in the list.")?;
                if self.list[at].builtin {
                    return Err("OTW's releases cannot be removed; they can be switched off.".into());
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

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const LAN: &str = "http://192.168.1.3:8765/releases";

    fn key() -> [u8; 32] {
        parse_key(KEY).unwrap()
    }

    #[test]
    fn the_list_round_trips_and_starts_with_the_releases() {
        let mut repos = Repositories::new();
        assert_eq!(repos.list.len(), 1);
        assert!(repos.list[0].builtin && repos.list[0].enabled);
        assert_eq!(repos.list[0].id(), BUILTIN);
        repos.apply(&Change::Add { name: "Dev PC".into(), base: format!("{LAN}/"), key: key() }).unwrap();
        repos.apply(&Change::Add { name: "Mac".into(), base: "https://mac.local/otw".into(), key: key() }).unwrap();
        repos.apply(&Change::Switch(BUILTIN.into(), false)).unwrap();
        repos.apply(&Change::Switch("https://mac.local/otw".into(), false)).unwrap();
        let text = repos.text();
        assert!(text.contains(&format!("\nbuiltin=off\nrepo=on {KEY} {LAN} Dev PC\n")), "{text}");
        let back = Repositories::parse(text.as_bytes()).unwrap();
        assert_eq!(back, repos);
        assert_eq!(back.list[1].base, LAN, "no '/' at the end");
        assert_eq!(back.enabled(), [1]);
        assert_eq!(back.list[1].manifest_urls().0, format!("{LAN}/latest/download/{}", super::super::MANIFEST));
        assert_eq!(back.list[1].file_url("v0.5.0-dev.3", "otw-kernel.efi"), format!("{LAN}/download/v0.5.0-dev.3/otw-kernel.efi"));
        // Comments and blank lines are fine.
        assert_eq!(Repositories::parse(b"# x\n\n  builtin=on\r\n").unwrap(), Repositories::new());
    }

    #[test]
    fn a_damaged_list_is_the_releases_alone() {
        for bad in [
            &b"builtin=maybe\n"[..],
            b"repo=on 0011 http://a/b X\n",
            b"repo=on 00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff ftp://a/b X\n",
            b"repo=on 00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff http://a/b\n",
            b"something else\n",
            b"\xff\xfe",
        ] {
            assert!(Repositories::parse(bad).is_err(), "{bad:?}");
            let (list, why) = Repositories::load(Some(bad));
            assert_eq!(list, Repositories::new());
            assert!(why.unwrap().contains("only OTW's releases"));
        }
        // Switched off, then damaged: on again (the releases are never lost).
        let (list, why) = Repositories::load(Some(b"builtin=off\nrepo=on zz http://a X\n"));
        assert!(list.list[0].enabled && why.is_some());
        // No file: the releases, nothing to say.
        assert_eq!(Repositories::load(None), (Repositories::new(), None));
        // The same address twice is damage.
        let line = format!("repo=on {KEY} {LAN} A\nrepo=off {KEY} {LAN}/ B\n");
        assert!(Repositories::parse(line.as_bytes()).is_err());
    }

    #[test]
    fn the_releases_cannot_be_removed_others_can() {
        let mut repos = Repositories::new();
        assert!(repos.apply(&Change::Remove(BUILTIN.into())).unwrap_err().contains("cannot be removed"));
        assert_eq!(repos.list.len(), 1);
        repos.apply(&Change::Add { name: "Dev PC".into(), base: LAN.into(), key: key() }).unwrap();
        assert!(repos.apply(&Change::Add { name: "Again".into(), base: LAN.into(), key: key() }).unwrap_err().contains("already"));
        repos.apply(&Change::Remove(LAN.into())).unwrap();
        assert_eq!(repos, Repositories::new());
        assert!(repos.apply(&Change::Remove(LAN.into())).is_err());
        assert!(repos.apply(&Change::Switch(LAN.into(), true)).is_err());
    }

    #[test]
    fn what_may_be_typed() {
        assert_eq!(parse_base(" http://192.168.1.3:8765/releases/ ").unwrap(), LAN);
        assert_eq!(parse_base("https://example.test").unwrap(), "https://example.test");
        for bad in ["192.168.1.3:8765", "ftp://x/y", "http://", "http:///x", "http://a b", "http://a\"b", &format!("http://{}", "a".repeat(MAX_BASE))] {
            assert!(parse_base(bad).is_err(), "{bad:?}");
        }
        assert_eq!(parse_name("  Dev PC ").unwrap(), "Dev PC");
        assert!(parse_name("").is_err() && parse_name("a\nb").is_err() && parse_name(&"x".repeat(MAX_NAME + 1)).is_err());
        // Keys: 64 hex digits, in either case, spaces between groups fine.
        assert_eq!(parse_key(&KEY.to_ascii_uppercase()).unwrap(), key());
        assert_eq!(parse_key("0011 2233 4455 6677 8899 aabb ccdd eeff 0011 2233 4455 6677 8899 aabb ccdd eeff").unwrap(), key());
        assert!(parse_key(&KEY[..62]).unwrap_err().contains("has 62"));
        assert!(parse_key(&format!("{}zz", &KEY[..62])).is_err());
    }

    #[test]
    fn a_key_s_fingerprint_is_its_first_16_digits_in_fours() {
        assert_eq!(fingerprint(&key()), "0011 2233 4455 6677");
        let release = sha256::from_hex::<32>(super::super::RELEASE_KEY_HEX).unwrap();
        assert_eq!(fingerprint(&release), "82e0 ada2 8b11 c098");
    }

    #[test]
    fn a_repository_describes_itself() {
        let text = format!("{{\"name\": \"Dev PC\", \"key\": \"{KEY}\"}}");
        assert_eq!(parse_info(text.as_bytes()).unwrap(), Info { name: "Dev PC".into(), key: key() });
        assert!(parse_info(b"{\"name\": \"x\"}").unwrap_err().contains("no \"key\""));
        assert!(parse_info(b"{\"name\": \"x\", \"key\": \"00\"}").unwrap_err().contains("64 hex"));
        assert!(parse_info(b"<html>").unwrap_err().contains("not JSON"));
        assert_eq!(info_url(&format!("{LAN}/")), format!("{LAN}/otw-repo.json"));
    }
}
