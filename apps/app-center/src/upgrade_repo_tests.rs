use super::tests::{app, FakeSystem};
use super::*;
use crate::otw_repo::parse_index;
use crate::otw_repo::tests::{repo, LAN};
use crate::source::tests::{fake_source, temp_dir};

const B: &str = "https://apps.example.test/b";

/// Tool in repository `base` at `version`, an NSIS exe whose signed hash
/// is `signed`'s.
fn tool(base: &str, name: &str, seed: u8, version: &str, signed: &[u8]) -> Package {
    let program = format!(
        "{{\"id\": \"Test.Tool\", \"name\": \"Test Tool\", \"publisher\": \"Tester\", \"version\": \"{version}\", \
\"installers\": [{{\"arch\": \"x64\", \"url\": \"files/tool.exe\", \"size\": {}, \"sha256\": \"{}\", \"kind\": \"nullsoft\", \"scope\": \"user\"}}], \
\"uninstall\": {{\"product_code\": \"Test Tool\", \"display_name\": \"Test Tool\", \"publisher\": \"Tester\"}}}}",
        signed.len(),
        crate::hash::sha256_hex(signed)
    );
    let index = crate::otw_repo::tests::index_json(1, &[program]);
    parse_index(index.as_bytes(), base).unwrap().packages(&repo(name, base, seed)).remove(0)
}

fn installed_tool(version: &str) -> InstalledApp {
    InstalledApp {
        scope: Scope::User,
        ..app("Test Tool", "Test Tool", "Tester", version)
    }
}

#[test]
fn updates_come_from_the_repository_a_program_was_installed_from() {
    let index = Index {
        packages: vec![tool(LAN, "Dev PC", 1, "2.0", b"x"), tool(B, "Mac", 2, "5.0", b"x")],
    };
    let apps = [installed_tool("1.0")];
    let mut state = State::default();
    state.record_from("Test.Tool", "1.0", "Test Tool", Some(LAN));
    let ups = available_updates(&index, &apps, &state);
    assert_eq!(ups.len(), 1);
    assert_eq!((ups[0].available.as_str(), ups[0].matched_by.clone()), ("2.0", MatchedBy::Recorded));
    // The state keeps where it came from.
    let back = State::parse(&state.to_text());
    assert_eq!(back.records[0].repo, LAN);
    assert!(state.to_text().contains(&format!("installed\tTest.Tool\t1.0\tTest Tool\t{LAN}\n")));
    // Its repository switched off (not in the index): no update from the
    // other one.
    let only_b = Index {
        packages: vec![tool(B, "Mac", 2, "5.0", b"x")],
    };
    assert!(available_updates(&only_b, &apps, &state).is_empty());
    // Not recorded: an added repository's program does not claim it by
    // its name or product code.
    assert!(available_updates(&index, &apps, &State::default()).is_empty());
    // Records of the community catalogue read as before (four fields).
    let old = State::parse("installed\tA.B\t1.0\tAB\n");
    assert_eq!(old.records[0].repo, "");
    assert_eq!(old.to_text().lines().nth(1), Some("installed\tA.B\t1.0\tAB"));
}

#[test]
fn an_installer_that_is_not_the_signed_one_is_not_run() {
    let dir = temp_dir("repo-install-tampered");
    let mut src = fake_source(&dir.join("cache"));
    let package = tool(LAN, "Dev PC", 1, "2.0", b"MZ the signed installer");
    src.fetch.files.insert(format!("{LAN}/files/tool.exe"), b"MZ something else, same size!!".to_vec());
    let mut system = FakeSystem {
        apps: Vec::new(),
        ran: Vec::new(),
        code: 0,
        becomes: None,
    };
    let mut state = State::default();
    let result = install(&src, &mut system, &mut state, &package, None, None, &Preferences::default(), &dir.join("dl"), &mut |_| {});
    assert!(matches!(result, Err(Error::HashMismatch { .. }) | Err(Error::Untrusted(_))), "{result:?}");
    assert!(system.ran.is_empty(), "nothing ran");
    assert!(state.records.is_empty());
    // The signed one is run, and recorded with its repository.
    src.fetch.files.insert(format!("{LAN}/files/tool.exe"), b"MZ the signed installer".to_vec());
    system.becomes = Some(installed_tool("2.0"));
    let done = install(&src, &mut system, &mut state, &package, None, None, &Preferences::default(), &dir.join("dl"), &mut |_| {}).unwrap();
    assert_eq!(system.ran.len(), 1);
    assert!(system.ran[0].args.contains("/S"), "{:?}", system.ran[0]);
    assert_eq!(done.repo.as_deref(), Some(LAN));
    assert_eq!(state.records[0].repo, LAN);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_elevated_helper_is_told_which_repository() {
    let package = tool(LAN, "Dev PC", 1, "2.0", b"x");
    let planned = Planned {
        id: "Test.Tool".into(),
        name: "Test Tool".into(),
        publisher: "Tester".into(),
        repo: package.repo_id().map(String::from),
        version: "2.0".into(),
        installer: package.manifest.as_ref().unwrap().installers[0].clone(),
    };
    let launch = Launch::for_installer(&planned.installer, Path::new("setup.exe"), false).unwrap();
    let e = Elevated::new(&planned, None, launch);
    assert_eq!(e.entry.id, format!("Test.Tool@{}", crate::repos::short_id(LAN)));
    // A plain name: the plan takes it.
    let text = crate::batch::write_plan(std::slice::from_ref(&e.entry)).unwrap();
    assert_eq!(crate::batch::parse_plan(&text).unwrap(), [e.entry]);
}
