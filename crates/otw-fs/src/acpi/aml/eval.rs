//! Running AML: the byte code is executed as it is read (no tree is
//! built), as ACPI's grammar allows once the namespace says how many
//! arguments each method takes.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;

use super::object::{BufferField, FieldKind, FieldUnit, Method, Object, Reference, Region, Space};
use super::{error, join, parent, Aml, AmlError, Host, RawName};

type R<T> = Result<T, AmlError>;

/// How deep methods may call each other.
const MAX_DEPTH: usize = 64;
/// How many times a While loop may go round (firmware waiting for
/// hardware that never answers must not hang the machine).
const MAX_LOOPS: u32 = 100_000;

pub(crate) struct Cursor {
    pub code: Rc<[u8]>,
    pub pos: usize,
    pub end: usize,
}

impl Cursor {
    fn peek(&self) -> R<u8> {
        if self.pos >= self.end {
            return error(format!("the code ends early (at {:#x})", self.pos));
        }
        Ok(self.code[self.pos])
    }

    fn peek_at(&self, ahead: usize) -> Option<u8> {
        (self.pos + ahead < self.end).then(|| self.code[self.pos + ahead])
    }

    fn byte(&mut self) -> R<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Ok(b)
    }

    fn bytes(&mut self, n: usize) -> R<&[u8]> {
        if self.pos + n > self.end {
            return error(format!("the code ends early (at {:#x})", self.pos));
        }
        let at = self.pos;
        self.pos += n;
        Ok(&self.code[at..at + n])
    }

    fn uint(&mut self, n: usize) -> R<u64> {
        let bytes = self.bytes(n)?;
        let mut v = 0u64;
        for (i, b) in bytes.iter().enumerate() {
            v |= (*b as u64) << (8 * i);
        }
        Ok(v)
    }

    /// A PkgLength: the end of what it covers (from where it starts).
    fn package_end(&mut self) -> R<usize> {
        let start = self.pos;
        let lead = self.byte()?;
        let follow = (lead >> 6) as usize;
        let length = if follow == 0 {
            (lead & 0x3F) as usize
        } else {
            let mut length = (lead & 0x0F) as usize;
            for i in 0..follow {
                length |= (self.byte()? as usize) << (4 + 8 * i);
            }
            length
        };
        let end = start + length;
        if end > self.end {
            return error(format!("a package at {start:#x} runs past its scope ({end:#x} > {:#x})", self.end));
        }
        Ok(end)
    }

    /// A PkgLength's value (the bit length of a field).
    fn package_length(&mut self) -> R<u64> {
        let start = self.pos;
        let end = self.package_end_unchecked()?;
        Ok((end - start) as u64)
    }

    fn package_end_unchecked(&mut self) -> R<usize> {
        let start = self.pos;
        let lead = self.byte()?;
        let follow = (lead >> 6) as usize;
        let length = if follow == 0 {
            (lead & 0x3F) as usize
        } else {
            let mut length = (lead & 0x0F) as usize;
            for i in 0..follow {
                length |= (self.byte()? as usize) << (4 + 8 * i);
            }
            length
        };
        Ok(start + length)
    }

    fn segment(&mut self) -> R<[u8; 4]> {
        let b = self.bytes(4)?;
        Ok([b[0], b[1], b[2], b[3]])
    }

    fn name(&mut self) -> R<RawName> {
        let mut name = RawName { root: false, up: 0, segments: Vec::new() };
        match self.peek()? {
            b'\\' => {
                self.pos += 1;
                name.root = true;
            }
            b'^' => {
                while self.peek()? == b'^' {
                    self.pos += 1;
                    name.up += 1;
                }
            }
            _ => {}
        }
        match self.peek()? {
            0x00 => self.pos += 1,
            0x2E => {
                self.pos += 1;
                name.segments.push(self.segment()?);
                name.segments.push(self.segment()?);
            }
            0x2F => {
                self.pos += 1;
                let count = self.byte()?;
                for _ in 0..count {
                    name.segments.push(self.segment()?);
                }
            }
            b if is_lead_char(b) => name.segments.push(self.segment()?),
            b => return error(format!("not a name at {:#x} ({b:#04x})", self.pos)),
        }
        Ok(name)
    }

    fn string(&mut self) -> R<String> {
        let start = self.pos;
        while self.peek()? != 0 {
            self.pos += 1;
        }
        let text = String::from_utf8_lossy(&self.code[start..self.pos]).into_owned();
        self.pos += 1;
        Ok(text)
    }
}

fn is_lead_char(b: u8) -> bool {
    b.is_ascii_uppercase() || b == b'_'
}

fn starts_name(b: u8) -> bool {
    is_lead_char(b) || matches!(b, b'\\' | b'^' | 0x2E | 0x2F)
}

fn segment_text(segment: &[u8; 4]) -> String {
    String::from_utf8_lossy(segment).into_owned()
}

/// A running method's (or the table's) state.
pub(crate) struct Frame {
    pub scope: String,
    pub args: Vec<Object>,
    pub locals: [Object; 8],
    /// In a method: the names it makes are gone when it returns.
    pub in_method: bool,
    pub created: Vec<String>,
}

impl Frame {
    pub fn new(scope: String, mut args: Vec<Object>, in_method: bool) -> Self {
        args.resize(7, Object::Uninitialized);
        Self { scope, args, locals: Default::default(), in_method, created: Vec::new() }
    }
}

pub(crate) enum Flow {
    Normal,
    Return(Object),
    Break,
    Continue,
}

/// Where a result goes.
#[derive(Clone, Debug)]
pub(crate) enum Target {
    None,
    Local(usize),
    Arg(usize),
    Named(String),
    Debug,
    Ref(Reference),
}

impl Aml {
    // ── Names ──

    /// A name made absolute from `scope` (no search: where a definition
    /// puts it).
    pub(crate) fn absolute(&self, scope: &str, name: &RawName) -> String {
        let mut path = if name.root { String::from("\\") } else { String::from(scope) };
        for _ in 0..name.up {
            path = parent(&path);
        }
        for segment in &name.segments {
            path = join(&path, &segment_text(segment));
        }
        path
    }

    /// Find a name from `scope`: a single segment is looked for in the
    /// scope and then each scope above it, as ACPI says.
    pub(crate) fn lookup(&self, scope: &str, name: &RawName) -> Option<String> {
        if name.segments.is_empty() {
            return None;
        }
        if name.is_simple() {
            let segment = segment_text(&name.segments[0]);
            let mut at = String::from(scope);
            loop {
                let path = join(&at, &segment);
                if self.names.contains_key(&path) {
                    return Some(path);
                }
                if at == "\\" {
                    return None;
                }
                at = parent(&at);
            }
        }
        let path = self.absolute(scope, name);
        self.names.contains_key(&path).then_some(path)
    }

    fn define(&mut self, frame: &mut Frame, path: String, object: Object) {
        if frame.in_method && !self.names.contains_key(&path) {
            frame.created.push(path.clone());
        }
        self.names.insert(path, object);
    }

    /// Open a scope-like object (a device, processor...): it is kept if it
    /// is there already (a table adding to another's).
    fn define_scope(&mut self, frame: &mut Frame, path: &str, object: Object) {
        match self.names.get(path) {
            Some(Object::Device | Object::Processor | Object::ThermalZone | Object::PowerResource) => {}
            _ => self.define(frame, String::from(path), object),
        }
    }

    // ── Running code ──

    /// Run terms to `end`, recovering from a term that fails by skipping
    /// the rest of the list (used while loading: one unsupported corner
    /// of a table does not lose the rest).
    pub(crate) fn exec_list_recovering(&mut self, host: &mut dyn Host, frame: &mut Frame, cursor: &mut Cursor, end: usize) {
        while cursor.pos < end {
            let at = cursor.pos;
            if let Err(e) = self.exec_term(host, frame, cursor) {
                self.warn(format!("{} (in {} at {at:#x})", e, frame.scope));
                cursor.pos = end;
                return;
            }
        }
    }

    fn exec_list(&mut self, host: &mut dyn Host, frame: &mut Frame, cursor: &mut Cursor, end: usize) -> R<Flow> {
        while cursor.pos < end {
            match self.exec_term(host, frame, cursor)? {
                Flow::Normal => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Normal)
    }

    /// The body of a scope-like definition, run in that scope.
    fn exec_scope(&mut self, host: &mut dyn Host, frame: &mut Frame, cursor: &mut Cursor, scope: String, end: usize) -> R<()> {
        let saved = core::mem::replace(&mut frame.scope, scope);
        let saved_end = cursor.end;
        cursor.end = end;
        if frame.in_method {
            let result = self.exec_list(host, frame, cursor, end);
            cursor.end = saved_end;
            frame.scope = saved;
            result?;
        } else {
            self.exec_list_recovering(host, frame, cursor, end);
            cursor.end = saved_end;
            frame.scope = saved;
        }
        cursor.pos = end;
        Ok(())
    }

    fn exec_term(&mut self, host: &mut dyn Host, frame: &mut Frame, c: &mut Cursor) -> R<Flow> {
        let op = c.peek()?;
        match op {
            // Scope
            0x10 => {
                c.pos += 1;
                let end = c.package_end()?;
                let name = c.name()?;
                let path = self.lookup(&frame.scope, &name).unwrap_or_else(|| self.absolute(&frame.scope, &name));
                if !self.names.contains_key(&path) {
                    self.define(frame, path.clone(), Object::Device);
                }
                self.exec_scope(host, frame, c, path, end)?;
            }
            // Name
            0x08 => {
                c.pos += 1;
                let name = c.name()?;
                let path = self.absolute(&frame.scope, &name);
                let value = self.data_object(host, frame, c)?;
                self.define(frame, path, value);
            }
            // Alias
            0x06 => {
                c.pos += 1;
                let source = c.name()?;
                let alias = c.name()?;
                let path = self.absolute(&frame.scope, &alias);
                let value = match self.lookup(&frame.scope, &source) {
                    Some(source) => self.names.get(&source).cloned().unwrap_or_default(),
                    None => Object::Uninitialized,
                };
                self.define(frame, path, value);
            }
            // Method
            0x14 => {
                c.pos += 1;
                let end = c.package_end()?;
                let name = c.name()?;
                let flags = c.byte()?;
                let path = self.absolute(&frame.scope, &name);
                let method = Method { code: c.code.clone(), start: c.pos, end, args: flags & 7, serialized: flags & 8 != 0 };
                self.define(frame, path, Object::Method(Rc::new(method)));
                c.pos = end;
            }
            // External: nothing to do (the name is defined elsewhere).
            0x15 => {
                c.pos += 1;
                c.name()?;
                c.bytes(2)?;
            }
            // If (and its Else)
            0xA0 => {
                c.pos += 1;
                let end = c.package_end()?;
                let predicate = self.eval_integer(host, frame, c)?;
                let flow = if predicate != 0 {
                    let flow = self.exec_list(host, frame, c, end)?;
                    c.pos = end;
                    if c.pos < c.end && c.peek()? == 0xA1 {
                        c.pos += 1;
                        let else_end = c.package_end()?;
                        c.pos = else_end;
                    }
                    flow
                } else {
                    c.pos = end;
                    if c.pos < c.end && c.peek()? == 0xA1 {
                        c.pos += 1;
                        let else_end = c.package_end()?;
                        let flow = self.exec_list(host, frame, c, else_end)?;
                        c.pos = else_end;
                        flow
                    } else {
                        Flow::Normal
                    }
                };
                return Ok(flow);
            }
            // An Else without its If (skipped).
            0xA1 => {
                c.pos += 1;
                let end = c.package_end()?;
                c.pos = end;
            }
            // While
            0xA2 => {
                c.pos += 1;
                let end = c.package_end()?;
                let predicate_at = c.pos;
                let mut rounds = 0u32;
                loop {
                    c.pos = predicate_at;
                    if self.eval_integer(host, frame, c)? == 0 {
                        break;
                    }
                    rounds += 1;
                    if rounds > MAX_LOOPS {
                        return error(format!("a While loop in {} went round {MAX_LOOPS} times", frame.scope));
                    }
                    match self.exec_list(host, frame, c, end)? {
                        Flow::Break => break,
                        Flow::Return(v) => {
                            c.pos = end;
                            return Ok(Flow::Return(v));
                        }
                        Flow::Normal | Flow::Continue => {}
                    }
                }
                c.pos = end;
            }
            0xA4 => {
                c.pos += 1;
                let value = if c.pos < c.end { self.eval(host, frame, c)? } else { Object::Integer(0) };
                let value = self.resolve(host, value)?;
                return Ok(Flow::Return(value));
            }
            0xA5 => {
                c.pos += 1;
                return Ok(Flow::Break);
            }
            0x9F => {
                c.pos += 1;
                return Ok(Flow::Continue);
            }
            // Noop, BreakPoint
            0xA3 | 0xCC => c.pos += 1,
            0x5B => {
                let ext = c.peek_at(1).unwrap_or(0);
                match ext {
                    // Mutex, Event
                    0x01 | 0x02 => {
                        c.pos += 2;
                        let name = c.name()?;
                        if ext == 0x01 {
                            c.byte()?;
                        }
                        let path = self.absolute(&frame.scope, &name);
                        self.define(frame, path, if ext == 1 { Object::Mutex } else { Object::Event });
                    }
                    // OperationRegion
                    0x80 => {
                        c.pos += 2;
                        let name = c.name()?;
                        let space = Space::from_byte(c.byte()?);
                        let offset = self.eval_integer(host, frame, c)?;
                        let length = self.eval_integer(host, frame, c)?;
                        let path = self.absolute(&frame.scope, &name);
                        let region = Region { space, offset, length, scope: frame.scope.clone(), pci: RefCell::new(None) };
                        self.define(frame, path, Object::OpRegion(Rc::new(region)));
                    }
                    // DataRegion: a table's bytes (not kept).
                    0x88 => {
                        c.pos += 2;
                        let name = c.name()?;
                        for _ in 0..3 {
                            self.eval(host, frame, c)?;
                        }
                        let path = self.absolute(&frame.scope, &name);
                        let region = Region { space: Space::Other(0xFF), offset: 0, length: 0, scope: frame.scope.clone(), pci: RefCell::new(None) };
                        self.define(frame, path, Object::OpRegion(Rc::new(region)));
                    }
                    // Field, IndexField, BankField
                    0x81 | 0x86 | 0x87 => {
                        c.pos += 2;
                        let end = c.package_end()?;
                        let first = c.name()?;
                        let kind = match ext {
                            0x81 => FieldKind::Region(self.lookup(&frame.scope, &first).unwrap_or_else(|| self.absolute(&frame.scope, &first))),
                            0x86 => {
                                let data = c.name()?;
                                FieldKind::Index {
                                    index: self.lookup(&frame.scope, &first).unwrap_or_else(|| self.absolute(&frame.scope, &first)),
                                    data: self.lookup(&frame.scope, &data).unwrap_or_else(|| self.absolute(&frame.scope, &data)),
                                }
                            }
                            _ => {
                                let bank = c.name()?;
                                let value = self.eval_integer(host, frame, c)?;
                                FieldKind::Bank {
                                    region: self.lookup(&frame.scope, &first).unwrap_or_else(|| self.absolute(&frame.scope, &first)),
                                    bank: self.lookup(&frame.scope, &bank).unwrap_or_else(|| self.absolute(&frame.scope, &bank)),
                                    value,
                                }
                            }
                        };
                        let flags = c.byte()?;
                        self.field_list(frame, c, end, kind, flags)?;
                        c.pos = end;
                    }
                    // Device, ThermalZone
                    0x82 | 0x85 => {
                        c.pos += 2;
                        let end = c.package_end()?;
                        let name = c.name()?;
                        let path = self.absolute(&frame.scope, &name);
                        self.define_scope(frame, &path, if ext == 0x82 { Object::Device } else { Object::ThermalZone });
                        self.exec_scope(host, frame, c, path, end)?;
                    }
                    // Processor
                    0x83 => {
                        c.pos += 2;
                        let end = c.package_end()?;
                        let name = c.name()?;
                        c.bytes(6)?;
                        let path = self.absolute(&frame.scope, &name);
                        self.define_scope(frame, &path, Object::Processor);
                        self.exec_scope(host, frame, c, path, end)?;
                    }
                    // PowerResource
                    0x84 => {
                        c.pos += 2;
                        let end = c.package_end()?;
                        let name = c.name()?;
                        c.bytes(3)?;
                        let path = self.absolute(&frame.scope, &name);
                        self.define_scope(frame, &path, Object::PowerResource);
                        self.exec_scope(host, frame, c, path, end)?;
                    }
                    // CreateField
                    0x13 => {
                        c.pos += 2;
                        let buffer = self.eval_buffer_shared(host, frame, c)?;
                        let bit = self.eval_integer(host, frame, c)?;
                        let bits = self.eval_integer(host, frame, c)?;
                        let name = c.name()?;
                        let path = self.absolute(&frame.scope, &name);
                        self.define(frame, path, Object::BufferField(BufferField { buffer, bit_offset: bit, bit_length: bits }));
                    }
                    _ => {
                        self.eval(host, frame, c)?;
                    }
                }
            }
            // CreateDWordField, CreateWordField, CreateByteField,
            // CreateBitField, CreateQWordField
            0x8A | 0x8B | 0x8C | 0x8D | 0x8F => {
                c.pos += 1;
                let buffer = self.eval_buffer_shared(host, frame, c)?;
                let index = self.eval_integer(host, frame, c)?;
                let name = c.name()?;
                let (bit_offset, bit_length) = match op {
                    0x8A => (index * 8, 32),
                    0x8B => (index * 8, 16),
                    0x8C => (index * 8, 8),
                    0x8D => (index, 1),
                    _ => (index * 8, 64),
                };
                let path = self.absolute(&frame.scope, &name);
                self.define(frame, path, Object::BufferField(BufferField { buffer, bit_offset, bit_length }));
            }
            _ => {
                self.eval(host, frame, c)?;
            }
        }
        Ok(Flow::Normal)
    }

    fn field_list(&mut self, frame: &mut Frame, c: &mut Cursor, end: usize, kind: FieldKind, flags: u8) -> R<()> {
        let mut bit = 0u64;
        let mut access = flags & 0x0F;
        let update = (flags >> 5) & 3;
        let kind = Rc::new(kind);
        while c.pos < end {
            match c.peek()? {
                0x00 => {
                    c.pos += 1;
                    bit += c.package_length()?;
                }
                0x01 => {
                    c.pos += 1;
                    access = c.byte()? & 0x0F;
                    c.byte()?;
                }
                0x02 => {
                    c.pos += 1;
                    if c.peek()? == 0x11 {
                        c.pos += 1;
                        let buffer_end = c.package_end()?;
                        c.pos = buffer_end;
                    } else {
                        c.name()?;
                    }
                }
                0x03 => {
                    c.pos += 1;
                    access = c.byte()? & 0x0F;
                    c.bytes(2)?;
                }
                b if is_lead_char(b) => {
                    let segment = c.segment()?;
                    let length = c.package_length()?;
                    let unit = FieldUnit { kind: clone_kind(&kind), bit_offset: bit, bit_length: length, access, update };
                    let path = join(&frame.scope, &segment_text(&segment));
                    self.define(frame, path, Object::FieldUnit(Rc::new(unit)));
                    bit += length;
                }
                b => return error(format!("not a field at {:#x} ({b:#04x})", c.pos)),
            }
        }
        Ok(())
    }

    /// A Name's value, or a package element: data, or a name (kept as a
    /// reference).
    fn data_object(&mut self, host: &mut dyn Host, frame: &mut Frame, c: &mut Cursor) -> R<Object> {
        if starts_name(c.peek()?) {
            let name = c.name()?;
            let path = self.lookup(&frame.scope, &name).unwrap_or_else(|| self.absolute(&frame.scope, &name));
            return Ok(Object::Reference(Reference::Name(path)));
        }
        self.eval(host, frame, c)
    }

    pub(crate) fn call(&mut self, host: &mut dyn Host, path: &str, method: Rc<Method>, args: Vec<Object>) -> R<Object> {
        if self.depth >= MAX_DEPTH {
            return error(format!("methods call each other too deeply (at {path})"));
        }
        self.depth += 1;
        let mut frame = Frame::new(String::from(path), args, true);
        let mut cursor = Cursor { code: method.code.clone(), pos: method.start, end: method.end };
        let result = self.exec_list(host, &mut frame, &mut cursor, method.end);
        for name in frame.created.drain(..) {
            self.names.remove(&name);
        }
        self.depth -= 1;
        match result {
            Ok(Flow::Return(value)) => Ok(value),
            Ok(_) => Ok(Object::Integer(0)),
            Err(e) => Err(AmlError(format!("{path}: {e}"))),
        }
    }

    // ── Expressions ──

    pub(crate) fn eval_integer(&mut self, host: &mut dyn Host, frame: &mut Frame, c: &mut Cursor) -> R<u64> {
        let value = self.eval(host, frame, c)?;
        self.to_integer(host, &value, false)
    }

    /// A buffer operand, shared with where it came from (a named buffer
    /// that fields are made over).
    fn eval_buffer_shared(&mut self, host: &mut dyn Host, frame: &mut Frame, c: &mut Cursor) -> R<super::object::SharedBuffer> {
        let value = self.eval(host, frame, c)?;
        let value = self.resolve(host, value)?;
        match value {
            Object::Buffer(b) => Ok(b),
            other => {
                let bytes = self.to_buffer(host, &other)?;
                Ok(Rc::new(RefCell::new(bytes)))
            }
        }
    }

    fn operand(&mut self, host: &mut dyn Host, frame: &mut Frame, c: &mut Cursor) -> R<Object> {
        let value = self.eval(host, frame, c)?;
        self.resolve(host, value)
    }

    /// A TermArg: what it evaluates to (references stay references).
    pub(crate) fn eval(&mut self, host: &mut dyn Host, frame: &mut Frame, c: &mut Cursor) -> R<Object> {
        let at = c.pos;
        let op = c.byte()?;
        let ones = self.ones();
        let value = match op {
            0x00 => Object::Integer(0),
            0x01 => Object::Integer(1),
            0xFF => Object::Integer(ones),
            0x0A => Object::Integer(c.uint(1)?),
            0x0B => Object::Integer(c.uint(2)?),
            0x0C => Object::Integer(c.uint(4)?),
            0x0E => Object::Integer(c.uint(8)? & ones),
            0x0D => Object::String(c.string()?),
            // Buffer
            0x11 => {
                let end = c.package_end()?;
                let size = self.eval_integer(host, frame, c)? as usize;
                if size > 16 << 20 {
                    return error(format!("a buffer of {size} bytes"));
                }
                let mut bytes = c.code[c.pos.min(end)..end].to_vec();
                bytes.resize(size, 0);
                c.pos = end;
                Object::buffer(bytes)
            }
            // Package, VarPackage
            0x12 | 0x13 => {
                let end = c.package_end()?;
                let count = if op == 0x12 { c.byte()? as usize } else { self.eval_integer(host, frame, c)? as usize };
                let mut elements = Vec::new();
                while c.pos < end {
                    elements.push(self.data_object(host, frame, c)?);
                }
                if elements.len() < count {
                    elements.resize(count.min(4096), Object::Uninitialized);
                }
                c.pos = end;
                Object::package(elements)
            }
            0x60..=0x67 => frame.locals[(op - 0x60) as usize].clone(),
            0x68..=0x6E => frame.args[(op - 0x68) as usize].clone(),
            b if starts_name(b) => {
                c.pos = at;
                return self.eval_name(host, frame, c);
            }
            0x5B => return self.eval_ext(host, frame, c),
            // Store
            0x70 => {
                let value = self.eval(host, frame, c)?;
                let value = self.resolve(host, value)?;
                let target = self.target(host, frame, c)?;
                self.store(host, frame, &target, value.clone())?;
                value
            }
            // RefOf
            0x71 => {
                let target = self.target(host, frame, c)?;
                Object::Reference(self.reference_to(frame, &target)?)
            }
            // Add, Subtract, Multiply, ShiftLeft, ShiftRight, And, NAnd,
            // Or, NOr, Xor, Mod
            0x72 | 0x74 | 0x77 | 0x79 | 0x7A | 0x7B | 0x7C | 0x7D | 0x7E | 0x7F | 0x85 => {
                let a = self.eval_integer(host, frame, c)?;
                let b = self.eval_integer(host, frame, c)?;
                let result = match op {
                    0x72 => a.wrapping_add(b),
                    0x74 => a.wrapping_sub(b),
                    0x77 => a.wrapping_mul(b),
                    0x79 => {
                        if b >= 64 {
                            0
                        } else {
                            a << b
                        }
                    }
                    0x7A => {
                        if b >= 64 {
                            0
                        } else {
                            a >> b
                        }
                    }
                    0x7B => a & b,
                    0x7C => !(a & b),
                    0x7D => a | b,
                    0x7E => !(a | b),
                    0x7F => a ^ b,
                    _ => {
                        if b == 0 {
                            return error("Mod by zero");
                        }
                        a % b
                    }
                } & ones;
                let target = self.target(host, frame, c)?;
                self.store(host, frame, &target, Object::Integer(result))?;
                Object::Integer(result)
            }
            // Concatenate
            0x73 => {
                let a = self.operand(host, frame, c)?;
                let b = self.operand(host, frame, c)?;
                let result = self.concatenate(host, &a, &b)?;
                let target = self.target(host, frame, c)?;
                self.store(host, frame, &target, result.clone())?;
                result
            }
            // Increment, Decrement
            0x75 | 0x76 => {
                let target = self.target(host, frame, c)?;
                let value = self.read_target(host, frame, &target)?;
                let value = self.to_integer(host, &value, false)?;
                let result = if op == 0x75 { value.wrapping_add(1) } else { value.wrapping_sub(1) } & ones;
                self.store(host, frame, &target, Object::Integer(result))?;
                Object::Integer(result)
            }
            // Divide
            0x78 => {
                let a = self.eval_integer(host, frame, c)?;
                let b = self.eval_integer(host, frame, c)?;
                if b == 0 {
                    return error("Divide by zero");
                }
                let remainder = self.target(host, frame, c)?;
                let quotient = self.target(host, frame, c)?;
                self.store(host, frame, &remainder, Object::Integer(a % b))?;
                self.store(host, frame, &quotient, Object::Integer(a / b))?;
                Object::Integer(a / b)
            }
            // Not
            0x80 => {
                let a = self.eval_integer(host, frame, c)?;
                let result = !a & ones;
                let target = self.target(host, frame, c)?;
                self.store(host, frame, &target, Object::Integer(result))?;
                Object::Integer(result)
            }
            // FindSetLeftBit, FindSetRightBit
            0x81 | 0x82 => {
                let a = self.eval_integer(host, frame, c)?;
                let result = if a == 0 {
                    0
                } else if op == 0x81 {
                    64 - a.leading_zeros() as u64
                } else {
                    a.trailing_zeros() as u64 + 1
                };
                let target = self.target(host, frame, c)?;
                self.store(host, frame, &target, Object::Integer(result))?;
                Object::Integer(result)
            }
            // DerefOf
            0x83 => {
                let value = self.eval(host, frame, c)?;
                match value {
                    Object::Reference(r) => self.deref(host, &r)?,
                    // A string names the object.
                    Object::String(name) => {
                        let path = super::normalize(&name);
                        let object = self.names.get(&path).cloned().unwrap_or_default();
                        self.read_value(host, object)?
                    }
                    other => self.resolve(host, other)?,
                }
            }
            // ConcatenateResTemplate
            0x84 => {
                let a = self.operand(host, frame, c)?;
                let b = self.operand(host, frame, c)?;
                let mut bytes = strip_end_tag(self.to_buffer(host, &a)?);
                bytes.extend(strip_end_tag(self.to_buffer(host, &b)?));
                bytes.extend([0x79, 0x00]);
                let result = Object::buffer(bytes);
                let target = self.target(host, frame, c)?;
                self.store(host, frame, &target, result.clone())?;
                result
            }
            // Notify
            0x86 => {
                let target = self.target(host, frame, c)?;
                let value = self.eval_integer(host, frame, c)?;
                let path = match &target {
                    Target::Named(path) => Some(path.clone()),
                    Target::Ref(Reference::Name(path)) => Some(path.clone()),
                    Target::Local(i) => match &frame.locals[*i] {
                        Object::Reference(Reference::Name(path)) => Some(path.clone()),
                        _ => None,
                    },
                    Target::Arg(i) => match &frame.args[*i] {
                        Object::Reference(Reference::Name(path)) => Some(path.clone()),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(path) = path {
                    host.notify(&path, value);
                }
                Object::Uninitialized
            }
            // SizeOf
            0x87 => {
                let target = self.target(host, frame, c)?;
                let value = self.read_target(host, frame, &target)?;
                let size = match value {
                    Object::String(s) => s.len(),
                    Object::Buffer(b) => b.borrow().len(),
                    Object::Package(p) => p.borrow().len(),
                    _ => return error("SizeOf an object that has no size"),
                };
                Object::Integer(size as u64)
            }
            // Index
            0x88 => {
                let source = self.eval(host, frame, c)?;
                let source = self.resolve(host, source)?;
                let index = self.eval_integer(host, frame, c)? as usize;
                let reference = match source {
                    Object::Package(p) => {
                        if index >= p.borrow().len() {
                            return error(format!("Index {index} past a package of {}", p.borrow().len()));
                        }
                        Reference::Element(p, index)
                    }
                    Object::Buffer(b) => {
                        if index >= b.borrow().len() {
                            return error(format!("Index {index} past a buffer of {}", b.borrow().len()));
                        }
                        Reference::Byte(b, index)
                    }
                    Object::String(s) => {
                        if index >= s.len() {
                            return error(format!("Index {index} past a string of {}", s.len()));
                        }
                        Reference::Byte(Rc::new(RefCell::new(s.into_bytes())), index)
                    }
                    other => return error(format!("Index into {other:?}")),
                };
                let target = self.target(host, frame, c)?;
                let result = Object::Reference(reference);
                self.store(host, frame, &target, result.clone())?;
                result
            }
            // Match
            0x89 => {
                let package = self.operand(host, frame, c)?;
                let op1 = c.byte()?;
                let v1 = self.operand(host, frame, c)?;
                let op2 = c.byte()?;
                let v2 = self.operand(host, frame, c)?;
                let start = self.eval_integer(host, frame, c)? as usize;
                let Object::Package(list) = package else { return error("Match in what is not a package") };
                let elements = list.borrow().clone();
                let mut found = ones;
                for (index, element) in elements.iter().enumerate().skip(start) {
                    let element = self.resolve(host, element.clone())?;
                    if matches!(element, Object::Uninitialized) {
                        continue;
                    }
                    if self.matches(host, &element, op1, &v1)? && self.matches(host, &element, op2, &v2)? {
                        found = index as u64;
                        break;
                    }
                }
                Object::Integer(found)
            }
            // ObjectType
            0x8E => {
                let target = self.target(host, frame, c)?;
                let code = match &target {
                    Target::Named(path) => self.names.get(path).map(Object::type_code).unwrap_or(0),
                    Target::Local(i) => self.type_behind(&frame.locals[*i]),
                    Target::Arg(i) => self.type_behind(&frame.args[*i]),
                    Target::Debug => 16,
                    Target::Ref(r) => self.type_behind(&Object::Reference(r.clone())),
                    Target::None => 0,
                };
                Object::Integer(code)
            }
            // LAnd, LOr
            0x90 | 0x91 => {
                let a = self.eval_integer(host, frame, c)?;
                let b = self.eval_integer(host, frame, c)?;
                let result = if op == 0x90 { a != 0 && b != 0 } else { a != 0 || b != 0 };
                Object::Integer(if result { ones } else { 0 })
            }
            // LNot (LNotEqual, LLessEqual and LGreaterEqual are LNot of
            // the opposite)
            0x92 => {
                let a = self.eval_integer(host, frame, c)?;
                Object::Integer(if a == 0 { ones } else { 0 })
            }
            // LEqual, LGreater, LLess
            0x93 | 0x94 | 0x95 => {
                let a = self.operand(host, frame, c)?;
                let b = self.operand(host, frame, c)?;
                let ordering = self.compare(host, &a, &b)?;
                let result = match op {
                    0x93 => ordering == core::cmp::Ordering::Equal,
                    0x94 => ordering == core::cmp::Ordering::Greater,
                    _ => ordering == core::cmp::Ordering::Less,
                };
                Object::Integer(if result { ones } else { 0 })
            }
            // ToBuffer
            0x96 => {
                let a = self.operand(host, frame, c)?;
                let bytes = match &a {
                    Object::String(s) => {
                        let mut bytes = s.as_bytes().to_vec();
                        if !bytes.is_empty() {
                            bytes.push(0);
                        }
                        bytes
                    }
                    other => self.to_buffer(host, other)?,
                };
                let result = Object::buffer(bytes);
                let target = self.target(host, frame, c)?;
                self.store(host, frame, &target, result.clone())?;
                result
            }
            // ToDecimalString, ToHexString
            0x97 | 0x98 => {
                let a = self.operand(host, frame, c)?;
                let text = match (&a, op) {
                    (Object::Integer(v), 0x97) => format!("{v}"),
                    (Object::Integer(v), _) => format!("0x{v:X}"),
                    (Object::Buffer(b), 0x97) => b.borrow().iter().map(|x| format!("{x}")).collect::<Vec<_>>().join(","),
                    (Object::Buffer(b), _) => b.borrow().iter().map(|x| format!("0x{x:02X}")).collect::<Vec<_>>().join(","),
                    (Object::String(s), _) => s.clone(),
                    _ => return error("ToString of an object with no text"),
                };
                let result = Object::String(text);
                let target = self.target(host, frame, c)?;
                self.store(host, frame, &target, result.clone())?;
                result
            }
            // ToInteger
            0x99 => {
                let a = self.operand(host, frame, c)?;
                let value = self.to_integer(host, &a, true)?;
                let target = self.target(host, frame, c)?;
                self.store(host, frame, &target, Object::Integer(value))?;
                Object::Integer(value)
            }
            // ToString
            0x9C => {
                let a = self.operand(host, frame, c)?;
                let length = self.eval_integer(host, frame, c)?;
                let bytes = self.to_buffer(host, &a)?;
                let mut end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                if length != ones && (length as usize) < end {
                    end = length as usize;
                }
                let result = Object::String(String::from_utf8_lossy(&bytes[..end]).into_owned());
                let target = self.target(host, frame, c)?;
                self.store(host, frame, &target, result.clone())?;
                result
            }
            // CopyObject
            0x9D => {
                let value = self.eval(host, frame, c)?;
                let value = self.resolve(host, value)?.deep_copy();
                let target = self.target(host, frame, c)?;
                match &target {
                    Target::Named(path) => {
                        self.names.insert(path.clone(), value.clone());
                    }
                    Target::Local(i) => frame.locals[*i] = value.clone(),
                    Target::Arg(i) => frame.args[*i] = value.clone(),
                    other => self.store(host, frame, other, value.clone())?,
                }
                value
            }
            // Mid
            0x9E => {
                let a = self.operand(host, frame, c)?;
                let index = self.eval_integer(host, frame, c)? as usize;
                let length = self.eval_integer(host, frame, c)? as usize;
                let result = match &a {
                    Object::String(s) => {
                        let bytes = s.as_bytes();
                        let start = index.min(bytes.len());
                        let end = start.saturating_add(length).min(bytes.len());
                        Object::String(String::from_utf8_lossy(&bytes[start..end]).into_owned())
                    }
                    other => {
                        let bytes = self.to_buffer(host, other)?;
                        let start = index.min(bytes.len());
                        let end = start.saturating_add(length).min(bytes.len());
                        Object::buffer(bytes[start..end].to_vec())
                    }
                };
                let target = self.target(host, frame, c)?;
                self.store(host, frame, &target, result.clone())?;
                result
            }
            // Statements met where a value is wanted are not values.
            other => return error(format!("unknown opcode {other:#04x} at {at:#x}")),
        };
        Ok(value)
    }

    fn eval_ext(&mut self, host: &mut dyn Host, frame: &mut Frame, c: &mut Cursor) -> R<Object> {
        let at = c.pos - 1;
        let op = c.byte()?;
        let ones = self.ones();
        Ok(match op {
            // CondRefOf
            0x12 => {
                let found = if c.peek().map(starts_name).unwrap_or(false) {
                    let name = c.name()?;
                    self.lookup(&frame.scope, &name)
                } else {
                    let target = self.target(host, frame, c)?;
                    match target {
                        Target::Named(path) => Some(path),
                        _ => None,
                    }
                };
                let target = self.target(host, frame, c)?;
                match found {
                    Some(path) => {
                        self.store(host, frame, &target, Object::Reference(Reference::Name(path)))?;
                        Object::Integer(ones)
                    }
                    None => Object::Integer(0),
                }
            }
            // Stall, Sleep
            0x21 => {
                let us = self.eval_integer(host, frame, c)?;
                host.stall_us(us.min(1_000_000));
                Object::Uninitialized
            }
            0x22 => {
                let ms = self.eval_integer(host, frame, c)?;
                host.sleep_ms(ms.min(10_000));
                Object::Uninitialized
            }
            // Acquire: always had at once (one thread runs AML).
            0x23 => {
                self.target(host, frame, c)?;
                c.bytes(2)?;
                Object::Integer(0)
            }
            // Signal, Reset, Release
            0x24 | 0x26 | 0x27 => {
                self.target(host, frame, c)?;
                Object::Uninitialized
            }
            // Wait: the event is taken as signalled.
            0x25 => {
                self.target(host, frame, c)?;
                self.eval(host, frame, c)?;
                Object::Integer(0)
            }
            // FromBCD, ToBCD
            0x28 | 0x29 => {
                let a = self.eval_integer(host, frame, c)?;
                let result = if op == 0x28 { from_bcd(a) } else { to_bcd(a) } & ones;
                let target = self.target(host, frame, c)?;
                self.store(host, frame, &target, Object::Integer(result))?;
                Object::Integer(result)
            }
            // Revision (of this interpreter)
            0x30 => Object::Integer(2),
            0x31 => Object::Debug,
            // Fatal
            0x32 => {
                let kind = c.byte()?;
                let code = c.uint(4)?;
                let argument = self.eval_integer(host, frame, c)?;
                return error(format!("Fatal({kind:#x}, {code:#x}, {argument:#x}) in {}", frame.scope));
            }
            0x33 => Object::Integer(host.timer() & ones),
            // Load, LoadTable, Unload: not done.
            0x1F => {
                for _ in 0..6 {
                    self.eval(host, frame, c)?;
                }
                Object::Integer(0)
            }
            0x20 => {
                c.name()?;
                self.target(host, frame, c)?;
                Object::Integer(0)
            }
            0x2A => {
                self.target(host, frame, c)?;
                Object::Uninitialized
            }
            other => {
                // Definitions met in a method's expression position (a
                // Field inside an If, say) are run as terms.
                c.pos = at;
                if matches!(other, 0x01 | 0x02 | 0x13 | 0x80 | 0x81 | 0x82 | 0x83 | 0x84 | 0x85 | 0x86 | 0x87 | 0x88) {
                    self.exec_term(host, frame, c)?;
                    return Ok(Object::Uninitialized);
                }
                return error(format!("unknown opcode 0x5b {other:#04x} at {at:#x}"));
            }
        })
    }

    /// A name in an expression: a method is called (its arguments follow),
    /// anything else is its value.
    fn eval_name(&mut self, host: &mut dyn Host, frame: &mut Frame, c: &mut Cursor) -> R<Object> {
        let at = c.pos;
        let name = c.name()?;
        let Some(path) = self.lookup(&frame.scope, &name) else {
            return error(format!("{} is not defined (at {at:#x})", self.absolute(&frame.scope, &name)));
        };
        let object = self.names.get(&path).cloned().unwrap_or_default();
        match object {
            Object::Method(method) => {
                let mut args = Vec::new();
                for _ in 0..method.args {
                    let value = self.eval(host, frame, c)?;
                    args.push(value);
                }
                // Arguments are passed as values; a reference stays one.
                let mut passed = Vec::new();
                for value in args {
                    passed.push(match value {
                        Object::Reference(r) => Object::Reference(r),
                        other => self.resolve(host, other)?,
                    });
                }
                self.call(host, &path, method, passed)
            }
            Object::Native(native) => {
                let value = self.operand(host, frame, c)?;
                Ok(self.native(native, &[value]))
            }
            Object::FieldUnit(_) | Object::BufferField(_) => self.read_value(host, object),
            // Devices and other such objects in an expression: a reference
            // to them (Notify's and CondRefOf's operand, a package's).
            Object::Device | Object::Processor | Object::ThermalZone | Object::PowerResource | Object::Mutex | Object::Event | Object::OpRegion(_) => {
                Ok(Object::Reference(Reference::Name(path)))
            }
            other => Ok(other),
        }
    }

    /// A SuperName or Target.
    pub(crate) fn target(&mut self, host: &mut dyn Host, frame: &mut Frame, c: &mut Cursor) -> R<Target> {
        let b = c.peek()?;
        Ok(match b {
            0x00 => {
                c.pos += 1;
                Target::None
            }
            0x60..=0x67 => {
                c.pos += 1;
                Target::Local((b - 0x60) as usize)
            }
            0x68..=0x6E => {
                c.pos += 1;
                Target::Arg((b - 0x68) as usize)
            }
            0x5B if c.peek_at(1) == Some(0x31) => {
                c.pos += 2;
                Target::Debug
            }
            b if starts_name(b) => {
                let at = c.pos;
                let name = c.name()?;
                match self.lookup(&frame.scope, &name) {
                    // A method that returns a reference.
                    Some(path) if matches!(self.names.get(&path), Some(Object::Method(_))) => {
                        c.pos = at;
                        match self.eval(host, frame, c)? {
                            Object::Reference(r) => Target::Ref(r),
                            _ => Target::None,
                        }
                    }
                    Some(path) => Target::Named(path),
                    None => return error(format!("{} is not defined (at {at:#x})", self.absolute(&frame.scope, &name))),
                }
            }
            _ => match self.eval(host, frame, c)? {
                Object::Reference(r) => Target::Ref(r),
                Object::Debug => Target::Debug,
                _ => Target::None,
            },
        })
    }

    fn reference_to(&mut self, frame: &Frame, target: &Target) -> R<Reference> {
        Ok(match target {
            Target::Named(path) => Reference::Name(path.clone()),
            Target::Ref(r) => r.clone(),
            Target::Local(i) | Target::Arg(i) => {
                let value = if matches!(target, Target::Local(_)) { &frame.locals[*i] } else { &frame.args[*i] };
                match value {
                    Object::Reference(r) => r.clone(),
                    other => Reference::Value(Rc::new(RefCell::new(other.clone()))),
                }
            }
            Target::Debug | Target::None => return error("RefOf what is not an object"),
        })
    }

    fn type_behind(&self, value: &Object) -> u64 {
        match value {
            Object::Reference(Reference::Name(path)) => self.names.get(path).map(Object::type_code).unwrap_or(0),
            Object::Reference(Reference::Element(p, i)) => p.borrow().get(*i).map(Object::type_code).unwrap_or(0),
            Object::Reference(Reference::Byte(..)) => 14,
            Object::Reference(Reference::Value(v)) => v.borrow().type_code(),
            other => other.type_code(),
        }
    }

    fn read_target(&mut self, host: &mut dyn Host, frame: &Frame, target: &Target) -> R<Object> {
        let value = match target {
            Target::Named(path) => {
                let object = self.names.get(path).cloned().unwrap_or_default();
                self.read_value(host, object)?
            }
            Target::Local(i) => frame.locals[*i].clone(),
            Target::Arg(i) => frame.args[*i].clone(),
            Target::Ref(r) => self.deref(host, r)?,
            Target::Debug | Target::None => Object::Uninitialized,
        };
        self.resolve(host, value)
    }

    /// What a named object (or a value) reads as: fields are read from the
    /// hardware.
    pub(crate) fn read_value(&mut self, host: &mut dyn Host, object: Object) -> R<Object> {
        match object {
            Object::FieldUnit(unit) => self.read_field(host, &unit),
            Object::BufferField(field) => Ok(self.read_buffer_field(&field)),
            other => Ok(other),
        }
    }

    pub(crate) fn deref(&mut self, host: &mut dyn Host, reference: &Reference) -> R<Object> {
        match reference {
            Reference::Name(path) => {
                let object = self.names.get(path).cloned().unwrap_or_default();
                self.read_value(host, object)
            }
            Reference::Value(v) => Ok(v.borrow().clone()),
            Reference::Element(p, i) => {
                let element = p.borrow().get(*i).cloned().unwrap_or_default();
                Ok(element)
            }
            Reference::Byte(b, i) => Ok(Object::Integer(b.borrow().get(*i).copied().unwrap_or(0) as u64)),
        }
    }

    /// An operand's value: references followed, fields read.
    pub(crate) fn resolve(&mut self, host: &mut dyn Host, value: Object) -> R<Object> {
        let mut value = value;
        for _ in 0..8 {
            value = match value {
                Object::Reference(Reference::Name(ref path)) => {
                    // A name of a device stays a reference to it.
                    match self.names.get(path) {
                        Some(Object::Device | Object::Processor | Object::ThermalZone | Object::PowerResource | Object::Mutex | Object::Event | Object::OpRegion(_) | Object::Method(_)) | None => return Ok(value),
                        _ => {}
                    }
                    self.deref(host, &Reference::Name(path.clone()))?
                }
                Object::Reference(r) => self.deref(host, &r)?,
                Object::FieldUnit(_) | Object::BufferField(_) => self.read_value(host, value)?,
                other => return Ok(other),
            };
        }
        Ok(value)
    }

    // ── Storing ──

    pub(crate) fn store(&mut self, host: &mut dyn Host, frame: &mut Frame, target: &Target, value: Object) -> R<()> {
        match target {
            Target::None => Ok(()),
            Target::Debug => {
                let text = self.debug_text(&value);
                host.debug(&text);
                Ok(())
            }
            Target::Local(i) => {
                frame.locals[*i] = match value {
                    Object::Reference(r) => Object::Reference(r),
                    other => other.deep_copy(),
                };
                Ok(())
            }
            Target::Arg(i) => {
                if let Object::Reference(r) = &frame.args[*i] {
                    let r = r.clone();
                    return self.store_reference(host, &r, value);
                }
                frame.args[*i] = value.deep_copy();
                Ok(())
            }
            Target::Named(path) => self.store_named(host, path, value),
            Target::Ref(r) => self.store_reference(host, r, value),
        }
    }

    fn store_reference(&mut self, host: &mut dyn Host, reference: &Reference, value: Object) -> R<()> {
        match reference {
            Reference::Name(path) => self.store_named(host, path, value),
            Reference::Value(v) => {
                *v.borrow_mut() = value.deep_copy();
                Ok(())
            }
            Reference::Element(p, i) => {
                let value = self.resolve(host, value)?.deep_copy();
                if let Some(slot) = p.borrow_mut().get_mut(*i) {
                    *slot = value;
                }
                Ok(())
            }
            Reference::Byte(b, i) => {
                let v = self.to_integer(host, &value, false)?;
                if let Some(slot) = b.borrow_mut().get_mut(*i) {
                    *slot = v as u8;
                }
                Ok(())
            }
        }
    }

    /// Store into a named object, converted to its type (an integer stays
    /// an integer, a field is written to the hardware).
    pub(crate) fn store_named(&mut self, host: &mut dyn Host, path: &str, value: Object) -> R<()> {
        let value = self.resolve(host, value)?;
        let existing = self.names.get(path).cloned().unwrap_or_default();
        let new = match existing {
            Object::FieldUnit(unit) => return self.write_field(host, &unit, &value),
            Object::BufferField(field) => {
                let bytes = self.value_bytes(host, &value)?;
                self.write_buffer_field(&field, &bytes);
                return Ok(());
            }
            Object::Integer(_) => Object::Integer(self.to_integer(host, &value, false)?),
            Object::String(_) => Object::String(self.to_string_implicit(host, &value)?),
            Object::Buffer(buffer) => {
                let bytes = match &value {
                    Object::String(s) => s.as_bytes().to_vec(),
                    other => self.to_buffer(host, other)?,
                };
                let mut target = buffer.borrow_mut();
                let length = target.len();
                target.iter_mut().for_each(|b| *b = 0);
                let n = bytes.len().min(length);
                target[..n].copy_from_slice(&bytes[..n]);
                return Ok(());
            }
            Object::Method(_) | Object::Native(_) => return error(format!("Store to the method {path}")),
            _ => value.deep_copy(),
        };
        self.names.insert(String::from(path), new);
        Ok(())
    }

    fn debug_text(&self, value: &Object) -> String {
        match value {
            Object::Integer(v) => format!("{v:#x}"),
            Object::String(s) => s.clone(),
            Object::Buffer(b) => format!("{:02x?}", b.borrow()),
            other => format!("{other:?}"),
        }
    }

    // ── Conversions ──

    /// An object as an integer (`explicit`: ToInteger's rules for
    /// strings, decimal or 0x hex; else hex, as implicit conversion).
    pub(crate) fn to_integer(&mut self, host: &mut dyn Host, value: &Object, explicit: bool) -> R<u64> {
        let ones = self.ones();
        let value = self.resolve(host, value.clone())?;
        Ok(match value {
            Object::Integer(v) => v & ones,
            Object::Buffer(b) => {
                let b = b.borrow();
                let mut v = 0u64;
                for (i, byte) in b.iter().take(self.int_bytes()).enumerate() {
                    v |= (*byte as u64) << (8 * i);
                }
                v
            }
            Object::String(s) => {
                let s = s.trim();
                let (digits, radix) = if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                    (hex, 16)
                } else if explicit {
                    (s, 10)
                } else {
                    (s, 16)
                };
                let digits: String = digits.chars().take_while(|ch| ch.is_digit(radix)).collect();
                u64::from_str_radix(&digits, radix).unwrap_or(0) & ones
            }
            Object::Uninitialized => 0,
            other => return error(format!("an integer was wanted, not {}", type_name(&other))),
        })
    }

    pub(crate) fn to_buffer(&mut self, host: &mut dyn Host, value: &Object) -> R<Vec<u8>> {
        let value = self.resolve(host, value.clone())?;
        Ok(match value {
            Object::Integer(v) => v.to_le_bytes()[..self.int_bytes()].to_vec(),
            Object::Buffer(b) => b.borrow().clone(),
            Object::String(s) => s.into_bytes(),
            Object::Uninitialized => Vec::new(),
            other => return error(format!("a buffer was wanted, not {}", type_name(&other))),
        })
    }

    fn to_string_implicit(&mut self, host: &mut dyn Host, value: &Object) -> R<String> {
        let value = self.resolve(host, value.clone())?;
        Ok(match value {
            Object::String(s) => s,
            Object::Integer(v) => {
                if self.integer_bits == 32 {
                    format!("{v:08X}")
                } else {
                    format!("{v:016X}")
                }
            }
            Object::Buffer(b) => b.borrow().iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" "),
            other => type_name(&other).to_string(),
        })
    }

    /// What is written to a field: an integer's bytes, a buffer's.
    pub(crate) fn value_bytes(&mut self, host: &mut dyn Host, value: &Object) -> R<Vec<u8>> {
        let value = self.resolve(host, value.clone())?;
        Ok(match value {
            Object::Integer(v) => v.to_le_bytes().to_vec(),
            other => self.to_buffer(host, &other)?,
        })
    }

    fn concatenate(&mut self, host: &mut dyn Host, a: &Object, b: &Object) -> R<Object> {
        Ok(match a {
            Object::Integer(_) => {
                let mut bytes = self.to_buffer(host, a)?;
                let second = Object::Integer(self.to_integer(host, b, false)?);
                bytes.extend(self.to_buffer(host, &second)?);
                Object::buffer(bytes)
            }
            Object::Buffer(_) => {
                let mut bytes = self.to_buffer(host, a)?;
                bytes.extend(self.to_buffer(host, b)?);
                Object::buffer(bytes)
            }
            _ => {
                let mut text = self.to_string_implicit(host, a)?;
                text.push_str(&self.to_string_implicit(host, b)?);
                Object::String(text)
            }
        })
    }

    fn compare(&mut self, host: &mut dyn Host, a: &Object, b: &Object) -> R<core::cmp::Ordering> {
        Ok(match a {
            Object::String(s) => {
                let t = self.to_string_implicit(host, b)?;
                s.as_bytes().cmp(t.as_bytes())
            }
            Object::Buffer(x) => {
                let y = self.to_buffer(host, b)?;
                x.borrow().as_slice().cmp(y.as_slice())
            }
            _ => {
                let x = self.to_integer(host, a, false)?;
                let y = self.to_integer(host, b, false)?;
                x.cmp(&y)
            }
        })
    }

    fn matches(&mut self, host: &mut dyn Host, element: &Object, op: u8, value: &Object) -> R<bool> {
        use core::cmp::Ordering::*;
        if op == 0 {
            return Ok(true);
        }
        let ordering = self.compare(host, element, value)?;
        Ok(match op {
            1 => ordering == Equal,
            2 => ordering != Greater,
            3 => ordering == Less,
            4 => ordering != Less,
            5 => ordering == Greater,
            _ => false,
        })
    }
}

fn clone_kind(kind: &FieldKind) -> FieldKind {
    match kind {
        FieldKind::Region(r) => FieldKind::Region(r.clone()),
        FieldKind::Index { index, data } => FieldKind::Index { index: index.clone(), data: data.clone() },
        FieldKind::Bank { region, bank, value } => FieldKind::Bank { region: region.clone(), bank: bank.clone(), value: *value },
    }
}

fn type_name(value: &Object) -> &'static str {
    match value {
        Object::Uninitialized => "nothing",
        Object::Integer(_) => "an integer",
        Object::String(_) => "a string",
        Object::Buffer(_) => "a buffer",
        Object::Package(_) => "a package",
        Object::FieldUnit(_) => "a field",
        Object::BufferField(_) => "a buffer field",
        Object::Method(_) | Object::Native(_) => "a method",
        Object::Device => "a device",
        Object::Processor => "a processor",
        Object::PowerResource => "a power resource",
        Object::ThermalZone => "a thermal zone",
        Object::Event => "an event",
        Object::Mutex => "a mutex",
        Object::OpRegion(_) => "an operation region",
        Object::Reference(_) => "a reference",
        Object::Debug => "the debug object",
    }
}

/// A resource template without its end tag.
fn strip_end_tag(mut bytes: Vec<u8>) -> Vec<u8> {
    if bytes.len() >= 2 && bytes[bytes.len() - 2] == 0x79 {
        bytes.truncate(bytes.len() - 2);
    }
    bytes
}

fn from_bcd(mut v: u64) -> u64 {
    let mut out = 0;
    let mut scale = 1;
    while v != 0 {
        out += (v & 0xF) * scale;
        scale *= 10;
        v >>= 4;
    }
    out
}

fn to_bcd(mut v: u64) -> u64 {
    let mut out = 0;
    let mut shift = 0;
    while v != 0 && shift < 64 {
        out |= (v % 10) << shift;
        v /= 10;
        shift += 4;
    }
    out
}
