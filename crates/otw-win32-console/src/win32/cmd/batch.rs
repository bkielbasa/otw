//! Batch files: reading them a logical line at a time (a block over
//! several lines, `^` at a line's end), echoing the lines, labels,
//! `goto`, `call` (of files and of labels) and the end of a batch file.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::rc::Rc;

use super::exec::{split_command, split_words};
use super::parse::{self, is_delimiter, Node, ParseError};
use super::{Cmd, Flow, Handle, Io, Run};

/// How many `call`ed batch frames may be open at once before recursion is
/// stopped, keeping inside bare metal's 512 KiB kernel stack.
const MAX_CALL_DEPTH: usize = 64;

/// A running batch file, or a label of one run by `call :label`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Frame {
    /// The batch file, a full path.
    pub path: String,
    pub lines: Rc<Vec<String>>,
    /// The next line to read.
    pub pos: usize,
    /// `%0` (the name it was started by) and its arguments, as `shift`
    /// leaves them.
    pub args: Vec<String>,
    /// `%*`: the argument text.
    pub args_text: String,
    /// How many `setlocal`s were in force when it started: the ones it
    /// leaves open end with it.
    pub locals: usize,
    /// How many batch files end after the line running now, this one
    /// first: it called batch files by names cut at a `/` (exec.rs,
    /// #1660).
    pub ends: usize,
}

/// A batch file started from another without `call`: replaces the active
/// [`Frame`] in [`Cmd::batch_loop`], carrying the streams and any handles
/// opened by redirections on the transfer command (#3073).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Chain {
    pub frame: Frame,
    pub io: Io,
    pub opened: Vec<Handle>,
}

/// The lines of a batch file.
pub(super) fn split_lines(text: &str) -> Vec<String> {
    let text = text.split('\x1a').next().unwrap_or("");
    text.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line).to_string()).collect()
}

/// The label a line defines (`:name`), when it is a label line.
fn label_of(line: &str) -> Option<&str> {
    let line = line.trim_start_matches(|c: char| c == ' ' || c == '\t' || c == '@');
    let rest = line.strip_prefix(':')?;
    let end = rest.find(|c: char| is_delimiter(c) || c == '+' || c == ':').unwrap_or(rest.len());
    Some(&rest[..end])
}

impl Cmd<'_> {
    /// Run a batch file. Started by `call` (or not from another batch
    /// file) it returns to its caller; otherwise it takes the place of the
    /// batch file that started it, which ends with it.
    pub(super) fn run_batch_file(&mut self, path: &str, invoked: &str, args: &str, io: Io, called: bool) -> Run {
        let text = match self.read_text(path) {
            Ok(text) => text,
            Err(error) => {
                self.errln(io, error.message());
                return Ok(1);
            }
        };
        let frame = self.new_frame(path, Rc::new(split_lines(&text)), invoked, args);
        if !called && !self.frames.is_empty() {
            return Err(Flow::Chain(Chain { frame, io, opened: Vec::new() }));
        }
        self.run_frame(frame, io)
    }

    fn new_frame(&self, path: &str, lines: Rc<Vec<String>>, invoked: &str, args: &str) -> Frame {
        let mut words = vec![invoked.to_string()];
        words.extend(split_words(args));
        // `%*` without the blanks after it either: `call b1656/x y ` gives
        // `/x y` (pipe1621.cmd round 4, slash-word-call, #1656).
        // A `,` before them stays: `call c.cmd,x y` gives `,x y` (round 5,
        // call-slash, #1660).
        let args_text = args.trim_start_matches([' ', '\t']).trim_end_matches([' ', '\t']).to_string();
        Frame { path: path.to_string(), lines, pos: 0, args: words, args_text, locals: self.locals.len(), ends: 0 }
    }

    pub(super) fn run_frame(&mut self, frame: Frame, io: Io) -> Run {
        if self.frames.len() >= MAX_CALL_DEPTH {
            self.errln(io, "******  B A T C H   R E C U R S I O N  exceeds STACK limits ******");
            self.errorlevel = 1;
            return Err(Flow::Terminate);
        }
        let outermost = self.frames.is_empty();
        let echo = self.echo;
        self.frames.push(frame);
        let mut opened = Vec::new();
        let result = self.batch_loop(io, &mut opened);
        for handle in opened {
            self.host.close(handle);
        }
        if let Some(frame) = self.frames.pop() {
            // The ends left over are its callers'.
            if let Some(caller) = self.frames.last_mut() {
                caller.ends += frame.ends.saturating_sub(1);
            }
            while self.locals.len() > frame.locals {
                if let Some(saved) = self.locals.pop() {
                    self.restore(saved);
                }
            }
        }
        if outermost && self.prompting {
            self.echo = echo;
        }
        match result {
            Err(Flow::Exit(code)) => Err(Flow::Exit(code)),
            // Ending the batch job ends the batch files that called this
            // one too.
            Err(Flow::Terminate) if !outermost => Err(Flow::Terminate),
            _ => Ok(self.errorlevel),
        }
    }

    /// Whether Ctrl+C was pressed and not acted on yet (kept until it is).
    pub(super) fn ctrl_c_seen(&mut self) -> bool {
        if self.host.interrupted() {
            self.ctrl_c = true;
        }
        self.ctrl_c
    }

    /// Act on a Ctrl+C seen while a batch file runs: `^C`, then ask
    /// "Terminate batch job (Y/N)?" until the answer is Y or N (a Ctrl+C
    /// meanwhile, or the end of the input, is a yes).
    /// `Err(Flow::Terminate)` for yes.
    pub(super) fn ask_terminate(&mut self, io: Io) -> Result<(), Flow> {
        if self.host.stopping() {
            return Err(Flow::Terminate);
        }
        self.ctrl_c = false;
        self.out(io, "^C");
        loop {
            self.out(io, "Terminate batch job (Y/N)? ");
            let answer = match self.host.read_line(io.stdin) {
                Ok(Some(answer)) => answer,
                _ => return Err(Flow::Terminate),
            };
            if self.host.stopping() || self.host.interrupted() {
                return Err(Flow::Terminate);
            }
            match answer.trim_start().chars().next().map(|c| c.to_ascii_lowercase()) {
                Some('y') => return Err(Flow::Terminate),
                Some('n') => return Ok(()),
                _ => {}
            }
        }
    }

    fn batch_loop(&mut self, mut io: Io, opened: &mut Vec<Handle>) -> Run {
        loop {
            if self.host.stopping() {
                return Err(Flow::Terminate);
            }
            if self.ctrl_c_seen() {
                // Ctrl+C: end the batch job, or go on with it.
                self.ask_terminate(io)?;
            }
            let Some((text, parsed)) = self.next_command() else { return Ok(self.errorlevel) };
            let node = match parsed {
                Ok(node) => node,
                Err(error) => {
                    // A line that does not parse ends the batch file.
                    self.errln(io, &error.message());
                    self.errorlevel = 255;
                    return Ok(255);
                }
            };
            if node == Node::Nothing {
                continue;
            }
            let quiet = text.trim_start_matches([' ', '\t']).starts_with('@');
            if self.echo && !quiet {
                // The line written out as Windows echoes it (echoed.rs).
                self.echo_command(&node, io, false);
            }
            match self.run_node(&node, io) {
                // A batch file called by a name cut at its `/` ends this
                // one after the line (exec.rs, #1660).
                Ok(_) if self.frames.last().is_some_and(|frame| frame.ends > 0) => return Ok(self.errorlevel),
                Ok(_) => {}
                Err(Flow::Chain(chain)) => self.chain_frame(chain, &mut io, opened),
                Err(Flow::Goto(label)) => {
                    if !self.goto(&label, io) {
                        return Ok(1);
                    }
                }
                Err(Flow::ExitBatch) => return Ok(self.errorlevel),
                Err(other) => return Err(other),
            }
        }
    }

    /// Replace the running batch frame in place with `chain`, keeping
    /// only redirected handles still used by `io` and preserving the
    /// frame's `setlocal` baseline (#3073).
    fn chain_frame(&mut self, chain: Chain, io: &mut Io, opened: &mut Vec<Handle>) {
        *io = chain.io;
        opened.extend(chain.opened);
        let active = [io.stdin, io.stdout, io.stderr];
        let mut kept = Vec::new();
        for handle in core::mem::take(opened) {
            if active.contains(&handle) && !kept.contains(&handle) {
                kept.push(handle);
            } else {
                self.host.close(handle);
            }
        }
        *opened = kept;
        let len = self.frames.len();
        if let Some(current) = self.frames.last_mut() {
            let locals = current.locals;
            let extra_ends = current.ends.saturating_sub(1);
            *current = Frame { locals, ends: 0, ..chain.frame };
            if extra_ends > 0 && len >= 2 {
                self.frames[len - 2].ends += extra_ends;
            }
        }
    }

    /// The next logical line of the running batch file: `%`-expanded,
    /// joined over a trailing `^` and over the lines of an open block, and
    /// parsed. Label lines come back as nothing.
    fn next_command(&mut self) -> Option<(String, Result<Node, ParseError>)> {
        let mut text = self.next_physical_line()?;
        if label_of(&text).is_some() {
            return Some((String::new(), Ok(Node::Nothing)));
        }
        loop {
            let carets = text.chars().rev().take_while(|&c| c == '^').count();
            if carets % 2 == 0 {
                break;
            }
            text.pop();
            match self.next_physical_line() {
                Some(next) => text.push_str(&next),
                None => break,
            }
        }
        loop {
            match parse::parse(&text) {
                Err(ParseError::Incomplete) => match self.next_physical_line() {
                    Some(next) => {
                        text.push('\n');
                        text.push_str(&next);
                    }
                    None => return Some((text, Err(ParseError::Incomplete))),
                },
                parsed => return Some((text, parsed)),
            }
        }
    }

    fn next_physical_line(&mut self) -> Option<String> {
        let frame = self.frames.last_mut()?;
        let line = frame.lines.get(frame.pos)?.clone();
        frame.pos += 1;
        Some(self.expand_percent(&line))
    }

    /// Where a label is in the running batch file: the line after it,
    /// looked for from the current line on, then from the start.
    fn find_label(&self, label: &str) -> Option<usize> {
        let frame = self.frames.last()?;
        let count = frame.lines.len();
        (0..count)
            .map(|i| (frame.pos + i) % count)
            .find(|&i| label_of(&frame.lines[i]).is_some_and(|found| found.eq_ignore_ascii_case(label)))
            .map(|i| i + 1)
    }

    /// Go on after a label; false (with the message) when there is none,
    /// which ends the batch file.
    fn goto(&mut self, label: &str, io: Io) -> bool {
        match self.find_label(label) {
            Some(pos) => {
                if let Some(frame) = self.frames.last_mut() {
                    frame.pos = pos;
                }
                true
            }
            None => {
                self.errln(io, &format!("The system cannot find the batch label specified - {label}"));
                self.errorlevel = 1;
                false
            }
        }
    }

    /// `goto label` (`goto :eof` ends the batch file).
    pub(super) fn goto_command(&mut self, args: &str, io: Io) -> Run {
        let word = split_words(args).into_iter().next().unwrap_or_default();
        let label = word.strip_prefix(':').unwrap_or(&word).to_string();
        if label.is_empty() {
            self.errln(io, "No batch label specified to GOTO command.");
            return Ok(1);
        }
        if self.frames.is_empty() {
            return Ok(0);
        }
        if label.eq_ignore_ascii_case("eof") && self.extensions {
            return Err(Flow::ExitBatch);
        }
        Err(Flow::Goto(label))
    }

    /// `call :label args`, `call file.bat args` or `call command`, whose
    /// text is `%`-expanded once more.
    pub(super) fn call(&mut self, args: &str, io: Io) -> Run {
        let text = args.trim_start_matches(is_delimiter);
        if text.starts_with(':') {
            return self.call_label(text, io);
        }
        let text = self.expand_percent(text);
        let node = match parse::parse(&text) {
            Ok(node) => node,
            Err(error) => {
                self.errln(io, &error.message());
                return Ok(1);
            }
        };
        self.calling = true;
        let result = self.run_node(&node, io);
        self.calling = false;
        // The command's own code (1 for one not found, its ERRORLEVEL
        // 9009 kept: `cmd /c "call %ComSpec%/c"` exits with 1, round 4,
        // #1661).
        match result {
            Ok(code) => Ok(code),
            Err(Flow::ExitBatch) => Ok(self.errorlevel),
            Err(other) => Err(other),
        }
    }

    fn call_label(&mut self, text: &str, io: Io) -> Run {
        let Some(current) = self.frames.last().cloned() else {
            self.errln(io, "Invalid attempt to call batch label outside of batch script.");
            return Ok(1);
        };
        let (word, rest) = split_command(text);
        let label = &word[1..];
        let Some(pos) = self.find_label(label) else {
            self.errln(io, &format!("The system cannot find the batch label specified - {label}"));
            return Ok(1);
        };
        let mut frame = self.new_frame(&current.path, current.lines.clone(), word, rest);
        frame.pos = pos;
        self.run_frame(frame, io)
    }

    /// `shift` (or `shift /n`: from %n on).
    pub(super) fn shift(&mut self, args: &str) -> i32 {
        let from = args.trim().strip_prefix('/').and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
        if let Some(frame) = self.frames.last_mut() {
            if from < frame.args.len() {
                frame.args.remove(from);
            }
        }
        0
    }

    /// `setlocal [enabledelayedexpansion|disabledelayedexpansion|
    /// enableextensions|disableextensions]`.
    pub(super) fn setlocal(&mut self, args: &str, io: Io) -> i32 {
        let mut delayed = self.delayed;
        let mut extensions = self.extensions;
        for word in split_words(args) {
            match word.to_ascii_lowercase().as_str() {
                "enabledelayedexpansion" => delayed = true,
                "disabledelayedexpansion" => delayed = false,
                "enableextensions" => extensions = true,
                "disableextensions" => extensions = false,
                _ => {
                    self.errln(io, "Invalid parameter to SETLOCAL command");
                    return 1;
                }
            }
        }
        if self.frames.is_empty() {
            return 0;
        }
        let saved = self.save();
        self.locals.push(saved);
        self.delayed = delayed;
        self.extensions = extensions;
        0
    }

    /// `endlocal`: back to what the last `setlocal` of this batch file
    /// saved.
    pub(super) fn endlocal(&mut self) {
        let base = self.frames.last().map(|frame| frame.locals).unwrap_or(0);
        if self.locals.len() > base {
            if let Some(saved) = self.locals.pop() {
                self.restore(saved);
            }
        }
    }
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;
