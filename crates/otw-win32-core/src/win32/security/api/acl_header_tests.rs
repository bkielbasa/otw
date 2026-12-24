//! Which ACL headers a file's DACL may be set with, as Windows Server 2025
//! answered (`scripts/windows-oracle/acl1876.c`, run 51532650365): the
//! high-level calls take any header up to revision 4 and make an empty
//! ACL of one that does not hold together; SetFileSecurity takes only a
//! valid one (#1876).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::test_support::*;
use super::*;

const WINDOWS: &str = include_str!("../testdata/acl1876-windows.txt");

const PATH: u32 = 0x3000;
const ACL_AT: u32 = 0x6000;
const DESCRIPTOR: u32 = 0x6800;
const SHOWN: u32 = 0x1004;
const HANDLE: u32 = 0x123;

/// `name=value` of a probe line.
fn field(line: &str, name: &str) -> u32 {
    let value = line.split(&format!(" {name}=")).nth(1).unwrap().split(' ').next().unwrap();
    if name == "info" { u32::from_str_radix(value, 16).unwrap() } else { value.parse().unwrap() }
}

/// The file's DACL as the probe shows it: (entries, inherited, protected).
fn shown(m: &mut Sparse, call: &dyn Fn(&mut Sparse, &str, &[u32]) -> u32) -> (usize, usize, bool) {
    assert_eq!(call(m, "GetNamedSecurityInfoW", &[PATH, SE_FILE_OBJECT, 4, 0, 0, 0, 0, SHOWN]), 0);
    let block = m.read_u32(SHOWN).unwrap();
    let sddl = descriptor::to_sddl(&m.read_bytes(block, 4096).unwrap(), 4).unwrap();
    (sddl.matches('(').count(), sddl.matches(";ID;").count(), sddl.starts_with("D:P"))
}

#[test]
fn a_dacl_header_is_taken_as_on_windows() {
    let drive = crate::win32::crt::TestDir::drive("acl-header-1876");
    std::fs::create_dir_all(drive.join("Otw1876")).unwrap();
    std::fs::write(drive.join("Otw1876/x.exe"), b"x").unwrap();
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().token = alice(false);
    ctx.shared.borrow_mut().file_paths.insert(HANDLE, b"C:\\Otw1876\\x.exe".to_vec());
    let mut m = Sparse::default();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
    wide_at(&mut m, PATH, "C:\\Otw1876\\x.exe");
    let mut lines = 0;
    for line in WINDOWS.lines().filter(|line| line.starts_with("Set")) {
        let name = line.split(' ').next().unwrap();
        let (asked, answer) = line.split_once(" -> ").unwrap();
        let answer = format!(" {answer}");
        let given = |name: &str| field(asked, name);
        let read = |name: &str| field(&answer, name);
        // Back to what it inherits.
        m.write_bytes(ACL_AT, &[2, 0, 8, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[PATH, SE_FILE_OBJECT, 0x2000_0004, 0, 0, ACL_AT, 0]), 0);
        let mut header = vec![given("rev") as u8, given("sbz1") as u8];
        header.extend_from_slice(&(given("size") as u16).to_le_bytes());
        header.extend_from_slice(&(given("count") as u16).to_le_bytes());
        header.extend_from_slice(&[0; 58]);
        m.write_bytes(ACL_AT, &header).unwrap();
        let info = given("info");
        let error = match name {
            "SetNamedSecurityInfoW" => call(&mut m, name, &[PATH, SE_FILE_OBJECT, info, 0, 0, ACL_AT, 0]),
            "SetSecurityInfo" => call(&mut m, name, &[HANDLE, SE_FILE_OBJECT, info, 0, 0, ACL_AT, 0]),
            _ => {
                // An absolute descriptor (32-bit layout): SE_DACL_PRESENT,
                // SE_DACL_AUTO_INHERIT_REQ for the probe's 0x10000.
                let control: u16 = 4 | if info != 0 { 0x100 } else { 0 };
                let mut descriptor = vec![1, 0];
                descriptor.extend_from_slice(&control.to_le_bytes());
                descriptor.extend_from_slice(&[0; 12]);
                descriptor.extend_from_slice(&ACL_AT.to_le_bytes());
                m.write_bytes(DESCRIPTOR, &descriptor).unwrap();
                if call(&mut m, name, &[PATH, 4, DESCRIPTOR]) == 1 { 0 } else { ctx.shared.borrow().last_error }
            }
        };
        assert_eq!(error, read("err"), "{line}");
        // What the high-level calls left (the low-level one's showing is
        // `object_tests`').
        if name != "SetFileSecurityW" {
            let (entries, inherited, protected) = shown(&mut m, &call);
            assert_eq!(protected, read("protected") == 1, "{line}");
            assert_eq!(entries == 0, read("count") == 0, "{line}: entries");
            assert_eq!(inherited == entries, read("inherited") == read("count"), "{line}: inherited");
        }
        lines += 1;
    }
    assert_eq!(lines, 104);
    super::super::object_acl::forget_tree(&super::super::object_acl::file("C:\\Otw1876\\x.exe").unwrap());
}
