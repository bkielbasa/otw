//! sa1609.c round dp1634 replayed line for line (`testdata/
//! sa1609-dp1634-windows.txt`; run 51319864037, Windows Server 2025, 32-
//! and 64-bit alike): Var*FromDisp and VariantChangeTypeEx of an object
//! with the probe's counted IDispatch, whose Invoke, QueryInterface, AddRef
//! and Release log what they are asked, and whose value is one of the
//! probe's 18 answers. Windows Server 2022's 64-bit oleaut32 answers every
//! Var*FromDisp DISP_E_BADVARTYPE after the Invoke (its VariantChangeTypeEx
//! as 2025's); the 2025 answers are kept. Not kept: the calls with a NULL
//! result pointer (32-bit Windows answers DISP_E_BADVARTYPE after the
//! Invoke, 64-bit crashes).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::RefCell;
use std::rc::Rc;

use super::abi::Mem;
use super::test_support::{call, context, show, Probe};
use super::value::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

/// The probe's two objects (the second one is what answer 9 gives), their
/// vtable, its methods and a pointer to the first (for VT_BYREF).
const DISP1: u64 = 0x0D00;
const DISP2: u64 = 0x0D80;
const VTBL: u64 = 0x0D20;
const CODE: u64 = 0x0C00;
const POINTER: u64 = 0x0DC0;

/// What the objects have been asked.
#[derive(Default)]
struct Objects {
    case: u32,
    refs: [i64; 3],
    log: Vec<String>,
}

fn id_of(this: u64) -> usize {
    if this == DISP2 {
        2
    } else {
        1
    }
}

/// The probe's answers (dp_case): an HRESULT and the value Invoke gives.
fn answer(case: u32) -> (u32, Value) {
    match case {
        1 | 14 => (0, Value::I4(7)),
        2 => (0, Value::Str(Some("12".encode_utf16().collect()))),
        3 => (0, Value::R8(1.5)),
        4 => (0, Value::Empty),
        5 => (0, Value::Null),
        6 => (0x8002_0003, Value::Empty),
        7 => (0x8000_4005, Value::Empty),
        8 | 15 | 18 => (0x8002_0009, Value::Empty),
        9 => (0, Value::Object(VT_DISPATCH, DISP2)),
        10 => (0, Value::I4(100_000)),
        11 => (1, Value::I4(3)),
        12 => (0, Value::Bool(-1)),
        13 => (0, Value::Error(0x8002_0004)),
        16 => (0, Value::Str(Some("abc".encode_utf16().collect()))),
        17 => (0, Value::Date(45000.5)),
        _ => panic!("case {case}"),
    }
}

/// The objects' methods, as the probe's dp_* functions behave.
fn method(objects: &RefCell<Objects>, ctx: &ApiContext, memory: &mut Sparse, func: u64, args: &[u64]) -> Option<u64> {
    if !(CODE..CODE + 7).contains(&func) {
        return None;
    }
    let mut o = objects.borrow_mut();
    let id = id_of(args[0]);
    let mut mem = Mem::new(ctx, memory);
    Some(match func - CODE {
        0 => {
            let data1 = mem.u32(args[1]);
            o.log.push(format!("QI{id}:{data1:08x}"));
            let nodisp = o.case == 14;
            if data1 == 0 || data1 == 0x0002_0400 && !nodisp {
                mem.put_ptr(args[2], args[0]);
                o.refs[id] += 1;
                0
            } else {
                mem.put_ptr(args[2], 0);
                0x8000_4002
            }
        }
        1 => {
            o.log.push(format!("AddRef{id}"));
            o.refs[id] += 1;
            o.refs[id] as u64
        }
        2 => {
            o.log.push(format!("Release{id}"));
            o.refs[id] -= 1;
            o.refs[id] as u64
        }
        6 => {
            let &[_, dispid, riid, lcid, flags, params, res, ei, argerr, ..] = args else {
                return Some(0x8000_4001);
            };
            let riid = if riid == 0 {
                "null"
            } else if mem.read(riid, 16) == [0; 16] {
                "IID_NULL"
            } else {
                "other"
            };
            let mut text = format!("Invoke{id}:id={} riid={riid} lcid={:04x} flags={} params={}", dispid as u32 as i32, lcid as u32, flags as u16, if params != 0 { "set" } else { "null" });
            if params != 0 {
                let p = u64::from(mem.ptr);
                let set = |v: u64| if v != 0 { "set" } else { "null" };
                let (rgvarg, rgdispid) = (mem.ptr_at(params), mem.ptr_at(params + p));
                text += &format!(" args={} named={} rgvarg={} rgdispid={}", mem.u32(params + 2 * p), mem.u32(params + 2 * p + 4), set(rgvarg), set(rgdispid));
            }
            text += &if res != 0 { format!(" res=set:{}", mem.u16(res)) } else { " res=null".into() };
            text += &format!(" ei={} argerr={}", if ei != 0 { "set" } else { "null" }, if argerr != 0 { "set" } else { "null" });
            o.log.push(text);
            let (hr, value) = answer(o.case);
            if hr & 0x8000_0000 == 0 && res != 0 {
                if let Value::Object(_, object) = value {
                    // VariantCopy counts the object it copies.
                    o.log.push("AddRef2".into());
                    o.refs[id_of(object)] += 1;
                }
                write_variant(&mut mem, res, &value);
            }
            u64::from(hr)
        }
        _ => 0x8000_4001,
    })
}

struct Bench<'a> {
    probe: Probe<'a>,
    objects: Rc<RefCell<Objects>>,
}

impl<'a> Bench<'a> {
    fn new(ctx: &'a ApiContext, ptr: u32) -> Bench<'a> {
        let mut probe = Probe::new(ctx, ptr);
        let objects = Rc::new(RefCell::new(Objects::default()));
        let shared = objects.clone();
        probe.hook = Some(Box::new(move |ctx: &ApiContext, memory: &mut Sparse, func: u64, args: &[u64]| method(&shared, ctx, memory, func, args)));
        {
            let mut mem = probe.mem();
            let p = u64::from(mem.ptr);
            mem.put_ptr(DISP1, VTBL);
            mem.put_ptr(DISP2, VTBL);
            for slot in 0..7 {
                mem.put_ptr(VTBL + slot * p, CODE + slot);
            }
            mem.put_ptr(POINTER, DISP1);
        }
        Bench { probe, objects }
    }

    fn set_case(&mut self, case: u32) {
        let mut o = self.objects.borrow_mut();
        *o = Objects { case, refs: [0, 1, 1], log: Vec::new() };
    }

    /// The probe's dp_tail.
    fn tail(&self) -> String {
        let o = self.objects.borrow();
        let mut text = format!(" refs={}", o.refs[1]);
        if o.refs[2] != 1 {
            text += &format!(" refs2={}", o.refs[2]);
        }
        let log: String = o.log.iter().map(|entry| format!("{entry},")).collect();
        text + " log=" + if log.is_empty() { "-" } else { &log }
    }
}

fn hex(text: &str) -> u64 {
    u64::from_str_radix(text, 16).unwrap()
}

/// The line the probe would print for `line`'s call, made here.
fn replay_line(bench: &mut Bench, line: &str) -> String {
    let (head, _) = line.split_once(" -> ").unwrap();
    let words: Vec<&str> = head.split(' ').collect();
    let case = words[2].strip_prefix('c').map(|n| n.parse::<u32>().unwrap());
    bench.set_case(case.unwrap_or(1));
    let object = if case.is_some() { DISP1 } else { 0 };
    let size = variant_size(bench.probe.memory.ptr_size());
    if words[1].starts_with("ct") {
        let inplace = words[1] == "ct-inplace";
        let (lcid, flags, svt, to) = (hex(words[3]), hex(words[4]), words[5].parse::<u16>().unwrap(), words[6].parse::<u64>().unwrap());
        let (src, dst) = {
            let mut mem = bench.probe.mem();
            let (src, dst) = (mem.alloc(size), mem.alloc(size));
            mem.put_u16(src, svt);
            mem.put_ptr(src + 8, if svt & VT_BYREF != 0 { POINTER } else { object });
            (src, dst)
        };
        let target = if inplace { src } else { dst };
        let hr = call(&mut bench.probe, "VariantChangeTypeEx", &[target, src, lcid, flags, to]) as u32;
        let mut mem = bench.probe.mem();
        let value = if hr & 0x8000_0000 == 0 {
            let (vt, value) = read_variant(&mut mem, target);
            value.map_or_else(|| format!("VT:{vt}"), |v| show(&v))
        } else {
            "-".into()
        };
        let got = format!("{head} -> {hr:08x} {value}");
        if case.is_none() {
            return got;
        }
        let srcvt = mem.u16(src);
        if !inplace {
            super::variant::clear(&mut mem, dst);
        }
        return format!("{got} srcvt={srcvt}{}", bench.tail());
    }
    let name = words[1];
    let to = super::fromdisp::target(name).unwrap();
    let out = bench.probe.mem().alloc(16);
    let args = if to == VT_BSTR { vec![object, hex(words[3]), hex(words[4]), out] } else { vec![object, hex(words[3]), out] };
    let hr = call(&mut bench.probe, name, &args) as u32;
    if case.is_none() {
        return format!("{head} -> {hr:08x}");
    }
    let mut mem = bench.probe.mem();
    let value = if hr & 0x8000_0000 != 0 {
        "-".into()
    } else if to == VT_BSTR {
        let at = mem.ptr_at(out);
        let text = show(&Value::Str(mem.bstr(at)));
        mem.free_bstr(at);
        text
    } else if to == VT_DECIMAL {
        let bytes = mem.read(out, 16);
        show(&Value::Dec(Decimal::from_bytes(&bytes)))
    } else {
        let bytes = mem.read(out, 8);
        show(&scalar_from(to, &bytes, &mut mem).unwrap())
    };
    format!("{head} -> {hr:08x} {value}{}", bench.tail())
}

fn replay(ptr: u32) {
    let ctx = context(ptr);
    let mut bench = Bench::new(&ctx, ptr);
    let (mut bad, mut total) = (Vec::new(), 0);
    for line in include_str!("testdata/sa1609-dp1634-windows.txt").lines() {
        total += 1;
        let got = replay_line(&mut bench, line);
        if got != line {
            bad.push(format!("{line}\n    got {got}"));
        }
    }
    assert!(total > 500, "{total} lines");
    assert!(bad.is_empty(), "ptr {ptr}: {} of {total} lines differ:\n{}", bad.len(), bad.iter().take(30).cloned().collect::<Vec<_>>().join("\n"));
}

#[test]
fn an_objects_value_converts_as_windows_does_32() {
    replay(4);
}

#[test]
fn an_objects_value_converts_as_windows_does_64() {
    replay(8);
}
