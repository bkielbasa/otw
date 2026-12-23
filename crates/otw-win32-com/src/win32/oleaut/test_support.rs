//! What the OLEAUT32 tests share: guest memory that has XMM registers,
//! threads and the probe's counted objects (sa1609.c's IUnknown and
//! IRecordInfo, whose calls it logs), and the probe's way of writing
//! values.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::rc::Rc;

use super::abi::{Mem, Raw};
use super::value::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

/// The probe's IUnknown: its object, vtable and methods' addresses.
pub const UNK: u64 = 0x0E00;
pub const UNK_VTBL: u64 = 0x0E10;
pub const UNK_CODE: u64 = 0x0F00;
/// The probe's IRecordInfo.
pub const REC: u64 = 0x0E40;
pub const REC_VTBL: u64 = 0x0E50;
pub const REC_CODE: u64 = 0x0F40;
/// Where OTW's own methods are "loaded" (`ctx.builtin`).
const BUILTIN: u32 = 0x0010_0000;

/// Memory of a 32- or 64-bit process with the probe's objects in it.
pub struct Probe<'a> {
    pub memory: Sparse,
    pub ctx: &'a ApiContext,
    pub xmm: [u64; 4],
    pub thread: u32,
    pub unk_refs: i64,
    pub rec_refs: i64,
    pub log: Vec<&'static str>,
    /// More guest code a test brings (its objects' methods): asked first,
    /// with the call's address and arguments.
    pub hook: Option<Hook<'a>>,
    names: HashMap<u32, String>,
}

/// A test's guest code: an answer for the methods it knows.
pub type Hook<'a> = Box<dyn FnMut(&ApiContext, &mut Sparse, u64, &[u64]) -> Option<u64> + 'a>;

impl<'a> Probe<'a> {
    pub fn new(ctx: &'a ApiContext, ptr: u32) -> Probe<'a> {
        let names: HashMap<u32, String> = ctx.builtin.iter().map(|(name, &at)| (at, name.clone())).collect();
        let mut probe = Probe { memory: Sparse::new(ptr), ctx, xmm: [0; 4], thread: 1, unk_refs: 1, rec_refs: 1, log: Vec::new(), hook: None, names };
        let p = u64::from(ptr);
        let mut mem = Mem::new(ctx, &mut probe.memory);
        mem.put_ptr(UNK, UNK_VTBL);
        for i in 0..3 {
            mem.put_ptr(UNK_VTBL + i * p, UNK_CODE + i);
        }
        mem.put_ptr(REC, REC_VTBL);
        for i in 0..19 {
            mem.put_ptr(REC_VTBL + i * p, REC_CODE + i);
        }
        probe
    }

    pub fn mem(&mut self) -> Mem<'_> {
        let ctx = self.ctx;
        Mem::new(ctx, self)
    }

    /// The probe's log since the last look, as it prints it.
    pub fn take_log(&mut self) -> String {
        let text = if self.log.is_empty() { "-".to_string() } else { self.log.iter().map(|s| format!("{s},")).collect() };
        self.log.clear();
        text
    }

    fn guest(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        if let Some(hook) = self.hook.as_mut() {
            if let Some(answer) = hook(self.ctx, &mut self.memory, func, args) {
                return Some(answer);
            }
        }
        let ptr = u64::from(self.memory.ptr_size());
        match func {
            f if f == UNK_CODE => {
                let _ = self.memory.write_bytes_at(args[2], &UNK.to_le_bytes()[..ptr as usize]);
                self.unk_refs += 1;
                Some(0)
            }
            f if f == UNK_CODE + 1 => {
                self.log.push("AddRef");
                self.unk_refs += 1;
                Some(self.unk_refs as u64)
            }
            f if f == UNK_CODE + 2 => {
                self.log.push("Release");
                self.unk_refs -= 1;
                Some(self.unk_refs as u64)
            }
            f if (REC_CODE..REC_CODE + 19).contains(&f) => Some(match f - REC_CODE {
                0 => 0x8000_4002,
                1 => {
                    self.log.push("RAddRef");
                    self.rec_refs += 1;
                    self.rec_refs as u64
                }
                2 => {
                    self.log.push("RRelease");
                    self.rec_refs -= 1;
                    self.rec_refs as u64
                }
                3 => {
                    self.log.push("RecordInit");
                    let _ = self.memory.write_bytes_at(args[1], &[0x11; 12]);
                    0
                }
                4 => {
                    self.log.push("RecordClear");
                    0
                }
                5 => {
                    self.log.push("RecordCopy");
                    let bytes = self.memory.read_bytes_at(args[1], 12).unwrap_or_default();
                    let _ = self.memory.write_bytes_at(args[2], &bytes);
                    0
                }
                8 => {
                    self.log.push("GetSize");
                    let _ = self.memory.write_bytes_at(args[1], &12u32.to_le_bytes());
                    0
                }
                _ => {
                    self.log.push("Other");
                    0x8000_4001
                }
            }),
            f => {
                // One of OTW's own methods, called as the program would.
                let name = self.names.get(&(f as u32))?.clone();
                let ctx = self.ctx;
                let wide = args.to_vec();
                if self.memory.ptr_size() == 8 {
                    super::call(ctx, self, &name, Raw::Wide(&wide))
                } else {
                    let slots: Vec<u32> = wide.iter().map(|&a| a as u32).collect();
                    super::call(ctx, self, &name, Raw::Slots(&slots))
                }
            }
        }
    }
}

impl GuestMemory for Probe<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.xmm.get(index).copied().unwrap_or(0)
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.guest(func, args)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.guest(func.into(), args)
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.guest(func.into(), &wide).map(|v| v as u32)
    }
}

/// A process's context with OTW's own methods at addresses of their own.
pub fn context(ptr: u32) -> ApiContext {
    let mut ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = ptr == 8;
    let mut entries = Vec::new();
    crate::win32::dlls::Dll::entry_points(&super::DLL, &mut entries);
    let builtin: HashMap<String, u32> = entries.into_iter().enumerate().map(|(i, (_, name))| (name, BUILTIN + 16 * i as u32)).collect();
    ctx.builtin = Rc::new(builtin);
    ctx
}

/// A call of an export here as a program of the memory's pointer size
/// makes it: `args` one per argument (a DOUBLE's or a FLOAT's bits in
/// its place), put in slots or registers as the signature says.
pub fn call(probe: &mut Probe, name: &str, args: &[u64]) -> u64 {
    let sig = super::signature(name).unwrap_or_else(|| panic!("{name}: no signature"));
    let kinds = super::abi::kinds(&sig);
    let ctx = probe.ctx;
    if probe.memory.ptr_size() == 8 {
        let mut wide = Vec::new();
        for (i, (&a, kind)) in args.iter().zip(&kinds).enumerate() {
            if matches!(kind, super::abi::Kind::Float | super::abi::Kind::Double) {
                probe.xmm[i] = a;
                wide.push(0);
            } else {
                wide.push(a);
            }
        }
        super::call(ctx, probe, name, Raw::Wide(&wide)).unwrap_or_else(|| panic!("{name}"))
    } else {
        let mut slots = Vec::new();
        for (&a, kind) in args.iter().zip(&kinds) {
            slots.push(a as u32);
            if matches!(kind, super::abi::Kind::Wide | super::abi::Kind::Double) {
                slots.push((a >> 32) as u32);
            }
        }
        super::call(ctx, probe, name, Raw::Slots(&slots)).unwrap_or_else(|| panic!("{name}"))
    }
}

/// UTF-16 as the probe writes it: `"..."` with `\uXXXX` for anything but
/// printable ASCII, `"` and `\`.
pub fn quote(units: &[u16]) -> String {
    let mut out = String::from("\"");
    for &c in units {
        if (0x20..0x7F).contains(&c) && c != u16::from(b'"') && c != u16::from(b'\\') {
            out.push(c as u8 as char);
        } else {
            out.push_str(&format!("\\u{c:04X}"));
        }
    }
    out.push('"');
    out
}

/// A value as the probe's `put_value` prints it.
pub fn show(value: &Value) -> String {
    match value {
        Value::Empty => "EMPTY".into(),
        Value::Null => "NULL".into(),
        Value::I1(v) => format!("I1:{v}"),
        Value::UI1(v) => format!("UI1:{v}"),
        Value::I2(v) => format!("I2:{v}"),
        Value::UI2(v) => format!("UI2:{v}"),
        Value::I4(v) => format!("I4:{v}"),
        Value::UI4(v) => format!("UI4:{v}"),
        Value::Int(v) => format!("INT:{v}"),
        Value::UInt(v) => format!("UINT:{v}"),
        Value::I8(v) => format!("I8:{v}"),
        Value::UI8(v) => format!("UI8:{v}"),
        Value::R4(v) => format!("R4:x{:08x}", v.to_bits()),
        Value::R8(v) => format!("R8:x{:016x}", v.to_bits()),
        Value::Date(v) => format!("DATE:x{:016x}", v.to_bits()),
        Value::Cy(v) => format!("CY:{v}"),
        Value::Bool(v) => format!("BOOL:{v}"),
        Value::Error(v) => format!("ERROR:x{v:08x}"),
        Value::Str(None) => "S:NULL".into(),
        Value::Str(Some(units)) => format!("S:{}", quote(units)),
        Value::Dec(d) => format!("DEC:{}:{}:{}:{}", if d.negative { 128 } else { 0 }, d.scale, (d.mantissa >> 64) as u32, d.mantissa as u64),
        Value::Object(vt, _) => format!("VT:{vt}"),
    }
}

/// A value the probe printed, and the rest of the text after it.
pub fn parse_value(text: &str) -> (Value, &str) {
    if let Some(rest) = text.strip_prefix("S:\"") {
        let mut units = Vec::new();
        let mut chars = rest.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                '"' => return (Value::Str(Some(units)), rest[at + 1..].trim_start()),
                '\\' => {
                    let hex: String = (0..5).filter_map(|_| chars.next()).map(|(_, c)| c).skip(1).collect();
                    units.push(u16::from_str_radix(&hex, 16).unwrap());
                }
                c => units.push(c as u16),
            }
        }
        panic!("unterminated {text}");
    }
    let (token, rest) = text.split_once(' ').unwrap_or((text, ""));
    let (kind, v) = token.split_once(':').unwrap_or((token, ""));
    let hex = |v: &str| u64::from_str_radix(v.trim_start_matches('x'), 16).unwrap();
    let value = match kind {
        "EMPTY" => Value::Empty,
        "NULL" => Value::Null,
        "I1" => Value::I1(v.parse().unwrap()),
        "UI1" => Value::UI1(v.parse().unwrap()),
        "I2" => Value::I2(v.parse().unwrap()),
        "UI2" => Value::UI2(v.parse().unwrap()),
        "I4" => Value::I4(v.parse().unwrap()),
        "UI4" => Value::UI4(v.parse().unwrap()),
        "INT" => Value::Int(v.parse().unwrap()),
        "UINT" => Value::UInt(v.parse().unwrap()),
        "I8" => Value::I8(v.parse().unwrap()),
        "UI8" => Value::UI8(v.parse().unwrap()),
        "R4" => Value::R4(f32::from_bits(hex(v) as u32)),
        "R8" => Value::R8(f64::from_bits(hex(v))),
        "DATE" => Value::Date(f64::from_bits(hex(v))),
        "CY" => Value::Cy(v.parse().unwrap()),
        "BOOL" => Value::Bool(v.parse().unwrap()),
        "ERROR" => Value::Error(hex(v) as u32),
        "DEC" => {
            let f: Vec<u128> = v.split(':').map(|n| n.parse().unwrap()).collect();
            Value::Dec(Decimal { negative: f[0] != 0, scale: f[1] as u8, mantissa: f[2] << 64 | f[3] })
        }
        _ => panic!("value {token}"),
    };
    (value, rest)
}

/// The probe's kept output for a process of `ptr` bytes' pointers: the
/// 32-bit lines with the 64-bit ones' differences put in.
pub fn kept(ptr: u32) -> Vec<String> {
    let mut lines: Vec<String> = include_str!("testdata/sa1609-windows.txt").lines().map(str::to_string).collect();
    if ptr == 8 {
        for line in include_str!("testdata/sa1609-x64-windows.txt").lines() {
            let (at, text) = line.strip_prefix('@').and_then(|l| l.split_once(' ')).unwrap();
            lines[at.parse::<usize>().unwrap() - 1] = text.to_string();
        }
    }
    lines
}
