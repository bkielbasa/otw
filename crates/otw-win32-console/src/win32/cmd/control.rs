//! `if` and `for`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::arith::parse_number;
use super::exec::split_words;
use super::host::attr;
use super::parse::{self, For, ForKind, If, Op, Test};
use super::path::{self, has_wildcards};
use super::{Cmd, Io, Run};

/// The options of `for /f`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LineOptions {
    pub eol: Option<char>,
    pub skip: usize,
    pub delims: Vec<char>,
    /// The token numbers (from 1), ascending.
    pub tokens: Vec<usize>,
    /// `*` after the tokens: one more variable gets the rest of the line.
    pub rest: bool,
    pub usebackq: bool,
}

impl Default for LineOptions {
    fn default() -> Self {
        LineOptions { eol: Some(';'), skip: 0, delims: vec![' ', '\t'], tokens: vec![1], rest: false, usebackq: false }
    }
}

/// Parse `for /f`'s option string (`"tokens=1,2* delims=, skip=1"`).
pub(super) fn parse_line_options(text: &str) -> Option<LineOptions> {
    const KEYWORDS: [&str; 5] = ["eol=", "skip=", "delims=", "tokens=", "useback"];
    let mut options = LineOptions::default();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let lower = rest.to_ascii_lowercase();
        if let Some(value) = lower.strip_prefix("usebackq").or_else(|| lower.strip_prefix("useback")) {
            options.usebackq = true;
            rest = rest[rest.len() - value.len()..].trim_start();
            continue;
        }
        let keyword = KEYWORDS.iter().find(|k| lower.starts_with(**k))?;
        let after = &rest[keyword.len()..];
        let end = if *keyword == "delims=" {
            // Delimiters run to the next keyword, so a space can be one.
            let lower_after = after.to_ascii_lowercase();
            (0..after.len())
                .filter(|&i| after.is_char_boundary(i) && after[i..].starts_with(' '))
                .find(|&i| KEYWORDS.iter().any(|k| lower_after[i + 1..].starts_with(k)))
                .unwrap_or(after.len())
        } else if *keyword == "eol=" {
            after.chars().next().map(char::len_utf8).unwrap_or(0)
        } else {
            after.find(' ').unwrap_or(after.len())
        };
        let value = &after[..end];
        match *keyword {
            "eol=" => options.eol = value.chars().next(),
            "skip=" => options.skip = parse_number(value)?.max(0) as usize,
            "delims=" => options.delims = value.chars().collect(),
            "tokens=" => {
                let (list, star) = match value.strip_suffix('*') {
                    Some(list) => (list, true),
                    None => (value, false),
                };
                let mut tokens = Vec::new();
                for part in list.split(',').filter(|p| !p.is_empty()) {
                    match part.split_once('-') {
                        Some((a, b)) => {
                            let (a, b) = (a.parse::<usize>().ok()?, b.parse::<usize>().ok()?);
                            tokens.extend(a..=b);
                        }
                        None => tokens.push(part.parse::<usize>().ok()?),
                    }
                }
                if tokens.iter().any(|&t| t == 0 || t > 31) {
                    return None;
                }
                tokens.sort_unstable();
                tokens.dedup();
                options.tokens = tokens;
                options.rest = star;
            }
            _ => {}
        }
        rest = after[end..].trim_start();
    }
    Some(options)
}

/// The values a line gives the variables of `for /f`, or None when the
/// line has no tokens.
pub(super) fn line_tokens(line: &str, options: &LineOptions) -> Option<Vec<String>> {
    let chars: Vec<char> = line.chars().collect();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && options.delims.contains(&chars[i]) {
            i += 1;
        }
        if i == chars.len() {
            break;
        }
        let start = i;
        while i < chars.len() && !options.delims.contains(&chars[i]) {
            i += 1;
        }
        spans.push((start, i));
    }
    if spans.is_empty() {
        return None;
    }
    let text = |(a, b): (usize, usize)| chars[a..b].iter().collect::<String>();
    let mut values: Vec<String> =
        options.tokens.iter().map(|&t| spans.get(t - 1).map(|&s| text(s)).unwrap_or_default()).collect();
    if options.rest {
        let after = options.tokens.last().copied().unwrap_or(0);
        let rest = match spans.get(after) {
            Some(&(start, _)) => chars[start..].iter().collect(),
            None => String::new(),
        };
        values.push(rest);
    }
    if options.tokens.first().is_some_and(|&t| t > spans.len()) && !(options.tokens.is_empty() && options.rest) {
        return None;
    }
    Some(values)
}

/// Split a `for` set into its items.
fn set_items(set: &str) -> Vec<String> {
    split_words(set)
}

impl Cmd<'_> {
    pub(super) fn run_if(&mut self, node: &If, io: Io) -> Run {
        // Without the extensions `defined` and `cmdextversion` are no
        // keywords: `if defined PATH (...)` is a comparison missing its
        // `==` (`cmd /e:off` and `/y`: "PATH was unexpected at this
        // time.", exit code 1; pipe1621.cmd round 5, #1661).
        if let (false, Test::Defined(word) | Test::CmdExtVersion(word)) = (self.extensions, &node.test) {
            let word = self.late(word);
            self.errln(io, &format!("{word} was unexpected at this time."));
            self.errorlevel = 255;
            return Ok(1);
        }
        let truth = match &node.test {
            Test::ErrorLevel(level) => {
                let level = self.late(level);
                match parse_number(&level) {
                    Some(level) => self.errorlevel >= level,
                    None => return self.syntax_error(io),
                }
            }
            Test::Exist(target) => {
                let target = self.late(target);
                self.exists(&target)
            }
            Test::Defined(name) => {
                let name = self.late(name);
                self.env.contains(&name)
            }
            Test::CmdExtVersion(version) => {
                let version = self.late(version);
                parse_number(&version).is_some_and(|v| v <= 2)
            }
            Test::Compare(left, op, right) => {
                let (left, right) = (self.late(left), self.late(right));
                compare(&left, *op, &right, node.ignore_case)
            }
        };
        if truth != node.not {
            self.run_node(&node.then, io)
        } else if let Some(otherwise) = &node.otherwise {
            self.run_node(otherwise, io)
        } else {
            Ok(0)
        }
    }

    pub(super) fn syntax_error(&mut self, io: Io) -> Run {
        self.errln(io, "The syntax of the command is incorrect.");
        self.errorlevel = 1;
        Ok(1)
    }

    /// `if exist`: a file or directory, a wildcard matching something, or
    /// `dir\` and `dir\nul` for a directory.
    pub(super) fn exists(&mut self, target: &str) -> bool {
        let target = path::unquote(target);
        if target.is_empty() {
            return false;
        }
        let lower = target.to_ascii_lowercase();
        if let Some(dir) = lower.strip_suffix("\\nul") {
            let full = self.full_path(&target[..dir.len()]);
            return self.is_dir(&full);
        }
        let full = self.full_path(&target);
        if target.ends_with(['\\', '/']) {
            return self.is_dir(&full);
        }
        if has_wildcards(&target) {
            return !self.glob(&full, 0).is_empty();
        }
        self.host.metadata(&full).is_ok()
    }

    pub(super) fn run_for(&mut self, node: &For, io: Io) -> Run {
        let set = self.late(&node.set);
        match &node.kind {
            ForKind::Items => {
                let values = self.for_items(&set, false);
                self.for_each(node, values.into_iter().map(|v| vec![v]), io)
            }
            ForKind::Dirs => {
                let values = self.for_items(&set, true);
                self.for_each(node, values.into_iter().map(|v| vec![v]), io)
            }
            ForKind::Recursive(root) => {
                let root = match root {
                    Some(root) => {
                        let root = self.late(root);
                        self.full_path(&root)
                    }
                    None => self.cwd(),
                };
                let values = self.for_recursive(&root, &set);
                self.for_each(node, values.into_iter().map(|v| vec![v]), io)
            }
            ForKind::Range => {
                let numbers: Vec<i32> =
                    split_words(&set).iter().map(|w| parse_number(w).unwrap_or(0)).chain([0, 0, 0]).take(3).collect();
                let (start, step, end) = (numbers[0], numbers[1], numbers[2]);
                let mut values = Vec::new();
                let mut n = start as i64;
                while (step > 0 && n <= end as i64) || (step < 0 && n >= end as i64) {
                    values.push(vec![n.to_string()]);
                    n += step as i64;
                    if values.len() > 10_000_000 {
                        break;
                    }
                }
                self.for_each(node, values.into_iter(), io)
            }
            ForKind::Lines(options) => {
                let options = match options {
                    Some(text) => {
                        let text = self.late(text);
                        match parse_line_options(&text) {
                            Some(options) => options,
                            None => {
                                self.errln(io, &format!("{text} was unexpected at this time."));
                                self.errorlevel = 255;
                                return Ok(255);
                            }
                        }
                    }
                    None => LineOptions::default(),
                };
                let Some(lines) = self.for_lines(&set, &options, io) else { return Ok(1) };
                let rows: Vec<Vec<String>> = lines
                    .iter()
                    .skip(options.skip)
                    .filter(|line| !line.is_empty())
                    .filter(|line| options.eol.map_or(true, |eol| !line.starts_with(eol)))
                    .filter_map(|line| line_tokens(line, &options))
                    .collect();
                self.for_each(node, rows.into_iter(), io)
            }
        }
    }

    /// Run the body once per row of values, bound to the variable and the
    /// ones after it (`%a`, `%b`...).
    fn for_each(&mut self, node: &For, rows: impl Iterator<Item = Vec<String>>, io: Io) -> Run {
        let mut code = 0;
        for row in rows {
            if self.host.stopping() {
                return Err(super::Flow::Terminate);
            }
            if self.ctrl_c_seen() {
                // In a batch file the batch job may go on (the loop too);
                // at the prompt the loop stops.
                if self.frames.is_empty() {
                    self.ctrl_c = false;
                    break;
                }
                self.ask_terminate(io)?;
            }
            let bound = self.for_vars.len();
            for (i, value) in row.into_iter().enumerate() {
                let var = char::from_u32(node.var as u32 + i as u32).unwrap_or(node.var);
                self.for_vars.push((var, value));
            }
            // With echo on, each round's body after the prompt, unless
            // it starts with `@` (pipe1621.cmd round 4, #1658).
            if self.echo && !super::echoed::is_quiet(&node.body) {
                self.echo_command(&node.body, io, true);
            }
            let result = self.run_node(&node.body, io);
            self.for_vars.truncate(bound);
            code = result?;
        }
        Ok(code)
    }

    /// The values of a plain `for` (or `for /d`): wildcards match files
    /// (directories), keeping the path as written; other items are
    /// themselves.
    fn for_items(&mut self, set: &str, dirs: bool) -> Vec<String> {
        let mut values = Vec::new();
        for item in set_items(set) {
            if !has_wildcards(&item) {
                values.push(item);
                continue;
            }
            let written = path::unquote(&item);
            let prefix_len = written.rfind(['\\', '/', ':']).map(|i| i + 1).unwrap_or(0);
            let prefix = written[..prefix_len].to_string();
            let full = self.full_path(&written);
            let want = if dirs { attr::DIRECTORY } else { 0 };
            for entry in self.glob(&full, attr::HIDDEN | attr::SYSTEM) {
                if entry.meta.attributes & attr::DIRECTORY == want {
                    values.push(format!("{prefix}{}", entry.name));
                }
            }
        }
        values
    }

    /// The values of `for /r`: in the root and every directory under it,
    /// the files matching each wildcard item, and each other item joined
    /// to the directory.
    fn for_recursive(&mut self, root: &str, set: &str) -> Vec<String> {
        let mut dirs = vec![root.to_string()];
        let mut i = 0;
        while i < dirs.len() {
            let dir = dirs[i].clone();
            let mut children: Vec<String> = self
                .host
                .list_dir(&dir)
                .unwrap_or_default()
                .into_iter()
                .filter(|e| e.meta.is_dir() && e.meta.attributes & (attr::HIDDEN | attr::SYSTEM) == 0)
                .map(|e| path::join(&dir, &e.name))
                .collect();
            // Depth first: a directory's subdirectories come right after it.
            let tail = dirs.split_off(i + 1);
            dirs.append(&mut children);
            dirs.extend(tail);
            i += 1;
        }
        let items = set_items(set);
        let mut values = Vec::new();
        for dir in dirs {
            for item in &items {
                let item = path::unquote(item);
                if has_wildcards(&item) {
                    let pattern = path::join(&dir, &item);
                    for entry in self.glob(&pattern, attr::HIDDEN | attr::SYSTEM) {
                        if !entry.meta.is_dir() {
                            values.push(path::join(&dir, &entry.name));
                        }
                    }
                } else {
                    values.push(path::join(&dir, &item));
                }
            }
        }
        values
    }

    /// The lines `for /f` goes over: of files, of a string, or of a
    /// command's output. None (with the message) when a file is missing.
    fn for_lines(&mut self, set: &str, options: &LineOptions, io: Io) -> Option<Vec<String>> {
        let set = set.trim();
        let (string_quote, command_quote) = if options.usebackq { ('\'', '`') } else { ('"', '\'') };
        let inner = |q: char| set.strip_prefix(q).map(|s| s.strip_suffix(q).unwrap_or(s));
        if let Some(text) = inner(string_quote) {
            return Some(vec![text.to_string()]);
        }
        if let Some(command) = inner(command_quote) {
            let output = self.capture(command, io);
            return Some(split_text_lines(&output));
        }
        let mut lines = Vec::new();
        for name in split_words(set) {
            let name = path::unquote(&name);
            let full = self.full_path(&name);
            match self.read_text(&full) {
                Ok(text) => lines.extend(split_text_lines(&text)),
                Err(_) => {
                    self.errln(io, &format!("The system cannot find the file {name}."));
                    self.errorlevel = 1;
                    return None;
                }
            }
        }
        Some(lines)
    }

    /// Run a command line with its output going into a pipe, and return
    /// what it wrote: in a cmd of its own as Windows' (child.rs), else
    /// here with a copy of the environment. ERRORLEVEL stays.
    pub(super) fn capture(&mut self, command: &str, io: Io) -> String {
        if let Some(bytes) = self.capture_output(command, io) {
            return self.host.decode(&bytes);
        }
        let level = self.errorlevel;
        let text = self.capture_here(command, io);
        self.errorlevel = level;
        text
    }

    fn capture_here(&mut self, command: &str, io: Io) -> String {
        let node = match parse::parse(command) {
            Ok(node) => node,
            Err(error) => {
                self.errln(io, &error.message());
                return String::new();
            }
        };
        let (reader, writer) = match self.host.pipe() {
            Ok(ends) => ends,
            Err(error) => {
                self.errln(io, error.message());
                return String::new();
            }
        };
        let saved = self.save();
        let frames = core::mem::take(&mut self.frames);
        let locals = core::mem::take(&mut self.locals);
        let bytes = self.run_reading(&node, io, (reader, writer));
        self.frames = frames;
        self.locals = locals;
        self.restore(saved);
        self.host.close(reader);
        self.host.decode(&bytes)
    }
}

/// Text split into lines, without their `\r\n`; a last empty line after
/// the final line ending is not a line.
pub(super) fn split_text_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect();
    if lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

/// `if a op b`: `==` compares text; the others compare numbers when both
/// sides are numbers, text otherwise.
fn compare(left: &str, op: Op, right: &str, ignore_case: bool) -> bool {
    let fold = |s: &str| if ignore_case { s.to_lowercase() } else { s.to_string() };
    if op == Op::Eq {
        return fold(left) == fold(right);
    }
    let ordering = match (parse_number(left), parse_number(right)) {
        (Some(a), Some(b)) => a.cmp(&b),
        _ => fold(left).cmp(&fold(right)),
    };
    match op {
        Op::Eq | Op::Equ => ordering.is_eq(),
        Op::Neq => ordering.is_ne(),
        Op::Lss => ordering.is_lt(),
        Op::Leq => ordering.is_le(),
        Op::Gtr => ordering.is_gt(),
        Op::Geq => ordering.is_ge(),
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
    fn comparisons() {
        assert!(compare("a", Op::Eq, "a", false));
        assert!(!compare("a", Op::Eq, "A", false));
        assert!(compare("a", Op::Eq, "A", true));
        assert!(compare("10", Op::Gtr, "9", false));
        assert!(compare("abc", Op::Lss, "abd", false));
        assert!(compare("0x10", Op::Equ, "16", false));
        assert!(compare("5", Op::Neq, "6", false));
        assert!(compare("5", Op::Leq, "5", false));
    }

    #[test]
    fn line_options() {
        let options = parse_line_options("tokens=1,3-4* delims=,; skip=2 eol=# usebackq").unwrap();
        assert_eq!(options.tokens, vec![1, 3, 4]);
        assert!(options.rest && options.usebackq);
        assert_eq!(options.delims, vec![',', ';']);
        assert_eq!((options.skip, options.eol), (2, Some('#')));
        let options = parse_line_options("delims= ").unwrap();
        assert_eq!(options.delims, vec![' ']);
        let options = parse_line_options("tokens=* delims=").unwrap();
        assert!(options.tokens.is_empty() && options.rest && options.delims.is_empty());
        assert_eq!(parse_line_options("bogus=1"), None);
    }

    #[test]
    fn tokens_of_lines() {
        let options = parse_line_options("tokens=1,3* delims=,").unwrap();
        assert_eq!(line_tokens("a,b,c,d,e", &options), Some(vec!["a".into(), "c".into(), "d,e".into()]));
        assert_eq!(line_tokens("a", &options), Some(vec!["a".into(), "".into(), "".into()]));
        assert_eq!(line_tokens(",,,", &options), None);
        let all = parse_line_options("tokens=*").unwrap();
        assert_eq!(line_tokens("  x y  ", &all), Some(vec!["x y  ".into()]));
        assert_eq!(line_tokens("first second", &LineOptions::default()), Some(vec!["first".into()]));
    }

    #[test]
    fn text_lines() {
        assert_eq!(split_text_lines("a\r\nb\n"), vec!["a", "b"]);
        assert_eq!(split_text_lines(""), Vec::<String>::new());
        assert_eq!(split_text_lines("a\n\nb"), vec!["a", "", "b"]);
    }
}
