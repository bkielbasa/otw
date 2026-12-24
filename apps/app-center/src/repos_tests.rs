use super::*;

const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const LAN: &str = "http://192.168.1.3:8766";

fn key() -> [u8; 32] {
    parse_key(KEY).unwrap()
}

#[test]
fn the_list_round_trips_and_starts_with_the_catalogues() {
    let mut repos = Repositories::new();
    // OTW's catalogue on, the community's off (#1804).
    assert_eq!((repos.list[0].kind, repos.list[0].enabled, repos.list[0].id()), (Kind::Otw, true, OTW));
    assert_eq!((repos.list[1].kind, repos.list[1].enabled, repos.list[1].id()), (Kind::Community, false, COMMUNITY));
    assert!(repos.list.iter().all(Repository::builtin));
    repos.apply(&Change::Add { name: "Dev PC".into(), base: format!("{LAN}/"), key: key() }).unwrap();
    repos.apply(&Change::Add { name: "Mac".into(), base: "https://mac.local/apps".into(), key: key() }).unwrap();
    repos.apply(&Change::Switch(OTW.into(), false)).unwrap();
    repos.apply(&Change::Switch(COMMUNITY.into(), true)).unwrap();
    repos.apply(&Change::Switch("https://mac.local/apps/".into(), false)).unwrap();
    let text = repos.text();
    assert!(text.contains(&format!("\notw=off\ncommunity=on\nrepo=on {KEY} {LAN} Dev PC\nrepo=off {KEY} https://mac.local/apps Mac\n")), "{text}");
    let back = Repositories::parse(text.as_bytes()).unwrap();
    assert_eq!(back, repos);
    assert_eq!(back.list[2].base, LAN, "no '/' at the end");
    assert_eq!(back.find_named("dev pc"), Some(2));
    assert_eq!(back.find_short(&back.list[3].short_id()), Some(3));
    assert_eq!(back.list[2].short_id().len(), 16);
    assert_eq!(Repositories::parse(b"# x\n\n  otw=on\r\ncommunity=off\n").unwrap(), Repositories::new());
}

#[test]
fn a_damaged_list_is_the_built_in_ones_as_they_start() {
    for bad in [
        &b"otw=maybe\n"[..],
        b"builtin=on\n",
        b"repo=on 0011 http://a/b X\n",
        b"repo=on 00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff ftp://a/b X\n",
        b"repo=on 00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff http://a/b\n",
        b"repo=maybe 00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff http://a/b X\n",
        b"something else\n",
        b"\xff\xfe",
    ] {
        assert!(Repositories::parse(bad).is_err(), "{bad:?}");
        let (list, why) = Repositories::load(Some(bad));
        assert_eq!(list, Repositories::new());
        assert!(why.unwrap().contains("only OTW's catalogue"));
    }
    let (list, why) = Repositories::load(Some(b"otw=off\ncommunity=on\nrepo=on zz http://a X\n"));
    assert!(list.list[0].enabled && !list.list[1].enabled && why.is_some());
    assert_eq!(Repositories::load(None), (Repositories::new(), None));
    let twice = format!("repo=on {KEY} {LAN} A\nrepo=off {KEY} {LAN}/ B\n");
    assert!(Repositories::parse(twice.as_bytes()).is_err());
}

#[test]
fn the_built_in_ones_cannot_be_removed_others_can() {
    let mut repos = Repositories::new();
    assert!(repos.apply(&Change::Remove(OTW.into())).unwrap_err().contains("cannot be removed"));
    assert!(repos.apply(&Change::Remove(COMMUNITY.into())).unwrap_err().contains("cannot be removed"));
    repos.apply(&Change::Add { name: "Dev PC".into(), base: LAN.into(), key: key() }).unwrap();
    assert!(repos.apply(&Change::Add { name: "Again".into(), base: LAN.into(), key: key() }).unwrap_err().contains("already"));
    repos.apply(&Change::Remove(LAN.into())).unwrap();
    assert_eq!(repos, Repositories::new());
    assert!(repos.apply(&Change::Remove(LAN.into())).is_err());
    assert!(repos.apply(&Change::Switch(LAN.into(), true)).is_err());
}

#[test]
fn what_may_be_typed() {
    assert_eq!(parse_base(" http://192.168.1.3:8766/ ").unwrap(), LAN);
    for bad in ["192.168.1.3:8766", "ftp://x/y", "http://", "http:///x", "http://a b", "http://a\"b", &format!("http://{}", "a".repeat(MAX_BASE))] {
        assert!(parse_base(bad).is_err(), "{bad:?}");
    }
    // The address as the form starts it says what is missing.
    assert_eq!(parse_base("http://").unwrap_err(), "The address has no computer name.");
    assert_eq!(parse_base("https://apps.test/b//").unwrap(), "https://apps.test/b");
    assert_eq!(parse_name("  Dev PC ").unwrap(), "Dev PC");
    assert!(parse_name("").is_err() && parse_name("a\nb").is_err() && parse_name("a\"b").is_err());
    assert!(parse_name(&"x".repeat(MAX_NAME + 1)).is_err());
    assert_eq!(parse_key(&KEY.to_ascii_uppercase()).unwrap(), key());
    assert_eq!(parse_key("0011 2233 4455 6677 8899 aabb ccdd eeff 0011 2233 4455 6677 8899 aabb ccdd eeff").unwrap(), key());
    assert!(parse_key(&KEY[..62]).unwrap_err().contains("has 62"));
    assert!(parse_key(&format!("{}zz", &KEY[..62])).is_err());
    assert!(parse_key(&format!("{}+f", &KEY[..62])).is_err());
    assert!(parse_key(&format!("{}é", &KEY[..63])).is_err());
}

#[test]
fn a_fingerprint_is_the_key_s_sha256_in_fours() {
    let f = fingerprint(&key());
    assert_eq!(f.split(' ').count(), 16);
    assert!(f.split(' ').all(|g| g.len() == 4));
    assert_eq!(f.replace(' ', ""), crate::hash::sha256_hex(&key()));
}

#[test]
fn changes_go_through_the_helper_s_arguments_checked_again() {
    let list = Repositories::new();
    for change in [
        Change::Add { name: "Dev PC".into(), base: LAN.into(), key: key() },
        Change::Remove(LAN.into()),
        Change::Switch(OTW.into(), false),
        Change::Switch(COMMUNITY.into(), true),
        Change::Switch(LAN.into(), true),
    ] {
        assert_eq!(Change::from_args(&change.to_args()).unwrap(), change);
    }
    let add = Change::Add { name: "Dev PC".into(), base: LAN.into(), key: key() };
    let said = add.describe(&list);
    assert!(said.contains("\"Dev PC\"") && said.contains(LAN) && said.contains(&fingerprint(&key())), "{said}");
    let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(Change::from_args(&s(&["add", "00", LAN, "X"])).is_err());
    assert!(Change::from_args(&s(&["add", KEY, "file://x", "X"])).is_err());
    assert!(Change::from_args(&s(&["remove", "C:\\x"])).is_err());
    assert!(Change::from_args(&s(&["drop", LAN])).is_err());
}

#[test]
fn the_file_is_changed_whole() {
    let dir = std::env::temp_dir().join(format!("app-center-test-repos-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("app-repositories.txt");
    let list = change_file(&path, &Change::Add { name: "Dev PC".into(), base: LAN.into(), key: key() }).unwrap();
    assert_eq!(load_file(&path).0, list);
    assert!(change_file(&path, &Change::Remove(COMMUNITY.into())).is_err());
    change_file(&path, &Change::Switch(LAN.into(), false)).unwrap();
    assert!(!load_file(&path).0.list[2].enabled);
    // A damaged file is not written over.
    std::fs::write(&path, "garbage\n").unwrap();
    assert!(change_file(&path, &Change::Switch(LAN.into(), true)).unwrap_err().contains("could not be read"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "garbage\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn otw_s_catalogue_is_published_at_its_address_with_its_key() {
    // Published (#1804), and this build was not pointed at a test
    // catalogue: the owner's address and a key that parses. (The tests
    // are run without OTW_CATALOGUE_URL and OTW_CATALOGUE_KEY; a build
    // given them is the next test's.)
    if option_env!("OTW_CATALOGUE_URL").is_none_or(str::is_empty) {
        assert_eq!(OTW_CATALOGUE_URL, Some("https://bkielbasa.github.io/otw/apps"));
        assert!(OTW_CATALOGUE_KEY.is_some_and(|k| parse_key(k).is_ok()));
        let otw = Repository::otw(true);
        assert!(otw.published() && otw.enabled);
        assert_eq!(otw.base, "https://bkielbasa.github.io/otw/apps");
    }
    assert!(Repository::community(false).published());
    // Neither set: not published, and nothing is fetched.
    let unset = Repository::otw_at(None, None, true);
    assert!(!unset.published() && unset.enabled && unset.base.is_empty());
    // Set: published, at that address.
    let set = Repository::otw_at(Some("https://apps.example.test/otw/"), Some(KEY), true);
    assert!(set.published());
    assert_eq!((set.base.as_str(), set.key, set.id()), ("https://apps.example.test/otw", key(), OTW));
    // An address without a key (or a bad key) is not published.
    assert!(!Repository::otw_at(Some("https://a.test"), None, true).published());
    assert!(!Repository::otw_at(Some("https://a.test"), Some("00"), true).published());
}

#[test]
fn a_build_given_a_test_catalogue_reads_it_else_the_published_one() {
    const PUB: Option<&str> = Some("https://bkielbasa.github.io/otw/apps");
    // Given at build time: that one, over the published one or none.
    assert_eq!(built_or(Some("http://127.0.0.1:8766"), PUB), Some("http://127.0.0.1:8766"));
    assert_eq!(built_or(Some("http://127.0.0.1:8766"), None), Some("http://127.0.0.1:8766"));
    // Not given, or given empty (`OTW_CATALOGUE_URL= cargo build`): the
    // published one, which may be none yet.
    assert_eq!(built_or(None, PUB), PUB);
    assert_eq!(built_or(Some(""), PUB), PUB);
    assert_eq!(built_or(None, None), None);
    assert_eq!(built_or(Some(""), None), None);
    // A dev build's pair makes OTW's catalogue published at that address.
    let dev = Repository::otw_at(built_or(Some("http://127.0.0.1:8766/"), None), built_or(Some(KEY), None), true);
    assert!(dev.published());
    assert_eq!((dev.base.as_str(), dev.key, dev.name.as_str()), ("http://127.0.0.1:8766", key(), OTW_NAME));
    // Whatever this build was given is what the built-in entry uses.
    let built = Repository::otw(true);
    assert_eq!(built.published(), OTW_CATALOGUE_URL.is_some() && OTW_CATALOGUE_KEY.is_some_and(|k| parse_key(k).is_ok()));
}

#[test]
fn the_committed_catalogue_is_what_the_app_center_accepts() {
    // The three files the owner signed and published (#1804): the
    // index is read by the App Center's own reader, and its signature
    // is checked with the key this build trusts.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blog/apps");
    let index = std::fs::read(dir.join("index.json")).unwrap();
    let sig = std::fs::read(dir.join("index.sig")).unwrap();
    let key = parse_key(PUBLISHED_KEY.unwrap()).unwrap();
    crate::otw_repo::verify(&key, &index, &sig).unwrap();
    let parsed = crate::otw_repo::parse_index(&index, "https://bkielbasa.github.io/otw/apps").unwrap();
    assert_eq!((parsed.serial, parsed.programs.len()), (1_798_075_604, 5));
    // Changed by a byte, it is refused.
    let mut bad = index.clone();
    bad[0] ^= 1;
    assert!(crate::otw_repo::verify(&key, &bad, &sig).is_err());
}
