//! A document type declaration, read when the program asked for
//! `DtdProcessing_Parse` (as Dev-C++'s SVG icons do): its internal subset's
//! general and parameter entities. Nothing outside the document is fetched,
//! and element, attribute list and notation declarations are passed over, so
//! an attribute gets no default value from one. An entity holding markup is
//! refused.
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
const MOST_NESTED: usize = 40;

#[derive(Clone)]
enum Entity {
    /// Its replacement text, and where its literal stands.
    Internal(Vec<u16>, usize),
    External,
    Unparsed,
}

#[derive(Default)]
pub(super) struct Entities {
    general: BTreeMap<Vec<u16>, Entity>,
    parameter: BTreeMap<Vec<u16>, Vec<u16>>,
    /// Declarations may be elsewhere (an external subset): a name not known
    /// here is passed over, not an error.
    elsewhere: bool,
    expansions: u64,
    units: usize,
}

/// Why a reference was not expanded; `inside`: where in the declarations.
pub(super) struct Refused {
    pub code: u32,
    pub inside: Option<usize>,
}

impl Entities {
    /// The text of the entity `name` added to `out`.
    pub fn expand(&mut self, name: &[u16], out: &mut Vec<u16>, attribute: bool, limit: u64) -> Result<(), Refused> {
        self.expand_in(name, out, attribute, limit, &mut Vec::new(), None)
    }

    fn expand_in(&mut self, name: &[u16], out: &mut Vec<u16>, attribute: bool, limit: u64, open: &mut Vec<Vec<u16>>, inside: Option<usize>) -> Result<(), Refused> {
        let refused = |code| Err(Refused { code, inside });
        let (text, at) = match self.general.get(name) {
            None if self.elsewhere => return Ok(()),
            None => return refused(parse::UNDECLARED_ENTITY),
            Some(Entity::Unparsed) => return refused(parse::UNPARSED_ENTITY),
            Some(Entity::External) if attribute => return refused(parse::EXTERNAL_IN_ATTRIBUTE),
            Some(Entity::External) => return Ok(()),
            Some(Entity::Internal(text, at)) => (text.clone(), *at),
        };
        if open.len() >= MOST_NESTED || open.iter().any(|known| known == name) {
            return refused(parse::RECURSION);
        }
        self.expansions += 1;
        if self.expansions > MOST_EXPANSIONS || limit != 0 && self.expansions > limit {
            return refused(parse::MAX_EXPANSION);
        }
        open.push(name.to_vec());
        let mut i = 0;
        while i < text.len() {
            let unit = text[i];
            i += 1;
            if unit == u16::from(b'<') {
                let code = if attribute { parse::LESS_THAN } else { parse::SYNTAX };
                return Err(Refused { code, inside: Some(at) });
            }
            if unit == u16::from(b'&') {
                let end = text[i..].iter().position(|&u| u == u16::from(b';'));
                let Some(end) = end else { return Err(Refused { code: parse::SEMICOLON, inside: Some(at) }) };
                let (inner, named) = (&text[i..i + end], at + i);
                i += end + 1;
                match parse::predefined(inner) {
                    Some(unit) => out.push(unit),
                    None => self.expand_in(inner, out, attribute, limit, open, Some(named))?,
                }
                continue;
            }
            out.push(if attribute && is_space(unit) { 0x20 } else { unit });
            self.units += 1;
            if self.units > MOST_UNITS {
                return refused(parse::MAX_EXPANSION);
            }
        }
        open.pop();
        Ok(())
    }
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
            } else if self.eat("<!ELEMENT") || self.eat("<!ATTLIST") || self.eat("<!NOTATION") {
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
        let Some(text) = self.entities.parameter.get(name).cloned() else {
            self.entities.elsewhere = true;
            return Ok(());
        };
        self.entities.expansions += 1;
        self.entities.units += text.len();
        if nested >= MOST_NESTED {
            return self.fail(parse::RECURSION, at);
        }
        if self.entities.expansions > MOST_EXPANSIONS || self.entities.units > MOST_UNITS {
            return self.fail(parse::MAX_EXPANSION, at);
        }
        // Read in its place: an error inside is one of this reference.
        let back = (self.at, core::mem::replace(&mut self.text, text));
        self.at = 0;
        let read = self.declarations(nested + 1);
        (self.at, self.text) = back;
        read.map_err(|fail| self.error(fail.code, at))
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
            let at = self.at + 1;
            let literal = self.literal()?;
            Entity::Internal(character_references(&literal), at)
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
            Entity::Internal(text, _) if parameter => {
                self.entities.parameter.entry(name).or_insert(text);
            }
            _ if parameter => {}
            entity => {
                self.entities.general.entry(name).or_insert(entity);
            }
        }
        Ok(())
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

/// An entity's literal with its character references made characters.
fn character_references(literal: &[u16]) -> Vec<u16> {
    let mut out = Vec::new();
    let mut rest = literal;
    while let Some((&unit, after)) = rest.split_first() {
        let reference = (unit == u16::from(b'&') && after.first() == Some(&u16::from(b'#')))
            .then(|| after.iter().position(|&u| u == u16::from(b';')))
            .flatten()
            .and_then(|end| {
                let digits = alloc::string::String::from_utf16(&after[1..end]).ok()?;
                let value = match digits.strip_prefix('x') {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => digits.parse().ok()?,
                };
                Some((char::from_u32(value)?, end))
            });
        match reference {
            Some((c, end)) => {
                out.extend_from_slice(c.encode_utf16(&mut [0; 2]));
                rest = &after[end + 1..];
            }
            None => {
                out.push(unit);
                rest = after;
            }
        }
    }
    out
}
