//! PROPSYS's conversions against what Windows gave `propv2773.cpp`
//! (`testdata/propv2773-windows.txt`): each kept value made again in the
//! memory of a 64-bit and of a 32-bit program, and asked through the DLL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/propv2773-windows.txt");

const VARIANT: u64 = 0x1000;
const OUT: u64 = 0x1100;

/// The rows for programs of `ptr` bytes a pointer: the shared ones and
/// their width's own.
fn rows(ptr: u32) -> Vec<&'static str> {
    let mut width = 0;
    let mut out = Vec::new();
    for line in WINDOWS.lines() {
        match line {
            "# x64" => width = 8,
            "# x86" => width = 4,
            _ if line.starts_with('#') => width = 0,
            _ if width == 0 || width == ptr => out.push(line),
            _ => {}
        }
    }
    out
}

struct Program {
    ctx: ApiContext,
    m: Sparse,
}

impl Program {
    fn new(ptr: u32) -> Program {
        Program { ctx: ApiContext::default(), m: Sparse::new(ptr) }
    }

    fn mem(&mut self) -> Mem<'_> {
        Mem::new(&self.ctx, &mut self.m)
    }

    /// A call as the program's import makes it, by the DLL's name.
    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        use crate::win32::dlls::Dll;
        let import = ImportName::ByName(name.into());
        let answer = if self.m.ptr_size() == 8 {
            assert_eq!(DLL.arg_count64("PROPSYS.dll", &import), Some(Some(args.len())));
            DLL.call64(&self.ctx, &mut self.m, "PROPSYS.dll", &import, args)
        } else {
            let args: Vec<u32> = args.iter().map(|&arg| arg as u32).collect();
            DLL.late32_call(&self.ctx, &mut self.m, "propsys.dll", &import, &args)
        };
        let outcome = answer.flatten().expect(name);
        assert_eq!(outcome.arg_count, args.len(), "{name}");
        outcome.value
    }

    /// The bytes of one value of type `vt` written `text` (a string, made
    /// here, is its pointer).
    fn bytes(&mut self, vt: u16, text: &str) -> Vec<u8> {
        let plain = characters(text);
        let mut mem = self.mem();
        let ptr = mem.ptr as usize;
        let at = match vt {
            VT_LPSTR | VT_LPWSTR | value::VT_BSTR | VT_CLSID if text == "null" => 0,
            value::VT_BSTR => mem.alloc_bstr(&plain),
            VT_LPWSTR => {
                let at = mem.alloc(2 * plain.len() as u32 + 2);
                put_text(&mut mem, at, &plain);
                at
            }
            VT_LPSTR => {
                let at = mem.alloc(plain.len() as u32 + 1);
                mem.write(at, &plain.iter().map(|&unit| unit as u8).chain([0]).collect::<Vec<u8>>());
                at
            }
            VT_CLSID => {
                let at = mem.alloc(16);
                mem.write(at, &crate::win32::shell::parse_guid(text).unwrap());
                at
            }
            _ => return u64::from_str_radix(text, 16).unwrap().to_le_bytes().to_vec(),
        };
        at.to_le_bytes()[..ptr].to_vec()
    }

    /// The PROPVARIANT the row's `spec` writes, at `VARIANT`.
    fn make(&mut self, spec: &str) {
        let (vt, text) = spec.split_once(':').unwrap();
        let vt = u16::from_str_radix(vt, 16).unwrap();
        let base = vt & 0xFFF;
        let ptr = u64::from(self.m.ptr_size());
        self.mem().write(VARIANT, &[0; 24]);
        self.mem().put_u16(VARIANT, vt);
        let field = VARIANT + 8;
        if vt & (VT_VECTOR | VT_ARRAY) == 0 {
            let bytes = self.bytes(base, text);
            if vt & VT_BYREF == 0 {
                self.mem().write(field, &bytes);
            } else {
                let at = self.mem().alloc(8);
                self.mem().write(at, &bytes);
                self.mem().put_ptr(field, at);
            }
            return;
        }
        let parts: Vec<&str> = if text == "none" { Vec::new() } else { text.split('|').collect() };
        let size = element_size(base, ptr as u32).unwrap_or(16);
        let data = self.mem().alloc(16 + size * parts.len() as u32);
        for (i, part) in parts.iter().enumerate() {
            let bytes = if base == VT_CLSID { crate::win32::shell::parse_guid(part).unwrap().to_vec() } else { self.bytes(base, part) };
            self.mem().write(data + i as u64 * u64::from(size), &bytes[..size as usize]);
        }
        if vt & VT_VECTOR != 0 {
            self.mem().put_u32(field, parts.len() as u32);
            self.mem().put_ptr(field + ptr, data);
            return;
        }
        let array = crate::win32::oleaut::call(&self.ctx, &mut self.m, "SafeArrayCreateVector", crate::win32::oleaut::abi::Raw::Wide(&[base.into(), 0, parts.len() as u64])).unwrap();
        let held = self.mem().read(data, size as usize * parts.len());
        let into = self.mem().ptr_at(array + if ptr == 8 { 16 } else { 12 });
        self.mem().write(into, &held);
        self.mem().put_ptr(field, array);
    }

    /// What the three functions give, as the row says it. `crash` is what
    /// it says where Windows reads through NULL: E_INVALIDARG here.
    fn row(&mut self, spec: &str, crash: [bool; 2]) -> String {
        self.make(spec);
        self.mem().write(OUT, &[0xCC; 512]);
        let hr = self.call("PropVariantToString", &[VARIANT, OUT, 256]);
        let text = self.mem().wide(OUT).unwrap();
        self.mem().put_ptr(OUT, 0x77);
        assert_eq!(self.call("PropVariantToStringAlloc", &[VARIANT, OUT]), hr, "{spec}");
        let allocated = self.mem().ptr_at(OUT);
        assert_eq!(self.mem().wide(allocated), (hr == S_OK).then(|| text.clone()), "{spec}");
        let string = match hr {
            S_OK => format!("'{}'", shown(&text)),
            E_INVALIDARG if crash[0] => "crash".into(),
            _ => {
                assert!(text.is_empty(), "{spec}");
                format!("{hr:08x}")
            }
        };
        self.mem().write(OUT, &[0xCC; 16]);
        let hr = self.call("PropVariantToGUID", &[VARIANT, OUT]);
        let guid: String = self.mem().read(OUT, 16).iter().map(|b| format!("{b:02x}")).collect();
        let zero = guid.bytes().all(|b| b == b'0');
        let guid = match hr {
            E_INVALIDARG if crash[1] => "crash".into(),
            S_OK if zero => "zero".into(),
            S_OK => guid,
            E_INVALIDARG if zero => "-".into(),
            _ => format!("{hr:08x} {guid}"),
        };
        self.mem().put_u32(OUT, 0xCCCC_CCCC);
        let hr = self.call("PropVariantToUInt32", &[VARIANT, OUT]);
        let number = self.mem().u32(OUT);
        let number = if hr == S_OK {
            format!("{number:x}")
        } else {
            assert_eq!(number, 0, "{spec}");
            format!("!{hr:08x}")
        };
        format!("{spec} = {string} | {guid} | {number}")
    }
}

/// A written text's characters: `%XX` is one.
fn characters(text: &str) -> Vec<u16> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '%' {
            out.push(u16::from_str_radix(&rest[1..3], 16).unwrap());
            rest = &rest[3..];
        } else {
            out.push(c as u16);
            rest = &rest[1..];
        }
    }
    out
}

/// Characters as the probe prints them: `%XXXX` what is not plain ASCII.
fn shown(text: &[u16]) -> String {
    text.iter()
        .map(|&unit| match unit {
            0x20..=0x7E if unit != u16::from(b'%') => char::from(unit as u8).to_string(),
            _ => format!("%{unit:04x}"),
        })
        .collect()
}

#[test]
fn every_kept_value_is_converted_as_on_windows() {
    for ptr in [8, 4] {
        let mut asked = 0;
        for line in rows(ptr).into_iter().filter(|line| !line.starts_with("small ")) {
            let (spec, wanted) = line.rsplit_once(" = ").unwrap();
            let crash = [wanted.starts_with("crash"), wanted.contains("| crash |")];
            assert_eq!(Program::new(ptr).row(spec, crash), line, "{ptr}-byte pointers");
            asked += 1;
        }
        assert!(asked > 130, "{asked}");
    }
}

#[test]
fn a_small_buffer_gets_what_fits_and_its_end() {
    for ptr in [8, 4] {
        for line in rows(ptr).into_iter().filter_map(|line| line.strip_prefix("small ")) {
            let (asked, _) = line.rsplit_once(" = ").unwrap();
            let (spec, count) = asked.rsplit_once(' ').unwrap();
            let mut p = Program::new(ptr);
            p.make(spec);
            p.mem().write(OUT, &[0xCC; 80]);
            let hr = p.call("PropVariantToString", &[VARIANT, OUT, count.parse().unwrap()]);
            let units: Vec<u16> = p.mem().read(OUT, 80).chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let units: String = units
                .iter()
                .map(|&unit| match unit {
                    0 => "@".into(),
                    0xCCCC => "#".into(),
                    _ => shown(&[unit]),
                })
                .collect();
            assert_eq!(format!("{asked} = {hr:08x} {units}"), line, "{ptr}-byte pointers");
        }
    }
}

/// LosslessCut's notification puts its activator's CLSID in a shortcut so
/// (#3020).
#[test]
fn a_clsid_becomes_a_value_with_its_own_copy() {
    let guid: Vec<u8> = (1..=16).collect();
    for ptr in [8, 4] {
        let mut p = Program::new(ptr);
        let clsid = p.mem().alloc(16);
        p.mem().write(clsid, &guid);
        p.mem().write(VARIANT, &[0xCC; 32]);
        assert_eq!(p.call("InitPropVariantFromCLSID", &[clsid, VARIANT]), S_OK);
        let size = 8 + 2 * ptr as usize;
        let made = p.mem().read(VARIANT, 32);
        assert_eq!(made[..8], [VT_CLSID as u8, 0, 0, 0, 0, 0, 0, 0]);
        assert!(made[8 + ptr as usize..size].iter().all(|&b| b == 0));
        assert!(made[size..].iter().all(|&b| b == 0xCC), "only the structure is written");
        // The caller's GUID may go: the value has a copy.
        p.mem().write(clsid, &[0; 16]);
        assert_eq!(p.call("PropVariantToGUID", &[VARIANT, OUT]), S_OK);
        assert_eq!(p.mem().read(OUT, 16), guid);
        assert_eq!(p.call("InitPropVariantFromCLSID", &[0, VARIANT]), E_INVALIDARG);
        assert_eq!(p.call("InitPropVariantFromCLSID", &[clsid, 0]), E_INVALIDARG);
    }
}

#[test]
fn a_blob_is_its_own_bytes_in_hex_and_null_pointers_are_refused() {
    for ptr in [8, 4] {
        let mut p = Program::new(ptr);
        let data = p.mem().alloc(8);
        p.mem().write(data, &[0x00, 0x1A, 0xFF, 0x77]);
        p.mem().put_u16(VARIANT, VT_BLOB);
        p.mem().put_u32(VARIANT + 8, 3);
        p.mem().put_ptr(VARIANT + 8 + u64::from(ptr), data);
        assert_eq!(p.call("PropVariantToString", &[VARIANT, OUT, 64]), S_OK);
        assert_eq!(shown(&p.mem().wide(OUT).unwrap()), "001AFF");
        for (name, args) in [
            ("PropVariantToString", vec![VARIANT, 0, 64]),
            ("PropVariantToStringAlloc", vec![VARIANT, 0]),
            ("PropVariantToGUID", vec![VARIANT, 0]),
            ("PropVariantToUInt32", vec![VARIANT, 0]),
            ("PropVariantToUInt32", vec![0, OUT]),
        ] {
            assert_eq!(p.call(name, &args), E_INVALIDARG, "{name}");
        }
        // Another DLL's function of the name is not this one.
        use crate::win32::dlls::Dll;
        assert!(DLL.arg_count64("ole32.dll", &ImportName::ByName("PropVariantToString".into())).is_none());
        assert!(DLL.late32_arg_count("propsys.dll", &ImportName::ByName("PropVariantToBuffer".into())).is_none());
    }
}
