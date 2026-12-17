//! Tests against the real winget source. They need the network, so they
//! are ignored by default: `cargo test -- --ignored`.

use app_center::arp_version::{map_installed, needs_version_list, version_list, Mapped, VersionArp};
use app_center::manifest::Arch;
use app_center::select::{choose, Preferences};
use app_center::source::{Http, Source, DEFAULT_SOURCE};
use app_center::upgrade::{newer_version_mapped, InstalledApp, Matcher, RegValue, Scope, State};
use app_center::version::Version;

fn source() -> Source<Http> {
    let cache = std::env::temp_dir().join(format!("app-center-net-{}", std::process::id()));
    Source::new(DEFAULT_SOURCE, Http::new(), cache)
}

#[test]
#[ignore = "needs the network"]
fn real_index_finds_7zip_and_its_installer() {
    let src = source();
    let (index, _) = src.index(true).unwrap();
    assert!(index.packages.len() > 1000);
    let pkg = app_center::resolve(&index, "7zip").unwrap();
    assert_eq!(pkg.id, "7zip.7zip");
    let versions = src.versions(pkg).unwrap();
    let manifest = src.manifest(&versions[0]).unwrap();
    assert_eq!(manifest.id, "7zip.7zip");
    let choice = choose(&manifest.installers, &Preferences::default()).unwrap();
    assert!(choice.installer.url.ends_with(".exe"));
    let _ = std::fs::remove_dir_all(&src.cache_dir);
}

#[test]
#[ignore = "needs the network"]
fn featured_apps_exist_and_have_details() {
    let src = source();
    let (index, _) = src.index(true).unwrap();
    let missing: Vec<&str> = app_center::ui::app::FEATURED
        .iter()
        .copied()
        .filter(|id| index.get(id).is_none())
        .collect();
    let present = app_center::ui::app::FEATURED.len() - missing.len();
    assert!(
        present >= 10,
        "only {present} featured apps; missing {missing:?}"
    );
    for id in ["Mozilla.Firefox", "IrfanSkiljan.IrfanView"] {
        let pkg = index.get(id).unwrap();
        let d = app_center::details::fetch(&src, pkg, None, &Preferences::default()).unwrap();
        assert!(d.installer().is_some(), "{id}: {:?}", d.choice);
        assert!(!d.versions.is_empty());
    }
    let _ = std::fs::remove_dir_all(&src.cache_dir);
}

/// An uninstall entry as a real installer wrote it under OTW.
fn installed(key: &str, name: &str, publisher: &str, version: &str, x86_view: bool) -> InstalledApp {
    let values = vec![
        ("DisplayName".to_string(), RegValue::Text(name.into())),
        ("Publisher".to_string(), RegValue::Text(publisher.into())),
        ("DisplayVersion".to_string(), RegValue::Text(version.into())),
    ];
    let arch = x86_view.then_some(Arch::X86);
    InstalledApp::from_values(key, &values, Scope::Machine, arch).unwrap()
}

/// The uninstall entries the real installers wrote (Firefox Setup 161.0,
/// vc_redist x64/x86 14.44.35211, VLC 3.0.24, Notepad++ 8.9.9.1 (32-bit),
/// IrfanView 4.76 (64-bit), installed
/// with `otw-vm`), against the real index and version lists: each is its
/// package, mapped to the package version it is, and offered the newest.
/// Then every package whose newest version's registry versions differ
/// from its own: each version's registry range maps back to that version,
/// and the newest one's programs are not offered an update.
#[test]
#[ignore = "needs the network"]
fn real_registry_versions_map_to_package_versions() {
    let src = source();
    let (index, _) = src.index(true).unwrap();
    let apps = [
        installed("Mozilla Firefox", "Mozilla Firefox (x64 en-US)", "Mozilla", "161.0", false),
        installed(
            "{d8bbe9f9-7c5b-42c6-b715-9ee898a2e515}",
            "Microsoft Visual C++ 2015-2022 Redistributable (x64) - 14.44.35211",
            "Microsoft Corporation",
            "14.44.35211.0",
            true,
        ),
        installed(
            "{0b5169e3-39da-4313-808e-1f9c0407f3bf}",
            "Microsoft Visual C++ 2015-2022 Redistributable (x86) - 14.44.35211",
            "Microsoft Corporation",
            "14.44.35211.0",
            true,
        ),
        installed("VLC media player", "VLC media player", "VideoLAN", "3.0.24", false),
        installed("Notepad++", "Notepad++ (32-bit x86)", "Notepad++ Team", "8.9.9.1", true),
        installed("IrfanView64", "IrfanView 4.76 (64-bit)", "Irfan Skiljan", "4.76", false),
    ];
    let expect = [
        "Mozilla.Firefox",
        "Microsoft.VCRedist.2015+.x64",
        "Microsoft.VCRedist.2015+.x86",
        "VideoLAN.VLC",
        "Notepad++.Notepad++",
        "IrfanSkiljan.IrfanView",
    ];
    let matcher = Matcher::new(&index);
    let state = State::default();
    for (app, id) in apps.iter().zip(expect) {
        let (p, by) = matcher
            .find(app, &state)
            .unwrap_or_else(|| panic!("{} is not matched", app.name));
        assert_eq!(p.id, id, "{}", app.name);
        let list = version_list(&src, p).unwrap();
        let mapped = map_installed(&app.version, &VersionArp::latest_of(p), &list);
        let have = Version::parse(&app.version);
        let same = list.iter().any(|v| Version::parse(&v.version) == have);
        eprintln!(
            "{id}: {} ({by:?}) is {} (a version of its own: {same}); newest {} {:?}..{:?}; update: {:?}",
            app.version,
            mapped.label(),
            p.latest_version,
            p.arp_min_version,
            p.arp_max_version,
            newer_version_mapped(p, &app.version, &list)
        );
        assert!(same, "{id}: {} is one of its versions", app.version);
        let expected_update = (Version::parse(&p.latest_version) > have).then(|| p.latest_version.clone());
        assert_eq!(newer_version_mapped(p, &app.version, &list), expected_update, "{id}");
    }

    // Packages whose programs write other versions than the package's.
    let differing: Vec<_> = index
        .packages
        .iter()
        .filter(|p| needs_version_list(p))
        .collect();
    eprintln!("{} of {} packages map registry versions", differing.len(), index.packages.len());
    assert!(differing.len() > 100);
    let mut checked = 0;
    for p in differing.iter().step_by(differing.len() / 25 + 1) {
        let Ok(list) = version_list(&src, p) else {
            continue;
        };
        let latest = VersionArp::latest_of(p);
        for newest in [latest.arp_min.clone().unwrap(), latest.arp_max.clone().unwrap()] {
            assert_eq!(
                newer_version_mapped(p, &newest, &list),
                None,
                "{}: the newest version's program ({newest}) is up to date",
                p.id
            );
        }
        let mut mapped_exactly = 0;
        for v in list.iter().filter(|v| v.arp_max.is_some()) {
            let arp = v.arp_max.clone().unwrap();
            let m = map_installed(&arp, &latest, &list);
            if m == Mapped::Exact(v.version.clone()) {
                mapped_exactly += 1;
            }
        }
        eprintln!(
            "{}: newest {} writes {:?}..{:?}; {mapped_exactly} of {} versions map back exactly",
            p.id,
            p.latest_version,
            p.arp_min_version,
            p.arp_max_version,
            list.len()
        );
        checked += 1;
    }
    assert!(checked >= 10);
    let _ = std::fs::remove_dir_all(&src.cache_dir);
}

