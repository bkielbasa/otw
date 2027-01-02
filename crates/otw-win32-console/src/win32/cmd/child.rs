//! The sides of a pipe and `for /f`'s command in a cmd of their own, as
//! Windows' cmd runs them (#1621): both sides of `left | right` run at
//! once, so a built-in writing more than the pipe holds (4096 bytes for
//! CreatePipe(0)) is read while it writes instead of waiting for good.
//!
//! As measured on Windows (pipe1621.cmd, run 51313589585 and 51314087500,
//! Server 2025 and 2022 alike):
//! - a side that is a built-in, a block, `if`, `for` or a batch file runs
//!   in `%ComSpec%  /S /D /c" TEXT"`; a program runs as it is. TEXT is the
//!   parse tree written out again: ` echo x `, ` echo x  2>nul`,
//!   ` ( echo one & echo two )`, ` ( ver  1>nul && echo x || echo no )`,
//!   ` 0<nul 2>nul ( echo x )`; the carets of the line already taken
//!   (`echo a^&b | more` runs `echo a` and `b`), its `%` expanded again by
//!   the child (an undefined one stays, as on a command line);
//! - a single command (also one in a `for` body) is given with the
//!   parent's `for` variables and `!var!` expanded; a block's `!var!`
//!   stays as typed and the child, without delayed expansion, prints it;
//! - nothing a side does stays: variables, `cd`, `exit` (ends only its
//!   cmd), `call :label` ("Invalid attempt to call batch label outside of
//!   batch script.");
//! - ERRORLEVEL after a pipeline is the right side's exit code: a
//!   program's, or its cmd's (0 for `echo`, `rem`, `set`; 1 for a failing
//!   `dir`), whatever it was before;
//! - `for /f`'s command runs in `%ComSpec% /c TEXT` (a program too), and
//!   leaves ERRORLEVEL as it was;
//! - a write into a pipe whose reader is gone: `echo`, `set` (each line)
//!   and `type` (once) say "The process tried to write to a nonexistent
//!   pipe." on the error stream and the line goes on (`echo` counts as
//!   done for `||`); `dir` stops silently and the rest of the line does
//!   not run.
//!
//! When there is no cmd.exe to start, a side runs in this interpreter as
//! before, with a copy of its state (and ERRORLEVEL 0 to begin with, as a
//! new cmd's).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::exec::{builtin_split, is_batch, split_command, Outcome};
use super::host::Error;
use super::parse::{is_delimiter, For, ForKind, If, Node, Op, Redirect, Target, Test};
use super::path::{self, drive_of};
use super::{Cmd, Io};

/// What Windows' cmd says when a built-in's write finds its pipe's reader
/// gone.
pub(super) const NONEXISTENT_PIPE: &str = "The process tried to write to a nonexistent pipe.";

/// A write failed because nothing reads the pipe any more (WriteFile's
/// ERROR_NO_DATA, or ERROR_BROKEN_PIPE).
pub(super) fn reader_gone(error: &Error) -> bool {
    matches!(error.code(), 109 | 232)
}

impl Cmd<'_> {
    /// The command interpreter to start for a side: `%ComSpec%` when it
    /// names a file, else cmd.exe on the PATH.
    fn comspec(&mut self) -> Option<String> {
        if let Some(value) = self.env.get("ComSpec").map(path::unquote) {
            let full = self.full_path(&value);
            if !value.trim().is_empty() && self.is_file(&full) {
                return Some(full);
            }
        }
        self.find_program("cmd.exe")
    }

    /// Whether a side is a program run as it is (not a built-in, one of
    /// OTW's stand-in tools, a batch file or anything but one command).
    fn runs_directly(&mut self, mut node: &Node) -> bool {
        while let Node::Quiet(inner) = node {
            node = inner;
        }
        let Node::Simple(simple) = node else { return false };
        let text = self.late(&simple.text);
        let text = text.trim_start_matches(is_delimiter);
        let (word, rest) = split_command(text);
        if word.is_empty() || (word.len() == 2 && drive_of(word).is_some() && rest.trim().is_empty()) {
            return false;
        }
        if !word.starts_with('"') && builtin_split(word, rest).is_some() {
            return false;
        }
        let name = path::unquote(word);
        self.find_program(&name).is_some_and(|program| !is_batch(&program))
    }

    /// One side of a pipe: a program as it is, anything else in a cmd of
    /// its own (in this interpreter when there is none to start); waited
    /// for when `wait`.
    pub(super) fn pipe_side(&mut self, node: &Node, io: Io, wait: bool) -> Outcome {
        if self.runs_directly(node) {
            return self.run_side(node, io, wait);
        }
        let Some(comspec) = self.comspec() else {
            self.errorlevel = 0;
            let frames = core::mem::take(&mut self.frames);
            let locals = core::mem::take(&mut self.locals);
            let outcome = self.run_side(node, io, wait);
            self.frames = frames;
            self.locals = locals;
            return outcome;
        };
        let mut inner = node;
        while let Node::Quiet(next) = inner {
            inner = next;
        }
        let text = match inner {
            // A side's own `@` is not written out (cmdline-for), one in
            // a block or a body is (`( @ echo x )`).
            Node::Simple(_) => unparse(inner, &mut |text| self.late(text)),
            _ => unparse(inner, &mut |text| self.expand_for_vars(text)),
        };
        let line = format!("{}  /S /D /c\" {text}\"", program_word(&comspec));
        self.start_program(&comspec, &line, io, wait)
    }

    /// `for /f`'s `('command')`: its output, read while it runs in
    /// `%ComSpec% /c command` (in this interpreter when there is none).
    /// ERRORLEVEL stays as it was.
    pub(super) fn capture_output(&mut self, command: &str, io: Io) -> Option<Vec<u8>> {
        let comspec = self.comspec()?;
        let (reader, writer) = match self.host.pipe() {
            Ok(ends) => ends,
            Err(error) => {
                self.errln(io, error.message());
                return Some(Vec::new());
            }
        };
        let level = self.errorlevel;
        let line = format!("{} /c {command}", program_word(&comspec));
        let started = self.start_program(&comspec, &line, Io { stdout: writer, ..io }, false);
        self.host.close(writer);
        let bytes = self.read_all(reader);
        self.host.close(reader);
        if let Outcome::Running(process) = started {
            self.host.wait(process);
        }
        self.errorlevel = level;
        Some(bytes)
    }

    /// A built-in's write failed: Windows' message when the pipe's reader
    /// is gone.
    pub(super) fn output_failed(&mut self, io: Io, error: &Error) {
        if reader_gone(error) {
            self.errln(io, NONEXISTENT_PIPE);
        }
    }

    /// `dir`'s output: nothing more once the pipe's reader is gone
    /// ([`Cmd::pipe_gone`] then stops it and the rest of the line).
    pub(super) fn dir_write(&mut self, io: Io, text: &str) {
        if self.pipe_gone {
            return;
        }
        let bytes = self.host.encode(text);
        if let Err(error) = self.host.write(io.stdout, &bytes) {
            if reader_gone(&error) {
                self.pipe_gone = true;
            }
        }
    }
}

/// The program as the first word of a command line, quoted when it has a
/// space.
fn program_word(program: &str) -> String {
    if program.contains(' ') {
        format!("\"{program}\"")
    } else {
        program.to_string()
    }
}

/// A parsed command written out again as Windows' cmd writes it for the
/// cmd of a pipe's side, each piece of text through `fix` (the
/// expansions the parent does first).
pub(super) fn unparse(node: &Node, fix: &mut dyn FnMut(&str) -> String) -> String {
    match node {
        Node::Nothing => String::new(),
        Node::Quiet(inner) => format!("@ {}", unparse(inner, fix)),
        Node::Simple(simple) => {
            let mut text = fix(&simple.text);
            // With redirections: the command with its blanks (those
            // before the first redirection and after the last), then the
            // redirections a blank apart (` ver  1>nul`, `echo x 2>nul`
            // in an if's body).
            if !simple.redirects.is_empty() {
                if !text.ends_with([' ', '\t']) {
                    text.push(' ');
                }
                let redirects: Vec<String> = simple.redirects.iter().map(|r| redirect_text(r, fix)).collect();
                text.push_str(&redirects.join(" "));
            }
            text
        }
        Node::Block(body, redirects) => {
            let mut text = String::new();
            for redirect in redirects {
                text.push_str(&redirect_text(redirect, fix));
                text.push(' ');
            }
            text.push_str("( ");
            text.push_str(&unparse(body, fix));
            text.push_str(" )");
            text
        }
        Node::Seq(left, right) | Node::Lines(left, right) => join(left, "&", right, fix),
        Node::And(left, right) => join(left, "&&", right, fix),
        Node::Or(left, right) => join(left, "||", right, fix),
        Node::Pipe(left, right) => join(left, "|", right, fix),
        Node::If(node) => if_text(node, fix),
        Node::For(node) => for_text(node, fix),
    }
}

/// `left op right`: one space around the operator (a command's own
/// trailing blank counts as the one before it).
fn join(left: &Node, op: &str, right: &Node, fix: &mut dyn FnMut(&str) -> String) -> String {
    let left = unparse(left, fix);
    let right = unparse(right, fix);
    if left.ends_with(' ') {
        format!("{left}{op} {right}")
    } else {
        format!("{left} {op} {right}")
    }
}

/// `0<file`, `1>file`, `2>>file`, `2>&1`: the stream's number always.
fn redirect_text(redirect: &Redirect, fix: &mut dyn FnMut(&str) -> String) -> String {
    let fd = redirect.fd;
    match &redirect.target {
        Target::Read(name) => format!("{fd}<{}", fix(name)),
        Target::Write(name) => format!("{fd}>{}", fix(name)),
        Target::Append(name) => format!("{fd}>>{}", fix(name)),
        Target::Dup(other) if fd == 0 => format!("0<&{other}"),
        Target::Dup(other) => format!("{fd}>&{other}"),
    }
}

// `if` and `for` as Windows writes them out (pipe1621.cmd round 3, run
// 51320997194, sections cmdline-if-child and cmdline-for-child):
// ` ( if 1== 1 ( echo x ) else echo y )`, ` ( if /I not "a"== "B" echo x )`,
// ` ( FOR /F "delims=" %i in ("x") do echo x )`, ` ( FOR /L %i in (7 1 7)
// do @ echo x )`.

/// `if [/I ][not ]TEST BODY[ else BODY]`. Windows writes the test of
/// `==` as `LEFT== RIGHT`, but leaves out the keyword of `exist`,
/// `defined`, `errorlevel` and `cmdextversion` and the word of `EQU`,
/// `NEQ`, `LSS`...: its child then says `echo was unexpected at this
/// time.` or `1 was unexpected at this time.` (the word after the
/// operand), as this child does reading the same text.
fn if_text(node: &If, fix: &mut dyn FnMut(&str) -> String) -> String {
    let mut text = String::from("if ");
    if node.ignore_case {
        text.push_str("/I ");
    }
    if node.not {
        text.push_str("not ");
    }
    let test = match &node.test {
        Test::ErrorLevel(word) | Test::Exist(word) | Test::Defined(word) | Test::CmdExtVersion(word) => fix(word),
        Test::Compare(left, Op::Eq, right) => format!("{}== {}", fix(left), fix(right)),
        Test::Compare(left, _, right) => format!("{} {}", fix(left), fix(right)),
    };
    text.push_str(&test);
    text.push(' ');
    text.push_str(&unparse(&node.then, fix));
    if let Some(otherwise) = &node.otherwise {
        text.push_str(" else ");
        text.push_str(&unparse(otherwise, fix));
    }
    text
}

/// `FOR [/L |/D |/R [ROOT ]|/F ["OPTIONS" ]]%v in (SET) do BODY`, /L's
/// commas written as blanks.
fn for_text(node: &For, fix: &mut dyn FnMut(&str) -> String) -> String {
    let kind = match &node.kind {
        ForKind::Items => String::new(),
        ForKind::Dirs => "/D ".to_string(),
        ForKind::Recursive(None) => "/R ".to_string(),
        ForKind::Recursive(Some(root)) => format!("/R {} ", fix(root)),
        ForKind::Range => "/L ".to_string(),
        ForKind::Lines(None) => "/F ".to_string(),
        ForKind::Lines(Some(options)) => format!("/F \"{}\" ", fix(options)),
    };
    let mut set = fix(&node.set);
    if node.kind == ForKind::Range {
        set = set.replace(',', " ");
    }
    format!("FOR {kind}%{} in ({set}) do {}", node.var, unparse(&node.body, fix))
}

#[cfg(test)]
#[path = "child_tests.rs"]
mod tests;
