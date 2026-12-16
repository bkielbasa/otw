//! Rust's v0 symbol names (`_R...`, RFC 2603) made readable, for the
//! kernel's symbol file (#28): the linker's map lists the kernel's
//! functions by their mangled names. Hashes and disambiguators are left
//! out, as `rustc-demangle`'s alternate form does; a name that is not v0
//! (a C name, or one this cannot read) stays as it is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// `name` demangled, or as it is.
pub fn demangle(name: &str) -> String {
    let Some(body) = name.strip_prefix("_R").or_else(|| name.strip_prefix("__R")) else {
        return String::from(name);
    };
    // A vendor suffix (`.llvm.123`) is not part of the name.
    let body = body.split('.').next().unwrap_or(body);
    let mut parser = Parser { s: body.as_bytes(), at: 0, depth: 0, out: String::new() };
    // An encoding version, if any.
    while parser.peek().is_some_and(|c| c.is_ascii_digit()) {
        parser.at += 1;
    }
    match parser.path(false) {
        Some(()) => parser.out,
        None => String::from(name),
    }
}

struct Parser<'a> {
    s: &'a [u8],
    at: usize,
    depth: u32,
    out: String,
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

    /// base-62-number: digits then `_` (`_` alone is 0, else value + 1).
    fn base62(&mut self) -> Option<u64> {
        if self.eat(b'_') {
            return Some(0);
        }
        let mut value: u64 = 0;
        loop {
            let c = self.next()?;
            let digit = match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'z' => 10 + c - b'a',
                b'A'..=b'Z' => 36 + c - b'A',
                b'_' => return value.checked_add(1),
                _ => return None,
            };
            value = value.checked_mul(62)?.checked_add(digit as u64)?;
        }
    }

    fn decimal(&mut self) -> Option<usize> {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        core::str::from_utf8(&self.s[start..self.at]).ok()?.parse().ok()
    }

    /// `s<base62>`, if there.
    fn disambiguator(&mut self) -> Option<u64> {
        if self.eat(b's') {
            self.base62().map(|n| n + 1)
        } else {
            Some(0)
        }
    }

    /// undisambiguated-identifier: ["u"] length ["_"] bytes.
    fn ident(&mut self) -> Option<&str> {
        let _punycode = self.eat(b'u');
        let length = self.decimal()?;
        self.eat(b'_');
        let start = self.at;
        let end = start.checked_add(length).filter(|&e| e <= self.s.len())?;
        self.at = end;
        core::str::from_utf8(&self.s[start..end]).ok()
    }

    fn push(&mut self, text: &str) {
        self.out.push_str(text);
    }

    /// Follow a backref: `then` runs at the place it names, and the parse
    /// comes back after it.
    fn backref(&mut self, then: fn(&mut Self) -> Option<()>) -> Option<()> {
        let start = self.at - 1;
        let target = usize::try_from(self.base62()?).ok()?;
        if target >= start {
            return None;
        }
        let back = self.at;
        self.at = target;
        let result = then(self);
        self.at = back;
        result
    }

    fn enter(&mut self) -> Option<()> {
        self.depth += 1;
        (self.depth < 64).then_some(())
    }

    fn path(&mut self, in_type: bool) -> Option<()> {
        self.enter()?;
        let result = self.path_inner(in_type);
        self.depth -= 1;
        result
    }

    fn path_inner(&mut self, in_type: bool) -> Option<()> {
        match self.next()? {
            b'C' => {
                self.disambiguator()?;
                let name = String::from(self.ident()?);
                self.push(&name);
            }
            b'N' => {
                let namespace = self.next()?;
                self.path(in_type)?;
                let disambiguator = self.disambiguator()?;
                let name = String::from(self.ident()?);
                match namespace {
                    b'C' => {
                        self.push("::{closure");
                        if !name.is_empty() {
                            self.push(":");
                            self.push(&name);
                        }
                        self.push(&format!("#{disambiguator}}}"));
                    }
                    b'S' => {
                        self.push("::{shim");
                        if !name.is_empty() {
                            self.push(":");
                            self.push(&name);
                        }
                        self.push(&format!("#{disambiguator}}}"));
                    }
                    b'A'..=b'Z' => {
                        self.push(&format!("::{{{}", namespace as char));
                        if !name.is_empty() {
                            self.push(":");
                            self.push(&name);
                        }
                        self.push(&format!("#{disambiguator}}}"));
                    }
                    _ => {
                        self.push("::");
                        self.push(&name);
                    }
                }
            }
            b'M' => {
                self.disambiguator()?;
                // The impl's own path (where it is) is not shown.
                self.skip_path()?;
                self.push("<");
                self.ty()?;
                self.push(">");
            }
            b'X' => {
                self.disambiguator()?;
                self.skip_path()?;
                self.push("<");
                self.ty()?;
                self.push(" as ");
                self.path(true)?;
                self.push(">");
            }
            b'Y' => {
                self.push("<");
                self.ty()?;
                self.push(" as ");
                self.path(true)?;
                self.push(">");
            }
            b'I' => {
                self.path(in_type)?;
                self.push(if in_type { "<" } else { "::<" });
                let mut first = true;
                while !self.eat(b'E') {
                    if !first {
                        self.push(", ");
                    }
                    first = false;
                    self.generic_arg()?;
                }
                self.push(">");
            }
            b'B' => {
                return if in_type { self.backref(|p| p.path(true)) } else { self.backref(|p| p.path(false)) };
            }
            _ => return None,
        }
        Some(())
    }

    /// Parse a path without printing it.
    fn skip_path(&mut self) -> Option<()> {
        let kept = self.out.len();
        let result = self.path(false);
        self.out.truncate(kept);
        result
    }

    fn generic_arg(&mut self) -> Option<()> {
        if self.eat(b'L') {
            self.base62()?;
            self.push("'_");
            Some(())
        } else if self.eat(b'K') {
            self.constant()
        } else {
            self.ty()
        }
    }

    fn lifetime(&mut self) -> Option<()> {
        if self.eat(b'L') {
            self.base62()?;
        }
        Some(())
    }

    fn ty(&mut self) -> Option<()> {
        self.enter()?;
        let result = self.ty_inner();
        self.depth -= 1;
        result
    }

    fn ty_inner(&mut self) -> Option<()> {
        let c = self.peek()?;
        let basic = match c {
            b'a' => Some("i8"),
            b'b' => Some("bool"),
            b'c' => Some("char"),
            b'd' => Some("f64"),
            b'e' => Some("str"),
            b'f' => Some("f32"),
            b'h' => Some("u8"),
            b'i' => Some("isize"),
            b'j' => Some("usize"),
            b'l' => Some("i32"),
            b'm' => Some("u32"),
            b'n' => Some("i128"),
            b'o' => Some("u128"),
            b's' => Some("i16"),
            b't' => Some("u16"),
            b'u' => Some("()"),
            b'v' => Some("..."),
            b'x' => Some("i64"),
            b'y' => Some("u64"),
            b'z' => Some("!"),
            b'p' => Some("_"),
            _ => None,
        };
        if let Some(name) = basic {
            self.at += 1;
            self.push(name);
            return Some(());
        }
        match c {
            b'A' => {
                self.at += 1;
                self.push("[");
                self.ty()?;
                self.push("; ");
                self.constant()?;
                self.push("]");
            }
            b'S' => {
                self.at += 1;
                self.push("[");
                self.ty()?;
                self.push("]");
            }
            b'T' => {
                self.at += 1;
                self.push("(");
                let mut count = 0;
                while !self.eat(b'E') {
                    if count > 0 {
                        self.push(", ");
                    }
                    self.ty()?;
                    count += 1;
                }
                if count == 1 {
                    self.push(",");
                }
                self.push(")");
            }
            b'R' | b'Q' => {
                self.at += 1;
                self.lifetime()?;
                self.push(if c == b'R' { "&" } else { "&mut " });
                self.ty()?;
            }
            b'P' | b'O' => {
                self.at += 1;
                self.push(if c == b'P' { "*const " } else { "*mut " });
                self.ty()?;
            }
            b'F' => {
                self.at += 1;
                if self.eat(b'G') {
                    self.base62()?;
                }
                let is_unsafe = self.eat(b'U');
                if self.eat(b'K') {
                    if !self.eat(b'C') {
                        self.ident()?;
                    }
                }
                if is_unsafe {
                    self.push("unsafe ");
                }
                self.push("fn(");
                let mut first = true;
                while !self.eat(b'E') {
                    if !first {
                        self.push(", ");
                    }
                    first = false;
                    self.ty()?;
                }
                self.push(")");
                let kept = self.out.len();
                self.push(" -> ");
                self.ty()?;
                if self.out.ends_with(" -> ()") {
                    self.out.truncate(kept);
                }
            }
            b'D' => {
                self.at += 1;
                if self.eat(b'G') {
                    self.base62()?;
                }
                self.push("dyn ");
                let mut first = true;
                while !self.eat(b'E') {
                    if !first {
                        self.push(" + ");
                    }
                    first = false;
                    self.path(true)?;
                    let mut bindings = false;
                    while self.eat(b'p') {
                        // An associated type's binding, inside the trait's
                        // generic list.
                        if self.out.ends_with('>') && !bindings {
                            self.out.pop();
                            self.push(", ");
                        } else if !bindings {
                            self.push("<");
                        } else {
                            self.push(", ");
                        }
                        bindings = true;
                        let name = String::from(self.ident()?);
                        self.push(&name);
                        self.push(" = ");
                        self.ty()?;
                    }
                    if bindings {
                        self.push(">");
                    }
                }
                self.lifetime()?;
            }
            b'B' => {
                self.at += 1;
                return self.backref(|p| p.ty());
            }
            _ => return self.path(true),
        }
        Some(())
    }

    fn constant(&mut self) -> Option<()> {
        if self.eat(b'p') {
            self.push("_");
            return Some(());
        }
        if self.eat(b'B') {
            return self.backref(|p| p.constant());
        }
        let kind = self.next()?;
        let negative = self.eat(b'n');
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
            self.at += 1;
        }
        let digits = core::str::from_utf8(&self.s[start..self.at]).ok()?;
        if !self.eat(b'_') {
            return None;
        }
        let value = if digits.is_empty() { 0 } else { u128::from_str_radix(digits, 16).ok()? };
        let text = match kind {
            b'b' => String::from(if value != 0 { "true" } else { "false" }),
            b'c' => char::from_u32(value as u32).map(|c| format!("{c:?}")).unwrap_or_else(|| String::from("_")),
            _ => format!("{}{value}", if negative { "-" } else { "" }),
        };
        self.push(&text);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::demangle;

    #[test]
    fn functions_and_statics_in_modules() {
        assert_eq!(demangle("_RNvCs1zlYC9VdXls_10otw_kernel11kernel_main"), "otw_kernel::kernel_main");
        assert_eq!(demangle("_RNvCs1zlYC9VdXls_10otw_kernel4HEAP"), "otw_kernel::HEAP");
        assert_eq!(demangle("_RNvNtNtNtCsa9js2k6d1yP_14otw_win32_core5win323nt66objctx9apartment"), "otw_win32_core::win32::nt6::objctx::apartment");
        assert_eq!(demangle("_RNvCs6dWlJzLIJ2Z_7___rustc17rust_begin_unwind"), "__rustc::rust_begin_unwind");
    }

    #[test]
    fn generic_functions_closures_and_backrefs() {
        assert_eq!(
            demangle("_RINvNtNtCsa9js2k6d1yP_14otw_win32_core5win324slow2iobNCNvNtB4_8kernel328dispatchsq_0EB6_"),
            "otw_win32_core::win32::slow::io::<bool, otw_win32_core::win32::kernel32::dispatch::{closure#28}>"
        );
    }

    #[test]
    fn inherent_impls_name_their_type() {
        assert_eq!(
            demangle("_RNvMs6_NtCsaCY2xwGkzpG_5alloc2rcINtB5_2RcNtNtNtNtCsXPHgG8LVyP_21otw_win32_d3dcompiler5win3211d3dcompiler5types9StructDefE9drop_slowBL_"),
            "<alloc::rc::Rc<otw_win32_d3dcompiler::win32::d3dcompiler::types::StructDef>>::drop_slow"
        );
    }

    #[test]
    fn trait_impls_types_and_constants() {
        // <u8 as core::fmt::Debug>::fmt
        assert_eq!(demangle("_RNvXs_NtCs1234_4core3fmthNtB4_5Debug3fmt"), "<u8 as core::fmt::Debug>::fmt");
        // a function generic over [&mut str; 3] and (u32,)
        assert_eq!(demangle("_RINvCs1_1a1fAQej3_TmEEB2_"), "a::f::<[&mut str; 3], (u32,)>");
    }

    #[test]
    fn names_that_are_not_v0_stay_as_they_are() {
        assert_eq!(demangle("otw_vector_0"), "otw_vector_0");
        assert_eq!(demangle("memcpy"), "memcpy");
        assert_eq!(demangle("_RNvC"), "_RNvC", "cut short");
        assert_eq!(demangle("_RB_"), "_RB_", "a backref to itself");
        assert_eq!(demangle("_RNvCs1zlYC9VdXls_10otw_kernel11kernel_main.llvm.1234"), "otw_kernel::kernel_main");
    }
}
