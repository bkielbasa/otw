//! The built-in commands that are not about files: `echo`, `set`, `cd`,
//! `pushd`/`popd`, `exit`, `start`, `title`, `ver`, `pause` and the like,
//! and the dispatch of every built-in.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::arith;
use super::exec::{split_command, split_words};
use super::parse::is_delimiter;
use super::path::{self, drive_of, normalize};
use super::{Cmd, Error, Flow, Io, OpenInfo, Run, StartInfo};

/// A switch at the start of argument text (`/d rest`), case-insensitive:
/// the text after it.
pub(super) fn strip_switch<'a>(text: &'a str, switch: &str) -> Option<&'a str> {
    let text = text.trim_start();
    let head = text.get(..switch.len())?;
    if !head.eq_ignore_ascii_case(switch) {
        return None;
    }
    let rest = &text[switch.len()..];
    (rest.is_empty() || rest.starts_with([' ', '\t', '"']) || rest.starts_with(is_delimiter)).then_some(rest)
}

impl Cmd<'_> {
    /// Run a built-in command.
    pub(super) fn builtin(&mut self, name: &str, args: &str, io: Io) -> Run {
        Ok(match name {
            "echo" => self.echo(args, io),
            "rem" | "break" => 0,
            "verify" => self.verify_command(args, io),
            "set" => self.set(args, io),
            "cd" | "chdir" => self.cd(args, io),
            "pushd" => self.pushd(args, io),
            "popd" => self.popd(),
            "cls" => {
                self.host.clear_screen(io.stdout);
                0
            }
            "title" => {
                self.host.set_title(args.trim());
                0
            }
            "ver" => {
                let version = self.host.version();
                self.out(io, &format!("\r\n{version}\r\n"));
                0
            }
            "vol" => self.vol(args, io),
            "pause" => {
                self.out(io, "Press any key to continue . . . ");
                self.host.wait_key(io.stdin);
                self.out(io, "\r\n");
                0
            }
            "prompt" => {
                let text = args.trim_start_matches(is_delimiter);
                self.env.set("PROMPT", if text.is_empty() { "$P$G" } else { text });
                0
            }
            "path" => self.path(args, io),
            "exit" => return self.exit(args),
            "goto" => return self.goto_command(args, io),
            "call" => return self.call(args, io),
            "shift" => self.shift(args),
            "setlocal" => self.setlocal(args, io),
            "endlocal" => {
                self.endlocal();
                0
            }
            "start" => self.start(args, io),
            "date" => self.date_time(args, io, true),
            "time" => self.date_time(args, io, false),
            "dir" => {
                let code = self.dir(args, io);
                if core::mem::take(&mut self.pipe_gone) {
                    return Err(Flow::Terminate);
                }
                code
            }
            "type" => self.type_files(args, io),
            "copy" => self.copy(args, io),
            "del" | "erase" => self.del(args, io),
            "ren" | "rename" => self.ren(args, io),
            "move" => self.move_files(args, io),
            "md" | "mkdir" => self.md(args, io),
            "rd" | "rmdir" => self.rd(args, io),
            "mklink" => self.mklink(args, io),
            _ => 0,
        })
    }

    /// Run one of the tools that stand in for Windows' programs.
    pub(super) fn tool(&mut self, name: &str, args: &str, io: Io) -> Run {
        Ok(match name {
            "cmd" => self.nested_cmd(args, io),
            "find" => self.find(args, io),
            "findstr" => self.findstr(args, io),
            "sort" => self.sort(args, io),
            "more" => self.more(args, io),
            "where" => self.where_command(args, io),
            "timeout" => self.timeout(args, io),
            "choice" => self.choice(args, io),
            "attrib" => self.attrib(args, io),
            "xcopy" => self.xcopy(args, io),
            "hostname" => {
                let name = self.env.get("COMPUTERNAME").unwrap_or("OTW").to_string();
                self.outln(io, &name);
                0
            }
            "whoami" => {
                let domain = self.env.get("USERDOMAIN").or(self.env.get("COMPUTERNAME")).unwrap_or("OTW");
                let user = self.env.get("USERNAME").unwrap_or("user");
                let text = format!("{domain}\\{user}").to_lowercase();
                self.outln(io, &text);
                0
            }
            "help" => self.help(io),
            "net" => self.net(args, io),
            _ => 0,
        })
    }

    /// `echo text`, `echo.` (an empty line), `echo on|off`, `echo` (the
    /// state).
    fn echo(&mut self, args: &str, io: Io) -> i32 {
        let Some(first) = args.chars().next() else {
            self.echo_state(io);
            return 0;
        };
        let text = &args[first.len_utf8()..];
        if !is_delimiter(first) {
            // `echo.`, `echo(`, `echo:`... print what follows, even nothing.
            self.outln(io, text);
            return 0;
        }
        let word = text.trim();
        if word.is_empty() {
            self.echo_state(io);
        } else if word.eq_ignore_ascii_case("on") {
            self.echo = true;
        } else if word.eq_ignore_ascii_case("off") {
            self.echo = false;
        } else {
            self.outln(io, text);
        }
        0
    }

    /// `verify`: says its state, `verify on`/`off` set it, anything else
    /// is refused (pipe1621.cmd round 6, verify, #1662).
    fn verify_command(&mut self, args: &str, io: Io) -> i32 {
        match args.trim().to_ascii_lowercase().as_str() {
            "" => {
                let state = if self.verify { "on" } else { "off" };
                self.out(io, &format!("VERIFY is {state}.\r\n"));
            }
            "on" => self.verify = true,
            "off" => self.verify = false,
            _ => {
                self.errln(io, "An incorrect parameter was\r\nentered for the command.");
                return 1;
            }
        }
        0
    }

    fn echo_state(&mut self, io: Io) {
        let text = if self.echo { "ECHO is on." } else { "ECHO is off." };
        self.outln(io, text);
    }

    /// `set`, `set prefix`, `set name=value`, `set "name=value"`,
    /// `set /a expression`, `set /p name=prompt`.
    fn set(&mut self, args: &str, io: Io) -> i32 {
        let text = args.trim_start_matches([' ', '\t']);
        if let Some(expr) = strip_switch(text, "/a") {
            return self.set_arithmetic(expr, io);
        }
        if let Some(rest) = strip_switch(text, "/p") {
            return self.set_prompt(rest.trim_start(), io);
        }
        if text.trim().is_empty() {
            let lines: Vec<String> = self.env.iter().map(|(n, v)| format!("{n}={v}\r\n")).collect();
            // A write per variable, as Windows (one message each when the
            // pipe's reader is gone, #1621).
            for line in &lines {
                self.out(io, line);
            }
            return 0;
        }
        let body = unquote_assignment(text);
        match body.find('=') {
            None => {
                let prefix = body.trim();
                let lines: Vec<String> = self.env.with_prefix(prefix).map(|(n, v)| format!("{n}={v}\r\n")).collect();
                if lines.is_empty() {
                    self.errln(io, &format!("Environment variable {prefix} not defined"));
                    return 1;
                }
                // A write per variable, as above.
                for line in &lines {
                    self.out(io, line);
                }
                0
            }
            Some(0) => {
                self.errln(io, "The syntax of the command is incorrect.");
                1
            }
            Some(eq) => {
                let (name, value) = (&body[..eq], &body[eq + 1..]);
                self.env.set(name, value);
                0
            }
        }
    }

    fn set_arithmetic(&mut self, expr: &str, io: Io) -> i32 {
        if expr.trim().is_empty() {
            self.errln(io, "The syntax of the command is incorrect.");
            return 1;
        }
        match arith::evaluate(expr, &mut self.env) {
            Ok(value) => {
                // At the prompt (not in a batch file) the value is shown.
                if self.frames.is_empty() {
                    self.out(io, &value.to_string());
                }
                0
            }
            Err(error) => {
                self.errln(io, error.message());
                error.code()
            }
        }
    }

    fn set_prompt(&mut self, text: &str, io: Io) -> i32 {
        let body = unquote_assignment(text);
        let Some(eq) = body.find('=') else {
            self.errln(io, "The syntax of the command is incorrect.");
            return 1;
        };
        let (name, prompt) = (body[..eq].to_string(), body[eq + 1..].to_string());
        self.out(io, &prompt);
        match self.host.read_line(io.stdin) {
            Ok(Some(line)) if !line.is_empty() => {
                self.env.set(&name, &line);
                0
            }
            _ => 1,
        }
    }

    /// `cd`, `cd dir`, `cd /d D:\dir`, `cd D:` (show that drive's).
    fn cd(&mut self, args: &str, io: Io) -> i32 {
        let mut text = args.trim_start_matches(is_delimiter);
        let switch_drive = match strip_switch(text, "/d") {
            Some(rest) => {
                text = rest;
                true
            }
            None => false,
        };
        let target = path::unquote(text.trim());
        if target.is_empty() {
            let cwd = self.cwd();
            self.outln(io, &cwd);
            return 0;
        }
        if target.len() == 2 && drive_of(&target).is_some() && !switch_drive {
            let dir = self.drive_dir(drive_of(&target).unwrap_or('C'));
            self.outln(io, &dir);
            return 0;
        }
        // A network path is no current directory to cmd (#479: measured;
        // `pushd` maps it to a drive).
        if target.starts_with("\\\\") || target.starts_with("//") {
            self.errln(io, &format!("'{target}'\r\nCMD does not support UNC paths as current directories."));
            return 1;
        }
        self.change_dir(&target, switch_drive, io)
    }

    /// Make `target` the current directory of its drive (and its drive
    /// the current one when it is, or with `switch_drive`).
    pub(super) fn change_dir(&mut self, target: &str, switch_drive: bool, io: Io) -> i32 {
        let full = self.full_path(target);
        match self.host.metadata(&full) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                self.errln(io, "The directory name is invalid.");
                return 1;
            }
            Err(_) => {
                self.errln(io, "The system cannot find the path specified.");
                return 1;
            }
        }
        let full = self.canonical(&full);
        let drive = drive_of(&full).unwrap_or(self.drive);
        self.dirs.insert(drive, full);
        if switch_drive || drive == self.drive {
            self.drive = drive;
            let cwd = self.cwd();
            self.host.current_directory_changed(&cwd);
        }
        0
    }

    /// A full path with each part in the case it has on disk.
    pub(super) fn canonical(&mut self, full: &str) -> String {
        let Some(drive) = drive_of(full) else { return full.to_string() };
        let mut out = format!("{drive}:\\");
        for part in full[3.min(full.len())..].split('\\').filter(|p| !p.is_empty()) {
            let name = self
                .host
                .list_dir(&out)
                .ok()
                .and_then(|entries| entries.into_iter().find(|e| e.name.eq_ignore_ascii_case(part)))
                .map(|e| e.name)
                .unwrap_or_else(|| part.to_string());
            out = path::join(&out, &name);
        }
        normalize(&out)
    }

    fn pushd(&mut self, args: &str, io: Io) -> i32 {
        let target = path::unquote(args.trim());
        if target.is_empty() {
            let lines: Vec<String> = self.pushd.iter().rev().map(|d| format!("{d}\r\n")).collect();
            self.out(io, &lines.concat());
            return 0;
        }
        let here = self.cwd();
        // A network path: its share is mapped to a drive until `popd`.
        let (target, mapped) = if target.starts_with("\\\\") || target.starts_with("//") {
            let unc = normalize(&target);
            let share_len = unc[2..].splitn(3, '\\').take(2).map(|part| part.len() + 1).sum::<usize>() + 1;
            let (share, rest) = unc.split_at(share_len.min(unc.len()));
            match self.host.connect_share(share) {
                Ok(letter) => (format!("{letter}:\\{}", rest.trim_start_matches('\\')), Some(letter)),
                Err(error) => {
                    self.errln(io, error.message());
                    return 1;
                }
            }
        } else {
            (target, None)
        };
        let code = self.change_dir(&target, true, io);
        if code == 0 {
            self.pushd.push(here);
            self.pushd_drives.push(mapped);
        } else if let Some(letter) = mapped {
            self.host.disconnect_share(letter);
        }
        code
    }

    fn popd(&mut self) -> i32 {
        if let Some(dir) = self.pushd.pop() {
            let mapped = self.pushd_drives.pop().flatten();
            let drive = drive_of(&dir).unwrap_or(self.drive);
            self.dirs.insert(drive, dir);
            self.drive = drive;
            let cwd = self.cwd();
            self.host.current_directory_changed(&cwd);
            if let Some(letter) = mapped {
                self.dirs.remove(&letter);
                self.host.disconnect_share(letter);
            }
        }
        0
    }

    fn path(&mut self, args: &str, io: Io) -> i32 {
        let text = args.trim_start_matches([' ', '\t', '=']).trim_end();
        if text.is_empty() {
            let line = match self.env.get("PATH") {
                Some(value) => format!("PATH={value}"),
                None => "PATH=(null)".to_string(),
            };
            self.outln(io, &line);
        } else if text == ";" {
            self.env.remove("PATH");
        } else {
            self.env.set("PATH", text);
        }
        0
    }

    fn vol(&mut self, args: &str, io: Io) -> i32 {
        let word = args.trim();
        let drive = if word.is_empty() { self.drive } else { drive_of(word).unwrap_or(self.drive) };
        match self.host.volume(drive) {
            Some(volume) => {
                let text = volume_header(drive, &volume);
                self.out(io, &text);
                0
            }
            None => {
                self.errln(io, "The system cannot find the drive specified.");
                1
            }
        }
    }

    /// `exit [/b] [code]`.
    fn exit(&mut self, args: &str) -> Run {
        let mut words = split_words(args);
        let batch_only = words.first().is_some_and(|w| w.eq_ignore_ascii_case("/b"));
        if batch_only {
            words.remove(0);
        }
        let code = words.first().and_then(|w| arith::parse_number(w)).unwrap_or(if batch_only {
            self.errorlevel
        } else {
            0
        });
        self.errorlevel = code;
        if batch_only {
            Err(Flow::ExitBatch)
        } else {
            Err(Flow::Exit(code))
        }
    }

    /// `start ["title"] [/d dir] [/b] [/wait] [/min|/max...] [command]`.
    fn start(&mut self, args: &str, io: Io) -> i32 {
        let mut text = args.trim_start_matches(is_delimiter);
        let mut title = None;
        if text.starts_with('"') {
            let (word, rest) = split_command(text);
            title = Some(path::unquote(word));
            text = rest.trim_start_matches(is_delimiter);
        }
        let (mut directory, mut background, mut wait) = (None, false, false);
        while text.starts_with('/') {
            let (word, rest) = split_command(text);
            let mut rest = rest.trim_start_matches(is_delimiter);
            match word.to_ascii_lowercase().as_str() {
                "/b" => background = true,
                "/wait" => wait = true,
                "/d" => {
                    let (dir, after) = split_command(rest);
                    directory = Some(self.full_path(dir));
                    rest = after.trim_start_matches(is_delimiter);
                }
                lower if lower.starts_with("/d") => directory = Some(self.full_path(&word[2..])),
                _ => {}
            }
            text = rest;
        }
        // What to start ends at a space or tab only: `=`, `,` and `;` are
        // part of a URL (`start https://example.com/?q=a,b`).
        let (word, rest) = split_target(text);
        let rest = rest.trim_start_matches([' ', '\t']);
        let directory = directory.unwrap_or_else(|| self.cwd());
        let (program, command_line) = if word.is_empty() {
            match self.find_program("cmd") {
                Some(cmd) => (cmd, "cmd".to_string()),
                None => ("cmd.exe".to_string(), "cmd".to_string()),
            }
        } else {
            match self.find_program(&path::unquote(word)) {
                Some(found) if has_extension(&found, &[".bat", ".cmd"]) => {
                    let cmd = self.find_program("cmd").unwrap_or_else(|| "cmd.exe".to_string());
                    (cmd, format!("cmd /K {text}"))
                }
                Some(found) if has_extension(&found, &[".exe", ".com"]) => (found, text.to_string()),
                // A document (found), or what is not a file here: a URL, a
                // folder. As on Windows, the shell opens it (ShellExecuteEx)
                // in the program associated with it.
                found => {
                    let file = found.unwrap_or_else(|| path::unquote(word));
                    return self.start_open(&file, rest, &directory, wait, io);
                }
            }
        };
        let environment = self.environment_block();
        let info = StartInfo {
            program: &program,
            command_line: &command_line,
            directory: &directory,
            environment: &environment,
            stdin: io.stdin,
            stdout: io.stdout,
            stderr: io.stderr,
            new_console: !background,
            title: title.as_deref(),
        };
        match self.host.start(&info) {
            Ok(process) if wait => self.host.wait(process) as i32,
            Ok(process) => {
                self.host.release(process);
                0
            }
            Err(_) => {
                let name = path::unquote(word);
                self.errln(io, &format!("The system cannot find the file {name}."));
                9059
            }
        }
    }

    /// `start` of a document, folder or URL: opened through the shell,
    /// waited for with `/wait` when a process opened it.
    fn start_open(&mut self, file: &str, parameters: &str, directory: &str, wait: bool, io: Io) -> i32 {
        let info = OpenInfo { file, parameters, directory };
        match self.host.shell_open(&info) {
            Ok(Some(process)) if wait => self.host.wait(process) as i32,
            Ok(Some(process)) => {
                self.host.release(process);
                0
            }
            Ok(None) => 0,
            Err(Error::FileNotFound | Error::PathNotFound) => {
                self.errln(io, &format!("The system cannot find the file {file}."));
                9059
            }
            Err(error) => {
                self.errln(io, error.message());
                9059
            }
        }
    }

    /// `date [/t]` and `time [/t]`; setting them is not supported, the
    /// new value is read and ignored.
    fn date_time(&mut self, args: &str, io: Io, date: bool) -> i32 {
        let value = if date { self.date_text() } else { self.time_text() };
        if strip_switch(args, "/t").is_some() {
            let shown = if date { value } else { value.get(..5).unwrap_or(&value).trim().to_string() };
            self.outln(io, &shown);
            return 0;
        }
        if date {
            self.out(io, &format!("The current date is: {value}\r\nEnter the new date: (mm-dd-yy) "));
        } else {
            self.out(io, &format!("The current time is: {value}\r\nEnter the new time: "));
        }
        let _ = self.host.read_line(io.stdin);
        0
    }

    fn help(&mut self, io: Io) -> i32 {
        const TOPICS: &[(&str, &str)] = &[
            ("ATTRIB", "Displays or changes file attributes."),
            ("CALL", "Calls one batch program from another."),
            ("CD", "Displays the name of or changes the current directory."),
            ("CHOICE", "Waits for the user to choose one item from a set of choices."),
            ("CLS", "Clears the screen."),
            ("COPY", "Copies one or more files to another location."),
            ("DEL", "Deletes one or more files."),
            ("DIR", "Displays a list of files and subdirectories in a directory."),
            ("ECHO", "Displays messages, or turns command echoing on or off."),
            ("EXIT", "Quits the CMD.EXE program (command interpreter)."),
            ("FIND", "Searches for a text string in a file or files."),
            ("FINDSTR", "Searches for strings in files."),
            ("FOR", "Runs a specified command for each file in a set of files."),
            ("GOTO", "Directs the Windows command interpreter to a labeled line in a batch program."),
            ("IF", "Performs conditional processing in batch programs."),
            ("MD", "Creates a directory."),
            ("MORE", "Displays output one screen at a time."),
            ("MOVE", "Moves one or more files from one directory to another directory."),
            ("PATH", "Displays or sets a search path for executable files."),
            ("PAUSE", "Suspends processing of a batch file and displays a message."),
            ("POPD", "Restores the previous value of the current directory saved by PUSHD."),
            ("PROMPT", "Changes the Windows command prompt."),
            ("PUSHD", "Saves the current directory then changes it."),
            ("RD", "Removes a directory."),
            ("REM", "Records comments (remarks) in batch files."),
            ("REN", "Renames a file or files."),
            ("SET", "Displays, sets, or removes environment variables."),
            ("SETLOCAL", "Begins localization of environment changes in a batch file."),
            ("SHIFT", "Shifts the position of replaceable parameters in batch files."),
            ("SORT", "Sorts input."),
            ("START", "Starts a separate window to run a specified program or command."),
            ("TIMEOUT", "Pauses the command processor for the specified number of seconds."),
            ("TITLE", "Sets the window title for a CMD.EXE session."),
            ("TYPE", "Displays the contents of a text file."),
            ("VER", "Displays the version."),
            ("VOL", "Displays a disk volume label and serial number."),
            ("WHERE", "Displays the location of files that match a search pattern."),
            ("XCOPY", "Copies files and directory trees."),
        ];
        let text: String = TOPICS.iter().map(|(name, what)| format!("{name:<14}{what}\r\n")).collect();
        self.out(io, &text);
        0
    }
}

/// `start`'s target and the text after it: the first word, quotes kept,
/// ending at an unquoted space or tab.
fn split_target(text: &str) -> (&str, &str) {
    let mut quoted = false;
    for (i, c) in text.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if !quoted && matches!(c, ' ' | '\t' | '\n') {
            return (&text[..i], &text[i..]);
        }
    }
    (text, "")
}

/// Whether file `name` ends in one of `extensions` (lower case, with the
/// dot), case-insensitively.
fn has_extension(name: &str, extensions: &[&str]) -> bool {
    let ext = path::split_ext(path::file_name(name)).1.to_ascii_lowercase();
    extensions.contains(&ext.as_str())
}

/// The two lines about a volume `dir` and `vol` start with.
pub(super) fn volume_header(drive: char, volume: &super::Volume) -> String {
    let label = if volume.label.is_empty() {
        format!(" Volume in drive {drive} has no label.\r\n")
    } else {
        format!(" Volume in drive {drive} is {}\r\n", volume.label)
    };
    let serial = format!(" Volume Serial Number is {:04X}-{:04X}\r\n", volume.serial >> 16, volume.serial & 0xffff);
    format!("{label}{serial}")
}

/// The `name=value` of `set "name=value"`: what is between the first
/// quote and the last; the text itself when it does not start with one.
fn unquote_assignment(text: &str) -> &str {
    let Some(inner) = text.strip_prefix('"') else { return text };
    match inner.rfind('"') {
        Some(end) => &inner[..end],
        None => inner,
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
    fn switches_and_assignments() {
        assert_eq!(strip_switch(" /A x=1", "/a"), Some(" x=1"));
        assert_eq!(strip_switch("/ab", "/a"), None);
        assert_eq!(strip_switch("/p\"x=y\"", "/p"), Some("\"x=y\""));
        assert_eq!(unquote_assignment("\"a=b c\" junk"), "a=b c");
        assert_eq!(unquote_assignment("a=b "), "a=b ");
    }
}
