//! `lsa1944.c` replayed line for line in a 32-bit and a 64-bit process
//! against what a workgroup Windows Server 2025 printed
//! (`testdata/lsa1944-windows.txt`, run 51598792086, x64 then x86, an
//! elevated administrator): LsaQueryInformationPolicy's classes on
//! handles opened for POLICY_VIEW_LOCAL_INFORMATION, POLICY_LOOKUP_NAMES
//! and MAXIMUM_ALLOWED, LsaFreeMemory of each answer, LsaClose (#1944).
//! The runner's computer name and machine SID stand for OTW's; where a
//! string or SID lies in the block is not compared (Windows' pieces are
//! allocations of their own). Not replayed: the classes OTW does not
//! answer (1 and 4 on the all-rights handle), the probe's `computer=`
//! and `user=` lines.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt::Write;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::security::sid::Sid;
use crate::win32::security::token::Token;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/lsa1944-windows.txt");
const RUNNER: &str = "runnervm8z2it";
const RUNNER_SID: &str = "S-1-5-21-1326781838-1725453237-3268527573";

const OA: u32 = 0x2000;
const HANDLE: u32 = 0x2100;
const BUFFER: u32 = 0x2200;
const UNSET: u64 = 0xcdcd_cdcd;
const CLASSES: [u32; 10] = [2, 3, 5, 12, 1, 4, 6, 10, 11, 13];

struct Round {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    out: String,
}

impl Round {
    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "ADVAPI32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |w| w as u32)
    }

    fn ptr(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }

    /// An LSA_UNICODE_STRING at `at` as the probe prints it (no offset).
    fn string(&mut self, what: &str, at: u32) -> String {
        let head = self.m.read_bytes(at, 4).unwrap();
        let (length, max) = (u16::from_le_bytes([head[0], head[1]]), u16::from_le_bytes([head[2], head[3]]));
        let buffer = self.m.read_ptr(at + self.ptr()).unwrap() as u32;
        let mut line = format!(" {what}.len={length} {what}.max={max}");
        if buffer == 0 {
            write!(line, " {what}=NULL").unwrap();
            return line;
        }
        let bytes = self.m.read_bytes(buffer, usize::from(max.max(length))).unwrap();
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        write!(line, " {what}@ {what}=\"{}\"", String::from_utf16_lossy(&units[..usize::from(length / 2)])).unwrap();
        if max > length {
            write!(line, " {what}.nul={}", u8::from(units[usize::from(length / 2)] == 0)).unwrap();
        }
        line
    }

    fn sid(&mut self, what: &str, at: u32) -> String {
        let sid = self.m.read_ptr(at).unwrap() as u32;
        if sid == 0 {
            return format!(" {what}=NULL");
        }
        let head = self.m.read_bytes(sid, 2).unwrap();
        let sid = Sid::from_bytes(&self.m.read_bytes(sid, Sid::length(usize::from(head[1]))).unwrap()).unwrap();
        format!(" {what}@ {what}={sid}")
    }

    fn query(&mut self, h: u32, label: &str, class: u32) {
        self.m.write_ptr(BUFFER, 1).unwrap();
        let status = self.call("LsaQueryInformationPolicy", &[h, class, BUFFER]);
        let mut line = format!("{label} class={class} status={status:#010x}");
        let block = self.m.read_ptr(BUFFER).unwrap() as u32;
        if status != 0 {
            let shown = match block {
                1 => "untouched",
                0 => "NULL",
                _ => "set",
            };
            writeln!(self.out, "{line} buffer={shown}").unwrap();
            return;
        }
        let entry = 2 * self.ptr();
        match class {
            2 => write!(line, " role={}", self.m.read_u32(block).unwrap()).unwrap(),
            6 => line += &self.string("name", block),
            3 | 5 => {
                line += &self.string("name", block);
                line += &self.sid("sid", block + entry);
            }
            12 => {
                line += &self.string("name", block);
                line += &self.string("dns", block + entry);
                line += &self.string("forest", block + 2 * entry);
                let guid = self.m.read_bytes(block + 3 * entry, 16).unwrap();
                assert!(guid.iter().all(|&b| b == 0));
                line += " guid=00000000-0000-0000-0000-000000000000";
                line += &self.sid("sid", block + 3 * entry + 16);
            }
            _ => {}
        }
        let freed = self.call("LsaFreeMemory", &[block]);
        writeln!(self.out, "{line} free={freed:#010x}").unwrap();
    }

    fn open(&mut self, label: &str, access: u32) -> Option<u32> {
        self.m.write_ptr(HANDLE, UNSET).unwrap();
        let status = self.call("LsaOpenPolicy", &[0, OA, access, HANDLE]);
        writeln!(self.out, "open {label} status={status:#010x}").unwrap();
        (status == 0).then(|| self.m.read_ptr(HANDLE).unwrap() as u32)
    }

    fn close(&mut self, h: u32) {
        let closed = self.call("LsaClose", &[h]);
        writeln!(self.out, "close status={closed:#010x}").unwrap();
    }
}

/// Windows' lines for one bitness, as OTW should print them.
fn windows(bits: u32, computer: &str, machine: &str) -> Vec<String> {
    let start = format!("bits={bits}");
    let skipped = |l: &str| l.starts_with("computer=") || l.starts_with("user=") || [1, 4].iter().any(|c| l.starts_with(&format!("maximum class={c} ")));
    WINDOWS
        .lines()
        .skip_while(|l| *l != start)
        .skip(1)
        .take_while(|l| !l.starts_with("bits="))
        .filter(|l| !skipped(l))
        .map(|l| {
            // Offsets dropped: `name@72` is `name@`.
            let mut out = String::new();
            let mut chars = l.chars().peekable();
            while let Some(c) = chars.next() {
                out.push(c);
                if c == '@' {
                    while chars.peek().is_some_and(char::is_ascii_digit) {
                        chars.next();
                    }
                }
            }
            out.replace(RUNNER, computer).replace(RUNNER_SID, machine).replace(&format!("name.len={} name.max={}", 2 * RUNNER.len(), 2 * RUNNER.len() + 2), &format!("name.len={} name.max={}", 2 * computer.len(), 2 * computer.len() + 2))
        })
        .collect()
}

fn round(x64: bool) {
    let _drive = crate::win32::crt::TestDir::drive(if x64 { "lsa1944w" } else { "lsa1944n" });
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    // The account domain is the one the user's SID is in.
    let machine = if x64 { "S-1-5-21-7-8-1944" } else { "S-1-5-21-7-8-1945" }.to_string();
    let me =Sid::parse(&format!("{machine}-500")).unwrap();
    ctx.shared.borrow_mut().token = Token::user("Administrator", me, true, "C:\\Users\\Administrator", true);
    let mut r = Round { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, out: String::new() };

    if let Some(h) = r.open("view-local", 1) {
        for class in CLASSES.into_iter().chain([0, 100]) {
            r.query(h, "view-local", class);
        }
        r.close(h);
    }
    if let Some(h) = r.open("lookup-names", 0x800) {
        for class in [2, 3, 5, 12] {
            r.query(h, "lookup-names", class);
        }
        r.close(h);
    }
    if let Some(h) = r.open("maximum", 0x0200_0000) {
        for class in CLASSES.into_iter().filter(|c| ![1, 4].contains(c)) {
            r.query(h, "maximum", class);
        }
        r.close(h);
    }
    let freed = r.call("LsaFreeMemory", &[0]);
    writeln!(r.out, "free-null status={freed:#010x}").unwrap();
    r.query(0, "null-handle", 5);

    let windows = windows(if x64 { 64 } else { 32 }, crate::win32::security::token::COMPUTER, &machine);
    let ours: Vec<&str> = r.out.lines().collect();
    for (i, (w, o)) in windows.iter().zip(&ours).enumerate() {
        assert_eq!(o, w, "line {} ({})", i + 1, if x64 { "x64" } else { "x86" });
    }
    assert_eq!(ours.len(), windows.len());
}

#[test]
fn lsa_query_information_policy_is_as_windows_says_32() {
    round(false);
}

#[test]
fn lsa_query_information_policy_is_as_windows_says_64() {
    round(true);
}
