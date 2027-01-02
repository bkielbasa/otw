//! A command as cmd echoes it while echo is on: a batch file's line, and
//! the body of a `for` each round, after the prompt (#1658).
//!
//! As measured on Windows (pipe1621.cmd round 4, run 51331978802, Server
//! 2025 and 2022 alike), the parse tree written out again, not the text
//! as typed:
//! - a command with a blank in it gets one more after it (`echo top `,
//!   `echo %i  ` for `echo %i ` before a `)` or `&`), one running into its
//!   arguments none (`echo.a`); its redirections follow a blank apart,
//!   with their stream's number (`echo a  1>nul `);
//! - `a & b`, `&&`, `||` and `|` are `A OP B` (`echo a   & echo y `);
//! - a block is `(BODY) ` (`(echo a ) `), one of several lines
//!   `(\nA \n B\n) `;
//! - `if [not ]LEFT == RIGHT BODY[ else BODY]` (`if not a == b (echo yes )
//!   else echo no `);
//! - `for [/L |/F "OPTIONS" ]%i in (SET) do BODY`, /L's commas as blanks;
//! - a body starting with `@` is not echoed; each round's body is echoed
//!   with its `for` variables' values.
//!
//! Round 5 (run 51343220558, #1662): `if /I [not ]`, `if exist F `,
//! `defined`, `errorlevel`, `cmdextversion`, `EQU`/`NEQ`/`LSS`/`GEQ`/`GTR`
//! upper case; `for /R ROOT `, `for /F "OPTIONS" `, `for /F ` with none,
//! and `for /D` as `for / ` (Windows drops the D); a block's
//! redirections after it a blank each (`(echo a ) 2>nul 1>nul `); a
//! command without arguments with no blank after it (`ver`, `cd`); the
//! blanks before a command dropped.
//!
//! `echo2930.c` (run 53284818993, #2930): `@` is a parse-tree node
//! ([`Node::Quiet`]) over the single-line command or sequence from `@` on
//! (`@a & b`, `@(a & b)`, `@if ...`, `@for ...`, `@@a`); a statement or
//! `for` body that is [`Node::Quiet`] is not echoed, while `(@a & b)` is a
//! block whose inner node is quiet and echoes as `() `. Inside another
//! echoed statement, [`Node::Quiet`] writes nothing (`(a & @b)` as
//! `(a   & ) `, `if 1 == 1 ` for `if 1==1 @...`), except directly after
//! `for ... do ` where each leading `@` is written before its body.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::exec::split_program;
use super::parse::{is_delimiter, For, ForKind, If, Node, Op, Redirect, Simple, Target, Test};
use super::{Cmd, Io};

/// `node` as Windows' cmd echoes it, each piece of text through `fix`
/// (a round's `for` variables).
pub(super) fn echo_text(node: &Node, fix: &mut dyn FnMut(&str) -> String) -> String {
    match node {
        Node::Nothing | Node::Quiet(_) => String::new(),
        Node::Simple(simple) => simple_text(simple, fix),
        Node::Block(body, redirects) => {
            let mut text = match **body {
                Node::Lines(..) => format!("(\n{}\n) ", echo_text(body, fix)),
                _ => format!("({}) ", echo_text(body, fix)),
            };
            for redirect in redirects {
                text.push_str(&redirect_text(redirect, fix));
                text.push(' ');
            }
            text
        }
        Node::Seq(left, right) => join(left, "&", right, fix),
        Node::Lines(left, right) => format!("{} \n {}", echo_text(left, fix), echo_text(right, fix)),
        Node::And(left, right) => join(left, "&&", right, fix),
        Node::Or(left, right) => join(left, "||", right, fix),
        Node::Pipe(left, right) => join(left, "|", right, fix),
        Node::If(node) => if_text(node, fix),
        Node::For(node) => for_text(node, fix),
    }
}

fn simple_text(simple: &Simple, fix: &mut dyn FnMut(&str) -> String) -> String {
    let body = fix(&simple.text);
    let mut text = body.clone();
    // A blank after a command with one in it, none after `echo.a`.
    if split_program(&body).1.starts_with(is_delimiter) {
        text.push(' ');
    }
    if !simple.redirects.is_empty() {
        if !text.ends_with(' ') {
            text.push(' ');
        }
        for redirect in &simple.redirects {
            text.push_str(&redirect_text(redirect, fix));
            text.push(' ');
        }
    }
    text
}

fn join(left: &Node, op: &str, right: &Node, fix: &mut dyn FnMut(&str) -> String) -> String {
    format!("{} {op} {}", echo_text(left, fix), echo_text(right, fix))
}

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

fn if_text(node: &If, fix: &mut dyn FnMut(&str) -> String) -> String {
    let mut text = String::from("if ");
    if node.ignore_case {
        text.push_str("/I ");
    }
    if node.not {
        text.push_str("not ");
    }
    let test = match &node.test {
        Test::ErrorLevel(word) => format!("errorlevel {}", fix(word)),
        Test::Exist(word) => format!("exist {}", fix(word)),
        Test::Defined(word) => format!("defined {}", fix(word)),
        Test::CmdExtVersion(word) => format!("cmdextversion {}", fix(word)),
        Test::Compare(left, op, right) => {
            let op = match op {
                Op::Eq => "==",
                Op::Equ => "EQU",
                Op::Neq => "NEQ",
                Op::Lss => "LSS",
                Op::Leq => "LEQ",
                Op::Gtr => "GTR",
                Op::Geq => "GEQ",
            };
            format!("{} {op} {}", fix(left), fix(right))
        }
    };
    text.push_str(&test);
    text.push(' ');
    text.push_str(&echo_text(&node.then, fix));
    if let Some(otherwise) = &node.otherwise {
        text.push_str(" else ");
        text.push_str(&echo_text(otherwise, fix));
    }
    text
}

fn for_text(node: &For, fix: &mut dyn FnMut(&str) -> String) -> String {
    let kind = match &node.kind {
        ForKind::Items => String::new(),
        // `for /D` echoes as `for / %d in ...` (round 5, #1662).
        ForKind::Dirs => "/ ".to_string(),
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
    let mut at = String::new();
    let mut body = &node.body;
    while let Node::Quiet(inner) = body {
        at.push('@');
        body = inner;
    }
    format!("for {kind}%{} in ({set}) do {at}{}", node.var, echo_text(body, fix))
}

/// Whether a command is echoed: not when it starts with `@`.
pub(super) fn is_quiet(node: &Node) -> bool {
    matches!(node, Node::Quiet(_))
}

impl Cmd<'_> {
    /// Echo a command after the prompt, as cmd does with echo on: a blank
    /// line, the prompt and the command written out.
    pub(super) fn echo_command(&mut self, node: &Node, io: Io, for_vars: bool) {
        let text = if for_vars {
            echo_text(node, &mut |text| self.expand_for_vars(text))
        } else {
            echo_text(node, &mut |text| text.to_string())
        };
        let prompt = self.prompt_text();
        self.out(io, &format!("\r\n{prompt}{}\r\n", text.replace('\n', "\r\n")));
    }
}

#[cfg(test)]
#[path = "echoed_tests.rs"]
mod tests;
