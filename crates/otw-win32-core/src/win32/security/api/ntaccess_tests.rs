//! NtAccessCheck (#2210) replayed against what `pipeimp2210.c` printed on
//! Windows (`win32/testdata/pipeimp2210-windows.txt`, Server 2025 x64;
//! Server 2022 and the x86 builds printed the same): the same steps,
//! printed the same way, for 64- and 32-bit processes; and a 64-bit
//! program's arguments above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::super::{handles, sid::Sid, token::Token};
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{High, Sparse};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../../testdata/pipeimp2210-windows.txt");
const SD: u32 = 0x1000;
const OWN: u32 = 0x2000;
const OWNER: u32 = 0x2100;
const ACL: u32 = 0x2200;
const MAP: u32 = 0x3000;
const SET: u32 = 0x3100;
const LEN: u32 = 0x3200;
const GRANTED: u32 = 0x3300;
const STATUS: u32 = 0x3400;
const NAME: u32 = 0x3500;
/// EVENT_QUERY_STATE, EVENT_MODIFY_STATE.
const QUERY: u32 = 1;
const MODIFY: u32 = 2;

fn alice() -> Token {
    Token::user("Alice", Sid::parse("S-1-5-21-7-8-9-1000").unwrap(), false, "C:\\Users\\Alice", false)
}

fn context(ptr: u32) -> ApiContext {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = ptr == 8;
        shared.needs_nt = true;
        shared.pid = crate::win32::tid::next_id();
        shared.token = alice();
    }
    ctx
}

/// The probe's `map`.
fn mapping() -> Vec<u8> {
    [QUERY, MODIFY, 0, QUERY | MODIFY].iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// A handle to the user's token, impersonating at `level`.
fn token(ctx: &ApiContext, level: Option<u32>) -> u32 {
    let mut token = alice();
    token.limits.impersonation = level;
    handles::new_handle(ctx, token).unwrap()
}

struct Process {
    ctx: ApiContext,
    m: Sparse,
}

impl Process {
    fn nt(&mut self, name: &str, args: &[u32]) -> u32 {
        let args: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        crate::win32::nt::call(&self.ctx, &mut self.m, name, &args).expect(name).wide.unwrap() as u32
    }

    /// The probe's `nt` line for `label`.
    fn ask(&mut self, label: &str, sd: u32, token: u32, want: u32, length: u32, with_set: bool) -> String {
        self.m.write_bytes(SET, &[0xAA; 64]).unwrap();
        for (at, value) in [(LEN, length), (GRANTED, 0xAAAA_AAAA), (STATUS, 0x5555_5555)] {
            self.m.write_u32(at, value).unwrap();
        }
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        let status = self.nt("NtAccessCheck", &[sd, token, want, MAP, if with_set { SET } else { 0 }, LEN, GRANTED, STATUS]);
        let gle = self.ctx.shared.borrow().last_error;
        let mut word = |at: u32| self.m.read_u32(at).unwrap();
        format!(
            "{label} nt=0x{status:08x} granted=0x{:08x} allow=0x{:08x} len={} set={:08x} {:08x} gle={gle}",
            word(GRANTED), word(STATUS), word(LEN), word(SET), word(SET + 4)
        )
    }

    /// The absolute descriptor at OWN.
    fn own(&mut self, control: u16, owner: u32, group: u32, dacl: u32) {
        let ptr = self.m.ptr_size();
        self.m.write_bytes(OWN, &[1, 0]).unwrap();
        self.m.write_bytes(OWN + 2, &control.to_le_bytes()).unwrap();
        // (Owner, group, SACL, DACL after the control, pointer-aligned.)
        let first = OWN + ptr.max(4);
        for (i, part) in [owner, group, 0, dacl].into_iter().enumerate() {
            self.m.write_ptr(first + i as u32 * ptr, u64::from(part)).unwrap();
        }
    }
}

#[test]
fn nt_access_check_answers_as_windows() {
    // (Not the unnamed event, whose descriptor Windows leaves empty and
    // OTW does not, nor a token opened without TOKEN_QUERY: a handle's
    // rights are not kept.)
    let windows: Vec<&str> = WINDOWS.lines().filter(|l| l.contains(" nt=") && !l.starts_with("unnamed-event") && !l.starts_with("token-no-query")).collect();
    for ptr in [4, 8] {
        let mut p = Process { ctx: context(ptr), m: Sparse::new(ptr) };
        p.m.write_bytes(MAP, &mapping()).unwrap();
        // A named event's descriptor, as the runtime reads it.
        p.m.write_bytes(NAME, format!("imp2210-{}\0", crate::win32::tid::next_id()).as_bytes()).unwrap();
        let event = crate::win32::dispatch_with_memory(&p.ctx, &mut p.m, "KERNEL32.dll", &ImportName::ByName("CreateEventA".into()), &[0, 1, 0, NAME], 0).unwrap().value;
        assert_eq!(p.nt("NtQuerySecurityObject", &[event, 7, SD, 0, LEN]), 0xC000_0023);
        assert_eq!(p.nt("NtQuerySecurityObject", &[event, 7, SD, 4096, LEN]), 0);
        let user = token(&p.ctx, Some(2));
        let mut got = vec![
            p.ask("modify", SD, user, MODIFY, 64, true),
            p.ask("both", SD, user, MODIFY | QUERY, 64, true),
            p.ask("nothing", SD, user, 0, 64, true),
            p.ask("maximum", SD, user, 0x0200_0000, 64, true),
            p.ask("generic", SD, user, 0x8000_0000, 64, true),
            p.ask("len20", SD, user, MODIFY, 20, true),
            p.ask("len19", SD, user, MODIFY, 19, true),
            p.ask("len8", SD, user, MODIFY, 8, true),
            p.ask("len0", SD, user, MODIFY, 0, true),
            p.ask("no-set", SD, user, MODIFY, 0, false),
            p.ask("no-sd", 0, user, MODIFY, 64, true),
        ];
        for (label, level) in [("primary-token", None), ("identification-token", Some(1)), ("anonymous-token", Some(0))] {
            let other = token(&p.ctx, level);
            got.push(p.ask(label, SD, other, MODIFY, 64, true));
        }
        got.push(p.ask("event-as-token", SD, event, MODIFY, 64, true));
        got.push(p.ask("null-token", SD, 0, MODIFY, 64, true));
        // Absolute descriptors, a part more each time.
        let owner = alice().user.sid.to_bytes();
        p.m.write_bytes(OWNER, &owner).unwrap();
        p.m.write_bytes(ACL, &[2, 0, 8, 0, 0, 0, 0, 0]).unwrap();
        p.own(0, 0, 0, 0);
        got.push(p.ask("sd-no-owner", OWN, user, MODIFY, 64, true));
        p.own(0, OWNER, 0, 0);
        got.push(p.ask("sd-no-group", OWN, user, MODIFY, 64, true));
        p.own(0, OWNER, OWNER, 0);
        got.push(p.ask("sd-no-dacl", OWN, user, MODIFY, 64, true));
        p.own(4, OWNER, OWNER, 0); // SE_DACL_PRESENT
        got.push(p.ask("sd-null-dacl", OWN, user, MODIFY, 64, true));
        p.own(4, OWNER, OWNER, ACL);
        got.push(p.ask("sd-empty-dacl", OWN, user, MODIFY, 64, true));
        got.push(p.ask("sd-empty-dacl-owner-right", OWN, user, 0x2_0000, 64, true));
        assert_eq!(got.len(), windows.len());
        for (got, windows) in got.iter().zip(&windows) {
            assert_eq!(got, windows, "{ptr}");
        }
    }
}

impl Process {
    /// The probe's `win32` line for `label`: ADVAPI32's AccessCheck.
    fn ask_win32(&mut self, label: &str, sd: u32, token: u32, want: u32, length: u32, with_set: bool) -> String {
        self.m.write_bytes(SET, &[0xAA; 64]).unwrap();
        for (at, value) in [(LEN, length), (GRANTED, 0xAAAA_AAAA), (STATUS, 0x5555_5555)] {
            self.m.write_u32(at, value).unwrap();
        }
        self.ctx.shared.borrow_mut().last_error = 0xdead;
        let args = [sd, token, want, MAP, if with_set { SET } else { 0 }, LEN, GRANTED, STATUS];
        let ret = crate::win32::dispatch_with_memory(&self.ctx, &mut self.m, "ADVAPI32.dll", &ImportName::ByName("AccessCheck".into()), &args, 0).unwrap().value;
        let gle = self.ctx.shared.borrow().last_error;
        let mut word = |at: u32| self.m.read_u32(at).unwrap();
        format!(
            "{label} win32={ret} granted=0x{:08x} verdict=0x{:08x} len={} set={:08x} {:08x} gle={gle}",
            word(GRANTED), word(STATUS), word(LEN), word(SET), word(SET + 4)
        )
    }
}

/// ADVAPI32's AccessCheck (#2335): the probe's `win32=` lines, with the
/// event that has no name and the token opened without TOKEN_QUERY, which
/// NtAccessCheck answers as Windows now too.
#[test]
fn access_check_answers_as_windows() {
    let line = |label: &str, api: &str| WINDOWS.lines().find(|l| l.starts_with(&format!("{label} {api}="))).unwrap_or_else(|| panic!("{label} {api}")).to_string();
    for ptr in [4, 8] {
        let mut p = Process { ctx: context(ptr), m: Sparse::new(ptr) };
        p.m.write_bytes(MAP, &mapping()).unwrap();
        let user = token(&p.ctx, Some(2));
        // An event with no name: its descriptor has no owner, group or
        // DACL, and is none to check against.
        let unnamed = crate::win32::dispatch_with_memory(&p.ctx, &mut p.m, "KERNEL32.dll", &ImportName::ByName("CreateEventA".into()), &[0, 1, 0, 0], 0).unwrap().value;
        assert_eq!(p.nt("NtQuerySecurityObject", &[unnamed, 7, SD, 4096, LEN]), 0);
        assert_eq!(p.m.read_bytes(SD + 4, 16), Some(vec![0; 16]), "unnamed-event-sd owner=0 group=0 dacl=0");
        assert_eq!(p.ask("unnamed-event", SD, user, MODIFY, 64, true), line("unnamed-event", "nt"), "{ptr}");
        assert_eq!(p.ask_win32("unnamed-event", SD, user, MODIFY, 64, true), line("unnamed-event", "win32"), "{ptr}");
        // A named one's, as the runtime reads it.
        p.m.write_bytes(NAME, format!("acc2335-{}\0", crate::win32::tid::next_id()).as_bytes()).unwrap();
        let event = crate::win32::dispatch_with_memory(&p.ctx, &mut p.m, "KERNEL32.dll", &ImportName::ByName("CreateEventA".into()), &[0, 1, 0, NAME], 0).unwrap().value;
        assert_eq!(p.nt("NtQuerySecurityObject", &[event, 7, SD, 4096, LEN]), 0);
        // A token's handle that may be duplicated and no more.
        let narrow = token(&p.ctx, Some(2));
        super::super::super::tokaccess::keep(&p.ctx, narrow, super::super::super::tokaccess::TOKEN_DUPLICATE);
        assert_eq!(p.ask("token-no-query", SD, narrow, MODIFY, 64, true), line("token-no-query", "nt"), "{ptr}");
        let mut got = vec![
            p.ask_win32("modify", SD, user, MODIFY, 64, true),
            p.ask_win32("both", SD, user, MODIFY | QUERY, 64, true),
            p.ask_win32("nothing", SD, user, 0, 64, true),
            p.ask_win32("maximum", SD, user, 0x0200_0000, 64, true),
            p.ask_win32("generic", SD, user, 0x8000_0000, 64, true),
            p.ask_win32("len20", SD, user, MODIFY, 20, true),
            p.ask_win32("len19", SD, user, MODIFY, 19, true),
            p.ask_win32("len8", SD, user, MODIFY, 8, true),
            p.ask_win32("len0", SD, user, MODIFY, 0, true),
            p.ask_win32("no-set", SD, user, MODIFY, 0, false),
            p.ask_win32("no-sd", 0, user, MODIFY, 64, true),
        ];
        for (label, level) in [("primary-token", None), ("identification-token", Some(1)), ("anonymous-token", Some(0))] {
            let other = token(&p.ctx, level);
            got.push(p.ask_win32(label, SD, other, MODIFY, 64, true));
        }
        got.push(p.ask_win32("token-no-query", SD, narrow, MODIFY, 64, true));
        got.push(p.ask_win32("event-as-token", SD, event, MODIFY, 64, true));
        got.push(p.ask_win32("null-token", SD, 0, MODIFY, 64, true));
        let owner = alice().user.sid.to_bytes();
        p.m.write_bytes(OWNER, &owner).unwrap();
        p.m.write_bytes(ACL, &[2, 0, 8, 0, 0, 0, 0, 0]).unwrap();
        p.own(0, 0, 0, 0);
        got.push(p.ask_win32("sd-no-owner", OWN, user, MODIFY, 64, true));
        p.own(0, OWNER, 0, 0);
        got.push(p.ask_win32("sd-no-group", OWN, user, MODIFY, 64, true));
        p.own(0, OWNER, OWNER, 0);
        got.push(p.ask_win32("sd-no-dacl", OWN, user, MODIFY, 64, true));
        p.own(4, OWNER, OWNER, 0); // SE_DACL_PRESENT
        got.push(p.ask_win32("sd-null-dacl", OWN, user, MODIFY, 64, true));
        p.own(4, OWNER, OWNER, ACL);
        got.push(p.ask_win32("sd-empty-dacl", OWN, user, MODIFY, 64, true));
        got.push(p.ask_win32("sd-empty-dacl-owner-right", OWN, user, 0x2_0000, 64, true));
        for got in got {
            let label = got.split(' ').next().unwrap();
            assert_eq!(got, line(label, "win32"), "{ptr}");
        }
    }
}

/// The 64-bit runtime's heap and stack are above 4 GiB: every address is
/// read and written whole.
#[test]
fn nt_access_check_above_4_gib_reaches_its_whole_addresses() {
    const HEAP: u64 = 0x8_0000_0000;
    let ctx = context(8);
    let mut m = High::new();
    let sid = alice().user.sid;
    // Everyone may signal it.
    let sd = super::super::super::descriptor::self_relative(Some(&sid), Some(&sid), Some(&[]));
    m.write_bytes_at(HEAP, &sd).unwrap();
    m.write_bytes_at(HEAP + 0x1000, &mapping()).unwrap();
    m.write_bytes_at(HEAP + 0x2000, &[0xAA; 32]).unwrap();
    m.write_u32_at(HEAP + 0x2100, 20).unwrap();
    let user = token(&ctx, Some(2));
    // (READ_CONTROL: the owner's, whatever the DACL.)
    let args = [HEAP, u64::from(user), 0x2_0000, HEAP + 0x1000, HEAP + 0x2000, HEAP + 0x2100, HEAP + 0x2200, HEAP + 0x2300];
    let status = crate::win32::nt::call(&ctx, &mut m, "NtAccessCheck", &args).unwrap().wide.unwrap();
    assert_eq!(status, 0);
    assert_eq!(m.read_u32_at(HEAP + 0x2200), Some(0x2_0000));
    assert_eq!(m.read_u32_at(HEAP + 0x2300), Some(0));
    assert_eq!(m.read_bytes_at(HEAP + 0x2000, 8), Some(vec![0; 8]));
}
