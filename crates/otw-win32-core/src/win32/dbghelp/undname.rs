//! DBGHELP's `UnDecorateSymbolName(W)`: a Microsoft C++ decorated name
//! (`?Method@Class@@QAEXXZ`) made readable (`public: void __thiscall
//! Class::Method(void)`), as Windows writes it (`dbg1613.c`, the
//! `UnDecorate` lines): functions (free, member, static, virtual, of each
//! access), constructors, destructors and operators, variables and
//! static members, vftables, templates, the built-in types, pointers,
//! references, `const`, `__ptr64`, function pointers, the back
//! references to names and argument types, and `...`; the flags
//! UNDNAME_NO_MS_KEYWORDS, UNDNAME_NO_FUNCTION_RETURNS,
//! UNDNAME_NO_ACCESS_SPECIFIERS and UNDNAME_NAME_ONLY. A name not
//! decorated stays as it is, as does one this cannot read.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// UNDNAME_NO_MS_KEYWORDS: no calling conventions, no `__ptr64`.
pub const NO_MS_KEYWORDS: u32 = 0x0002;
/// UNDNAME_NO_FUNCTION_RETURNS.
pub const NO_FUNCTION_RETURNS: u32 = 0x0004;
/// UNDNAME_NO_ACCESS_SPECIFIERS: no `public:`.
pub const NO_ACCESS_SPECIFIERS: u32 = 0x0080;
/// UNDNAME_NAME_ONLY: the qualified name alone.
pub const NAME_ONLY: u32 = 0x1000;

/// `name` undecorated with `flags`; None where Windows fails the call
/// (a lone `?`: ERROR_INVALID_PARAMETER).
pub fn undecorate(name: &str, flags: u32) -> Option<String> {
    if name.is_empty() {
        return Some(String::from(" ?? "));
    }
    let Some(body) = name.strip_prefix('?') else {
        return Some(String::from(name));
    };
    if body.is_empty() {
        return None;
    }
    // A string literal's name says nothing of its text.
    if body.starts_with("?_C@") {
        return Some(String::from("`string'"));
    }
    let mut parser = Parser { s: body.as_bytes(), at: 0, names: Vec::new(), args: Vec::new(), flags };
    Some(parser.symbol().unwrap_or_else(|| String::from(name)))
}

/// UNDNAME_32_BIT_DECODE, which the C runtimes' `type_info::name` passes
/// with [`TYPE_ONLY`]; a type alone reads the same with and without it
/// (`cxx2327.c`: `P6AHH@Z` is `int (__cdecl*)(int)` with 0x2800 and
/// with 0x2000, `int (*)(int)` with 0x2802).
pub const DECODE_32_BIT: u32 = 0x0800;
/// UNDNAME_TYPE_ONLY (UNDNAME_NO_ARGUMENTS): the name is a type's.
pub const TYPE_ONLY: u32 = 0x2000;

/// A decorated type alone (`?AVfoo@@`, `PAH`: a type_info's name after
/// its dot) as the C runtimes' `__unDName` reads it with
/// UNDNAME_TYPE_ONLY (`cxx2327.c`, the `type` lines): `class foo`,
/// `int *`. What cannot be read stays as it is.
pub fn undecorate_type(name: &str, flags: u32) -> String {
    // (Nothing, or a first character no type begins with: `x`.)
    if !name.starts_with(|c: char| c.is_ascii_uppercase() || matches!(c, '_' | '?' | '$')) {
        return String::from(" ?? ");
    }
    let mut parser = Parser { s: name.as_bytes(), at: 0, names: Vec::new(), args: Vec::new(), flags };
    parser.type_alone().filter(|_| parser.at == parser.s.len()).unwrap_or_else(|| String::from(name))
}

/// What a decorated type reads as: the text before the declarator and,
/// for a function pointer, after it (`void (__cdecl*` and `)(int)`).
#[derive(Clone, Debug, Default)]
struct Type {
    left: String,
    right: String,
    pointer: bool,
}

impl Type {
    fn simple(text: &str) -> Self {
        Self { left: String::from(text), ..Self::default() }
    }

    fn text(&self) -> String {
        format!("{}{}", self.left, self.right)
    }
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
    /// The names met so far (back references `0`..`9`).
    names: Vec<String>,
    /// The argument types met so far that took more than one letter.
    args: Vec<String>,
    flags: u32,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.at).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let c = self.peek()?;
        self.at += 1;
        Some(c)
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn keywords(&self) -> bool {
        self.flags & NO_MS_KEYWORDS == 0
    }

    /// A type alone: `?A`, `?B`, `?C` and `?D` before a class give its
    /// `const` and `volatile` (after it, with a space: `class foo const `).
    fn type_alone(&mut self) -> Option<String> {
        if self.eat(b'?') {
            let cv = self.cv()?;
            let mut text = self.data_type()?.text();
            if !cv.is_empty() {
                text.push(' ');
                text.push_str(cv);
                text.push(' ');
            }
            return Some(text);
        }
        Some(self.data_type()?.text())
    }

    /// An encoded number: a digit is one more than itself (`0` is 1),
    /// else hexadecimal digits `A` to `P` up to an `@`; `?` first for a
    /// negative one.
    fn number(&mut self) -> Option<i64> {
        let negative = self.eat(b'?');
        let c = self.next()?;
        let value = if c.is_ascii_digit() {
            i64::from(c - b'0') + 1
        } else {
            let mut value = 0i64;
            let mut c = c;
            while c != b'@' {
                if !(b'A'..=b'P').contains(&c) {
                    return None;
                }
                value = value.checked_mul(16)?.checked_add(i64::from(c - b'A'))?;
                c = self.next()?;
            }
            value
        };
        Some(if negative { -value } else { value })
    }

    /// An array's dimensions after its `Y`: `[3][4]`.
    fn dimensions(&mut self) -> Option<String> {
        let count = self.number()?;
        let mut text = String::new();
        for _ in 0..count {
            text.push_str(&format!("[{}]", self.number()?));
        }
        Some(text)
    }

    /// The whole symbol (after its `?`).
    fn symbol(&mut self) -> Option<String> {
        let (first, special) = self.unqualified()?;
        let mut scope = self.scope()?;
        // A constructor or destructor is named after its class.
        let first = match special {
            Special::Constructor => scope.first()?.clone(),
            Special::Destructor => format!("~{}", scope.first()?),
            _ => first,
        };
        if first.is_empty() {
            return None;
        }
        scope.insert(0, first);
        scope.reverse();
        let qualified = scope.join("::");
        if self.flags & NAME_ONLY != 0 {
            return Some(qualified);
        }
        let Some(kind) = self.next() else {
            // Nothing says what it is.
            return Some(format!(" ?? {qualified}"));
        };
        match kind {
            b'0'..=b'4' => self.variable(kind, &qualified),
            b'6' | b'7' => {
                let cv = self.cv()?;
                Some(format!("{}{qualified}", if cv.is_empty() { String::new() } else { format!("{cv} ") }))
            }
            _ => self.function(kind, &qualified, special),
        }
    }

    /// The symbol's own name: an identifier, a template, an operator, a
    /// constructor or destructor.
    fn unqualified(&mut self) -> Option<(String, Special)> {
        if self.eat(b'?') {
            if self.peek() == Some(b'$') {
                self.at += 1;
                return Some((self.template()?, Special::None));
            }
            return self.operator();
        }
        Some((self.fragment()?, Special::None))
    }

    fn operator(&mut self) -> Option<(String, Special)> {
        let code = self.next()?;
        let text = match code {
            b'0' => return Some((String::new(), Special::Constructor)),
            b'1' => return Some((String::new(), Special::Destructor)),
            b'2' => "operator new",
            b'3' => "operator delete",
            b'4' => "operator=",
            b'5' => "operator>>",
            b'6' => "operator<<",
            b'7' => "operator!",
            b'8' => "operator==",
            b'9' => "operator!=",
            b'A' => "operator[]",
            b'C' => "operator->",
            b'D' => "operator*",
            b'E' => "operator++",
            b'F' => "operator--",
            b'G' => "operator-",
            b'H' => "operator+",
            b'I' => "operator&",
            b'J' => "operator->*",
            b'K' => "operator/",
            b'L' => "operator%",
            b'M' => "operator<",
            b'N' => "operator<=",
            b'O' => "operator>",
            b'P' => "operator>=",
            b'Q' => "operator,",
            b'R' => "operator()",
            b'S' => "operator~",
            b'T' => "operator^",
            b'U' => "operator|",
            b'V' => "operator&&",
            b'W' => "operator||",
            b'X' => "operator*=",
            b'Y' => "operator+=",
            b'Z' => "operator-=",
            b'_' => match self.next()? {
                b'0' => "operator/=",
                b'1' => "operator%=",
                b'2' => "operator>>=",
                b'3' => "operator<<=",
                b'4' => "operator&=",
                b'5' => "operator|=",
                b'6' => "operator^=",
                b'7' => "`vftable'",
                b'8' => "`vbtable'",
                b'D' => "`vbase destructor'",
                b'E' => "`vector deleting destructor'",
                b'F' => "`default constructor closure'",
                b'G' => "`scalar deleting destructor'",
                b'U' => "operator new[]",
                b'V' => "operator delete[]",
                _ => return None,
            },
            _ => return None,
        };
        Some((String::from(text), Special::Operator))
    }

    /// An identifier up to its `@`, or a back reference to one.
    fn fragment(&mut self) -> Option<String> {
        let c = self.peek()?;
        if c.is_ascii_digit() {
            self.at += 1;
            return self.names.get((c - b'0') as usize).cloned();
        }
        if c == b'?' && self.s.get(self.at + 1) == Some(&b'$') {
            self.at += 2;
            let name = self.template()?;
            self.remember(&name);
            return Some(name);
        }
        let start = self.at;
        while self.peek()? != b'@' {
            let c = self.next()?;
            if !(c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80) {
                return None;
            }
        }
        let name = String::from_utf8_lossy(&self.s[start..self.at]).into_owned();
        self.at += 1;
        if name.is_empty() {
            return None;
        }
        self.remember(&name);
        Some(name)
    }

    fn remember(&mut self, name: &str) {
        if self.names.len() < 10 && !self.names.iter().any(|n| n == name) {
            self.names.push(String::from(name));
        }
    }

    /// `name@args@`: `name<args>`, its own back references inside.
    fn template(&mut self) -> Option<String> {
        let names = std::mem::take(&mut self.names);
        let args = std::mem::take(&mut self.args);
        let result = (|| {
            let name = self.fragment()?;
            let mut list = Vec::new();
            while !self.eat(b'@') {
                let t = self.argument()?;
                list.push(t);
            }
            let mut text = format!("{name}<{}", list.join(","));
            if text.ends_with('>') {
                text.push(' ');
            }
            text.push('>');
            Some(text)
        })();
        self.names = names;
        self.args = args;
        result
    }

    /// The enclosing scopes, innermost first, to their closing `@`.
    fn scope(&mut self) -> Option<Vec<String>> {
        let mut scope = Vec::new();
        while !self.eat(b'@') {
            if self.peek().is_none() {
                // The name ends without its closing `@` (`?bad@`).
                return Some(scope);
            }
            scope.push(self.fragment()?);
        }
        Some(scope)
    }

    /// A qualified name in a type (`Class@ns@@`), outermost first.
    fn type_name(&mut self) -> Option<String> {
        let mut parts = Vec::new();
        while !self.eat(b'@') {
            parts.push(self.fragment()?);
        }
        parts.reverse();
        Some(parts.join("::"))
    }

    /// A cv letter: `A` none, `B` const, `C` volatile, `D` both.
    fn cv(&mut self) -> Option<&'static str> {
        Some(match self.next()? {
            b'A' => "",
            b'B' => "const",
            b'C' => "volatile",
            b'D' => "const volatile",
            _ => return None,
        })
    }

    fn calling_convention(&mut self) -> Option<&'static str> {
        Some(match self.next()? {
            b'A' | b'B' => "__cdecl",
            b'C' | b'D' => "__pascal",
            b'E' | b'F' => "__thiscall",
            b'G' | b'H' => "__stdcall",
            b'I' | b'J' => "__fastcall",
            b'M' | b'N' => "__clrcall",
            b'Q' => "__vectorcall",
            _ => return None,
        })
    }

    /// A variable or static data member: `public: static int Class::count`.
    fn variable(&mut self, kind: u8, qualified: &str) -> Option<String> {
        let access = match kind {
            b'0' => "private: static ",
            b'1' => "protected: static ",
            b'2' => "public: static ",
            _ => "",
        };
        let top = self.peek();
        let mut t = self.data_type()?;
        let cv = self.cv()?;
        let mut out = String::new();
        if self.flags & NO_ACCESS_SPECIFIERS != 0 {
            out.push_str(access.split(": ").last().unwrap_or(""));
        } else {
            out.push_str(access);
        }
        // A pointer variable is const by the letter after its type, not
        // by its pointer's own (`cxx2327.c`: `?a@@3QAHA` is `int * a`,
        // `?p@@3PBDB` `char const * const p`).
        if t.pointer {
            let own = match top {
                Some(b'Q') => " const",
                Some(b'R') => " volatile",
                Some(b'S') => " const volatile",
                _ => "",
            };
            if let Some(without) = t.left.strip_suffix(own).filter(|_| !own.is_empty()) {
                t.left = String::from(without);
            }
        }
        out.push_str(&t.left);
        if !cv.is_empty() {
            out.push(' ');
            out.push_str(cv);
        }
        out.push(' ');
        out.push_str(qualified);
        out.push_str(&t.right);
        Some(out)
    }

    fn function(&mut self, kind: u8, qualified: &str, special: Special) -> Option<String> {
        let (access, member, storage) = match kind {
            b'A' | b'B' => ("private: ", true, ""),
            b'C' | b'D' => ("private: ", false, "static "),
            b'E' | b'F' => ("private: ", true, "virtual "),
            b'I' | b'J' => ("protected: ", true, ""),
            b'K' | b'L' => ("protected: ", false, "static "),
            b'M' | b'N' => ("protected: ", true, "virtual "),
            b'Q' | b'R' => ("public: ", true, ""),
            b'S' | b'T' => ("public: ", false, "static "),
            b'U' | b'V' => ("public: ", true, "virtual "),
            b'Y' | b'Z' => ("", false, ""),
            _ => return None,
        };
        let mut this = String::new();
        if member {
            let ptr64 = self.eat(b'E');
            let cv = self.cv()?;
            // `(void)const ` (as measured), `(void) __ptr64`.
            let ptr64 = ptr64 && self.keywords();
            match (cv.is_empty(), ptr64) {
                (true, true) => this.push_str(" __ptr64"),
                (false, true) => this.push_str(&format!("{cv} __ptr64")),
                (false, false) => this.push_str(&format!("{cv} ")),
                (true, false) => {}
            }
        }
        let convention = self.calling_convention()?;
        let returns = if self.eat(b'@') {
            None
        } else {
            // `?A`: a class returned by value (its cv).
            if self.eat(b'?') {
                self.cv()?;
            }
            Some(self.data_type()?)
        };
        let args = self.arguments()?;
        let _ = special;
        let mut out = String::new();
        if self.flags & NO_ACCESS_SPECIFIERS == 0 {
            out.push_str(access);
        }
        out.push_str(storage);
        // A function that returns a pointer to a function is written
        // inside that pointer's declarator: `void (__cdecl*__cdecl
        // f(int))(void)` (`cxx2327.c`).
        let returns = returns.filter(|_| self.flags & NO_FUNCTION_RETURNS == 0);
        let around = returns.as_ref().filter(|t| !t.right.is_empty()).map(|t| t.right.clone());
        if let Some(t) = &returns {
            if around.is_some() {
                out.push_str(&t.left);
            } else {
                out.push_str(&t.text());
                out.push(' ');
            }
        }
        if self.keywords() {
            out.push_str(convention);
            out.push(' ');
        }
        out.push_str(qualified);
        out.push('(');
        out.push_str(&args);
        out.push(')');
        out.push_str(&this);
        out.push_str(&around.unwrap_or_default());
        Some(out)
    }

    /// A function's arguments to the end of its throw specification:
    /// `void`, a list, `...`.
    fn arguments(&mut self) -> Option<String> {
        if self.eat(b'X') {
            self.eat(b'Z');
            return Some(String::from("void"));
        }
        let mut list = Vec::new();
        loop {
            if self.eat(b'@') {
                self.eat(b'Z');
                break;
            }
            if self.eat(b'Z') {
                list.push(String::from("..."));
                self.eat(b'Z');
                break;
            }
            list.push(self.argument()?);
        }
        Some(list.join(","))
    }

    /// One argument type, or a back reference to one.
    fn argument(&mut self) -> Option<String> {
        let c = self.peek()?;
        if c.is_ascii_digit() {
            self.at += 1;
            return self.args.get((c - b'0') as usize).cloned();
        }
        let start = self.at;
        let text = self.data_type()?.text();
        if self.at - start > 1 && self.args.len() < 10 {
            self.args.push(text.clone());
        }
        Some(text)
    }

    /// A type.
    fn data_type(&mut self) -> Option<Type> {
        let c = self.next()?;
        Some(match c {
            b'C' => Type::simple("signed char"),
            b'D' => Type::simple("char"),
            b'E' => Type::simple("unsigned char"),
            b'F' => Type::simple("short"),
            b'G' => Type::simple("unsigned short"),
            b'H' => Type::simple("int"),
            b'I' => Type::simple("unsigned int"),
            b'J' => Type::simple("long"),
            b'K' => Type::simple("unsigned long"),
            b'M' => Type::simple("float"),
            b'N' => Type::simple("double"),
            b'O' => Type::simple("long double"),
            b'X' => Type::simple("void"),
            b'_' => Type::simple(match self.next()? {
                b'D' => "__int8",
                b'E' => "unsigned __int8",
                b'F' => "__int16",
                b'G' => "unsigned __int16",
                b'H' => "__int32",
                b'I' => "unsigned __int32",
                b'J' => "__int64",
                b'K' => "unsigned __int64",
                b'N' => "bool",
                b'Q' => "char8_t",
                b'S' => "char16_t",
                b'U' => "char32_t",
                b'W' => "wchar_t",
                _ => return None,
            }),
            b'T' => Type::simple(&format!("union {}", self.type_name()?)),
            b'U' => Type::simple(&format!("struct {}", self.type_name()?)),
            b'V' => Type::simple(&format!("class {}", self.type_name()?)),
            b'W' => {
                // The enum's underlying type: `4` int.
                self.next()?;
                Type::simple(&format!("enum {}", self.type_name()?))
            }
            b'P' | b'Q' | b'R' | b'S' => self.pointer(c, "*")?,
            b'A' | b'B' => self.pointer(c, "&")?,
            b'$' => {
                // `$0`: a template's integer argument.
                if self.eat(b'0') {
                    return Some(Type::simple(&self.number()?.to_string()));
                }
                if !self.eat(b'$') {
                    return None;
                }
                match self.next()? {
                    // `$$Q`: an rvalue reference.
                    b'Q' => self.pointer(b'A', "&&")?,
                    // `$$BY`: an array itself (`int [3]`).
                    b'B' if self.eat(b'Y') => {
                        let dimensions = self.dimensions()?;
                        let element = self.data_type()?;
                        Type { left: element.left, right: format!(" {dimensions}{}", element.right), pointer: false }
                    }
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    /// A pointer or reference (`kind`: P, Q, R, S; A, B) to what follows.
    fn pointer(&mut self, kind: u8, symbol: &str) -> Option<Type> {
        let own = match kind {
            b'Q' => " const",
            b'R' | b'B' => " volatile",
            b'S' => " const volatile",
            _ => "",
        };
        if self.eat(b'6') {
            // A function pointer: convention, return, arguments.
            let convention = self.calling_convention()?;
            let returns = self.data_type()?;
            let args = self.arguments()?;
            let convention = if self.keywords() { convention } else { "" };
            return Some(Type { left: format!("{} ({convention}{symbol}{own}", returns.text()), right: format!(")({args})"), pointer: true });
        }
        if self.eat(b'8') {
            // A pointer to a member function: its class, the function's
            // `this` (cv), convention, return and arguments.
            let class = self.type_name()?;
            self.eat(b'E');
            self.cv()?;
            let convention = self.calling_convention()?;
            let returns = self.data_type()?;
            let args = self.arguments()?;
            let convention = if self.keywords() { convention } else { "" };
            return Some(Type { left: format!("{} ({convention} {class}::{symbol}{own}", returns.text()), right: format!(")({args})"), pointer: true });
        }
        let ptr64 = self.eat(b'E');
        if let Some(member @ (b'Q' | b'R' | b'S' | b'T')) = self.peek() {
            // A pointer to a data member: its cv, its class, its type.
            self.at += 1;
            let cv = ["", "const", "volatile", "const volatile"][(member - b'Q') as usize];
            let class = self.type_name()?;
            let target = self.data_type()?;
            let mut left = target.left;
            if !cv.is_empty() {
                left.push(' ');
                left.push_str(cv);
            }
            left.push_str(&format!(" {class}::{symbol}{own}"));
            return Some(Type { left, right: target.right, pointer: true });
        }
        let cv = self.cv()?;
        if self.eat(b'Y') {
            // A pointer to an array: `int (*)[3]`.
            let dimensions = self.dimensions()?;
            let element = self.data_type()?;
            let mut left = element.left;
            if !cv.is_empty() {
                left.push(' ');
                left.push_str(cv);
            }
            left.push_str(&format!(" ({symbol}{own}"));
            return Some(Type { left, right: format!("){dimensions}{}", element.right), pointer: true });
        }
        let target = self.data_type()?;
        let mut left = target.left;
        // (A const pointer says so itself, `Q`: `ABQBD` is `char const *
        // const &`, the word once.)
        if !cv.is_empty() && !(target.pointer && left.ends_with(cv)) {
            left.push(' ');
            left.push_str(cv);
        }
        left.push(' ');
        left.push_str(symbol);
        if ptr64 && self.keywords() {
            left.push_str(" __ptr64");
        }
        left.push_str(own);
        Some(Type { left, right: target.right, pointer: true })
    }
}

/// What a symbol's own name is, beyond an identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Special {
    None,
    Constructor,
    Destructor,
    Operator,
}

/// What `UnDecorateSymbolName` writes into a buffer of `size`
/// characters: at most `size - 2` of them, as measured.
pub fn fit(text: &str, size: usize) -> String {
    text.chars().take(size.saturating_sub(2)).collect()
}

#[cfg(test)]
#[path = "undname_tests.rs"]
mod tests;
