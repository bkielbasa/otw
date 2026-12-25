//! `lsa2079.c` replayed line for line in a 32-bit and a 64-bit process
//! against what a workgroup Windows Server 2025 printed
//! (`testdata/lsa2079-windows.txt`, run 51713713665, x64 then x86, the
//! runner's elevated built-in administrator; its computer's and its own
//! names replaced by `COMPUTER` and `USER`, their lengths with them):
//! LsaLookupSids and LsaLookupSids2 of the SIDs the probe asked (the
//! runner token's groups, then each SID alone), LookupAccountSidW of
//! each, the failures, LsaNtStatusToWinError, DsGetDcNameW (#2079).
//! The 64-bit program's SIDs, their array and the outs are above 4 GiB.
//! Not compared: the order of the referenced domains (Windows' is its
//! own; each name's DomainIndex is compared by the domain it points at),
//! the probe's lines about the runner's token and the computer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::security::sid::Sid;
use crate::win32::security::token::{Token, COMPUTER};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("testdata/lsa2079-windows.txt");
/// The runner's computer SID (the user's starts with it).
const MACHINE: &str = "S-1-5-21-1326781838-1725453237-3268527573";
const UNSET: u64 = 1;

struct Round<M: GuestMemory> {
    ctx: ApiContext,
    m: M,
    x64: bool,
    /// Where the program's memory is: above 4 GiB for the 64-bit one.
    base: u64,
    out: String,
}

impl<M: GuestMemory> Round<M> {
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn ptr(&self) -> u64 {
        if self.x64 { 8 } else { 4 }
    }

    fn read_ptr(&mut self, at: u64) -> u64 {
        self.m.read_ptr_at(at).unwrap()
    }

    /// An LSA_UNICODE_STRING as the probe prints it.
    fn string(&mut self, what: &str, at: u64) -> String {
        let head = self.m.read_bytes_at(at, 4).unwrap();
        let (length, max) = (u16::from_le_bytes([head[0], head[1]]), u16::from_le_bytes([head[2], head[3]]));
        let buffer = self.read_ptr(at + self.ptr());
        let mut line = format!(" {what}.len={length} {what}.max={max}");
        if buffer == 0 {
            write!(line, " {what}=NULL").unwrap();
            return line;
        }
        let bytes = self.m.read_bytes_at(buffer, usize::from(max.max(length))).unwrap();
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        write!(line, " {what}=\"{}\"", String::from_utf16_lossy(&units[..usize::from(length / 2)])).unwrap();
        if max > length {
            write!(line, " {what}.nul={}", u8::from(units[usize::from(length / 2)] == 0)).unwrap();
        }
        line
    }

    fn sid_at(&mut self, at: u64) -> String {
        if at == 0 {
            return "NULL".into();
        }
        let head = self.m.read_bytes_at(at, 2).unwrap();
        Sid::from_bytes(&self.m.read_bytes_at(at, Sid::length(usize::from(head[1]))).unwrap()).unwrap().to_string()
    }

    /// `sids` written as the program's: each SID, then the array of
    /// pointers to them.
    fn sids(&mut self, sids: &[Sid]) -> u64 {
        let list = self.base + 0x200;
        for (i, sid) in sids.iter().enumerate() {
            let at = self.base + 0x1000 + 0x40 * i as u64;
            self.m.write_bytes_at(at, &sid.to_bytes()).unwrap();
            self.m.write_ptr_at(list + self.ptr() * i as u64, at).unwrap();
        }
        list
    }

    fn domains(&mut self, d: u64) {
        match d {
            UNSET => return writeln!(self.out, "  domains=untouched").unwrap(),
            0 => return writeln!(self.out, "  domains=NULL").unwrap(),
            _ => {}
        }
        let entries = self.m.read_u32_at(d).unwrap();
        let list = self.read_ptr(d + self.ptr());
        writeln!(self.out, "  domains entries={entries} list={}", if list == 0 { "NULL" } else { "set" }).unwrap();
        for i in 0..u64::from(entries) {
            let at = list + 3 * self.ptr() * i;
            let name = self.string("name", at);
            let sid = self.read_ptr(at + 2 * self.ptr());
            let sid = self.sid_at(sid);
            writeln!(self.out, "  domain {i}{name} sid={sid}").unwrap();
        }
        let freed = self.call("ADVAPI32.dll", "LsaFreeMemory", &[d]);
        writeln!(self.out, "  domains free={freed:#010x}").unwrap();
    }

    fn lookup(&mut self, function: &str, h: u64, label: &str, sids: &[Sid]) {
        let list = self.sids(sids);
        let (d, n) = (self.base + 0x110, self.base + 0x120);
        self.m.write_ptr_at(d, UNSET).unwrap();
        self.m.write_ptr_at(n, UNSET).unwrap();
        let count = sids.len() as u64;
        let args: Vec<u64> = if function == "LsaLookupSids2" { vec![h, 0, count, list, d, n] } else { vec![h, count, list, d, n] };
        let status = self.call("ADVAPI32.dll", function, &args);
        let short = if function == "LsaLookupSids2" { "lookup2" } else { "lookup" };
        writeln!(self.out, "{short} {label} count={count} status={status:#010x}").unwrap();
        let names = self.read_ptr(n);
        if names == UNSET || names == 0 {
            writeln!(self.out, "  names={}", if names == 0 { "NULL" } else { "untouched" }).unwrap();
        } else {
            let entry = 4 * self.ptr();
            for (i, sid) in sids.iter().enumerate() {
                let at = names + entry * i as u64;
                let kind = self.m.read_u32_at(at).unwrap();
                let name = self.string("name", at + self.ptr());
                let index = self.m.read_u32_at(at + 3 * self.ptr()).unwrap() as i32;
                writeln!(self.out, "  name {i} of={sid} use={kind}{name} index={index}").unwrap();
            }
            let freed = self.call("ADVAPI32.dll", "LsaFreeMemory", &[names]);
            writeln!(self.out, "  names free={freed:#010x}").unwrap();
        }
        let domains = self.read_ptr(d);
        self.domains(domains);
    }

    fn open(&mut self, label: &str, access: u64) -> u64 {
        let (oa, handle) = (self.base, self.base + 0x100);
        self.m.write_bytes_at(oa, &[0; 48]).unwrap();
        let status = self.call("ADVAPI32.dll", "LsaOpenPolicy", &[0, oa, access, handle]);
        writeln!(self.out, "open {label} status={status:#010x}").unwrap();
        self.read_ptr(handle)
    }

    fn account(&mut self, sid: &Sid) {
        let at = self.sids(std::slice::from_ref(sid));
        let sid_at = self.read_ptr(at);
        let (name, nlen, dom, dlen, kind) = (self.base + 0x2000, self.base + 0x2400, self.base + 0x2500, self.base + 0x2900, self.base + 0x2910);
        self.m.write_u32_at(nlen, 256).unwrap();
        self.m.write_u32_at(dlen, 256).unwrap();
        let ok = self.call("ADVAPI32.dll", "LookupAccountSidW", &[0, sid_at, name, nlen, dom, dlen, kind]);
        if ok == 0 {
            let error = self.ctx.shared.borrow().last_error;
            writeln!(self.out, "account of={sid} failed error={error}").unwrap();
            return;
        }
        let text = |m: &mut M, at: u64, len: u32| {
            let units: Vec<u16> = m.read_bytes_at(at, 2 * len as usize).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&units)
        };
        let (n, d) = (self.m.read_u32_at(nlen).unwrap(), self.m.read_u32_at(dlen).unwrap());
        let (name, dom) = (text(&mut self.m, name, n), text(&mut self.m, dom, d));
        let kind = self.m.read_u32_at(kind).unwrap();
        writeln!(self.out, "account of={sid} ok name=\"{name}\" nlen={n} domain=\"{dom}\" dlen={d} use={kind}").unwrap();
    }

    fn dc(&mut self, domain: Option<&str>, flags: u64) {
        let (text, info) = (self.base + 0x3000, self.base + 0x3100);
        let at = match domain {
            Some(domain) => {
                let units: Vec<u8> = domain.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                self.m.write_bytes_at(text, &units).unwrap();
                text
            }
            None => 0,
        };
        self.m.write_ptr_at(info, UNSET).unwrap();
        let ret = self.call("NETAPI32.dll", "DsGetDcNameW", &[0, at, 0, 0, flags, info]);
        let shown = match self.read_ptr(info) {
            UNSET => "untouched",
            0 => "NULL",
            _ => "set",
        };
        writeln!(self.out, "dsgetdcname domain={} flags={flags:#x} ret={ret} info={shown}", domain.unwrap_or("NULL")).unwrap();
    }
}

/// Windows' lines for one bitness, from `open view-local` to the last
/// `dsgetdcname`, `COMPUTER` made OTW's computer.
fn windows(bits: u32) -> Vec<String> {
    let start = format!("bits={bits}");
    let ours = |l: &str| {
        let fixed = format!("name.len={} name.max={} name=\"{COMPUTER}\"", 2 * COMPUTER.len(), 2 * COMPUTER.len() + 2);
        l.replace("name.len=16 name.max=18 name=\"COMPUTER\"", &fixed)
            .replace("domain=\"COMPUTER\" dlen=8", &format!("domain=\"{COMPUTER}\" dlen={}", COMPUTER.len()))
            .replace("dsgetdcname domain=COMPUTER", &format!("dsgetdcname domain={COMPUTER}"))
    };
    WINDOWS
        .lines()
        .skip_while(|l| *l != start)
        .skip_while(|l| !l.starts_with("open view-local"))
        .take_while(|l| !l.starts_with("bits=") && !l.is_empty())
        .filter(|l| !l.starts_with(" machine=") && !l.starts_with("bad sid"))
        .map(ours)
        .collect()
}

/// The SIDs of a block's names (`  name i of=SID ...`).
fn sids_of(lines: &[String], header: &str) -> Vec<Sid> {
    lines
        .iter()
        .skip_while(|l| !l.starts_with(header))
        .skip(1)
        .take_while(|l| l.starts_with("  "))
        .filter_map(|l| l.strip_prefix("  name ")?.split(" of=").nth(1)?.split(' ').next().and_then(Sid::parse))
        .collect()
}

/// `lines` with each lookup's domain list in no order: a name's
/// DomainIndex as the SID of the domain it points at, the domain lines
/// without their index, sorted.
fn normalized(lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if !lines[i].starts_with("lookup") {
            out.push(lines[i].clone());
            i += 1;
            continue;
        }
        let end = lines[i + 1..].iter().position(|l| !l.starts_with("  ")).map_or(lines.len(), |p| i + 1 + p);
        let block = &lines[i..end];
        let domain_sid = |k: &str| {
            block.iter().find_map(|l| l.strip_prefix(&format!("  domain {k} "))?.rsplit(" sid=").next().map(str::to_string)).unwrap_or_else(|| k.to_string())
        };
        out.push(block[0].clone());
        let mut domains = Vec::new();
        for line in &block[1..] {
            if let Some(rest) = line.strip_prefix("  domain ") {
                domains.push(rest.split_once(' ').map_or(rest, |(_, r)| r).to_string());
            } else if let Some((head, index)) = line.rsplit_once(" index=") {
                out.push(format!("{head} index={}", domain_sid(index)));
            } else {
                out.push(line.clone());
            }
        }
        domains.sort();
        out.extend(domains.into_iter().map(|d| format!("  domain {d}")));
        i = end;
    }
    out
}

fn round<M: GuestMemory>(x64: bool, m: M, base: u64) -> M {
    let _drive = crate::win32::crt::TestDir::drive(if x64 { "lsa2079w" } else { "lsa2079n" });
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    let me = Sid::parse(&format!("{MACHINE}-500")).unwrap();
    ctx.shared.borrow_mut().token = Token::user("USER", me, true, "C:\\Users\\USER", true);
    let windows = windows(if x64 { 64 } else { 32 });
    let mut r = Round { ctx, m, x64, base, out: String::new() };

    let view = r.open("view-local", 1);
    let h = r.open("lookup-names", 0x800);
    let runtime = sids_of(&windows, "lookup runtime ");
    r.lookup("LsaLookupSids", h, "runtime", &runtime);
    let all = sids_of(&windows, "lookup all ");
    assert_eq!(all.len(), 49);
    r.lookup("LsaLookupSids", h, "all", &all);
    r.lookup("LsaLookupSids2", h, "all", &all);
    for sid in &all {
        r.lookup("LsaLookupSids", h, "one", std::slice::from_ref(sid));
    }
    for sid in &all {
        r.account(sid);
    }
    r.lookup("LsaLookupSids", h, "unmapped", &sids_of(&windows, "lookup unmapped "));
    r.lookup("LsaLookupSids", h, "none", &[]);
    r.lookup("LsaLookupSids", view, "view-local", &all[..1]);
    r.lookup("LsaLookupSids", 0, "null-handle", &all[..1]);
    let closed = r.call("ADVAPI32.dll", "LsaClose", &[h]);
    writeln!(r.out, "close status={closed:#010x}").unwrap();
    for status in [0u64, 0x107, 0xC000_0073, 0xC000_0022, 0xC000_0008, 0xC000_000D] {
        let error = r.call("ADVAPI32.dll", "LsaNtStatusToWinError", &[status]);
        writeln!(r.out, "winerror {status:#010x}={error}").unwrap();
    }
    r.dc(None, 0);
    r.dc(Some("WORKGROUP"), 0);
    r.dc(Some(COMPUTER), 0);
    r.dc(None, 0x4000_0010);

    let ours: Vec<String> = r.out.lines().map(str::to_string).collect();
    let (ours, windows) = (normalized(&ours), normalized(&windows));
    for (i, (w, o)) in windows.iter().zip(&ours).enumerate() {
        assert_eq!(o, w, "line {} ({})", i + 1, if x64 { "x64" } else { "x86" });
    }
    assert_eq!(ours.len(), windows.len());
    r.m
}

#[test]
fn lsa_lookup_sids_is_as_windows_says_32() {
    round(false, Sparse::new(4), 0x2_0000);
}

#[test]
fn lsa_lookup_sids_is_as_windows_says_64_with_everything_above_4_gib() {
    let m = round(true, High::new(), 0x8_0000_0000);
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn the_runtimes_groups_are_named_and_counted_as_on_windows() {
    // The token's enabled groups, Everyone left out (grp.cc,
    // internal_getgroups), as OTW's token has them: each maps.
    let _drive = crate::win32::crt::TestDir::drive("lsa2079g");
    let me = Sid::parse(&format!("{MACHINE}-1001")).unwrap();
    let token = Token::user("USER", me, false, "C:\\Users\\USER", false);
    let groups: Vec<Sid> = token.groups().into_iter().filter(|(s, a)| a & 0x44 != 0 && s.to_string() != "S-1-1-0").map(|(s, _)| s).collect();
    assert!(groups.len() >= 4, "{groups:?}");
    let (domains, names, status) = super::translate(&token, &groups);
    assert_eq!(status, 0, "{names:?}");
    for (account, index) in &names {
        assert!(account.mapped() && *index >= 0 && (*index as usize) < domains.len(), "{account:?}");
    }
}
