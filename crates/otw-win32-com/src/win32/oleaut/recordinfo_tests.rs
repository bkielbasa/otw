//! sa1609.c round rc1635 replayed (`testdata/sa1609-rc1635-windows.txt`
//! and `-x64-windows.txt`, run 51331993793, Windows Server 2025; 2022
//! alike): the probe's library made as OTW's own type library with the
//! layout Windows gave it, its records' IRecordInfo asked what the probe
//! asked, each line printed as the probe prints it and found among the
//! kept ones. Lines with Windows' own reference counts of its objects
//! (tirefs, rirefs) are compared without them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::test_support::{call, context, quote, show, Probe, UNK};
use super::super::value::*;
use crate::win32::nt6::typeinfo::{self, Desc, View};
use crate::win32::nt6::typelib::{TypeDesc, TypeInfo, TypeLib, Value as TValue, Var};

/// The probe's record Rec: (name, TYPEDESC VARTYPE).
const FIELDS: [(&str, u16); 15] =
    [("l", 3), ("b", 8), ("v", 12), ("u", 13), ("i2", 2), ("d", 5), ("in", 29), ("sa", 27), ("c", 17), ("disp", 9), ("dec", 14), ("cy", 6), ("bo", 11), ("e", 29), ("i8", 20)];
/// TYPEDESC VT_USERDEFINED's HREFTYPE of type `index` of OTW's library.
fn href(index: u32) -> u32 {
    index * 0x64
}
const GUID_REC: [u8; 16] = guid(1);
const GUID_INNER: [u8; 16] = guid(2);

/// {1635000N-1635-1635-1635-00000000000N}.
const fn guid(n: u8) -> [u8; 16] {
    [n, 0, 0x35, 0x16, 0x35, 0x16, 0x35, 0x16, 0x16, 0x35, 0, 0, 0, 0, 0, n]
}

fn kept(ptr: u32) -> &'static str {
    if ptr == 8 {
        include_str!("testdata/sa1609-rc1635-x64-windows.txt")
    } else {
        include_str!("testdata/sa1609-rc1635-windows.txt")
    }
}

/// The offsets and size the kept `rc layout NAME` line gives.
fn layout(ptr: u32, name: &str) -> (Vec<u32>, u32) {
    let line = kept(ptr).lines().find(|l| l.starts_with(&format!("rc layout {name} "))).unwrap();
    let size = line.split("size=").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
    let offs = line.split("offs=").nth(1).unwrap();
    (offs.split(',').filter(|s| !s.is_empty()).map(|s| s.parse().unwrap()).collect(), size)
}

fn record(name: &str, guid: Option<[u8; 16]>, size: u32, vars: Vec<Var>) -> TypeInfo {
    TypeInfo { kind: 1, flags: 0, name: name.into(), guid, major: 0, minor: 0, alignment: 4, size, vft: 0, impls: Vec::new(), alias: None, funcs: Vec::new(), vars, doc: None, help_context: 0 }
}

fn var(i: i32, name: &str, desc: TypeDesc, offset: u32) -> Var {
    Var { memid: 0x4000_0000 + i, name: name.into(), kind: 0, flags: 0, desc, offset, value: None, doc: None }
}

/// The probe's library: Inner, RcEnum, Rec, IRc, RecAlias, NoGuid, PtrRec.
fn library(ptr: u32) -> TypeLib {
    let (rec, rec_size) = layout(ptr, "Rec");
    let (inner, inner_size) = layout(ptr, "Inner");
    let (pointers, ptr_size) = layout(ptr, "PtrRec");
    let mut types = vec![record("Inner", Some(GUID_INNER), inner_size, vec![var(0, "a", TypeDesc::Base(3), inner[0]), var(1, "s", TypeDesc::Base(8), inner[1])])];
    let mut e = record("RcEnum", Some(guid(3)), 4, vec![Var { kind: 2, value: Some(TValue::Int(3, 2)), ..var(0, "RcTwo", TypeDesc::Base(3), 0) }]);
    e.kind = 0;
    types.push(e);
    let fields = FIELDS.iter().enumerate().map(|(i, &(name, vt))| {
        let desc = match (name, vt) {
            ("in", _) => TypeDesc::UserDefined(href(0)),
            ("e", _) => TypeDesc::UserDefined(href(1)),
            (_, 27) => TypeDesc::SafeArray(Box::new(TypeDesc::Base(3))),
            _ => TypeDesc::Base(vt),
        };
        var(i as i32, name, desc, rec[i])
    });
    types.push(record("Rec", Some(GUID_REC), rec_size, fields.collect()));
    let mut iface = record("IRc", Some(guid(4)), ptr, Vec::new());
    iface.kind = 3;
    types.push(iface);
    let mut alias = record("RecAlias", Some(guid(5)), rec_size, Vec::new());
    alias.kind = 6;
    alias.alias = Some(TypeDesc::UserDefined(href(2)));
    types.push(alias);
    types.push(record("NoGuid", None, 4, vec![var(0, "x", TypeDesc::Base(3), 0)]));
    types.push(record(
        "PtrRec",
        Some(guid(6)),
        ptr_size,
        vec![var(0, "p", TypeDesc::Ptr(Box::new(TypeDesc::Base(3))), pointers[0]), var(1, "x", TypeDesc::Base(3), pointers[1])],
    ));
    TypeLib {
        libid: guid(0),
        lcid: 0,
        syskind: if ptr == 8 { 3 } else { 1 },
        major: 1,
        minor: 0,
        flags: 0,
        name: "RcLib".into(),
        doc: None,
        help_file: None,
        help_context: 0,
        types,
        imports: Vec::new(),
        import_libs: Vec::new(),
    }
}

/// The probe's run against OTW.
struct Run<'a> {
    p: Probe<'a>,
    ptr: u32,
    off: Vec<u32>,
    in_off: Vec<u32>,
    size: u32,
    ri: u64,
    ri_inner: u64,
    lines: Vec<String>,
}

impl Run<'_> {
    fn c(&mut self, name: &str, args: &[u64]) -> u64 {
        call(&mut self.p, name, args)
    }
    fn alloc(&mut self, size: u32) -> u64 {
        self.p.mem().alloc(size)
    }
    fn ptr_at(&mut self, at: u64) -> u64 {
        self.p.mem().ptr_at(at)
    }
    fn put_ptr(&mut self, at: u64, v: u64) {
        self.p.mem().put_ptr(at, v);
    }
    fn wide(&mut self, text: &str) -> u64 {
        let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let at = self.alloc(units.len() as u32 * 2);
        let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        self.p.mem().write(at, &bytes);
        at
    }
    fn bstr(&mut self, text: &str) -> u64 {
        let units: Vec<u16> = text.encode_utf16().collect();
        self.p.mem().alloc_bstr(&units)
    }
    fn method(&mut self, info: u64, name: &str, args: &[u64]) -> u64 {
        let mut all = vec![info];
        all.extend_from_slice(args);
        self.c(&format!("OA_RecordInfo_{name}"), &all)
    }
    fn line(&mut self, text: String) {
        self.lines.push(text);
    }

    fn ptrword(&self, p: u64, was: u64) -> &'static str {
        if p == 0 {
            "0"
        } else if p == was {
            "same"
        } else {
            "new"
        }
    }
    fn put_bstr(&mut self, b: u64) -> String {
        match self.p.mem().bstr(b) {
            None => "S:NULL".into(),
            Some(units) => format!("S:{}", quote(&units)),
        }
    }
    fn bstr_field(&mut self, f: u64, g: Option<u64>) -> String {
        let b = self.ptr_at(f);
        let was = g.map_or(0, |g| self.ptr_at(g));
        let mut s = self.ptrword(b, was).to_string();
        if b != 0 {
            s += &format!(":{}", self.put_bstr(b));
        }
        s
    }
    fn value(&mut self, at: u64) -> String {
        let (_, value) = read_variant(&mut self.p.mem(), at);
        value.map_or("?".into(), |v| show(&v))
    }

    /// rc_show: each field of the record at `rec`, pointers told against `refr`'s.
    fn show(&mut self, rec: u64, refr: Option<u64>) -> String {
        let mut out = String::new();
        for (i, &(name, vt)) in FIELDS.iter().enumerate() {
            let f = rec + u64::from(self.off[i]);
            let g = refr.map(|r| r + u64::from(self.off[i]));
            let mut m = self.p.mem();
            let text = match (name, vt) {
                (_, 3) | ("e", _) => format!("{}", m.u32(f) as i32),
                (_, 2) | (_, 11) => format!("{}", m.u16(f) as i16),
                (_, 17) => format!("{}", m.read(f, 1)[0]),
                (_, 5) => format!("R8:x{:016x}", m.u64(f)),
                (_, 6) | (_, 20) => format!("{}", m.u64(f) as i64),
                (_, 14) => {
                    let d = m.read(f, 16);
                    format!("DEC:{}:{}:{}:{}", d[3], d[2], u32::from_le_bytes(d[4..8].try_into().unwrap()), u64::from_le_bytes(d[8..16].try_into().unwrap()))
                }
                (_, 8) => {
                    drop(m);
                    self.bstr_field(f, g)
                }
                (_, 13) | (_, 9) => {
                    let p = m.ptr_at(f);
                    let was = match g {
                        Some(g) => m.ptr_at(g),
                        None => 0,
                    };
                    drop(m);
                    if p == UNK { "obj".into() } else { self.ptrword(p, was).into() }
                }
                (_, 12) => {
                    let v = m.u16(f);
                    drop(m);
                    let body = match v {
                        VT_BSTR => self.bstr_field(f + 8, g.map(|g| g + 8)),
                        VT_UNKNOWN => {
                            let p = self.ptr_at(f + 8);
                            if p == UNK { "obj".into() } else { self.ptrword(p, 0).into() }
                        }
                        _ => self.value(f),
                    };
                    format!("{v}:{body}")
                }
                (_, 27) => {
                    let s = m.ptr_at(f);
                    let was = match g {
                        Some(g) => m.ptr_at(g),
                        None => 0,
                    };
                    drop(m);
                    let mut text = self.ptrword(s, was).to_string();
                    if s != 0 {
                        let ptr = u64::from(self.ptr);
                        let data = self.ptr_at(s + if ptr == 8 { 16 } else { 12 });
                        let mut m = self.p.mem();
                        text += &format!(":{}:{}", m.u32(s + if ptr == 8 { 24 } else { 16 }), m.u32(data) as i32);
                    }
                    text
                }
                _ => {
                    // Inner {a, s}.
                    let a = m.u32(f + u64::from(self.in_off[0])) as i32;
                    drop(m);
                    let s_off = u64::from(self.in_off[1]);
                    let s = self.bstr_field(f + s_off, g.map(|g| g + s_off));
                    format!("{{a={a} s={s}}}")
                }
            };
            out += &format!(" {name}={text}");
        }
        out
    }

    fn hex(&mut self, at: u64) -> String {
        let size = self.size as usize;
        self.p.mem().read(at, size).iter().map(|b| format!("{b:02x}")).collect()
    }

    /// rc_fill.
    fn fill(&mut self, rec: u64) {
        let o = self.off.clone();
        let size = self.size as usize;
        self.p.mem().write(rec, &vec![0; size]);
        let put32 = |r: &mut Self, i: usize, v: u32| r.p.mem().put_u32(rec + u64::from(o[i]), v);
        put32(self, 0, 5);
        let b = self.bstr("hi");
        self.put_ptr(rec + u64::from(o[1]), b);
        let vx = self.bstr("vx");
        self.p.mem().put_u16(rec + u64::from(o[2]), VT_BSTR);
        self.put_ptr(rec + u64::from(o[2]) + 8, vx);
        self.put_ptr(rec + u64::from(o[3]), UNK);
        self.p.unk_refs += 1;
        self.p.mem().put_u16(rec + u64::from(o[4]), (-2i16) as u16);
        self.p.mem().write(rec + u64::from(o[5]), &1.5f64.to_le_bytes());
        let inner = rec + u64::from(o[6]);
        let (ia, is) = (u64::from(self.in_off[0]), u64::from(self.in_off[1]));
        self.p.mem().put_u32(inner + ia, 9);
        let s = self.bstr("in");
        self.put_ptr(inner + is, s);
        let sa = self.c("SafeArrayCreateVector", &[3, 0, 3]);
        let data = self.ptr_at(sa + if self.ptr == 8 { 16 } else { 12 });
        self.p.mem().put_u32(data, 33);
        self.put_ptr(rec + u64::from(o[7]), sa);
        self.p.mem().write(rec + u64::from(o[8]), &[200]);
        self.p.mem().write(rec + u64::from(o[10]), &[0, 0, 1, 0, 0, 0, 0, 0, 15, 0, 0, 0, 0, 0, 0, 0]);
        self.p.mem().write(rec + u64::from(o[11]), &12345u64.to_le_bytes());
        self.p.mem().put_u16(rec + u64::from(o[12]), 0xFFFF);
        put32(self, 13, 2);
        self.p.mem().write(rec + u64::from(o[14]), &(-7i64).to_le_bytes());
    }

    /// rc_field_value for field `i` of the record at `rec`.
    fn field_value(&mut self, v: u64, rec: u64, i: usize) -> String {
        let f = rec + u64::from(self.off[i]);
        let vt = self.p.mem().u16(v);
        let mut s = format!(" vt={vt}");
        let value = self.ptr_at(v + 8);
        match vt {
            VT_BSTR => {
                let was = self.ptr_at(f);
                s += &format!(" {}:{}", self.ptrword(value, was), self.put_bstr(value));
            }
            VT_UNKNOWN | VT_DISPATCH => s += if value == UNK { " obj" } else if value != 0 { " other" } else { " 0" },
            VT_RECORD => {
                let info = self.ptr_at(v + 8 + u64::from(self.ptr));
                let matching = self.method(info, "IsMatchingType", &[self.ri_inner]);
                s += &format!(" rec={} info={} match={matching}", if value == f { "field" } else if value != 0 { "new" } else { "0" }, if info == self.ri_inner { "inner" } else { "other" });
                let a = self.p.mem().u32(value + u64::from(self.in_off[0])) as i32;
                let s_off = u64::from(self.in_off[1]);
                let b = self.bstr_field(value + s_off, Some(f + s_off));
                s += &format!(" a={a} s={b}");
            }
            0x2003 => {
                let was = self.ptr_at(f);
                let data = self.ptr_at(value + if self.ptr == 8 { 16 } else { 12 });
                let first = self.p.mem().u32(data) as i32;
                s += &format!(" {}:{first}", self.ptrword(value, was));
            }
            _ if vt & VT_BYREF != 0 => s += &format!(" ref={}", if value == f { "field" } else { "other" }),
            _ => s += &format!(" {}", self.value(v)),
        }
        s
    }

    /// rc_get.
    fn get(&mut self, rec: u64, name: Option<&str>, nocopy: bool, nullvar: bool) {
        let size = variant_size(self.ptr);
        let v = self.alloc(size);
        let pv = self.alloc(8);
        let n = name.map_or(0, |n| self.wide(n));
        let var = if nullvar { 0 } else { v };
        let ri = self.ri;
        let hr = if nocopy { self.method(ri, "GetFieldNoCopy", &[rec, n, var, pv]) } else { self.method(ri, "GetField", &[rec, n, var]) } as u32;
        let mut text = format!("rc {} {} -> {hr:08x}", if nocopy { "getnocopy" } else { "get" }, name.unwrap_or("(null)"));
        if hr == S_OK {
            let i = FIELDS.iter().position(|(f, _)| f.eq_ignore_ascii_case(name.unwrap())).unwrap();
            text += &self.field_value(v, rec, i);
            if nocopy {
                let pvv = self.ptr_at(pv);
                text += &format!(" pv={}", if pvv == 0 { -1 } else { (pvv - rec) as i64 });
                let byref = self.ptr_at(v + 8);
                text += &format!(" off={}", byref - rec);
            }
        }
        text += &format!(" unk={}", self.p.unk_refs);
        if !nocopy && hr == S_OK {
            let c = self.c("VariantClear", &[v]) as u32;
            text += &format!(" clear={c:08x} unk={}", self.p.unk_refs);
        }
        self.line(text);
    }

    /// rc_put: `v` the VARIANT put.
    fn put(&mut self, what: &str, rec: u64, flags: u64, name: Option<&str>, v: u64, nocopy: bool) {
        let size = self.size;
        let old = self.alloc(size + 64);
        let bytes = self.p.mem().read(rec, size as usize);
        self.p.mem().write(old, &bytes);
        let n = name.map_or(0, |n| self.wide(n));
        let ri = self.ri;
        let hr = self.method(ri, if nocopy { "PutFieldNoCopy" } else { "PutField" }, &[flags, rec, n, v]) as u32;
        let mut text = format!("rc {} {what} {flags} {} -> {hr:08x}", if nocopy { "putnocopy" } else { "put" }, name.unwrap_or("(null)"));
        if v != 0 {
            let vt = self.p.mem().u16(v);
            text += &format!(" invt={vt}");
            let i = name.and_then(|n| FIELDS.iter().position(|(f, _)| f.eq_ignore_ascii_case(n))).unwrap_or(0);
            if vt == VT_BSTR && FIELDS[i].1 == 8 {
                let (field, input) = (self.ptr_at(rec + u64::from(self.off[i])), self.ptr_at(v + 8));
                text += if field == input { " field=input" } else { " field=copy" };
            }
        }
        text += &self.show(rec, Some(old));
        text += &format!(" unk={}", self.p.unk_refs);
        self.line(text);
    }

    fn set_variant(&mut self, v: u64, vt: u16, value: u64) {
        self.p.mem().put_u16(v, vt);
        self.put_ptr(v + 8, value);
    }
}

fn replay(ptr: u32) {
    let ctx = context(ptr);
    let mut p = Probe::new(&ctx, ptr);
    let lib = typeinfo::add_library(&ctx, library(ptr));
    let ti: Vec<u64> = (0..7).map(|index| u64::from(typeinfo::new_object(&ctx, &mut p, Desc { lib, index, view: View::Stored }))).collect();
    let created = u64::from(typeinfo::new_object(&ctx, &mut p, Desc { lib, index: 2, view: View::Stored }));
    let (off, size) = layout(ptr, "Rec");
    let (in_off, _) = layout(ptr, "Inner");
    let mut r = Run { p, ptr, off, in_off, size, ri: 0, ri_inner: 0, lines: Vec::new() };
    let slot = r.alloc(8);
    // GetRecordInfoFromTypeInfo of each type ("created", the probe's
    // CreateTypeLib2 type of the same GUID, after Rec here: OTW's library
    // is not registered, so GetRecordInfoFromGuids below finds the first
    // object made for the GUID).
    let p8 = u64::from(ptr);
    for (what, t, out) in [("null", 0, true), ("outnull", ti[2], false), ("enum", ti[1], true), ("iface", ti[3], true), ("alias", ti[4], true), ("noguid", ti[5], true), ("inner", ti[0], true), ("ptr", ti[6], true), ("rec", ti[2], true), ("created", created, true)] {
        r.put_ptr(slot, 0);
        let hr = r.c("GetRecordInfoFromTypeInfo", &[t, if out { slot } else { 0 }]) as u32;
        let info = r.ptr_at(slot);
        r.line(format!("rc from {what} -> {hr:08x} ri={}", if info != 0 { "set" } else { "null" }));
        if info != 0 {
            r.method(info, "Release", &[]);
        }
    }
    let get = |r: &mut Run, t: u64| {
        r.put_ptr(slot, 0);
        r.c("GetRecordInfoFromTypeInfo", &[t, slot]);
        r.ptr_at(slot)
    };
    r.ri = get(&mut r, ti[2]);
    let ri2 = get(&mut r, ti[2]);
    r.ri_inner = get(&mut r, ti[0]);
    let rcreated = get(&mut r, created);
    let rnone = get(&mut r, ti[5]);
    let ri = r.ri;
    r.line(format!("rc twice same={}", u8::from(ri == ri2)));
    for (first, iid) in [(0u32, [0u8, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]), (0x2F, [0x2F, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]), (0x2_0400, [0, 4, 2, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]), (0x2_0401, [1, 4, 2, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46])] {
        let at = r.alloc(16);
        r.p.mem().write(at, &iid);
        r.put_ptr(slot, 0);
        let hr = r.method(ri, "QueryInterface", &[at, slot]) as u32;
        let q = r.ptr_at(slot);
        r.line(format!("rc qi {first:08x} -> {hr:08x} same={}", u8::from(q == ri)));
        if q != 0 {
            r.method(q, "Release", &[]);
        }
    }
    let g = r.alloc(16);
    let hr = r.method(ri, "GetGuid", &[g]) as u32;
    let null = r.method(ri, "GetGuid", &[0]) as u32;
    r.line(format!("rc getguid -> {hr:08x} 16350001-1635-1635-1635-000000000001 null={null:08x}"));
    assert_eq!(r.p.mem().read(g, 16), GUID_REC);
    let hr = r.method(ri, "GetName", &[slot]) as u32;
    let name = r.ptr_at(slot);
    let shown = r.put_bstr(name);
    let null = r.method(ri, "GetName", &[0]) as u32;
    r.line(format!("rc getname -> {hr:08x} {shown} null={null:08x}"));
    let hr = r.method(ri, "GetSize", &[slot]) as u32;
    let n = r.p.mem().u32(slot);
    let null = r.method(ri, "GetSize", &[0]) as u32;
    r.line(format!("rc getsize -> {hr:08x} {n} null={null:08x}"));
    let hr = r.method(ri, "GetTypeInfo", &[slot]) as u32;
    // (rc gettypeinfo same=1: Windows' GetRefTypeInfo gives its one
    // object again, OTW's a new one of the same type; the alias, asked
    // first, made the object.)
    let given = r.ptr_at(slot);
    assert_eq!(hr, S_OK);
    assert_eq!(typeinfo::ours(&ctx, &mut r.p, given), Some(Desc { lib, index: 2, view: View::Stored }), "GetTypeInfo gives Rec's ITypeInfo");
    assert_eq!(r.method(ri, "GetTypeInfo", &[0]) as u32, E_INVALIDARG);
    // GetFieldNames.
    let count = r.alloc(4);
    r.p.mem().put_u32(count, 77);
    let hr = r.method(ri, "GetFieldNames", &[count, 0]) as u32;
    let n = r.p.mem().u32(count);
    r.line(format!("rc fieldnames null -> {hr:08x} n={n}"));
    for ask in [0u32, 3, 15, 100] {
        let names = r.alloc(100 * ptr);
        r.p.mem().put_u32(count, ask);
        let hr = r.method(ri, "GetFieldNames", &[count, names]) as u32;
        let n = r.p.mem().u32(count);
        let mut text = format!("rc fieldnames {ask} -> {hr:08x} n={n}");
        for j in 0..100 {
            let b = r.ptr_at(names + j * p8);
            if b != 0 {
                text += &format!(" {j}:{}", r.put_bstr(b));
            }
        }
        r.line(text);
    }
    let hr = r.method(ri, "GetFieldNames", &[0, slot]) as u32;
    r.line(format!("rc fieldnames nullcount -> {hr:08x}"));
    // RecordInit, RecordCopy, RecordClear.
    let src = r.alloc(size + 64);
    let dst = r.alloc(size + 64);
    r.p.mem().write(dst, &vec![0xCC; size as usize]);
    let hr = r.method(ri, "RecordInit", &[dst]) as u32;
    let hex = r.hex(dst);
    r.line(format!("rc init -> {hr:08x} hex={hex}"));
    let hr = r.method(ri, "RecordInit", &[0]) as u32;
    r.line(format!("rc init null -> {hr:08x}"));
    r.fill(src);
    let shown = r.show(src, None);
    r.line(format!("rc filled unk={}{shown}", r.p.unk_refs));
    r.p.mem().write(dst, &vec![0; size as usize]);
    let hr = r.method(ri, "RecordCopy", &[src, dst]) as u32;
    let shown = r.show(dst, Some(src));
    r.line(format!("rc copy -> {hr:08x} unk={}{shown}", r.p.unk_refs));
    let hr = r.method(ri, "RecordCopy", &[src, dst]) as u32;
    assert_eq!((hr, r.p.unk_refs), (S_OK, 3), "RecordCopy clears the destination first");
    let a = r.method(ri, "RecordCopy", &[0, dst]) as u32;
    let b = r.method(ri, "RecordCopy", &[src, 0]) as u32;
    r.line(format!("rc copy nullsrc -> {a:08x} nulldst -> {b:08x}"));
    let hr = r.method(ri, "RecordClear", &[dst]) as u32;
    let shown = r.show(dst, None);
    r.line(format!("rc clear -> {hr:08x} unk={}{shown}", r.p.unk_refs));
    let zeroed = r.alloc(size);
    let hr = r.method(ri, "RecordClear", &[zeroed]) as u32;
    let null = r.method(ri, "RecordClear", &[0]) as u32;
    r.line(format!("rc clear again -> {hr:08x} unk={} null -> {null:08x}", r.p.unk_refs));
    // RecordCreate, RecordCreateCopy, RecordDestroy.
    let made = r.method(ri, "RecordCreate", &[]);
    let hex = r.hex(made);
    r.line(format!("rc create -> set taskmem=1 hex={hex}"));
    let hr = r.method(ri, "RecordDestroy", &[made]) as u32;
    r.line(format!("rc destroy -> {hr:08x}"));
    let hr = r.method(ri, "RecordCreateCopy", &[src, slot]) as u32;
    let copy = r.ptr_at(slot);
    let shown = r.show(copy, Some(src));
    r.line(format!("rc createcopy -> {hr:08x} unk={} taskmem=1{shown}", r.p.unk_refs));
    let before = r.p.unk_refs;
    let hr = r.method(ri, "RecordDestroy", &[copy]) as u32;
    // The probe printed the count read before the call (32-bit) or after it.
    r.line(format!("rc destroy copy -> {hr:08x} unk={}", if ptr == 8 { r.p.unk_refs } else { before }));
    r.put_ptr(slot, 1);
    let a = r.method(ri, "RecordCreateCopy", &[0, slot]) as u32;
    let kept_out = r.ptr_at(slot) == 1;
    let b = r.method(ri, "RecordCreateCopy", &[src, 0]) as u32;
    let c = r.method(ri, "RecordDestroy", &[0]) as u32;
    r.line(format!("rc createcopy nullsrc -> {a:08x} out={} nullout -> {b:08x} destroy null -> {c:08x}", if kept_out { "kept" } else { "set" }));
    // GetField, GetFieldNoCopy.
    for nocopy in [false, true] {
        for (name, _) in FIELDS {
            r.get(src, Some(name), nocopy, false);
        }
    }
    r.get(src, Some("L"), false, false);
    r.get(src, Some("IN"), true, false);
    r.get(src, Some("nope"), false, false);
    r.get(src, Some("nope"), true, false);
    r.get(src, None, false, false);
    r.get(src, Some("l"), false, true);
    r.get(src, Some("l"), true, true);
    r.get(0, Some("l"), false, false);
    r.get(0, Some("l"), true, false);
    let held = r.alloc(variant_size(ptr));
    r.set_variant(held, VT_UNKNOWN, UNK);
    r.p.unk_refs += 1;
    let l = r.wide("l");
    let hr = r.method(ri, "GetField", &[src, l, held]) as u32;
    let vt = r.p.mem().u16(held);
    r.line(format!("rc get into held -> {hr:08x} vt={vt} unk={}", r.p.unk_refs));
    // PutField, PutFieldNoCopy.
    let v = r.alloc(variant_size(ptr));
    r.set_variant(v, VT_I4, 7);
    for (flags, name) in [(4, Some("l")), (8, Some("l")), (0, Some("l")), (3, Some("l")), (4, Some("L")), (4, Some("nope")), (4, None)] {
        r.put("i4", src, flags, name, v, false);
    }
    r.put("null", src, 4, Some("l"), 0, false);
    for name in ["v", "e", "c", "d", "b"] {
        r.put("i4", src, 4, Some(name), v, false);
    }
    r.set_variant(v, VT_I4, 300);
    r.put("i4big", src, 4, Some("c"), v, false);
    r.p.mem().put_u16(v, VT_R8);
    r.p.mem().write(v + 8, &2.5f64.to_le_bytes());
    r.put("r8", src, 4, Some("l"), v, false);
    let twelve = r.bstr("12");
    r.set_variant(v, VT_BSTR, twelve);
    for name in ["l", "b", "v", "u"] {
        r.put("bstr", src, 4, Some(name), v, false);
    }
    let xy = r.bstr("xy");
    r.set_variant(v, VT_BSTR, xy);
    r.put("bstr", src, 4, Some("b"), v, true);
    let vv = r.bstr("vv");
    r.set_variant(v, VT_BSTR, vv);
    r.put("bstr", src, 4, Some("v"), v, true);
    r.set_variant(v, VT_UNKNOWN, UNK);
    r.put("unk", src, 4, Some("u"), v, false);
    r.put("unk", src, 8, Some("u"), v, false);
    r.put("unk", src, 4, Some("u"), v, true);
    r.put("unk", src, 4, Some("v"), v, false);
    let refd = r.alloc(4);
    // (the probe's count, 2, by reference)
    let count = r.p.unk_refs as u32;
    r.p.mem().put_u32(refd, count);
    r.set_variant(v, VT_I4 | VT_BYREF, refd);
    r.put("i4ref", src, 4, Some("l"), v, false);
    r.set_variant(v, VT_I4, 8);
    r.put("i4", src, 4, Some("l"), v, true);
    r.put("i4", src, 4, Some("b"), v, true);
    r.p.mem().put_u16(v, VT_NULL);
    r.put("null", src, 4, Some("l"), v, false);
    r.p.mem().put_u16(v, VT_EMPTY);
    r.put("empty", src, 4, Some("b"), v, false);
    let inner = r.alloc(64);
    r.p.mem().put_u32(inner + u64::from(r.in_off[0]), 41);
    let pi = r.bstr("pi");
    r.put_ptr(inner + u64::from(r.in_off[1]), pi);
    r.set_variant(v, VT_RECORD, inner);
    r.put_ptr(v + 8 + p8, r.ri_inner);
    r.put("record", src, 4, Some("in"), v, false);
    let field_s = r.ptr_at(src + u64::from(r.off[6]) + u64::from(r.in_off[1]));
    r.line(format!("rc put record inner s={}", if field_s == pi { "input" } else { "copy" }));
    if ptr == 4 {
        // (64-bit Windows crashes here.)
        r.put_ptr(v + 8 + p8, ri);
        r.put("record-wrong", src, 4, Some("in"), v, false);
    }
    let arr = r.c("SafeArrayCreateVector", &[3, 0, 2]);
    let data = r.ptr_at(arr + if ptr == 8 { 16 } else { 12 });
    r.p.mem().put_u32(data, 66);
    r.set_variant(v, VT_ARRAY | VT_I4, arr);
    r.put("array", src, 4, Some("sa"), v, false);
    let field_sa = r.ptr_at(src + u64::from(r.off[7]));
    r.line(format!("rc put array field={}", if field_sa == arr { "input" } else { "copy" }));
    r.p.mem().put_u16(v, VT_ARRAY | VT_BSTR);
    r.put("array-bstr", src, 4, Some("sa"), v, false);
    // IsMatchingType.
    let same = r.method(ri, "IsMatchingType", &[ri]);
    let twice = r.method(ri, "IsMatchingType", &[ri2]);
    let other = r.method(ri, "IsMatchingType", &[r.ri_inner]);
    let made = r.method(ri, "IsMatchingType", &[rcreated]);
    r.p.take_log();
    let fake = r.method(ri, "IsMatchingType", &[super::super::test_support::REC]);
    let log = r.p.take_log();
    let null = r.method(ri, "IsMatchingType", &[0]);
    assert_eq!(rnone, 0);
    r.line(format!("rc matching same={same} twice={twice} inner={other} created={made} noguid=-1 fake={fake} log={log} null={null}"));
    // GetRecordInfoFromGuids of a record the process has.
    let libid = r.alloc(16);
    r.p.mem().write(libid, &guid(0));
    let rec_guid = r.alloc(16);
    r.p.mem().write(rec_guid, &GUID_REC);
    r.put_ptr(slot, 0);
    let hr = r.c("GetRecordInfoFromGuids", &[libid, 1, 0, 0, rec_guid, slot]) as u32;
    let found = r.ptr_at(slot);
    r.line(format!("rc guids -> {hr:08x} same={} match=1 tisame=1", u8::from(found == ri)));
    for (major, minor, what) in [(2, 0, "2.0"), (1, 5, "1.5")] {
        let hr = r.c("GetRecordInfoFromGuids", &[libid, major, minor, 0, rec_guid, slot]) as u32;
        r.line(format!("rc guids {what} -> {hr:08x}"));
    }
    let hr = r.c("GetRecordInfoFromGuids", &[libid, 1, 0, 0, rec_guid, 0]) as u32;
    r.line(format!("rc guids nullout -> {hr:08x}"));
    // A VARIANT and a SAFEARRAY of the record.
    r.fill(src);
    let a = r.alloc(variant_size(ptr));
    let b = r.alloc(variant_size(ptr));
    r.set_variant(a, VT_RECORD, src);
    r.put_ptr(a + 8 + p8, ri);
    let hr = r.c("VariantCopy", &[b, a]) as u32;
    let (rec, info) = (r.ptr_at(b + 8), r.ptr_at(b + 8 + p8));
    let shown = r.show(rec, Some(src));
    r.line(format!(
        "rc variantcopy -> {hr:08x} rec={} info={} unk={}{shown}",
        if rec == src { "same" } else { "new" },
        if info == ri { "same" } else { "other" },
        r.p.unk_refs
    ));
    let hr = r.c("VariantClear", &[b]) as u32;
    r.line(format!("rc variantclear -> {hr:08x} unk={}", r.p.unk_refs));
    let s = r.c("SafeArrayCreateVectorEx", &[36, 0, 2, ri]);
    let cb = r.p.mem().u32(s + 4);
    let features = r.p.mem().u16(s + 2);
    let data = r.ptr_at(s + if ptr == 8 { 16 } else { 12 });
    let hex = r.hex(data);
    r.line(format!("rc vector -> set cb={cb} feat={features:04x} hex={hex}"));
    let ix = r.alloc(4);
    let hr = r.c("SafeArrayPutElement", &[s, ix, src]) as u32;
    let shown = r.show(data, Some(src));
    r.line(format!("rc vector put -> {hr:08x} unk={}{shown}", r.p.unk_refs));
    r.p.mem().write(dst, &vec![0; size as usize]);
    let hr = r.c("SafeArrayGetElement", &[s, ix, dst]) as u32;
    let shown = r.show(dst, Some(data));
    r.line(format!("rc vector get -> {hr:08x} unk={}{shown}", r.p.unk_refs));
    r.method(ri, "RecordClear", &[dst]);
    let hr = r.c("SafeArrayDestroy", &[s]) as u32;
    r.line(format!("rc vector destroy -> {hr:08x} unk={}", r.p.unk_refs));
    r.method(ri, "RecordClear", &[src]);
    r.line(format!("rc cleared unk={}", r.p.unk_refs));

    // Every line is Windows' (its own reference counts left out).
    let kept: Vec<String> = kept(ptr).lines().map(without_counts).collect();
    for line in r.lines.iter().map(|l| without_counts(l)) {
        assert!(kept.contains(&line), "{ptr}: not Windows': {line}");
    }
    assert!(r.lines.len() > 110, "{}", r.lines.len());
}

/// A line without Windows' counts of its own objects' references, and
/// in a put's line without whether a string put in place of another got
/// the old one's address again (the allocator's choice: Windows' BSTR
/// cache gives "7" the freed "hi"'s place, OTW's heap another).
fn without_counts(line: &str) -> String {
    let mut words: Vec<String> = line.split(' ').filter(|w| !w.starts_with("tirefs=") && !w.starts_with("rirefs=")).map(str::to_string).collect();
    if line.starts_with("rc from ") || line.starts_with("rc twice") {
        words.truncate(if line.starts_with("rc twice") { 3 } else { 6 });
    }
    if line.starts_with("rc put") {
        for w in &mut words {
            *w = w.replace("=same:S:", "=?:S:").replace("=new:S:", "=?:S:").replace(":same:S:", ":?:S:").replace(":new:S:", ":?:S:");
        }
    }
    words.join(" ")
}

#[test]
fn a_record_s_info_is_windows_32() {
    replay(4);
}

#[test]
fn a_record_s_info_is_windows_64() {
    replay(8);
}
