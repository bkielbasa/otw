//! Running parsed commands: sequences and conditions, blocks,
//! redirections, pipes, and a single command, which is a built-in, a
//! batch file or a program found on the PATH.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::parse::{is_delimiter, Node, Redirect, Simple, Target};
use super::path::{self, device, drive_of, split_ext};
use super::{Cmd, Flow, Io, Process, Run, StartInfo};
use crate::win32::cmd::host::OpenMode;

/// How a command started on one side of a pipe is going.
pub(super) enum Outcome {
    Done(i32),
    /// A program still running, to be waited for.
    Running(Process),
}

/// Split a command's text into its first word (quotes kept) and the rest
/// (with the delimiter that ended the word).
pub(super) fn split_command(text: &str) -> (&str, &str) {
    let mut quoted = false;
    for (i, c) in text.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if !quoted && (is_delimiter(c) || c == '\n') {
            return (&text[..i], &text[i..]);
        }
    }
    (text, "")
}

/// A command's word as cmd takes it: up to a delimiter or the first `/`
/// outside quotes, and the rest from there (`cmd/c x`: `cmd` and `/c x`;
/// `"cmd.exe"/c`, `x\p.exe/c`, `dir/b`, `echo/`). A word starting with a
/// drive (`C:\Windows\system32\cmd.exe/c`) is not cut at its `/`
/// (pipe1621.cmd round 4, run 51330989943, #1656).
pub(super) fn split_program(text: &str) -> (&str, &str) {
    let (word, _) = split_command(text);
    if drive_of(word).is_some() {
        return split_command(text);
    }
    let mut quoted = false;
    for (i, c) in word.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if c == '/' && !quoted && i > 0 {
            return (&text[..i], &text[i..]);
        }
    }
    split_command(text)
}

/// Split argument text into words at delimiters, quoted parts kept with
/// their quotes.
pub(super) fn split_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for c in text.chars() {
        if c == '"' {
            quoted = !quoted;
            word.push(c);
        } else if !quoted && is_delimiter(c) {
            if !word.is_empty() {
                words.push(core::mem::take(&mut word));
            }
        } else {
            word.push(c);
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

impl Cmd<'_> {
    pub(super) fn run_node(&mut self, node: &Node, io: Io) -> Run {
        match node {
            Node::Nothing => Ok(0),
            Node::Quiet(inner) => self.run_node(inner, io),
            Node::Simple(simple) => match self.simple(simple, io, true)? {
                Outcome::Done(code) => Ok(code),
                Outcome::Running(process) => Ok(self.host.wait(process) as i32),
            },
            Node::Block(body, redirects) => self.with_redirects(redirects, io, |me, io| me.run_node(body, io)),
            Node::If(node) => self.run_if(node, io),
            Node::For(node) => self.run_for(node, io),
            Node::Seq(first, second) | Node::Lines(first, second) => {
                self.run_node(first, io)?;
                self.run_node(second, io)
            }
            Node::And(first, second) => match self.run_node(first, io)? {
                0 => self.run_node(second, io),
                code => Ok(code),
            },
            Node::Or(first, second) => match self.run_node(first, io)? {
                0 => Ok(0),
                _ => self.run_node(second, io),
            },
            Node::Pipe(left, right) => self.run_pipe(left, right, io),
        }
    }

    /// `left | right`: the left side starts first, writing into a pipe;
    /// the right side reads it to its end; then the left side is waited
    /// for. A side that is not a program runs in a cmd of its own, as on
    /// Windows, so both run at once (child.rs, #1621); nothing either
    /// side changes stays, and ERRORLEVEL is the right side's.
    fn run_pipe(&mut self, left: &Node, right: &Node, io: Io) -> Run {
        let (reader, writer) = match self.host.pipe() {
            Ok(ends) => ends,
            Err(error) => {
                self.errln(io, error.message());
                return Ok(1);
            }
        };
        let saved = self.save();
        let started = self.pipe_side(left, Io { stdout: writer, ..io }, false);
        self.restore(saved.clone());
        self.host.close(writer);
        let code = match self.pipe_side(right, Io { stdin: reader, ..io }, true) {
            Outcome::Done(code) => code,
            Outcome::Running(process) => self.host.wait(process) as i32,
        };
        self.restore(saved);
        self.host.close(reader);
        if let Outcome::Running(process) = started {
            self.host.wait(process);
        }
        self.errorlevel = code;
        Ok(code)
    }

    /// `node` with its output into `writer`, read to its end from
    /// `reader` while a program it starts runs (its writes wait for room
    /// in the pipe as on Windows, #1581: read only after it ended, one
    /// that wrote more than the pipe holds never would), then waited for.
    pub(super) fn run_reading(&mut self, node: &Node, io: Io, (reader, writer): (super::Handle, super::Handle)) -> Vec<u8> {
        let started = self.run_side(node, Io { stdout: writer, ..io }, false);
        self.host.close(writer);
        let bytes = self.read_all(reader);
        if let Outcome::Running(process) = started {
            self.errorlevel = self.host.wait(process) as i32;
        }
        bytes
    }

    pub(super) fn run_side(&mut self, mut node: &Node, io: Io, wait: bool) -> Outcome {
        while let Node::Quiet(inner) = node {
            node = inner;
        }
        let result = match node {
            Node::Simple(simple) => self.simple(simple, io, wait),
            other => self.run_node(other, io).map(Outcome::Done),
        };
        match result {
            Ok(outcome) => outcome,
            Err(Flow::Chain(chain)) => {
                let result = self.run_frame(chain.frame, chain.io);
                for handle in chain.opened {
                    self.host.close(handle);
                }
                match result {
                    Ok(code) | Err(Flow::Exit(code)) => Outcome::Done(code),
                    Err(_) => Outcome::Done(self.errorlevel),
                }
            }
            Err(Flow::Exit(code)) => Outcome::Done(code),
            Err(_) => Outcome::Done(self.errorlevel),
        }
    }

    /// Run `f` with the streams redirected, closing what was opened.
    pub(super) fn with_redirects(
        &mut self,
        redirects: &[Redirect],
        io: Io,
        f: impl FnOnce(&mut Self, Io) -> Run,
    ) -> Run {
        if redirects.is_empty() {
            return f(self, io);
        }
        let mut opened = Vec::new();
        let redirected = self.open_redirects(redirects, io, &mut opened);
        let mut result = match redirected {
            Ok(redirected) => f(self, redirected),
            Err(message) => {
                self.errln(io, &message);
                self.errorlevel = 1;
                Ok(1)
            }
        };
        if let Err(Flow::Chain(chain)) = &mut result {
            chain.opened.extend(opened);
            return result;
        }
        for handle in opened {
            self.host.close(handle);
        }
        result
    }

    fn open_redirects(
        &mut self,
        redirects: &[Redirect],
        io: Io,
        opened: &mut Vec<super::Handle>,
    ) -> Result<Io, String> {
        let mut handles = [io.stdin, io.stdout, io.stderr];
        for redirect in redirects {
            let fd = redirect.fd as usize;
            if fd > 2 {
                continue;
            }
            let (name, mode) = match &redirect.target {
                Target::Dup(other) => {
                    if (*other as usize) < 3 {
                        handles[fd] = handles[*other as usize];
                    }
                    continue;
                }
                Target::Read(name) => (name, OpenMode::Read),
                Target::Write(name) => (name, OpenMode::Write),
                Target::Append(name) => (name, OpenMode::Append),
            };
            let name = path::unquote(&self.late(name));
            let handle = match device(&name) {
                Some("NUL") => {
                    let handle = self.host.open_null();
                    opened.push(handle);
                    handle
                }
                Some(_) if mode == OpenMode::Read => self.io.stdin,
                Some(_) => self.io.stdout,
                None => {
                    let full = self.full_path(&name);
                    if mode != OpenMode::Read && self.host.metadata(&full).map(|m| m.is_dir()).unwrap_or(false) {
                        return Err("Access is denied.".to_string());
                    }
                    let handle = self.host.open(&full, mode).map_err(|error| error.message().to_string())?;
                    opened.push(handle);
                    handle
                }
            };
            handles[fd] = handle;
        }
        Ok(Io { stdin: handles[0], stdout: handles[1], stderr: handles[2] })
    }

    /// One command: expanded now (`for` variables, `!var!`), redirected,
    /// and run; a program is waited for unless `wait` is false.
    pub(super) fn simple(&mut self, simple: &Simple, io: Io, wait: bool) -> Result<Outcome, Flow> {
        let text = self.late(&simple.text);
        let text = text.trim_start_matches(is_delimiter).to_string();
        let mut outcome = None;
        let code = self.with_redirects(&simple.redirects, io, |me, io| {
            if text.trim().is_empty() {
                return Ok(0);
            }
            match me.dispatch(&text, io, wait)? {
                Outcome::Done(code) => Ok(code),
                Outcome::Running(process) => {
                    outcome = Some(process);
                    Ok(0)
                }
            }
        })?;
        Ok(match outcome {
            Some(process) => Outcome::Running(process),
            None => Outcome::Done(code),
        })
    }

    fn dispatch(&mut self, text: &str, io: Io, wait: bool) -> Result<Outcome, Flow> {
        let (word, rest) = split_program(text);
        if word.len() == 2 && drive_of(word).is_some() && rest.trim().is_empty() {
            let code = self.switch_drive(word, io);
            return Ok(Outcome::Done(code));
        }
        if !word.starts_with('"') {
            if let Some((name, args)) = builtin_split(word, rest) {
                let code = self.builtin(name, &args, io)?;
                // `call` leaves ERRORLEVEL as what it ran set it.
                if name != "call" {
                    self.finish(name, code);
                }
                return Ok(Outcome::Done(code));
            }
        }
        self.external(word, rest, io, wait)
    }

    /// Record a built-in's result: a failure always sets ERRORLEVEL, a
    /// success only for the commands that clear it.
    pub(super) fn finish(&mut self, name: &str, code: i32) {
        const KEEP: &[&str] = &[
            "echo", "rem", "title", "cls", "pause", "goto", "shift", "setlocal", "endlocal", "prompt", "path", "set",
            "pushd", "popd", "cd", "chdir", "call", "exit", "start", "ver", "vol", "date", "time", "break", "verify",
        ];
        if core::mem::take(&mut self.failed_level_zero) {
            self.errorlevel = 0;
        } else if code != 0 || !KEEP.contains(&name) {
            self.errorlevel = code;
        }
    }

    /// `D:`: make another drive current.
    fn switch_drive(&mut self, word: &str, io: Io) -> i32 {
        let drive = drive_of(word).unwrap_or('C');
        let dir = self.drive_dir(drive);
        let exists = |me: &mut Self, dir: &str| me.host.metadata(dir).map(|m| m.is_dir()).unwrap_or(false);
        if !exists(self, &dir) {
            let root = format!("{drive}:\\");
            if !exists(self, &root) {
                self.errln(io, "The system cannot find the drive specified.");
                return 1;
            }
            self.dirs.insert(drive, root);
        }
        self.drive = drive;
        let cwd = self.cwd();
        self.host.current_directory_changed(&cwd);
        0
    }

    /// A command that is not built in: a batch file, a program, or one of
    /// the tools OTW provides when no program of that name is found.
    fn external(&mut self, word: &str, rest: &str, io: Io, wait: bool) -> Result<Outcome, Flow> {
        let name = path::unquote(word);
        let called = core::mem::replace(&mut self.calling, false);
        if let Some(program) = self.find_program(&name) {
            if is_batch(&program) {
                // `call b.cmd/x y` (the name cut at its `/`) runs b.cmd and
                // returns, but the batch file (or `call :label`) that called
                // it ends after this line, as one started without `call`
                // (its setlocal undone, the caller's caller going on); the
                // rest of the line and a `for`'s other rounds still run
                // (pipe1621.cmd round 5, call-slash, run 51343220558).
                // Two such calls in a line (a `for`'s two rounds) end two
                // files: the caller and the one that called it.
                let cut = called && rest.starts_with('/') && !self.frames.is_empty();
                let called = called || self.frames.is_empty();
                let code = self.run_batch_file(&program, word, rest, io, called)?;
                if cut {
                    if let Some(frame) = self.frames.last_mut() {
                        frame.ends += 1;
                    }
                }
                return Ok(Outcome::Done(code));
            }
            // The word, one blank, then the rest as typed: `cmd /c x`
            // starts `cmd  /c x`, `cmd/c x` starts `cmd /c x` (pipe1621.cmd
            // round 3, run 51320997194, #1631; round 4, #1656).
            let command_line = if rest.is_empty() { word.to_string() } else { format!("{word} {rest}") };
            return Ok(self.start_program(&program, &command_line, io, wait));
        }
        if let Some(tool) = tool_name(&name) {
            let code = self.tool(tool, rest, io)?;
            if tool != "cmd" {
                self.program_ended(code as u32);
            }
            self.finish(tool, code);
            return Ok(Outcome::Done(code));
        }
        if name.contains(['\\', '/']) {
            let full = self.full_path(&name);
            let parent = path::parent(&full);
            let parent_is = self.host.metadata(&parent).map(|m| m.is_dir()).ok();
            if parent_is != Some(true) {
                // A file where a folder should be (`%ComSpec%/c`, the
                // whole word a path: `cmd.exe\c`): "The directory name is
                // invalid." (pipe1621.cmd round 4, #1656).
                let file_ancestor = parent_is == Some(false) || {
                    let mut dir = path::parent(&parent);
                    let mut found = false;
                    while dir.len() > 3 {
                        match self.host.metadata(&dir).map(|m| m.is_dir()) {
                            Ok(true) => break,
                            Ok(false) => {
                                found = true;
                                break;
                            }
                            Err(_) => dir = path::parent(&dir),
                        }
                    }
                    found
                };
                if file_ancestor {
                    self.errln(io, "The directory name is invalid.");
                    self.errorlevel = 267;
                    return Ok(Outcome::Done(1));
                }
                self.errln(io, "The system cannot find the path specified.");
                self.errorlevel = 3;
                return Ok(Outcome::Done(1));
            }
        }
        let message = format!(
            "'{name}' is not recognized as an internal or external command,\r\noperable program or batch file."
        );
        self.errln(io, &message);
        // ERRORLEVEL 9009, the command's code 1: `cmd /c nofound` exits
        // with 1 (pipe1621.cmd round 6, not-found-exit, #1661).
        self.errorlevel = 9009;
        Ok(Outcome::Done(1))
    }

    pub(super) fn start_program(&mut self, program: &str, command_line: &str, io: Io, wait: bool) -> Outcome {
        let environment = self.environment_block();
        let directory = self.cwd();
        let info = StartInfo {
            program,
            command_line,
            directory: &directory,
            environment: &environment,
            stdin: io.stdin,
            stdout: io.stdout,
            stderr: io.stderr,
            new_console: false,
            title: None,
        };
        match self.host.start(&info) {
            Ok(process) if wait => {
                let code = self.host.wait(process);
                self.program_ended(code);
                self.errorlevel = code as i32;
                Outcome::Done(code as i32)
            }
            Ok(process) => Outcome::Running(process),
            // As Windows' cmd: CreateProcess's error, its text and its
            // code (740 for a program that needs elevation); 9009 is for a
            // command that is not found at all.
            Err(error) => {
                self.errln(io, error.message());
                let code = error.code() as i32;
                self.errorlevel = code;
                Outcome::Done(code)
            }
        }
    }

    /// A program cmd waited for ended: `%=ExitCode%` is its exit code in
    /// eight upper-case hex digits, `%=ExitCodeAscii%` its character for
    /// 32 to 126 and nothing otherwise; built-ins, `exit /b`, a command
    /// not found, `for /f`'s command and a pipeline leave them (`x | findstr
    /// .` keeps the code before it), `endlocal` restores them; one of the
    /// tools OTW stands in for a program with sets them as the program
    /// would (pipe1621.cmd round 5, exit-code, run 51343220558, #1659).
    pub(super) fn program_ended(&mut self, code: u32) {
        self.exit_code = Some(format!("{code:08X}"));
        self.exit_code_ascii = (0x20..=0x7e).contains(&code).then(|| char::from(code as u8).to_string());
    }

    /// The extensions to try for a command, lower case (PATHEXT).
    pub(super) fn path_extensions(&self) -> Vec<String> {
        let pathext = self.env.get("PATHEXT").unwrap_or(super::DEFAULT_PATHEXT);
        pathext.split(';').map(|ext| ext.trim().to_ascii_lowercase()).filter(|ext| !ext.is_empty()).collect()
    }

    /// The directories of the PATH, full.
    pub(super) fn path_dirs(&self, var: &str) -> Vec<String> {
        let value = self.env.get(var).unwrap_or("").to_string();
        value
            .split(';')
            .map(|dir| path::unquote(dir).trim().to_string())
            .filter(|dir| !dir.is_empty())
            .map(|dir| self.full_path(&dir))
            .collect()
    }

    /// Where a command's program is: the name as given (with each PATHEXT
    /// extension) in the current directory, then in each PATH directory;
    /// a name with a path is only looked for there.
    pub(super) fn find_program(&mut self, name: &str) -> Option<String> {
        if name.is_empty() || path::has_wildcards(name) {
            return None;
        }
        let dirs = if name.contains(['\\', '/', ':']) {
            vec![None]
        } else {
            let mut dirs = vec![Some(self.cwd())];
            dirs.extend(self.path_dirs("PATH").into_iter().map(Some));
            dirs
        };
        let extensions = self.path_extensions();
        let has_extension = !split_ext(path::file_name(name)).1.is_empty();
        for dir in dirs {
            let base = match dir {
                Some(dir) => path::join(&dir, name),
                None => self.full_path(name),
            };
            if has_extension && self.is_file(&base) {
                return Some(base);
            }
            for ext in &extensions {
                let candidate = format!("{base}{ext}");
                if self.is_file(&candidate) {
                    return Some(candidate);
                }
            }
        }
        None
    }

    pub(super) fn is_file(&mut self, path: &str) -> bool {
        self.host.metadata(path).map(|m| !m.is_dir()).unwrap_or(false)
    }

    pub(super) fn is_dir(&mut self, path: &str) -> bool {
        self.host.metadata(path).map(|m| m.is_dir()).unwrap_or(false)
    }

    /// `cmd` when there is no cmd.exe to start: a new interpreter in this
    /// one, with a copy of the environment.
    pub(super) fn nested_cmd(&mut self, args: &str, io: Io) -> i32 {
        let mut child = self.child(io);
        child.main(args) as i32
    }
}

pub(super) fn is_batch(program: &str) -> bool {
    let ext = split_ext(path::file_name(program)).1;
    ext.eq_ignore_ascii_case(".bat") || ext.eq_ignore_ascii_case(".cmd")
}

/// The built-in commands.
pub(super) const BUILTINS: &[&str] = &[
    "break", "call", "cd", "chdir", "cls", "copy", "date", "del", "dir", "echo", "endlocal", "erase", "exit",
    "goto", "md", "mkdir", "mklink", "move", "path", "pause", "popd", "prompt", "pushd", "rd", "rem", "ren", "rename",
    "rmdir", "set", "setlocal", "shift", "start", "time", "title", "type", "ver", "verify", "vol",
];

/// The tools real Windows has as programs, used when no program of the
/// name is found.
pub(super) const TOOLS: &[&str] =
    &["attrib", "choice", "cmd", "find", "findstr", "help", "hostname", "more", "net", "sort", "timeout", "where", "whoami", "xcopy"];

/// Whether the first word names a built-in: its name and its argument
/// text. A built-in's name may run straight into its arguments with one
/// of `./\:(+[]` (`echo.`, `cd..`, `dir/b`).
pub(super) fn builtin_split(word: &str, rest: &str) -> Option<(&'static str, String)> {
    let lower = word.to_ascii_lowercase();
    if let Some(name) = BUILTINS.iter().find(|name| **name == lower) {
        return Some((name, rest.to_string()));
    }
    BUILTINS
        .iter()
        .filter(|name| lower.starts_with(**name))
        .filter(|name| lower[name.len()..].starts_with(['.', '/', '\\', ':', '(', '+', '[', ']']))
        .max_by_key(|name| name.len())
        .map(|name| (*name, format!("{}{rest}", &word[name.len()..])))
}

fn tool_name(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    let lower = lower.strip_suffix(".exe").unwrap_or(&lower);
    TOOLS.iter().find(|tool| **tool == lower).copied()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn commands_split_at_their_first_delimiter() {
        assert_eq!(split_command("echo hi there"), ("echo", " hi there"));
        assert_eq!(split_command("\"C:\\My App\\x.exe\" -a"), ("\"C:\\My App\\x.exe\"", " -a"));
        assert_eq!(split_command("dir"), ("dir", ""));
        assert_eq!(split_words(" a,b;c=d  \"e f\" "), vec!["a", "b", "c", "d", "\"e f\""]);
    }

    #[test]
    fn builtins_run_into_their_arguments() {
        assert_eq!(builtin_split("echo.", ""), Some(("echo", ".".to_string())));
        assert_eq!(builtin_split("cd..", ""), Some(("cd", "..".to_string())));
        assert_eq!(builtin_split("DIR/b", " x"), Some(("dir", "/b x".to_string())));
        assert_eq!(builtin_split("ECHO", " x"), Some(("echo", " x".to_string())));
        assert_eq!(builtin_split("echoes", ""), None);
        assert_eq!(builtin_split("notepad", ""), None);
        assert_eq!(tool_name("FIND.EXE"), Some("find"));
    }
}
