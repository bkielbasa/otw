//! OTW's own app repository format (#1803): a few static files any web
//! server (or `python3 -m http.server`) can serve.
//!
//! - `<base>/otw-apps.json`: `{"name": "...", "key": "<64 hex digits>"}`,
//!   what the repository says about itself, for the Add form's "Get key"
//!   (trusted only once an administrator compares the fingerprint and
//!   adds it).
//! - `<base>/index.json`: the programs ([`parse_index`]).
//! - `<base>/index.sig`: the 64-byte Ed25519 signature of `index.json`'s
//!   exact bytes, by the key the repository was added with.
//!
//! The signature is checked before anything in the index is read
//! ([`verify`]); a repository whose signature fails offers nothing. Each
//! installer and icon the index names is checked against the SHA-256 (and
//! the size) it gives before it runs or shows. An index older than the
//! last one seen from the repository (a smaller `serial`) is refused: an
//! old signed index may list versions with known holes.

use crate::error::{Error, Result};
use crate::hash;
use crate::index::{Package, RepoLabel};
use crate::json::{self, Value};
use crate::manifest::{Arch, ArpEntry, CheckStatus, Installer, Manifest, NestedFile, OtwCheck};
use crate::repos::{self, Repository};
use crate::source::Fetch;
use std::path::{Path, PathBuf};

pub const INFO: &str = "otw-apps.json";
pub const INDEX: &str = "index.json";
pub const SIG: &str = "index.sig";
/// The format this App Center reads.
pub const FORMAT: u64 = 1;
/// The largest index, description and icon taken.
pub const MAX_INDEX: usize = 8 << 20;
pub const MAX_INFO: usize = 16 << 10;
pub const MAX_ICON: usize = 512 << 10;
pub const MAX_PROGRAMS: usize = 5000;
pub const MAX_INSTALLERS: usize = 16;
/// The longest `otw.notes` taken (#1804).
pub const MAX_NOTES: usize = 600;
/// The largest installer an index may name (4 GiB).
pub const MAX_INSTALLER: u64 = 4 << 30;

/// What a repository says about itself ([`INFO`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub name: String,
    pub key: [u8; 32],
}

pub fn info_url(base: &str) -> String {
    format!("{}/{INFO}", base.trim_end_matches('/'))
}

pub fn parse_info(bytes: &[u8]) -> std::result::Result<Info, String> {
    if bytes.len() > MAX_INFO {
        return Err(format!("its {INFO} is larger than {MAX_INFO} bytes"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| format!("its {INFO} is not text"))?;
    let root = json::parse(text).map_err(|why| format!("its {INFO} is not JSON ({why})"))?;
    let name = root
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("its {INFO} has no \"name\""))?;
    let key = root
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("its {INFO} has no \"key\""))?;
    Ok(Info {
        name: repos::parse_name(name)?,
        key: repos::parse_key(key)?,
    })
}

/// Fetches what the repository at `base` says about itself ("Get key").
pub fn get_info(fetch: &dyn Fetch, base: &str) -> std::result::Result<Info, String> {
    let url = info_url(base);
    let bytes = fetch.get(&url).map_err(|e| e.to_string())?;
    parse_info(&bytes)
}

/// Whether `sig` is `key`'s Ed25519 signature of `index`, in words when
/// it is not.
pub fn verify(key: &[u8; 32], index: &[u8], sig: &[u8]) -> std::result::Result<(), String> {
    if sig.is_empty() {
        return Err(format!("its {SIG} is empty"));
    }
    if sig.len() != 64 {
        return Err(format!(
            "its {SIG} is not an Ed25519 signature (64 bytes; it has {})",
            sig.len()
        ));
    }
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
        .verify(index, sig)
        .map_err(|_| String::from("the signature is not valid: the index was not signed with this repository's key"))
}

/// An icon the index names, checked before it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
    pub url: String,
    pub sha256: String,
}

/// A program of a signed index.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub manifest: Manifest,
    pub icon: Option<Icon>,
}

/// A repository's index, once its signature was checked.
#[derive(Clone, Debug, PartialEq)]
pub struct RepoIndex {
    /// Raised by the publisher with every index (`serial`).
    pub serial: u64,
    pub name: Option<String>,
    pub programs: Vec<Program>,
}

type Res<T> = std::result::Result<T, String>;

fn text<'v>(v: &'v Value, key: &str, max: usize, what: &str) -> Res<Option<&'v str>> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.chars().count() <= max && !s.chars().any(|c| c.is_control() && c != '\n') => {
            Ok(Some(s.trim()).filter(|s| !s.is_empty()))
        }
        Some(Value::String(_)) => Err(format!("{what}'s \"{key}\" is longer than {max} characters or has control characters")),
        Some(_) => Err(format!("{what}'s \"{key}\" is not text")),
    }
}

fn required<'v>(v: &'v Value, key: &str, max: usize, what: &str) -> Res<&'v str> {
    text(v, key, max, what)?.ok_or_else(|| format!("{what} has no \"{key}\""))
}

/// An id or version: letters, digits and `. - _ +` (they go into plan
/// files, folder names and command lines).
fn plain_name(s: &str, what: &str) -> Res<String> {
    if s.is_empty() || s.len() > 128 || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b)) || s.starts_with('.') {
        return Err(format!("{what} {s:?} is not a plain name (letters, digits, '.', '-', '_', '+')"));
    }
    Ok(s.to_string())
}

/// An address the index names, made whole: an absolute `http://` or
/// `https://` one as it is, else relative to the repository's base (no
/// `..`, no leading `/`, no `\`).
pub fn resolve_url(base: &str, url: &str) -> Res<String> {
    let bad = || format!("the address {url:?} is not usable");
    if url.is_empty() || url.len() > 500 || !url.bytes().all(|b| b.is_ascii_graphic()) || url.contains('\\') {
        return Err(bad());
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        return repos::parse_base(url).map(|_| url.to_string()).map_err(|_| bad());
    }
    if url.contains("://") || url.starts_with('/') || url.split('/').any(|part| part == ".." || part == "." || part.is_empty()) {
        return Err(bad());
    }
    Ok(format!("{}/{url}", base.trim_end_matches('/')))
}

fn sha(v: &Value, what: &str) -> Res<String> {
    let s = required(v, "sha256", 64, what)?;
    hash::normalize(s).ok_or_else(|| format!("{what}'s \"sha256\" is not 64 hex digits"))
}

fn installer(v: &Value, base: &str, what: &str) -> Res<Installer> {
    if !v.is_object() {
        return Err(format!("{what} is not an object"));
    }
    let arch = match required(v, "arch", 8, what)? {
        "x64" => Arch::X64,
        "x86" => Arch::X86,
        "arm64" => Arch::Arm64,
        other => return Err(format!("{what}'s \"arch\" {other:?} is not x64, x86 or arm64")),
    };
    let url = resolve_url(base, required(v, "url", 500, what)?)?;
    let size = v
        .get("size")
        .and_then(Value::as_u64)
        .filter(|s| *s > 0 && *s <= MAX_INSTALLER)
        .ok_or_else(|| format!("{what} has no \"size\" (a whole number of bytes, at most 4 GiB)"))?;
    let sha256 = sha(v, what)?;
    let silent = text(v, "silent", 300, what)?.map(String::from);
    if silent.as_deref().is_some_and(|s| s.contains('"') && s.matches('"').count() % 2 == 1) {
        return Err(format!("{what}'s \"silent\" has an unclosed quote"));
    }
    let scope = match text(v, "scope", 8, what)? {
        None => None,
        Some(s @ ("user" | "machine")) => Some(s.to_string()),
        Some(other) => return Err(format!("{what}'s \"scope\" {other:?} is not user or machine")),
    };
    let product_code = text(v, "product_code", 200, what)?.map(String::from);
    let mut out = Installer {
        architecture: Some(arch),
        url,
        sha256,
        size: Some(size),
        silent_switch: silent.clone(),
        scope,
        product_code,
        ..Default::default()
    };
    match required(v, "kind", 16, what)? {
        "exe" => {
            if silent.is_none() {
                return Err(format!("{what} is an exe without \"silent\" switches: it could not install unattended"));
            }
            out.installer_type = "exe".into();
        }
        kind @ ("inno" | "nullsoft" | "msi") => out.installer_type = kind.into(),
        kind @ ("zip" | "portable") => {
            let exe = required(v, "exe", 260, what);
            let alias = text(v, "alias", 64, what)?.map(String::from);
            if let Some(a) = &alias {
                plain_name(a, "an alias")?;
            }
            if kind == "zip" {
                let exe = exe?;
                if crate::zip::safe_relative(exe).is_none() || !exe.to_ascii_lowercase().ends_with(".exe") {
                    return Err(format!("{what}'s \"exe\" {exe:?} is not an .exe inside the archive"));
                }
                out.installer_type = "zip".into();
                out.nested_installer_type = Some("portable".into());
                out.nested_files = vec![NestedFile {
                    relative_path: exe.to_string(),
                    alias: alias.clone(),
                }];
            } else {
                out.installer_type = "portable".into();
            }
            out.commands = alias.into_iter().collect();
            if out.silent_switch.is_some() {
                return Err(format!("{what} is portable: it takes no \"silent\" switches"));
            }
            if out.scope.as_deref() == Some("machine") {
                return Err(format!("{what}: a portable program is installed for its user only"));
            }
        }
        other => {
            return Err(format!(
                "{what}'s \"kind\" {other:?} is not exe, inno, nullsoft, msi, zip or portable"
            ))
        }
    }
    Ok(out)
}

fn program(v: &Value, base: &str, n: usize) -> Res<Program> {
    if !v.is_object() {
        return Err(format!("program {n} is not an object"));
    }
    let what = format!("program {n}");
    let id = plain_name(required(v, "id", 128, &what)?, "an id")?;
    let what = format!("program {id}");
    let version = plain_name(required(v, "version", 64, &what)?, "a version")?;
    let name = required(v, "name", 128, &what)?.to_string();
    let publisher = required(v, "publisher", 128, &what)?.to_string();
    let description = text(v, "description", 4000, &what)?.map(String::from);
    let homepage = match text(v, "homepage", 500, &what)? {
        None => None,
        Some(h) => Some(repos::parse_base(h).map(|_| h.to_string()).map_err(|_| format!("{what}'s \"homepage\" is not an http:// or https:// address"))?),
    };
    let license = text(v, "license", 200, &what)?.map(String::from);
    let icon = match v.get("icon") {
        None | Some(Value::Null) => None,
        Some(icon) if icon.is_object() => {
            let w = format!("{what}'s icon");
            Some(Icon {
                url: resolve_url(base, required(icon, "url", 500, &w)?)?,
                sha256: sha(icon, &w)?,
            })
        }
        Some(_) => return Err(format!("{what}'s \"icon\" is not an object")),
    };
    let list = v
        .get("installers")
        .and_then(Value::as_array)
        .filter(|l| !l.is_empty() && l.len() <= MAX_INSTALLERS)
        .ok_or_else(|| format!("{what} has no \"installers\" (1 to {MAX_INSTALLERS})"))?;
    let mut installers = Vec::new();
    for (i, item) in list.iter().enumerate() {
        installers.push(installer(item, base, &format!("{what}'s installer {}", i + 1))?);
    }
    let arp = match v.get("uninstall") {
        None | Some(Value::Null) => None,
        Some(u) if u.is_object() => {
            let w = format!("{what}'s \"uninstall\"");
            Some(ArpEntry {
                display_name: text(u, "display_name", 200, &w)?.map(String::from),
                publisher: text(u, "publisher", 200, &w)?.map(String::from),
                display_version: text(u, "display_version", 64, &w)?.map(String::from),
                product_code: text(u, "product_code", 200, &w)?.map(String::from),
                upgrade_code: text(u, "upgrade_code", 64, &w)?.map(String::from),
            })
        }
        Some(_) => return Err(format!("{what}'s \"uninstall\" is not an object")),
    };
    if let Some(arp) = &arp {
        for i in &mut installers {
            if i.product_code.is_none() && !i.is_portable() {
                i.product_code = arp.product_code.clone();
            }
            i.apps_and_features = vec![arp.clone()];
        }
    }
    let tags = match v.get("tags").and_then(Value::as_array) {
        None => Vec::new(),
        Some(tags) => tags
            .iter()
            .filter_map(Value::as_str)
            .filter(|t| t.len() <= 40)
            .take(20)
            .map(String::from)
            .collect(),
    };
    let otw_check = otw_check(v, &what)?;
    Ok(Program {
        manifest: Manifest {
            id,
            version,
            name,
            publisher,
            moniker: None,
            short_description: description.as_deref().map(|d| d.lines().next().unwrap_or("").to_string()),
            description,
            license,
            homepage,
            release_notes_url: None,
            tags,
            installers,
            otw_check,
        },
        icon,
    })
}

/// A program's `otw` object (#1804): how it fared on OTW, as OTW's
/// catalogue says. `status` is `works`, `works-with-notes` or `untested`;
/// a word this App Center does not know (a later one) is passed over
/// like an unknown field, as is the whole object then. `checked_on` is
/// the OTW version it was last seen working on, `notes` a few sentences.
fn otw_check(v: &Value, what: &str) -> Res<Option<OtwCheck>> {
    let o = match v.get("otw") {
        None | Some(Value::Null) => return Ok(None),
        Some(o) if o.is_object() => o,
        Some(_) => return Err(format!("{what}'s \"otw\" is not an object")),
    };
    let w = format!("{what}'s \"otw\"");
    let status = required(o, "status", 32, &w)?;
    let checked_on = text(o, "checked_on", 32, &w)?.map(String::from);
    let notes = text(o, "notes", MAX_NOTES, &w)?.map(String::from);
    Ok(CheckStatus::parse(status).map(|status| OtwCheck { status, checked_on, notes }))
}

/// Reads a signed index (`bytes` checked with [`verify`] first): its
/// `format` (1), `serial`, optional `name`, and `programs`. Anything
/// damaged refuses the whole index; fields it does not know are passed
/// over.
pub fn parse_index(bytes: &[u8], base: &str) -> Res<RepoIndex> {
    if bytes.len() > MAX_INDEX {
        return Err(format!("its index is larger than {} MiB", MAX_INDEX >> 20));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| String::from("its index is not UTF-8 text"))?;
    let root = json::parse(text).map_err(|why| format!("its index is not JSON ({why})"))?;
    if !root.is_object() {
        return Err("its index is not a JSON object".into());
    }
    let format = root
        .get("format")
        .and_then(Value::as_u64)
        .ok_or("its index has no \"format\"")?;
    if format != FORMAT {
        return Err(format!(
            "its index is in format {format}; this App Center reads format {FORMAT} (an update of the App Center may read it)"
        ));
    }
    let serial = root
        .get("serial")
        .and_then(Value::as_u64)
        .ok_or("its index has no \"serial\" (a whole number)")?;
    let name = self::text(&root, "name", repos::MAX_NAME, "the index")?.map(String::from);
    let list = root
        .get("programs")
        .and_then(Value::as_array)
        .ok_or("its index has no \"programs\" list")?;
    if list.len() > MAX_PROGRAMS {
        return Err(format!("its index lists more than {MAX_PROGRAMS} programs"));
    }
    let mut programs: Vec<Program> = Vec::new();
    for (n, item) in list.iter().enumerate() {
        let p = program(item, base, n + 1)?;
        if programs.iter().any(|q| q.manifest.id.eq_ignore_ascii_case(&p.manifest.id)) {
            return Err(format!("its index lists {} twice", p.manifest.id));
        }
        programs.push(p);
    }
    Ok(RepoIndex { serial, name, programs })
}

/// An index whose serial is below the last one seen is refused.
pub fn check_serial(last: Option<u64>, serial: u64) -> Res<()> {
    match last {
        Some(last) if serial < last => Err(format!(
            "its index is older (serial {serial}) than the one already seen (serial {last}); an old copy may be being passed off as new"
        )),
        _ => Ok(()),
    }
}

impl RepoIndex {
    /// Its programs as packages, labelled with `repo`.
    pub fn packages(&self, repo: &Repository) -> Vec<Package> {
        self.programs.iter().map(|p| package(p, repo)).collect()
    }
}

/// A program as a package of the index, its manifest with it.
pub fn package(p: &Program, repo: &Repository) -> Package {
    use crate::normalize::{normalize_name, normalize_publisher};
    let m = &p.manifest;
    let arp = m.installers.iter().flat_map(|i| &i.apps_and_features).next();
    let display = arp.and_then(|a| a.display_name.clone()).unwrap_or_else(|| m.name.clone());
    let publisher = arp.and_then(|a| a.publisher.clone()).unwrap_or_else(|| m.publisher.clone());
    let mut product_codes: Vec<String> = m
        .installers
        .iter()
        .filter_map(|i| i.product_code.as_deref())
        .map(str::to_lowercase)
        .collect();
    product_codes.sort();
    product_codes.dedup();
    let norm = normalize_name(&display);
    Package {
        id: m.id.clone(),
        name: m.name.clone(),
        moniker: None,
        latest_version: m.version.clone(),
        hash: String::new(),
        tags: m.tags.clone(),
        commands: m.installers.iter().flat_map(|i| i.commands.clone()).collect(),
        arp_min_version: None,
        arp_max_version: None,
        product_codes,
        upgrade_codes: arp.and_then(|a| a.upgrade_code.clone()).map(|c| c.to_lowercase()).into_iter().collect(),
        norm_names: std::iter::once(norm.name.clone()).chain(norm.with_arch()).collect(),
        norm_publishers: vec![normalize_publisher(&publisher)],
        repo: Some(RepoLabel {
            id: repo.id().to_string(),
            name: repo.name.clone(),
        }),
        manifest: Some(Box::new(m.clone())),
    }
}

/// How a repository's last refresh went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoState {
    /// Switched off: not asked.
    Off,
    /// OTW's catalogue before it is published: nothing to ask.
    Unpublished,
    /// Its index came and was signed with its key.
    Ok,
    /// It could not be reached; the last good copy (checked again) is used.
    Stale,
    /// It could not be reached and there is no copy, or it was refused
    /// (signature, damage, an older index): it offers nothing.
    Failed,
}

/// A repository's row on the Repositories page, and the note in results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoStatus {
    pub id: String,
    pub name: String,
    pub builtin: bool,
    pub state: RepoState,
    /// "12 programs (serial 4)", "Refused: the signature is not valid ...".
    pub text: String,
    /// When it was refreshed (Unix seconds).
    pub at: Option<u64>,
    pub programs: usize,
}

impl RepoStatus {
    pub fn failed(&self) -> bool {
        matches!(self.state, RepoState::Failed | RepoState::Stale)
    }
}

/// Where a repository's last good index is kept.
fn cache_of(cache_dir: &Path, repo: &Repository) -> PathBuf {
    cache_dir.join("repos").join(repo.short_id())
}

fn read_serial(dir: &Path) -> Option<u64> {
    std::fs::read_to_string(dir.join("serial")).ok()?.trim().parse().ok()
}

/// What [`load`] gives for a repository: its packages (none when it
/// failed) and its status.
pub struct Loaded {
    pub packages: Vec<Package>,
    pub status: RepoStatus,
}

fn get_limited(fetch: &dyn Fetch, url: &str, max: usize) -> Result<Vec<u8>> {
    use std::io::Read;
    let response = fetch.open(url)?;
    if response.length.is_some_and(|l| l > max as u64) {
        return Err(Error::format(format!("{url} is larger than {max} bytes")));
    }
    let mut out = Vec::new();
    response
        .body
        .take(max as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| crate::source::read_error(url, e))?;
    if out.len() > max {
        return Err(Error::format(format!("{url} is larger than {max} bytes")));
    }
    Ok(out)
}

/// Checks and reads what was fetched (or kept): signature first, then
/// the index.
fn open(repo: &Repository, index: &[u8], sig: &[u8]) -> Res<RepoIndex> {
    verify(&repo.key, index, sig)?;
    parse_index(index, &repo.base).map_err(|why| format!("its index is signed but damaged: {why}"))
}

/// Fetches, checks and reads repository `repo`'s index, keeping the last
/// good one under `cache_dir` (its serial is the one an older index is
/// compared with). `now` is the time, in Unix seconds, for the status.
pub fn load(fetch: &dyn Fetch, repo: &Repository, cache_dir: &Path, now: u64) -> Loaded {
    let mut status = RepoStatus {
        id: repo.id().to_string(),
        name: repo.name.clone(),
        builtin: repo.builtin(),
        state: RepoState::Off,
        text: "Switched off".into(),
        at: None,
        programs: 0,
    };
    if !repo.enabled {
        return Loaded { packages: Vec::new(), status };
    }
    if !repo.published() {
        // Nothing to ask (OTW's catalogue before it is published, #1804):
        // said in words, no request, no error.
        status.state = RepoState::Unpublished;
        status.text = repos::NOT_PUBLISHED.into();
        return Loaded { packages: Vec::new(), status };
    }
    status.at = Some(now);
    let dir = cache_of(cache_dir, repo);
    let base = repo.base.trim_end_matches('/');
    let fetched = get_limited(fetch, &format!("{base}/{INDEX}"), MAX_INDEX)
        .and_then(|index| Ok((index, get_limited(fetch, &format!("{base}/{SIG}"), 1024)?)));
    match fetched {
        Ok((index, sig)) => {
            let opened = open(repo, &index, &sig).and_then(|opened| {
                check_serial(read_serial(&dir), opened.serial)?;
                Ok(opened)
            });
            match opened {
                Ok(opened) => {
                    // Kept for when it cannot be reached; a copy that cannot
                    // be written only costs that.
                    let _ = std::fs::create_dir_all(&dir)
                        .and_then(|()| std::fs::write(dir.join(INDEX), &index))
                        .and_then(|()| std::fs::write(dir.join(SIG), &sig))
                        .and_then(|()| std::fs::write(dir.join("serial"), opened.serial.to_string()));
                    status.state = RepoState::Ok;
                    status.programs = opened.programs.len();
                    status.text = format!(
                        "{} program{} (index serial {})",
                        opened.programs.len(),
                        if opened.programs.len() == 1 { "" } else { "s" },
                        opened.serial
                    );
                    Loaded { packages: opened.packages(repo), status }
                }
                Err(why) => {
                    status.state = RepoState::Failed;
                    status.text = format!("Refused: {why}");
                    Loaded { packages: Vec::new(), status }
                }
            }
        }
        Err(e) => {
            let why = match &e {
                Error::NotFound(_) => format!("it has no {INDEX} or {SIG} (404)"),
                other => other.to_string(),
            };
            // The last good copy, checked again (the cache is the user's
            // to change).
            let kept = std::fs::read(dir.join(INDEX))
                .ok()
                .zip(std::fs::read(dir.join(SIG)).ok())
                .and_then(|(index, sig)| open(repo, &index, &sig).ok());
            match kept {
                Some(kept) => {
                    status.state = RepoState::Stale;
                    status.programs = kept.programs.len();
                    status.text = format!("Could not be reached ({why}): its last index (serial {}) is used", kept.serial);
                    Loaded { packages: kept.packages(repo), status }
                }
                None => {
                    status.state = RepoState::Failed;
                    status.text = format!("Could not be reached: {why}");
                    Loaded { packages: Vec::new(), status }
                }
            }
        }
    }
}

/// An icon's bytes, checked against the index's SHA-256 before they are
/// shown.
pub fn fetch_icon(fetch: &dyn Fetch, icon: &Icon) -> Result<Vec<u8>> {
    let bytes = get_limited(fetch, &icon.url, MAX_ICON)?;
    hash::verify(&icon.url, &icon.sha256, &hash::sha256_hex(&bytes))?;
    Ok(bytes)
}

#[cfg(test)]
#[path = "otw_repo_tests.rs"]
pub(crate) mod tests;
