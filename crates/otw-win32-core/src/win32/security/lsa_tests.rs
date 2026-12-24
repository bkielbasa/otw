//! `api1852.c`'s LSA lines (#1852) replayed line for line in a 32-bit and
//! a 64-bit process against what Windows printed
//! (`testdata/api1852-windows.txt`, Server 2025; 2022 and x86 the same):
//! LsaNtStatusToWinError's table, LsaOpenPolicy of an elevated
//! administrator and of a token without Administrators, and the rights
//! LsaAddAccountRights, LsaRemoveAccountRights and
//! LsaEnumerateAccountRights keep.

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

const WINDOWS: &str = include_str!("../testdata/api1852-windows.txt");

const OA: u32 = 0x2000;
const HANDLE: u32 = 0x2100;
const LIST: u32 = 0x2200;
const COUNT: u32 = 0x2210;
const SID: u32 = 0x2300;
const EVERYONE: u32 = 0x2340;
const STRINGS: u32 = 0x2400;
const TEXT: u32 = 0x2500;
const UNSET: u64 = 0xcdcd_cdcd;

/// The 32-bit and 64-bit rounds change the same Everyone account.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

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

    /// LSA_UNICODE_STRINGs of `rights` at STRINGS.
    fn strings(&mut self, rights: &[&str]) -> u32 {
        let mut text = TEXT;
        for (i, right) in rights.iter().enumerate() {
            let bytes: Vec<u8> = right.encode_utf16().flat_map(u16::to_le_bytes).collect();
            self.m.write_bytes(text, &bytes).unwrap();
            let at = STRINGS + i as u32 * 2 * self.ptr();
            let length = bytes.len() as u16;
            self.m.write_bytes(at, &[length.to_le_bytes(), (length + 2).to_le_bytes(), [0; 2], [0; 2]].concat()).unwrap();
            self.m.write_ptr(at + self.ptr(), u64::from(text)).unwrap();
            text += bytes.len() as u32 + 2;
        }
        STRINGS
    }

    fn opens(&mut self, who: &str) {
        for (name, access) in [("create-lookup", 0x810), ("lookup", 0x800), ("view-local", 1), ("zero", 0), ("all", 0x000F_0FFF), ("maximum", 0x0200_0000)] {
            self.m.write_ptr(HANDLE, UNSET).unwrap();
            let status = self.call("LsaOpenPolicy", &[0, OA, access, HANDLE]);
            let h = self.m.read_ptr(HANDLE).unwrap();
            let shown = if h == UNSET { "untouched" } else if h != 0 { "set" } else { "null" };
            writeln!(self.out, "{who}-open-{name} status={status:#010x} handle={shown}").unwrap();
            if status == 0 {
                let closed = self.call("LsaClose", &[h as u32]);
                writeln!(self.out, "{who}-close-{name} status={closed:#010x}").unwrap();
            }
        }
    }

    fn rights(&mut self, label: &str, h: u32, sid: u32) {
        self.m.write_ptr(LIST, 0).unwrap();
        self.m.write_u32(COUNT, UNSET as u32).unwrap();
        let status = self.call("LsaEnumerateAccountRights", &[h, sid, LIST, COUNT]);
        let count = self.m.read_u32(COUNT).unwrap();
        write!(self.out, "{label} status={status:#010x} count={count}").unwrap();
        let list = self.m.read_ptr(LIST).unwrap() as u32;
        if status == 0 {
            for i in 0..count {
                let at = list + i * 2 * self.ptr();
                let length = u16::from_le_bytes(self.m.read_bytes(at, 2).unwrap().try_into().unwrap()) as usize;
                let buffer = self.m.read_ptr(at + self.ptr()).unwrap() as u32;
                let units: Vec<u16> = self.m.read_bytes(buffer, length).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                write!(self.out, " [{}]", String::from_utf16_lossy(&units)).unwrap();
            }
            let freed = self.call("LsaFreeMemory", &[list]);
            write!(self.out, " free={freed:#010x}").unwrap();
        } else {
            write!(self.out, " list={}", if list != 0 { "set" } else { "null" }).unwrap();
        }
        self.out.push('\n');
    }

    fn add(&mut self, label: &str, h: u32, sid: u32, rights: &[&str], count: u32) {
        let at = self.strings(rights);
        let status = self.call("LsaAddAccountRights", &[h, sid, at, count]);
        writeln!(self.out, "{label} status={status:#010x}").unwrap();
    }

    fn remove(&mut self, label: &str, h: u32, sid: u32, all: bool, rights: &[&str]) {
        let at = if all { 0 } else { self.strings(rights) };
        let status = self.call("LsaRemoveAccountRights", &[h, sid, u32::from(all), at, rights.len() as u32]);
        writeln!(self.out, "{label} status={status:#010x}").unwrap();
    }
}

fn put_sid(m: &mut Sparse, at: u32, sid: &Sid) {
    m.write_bytes(at, &sid.to_bytes()).unwrap();
}

fn round(x64: bool) {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let _drive = crate::win32::crt::TestDir::drive(if x64 { "lsa1852w" } else { "lsa1852n" });
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    let me = Sid::parse(if x64 { "S-1-5-21-7-8-9-1852" } else { "S-1-5-21-7-8-9-1853" }).unwrap();
    ctx.shared.borrow_mut().token = Token::user("Alice", me.clone(), true, "C:\\Users\\Alice", true);
    let mut r = Round { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, out: String::new() };
    put_sid(&mut r.m, SID, &me);
    put_sid(&mut r.m, EVERYONE, &Sid::parse("S-1-1-0").unwrap());

    for status in [
        0u32, 0xC0000022, 0xC0000034, 0xC0000060, 0xC0000008, 0xC000000D, 0xC0000017, 0x80000005, 0x00000103, 0xC00000BB, 0xC0000001, 0xC0000005,
        0xC0000041, 0xC000005F, 0xC0000073, 0xC00000E3, 0x12345678, 0xC0000135, 0xC0000043, 0x80000006, 0x00000102, 0xC0000002, 0xC000000F,
        0xC000003A, 0xC0000033,
    ] {
        let error = r.call("LsaNtStatusToWinError", &[status]);
        writeln!(r.out, "lsa-winerror {status:#010x}={error}").unwrap();
    }
    r.opens("admin");
    let status = r.call("LsaOpenPolicy", &[0, OA, 0x810, HANDLE]);
    writeln!(r.out, "lsa-open status={status:#010x}").unwrap();
    let h = r.m.read_ptr(HANDLE).unwrap() as u32;
    r.rights("lsa-enum-before", h, SID);
    r.add("lsa-add-lockmemory", h, SID, &["SeLockMemoryPrivilege"], 1);
    r.rights("lsa-enum-after", h, SID);
    r.add("lsa-add-again", h, SID, &["SeLockMemoryPrivilege"], 1);
    r.add("lsa-add-bogus", h, SID, &["SeNoSuchPrivilege"], 1);
    r.add("lsa-add-lower", h, SID, &["selockmemoryprivilege"], 1);
    r.add("lsa-add-logonright", h, SID, &["SeServiceLogonRight"], 1);
    r.add("lsa-add-zero", h, SID, &["SeLockMemoryPrivilege"], 0);
    r.add("lsa-add-two-one-bogus", h, SID, &["SeBackupPrivilege", "SeNoSuchPrivilege"], 2);
    r.rights("lsa-enum-three", h, SID);
    r.add("lsa-add-null-handle", 0, SID, &["SeLockMemoryPrivilege"], 1);
    r.add("lsa-add-everyone", h, EVERYONE, &["SeLockMemoryPrivilege"], 1);
    r.rights("lsa-enum-everyone", h, EVERYONE);
    r.remove("lsa-remove-one", h, EVERYONE, false, &["SeLockMemoryPrivilege"]);
    r.rights("lsa-enum-everyone-after", h, EVERYONE);
    r.remove("lsa-remove-notheld", h, SID, false, &["SeServiceLogonRight"]);
    r.remove("lsa-remove-mine", h, SID, false, &["SeLockMemoryPrivilege"]);
    r.remove("lsa-remove-backup", h, SID, false, &["SeBackupPrivilege"]);
    r.rights("lsa-enum-end", h, SID);
    r.remove("lsa-remove-all", h, SID, true, &[]);
    r.rights("lsa-enum-all-removed", h, SID);
    r.add("lsa-r2-add-lockmemory", h, SID, &["SeLockMemoryPrivilege"], 1);
    r.remove("lsa-r2-remove-notheld", h, SID, false, &["SeBackupPrivilege"]);
    r.rights("lsa-r2-enum-kept", h, SID);
    r.add("lsa-r2-add-logonright", h, SID, &["SeBatchLogonRight"], 1);
    r.remove("lsa-r2-remove-all", h, SID, true, &[]);
    r.rights("lsa-r2-enum-gone", h, SID);
    r.rights("lsa-r2-enum-null-handle", 0, SID);
    r.remove("lsa-r2-remove-null-handle", 0, SID, false, &["SeLockMemoryPrivilege"]);
    let closed = r.call("LsaClose", &[h]);
    writeln!(r.out, "lsa-close status={closed:#010x}").unwrap();
    let closed = r.call("LsaClose", &[0]);
    writeln!(r.out, "lsa-close-null status={closed:#010x}").unwrap();
    let freed = r.call("LsaFreeMemory", &[0]);
    writeln!(r.out, "lsa-free-null status={freed:#010x}").unwrap();
    // Administrators deny-only (an administrator not elevated): a thread
    // impersonating such a token and a process started with it alike.
    r.ctx.shared.borrow_mut().token = Token::user("Alice", me, true, "C:\\Users\\Alice", false);
    r.opens("imp");
    r.opens("child");

    let windows: Vec<&str> = WINDOWS.lines().filter(|l| ["lsa-", "admin-", "imp-", "child-"].iter().any(|p| l.starts_with(p))).collect();
    let ours: Vec<&str> = r.out.lines().collect();
    for (i, (w, o)) in windows.iter().zip(&ours).enumerate() {
        assert_eq!(o, w, "line {} ({})", i + 1, if x64 { "x64" } else { "x86" });
    }
    assert_eq!(ours.len(), windows.len());
}

#[test]
fn lsa_policy_and_account_rights_are_as_windows_says_32() {
    round(false);
}

#[test]
fn lsa_policy_and_account_rights_are_as_windows_says_64() {
    round(true);
}
