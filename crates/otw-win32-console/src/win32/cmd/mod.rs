//! A command interpreter compatible with cmd.exe: the command language
//! (`&`, `&&`, `||`, pipes, blocks, redirections, `%` and `!` expansion),
//! batch files (labels, `goto`, `call`, `shift`, `setlocal`), the built-in
//! commands, and simple versions of the text tools Windows ships as
//! programs (`find`, `findstr`, `sort`, `more`, `where`).
//!
//! It is plain Rust over a [`Host`]: the host does files, streams, pipes
//! and starting programs; the interpreter keeps the environment, the
//! current directories and its other state itself. Output lines end with
//! `\r\n`.
//!
//! ```text
//! let mut cmd = Cmd::new(&mut host);
//! let code = cmd.main("/c dir /b & echo done");
//! ```

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

mod arith;
mod batch;
mod child;
mod builtins;
mod control;
mod echoed;
mod env;
mod exec;
mod expand;
mod files;
mod find;
pub mod host;
mod mklink;
mod net;
mod parse;
pub mod path;
mod progs;
mod tools;

#[cfg(test)]
pub mod memhost;
#[cfg(test)]
mod tests;


pub use env::Env;
pub use host::{attr, DirEntry, Error, Handle, Host, Metadata, OpenInfo, OpenMode, Process, StartInfo, Stamp, Volume};

use batch::{Chain, Frame};
use parse::ParseError;
use path::{drive_of, normalize};

/// The extensions tried for a command without one, when PATHEXT is not
/// set.
pub const DEFAULT_PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// The three standard streams a command runs with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Io {
    pub stdin: Handle,
    pub stdout: Handle,
    pub stderr: Handle,
}

/// How running a command ended other than normally.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Flow {
    /// A batch file started without `call`: replaces the running batch
    /// file in its loop without growing the call stack (#3073).
    Chain(Chain),
    /// `goto label`: the batch file goes on after the label.
    Goto(String),
    /// `exit /b` or `goto :eof`: the batch file (or `call`ed label) ends.
    ExitBatch,
    /// `exit`: the interpreter ends with this code.
    Exit(i32),
    /// Ctrl+C, and yes to "Terminate batch job (Y/N)?": every batch file
    /// running ends (those that `call`ed it too), back to the prompt or
    /// `cmd /c`.
    Terminate,
}

/// A command's exit code, or how it left.
type Run = Result<i32, Flow>;

/// What `setlocal` saves and `endlocal` restores (also kept around the
/// two sides of a pipe, which run as interpreters of their own in cmd).
#[derive(Clone, Debug)]
struct Saved {
    env: Env,
    delayed: bool,
    extensions: bool,
    drive: char,
    dirs: BTreeMap<char, String>,
    exit_code: Option<String>,
    exit_code_ascii: Option<String>,
}

/// The command interpreter.
pub struct Cmd<'h> {
    host: &'h mut dyn Host,
    env: Env,
    /// The current drive (upper case) and each drive's current directory.
    drive: char,
    dirs: BTreeMap<char, String>,
    errorlevel: i32,
    echo: bool,
    /// `!var!` expansion (`setlocal enabledelayedexpansion`, `/v:on`).
    delayed: bool,
    extensions: bool,
    /// The batch files (and `call`ed labels) running, innermost last.
    frames: Vec<Frame>,
    locals: Vec<Saved>,
    /// `pushd`'s directories.
    pushd: Vec<String>,
    /// The drive each `pushd` mapped for a network path, to remove at its
    /// `popd`.
    pushd_drives: Vec<Option<char>>,
    /// The `for` variables bound now, innermost last.
    for_vars: Vec<(char, String)>,
    /// `call` is running a command: a batch file it starts returns to it.
    calling: bool,
    seed: u32,
    /// The interpreter's own standard streams.
    io: Io,
    /// The whole command line it was started with (%CMDCMDLINE%).
    command_line: String,
    /// The code of the last line run, `cmd /c`'s exit code: the last
    /// command's (0 after `echo`, whatever ERRORLEVEL is; 1 after one not
    /// found, ERRORLEVEL 9009; pipe1621.cmd round 6, not-found-exit,
    /// #1661).
    last_code: i32,
    /// `verify`'s state.
    verify: bool,
    /// `=ExitCode` and `=ExitCodeAscii`: the last program's exit code
    /// (exec.rs), inherited and handed on with the environment.
    exit_code: Option<String>,
    exit_code_ascii: Option<String>,
    /// Reading commands at the prompt: an open block asks for more lines.
    prompting: bool,
    /// Ctrl+C was pressed and is still to be acted on (a running batch
    /// file asks whether to end).
    ctrl_c: bool,
    /// `dir` found its pipe's reader gone: it stops, and so does the rest
    /// of the line (child.rs).
    pipe_gone: bool,
    /// `type` found its pipe's reader gone: it failed for `&&` and `||`,
    /// and ERRORLEVEL becomes 0 (child.rs).
    failed_level_zero: bool,
}

impl<'h> Cmd<'h> {
    /// An interpreter with the host's environment, current directory and
    /// standard streams.
    pub fn new(host: &'h mut dyn Host) -> Self {
        let pairs = host.environment();
        let cwd = normalize(&host.current_directory());
        let [stdin, stdout, stderr] = host.std_handles();
        let now = host.now();
        let mut dirs = BTreeMap::new();
        for (name, value) in &pairs {
            if let Some(letter) = name.strip_prefix('=').and_then(drive_of) {
                if name.len() == 3 {
                    dirs.insert(letter, normalize(value));
                }
            }
        }
        let drive = drive_of(&cwd).unwrap_or('C');
        dirs.insert(drive, cwd);
        let mut env = Env::from_pairs(&pairs);
        let hidden = |wanted: &str| pairs.iter().find(|(name, _)| name.eq_ignore_ascii_case(wanted)).map(|(_, value)| value.clone());
        let (exit_code, exit_code_ascii) = (hidden("=ExitCode"), hidden("=ExitCodeAscii"));
        if !env.contains("PATHEXT") {
            env.set("PATHEXT", DEFAULT_PATHEXT);
        }
        if !env.contains("PROMPT") {
            env.set("PROMPT", "$P$G");
        }
        let seed = (now.second as u32) << 16 | (now.minute as u32) << 8 | now.centisecond as u32;
        Cmd {
            host,
            env,
            drive,
            dirs,
            errorlevel: 0,
            echo: true,
            delayed: false,
            extensions: true,
            frames: Vec::new(),
            locals: Vec::new(),
            pushd: Vec::new(),
            pushd_drives: Vec::new(),
            for_vars: Vec::new(),
            calling: false,
            seed: seed ^ 0x2545_F491,
            io: Io { stdin, stdout, stderr },
            command_line: "cmd.exe".to_string(),
            last_code: 0,
            verify: false,
            exit_code,
            exit_code_ascii,
            prompting: false,
            ctrl_c: false,
            pipe_gone: false,
            failed_level_zero: false,
        }
    }

    /// A new interpreter for a `cmd` started from this one when no
    /// cmd.exe is on the PATH: a copy of the environment and directories,
    /// running with the given streams.
    fn child(&mut self, io: Io) -> Cmd<'_> {
        Cmd {
            env: self.env.clone(),
            drive: self.drive,
            dirs: self.dirs.clone(),
            errorlevel: 0,
            echo: true,
            delayed: false,
            extensions: true,
            frames: Vec::new(),
            locals: Vec::new(),
            pushd: Vec::new(),
            pushd_drives: Vec::new(),
            for_vars: Vec::new(),
            calling: false,
            seed: self.seed.wrapping_mul(747796405).wrapping_add(1),
            io,
            command_line: self.command_line.clone(),
            last_code: 0,
            verify: self.verify,
            exit_code: self.exit_code.clone(),
            exit_code_ascii: self.exit_code_ascii.clone(),
            prompting: false,
            ctrl_c: false,
            pipe_gone: false,
            failed_level_zero: false,
            host: &mut *self.host,
        }
    }

    /// Run as cmd.exe started with `args` (its command line after the
    /// program name): `/c line`, `/k line`, `/q`, `/v:on`, `/e:off`, `/d`,
    /// `/s`; without `/c` or `/k`, the banner and the prompt. Returns the
    /// exit code.
    pub fn main(&mut self, args: &str) -> u32 {
        let command_line = if args.is_empty() { "cmd.exe".to_string() } else { format!("cmd.exe {args}") };
        self.main_as(&command_line)
    }

    /// [`Cmd::main`] of a cmd.exe started with the whole `command_line`:
    /// %CMDCMDLINE% is that line exactly as given, as on Windows
    /// (`"C:\Windows\system32\cmd.exe" /d /c "x.cmd"`, `cmd  /c echo` from a
    /// batch file's `cmd /c echo`; pipe1621.cmd round 3, run 51320997194,
    /// #1631).
    ///
    /// The switches are looked for in the whole line, the program's own
    /// word too, as cmd.exe does (round 5, cmd-switches, run 51343220558,
    /// #1661): each `/` and the letter after it, other text skipped (`x/c
    /// echo hi`, `cmd foo /c`, `"/c"`); `/c` or `/k` ends the search, its
    /// command right after the letter (`/cecho hi`, `/c/d` runs `/d`); so
    /// `C:/Windows/system32/cmd.exe /c x` takes `/s` from `/system32` and
    /// runs `md.exe /c x`. `/v` is on unless `:off` follows, `/e:off` and
    /// `/y` turn the extensions off (`/eoff`, `/x:off` do not). Without
    /// `/c` or `/k` (`cmd echo hi`) it is the prompt.
    pub fn main_as(&mut self, command_line: &str) -> u32 {
        self.command_line = command_line.to_string();
        let mut strip_quotes = false;
        let mut rest = command_line;
        while let Some(slash) = rest.find('/') {
            rest = &rest[slash + 1..];
            let Some(letter) = rest.chars().next() else { break };
            let after = &rest[letter.len_utf8()..];
            let off = after.get(..4).is_some_and(|text| text.eq_ignore_ascii_case(":off"));
            match letter.to_ascii_lowercase() {
                'c' => return self.run_and_exit(after, strip_quotes),
                'k' => {
                    let line = self.strip_command_quotes(after, strip_quotes);
                    if let Some(code) = self.execute(&line) {
                        return code;
                    }
                    return self.interactive();
                }
                'q' => self.echo = false,
                's' => strip_quotes = true,
                'v' => self.delayed = !off,
                'e' => self.extensions = !off,
                'x' => self.extensions = true,
                'y' => self.extensions = false,
                '?' => {
                    self.out(self.io, "Starts a new instance of the command interpreter.\r\n\r\nCMD [/C | /K] [/Q] [/D] [/V:ON | /V:OFF] [/E:ON | /E:OFF] [/S] [string]\r\n");
                    return 0;
                }
                _ => {}
            }
        }
        self.banner();
        self.interactive()
    }

    fn run_and_exit(&mut self, line: &str, strip_quotes: bool) -> u32 {
        let line = self.strip_command_quotes(line, strip_quotes);
        match self.execute(&line) {
            Some(code) => code,
            None => self.last_code as u32,
        }
    }

    /// cmd's rule for the quotes of `/c` and `/k`: kept when there are
    /// exactly two around the name of a program with a space in it and
    /// nothing special between them; otherwise the first and the last
    /// quote go.
    fn strip_command_quotes(&mut self, line: &str, strip: bool) -> String {
        let line = line.trim_start();
        if !line.starts_with('"') {
            return line.to_string();
        }
        if !strip && line.matches('"').count() == 2 {
            let end = line[1..].find('"').map(|i| i + 1).unwrap_or(line.len());
            let inner = &line[1..end];
            if !inner.contains(['&', '<', '>', '(', ')', '@', '^', '|'])
                && inner.contains(char::is_whitespace)
                && self.find_program(inner).is_some()
            {
                return line.to_string();
            }
        }
        let last = line.rfind('"').unwrap_or(0);
        if last == 0 {
            line[1..].to_string()
        } else {
            format!("{}{}", &line[1..last], &line[last + 1..])
        }
    }

    /// The text shown when the interpreter starts at its prompt.
    pub fn banner(&mut self) {
        let version = self.host.version();
        let text = format!("{version}\r\nOTW Command Prompt. Type HELP for a list of commands.\r\n");
        self.out(self.io, &text);
    }

    /// Read commands from the standard input and run them, showing the
    /// prompt while echo is on, until `exit` or the end of the input.
    /// Returns the exit code.
    pub fn interactive(&mut self) -> u32 {
        self.prompting = true;
        let mut blank = true;
        loop {
            if self.host.stopping() {
                return self.errorlevel as u32;
            }
            if self.echo {
                let prompt = self.prompt_text();
                let text = format!("{}{prompt}", if blank { "\r\n" } else { "" });
                self.out(self.io, &text);
            }
            let line = match self.host.read_line(self.io.stdin) {
                Ok(Some(line)) => line,
                _ => return self.errorlevel as u32,
            };
            // A Ctrl+C from before the line is done with.
            self.ctrl_c = false;
            if self.echo && !self.host.is_console(self.io.stdin) {
                self.out(self.io, &format!("{line}\r\n"));
            }
            blank = !line.trim().is_empty();
            if let Some(code) = self.execute(&line) {
                return code;
            }
        }
    }

    /// Run one line as typed at the prompt (more lines are read while a
    /// block is open). Returns the exit code when it was `exit`.
    pub fn execute(&mut self, line: &str) -> Option<u32> {
        let mut text = self.expand_percent(line);
        let node = loop {
            match parse::parse(&text) {
                Err(ParseError::Incomplete) if self.prompting => {
                    self.out(self.io, "More? ");
                    match self.host.read_line(self.io.stdin) {
                        Ok(Some(more)) => {
                            text.push('\n');
                            text.push_str(&self.expand_percent(&more));
                        }
                        _ => break Err(ParseError::Syntax),
                    }
                }
                other => break other,
            }
        };
        let node = match node {
            Ok(node) => node,
            Err(error) => {
                self.errln(self.io, &error.message());
                self.errorlevel = 255;
                self.last_code = 255;
                return None;
            }
        };
        match self.run_node(&node, self.io) {
            Err(Flow::Exit(code)) => Some(code as u32),
            Ok(code) => {
                self.last_code = code;
                None
            }
            _ => {
                self.last_code = self.errorlevel;
                None
            }
        }
    }

    /// Run a batch file with arguments (the text after its name), as
    /// `call` would. Returns its exit code.
    pub fn run_batch(&mut self, path: &str, args: &str) -> u32 {
        let full = self.full_path(path);
        match self.run_batch_file(&full, path, args, self.io, true) {
            Err(Flow::Exit(code)) => code as u32,
            _ => self.errorlevel as u32,
        }
    }

    /// The ERRORLEVEL now.
    pub fn errorlevel(&self) -> i32 {
        self.errorlevel
    }

    /// The current directory.
    pub fn current_directory(&self) -> String {
        self.cwd()
    }

    /// A variable of the environment.
    pub fn var(&self, name: &str) -> Option<&str> {
        self.env.get(name)
    }

    /// The environment.
    pub fn env(&self) -> &Env {
        &self.env
    }

    pub fn echo_on(&self) -> bool {
        self.echo
    }

    pub fn set_echo(&mut self, on: bool) {
        self.echo = on;
    }

    pub fn set_delayed_expansion(&mut self, on: bool) {
        self.delayed = on;
    }

    /// The prompt as it shows now (`$P$G` -> `C:\>`).
    pub fn prompt_text(&mut self) -> String {
        let spec = self.env.get("PROMPT").unwrap_or("$P$G").to_string();
        let mut out = String::new();
        let mut chars = spec.chars();
        while let Some(c) = chars.next() {
            if c != '$' {
                out.push(c);
                continue;
            }
            match chars.next().map(|c| c.to_ascii_uppercase()) {
                Some('P') => out.push_str(&self.cwd()),
                Some('G') => out.push('>'),
                Some('L') => out.push('<'),
                Some('B') => out.push('|'),
                Some('Q') => out.push('='),
                Some('$') => out.push('$'),
                Some('A') => out.push('&'),
                Some('C') => out.push('('),
                Some('F') => out.push(')'),
                Some('S') => out.push(' '),
                Some('E') => out.push('\x1b'),
                Some('H') => out.push('\x08'),
                Some('_') => out.push_str("\r\n"),
                Some('N') => out.push(self.drive),
                Some('T') => out.push_str(&self.time_text()),
                Some('D') => out.push_str(&self.date_text()),
                Some('V') => out.push_str(&self.host.version()),
                Some('+') => out.push_str(&"+".repeat(self.pushd.len())),
                Some('M') => {}
                _ => {}
            }
        }
        out
    }

    // Output.

    fn out(&mut self, io: Io, text: &str) {
        let bytes = self.host.encode(text);
        if let Err(error) = self.host.write(io.stdout, &bytes) {
            self.output_failed(io, &error);
        }
    }

    fn outln(&mut self, io: Io, text: &str) {
        self.out(io, &format!("{text}\r\n"));
    }

    fn errln(&mut self, io: Io, text: &str) {
        let bytes = self.host.encode(&format!("{text}\r\n"));
        let _ = self.host.write(io.stderr, &bytes);
    }

    // Directories.

    /// The current directory of the current drive.
    fn cwd(&self) -> String {
        self.drive_dir(self.drive)
    }

    /// A drive's current directory (its root when it has none yet).
    fn drive_dir(&self, drive: char) -> String {
        self.dirs.get(&drive).cloned().unwrap_or_else(|| format!("{drive}:\\"))
    }

    /// A path made full: relative to the current directory (or its
    /// drive's), quotes removed, normalised.
    fn full_path(&self, path: &str) -> String {
        let path = path::unquote(path).replace('/', "\\");
        if path.starts_with("\\\\") {
            return normalize(&path);
        }
        if let Some(drive) = drive_of(&path) {
            let rest = &path[2..];
            if rest.starts_with('\\') {
                return normalize(&path);
            }
            return normalize(&path::join(&self.drive_dir(drive), rest));
        }
        if path.starts_with('\\') {
            return normalize(&format!("{}:{path}", self.drive));
        }
        normalize(&path::join(&self.cwd(), &path))
    }

    fn save(&self) -> Saved {
        Saved {
            env: self.env.clone(),
            delayed: self.delayed,
            extensions: self.extensions,
            drive: self.drive,
            dirs: self.dirs.clone(),
            exit_code: self.exit_code.clone(),
            exit_code_ascii: self.exit_code_ascii.clone(),
        }
    }

    fn restore(&mut self, saved: Saved) {
        let moved = saved.drive != self.drive || saved.dirs.get(&saved.drive) != self.dirs.get(&self.drive);
        self.env = saved.env;
        self.delayed = saved.delayed;
        self.extensions = saved.extensions;
        self.drive = saved.drive;
        self.dirs = saved.dirs;
        self.exit_code = saved.exit_code;
        self.exit_code_ascii = saved.exit_code_ascii;
        if moved {
            let cwd = self.cwd();
            self.host.current_directory_changed(&cwd);
        }
    }

    /// The environment block for a started program: the drives' current
    /// directories as `=C:` entries, then the variables.
    fn environment_block(&self) -> Vec<(String, String)> {
        let mut block: Vec<(String, String)> =
            self.dirs.iter().map(|(drive, dir)| (format!("={drive}:"), dir.clone())).collect();
        for (name, value) in [("=ExitCode", &self.exit_code), ("=ExitCodeAscii", &self.exit_code_ascii)] {
            if let Some(value) = value {
                block.push((name.to_string(), value.clone()));
            }
        }
        block.extend(self.env.iter().map(|(name, value)| (name.to_string(), value.to_string())));
        block
    }
}
