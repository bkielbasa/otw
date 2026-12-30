//! Notepad's command line: `notepad [/A] [/W] [/P] FILE`. Everything after
//! the switches is the file's name, spaces and all, quoted or not (as
//! Windows' Notepad takes it: `notepad C:\My Documents\a b.txt` opens that
//! one file).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// What a command line asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Edit this file (None: a new, untitled text).
    Edit(Option<String>),
    /// `/P FILE` (and `/PT FILE PRINTER...`): print the file and leave.
    Print(String),
}

/// The command line after the program's own name.
pub fn arguments(line: &str) -> &str {
    let line = line.trim_start();
    match line.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').map_or("", |(_, rest)| rest),
        None => line.split_once(char::is_whitespace).map_or("", |(_, rest)| rest),
    }
    .trim()
}

/// Parse Notepad's arguments (without the program's own name).
pub fn parse(arguments: &str) -> Command {
    let mut rest = arguments.trim();
    let mut print = false;
    // The switches: `/A` (ANSI) and `/W` (Unicode) say how to read the
    // file, which its bytes tell here; `/P` and `/PT` print.
    while let Some(after) = rest.strip_prefix('/') {
        let (switch, tail) = after.split_once(char::is_whitespace).unwrap_or((after, ""));
        match switch.to_ascii_lowercase().as_str() {
            "p" | "pt" => print = true,
            "a" | "w" => {}
            // (No switch of Notepad's: a name that starts with a slash.)
            _ => break,
        }
        rest = tail.trim_start();
    }
    let name = if print {
        // `/PT "file" "printer" "driver" "port"`: the first word.
        match rest.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').map_or(quoted, |(name, _)| name).to_string(),
            None => rest.to_string(),
        }
    } else {
        rest.replace('"', "")
    };
    let name = name.trim().to_string();
    if print {
        Command::Print(name)
    } else {
        Command::Edit((!name.is_empty()).then_some(name))
    }
}

/// The name a file is shown by: what follows its last backslash.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// The window's title: the file's name (or `Untitled`), a star before it
/// while the text has changes not saved.
pub fn title(path: Option<&str>, modified: bool) -> String {
    format!("{}{} - Notepad", if modified { "*" } else { "" }, path.map_or("Untitled", file_name))
}
