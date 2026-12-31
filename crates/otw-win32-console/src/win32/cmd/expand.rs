//! Expansion: `%var%` (with `:~start,length` substrings and `:old=new`
//! replacement), batch arguments (`%1`, `%*`, `%~dp0`), the dynamic
//! variables (`%CD%`, `%DATE%`, `%ERRORLEVEL%`...), `for` variables
//! (`%i`, `%~nxi`) and delayed `!var!` expansion.
//!
//! `%` expansion happens when a line is read, before it is parsed; `for`
//! variables and `!var!` when each command runs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::arith::parse_number;
use super::host::{attr, Stamp};
use super::path::{self, split_ext};
use super::Cmd;

/// The modifier letters of `%~...`.
const MODIFIERS: &str = "fdpnxsatzFDPNXSATZ";

/// The parts of a `%~mods$VAR:x` reference after the `%~`: the modifier
/// letters, the variable named by `$VAR:` and the variable character, and
/// how many characters they take. The variable can be one of the letters
/// (`%~ff` is `f` with `f`), so shorter runs of letters are tried too.
pub(super) fn parse_modifiers(chars: &[char], is_var: &dyn Fn(char) -> bool) -> Option<(String, Option<String>, char, usize)> {
    let mut letters = 0;
    while letters < chars.len() && MODIFIERS.contains(chars[letters]) {
        letters += 1;
    }
    if chars.get(letters) == Some(&'$') {
        if let Some(colon) = chars[letters + 1..].iter().position(|&c| c == ':') {
            let name: String = chars[letters + 1..letters + 1 + colon].iter().collect();
            let at = letters + 2 + colon;
            if let Some(&var) = chars.get(at) {
                if is_var(var) {
                    let mods: String = chars[..letters].iter().collect();
                    return Some((mods, Some(name), var, at + 1));
                }
            }
        }
    }
    for count in (0..=letters).rev() {
        if let Some(&var) = chars.get(count) {
            if is_var(var) {
                return Some((chars[..count].iter().collect(), None, var, count + 1));
            }
        }
    }
    None
}

/// `value:~spec`: `start[,length]`, negative numbers counting from the
/// end. None when the spec is not numbers.
pub(super) fn substring(value: &str, spec: &str) -> Option<String> {
    let chars: Vec<char> = value.chars().collect();
    let len = chars.len() as i64;
    let (start, length) = match spec.split_once(',') {
        Some((start, length)) => (start, Some(length)),
        None => (spec, None),
    };
    let start = parse_number(start)? as i64;
    let start = if start < 0 { (len + start).max(0) } else { start.min(len) };
    let end = match length {
        None => len,
        Some(length) => {
            let length = parse_number(length)? as i64;
            if length < 0 {
                (len + length).max(start)
            } else {
                (start + length).min(len)
            }
        }
    };
    Some(chars[start as usize..end.max(start) as usize].iter().collect())
}

/// `value:old=new`: every `old` replaced (case-insensitively); `*old`
/// replaces everything up to the first `old` as well.
pub(super) fn replace(value: &str, old: &str, new: &str) -> String {
    let (from_start, old) = match old.strip_prefix('*') {
        Some(rest) => (true, rest),
        None => (false, old),
    };
    if old.is_empty() {
        return if from_start { new.to_string() } else { value.to_string() };
    }
    let lower_value = value.to_lowercase();
    let lower_old = old.to_lowercase();
    if lower_value.len() != value.len() {
        // Case folding changed byte lengths: compare exactly instead.
        return value.replace(old, new);
    }
    if from_start {
        return match lower_value.find(&lower_old) {
            Some(i) => format!("{new}{}", &value[i + old.len()..]),
            None => value.to_string(),
        };
    }
    let mut out = String::new();
    let mut i = 0;
    while let Some(found) = lower_value[i..].find(&lower_old) {
        out.push_str(&value[i..i + found]);
        out.push_str(new);
        i += found + old.len();
    }
    out.push_str(&value[i..]);
    out
}

/// The 12-hour time `dir` shows: `09:41 AM`.
pub(super) fn clock_text(stamp: &Stamp) -> String {
    let (hour, half) = match stamp.hour {
        0 => (12, "AM"),
        h @ 1..=11 => (h, "AM"),
        12 => (12, "PM"),
        h => (h - 12, "PM"),
    };
    format!("{hour:02}:{:02} {half}", stamp.minute)
}

/// The date `dir` shows: `11/30/2026`.
pub(super) fn day_text(stamp: &Stamp) -> String {
    format!("{:02}/{:02}/{:04}", stamp.month, stamp.day, stamp.year)
}

/// The day of the week (0 = Sunday).
fn weekday(stamp: &Stamp) -> usize {
    // Sakamoto's method.
    const OFFSETS: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let month = stamp.month.clamp(1, 12) as usize;
    let mut year = stamp.year as i32;
    if month < 3 {
        year -= 1;
    }
    ((year + year / 4 - year / 100 + year / 400 + OFFSETS[month - 1] + stamp.day as i32) % 7) as usize
}

/// A file's attributes as `%~a` shows them: `drahscotl`, `-` for those
/// not set.
fn attribute_text(attributes: u32) -> String {
    let bits = [
        (attr::DIRECTORY, 'd'),
        (attr::READONLY, 'r'),
        (attr::ARCHIVE, 'a'),
        (attr::HIDDEN, 'h'),
        (attr::SYSTEM, 's'),
        (0x800, 'c'),
        (0x1000, 'o'),
        (0x100, 't'),
        (0x400, 'l'),
    ];
    bits.iter().map(|&(bit, c)| if attributes & bit != 0 { c } else { '-' }).collect()
}

/// The text without one pair of surrounding quotes.
pub(super) fn strip_outer_quotes(text: &str) -> &str {
    let text = text.strip_prefix('"').unwrap_or(text);
    text.strip_suffix('"').unwrap_or(text)
}

impl Cmd<'_> {
    /// `%DATE%`: `Mon 11/30/2026`.
    pub(super) fn date_text(&mut self) -> String {
        const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        let now = self.host.now();
        format!("{} {}", DAYS[weekday(&now)], day_text(&now))
    }

    /// `%TIME%`: ` 9:05:03.12`.
    pub(super) fn time_text(&mut self) -> String {
        let now = self.host.now();
        format!("{:>2}:{:02}:{:02}.{:02}", now.hour, now.minute, now.second, now.centisecond)
    }

    /// A variable's value: the environment's, or one of the dynamic ones.
    pub(super) fn lookup(&mut self, name: &str) -> Option<String> {
        if let Some(value) = self.env.get(name) {
            return Some(value.to_string());
        }
        // `%=C:%`: a drive's current directory, the hidden variable cmd
        // keeps for each drive it has one for (inherited or visited), as
        // on Windows (pipe1621.cmd round 4, #1619).
        if let Some(letter) = name.strip_prefix('=').filter(|rest| rest.len() == 2).and_then(path::drive_of) {
            return self.dirs.get(&letter).cloned();
        }
        if name.eq_ignore_ascii_case("=ExitCode") {
            return self.exit_code.clone();
        }
        if name.eq_ignore_ascii_case("=ExitCodeAscii") {
            return self.exit_code_ascii.clone();
        }
        if !self.extensions {
            return None;
        }
        Some(match name.to_ascii_uppercase().as_str() {
            "CD" => self.cwd(),
            "__CD__" => path::join(&self.cwd(), ""),
            "DATE" => self.date_text(),
            "TIME" => self.time_text(),
            "RANDOM" => self.random().to_string(),
            "ERRORLEVEL" => self.errorlevel.to_string(),
            "CMDEXTVERSION" => "2".to_string(),
            "CMDCMDLINE" => self.command_line.clone(),
            _ => return None,
        })
    }

    /// The next of `%RANDOM%`'s numbers, 0 to 32767.
    fn random(&mut self) -> u32 {
        self.seed = self.seed.wrapping_mul(214013).wrapping_add(2531011);
        (self.seed >> 16) & 0x7fff
    }

    /// What `%inner%` (or `!inner!`) stands for: a variable, a substring
    /// of one or a replacement in one. None when the variable is not set.
    fn reference(&mut self, inner: &str) -> Option<String> {
        if self.extensions {
            if let Some((name, spec)) = inner.split_once(':') {
                if !name.is_empty() {
                    if let Some(sub) = spec.strip_prefix('~') {
                        let value = self.lookup(name)?;
                        return substring(&value, sub).or(Some(String::new()));
                    }
                    if let Some((old, new)) = spec.split_once('=') {
                        let value = self.lookup(name)?;
                        return Some(replace(&value, old, new));
                    }
                }
            }
        }
        self.lookup(inner)
    }

    /// `%` expansion of a line as it is read. In a batch file `%%` is a
    /// `%`, the arguments expand, and undefined variables and lone `%`s
    /// vanish; on the command line they stay as typed.
    pub(super) fn expand_percent(&mut self, text: &str) -> String {
        let batch = !self.frames.is_empty();
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::new();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c != '%' {
                out.push(c);
                i += 1;
                continue;
            }
            if batch {
                match chars.get(i + 1) {
                    Some('%') => {
                        out.push('%');
                        i += 2;
                        continue;
                    }
                    Some(d) if d.is_ascii_digit() => {
                        out.push_str(&self.arg(*d as usize - '0' as usize));
                        i += 2;
                        continue;
                    }
                    Some('*') => {
                        out.push_str(&self.all_args());
                        i += 2;
                        continue;
                    }
                    Some('~') => {
                        let is_digit = |c: char| c.is_ascii_digit();
                        if let Some((mods, var, d, used)) = parse_modifiers(&chars[i + 2..], &is_digit) {
                            let n = d as usize - '0' as usize;
                            let value = self.arg(n);
                            out.push_str(&self.modify(&value, &mods, var.as_deref(), n == 0));
                            i += 2 + used;
                            continue;
                        }
                    }
                    _ => {}
                }
            }
            let close = chars[i + 1..].iter().position(|&c| c == '%' || c == '\n');
            if let Some(len) = close.filter(|&len| len > 0 && chars[i + 1 + len] == '%') {
                let inner: String = chars[i + 1..i + 1 + len].iter().collect();
                match self.reference(&inner) {
                    Some(value) => out.push_str(&value),
                    None if batch => {}
                    None => {
                        out.push('%');
                        out.push_str(&inner);
                        out.push('%');
                    }
                }
                i += len + 2;
                continue;
            }
            if !batch {
                out.push('%');
            }
            i += 1;
        }
        out
    }

    /// The expansion done as each command runs: `for` variables, then
    /// `!var!` when delayed expansion is on.
    pub(super) fn late(&mut self, text: &str) -> String {
        let text = self.expand_for_vars(text);
        if self.delayed {
            self.expand_delayed(&text)
        } else {
            text
        }
    }

    pub(super) fn expand_for_vars(&mut self, text: &str) -> String {
        if self.for_vars.is_empty() || !text.contains('%') {
            return text.to_string();
        }
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::new();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] != '%' {
                out.push(chars[i]);
                i += 1;
                continue;
            }
            if chars.get(i + 1) == Some(&'~') {
                let bound: Vec<char> = self.for_vars.iter().map(|(c, _)| *c).collect();
                let is_var = |c: char| bound.contains(&c);
                if let Some((mods, var, c, used)) = parse_modifiers(&chars[i + 2..], &is_var) {
                    let value = self.for_value(c);
                    out.push_str(&self.modify(&value, &mods, var.as_deref(), false));
                    i += 2 + used;
                    continue;
                }
            } else if let Some(&c) = chars.get(i + 1) {
                if self.for_vars.iter().any(|(v, _)| *v == c) {
                    let value = self.for_value(c);
                    out.push_str(&value);
                    i += 2;
                    continue;
                }
            }
            out.push('%');
            i += 1;
        }
        out
    }

    fn for_value(&self, var: char) -> String {
        self.for_vars.iter().rev().find(|(v, _)| *v == var).map(|(_, value)| value.clone()).unwrap_or_default()
    }

    /// `!var!` expansion. When the text has a `!`, carets outside quotes
    /// escape once more (`^!` is a `!`).
    pub(super) fn expand_delayed(&mut self, text: &str) -> String {
        if !text.contains('!') {
            return text.to_string();
        }
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::new();
        let mut quoted = false;
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            match c {
                '"' => {
                    quoted = !quoted;
                    out.push(c);
                    i += 1;
                }
                '^' if !quoted => {
                    if let Some(&next) = chars.get(i + 1) {
                        out.push(next);
                    }
                    i += 2;
                }
                '!' => {
                    match chars[i + 1..].iter().position(|&c| c == '!') {
                        Some(len) if len > 0 => {
                            let inner: String = chars[i + 1..i + 1 + len].iter().collect();
                            if let Some(value) = self.reference(&inner) {
                                out.push_str(&value);
                            }
                            i += len + 2;
                        }
                        Some(_) => i += 2,
                        None => i += 1,
                    }
                }
                _ => {
                    out.push(c);
                    i += 1;
                }
            }
        }
        out
    }

    /// A batch argument (`%0` is the batch file as it was named).
    pub(super) fn arg(&self, n: usize) -> String {
        self.frames.last().and_then(|frame| frame.args.get(n).cloned()).unwrap_or_default()
    }

    /// `%*`: the arguments as given, before any `shift`.
    fn all_args(&self) -> String {
        self.frames.last().map(|frame| frame.args_text.clone()).unwrap_or_default()
    }

    /// A full path with each part in its 8.3 form where it has one.
    fn short_path(&mut self, full: &str) -> String {
        let Some(drive) = path::drive_of(full) else { return full.to_string() };
        let mut out = format!("{drive}:\\");
        let mut long = out.clone();
        for part in full[3.min(full.len())..].split('\\').filter(|p| !p.is_empty()) {
            let short = self
                .host
                .list_dir(&long)
                .ok()
                .and_then(|entries| entries.into_iter().find(|e| e.name.eq_ignore_ascii_case(part)))
                .map(|e| e.short_name.unwrap_or(e.name))
                .unwrap_or_else(|| part.to_string());
            out = path::join(&out, &short);
            long = path::join(&long, part);
        }
        out
    }

    /// Apply `%~` modifiers to a value: `f` full path, `d` drive, `p`
    /// directory, `n` name, `x` extension, `s` (as `f`), `a` attributes,
    /// `t` time, `z` size; `$VAR:` searches the directories in VAR. With
    /// no letters, the value without its quotes. For `%~0` the path is the
    /// running batch file's.
    pub(super) fn modify(&mut self, value: &str, mods: &str, search: Option<&str>, arg0: bool) -> String {
        let raw = strip_outer_quotes(value).to_string();
        let mods = mods.to_ascii_lowercase();
        if mods.is_empty() && search.is_none() {
            return raw;
        }
        let full = if let Some(var) = search {
            let name = raw.clone();
            let found = self.path_dirs(var).into_iter().map(|dir| path::join(&dir, &name)).find(|p| self.host.metadata(p).is_ok());
            match found {
                Some(found) => found,
                None => return String::new(),
            }
        } else if arg0 && !self.frames.is_empty() {
            self.frames.last().map(|frame| frame.path.clone()).unwrap_or_default()
        } else if raw.is_empty() {
            return String::new();
        } else {
            self.full_path(&raw)
        };
        let mut parts = Vec::new();
        if mods.contains(['a', 't', 'z']) {
            if let Ok(meta) = self.host.metadata(&full) {
                if mods.contains('a') {
                    parts.push(attribute_text(meta.attributes));
                }
                if mods.contains('t') {
                    parts.push(format!("{} {}", day_text(&meta.modified), clock_text(&meta.modified)));
                }
                if mods.contains('z') && !meta.is_dir() {
                    parts.push(meta.size.to_string());
                }
            }
        }
        let wants = |c: char| mods.contains(c);
        // `s`: the short names of the parts of the path (alone, as `f`).
        let full = if wants('s') { self.short_path(&full) } else { full };
        let parts_wanted = mods.contains(['d', 'p', 'n', 'x']);
        let path_part = if wants('f') || (wants('s') && !parts_wanted) || (search.is_some() && !parts_wanted) {
            Some(full.clone())
        } else if mods.contains(['d', 'p', 'n', 'x']) {
            let name = path::file_name(&full);
            let dir_end = full.len() - name.len();
            let (stem, ext) = split_ext(name);
            let mut text = String::new();
            if wants('d') {
                text.push_str(&full[..2.min(full.len())]);
            }
            if wants('p') {
                text.push_str(&full[2.min(dir_end)..dir_end]);
            }
            if wants('n') {
                text.push_str(stem);
            }
            if wants('x') {
                text.push_str(ext);
            }
            Some(text)
        } else {
            None
        };
        if let Some(path_part) = path_part {
            parts.push(path_part);
        }
        parts.join(" ")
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
    fn substrings() {
        assert_eq!(substring("abcdef", "2").as_deref(), Some("cdef"));
        assert_eq!(substring("abcdef", "1,3").as_deref(), Some("bcd"));
        assert_eq!(substring("abcdef", "-2").as_deref(), Some("ef"));
        assert_eq!(substring("abcdef", "0,-2").as_deref(), Some("abcd"));
        assert_eq!(substring("abcdef", "-3,2").as_deref(), Some("de"));
        assert_eq!(substring("abc", "5").as_deref(), Some(""));
        assert_eq!(substring("abc", "x"), None);
    }

    #[test]
    fn replacements() {
        assert_eq!(replace("a-b-c", "-", "+"), "a+b+c");
        assert_eq!(replace("Hello World", "WORLD", "there"), "Hello there");
        assert_eq!(replace("a b c", " ", ""), "abc");
        assert_eq!(replace("C:\\dir\\file", "*\\", ""), "dir\\file");
    }

    #[test]
    fn modifier_parsing_backs_off_to_the_variable() {
        let digit = |c: char| c.is_ascii_digit();
        assert_eq!(parse_modifiers(&"dp0".chars().collect::<Vec<_>>(), &digit), Some(("dp".into(), None, '0', 3)));
        let f = |c: char| c == 'f';
        assert_eq!(parse_modifiers(&"nxf".chars().collect::<Vec<_>>(), &f), Some(("nx".into(), None, 'f', 3)));
        assert_eq!(parse_modifiers(&"ff".chars().collect::<Vec<_>>(), &f), Some(("f".into(), None, 'f', 2)));
        let i = |c: char| c == 'i';
        assert_eq!(
            parse_modifiers(&"$PATH:i".chars().collect::<Vec<_>>(), &i),
            Some((String::new(), Some("PATH".into()), 'i', 7))
        );
        assert_eq!(parse_modifiers(&"q".chars().collect::<Vec<_>>(), &i), None);
    }

    #[test]
    fn dates_and_times() {
        let stamp = Stamp { year: 2026, month: 11, day: 30, hour: 9, minute: 5, second: 3, centisecond: 7 };
        assert_eq!(day_text(&stamp), "11/30/2026");
        assert_eq!(clock_text(&stamp), "09:05 AM");
        assert_eq!(clock_text(&Stamp { hour: 0, ..stamp }), "12:05 AM");
        assert_eq!(clock_text(&Stamp { hour: 13, ..stamp }), "01:05 PM");
        assert_eq!(weekday(&stamp), 1);
        assert_eq!(attribute_text(attr::ARCHIVE | attr::READONLY), "-ra------");
    }
}
