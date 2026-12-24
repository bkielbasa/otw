//! `netapi1988.c` replayed line for line in a 32-bit and a 64-bit
//! process against what a workgroup Windows Server 2025 printed
//! (`testdata/netapi1988-windows.txt`, run 51639852008, x86 then x64; the
//! user an administrator whose relative id is 500, renamed). The probe
//! printed no names but the built-in ones: the user is `<user>`, its
//! comment and full name only by their length. Compared without: where
//! a string or SID lies in the block (Windows' order is its own; that it
//! lies in the block is checked), the block's size, the comments'
//! lengths (OTW's words are its own), the password's age and the logon
//! counts and times (OTW keeps none: 0), the size of DOMAIN_CONTROLLER_INFO
//! and a NULL out pointer (Windows raises an access violation).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::security::token::{Token, COMPUTER};

const WINDOWS: &str = include_str!("testdata/netapi1988-windows.txt");
/// The user, as long as the runner's.
const USER: &str = "Testaccount";
const OUT: u32 = 0x2100;
const READ: u32 = 0x2110;
const TOTAL: u32 = 0x2118;
const TEXTS: u32 = 0x4000;

#[derive(Clone, Copy, PartialEq)]
enum K {
    S,
    Sx,
    D,
    Dx,
    P,
    H,
}

/// USER_INFO_2's fields, which 3 and 4 begin with (`p`: their prefix).
fn two(p: &str) -> Vec<(String, K)> {
    use K::*;
    [
        ("name", S), ("password", S), ("password_age", Dx), ("priv", D), ("home_dir", S), ("comment", Sx), ("flags", D),
        ("script_path", S), ("auth_flags", D), ("full_name", Sx), ("usr_comment", S), ("parms", S), ("workstations", S),
        ("last_logon", Dx), ("last_logoff", Dx), ("acct_expires", D), ("max_storage", D), ("units_per_week", D),
        ("logon_hours", H), ("bad_pw_count", Dx), ("num_logons", Dx), ("logon_server", S), ("country_code", D), ("code_page", D),
    ]
    .into_iter()
    .map(|(n, k)| (format!("{p}_{n}"), k))
    .collect()
}

fn fields(p: &str, list: &[(&str, K)]) -> Vec<(String, K)> {
    list.iter().map(|(n, k)| (format!("{p}_{n}"), *k)).collect()
}

/// The probe's tables of each structure's fields.
fn table(what: &str) -> Vec<(String, K)> {
    use K::*;
    match what {
        "u0" => fields("usri0", &[("name", S)]),
        "u1" => two("usri1").into_iter().take(8).collect(),
        "u2" => two("usri2"),
        "u3" => [two("usri3"), fields("usri3", &[("user_id", Dx), ("primary_group_id", D), ("profile", S), ("home_dir_drive", S), ("password_expired", D)])].concat(),
        "u4" => [two("usri4"), fields("usri4", &[("user_sid", P), ("primary_group_id", D), ("profile", S), ("home_dir_drive", S), ("password_expired", D)])].concat(),
        "u10" => fields("usri10", &[("name", S), ("comment", Sx), ("usr_comment", S), ("full_name", Sx)]),
        "u20" => fields("usri20", &[("name", S), ("full_name", Sx), ("comment", Sx), ("flags", D), ("user_id", Dx)]),
        "u23" => fields("usri23", &[("name", S), ("full_name", Sx), ("comment", Sx), ("flags", D), ("user_sid", P)]),
        "u24" => fields("usri24", &[("internet_identity", D), ("flags", D), ("internet_provider_name", S), ("internet_principal_name", S), ("user_sid", P)]),
        "g0" => fields("lgrpi0", &[("name", S)]),
        "g1" => fields("lgrpi1", &[("name", S), ("comment", Sx)]),
        "g1002" => fields("lgrpi1002", &[("comment", Sx)]),
        "lg0" => fields("lgrui0", &[("name", S)]),
        "gu0" => fields("grui0", &[("name", S)]),
        "gu1" => fields("grui1", &[("name", S), ("attributes", D)]),
        _ => unreachable!("{what}"),
    }
}

/// A table's offsets and size, as the compiler lays the structure out.
fn struct_layout(table: &[(String, K)], ptr: u32) -> (Vec<usize>, usize) {
    let stand_ins: Vec<Field> = table.iter().map(|(_, k)| if matches!(k, K::D | K::Dx) { Field::Dword(0) } else { Field::Null }).collect();
    offsets(&stand_ins, ptr)
}

struct Round {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    out: String,
    next_text: u32,
    me: Sid,
}

impl Round {
    fn ptr(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }

    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "NETAPI32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |w| w as u32)
    }

    /// `text` in the probe's memory (None: NULL).
    fn text(&mut self, text: Option<&str>) -> u32 {
        let Some(text) = text else { return 0 };
        let at = self.next_text;
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(at, &bytes).unwrap();
        self.next_text += (bytes.len() as u32).next_multiple_of(16);
        at
    }

    fn read_text(&mut self, at: u32) -> String {
        let mut units = Vec::new();
        loop {
            let b = self.m.read_bytes(at + 2 * units.len() as u32, 2).unwrap();
            let unit = u16::from_le_bytes([b[0], b[1]]);
            if unit == 0 {
                break;
            }
            units.push(unit);
        }
        String::from_utf16_lossy(&units)
    }

    /// The probe's `censored`.
    fn censored(text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            let starts = |name: &str| rest.len() >= name.len() && rest.is_char_boundary(name.len()) && rest[..name.len()].eq_ignore_ascii_case(name);
            if starts(USER) {
                out += "<user>";
                rest = &rest[USER.len()..];
            } else if starts(COMPUTER) {
                out += "<computer>";
                rest = &rest[COMPUTER.len()..];
            } else {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
        out
    }

    /// The probe's `layout`.
    fn layout(&mut self, table: &[(String, K)], block: u32, s: u32, size: u32) {
        let (offsets, _) = struct_layout(table, self.ptr());
        for ((name, kind), at) in table.iter().zip(offsets) {
            let at = at as u32;
            let p = self.m.read_ptr(s + at).unwrap() as u32;
            let mut line = format!("  {name}@{at}");
            let place = |line: &mut String, p: u32| {
                write!(line, " ->{}", i64::from(p) - i64::from(block)).unwrap();
                if p < block || p >= block + size {
                    *line += " (outside)";
                }
            };
            match kind {
                K::S | K::Sx => {
                    if p == 0 {
                        line += " NULL";
                    } else {
                        place(&mut line, p);
                        let text = self.read_text(p);
                        write!(line, " len={}", text.encode_utf16().count()).unwrap();
                        if *kind == K::S {
                            write!(line, " \"{}\"", Self::censored(&text)).unwrap();
                        }
                        if text.eq_ignore_ascii_case(USER) {
                            line += " (=user)";
                        }
                    }
                }
                K::D => write!(line, " dword={:#x}", self.m.read_u32(s + at).unwrap()).unwrap(),
                K::Dx => line += if self.m.read_u32(s + at).unwrap() != 0 { " dword=nonzero" } else { " dword=0" },
                K::P => {
                    if p == 0 {
                        line += " NULL";
                    } else {
                        let head = self.m.read_bytes(p, 2).unwrap();
                        let sid = Sid::from_bytes(&self.m.read_bytes(p, Sid::length(usize::from(head[1]))).unwrap()).unwrap();
                        write!(line, " ->{} subs={}", p - block, sid.sub.len()).unwrap();
                        if sid.sub.len() == 5 {
                            let rid = sid.sub[4];
                            let in_domain = sid.authority == self.me.authority && sid.sub[..4] == self.me.sub[..4];
                            write!(line, " in-domain={} rid{}", u8::from(in_domain), if rid < 1000 { "" } else { ">=1000" }).unwrap();
                            if rid < 1000 {
                                write!(line, "={rid}").unwrap();
                            }
                        }
                        write!(line, " length={}", sid.to_bytes().len()).unwrap();
                    }
                }
                K::H => {
                    place(&mut line, p);
                    let hours = self.m.read_bytes(p, 21).unwrap();
                    write!(line, " all-ff={}", u8::from(hours.iter().all(|&b| b == 0xFF))).unwrap();
                }
            }
            writeln!(self.out, "{line}").unwrap();
        }
    }

    /// The probe's `dump` (`count`: None for one structure).
    fn dump(&mut self, label: &str, st: u32, what: Option<&str>, stride: u32, count: Option<u32>) {
        let buf = self.m.read_ptr(OUT).unwrap() as u32;
        let mut size = 0;
        if buf > 1 {
            self.m.write_u32(0x2200, 0).unwrap();
            self.call("NetApiBufferSize", &[buf, 0x2200]);
            size = self.m.read_u32(0x2200).unwrap();
        }
        let shown = match buf {
            0 => "NULL",
            1 => "untouched",
            _ => "set",
        };
        let mut line = format!("{label} status={st} buf={shown} size={size}");
        if let Some(count) = count {
            write!(line, " count={count}").unwrap();
        }
        writeln!(self.out, "{line}").unwrap();
        if st == 0 && buf > 1 {
            if let Some(what) = what {
                let table = table(what);
                for i in 0..count.unwrap_or(1) {
                    writeln!(self.out, " [{i}]").unwrap();
                    self.layout(&table, buf, buf + i * stride, size);
                }
            }
        }
        if buf > 1 {
            let freed = self.call("NetApiBufferFree", &[buf]);
            writeln!(self.out, " free={freed}").unwrap();
        }
    }

    fn user_info(&mut self, label: &str, server: Option<&str>, name: Option<&str>, level: u32) {
        let (server, name) = (self.text(server), self.text(name));
        self.m.write_ptr(OUT, 1).unwrap();
        let st = self.call("NetUserGetInfo", &[server, name, level, OUT]);
        let table = match level {
            0 | 1 | 2 | 3 | 4 | 10 | 20 | 23 | 24 => Some(format!("u{level}")),
            _ => None,
        };
        self.dump(&format!("NetUserGetInfo {label} level={level}"), st, table.as_deref(), 0, None);
    }

    fn group_info(&mut self, label: &str, server: Option<&str>, name: &str, level: u32) {
        let (server, name) = (self.text(server), self.text(Some(name)));
        self.m.write_ptr(OUT, 1).unwrap();
        let st = self.call("NetLocalGroupGetInfo", &[server, name, level, OUT]);
        let table = match level {
            0 => Some("g0"),
            1 => Some("g1"),
            1002 => Some("g1002"),
            _ => None,
        };
        self.dump(&format!("NetLocalGroupGetInfo {label} level={level}"), st, table, 0, None);
    }

    /// NetUserGetLocalGroups (`flags` Some) or NetUserGetGroups: its
    /// status, `read=` and `total=`.
    fn groups(&mut self, user: &str, level: u32, flags: Option<u32>, preferred: u32) -> (u32, u32, u32) {
        let user = self.text(Some(user));
        self.m.write_ptr(OUT, 1).unwrap();
        self.m.write_u32(READ, 0xDEAD).unwrap();
        self.m.write_u32(TOTAL, 0xDEAD).unwrap();
        let st = match flags {
            Some(flags) => self.call("NetUserGetLocalGroups", &[0, user, level, flags, OUT, preferred, READ, TOTAL]),
            None => self.call("NetUserGetGroups", &[0, user, level, OUT, preferred, READ, TOTAL]),
        };
        (st, self.m.read_u32(READ).unwrap(), self.m.read_u32(TOTAL).unwrap())
    }

    fn out_line(&mut self, label: &str, st: u32, out: u32) {
        let out = self.m.read_ptr(out).unwrap();
        let shown = match out {
            0 => "NULL",
            1 => "untouched",
            _ => "set",
        };
        writeln!(self.out, "{label} status={st} out={shown}").unwrap();
    }
}

/// The probe's `main` (up to NtSetValueKey, `ntkey`'s).
fn probe(x64: bool) -> String {
    let _drive = crate::win32::crt::TestDir::drive(if x64 { "netapi1988w" } else { "netapi1988n" });
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    let me = Sid::parse(&format!("S-1-5-21-7-8-{}-500", if x64 { 1988 } else { 1989 })).unwrap();
    ctx.shared.borrow_mut().token = Token::user(USER, me.clone(), true, "C:\\Users\\Testaccount", true);
    let mut r = Round { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, out: String::new(), next_text: TEXTS, me };
    let ptr = r.ptr();

    writeln!(r.out, "user rid<1000").unwrap();
    let size = |what: &str| struct_layout(&table(what), ptr).1;
    writeln!(
        r.out,
        "sizes x{}: ui0={} ui1={} ui2={} ui3={} ui4={} ui10={} ui20={} ui23={} ui24={} lg0={} lg1={} lgu0={} gu0={} gu1={}",
        ptr * 8, size("u0"), size("u1"), size("u2"), size("u3"), size("u4"), size("u10"), size("u20"), size("u23"),
        size("u24"), size("g0"), size("g1"), size("lg0"), size("gu0"), size("gu1"),
    )
    .unwrap();

    for level in [0, 1, 2, 3, 4, 10, 11, 20, 23, 24, 5, 99] {
        r.user_info("self", None, Some(USER), level);
    }
    r.user_info("self-upper", None, Some(&USER.to_uppercase()), 3);
    r.user_info("Administrator", None, Some("Administrator"), 3);
    r.user_info("Guest", None, Some("Guest"), 3);
    r.user_info("Guest", None, Some("Guest"), 24);
    r.user_info("unknown", None, Some("NoSuchUserOtw1988"), 3);
    r.user_info("unknown-bad-level", None, Some("NoSuchUserOtw1988"), 99);
    r.user_info("empty-name", None, Some(""), 3);
    r.user_info("null-name", None, None, 3);
    r.user_info("domain-prefixed", None, Some(".\\x"), 3);
    r.user_info("empty-server", Some(""), Some(USER), 3);
    r.user_info("server-\\\\computer", Some(&format!("\\\\{COMPUTER}")), Some(USER), 3);
    r.user_info("server-computer", Some(COMPUTER), Some(USER), 3);
    r.user_info("server-\\\\localhost", Some("\\\\localhost"), Some(USER), 3);
    r.user_info("server-\\\\127.0.0.1", Some("\\\\127.0.0.1"), Some(USER), 3);
    r.user_info("server-\\\\nosuchhost", Some("\\\\nosuchhost-otw1988"), Some(USER), 3);

    r.group_info("Administrators", None, "Administrators", 0);
    r.group_info("Administrators", None, "Administrators", 1);
    r.group_info("administrators", None, "administrators", 1);
    r.group_info("Administrators", None, "Administrators", 1002);
    r.group_info("Administrators", None, "Administrators", 2);
    r.group_info("Users", None, "Users", 1);
    r.group_info("BUILTIN\\Users", None, "BUILTIN\\Users", 1);
    r.group_info("unknown", None, "NoSuchGroupOtw1988", 1);
    r.group_info("user-as-group", None, USER, 1);
    r.group_info("Everyone", None, "Everyone", 1);
    r.group_info("server-\\\\nosuchhost", Some("\\\\nosuchhost-otw1988"), "Users", 1);

    let counted = |st: u32, read: u32| (st == 0).then_some(read);
    for (label, flags) in [("indirect", 1), ("direct", 0)] {
        let (st, read, total) = r.groups(USER, 0, Some(flags), u32::MAX);
        writeln!(r.out, "NetUserGetLocalGroups {label} read={read} total={total}").unwrap();
        r.dump(&format!("NetUserGetLocalGroups {label}"), st, Some("lg0"), ptr, counted(st, read));
    }
    let (st, ..) = r.groups(USER, 1, Some(0), u32::MAX);
    r.dump("NetUserGetLocalGroups level1", st, None, 0, None);
    let (st, read, total) = r.groups("NoSuchUserOtw1988", 0, Some(0), u32::MAX);
    writeln!(r.out, "NetUserGetLocalGroups unknown read={read} total={total}").unwrap();
    r.dump("NetUserGetLocalGroups unknown", st, None, 0, None);
    let (st, read, total) = r.groups(USER, 0, Some(1), 8);
    writeln!(r.out, "NetUserGetLocalGroups small read={read} total={total}").unwrap();
    r.dump("NetUserGetLocalGroups small", st, Some("lg0"), ptr, (st == 0 || st == 234).then_some(read));
    for (level, table, stride) in [(0, "gu0", ptr), (1, "gu1", 2 * ptr)] {
        let (st, read, total) = r.groups(USER, level, None, u32::MAX);
        writeln!(r.out, "NetUserGetGroups {level} read={read} total={total}").unwrap();
        r.dump(&format!("NetUserGetGroups {level}"), st, Some(table), stride, counted(st, read));
    }

    let workgroup = r.text(Some("WORKGROUP"));
    for (label, domain, flags) in [("DsGetDcNameW", 0, 0), ("DsGetDcNameW WORKGROUP", workgroup, 0x8000_0000)] {
        r.m.write_ptr(OUT, 1).unwrap();
        let st = r.call("DsGetDcNameW", &[0, domain, 0, 0, flags, OUT]);
        r.out_line(label, st, OUT);
    }
    for name in ["NetGetDCName", "NetGetAnyDCName"] {
        r.m.write_ptr(OUT, 1).unwrap();
        let st = r.call(name, &[0, 0, OUT]);
        r.out_line(name, st, OUT);
    }
    r.m.write_ptr(OUT, 1).unwrap();
    r.m.write_u32(READ, 0xDEAD).unwrap();
    let st = r.call("DsEnumerateDomainTrustsW", &[0, 0x23, OUT, READ]);
    let shown = if r.m.read_ptr(OUT).unwrap() == 0 { "NULL" } else { "set" };
    writeln!(r.out, "DsEnumerateDomainTrustsW status={st} out={shown} count={:#x}", r.m.read_u32(READ).unwrap()).unwrap();

    r.m.write_ptr(OUT, 1).unwrap();
    let st = r.call("NetApiBufferAllocate", &[10, OUT]);
    let p = r.m.read_ptr(OUT).unwrap() as u32;
    r.m.write_u32(READ, 0xDEAD).unwrap();
    let size_st = r.call("NetApiBufferSize", &[p, READ]);
    writeln!(r.out, "NetApiBufferAllocate 10 status={st} out=set size-status={size_st} size={} aligned8={}", r.m.read_u32(READ).unwrap(), u8::from(p % 8 == 0)).unwrap();
    let st = r.call("NetApiBufferReallocate", &[p, 100, OUT]);
    writeln!(r.out, "NetApiBufferReallocate 100 status={st}").unwrap();
    let p = r.m.read_ptr(OUT).unwrap() as u32;
    r.call("NetApiBufferSize", &[p, READ]);
    writeln!(r.out, "NetApiBufferSize after realloc size={}", r.m.read_u32(READ).unwrap()).unwrap();
    let freed = r.call("NetApiBufferFree", &[p]);
    writeln!(r.out, "NetApiBufferFree status={freed}").unwrap();
    r.m.write_ptr(OUT, 1).unwrap();
    let st = r.call("NetApiBufferAllocate", &[0, OUT]);
    let p = r.m.read_ptr(OUT).unwrap() as u32;
    let size_st = r.call("NetApiBufferSize", &[p, READ]);
    let size = r.m.read_u32(READ).unwrap();
    let freed = r.call("NetApiBufferFree", &[p]);
    writeln!(r.out, "NetApiBufferAllocate 0 status={st} out=set size-status={size_st} size={size} free={freed}").unwrap();
    let freed = r.call("NetApiBufferFree", &[0]);
    writeln!(r.out, "NetApiBufferFree NULL status={freed}").unwrap();
    r.m.write_u32(READ, 0xDEAD).unwrap();
    let st = r.call("NetApiBufferSize", &[0, READ]);
    writeln!(r.out, "NetApiBufferSize NULL status={st} size={:#x}", r.m.read_u32(READ).unwrap()).unwrap();
    r.out
}

/// A line as compared: without what differs by right (the module's doc).
fn compared(line: &str) -> String {
    let mut out = String::new();
    let mut words = line.split(' ').peekable();
    let secret = ["password_age@", "last_logon@", "num_logons@"];
    let keeps_len = line.contains("usr_comment@") || !(line.contains("comment@") || line.contains("full_name@"));
    while let Some(word) = words.next() {
        let word = if let Some(rest) = word.strip_prefix("->") {
            assert!(rest.chars().all(|c| c.is_ascii_digit() || c == '-'), "{line}");
            "->"
        } else if word.starts_with("size=") && out.contains(" buf=") {
            "size="
        } else if word.starts_with("len=") && !keeps_len {
            "len="
        } else if word.starts_with("dword=") && secret.iter().any(|s| line.contains(s)) {
            "dword="
        } else if word.starts_with("dci=") {
            continue;
        } else {
            word
        };
        if !out.is_empty() {
            out.push(' ');
        }
        out += word;
    }
    out
}

fn compare(x64: bool) {
    let bits = if x64 { "bits=64" } else { "bits=32" };
    let windows: Vec<String> = WINDOWS
        .lines()
        .skip_while(|l| *l != bits)
        .skip(1)
        .take_while(|l| !l.starts_with("bits="))
        .filter(|l| !l.starts_with("NetUserGetInfo null-out"))
        .map(compared)
        .collect();
    let ours = probe(x64);
    assert!(!ours.contains("(outside)"), "{ours}");
    let ours: Vec<String> = ours.lines().map(compared).collect();
    for (i, (o, w)) in ours.iter().zip(&windows).enumerate() {
        assert_eq!(o, w, "line {} ({bits})", i + 1);
    }
    assert_eq!(ours.len(), windows.len(), "{bits}");
}

#[test]
fn netapi_answers_as_a_workgroup_windows_does_32() {
    compare(false);
}

#[test]
fn netapi_answers_as_a_workgroup_windows_does_64() {
    compare(true);
}

/// The accounts store's accounts are users too, each in the group of
/// their kind; the token's user first, Guest last.
#[test]
fn the_stores_accounts_are_users() {
    let _drive = crate::win32::crt::TestDir::drive("netapi1988s");
    let mut accounts = super::super::store::load();
    accounts.create("Ann", "pw", super::super::accounts::AccountType::Administrator, &[1; 16]).unwrap();
    accounts.create("Bob", "pw", super::super::accounts::AccountType::Standard, &[2; 16]).unwrap();
    super::super::store::save(&accounts).unwrap();
    let ann = accounts.find("Ann").unwrap().clone();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = super::super::store::token_for(&accounts, &ann, false);
    let all = users(&ctx);
    let names: Vec<&str> = all.iter().map(|u| u.name.as_str()).collect();
    assert_eq!(names, ["Ann", "Bob", "Guest"]);
    assert_eq!(all[1].privilege, PRIV_USER);
    assert_eq!(all[1].sid.sub[..4], all[0].sid.sub[..4], "one domain");
    let groups = |u: &User| GROUPS.iter().filter(|g| (g.member)(u)).map(|g| g.name).collect::<Vec<_>>();
    assert_eq!(groups(&all[0]), ["Administrators"]);
    assert_eq!(groups(&all[1]), ["Users"]);
    assert_eq!(groups(&all[2]), ["Guests"]);
}
