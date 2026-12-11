//! Ending only the program when a block made for it cannot be had (#349).
//!
//! The bare-metal kernel is built with `panic = "abort"` on a stable
//! toolchain, for UEFI targets whose prebuilt `core` cannot unwind: a
//! panic cannot be caught at the system-call boundary. So when the heap
//! cannot give a block that a program's call asked for, the kernel's panic
//! handler, on the stack of the task serving the call, decides here
//! whether it may give up that task for good (the program ends, every
//! other program and the desktop go on) or must stop the whole OS (the
//! blue screen, as before).
//!
//! Giving the task up skips every destructor below it: what it held stays
//! held. That is acceptable only for what belonged to the program alone
//! (its lock, its state, its address space: given up with it, see
//! `lock::BigLock::abandon`), never for what other programs share. So the
//! task must hold no kernel-wide lock (the kernel counts them per task),
//! must not be in an interrupt handler, and must not have stopped while
//! already giving up a program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// What the kernel knows where it stopped (its panic handler).
#[derive(Clone, Copy, Debug)]
pub struct Stopped<'a> {
    /// The panic's message.
    pub message: &'a str,
    /// Whether the task serves a program's call (`sched::current_call`).
    pub serving_call: bool,
    /// The process the task runs a thread of (0: the kernel's own work,
    /// the desktop).
    pub pid: u32,
    /// Kernel-wide locks the task holds (the scheduler's, the heap's
    /// excepted: never held where a block is refused).
    pub locks_held: u32,
    /// Whether interrupts were on (off: an interrupt handler, or a spell
    /// that must not be cut short).
    pub interrupts_on: bool,
    /// Whether the task stopped while giving up a program already.
    pub containing: bool,
}

/// What to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// End only the program: a block of `bytes` could not be had.
    EndProgram { bytes: usize },
    /// Stop the kernel (the blue screen), for this reason (logged).
    StopKernel(&'static str),
}

/// The size of the block whose allocation failed, from the panic's
/// message (`alloc`'s own: "memory allocation of N bytes failed"); None
/// for any other panic.
pub fn allocation_failed(message: &str) -> Option<usize> {
    let rest = message.strip_prefix("memory allocation of ")?;
    let bytes = rest.strip_suffix(" bytes failed")?;
    bytes.parse().ok()
}

/// Whether the kernel may end only the program (see the module's text).
pub fn verdict(stopped: &Stopped<'_>) -> Verdict {
    let Some(bytes) = allocation_failed(stopped.message) else {
        // A bug (an index out of range, a borrow taken twice): the state
        // it left may be anyone's.
        return Verdict::StopKernel("not a block that could not be had");
    };
    if stopped.containing {
        return Verdict::StopKernel("stopped again while ending a program");
    }
    if !stopped.serving_call || stopped.pid == 0 {
        return Verdict::StopKernel("not in a program's call");
    }
    if !stopped.interrupts_on {
        return Verdict::StopKernel("interrupts off");
    }
    if stopped.locks_held != 0 {
        return Verdict::StopKernel("a lock other programs need is held");
    }
    Verdict::EndProgram { bytes }
}

/// Why the program ended, for its log line and the desktop's notice:
/// `call` names the import being served (`iat::stopped_during`'s form).
pub fn reason(bytes: usize, call: &str) -> String {
    format!("out of memory in {call}: a block of {} could not be had", amount(bytes))
}

/// A byte count as people read it (MiB, GiB above a few of them).
fn amount(bytes: usize) -> String {
    const MIB: usize = 1 << 20;
    const GIB: usize = 1 << 30;
    if bytes >= 4 * GIB {
        format!("{} GiB", bytes / GIB)
    } else if bytes >= 4 * MIB {
        format!("{} MiB", bytes / MIB)
    } else {
        format!("{bytes} bytes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint() -> Stopped<'static> {
        // #336: Paint's CreateDIBSection asked for 8,570,923,464 bytes.
        Stopped {
            message: "memory allocation of 8570923464 bytes failed",
            serving_call: true,
            pid: 0x1c,
            locks_held: 0,
            interrupts_on: true,
            containing: false,
        }
    }

    #[test]
    fn the_allocation_failure_message_names_the_size() {
        assert_eq!(allocation_failed("memory allocation of 8570923464 bytes failed"), Some(8_570_923_464));
        assert_eq!(allocation_failed("memory allocation of 0 bytes failed"), Some(0));
        assert_eq!(allocation_failed("already borrowed: BorrowMutError"), None);
        assert_eq!(allocation_failed("memory allocation of many bytes failed"), None);
        assert_eq!(allocation_failed("index out of bounds: the len is 3 but the index is 8570923464"), None);
    }

    #[test]
    fn a_block_a_programs_call_could_not_have_ends_only_the_program() {
        assert_eq!(verdict(&paint()), Verdict::EndProgram { bytes: 8_570_923_464 });
    }

    #[test]
    fn the_kernel_stops_when_ending_the_program_is_not_safe() {
        let other_panic = Stopped { message: "already borrowed: BorrowMutError", ..paint() };
        assert!(matches!(verdict(&other_panic), Verdict::StopKernel(_)));
        // The desktop's own work, or the kernel's.
        assert!(matches!(verdict(&Stopped { serving_call: false, ..paint() }), Verdict::StopKernel(_)));
        assert!(matches!(verdict(&Stopped { pid: 0, ..paint() }), Verdict::StopKernel(_)));
        // The process table, the file system: other programs need them.
        assert!(matches!(verdict(&Stopped { locks_held: 1, ..paint() }), Verdict::StopKernel(_)));
        assert!(matches!(verdict(&Stopped { interrupts_on: false, ..paint() }), Verdict::StopKernel(_)));
        // Out of memory again while giving the program up.
        assert!(matches!(verdict(&Stopped { containing: true, ..paint() }), Verdict::StopKernel(_)));
    }

    #[test]
    fn the_reason_names_the_call_and_the_size() {
        assert_eq!(
            reason(8_570_923_464, "GDI32.dll!CreateDIBSection"),
            "out of memory in GDI32.dll!CreateDIBSection: a block of 7 GiB could not be had"
        );
        assert_eq!(reason(100 << 20, "x!y"), "out of memory in x!y: a block of 100 MiB could not be had");
        assert_eq!(reason(4096, "x!y"), "out of memory in x!y: a block of 4096 bytes could not be had");
    }
}
