//! INI files (#38): WriteIniValues writes the `IniFile` table's entries of
//! components being installed; RemoveIniValues deletes the `RemoveIniFile`
//! table's entries of components being installed and takes out what
//! WriteIniValues wrote for components being removed, as Microsoft
//! documents both tables and actions.
//!
//! An entry is edited as WritePrivateProfileString edits it (OTW's
//! `profile`, measured, #431): `Key=Value` in its `[Section]`, the rest of
//! the file kept. The file is in the folder its `DirProperty` names, or in
//! the Windows folder. Each file written is remembered, so a failed
//! install puts it back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{long_name, with_slash, Request, Session, System};
use crate::win32::msi::db::Record;
use crate::win32::profile;

/// msidbIniFileAction*: what a row does to its entry.
const ADD_LINE: i32 = 0;
const CREATE_LINE: i32 = 1;
const REMOVE_LINE: i32 = 2;
const ADD_TAG: i32 = 3;
const REMOVE_TAG: i32 = 4;

/// An IniFile or RemoveIniFile row, formatted.
struct Entry {
    folder: String,
    file: String,
    section: String,
    key: String,
    value: String,
}

/// An entry's comma-separated values (its tags).
fn tags(value: &str) -> Vec<&str> {
    value.split(',').map(str::trim).filter(|tag| !tag.is_empty()).collect()
}

/// What `action` makes of an entry whose value is `current`: None to leave
/// it, Some(None) to delete it, Some(Some) its new value.
fn edit(action: i32, current: Option<&str>, value: &str) -> Option<Option<String>> {
    match action {
        ADD_LINE => Some(Some(value.to_string())),
        CREATE_LINE => current.is_none().then(|| Some(value.to_string())),
        REMOVE_LINE => current.map(|_| None),
        ADD_TAG => {
            let mut list = current.map(tags).unwrap_or_default();
            if list.iter().any(|tag| tag.eq_ignore_ascii_case(value)) {
                return None;
            }
            list.push(value);
            Some(Some(list.join(",")))
        }
        REMOVE_TAG => {
            let list = tags(current?);
            let rest: Vec<&str> = list.iter().copied().filter(|tag| !tag.eq_ignore_ascii_case(value)).collect();
            if rest.len() == list.len() {
                return None;
            }
            Some((!rest.is_empty()).then(|| rest.join(",")))
        }
        _ => None,
    }
}

impl Session {
    /// A row's entry, if its component is to be `wanted`.
    fn ini_entry(&self, record: &Record<'_>, wanted: Request) -> Option<Entry> {
        if !self.components.get(record.str("Component_")).is_some_and(|c| c.request == wanted) {
            return None;
        }
        let folder = match record.str("DirProperty") {
            "" => self.prop("WindowsFolder"),
            property => self.dirs.get(property).cloned().or_else(|| self.props.get(property).cloned()).filter(|f| !f.is_empty())?,
        };
        Some(Entry {
            folder: with_slash(&folder),
            file: long_name(record.str("FileName")).to_string(),
            section: self.format(record.str("Section")),
            key: self.format(record.str("Key")),
            value: self.format(record.str("Value")),
        })
    }

    /// Do `action` to `entry`'s file.
    fn edit_ini(&mut self, sys: &mut dyn System, entry: &Entry, action: i32) -> Result<(), u32> {
        let path = format!("{}{}", entry.folder, entry.file);
        let raw = sys.read(&path);
        let current = raw.as_deref().and_then(|raw| profile::value_in(raw, &entry.section, &entry.key));
        let Some(new) = edit(action, current.as_deref(), &entry.value) else { return Ok(()) };
        // Nothing to delete from a file that is not there.
        if new.is_none() && raw.is_none() {
            return Ok(());
        }
        // Removing a section's last value removes the section.
        let edited = profile::edited(raw.as_deref().unwrap_or_default(), &entry.section, &entry.key, new.as_deref(), new.is_none());
        self.messages.push(super::Message::ActionData(format!("File: {}, Section: {}, Key: {}, Value: {}", entry.file, entry.section, entry.key, new.as_deref().unwrap_or(""))));
        self.make_dir(sys, &entry.folder);
        self.write_file(sys, &path, &edited)?;
        self.note(format!("{}: {path} [{}] {}={}", if new.is_some() { "WriteIniValues" } else { "RemoveIniValues" }, entry.section, entry.key, new.unwrap_or_default()));
        Ok(())
    }

    pub(super) fn write_ini(&mut self, sys: &mut dyn System) -> Result<(), u32> {
        let db = self.db.clone();
        for record in db.records("IniFile") {
            let action = record.int("Action").unwrap_or(ADD_LINE);
            if let (true, Some(entry)) = (matches!(action, ADD_LINE | CREATE_LINE | ADD_TAG), self.ini_entry(&record, Request::Local)) {
                self.edit_ini(sys, &entry, action)?;
            }
        }
        Ok(())
    }

    pub(super) fn remove_ini(&mut self, sys: &mut dyn System) -> Result<(), u32> {
        let db = self.db.clone();
        for record in db.records("RemoveIniFile") {
            let action = record.int("Action").unwrap_or(REMOVE_LINE);
            if let (true, Some(entry)) = (matches!(action, REMOVE_LINE | REMOVE_TAG), self.ini_entry(&record, Request::Local)) {
                self.edit_ini(sys, &entry, action)?;
            }
        }
        // What WriteIniValues wrote for a component going away: its line,
        // or its tag.
        for record in db.records("IniFile") {
            let undo = if record.int("Action") == Some(ADD_TAG) { REMOVE_TAG } else { REMOVE_LINE };
            if let Some(entry) = self.ini_entry(&record, Request::Absent) {
                self.edit_ini(sys, &entry, undo)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::{edit, ADD_LINE, ADD_TAG, CREATE_LINE, REMOVE_LINE, REMOVE_TAG};
    use crate::win32::msi::{
        db::{self, Database},
        engine::*,
        products,
        testing::{self, i, s, MemSystem, PRODUCT},
    };

    #[test]
    fn each_action_edits_the_entry_as_documented() {
        assert_eq!(edit(ADD_LINE, Some("old"), "new"), Some(Some("new".into())));
        assert_eq!(edit(CREATE_LINE, Some("old"), "new"), None);
        assert_eq!(edit(CREATE_LINE, None, "new"), Some(Some("new".into())));
        assert_eq!(edit(ADD_TAG, None, "a"), Some(Some("a".into())));
        assert_eq!(edit(ADD_TAG, Some("a,b"), "c"), Some(Some("a,b,c".into())));
        assert_eq!(edit(ADD_TAG, Some("a,B"), "b"), None);
        assert_eq!(edit(REMOVE_LINE, Some("x"), ""), Some(None));
        assert_eq!(edit(REMOVE_LINE, None, ""), None);
        assert_eq!(edit(REMOVE_TAG, Some("a,b,c"), "b"), Some(Some("a,c".into())));
        assert_eq!(edit(REMOVE_TAG, Some("b"), "b"), Some(None));
        assert_eq!(edit(REMOVE_TAG, Some("a"), "b"), None);
    }

    const INI: &str = "c:\\test app\\app.ini";
    const WIN_INI: &str = "c:\\windows\\win.ini";

    /// The test package with INI entries for its Main feature's component
    /// `Keys` (`APPDIR`'s app.ini, and win.ini in the Windows folder), and
    /// a RemoveIniFile row deleting an older entry.
    fn ini_package() -> Vec<u8> {
        ini_package_with(|_| {})
    }

    /// [`ini_package`], with what `more` changes.
    fn ini_package_with(more: impl FnOnce(&mut testing::Tables)) -> Vec<u8> {
        let columns = |name: &'static str, nullable_value: bool| {
            vec![
                db::string_column(name, true, false),
                db::string_column("FileName", false, false),
                db::string_column("DirProperty", false, true),
                db::string_column("Section", false, false),
                db::string_column("Key", false, false),
                db::string_column("Value", false, nullable_value),
                db::int_column("Action", 2, false, false),
                db::string_column("Component_", false, false),
            ]
        };
        testing::package_with(PRODUCT, "2.5", true, true, |tables, _| {
            for (name, _, rows) in tables.iter_mut() {
                if *name == "InstallExecuteSequence" {
                    rows.extend([vec![s("RemoveIniValues"), s(""), i(3100)], vec![s("WriteIniValues"), s(""), i(5100)]]);
                }
            }
            tables.push((
                "IniFile",
                columns("IniFile", false),
                vec![
                    vec![s("Home"), s("APP~1.INI|app.ini"), s("APPDIR"), s("Paths"), s("Home"), s("[APPDIR]"), i(0), s("Keys")],
                    vec![s("Version"), s("app.ini"), s("APPDIR"), s("Paths"), s("Version"), s("[ProductVersion]"), i(1), s("Keys")],
                    vec![s("Tag"), s("win.ini"), s(""), s("Extensions"), s("tst"), s("test"), i(3), s("Keys")],
                ],
            ));
            tables.push((
                "RemoveIniFile",
                columns("RemoveIniFile", true),
                vec![vec![s("Old"), s("app.ini"), s("APPDIR"), s("Paths"), s("Legacy"), s(""), i(2), s("Keys")]],
            ));
            more(tables);
        })
    }

    fn text(sys: &MemSystem, path: &str) -> String {
        sys.file(path).map(|d| String::from_utf8_lossy(d).into_owned()).unwrap_or_default()
    }

    #[test]
    fn ini_entries_are_written_on_install_and_taken_out_on_removal() {
        let mut sys = MemSystem::default();
        sys.files.insert(INI.into(), b"[Paths]\r\nVersion=1.0\r\nLegacy=yes\r\n".to_vec());
        sys.files.insert(WIN_INI.into(), b"[Extensions]\r\ntst=other\r\n".to_vec());
        sys.files.insert("c:\\windows\\installer\\i.msi".into(), ini_package());
        let command = [("OTW_LocalPackage".to_string(), "C:\\WINDOWS\\Installer\\i.msi".to_string())];
        let mut session = Session::new(Database::open(ini_package()).unwrap(), "C:\\pkg\\test.msi", &testing::system(), &command);
        assert_eq!(run(&mut session, &mut sys), ERROR_SUCCESS, "{:#?}", session.log);
        // Home set, Version (CreateLine) kept as it was, Legacy removed; a
        // tag added to win.ini's entry.
        assert_eq!(text(&sys, INI), "[Paths]\r\nVersion=1.0\r\nHome=C:\\Test App\\\r\n");
        assert_eq!(text(&sys, WIN_INI), "[Extensions]\r\ntst=other,test\r\n");
        // Removal takes out the lines and the tag it wrote: the section
        // with its last value.
        assert_eq!(uninstall(&mut sys, PRODUCT, &testing::system()), ERROR_SUCCESS);
        assert!(!products::is_installed(&mut sys, PRODUCT));
        assert_eq!(text(&sys, INI), "");
        assert_eq!(text(&sys, WIN_INI), "[Extensions]\r\ntst=other\r\n");
    }

    #[test]
    fn a_failed_install_puts_the_ini_files_back() {
        let mut sys = MemSystem::default();
        sys.files.insert(INI.into(), b"[Paths]\r\nLegacy=yes\r\n".to_vec());
        // An error action (type 19) after WriteIniValues stops the install.
        let package = ini_package_with(|tables| {
            for (name, _, rows) in tables.iter_mut() {
                match *name {
                    "InstallExecuteSequence" => rows.push(vec![s("Stop"), s(""), i(5200)]),
                    "CustomAction" => rows.push(vec![s("Stop"), i(19), s(""), s("Stopped.")]),
                    _ => {}
                }
            }
        });
        let mut session = Session::new(Database::open(package).unwrap(), "C:\\pkg\\test.msi", &testing::system(), &[]);
        assert_eq!(run(&mut session, &mut sys), ERROR_INSTALL_FAILURE);
        assert_eq!(text(&sys, INI), "[Paths]\r\nLegacy=yes\r\n");
        assert!(sys.file(WIN_INI).is_none());
    }
}
