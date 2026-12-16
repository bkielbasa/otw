//! A small JavaScript interpreter for proxy auto-config scripts: the
//! language as PAC files use it (ECMAScript 3 functions and statements,
//! strings, numbers, arrays, plain objects, regular expressions and the
//! string and array methods they call), not the whole of ECMAScript.
//!
//! Why not an engine: the script is a few functions of string tests, and
//! OTW needs it in the bare-metal kernel (no_std, alloc only). The
//! embeddable Rust engines are either C underneath (QuickJS), need std
//! (Boa), or are far larger than everything else in this crate; a tree
//! walker over the subset is a few hundred lines that can be read whole.
//!
//! A script is untrusted (it comes over the network): evaluation is
//! bounded in steps, call depth and nesting, and a construct the
//! interpreter does not know is a syntax error, never a wrong answer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::cell::{Cell, RefCell};
use core::fmt;
use std::collections::BTreeMap;
use std::rc::Rc;

use super::regex::Regex;

/// Statements and expressions one evaluation may run.
const STEP_BUDGET: u64 = 2_000_000;
/// Calls deep.
const CALL_DEPTH: u32 = 48;
/// Brackets and blocks deep, when parsing.
const NESTING: u32 = 64;

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The script is not one the interpreter can run.
    Syntax(String),
    /// It threw, or did what JavaScript makes an error.
    Thrown(String),
    /// It ran past the step budget or the call depth.
    Budget,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Syntax(text) => write!(f, "SyntaxError: {text}"),
            Error::Thrown(text) => write!(f, "{text}"),
            Error::Budget => write!(f, "the script ran too long"),
        }
    }
}

type Result<T> = core::result::Result<T, Error>;

fn thrown<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::Thrown(text.into()))
}

// ── Values ───────────────────────────────────────────────────────────────

#[derive(Clone)]
pub enum Value {
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Str(Rc<str>),
    Array(Rc<RefCell<Vec<Value>>>),
    Object(Rc<RefCell<Vec<(Rc<str>, Value)>>>),
    Func(Rc<Closure>),
    /// A function of the host's (`Natives`) or a built-in one.
    Native(Rc<str>),
    Regex(Rc<Regex>),
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Str(s) => write!(f, "{s:?}"),
            other => write!(f, "{}", other.to_text()),
        }
    }
}

impl PartialEq for Value {
    fn eq(&self, other: &Value) -> bool {
        strict_equals(self, other)
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Value {
        Value::Str(text.into())
    }
}

impl From<String> for Value {
    fn from(text: String) -> Value {
        Value::Str(text.into())
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Value {
        Value::Bool(b)
    }
}

impl From<f64> for Value {
    fn from(n: f64) -> Value {
        Value::Num(n)
    }
}

pub fn number_text(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if n == n.trunc() && n > -1e21 && n < 1e21 {
        if n == 0.0 {
            return "0".into();
        }
        return format!("{}", n as i128);
    }
    format!("{n}")
}

/// A string's number (`Number("12")`), NaN when it is none.
pub fn text_number(text: &str) -> f64 {
    let t = text.trim();
    if t.is_empty() {
        return 0.0;
    }
    let (sign, body) = match t.as_bytes()[0] {
        b'-' => (-1.0, &t[1..]),
        b'+' => (1.0, &t[1..]),
        _ => (1.0, t),
    };
    if body == "Infinity" {
        return sign * f64::INFINITY;
    }
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return u64::from_str_radix(hex, 16).map_or(f64::NAN, |n| n as f64);
    }
    if !body.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-')) {
        return f64::NAN;
    }
    body.parse::<f64>().map_or(f64::NAN, |n| sign * n)
}

impl Value {
    pub fn truthy(&self) -> bool {
        match self {
            Value::Undefined | Value::Null => false,
            Value::Bool(b) => *b,
            Value::Num(n) => *n != 0.0 && !n.is_nan(),
            Value::Str(s) => !s.is_empty(),
            _ => true,
        }
    }

    pub fn to_number(&self) -> f64 {
        match self {
            Value::Undefined => f64::NAN,
            Value::Null => 0.0,
            Value::Bool(b) => f64::from(u8::from(*b)),
            Value::Num(n) => *n,
            Value::Str(s) => text_number(s),
            Value::Array(_) => text_number(&self.to_text()),
            _ => f64::NAN,
        }
    }

    pub fn to_text(&self) -> String {
        match self {
            Value::Undefined => "undefined".into(),
            Value::Null => "null".into(),
            Value::Bool(b) => if *b { "true" } else { "false" }.into(),
            Value::Num(n) => number_text(*n),
            Value::Str(s) => s.to_string(),
            Value::Array(items) => items
                .borrow()
                .iter()
                .map(|v| if matches!(v, Value::Undefined | Value::Null) { String::new() } else { v.to_text() })
                .collect::<Vec<_>>()
                .join(","),
            Value::Object(_) => "[object Object]".into(),
            Value::Func(closure) => format!("function {}() {{ [code] }}", closure.def.name.as_deref().unwrap_or("")),
            Value::Native(name) => format!("function {name}() {{ [native code] }}"),
            Value::Regex(regex) => format!("/{}/{}", regex.source, regex.flags),
        }
    }

    fn type_name(&self) -> &'static str {
        match self {
            Value::Undefined => "undefined",
            Value::Bool(_) => "boolean",
            Value::Num(_) => "number",
            Value::Str(_) => "string",
            Value::Func(_) | Value::Native(_) => "function",
            _ => "object",
        }
    }

    fn is_primitive(&self) -> bool {
        matches!(self, Value::Undefined | Value::Null | Value::Bool(_) | Value::Num(_) | Value::Str(_))
    }
}

fn strict_equals(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Num(x), Value::Num(y)) => x == y,
        (Value::Str(x), Value::Str(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => Rc::ptr_eq(x, y),
        (Value::Object(x), Value::Object(y)) => Rc::ptr_eq(x, y),
        (Value::Func(x), Value::Func(y)) => Rc::ptr_eq(x, y),
        (Value::Native(x), Value::Native(y)) => x == y,
        (Value::Regex(x), Value::Regex(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}

fn loose_equals(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Undefined | Value::Null, Value::Undefined | Value::Null) => true,
        (Value::Undefined | Value::Null, _) | (_, Value::Undefined | Value::Null) => false,
        (Value::Num(_), Value::Str(_)) | (Value::Str(_), Value::Num(_)) | (Value::Bool(_), _) | (_, Value::Bool(_)) => {
            if a.is_primitive() && b.is_primitive() {
                a.to_number() == b.to_number()
            } else {
                loose_equals(&primitive(a), &primitive(b))
            }
        }
        _ if a.is_primitive() != b.is_primitive() => loose_equals(&primitive(a), &primitive(b)),
        _ => strict_equals(a, b),
    }
}

fn primitive(v: &Value) -> Value {
    if v.is_primitive() {
        v.clone()
    } else {
        Value::from(v.to_text())
    }
}

fn to_int32(n: f64) -> i32 {
    if !n.is_finite() {
        return 0;
    }
    let n = n.trunc() % 4_294_967_296.0;
    (if n < 0.0 { n + 4_294_967_296.0 } else { n }) as u32 as i32
}

fn to_index(n: f64, length: usize) -> usize {
    // A start or end of `substring`/`slice` after its sign is dealt with.
    if n.is_nan() || n <= 0.0 {
        0
    } else if n >= length as f64 {
        length
    } else {
        n as usize
    }
}

// ── Lexing ───────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(Rc<str>),
    Ident(Rc<str>),
    Punct(&'static str),
    Regex(Rc<str>, Rc<str>),
    Eof,
}

struct Token {
    tok: Tok,
    line: u32,
    /// A line break before it (for the semicolons JavaScript inserts).
    newline_before: bool,
}

const PUNCTS: &[&str] = &[
    ">>>=", "===", "!==", ">>>", "<<=", ">>=", "==", "!=", "<=", ">=", "&&", "||", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=",
    "<<", ">>", "{", "}", "(", ")", "[", "]", ";", ",", "<", ">", "+", "-", "*", "/", "%", "&", "|", "^", "!", "~", "?", ":", "=", ".",
];

const KEYWORDS: &[&str] = &[
    "var", "let", "const", "function", "return", "if", "else", "for", "while", "do", "break", "continue", "switch", "case", "default", "throw",
    "try", "catch", "finally", "new", "typeof", "void", "delete", "in", "instanceof", "true", "false", "null", "this",
];

fn lex(source: &str) -> Result<Vec<Token>> {
    let chars: Vec<char> = source.chars().collect();
    let mut tokens: Vec<Token> = Vec::new();
    let mut at = 0;
    let mut line = 1u32;
    let mut newline = false;
    let error = |line: u32, what: &str| Error::Syntax(format!("line {line}: {what}"));
    while at < chars.len() {
        let c = chars[at];
        if c == '\n' {
            line += 1;
            newline = true;
            at += 1;
            continue;
        }
        if c.is_whitespace() || c == '\u{feff}' {
            at += 1;
            continue;
        }
        if c == '/' && chars.get(at + 1) == Some(&'/') {
            while at < chars.len() && chars[at] != '\n' {
                at += 1;
            }
            continue;
        }
        if c == '/' && chars.get(at + 1) == Some(&'*') {
            at += 2;
            loop {
                if at + 1 >= chars.len() {
                    return Err(error(line, "unterminated comment"));
                }
                if chars[at] == '\n' {
                    line += 1;
                    newline = true;
                }
                if chars[at] == '*' && chars[at + 1] == '/' {
                    at += 2;
                    break;
                }
                at += 1;
            }
            continue;
        }
        let start_line = line;
        let tok = if c.is_ascii_digit() || (c == '.' && chars.get(at + 1).is_some_and(|d| d.is_ascii_digit())) {
            let start = at;
            if c == '0' && matches!(chars.get(at + 1), Some('x' | 'X')) {
                at += 2;
                while at < chars.len() && chars[at].is_ascii_hexdigit() {
                    at += 1;
                }
                let digits: String = chars[start + 2..at].iter().collect();
                Tok::Num(u64::from_str_radix(&digits, 16).map_err(|_| error(line, "bad number"))? as f64)
            } else {
                while at < chars.len() && (chars[at].is_ascii_digit() || chars[at] == '.') {
                    at += 1;
                }
                if at < chars.len() && matches!(chars[at], 'e' | 'E') {
                    at += 1;
                    if at < chars.len() && matches!(chars[at], '+' | '-') {
                        at += 1;
                    }
                    while at < chars.len() && chars[at].is_ascii_digit() {
                        at += 1;
                    }
                }
                let text: String = chars[start..at].iter().collect();
                Tok::Num(text.parse().map_err(|_| error(line, "bad number"))?)
            }
        } else if c == '"' || c == '\'' {
            at += 1;
            let mut text = String::new();
            loop {
                let Some(&d) = chars.get(at) else {
                    return Err(error(line, "unterminated string"));
                };
                at += 1;
                if d == c {
                    break;
                }
                if d == '\n' {
                    return Err(error(line, "unterminated string"));
                }
                if d != '\\' {
                    text.push(d);
                    continue;
                }
                let Some(&e) = chars.get(at) else {
                    return Err(error(line, "unterminated string"));
                };
                at += 1;
                match e {
                    'n' => text.push('\n'),
                    't' => text.push('\t'),
                    'r' => text.push('\r'),
                    'b' => text.push('\u{8}'),
                    'f' => text.push('\u{c}'),
                    'v' => text.push('\u{b}'),
                    '0' => text.push('\0'),
                    '\n' => line += 1,
                    'x' | 'u' => {
                        let count = if e == 'x' { 2 } else { 4 };
                        let digits: String = chars.get(at..at + count).map(|d| d.iter().collect()).unwrap_or_default();
                        let code = u32::from_str_radix(&digits, 16).map_err(|_| error(line, "bad escape"))?;
                        text.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                        at += count;
                    }
                    other => text.push(other),
                }
            }
            Tok::Str(text.into())
        } else if c.is_alphabetic() || c == '_' || c == '$' {
            let start = at;
            while at < chars.len() && (chars[at].is_alphanumeric() || chars[at] == '_' || chars[at] == '$') {
                at += 1;
            }
            Tok::Ident(chars[start..at].iter().collect::<String>().into())
        } else if c == '/' && regex_may_follow(tokens.last().map(|t| &t.tok)) {
            at += 1;
            let mut source = String::new();
            let mut in_class = false;
            loop {
                let Some(&d) = chars.get(at) else {
                    return Err(error(line, "unterminated regular expression"));
                };
                at += 1;
                match d {
                    '\n' => return Err(error(line, "unterminated regular expression")),
                    '\\' => {
                        source.push(d);
                        if let Some(&e) = chars.get(at) {
                            source.push(e);
                            at += 1;
                        }
                        continue;
                    }
                    '[' => in_class = true,
                    ']' => in_class = false,
                    '/' if !in_class => break,
                    _ => {}
                }
                source.push(d);
            }
            let start = at;
            while at < chars.len() && chars[at].is_ascii_alphabetic() {
                at += 1;
            }
            Tok::Regex(source.into(), chars[start..at].iter().collect::<String>().into())
        } else {
            let rest: String = chars[at..chars.len().min(at + 4)].iter().collect();
            let Some(punct) = PUNCTS.iter().find(|p| rest.starts_with(**p)) else {
                return Err(error(line, &format!("unexpected character {c:?}")));
            };
            at += punct.chars().count();
            Tok::Punct(punct)
        };
        tokens.push(Token { tok, line: start_line, newline_before: newline });
        newline = false;
    }
    tokens.push(Token { tok: Tok::Eof, line, newline_before: true });
    Ok(tokens)
}

/// Whether a `/` after `previous` starts a regular expression (and not
/// a division).
fn regex_may_follow(previous: Option<&Tok>) -> bool {
    match previous {
        None => true,
        Some(Tok::Num(_) | Tok::Str(_) | Tok::Regex(..)) => false,
        Some(Tok::Ident(name)) => KEYWORDS.contains(&&**name) && !matches!(&**name, "this" | "true" | "false" | "null"),
        Some(Tok::Punct(p)) => !matches!(*p, ")" | "]" | "}" | "++" | "--"),
        Some(Tok::Eof) => false,
    }
}

// ── Syntax ───────────────────────────────────────────────────────────────

pub struct FuncDef {
    name: Option<Rc<str>>,
    params: Vec<Rc<str>>,
    body: Vec<Stmt>,
}

enum Expr {
    Lit(Value),
    Regex(Rc<str>, Rc<str>),
    Ident(Rc<str>),
    Array(Vec<Expr>),
    Object(Vec<(Rc<str>, Expr)>),
    Func(Rc<FuncDef>),
    Unary(&'static str, Box<Expr>),
    Update { increment: bool, prefix: bool, target: Box<Expr> },
    Binary(&'static str, Box<Expr>, Box<Expr>),
    /// `&&` (true) or `||` over a chain of operands (kept flat: real
    /// scripts chain hundreds of `||`).
    Logical(bool, Vec<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Assign(&'static str, Box<Expr>, Box<Expr>),
    Member(Box<Expr>, Rc<str>),
    Index(Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    New(Box<Expr>, Vec<Expr>),
    Seq(Vec<Expr>),
}

enum Stmt {
    Var(Vec<(Rc<str>, Option<Expr>)>),
    Func(Rc<FuncDef>),
    Expr(Expr),
    /// `if` and its `else if`s (kept flat: real scripts chain hundreds),
    /// and the last `else`.
    If(Vec<(Expr, Stmt)>, Option<Box<Stmt>>),
    For { init: Option<Box<Stmt>>, test: Option<Expr>, update: Option<Expr>, body: Box<Stmt> },
    /// `for (name in object)` (false) or `for (name of array)` (true).
    ForIn { name: Rc<str>, declared: bool, of: bool, object: Expr, body: Box<Stmt> },
    While(Expr, Box<Stmt>),
    DoWhile(Box<Stmt>, Expr),
    Return(Option<Expr>),
    Break,
    Continue,
    Throw(Expr),
    Try { body: Vec<Stmt>, catch: Option<(Option<Rc<str>>, Vec<Stmt>)>, finally: Option<Vec<Stmt>> },
    Switch(Expr, Vec<(Option<Expr>, Vec<Stmt>)>),
    Block(Vec<Stmt>),
    Empty,
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: u32,
}

impl Parser {
    fn peek(&self) -> &Tok {
        &self.tokens[self.at].tok
    }

    fn peek_at(&self, ahead: usize) -> &Tok {
        &self.tokens[(self.at + ahead).min(self.tokens.len() - 1)].tok
    }

    fn next(&mut self) -> Tok {
        let tok = self.tokens[self.at].tok.clone();
        if self.at + 1 < self.tokens.len() {
            self.at += 1;
        }
        tok
    }

    fn error<T>(&self, what: &str) -> Result<T> {
        let token = &self.tokens[self.at];
        let found = match &token.tok {
            Tok::Num(n) => number_text(*n),
            Tok::Str(s) => format!("{s:?}"),
            Tok::Ident(s) => s.to_string(),
            Tok::Punct(p) => p.to_string(),
            Tok::Regex(s, _) => format!("/{s}/"),
            Tok::Eof => "the end".into(),
        };
        Err(Error::Syntax(format!("line {}: {what}, found {found}", token.line)))
    }

    fn is_punct(&self, p: &str) -> bool {
        matches!(self.peek(), Tok::Punct(q) if *q == p)
    }

    fn is_word(&self, word: &str) -> bool {
        matches!(self.peek(), Tok::Ident(w) if &**w == word)
    }

    fn eat(&mut self, p: &str) -> bool {
        let found = self.is_punct(p);
        if found {
            self.next();
        }
        found
    }

    fn eat_word(&mut self, word: &str) -> bool {
        let found = self.is_word(word);
        if found {
            self.next();
        }
        found
    }

    fn expect(&mut self, p: &str) -> Result<()> {
        if self.eat(p) {
            Ok(())
        } else {
            self.error(&format!("expected {p}"))
        }
    }

    /// A name (not a keyword).
    fn name(&mut self) -> Result<Rc<str>> {
        match self.peek().clone() {
            Tok::Ident(name) if !KEYWORDS.contains(&&*name) => {
                self.next();
                Ok(name)
            }
            _ => self.error("expected a name"),
        }
    }

    /// The end of a statement: `;`, or a place JavaScript inserts one.
    fn semicolon(&mut self) -> Result<()> {
        if self.eat(";") || self.is_punct("}") || matches!(self.peek(), Tok::Eof) || self.tokens[self.at].newline_before {
            return Ok(());
        }
        self.error("expected ;")
    }

    fn nest(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > NESTING {
            return self.error("nested too deeply");
        }
        Ok(())
    }

    fn program(&mut self) -> Result<Vec<Stmt>> {
        let mut body = Vec::new();
        while !matches!(self.peek(), Tok::Eof) {
            body.push(self.statement()?);
        }
        Ok(body)
    }

    fn block(&mut self) -> Result<Vec<Stmt>> {
        self.expect("{")?;
        self.nest()?;
        let mut body = Vec::new();
        while !self.eat("}") {
            if matches!(self.peek(), Tok::Eof) {
                return self.error("expected }");
            }
            body.push(self.statement()?);
        }
        self.depth -= 1;
        Ok(body)
    }

    fn var_list(&mut self) -> Result<Vec<(Rc<str>, Option<Expr>)>> {
        let mut list = Vec::new();
        loop {
            let name = self.name()?;
            let value = if self.eat("=") { Some(self.assignment()?) } else { None };
            list.push((name, value));
            if !self.eat(",") {
                return Ok(list);
            }
        }
    }

    fn function(&mut self, named: bool) -> Result<Rc<FuncDef>> {
        let name = if named || matches!(self.peek(), Tok::Ident(_)) { Some(self.name()?) } else { None };
        self.expect("(")?;
        let mut params = Vec::new();
        if !self.eat(")") {
            loop {
                params.push(self.name()?);
                if self.eat(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        let body = self.block()?;
        Ok(Rc::new(FuncDef { name, params, body }))
    }

    fn statement(&mut self) -> Result<Stmt> {
        let word = match self.peek() {
            Tok::Ident(word) => word.clone(),
            Tok::Punct("{") => return Ok(Stmt::Block(self.block()?)),
            Tok::Punct(";") => {
                self.next();
                return Ok(Stmt::Empty);
            }
            _ => "".into(),
        };
        match &*word {
            "var" | "let" | "const" => {
                self.next();
                let list = self.var_list()?;
                self.semicolon()?;
                Ok(Stmt::Var(list))
            }
            "function" => {
                self.next();
                Ok(Stmt::Func(self.function(true)?))
            }
            "if" => {
                self.next();
                let mut branches = Vec::new();
                loop {
                    self.expect("(")?;
                    let test = self.expression()?;
                    self.expect(")")?;
                    branches.push((test, self.sub_statement()?));
                    if !self.eat_word("else") {
                        return Ok(Stmt::If(branches, None));
                    }
                    if !self.eat_word("if") {
                        return Ok(Stmt::If(branches, Some(Box::new(self.sub_statement()?))));
                    }
                }
            }
            "while" => {
                self.next();
                self.expect("(")?;
                let test = self.expression()?;
                self.expect(")")?;
                Ok(Stmt::While(test, Box::new(self.sub_statement()?)))
            }
            "do" => {
                self.next();
                let body = self.sub_statement()?;
                if !self.eat_word("while") {
                    return self.error("expected while");
                }
                self.expect("(")?;
                let test = self.expression()?;
                self.expect(")")?;
                self.eat(";");
                Ok(Stmt::DoWhile(Box::new(body), test))
            }
            "for" => {
                self.next();
                self.for_statement()
            }
            "return" => {
                self.next();
                let value = if self.is_punct(";") || self.is_punct("}") || matches!(self.peek(), Tok::Eof) || self.tokens[self.at].newline_before {
                    None
                } else {
                    Some(self.expression()?)
                };
                self.semicolon()?;
                Ok(Stmt::Return(value))
            }
            "break" | "continue" => {
                self.next();
                self.semicolon()?;
                Ok(if &*word == "break" { Stmt::Break } else { Stmt::Continue })
            }
            "throw" => {
                self.next();
                let value = self.expression()?;
                self.semicolon()?;
                Ok(Stmt::Throw(value))
            }
            "try" => {
                self.next();
                let body = self.block()?;
                let catch = if self.eat_word("catch") {
                    let name = if self.eat("(") {
                        let name = self.name()?;
                        self.expect(")")?;
                        Some(name)
                    } else {
                        None
                    };
                    Some((name, self.block()?))
                } else {
                    None
                };
                let finally = if self.eat_word("finally") { Some(self.block()?) } else { None };
                if catch.is_none() && finally.is_none() {
                    return self.error("expected catch or finally");
                }
                Ok(Stmt::Try { body, catch, finally })
            }
            "switch" => {
                self.next();
                self.expect("(")?;
                let value = self.expression()?;
                self.expect(")")?;
                self.expect("{")?;
                self.nest()?;
                let mut cases = Vec::new();
                while !self.eat("}") {
                    let test = if self.eat_word("case") {
                        Some(self.expression()?)
                    } else if self.eat_word("default") {
                        None
                    } else {
                        return self.error("expected case");
                    };
                    self.expect(":")?;
                    let mut body = Vec::new();
                    while !(self.is_word("case") || self.is_word("default") || self.is_punct("}")) {
                        if matches!(self.peek(), Tok::Eof) {
                            return self.error("expected }");
                        }
                        body.push(self.statement()?);
                    }
                    cases.push((test, body));
                }
                self.depth -= 1;
                Ok(Stmt::Switch(value, cases))
            }
            _ => {
                let expr = self.expression()?;
                self.semicolon()?;
                Ok(Stmt::Expr(expr))
            }
        }
    }

    fn sub_statement(&mut self) -> Result<Stmt> {
        self.nest()?;
        let statement = self.statement()?;
        self.depth -= 1;
        Ok(statement)
    }

    fn for_statement(&mut self) -> Result<Stmt> {
        self.expect("(")?;
        // for ([var] name in|of object)
        let declared = matches!(self.peek(), Tok::Ident(w) if matches!(&**w, "var" | "let" | "const"));
        let skip = usize::from(declared);
        if let (Tok::Ident(name), Tok::Ident(word)) = (self.peek_at(skip).clone(), self.peek_at(skip + 1).clone()) {
            if matches!(&*word, "in" | "of") && !KEYWORDS.contains(&&*name) {
                self.at += skip + 2;
                let object = self.expression()?;
                self.expect(")")?;
                let body = Box::new(self.sub_statement()?);
                return Ok(Stmt::ForIn { name, declared, of: &*word == "of", object, body });
            }
        }
        let init = if self.eat(";") {
            None
        } else {
            let init = if declared {
                self.next();
                Stmt::Var(self.var_list()?)
            } else {
                Stmt::Expr(self.expression()?)
            };
            self.expect(";")?;
            Some(Box::new(init))
        };
        let test = if self.is_punct(";") { None } else { Some(self.expression()?) };
        self.expect(";")?;
        let update = if self.is_punct(")") { None } else { Some(self.expression()?) };
        self.expect(")")?;
        let body = Box::new(self.sub_statement()?);
        Ok(Stmt::For { init, test, update, body })
    }

    fn expression(&mut self) -> Result<Expr> {
        let first = self.assignment()?;
        if !self.is_punct(",") {
            return Ok(first);
        }
        let mut all = vec![first];
        while self.eat(",") {
            all.push(self.assignment()?);
        }
        Ok(Expr::Seq(all))
    }

    fn assignment(&mut self) -> Result<Expr> {
        self.nest()?;
        let left = self.conditional()?;
        const OPS: &[&str] = &["=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=", ">>>="];
        let result = match self.peek() {
            Tok::Punct(op) if OPS.contains(op) => {
                let op = *op;
                if !matches!(left, Expr::Ident(_) | Expr::Member(..) | Expr::Index(..)) {
                    return self.error("cannot assign to this");
                }
                self.next();
                let right = self.assignment()?;
                Expr::Assign(op, Box::new(left), Box::new(right))
            }
            _ => left,
        };
        self.depth -= 1;
        Ok(result)
    }

    fn conditional(&mut self) -> Result<Expr> {
        let test = self.binary(1)?;
        if !self.eat("?") {
            return Ok(test);
        }
        let then = self.assignment()?;
        self.expect(":")?;
        let otherwise = self.assignment()?;
        Ok(Expr::Cond(Box::new(test), Box::new(then), Box::new(otherwise)))
    }

    fn binary_op(&self) -> Option<(&'static str, u8)> {
        let op: &'static str = match self.peek() {
            Tok::Punct(p) => p,
            Tok::Ident(w) if &**w == "in" => "in",
            _ => return None,
        };
        let precedence = match op {
            "||" => 1,
            "&&" => 2,
            "|" => 3,
            "^" => 4,
            "&" => 5,
            "==" | "!=" | "===" | "!==" => 6,
            "<" | ">" | "<=" | ">=" | "in" => 7,
            "<<" | ">>" | ">>>" => 8,
            "+" | "-" => 9,
            "*" | "/" | "%" => 10,
            _ => return None,
        };
        Some((op, precedence))
    }

    fn binary(&mut self, min: u8) -> Result<Expr> {
        let mut left = self.unary()?;
        while let Some((op, precedence)) = self.binary_op() {
            if precedence < min {
                break;
            }
            self.next();
            let right = self.binary(precedence + 1)?;
            left = match (op, left) {
                ("&&" | "||", Expr::Logical(and, mut all)) if and == (op == "&&") => {
                    all.push(right);
                    Expr::Logical(and, all)
                }
                ("&&" | "||", left) => Expr::Logical(op == "&&", vec![left, right]),
                (_, left) => Expr::Binary(op, Box::new(left), Box::new(right)),
            };
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr> {
        let op: Option<&'static str> = match self.peek() {
            Tok::Punct(p) if matches!(*p, "!" | "-" | "+" | "~") => Some(p),
            Tok::Ident(w) if &**w == "typeof" => Some("typeof"),
            Tok::Ident(w) if &**w == "void" => Some("void"),
            Tok::Ident(w) if &**w == "delete" => Some("delete"),
            _ => None,
        };
        if let Some(op) = op {
            self.next();
            self.nest()?;
            let operand = self.unary()?;
            self.depth -= 1;
            return Ok(Expr::Unary(op, Box::new(operand)));
        }
        if self.is_punct("++") || self.is_punct("--") {
            let increment = self.is_punct("++");
            self.next();
            let target = self.unary()?;
            if !matches!(target, Expr::Ident(_) | Expr::Member(..) | Expr::Index(..)) {
                return self.error("cannot update this");
            }
            return Ok(Expr::Update { increment, prefix: true, target: Box::new(target) });
        }
        let expr = self.call_member()?;
        if (self.is_punct("++") || self.is_punct("--")) && !self.tokens[self.at].newline_before {
            if !matches!(expr, Expr::Ident(_) | Expr::Member(..) | Expr::Index(..)) {
                return self.error("cannot update this");
            }
            let increment = self.is_punct("++");
            self.next();
            return Ok(Expr::Update { increment, prefix: false, target: Box::new(expr) });
        }
        Ok(expr)
    }

    fn arguments(&mut self) -> Result<Vec<Expr>> {
        let mut args = Vec::new();
        if self.eat(")") {
            return Ok(args);
        }
        loop {
            args.push(self.assignment()?);
            if self.eat(")") {
                return Ok(args);
            }
            self.expect(",")?;
        }
    }

    fn property_name(&mut self) -> Result<Rc<str>> {
        match self.next() {
            Tok::Ident(name) => Ok(name),
            _ => {
                self.at -= 1;
                self.error("expected a property name")
            }
        }
    }

    fn call_member(&mut self) -> Result<Expr> {
        let mut expr = if self.eat_word("new") {
            let mut callee = self.primary()?;
            loop {
                if self.eat(".") {
                    callee = Expr::Member(Box::new(callee), self.property_name()?);
                } else if self.eat("[") {
                    let key = self.expression()?;
                    self.expect("]")?;
                    callee = Expr::Index(Box::new(callee), Box::new(key));
                } else {
                    break;
                }
            }
            let args = if self.eat("(") { self.arguments()? } else { Vec::new() };
            Expr::New(Box::new(callee), args)
        } else {
            self.primary()?
        };
        loop {
            if self.eat(".") {
                expr = Expr::Member(Box::new(expr), self.property_name()?);
            } else if self.eat("[") {
                let key = self.expression()?;
                self.expect("]")?;
                expr = Expr::Index(Box::new(expr), Box::new(key));
            } else if self.eat("(") {
                expr = Expr::Call(Box::new(expr), self.arguments()?);
            } else {
                return Ok(expr);
            }
        }
    }

    fn primary(&mut self) -> Result<Expr> {
        match self.next() {
            Tok::Num(n) => Ok(Expr::Lit(Value::Num(n))),
            Tok::Str(s) => Ok(Expr::Lit(Value::Str(s))),
            Tok::Regex(source, flags) => {
                // Checked now: a pattern the matcher cannot take is a
                // syntax error of the script.
                Regex::new(&source, &flags).map_err(Error::Syntax)?;
                Ok(Expr::Regex(source, flags))
            }
            Tok::Ident(word) => match &*word {
                "true" => Ok(Expr::Lit(Value::Bool(true))),
                "false" => Ok(Expr::Lit(Value::Bool(false))),
                "null" => Ok(Expr::Lit(Value::Null)),
                "this" => Ok(Expr::Lit(Value::Undefined)),
                "function" => Ok(Expr::Func(self.function(false)?)),
                w if KEYWORDS.contains(&w) => {
                    self.at -= 1;
                    self.error("unexpected keyword")
                }
                _ => Ok(Expr::Ident(word)),
            },
            Tok::Punct("(") => {
                self.nest()?;
                let expr = self.expression()?;
                self.expect(")")?;
                self.depth -= 1;
                Ok(expr)
            }
            Tok::Punct("[") => {
                self.nest()?;
                let mut items = Vec::new();
                while !self.eat("]") {
                    if self.is_punct(",") {
                        self.next();
                        items.push(Expr::Lit(Value::Undefined));
                        continue;
                    }
                    items.push(self.assignment()?);
                    if !self.is_punct("]") {
                        self.expect(",")?;
                    }
                }
                self.depth -= 1;
                Ok(Expr::Array(items))
            }
            Tok::Punct("{") => {
                self.nest()?;
                let mut props = Vec::new();
                while !self.eat("}") {
                    let key: Rc<str> = match self.next() {
                        Tok::Ident(name) | Tok::Str(name) => name,
                        Tok::Num(n) => number_text(n).into(),
                        _ => {
                            self.at -= 1;
                            return self.error("expected a property name");
                        }
                    };
                    self.expect(":")?;
                    props.push((key, self.assignment()?));
                    if !self.is_punct("}") {
                        self.expect(",")?;
                    }
                }
                self.depth -= 1;
                Ok(Expr::Object(props))
            }
            _ => {
                self.at -= 1;
                self.error("unexpected token")
            }
        }
    }
}

// ── Evaluation ───────────────────────────────────────────────────────────

struct Scope {
    vars: RefCell<BTreeMap<Rc<str>, Value>>,
    parent: Option<Env>,
}

type Env = Rc<Scope>;

pub struct Closure {
    def: Rc<FuncDef>,
    env: Env,
}

enum Flow {
    Normal,
    Return(Value),
    Break,
    Continue,
}

/// Functions the host gives the script (the PAC helpers).
pub trait Natives {
    fn names(&self) -> &[&'static str];
    /// Call `name`; an `Err` is thrown into the script.
    fn call(&self, name: &str, args: &[Value]) -> core::result::Result<Value, String>;
}

/// The built-in functions and objects (beside the host's).
const BUILT_INS: &[&str] = &["parseInt", "parseFloat", "isNaN", "isFinite", "String", "Number", "Boolean", "RegExp", "Array", "Object"];
const MATH: &[&str] = &["floor", "ceil", "round", "abs", "max", "min", "random", "pow", "sqrt"];

/// A script, run: its functions and variables, to call its functions.
pub struct Interpreter<'n> {
    natives: &'n dyn Natives,
    global: Env,
    /// Every scope made, emptied when the interpreter goes (closures and
    /// their scopes refer to each other).
    scopes: RefCell<Vec<Env>>,
    steps: Cell<u64>,
    depth: Cell<u32>,
    /// Kept alive while it runs: the script's syntax.
    _program: Vec<Rc<Vec<Stmt>>>,
}

impl Drop for Interpreter<'_> {
    fn drop(&mut self) {
        for scope in self.scopes.borrow().iter() {
            scope.vars.borrow_mut().clear();
        }
    }
}

fn param(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Undefined)
}

impl<'n> Interpreter<'n> {
    /// Parse `source` and run its top level.
    pub fn new(source: &str, natives: &'n dyn Natives) -> Result<Self> {
        let tokens = lex(source)?;
        let program = Rc::new(Parser { tokens, at: 0, depth: 0 }.program()?);
        let global = Rc::new(Scope { vars: RefCell::new(BTreeMap::new()), parent: None });
        {
            let mut vars = global.vars.borrow_mut();
            for name in natives.names().iter().chain(BUILT_INS) {
                vars.insert((*name).into(), Value::Native((*name).into()));
            }
            let math = MATH.iter().map(|name| (Rc::from(*name), Value::Native(format!("Math.{name}").into()))).collect();
            vars.insert("Math".into(), Value::Object(Rc::new(RefCell::new(math))));
            vars.insert("undefined".into(), Value::Undefined);
            vars.insert("NaN".into(), Value::Num(f64::NAN));
            vars.insert("Infinity".into(), Value::Num(f64::INFINITY));
        }
        let interpreter = Interpreter {
            natives,
            global: global.clone(),
            scopes: RefCell::new(vec![global.clone()]),
            steps: Cell::new(0),
            depth: Cell::new(0),
            _program: vec![program.clone()],
        };
        interpreter.hoist(&global, &program);
        match interpreter.run_body(&global, &program)? {
            Flow::Normal => {}
            _ => return Err(Error::Syntax("return, break or continue outside a function".into())),
        }
        Ok(interpreter)
    }

    /// A global variable or function.
    pub fn global(&self, name: &str) -> Option<Value> {
        self.global.vars.borrow().get(name).cloned()
    }

    /// Call the global function `name`.
    pub fn call_global(&self, name: &str, args: Vec<Value>) -> Result<Value> {
        let Some(function) = self.global(name) else {
            return thrown(format!("ReferenceError: {name} is not defined"));
        };
        self.steps.set(0);
        self.call(&function, args)
    }

    fn tick(&self) -> Result<()> {
        let steps = self.steps.get() + 1;
        self.steps.set(steps);
        if steps > STEP_BUDGET {
            return Err(Error::Budget);
        }
        Ok(())
    }

    fn scope(&self, parent: &Env) -> Env {
        let scope = Rc::new(Scope { vars: RefCell::new(BTreeMap::new()), parent: Some(parent.clone()) });
        self.scopes.borrow_mut().push(scope.clone());
        scope
    }

    /// Declare a body's `var`s and functions before it runs.
    fn hoist(&self, env: &Env, body: &[Stmt]) {
        for statement in body {
            match statement {
                Stmt::Var(list) => {
                    let mut vars = env.vars.borrow_mut();
                    for (name, _) in list {
                        vars.entry(name.clone()).or_insert(Value::Undefined);
                    }
                }
                Stmt::Func(def) => {
                    let closure = Value::Func(Rc::new(Closure { def: def.clone(), env: env.clone() }));
                    env.vars.borrow_mut().insert(def.name.clone().unwrap_or_else(|| "".into()), closure);
                }
                Stmt::If(branches, otherwise) => {
                    for (_, then) in branches {
                        self.hoist(env, core::slice::from_ref(then));
                    }
                    if let Some(otherwise) = otherwise {
                        self.hoist(env, core::slice::from_ref(otherwise));
                    }
                }
                Stmt::For { init, body, .. } => {
                    if let Some(init) = init {
                        self.hoist(env, core::slice::from_ref(init));
                    }
                    self.hoist(env, core::slice::from_ref(body));
                }
                Stmt::ForIn { name, declared, body, .. } => {
                    if *declared {
                        env.vars.borrow_mut().entry(name.clone()).or_insert(Value::Undefined);
                    }
                    self.hoist(env, core::slice::from_ref(body));
                }
                Stmt::While(_, body) | Stmt::DoWhile(body, _) => self.hoist(env, core::slice::from_ref(body)),
                Stmt::Block(body) => self.hoist(env, body),
                Stmt::Try { body, catch, finally } => {
                    self.hoist(env, body);
                    if let Some((_, body)) = catch {
                        self.hoist(env, body);
                    }
                    if let Some(body) = finally {
                        self.hoist(env, body);
                    }
                }
                Stmt::Switch(_, cases) => {
                    for (_, body) in cases {
                        self.hoist(env, body);
                    }
                }
                _ => {}
            }
        }
    }

    fn lookup(&self, env: &Env, name: &str) -> Option<Value> {
        let mut scope = Some(env);
        while let Some(s) = scope {
            if let Some(value) = s.vars.borrow().get(name) {
                return Some(value.clone());
            }
            scope = s.parent.as_ref();
        }
        None
    }

    fn assign(&self, env: &Env, name: &Rc<str>, value: Value) {
        let mut scope = Some(env);
        while let Some(s) = scope {
            if let Some(slot) = s.vars.borrow_mut().get_mut(name) {
                *slot = value;
                return;
            }
            scope = s.parent.as_ref();
        }
        // Undeclared: a global, as in sloppy mode.
        self.global.vars.borrow_mut().insert(name.clone(), value);
    }

    fn run_body(&self, env: &Env, body: &[Stmt]) -> Result<Flow> {
        for statement in body {
            match self.exec(env, statement)? {
                Flow::Normal => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Normal)
    }

    fn exec(&self, env: &Env, statement: &Stmt) -> Result<Flow> {
        self.tick()?;
        Ok(match statement {
            Stmt::Var(list) => {
                for (name, value) in list {
                    if let Some(value) = value {
                        let value = self.eval(env, value)?;
                        env.vars.borrow_mut().insert(name.clone(), value);
                    }
                }
                Flow::Normal
            }
            Stmt::Func(_) | Stmt::Empty => Flow::Normal,
            Stmt::Expr(expr) => {
                self.eval(env, expr)?;
                Flow::Normal
            }
            Stmt::If(branches, otherwise) => {
                let mut taken = None;
                for (test, then) in branches {
                    if self.eval(env, test)?.truthy() {
                        taken = Some(then);
                        break;
                    }
                }
                match taken.or(otherwise.as_deref()) {
                    Some(statement) => self.exec(env, statement)?,
                    None => Flow::Normal,
                }
            }
            Stmt::For { init, test, update, body } => {
                if let Some(init) = init {
                    self.exec(env, init)?;
                }
                loop {
                    if let Some(test) = test {
                        if !self.eval(env, test)?.truthy() {
                            break;
                        }
                    }
                    match self.exec(env, body)? {
                        Flow::Break => break,
                        Flow::Return(value) => return Ok(Flow::Return(value)),
                        _ => {}
                    }
                    if let Some(update) = update {
                        self.eval(env, update)?;
                    }
                    self.tick()?;
                }
                Flow::Normal
            }
            Stmt::ForIn { name, declared, of, object, body } => {
                let object = self.eval(env, object)?;
                let items: Vec<Value> = match (&object, of) {
                    (Value::Array(items), true) => items.borrow().clone(),
                    (Value::Array(items), false) => (0..items.borrow().len()).map(|i| Value::from(i.to_string())).collect(),
                    (Value::Object(props), false) => props.borrow().iter().map(|(k, _)| Value::Str(k.clone())).collect(),
                    (Value::Str(s), true) => s.chars().map(|c| Value::from(c.to_string())).collect(),
                    (Value::Str(s), false) => (0..s.chars().count()).map(|i| Value::from(i.to_string())).collect(),
                    (Value::Undefined | Value::Null, false) => Vec::new(),
                    _ => return thrown(format!("TypeError: {} is not iterable", object.to_text())),
                };
                for item in items {
                    if *declared {
                        env.vars.borrow_mut().insert(name.clone(), item);
                    } else {
                        self.assign(env, name, item);
                    }
                    match self.exec(env, body)? {
                        Flow::Break => break,
                        Flow::Return(value) => return Ok(Flow::Return(value)),
                        _ => {}
                    }
                }
                Flow::Normal
            }
            Stmt::While(test, body) => {
                while self.eval(env, test)?.truthy() {
                    match self.exec(env, body)? {
                        Flow::Break => break,
                        Flow::Return(value) => return Ok(Flow::Return(value)),
                        _ => {}
                    }
                }
                Flow::Normal
            }
            Stmt::DoWhile(body, test) => {
                loop {
                    match self.exec(env, body)? {
                        Flow::Break => break,
                        Flow::Return(value) => return Ok(Flow::Return(value)),
                        _ => {}
                    }
                    if !self.eval(env, test)?.truthy() {
                        break;
                    }
                }
                Flow::Normal
            }
            Stmt::Return(value) => Flow::Return(match value {
                Some(value) => self.eval(env, value)?,
                None => Value::Undefined,
            }),
            Stmt::Break => Flow::Break,
            Stmt::Continue => Flow::Continue,
            Stmt::Throw(value) => return thrown(self.eval(env, value)?.to_text()),
            Stmt::Try { body, catch, finally } => {
                let mut result = self.run_body(env, body);
                if let (Err(Error::Thrown(message)), Some((name, handler))) = (&result, catch) {
                    if let Some(name) = name {
                        env.vars.borrow_mut().insert(name.clone(), Value::from(message.as_str()));
                    }
                    result = self.run_body(env, handler);
                }
                if let Some(finally) = finally {
                    if result.as_ref().is_err_and(|e| *e == Error::Budget) {
                        return result;
                    }
                    match self.run_body(env, finally)? {
                        Flow::Normal => {}
                        other => return Ok(other),
                    }
                }
                result?
            }
            Stmt::Switch(value, cases) => {
                let value = self.eval(env, value)?;
                let mut start = None;
                for (i, (test, _)) in cases.iter().enumerate() {
                    if let Some(test) = test {
                        if strict_equals(&value, &self.eval(env, test)?) {
                            start = Some(i);
                            break;
                        }
                    }
                }
                let start = start.or_else(|| cases.iter().position(|(test, _)| test.is_none()));
                if let Some(start) = start {
                    for (_, body) in &cases[start..] {
                        match self.run_body(env, body)? {
                            Flow::Normal => {}
                            Flow::Break => break,
                            other => return Ok(other),
                        }
                    }
                }
                Flow::Normal
            }
            Stmt::Block(body) => self.run_body(env, body)?,
        })
    }

    fn call(&self, function: &Value, args: Vec<Value>) -> Result<Value> {
        match function {
            Value::Func(closure) => {
                let depth = self.depth.get();
                if depth >= CALL_DEPTH {
                    return Err(Error::Budget);
                }
                self.depth.set(depth + 1);
                let env = self.scope(&closure.env);
                {
                    let mut vars = env.vars.borrow_mut();
                    for (i, name) in closure.def.params.iter().enumerate() {
                        vars.insert(name.clone(), param(&args, i));
                    }
                    vars.insert("arguments".into(), Value::Array(Rc::new(RefCell::new(args))));
                }
                self.hoist(&env, &closure.def.body);
                let result = self.run_body(&env, &closure.def.body);
                self.depth.set(depth);
                Ok(match result? {
                    Flow::Return(value) => value,
                    _ => Value::Undefined,
                })
            }
            Value::Native(name) => self.native(name, &args),
            other => thrown(format!("TypeError: {} is not a function", other.to_text())),
        }
    }

    fn native(&self, name: &str, args: &[Value]) -> Result<Value> {
        let arg = |i: usize| param(args, i);
        let number = |i: usize| arg(i).to_number();
        Ok(match name {
            "parseInt" => {
                let text = arg(0).to_text();
                let text = text.trim();
                let (sign, mut digits) = match text.as_bytes().first() {
                    Some(b'-') => (-1.0, &text[1..]),
                    Some(b'+') => (1.0, &text[1..]),
                    _ => (1.0, text),
                };
                let mut radix = to_int32(number(1));
                if (radix == 0 || radix == 16) && (digits.starts_with("0x") || digits.starts_with("0X")) {
                    digits = &digits[2..];
                    radix = 16;
                }
                let radix = if radix == 0 { 10 } else { radix as u32 };
                if !(2..=36).contains(&radix) {
                    return Ok(Value::Num(f64::NAN));
                }
                let valid: String = digits.chars().take_while(|c| c.is_digit(radix)).collect();
                if valid.is_empty() {
                    Value::Num(f64::NAN)
                } else {
                    Value::Num(sign * valid.chars().fold(0.0, |n, c| n * radix as f64 + c.to_digit(radix).unwrap() as f64))
                }
            }
            "parseFloat" => {
                let text = arg(0).to_text();
                let text = text.trim_start();
                // The longest start of the text that is a number.
                let mut best = f64::NAN;
                for (i, _) in text.char_indices().skip(1).chain(core::iter::once((text.len(), ' '))) {
                    let head = &text[..i];
                    if head.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-')) {
                        if let Ok(n) = head.parse::<f64>() {
                            best = n;
                        }
                    }
                }
                Value::Num(best)
            }
            "isNaN" => Value::Bool(number(0).is_nan()),
            "isFinite" => Value::Bool(number(0).is_finite()),
            "String" => Value::from(if args.is_empty() { String::new() } else { arg(0).to_text() }),
            "Number" => Value::Num(if args.is_empty() { 0.0 } else { number(0) }),
            "Boolean" => Value::Bool(arg(0).truthy()),
            "RegExp" => {
                let source = match arg(0) {
                    Value::Regex(regex) => regex.source.clone(),
                    Value::Undefined => String::new(),
                    other => other.to_text(),
                };
                let flags = if matches!(arg(1), Value::Undefined) { String::new() } else { arg(1).to_text() };
                Value::Regex(Rc::new(Regex::new(&source, &flags).map_err(|e| Error::Thrown(format!("SyntaxError: {e}")))?))
            }
            "Array" => {
                if let [Value::Num(n)] = args {
                    Value::Array(Rc::new(RefCell::new(vec![Value::Undefined; (*n as usize).min(1 << 16)])))
                } else {
                    Value::Array(Rc::new(RefCell::new(args.to_vec())))
                }
            }
            "Object" => Value::Object(Rc::new(RefCell::new(Vec::new()))),
            "Math.floor" => Value::Num(number(0).floor()),
            "Math.ceil" => Value::Num(number(0).ceil()),
            "Math.round" => Value::Num((number(0) + 0.5).floor()),
            "Math.abs" => {
                let n = number(0);
                Value::Num(if n < 0.0 { -n } else { n })
            }
            "Math.pow" => Value::Num(number(0).powf(number(1))),
            "Math.sqrt" => Value::Num(number(0).sqrt()),
            "Math.max" | "Math.min" => {
                let max = name == "Math.max";
                let mut best = if max { f64::NEG_INFINITY } else { f64::INFINITY };
                for value in args {
                    let n = value.to_number();
                    if n.is_nan() {
                        return Ok(Value::Num(f64::NAN));
                    }
                    if (max && n > best) || (!max && n < best) {
                        best = n;
                    }
                }
                Value::Num(best)
            }
            "Math.random" => {
                // Scripts use it to spread clients over proxies; any
                // number in [0, 1) will do.
                let seed = self.steps.get().wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                Value::Num((seed >> 11) as f64 / (1u64 << 53) as f64)
            }
            _ => match self.natives.call(name, args) {
                Ok(value) => value,
                Err(message) => return thrown(message),
            },
        })
    }

    fn get(&self, object: &Value, key: &str) -> Result<Value> {
        Ok(match object {
            Value::Str(s) => match key {
                "length" => Value::Num(s.chars().count() as f64),
                _ => match key.parse::<usize>() {
                    Ok(i) => s.chars().nth(i).map_or(Value::Undefined, |c| Value::from(c.to_string())),
                    Err(_) => Value::Undefined,
                },
            },
            Value::Array(items) => match key {
                "length" => Value::Num(items.borrow().len() as f64),
                _ => match key.parse::<usize>() {
                    Ok(i) => items.borrow().get(i).cloned().unwrap_or(Value::Undefined),
                    Err(_) => Value::Undefined,
                },
            },
            Value::Object(props) => props.borrow().iter().find(|(k, _)| &**k == key).map_or(Value::Undefined, |(_, v)| v.clone()),
            Value::Regex(regex) => match key {
                "source" => Value::from(regex.source.as_str()),
                "global" => Value::Bool(regex.flags.contains('g')),
                "ignoreCase" => Value::Bool(regex.flags.contains('i')),
                _ => Value::Undefined,
            },
            Value::Undefined | Value::Null => return thrown(format!("TypeError: cannot read property '{key}' of {}", object.to_text())),
            _ => Value::Undefined,
        })
    }

    fn set(&self, object: &Value, key: &str, value: Value) -> Result<()> {
        match object {
            Value::Array(items) => {
                let mut items = items.borrow_mut();
                if key == "length" {
                    let length = value.to_number();
                    if length >= 0.0 && length <= (1 << 20) as f64 {
                        items.resize(length as usize, Value::Undefined);
                    }
                } else if let Ok(i) = key.parse::<usize>() {
                    if i >= 1 << 20 {
                        return thrown("RangeError: array too long");
                    }
                    if i >= items.len() {
                        items.resize(i + 1, Value::Undefined);
                    }
                    items[i] = value;
                }
            }
            Value::Object(props) => {
                let mut props = props.borrow_mut();
                match props.iter_mut().find(|(k, _)| &**k == key) {
                    Some((_, slot)) => *slot = value,
                    None => props.push((key.into(), value)),
                }
            }
            Value::Undefined | Value::Null => return thrown(format!("TypeError: cannot set property '{key}' of {}", object.to_text())),
            _ => {}
        }
        Ok(())
    }

    /// A property's key, from `object[key]`.
    fn key(&self, value: &Value) -> String {
        value.to_text()
    }

    fn store(&self, env: &Env, target: &Expr, value: Value) -> Result<()> {
        match target {
            Expr::Ident(name) => {
                self.assign(env, name, value);
                Ok(())
            }
            Expr::Member(object, key) => {
                let object = self.eval(env, object)?;
                self.set(&object, key, value)
            }
            Expr::Index(object, key) => {
                let object = self.eval(env, object)?;
                let key = self.eval(env, key)?;
                self.set(&object, &self.key(&key), value)
            }
            _ => thrown("SyntaxError: cannot assign to this"),
        }
    }

    fn binary(&self, op: &str, a: Value, b: Value) -> Result<Value> {
        Ok(match op {
            "+" => {
                let (a, b) = (primitive(&a), primitive(&b));
                if matches!(a, Value::Str(_)) || matches!(b, Value::Str(_)) {
                    Value::from(a.to_text() + &b.to_text())
                } else {
                    Value::Num(a.to_number() + b.to_number())
                }
            }
            "-" => Value::Num(a.to_number() - b.to_number()),
            "*" => Value::Num(a.to_number() * b.to_number()),
            "/" => Value::Num(a.to_number() / b.to_number()),
            "%" => Value::Num(a.to_number() % b.to_number()),
            "==" => Value::Bool(loose_equals(&a, &b)),
            "!=" => Value::Bool(!loose_equals(&a, &b)),
            "===" => Value::Bool(strict_equals(&a, &b)),
            "!==" => Value::Bool(!strict_equals(&a, &b)),
            "<" | ">" | "<=" | ">=" => {
                let (a, b) = (primitive(&a), primitive(&b));
                let order = if let (Value::Str(x), Value::Str(y)) = (&a, &b) {
                    Some(x.cmp(y))
                } else {
                    a.to_number().partial_cmp(&b.to_number())
                };
                let Some(order) = order else {
                    return Ok(Value::Bool(false));
                };
                Value::Bool(match op {
                    "<" => order.is_lt(),
                    ">" => order.is_gt(),
                    "<=" => order.is_le(),
                    _ => order.is_ge(),
                })
            }
            "&" => Value::Num((to_int32(a.to_number()) & to_int32(b.to_number())) as f64),
            "|" => Value::Num((to_int32(a.to_number()) | to_int32(b.to_number())) as f64),
            "^" => Value::Num((to_int32(a.to_number()) ^ to_int32(b.to_number())) as f64),
            "<<" => Value::Num(to_int32(a.to_number()).wrapping_shl(to_int32(b.to_number()) as u32 & 31) as f64),
            ">>" => Value::Num(to_int32(a.to_number()).wrapping_shr(to_int32(b.to_number()) as u32 & 31) as f64),
            ">>>" => Value::Num(((to_int32(a.to_number()) as u32) >> (to_int32(b.to_number()) as u32 & 31)) as f64),
            "in" => {
                let key = self.key(&a);
                Value::Bool(match &b {
                    Value::Object(props) => props.borrow().iter().any(|(k, _)| **k == *key),
                    Value::Array(items) => key == "length" || key.parse::<usize>().is_ok_and(|i| i < items.borrow().len()),
                    _ => return thrown("TypeError: 'in' needs an object"),
                })
            }
            _ => return thrown(format!("SyntaxError: operator {op}")),
        })
    }

    fn eval(&self, env: &Env, expr: &Expr) -> Result<Value> {
        self.tick()?;
        Ok(match expr {
            Expr::Lit(value) => value.clone(),
            Expr::Regex(source, flags) => Value::Regex(Rc::new(Regex::new(source, flags).map_err(Error::Syntax)?)),
            Expr::Ident(name) => match self.lookup(env, name) {
                Some(value) => value,
                None => return thrown(format!("ReferenceError: {name} is not defined")),
            },
            Expr::Array(items) => {
                let mut values = Vec::with_capacity(items.len());
                for item in items {
                    values.push(self.eval(env, item)?);
                }
                Value::Array(Rc::new(RefCell::new(values)))
            }
            Expr::Object(props) => {
                let mut values = Vec::with_capacity(props.len());
                for (key, value) in props {
                    let value = self.eval(env, value)?;
                    match values.iter_mut().find(|(k, _): &&mut (Rc<str>, Value)| *k == *key) {
                        Some((_, slot)) => *slot = value,
                        None => values.push((key.clone(), value)),
                    }
                }
                Value::Object(Rc::new(RefCell::new(values)))
            }
            Expr::Func(def) => {
                let closure = Rc::new(Closure { def: def.clone(), env: env.clone() });
                Value::Func(closure)
            }
            Expr::Unary(op, operand) => {
                if *op == "typeof" {
                    if let Expr::Ident(name) = &**operand {
                        return Ok(Value::from(self.lookup(env, name).map_or("undefined", |v| v.type_name())));
                    }
                    return Ok(Value::from(self.eval(env, operand)?.type_name()));
                }
                if *op == "delete" {
                    return Ok(Value::Bool(match &**operand {
                        Expr::Member(object, key) => self.delete(&self.eval(env, object)?, key),
                        Expr::Index(object, key) => {
                            let object = self.eval(env, object)?;
                            let key = self.eval(env, key)?;
                            self.delete(&object, &self.key(&key))
                        }
                        _ => true,
                    }));
                }
                let value = self.eval(env, operand)?;
                match *op {
                    "!" => Value::Bool(!value.truthy()),
                    "-" => Value::Num(-value.to_number()),
                    "+" => Value::Num(value.to_number()),
                    "~" => Value::Num(!to_int32(value.to_number()) as f64),
                    _ => Value::Undefined,
                }
            }
            Expr::Update { increment, prefix, target } => {
                let old = self.eval(env, target)?.to_number();
                let new = if *increment { old + 1.0 } else { old - 1.0 };
                self.store(env, target, Value::Num(new))?;
                Value::Num(if *prefix { new } else { old })
            }
            Expr::Binary(op, a, b) => {
                let a = self.eval(env, a)?;
                let b = self.eval(env, b)?;
                self.binary(op, a, b)?
            }
            Expr::Logical(and, all) => {
                let mut value = Value::Undefined;
                for operand in all {
                    value = self.eval(env, operand)?;
                    if value.truthy() != *and {
                        break;
                    }
                }
                value
            }
            Expr::Cond(test, then, otherwise) => {
                if self.eval(env, test)?.truthy() {
                    self.eval(env, then)?
                } else {
                    self.eval(env, otherwise)?
                }
            }
            Expr::Assign(op, target, value) => {
                let value = if *op == "=" {
                    self.eval(env, value)?
                } else {
                    let old = self.eval(env, target)?;
                    let value = self.eval(env, value)?;
                    self.binary(&op[..op.len() - 1], old, value)?
                };
                self.store(env, target, value.clone())?;
                value
            }
            Expr::Member(object, key) => {
                let object = self.eval(env, object)?;
                self.get(&object, key)?
            }
            Expr::Index(object, key) => {
                let object = self.eval(env, object)?;
                let key = self.eval(env, key)?;
                self.get(&object, &self.key(&key))?
            }
            Expr::Call(callee, args) => {
                // A method: the object's own function, or a built-in one.
                let method = match &**callee {
                    Expr::Member(object, key) => Some((self.eval(env, object)?, key.to_string())),
                    Expr::Index(object, key) => {
                        let object = self.eval(env, object)?;
                        let key = self.eval(env, key)?;
                        Some((object, self.key(&key)))
                    }
                    _ => None,
                };
                let mut values = Vec::with_capacity(args.len());
                let function = match &method {
                    Some((object, key)) => {
                        let own = self.get(object, key)?;
                        if matches!(own, Value::Func(_) | Value::Native(_)) {
                            Some(own)
                        } else {
                            None
                        }
                    }
                    None => Some(self.eval(env, callee)?),
                };
                for arg in args {
                    values.push(self.eval(env, arg)?);
                }
                match (function, method) {
                    (Some(function), _) => self.call(&function, values)?,
                    (None, Some((object, key))) => self.method(&object, &key, &values)?,
                    (None, None) => unreachable!(),
                }
            }
            Expr::New(callee, args) => {
                let function = self.eval(env, callee)?;
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval(env, arg)?);
                }
                match &function {
                    Value::Native(name) if matches!(&**name, "RegExp" | "Array" | "Object" | "String" | "Number" | "Boolean") => {
                        self.call(&function, values)?
                    }
                    Value::Native(name) => return thrown(format!("TypeError: {name} is not a constructor")),
                    Value::Func(_) => {
                        // A function as a constructor: the object it fills
                        // in through `this` is not kept (`this` is
                        // undefined); what it returns is.
                        match self.call(&function, values)? {
                            Value::Undefined => Value::Object(Rc::new(RefCell::new(Vec::new()))),
                            other => other,
                        }
                    }
                    other => return thrown(format!("TypeError: {} is not a constructor", other.to_text())),
                }
            }
            Expr::Seq(all) => {
                let mut last = Value::Undefined;
                for expr in all {
                    last = self.eval(env, expr)?;
                }
                last
            }
        })
    }

    fn delete(&self, object: &Value, key: &str) -> bool {
        match object {
            Value::Object(props) => props.borrow_mut().retain(|(k, _)| &**k != key),
            Value::Array(items) => {
                if let Ok(i) = key.parse::<usize>() {
                    if let Some(slot) = items.borrow_mut().get_mut(i) {
                        *slot = Value::Undefined;
                    }
                }
            }
            _ => {}
        }
        true
    }

    /// A pattern argument (`match`, `search`, `replace`, `split`): a
    /// regular expression, or a string made one (`search`, `match`) or
    /// kept as text.
    fn pattern(value: &Value, as_regex: bool) -> Result<core::result::Result<Rc<Regex>, String>> {
        Ok(match value {
            Value::Regex(regex) => Ok(regex.clone()),
            other if as_regex => {
                let text = if matches!(other, Value::Undefined) { String::new() } else { other.to_text() };
                Ok(Rc::new(Regex::new(&text, "").map_err(|e| Error::Thrown(format!("SyntaxError: {e}")))?))
            }
            other => Err(other.to_text()),
        })
    }

    fn method(&self, object: &Value, name: &str, args: &[Value]) -> Result<Value> {
        let arg = |i: usize| param(args, i);
        let given = |i: usize| !matches!(arg(i), Value::Undefined);
        match object {
            Value::Str(text) => {
                let chars: Vec<char> = text.chars().collect();
                let length = chars.len();
                let slice = |from: usize, to: usize| -> Value { Value::from(chars[from..to.max(from)].iter().collect::<String>()) };
                // A relative index (slice, substr): negative from the end.
                let relative = |n: f64| -> usize {
                    if n.is_nan() {
                        0
                    } else if n < 0.0 {
                        to_index(length as f64 + n, length)
                    } else {
                        to_index(n, length)
                    }
                };
                let find = |needle: &[char], from: usize| -> Option<usize> {
                    (from..=length).find(|&i| i + needle.len() <= length && chars[i..i + needle.len()] == *needle)
                };
                return Ok(match name {
                    "toString" | "valueOf" => object.clone(),
                    "toLowerCase" | "toLocaleLowerCase" => Value::from(text.to_lowercase()),
                    "toUpperCase" | "toLocaleUpperCase" => Value::from(text.to_uppercase()),
                    "trim" => Value::from(text.trim()),
                    "charAt" => {
                        let i = arg(0).to_number();
                        let i = if i.is_nan() { 0.0 } else { i.trunc() };
                        if i >= 0.0 && (i as usize) < length {
                            Value::from(chars[i as usize].to_string())
                        } else {
                            Value::from("")
                        }
                    }
                    "charCodeAt" => {
                        let i = arg(0).to_number();
                        let i = if i.is_nan() { 0.0 } else { i.trunc() };
                        if i >= 0.0 && (i as usize) < length {
                            Value::Num(chars[i as usize] as u32 as f64)
                        } else {
                            Value::Num(f64::NAN)
                        }
                    }
                    "indexOf" | "includes" => {
                        let needle: Vec<char> = arg(0).to_text().chars().collect();
                        let from = to_index(arg(1).to_number(), length);
                        let found = find(&needle, from);
                        if name == "includes" {
                            Value::Bool(found.is_some())
                        } else {
                            Value::Num(found.map_or(-1.0, |i| i as f64))
                        }
                    }
                    "lastIndexOf" => {
                        let needle: Vec<char> = arg(0).to_text().chars().collect();
                        let from = if given(1) && !arg(1).to_number().is_nan() { to_index(arg(1).to_number(), length) } else { length };
                        let found = (0..=from.min(length)).rev().find(|&i| i + needle.len() <= length && chars[i..i + needle.len()] == *needle);
                        Value::Num(found.map_or(-1.0, |i| i as f64))
                    }
                    "startsWith" => {
                        let needle: Vec<char> = arg(0).to_text().chars().collect();
                        let from = to_index(arg(1).to_number(), length);
                        Value::Bool(chars[from..].starts_with(&needle))
                    }
                    "endsWith" => {
                        let needle: Vec<char> = arg(0).to_text().chars().collect();
                        let end = if given(1) { to_index(arg(1).to_number(), length) } else { length };
                        Value::Bool(chars[..end].ends_with(&needle))
                    }
                    "substring" => {
                        let a = to_index(arg(0).to_number(), length);
                        let b = if given(1) { to_index(arg(1).to_number(), length) } else { length };
                        slice(a.min(b), a.max(b))
                    }
                    "slice" => {
                        let a = relative(arg(0).to_number());
                        let b = if given(1) { relative(arg(1).to_number()) } else { length };
                        slice(a, b)
                    }
                    "substr" => {
                        let a = relative(arg(0).to_number());
                        let count = if given(1) { to_index(arg(1).to_number(), length) } else { length };
                        slice(a, (a + count).min(length))
                    }
                    "concat" => Value::from(args.iter().fold(text.to_string(), |s, a| s + &a.to_text())),
                    "split" => {
                        let limit = if given(1) { arg(1).to_number() as usize } else { usize::MAX };
                        let parts: Vec<Value> = match Self::pattern(&arg(0), false)? {
                            _ if !given(0) => vec![object.clone()],
                            Err(separator) if separator.is_empty() => chars.iter().map(|c| Value::from(c.to_string())).collect(),
                            Err(separator) => text.split(separator.as_str()).map(Value::from).collect(),
                            Ok(regex) => {
                                let mut parts = Vec::new();
                                let mut rest: String = text.to_string();
                                while let Some((start, end)) = regex.find(&rest).filter(|&(s, e)| e > s) {
                                    let head: String = rest.chars().take(start).collect();
                                    parts.push(Value::from(head));
                                    rest = rest.chars().skip(end).collect();
                                }
                                parts.push(Value::from(rest));
                                parts
                            }
                        };
                        Value::Array(Rc::new(RefCell::new(parts.into_iter().take(limit).collect())))
                    }
                    "replace" => {
                        let replacement = arg(1);
                        let mut out = String::new();
                        let mut rest: Vec<char> = chars.clone();
                        let global = matches!(arg(0), Value::Regex(ref r) if r.flags.contains('g'));
                        loop {
                            let found = match Self::pattern(&arg(0), false)? {
                                Ok(regex) => regex.find(&rest.iter().collect::<String>()),
                                Err(needle) => {
                                    let needle: Vec<char> = needle.chars().collect();
                                    (0..=rest.len()).find(|&i| i + needle.len() <= rest.len() && rest[i..i + needle.len()] == *needle).map(|i| (i, i + needle.len()))
                                }
                            };
                            let Some((start, end)) = found else {
                                break;
                            };
                            out.extend(&rest[..start]);
                            let matched: String = rest[start..end].iter().collect();
                            let with = match &replacement {
                                Value::Func(_) | Value::Native(_) => self.call(&replacement, vec![Value::from(matched.as_str())])?.to_text(),
                                other => other.to_text().replace("$&", &matched),
                            };
                            out.push_str(&with);
                            if !global {
                                rest.drain(..end);
                                break;
                            }
                            if end == start {
                                // An empty match: step over a character.
                                if start < rest.len() {
                                    out.push(rest[start]);
                                }
                                rest.drain(..(end + 1).min(rest.len()));
                                if rest.is_empty() {
                                    break;
                                }
                            } else {
                                rest.drain(..end);
                            }
                            self.tick()?;
                        }
                        out.extend(&rest);
                        Value::from(out)
                    }
                    "match" => {
                        let regex = Self::pattern(&arg(0), true)?.unwrap_or_else(|_| unreachable!());
                        if regex.flags.contains('g') {
                            let mut found = Vec::new();
                            let mut at = 0;
                            while at <= length {
                                let rest: String = chars[at..].iter().collect();
                                let Some((start, end)) = regex.find(&rest) else {
                                    break;
                                };
                                found.push(Value::from(chars[at + start..at + end].iter().collect::<String>()));
                                at += end.max(start + 1);
                                self.tick()?;
                            }
                            if found.is_empty() {
                                Value::Null
                            } else {
                                Value::Array(Rc::new(RefCell::new(found)))
                            }
                        } else {
                            match regex.find(text) {
                                Some((start, end)) => Value::Array(Rc::new(RefCell::new(vec![slice(start, end)]))),
                                None => Value::Null,
                            }
                        }
                    }
                    "search" => {
                        let regex = Self::pattern(&arg(0), true)?.unwrap_or_else(|_| unreachable!());
                        Value::Num(regex.find(text).map_or(-1.0, |(start, _)| start as f64))
                    }
                    _ => return thrown(format!("TypeError: string has no method {name}")),
                });
            }
            Value::Array(items) => {
                return Ok(match name {
                    "push" => {
                        let mut items = items.borrow_mut();
                        if items.len() + args.len() > 1 << 20 {
                            return thrown("RangeError: array too long");
                        }
                        items.extend(args.iter().cloned());
                        Value::Num(items.len() as f64)
                    }
                    "pop" => items.borrow_mut().pop().unwrap_or(Value::Undefined),
                    "shift" => {
                        let mut items = items.borrow_mut();
                        if items.is_empty() {
                            Value::Undefined
                        } else {
                            items.remove(0)
                        }
                    }
                    "indexOf" | "includes" => {
                        let found = items.borrow().iter().position(|item| strict_equals(item, &arg(0)));
                        if name == "includes" {
                            Value::Bool(found.is_some())
                        } else {
                            Value::Num(found.map_or(-1.0, |i| i as f64))
                        }
                    }
                    "join" => {
                        let separator = if given(0) { arg(0).to_text() } else { ",".into() };
                        let items = items.borrow();
                        let texts: Vec<String> =
                            items.iter().map(|v| if matches!(v, Value::Undefined | Value::Null) { String::new() } else { v.to_text() }).collect();
                        Value::from(texts.join(&separator))
                    }
                    "toString" => Value::from(object.to_text()),
                    "concat" => {
                        let mut all = items.borrow().clone();
                        for arg in args {
                            match arg {
                                Value::Array(more) => all.extend(more.borrow().iter().cloned()),
                                other => all.push(other.clone()),
                            }
                        }
                        Value::Array(Rc::new(RefCell::new(all)))
                    }
                    "slice" => {
                        let items = items.borrow();
                        let length = items.len();
                        let relative = |n: f64| if n < 0.0 { to_index(length as f64 + n, length) } else { to_index(n, length) };
                        let a = relative(arg(0).to_number());
                        let b = if given(1) { relative(arg(1).to_number()) } else { length };
                        Value::Array(Rc::new(RefCell::new(items[a..b.max(a)].to_vec())))
                    }
                    _ => return thrown(format!("TypeError: array has no method {name}")),
                });
            }
            Value::Regex(regex) => {
                return Ok(match name {
                    "test" => Value::Bool(regex.test(&arg(0).to_text())),
                    "exec" => {
                        let text = arg(0).to_text();
                        match regex.find(&text) {
                            Some((start, end)) => Value::Array(Rc::new(RefCell::new(vec![Value::from(text.chars().skip(start).take(end - start).collect::<String>())]))),
                            None => Value::Null,
                        }
                    }
                    "toString" => Value::from(object.to_text()),
                    _ => return thrown(format!("TypeError: regular expression has no method {name}")),
                });
            }
            Value::Num(_) | Value::Bool(_) if name == "toString" => return Ok(Value::from(object.to_text())),
            _ => {}
        }
        thrown(format!("TypeError: {}.{name} is not a function", object.to_text()))
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    struct NoNatives;

    impl Natives for NoNatives {
        fn names(&self) -> &[&'static str] {
            &["shout"]
        }

        fn call(&self, name: &str, args: &[Value]) -> core::result::Result<Value, String> {
            match name {
                "shout" => Ok(Value::from(param(args, 0).to_text().to_uppercase())),
                _ => Err(format!("no {name}")),
            }
        }
    }

    /// The value of `expr` after `setup` ran.
    fn run(setup: &str, expr: &str) -> Result<Value> {
        let source = format!("{setup}\nfunction __result() {{ return ({expr}); }}");
        let interpreter = Interpreter::new(&source, &NoNatives)?;
        interpreter.call_global("__result", Vec::new())
    }

    fn value(expr: &str) -> String {
        run("", expr).unwrap().to_text()
    }

    #[test]
    fn expressions_follow_javascripts_rules() {
        assert_eq!(value("1 + 2 * 3"), "7");
        assert_eq!(value("(1 + 2) * 3"), "9");
        assert_eq!(value("'a' + 1 + 2"), "a12");
        assert_eq!(value("1 + 2 + 'a'"), "3a");
        assert_eq!(value("7 % 3 + 10 / 4"), "3.5");
        assert_eq!(value("'5' * '2'"), "10");
        assert_eq!(value("1 / 0"), "Infinity");
        assert_eq!(value("0 / 0"), "NaN");
        assert_eq!(value("'1' == 1"), "true");
        assert_eq!(value("'1' === 1"), "false");
        assert_eq!(value("null == undefined"), "true");
        assert_eq!(value("null === undefined"), "false");
        assert_eq!(value("NaN == NaN"), "false");
        assert_eq!(value("'b' > 'a'"), "true");
        assert_eq!(value("'10' < '9'"), "true", "strings compare as text");
        assert_eq!(value("'10' < 9"), "false", "a string and a number as numbers");
        assert_eq!(value("0 || 'x'"), "x");
        assert_eq!(value("1 && 'y'"), "y");
        assert_eq!(value("'' && nothing()"), "", "&& stops at the first false");
        assert_eq!(value("!''"), "true");
        assert_eq!(value("true ? 'a' : 'b'"), "a");
        assert_eq!(value("typeof undeclared"), "undefined");
        assert_eq!(value("typeof 'a' + typeof 1 + typeof null + typeof shout"), "stringnumberobjectfunction");
        assert_eq!(value("(0xC0A80000 & 0xFFFF0000) == (3232235777 & 4294901760)"), "true");
        assert_eq!(value("-1 >>> 28"), "15");
        assert_eq!(value("1 << 31"), "-2147483648");
        assert_eq!(value("~5"), "-6");
        assert_eq!(value("'x' in {x: 1}"), "true");
        assert_eq!(value("[1, 2, 3] + ''"), "1,2,3");
        assert_eq!(value("1e3 + .5"), "1000.5");
        assert_eq!(value("shout('proxy')"), "PROXY");
    }

    #[test]
    fn statements_and_functions_run() {
        let setup = r#"
            var hits = 0;
            function count(list) {
                var n = 0;
                for (var i = 0; i < list.length; i++) {
                    if (list[i] == "skip") continue;
                    if (list[i] == "stop") break;
                    n += 1;
                }
                hits++;
                return n;
            }
            function fact(n) { return n <= 1 ? 1 : n * fact(n - 1); }
            function kind(x) {
                switch (x) {
                    case 1: return "one";
                    case 2:
                    case 3: return "few";
                    default: return "many";
                }
            }
            function loops() {
                var s = "", i = 0;
                while (i < 3) { s += i; i++; }
                do { s += "d"; } while (false);
                for (var k in {a: 1, b: 2}) s += k;
                for (var v of [7, 8]) s += v;
                return s;
            }
            function caught() {
                try { throw "boom"; } catch (e) { return "caught " + e; } finally { hits = 100; }
            }
            var adder = function (a) { return function (b) { return a + b; }; };
            // Hoisted: called before its declaration.
            var early = later();
            function later() { return "hoisted"; }
        "#;
        assert_eq!(run(setup, "count(['a', 'skip', 'b', 'stop', 'c'])").unwrap().to_text(), "2");
        assert_eq!(run(setup, "fact(10)").unwrap().to_text(), "3628800");
        assert_eq!(run(setup, "kind(1) + kind(3) + kind(9)").unwrap().to_text(), "onefewmany");
        assert_eq!(run(setup, "loops()").unwrap().to_text(), "012dab78");
        assert_eq!(run(setup, "caught() + hits").unwrap().to_text(), "caught boom100");
        assert_eq!(run(setup, "adder(2)(3)").unwrap().to_text(), "5");
        assert_eq!(run(setup, "early").unwrap().to_text(), "hoisted");
        // Semicolons left out where a line ends.
        assert_eq!(run("var a = 1\nvar b = 2\nfunction f() { return a + b }", "f()").unwrap().to_text(), "3");
        // An undeclared variable assigned is a global.
        assert_eq!(run("function f() { g = 5; } f();", "g").unwrap().to_text(), "5");
    }

    #[test]
    fn the_string_and_array_methods_scripts_use() {
        let cases: &[(&str, &str)] = &[
            ("'www.Example.com'.toLowerCase()", "www.example.com"),
            ("'http://a.b/c'.substring(0, 5)", "http:"),
            ("'http://a.b/c'.substring(5, 0)", "http:"),
            ("'abcdef'.substr(2, 3)", "cde"),
            ("'abcdef'.substr(-2)", "ef"),
            ("'abcdef'.slice(1, -1)", "bcde"),
            ("'a.b.c'.indexOf('.')", "1"),
            ("'a.b.c'.indexOf('.', 2)", "3"),
            ("'a.b.c'.lastIndexOf('.')", "3"),
            ("'a.b.c'.indexOf('x')", "-1"),
            ("'host.corp'.lastIndexOf('host' + '.', 0)", "0"),
            ("'a.b.c'.split('.').length", "3"),
            ("'a.b.c'.split('.')[2]", "c"),
            ("'abc'.charAt(1) + 'abc'.charCodeAt(0)", "b97"),
            ("'abc'.length", "3"),
            ("'abc'[2]", "c"),
            ("'  x '.trim()", "x"),
            ("'a-b-c'.replace('-', '+')", "a+b-c"),
            ("'a-b-c'.replace(/-/g, '+')", "a+b+c"),
            ("'https://x'.startsWith('https:')", "true"),
            ("'file.pdf'.endsWith('.pdf')", "true"),
            ("'abc'.includes('bc')", "true"),
            ("'10.1.2.3'.match(/^\\d+/)[0]", "10"),
            ("'abc'.match(/x/)", "null"),
            ("'host.local'.search('(\\\\.)|:')", "4"),
            ("/^www\\./i.test('WWW.x')", "true"),
            ("new RegExp('^a.c$').test('abc')", "true"),
            ("[3, 1, 2].indexOf(2)", "2"),
            ("[1, 2].concat([3], 4).join('-')", "1-2-3-4"),
            ("(function () { var a = []; a.push('x'); a.push('y'); a[3] = 'z'; return a.length + a.join(); })()", "4x,y,,z"),
            ("({a: {b: 'deep'}}).a.b", "deep"),
            ("({'k.x': 1})['k.x']", "1"),
            ("parseInt('42px') + parseInt('0x10') + parseInt('z')", "NaN"),
            ("parseInt('42px') + parseInt('0x10')", "58"),
            ("parseFloat('1.5x')", "1.5"),
            ("Math.max(1, 5, 3) + Math.floor(2.7)", "7"),
            ("String(12) + Number('3')", "123"),
            ("isNaN('x')", "true"),
        ];
        for (expr, expected) in cases {
            assert_eq!(value(expr), *expected, "{expr}");
        }
    }

    #[test]
    fn scripts_it_cannot_run_are_errors() {
        // Syntax it does not know.
        for bad in ["var = 3;", "function (", "if (x", "var a = 'open", "a +* b", "class X {}", "x => x", "/(?=a)/.test('a')", "1 = 2"] {
            assert!(matches!(Interpreter::new(bad, &NoNatives), Err(Error::Syntax(_))), "{bad}");
        }
        // Errors while running.
        assert!(matches!(run("", "undeclared + 1"), Err(Error::Thrown(m)) if m.contains("not defined")));
        assert!(matches!(run("", "undefined.x"), Err(Error::Thrown(m)) if m.contains("cannot read")));
        assert!(matches!(run("", "'a'.nope()"), Err(Error::Thrown(_))));
        assert!(matches!(run("var x = 1;", "x()"), Err(Error::Thrown(m)) if m.contains("not a function")));
    }

    #[test]
    fn a_script_that_runs_forever_is_stopped() {
        assert_eq!(run("function f() { while (true) {} }", "f()").err(), Some(Error::Budget));
        assert_eq!(run("function f() { return f(); }", "f()").err(), Some(Error::Budget));
        // Not catchable.
        assert_eq!(run("function f() { try { while (true) {} } catch (e) { return 1; } }", "f()").err(), Some(Error::Budget));
        // Brackets nested past the limit: an error, not a stack overflow.
        let deep = format!("var x = {}1{};", "(".repeat(500), ")".repeat(500));
        assert!(matches!(Interpreter::new(&deep, &NoNatives), Err(Error::Syntax(_))));
        let deep = format!("var x = {}1{};", "[".repeat(500), "]".repeat(500));
        assert!(matches!(Interpreter::new(&deep, &NoNatives), Err(Error::Syntax(_))));
        let deep = format!("var x = {}1;", "!".repeat(500));
        assert!(matches!(Interpreter::new(&deep, &NoNatives), Err(Error::Syntax(_))));
    }

    #[test]
    fn numbers_print_as_javascript_prints_them() {
        assert_eq!(number_text(3.0), "3");
        assert_eq!(number_text(-0.0), "0");
        assert_eq!(number_text(0.5), "0.5");
        assert_eq!(number_text(4294967295.0), "4294967295");
        assert_eq!(text_number(" 12 "), 12.0);
        assert_eq!(text_number(""), 0.0);
        assert!(text_number("inf").is_nan());
        assert!(text_number("12abc").is_nan());
        assert_eq!(text_number("0x1F"), 31.0);
    }
}
