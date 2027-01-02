//! The reader against what Windows gave `xmlkey2901.cpp`
//! (`testdata/xmlkey2901-windows.txt`): each kept document read through the
//! vtable by a 64-bit program with its memory above 4 GiB and by a 32-bit
//! one, from a stream of the program's own, and written down as the probe
//! wrote it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::rc::Rc;

use super::*;
use crate::win32::dlls::Dll;
use crate::win32::nt6::testing::{High, Sparse};

const WINDOWS: &str = include_str!("testdata/xmlkey2901-windows.txt");

/// The program's stream's vtable methods.
const QUERY: u64 = 0x6000_0000;
const ADD_REF: u64 = 0x6000_0010;
const RELEASE: u64 = 0x6000_0020;
const STREAM_READ: u64 = 0x6000_0030;

/// The program's memory, and its one stream.
struct Memory {
    bytes: Box<dyn GuestMemory>,
    stream: u64,
    data: Vec<u8>,
    at: usize,
    /// The most one Read gives.
    piece: usize,
    references: i32,
}

impl GuestMemory for Memory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes_at(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes_at(va, bytes)
    }
    fn ptr_size(&self) -> u32 {
        self.bytes.ptr_size()
    }
    fn call_guest_at(&mut self, function: u64, args: &[u64]) -> Option<u64> {
        assert_eq!(args[0], self.stream);
        Some(match function {
            QUERY => {
                self.references += 1;
                let bytes = self.stream.to_le_bytes();
                self.write_bytes_at(args[2], &bytes[..self.ptr_size() as usize]);
                0
            }
            ADD_REF | RELEASE => {
                self.references += if function == ADD_REF { 1 } else { -1 };
                self.references as u64
            }
            _ => {
                let n = (self.data.len() - self.at).min(args[2] as usize).min(self.piece);
                let part = self.data[self.at..self.at + n].to_vec();
                self.write_bytes_at(args[1], &part);
                self.write_bytes_at(args[3], &(n as u32).to_le_bytes());
                self.at += n;
                0
            }
        })
    }
}

struct Program {
    ctx: ApiContext,
    m: Memory,
    /// The program's own memory: above 4 GiB for a 64-bit one.
    base: u64,
}

impl Program {
    fn new(ptr: u32) -> Program {
        let (bytes, base): (Box<dyn GuestMemory>, u64) = match ptr {
            8 => (Box::new(High::new()), 0x3_0000_0000),
            _ => (Box::new(Sparse::new(ptr)), 0x4000),
        };
        let mut ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let procs: HashMap<String, u32> = READER.iter().chain(&INPUT).enumerate().map(|(i, (name, _))| ((*name).to_owned(), 0x7100_0000 + 4 * i as u32)).collect();
        ctx.builtin = Rc::new(procs);
        let mut m = Memory { bytes, stream: base + 0x100, data: Vec::new(), at: 0, piece: usize::MAX, references: 1 };
        let table = base + 0x200;
        m.write_bytes_at(m.stream, &table.to_le_bytes()[..ptr as usize]);
        for (slot, method) in [QUERY, ADD_REF, RELEASE, STREAM_READ].into_iter().enumerate() {
            m.write_bytes_at(table + u64::from(ptr) * slot as u64, &method.to_le_bytes()[..ptr as usize]);
        }
        Program { ctx, m, base }
    }

    fn wide(&self) -> bool {
        self.m.ptr_size() == 8
    }

    fn at(&self, offset: u64) -> u64 {
        self.base + 0x1000 + offset
    }

    fn u32_at(&mut self, at: u64) -> u32 {
        u32::from_le_bytes(self.m.read_bytes_at(at, 4).unwrap().try_into().unwrap())
    }

    fn ptr_at(&mut self, at: u64) -> u64 {
        let size = self.m.ptr_size() as usize;
        let mut bytes = [0; 8];
        bytes[..size].copy_from_slice(&self.m.read_bytes_at(at, size).unwrap());
        u64::from_le_bytes(bytes)
    }

    fn import(&mut self, name: &str, args: &[u64]) -> u32 {
        let import = ImportName::ByName(name.into());
        let outcome = if self.wide() {
            assert_eq!(DLL.arg_count64("xmllite.dll", &import), Some(Some(args.len())), "{name}");
            DLL.call64(&self.ctx, &mut self.m, "xmllite.dll", &import, args)
        } else {
            let args: Vec<u32> = args.iter().map(|&arg| arg as u32).collect();
            let outcome = DLL.late32_call(&self.ctx, &mut self.m, "XMLLITE.DLL", &import, &args);
            assert_eq!(outcome.as_ref().and_then(|o| o.as_ref()).map(|o| o.arg_count), Some(args.len()), "{name}");
            outcome
        };
        let outcome = outcome.flatten().expect(name);
        outcome.wide.map_or(outcome.value, |value| value as u32)
    }

    /// The method `name` of the object's vtable.
    fn method(&mut self, object: u64, name: &str, args: &[u64]) -> u32 {
        let table = self.ptr_at(object);
        let size = u64::from(self.m.ptr_size());
        let slot = READER.iter().position(|(known, _)| &known[3..] == name).unwrap_or_else(|| panic!("{name}"));
        let entry = self.ptr_at(table + size * slot as u64);
        assert_eq!(entry, u64::from(self.ctx.builtin_proc(READER[slot].0)), "{name}");
        let all: Vec<u64> = [object].iter().chain(args).copied().collect();
        self.import(READER[slot].0, &all)
    }

    fn put(&mut self, offset: u64, bytes: &[u8]) -> u64 {
        let at = self.at(offset);
        self.m.write_bytes_at(at, bytes).unwrap();
        at
    }

    fn put_wide(&mut self, offset: u64, text: &str) -> u64 {
        let bytes: Vec<u8> = text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect();
        self.put(offset, &bytes)
    }

    fn reader(&mut self) -> u64 {
        let iid = self.put(0x600, &guid_bytes(IID_READER));
        let out = self.at(0x620);
        assert_eq!(self.import("CreateXmlReader", &[iid, out, 0]), S_OK);
        self.ptr_at(out)
    }

    fn stream(&mut self, data: &[u8]) -> u64 {
        (self.m.data, self.m.at) = (data.to_vec(), 0);
        self.m.stream
    }

    /// A number a getter gives, and its HRESULT.
    fn number(&mut self, reader: u64, name: &str) -> (u32, u32) {
        let out = self.put(0, &[0xEE; 4]);
        let hr = self.method(reader, name, &[out]);
        (self.u32_at(out), hr)
    }

    /// The units a getter gives, or its HRESULT.
    fn text(&mut self, reader: u64, name: &str) -> Result<Vec<u16>, u32> {
        let (out, length) = (self.at(8), self.at(16));
        let hr = self.method(reader, name, &[out, length]);
        if hr != S_OK {
            return Err(hr);
        }
        let (at, count) = (self.ptr_at(out), self.u32_at(length) as usize);
        let bytes = self.m.read_bytes_at(at, 2 * count + 2).unwrap();
        assert_eq!(bytes[2 * count..], [0, 0]);
        Ok(bytes[..2 * count].chunks(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect())
    }

    fn string(&mut self, reader: u64, name: &str) -> String {
        String::from_utf16_lossy(&self.text(reader, name).unwrap())
    }

    /// The node or attribute the reader stands on, as the kept file writes it.
    fn shown(&mut self, reader: u64, attribute: bool) -> String {
        let uri = self.text(reader, "GetNamespaceUri").unwrap();
        let uri = escape(&uri).replace("http://www.w3.org/2000/xmlns/", "XMLNS").replace("http://www.w3.org/XML/1998/namespace", "XML");
        let name = self.text(reader, "GetQualifiedName").unwrap();
        let local = self.text(reader, "GetLocalName").unwrap();
        let prefix = self.text(reader, "GetPrefix").unwrap();
        assert_eq!(parse::split(&name), (&prefix[..], &local[..]));
        let mut text = if uri.is_empty() { String::new() } else { format!("{{{uri}}}") };
        text += &escape(&name);
        match self.text(reader, "GetValue") {
            Ok(value) if value.is_empty() => {}
            Ok(value) => {
                text.push('=');
                text += &escape(&value);
            }
            Err(error) => text += &format!("=!{error:08x}"),
        }
        let is_default = self.method(reader, "IsDefault", &[]) != 0;
        if attribute {
            if is_default {
                text += " default";
            }
        } else {
            assert!(!is_default);
            if self.method(reader, "IsEmptyElement", &[]) != 0 {
                text += " /";
            }
        }
        text
    }

    fn line_of_the_node(&mut self, reader: u64, attribute: bool) -> String {
        let (kind, hr) = self.number(reader, "GetNodeType");
        assert_eq!(hr, S_OK);
        assert_eq!(kind == parse::ATTRIBUTE, attribute);
        let depth = self.number(reader, "GetDepth").0;
        let (line, position) = (self.number(reader, "GetLineNumber").0, self.number(reader, "GetLinePosition").0);
        let shown = self.shown(reader, attribute);
        let first = if attribute { "@".to_owned() } else { kind.to_string() };
        format!("{first} {depth} {line}:{position} {shown}")
    }

    /// The whole of what the reader gives from its input on.
    fn walk(&mut self, reader: u64) -> Vec<String> {
        let mut lines = Vec::new();
        for _ in 0..100 {
            let kind = self.put(32, &[0xEE; 4]);
            let hr = self.method(reader, "Read", &[kind]);
            let kind = self.u32_at(kind);
            if hr == S_FALSE {
                assert_eq!(kind, 0);
                assert_eq!(self.method(reader, "IsEOF", &[]), 1);
                assert_eq!(self.number(reader, "GetNodeType").1, S_FALSE);
                assert_eq!(self.number(reader, "GetLineNumber"), (0, S_FALSE));
                lines.push("eof".to_owned());
                return lines;
            }
            if hr != S_OK {
                assert_eq!(kind, 0, "{lines:?}");
                let (line, position) = (self.number(reader, "GetLineNumber").0, self.number(reader, "GetLinePosition").0);
                assert_eq!(self.text(reader, "GetValue"), Err(hr));
                // Once wrong, the same again.
                assert_eq!(self.method(reader, "Read", &[0]), hr);
                lines.push(format!("! {hr:08x} {line}:{position}"));
                return lines;
            }
            lines.push(self.line_of_the_node(reader, false));
            if matches!(kind, parse::ELEMENT | parse::DECLARATION | parse::DOCTYPE) {
                let mut hr = self.method(reader, "MoveToFirstAttribute", &[]);
                let mut seen = 0;
                while hr == S_OK {
                    lines.push(self.line_of_the_node(reader, true));
                    seen += 1;
                    hr = self.method(reader, "MoveToNextAttribute", &[]);
                }
                assert_eq!(hr, S_FALSE);
                assert_eq!(self.number(reader, "GetAttributeCount").0, seen);
                assert_eq!(self.method(reader, "MoveToElement", &[]), u32::from(seen == 0));
            }
        }
        panic!("no end: {lines:?}");
    }
}

/// As the probe escapes text.
fn escape(units: &[u16]) -> String {
    units
        .iter()
        .map(|&unit| match unit {
            10 => "\\n".to_owned(),
            13 => "\\r".to_owned(),
            9 => "\\t".to_owned(),
            92 => "\\\\".to_owned(),
            32..=126 if unit != u16::from(b'|') => char::from(unit as u8).to_string(),
            _ => format!("\\u{unit:04x}"),
        })
        .collect()
}

/// A document as the kept file writes it.
fn unescape(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        out.push(match bytes.next().unwrap() {
            b'n' => 10,
            b'r' => 13,
            b't' => 9,
            b'x' => {
                let hex = [bytes.next().unwrap(), bytes.next().unwrap()];
                u8::from_str_radix(std::str::from_utf8(&hex).unwrap(), 16).unwrap()
            }
            other => other,
        });
    }
    out
}

struct Case<'a> {
    name: &'a str,
    options: Vec<(&'a str, &'a str)>,
    input: Vec<u8>,
    expected: Vec<&'a str>,
}

fn cases() -> Vec<Case<'static>> {
    let mut cases: Vec<Case> = Vec::new();
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#') && !line.starts_with("levels")) {
        if let Some(head) = line.strip_prefix("case ") {
            let mut words = head.split(' ');
            let name = words.next().unwrap();
            let options = words.map(|word| word.split_once('=').unwrap()).collect();
            cases.push(Case { name, options, input: Vec::new(), expected: Vec::new() });
        } else if let Some(input) = line.strip_prefix("< ") {
            cases.last_mut().unwrap().input = unescape(input);
        } else {
            cases.last_mut().unwrap().expected.push(line);
        }
    }
    cases
}

fn read_as(p: &mut Program, case: &Case) -> Vec<String> {
    let option = |key: &str| case.options.iter().find(|(known, _)| *known == key).map(|&(_, value)| value);
    let reader = p.reader();
    if let Some(dtd) = option("dtd") {
        assert_eq!(p.method(reader, "SetProperty", &[DTD_PROCESSING as u64, dtd.parse().unwrap()]), S_OK);
    }
    if let Some(depth) = option("depth") {
        assert_eq!(p.method(reader, "SetProperty", &[MAX_ELEMENT_DEPTH as u64, depth.parse().unwrap()]), S_OK);
    }
    let mut input = p.stream(&case.input);
    let (hint, out) = (u64::from(option("hint").is_some()), p.at(0x640));
    if let Some(page) = option("cp") {
        assert_eq!(p.import("CreateXmlReaderInputWithEncodingCodePage", &[input, 0, page.parse().unwrap(), hint, 0, out]), S_OK);
        input = p.ptr_at(out);
    } else if let Some(name) = option("enc") {
        let name = p.put_wide(0x660, name);
        assert_eq!(p.import("CreateXmlReaderInputWithEncodingName", &[input, 0, name, hint, 0, out]), S_OK);
        input = p.ptr_at(out);
    }
    assert_eq!(p.method(reader, "SetInput", &[input]), S_OK);
    let lines = p.walk(reader);
    assert_eq!(p.method(reader, "Release", &[]), 0);
    lines
}

#[test]
fn documents_read_as_on_windows() {
    let cases = cases();
    assert!(cases.len() > 130, "{}", cases.len());
    let mut wrong = String::new();
    for ptr in [4, 8] {
        for case in &cases {
            let mut p = Program::new(ptr);
            let got = read_as(&mut p, case);
            if got != case.expected {
                wrong += &format!("{} ({ptr}): {got:?}\n   not {:?}\n", case.name, case.expected);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

#[test]
fn a_document_in_small_pieces_is_the_same_and_the_stream_is_let_go() {
    let case = &cases()[0];
    let mut p = Program::new(8);
    p.m.piece = 3;
    assert_eq!(read_as(&mut p, case), case.expected);
    // A reference of the reader input and of the reader, each given back.
    assert_eq!(p.m.references, 1);
    let case = cases().into_iter().find(|case| case.name == "cp1200").unwrap();
    assert_eq!(read_as(&mut p, &case), case.expected);
    assert_eq!(p.m.references, 2, "the program's own release of the input object is what lets the stream go");
}

#[test]
fn elements_nest_256_deep() {
    for line in WINDOWS.lines().filter_map(|line| line.strip_prefix("levels ")) {
        let words: Vec<&str> = line.split(' ').collect();
        let levels: usize = words[0].parse().unwrap();
        let document = "<a>".repeat(levels) + &"</a>".repeat(levels);
        let mut p = Program::new(4);
        let reader = p.reader();
        let stream = p.stream(document.as_bytes());
        p.method(reader, "SetInput", &[stream]);
        let mut nodes = 0;
        let mut hr = p.method(reader, "Read", &[0]);
        while hr == S_OK && nodes < 1000 {
            nodes += 1;
            hr = p.method(reader, "Read", &[0]);
        }
        let at = format!("at={}:{}", p.number(reader, "GetLineNumber").0, p.number(reader, "GetLinePosition").0);
        assert_eq!(format!("{hr:08x} nodes={nodes} {at}"), words[1..].join(" "), "{levels}");
    }
}

#[test]
fn entities_are_bounded_by_max_entity_expansion() {
    // (The probe's `expansion|` lines.)
    let document = b"<!DOCTYPE a [<!ENTITY e \"123456\"><!ENTITY f \"&e;&e;\">]><a b=\"&f;\">&f;</a>";
    for (limit, hr, nodes) in [(1, parse::MAX_EXPANSION, 1), (2, parse::MAX_EXPANSION, 1), (3, parse::MAX_EXPANSION, 2), (4, parse::MAX_EXPANSION, 2), (17, S_FALSE, 4), (30, S_FALSE, 4)] {
        let mut p = Program::new(4);
        let reader = p.reader();
        p.method(reader, "SetProperty", &[DTD_PROCESSING as u64, 1]);
        p.method(reader, "SetProperty", &[MAX_ENTITY_EXPANSION as u64, limit]);
        let stream = p.stream(document);
        p.method(reader, "SetInput", &[stream]);
        let mut read = 0;
        let mut got = p.method(reader, "Read", &[0]);
        while got == S_OK && read < 10 {
            read += 1;
            got = p.method(reader, "Read", &[0]);
        }
        assert_eq!((got, read), (hr, nodes), "{limit}");
    }
    // Whatever the program allows, a billion laughs ends.
    let mut laughs = String::from("<!DOCTYPE a [<!ENTITY a0 \"0123456789\">");
    for i in 1..10 {
        laughs += &format!("<!ENTITY a{i} \"{}\">", format!("&a{};", i - 1).repeat(10));
    }
    laughs += "]><a b=\"&a9;\"/>";
    let mut p = Program::new(8);
    let reader = p.reader();
    p.method(reader, "SetProperty", &[DTD_PROCESSING as u64, 1]);
    p.method(reader, "SetProperty", &[MAX_ENTITY_EXPANSION as u64, 0]);
    let stream = p.stream(laughs.as_bytes());
    p.method(reader, "SetInput", &[stream]);
    assert_eq!(p.method(reader, "Read", &[0]), S_OK);
    assert_eq!(p.method(reader, "Read", &[0]), parse::MAX_EXPANSION);
}

#[test]
fn the_properties_are_those_of_windows() {
    for ptr in [4, 8] {
        let mut p = Program::new(ptr);
        let reader = p.reader();
        let get = |p: &mut Program, index: u64| {
            let out = p.put(0, &[0; 8]);
            assert_eq!(p.method(reader, "GetProperty", &[index, out]), S_OK, "{index}");
            p.ptr_at(out)
        };
        let start: Vec<u64> = (0..8).map(|i| get(&mut p, i)).collect();
        assert_eq!(start, [0, 2, 0, 0, 0, 4, 256, 100_000]);
        let minus = if ptr == 8 { u64::MAX } else { 0xFFFF_FFFF };
        // setproperty|index|value|HRESULT|then held
        for (index, value, hr, held) in [
            (1, 0, S_OK, 0),
            (1, 2, S_OK, 2),
            (1, 100, E_INVALIDARG, 2),
            (1, minus, E_INVALIDARG, 2),
            (2, 2, S_OK, 1),
            (2, minus, S_OK, 1),
            (2, 0, S_OK, 0),
            (4, 1, S_OK, 1),
            (4, 2, E_INVALIDARG, 1),
            (5, 0, E_ACCESSDENIED, 4),
            (6, 100, S_OK, 100),
            (6, minus, S_OK, minus),
            (7, 0, S_OK, 0),
        ] {
            assert_eq!(p.method(reader, "SetProperty", &[index, value]), hr, "{index} {value}");
            assert_eq!(get(&mut p, index), held, "{index} {value}");
        }
        assert_eq!(p.method(reader, "GetProperty", &[DTD_PROCESSING as u64, 0]), E_INVALIDARG);
    }
}

#[test]
fn the_functions_and_methods_answer_as_on_windows() {
    for ptr in [4, 8] {
        let mut p = Program::new(ptr);
        // create|..: any interface of the reader's, else nothing.
        let (iid, out) = (p.put(0x680, &guid_bytes(IID_STREAM)), p.at(0x620));
        p.put(0x620, &[1; 8]);
        assert_eq!(p.import("CreateXmlReader", &[iid, out, 0]), E_NOINTERFACE);
        assert_eq!(p.ptr_at(out), 0);
        assert_eq!(p.import("CreateXmlReader", &[iid, 0, 0]), E_INVALIDARG);
        let reader = p.reader();
        assert_eq!(p.method(reader, "QueryInterface", &[iid, out]), E_NOINTERFACE);
        let unknown = p.put(0x600, &guid_bytes(IID_UNKNOWN));
        assert_eq!(p.method(reader, "QueryInterface", &[unknown, out]), S_OK);
        assert_eq!((p.ptr_at(out), p.method(reader, "Release", &[])), (reader, 1));

        // Fresh: closed, nothing to stand on.
        assert_eq!(p.number(reader, "GetNodeType"), (0, S_FALSE));
        assert_eq!(p.number(reader, "GetLineNumber"), (0, S_FALSE));
        assert_eq!(p.number(reader, "GetDepth"), (0, S_OK));
        assert_eq!(p.string(reader, "GetQualifiedName"), "");
        assert_eq!(p.method(reader, "Read", &[0]), E_FAIL);
        for name in ["MoveToFirstAttribute", "MoveToNextAttribute", "MoveToElement"] {
            assert_eq!(p.method(reader, name, &[]), S_FALSE, "{name}");
        }
        assert_eq!(p.method(reader, "SetInput", &[reader]), E_NOINTERFACE);
        assert_eq!(p.method(reader, "SetInput", &[0]), S_OK);

        let stream = p.stream(br#"<a xmlns:p="u" b="12" p:c="345"><d>hello world</d></a>"#);
        assert_eq!(p.method(reader, "SetInput", &[stream]), S_OK);
        assert_eq!(p.number(reader, "GetNodeType"), (0, S_OK));
        assert_eq!(p.number(reader, "GetLineNumber"), (0, S_OK));
        assert_eq!(p.method(reader, "Read", &[0]), S_OK);
        assert_eq!(p.method(reader, "MoveToFirstAttribute", &[]), S_OK);
        assert_eq!(p.string(reader, "GetQualifiedName"), "xmlns:p");
        let (b, c, u, empty, zz) = (p.put_wide(0x700, "b"), p.put_wide(0x710, "c"), p.put_wide(0x720, "u"), p.put_wide(0x730, ""), p.put_wide(0x740, "zz"));
        for (name, namespace, hr, then) in [(b, 0, S_OK, "b"), (b, empty, S_OK, "b"), (c, 0, S_FALSE, "b"), (c, u, S_OK, "p:c"), (zz, 0, S_FALSE, "p:c")] {
            assert_eq!(p.method(reader, "MoveToAttributeByName", &[name, namespace]), hr);
            assert_eq!(p.string(reader, "GetQualifiedName"), then);
        }
        assert_eq!(p.method(reader, "MoveToAttributeByName", &[0, 0]), E_INVALIDARG);
        assert_eq!(p.method(reader, "MoveToElement", &[]), S_OK);
        assert_eq!(p.method(reader, "MoveToElement", &[]), S_FALSE);
        assert_eq!(p.method(reader, "MoveToNextAttribute", &[]), S_OK);
        assert_eq!(p.string(reader, "GetQualifiedName"), "xmlns:p");
        assert_eq!(p.string(reader, "GetBaseUri"), "");
        assert_eq!(p.method(reader, "IsDefault", &[]), 0);
        // A string without its length; no pointer at all.
        let at = p.at(8);
        assert_eq!(p.method(reader, "GetLocalName", &[at, 0]), S_OK);
        assert_eq!(p.method(reader, "GetLocalName", &[0, 0]), E_INVALIDARG);
        for name in ["GetNodeType", "GetLineNumber", "GetLinePosition", "GetDepth", "GetAttributeCount"] {
            assert_eq!(p.method(reader, name, &[0]), E_INVALIDARG, "{name}");
        }

        // chunk|size|HRESULT|read|units
        p.method(reader, "Read", &[0]);
        p.method(reader, "Read", &[0]);
        let (buffer, count) = (p.at(0x800), p.at(0x900));
        for (size, hr, text) in [(4, S_OK, "hell"), (0, S_OK, ""), (1, S_OK, "o"), (20, S_OK, " world"), (4, S_FALSE, ""), (4, S_FALSE, "")] {
            assert_eq!(p.method(reader, "ReadValueChunk", &[buffer, size, count]), hr, "{size}");
            assert_eq!(p.u32_at(count) as usize, text.len());
            let bytes = p.m.read_bytes_at(buffer, 2 * text.len()).unwrap();
            assert_eq!(bytes, text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
        }
        assert_eq!(p.string(reader, "GetValue"), "");

        // Another input, in the middle and after the end.
        for _ in 0..2 {
            let stream = p.stream(b"<z/>");
            assert_eq!(p.method(reader, "SetInput", &[stream]), S_OK);
            assert_eq!(p.walk(reader), ["1 0 1:2 z /", "eof"]);
        }
        assert_eq!(p.method(reader, "Release", &[]), 0);
        assert_eq!(p.m.references, 1, "every reference to the stream given back");
    }
}

fn walk_dtd(document: &str) -> Vec<String> {
    let mut p = Program::new(8);
    let reader = p.reader();
    assert_eq!(p.method(reader, "SetProperty", &[DTD_PROCESSING as u64, 1]), S_OK);
    let stream = p.stream(document.as_bytes());
    assert_eq!(p.method(reader, "SetInput", &[stream]), S_OK);
    let lines = p.walk(reader);
    assert_eq!(p.method(reader, "Release", &[]), 0);
    lines
}

#[test]
fn dtd_markup_entities_expand_nodes_and_enforce_entity_boundaries() {
    // Nested markup entities, attributes, namespaces, comments, CDATA, PIs,
    // character-ref markup (`&#60;`) vs literal predefined (`&lt;`), and text coalescing.
    let doc = concat!(
        "<!DOCTYPE root [",
        "<!ENTITY inner \"<p:c xmlns:p='urn:p' p:k='1'/>\">",
        "<!ENTITY mid \"pre<b>&inner;<!--cm--><![CDATA[cd]]><?pi v?>&#60;empty/&#62;&lt;tag&gt;</b>post\">",
        "]><root>a&mid;z</root>",
    );
    let got = walk_dtd(doc);
    assert_eq!(
        &got[1..],
        &[
            "1 0 1:163 root",
            "3 1 1:168 =apre",
            "1 1 1:83 b",
            "1 2 1:34 {urn:p}p:c /",
            "@ 3 1:38 {XMLNS}xmlns:p=urn:p",
            "@ 3 1:54 {urn:p}p:k=1",
            "8 2 1:96 =cm",
            "4 2 1:110 =cd",
            "7 2 1:117 pi=v",
            "1 2 1:128 empty /",
            "3 2 1:139 =<tag>",
            "15 2 1:152 b",
            "3 1 1:154 =postz",
            "15 1 1:177 root",
            "eof",
        ]
    );

    // Well-formedness across entity boundaries: elements, tags, comments, CDATA, PIs
    // and references cannot start in an entity and close outside (or vice versa).
    for (bad, code) in [
        ("<!DOCTYPE a [<!ENTITY e \"<b>\">]><a>&e;</b></a>", parse::INPUT_END),
        ("<!DOCTYPE a [<!ENTITY e \"<b>x\">]><a>&e;</b></a>", parse::INPUT_END),
        ("<!DOCTYPE a [<!ENTITY e \"</b>\">]><a><b>&e;</a>", parse::ELEMENT_MATCH),
        ("<!DOCTYPE a [<!ENTITY e \"<b\">]><a>&e;/></a>", parse::BAD_START),
        ("<!DOCTYPE a [<!ENTITY e \"<b k='1'\">]><a>&e;/></a>", parse::INPUT_END),
        ("<!DOCTYPE a [<!ENTITY e \"<!-- x\">]><a>&e; --></a>", parse::BAD_COMMENT),
        ("<!DOCTYPE a [<!ENTITY e \"<![CDATA[x\">]><a>&e;]]></a>", parse::CDATA_OPEN),
        ("<!DOCTYPE a [<!ENTITY e \"<?p x\">]><a>&e;?></a>", parse::BAD_PI),
        ("<!DOCTYPE a [<!ENTITY e \"&amp\">]><a>&e;;</a>", parse::SEMICOLON),
        ("<!DOCTYPE a [<!ENTITY e \"<b></b>\">]><a x=\"&e;\"/>", parse::LESS_THAN),
        ("<!DOCTYPE a [<!ENTITY f \"&e;\"><!ENTITY e \"<b x='&f;'/>\">]><a>&e;</a>", parse::RECURSION),
    ] {
        let lines = walk_dtd(bad);
        let last = lines.last().unwrap();
        assert!(last.starts_with(&format!("! {code:08x} ")), "{bad} -> {lines:?}");
    }

    // `&lt;` inside an entity is still allowed in attribute values (`<` literal is not).
    let lines = walk_dtd("<!DOCTYPE a [<!ENTITY e \"&lt;\">]><a x=\"&e;\"/>");
    assert_eq!(&lines[1..], &["1 0 1:35 a /", "@ 1 1:37 x=<", "eof"]);

    // MaxElementDepth counts elements expanded from entities too.
    let mut p = Program::new(8);
    let reader = p.reader();
    p.method(reader, "SetProperty", &[DTD_PROCESSING as u64, 1]);
    p.method(reader, "SetProperty", &[MAX_ELEMENT_DEPTH as u64, 2]);
    let stream = p.stream(b"<!DOCTYPE a [<!ENTITY e \"<b><c/></b>\">]><a>&e;</a>");
    p.method(reader, "SetInput", &[stream]);
    let lines = p.walk(reader);
    assert!(lines.last().unwrap().starts_with(&format!("! {:08x} ", parse::MAX_DEPTH)), "{lines:?}");
    p.method(reader, "Release", &[]);
}

#[test]
fn attlist_defaults_and_non_cdata_normalization() {
    // All tokenized/enumerated types normalize #x20; CDATA preserves spaces;
    // character refs &#9;/&#10; survive non-CDATA trimming while &#32; and literal whitespace collapse;
    // first ATTLIST declaration for an (element, attribute) wins; multiple ATTLISTs merge.
    let doc = concat!(
        "<!DOCTYPE root [",
        "<!ENTITY sp \"  one\t\ntwo  \">",
        "<!NOTATION n1 SYSTEM 'n1'><!NOTATION n2 SYSTEM 'n2'>",
        "<!ATTLIST root",
        "  cd CDATA '  keep  '",
        "  id ID #IMPLIED",
        "  idr IDREF #IMPLIED",
        "  idrs IDREFS '  a   b  '",
        "  ent ENTITY #IMPLIED",
        "  ents ENTITIES #IMPLIED",
        "  nmt NMTOKEN #REQUIRED",
        "  nmts NMTOKENS '&sp;'",
        "  not NOTATION ( n1 | n2 ) ' n1 '",
        "  en ( 0 | 1 | yes-no ) #FIXED '  yes-no  '",
        "  tab NMTOKENS ' &#9; x &#10; '",
        "  cd NMTOKEN 'ignored-second'",
        "  id CDATA 'ignored-default'",
        ">",
        "<!ATTLIST root extra CDATA 'from-second-attlist' cd CDATA 'ignored-third'>",
        "]><root id='  myid  ' idr='\t r1 \n' ent='  e1  ' ents='  e1 \n\t e2  ' nmt='  tok  ' tab=' &#9;  x   y &#10; '/>",
    );
    let got = walk_dtd(doc);
    assert_eq!(
        &got[1..],
        &[
            "1 0 2:488 root /",
            "@ 1 2:493 id=myid",
            "@ 1 2:507 idr=r1",
            "@ 1 3:3 ent=e1",
            "@ 1 3:16 ents=e1 e2",
            "@ 1 4:9 nmt=tok",
            "@ 1 4:23 tab=\\t x y \\n",
            "@ 1 2:76 cd=  keep   default",
            "@ 1 2:133 idrs=a b default",
            "@ 1 2:226 nmts=one two default",
            "@ 1 2:248 not=n1 default",
            "@ 1 2:281 en=yes-no default",
            "@ 1 2:426 extra=from-second-attlist default",
            "eof",
        ]
    );

    // Explicit attribute overrides ATTLIST default (`IsDefault() == 0`), and
    // `MoveToAttributeByName` finds defaulted attributes including namespaced ones.
    let ns_doc = concat!(
        "<!DOCTYPE p:a [",
        "<!ATTLIST p:a",
        "  xmlns:p CDATA #FIXED 'urn:p'",
        "  d CDATA 'def'",
        "  o CDATA 'orig'",
        "  p:k NMTOKEN '  val  '",
        "  xml:space (default|preserve) 'preserve'>",
        "]><p:a o='explicit'/>",
    );
    let mut p = Program::new(8);
    let reader = p.reader();
    p.method(reader, "SetProperty", &[DTD_PROCESSING as u64, 1]);
    let stream = p.stream(ns_doc.as_bytes());
    p.method(reader, "SetInput", &[stream]);
    assert_eq!(p.method(reader, "Read", &[0]), S_OK); // DOCTYPE
    assert_eq!(p.method(reader, "Read", &[0]), S_OK); // <p:a>
    assert_eq!(p.string(reader, "GetNamespaceUri"), "urn:p");
    assert_eq!(p.number(reader, "GetAttributeCount"), (5, S_OK));
    assert_eq!(p.method(reader, "IsDefault", &[]), 0);

    let (o_w, d_w, k_w, sp_w, urn_p, xml_ns) = (
        p.put_wide(0x700, "o"),
        p.put_wide(0x710, "d"),
        p.put_wide(0x720, "k"),
        p.put_wide(0x730, "space"),
        p.put_wide(0x740, "urn:p"),
        p.put_wide(0x760, "http://www.w3.org/XML/1998/namespace"),
    );
    assert_eq!(p.method(reader, "MoveToAttributeByName", &[o_w, 0]), S_OK);
    assert_eq!((p.string(reader, "GetValue"), p.method(reader, "IsDefault", &[])), ("explicit".into(), 0));

    assert_eq!(p.method(reader, "MoveToAttributeByName", &[d_w, 0]), S_OK);
    assert_eq!((p.string(reader, "GetValue"), p.method(reader, "IsDefault", &[])), ("def".into(), 1));

    assert_eq!(p.method(reader, "MoveToAttributeByName", &[k_w, urn_p]), S_OK);
    assert_eq!(p.string(reader, "GetQualifiedName"), "p:k");
    assert_eq!(p.string(reader, "GetPrefix"), "p");
    assert_eq!(p.string(reader, "GetLocalName"), "k");
    assert_eq!((p.string(reader, "GetValue"), p.method(reader, "IsDefault", &[])), ("val".into(), 1));

    assert_eq!(p.method(reader, "MoveToAttributeByName", &[sp_w, xml_ns]), S_OK);
    assert_eq!((p.string(reader, "GetValue"), p.method(reader, "IsDefault", &[])), ("preserve".into(), 1));

    assert_eq!(p.method(reader, "MoveToElement", &[]), S_OK);
    assert_eq!(p.method(reader, "IsDefault", &[]), 0);
    p.method(reader, "Release", &[]);

    // ATTLIST via parameter entity, empty ATTLIST, first-declaration-wins across %pe;,
    // and ATTLIST defaults/normalization applied to elements expanded from markup entities.
    let pe_doc = concat!(
        "<!DOCTYPE a [<!ATTLIST a>",
        "<!ENTITY % p \"<!ATTLIST b k NMTOKEN '  first  ' m CDATA 'def'>\"> %p;",
        "<!ATTLIST b k CDATA '  second  '>",
        "<!ENTITY item \"<b m='  explicit  '/>\">",
        "]><a>&item;</a>",
    );
    let got = walk_dtd(pe_doc);
    assert_eq!(
        &got[1..],
        &[
            "1 0 1:168 a",
            "1 1 1:143 b /",
            "@ 2 1:145 m=  explicit  ",
            "@ 2 1:52 k=first default",
            "15 1 1:178 a",
            "eof",
        ]
    );

    // Malformed ATTLIST declarations fail.
    for (bad, code) in [
        ("<!DOCTYPE a [<!ATTLIST a k BOGUS '1'>]><a/>", parse::SYNTAX),
        ("<!DOCTYPE a [<!ATTLIST a k CDATA #BOGUS>]><a/>", parse::SYNTAX),
        ("<!DOCTYPE a [<!ATTLIST a k (x|y 'x'>]><a/>", parse::SYNTAX),
        ("<!DOCTYPE a [<!ATTLIST a k CDATA '<'>]><a/>", parse::LESS_THAN),
    ] {
        let lines = walk_dtd(bad);
        assert!(lines.last().unwrap().starts_with(&format!("! {code:08x} ")), "{bad} -> {lines:?}");
    }

    // DtdProcessing_Prohibit (0, default): DTD with ATTLIST is refused, and
    // without a DTD attributes are treated as CDATA (no trimming, IsDefault == 0).
    let mut p = Program::new(8);
    let reader = p.reader();
    let s = p.stream(b"<!DOCTYPE a [<!ATTLIST a d CDATA 'dv'>]><a/>");
    p.method(reader, "SetInput", &[s]);
    assert_eq!(p.walk(reader), [format!("! {:08x} 1:3", parse::DTD_PROHIBITED)]);
    let s = p.stream(b"<a n='  x  '/>");
    p.method(reader, "SetInput", &[s]);
    assert_eq!(p.walk(reader), ["1 0 1:2 a /", "@ 1 1:4 n=  x  ", "eof"]);
    p.method(reader, "Release", &[]);
}
