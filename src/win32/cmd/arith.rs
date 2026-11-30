//! `set /a`: 32-bit integer expressions over environment variables, with
//! C's operators and precedence (assignments, `,` between expressions).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::env::Env;

/// Why an expression could not be evaluated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArithError {
    MissingOperand,
    MissingOperator,
    DivideByZero,
    Unbalanced,
    InvalidNumber,
}

impl ArithError {
    /// What cmd.exe prints.
    pub fn message(self) -> &'static str {
        match self {
            ArithError::MissingOperand => "Missing operand.",
            ArithError::MissingOperator => "Missing operator.",
            ArithError::DivideByZero => "Divide by zero error.",
            ArithError::Unbalanced => "Unbalanced parenthesis.",
            ArithError::InvalidNumber => {
                "Invalid number.  Numeric constants are either decimal (17), hexadecimal (0x11), or octal (021)."
            }
        }
    }

    /// The ERRORLEVEL cmd.exe sets.
    pub fn code(self) -> i32 {
        match self {
            ArithError::MissingOperand => 1073750988,
            ArithError::MissingOperator => 1073750989,
            ArithError::Unbalanced => 1073750990,
            ArithError::InvalidNumber => 1073750992,
            ArithError::DivideByZero => 1073750993,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Number(i32),
    Name(String),
    /// An operator, assignment operators included (`+=`).
    Op(&'static str),
    Open,
    Close,
    Comma,
}

const OPERATORS: [&str; 23] = [
    "<<=", ">>=", "<<", ">>", "*=", "/=", "%=", "+=", "-=", "&=", "^=", "|=", "*", "/", "%", "+", "-", "&",
    "^", "|", "!", "~", "=",
];

/// Evaluate an expression, assigning to variables in `env`; the value of
/// the last one.
pub fn evaluate(expr: &str, env: &mut Env) -> Result<i32, ArithError> {
    let tokens = tokenize(expr)?;
    let mut eval = Eval { tokens, pos: 0, env };
    let mut value = eval.assignment()?;
    while eval.peek() == Some(&Token::Comma) {
        eval.pos += 1;
        value = eval.assignment()?;
    }
    match eval.peek() {
        None => Ok(value),
        Some(Token::Close) => Err(ArithError::Unbalanced),
        Some(_) => Err(ArithError::MissingOperator),
    }
}

/// A number as cmd.exe writes them: decimal, `0x` hexadecimal or
/// leading-zero octal, with an optional sign.
pub fn parse_number(text: &str) -> Option<i32> {
    let text = text.trim();
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let value = if let Some(hex) = digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).ok()? as i32
    } else if digits.len() > 1 && digits.starts_with('0') {
        u32::from_str_radix(&digits[1..], 8).ok()? as i32
    } else {
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let value: i64 = digits.parse().ok()?;
        if value > i32::MAX as i64 + negative as i64 {
            return None;
        }
        value as i32
    };
    Some(if negative { value.wrapping_neg() } else { value })
}

fn tokenize(expr: &str) -> Result<Vec<Token>, ArithError> {
    let chars: Vec<char> = expr.chars().filter(|&c| c != '"').collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '(' => tokens.push(Token::Open),
            ')' => tokens.push(Token::Close),
            ',' => tokens.push(Token::Comma),
            _ => {
                let rest: String = chars[i..].iter().take(3).collect();
                if let Some(op) = OPERATORS.iter().find(|op| rest.starts_with(**op)) {
                    tokens.push(Token::Op(op));
                    i += op.len();
                    continue;
                }
                let start = i;
                while i < chars.len() && !is_operator_char(chars[i]) {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                if word.starts_with(|c: char| c.is_ascii_digit()) {
                    tokens.push(Token::Number(parse_number(&word).ok_or(ArithError::InvalidNumber)?));
                } else {
                    tokens.push(Token::Name(word));
                }
                continue;
            }
        }
        i += 1;
    }
    Ok(tokens)
}

fn is_operator_char(c: char) -> bool {
    c.is_whitespace() || "()<>*/%+-&^|!~=,".contains(c)
}

struct Eval<'a> {
    tokens: Vec<Token>,
    pos: usize,
    env: &'a mut Env,
}

impl Eval<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn take_op(&mut self, ops: &[&str]) -> Option<&'static str> {
        match self.peek() {
            Some(Token::Op(op)) if ops.contains(op) => {
                let op = *op;
                self.pos += 1;
                Some(op)
            }
            _ => None,
        }
    }

    fn variable(&self, name: &str) -> i32 {
        self.env.get(name).and_then(|value| parse_number(leading_number(value))).unwrap_or(0)
    }

    fn assignment(&mut self) -> Result<i32, ArithError> {
        if let (Some(Token::Name(name)), Some(Token::Op(op))) = (self.tokens.get(self.pos), self.tokens.get(self.pos + 1)) {
            if op.ends_with('=') {
                let (name, op) = (name.clone(), *op);
                self.pos += 2;
                let right = self.assignment()?;
                let value = apply(&op[..op.len() - 1], self.variable(&name), right)?;
                self.env.set(&name, &value.to_string());
                return Ok(value);
            }
        }
        self.binary(0)
    }

    /// Binary operators by precedence level, lowest first.
    fn binary(&mut self, level: usize) -> Result<i32, ArithError> {
        const LEVELS: [&[&str]; 6] = [&["|"], &["^"], &["&"], &["<<", ">>"], &["+", "-"], &["*", "/", "%"]];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut value = self.binary(level + 1)?;
        while let Some(op) = self.take_op(LEVELS[level]) {
            let right = self.binary(level + 1)?;
            value = apply(op, value, right)?;
        }
        Ok(value)
    }

    fn unary(&mut self) -> Result<i32, ArithError> {
        if let Some(op) = self.take_op(&["!", "~", "-", "+"]) {
            let value = self.unary()?;
            return Ok(match op {
                "!" => (value == 0) as i32,
                "~" => !value,
                "-" => value.wrapping_neg(),
                _ => value,
            });
        }
        match self.tokens.get(self.pos).cloned() {
            Some(Token::Number(n)) => {
                self.pos += 1;
                Ok(n)
            }
            Some(Token::Name(name)) => {
                self.pos += 1;
                Ok(self.variable(&name))
            }
            Some(Token::Open) => {
                self.pos += 1;
                let mut value = self.assignment()?;
                while self.peek() == Some(&Token::Comma) {
                    self.pos += 1;
                    value = self.assignment()?;
                }
                if self.peek() != Some(&Token::Close) {
                    return Err(ArithError::Unbalanced);
                }
                self.pos += 1;
                Ok(value)
            }
            Some(Token::Close) => Err(ArithError::MissingOperand),
            _ => Err(ArithError::MissingOperand),
        }
    }
}

/// The number a variable's value starts with (`12abc` -> `12`).
fn leading_number(value: &str) -> &str {
    let value = value.trim();
    let end = value
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_alphanumeric() || (i == 0 && (c == '-' || c == '+'))))
        .map(|(i, _)| i)
        .unwrap_or(value.len());
    &value[..end]
}

fn apply(op: &str, left: i32, right: i32) -> Result<i32, ArithError> {
    Ok(match op {
        "" => right,
        "+" => left.wrapping_add(right),
        "-" => left.wrapping_sub(right),
        "*" => left.wrapping_mul(right),
        "/" | "%" if right == 0 => return Err(ArithError::DivideByZero),
        "/" => left.wrapping_div(right),
        "%" => left.wrapping_rem(right),
        "&" => left & right,
        "|" => left | right,
        "^" => left ^ right,
        "<<" => left.wrapping_shl(right as u32),
        ">>" => left.wrapping_shr(right as u32),
        _ => return Err(ArithError::MissingOperator),
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn eval(expr: &str) -> Result<i32, ArithError> {
        evaluate(expr, &mut Env::new())
    }

    #[test]
    fn precedence_and_parentheses() {
        assert_eq!(eval("1+2*3"), Ok(7));
        assert_eq!(eval("(1+2)*3"), Ok(9));
        assert_eq!(eval("10/3"), Ok(3));
        assert_eq!(eval("10 %% 3".replace("%%", "%").as_str()), Ok(1));
        assert_eq!(eval("-7/2"), Ok(-3));
        assert_eq!(eval("1<<4|1"), Ok(17));
        assert_eq!(eval("6&3^1"), Ok(3));
        assert_eq!(eval("!0+~0"), Ok(0));
        assert_eq!(eval("2147483647+1"), Ok(i32::MIN));
    }

    #[test]
    fn numbers_in_every_base() {
        assert_eq!(eval("0x10+010+10"), Ok(34));
        assert_eq!(eval("08"), Err(ArithError::InvalidNumber));
        assert_eq!(eval("2147483648"), Err(ArithError::InvalidNumber));
        assert_eq!(parse_number("-12"), Some(-12));
        assert_eq!(parse_number("0xFFFFFFFF"), Some(-1));
        assert_eq!(parse_number("abc"), None);
    }

    #[test]
    fn variables_and_assignments() {
        let mut env = Env::new();
        env.set("x", "5");
        assert_eq!(evaluate("y=x*2", &mut env), Ok(10));
        assert_eq!(env.get("y"), Some("10"));
        assert_eq!(evaluate("y+=1, z=y<<1", &mut env), Ok(22));
        assert_eq!((env.get("y"), env.get("z")), (Some("11"), Some("22")));
        assert_eq!(evaluate("a=b=3", &mut env), Ok(3));
        assert_eq!(env.get("a"), Some("3"));
        assert_eq!(evaluate("undefined+1", &mut env), Ok(1));
        assert_eq!(evaluate("\"q=7\"", &mut env), Ok(7));
        assert_eq!(env.get("q"), Some("7"));
        env.set("s", "abc");
        assert_eq!(evaluate("s+1", &mut env), Ok(1));
    }

    #[test]
    fn errors() {
        assert_eq!(eval("1/0"), Err(ArithError::DivideByZero));
        assert_eq!(eval("1+"), Err(ArithError::MissingOperand));
        assert_eq!(eval("(1+2"), Err(ArithError::Unbalanced));
        assert_eq!(eval("1+2)"), Err(ArithError::Unbalanced));
        assert_eq!(eval("1 2"), Err(ArithError::MissingOperator));
        assert_eq!(ArithError::DivideByZero.code(), 1073750993);
    }
}
