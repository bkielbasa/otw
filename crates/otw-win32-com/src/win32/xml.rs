//! XML documents: a parser, the node tree MSXML's DOM objects stand for
//! (`msxml`), XPath location paths over it, and writing a tree back out.
//!
//! What programs give MSXML: UTF-8 or UTF-16 text (with or without a byte
//! order mark), elements with attributes, text, CDATA sections, comments
//! and processing instructions, the five named entities and character
//! references. A document type declaration is skipped. Whitespace-only text
//! is dropped, as MSXML does unless `preserveWhiteSpace` is set.
//!
//! The XPath is the part installers use (WiX's Burn and its bootstrapper
//! applications): absolute and relative paths of child, descendant
//! (`//`), self (`.`), parent (`..`) and attribute (`@`) steps; names, `*`,
//! `text()` and `node()`; predicates of a position, an attribute's or a
//! child's presence or value (`[@Id='x']`), joined with `and` / `or`; and
//! unions (`a|b`). Names match on their local part, so a document's default
//! namespace needs no prefix.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// What a node is (MSXML's DOMNodeType numbers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Element = 1,
    Attribute = 2,
    Text = 3,
    CData = 4,
    Pi = 7,
    Comment = 8,
    Document = 9,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: Kind,
    /// Element and attribute names, a processing instruction's target.
    pub name: String,
    /// Attribute values, text, comments.
    pub value: String,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub attributes: Vec<usize>,
    /// An element written with an end tag (`<a></a>`), which an empty one
    /// keeps when written out, as MSXML does (`<a/>` otherwise).
    pub end_tag: bool,
}

impl Node {
    fn new(kind: Kind, name: &str, value: &str) -> Self {
        Self { kind, name: name.into(), value: value.into(), parent: None, children: Vec::new(), attributes: Vec::new(), end_tag: false }
    }
}

/// Why a document did not parse, and where (1-based line and column).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub reason: String,
    pub line: u32,
    pub column: u32,
}

/// A document: node 0 is the document node.
#[derive(Clone, Debug)]
pub struct Document {
    pub nodes: Vec<Node>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

/// Decode a document's bytes by its byte order mark (UTF-8 without one).
pub fn decode(bytes: &[u8]) -> String {
    let units = |big: bool| -> String {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| if big { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) })
            .collect();
        String::from_utf16_lossy(&units)
    };
    if bytes.starts_with(&[0xFF, 0xFE]) {
        units(false)
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        units(true)
    } else if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else if bytes.len() >= 4 && bytes[0] == b'<' && bytes[1] == 0 {
        // UTF-16LE without a mark.
        String::from_utf16_lossy(&bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else {
        match core::str::from_utf8(bytes) {
            Ok(text) => text.into(),
            // Not UTF-8: a single-byte code page, read as Latin-1.
            Err(_) => bytes.iter().map(|&b| b as char).collect(),
        }
    }
}

/// The local part of a qualified name (`burn:Chain` → `Chain`).
pub fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn escape(text: &str, attribute: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' if attribute => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn error(&self, reason: &str) -> ParseError {
        let before = &self.text[..self.at];
        let line = before.matches('\n').count() as u32 + 1;
        let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) as u32 + 1;
        ParseError { reason: reason.into(), line, column }
    }

    fn eat(&mut self, prefix: &str) -> bool {
        if self.rest().starts_with(prefix) {
            self.at += prefix.len();
            true
        } else {
            false
        }
    }

    fn skip_space(&mut self) {
        let rest = self.rest();
        self.at += rest.len() - rest.trim_start().len();
    }

    /// Everything up to `end`, which is consumed.
    fn until(&mut self, end: &str, what: &str) -> Result<&'a str, ParseError> {
        let Some(found) = self.rest().find(end) else {
            return Err(self.error(&format!("unterminated {what}")));
        };
        let text = &self.rest()[..found];
        self.at += found + end.len();
        Ok(text)
    }

    fn name(&mut self) -> Result<&'a str, ParseError> {
        let rest = self.rest();
        let length = rest
            .char_indices()
            .find(|&(i, c)| !(c.is_alphanumeric() || matches!(c, '_' | ':' | '-' | '.') || (i > 0 && c == '\u{B7}')))
            .map_or(rest.len(), |(i, _)| i);
        if length == 0 || rest.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.') {
            return Err(self.error("a name was expected"));
        }
        self.at += length;
        Ok(&rest[..length])
    }

    fn unescape(&self, text: &str) -> Result<String, ParseError> {
        if !text.contains('&') {
            return Ok(text.into());
        }
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find('&') {
            out.push_str(&rest[..at]);
            rest = &rest[at + 1..];
            let Some(end) = rest.find(';') else {
                return Err(self.error("an entity reference is not terminated"));
            };
            let entity = &rest[..end];
            let c = match entity {
                "lt" => '<',
                "gt" => '>',
                "amp" => '&',
                "quot" => '"',
                "apos" => '\'',
                _ => {
                    let code = if let Some(hex) = entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X")) {
                        u32::from_str_radix(hex, 16).ok()
                    } else if let Some(decimal) = entity.strip_prefix('#') {
                        decimal.parse().ok()
                    } else {
                        None
                    };
                    match code.and_then(char::from_u32) {
                        Some(c) => c,
                        None => return Err(self.error(&format!("unknown entity '{entity}'"))),
                    }
                }
            };
            out.push(c);
            rest = &rest[end + 1..];
        }
        out.push_str(rest);
        Ok(out)
    }
}

impl Document {
    pub fn new() -> Self {
        Self { nodes: vec![Node::new(Kind::Document, "#document", "")] }
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, ParseError> {
        Self::parse_str(&decode(bytes))
    }

    pub fn parse_str(text: &str) -> Result<Self, ParseError> {
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        let mut doc = Self::new();
        let mut parser = Parser { text, at: 0 };
        let mut open: Vec<usize> = vec![0];
        loop {
            let parent = *open.last().unwrap();
            if parser.at >= text.len() {
                break;
            }
            if parser.eat("<?") {
                let target = parser.name()?.to_string();
                let body = parser.until("?>", "processing instruction")?.trim().to_string();
                if !target.eq_ignore_ascii_case("xml") {
                    let node = doc.add(Kind::Pi, &target, &body);
                    doc.append(parent, node);
                }
            } else if parser.eat("<!--") {
                let body = parser.until("-->", "comment")?.to_string();
                let node = doc.add(Kind::Comment, "#comment", &body);
                doc.append(parent, node);
            } else if parser.eat("<![CDATA[") {
                let body = parser.until("]]>", "CDATA section")?.to_string();
                if parent == 0 {
                    return Err(parser.error("text outside the document element"));
                }
                let node = doc.add(Kind::CData, "#cdata-section", &body);
                doc.append(parent, node);
            } else if parser.eat("<!DOCTYPE") {
                // Skip it, with an internal subset if there is one.
                let mut depth = 0;
                loop {
                    let Some(c) = parser.rest().chars().next() else {
                        return Err(parser.error("unterminated document type declaration"));
                    };
                    parser.at += c.len_utf8();
                    match c {
                        '[' => depth += 1,
                        ']' => depth -= 1,
                        '>' if depth == 0 => break,
                        _ => {}
                    }
                }
            } else if parser.eat("</") {
                let name = parser.name()?;
                parser.skip_space();
                if !parser.eat(">") {
                    return Err(parser.error("'>' was expected"));
                }
                if parent == 0 || doc.nodes[parent].name != name {
                    return Err(parser.error(&format!("end tag '{name}' does not match the start tag")));
                }
                open.pop();
            } else if parser.eat("<") {
                let name = parser.name()?.to_string();
                if parent == 0 && doc.nodes[0].children.iter().any(|&c| doc.nodes[c].kind == Kind::Element) {
                    return Err(parser.error("only one top level element is allowed"));
                }
                let element = doc.add(Kind::Element, &name, "");
                doc.append(parent, element);
                loop {
                    parser.skip_space();
                    if parser.eat("/>") {
                        break;
                    }
                    if parser.eat(">") {
                        doc.nodes[element].end_tag = true;
                        open.push(element);
                        break;
                    }
                    let attribute = parser.name()?.to_string();
                    parser.skip_space();
                    if !parser.eat("=") {
                        return Err(parser.error("'=' was expected"));
                    }
                    parser.skip_space();
                    let quote = if parser.eat("\"") {
                        "\""
                    } else if parser.eat("'") {
                        "'"
                    } else {
                        return Err(parser.error("a quoted value was expected"));
                    };
                    let raw = parser.until(quote, "attribute value")?;
                    let value = parser.unescape(raw)?;
                    if doc.attribute_node(element, &attribute).is_some() {
                        return Err(parser.error(&format!("duplicate attribute '{attribute}'")));
                    }
                    let node = doc.add(Kind::Attribute, &attribute, &value);
                    doc.nodes[node].parent = Some(element);
                    doc.nodes[element].attributes.push(node);
                }
            } else {
                let end = parser.rest().find('<').unwrap_or(parser.rest().len());
                let raw = &parser.rest()[..end];
                parser.at += end;
                if raw.trim().is_empty() {
                    continue;
                }
                if parent == 0 {
                    return Err(parser.error("text outside the document element"));
                }
                let value = parser.unescape(raw)?;
                let node = doc.add(Kind::Text, "#text", &value);
                doc.append(parent, node);
            }
        }
        if open.len() > 1 {
            return Err(parser.error(&format!("element '{}' is not closed", doc.nodes[*open.last().unwrap()].name)));
        }
        if doc.root().is_none() {
            return Err(parser.error("the document has no element"));
        }
        Ok(doc)
    }

    /// A new node, not yet in the tree.
    pub fn add(&mut self, kind: Kind, name: &str, value: &str) -> usize {
        self.nodes.push(Node::new(kind, name, value));
        self.nodes.len() - 1
    }

    /// Put `child` last among `parent`'s children (taking it from where it
    /// was).
    pub fn append(&mut self, parent: usize, child: usize) {
        self.detach(child);
        self.nodes[child].parent = Some(parent);
        self.nodes[parent].children.push(child);
    }

    /// Put `child` before `before` among `parent`'s children.
    pub fn insert_before(&mut self, parent: usize, child: usize, before: usize) {
        self.detach(child);
        self.nodes[child].parent = Some(parent);
        let at = self.nodes[parent].children.iter().position(|&c| c == before).unwrap_or(self.nodes[parent].children.len());
        self.nodes[parent].children.insert(at, child);
    }

    /// Take a node out of its parent's children.
    pub fn detach(&mut self, node: usize) {
        if let Some(parent) = self.nodes[node].parent.take() {
            self.nodes[parent].children.retain(|&c| c != node);
        }
    }

    /// The document element.
    pub fn root(&self) -> Option<usize> {
        self.nodes[0].children.iter().copied().find(|&c| self.nodes[c].kind == Kind::Element)
    }

    pub fn attribute_node(&self, element: usize, name: &str) -> Option<usize> {
        self.nodes[element].attributes.iter().copied().find(|&a| self.nodes[a].name == name)
    }

    pub fn attribute(&self, element: usize, name: &str) -> Option<&str> {
        self.attribute_node(element, name).map(|a| self.nodes[a].value.as_str())
    }

    /// Set (or add) an attribute.
    pub fn set_attribute(&mut self, element: usize, name: &str, value: &str) {
        match self.attribute_node(element, name) {
            Some(attribute) => self.nodes[attribute].value = value.into(),
            None => {
                let attribute = self.add(Kind::Attribute, name, value);
                self.nodes[attribute].parent = Some(element);
                self.nodes[element].attributes.push(attribute);
            }
        }
    }

    pub fn remove_attribute(&mut self, element: usize, name: &str) {
        if let Some(attribute) = self.attribute_node(element, name) {
            self.nodes[element].attributes.retain(|&a| a != attribute);
        }
    }

    /// The text of a node and its descendants.
    pub fn text(&self, node: usize) -> String {
        let n = &self.nodes[node];
        match n.kind {
            Kind::Attribute | Kind::Text | Kind::CData | Kind::Comment | Kind::Pi => n.value.clone(),
            Kind::Element | Kind::Document => {
                let mut out = String::new();
                for &child in &n.children {
                    if matches!(self.nodes[child].kind, Kind::Element | Kind::Text | Kind::CData) {
                        out.push_str(&self.text(child));
                    }
                }
                out
            }
        }
    }

    /// Replace a node's content with text (an element's children become
    /// one text node).
    pub fn set_text(&mut self, node: usize, text: &str) {
        match self.nodes[node].kind {
            Kind::Element => {
                for child in core::mem::take(&mut self.nodes[node].children) {
                    self.nodes[child].parent = None;
                }
                if !text.is_empty() {
                    let child = self.add(Kind::Text, "#text", text);
                    self.append(node, child);
                }
            }
            Kind::Document => {}
            _ => self.nodes[node].value = text.into(),
        }
    }

    /// The node written as XML.
    pub fn xml(&self, node: usize) -> String {
        let mut out = String::new();
        self.write(node, &mut out);
        out
    }

    fn write(&self, node: usize, out: &mut String) {
        let n = &self.nodes[node];
        match n.kind {
            Kind::Document => {
                for &child in &n.children {
                    self.write(child, out);
                    out.push_str("\r\n");
                }
            }
            Kind::Element => {
                out.push('<');
                out.push_str(&n.name);
                for &a in &n.attributes {
                    out.push_str(&format!(" {}=\"{}\"", self.nodes[a].name, escape(&self.nodes[a].value, true)));
                }
                if n.children.is_empty() && !n.end_tag {
                    out.push_str("/>");
                } else {
                    out.push('>');
                    for &child in &n.children {
                        self.write(child, out);
                    }
                    out.push_str(&format!("</{}>", n.name));
                }
            }
            Kind::Attribute => out.push_str(&format!("{}=\"{}\"", n.name, escape(&n.value, true))),
            Kind::Text => out.push_str(&escape(&n.value, false)),
            Kind::CData => out.push_str(&format!("<![CDATA[{}]]>", n.value)),
            Kind::Comment => out.push_str(&format!("<!--{}-->", n.value)),
            Kind::Pi => out.push_str(&format!("<?{} {}?>", n.name, n.value)),
        }
    }

    /// Nodes in document order from `node` down (itself first).
    fn descendants(&self, node: usize, out: &mut Vec<usize>) {
        out.push(node);
        for &child in &self.nodes[node].children {
            self.descendants(child, out);
        }
    }

    /// The nodes an XPath expression selects from `context`, in document
    /// order.
    pub fn select(&self, context: usize, expression: &str) -> Result<Vec<usize>, String> {
        let tokens = tokenize(expression)?;
        let mut parser = XPath { tokens: &tokens, at: 0 };
        let expr = parser.union()?;
        if parser.at != tokens.len() {
            return Err(format!("unexpected '{:?}' in '{expression}'", tokens[parser.at]));
        }
        let mut found = self.evaluate(context, &expr);
        let mut order = Vec::new();
        self.descendants(0, &mut order);
        let mut rank = vec![usize::MAX; self.nodes.len()];
        for (index, &node) in order.iter().enumerate() {
            rank[node] = index * 2;
            for &a in &self.nodes[node].attributes {
                rank[a] = index * 2 + 1;
            }
        }
        found.sort_by_key(|&n| (rank[n], n));
        found.dedup();
        Ok(found)
    }

    fn evaluate(&self, context: usize, expr: &Expr) -> Vec<usize> {
        match expr {
            Expr::Union(parts) => parts.iter().flat_map(|part| self.evaluate(context, part)).collect(),
            Expr::Path { absolute, steps } => {
                let mut current = vec![if *absolute { 0 } else { context }];
                for step in steps {
                    let mut next = Vec::new();
                    for &node in &current {
                        let mut candidates = Vec::new();
                        match step.axis {
                            Axis::Child => candidates.extend(self.nodes[node].children.iter().copied()),
                            Axis::DescendantOrSelf => {
                                let mut all = Vec::new();
                                self.descendants(node, &mut all);
                                candidates.extend(all);
                            }
                            Axis::SelfNode => candidates.push(node),
                            Axis::Parent => candidates.extend(self.nodes[node].parent),
                            Axis::Attribute => candidates.extend(self.nodes[node].attributes.iter().copied()),
                        }
                        let mut matched: Vec<usize> = candidates.into_iter().filter(|&c| self.test(c, step)).collect();
                        for predicate in &step.predicates {
                            let total = matched.len();
                            matched = matched
                                .into_iter()
                                .enumerate()
                                .filter(|&(index, n)| self.predicate(n, index + 1, total, predicate))
                                .map(|(_, n)| n)
                                .collect();
                        }
                        next.extend(matched);
                    }
                    next.dedup();
                    current = next;
                }
                current
            }
        }
    }

    fn test(&self, node: usize, step: &Step) -> bool {
        let n = &self.nodes[node];
        match &step.test {
            Test::Node => step.axis != Axis::Attribute || n.kind == Kind::Attribute,
            Test::Text => matches!(n.kind, Kind::Text | Kind::CData),
            Test::Any => match step.axis {
                Axis::Attribute => n.kind == Kind::Attribute,
                _ => n.kind == Kind::Element,
            },
            Test::Name(name) => {
                let wanted = if step.axis == Axis::Attribute { Kind::Attribute } else { Kind::Element };
                n.kind == wanted && local(&n.name) == local(name)
            }
        }
    }

    fn value(&self, node: usize, operand: &Operand) -> Vec<String> {
        match operand {
            Operand::Literal(text) => vec![text.clone()],
            Operand::Path(path) => self.evaluate(node, path).into_iter().map(|n| self.text(n)).collect(),
        }
    }

    fn predicate(&self, node: usize, position: usize, total: usize, predicate: &Predicate) -> bool {
        match predicate {
            Predicate::Position(wanted) => position == *wanted,
            Predicate::Last => position == total,
            Predicate::Exists(path) => !self.evaluate(node, path).is_empty(),
            Predicate::Compare(left, equal, right) => {
                let (left, right) = (self.value(node, left), self.value(node, right));
                left.iter().any(|l| right.iter().any(|r| (l == r) == *equal))
            }
            Predicate::Not(inner) => !self.predicate(node, position, total, inner),
            Predicate::And(a, b) => self.predicate(node, position, total, a) && self.predicate(node, position, total, b),
            Predicate::Or(a, b) => self.predicate(node, position, total, a) || self.predicate(node, position, total, b),
        }
    }
}

// ── XPath ─────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Slash,
    DoubleSlash,
    Dot,
    DotDot,
    At,
    Star,
    Pipe,
    Open,
    Close,
    OpenParen,
    CloseParen,
    Equal,
    NotEqual,
    Name(String),
    Literal(String),
    Number(usize),
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        i += 1;
        tokens.push(match c {
            ' ' | '\t' | '\r' | '\n' => continue,
            '/' if next == Some('/') => {
                i += 1;
                Token::DoubleSlash
            }
            '/' => Token::Slash,
            '.' if next == Some('.') => {
                i += 1;
                Token::DotDot
            }
            '.' => Token::Dot,
            '@' => Token::At,
            '*' => Token::Star,
            '|' => Token::Pipe,
            '[' => Token::Open,
            ']' => Token::Close,
            '(' => Token::OpenParen,
            ')' => Token::CloseParen,
            '=' => Token::Equal,
            '!' if next == Some('=') => {
                i += 1;
                Token::NotEqual
            }
            '\'' | '"' => {
                let start = i;
                while i < chars.len() && chars[i] != c {
                    i += 1;
                }
                if i >= chars.len() {
                    return Err(format!("unterminated string in '{text}'"));
                }
                i += 1;
                Token::Literal(chars[start..i - 1].iter().collect())
            }
            c if c.is_ascii_digit() => {
                let start = i - 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                Token::Number(chars[start..i].iter().collect::<String>().parse().unwrap_or(0))
            }
            c if c.is_alphabetic() || c == '_' => {
                let start = i - 1;
                while i < chars.len() && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '-' | '.' | ':')) {
                    i += 1;
                }
                Token::Name(chars[start..i].iter().collect())
            }
            _ => return Err(format!("unexpected '{c}' in '{text}'")),
        });
    }
    Ok(tokens)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    Child,
    DescendantOrSelf,
    SelfNode,
    Parent,
    Attribute,
}

#[derive(Clone, Debug)]
enum Test {
    Name(String),
    Any,
    Text,
    Node,
}

#[derive(Clone, Debug)]
struct Step {
    axis: Axis,
    test: Test,
    predicates: Vec<Predicate>,
}

#[derive(Clone, Debug)]
enum Expr {
    Union(Vec<Expr>),
    Path { absolute: bool, steps: Vec<Step> },
}

#[derive(Clone, Debug)]
enum Operand {
    Literal(String),
    Path(Expr),
}

#[derive(Clone, Debug)]
enum Predicate {
    Position(usize),
    Last,
    Exists(Expr),
    Compare(Operand, bool, Operand),
    Not(Box<Predicate>),
    And(Box<Predicate>, Box<Predicate>),
    Or(Box<Predicate>, Box<Predicate>),
}

struct XPath<'a> {
    tokens: &'a [Token],
    at: usize,
}

impl XPath<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn eat(&mut self, token: &Token) -> bool {
        if self.peek() == Some(token) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn union(&mut self) -> Result<Expr, String> {
        let mut parts = vec![self.path()?];
        while self.eat(&Token::Pipe) {
            parts.push(self.path()?);
        }
        Ok(if parts.len() == 1 { parts.pop().unwrap() } else { Expr::Union(parts) })
    }

    fn path(&mut self) -> Result<Expr, String> {
        let mut steps = Vec::new();
        let absolute = match self.peek() {
            Some(Token::Slash) => {
                self.at += 1;
                if !self.starts_step() {
                    // "/" alone: the document.
                    return Ok(Expr::Path { absolute: true, steps });
                }
                true
            }
            Some(Token::DoubleSlash) => {
                self.at += 1;
                steps.push(Step { axis: Axis::DescendantOrSelf, test: Test::Node, predicates: Vec::new() });
                true
            }
            _ => false,
        };
        steps.push(self.step()?);
        loop {
            if self.eat(&Token::Slash) {
                steps.push(self.step()?);
            } else if self.eat(&Token::DoubleSlash) {
                steps.push(Step { axis: Axis::DescendantOrSelf, test: Test::Node, predicates: Vec::new() });
                steps.push(self.step()?);
            } else {
                break;
            }
        }
        Ok(Expr::Path { absolute, steps })
    }

    fn starts_step(&self) -> bool {
        matches!(self.peek(), Some(Token::Name(_) | Token::Star | Token::At | Token::Dot | Token::DotDot))
    }

    fn step(&mut self) -> Result<Step, String> {
        let (axis, test) = match self.peek().cloned() {
            Some(Token::Dot) => {
                self.at += 1;
                (Axis::SelfNode, Test::Node)
            }
            Some(Token::DotDot) => {
                self.at += 1;
                (Axis::Parent, Test::Node)
            }
            Some(Token::At) => {
                self.at += 1;
                (Axis::Attribute, self.test()?)
            }
            _ => (Axis::Child, self.test()?),
        };
        let mut predicates = Vec::new();
        while self.eat(&Token::Open) {
            predicates.push(self.or()?);
            if !self.eat(&Token::Close) {
                return Err("']' was expected".into());
            }
        }
        Ok(Step { axis, test, predicates })
    }

    fn test(&mut self) -> Result<Test, String> {
        match self.peek().cloned() {
            Some(Token::Star) => {
                self.at += 1;
                Ok(Test::Any)
            }
            Some(Token::Name(name)) => {
                self.at += 1;
                if (name == "text" || name == "node") && self.eat(&Token::OpenParen) {
                    if !self.eat(&Token::CloseParen) {
                        return Err("')' was expected".into());
                    }
                    return Ok(if name == "text" { Test::Text } else { Test::Node });
                }
                Ok(Test::Name(name))
            }
            other => Err(format!("a node test was expected, not {other:?}")),
        }
    }

    fn or(&mut self) -> Result<Predicate, String> {
        let mut left = self.and()?;
        while matches!(self.peek(), Some(Token::Name(n)) if n == "or") {
            self.at += 1;
            left = Predicate::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Predicate, String> {
        let mut left = self.primary()?;
        while matches!(self.peek(), Some(Token::Name(n)) if n == "and") {
            self.at += 1;
            left = Predicate::And(Box::new(left), Box::new(self.primary()?));
        }
        Ok(left)
    }

    fn operand(&mut self) -> Result<Operand, String> {
        match self.peek().cloned() {
            Some(Token::Literal(text)) => {
                self.at += 1;
                Ok(Operand::Literal(text))
            }
            Some(Token::Number(n)) => {
                self.at += 1;
                Ok(Operand::Literal(n.to_string()))
            }
            _ => Ok(Operand::Path(self.path()?)),
        }
    }

    fn primary(&mut self) -> Result<Predicate, String> {
        match self.peek().cloned() {
            Some(Token::Number(n)) if !matches!(self.tokens.get(self.at + 1), Some(Token::Equal | Token::NotEqual)) => {
                self.at += 1;
                return Ok(Predicate::Position(n));
            }
            Some(Token::OpenParen) => {
                self.at += 1;
                let inner = self.or()?;
                if !self.eat(&Token::CloseParen) {
                    return Err("')' was expected".into());
                }
                return Ok(inner);
            }
            Some(Token::Name(name)) if (name == "not" || name == "last") && self.tokens.get(self.at + 1) == Some(&Token::OpenParen) => {
                self.at += 2;
                if name == "last" {
                    if !self.eat(&Token::CloseParen) {
                        return Err("')' was expected".into());
                    }
                    return Ok(Predicate::Last);
                }
                let inner = self.or()?;
                if !self.eat(&Token::CloseParen) {
                    return Err("')' was expected".into());
                }
                return Ok(Predicate::Not(Box::new(inner)));
            }
            _ => {}
        }
        let left = self.operand()?;
        let equal = if self.eat(&Token::Equal) {
            true
        } else if self.eat(&Token::NotEqual) {
            false
        } else {
            return match left {
                Operand::Path(path) => Ok(Predicate::Exists(path)),
                Operand::Literal(_) => Err("a comparison was expected".into()),
            };
        };
        let right = self.operand()?;
        Ok(Predicate::Compare(left, equal, right))
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    const MANIFEST: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<BurnManifest xmlns="http://schemas.microsoft.com/wix/2008/Burn">
  <!-- a comment -->
  <Variable Id="A" Value="1" Type="numeric"/>
  <Variable Id="B" Value="x &amp; &lt;y&gt; &#65;&#x42;"/>
  <Chain>
    <MsiPackage Id="m1"><PayloadRef Id="p1"/></MsiPackage>
    <ExePackage Id="e1"/>
    <MsiPackage Id="m2"><PayloadRef Id="p2"/><PayloadRef Id="p3"/></MsiPackage>
  </Chain>
  <Text>Hello <![CDATA[<world>]]></Text>
</BurnManifest>"#;

    fn names(doc: &Document, nodes: &[usize]) -> Vec<String> {
        nodes.iter().map(|&n| doc.attribute(n, "Id").unwrap_or(&doc.nodes[n].name).to_string()).collect()
    }

    #[test]
    fn parses_elements_attributes_entities_and_cdata() {
        let doc = Document::parse(MANIFEST.as_bytes()).unwrap();
        let root = doc.root().unwrap();
        assert_eq!(doc.nodes[root].name, "BurnManifest");
        assert_eq!(doc.attribute(root, "xmlns"), Some("http://schemas.microsoft.com/wix/2008/Burn"));
        let b = doc.select(root, "Variable[@Id='B']").unwrap();
        assert_eq!(doc.attribute(b[0], "Value"), Some("x & <y> AB"));
        let text = doc.select(root, "Text").unwrap()[0];
        assert_eq!(doc.text(text), "Hello <world>");
        // The comment is kept; whitespace between elements is not.
        assert_eq!(doc.nodes[doc.nodes[root].children[0]].kind, Kind::Comment);
        assert_eq!(doc.nodes[root].children.len(), 5);
    }

    #[test]
    fn an_empty_element_is_written_back_as_it_was_read() {
        // MSXML's and Windows.Data.Xml.Dom's (measured, dom1014.cpp):
        // `<a></a>` stays so, `<a/>` and a new element are `<a/>`.
        let mut doc = Document::parse_str("<t><a id=\"1\"></a><b/></t>").unwrap();
        let root = doc.root().unwrap();
        assert_eq!(doc.xml(root), "<t><a id=\"1\"></a><b/></t>");
        let made = doc.add(Kind::Element, "c", "");
        doc.append(root, made);
        assert_eq!(doc.xml(root), "<t><a id=\"1\"></a><b/><c/></t>");
    }

    #[test]
    fn decodes_utf16_and_utf8_marks() {
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend("<a b='\u{e9}'/>".encode_utf16().flat_map(u16::to_le_bytes));
        let doc = Document::parse(&utf16).unwrap();
        assert_eq!(doc.attribute(doc.root().unwrap(), "b"), Some("\u{e9}"));
        let mut utf8 = vec![0xEF, 0xBB, 0xBF];
        utf8.extend_from_slice("<a>\u{142}</a>".as_bytes());
        let doc = Document::parse(&utf8).unwrap();
        assert_eq!(doc.text(doc.root().unwrap()), "\u{142}");
    }

    #[test]
    fn reports_errors_with_their_place() {
        let error = Document::parse_str("<a>\n  <b></c>\n</a>").unwrap_err();
        assert_eq!(error.line, 2);
        assert!(error.reason.contains("does not match"), "{}", error.reason);
        assert!(Document::parse_str("<a>").is_err());
        assert!(Document::parse_str("").is_err());
        assert!(Document::parse_str("<a/><b/>").is_err());
        assert!(Document::parse_str("<a x='1' x='2'/>").is_err());
    }

    #[test]
    fn selects_paths_unions_and_predicates() {
        let doc = Document::parse(MANIFEST.as_bytes()).unwrap();
        let root = doc.root().unwrap();
        let select = |context, path| names(&doc, &doc.select(context, path).unwrap());
        assert_eq!(select(0, "/BurnManifest/Variable"), ["A", "B"]);
        assert_eq!(select(root, "Variable"), ["A", "B"]);
        // Document order, not the order of the union's parts.
        assert_eq!(select(root, "Chain/ExePackage|Chain/MsiPackage"), ["m1", "e1", "m2"]);
        assert_eq!(select(root, "Chain/*"), ["m1", "e1", "m2"]);
        assert_eq!(select(root, "//PayloadRef"), ["p1", "p2", "p3"]);
        assert_eq!(select(root, ".//MsiPackage[PayloadRef/@Id='p3']"), ["m2"]);
        assert_eq!(select(root, "Chain/MsiPackage[2]"), ["m2"]);
        assert_eq!(select(root, "Chain/*[last()]"), ["m2"]);
        assert_eq!(select(root, "Variable[@Type]"), ["A"]);
        assert_eq!(select(root, "Variable[not(@Type)]"), ["B"]);
        assert_eq!(select(root, "Variable[@Id='A' or @Id='B']"), ["A", "B"]);
        assert_eq!(select(root, "Variable[@Id!='A']"), ["B"]);
        let chain = doc.select(root, "Chain").unwrap()[0];
        assert_eq!(select(chain, "../Variable[1]"), ["A"]);
        assert_eq!(select(chain, "./MsiPackage/PayloadRef"), ["p1", "p2", "p3"]);
        let ids = doc.select(root, "Variable/@Id").unwrap();
        assert_eq!(ids.iter().map(|&n| doc.text(n)).collect::<Vec<_>>(), ["A", "B"]);
        assert_eq!(doc.select(root, "Text/text()").unwrap().len(), 2);
        assert!(doc.select(root, "Missing").unwrap().is_empty());
        assert!(doc.select(root, "Variable[").is_err());
    }

    #[test]
    fn edits_and_writes_back() {
        let mut doc = Document::new();
        let root = doc.add(Kind::Element, "Root", "");
        doc.append(0, root);
        let item = doc.add(Kind::Element, "Item", "");
        doc.append(root, item);
        doc.set_attribute(item, "Name", "a\"b");
        doc.set_text(item, "1 < 2");
        assert_eq!(doc.xml(root), "<Root><Item Name=\"a&quot;b\">1 &lt; 2</Item></Root>");
        let again = Document::parse_str(&doc.xml(0)).unwrap();
        assert_eq!(again.text(again.root().unwrap()), "1 < 2");
        doc.remove_attribute(item, "Name");
        assert_eq!(doc.attribute(item, "Name"), None);
    }
}
