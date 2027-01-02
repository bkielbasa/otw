//! A document type declaration, read when the program asked for
//! `DtdProcessing_Parse` (as Dev-C++'s SVG icons do): its internal subset's
//! general and parameter entities (with text or markup) and attribute-list
//! declarations (defaults and non-CDATA space normalization). Nothing outside
//! the document is fetched, and element and notation declarations are passed
//! over.
//!
//! Expansion is bounded whatever the program set: by the reader's
//! MaxEntityExpansion, by `MOST_EXPANSIONS` and by `MOST_UNITS`.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use super::parse::{self, is_space, Parser, Step};

/// The most references expanded in one document.
const MOST_EXPANSIONS: u64 = 1_000_000;
/// The most text entities may come to in one document, in UTF-16 units.
const MOST_UNITS: usize = 1 << 22;
/// The most entities inside one another.
pub(super) const MOST_NESTED: usize = 40;

/// An internal entity's replacement text, and where its units stand in the
/// document.
#[derive(Clone)]
pub(super) struct Internal {
    pub text: Vec<u16>,
    pub offsets: Vec<usize>,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone)]
pub(super) enum Entity {
    Internal(Internal),
    External,
    Unparsed,
}

/// One attribute declaration from `<!ATTLIST>`.
#[derive(Clone)]
pub(super) struct AttDef {
    pub name: Vec<u16>,
    pub name_at: usize,
    pub cdata: bool,
    pub default: Option<Vec<u16>>,
}

#[derive(Default)]
pub(super) struct Entities {
    pub(super) general: BTreeMap<Vec<u16>, Entity>,
    parameter: BTreeMap<Vec<u16>, Internal>,
    pub(super) attlists: BTreeMap<Vec<u16>, Vec<AttDef>>,
    /// Declarations may be elsewhere (an external subset): a name not known
    /// here is passed over, not an error.
    pub(super) elsewhere: bool,
    expansions: u64,
    units: usize,
}

/// Why a reference was not expanded; `inside`: where in the document.
pub(super) struct Refused {
    pub code: u32,
    pub inside: Option<usize>,
}

impl Entities {
    /// Counts one entity expansion (`units` of replacement text, starting at
    /// `start` in the document) against the reader's and hard limits.
    pub(super) fn count_expansion(&mut self, start: usize, units: usize, limit: u64) -> Result<(), Refused> {
        self.expansions += 1;
        if self.expansions > MOST_EXPANSIONS || limit != 0 && self.expansions > limit {
            return Err(Refused { code: parse::MAX_EXPANSION, inside: Some(start) });
        }
        self.units += units;
        if self.units > MOST_UNITS {
            return Err(Refused { code: parse::MAX_EXPANSION, inside: Some(start) });
        }
        Ok(())
    }

    /// The text of the entity `name` added to `out` inside an attribute value.
    pub fn expand(&mut self, name: &[u16], out: &mut Vec<u16>, limit: u64, active: &[Vec<u16>]) -> Result<(), Refused> {
        let mut open = active.to_vec();
        self.expand_in(name, out, limit, &mut open, None)
    }

    fn expand_in(&mut self, name: &[u16], out: &mut Vec<u16>, limit: u64, open: &mut Vec<Vec<u16>>, inside: Option<usize>) -> Result<(), Refused> {
        let refused = |code| Err(Refused { code, inside });
        let ent = match self.general.get(name) {
            None if self.elsewhere => return Ok(()),
            None => return refused(parse::UNDECLARED_ENTITY),
            Some(Entity::Unparsed) => return refused(parse::UNPARSED_ENTITY),
            Some(Entity::External) => return refused(parse::EXTERNAL_IN_ATTRIBUTE),
            Some(Entity::Internal(ent)) => ent.clone(),
        };
        if open.len() >= MOST_NESTED || open.iter().any(|known| known == name) {
            return refused(parse::RECURSION);
        }
        self.expansions += 1;
        if self.expansions > MOST_EXPANSIONS || limit != 0 && self.expansions > limit {
            return Err(Refused { code: parse::MAX_EXPANSION, inside: Some(ent.start) });
        }
        open.push(name.to_vec());
        let mut i = 0;
        while i < ent.text.len() {
            let unit = ent.text[i];
            let unit_at = ent.offsets[i];
            i += 1;
            if unit == u16::from(b'<') {
                return Err(Refused { code: parse::LESS_THAN, inside: Some(unit_at) });
            }
            if unit == u16::from(b'&') {
                let name_at = ent.offsets.get(i).copied().unwrap_or(ent.end);
                if ent.text.get(i) == Some(&u16::from(b'#')) {
                    let Some(end) = ent.text[i..].iter().position(|&u| u == u16::from(b';')) else {
                        return Err(Refused { code: parse::SEMICOLON, inside: Some(ent.end) });
                    };
                    let digits_at = ent.offsets.get(i + 1 + usize::from(ent.text.get(i + 1) == Some(&u16::from(b'x')))).copied().unwrap_or(name_at);
                    let digits = alloc::string::String::from_utf16(&ent.text[i + 1..i + end]).unwrap_or_default();
                    let parsed = match digits.strip_prefix('x') {
                        Some(hex) if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) => true,
                        None if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => true,
                        _ => false,
                    };
                    let code = if parsed { parse::CHARACTER } else { parse::SEMICOLON };
                    return Err(Refused { code, inside: Some(digits_at) });
                }
                if !ent.text.get(i).is_some_and(|&u| parse::is_name_start(u)) {
                    return Err(Refused { code: parse::NAME_CHARACTER, inside: Some(name_at) });
                }
                let Some(end) = ent.text[i..].iter().position(|&u| u == u16::from(b';')) else {
                    return Err(Refused { code: parse::SEMICOLON, inside: Some(ent.end) });
                };
                let inner = &ent.text[i..i + end];
                if let Some(bad) = inner.iter().position(|&u| !parse::is_name(u)) {
                    let bad_at = ent.offsets.get(i + bad).copied().unwrap_or(name_at);
                    return Err(Refused { code: parse::SEMICOLON, inside: Some(bad_at) });
                }
                i += end + 1;
                match parse::predefined(inner) {
                    Some(unit) => out.push(unit),
                    None => self.expand_in(inner, out, limit, open, Some(name_at))?,
                }
                continue;
            }
            out.push(if is_space(unit) { 0x20 } else { unit });
            self.units += 1;
            if self.units > MOST_UNITS {
                return Err(Refused { code: parse::MAX_EXPANSION, inside: Some(ent.start) });
            }
        }
        open.pop();
        Ok(())
    }
}

/// Discards leading and trailing `#x20` spaces and collapses internal runs of
/// `#x20` to a single `#x20` (XML 1.0 §3.3.3 for non-CDATA attributes).
pub(super) fn trim_spaces(value: &mut Vec<u16>) {
    let mut out = Vec::with_capacity(value.len());
    for &unit in value.iter() {
        if unit == 0x20 {
            if !out.is_empty() && out.last() != Some(&0x20) {
                out.push(0x20);
            }
        } else {
            out.push(unit);
        }
    }
    if out.last() == Some(&0x20) {
        out.pop();
    }
    *value = out;
}

/// What a `<!DOCTYPE` says.
pub(super) struct DocumentType {
    pub name: Vec<u16>,
    pub name_at: usize,
    pub ids_at: usize,
    pub public: Option<Vec<u16>>,
    pub system: Option<Vec<u16>>,
    pub subset: Vec<u16>,
}

impl Parser {
    fn wanted_space(&mut self) -> Step<()> {
        match self.space() {
            true => Ok(()),
            false if self.peek().is_none() => self.fail(parse::INPUT_END, self.at),
            false => self.fail(parse::WHITESPACE_WANTED, self.at),
        }
    }

    fn close(&mut self) -> Step<()> {
        self.space();
        match self.eat(">") {
            true => Ok(()),
            false if self.peek().is_none() => self.fail(parse::INPUT_END, self.at),
            false => self.fail(parse::GREATER_THAN, self.at),
        }
    }

    /// A quoted entity literal, with character references resolved and document
    /// offsets kept per unit.
    fn entity_literal(&mut self) -> Step<Internal> {
        let quote = match self.peek() {
            Some(quote @ (0x22 | 0x27)) => quote,
            None => return self.fail(parse::INPUT_END, self.at),
            _ => return self.fail(parse::QUOTE, self.at),
        };
        let from = self.at + 1;
        let Some(length) = self.text[from..].iter().position(|&unit| unit == quote) else {
            return self.fail(parse::INPUT_END, self.text.len());
        };
        self.characters(from, from + length)?;
        let start = self.doc_at(from);
        let end = self.doc_at(from + length);
        let offsets: Vec<usize> = (from..from + length).map(|i| self.doc_at(i)).collect();
        let raw = &self.text[from..from + length];
        let internal = character_references(raw, &offsets, start, end);
        self.at = from + length + 1;
        Ok(internal)
    }
    /// A quoted literal.
    fn literal(&mut self) -> Step<Vec<u16>> {
        let quote = match self.peek() {
            Some(quote @ (0x22 | 0x27)) => quote,
            None => return self.fail(parse::INPUT_END, self.at),
            _ => return self.fail(parse::QUOTE, self.at),
        };
        let from = self.at + 1;
        match self.text[from..].iter().position(|&unit| unit == quote) {
            Some(length) => {
                self.characters(from, from + length)?;
                self.at = from + length + 1;
                Ok(self.text[from..from + length].to_vec())
            }
            None => self.fail(parse::INPUT_END, self.text.len()),
        }
    }

    /// `SYSTEM "..."` or `PUBLIC "..." "..."`, if one stands here.
    fn external_id(&mut self) -> Step<(Option<Vec<u16>>, Option<Vec<u16>>)> {
        let public = self.eat("PUBLIC");
        if !public && !self.eat("SYSTEM") {
            return Ok((None, None));
        }
        self.wanted_space()?;
        let first = self.literal()?;
        if !public {
            return Ok((None, Some(first)));
        }
        let spaced = self.space();
        match self.peek() {
            Some(0x22 | 0x27) if spaced => Ok((Some(first), Some(self.literal()?))),
            _ => Ok((Some(first), None)),
        }
    }

    /// The rest of a `<!DOCTYPE`.
    pub(super) fn document_type(&mut self) -> Step<DocumentType> {
        self.wanted_space()?;
        let name_at = self.at;
        let name = self.name()?;
        self.space();
        let ids_at = self.at;
        let (public, system) = self.external_id()?;
        self.entities.elsewhere |= system.is_some() || public.is_some();
        self.space();
        let mut subset = Vec::new();
        if self.eat("[") {
            let from = self.at;
            self.declarations(0)?;
            subset = self.text[from..self.at].to_vec();
            self.at += 1;
        }
        self.close()?;
        Ok(DocumentType { name, name_at, ids_at, public, system, subset })
    }

    /// Declarations up to the `]` of the subset, or (`nested`: a parameter
    /// entity's text) to the end.
    fn declarations(&mut self, nested: usize) -> Step<()> {
        loop {
            self.space();
            let start = self.at;
            if self.peek().is_none() {
                return if nested > 0 { Ok(()) } else { self.fail(parse::INPUT_END, start) };
            }
            if nested == 0 && self.looking_at("]") {
                return Ok(());
            }
            if self.eat("<!--") {
                let Some(end) = self.find("--") else { return self.fail(parse::INPUT_END, self.text.len()) };
                self.at = end + 2;
                if !self.eat(">") {
                    return self.fail(parse::BAD_COMMENT, end);
                }
            } else if self.eat("<?") {
                let Some(end) = self.find("?>") else { return self.fail(parse::INPUT_END, self.text.len()) };
                self.at = end + 2;
            } else if self.eat("%") {
                let name = self.name()?;
                if !self.eat(";") {
                    return self.fail(parse::SEMICOLON, self.at);
                }
                self.parameter_entity(&name, start, nested)?;
            } else if self.eat("<!ENTITY") {
                self.entity()?;
            } else if self.eat("<!ATTLIST") {
                self.attlist()?;
            } else if self.eat("<!ELEMENT") || self.eat("<!NOTATION") {
                self.pass_declaration()?;
            } else {
                let at = if self.looking_at("<!") { start + 2 } else { start };
                return self.fail(parse::SYNTAX, at);
            }
        }
    }

    /// The declarations a parameter entity stands for.
    fn parameter_entity(&mut self, name: &[u16], at: usize, nested: usize) -> Step<()> {
        // One not declared here (an external one) ends what can be known.
        let Some(ent) = self.entities.parameter.get(name).cloned() else {
            self.entities.elsewhere = true;
            return Ok(());
        };
        let doc_at = self.doc_at(at);
        if nested >= MOST_NESTED {
            return Err(self.error_doc(parse::RECURSION, doc_at));
        }
        self.entities
            .count_expansion(ent.start, ent.text.len(), 0)
            .map_err(|_| self.error_doc(parse::MAX_EXPANSION, doc_at))?;
        // Read in its place: an error inside is one of this reference.
        let saved_text = core::mem::replace(&mut self.text, ent.text);
        let saved_offsets = core::mem::replace(&mut self.offsets, Some(ent.offsets));
        let saved_end = core::mem::replace(&mut self.entity_end, ent.end);
        let saved_at = core::mem::replace(&mut self.at, 0);
        let read = self.declarations(nested + 1);
        (self.text, self.offsets, self.entity_end, self.at) = (saved_text, saved_offsets, saved_end, saved_at);
        read.map_err(|fail| self.error_doc(fail.code, doc_at))
    }

    fn entity(&mut self) -> Step<()> {
        self.wanted_space()?;
        let parameter = self.eat("%");
        if parameter {
            self.wanted_space()?;
        }
        let name = self.name()?;
        self.wanted_space()?;
        let entity = if matches!(self.peek(), Some(0x22 | 0x27)) {
            Entity::Internal(self.entity_literal()?)
        } else {
            let (public, system) = self.external_id()?;
            if public.is_none() && system.is_none() {
                return self.fail(parse::QUOTE, self.at);
            }
            self.space();
            if self.eat("NDATA") {
                self.wanted_space()?;
                self.name()?;
                Entity::Unparsed
            } else {
                Entity::External
            }
        };
        self.close()?;
        // The first declaration of a name holds.
        match entity {
            Entity::Internal(ent) if parameter => {
                self.entities.parameter.entry(name).or_insert(ent);
            }
            _ if parameter => {}
            entity => {
                self.entities.general.entry(name).or_insert(entity);
            }
        }
        Ok(())
    }

    /// `<!ATTLIST element (name type default)* >`: first declaration per
    /// `(element, attribute)` wins (XML 1.0 §3.3).
    fn attlist(&mut self) -> Step<()> {
        self.wanted_space()?;
        let elem = self.qualified_name()?;
        loop {
            let spaced = self.space();
            if self.eat(">") {
                return Ok(());
            }
            if self.peek().is_none() {
                return self.fail(parse::INPUT_END, self.at);
            }
            if !spaced {
                return self.fail(parse::WHITESPACE_WANTED, self.at);
            }
            let name_at = self.doc_at(self.at);
            let name = self.qualified_name()?;
            self.wanted_space()?;
            let cdata = self.att_type()?;
            self.wanted_space()?;
            let default = self.att_default(cdata)?;
            let defs = self.entities.attlists.entry(elem.clone()).or_default();
            if !defs.iter().any(|known| known.name == name) {
                defs.push(AttDef { name, name_at, cdata, default });
            }
        }
    }

    /// Returns `true` for `CDATA`, `false` for tokenized or enumerated types.
    fn att_type(&mut self) -> Step<bool> {
        if self.eat("(") {
            loop {
                self.space();
                let start = self.at;
                while self.peek().is_some_and(parse::is_name) {
                    self.at += 1;
                }
                if self.at == start {
                    let code = if self.peek().is_none() { parse::INPUT_END } else { parse::NAME_CHARACTER };
                    return self.fail(code, start);
                }
                self.space();
                if self.eat("|") {
                    continue;
                }
                return match self.eat(")") {
                    true => Ok(false),
                    false if self.peek().is_none() => self.fail(parse::INPUT_END, self.at),
                    false => self.fail(parse::SYNTAX, self.at),
                };
            }
        }
        let from = self.at;
        let kind = self.name()?;
        if parse::is(&kind, "CDATA") {
            return Ok(true);
        }
        if ["ID", "IDREF", "IDREFS", "ENTITY", "ENTITIES", "NMTOKEN", "NMTOKENS"].iter().any(|k| parse::is(&kind, k)) {
            return Ok(false);
        }
        if !parse::is(&kind, "NOTATION") {
            return self.fail(parse::SYNTAX, from);
        }
        self.wanted_space()?;
        if !self.eat("(") {
            let code = if self.peek().is_none() { parse::INPUT_END } else { parse::SYNTAX };
            return self.fail(code, self.at);
        }
        loop {
            self.space();
            self.name()?;
            self.space();
            if self.eat("|") {
                continue;
            }
            return match self.eat(")") {
                true => Ok(false),
                false if self.peek().is_none() => self.fail(parse::INPUT_END, self.at),
                false => self.fail(parse::SYNTAX, self.at),
            };
        }
    }

    fn att_default(&mut self, cdata: bool) -> Step<Option<Vec<u16>>> {
        if self.eat("#") {
            let from = self.at;
            let mode = self.name()?;
            if parse::is(&mode, "REQUIRED") || parse::is(&mode, "IMPLIED") {
                return Ok(None);
            }
            if !parse::is(&mode, "FIXED") {
                return self.fail(parse::SYNTAX, from);
            }
            self.wanted_space()?;
        }
        let mut value = self.value()?;
        if !cdata {
            trim_spaces(&mut value);
        }
        Ok(Some(value))
    }

    /// To the `>` of a declaration, past what is quoted.
    fn pass_declaration(&mut self) -> Step<()> {
        loop {
            match self.peek() {
                None => return self.fail(parse::INPUT_END, self.at),
                Some(0x3E) => {
                    self.at += 1;
                    return Ok(());
                }
                Some(0x22 | 0x27) => {
                    self.literal()?;
                }
                Some(_) => self.at += 1,
            }
        }
    }
}

/// An entity's literal with its valid character references made characters,
/// keeping the document offset of each UTF-16 unit.
fn character_references(literal: &[u16], offsets: &[usize], start: usize, end: usize) -> Internal {
    let mut text = Vec::new();
    let mut out_offsets = Vec::new();
    let mut i = 0;
    while i < literal.len() {
        let reference = (literal[i] == u16::from(b'&') && literal.get(i + 1) == Some(&u16::from(b'#')))
            .then(|| literal[i + 1..].iter().position(|&u| u == u16::from(b';')))
            .flatten()
            .and_then(|semi| {
                let digits = alloc::string::String::from_utf16(&literal[i + 2..i + 1 + semi]).ok()?;
                let value = match digits.strip_prefix('x') {
                    Some(hex) if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) => u32::from_str_radix(hex, 16).ok()?,
                    None if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => digits.parse().ok()?,
                    _ => return None,
                };
                let valid = matches!(value, 9 | 10 | 13 | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x1_0000..=0x10_FFFF);
                Some((char::from_u32(value).filter(|_| valid)?, semi))
            });
        match reference {
            Some((c, semi)) => {
                let mut pair = [0; 2];
                let encoded = c.encode_utf16(&mut pair);
                text.extend_from_slice(encoded);
                out_offsets.extend(core::iter::repeat_n(offsets[i], encoded.len()));
                i += semi + 2;
            }
            None => {
                text.push(literal[i]);
                out_offsets.push(offsets[i]);
                i += 1;
            }
        }
    }
    Internal { text, offsets: out_offsets, start, end }
}
