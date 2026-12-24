//! Files the package moves, copies or registers (#38), as Microsoft
//! documents the tables and their actions:
//!
//! - MoveFiles (`MoveFile`): files already on the machine, of a component
//!   being installed, copied (Options 0) or moved (1) to a folder; a
//!   `SourceName` with wildcards takes every file it matches (each keeps
//!   its name), none makes `SourceFolder` the file's own path.
//! - RemoveDuplicateFiles (`DuplicateFile`): the copies DuplicateFiles
//!   made, of components being removed.
//! - RegisterFonts / UnregisterFonts (`Font`): a font in the registry's
//!   font list, `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts`,
//!   by its title: its file name when it is in the fonts folder, else its
//!   path. (A row without a title, which Windows reads from the font file,
//!   is not registered yet.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{long_name, with_slash, Request, Session, System, REG_SZ};
use crate::win32::msi::db::Record;

const FONTS: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts";

/// msidbMoveFileOptionsMove.
const MOVE: i32 = 1;

impl Session {
    /// The folder a property (a directory's, or one AppSearch set) names.
    fn folder_named(&self, property: &str) -> Option<String> {
        self.dirs.get(property).cloned().or_else(|| self.props.get(property).cloned()).filter(|f| !f.is_empty())
    }

    fn component_is(&self, component: &str, request: Request) -> bool {
        self.components.get(component).is_some_and(|c| c.request == request)
    }

    pub(super) fn move_files(&mut self, sys: &mut dyn System) -> Result<(), u32> {
        let db = self.db.clone();
        for record in db.records("MoveFile") {
            if !self.component_is(record.str("Component_"), Request::Local) {
                continue;
            }
            let Some(dest) = self.folder_named(record.str("DestFolder")).map(|d| with_slash(&d)) else { continue };
            let Some(source) = self.folder_named(record.str("SourceFolder")) else { continue };
            let pattern = record.str("SourceName");
            let wildcard = pattern.contains(['*', '?']);
            // (path, name) of each file to take.
            let files: Vec<(String, String)> = if pattern.is_empty() {
                let path = source.trim_end_matches('\\').to_string();
                let name = path.rsplit('\\').next().unwrap_or_default().to_string();
                vec![(path, name)]
            } else if wildcard {
                let folder = with_slash(&source);
                sys.list(&folder, pattern).into_iter().map(|name| (format!("{folder}{name}"), name)).collect()
            } else {
                vec![(format!("{}{pattern}", with_slash(&source)), pattern.to_string())]
            };
            let rename = long_name(record.str("DestName"));
            let moving = record.int("Options").unwrap_or(0) & MOVE != 0;
            for (path, name) in files {
                let Some(data) = sys.read(&path) else { continue };
                let target = format!("{dest}{}", if wildcard || rename.is_empty() { name.as_str() } else { rename });
                if target.eq_ignore_ascii_case(&path) {
                    continue;
                }
                self.make_dir(sys, &dest);
                self.write_file(sys, &target, &data)?;
                if moving {
                    self.delete_file(sys, &path);
                }
                self.note(format!("MoveFiles: {path} {} {target}", if moving { "moved to" } else { "copied to" }));
            }
        }
        Ok(())
    }

    /// A DuplicateFile row's file and where its copy goes.
    pub(super) fn duplicate_of(&self, record: &Record<'_>) -> Option<(String, String)> {
        let source = self.file_path(record.str("File_"))?;
        let dir = match record.str("DestFolder") {
            "" => source.rsplit_once('\\').map(|(d, _)| format!("{d}\\")).unwrap_or_default(),
            folder => self.folder_named(folder).unwrap_or_default(),
        };
        let name = match long_name(record.str("DestName")) {
            "" => source.rsplit('\\').next().unwrap_or("").to_string(),
            name => name.to_string(),
        };
        Some((source, format!("{}{name}", with_slash(&dir))))
    }

    pub(super) fn remove_duplicates(&mut self, sys: &mut dyn System) {
        let db = self.db.clone();
        for record in db.records("DuplicateFile") {
            if !self.component_is(record.str("Component_"), Request::Absent) {
                continue;
            }
            if let Some((_, copy)) = self.duplicate_of(&record) {
                self.delete_file(sys, &copy);
                self.note(format!("RemoveDuplicateFiles: {copy}"));
            }
        }
    }

    /// RegisterFonts (`unregister` false) or UnregisterFonts.
    pub(super) fn fonts(&mut self, sys: &mut dyn System, unregister: bool) {
        let fonts_folder = with_slash(&self.prop("FontsFolder"));
        let db = self.db.clone();
        for record in db.records("Font") {
            let file = record.str("File_");
            let Some(path) = self.file_path(file) else { continue };
            let component = self.files.get().and_then(|files| files.get(file)).map(|(component, _)| component.clone()).unwrap_or_default();
            let wanted = if unregister { Request::Absent } else { Request::Local };
            if !self.component_is(&component, wanted) {
                continue;
            }
            let title = record.str("FontTitle");
            if title.is_empty() {
                self.note(format!("RegisterFonts: {path} has no FontTitle; not registered"));
                continue;
            }
            if unregister {
                self.delete_value(sys, FONTS, title);
                continue;
            }
            let in_fonts = (fonts_folder.len() > 1)
                .then(|| path.get(..fonts_folder.len()).filter(|folder| folder.eq_ignore_ascii_case(&fonts_folder)).and(path.get(fonts_folder.len()..)))
                .flatten()
                .filter(|name| !name.is_empty() && !name.contains('\\'));
            let data = in_fonts.map_or_else(|| path.clone(), str::to_string);
            self.note(format!("RegisterFonts: {title} = {data}"));
            self.set_value(sys, FONTS, title, REG_SZ, data.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::FONTS;
    use crate::win32::msi::{
        db::{self, Database, Value},
        engine::*,
        testing::{self, i, s, MemSystem, PRODUCT},
    };

    fn install(sys: &mut MemSystem, package: Vec<u8>) -> u32 {
        sys.files.insert("c:\\windows\\installer\\m.msi".into(), package.clone());
        let mut system = testing::system();
        system.push(("FontsFolder".into(), "C:\\WINDOWS\\Fonts\\".into()));
        let command = [("OTW_LocalPackage".to_string(), "C:\\WINDOWS\\Installer\\m.msi".to_string()), ("OLDDIR".to_string(), "C:\\Old\\".to_string())];
        let mut session = Session::new(Database::open(package).unwrap(), "C:\\pkg\\test.msi", &system, &command);
        let result = run(&mut session, sys);
        assert_eq!(result, ERROR_SUCCESS, "{:#?}", session.log);
        result
    }

    fn sequence(tables: &mut testing::Tables, actions: &[(&str, i32)]) {
        for (name, _, rows) in tables.iter_mut() {
            if *name == "InstallExecuteSequence" {
                rows.extend(actions.iter().map(|(a, n)| vec![s(a), s(""), i(*n)]));
            }
        }
    }

    fn move_package(rows: Vec<Vec<Value>>) -> Vec<u8> {
        testing::package_with(PRODUCT, "1.0", true, true, |tables, _| {
            sequence(tables, &[("MoveFiles", 3800)]);
            tables.push((
                "MoveFile",
                vec![
                    db::string_column("FileKey", true, false),
                    db::string_column("Component_", false, false),
                    db::string_column("SourceName", false, true),
                    db::string_column("DestName", false, true),
                    db::string_column("SourceFolder", false, true),
                    db::string_column("DestFolder", false, false),
                    db::int_column("Options", 2, false, false),
                ],
                rows,
            ));
        })
    }

    fn old_files() -> MemSystem {
        let mut sys = MemSystem::default();
        for name in ["a.cfg", "b.cfg", "notes.txt"] {
            sys.files.insert(format!("c:\\old\\{name}"), name.as_bytes().to_vec());
        }
        sys
    }

    #[test]
    fn move_files_copies_or_moves_what_its_rows_match() {
        // Wildcards: each match keeps its name (DestName is not used); moved.
        let mut sys = old_files();
        install(&mut sys, move_package(vec![vec![s("Cfg"), s("Keys"), s("*.cfg"), s("x.cfg"), s("OLDDIR"), s("APPDIR"), i(1)]]));
        assert_eq!(sys.file("C:\\Test App\\a.cfg").map(|d| d.as_slice()), Some(&b"a.cfg"[..]));
        assert!(sys.file("C:\\Test App\\b.cfg").is_some() && sys.file("C:\\Test App\\x.cfg").is_none());
        assert!(sys.file("C:\\Old\\a.cfg").is_none() && sys.file("C:\\Old\\notes.txt").is_some());
        // A name, renamed, copied; a component not installed moves nothing.
        let mut sys = old_files();
        install(
            &mut sys,
            move_package(vec![
                vec![s("Notes"), s("Keys"), s("notes.txt"), s("README|readme.txt"), s("OLDDIR"), s("APPDIR"), i(0)],
                vec![s("Never"), s("Chosen"), s("a.cfg"), s(""), s("OLDDIR"), s("APPDIR"), i(1)],
            ]),
        );
        assert!(sys.file("C:\\Test App\\readme.txt").is_some() && sys.file("C:\\Old\\notes.txt").is_some());
        assert!(sys.file("C:\\Test App\\a.cfg").is_none() && sys.file("C:\\Old\\a.cfg").is_some());
    }

    #[test]
    fn duplicates_and_fonts_are_registered_and_removed_with_their_components() {
        let package = testing::package_with(PRODUCT, "1.0", true, true, |tables, _| {
            sequence(tables, &[("RemoveDuplicateFiles", 3400), ("UnregisterFonts", 3450), ("DuplicateFiles", 4100), ("RegisterFonts", 5300)]);
            tables.push((
                "DuplicateFile",
                vec![
                    db::string_column("FileKey", true, false),
                    db::string_column("Component_", false, false),
                    db::string_column("File_", false, false),
                    db::string_column("DestName", false, true),
                    db::string_column("DestFolder", false, true),
                ],
                vec![vec![s("Copy"), s("Runtime"), s("runtime.dll"), s("copy.dll"), s("")]],
            ));
            tables.push(("Font", vec![db::string_column("File_", true, false), db::string_column("FontTitle", false, true)], vec![vec![s("runtime.dll"), s("Test Sans (TrueType)")]]));
        });
        let mut sys = MemSystem::default();
        install(&mut sys, package);
        assert!(sys.file("C:\\WINDOWS\\SYSTEM\\copy.dll").is_some());
        // Not in the fonts folder: its whole path.
        assert_eq!(sys.value(FONTS, "Test Sans (TrueType)"), Some(&(REG_SZ, b"C:\\WINDOWS\\SYSTEM\\runtime.dll".to_vec())));
        assert_eq!(uninstall(&mut sys, PRODUCT, &testing::system()), ERROR_SUCCESS);
        assert!(sys.file("C:\\WINDOWS\\SYSTEM\\copy.dll").is_none());
        assert!(sys.value(FONTS, "Test Sans (TrueType)").is_none());
    }
}
