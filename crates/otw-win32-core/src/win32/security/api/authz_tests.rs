//! `authz2210.c` replayed line for line in a 32-bit and a 64-bit process
//! against what Windows Server 2025 printed (`testdata/authz2210-windows.txt`,
//! run 51821578097; Server 2022 and the x86 build printed the same but for
//! the logon session's SID and a bad context handle). The runner's user
//! was an elevated administrator: `token` its token, `lua` that token as
//! UAC filters it (Administrators for deny only), `me` a context from its
//! SID, `std` one from a standard user's, `world` one from Everyone's.
//! OTW's tokens and accounts stand for them; each descriptor is the
//! probe's SDDL with `ME` the context's user.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

use crate::win32::nt6::testing::{guest_string, Sparse};

const WINDOWS: &str = include_str!("../testdata/authz2210-windows.txt");
const AUTHZ: &str = "AUTHZ.dll";
const ADVAPI: &str = "ADVAPI32.dll";
const SDDL: u32 = 0x0002_0000;
const SD_OUT: u32 = 0x0003_0000;
const REQUEST: u32 = 0x0003_1000;
const REPLY: u32 = 0x0003_2000;
const GRANTED: u32 = 0x0003_3000;
const ERROR: u32 = 0x0003_3010;
const RM_OUT: u32 = 0x0003_4000;
const CTX_OUT: u32 = 0x0003_4010;
const SID_AT: u32 = 0x0003_5000;
const TOKEN_OUT: u32 = 0x0003_6000;

/// The probe's descriptors, by name (`authz2210.c`'s SDS).
const SDS: &[(&str, &str)] = &[
    ("own644", "O:MEG:MED:(A;;0x1f019f;;;ME)(A;;0x120089;;;BU)(A;;0x120089;;;WD)"),
    ("ownfull", "O:MED:(A;;FA;;;ME)"),
    ("system", "O:BAG:SYD:(A;;FA;;;BA)(A;;FA;;;SY)(A;;0x1200a9;;;BU)"),
    ("adminonly", "O:BAG:SYD:(A;;FA;;;BA)(A;;FA;;;SY)"),
    ("emptyown", "O:MEG:MED:"),
    ("emptyother", "O:SYG:SYD:"),
    ("nulldacl", "O:SYG:SYD:NO_ACCESS_CONTROL"),
    ("denywrite", "O:SYG:SYD:(D;;0x116;;;ME)(A;;FA;;;WD)"),
    ("denylate", "O:SYG:SYD:(A;;FA;;;WD)(D;;0x116;;;ME)"),
    ("generic", "O:SYG:SYD:(A;;GR;;;WD)"),
    ("genericall", "O:SYG:SYD:(A;;GA;;;WD)"),
    ("inheritonly", "O:SYG:SYD:(A;IO;FA;;;WD)(A;;FR;;;WD)"),
    ("ownerdenied", "O:MEG:MED:(D;;0x60000;;;ME)(A;;FR;;;ME)"),
    ("ownerrights", "O:MEG:MED:(A;;FR;;;OW)(A;;FA;;;WD)"),
    ("authusers", "O:SYG:SYD:(A;;FR;;;AU)"),
    ("interactive", "O:SYG:SYD:(A;;FR;;;IU)"),
    ("users", "O:SYG:SYD:(A;;FR;;;BU)"),
    ("admins", "O:SYG:SYD:(A;;FA;;;BA)"),
    ("denyadmins", "O:SYG:SYD:(D;;FW;;;BA)(A;;FA;;;WD)"),
    ("noowner", "D:(A;;FA;;;WD)"),
    ("nogroup", "O:SYD:(A;;FA;;;WD)"),
    ("highlabel", "O:SYG:SYD:(A;;FA;;;WD)S:(ML;;NW;;;HI)"),
];

fn sid(rid: u32) -> Sid {
    Sid::parse(&format!("S-1-5-21-7-8-9-{rid}")).unwrap()
}

/// The runner's administrator, elevated or as UAC filters it.
fn admin(elevated: bool) -> Token {
    Token::user("Runner", sid(500), true, "C:\\Users\\Runner", elevated)
}

/// The standard user the workflow made.
fn standard() -> Token {
    Token::user("Std", sid(1003), false, "C:\\Users\\Std", false)
}

pub(super) struct Process {
    pub ctx: ApiContext,
    pub m: Sparse,
    x64: bool,
}

impl Process {
    pub fn new(x64: bool, token: Token) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().token = token;
        ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
        // An NT program (a Windows 95 one has no OpenProcessToken).
        ctx.shared.borrow_mut().needs_nt = true;
        Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 }
    }

    fn ptr(&self) -> u32 {
        if self.x64 {
            8
        } else {
            4
        }
    }

    /// `dll`'s `name` with `args` (a LUID one argument: two for a
    /// 32-bit process, as its stack has it): its value and last error.
    pub fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        use crate::kernel::syscall::{Args, SystemCalls};
        self.ctx.shared.borrow_mut().last_error = 0xDEAD_BEEF;
        let import = crate::win32::ImportName::ByName(name.into());
        let mut args = args.to_vec();
        if !self.x64 && name.starts_with("AuthzInitializeContextFrom") {
            args.insert(5, 0);
        }
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(&args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    pub fn manager(&mut self) -> u64 {
        assert_eq!(self.call(AUTHZ, "AuthzInitializeResourceManager", &[1, 0, 0, 0, 0, u64::from(RM_OUT)]).0, 1);
        self.m.read_ptr(RM_OUT).unwrap().into()
    }

    /// A context from the process's own token.
    fn from_token(&mut self, rm: u64) -> u64 {
        assert_eq!(self.call(ADVAPI, "OpenProcessToken", &[u64::MAX, 8, u64::from(TOKEN_OUT)]).0, 1);
        let token = u64::from(self.m.read_ptr(TOKEN_OUT).unwrap());
        assert_eq!(self.call(AUTHZ, "AuthzInitializeContextFromToken", &[0, token, rm, 0, 0, 0, u64::from(CTX_OUT)]).0, 1);
        self.m.read_ptr(CTX_OUT).unwrap().into()
    }

    /// A context from `sid` (and `flags`): the call's value, last error
    /// and context.
    fn from_sid(&mut self, rm: u64, sid: &Sid, flags: u64) -> (u64, u32, u64) {
        self.m.write_bytes(SID_AT, &sid.to_bytes()).unwrap();
        self.m.write_ptr(CTX_OUT, 0x1234).unwrap();
        let (value, error) = self.call(AUTHZ, "AuthzInitializeContextFromSid", &[flags, u64::from(SID_AT), rm, 0, 0, 0, u64::from(CTX_OUT)]);
        (value, error, self.m.read_ptr(CTX_OUT).unwrap().into())
    }

    /// The probe's descriptor `sddl` with `me`, made by OTW's
    /// ConvertStringSecurityDescriptorToSecurityDescriptorW.
    fn descriptor(&mut self, sddl: &str, me: &Sid) -> u64 {
        let text = sddl.replace("ME", &me.to_string());
        self.m.write_bytes(SDDL, &guest_string("W", &text)).unwrap();
        let (ok, _) = self.call(ADVAPI, "ConvertStringSecurityDescriptorToSecurityDescriptorW", &[u64::from(SDDL), 1, u64::from(SD_OUT), 0]);
        assert_eq!(ok, 1, "{text}");
        self.m.read_ptr(SD_OUT).unwrap().into()
    }

    /// AuthzAccessCheck of `context` on `sd` for `desired`, the reply
    /// holding `results`: what the probe printed (ret, last error when it
    /// failed, granted, error).
    fn check(&mut self, context: u64, sd: u64, desired: u32, results: u32) -> String {
        let p = self.ptr();
        self.m.write_bytes(REQUEST, &[0; 48]).unwrap();
        self.m.write_u32(REQUEST, desired).unwrap();
        self.m.write_bytes(REPLY, &[0; 32]).unwrap();
        self.m.write_u32(REPLY, results).unwrap();
        self.m.write_ptr(REPLY + p, u64::from(GRANTED)).unwrap();
        self.m.write_ptr(REPLY + 3 * p, u64::from(ERROR)).unwrap();
        self.m.write_u32(GRANTED, 0xDEAD_BEEF).unwrap();
        self.m.write_u32(ERROR, 0xDEAD_BEEF).unwrap();
        let (ret, last) = self.call(AUTHZ, "AuthzAccessCheck", &[0, context, u64::from(REQUEST), 0, sd, 0, 0, u64::from(REPLY), 0]);
        let granted = self.m.read_u32(GRANTED).unwrap();
        let error = self.m.read_u32(ERROR).unwrap();
        format!("ret={ret} last={} granted={granted:#x} error={error}", if ret == 1 { 0 } else { last })
    }
}

/// `field=value` of a probe line.
fn field<'a>(line: &'a str, name: &str) -> &'a str {
    line.split_whitespace().find_map(|w| w.strip_prefix(name).and_then(|v| v.strip_prefix('='))).unwrap_or_else(|| panic!("{name} in {line}"))
}

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text.trim_start_matches("0x"), 16).unwrap()
}

/// Each context's process and context handle, and the SID standing for
/// `ME`.
fn context(name: &str, x64: bool) -> (Process, u64, Sid) {
    let (token, by_sid) = match name {
        "token" => (admin(true), None),
        "lua" => (admin(false), None),
        "me" => (admin(true), Some(sid(500))),
        "std" => (standard(), Some(sid(1003))),
        "world" => (admin(true), Some(Sid::parse(sid::EVERYONE).unwrap())),
        _ => unreachable!("{name}"),
    };
    let mut p = Process::new(x64, token);
    let rm = p.manager();
    match by_sid {
        None => {
            let me = p.ctx.shared.borrow().token.user.sid.clone();
            let handle = p.from_token(rm);
            (p, handle, me)
        }
        Some(me) => {
            let (ok, _, handle) = p.from_sid(rm, &me, 0);
            assert_eq!(ok, 1, "{name}");
            (p, handle, me)
        }
    }
}

#[test]
fn access_checks_answer_as_windows_for_each_context_and_descriptor() {
    let lines: Vec<&str> = WINDOWS.lines().filter(|l| l.starts_with("check ")).collect();
    assert_eq!(lines.len(), 5 * SDS.len() * 8);
    for x64 in [false, true] {
        let mut current: Option<(String, Process, u64, Sid)> = None;
        let mut mismatches = Vec::new();
        for line in &lines {
            let words: Vec<&str> = line.split_whitespace().collect();
            let (who, sd_name) = (words[1], words[2]);
            if current.as_ref().is_none_or(|(name, ..)| name != who) {
                let (p, handle, me) = context(who, x64);
                current = Some((who.to_string(), p, handle, me));
            }
            let (_, p, handle, me) = current.as_mut().unwrap();
            let sddl = SDS.iter().find(|(n, _)| *n == sd_name).unwrap().1;
            let me = me.clone();
            let sd = p.descriptor(sddl, &me);
            let desired = hex(field(line, "desired"));
            let got = p.check(*handle, sd, desired, 1);
            let want = format!("ret={} last={} granted={} error={}", field(line, "ret"), field(line, "last"), field(line, "granted"), field(line, "error"));
            if got != want {
                mismatches.push(format!("{who} {sd_name} desired={desired:#x}: OTW {got}, Windows {want}"));
            }
        }
        assert!(mismatches.is_empty(), "x64 {x64}:\n{}", mismatches.join("\n"));
    }
}

/// The groups a context from a SID holds (`info std`, `info me`, `info
/// world`, `info stdskip`), the domain's SIDs as OTW's.
#[test]
fn a_context_from_a_sid_holds_the_accounts_groups_as_windows_lists_them() {
    let groups = |who: &str| -> Vec<(String, u32)> {
        let prefix = format!("info {who} group ");
        WINDOWS
            .lines()
            .filter_map(|l| l.strip_prefix(&prefix))
            .map(|rest| {
                let (sid, attributes) = rest.split_once(" attributes=").unwrap();
                (sid.replace("<domain>", "S-1-5-21-7-8-9"), hex(attributes))
            })
            .collect()
    };
    let of = |token: Token, who: &Sid| -> Vec<(String, u32)> {
        let context = authz::Context::of_sid(&token, who).unwrap();
        assert_eq!(context.user, *who);
        context.groups.iter().map(|(s, a)| (s.to_string(), *a)).collect()
    };
    let sorted = |mut v: Vec<(String, u32)>| {
        v.sort();
        v
    };
    assert_eq!(sorted(of(standard(), &sid(1003))), sorted(groups("std")));
    assert_eq!(sorted(of(admin(true), &sid(500))), sorted(groups("me")));
    assert_eq!(of(admin(true), &Sid::parse(sid::EVERYONE).unwrap()), groups("world"));
    assert!(groups("world").is_empty() && groups("stdskip").is_empty());
    // AUTHZ_SKIP_TOKEN_GROUPS, and an account nobody has.
    for x64 in [false, true] {
        let mut p = Process::new(x64, standard());
        let rm = p.manager();
        let (ok, _, handle) = p.from_sid(rm, &sid(1003), 2);
        assert_eq!(ok, 1);
        // The SID alone: not one of Users.
        let users = p.descriptor("O:SYG:SYD:(A;;FR;;;BU)", &sid(1003));
        assert_eq!(p.check(handle, users, 0x0200_0000, 1), "ret=1 last=0 granted=0x0 error=5");
        let own = p.descriptor("O:SYG:SYD:(A;;FR;;;ME)", &sid(1003));
        assert_eq!(p.check(handle, own, 0x0200_0000, 1), "ret=1 last=0 granted=0x120089 error=0");
    }
}

#[test]
fn resource_managers_contexts_and_bad_calls_answer_as_windows() {
    let line = |prefix: &str| -> &str { WINDOWS.lines().find(|l| l.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}")) };
    let last = |prefix: &str| -> u32 { field(line(prefix), "last").parse().unwrap() };
    for x64 in [false, true] {
        let mut p = Process::new(x64, admin(true));
        // The resource managers.
        assert_eq!(line("rm noaudit "), "rm noaudit ret=1 last=0 rm=set");
        let rm = p.manager();
        assert_ne!(rm, 0);
        let named = u64::from(SDDL);
        p.m.write_bytes(SDDL, &guest_string("W", "otw")).unwrap();
        assert_eq!(p.call(AUTHZ, "AuthzInitializeResourceManager", &[1, 0, 0, 0, named, u64::from(RM_OUT)]).0, 1);
        let other = u64::from(p.m.read_ptr(RM_OUT).unwrap());
        assert_ne!(other, rm);
        assert_eq!(p.call(AUTHZ, "AuthzFreeResourceManager", &[other]).0, 1);
        assert_eq!(p.call(AUTHZ, "AuthzInitializeResourceManager", &[0, 0, 0, 0, 0, u64::from(RM_OUT)]), (0, last("rm audit ")));
        assert_eq!(p.call(AUTHZ, "AuthzInitializeResourceManager", &[0x80, 0, 0, 0, 0, u64::from(RM_OUT)]), (0, last("rm badflags ")));
        assert_eq!(p.call(AUTHZ, "AuthzInitializeResourceManager", &[1, 0, 0, 0, 0, 0]), (0, last("rm nullout ")));

        // Contexts from a token.
        assert_eq!(p.call(ADVAPI, "OpenProcessToken", &[u64::MAX, 8, u64::from(TOKEN_OUT)]).0, 1);
        let token = u64::from(p.m.read_ptr(TOKEN_OUT).unwrap());
        let from_token = |p: &mut Process, flags: u64, token: u64, rm: u64, out: u64| {
            p.m.write_ptr(CTX_OUT, 0x1234).unwrap();
            let (value, error) = p.call(AUTHZ, "AuthzInitializeContextFromToken", &[flags, token, rm, 0, 0, 0, out]);
            let written = match p.m.read_ptr(CTX_OUT).unwrap() {
                0x1234 => "untouched",
                0 => "NULL",
                _ => "set",
            };
            format!("ret={value} last={} out={written}", if value == 1 { 0 } else { error })
        };
        let bad = |label: &str| line(&format!("bad {label} ")).split_once(' ').unwrap().1.split_once(' ').unwrap().1.to_string();
        let out = u64::from(CTX_OUT);
        assert_eq!(from_token(&mut p, 0, token, 0, out), bad("fromtoken-null-rm"));
        assert_eq!(from_token(&mut p, 0, 0, rm, out), bad("fromtoken-null-token"));
        assert_eq!(from_token(&mut p, 0, 0x7FF8, rm, out), bad("fromtoken-bad-token"));
        assert_eq!(from_token(&mut p, 0, u64::MAX, rm, out), bad("fromtoken-process-handle"));
        assert_eq!(from_token(&mut p, 0, token, rm, 0), bad("fromtoken-null-out"));
        assert_eq!(from_token(&mut p, 8, token, rm, out), bad("fromtoken-flags-8"));
        // (`fromtoken-no-query`, a token handle without TOKEN_QUERY:
        // OTW keeps no token handle's access, so every one may query.)
        assert_eq!(from_token(&mut p, 0, token, rm, out), "ret=1 last=0 out=set");
        let context = u64::from(p.m.read_ptr(CTX_OUT).unwrap());

        // Contexts from a SID.
        let from_sid = |p: &mut Process, sid_at: u64, rm: u64, out: u64| {
            p.m.write_ptr(CTX_OUT, 0x1234).unwrap();
            let (value, error) = p.call(AUTHZ, "AuthzInitializeContextFromSid", &[0, sid_at, rm, 0, 0, 0, out]);
            let written = match p.m.read_ptr(CTX_OUT).unwrap() {
                0x1234 => "untouched",
                0 => "NULL",
                _ => "set",
            };
            format!("ret={value} last={} out={written}", if value == 1 { 0 } else { error })
        };
        let me = u64::from(SID_AT);
        p.m.write_bytes(SID_AT, &sid(500).to_bytes()).unwrap();
        assert_eq!(from_sid(&mut p, 0, rm, out), bad("fromsid-null-sid"));
        assert_eq!(from_sid(&mut p, me, 0, out), bad("fromsid-null-rm"));
        assert_eq!(from_sid(&mut p, me, rm, 0), bad("fromsid-null-out"));
        p.m.write_bytes(SID_AT, &[0x55; 32]).unwrap();
        assert_eq!(from_sid(&mut p, me, rm, out), bad("fromsid-junk-sid"));
        p.m.write_bytes(SID_AT, &Sid::parse("S-1-5-21-1-2-3-1234").unwrap().to_bytes()).unwrap();
        assert_eq!(from_sid(&mut p, me, rm, out), bad("fromsid-unknown-account"));
        p.m.write_bytes(SID_AT, &Sid::parse(sid::LOCAL_SYSTEM).unwrap().to_bytes()).unwrap();
        assert_eq!(from_sid(&mut p, me, rm, out), bad("fromsid-system"));

        // AuthzAccessCheck's bad calls (not those Windows answered with an
        // access violation).
        let sd = p.descriptor("O:MED:(A;;FA;;;ME)", &sid(500));
        let want = |label: &str| bad(label);
        assert_eq!(p.check(0, sd, 0x0200_0000, 1), want("check-null-ctx"));
        assert_eq!(p.check(context, 0, 0x0200_0000, 1), want("check-null-sd"));
        assert_eq!(p.check(context, sd, 0x0200_0000, 0), want("check-results-0"));
        // (A 32-bit process's answer to another handle; x64 raised one.)
        let x86 = "ret=0 last=87 granted=0xdeadbeef error=3735928559";
        assert_eq!(want("check-bad-ctx"), "exception=0xc0000005");
        assert_eq!(p.check(rm, sd, 0x0200_0000, 1), x86);
        p.m.write_bytes(0x0003_7000, &[0x55; 64]).unwrap();
        assert_eq!(p.check(context, 0x0003_7000, 0x0200_0000, 1), want("check-junk-sd"));
        // An absolute descriptor: its owner the user, a NULL DACL.
        let abs = 0x0003_8000u32;
        assert_eq!(p.call(ADVAPI, "InitializeSecurityDescriptor", &[u64::from(abs), 1]).0, 1);
        p.m.write_bytes(SID_AT, &sid(500).to_bytes()).unwrap();
        assert_eq!(p.call(ADVAPI, "SetSecurityDescriptorOwner", &[u64::from(abs), u64::from(SID_AT), 0]).0, 1);
        assert_eq!(p.call(ADVAPI, "SetSecurityDescriptorDacl", &[u64::from(abs), 1, 0, 0]).0, 1);
        assert_eq!(p.check(context, u64::from(abs), 0x0200_0000, 1), want("check-absolute-nulldacl"));

        // Freeing.
        assert_eq!(p.call(AUTHZ, "AuthzFreeContext", &[0]), (0, last("bad freecontext-null ")));
        assert_eq!(p.call(AUTHZ, "AuthzFreeResourceManager", &[0]), (0, last("bad freerm-null ")));
        assert_eq!(p.call(AUTHZ, "AuthzFreeContext", &[context]).0, 1);
        assert_eq!(p.call(AUTHZ, "AuthzFreeContext", &[context]).0, 0, "freed");
        assert_eq!(p.call(AUTHZ, "AuthzFreeContext", &[rm]).0, 0, "a manager is no context");
        assert_eq!(p.call(AUTHZ, "AuthzFreeResourceManager", &[rm]).0, 1);
    }
}

/// LoadLibrary("authz.dll") finds a module: the MSYS2 runtime under
/// mintty stopped with "unable to load authz.dll, Win32 error 126".
#[test]
fn authz_is_a_system_dll_with_a_handle_of_its_own() {
    let handle = crate::win32::kernel32::system_module_handle("authz.dll").expect("a handle");
    assert_eq!(crate::win32::kernel32::system_module_name(handle), Some("AUTHZ.dll"));
    for (name, count) in [
        ("AuthzInitializeResourceManager", 6),
        ("AuthzInitializeContextFromToken", 8),
        ("AuthzInitializeContextFromSid", 8),
        ("AuthzAccessCheck", 9),
        ("AuthzFreeContext", 1),
        ("AuthzFreeResourceManager", 1),
    ] {
        assert_eq!(crate::win32::arg_count("authz.dll", &crate::win32::ImportName::ByName(name.into())), Some(count), "{name}");
    }
}
