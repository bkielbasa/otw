//! The system's delay-load binding (#2128): KERNELBASE's
//! ResolveDelayLoadedAPI (KERNEL32's forwards to ntdll's
//! LdrResolveDelayLoadedAPI, the same function), the helper Windows 8 and
//! later DLLs built with `/DELAYLOAD` call in place of a static
//! `__delayLoadHelper2`; DelayLoadFailureHook; QueryOptionalDelayLoadedAPI.
//!
//! A delay-load descriptor (IMAGE_DELAYLOAD_DESCRIPTOR, eight DWORDs):
//! Attributes (bit 0: the fields are RVAs), DllNameRVA, ModuleHandleRVA,
//! ImportAddressTableRVA, ImportNameTableRVA, BoundImportAddressTableRVA,
//! UnloadInformationTableRVA, TimeDateStamp. Each name-table entry is
//! pointer-sized: an ordinal with the top bit set, else the RVA of a
//! hint/name entry (a WORD hint, then the name).
//!
//! As measured on Windows Server 2025 (`scripts/windows-oracle/dl2128.c`,
//! both widths, the same answers):
//!
//! * Flags other than 0, or a descriptor without the RVA bit: NULL,
//!   nothing loaded, no hook called.
//! * The slot already holds an address outside the parent image (bound
//!   already): that address, nothing else done.
//! * Else the DLL (unless the module handle is there already: then its
//!   name is not looked at) is loaded and its handle stored; the slot's
//!   import is looked up by name or ordinal (forwarders followed, API set
//!   names their host's), written into the slot and returned.
//! * Failing that, the failure DLL hook is called with reason 4 for a
//!   missing DLL and a missing function alike, and a DELAYLOAD_INFO
//!   (`info_bytes`) whose LastError is 126, 127 or 182 (an ordinal);
//!   its answer is returned, or when it gives NULL (or there is none),
//!   the system hook's, called with the DLL's name and the function's
//!   name or ordinal from the image. Neither: NULL. The thread's last
//!   error is left alone, and the slot keeps its value, but for a
//!   missing ordinal of a DLL that loaded, where the hook's answer is
//!   written into it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

/// The failure DLL hook's notification for every failure (dliFailGetProc;
/// Windows gives it for a missing DLL too).
const FAILED: u64 = 4;
const ERROR_MOD_NOT_FOUND: u32 = 126;
const ERROR_PROC_NOT_FOUND: u32 = 127;
const ERROR_INVALID_ORDINAL: u32 = 182;
/// What DelayLoadFailureHook ends the process with.
const DELAY_LOAD_FAILED: u32 = 1285;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "ResolveDelayLoadedAPI" | "LdrResolveDelayLoadedAPI" => 6,
        "DelayLoadFailureHook" => 2,
        "QueryOptionalDelayLoadedAPI" => 4,
        _ => return None,
    })
}

/// The functions, with a 64-bit program's arguments whole.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(match name {
        "ResolveDelayLoadedAPI" | "LdrResolveDelayLoadedAPI" => {
            let call = Resolve { base: arg(0), descriptor: arg(1), dll_hook: arg(2), system_hook: arg(3), thunk: arg(4), flags: arg(5) };
            ApiOutcome::wide(resolve(ctx, memory, &call), count)
        }
        // Windows' hook for a delay load that failed ends the process
        // (exit code 1285) whatever it is asked for.
        "DelayLoadFailureHook" => {
            let dll = String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, arg(0))).into_owned();
            let function = if arg(1) >> 16 == 0 {
                format!("#{}", arg(1))
            } else {
                String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, arg(1))).into_owned()
            };
            eprintln!("[delayload] DelayLoadFailureHook({dll}, {function}): the process ends ({DELAY_LOAD_FAILED})");
            let exit = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", ImportName::named("ExitProcess"), &[DELAY_LOAD_FAILED], 0);
            ApiOutcome { arg_count: count, ..exit.unwrap_or(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(DELAY_LOAD_FAILED) }) }
        }
        "QueryOptionalDelayLoadedAPI" => {
            let (answer, error) = query_optional(ctx, memory, arg(0), arg(1), arg(2), arg(3));
            if let Some(error) = error {
                ctx.shared.borrow_mut().last_error = error;
            }
            ApiOutcome::new(u32::from(answer), count)
        }
        _ => return None,
    })
}

/// ResolveDelayLoadedAPI's arguments.
#[derive(Clone, Copy, Debug)]
pub struct Resolve {
    /// The image holding the descriptor (ParentModuleBase).
    pub base: u64,
    pub descriptor: u64,
    /// PDELAYLOAD_FAILURE_DLL_CALLBACK(reason, info), or 0.
    pub dll_hook: u64,
    /// PDELAYLOAD_FAILURE_SYSTEM_ROUTINE(dll name, function), or 0.
    pub system_hook: u64,
    /// The import address table slot to bind.
    pub thunk: u64,
    pub flags: u64,
}

/// The image `base`'s size (SizeOfImage), 0 where it has no PE header.
fn image_size(memory: &mut dyn GuestMemory, base: u64) -> u32 {
    let Some(pe) = memory.read_u32_at(base + 0x3C) else { return 0 };
    if memory.read_bytes_at(base + u64::from(pe), 4).as_deref() != Some(b"PE\0\0") {
        return 0;
    }
    memory.read_u32_at(base + u64::from(pe) + 24 + 56).unwrap_or(0)
}

/// Whether `address` is in the image at `base` of `size` bytes: at that
/// address, or at the other view of a program mapped twice
/// (`vmem::images::high_base`).
fn in_image(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u64, size: u32, address: u64) -> bool {
    let mut low = |address: u64| crate::win32::vmem::images::internal_address(ctx, memory, address);
    address.wrapping_sub(base) < u64::from(size) || low(address).wrapping_sub(low(base)) < size
}

/// Bind the delay-loaded import whose slot is `call.thunk`; its address,
/// or what a failure hook gives.
pub fn resolve(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: &Resolve) -> u64 {
    let Resolve { base, descriptor, dll_hook, system_hook, thunk, flags } = *call;
    let field = |memory: &mut dyn GuestMemory, index: u64| memory.read_u32_at(descriptor + index * 4).unwrap_or(0);
    if flags != 0 || field(memory, 0) & 1 == 0 {
        return 0;
    }
    let (name_rva, handle_rva, iat_rva, int_rva) = (field(memory, 1), field(memory, 2), field(memory, 3), field(memory, 4));
    let Some(current) = memory.read_ptr_at(thunk) else { return 0 };
    let size = image_size(memory, base);
    if !in_image(ctx, memory, base, size, current) {
        return current;
    }
    let width = u64::from(memory.ptr_size());
    let index = thunk.wrapping_sub(base + u64::from(iat_rva)) / width;
    let entry = memory.read_ptr_at(base + u64::from(int_rva) + index * width).unwrap_or(0);
    let by_ordinal = entry >> (width * 8 - 1) != 0;
    // The function's name as the image has it (after the hint).
    let name_at = base + (entry & 0xFFFF_FFFF) + 2;
    let import = if by_ordinal {
        ImportName::Ordinal(entry as u16)
    } else {
        ImportName::ByName(String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, name_at)).into_owned())
    };
    let dll_at = base + u64::from(name_rva);
    let handle_at = base + u64::from(handle_rva);
    let mut handle = memory.read_ptr_at(handle_at).unwrap_or(0);
    let mut error = ERROR_MOD_NOT_FOUND;
    if handle == 0 {
        let dll = String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, dll_at)).into_owned();
        match crate::win32::module::load_library(ctx, memory, &dll, 0) {
            Ok(loaded) => {
                handle = crate::win32::vmem::images::public_base(memory, loaded);
                let _ = memory.write_ptr_at(handle_at, handle);
            }
            Err(code) => error = code,
        }
    }
    if handle != 0 {
        let module = crate::win32::vmem::images::internal_address(ctx, memory, handle);
        if let Some(address) = crate::win32::kernel32_base::proc_address(ctx, memory, module, &import) {
            let address = u64::from(address);
            let _ = memory.write_ptr_at(thunk, address);
            return address;
        }
        error = if by_ordinal { ERROR_INVALID_ORDINAL } else { ERROR_PROC_NOT_FOUND };
    }
    let mut answer = 0;
    if dll_hook != 0 {
        let what = Failure { descriptor, thunk, dll_at, by_ordinal, description: if by_ordinal { entry & 0xFFFF } else { name_at }, module: handle, error };
        let bytes = info_bytes(&what, width == 8);
        let info = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32).unwrap_or(0);
        if info != 0 && memory.write_bytes(info, &bytes).is_some() {
            answer = memory.call_guest_at(dll_hook, &[FAILED, u64::from(info)]).unwrap_or(0);
        }
        if info != 0 {
            ctx.shared.borrow_mut().heap.free(info);
        }
    }
    if answer == 0 && system_hook != 0 {
        let function = if by_ordinal { entry & 0xFFFF } else { name_at };
        answer = memory.call_guest_at(system_hook, &[dll_at, function]).unwrap_or(0);
    }
    if width == 4 {
        answer &= 0xFFFF_FFFF;
    }
    if answer != 0 && by_ordinal && handle != 0 {
        let _ = memory.write_ptr_at(thunk, answer);
    }
    answer
}

/// What a failure DLL hook is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub descriptor: u64,
    pub thunk: u64,
    /// The DLL's name in the image.
    pub dll_at: u64,
    pub by_ordinal: bool,
    /// The ordinal, or the function's name in the image.
    pub description: u64,
    /// The module handle (0: the DLL did not load).
    pub module: u64,
    /// A Win32 error: 126 (the DLL), 127 (a name), 182 (an ordinal).
    pub error: u32,
}

/// DELAYLOAD_INFO: Size, DelayloadDescriptor, ThunkAddress, TargetDllName,
/// TargetApiDescriptor (BOOL ImportDescribedByName, then the ordinal or
/// the name's pointer), TargetModuleBase, Unused, LastError; 36 bytes in
/// a 32-bit process, 72 in a 64-bit one (pointers 8-aligned).
pub fn info_bytes(what: &Failure, x64: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    let ptr = |bytes: &mut Vec<u8>, value: u64| {
        if x64 {
            bytes.resize((bytes.len() + 7) & !7, 0);
            bytes.extend_from_slice(&value.to_le_bytes());
        } else {
            bytes.extend_from_slice(&(value as u32).to_le_bytes());
        }
    };
    let size: u32 = if x64 { 72 } else { 36 };
    bytes.extend_from_slice(&size.to_le_bytes());
    ptr(&mut bytes, what.descriptor);
    ptr(&mut bytes, what.thunk);
    ptr(&mut bytes, what.dll_at);
    bytes.extend_from_slice(&u32::from(!what.by_ordinal).to_le_bytes());
    ptr(&mut bytes, what.description);
    ptr(&mut bytes, what.module);
    ptr(&mut bytes, 0);
    bytes.extend_from_slice(&what.error.to_le_bytes());
    bytes.resize(size as usize, 0);
    bytes
}

/// The delay-load imports the image at `base` declares: (DLL, function
/// or `#ordinal`); None when it has no delay-load directory.
pub fn declared(memory: &mut dyn GuestMemory, base: u64) -> Option<Vec<(String, String)>> {
    let pe = base + u64::from(memory.read_u32_at(base + 0x3C)?);
    if memory.read_bytes_at(pe, 4).as_deref() != Some(b"PE\0\0") {
        return None;
    }
    let x64 = memory.read_u16_at(pe + 24)? == 0x20B;
    let directory = memory.read_u32_at(pe + 24 + if x64 { 112 } else { 96 } + 13 * 8)?;
    if directory == 0 {
        return None;
    }
    let width = if x64 { 8 } else { 4 };
    let mut found = Vec::new();
    for entry in 0..256 {
        let at = base + u64::from(directory) + entry * 32;
        let dll = memory.read_u32_at(at + 4).unwrap_or(0);
        if dll == 0 {
            break;
        }
        let dll = String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, base + u64::from(dll))).into_owned();
        let names = base + u64::from(memory.read_u32_at(at + 16).unwrap_or(0));
        for index in 0..4096 {
            let value = if x64 { memory.read_u64_at(names + index * width) } else { memory.read_u32_at(names + index * width).map(u64::from) };
            let value = value.unwrap_or(0);
            if value == 0 {
                break;
            }
            let function = if value >> (width * 8 - 1) != 0 {
                format!("#{}", value & 0xFFFF)
            } else {
                String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, base + (value & 0xFFFF_FFFF) + 2)).into_owned()
            };
            found.push((dll.clone(), function));
        }
    }
    Some(found)
}

/// QueryOptionalDelayLoadedAPI(parent, dll, function, reserved): whether
/// the parent declares `dll!function` as delay-loaded and it is there
/// (the DLL loads and has it), and the last error to set. As measured:
/// reserved other than 0, or a module without a delay-load directory,
/// FALSE with the last error left alone; one not declared, FALSE and
/// ERROR_MOD_NOT_FOUND, for a missing function too; the DLL's name in any
/// case.
pub fn query_optional(ctx: &ApiContext, memory: &mut dyn GuestMemory, parent: u64, dll: u64, function: u64, reserved: u64) -> (bool, Option<u32>) {
    if reserved != 0 {
        return (false, None);
    }
    let Some(imports) = declared(memory, parent) else { return (false, None) };
    let dll = String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, dll)).into_owned();
    let function = if function >> 16 == 0 {
        format!("#{function}")
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, function)).into_owned()
    };
    if !imports.iter().any(|(d, f)| d.eq_ignore_ascii_case(&dll) && *f == function) {
        return (false, Some(ERROR_MOD_NOT_FOUND));
    }
    let import = match function.strip_prefix('#').and_then(|n| n.parse().ok()) {
        Some(ordinal) => ImportName::Ordinal(ordinal),
        None => ImportName::ByName(function),
    };
    let there = crate::win32::module::load_library(ctx, memory, &dll, 0)
        .ok()
        .and_then(|module| crate::win32::kernel32_base::proc_address(ctx, memory, module, &import))
        .is_some();
    (there, (!there).then_some(ERROR_MOD_NOT_FOUND))
}

#[cfg(all(test, feature = "std"))]
#[path = "delayload_tests.rs"]
mod tests;
