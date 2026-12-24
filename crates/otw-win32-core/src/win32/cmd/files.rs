//! The built-in commands about files and directories: `dir`, `type`,
//! `copy`, `del`, `ren`, `move`, `md` and `rd`, and the file helpers the
//! rest of the interpreter uses.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::builtins::volume_header;
use super::child::reader_gone;
use super::exec::split_words;
use super::expand::{clock_text, day_text};
use super::host::{attr, DirEntry, Error, OpenMode};
use super::path::{self, has_wildcards, is_root, split_ext};
use super::{Cmd, Handle, Io};

/// How much of a file `type` and `copy` read at once (#1842).
const PART: usize = 64 * 1024;

/// Argument words, with the switches (`/s`, `/a:h`, lower case, without
/// their `/`) apart from the other words (quotes kept).
pub(super) struct Args {
    pub words: Vec<String>,
    pub switches: Vec<String>,
}

impl Args {
    pub fn parse(text: &str) -> Self {
        let mut words = Vec::new();
        let mut switches = Vec::new();
        for word in split_words(text) {
            if let Some(rest) = word.strip_prefix('/') {
                // `/s/b` is two switches; `/a:-h` one with its value.
                for switch in rest.split('/').filter(|s| !s.is_empty()) {
                    switches.push(switch.to_ascii_lowercase());
                }
            } else {
                words.push(word);
            }
        }
        Args { words, switches }
    }

    pub fn has(&self, switch: &str) -> bool {
        self.switches.iter().any(|s| s == switch)
    }

    /// The value of a switch that takes letters: `/a:hs` or `/ahs`.
    pub fn value(&self, switch: char) -> Option<String> {
        self.switches.iter().filter(|s| s.starts_with(switch)).last().map(|s| {
            let rest = &s[switch.len_utf8()..];
            rest.strip_prefix(':').unwrap_or(rest).to_string()
        })
    }
}

/// Whether `copy`, `move` and `xcopy` ask before replacing a file, and
/// whether the answer was "All".
pub(super) struct Overwrite {
    prompt: bool,
    all: bool,
}

/// A number with thousands separators (`1,234,567`).
pub(super) fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Whether an entry passes `dir /a`'s attribute letters (`d`, `h`, `s`,
/// `r`, `a`, each possibly after `-`).
fn attributes_match(attributes: u32, letters: &str) -> bool {
    let mut negate = false;
    for c in letters.chars() {
        if c == '-' {
            negate = true;
            continue;
        }
        let bit = match c {
            'd' => attr::DIRECTORY,
            'h' => attr::HIDDEN,
            's' => attr::SYSTEM,
            'r' => attr::READONLY,
            'a' => attr::ARCHIVE,
            _ => 0,
        };
        if bit != 0 && (attributes & bit != 0) == negate {
            return false;
        }
        negate = false;
    }
    true
}

/// The new name `ren` gives `name` from a pattern with wildcards: `?`
/// keeps the character there, `*` the rest, for the name and the
/// extension each (`*.bak`, `a?c.*`).
pub(super) fn wildcard_name(name: &str, pattern: &str) -> String {
    fn part(source: &str, pattern: &str) -> String {
        let source: Vec<char> = source.chars().collect();
        let mut out = String::new();
        let mut i = 0;
        for c in pattern.chars() {
            match c {
                '?' => {
                    if let Some(&s) = source.get(i) {
                        out.push(s);
                    }
                    i += 1;
                }
                '*' => {
                    out.extend(source.iter().skip(i));
                    i = source.len();
                }
                _ => {
                    out.push(c);
                    i += 1;
                }
            }
        }
        out
    }
    let (stem, ext) = split_ext(name);
    let ext = ext.strip_prefix('.').unwrap_or(ext);
    match pattern.rfind('.') {
        Some(dot) => {
            let new_stem = part(stem, &pattern[..dot]);
            let new_ext = part(ext, &pattern[dot + 1..]);
            if new_ext.is_empty() {
                new_stem
            } else {
                format!("{new_stem}.{new_ext}")
            }
        }
        None => part(name, pattern),
    }
}

/// How `dir` shows each entry besides its name.
#[derive(Clone, Copy)]
struct DirStyle {
    bare: bool,
    recurse: bool,
    lower: bool,
    /// `/w`: names across the screen.
    wide: bool,
    /// `/d`: as `/w`, but in order down each column.
    by_column: bool,
    /// `/x`: the short name before the name.
    short: bool,
    /// `/q`: the owner before the name.
    owner: bool,
}

/// `dir /p`: pausing after each screenful of output.
struct Pager {
    /// Lines to a page; `None` when not paging.
    page: Option<usize>,
    used: usize,
}

/// One listed directory of `dir`: its entries and their totals.
struct Listing {
    lines: String,
    files: u64,
    dirs: u64,
    bytes: u64,
}

impl Cmd<'_> {
    /// The entries of a directory matching a wildcard pattern (a full
    /// path whose last part is the pattern), without those having any of
    /// the `exclude` attributes.
    pub(super) fn glob(&mut self, pattern: &str, exclude: u32) -> Vec<DirEntry> {
        let dir = path::parent(pattern);
        let name = path::file_name(pattern);
        self.host
            .list_dir(&dir)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| path::matches(name, &e.name) && e.meta.attributes & exclude == 0)
            .collect()
    }

    /// What is left to read from `from`, written to `to` a part at a time
    /// as it is read (`type`, `copy file con`, #1842: a 96 MB file was
    /// read whole first). Each part goes up to its last LF, the rest with
    /// the next: a character the console's decoding would cut in two
    /// stays whole (a part with none is written at 1 MiB). The first write
    /// that fails ends it, with its error.
    pub(super) fn pass_on(&mut self, from: Handle, to: Handle) -> Result<(), Error> {
        let mut buffer = vec![0u8; PART];
        let mut held: Vec<u8> = Vec::new();
        while let Ok(n) = self.host.read(from, &mut buffer) {
            if n == 0 {
                break;
            }
            held.extend_from_slice(&buffer[..n]);
            let cut = match held.iter().rposition(|&b| b == b'\n') {
                Some(at) => at + 1,
                None if held.len() >= 1 << 20 => held.len(),
                None => continue,
            };
            let rest = held.split_off(cut);
            self.host.write(to, &held)?;
            held = rest;
        }
        if held.is_empty() {
            Ok(())
        } else {
            self.host.write(to, &held)
        }
    }

    /// Everything left to read from a stream.
    pub(super) fn read_all(&mut self, handle: Handle) -> Vec<u8> {
        let mut data = Vec::new();
        let mut buf = vec![0u8; PART];
        while let Ok(n) = self.host.read(handle, &mut buf) {
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
        }
        data
    }

    /// The file `full` opened to read (a folder is refused, as reading it
    /// is).
    fn open_to_read(&mut self, full: &str) -> Result<Handle, Error> {
        if self.is_dir(full) {
            return Err(Error::AccessDenied);
        }
        self.host.open(full, OpenMode::Read)
    }

    pub(super) fn read_file(&mut self, full: &str) -> Result<Vec<u8>, Error> {
        let handle = self.open_to_read(full)?;
        let data = self.read_all(handle);
        self.host.close(handle);
        Ok(data)
    }

    pub(super) fn read_text(&mut self, full: &str) -> Result<String, Error> {
        let bytes = self.read_file(full)?;
        Ok(self.host.decode(&bytes))
    }

    fn write_file(&mut self, full: &str, data: &[u8]) -> Result<(), Error> {
        let handle = self.host.open(full, OpenMode::Write)?;
        let result = self.host.write(handle, data);
        self.host.close(handle);
        result
    }

    /// Ask `question (Y/N)? ` on the console; whether the answer was yes.
    pub(super) fn confirm(&mut self, question: &str, io: Io) -> bool {
        self.out(io, &format!("{question} (Y/N)? "));
        match self.host.read_line(io.stdin) {
            Ok(Some(answer)) => answer.trim_start().starts_with(['y', 'Y']),
            _ => false,
        }
    }

    /// How `copy`, `move` and `xcopy` treat an existing destination: they
    /// ask unless `/y` (or `COPYCMD=/Y`) says not to; `/-y` on the line
    /// overrides `COPYCMD`. `copy` and `move` do not ask in a batch file
    /// unless told to with `/-y`; `xcopy` always does.
    pub(super) fn overwrite_policy(&self, args: &Args, batch_exempt: bool) -> Overwrite {
        let mut prompt = !(batch_exempt && !self.frames.is_empty());
        let preset = Args::parse(self.env.get("COPYCMD").unwrap_or(""));
        for switch in preset.switches.iter().chain(args.switches.iter()) {
            match switch.as_str() {
                "y" => prompt = false,
                "-y" => prompt = true,
                _ => {}
            }
        }
        Overwrite { prompt, all: false }
    }

    /// Whether `target` may be written: it does not exist, the policy
    /// does not ask, or the answer to the question was yes (or all).
    /// `copy` and `move` ask `Overwrite file? (Yes/No/All): `, `xcopy`
    /// `Overwrite file (Yes/No/All)? `.
    pub(super) fn may_replace(&mut self, target: &str, policy: &mut Overwrite, xcopy: bool, io: Io) -> bool {
        if !policy.prompt || policy.all || self.host.metadata(target).is_err() {
            return true;
        }
        let question = if xcopy { format!("Overwrite {target} (Yes/No/All)? ") } else { format!("Overwrite {target}? (Yes/No/All): ") };
        self.out(io, &question);
        let answer = match self.host.read_line(io.stdin) {
            Ok(Some(answer)) => answer.trim_start().chars().next().map(|c| c.to_ascii_lowercase()),
            _ => None,
        };
        match answer {
            Some('a') => {
                policy.all = true;
                true
            }
            Some('y') => true,
            _ => false,
        }
    }

    /// `dir [paths] [/b] [/s] [/a[:attrs]] [/o[:order]] [/l] [/w] [/d] [/x]
    /// [/q] [/p] [/n]`.
    pub(super) fn dir(&mut self, args: &str, io: Io) -> i32 {
        let preset = self.env.get("DIRCMD").unwrap_or("").to_string();
        let args = Args::parse(&format!("{preset} {args}"));
        let bare = args.has("b");
        let recurse = args.has("s");
        let lower = args.has("l");
        // `/n` (names on the right) is the format there is anyway.
        let by_column = args.has("d");
        let wide = args.has("w") || by_column;
        let style = DirStyle { bare, recurse, lower, wide, by_column, short: args.has("x"), owner: args.has("q") };
        let page = (args.has("p") && self.host.is_console(io.stdout)).then(|| self.host.console_size().1.saturating_sub(1).max(1));
        let mut pager = Pager { page, used: 0 };
        let attrs = args.value('a');
        let order = args.value('o');
        let targets = if args.words.is_empty() { vec![".".to_string()] } else { args.words.clone() };
        let mut header_shown = false;
        let mut code = 0;
        for target in &targets {
            if self.pipe_gone {
                break;
            }
            let full = self.full_path(target);
            let (dir, pattern) = if self.is_dir(&full) {
                (full.clone(), "*".to_string())
            } else {
                (path::parent(&full), path::file_name(&full).to_string())
            };
            let drive = path::drive_of(&dir).unwrap_or(self.drive);
            if !bare && !header_shown {
                header_shown = true;
                let header = match self.host.volume(drive) {
                    Some(volume) => volume_header(drive, &volume),
                    None => format!(" Volume in drive {drive} has no label.\r\n"),
                };
                self.dir_out(io, &header, &mut pager);
            }
            if !self.is_dir(&dir) {
                self.errln(io, "The system cannot find the path specified.");
                code = 1;
                continue;
            }
            let mut dirs = vec![dir.clone()];
            let (mut files, mut subdirs, mut bytes, mut listed) = (0, 0, 0, 0);
            let mut i = 0;
            while i < dirs.len() && !self.pipe_gone {
                let current = dirs[i].clone();
                i += 1;
                if recurse {
                    let children: Vec<String> = self
                        .host
                        .list_dir(&current)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|e| e.meta.is_dir())
                        .map(|e| path::join(&current, &e.name))
                        .collect();
                    let tail = dirs.split_off(i);
                    dirs.extend(children);
                    dirs.extend(tail);
                }
                let listing = self.dir_listing(&current, &pattern, style, attrs.as_deref(), order.as_deref());
                if listing.files + listing.dirs == 0 {
                    continue;
                }
                listed += 1;
                files += listing.files;
                subdirs += listing.dirs;
                bytes += listing.bytes;
                if bare {
                    self.dir_out(io, &listing.lines, &mut pager);
                    continue;
                }
                let mut text = format!("\r\n Directory of {current}\r\n\r\n{}", listing.lines);
                text.push_str(&format!("{:>16} File(s) {:>14} bytes\r\n", grouped(listing.files), grouped(listing.bytes)));
                if !recurse {
                    let free = self.host.volume(drive).map(|v| v.free_bytes).unwrap_or(0);
                    text.push_str(&format!("{:>16} Dir(s) {:>15} bytes free\r\n", grouped(listing.dirs), grouped(free)));
                }
                self.dir_out(io, &text, &mut pager);
            }
            if self.pipe_gone {
                break;
            }
            if listed == 0 {
                self.errln(io, "File Not Found");
                code = 1;
            } else if recurse && !bare {
                let free = self.host.volume(drive).map(|v| v.free_bytes).unwrap_or(0);
                let text = format!(
                    "\r\n     Total Files Listed:\r\n{:>16} File(s) {:>14} bytes\r\n{:>16} Dir(s) {:>15} bytes free\r\n",
                    grouped(files),
                    grouped(bytes),
                    grouped(subdirs),
                    grouped(free)
                );
                self.dir_out(io, &text, &mut pager);
            }
        }
        code
    }

    /// Write `dir`'s output, pausing for a key after each page when
    /// `/p` asked for it (the keys come from the console).
    fn dir_out(&mut self, io: Io, text: &str, pager: &mut Pager) {
        let Some(page) = pager.page else {
            self.dir_write(io, text);
            return;
        };
        for line in text.split_inclusive("\r\n") {
            if pager.used >= page {
                self.out(io, "Press any key to continue . . . ");
                let stdin = self.io.stdin;
                self.host.wait_key(stdin);
                self.out(io, "\r\n");
                pager.used = 0;
            }
            self.out(io, line);
            pager.used += 1;
        }
    }

    fn dir_listing(&mut self, dir: &str, pattern: &str, style: DirStyle, attrs: Option<&str>, order: Option<&str>) -> Listing {
        let DirStyle { bare, recurse, lower, wide, by_column, short, owner } = style;
        let mut entries: Vec<DirEntry> = Vec::new();
        if !bare && !is_root(dir) && path::matches(pattern, ".") {
            let own = self.host.metadata(dir).unwrap_or_default();
            let up = self.host.metadata(&path::parent(dir)).unwrap_or_default();
            entries.push(DirEntry { name: ".".to_string(), short_name: None, meta: own });
            entries.push(DirEntry { name: "..".to_string(), short_name: None, meta: up });
        }
        let mut found: Vec<DirEntry> = self
            .host
            .list_dir(dir)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| path::matches(pattern, &e.name))
            .collect();
        if let Some(order) = order {
            sort_entries(&mut found, order);
        }
        entries.extend(found);
        entries.retain(|e| match attrs {
            None => e.meta.attributes & (attr::HIDDEN | attr::SYSTEM) == 0,
            Some(letters) => attributes_match(e.meta.attributes, letters),
        });
        let mut listing = Listing { lines: String::new(), files: 0, dirs: 0, bytes: 0 };
        let mut cells: Vec<String> = Vec::new();
        let default_owner = {
            let domain = self.env.get("USERDOMAIN").or(self.env.get("COMPUTERNAME")).unwrap_or("OTW");
            format!("{domain}\\{}", self.env.get("USERNAME").unwrap_or("user"))
        };
        for entry in entries {
            let name = if lower { entry.name.to_lowercase() } else { entry.name.clone() };
            if entry.meta.is_dir() {
                listing.dirs += 1;
            } else {
                listing.files += 1;
                listing.bytes += entry.meta.size;
            }
            if bare {
                let shown = if recurse { path::join(dir, &name) } else { name };
                listing.lines.push_str(&format!("{shown}\r\n"));
                continue;
            }
            if wide {
                cells.push(if entry.meta.is_dir() { format!("[{name}]") } else { name });
                continue;
            }
            let stamp = format!("{}  {}", day_text(&entry.meta.modified), clock_text(&entry.meta.modified));
            let mut extra = String::new();
            if short {
                let short_name = entry.short_name.clone().unwrap_or_default();
                extra.push_str(&format!("{short_name:<12} "));
            }
            if owner {
                let own = if entry.name == "." || entry.name == ".." {
                    None
                } else {
                    self.host.owner(&path::join(dir, &entry.name))
                };
                extra.push_str(&format!("{:<22} ", own.unwrap_or_else(|| default_owner.clone())));
            }
            if entry.meta.is_dir() {
                listing.lines.push_str(&format!("{stamp}    <DIR>          {extra}{name}\r\n"));
            } else {
                listing.lines.push_str(&format!("{stamp} {:>17} {extra}{name}\r\n", grouped(entry.meta.size)));
            }
        }
        if wide {
            let width = cells.iter().map(|c| c.chars().count()).max().unwrap_or(0) + 2;
            let columns = (self.host.console_size().0 / width).max(1).min(cells.len().max(1));
            let rows = cells.len().div_ceil(columns);
            // `/w` goes along each row, `/d` down each column.
            let at = |row: usize, column: usize| if by_column { column * rows + row } else { row * columns + column };
            for row in 0..rows {
                let row: Vec<&String> = (0..columns).filter_map(|column| cells.get(at(row, column))).collect();
                let mut line = String::new();
                for (i, cell) in row.iter().enumerate() {
                    line.push_str(cell);
                    if i + 1 < row.len() {
                        line.push_str(&" ".repeat(width - cell.chars().count()));
                    }
                }
                listing.lines.push_str(&line);
                listing.lines.push_str("\r\n");
            }
        }
        listing
    }

    /// `type files`: each file's bytes as they are; with several (or a
    /// wildcard) each one's name first, on the error stream.
    pub(super) fn type_files(&mut self, args: &str, io: Io) -> i32 {
        let args = Args::parse(args);
        if args.words.is_empty() {
            self.errln(io, "The syntax of the command is incorrect.");
            return 1;
        }
        let several = args.words.len() > 1 || args.words.iter().any(|w| has_wildcards(w));
        let mut code = 0;
        let mut gone = false;
        for word in &args.words {
            let full = self.full_path(word);
            let files: Vec<String> = if has_wildcards(&full) {
                let dir = path::parent(&full);
                self.glob(&full, 0).into_iter().filter(|e| !e.meta.is_dir()).map(|e| path::join(&dir, &e.name)).collect()
            } else {
                vec![full.clone()]
            };
            if files.is_empty() {
                self.errln(io, "The system cannot find the file specified.");
                code = 1;
            }
            for file in files {
                // (Read and written a part at a time, #1842.)
                match self.open_to_read(&file) {
                    Ok(handle) => {
                        if several {
                            let name = format!("\r\n{}\r\n\r\n\r\n", path::file_name(&file));
                            self.errln_raw(io, &name);
                        }
                        let passed = self.pass_on(handle, io.stdout);
                        self.host.close(handle);
                        if let Err(error) = passed {
                            self.output_failed(io, &error);
                            if reader_gone(&error) {
                                gone = true;
                            }
                        }
                    }
                    Err(error) => {
                        self.errln(io, error.message());
                        if several {
                            self.errln(io, &format!("Error occurred while processing: {word}."));
                        }
                        code = 1;
                    }
                }
            }
        }
        // Into a pipe nobody reads: failed for `||`, ERRORLEVEL 0 (also
        // with a file that is not there; pipe1621.cmd round 3, #1632).
        if gone {
            self.failed_level_zero = true;
            return 1;
        }
        code
    }

    pub(super) fn errln_raw(&mut self, io: Io, text: &str) {
        let bytes = self.host.encode(text);
        let _ = self.host.write(io.stderr, &bytes);
    }

    /// The files a source of `copy`/`move` names: a wildcard's matches, a
    /// directory's files, or the file itself.
    fn sources(&mut self, word: &str, with_dirs: bool) -> Vec<String> {
        let full = self.full_path(word);
        if has_wildcards(&full) {
            let dir = path::parent(&full);
            return self
                .glob(&full, attr::HIDDEN | attr::SYSTEM)
                .into_iter()
                .filter(|e| with_dirs || !e.meta.is_dir())
                .map(|e| path::join(&dir, &e.name))
                .collect();
        }
        match self.host.metadata(&full) {
            Ok(meta) if meta.is_dir() && !with_dirs => {
                let pattern = path::join(&full, "*");
                self.sources(&pattern, false)
            }
            Ok(_) => vec![full],
            Err(_) => Vec::new(),
        }
    }

    /// `copy [/y] source[+source...] [destination]`.
    pub(super) fn copy(&mut self, args: &str, io: Io) -> i32 {
        let args = Args::parse(args);
        // `a+b`, `a + b` and `a +b` all join sources.
        let mut groups: Vec<Vec<String>> = Vec::new();
        let mut join_next = false;
        for word in &args.words {
            let parts: Vec<String> = word.split('+').filter(|p| !p.is_empty()).map(str::to_string).collect();
            if (join_next || word.starts_with('+')) && !groups.is_empty() {
                if let Some(last) = groups.last_mut() {
                    last.extend(parts);
                }
            } else if !parts.is_empty() {
                groups.push(parts);
            }
            join_next = word.ends_with('+');
        }
        if groups.is_empty() || groups.len() > 2 {
            self.errln(io, "The syntax of the command is incorrect.");
            return 1;
        }
        let mut policy = self.overwrite_policy(&args, true);
        let is_con = |word: &str| matches!(path::unquote(word).to_ascii_lowercase().as_str(), "con" | "con:");
        if groups[0].len() == 1 && is_con(&groups[0][0]) {
            return self.copy_console(groups.get(1).and_then(|g| g.first()), &mut policy, io);
        }
        let wildcard = groups[0].iter().any(|s| has_wildcards(s));
        let mut files = Vec::new();
        for source in &groups[0] {
            files.extend(self.sources(source, false));
        }
        if files.is_empty() {
            self.errln(io, "The system cannot find the file specified.");
            self.out(io, "        0 file(s) copied.\r\n");
            return 1;
        }
        if groups.get(1).and_then(|g| g.first()).is_some_and(|d| is_con(d)) {
            for file in &files {
                match self.open_to_read(file) {
                    Ok(handle) => {
                        let _ = self.pass_on(handle, io.stdout);
                        self.host.close(handle);
                    }
                    Err(error) => {
                        self.errln(io, error.message());
                        return 1;
                    }
                }
            }
            self.out(io, "        1 file(s) copied.\r\n");
            return 0;
        }
        let dest = match groups.get(1).and_then(|g| g.first()) {
            Some(dest) => self.full_path(dest),
            None => self.cwd(),
        };
        let dest_is_dir = self.is_dir(&dest);
        let concatenate = groups[0].len() > 1 || ((wildcard || files.len() > 1) && !dest_is_dir && groups.len() == 2);
        let several = wildcard || files.len() > 1;
        if concatenate {
            let mut data = Vec::new();
            for file in &files {
                if several || groups[0].len() > 1 {
                    let name = path::file_name(file).to_string();
                    self.outln(io, &name);
                }
                match self.read_file(file) {
                    Ok(bytes) => data.extend(bytes),
                    Err(error) => {
                        self.errln(io, error.message());
                        return 1;
                    }
                }
            }
            if !self.may_replace(&dest, &mut policy, false, io) {
                self.out(io, "        0 file(s) copied.\r\n");
                return 1;
            }
            if let Err(error) = self.write_file(&dest, &data) {
                self.errln(io, error.message());
                self.out(io, "        0 file(s) copied.\r\n");
                return 1;
            }
            self.out(io, "        1 file(s) copied.\r\n");
            return 0;
        }
        let mut copied = 0;
        let mut declined = false;
        for file in &files {
            let target = if dest_is_dir { path::join(&dest, path::file_name(file)) } else { dest.clone() };
            if target.eq_ignore_ascii_case(file) {
                self.errln(io, "The file cannot be copied onto itself.");
                self.out(io, &format!("{copied:>9} file(s) copied.\r\n"));
                return 1;
            }
            if several {
                let name = path::file_name(file).to_string();
                self.outln(io, &name);
            }
            if !self.may_replace(&target, &mut policy, false, io) {
                declined = true;
                continue;
            }
            if let Err(error) = self.host.copy_file(file, &target) {
                self.errln(io, error.message());
                self.out(io, &format!("{copied:>9} file(s) copied.\r\n"));
                return 1;
            }
            copied += 1;
        }
        self.out(io, &format!("{copied:>9} file(s) copied.\r\n"));
        if declined && copied == 0 {
            1
        } else {
            0
        }
    }

    /// `copy con file`: the lines typed (or read from the standard input)
    /// up to Ctrl+Z become the file.
    fn copy_console(&mut self, dest: Option<&String>, policy: &mut Overwrite, io: Io) -> i32 {
        let Some(dest) = dest else {
            self.errln(io, "The syntax of the command is incorrect.");
            return 1;
        };
        let dest = self.full_path(dest);
        if !self.may_replace(&dest, policy, false, io) {
            self.out(io, "        0 file(s) copied.\r\n");
            return 1;
        }
        let mut text = String::new();
        while let Ok(Some(line)) = self.host.read_line(io.stdin) {
            if let Some(at) = line.find('\u{1a}') {
                if at > 0 {
                    text.push_str(&line[..at]);
                    text.push_str("\r\n");
                }
                break;
            }
            text.push_str(&line);
            text.push_str("\r\n");
        }
        let bytes = self.host.encode(&text);
        if let Err(error) = self.write_file(&dest, &bytes) {
            self.errln(io, error.message());
            self.out(io, "        0 file(s) copied.\r\n");
            return 1;
        }
        self.out(io, "        1 file(s) copied.\r\n");
        0
    }

    /// `del [/p] [/f] [/s] [/q] [/a[:attrs]] names`.
    pub(super) fn del(&mut self, args: &str, io: Io) -> i32 {
        let args = Args::parse(args);
        if args.words.is_empty() {
            self.errln(io, "The syntax of the command is incorrect.");
            return 1;
        }
        let (quiet, force, recurse, prompt_each) = (args.has("q"), args.has("f"), args.has("s"), args.has("p"));
        let attrs = args.value('a');
        for word in &args.words {
            let mut full = self.full_path(word);
            let mut everything = matches!(path::file_name(&full), "*" | "*.*");
            if self.is_dir(&full) {
                full = path::join(&full, "*");
                everything = true;
            }
            if everything && !quiet && !prompt_each && !self.confirm(&format!("{full}, Are you sure"), io) {
                continue;
            }
            let pattern = path::file_name(&full).to_string();
            let mut dirs = vec![path::parent(&full)];
            let mut deleted = 0;
            let mut i = 0;
            while i < dirs.len() {
                let dir = dirs[i].clone();
                i += 1;
                let entries = self.host.list_dir(&dir).unwrap_or_default();
                if recurse {
                    dirs.extend(entries.iter().filter(|e| e.meta.is_dir()).map(|e| path::join(&dir, &e.name)));
                }
                for entry in entries {
                    if entry.meta.is_dir() || !path::matches(&pattern, &entry.name) {
                        continue;
                    }
                    let passes = match &attrs {
                        Some(letters) => attributes_match(entry.meta.attributes, letters),
                        None => entry.meta.attributes & (attr::HIDDEN | attr::SYSTEM) == 0,
                    };
                    if !passes {
                        continue;
                    }
                    let file = path::join(&dir, &entry.name);
                    deleted += 1;
                    if prompt_each && !self.confirm(&format!("{file}, Delete"), io) {
                        continue;
                    }
                    if entry.meta.attributes & attr::READONLY != 0 && !force {
                        self.errln(io, &format!("{file}\r\nAccess is denied."));
                        continue;
                    }
                    match self.host.remove_file(&file) {
                        Ok(()) if recurse && !quiet => self.outln(io, &format!("Deleted file - {file}")),
                        Ok(()) => {}
                        Err(error) => self.errln(io, &format!("{file}\r\n{}", error.message())),
                    }
                }
            }
            if deleted == 0 {
                self.errln(io, &format!("Could Not Find {full}"));
            }
        }
        0
    }

    /// `ren source newname` (wildcards in both).
    pub(super) fn ren(&mut self, args: &str, io: Io) -> i32 {
        let args = Args::parse(args);
        if args.words.len() != 2 || args.words[1].contains(['\\', '/', ':']) {
            self.errln(io, "The syntax of the command is incorrect.");
            return 1;
        }
        let new_name = path::unquote(&args.words[1]);
        let sources = self.sources(&args.words[0], true);
        if sources.is_empty() {
            self.errln(io, "The system cannot find the file specified.");
            return 1;
        }
        let mut code = 0;
        for source in sources {
            let name = path::file_name(&source);
            let new = if has_wildcards(&new_name) { wildcard_name(name, &new_name) } else { new_name.clone() };
            let target = path::join(&path::parent(&source), &new);
            if self.host.metadata(&target).is_ok() && !target.eq_ignore_ascii_case(&source) {
                self.errln(io, Error::AlreadyExists.message());
                code = 1;
                continue;
            }
            if let Err(error) = self.host.rename(&source, &target) {
                self.errln(io, error.message());
                code = 1;
            }
        }
        code
    }

    /// `move [/y] sources destination`.
    pub(super) fn move_files(&mut self, args: &str, io: Io) -> i32 {
        let args = Args::parse(args);
        if args.words.len() < 2 {
            self.errln(io, "The syntax of the command is incorrect.");
            return 1;
        }
        let (dest, sources) = args.words.split_last().map(|(d, s)| (d.clone(), s.to_vec())).unwrap_or_default();
        let dest = self.full_path(&dest);
        let dest_is_dir = self.is_dir(&dest);
        let mut files = Vec::new();
        for source in &sources {
            files.extend(self.sources(source, true));
        }
        if files.is_empty() {
            self.errln(io, "The system cannot find the file specified.");
            return 1;
        }
        let mut policy = self.overwrite_policy(&args, true);
        let (mut moved_files, mut moved_dirs) = (0, 0);
        let mut declined = false;
        for file in files {
            let is_dir = self.is_dir(&file);
            let target = if dest_is_dir { path::join(&dest, path::file_name(&file)) } else { dest.clone() };
            if !target.eq_ignore_ascii_case(&file) && self.is_file(&target) && !is_dir {
                if !self.may_replace(&target, &mut policy, false, io) {
                    declined = true;
                    continue;
                }
                let _ = self.host.remove_file(&target);
            }
            match self.host.rename(&file, &target) {
                Ok(()) if is_dir => moved_dirs += 1,
                Ok(()) => moved_files += 1,
                Err(error) => {
                    self.errln(io, error.message());
                    return 1;
                }
            }
        }
        if moved_dirs > 0 && moved_files == 0 {
            self.out(io, &format!("{moved_dirs:>9} dir(s) moved.\r\n"));
        } else {
            self.out(io, &format!("{moved_files:>9} file(s) moved.\r\n"));
        }
        if declined && moved_files + moved_dirs == 0 {
            1
        } else {
            0
        }
    }

    /// `md dir...`, making the directories on the way too.
    pub(super) fn md(&mut self, args: &str, io: Io) -> i32 {
        let mut quoted = false;
        let slash = args.chars().any(|c| {
            quoted ^= c == '"';
            c == '/' && !quoted
        });
        let args = Args::parse(args);
        // md takes no switches, glued to a name too (`md x7/c`; `md
        // "a6/b6"` makes a6\b6): `md.exe /c echo x` (what
        // `C:/Windows/system32/cmd.exe /c echo x` runs) says so and makes
        // nothing (pipe1621.cmd round 5, cmd-switches, #1661).
        if args.words.is_empty() || !args.switches.is_empty() || slash {
            self.errln(io, "The syntax of the command is incorrect.");
            return 1;
        }
        let mut code = 0;
        for word in &args.words {
            let full = self.full_path(word);
            if self.host.metadata(&full).is_ok() {
                self.errln(io, &format!("A subdirectory or file {} already exists.", path::unquote(word)));
                code = 1;
                continue;
            }
            let mut missing = Vec::new();
            let mut at = full.clone();
            while !is_root(&at) && self.host.metadata(&at).is_err() {
                missing.push(at.clone());
                let up = path::parent(&at);
                if up == at {
                    break;
                }
                at = up;
            }
            for dir in missing.into_iter().rev() {
                if let Err(error) = self.host.create_dir(&dir) {
                    self.errln(io, error.message());
                    code = 1;
                    break;
                }
            }
        }
        code
    }

    /// `rd [/s] [/q] dir...`.
    pub(super) fn rd(&mut self, args: &str, io: Io) -> i32 {
        let args = Args::parse(args);
        if args.words.is_empty() {
            self.errln(io, "The syntax of the command is incorrect.");
            return 1;
        }
        let (tree, quiet) = (args.has("s"), args.has("q"));
        let mut code = 0;
        for word in &args.words {
            let full = self.full_path(word);
            match self.host.metadata(&full) {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => {
                    self.errln(io, "The directory name is invalid.");
                    code = 1;
                    continue;
                }
                Err(_) => {
                    self.errln(io, "The system cannot find the file specified.");
                    code = 1;
                    continue;
                }
            }
            let cwd = self.cwd().to_ascii_lowercase();
            let lower = full.to_ascii_lowercase();
            if cwd == lower || cwd.starts_with(&format!("{lower}\\")) {
                self.errln(io, Error::SharingViolation.message());
                code = 32;
                continue;
            }
            let result = if tree {
                if !quiet && !self.confirm(&format!("{}, Are you sure", path::unquote(word)), io) {
                    continue;
                }
                self.remove_tree(&full)
            } else {
                self.host.remove_dir(&full)
            };
            if let Err(error) = result {
                self.errln(io, error.message());
                code = 1;
            }
        }
        code
    }

    fn remove_tree(&mut self, dir: &str) -> Result<(), Error> {
        for entry in self.host.list_dir(dir)? {
            let child = path::join(dir, &entry.name);
            if entry.meta.is_dir() {
                self.remove_tree(&child)?;
            } else {
                self.host.remove_file(&child)?;
            }
        }
        self.host.remove_dir(dir)
    }
}

/// Sort entries by `dir /o` letters: `n` name, `e` extension, `s` size,
/// `d` date, `g` directories first; `-` reverses the next.
fn sort_entries(entries: &mut [DirEntry], order: &str) {
    let mut keys: Vec<(char, bool)> = Vec::new();
    let mut reverse = false;
    for c in order.chars() {
        if c == '-' {
            reverse = true;
        } else {
            keys.push((c, reverse));
            reverse = false;
        }
    }
    if keys.is_empty() {
        keys = vec![('g', false), ('n', false)];
    }
    entries.sort_by(|a, b| {
        for &(key, reverse) in &keys {
            let ordering = match key {
                'n' => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                'e' => split_ext(&a.name).1.to_lowercase().cmp(&split_ext(&b.name).1.to_lowercase()),
                's' => a.meta.size.cmp(&b.meta.size),
                'd' => a.meta.modified.cmp(&b.meta.modified),
                'g' => b.meta.is_dir().cmp(&a.meta.is_dir()),
                _ => core::cmp::Ordering::Equal,
            };
            let ordering = if reverse { ordering.reverse() } else { ordering };
            if ordering.is_ne() {
                return ordering;
            }
        }
        core::cmp::Ordering::Equal
    });
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn grouping_and_arguments() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(1234), "1,234");
        assert_eq!(grouped(1234567), "1,234,567");
        let args = Args::parse("/s/B \"a b\" /a:-h c");
        assert_eq!(args.words, vec!["\"a b\"", "c"]);
        assert!(args.has("s") && args.has("b"));
        assert_eq!(args.value('a').as_deref(), Some("-h"));
    }

    #[test]
    fn attribute_filters() {
        assert!(attributes_match(attr::DIRECTORY, "d"));
        assert!(!attributes_match(attr::ARCHIVE, "d"));
        assert!(attributes_match(attr::ARCHIVE, "-d"));
        assert!(attributes_match(attr::HIDDEN | attr::ARCHIVE, "h-d"));
        assert!(attributes_match(attr::HIDDEN, ""));
    }

    #[test]
    fn wildcard_renames() {
        assert_eq!(wildcard_name("a.txt", "*.bak"), "a.bak");
        assert_eq!(wildcard_name("report.txt", "new.*"), "new.txt");
        assert_eq!(wildcard_name("abc.txt", "x?c.*"), "xbc.txt");
        assert_eq!(wildcard_name("readme", "*.md"), "readme.md");
    }
}
