//! Which package version an installed program is, from the version it
//! writes in the uninstall registry (`DisplayVersion`).
//!
//! Many packages number their releases one way and their programs another:
//! VLC's package 3.0.21 writes `3.0.21`, but the Visual C++ runtime's
//! package `14.44.35211.0` and a package `2024.1` whose program writes
//! `24.1.0.7` do not agree. winget keeps, for every version of a package,
//! the lowest and highest `DisplayVersion` its manifest's
//! `AppsAndFeaturesEntries` give (the index's `arp_min_version` /
//! `arp_max_version` for the newest version, `aMiV` / `aMaV` in the
//! package's version list for every version). An installed program is
//! then the package version whose range holds its `DisplayVersion`; one
//! that falls between ranges is "older than" the next version up ("< 3.0")
//! and one above every range is "newer than" the newest ("> 3.0").
//! Updates are judged on that mapped version.
//!
//! The mapping follows winget-cli's `GetMappedInstalledVersion`
//! (`src/AppInstallerRepositoryCore/CompositeSource.cpp`), its
//! `Manifest::GetArpVersionRange` (`src/AppInstallerCommonCore/Manifest/Manifest.cpp`)
//! and `VersionRange` and approximate versions
//! (`src/AppInstallerSharedLib/Versions.cpp`).
//!
//! The rules follow winget-cli, Copyright (c) Microsoft Corporation,
//! under the MIT License (https://github.com/microsoft/winget-cli/blob/master/LICENSE):
//! Permission is hereby granted, free of charge, to any person obtaining a
//! copy of this software and associated documentation files (the
//! "Software"), to deal in the Software without restriction, including
//! without limitation the rights to use, copy, modify, merge, publish,
//! distribute, sublicense, and/or sell copies of the Software, and to
//! permit persons to whom the Software is furnished to do so, subject to
//! the following conditions: The above copyright notice and this
//! permission notice shall be included in all copies or substantial
//! portions of the Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT
//! WARRANTY OF ANY KIND, EXPRESS OR IMPLIED.

use crate::error::Result;
use crate::index::Package;
use crate::manifest::{parse_version_data, Manifest, VersionEntry};
use crate::source::{Fetch, Source};
use crate::version::Version;
use std::path::PathBuf;

/// One package version and the registry versions its programs write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionArp {
    pub version: String,
    pub arp_min: Option<String>,
    pub arp_max: Option<String>,
}

impl VersionArp {
    /// The newest version as the index gives it.
    pub fn latest_of(package: &Package) -> VersionArp {
        VersionArp {
            version: package.latest_version.clone(),
            arp_min: package.arp_min_version.clone(),
            arp_max: package.arp_max_version.clone(),
        }
    }

    pub fn of_entry(entry: &VersionEntry) -> VersionArp {
        VersionArp {
            version: entry.version.clone(),
            arp_min: entry.arp_min.clone(),
            arp_max: entry.arp_max.clone(),
        }
    }

    /// The range, where the manifest gives one (winget's index always
    /// gives both ends; one alone is a range of one version).
    fn range(&self) -> Option<Range> {
        match (nonempty(&self.arp_min), nonempty(&self.arp_max)) {
            (Some(a), Some(b)) => Some(Range::new(Version::parse(a), Version::parse(b))),
            (Some(a), None) | (None, Some(a)) => Some(Range::new(Version::parse(a), Version::parse(a))),
            (None, None) => None,
        }
    }
}

fn nonempty(s: &Option<String>) -> Option<&str> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// The kinds of installer whose `AppsAndFeaturesEntries` count
/// (winget's `DoesInstallerTypeSupportArpVersionRange`): not portable
/// programs, fonts or Store packages, which write no uninstall entry of
/// their own.
pub fn type_has_arp_range(installer_type: &str) -> bool {
    matches!(
        installer_type.to_ascii_lowercase().as_str(),
        "exe" | "inno" | "msi" | "nullsoft" | "wix" | "burn" | "msix"
    )
}

/// The lowest and highest `DisplayVersion` a manifest's installers give
/// (winget's `Manifest::GetArpVersionRange`): what the index lists as the
/// version's `arp_min_version` / `arp_max_version`. A zip's own type is
/// the installer inside it.
pub fn manifest_arp_range(manifest: &Manifest) -> Option<(String, String)> {
    let mut found: Option<(Version, Version)> = None;
    for installer in &manifest.installers {
        let kind = match installer.installer_type.to_ascii_lowercase().as_str() {
            "zip" => installer.nested_installer_type.clone().unwrap_or_default(),
            other => other.to_string(),
        };
        if !type_has_arp_range(&kind) {
            continue;
        }
        for entry in &installer.apps_and_features {
            let Some(v) = nonempty(&entry.display_version) else {
                continue;
            };
            let v = Version::parse(v);
            found = Some(match found {
                None => (v.clone(), v),
                Some((lo, hi)) if v < lo => (v, hi),
                Some((lo, hi)) if v > hi => (lo, v),
                Some(range) => range,
            });
        }
    }
    found.map(|(lo, hi)| (lo.to_string(), hi.to_string()))
}

/// A closed range of versions.
#[derive(Debug, Clone)]
struct Range {
    min: Version,
    max: Version,
}

impl Range {
    fn new(a: Version, b: Version) -> Range {
        if a < b {
            Range { min: a, max: b }
        } else {
            Range { min: b, max: a }
        }
    }

    fn contains(&self, v: &Version) -> bool {
        *v >= self.min && *v <= self.max
    }

    fn is_single(&self, v: &Version) -> bool {
        self.min == *v && self.max == *v
    }

    fn overlaps(&self, other: &Range) -> bool {
        self.min <= other.max && self.max >= other.min
    }

    /// Wholly below `other` (winget throws for overlapping ranges, which
    /// its index never holds; here they are simply not "below").
    fn below(&self, other: &Range) -> bool {
        !self.overlaps(other) && self.min < other.min
    }
}

/// The package version an installed program is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mapped {
    /// No mapping applies: the registry version is the package version.
    Unmapped(String),
    /// The package version whose registry range holds it.
    Exact(String),
    /// Between ranges: older than this package version ("< 3.0").
    Below(String),
    /// Above every range: newer than this, the newest version ("> 3.0").
    Above(String),
}

impl Mapped {
    /// How winget writes it: "3.0", "< 3.0", "> 3.0".
    pub fn label(&self) -> String {
        match self {
            Mapped::Unmapped(v) | Mapped::Exact(v) => v.clone(),
            Mapped::Below(v) => format!("< {v}"),
            Mapped::Above(v) => format!("> {v}"),
        }
    }

    /// Whether `latest` is newer than the program, comparing approximate
    /// versions as winget does: "< 3.0" is older than 3.0 and newer than
    /// everything below it; "> 3.0" is newer than 3.0.
    pub fn is_older_than(&self, latest: &str) -> bool {
        let latest = Version::parse(latest);
        match self {
            Mapped::Unmapped(v) | Mapped::Exact(v) | Mapped::Above(v) => Version::parse(v) < latest,
            Mapped::Below(v) => Version::parse(v) <= latest,
        }
    }
}

/// Maps an installed `DisplayVersion` to a package version (winget's
/// `GetMappedInstalledVersion`). `latest` is the newest version as the
/// index gives it; `versions` the package's version list (any order),
/// empty when it was not fetched: then only the newest version's range
/// is known.
pub fn map_installed(installed: &str, latest: &VersionArp, versions: &[VersionArp]) -> Mapped {
    let unmapped = || Mapped::Unmapped(installed.to_string());
    // If the newest version has no range of its own, or one that is just
    // its version, nothing is mapped.
    let same = |s: &Option<String>| nonempty(s).is_none_or(|s| s == latest.version.trim());
    if same(&latest.arp_min) && same(&latest.arp_max) {
        return unmapped();
    }
    let mut known: Vec<&VersionArp> = versions.iter().filter(|v| v.range().is_some()).collect();
    if latest.range().is_some()
        && !known.iter().any(|v| Version::parse(&v.version) == Version::parse(&latest.version))
    {
        known.push(latest);
    }
    // The text differs somewhere, or there is nothing to map.
    let differs = known.iter().any(|v| {
        let ends = [nonempty(&v.arp_min), nonempty(&v.arp_max)];
        ends.iter().flatten().any(|e| *e != v.version.trim())
    });
    if !differs {
        return unmapped();
    }
    // Newest first.
    let mut map: Vec<(Version, Range)> = known
        .iter()
        .filter(|v| !v.version.trim().is_empty() && !v.version.eq_ignore_ascii_case("unknown"))
        .filter_map(|v| Some((Version::parse(&v.version), v.range()?)))
        .collect();
    map.sort_by(|a, b| b.0.cmp(&a.0));

    // Mapping is needed when a range is not just its version (1.0 is
    // 1.0.0); the approximate mapping only when the ranges go down as the
    // versions do.
    let needed = map.iter().any(|(v, r)| !r.is_single(v));
    if !needed {
        return unmapped();
    }
    let descending = map.windows(2).all(|w| w[1].1.below(&w[0].1));
    let have = Version::parse(installed);
    if let Some((v, _)) = map.iter().find(|(_, r)| r.contains(&have)) {
        return Mapped::Exact(v.to_string());
    }
    if descending {
        // From the oldest up: the first version whose range starts above
        // the program is the one it is older than.
        let mut last_greater: Option<&Version> = None;
        for (v, r) in map.iter().rev() {
            if have < r.min {
                return Mapped::Below(v.to_string());
            }
            last_greater = Some(v);
        }
        if let Some(v) = last_greater {
            return Mapped::Above(v.to_string());
        }
    }
    unmapped()
}

/// Whether the newest version's registry versions differ from its own, so
/// the version list is worth fetching to map older programs exactly.
pub fn needs_version_list(package: &Package) -> bool {
    let latest = VersionArp::latest_of(package);
    let same = |s: &Option<String>| nonempty(s).is_none_or(|s| s == latest.version.trim());
    !(same(&latest.arp_min) && same(&latest.arp_max))
}

/// The package's version list with each version's registry range, kept in
/// the cache under the hash the index gives for it (a new index with a new
/// list fetches it again).
pub fn version_list<F: Fetch>(source: &Source<F>, package: &Package) -> Result<Vec<VersionArp>> {
    let path = cache_path(source, package);
    if let Some(path) = &path {
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Ok(list) = parse_version_data(&text) {
                return Ok(list.iter().map(VersionArp::of_entry).collect());
            }
        }
    }
    let list = source.versions(package)?;
    if let Some(path) = &path {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, to_text(&list));
    }
    Ok(list.iter().map(VersionArp::of_entry).collect())
}

fn cache_path<F>(source: &Source<F>, package: &Package) -> Option<PathBuf> {
    if package.hash.len() < 8 {
        return None;
    }
    let id: String = package
        .id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || "._-+".contains(c) { c } else { '_' })
        .collect();
    Some(
        source
            .cache_dir
            .join("versions")
            .join(format!("{id}-{}.yml", &package.hash[..8])),
    )
}

/// The version list written back as winget's YAML (only what is read).
fn to_text(list: &[VersionEntry]) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let mut out = String::from("sV: 1.0\nvD:\n");
    for e in list {
        out.push_str(&format!("- v: {}\n", q(&e.version)));
        if let Some(a) = &e.arp_min {
            out.push_str(&format!("  aMiV: {}\n", q(a)));
        }
        if let Some(a) = &e.arp_max {
            out.push_str(&format!("  aMaV: {}\n", q(a)));
        }
        out.push_str(&format!("  rP: {}\n  s256H: {}\n", q(&e.relative_path), q(&e.sha256)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::parse_manifest;

    fn va(version: &str, min: &str, max: &str) -> VersionArp {
        let s = |x: &str| (!x.is_empty()).then(|| x.to_string());
        VersionArp {
            version: version.into(),
            arp_min: s(min),
            arp_max: s(max),
        }
    }

    #[test]
    fn no_range_or_the_same_range_maps_nothing() {
        let latest = va("3.0.21", "", "");
        assert_eq!(map_installed("3.0.20", &latest, &[]), Mapped::Unmapped("3.0.20".into()));
        let latest = va("3.0.21", "3.0.21", "3.0.21");
        let versions = [latest.clone(), va("3.0.20", "3.0.20", "3.0.20")];
        assert_eq!(map_installed("3.0.20", &latest, &versions), Mapped::Unmapped("3.0.20".into()));
    }

    // Versions 1.0, 2.0, 3.0 whose programs write 11.x, 12.x, 13.x.
    fn three() -> (VersionArp, Vec<VersionArp>) {
        let v = vec![
            va("3.0", "13.0", "13.5"),
            va("2.0", "12.0", "12.5"),
            va("1.0", "11.0", "11.5"),
        ];
        (v[0].clone(), v)
    }

    #[test]
    fn a_registry_version_in_a_range_is_that_version() {
        let (latest, all) = three();
        assert_eq!(map_installed("12.2", &latest, &all), Mapped::Exact("2.0".into()));
        assert_eq!(map_installed("13.5", &latest, &all), Mapped::Exact("3.0".into()));
        assert_eq!(map_installed("11.0", &latest, &all), Mapped::Exact("1.0".into()));
        assert!(map_installed("12.2", &latest, &all).is_older_than("3.0"));
        assert!(!map_installed("13.1", &latest, &all).is_older_than("3.0"));
    }

    #[test]
    fn between_ranges_is_older_than_the_next_version() {
        let (latest, all) = three();
        assert_eq!(map_installed("12.7", &latest, &all), Mapped::Below("3.0".into()));
        assert_eq!(map_installed("10", &latest, &all), Mapped::Below("1.0".into()));
        assert_eq!(map_installed("12.7", &latest, &all).label(), "< 3.0");
        assert!(map_installed("12.7", &latest, &all).is_older_than("3.0"));
    }

    #[test]
    fn above_every_range_is_newer_than_the_newest() {
        let (latest, all) = three();
        let m = map_installed("14", &latest, &all);
        assert_eq!(m, Mapped::Above("3.0".into()));
        assert_eq!(m.label(), "> 3.0");
        assert!(!m.is_older_than("3.0"));
    }

    #[test]
    fn ranges_out_of_order_map_only_exactly() {
        let all = vec![va("3.0", "11.0", "11.5"), va("2.0", "12.0", "12.5")];
        assert_eq!(map_installed("12.1", &all[0], &all), Mapped::Exact("2.0".into()));
        assert_eq!(map_installed("10", &all[0], &all), Mapped::Unmapped("10".into()));
    }

    #[test]
    fn different_schemes_in_every_release() {
        // A package numbered by year whose program writes another scheme.
        let all = vec![va("2024.1", "24.1.0.7", "24.1.0.7"), va("2023.4", "23.4.0.2", "23.4.0.2")];
        let latest = all[0].clone();
        assert!(!map_installed("24.1.0.7", &latest, &all).is_older_than("2024.1"));
        assert_eq!(map_installed("23.4.0.2", &latest, &all), Mapped::Exact("2023.4".into()));
        assert!(map_installed("23.4.0.2", &latest, &all).is_older_than("2024.1"));
        // Compared as plain versions, 24.1.0.7 would be far older than
        // 2024.1, and 2023.4 newer than 24.1.0.7.
    }

    #[test]
    fn only_the_newest_range_known() {
        // Offline, or the list not fetched: the newest version's range
        // alone decides.
        let latest = va("2024.1", "24.1.0.0", "24.1.0.9");
        assert_eq!(map_installed("24.1.0.7", &latest, &[]), Mapped::Exact("2024.1".into()));
        assert_eq!(map_installed("23.9", &latest, &[]), Mapped::Below("2024.1".into()));
        assert_eq!(map_installed("25", &latest, &[]), Mapped::Above("2024.1".into()));
    }

    #[test]
    fn manifest_ranges_count_installers_that_write_registry_entries() {
        let text = "PackageIdentifier: A.B\nPackageVersion: '2024.1'\nInstallers:\n\
- InstallerUrl: https://e.com/a.exe\n  InstallerType: exe\n  AppsAndFeaturesEntries:\n  - DisplayVersion: 24.1.0.7\n\
- InstallerUrl: https://e.com/a.msi\n  InstallerType: wix\n  AppsAndFeaturesEntries:\n  - DisplayVersion: 24.1.0.3\n\
- InstallerUrl: https://e.com/a.zip\n  InstallerType: zip\n  NestedInstallerType: portable\n  AppsAndFeaturesEntries:\n  - DisplayVersion: 99\n";
        let m = parse_manifest(text).unwrap();
        assert_eq!(
            manifest_arp_range(&m),
            Some(("24.1.0.3".to_string(), "24.1.0.7".to_string()))
        );
        let none = parse_manifest("PackageIdentifier: A.B\nPackageVersion: 1\nInstallers:\n- InstallerUrl: https://e.com/a.exe\n  InstallerType: exe\n").unwrap();
        assert_eq!(manifest_arp_range(&none), None);
    }

    #[test]
    fn version_data_ranges_parse_and_round_trip() {
        let text = "sV: 1.0\nvD:\n- v: 3.0.21\n  rP: m/a\n  s256H: ab\n- v: '14.44.35211.0'\n  aMiV: 14.44.35211.0\n  aMaV: 14.44.35211.0\n  rP: m/b\n  s256H: cd\n";
        let list = parse_version_data(text).unwrap();
        let vc = list.iter().find(|e| e.version == "14.44.35211.0").unwrap();
        assert_eq!(vc.arp_max.as_deref(), Some("14.44.35211.0"));
        assert_eq!(list.iter().find(|e| e.version == "3.0.21").unwrap().arp_min, None);
        assert_eq!(parse_version_data(&to_text(&list)).unwrap(), list);
    }

    #[test]
    fn the_version_list_is_fetched_once_per_index_hash() {
        use crate::source::tests::{fake_source, temp_dir};
        let cache = temp_dir("arp-version-list");
        let src = fake_source(&cache);
        let (index, _) = src.index(false).unwrap();
        let p = index.get("7zip.7zip").unwrap();
        let first = version_list(&src, p).unwrap();
        let asked = src.fetch.requests.borrow().len();
        let second = version_list(&src, p).unwrap();
        assert_eq!(first, second);
        assert_eq!(src.fetch.requests.borrow().len(), asked, "read from the cache");
        assert!(!first.is_empty());
        std::fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn updates_are_judged_on_the_mapped_version_and_lists_fetched_once() {
        use crate::index::Index;
        use crate::upgrade::{available_updates, available_updates_mapped, tests::app, State};
        let package = Package {
            id: "Year.Tool".into(),
            name: "Year Tool".into(),
            latest_version: "2024.1".into(),
            arp_min_version: Some("24.1.0.7".into()),
            arp_max_version: Some("24.1.0.7".into()),
            hash: "0123456789abcdef".into(),
            product_codes: vec!["yeartool".into()],
            ..Default::default()
        };
        let index = Index {
            packages: vec![package],
        };
        let apps = vec![
            app("YearTool", "Year Tool", "Year", "24.1.0.7"),
            app("YearTool", "Year Tool", "Year", "23.4.0.2"),
            app("YearTool", "Year Tool", "Year", "22.0"),
        ];
        let mut asked = 0;
        let ups = available_updates_mapped(&index, &apps, &State::default(), &mut |p| {
            asked += 1;
            assert_eq!(p.id, "Year.Tool");
            vec![
                va("2024.1", "24.1.0.7", "24.1.0.7"),
                va("2023.4", "23.4.0.2", "23.4.0.2"),
            ]
        });
        assert_eq!(asked, 1, "one version list per package");
        // 24.1.0.7 is 2024.1, the newest: no update. 23.4.0.2 is 2023.4 and
        // 22.0 is "< 2023.4": both are offered 2024.1 (once: same key).
        assert_eq!(ups.len(), 1);
        assert_eq!(ups[0].app.version, "23.4.0.2");
        assert_eq!(ups[0].available, "2024.1");
        // Without the list, the newest version's range still keeps the
        // current program from being offered its own version again.
        let ups = available_updates(&index, &apps[..1], &State::default());
        assert!(ups.is_empty(), "{ups:?}");
    }

    // The real version lists (winget's index, December 2026) of packages
    // whose programs write other versions than the package's.

    #[test]
    fn real_python_writes_a_build_number_into_its_third_part() {
        let all = [
            va("3.12.10", "3.12.10150.0", "3.12.10150.0"),
            va("3.12.9", "3.12.9150.0", "3.12.9150.0"),
            va("3.12.8", "3.12.8150.0", "3.12.8150.0"),
        ];
        let latest = &all[0];
        assert_eq!(map_installed("3.12.9150.0", latest, &all), Mapped::Exact("3.12.9".into()));
        assert!(map_installed("3.12.9150.0", latest, &all).is_older_than("3.12.10"));
        assert!(!map_installed("3.12.10150.0", latest, &all).is_older_than("3.12.10"));
        // As plain versions, 3.12.9150.0 is newer than 3.12.10.
        assert!(Version::parse("3.12.9150.0") > Version::parse("3.12.10"));
    }

    #[test]
    fn real_goland_numbers_its_builds_apart_from_its_releases() {
        let all = [
            va("2026.3.1", "263.8311.214", "263.8311.214"),
            va("2026.3.0.1", "263.7307.354", "263.7307.354"),
            va("2026.3", "263.7307.211", "263.7307.211"),
            va("2026.2.4", "262.11879.101", "262.11879.101"),
        ];
        let latest = &all[0];
        assert_eq!(map_installed("263.7307.354", latest, &all), Mapped::Exact("2026.3.0.1".into()));
        assert_eq!(map_installed("262.11879.101", latest, &all), Mapped::Exact("2026.2.4".into()));
        assert!(!map_installed("263.8311.214", latest, &all).is_older_than("2026.3.1"));
        // A build between two releases is older than the next one.
        assert_eq!(map_installed("263.7307.300", latest, &all), Mapped::Below("2026.3.0.1".into()));
    }

    #[test]
    fn real_tunnel_writes_a_range_per_release() {
        // Its installers write 26.6.0.357 (one) and 26.6.0.1778 (another):
        // both are 26.06, the newest. Compared with the highest alone,
        // 26.6.0.357 looked older than 26.06.
        let all = [
            va("26.06", "26.6.0.357", "26.6.0.1778"),
            va("26.03", "26.3.0.110", "26.3.0.1472"),
            va("25.11.0.1393", "25.11.0.1393", "25.11.0.1393"),
        ];
        let latest = &all[0];
        for v in ["26.6.0.357", "26.6.0.1000", "26.6.0.1778"] {
            assert_eq!(map_installed(v, latest, &all), Mapped::Exact("26.06".into()), "{v}");
            assert!(!map_installed(v, latest, &all).is_older_than("26.06"), "{v}");
        }
        // Even without the version list.
        assert!(!map_installed("26.6.0.357", latest, &[]).is_older_than("26.06"));
        assert!(map_installed("26.3.0.1472", latest, &all).is_older_than("26.06"));
    }

    #[test]
    fn real_prerelease_ranges_and_a_version_without_one() {
        let work = [
            va("8.39.3", "8.39.3-b1", "8.39.3.1"),
            va("8.38.5", "8.38.5-b1", "8.38.5.1"),
        ];
        assert_eq!(map_installed("8.39.3.1", &work[0], &work), Mapped::Exact("8.39.3".into()));
        assert_eq!(map_installed("8.38.5.1", &work[0], &work), Mapped::Exact("8.38.5".into()));
        assert!(map_installed("8.38.5.1", &work[0], &work).is_older_than("8.39.3"));
        // DebugDiag 2.3.2.11 writes 2.3.2.12; its 2.3.0.38 has no range.
        let diag = [va("2.3.2.11", "2.3.2.12", "2.3.2.12"), va("2.3.0.38", "", "")];
        assert!(!map_installed("2.3.2.12", &diag[0], &diag).is_older_than("2.3.2.11"));
        assert_eq!(map_installed("2.3.0.38", &diag[0], &diag), Mapped::Below("2.3.2.11".into()));
        assert!(map_installed("2.3.0.38", &diag[0], &diag).is_older_than("2.3.2.11"));
    }

    #[test]
    fn real_programs_whose_registry_versions_are_the_package_versions() {
        // What the real installers wrote under OTW (Firefox Setup 161.0,
        // vc_redist 14.44.35211, VLC 3.0.24, Notepad++ 8.9.9.1, IrfanView
        // 4.76): their packages give no registry ranges, so nothing is
        // mapped and the versions compare as they are.
        for (installed, latest) in [
            ("161.0", "162.0"),
            ("14.44.35211.0", "14.52.37029.0"),
            ("3.0.24", "3.0.24"),
            ("8.9.9.1", "8.9.9.1"),
            ("4.76", "4.76"),
        ] {
            let l = va(latest, "", "");
            let m = map_installed(installed, &l, &[va("3.0.17.4", "3.0.17.0", "3.0.17.4")]);
            assert_eq!(m, Mapped::Unmapped(installed.into()));
            assert_eq!(m.is_older_than(latest), installed != latest, "{installed}");
        }
    }
}
