//! DBGHELP's `UnDecorateSymbolName(W)` and the C runtimes' `__unDName`: a
//! Microsoft C++ decorated name (`?Method@Class@@QAEXXZ`) made readable
//! (`public: void __thiscall Class::Method(void)`), as Windows writes it
//! (`dbg1613.c`, the `UnDecorate` lines; `cxx2327.c`, the `undname`
//! lines): functions (free, member, static, virtual, of each access),
//! constructors, destructors and operators, variables and static members,
//! vftables, the RTTI data's names, the `vcall` thunk, templates, the
//! built-in types, pointers, references, `const`, `__ptr64`,
//! `__restrict`, function pointers, the back references to names and
//! argument types, `...`, names cut short, and the flags below. A name
//! not decorated stays as it is, as does one this cannot read.
//!
//! MSVCRT.DLL's reader is the older one ([`Dialect::Old`]): it does not
//! know `$$Q`, `__vectorcall` or `decltype(auto)`, and says ` throw( ??
//! )` of a function cut short. DBGHELP and the UCRT answer alike
//! ([`Dialect::New`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// UNDNAME_NO_LEADING_UNDERSCORES: `cdecl`, `ptr64`.
pub const NO_LEADING_UNDERSCORES: u32 = 0x0001;
/// UNDNAME_NO_MS_KEYWORDS: no calling conventions, no `__ptr64`.
pub const NO_MS_KEYWORDS: u32 = 0x0002;
/// UNDNAME_NO_FUNCTION_RETURNS.
pub const NO_FUNCTION_RETURNS: u32 = 0x0004;
/// UNDNAME_NO_ALLOCATION_LANGUAGE: the function's own convention gone,
/// those of the function pointers it names kept.
pub const NO_CONVENTION: u32 = 0x0010;
/// UNDNAME_NO_THISTYPE (both halves together): nothing said of `this`.
pub const NO_THISTYPE: u32 = 0x0060;
/// UNDNAME_NO_ACCESS_SPECIFIERS: no `public:`.
pub const NO_ACCESS_SPECIFIERS: u32 = 0x0080;
/// UNDNAME_NO_MEMBER_TYPE: no `static`, no `virtual`.
pub const NO_MEMBER_TYPE: u32 = 0x0200;
/// UNDNAME_NAME_ONLY: the qualified name alone.
pub const NAME_ONLY: u32 = 0x1000;
/// UNDNAME_NO_ECSU: no `class`, `struct`, `union` before a name.
pub const NO_ECSU: u32 = 0x8000;
/// UNDNAME_32_BIT_DECODE, which the C runtimes' `type_info::name` passes
/// with [`TYPE_ONLY`]; a type alone reads the same with and without it
/// (`cxx2327.c`: `P6AHH@Z` is `int (__cdecl*)(int)` with 0x2800 and
/// with 0x2000, `int (*)(int)` with 0x2802).
pub const DECODE_32_BIT: u32 = 0x0800;
/// UNDNAME_TYPE_ONLY (UNDNAME_NO_ARGUMENTS): the name is a type's.
pub const TYPE_ONLY: u32 = 0x2000;

/// How deep types and templates may nest, and how long a text may grow
/// (back references repeat it): past either the name stays as it is.
const DEEPEST: u32 = 64;
const LONGEST: usize = 0x1_0000;

/// Which of Windows' two readers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    /// MSVCRT.DLL's.
    Old,
    /// DBGHELP's, UCRTBASE.DLL's and VCRUNTIME140.DLL's.
    New,
}

/// `name` undecorated with `flags` as DBGHELP does; None where Windows
/// fails the call (a lone `?`: ERROR_INVALID_PARAMETER).
pub fn undecorate(name: &str, flags: u32) -> Option<String> {
    undecorate_as(name, flags, Dialect::New)
}

/// [`undecorate`] as `dialect`'s reader does it.
pub fn undecorate_as(name: &str, flags: u32, dialect: Dialect) -> Option<String> {
    if name.is_empty() {
        return Some(String::from(" ?? "));
    }
    let Some(body) = name.strip_prefix('?') else {
        return Some(String::from(name));
    };
    if body.is_empty() {
        return None;
    }
    // (An operator's `?` and nothing after it.)
    if body == "?" {
        return Some(String::from(" ?? ?? "));
    }
    // A string literal's name says nothing of its text.
    if body.starts_with("?_C@") {
        return Some(String::from("`string'"));
    }
    let mut parser = Parser::new(body, flags, dialect);
    Some(parser.symbol().filter(|text| text.len() <= LONGEST).unwrap_or_else(|| String::from(name)))
}

/// A decorated type alone (`?AVfoo@@`, `PAH`: a type_info's name after
/// its dot) as the C runtimes' `__unDName` reads it with
/// UNDNAME_TYPE_ONLY (`cxx2327.c`, the `type` lines): `class foo`,
/// `int *`. What cannot be read stays as it is.
pub fn undecorate_type(name: &str, flags: u32, dialect: Dialect) -> String {
    // (Nothing, or a first character no type begins with: `x`.)
    if !name.starts_with(|c: char| c.is_ascii_uppercase() || matches!(c, '_' | '?' | '$')) {
        return String::from(" ?? ");
    }
    let mut parser = Parser::new(name, flags, dialect);
    parser.type_only = true;
    let text = parser.type_alone().filter(|text| parser.at == parser.s.len() && text.len() <= LONGEST);
    text.unwrap_or_else(|| String::from(name))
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
    dialect: Dialect,
    /// The name is a type's alone: one cut short reads with ` ?? ` for
    /// what is missing.
    type_only: bool,
    depth: u32,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str, flags: u32, dialect: Dialect) -> Self {
        Self { s: text.as_bytes(), at: 0, names: Vec::new(), args: Vec::new(), flags, dialect, type_only: false, depth: 0 }
    }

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

    fn at_end(&self) -> bool {
        self.at >= self.s.len()
    }

    /// `parse`, one level deeper; None past [`DEEPEST`].
    fn deeper<T>(&mut self, parse: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        if self.depth >= DEEPEST {
            return None;
        }
        self.depth += 1;
        let result = parse(self);
        self.depth -= 1;
        result
    }

    fn keywords(&self) -> bool {
        self.flags & NO_MS_KEYWORDS == 0
    }

    /// A Microsoft keyword as the flags write it.
    fn word<'w>(&self, keyword: &'w str) -> &'w str {
        if self.flags & NO_LEADING_UNDERSCORES != 0 {
            keyword.trim_start_matches('_')
        } else {
            keyword
        }
    }

    /// `class Name`, or the name alone without ECSU (a type alone has
    /// none with UNDNAME_NAME_ONLY either).
    fn tagged(&self, tag: &str, name: &str) -> Type {
        let bare = self.flags & NO_ECSU != 0 || (self.type_only && self.flags & NAME_ONLY != 0);
        Type::simple(&if bare {
            String::from(name)
        } else if name.starts_with(' ') {
            // (A missing name brings its own space: `class ?? `.)
            format!("{tag}{name}")
        } else {
            format!("{tag} {name}")
        })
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
            if text.len() > LONGEST {
                return None;
            }
        }
        Some(text)
    }

    /// The whole symbol (after its `?`).
    fn symbol(&mut self) -> Option<String> {
        if self.s.starts_with(b"?_R") {
            return self.rtti();
        }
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
        // (A conversion operator's name alone was not measured.)
        if special == Special::Conversion && self.flags & NAME_ONLY != 0 {
            return None;
        }
        scope.insert(0, first);
        scope.reverse();
        let qualified = scope.join("::");
        if self.flags & NAME_ONLY != 0 {
            return Some(qualified);
        }
        let Some(kind) = self.next() else {
            // Nothing says what it is. (MSVCRT leaves a template's name
            // alone as it is: `?$t@H@@`.)
            if self.dialect == Dialect::Old && self.s.starts_with(b"$") {
                return None;
            }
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

    /// The run-time type information's names, `??_R0` to `??_R4`.
    fn rtti(&mut self) -> Option<String> {
        self.at = 3;
        let which = self.next()?;
        let what = match which {
            b'0' => {
                let described = self.type_alone()?;
                if !(self.eat(b'@') && self.eat(b'8')) {
                    return None;
                }
                return Some(format!("{described} `RTTI Type Descriptor'"));
            }
            b'1' => {
                let mut numbers = [0; 4];
                for number in &mut numbers {
                    *number = self.number()?;
                }
                let [a, b, c, d] = numbers;
                format!("`RTTI Base Class Descriptor at ({a},{b},{c},{d})'")
            }
            b'2' => String::from("`RTTI Base Class Array'"),
            b'3' => String::from("`RTTI Class Hierarchy Descriptor'"),
            b'4' => String::from("`RTTI Complete Object Locator'"),
            _ => return None,
        };
        let class = self.type_name()?;
        let qualified = format!("{class}::{what}");
        let kind = self.next()?;
        if self.flags & NAME_ONLY != 0 {
            return Some(qualified);
        }
        match (which, kind) {
            (b'4', b'6') => {
                let cv = self.cv()?;
                Some(format!("{}{qualified}", if cv.is_empty() { String::new() } else { format!("{cv} ") }))
            }
            (b'1'..=b'3', b'8') => Some(qualified),
            _ => None,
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
        // (The name itself may end the symbol, without its `@`: `?f`.)
        let rest = &self.s[self.at..];
        if !rest.is_empty() && rest.iter().all(|&c| identifier(c)) {
            self.at = self.s.len();
            return Some((String::from_utf8_lossy(rest).into_owned(), Special::None));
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
            b'B' => return Some((String::from("operator"), Special::Conversion)),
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
                b'9' => "`vcall'",
                b'D' => "`vbase destructor'",
                b'E' => "`vector deleting destructor'",
                b'F' => "`default constructor closure'",
                b'G' => "`scalar deleting destructor'",
                b'U' => "operator new[]",
                b'V' => "operator delete[]",
                b'_' => {
                    let what = match self.next()? {
                        b'E' => "initializer",
                        b'F' => "atexit destructor",
                        _ => return None,
                    };
                    let of = self.fragment()?;
                    return Some((format!("`dynamic {what} for '{of}''"), Special::Operator));
                }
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
            if !identifier(self.next()?) {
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
        let result = self.deeper(|parser| {
            let name = parser.fragment()?;
            let mut list = Vec::new();
            let mut length = name.len();
            while !parser.eat(b'@') {
                let t = parser.argument()?;
                length += t.len() + 1;
                if length > LONGEST {
                    return None;
                }
                list.push(t);
            }
            let mut text = format!("{name}<{}", list.join(","));
            if text.ends_with('>') {
                text.push(' ');
            }
            text.push('>');
            Some(text)
        });
        self.names = names;
        self.args = args;
        result
    }

    /// The enclosing scopes, innermost first, to their closing `@`.
    fn scope(&mut self) -> Option<Vec<String>> {
        let mut scope = Vec::new();
        let mut length = 0;
        while !self.eat(b'@') {
            if self.at_end() {
                // The name ends without its closing `@` (`?bad@`).
                return Some(scope);
            }
            let part = self.fragment()?;
            length += part.len() + 2;
            if length > LONGEST {
                return None;
            }
            scope.push(part);
        }
        Some(scope)
    }

    /// A qualified name in a type (`Class@ns@@`), outermost first.
    fn type_name(&mut self) -> Option<String> {
        let mut parts = Vec::new();
        let mut length = 0;
        while !self.eat(b'@') {
            if self.type_only {
                // A type alone cut short: what there is of the last
                // name, and ` ?? ` for the scope that is missing.
                let rest = &self.s[self.at..];
                if rest.iter().all(|&c| identifier(c)) {
                    if !rest.is_empty() {
                        parts.push(String::from_utf8_lossy(rest).into_owned());
                        self.at = self.s.len();
                    }
                    parts.push(String::from(" ?? "));
                    break;
                }
            }
            let part = self.fragment()?;
            length += part.len() + 2;
            if length > LONGEST {
                return None;
            }
            parts.push(part);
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
            b'Q' if self.dialect == Dialect::New => "__vectorcall",
            _ => return None,
        })
    }

    /// A function pointer's convention as written (empty without the
    /// keywords).
    fn pointed_convention(&mut self) -> Option<&'static str> {
        let convention = self.calling_convention()?;
        Some(if self.keywords() { self.word(convention) } else { "" })
    }

    /// A variable or static data member: `public: static int Class::count`.
    fn variable(&mut self, kind: u8, qualified: &str) -> Option<String> {
        let (access, storage) = match kind {
            b'0' => ("private: ", "static "),
            b'1' => ("protected: ", "static "),
            b'2' => ("public: ", "static "),
            _ => ("", ""),
        };
        let top = self.peek();
        let mut t = self.data_type()?;
        let cv = self.cv()?;
        let mut out = String::new();
        if self.flags & NO_ACCESS_SPECIFIERS == 0 {
            out.push_str(access);
        }
        if self.flags & NO_MEMBER_TYPE == 0 {
            out.push_str(storage);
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
            // `$B`: the thunk that calls through a vftable's entry.
            b'$' if self.peek() == Some(b'B') => return self.vcall(qualified),
            // (`$$F` says nothing that is written.)
            b'$' if self.eat(b'$') && self.eat(b'F') => {
                let kind = self.next().filter(u8::is_ascii_uppercase)?;
                return self.function(kind, qualified, special);
            }
            _ => return None,
        };
        let mut this = String::new();
        if member {
            let ptr64 = self.eat(b'E');
            let cv = self.cv()?;
            // `(void)const ` (as measured), `(void) __ptr64`.
            let ptr64 = ptr64 && self.keywords();
            let pointer = self.word("__ptr64");
            match (cv.is_empty(), ptr64) {
                (true, true) => this = format!(" {pointer}"),
                (false, true) => this = format!("{cv} {pointer}"),
                (false, false) => this = format!("{cv} "),
                (true, false) => {}
            }
            if self.flags & NO_THISTYPE == NO_THISTYPE {
                this.clear();
            }
        }
        // A function cut short reads ` ?? ` for what is missing.
        let missing = || Type::simple(" ??");
        let convention = if self.at_end() { "??" } else { self.calling_convention()? };
        let returns = if self.at_end() {
            Some(missing())
        } else if self.eat(b'@') {
            None
        } else {
            // `?A`: a class returned by value (its cv).
            if self.eat(b'?') {
                self.cv()?;
            }
            Some(self.data_type()?)
        };
        let (args, cut) = self.arguments(true)?;
        // A conversion operator is named by the type it returns:
        // `foo::operator int`.
        let (qualified, returns) = match (special, returns) {
            (Special::Conversion, Some(t)) => (format!("{qualified} {}", t.text()), None),
            (_, returns) => (String::from(qualified), returns),
        };
        let mut out = String::new();
        if self.flags & NO_ACCESS_SPECIFIERS == 0 {
            out.push_str(access);
        }
        if self.flags & NO_MEMBER_TYPE == 0 {
            out.push_str(storage);
        }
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
        if self.keywords() && self.flags & NO_CONVENTION == 0 {
            out.push_str(self.word(convention));
            out.push(' ');
        }
        out.push_str(&qualified);
        out.push('(');
        out.push_str(&args);
        out.push(')');
        out.push_str(&this);
        out.push_str(&around.unwrap_or_default());
        if cut && self.dialect == Dialect::Old {
            out.push_str(" throw( ?? )");
        }
        Some(out)
    }

    /// `$B`, the vftable's offset, the model (`A`, flat) and the calling
    /// convention: `[thunk]: __thiscall Class::`vcall'{0,{flat}}' }'`.
    fn vcall(&mut self, qualified: &str) -> Option<String> {
        self.at += 1;
        let offset = self.number()?;
        if !self.eat(b'A') {
            return None;
        }
        let convention = self.calling_convention()?;
        let convention = if self.keywords() && self.flags & NO_CONVENTION == 0 { format!("{} ", self.word(convention)) } else { String::new() };
        Some(format!("[thunk]: {convention}{qualified}{{{offset},{{flat}}}}' }}'"))
    }

    /// A function's arguments to the end of its throw specification:
    /// `void`, a list, `...`; and whether the name ended inside them,
    /// which `top` (the symbol's own function) reads as ` ?? `.
    fn arguments(&mut self, top: bool) -> Option<(String, bool)> {
        if self.eat(b'X') {
            self.eat(b'Z');
            return Some((String::from("void"), false));
        }
        let mut list = Vec::new();
        let mut length = 0;
        let mut cut = false;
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
            if top && self.at_end() {
                list.push(String::from(" ?? "));
                cut = true;
                break;
            }
            let argument = self.argument()?;
            length += argument.len() + 1;
            if length > LONGEST {
                return None;
            }
            list.push(argument);
        }
        Some((list.join(","), cut))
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
        let t = self.deeper(Self::one_type)?;
        (t.left.len() + t.right.len() <= LONGEST).then_some(t)
    }

    fn one_type(&mut self) -> Option<Type> {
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
                b'T' if self.dialect == Dialect::New => "decltype(auto)",
                b'T' | b'Z' => "UNKNOWN",
                _ => return None,
            }),
            b'T' => {
                let name = self.type_name()?;
                self.tagged("union", &name)
            }
            b'U' => {
                let name = self.type_name()?;
                self.tagged("struct", &name)
            }
            b'V' => {
                let name = self.type_name()?;
                self.tagged("class", &name)
            }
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
                    b'Q' if self.dialect == Dialect::New => self.pointer(b'A', "&&")?,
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
            let convention = self.pointed_convention()?;
            let returns = self.data_type()?;
            let (args, _) = self.arguments(false)?;
            return Some(Type { left: format!("{} ({convention}{symbol}{own}", returns.text()), right: format!(")({args})"), pointer: true });
        }
        if self.eat(b'8') {
            // A pointer to a member function: its class, the function's
            // `this` (cv), convention, return and arguments.
            let class = self.type_name()?;
            self.eat(b'E');
            self.cv()?;
            let convention = self.pointed_convention()?;
            let returns = self.data_type()?;
            let (args, _) = self.arguments(false)?;
            return Some(Type { left: format!("{} ({convention} {class}::{symbol}{own}", returns.text()), right: format!(")({args})"), pointer: true });
        }
        let ptr64 = self.eat(b'E');
        let restrict = self.eat(b'I');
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
        for (there, keyword) in [(ptr64, "__ptr64"), (restrict, "__restrict")] {
            if there && self.keywords() {
                left.push(' ');
                left.push_str(self.word(keyword));
            }
        }
        left.push_str(own);
        Some(Type { left, right: target.right, pointer: true })
    }
}

/// Whether `c` may stand in an identifier.
fn identifier(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80
}

/// What a symbol's own name is, beyond an identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Special {
    None,
    Constructor,
    Destructor,
    Conversion,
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

#[cfg(test)]
#[path = "undname_crt_tests.rs"]
mod crt_tests;