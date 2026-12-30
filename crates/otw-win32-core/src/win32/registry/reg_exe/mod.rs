//! REG.EXE, built in (#2848): `reg query|add|delete|copy|compare|export|
//! import` on the one registry every program uses, with what the process's
//! token and view (32- or 64-bit, `/reg:32`, `/reg:64`) allow; `save`,
//! `restore`, `load` and `unload` check their arguments and then fail as
//! the registry functions do, for want of the backup and restore
//! privileges (`connect`).
//!
//! The layout of what `query` and `compare` print, the exit codes, the
//! value types' text, the data `add` takes and the `.reg` files were
//! measured (`scripts/windows-oracle/reg2848.ps1`, testdata
//! `reg2848-windows.txt`): programs parse them. The error lines, prompts
//! and help are OTW's own words. Unlike Windows, a prompt that meets the
//! end of its input is answered "no" (Windows 10 asks for ever).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

mod data;
mod edit;
mod files;
mod query;
#[cfg(test)]
mod tests;

/// What reg.exe needs from the process it runs in.
pub trait Io {
    /// Text for the standard output (lines end with `\r\n`).
    fn out(&mut self, text: &str);
    /// Text for the standard error.
    fn err(&mut self, text: &str);
    /// A line of the standard input without its ending; `None` at its end.
    fn line(&mut self) -> Option<String>;
    /// A file's bytes; the error code when it cannot be read.
    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, u32>;
    /// Make or replace a file.
    fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), u32>;
    fn file_exists(&mut self, path: &str) -> bool;
}

/// Who runs it.
pub struct Who {
    pub token: Token,
    /// A 32-bit process under WOW64: it sees the 32-bit view.
    pub x86: bool,
    /// This computer's name, for `\\name\HKLM\...`.
    pub computer: String,
}

/// Why a command ended without doing its work.
enum Failure {
    /// The command line is not one of the command's.
    Syntax,
    /// A message of its own, followed by the pointer to the help.
    Usage(&'static str),
    /// A message.
    Message(&'static str),
    /// A registry or file error code.
    Code(u32),
}

/// The exit code, or what went wrong.
type Outcome = Result<u32, Failure>;

const NOT_FOUND_TEXT: &str = "The registry key or value was not found.";

fn message(code: u32) -> &'static str {
    match code {
        NOT_FOUND => NOT_FOUND_TEXT,
        ACCESS_DENIED => "Access is denied.",
        1314 => "A required privilege is not held by this process.",
        53 => "The network path was not found.",
        INVALID_PARAMETER => "The parameter is not valid.",
        _ => "The registry or the file could not be used.",
    }
}

/// The line `add`, `delete` and the others end with: the system's text for
/// no error, ended as Windows ends it (`\r\r\n`).
const DONE: &str = "The operation completed successfully.\r\r\n";
const CANCELED: &str = "The operation was canceled.\r\r\n";

const COMMANDS: [&str; 12] = ["query", "add", "delete", "copy", "save", "load", "unload", "restore", "compare", "export", "import", "flags"];

/// Run reg with its arguments (the program's name not among them): the
/// exit code.
pub fn run(io: &mut dyn Io, who: &Who, words: &[String]) -> u32 {
    set_current_user(&who.token.hkcu());
    let Some(first) = words.first() else {
        io.err("ERROR: Wrong command line.\r\nType \"REG /?\" for usage.\r\n");
        return 1;
    };
    if is_help(first) {
        io.out(HELP);
        return 0;
    }
    let command = first.to_ascii_lowercase();
    if !COMMANDS.contains(&command.as_str()) {
        io.err("ERROR: Unknown operation.\r\nType \"REG /?\" for usage.\r\n");
        return 1;
    }
    let rest = &words[1..];
    if rest.iter().any(|w| is_help(w)) {
        io.out(usage(&command));
        return 0;
    }
    let outcome = match command.as_str() {
        "query" => query::run(io, who, rest),
        "add" => edit::add(io, who, rest),
        "delete" => edit::delete(io, who, rest),
        "copy" => edit::copy(io, who, rest),
        "compare" => edit::compare(io, who, rest),
        "export" => files::export(io, who, rest),
        "import" => files::import(io, who, rest),
        "save" | "restore" | "load" | "unload" => files::hive(who, &command, rest),
        _ => Err(Failure::Message("REG FLAGS is not supported: OTW keeps no registry reflection flags.")),
    };
    match outcome {
        Ok(code) => code,
        Err(failure) => {
            let help = format!("Type \"REG {} /?\" for usage.\r\n", command.to_ascii_uppercase());
            let text = match failure {
                Failure::Syntax => format!("ERROR: Wrong command line.\r\n{help}"),
                Failure::Usage(text) => format!("ERROR: {text}\r\n{help}"),
                Failure::Message(text) => format!("ERROR: {text}\r\n"),
                Failure::Code(code) => format!("ERROR: {}\r\n", message(code)),
            };
            io.err(&text);
            1
        }
    }
}

fn is_help(word: &str) -> bool {
    matches!(word, "/?" | "-?")
}

const HELP: &str = "\r\nREG operation [parameters]\r\n\r\n  Operations: QUERY, ADD, DELETE, COPY, COMPARE, EXPORT, IMPORT,\r\n              SAVE, RESTORE, LOAD, UNLOAD\r\n\r\n  Exit code: 0 done, 1 failed (COMPARE: 2 the keys differ).\r\n  REG operation /? tells an operation's parameters.\r\n";

fn usage(command: &str) -> &'static str {
    match command {
        "query" => "\r\nREG QUERY key [/v [name] | /ve] [/s] [/f text [/k] [/d] [/c] [/e]] [/t type] [/z] [/se separator] [/reg:32 | /reg:64]\r\n",
        "add" => "\r\nREG ADD key [/v name | /ve] [/t type] [/s separator] [/d data] [/f] [/reg:32 | /reg:64]\r\n",
        "delete" => "\r\nREG DELETE key [/v name | /ve | /va] [/f] [/reg:32 | /reg:64]\r\n",
        "copy" => "\r\nREG COPY source destination [/s] [/f] [/reg:32 | /reg:64]\r\n",
        "compare" => "\r\nREG COMPARE key1 key2 [/v name | /ve] [/s] [/oa | /od | /os | /on] [/reg:32 | /reg:64]\r\n\r\n  Exit code: 0 the same, 2 different, 1 failed.\r\n",
        "export" => "\r\nREG EXPORT key file [/y] [/reg:32 | /reg:64]\r\n",
        "import" => "\r\nREG IMPORT file [/reg:32 | /reg:64]\r\n",
        "save" => "\r\nREG SAVE key file [/y] [/reg:32 | /reg:64]\r\n\r\n  Needs the backup privilege, which OTW gives no process.\r\n",
        "restore" => "\r\nREG RESTORE key file [/reg:32 | /reg:64]\r\n\r\n  Needs the restore privilege, which OTW gives no process.\r\n",
        "load" => "\r\nREG LOAD key file [/reg:32 | /reg:64]\r\n\r\n  Needs the restore privilege, which OTW gives no process.\r\n",
        "unload" => "\r\nREG UNLOAD key\r\n\r\n  Needs the restore privilege, which OTW gives no process.\r\n",
        _ => "\r\nREG FLAGS is not supported.\r\n",
    }
}

/// A command's options, after its names.
#[derive(Default)]
struct Options {
    /// The words that are not options: keys and files.
    names: Vec<String>,
    /// `/v` with its name (`None`: `/v` alone).
    value: Option<Option<String>>,
    /// The options without a value, lower case (`ve`, `s`, `f`...).
    flags: Vec<String>,
    kind: Option<String>,
    data: Option<String>,
    separator: Option<String>,
    find: Option<String>,
    /// KEY_WOW64_32KEY or KEY_WOW64_64KEY of `/reg:`.
    view: u32,
}

impl Options {
    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }

    /// The value `/v` or `/ve` names ("" the default one).
    fn named(&self) -> Option<&str> {
        match &self.value {
            Some(name) => name.as_deref(),
            None => self.flag("ve").then_some(""),
        }
    }
}

/// Read `words`: `names` positional words at most, the options of `flags`
/// (no value) and `valued` (a value after them). `/s` is a flag or the
/// separator as the command has it. Each at most once.
fn options(words: &[String], names: usize, flags: &[&str], valued: &[&str]) -> Result<Options, Failure> {
    let mut found = Options::default();
    let mut seen: Vec<String> = Vec::new();
    let mut words = words.iter().peekable();
    while let Some(word) = words.next() {
        let Some(option) = word.strip_prefix('/').or_else(|| word.strip_prefix('-')) else {
            if found.names.len() == names {
                return Err(Failure::Syntax);
            }
            found.names.push(word.clone());
            continue;
        };
        let option = option.to_ascii_lowercase();
        let view = match option.as_str() {
            "reg:32" => Some(KEY_WOW64_32KEY),
            "reg:64" => Some(KEY_WOW64_64KEY),
            _ => None,
        };
        if let Some(view) = view {
            if found.view != 0 {
                return Err(Failure::Syntax);
            }
            found.view = view;
            continue;
        }
        if seen.contains(&option) {
            return Err(Failure::Syntax);
        }
        seen.push(option.clone());
        if flags.contains(&option.as_str()) {
            found.flags.push(option);
            continue;
        }
        if !valued.contains(&option.as_str()) {
            return Err(Failure::Syntax);
        }
        // `query /f text /v`: `/v` alone searches the value names.
        if option == "v" && words.peek().is_none_or(|next| next.starts_with('/')) {
            found.value = Some(None);
            continue;
        }
        let value = words.next().ok_or(Failure::Syntax)?.clone();
        match option.as_str() {
            "v" => found.value = Some(Some(value)),
            "t" => found.kind = Some(value),
            "d" => found.data = Some(value),
            "s" | "se" => found.separator = Some(value),
            _ => found.find = Some(value),
        }
    }
    if found.names.len() != names || (found.value.is_some() && found.flag("ve")) {
        return Err(Failure::Syntax);
    }
    Ok(found)
}

/// A key the command line names, in the view it is read and written in.
#[derive(Clone)]
struct Target {
    /// The key as the registry functions reach it.
    path: Vec<String>,
    /// Its name as printed: the root's long name, then as it was given.
    shown: String,
    /// The name of its root alone.
    root: &'static str,
}

impl Target {
    /// Its name below the root ("" the root itself).
    fn below_root(&self) -> &str {
        self.shown[self.root.len()..].trim_start_matches('\\')
    }

    fn is_root(&self) -> bool {
        self.below_root().is_empty()
    }

    /// Its subkey `name`.
    fn child(&self, who: &Who, view: u32, name: &str) -> Target {
        let mut path = self.path.clone();
        path.push(name.to_owned());
        Target { path: in_view(path, view, who.x86), shown: format!("{}\\{name}", self.shown), root: self.root }
    }

    /// The keys a read of it looks at, or why it may not be read.
    fn read_paths(&self, who: &Who) -> Result<Vec<Vec<String>>, u32> {
        if !may_read(&who.token, &self.path) {
            return Err(ACCESS_DENIED);
        }
        Ok(view_read_paths(&who.token, &self.path, who.x86))
    }

    /// Its values and the names of its subkeys (these sorted, as Windows
    /// keeps them).
    fn read(&self, who: &Who) -> Result<(Vec<Value>, Vec<String>), u32> {
        let paths = self.read_paths(who)?;
        with(|r| {
            let values = merged_values(&r.root, &paths).ok_or(NOT_FOUND)?;
            let mut subkeys = merged_subkeys(&r.root, &paths).ok_or(NOT_FOUND)?;
            subkeys.sort_by_key(|name| name.to_uppercase());
            Ok((values, subkeys))
        })
    }
}

/// The roots by their long and short names, and each one's handle.
const ROOTS: [(&str, &str, u32); 5] = [
    ("HKEY_LOCAL_MACHINE", "HKLM", 0x8000_0002),
    ("HKEY_CURRENT_USER", "HKCU", 0x8000_0001),
    ("HKEY_CLASSES_ROOT", "HKCR", 0x8000_0000),
    ("HKEY_USERS", "HKU", 0x8000_0003),
    ("HKEY_CURRENT_CONFIG", "HKCC", 0x8000_0005),
];

/// The key `text` names: `[\\computer\]ROOT[\sub\key]`.
fn target(who: &Who, view: u32, text: &str) -> Result<Target, Failure> {
    let mut rest = text;
    let mut remote = false;
    if let Some(after) = text.strip_prefix("\\\\") {
        let (machine, after) = after.split_once('\\').ok_or(Failure::Usage("The key name is not valid."))?;
        if !connect::is_this_machine(Some(machine), &who.computer) && !machine.eq_ignore_ascii_case("localhost") && machine != "." {
            return Err(Failure::Code(53));
        }
        remote = true;
        rest = after;
    }
    let rest = rest.trim_end_matches('\\');
    let (root, sub) = rest.split_once('\\').unwrap_or((rest, ""));
    let &(long, _, handle) = ROOTS
        .iter()
        .find(|(long, short, _)| root.eq_ignore_ascii_case(long) || root.eq_ignore_ascii_case(short))
        .ok_or(Failure::Usage("The key name is not valid."))?;
    if remote && !matches!(handle, 0x8000_0002 | 0x8000_0003) {
        return Err(Failure::Usage("The key name is not valid."));
    }
    if sub.split('\\').any(|part| part.is_empty()) && !sub.is_empty() {
        return Err(Failure::Usage("The key name is not valid."));
    }
    let mut path = root_path(handle).unwrap_or_default();
    path.extend(split(sub));
    let shown = if sub.is_empty() { long.to_owned() } else { format!("{long}\\{sub}") };
    Ok(Target { path: in_view(path, view, who.x86), shown, root: long })
}

/// The `yes`, `no` or (with `all`) `all` a prompt is answered with: asked
/// again at any other line, "no" at the end of the input.
fn ask(io: &mut dyn Io, question: &str, all: bool) -> Answer {
    for _ in 0..16 {
        io.out(question);
        let Some(line) = io.line() else { break };
        match line.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => return Answer::Yes,
            "n" | "no" => return Answer::No,
            "a" | "all" if all => return Answer::All,
            _ => {}
        }
    }
    Answer::No
}

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Yes,
    No,
    All,
}

/// Make the key at `path`, as `token` may; its write target.
fn make_key(token: &Token, path: &[String]) -> Result<Vec<String>, u32> {
    let target = write_target(token, path)?;
    with(|r| {
        if !r.root.create(&target) {
            r.changed(&target);
            key_made(token, &target);
        }
    });
    Ok(target)
}

/// Set a value of the key at `path`, made if need be.
fn set_value(token: &Token, path: &[String], name: &str, kind: u32, data: Vec<u8>) -> Result<(), u32> {
    let target = make_key(token, path)?;
    with(|r| {
        r.root.find_mut(&target).expect("made").set_value(name, kind, data);
        r.changed(&target);
    });
    Ok(())
}

/// Delete the key at `path` and everything under it; a 32-bit program's
/// key from before the 32-bit view was its own is in the 64-bit one.
fn delete_tree(who: &Who, path: &[String]) -> u32 {
    let status = delete_key_at(&who.token, path, true);
    match wow64_fallback(path) {
        Some(native) if status == NOT_FOUND && who.x86 => delete_key_at(&who.token, &native, true),
        _ => status,
    }
}
