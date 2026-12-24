//! HLSL's syntax: declarations (variables, structs, cbuffers, functions
//! with their semantics, registers and attributes), statements and
//! expressions, over the tokens of the preprocessor GLSL shares
//! (`opengl::glsl::lex`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use otw_shader::glsl::lex::{Tok, Token};

type R<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Int(i64, bool),
    Float(f32),
    Bool(bool),
    Name(String),
    /// `-x`, `!x`, `~x`, `+x`, `++x`, `--x`.
    Unary(&'static str, Box<Expr>),
    /// `x++`, `x--`.
    Post(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    /// `=`, `+=`, ...
    Assign(&'static str, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    /// A function, an intrinsic or a constructor (`float4(...)`).
    Call(String, Vec<Expr>),
    /// A constructor of a templated type (`vector<float, 4>(...)`).
    Construct(TypeName, Vec<Expr>),
    /// `object.Method(...)`.
    Method(Box<Expr>, String, Vec<Expr>),
    Field(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Cast(TypeName, Box<Expr>),
    /// `{ a, b, ... }`.
    List(Vec<Expr>),
    Comma(Box<Expr>, Box<Expr>),
}

/// A type as written: its name, template arguments and array sizes.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeName {
    pub name: String,
    /// `<float4>`, `<float, 4>`, `<float4, 8>`: types or numbers.
    pub args: Vec<TemplateArg>,
    pub row_major: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TemplateArg {
    Type(TypeName),
    Number(i64),
}

impl TypeName {
    pub fn named(name: &str) -> Self {
        TypeName { name: name.into(), args: Vec::new(), row_major: None }
    }
}

/// `: register(c0)`, `: packoffset(c1.z)`, `: SEMANTIC`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Binding {
    pub semantic: Option<String>,
    /// (register class letter, number).
    pub register: Option<(char, u32)>,
    /// (register, component).
    pub packoffset: Option<(u32, u32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Modifiers {
    pub is_static: bool,
    pub is_const: bool,
    pub uniform: bool,
    pub is_in: bool,
    pub is_out: bool,
    /// nointerpolation, linear, centroid, noperspective, sample.
    pub interpolation: Vec<String>,
    pub groupshared: bool,
    /// Geometry shader inputs and outputs: point, line, triangle, ...
    pub primitive: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VarDecl {
    pub modifiers: Modifiers,
    pub ty: TypeName,
    pub name: String,
    /// Array sizes, outermost first (`None`: unsized, from the
    /// initializer).
    pub arrays: Vec<Option<Expr>>,
    pub binding: Binding,
    pub init: Option<Expr>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Expr(Expr),
    Decl(Vec<VarDecl>),
    Block(Vec<Stmt>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    For(Option<Box<Stmt>>, Option<Expr>, Option<Expr>, Box<Stmt>),
    While(Expr, Box<Stmt>),
    DoWhile(Box<Stmt>, Expr),
    /// The switch's value, then its cases in order: (labels, body), a label
    /// of `None` being `default`.
    Switch(Expr, Vec<(Vec<Option<Expr>>, Vec<Stmt>)>),
    Break,
    Continue,
    Return(Option<Expr>),
    Discard,
    Empty,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub modifiers: Modifiers,
    pub ty: TypeName,
    pub name: String,
    pub arrays: Vec<Option<Expr>>,
    pub binding: Binding,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub ret: TypeName,
    pub name: String,
    pub params: Vec<Param>,
    pub semantic: Option<String>,
    pub body: Option<Vec<Stmt>>,
    /// `[numthreads(...)]`, `[maxvertexcount(n)]`, ... as (name, numbers).
    pub attributes: Vec<(String, Vec<i64>)>,
    /// The attributes' words and other numbers: `[domain("quad")]`,
    /// `[patchconstantfunc("constants")]`, `[maxtessfactor(15.5)]`, as
    /// (name, its first word or non-integer number as written).
    pub attribute_words: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub modifiers: Modifiers,
    pub ty: TypeName,
    pub name: String,
    pub arrays: Vec<Option<Expr>>,
    pub semantic: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum External {
    Struct(String, Vec<Field>),
    Var(Vec<VarDecl>),
    /// `cbuffer Name : register(bN) { ... }` (or tbuffer).
    CBuffer(String, Option<u32>, Vec<VarDecl>),
    Function(Function),
    Typedef(TypeName, String, Vec<Option<Expr>>),
}

const MODIFIERS: [&str; 20] = [
    "static", "const", "uniform", "in", "out", "inout", "nointerpolation", "linear", "centroid", "noperspective", "sample", "extern",
    "volatile", "precise", "groupshared", "shared", "inline", "point", "line", "triangle",
];

pub struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    /// Names of structs and typedefs met so far.
    types: Vec<String>,
    /// `row_major`/`column_major` among the modifiers just read.
    pending_major: Option<bool>,
    /// `#pragma pack_matrix` lines: (line, by rows), in order.
    packing: Vec<(u32, bool)>,
}

fn is_builtin_type(name: &str) -> bool {
    const SCALARS: [&str; 13] =
        ["float", "half", "double", "int", "uint", "bool", "dword", "min16float", "min10float", "min16int", "min12int", "min16uint", "void"];
    if SCALARS.contains(&name) || matches!(name, "vector" | "matrix" | "string") {
        return true;
    }
    for s in SCALARS {
        if let Some(rest) = name.strip_prefix(s) {
            let b = rest.as_bytes();
            if (b.len() == 1 && (b'1'..=b'4').contains(&b[0]))
                || (b.len() == 3 && (b'1'..=b'4').contains(&b[0]) && b[1] == b'x' && (b'1'..=b'4').contains(&b[2]))
            {
                return true;
            }
        }
    }
    name.starts_with("Texture")
        || name.starts_with("RWTexture")
        || name.starts_with("Buffer")
        || name.starts_with("RWBuffer")
        || name.starts_with("StructuredBuffer")
        || name.starts_with("RWStructuredBuffer")
        || name.starts_with("AppendStructuredBuffer")
        || name.starts_with("ConsumeStructuredBuffer")
        || name.starts_with("ByteAddressBuffer")
        || name.starts_with("RWByteAddressBuffer")
        || matches!(name, "SamplerState" | "SamplerComparisonState" | "sampler" | "sampler2D" | "sampler3D" | "samplerCUBE")
        || name.ends_with("Stream")
        || name == "InputPatch"
        || name == "OutputPatch"
}

impl<'a> Parser<'a> {
    pub fn new(tokens: &'a [Token]) -> Self {
        Parser { tokens, at: 0, types: Vec::new(), pending_major: None, packing: Vec::new() }
    }

    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.at).map(|t| &t.tok)
    }

    fn peek_at(&self, offset: usize) -> Option<&Tok> {
        self.tokens.get(self.at + offset).map(|t| &t.tok)
    }

    fn line(&self) -> u32 {
        self.tokens.get(self.at).or(self.tokens.last()).map_or(0, |t| t.line)
    }

    fn error<T>(&self, what: &str) -> R<T> {
        let near = match self.peek() {
            Some(Tok::Ident(s)) => s.clone(),
            Some(Tok::Punct(p)) => (*p).into(),
            Some(Tok::Int(v, _)) => v.to_string(),
            Some(Tok::Float(v)) => v.to_string(),
            None => "the end".into(),
        };
        Err(format!("({}): error X3000: {what} near '{near}'", self.line()))
    }

    fn is(&self, p: &str) -> bool {
        matches!(self.peek(), Some(Tok::Punct(q)) if *q == p)
    }

    fn is_word(&self, w: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(q)) if q == w)
    }

    fn eat(&mut self, p: &str) -> bool {
        if self.is(p) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn eat_word(&mut self, w: &str) -> bool {
        if self.is_word(w) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, p: &str) -> R<()> {
        if self.eat(p) {
            Ok(())
        } else {
            self.error(&format!("expected '{p}'"))
        }
    }

    fn ident(&mut self) -> R<String> {
        match self.peek() {
            Some(Tok::Ident(s)) => {
                let s = s.clone();
                self.at += 1;
                Ok(s)
            }
            _ => self.error("expected a name"),
        }
    }

    fn is_type_name(&self, name: &str) -> bool {
        is_builtin_type(name) || self.types.iter().any(|t| t == name)
    }

    /// Whether a declaration starts here (modifiers or a type, then a
    /// name).
    fn starts_declaration(&self) -> bool {
        let mut i = 0;
        loop {
            match self.peek_at(i) {
                Some(Tok::Ident(w)) if MODIFIERS.contains(&w.as_str()) || w == "row_major" || w == "column_major" => i += 1,
                Some(Tok::Ident(w)) if w == "struct" => return true,
                Some(Tok::Ident(w)) if self.is_type_name(w) => {
                    // A type then a name (or a template), not a
                    // constructor call.
                    return match self.peek_at(i + 1) {
                        Some(Tok::Ident(_)) => true,
                        Some(Tok::Punct("<")) => true,
                        _ => false,
                    };
                }
                _ => return false,
            }
        }
    }

    fn modifiers(&mut self) -> Modifiers {
        let mut m = Modifiers::default();
        let mut row_major = None;
        while let Some(Tok::Ident(w)) = self.peek() {
            match w.as_str() {
                "static" => m.is_static = true,
                "const" => m.is_const = true,
                "uniform" => m.uniform = true,
                "in" => m.is_in = true,
                "out" => m.is_out = true,
                "inout" => {
                    m.is_in = true;
                    m.is_out = true;
                }
                "groupshared" | "shared" => m.groupshared = true,
                "nointerpolation" | "linear" | "centroid" | "noperspective" | "sample" => m.interpolation.push(w.clone()),
                "point" | "line" | "triangle" | "lineadj" | "triangleadj" => m.primitive = Some(w.clone()),
                "extern" | "volatile" | "precise" | "inline" => {}
                "row_major" => row_major = Some(true),
                "column_major" => row_major = Some(false),
                _ => break,
            }
            self.at += 1;
        }
        self.pending_major = row_major;
        m
    }

    fn type_name(&mut self) -> R<TypeName> {
        let major = self.pending_major.take();
        // `row_major` can also come after other modifiers.
        let major = if self.eat_word("row_major") {
            Some(true)
        } else if self.eat_word("column_major") {
            Some(false)
        } else {
            major
        };
        // Neither written: the `#pragma pack_matrix` before it, if any.
        let line = self.line();
        let major = major.or_else(|| self.packing.iter().rev().find(|p| p.0 < line).map(|p| p.1));
        let name = self.ident()?;
        let mut ty = TypeName { name, args: Vec::new(), row_major: major };
        if self.is("<") && self.is_type_name(&ty.name) {
            self.at += 1;
            loop {
                match self.peek().cloned() {
                    Some(Tok::Int(v, _)) => {
                        self.at += 1;
                        ty.args.push(TemplateArg::Number(v));
                    }
                    Some(Tok::Ident(_)) => {
                        let inner = self.type_name()?;
                        ty.args.push(TemplateArg::Type(inner));
                    }
                    _ => return self.error("expected a template argument"),
                }
                if self.eat(",") {
                    continue;
                }
                // `>>` closing two templates.
                if self.is(">>") {
                    return self.error("nested templates are not supported");
                }
                self.expect(">")?;
                break;
            }
        }
        Ok(ty)
    }

    fn array_sizes(&mut self) -> R<Vec<Option<Expr>>> {
        let mut sizes = Vec::new();
        while self.eat("[") {
            if self.eat("]") {
                sizes.push(None);
            } else {
                sizes.push(Some(self.expression()?));
                self.expect("]")?;
            }
        }
        Ok(sizes)
    }

    /// `: SEMANTIC`, `: register(x)`, `: packoffset(c)` (any number).
    fn binding(&mut self) -> R<Binding> {
        let mut b = Binding::default();
        while self.is(":") && !matches!(self.peek_at(1), Some(Tok::Punct(_))) {
            self.at += 1;
            let word = self.ident()?;
            match word.as_str() {
                "register" => {
                    self.expect("(")?;
                    let mut text = self.ident()?;
                    // `register(ps, c0)`: a profile first.
                    if self.eat(",") {
                        text = self.ident()?;
                    }
                    let letter = text.chars().next().unwrap_or('c').to_ascii_lowercase();
                    let number = text[1..].parse::<u32>().unwrap_or(0);
                    // `register(c0[2])`.
                    let number = if self.eat("[") {
                        let extra = match self.peek() {
                            Some(Tok::Int(v, _)) => *v as u32,
                            _ => 0,
                        };
                        self.at += 1;
                        self.expect("]")?;
                        number + extra
                    } else {
                        number
                    };
                    if self.eat(",") {
                        self.ident()?;
                    }
                    self.expect(")")?;
                    b.register = Some((letter, number));
                }
                "packoffset" => {
                    self.expect("(")?;
                    let text = self.ident()?;
                    let number = text.trim_start_matches(['c', 'C']).parse::<u32>().unwrap_or(0);
                    let mut component = 0;
                    if self.eat(".") {
                        let c = self.ident()?;
                        component = match c.as_str() {
                            "x" | "r" => 0,
                            "y" | "g" => 1,
                            "z" | "b" => 2,
                            _ => 3,
                        };
                    }
                    self.expect(")")?;
                    b.packoffset = Some((number, component));
                }
                _ => b.semantic = Some(word),
            }
        }
        Ok(b)
    }

    fn fields(&mut self) -> R<Vec<Field>> {
        let mut fields = Vec::new();
        self.expect("{")?;
        while !self.eat("}") {
            let modifiers = self.modifiers();
            let ty = self.type_name()?;
            loop {
                let name = self.ident()?;
                let arrays = self.array_sizes()?;
                let binding = self.binding()?;
                fields.push(Field { modifiers: modifiers.clone(), ty: ty.clone(), name, arrays, semantic: binding.semantic });
                if !self.eat(",") {
                    break;
                }
            }
            self.expect(";")?;
        }
        Ok(fields)
    }

    /// `[name(args)]` attributes, as numbers.
    fn attributes(&mut self) -> R<Vec<(String, Vec<i64>)>> {
        Ok(self.attributes_with_words()?.0)
    }

    /// `[name(args)]` attributes: their numbers, and their words.
    fn attributes_with_words(&mut self) -> R<(Vec<(String, Vec<i64>)>, Vec<(String, String)>)> {
        let mut out = Vec::new();
        let mut words = Vec::new();
        while self.is("[") && matches!(self.peek_at(1), Some(Tok::Ident(_))) {
            self.at += 1;
            let name = self.ident()?;
            let mut args = Vec::new();
            if self.eat("(") {
                let mut depth = 0;
                while !(depth == 0 && self.is(")")) {
                    match self.peek() {
                        Some(Tok::Int(v, _)) => args.push(*v),
                        Some(Tok::Ident(w)) if !words.iter().any(|(n, _): &(String, String)| *n == name) => words.push((name.clone(), w.clone())),
                        Some(Tok::Float(v)) if !words.iter().any(|(n, _): &(String, String)| *n == name) => words.push((name.clone(), format!("{v}"))),
                        Some(Tok::Punct("(")) => depth += 1,
                        Some(Tok::Punct(")")) => depth -= 1,
                        None => return self.error("attribute without ')'"),
                        _ => {}
                    }
                    self.at += 1;
                }
                self.expect(")")?;
            }
            self.expect("]")?;
            out.push((name, args));
        }
        Ok((out, words))
    }

    fn declarators(&mut self, modifiers: &Modifiers, ty: &TypeName) -> R<Vec<VarDecl>> {
        let mut decls = Vec::new();
        loop {
            let name = self.ident()?;
            let arrays = self.array_sizes()?;
            let binding = self.binding()?;
            // A sampler's effect state block, `SamplerState s { Filter =
            // Linear; ... };` or Direct3D 9's `sampler s = sampler_state
            // { ... };`: read and left out (outside an effect the program
            // sets the sampler's state itself). OBS Studio writes every
            // sampler so (#1916).
            let sampler = matches!(ty.name.as_str(), "SamplerState" | "SamplerComparisonState" | "sampler" | "sampler2D" | "sampler3D" | "samplerCUBE");
            if sampler && (self.is("{") || (self.is("=") && matches!(self.peek_at(1), Some(Tok::Ident(w)) if w == "sampler_state"))) {
                if self.eat("=") {
                    self.at += 1;
                }
                self.state_block()?;
                decls.push(VarDecl { modifiers: modifiers.clone(), ty: ty.clone(), name, arrays, binding, init: None });
                if !self.eat(",") {
                    break;
                }
                continue;
            }
            let init = if self.eat("=") { Some(self.assignment()?) } else { None };
            decls.push(VarDecl { modifiers: modifiers.clone(), ty: ty.clone(), name, arrays, binding, init });
            if !self.eat(",") {
                break;
            }
        }
        Ok(decls)
    }

    /// Skip a `{ ... }` block of effect states, nested braces and all.
    fn state_block(&mut self) -> R<()> {
        self.expect("{")?;
        let mut depth = 1;
        while depth > 0 {
            if self.peek().is_none() {
                return self.error("expected '}'");
            }
            if self.is("{") {
                depth += 1;
            } else if self.is("}") {
                depth -= 1;
            }
            self.at += 1;
        }
        Ok(())
    }

    pub fn translation_unit(&mut self) -> R<Vec<External>> {
        let mut out = Vec::new();
        while self.peek().is_some() {
            if self.eat(";") {
                continue;
            }
            let (attributes, attribute_words) = self.attributes_with_words()?;
            if self.is_word("cbuffer") || self.is_word("tbuffer") {
                self.at += 1;
                let name = self.ident()?;
                let binding = self.binding()?;
                self.expect("{")?;
                let mut vars = Vec::new();
                while !self.eat("}") {
                    let modifiers = self.modifiers();
                    // A struct defined among the constants (ANGLE's
                    // SamplerMetadata), with or without members of it.
                    if self.eat_word("struct") {
                        let name = self.ident()?;
                        self.types.push(name.clone());
                        let fields = self.fields()?;
                        out.push(External::Struct(name.clone(), fields));
                        if !self.eat(";") {
                            vars.extend(self.declarators(&modifiers, &TypeName::named(&name))?);
                            self.expect(";")?;
                        }
                        continue;
                    }
                    let ty = self.type_name()?;
                    vars.extend(self.declarators(&modifiers, &ty)?);
                    self.expect(";")?;
                }
                self.eat(";");
                let slot = binding.register.map(|(_, n)| n);
                out.push(External::CBuffer(name, slot, vars));
                continue;
            }
            if self.eat_word("typedef") {
                let _ = self.modifiers();
                let ty = self.type_name()?;
                let name = self.ident()?;
                let arrays = self.array_sizes()?;
                self.expect(";")?;
                self.types.push(name.clone());
                out.push(External::Typedef(ty, name, arrays));
                continue;
            }
            let modifiers = self.modifiers();
            if self.eat_word("struct") {
                let name = self.ident()?;
                self.types.push(name.clone());
                let fields = self.fields()?;
                out.push(External::Struct(name.clone(), fields));
                if self.eat(";") {
                    continue;
                }
                // `struct S { ... } s;`
                let ty = TypeName::named(&name);
                out.push(External::Var(self.declarators(&modifiers, &ty)?));
                self.expect(";")?;
                continue;
            }
            let ty = self.type_name()?;
            let name = self.ident()?;
            if self.eat("(") {
                let params = self.params()?;
                let binding = self.binding()?;
                let body = if self.eat(";") { None } else { Some(self.block()?) };
                out.push(External::Function(Function { ret: ty, name, params, semantic: binding.semantic, body, attributes, attribute_words }));
                continue;
            }
            self.at -= 1;
            let decls = self.declarators(&modifiers, &ty)?;
            self.expect(";")?;
            out.push(External::Var(decls));
        }
        Ok(out)
    }

    fn params(&mut self) -> R<Vec<Param>> {
        let mut params = Vec::new();
        if self.eat(")") {
            return Ok(params);
        }
        if self.is_word("void") && self.peek_at(1) == Some(&Tok::Punct(")")) {
            self.at += 2;
            return Ok(params);
        }
        loop {
            let modifiers = self.modifiers();
            let ty = self.type_name()?;
            let name = self.ident()?;
            let arrays = self.array_sizes()?;
            let binding = self.binding()?;
            if self.eat("=") {
                self.assignment()?;
            }
            params.push(Param { modifiers, ty, name, arrays, binding });
            if self.eat(")") {
                break;
            }
            self.expect(",")?;
        }
        Ok(params)
    }

    fn block(&mut self) -> R<Vec<Stmt>> {
        self.expect("{")?;
        let mut out = Vec::new();
        while !self.eat("}") {
            if self.peek().is_none() {
                return self.error("expected '}'");
            }
            out.push(self.statement()?);
        }
        Ok(out)
    }

    fn statement(&mut self) -> R<Stmt> {
        // [loop], [unroll], [branch], [flatten], ... change nothing here.
        self.attributes()?;
        if self.is("{") {
            return Ok(Stmt::Block(self.block()?));
        }
        if self.eat(";") {
            return Ok(Stmt::Empty);
        }
        let word = match self.peek() {
            Some(Tok::Ident(w)) => w.clone(),
            _ => String::new(),
        };
        match word.as_str() {
            "if" => {
                self.at += 1;
                let cond = self.condition()?;
                let then = self.statement()?;
                let otherwise = if self.eat_word("else") { Some(Box::new(self.statement()?)) } else { None };
                Ok(Stmt::If(cond, Box::new(then), otherwise))
            }
            "for" => {
                self.at += 1;
                self.expect("(")?;
                let init = if self.eat(";") {
                    None
                } else {
                    let s = self.simple_statement()?;
                    self.expect(";")?;
                    Some(Box::new(s))
                };
                let cond = if self.is(";") { None } else { Some(self.expression()?) };
                self.expect(";")?;
                let step = if self.is(")") { None } else { Some(self.expression()?) };
                self.expect(")")?;
                let body = self.statement()?;
                Ok(Stmt::For(init, cond, step, Box::new(body)))
            }
            "while" => {
                self.at += 1;
                let cond = self.condition()?;
                let body = self.statement()?;
                Ok(Stmt::While(cond, Box::new(body)))
            }
            "do" => {
                self.at += 1;
                let body = self.statement()?;
                if !self.eat_word("while") {
                    return self.error("expected 'while'");
                }
                let cond = self.condition()?;
                self.expect(";")?;
                Ok(Stmt::DoWhile(Box::new(body), cond))
            }
            "switch" => {
                self.at += 1;
                let value = self.condition()?;
                self.expect("{")?;
                let mut cases: Vec<(Vec<Option<Expr>>, Vec<Stmt>)> = Vec::new();
                while !self.eat("}") {
                    if self.eat_word("case") {
                        let label = self.ternary()?;
                        self.expect(":")?;
                        match cases.last_mut() {
                            Some((labels, body)) if body.is_empty() => labels.push(Some(label)),
                            _ => cases.push((vec![Some(label)], Vec::new())),
                        }
                    } else if self.eat_word("default") {
                        self.expect(":")?;
                        match cases.last_mut() {
                            Some((labels, body)) if body.is_empty() => labels.push(None),
                            _ => cases.push((vec![None], Vec::new())),
                        }
                    } else {
                        let s = self.statement()?;
                        match cases.last_mut() {
                            Some((_, body)) => body.push(s),
                            None => return self.error("a statement before the first case"),
                        }
                    }
                }
                Ok(Stmt::Switch(value, cases))
            }
            "break" => {
                self.at += 1;
                self.expect(";")?;
                Ok(Stmt::Break)
            }
            "continue" => {
                self.at += 1;
                self.expect(";")?;
                Ok(Stmt::Continue)
            }
            "discard" => {
                self.at += 1;
                self.expect(";")?;
                Ok(Stmt::Discard)
            }
            "return" => {
                self.at += 1;
                let value = if self.is(";") { None } else { Some(self.expression()?) };
                self.expect(";")?;
                Ok(Stmt::Return(value))
            }
            _ => {
                let s = self.simple_statement()?;
                self.expect(";")?;
                Ok(s)
            }
        }
    }

    fn condition(&mut self) -> R<Expr> {
        self.expect("(")?;
        let e = self.expression()?;
        self.expect(")")?;
        Ok(e)
    }

    /// A declaration or an expression (no ';').
    fn simple_statement(&mut self) -> R<Stmt> {
        if self.starts_declaration() {
            let modifiers = self.modifiers();
            if self.eat_word("struct") {
                return self.error("local structs are not supported");
            }
            let ty = self.type_name()?;
            return Ok(Stmt::Decl(self.declarators(&modifiers, &ty)?));
        }
        Ok(Stmt::Expr(self.expression()?))
    }

    pub fn expression(&mut self) -> R<Expr> {
        let mut e = self.assignment()?;
        while self.eat(",") {
            let next = self.assignment()?;
            e = Expr::Comma(Box::new(e), Box::new(next));
        }
        Ok(e)
    }

    fn assignment(&mut self) -> R<Expr> {
        if self.is("{") {
            self.at += 1;
            let mut items = Vec::new();
            while !self.eat("}") {
                items.push(self.assignment()?);
                if !self.eat(",") {
                    self.expect("}")?;
                    break;
                }
            }
            return Ok(Expr::List(items));
        }
        let left = self.ternary()?;
        for op in ["=", "+=", "-=", "*=", "/=", "%=", "<<=", ">>=", "&=", "|=", "^="] {
            if self.is(op) {
                self.at += 1;
                let right = self.assignment()?;
                let op: &'static str = match op {
                    "=" => "=",
                    "+=" => "+",
                    "-=" => "-",
                    "*=" => "*",
                    "/=" => "/",
                    "%=" => "%",
                    "<<=" => "<<",
                    ">>=" => ">>",
                    "&=" => "&",
                    "|=" => "|",
                    _ => "^",
                };
                return Ok(Expr::Assign(op, Box::new(left), Box::new(right)));
            }
        }
        Ok(left)
    }

    fn ternary(&mut self) -> R<Expr> {
        let cond = self.binary(0)?;
        if self.eat("?") {
            let a = self.assignment()?;
            self.expect(":")?;
            let b = self.assignment()?;
            return Ok(Expr::Ternary(Box::new(cond), Box::new(a), Box::new(b)));
        }
        Ok(cond)
    }

    fn binary(&mut self, min: u8) -> R<Expr> {
        let mut left = self.unary()?;
        loop {
            let Some(Tok::Punct(op)) = self.peek().cloned() else { break };
            let precedence = match op {
                "||" => 1,
                "&&" => 2,
                "|" => 3,
                "^" => 4,
                "&" => 5,
                "==" | "!=" => 6,
                "<" | ">" | "<=" | ">=" => 7,
                "<<" | ">>" => 8,
                "+" | "-" => 9,
                "*" | "/" | "%" => 10,
                _ => break,
            };
            if precedence < min {
                break;
            }
            self.at += 1;
            let right = self.binary(precedence + 1)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> R<Expr> {
        for op in ["-", "+", "!", "~", "++", "--"] {
            if self.is(op) {
                self.at += 1;
                let e = self.unary()?;
                let op: &'static str = match op {
                    "-" => "-",
                    "+" => "+",
                    "!" => "!",
                    "~" => "~",
                    "++" => "++",
                    _ => "--",
                };
                return Ok(Expr::Unary(op, Box::new(e)));
            }
        }
        // A cast: `(float3)x`, `(MyStruct)0`.
        if self.is("(") {
            if let Some(Tok::Ident(w)) = self.peek_at(1) {
                let w = w.clone();
                if self.is_type_name(&w) && self.cast_ahead() {
                    self.at += 1;
                    let ty = self.type_name()?;
                    let arrays = self.array_sizes()?;
                    if !arrays.is_empty() {
                        return self.error("casts to arrays are not supported");
                    }
                    self.expect(")")?;
                    let e = self.unary()?;
                    return Ok(Expr::Cast(ty, Box::new(e)));
                }
            }
        }
        self.postfix()
    }

    /// After '(' and a type name: whether a cast's ')' follows the type.
    fn cast_ahead(&self) -> bool {
        let mut i = 2;
        let mut depth = 0;
        loop {
            match self.peek_at(i) {
                Some(Tok::Punct("<")) => depth += 1,
                Some(Tok::Punct(">")) => depth -= 1,
                Some(Tok::Punct(")")) if depth == 0 => return true,
                Some(Tok::Punct("[" | "]" | ",")) if depth > 0 => {}
                Some(Tok::Punct("[")) | Some(Tok::Punct("]")) => {}
                Some(Tok::Int(..)) if depth > 0 => {}
                Some(Tok::Int(..)) => {}
                Some(Tok::Ident(_)) if depth > 0 => {}
                _ => return false,
            }
            i += 1;
        }
    }

    fn postfix(&mut self) -> R<Expr> {
        let mut e = self.primary()?;
        loop {
            if self.eat("[") {
                let index = self.expression()?;
                self.expect("]")?;
                e = Expr::Index(Box::new(e), Box::new(index));
            } else if self.eat(".") {
                let name = self.ident()?;
                if self.eat("(") {
                    let args = self.arguments()?;
                    e = Expr::Method(Box::new(e), name, args);
                } else {
                    e = Expr::Field(Box::new(e), name);
                }
            } else if self.eat("++") {
                e = Expr::Post("++", Box::new(e));
            } else if self.eat("--") {
                e = Expr::Post("--", Box::new(e));
            } else {
                break;
            }
        }
        Ok(e)
    }

    fn arguments(&mut self) -> R<Vec<Expr>> {
        let mut args = Vec::new();
        if self.eat(")") {
            return Ok(args);
        }
        loop {
            args.push(self.assignment()?);
            if self.eat(")") {
                break;
            }
            self.expect(",")?;
        }
        Ok(args)
    }

    fn primary(&mut self) -> R<Expr> {
        match self.peek().cloned() {
            Some(Tok::Int(v, u)) => {
                self.at += 1;
                Ok(Expr::Int(v, u))
            }
            Some(Tok::Float(v)) => {
                self.at += 1;
                Ok(Expr::Float(v))
            }
            Some(Tok::Punct("(")) => {
                self.at += 1;
                let e = self.expression()?;
                self.expect(")")?;
                Ok(e)
            }
            Some(Tok::Ident(w)) => {
                if w == "true" || w == "false" {
                    self.at += 1;
                    return Ok(Expr::Bool(w == "true"));
                }
                // `vector<float, 4>(...)`, `matrix<...>(...)`.
                if self.is_type_name(&w) && self.peek_at(1) == Some(&Tok::Punct("<")) {
                    let ty = self.type_name()?;
                    self.expect("(")?;
                    let args = self.arguments()?;
                    return Ok(Expr::Construct(ty, args));
                }
                self.at += 1;
                if self.eat("(") {
                    let args = self.arguments()?;
                    return Ok(Expr::Call(w, args));
                }
                Ok(Expr::Name(w))
            }
            _ => self.error("expected an expression"),
        }
    }
}

pub fn parse(tokens: &[Token]) -> R<Vec<External>> {
    Parser::new(tokens).translation_unit()
}

/// `parse`, with the source's `#pragma pack_matrix` lines (line, by rows).
pub fn parse_packed(tokens: &[Token], packing: &[(u32, bool)]) -> R<Vec<External>> {
    let mut p = Parser::new(tokens);
    p.packing = packing.to_vec();
    p.translation_unit()
}
