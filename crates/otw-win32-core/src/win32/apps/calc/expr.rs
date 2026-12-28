//! The scientific view's expressions: what is typed is a formula
//! (`2+3×4`, `sin(30)^2`, `-2^2`, `3!`, `2π`), worked out with the usual
//! precedence when = is pressed.
//!
//! From loosest to tightest: + and −; × and ÷ (and a factor written next
//! to another, `2π`, `3(4+1)`); a sign before a number (`-2^2` is −4);
//! ^, which groups from the right (`2^3^2` is 2^9) and takes a signed
//! power (`2^-3`); ! and % after a number (`50%` is 0.5). A function
//! takes what follows it in parentheses, or the next number. Parentheses
//! left open at the end close there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::decimal::{Calc, CalcError, Dec};
use super::functions::{self, Angle};

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(Dec),
    Name(String),
    Symbol(char),
}

/// The names the expressions know: the functions, then the constants.
pub const FUNCTIONS: [&str; 12] = ["asin", "acos", "atan", "sin", "cos", "tan", "ln", "log", "sqrt", "abs", "exp", "√"];
pub const CONSTANTS: [&str; 4] = ["pi", "π", "e", "ans"];

fn tokens(text: &str) -> Calc<Vec<Token>> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        if c.is_whitespace() {
            at += 1;
        } else if c.is_ascii_digit() || c == '.' {
            let start = at;
            while at < chars.len() && (chars[at].is_ascii_digit() || chars[at] == '.') {
                at += 1;
            }
            // An exponent (`1.5e-7`): an e between digits, not the constant.
            if at < chars.len() && (chars[at] == 'e' || chars[at] == 'E') {
                let sign = usize::from(matches!(chars.get(at + 1), Some('+' | '-')));
                if chars.get(at + 1 + sign).is_some_and(char::is_ascii_digit) {
                    at += 1 + sign;
                    while at < chars.len() && chars[at].is_ascii_digit() {
                        at += 1;
                    }
                }
            }
            let number: String = chars[start..at].iter().collect();
            out.push(Token::Number(Dec::parse(&number).ok_or(CalcError::Invalid)?));
        } else if c.is_alphabetic() || c == '√' {
            // The longest name that starts here (`sinπ` is sin of π).
            let rest: String = chars[at..].iter().collect::<String>().to_lowercase();
            let name = FUNCTIONS.iter().chain(&CONSTANTS).filter(|name| rest.starts_with(**name)).max_by_key(|name| name.len()).ok_or(CalcError::Invalid)?;
            at += name.chars().count();
            out.push(Token::Name(name.to_string()));
        } else {
            let symbol = match c {
                '×' | '*' | '·' => '*',
                '÷' | '/' => '/',
                '−' | '-' => '-',
                '+' | '^' | '!' | '%' | '(' | ')' => c,
                _ => return Err(CalcError::Invalid),
            };
            out.push(Token::Symbol(symbol));
            at += 1;
        }
    }
    Ok(out)
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    angle: Angle,
    answer: Dec,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn symbol(&mut self, symbol: char) -> bool {
        let found = self.peek() == Some(&Token::Symbol(symbol));
        self.at += usize::from(found);
        found
    }

    fn sum(&mut self) -> Calc<Dec> {
        let mut value = self.product()?;
        loop {
            if self.symbol('+') {
                value = value.add(self.product()?)?;
            } else if self.symbol('-') {
                value = value.sub(self.product()?)?;
            } else {
                return Ok(value);
            }
        }
    }

    fn product(&mut self) -> Calc<Dec> {
        let mut value = self.signed()?;
        loop {
            if self.symbol('*') {
                value = value.mul(self.signed()?)?;
            } else if self.symbol('/') {
                value = value.div(self.signed()?)?;
            } else if matches!(self.peek(), Some(Token::Number(_) | Token::Name(_) | Token::Symbol('('))) {
                // A factor written next to another.
                value = value.mul(self.power()?)?;
            } else {
                return Ok(value);
            }
        }
    }

    fn signed(&mut self) -> Calc<Dec> {
        if self.symbol('-') {
            return Ok(self.signed()?.negated());
        }
        if self.symbol('+') {
            return self.signed();
        }
        self.power()
    }

    fn power(&mut self) -> Calc<Dec> {
        let base = self.postfix()?;
        if self.symbol('^') {
            let exponent = self.signed()?;
            return functions::pow(base, exponent);
        }
        Ok(base)
    }

    fn postfix(&mut self) -> Calc<Dec> {
        let mut value = self.primary()?;
        loop {
            if self.symbol('!') {
                value = functions::factorial(value)?;
            } else if self.symbol('%') {
                value = value.div(Dec::from_int(100))?;
            } else {
                return Ok(value);
            }
        }
    }

    fn primary(&mut self) -> Calc<Dec> {
        match self.peek().cloned() {
            Some(Token::Number(value)) => {
                self.at += 1;
                Ok(value)
            }
            Some(Token::Symbol('(')) => {
                self.at += 1;
                let value = self.sum()?;
                // (Left open at the end: it closes there.)
                if !self.symbol(')') && self.peek().is_some() {
                    return Err(CalcError::Invalid);
                }
                Ok(value)
            }
            Some(Token::Name(name)) => {
                self.at += 1;
                match name.as_str() {
                    "pi" | "π" => Ok(functions::PI),
                    "e" => Ok(functions::E),
                    "ans" => Ok(self.answer),
                    function => {
                        // What follows in parentheses, or the next number
                        // with its own powers and signs (`sin -30`).
                        let argument = if self.peek() == Some(&Token::Symbol('(')) { self.primary()? } else { self.signed()? };
                        self.apply(function, argument)
                    }
                }
            }
            _ => Err(CalcError::Invalid),
        }
    }

    fn apply(&self, function: &str, x: Dec) -> Calc<Dec> {
        match function {
            "sin" => functions::sin(x, self.angle),
            "cos" => functions::cos(x, self.angle),
            "tan" => functions::tan(x, self.angle),
            "asin" => functions::asin(x, self.angle),
            "acos" => functions::acos(x, self.angle),
            "atan" => functions::atan(x, self.angle),
            "ln" => functions::ln(x),
            "log" => functions::log10(x),
            "sqrt" | "√" => x.sqrt(),
            "abs" => Ok(x.abs()),
            "exp" => functions::exp(x),
            _ => Err(CalcError::Invalid),
        }
    }
}

/// Work out `text` with angles in `angle`; `answer` is what `Ans` stands
/// for (the last result).
pub fn evaluate(text: &str, angle: Angle, answer: Dec) -> Calc<Dec> {
    let tokens = tokens(text)?;
    let mut parser = Parser { tokens: &tokens, at: 0, angle, answer };
    let value = parser.sum()?;
    if parser.at != tokens.len() {
        return Err(CalcError::Invalid);
    }
    Ok(value)
}
