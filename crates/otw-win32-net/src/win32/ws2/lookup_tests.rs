//! WSALookupServiceBegin, Next and End (#2132) replayed against Windows'
//! answers to windows-oracle `vsc2132.c` (Server 2025, x64: its `lookup`
//! lines, round b's `lookup b` lines; the x86 run's differ only in the
//! sizes), on a machine of two up network cards and a 13-letter host name
//! as the runners had, for 32- and 64-bit programs and a 64-bit program's
//! memory above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::Ipv4Addr;

use super::lookup::{self, Answer, LUP_RETURN_ADDR, LUP_RETURN_ALL, LUP_RETURN_BLOB, LUP_RETURN_NAME, SVCID_HOSTNAME, SVCID_INET_HOSTADDRBYNAME};
use crate::kernel::syscall::{Args, SystemCalls};
use crate::platform::netcard::CardStatus;
use crate::win32::nt6::testing::{x64, x86, High, Sparse};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt, ImportName};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/vsc2132-windows.txt");
const WINDOWS_B: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/vsc2132b-windows.txt");
const SET: u64 = 0x1_0000;
const BUF: u64 = 0x2_0000;
const HANDLE: u64 = 0x3_0000;
const LENGTH: u64 = 0x3_0010;
const CLASS: u64 = 0x3_0020;
const NAME: u64 = 0x3_0040;
const WSADATA: u64 = 0x3_1000;
const BUF_SIZE: usize = 8192;
const NS_DNS: u32 = 12;
const NS_NLA: u32 = 15;
/// A name as long as the runners' host names.
const HOST: &str = "otw-test-host";

fn ws2(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u64]) -> i32 {
    let wide = m.ptr_size() == 8;
    let import = ImportName::ByName(name.into());
    SystemCalls::call(ctx, m, "WS2_32.dll", &import, &Args::new(args.to_vec(), wide), 0).unwrap_or_else(|| panic!("{name}")).value as i32
}

fn error(ctx: &ApiContext, m: &mut dyn GuestMemory) -> i32 {
    ws2(ctx, m, "WSAGetLastError", &[])
}

fn ptr_at(m: &mut dyn GuestMemory, at: u64) -> u64 {
    let size = m.ptr_size() as usize;
    let bytes = m.read_bytes_at(at, size).unwrap();
    bytes.iter().rev().fold(0, |v, &b| v << 8 | u64::from(b))
}

fn put_ptr(m: &mut dyn GuestMemory, at: u64, value: u64) {
    let size = m.ptr_size() as usize;
    m.write_bytes_at(at, &value.to_le_bytes()[..size]).unwrap();
}

fn wide_text(m: &mut dyn GuestMemory, at: u64) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(m, at))
}

/// The machine of the test: two cards up, one down, the host name `HOST`.
fn machine(tag: &str) -> crate::win32::crt::TestDir {
    let drive = crate::win32::crt::TestDir::drive(tag);
    std::fs::create_dir_all(drive.join("WINDOWS")).unwrap();
    crate::win32::registry::set("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters", "Hostname", 1, HOST.as_bytes());
    let card = |last: u8, link: bool| CardStatus {
        driver: "test".into(),
        mac: [0x52, 0x54, 0, 0x12, 0x34, last],
        link,
        speed: Some(1_000_000_000),
        address: Some((Ipv4Addr::new(10, 0, last, 5), 24)),
        ..CardStatus::default()
    };
    crate::win32::netcfg::set_test_cards(Some(vec![card(1, true), card(2, false), card(3, true)]));
    drive
}

/// The set's fields' offsets: (namespace, query, csaddr count, csaddrs, outflags, blob).
fn fields(ptr: u64) -> [u64; 6] {
    if ptr == 8 { [40, 80, 88, 96, 104, 112] } else { [20, 40, 44, 48, 52, 56] }
}

fn sizeof(ptr: u64) -> u64 {
    if ptr == 8 { 120 } else { 60 }
}

/// A WSAQUERYSETW of `ns`, `class` and `name` at SET.
fn query(m: &mut dyn GuestMemory, ns: u32, class: Option<[u8; 16]>, name: Option<&str>) {
    let ptr = m.ptr_size() as u64;
    m.write_bytes_at(SET, &[0; 120]).unwrap();
    m.write_u32_at(SET, sizeof(ptr) as u32).unwrap();
    m.write_u32_at(SET + fields(ptr)[0], ns).unwrap();
    if let Some(class) = class {
        m.write_bytes_at(CLASS, &class).unwrap();
        put_ptr(m, SET + 2 * ptr, CLASS);
    }
    if let Some(name) = name {
        let units: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        m.write_bytes_at(NAME, &units).unwrap();
        put_ptr(m, SET + ptr, NAME);
    }
}

fn begin(ctx: &ApiContext, m: &mut dyn GuestMemory, flags: u32) -> (i32, u64) {
    put_ptr(m, HANDLE, 0);
    let r = ws2(ctx, m, "WSALookupServiceBeginW", &[SET, u64::from(flags), HANDLE]);
    (r, ptr_at(m, HANDLE))
}

fn next(ctx: &ApiContext, m: &mut dyn GuestMemory, handle: u64, flags: u32, length: u32) -> (i32, i32) {
    m.write_bytes_at(BUF, &[0; BUF_SIZE]).unwrap();
    m.write_u32_at(LENGTH, length).unwrap();
    let r = ws2(ctx, m, "WSALookupServiceNextW", &[handle, u64::from(flags), LENGTH, BUF]);
    (r, if r != 0 { error(ctx, m) } else { 0 })
}

fn yn(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

/// The probe's `show_set`.
fn show_set(m: &mut dyn GuestMemory, what: &str, out: &mut Vec<String>) {
    let ptr = m.ptr_size() as u64;
    let [ns, query, csaddrs, csaddr, outflags, blob] = fields(ptr);
    let at = |m: &mut dyn GuestMemory, off: u64| ptr_at(m, BUF + off);
    let place = |p: u64| if p == 0 { "null" } else if (BUF..BUF + BUF_SIZE as u64).contains(&p) { "inside" } else { "outside" };
    let name = at(m, ptr);
    let name_text = if name == 0 { String::new() } else { wide_text(m, name) };
    let (class, version, comment, provider, context) = (at(m, 2 * ptr), at(m, 3 * ptr), at(m, 4 * ptr), at(m, if ptr == 8 { 48 } else { 24 }), at(m, if ptr == 8 { 56 } else { 28 }));
    let protocols = m.read_u32_at(BUF + if ptr == 8 { 64 } else { 32 }).unwrap();
    let (query_at, count, blob_at) = (at(m, query), m.read_u32_at(BUF + csaddrs).unwrap(), at(m, blob));
    out.push(format!(
        "lookup {what} set: size {} namespace {} name {} nonempty {} class {} version {} comment {} provider {} context {} protocols {protocols} query {} addrs {count} blob {} outflags {:x}",
        m.read_u32_at(BUF).unwrap(), m.read_u32_at(BUF + ns).unwrap(), place(name), yn(!name_text.is_empty()), place(class), place(version), place(comment),
        place(provider), place(context), place(query_at), place(blob_at), m.read_u32_at(BUF + outflags).unwrap()
    ));
    if blob_at != 0 {
        let size = m.read_u32_at(blob_at).unwrap();
        let data = ptr_at(m, blob_at + ptr);
        let mut line = format!("lookup {what} blob size {size}:");
        let mut entry = 0u64;
        loop {
            let (kind, size, next) = (m.read_u32_at(data + entry).unwrap(), m.read_u32_at(data + entry + 4).unwrap(), m.read_u32_at(data + entry + 8).unwrap());
            line += &format!(" [type {kind} size {size}]");
            if kind == 3 {
                line += &format!(" connectivity {} internet {}", m.read_u32_at(data + entry + 12).unwrap(), m.read_u32_at(data + entry + 16).unwrap());
            }
            if next == 0 {
                break;
            }
            entry += u64::from(next);
        }
        out.push(line);
    }
    let table = at(m, csaddr);
    let entry = if ptr == 8 { 40 } else { 24 };
    for i in 0..u64::from(count) {
        let c = table + i * entry;
        let (local, local_length, remote, remote_length) = (ptr_at(m, c), m.read_u32_at(c + ptr).unwrap(), ptr_at(m, c + 2 * ptr), m.read_u32_at(c + 3 * ptr).unwrap());
        let family = m.read_bytes_at(remote, 2).unwrap()[0];
        let address = m.read_bytes_at(remote + 4, 4).unwrap();
        out.push(format!(
            "lookup {what} addr {i}: local {}/{local_length} remote family {family} length {remote_length} loopback {} type {} protocol {}",
            place(local), yn(address == [127, 0, 0, 1]), m.read_u32_at(c + 4 * ptr).unwrap(), m.read_u32_at(c + 4 * ptr + 4).unwrap()
        ));
    }
    if what == "hostname" && name != 0 {
        out.push(format!("lookup hostname name = gethostname {} (case-insensitively {})", yn(name_text == HOST), yn(name_text.eq_ignore_ascii_case(HOST))));
    }
    if what == "localhost" && name != 0 {
        out.push(format!("lookup localhost name is localhost {}", yn(name_text.eq_ignore_ascii_case("localhost"))));
    }
}

/// The probe's `lookup_run`.
fn run(ctx: &ApiContext, m: &mut dyn GuestMemory, what: &str, ns: u32, class: Option<[u8; 16]>, name: Option<&str>, flags: (u32, u32), out: &mut Vec<String>) {
    let ptr = m.ptr_size() as u64;
    query(m, ns, class, name);
    let (r, handle) = begin(ctx, m, flags.0);
    let e = if r != 0 { error(ctx, m) } else { 0 };
    out.push(format!("lookup {what} begin: ret {r} err {e} handle {}", yn(handle != 0)));
    if r != 0 {
        return;
    }
    let mut count = 0;
    for round in 0..8 {
        let (r, e) = next(ctx, m, handle, flags.1, if round == 0 { 16 } else { BUF_SIZE as u32 });
        let length = m.read_u32_at(LENGTH).unwrap();
        out.push(format!("lookup {what} next {round} ({}): ret {r} err {e} length > set {}", if round == 0 { "16 bytes" } else { "8 KiB" }, yn(u64::from(length) > sizeof(ptr))));
        if round == 0 && e == 10014 {
            continue;
        }
        if r != 0 {
            let (r, e) = next(ctx, m, handle, flags.1, BUF_SIZE as u32);
            out.push(format!("lookup {what} next after the end: ret {r} err {e}"));
            break;
        }
        count += 1;
        if count == 1 {
            show_set(m, what, out);
        }
    }
    out.push(format!("lookup {what} results: {}", ["none", "one", "several"][count.min(2)]));
    for again in ["end", "end again"] {
        let r = ws2(ctx, m, "WSALookupServiceEnd", &[handle]);
        let e = if r != 0 { error(ctx, m) } else { 0 };
        out.push(format!("lookup {what} {again}: ret {r} err {e}"));
    }
}

/// The probe's `lookup` section.
fn round_a(ctx: &ApiContext, m: &mut dyn GuestMemory) -> Vec<String> {
    let mut out = Vec::new();
    let ptr = m.ptr_size() as u64;
    query(m, NS_NLA, None, None);
    let (r, _) = begin(ctx, m, LUP_RETURN_ALL);
    out.push(format!("lookup before WSAStartup: ret {r} err {}", error(ctx, m)));
    assert_eq!(ws2(ctx, m, "WSAStartup", &[0x202, WSADATA]), 0);
    out.push(format!("lookup sizeof WSAQUERYSETW {}", sizeof(ptr)));
    let (hostname, byname) = (Some(SVCID_HOSTNAME), Some(SVCID_INET_HOSTADDRBYNAME));
    run(ctx, m, "nla", NS_NLA, None, None, (LUP_RETURN_ALL, LUP_RETURN_NAME), &mut out);
    run(ctx, m, "nla all", NS_NLA, None, None, (LUP_RETURN_ALL, LUP_RETURN_ALL), &mut out);
    run(ctx, m, "nla deep", NS_NLA, None, None, (LUP_RETURN_ALL | 1, LUP_RETURN_ALL), &mut out);
    run(ctx, m, "hostname", NS_DNS, hostname, Some(""), (LUP_RETURN_NAME, LUP_RETURN_NAME), &mut out);
    run(ctx, m, "hostname null name", NS_DNS, hostname, None, (LUP_RETURN_NAME, LUP_RETURN_NAME), &mut out);
    let name_addr = LUP_RETURN_NAME | LUP_RETURN_ADDR;
    run(ctx, m, "localhost", NS_DNS, byname, Some("localhost"), (name_addr, name_addr), &mut out);
    run(ctx, m, "dns no class", NS_DNS, None, Some("localhost"), (LUP_RETURN_NAME, LUP_RETURN_NAME), &mut out);
    run(ctx, m, "all hostname", 0, hostname, Some(""), (LUP_RETURN_NAME, LUP_RETURN_NAME), &mut out);
    run(ctx, m, "namespace 999", 999, None, None, (LUP_RETURN_ALL, LUP_RETURN_ALL), &mut out);
    query(m, NS_NLA, None, None);
    m.write_u32_at(SET, 0).unwrap();
    let (r, h) = begin(ctx, m, LUP_RETURN_ALL);
    out.push(format!("lookup size 0: ret {r} err {}", if r != 0 { error(ctx, m) } else { 0 }));
    if r == 0 {
        ws2(ctx, m, "WSALookupServiceEnd", &[h]);
    }
    m.write_u32_at(SET, sizeof(ptr) as u32 + 8).unwrap();
    let (r, h) = begin(ctx, m, LUP_RETURN_ALL);
    out.push(format!("lookup size + 8: ret {r} err {}", if r != 0 { error(ctx, m) } else { 0 }));
    if r == 0 {
        ws2(ctx, m, "WSALookupServiceEnd", &[h]);
    }
    m.write_u32_at(SET, sizeof(ptr) as u32).unwrap();
    let r = ws2(ctx, m, "WSALookupServiceBeginW", &[0, u64::from(LUP_RETURN_ALL), HANDLE]);
    out.push(format!("lookup null set: ret {r} err {}", error(ctx, m)));
    let r = ws2(ctx, m, "WSALookupServiceBeginW", &[SET, u64::from(LUP_RETURN_ALL), 0]);
    out.push(format!("lookup null handle: ret {r} err {}", error(ctx, m)));
    let r = ws2(ctx, m, "WSALookupServiceEnd", &[0]);
    out.push(format!("lookup end null: ret {r} err {}", error(ctx, m)));
    out
}

/// Windows' x64 lines as a 32-bit program's (the sizes of its sets).
fn for_x86(line: &str) -> String {
    line.replace("WSAQUERYSETW 120", "WSAQUERYSETW 60").replace("set: size 136 ", "set: size 76 ").replace("set: size 2248 ", "set: size 2180 ").replace("set: size 120 ", "set: size 60 ")
}

#[test]
fn lookups_answer_as_on_windows() {
    for (ctx, mut m) in [x86(), x64()] {
        let x64 = m.1 == 8;
        let _drive = machine(if x64 { "lookup-a-w" } else { "lookup-a-n" });
        let ours = round_a(&ctx, &mut m);
        let theirs: Vec<String> = WINDOWS.lines().filter(|l| l.starts_with("lookup") && !l.contains("exception")).map(|l| if x64 { l.to_string() } else { for_x86(l) }).collect();
        for (ours, theirs) in ours.iter().zip(&theirs) {
            assert_eq!(ours, theirs, "{}-bit", if x64 { 64 } else { 32 });
        }
        assert_eq!(ours.len(), theirs.len());
    }
}

/// The probe's `b_lookup_nla`: where each part of a network's result is.
fn round_b_nla(ctx: &ApiContext, m: &mut dyn GuestMemory, flags: u32, what: &str) -> Vec<String> {
    let mut out = Vec::new();
    let ptr = m.ptr_size() as u64;
    let size = sizeof(ptr) as i64;
    query(m, NS_NLA, None, None);
    let (_, h) = begin(ctx, m, LUP_RETURN_ALL);
    let (r, e) = next(ctx, m, h, flags, 16);
    let needed = m.read_u32_at(LENGTH).unwrap();
    out.push(format!("lookup b {what}: small ret {r} err {e}"));
    let (r, e) = next(ctx, m, h, flags, needed);
    let name = ptr_at(m, BUF + ptr);
    let name_bytes = if name == 0 { 0 } else { (wide_text(m, name).encode_utf16().count() as i64 + 1) * 2 };
    let name_at = if name == 0 { -1 } else { (name - BUF) as i64 - size };
    out.push(format!(
        "lookup b {what}: with the length asked ret {r} err {e}; length after {}; dwSize {}; needed - sizeof - name bytes {}; name at sizeof + {name_at}",
        if m.read_u32_at(LENGTH).unwrap() == needed { "same" } else { "changed" },
        m.read_u32_at(BUF).unwrap(),
        i64::from(needed) - size - name_bytes
    ));
    let blob = ptr_at(m, BUF + fields(ptr)[5]);
    if blob != 0 {
        let data = ptr_at(m, blob + ptr);
        out.push(format!("lookup b {what}: blob struct at sizeof + {}, data at sizeof + {}", (blob - BUF) as i64 - size, (data - BUF) as i64 - size));
        let mut at = 0;
        loop {
            let read = |m: &mut dyn GuestMemory, off: u64| m.read_u32_at(data + at + off).unwrap();
            let (kind, size, next) = (read(m, 0), read(m, 4), read(m, 8));
            let mut line = format!("lookup b {what}: entry type {kind} size {size} next {next}");
            if kind == 1 {
                let adapter = m.read_bytes_at(data + at + 20, 64).unwrap();
                let length = adapter.iter().position(|&b| b == 0).unwrap();
                line += &format!(" if type {} speed {} adapter length {length} braced {}", read(m, 12), if read(m, 16) != 0 { "nonzero" } else { "zero" }, yn(adapter[0] == b'{'));
            }
            if kind == 3 {
                line += &format!(" connectivity {} internet {}", read(m, 12), read(m, 16));
            }
            out.push(line);
            if next == 0 {
                break;
            }
            at += u64::from(next);
        }
        let comment = ptr_at(m, BUF + 4 * ptr);
        out.push(format!("lookup b {what}: comment {}, name ends at the buffer's end {}", yn(comment != 0), yn(name != 0 && name + name_bytes as u64 == BUF + u64::from(needed))));
    }
    ws2(ctx, m, "WSALookupServiceEnd", &[h]);
    out
}

/// The probe's `b_lookup_dns`: where a host's name, query string and
/// addresses are.
fn round_b_dns(ctx: &ApiContext, m: &mut dyn GuestMemory, class: [u8; 16], name: Option<&str>, flags: u32, what: &str) -> Vec<String> {
    let mut out = Vec::new();
    let ptr = m.ptr_size() as u64;
    let size = sizeof(ptr) as i64;
    query(m, NS_DNS, Some(class), name);
    let (r, h) = begin(ctx, m, flags);
    out.push(format!("lookup b {what} begin: ret {r} err {}", if r != 0 { error(ctx, m) } else { 0 }));
    let (_, small) = next(ctx, m, h, flags, 16);
    let needed = m.read_u32_at(LENGTH).unwrap();
    let (r, e) = next(ctx, m, h, flags, BUF_SIZE as u32);
    out.push(format!("lookup b {what} next: small err {small}; ret {r} err {e}"));
    if r == 0 {
        let [_, query, csaddrs, csaddr, _, _] = fields(ptr);
        let (mine_at, query_at, table) = (ptr_at(m, BUF + ptr), ptr_at(m, BUF + query), ptr_at(m, BUF + csaddr));
        let (mine, asked) = (wide_text(m, mine_at), wide_text(m, query_at));
        out.push(format!(
            "lookup b {what}: name = host name {}, name has a dot {}, query = name {}, query = host name {}, query empty {}",
            yn(mine == HOST), yn(mine.contains('.')), yn(asked == mine), yn(asked == HOST), yn(asked.is_empty())
        ));
        let bytes = |t: &str| (t.encode_utf16().count() as i64 + 1) * 2;
        let place = |p: u64| if p == 0 { -1 } else { (p - BUF) as i64 - size };
        out.push(format!(
            "lookup b {what}: needed - sizeof - name - query bytes {}; name at sizeof + {}; query at sizeof + {}; addrs at sizeof + {}",
            i64::from(needed) - size - bytes(&mine) - bytes(&asked), place(mine_at), place(query_at), place(table)
        ));
        let entry = if ptr == 8 { 40 } else { 24 };
        for i in 0..u64::from(m.read_u32_at(BUF + csaddrs).unwrap()) {
            let c = table + i * entry;
            let (local, remote) = (ptr_at(m, c), ptr_at(m, c + 2 * ptr));
            let l = m.read_bytes_at(local, 8).unwrap();
            let r = m.read_bytes_at(remote, 8).unwrap();
            out.push(format!(
                "lookup b {what} addr {i}: local family {} port {} any {}; remote port {} loopback {}; local at +{} remote at +{}",
                l[0], u16::from_be_bytes([l[2], l[3]]), yn(l[4..8] == [0; 4]), u16::from_be_bytes([r[2], r[3]]), yn(r[4..8] == [127, 0, 0, 1]), local - c, remote - c
            ));
        }
    }
    ws2(ctx, m, "WSALookupServiceEnd", &[h]);
    out
}

#[test]
fn results_are_laid_out_as_on_windows() {
    let (ctx, mut m) = x64();
    let _drive = machine("lookup-b");
    assert_eq!(ws2(&ctx, &mut m, "WSAStartup", &[0x202, WSADATA]), 0);
    let mut ours = Vec::new();
    for (flags, what) in [(LUP_RETURN_NAME, "nla name"), (LUP_RETURN_ALL, "nla all"), (LUP_RETURN_BLOB, "nla blob"), (0, "nla nothing")] {
        ours.extend(round_b_nla(&ctx, &mut m, flags, what));
    }
    let name_addr = LUP_RETURN_NAME | LUP_RETURN_ADDR;
    ours.extend(round_b_dns(&ctx, &mut m, SVCID_HOSTNAME, Some(""), LUP_RETURN_NAME, "hostname"));
    ours.extend(round_b_dns(&ctx, &mut m, SVCID_HOSTNAME, Some("localhost"), LUP_RETURN_NAME, "hostname of localhost"));
    ours.extend(round_b_dns(&ctx, &mut m, SVCID_INET_HOSTADDRBYNAME, Some("localhost"), name_addr, "localhost"));
    ours.extend(round_b_dns(&ctx, &mut m, SVCID_INET_HOSTADDRBYNAME, None, name_addr, "by name, no name"));
    ours.extend(round_b_dns(&ctx, &mut m, SVCID_INET_HOSTADDRBYNAME, Some(HOST), name_addr, "the host name"));
    for line in &ours {
        assert!(WINDOWS_B.lines().any(|l| l == line), "not as on Windows: {line}");
    }
    assert_eq!(ours.len(), 2 + 6 * 3 + 4 + 4 + 5 + 6 + 6, "{ours:#?}");
}

/// A 32-bit program's sets: x86's sizes (`vsc2132b-x86`'s numbers, kept
/// here as the run gave them).
#[test]
fn a_32_bit_programs_results_have_its_sizes() {
    let (ctx, mut m) = x86();
    let _drive = machine("lookup-b32");
    assert_eq!(ws2(&ctx, &mut m, "WSAStartup", &[0x202, WSADATA]), 0);
    let all = round_b_nla(&ctx, &mut m, LUP_RETURN_ALL, "nla all");
    assert_eq!(all[1], "lookup b nla all: with the length asked ret 0 err 0; length after same; dwSize 2180; needed - sizeof - name bytes 2106; name at sizeof + 0");
    assert_eq!(all[2], "lookup b nla all: blob struct at sizeof + 16, data at sizeof + 24");
    let blob = round_b_nla(&ctx, &mut m, LUP_RETURN_BLOB, "nla blob");
    assert_eq!(blob[1], "lookup b nla blob: with the length asked ret 0 err 0; length after same; dwSize 2164; needed - sizeof - name bytes 2104; name at sizeof + -1");
    let name = round_b_nla(&ctx, &mut m, LUP_RETURN_NAME, "nla name");
    assert_eq!(name[1], "lookup b nla name: with the length asked ret 0 err 0; length after same; dwSize 76; needed - sizeof - name bytes 2; name at sizeof + 0");
    let name_addr = LUP_RETURN_NAME | LUP_RETURN_ADDR;
    let one = round_b_dns(&ctx, &mut m, SVCID_INET_HOSTADDRBYNAME, Some("localhost"), name_addr, "localhost");
    assert_eq!(one[3], "lookup b localhost: needed - sizeof - name - query bytes 64; name at sizeof + 64; query at sizeof + 92; addrs at sizeof + 0");
    assert_eq!(one[4], "lookup b localhost addr 0: local family 2 port 0 any yes; remote port 0 loopback yes; local at +24 remote at +40");
    let two = round_b_dns(&ctx, &mut m, SVCID_INET_HOSTADDRBYNAME, Some(HOST), name_addr, "the host name");
    assert_eq!(two[3], "lookup b the host name: needed - sizeof - name - query bytes 124; name at sizeof + 124; query at sizeof + 152; addrs at sizeof + 0");
    assert_eq!(two[4], "lookup b the host name addr 0: local family 2 port 0 any yes; remote port 0 loopback no; local at +48 remote at +64");
    assert_eq!(two[5], "lookup b the host name addr 1: local family 2 port 0 any yes; remote port 0 loopback no; local at +56 remote at +72");
}

/// A name there is none of: Begin takes it, Next says so.
#[test]
fn a_name_there_is_none_of_is_host_not_found_at_next() {
    let (ctx, mut m) = x86();
    let _drive = machine("lookup-none");
    assert_eq!(ws2(&ctx, &mut m, "WSAStartup", &[0x202, WSADATA]), 0);
    query(&mut m, NS_DNS, Some(SVCID_INET_HOSTADDRBYNAME), Some("otw2132.invalid"));
    let flags = LUP_RETURN_NAME | LUP_RETURN_ADDR;
    let (r, h) = begin(&ctx, &mut m, flags);
    let nowhere = |_: &str| Ok(Vec::new());
    let call = |m: &mut Sparse, length: u32| {
        m.write_u32_at(LENGTH, length).unwrap();
        // (With the thread's last error kept, as `winsock::dispatch` does.)
        let r = crate::win32::winsock::thread_error::own(&ctx, m, |m| lookup::dispatch_resolving(&ctx, m, "WSALookupServiceNextW", &[h as u32, flags, LENGTH as u32, BUF as u32], &nowhere)).unwrap().value as i32;
        (r, error(&ctx, m))
    };
    let line = format!("lookup b no such name begin: ret {r} err 0");
    assert!(WINDOWS_B.lines().any(|l| l == line), "{line}");
    let ((_, small), (r, e)) = (call(&mut m, 16), call(&mut m, BUF_SIZE as u32));
    let line = format!("lookup b no such name next: small err {small}; ret {r} err {e}");
    assert!(WINDOWS_B.lines().any(|l| l == line), "{line}");
    // Another name is looked up, and named as it was asked.
    let found = |_: &str| Ok(vec![Ipv4Addr::new(192, 0, 2, 7)]);
    let answers = lookup::dispatch_resolving(&ctx, &mut m, "WSALookupServiceEnd", &[h as u32], &found).unwrap().value;
    assert_eq!(answers, 0);
    query(&mut m, NS_DNS, Some(SVCID_INET_HOSTADDRBYNAME), Some("example.test"));
    let (_, h) = begin(&ctx, &mut m, flags);
    m.write_u32_at(LENGTH, BUF_SIZE as u32).unwrap();
    assert_eq!(lookup::dispatch_resolving(&ctx, &mut m, "WSALookupServiceNextW", &[h as u32, flags, LENGTH as u32, BUF as u32], &found).unwrap().value, 0);
    let name = ptr_at(&mut m, BUF + 4);
    assert_eq!(wide_text(&mut m, name), "example.test");
    let table = ptr_at(&mut m, BUF + 48);
    let remote = ptr_at(&mut m, table + 8);
    assert_eq!(m.read_bytes_at(remote + 4, 4).unwrap(), [192, 0, 2, 7]);
}

/// The networks are the up cards, each with its adapter's GUID.
#[test]
fn the_networks_are_the_up_cards() {
    let _drive = machine("lookup-cards");
    let networks = lookup::networks();
    assert_eq!(networks.len(), 2);
    let Answer::Network { name, adapter, speed_mbps } = &networks[1] else { panic!() };
    assert_eq!((name.as_str(), adapter.as_str(), *speed_mbps), ("Network 2", crate::win32::netcfg::guid(&[0x52, 0x54, 0, 0x12, 0x34, 3]).as_str(), 1000));
    crate::win32::netcfg::set_test_cards(Some(Vec::new()));
    assert!(lookup::networks().is_empty());
}

/// A 64-bit program's set, handle, length and results above 4 GiB.
#[test]
fn a_lookup_takes_its_places_above_4_gib_whole() {
    let _drive = machine("lookup-high");
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let h = 0x8_0000_0000u64;
    assert_eq!(ws2(&ctx, &mut m, "WSAStartup", &[0x202, h + 0x8000]), 0);
    let (set, handle, length, buffer) = (h, h + 0x200, h + 0x208, h + 0x1000);
    m.write_bytes_at(set, &[0; 120]).unwrap();
    m.write_u32_at(set, 120).unwrap();
    m.write_u32_at(set + 40, NS_NLA).unwrap();
    assert_eq!(ws2(&ctx, &mut m, "WSALookupServiceBeginW", &[set, u64::from(LUP_RETURN_ALL), handle]), 0);
    let lookup = m.read_u64_at(handle).unwrap();
    m.write_u32_at(length, 0x2000).unwrap();
    assert_eq!(ws2(&ctx, &mut m, "WSALookupServiceNextW", &[lookup, u64::from(LUP_RETURN_ALL), length, buffer]), 0);
    assert_eq!(m.read_u32_at(buffer), Some(2248));
    assert_eq!(m.read_u64_at(buffer + 8), Some(buffer + 120), "the name's pointer whole");
    assert_eq!(wide_text(&mut m, buffer + 120), "Network");
    assert_eq!(m.read_u64_at(buffer + 112), Some(buffer + 136), "the blob's");
    assert_eq!(ws2(&ctx, &mut m, "WSALookupServiceEnd", &[lookup]), 0);
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// WSASetServiceW (#2197) against `vsc2197.c wsasvc`'s lines (the core's
/// `nt6/testdata/vsc2197-windows.txt`, Server 2022's NS_ALL answer: Server
/// 2025 says WSAEHOSTUNREACH there).
#[test]
fn set_service_registers_nothing_as_on_windows() {
    const VSC2197: &str = include_str!("../../../../otw-win32-core/src/win32/nt6/testdata/vsc2197-windows.txt");
    for (ctx, mut m) in [x86(), x64()] {
        let bits = if m.1 == 8 { "x64" } else { "x86" };
        let theirs = |case: &str| {
            let prefix = format!("2022 {bits} wsasvc {case}: ");
            VSC2197.lines().find_map(|l| l.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}")).to_string()
        };
        let set = |ctx: &ApiContext, m: &mut Sparse, set: u64, op: u64| {
            let r = ws2(ctx, m, "WSASetServiceW", &[set, op, 0]);
            format!("ret {r} err {}", error(ctx, m))
        };
        query(&mut m, NS_DNS, Some([0x78, 0x56, 0x34, 0x12, 0x34, 0x12, 0x34, 0x12, 1, 2, 3, 4, 5, 6, 7, 8]), Some("otw-vsc2197"));
        assert_eq!(set(&ctx, &mut m, SET, 0), theirs("before-startup"));
        assert_eq!(ws2(&ctx, &mut m, "WSAStartup", &[0x202, WSADATA]), 0);
        for (op, case) in [(0, "register-dns"), (1, "deregister-dns"), (2, "delete-dns"), (7, "op7")] {
            assert_eq!(set(&ctx, &mut m, SET, op), theirs(case), "{case}");
        }
        let namespace_at = SET + if bits == "x64" { 40 } else { 20 };
        for (ns, case) in [(0, "register-all"), (NS_NLA, "register-nla"), (9999, "register-ns9999")] {
            m.write_u32_at(namespace_at, ns).unwrap();
            assert_eq!(set(&ctx, &mut m, SET, 0), theirs(case), "{case}");
        }
        m.write_u32_at(namespace_at, NS_DNS).unwrap();
        m.write_u32_at(SET, 8).unwrap();
        assert_eq!(set(&ctx, &mut m, SET, 0), theirs("size8"));
        query(&mut m, NS_DNS, None, Some("otw-vsc2197"));
        assert_eq!(set(&ctx, &mut m, SET, 0), theirs("no-class"));
        assert_eq!(set(&ctx, &mut m, 0, 0), theirs("null"));
    }
}
