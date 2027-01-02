//! XML read node by node, as XmlLite's reader gives it: what each node is,
//! where it is (line and position, both from 1, in UTF-16 units) and what is
//! wrong with a document that is not one. Measured by
//! `scripts/windows-oracle/xmlkey2901.cpp`.
//!
//! A mistake inside a text, comment, CDATA section or processing instruction
//! that the reader has already begun gives the node first, with the error
//! waiting (`Node::broken`), as XmlLite reads a node's value late.

use alloc::string::String;
use alloc::vec::Vec;

use super::decode::Decoded;
use super::dtd::{Entities, Entity, MOST_NESTED};

pub const ELEMENT: u32 = 1;
pub const ATTRIBUTE: u32 = 2;
pub const TEXT: u32 = 3;
pub const CDATA: u32 = 4;
pub const PI: u32 = 7;
pub const COMMENT: u32 = 8;
pub const DOCTYPE: u32 = 10;
pub const WHITESPACE: u32 = 13;
pub const END_ELEMENT: u32 = 15;
pub const DECLARATION: u32 = 17;

// Errors (winerror.h's MX_E_, WC_E_, NC_E_ and SC_E_ codes).
pub const INPUT_END: u32 = 0xC00C_EE01;
pub const ENCODING_SWITCH: u32 = 0xC00C_EE03;
pub const ENCODING_UNKNOWN: u32 = 0xC00C_EE04;
pub const WHITESPACE_WANTED: u32 = 0xC00C_EE21;
pub const SEMICOLON: u32 = 0xC00C_EE22;
pub const GREATER_THAN: u32 = 0xC00C_EE23;
pub const QUOTE: u32 = 0xC00C_EE24;
pub const EQUALS: u32 = 0xC00C_EE25;
pub const LESS_THAN: u32 = 0xC00C_EE26;
pub const CHARACTER: u32 = 0xC00C_EE2B;
pub const NAME_CHARACTER: u32 = 0xC00C_EE2C;
pub const SYNTAX: u32 = 0xC00C_EE2D;
pub const CDATA_OPEN: u32 = 0xC00C_EE2E;
pub const BAD_COMMENT: u32 = 0xC00C_EE2F;
pub const ROOT_ELEMENT: u32 = 0xC00C_EE3A;
pub const ELEMENT_MATCH: u32 = 0xC00C_EE3B;
pub const UNIQUE_ATTRIBUTE: u32 = 0xC00C_EE3C;
pub const LEADING_XML: u32 = 0xC00C_EE3D;
pub const BAD_DECLARATION: u32 = 0xC00C_EE40;
pub const RECURSION: u32 = 0xC00C_EE45;
pub const UNDECLARED_ENTITY: u32 = 0xC00C_EE47;
pub const UNPARSED_ENTITY: u32 = 0xC00C_EE48;
pub const EXTERNAL_IN_ATTRIBUTE: u32 = 0xC00C_EE49;
pub const BAD_PI: u32 = 0xC00C_EE4A;
pub const CDATA_END_IN_TEXT: u32 = 0xC00C_EE4D;
pub const DTD_PROHIBITED: u32 = 0xC00C_EE4F;
pub const BAD_START: u32 = 0xC00C_EE61;
pub const COLON: u32 = 0xC00C_EE62;
pub const UNDECLARED_PREFIX: u32 = 0xC00C_EE65;
pub const EMPTY_URI: u32 = 0xC00C_EE66;
pub const MAX_DEPTH: u32 = 0xC00C_EE81;
pub const MAX_EXPANSION: u32 = 0xC00C_EE82;

const XMLNS_URI: &str = "http://www.w3.org/2000/xmlns/";
const XML_URI: &str = "http://www.w3.org/XML/1998/namespace";

/// What is wrong, and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fail {
    pub code: u32,
    pub line: u32,
    pub position: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Attribute {
    /// The qualified name.
    pub name: Vec<u16>,
    pub uri: Vec<u16>,
    pub value: Vec<u16>,
    pub line: u32,
    pub position: u32,
    pub default: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub kind: u32,
    pub name: Vec<u16>,
    pub uri: Vec<u16>,
    pub value: Vec<u16>,
    pub depth: u32,
    pub empty: bool,
    pub line: u32,
    pub position: u32,
    pub attributes: Vec<Attribute>,
    /// The error reading this node's value met.
    pub broken: Option<Fail>,
}

/// A qualified name's prefix (empty without a colon) and local part.
pub fn split(name: &[u16]) -> (&[u16], &[u16]) {
    match name.iter().position(|&unit| unit == u16::from(b':')) {
        Some(at) => (&name[..at], &name[at + 1..]),
        None => (&[], name),
    }
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

pub(super) fn is(name: &[u16], text: &str) -> bool {
    name.iter().copied().eq(text.encode_utf16())
}

pub fn is_space(unit: u16) -> bool {
    matches!(unit, 0x20 | 9 | 10 | 13)
}

/// Whether `unit` may start a name (surrogates: the characters above the
/// first plane all may).
pub fn is_name_start(unit: u16) -> bool {
    matches!(unit,
        0x3A | 0x5F | 0x41..=0x5A | 0x61..=0x7A | 0xC0..=0xD6 | 0xD8..=0xF6 | 0xF8..=0x2FF | 0x370..=0x37D
        | 0x37F..=0x1FFF | 0x200C..=0x200D | 0x2070..=0x218F | 0x2C00..=0x2FEF | 0x3001..=0xDFFF | 0xF900..=0xFDCF | 0xFDF0..=0xFFFD)
}

pub(super) fn is_name(unit: u16) -> bool {
    is_name_start(unit) || matches!(unit, 0x2D | 0x2E | 0x30..=0x39 | 0xB7 | 0x300..=0x36F | 0x203F..=0x2040)
}

/// What the program set of the reader's properties.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// DtdProcessing_Parse.
    pub dtd: bool,
    /// Elements in one another (0: any).
    pub depth: u64,
    /// Entities expanded (0: any).
    pub expansion: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { dtd: false, depth: 256, expansion: 100_000 }
    }
}

struct Open {
    name: Vec<u16>,
    uri: Vec<u16>,
    /// The namespaces declared before this element's.
    namespaces: usize,
}

/// An internal general entity currently being read in element content.
pub(super) struct ActiveEntity {
    pub name: Vec<u16>,
    pub open_floor: usize,
    pub outer_text: Vec<u16>,
    pub outer_offsets: Option<Vec<usize>>,
    pub outer_end: usize,
    pub outer_at: usize,
}

pub struct Parser {
    pub(super) text: Vec<u16>,
    pub(super) offsets: Option<Vec<usize>>,
    pub(super) entity_end: usize,
    pub(super) frames: Vec<ActiveEntity>,
    /// Where each line begins in the root document.
    lines: Vec<usize>,
    pub(super) at: usize,
    limits: Limits,
    open: Vec<Open>,
    namespaces: Vec<(Vec<u16>, Vec<u16>)>,
    started: bool,
    root_done: bool,
    pub(super) doctype_seen: bool,
    pub(super) entities: Entities,
    /// The error the next read gives.
    fail: Option<Fail>,
}

pub(super) type Step<T> = Result<T, Fail>;

impl Parser {
    pub fn new(input: Decoded, limits: Limits) -> Parser {
        let Decoded { mut text, error } = input;
        // Line ends as one LF.
        let mut to = 0;
        let mut from = 0;
        let bad = error.map(|(_, at)| at);
        let mut bad_at = None;
        while from < text.len() {
            if bad == Some(from) {
                bad_at = Some(to);
            }
            let unit = text[from];
            if unit == 13 {
                text[to] = 10;
                from += 1 + usize::from(text.get(from + 1) == Some(&10));
            } else {
                text[to] = unit;
                from += 1;
            }
            to += 1;
        }
        text.truncate(to);
        let mut lines = alloc::vec![0];
        lines.extend(text.iter().enumerate().filter(|(_, &unit)| unit == 10).map(|(i, _)| i + 1));
        let mut parser = Parser {
            entity_end: to,
            text,
            offsets: None,
            frames: Vec::new(),
            lines,
            at: 0,
            limits,
            open: Vec::new(),
            namespaces: Vec::new(),
            started: false,
            root_done: false,
            doctype_seen: false,
            entities: Entities::default(),
            fail: None,
        };
        parser.fail = error.map(|(code, _)| parser.error(code, bad_at.unwrap_or(to)));
        parser
    }

    /// An error where nothing could be read at all (an unknown encoding).
    pub fn failed(fail: Fail) -> Parser {
        let mut parser = Parser::new(Decoded { text: Vec::new(), error: None }, Limits::default());
        parser.fail = Some(fail);
        parser
    }

    pub(super) fn doc_at(&self, at: usize) -> usize {
        match &self.offsets {
            None => at,
            Some(offsets) => offsets.get(at).copied().unwrap_or(self.entity_end),
        }
    }

    pub(super) fn place_doc(&self, doc_at: usize) -> (u32, u32) {
        let line = self.lines.partition_point(|&start| start <= doc_at);
        (line as u32, (doc_at - self.lines[line - 1] + 1) as u32)
    }

    fn place(&self, at: usize) -> (u32, u32) {
        self.place_doc(self.doc_at(at))
    }

    pub(super) fn error_doc(&self, code: u32, doc_at: usize) -> Fail {
        let (line, position) = self.place_doc(doc_at);
        Fail { code, line, position }
    }

    pub(super) fn error(&self, code: u32, at: usize) -> Fail {
        self.error_doc(code, self.doc_at(at))
    }

    fn open_floor(&self) -> usize {
        self.frames.last().map_or(0, |frame| frame.open_floor)
    }

    fn pop_entity(&mut self) {
        if let Some(done) = self.frames.pop() {
            self.text = done.outer_text;
            self.offsets = done.outer_offsets;
            self.entity_end = done.outer_end;
            self.at = done.outer_at;
        }
    }

    pub(super) fn fail<T>(&self, code: u32, at: usize) -> Step<T> {
        Err(self.error(code, at))
    }

    pub(super) fn peek(&self) -> Option<u16> {
        self.text.get(self.at).copied()
    }

    pub(super) fn looking_at(&self, what: &str) -> bool {
        let rest = &self.text[self.at.min(self.text.len())..];
        what.len() <= rest.len() && what.bytes().zip(rest).all(|(b, &unit)| u16::from(b) == unit)
    }

    pub(super) fn eat(&mut self, what: &str) -> bool {
        let found = self.looking_at(what);
        if found {
            self.at += what.len();
        }
        found
    }

    pub(super) fn space(&mut self) -> bool {
        let from = self.at;
        while self.peek().is_some_and(is_space) {
            self.at += 1;
        }
        self.at > from
    }

    pub(super) fn find(&self, what: &str) -> Option<usize> {
        let first = u16::from(what.as_bytes()[0]);
        (self.at..self.text.len()).find(|&i| {
            self.text[i] == first && what.bytes().zip(&self.text[i..]).filter(|&(b, &unit)| u16::from(b) == unit).count() == what.len()
        })
    }

    /// A name (qualified or not) at the cursor.
    pub(super) fn name(&mut self) -> Step<Vec<u16>> {
        let from = self.at;
        match self.peek() {
            None => return self.fail(INPUT_END, from),
            Some(unit) if !is_name_start(unit) => return self.fail(BAD_START, from),
            _ => {}
        }
        while self.peek().is_some_and(is_name) {
            self.at += 1;
        }
        Ok(self.text[from..self.at].to_vec())
    }

    /// A name of an element or attribute: at most one colon, inside.
    pub(super) fn qualified_name(&mut self) -> Step<Vec<u16>> {
        let from = self.at;
        let name = self.name()?;
        // (A name the input ends in is no name.)
        if self.at == self.text.len() {
            return self.fail(BAD_START, from);
        }
        let colon = u16::from(b':');
        let mut colons = name.iter().enumerate().filter(|(_, &unit)| unit == colon).map(|(i, _)| i);
        match (colons.next(), colons.next()) {
            (_, Some(second)) => self.fail(COLON, from + second),
            (Some(only), None) if only == 0 || only + 1 == name.len() => self.fail(COLON, from + only),
            _ => Ok(name),
        }
    }

    /// Whether the characters from `from` to `to` are XML's.
    pub(super) fn characters(&self, from: usize, to: usize) -> Step<()> {
        let mut i = from;
        while i < to {
            let unit = self.text[i];
            let pair = (0xD800..0xDC00).contains(&unit) && self.text.get(i + 1).is_some_and(|low| (0xDC00..0xE000).contains(low));
            if pair {
                i += 2;
                continue;
            }
            if !(is_space(unit) || (0x20..0xD800).contains(&unit) || (0xE000..=0xFFFD).contains(&unit)) {
                return self.fail(CHARACTER, i);
            }
            i += 1;
        }
        Ok(())
    }

    fn node_doc(&self, kind: u32, doc_at: usize) -> Node {
        let (line, position) = self.place_doc(doc_at);
        Node { kind, depth: self.open.len() as u32, line, position, ..Node::default() }
    }

    fn node(&self, kind: u32, at: usize) -> Node {
        self.node_doc(kind, self.doc_at(at))
    }

    /// The next node; `None` at the end of a whole document.
    pub fn next(&mut self) -> Step<Option<Node>> {
        if let Some(fail) = self.fail {
            return Err(fail);
        }
        let node = self.read().inspect_err(|&fail| self.fail = Some(fail))?;
        self.fail = node.as_ref().and_then(|node| node.broken);
        Ok(node)
    }

    fn read(&mut self) -> Step<Option<Node>> {
        if !core::mem::replace(&mut self.started, true) && self.looking_at("<?xml") && self.text.get(5).is_none_or(|&u| is_space(u) || u == u16::from(b'?')) {
            return self.declaration().map(Some);
        }
        loop {
            while self.at >= self.text.len() && !self.frames.is_empty() {
                if self.open.len() > self.open_floor() {
                    return self.fail(INPUT_END, self.at);
                }
                self.pop_entity();
            }
            if self.at >= self.text.len() {
                return if !self.open.is_empty() {
                    self.fail(INPUT_END, self.at)
                } else if !self.root_done {
                    self.fail(ROOT_ELEMENT, self.at)
                } else {
                    Ok(None)
                };
            }
            let inside = !self.open.is_empty();
            let start = self.at;
            if self.peek() != Some(u16::from(b'<')) {
                if inside {
                    // (An entity of nothing is no text.)
                    match self.content_text()? {
                        Some(node) => return Ok(Some(node)),
                        None => continue,
                    }
                }
                if !self.space() {
                    return self.fail(SYNTAX, start);
                }
                let mut node = self.node(WHITESPACE, start);
                node.value = self.text[start..self.at].to_vec();
                return Ok(Some(node));
            }
            if self.at + 1 == self.text.len() {
                return self.fail(INPUT_END, self.at + 1);
            }
            return if inside && self.eat("</") {
                self.end_tag().map(Some)
            } else if self.eat("<?") {
                self.instruction().map(Some)
            } else if self.eat("<!--") {
                self.comment().map(Some)
            } else if self.looking_at("<![CDATA[") {
                if inside {
                    self.at += 9;
                    self.cdata().map(Some)
                } else {
                    self.fail(ROOT_ELEMENT, start + 2)
                }
            } else if self.looking_at("<!DOCTYPE") {
                if inside || self.root_done || self.doctype_seen {
                    self.fail(SYNTAX, start + 2)
                } else if !self.limits.dtd {
                    self.fail(DTD_PROHIBITED, start + 2)
                } else {
                    self.at += 9;
                    self.doctype().map(Some)
                }
            } else if self.looking_at("<!") {
                self.fail(SYNTAX, start + 2)
            } else {
                self.at += 1;
                self.element().map(Some)
            };
        }
    }

    fn declaration(&mut self) -> Step<Node> {
        let mut node = self.node(DECLARATION, 2);
        node.name = units("xml");
        self.at = 5;
        // Which of version, encoding and standalone may still come.
        let mut next = 0;
        loop {
            let spaced = self.space();
            if self.eat("?>") {
                return if next == 0 { self.fail(BAD_DECLARATION, self.at - 2) } else { Ok(node) };
            }
            let from = self.at;
            if !spaced || self.peek().is_none() {
                return self.fail(BAD_DECLARATION, from);
            }
            let name = self.name()?;
            let which = ["version", "encoding", "standalone"].iter().position(|known| is(&name, known));
            let Some(which) = which.filter(|&which| which >= next && (next > 0 || which == 0)) else {
                return self.fail(BAD_DECLARATION, from);
            };
            next = which + 1;
            self.space();
            if !self.eat("=") {
                return self.fail(EQUALS, self.at);
            }
            self.space();
            let quote = match self.peek() {
                Some(quote @ (0x22 | 0x27)) => quote,
                _ => return self.fail(QUOTE, self.at),
            };
            self.at += 1;
            let value_at = self.at;
            while self.peek().is_some_and(|unit| unit != quote) {
                self.at += 1;
            }
            if self.peek().is_none() {
                return self.fail(BAD_DECLARATION, self.at);
            }
            let value = self.text[value_at..self.at].to_vec();
            self.at += 1;
            let right = match which {
                0 => value.len() > 2 && is(&value[..2], "1.") && value[2..].iter().all(|u| (0x30..=0x39).contains(u)),
                1 => !value.is_empty(),
                _ => is(&value, "yes") || is(&value, "no"),
            };
            if !right {
                return self.fail(BAD_DECLARATION, value_at);
            }
            let (line, position) = self.place(from);
            node.attributes.push(Attribute { name, uri: Vec::new(), value, line, position, default: false });
        }
    }

    /// The rest of `&#...;` after `&#`.
    fn char_reference(&mut self, out: &mut Vec<u16>) -> Step<()> {
        let radix = if self.eat("x") { 16 } else { 10 };
        let digits = self.at;
        let mut value = 0u32;
        while let Some(digit) = self.peek().and_then(|unit| char::from_u32(unit.into())?.to_digit(radix)) {
            value = value.saturating_mul(radix).saturating_add(digit);
            self.at += 1;
        }
        if self.at == digits || !self.eat(";") {
            return self.fail(SEMICOLON, self.at);
        }
        let valid = matches!(value, 9 | 10 | 13 | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x1_0000..=0x10_FFFF);
        let Some(c) = char::from_u32(value).filter(|_| valid) else { return self.fail(CHARACTER, digits) };
        out.extend_from_slice(c.encode_utf16(&mut [0; 2]));
        Ok(())
    }

    /// `&...;` in an attribute's value, its text added to `out`.
    fn attr_reference(&mut self, out: &mut Vec<u16>) -> Step<()> {
        self.at += 1;
        if self.eat("#") {
            return self.char_reference(out);
        }
        let from = self.at;
        if !self.peek().is_some_and(is_name_start) {
            return self.fail(NAME_CHARACTER, from);
        }
        let name = self.name()?;
        if !self.eat(";") {
            return self.fail(SEMICOLON, self.at);
        }
        if let Some(unit) = predefined(&name) {
            out.push(unit);
            return Ok(());
        }
        let doc_from = self.doc_at(from);
        let active: Vec<Vec<u16>> = self.frames.iter().map(|f| f.name.clone()).collect();
        let limit = self.limits.expansion;
        self.entities
            .expand(&name, out, limit, &active)
            .map_err(|refused| self.error_doc(refused.code, refused.inside.unwrap_or(doc_from)))
    }

    /// `&...;` in element content: character and predefined entities append
    /// literal units to `out`; declared internal general entities push an
    /// input frame so any markup in their replacement text is parsed as nodes.
    fn content_reference(&mut self, out: &mut Vec<u16>) -> Step<()> {
        self.at += 1;
        if self.eat("#") {
            return self.char_reference(out);
        }
        let from = self.at;
        if !self.peek().is_some_and(is_name_start) {
            return self.fail(NAME_CHARACTER, from);
        }
        let name = self.name()?;
        if !self.eat(";") {
            return self.fail(SEMICOLON, self.at);
        }
        if let Some(unit) = predefined(&name) {
            out.push(unit);
            return Ok(());
        }
        let doc_from = self.doc_at(from);
        let ent = match self.entities.general.get(&name) {
            None if self.entities.elsewhere => return Ok(()),
            None => return Err(self.error_doc(UNDECLARED_ENTITY, doc_from)),
            Some(Entity::Unparsed) => return Err(self.error_doc(UNPARSED_ENTITY, doc_from)),
            Some(Entity::External) => return Ok(()),
            Some(Entity::Internal(ent)) => ent.clone(),
        };
        if self.frames.len() >= MOST_NESTED || self.frames.iter().any(|f| f.name == name) {
            return Err(self.error_doc(RECURSION, doc_from));
        }
        self.entities
            .count_expansion(ent.start, ent.text.len(), self.limits.expansion)
            .map_err(|refused| self.error_doc(refused.code, refused.inside.unwrap_or(doc_from)))?;
        if !ent.text.is_empty() {
            let outer_text = core::mem::replace(&mut self.text, ent.text);
            let outer_offsets = core::mem::replace(&mut self.offsets, Some(ent.offsets));
            let outer_end = core::mem::replace(&mut self.entity_end, ent.end);
            let outer_at = core::mem::replace(&mut self.at, 0);
            self.frames.push(ActiveEntity {
                name,
                open_floor: self.open.len(),
                outer_text,
                outer_offsets,
                outer_end,
                outer_at,
            });
        }
        Ok(())
    }

    /// Text of an element, up to the next `<`.
    fn content_text(&mut self) -> Step<Option<Node>> {
        let start_doc = self.doc_at(self.at);
        let mut value = Vec::new();
        loop {
            while self.at >= self.text.len() && !self.frames.is_empty() && self.open.len() == self.open_floor() {
                self.pop_entity();
            }
            let Some(unit) = self.peek().filter(|&unit| unit != u16::from(b'<')) else {
                break;
            };
            if unit == u16::from(b'&') {
                if let Err(fail) = self.content_reference(&mut value) {
                    // Once there is text, what goes wrong shows when the
                    // value is asked for.
                    if value.is_empty() {
                        return Err(fail);
                    }
                    let mut node = self.node_doc(TEXT, start_doc);
                    (node.depth, node.line, node.position) = (0, fail.line, fail.position);
                    node.broken = Some(fail);
                    return Ok(Some(node));
                }
                continue;
            }
            if self.looking_at("]]>") {
                return self.fail(CDATA_END_IN_TEXT, self.at);
            }
            let pair = (0xD800..0xDC00).contains(&unit) && self.text.get(self.at + 1).is_some_and(|low| (0xDC00..0xE000).contains(low));
            let width = 1 + usize::from(pair);
            self.characters(self.at, self.at + width)?;
            value.extend_from_slice(&self.text[self.at..self.at + width]);
            self.at += width;
        }
        if value.is_empty() {
            return Ok(None);
        }
        let kind = if value.iter().all(|&unit| is_space(unit)) { WHITESPACE } else { TEXT };
        let mut node = self.node_doc(kind, start_doc);
        node.value = value;
        Ok(Some(node))
    }

    /// An attribute's value, its opening quote next.
    pub(super) fn value(&mut self) -> Step<Vec<u16>> {
        let quote = match self.peek() {
            Some(quote @ (0x22 | 0x27)) => quote,
            None => return self.fail(INPUT_END, self.at),
            _ => return self.fail(QUOTE, self.at),
        };
        self.at += 1;
        let start = self.at;
        let mut value = Vec::new();
        loop {
            match self.peek() {
                None => return self.fail(INPUT_END, start),
                Some(unit) if unit == quote => break,
                Some(0x3C) => return self.fail(LESS_THAN, self.at),
                Some(0x26) => self.attr_reference(&mut value)?,
                Some(unit) => {
                    let pair = (0xD800..0xDC00).contains(&unit) && self.text.get(self.at + 1).is_some_and(|low| (0xDC00..0xE000).contains(low));
                    let width = 1 + usize::from(pair);
                    self.characters(self.at, self.at + width)?;
                    if is_space(unit) {
                        value.push(0x20);
                    } else {
                        value.extend_from_slice(&self.text[self.at..self.at + width]);
                    }
                    self.at += width;
                }
            }
        }
        self.at += 1;
        Ok(value)
    }

    /// The namespace of `prefix`; `None`: not declared.
    fn namespace(&self, prefix: &[u16]) -> Option<Vec<u16>> {
        if is(prefix, "xml") {
            return Some(units(XML_URI));
        }
        let declared = self.namespaces.iter().rev().find(|(known, _)| known == prefix);
        match declared {
            Some((_, uri)) => Some(uri.clone()),
            None => prefix.is_empty().then(Vec::new),
        }
    }

    fn element(&mut self) -> Step<Node> {
        let start = self.at;
        if !self.peek().is_some_and(is_name_start) {
            return self.fail(BAD_START, start);
        }
        if self.root_done && self.open.is_empty() {
            return self.fail(ROOT_ELEMENT, start);
        }
        let name = self.qualified_name()?;
        if self.limits.depth != 0 && self.open.len() as u64 >= self.limits.depth {
            return self.fail(MAX_DEPTH, start);
        }
        let mut node = self.node(ELEMENT, start);
        let declared = self.namespaces.len();
        let attlist = self.entities.attlists.get(&name).cloned();
        loop {
            let spaced = self.space();
            if self.eat(">") {
                break;
            }
            if self.eat("/>") {
                node.empty = true;
                break;
            }
            if self.eat("/") {
                return self.fail(GREATER_THAN, self.at);
            }
            if self.peek().is_none() {
                return self.fail(INPUT_END, self.at);
            }
            if !spaced {
                return self.fail(WHITESPACE_WANTED, self.at);
            }
            let from = self.at;
            let attr_name = self.qualified_name()?;
            self.space();
            if !self.eat("=") {
                return self.fail(EQUALS, self.at);
            }
            self.space();
            let mut value = self.value()?;
            if attlist.as_ref().and_then(|defs| defs.iter().find(|d| d.name == attr_name)).is_some_and(|d| !d.cdata) {
                super::dtd::trim_spaces(&mut value);
            }
            let (prefix, local) = split(&attr_name);
            if is(prefix, "xmlns") {
                if value.is_empty() {
                    return self.fail(EMPTY_URI, self.at);
                }
                self.namespaces.push((local.to_vec(), value.clone()));
            } else if is(&attr_name, "xmlns") {
                self.namespaces.push((Vec::new(), value.clone()));
            }
            let (line, position) = self.place(from);
            node.attributes.push(Attribute { name: attr_name, uri: Vec::new(), value, line, position, default: false });
        }
        if let Some(defs) = &attlist {
            for def in defs {
                let Some(value) = &def.default else { continue };
                if node.attributes.iter().any(|a| a.name == def.name) {
                    continue;
                }
                let (prefix, local) = split(&def.name);
                if is(prefix, "xmlns") {
                    if value.is_empty() {
                        return self.fail(EMPTY_URI, self.at);
                    }
                    self.namespaces.push((local.to_vec(), value.clone()));
                } else if is(&def.name, "xmlns") {
                    self.namespaces.push((Vec::new(), value.clone()));
                }
                let (line, position) = self.place_doc(def.name_at);
                node.attributes.push(Attribute {
                    name: def.name.clone(),
                    uri: Vec::new(),
                    value: value.clone(),
                    line,
                    position,
                    default: true,
                });
            }
        }
        // What needs the whole tag is found after it.
        node.uri = match self.namespace(split(&name).0) {
            Some(uri) => uri,
            None => return self.fail(UNDECLARED_PREFIX, self.at),
        };
        for attribute in &mut node.attributes {
            let (prefix, _) = split(&attribute.name);
            attribute.uri = if is(prefix, "xmlns") || is(&attribute.name, "xmlns") {
                units(XMLNS_URI)
            } else if prefix.is_empty() {
                Vec::new()
            } else {
                match self.namespace(prefix) {
                    Some(uri) => uri,
                    None => return self.fail(UNDECLARED_PREFIX, self.at),
                }
            };
        }
        let mut names: Vec<(&[u16], &[u16])> = node.attributes.iter().map(|a| (a.uri.as_slice(), split(&a.name).1)).collect();
        names.sort_unstable();
        if names.windows(2).any(|pair| pair[0] == pair[1]) {
            return self.fail(UNIQUE_ATTRIBUTE, self.at);
        }
        node.name = name;
        if node.empty {
            self.namespaces.truncate(declared);
            self.root_done |= self.open.is_empty();
        } else {
            self.open.push(Open { name: node.name.clone(), uri: node.uri.clone(), namespaces: declared });
        }
        Ok(node)
    }

    fn end_tag(&mut self) -> Step<Node> {
        let start = self.at;
        let name = self.qualified_name()?;
        if self.open.len() <= self.open_floor() || self.open.last().is_none_or(|open| open.name != name) {
            return self.fail(ELEMENT_MATCH, start);
        }
        self.space();
        if !self.eat(">") {
            return self.fail(GREATER_THAN, self.at);
        }
        let mut node = self.node(END_ELEMENT, start);
        if let Some(open) = self.open.pop() {
            self.namespaces.truncate(open.namespaces);
            node.uri = open.uri;
        }
        node.name = name;
        self.root_done |= self.open.is_empty();
        Ok(node)
    }

    /// A comment, CDATA section or instruction that does not end: in an
    /// element the node comes first, before the root only the error.
    fn unended(&mut self, mut node: Node, code: u32, start: usize) -> Step<Node> {
        if self.open.is_empty() {
            return self.fail(code, start);
        }
        let fail = self.error(code, self.text.len());
        (node.depth, node.line, node.position) = (0, fail.line, fail.position);
        node.broken = Some(fail);
        Ok(node)
    }

    fn comment(&mut self) -> Step<Node> {
        let start = self.at;
        let mut node = self.node(COMMENT, start);
        let Some(end) = self.find("--") else { return self.unended(node, BAD_COMMENT, start) };
        self.characters(start, end)?;
        self.at = end + 2;
        if !self.eat(">") {
            return self.fail(BAD_COMMENT, end);
        }
        node.value = self.text[start..end].to_vec();
        Ok(node)
    }

    fn cdata(&mut self) -> Step<Node> {
        let start = self.at;
        let mut node = self.node(CDATA, start);
        let Some(end) = self.find("]]>") else { return self.unended(node, CDATA_OPEN, start) };
        self.characters(start, end)?;
        self.at = end + 3;
        node.value = self.text[start..end].to_vec();
        Ok(node)
    }

    fn instruction(&mut self) -> Step<Node> {
        let start = self.at;
        let name = self.name()?;
        if name.len() == 3 && name.iter().zip(b"xml").all(|(&unit, &b)| unit | 0x20 == u16::from(b)) {
            return self.fail(LEADING_XML, start);
        }
        let mut node = self.node(PI, start);
        node.name = name;
        if self.eat("?>") {
            return Ok(node);
        }
        if !self.space() && self.peek().is_some() {
            return self.fail(WHITESPACE_WANTED, self.at);
        }
        let from = self.at;
        let Some(end) = self.find("?>") else { return self.unended(node, BAD_PI, from) };
        self.characters(from, end)?;
        self.at = end + 2;
        node.value = self.text[from..end].to_vec();
        Ok(node)
    }

    /// The DocumentType node, `<!DOCTYPE` read.
    fn doctype(&mut self) -> Step<Node> {
        let parts = self.document_type()?;
        self.doctype_seen = true;
        let mut node = self.node(DOCTYPE, parts.name_at);
        node.name = parts.name;
        node.value = parts.subset;
        let (line, position) = self.place(parts.ids_at);
        for (name, value) in [("PUBLIC", parts.public), ("SYSTEM", parts.system)] {
            if let Some(value) = value {
                node.attributes.push(Attribute { name: units(name), uri: Vec::new(), value, line, position, default: false });
            }
        }
        Ok(node)
    }
}

/// The character of one of XML's own five entities.
pub(super) fn predefined(name: &[u16]) -> Option<u16> {
    let name = String::from_utf16(name).ok()?;
    let c = match name.as_str() {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => return None,
    };
    Some(c as u16)
}
