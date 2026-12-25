//! CRYPT32's OID function sets and subject interface packages, as IE5's
//! CryptoAPI DLLs use them (#431).
//!
//! A set is a function's name (`CryptDllEncodeObject`, ...); its
//! functions, one per OID and encoding, are either installed in the
//! process by a DLL (CryptInstallOIDFunctionAddress) or registered under
//! `Cryptography\OID\EncodingType n\function\OID` with their DLL, loaded
//! when asked for (CryptGetOIDFunctionAddress). A function's DEFAULT key
//! lists DLLs that serve any OID (CryptGetDefaultOIDDllList,
//! CryptGetDefaultOIDFunctionAddress). A subject interface package
//! (SIP) is five such functions under a file type's GUID
//! (CryptSIPLoad); CryptSIPRetrieveSubjectGuid names a file's type.
//!
//! Each behaviour here is as Windows showed it
//! (scripts/windows-oracle/oid431.c, Windows 10.0.26100 and Server 2022).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::win32::register::{dll_list, OID_KEY};
use crate::win32::{nt6::read_text_at, registry, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_MORE_DATA: u32 = 234;
/// TRUST_E_SUBJECT_FORM_UNKNOWN: no SIP knows the file or GUID.
pub const SUBJECT_FORM_UNKNOWN: u32 = 0x800B_0003;
/// CryptInstallOIDFunctionAddress: before the functions installed so far.
const INSTALL_BEFORE: u32 = 1;
/// CryptGetOIDFunctionAddress: only the installed functions.
const INSTALLED_ONLY: u32 = 1;
/// CryptEnumOIDFunction: any encoding.
const ANY_ENCODING: u32 = 0xFFFF_FFFF;

/// The encoding a function is kept under: the certificate encoding, or
/// the message encoding when there is none (Windows finds a function
/// installed for 1 with 1, 0x10000 and 0x10001; not with 0 or 2).
pub fn encoding_of(encoding: u32) -> u32 {
    match encoding & 0xFFFF {
        0 => encoding >> 16,
        cert => cert,
    }
}

/// An OID as a function is kept under: a number below 0x10000, or text
/// (`#n` is the number n).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Oid {
    Number(u32),
    Text(String),
}

impl Oid {
    /// The OID a program's LPCSTR stands for, whole: a value below
    /// 0x10000 is a number (a 64-bit program's string above 4 GiB whose
    /// low half is below it is text, #2028).
    pub fn of(memory: &mut dyn GuestMemory, va: u64) -> Self {
        if va < 0x1_0000 {
            return Oid::Number(va as u32);
        }
        Self::parse(&read_text_at(memory, va, false))
    }

    pub fn parse(text: &str) -> Self {
        match text.strip_prefix('#').and_then(|n| n.parse().ok()) {
            Some(n) => Oid::Number(n),
            None => Oid::Text(text.to_string()),
        }
    }

    /// The registry key's name.
    pub fn key(&self) -> String {
        match self {
            Oid::Number(n) => format!("#{n}"),
            Oid::Text(text) => text.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Installed {
    function: String,
    encoding: u32,
    oid: Oid,
    /// The function's whole address (a 64-bit program's may be above
    /// 4 GiB).
    address: u64,
}

/// A process's function sets and installed functions.
#[derive(Debug, Default)]
pub struct OidFunctions {
    /// Each set's name, by handle.
    sets: BTreeMap<u32, String>,
    installed: Vec<Installed>,
    /// CryptGetDefaultOIDFunctionAddress's handles: the DLL list's index
    /// each stands for.
    defaults: BTreeMap<u32, usize>,
}

impl OidFunctions {
    /// The set of `name`, if made: one handle per name (Windows gives
    /// the same).
    pub fn set(&self, name: &str) -> Option<u32> {
        self.sets.iter().find(|(_, n)| n.as_str() == name).map(|(&handle, _)| handle)
    }

    pub fn add_set(&mut self, name: &str, handle: u32) {
        self.sets.insert(handle, name.to_string());
    }

    pub fn name(&self, set: u32) -> Option<String> {
        self.sets.get(&set).cloned()
    }

    pub fn install(&mut self, function: &str, encoding: u32, entries: Vec<(Oid, u64)>, flags: u32) {
        let new = entries.into_iter().map(|(oid, address)| Installed { function: function.to_string(), encoding: encoding_of(encoding), oid, address });
        if flags & INSTALL_BEFORE != 0 {
            let mut list: Vec<_> = new.collect();
            list.append(&mut self.installed);
            self.installed = list;
        } else {
            self.installed.extend(new);
        }
    }

    /// The installed function of `function` for the encoding and OID.
    pub fn installed(&self, function: &str, encoding: u32, oid: &Oid) -> Option<u64> {
        let encoding = encoding_of(encoding);
        self.installed.iter().find(|f| f.function == function && f.encoding == encoding && &f.oid == oid).map(|f| f.address)
    }
}

/// The registry key of a function: `...\EncodingType n\function`.
pub fn function_key(encoding: u32, function: &str) -> String {
    format!("{OID_KEY}\\EncodingType {}\\{function}", encoding_of(encoding))
}

/// A registered function's DLL and its name in it (the set's name when
/// the key names none).
pub fn registered(encoding: u32, function: &str, oid: &Oid) -> Option<(String, String)> {
    let key = format!("{}\\{}", function_key(encoding, function), oid.key());
    let text = |value: &str| registry::query(&key, value).map(|(_, data)| String::from_utf8_lossy(&data).into_owned());
    let dll = text("Dll").filter(|dll| !dll.is_empty())?;
    Some((dll, text("FuncName").filter(|f| !f.is_empty()).unwrap_or_else(|| function.to_string())))
}

/// A DLL list as CryptGetDefaultOIDDllList gives it: each name and its
/// terminator, then one more (two for none).
pub fn dll_list_units(list: &[String]) -> Vec<u16> {
    let mut units: Vec<u16> = list.iter().flat_map(|dll| dll.encode_utf16().chain([0])).collect();
    units.push(0);
    if list.is_empty() {
        units.push(0);
    }
    units
}

/// What loads a DLL and finds its functions: the process (or a test).
pub trait Modules {
    fn load(&mut self, dll: &str) -> Option<u32>;
    fn function(&mut self, module: u32, name: &str) -> Option<u32>;
}

/// The function `name` of `dll`: its address and the module.
pub fn load_function(modules: &mut dyn Modules, dll: &str, name: &str) -> Option<(u32, u32)> {
    let module = modules.load(dll)?;
    Some((modules.function(module, name)?, module))
}

/// The process's DLLs, through KERNEL32.
struct Process<'a> {
    ctx: &'a ApiContext,
    memory: &'a mut dyn GuestMemory,
}

impl Process<'_> {
    fn kernel32(&mut self, function: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(self.ctx, self.memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName(function.into()), args, 0)
            .map_or(0, |outcome| outcome.value)
    }

    /// A temporary copy of `text` in the process (ANSI or UTF-16).
    fn with_text<T>(&mut self, text: &str, wide: bool, then: impl FnOnce(&mut Self, u32) -> T) -> T {
        let at = crate::win32::nt6::alloc(self.ctx, crate::win32::nt6::text_units(text, wide) * if wide { 2 } else { 1 } + 2);
        crate::win32::nt6::write_text(self.memory, at, text, wide);
        let result = then(self, at);
        self.ctx.shared.borrow_mut().heap.free(at);
        result
    }

    /// KERNEL32's `function` given the program's arguments whole (a
    /// 64-bit program's file name above 4 GiB, #2028).
    fn kernel32_whole(&mut self, function: &str, args: &[u64]) -> u32 {
        let narrow: Vec<u32> = args.iter().map(|&value| value as u32).collect();
        let (ctx, memory) = (self.ctx, &mut *self.memory);
        crate::win32::x64::with_whole(ctx, args, || {
            crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName(function.into()), &narrow, 0)
        })
        .map_or(0, |outcome| outcome.value)
    }

    /// A file opened by its name, at the program's whole address: GENERIC_READ,
    /// FILE_SHARE_READ | FILE_SHARE_WRITE, OPEN_EXISTING.
    fn open(&mut self, file: u64) -> u32 {
        self.kernel32_whole("CreateFileW", &[file, 0x8000_0000, 3, 0, 3, 0, 0])
    }

    /// The first `size` bytes of a file (open, or opened by name), and
    /// the error opening it gave.
    fn head(&mut self, file: u64, open: Option<u32>, size: u32) -> Result<Vec<u8>, u32> {
        let handle = match open {
            Some(handle) => handle,
            None => self.open(file),
        };
        if handle == 0 || handle == u32::MAX {
            return Err(self.ctx.shared.borrow().last_error);
        }
        let buffer = crate::win32::nt6::alloc(self.ctx, size + 4);
        if open.is_some() {
            self.kernel32("SetFilePointer", &[handle, 0, 0, 0]);
        }
        let read = if self.kernel32("ReadFile", &[handle, buffer, size, buffer + size, 0]) != 0 { self.memory.read_u32(buffer + size).unwrap_or(0) } else { 0 };
        let bytes = self.memory.read_bytes(buffer, read.min(size) as usize).unwrap_or_default();
        self.ctx.shared.borrow_mut().heap.free(buffer);
        match open {
            Some(handle) => {
                self.kernel32("SetFilePointer", &[handle, 0, 0, 0]);
            }
            None => {
                self.kernel32("CloseHandle", &[handle]);
            }
        }
        Ok(bytes)
    }
}

impl Modules for Process<'_> {
    fn load(&mut self, dll: &str) -> Option<u32> {
        let module = self.with_text(dll, false, |p, at| p.kernel32("LoadLibraryA", &[at]));
        (module != 0).then_some(module)
    }

    fn function(&mut self, module: u32, name: &str) -> Option<u32> {
        crate::win32::module::proc_address(self.ctx, self.memory, module, &crate::kernel::pe::ImportName::ByName(name.into()), 0)
    }
}

// ---------------------------------------------------------------------
// Subject interface packages

/// The subject GUIDs CRYPT32 knows itself: portable executables and
/// cabinets (a Java class file is no longer one: Windows refuses it).
pub const PE_SUBJECT: [u8; 16] = guid(0xC689_AAB8, 0x8E78, 0x11D0, [0x8C, 0x47, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE]);
pub const CAB_SUBJECT: [u8; 16] = guid(0xC689_AABA, 0x8E78, 0x11D0, [0x8C, 0x47, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE]);

const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> [u8; 16] {
    let a = d1.to_le_bytes();
    let b = d2.to_le_bytes();
    let c = d3.to_le_bytes();
    [a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d4[0], d4[1], d4[2], d4[3], d4[4], d4[5], d4[6], d4[7]]
}

/// How many bytes of a file [`builtin_subject`] looks at.
const HEAD: u32 = 0x1000;

/// The subject of a file by its first bytes: a PE image (an MZ header
/// whose e_lfanew leads to `PE\0\0`; MZ alone is not one) or a cabinet.
pub fn builtin_subject(head: &[u8]) -> Option<[u8; 16]> {
    if head.starts_with(b"MSCF") {
        return Some(CAB_SUBJECT);
    }
    if head.starts_with(b"MZ") && head.len() >= 0x40 {
        let at = u32::from_le_bytes([head[0x3C], head[0x3D], head[0x3E], head[0x3F]]) as usize;
        if head.get(at..at + 4) == Some(b"PE\0\0".as_slice()) {
            return Some(PE_SUBJECT);
        }
    }
    None
}

/// SIP_DISPATCH_INFO's functions after cbSize and hSIP, by their keys.
const SIP_DISPATCH: [&str; 5] =
    ["CryptSIPDllGetSignedDataMsg", "CryptSIPDllPutSignedDataMsg", "CryptSIPDllCreateIndirectData", "CryptSIPDllVerifyIndirectData", "CryptSIPDllRemoveSignedDataMsg"];

/// The five functions of the SIP of `subject`, or none if one is missing.
pub fn sip_functions(modules: &mut dyn Modules, subject: &[u8; 16]) -> Option<[u32; 5]> {
    let guid = crate::win32::shell::guid_text(subject);
    let mut functions = [0; 5];
    for (slot, function) in functions.iter_mut().zip(SIP_DISPATCH) {
        let (dll, name) = registered(0, function, &Oid::Text(guid.clone()))?;
        *slot = load_function(modules, &dll, &name)?.0;
    }
    Some(functions)
}

// ---------------------------------------------------------------------
// The calls

fn state(ctx: &ApiContext) -> core::cell::RefMut<'_, OidFunctions> {
    core::cell::RefMut::map(ctx.shared.borrow_mut(), |s| s.ext.get_mut::<OidFunctions>())
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CryptInitOIDFunctionSet" | "CryptFreeOIDFunctionAddress" => 2,
        "CryptInstallOIDFunctionAddress" | "CryptGetOIDFunctionAddress" | "CryptGetDefaultOIDFunctionAddress" | "CryptEnumOIDFunction" => 6,
        "CryptGetDefaultOIDDllList" => 4,
        "CryptSIPLoad" | "CryptSIPRetrieveSubjectGuid" => 3,
        _ => return None,
    })
}

/// A string value's data as CryptEnumOIDFunction gives it: UTF-16 with
/// its terminator (each string of a list, and the list's).
fn value_data(kind: u32, data: &[u8]) -> Vec<u8> {
    match kind {
        1 | 2 => String::from_utf8_lossy(data).encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect(),
        7 => {
            let text: Vec<u16> = data.split(|&b| b == 0).filter(|s| !s.is_empty()).flat_map(|s| String::from_utf8_lossy(s).encode_utf16().chain([0]).collect::<Vec<_>>()).chain([0]).collect();
            text.into_iter().flat_map(u16::to_le_bytes).collect()
        }
        _ => data.to_vec(),
    }
}

/// The registered functions CryptEnumOIDFunction walks: encoding,
/// function, OID and the key's values (name, type, data).
pub fn registered_functions(encoding: u32, function: Option<&str>, oid: Option<&str>) -> Vec<(u32, String, String, Vec<(String, u32, Vec<u8>)>)> {
    let mut found = Vec::new();
    for encoding_key in registry::subkeys(OID_KEY) {
        let Some(n) = encoding_key.strip_prefix("EncodingType ").and_then(|n| n.trim().parse::<u32>().ok()) else {
            continue;
        };
        if encoding != ANY_ENCODING && encoding_of(encoding) != n {
            continue;
        }
        let base = format!("{OID_KEY}\\{encoding_key}");
        for name in registry::subkeys(&base) {
            if function.is_some_and(|f| !f.eq_ignore_ascii_case(&name)) {
                continue;
            }
            for key in registry::subkeys(&format!("{base}\\{name}")) {
                if oid.is_some_and(|o| !o.eq_ignore_ascii_case(&key)) {
                    continue;
                }
                let values = registry::values(&format!("{base}\\{name}\\{key}")).into_iter().map(|(v, kind, data)| (v, kind, value_data(kind, &data))).collect();
                found.push((n, name.clone(), key, values));
            }
        }
    }
    found
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let done = |value: u32| Some(ApiOutcome::new(value, count));
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        Some(ApiOutcome::new(0, count))
    };
    // The program's strings, structures, buffers and outs whole: a 64-bit
    // program's may be above 4 GiB (#2028). Its CRYPT_OID_FUNC_ENTRY is
    // two pointers (16 bytes), its SIP_DISPATCH_INFO's hSIP is at 8 and its
    // functions at 16, and each function and handle out is 8 bytes.
    let w = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let ptr = u64::from(memory.ptr_size());
    match name {
        // (function name, flags): the set's handle.
        "CryptInitOIDFunctionSet" => {
            if w(0) == 0 {
                return fail(87);
            }
            let function = read_text_at(memory, w(0), false);
            let made = state(ctx).set(&function);
            if let Some(set) = made {
                return done(set);
            }
            let set = crate::win32::nt6::new_handle(ctx);
            state(ctx).add_set(&function, set);
            done(set)
        }
        // (module, encoding, function name, count, {OID, address}[], flags)
        "CryptInstallOIDFunctionAddress" => {
            if w(2) == 0 {
                return fail(87);
            }
            let function = read_text_at(memory, w(2), false);
            let entries: Vec<(Oid, u64)> = (0..u64::from(args[3].min(0x1000)))
                .map(|i| {
                    let at = w(4) + 2 * ptr * i;
                    let oid = memory.read_ptr_at(at).unwrap_or(0);
                    (Oid::of(memory, oid), memory.read_ptr_at(at + ptr).unwrap_or(0))
                })
                .collect();
            state(ctx).install(&function, args[1], entries, args[5]);
            done(1)
        }
        "CryptFreeOIDFunctionAddress" => done(1),
        // (set, encoding, OID, flags, &function, &handle)
        "CryptGetOIDFunctionAddress" => {
            let (out, handle_out) = (w(4), w(5));
            let _ = memory.write_ptr_at(out, 0);
            let _ = memory.write_ptr_at(handle_out, 0);
            let Some(function) = state(ctx).name(args[0]) else {
                return fail(ERROR_FILE_NOT_FOUND);
            };
            let oid = Oid::of(memory, w(2));
            let installed = state(ctx).installed(&function, args[1], &oid);
            let found = match installed {
                Some(address) => Some((address, args[0])),
                None if args[3] & INSTALLED_ONLY != 0 => None,
                None => registered(args[1], &function, &oid)
                    .and_then(|(dll, name)| load_function(&mut Process { ctx, memory }, &dll, &name))
                    .map(|(address, module)| (u64::from(address), module)),
            };
            let Some((address, handle)) = found else {
                return fail(ERROR_FILE_NOT_FOUND);
            };
            let _ = memory.write_ptr_at(out, address);
            let _ = memory.write_ptr_at(handle_out, u64::from(handle));
            done(1)
        }
        // (set, encoding, list, &size in characters)
        "CryptGetDefaultOIDDllList" => {
            let Some(function) = state(ctx).name(args[0]) else {
                return fail(87);
            };
            let units = dll_list_units(&dll_list(&format!("{}\\DEFAULT", function_key(args[1], &function))));
            let size = units.len() as u32;
            let (list, size_at) = (w(2), w(3));
            let room = memory.read_u32_at(size_at).unwrap_or(0);
            let _ = memory.write_u32_at(size_at, size);
            if list == 0 {
                return done(1);
            }
            if room < size {
                return fail(ERROR_MORE_DATA);
            }
            let bytes: Vec<u8> = units.into_iter().flat_map(u16::to_le_bytes).collect();
            let _ = memory.write_bytes_at(list, &bytes);
            done(1)
        }
        // (set, encoding, DLL or NULL, flags, &function, &handle in/out):
        // the set's function in the DLL named, or in the default list's
        // next DLL after the one `*handle` stands for.
        "CryptGetDefaultOIDFunctionAddress" => {
            let (out, handle_out) = (w(4), w(5));
            let Some(function) = state(ctx).name(args[0]) else {
                return fail(ERROR_FILE_NOT_FOUND);
            };
            // (OTW's own handle: its low half is all of it.)
            let previous = memory.read_ptr_at(handle_out).unwrap_or(0) as u32;
            let _ = memory.write_ptr_at(out, 0);
            let _ = memory.write_ptr_at(handle_out, 0);
            if w(2) != 0 {
                let dll = read_text_at(memory, w(2), true);
                let Some((address, module)) = load_function(&mut Process { ctx, memory }, &dll, &function) else {
                    return fail(ERROR_FILE_NOT_FOUND);
                };
                let _ = memory.write_ptr_at(out, u64::from(address));
                let _ = memory.write_ptr_at(handle_out, u64::from(module));
                return done(1);
            }
            let list = dll_list(&format!("{}\\DEFAULT", function_key(args[1], &function)));
            let start = state(ctx).defaults.remove(&previous).map_or(0, |i| i + 1);
            for (i, dll) in list.iter().enumerate().skip(start) {
                if let Some((address, _)) = load_function(&mut Process { ctx, memory }, dll, &function) {
                    let handle = crate::win32::nt6::new_handle(ctx);
                    state(ctx).defaults.insert(handle, i);
                    let _ = memory.write_ptr_at(out, u64::from(address));
                    let _ = memory.write_ptr_at(handle_out, u64::from(handle));
                    return done(1);
                }
            }
            fail(ERROR_FILE_NOT_FOUND)
        }
        // (encoding, function name or NULL, OID or NULL, flags, argument,
        // callback(encoding, function, OID, count, types, names, data,
        // sizes, argument)): each registered function's key and values.
        "CryptEnumOIDFunction" => {
            let (function_name, oid_name) = (w(1), w(2));
            let function = (function_name != 0).then(|| read_text_at(memory, function_name, false));
            let oid = (oid_name != 0).then(|| Oid::of(memory, oid_name).key());
            let found = registered_functions(args[0], function.as_deref(), oid.as_deref());
            // Each call's block, freed when the walk ends.
            let mut blocks = Vec::new();
            let free = |blocks: Vec<u32>| {
                for block in blocks {
                    ctx.shared.borrow_mut().heap.free(block);
                }
            };
            // The values' names and data are pointer arrays (8 bytes an
            // entry in a 64-bit program; 4 were written), first, aligned.
            let ptr = ptr as u32;
            for (encoding, function, oid, values) in found {
                let n = values.len() as u32;
                let strings: u32 = values.iter().map(|(v, _, d)| 2 * (v.encode_utf16().count() as u32 + 1) + d.len() as u32 + 4).sum();
                let size = function.len() as u32 + oid.len() as u32 + 2 + (2 * ptr + 8) * n + strings + 8;
                let block = crate::win32::nt6::alloc(ctx, size);
                let (names, datas) = (block, block + ptr * n);
                let (types, sizes) = (block + 2 * ptr * n, block + (2 * ptr + 4) * n);
                let mut at = block + (2 * ptr + 8) * n;
                let mut put = |memory: &mut dyn GuestMemory, bytes: &[u8]| {
                    let here = at;
                    let _ = memory.write_bytes(here, bytes);
                    at = (at + bytes.len() as u32 + 3) & !3;
                    here
                };
                let function_at = put(memory, &[function.as_bytes(), &[0]].concat());
                let oid_at = put(memory, &[oid.as_bytes(), &[0]].concat());
                for (i, (value, kind, data)) in values.iter().enumerate() {
                    let i = i as u32;
                    let name: Vec<u8> = value.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                    let name_at = put(memory, &name);
                    let data_at = put(memory, data);
                    let _ = memory.write_u32(types + 4 * i, *kind);
                    let _ = memory.write_ptr(names + ptr * i, u64::from(name_at));
                    let _ = memory.write_ptr(datas + ptr * i, u64::from(data_at));
                    let _ = memory.write_u32(sizes + 4 * i, data.len() as u32);
                }
                blocks.push(block);
                // (The callback and its argument whole: the program's.)
                let block_args = [encoding, function_at, oid_at, n, types, names, datas, sizes].map(u64::from);
                let go_on = memory.call_guest_at(w(5), &[&block_args[..], &[w(4)]].concat()).unwrap_or(0);
                if go_on as u32 == 0 {
                    free(blocks);
                    return done(0);
                }
            }
            free(blocks);
            done(1)
        }
        // (&subject GUID, flags, &SIP_DISPATCH_INFO)
        "CryptSIPLoad" => {
            let subject: Option<[u8; 16]> = memory.read_bytes_at(w(0), 16).and_then(|b| b.try_into().ok());
            let functions = subject.and_then(|subject| sip_functions(&mut Process { ctx, memory }, &subject));
            let Some(functions) = functions else {
                return fail(SUBJECT_FORM_UNKNOWN);
            };
            // After cbSize: hSIP (none), then the five functions, each a
            // pointer.
            let info = w(2);
            let _ = memory.write_ptr_at(info + ptr, 0);
            for (i, function) in functions.iter().enumerate() {
                let _ = memory.write_ptr_at(info + ptr * (2 + i as u64), u64::from(*function));
            }
            done(1)
        }
        // (file name, open file or NULL, &subject GUID)
        "CryptSIPRetrieveSubjectGuid" => {
            let (file, subject_at) = (w(0), w(2));
            let _ = memory.write_bytes_at(subject_at, &[0; 16]);
            let open = (args[1] != 0 && args[1] != u32::MAX).then_some(args[1]);
            let head = match (Process { ctx, memory }).head(file, open, HEAD) {
                Ok(head) => head,
                Err(code) => return fail(code),
            };
            if let Some(subject) = builtin_subject(&head) {
                let _ = memory.write_bytes_at(subject_at, &subject);
                return done(1);
            }
            // The registered SIPs that say whether a file is theirs: by
            // name (IsMyFileType2), then by the open file.
            for (function, by_name) in [("CryptSIPDllIsMyFileType2", true), ("CryptSIPDllIsMyFileType", false)] {
                for (_, _, oid, _) in registered_functions(0, Some(function), None) {
                    let Some((dll, name)) = registered(0, function, &Oid::Text(oid)) else {
                        continue;
                    };
                    let Some((address, _)) = load_function(&mut Process { ctx, memory }, &dll, &name) else {
                        continue;
                    };
                    let mine = if by_name {
                        memory.call_guest_at(u64::from(address), &[file, subject_at]).unwrap_or(0)
                    } else {
                        let handle = match open {
                            Some(handle) => handle,
                            None => Process { ctx, memory }.open(file),
                        };
                        let mine = memory.call_guest_at(u64::from(address), &[u64::from(handle), subject_at]).unwrap_or(0);
                        if open.is_none() && handle != u32::MAX {
                            Process { ctx, memory }.kernel32("CloseHandle", &[handle]);
                        }
                        mine
                    };
                    if mine as u32 != 0 {
                        return done(1);
                    }
                }
            }
            let _ = memory.write_bytes_at(subject_at, &[0; 16]);
            fail(SUBJECT_FORM_UNKNOWN)
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "crypt32_oidfunc_tests.rs"]
mod tests;

#[cfg(test)]
mod high_tests;
