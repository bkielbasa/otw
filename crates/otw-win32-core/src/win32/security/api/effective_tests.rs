//! GetEffectiveRightsFromAcl replayed from Windows (#2831,
//! `bufanim2831.c`), a 32-bit program's calls and a 64-bit one's with
//! its ACL, TRUSTEE, name, SID and out above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::acl::{self, Ace};
use super::test_support::alice;
use super::{build_trustee, Sid};
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../testdata/effrights2831-windows.txt");
/// Where the call's blocks go: a 32-bit program's, a 64-bit one's.
const LOW: u64 = 0x2_0000;
const HIGH: u64 = 0x8_0000_0000;
const UNWRITTEN: u32 = 0xCCCC_CCCC;

/// Who is asked about.
enum Who {
    Sid(Sid),
    Name(String),
}

/// A program of `x64` run by Alice, an administrator or not.
fn program(x64: bool, admin: bool) -> ApiContext {
    let ctx = ApiContext::default();
    let mut token = alice(true);
    token.user.admin = admin;
    ctx.shared.borrow_mut().x64 = x64;
    ctx.shared.borrow_mut().token = token;
    ctx
}

fn sid(text: &str) -> Sid {
    if text == "USER" {
        alice(true).user.sid
    } else {
        Sid::parse(text).expect("a SID")
    }
}

/// The ACL of `kind:flags:mask:SID` entries.
fn acl_of(entries: &str) -> Vec<u8> {
    let aces: Vec<Ace> = entries
        .split_whitespace()
        .map(|entry| {
            let parts: Vec<&str> = entry.splitn(4, ':').collect();
            let flags = u8::from_str_radix(parts[1], 16).unwrap();
            let mask = u32::from_str_radix(parts[2], 16).unwrap();
            Ace::new(u8::from(parts[0] == "D"), flags, mask, sid(parts[3]))
        })
        .collect();
    acl::build(&aces)
}

/// A call's blocks, and what may be changed in them before the call.
struct Call {
    acl: Vec<u8>,
    who: Who,
    wide: bool,
    /// A TRUSTEE_FORM other than the name's own.
    form: Option<u32>,
    no_acl: bool,
}

impl Call {
    fn new(entries: &str, who: Who) -> Self {
        Self { acl: acl_of(entries), who, wide: true, form: None, no_acl: false }
    }

    /// (the error, the mask).
    fn ask(&self, ctx: &ApiContext) -> (u32, u32) {
        let x64 = ctx.shared.borrow().x64;
        let ptr: u32 = if x64 { 8 } else { 4 };
        let base = if x64 { HIGH } else { LOW };
        let (acl_at, trustee, named, out) = (base + 0x100, base + 0x800, base + 0x900, base + 0xA00);
        let mut m = High::new();
        m.write_bytes_at(acl_at, &self.acl).unwrap();
        let (form, name) = match &self.who {
            Who::Sid(sid) => {
                m.write_bytes_at(named, &sid.to_bytes()).unwrap();
                (0, named)
            }
            Who::Name(text) => {
                let bytes: Vec<u8> = if self.wide {
                    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
                } else {
                    text.bytes().chain([0]).collect()
                };
                m.write_bytes_at(named, &bytes).unwrap();
                (1, named)
            }
        };
        build_trustee(&mut m, trustee, ptr, self.form.unwrap_or(form), name);
        m.write_u32_at(out, UNWRITTEN).unwrap();
        let export = if self.wide { "GetEffectiveRightsFromAclW" } else { "GetEffectiveRightsFromAclA" };
        let args = Args::new(vec![if self.no_acl { 0 } else { acl_at }, trustee, out], x64);
        let outcome = SystemCalls::call(ctx, &mut m, "ADVAPI32.dll", &ImportName::ByName(export.into()), &args, 0).expect("handled");
        let low: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
        assert!(low.is_empty(), "written at the low halves: {low:x?}");
        (outcome.value, m.read_u32_at(out).unwrap())
    }
}

fn answer(result: (u32, u32)) -> String {
    format!("error={} mask={:08x}", result.0, result.1)
}

/// Every "sid" and "name" line, and every trustee by SID one entry pairs
/// (a right only for the lines kept).
#[test]
fn effective_rights_are_windows() {
    const WHO: [&str; 13] = ["USER", "S-1-1-0", "S-1-5-11", "S-1-5-32-544", "S-1-5-32-545", "S-1-5-18", "S-1-5-19", "S-1-5-32-546",
        "S-1-5-7", "S-1-5-4", "S-1-5-21-1-2-3-4444", "S-1-3-0", "S-1-3-4"];
    const IN: [&str; 11] = ["S-1-1-0", "S-1-5-11", "S-1-5-32-544", "S-1-5-32-545", "S-1-5-4", "S-1-5-2", "S-1-2-0", "S-1-5-15",
        "S-1-5-113", "S-1-3-0", "S-1-3-4"];
    let lines: Vec<&str> = WINDOWS.lines().filter(|l| l.starts_with("sid ") || l.starts_with("name ")).collect();
    assert_eq!(lines.len(), 76);
    for x64 in [false, true] {
        for line in &lines {
            let (asked, expected) = line.split_once("] ").unwrap();
            let (asked, entries) = asked.split_once(" acl [").unwrap();
            let (kind, who) = asked.split_once(' ').unwrap();
            // (The runner's account was an administrator, the ordinary
            // one not.)
            let ctx = program(x64, who != "<ordinary>");
            let who = match (kind, who) {
                ("sid", text) => Who::Sid(sid(text)),
                (_, "<user>" | "<ordinary>") => Who::Name("Alice".into()),
                (_, name) => Who::Name(name.into()),
            };
            assert_eq!(answer(Call::new(entries, who).ask(&ctx)), expected, "x64={x64} {line}");
        }
        let ctx = program(x64, true);
        for who in WHO {
            for entry in IN {
                let entries = format!("A:0:1:{entry}");
                let asked = format!("sid {who} acl [{entries}] ");
                let expected = lines.iter().find_map(|l| l.strip_prefix(asked.as_str())).unwrap_or("error=0 mask=00000000");
                assert_eq!(answer(Call::new(&entries, Who::Sid(sid(who))).ask(&ctx)), expected, "x64={x64} {asked}");
            }
        }
    }
}

/// The argument lines: no ACL, a revision not looked at, forms that are
/// read as a SID, no SID, and the A name's export.
#[test]
fn effective_rights_of_unusual_arguments_are_windows() {
    let expected = |name: &str| WINDOWS.lines().find_map(|l| l.strip_prefix(name)).unwrap().trim_start().to_string();
    for x64 in [false, true] {
        let ctx = program(x64, true);
        let user = || Call::new("A:0:5:USER", Who::Sid(sid("USER")));
        let mut call = user();
        call.no_acl = true;
        assert_eq!(answer(call.ask(&ctx)), expected("null-acl "));
        let mut call = user();
        call.acl[0] = 9;
        assert_eq!(answer(call.ask(&ctx)), expected("bad-revision "));
        for (name, form) in [("bad-form ", 2), ("form-9 ", 9)] {
            let mut call = user();
            call.form = Some(form);
            assert_eq!(answer(call.ask(&ctx)), expected(name), "{name}");
        }
        // No SID: the TRUSTEE's name is 0.
        let mut m = High::new();
        let base = if x64 { HIGH } else { LOW };
        build_trustee(&mut m, base, if x64 { 8 } else { 4 }, 0, 0);
        m.write_u32_at(base + 0x100, UNWRITTEN).unwrap();
        let args = Args::new(vec![0, base, base + 0x100], x64);
        let outcome = SystemCalls::call(&ctx, &mut m, "ADVAPI32.dll", &ImportName::ByName("GetEffectiveRightsFromAclW".into()), &args, 0).unwrap();
        assert_eq!(answer((outcome.value, m.read_u32_at(base + 0x100).unwrap())), expected("null-sid "));
        let mut call = user();
        call.wide = false;
        assert_eq!(answer(call.ask(&ctx)), expected("ansi-sid "));
        let mut call = Call::new("A:0:5:S-1-1-0", Who::Name("Everyone".into()));
        call.wide = false;
        assert_eq!(answer(call.ask(&ctx)), expected("ansi-name "));
    }
}
