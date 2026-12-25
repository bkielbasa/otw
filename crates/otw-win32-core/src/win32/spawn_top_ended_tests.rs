//! `top_program_ended`: the headless runner's process 1 ends as any
//! process does (#1786).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestMemory;

const ERROR_IO_PENDING: u32 = 997;
const ERROR_BROKEN_PIPE: u32 = 109;
const WAIT_TIMEOUT: u32 = 258;
const STATUS_PENDING: u64 = 0x103;

/// Firefox's browser as `otw-vm --run`'s process 1 (its launcher process
/// off) and its crash helper: the browser makes the helper's pipe (an
/// overlapped instance, and its own client end it keeps), hands the
/// instance to the helper and closes its copy; the helper reads on its
/// completion port. The browser ends: its end closes, and the helper's
/// read comes back ERROR_BROKEN_PIPE, how crashhelper.exe knows to end.
/// Process 1's handles stayed open after it ended, and the run waited
/// for the helper for ever.
#[test]
fn the_runners_first_program_ending_breaks_the_pipes_it_held() {
    use crate::win32::ipc::call;
    // (Process 1 stands in here as a process of no entry, as it is.)
    let browser_pid = crate::win32::tid::next_id();
    let helper_pid = crate::win32::tid::next_id();
    let (browser, mut bm) = crate::win32::nt6::testing::x64();
    browser.shared.borrow_mut().pid = browser_pid;
    let (helper, mut hm) = crate::win32::nt6::testing::x64();
    helper.shared.borrow_mut().pid = helper_pid;
    let wide = |outcome: Option<crate::win32::ApiOutcome>| outcome.map(|o| o.wide.unwrap_or(o.value as u64)).unwrap();
    let name: Vec<u8> = format!("\\\\.\\pipe\\gecko-crash-server-pipe.{browser_pid}\0").encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    bm.write_bytes(0x100, &name).unwrap();
    // PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE
    let instance = wide(call(&browser, &mut bm, "CreateNamedPipeW", &[0x100, 3 | 0x4000_0000, 6, 255, 4096, 4096, 0, 0])) as u32;
    assert_ne!(instance, u32::MAX);
    let own_end = wide(call(&browser, &mut bm, "CreateFileW", &[0x100, 0xC000_0000, 0, 0, 3, 0x4000_0000, 0])) as u32;
    assert_ne!(own_end, u32::MAX);
    let process = crate::win32::sync::open_process(&browser, helper_pid);
    assert_eq!(wide(call(&browser, &mut bm, "DuplicateHandle", &[u64::MAX, instance as u64, process as u64, 0x200, 0, 0, 2])), 1);
    let passed = bm.read_u32(0x200).unwrap();
    assert!(call(&browser, &mut bm, "CloseHandle", &[instance as u64]).is_some());
    // The helper's read waits on its port; a handle of its own to the
    // browser.
    let port = wide(call(&helper, &mut hm, "CreateIoCompletionPort", &[passed as u64, 0, 7, 0])) as u32;
    assert_ne!(port, 0);
    let to_browser = crate::win32::sync::open_process(&helper, browser_pid);
    let overlapped = 0x300;
    assert_eq!(wide(call(&helper, &mut hm, "ReadFile", &[passed as u64, 0x400, 9, 0, overlapped])), 0);
    assert_eq!(helper.shared.borrow().last_error, ERROR_IO_PENDING);
    // Nothing yet while the browser's end is open.
    assert_eq!(wide(call(&helper, &mut hm, "GetQueuedCompletionStatus", &[port as u64, 0x700, 0x708, 0x710, 0])), 0);
    assert_eq!(helper.shared.borrow().last_error, WAIT_TIMEOUT);
    assert_eq!(hm.read_u64(overlapped as u32), Some(STATUS_PENDING));
    // The browser ends (TerminateProcess of itself, exit code 0).
    top_program_ended(browser_pid, 0);
    assert_eq!(kobj::with(|k| k.processes.get(&browser_pid).and_then(|p| p.exit)), Some(0), "ended, with its exit code");
    assert!(!kobj::with(|k| k.owns(browser_pid, own_end)), "its handles closed");
    // The helper's read: done, the pipe broken, on its port.
    assert_eq!(wide(call(&helper, &mut hm, "GetQueuedCompletionStatus", &[port as u64, 0x700, 0x708, 0x710, 0])), 0);
    assert_eq!(helper.shared.borrow().last_error, ERROR_BROKEN_PIPE);
    assert_eq!((hm.read_u64(0x708), hm.read_u64(0x710)), (Some(7), Some(overlapped)), "the read's key and OVERLAPPED");
    // And its handle to the browser is signalled.
    let kernel32 = |name: &str, args: Vec<u64>, hm: &mut crate::win32::nt6::testing::Sparse| {
        use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
        SystemCalls::call(&helper, hm, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args, true), 0).map(|o| o.value).unwrap()
    };
    assert_eq!(kernel32("WaitForSingleObject", vec![to_browser as u64, 0], &mut hm), 0);
    assert_eq!(kernel32("GetExitCodeProcess", vec![to_browser as u64, 0x800], &mut hm), 1);
    assert_eq!(hm.read_u32(0x800), Some(0));
    assert!(call(&helper, &mut hm, "CloseHandle", &[passed as u64]).is_some());
}

/// The first program lent the scripted input to a program it started and
/// ended (a launcher that starts the real program and exits, #87): ended
/// as any process is, it is still the one that program descends from,
/// and the program still holds the input, so the run waits for it. (With
/// an entry of its own, process 1 was walked past to its parent, 0:
/// `otw-vm --first-only` ended with the script unplayed.)
#[test]
fn the_program_the_first_one_lent_the_input_holds_it_after_the_first_ended() {
    // (A process of no entry stands in as process 1, as above.)
    let top = crate::win32::tid::next_id();
    let child = kobj::with(|k| {
        let child = k.new_pid(top, false);
        k.script_holders.insert(child);
        child
    });
    assert!(kobj::with(|k| k.script_held_under(top)));
    top_program_ended(top, 0);
    assert_eq!(kobj::with(|k| k.processes.get(&top).and_then(|p| p.exit)), Some(0), "the first program ended");
    assert!(kobj::with(|k| k.script_held_under(top)), "the child still holds the input");
    assert_eq!(parent_of(child), Some(top), "and is still its child");
    assert_eq!(kobj::with(|k| k.descendants_running(top)), [child]);
    // The child ends: nobody holds it.
    ended_pid(child, 0, None);
    assert!(!kobj::with(|k| k.script_held_under(top)));
    kobj::with(|k| k.script_holders.remove(&child));
}

/// A started program's own basic information names the process that
/// started it (InheritedFromUniqueProcessId), as on Windows: Firefox's
/// browser opens it to know its launcher started it, and with 0 turned
/// the launcher process off for good (#1786). One no program started: 0.
#[test]
fn a_started_programs_basic_information_names_its_parent() {
    use crate::win32::nt6::testing::{call32, x86};
    let launcher = kobj::with(|k| k.new_pid(0, false));
    let browser = kobj::with(|k| k.new_pid(launcher, false));
    let (ctx, mut memory) = x86();
    let basic = |memory: &mut crate::win32::nt6::testing::Sparse| {
        memory.write_u32(0x900, 0).unwrap();
        let status = call32(&ctx, memory, "ntdll.dll", "NtQueryInformationProcess", &[u32::MAX, 0, 0x800, 24, 0x900]);
        let (id, parent) = (memory.read_u32(0x810).unwrap(), memory.read_u32(0x814).unwrap());
        (status, id, parent, memory.read_u32(0x900).unwrap())
    };
    ctx.shared.borrow_mut().pid = browser;
    assert_eq!(basic(&mut memory), (0, browser, launcher, 24));
    ctx.shared.borrow_mut().pid = launcher;
    assert_eq!(basic(&mut memory), (0, launcher, 0, 24));
    assert_eq!(parent_of(browser), Some(launcher));
}
