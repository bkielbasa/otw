//! Reading a command line into commands: what cmd.exe does after `%`
//! expansion. Quotes keep their text together, `^` escapes the next
//! character, `&`, `&&`, `||` and `|` join commands, `( ... )` makes a
//! block (over several lines in a batch file), `<`, `>`, `>>` and `2>&1`
//! redirect, and `if`, `for` and `rem` are taken apart here because their
//! bodies are commands of their own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// A parsed command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    /// No command (an empty line, a comment, a label).
    Nothing,
    /// `@command`: run as `command`, not echoed (#2930).
    Quiet(Box<Node>),
    Simple(Simple),
    /// `( ... )` with the redirections after its `)`.
    Block(Box<Node>, Vec<Redirect>),
    If(Box<If>),
    For(Box<For>),
    /// `a & b`.
    Seq(Box<Node>, Box<Node>),
    /// Two lines of a block: run as [`Node::Seq`], echoed a line apart.
    Lines(Box<Node>, Box<Node>),
    /// `a && b`: b when a succeeded.
    And(Box<Node>, Box<Node>),
    /// `a || b`: b when a failed.
    Or(Box<Node>, Box<Node>),
    /// `a | b`.
    Pipe(Box<Node>, Box<Node>),
}

/// One command: its text with the redirections taken out (carets
/// removed, quotes kept), and the redirections in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Simple {
    pub text: String,
    pub redirects: Vec<Redirect>,
}

/// A redirection of one of the standard streams (0 in, 1 out, 2 error).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Redirect {
    pub fd: u8,
    pub target: Target,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// `< file`
    Read(String),
    /// `> file`
    Write(String),
    /// `>> file`
    Append(String),
    /// `>&n`: the same stream as n.
    Dup(u8),
}

/// `if [/i] [not] test command [else command]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct If {
    pub not: bool,
    pub ignore_case: bool,
    pub test: Test,
    pub then: Node,
    pub otherwise: Option<Node>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Test {
    ErrorLevel(String),
    Exist(String),
    Defined(String),
    CmdExtVersion(String),
    Compare(String, Op, String),
}

/// A comparison of `if`: `==` compares text, the others numbers when
/// both sides are numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Eq,
    Equ,
    Neq,
    Lss,
    Leq,
    Gtr,
    Geq,
}

/// `for [/d|/r [root]|/l|/f ["options"]] %v in (set) do command`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct For {
    pub kind: ForKind,
    pub var: char,
    /// The text between the parentheses.
    pub set: String,
    pub body: Node,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForKind {
    Items,
    Dirs,
    Recursive(Option<String>),
    Range,
    Lines(Option<String>),
}

/// Why a command line could not be parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// A block is still open at the end: more lines are needed.
    Incomplete,
    /// `X was unexpected at this time.`
    Unexpected(String),
    /// `The syntax of the command is incorrect.`
    Syntax,
}

impl ParseError {
    pub fn message(&self) -> String {
        match self {
            ParseError::Incomplete | ParseError::Syntax => "The syntax of the command is incorrect.".to_string(),
            ParseError::Unexpected(token) => format!("{token} was unexpected at this time."),
        }
    }
}

/// Parse a command line (after `%` expansion). Lines of a block are
/// separated by `\n`.
pub fn parse(text: &str) -> Result<Node, ParseError> {
    let mut parser = Parser { chars: text.chars().collect(), pos: 0, depth: 0 };
    let node = parser.sequence(false)?;
    Ok(node)
}

/// The characters that end a word of a command (besides the operators).
pub fn is_delimiter(c: char) -> bool {
    matches!(c, ' ' | '\t' | ',' | ';' | '=' | '\u{0B}' | '\u{0C}' | '\u{FF}')
}

fn seq(a: Node, b: Node) -> Node {
    match (a, b) {
        (Node::Nothing, b) => b,
        (a, Node::Nothing) => a,
        (a, b) => Node::Seq(Box::new(a), Box::new(b)),
    }
}

/// Wrap `node` in [`Node::Quiet`] when there is a command to run.
fn quiet(node: Node) -> Node {
    match node {
        Node::Nothing => Node::Nothing,
        other => Node::Quiet(Box::new(other)),
    }
}

fn is_block(mut node: &Node) -> bool {
    while let Node::Quiet(inner) = node {
        node = inner;
    }
    matches!(node, Node::Block(..))
}

/// [`seq`] of two lines of a block.
fn lines(a: Node, b: Node) -> Node {
    match (a, b) {
        (Node::Nothing, b) => b,
        (a, Node::Nothing) => a,
        (a, b) => Node::Lines(Box::new(a), Box::new(b)),
    }
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    /// How many blocks are open: `)` ends one only inside one.
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn starts_with(&self, text: &str) -> bool {
        text.chars().enumerate().all(|(i, c)| self.peek_at(i) == Some(c))
    }

    fn skip_blanks(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.pos += 1;
        }
    }

    fn skip_blank_lines(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.pos += 1;
        }
    }

    fn closes_block(&self, c: char) -> bool {
        c == ')' && self.depth > 0
    }

    /// The next word, lower-cased, without moving: the characters up to a
    /// delimiter, an operator, a quote or a parenthesis.
    fn peek_word(&self) -> String {
        let mut word = String::new();
        let mut i = self.pos;
        while let Some(&c) = self.chars.get(i) {
            if is_delimiter(c) || matches!(c, '&' | '|' | '<' | '>' | '(' | ')' | '\n' | '"' | '^') {
                break;
            }
            // A switch ends at the next one: `/d/r`.
            if c == '/' && i > self.pos {
                break;
            }
            word.extend(c.to_lowercase());
            i += 1;
        }
        word
    }

    /// Whether the next word is `keyword`, and what follows it lets it be
    /// one (`rem.` and `if(` count, `remark` does not).
    fn at_keyword(&self, keyword: &str) -> bool {
        let n = keyword.chars().count();
        let matches_word =
            (0..n).all(|i| self.peek_at(i).map(|c| c.to_ascii_lowercase()) == keyword.chars().nth(i));
        if !matches_word {
            return false;
        }
        match self.peek_at(n) {
            None => true,
            Some(c) => is_delimiter(c) || matches!(c, '(' | '\n' | '/' | '.' | ':' | '"' | '@'),
        }
    }

    fn take_at(&mut self) -> bool {
        let save = self.pos;
        while matches!(self.peek(), Some(c) if is_delimiter(c)) {
            self.pos += 1;
        }
        if self.peek() == Some('@') {
            self.pos += 1;
            true
        } else {
            self.pos = save;
            false
        }
    }

    fn sequence(&mut self, one_line: bool) -> Result<Node, ParseError> {
        let mut node = Node::Nothing;
        let mut newline = false;
        loop {
            if one_line {
                self.skip_blanks();
            } else {
                self.skip_blank_lines();
            }
            match self.peek() {
                None => break,
                Some(c) if self.closes_block(c) => break,
                Some('\n') if one_line => break,
                Some('&') => return Err(ParseError::Unexpected(self.operator_text())),
                Some('|') => return Err(ParseError::Unexpected(self.operator_text())),
                _ => {}
            }
            let item = if self.take_at() {
                quiet(self.sequence(true)?)
            } else {
                self.and_or()?
            };
            node = if newline { lines(node, item) } else { seq(node, item) };
            self.skip_blanks();
            match self.peek() {
                Some('&') => {
                    self.pos += 1;
                    newline = false;
                }
                Some('\n') if !one_line => newline = true,
                _ => break,
            }
        }
        Ok(node)
    }

    fn operator_text(&self) -> String {
        let c = self.peek().unwrap_or(' ');
        if self.peek_at(1) == Some(c) {
            format!("{c}{c}")
        } else {
            c.to_string()
        }
    }

    fn and_or(&mut self) -> Result<Node, ParseError> {
        let mut node = self.pipeline()?;
        loop {
            self.skip_blanks();
            let and = self.starts_with("&&");
            if !and && !self.starts_with("||") {
                break;
            }
            if node == Node::Nothing {
                return Err(ParseError::Unexpected(self.operator_text()));
            }
            self.pos += 2;
            let right = if self.take_at() { quiet(self.and_or()?) } else { self.pipeline()? };
            if right == Node::Nothing {
                return Err(ParseError::Syntax);
            }
            node = if and {
                Node::And(Box::new(node), Box::new(right))
            } else {
                Node::Or(Box::new(node), Box::new(right))
            };
        }
        Ok(node)
    }

    fn pipeline(&mut self) -> Result<Node, ParseError> {
        let mut node = self.command()?;
        loop {
            self.skip_blanks();
            if self.peek() != Some('|') || self.peek_at(1) == Some('|') {
                break;
            }
            if node == Node::Nothing {
                return Err(ParseError::Unexpected("|".to_string()));
            }
            self.pos += 1;
            let right = if self.take_at() { quiet(self.pipeline()?) } else { self.command()? };
            if right == Node::Nothing {
                return Err(ParseError::Syntax);
            }
            node = Node::Pipe(Box::new(node), Box::new(right));
        }
        Ok(node)
    }

    fn command(&mut self) -> Result<Node, ParseError> {
        if self.take_at() {
            return Ok(quiet(self.command()?));
        }
        while matches!(self.peek(), Some(c) if is_delimiter(c)) {
            self.pos += 1;
        }
        // Redirections before a block are the block's: `> f (echo a& echo
        // b)` writes both lines to f (pipe1621.cmd round 5, run
        // 51343220558: its batch files are made so).
        let save = self.pos;
        let mut leading = Vec::new();
        while let Some(fd) = self.next_redirect() {
            leading.push(self.redirect(fd)?);
        }
        if !leading.is_empty() {
            self.skip_blanks();
            if self.peek() == Some('(') {
                let mut block = self.block()?;
                if let Node::Block(_, redirects) = &mut block {
                    leading.append(redirects);
                    *redirects = leading;
                }
                return Ok(block);
            }
            self.pos = save;
        }
        let Some(c) = self.peek() else { return Ok(Node::Nothing) };
        match c {
            '(' => return self.block(),
            '\n' => return Ok(Node::Nothing),
            c if self.closes_block(c) => return Ok(Node::Nothing),
            '&' | '|' => return Ok(Node::Nothing),
            ':' => {
                self.skip_line();
                return Ok(Node::Nothing);
            }
            _ => {}
        }
        if self.at_keyword("rem") {
            // The rest of the line, operators and all: a command that
            // does nothing, echoed (`rem 1 ` each round of a for,
            // pipe1621.cmd round 4, #1658).
            let start = self.pos;
            self.skip_line();
            let text: String = self.chars[start..self.pos].iter().collect();
            return Ok(Node::Simple(Simple { text, redirects: Vec::new() }));
        }
        if self.at_keyword("if") {
            return self.parse_if();
        }
        if self.at_keyword("for") {
            return self.parse_for();
        }
        Ok(Node::Simple(self.simple()?))
    }

    fn skip_line(&mut self) {
        while let Some(c) = self.peek() {
            if c == '\n' {
                break;
            }
            self.pos += 1;
        }
    }

    fn block(&mut self) -> Result<Node, ParseError> {
        self.pos += 1;
        self.depth += 1;
        let body = self.sequence(false)?;
        self.skip_blank_lines();
        if self.peek() != Some(')') {
            return Err(ParseError::Incomplete);
        }
        self.pos += 1;
        self.depth -= 1;
        let mut redirects = Vec::new();
        loop {
            self.skip_blanks();
            match (self.peek(), self.peek_at(1)) {
                (Some('<' | '>'), _) => {
                    let c = self.peek().unwrap_or('>');
                    redirects.push(self.redirect(if c == '<' { 0 } else { 1 })?);
                }
                (Some(d), Some('<' | '>')) if d.is_ascii_digit() => {
                    self.pos += 1;
                    redirects.push(self.redirect(d as u8 - b'0')?);
                }
                _ => break,
            }
        }
        Ok(Node::Block(Box::new(body), redirects))
    }

    fn simple(&mut self) -> Result<Simple, ParseError> {
        let mut text = String::new();
        let mut redirects = Vec::new();
        while let Some(c) = self.peek() {
            match c {
                '"' => self.quoted(&mut text),
                '^' => {
                    self.pos += 1;
                    if let Some(next) = self.peek() {
                        if next != '\n' {
                            text.push(next);
                            self.pos += 1;
                        }
                    }
                }
                '&' | '|' | '\n' => break,
                c if self.closes_block(c) => break,
                '<' | '>' => {
                    let default = if c == '<' { 0 } else { 1 };
                    let fd = handle_digit(&text).unwrap_or(default);
                    if handle_digit(&text).is_some() {
                        text.pop();
                    }
                    redirects.push(self.redirect(fd)?);
                    // The blanks between two redirections are not the
                    // command's: `echo x <nul >>f 2>&1 ` echoes `x  `
                    // (pipe1621.cmd, cmdline-redirs).
                    while let Some(fd) = self.next_redirect() {
                        redirects.push(self.redirect(fd)?);
                    }
                    if text.is_empty() {
                        while matches!(self.peek(), Some(c) if is_delimiter(c)) {
                            self.pos += 1;
                        }
                    }
                }
                _ => {
                    text.push(c);
                    self.pos += 1;
                }
            }
        }
        Ok(Simple { text, redirects })
    }

    /// After a redirection: when only blanks stand before another one,
    /// skip them (and its handle's digit) and give its stream.
    fn next_redirect(&mut self) -> Option<u8> {
        let save = self.pos;
        self.skip_blanks();
        match (self.peek(), self.peek_at(1)) {
            (Some('<'), _) => return Some(0),
            (Some('>'), _) => return Some(1),
            (Some(d), Some('<' | '>')) if d.is_ascii_digit() => {
                self.pos += 1;
                return Some(d as u8 - b'0');
            }
            _ => {}
        }
        self.pos = save;
        None
    }

    /// Copy a quoted string with its quotes; an unclosed one runs to the
    /// end of the line.
    fn quoted(&mut self, out: &mut String) {
        out.push('"');
        self.pos += 1;
        while let Some(c) = self.peek() {
            if c == '\n' {
                return;
            }
            out.push(c);
            self.pos += 1;
            if c == '"' {
                return;
            }
        }
    }

    /// A redirection starting at its `<` or `>`.
    fn redirect(&mut self, fd: u8) -> Result<Redirect, ParseError> {
        let input = self.peek() == Some('<');
        self.pos += 1;
        let append = !input && self.peek() == Some('>');
        if append {
            self.pos += 1;
        }
        self.skip_blanks();
        if self.peek() == Some('&') {
            self.pos += 1;
            self.skip_blanks();
            return match self.peek() {
                Some(d) if d.is_ascii_digit() => {
                    self.pos += 1;
                    Ok(Redirect { fd, target: Target::Dup(d as u8 - b'0') })
                }
                _ => Err(ParseError::Syntax),
            };
        }
        let mut name = String::new();
        while let Some(c) = self.peek() {
            match c {
                '"' => self.quoted(&mut name),
                '^' => {
                    self.pos += 1;
                    if let Some(next) = self.peek() {
                        name.push(next);
                        self.pos += 1;
                    }
                }
                ' ' | '\t' | '&' | '|' | '<' | '>' | '\n' => break,
                c if self.closes_block(c) => break,
                _ => {
                    name.push(c);
                    self.pos += 1;
                }
            }
        }
        if name.is_empty() {
            return Err(ParseError::Syntax);
        }
        let target = if input {
            Target::Read(name)
        } else if append {
            Target::Append(name)
        } else {
            Target::Write(name)
        };
        Ok(Redirect { fd, target })
    }

    /// One operand of `if` or `for`: a word, with quoted parts kept.
    fn operand(&mut self) -> Result<String, ParseError> {
        while matches!(self.peek(), Some(' ' | '\t' | ',' | ';')) {
            self.pos += 1;
        }
        let mut word = String::new();
        while let Some(c) = self.peek() {
            match c {
                '"' => self.quoted(&mut word),
                '^' => {
                    self.pos += 1;
                    if let Some(next) = self.peek() {
                        word.push(next);
                        self.pos += 1;
                    }
                }
                c if is_delimiter(c) => break,
                '&' | '|' | '<' | '>' | '\n' | '(' | ')' => break,
                _ => {
                    word.push(c);
                    self.pos += 1;
                }
            }
        }
        if word.is_empty() {
            Err(ParseError::Syntax)
        } else {
            Ok(word)
        }
    }

    fn take_word(&mut self) -> String {
        let word = self.peek_word();
        self.pos += word.chars().count();
        word
    }

    fn parse_if(&mut self) -> Result<Node, ParseError> {
        self.pos += 2;
        let (mut not, mut ignore_case) = (false, false);
        loop {
            self.skip_blanks();
            if self.at_keyword("/i") {
                self.pos += 2;
                ignore_case = true;
            } else if self.at_keyword("not") {
                self.pos += 3;
                not = true;
            } else {
                break;
            }
        }
        self.skip_blanks();
        let test = if self.at_keyword("errorlevel") {
            self.pos += 10;
            Test::ErrorLevel(self.operand()?)
        } else if self.at_keyword("exist") {
            self.pos += 5;
            Test::Exist(self.operand()?)
        } else if self.at_keyword("defined") {
            self.pos += 7;
            Test::Defined(self.operand()?)
        } else if self.at_keyword("cmdextversion") {
            self.pos += 13;
            Test::CmdExtVersion(self.operand()?)
        } else {
            let left = self.operand()?;
            self.skip_blanks();
            let op = if self.starts_with("==") {
                while self.peek() == Some('=') {
                    self.pos += 1;
                }
                Op::Eq
            } else {
                let save = self.pos;
                match self.take_word().as_str() {
                    "equ" => Op::Equ,
                    "neq" => Op::Neq,
                    "lss" => Op::Lss,
                    "leq" => Op::Leq,
                    "gtr" => Op::Gtr,
                    "geq" => Op::Geq,
                    // No operator: what stands there was unexpected
                    // (`if nul echo x`: `echo was unexpected at this
                    // time.`, pipe1621.cmd cmdline-if-child).
                    _ => {
                        self.pos = save;
                        return Err(self.operand().map_or(ParseError::Syntax, ParseError::Unexpected));
                    }
                }
            };
            self.skip_blanks();
            let right = self.operand()?;
            Test::Compare(left, op, right)
        };
        let then = self.body()?;
        let mut otherwise = None;
        if is_block(&then) {
            let save = self.pos;
            self.skip_blanks();
            if self.at_keyword("else") {
                self.pos += 4;
                otherwise = Some(self.body()?);
            } else {
                self.pos = save;
            }
        }
        Ok(Node::If(Box::new(If { not, ignore_case, test, then, otherwise })))
    }

    /// The command of an `if`, an `else` or a `for`: the rest of the line
    /// (to the `)` of a block it is in), a block and what follows it with
    /// `|`, `&`, `&&` or `||` too: `for ... do (a) | b` pipes each round,
    /// `if 1==2 (a) & b` runs nothing, `if x (a) else (b) | c` pipes only
    /// the else part (pipe1621.cmd round 3, run 51320997194, #1630). A
    /// then-block followed by `else` ends there.
    fn body(&mut self) -> Result<Node, ParseError> {
        self.skip_blanks();
        match self.peek() {
            None | Some('\n') => Err(ParseError::Syntax),
            Some(c) if self.closes_block(c) => Err(ParseError::Syntax),
            _ => {
                let node = self.sequence(true)?;
                if node == Node::Nothing {
                    Err(ParseError::Syntax)
                } else {
                    Ok(node)
                }
            }
        }
    }

    fn parse_for(&mut self) -> Result<Node, ParseError> {
        self.pos += 3;
        let mut kind = ForKind::Items;
        loop {
            self.skip_blanks();
            if self.peek() != Some('/') {
                break;
            }
            match self.take_word().as_str() {
                "/d" => kind = ForKind::Dirs,
                "/l" => kind = ForKind::Range,
                "/r" => {
                    self.skip_blanks();
                    let root = if self.peek() == Some('%') { None } else { Some(self.operand()?) };
                    kind = ForKind::Recursive(root);
                }
                "/f" => {
                    self.skip_blanks();
                    let options = if self.peek() == Some('%') {
                        None
                    } else {
                        Some(path_unquote(&self.operand()?))
                    };
                    kind = ForKind::Lines(options);
                }
                word => return Err(ParseError::Unexpected(word.to_string())),
            }
        }
        self.skip_blanks();
        if self.peek() != Some('%') {
            return Err(ParseError::Syntax);
        }
        self.pos += 1;
        if self.peek() == Some('%') {
            self.pos += 1;
        }
        let var = match self.peek() {
            Some(c) if !c.is_whitespace() => c,
            _ => return Err(ParseError::Syntax),
        };
        self.pos += 1;
        self.skip_blanks();
        if self.take_word() != "in" {
            return Err(ParseError::Syntax);
        }
        self.skip_blanks();
        if self.peek() != Some('(') {
            return Err(ParseError::Syntax);
        }
        self.pos += 1;
        let lines = matches!(kind, ForKind::Lines(_));
        let mut set = String::new();
        let mut quote: Option<char> = None;
        loop {
            let Some(c) = self.peek() else { return Err(ParseError::Syntax) };
            self.pos += 1;
            match quote {
                Some(q) => {
                    if c == '^' && q != '"' {
                        if let Some(next) = self.peek() {
                            set.push(next);
                            self.pos += 1;
                        }
                        continue;
                    }
                    if c == q {
                        quote = None;
                    }
                    set.push(c);
                }
                None => match c {
                    ')' => break,
                    '^' => {
                        if let Some(next) = self.peek() {
                            set.push(next);
                            self.pos += 1;
                        }
                    }
                    '"' => {
                        quote = Some('"');
                        set.push(c);
                    }
                    '\'' | '`' if lines => {
                        quote = Some(c);
                        set.push(c);
                    }
                    '\n' => set.push(' '),
                    _ => set.push(c),
                },
            }
        }
        self.skip_blanks();
        if self.take_word() != "do" {
            return Err(ParseError::Syntax);
        }
        let body = self.body()?;
        Ok(Node::For(Box::new(For { kind, var, set, body })))
    }
}

/// The handle number a redirection's text ends with: a digit standing
/// alone (`echo x 2>nul`, but not `echo x2>nul`).
fn handle_digit(text: &str) -> Option<u8> {
    let mut chars = text.chars().rev();
    let digit = chars.next().filter(char::is_ascii_digit)?;
    match chars.next() {
        None => Some(digit as u8 - b'0'),
        Some(c) if is_delimiter(c) => Some(digit as u8 - b'0'),
        _ => None,
    }
}

fn path_unquote(text: &str) -> String {
    let text = text.strip_prefix('"').unwrap_or(text);
    text.strip_suffix('"').unwrap_or(text).to_string()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn simple(text: &str) -> Node {
        Node::Simple(Simple { text: text.to_string(), redirects: vec![] })
    }

    fn redirected(text: &str, redirects: Vec<Redirect>) -> Node {
        Node::Simple(Simple { text: text.to_string(), redirects })
    }

    fn out(name: &str) -> Redirect {
        Redirect { fd: 1, target: Target::Write(name.to_string()) }
    }

    #[test]
    fn a_plain_command_keeps_its_text() {
        assert_eq!(parse("echo  hello world ").unwrap(), simple("echo  hello world "));
        assert_eq!(parse("").unwrap(), Node::Nothing);
        assert_eq!(parse("   ").unwrap(), Node::Nothing);
    }

    #[test]
    fn operators_join_commands() {
        let a = || Box::new(simple("a "));
        assert_eq!(parse("a & b").unwrap(), Node::Seq(a(), Box::new(simple("b"))));
        assert_eq!(parse("a && b").unwrap(), Node::And(a(), Box::new(simple("b"))));
        assert_eq!(parse("a || b").unwrap(), Node::Or(a(), Box::new(simple("b"))));
        assert_eq!(parse("a | b").unwrap(), Node::Pipe(a(), Box::new(simple("b"))));
    }

    #[test]
    fn pipes_bind_tighter_than_and_which_binds_tighter_than_sequence() {
        let node = parse("a | b && c & d").unwrap();
        let pipe = Node::Pipe(Box::new(simple("a ")), Box::new(simple("b ")));
        let and = Node::And(Box::new(pipe), Box::new(simple("c ")));
        assert_eq!(node, Node::Seq(Box::new(and), Box::new(simple("d"))));
    }

    #[test]
    fn quotes_and_carets_protect_operators() {
        assert_eq!(parse("echo \"a & b\"").unwrap(), simple("echo \"a & b\""));
        assert_eq!(parse("echo a ^& b ^| c ^^").unwrap(), simple("echo a & b | c ^"));
        assert_eq!(parse("echo ^>x").unwrap(), simple("echo >x"));
    }

    #[test]
    fn redirections_are_taken_out_of_the_text() {
        assert_eq!(parse("echo hi > out.txt").unwrap(), redirected("echo hi ", vec![out("out.txt")]));
        assert_eq!(parse("echo hi>out.txt").unwrap(), redirected("echo hi", vec![out("out.txt")]));
        assert_eq!(
            parse("dir >> \"my log.txt\" 2>&1").unwrap(),
            // The blank between the two redirections is not the text's
            // (pipe1621.cmd cmdline-redirs, #1632).
            redirected(
                "dir ",
                vec![
                    Redirect { fd: 1, target: Target::Append("\"my log.txt\"".to_string()) },
                    Redirect { fd: 2, target: Target::Dup(1) },
                ]
            )
        );
        assert_eq!(
            parse("sort < in.txt 2> nul").unwrap(),
            redirected(
                "sort ",
                vec![
                    Redirect { fd: 0, target: Target::Read("in.txt".to_string()) },
                    Redirect { fd: 2, target: Target::Write("nul".to_string()) },
                ]
            )
        );
        assert_eq!(
            parse("echo err 1>&2").unwrap(),
            redirected("echo err ", vec![Redirect { fd: 1, target: Target::Dup(2) }])
        );
        // A digit glued to a word stays text.
        assert_eq!(parse("echo x2>f").unwrap(), redirected("echo x2", vec![out("f")]));
        assert_eq!(parse("echo hi >").unwrap_err(), ParseError::Syntax);
    }

    #[test]
    fn blocks_span_lines_and_take_redirections() {
        let node = parse("(\n echo a\n echo b\n) > f.txt").unwrap();
        let body = Node::Lines(Box::new(simple("echo a")), Box::new(simple("echo b")));
        assert_eq!(node, Node::Block(Box::new(body), vec![out("f.txt")]));
        assert_eq!(parse("(echo a").unwrap_err(), ParseError::Incomplete);
        // A closing parenthesis ends the block even unquoted in a command.
        let node = parse("(echo (x) & echo y").unwrap();
        let block = Node::Block(Box::new(simple("echo (x")), vec![]);
        assert_eq!(node, Node::Seq(Box::new(block), Box::new(simple("echo y"))));
        // Outside a block it is text.
        assert_eq!(parse("echo (x)").unwrap(), simple("echo (x)"));
    }

    #[test]
    fn at_signs_and_comments() {
        let q = |node: Node| Node::Quiet(Box::new(node));
        assert_eq!(parse("@echo off").unwrap(), q(simple("echo off")));
        assert_eq!(parse("@@echo off").unwrap(), q(q(simple("echo off"))));
        assert_eq!(parse("rem a & b | c").unwrap(), simple("rem a & b | c"));
        assert_eq!(parse(":: comment").unwrap(), Node::Nothing);
        assert_eq!(parse("@:: comment").unwrap(), Node::Nothing);
        assert_eq!(parse("remark x").unwrap(), simple("remark x"));
        let node = parse("(\nrem )\necho x\n)").unwrap();
        let body = Node::Lines(Box::new(simple("rem )")), Box::new(simple("echo x")));
        assert_eq!(node, Node::Block(Box::new(body), vec![]));
        let seq_ab = || Node::Seq(Box::new(simple("echo a")), Box::new(simple("echo b")));
        assert_eq!(parse("@(echo a& echo b)").unwrap(), q(Node::Block(Box::new(seq_ab()), vec![])));
        assert_eq!(parse("(@echo a& echo b)").unwrap(), Node::Block(Box::new(q(seq_ab())), vec![]));
        assert_eq!(parse("@if 1==1 echo x").unwrap(), q(parse("if 1==1 echo x").unwrap()));
        assert_eq!(parse("@for %i in (a) do echo %i").unwrap(), q(parse("for %i in (a) do echo %i").unwrap()));
        assert_eq!(
            parse("if 1==2 @(echo a) else @(echo b)").unwrap(),
            Node::If(Box::new(If {
                not: false,
                ignore_case: false,
                test: Test::Compare("1".into(), Op::Eq, "2".into()),
                then: q(Node::Block(Box::new(simple("echo a")), vec![])),
                otherwise: Some(q(Node::Block(Box::new(simple("echo b")), vec![]))),
            }))
        );
    }

    #[test]
    fn misplaced_operators_are_unexpected() {
        assert_eq!(parse("& echo").unwrap_err(), ParseError::Unexpected("&".to_string()));
        assert_eq!(parse("|| echo").unwrap_err(), ParseError::Unexpected("||".to_string()));
        assert_eq!(parse("| x").unwrap_err(), ParseError::Unexpected("|".to_string()));
        assert_eq!(parse("echo a |").unwrap_err(), ParseError::Syntax);
        assert_eq!(parse("echo a &&").unwrap_err(), ParseError::Syntax);
        assert_eq!(ParseError::Unexpected("&".into()).message(), "& was unexpected at this time.");
    }

    #[test]
    fn if_takes_the_rest_of_the_line() {
        let Node::If(node) = parse("if /i not \"%a%\"==\"x\" echo a & echo b").unwrap() else { panic!() };
        assert!(node.not && node.ignore_case);
        assert_eq!(node.test, Test::Compare("\"%a%\"".into(), Op::Eq, "\"x\"".into()));
        assert_eq!(node.then, Node::Seq(Box::new(simple("echo a ")), Box::new(simple("echo b"))));
        assert_eq!(node.otherwise, None);
        // `else` after a plain command is text.
        let Node::If(node) = parse("if 1==1 echo a else echo b").unwrap() else { panic!() };
        assert_eq!(node.then, simple("echo a else echo b"));
    }

    #[test]
    fn if_tests() {
        let test = |line: &str| match parse(line).unwrap() {
            Node::If(node) => node.test,
            other => panic!("{other:?}"),
        };
        assert_eq!(test("if errorlevel 1 echo x"), Test::ErrorLevel("1".into()));
        assert_eq!(test("if exist \"a b.txt\" echo x"), Test::Exist("\"a b.txt\"".into()));
        assert_eq!(test("if defined PATH echo x"), Test::Defined("PATH".into()));
        assert_eq!(test("if 3 GEQ 2 echo x"), Test::Compare("3".into(), Op::Geq, "2".into()));
        assert_eq!(test("if a == b echo x"), Test::Compare("a".into(), Op::Eq, "b".into()));
        assert_eq!(test("if cmdextversion 2 echo x"), Test::CmdExtVersion("2".into()));
        assert_eq!(parse("if a echo x").unwrap_err(), ParseError::Unexpected("echo".into()));
        assert_eq!(parse("if \"a\" \"b\" echo x").unwrap_err(), ParseError::Unexpected("\"b\"".into()));
        assert_eq!(parse("if a").unwrap_err(), ParseError::Syntax);
        assert_eq!(parse("if a==b").unwrap_err(), ParseError::Syntax);
    }

    #[test]
    fn if_else_with_blocks() {
        let Node::If(node) = parse("if a==b (echo 1) else (echo 2)").unwrap() else { panic!() };
        assert_eq!(node.then, Node::Block(Box::new(simple("echo 1")), vec![]));
        assert_eq!(node.otherwise, Some(Node::Block(Box::new(simple("echo 2")), vec![])));
        let Node::If(node) = parse("if a==b (\n echo 1\n) else if c==d (echo 2) else echo 3").unwrap() else {
            panic!()
        };
        let Some(Node::If(inner)) = node.otherwise else { panic!() };
        assert_eq!(inner.otherwise, Some(simple("echo 3")));
        // An if inside a block ends at the line's end.
        let node = parse("(\nif 1==1 echo a\necho b\n)").unwrap();
        let Node::Block(body, _) = node else { panic!() };
        assert!(matches!(*body, Node::Lines(..)));
    }

    #[test]
    fn operators_after_an_if_or_for_body_belong_to_it() {
        // pipe1621.cmd round 3 (#1630): the else part, or the then part
        // without an else, or the for body, takes the rest of the line.
        let block = |text: &str| Node::Block(Box::new(simple(text)), vec![]);
        let Node::If(node) = parse("if 1==1 (echo t) else (echo e) | findstr /n .").unwrap() else { panic!() };
        assert_eq!(node.then, block("echo t"));
        assert_eq!(node.otherwise, Some(Node::Pipe(Box::new(block("echo e")), Box::new(simple("findstr /n .")))));
        let Node::If(node) = parse("if 1==2 (echo t) & echo after4").unwrap() else { panic!() };
        assert_eq!(node.then, Node::Seq(Box::new(block("echo t")), Box::new(simple("echo after4"))));
        assert_eq!(node.otherwise, None);
        let Node::If(node) = parse("if 1==2 (echo t) || echo or5").unwrap() else { panic!() };
        assert!(matches!(node.then, Node::Or(..)));
        let Node::If(node) = parse("if 1==1 (echo t) else (echo e) && echo and1").unwrap() else { panic!() };
        assert!(matches!(node.otherwise, Some(Node::And(..))));
        let Node::If(node) = parse("if 1==2 (a) else if 1==1 (b) else (c) | d").unwrap() else { panic!() };
        let Some(Node::If(inner)) = &node.otherwise else { panic!() };
        assert!(matches!(inner.otherwise, Some(Node::Pipe(..))));
        // A redirection after the else block is the else block's.
        let Node::If(node) = parse("if 1==1 (echo t1) else (echo e1) >r.txt").unwrap() else { panic!() };
        assert_eq!(node.then, block("echo t1"));
        assert!(matches!(node.otherwise, Some(Node::Block(_, ref r)) if r.len() == 1));
        let Node::For(node) = parse("for %i in (a b) do (echo %i) | findstr /n .").unwrap() else { panic!() };
        assert!(matches!(node.body, Node::Pipe(..)));
        let Node::For(node) = parse("for %i in (a b) do (echo %i) & echo after").unwrap() else { panic!() };
        assert!(matches!(node.body, Node::Seq(..)));
        // In a block, the body ends at the block's `)`.
        let Node::Pipe(left, _) = parse("(if 1==1 (echo a) else (echo b)) | more").unwrap() else { panic!() };
        assert!(matches!(*left, Node::Block(..)));
    }

    #[test]
    fn for_loops() {
        let Node::For(node) = parse("for %i in (a b *.txt) do echo %i & echo x").unwrap() else { panic!() };
        assert_eq!((node.kind, node.var, node.set.as_str()), (ForKind::Items, 'i', "a b *.txt"));
        assert!(matches!(node.body, Node::Seq(..)));
        let Node::For(node) = parse("for /f \"tokens=1,2 delims=,\" %%a in ('dir /b ^| sort') do (echo %%a)").unwrap()
        else {
            panic!()
        };
        assert_eq!(node.kind, ForKind::Lines(Some("tokens=1,2 delims=,".into())));
        assert_eq!(node.var, 'a');
        assert_eq!(node.set, "'dir /b | sort'");
        let Node::For(node) = parse("for /r C:\\x %f in (*.c) do echo %f").unwrap() else { panic!() };
        assert_eq!(node.kind, ForKind::Recursive(Some("C:\\x".into())));
        let Node::For(node) = parse("for /l %n in (1,1,5) do echo %n").unwrap() else { panic!() };
        assert_eq!((node.kind, node.set.as_str()), (ForKind::Range, "1,1,5"));
        let Node::For(node) = parse("for /d %d in (*) do echo %d").unwrap() else { panic!() };
        assert_eq!(node.kind, ForKind::Dirs);
        assert_eq!(parse("for %i in (a) echo").unwrap_err(), ParseError::Syntax);
        assert_eq!(parse("for %i in (a) do (\necho %i").unwrap_err(), ParseError::Incomplete);
    }
}
