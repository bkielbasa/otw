//! Simple versions of the other programs a command prompt is used with:
//! `timeout`, `choice`, `attrib` and `xcopy`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::exec::split_words;
use super::files::Args;
use super::host::{attr, Error, Stamp};
use super::path::{self, has_wildcards};
use super::{Cmd, Io};

/// The exit code of a program Ctrl+C ended (STATUS_CONTROL_C_EXIT), as
/// `timeout` ends.
const CONTROL_C_EXIT: i32 = 0xC000_013Au32 as i32;

const TIMEOUT_RANGE: &str = "ERROR: Invalid value for timeout (/T) specified. Valid range is -1 to 99999.";

/// A date as `xcopy /d:` takes it: `MM-DD-YYYY` or `MM/DD/YYYY`.
fn parse_date(text: &str) -> Option<Stamp> {
    let mut parts = text.split(['-', '/']).map(|p| p.parse::<u16>().ok());
    let (month, day, year) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let year = if year < 100 { year + if year < 80 { 2000 } else { 1900 } } else { year };
    Some(Stamp { year, month: month as u8, day: day as u8, ..Stamp::default() })
}

/// The attribute bit a letter of `attrib` stands for.
fn attribute_bit(letter: char) -> u32 {
    match letter.to_ascii_lowercase() {
        'r' => attr::READONLY,
        'a' => attr::ARCHIVE,
        's' => attr::SYSTEM,
        'h' => attr::HIDDEN,
        'i' => attr::NOT_INDEXED,
        _ => 0,
    }
}

/// What `xcopy` does to one name it found.
enum Step {
    Dir(String),
    File { source: String, relative: String },
}

impl Cmd<'_> {
    /// `timeout [/t] seconds [/nobreak]`: count down, until a key is
    /// pressed (unless `/nobreak`).
    pub(super) fn timeout(&mut self, args: &str, io: Io) -> i32 {
        let words = split_words(args);
        let (mut seconds, mut nobreak) = (None, false);
        let mut i = 0;
        while i < words.len() {
            let word = words[i].to_ascii_lowercase();
            if word == "/t" || word == "-t" {
                i += 1;
                match words.get(i) {
                    Some(value) => seconds = Some(value.clone()),
                    None => {
                        self.errln(io, "ERROR: Invalid syntax. Value expected for '/T'.\r\nType \"TIMEOUT /?\" for usage.");
                        return 1;
                    }
                }
            } else if word == "/nobreak" || word == "-nobreak" {
                nobreak = true;
            } else if word.starts_with('/') {
                self.errln(io, &format!("ERROR: Invalid syntax. Invalid argument/option - '{}'.\r\nType \"TIMEOUT /?\" for usage.", words[i]));
                return 1;
            } else {
                seconds = Some(words[i].clone());
            }
            i += 1;
        }
        let Some(seconds) = seconds else {
            self.errln(io, "ERROR: Invalid syntax. Value expected for '/T'.\r\nType \"TIMEOUT /?\" for usage.");
            return 1;
        };
        let Some(seconds) = seconds.parse::<i32>().ok().filter(|n| (-1..=99999).contains(n)) else {
            self.errln(io, TIMEOUT_RANGE);
            return 1;
        };
        if !self.host.is_console(io.stdin) {
            self.errln(io, "ERROR: Input redirection is not supported, exiting the process immediately.");
            return 1;
        }
        let ending = if nobreak { "press CTRL+C to quit" } else { "press a key to continue" };
        self.out(io, "\r\n");
        if seconds < 0 {
            self.out(io, &format!("Waiting indefinitely, {ending} ..."));
            if nobreak {
                while !self.ctrl_c_seen() {
                    self.host.sleep(1000);
                }
                return CONTROL_C_EXIT;
            }
            self.host.wait_key(io.stdin);
            if self.ctrl_c_seen() {
                return CONTROL_C_EXIT;
            }
            self.out(io, "\r\n");
            return 0;
        }
        // The count keeps its width, so that a shorter number written
        // over a longer one leaves nothing of it.
        let width = seconds.to_string().len();
        for left in (0..=seconds).rev() {
            let lead = if left == seconds { "" } else { "\r" };
            self.out(io, &format!("{lead}Waiting for {left:>width$} seconds, {ending} ..."));
            if left == 0 {
                break;
            }
            // Ctrl+C ends `timeout` as it ends any program: no new line,
            // and a batch file asks whether to go on.
            if nobreak {
                self.host.sleep(1000);
                if self.ctrl_c_seen() {
                    return CONTROL_C_EXIT;
                }
            } else if self.host.read_key_timeout(io.stdin, 1000).is_some() {
                break;
            } else if self.ctrl_c_seen() {
                return CONTROL_C_EXIT;
            }
        }
        self.out(io, "\r\n");
        0
    }

    /// `choice [/c choices] [/n] [/cs] [/t seconds /d choice] [/m text]`:
    /// ERRORLEVEL is the position (from 1) of the key chosen.
    pub(super) fn choice(&mut self, args: &str, io: Io) -> i32 {
        let words = split_words(args);
        let mut choices = "YN".to_string();
        let (mut hide, mut sensitive, mut message) = (false, false, String::new());
        let (mut timeout, mut default) = (None, None);
        let mut i = 0;
        let syntax = |me: &mut Self, what: &str| {
            me.errln(io, &format!("ERROR: Invalid syntax. {what}\r\nType \"CHOICE /?\" for usage."));
            255
        };
        while i < words.len() {
            let word = words[i].clone();
            let lower = word.to_ascii_lowercase();
            // `/c:abc` and `/c abc` both take their value.
            let (name, inline) = match lower.find(':') {
                Some(at) if lower.starts_with('/') => (lower[..at].to_string(), Some(path::unquote(&word[at + 1..]))),
                _ => (lower.clone(), None),
            };
            match name.as_str() {
                "/n" => hide = true,
                "/cs" => sensitive = true,
                "/c" | "/t" | "/d" | "/m" => {
                    let value = match inline {
                        Some(value) => value,
                        None => {
                            i += 1;
                            match words.get(i) {
                                Some(value) => path::unquote(value),
                                None => return syntax(self, &format!("Value expected for '{}'.", name.to_ascii_uppercase())),
                            }
                        }
                    };
                    match name.as_str() {
                        "/c" => choices = value,
                        "/t" => match value.parse::<u32>().ok().filter(|n| *n <= 9999) {
                            Some(n) => timeout = Some(n),
                            None => return syntax(self, "Invalid value for timeout (/T) specified. Valid range is 0 - 9999."),
                        },
                        "/d" => default = value.chars().next(),
                        _ => message = value,
                    }
                }
                _ if lower.starts_with('/') => {
                    return syntax(self, &format!("Invalid argument/option - '{word}'."));
                }
                _ => message_word(&mut message, &word),
            }
            i += 1;
        }
        if choices.is_empty() {
            return syntax(self, "Value expected for '/C'.");
        }
        if !sensitive {
            choices = choices.to_ascii_uppercase();
        }
        let fold = |c: char| if sensitive { c } else { c.to_ascii_uppercase() };
        let position = |c: char| choices.chars().position(|x| fold(x) == fold(c));
        if timeout.is_some() != default.is_some() {
            return syntax(self, "The timeout (/T) and the default choice (/D) must be given together.");
        }
        if let Some(d) = default {
            if position(d).is_none() {
                return syntax(self, "The default choice (/D) is not one of the choices.");
            }
        }
        let mut prompt = message.clone();
        if !hide {
            let list: Vec<String> = choices.chars().map(|c| c.to_string()).collect();
            if !prompt.is_empty() {
                prompt.push(' ');
            }
            prompt.push_str(&format!("[{}]?", list.join(",")));
        }
        self.out(io, &prompt);
        let chosen = loop {
            let key = match timeout {
                Some(seconds) => match self.host.read_key_timeout(io.stdin, seconds * 1000) {
                    Some(key) => Some(key),
                    None if self.ctrl_c_seen() => None,
                    None => default,
                },
                None => self.host.read_key(io.stdin),
            };
            let Some(key) = key else {
                self.out(io, "\r\n");
                // Ctrl+C: ERRORLEVEL 0, as Microsoft documents it.
                return if self.ctrl_c_seen() { 0 } else { 255 };
            };
            if let Some(at) = position(key) {
                break at;
            }
        };
        let shown = choices.chars().nth(chosen).unwrap_or(' ');
        self.out(io, &format!("{shown}\r\n"));
        chosen as i32 + 1
    }

    /// `attrib [+r|-r] [+a|-a] [+s|-s] [+h|-h] [+i|-i] [files] [/s] [/d]`.
    pub(super) fn attrib(&mut self, args: &str, io: Io) -> i32 {
        let (mut set, mut clear) = (0u32, 0u32);
        let (mut recurse, mut dirs) = (false, false);
        let mut targets = Vec::new();
        for word in split_words(args) {
            let lower = word.to_ascii_lowercase();
            match lower.as_str() {
                "/s" => recurse = true,
                "/d" => dirs = true,
                "/l" => {}
                _ if lower.len() == 2 && (lower.starts_with('+') || lower.starts_with('-')) && attribute_bit(lower.as_bytes()[1] as char) != 0 => {
                    let bit = attribute_bit(lower.as_bytes()[1] as char);
                    if lower.starts_with('+') {
                        set |= bit;
                        clear &= !bit;
                    } else {
                        clear |= bit;
                        set &= !bit;
                    }
                }
                _ if lower.starts_with('/') => {
                    self.errln(io, &format!("Invalid switch - {}", &word[1..]));
                    return 1;
                }
                _ => targets.push(word),
            }
        }
        if targets.is_empty() {
            targets.push("*".to_string());
        }
        let mut code = 0;
        for target in &targets {
            let full = self.full_path(target);
            let (root, pattern) = (path::parent(&full), path::file_name(&full).to_string());
            let mut folders = vec![root];
            let mut found = false;
            let mut i = 0;
            while i < folders.len() {
                let folder = folders[i].clone();
                i += 1;
                let entries = self.host.list_dir(&folder).unwrap_or_default();
                if recurse {
                    folders.extend(entries.iter().filter(|e| e.meta.is_dir()).map(|e| path::join(&folder, &e.name)));
                }
                for entry in entries {
                    if !path::matches(&pattern, &entry.name) || (entry.meta.is_dir() && !dirs && has_wildcards(&pattern)) {
                        continue;
                    }
                    found = true;
                    let file = path::join(&folder, &entry.name);
                    let attributes = entry.meta.attributes;
                    if set | clear == 0 {
                        let mut field = vec![' '; 12];
                        for (at, bit, letter) in [
                            (0, attr::ARCHIVE, 'A'),
                            (3, attr::SYSTEM, 'S'),
                            (4, attr::HIDDEN, 'H'),
                            (5, attr::READONLY, 'R'),
                            (8, attr::NOT_INDEXED, 'I'),
                        ] {
                            if attributes & bit != 0 {
                                field[at] = letter;
                            }
                        }
                        let field: String = field.into_iter().collect();
                        self.outln(io, &format!("{field}{file}"));
                        continue;
                    }
                    if attributes & attr::SYSTEM != 0 && clear & attr::SYSTEM == 0 {
                        self.errln(io, &format!("Not resetting system file - {file}"));
                        continue;
                    }
                    if attributes & attr::HIDDEN != 0 && clear & attr::HIDDEN == 0 {
                        self.errln(io, &format!("Not resetting hidden file - {file}"));
                        continue;
                    }
                    let new = (attributes & !clear) | set;
                    if new != attributes {
                        if let Err(error) = self.host.set_attributes(&file, new) {
                            self.errln(io, &format!("{file}\r\n{}", error.message()));
                            code = 1;
                        }
                    }
                }
            }
            if !found {
                self.errln(io, &format!("File not found - {}", path::unquote(target)));
                code = 1;
            }
        }
        code
    }

    /// Make a directory and those it is in.
    fn ensure_dir(&mut self, full: &str) -> Result<(), Error> {
        if self.is_dir(full) {
            return Ok(());
        }
        if !path::is_root(full) {
            self.ensure_dir(&path::parent(full))?;
        }
        self.host.create_dir(full)
    }

    /// What `xcopy /s`, `/e` and `/t` copy: the files of a directory
    /// that match, then those of the directories in it.
    fn xcopy_walk(&mut self, dir: &str, relative: &str, pattern: &str, options: &Args, steps: &mut Vec<Step>) -> bool {
        let all = options.has("h");
        let (archive_only, deep) = (options.has("m") || options.has("a"), options.has("s") || options.has("e"));
        let entries = self.host.list_dir(dir).unwrap_or_default();
        let mut any = false;
        let mut mine = Vec::new();
        for entry in &entries {
            let hidden = entry.meta.attributes & (attr::HIDDEN | attr::SYSTEM) != 0;
            if entry.meta.is_dir() || !path::matches(pattern, &entry.name) || (hidden && !all) {
                continue;
            }
            if archive_only && entry.meta.attributes & attr::ARCHIVE == 0 {
                continue;
            }
            any = true;
            mine.push(Step::File { source: path::join(dir, &entry.name), relative: join_relative(relative, &entry.name) });
        }
        if !options.has("t") {
            steps.append(&mut mine);
        }
        if deep {
            for entry in &entries {
                let hidden = entry.meta.attributes & (attr::HIDDEN | attr::SYSTEM) != 0;
                if !entry.meta.is_dir() || (hidden && !all) {
                    continue;
                }
                let below = join_relative(relative, &entry.name);
                let mark = steps.len();
                let sub_any = self.xcopy_walk(&path::join(dir, &entry.name), &below, pattern, options, steps);
                if sub_any || options.has("e") {
                    steps.insert(mark, Step::Dir(below));
                }
                any |= sub_any;
            }
        }
        any
    }

    /// The strings `xcopy /exclude:file1[+file2]...` reads from its files,
    /// one per line (lower case): `Err` with the file it could not read.
    fn xcopy_excludes(&mut self, args: &str) -> Result<Vec<String>, String> {
        let mut strings = Vec::new();
        for word in split_words(args) {
            let word = path::unquote(&word);
            let Some(list) = word.get(..9).filter(|w| w.eq_ignore_ascii_case("/exclude:")).map(|_| &word[9..]) else { continue };
            for name in list.split('+').filter(|n| !n.is_empty()) {
                let full = self.full_path(name);
                let text = self.read_text(&full).map_err(|_| name.to_string())?;
                strings.extend(text.lines().filter(|l| !l.is_empty()).map(str::to_lowercase));
            }
        }
        Ok(strings)
    }

    /// `xcopy /p`: whether to copy a file, asked as `name (Y/N)? `.
    fn xcopy_ask(&mut self, name: &str, io: Io) -> bool {
        self.out(io, &format!("{name} (Y/N)? "));
        loop {
            match self.host.read_key(io.stdin) {
                Some(key) if key.eq_ignore_ascii_case(&'y') || key.eq_ignore_ascii_case(&'n') => {
                    self.out(io, &format!("{}\r\n", key.to_ascii_uppercase()));
                    return key.eq_ignore_ascii_case(&'y');
                }
                None => {
                    self.out(io, "\r\n");
                    return false;
                }
                Some(_) => {}
            }
        }
    }

    /// `xcopy source [destination] [/s] [/e] [/i] [/y|/-y] [/q] [/f] [/l]
    /// [/h] [/d[:date]] [/t] [/m] [/a] [/r] [/k] [/c] [/p] [/w] [/u] [/z]
    /// [/exclude:file1[+file2]...]`.
    pub(super) fn xcopy(&mut self, args: &str, io: Io) -> i32 {
        let options = Args::parse(args);
        let excludes = match self.xcopy_excludes(args) {
            Ok(excludes) => excludes,
            Err(name) => {
                self.errln(io, &format!("Can't read file: {name}"));
                self.out(io, "0 File(s) copied\r\n");
                return 4;
            }
        };
        // Any of the strings anywhere in a file's full path leaves it out.
        let excluded = |full: &str| {
            let full = full.to_lowercase();
            excludes.iter().any(|s| full.contains(s.as_str()))
        };
        if options.words.is_empty() || options.words.len() > 2 {
            self.errln(io, "Invalid number of parameters");
            self.out(io, "0 File(s) copied\r\n");
            return 4;
        }
        let mut policy = self.overwrite_policy(&options, false);
        let (list, quiet, show_to, keep_going) = (options.has("l"), options.has("q"), options.has("f"), options.has("c"));
        let typed = path::unquote(&options.words[0]);
        let source = self.full_path(&typed);
        let (dir, pattern, is_dir) = if has_wildcards(&source) {
            (path::parent(&source), path::file_name(&source).to_string(), false)
        } else if self.is_dir(&source) {
            (source.clone(), "*".to_string(), true)
        } else {
            (path::parent(&source), path::file_name(&source).to_string(), false)
        };
        if !self.is_dir(&dir) {
            self.errln(io, "Invalid path");
            self.out(io, "0 File(s) copied\r\n");
            return 4;
        }
        let single = !is_dir && !has_wildcards(&pattern);
        if single && !self.is_file(&source) {
            self.errln(io, &format!("File not found - {typed}"));
            self.out(io, "0 File(s) copied\r\n");
            return 1;
        }
        let shown_dir = if is_dir {
            format!("{}\\", typed.trim_end_matches(['\\', '/']))
        } else {
            typed[..typed.rfind(['\\', '/', ':']).map_or(0, |i| i + 1)].to_string()
        };
        let mut steps = Vec::new();
        self.xcopy_walk(&dir, "", &pattern, &options, &mut steps);
        steps.retain(|step| match step {
            Step::File { source, .. } => !excluded(source),
            Step::Dir(relative) => !excluded(&format!("{}\\", path::join(&dir, relative))),
        });
        let files = steps.iter().filter(|s| matches!(s, Step::File { .. })).count();
        if files == 0 && !options.has("t") {
            self.errln(io, &format!("File not found - {typed}"));
            self.out(io, "0 File(s) copied\r\n");
            return 1;
        }
        // The destination: a directory, or the file a single file is
        // copied to.
        let dest_typed = options.words.get(1).map(|w| path::unquote(w)).unwrap_or_else(|| ".".to_string());
        let dest = self.full_path(&dest_typed);
        let mut into_file = false;
        if self.is_dir(&dest) {
        } else if self.is_file(&dest) && single {
            into_file = true;
        } else if self.is_file(&dest) {
            self.errln(io, "Invalid path");
            self.out(io, "0 File(s) copied\r\n");
            return 4;
        } else if !options.has("i") && !dest_typed.ends_with(['\\', '/']) {
            self.out(
                io,
                &format!("Does {dest_typed} specify a file name\r\nor directory name on the target\r\n(F = file, D = directory)? "),
            );
            loop {
                match self.host.read_key(io.stdin).map(|c| c.to_ascii_lowercase()) {
                    Some('f') if single => {
                        into_file = true;
                        break;
                    }
                    Some('d') | None => break,
                    _ => {}
                }
            }
        }
        if options.has("w") {
            self.out(io, "Press any key to begin copying file(s)");
            self.host.wait_key(io.stdin);
            self.out(io, "\r\n");
        }
        let (ask_each, existing_only) = (options.has("p"), options.has("u"));
        let newer_than = options.value('d').filter(|v| !v.is_empty()).and_then(|v| parse_date(&v));
        let newer_only = options.has("d");
        let mut copied = 0;
        let mut code = 0;
        for step in steps {
            // Ctrl+C ends the copy: ERRORLEVEL 2, as Microsoft documents.
            if self.ctrl_c_seen() {
                return 2;
            }
            let (source_file, relative) = match step {
                Step::Dir(relative) => {
                    if !list {
                        let target = path::join(&dest, &relative);
                        if let Err(error) = self.ensure_dir(&target) {
                            self.errln(io, &format!("File creation error - {}", error.message()));
                            return 4;
                        }
                    }
                    continue;
                }
                Step::File { source, relative } => (source, relative),
            };
            let target = if into_file { dest.clone() } else { path::join(&dest, &relative) };
            let meta = self.host.metadata(&source_file).unwrap_or_default();
            if let Some(date) = newer_than {
                if (meta.modified.year, meta.modified.month, meta.modified.day) < (date.year, date.month, date.day) {
                    continue;
                }
            } else if newer_only {
                if let Ok(existing) = self.host.metadata(&target) {
                    if meta.modified <= existing.modified {
                        continue;
                    }
                }
            }
            if existing_only && self.host.metadata(&target).is_err() {
                continue;
            }
            if ask_each && !list {
                if !self.xcopy_ask(&source_file, io) {
                    continue;
                }
            } else if !quiet {
                let shown = format!("{shown_dir}{relative}");
                if show_to {
                    self.outln(io, &format!("{shown} -> {target}"));
                } else {
                    self.outln(io, &shown);
                }
            }
            if list {
                copied += 1;
                continue;
            }
            if !self.may_replace(&target, &mut policy, true, io) {
                continue;
            }
            let result = self
                .ensure_dir(&path::parent(&target))
                .and_then(|()| {
                    if options.has("r") {
                        if let Ok(existing) = self.host.metadata(&target) {
                            if existing.attributes & attr::READONLY != 0 {
                                self.host.set_attributes(&target, existing.attributes & !attr::READONLY)?;
                            }
                        }
                    }
                    self.host.copy_file(&source_file, &target)
                })
                .and_then(|()| {
                    if meta.attributes & attr::READONLY != 0 && !options.has("k") {
                        let now = self.host.metadata(&target).map(|m| m.attributes).unwrap_or(meta.attributes);
                        self.host.set_attributes(&target, now & !attr::READONLY)?;
                    }
                    Ok(())
                });
            match result {
                Ok(()) => {
                    copied += 1;
                    if options.has("m") {
                        let _ = self.host.set_attributes(&source_file, meta.attributes & !attr::ARCHIVE);
                    }
                }
                Err(error) => {
                    self.errln(io, &format!("File creation error - {}", error.message()));
                    if !keep_going {
                        self.out(io, &format!("{copied} File(s) copied\r\n"));
                        return 4;
                    }
                    code = 4;
                }
            }
        }
        let tail = if list { "" } else { " copied" };
        self.out(io, &format!("{copied} File(s){tail}\r\n"));
        code
    }
}

/// A message given without `/m`: the words of it.
fn message_word(message: &mut String, word: &str) {
    if !message.is_empty() {
        message.push(' ');
    }
    message.push_str(&path::unquote(word));
}

fn join_relative(relative: &str, name: &str) -> String {
    if relative.is_empty() {
        name.to_string()
    } else {
        format!("{relative}\\{name}")
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn dates_of_xcopy() {
        let date = parse_date("03-15-2026").unwrap();
        assert_eq!((date.year, date.month, date.day), (2026, 3, 15));
        assert_eq!(parse_date("3/1/99").map(|d| d.year), Some(1999));
        assert!(parse_date("13-01-2026").is_none());
        assert!(parse_date("nonsense").is_none());
    }
}
