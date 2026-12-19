#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::crt::TestDir;
use crate::win32::security::sid::Sid;

pub(crate) fn user(name: &str, rid: u32) -> Token {
    Token::user(name, Sid::new(5, &[21, 11, 22, 33, rid]), false, &format!("C:\\Users\\{name}"), false)
}

const SECRET: &[u8] = b"cred1053 secret";

/// Windows' answer to a blob of CryptProtectData's with the byte at
/// `at` changed (`cred1053-windows.txt`: "unprotect flipped byte N").
fn windows_flipped() -> Vec<(usize, Option<u32>)> {
    let text = include_str!("testdata/cred1053-windows.txt");
    text.lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("unprotect flipped byte ")?;
            let (at, answer) = rest.split_once(": ")?;
            let code = u32::from_str_radix(answer.split(" err 0x").nth(1)?.split(' ').next()?, 16).ok()?;
            Some((at.parse().ok()?, (code != 0).then_some(code)))
        })
        .collect()
}

/// #1053: a blob opens with its entropy and gives its description back;
/// the wrong entropy, none for one given, or one for none, is
/// ERROR_INVALID_DATA; an empty entropy is none (as measured).
#[test]
fn a_blob_opens_with_its_entropy_and_gives_its_description_back() {
    let _drive = TestDir::drive("dpapi-entropy");
    let alice = user("alice", 1001);
    let blob = protect(&alice, SECRET, "cred1053 description", &[], CRYPTPROTECT_UI_FORBIDDEN);
    assert_eq!(unprotect(&alice, &blob, &[]), Ok((SECRET.to_vec(), "cred1053 description".into())));
    assert_eq!(unprotect(&alice, &blob, b"salt"), Err(ERROR_INVALID_DATA));
    let salted = protect(&alice, SECRET, "", b"salt", 0);
    assert_eq!(unprotect(&alice, &salted, b"salt"), Ok((SECRET.to_vec(), String::new())));
    assert_eq!(unprotect(&alice, &salted, b"SALT"), Err(ERROR_INVALID_DATA));
    assert_eq!(unprotect(&alice, &salted, b"sal"), Err(ERROR_INVALID_DATA));
    assert_eq!(unprotect(&alice, &salted, &[]), Err(ERROR_INVALID_DATA));
    // Empty data is data.
    let empty = protect(&alice, &[], "", &[], 0);
    assert_eq!(unprotect(&alice, &empty, &[]), Ok((Vec::new(), String::new())));
}

/// The blob starts as Windows' does (version 1, DPAPI's provider, the
/// master key's version 1: the bytes tools look for), with the flags
/// and the description where Windows has them.
#[test]
fn a_blob_starts_with_windows_head() {
    let _drive = TestDir::drive("dpapi-head");
    let blob = protect(&user("alice", 1001), SECRET, "machine", &[], CRYPTPROTECT_LOCAL_MACHINE);
    let measured = include_str!("testdata/cred1053-windows.txt");
    assert!(measured.contains("protect LOCAL_MACHINE: 1 err 0x0"));
    // Windows' LOCAL_MACHINE blob (run 50532726110):
    // 01000000 d08c9ddf0115d1118c7a00c04fc297eb 01000000 <key id> 04000000 10000000 "machine\0"
    assert_eq!(super::super::sha256::hex(&blob[..24]), "01000000d08c9ddf0115d1118c7a00c04fc297eb01000000");
    assert_eq!(&blob[40..48], &[4, 0, 0, 0, 16, 0, 0, 0]);
    let text: Vec<u8> = "machine\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(&blob[48..64], &text[..]);
}

/// A changed blob fails as Windows' does, byte by byte where it was
/// measured: the provider GUID is not looked at, the master key's id is
/// NTE_BAD_KEY_STATE, anything else ERROR_INVALID_DATA (one place gave
/// 0xD000000D on Windows; OTW says ERROR_INVALID_DATA there too); cut or
/// too short, empty: as measured; bytes after it are ignored.
#[test]
fn a_changed_or_cut_blob_fails_as_windows_says() {
    let _drive = TestDir::drive("dpapi-tamper");
    let alice = user("alice", 1001);
    // A blob as long as Windows' (270 bytes for this description).
    let blob = protect(&alice, SECRET, "cred1053 description", &[], 0);
    let flipped = windows_flipped();
    assert!(flipped.len() >= 10, "{flipped:?}");
    for (at, windows) in flipped {
        // Windows' places past the head are inside its ciphertext; OTW's
        // blob is laid out otherwise but fails alike.
        let at = at.min(blob.len() - 1);
        let mut changed = blob.clone();
        changed[at] ^= 1;
        let expected = match windows {
            None => Ok((SECRET.to_vec(), "cred1053 description".to_string())),
            Some(NTE_BAD_KEY_STATE) => Err(NTE_BAD_KEY_STATE),
            Some(_) => Err(ERROR_INVALID_DATA),
        };
        assert_eq!(unprotect(&alice, &changed, &[]), expected, "byte {at}");
    }
    assert_eq!(unprotect(&alice, &blob[..blob.len() - 1], &[]), Err(ERROR_INVALID_DATA));
    let mut longer = blob.clone();
    longer.push(0);
    assert!(unprotect(&alice, &longer, &[]).is_ok());
    assert_eq!(unprotect(&alice, &blob[..20], &[]), Err(ERROR_INVALID_PARAMETER));
    assert_eq!(unprotect(&alice, &[], &[]), Err(ERROR_INVALID_PARAMETER));
    assert_eq!(unprotect(&alice, &[0; 64], &[]), Err(ERROR_INVALID_DATA));
}

/// Another user's blob names a key they lack (NTE_BAD_KEY_STATE, as
/// Windows answered the other user's process); a LOCAL_MACHINE blob
/// opens for anyone on the machine.
#[test]
fn another_users_blob_does_not_open_and_the_machines_does() {
    let _drive = TestDir::drive("dpapi-users");
    let (alice, bob) = (user("alice", 1001), user("bob", 1002));
    let mine = protect(&alice, SECRET, "", &[], 0);
    let machine = protect(&alice, SECRET, "machine", &[], CRYPTPROTECT_LOCAL_MACHINE);
    assert_eq!(unprotect(&bob, &mine, &[]), Err(NTE_BAD_KEY_STATE));
    assert_eq!(unprotect(&bob, &machine, &[]), Ok((SECRET.to_vec(), "machine".into())));
    assert_eq!(unprotect(&alice, &machine, &[]), Ok((SECRET.to_vec(), "machine".into())));
}

/// The master key is kept in the profile, wrapped: the file does not
/// hold the key, opens only with the system secret and for its SID, and
/// a later process (the secrets read again) opens old blobs.
#[test]
fn the_master_key_is_kept_wrapped_in_the_profile() {
    let drive = TestDir::drive("dpapi-key");
    let alice = user("alice", 1001);
    let blob = protect(&alice, SECRET, "", &[], 0);
    let key = user_key(&alice);
    let file = drive.join("Users/alice/AppData/Roaming/Microsoft/Protect/S-1-5-21-11-22-33-1001/OTW-MasterKey");
    let wrapped = std::fs::read(&file).expect("the master key's file");
    assert!(!wrapped.windows(32).any(|w| w == key.bytes), "the key is not in the file as it is");
    let system = secrets().system;
    assert_eq!(unwrap(&system, "S-1-5-21-11-22-33-1001", &wrapped), Some(key.clone()));
    assert_eq!(unwrap(&system, "S-1-5-21-11-22-33-1002", &wrapped), None);
    assert_eq!(unwrap(&Key::random(), "S-1-5-21-11-22-33-1001", &wrapped), None);
    // The system secret is the kernel's, beside the account store.
    assert!(drive.join("WINDOWS/system32/config/DPAPI").exists());
    // A new boot: nothing remembered but the files.
    *SECRETS_READ.lock().unwrap() = None;
    assert_eq!(unprotect(&alice, &blob, &[]), Ok((SECRET.to_vec(), String::new())));
    // Without the profile's key a new one is made: the old blobs are lost.
    std::fs::remove_file(&file).unwrap();
    assert_eq!(unprotect(&alice, &blob, &[]), Err(NTE_BAD_KEY_STATE));
}

/// CryptProtectMemory's rules as measured: whole 16-byte blocks, at
/// least one, scopes 0 to 2.
#[test]
fn memory_blocks_are_whole_16_byte_blocks_in_a_known_scope() {
    let text = include_str!("testdata/cred1053-windows.txt");
    let mut seen = 0;
    for line in text.lines().filter(|l| l.starts_with("protect memory flags ")) {
        let words: Vec<&str> = line.split(' ').collect();
        let (flags, size) = (words[3].parse::<u32>().unwrap(), words[5].trim_end_matches(':').parse::<usize>().unwrap());
        let windows = if words[6] == "1" { Ok(()) } else { Err(words[8].parse::<u32>().unwrap()) };
        assert_eq!(memory_args(size, flags), windows, "{line}");
        seen += 1;
    }
    assert_eq!(seen, 24);
}

/// What the measurements show of the cipher: the same bytes give the
/// same bytes, equal blocks differ, a first block is as it is alone; the
/// wrong scope gives other bytes back; a process's, a logon's and the
/// machine's scopes differ.
#[test]
fn memory_blocks_chain_and_open_only_in_their_scope() {
    let key = memory_key(SAME_PROCESS, 0x40, "S-1-5-21-11-22-33-1001");
    let mut a = [0u8; 16];
    let mut b = [0u8; 16];
    protect_memory(&key, &mut a);
    protect_memory(&key, &mut b);
    assert_eq!(a, b);
    let mut two = [0u8; 32];
    protect_memory(&key, &mut two);
    assert_ne!(two[..16], two[16..]);
    assert_eq!(two[..16], a);
    let mut data: Vec<u8> = (1..=32).collect();
    protect_memory(&key, &mut data);
    assert_ne!(data, (1..=32).collect::<Vec<u8>>());
    let mut wrong = data.clone();
    unprotect_memory(&memory_key(SAME_PROCESS, 0x44, "S-1-5-21-11-22-33-1001"), &mut wrong);
    assert_ne!(wrong, (1..=32).collect::<Vec<u8>>());
    unprotect_memory(&key, &mut data);
    assert_eq!(data, (1..=32).collect::<Vec<u8>>());
    // The logon's key is the user's in any process; the machine's anyone's.
    assert_eq!(memory_key(SAME_LOGON, 1, "S-1"), memory_key(SAME_LOGON, 2, "S-1"));
    assert_ne!(memory_key(SAME_LOGON, 1, "S-1"), memory_key(SAME_LOGON, 1, "S-2"));
    assert_eq!(memory_key(CROSS_PROCESS, 1, "S-1"), memory_key(CROSS_PROCESS, 2, "S-2"));
    assert_ne!(memory_key(CROSS_PROCESS, 1, "S-1"), memory_key(SAME_PROCESS, 1, "S-1"));
}
