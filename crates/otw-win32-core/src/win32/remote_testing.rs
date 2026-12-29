//! For the tests of calls that wait in a loop of their own (#1545):
//! another process asks something of the one that waits.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use ::std::sync::mpsc::{channel, Receiver, TryRecvError};

use super::*;

/// What another process asked, and whether it was answered.
pub struct Asked(Receiver<bool>);

impl Asked {
    /// Whether it was answered: None while the asker still waits, which
    /// it does for `PATIENCE` at most.
    pub fn answered(&self) -> Option<bool> {
        match self.0.try_recv() {
            Ok(answered) => Some(answered),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => panic!("the asker ended without saying"),
        }
    }

    /// As `answered`, waiting for it.
    pub fn wait(self) -> bool {
        self.0.recv().expect("the asker says")
    }
}

/// Another process asks process `pid` (made one that can be asked) for its
/// PEB. The request waits to be served when this returns. The asker does
/// not wake the process a second time.
pub fn ask_from_another(pid: u32) -> Asked {
    open(pid);
    let (say, asked) = channel();
    ::std::thread::spawn(move || {
        only_first_wake_on_this_thread();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().pid = crate::win32::tid::next_id();
        let reply = ask(&ctx, &mut crate::win32::nt6::testing::Sparse::new(4), pid, Request::Peb);
        let _ = say.send(reply.is_some());
    });
    while !board().channels.get(&pid).is_some_and(|c| !c.requests.is_empty()) {
        ::std::thread::yield_now();
    }
    Asked(asked)
}

/// A process no other test uses, for `ctx`: its id.
pub fn a_process(ctx: &ApiContext) -> u32 {
    let pid = crate::win32::tid::next_id();
    ctx.shared.borrow_mut().pid = pid;
    pid
}
