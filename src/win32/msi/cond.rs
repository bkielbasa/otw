//! Windows Installer conditions: `VersionNT >= 501 AND NOT Installed`,
//! `ARM64CHECK <> "ARM64"`, `(REMOVE OR MsiPatchRemovalList) AND ...`.
//!
//! Operands are properties (a name), environment variables (`%NAME`),
//! component and feature states (`$C` and `?C` the action and the
//! installed state of a component, `&F` and `!F` a feature's), strings in
//! quotes and integers. A property alone is true when it is set. Two values
//! compare as integers when both are, as strings otherwise; `~` before an
//! operator ignores case. `><` contains, `<<` starts with, `>>` ends with.
//! The logical operators, from the tightest: NOT, AND, OR, XOR, EQV, IMP.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// What an operand names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ref<'a> {
    Property(&'a str),
    Environment(&'a str),
    ComponentAction(&'a str),
    ComponentState(&'a str),
    FeatureAction(&'a str),
    FeatureState(&'a str),
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Name(char, String),
    Text(String),
    Number(i64),
    Op(String, bool),
    Not,
    And,
    Or,
    Xor,
    Eqv,
    Imp,
    Open,
    Close,
}

fn tokenize(text: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '(' => {
                tokens.push(Token::Open);
                i += 1;
            }
            ')' => {
                tokens.push(Token::Close);
                i += 1;
            }
            '"' => {
                let start = i + 1;
                let end = start + chars[start..].iter().position(|&c| c == '"')?;
                tokens.push(Token::Text(chars[start..end].iter().collect()));
                i = end + 1;
            }
            '~' | '=' | '<' | '>' => {
                let fold = c == '~';
                if fold {
                    i += 1;
                }
                let op = match (chars.get(i), chars.get(i + 1)) {
                    (Some('<'), Some('>')) => "<>",
                    (Some('<'), Some('=')) => "<=",
                    (Some('>'), Some('=')) => ">=",
                    (Some('>'), Some('<')) => "><",
                    (Some('<'), Some('<')) => "<<",
                    (Some('>'), Some('>')) => ">>",
                    (Some('='), _) => "=",
                    (Some('<'), _) => "<",
                    (Some('>'), _) => ">",
                    _ => return None,
                };
                i += op.len();
                tokens.push(Token::Op(op.into(), fold));
            }
            c if c.is_ascii_digit() || (c == '-' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit())) => {
                let start = i;
                i += 1;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                tokens.push(Token::Number(chars[start..i].iter().collect::<String>().parse().ok()?));
            }
            '%' | '$' | '?' | '&' | '!' | '_' => {
                let sigil = if c == '_' { ' ' } else { c };
                let start = if c == '_' { i } else { i + 1 };
                i = start;
                while i < chars.len() && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '.')) {
                    i += 1;
                }
                if i == start {
                    return None;
                }
                tokens.push(Token::Name(sigil, chars[start..i].iter().collect()));
            }
            c if c.is_alphabetic() => {
                let start = i;
                while i < chars.len() && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '.')) {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                tokens.push(match word.to_ascii_uppercase().as_str() {
                    "NOT" => Token::Not,
                    "AND" => Token::And,
                    "OR" => Token::Or,
                    "XOR" => Token::Xor,
                    "EQV" => Token::Eqv,
                    "IMP" => Token::Imp,
                    _ => Token::Name(' ', word),
                });
            }
            _ => return None,
        }
    }
    Some(tokens)
}

/// An operand's value.
#[derive(Clone, Debug)]
enum Operand {
    Text(String),
    Number(i64),
}

impl Operand {
    fn number(&self) -> Option<i64> {
        match self {
            Operand::Number(n) => Some(*n),
            Operand::Text(t) => {
                let t = t.trim();
                (!t.is_empty() && t.chars().enumerate().all(|(i, c)| c.is_ascii_digit() || (i == 0 && c == '-'))).then(|| t.parse().ok()).flatten()
            }
        }
    }

    fn truth(&self) -> bool {
        match self {
            Operand::Number(n) => *n != 0,
            Operand::Text(t) => !t.is_empty(),
        }
    }

    fn text(&self) -> String {
        match self {
            Operand::Number(n) => n.to_string(),
            Operand::Text(t) => t.clone(),
        }
    }
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    lookup: &'a dyn Fn(Ref<'_>) -> String,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn binary(&mut self, level: usize) -> Option<bool> {
        const LEVELS: [Token; 5] = [Token::Imp, Token::Eqv, Token::Xor, Token::Or, Token::And];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut left = self.binary(level + 1)?;
        while self.peek() == Some(&LEVELS[level]) {
            self.at += 1;
            let right = self.binary(level + 1)?;
            left = match level {
                0 => !left || right,
                1 => left == right,
                2 => left != right,
                3 => left || right,
                _ => left && right,
            };
        }
        Some(left)
    }

    fn unary(&mut self) -> Option<bool> {
        if self.peek() == Some(&Token::Not) {
            self.at += 1;
            return Some(!self.unary()?);
        }
        if self.peek() == Some(&Token::Open) {
            self.at += 1;
            let value = self.binary(0)?;
            if self.peek() != Some(&Token::Close) {
                return None;
            }
            self.at += 1;
            return Some(value);
        }
        let left = self.operand()?;
        let Some(Token::Op(op, fold)) = self.peek().cloned() else {
            return Some(left.truth());
        };
        self.at += 1;
        let right = self.operand()?;
        Some(compare(&left, &op, fold, &right))
    }

    fn operand(&mut self) -> Option<Operand> {
        let token = self.peek()?.clone();
        self.at += 1;
        Some(match token {
            Token::Text(text) => Operand::Text(text),
            Token::Number(n) => Operand::Number(n),
            Token::Name(sigil, name) => {
                let reference = match sigil {
                    '%' => Ref::Environment(&name),
                    '$' => Ref::ComponentAction(&name),
                    '?' => Ref::ComponentState(&name),
                    '&' => Ref::FeatureAction(&name),
                    '!' => Ref::FeatureState(&name),
                    _ => Ref::Property(&name),
                };
                Operand::Text((self.lookup)(reference))
            }
            _ => return None,
        })
    }
}

fn compare(left: &Operand, op: &str, fold: bool, right: &Operand) -> bool {
    if let (Some(a), Some(b)) = (left.number(), right.number()) {
        return match op {
            "=" => a == b,
            "<>" => a != b,
            "<" => a < b,
            ">" => a > b,
            "<=" => a <= b,
            ">=" => a >= b,
            // Bits in common, high and low words.
            "><" => a & b != 0,
            "<<" => (a >> 16) == b,
            ">>" => (a & 0xFFFF) == b,
            _ => false,
        };
    }
    let (mut a, mut b) = (left.text(), right.text());
    if fold {
        a = a.to_lowercase();
        b = b.to_lowercase();
    }
    match op {
        "=" => a == b,
        "<>" => a != b,
        "<" => a < b,
        ">" => a > b,
        "<=" => a <= b,
        ">=" => a >= b,
        "><" => a.contains(&b),
        "<<" => a.starts_with(&b),
        ">>" => a.ends_with(&b),
        _ => false,
    }
}

/// Evaluate a condition (an empty one is true); None when it does not
/// parse (MSICONDITION_ERROR).
pub fn evaluate(condition: &str, lookup: &dyn Fn(Ref<'_>) -> String) -> Option<bool> {
    let tokens = tokenize(condition)?;
    if tokens.is_empty() {
        return Some(true);
    }
    let mut parser = Parser { tokens: &tokens, at: 0, lookup };
    let value = parser.binary(0)?;
    (parser.at == tokens.len()).then_some(value)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn check(condition: &str) -> Option<bool> {
        evaluate(condition, &|r| match r {
            Ref::Property("VersionNT") => "601".into(),
            Ref::Property("ARM64CHECK") => "AMD64".into(),
            Ref::Property("NOVSUI") => "1".into(),
            Ref::Property("Name") => "Visual C++".into(),
            Ref::Environment("OS") => "Windows_NT".into(),
            Ref::ComponentState("C1") => "3".into(),
            _ => String::new(),
        })
    }

    #[test]
    fn evaluates_installer_conditions() {
        assert_eq!(check(""), Some(true));
        assert_eq!(check("VersionNT >= 501"), Some(true));
        assert_eq!(check("VersionNT < 501"), Some(false));
        assert_eq!(check("ARM64CHECK <> \"ARM64\""), Some(true));
        assert_eq!(check("ARM64CHECK = \"ARM64\""), Some(false));
        assert_eq!(check("NOT( (ADDEPLOY = 1 OR NOVSUI = 1 OR VSEXTUI = 1 OR ADVERTISED =1 OR ProductState >= 1) )"), Some(false));
        assert_eq!(check("(REMOVE OR MsiPatchRemovalList) AND NOT (UPGRADINGPRODUCTCODE OR IGNOREDEPENDENCIES=\"ALL\")"), Some(false));
        assert_eq!(check("NEWERVCRUNTIMEVERSIONDETECTED"), Some(false));
        assert_eq!(check("Installed OR NOT Installed"), Some(true));
        assert_eq!(check("NOT Installed AND VersionNT"), Some(true));
        assert_eq!(check("Name ~= \"visual c++\""), Some(true));
        assert_eq!(check("Name = \"visual c++\""), Some(false));
        assert_eq!(check("Name >< \"C+\""), Some(true));
        assert_eq!(check("Name << \"Vis\" AND Name >> \"++\""), Some(true));
        assert_eq!(check("%OS = \"Windows_NT\""), Some(true));
        assert_eq!(check("?C1 = 3"), Some(true));
        // Precedence: AND before OR; IMP and EQV.
        assert_eq!(check("1 OR 1 AND 0"), Some(true));
        assert_eq!(check("0 IMP 0"), Some(true));
        assert_eq!(check("1 EQV 0"), Some(false));
        assert_eq!(check("1 XOR 1"), Some(false));
        assert_eq!(check("VersionNT >="), None);
        assert_eq!(check("(VersionNT"), None);
        assert_eq!(check("\"unterminated"), None);
    }
}
