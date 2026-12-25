//! RegConnectRegistry and the hive files (#2162) against Windows' answers
//! (`reg2162.c` `conn`, `save`; `testdata/reg2162-windows.txt`), through
//! a 64-bit program's ADVAPI32 imports with its names and outs above
//! 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemoryAt};

const WINDOWS: &str = include_str!("../testdata/reg2162-windows.txt");
const HEAP: u64 = 0x8_0000_0000;
const STACK: u64 = 0x6_0000_0000;
const HKLM: u64 = 0x8000_0002;
const UNTOUCHED: u64 = 0x77;

fn measured(prefix: &str) -> &'static str {
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix)).unwrap_or_else(|| panic!("{prefix} measured"))
}

struct Program {
    ctx: ApiContext,
    m: High,
    root: std::path::PathBuf,
}

impl Program {
    fn new(tag: &str) -> Self {
        let root = crate::win32::crt::TestDir::drive(&format!("registry-{tag}")).kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        std::fs::create_dir_all(root.join("Users").join("U2162")).unwrap();
        let token = super::super::testing::user(2162, false);
        super::super::set_current_user(&token.hkcu());
        // (The user's hive, made at logon.)
        super::super::ensure_user_hive(&token.hkcu().join("\\"));
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = true;
            shared.token = token;
        }
        Self { ctx, m: High::new(), root }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "ADVAPI32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn wide(&mut self, at: u64, text: &str) -> u64 {
        let units: Vec<u16> = text.encode_utf16().collect();
        crate::win32::unicode::write_wide_at(&mut self.m, at, &units, true);
        at
    }

    /// RegConnectRegistryW(machine, root, &key) as `reg2162.c`'s
    /// `conn_one` prints it.
    fn connect(&mut self, machine: Option<&str>, root: u64, root_name: &str) -> String {
        let machine = machine.map_or(0, |m| self.wide(HEAP + 0x100, m));
        let out = STACK + 0x10;
        self.m.write_u64_at(out, UNTOUCHED).unwrap();
        let status = self.call("RegConnectRegistryW", &[machine, root, out]);
        let mut line = format!("{root_name} ret={status}");
        let key = self.m.read_u64_at(out).unwrap();
        if status == 0 {
            line += &format!(" same={}", if key == root { "yes" } else { "no" });
            let software = self.wide(HEAP + 0x200, "SOFTWARE");
            let sub = STACK + 0x20;
            let opened = self.call("RegOpenKeyExW", &[key, software, 0, 0x2_0019, sub]);
            if opened == 0 {
                let sub = self.m.read_u64_at(sub).unwrap();
                self.call("RegCloseKey", &[sub]);
            }
            line += &format!(" open={}", u32::from(opened != 0));
            line += &format!(" close={}", self.call("RegCloseKey", &[key]));
        } else {
            line += &format!(" out={}", if key == UNTOUCHED { "untouched" } else if key == 0 { "null" } else { "set" });
        }
        line
    }
}

#[test]
fn this_machine_is_no_name_the_empty_one_or_its_own() {
    for name in [None, Some(""), Some("OTW-PC"), Some("otw-pc"), Some("\\\\OTW-PC")] {
        assert!(is_this_machine(name, "OTW-PC"), "{name:?}");
    }
    for name in [Some("\\\\other"), Some("OTW-PC2"), Some("\\OTW-PC")] {
        assert!(!is_this_machine(name, "OTW-PC"), "{name:?}");
    }
}

#[test]
fn reg_connect_registry_opens_this_machines_roots_and_refuses_others() {
    let mut p = Program::new("conn2162");
    // (The user's Software, as every user has one.)
    let software = p.wide(HEAP + 0x300, "Software");
    assert_eq!(p.call("RegCreateKeyExW", &[0x8000_0001, software, 0, 0, 0, 0xF_003F, 0, STACK + 0x40, 0]), 0);
    let made = p.m.read_u64_at(STACK + 0x40).unwrap();
    p.call("RegCloseKey", &[made]);
    let own = crate::win32::netcfg::computer_name();
    let slashed = format!("\\\\{own}");
    // (HKU has no SOFTWARE key: `open=1` there as on Windows.)
    let cases: [(&str, Option<&str>, u64, &str); 10] = [
        ("null", None, HKLM, "HKLM"),
        ("null", None, 0x8000_0003, "HKU"),
        ("null", None, 0x8000_0001, "HKCU"),
        ("null", None, 0x8000_0000, "HKCR"),
        ("null", None, 0x8000_0005, "HKCC"),
        ("empty", Some(""), HKLM, "HKLM"),
        ("empty", Some(""), 0x8000_0001, "HKCU"),
        ("NAME", Some(&own), HKLM, "HKLM"),
        ("\\\\NAME", Some(&slashed), HKLM, "HKLM"),
        ("\\\\NAME", Some(&slashed), 0x8000_0003, "HKU"),
    ];
    for (tag, machine, root, root_name) in cases {
        let ours = p.connect(machine, root, root_name);
        let theirs = format!("{root_name} {}", measured(&format!("conn {tag} {root_name} ")));
        // (Whether HKCR and HKCC have a SOFTWARE key is the tree's, not
        // the connection's: only the handle is compared there.)
        let without_open = |line: &str| line.split(' ').filter(|f| !f.starts_with("open=")).collect::<Vec<_>>().join(" ");
        if matches!(root_name, "HKCR" | "HKCC") {
            assert_eq!(without_open(&ours), without_open(&theirs), "{tag} {root_name}");
        } else {
            assert_eq!(ours, theirs, "{tag} {root_name}");
        }
    }
    // HKEY_PERFORMANCE_DATA: itself (no SOFTWARE under it on Windows; OTW
    // has none either).
    assert!(p.connect(None, 0x8000_0004, "HKPD").starts_with("HKPD ret=0 same=yes"));
    assert!(measured("conn null HKPD ").starts_with("ret=0 same=yes"));
    // A key that is no root, and another machine: the out left alone.
    assert_eq!(p.connect(None, 0x1234, "bogus"), format!("bogus {}", measured("conn null bogus ")));
    assert_eq!(p.connect(Some("\\\\otw-no-such-machine-2162"), HKLM, "HKLM"), format!("HKLM {}", measured("conn absent HKLM ")));
}

#[test]
fn saving_and_loading_hives_want_privileges_the_process_has_not_enabled() {
    let mut p = Program::new("save2162");
    assert_eq!(measured("save privilege 0 enabled="), "0");
    let software = p.wide(HEAP + 0x100, "Software");
    let key = STACK + 0x10;
    assert_eq!(p.call("RegCreateKeyExW", &[0x8000_0001, software, 0, 0, 0, 0xF_003F, 0, key, 0]), 0);
    let key = p.m.read_u64_at(key).unwrap();
    let file = p.wide(HEAP + 0x200, "C:\\Users\\U2162\\otw2162.hiv");
    let host = p.root.join("Users").join("U2162").join("otw2162.hiv");
    let _ = std::fs::remove_file(&host);
    // A new file: made, empty; the privilege missing.
    assert_eq!(p.call("RegSaveKeyW", &[key, file, 0]).to_string(), measured("save new ret="));
    assert_eq!(std::fs::metadata(&host).map(|m| m.len()).ok(), Some(0));
    assert_eq!(measured("save new-exists="), "1 size=0");
    // Then it is there.
    assert_eq!(p.call("RegSaveKeyW", &[key, file, 0]).to_string(), measured("save existing ret="));
    assert_eq!(p.call("RegSaveKeyExW", &[key, file, 0, 2]).to_string(), measured("save ex ret="));
    assert_eq!(p.call("RegSaveKeyW", &[0x1234, file, 0]).to_string(), measured("save badkey ret="));
    assert_eq!(p.call("RegSaveKeyW", &[key, 0, 0]).to_string(), measured("save nullfile ret="));
    // A bad key and a new file: the file made all the same.
    std::fs::remove_file(&host).unwrap();
    assert_eq!(p.call("RegSaveKeyW", &[0x1234, file, 0]).to_string(), measured("save badkey-first ret="));
    assert!(host.exists() && measured("save badkey-first-exists=") == "1");
    std::fs::remove_file(&host).unwrap();
    let ansi = HEAP + 0x300;
    p.m.write_bytes_at(ansi, b"C:\\Users\\U2162\\otw2162-a.hiv\0").unwrap();
    assert_eq!(p.call("RegSaveKeyA", &[key, ansi, 0]).to_string(), measured("save ansi ret="));
    assert!(p.root.join("Users").join("U2162").join("otw2162-a.hiv").exists());
    // RegLoadKey and RegUnLoadKey.
    let sub = p.wide(HEAP + 0x400, "otw2162");
    let hku = 0x8000_0003;
    for (tag, args) in [
        ("hku", [hku, sub, file]),
        ("hklm", [HKLM, sub, file]),
        ("missing", [hku, sub, p.wide(HEAP + 0x500, "C:\\nothing.hiv")]),
        ("nullfile", [hku, sub, 0]),
        ("nullsub", [hku, 0, file]),
        ("badkey", [0x1234, sub, file]),
    ] {
        assert_eq!(p.call("RegLoadKeyW", &args).to_string(), measured(&format!("load {tag} ret=")), "{tag}");
    }
    assert_eq!(p.call("RegLoadKeyA", &[hku, ansi, ansi]).to_string(), measured("load ansi ret="));
    for (tag, args) in [("hku", [hku, sub]), ("hkcu", [0x8000_0001, sub]), ("nullsub", [hku, 0])] {
        assert_eq!(p.call("RegUnLoadKeyW", &args).to_string(), measured(&format!("unload {tag} ret=")), "{tag}");
    }
    p.call("RegCloseKey", &[key]);
}
