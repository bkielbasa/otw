//! The launcher's calculator: arithmetic as people type it ("12*7+3",
//! "15% of 240", "2^10", "sqrt(2)", "240 + 15%"), and numbers written
//! for reading and for copying.
//!
//! Something only counts as a sum when it has an operator, a function, a
//! constant or a percent: a bare "42" or a program called "7zip" is not
//! one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Op(char),
    Open,
    Close,
    Word(String),
}

fn tokens(text: &str) -> Option<Vec<Token>> {
    let mut out = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let start = i;
            let mut digits = String::new();
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.' || chars[i] == ',' || chars[i] == '_') {
                match chars[i] {
                    // A comma between groups of three is a thousands
                    // separator ("1,000"); any other comma ends the number.
                    ',' => {
                        let group = chars[i + 1..].iter().take_while(|d| d.is_ascii_digit()).count();
                        if group != 3 || digits.contains('.') {
                            break;
                        }
                    }
                    '_' => {}
                    d => digits.push(d),
                }
                i += 1;
            }
            // Scientific notation: 1e6, 2.5E-3.
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                let mut j = i + 1;
                if j < chars.len() && (chars[j] == '-' || chars[j] == '+') {
                    j += 1;
                }
                if j < chars.len() && chars[j].is_ascii_digit() {
                    digits.push('e');
                    digits.extend(&chars[i + 1..j]);
                    i = j;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        digits.push(chars[i]);
                        i += 1;
                    }
                }
            }
            if digits.matches('.').count() > 1 || start == i {
                return None;
            }
            out.push(Token::Number(digits.parse().ok()?));
            continue;
        }
        if c.is_alphabetic() {
            let mut word = String::new();
            while i < chars.len() && chars[i].is_alphabetic() {
                word.extend(chars[i].to_lowercase());
                i += 1;
            }
            out.push(Token::Word(word));
            continue;
        }
        out.push(match c {
            '+' | '-' | '*' | '/' | '^' | '%' | '!' => Token::Op(c),
            '×' | '·' => Token::Op('*'),
            '÷' | ':' => Token::Op('/'),
            '(' | '[' => Token::Open,
            ')' | ']' => Token::Close,
            _ => return None,
        });
        i += 1;
    }
    Some(out)
}

/// A value, and whether it was written as a percent ("15%": 0.15, but
/// "240 + 15%" adds 15 % of 240).
#[derive(Clone, Copy, Debug)]
struct Value {
    v: f64,
    percent: bool,
}

impl Value {
    fn plain(v: f64) -> Self {
        Self { v, percent: false }
    }
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    /// It had something that makes it a sum (an operator, a function...).
    sum: bool,
}

const FUNCTIONS: &[&str] = &["sqrt", "cbrt", "sin", "cos", "tan", "asin", "acos", "atan", "ln", "log", "abs", "round", "floor", "ceil", "exp"];

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        let t = self.tokens.get(self.at).cloned();
        self.at += 1;
        t
    }

    fn expr(&mut self) -> Option<Value> {
        let mut left = self.term()?;
        loop {
            let op = match self.peek() {
                Some(Token::Op(c @ ('+' | '-'))) => *c,
                Some(Token::Word(w)) if w == "plus" => '+',
                Some(Token::Word(w)) if w == "minus" => '-',
                _ => return Some(left),
            };
            self.at += 1;
            self.sum = true;
            let right = self.term()?;
            let sign = if op == '+' { 1.0 } else { -1.0 };
            let v = if right.percent && !left.percent {
                // 240 + 15%: 15 % of 240 more.
                left.v * (1.0 + sign * right.v)
            } else {
                left.v + sign * right.v
            };
            left = Value::plain(v);
        }
    }

    fn term(&mut self) -> Option<Value> {
        let mut left = self.factor()?;
        loop {
            let op = match self.peek() {
                Some(Token::Op(c @ ('*' | '/'))) => *c,
                Some(Token::Word(w)) if w == "x" || w == "times" || w == "of" => '*',
                Some(Token::Word(w)) if w == "mod" => 'm',
                // "2(3+4)" and "2pi": multiplied.
                Some(Token::Open) => '(',
                Some(Token::Word(w)) if w == "pi" || w == "e" || FUNCTIONS.contains(&w.as_str()) => '(',
                _ => return Some(left),
            };
            if op != '(' {
                self.at += 1;
            }
            self.sum = true;
            let right = self.factor()?;
            let v = match op {
                '/' => {
                    if right.v == 0.0 {
                        return None;
                    }
                    left.v / right.v
                }
                'm' => {
                    if right.v == 0.0 {
                        return None;
                    }
                    left.v.rem_euclid(right.v)
                }
                _ => left.v * right.v,
            };
            left = Value::plain(v);
        }
    }

    fn factor(&mut self) -> Option<Value> {
        self.unary()
    }

    /// A sign binds looser than a power: -3^2 is -9, 2^-1 is 0.5.
    fn unary(&mut self) -> Option<Value> {
        match self.peek() {
            Some(Token::Op('-')) => {
                self.at += 1;
                let v = self.unary()?;
                Some(Value { v: -v.v, percent: v.percent })
            }
            Some(Token::Op('+')) => {
                self.at += 1;
                self.unary()
            }
            _ => self.power(),
        }
    }

    /// ^ or **, right to left.
    fn power(&mut self) -> Option<Value> {
        let base = self.postfix()?;
        let star_star = matches!(self.peek(), Some(Token::Op('*'))) && matches!(self.tokens.get(self.at + 1), Some(Token::Op('*')));
        if matches!(self.peek(), Some(Token::Op('^'))) || star_star {
            self.at += if star_star { 2 } else { 1 };
            self.sum = true;
            let exponent = self.unary()?;
            return Some(Value::plain(base.v.powf(exponent.v)));
        }
        Some(base)
    }

    fn postfix(&mut self) -> Option<Value> {
        let mut value = self.primary()?;
        loop {
            match self.peek() {
                Some(Token::Op('%')) => {
                    self.at += 1;
                    self.sum = true;
                    value = Value { v: value.v / 100.0, percent: true };
                }
                Some(Token::Op('!')) => {
                    self.at += 1;
                    self.sum = true;
                    let n = value.v;
                    if n < 0.0 || n.fract() != 0.0 || n > 170.0 {
                        return None;
                    }
                    value = Value::plain((1..=n as u64).fold(1.0, |acc, k| acc * k as f64));
                }
                _ => return Some(value),
            }
        }
    }

    fn primary(&mut self) -> Option<Value> {
        match self.next()? {
            Token::Number(n) => Some(Value::plain(n)),
            Token::Open => {
                let v = self.expr()?;
                match self.next() {
                    Some(Token::Close) => Some(v),
                    _ => None,
                }
            }
            Token::Word(w) => {
                self.sum = true;
                match w.as_str() {
                    "pi" => Some(Value::plain(core::f64::consts::PI)),
                    "e" => Some(Value::plain(core::f64::consts::E)),
                    f if FUNCTIONS.contains(&f) => {
                        let x = self.unary()?.v;
                        let v = match f {
                            "sqrt" if x >= 0.0 => x.sqrt(),
                            "cbrt" => x.cbrt(),
                            "sin" => x.sin(),
                            "cos" => x.cos(),
                            "tan" => x.tan(),
                            "asin" => x.asin(),
                            "acos" => x.acos(),
                            "atan" => x.atan(),
                            "ln" if x > 0.0 => x.ln(),
                            "log" if x > 0.0 => x.log10(),
                            "abs" => x.abs(),
                            "round" => x.round(),
                            "floor" => x.floor(),
                            "ceil" => x.ceil(),
                            "exp" => x.exp(),
                            _ => return None,
                        };
                        Some(Value::plain(v))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

/// The value of `text` when it is a sum (see the module's note), else
/// None. `bare`: a plain number counts too (for a unit conversion's
/// amount).
pub fn evaluate_with(text: &str, bare: bool) -> Option<f64> {
    let tokens = tokens(text.trim())?;
    if tokens.is_empty() {
        return None;
    }
    let mut parser = Parser { tokens, at: 0, sum: false };
    let value = parser.expr()?;
    if parser.at != parser.tokens.len() || !(parser.sum || bare) || !value.v.is_finite() {
        return None;
    }
    Some(value.v)
}

/// The value of a sum typed in the launcher.
pub fn evaluate(text: &str) -> Option<f64> {
    evaluate_with(text, false)
}

/// `x` with `significant` digits at most (but every digit before the
/// point), without trailing zeros; `grouped` puts commas between
/// thousands (for reading; not for copying).
pub fn format(x: f64, significant: usize, grouped: bool) -> String {
    if x == 0.0 || !x.is_finite() {
        return String::from("0");
    }
    let magnitude = x.abs();
    if magnitude >= 1e15 || magnitude < 1e-9 {
        // Too big or small to write out: scientific.
        let exponent = magnitude.log10().floor() as i32;
        let mantissa = x / 10f64.powi(exponent);
        let digits = trim(&alloc_format(mantissa, significant.saturating_sub(1)));
        return format!("{digits}e{exponent}");
    }
    let whole_digits = if magnitude >= 1.0 { magnitude.log10().floor() as usize + 1 } else { 0 };
    let mut decimals = significant.saturating_sub(whole_digits);
    if magnitude < 1.0 {
        // Leading zeros after the point do not count as significant.
        let zeros = (-magnitude.log10()).floor() as usize;
        decimals = significant + zeros;
    }
    let text = trim(&alloc_format(x, decimals.min(15)));
    if !grouped {
        return text;
    }
    group(&text)
}

fn alloc_format(x: f64, decimals: usize) -> String {
    format!("{x:.decimals$}")
}

fn trim(text: &str) -> String {
    if !text.contains('.') {
        return text.to_string();
    }
    let t = text.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" {
        String::from("0")
    } else {
        t.to_string()
    }
}

fn group(text: &str) -> String {
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text),
    };
    let (whole, fraction) = match rest.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (rest, None),
    };
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    match fraction {
        Some(f) => format!("{sign}{out}.{f}"),
        None => format!("{sign}{out}"),
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn close(text: &str, want: f64) {
        let got = evaluate(text).unwrap_or_else(|| panic!("{text} is a sum"));
        assert!((got - want).abs() < 1e-9 * want.abs().max(1.0), "{text} = {got}, not {want}");
    }

    #[test]
    fn arithmetic_with_precedence_and_brackets() {
        close("12*7+3", 87.0);
        close("12 * (7 + 3)", 120.0);
        close("2^10", 1024.0);
        close("2**3**2", 512.0);
        close("-3^2", -9.0);
        close("2^-1", 0.5);
        close("10 / 4", 2.5);
        close("7 mod 3", 1.0);
        close("3 x 4", 12.0);
        close("6÷3×2", 4.0);
        close("2(3+4)", 14.0);
        close("1,000 + 1", 1001.0);
        close("1e3 * 2", 2000.0);
        close("5!", 120.0);
        close("10 plus 5 minus 3", 12.0);
    }

    #[test]
    fn percentages_as_people_say_them() {
        close("15% of 240", 36.0);
        close("240 + 15%", 276.0);
        close("240 - 15%", 204.0);
        close("240 * 15%", 36.0);
        close("50%", 0.5);
    }

    #[test]
    fn functions_and_constants() {
        close("sqrt(16)", 4.0);
        close("sqrt 2 * sqrt 2", 2.0);
        close("2pi", 2.0 * core::f64::consts::PI);
        close("log(1000)", 3.0);
        close("ln(e)", 1.0);
        close("round(2.6) + floor(2.6)", 5.0);
        close("cos(0)", 1.0);
        close("pi", core::f64::consts::PI);
    }

    #[test]
    fn what_is_not_a_sum() {
        for text in ["42", "7zip", "notepad", "", "  ", "1/0", "sqrt(-1)", "(1+2", "1+", "1.2.3 + 1", "ffx", "5 km in miles", "x"] {
            assert_eq!(evaluate(text), None, "{text:?}");
        }
        // A plain number does count where an amount is wanted.
        assert_eq!(evaluate_with("42", true), Some(42.0));
        assert_eq!(evaluate_with("-2.5", true), Some(-2.5));
    }

    #[test]
    fn numbers_are_written_for_reading_and_copying() {
        assert_eq!(format(87.0, 10, false), "87");
        assert_eq!(format(0.1 + 0.2, 10, false), "0.3");
        assert_eq!(format(1234567.0, 10, true), "1,234,567");
        assert_eq!(format(1234567.891, 10, true), "1,234,567.891");
        assert_eq!(format(-1234.5, 10, true), "-1,234.5");
        assert_eq!(format(3.106_855_961, 4, false), "3.107");
        assert_eq!(format(22.222_222, 4, false), "22.22");
        assert_eq!(format(2048.0, 4, false), "2048");
        assert_eq!(format(0.000_123_456, 4, false), "0.0001235");
        assert_eq!(format(1.0 / 3.0, 10, false), "0.3333333333");
        assert_eq!(format(2e20, 10, false), "2e20");
        assert_eq!(format(0.0, 10, false), "0");
    }
}
