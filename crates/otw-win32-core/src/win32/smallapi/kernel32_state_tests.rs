//! What KERNEL32 keeps of SetSearchPathMode, SetDllDirectory,
//! SetThreadErrorMode and the priority boost calls, against Windows'
//! answers to `api1941.c` (testdata/api1941-windows.txt), as a 32-bit and
//! a 64-bit program make the calls.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, field, fill, lines, put, quoted, shown, Sparse};
use crate::win32::GuestMemory;

const K32: &str = "KERNEL32.dll";
const BUF: u32 = 0x2000;
const PATH: u32 = 0x1000;
const OUT: u32 = 0x1800;
const PROCESS: u32 = u32::MAX;
const THREAD: u32 = u32::MAX - 1;

fn error(ctx: &crate::win32::ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

#[test]
fn search_path_mode_takes_one_of_enable_or_disable_until_made_permanent() {
    let calls = lines("SetSearchPathMode ");
    assert_eq!(calls.len(), 10);
    for (ctx, mut m) in both() {
        for line in &calls {
            let mode = u32::from_str_radix(line.split(' ').nth(1).unwrap(), 16).unwrap();
            ctx.shared.borrow_mut().last_error = 0xDEAD;
            assert_eq!(api(&ctx, &mut m, K32, "SetSearchPathMode", &[mode]).to_string(), field(line, "ret"), "{line}");
            assert_eq!(error(&ctx).to_string(), field(line, "err"), "{line}");
        }
    }
}

#[test]
fn dll_directory_reads_back_as_windows_gives_it() {
    let calls = lines("GetDllDirectory");
    assert_eq!(calls.len(), 10);
    for (ctx, mut m) in both() {
        for line in &calls {
            let words: Vec<&str> = line.split(' ').collect();
            let (name, set, size) = (words[0], words[1], words[2].parse::<u32>().unwrap());
            let wide = name.ends_with('W');
            match set {
                "unset" => {}
                "empty" => {
                    put(&mut m, PATH, "", true);
                    assert_eq!(api(&ctx, &mut m, K32, "SetDllDirectoryW", &[PATH]), 1);
                }
                _ => {
                    put(&mut m, PATH, "C:\\abc", true);
                    assert_eq!(api(&ctx, &mut m, K32, "SetDllDirectoryW", &[PATH]), 1);
                }
            }
            let count = quoted(line, "out").replace("\\u0000", "0").replace("\\\\", "\\").len();
            fill(&mut m, BUF, count, wide);
            ctx.shared.borrow_mut().last_error = 0xDEAD;
            assert_eq!(api(&ctx, &mut m, K32, name, &[size, BUF]).to_string(), field(line, "ret"), "{line}");
            assert_eq!(error(&ctx).to_string(), field(line, "err"), "{line}");
            assert_eq!(shown(&mut m, BUF, count, wide), quoted(line, "out"), "{line}");
        }
        // NULL undoes it.
        assert_eq!(api(&ctx, &mut m, K32, "SetDllDirectoryA", &[0]), 1);
        assert_eq!(api(&ctx, &mut m, K32, "GetDllDirectoryW", &[0, 0]), 1);
    }
}

#[test]
fn a_threads_error_mode_is_its_own() {
    for (ctx, mut m) in both() {
        assert_eq!(api(&ctx, &mut m, K32, "GetThreadErrorMode", &[]), 0, "first");
        assert_eq!(api(&ctx, &mut m, K32, "SetThreadErrorMode", &[3, OUT]), 1);
        assert_eq!(m.read_u32(OUT), Some(0), "the old mode");
        assert_eq!(api(&ctx, &mut m, K32, "GetThreadErrorMode", &[]), 3);
        // SEM_NOALIGNMENTFAULTEXCEPT is not a thread's.
        assert_eq!(api(&ctx, &mut m, K32, "SetThreadErrorMode", &[4, OUT]), 0);
        assert_eq!(api(&ctx, &mut m, K32, "GetThreadErrorMode", &[]), 3);
        assert_eq!(api(&ctx, &mut m, K32, "SetThreadErrorMode", &[0x8001, 0]), 1);
        assert_eq!(api(&ctx, &mut m, K32, "GetThreadErrorMode", &[]), 0x8001);
    }
    assert!(lines("SetThreadErrorMode 3 old=0; GetThreadErrorMode -> 3").len() == 1);
    assert!(lines("SetThreadErrorMode 4 -> 0").len() == 1);
}

#[test]
fn priority_boost_is_the_processes_unless_the_thread_says_otherwise() {
    let disabled = |line: &str| field(line, "disabled").parse::<u32>().unwrap();
    let windows: Vec<u32> = lines("GetProcessPriorityBoost").iter().chain(&lines("after ")).chain(&lines("GetThreadPriorityBoost")).map(|l| disabled(l)).collect();
    assert_eq!(windows, [0, 1, 0, 0, 1]);
    for (ctx, mut m) in both() {
        let read = |m: &mut Sparse, name: &str, handle: u32| {
            let _ = m.write_u32(OUT, 77);
            assert_eq!(api(&ctx, m, K32, name, &[handle, OUT]), 1, "{name}");
            m.read_u32(OUT).unwrap()
        };
        assert_eq!(read(&mut m, "GetProcessPriorityBoost", PROCESS), 0);
        assert_eq!(api(&ctx, &mut m, K32, "SetProcessPriorityBoost", &[PROCESS, 1]), 1);
        assert_eq!(read(&mut m, "GetProcessPriorityBoost", PROCESS), 1);
        assert_eq!(read(&mut m, "GetThreadPriorityBoost", THREAD), 1, "the process's");
        assert_eq!(api(&ctx, &mut m, K32, "SetThreadPriorityBoost", &[THREAD, 0]), 1);
        assert_eq!(read(&mut m, "GetThreadPriorityBoost", THREAD), 0, "the thread's own");
        assert_eq!(api(&ctx, &mut m, K32, "SetProcessPriorityBoost", &[PROCESS, 0]), 1);
        assert_eq!(api(&ctx, &mut m, K32, "SetProcessPriorityBoost", &[PROCESS, 5]), 1);
        assert_eq!(read(&mut m, "GetProcessPriorityBoost", PROCESS), 1, "any nonzero");
        assert_eq!(read(&mut m, "GetThreadPriorityBoost", THREAD), 1, "the process's again");
        assert_eq!(api(&ctx, &mut m, K32, "GetProcessPriorityBoost", &[0x1234, OUT]), 0, "no such handle");
        assert_eq!(error(&ctx), 6);
    }
}
