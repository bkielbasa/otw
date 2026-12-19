#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::crt::TestDir;
use crate::win32::security::sid::Sid;

const MEASURED: &str = include_str!("testdata/cred1053-windows.txt");

fn user(name: &str, rid: u32) -> Token {
    Token::user(name, Sid::new(5, &[21, 11, 22, 33, rid]), false, &format!("C:\\Users\\{name}"), false)
}

fn repeat(c: char, n: usize) -> String {
    core::iter::repeat_n(c, n).collect()
}

/// The probe's CREDENTIAL before each bad input.
fn base(target: &str) -> Credential {
    Credential {
        kind: TYPE_GENERIC,
        target: target.into(),
        persist: PERSIST_LOCAL_MACHINE,
        user: Some("cred1053user".into()),
        blob: b"pw".to_vec(),
        ..Credential::default()
    }
}

fn domain(target: &str) -> Credential {
    Credential { kind: TYPE_DOMAIN_PASSWORD, user: Some("D\\u".into()), blob: b"p\0w\0".to_vec(), ..base(target) }
}

fn attribute(keyword: &str, value: &[u8]) -> Attribute {
    Attribute { keyword: keyword.into(), flags: 0, value: value.to_vec() }
}

/// The probe's dotted names: a dot every 50th character, an `x` last.
fn dotted(n: usize) -> String {
    let mut name: String = (0..n).map(|i| if i % 50 == 49 { '.' } else { 'd' }).collect();
    name.pop();
    name.push('x');
    name
}

/// The CREDENTIAL and CredWrite flags of a measured case of
/// `cred1053.c` (None: a NULL pointer, checked where it is read).
fn case(label: &str) -> Option<(Credential, u32)> {
    let number = |prefix: &str| label.strip_prefix(prefix).and_then(|n| n.parse::<usize>().ok());
    let mut c = base("cred1053/T");
    let mut flags = 0;
    if let Some(n) = number("comment ") {
        c.comment = Some(repeat('c', n));
    } else if let Some(n) = number("alias ") {
        c.alias = Some(repeat('a', n));
    } else if let Some(n) = number("user ") {
        c.user = Some(repeat('u', n));
    } else if let Some(n) = number("target ") {
        c.target = format!("cred1053/{}", repeat('t', n - 9));
    } else if let Some(n) = number("attributes ") {
        c.attributes = (0..n).map(|i| attribute(&format!("cred1053:{i}"), b"v")).collect();
    } else if let Some(n) = number("attribute value ") {
        c.attributes = vec![attribute("cred1053:k", &vec![b'x'; n])];
    } else if let Some(n) = number("attribute keyword ") {
        c.attributes = vec![attribute(&repeat('k', n), b"v")];
    } else if let Some(n) = number("persist ") {
        c.persist = n as u32;
    } else if let Some(n) = number("domain dotted ") {
        c = domain(&dotted(n));
    } else if let Some(rest) = label.strip_prefix("domain '") {
        let (name, length) = rest.split_once("' (")?;
        let length: usize = length.trim_end_matches(')').parse().ok()?;
        let name = match (name, length) {
            ("long", 306) => format!("{}x", format!("{}.", repeat('d', 60)).repeat(5)),
            ("long", n) => repeat('h', n),
            (name, _) => name.to_string(),
        };
        assert_eq!(name.chars().count(), length, "{label}");
        c = domain(&name);
    } else {
        match label {
            "empty target" => c.target.clear(),
            "type 0" => c.kind = 0,
            "type 99" => c.kind = 99,
            "type domain certificate" => c.kind = TYPE_DOMAIN_CERTIFICATE,
            "type visible password" => c.kind = TYPE_DOMAIN_VISIBLE_PASSWORD,
            "type generic certificate" => c.kind = TYPE_GENERIC_CERTIFICATE,
            "type domain extended" => c.kind = TYPE_DOMAIN_EXTENDED,
            "write flags 2" => flags = 2,
            "write flags 0x100" => flags = 0x100,
            "cred flags PROMPT_NOW" => c.flags = FLAGS_PROMPT_NOW,
            "cred flags USERNAME_TARGET (generic)" => c.flags = FLAGS_USERNAME_TARGET,
            "cred flags 0x1000" => c.flags = 0x1000,
            "cred flags PASSWORD_FOR_CERT" => c.flags = FLAGS_PASSWORD_FOR_CERT,
            "blob max" => c.blob = vec![b'x'; MAX_CREDENTIAL_BLOB_SIZE],
            "blob max+1" => c.blob = vec![b'x'; MAX_CREDENTIAL_BLOB_SIZE + 1],
            "attribute keyword empty" => c.attributes = vec![attribute("", b"v")],
            "attribute flags 1" => c.attributes = vec![Attribute { flags: 1, ..attribute("cred1053:k", b"v") }],
            "blob size 0 pointer set" => c.blob.clear(),
            "generic with space and star" => c.target = "cred1053 generic with space*and star?".into(),
            // The domain cases, each from the one before it in the probe.
            "domain no user" => c = Credential { user: None, blob: b"pw".to_vec(), ..domain("cred1053host2") },
            "domain empty user" => c = Credential { user: Some(String::new()), blob: b"pw".to_vec(), ..domain("cred1053host2") },
            "domain user without domain" => c = Credential { user: Some("someone".into()), blob: b"pw".to_vec(), ..domain("cred1053host2") },
            "domain upn user" => c = Credential { user: Some("someone@cred1053.example".into()), blob: b"pw".to_vec(), ..domain("cred1053host2") },
            "domain odd blob" => c = Credential { blob: b"abc".to_vec(), ..domain("cred1053host2") },
            "domain empty blob" => c = Credential { blob: Vec::new(), ..domain("cred1053host2") },
            "domain session" => c = Credential { persist: PERSIST_SESSION, ..domain("cred1053host2") },
            "domain enterprise" => c = Credential { persist: PERSIST_ENTERPRISE, ..domain("cred1053host2") },
            "domain wildcard" => c = domain("cred1053*.example"),
            "domain star" => c = domain("*"),
            "domain target 337" => c = domain(&repeat('h', 337)),
            "domain target 338" => c = domain(&repeat('h', 338)),
            "domain USERNAME_TARGET" => c = Credential { flags: FLAGS_USERNAME_TARGET, ..domain("cred1053host2") },
            "domain space" => c = domain("cred1053 host"),
            // A blob with CRED_PRESERVE_CREDENTIAL_BLOB.
            "preserve on a new entry" => flags = PRESERVE_CREDENTIAL_BLOB,
            _ => return None,
        }
    }
    Some((c, flags))
}

/// #1053: every bad input `cred1053.c` tried has Windows' answer: the
/// types, persistences and flags taken, each limit (a string as long as
/// its limit is RPC_S_INVALID_BOUND, a secret, a value, the attributes
/// past theirs RPC_X_BAD_STUB_DATA), a domain password's user name,
/// secret and target name.
#[test]
fn each_write_windows_was_given_is_answered_as_windows_answered() {
    let mut replayed = 0;
    let mut pointers = Vec::new();
    let writes = MEASURED.split("== writes\n").nth(1).unwrap().split("== reads").next().unwrap();
    for line in writes.lines() {
        let (label, answer) = line.strip_prefix("write ").unwrap().rsplit_once(": ").unwrap();
        let windows = match answer {
            "1 err 0" => Ok(()),
            _ => Err(answer.strip_prefix("0 err ").unwrap().parse::<u32>().unwrap()),
        };
        match case(label) {
            Some((credential, flags)) => {
                assert_eq!(validate(&credential, flags), windows, "{label}");
                replayed += 1;
            }
            None => pointers.push(label),
        }
    }
    assert_eq!(replayed, 96, "not replayed here: {pointers:?}");
    // The NULL pointers: the API's tests (`nt6::credman`).
    assert_eq!(pointers, ["NULL credential", "NULL target", "attributes 1 NULL", "attribute keyword NULL", "attribute value NULL size 1", "blob NULL size 2"]);
}

#[test]
fn domain_target_names_are_host_names_or_stars() {
    for name in ["cred1053host", "*", "*.cred1053.example", "Domain:target=cred1053h", "cred1053host:8080", "cred1053\\host", "cred1053.example."] {
        assert!(domain_target_ok(name), "{name}");
    }
    for name in ["cred1053/Full", "cred1053.*", "CRED1053DOM\\*", "Domain:target=cred1053/h", "cred1053=host", "", "*."] {
        assert!(!domain_target_ok(name), "{name}");
    }
}

/// CredGetSessionTypes: none for type 0, ENTERPRISE up to
/// CRED_TYPE_MAXIMUM, none past it (measured).
#[test]
fn session_types_are_enterprise_for_each_type() {
    assert!(MEASURED.contains("CredGetSessionTypes(7) 1 err 0: 0 3 3 3 3 3 3 "));
    assert_eq!(session_types(7), [0, 3, 3, 3, 3, 3, 3]);
    assert_eq!(session_types(3), [0, 3, 3]);
    assert_eq!(session_types(12)[7], 0);
    assert!(session_types(0).is_empty());
}

/// What a program wrote comes back as written (the name's case its last
/// write's, an empty string as none), found without case and not by its
/// alias; a write over it replaces all of it and moves it to its new
/// persistence; a domain password's secret is not given back.
#[test]
fn an_entry_reads_back_as_written_and_a_write_replaces_it() {
    let _drive = TestDir::drive("credman-read");
    let alice = user("alice", 1001);
    let full = Credential {
        comment: Some("a comment".into()),
        alias: Some("cred1053alias".into()),
        attributes: vec![attribute("cred1053:first", b"abc"), attribute("cred1053:second", b"")],
        blob: "secret".encode_utf16().flat_map(u16::to_le_bytes).collect(),
        ..base("cred1053/Full")
    };
    write(&alice, full.clone(), 0).unwrap();
    let read_back = read(&alice, "CRED1053/FULL", TYPE_GENERIC).unwrap();
    assert!(read_back.last_written > 0);
    assert_eq!(read_back, Credential { last_written: read_back.last_written, ..full.clone() });
    assert_eq!(read(&alice, "cred1053alias", TYPE_GENERIC), Err(ERROR_NOT_FOUND));
    assert_eq!(read(&alice, "cred1053/Full", TYPE_DOMAIN_PASSWORD), Err(ERROR_INVALID_PARAMETER));
    assert_eq!(read(&alice, "cred1053/Full", TYPE_DOMAIN_VISIBLE_PASSWORD), Err(ERROR_NOT_FOUND));
    for kind in [0, 99] {
        assert_eq!(read(&alice, "cred1053/Full", kind), Err(ERROR_INVALID_PARAMETER));
    }
    assert_eq!(read(&alice, "", TYPE_GENERIC), Err(ERROR_INVALID_PARAMETER));
    assert_eq!(read(&alice, "cred1053/None", TYPE_GENERIC), Err(ERROR_NOT_FOUND));

    let over = Credential { persist: PERSIST_ENTERPRISE, comment: Some(String::new()), ..base("CRED1053/full") };
    write(&alice, over, 0).unwrap();
    let now = read(&alice, "cred1053/full", TYPE_GENERIC).unwrap();
    assert_eq!((now.target.as_str(), now.persist, now.comment.clone(), now.alias.clone()), ("CRED1053/full", PERSIST_ENTERPRISE, None, None));
    assert!(now.attributes.is_empty());
    assert_eq!(enumerate(&alice, None, 0).unwrap().len(), 1);

    // CRED_PRESERVE_CREDENTIAL_BLOB: the secret kept, the rest new; a
    // secret given with it, or no entry to keep it from, fails.
    let keep = Credential { user: Some("changed".into()), blob: Vec::new(), ..base("cred1053/Full") };
    write(&alice, keep.clone(), PRESERVE_CREDENTIAL_BLOB).unwrap();
    let kept = read(&alice, "cred1053/Full", TYPE_GENERIC).unwrap();
    assert_eq!((kept.user.as_deref(), kept.blob.as_slice(), kept.persist), (Some("changed"), &b"pw"[..], PERSIST_LOCAL_MACHINE));
    assert!(MEASURED.contains("preserve, blob given 0 err 87") && MEASURED.contains("preserve on new, no blob 0 err 1168"));
    assert_eq!(write(&alice, base("cred1053/Full"), PRESERVE_CREDENTIAL_BLOB), Err(ERROR_INVALID_PARAMETER));
    assert_eq!(write(&alice, Credential { target: "cred1053/PNew".into(), ..keep }, PRESERVE_CREDENTIAL_BLOB), Err(ERROR_NOT_FOUND));

    // A domain password is kept, its secret not read back.
    write(&alice, Credential { comment: Some("SspiPfc".into()), user: Some("CRED1053DOM\\someone".into()), ..domain("cred1053host") }, 0).unwrap();
    let entry = as_read(read(&alice, "cred1053host", TYPE_DOMAIN_PASSWORD).unwrap());
    assert!(entry.blob.is_empty());
    assert_eq!(entry.comment.as_deref(), Some("SspiPfc"));
    assert_eq!(read(&alice, "cred1053host", TYPE_GENERIC), Err(ERROR_NOT_FOUND));
}

/// CredDelete's answers, as measured (its flags are not looked at).
#[test]
fn delete_answers_as_windows_does() {
    let _drive = TestDir::drive("credman-delete");
    let alice = user("alice", 1001);
    let deletes = MEASURED.split("== deletes\n").nth(1).unwrap().split("==").next().unwrap();
    for line in deletes.lines() {
        // "delete <label> <0|1> err <code>"
        let words: Vec<&str> = line.split(' ').collect();
        let n = words.len();
        let label = words[1..n - 3].join(" ");
        let windows = if words[n - 3] == "1" { Ok(()) } else { Err(words[n - 1].parse::<u32>().unwrap()) };
        write(&alice, base("cred1053/Del"), 0).unwrap();
        let ours = match label.as_str() {
            "missing" | "A" => delete(&alice, "cred1053/None", TYPE_GENERIC),
            "NULL" | "empty" => delete(&alice, "", TYPE_GENERIC),
            "type 0" => delete(&alice, "cred1053/None", 0),
            "type 99" => delete(&alice, "cred1053/None", 99),
            "flags 1" => delete(&alice, "cred1053/Del", TYPE_GENERIC),
            "other type" => delete(&alice, "cred1053/Del", TYPE_DOMAIN_PASSWORD),
            "as domain visible" => delete(&alice, "cred1053/Del", TYPE_DOMAIN_VISIBLE_PASSWORD),
            "upper case" => delete(&alice, "CRED1053/DEL", TYPE_GENERIC),
            other => panic!("{other}"),
        };
        assert_eq!(ours, windows, "{line}");
    }
}

/// The entries of `cred1053.c`'s enumeration rounds (those whose names
/// it printed), with their persistences.
fn put_all(token: &Token, names: &[(&str, u32)]) {
    for &(name, persist) in names {
        write(token, Credential { persist, ..base(name) }, 0).unwrap();
    }
}

/// The names (and persistences) a measured `enumerate` line lists, or
/// its error.
fn windows_list(line: &str) -> (String, Result<Vec<(String, u32)>, u32>) {
    let rest = line.strip_prefix("enumerate '").unwrap();
    let (filter, answer) = rest.split_once("': ").unwrap();
    if let Some(code) = answer.strip_prefix("0 err ") {
        return (filter.into(), Err(code.split(' ').next().unwrap().parse().unwrap()));
    }
    let names = answer
        .split('[')
        .skip(1)
        .map(|item| {
            let item = item.split(']').next().unwrap();
            let (name, persist) = item.split_once(" t1 p").or_else(|| item.split_once(" p")).unwrap();
            (name.to_string(), persist.parse().unwrap())
        })
        .collect();
    (filter.into(), Ok(names))
}

/// CredEnumerate's filter as measured: a name, `prefix*`, `*suffix`,
/// `*`, all without case; the session's entries first, then the
/// machine's, then the enterprise's (the order inside each is OTW's).
#[test]
fn enumerate_filters_as_windows_does() {
    let _drive = TestDir::drive("credman-enumerate");
    let alice = user("alice", 1001);
    // The first round's entries, then the filters round's (with what the
    // probe had left).
    let rounds: [(&[(&str, u32)], &str, &str); 2] = [
        (
            &[("cred1053/b", 2), ("cred1053/C", 1), ("cred1053/a", 3), ("cred1053x/z", 2), ("Xcred1053/q", 2), ("CRED1053/full", 3)],
            "enumerate 'cred1053/*'",
            "enumerate ALL",
        ),
        (
            &[("cred1053f/abc", 2), ("cred1053f/xyz", 2), ("Xcred1053f/abc", 2), ("cred1053f/abcd", 2), ("Xcred1053/q", 2)],
            "enumerate '*1053f/abc'",
            "enumerate 'cred1053fal*'",
        ),
    ];
    let mut replayed = 0;
    for (names, first, last) in rounds {
        for old in enumerate(&alice, None, 0).unwrap_or_default() {
            delete(&alice, &old.target, old.kind).unwrap();
        }
        put_all(&alice, names);
        let from = MEASURED.find(first).unwrap();
        let to = MEASURED[from..].find(last).unwrap() + from;
        for line in MEASURED[from..to].lines().filter(|l| l.starts_with("enumerate '")) {
            let (filter, windows) = windows_list(line);
            let ours = enumerate(&alice, Some(&filter), 0).map(|list| list.into_iter().map(|c| (c.target, c.persist)).collect::<Vec<_>>());
            match (&ours, &windows) {
                (Ok(ours), Ok(windows)) => {
                    let mut sorted_ours = ours.clone();
                    let mut sorted_windows = windows.clone();
                    sorted_ours.sort();
                    sorted_windows.sort();
                    assert_eq!(sorted_ours, sorted_windows, "{line}");
                    assert!(ours.windows(2).all(|w| w[0].1 <= w[1].1), "by persistence: {ours:?}");
                }
                _ => assert_eq!(ours, windows, "{line}"),
            }
            replayed += 1;
        }
    }
    assert_eq!(replayed, 16 + 18);
    // No filter, or all: everything; all with a filter, other flags.
    let all = enumerate(&alice, None, ENUMERATE_ALL_CREDENTIALS).unwrap();
    assert_eq!(all.len(), 5);
    // All gives each name with its type before it (WinINet's entries,
    // #1022): generic `LegacyGeneric:target=`, a domain password
    // `Domain:target=`.
    assert!(all.iter().all(|c| c.target.starts_with("LegacyGeneric:target=") && c.target.to_lowercase().contains("cred1053")), "{all:?}");
    assert_eq!(all_name(TYPE_DOMAIN_PASSWORD, "127.0.0.1"), "Domain:target=127.0.0.1");
    assert_eq!(all_name(TYPE_DOMAIN_PASSWORD, "Domain:target=h"), "Domain:target=h");
    assert_eq!(all_name(TYPE_GENERIC_CERTIFICATE, "c"), "c");
    assert!(MEASURED.contains("enumerate ALL with filter: 0 err 1004") && MEASURED.contains("enumerate flags 2: 0 err 87"));
    assert_eq!(enumerate(&alice, Some("*"), ENUMERATE_ALL_CREDENTIALS), Err(ERROR_INVALID_FLAGS));
    assert_eq!(enumerate(&alice, None, 2), Err(ERROR_INVALID_PARAMETER));
}

/// The machine's and the enterprise's entries are kept in the profile,
/// in files that hold no name or secret readable, and outlast the
/// session; the session's are gone at log off. Another user sees none.
#[test]
fn entries_persist_as_asked_and_only_for_their_user() {
    let drive = TestDir::drive("credman-persist");
    let (alice, bob) = (user("alice", 1001), user("bob", 1002));
    put_all(&alice, &[("cred1053/Session", PERSIST_SESSION), ("cred1053/Machine", PERSIST_LOCAL_MACHINE), ("cred1053/Roaming", PERSIST_ENTERPRISE)]);
    for (file, kept) in [("Local", "cred1053/Machine"), ("Roaming", "cred1053/Roaming")] {
        let bytes = std::fs::read(drive.join(format!("Users/alice/AppData/{file}/Microsoft/Credentials/OTW-Credentials"))).unwrap();
        assert!(!bytes.windows(kept.len()).any(|w| w == kept.as_bytes()), "{file}: the name is not readable");
        assert!(!bytes.windows(12).any(|w| w == b"cred1053user"), "{file}: the user name is not readable");
        assert_eq!(&bytes[..4], &[1, 0, 0, 0], "a DPAPI blob");
    }
    // Another process of the user (the kernel's keys read again).
    *super::super::dpapi::SECRETS_READ.lock().unwrap() = None;
    assert_eq!(enumerate(&alice, Some("cred1053/*"), 0).unwrap().len(), 3);
    // Another user.
    assert_eq!(read(&bob, "cred1053/Machine", TYPE_GENERIC), Err(ERROR_NOT_FOUND));
    assert_eq!(read(&bob, "cred1053/Session", TYPE_GENERIC), Err(ERROR_NOT_FOUND));
    assert_eq!(enumerate(&bob, None, 0), Err(ERROR_NOT_FOUND));
    write(&bob, Credential { blob: b"other".to_vec(), ..base("cred1053/Machine") }, 0).unwrap();
    assert_eq!(read(&alice, "cred1053/Machine", TYPE_GENERIC).unwrap().blob, b"pw");
    // Log off: the session's entry goes, the others stay.
    crate::win32::security::store::end_session();
    assert_eq!(read(&alice, "cred1053/Session", TYPE_GENERIC), Err(ERROR_NOT_FOUND));
    assert_eq!(read(&alice, "cred1053/Machine", TYPE_GENERIC).unwrap().persist, PERSIST_LOCAL_MACHINE);
    assert_eq!(read(&alice, "cred1053/Roaming", TYPE_GENERIC).unwrap().persist, PERSIST_ENTERPRISE);
}

#[test]
fn the_files_contents_read_back_whole_and_refuse_a_cut() {
    let list = vec![
        Credential { comment: Some("c".into()), alias: None, attributes: vec![attribute("k", b"v")], last_written: 7, ..base("a") },
        Credential { user: None, ..domain("host") },
    ];
    let bytes = serialize(&list);
    assert_eq!(deserialize(&bytes), Some(list));
    assert_eq!(deserialize(&bytes[..bytes.len() - 1]), None);
    assert_eq!(deserialize(b"OTWCRED1\0\0\0\0"), Some(Vec::new()));
}
