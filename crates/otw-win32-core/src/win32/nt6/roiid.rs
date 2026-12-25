//! `RoGetParameterizedTypeInstanceIID`: the IID of an instance of a
//! parameterized Windows Runtime interface (`IIterable<String>`,
//! `IAsyncOperation<Boolean>`), which the .NET Framework 4.5+ runtime
//! asks for as it loads mscorlib's types that Windows Runtime interop
//! maps (#57).
//!
//! The IID is not looked up anywhere: it is a name-based (version 5)
//! UUID, the SHA-1 of a fixed namespace GUID and the instance's type
//! signature, e.g.
//! `pinterface({faa585ea-6214-4217-afda-7f46de5869b3};string)`. The
//! caller names the type as a list of elements in prefix order
//! (``Windows.Foundation.Collections.IIterable`1``, `String`) and gives a
//! metadata locator: for each name that is not a fundamental type, its
//! `Locate(name, builder)` tells a builder object what the name is (an
//! interface and its GUID, a parameterized interface and its argument
//! count, a struct and its fields, ...). The builder is OTW's: a vtable of
//! built-in entry points (`OTW_RoIid_...`) recording what it was told.
//!
//! For 64-bit callers and 32-bit ones (#444: the .NET Framework's 32-bit
//! runtime asks too). The locator's and builder's methods are `this`
//! calls with pointer-sized arguments; a 32-bit caller's are `stdcall`,
//! each argument (a GUID by reference) one stack slot, and its arrays
//! and vtables hold 4-byte pointers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory, GuestMemoryAt};

const S_OK: u64 = 0;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
/// RO_E_METADATA_NAME_NOT_FOUND: the locator did not know a name.
const RO_E_METADATA_NAME_NOT_FOUND: u64 = 0x8000_000F;

/// The namespace of the IIDs (`wrt_pinterface_namespace`), in the byte
/// order it is hashed in.
const NAMESPACE: [u8; 16] = [0x11, 0xf4, 0x7a, 0xd5, 0x7b, 0x73, 0x42, 0xc0, 0xab, 0xae, 0x87, 0x8b, 0x1e, 0x16, 0xad, 0xee];

/// IRoSimpleMetaDataBuilder's methods, in vtable order, with the
/// arguments each takes after `this` (a GUID goes by reference).
const BUILDER: [(&str, usize); 10] = [
    ("SetWinRtInterface", 1),
    ("SetDelegate", 1),
    ("SetInterfaceGroupSimpleDefault", 3),
    ("SetInterfaceGroupParameterizedDefault", 3),
    ("SetRuntimeClassSimpleDefault", 3),
    ("SetRuntimeClassParameterizedDefault", 3),
    ("SetStruct", 3),
    ("SetEnum", 2),
    ("SetParameterizedInterface", 2),
    ("SetParameterizedDelegate", 2),
];

const PREFIX: &str = "OTW_RoIid_";

/// The builder's entry points, for the thunk table.
pub fn entry_names() -> Vec<String> {
    BUILDER.iter().map(|(method, _)| format!("{PREFIX}{method}")).collect()
}

pub fn arg_count(name: &str) -> Option<usize> {
    if let Some(method) = name.strip_prefix(PREFIX) {
        return BUILDER.iter().find(|(m, _)| *m == method).map(|(_, count)| count + 1);
    }
    Some(match name {
        "RoGetParameterizedTypeInstanceIID" => 5,
        "RoFreeParameterizedTypeExtra" | "RoParameterizedTypeExtraGetTypeSignature" => 1,
        _ => return None,
    })
}

/// What a locator said a name is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Located {
    Interface([u8; 16]),
    Delegate([u8; 16]),
    /// A parameterized interface or delegate (both sign as `pinterface`)
    /// and how many type arguments follow it.
    Parameterized([u8; 16], u32),
    /// A runtime class (`rc`) or interface group (`ig`) and its default
    /// interface: a GUID, or a parameterized one's elements.
    Class { group: bool, name: String, default: DefaultInterface },
    Struct { name: String, fields: Vec<String> },
    Enum { name: String, base: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DefaultInterface {
    Simple([u8; 16]),
    Parameterized(Vec<String>),
}

#[derive(Default)]
struct State {
    /// The builder object (its vtable is the builder's entry points).
    builder: u32,
    /// What the builder was last told.
    located: Option<Located>,
}

/// The signature of a fundamental type, by its Windows Runtime name.
pub fn fundamental(name: &str) -> Option<&'static str> {
    Some(match name {
        "UInt8" => "u1",
        "Int16" => "i2",
        "UInt16" => "u2",
        "Int32" => "i4",
        "UInt32" => "u4",
        "Int64" => "i8",
        "UInt64" => "u8",
        "Single" => "f4",
        "Double" => "f8",
        "Boolean" => "b1",
        "Char16" => "c2",
        "String" => "string",
        "Guid" => "g16",
        "Object" => "cinterface(IInspectable)",
        _ => return None,
    })
}

/// A GUID (as it is in memory) as a signature writes it:
/// `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}`, lower case.
pub fn guid_text(g: &[u8; 16]) -> String {
    let d1 = u32::from_le_bytes([g[0], g[1], g[2], g[3]]);
    let d2 = u16::from_le_bytes([g[4], g[5]]);
    let d3 = u16::from_le_bytes([g[6], g[7]]);
    let tail: String = g[10..].iter().map(|b| format!("{b:02x}")).collect();
    format!("{{{d1:08x}-{d2:04x}-{d3:04x}-{:02x}{:02x}-{tail}}}", g[8], g[9])
}

/// The IID of a type signature: a version 5 UUID in the Windows Runtime's
/// namespace, as it is in memory.
pub fn iid_of(signature: &str) -> [u8; 16] {
    let mut data = NAMESPACE.to_vec();
    data.extend_from_slice(signature.as_bytes());
    let hash = crate::win32::hash::sha1(&data);
    let mut b = [0u8; 16];
    b.copy_from_slice(&hash[..16]);
    b[6] = (b[6] & 0x0F) | 0x50;
    b[8] = (b[8] & 0x3F) | 0x80;
    // The hash's bytes are the GUID's in network order: its first three
    // fields are stored little-endian.
    b[0..4].reverse();
    b[4..6].reverse();
    b[6..8].reverse();
    b
}

/// The signature of the type the elements from `*at` name, asking
/// `locate` what each name that is not fundamental is.
pub fn signature(names: &[String], at: &mut usize, locate: &mut dyn FnMut(&str) -> Result<Located, u64>) -> Result<String, u64> {
    let name = names.get(*at).ok_or(E_INVALIDARG)?.clone();
    *at += 1;
    if let Some(sig) = fundamental(&name) {
        return Ok(sig.to_owned());
    }
    Ok(match locate(&name)? {
        Located::Interface(g) => guid_text(&g),
        Located::Delegate(g) => format!("delegate({})", guid_text(&g)),
        Located::Parameterized(g, count) => {
            let mut text = format!("pinterface({}", guid_text(&g));
            for _ in 0..count {
                text.push(';');
                text.push_str(&signature(names, at, locate)?);
            }
            text.push(')');
            text
        }
        Located::Class { group, name, default } => {
            let default = match default {
                DefaultInterface::Simple(g) => guid_text(&g),
                DefaultInterface::Parameterized(elements) => signature(&elements, &mut 0, locate)?,
            };
            format!("{}({name};{default})", if group { "ig" } else { "rc" })
        }
        Located::Struct { name, fields } => {
            let mut text = format!("struct({name}");
            for field in &fields {
                text.push(';');
                text.push_str(&signature(core::slice::from_ref(field), &mut 0, locate)?);
            }
            text.push(')');
            text
        }
        Located::Enum { name, base } => format!("enum({name};{})", fundamental(&base).unwrap_or("i4")),
    })
}

fn wide(memory: &mut dyn GuestMemory, va: u64) -> String {
    String::from_utf16_lossy(&unicode::read_wstr_at(memory, va))
}

/// `count` wide strings from an array of pointers (of the process's
/// width). The array, the strings and the GUIDs ([`guid`]) at their whole
/// addresses: a 64-bit program's may be above 4 GiB (#2028).
fn wide_array(memory: &mut dyn GuestMemory, array: u64, count: u64) -> Vec<String> {
    let width = u64::from(memory.ptr_size());
    (0..count.min(256))
        .map(|i| {
            let at = memory.read_ptr_at(array + i * width).unwrap_or(0);
            wide(memory, at)
        })
        .collect()
}

fn guid(memory: &mut dyn GuestMemory, va: u64) -> [u8; 16] {
    let mut g = [0u8; 16];
    if let Some(bytes) = memory.read_bytes_at(va, 16) {
        g.copy_from_slice(&bytes);
    }
    g
}

/// The builder object, made the first time.
fn builder(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let made = ctx.shared.borrow().ext.get::<State>().builder;
    if made != 0 {
        return made;
    }
    let names = entry_names();
    let width = memory.ptr_size();
    let table = ctx.shared.borrow_mut().heap.alloc(width * names.len() as u32 + 16).unwrap_or(0);
    for (index, name) in names.iter().enumerate() {
        let _ = memory.write_ptr(table + width * index as u32, u64::from(ctx.builtin_proc(name)));
    }
    let object = table + width * names.len() as u32;
    let _ = memory.write_ptr(object, u64::from(table));
    ctx.shared.borrow_mut().ext.get_mut::<State>().builder = object;
    object
}

/// IRoMetaDataLocator::Locate(name, builder) of the caller's locator.
fn locate(ctx: &ApiContext, memory: &mut dyn GuestMemory, locator: u64, name: &str) -> Result<Located, u64> {
    let builder = builder(ctx, memory);
    let units: Vec<u16> = name.encode_utf16().collect();
    let text = ctx.shared.borrow_mut().heap.alloc(2 * units.len() as u32 + 2).ok_or(E_OUTOFMEMORY)?;
    unicode::write_wide(memory, text, &units, true);
    ctx.shared.borrow_mut().ext.get_mut::<State>().located = None;
    // The locator's vtable and method whole (#1653).
    let table = crate::win32::nt6::typeinfo::read_ptr(memory, locator);
    let method = if table == 0 { 0 } else { crate::win32::nt6::typeinfo::read_ptr(memory, table) };
    let result = memory.call_guest_at(method, &[locator, u64::from(text), u64::from(builder)]).unwrap_or(E_INVALIDARG);
    ctx.shared.borrow_mut().heap.free(text);
    let located = ctx.shared.borrow_mut().ext.get_mut::<State>().located.take();
    if trace() {
        eprintln!("[roiid] Locate {name:?} = {result:#x} {located:?}");
    }
    if result as u32 as i32 >= 0 {
        located.ok_or(RO_E_METADATA_NAME_NOT_FOUND)
    } else {
        Err(result as u32 as u64)
    }
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_COM").is_some()
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    if let Some(method) = name.strip_prefix(PREFIX) {
        let located = match method {
            "SetWinRtInterface" => Located::Interface(guid(memory, arg(1))),
            "SetDelegate" => Located::Delegate(guid(memory, arg(1))),
            "SetInterfaceGroupSimpleDefault" | "SetRuntimeClassSimpleDefault" => Located::Class {
                group: method.contains("Group"),
                name: wide(memory, arg(1)),
                default: DefaultInterface::Simple(guid(memory, arg(3))),
            },
            "SetInterfaceGroupParameterizedDefault" | "SetRuntimeClassParameterizedDefault" => Located::Class {
                group: method.contains("Group"),
                name: wide(memory, arg(1)),
                default: DefaultInterface::Parameterized(wide_array(memory, arg(3), arg(2))),
            },
            "SetStruct" => Located::Struct { name: wide(memory, arg(1)), fields: wide_array(memory, arg(3), arg(2)) },
            "SetEnum" => Located::Enum { name: wide(memory, arg(1)), base: wide(memory, arg(2)) },
            "SetParameterizedInterface" | "SetParameterizedDelegate" => Located::Parameterized(guid(memory, arg(1)), arg(2) as u32),
            _ => return None,
        };
        ctx.shared.borrow_mut().ext.get_mut::<State>().located = Some(located);
        return Some(S_OK);
    }
    Some(match name {
        // (element count, elements, locator, &iid, &extra)
        "RoGetParameterizedTypeInstanceIID" => {
            let names = wide_array(memory, arg(1), arg(0));
            if names.is_empty() || arg(2) == 0 || arg(3) == 0 {
                return Some(E_INVALIDARG);
            }
            let locator = arg(2);
            let mut at = 0;
            let signature = match signature(&names, &mut at, &mut |name| locate(ctx, memory, locator, name)) {
                Ok(text) if at == names.len() => text,
                Ok(_) => return Some(E_INVALIDARG),
                Err(code) => return Some(code),
            };
            if trace() {
                eprintln!("[roiid] {names:?}: {signature}");
            }
            // (The outs whole: a 64-bit program's may be above 4 GiB, #2028.)
            let _ = memory.write_bytes_at(arg(3), &iid_of(&signature));
            if arg(4) != 0 {
                // The extra: the signature, for
                // RoParameterizedTypeExtraGetTypeSignature.
                let text = ctx.shared.borrow_mut().heap.alloc(signature.len() as u32 + 1).unwrap_or(0);
                if text != 0 {
                    let _ = memory.write_bytes(text, signature.as_bytes());
                    let _ = memory.write_bytes(text + signature.len() as u32, &[0]);
                }
                let _ = memory.write_ptr_at(arg(4), u64::from(text));
            }
            S_OK
        }
        "RoParameterizedTypeExtraGetTypeSignature" => arg(0),
        "RoFreeParameterizedTypeExtra" => {
            // (OTW's extras are below 4 GiB: one above is none of them,
            // though its low half may be another block, #2028.)
            if let Ok(extra @ 1..) = u32::try_from(arg(0)) {
                ctx.shared.borrow_mut().heap.free(extra);
            }
            0
        }
        _ => return None,
    })
}

#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    fn guid_from(text: &str) -> [u8; 16] {
        let hex: String = text.chars().filter(char::is_ascii_hexdigit).collect();
        let b: Vec<u8> = (0..16).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
        let mut g = [0u8; 16];
        g.copy_from_slice(&b);
        g[0..4].reverse();
        g[4..6].reverse();
        g[6..8].reverse();
        g
    }

    const IITERABLE: &str = "faa585ea-6214-4217-afda-7f46de5869b3";
    const IASYNC_OPERATION: &str = "9fc2b0bb-e446-44e2-aa61-9cab8f636af2";
    const IKEY_VALUE_PAIR: &str = "02b51929-c1c4-4a7e-8940-0312b5c18500";

    /// A locator that knows the generic interfaces above and one interface.
    fn locator(name: &str) -> Result<Located, u64> {
        Ok(match name {
            "Windows.Foundation.Collections.IIterable`1" => Located::Parameterized(guid_from(IITERABLE), 1),
            "Windows.Foundation.IAsyncOperation`1" => Located::Parameterized(guid_from(IASYNC_OPERATION), 1),
            "Windows.Foundation.Collections.IKeyValuePair`2" => Located::Parameterized(guid_from(IKEY_VALUE_PAIR), 2),
            "Windows.Foundation.IStringable" => Located::Interface(guid_from("96369f54-8eb6-48f0-abce-c1b211e627c3")),
            "Windows.Foundation.Point" => Located::Struct { name: "Windows.Foundation.Point".into(), fields: vec!["Single".into(), "Single".into()] },
            "Windows.Foundation.AsyncStatus" => Located::Enum { name: "Windows.Foundation.AsyncStatus".into(), base: "Int32".into() },
            _ => return Err(RO_E_METADATA_NAME_NOT_FOUND),
        })
    }

    fn sig(names: &[&str]) -> Result<String, u64> {
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        let mut at = 0;
        signature(&names, &mut at, &mut locator)
    }

    #[test]
    fn signatures_name_the_type_in_prefix_order() {
        assert_eq!(sig(&["Windows.Foundation.Collections.IIterable`1", "String"]).unwrap(), format!("pinterface({{{IITERABLE}}};string)"));
        assert_eq!(
            sig(&["Windows.Foundation.Collections.IKeyValuePair`2", "String", "Windows.Foundation.Collections.IIterable`1", "Int32"]).unwrap(),
            format!("pinterface({{{IKEY_VALUE_PAIR}}};string;pinterface({{{IITERABLE}}};i4))")
        );
        assert_eq!(
            sig(&["Windows.Foundation.Collections.IIterable`1", "Windows.Foundation.IStringable"]).unwrap(),
            format!("pinterface({{{IITERABLE}}};{{96369f54-8eb6-48f0-abce-c1b211e627c3}})")
        );
        assert_eq!(
            sig(&["Windows.Foundation.Collections.IIterable`1", "Windows.Foundation.Point"]).unwrap(),
            format!("pinterface({{{IITERABLE}}};struct(Windows.Foundation.Point;f4;f4))")
        );
        assert_eq!(
            sig(&["Windows.Foundation.IAsyncOperation`1", "Windows.Foundation.AsyncStatus"]).unwrap(),
            format!("pinterface({{{IASYNC_OPERATION}}};enum(Windows.Foundation.AsyncStatus;i4))")
        );
        assert_eq!(sig(&["Object"]).unwrap(), "cinterface(IInspectable)");
        // A name nobody knows; too few arguments.
        assert_eq!(sig(&["Unknown.Type"]), Err(RO_E_METADATA_NAME_NOT_FOUND));
        assert_eq!(sig(&["Windows.Foundation.Collections.IIterable`1"]), Err(E_INVALIDARG));
    }

    /// A 32-bit caller (#444): its array of names holds 4-byte pointers,
    /// its locator's Locate is a stdcall method that tells the builder
    /// (a vtable of 4-byte entries) what the name is.
    #[test]
    fn a_32_bit_caller_gets_the_iid_too() {
        struct Process<'a> {
            ctx: &'a ApiContext,
            bytes: std::collections::BTreeMap<u32, u8>,
            located: Vec<String>,
        }
        const LOCATOR: u32 = 0x9000;
        const LOCATE: u32 = 0x7000_0000;
        const GUID_AT: u32 = 0x9100;
        impl GuestMemory for Process<'_> {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                for (i, b) in bytes.iter().enumerate() {
                    self.bytes.insert(va + i as u32, *b);
                }
                Some(())
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.write_bytes(va, &value.to_le_bytes())
            }
            fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
                // IRoMetaDataLocator::Locate(this, name, builder).
                assert_eq!((func, args.len(), args[0]), (u64::from(LOCATE), 3, u64::from(LOCATOR)));
                let name = wide(self, args[1]);
                self.located.push(name.clone());
                if name != "Windows.Foundation.Collections.IIterable`1" {
                    return Some(RO_E_METADATA_NAME_NOT_FOUND);
                }
                // The builder's vtable: 4-byte entries.
                let table = self.read_u32(args[2] as u32).unwrap();
                assert_eq!(self.read_u32(table + 4 * 8), Some(self.ctx.builtin_proc("OTW_RoIid_SetParameterizedInterface")));
                let _ = self.write_bytes(GUID_AT, &guid_from(IITERABLE));
                let ctx = self.ctx;
                call(ctx, self, "OTW_RoIid_SetParameterizedInterface", &[args[2], u64::from(GUID_AT), 1])
            }
        }
        let ctx = ApiContext::default();
        let mut memory = Process { ctx: &ctx, bytes: Default::default(), located: Vec::new() };
        let _ = memory.write_u32(LOCATOR, LOCATOR + 0x10);
        let _ = memory.write_u32(LOCATOR + 0x10, LOCATE);
        let (generic, string) = (0xA000, 0xA100);
        unicode::write_wide(&mut memory, generic, &"Windows.Foundation.Collections.IIterable`1".encode_utf16().collect::<Vec<_>>(), true);
        unicode::write_wide(&mut memory, string, &"String".encode_utf16().collect::<Vec<_>>(), true);
        let names = 0xA200;
        let _ = memory.write_u32(names, generic);
        let _ = memory.write_u32(names + 4, string);
        let iid = 0xA300;
        assert_eq!(call(&ctx, &mut memory, "RoGetParameterizedTypeInstanceIID", &[2, u64::from(names), u64::from(LOCATOR), u64::from(iid), 0]), Some(S_OK));
        let got: [u8; 16] = memory.read_bytes(iid, 16).unwrap().try_into().unwrap();
        assert_eq!(guid_text(&got), "{e2fcc7c1-3bfc-5a0b-b2b0-72e769d1cb7e}", "IIterable<String>");
        assert_eq!(memory.located, ["Windows.Foundation.Collections.IIterable`1"], "String is fundamental");
        // The builder's methods pop `this` and their arguments.
        assert_eq!(arg_count("OTW_RoIid_SetParameterizedInterface"), Some(3));
        assert_eq!(crate::win32::x86::arg_count("KERNEL32.dll", "OTW_RoIid_SetStruct"), Some(4));
    }

    #[test]
    fn the_iid_is_a_version_5_uuid_of_the_signature() {
        // Windows' own IIDs for these instances (windows.foundation.collections.h).
        let iterable_of_string = iid_of(&format!("pinterface({{{IITERABLE}}};string)"));
        assert_eq!(guid_text(&iterable_of_string), "{e2fcc7c1-3bfc-5a0b-b2b0-72e769d1cb7e}");
        let async_boolean = iid_of(&format!("pinterface({{{IASYNC_OPERATION}}};b1)"));
        assert_eq!(guid_text(&async_boolean), "{cdb5efb3-5788-509d-9be1-71ccb8a3362a}");
        assert_eq!(guid_text(&guid_from(IITERABLE)), format!("{{{IITERABLE}}}"));
    }
}
