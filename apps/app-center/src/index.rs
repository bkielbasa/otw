//! The package index: the `packages` table of winget's source2 `index.db`
//! plus each package's tags and commands.

use crate::error::{Error, Result};
use crate::hash::to_hex;
use crate::sqlite::{Database, Row};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub moniker: Option<String>,
    pub latest_version: String,
    /// SHA-256 of the package's version data, hex. Its first 8 digits are
    /// part of the version data's URL.
    pub hash: String,
    pub tags: Vec<String>,
    pub commands: Vec<String>,
    /// The lowest and highest `DisplayVersion` its programs write in the
    /// uninstall registry, when that differs from the package version.
    pub arp_min_version: Option<String>,
    pub arp_max_version: Option<String>,
    /// Lower case: Windows Installer product codes and the names of the
    /// uninstall keys its installers write ("notepad++").
    pub product_codes: Vec<String>,
    /// Lower case Windows Installer upgrade codes.
    pub upgrade_codes: Vec<String>,
    /// Its programs' names and publishers, normalized as
    /// [`crate::normalize`] does ("mozillafirefox", "mozillafirefox(X64)").
    pub norm_names: Vec<String>,
    pub norm_publishers: Vec<String>,
    /// The repository it is from when that is OTW's catalogue or an added
    /// one ([`crate::otw_repo`]); `None`: the community (winget) catalogue.
    pub repo: Option<RepoLabel>,
    /// A program of an added repository: its manifest, from the repository's
    /// signed index (there is nothing more to fetch).
    pub manifest: Option<Box<crate::manifest::Manifest>>,
}

/// Which added repository a package is from: its id (base address) and
/// name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RepoLabel {
    pub id: String,
    pub name: String,
}

impl Package {
    /// The publisher part of the identifier ("Mozilla" for
    /// "Mozilla.Firefox"): winget identifiers are `Publisher.Package`, and
    /// the index has no other publisher name.
    pub fn publisher_hint(&self) -> &str {
        if let Some(m) = &self.manifest {
            return &m.publisher;
        }
        match self.id.split_once('.') {
            Some((publisher, rest)) if !publisher.is_empty() && !rest.is_empty() => publisher,
            _ => "",
        }
    }

    /// The id of the repository it is from (`None`: the community catalogue).
    pub fn repo_id(&self) -> Option<&str> {
        self.repo.as_ref().map(|r| r.id.as_str())
    }

    /// The repository's name, for labels.
    pub fn repo_name(&self) -> &str {
        self.repo
            .as_ref()
            .map(|r| r.name.as_str())
            .unwrap_or(crate::repos::COMMUNITY_NAME)
    }

    /// The repository's name, short, for a row of results: "Community"
    /// for the community catalogue.
    pub fn repo_label(&self) -> &str {
        self.repo.as_ref().map(|r| r.name.as_str()).unwrap_or("Community")
    }

    /// What tells it apart from a package of the same id in another
    /// repository: its id, and for an added repository's `@` and that
    /// repository's address.
    pub fn key(&self) -> String {
        match &self.repo {
            None => self.id.clone(),
            Some(r) => format!("{}@{}", self.id, r.id),
        }
    }

    /// Path of the package's version list, relative to the source's base URL.
    pub fn version_data_path(&self) -> Result<String> {
        if self.hash.len() < 8 {
            return Err(Error::format(format!(
                "{} has no version data hash",
                self.id
            )));
        }
        Ok(format!(
            "packages/{}/{}/versionData.mszyml",
            crate::util::encode_segment(&self.id),
            &self.hash[..8]
        ))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Index {
    pub packages: Vec<Package>,
}

/// Reads a lookup table such as `tags2` (rowid → text) and its map table
/// such as `tags2_map` ((text rowid, package rowid)) into package → texts.
fn many_to_many(db: &Database, values: &str, map: &str) -> Result<HashMap<i64, Vec<String>>> {
    let mut names = HashMap::new();
    for row in db.table(values)? {
        if let (Some(id), Some(text)) = (row.rowid, row.get(1).as_text()) {
            names.insert(id, text.to_string());
        }
    }
    let mut out: HashMap<i64, Vec<String>> = HashMap::new();
    for row in db.table(map)? {
        let (Some(value), Some(pkg)) = (row.get(0).as_int(), row.get(1).as_int()) else {
            continue;
        };
        if let Some(name) = names.get(&value) {
            out.entry(pkg).or_default().push(name.clone());
        }
    }
    Ok(out)
}

/// Reads a table of (text, package rowid) pairs such as `productcodes2`
/// into package → texts. A table the index lacks gives nothing.
fn pairs(db: &Database, table: &str) -> HashMap<i64, Vec<String>> {
    let mut out: HashMap<i64, Vec<String>> = HashMap::new();
    let Ok(rows) = db.table(table) else {
        return out;
    };
    for row in rows {
        if let (Some(value), Some(pkg)) = (row.get(0).as_text(), row.get(1).as_int()) {
            out.entry(pkg).or_default().push(value.to_string());
        }
    }
    out
}

fn text(row: &Row, i: usize) -> Option<String> {
    row.get(i)
        .as_text()
        .map(str::to_string)
        .filter(|s| !s.is_empty())
}

impl Index {
    /// Loads the index from the bytes of a source2 `index.db`.
    pub fn from_sqlite(data: &[u8]) -> Result<Index> {
        let db = Database::open(data)?;
        let major = db
            .table("metadata")?
            .into_iter()
            .find(|r| r.get(0).as_text() == Some("majorVersion"))
            .and_then(|r| text(&r, 1));
        if major.as_deref() != Some("2") {
            return Err(Error::format(format!(
                "index schema version {} is not supported (expected 2)",
                major.unwrap_or_else(|| "unknown".into())
            )));
        }
        let mut tags = many_to_many(&db, "tags2", "tags2_map")?;
        let mut commands = many_to_many(&db, "commands2", "commands2_map")?;
        let mut product_codes = pairs(&db, "productcodes2");
        let mut upgrade_codes = pairs(&db, "upgradecodes2");
        let mut norm_names = pairs(&db, "norm_names2");
        let mut norm_publishers = pairs(&db, "norm_publishers2");
        let mut packages = Vec::new();
        for row in db.table("packages")? {
            let Some(rowid) = row.rowid else { continue };
            let (Some(id), Some(name)) = (text(&row, 1), text(&row, 2)) else {
                continue;
            };
            packages.push(Package {
                id,
                name,
                moniker: text(&row, 3),
                latest_version: text(&row, 4).unwrap_or_default(),
                hash: row.get(7).as_blob().map(to_hex).unwrap_or_default(),
                tags: tags.remove(&rowid).unwrap_or_default(),
                commands: commands.remove(&rowid).unwrap_or_default(),
                arp_min_version: text(&row, 5),
                arp_max_version: text(&row, 6),
                product_codes: product_codes.remove(&rowid).unwrap_or_default(),
                upgrade_codes: upgrade_codes.remove(&rowid).unwrap_or_default(),
                norm_names: norm_names.remove(&rowid).unwrap_or_default(),
                norm_publishers: norm_publishers.remove(&rowid).unwrap_or_default(),
                repo: None,
                manifest: None,
            });
        }
        Ok(Index { packages })
    }

    /// Finds a package by its identifier, ignoring case like winget does:
    /// the first repository's in the list's order.
    pub fn get(&self, id: &str) -> Option<&Package> {
        self.packages.iter().find(|p| p.id.eq_ignore_ascii_case(id))
    }

    /// The package of `id` in the repository `repo` (`None`, "" or
    /// "community": the community catalogue), and nowhere else.
    pub fn get_in(&self, id: &str, repo: Option<&str>) -> Option<&Package> {
        let repo = repo.filter(|r| !r.is_empty() && *r != crate::repos::COMMUNITY);
        self.packages
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(id) && p.repo_id() == repo)
    }

    /// The package whose [`Package::key`] is `key`.
    pub fn by_key(&self, key: &str) -> Option<&Package> {
        match key.split_once('@') {
            Some((id, repo)) if repo.contains("://") || repo == crate::repos::OTW => self.get_in(id, Some(repo)),
            _ => self.get_in(key, None),
        }
    }

    /// Every package of `id`, one per repository.
    pub fn all_of(&self, id: &str) -> Vec<&Package> {
        self.packages
            .iter()
            .filter(|p| p.id.eq_ignore_ascii_case(id))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn fixture_index() -> Index {
        let data = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/index.db"
        ))
        .unwrap();
        Index::from_sqlite(&data).unwrap()
    }

    #[test]
    fn loads_packages_with_tags_and_commands() {
        let index = fixture_index();
        assert_eq!(index.packages.len(), 611);
        let seven = index.get("7zip.7zip").unwrap();
        assert_eq!(seven.name, "7-Zip");
        assert_eq!(seven.moniker.as_deref(), Some("7zip"));
        assert_eq!(seven.latest_version, "26.06");
        assert!(seven.hash.starts_with("a701c043"));
        assert!(
            seven.tags.iter().any(|t| t == "archiver"),
            "{:?}",
            seven.tags
        );
        assert!(
            seven.commands.iter().any(|c| c == "7z"),
            "{:?}",
            seven.commands
        );
    }

    #[test]
    fn loads_what_matches_installed_programs() {
        let index = fixture_index();
        let npp = index.get("Notepad++.Notepad++").unwrap();
        assert!(
            npp.product_codes.iter().any(|c| c == "notepad++"),
            "{:?}",
            npp.product_codes
        );
        assert_eq!(npp.norm_names, ["notepad"]);
        assert_eq!(npp.norm_publishers, ["notepadteam"]);
        assert_eq!(
            npp.upgrade_codes,
            ["{cdb13460-04df-4708-a7fd-4cb4a0684605}"]
        );
        let firefox = index.get("Mozilla.Firefox").unwrap();
        assert!(
            firefox
                .norm_names
                .iter()
                .any(|n| n == "mozillafirefox(X64)"),
            "{:?}",
            firefox.norm_names
        );
        assert_eq!(firefox.norm_publishers, ["mozilla"]);
        // The synthetic packages have none.
        assert!(index
            .get("Synthetic.Package0001")
            .unwrap()
            .product_codes
            .is_empty());
    }

    #[test]
    fn lookup_ignores_case() {
        let index = fixture_index();
        assert_eq!(
            index.get("notepad++.notepad++").unwrap().id,
            "Notepad++.Notepad++"
        );
        assert!(index.get("No.Such.Package").is_none());
    }

    #[test]
    fn publisher_hint_is_the_first_id_part() {
        let p = |id: &str| Package {
            id: id.into(),
            ..Default::default()
        };
        assert_eq!(
            p("Mozilla.Firefox.DeveloperEdition").publisher_hint(),
            "Mozilla"
        );
        assert_eq!(p("Notepad++.Notepad++").publisher_hint(), "Notepad++");
        assert_eq!(p("NoDot").publisher_hint(), "");
        assert_eq!(p(".x").publisher_hint(), "");
    }

    #[test]
    fn version_data_path() {
        let index = fixture_index();
        assert_eq!(
            index.get("7zip.7zip").unwrap().version_data_path().unwrap(),
            "packages/7zip.7zip/a701c043/versionData.mszyml"
        );
        assert!(Package::default().version_data_path().is_err());
    }

    #[test]
    fn synthetic_tag_map_spans_many_pages() {
        let index = fixture_index();
        let tagged = index
            .packages
            .iter()
            .filter(|p| p.tags.iter().any(|t| t == "synthetic-tag"))
            .count();
        assert_eq!(tagged, 600);
    }

    #[test]
    fn rejects_other_databases() {
        assert!(Index::from_sqlite(b"nope").is_err());
    }
}
