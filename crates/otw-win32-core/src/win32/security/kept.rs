//! The security descriptors of files, folders and registry keys, kept on
//! drive C: across restarts (#536): what `object_acl` holds for them (the
//! DACLs programs set or made them with, protected or not, their
//! mandatory labels, and the owners OTW knows).
//!
//! Windows keeps a file's descriptor with the file (NTFS's `$Secure`
//! stream, by security id) and a key's in its hive. OTW's drive is a FAT32
//! volume on bare metal and a host folder under the Linux runner, neither
//! of which has room for one, so OTW keeps them in a file of the kernel's
//! own, next to the account store:
//! `C:\WINDOWS\system32\config\DESCRIPTORS`. The file layer refuses that
//! folder to every program, elevated or not (`access`, `Area::KernelOnly`),
//! so only the kernel reads or writes it. Objects are named by path
//! (upper case, as `object_acl` names them); a rename or move carries
//! what is kept for the object and below it, a delete forgets it, and an
//! object made where an old one was starts afresh (`object_acl`). Files
//! on other drives (a CD's folder) are kept in memory only.
//!
//! The file is text, one line per DACL, label or owner:
//!
//! ```text
//! OTW security descriptors 1
//! generation <n>
//! dacl  <F|K> <0|1 protected>[/<control>] <hex ACL or null> <path parts...>
//! label <F|K> <integrity RID> <policy> <path parts...>
//! owner <F|K> <SID> <path parts...>
//! end <lines before this one> <SHA-256 of the bytes before this line>
//! ```
//!
//! with fields and path parts separated by tabs (`%`, tab, CR and LF in a
//! part written `%25`, `%09`, `%0D`, `%0A`).
//!
//! A crash may stop a write at any byte, so a write never touches the file
//! it replaces: the whole table goes to `DESCRIPTORS.NEW`, flushed to the
//! disk, which is then renamed over `DESCRIPTORS`. The `end` line's count
//! and checksum tell a whole file from a torn one; of the two names, the
//! whole file with the higher generation is read. So a crash leaves the
//! last table written, or the one before it, never a mix; a table that is
//! not whole in either is reported and not used.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::path::{Path, PathBuf};

use super::object_acl::{Label, Object, Stored, Table};
use super::sha256;
use super::sid::Sid;

/// Where the table is kept, on drive C:.
pub const FILE: &str = "C:\\WINDOWS\\system32\\config\\DESCRIPTORS";
/// What a write goes to first.
pub const NEW: &str = "C:\\WINDOWS\\system32\\config\\DESCRIPTORS.NEW";

const HEAD: &str = "OTW security descriptors 1";

/// Whether `object` is kept on the drive: drive C:'s files and folders,
/// and registry keys (the registry is drive C:'s too).
pub fn persists(object: &Object) -> bool {
    match object {
        Object::File(parts) => parts.first().is_some_and(|d| d == "C:"),
        Object::Key(_) => true,
        Object::Kernel(_) => false,
    }
}

fn escape(part: &str) -> String {
    let mut out = String::with_capacity(part.len());
    for c in part.chars() {
        match c {
            '%' => out.push_str("%25"),
            '\t' => out.push_str("%09"),
            '\r' => out.push_str("%0D"),
            '\n' => out.push_str("%0A"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(part: &str) -> Option<String> {
    let mut out = String::with_capacity(part.len());
    let mut rest = part;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let code = rest.get(at + 1..at + 3)?;
        out.push(match code {
            "25" => '%',
            "09" => '\t',
            "0D" => '\r',
            "0A" => '\n',
            _ => return None,
        });
        rest = &rest[at + 3..];
    }
    out.push_str(rest);
    Some(out)
}

fn object_fields(object: &Object) -> Option<(&'static str, &[String])> {
    match object {
        Object::File(parts) => Some(("F", parts)),
        Object::Key(parts) => Some(("K", parts)),
        Object::Kernel(_) => None,
    }
}

/// The table's lines (what persists of it), sorted so that the same table
/// is the same text.
fn lines(table: &Table) -> Vec<String> {
    let path = |parts: &[String]| parts.iter().map(|p| escape(p)).collect::<Vec<_>>().join("\t");
    let mut lines = Vec::new();
    for (object, stored) in &table.stored {
        let Some((kind, parts)) = object_fields(object).filter(|_| persists(object)) else { continue };
        let dacl = stored.dacl.as_deref().map_or_else(|| "null".to_string(), sha256::hex);
        // `0` or `1` (protected) when its control is the usual one for
        // that, else `<0|1>/<control in hex>` (#452).
        let flags = if stored.control == super::object_acl::default_control(stored.protected) {
            u8::from(stored.protected).to_string()
        } else {
            format!("{}/{:x}", u8::from(stored.protected), stored.control)
        };
        lines.push(format!("dacl\t{kind}\t{flags}\t{dacl}\t{}", path(parts)));
    }
    for (object, label) in &table.labels {
        let Some((kind, parts)) = object_fields(object).filter(|_| persists(object)) else { continue };
        lines.push(format!("label\t{kind}\t{}\t{}\t{}", label.rid, label.policy, path(parts)));
    }
    for (object, owner) in &table.owners {
        let Some((kind, parts)) = object_fields(object).filter(|_| persists(object)) else { continue };
        lines.push(format!("owner\t{kind}\t{owner}\t{}", path(parts)));
    }
    lines.sort();
    lines
}

/// The file's text for `table`, written as generation `generation`.
pub fn format(table: &Table, generation: u64) -> String {
    let mut text = format!("{HEAD}\ngeneration {generation}\n");
    let lines = lines(table);
    for line in &lines {
        text.push_str(line);
        text.push('\n');
    }
    let sum = sha256::hex(&sha256::sha256(text.as_bytes()));
    text.push_str(&format!("end\t{}\t{sum}\n", lines.len() + 2));
    text
}

/// The table in a file's text and its generation; None for one that is
/// not whole (torn by a crash, changed by hand) or not this format.
pub fn parse(text: &str) -> Option<(Table, u64)> {
    let body_end = text.trim_end_matches('\n').rfind('\n')? + 1;
    let (body, end) = text.split_at(body_end);
    let mut end_fields = end.trim_end_matches('\n').split('\t');
    if end_fields.next()? != "end" {
        return None;
    }
    let count: usize = end_fields.next()?.parse().ok()?;
    let sum = end_fields.next()?;
    if !sha256::equal(sha256::hex(&sha256::sha256(body.as_bytes())).as_bytes(), sum.as_bytes()) || body.lines().count() != count {
        return None;
    }
    let mut lines = body.lines();
    if lines.next()? != HEAD {
        return None;
    }
    let generation: u64 = lines.next()?.strip_prefix("generation ")?.parse().ok()?;
    let mut table = Table::default();
    for line in lines {
        let fields: Vec<&str> = line.split('\t').collect();
        let (what, kind) = (*fields.first()?, *fields.get(1)?);
        let fixed = match what {
            "dacl" | "label" => 4,
            "owner" => 3,
            _ => return None,
        };
        let parts = fields.get(fixed..)?.iter().map(|p| unescape(p)).collect::<Option<Vec<String>>>()?;
        if parts.is_empty() {
            return None;
        }
        let object = match kind {
            "F" => Object::File(parts),
            "K" => Object::Key(parts),
            _ => return None,
        };
        match what {
            "dacl" => {
                let (protected, control) = match fields[2].split_once('/') {
                    Some((protected, control)) => (protected == "1", u16::from_str_radix(control, 16).ok()?),
                    None => (fields[2] == "1", super::object_acl::default_control(fields[2] == "1")),
                };
                let dacl = if fields[3] == "null" { None } else { Some(sha256::unhex(fields[3])?) };
                table.stored.insert(object, Stored { dacl, protected, control });
            }
            "label" => {
                table.labels.insert(object, Label { rid: fields[2].parse().ok()?, policy: fields[3].parse().ok()? });
            }
            _ => {
                table.owners.insert(object, Sid::parse(fields[2])?);
            }
        }
    }
    Some((table, generation))
}

/// The host files of [`FILE`] and [`NEW`] on the drive at `root`; None
/// when the drive is not there (a test's, removed: it is not made again,
/// #190).
fn files(root: &Path) -> Option<(PathBuf, PathBuf)> {
    if !root.is_dir() || crate::win32::crt::drive_root().as_path() != root {
        return None;
    }
    Some((crate::win32::crt::host_path(FILE.as_bytes())?, crate::win32::crt::host_path(NEW.as_bytes())?))
}

/// What the drive at `root` keeps (the running thread's drive C:), and its
/// generation: the whole one of [`FILE`] and [`NEW`] with the higher
/// generation; an empty table when there is none.
pub fn load(root: &Path) -> (Table, u64) {
    let Some((file, new)) = files(root) else {
        return (Table::default(), 0);
    };
    load_from(&file, &new)
}

/// [`load`] from the two files.
pub fn load_from(file: &Path, new: &Path) -> (Table, u64) {
    let read = |path: &Path| std::fs::read(path).ok().map(|bytes| (parse(&String::from_utf8_lossy(&bytes)), path.to_path_buf()));
    let found: Vec<_> = [read(file), read(new)].into_iter().flatten().collect();
    let best = found.iter().filter_map(|(table, _)| table.as_ref()).max_by_key(|(_, generation)| *generation).cloned();
    for (table, path) in &found {
        // A torn NEW is the write a crash stopped: the other one stands.
        if table.is_none() && path.as_path() == file {
            eprintln!("OTW: {} is not whole; {}", file.display(), if best.is_some() { "using the copy written next to it" } else { "no file or folder security descriptors kept" });
        }
    }
    best.unwrap_or_default()
}

/// Write `table` as generation `generation` to the drive at `root` (the
/// running thread's drive C:).
pub fn save(root: &Path, table: &Table, generation: u64) -> Result<(), String> {
    let (file, new) = files(root).ok_or("no drive C:")?;
    save_to(&file, &new, table, generation)
}

/// [`save`] to the two files: `new` written whole and flushed, then
/// renamed over `file`.
pub fn save_to(file: &Path, new: &Path, table: &Table, generation: u64) -> Result<(), String> {
    use std::io::Write;
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = format(table, generation);
    let mut out = std::fs::File::create(new).map_err(|e| e.to_string())?;
    out.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    out.sync_all().map_err(|e| e.to_string())?;
    drop(out);
    if std::fs::rename(new, file).is_err() {
        // A file system that does not replace on rename: the old one goes
        // first (NEW is whole, and is read if the rename does not happen).
        let _ = std::fs::remove_file(file);
        std::fs::rename(new, file).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::security::acl::{self, Ace, ACCESS_ALLOWED};

    fn sample() -> Table {
        let mut table = Table::default();
        let parts = |p: &str| p.split('\\').map(String::from).collect::<Vec<_>>();
        let admins = Sid::parse("S-1-5-32-544").unwrap();
        let dacl = acl::build(&[Ace::new(ACCESS_ALLOWED, 3, 0x1F_01FF, admins.clone())]);
        table.stored.insert(Object::File(parts("C:\\PROGRAMDATA\\VENDOR")), Stored { dacl: Some(dacl.clone()), protected: true, control: crate::win32::security::object_acl::default_control(true) });
        table.stored.insert(Object::File(parts("C:\\USERS\\BOB\\OPEN")), Stored { dacl: None, protected: false, control: crate::win32::security::object_acl::default_control(false) });
        table.stored.insert(Object::Key(parts("HKEY_LOCAL_MACHINE\\SOFTWARE\\ODD\tNAME%\nX")), Stored { dacl: Some(dacl.clone()), protected: false, control: crate::win32::security::object_acl::default_control(false) });
        // Made with a descriptor (#452): inherits nothing, not shown protected.
        table.stored.insert(Object::File(parts("C:\\OTW449\\INH\\EXPLICIT")), Stored { dacl: Some(dacl), protected: true, control: 0 });
        table.labels.insert(Object::File(parts("C:\\PROGRAMDATA\\VENDOR\\LOW")), Label { rid: 0x1000, policy: 1 });
        table.owners.insert(Object::File(parts("C:\\PROGRAMDATA\\VENDOR\\A FILE.TXT")), admins);
        table
    }

    #[test]
    fn a_table_is_written_and_read_back_whole() {
        let table = sample();
        let text = format(&table, 7);
        assert!(text.starts_with("OTW security descriptors 1\ngeneration 7\n"));
        assert_eq!(parse(&text), Some((table.clone(), 7)));
        assert_eq!(format(&table, 7), text, "the same table, the same text");
        // What is not drive C:'s, or a kernel object's, stays in memory.
        let mut more = table.clone();
        more.stored.insert(Object::File(vec!["D:".into(), "X".into()]), Stored { dacl: None, protected: false, control: crate::win32::security::object_acl::default_control(false) });
        more.stored.insert(Object::Kernel(9), Stored { dacl: None, protected: false, control: crate::win32::security::object_acl::default_control(false) });
        assert_eq!(parse(&format(&more, 7)), Some((table, 7)));
        assert_eq!(parse(&format(&Table::default(), 0)), Some((Table::default(), 0)));
    }

    #[test]
    fn a_torn_or_changed_file_is_not_read() {
        let text = format(&sample(), 3);
        // A crash stopped the write anywhere: never a table.
        for cut in (0..text.len()).step_by(7) {
            assert_eq!(parse(&text[..cut]), None, "cut at {cut}");
        }
        // A line taken out, or a byte changed.
        let without: String = text.lines().filter(|l| !l.starts_with("owner")).map(|l| format!("{l}\n")).collect();
        assert_eq!(parse(&without), None);
        assert_eq!(parse(&text.replacen("\t1\t", "\t0\t", 1)), None);
    }

    #[test]
    fn a_crash_while_writing_leaves_the_last_whole_table() {
        let dir = crate::win32::crt::TestDir::new("kept-crash");
        let (file, new) = (dir.join("DESCRIPTORS"), dir.join("DESCRIPTORS.NEW"));
        assert_eq!(load_from(&file, &new), (Table::default(), 0), "nothing yet");
        let first = sample();
        save_to(&file, &new, &first, 1).unwrap();
        assert!(!new.exists());
        assert_eq!(load_from(&file, &new), (first.clone(), 1));
        // The next write stopped part way through NEW: the first stands.
        let mut second = first.clone();
        second.owners.clear();
        let text = format(&second, 2);
        std::fs::write(&new, &text[..text.len() / 2]).unwrap();
        assert_eq!(load_from(&file, &new), (first.clone(), 1));
        // NEW written whole, the old file gone, the rename not done: NEW.
        std::fs::write(&new, &text).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(load_from(&file, &new), (second.clone(), 2));
        // Or both there: the later generation.
        save_to(&file, &new, &first, 1).unwrap();
        std::fs::write(&new, &text).unwrap();
        assert_eq!(load_from(&file, &new), (second.clone(), 2));
        // The file itself damaged, no NEW: nothing (and a word on stderr).
        std::fs::remove_file(&new).unwrap();
        std::fs::write(&file, "OTW security descriptors 1\ngeneration 4\ndacl\tF\t1\tnull\tC:\n").unwrap();
        assert_eq!(load_from(&file, &new), (Table::default(), 0));
    }
}
