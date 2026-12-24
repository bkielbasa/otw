//! AppSearch's locators: what a signature finds, as the `AppSearch` table
//! asks for it (#38).
//!
//! - `RegLocator`: a registry value; the raw value (Type 2), or the file
//!   or folder it names when that is there (0, 1); the 32-bit view unless
//!   msidbLocatorType64bit.
//! - `CompLocator`: an installed component's key path (#1876).
//! - `IniLocator`: an entry of an INI file in the Windows folder: the raw
//!   value (Type 2, without a `Signature` row), the file `Signature` names
//!   (in the folder the value names, or the file it names), or else the
//!   folder the value names (Type 0), or the one of the file it names (1).
//!   `Field` n takes the n-th of the value's comma-separated fields.
//! - `DrLocator`: a folder, or the file `Signature` names in it or in its
//!   subfolders down to `Depth`; `Path` is below the folder its `Parent`
//!   signature finds (any locator's), or a whole path, or one on the
//!   system drive.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;

use super::{long_name, with_slash, Session, System};
use crate::win32::msi::db::{Database, Record};
use crate::win32::profile;

/// How long a chain of DrLocator parents may be (a longer one loops).
const MOST_PARENTS: usize = 16;
/// The most folders one DrLocator search looks in.
const MOST_FOLDERS: usize = 4096;

/// The row of `table` for `signature`.
fn row<'a>(db: &'a Database, table: &str, signature: &str) -> Option<Record<'a>> {
    db.records(table).into_iter().find(|r| r.str("Signature_") == signature)
}

/// Whether a path is a whole one (`C:\...`, `\\server\...`).
fn is_full(path: &str) -> bool {
    let bytes = path.as_bytes();
    (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':') || path.starts_with("\\\\")
}

/// The folder part of a file's path, with its backslash.
fn folder_of(path: &str) -> Option<String> {
    path.rsplit_once('\\').map(|(dir, _)| format!("{dir}\\"))
}

impl Session {
    /// The file `signature` names in the `Signature` table (its long name),
    /// if it names one: then a search is for that file.
    fn signature_file(&self, signature: &str) -> Option<String> {
        let db = self.db.clone();
        let file = db.records("Signature").into_iter().find(|r| r.str("Signature") == signature)?;
        Some(long_name(file.str("FileName")).to_string()).filter(|name| !name.is_empty())
    }

    /// What `signature` finds; `hops`: DrLocator parents followed to here.
    pub(super) fn locate(&self, sys: &mut dyn System, signature: &str, hops: usize) -> Option<String> {
        let db = self.db.clone();
        if let Some(locator) = row(&db, "RegLocator", signature) {
            return self.registry_search(sys, &locator);
        }
        if let Some(locator) = row(&db, "CompLocator", signature) {
            // A file (Type 1, the default) or a folder (0).
            return self.component_search(sys, locator.str("ComponentId"), locator.int("Type").unwrap_or(1), signature);
        }
        if let Some(locator) = row(&db, "IniLocator", signature) {
            return self.ini_search(sys, &locator, signature);
        }
        // DrLocator's key is (Signature_, Parent, Path): a signature may
        // have several rows, each tried.
        let rows: Vec<(String, String, i32)> = db
            .records("DrLocator")
            .into_iter()
            .filter(|r| r.str("Signature_") == signature)
            .map(|r| (r.str("Parent").to_string(), r.str("Path").to_string(), r.int("Depth").unwrap_or(0)))
            .collect();
        rows.into_iter().find_map(|(parent, path, depth)| self.directory_search(sys, signature, &parent, &path, depth, hops))
    }

    fn registry_search(&self, sys: &mut dyn System, locator: &Record<'_>) -> Option<String> {
        let root = match locator.int("Root") {
            Some(0) => "HKEY_CLASSES_ROOT",
            Some(1) => "HKEY_CURRENT_USER",
            Some(3) => "HKEY_USERS",
            _ => "HKEY_LOCAL_MACHINE",
        };
        let key = format!("{root}\\{}", self.format(locator.str("Key")));
        let name = self.format(locator.str("Name"));
        // Type 2: the raw value; 0 a folder, 1 a file it names.
        let kind = locator.int("Type").unwrap_or(0) & 0x0F;
        // msidbLocatorType64bit: the 64-bit view; else the 32-bit one, then
        // (a key from before OTW kept the views apart) the 64-bit one.
        let views = if locator.int("Type").unwrap_or(0) & 0x10 != 0 {
            vec![key]
        } else {
            let mut views = vec![crate::win32::registry::wow64_key(&key)];
            if views[0] != key {
                views.push(key);
            }
            views
        };
        let value = views.iter().find_map(|key| sys.reg_string(key, &name))?;
        match kind {
            2 => Some(value),
            _ => {
                let path = value.trim_matches('"').to_string();
                sys.exists(&path).then_some(path)
            }
        }
    }

    /// An IniLocator search (see the module's notes).
    fn ini_search(&self, sys: &mut dyn System, locator: &Record<'_>, signature: &str) -> Option<String> {
        let path = format!("{}{}", with_slash(&self.prop("WindowsFolder")), long_name(locator.str("FileName")));
        let raw = sys.read(&path)?;
        let mut value = profile::value_in(&raw, locator.str("Section"), locator.str("Key"))?;
        let field = locator.int("Field").unwrap_or(0);
        if field > 0 {
            value = value.split(',').nth(field as usize - 1)?.trim().to_string();
        }
        if value.is_empty() {
            return None;
        }
        let kind = locator.int("Type").unwrap_or(1) & 0x0F;
        if let Some(file) = self.signature_file(signature) {
            // The value names the file, or its folder.
            let named = value.trim_end_matches('\\').rsplit('\\').next().is_some_and(|last| last.eq_ignore_ascii_case(&file));
            let path = if named { value.clone() } else { format!("{}{file}", with_slash(&value)) };
            return sys.exists(&path).then_some(path);
        }
        match kind {
            2 => Some(value),
            0 => sys.exists(value.trim_end_matches('\\')).then(|| with_slash(&value)),
            _ => sys.exists(&value).then(|| folder_of(&value)).flatten(),
        }
    }

    /// A DrLocator row's search (see the module's notes).
    fn directory_search(&self, sys: &mut dyn System, signature: &str, parent: &str, path: &str, depth: i32, hops: usize) -> Option<String> {
        let path = self.format(path);
        let base = if !parent.is_empty() {
            if hops >= MOST_PARENTS {
                return None;
            }
            let found = self.locate(sys, parent, hops + 1)?;
            // A parent that finds a file stands for its folder.
            let folder = if found.ends_with('\\') {
                found
            } else if self.signature_file(parent).is_some() {
                folder_of(&found)?
            } else {
                with_slash(&found)
            };
            match path.as_str() {
                "" => folder,
                path if is_full(path) => with_slash(path),
                path => format!("{folder}{}", with_slash(path.trim_start_matches('\\'))),
            }
        } else if is_full(&path) {
            with_slash(&path)
        } else {
            // Not a whole path and no parent: Windows looks on every fixed
            // drive; OTW has its system drive.
            let drive = self.prop("WindowsVolume");
            let drive = if drive.is_empty() { "C:\\".to_string() } else { with_slash(&drive) };
            format!("{drive}{}", with_slash(path.trim_start_matches('\\')))
        };
        match self.signature_file(signature) {
            Some(file) => find_below(sys, &base, &file, depth.max(0) as usize),
            None => sys.exists(base.trim_end_matches('\\')).then_some(base),
        }
    }
}

/// `file` in `folder` or in its subfolders down to `depth` levels below,
/// the shallowest first.
fn find_below(sys: &mut dyn System, folder: &str, file: &str, depth: usize) -> Option<String> {
    let mut queue = VecDeque::from([(with_slash(folder), 0usize)]);
    let mut looked = 0;
    while let Some((dir, level)) = queue.pop_front() {
        looked += 1;
        if looked > MOST_FOLDERS {
            return None;
        }
        let path = format!("{dir}{file}");
        if sys.exists(&path) {
            return Some(path);
        }
        if level < depth {
            for sub in sys.list_dirs(&dir) {
                queue.push_back((format!("{dir}{sub}\\"), level + 1));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use crate::win32::msi::{
        db::{self, Database, Value},
        engine::*,
        testing::{self, i, s, MemSystem, PRODUCT},
    };

    /// A package whose AppSearch sets FOUND from `signature`, with the
    /// locator tables `extra` adds.
    fn searching(extra: impl FnOnce(&mut testing::Tables)) -> Vec<u8> {
        testing::package_with(PRODUCT, "1.0", true, true, |tables, _| {
            tables.push(("AppSearch", vec![db::string_column("Property", true, false), db::string_column("Signature_", true, false)], vec![vec![s("FOUND"), s("Sig")]]));
            extra(tables);
        })
    }

    fn found(sys: &mut MemSystem, package: Vec<u8>) -> String {
        let mut system = testing::system();
        system.push(("WindowsVolume".into(), "C:\\".into()));
        let mut session = Session::new(Database::open(package).unwrap(), "C:\\pkg\\test.msi", &system, &[]);
        assert_eq!(run(&mut session, sys), ERROR_SUCCESS, "{:#?}", session.log);
        session.prop("FOUND")
    }

    fn ini_locator(field: Option<i32>, kind: Option<i32>) -> testing::Tables {
        let int = |v: Option<i32>| v.map_or(Value::Null, i);
        vec![(
            "IniLocator",
            vec![
                db::string_column("Signature_", true, false),
                db::string_column("FileName", false, false),
                db::string_column("Section", false, false),
                db::string_column("Key", false, false),
                db::int_column("Field", 2, false, true),
                db::int_column("Type", 2, false, true),
            ],
            vec![vec![s("Sig"), s("APP~1.INI|app.ini"), s("Paths"), s("Home"), int(field), int(kind)]],
        )]
    }

    fn signature(file: &str) -> testing::Tables {
        vec![("Signature", vec![db::string_column("Signature", true, false), db::string_column("FileName", false, false)], vec![vec![s("Sig"), s(file)]])]
    }

    fn with_ini(value: &str) -> MemSystem {
        let mut sys = MemSystem::default();
        sys.files.insert("c:\\windows\\app.ini".into(), format!("[Paths]\r\nHome={value}\r\n").into_bytes());
        sys.files.insert("c:\\old app\\bin\\app.exe".into(), b"MZ".to_vec());
        sys.dirs.extend(["c:\\old app".to_string(), "c:\\old app\\bin".to_string()]);
        sys
    }

    #[test]
    fn ini_locator_finds_a_raw_value_a_field_a_folder_and_a_file() {
        // Type 2 without a Signature row: the value itself.
        let package = searching(|t| t.extend(ini_locator(None, Some(2))));
        assert_eq!(found(&mut with_ini("C:\\Old App\\bin,x,y"), package), "C:\\Old App\\bin,x,y");
        // Field 2 of its comma-separated fields.
        let package = searching(|t| t.extend(ini_locator(Some(2), Some(2))));
        assert_eq!(found(&mut with_ini("a, b ,c"), package), "b");
        // Type 0: the folder it names, if it is there.
        let package = searching(|t| t.extend(ini_locator(None, Some(0))));
        assert_eq!(found(&mut with_ini("C:\\Old App\\bin"), package.clone()), "C:\\Old App\\bin\\");
        assert_eq!(found(&mut with_ini("C:\\Gone"), package), "");
        // Type 1 (the default): the folder of the file it names.
        let package = searching(|t| t.extend(ini_locator(None, None)));
        assert_eq!(found(&mut with_ini("C:\\Old App\\bin\\app.exe"), package), "C:\\Old App\\bin\\");
        // A Signature row: that file, in the folder named or named itself.
        let package = searching(|t| {
            t.extend(ini_locator(None, None));
            t.extend(signature("APP.EXE|app.exe"));
        });
        assert_eq!(found(&mut with_ini("C:\\Old App\\bin"), package.clone()), "C:\\Old App\\bin\\app.exe");
        assert_eq!(found(&mut with_ini("C:\\Old App\\bin\\app.exe"), package.clone()), "C:\\Old App\\bin\\app.exe");
        assert_eq!(found(&mut with_ini("C:\\Old App"), package.clone()), "");
        // No such INI file, section or key: nothing.
        assert_eq!(found(&mut MemSystem::default(), package), "");
    }

    fn dr_locator(rows: Vec<Vec<Value>>) -> testing::Tables {
        vec![(
            "DrLocator",
            vec![
                db::string_column("Signature_", true, false),
                db::string_column("Parent", true, true),
                db::string_column("Path", true, true),
                db::int_column("Depth", 2, false, true),
            ],
            rows,
        )]
    }

    #[test]
    fn dr_locator_searches_below_its_parent_to_its_depth() {
        let mut sys = with_ini("C:\\Old App");
        // A folder by its whole path; a relative one is on the system drive.
        let package = searching(|t| t.extend(dr_locator(vec![vec![s("Sig"), s(""), s("C:\\Old App"), Value::Null]])));
        assert_eq!(found(&mut sys, package), "C:\\Old App\\");
        let package = searching(|t| t.extend(dr_locator(vec![vec![s("Sig"), s(""), s("Old App\\bin"), Value::Null]])));
        assert_eq!(found(&mut sys, package), "C:\\Old App\\bin\\");
        // A file: only in the folder itself at depth 0, in bin at depth 1.
        for (depth, expected) in [(0, ""), (1, "C:\\Old App\\bin\\app.exe")] {
            let package = searching(|t| {
                t.extend(dr_locator(vec![vec![s("Sig"), s(""), s("C:\\Old App"), i(depth)]]));
                t.extend(signature("app.exe"));
            });
            assert_eq!(found(&mut sys, package), expected, "depth {depth}");
        }
        // Below the folder another signature (an IniLocator's) finds.
        let package = searching(|t| {
            t.extend(ini_locator(None, Some(0)).into_iter().map(|(name, columns, mut rows)| {
                rows[0][0] = s("Root");
                (name, columns, rows)
            }));
            t.extend(dr_locator(vec![vec![s("Sig"), s("Root"), s("bin"), Value::Null]]));
            t.extend(signature("app.exe"));
        });
        assert_eq!(found(&mut sys, package), "C:\\Old App\\bin\\app.exe");
        // A parent that loops finds nothing.
        let package = searching(|t| t.extend(dr_locator(vec![vec![s("Sig"), s("Sig"), s("bin"), Value::Null]])));
        assert_eq!(found(&mut sys, package), "");
    }
}
