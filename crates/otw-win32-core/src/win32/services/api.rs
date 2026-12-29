//! ADVAPI32's service functions, on the service control manager
//! (`services`): what installers and service managers call
//! (`OpenSCManager`, `CreateService`, `OpenService`, `StartService`,
//! `ControlService`, `DeleteService`, `QueryServiceStatus(Ex)`,
//! `QueryServiceConfig(2)`, `ChangeServiceConfig(2)`, the service's
//! security), and what a service's own program calls
//! (`StartServiceCtrlDispatcher`, `RegisterServiceCtrlHandler(Ex)`,
//! `SetServiceStatus`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "OTW_Sc" | "OTW_Services" => 0,
        "CloseServiceHandle" | "DeleteService" | "StartServiceCtrlDispatcherW" | "StartServiceCtrlDispatcherA" | "OTW_ServiceMainStart" => 1,
        "QueryServiceStatus" | "SetServiceStatus" | "RegisterServiceCtrlHandlerW" | "RegisterServiceCtrlHandlerA" => 2,
        "OpenSCManagerW" | "OpenSCManagerA" | "OpenServiceW" | "OpenServiceA" | "StartServiceW" | "StartServiceA" | "ControlService"
        | "ChangeServiceConfig2W" | "ChangeServiceConfig2A" | "SetServiceObjectSecurity" | "RegisterServiceCtrlHandlerExW"
        | "RegisterServiceCtrlHandlerExA" => 3,
        "QueryServiceConfigW" | "QueryServiceConfigA" | "GetServiceKeyNameW" | "GetServiceKeyNameA" | "GetServiceDisplayNameW"
        | "GetServiceDisplayNameA" | "ControlServiceExW" | "ControlServiceExA" => 4,
        "QueryServiceStatusEx" | "QueryServiceConfig2W" | "QueryServiceConfig2A" | "QueryServiceObjectSecurity" => 5,
        "ChangeServiceConfigW" | "ChangeServiceConfigA" => 11,
        "CreateServiceW" | "CreateServiceA" => 13,
        _ => return None,
    })
}

fn fail(ctx: &ApiContext, code: u32) -> u32 {
    ctx.shared.borrow_mut().last_error = code;
    0
}

fn succeed(ctx: &ApiContext, value: u32) -> u32 {
    ctx.shared.borrow_mut().last_error = 0;
    value
}

/// (At its whole address: a 64-bit program's may be above 4 GiB, #2080.)
fn read_text(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<String> {
    if va == 0 {
        return None;
    }
    Some(if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, va))
    } else {
        crate::win32::unicode::ansi_to_string(&crate::win32::read_cstr_at(memory, va))
    })
}

/// A double-null-terminated list (lpDependencies).
fn read_list(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Option<Vec<String>> {
    if va == 0 {
        return None;
    }
    let mut out = Vec::new();
    let mut at = va;
    for _ in 0..64 {
        let item = read_text(memory, at, wide).unwrap_or_default();
        if item.is_empty() {
            break;
        }
        at += (item.encode_utf16().count() as u64 + 1) * if wide { 2 } else { 1 };
        out.push(item);
    }
    Some(out)
}

fn encode(text: &str, wide: bool) -> Vec<u8> {
    if wide {
        text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    } else {
        let mut bytes = crate::win32::unicode::string_to_cp(text);
        bytes.push(0);
        bytes
    }
}

fn encode_list(items: &[String], wide: bool) -> Vec<u8> {
    let mut bytes: Vec<u8> = items.iter().flat_map(|i| encode(i, wide)).collect();
    bytes.extend(encode("", wide));
    bytes
}

/// The open handle `h` of this process, if it is one to a service with
/// `access`.
fn service_of(ctx: &ApiContext, h: u32, access: u32) -> Result<String, u32> {
    let pid = ctx.shared.borrow().pid;
    match handle(pid, h) {
        Some(Open { target: Target::Service(name), access: granted }) => {
            if granted & access != access {
                return Err(ERROR_ACCESS_DENIED);
            }
            find(&name).ok_or(ERROR_SERVICE_DOES_NOT_EXIST)
        }
        _ => Err(ERROR_INVALID_HANDLE),
    }
}

fn manager_of(ctx: &ApiContext, h: u32, access: u32) -> Result<(), u32> {
    let pid = ctx.shared.borrow().pid;
    match handle(pid, h) {
        Some(Open { target: Target::Manager, access: granted }) if granted & access == access => Ok(()),
        Some(Open { target: Target::Manager, .. }) => Err(ERROR_ACCESS_DENIED),
        _ => Err(ERROR_INVALID_HANDLE),
    }
}

fn new_handle(ctx: &ApiContext, open: Open) -> u32 {
    let (pid, handle) = {
        let mut shared = ctx.shared.borrow_mut();
        (shared.pid, shared.alloc_handle())
    };
    add_handle(pid, handle, open);
    handle
}

fn write_status(memory: &mut dyn GuestMemory, at: u64, status: &Status, ex: bool) {
    if at == 0 {
        return;
    }
    let mut words = status.words().to_vec();
    if ex {
        words.extend([status.pid, 0]);
    }
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let _ = memory.write_bytes_at(at, &bytes);
}

/// QUERY_SERVICE_CONFIG laid out at `base`: the header (36 bytes, or 64
/// with 8-byte pointers) and its strings after it, their pointers whole
/// (a 64-bit program's buffer may be above 4 GiB, #2080).
pub fn config_block(config: &Config, base: u64, ptr64: bool, wide: bool) -> Vec<u8> {
    let header = if ptr64 { 64 } else { 36 };
    let mut strings = Vec::new();
    let pointer = |strings: &mut Vec<u8>, bytes: Vec<u8>| {
        let at = base + header + strings.len() as u64;
        strings.extend(bytes);
        while strings.len() % 2 != 0 {
            strings.push(0);
        }
        at
    };
    let path = pointer(&mut strings, encode(&config.image_path, wide));
    let group = pointer(&mut strings, encode(&config.group, wide));
    let dependencies = pointer(&mut strings, encode_list(&config.dependencies, wide));
    let account = pointer(&mut strings, encode(&config.account, wide));
    let display = pointer(&mut strings, encode(&config.display_name, wide));
    let mut block = vec![0u8; header as usize];
    let put32 = |block: &mut Vec<u8>, at: usize, v: u32| block[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put32(&mut block, 0, config.service_type);
    put32(&mut block, 4, config.start);
    put32(&mut block, 8, config.error_control);
    if ptr64 {
        let put64 = |block: &mut Vec<u8>, at: usize, v: u64| block[at..at + 8].copy_from_slice(&v.to_le_bytes());
        put64(&mut block, 16, path);
        put64(&mut block, 24, group);
        put32(&mut block, 32, 0);
        put64(&mut block, 40, dependencies);
        put64(&mut block, 48, account);
        put64(&mut block, 56, display);
    } else {
        for (at, v) in [(12, path), (16, group), (20, 0), (24, dependencies), (28, account), (32, display)] {
            put32(&mut block, at, v as u32);
        }
    }
    block.extend(strings);
    block
}

/// Copy `block` to the program's buffer if it fits (`needed` told
/// either way): TRUE, or FALSE with ERROR_INSUFFICIENT_BUFFER.
fn give(ctx: &ApiContext, memory: &mut dyn GuestMemory, block: &[u8], buffer: u64, size: u32, needed: u64) -> u32 {
    if needed != 0 {
        let _ = memory.write_u32_at(needed, block.len() as u32);
    }
    if buffer == 0 || (size as usize) < block.len() {
        return fail(ctx, ERROR_INSUFFICIENT_BUFFER);
    }
    let _ = memory.write_bytes_at(buffer, block);
    succeed(ctx, 1)
}

/// A security descriptor in the program's memory (absolute or
/// self-relative): its owner, group and DACL (Some(empty): NULL DACL).
/// It and the SIDs and DACL it points to at their whole addresses
/// (#2080).
fn read_descriptor(memory: &mut dyn GuestMemory, va: u64) -> Option<(Option<Sid>, Option<Sid>, Option<Vec<u8>>)> {
    let head = memory.read_bytes_at(va, 40)?;
    let parts = descriptor::parts(&head, va, memory.ptr_size() == 8)?;
    let mut sid = |at: u64| -> Option<Sid> {
        if at == 0 {
            return None;
        }
        let count = memory.read_bytes_at(at + 1, 1)?[0].min(15) as usize;
        Sid::from_bytes(&memory.read_bytes_at(at, Sid::length(count))?)
    };
    let owner = sid(parts.owner);
    let group = sid(parts.group);
    let dacl = if parts.control & 0x4 == 0 {
        None
    } else if parts.dacl == 0 {
        Some(Vec::new())
    } else {
        let size = memory.read_bytes_at(parts.dacl + 2, 2).map_or(8, |b| u16::from_le_bytes([b[0], b[1]]) as usize);
        Some(memory.read_bytes_at(parts.dacl, size)?)
    };
    Some((owner, group, dacl))
}

/// ServiceMain's start, waiting for its thread: (ServiceMain, argc, argv).
fn starts() -> std::sync::MutexGuard<'static, HashMap<u32, (u32, u32, u32)>> {
    static STARTS: OnceLock<Mutex<HashMap<u32, (u32, u32, u32)>>> = OnceLock::new();
    STARTS.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|p| p.into_inner())
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_SERVICES").is_some()
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let wide = name.ends_with('W');
    let pid = ctx.shared.borrow().pid;
    let ptr64 = memory.ptr_size() == 8;
    if trace() {
        eprintln!("[services] process {pid:#x}: {name}{:x?}", &args[..count.min(args.len())]);
    }
    // A 64-bit program's names, structures, buffers and outs whole: they
    // may be above 4 GiB (#2080).
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let value = match name {
        "OTW_Sc" => {
            let line = crate::win32::command_line_text(ctx, memory);
            let code = sc::run(ctx, memory, &line);
            crate::win32::registry::flush();
            return Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) });
        }
        // services.exe at boot: the automatic services started (`boot`).
        "OTW_Services" => {
            boot::run(ctx, memory, boot::delayed_wait_ms());
            crate::win32::registry::flush();
            return Some(ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(0) });
        }
        // (machine, database, access)
        "OpenSCManagerW" | "OpenSCManagerA" => {
            let database = read_text(memory, whole(1), wide).unwrap_or_default();
            if !database.is_empty() && !database.eq_ignore_ascii_case("ServicesActive") {
                return Some(ApiOutcome::new(fail(ctx, 1065), count)); // ERROR_DATABASE_DOES_NOT_EXIST
            }
            let token = crate::win32::security::handles::effective(ctx);
            match manager_access(&token, args[2]) {
                Ok(access) => succeed(ctx, new_handle(ctx, Open { target: Target::Manager, access })),
                Err(code) => fail(ctx, code),
            }
        }
        // (manager, name, access)
        "OpenServiceW" | "OpenServiceA" => {
            let wanted = read_text(memory, whole(1), wide).unwrap_or_default();
            match manager_of(ctx, args[0], 0) {
                Err(code) => fail(ctx, code),
                Ok(()) => match find(&wanted) {
                    None => fail(ctx, if wanted.is_empty() || wanted.contains('\\') { ERROR_INVALID_NAME } else { ERROR_SERVICE_DOES_NOT_EXIST }),
                    Some(service) => {
                        let token = crate::win32::security::handles::effective(ctx);
                        match service_access(&service, &token, args[2]) {
                            Ok(access) => succeed(ctx, new_handle(ctx, Open { target: Target::Service(service), access })),
                            Err(code) => fail(ctx, code),
                        }
                    }
                },
            }
        }
        // (manager, name, display, access, type, start, error control,
        //  path, group, &tag, dependencies, account, password)
        "CreateServiceW" | "CreateServiceA" => {
            if let Err(code) = manager_of(ctx, args[0], SC_MANAGER_CREATE_SERVICE) {
                return Some(ApiOutcome::new(fail(ctx, code), count));
            }
            let config = Config {
                name: read_text(memory, whole(1), wide).unwrap_or_default(),
                display_name: read_text(memory, whole(2), wide).unwrap_or_default(),
                service_type: args[4],
                start: args[5],
                error_control: args[6],
                image_path: read_text(memory, whole(7), wide).unwrap_or_default(),
                group: read_text(memory, whole(8), wide).unwrap_or_default(),
                dependencies: read_list(memory, whole(10), wide).unwrap_or_default(),
                account: read_text(memory, whole(11), wide).unwrap_or_default(),
                description: String::new(),
                delayed: false,
            };
            match create(&config) {
                Ok(()) => {
                    if whole(9) != 0 {
                        let _ = memory.write_u32_at(whole(9), 0);
                    }
                    let service = find(&config.name).unwrap_or(config.name);
                    let access = map_service_access(args[3]) & (SERVICE_ALL_ACCESS | READ_CONTROL | WRITE_DAC | WRITE_OWNER | DELETE);
                    succeed(ctx, new_handle(ctx, Open { target: Target::Service(service), access }))
                }
                Err(code) => fail(ctx, code),
            }
        }
        "CloseServiceHandle" => {
            if close_handle(pid, args[0]) {
                succeed(ctx, 1)
            } else {
                fail(ctx, ERROR_INVALID_HANDLE)
            }
        }
        "DeleteService" => match service_of(ctx, args[0], DELETE).and_then(|service| delete(&service)) {
            Ok(()) => succeed(ctx, 1),
            Err(code) => fail(ctx, code),
        },
        // (service, &SERVICE_STATUS)
        "QueryServiceStatus" => match service_of(ctx, args[0], SERVICE_QUERY_STATUS) {
            Ok(service) => {
                write_status(memory, whole(1), &status(&service), false);
                succeed(ctx, 1)
            }
            Err(code) => fail(ctx, code),
        },
        // (service, level, buffer, size, &needed): SC_STATUS_PROCESS_INFO.
        "QueryServiceStatusEx" => match service_of(ctx, args[0], SERVICE_QUERY_STATUS) {
            Err(code) => fail(ctx, code),
            Ok(_) if args[1] != 0 => fail(ctx, ERROR_INVALID_LEVEL),
            Ok(service) => {
                let s = status(&service);
                let block: Vec<u8> = s.words().iter().chain(&[s.pid, 0]).flat_map(|w| w.to_le_bytes()).collect();
                give(ctx, memory, &block, whole(2), args[3], whole(4))
            }
        },
        // (service, buffer, size, &needed): the strings' pointers into
        // the buffer whole.
        "QueryServiceConfigW" | "QueryServiceConfigA" => match service_of(ctx, args[0], SERVICE_QUERY_CONFIG) {
            Err(code) => fail(ctx, code),
            Ok(service) => {
                let config = config(&service).unwrap_or_default();
                let block = config_block(&config, whole(1), ptr64, wide);
                give(ctx, memory, &block, whole(1), args[2], whole(3))
            }
        },
        // (service, level, buffer, size, &needed)
        "QueryServiceConfig2W" | "QueryServiceConfig2A" => match service_of(ctx, args[0], SERVICE_QUERY_CONFIG) {
            Err(code) => fail(ctx, code),
            Ok(service) => {
                let ptr = if ptr64 { 8 } else { 4 };
                let block = match args[1] {
                    // SERVICE_DESCRIPTION: a pointer to the text after it.
                    1 => {
                        let description = config(&service).map(|c| c.description).unwrap_or_default();
                        let mut block = vec![0u8; ptr];
                        let at = whole(2) + ptr as u64;
                        block[..ptr].copy_from_slice(&at.to_le_bytes()[..ptr]);
                        block.extend(encode(&description, wide));
                        Some(block)
                    }
                    // SERVICE_FAILURE_ACTIONS: none.
                    2 => Some(vec![0u8; if ptr64 { 40 } else { 20 }]),
                    // SERVICE_DELAYED_AUTO_START_INFO: its BOOL.
                    3 => Some(u32::from(config(&service).is_some_and(|c| c.delayed)).to_le_bytes().to_vec()),
                    // The failure actions flag, the SID type, the required
                    // privileges, the preshutdown time-out: none, or
                    // Windows' defaults.
                    4 | 5 => Some(vec![0u8; 4]),
                    6 => Some(vec![0u8; ptr + 2]),
                    7 => Some(180_000u32.to_le_bytes().to_vec()),
                    _ => None,
                };
                match block {
                    Some(block) => give(ctx, memory, &block, whole(2), args[3], whole(4)),
                    None => fail(ctx, ERROR_INVALID_LEVEL),
                }
            }
        },
        // (service, type, start, error control, path, group, &tag,
        //  dependencies, account, password, display name)
        "ChangeServiceConfigW" | "ChangeServiceConfigA" => match service_of(ctx, args[0], SERVICE_CHANGE_CONFIG) {
            Err(code) => fail(ctx, code),
            Ok(service) => {
                let keep = |v: u32| (v != SERVICE_NO_CHANGE).then_some(v);
                let change = Change {
                    service_type: keep(args[1]),
                    start: keep(args[2]),
                    error_control: keep(args[3]),
                    image_path: read_text(memory, whole(4), wide),
                    group: read_text(memory, whole(5), wide),
                    dependencies: read_list(memory, whole(7), wide),
                    account: read_text(memory, whole(8), wide),
                    display_name: read_text(memory, whole(10), wide),
                };
                if whole(6) != 0 {
                    let _ = memory.write_u32_at(whole(6), 0);
                }
                match super::change(&service, &change) {
                    Ok(()) => succeed(ctx, 1),
                    Err(code) => fail(ctx, code),
                }
            }
        },
        // (service, level, &info)
        "ChangeServiceConfig2W" | "ChangeServiceConfig2A" => match service_of(ctx, args[0], SERVICE_CHANGE_CONFIG) {
            Err(code) => fail(ctx, code),
            Ok(service) => {
                // (SERVICE_DESCRIPTION's pointer read whole.)
                if args[1] == 1 && whole(2) != 0 {
                    let text = memory.read_ptr_at(whole(2)).unwrap_or(0);
                    if let Some(description) = read_text(memory, text, wide) {
                        let _ = set_description(&service, &description);
                    }
                }
                // SERVICE_DELAYED_AUTO_START_INFO: started after the other
                // automatic services at boot (`boot`).
                if args[1] == 3 && whole(2) != 0 {
                    let _ = set_delayed(&service, memory.read_u32_at(whole(2)).unwrap_or(0) != 0);
                }
                // (Failure actions and the rest: taken, not acted on.)
                succeed(ctx, 1)
            }
        },
        // (service, SECURITY_INFORMATION, buffer, size, &needed)
        "QueryServiceObjectSecurity" => match service_of(ctx, args[0], READ_CONTROL) {
            Err(code) => fail(ctx, code),
            Ok(service) => {
                let stored = security(&service);
                let info = args[1];
                let owner = (info & 1 != 0).then(|| sid_of(&stored, 4)).flatten();
                let group = (info & 2 != 0).then(|| sid_of(&stored, 8)).flatten();
                let dacl = (info & 4 != 0).then(|| dacl_of(&stored)).flatten();
                let block = descriptor::self_relative(owner.as_ref(), group.as_ref(), dacl.as_deref());
                give(ctx, memory, &block, whole(2), args[3], whole(4))
            }
        },
        // (service, SECURITY_INFORMATION, descriptor)
        "SetServiceObjectSecurity" => {
            let info = args[1];
            let needs = if info & 4 != 0 { WRITE_DAC } else { 0 } | if info & 3 != 0 { WRITE_OWNER } else { 0 };
            match service_of(ctx, args[0], needs) {
                Err(code) => fail(ctx, code),
                Ok(service) => match read_descriptor(memory, whole(2)) {
                    None => fail(ctx, 1338), // ERROR_INVALID_SECURITY_DESCR
                    Some((owner, group, dacl)) => {
                        let stored = security(&service);
                        let owner = if info & 1 != 0 { owner } else { sid_of(&stored, 4) };
                        let group = if info & 2 != 0 { group } else { sid_of(&stored, 8) };
                        // Generic rights in the new entries become the
                        // service's own, as the SCM stores them (Mozilla
                        // grants Users GENERIC_READ: query and interrogate).
                        let dacl = if info & 4 != 0 { dacl.map(|acl| map_generic_rights(&acl)) } else { dacl_of(&stored) };
                        set_security(&service, &descriptor::self_relative(owner.as_ref(), group.as_ref(), dacl.as_deref()));
                        succeed(ctx, 1)
                    }
                },
            }
        }
        // (manager, name, buffer, &size in characters)
        "GetServiceKeyNameW" | "GetServiceKeyNameA" | "GetServiceDisplayNameW" | "GetServiceDisplayNameA" => {
            if let Err(code) = manager_of(ctx, args[0], 0) {
                return Some(ApiOutcome::new(fail(ctx, code), count));
            }
            let given = read_text(memory, whole(1), wide).unwrap_or_default();
            let found = if name.starts_with("GetServiceKeyName") {
                key_name(&given).or_else(|| find(&given))
            } else {
                config(&given).map(|c| c.display_name)
            };
            match found {
                None => fail(ctx, ERROR_SERVICE_DOES_NOT_EXIST),
                Some(text) => {
                    let bytes = encode(&text, wide);
                    let units = (bytes.len() / if wide { 2 } else { 1 }) as u32;
                    let room = memory.read_u32_at(whole(3)).unwrap_or(0);
                    let _ = memory.write_u32_at(whole(3), units - 1);
                    if whole(2) == 0 || room < units {
                        fail(ctx, ERROR_INSUFFICIENT_BUFFER)
                    } else {
                        let _ = memory.write_bytes_at(whole(2), &bytes);
                        succeed(ctx, 1)
                    }
                }
            }
        }
        // (service, argc, argv)
        "StartServiceW" | "StartServiceA" => match service_of(ctx, args[0], SERVICE_START) {
            Err(code) => fail(ctx, code),
            Ok(service) => {
                let mut service_args = Vec::new();
                // (The argument vector and its strings whole.)
                let ptr = u64::from(memory.ptr_size());
                for i in 0..u64::from(args[1].min(64)) {
                    let at = memory.read_ptr_at(whole(2) + i * ptr).unwrap_or(0);
                    service_args.push(read_text(memory, at, wide).unwrap_or_default());
                }
                match start_service(ctx, memory, &service, &service_args) {
                    Ok(true) => succeed(ctx, 1),
                    // Made again later.
                    Ok(false) => 0,
                    Err(code) => fail(ctx, code),
                }
            }
        },
        // (service, control, &SERVICE_STATUS)
        "ControlService" | "ControlServiceExW" | "ControlServiceExA" => {
            let control = args[1];
            let needs = match control {
                SERVICE_CONTROL_STOP => SERVICE_STOP,
                SERVICE_CONTROL_PAUSE | SERVICE_CONTROL_CONTINUE | 6..=10 => SERVICE_PAUSE_CONTINUE,
                SERVICE_CONTROL_INTERROGATE => SERVICE_INTERROGATE,
                128..=255 => SERVICE_USER_DEFINED_CONTROL,
                _ => 0,
            };
            // (ControlServiceEx: level 1, SERVICE_CONTROL_STATUS_REASON_PARAMS,
            // its status after the reason and the comment: dwReason at 0,
            // pszComment at 4 (8 in a 64-bit process), ServiceStatus at 8
            // (16). The structure and the status whole, #2080.)
            let ptr = if ptr64 { 8 } else { 4 };
            let status_at = if name == "ControlService" { whole(2) } else if whole(3) != 0 { whole(3) + 2 * ptr } else { 0 };
            match service_of(ctx, args[0], needs) {
                Err(code) => fail(ctx, code),
                Ok(_) if needs == 0 => fail(ctx, ERROR_INVALID_PARAMETER),
                Ok(service) => match control_service(ctx, memory, name, args, &service, control) {
                    Ok(true) => {
                        write_status(memory, status_at, &status(&service), false);
                        succeed(ctx, 1)
                    }
                    Ok(false) => 0,
                    Err(code) => {
                        if matches!(code, ERROR_INVALID_SERVICE_CONTROL | ERROR_SERVICE_CANNOT_ACCEPT_CTRL | ERROR_SERVICE_NOT_ACTIVE) {
                            write_status(memory, status_at, &status(&service), false);
                        }
                        fail(ctx, code)
                    }
                },
            }
        }
        // (SERVICE_TABLE_ENTRY[])
        "StartServiceCtrlDispatcherW" | "StartServiceCtrlDispatcherA" => match dispatcher(ctx, memory, name, args, wide) {
            Ok(Some(value)) => succeed(ctx, value),
            Ok(None) => 0,
            Err(code) => fail(ctx, code),
        },
        // (name, Handler) / (name, HandlerEx, context)
        "RegisterServiceCtrlHandlerW" | "RegisterServiceCtrlHandlerA" | "RegisterServiceCtrlHandlerExW" | "RegisterServiceCtrlHandlerExA" => {
            let ex = name.contains("Ex");
            let service = read_text(memory, whole(0), wide).unwrap_or_default();
            let handler = Handler { function: args[1], context: if ex { whole(2) } else { 0 }, ex };
            if args[1] == 0 {
                fail(ctx, ERROR_INVALID_PARAMETER)
            } else {
                match register_handler(pid, &service, handler) {
                    Ok(handle) => succeed(ctx, handle),
                    Err(code) => fail(ctx, code),
                }
            }
        }
        // (status handle, &SERVICE_STATUS)
        "SetServiceStatus" => {
            let words: Vec<u32> = memory
                .read_bytes_at(whole(1), 28)
                .unwrap_or_default()
                .chunks_exact(4)
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            let pid = ctx.shared.borrow().pid;
            if !is_status_handle(pid, args[0]) {
                fail(ctx, ERROR_INVALID_HANDLE)
            } else if words.len() < 7 {
                fail(ctx, ERROR_INVALID_PARAMETER)
            } else {
                let status = Status {
                    service_type: words[0],
                    state: words[1],
                    controls_accepted: words[2],
                    win32_exit_code: words[3],
                    specific_exit_code: words[4],
                    checkpoint: words[5],
                    wait_hint: words[6],
                    pid,
                };
                match set_status(pid, args[0], status) {
                    Ok(()) => succeed(ctx, 1),
                    Err(code) => fail(ctx, code),
                }
            }
        }
        // A service's thread's first code: on to ServiceMain(argc, argv).
        "OTW_ServiceMainStart" => {
            let Some((main, argc, argv)) = starts().remove(&args[0]) else {
                return Some(ApiOutcome::new(0, count));
            };
            let registers = memory.registers()?;
            if memory.is_arm64() {
                // X0, X1; the return address stays in LR.
                memory.request_resume(crate::win32::Resume { esp: registers.esp, ebp: 0, eip: main, regs: Some([argc, 0, argv, 0, 0, 0]), eflags: None });
            } else if ptr64 {
                let mut full = memory.full_registers()?;
                full.rip = u64::from(main);
                full.gpr[4] = u64::from(registers.esp); // rsp: the return address
                full.gpr[1] = u64::from(argc); // rcx
                full.gpr[2] = u64::from(argv); // rdx
                memory.request_resume_full(full);
            } else {
                // stdcall ServiceMain(argc, argv) where a one-argument
                // thread routine was called: its frame one slot lower, so
                // that `ret 8` leaves the stack as `ret 4` would have.
                let ret = memory.read_u32(registers.esp).unwrap_or(0);
                let esp = registers.esp - 4;
                let _ = memory.write_u32(esp, ret);
                let _ = memory.write_u32(esp + 4, argc);
                let _ = memory.write_u32(esp + 8, argv);
                memory.request_resume(crate::win32::Resume { esp, ebp: registers.ebp, eip: main, regs: None, eflags: None });
            }
            0
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

/// StartService's work: start the service's process and wait for its
/// dispatcher. Ok(false) when the thread came off the CPU (the call is
/// made again, and goes on waiting).
pub fn start_service(ctx: &ApiContext, memory: &mut dyn GuestMemory, service: &str, args: &[String]) -> Result<bool, u32> {
    let pid = ctx.shared.borrow().pid;
    let thread = memory.current_thread();
    if let Begin::Start(config) = begin_start(service, (pid, thread), args)? {
        run_program(ctx, service, &config)?;
    }
    loop {
        match start_progress(service) {
            Some(result) => return result.map(|()| true),
            None => {
                if !crate::win32::sync::pause(ctx, memory, 20) {
                    return Ok(false);
                }
            }
        }
    }
}

/// Start a service's process for `begin_start`'s `config`.
fn run_program(ctx: &ApiContext, service: &str, config: &Config) -> Result<(), u32> {
    let expanded = crate::win32::env::expand(ctx, &config.image_path);
    let (program, line) = program_of(&expanded);
    match launch(ctx, &program, &line) {
        Ok(child) => {
            // Known as the service's before it runs (it was created
            // suspended), so that its dispatcher finds the service.
            started(service, child);
            crate::win32::kobj::with(|k| {
                if let Some(process) = k.processes.get_mut(&child) {
                    process.suspended = false;
                }
            });
            crate::win32::kobj::notify();
            Ok(())
        }
        Err(code) => {
            start_failed(service, code);
            Err(code)
        }
    }
}

/// StartService for OTW's own code that cannot wait on a guest thread
/// (Windows Installer's StartServices, #38): the service's process is
/// started and the service is START_PENDING until its dispatcher
/// connects; nothing waits for that.
pub fn start_without_waiting(ctx: &ApiContext, service: &str, args: &[String]) -> Result<(), u32> {
    let pid = ctx.shared.borrow().pid;
    match begin_start(service, (pid, u32::MAX), args)? {
        Begin::Start(config) => run_program(ctx, service, &config),
        Begin::Waiting => Ok(()),
    }
}

/// Start a service's program: on its own (`services`), as LocalSystem.
/// Its process id.
fn launch(ctx: &ApiContext, program: &str, line: &str) -> Result<u32, u32> {
    let Some(launcher) = ctx.shared.borrow().launcher.0.clone() else {
        return Err(ERROR_SERVICE_REQUEST_TIMEOUT);
    };
    // (The program's path in UTF-8, as OTW's paths are, #706.)
    let path = program.as_bytes().to_vec();
    let is64 = crate::win32::spawn::image_is64(&path).map_err(|_| 2u32)?; // ERROR_FILE_NOT_FOUND
    let options = crate::win32::LaunchOptions {
        service: true,
        standalone: true,
        hidden: true,
        suspended: true,
        // DETACHED_PROCESS | CREATE_NO_WINDOW: no console.
        creation_flags: 0x0800_0008,
        image64: Some(is64),
        ..Default::default()
    };
    ctx.shared.borrow_mut().pending_token = Some(local_system());
    let started = launcher.start(ctx, &path, line.as_bytes(), b"C:\\WINDOWS\\SYSTEM", options);
    ctx.shared.borrow_mut().pending_token = None;
    match started {
        Ok(child) => {
            if trace() {
                eprintln!("[services] {program} runs as process {child:#x}");
            }
            Ok(child)
        }
        Err(error) => {
            eprintln!("[services] {program} did not start: {error}");
            Err(193) // ERROR_BAD_EXE_FORMAT
        }
    }
}

/// ControlService's work: send the control and wait for the handler.
/// Ok(false) when the thread came off the CPU.
fn control_service(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], service: &str, control: u32) -> Result<bool, u32> {
    let thread = memory.current_thread();
    let call: &'static str = match name {
        "ControlServiceExW" => "ControlServiceExW",
        "ControlServiceExA" => "ControlServiceExA",
        _ => "ControlService",
    };
    let number = match crate::win32::sync::made_again(ctx, thread, call, args) {
        Some(number) => u64::from(number),
        None => send_control(service, control)?,
    };
    // (The control's number tells one ControlService from the next.)
    crate::win32::sync::limits::limited(ctx, memory, call, &[number], |_| WAIT_MS as u32, |memory, limit| loop {
        if control_handled(service, number) {
            return Ok(true);
        }
        if limit.over() {
            return Err(ERROR_SERVICE_REQUEST_TIMEOUT);
        }
        if !crate::win32::sync::pause(ctx, memory, 20) {
            crate::win32::sync::came_off_in(ctx, thread, call, args, number as u32);
            return Ok(false);
        }
    })
}

/// StartServiceCtrlDispatcher's work: connect, start ServiceMain, then
/// hand controls to the handler until the services stop. Ok(Some(TRUE))
/// at the end, Ok(None) when the thread came off the CPU.
fn dispatcher(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32], wide: bool) -> Result<Option<u32>, u32> {
    let pid = ctx.shared.borrow().pid;
    let thread = memory.current_thread();
    let call: &'static str = if wide { "StartServiceCtrlDispatcherW" } else { "StartServiceCtrlDispatcherA" };
    let _ = name;
    if crate::win32::sync::made_again(ctx, thread, call, args).is_none() {
        // The table: (name, ServiceMain) pairs, ended by NULLs.
        // (The table and its names whole: a 64-bit program's may be above
        // 4 GiB, #2080.)
        let ptr = u64::from(memory.ptr_size());
        let base = crate::win32::x64::whole_arg(ctx, args, 0);
        let mut table = Vec::new();
        for i in 0..32 {
            let at = base + i * 2 * ptr;
            // A 64-bit ServiceMain above 4 GiB runs through a thunk (#280).
            let address = memory.read_ptr_at(at + ptr).unwrap_or(0);
            let main = crate::win32::x64::code(ctx, memory, address);
            if main == 0 {
                break;
            }
            let entry = memory.read_ptr_at(at).unwrap_or(0);
            table.push((read_text(memory, entry, wide).unwrap_or_default(), main));
        }
        if table.is_empty() {
            return Err(ERROR_INVALID_PARAMETER);
        }
        let Some((service, service_args)) = connect(pid) else {
            return Err(ERROR_FAILED_SERVICE_CONTROLLER_CONNECT);
        };
        // A service of its own process: the table's first entry, whatever
        // its name.
        let main = table.iter().find(|(n, _)| n.eq_ignore_ascii_case(&service)).unwrap_or(&table[0]).1;
        let (argc, argv) = arguments_block(ctx, memory, &service_args, wide);
        let token = {
            let mut starts = starts();
            let token = 0x5E00_0000 | (starts.len() as u32 + thread) & 0xFFFF;
            starts.insert(token, (main, argc, argv));
            token
        };
        let start = ctx.builtin_proc("OTW_ServiceMainStart");
        let created = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName("CreateThread".into()), &[0, 0, start, token, 0, 0], 0);
        if created.is_none_or(|o| o.value == 0) {
            starts().remove(&token);
            return Err(8); // ERROR_NOT_ENOUGH_MEMORY
        }
        if trace() {
            eprintln!("[services] process {pid:#x} runs {service}: ServiceMain {main:#x}({argc}, {service_args:?})");
        }
    }
    loop {
        while let Some((service, handler, control, number)) = take_control(pid) {
            if trace() {
                eprintln!("[services] {service}: control {control} to {:#x}", handler.function);
            }
            if handler.ex {
                memory.call_guest_wide(handler.function, &[u64::from(control), 0, 0, handler.context]);
            } else {
                memory.call_guest_wide(handler.function, &[u64::from(control)]);
            }
            control_done(&service, number);
        }
        if all_stopped(pid) {
            return Ok(Some(1));
        }
        if !crate::win32::sync::pause(ctx, memory, 20) {
            crate::win32::sync::came_off_in(ctx, thread, call, args, 1);
            return Ok(None);
        }
    }
}

/// ServiceMain's arguments in the program's memory: argc and argv.
fn arguments_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[String], wide: bool) -> (u32, u32) {
    let ptr = memory.ptr_size();
    let texts: Vec<Vec<u8>> = args.iter().map(|a| encode(a, wide)).collect();
    let size = ptr * (args.len() as u32 + 1) + texts.iter().map(|t| t.len() as u32 + 1).sum::<u32>();
    let block = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
    let mut at = block + ptr * (args.len() as u32 + 1);
    for (i, text) in texts.iter().enumerate() {
        let _ = memory.write_ptr(block + i as u32 * ptr, u64::from(at));
        let _ = memory.write_bytes(at, text);
        at += text.len() as u32 + 1;
        at += at % 2;
    }
    let _ = memory.write_ptr(block + args.len() as u32 * ptr, 0);
    (args.len() as u32, block)
}
