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
    let mut md5 = crate::win32::hash::Md5::default();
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
    crate::win32::hash::base64(&out)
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

/// A web browser, as Settings' Default apps offers it: an application in
/// `RegisteredApplications` whose capabilities take `http` or `https`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Browser {
    /// Its name among the registered applications
    /// (`Firefox-308046B0AF4A39CB`).
    pub app: String,
    /// What to call it (`ApplicationName`).
    pub name: String,
    /// How its class for `http` opens a link (`%1` the link).
    pub command: String,
    /// The browser's associations it registered: (protocol or extension,
    /// its class).
    pub classes: Vec<(String, String)>,
}

impl Browser {
    /// Its class for `assoc` (`http`, `.html`).
    pub fn class(&self, assoc: &str) -> Option<&str> {
        self.classes.iter().find(|(name, _)| name.eq_ignore_ascii_case(assoc)).map(|(_, class)| class.as_str())
    }
}

/// The registered applications (the user's, then the machine's): name,
/// the root key its `Capabilities` path is under, and that path.
pub fn registered_applications(hkcu: &str) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    for root in [hkcu, "HKEY_LOCAL_MACHINE"] {
        for (name, kind, data) in registry::values(&format!("{root}\\Software\\RegisteredApplications")) {
            if !matches!(kind, 1 | 2) || name.is_empty() || out.iter().any(|(n, _, _)| n.eq_ignore_ascii_case(&name)) {
                continue;
            }
            let path = String::from_utf8_lossy(&data).trim_end_matches('\0').to_string();
            out.push((name, root.to_string(), path));
        }
    }
    out
}

/// The web browsers installed (`RegisteredApplications` with `http` or
/// `https` among their URL associations, and a command for it), by name.
pub fn browsers(hkcu: &str) -> Vec<Browser> {
    registered_matching(hkcu, &["http", "https"])
}

/// The applications registered for `assoc` (a protocol, `https`, or an
/// extension, `.html`): those in `RegisteredApplications` whose
/// capabilities name a class for it that has a command, by name. What
/// Windows' "How do you want to open this?" offers when the user chose
/// none (#593); `command` is that class's.
pub fn registered_for(hkcu: &str, assoc: &str) -> Vec<Browser> {
    registered_matching(hkcu, &[assoc])
}

/// The registered applications with a class for one of `assocs` (the
/// first they have, its command), by name.
fn registered_matching(hkcu: &str, assocs: &[&str]) -> Vec<Browser> {
    let mut out: Vec<Browser> = Vec::new();
    for (app, root, path) in registered_applications(hkcu) {
        let classes = capabilities(hkcu, &app);
        let link_class = assocs.iter().find_map(|p| classes.iter().find(|(n, _)| n.eq_ignore_ascii_case(p)).map(|(_, c)| c.clone()));
        let Some(link_class) = link_class else { continue };
        let Some(command) = assoc::command(&link_class, "open", hkcu) else { continue };
        // Its client key (`...\StartMenuInternet\Firefox-1`) names it too.
        let client = path.rsplit_once('\\').filter(|(_, last)| last.eq_ignore_ascii_case("Capabilities")).map(|(client, _)| format!("{root}\\{client}"));
        let program = assoc::split_command(&command).0;
        let file = program.rsplit('\\').next().unwrap_or(&program).to_string();
        let name = text(&format!("{root}\\{path}"), "ApplicationName")
            .filter(|n| !n.starts_with('@'))
            .or_else(|| client.as_ref().and_then(|c| text(c, "")).filter(|n| !n.starts_with('@')))
            .unwrap_or_else(|| assoc::friendly(&file));
        out.push(Browser { app, name, command, classes });
    }
    crate::win32::collate::sort_by_name(&mut out, |b| &b.name);
    out
}

/// The browser links open with for the user: the one whose class the
/// user's choice for `http` (or, failing that, the class registered)
/// names.
pub fn default_browser(hkcu: &str) -> Option<Browser> {
    let class = current_default(hkcu, "http", AT_URLPROTOCOL, AL_EFFECTIVE)?;
    browsers(hkcu).into_iter().find(|b| b.class("http").or_else(|| b.class("https")).is_some_and(|c| c.eq_ignore_ascii_case(&class)))
}

/// The user chose `browser` as their web browser (Settings' Default
/// apps): signed choices of its classes for `http`, `https`, `.htm` and
/// `.html` (what Windows' Web browser choice sets, and Firefox checks),
/// and the start menu's Internet client.
pub fn choose_browser(hkcu: &str, browser: &Browser) {
    for assoc in BROWSER {
        let Some(class) = browser.class(assoc) else { continue };
        choose(hkcu, assoc, class);
        if assoc.starts_with('.') {
            // Among the kind's programs from now on.
            registry::set(&format!("{hkcu}\\Software\\Classes\\{assoc}\\OpenWithProgids"), class, 0, &[]);
        }
    }
    let path = registered_applications(hkcu).into_iter().find(|(app, _, _)| app.eq_ignore_ascii_case(&browser.app)).map(|(_, _, path)| path);
    let client = path.as_deref().and_then(|p| p.rsplit_once('\\')).and_then(|(client, _)| client.rsplit_once('\\'));
    if let Some((_, client)) = client.filter(|(parent, _)| parent.to_ascii_lowercase().ends_with("clients\\startmenuinternet")) {
        registry::set_string(&format!("{hkcu}\\Software\\Clients\\StartMenuInternet"), "", client.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn drive(tag: &str) -> std::path::PathBuf {
        let root = crate::win32::crt::TestDir::drive(&format!("userchoice-{tag}")).kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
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

    /// A browser registered as Firefox registers itself: its classes, its
    /// capabilities and its `RegisteredApplications` entry (`root`: the
    /// machine's or the user's).
    fn register_browser(root: &str, client: &str, name: &str, program: &str) {
        let caps = format!("Software\\Clients\\StartMenuInternet\\{client}\\Capabilities");
        registry::set_string(&format!("{root}\\Software\\RegisteredApplications"), client, caps.as_bytes());
        registry::set_string(&format!("{root}\\Software\\Clients\\StartMenuInternet\\{client}"), "", format!("{name} (full name)").as_bytes());
        registry::set_string(&format!("{root}\\{caps}"), "ApplicationName", name.as_bytes());
        for assoc in ["http", "https"] {
            registry::set_string(&format!("{root}\\{caps}\\URLAssociations"), assoc, format!("{client}URL").as_bytes());
        }
        for assoc in [".htm", ".html", ".pdf"] {
            registry::set_string(&format!("{root}\\{caps}\\FileAssociations"), assoc, format!("{client}HTML").as_bytes());
        }
        let classes = if root == "HKEY_LOCAL_MACHINE" { CLASSES.to_string() } else { format!("{root}\\Software\\Classes") };
        for class in [format!("{client}URL"), format!("{client}HTML")] {
            registry::set_string(&format!("{classes}\\{class}\\shell\\open\\command"), "", format!("\"{program}\" -osint -url \"%1\"").as_bytes());
        }
    }

    #[test]
    fn the_browsers_are_the_applications_registered_for_web_links() {
        let root = drive("browsers");
        // Issue #118: Default apps offers a web browser choice.
        register_browser("HKEY_LOCAL_MACHINE", "Firefox-1", "Firefox", "C:\\Program Files\\Mozilla Firefox\\firefox.exe");
        register_browser(HKCU, "Brave", "Brave", "C:\\Users\\ann\\Brave\\brave.exe");
        // An application without web links is no browser.
        let caps = "Software\\Notepad++\\Capabilities";
        registry::set_string("HKEY_LOCAL_MACHINE\\Software\\RegisteredApplications", "Notepad++", caps.as_bytes());
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\FileAssociations"), ".txt", b"Notepad++_file");
        let found = browsers(HKCU);
        let names: Vec<&str> = found.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["Brave", "Firefox"]);
        assert_eq!(found[1].app, "Firefox-1");
        assert_eq!(found[1].class("HTTPS"), Some("Firefox-1URL"));
        assert!(found[1].command.contains("firefox.exe"));
        // Nothing chosen yet: none of them is the default.
        assert_eq!(default_browser(HKCU), None);
        // The user picks Firefox: its four associations, signed.
        choose_browser(HKCU, &found[1]);
        for assoc in BROWSER {
            assert!(signed(HKCU, assoc), "{assoc}");
        }
        assert_eq!(chosen(HKCU, "http").as_deref(), Some("Firefox-1URL"));
        assert_eq!(chosen(HKCU, ".html").as_deref(), Some("Firefox-1HTML"));
        assert_eq!(chosen(HKCU, ".pdf"), None, "only what the browser choice covers");
        assert_eq!(default_browser(HKCU).map(|b| b.app).as_deref(), Some("Firefox-1"));
        assert_eq!(current_default(HKCU, "StartMenuInternet", AT_STARTMENUCLIENT, AL_USER).as_deref(), Some("Firefox-1"));
        // A link opens with it.
        let (program, arguments) = assoc::open_command("https://example.com/", "open", "", HKCU).unwrap();
        assert!(program.ends_with("firefox.exe"));
        assert!(arguments.contains("https://example.com/"));
        // Then Brave.
        choose_browser(HKCU, &found[0]);
        assert_eq!(default_browser(HKCU).map(|b| b.name).as_deref(), Some("Brave"));
        let (program, _) = assoc::open_command("http://example.com/", "open", "", HKCU).unwrap();
        assert!(program.ends_with("brave.exe"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_applications_registered_for_a_protocol_are_its_choices() {
        // #593: with no choice made, Windows asks among the applications
        // registered for the link's protocol.
        let root = drive("registered-for");
        register_browser("HKEY_LOCAL_MACHINE", "Firefox-1", "Firefox", "C:\\ff\\firefox.exe");
        register_browser(HKCU, "Brave", "Brave", "C:\\Users\\ann\\Brave\\brave.exe");
        // A mail program registered for mailto, with a class.
        let caps = "Software\\Clients\\Mail\\Mailer\\Capabilities";
        registry::set_string("HKEY_LOCAL_MACHINE\\Software\\RegisteredApplications", "Mailer", caps.as_bytes());
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}"), "ApplicationName", b"Mailer");
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\URLAssociations"), "mailto", b"Mailer.Url");
        registry::set_string(&format!("{CLASSES}\\Mailer.Url\\shell\\open\\command"), "", b"\"C:\\mail\\mailer.exe\" \"%1\"");
        // One whose class has no command is not offered.
        let caps = "Software\\Broken\\Capabilities";
        registry::set_string("HKEY_LOCAL_MACHINE\\Software\\RegisteredApplications", "Broken", caps.as_bytes());
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\URLAssociations"), "mailto", b"Broken.Url");
        let names = |assoc: &str| registered_for(HKCU, assoc).into_iter().map(|b| b.name).collect::<Vec<_>>();
        assert_eq!(names("https"), ["Brave", "Firefox"]);
        assert_eq!(names("HTTPS"), ["Brave", "Firefox"], "as the registry, case aside");
        assert_eq!(names("mailto"), ["Mailer"]);
        assert_eq!(names(".pdf"), ["Brave", "Firefox"], "an extension too");
        assert!(names("ftp").is_empty());
        let mailer = &registered_for(HKCU, "mailto")[0];
        assert!(mailer.command.contains("mailer.exe"));
        assert_eq!(mailer.class("mailto"), Some("Mailer.Url"));
        // The browsers are those registered for http or https.
        assert_eq!(browsers(HKCU).len(), 2);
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
