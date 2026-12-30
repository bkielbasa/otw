//! GLSL's syntax: declarations, functions, statements and expressions
//! into a tree (types are checked when it is translated, `codegen`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::lex::{Tok, Token};

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Int(i64, bool),
    Float(f32),
    Bool(bool),
    Ident(String),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    /// `-`, `+`, `!`, `~`, `++` / `--` before (pre) or after (post).
    Unary(&'static str, Box<Expr>),
    PostInc(Box<Expr>, bool),
    PreInc(Box<Expr>, bool),
    /// `=` or a compound operator (`+=`: "+").
    Assign(Option<&'static str>, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
    /// A function call or a constructor (`vec4(...)`, `float[3](...)`).
    Call(TypeName, Vec<Expr>),
    Field(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    /// `a.length()`
    Length(Box<Expr>),
    Comma(Box<Expr>, Box<Expr>),
}

/// A type as written: its name and array sizes (`None`: unsized), or
/// a struct defined in place.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeName {
    pub name: String,
    pub arrays: Vec<Option<Expr>>,
    pub fields: Option<Vec<Field>>,
}

impl TypeName {
    pub fn named(name: &str) -> Self {
        TypeName { name: name.into(), arrays: Vec::new(), fields: None }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub ty: TypeName,
    pub name: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Storage {
    #[default]
    None,
    Const,
    Uniform,
    In,
    Out,
    InOut,
    Attribute,
    Varying,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Qualifiers {
    pub storage: Storage,
    pub flat: bool,
    pub location: Option<i64>,
    /// `layout(index = 1)`: the second colour of dual-source blending.
    pub index: Option<i64>,
    pub binding: Option<i64>,
    pub centroid: bool,
    /// Every name of `layout(...)` with its value (`lines`,
    /// `max_vertices = 4`): a geometry shader's primitives.
    pub layout: Vec<(String, Option<i64>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VarDecl {
    pub qualifiers: Qualifiers,
    pub ty: TypeName,
    pub name: String,
    pub init: Option<Expr>,
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stmt {
    Decl(Vec<VarDecl>),
    Expr(Expr),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    For(Option<Box<Stmt>>, Option<Expr>, Option<Expr>, Box<Stmt>),
    While(Expr, Box<Stmt>),
    DoWhile(Box<Stmt>, Expr),
    Switch(Expr, Vec<Stmt>),
    Case(Expr),
    Default,
    Block(Vec<Stmt>),
    Return(Option<Expr>),
    Break,
    Continue,
    Discard,
    Empty,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub ty: TypeName,
    pub name: String,
    /// In, Out or InOut (None is In).
    pub storage: Storage,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Function {
    pub ret: TypeName,
    pub name: String,
    pub params: Vec<Param>,
    pub body: Option<Vec<Stmt>>,
    pub line: u32,
}

/// A uniform (or in/out) block: `uniform Name { members } instance;`.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub qualifiers: Qualifiers,
    pub name: String,
    pub members: Vec<Field>,
    pub instance: Option<String>,
    pub arrays: Vec<Option<Expr>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum External {
    Vars(Vec<VarDecl>),
    Function(Function),
    Struct(String, Vec<Field>),
    Block(Block),
    /// `layout(lines) in;`: a layout for a whole interface.
    Layout(Qualifiers),
}

/// The basic type names.
pub fn is_basic_type(name: &str) -> bool {
    matches!(
        name,
        "void" | "float" | "int" | "uint" | "bool" | "double"
            | "vec2" | "vec3" | "vec4" | "ivec2" | "ivec3" | "ivec4" | "uvec2" | "uvec3" | "uvec4" | "bvec2" | "bvec3" | "bvec4"
            | "dvec2" | "dvec3" | "dvec4"
            | "mat2" | "mat3" | "mat4" | "mat2x2" | "mat2x3" | "mat2x4" | "mat3x2" | "mat3x3" | "mat3x4" | "mat4x2"
            | "mat4x3" | "mat4x4"
            | "sampler1D" | "sampler2D" | "sampler3D" | "samplerCube" | "sampler2DRect" | "sampler1DShadow"
            | "sampler2DShadow" | "samplerCubeShadow" | "sampler2DArray" | "sampler2DArrayShadow" | "sampler2DMS"
            | "samplerBuffer" | "isamplerBuffer" | "usamplerBuffer" | "isampler2D" | "usampler2D" | "isampler3D" | "usampler3D" | "isamplerCube"
            | "usamplerCube" | "sampler2DRectShadow" | "sampler2DMSArray" | "isampler2DMS" | "usampler2DMS"
            | "isampler2DMSArray" | "usampler2DMSArray"
    )
}

pub struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    /// Struct names declared so far (they are type names).
    structs: Vec<String>,
}

type R<T> = Result<T, String>;

impl<'a> Parser<'a> {
    pub fn new(tokens: &'a [Token]) -> Self {
        Parser { tokens, at: 0, structs: Vec::new() }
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
        let found = match self.peek() {
            Some(Tok::Ident(s)) => s.clone(),
            Some(Tok::Punct(p)) => (*p).to_string(),
            Some(Tok::Int(v, _)) => v.to_string(),
            Some(Tok::Float(v)) => v.to_string(),
            None => "the end".into(),
        };
        Err(format!("{}: syntax error: {what}, found '{found}'", self.line()))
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
        is_basic_type(name) || self.structs.iter().any(|s| s == name)
    }

    fn is_qualifier(word: &str) -> bool {
        matches!(
            word,
            "const" | "uniform" | "in" | "out" | "inout" | "attribute" | "varying" | "flat" | "smooth" | "noperspective"
                | "centroid" | "invariant" | "highp" | "mediump" | "lowp" | "layout" | "precise" | "sample" | "patch"
                | "buffer" | "shared" | "coherent" | "volatile" | "restrict" | "readonly" | "writeonly"
        )
    }

    /// Whether a declaration starts here.
    fn starts_declaration(&self) -> bool {
        match self.peek() {
            Some(Tok::Ident(w)) if Self::is_qualifier(w) || w == "struct" => true,
            Some(Tok::Ident(w)) if self.is_type_name(w) => {
                // `vec4(...)` is an expression; `vec4 x`, `float[2] a` and
                // `S s` declarations.
                let mut offset = 1;
                while matches!(self.peek_at(offset), Some(Tok::Punct("["))) {
                    while !matches!(self.peek_at(offset), Some(Tok::Punct("]")) | None) {
                        offset += 1;
                    }
                    offset += 1;
                }
                matches!(self.peek_at(offset), Some(Tok::Ident(_)))
            }
            _ => false,
        }
    }

    fn qualifiers(&mut self) -> R<Qualifiers> {
        let mut q = Qualifiers::default();
        while let Some(Tok::Ident(word)) = self.peek().cloned() {
            if !Self::is_qualifier(&word) {
                break;
            }
            self.at += 1;
            match word.as_str() {
                "const" => q.storage = Storage::Const,
                "uniform" => q.storage = Storage::Uniform,
                "in" => q.storage = if q.storage == Storage::Out { Storage::InOut } else { Storage::In },
                "out" => q.storage = if q.storage == Storage::In { Storage::InOut } else { Storage::Out },
                "inout" => q.storage = Storage::InOut,
                "attribute" => q.storage = Storage::Attribute,
                "varying" => q.storage = Storage::Varying,
                "flat" => q.flat = true,
                "centroid" => q.centroid = true,
                "layout" => {
                    self.expect("(")?;
                    loop {
                        let name = self.ident()?;
                        let value = if self.eat("=") {
                            match self.peek() {
                                Some(Tok::Int(v, _)) => {
                                    let v = *v;
                                    self.at += 1;
                                    Some(v)
                                }
                                _ => {
                                    self.at += 1;
                                    None
                                }
                            }
                        } else {
                            None
                        };
                        match name.as_str() {
                            "location" => q.location = value,
                            "index" => q.index = value,
                            "binding" => q.binding = value,
                            _ => {}
                        }
                        q.layout.push((name, value));
                        if !self.eat(",") {
                            break;
                        }
                    }
                    self.expect(")")?;
                }
                _ => {}
            }
        }
        Ok(q)
    }

    fn array_sizes(&mut self) -> R<Vec<Option<Expr>>> {
        let mut sizes = Vec::new();
        while self.eat("[") {
            if self.eat("]") {
                sizes.push(None);
            } else {
                let e = self.expression()?;
                self.expect("]")?;
                sizes.push(Some(e));
            }
        }
        Ok(sizes)
    }

    fn fields(&mut self) -> R<Vec<Field>> {
        self.expect("{")?;
        let mut fields = Vec::new();
        while !self.eat("}") {
            let _ = self.qualifiers()?;
            let ty = self.type_name()?;
            loop {
                let name = self.ident()?;
                let mut ty = ty.clone();
                let arrays = self.array_sizes()?;
                ty.arrays.extend(arrays);
                fields.push(Field { ty, name });
                if !self.eat(",") {
                    break;
                }
            }
            self.expect(";")?;
        }
        Ok(fields)
    }

    /// A type: a name (with array sizes) or a struct definition.
    fn type_name(&mut self) -> R<TypeName> {
        if self.eat_word("struct") {
            let name = match self.peek() {
                Some(Tok::Ident(_)) => self.ident()?,
                _ => format!("__anonymous{}", self.at),
            };
            let fields = self.fields()?;
            self.structs.push(name.clone());
            return Ok(TypeName { name, arrays: Vec::new(), fields: Some(fields) });
        }
        let name = self.ident()?;
        if !self.is_type_name(&name) {
            self.at -= 1;
            return self.error("expected a type");
        }
        let arrays = self.array_sizes()?;
        Ok(TypeName { name, arrays, fields: None })
    }

    /// The declarators after a type: `a = 1, b[2]`.
    fn declarators(&mut self, qualifiers: &Qualifiers, ty: &TypeName) -> R<Vec<VarDecl>> {
        let mut decls = Vec::new();
        loop {
            let line = self.line();
            let name = self.ident()?;
            let mut ty = ty.clone();
            let arrays = self.array_sizes()?;
            // `float a[2]` and `float[2] a` both: the declarator's first.
            let mut all = arrays;
            all.append(&mut ty.arrays);
            ty.arrays = all;
            let init = if self.eat("=") { Some(self.assignment()?) } else { None };
            decls.push(VarDecl { qualifiers: qualifiers.clone(), ty: ty.clone(), name, init, line });
            // Only the first declarator defines the struct.
            if !self.eat(",") {
                break;
            }
        }
        Ok(decls)
    }

    pub fn translation_unit(&mut self) -> R<Vec<External>> {
        let mut out = Vec::new();
        while self.peek().is_some() {
            if self.eat(";") {
                continue;
            }
            if self.eat_word("precision") {
                while !self.eat(";") {
                    if self.peek().is_none() {
                        return self.error("expected ';'");
                    }
                    self.at += 1;
                }
                continue;
            }
            let line = self.line();
            let qualifiers = self.qualifiers()?;
            // `invariant gl_Position;` and the like.
            if matches!(self.peek(), Some(Tok::Ident(n)) if !self.is_type_name(n) && n != "struct")
                && matches!(self.peek_at(1), Some(Tok::Punct(";" | ",")))
            {
                while !self.eat(";") {
                    self.at += 1;
                }
                continue;
            }
            // `layout(triangle_strip, max_vertices = 4) out;`
            if !qualifiers.layout.is_empty() && self.eat(";") {
                out.push(External::Layout(qualifiers));
                continue;
            }
            // A block: `uniform Name { ... } instance;`
            if qualifiers.storage != Storage::None
                && matches!(self.peek(), Some(Tok::Ident(n)) if !self.is_type_name(n) && n != "struct")
                && matches!(self.peek_at(1), Some(Tok::Punct("{")))
            {
                let name = self.ident()?;
                let members = self.fields()?;
                let instance = match self.peek() {
                    Some(Tok::Ident(_)) => Some(self.ident()?),
                    _ => None,
                };
                let arrays = self.array_sizes()?;
                self.expect(";")?;
                out.push(External::Block(Block { qualifiers, name, members, instance, arrays }));
                continue;
            }
            let ty = self.type_name()?;
            if let Some(fields) = &ty.fields {
                if self.eat(";") {
                    out.push(External::Struct(ty.name.clone(), fields.clone()));
                    continue;
                }
            }
            if matches!(self.peek(), Some(Tok::Ident(_))) && matches!(self.peek_at(1), Some(Tok::Punct("("))) {
                let name = self.ident()?;
                self.expect("(")?;
                let params = self.params()?;
                let body = if self.eat(";") { None } else { Some(self.block()?) };
                out.push(External::Function(Function { ret: ty, name, params, body, line }));
                continue;
            }
            if let Some(fields) = &ty.fields {
                out.push(External::Struct(ty.name.clone(), fields.clone()));
            }
            let decls = self.declarators(&qualifiers, &ty)?;
            self.expect(";")?;
            out.push(External::Vars(decls));
        }
        Ok(out)
    }

    fn params(&mut self) -> R<Vec<Param>> {
        let mut params = Vec::new();
        if self.eat(")") {
            return Ok(params);
        }
        // `(void)`
        if self.is_word("void") && matches!(self.peek_at(1), Some(Tok::Punct(")"))) {
            self.at += 2;
            return Ok(params);
        }
        loop {
            let q = self.qualifiers()?;
            let mut ty = self.type_name()?;
            let name = match self.peek() {
                Some(Tok::Ident(_)) => self.ident()?,
                _ => String::new(),
            };
            let mut arrays = self.array_sizes()?;
            arrays.append(&mut ty.arrays);
            ty.arrays = arrays;
            let storage = match q.storage {
                Storage::Out => Storage::Out,
                Storage::InOut => Storage::InOut,
                _ => Storage::In,
            };
            params.push(Param { ty, name, storage });
            if !self.eat(",") {
                break;
            }
        }
        self.expect(")")?;
        Ok(params)
    }

    fn block(&mut self) -> R<Vec<Stmt>> {
        self.expect("{")?;
        let mut stmts = Vec::new();
        while !self.eat("}") {
            if self.peek().is_none() {
                return self.error("expected '}'");
            }
            stmts.push(self.statement()?);
        }
        Ok(stmts)
    }

    fn statement(&mut self) -> R<Stmt> {
        if self.is("{") {
            return Ok(Stmt::Block(self.block()?));
        }
        if self.eat(";") {
            return Ok(Stmt::Empty);
        }
        if let Some(Tok::Ident(word)) = self.peek().cloned() {
            match word.as_str() {
                "if" => {
                    self.at += 1;
                    self.expect("(")?;
                    let c = self.expression()?;
                    self.expect(")")?;
                    let then = Box::new(self.statement()?);
                    let otherwise = if self.eat_word("else") { Some(Box::new(self.statement()?)) } else { None };
                    return Ok(Stmt::If(c, then, otherwise));
                }
                "for" => {
                    self.at += 1;
                    self.expect("(")?;
                    let init = if self.eat(";") { None } else { Some(Box::new(self.simple_statement()?)) };
                    let cond = if self.is(";") { None } else { Some(self.condition()?) };
                    self.expect(";")?;
                    let step = if self.is(")") { None } else { Some(self.expression()?) };
                    self.expect(")")?;
                    let body = Box::new(self.statement()?);
                    return Ok(Stmt::For(init, cond, step, body));
                }
                "while" => {
                    self.at += 1;
                    self.expect("(")?;
                    let c = self.condition()?;
                    self.expect(")")?;
                    return Ok(Stmt::While(c, Box::new(self.statement()?)));
                }
                "do" => {
                    self.at += 1;
                    let body = Box::new(self.statement()?);
                    if !self.eat_word("while") {
                        return self.error("expected 'while'");
                    }
                    self.expect("(")?;
                    let c = self.expression()?;
                    self.expect(")")?;
                    self.expect(";")?;
                    return Ok(Stmt::DoWhile(body, c));
                }
                "switch" => {
                    self.at += 1;
                    self.expect("(")?;
                    let c = self.expression()?;
                    self.expect(")")?;
                    return Ok(Stmt::Switch(c, self.block()?));
                }
                "case" => {
                    self.at += 1;
                    let e = self.expression()?;
                    self.expect(":")?;
                    return Ok(Stmt::Case(e));
                }
                "default" => {
                    self.at += 1;
                    self.expect(":")?;
                    return Ok(Stmt::Default);
                }
                "return" => {
                    self.at += 1;
                    let e = if self.is(";") { None } else { Some(self.expression()?) };
                    self.expect(";")?;
                    return Ok(Stmt::Return(e));
                }
                "break" | "continue" | "discard" => {
                    self.at += 1;
                    self.expect(";")?;
                    return Ok(match word.as_str() {
                        "break" => Stmt::Break,
                        "continue" => Stmt::Continue,
                        _ => Stmt::Discard,
                    });
                }
                _ => {}
            }
        }
        self.simple_statement()
    }

    /// A for/while condition: an expression or `bool b = ...`.
    fn condition(&mut self) -> R<Expr> {
        if self.starts_declaration() {
            return self.error("declarations in conditions are not supported");
        }
        self.expression()
    }

    /// A declaration or an expression, with its ';'.
    fn simple_statement(&mut self) -> R<Stmt> {
        if self.starts_declaration() {
            let q = self.qualifiers()?;
            let ty = self.type_name()?;
            if ty.fields.is_some() && self.eat(";") {
                return Ok(Stmt::Empty);
            }
            let decls = self.declarators(&q, &ty)?;
            self.expect(";")?;
            return Ok(Stmt::Decl(decls));
        }
        let e = self.expression()?;
        self.expect(";")?;
        Ok(Stmt::Expr(e))
    }

    pub fn expression(&mut self) -> R<Expr> {
        let mut e = self.assignment()?;
        while self.eat(",") {
            let right = self.assignment()?;
            e = Expr::Comma(Box::new(e), Box::new(right));
        }
        Ok(e)
    }

    fn assignment(&mut self) -> R<Expr> {
        let left = self.ternary()?;
        let op = match self.peek() {
            Some(Tok::Punct(p)) => *p,
            _ => return Ok(left),
        };
        let compound = match op {
            "=" => None,
            "+=" => Some("+"),
            "-=" => Some("-"),
            "*=" => Some("*"),
            "/=" => Some("/"),
            "%=" => Some("%"),
            "&=" => Some("&"),
            "|=" => Some("|"),
            "^=" => Some("^"),
            "<<=" => Some("<<"),
            ">>=" => Some(">>"),
            _ => return Ok(left),
        };
        self.at += 1;
        let right = self.assignment()?;
        Ok(Expr::Assign(compound, Box::new(left), Box::new(right)))
    }

    fn ternary(&mut self) -> R<Expr> {
        let c = self.binary(0)?;
        if self.eat("?") {
            let a = self.expression()?;
            self.expect(":")?;
            let b = self.assignment()?;
            return Ok(Expr::Ternary(Box::new(c), Box::new(a), Box::new(b)));
        }
        Ok(c)
    }

    fn binary(&mut self, min: u8) -> R<Expr> {
        let mut left = self.unary()?;
        loop {
            let Some(Tok::Punct(op)) = self.peek() else { break };
            let op = *op;
            let precedence = match op {
                "||" => 1,
                "^^" => 2,
                "&&" => 3,
                "|" => 4,
                "^" => 5,
                "&" => 6,
                "==" | "!=" => 7,
                "<" | ">" | "<=" | ">=" => 8,
                "<<" | ">>" => 9,
                "+" | "-" => 10,
                "*" | "/" | "%" => 11,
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
        if let Some(Tok::Punct(p)) = self.peek() {
            let p = *p;
            match p {
                "-" | "+" | "!" | "~" => {
                    self.at += 1;
                    let e = self.unary()?;
                    return Ok(Expr::Unary(p, Box::new(e)));
                }
                "++" | "--" => {
                    self.at += 1;
                    let e = self.unary()?;
                    return Ok(Expr::PreInc(Box::new(e), p == "++"));
                }
                _ => {}
            }
        }
        self.postfix()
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
                if name == "length" && self.is("(") {
                    self.expect("(")?;
                    self.expect(")")?;
                    e = Expr::Length(Box::new(e));
                } else {
                    e = Expr::Field(Box::new(e), name);
                }
            } else if self.eat("++") {
                e = Expr::PostInc(Box::new(e), true);
            } else if self.eat("--") {
                e = Expr::PostInc(Box::new(e), false);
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
        if self.is_word("void") && matches!(self.peek_at(1), Some(Tok::Punct(")"))) {
            self.at += 2;
            return Ok(args);
        }
        loop {
            args.push(self.assignment()?);
            if !self.eat(",") {
                break;
            }
        }
        self.expect(")")?;
        Ok(args)
    }

    fn primary(&mut self) -> R<Expr> {
        let Some(tok) = self.peek().cloned() else { return self.error("expected an expression") };
        self.at += 1;
        match tok {
            Tok::Int(v, unsigned) => Ok(Expr::Int(v, unsigned)),
            Tok::Float(v) => Ok(Expr::Float(v)),
            Tok::Punct("(") => {
                let e = self.expression()?;
                self.expect(")")?;
                Ok(e)
            }
            Tok::Ident(name) => match name.as_str() {
                "true" => Ok(Expr::Bool(true)),
                "false" => Ok(Expr::Bool(false)),
                _ => {
                    if self.is_type_name(&name) && self.is("[") {
                        // An array constructor: `float[3](...)`, `vec2[](...)`.
                        let arrays = self.array_sizes()?;
                        self.expect("(")?;
                        let args = self.arguments()?;
                        return Ok(Expr::Call(TypeName { name, arrays, fields: None }, args));
                    }
                    if self.eat("(") {
                        let args = self.arguments()?;
                        return Ok(Expr::Call(TypeName::named(&name), args));
                    }
                    Ok(Expr::Ident(name))
                }
            },
            _ => {
                self.at -= 1;
                self.error("expected an expression")
            }
        }
    }
}

/// Parse a preprocessed shader.
pub fn parse(tokens: &[Token]) -> R<Vec<External>> {
    Parser::new(tokens).translation_unit()
}
