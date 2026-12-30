//! When the kept security descriptors' changes are written (#3047): not
//! by the function that makes one, once for all that wait as the call
//! ends, owners with the next write or a flush; counted, not timed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::acl::{self, Ace, ACCESS_ALLOWED};
use super::kept::WRITES;
use super::kept_writer::{flush, settle};
use super::object_acl::{self, file};
use super::sid::Sid;
use super::token::Token;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{Calls, Sparse};
use crate::win32::{ApiContext, GuestMemory};

fn admins() -> Sid {
    Sid::parse("S-1-5-32-544").unwrap()
}

fn admins_only() -> Vec<u8> {
    acl::build(&[Ace::new(ACCESS_ALLOWED, 3, 0x1F_01FF, admins())])
}

/// (Journal writes, whole tables) this thread made since `since`.
fn writes(since: (u32, u32, u64)) -> (u32, u32) {
    let now = WRITES.with(core::cell::Cell::get);
    (now.0 - since.0, now.1 - since.1)
}

fn journal(drive: &std::path::Path) -> String {
    std::fs::read_to_string(drive.join("WINDOWS/system32/config/DESCRIPTORS.LOG")).unwrap_or_default()
}

#[test]
fn changes_touch_no_disk_and_go_in_one_write_as_the_call_ends() {
    let drive = crate::win32::crt::TestDir::drive("kept-writer-3047");
    let start = WRITES.with(core::cell::Cell::get);
    let path = |n: u32| file(&format!(r"C:\ProgramData\Otw3047\file{n}.bin")).unwrap();
    for n in 0..200 {
        object_acl::set(path(n), Some(&admins_only()), n % 2 == 0).unwrap();
    }
    // In force at once, nothing written.
    assert_eq!(object_acl::dacl(&path(199)), Some(Some(admins_only())));
    assert!(object_acl::protected(&path(0)) && !object_acl::protected(&path(1)));
    assert_eq!(writes(start), (0, 0));
    assert!(!drive.join("WINDOWS/system32/config/DESCRIPTORS.LOG").exists());
    // The call ends: one write for the 200.
    settle();
    assert_eq!(writes(start), (1, 0));
    assert_eq!(journal(&drive).lines().count(), 200);
    assert!(!drive.join("WINDOWS/system32/config/DESCRIPTORS").exists(), "no whole table for them");
    // Nothing waits: a call that changed nothing writes nothing.
    settle();
    flush();
    assert_eq!(writes(start), (1, 0));
    // Owners alone wait for the next write, a flush or the exit.
    for n in 0..50 {
        object_acl::set_owner(path(n), admins());
    }
    settle();
    assert_eq!(writes(start), (1, 0));
    assert_eq!(object_acl::owner(&path(7)), Some(admins()));
    flush();
    assert_eq!(writes(start), (2, 0));
    assert_eq!(journal(&drive).lines().count(), 250);
    // A rename and a delete: with the change that follows them in one
    // write, and right after a restart.
    object_acl::set_owner(path(300), admins());
    object_acl::moved(&path(0), &path(400), false);
    object_acl::forget_tree(&path(1));
    settle();
    assert_eq!(writes(start), (3, 0));
    object_acl::restart();
    assert_eq!(writes(start), (3, 0), "nothing waited");
    assert_eq!(object_acl::dacl(&path(400)), Some(Some(admins_only())));
    assert!(object_acl::protected(&path(400)));
    assert_eq!(object_acl::owner(&path(400)), Some(admins()), "its owner went with it");
    assert_eq!(object_acl::dacl(&path(0)), None);
    assert_eq!(object_acl::dacl(&path(1)), None);
    assert_eq!(object_acl::owner(&path(1)), None);
    assert_eq!(object_acl::owner(&path(300)), Some(admins()));
    assert_eq!(object_acl::dacl(&path(199)), Some(Some(admins_only())));
    assert_eq!(object_acl::owner(&path(49)), Some(admins()));
    object_acl::forget_tree(&file(r"C:\ProgramData\Otw3047").unwrap());
    object_acl::restart();
    assert_eq!(object_acl::dacl(&path(199)), None);
}

#[test]
fn a_drive_that_is_gone_keeps_what_is_in_memory_and_is_not_written() {
    let drive = crate::win32::crt::TestDir::drive("kept-writer-gone-3047");
    let start = WRITES.with(core::cell::Cell::get);
    let object = file(r"C:\ProgramData\Otw3047Gone").unwrap();
    object_acl::set(object.clone(), Some(&admins_only()), true).unwrap();
    std::fs::remove_dir_all(&*drive).unwrap();
    settle();
    flush();
    assert_eq!(writes(start), (0, 0));
    assert_eq!(object_acl::dacl(&object), Some(Some(admins_only())));
    object_acl::forget(&object);
    object_acl::restart();
}

/// A program's calls, as its threads make them (`ApiContext::call`).
struct Program {
    ctx: ApiContext,
    m: Calls,
}

impl Program {
    fn new() -> Self {
        let ctx = ApiContext::default();
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.needs_nt = true;
            shared.pid = pid;
            shared.token = Token::user("Alice", Sid::parse("S-1-5-21-7-8-9-1000").unwrap(), true, "C:\\Users\\Alice", true);
        }
        let mut m = Calls::new(Sparse::new(4));
        crate::win32::nt::thread_info_tests::image(&mut m);
        Self { ctx, m }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u32 {
        let import = ImportName::ByName(name.into());
        self.ctx.call(&mut self.m, dll, &import, &Args::from_wide(args, false), 0).unwrap_or_else(|| panic!("{dll}!{name}")).value
    }
}

#[test]
fn a_list_a_call_set_is_on_the_drive_when_the_call_answers() {
    const PATH: u32 = 0x3000;
    const ACL_AT: u32 = 0x6000;
    let drive = crate::win32::crt::TestDir::drive("kept-writer-call-3047");
    std::fs::create_dir_all(drive.join("ProgramData/Otw3047Call")).unwrap();
    let mut program = Program::new();
    let wide: Vec<u8> = r"C:\ProgramData\Otw3047Call".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    program.m.write_bytes(PATH, &wide).unwrap();
    program.m.write_bytes(ACL_AT, &admins_only()).unwrap();
    let start = WRITES.with(core::cell::Cell::get);
    // SetNamedSecurityInfoW(path, SE_FILE_OBJECT, PROTECTED_DACL | DACL, 0, 0, acl, 0)
    let args = [u64::from(PATH), 1, 0x8000_0004, 0, 0, u64::from(ACL_AT), 0];
    assert_eq!(program.call("ADVAPI32.dll", "SetNamedSecurityInfoW", &args), 0);
    // Nothing asked for it: the call's end wrote it, once.
    assert_eq!(writes(start), (1, 0));
    let text = journal(&drive);
    assert!(text.lines().any(|line| line.contains("\tdacl\tF\t1") && line.contains("\tC:\tPROGRAMDATA\tOTW3047CALL\t")), "{text}");
    // A call that changes no list writes nothing.
    let _ = program.call("KERNEL32.dll", "GetLastError", &[]);
    assert_eq!(writes(start), (1, 0));
    // FlushFileBuffers takes what waits (an owner) with it.
    let name = b"C:\\ProgramData\\Otw3047Call\\data.bin\0";
    program.m.write_bytes(0x3800, name).unwrap();
    // CreateFileA(name, GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0, 0)
    let handle = program.call("KERNEL32.dll", "CreateFileA", &[0x3800, 0x4000_0000, 0, 0, 2, 0, 0]);
    assert_ne!(handle, u32::MAX);
    let before = WRITES.with(core::cell::Cell::get);
    object_acl::set_owner(file(r"C:\ProgramData\Otw3047Call\other.bin").unwrap(), admins());
    let _ = program.call("KERNEL32.dll", "GetLastError", &[]);
    assert_eq!(writes(before), (0, 0), "an owner waits");
    assert_eq!(program.call("KERNEL32.dll", "FlushFileBuffers", &[u64::from(handle)]), 1);
    assert_eq!(writes(before), (1, 0));
    assert!(journal(&drive).contains("\towner\tF\tS-1-5-32-544\tC:\tPROGRAMDATA\tOTW3047CALL\tOTHER.BIN\t"));
    assert_eq!(program.call("KERNEL32.dll", "CloseHandle", &[u64::from(handle)]), 1);
    crate::win32::security::handles::process_ended(program.ctx.shared.borrow().pid);
    object_acl::forget_tree(&file(r"C:\ProgramData\Otw3047Call").unwrap());
    object_acl::restart();
}
