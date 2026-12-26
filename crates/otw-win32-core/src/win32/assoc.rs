//! File associations: which program opens a file, as Windows decides it.
//!
//! The user's classes (`HKEY_CURRENT_USER\Software\Classes`) come over the
//! machine's (`HKEY_LOCAL_MACHINE\SOFTWARE\Classes`, which is
//! `HKEY_CLASSES_ROOT`), key by key. For an extension: the user's choice
//! (`...\Explorer\FileExts\.ext\UserChoice`, ProgId), else the class the
//! extension names (`.ext`'s default value); that class's
//! `shell\<verb>\command` is the command, `%1` the file. Programs that can
//! open it besides are `.ext\OpenWithProgids` (classes) and
//! `.ext\OpenWithList` / `FileExts\.ext\OpenWithList` (programs, by file
//! name, under `Applications\NAME.EXE`). Without any of these,
//! `WIN.INI [Extensions]` (Windows 95's associations, which OTW's own
//! Notepad and Paint are registered in) has the last word.
//!
//! The folder window, the desktop and `ShellExecute` all open files this
//! way; Settings' Default apps and "Open with" write the user's choice.
//!
//! Pictures nothing usable opens go to the shell's own picture viewer
//! (#616, #1031), which is no program: Default apps offers it as
//! [`picture_viewer`], and choosing it writes the user's choice of the
//! class [`PICTURE_VIEWER`], a class with no command, so that no program
//! registered for the kind wins over it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::registry;

const MACHINE: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";
const FILE_EXTS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts";

/// The kinds of picture the shell's picture viewer shows.
pub const PICTURE_EXTENSIONS: [&str; 7] = [".bmp", ".gif", ".jfif", ".jpe", ".jpeg", ".jpg", ".png"];

/// The class the user's choice of the shell's picture viewer names.
pub const PICTURE_VIEWER: &str = "OTW.PictureViewer";

/// Whether `file` is a kind of picture the shell's viewer shows.
pub fn is_picture(file: &str) -> bool {
    extension(file).is_some_and(|ext| PICTURE_EXTENSIONS.contains(&ext.as_str()))
}

/// The shell's picture viewer, as a choice in Default apps (no program:
/// its command is empty).
pub fn picture_viewer() -> Handler {
    Handler { prog_id: PICTURE_VIEWER.to_string(), name: "Picture viewer".to_string(), command: String::new() }
}

/// Whether the user chose the shell's picture viewer for files of `ext`.
pub fn viewer_chosen(ext: &str, hkcu: &str) -> bool {
    user_choice(ext, hkcu).is_some_and(|id| id.eq_ignore_ascii_case(PICTURE_VIEWER))
}

/// A program that can open a kind of file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handler {
    /// The class (`txtfile`, `Notepad++_file`, `Applications\NOTEPAD.EXE`).
    pub prog_id: String,
    /// What to call it: the program's name.
    pub name: String,
    /// The command line, `%1` for the file.
    pub command: String,
}

impl Handler {
    /// The program's path (from its command).
    pub fn program(&self) -> String {
        split_command(&self.command).0
    }
}

/// The user's classes, then the machine's.
fn roots(hkcu: &str) -> [String; 2] {
    [format!("{hkcu}\\Software\\Classes"), MACHINE.to_string()]
}

fn string(path: &str, value: &str) -> Option<String> {
    let (kind, data) = registry::query(path, value)?;
    if kind != 1 && kind != 2 {
        return None;
    }
    let text = String::from_utf8_lossy(&data).trim_end_matches('\0').to_string();
    (!text.is_empty()).then(|| if kind == 2 { expand(&text) } else { text })
}

/// `%SystemRoot%` and the like in REG_EXPAND_SZ data.
fn expand(text: &str) -> String {
    let mut out = text.to_string();
    for (name, value) in [("%SystemRoot%", "C:\\WINDOWS"), ("%windir%", "C:\\WINDOWS"), ("%ProgramFiles%", "C:\\Program Files"), ("%ProgramFiles(x86)%", "C:\\Program Files (x86)")] {
        while let Some(at) = out.to_ascii_lowercase().find(&name.to_ascii_lowercase()) {
            out.replace_range(at..at + name.len(), value);
        }
    }
    out
}

/// A class key's value, the user's first.
fn class_value(hkcu: &str, key: &str, value: &str) -> Option<String> {
    roots(hkcu).iter().find_map(|root| string(&format!("{root}\\{key}"), value))
}

/// The extension of a file name, with its dot, lower case (`.txt`).
pub fn extension(file: &str) -> Option<String> {
    let name = file.rsplit(['\\', '/']).next().unwrap_or(file);
    let (_, ext) = name.rsplit_once('.')?;
    (!ext.is_empty() && !ext.contains(' ')).then(|| format!(".{}", ext.to_ascii_lowercase()))
}

/// The class files of extension `ext` (`.txt`) open with for the user:
/// their choice, else the extension's.
pub fn prog_id(ext: &str, hkcu: &str) -> Option<String> {
    let ext = normal_ext(ext);
    if let Some(choice) = user_choice(&ext, hkcu) {
        return Some(choice);
    }
    registered_class(hkcu, &ext)
}

/// The class the user chose for `ext` (Default apps, Open with), if it
/// is registered: a choice of a class not (or no longer) there does not
/// count, as on Windows (the choice OTW gives every user for `.html` names
/// `htmlfile` before any browser registers it).
pub fn user_choice(ext: &str, hkcu: &str) -> Option<String> {
    let ext = normal_ext(ext);
    string(&format!("{hkcu}\\{FILE_EXTS}\\{ext}\\UserChoice"), "ProgId").filter(|id| class_exists(hkcu, id))
}

/// The class extension `ext` names (the user's classes over the
/// machine's), whatever the user chose.
pub fn registered_class(hkcu: &str, ext: &str) -> Option<String> {
    class_value(hkcu, &normal_ext(ext), "")
}

/// Whether class `prog_id` is registered (the user's or the machine's).
pub fn class_exists(hkcu: &str, prog_id: &str) -> bool {
    roots(hkcu).iter().any(|root| registry::key_exists(&format!("{root}\\{prog_id}")))
}

fn normal_ext(ext: &str) -> String {
    let ext = ext.to_ascii_lowercase();
    if ext.starts_with('.') { ext } else { format!(".{ext}") }
}

/// The command of `verb` (`open`) of class `prog_id`; the class's default
/// verb when it has no `open`.
pub fn command(prog_id: &str, verb: &str, hkcu: &str) -> Option<String> {
    let verb = if verb.is_empty() { "open" } else { verb };
    if let Some(command) = class_value(hkcu, &format!("{prog_id}\\shell\\{verb}\\command"), "") {
        return Some(command);
    }
    // The class's default verb (`shell`'s default value), or its first.
    let default = class_value(hkcu, &format!("{prog_id}\\shell"), "")
        .or_else(|| roots(hkcu).iter().find_map(|root| registry::subkeys(&format!("{root}\\{prog_id}\\shell")).into_iter().next()))?;
    if default.eq_ignore_ascii_case(verb) {
        return None;
    }
    class_value(hkcu, &format!("{prog_id}\\shell\\{default}\\command"), "")
}

/// What to call class `prog_id`'s program: the class's name for itself,
/// or the program's file name.
fn handler(prog_id: &str, hkcu: &str) -> Option<Handler> {
    let command = command(prog_id, "open", hkcu)?;
    let program = split_command(&command).0;
    let file = program.rsplit('\\').next().unwrap_or(&program).to_string();
    let name = class_value(hkcu, prog_id, "FriendlyAppName")
        .or_else(|| class_value(hkcu, &format!("Applications\\{file}"), "FriendlyAppName"))
        .or_else(|| class_value(hkcu, &format!("{prog_id}\\shell\\open"), "FriendlyAppName"))
        .unwrap_or_else(|| friendly(&file));
    Some(Handler { prog_id: prog_id.to_string(), name, command })
}

/// `NOTEPAD.EXE` as Notepad, `notepad++.exe` as Notepad++.
pub fn friendly(file: &str) -> String {
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    let mut out = String::new();
    for (i, c) in stem.chars().enumerate() {
        out.push(if i == 0 { c.to_ascii_uppercase() } else if stem.chars().all(|c| !c.is_ascii_lowercase()) { c.to_ascii_lowercase() } else { c });
    }
    out
}

/// What the shell calls files of extension `ext` (`.txt`) for the user
/// (SHGetFileInfo's type name, #1921): the class's FriendlyTypeName when
/// it is a plain text (an indirect `@file,-id` one is not read), else the
/// class's own name for itself (its default value). None when no class
/// is registered or it names itself nothing.
pub fn type_name(ext: &str, hkcu: &str) -> Option<String> {
    let prog_id = prog_id(ext, hkcu)?;
    class_value(hkcu, &prog_id, "FriendlyTypeName").filter(|name| !name.starts_with('@')).or_else(|| class_value(hkcu, &prog_id, ""))
}

/// What the registry says of showing `ext`'s files with their extension
/// (#2067, `shfi1920.c names2067` and `rules2067`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtensionRule {
    /// Never shown, whatever the user's setting: NeverShowExt (of any type
    /// and data, a DWORD 0 too) on the class's key.
    Never,
    /// Always shown: AlwaysShowExt on the class's key (NeverShowExt wins
    /// over it), on `SystemFileAssociations\.ext`, or on
    /// `SystemFileAssociations\TYPE` of the extension's PerceivedType; a
    /// kind with no class; one whose OpenWithProgids names a class that is
    /// not there.
    Always,
    /// The extension names a class that is not there (Windows showed the
    /// extension, `.zz4`; a class Windows has itself is Windows' to say).
    MissingClass,
    /// A known kind: hidden when the user hides known kinds' extensions.
    Known,
}

/// Whether a key's value `value` is there, of any type, the user's key or
/// the machine's.
fn class_has(hkcu: &str, key: &str, value: &str) -> bool {
    roots(hkcu).iter().any(|root| registry::query(&format!("{root}\\{key}"), value).is_some())
}

/// The registry's [`ExtensionRule`] for `ext` (`.txt`), None when the
/// extension has no key (the user's or the machine's). The class is the
/// user's choice or the one the extension names ([`prog_id`]); one named
/// but not there is [`ExtensionRule::MissingClass`]. With none named, a
/// class its OpenWithProgids names that is there (`.zzd`); with none at
/// all the kind is not known (Windows' `.rtf`, `.doc`, `.bin`: their keys
/// name none and keep the extension) but for NeverShowExt on the
/// extension's own key (`.zz5`). With a class, the extension's key's
/// values do not count (`.zz6`, `.zz8`).
pub fn extension_rule(ext: &str, hkcu: &str) -> Option<ExtensionRule> {
    let ext = normal_ext(ext);
    if !roots(hkcu).iter().any(|root| registry::key_exists(&format!("{root}\\{ext}"))) {
        return None;
    }
    let open_with = |root: &String| registry::values(&format!("{root}\\{ext}\\OpenWithProgids")).into_iter().map(|(name, ..)| name).filter(|name| !name.is_empty()).collect::<Vec<_>>();
    let class = match prog_id(&ext, hkcu) {
        Some(class) if class_exists(hkcu, &class) => class,
        Some(_) => return Some(ExtensionRule::MissingClass),
        None if class_has(hkcu, &ext, "NeverShowExt") => return Some(ExtensionRule::Never),
        // (No class named: one OpenWithProgids names that is there is
        // the kind's, `.zzd`.)
        None => match roots(hkcu).iter().flat_map(open_with).find(|name| class_exists(hkcu, name)) {
            Some(class) => class,
            None => return Some(ExtensionRule::Always),
        },
    };
    if class_has(hkcu, &class, "NeverShowExt") {
        return Some(ExtensionRule::Never);
    }
    let perceived = class_value(hkcu, &ext, "PerceivedType");
    let always = class_has(hkcu, &class, "AlwaysShowExt")
        || class_has(hkcu, &format!("SystemFileAssociations\\{ext}"), "AlwaysShowExt")
        || perceived.is_some_and(|kind| {
            let key = format!("SystemFileAssociations\\{kind}");
            // (Windows' own type `system` says AlwaysShowExt, `keys2067`:
            // its word where OTW's registry has no key of the type.)
            class_has(hkcu, &key, "AlwaysShowExt") || (kind.eq_ignore_ascii_case("system") && !roots(hkcu).iter().any(|root| registry::key_exists(&format!("{root}\\{key}"))))
        })
        || roots(hkcu).iter().flat_map(open_with).any(|name| !class_exists(hkcu, &name));
    Some(if always { ExtensionRule::Always } else { ExtensionRule::Known })
}

/// The icon the class of `ext`'s files names for them (its `DefaultIcon`
/// key's default value: `FILE,INDEX`, `FILE` or `%1`), if it names one.
pub fn default_icon(ext: &str, hkcu: &str) -> Option<String> {
    let prog_id = prog_id(ext, hkcu)?;
    class_value(hkcu, &format!("{prog_id}\\DefaultIcon"), "")
}

/// The program that opens `ext` for the user, with how (None: nothing
/// opens it).
pub fn default_handler(ext: &str, hkcu: &str) -> Option<Handler> {
    prog_id(ext, hkcu).and_then(|id| handler(&id, hkcu)).or_else(|| win_ini(ext))
}

/// The lines of `WIN.INI [Extensions]`: extension (`.txt`) and program.
pub fn win_ini_extensions() -> Vec<(String, String)> {
    let Some(host) = crate::win32::crt::host_path(b"C:\\WINDOWS\\WIN.INI") else {
        return Vec::new();
    };
    let Ok(bytes) = std::fs::read(&host) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut section = false;
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line.eq_ignore_ascii_case("[Extensions]");
            continue;
        }
        let Some((ext, value)) = line.split_once('=').filter(|_| section) else { continue };
        let Some(program) = value.split_whitespace().next() else { continue };
        out.push((normal_ext(ext.trim()), program.to_string()));
    }
    out
}

/// Windows 95's association of `ext` (`WIN.INI [Extensions]`), the
/// program found in `C:\WINDOWS` or its SYSTEM folder when not named in
/// full.
pub fn win_ini(ext: &str) -> Option<Handler> {
    let ext = normal_ext(ext);
    let (_, program) = win_ini_extensions().into_iter().find(|(e, _)| *e == ext)?;
    let path = if program.contains(['\\', ':']) {
        program
    } else {
        ["C:\\WINDOWS", "C:\\WINDOWS\\SYSTEM"]
            .iter()
            .map(|dir| format!("{dir}\\{}", program.to_ascii_uppercase()))
            .find(|path| crate::win32::crt::host_path(path.as_bytes()).is_some_and(|h| h.exists()))?
    };
    let file = path.rsplit('\\').next().unwrap_or(&path).to_string();
    Some(Handler { prog_id: format!("Applications\\{file}"), name: friendly(&file), command: format!("\"{path}\" %L") })
}

/// The programs that can open files of `ext`: the default first, then
/// `OpenWithProgids` and `OpenWithList` (the user's and the machine's),
/// each once.
pub fn handlers(ext: &str, hkcu: &str) -> Vec<Handler> {
    let ext = normal_ext(ext);
    let mut ids: Vec<String> = Vec::new();
    let add = |id: String, ids: &mut Vec<String>| {
        if !ids.iter().any(|i| i.eq_ignore_ascii_case(&id)) {
            ids.push(id);
        }
    };
    if let Some(id) = prog_id(&ext, hkcu) {
        add(id, &mut ids);
    }
    if let Some(id) = class_value(hkcu, &ext, "") {
        add(id, &mut ids);
    }
    for root in roots(hkcu) {
        for (name, _, _) in registry::values(&format!("{root}\\{ext}\\OpenWithProgids")) {
            if !name.is_empty() {
                add(name, &mut ids);
            }
        }
        for program in registry::subkeys(&format!("{root}\\{ext}\\OpenWithList")) {
            add(format!("Applications\\{program}"), &mut ids);
        }
    }
    // The programs the user opened these files with (an MRU list).
    for (name, _, data) in registry::values(&format!("{hkcu}\\{FILE_EXTS}\\{ext}\\OpenWithList")) {
        if name.len() == 1 {
            add(format!("Applications\\{}", String::from_utf8_lossy(&data)), &mut ids);
        }
    }
    let mut out: Vec<Handler> = Vec::new();
    for h in ids.iter().filter_map(|id| handler(id, hkcu)).chain(win_ini(&ext)) {
        if !out.iter().any(|o| o.program().eq_ignore_ascii_case(&h.program())) {
            out.push(h);
        }
    }
    out
}

/// The extensions some program opens (the user's classes, the machine's,
/// those the user chose for, `WIN.INI`'s), sorted.
pub fn extensions(hkcu: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    for root in roots(hkcu) {
        keys.extend(registry::subkeys(&root));
    }
    keys.extend(registry::subkeys(&format!("{hkcu}\\{FILE_EXTS}")));
    keys.extend(win_ini_extensions().into_iter().map(|(e, _)| e));
    for key in keys {
        if !key.starts_with('.') || key.len() < 2 {
            continue;
        }
        let ext = key.to_ascii_lowercase();
        if !out.contains(&ext) && !handlers(&ext, hkcu).is_empty() {
            out.push(ext);
        }
    }
    // Text, whatever opens it now.
    if !out.iter().any(|e| e == ".txt") {
        out.push(".txt".into());
    }
    out.sort();
    out
}

/// The programs installed that could open a file, as far as the registry
/// knows them: their `App Paths` (the machine's and the user's), and the
/// program of each uninstall entry's icon. For Open with and Default
/// apps beyond the programs registered for a kind of file.
pub fn installed_programs(hkcu: &str) -> Vec<Handler> {
    let mut paths: Vec<String> = Vec::new();
    let app_paths = "Microsoft\\Windows\\CurrentVersion\\App Paths";
    for root in [format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{app_paths}"), format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\{app_paths}"), format!("{hkcu}\\Software\\{app_paths}")] {
        for name in registry::subkeys(&root) {
            if let Some(path) = string(&format!("{root}\\{name}"), "") {
                paths.push(path.trim_matches('"').to_string());
            }
        }
    }
    let uninstall = "Microsoft\\Windows\\CurrentVersion\\Uninstall";
    for root in [format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{uninstall}"), format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\{uninstall}"), format!("{hkcu}\\Software\\{uninstall}")] {
        for name in registry::subkeys(&root) {
            if let Some(icon) = string(&format!("{root}\\{name}"), "DisplayIcon") {
                let file = icon.rsplit_once(',').filter(|(_, i)| i.trim().parse::<i32>().is_ok()).map_or(icon.as_str(), |(f, _)| f);
                paths.push(file.trim_matches('"').to_string());
            }
        }
    }
    let mut out: Vec<Handler> = Vec::new();
    for path in paths {
        let lower = path.to_ascii_lowercase();
        if !lower.ends_with(".exe") || lower.contains("uninst") || lower.contains("setup") {
            continue;
        }
        if out.iter().any(|h| h.program().eq_ignore_ascii_case(&path)) {
            continue;
        }
        let file = path.rsplit('\\').next().unwrap_or(&path).to_string();
        let prog_id = format!("Applications\\{file}");
        let handler = handler(&prog_id, hkcu).filter(|h| h.program().eq_ignore_ascii_case(&path));
        out.push(handler.unwrap_or_else(|| Handler { prog_id, name: friendly(&file), command: format!("\"{path}\" \"%1\"") }));
    }
    crate::win32::collate::sort_by_name(&mut out, |h| &h.name);
    out
}

/// What may open files of `ext`: its programs (`handlers`), then the other
/// programs installed.
pub fn candidates(ext: &str, hkcu: &str) -> Vec<Handler> {
    let mut out = handlers(ext, hkcu);
    for h in installed_programs(hkcu) {
        if !out.iter().any(|o| o.program().eq_ignore_ascii_case(&h.program())) {
            out.push(h);
        }
    }
    out
}

/// Every program registered to open files (`Applications\*`), for "Choose
/// another app".
pub fn applications(hkcu: &str) -> Vec<Handler> {
    let mut out: Vec<Handler> = Vec::new();
    for root in roots(hkcu) {
        for program in registry::subkeys(&format!("{root}\\Applications")) {
            if let Some(h) = handler(&format!("Applications\\{program}"), hkcu) {
                if !out.iter().any(|o| o.program().eq_ignore_ascii_case(&h.program())) {
                    out.push(h);
                }
            }
        }
    }
    crate::win32::collate::sort_by_name(&mut out, |h| &h.name);
    out
}

/// The user chose `handler` for files of `ext` (Default apps, Open with
/// "Always"): their UserChoice, and the program in the extension's
/// OpenWithProgids so it stays among the choices.
pub fn choose(ext: &str, handler: &Handler, hkcu: &str) {
    let ext = normal_ext(ext);
    // The shell's picture viewer: a class with no command, chosen.
    if handler.prog_id.eq_ignore_ascii_case(PICTURE_VIEWER) {
        registry::set_string(&format!("{hkcu}\\Software\\Classes\\{PICTURE_VIEWER}"), "", handler.name.as_bytes());
        crate::win32::userchoice::choose(hkcu, &ext, PICTURE_VIEWER);
        return;
    }
    // A program known only from WIN.INI: a class of its own first.
    if command(&handler.prog_id, "open", hkcu).is_none() {
        registry::set_string(&format!("{hkcu}\\Software\\Classes\\{}\\shell\\open\\command", handler.prog_id), "", handler.command.as_bytes());
    }
    // Signed, as Windows signs it (Firefox checks the browser's).
    crate::win32::userchoice::choose(hkcu, &ext, &handler.prog_id);
    registry::set(&format!("{hkcu}\\Software\\Classes\\{ext}\\OpenWithProgids"), &handler.prog_id, 0, &[]);
    remember(&ext, handler, hkcu);
}

/// Make `program` (a path) a class of its own that opens files, for Open
/// with's "another program": `Applications\NAME.EXE\shell\open\command`
/// in the user's classes, if it has none. Returns its handler.
pub fn register_application(program: &str, hkcu: &str) -> Handler {
    let file = program.rsplit('\\').next().unwrap_or(program).to_string();
    let prog_id = format!("Applications\\{file}");
    if let Some(existing) = handler(&prog_id, hkcu) {
        return existing;
    }
    let command = format!("\"{program}\" \"%1\"");
    registry::set_string(&format!("{hkcu}\\Software\\Classes\\{prog_id}\\shell\\open\\command"), "", command.as_bytes());
    Handler { prog_id, name: friendly(&file), command }
}

/// Note that the user opened `ext` files with `handler` (Open with's MRU
/// list: values a, b, c... and MRUList).
pub fn remember(ext: &str, handler: &Handler, hkcu: &str) {
    let ext = normal_ext(ext);
    let Some(file) = handler.prog_id.strip_prefix("Applications\\").map(str::to_string).or_else(|| {
        let program = handler.program();
        Some(program.rsplit('\\').next().unwrap_or(&program).to_string())
    }) else {
        return;
    };
    let key = format!("{hkcu}\\{FILE_EXTS}\\{ext}\\OpenWithList");
    let values = registry::values(&key);
    let mut list: Vec<String> = values.iter().filter(|(n, _, _)| n.len() == 1).map(|(_, _, d)| String::from_utf8_lossy(d).into_owned()).collect();
    if list.iter().any(|f| f.eq_ignore_ascii_case(&file)) {
        return;
    }
    list.push(file);
    let letter = (b'a' + (list.len() as u8 - 1).min(25)) as char;
    registry::set_string(&key, &letter.to_string(), list.last().expect("pushed").as_bytes());
    let order: String = (0..list.len().min(26)).map(|i| (b'a' + i as u8) as char).collect();
    registry::set_string(&key, "MRUList", order.as_bytes());
}

/// A command line's program and the rest: quoted, or the shortest run of
/// words that ends in `.exe` (an unquoted path with spaces).
pub fn split_command(command: &str) -> (String, String) {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        let end = rest.find('"').unwrap_or(rest.len());
        let tail = rest.get(end + 1..).unwrap_or("").trim_start().to_string();
        return (rest[..end].to_string(), tail);
    }
    let lower = command.to_ascii_lowercase();
    for ending in [".exe", ".com", ".bat", ".cmd"] {
        let mut from = 0;
        while let Some(at) = lower[from..].find(ending) {
            let end = from + at + ending.len();
            if end == command.len() || command[end..].starts_with(' ') {
                return (command[..end].to_string(), command[end..].trim_start().to_string());
            }
            from = end;
        }
    }
    match command.split_once(' ') {
        Some((program, rest)) => (program.to_string(), rest.trim_start().to_string()),
        None => (command.to_string(), String::new()),
    }
}

/// The arguments of a class's command for `file`: `%1` the file (quoted
/// when the command did not quote it and it has spaces), `%L` the file as
/// it is, `%*` the extra `parameters`; a command without either gets the
/// file at the end.
pub fn arguments(template: &str, file: &str, parameters: &str) -> String {
    let mut out = String::new();
    let mut used = false;
    let chars: Vec<char> = template.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '%' && i + 1 < chars.len() {
            let next = chars[i + 1];
            match next {
                // %L: the long name as it is (Windows 95 programs take the
                // rest of their command line as the file, spaces and all).
                'L' => {
                    out.push_str(file);
                    used = true;
                    i += 2;
                    continue;
                }
                '1' | 'l' => {
                    let quoted = out.ends_with('"');
                    if !quoted && file.contains(' ') {
                        out.push('"');
                        out.push_str(file);
                        out.push('"');
                    } else {
                        out.push_str(file);
                    }
                    used = true;
                    i += 2;
                    continue;
                }
                '*' => {
                    out.push_str(parameters);
                    i += 2;
                    continue;
                }
                '%' => {
                    out.push('%');
                    i += 2;
                    continue;
                }
                d if d.is_ascii_digit() => {
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        out.push(c);
        i += 1;
    }
    if !used && !file.is_empty() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push('"');
        out.push_str(file);
        out.push('"');
    }
    out.trim().to_string()
}

/// A URL's scheme (`https` of `https://example.com`, `mailto` of
/// `mailto:ann@example.com`); None for a path, and for the shell's own
/// names (`shell:startup`), which no program opens.
pub fn url_scheme(file: &str) -> Option<&str> {
    let (scheme, rest) = file.split_once(':')?;
    let named = scheme.len() > 1 && scheme.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-');
    (named && (rest.starts_with("//") || !scheme.eq_ignore_ascii_case("shell"))).then_some(scheme)
}

/// `ShellExecute`'s and `FindExecutable`'s file name without the quotes
/// around it. None for one that is nowhere by its spelling (measured,
/// testdata/run2413-windows.txt): a space before the name, or after a bare
/// one without an extension. Spaces after any other name do not count, as
/// in every path.
pub fn spelled(file: &str) -> Option<String> {
    let name = if file.starts_with('"') { file.trim_end() } else { file }.trim_matches('"');
    if file.starts_with(' ') || name.starts_with(' ') || (name.ends_with(' ') && !name.contains(['\\', '/', ':', '.'])) {
        return None;
    }
    Some(name.trim_end().to_string())
}

/// What opens a file or URL with a verb.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opens {
    /// Its class's command.
    With(String),
    /// Its class has no such verb.
    NoVerb,
    /// No class is there for it.
    Unknown,
}

/// The command of class `prog_id` for `verb`: its default one for none
/// ([`command`]), and only the verb itself's when one is named (measured,
/// #2413: `open` of a class that has only `edit` fails).
fn exact_command(prog_id: &str, verb: &str, hkcu: &str) -> Option<String> {
    if verb.is_empty() { command(prog_id, "open", hkcu) } else { class_value(hkcu, &format!("{prog_id}\\shell\\{verb}\\command"), "") }
}

/// What opens a URL of `scheme` with `verb` (lower case; empty: none) for
/// the user: the class they chose, else the scheme's own, which counts
/// only with its `URL Protocol` value (measured, #2413). Without a verb a
/// class that cannot open it is as none.
pub fn url_opens(scheme: &str, verb: &str, hkcu: &str) -> Opens {
    let chosen = string(&format!("{hkcu}\\Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\{scheme}\\UserChoice"), "ProgId").filter(|id| class_exists(hkcu, id));
    let is_protocol = chosen.is_some() || class_has(hkcu, scheme, "URL Protocol");
    let class = chosen.unwrap_or_else(|| scheme.to_ascii_lowercase());
    match exact_command(&class, verb, hkcu).filter(|_| is_protocol) {
        Some(command) => Opens::With(command),
        // (`file:` URLs are the shell's own: no program is asked for.)
        None if scheme.eq_ignore_ascii_case("file") => Opens::NoVerb,
        None if verb.is_empty() || !class_exists(hkcu, &class) => Opens::Unknown,
        None => Opens::NoVerb,
    }
}

/// What opens the document at `path` with `verb` (lower case; empty: none)
/// for the user: its class ([`prog_id`]), else Windows 95's WIN.INI, which
/// only opens. A batch file runs (`open`, `runas`).
pub fn document_opens(path: &str, verb: &str, hkcu: &str) -> Opens {
    let opens = verb.is_empty() || verb == "open";
    let Some(ext) = extension(path) else { return Opens::Unknown };
    if is_batch(path) && (opens || verb == "runas") {
        return Opens::With(COMSPEC.to_string());
    }
    match prog_id(&ext, hkcu) {
        Some(class) if !class_exists(hkcu, &class) => Opens::Unknown,
        Some(class) => exact_command(&class, verb, hkcu).map_or(Opens::NoVerb, Opens::With),
        None => win_ini(&ext).filter(|_| opens).map_or(Opens::Unknown, |handler| Opens::With(handler.command)),
    }
}

/// How to open `file` with `verb` for the user `hkcu` (a document, or a
/// URL by its scheme): the program and its arguments. None: nothing in
/// the registry opens it.
pub fn open_command(file: &str, verb: &str, parameters: &str, hkcu: &str) -> Option<(String, String)> {
    let prog_id = match url_scheme(file) {
        Some(scheme) => {
            string(&format!("{hkcu}\\Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\{scheme}\\UserChoice"), "ProgId")
                .filter(|id| class_exists(hkcu, id))
                .unwrap_or_else(|| scheme.to_ascii_lowercase())
        }
        _ => {
            let ext = extension(file)?;
            if let Some(run) = batch_open(file, &ext, verb, parameters, hkcu) {
                return Some(run);
            }
            match prog_id(&ext, hkcu) {
                Some(id) => id,
                None if verb == "open" => {
                    let h = win_ini(&ext)?;
                    let (program, template) = split_command(&h.command);
                    return Some((program, arguments(&template, file, parameters)));
                }
                None => return None,
            }
        }
    };
    let command = command(&prog_id, verb, hkcu)?;
    let (program, template) = split_command(&command);
    Some((program, arguments(&template, file, parameters)))
}

/// The command interpreter (`%ComSpec%`), which runs batch files.
pub const COMSPEC: &str = "C:\\WINDOWS\\SYSTEM\\CMD.EXE";

/// Whether `file` is a batch file (`.bat`, `.cmd`).
pub fn is_batch(file: &str) -> bool {
    matches!(extension(file).as_deref(), Some(".bat" | ".cmd"))
}

/// How Windows runs batch file `file` with `parameters`: the command
/// interpreter, `%ComSpec% /c ""FILE" PARAMETERS"` (what CreateProcess
/// makes of one; cmd drops the outer pair of quotes).
pub fn batch_command(file: &str, parameters: &str) -> (String, String) {
    let parameters = parameters.trim();
    let tail = if parameters.is_empty() { String::new() } else { format!(" {parameters}") };
    (COMSPEC.to_string(), format!("/c \"\"{file}\"{tail}\""))
}

/// A batch file's `open` (#604): Windows' `batfile` and `cmdfile`
/// classes open one with `"%1" %*`, which CreateProcess runs through the
/// command interpreter. So it runs when the registry has no class for it
/// (Windows 95's WIN.INI pairs `bat` with Notepad, which is its edit),
/// and when its class's command starts the file itself; a class that
/// names another program (an editor made the default) keeps it.
fn batch_open(file: &str, ext: &str, verb: &str, parameters: &str, hkcu: &str) -> Option<(String, String)> {
    if !matches!(ext, ".bat" | ".cmd") || !(verb.is_empty() || verb == "open") {
        return None;
    }
    let registered = prog_id(ext, hkcu).and_then(|id| command(&id, "open", hkcu)).map(|c| split_command(&c).0);
    let itself = |program: &str| {
        let program = program.trim().trim_matches('"');
        program == "%1" || program.eq_ignore_ascii_case("%L") || program.eq_ignore_ascii_case(file)
    };
    registered.as_deref().is_none_or(itself).then(|| batch_command(file, parameters))
}

const APP_PATHS: &str = "Microsoft\\Windows\\CurrentVersion\\App Paths";

/// Where programs register under their file name (`App Paths\NAME.exe`)
/// so that the Run dialog and `ShellExecute` find them by name: the
/// user's (which overrides), the machine's, the machine's 32-bit view
/// (Windows shares the key between the views; an old installer may have
/// written the WOW6432Node copy all the same).
fn app_paths_roots(hkcu: &str) -> [String; 3] {
    [format!("{hkcu}\\Software\\{APP_PATHS}"), format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{APP_PATHS}"), format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\{APP_PATHS}")]
}

/// A program registered under `App Paths`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPath {
    /// The program, in full (the key's default value).
    pub program: String,
    /// Folders the program needs on its `PATH` (the key's `Path` value):
    /// put before the rest of `PATH` for the process `ShellExecute`
    /// starts.
    pub path: Option<String>,
}

/// The file name `name` is registered under in `App Paths`: as it is with
/// an extension, else with `.exe` (`vlc` is `vlc.exe`, `notepad++` is
/// `notepad++.exe`).
fn app_paths_key(name: &str) -> String {
    let file = name.rsplit(['\\', '/']).next().unwrap_or(name);
    if file.contains('.') && !file.ends_with('.') {
        file.to_string()
    } else {
        format!("{file}.exe")
    }
}

/// The program registered under `App Paths` as `name` (`firefox`,
/// `vlc.exe`), as Windows' Run dialog and `ShellExecute` find a program
/// typed by its bare name: the user's key, then the machine's (both
/// views). None when no key names it.
pub fn app_path(name: &str, hkcu: &str) -> Option<AppPath> {
    app_paths_roots(hkcu).iter().find_map(|root| app_path_under(root, name))
}

/// The program registered as `name` under `root`, one of
/// [`app_paths_roots`].
fn app_path_under(root: &str, name: &str) -> Option<AppPath> {
    let at = format!("{root}\\{}", app_paths_key(name.trim().trim_matches('"')));
    let program = string(&at, "")?.trim().trim_matches('"').to_string();
    let path = string(&at, "Path").map(|p| p.trim().trim_end_matches(';').to_string()).filter(|p| !p.is_empty());
    (!program.is_empty()).then_some(AppPath { program, path })
}

/// Whether a process with `token` follows its user's own `App Paths` keys:
/// an elevated one does not (measured, #2400), so that what a program
/// without rights wrote there is not started with an administrator's. (The
/// legacy user, who has no other rights to come from, does.)
pub fn follows_user_app_paths(token: &crate::win32::security::Token) -> bool {
    !token.elevated || token.is_legacy()
}

/// Every name registered under `App Paths` (the user's and the
/// machine's), without `.exe`, sorted: what the Run dialog completes.
pub fn app_path_names(hkcu: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for root in app_paths_roots(hkcu) {
        for key in registry::subkeys(&root) {
            let name = if key.to_ascii_lowercase().ends_with(".exe") { key[..key.len() - 4].to_string() } else { key };
            if !name.is_empty() && !out.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                out.push(name);
            }
        }
    }
    crate::win32::collate::sort_by_name(&mut out, |n| n);
    out
}

/// `PATH` for program `program` (a full path) that the shell starts: its
/// `App Paths` key's `Path` before `path`, as `ShellExecuteEx` sets it
/// up. `path` as it is when the program has no such key (or one that
/// names another program of the same file name).
pub fn app_path_env(program: &str, path: &str, hkcu: &str) -> String {
    let program = program.trim().trim_matches('"');
    let file = program.rsplit(['\\', '/']).next().unwrap_or(program);
    match app_path(file, hkcu) {
        Some(AppPath { program: registered, path: Some(extra) }) if registered.eq_ignore_ascii_case(program) || !registered.contains('\\') => {
            if path.is_empty() { extra } else { format!("{extra};{path}") }
        }
        _ => path.to_string(),
    }
}

/// The extensions `ShellExecuteEx` tries for a name without one, each in a
/// folder before the next folder is looked in. The process's `PATHEXT` is
/// the command prompt's: changed, it changes nothing here (measured,
/// run2400.c).
const PROGRAM_EXTENSIONS: [&str; 5] = [".pif", ".com", ".exe", ".bat", ".cmd"];

/// What a bare name (`notepad`, `vlc`, `firefox.exe`) typed in the Run
/// dialog or given to `ShellExecute` is, as Windows looks (measured,
/// testdata/run2400-windows.txt, #2400): the program its `App Paths` key
/// names, when that is there; else the file found in `dirs`
/// ([`search_order`]), with each of [`PROGRAM_EXTENSIONS`] when the name
/// has none (`tool1.5` has one: `tool1.5.exe` is not found by it).
/// (Microsoft's documentation has App Paths after `PATH`; Windows has it
/// first.) `hkcu`: the user's registry root; None for an elevated process,
/// which does not follow the user's own App Paths keys. `is_file` says
/// whether a full path is a file. None for a name with a path in it (the
/// caller opens that as it is) and for what is nowhere.
pub fn find_program(name: &str, dirs: &[String], hkcu: Option<&str>, is_file: &dyn Fn(&str) -> bool) -> Option<AppPath> {
    // (A name with spaces around it is not looked for, #2413.)
    let name = &spelled(name)?;
    if name.is_empty() || name.contains(['\\', '/', ':']) {
        return None;
    }
    // The first root with a key for it decides: when that one's program is
    // gone (or its value empty), the folders are next, not another root.
    let roots = app_paths_roots(hkcu.unwrap_or_default());
    let mut roots = roots.iter().skip(usize::from(hkcu.is_none()));
    let registered = roots.find(|root| registry::query(&format!("{root}\\{}", app_paths_key(name)), "").is_some());
    if let Some(found) = registered.and_then(|root| app_path_under(root, name)).filter(|found| is_file(&found.program)) {
        return Some(found);
    }
    let has_extension = name.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && !ext.is_empty());
    for dir in dirs.iter().map(|d| d.trim().trim_matches('"').trim_end_matches('\\')).filter(|d| !d.is_empty()) {
        let base = format!("{dir}\\{name}");
        if has_extension && is_file(&base) {
            return Some(AppPath { program: base, path: None });
        }
        if !has_extension {
            for ext in PROGRAM_EXTENSIONS {
                let candidate = format!("{base}{ext}");
                if is_file(&candidate) {
                    return Some(AppPath { program: candidate, path: None });
                }
            }
        }
    }
    None
}

/// The folders `ShellExecuteEx` looks for a bare name in, in its order
/// (measured, #2400): `first` (`lpDirectory` when the call gives one, in
/// place of the current folder), the system folders `system`, the Windows
/// folder, then `path`'s. The calling program's own folder is not among
/// them, unlike CreateProcess's.
pub fn search_order(first: &str, system: &[&str], path: &str) -> Vec<String> {
    let mut dirs = vec![first.to_string()];
    dirs.extend(system.iter().map(|dir| dir.to_string()));
    dirs.push("C:\\WINDOWS".to_string());
    dirs.extend(path.split(';').map(str::to_string));
    dirs
}

/// For `ShellExecute` (its `lpDirectory` is `directory`): a document or
/// URL `file` becomes the program that opens it, with the file among its
/// arguments (for this process's user); a program, or what nothing opens,
/// stays as it is.
pub fn for_shell_execute(ctx: &crate::win32::ApiContext, verb: &[u8], file: &[u8], parameters: &[u8], directory: &[u8]) -> (Vec<u8>, Vec<u8>) {
    if file.is_empty() {
        return (file.to_vec(), parameters.to_vec());
    }
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    let Some(text) = spelled(&String::from_utf8_lossy(file)) else { return (file.to_vec(), parameters.to_vec()) };
    // A bare name (`firefox`, `vlc.exe`): App Paths, then the folders
    // (#581, #2400).
    if let Some(found) = shell_execute_search(ctx, &text, &hkcu, directory) {
        let program = found.program.into_bytes();
        if crate::win32::sync::is_program(&program) {
            return (program, parameters.to_vec());
        }
        return for_shell_execute(ctx, verb, &program, parameters, directory);
    }
    if crate::win32::sync::is_program(file) {
        return (file.to_vec(), parameters.to_vec());
    }
    // A document's path in full (the program starts elsewhere).
    let text = if url_scheme(&text).is_some() { text } else { String::from_utf8_lossy(&crate::win32::crt::absolute(ctx, text.as_bytes())).into_owned() };
    let verb = String::from_utf8_lossy(verb).to_ascii_lowercase();
    let verb = if verb.is_empty() || (verb == "runas" && is_batch(&text)) {"open".to_string() } else { verb };
    match open_command(&text, &verb, &String::from_utf8_lossy(parameters), &hkcu) {
        // A batch file runs in the caller's command interpreter, its
        // `%ComSpec%` (#659: a 32-bit program's is SysWOW64's cmd).
        Some((program, arguments)) if program == COMSPEC && is_batch(&text) => {
            let shell = crate::win32::env::get(ctx, "ComSpec").filter(|shell| !shell.trim().is_empty()).unwrap_or(program);
            (shell.into_bytes(), arguments.into_bytes())
        }
        Some((program, arguments)) => (program.into_bytes(), arguments.into_bytes()),
        None => (file.to_vec(), parameters.to_vec()),
    }
}

/// Where `ShellExecute` finds bare name `name` for the process of `ctx`
/// ([`find_program`] in `directory`, its `lpDirectory`, or its current
/// folder, the Windows folders and its `PATH`).
pub(super) fn shell_execute_search(ctx: &crate::win32::ApiContext, name: &str, hkcu: &str, directory: &[u8]) -> Option<AppPath> {
    if name.contains(['\\', '/', ':']) {
        return None;
    }
    let first = if directory.is_empty() { ctx.shared.borrow().current_dir.clone() } else { crate::win32::crt::absolute(ctx, directory) };
    let path = crate::win32::env::get(ctx, "PATH").unwrap_or_default();
    let dirs = search_order(&String::from_utf8_lossy(&first), &[crate::win32::system_directory(ctx), "C:\\WINDOWS\\SYSTEM"], &path);
    let hkcu = follows_user_app_paths(&ctx.shared.borrow().token).then_some(hkcu);
    let error = ctx.shared.borrow().last_error;
    // Each folder as the caller's file system redirector shows it (a
    // 32-bit program's System32 is SysWOW64), and the 64-bit System32's
    // files in SYSTEM, as CreateProcess finds them (#671).
    let paths = crate::win32::crt::Paths::of(ctx);
    let is_file = |path: &[u8]| paths.resolve(path, crate::win32::security::FileOp::Read).is_ok_and(|host| host.is_file());
    let found = find_program(name, &dirs, hkcu, &|path| {
        is_file(path.as_bytes()) || crate::win32::crt::system32_in_system(&paths.absolute(path.as_bytes())).is_some_and(|system| is_file(&system))
    });
    // (Looking is no failure of the caller's.)
    ctx.shared.borrow_mut().last_error = error;
    found
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// A registry of the test's own, on a drive C: of its own.
    fn drive(tag: &str) -> std::path::PathBuf {
        let root = crate::win32::crt::TestDir::drive(&format!("assoc-{tag}")).kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        root
    }

    const HKCU: &str = "HKEY_USERS\\S-1-5-21-1-2-3-1001";

    fn class(root: &str, id: &str, command: &str) {
        registry::set_string(&format!("{root}\\{id}\\shell\\open\\command"), "", command.as_bytes());
    }

    #[test]
    fn a_urls_scheme_ends_at_its_colon() {
        for (url, scheme) in [("https://example.com/", "https"), ("mailto:ann@example.com", "mailto"), ("foo:bar", "foo"), ("foo:", "foo"), ("shell://x", "shell")] {
            assert_eq!(url_scheme(url), Some(scheme), "{url}");
        }
        for path in ["C:\\WINDOWS", "c:a.txt", "a.txt", "a.txt:stream", "C:\\a b:c", "shell:startup", "::{20D04FE0}", "", ":x"] {
            assert_eq!(url_scheme(path), None, "{path}");
        }
    }

    #[test]
    fn commands_split_into_the_program_and_its_arguments() {
        assert_eq!(split_command("\"C:\\Program Files\\Notepad++\\notepad++.exe\" \"%1\""), ("C:\\Program Files\\Notepad++\\notepad++.exe".into(), "\"%1\"".into()));
        assert_eq!(split_command("C:\\Program Files\\App\\app.exe %1"), ("C:\\Program Files\\App\\app.exe".into(), "%1".into()));
        assert_eq!(split_command("notepad.exe"), ("notepad.exe".into(), String::new()));
        assert_eq!(arguments("\"%1\"", "C:\\My Documents\\a b.txt", ""), "\"C:\\My Documents\\a b.txt\"");
        assert_eq!(arguments("%1", "C:\\My Documents\\a b.txt", ""), "\"C:\\My Documents\\a b.txt\"");
        assert_eq!(arguments("-multiInst %1 %*", "C:\\x.txt", "-n5"), "-multiInst C:\\x.txt -n5");
        assert_eq!(arguments("", "C:\\x.txt", ""), "\"C:\\x.txt\"", "no %1: the file goes last");
        assert_eq!(extension("C:\\a.b\\Read Me.TXT").as_deref(), Some(".txt"));
        assert_eq!(extension("C:\\Makefile"), None);
        assert_eq!(friendly("NOTEPAD.EXE"), "Notepad");
        assert_eq!(friendly("notepad++.exe"), "Notepad++");
    }

    #[test]
    fn the_users_choice_comes_before_their_classes_and_the_machines() {
        let root = drive("choice");
        // The machine's: .txt is txtfile, Notepad.
        registry::set_string(&format!("{MACHINE}\\.txt"), "", b"txtfile");
        class(MACHINE, "txtfile", "C:\\WINDOWS\\NOTEPAD.EXE %1");
        let h = default_handler(".txt", HKCU).unwrap();
        assert_eq!((h.prog_id.as_str(), h.program().as_str(), h.name.as_str()), ("txtfile", "C:\\WINDOWS\\NOTEPAD.EXE", "Notepad"));
        // An installer adds itself to the choices (OpenWithProgids).
        registry::set(&format!("{MACHINE}\\.txt\\OpenWithProgids"), "Notepad++_file", 0, &[]);
        class(MACHINE, "Notepad++_file", "\"C:\\Program Files\\Notepad++\\notepad++.exe\" \"%1\"");
        let names: Vec<String> = handlers("txt", HKCU).into_iter().map(|h| h.name).collect();
        assert_eq!(names, ["Notepad", "Notepad++"]);
        // The user's own classes override the machine's, key by key.
        class(&format!("{HKCU}\\Software\\Classes"), "txtfile", "C:\\WINDOWS\\WORDPAD.EXE \"%1\"");
        assert_eq!(default_handler(".txt", HKCU).unwrap().program(), "C:\\WINDOWS\\WORDPAD.EXE");
        // Their choice comes first of all.
        let npp = handlers(".txt", HKCU).into_iter().find(|h| h.name == "Notepad++").unwrap();
        choose(".TXT", &npp, HKCU);
        assert_eq!(user_choice(".txt", HKCU).as_deref(), Some("Notepad++_file"));
        let (program, args) = open_command("C:\\My Documents\\notes.txt", "open", "", HKCU).unwrap();
        assert_eq!(program, "C:\\Program Files\\Notepad++\\notepad++.exe");
        assert_eq!(args, "\"C:\\My Documents\\notes.txt\"");
        // Another user is not affected.
        assert_eq!(default_handler(".txt", "HKEY_USERS\\S-1-5-21-1-2-3-1002").unwrap().prog_id, "txtfile");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_url_opens_in_the_browser_the_user_chose() {
        let root = drive("url");
        // Nothing opens https yet.
        assert_eq!(open_command("https://www.mozilla.org/", "open", "", HKCU), None);
        assert_eq!(url_opens("https", "open", HKCU), Opens::Unknown);
        // Firefox registers its class and makes itself the default.
        class(MACHINE, "FirefoxURL-1", "\"C:\\ff\\firefox.exe\" -osint -url \"%1\"");
        crate::win32::userchoice::choose(HKCU, "https", "FirefoxURL-1");
        let (program, args) = open_command("https://www.mozilla.org/", "open", "", HKCU).unwrap();
        assert_eq!((program.as_str(), args.as_str()), ("C:\\ff\\firefox.exe", "-osint -url \"https://www.mozilla.org/\""));
        // A choice of a class that is gone does not count.
        crate::win32::userchoice::choose(HKCU, "https", "Uninstalled");
        assert_eq!(open_command("https://www.mozilla.org/", "open", "", HKCU), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn open_with_lists_programs_and_a_new_one_becomes_a_class() {
        let root = drive("openwith");
        class(MACHINE, "Applications\\IVIEW.EXE", "\"C:\\Program Files\\IrfanView\\i_view32.exe\" \"%1\"");
        registry::set_string(&format!("{MACHINE}\\Applications\\IVIEW.EXE"), "FriendlyAppName", b"IrfanView");
        registry::create_key(&format!("{MACHINE}\\.png\\OpenWithList\\IVIEW.EXE"));
        let list = handlers(".png", HKCU);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "IrfanView");
        // A program chosen by hand: a class of its own in the user's.
        let paint = register_application("C:\\WINDOWS\\MSPAINT.EXE", HKCU);
        assert_eq!(paint.prog_id, "Applications\\MSPAINT.EXE");
        remember(".png", &paint, HKCU);
        let names: Vec<String> = handlers(".png", HKCU).into_iter().map(|h| h.name).collect();
        assert_eq!(names, ["IrfanView", "Mspaint"]);
        assert_eq!(applications(HKCU).len(), 2);
        // Nothing opens .xyz; a verb the class lacks falls to its default.
        assert!(open_command("C:\\a.xyz", "open", "", HKCU).is_none());
        registry::set_string(&format!("{MACHINE}\\.log"), "", b"logfile");
        registry::set_string(&format!("{MACHINE}\\logfile\\shell"), "", b"view");
        registry::set_string(&format!("{MACHINE}\\logfile\\shell\\view\\command"), "", b"C:\\WINDOWS\\NOTEPAD.EXE %1");
        assert_eq!(open_command("C:\\a.log", "open", "", HKCU).unwrap().0, "C:\\WINDOWS\\NOTEPAD.EXE");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_batch_file_opens_in_the_command_interpreter() {
        // #604: Windows runs a .bat or .cmd it is asked to open (a Startup
        // folder's, ShellExecute's) with `%ComSpec% /c`, whatever WIN.INI
        // pairs `bat` with (Notepad, its edit on Windows 95).
        let root = drive("batch");
        std::fs::write(root.join("WINDOWS").join("WIN.INI"), b"[Extensions]\r\nbat=notepad.exe ^.bat\r\n").unwrap();
        std::fs::write(root.join("WINDOWS").join("NOTEPAD.EXE"), b"MZ").unwrap();
        let startup = "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Startup\\NET.CMD";
        assert!(is_batch(startup) && is_batch("C:\\RUN.BAT") && !is_batch("C:\\RUN.EXE"));
        assert_eq!(open_command(startup, "open", "", HKCU), Some((COMSPEC.to_string(), format!("/c \"\"{startup}\"\""))));
        assert_eq!(open_command("C:\\Tools\\run.bat", "", "-x \"a b\"", HKCU).unwrap().1, "/c \"\"C:\\Tools\\run.bat\" -x \"a b\"\"");
        // Its class runs the file itself, as Windows' batfile: the same.
        registry::set_string(&format!("{MACHINE}\\.bat"), "", b"batfile");
        class(MACHINE, "batfile", "\"%1\" %*");
        assert_eq!(open_command("C:\\RUN.BAT", "open", "", HKCU).unwrap().0, COMSPEC);
        // Edit is still Notepad's; an editor made the class's open keeps it.
        assert!(open_command("C:\\RUN.BAT", "edit", "", HKCU).is_none_or(|(program, _)| program != COMSPEC));
        class(MACHINE, "batfile", "\"C:\\Tools\\editor.exe\" \"%1\"");
        assert_eq!(open_command("C:\\RUN.BAT", "open", "", HKCU).unwrap().0, "C:\\Tools\\editor.exe");
        // #659: a program's ShellExecute runs it in its own %ComSpec%: a
        // program for Windows NT's is System32's cmd (SysWOW64's for a
        // 32-bit one, through its redirector), a Windows 95 program's
        // OTW's SYSTEM one.
        class(MACHINE, "batfile", "\"%1\" %*");
        for (x64, needs_nt, shell) in [(false, false, COMSPEC), (false, true, "C:\\WINDOWS\\system32\\cmd.exe"), (true, false, "C:\\WINDOWS\\system32\\cmd.exe")] {
            let ctx = crate::win32::ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            ctx.shared.borrow_mut().needs_nt = needs_nt;
            let (program, arguments) = for_shell_execute(&ctx, b"open", b"C:\\RUN.BAT", b"x", b"");
            assert_eq!((program.as_slice(), arguments.as_slice()), (shell.as_bytes(), b"/c \"\"C:\\RUN.BAT\" x\"".as_slice()), "64-bit {x64}, NT {needs_nt}");
        }
        let ctx = crate::win32::ApiContext::default();
        crate::win32::env::set(&ctx, "COMSPEC", Some("C:\\TOOLS\\4DOS.COM"));
        assert_eq!(for_shell_execute(&ctx, b"", b"C:\\RUN.BAT", b"", b"").0, b"C:\\TOOLS\\4DOS.COM");
    }

    #[test]
    fn windows_95_associations_count_until_the_registry_has_one() {
        let root = drive("winini");
        std::fs::write(root.join("WINDOWS").join("WIN.INI"), b"[windows]\r\nload=\r\n[Extensions]\r\ntxt=notepad.exe ^.txt\r\nbmp=mspaint.exe ^.bmp\r\n").unwrap();
        std::fs::write(root.join("WINDOWS").join("NOTEPAD.EXE"), b"MZ").unwrap();
        let h = default_handler(".txt", HKCU).unwrap();
        assert_eq!((h.name.as_str(), h.program().as_str()), ("Notepad", "C:\\WINDOWS\\NOTEPAD.EXE"));
        assert!(win_ini(".bmp").is_none(), "Paint is not installed");
        assert_eq!(extensions(HKCU), [".txt"]);
        // (Windows 95's Notepad takes the rest of its command line as the file.)
        assert_eq!(open_command("C:\\a b.txt", "open", "", HKCU).unwrap(), ("C:\\WINDOWS\\NOTEPAD.EXE".to_string(), "C:\\a b.txt".to_string()));
        // An installer registers .txt: it opens it from now on; choosing
        // Notepad back makes it a class of the user's.
        registry::set_string(&format!("{MACHINE}\\.txt"), "", b"Notepad++_file");
        class(MACHINE, "Notepad++_file", "\"C:\\Program Files\\Notepad++\\notepad++.exe\" \"%1\"");
        assert_eq!(default_handler(".txt", HKCU).unwrap().name, "Notepad++");
        let notepad = handlers(".txt", HKCU).into_iter().find(|h| h.name == "Notepad").unwrap();
        choose(".txt", &notepad, HKCU);
        assert_eq!(open_command("C:\\a.txt", "open", "", HKCU).unwrap().0, "C:\\WINDOWS\\NOTEPAD.EXE");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn installed_programs_can_open_files_they_did_not_register_for() {
        let root = drive("installed");
        registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\notepad++.exe", "", b"C:\\Program Files\\Notepad++\\notepad++.exe");
        registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Notepad++", "DisplayIcon", b"C:\\Program Files\\Notepad++\\notepad++.exe,0");
        registry::set_string(&format!("{HKCU}\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Next"), "DisplayIcon", b"\"C:\\Users\\ann\\Next\\NotepadNext.exe\"");
        registry::set_string(&format!("{HKCU}\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Next"), "UninstallString", b"x");
        registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Tool", "DisplayIcon", b"C:\\Tool\\uninst.exe,0");
        let names: Vec<String> = candidates(".txt", HKCU).into_iter().map(|h| h.name).collect();
        assert_eq!(names, ["Notepad++", "NotepadNext"]);
        // Chosen: .txt files open with it from now on.
        let next = candidates(".txt", HKCU).into_iter().find(|h| h.name == "NotepadNext").unwrap();
        choose(".txt", &next, HKCU);
        assert_eq!(open_command("C:\\a.txt", "open", "", HKCU).unwrap(), ("C:\\Users\\ann\\Next\\NotepadNext.exe".to_string(), "\"C:\\a.txt\"".to_string()));
        assert_eq!(extensions(HKCU), [".txt"]);
        let _ = std::fs::remove_dir_all(root);
    }

    const APP_PATHS_MACHINE: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths";

    /// As the VLC, Firefox and Notepad++ installers register themselves
    /// (#581): `App Paths\NAME.exe`, the program in full, Firefox with a
    /// `Path` value.
    fn installers_register(root: &std::path::Path) {
        registry::set_string(&format!("{APP_PATHS_MACHINE}\\vlc.exe"), "", b"C:\\Program Files\\VideoLAN\\VLC\\vlc.exe");
        registry::set_string(&format!("{APP_PATHS_MACHINE}\\firefox.exe"), "", b"C:\\Program Files\\Mozilla Firefox\\firefox.exe");
        registry::set_string(&format!("{APP_PATHS_MACHINE}\\firefox.exe"), "Path", b"C:\\Program Files\\Mozilla Firefox;");
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\App Paths\\notepad++.exe"), "", b"\"C:\\Program Files (x86)\\Notepad++\\notepad++.exe\"");
        for dir in ["Program Files/VideoLAN/VLC", "Program Files/Mozilla Firefox", "Program Files (x86)/Notepad++"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("Program Files/VideoLAN/VLC/vlc.exe"), b"MZ").unwrap();
        std::fs::write(root.join("Program Files/Mozilla Firefox/firefox.exe"), b"MZ").unwrap();
        std::fs::write(root.join("Program Files (x86)/Notepad++/notepad++.exe"), b"MZ").unwrap();
    }

    fn on_drive(root: &std::path::Path) -> impl Fn(&str) -> bool + '_ {
        move |guest: &str| {
            let rest = guest.strip_prefix("C:").unwrap_or(guest).trim_start_matches('\\').replace('\\', "/");
            // (Case-insensitively, as FAT: the names here are written as typed.)
            let mut at = root.to_path_buf();
            for part in rest.split('/').filter(|p| !p.is_empty()) {
                let Some(found) = std::fs::read_dir(&at).ok().and_then(|d| d.flatten().find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part))) else {
                    return false;
                };
                at = found.path();
            }
            at.is_file()
        }
    }

    #[test]
    fn app_paths_name_programs_by_their_file_name() {
        let root = drive("apppaths");
        installers_register(&root);
        let vlc = app_path("vlc", HKCU).unwrap();
        assert_eq!((vlc.program.as_str(), vlc.path.as_deref()), ("C:\\Program Files\\VideoLAN\\VLC\\vlc.exe", None));
        assert_eq!(app_path("VLC.EXE", HKCU), Some(vlc));
        assert_eq!(app_path("firefox", HKCU).unwrap().path.as_deref(), Some("C:\\Program Files\\Mozilla Firefox"));
        // The 32-bit view's, quotes and all; a `++` name is no extension.
        assert_eq!(app_path("notepad++", HKCU).unwrap().program, "C:\\Program Files (x86)\\Notepad++\\notepad++.exe");
        assert_eq!(app_path("nothing", HKCU), None);
        // The user's own key comes first.
        registry::set_string(&format!("{HKCU}\\Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\vlc.exe"), "", b"C:\\Users\\ann\\vlc\\vlc.exe");
        assert_eq!(app_path("vlc", HKCU).unwrap().program, "C:\\Users\\ann\\vlc\\vlc.exe");
        assert_eq!(app_path("vlc", "HKEY_USERS\\S-1-5-21-1-2-3-1002").unwrap().program, "C:\\Program Files\\VideoLAN\\VLC\\vlc.exe", "not another user's");
        assert_eq!(app_path_names(HKCU), ["firefox", "notepad++", "vlc"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_bare_name_is_found_under_app_paths_then_in_the_folders() {
        let root = drive("findprogram");
        installers_register(&root);
        std::fs::write(root.join("WINDOWS").join("NOTEPAD.EXE"), b"MZ").unwrap();
        std::fs::create_dir_all(root.join("Tools")).unwrap();
        std::fs::write(root.join("Tools").join("vlc.bat"), b"@echo off").unwrap();
        let is_file = on_drive(&root);
        let dirs = vec!["C:\\".to_string(), "C:\\WINDOWS".to_string()];
        let find = |name: &str, dirs: &[String]| find_program(name, dirs, Some(HKCU), &is_file).map(|f| f.program);
        assert_eq!(find("notepad", &dirs).as_deref(), Some("C:\\WINDOWS\\notepad.exe"));
        assert_eq!(find("notepad.exe", &dirs).as_deref(), Some("C:\\WINDOWS\\notepad.exe"));
        assert_eq!(find("vlc", &dirs).as_deref(), Some("C:\\Program Files\\VideoLAN\\VLC\\vlc.exe"), "App Paths");
        assert_eq!(find("firefox.exe", &dirs).as_deref(), Some("C:\\Program Files\\Mozilla Firefox\\firefox.exe"));
        assert_eq!(find("notepad++", &dirs).as_deref(), Some("C:\\Program Files (x86)\\Notepad++\\notepad++.exe"));
        // App Paths comes before a folder on PATH, as Windows looks (#2400);
        // the key's program gone, the folder's is found.
        let with_tools = vec!["C:\\WINDOWS".to_string(), "C:\\Tools\\".to_string()];
        assert_eq!(find("vlc", &with_tools).as_deref(), Some("C:\\Program Files\\VideoLAN\\VLC\\vlc.exe"));
        std::fs::remove_file(root.join("Program Files/VideoLAN/VLC/vlc.exe")).unwrap();
        assert_eq!(find("vlc", &with_tools).as_deref(), Some("C:\\Tools\\vlc.bat"));
        // A key whose program is gone finds nothing; a path is the caller's.
        registry::set_string(&format!("{APP_PATHS_MACHINE}\\gone.exe"), "", b"C:\\Gone\\gone.exe");
        assert_eq!(find("gone", &dirs), None);
        assert_eq!(find("C:\\WINDOWS\\NOTEPAD.EXE", &dirs), None);
        assert_eq!(find("https://example.com/", &dirs), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_programs_app_paths_folders_come_first_on_its_path() {
        let root = drive("apppathenv");
        installers_register(&root);
        let firefox = "C:\\Program Files\\Mozilla Firefox\\firefox.exe";
        assert_eq!(app_path_env(firefox, "C:\\WINDOWS", HKCU), "C:\\Program Files\\Mozilla Firefox;C:\\WINDOWS");
        assert_eq!(app_path_env(&format!("\"{firefox}\""), "", HKCU), "C:\\Program Files\\Mozilla Firefox");
        assert_eq!(app_path_env("C:\\Program Files\\VideoLAN\\VLC\\vlc.exe", "C:\\WINDOWS", HKCU), "C:\\WINDOWS", "no Path value");
        assert_eq!(app_path_env("C:\\Other\\firefox.exe", "C:\\WINDOWS", HKCU), "C:\\WINDOWS", "another program of that name");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn shell_execute_of_a_bare_name_starts_the_app_paths_program() {
        let root = drive("shellexec");
        installers_register(&root);
        let ctx = crate::win32::ApiContext::default();
        ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
        let (file, params) = for_shell_execute(&ctx, b"open", b"vlc", b"--fullscreen", b"");
        assert_eq!((file.as_slice(), params.as_slice()), (b"C:\\Program Files\\VideoLAN\\VLC\\vlc.exe".as_slice(), b"--fullscreen".as_slice()));
        let (file, _) = for_shell_execute(&ctx, b"", b"firefox.exe", b"", b"");
        assert_eq!(file, b"C:\\Program Files\\Mozilla Firefox\\firefox.exe");
        // What is nowhere stays as it was (and fails as before).
        assert_eq!(for_shell_execute(&ctx, b"open", b"nothing", b"", b"").0, b"nothing");
        assert_eq!(ctx.shared.borrow().last_error, 0, "looking is no failure");
        let _ = std::fs::remove_dir_all(root);
    }

    /// #671: ShellExecute of `cmd.exe` by name from a 32-bit program under
    /// WOW64 finds it in its system folder through its file system
    /// redirector (SysWOW64's), not OTW's SYSTEM one, the 64-bit System32;
    /// a 64-bit program finds System32's in SYSTEM.
    #[test]
    fn shell_execute_of_cmd_by_name_finds_the_callers_kind() {
        let root = drive("shellexec-wow64");
        for (folder, file) in [("WINDOWS/SYSTEM", "CMD.EXE"), ("WINDOWS/SysWOW64", "cmd.exe")] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join(file), b"MZ").unwrap();
        }
        let ctx = crate::win32::ApiContext::default();
        ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
        ctx.shared.borrow_mut().needs_nt = true;
        let found = shell_execute_search(&ctx, "cmd.exe", HKCU, b"").unwrap().program;
        assert!(found.eq_ignore_ascii_case("C:\\WINDOWS\\SYSTEM32\\cmd.exe"), "{found}");
        assert_eq!(crate::win32::crt::Paths::of(&ctx).absolute(found.as_bytes()), b"C:\\WINDOWS\\SysWOW64\\cmd.exe");
        // A 64-bit program: SYSTEM's, its System32.
        let ctx = crate::win32::ApiContext::default();
        ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
        ctx.shared.borrow_mut().x64 = true;
        let found = shell_execute_search(&ctx, "cmd", HKCU, b"").unwrap().program;
        assert!(found.to_ascii_uppercase().starts_with("C:\\WINDOWS\\SYSTEM"), "{found}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn urls_open_with_the_program_of_their_scheme() {
        // A drive of its own: `a_url_opens_in_the_browser_the_user_chose`'s
        // ("url") was removed under it when they ran at once.
        let root = drive("scheme");
        class(MACHINE, "http", "\"C:\\Program Files\\Mozilla Firefox\\firefox.exe\" -osint -url \"%1\"");
        let (program, args) = open_command("http://example.com/", "open", "", HKCU).unwrap();
        assert_eq!(program, "C:\\Program Files\\Mozilla Firefox\\firefox.exe");
        assert_eq!(args, "-osint -url \"http://example.com/\"");
        let _ = std::fs::remove_dir_all(root);
    }
}
