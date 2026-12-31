//! The calculator behind its keys: what each key does to the display, in
//! the standard view (a pocket calculator: each operation is carried out
//! as the next key is pressed, `2 + 3 × 4 =` is 20) and in the scientific
//! view (a formula is typed and worked out with precedence at =,
//! `2+3×4` is 14; see `expr`). The memory, the history of results and
//! the error shown are the same in both.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::decimal::{Calc, CalcError, Dec, SHOWN};
use super::expr;
use super::functions::Angle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

impl Op {
    pub fn symbol(self) -> &'static str {
        match self {
            Op::Add => "+",
            Op::Sub => "−",
            Op::Mul => "×",
            Op::Div => "÷",
        }
    }

    fn apply(self, a: Dec, b: Dec) -> Calc<Dec> {
        match self {
            Op::Add => a.add(b),
            Op::Sub => a.sub(b),
            Op::Mul => a.mul(b),
            Op::Div => a.div(b),
        }
    }
}

/// The memory keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Memory {
    Clear,
    Recall,
    Add,
    Subtract,
    Store,
}

/// A key of the calculator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Digit(u8),
    Point,
    Op(Op),
    Equals,
    Percent,
    /// 1/x.
    Reciprocal,
    Square,
    Root,
    /// ±.
    Negate,
    Backspace,
    ClearEntry,
    Clear,
    Memory(Memory),
    /// The scientific view's: text put into the formula (`sin(`, `(`,
    /// `^`, `π`).
    Insert(&'static str),
    /// Degrees or radians.
    Angle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Standard,
    Scientific,
}

/// How many results the history keeps.
pub const HISTORY: usize = 20;
/// How many digits can be typed into a number.
const DIGITS: usize = SHOWN as usize;

/// The calculator.
#[derive(Clone, Debug)]
pub struct Calculator {
    pub view: View,
    pub angle: Angle,
    /// The number being typed (empty: none).
    entry: String,
    /// What the display shows when no number is being typed.
    value: Dec,
    /// Standard: the left operand and the operation waiting for its right
    /// one.
    pending: Option<(Dec, Op)>,
    /// Standard: a number was typed or made since the operation was
    /// chosen (else another operation key only changes the operation).
    operand: bool,
    /// Standard: what = does when pressed again.
    repeat: Option<(Op, Dec)>,
    /// Scientific: the formula being typed.
    formula: String,
    /// What was worked out last, shown above the display.
    last: String,
    pub memory: Option<Dec>,
    /// The results so far, oldest first: what was worked out and what it
    /// came to.
    pub history: Vec<(String, String)>,
    pub error: Option<CalcError>,
}

impl Default for Calculator {
    fn default() -> Self {
        Calculator::new(View::Standard)
    }
}

impl Calculator {
    pub fn new(view: View) -> Self {
        Calculator {
            view,
            angle: Angle::Degrees,
            entry: String::new(),
            value: Dec::ZERO,
            pending: None,
            operand: false,
            repeat: None,
            formula: String::new(),
            last: String::new(),
            memory: None,
            history: Vec::new(),
            error: None,
        }
    }

    /// The display's main line: the error, the number being typed, or the
    /// value.
    pub fn display(&self) -> String {
        if let Some(error) = self.error {
            return error.message().to_string();
        }
        if self.entry.is_empty() {
            self.value.display()
        } else {
            self.entry.clone()
        }
    }

    /// The line above it: the formula being typed (scientific), the
    /// operation waiting (standard), or what was worked out last.
    pub fn expression(&self) -> String {
        if self.view == View::Scientific && !self.formula.is_empty() {
            return self.formula.clone();
        }
        match &self.pending {
            Some((left, op)) => format!("{} {}", left.display(), op.symbol()),
            None => self.last.clone(),
        }
    }

    /// The number the display stands for.
    pub fn current(&self) -> Dec {
        if self.entry.is_empty() {
            self.value
        } else {
            Dec::parse(&self.entry).unwrap_or(Dec::ZERO)
        }
    }

    /// Show `value` as a result (not a number being typed).
    fn show(&mut self, value: Dec) {
        self.entry.clear();
        self.value = value;
    }

    fn fail(&mut self, error: CalcError) {
        self.error = Some(error);
        self.entry.clear();
        self.value = Dec::ZERO;
        self.pending = None;
        self.repeat = None;
        self.formula.clear();
    }

    fn remember(&mut self, what: String, result: Dec) {
        self.last = format!("{what} =");
        self.history.push((what, result.display()));
        if self.history.len() > HISTORY {
            self.history.remove(0);
        }
    }

    /// Switch the view: the value shown stays, what was being worked out
    /// does not.
    pub fn set_view(&mut self, view: View) {
        if self.view != view {
            let value = self.current();
            self.show(value);
            self.pending = None;
            self.repeat = None;
            self.formula.clear();
            self.last.clear();
            self.operand = false;
            self.view = view;
        }
    }

    /// Press a key.
    pub fn press(&mut self, key: Key) {
        if self.error.is_some() {
            // An error stays until C or CE, or a new number is started.
            match key {
                Key::Clear | Key::ClearEntry | Key::Digit(_) | Key::Point | Key::Insert(_) => self.error = None,
                Key::Angle | Key::Memory(Memory::Clear) => {}
                _ => return,
            }
        }
        match key {
            Key::Angle => {
                self.angle = if self.angle == Angle::Degrees { Angle::Radians } else { Angle::Degrees };
            }
            Key::Clear => {
                let (view, angle, memory, history) = (self.view, self.angle, self.memory, core::mem::take(&mut self.history));
                *self = Calculator { angle, memory, history, ..Calculator::new(view) };
            }
            Key::Memory(memory) => self.memory_key(memory),
            _ if self.view == View::Scientific => self.scientific(key),
            _ => self.standard(key),
        }
    }

    fn memory_key(&mut self, key: Memory) {
        if key == Memory::Clear {
            self.memory = None;
            return;
        }
        if key == Memory::Recall {
            if let Some(value) = self.memory {
                if self.view == View::Scientific && !self.formula.is_empty() {
                    self.formula.push_str(&value.display());
                } else {
                    self.show(value);
                    self.operand = true;
                }
            }
            return;
        }
        // The number shown; in the scientific view the formula's value.
        let value = if self.view == View::Scientific && !self.formula.is_empty() {
            match expr::evaluate(&self.formula, self.angle, self.value) {
                Ok(value) => value,
                Err(error) => return self.fail(error),
            }
        } else {
            self.current()
        };
        let stored = self.memory.unwrap_or(Dec::ZERO);
        let result = match key {
            Memory::Add => stored.add(value),
            Memory::Subtract => stored.sub(value),
            _ => Ok(value),
        };
        match result {
            Ok(result) => self.memory = Some(result),
            Err(error) => self.fail(error),
        }
        // (The next digit starts a new number.)
        if self.view == View::Standard {
            let shown = self.current();
            self.show(shown);
            self.operand = true;
        }
    }

    fn type_digit(&mut self, digit: u8) {
        let digits = self.entry.bytes().filter(u8::is_ascii_digit).count();
        if self.entry == "0" {
            self.entry.clear();
        } else if self.entry == "-0" {
            self.entry.truncate(1);
        }
        if digits < DIGITS || self.entry.is_empty() {
            self.entry.push((b'0' + digit) as char);
        }
    }

    fn standard(&mut self, key: Key) {
        match key {
            Key::Digit(digit) => {
                self.type_digit(digit);
                self.operand = true;
            }
            Key::Point => {
                if self.entry.is_empty() {
                    self.entry.push('0');
                }
                if !self.entry.contains('.') {
                    self.entry.push('.');
                }
                self.operand = true;
            }
            Key::Backspace => {
                if !self.entry.is_empty() {
                    self.entry.pop();
                    if self.entry.is_empty() || self.entry == "-" {
                        self.show(Dec::ZERO);
                    }
                }
            }
            Key::ClearEntry => {
                self.show(Dec::ZERO);
                self.operand = true;
            }
            Key::Negate => {
                if self.entry.is_empty() {
                    let value = self.value.negated();
                    self.show(value);
                    self.operand = true;
                } else if let Some(rest) = self.entry.strip_prefix('-') {
                    self.entry = rest.to_string();
                } else {
                    self.entry.insert(0, '-');
                }
            }
            Key::Op(op) => {
                let x = self.current();
                let left = match self.pending {
                    // `2 + 3 ×`: the sum first.
                    Some((left, waiting)) if self.operand => match waiting.apply(left, x) {
                        Ok(value) => value,
                        Err(error) => return self.fail(error),
                    },
                    // `2 + ×`: only the operation changes.
                    Some((left, _)) => left,
                    None => x,
                };
                self.show(left);
                self.pending = Some((left, op));
                self.operand = false;
                self.repeat = None;
            }
            Key::Equals => {
                let x = self.current();
                let (left, op, right) = match (self.pending.take(), self.repeat) {
                    // (`5 + =`: the number shown is the other operand too.)
                    (Some((left, op)), _) => (left, op, x),
                    // = again: the last operation with its right operand.
                    (None, Some((op, right))) => (x, op, right),
                    (None, None) => {
                        self.show(x);
                        return;
                    }
                };
                match op.apply(left, right) {
                    Ok(result) => {
                        self.remember(format!("{} {} {}", left.display(), op.symbol(), right.display()), result);
                        self.show(result);
                        self.repeat = Some((op, right));
                        self.operand = true;
                    }
                    Err(error) => self.fail(error),
                }
            }
            Key::Percent => {
                let x = self.current();
                let hundred = Dec::from_int(100);
                // Of the left operand when adding or taking away
                // (`200 + 10 %` adds 20); else a hundredth.
                let result = match self.pending {
                    Some((left, Op::Add | Op::Sub)) => left.mul(x).and_then(|value| value.div(hundred)),
                    _ => x.div(hundred),
                };
                self.function(result, format!("{}%", x.display()), false);
            }
            Key::Reciprocal => {
                let x = self.current();
                self.function(Dec::ONE.div(x), format!("1/({})", x.display()), true);
            }
            Key::Square => {
                let x = self.current();
                self.function(x.mul(x), format!("({})²", x.display()), true);
            }
            Key::Root => {
                let x = self.current();
                self.function(x.sqrt(), format!("√({})", x.display()), true);
            }
            _ => {}
        }
    }

    /// A one-number function's result takes the number's place.
    fn function(&mut self, result: Calc<Dec>, what: String, remember: bool) {
        match result {
            Ok(result) => {
                if remember && self.pending.is_none() {
                    self.remember(what, result);
                }
                self.show(result);
                self.operand = true;
            }
            Err(error) => self.fail(error),
        }
    }

    /// The formula ends in something a number or `Ans` can follow
    /// directly (an operator, an open parenthesis, or nothing).
    fn wants_operand(&self) -> bool {
        matches!(self.formula.chars().last(), None | Some('+' | '−' | '-' | '×' | '÷' | '^' | '('))
    }

    fn scientific(&mut self, key: Key) {
        // After a result, an operator goes on from it (`Ans+2`).
        let from_answer = |calculator: &mut Calculator| {
            if calculator.formula.is_empty() {
                calculator.formula.push_str("Ans");
            }
        };
        match key {
            Key::Digit(digit) => self.formula.push((b'0' + digit) as char),
            Key::Point => self.formula.push('.'),
            Key::Op(op) => {
                from_answer(self);
                self.formula.push_str(op.symbol());
            }
            Key::Percent => {
                from_answer(self);
                self.formula.push('%');
            }
            Key::Square => {
                from_answer(self);
                self.formula.push_str("^2");
            }
            Key::Reciprocal => {
                from_answer(self);
                self.formula.push_str("^-1");
            }
            Key::Root => self.formula.push_str("√("),
            Key::Negate => self.formula.push('-'),
            Key::Insert(text) => {
                if matches!(text, "^" | "!") {
                    from_answer(self);
                }
                self.formula.push_str(text);
            }
            Key::Backspace => {
                // A name goes whole (`sin(`, `Ans`), else one character.
                let removed = self.formula.pop();
                if removed == Some('(') || removed.is_some_and(char::is_alphabetic) {
                    while self.formula.chars().last().is_some_and(|c| c.is_ascii_alphabetic() || c == '√') {
                        self.formula.pop();
                    }
                }
            }
            Key::ClearEntry => self.formula.clear(),
            Key::Equals => {
                if self.formula.is_empty() {
                    return;
                }
                match expr::evaluate(&self.formula, self.angle, self.value) {
                    Ok(result) => {
                        let formula = core::mem::take(&mut self.formula);
                        self.remember(formula, result);
                        self.show(result);
                    }
                    Err(error) => self.fail(error),
                }
            }
            _ => {}
        }
    }

    /// The display's text, for the clipboard.
    pub fn copy(&self) -> String {
        self.display()
    }

    /// Text from the clipboard: a number becomes the number shown
    /// (standard), or the text joins the formula (scientific). False when
    /// it is nothing the calculator can take.
    pub fn paste(&mut self, text: &str) -> bool {
        let text = text.trim();
        match self.view {
            View::Standard => match Dec::parse(text) {
                Some(value) => {
                    self.error = None;
                    self.show(value);
                    self.operand = true;
                    true
                }
                None => false,
            },
            View::Scientific => {
                if text.is_empty() || expr::evaluate(text, self.angle, self.value).is_err() {
                    return false;
                }
                self.error = None;
                if !self.wants_operand() {
                    self.formula.clear();
                }
                self.formula.push_str(text);
                true
            }
        }
    }

    /// Take a result of the history (`index` from the newest, 0) back:
    /// as the number shown, or into the formula.
    pub fn recall(&mut self, index: usize) {
        let Some((_, result)) = self.history.iter().rev().nth(index).cloned() else { return };
        if let Some(value) = Dec::parse(&result) {
            self.error = None;
            if self.view == View::Scientific && !self.formula.is_empty() && self.wants_operand() {
                self.formula.push_str(&result);
            } else {
                self.show(value);
                self.operand = true;
            }
        }
    }
}
