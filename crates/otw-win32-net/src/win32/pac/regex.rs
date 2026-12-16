//! Regular expressions as proxy auto-config scripts write them
//! (`/^(.*\.)?example\.com$/i.test(host)`, `url.match(/\.pdf$/)`): a
//! backtracking matcher for the common syntax — literals, `.`, classes
//! (`[a-z0-9_]`, `[^.]`, `\d \w \s` and their negations), anchors, `\b`,
//! groups with alternatives, and the quantifiers `* + ? {n} {n,} {n,m}`
//! (lazy too). Back-references and look-arounds are not taken: the script
//! is then a syntax error. A match gives up after a budget of steps, so a
//! pattern that backtracks without end cannot hang the caller.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::cell::Cell;

/// Steps one match may take.
const BUDGET: u32 = 200_000;

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Char(char),
    Any,
    /// Ranges (inclusive), and whether the class is negated.
    Class(Vec<(char, char)>, bool),
    Start,
    End,
    /// `\b` (true) or `\B`.
    WordBoundary(bool),
    /// Alternatives, each a sequence.
    Group(Vec<Vec<Node>>),
    Repeat { node: Box<Node>, min: u32, max: u32, greedy: bool },
}

/// A compiled pattern.
#[derive(Debug, PartialEq)]
pub struct Regex {
    pub source: String,
    pub flags: String,
    alternatives: Vec<Vec<Node>>,
    ignore_case: bool,
}

const DIGIT: &[(char, char)] = &[('0', '9')];
const WORD: &[(char, char)] = &[('0', '9'), ('A', 'Z'), ('_', '_'), ('a', 'z')];
const SPACE: &[(char, char)] = &[(' ', ' '), ('\t', '\r'), ('\u{a0}', '\u{a0}'), ('\u{feff}', '\u{feff}')];

struct Parser<'a> {
    chars: Vec<char>,
    at: usize,
    source: &'a str,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn error(&self, what: &str) -> String {
        format!("bad regular expression /{}/: {what}", self.source)
    }

    fn alternatives(&mut self, depth: u32) -> Result<Vec<Vec<Node>>, String> {
        if depth > 32 {
            return Err(self.error("too deeply nested"));
        }
        let mut all = vec![self.sequence(depth)?];
        while self.peek() == Some('|') {
            self.at += 1;
            all.push(self.sequence(depth)?);
        }
        Ok(all)
    }

    fn sequence(&mut self, depth: u32) -> Result<Vec<Node>, String> {
        let mut nodes = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.atom(depth)?;
            let atom = self.quantified(atom)?;
            nodes.push(atom);
        }
        Ok(nodes)
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        self.chars[start..self.at].iter().collect::<String>().parse().ok()
    }

    fn quantified(&mut self, atom: Node) -> Result<Node, String> {
        let (min, max) = match self.peek() {
            Some('*') => (0, u32::MAX),
            Some('+') => (1, u32::MAX),
            Some('?') => (0, 1),
            Some('{') => {
                let save = self.at;
                self.at += 1;
                let Some(min) = self.number() else {
                    // A brace that starts no count is a literal.
                    self.at = save;
                    return Ok(atom);
                };
                let max = if self.peek() == Some(',') {
                    self.at += 1;
                    if self.peek() == Some('}') {
                        u32::MAX
                    } else {
                        self.number().ok_or_else(|| self.error("bad count"))?
                    }
                } else {
                    min
                };
                if self.peek() != Some('}') || max < min {
                    return Err(self.error("bad count"));
                }
                (min, max)
            }
            _ => return Ok(atom),
        };
        self.at += 1;
        if matches!(atom, Node::Start | Node::End | Node::WordBoundary(_)) {
            return Err(self.error("nothing to repeat"));
        }
        let greedy = if self.peek() == Some('?') {
            self.at += 1;
            false
        } else {
            true
        };
        Ok(Node::Repeat { node: Box::new(atom), min, max, greedy })
    }

    /// An escape's class (`\d`), or its character.
    fn escape(&mut self) -> Result<Result<(Vec<(char, char)>, bool), char>, String> {
        let c = self.peek().ok_or_else(|| self.error("\\ at the end"))?;
        self.at += 1;
        Ok(match c {
            'd' => Ok((DIGIT.to_vec(), false)),
            'D' => Ok((DIGIT.to_vec(), true)),
            'w' => Ok((WORD.to_vec(), false)),
            'W' => Ok((WORD.to_vec(), true)),
            's' => Ok((SPACE.to_vec(), false)),
            'S' => Ok((SPACE.to_vec(), true)),
            'n' => Err('\n'),
            'r' => Err('\r'),
            't' => Err('\t'),
            'f' => Err('\u{c}'),
            'v' => Err('\u{b}'),
            '0' => Err('\0'),
            'x' | 'u' => {
                let count = if c == 'x' { 2 } else { 4 };
                let digits: String = self.chars.get(self.at..self.at + count).map(|d| d.iter().collect()).unwrap_or_default();
                let code = u32::from_str_radix(&digits, 16).ok().and_then(char::from_u32).ok_or_else(|| self.error("bad escape"))?;
                self.at += count;
                Err(code)
            }
            '1'..='9' => return Err(self.error("back-references are not supported")),
            c => Err(c),
        })
    }

    fn atom(&mut self, depth: u32) -> Result<Node, String> {
        let c = self.peek().ok_or_else(|| self.error("unexpected end"))?;
        self.at += 1;
        Ok(match c {
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '(' => {
                if self.peek() == Some('?') {
                    if self.chars.get(self.at + 1) == Some(&':') {
                        self.at += 2;
                    } else {
                        return Err(self.error("look-arounds are not supported"));
                    }
                }
                let alternatives = self.alternatives(depth + 1)?;
                if self.peek() != Some(')') {
                    return Err(self.error("missing )"));
                }
                self.at += 1;
                Node::Group(alternatives)
            }
            ')' => return Err(self.error("unmatched )")),
            '*' | '+' | '?' => return Err(self.error("nothing to repeat")),
            '[' => self.class()?,
            '\\' => match self.peek() {
                Some('b') => {
                    self.at += 1;
                    Node::WordBoundary(true)
                }
                Some('B') => {
                    self.at += 1;
                    Node::WordBoundary(false)
                }
                _ => match self.escape()? {
                    Ok((ranges, negated)) => Node::Class(ranges, negated),
                    Err(c) => Node::Char(c),
                },
            },
            c => Node::Char(c),
        })
    }

    fn class(&mut self) -> Result<Node, String> {
        let negated = self.peek() == Some('^');
        if negated {
            self.at += 1;
        }
        let mut ranges = Vec::new();
        let mut first = true;
        loop {
            let c = self.peek().ok_or_else(|| self.error("missing ]"))?;
            self.at += 1;
            if c == ']' && !first {
                break;
            }
            if c == ']' {
                // `[]`: matches nothing (`[^]` anything).
                break;
            }
            first = false;
            let low = if c == '\\' {
                if self.peek() == Some('b') {
                    self.at += 1;
                    '\u{8}'
                } else {
                    match self.escape()? {
                        Ok((class, false)) => {
                            ranges.extend(class);
                            continue;
                        }
                        Ok((class, true)) => {
                            // A negated class inside a class: its complement.
                            let mut from = '\0';
                            for (a, b) in class {
                                if a > from {
                                    ranges.push((from, char::from_u32(a as u32 - 1).unwrap_or(from)));
                                }
                                from = char::from_u32(b as u32 + 1).unwrap_or(b);
                            }
                            ranges.push((from, char::MAX));
                            continue;
                        }
                        Err(c) => c,
                    }
                }
            } else {
                c
            };
            if self.peek() == Some('-') && self.chars.get(self.at + 1).is_some_and(|&n| n != ']') {
                self.at += 1;
                let mut high = self.peek().unwrap();
                self.at += 1;
                if high == '\\' {
                    high = match self.escape()? {
                        Err(c) => c,
                        Ok(_) => return Err(self.error("bad range")),
                    };
                }
                if high < low {
                    return Err(self.error("range out of order"));
                }
                ranges.push((low, high));
            } else {
                ranges.push((low, low));
            }
        }
        Ok(Node::Class(ranges, negated))
    }
}

fn is_word(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}

struct Matcher<'a> {
    text: &'a [char],
    ignore_case: bool,
    steps: Cell<u32>,
}

impl Matcher<'_> {
    fn same(&self, a: char, b: char) -> bool {
        a == b || (self.ignore_case && a.to_lowercase().eq(b.to_lowercase()))
    }

    fn in_class(&self, ranges: &[(char, char)], negated: bool, c: char) -> bool {
        let inside = |c: char| ranges.iter().any(|&(a, b)| a <= c && c <= b);
        let found = inside(c) || (self.ignore_case && (c.to_lowercase().any(inside) || c.to_uppercase().any(inside)));
        found != negated
    }

    /// Whether the budget is spent.
    fn spent(&self) -> bool {
        let steps = self.steps.get() + 1;
        self.steps.set(steps);
        steps > BUDGET
    }

    fn sequence(&self, nodes: &[Node], at: usize, k: &mut dyn FnMut(usize) -> bool) -> bool {
        match nodes.split_first() {
            None => k(at),
            Some((node, rest)) => self.node(node, at, &mut |next| self.sequence(rest, next, k)),
        }
    }

    fn node(&self, node: &Node, at: usize, k: &mut dyn FnMut(usize) -> bool) -> bool {
        if self.spent() {
            return false;
        }
        let here = self.text.get(at).copied();
        match node {
            Node::Char(c) => here.is_some_and(|h| self.same(h, *c)) && k(at + 1),
            Node::Any => here.is_some_and(|h| h != '\n' && h != '\r') && k(at + 1),
            Node::Class(ranges, negated) => here.is_some_and(|h| self.in_class(ranges, *negated, h)) && k(at + 1),
            Node::Start => at == 0 && k(at),
            Node::End => at == self.text.len() && k(at),
            Node::WordBoundary(wanted) => {
                let before = at.checked_sub(1).and_then(|i| self.text.get(i).copied());
                (is_word(before) != is_word(here)) == *wanted && k(at)
            }
            Node::Group(alternatives) => alternatives.iter().any(|alternative| self.sequence(alternative, at, k)),
            Node::Repeat { node, min, max, greedy } => self.repeat(node, *min, *max, *greedy, at, 0, k),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn repeat(&self, node: &Node, min: u32, max: u32, greedy: bool, at: usize, count: u32, k: &mut dyn FnMut(usize) -> bool) -> bool {
        if self.spent() {
            return false;
        }
        if count < min {
            return self.node(node, at, &mut |next| self.repeat(node, min, max, greedy, next, count + 1, k));
        }
        let more = |k: &mut dyn FnMut(usize) -> bool| {
            // An empty repetition stops: `(a*)*` would go round forever.
            count < max && self.node(node, at, &mut |next| next != at && self.repeat(node, min, max, greedy, next, count + 1, k))
        };
        if greedy {
            if more(k) {
                return true;
            }
            k(at)
        } else {
            if k(at) {
                return true;
            }
            more(k)
        }
    }
}

impl Regex {
    pub fn new(source: &str, flags: &str) -> Result<Regex, String> {
        if let Some(bad) = flags.chars().find(|c| !"gimsuy".contains(*c)) {
            return Err(format!("bad regular expression flag {bad}"));
        }
        let mut parser = Parser { chars: source.chars().collect(), at: 0, source };
        let alternatives = parser.alternatives(0)?;
        if parser.at != parser.chars.len() {
            return Err(parser.error("unmatched )"));
        }
        Ok(Regex { source: source.into(), flags: flags.into(), alternatives, ignore_case: flags.contains('i') })
    }

    /// The first match in `text`: where it starts and ends (in chars).
    pub fn find(&self, text: &str) -> Option<(usize, usize)> {
        let chars: Vec<char> = text.chars().collect();
        let matcher = Matcher { text: &chars, ignore_case: self.ignore_case, steps: Cell::new(0) };
        for start in 0..=chars.len() {
            let mut end = None;
            let found = self.alternatives.iter().any(|alternative| {
                matcher.sequence(alternative, start, &mut |at| {
                    end = Some(at);
                    true
                })
            });
            if found {
                return end.map(|end| (start, end));
            }
            if matcher.steps.get() > BUDGET {
                return None;
            }
        }
        None
    }

    pub fn test(&self, text: &str) -> bool {
        self.find(text).is_some()
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn test(pattern: &str, flags: &str, text: &str) -> bool {
        Regex::new(pattern, flags).unwrap().test(text)
    }

    #[test]
    fn the_patterns_proxy_scripts_write_match() {
        assert!(test(r"^(.*\.)?example\.com$", "", "www.example.com"));
        assert!(test(r"^(.*\.)?example\.com$", "", "example.com"));
        assert!(!test(r"^(.*\.)?example\.com$", "", "badexample.com"));
        assert!(!test(r"^(.*\.)?example\.com$", "", "example.com.evil"));
        assert!(test(r"^\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}$", "", "10.0.0.1"));
        assert!(!test(r"^\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}$", "", "10.0.0.1000"));
        assert!(test(r"\.(pdf|zip)$", "i", "http://x/A.PDF"));
        assert!(test(r"^https?://[^/]*intranet", "", "https://my.intranet/"));
        assert!(!test(r"^https?://[^/]*intranet", "", "https://x.com/intranet"));
        assert!(test(r"[\w-]+\.local\b", "", "my-box.local:80"));
        assert!(test(r"a.c", "", "abc"));
        assert!(!test(r"a.c", "", "a\nc"));
        assert!(test(r"colou?r", "", "color"));
        assert!(test(r"x{2,}", "", "axxb"));
        assert!(!test(r"x{3}", "", "axxb"));
        assert!(test(r"[^.]+\.corp$", "", "host.corp"));
        assert!(test(r"[.]", "", "a.b"));
        assert!(!test(r"[.]", "", "ab"));
        assert!(test(r"a{", "", "a{"), "a brace that starts no count is itself");
    }

    #[test]
    fn a_match_says_where_and_lazy_quantifiers_take_the_least() {
        let regex = Regex::new(r"<.+?>", "").unwrap();
        assert_eq!(regex.find("a<b><c>"), Some((1, 4)));
        let regex = Regex::new(r"<.+>", "").unwrap();
        assert_eq!(regex.find("a<b><c>"), Some((1, 7)));
        assert_eq!(Regex::new("", "").unwrap().find("abc"), Some((0, 0)));
    }

    #[test]
    fn what_is_not_supported_is_an_error_not_a_wrong_answer() {
        for bad in [r"(a)\1", r"a(?=b)", r"(a", r"a)", r"*a", r"[z-a]", r"x{3,1}"] {
            assert!(Regex::new(bad, "").is_err(), "{bad}");
        }
        assert!(Regex::new("a", "q").is_err());
    }

    #[test]
    fn a_pattern_that_backtracks_without_end_gives_up() {
        let regex = Regex::new(r"^(a+)+$", "").unwrap();
        let text = format!("{}b", "a".repeat(40));
        assert!(!regex.test(&text));
        // And empty repetitions end.
        assert!(Regex::new(r"(a*)*b", "").unwrap().test("aaab"));
    }
}
