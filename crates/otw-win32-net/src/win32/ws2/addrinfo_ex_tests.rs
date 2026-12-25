//! GetAddrInfoExW and GetAddrInfoExCancel against Windows'
//! (`iphlp1614.c r1642`, run 51329895686, #1643).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{x64, x86, Calls, Sparse};

const WINDOWS: &str = include_str!("testdata/addrinfoex1643-windows.txt");

const NAME: u32 = 0x1000;
const SERVICE: u32 = 0x1200;
const HINTS: u32 = 0x1400;
const RESULT: u32 = 0x1500;
const TIMEOUT: u32 = 0x1600;
const OVERLAPPED: u32 = 0x1700;
const HANDLE: u32 = 0x1800;
const ROUTINE: u32 = 0x0040_2000;

fn line(prefix: &str) -> &'static str {
    WINDOWS.lines().find_map(|l| l.strip_prefix(prefix)).unwrap_or_else(|| panic!("{prefix} measured"))
}

fn lines(prefix: &str) -> Vec<&'static str> {
    WINDOWS.lines().filter_map(|l| l.strip_prefix(prefix)).collect()
}

fn winsock(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::winsock::dispatch(ctx, memory, &ImportName::ByName(name.into()), args).unwrap_or_else(|| panic!("{name}")).value
}

fn kernel32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
}

/// One call as the probe makes it.
#[derive(Clone, Copy, Default)]
struct Call {
    name: Option<&'static str>,
    service: Option<&'static str>,
    namespace: u32,
    /// (flags, family, socktype)
    hints: Option<(u32, u32, u32)>,
    timeout: bool,
    handle: bool,
    /// An OVERLAPPED, with this event (0: none).
    overlapped: Option<u32>,
    routine: bool,
}

fn put_text(memory: &mut dyn GuestMemory, at: u32, text: &str) {
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes(at, &bytes);
}

/// The call's arguments, its memory laid out as the probe's.
fn arguments(memory: &mut dyn GuestMemory, call: &Call) -> Vec<u32> {
    let ptr = memory.ptr_size();
    if let Some(name) = call.name {
        put_text(memory, NAME, name);
    }
    if let Some(service) = call.service {
        put_text(memory, SERVICE, service);
    }
    let _ = memory.write_bytes(HINTS, &[0; 72]);
    if let Some((flags, family, socktype)) = call.hints {
        for (i, value) in [flags, family, socktype].into_iter().enumerate() {
            let _ = memory.write_u32(HINTS + 4 * i as u32, value);
        }
    }
    let _ = memory.write_ptr(RESULT, 0x1234);
    let _ = memory.write_ptr(HANDLE, 0x5678);
    let _ = memory.write_bytes(TIMEOUT, &[1, 0, 0, 0, 0, 0, 0, 0]);
    let _ = memory.write_bytes(OVERLAPPED, &[0; 32]);
    if let Some(event) = call.overlapped {
        let _ = memory.write_ptr(OVERLAPPED + 2 * ptr + 8, u64::from(event));
    }
    vec![
        if call.name.is_some() { NAME } else { 0 },
        if call.service.is_some() { SERVICE } else { 0 },
        call.namespace,
        0,
        if call.hints.is_some() { HINTS } else { 0 },
        RESULT,
        if call.timeout { TIMEOUT } else { 0 },
        if call.overlapped.is_some() { OVERLAPPED } else { 0 },
        if call.routine { ROUTINE } else { 0 },
        if call.handle { HANDLE } else { 0 },
    ]
}

fn pointer(memory: &mut dyn GuestMemory, at: u32, sentinel: u64) -> &'static str {
    match memory.read_ptr(at).unwrap() {
        0 => "null",
        value if value == sentinel => "unchanged",
        _ => "set",
    }
}

/// The answer's ADDRINFOEX chain as the probe prints it.
fn entries(memory: &mut dyn GuestMemory, asked: Option<&str>) -> Vec<String> {
    let ptr = memory.ptr_size();
    let (_, canonname_at, addr_at, next_at) = layout(ptr);
    let mut out = Vec::new();
    let mut info = memory.read_ptr(RESULT).unwrap() as u32;
    while info != 0 && out.len() < 16 {
        let u = |memory: &mut dyn GuestMemory, at: u32| memory.read_u32(info + at).unwrap();
        let (flags, family, socktype, protocol, addrlen) = (u(memory, 0), u(memory, 4), u(memory, 8), u(memory, 12), memory.read_ptr(info + 16).unwrap());
        let canon = match memory.read_ptr(info + canonname_at).unwrap() as u32 {
            0 => "null",
            va => {
                let text = String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va));
                if text == "localhost" { "localhost" } else if Some(text.as_str()) == asked { "asked" } else { "other" }
            }
        };
        let blob = if memory.read_ptr(info + canonname_at + ptr * 2).unwrap() == 0 { "null" } else { "set" };
        let bloblen = memory.read_ptr(info + canonname_at + ptr * 3).unwrap();
        let provider = if memory.read_ptr(info + canonname_at + ptr * 4).unwrap() == 0 { "null" } else { "set" };
        let sa = memory.read_ptr(info + addr_at).unwrap() as u32;
        let s = memory.read_bytes(sa, 28).unwrap();
        let port = u16::from_be_bytes([s[2], s[3]]);
        let addr = match family {
            2 => format!("v4:{}:{port}", Ipv4Addr::new(s[4], s[5], s[6], s[7])),
            _ => format!("v6:{}:{port}:scope?:flow0:scopeval0:scope0", s[8..24].iter().map(|b| format!("{b:02x}")).collect::<String>()),
        };
        out.push(format!(
            "flags={flags:#x} family={family} socktype={socktype} protocol={protocol} addrlen={addrlen} canon={canon} blob={blob} bloblen={bloblen} provider={provider} addr={addr}"
        ));
        info = memory.read_ptr(info + next_at).unwrap() as u32;
    }
    out
}

/// Windows' entries of `tag`, the IPv6 ones left out (OTW has no IPv6
/// addresses) when `v4_only`.
fn windows_entries(prefix: &str, tag: &str, v4_only: bool) -> Vec<String> {
    lines(&format!("{prefix} {tag}["))
        .into_iter()
        .map(|l| l.split_once("] ").unwrap().1.to_string())
        .filter(|l| !v4_only || l.contains(" family=2 "))
        .collect()
}

fn last_error(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    winsock(ctx, memory, "WSAGetLastError", &[])
}

/// A synchronous call: Windows' head line and entries.
fn sync(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: &Call) -> (String, Vec<String>) {
    let args = arguments(memory, call);
    winsock(ctx, memory, "WSASetLastError", &[0xBEEF]);
    let ret = winsock(ctx, memory, "GetAddrInfoExW", &args);
    let head = format!("ret={ret} lasterr={} result={} handle={}", last_error(ctx, memory), pointer(memory, RESULT, 0x1234), pointer(memory, HANDLE, 0x5678));
    let found = if ret == 0 { entries(memory, call.name) } else { Vec::new() };
    if ret == 0 {
        let first = memory.read_ptr(RESULT).unwrap() as u32;
        assert_eq!(winsock(ctx, memory, "FreeAddrInfoExW", &[first]), 0);
    }
    (head, found)
}

const fn v4(flags: u32, socktype: u32) -> Option<(u32, u32, u32)> {
    Some((flags, 2, socktype))
}

fn sync_cases() -> Vec<(&'static str, Call)> {
    let localhost = Call { name: Some("localhost"), hints: v4(0, 0), ..Call::default() };
    let unspec = Some((0, 0, 0));
    vec![
        ("localhost4", localhost),
        ("localhost", Call { hints: unspec, ..localhost }),
        ("localhost_nohints", Call { hints: None, ..localhost }),
        ("localhost_dns", Call { namespace: 12, ..localhost }),
        ("localhost_ns99", Call { namespace: 99, ..localhost }),
        ("localhost_stream", Call { service: Some("80"), hints: v4(0, 1), ..localhost }),
        ("localhost_http", Call { service: Some("http"), hints: v4(0, 1), ..localhost }),
        ("localhost_badservice", Call { service: Some("nosuchservice"), ..localhost }),
        ("numeric", Call { name: Some("127.0.0.1"), service: Some("443"), hints: unspec, ..localhost }),
        ("numeric_canon", Call { name: Some("127.0.0.1"), hints: Some((2, 0, 0)), ..localhost }),
        ("numeric_v6", Call { name: Some("::1"), hints: unspec, ..localhost }),
        ("nullname", Call { name: None, service: Some("80"), ..localhost }),
        ("nullname_passive", Call { name: None, service: Some("80"), hints: v4(1, 0), ..localhost }),
        ("nullboth", Call { name: None, ..localhost }),
        ("timeout_sync", Call { timeout: true, ..localhost }),
        ("handle_sync", Call { handle: true, ..localhost }),
    ]
}

/// ADDRINFOEX is laid out as on Windows, 32- and 64-bit (#1643).
#[test]
fn addrinfoex_is_laid_out_as_on_windows() {
    for (prefix, ptr) in [("exsizeof ", 8), ("x86 exsizeof ", 4)] {
        let measured = line(prefix);
        let field = |key: &str| measured.split(' ').find_map(|f| f.strip_prefix(&format!("{key}="))).unwrap().parse::<u32>().unwrap();
        let (size, canonname, addr, next) = layout(ptr);
        assert_eq!((field("addrinfoexw"), field("canonname"), field("addr"), field("next")), (size, canonname, addr, next), "{prefix}");
        assert_eq!((field("addrlen"), field("blob"), field("provider")), (16, canonname + 2 * ptr, canonname + 4 * ptr));
    }
}

/// Synchronous lookups answer, fail and lay out their answers as on
/// Windows: the hints' socket type and protocol as they are, port 0 for a
/// service there is none of, AI_NUMERICHOST and the text as the canonical
/// name for an address, the loopback (or, passive, any) address without a
/// name; IPv4 only, OTW having no IPv6 addresses (#1643).
#[test]
fn synchronous_lookups_answer_as_on_windows() {
    for (ctx, mut m) in [x64(), x86()] {
        for (tag, call) in sync_cases() {
            let (head, found) = sync(&ctx, &mut m, &call);
            assert_eq!(head, line(&format!("exsync {tag} ")), "{tag}, {}-bit", m.ptr_size() * 8);
            // (An IPv6 address given as text is answered as it is.)
            assert_eq!(found, windows_entries("exsync", tag, tag != "numeric_v6"), "{tag}, {}-bit", m.ptr_size() * 8);
        }
    }
}

/// Where OTW answers otherwise, and why (#1643): localhost has no IPv6
/// address here, a family there is none of is Server 2022's
/// WSAEAFNOSUPPORT (2025 answered WSA_NOT_ENOUGH_MEMORY), a name's
/// canonical name is the name (Windows gave localhost another), a NULL
/// result pointer is WSAEINVAL (Windows faults); a name no one knows is
/// WSAHOST_NOT_FOUND as on Windows.
#[test]
fn where_otw_answers_otherwise() {
    let (ctx, mut m) = x64();
    let localhost = Call { name: Some("localhost"), hints: v4(0, 0), ..Call::default() };
    assert!(line("exsync localhost_v6 ").starts_with("ret=0 "));
    assert_eq!(sync(&ctx, &mut m, &Call { hints: Some((0, 23, 0)), ..localhost }).0, "ret=11001 lasterr=11001 result=null handle=unchanged");
    assert!(WINDOWS.lines().take(3).any(|l| l.contains("10047 on 2022")));
    assert_eq!(sync(&ctx, &mut m, &Call { hints: Some((0, 99, 0)), ..localhost }).0, "ret=10047 lasterr=10047 result=null handle=unchanged");
    let (head, found) = sync(&ctx, &mut m, &Call { hints: v4(2, 0), ..localhost });
    assert_eq!(head, line("exsync localhost_canon "));
    assert_eq!(found, windows_entries("exsync", "localhost_canon", true).iter().map(|l| l.replace("canon=other", "canon=localhost")).collect::<Vec<_>>());
    assert_eq!(line("exsync noresult "), "fault=0xc0000005");
    let mut args = arguments(&mut m, &localhost);
    args[5] = 0;
    assert_eq!(winsock(&ctx, &mut m, "GetAddrInfoExW", &args), 10022);
    let query = Query { name: Some("otw1643-nosuch.invalid".into()), ..Query::default() };
    assert_eq!(format!("ret={}", answer(&query, &|_| Ok(Vec::new())).unwrap_err()), line("exsync nosuch ").split(' ').next().unwrap());
    assert_eq!(answer(&query, &|_| Err(ServerFailure)), Err(WSATRY_AGAIN), "name servers not reached, as getaddrinfo");
}

/// GetAddrInfoExCancel of NULL, of no handle and of one that is none is
/// WSA_INVALID_HANDLE, the last error left alone; so is a lookup's that
/// ended, as all of OTW's have by then. GetAddrInfoExOverlappedResult is
/// the OVERLAPPED's Internal as it is (#1643).
#[test]
fn cancel_and_overlapped_result_answer_as_on_windows() {
    let (ctx, mut m) = x64();
    let _ = m.write_ptr(HANDLE, 0);
    let _ = m.write_ptr(HANDLE + 8, 0x1234_5678);
    for (tag, args) in [("null", [0]), ("zero", [HANDLE]), ("bogus", [HANDLE + 8])] {
        winsock(&ctx, &mut m, "WSASetLastError", &[0xBEEF]);
        let ret = winsock(&ctx, &mut m, "GetAddrInfoExCancel", &args);
        assert_eq!(format!("ret={ret} lasterr={}", last_error(&ctx, &mut m)), line(&format!("excancel {tag} ")), "{tag}");
    }
    winsock(&ctx, &mut m, "WSASetLastError", &[0xBEEF]);
    let ret = winsock(&ctx, &mut m, "GetAddrInfoExOverlappedResult", &[0]);
    assert_eq!(format!("ret={ret} lasterr={}", last_error(&ctx, &mut m)), line("exmisc overlapped_result_null "));
    for (tag, internal) in [("pending", 0x103u64), ("cancelled_status", 0xC000_0120), ("11001", 11001)] {
        let _ = m.write_ptr(OVERLAPPED, internal);
        let ret = winsock(&ctx, &mut m, "GetAddrInfoExOverlappedResult", &[OVERLAPPED]) as i32;
        assert_eq!(format!("ret={ret}"), line(&format!("exmisc overlapped_result_{tag} ")), "{tag}");
    }
}

/// An OVERLAPPED call: its value and last error, then its state once it
/// ended (the probe's end lines), and the cancel of its handle after.
fn overlapped(ctx: &ApiContext, m: &mut dyn GuestMemory, tag: &str, call: &Call) {
    let args = arguments(m, call);
    winsock(ctx, m, "WSASetLastError", &[0xBEEF]);
    let ret = winsock(ctx, m, "GetAddrInfoExW", &args);
    let measured = line(&format!("exasync {tag} ret="));
    let head = format!("{ret} lasterr={}", last_error(ctx, m));
    assert!(measured.starts_with(&format!("{head} ")), "{tag}: {head} / {measured}");
    if ret != WSA_IO_PENDING {
        // Answered in the call (or refused): all of it as on Windows.
        let event = call.overlapped.unwrap_or(0);
        let state = match event {
            0 => "none",
            _ if kernel32(ctx, m, "WaitForSingleObject", &[event, 0]) == 0 => "set",
            _ => "unset",
        };
        let ours = format!(
            "{head} result={} handle={} internal={:#x} high={:#x} event={state}",
            pointer(m, RESULT, 0x1234),
            pointer(m, HANDLE, 0x5678),
            m.read_ptr(OVERLAPPED).unwrap(),
            m.read_ptr(OVERLAPPED + m.ptr_size()).unwrap()
        );
        assert_eq!(ours, measured, "{tag}");
    } else {
        assert_eq!(pointer(m, HANDLE, 0x5678), "set", "{tag}: its handle");
    }
    if let Some(event) = call.overlapped.filter(|&e| e != 0) {
        let waited = kernel32(ctx, m, "WaitForSingleObject", &[event, 0]);
        assert_eq!(format!("{waited:#x}"), line(&format!("exasync {tag} event_wait=")), "{tag}: its event");
    }
    winsock(ctx, m, "WSASetLastError", &[0xBEEF]);
    let result = winsock(ctx, m, "GetAddrInfoExOverlappedResult", &[OVERLAPPED]);
    let ours = format!(
        "{result} lasterr={} internal={:#x} high={:#x} result={}",
        last_error(ctx, m),
        m.read_ptr(OVERLAPPED).unwrap(),
        m.read_ptr(OVERLAPPED + m.ptr_size()).unwrap(),
        pointer(m, RESULT, 0x1234)
    );
    assert_eq!(ours, line(&format!("exasync {tag} overlapped_result=")), "{tag}: its end");
    let mut found = entries(m, call.name);
    if result != 0 {
        found.clear();
    }
    assert_eq!(found, windows_entries("exasync", tag, true), "{tag}: its answer");
    if call.handle && m.read_ptr(HANDLE).unwrap() != 0x5678 {
        winsock(ctx, m, "WSASetLastError", &[0xBEEF]);
        let ret = winsock(ctx, m, "GetAddrInfoExCancel", &[HANDLE]);
        assert_eq!(format!("ret={ret} lasterr={}", last_error(ctx, m)), line(&format!("exasync {tag} cancel_after ")), "{tag}: cancelled after");
    }
}

/// With an OVERLAPPED and an event: a name is WSA_IO_PENDING with a
/// handle, then the result, Internal 0 and the event set; an address is
/// answered in the call with no event; neither an event nor a routine, or
/// both, WSAEINVAL; a timeout is taken (#1643).
#[test]
fn lookups_with_an_event_end_as_on_windows() {
    for (ctx, mut m) in [x64(), x86()] {
        let event = kernel32(&ctx, &mut m, "CreateEventW", &[0, 1, 0, 0]);
        let localhost = Call { name: Some("localhost"), hints: v4(0, 0), handle: true, overlapped: Some(event), ..Call::default() };
        overlapped(&ctx, &mut m, "event_localhost", &localhost);
        kernel32(&ctx, &mut m, "ResetEvent", &[event]);
        overlapped(&ctx, &mut m, "event_numeric", &Call { name: Some("127.0.0.1"), hints: Some((0, 0, 0)), ..localhost });
        overlapped(&ctx, &mut m, "noevent_localhost", &Call { overlapped: Some(0), ..localhost });
        overlapped(&ctx, &mut m, "routine_event_localhost", &Call { routine: true, ..localhost });
        assert_eq!(sync(&ctx, &mut m, &Call { overlapped: None, routine: true, handle: false, ..localhost }).0.split(" handle").next().unwrap(), line("exmisc routine_no_overlapped "));
        let args = arguments(&mut m, &Call { timeout: true, handle: false, ..localhost });
        let ret = winsock(&ctx, &mut m, "GetAddrInfoExW", &args);
        assert_eq!(format!("{ret} lasterr={}", last_error(&ctx, &mut m)), line("exmisc timeout_overlapped ret="));
        assert_eq!(winsock(&ctx, &mut m, "GetAddrInfoExOverlappedResult", &[OVERLAPPED]).to_string(), line("exmisc timeout_overlapped result="));
    }
}

/// With a routine: WSA_IO_PENDING, the routine called on another thread
/// with (error, 0, the OVERLAPPED), its Internal the error by then, its
/// result the answer (none for a name no one knows), with or without a
/// handle (#1643).
#[test]
fn routines_are_called_on_another_thread_as_on_windows() {
    let (ctx, mut m) = x64();
    let localhost = Call { name: Some("localhost"), hints: v4(0, 0), handle: true, overlapped: Some(0), routine: true, ..Call::default() };
    for (tag, call, known) in [("routine_localhost", localhost, true), ("routine_nohandle", Call { handle: false, ..localhost }, true), ("routine_nosuch", Call { name: Some("otw1643-nosuch.invalid"), ..localhost }, false)] {
        let args = arguments(&mut m, &call);
        let mut told = Vec::new();
        let resolve = |_: &str| -> Result<Vec<Ipv4Addr>, ServerFailure> { Ok(if known { vec![Ipv4Addr::LOCALHOST] } else { Vec::new() }) };
        let ret = get_addr_info_ex(&ctx, &mut m, &args, true, &resolve, &mut |_, _, completion| told.push(completion));
        assert_eq!(format!("ret={ret}"), line(&format!("exasync {tag} ")).split(' ').next().unwrap(), "{tag}");
        let measured = line(&format!("{tag} routine calls="));
        let field = |key: &str| measured.split(' ').find_map(|f| f.strip_prefix(&format!("{key}="))).unwrap();
        assert_eq!((field("thread"), field("ov")), ("other", "same"));
        let error: u64 = field("err").parse().unwrap();
        assert_eq!(told, [Completion::Routine { routine: u64::from(ROUTINE), args: [error, field("bytes").parse().unwrap(), u64::from(OVERLAPPED)] }], "{tag}");
        assert_eq!(format!("{:#x}", m.read_ptr(OVERLAPPED).unwrap()), field("internal"), "{tag}: Internal when the routine runs");
        assert_eq!(pointer(&mut m, RESULT, 0x1234), line(&format!("exasync {tag} overlapped_result=")).rsplit("result=").next().unwrap(), "{tag}");
    }
    // Through WS2_32: the routine is submitted to a thread of its own.
    let (ctx, inner) = x64();
    let ctx = ApiContext { builtin: std::rc::Rc::new([(crate::win32::workers::POOL_CALL.to_string(), 0x7000_0410u32)].into_iter().collect()), ..ctx };
    let mut calls = Calls::new(inner);
    let args = arguments(&mut calls, &localhost);
    assert_eq!(winsock(&ctx, &mut calls, "GetAddrInfoExW", &args), WSA_IO_PENDING);
    assert_eq!(last_error(&ctx, &mut calls), WSA_IO_PENDING);
    assert_eq!(calls.threads.len(), 1, "a thread for OTW_ThreadpoolCallback");
    assert!(calls.calls.is_empty(), "not called on the calling thread");
}

/// A 32-bit program's lookups take their arguments from its stack.
#[test]
fn programs_of_32_bits_look_names_up() {
    let (ctx, mut m): (ApiContext, Sparse) = x86();
    let args = arguments(&mut m, &Call { name: Some("127.0.0.1"), service: Some("80"), hints: v4(0, 1), ..Call::default() });
    assert_eq!(crate::win32::nt6::testing::call32(&ctx, &mut m, "ws2_32.dll", "GetAddrInfoExW", &args), 0);
    assert_eq!(entries(&mut m, None), ["flags=0x4 family=2 socktype=1 protocol=0 addrlen=16 canon=null blob=null bloblen=0 provider=null addr=v4:127.0.0.1:80"]);
}
