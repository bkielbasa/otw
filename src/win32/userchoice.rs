//! The user's choice of default program, as Windows 10 keeps and signs it,
//! and the queries Windows answers about it
//! (`IApplicationAssociationRegistration`, `appassoc`).
//!
//! A choice is a `UserChoice` key: under
//! `HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\<scheme>`
//! for a protocol (`http`), under
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\<.ext>`
//! for a kind of file. It holds the class chosen (`ProgId`) and a `Hash`:
//! a keyed checksum of the extension, the user's SID, the class and the
//! key's last write time (to the minute), so that a program cannot simply
//! write itself in. Firefox makes itself the default browser by writing
//! these keys with the hash it computes the same way, and only does so
//! when the choices already there for `http`, `https`, `.htm` and `.html`
//! carry valid hashes (a Windows that signs its choices).
//!
//! OTW is that Windows: the shell signs the choices it writes (Settings'
//! Default apps, Open with "Always"), and at log on every user gets a
//! signed choice for the browser's four associations when they have none
//! (or one signed for someone else: a new user's hive starts as a copy of
//! `.DEFAULT`'s).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{assoc, registry};

/// Part of every hashed string (Windows' shell32 has it).
const USER_EXPERIENCE: &str = "User Choice set via Windows User Experience {D18B6DD5-6124-4341-9318-804003BAFA0B}";

/// What a browser's default is made of: Firefox checks these four.
pub const BROWSER: [&str; 4] = ["http", "https", ".htm", ".html"];

/// Kinds of file a browser makes itself the default for besides, whose
/// choice Windows always has (Edge's): Firefox opens `FileExts\.pdf` and
/// deletes its `UserChoice` before writing its own, and fails the whole
/// change, the browser's choices with it, when either is missing.
pub const BROWSER_FILES: [&str; 1] = [".pdf"];

/// The class a choice OTW makes names when nothing is registered: Windows'
/// usual class for the kind (`htmlfile`, `pdffile`), a protocol's own
/// name. It counts once a program registers it.
fn usual_class(ext: &str) -> String {
    match ext.strip_prefix('.') {
        Some("htm" | "html") => "htmlfile".to_string(),
        Some(kind) => format!("{kind}file"),
        None => ext.to_string(),
    }
}

/// FILETIME units in a minute.
const MINUTE: u64 = 600_000_000;

/// `ASSOCIATIONTYPE`.
pub const AT_FILEEXTENSION: u32 = 0;
pub const AT_URLPROTOCOL: u32 = 1;
pub const AT_STARTMENUCLIENT: u32 = 2;
pub const AT_MIMETYPE: u32 = 3;

/// `ASSOCIATIONLEVEL`.
pub const AL_MACHINE: u32 = 0;
pub const AL_EFFECTIVE: u32 = 1;
pub const AL_USER: u32 = 2;

/// The key that holds the user's choices for `ext` (`.html`, `http`).
pub fn association_key(hkcu: &str, ext: &str) -> String {
    if ext.starts_with('.') {
        format!("{hkcu}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\{ext}")
    } else {
        format!("{hkcu}\\Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\{ext}")
    }
}

fn choice_key(hkcu: &str, ext: &str) -> String {
    format!("{}\\UserChoice", association_key(hkcu, ext))
}

/// The SID of the user whose `HKEY_CURRENT_USER` is `hkcu`
/// (`HKEY_USERS\<SID>`; `.DEFAULT` is the legacy user's).
pub fn user_sid(hkcu: &str) -> String {
    let last = hkcu.rsplit('\\').next().unwrap_or(hkcu);
    if last.eq_ignore_ascii_case(".DEFAULT") {
        crate::win32::security::Token::legacy().user.sid.to_string()
    } else {
        last.to_string()
    }
}

/// The hash of a choice of `prog_id` for `ext` by user `sid`, made at
/// `filetime` (only its minute counts): Windows 10's (1803 on), as
/// Firefox computes it (its `WindowsUserChoice.cpp`).
pub fn hash(ext: &str, sid: &str, prog_id: &str, filetime: u64) -> String {
    let minute = filetime - filetime % MINUTE;
    let text = format!("{ext}{sid}{prog_id}{:08x}{:08x}{USER_EXPERIENCE}", minute >> 32, minute as u32).to_lowercase();
    // The string in UTF-16 with its terminator.
    let mut bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.extend([0, 0]);
    let mut md5 = crate::win32::cryptapi::Md5::default();
    md5.update(&bytes);
    let digest = md5.finish();
    let md5 = [u32::from_le_bytes([digest[0], digest[1], digest[2], digest[3]]), u32::from_le_bytes([digest[4], digest[5], digest[6], digest[7]])];
    let c0: [[u32; 5]; 2] = [[md5[0] | 1, 0xCF98_B111, 0x8708_5B9F, 0x12CE_B96D, 0x257E_1D83], [md5[1] | 1, 0xA274_16F5, 0xD383_96FF, 0x7C93_2B89, 0xBFA4_9F69]];
    let c1: [[u32; 5]; 2] = [[md5[0] | 1, 0xEF05_69FB, 0x689B_6B9F, 0x79F8_A395, 0xC3EF_EA97], [md5[1] | 1, 0xC317_13DB, 0xDDCD_1F0F, 0x59C3_AF2D, 0x35BD_1EC9]];
    let swap = |v: u32| v.rotate_left(16);
    let (mut h0, mut h1, mut h0_acc, mut h1_acc) = (0u32, 0u32, 0u32, 0u32);
    // Blocks of two words; what is left over does not count.
    for block in bytes.chunks_exact(8) {
        for (j, word) in block.chunks_exact(4).enumerate() {
            let input = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
            let (k0, k1) = (&c0[j], &c1[j]);
            h0 = h0.wrapping_add(input).wrapping_mul(k0[0]);
            h0 = swap(h0).wrapping_mul(k0[1]);
            h0 = swap(h0).wrapping_mul(k0[2]);
            h0 = swap(h0).wrapping_mul(k0[3]);
            h0 = swap(h0).wrapping_mul(k0[4]);
            h0_acc = h0_acc.wrapping_add(h0);
            h1 = h1.wrapping_add(input);
            h1 = swap(h1).wrapping_mul(k1[1]).wrapping_add(h1.wrapping_mul(k1[0]));
            h1 = (h1 >> 16).wrapping_mul(k1[2]).wrapping_add(h1.wrapping_mul(k1[3]));
            h1 = swap(h1).wrapping_mul(k1[4]).wrapping_add(h1);
            h1_acc = h1_acc.wrapping_add(h1);
        }
    }
    let mut out = (h0 ^ h1).to_le_bytes().to_vec();
    out.extend((h0_acc ^ h1_acc).to_le_bytes());
    crate::win32::cryptapi::base64(&out)
}

fn text(path: &str, value: &str) -> Option<String> {
    let (kind, data) = registry::query(path, value)?;
    matches!(kind, 1 | 2).then(|| String::from_utf8_lossy(&data).trim_end_matches('\0').to_string()).filter(|t| !t.is_empty())
}

/// The class the user chose for `ext`, whatever its hash.
pub fn chosen(hkcu: &str, ext: &str) -> Option<String> {
    text(&choice_key(hkcu, ext), "ProgId")
}

/// Whether the user's choice for `ext` is there and its hash holds.
pub fn signed(hkcu: &str, ext: &str) -> bool {
    let key = choice_key(hkcu, ext);
    let (Some(prog_id), Some(stored), Some(written)) = (text(&key, "ProgId"), text(&key, "Hash"), registry::last_write(&key)) else {
        return false;
    };
    hash(ext, &user_sid(hkcu), &prog_id, written) == stored
}

/// Make `prog_id` the user's choice for `ext`, signed (a new key, as
/// Windows writes it).
pub fn choose(hkcu: &str, ext: &str, prog_id: &str) {
    let key = choice_key(hkcu, ext);
    let sid = user_sid(hkcu);
    registry::delete_key(&key);
    registry::set_string(&key, "ProgId", prog_id.as_bytes());
    // The hash is of the key's last write time, which writing the hash
    // moves on: again if that crossed into the next minute.
    for _ in 0..3 {
        let written = registry::last_write(&key).unwrap_or(0);
        registry::set_string(&key, "Hash", hash(ext, &sid, prog_id, written).as_bytes());
        if registry::last_write(&key).unwrap_or(0) / MINUTE == written / MINUTE {
            break;
        }
    }
}

/// The class `ext` names when the user chose none (`.html`: its class;
/// a protocol: itself).
fn registered(hkcu: &str, ext: &str) -> Option<String> {
    if ext.starts_with('.') {
        assoc::registered_class(hkcu, ext)
    } else {
        assoc::class_exists(hkcu, ext).then(|| ext.to_string())
    }
}

/// At log on: the user's choices for the browser's associations (and
/// `BROWSER_FILES`), signed. A missing one names what the registry has
/// (else `usual_class`), which counts only once a program registers that
/// class; one whose hash fails (signed for another user, or written before
/// OTW signed its choices) is signed again.
pub fn ensure_browser_choices(hkcu: &str) {
    for ext in BROWSER.into_iter().chain(BROWSER_FILES) {
        match chosen(hkcu, ext) {
            Some(_) if signed(hkcu, ext) => {}
            Some(prog_id) => choose(hkcu, ext, &prog_id),
            None => choose(hkcu, ext, &registered(hkcu, ext).unwrap_or_else(|| usual_class(ext))),
        }
    }
}

/// `IApplicationAssociationRegistration::QueryCurrentDefault`: the class
/// that opens `query` (an extension, a protocol, a start menu client, a
/// MIME type) at `level`. None: ERROR_NO_ASSOCIATION.
pub fn current_default(hkcu: &str, query: &str, kind: u32, level: u32) -> Option<String> {
    match kind {
        AT_FILEEXTENSION | AT_URLPROTOCOL => {
            let query = if kind == AT_FILEEXTENSION { query.to_ascii_lowercase() } else { query.to_string() };
            let user = || chosen(hkcu, &query);
            let machine = || {
                if kind == AT_FILEEXTENSION {
                    text(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\{query}"), "")
                } else {
                    registry::key_exists(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\{query}")).then(|| query.clone())
                }
            };
            match level {
                AL_USER => user(),
                AL_MACHINE => machine(),
                // The user's choice when its class is there, else the
                // class registered (the user's classes over the machine's).
                _ => user().filter(|id| assoc::class_exists(hkcu, id)).or_else(|| registered(hkcu, &query)),
            }
        }
        AT_STARTMENUCLIENT => {
            let user = || text(&format!("{hkcu}\\Software\\Clients\\{query}"), "");
            let machine = || text(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Clients\\{query}"), "");
            match level {
                AL_USER => user(),
                AL_MACHINE => machine(),
                _ => user().or_else(machine),
            }
        }
        AT_MIMETYPE => {
            let ext = text(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\MIME\\Database\\Content Type\\{query}"), "Extension")?;
            current_default(hkcu, &ext, AT_FILEEXTENSION, level)
        }
        _ => None,
    }
}

/// The associations an application registered (`RegisteredApplications`
/// names its `Capabilities` key): (extension or protocol, its class).
pub fn capabilities(hkcu: &str, app: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for root in [hkcu, "HKEY_LOCAL_MACHINE"] {
        let Some(path) = text(&format!("{root}\\Software\\RegisteredApplications"), app) else { continue };
        for section in ["URLAssociations", "FileAssociations"] {
            for (name, kind, data) in registry::values(&format!("{root}\\{path}\\{section}")) {
                if matches!(kind, 1 | 2) && !name.is_empty() {
                    out.push((name, String::from_utf8_lossy(&data).trim_end_matches('\0').to_string()));
                }
            }
        }
        break;
    }
    out
}

/// The class application `app` registered for `query`.
pub fn app_class(hkcu: &str, app: &str, query: &str) -> Option<String> {
    capabilities(hkcu, app).into_iter().find(|(name, _)| name.eq_ignore_ascii_case(query)).map(|(_, class)| class)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn drive(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("otw-userchoice-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
        root
    }

    const HKCU: &str = "HKEY_USERS\\S-1-5-21-1-2-3-1001";
    const CLASSES: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";

    #[test]
    fn the_hash_is_the_one_firefox_writes() {
        // What Firefox 161 wrote on OTW (`firefox.exe -setDefaultBrowser`,
        // the legacy user), with the keys' last write times.
        let sid = "S-1-5-21-0-0-0-500";
        for (ext, prog_id, written, stored) in [
            ("http", "FirefoxURL-E30042FCC0FDA6D8", 0x01dd_82ff_df6d_4ed0, "nxCHkNJ6GLY="),
            ("https", "FirefoxURL-E30042FCC0FDA6D8", 0x01dd_82ff_df6d_2e6e, "bvoDEW8pLTg="),
            (".htm", "FirefoxHTML-E30042FCC0FDA6D8", 0x01dd_82ff_df6d_7f72, "BYszcA6vVXs="),
            (".html", "FirefoxHTML-E30042FCC0FDA6D8", 0x01dd_82ff_df6d_67e4, "hDi5+wTr3iU="),
        ] {
            assert_eq!(hash(ext, sid, prog_id, written), stored, "{ext}");
        }
    }

    #[test]
    fn the_hash_is_of_the_minute_the_user_and_the_class() {
        let t = 133_000_000_000_000_000u64;
        let start = t - t % MINUTE;
        let h = hash("https", "S-1-5-21-1-2-3-1001", "FirefoxURL-308046B0AF4A39CB", start);
        // Eight bytes in Base64.
        assert_eq!(h.len(), 12);
        assert!(h.ends_with('='));
        // Within the minute, the same; case does not count.
        assert_eq!(hash("HTTPS", "s-1-5-21-1-2-3-1001", "firefoxurl-308046b0af4a39cb", start + MINUTE - 1), h);
        // Another minute, user, class or protocol: another hash.
        assert_ne!(hash("https", "S-1-5-21-1-2-3-1001", "FirefoxURL-308046B0AF4A39CB", start + MINUTE), h);
        assert_ne!(hash("https", "S-1-5-21-1-2-3-1002", "FirefoxURL-308046B0AF4A39CB", start), h);
        assert_ne!(hash("https", "S-1-5-21-1-2-3-1001", "MSEdgeHTM", start), h);
        assert_ne!(hash("http", "S-1-5-21-1-2-3-1001", "FirefoxURL-308046B0AF4A39CB", start), h);
    }

    #[test]
    fn a_choice_is_signed_with_its_keys_write_time() {
        let root = drive("signed");
        choose(HKCU, "https", "FirefoxURL-1");
        assert_eq!(chosen(HKCU, "https").as_deref(), Some("FirefoxURL-1"));
        assert!(signed(HKCU, "https"));
        // Another class written in without a new hash: not signed.
        let key = choice_key(HKCU, "https");
        registry::set_string(&key, "ProgId", b"Intruder");
        assert!(!signed(HKCU, "https"));
        // A choice made for another user does not hold for this one.
        let other = "HKEY_USERS\\S-1-5-21-1-2-3-1002";
        let written = registry::last_write(&key).unwrap();
        registry::set_string(&choice_key(other, "https"), "ProgId", b"FirefoxURL-1");
        registry::set_string(&choice_key(other, "https"), "Hash", hash("https", &user_sid(HKCU), "FirefoxURL-1", written).as_bytes());
        assert!(!signed(other, "https"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_legacy_users_sid_is_the_one_its_token_has() {
        assert_eq!(user_sid(HKCU), "S-1-5-21-1-2-3-1001");
        assert_eq!(user_sid("HKEY_USERS\\.DEFAULT"), crate::win32::security::Token::legacy().user.sid.to_string());
    }

    #[test]
    fn log_on_gives_the_browsers_associations_signed_choices() {
        let root = drive("ensure");
        // IE registered .html as htmlfile; nothing for http.
        registry::set_string(&format!("{CLASSES}\\.html"), "", b"htmlfile");
        registry::set_string(&format!("{CLASSES}\\htmlfile\\shell\\open\\command"), "", b"C:\\IE\\IEXPLORE.EXE %1");
        // An old choice of the user's, without a hash.
        registry::set_string(&choice_key(HKCU, ".htm"), "ProgId", b"Notepad++_file");
        ensure_browser_choices(HKCU);
        for ext in BROWSER {
            assert!(signed(HKCU, ext), "{ext}");
        }
        assert_eq!(chosen(HKCU, ".html").as_deref(), Some("htmlfile"));
        assert_eq!(chosen(HKCU, ".htm").as_deref(), Some("Notepad++_file"), "the user's choice stays");
        assert_eq!(chosen(HKCU, "http").as_deref(), Some("http"));
        // .pdf has one too, for Firefox to replace with its own.
        assert_eq!(chosen(HKCU, ".pdf").as_deref(), Some("pdffile"));
        assert!(signed(HKCU, ".pdf"));
        // Signed choices are left as they are.
        let before = registry::last_write(&choice_key(HKCU, "http"));
        ensure_browser_choices(HKCU);
        assert_eq!(registry::last_write(&choice_key(HKCU, "http")), before);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_current_default_is_the_users_choice_then_the_registered_class() {
        let root = drive("current");
        registry::set_string(&format!("{CLASSES}\\.html"), "", b"htmlfile");
        registry::set_string(&format!("{CLASSES}\\htmlfile\\shell\\open\\command"), "", b"C:\\IE\\IEXPLORE.EXE %1");
        registry::set_string(&format!("{CLASSES}\\http"), "URL Protocol", b"");
        assert_eq!(current_default(HKCU, ".HTML", AT_FILEEXTENSION, AL_EFFECTIVE).as_deref(), Some("htmlfile"));
        assert_eq!(current_default(HKCU, ".html", AT_FILEEXTENSION, AL_USER), None);
        assert_eq!(current_default(HKCU, "http", AT_URLPROTOCOL, AL_EFFECTIVE).as_deref(), Some("http"));
        assert_eq!(current_default(HKCU, "ftp", AT_URLPROTOCOL, AL_EFFECTIVE), None);
        // Firefox makes itself the default: its class, once registered.
        choose(HKCU, "http", "FirefoxURL-1");
        assert_eq!(current_default(HKCU, "http", AT_URLPROTOCOL, AL_USER).as_deref(), Some("FirefoxURL-1"));
        assert_eq!(current_default(HKCU, "http", AT_URLPROTOCOL, AL_EFFECTIVE).as_deref(), Some("http"), "no such class yet");
        registry::set_string(&format!("{CLASSES}\\FirefoxURL-1\\shell\\open\\command"), "", b"\"C:\\ff\\firefox.exe\" -osint -url \"%1\"");
        assert_eq!(current_default(HKCU, "http", AT_URLPROTOCOL, AL_EFFECTIVE).as_deref(), Some("FirefoxURL-1"));
        assert_eq!(current_default(HKCU, "http", AT_URLPROTOCOL, AL_MACHINE).as_deref(), Some("http"));
        // A MIME type is its extension's.
        registry::set_string(&format!("{CLASSES}\\MIME\\Database\\Content Type\\text/html"), "Extension", b".html");
        assert_eq!(current_default(HKCU, "text/html", AT_MIMETYPE, AL_EFFECTIVE).as_deref(), Some("htmlfile"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_applications_capabilities_name_its_classes() {
        let root = drive("capabilities");
        let caps = "Software\\Clients\\StartMenuInternet\\Firefox-1\\Capabilities";
        registry::set_string("HKEY_LOCAL_MACHINE\\Software\\RegisteredApplications", "Firefox-1", caps.as_bytes());
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\URLAssociations"), "http", b"FirefoxURL-1");
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\FileAssociations"), ".html", b"FirefoxHTML-1");
        assert_eq!(app_class(HKCU, "Firefox-1", "HTTP").as_deref(), Some("FirefoxURL-1"));
        assert_eq!(app_class(HKCU, "Firefox-1", ".html").as_deref(), Some("FirefoxHTML-1"));
        assert_eq!(app_class(HKCU, "Firefox-1", ".pdf"), None);
        assert!(capabilities(HKCU, "Chrome").is_empty());
        let _ = std::fs::remove_dir_all(root);
    }
}
