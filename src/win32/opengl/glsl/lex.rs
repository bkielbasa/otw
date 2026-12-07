//! GLSL's preprocessor and tokens: comments and line continuations
//! removed, `#version`, `#extension`, `#pragma` and `#line` noted or
//! skipped, `#define` (object- and function-like), `#undef`, `#if`,
//! `#ifdef`, `#ifndef`, `#elif`, `#else`, `#endif` and `#error`, then the
//! remaining text cut into tokens with their line numbers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    /// An integer literal; `true` when it had a `u` suffix.
    Int(i64, bool),
    Float(f32),
    Punct(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
}

/// What the preprocessor leaves: the tokens and the `#version` number
/// (110 when there is none).
#[derive(Clone, Debug)]
pub struct Source {
    pub tokens: Vec<Token>,
    pub version: u32,
    /// `#version 150 core` / `compatibility`, or "".
    pub profile: String,
}

const PUNCTS: [&str; 48] = [
    "<<=", ">>=", "++", "--", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "^^", "+=", "-=", "*=", "/=", "%=", "&=",
    "|=", "^=", "##", "+", "-", "*", "/", "%", "<", ">", "=", "!", "&", "|", "^", "~", "?", ":", ";", ",", ".", "(",
    ")", "{", "}", "[", "]", "#", "\\",
];

/// Comments become spaces (newlines kept, so lines still count) and a
/// backslash at a line's end joins it with the next.
fn strip(source: &str) -> Vec<String> {
    let mut text = String::with_capacity(source.len());
    let bytes: Vec<char> = source.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == '/' && bytes.get(i + 1) == Some(&'/') {
            while i < bytes.len() && bytes[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && bytes.get(i + 1) == Some(&'*') {
            i += 2;
            text.push(' ');
            while i < bytes.len() && !(bytes[i] == '*' && bytes.get(i + 1) == Some(&'/')) {
                if bytes[i] == '\n' {
                    text.push('\n');
                }
                i += 1;
            }
            i += 2;
            continue;
        }
        if c == '\r' {
            i += 1;
            continue;
        }
        text.push(c);
        i += 1;
    }
    // Joined lines leave empty lines behind, so numbers stay right.
    let mut lines = Vec::new();
    let mut pending = String::new();
    let mut joined = 0;
    for line in text.split('\n') {
        if let Some(head) = line.strip_suffix('\\') {
            pending.push_str(head);
            joined += 1;
            continue;
        }
        pending.push_str(line);
        lines.push(core::mem::take(&mut pending));
        for _ in 0..joined {
            lines.push(String::new());
        }
        joined = 0;
    }
    if !pending.is_empty() {
        lines.push(pending);
    }
    lines
}

/// Cut one line into tokens.
pub fn tokenize(line: &str, number: u32) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push(Token { tok: Tok::Ident(chars[start..i].iter().collect()), line: number });
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let (tok, length) = number_literal(&chars[i..]).ok_or_else(|| format!("{number}: bad number"))?;
            out.push(Token { tok, line: number });
            i += length;
            continue;
        }
        let rest: String = chars[i..chars.len().min(i + 3)].iter().collect();
        match PUNCTS.iter().find(|p| rest.starts_with(**p)) {
            Some(p) => {
                out.push(Token { tok: Tok::Punct(p), line: number });
                i += p.len();
            }
            None => return Err(format!("{number}: unexpected character '{c}'")),
        }
    }
    Ok(out)
}

/// A number at the start of `chars`: the token and its length.
fn number_literal(chars: &[char]) -> Option<(Tok, usize)> {
    let mut i = 0;
    let hex = chars.len() > 1 && chars[0] == '0' && matches!(chars[1], 'x' | 'X');
    if hex {
        i = 2;
        let start = i;
        while i < chars.len() && chars[i].is_ascii_hexdigit() {
            i += 1;
        }
        let text: String = chars[start..i].iter().collect();
        let value = u64::from_str_radix(&text, 16).ok()?;
        let unsigned = matches!(chars.get(i), Some('u' | 'U'));
        return Some((Tok::Int(value as u32 as i64, unsigned), i + usize::from(unsigned)));
    }
    let mut float = false;
    while i < chars.len() && chars[i].is_ascii_digit() {
        i += 1;
    }
    if chars.get(i) == Some(&'.') {
        float = true;
        i += 1;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
    }
    if matches!(chars.get(i), Some('e' | 'E')) {
        let mut j = i + 1;
        if matches!(chars.get(j), Some('+' | '-')) {
            j += 1;
        }
        if chars.get(j).is_some_and(|c| c.is_ascii_digit()) {
            float = true;
            i = j;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
        }
    }
    let text: String = chars[..i].iter().collect();
    if float || matches!(chars.get(i), Some('f' | 'F')) {
        let value: f32 = text.parse().ok()?;
        let mut length = i;
        if matches!(chars.get(i), Some('f' | 'F')) {
            length += 1;
        } else if matches!(chars.get(i), Some('l' | 'L')) && matches!(chars.get(i + 1), Some('f' | 'F')) {
            length += 2;
        }
        return Some((Tok::Float(value), length));
    }
    let unsigned = matches!(chars.get(i), Some('u' | 'U'));
    let value = if text.len() > 1 && text.starts_with('0') {
        i64::from_str_radix(&text[1..], 8).ok()?
    } else {
        text.parse::<u64>().ok()? as u32 as i64
    };
    Some((Tok::Int(value, unsigned), i + usize::from(unsigned)))
}

#[derive(Clone, Debug)]
struct Macro {
    params: Option<Vec<String>>,
    body: Vec<Token>,
}

struct Pre {
    macros: HashMap<String, Macro>,
}

impl Pre {
    /// Expand the macros in `tokens` (`hidden`: those being expanded).
    fn expand(&self, tokens: &[Token], hidden: &mut Vec<String>) -> Vec<Token> {
        let mut out = Vec::with_capacity(tokens.len());
        let mut i = 0;
        while i < tokens.len() {
            let token = &tokens[i];
            let Tok::Ident(name) = &token.tok else {
                out.push(token.clone());
                i += 1;
                continue;
            };
            let Some(m) = self.macros.get(name).filter(|_| !hidden.contains(name)) else {
                out.push(token.clone());
                i += 1;
                continue;
            };
            match &m.params {
                None => {
                    hidden.push(name.clone());
                    let body: Vec<Token> = m.body.iter().map(|t| Token { tok: t.tok.clone(), line: token.line }).collect();
                    out.extend(self.expand(&body, hidden));
                    hidden.pop();
                    i += 1;
                }
                Some(params) => {
                    // A function-like macro without arguments is a name.
                    if tokens.get(i + 1).map(|t| &t.tok) != Some(&Tok::Punct("(")) {
                        out.push(token.clone());
                        i += 1;
                        continue;
                    }
                    let mut args: Vec<Vec<Token>> = vec![Vec::new()];
                    let mut depth = 0;
                    let mut j = i + 2;
                    while j < tokens.len() {
                        match &tokens[j].tok {
                            Tok::Punct("(") => depth += 1,
                            Tok::Punct(")") if depth == 0 => break,
                            Tok::Punct(")") => depth -= 1,
                            Tok::Punct(",") if depth == 0 => {
                                args.push(Vec::new());
                                j += 1;
                                continue;
                            }
                            _ => {}
                        }
                        if let Some(last) = args.last_mut() {
                            last.push(tokens[j].clone());
                        }
                        j += 1;
                    }
                    if params.is_empty() && args.len() == 1 && args[0].is_empty() {
                        args.clear();
                    }
                    let args: Vec<Vec<Token>> = args.iter().map(|a| self.expand(a, hidden)).collect();
                    let mut body = Vec::new();
                    for t in &m.body {
                        match &t.tok {
                            Tok::Ident(p) if params.contains(p) => {
                                let index = params.iter().position(|q| q == p).unwrap_or(0);
                                body.extend(args.get(index).cloned().unwrap_or_default());
                            }
                            _ => body.push(Token { tok: t.tok.clone(), line: token.line }),
                        }
                    }
                    hidden.push(name.clone());
                    out.extend(self.expand(&body, hidden));
                    hidden.pop();
                    i = j + 1;
                }
            }
        }
        out
    }

    /// An `#if` expression's value.
    fn condition(&self, tokens: &[Token]) -> Result<bool, String> {
        // `defined X` and `defined(X)` before expansion.
        let mut resolved = Vec::new();
        let mut i = 0;
        while i < tokens.len() {
            if tokens[i].tok == Tok::Ident("defined".into()) {
                let (name, skip) = match tokens.get(i + 1).map(|t| &t.tok) {
                    Some(Tok::Punct("(")) => (tokens.get(i + 2), 4),
                    _ => (tokens.get(i + 1), 2),
                };
                let defined = matches!(name.map(|t| &t.tok), Some(Tok::Ident(n)) if self.macros.contains_key(n));
                resolved.push(Token { tok: Tok::Int(i64::from(defined), false), line: tokens[i].line });
                i += skip;
                continue;
            }
            resolved.push(tokens[i].clone());
            i += 1;
        }
        let expanded = self.expand(&resolved, &mut Vec::new());
        let mut at = 0;
        let value = const_expr(&expanded, &mut at, 0)?;
        Ok(value != 0)
    }
}

/// Integer expression of `#if` (unknown names are 0), by precedence.
fn const_expr(tokens: &[Token], at: &mut usize, min: u8) -> Result<i64, String> {
    let mut left = const_unary(tokens, at)?;
    loop {
        let Some(Tok::Punct(op)) = tokens.get(*at).map(|t| &t.tok) else { break };
        let precedence = match *op {
            "||" => 1,
            "&&" => 2,
            "|" => 3,
            "^" => 4,
            "&" => 5,
            "==" | "!=" => 6,
            "<" | ">" | "<=" | ">=" => 7,
            "<<" | ">>" => 8,
            "+" | "-" => 9,
            "*" | "/" | "%" => 10,
            _ => break,
        };
        if precedence < min {
            break;
        }
        *at += 1;
        let right = const_expr(tokens, at, precedence + 1)?;
        left = match *op {
            "||" => i64::from(left != 0 || right != 0),
            "&&" => i64::from(left != 0 && right != 0),
            "|" => left | right,
            "^" => left ^ right,
            "&" => left & right,
            "==" => i64::from(left == right),
            "!=" => i64::from(left != right),
            "<" => i64::from(left < right),
            ">" => i64::from(left > right),
            "<=" => i64::from(left <= right),
            ">=" => i64::from(left >= right),
            "<<" => left.wrapping_shl(right as u32),
            ">>" => left.wrapping_shr(right as u32),
            "+" => left.wrapping_add(right),
            "-" => left.wrapping_sub(right),
            "*" => left.wrapping_mul(right),
            "/" => left.checked_div(right).ok_or("#if: division by zero")?,
            _ => left.checked_rem(right).ok_or("#if: division by zero")?,
        };
    }
    Ok(left)
}

fn const_unary(tokens: &[Token], at: &mut usize) -> Result<i64, String> {
    let token = tokens.get(*at).ok_or("#if: expression ends early")?;
    *at += 1;
    Ok(match &token.tok {
        Tok::Int(v, _) => *v,
        Tok::Float(v) => *v as i64,
        Tok::Ident(_) => 0,
        Tok::Punct("-") => -const_unary(tokens, at)?,
        Tok::Punct("+") => const_unary(tokens, at)?,
        Tok::Punct("!") => i64::from(const_unary(tokens, at)? == 0),
        Tok::Punct("~") => !const_unary(tokens, at)?,
        Tok::Punct("(") => {
            let v = const_expr(tokens, at, 0)?;
            if tokens.get(*at).map(|t| &t.tok) == Some(&Tok::Punct(")")) {
                *at += 1;
            }
            v
        }
        other => return Err(format!("#if: unexpected {other:?}")),
    })
}

/// Preprocess and tokenize a shader's source. `defines` are predefined
/// macros (name, value).
pub fn preprocess(source: &str, defines: &[(&str, &str)]) -> Result<Source, String> {
    let lines = strip(source);
    let mut pre = Pre { macros: HashMap::new() };
    for (name, value) in defines {
        pre.macros.insert((*name).into(), Macro { params: None, body: tokenize(value, 0)? });
    }
    pre.macros.insert("GL_core_profile".into(), Macro { params: None, body: tokenize("1", 0)? });
    let mut version = 110;
    let mut profile = String::new();
    let mut tokens = Vec::new();
    // Each open #if: (this branch is taken, a branch was taken, the
    // enclosing ones are taken).
    let mut conditions: Vec<(bool, bool, bool)> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let number = index as u32 + 1;
        let active = conditions.last().is_none_or(|c| c.0 && c.2);
        let trimmed = line.trim_start();
        if let Some(directive) = trimmed.strip_prefix('#') {
            let parts = tokenize(directive, number)?;
            let Some(Tok::Ident(word)) = parts.first().map(|t| &t.tok) else { continue };
            let rest = &parts[1..];
            match word.as_str() {
                "if" | "ifdef" | "ifndef" => {
                    let taken = active
                        && match word.as_str() {
                            "if" => pre.condition(rest)?,
                            _ => {
                                let defined = matches!(rest.first().map(|t| &t.tok), Some(Tok::Ident(n)) if pre.macros.contains_key(n));
                                defined == (word == "ifdef")
                            }
                        };
                    conditions.push((taken, taken, active));
                }
                "elif" => {
                    let Some(c) = conditions.last_mut() else { return Err(format!("{number}: #elif without #if")) };
                    if c.1 || !c.2 {
                        c.0 = false;
                    } else {
                        let taken = pre.condition(rest)?;
                        c.0 = taken;
                        c.1 = taken;
                    }
                }
                "else" => {
                    let Some(c) = conditions.last_mut() else { return Err(format!("{number}: #else without #if")) };
                    c.0 = !c.1;
                    c.1 = true;
                }
                "endif" => {
                    if conditions.pop().is_none() {
                        return Err(format!("{number}: #endif without #if"));
                    }
                }
                _ if !active => {}
                "define" => {
                    let Some(Tok::Ident(name)) = rest.first().map(|t| &t.tok) else {
                        return Err(format!("{number}: #define without a name"));
                    };
                    // Function-like when '(' follows the name directly.
                    let after_name = directive.trim_start().strip_prefix("define").unwrap_or("").trim_start();
                    let function = after_name.strip_prefix(name.as_str()).is_some_and(|r| r.starts_with('('));
                    let m = if function {
                        let close = rest.iter().position(|t| t.tok == Tok::Punct(")")).unwrap_or(rest.len());
                        let params = rest[2..close]
                            .iter()
                            .filter_map(|t| match &t.tok {
                                Tok::Ident(p) => Some(p.clone()),
                                _ => None,
                            })
                            .collect();
                        Macro { params: Some(params), body: rest.get(close + 1..).unwrap_or(&[]).to_vec() }
                    } else {
                        Macro { params: None, body: rest[1..].to_vec() }
                    };
                    pre.macros.insert(name.clone(), m);
                }
                "undef" => {
                    if let Some(Tok::Ident(name)) = rest.first().map(|t| &t.tok) {
                        pre.macros.remove(name);
                    }
                }
                "version" => {
                    if let Some(Tok::Int(v, _)) = rest.first().map(|t| &t.tok) {
                        version = *v as u32;
                        pre.macros.insert("__VERSION__".into(), Macro { params: None, body: rest[..1].to_vec() });
                    }
                    if let Some(Tok::Ident(p)) = rest.get(1).map(|t| &t.tok) {
                        profile = p.clone();
                    }
                }
                "error" => return Err(format!("{number}: #error{}", directive.trim_start().strip_prefix("error").unwrap_or(""))),
                // #extension, #pragma, #line and the rest.
                _ => {}
            }
            continue;
        }
        if !active {
            continue;
        }
        let line_tokens = tokenize(line, number)?;
        tokens.extend(pre.expand(&line_tokens, &mut Vec::new()));
    }
    if !conditions.is_empty() {
        return Err("#if without #endif".into());
    }
    Ok(Source { tokens, version, profile })
}
