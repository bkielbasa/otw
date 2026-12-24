//! BuildSecurityDescriptorW (#1884) and SetEntriesInAclW's merge order,
//! replayed in a 32-bit and a 64-bit process against what Windows printed
//! (`api1884.c` rounds `bsd-*`, `testdata/api1884-windows.txt`, and
//! `r2-seia`, `r2-bsd`, `testdata/api1884-r2-windows.txt`; Server 2025
//! and 2022, x64 and x86 alike).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../../testdata/api1884-windows.txt");
const R2: &str = include_str!("../../testdata/api1884-r2-windows.txt");

const EVERYONE: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
const ADMINS: &[u8] = &[1, 2, 0, 0, 0, 0, 0, 5, 0x20, 0, 0, 0, 0x20, 2, 0, 0];
const SYSTEM: &[u8] = &[1, 1, 0, 0, 0, 0, 0, 5, 0x12, 0, 0, 0];
const SIDS: u32 = 0x1000;
const TEXT: u32 = 0x1400;
const OWNER: u32 = 0x1800;
const GROUP: u32 = 0x1900;
const ENTRIES: u32 = 0x2000;
const SIZE: u32 = 0x3000;
const OUT: u32 = 0x3010;
const GENERIC_ALL: u32 = 0x1000_0000;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const FILE_GENERIC_READ: u32 = 0x0012_0089;
const GRANT: u32 = 1;
const SET: u32 = 2;
const DENY: u32 = 3;
const REVOKE: u32 = 4;
const AUDIT_SUCCESS: u32 = 5;
const AUDIT_FAILURE: u32 = 6;
const TRUSTEE_IS_SID: u32 = 0;
const TRUSTEE_IS_NAME: u32 = 1;

struct Process {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

/// An EXPLICIT_ACCESS_W: rights, mode, inheritance, the trustee's form
/// and name (a SID's or a string's address).
#[derive(Clone, Copy)]
struct Entry(u32, u32, u32, u32, u32);

impl Process {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = Sparse::new(if x64 { 8 } else { 4 });
        for (i, sid) in [EVERYONE, ADMINS, SYSTEM].into_iter().enumerate() {
            m.write_bytes(SIDS + 0x40 * i as u32, sid).unwrap();
        }
        Process { ctx, m, x64 }
    }

    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "ADVAPI32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |w| w as u32)
    }

    fn ptr(&mut self, at: u32, value: u32) {
        if self.x64 {
            self.m.write_u64(at, u64::from(value)).unwrap();
        } else {
            self.m.write_u32(at, value).unwrap();
        }
    }

    /// A TRUSTEE_W at `at`: no multiple trustee, the form, type 0, the name.
    fn trustee(&mut self, at: u32, form: u32, name: u32) {
        let p = if self.x64 { 8 } else { 4 };
        self.m.write_bytes(at, &[0; 32]).unwrap();
        self.ptr(at, 0);
        self.m.write_u32(at + p, 0).unwrap();
        self.m.write_u32(at + p + 4, form).unwrap();
        self.m.write_u32(at + p + 8, 0).unwrap();
        self.ptr(at + if self.x64 { 24 } else { 16 }, name);
    }

    /// The entries at `at`: their count and address.
    fn entries(&mut self, at: u32, list: &[Entry]) -> (u32, u32) {
        let (size, trustee) = if self.x64 { (48, 16) } else { (32, 12) };
        for (i, e) in list.iter().enumerate() {
            let base = at + size * i as u32;
            self.m.write_u32(base, e.0).unwrap();
            self.m.write_u32(base + 4, e.1).unwrap();
            self.m.write_u32(base + 8, e.2).unwrap();
            self.trustee(base + trustee, e.3, e.4);
        }
        (list.len() as u32, if list.is_empty() { 0 } else { at })
    }

    /// BuildSecurityDescriptorW: its answer, the size, the descriptor.
    fn build(&mut self, owner: u32, group: u32, access: &[Entry], audit: &[Entry], old: u32) -> (u32, u32, u32) {
        let (n, list) = self.entries(ENTRIES, access);
        let (an, alist) = self.entries(ENTRIES + 0x200, audit);
        self.m.write_u32(SIZE, 0xcccc_cccc).unwrap();
        self.ptr(OUT, 0);
        let r = self.call("BuildSecurityDescriptorW", &[owner, group, n, list, an, alist, old, SIZE, OUT]);
        let size = self.m.read_u32(SIZE).unwrap();
        let sd = if self.x64 { self.m.read_u64(OUT).unwrap() as u32 } else { self.m.read_u32(OUT).unwrap() };
        (r, size, sd)
    }

    /// The line `bsd_show` prints.
    fn show(&mut self, label: &str, (r, size, sd): (u32, u32, u32)) -> String {
        let mut line = format!("bsd {label} ret={r} size={size}");
        if r == 0 && sd != 0 {
            let valid = self.call("IsValidSecurityDescriptor", &[sd]);
            let len = self.call("GetSecurityDescriptorLength", &[sd]);
            let bytes = self.m.read_bytes(sd, size as usize).unwrap();
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            line += &format!(" valid={valid} len={len} bytes={hex}");
        }
        line
    }
}

fn sid(i: u32) -> u32 {
    SIDS + 0x40 * i
}

fn windows(text: &'static str, head: &str) -> &'static str {
    text.lines().find(|l| l.starts_with(head)).unwrap_or_else(|| panic!("{head}"))
}

#[test]
fn security_descriptors_are_built_byte_for_byte_as_on_windows() {
    for x64 in [false, true] {
        let mut p = Process::new(x64);
        let (everyone, admins, system) = (sid(0), sid(1), sid(2));
        let empty = p.build(0, 0, &[], &[], 0);
        assert_eq!(p.show("empty", empty), windows(WINDOWS, "bsd empty "));
        let all = Entry(GENERIC_ALL, SET, 0, TRUSTEE_IS_SID, everyone);
        let first = p.build(0, 0, &[all], &[], 0);
        assert_eq!(p.show("everyone-all", first), windows(WINDOWS, "bsd everyone-all "));
        let old = first.2;
        p.trustee(OWNER, TRUSTEE_IS_SID, system);
        p.trustee(GROUP, TRUSTEE_IS_SID, admins);
        let two = [all, Entry(GENERIC_READ | 1, GRANT, 3, TRUSTEE_IS_SID, admins)];
        let made = p.build(OWNER, GROUP, &two, &[], 0);
        assert_eq!(p.show("owner-group-two", made), windows(WINDOWS, "bsd owner-group-two "));
        // Merged into the old one: a new grant or deny before its ACE, a
        // revoke leaving an empty DACL.
        for (label, mode, who) in [("merge-grant", GRANT, system), ("merge-deny", DENY, system), ("merge-revoke", REVOKE, everyone)] {
            let merged = p.build(0, 0, &[Entry(FILE_GENERIC_READ, mode, 0, TRUSTEE_IS_SID, who)], &[], old);
            assert_eq!(p.show(label, merged), windows(WINDOWS, &format!("bsd {label} ")), "x64={x64}");
        }
        let audit = p.build(0, 0, &[], &[Entry(GENERIC_WRITE, AUDIT_SUCCESS, 0, TRUSTEE_IS_SID, everyone)], 0);
        assert_eq!(p.show("audit", audit), windows(WINDOWS, "bsd audit "));
        // A trustee by name: Everyone's is the SID's; one no account has
        // ERROR_NONE_MAPPED, the size untouched.
        let units: Vec<u8> = "otw1884-no-such-account".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        p.m.write_bytes(TEXT, &units).unwrap();
        let bad = p.build(0, 0, &[Entry(GENERIC_WRITE, GRANT, 0, TRUSTEE_IS_NAME, TEXT)], &[], 0);
        assert_eq!(p.show("bad-name", bad), windows(WINDOWS, "bsd bad-name "));
        let units: Vec<u8> = "Everyone".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        p.m.write_bytes(TEXT, &units).unwrap();
        let named = p.build(0, 0, &[Entry(GENERIC_WRITE, GRANT, 0, TRUSTEE_IS_NAME, TEXT)], &[], 0);
        assert_eq!(p.show("name-everyone", named), windows(WINDOWS, "bsd name-everyone "));
    }
}

/// `r2-bsd audit-merge0/1`: new audit entries come before the old SACL's.
#[test]
fn audit_entries_merge_before_the_old_ones() {
    for x64 in [false, true] {
        let mut p = Process::new(x64);
        for (i, (rights, mode, who)) in [(GENERIC_WRITE, AUDIT_SUCCESS, sid(0)), (GENERIC_READ, AUDIT_FAILURE, sid(2))].into_iter().enumerate() {
            let (r, _, old) = p.build(0, 0, &[], &[Entry(rights, mode, 0, TRUSTEE_IS_SID, who)], 0);
            assert_eq!(r, 0);
            let merged = p.build(0, 0, &[], &[Entry(rights, mode, 0, TRUSTEE_IS_SID, sid(1))], old);
            let line = p.show(&format!("audit-merge{i}"), merged);
            assert_eq!(line.replacen("bsd ", "r2-bsd ", 1).replace(" valid=1 len=72", ""), windows(R2, &format!("r2-bsd audit-merge{i} ")));
        }
    }
}

/// `r2-seia`: SetEntriesInAclW puts the new ACEs before the old ones, in
/// the entries' order, and adds rights to a trustee's ACE it has.
#[test]
fn set_entries_in_acl_puts_new_aces_first_and_merges_a_trustees_rights() {
    for x64 in [false, true] {
        let mut p = Process::new(x64);
        let acl_at = |p: &mut Process| if p.x64 { p.m.read_u64(OUT).unwrap() as u32 } else { p.m.read_u32(OUT).unwrap() };
        let hex = |p: &mut Process, at: u32| {
            let size = u16::from_le_bytes(p.m.read_bytes(at + 2, 2).unwrap().try_into().unwrap());
            p.m.read_bytes(at, size as usize).unwrap().iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        let (n, list) = p.entries(ENTRIES, &[Entry(GENERIC_ALL, SET, 0, TRUSTEE_IS_SID, sid(0))]);
        assert_eq!(p.call("SetEntriesInAclW", &[n, list, 0, OUT]), 0);
        let first = acl_at(&mut p);
        let (n, list) = p.entries(ENTRIES, &[Entry(FILE_GENERIC_READ, GRANT, 0, TRUSTEE_IS_SID, sid(2)), Entry(1, GRANT, 0, TRUSTEE_IS_SID, sid(1))]);
        assert_eq!(p.call("SetEntriesInAclW", &[n, list, first, OUT]), 0);
        let merged = acl_at(&mut p);
        assert_eq!(format!("r2-seia merge ret=0 bytes={}", hex(&mut p, merged)), windows(R2, "r2-seia merge "));
        let (n, list) = p.entries(ENTRIES, &[Entry(2, GRANT, 0, TRUSTEE_IS_SID, sid(0))]);
        assert_eq!(p.call("SetEntriesInAclW", &[n, list, first, OUT]), 0);
        let same = acl_at(&mut p);
        assert_eq!(format!("r2-seia grant-same ret=0 bytes={}", hex(&mut p, same)), windows(R2, "r2-seia grant-same "));
    }
}
