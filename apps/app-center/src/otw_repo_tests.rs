use super::*;
use crate::source::tests::{temp_dir, FakeFetch};
use ring::signature::{Ed25519KeyPair, KeyPair};

pub const LAN: &str = "http://192.168.1.3:8766";

/// A test key from a fixed seed.
pub fn keypair(seed: u8) -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
}

pub fn public(seed: u8) -> [u8; 32] {
    keypair(seed).public_key().as_ref().try_into().unwrap()
}

pub fn sign(seed: u8, data: &[u8]) -> Vec<u8> {
    keypair(seed).sign(data).as_ref().to_vec()
}

/// An added repository at `base` with the key of `seed`.
pub fn repo(name: &str, base: &str, seed: u8) -> Repository {
    Repository {
        name: name.into(),
        base: base.into(),
        key: public(seed),
        enabled: true,
        kind: repos::Kind::Added,
    }
}

/// An index of `programs` (JSON objects) with `serial`.
pub fn index_json(serial: u64, programs: &[String]) -> String {
    format!(
        "{{\"format\": 1, \"serial\": {serial}, \"name\": \"Test\", \"future\": {{\"x\": [1]}}, \"programs\": [{}]}}",
        programs.join(", ")
    )
}

/// A program whose one installer (a zip, `files/<id>.zip`) is `installer`.
pub fn program_json(id: &str, version: &str, installer: &[u8]) -> String {
    format!(
        "{{\"id\": \"{id}\", \"name\": \"{id} app\", \"publisher\": \"Tester\", \"version\": \"{version}\", \
\"description\": \"A test program.\\nSecond line.\", \"homepage\": \"https://example.test/{id}\", \"license\": \"MIT\", \
\"icon\": {{\"url\": \"icons/{id}.png\", \"sha256\": \"{}\"}}, \
\"installers\": [{{\"arch\": \"x64\", \"url\": \"files/{id}.zip\", \"size\": {}, \"sha256\": \"{}\", \"kind\": \"zip\", \"exe\": \"bin/{id}.exe\", \"alias\": \"{id}\", \"unknown\": true}}]}}",
        hash::sha256_hex(b"icon"),
        installer.len(),
        hash::sha256_hex(installer)
    )
}

/// Serves `index` signed by `seed` at `base`, with its installer and icon.
pub fn publish(fetch: &mut FakeFetch, base: &str, seed: u8, index: &str) {
    fetch.files.insert(format!("{base}/{INDEX}"), index.as_bytes().to_vec());
    fetch.files.insert(format!("{base}/{SIG}"), sign(seed, index.as_bytes()));
}

#[test]
fn a_signed_index_is_read() {
    let index = index_json(3, &[program_json("Hello", "1.0", b"zip bytes")]);
    let sig = sign(7, index.as_bytes());
    verify(&public(7), index.as_bytes(), &sig).unwrap();
    let read = parse_index(index.as_bytes(), LAN).unwrap();
    assert_eq!((read.serial, read.name.as_deref()), (3, Some("Test")));
    let m = &read.programs[0].manifest;
    assert_eq!((m.id.as_str(), m.version.as_str(), m.publisher.as_str()), ("Hello", "1.0", "Tester"));
    assert_eq!(m.short_description.as_deref(), Some("A test program."));
    let i = &m.installers[0];
    assert_eq!(i.url, format!("{LAN}/files/Hello.zip"));
    assert_eq!((i.installer_type.as_str(), i.nested_installer_type.as_deref()), ("zip", Some("portable")));
    assert!(i.is_portable());
    assert_eq!(i.nested_files[0].relative_path, "bin/Hello.exe");
    assert_eq!(i.size, Some(9));
    assert_eq!(i.architecture, Some(Arch::X64));
    assert_eq!(read.programs[0].icon.as_ref().unwrap().url, format!("{LAN}/icons/Hello.png"));
}

#[test]
fn signatures_bad_missing_truncated_or_by_another_key_are_refused() {
    let index = index_json(1, &[program_json("Hello", "1.0", b"x")]);
    let sig = sign(7, index.as_bytes());
    assert!(verify(&public(7), index.as_bytes(), &[]).unwrap_err().contains("empty"));
    assert!(verify(&public(7), index.as_bytes(), &sig[..63]).unwrap_err().contains("it has 63"));
    let mut bad = sig.clone();
    bad[10] ^= 1;
    assert!(verify(&public(7), index.as_bytes(), &bad).unwrap_err().contains("not valid"));
    // Another key.
    assert!(verify(&public(8), index.as_bytes(), &sig).unwrap_err().contains("not valid"));
    // One byte of the index changed.
    let changed = index.replace("1.0", "1.1");
    assert!(verify(&public(7), changed.as_bytes(), &sig).is_err());
}

#[test]
fn the_index_is_strict() {
    let good = program_json("Hello", "1.0", b"x");
    let read = |text: &str| parse_index(text.as_bytes(), LAN);
    assert!(read(&index_json(1, &[good.clone(), good.clone()])).unwrap_err().contains("twice"));
    assert!(read("{\"format\": 2, \"serial\": 1, \"programs\": []}").unwrap_err().contains("format 2"));
    assert!(read("{\"format\": 1, \"programs\": []}").unwrap_err().contains("serial"));
    assert!(read("{\"format\": 1, \"serial\": -1, \"programs\": []}").unwrap_err().contains("serial"));
    assert!(read("[1]").unwrap_err().contains("object"));
    assert!(read("{\"format\": 1, \"serial\": 1, \"programs\": [],}").unwrap_err().contains("JSON"));
    let big = vec![b' '; MAX_INDEX + 1];
    assert!(parse_index(&big, LAN).unwrap_err().contains("larger"));
    for (from, to, says) in [
        ("\"kind\": \"zip\"", "\"kind\": \"msix\"", "kind"),
        ("\"arch\": \"x64\"", "\"arch\": \"ia64\"", "arch"),
        ("\"id\": \"Hello\"", "\"id\": \"../x\"", "plain name"),
        ("\"version\": \"1.0\"", "\"version\": \"1 0\"", "plain name"),
        ("files/Hello.zip", "../Hello.zip", "not usable"),
        ("files/Hello.zip", "/abs/Hello.zip", "not usable"),
        ("files/Hello.zip", "ftp://x/Hello.zip", "not usable"),
        ("bin/Hello.exe", "../Hello.exe", "inside the archive"),
        ("\"size\": 1", "\"size\": 0", "size"),
    ] {
        let p = good.replace(from, to);
        assert_ne!(p, good, "{from}");
        let why = read(&index_json(1, &[p])).unwrap_err();
        assert!(why.contains(says), "{from} -> {to}: {why}");
    }
    // A bad hash.
    let p = good.replace(&hash::sha256_hex(b"x"), "abc");
    assert!(read(&index_json(1, &[p])).unwrap_err().contains("sha256"));
    // An exe needs its silent switches; an absolute address is fine.
    let exe = "{\"id\": \"Tool\", \"name\": \"Tool\", \"publisher\": \"P\", \"version\": \"2\", \"installers\": [{\"arch\": \"x86\", \"url\": \"https://cdn.test/tool.exe\", \"size\": 5, \"sha256\": \"0000000000000000000000000000000000000000000000000000000000000000\", \"kind\": \"exe\"}], \"uninstall\": {\"product_code\": \"Tool\"}}";
    assert!(read(&index_json(1, &[exe.into()])).unwrap_err().contains("silent"));
    let exe = exe.replace("\"kind\": \"exe\"", "\"kind\": \"exe\", \"silent\": \"/quiet\"");
    let tool = read(&index_json(1, &[exe])).unwrap();
    let i = &tool.programs[0].manifest.installers[0];
    assert_eq!((i.url.as_str(), i.silent_switch.as_deref(), i.product_code.as_deref()), ("https://cdn.test/tool.exe", Some("/quiet"), Some("Tool")));
}

#[test]
fn an_older_index_is_refused() {
    assert!(check_serial(None, 1).is_ok());
    assert!(check_serial(Some(4), 4).is_ok());
    assert!(check_serial(Some(4), 5).is_ok());
    assert!(check_serial(Some(4), 3).unwrap_err().contains("older (serial 3)"));
    let cache = temp_dir("otw-repo-rollback");
    let mut fetch = FakeFetch::default();
    let r = repo("Dev PC", LAN, 7);
    publish(&mut fetch, LAN, 7, &index_json(5, &[program_json("Hello", "2.0", b"x")]));
    let first = load(&fetch, &r, &cache, 100);
    assert_eq!((first.status.state, first.packages.len()), (RepoState::Ok, 1));
    // The publisher's older index, replayed: refused, nothing offered.
    publish(&mut fetch, LAN, 7, &index_json(4, &[program_json("Hello", "1.0", b"x")]));
    let replayed = load(&fetch, &r, &cache, 200);
    assert_eq!(replayed.status.state, RepoState::Failed);
    assert!(replayed.status.text.contains("older (serial 4)"), "{}", replayed.status.text);
    assert!(replayed.packages.is_empty());
    std::fs::remove_dir_all(cache).unwrap();
}

#[test]
fn a_failing_repository_says_why_and_offers_nothing() {
    let cache = temp_dir("otw-repo-fail");
    let mut fetch = FakeFetch::default();
    let r = repo("Dev PC", LAN, 7);
    // Nothing served.
    let down = load(&fetch, &r, &cache, 1);
    assert_eq!(down.status.state, RepoState::Failed);
    assert!(down.status.text.starts_with("Could not be reached"), "{}", down.status.text);
    // Signed with another key.
    publish(&mut fetch, LAN, 9, &index_json(1, &[program_json("Hello", "1.0", b"x")]));
    let wrong = load(&fetch, &r, &cache, 2);
    assert_eq!((wrong.status.state, wrong.packages.len()), (RepoState::Failed, 0));
    assert!(wrong.status.text.contains("Refused: the signature is not valid"), "{}", wrong.status.text);
    // Signed, but damaged.
    publish(&mut fetch, LAN, 7, "{\"format\": 1, \"serial\": 1}");
    let damaged = load(&fetch, &r, &cache, 3);
    assert!(damaged.status.text.contains("signed but damaged"), "{}", damaged.status.text);
    // Good; then unreachable: the kept copy (checked again) is used.
    publish(&mut fetch, LAN, 7, &index_json(2, &[program_json("Hello", "1.0", b"x")]));
    assert_eq!(load(&fetch, &r, &cache, 4).status.state, RepoState::Ok);
    fetch.files.clear();
    let stale = load(&fetch, &r, &cache, 5);
    assert_eq!((stale.status.state, stale.packages.len()), (RepoState::Stale, 1));
    assert!(stale.status.text.contains("last index (serial 2)"), "{}", stale.status.text);
    // A kept copy someone changed is not used.
    let kept = cache.join("repos").join(r.short_id()).join(INDEX);
    std::fs::write(&kept, index_json(2, &[program_json("Evil", "1.0", b"x")])).unwrap();
    let tampered = load(&fetch, &r, &cache, 6);
    assert_eq!((tampered.status.state, tampered.packages.len()), (RepoState::Failed, 0));
    // Switched off: not asked.
    let off = load(&fetch, &Repository { enabled: false, ..r.clone() }, &cache, 7);
    assert_eq!((off.status.state, off.status.at), (RepoState::Off, None));
    std::fs::remove_dir_all(cache).unwrap();
}

#[test]
fn packages_are_labelled_with_their_repository() {
    let index = index_json(1, &[program_json("Hello", "1.0", b"x")]);
    let read = parse_index(index.as_bytes(), LAN).unwrap();
    let r = repo("Dev PC", LAN, 7);
    let p = &read.packages(&r)[0];
    assert_eq!(p.repo_name(), "Dev PC");
    assert_eq!(p.repo_id(), Some(LAN));
    assert_eq!(p.key(), format!("Hello@{LAN}"));
    assert_eq!(p.latest_version, "1.0");
    assert_eq!(p.commands, ["Hello"]);
    assert_eq!(p.manifest.as_ref().unwrap().name, "Hello app");
    assert_eq!(p.publisher_hint(), "Tester");
}

#[test]
fn a_repository_describes_itself_and_icons_are_checked() {
    let key = repos::key_hex(&public(7));
    let info = format!("{{\"name\": \"Dev PC\", \"key\": \"{key}\"}}");
    let mut fetch = FakeFetch::default();
    fetch.files.insert(format!("{LAN}/{INFO}"), info.into_bytes());
    assert_eq!(get_info(&fetch, &format!("{LAN}/")).unwrap(), Info { name: "Dev PC".into(), key: public(7) });
    assert!(parse_info(b"{\"name\": \"x\"}").unwrap_err().contains("no \"key\""));
    assert!(parse_info(b"<html>").unwrap_err().contains("not JSON"));
    assert!(get_info(&fetch, "http://other.test").is_err());
    let icon = Icon { url: format!("{LAN}/icons/a.png"), sha256: hash::sha256_hex(b"icon") };
    fetch.files.insert(icon.url.clone(), b"icon".to_vec());
    assert_eq!(fetch_icon(&fetch, &icon).unwrap(), b"icon");
    fetch.files.insert(icon.url.clone(), b"other".to_vec());
    assert!(matches!(fetch_icon(&fetch, &icon), Err(Error::HashMismatch { .. })));
}

#[test]
fn addresses_are_made_whole() {
    assert_eq!(resolve_url("http://a:1/r/", "x/y.zip").unwrap(), "http://a:1/r/x/y.zip");
    assert_eq!(resolve_url("http://a", "https://b.test/y.zip").unwrap(), "https://b.test/y.zip");
    for bad in ["", "a b", "a\\b", "/x", "../x", "x/../y", "x//y", "./x", "file://x", "https://"] {
        assert!(resolve_url("http://a", bad).is_err(), "{bad:?}");
    }
}

/// The index scripts/catalogue.py builds (its self-test's made-up
/// programs; the self-test checks this file is what `build` writes).
pub const CATALOGUE_INDEX: &str = include_str!("../testdata/otw-catalogue/index.json");

#[test]
fn otw_s_catalogue_as_catalogue_py_builds_it_is_listed_and_resolved() {
    use crate::manifest::{CheckStatus, OtwCheck};
    const BASE: &str = "https://bkielbasa.github.io/otw/apps";
    let cache = temp_dir("otw-catalogue");
    let mut src = crate::source::tests::fake_source(&cache);
    publish(&mut src.fetch, BASE, 4, CATALOGUE_INDEX);
    // The built-in entry, as a build given the address and key has it.
    let otw = Repository::otw_at(Some(BASE), Some(&repos::key_hex(&public(4))), true);
    let loaded = load(&src.fetch, &otw, &cache, 1);
    assert_eq!(loaded.status.state, RepoState::Ok, "{}", loaded.status.text);
    assert_eq!(loaded.status.text, "3 programs (index serial 7)");
    let ids: Vec<&str> = loaded.packages.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["Example.Setup", "Example.Tool", "Example.Viewer"]);
    assert!(loaded.packages.iter().all(|p| p.repo_name() == repos::OTW_NAME && p.repo_id() == Some(repos::OTW)));
    let check = |id: &str| loaded.packages.iter().find(|p| p.id == id).unwrap().manifest.as_ref().unwrap().otw_check.clone();
    assert_eq!(check("Example.Tool"), Some(OtwCheck { status: CheckStatus::Works, checked_on: Some("0.5".into()), notes: None }));
    assert_eq!(
        check("Example.Viewer"),
        Some(OtwCheck {
            status: CheckStatus::WorksWithNotes,
            checked_on: Some("0.5".into()),
            notes: Some("Its settings window is slow to open.".into())
        })
    );
    assert_eq!(check("Example.Setup").unwrap().status, CheckStatus::Untested);

    // Resolved as the details page and `app-center show` resolve it: the
    // installer for this computer, with the switches the catalogue gives.
    let prefs = crate::select::Preferences { arch: Arch::X64, ..Default::default() };
    let tool = loaded.packages.iter().find(|p| p.id == "Example.Tool").unwrap();
    let d = crate::details::fetch(&src, tool, None, &prefs).unwrap();
    assert_eq!(d.manifest.version, "1.10");
    let i = d.installer().unwrap();
    assert_eq!((i.architecture.clone(), i.installer_type.as_str()), (Some(Arch::X64), "nullsoft"));
    assert_eq!(i.url, "https://example.test/dl/tool-1.10-x64.exe");
    assert_eq!((i.silent_switch.as_deref(), i.scope.as_deref(), i.product_code.as_deref()), (Some("/S"), Some("machine"), Some("Example Tool")));
    assert_eq!(i.size, Some(182));
    // A 32-bit computer gets the 32-bit one.
    let x86 = crate::select::Preferences { arch: Arch::X86, ..Default::default() };
    let d = crate::details::fetch(&src, tool, None, &x86).unwrap();
    assert!(d.installer().unwrap().url.ends_with("tool-1.10-x86.exe"));
    let viewer = loaded.packages.iter().find(|p| p.id == "Example.Viewer").unwrap();
    let d = crate::details::fetch(&src, viewer, None, &prefs).unwrap();
    let i = d.installer().unwrap();
    assert!(i.is_portable());
    assert_eq!((i.nested_files[0].relative_path.as_str(), i.commands.as_slice()), ("viewer-2.0/viewer.exe", &["viewer".to_string()][..]));
    let setup = loaded.packages.iter().find(|p| p.id == "Example.Setup").unwrap();
    let d = crate::details::fetch(&src, setup, None, &prefs).unwrap();
    assert_eq!(d.installer().unwrap().silent_switch.as_deref(), Some("/quiet /norestart"));
    std::fs::remove_dir_all(cache).unwrap();
}

#[test]
fn a_program_s_otw_check_is_read_and_a_later_status_is_passed_over() {
    use crate::manifest::{CheckStatus, OtwCheck};
    let with = |otw: &str| {
        let p = program_json("Hello", "1.0", b"x");
        let p = format!("{}, \"otw\": {otw}}}", &p[..p.len() - 1]);
        parse_index(index_json(1, &[p]).as_bytes(), LAN).map(|i| i.programs[0].manifest.otw_check.clone())
    };
    assert_eq!(
        with("{\"status\": \"works-with-notes\", \"checked_on\": \"0.6.1\", \"notes\": \"Slow to start.\\nFine after.\", \"later\": 1}").unwrap(),
        Some(OtwCheck { status: CheckStatus::WorksWithNotes, checked_on: Some("0.6.1".into()), notes: Some("Slow to start.\nFine after.".into()) })
    );
    assert_eq!(with("{\"status\": \"untested\"}").unwrap().unwrap().status, CheckStatus::Untested);
    assert_eq!(with("null").unwrap(), None);
    // A status of a later catalogue: the index is read, the check is not shown.
    assert_eq!(with("{\"status\": \"works-on-arm\"}").unwrap(), None);
    // Damaged: the whole index is refused, as for any field.
    assert!(with("\"works\"").unwrap_err().contains("\"otw\" is not an object"));
    assert!(with("{}").unwrap_err().contains("no \"status\""));
    assert!(with("{\"status\": 1}").unwrap_err().contains("not text"));
    let long = "x".repeat(MAX_NOTES + 1);
    assert!(with(&format!("{{\"status\": \"works\", \"notes\": \"{long}\"}}")).unwrap_err().contains("longer than"));
    // Without one (an added repository's index): none.
    let plain = parse_index(index_json(1, &[program_json("Hello", "1.0", b"x")]).as_bytes(), LAN).unwrap();
    assert_eq!(plain.programs[0].manifest.otw_check, None);
}
