//! The last error of an I/O call that is made again after its thread came
//! off the CPU in it (#2968): what the program made the call with, not
//! what the first try left. qBittorrent's network thread (Asio) sets the
//! last error to 0, calls GetQueuedCompletionStatus and reads GetLastError
//! after a TRUE: OTW's 258 there made a finished receive a failed one.

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::sync::limit_testing::{back_on_the_cpu, hold_clocks, Worker};
use crate::win32::ApiContext;

const OUT: u64 = 0x1840;
const INFINITE: u64 = 0xFFFF_FFFF;
const WAIT_TIMEOUT: u32 = 258;

/// A process of each width, with a completion port.
struct Process {
    ctx: ApiContext,
    worker: Worker,
    x64: bool,
    pid: u32,
    port: u64,
}

impl Process {
    fn each() -> impl Iterator<Item = Process> {
        hold_clocks();
        [false, true].into_iter().map(|x64| {
            let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
            let ctx = ApiContext::default();
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.x64 = x64;
                shared.pid = pid;
            }
            let mut process = Process { ctx, worker: Worker::new(if x64 { 8 } else { 4 }), x64, pid, port: 0 };
            process.port = process.call("CreateIoCompletionPort", &[u64::from(u32::MAX), 0, 0, 0]);
            assert_ne!(process.port, 0);
            process
        })
    }

    /// The program's call of KERNEL32's `name`.
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.worker, "KERNEL32.dll", &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn set_last_error(&mut self, error: u32) {
        self.call("SetLastError", &[u64::from(error)]);
    }

    fn last_error(&mut self) -> u32 {
        self.call("GetLastError", &[]) as u32
    }

    /// GetQueuedCompletionStatus with the time limit `ms`.
    fn get(&mut self, ms: u64) -> u64 {
        self.call("GetQueuedCompletionStatus", &[self.port, OUT, OUT + 8, OUT + 16, ms])
    }

    /// Another thread's packet of `bytes` (what a receive that ended
    /// queues).
    fn post(&mut self, bytes: u64) {
        let args = [self.port, bytes, 9, 0x5000];
        assert_eq!(crate::win32::nt::call(&self.ctx, &mut self.worker, "PostQueuedCompletionStatus", &args).map(|o| o.value), Some(1));
    }

    fn bytes(&mut self) -> u32 {
        crate::win32::GuestMemory::read_u32(&mut self.worker, OUT as u32).unwrap()
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        crate::win32::kobj::with(|k| k.end(self.pid, 0));
    }
}

#[test]
fn a_packet_that_came_while_the_thread_waited_for_it_leaves_the_last_error_as_the_call_found_it() {
    for mut process in Process::each() {
        for before in [0, 0xdead] {
            process.set_last_error(before);
            process.get(INFINITE);
            assert!(process.worker.is_off(), "no packet yet: the thread waits off the CPU");
            process.post(138);
            back_on_the_cpu(&process.ctx, &mut process.worker);
            // The call made again takes the packet.
            assert_eq!(process.get(INFINITE), 1);
            assert!(!process.worker.is_off());
            assert_eq!(process.bytes(), 138);
            assert_eq!(process.last_error(), before, "x64 {}: GetLastError after a TRUE", process.x64);
        }
    }
}

#[test]
fn a_packet_that_was_there_leaves_the_last_error_as_it_was() {
    for mut process in Process::each() {
        process.post(7);
        process.set_last_error(5);
        assert_eq!(process.get(INFINITE), 1);
        assert_eq!((process.bytes(), process.last_error()), (7, 5));
    }
}

#[test]
fn the_wait_for_a_packet_that_runs_out_of_time_says_so() {
    for mut process in Process::each() {
        process.set_last_error(0);
        process.get(50);
        assert!(process.worker.is_off());
        back_on_the_cpu(&process.ctx, &mut process.worker);
        assert_eq!(process.get(50), 0);
        assert_eq!(process.last_error(), WAIT_TIMEOUT);
    }
}

/// What a call was made with is that call's alone: the next one, made
/// after another last error, keeps its own.
#[test]
fn the_next_call_keeps_its_own_last_error() {
    for mut process in Process::each() {
        process.set_last_error(0);
        process.get(INFINITE);
        process.post(1);
        back_on_the_cpu(&process.ctx, &mut process.worker);
        assert_eq!(process.get(INFINITE), 1);
        // The same call again, off the CPU and back.
        process.set_last_error(87);
        process.get(INFINITE);
        assert!(process.worker.is_off());
        process.post(2);
        back_on_the_cpu(&process.ctx, &mut process.worker);
        assert_eq!(process.get(INFINITE), 1);
        assert_eq!((process.bytes(), process.last_error()), (2, 87));
        // And one that never waits.
        process.post(3);
        process.set_last_error(6);
        assert_eq!(process.get(INFINITE), 1);
        assert_eq!((process.bytes(), process.last_error()), (3, 6));
    }
}

/// A thread that came off the CPU in a call and never made it again (its
/// wait given up) leaves nothing to a later call of the same name.
#[test]
fn a_call_never_made_again_leaves_nothing_behind() {
    use crate::win32::overlapped_error::{made_with, waits_on};
    let ctx = ApiContext::default();
    let mut shared = ctx.shared.borrow_mut();
    // (Not off the CPU: nothing is kept.)
    assert!(!waits_on(&mut shared, 2, "GetQueuedCompletionStatus", 0));
    assert_eq!(made_with(&mut shared, 2, "GetQueuedCompletionStatus", 258), 258);
}
