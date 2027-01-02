//! XmlLite.dll: `CreateXmlReader`, its `IXmlReader` over a program's
//! stream, and the two `CreateXmlReaderInputWithEncoding...` (#2901).
//! Dev-C++ 6.3 draws its SVG icons with them. The writer
//! (`CreateXmlWriter`) is not here: no program has asked for it.
//!
//! The document is read whole from the stream at the first `Read` (at most
//! `MOST_BYTES`), then node by node (`parse`). The strings a getter gives
//! stand until the next `Read`.
//!
//! As measured (`scripts/windows-oracle/xmlkey2901.cpp`, Server 2025 and
//! 2022, x64 and x86; `xmllite/testdata/xmlkey2901-windows.txt`). Where
//! Windows reads through a NULL pointer (a `Read` with no input) this gives
//! E_FAIL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::kernel::pe::ImportName;
use crate::win32::oleaut::abi::Mem;
use crate::win32::winrt::guid_bytes;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

mod decode;
mod dtd;
mod parse;

use decode::Named;
use parse::{Fail, Limits, Node, Parser};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_FAIL: u32 = 0x8000_4005;
const E_ACCESSDENIED: u32 = 0x8007_0005;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
const E_INVALIDARG: u32 = 0x8007_0057;

const IID_UNKNOWN: &str = "00000000-0000-0000-c000-000000000046";
const IID_READER: &str = "7279fc81-709d-4095-b63d-69fe4b0d9030";
const IID_SEQUENTIAL_STREAM: &str = "0c733a30-2a1c-11ce-ade5-00aa0044773d";
const IID_STREAM: &str = "0000000c-0000-0000-c000-000000000046";

/// The longest document read.
const MOST_BYTES: usize = 32 << 20;
/// What is asked of the program's stream at once.
const CHUNK: u32 = 1 << 16;

// XmlReaderReadState.
const INITIAL: u32 = 0;
const INTERACTIVE: u32 = 1;
const ERROR: u32 = 2;
const END_OF_FILE: u32 = 3;
const CLOSED: u32 = 4;

// XmlReaderProperty.
const MULTI_LANGUAGE: usize = 0;
const CONFORMANCE_LEVEL: usize = 1;
const RANDOM_ACCESS: usize = 2;
const XML_RESOLVER: usize = 3;
const DTD_PROCESSING: usize = 4;
const READ_STATE: usize = 5;
const MAX_ELEMENT_DEPTH: usize = 6;
const MAX_ENTITY_EXPANSION: usize = 7;

/// IXmlReader's methods in its vtable's order, with their arguments (`this`
/// included).
const READER: [(&str, usize); 26] = [
    ("XR_QueryInterface", 3),
    ("XR_AddRef", 1),
    ("XR_Release", 1),
    ("XR_SetInput", 2),
    ("XR_GetProperty", 3),
    ("XR_SetProperty", 3),
    ("XR_Read", 2),
    ("XR_GetNodeType", 2),
    ("XR_MoveToFirstAttribute", 1),
    ("XR_MoveToNextAttribute", 1),
    ("XR_MoveToAttributeByName", 3),
    ("XR_MoveToElement", 1),
    ("XR_GetQualifiedName", 3),
    ("XR_GetNamespaceUri", 3),
    ("XR_GetLocalName", 3),
    ("XR_GetPrefix", 3),
    ("XR_GetValue", 3),
    ("XR_ReadValueChunk", 4),
    ("XR_GetBaseUri", 3),
    ("XR_IsDefault", 1),
    ("XR_IsEmptyElement", 1),
    ("XR_GetLineNumber", 2),
    ("XR_GetLinePosition", 2),
    ("XR_GetAttributeCount", 2),
    ("XR_GetDepth", 2),
    ("XR_IsEOF", 1),
];
/// The reader input's methods.
const INPUT: [(&str, usize); 3] = [("XI_QueryInterface", 3), ("XI_AddRef", 1), ("XI_Release", 1)];

/// The arguments of an export or a method.
fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CreateXmlReader" => 3,
        "CreateXmlReaderInputWithEncodingCodePage" | "CreateXmlReaderInputWithEncodingName" => 6,
        _ => READER.iter().chain(&INPUT).find(|(known, _)| *known == name)?.1,
    })
}

/// A program's stream held, and what was said of its encoding.
#[derive(Clone, Default)]
struct Input {
    stream: u64,
    named: Named,
}

struct Reader {
    references: u32,
    /// What SetInput was given (held), and the stream read from.
    held: u64,
    input: Option<Input>,
    parser: Option<Parser>,
    node: Option<Node>,
    /// The attribute the reader stands on.
    on: Option<usize>,
    state: u32,
    fail: Option<Fail>,
    /// The properties as set, the read state's place unused.
    properties: [i64; 8],
    /// The strings given out since the last move, by their units.
    strings: BTreeMap<Vec<u16>, u64>,
    /// How much of the value ReadValueChunk has given.
    chunked: usize,
}

impl Reader {
    fn new() -> Reader {
        let limits = Limits::default();
        let mut properties = [0; 8];
        properties[CONFORMANCE_LEVEL] = 2;
        properties[MAX_ELEMENT_DEPTH] = limits.depth as i64;
        properties[MAX_ENTITY_EXPANSION] = limits.expansion as i64;
        Reader { references: 1, held: 0, input: None, parser: None, node: None, on: None, state: CLOSED, fail: None, properties, strings: BTreeMap::new(), chunked: 0 }
    }

    fn limits(&self) -> Limits {
        Limits {
            dtd: self.properties[DTD_PROCESSING] != 0,
            depth: self.properties[MAX_ELEMENT_DEPTH] as u64,
            expansion: self.properties[MAX_ENTITY_EXPANSION] as u64,
        }
    }

    /// What the reader stands on: a node's or an attribute's qualified
    /// name, namespace and value.
    fn current(&self) -> (&[u16], &[u16], &[u16]) {
        match (&self.node, self.on) {
            (Some(node), Some(i)) => {
                let a = &node.attributes[i];
                (&a.name, &a.uri, &a.value)
            }
            (Some(node), None) => (&node.name, &node.uri, &node.value),
            _ => (&[], &[], &[]),
        }
    }

    fn step(&mut self) -> u32 {
        (self.node, self.on, self.chunked) = (None, None, 0);
        match self.state {
            ERROR => return self.fail.map_or(E_FAIL, |fail| fail.code),
            END_OF_FILE => return S_FALSE,
            _ => {}
        }
        let Some(parser) = self.parser.as_mut() else { return E_FAIL };
        match parser.next() {
            Ok(Some(node)) => {
                self.state = INTERACTIVE;
                if let Some(fail) = node.broken {
                    (self.state, self.fail) = (ERROR, Some(fail));
                }
                self.node = Some(node);
                S_OK
            }
            Ok(None) => {
                (self.state, self.parser) = (END_OF_FILE, None);
                S_FALSE
            }
            Err(fail) => {
                (self.state, self.fail, self.parser) = (ERROR, Some(fail), None);
                fail.code
            }
        }
    }

    /// The node type, and GetNodeType's answer.
    fn node_type(&self) -> (u32, u32) {
        match (&self.node, self.on) {
            (_, Some(_)) => (parse::ATTRIBUTE, S_OK),
            (Some(node), None) => (node.kind, S_OK),
            (None, None) if self.state == INITIAL => (0, S_OK),
            _ => (0, S_FALSE),
        }
    }

    fn place(&self) -> (u32, u32, u32) {
        if let Some(fail) = self.fail.filter(|_| self.state == ERROR) {
            return (fail.line, fail.position, S_OK);
        }
        match (&self.node, self.on) {
            (Some(node), Some(i)) => (node.attributes[i].line, node.attributes[i].position, S_OK),
            (Some(node), None) => (node.line, node.position, S_OK),
            _ => (0, 0, if self.state == INITIAL { S_OK } else { S_FALSE }),
        }
    }

    fn depth(&self) -> u32 {
        self.node.as_ref().filter(|_| self.state != ERROR).map_or(0, |node| node.depth + u32::from(self.on.is_some()))
    }

    fn attributes(&self) -> usize {
        self.node.as_ref().map_or(0, |node| node.attributes.len())
    }

    fn set_property(&mut self, index: usize, value: i64) -> u32 {
        let value = match index {
            MULTI_LANGUAGE | XML_RESOLVER | MAX_ELEMENT_DEPTH | MAX_ENTITY_EXPANSION => value,
            CONFORMANCE_LEVEL if (0..=2).contains(&value) => value,
            RANDOM_ACCESS => i64::from(value != 0),
            DTD_PROCESSING if (0..=1).contains(&value) => value,
            READ_STATE => return E_ACCESSDENIED,
            _ => return E_INVALIDARG,
        };
        self.properties[index] = value;
        S_OK
    }
}

#[derive(Default)]
struct State {
    readers: BTreeMap<u64, Reader>,
    /// Reader inputs: references and the input.
    inputs: BTreeMap<u64, (u32, Input)>,
    vtables: [u64; 2],
}

fn with<R>(ctx: &ApiContext, f: impl FnOnce(&mut State) -> R) -> R {
    f(ctx.shared.borrow_mut().ext.get_mut::<State>())
}

fn reader<R>(ctx: &ApiContext, object: u64, f: impl FnOnce(&mut Reader) -> R) -> Option<R> {
    with(ctx, |state| state.readers.get_mut(&object).map(f))
}

fn guid_is(bytes: &[u8], text: &str) -> bool {
    bytes == guid_bytes(text).as_slice()
}

fn free(mem: &mut Mem, block: u64) {
    if let Ok(block) = u32::try_from(block) {
        if block != 0 {
            mem.ctx.shared.borrow_mut().heap.free(block);
        }
    }
}

/// An object of the reader's (`which` 0) or the input's (1) class.
fn object(mem: &mut Mem, which: usize) -> u64 {
    let ptr = mem.ptr;
    let mut table = with(mem.ctx, |state| state.vtables[which]);
    if table == 0 {
        let methods: &[(&str, usize)] = if which == 0 { &READER } else { &INPUT };
        table = mem.alloc(ptr * methods.len() as u32);
        for (slot, (name, _)) in methods.iter().enumerate() {
            let method = u64::from(mem.ctx.builtin_proc(name));
            mem.put_ptr(table + u64::from(ptr) * slot as u64, method);
        }
        with(mem.ctx, |state| state.vtables[which] = table);
    }
    let at = mem.alloc(ptr);
    mem.put_ptr(at, table);
    at
}

/// The stream `unknown` is, with a reference of our own.
fn stream_of(mem: &mut Mem, unknown: u64) -> Result<u64, u32> {
    // (One of these objects is no stream; its methods are not run to hear so.)
    if with(mem.ctx, |state| state.readers.contains_key(&unknown) || state.inputs.contains_key(&unknown)) {
        return Err(E_NOINTERFACE);
    }
    let scratch = mem.alloc(16 + mem.ptr);
    let mut found = Err(E_NOINTERFACE);
    for iid in [IID_SEQUENTIAL_STREAM, IID_STREAM] {
        mem.write(scratch, &guid_bytes(iid));
        mem.put_ptr(scratch + 16, 0);
        let hr = mem.call_method(unknown, 0, &[scratch, scratch + 16]) as u32;
        let stream = mem.ptr_at(scratch + 16);
        if hr == S_OK && stream != 0 {
            found = Ok(stream);
            break;
        }
    }
    free(mem, scratch);
    found
}

/// All the stream still has.
fn read_all(mem: &mut Mem, stream: u64) -> Result<Vec<u8>, u32> {
    let block = mem.alloc(CHUNK + 4);
    if block == 0 {
        return Err(E_OUTOFMEMORY);
    }
    let count = block + u64::from(CHUNK);
    let mut all = Vec::new();
    let result = loop {
        mem.put_u32(count, 0);
        // ISequentialStream::Read.
        let hr = mem.call_method(stream, 3, &[block, CHUNK.into(), count]) as u32;
        if (hr as i32) < 0 {
            break Err(hr);
        }
        let got = mem.u32(count).min(CHUNK);
        if got == 0 {
            break Ok(());
        }
        if all.len() + got as usize > MOST_BYTES || all.try_reserve(got as usize).is_err() {
            break Err(E_OUTOFMEMORY);
        }
        all.extend(mem.read(block, got as usize));
    };
    free(mem, block);
    result.map(|()| all)
}

fn forget_strings(mem: &mut Mem, this: u64) {
    let strings = reader(mem.ctx, this, |r| std::mem::take(&mut r.strings)).unwrap_or_default();
    for block in strings.into_values() {
        free(mem, block);
    }
}

fn set_input(mem: &mut Mem, this: u64, unknown: u64) -> u32 {
    let mut input = None;
    if unknown != 0 {
        input = match with(mem.ctx, |state| state.inputs.get(&unknown).map(|(_, input)| input.clone())) {
            Some(input) => {
                with(mem.ctx, |state| state.inputs.get_mut(&unknown).map(|(references, _)| *references += 1));
                Some(input)
            }
            None => match stream_of(mem, unknown) {
                Ok(stream) => Some(Input { stream, named: Named::No }),
                Err(error) => return error,
            },
        };
    }
    drop_input(mem, this);
    forget_strings(mem, this);
    // (A stream taken as it is is the one reference held; a reader input
    // holds its stream itself.)
    let held = match &input {
        Some(input) if with(mem.ctx, |state| state.inputs.contains_key(&unknown)) => (input.stream != 0).then_some(unknown),
        Some(input) => Some(input.stream),
        None => None,
    };
    reader(mem.ctx, this, |r| {
        r.held = held.unwrap_or(0);
        r.input = input;
        (r.parser, r.node, r.on, r.fail, r.state, r.chunked) = (None, None, None, None, INITIAL, 0);
    });
    S_OK
}

/// Lets go of the reader's input.
fn drop_input(mem: &mut Mem, this: u64) {
    let held = reader(mem.ctx, this, |r| {
        r.input = None;
        std::mem::take(&mut r.held)
    });
    match held {
        Some(0) | None => {}
        Some(held) if with(mem.ctx, |state| state.inputs.contains_key(&held)) => {
            release_input(mem, held);
        }
        Some(stream) => mem.release(stream),
    }
}

fn release_input(mem: &mut Mem, this: u64) -> u32 {
    let gone = with(mem.ctx, |state| {
        let (references, _) = state.inputs.get_mut(&this)?;
        *references -= 1;
        if *references > 0 {
            return Some((*references, 0));
        }
        state.inputs.remove(&this).map(|(_, input)| (0, input.stream))
    });
    let Some((left, stream)) = gone else { return 0 };
    if left == 0 {
        mem.release(stream);
        free(mem, this);
    }
    left
}

fn read(mem: &mut Mem, this: u64, out: u64) -> u32 {
    forget_strings(mem, this);
    // The document, at the first Read.
    let wanted = reader(mem.ctx, this, |r| r.input.clone().filter(|_| r.state == INITIAL && r.parser.is_none())).flatten();
    if let Some(input) = wanted {
        match read_all(mem, input.stream) {
            Ok(bytes) => {
                reader(mem.ctx, this, |r| r.parser = Some(decode::parser(&bytes, &input.named, r.limits())));
            }
            Err(error) => return error,
        }
    }
    let hr = reader(mem.ctx, this, Reader::step).unwrap_or(E_FAIL);
    if out != 0 {
        let kind = reader(mem.ctx, this, |r| r.node_type().0).unwrap_or(0);
        mem.put_u32(out, kind);
    }
    hr
}

/// Gives `text` through a getter's two out pointers.
fn give(mem: &mut Mem, this: u64, out: u64, length: u64, text: Vec<u16>) -> u32 {
    let mut block = reader(mem.ctx, this, |r| r.strings.get(&text).copied()).flatten().unwrap_or(0);
    if block == 0 {
        block = mem.alloc(2 * (text.len() as u32 + 1));
        if block == 0 {
            return E_OUTOFMEMORY;
        }
        let bytes: Vec<u8> = text.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        mem.write(block, &bytes);
        reader(mem.ctx, this, |r| r.strings.insert(text.clone(), block));
    }
    mem.put_ptr(out, block);
    if length != 0 {
        mem.put_u32(length, text.len() as u32);
    }
    S_OK
}

fn read_value_chunk(mem: &mut Mem, this: u64, buffer: u64, size: u32, count: u64) -> u32 {
    if buffer == 0 {
        return E_INVALIDARG;
    }
    let taken = reader(mem.ctx, this, |r| {
        let value = r.current().2;
        let from = r.chunked.min(value.len());
        let part = value[from..value.len().min(from + size as usize)].to_vec();
        let ended = from == value.len() && size > 0;
        r.chunked = from + part.len();
        (part, ended)
    });
    let Some((part, ended)) = taken else { return E_FAIL };
    let bytes: Vec<u8> = part.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    mem.write(buffer, &bytes);
    if count != 0 {
        mem.put_u32(count, part.len() as u32);
    }
    if ended { S_FALSE } else { S_OK }
}

/// An IXmlReader method (`a`: its arguments, `this` first).
fn method(mem: &mut Mem, name: &str, a: &[u64]) -> u32 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let this = arg(0);
    let ctx = mem.ctx;
    if reader(ctx, this, |_| ()).is_none() {
        return E_FAIL;
    }
    // A number through the one out pointer.
    let number = |mem: &mut Mem, out: u64, value: u32, hr: u32| {
        if out == 0 {
            return E_INVALIDARG;
        }
        mem.put_u32(out, value);
        hr
    };
    match name {
        "QueryInterface" => {
            let (iid, out) = (mem.read(arg(1), 16), arg(2));
            if out == 0 {
                return E_INVALIDARG;
            }
            let ours = guid_is(&iid, IID_UNKNOWN) || guid_is(&iid, IID_READER);
            mem.put_ptr(out, if ours { this } else { 0 });
            if ours {
                reader(ctx, this, |r| r.references += 1);
                S_OK
            } else {
                E_NOINTERFACE
            }
        }
        "AddRef" => reader(ctx, this, |r| {
            r.references += 1;
            r.references
        })
        .unwrap_or(0),
        "Release" => {
            let left = reader(ctx, this, |r| {
                r.references = r.references.saturating_sub(1);
                r.references
            })
            .unwrap_or(0);
            if left == 0 {
                drop_input(mem, this);
                forget_strings(mem, this);
                with(ctx, |state| state.readers.remove(&this));
                free(mem, this);
            }
            left
        }
        "SetInput" => set_input(mem, this, arg(1)),
        "GetProperty" => {
            let (index, out) = (arg(1) as u32 as usize, arg(2));
            let value = reader(ctx, this, |r| if index == READ_STATE { Some(i64::from(r.state)) } else { r.properties.get(index).copied() }).flatten();
            match value {
                Some(value) if out != 0 => {
                    mem.put_ptr(out, value as u64);
                    S_OK
                }
                _ => E_INVALIDARG,
            }
        }
        "SetProperty" => {
            let value = if mem.ptr == 8 { arg(2) as i64 } else { i64::from(arg(2) as i32) };
            reader(ctx, this, |r| r.set_property(arg(1) as u32 as usize, value)).unwrap_or(E_FAIL)
        }
        "Read" => read(mem, this, arg(1)),
        "GetNodeType" => {
            let (kind, hr) = reader(ctx, this, |r| r.node_type()).unwrap_or((0, E_FAIL));
            number(mem, arg(1), kind, hr)
        }
        "MoveToFirstAttribute" | "MoveToNextAttribute" => reader(ctx, this, |r| {
            let next = match r.on {
                Some(i) if name == "MoveToNextAttribute" => i + 1,
                _ => 0,
            };
            if next >= r.attributes() {
                return S_FALSE;
            }
            (r.on, r.chunked) = (Some(next), 0);
            S_OK
        })
        .unwrap_or(E_FAIL),
        "MoveToAttributeByName" => {
            let Some(local) = mem.wide(arg(1)) else { return E_INVALIDARG };
            let uri = mem.wide(arg(2)).unwrap_or_default();
            reader(ctx, this, |r| {
                let found = r.node.as_ref().and_then(|node| node.attributes.iter().position(|a| parse::split(&a.name).1 == local && a.uri == uri));
                match found {
                    Some(i) => {
                        (r.on, r.chunked) = (Some(i), 0);
                        S_OK
                    }
                    None => S_FALSE,
                }
            })
            .unwrap_or(E_FAIL)
        }
        "MoveToElement" => reader(ctx, this, |r| if r.on.take().is_some() { S_OK } else { S_FALSE }).unwrap_or(E_FAIL),
        "GetQualifiedName" | "GetNamespaceUri" | "GetLocalName" | "GetPrefix" | "GetValue" | "GetBaseUri" => {
            let (out, length) = (arg(1), arg(2));
            if out == 0 {
                return E_INVALIDARG;
            }
            let text = reader(ctx, this, |r| {
                let broken = r.fail.filter(|_| r.state == ERROR);
                let (qualified, uri, value) = r.current();
                Ok(match name {
                    "GetQualifiedName" => qualified.to_vec(),
                    "GetNamespaceUri" => uri.to_vec(),
                    "GetLocalName" => parse::split(qualified).1.to_vec(),
                    "GetPrefix" => parse::split(qualified).0.to_vec(),
                    "GetValue" => match broken {
                        Some(fail) => return Err(fail.code),
                        None => value[r.chunked.min(value.len())..].to_vec(),
                    },
                    _ => Vec::new(),
                })
            });
            match text {
                Some(Ok(text)) => give(mem, this, out, length, text),
                Some(Err(error)) => error,
                None => E_FAIL,
            }
        }
        "ReadValueChunk" => read_value_chunk(mem, this, arg(1), arg(2) as u32, arg(3)),
        "IsDefault" => reader(ctx, this, |r| {
            u32::from(r.on.and_then(|i| r.node.as_ref()?.attributes.get(i)).is_some_and(|a| a.default))
        })
        .unwrap_or(0),
        "IsEmptyElement" => reader(ctx, this, |r| u32::from(r.on.is_none() && r.node.as_ref().is_some_and(|node| node.empty))).unwrap_or(0),
        "GetLineNumber" | "GetLinePosition" => {
            let (line, position, hr) = reader(ctx, this, |r| r.place()).unwrap_or((0, 0, E_FAIL));
            number(mem, arg(1), if name == "GetLineNumber" { line } else { position }, hr)
        }
        "GetAttributeCount" => {
            let count = reader(ctx, this, |r| r.attributes() as u32).unwrap_or(0);
            number(mem, arg(1), count, S_OK)
        }
        "GetDepth" => {
            let depth = reader(ctx, this, |r| r.depth()).unwrap_or(0);
            number(mem, arg(1), depth, S_OK)
        }
        "IsEOF" => reader(ctx, this, |r| u32::from(r.state == END_OF_FILE)).unwrap_or(0),
        _ => E_FAIL,
    }
}

fn input_method(mem: &mut Mem, name: &str, a: &[u64]) -> u32 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let this = arg(0);
    let count = |mem: &mut Mem, by: u32| {
        with(mem.ctx, |state| {
            state.inputs.get_mut(&this).map(|(references, _)| {
                *references += by;
                *references
            })
        })
    };
    match name {
        "QueryInterface" => {
            let (iid, out) = (mem.read(arg(1), 16), arg(2));
            if out == 0 {
                return E_INVALIDARG;
            }
            let ours = guid_is(&iid, IID_UNKNOWN) && count(mem, 1).is_some();
            mem.put_ptr(out, if ours { this } else { 0 });
            if ours { S_OK } else { E_NOINTERFACE }
        }
        "AddRef" => count(mem, 1).unwrap_or(0),
        _ => release_input(mem, this),
    }
}

/// `CreateXmlReader(riid, &out, malloc)`.
fn create_reader(mem: &mut Mem, iid: u64, out: u64) -> u32 {
    if out == 0 || iid == 0 {
        return E_INVALIDARG;
    }
    mem.put_ptr(out, 0);
    let wanted = mem.read(iid, 16);
    if !guid_is(&wanted, IID_UNKNOWN) && !guid_is(&wanted, IID_READER) {
        return E_NOINTERFACE;
    }
    let at = object(mem, 0);
    if at == 0 {
        return E_OUTOFMEMORY;
    }
    with(mem.ctx, |state| state.readers.insert(at, Reader::new()));
    mem.put_ptr(out, at);
    S_OK
}

/// `CreateXmlReaderInputWithEncoding...(stream, malloc, encoding, hint,
/// baseUri, &out)`.
fn create_input(mem: &mut Mem, by_name: bool, a: &[u64]) -> u32 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let (unknown, out, hint) = (arg(0), arg(5), arg(3) as u32 != 0);
    if unknown == 0 || out == 0 {
        return E_INVALIDARG;
    }
    mem.put_ptr(out, 0);
    let named = match by_name {
        false => Named::CodePage(arg(2) as u32, hint),
        true => match mem.wide(arg(2)) {
            Some(name) => Named::Name(String::from_utf16_lossy(&name), hint),
            None => return E_INVALIDARG,
        },
    };
    let stream = match stream_of(mem, unknown) {
        Ok(stream) => stream,
        Err(error) => return error,
    };
    let at = object(mem, 1);
    if at == 0 {
        mem.release(stream);
        return E_OUTOFMEMORY;
    }
    with(mem.ctx, |state| state.inputs.insert(at, (1, Input { stream, named })));
    mem.put_ptr(out, at);
    S_OK
}

/// What a function or method gives.
fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> u32 {
    let mut mem = Mem::new(ctx, memory);
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    if let Some(name) = name.strip_prefix("XR_") {
        return method(&mut mem, name, a);
    }
    if let Some(name) = name.strip_prefix("XI_") {
        return input_method(&mut mem, name, a);
    }
    match name {
        "CreateXmlReader" => create_reader(&mut mem, arg(0), arg(1)),
        _ => create_input(&mut mem, name.ends_with("Name"), a),
    }
}

/// XmlLite.dll here, registered with the core.
pub struct XmlLite;

/// What `leaves` registers.
pub static DLL: XmlLite = XmlLite;

fn named<'a>(dll: &str, name: &'a ImportName) -> Option<(&'a str, usize)> {
    match name {
        ImportName::ByName(text) if dll.eq_ignore_ascii_case("xmllite.dll") => arg_count(text).map(|count| (text.as_str(), count)),
        _ => None,
    }
}

impl crate::win32::dlls::Dll for XmlLite {
    fn name(&self) -> &'static str {
        "xmllite"
    }

    fn order(&self) -> u8 {
        122
    }

    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        let methods = READER.iter().chain(&INPUT);
        entries.extend(methods.map(|(name, _)| ("xmllite.dll".to_owned(), (*name).to_owned())));
    }

    fn late32_arg_count(&self, dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        named(dll, name).map(|(_, count)| Some(count))
    }

    fn late32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let (name, count) = named(dll, name)?;
        // Whole again, where the call came from 64-bit code.
        let args = crate::win32::x64::whole_args(ctx, args);
        Some(Some(ApiOutcome::new(call(ctx, memory, name, &args), count)))
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        self.late32_arg_count(dll, name)
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let (name, count) = named(dll, name)?;
        Some(Some(ApiOutcome::wide(u64::from(call(ctx, memory, name, args)), count)))
    }

    fn reset_for_process(&self, shared: &mut crate::win32::SharedState) {
        shared.ext.reset::<State>();
    }
}

#[cfg(test)]
mod tests;
