//! Simple versions of the text tools Windows ships as programs: `find`,
//! `findstr` (with the regular expressions it knows), `sort`, `more` and
//! `where`. They read files or the standard input as text.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::control::split_text_lines;
use super::exec::split_words;
use super::files::Args;
use super::path::{self, has_wildcards};
use super::{Cmd, Io};

/// A `findstr` regular expression: `.`, `*`, `^`, `$`, `[class]`,
/// `[^class]`, `\x` and the word boundaries `\<` and `\>`.
#[derive(Clone, Debug)]
pub(super) struct Regex {
    start: bool,
    end: bool,
    pieces: Vec<(Atom, bool)>,
}

#[derive(Clone, Debug)]
enum Atom {
    Any,
    Char(char),
    Class(Vec<(char, char)>, bool),
    WordStart,
    WordEnd,
}

impl Regex {
    pub fn new(pattern: &str, ignore_case: bool) -> Regex {
        let pattern = if ignore_case { pattern.to_lowercase() } else { pattern.to_string() };
        let mut chars: Vec<char> = pattern.chars().collect();
        let start = chars.first() == Some(&'^');
        if start {
            chars.remove(0);
        }
        let end = chars.last() == Some(&'$') && !(chars.len() >= 2 && chars[chars.len() - 2] == '\\');
        if end {
            chars.pop();
        }
        let mut pieces: Vec<(Atom, bool)> = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            let atom = match chars[i] {
                '.' => Atom::Any,
                '*' if !pieces.is_empty() => {
                    if let Some(last) = pieces.last_mut() {
                        last.1 = true;
                    }
                    i += 1;
                    continue;
                }
                '\\' if i + 1 < chars.len() => {
                    i += 1;
                    match chars[i] {
                        '<' => Atom::WordStart,
                        '>' => Atom::WordEnd,
                        c => Atom::Char(c),
                    }
                }
                '[' => {
                    let mut j = i + 1;
                    let negate = chars.get(j) == Some(&'^');
                    if negate {
                        j += 1;
                    }
                    let mut ranges = Vec::new();
                    while j < chars.len() && (chars[j] != ']' || ranges.is_empty() && j == i + 1 + negate as usize) {
                        let low = chars[j];
                        if chars.get(j + 1) == Some(&'-') && chars.get(j + 2).is_some_and(|&c| c != ']') {
                            ranges.push((low, chars[j + 2]));
                            j += 3;
                        } else {
                            ranges.push((low, low));
                            j += 1;
                        }
                    }
                    i = j;
                    Atom::Class(ranges, negate)
                }
                c => Atom::Char(c),
            };
            pieces.push((atom, false));
            i += 1;
        }
        Regex { start, end, pieces }
    }

    pub fn is_match(&self, text: &[char]) -> bool {
        if self.start {
            return self.here(0, text, 0);
        }
        (0..=text.len()).any(|at| self.here(0, text, at))
    }

    fn here(&self, piece: usize, text: &[char], at: usize) -> bool {
        let Some((atom, star)) = self.pieces.get(piece) else {
            return !self.end || at == text.len();
        };
        let word = |i: usize| text.get(i).is_some_and(|c| c.is_alphanumeric() || *c == '_');
        match atom {
            Atom::WordStart => return (at == 0 || !word(at - 1)) && word(at) && self.here(piece + 1, text, at),
            Atom::WordEnd => return at > 0 && word(at - 1) && !word(at) && self.here(piece + 1, text, at),
            _ => {}
        }
        if *star {
            let mut n = 0;
            while at + n < text.len() && atom_matches(atom, text[at + n]) {
                n += 1;
            }
            return (0..=n).rev().any(|k| self.here(piece + 1, text, at + k));
        }
        at < text.len() && atom_matches(atom, text[at]) && self.here(piece + 1, text, at + 1)
    }
}

fn atom_matches(atom: &Atom, c: char) -> bool {
    match atom {
        Atom::Any => true,
        Atom::Char(want) => *want == c,
        Atom::Class(ranges, negate) => ranges.iter().any(|&(a, b)| a <= c && c <= b) != *negate,
        Atom::WordStart | Atom::WordEnd => false,
    }
}

/// How `findstr` matches a line.
struct Search {
    patterns: Vec<String>,
    regexes: Vec<Regex>,
    literal: bool,
    ignore_case: bool,
    begin: bool,
    end: bool,
    whole: bool,
}

impl Search {
    fn matches(&self, line: &str) -> bool {
        let line = if self.ignore_case { line.to_lowercase() } else { line.to_string() };
        if !self.literal {
            let chars: Vec<char> = line.chars().collect();
            return self.regexes.iter().any(|regex| regex.is_match(&chars));
        }
        self.patterns.iter().any(|pattern| {
            let pattern = if self.ignore_case { pattern.to_lowercase() } else { pattern.clone() };
            if self.whole {
                line == pattern
            } else if self.begin && self.end {
                line == pattern
            } else if self.begin {
                line.starts_with(&pattern)
            } else if self.end {
                line.ends_with(&pattern)
            } else {
                line.contains(&pattern)
            }
        })
    }
}

impl Cmd<'_> {
    /// The text of the files named (wildcards allowed), each with its
    /// name, or of the standard input when there are none. A missing file
    /// is reported with `missing` and skipped.
    fn inputs(&mut self, names: &[String], io: Io, missing: &dyn Fn(&str) -> String) -> (Vec<(String, String)>, bool) {
        if names.is_empty() {
            let bytes = self.read_all(io.stdin);
            let text = self.host.decode(&bytes);
            return (vec![(String::new(), text)], true);
        }
        let mut inputs = Vec::new();
        let mut ok = true;
        for name in names {
            let full = self.full_path(name);
            let files: Vec<String> = if has_wildcards(&full) {
                let prefix_len = path::unquote(name).rfind(['\\', ':']).map(|i| i + 1).unwrap_or(0);
                let prefix = path::unquote(name)[..prefix_len].to_string();
                let found: Vec<String> =
                    self.glob(&full, 0).into_iter().filter(|e| !e.meta.is_dir()).map(|e| e.name).collect();
                found.into_iter().map(|n| format!("{prefix}{n}")).collect()
            } else {
                vec![path::unquote(name)]
            };
            if files.is_empty() {
                self.errln(io, &missing(&path::unquote(name)));
                ok = false;
            }
            for file in files {
                let full = self.full_path(&file);
                match self.read_text(&full) {
                    Ok(text) => inputs.push((file, text)),
                    Err(_) => {
                        self.errln(io, &missing(&file));
                        ok = false;
                    }
                }
            }
        }
        (inputs, ok)
    }

    /// `find [/v] [/c] [/n] [/i] "string" [files]`.
    pub(super) fn find(&mut self, args: &str, io: Io) -> i32 {
        let args = Args::parse(args);
        let Some(first) = args.words.first().filter(|w| w.starts_with('"') && w.len() >= 2 && w.ends_with('"')) else {
            self.errln(io, "FIND: Parameter format not correct");
            return 2;
        };
        let needle = first[1..first.len() - 1].replace("\"\"", "\"");
        let (invert, count, number, ignore_case) = (args.has("v"), args.has("c"), args.has("n"), args.has("i"));
        let files = args.words[1..].to_vec();
        let (inputs, ok) = self.inputs(&files, io, &|name| format!("File not found - {}", name.to_uppercase()));
        let mut found_any = false;
        for (name, text) in inputs {
            let mut out = String::new();
            let mut hits = 0;
            for (i, line) in split_text_lines(&text).iter().enumerate() {
                let found = if ignore_case {
                    line.to_lowercase().contains(&needle.to_lowercase())
                } else {
                    line.contains(&needle)
                };
                if found == invert {
                    continue;
                }
                hits += 1;
                if !count {
                    if number {
                        out.push_str(&format!("[{}]", i + 1));
                    }
                    out.push_str(line);
                    out.push_str("\r\n");
                }
            }
            found_any |= hits > 0;
            let header = if name.is_empty() {
                String::new()
            } else if count {
                format!("\r\n---------- {}: {hits}\r\n", name.to_uppercase())
            } else {
                format!("\r\n---------- {}\r\n", name.to_uppercase())
            };
            let body = if count && name.is_empty() { format!("{hits}\r\n") } else { out };
            self.out(io, &format!("{header}{body}"));
        }
        if !ok {
            2
        } else if found_any {
            0
        } else {
            1
        }
    }

    /// `findstr [/i] [/v] [/n] [/b] [/e] [/x] [/l] [/r] [/m] [/c:"text"]
    /// strings [files]`.
    pub(super) fn findstr(&mut self, args: &str, io: Io) -> i32 {
        let mut literal_strings = Vec::new();
        let mut flags = Vec::new();
        let mut words = Vec::new();
        for word in split_words(args) {
            let lower = word.to_ascii_lowercase();
            if lower.starts_with("/c:") {
                literal_strings.push(path::unquote(&word[3..]));
            } else if let Some(rest) = word.strip_prefix('/') {
                flags.extend(rest.to_ascii_lowercase().chars().filter(|&c| c != '/'));
            } else {
                words.push(word);
            }
        }
        let has = |c: char| flags.contains(&c);
        let patterns: Vec<String> = if literal_strings.is_empty() {
            if words.is_empty() {
                self.errln(io, "FINDSTR: Bad command line");
                return 2;
            }
            path::unquote(&words.remove(0)).split(' ').filter(|s| !s.is_empty()).map(str::to_string).collect()
        } else {
            literal_strings.clone()
        };
        let literal = has('l') || (!literal_strings.is_empty() && !has('r'));
        let ignore_case = has('i');
        let (begin, end, whole) = (has('b'), has('e'), has('x'));
        let regexes = patterns
            .iter()
            .map(|p| {
                let mut p = p.clone();
                if (begin || whole) && !p.starts_with('^') {
                    p.insert(0, '^');
                }
                if (end || whole) && !p.ends_with('$') {
                    p.push('$');
                }
                Regex::new(&p, ignore_case)
            })
            .collect();
        let search = Search { patterns, regexes, literal, ignore_case, begin, end, whole };
        let (inputs, _) = self.inputs(&words, io, &|name| format!("FINDSTR: Cannot open {name}"));
        let prefix_names = inputs.len() > 1 || has('s');
        let mut found_any = false;
        for (name, text) in inputs {
            let mut out = String::new();
            for (i, line) in split_text_lines(&text).iter().enumerate() {
                if search.matches(line) == has('v') {
                    continue;
                }
                found_any = true;
                if has('m') {
                    out = format!("{name}\r\n");
                    break;
                }
                if prefix_names {
                    out.push_str(&format!("{name}:"));
                }
                if has('n') {
                    out.push_str(&format!("{}:", i + 1));
                }
                out.push_str(line);
                out.push_str("\r\n");
            }
            self.out(io, &out);
        }
        if found_any {
            0
        } else {
            1
        }
    }

    /// `sort [/r] [/+n] [/o file] [file]`: lines in order, ignoring case.
    pub(super) fn sort(&mut self, args: &str, io: Io) -> i32 {
        let mut words = split_words(args);
        let mut reverse = false;
        let mut column = 1usize;
        let mut output = None;
        let mut i = 0;
        while i < words.len() {
            let lower = words[i].to_ascii_lowercase();
            if lower == "/r" || lower == "/reverse" {
                reverse = true;
            } else if let Some(n) = lower.strip_prefix("/+") {
                column = n.parse().unwrap_or(1).max(1);
            } else if lower == "/o" || lower == "/output" {
                words.remove(i);
                if i < words.len() {
                    output = Some(words.remove(i));
                }
                continue;
            } else if lower.starts_with('/') {
            } else {
                i += 1;
                continue;
            }
            words.remove(i);
        }
        let (inputs, ok) = self.inputs(&words, io, &|_| "The system cannot find the file specified.".to_string());
        if !ok {
            return 1;
        }
        let mut lines: Vec<String> = inputs.iter().flat_map(|(_, text)| split_text_lines(text)).collect();
        let key = |line: &String| line.chars().skip(column - 1).collect::<String>().to_lowercase();
        lines.sort_by_key(key);
        if reverse {
            lines.reverse();
        }
        let text: String = lines.iter().map(|l| format!("{l}\r\n")).collect();
        match output {
            Some(file) => {
                let full = self.full_path(&file);
                let bytes = self.host.encode(&text);
                match self.host.open(&full, super::OpenMode::Write) {
                    Ok(handle) => {
                        let _ = self.host.write(handle, &bytes);
                        self.host.close(handle);
                    }
                    Err(error) => {
                        self.errln(io, error.message());
                        return 1;
                    }
                }
            }
            None => self.out(io, &text),
        }
        0
    }

    /// `more [/s] [/c] [+n] [files]`: the text a screen at a time when
    /// the output is the console (`-- More --`, a key goes on, `q` quits).
    pub(super) fn more(&mut self, args: &str, io: Io) -> i32 {
        let (mut squeeze, mut clear, mut start) = (false, false, 1usize);
        let mut names = Vec::new();
        for word in split_words(args) {
            let lower = word.to_ascii_lowercase();
            if lower == "/s" {
                squeeze = true;
            } else if lower == "/c" {
                clear = true;
            } else if let Some(n) = lower.strip_prefix('+') {
                start = n.parse().unwrap_or(1).max(1);
            } else if !lower.starts_with('/') {
                names.push(word);
            }
        }
        let (inputs, ok) = self.inputs(&names, io, &|name| format!("Cannot access file {name}"));
        let page = if self.host.is_console(io.stdout) { Some(self.host.console_size().1.saturating_sub(1).max(1)) } else { None };
        if clear && page.is_some() {
            self.host.clear_screen(io.stdout);
        }
        let mut used = 0;
        for (name, text) in inputs {
            let mut lines = split_text_lines(&text);
            if squeeze {
                lines.dedup_by(|a, b| a.is_empty() && b.is_empty());
            }
            let lines: Vec<String> = lines.into_iter().skip(start - 1).collect();
            let total: usize = lines.iter().map(|l| l.len() + 2).sum();
            let mut shown = 0;
            for line in &lines {
                if let Some(page) = page {
                    if used >= page {
                        let prompt = if name.is_empty() {
                            "-- More --".to_string()
                        } else {
                            format!("-- More ({}%) --", shown * 100 / total.max(1))
                        };
                        self.out(io, &prompt);
                        let stdin = self.io.stdin;
                        let key = self.host.read_key(stdin);
                        self.out(io, &format!("\r{}\r", " ".repeat(prompt.len())));
                        if matches!(key, Some('q' | 'Q')) {
                            return 0;
                        }
                        used = 0;
                    }
                }
                self.out(io, &format!("{line}\r\n"));
                shown += line.len() + 2;
                used += 1;
            }
        }
        if ok {
            0
        } else {
            1
        }
    }

    /// `where [/r dir] [/q] patterns`: the files the patterns name in the
    /// current directory and on the PATH (with PATHEXT for names without
    /// an extension).
    pub(super) fn where_command(&mut self, args: &str, io: Io) -> i32 {
        let mut words = split_words(args);
        let mut quiet = false;
        let mut root = None;
        let mut i = 0;
        while i < words.len() {
            match words[i].to_ascii_lowercase().as_str() {
                "/q" => quiet = true,
                "/r" => {
                    words.remove(i);
                    if i < words.len() {
                        root = Some(words.remove(i));
                    }
                    continue;
                }
                w if w.starts_with('/') => {}
                _ => {
                    i += 1;
                    continue;
                }
            }
            words.remove(i);
        }
        if words.is_empty() {
            self.errln(io, "ERROR: A search pattern must be specified.");
            return 2;
        }
        let dirs: Vec<String> = match &root {
            Some(root) => {
                let mut dirs = vec![self.full_path(root)];
                let mut i = 0;
                while i < dirs.len() {
                    let dir = dirs[i].clone();
                    i += 1;
                    let children = self.host.list_dir(&dir).unwrap_or_default();
                    dirs.extend(children.into_iter().filter(|e| e.meta.is_dir()).map(|e| path::join(&dir, &e.name)));
                }
                dirs
            }
            None => {
                let mut dirs = vec![self.cwd()];
                dirs.extend(self.path_dirs("PATH"));
                dirs
            }
        };
        let extensions = self.path_extensions();
        let mut found: Vec<String> = Vec::new();
        for word in &words {
            let pattern = path::unquote(word);
            let has_ext = !path::split_ext(&pattern).1.is_empty();
            let mut names = vec![pattern.clone()];
            if !has_ext {
                names.extend(extensions.iter().map(|ext| format!("{pattern}{ext}")));
            }
            for dir in &dirs {
                for entry in self.host.list_dir(dir).unwrap_or_default() {
                    if !entry.meta.is_dir() && names.iter().any(|n| path::matches(n, &entry.name)) {
                        let full = path::join(dir, &entry.name);
                        if !found.iter().any(|f| f.eq_ignore_ascii_case(&full)) {
                            found.push(full);
                        }
                    }
                }
            }
        }
        if found.is_empty() {
            if !quiet {
                self.errln(io, "INFO: Could not find files for the given pattern(s).");
            }
            return 1;
        }
        if !quiet {
            let text: String = found.iter().map(|f| format!("{f}\r\n")).collect();
            self.out(io, &text);
        }
        0
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn is_match(pattern: &str, text: &str) -> bool {
        Regex::new(pattern, false).is_match(&text.chars().collect::<Vec<_>>())
    }

    #[test]
    fn regular_expressions() {
        assert!(is_match("hel", "say hello"));
        assert!(is_match("^say", "say hello"));
        assert!(!is_match("^hello", "say hello"));
        assert!(is_match("lo$", "say hello"));
        assert!(is_match("h.l*o", "hello"));
        assert!(!is_match("h.l*o", "ho"));
        assert!(is_match("^[a-c]*$", "abcabc"));
        assert!(!is_match("^[a-c]*$", "abcd"));
        assert!(is_match("[^0-9]", "12a"));
        assert!(!is_match("[^0-9]", "123"));
        assert!(is_match("\\<cat\\>", "a cat sat"));
        assert!(!is_match("\\<cat\\>", "concatenate"));
        assert!(is_match("a\\.b", "a.b"));
        assert!(!is_match("a\\.b", "axb"));
        assert!(Regex::new("HELLO", true).is_match(&"hello".chars().collect::<Vec<_>>()));
    }
}
