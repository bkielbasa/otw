use otw_win32_core::win32::kobj;
// Every KERNEL32 call that takes a handle first answers for a handle
// that is none of its kind (INVALID_HANDLE_VALUE, NULL, a closed handle,
// a file, an event) in a 32-bit and a 64-bit process: a call that is not
// answered ends the program ("API dispatch failed", #1851; the pipe
// process calls, the mailslot calls and GetPriorityClass since #1853).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use otw_win32_core::kernel::syscall::{Args, SystemCalls};
use otw_win32_core::win32::nt6::testing::Sparse;

const NAME: u32 = 0x1_0000;
const INVALID: u32 = u32::MAX;

/// The calls, with how many arguments they take; all but the first 0.
const CALLS: &[(&str, usize)] = &[
    ("PeekNamedPipe", 6),
    ("ConnectNamedPipe", 2),
    ("DisconnectNamedPipe", 1),
    ("TransactNamedPipe", 7),
    ("GetNamedPipeInfo", 5),
    ("GetNamedPipeHandleStateW", 7),
    ("GetNamedPipeHandleStateA", 7),
    ("SetNamedPipeHandleState", 4),
    ("ReadFile", 5),
    ("WriteFile", 5),
    ("GetFileType", 1),
    ("GetFileSize", 2),
    ("GetFileSizeEx", 2),
    ("FlushFileBuffers", 1),
    ("SetFilePointer", 4),
    ("SetFilePointerEx", 5),
    ("SetEndOfFile", 1),
    ("GetFileTime", 4),
    ("SetFileTime", 4),
    ("GetFileInformationByHandle", 2),
    ("GetFileInformationByHandleEx", 4),
    ("SetFileInformationByHandle", 4),
    ("GetFinalPathNameByHandleW", 4),
    ("LockFile", 5),
    ("LockFileEx", 6),
    ("UnlockFile", 5),
    ("UnlockFileEx", 5),
    ("DeviceIoControl", 8),
    ("GetOverlappedResult", 4),
    ("CancelIo", 1),
    ("CancelIoEx", 2),
    ("SetEvent", 1),
    ("ResetEvent", 1),
    ("PulseEvent", 1),
    ("ReleaseMutex", 1),
    ("ReleaseSemaphore", 3),
    ("WaitForSingleObject", 2),
    ("WaitForSingleObjectEx", 3),
    ("SetWaitableTimer", 6),
    ("CancelWaitableTimer", 1),
    ("GetHandleInformation", 2),
    ("SetHandleInformation", 3),
    ("GetExitCodeProcess", 2),
    ("GetExitCodeThread", 2),
    ("ResumeThread", 1),
    ("SuspendThread", 1),
    ("GetProcessId", 1),
    ("GetThreadId", 1),
    ("GetThreadPriority", 1),
    ("SetThreadPriority", 2),
    ("GetProcessTimes", 5),
    ("GetThreadTimes", 5),
    ("MapViewOfFile", 5),
    ("CreateFileMappingW", 6),
    ("GetQueuedCompletionStatus", 5),
    ("PostQueuedCompletionStatus", 4),
    ("FindNextFileW", 2),
    ("FindClose", 1),
    ("FindNextChangeNotification", 1),
    ("FindCloseChangeNotification", 1),
    ("ReadDirectoryChangesW", 8),
    ("GetConsoleMode", 2),
    ("SetConsoleMode", 2),
    ("GetNumberOfConsoleInputEvents", 2),
    ("FlushConsoleInputBuffer", 1),
    ("GetConsoleScreenBufferInfo", 2),
    // (#1853)
    ("GetNamedPipeClientProcessId", 2),
    ("GetNamedPipeServerProcessId", 2),
    ("GetNamedPipeClientSessionId", 2),
    ("GetNamedPipeServerSessionId", 2),
    ("GetMailslotInfo", 5),
    ("SetMailslotInfo", 2),
    ("GetPriorityClass", 1),
    ("CloseHandle", 1),
];

/// The calls not answered, as `name(kind)`.
fn unanswered(x64: bool) -> Vec<String> {
    let _drive = otw_win32_core::win32::crt::TestDir::drive(if x64 { "bad1851w" } else { "bad1851n" });
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    ctx.shared.borrow_mut().pid = kobj::with(|k| k.new_pid(0, false));
    let mut m = Sparse::new(if x64 { 8 } else { 4 });
    let call = |ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]| {
        let import = otw_win32_core::kernel::pe::ImportName::ByName(name.into());
        let args = if x64 { Args::new(args.iter().map(|&a| if a == INVALID { u64::MAX } else { u64::from(a) }).collect(), true) } else { Args::narrow(args) };
        SystemCalls::call(ctx, m, "KERNEL32.dll", &import, &args, 0).map(|o| o.wide.map_or(o.value, |w| w as u32))
    };
    m.write_bytes(NAME, b"C:\\bad1851.tmp\0").unwrap();
    let mut bad = Vec::new();
    for (name, count) in CALLS {
        for kind in ["invalid", "null", "closed", "file", "event"] {
            let handle = match kind {
                "invalid" => INVALID,
                "null" => 0,
                "closed" => {
                    let event = call(&ctx, &mut m, "CreateEventA", &[0, 1, 0, 0]).unwrap();
                    call(&ctx, &mut m, "CloseHandle", &[event]);
                    event
                }
                "file" => call(&ctx, &mut m, "CreateFileA", &[NAME, 0xC000_0000, 3, 0, 4, 0, 0]).unwrap(),
                _ => call(&ctx, &mut m, "CreateEventA", &[0, 1, 0, 0]).unwrap(),
            };
            let mut args = vec![0; *count];
            args[0] = handle;
            let answered = ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| call(&ctx, &mut m, name, &args).is_some()));
            if !matches!(answered, Ok(true)) {
                bad.push(format!("{name}({kind}{})", if answered.is_err() { " panicked" } else { "" }));
            }
            if matches!(kind, "file" | "event") && *name != "CloseHandle" {
                call(&ctx, &mut m, "CloseHandle", &[handle]);
            }
        }
    }
    bad
}

#[test]
fn every_handle_call_answers_for_a_handle_of_another_kind_32() {
    assert_eq!(unanswered(false), Vec::<String>::new());
}

#[test]
fn every_handle_call_answers_for_a_handle_of_another_kind_64() {
    assert_eq!(unanswered(true), Vec::<String>::new());
}
