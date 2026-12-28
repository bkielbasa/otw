//! The `hosts` file (`C:\Windows\System32\drivers\etc\hosts`): names
//! given addresses on this computer, asked before any name server.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::Ipv4Addr;

pub const GUEST_PATH: &str = r"C:\Windows\System32\drivers\etc\hosts";

/// What a new computer's file says.
const DEFAULT: &str = "# The hosts file: names for addresses, looked up before any name server.\r\n\
#\r\n\
# One address per line, then its names, separated by spaces:\r\n\
#\r\n\
#      192.168.1.10     printer.home printer\r\n\
#\r\n\
# Lines starting with # are comments.\r\n\
\r\n\
127.0.0.1       localhost\r\n";

/// The entries of a hosts file: an address and its names (IPv6 lines are
/// skipped: OTW's network is IPv4).
pub fn parse(text: &str) -> Vec<(Ipv4Addr, Vec<String>)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("");
        let mut words = line.split_whitespace();
        let Some(address) = words.next().and_then(|w| w.parse::<Ipv4Addr>().ok()) else {
            continue;
        };
        let names: Vec<String> = words.map(|w| w.trim_end_matches('.').to_ascii_lowercase()).filter(|w| !w.is_empty()).collect();
        if !names.is_empty() {
            out.push((address, names));
        }
    }
    out
}

/// The addresses `entries` give `name` (any case), in the file's order.
pub fn lookup(entries: &[(Ipv4Addr, Vec<String>)], name: &str) -> Vec<Ipv4Addr> {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    let mut found = Vec::new();
    for (address, names) in entries {
        if names.iter().any(|n| *n == name) && !found.contains(address) {
            found.push(*address);
        }
    }
    found
}

fn host_path() -> Option<std::path::PathBuf> {
    crate::win32::crt::host_path(GUEST_PATH.as_bytes())
}

/// The file's text (empty when there is none).
pub fn read_text() -> String {
    host_path().and_then(|p| std::fs::read(p).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}

thread_local! {
    /// The entries read, the drive and when (seconds): read again after a
    /// moment, so an edit counts at once enough.
    static CACHE: std::cell::RefCell<Option<(std::path::PathBuf, i64, Vec<(Ipv4Addr, Vec<String>)>)>> = const { std::cell::RefCell::new(None) };
}

/// The file's entries now.
pub fn entries() -> Vec<(Ipv4Addr, Vec<String>)> {
    let drive = crate::win32::crt::drive_root();
    let now = crate::win32::clock::now_secs();
    let cached = CACHE.with(|c| c.borrow().as_ref().filter(|(d, at, _)| *d == drive && (now - at).abs() < 3).map(|e| e.2.clone()));
    if let Some(entries) = cached {
        return entries;
    }
    let entries = parse(&read_text());
    CACHE.with(|c| *c.borrow_mut() = Some((drive, now, entries.clone())));
    entries
}

/// Forget the entries read (the file was just written).
pub fn forget() {
    CACHE.with(|c| *c.borrow_mut() = None);
}

/// Make the file, with only comments and localhost, where there is none.
pub fn ensure_file() {
    let root = crate::win32::crt::drive_root();
    let folder = crate::win32::crt::drive_file(&root, "WINDOWS/System32/drivers/etc");
    if host_path().is_some_and(|p| std::fs::metadata(p).is_ok()) {
        return;
    }
    let folder = crate::win32::crt::host_path(br"C:\Windows\System32\drivers\etc").unwrap_or(folder);
    let _ = std::fs::create_dir_all(&folder);
    let _ = std::fs::write(folder.join("hosts"), DEFAULT);
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn the_file_is_read_as_windows_reads_it() {
        let text = "# comment\r\n127.0.0.1 localhost\r\n\t10.0.0.5\tPrinter.Home  printer # the one upstairs\n::1 localhost\nnot-an-address name\n10.0.0.6\n10.0.0.7 printer\n";
        let entries = parse(text);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[1], (Ipv4Addr::new(10, 0, 0, 5), vec!["printer.home".to_string(), "printer".to_string()]));
        assert_eq!(lookup(&entries, "PRINTER"), vec![Ipv4Addr::new(10, 0, 0, 5), Ipv4Addr::new(10, 0, 0, 7)]);
        assert_eq!(lookup(&entries, "printer.home."), vec![Ipv4Addr::new(10, 0, 0, 5)]);
        assert!(lookup(&entries, "printer.office").is_empty());
        assert_eq!(parse(DEFAULT), vec![(Ipv4Addr::LOCALHOST, vec!["localhost".to_string()])]);
    }

    #[test]
    fn a_new_drive_gets_a_file_and_edits_are_seen() {
        let drive = super::super::tests::Drive::new("hosts");
        ensure_file();
        assert!(read_text().contains("localhost"));
        let path = drive.0.join("WINDOWS").join("System32").join("drivers").join("etc").join("hosts");
        std::fs::write(&path, "10.1.2.3 intranet\n").unwrap();
        ensure_file();
        assert_eq!(read_text(), "10.1.2.3 intranet\n", "a file there stays");
        forget();
        assert_eq!(lookup(&entries(), "intranet"), vec![Ipv4Addr::new(10, 1, 2, 3)]);
    }
}
