//! A token handle's access and AccessCheck (#2335): what `tokacc2335.c`
//! did on Windows, done by a 32-bit and a 64-bit process of the test's
//! own and printed the same way, against the lines it printed there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::super::{descriptor, sid::Sid, token::Token};
use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestMemory;

/// `scripts/windows-oracle/tokacc2335.c`'s output (runs in its notes).
const WINDOWS: &str = include_str!("testdata/tokacc2335-windows.txt");

const USER: &str = "S-1-5-21-7-8-9-1000";
const OUT: u32 = 0x1000;
const COPY: u32 = 0x1010;
const LEN: u32 = 0x1020;
const MEMBER: u32 = 0x1030;
const GRANTED: u32 = 0x1040;
const VERDICT: u32 = 0x1050;
const NONE: u32 = 0x1100;
const EVERYONE: u32 = 0x1200;
const MAP: u32 = 0x1300;
const SET: u32 = 0x1400;
const INFO: u32 = 0x2000;
const SD: u32 = 0x3000;
const ME: u32 = u32::MAX;

/// The probe's descriptors: `{user}` is the token's user.
const DESCRIPTORS: [(&str, &str); 19] = [
    ("own-allow-all", "O:{user}G:{user}D:(A;;FA;;;WD)"),
    ("own-empty", "O:{user}G:{user}D:"),
    ("own-none", "O:{user}G:{user}"),
    ("own-null", "O:{user}G:{user}D:NO_ACCESS_CONTROL"),
    ("own-allow-read", "O:{user}G:{user}D:(A;;FR;;;WD)"),
    ("own-deny-owner-rights", "O:{user}G:{user}D:(D;;0x60000;;;WD)(A;;FA;;;WD)"),
    ("own-deny-all", "O:{user}G:{user}D:(D;;FA;;;WD)"),
    ("own-deny-all-generic", "O:{user}G:{user}D:(D;;GA;;;WD)"),
    ("own-deny-read-control", "O:{user}G:{user}D:(D;;0x20000;;;WD)(A;;FA;;;WD)"),
    ("own-deny-after-allow", "O:{user}G:{user}D:(A;;FA;;;WD)(D;;0x60000;;;WD)"),
    ("own-owner-rights-allow-data", "O:{user}G:{user}D:(A;;0x1;;;OW)"),
    ("own-owner-rights-allow-data-all", "O:{user}G:{user}D:(A;;0x1;;;OW)(A;;FA;;;WD)"),
    ("own-owner-rights-deny-dac", "O:{user}G:{user}D:(D;;0x40000;;;OW)(A;;FA;;;WD)"),
    ("own-owner-rights-allow-read-control", "O:{user}G:{user}D:(A;;0x20000;;;OW)"),
    ("system-allow-all", "O:SYG:SYD:(A;;FA;;;WD)"),
    ("system-empty", "O:SYG:SYD:"),
    ("system-allow-read", "O:SYG:SYD:(A;;FR;;;WD)"),
    ("system-deny-owner-rights", "O:SYG:SYD:(D;;0x60000;;;WD)(A;;FA;;;WD)"),
    ("system-owner-rights-allow", "O:SYG:SYD:(A;;FA;;;OW)"),
];

struct Process {
    ctx: ApiContext,
    m: Sparse,
}

impl Process {
    fn new(ptr: u32) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = ptr == 8;
            shared.needs_nt = true;
            shared.pid = crate::win32::tid::next_id();
            shared.token = Token::user("Alice", Sid::parse(USER).unwrap(), false, "C:\\Users\\Alice", false);
        }
        let mut me = Self { ctx, m: Sparse::new(ptr) };
        me.m.write_bytes(EVERYONE, &Sid::parse("S-1-1-0").unwrap().to_bytes()).unwrap();
        // (FILE_GENERIC_READ, _WRITE, _EXECUTE, FILE_ALL_ACCESS.)
        let map: Vec<u8> = [0x0012_0089u32, 0x0012_0116, 0x0012_00A0, 0x001F_01FF].iter().flat_map(|word| word.to_le_bytes()).collect();
        me.m.write_bytes(MAP, &map).unwrap();
        me
    }

    /// `dll`'s `name` after SetLastError(0xdead): its value and the last
    /// error.
    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> (u32, u32) {
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        if name == "GetKernelObjectSecurity" {
            // (Answered with the window stations' and desktops'.)
            let wide: Vec<u64> = args.iter().map(|&arg| u64::from(arg)).collect();
            let outcome = crate::win32::sandbox::call(&self.ctx, &mut self.m, dll, name, &wide).expect(name);
            return (outcome.wide.map_or(outcome.value, |wide| wide as u32), self.ctx.shared.borrow().last_error);
        }
        let value = crate::win32::dispatch_with_memory(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value;
        (value, self.ctx.shared.borrow().last_error)
    }

    fn advapi(&mut self, name: &str, args: &[u32]) -> (u32, u32) {
        self.call("ADVAPI32.dll", name, args)
    }

    /// The probe's `res`.
    fn res(&mut self, name: &str, args: &[u32]) -> String {
        match self.advapi(name, args) {
            (0, error) => format!("err {error}"),
            _ => "ok".into(),
        }
    }

    /// A call that gives a handle at `at`: the handle, or the error.
    fn handle(&mut self, name: &str, args: &[u32], at: u32) -> Result<u32, u32> {
        self.m.write_ptr(at, 0).unwrap();
        match self.advapi(name, args) {
            (0, error) => Err(error),
            _ => Ok(self.m.read_ptr(at).unwrap() as u32),
        }
    }

    fn close(&mut self, handle: u32) {
        self.call("KERNEL32.dll", "CloseHandle", &[handle]);
    }

    /// The probe's `granted_of`.
    fn granted_of(&mut self, handle: u32) -> u32 {
        self.m.write_bytes(INFO, &[0; 64]).unwrap();
        let args = [handle, 0, INFO, 56, LEN].map(u64::from);
        crate::win32::nt::call(&self.ctx, &mut self.m, "NtQueryObject", &args).expect("NtQueryObject");
        self.m.read_u32(INFO + 4).unwrap()
    }

    /// "ok(0xGRANTED)" for a handle a call gave, closed again, or its
    /// error.
    fn copy(&mut self, name: &str, args: &[u32]) -> String {
        let made = if name == "DuplicateHandle" {
            self.m.write_ptr(COPY, 0).unwrap();
            match self.call("KERNEL32.dll", name, args) {
                (0, error) => Err(error),
                _ => Ok(self.m.read_ptr(COPY).unwrap() as u32),
            }
        } else {
            self.handle(name, args, COPY)
        };
        match made {
            Ok(copy) => {
                let granted = self.granted_of(copy);
                self.close(copy);
                format!("ok({granted:#08x})")
            }
            Err(error) => format!("err {error}"),
        }
    }

    /// The probe's `opens` line for `access`.
    fn open(&mut self, access: u32) -> String {
        let h = match self.handle("OpenProcessToken", &[ME, access, OUT], OUT) {
            Ok(h) => h,
            Err(error) => return format!("open {access:#010x}: err {error}"),
        };
        let mut line = format!("open {access:#010x}: granted={:#08x}", self.granted_of(h));
        line += &format!(" user={}", self.res("GetTokenInformation", &[h, 1, INFO, 256, LEN]));
        line += &format!(" source={}", self.res("GetTokenInformation", &[h, 7, INFO, 256, LEN]));
        line += &format!(" type={}", self.res("GetTokenInformation", &[h, 8, INFO, 256, LEN]));
        line += &format!(" duplicate={}", self.copy("DuplicateToken", &[h, 2, COPY]));
        line += &format!(" duplicate-ex={}", self.copy("DuplicateTokenEx", &[h, 0, 0, 2, 2, COPY]));
        line += &format!(" duplicate-max={}", self.copy("DuplicateTokenEx", &[h, 0x0200_0000, 0, 2, 1, COPY]));
        self.m.write_bytes(NONE, &[0; 16]).unwrap();
        line += &format!(" adjust={}", self.res("AdjustTokenPrivileges", &[h, 0, NONE, 16, 0, 0]));
        line += &format!(" impersonate={}", self.res("ImpersonateLoggedOnUser", &[h]));
        self.advapi("RevertToSelf", &[]);
        line += &format!(" member={}", self.res("CheckTokenMembership", &[h, EVERYONE, MEMBER]));
        let (restricted, error) = self.advapi("IsTokenRestricted", &[h]);
        line += &format!(" restricted={restricted}/{error}");
        line += &format!(" security={}", self.res("GetKernelObjectSecurity", &[h, 1, INFO, 256, LEN]));
        line += &format!(" handle-copy={}", self.copy("DuplicateHandle", &[ME, h, ME, COPY, 0, 0, 2]));
        self.close(h);
        line
    }

    /// The probe's `check`.
    fn check(&mut self, label: &str, token: u32, want: u32) -> String {
        self.m.write_bytes(SET, &[0xAA; 64]).unwrap();
        for (at, value) in [(LEN, 64), (GRANTED, 0xAAAA_AAAA), (VERDICT, 0x5555_5555)] {
            self.m.write_u32(at, value).unwrap();
        }
        let (ret, gle) = self.advapi("AccessCheck", &[SD, token, want, MAP, SET, LEN, GRANTED, VERDICT]);
        format!("{label} want={want:#010x}: ret={ret} granted={:#010x} verdict={:#010x} gle={gle}", self.m.read_u32(GRANTED).unwrap(), self.m.read_u32(VERDICT).unwrap())
    }

    fn descriptor(&mut self, sddl: &str) {
        let bytes = descriptor::from_sddl(&sddl.replace("{user}", USER)).unwrap_or_else(|| panic!("{sddl}"));
        self.m.write_bytes(SD, &bytes).unwrap();
    }
}

/// The probe's lines.
fn probe(ptr: u32) -> Vec<String> {
    let mut me = Process::new(ptr);
    let mut lines = Vec::new();
    let opens = [
        0, 0x1, 0x2, 0x4, 0x8, 0x10, 0x20, 0x40, 0x80, 0x100, 0x0002_0000, 0x0002_0008, 0x0002_00E0, 0x0002_0000, 0xA, 0xC, 0x6, 0x000F_01FF, 0x200, 0x0010_0000,
        0x8000_0000, 0x4000_0000, 0x2000_0000, 0x1000_0000, 0x0200_0000,
    ];
    for access in opens {
        lines.push(me.open(access));
    }
    // (TOKEN_DUPLICATE | TOKEN_QUERY.)
    let process = me.handle("OpenProcessToken", &[ME, 0xA, OUT], OUT).unwrap();
    me.descriptor(DESCRIPTORS[0].1);
    for access in [0, 0x8, 0x2, 0x4, 0xC, 0x0002_0008, 0x0002_0000, 0x000F_01FF, 0x0200_0000, 0x8000_0000, 0x2000_0000] {
        let t = me.handle("DuplicateTokenEx", &[process, access, 0, 2, 2, OUT], OUT).unwrap();
        let mut line = format!("dup {access:#010x}: granted={:#08x}", me.granted_of(t));
        line += &format!(" member={}", me.res("CheckTokenMembership", &[t, EVERYONE, MEMBER]));
        line += &format!(" set-thread={}", me.res("SetThreadToken", &[0, t]));
        me.advapi("RevertToSelf", &[]);
        lines.push(line);
        lines.push(me.check(&format!("dup {access:#010x} check"), t, 1));
        me.close(t);
    }
    let token = me.handle("DuplicateTokenEx", &[process, 0x8, 0, 2, 2, OUT], OUT).unwrap();
    for (label, sddl) in DESCRIPTORS {
        me.descriptor(sddl);
        for want in [0, 0x1, 0x0002_0000, 0x0004_0000, 0x0006_0000, 0x0008_0000, 0x0001_0000, 0x0002_0001, 0x001F_01FF, 0x0200_0000, 0x0202_0000, 0x0200_0001, 0x0100_0000, 0x0020_0000, 0x8000_0000] {
            lines.push(me.check(&format!("check {label}"), token, want));
        }
    }
    lines
}

fn replay(ptr: u32) {
    let windows: Vec<&str> = WINDOWS.lines().filter(|line| !line.starts_with('#')).collect();
    let otw = probe(ptr);
    let mut wrong = Vec::new();
    for (windows, otw) in windows.iter().zip(&otw) {
        if windows == otw {
            continue;
        }
        // (Only the words that differ, of a line of many.)
        let words: Vec<String> = windows.split(' ').zip(otw.split(' ')).filter(|(windows, otw)| windows != otw).map(|(windows, otw)| format!("{otw} (Windows: {windows})")).collect();
        let head: Vec<&str> = otw.split(": ").take(1).collect();
        let said = format!("{}: {}", head.join(""), words.join(", "));
        wrong.push(said.chars().take(200).collect::<String>());
    }
    assert!(wrong.is_empty(), "{} lines differ:\n{}", wrong.len(), wrong.iter().take(50).cloned().collect::<Vec<_>>().join("\n"));
    assert_eq!(otw.len(), windows.len());
}

#[test]
fn token_handles_in_a_32_bit_process_as_on_windows() {
    replay(4);
}

#[test]
fn token_handles_in_a_64_bit_process_as_on_windows() {
    replay(8);
}

#[test]
fn what_an_open_grants() {
    assert_eq!(on_open(0), Err(5));
    assert_eq!(on_open(0x200), Err(5));
    assert_eq!(on_open(0x0010_0000), Err(5), "SYNCHRONIZE is no right of a token");
    assert_eq!(on_open(0x0200_0200), Err(5), "nor is 0x200 with MAXIMUM_ALLOWED");
    assert_eq!(on_open(0x0100_0000), Err(1314), "ACCESS_SYSTEM_SECURITY needs a privilege");
    assert_eq!(on_open(0x8000_0000), Ok(0x0002_001A));
    assert_eq!(on_open(0x4000_0000), Ok(0x0002_01E0));
    assert_eq!(on_open(0x2000_0000), Ok(0x0002_0005));
    assert_eq!(on_open(0x0200_0000), Ok(TOKEN_ALL_ACCESS));
}

/// DuplicateTokenEx drops what OpenProcessToken refuses (#2371).
#[test]
fn what_a_duplicate_grants() {
    assert_eq!(on_duplicate(0xA, 0), Ok(0xA), "nothing asked: the source's");
    assert_eq!(on_duplicate(0xA, 0x200), Ok(0), "a bit that is no right: a handle with none");
    assert_eq!(on_duplicate(0xA, 0xFFFF), Ok(0x1FF));
    assert_eq!(on_duplicate(0xA, 0x0010_0008), Ok(0x0010_0008), "SYNCHRONIZE is granted");
    assert_eq!(on_duplicate(0xA, 0x20), Ok(0x20), "a right the source's handle has not");
    assert_eq!(on_duplicate(0xA, 0x0200_0200), Ok(TOKEN_ALL_ACCESS));
    assert_eq!(on_duplicate(0xA, 0x4000_0000), Ok(0x0002_01E0));
    assert_eq!(on_duplicate(0xA, 0x0100_0000), Err(1314));
}

#[test]
fn the_handle_a_token_is_opened_through() {
    assert!(!may_open_through(0x0010_0000, false), "SYNCHRONIZE");
    assert!(may_open_through(0x1000, false) && may_open_through(0x400, false));
    assert!(!may_open_through(0x10, false) && !may_open_through(0x40, false));
    assert!(may_open_through(0x800, true) && may_open_through(0x40, true));
    assert!(!may_open_through(0x80, true) && !may_open_through(0x100, true) && !may_open_through(0x200, true));
}
