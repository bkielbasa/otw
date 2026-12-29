//! Taking a transfer that did not end back from the xHCI controller
//! (#2872). Until the controller says the endpoint stopped, the transfer's
//! TRBs and its buffer are the controller's: it may still send from the
//! buffer, or write to it. So the endpoint is used again only once each
//! step is confirmed; otherwise it stays out of use (`xhci::Pipe::stuck`)
//! until a later try works.
//!
//! The events of the endpoint's transfers come before the completion of
//! the Stop Endpoint command (xHCI 1.2, 4.6.9): nothing late is left once
//! that came.
//!
//! Pure: tested against a pretend controller.

use super::class::UsbError;

/// The completion code of a command the endpoint's state does not allow
/// (Context State Error): a Stop of one that is not running.
const CONTEXT_STATE_ERROR: u8 = 19;

/// The commands for one endpoint, each waited for.
pub trait Commands {
    /// Stop Endpoint.
    fn stop(&mut self) -> Result<(), UsbError>;
    /// Reset Endpoint: a halted one is stopped then.
    fn reset(&mut self) -> Result<(), UsbError>;
    /// Set TR Dequeue Pointer: past every transfer it was given.
    fn move_on(&mut self) -> Result<(), UsbError>;
}

/// Whether a Stop Endpoint that gave `result` says that the endpoint does
/// not run: stopped now, or not running before (halted by an error,
/// stopped already).
pub fn not_running(result: &Result<(), UsbError>) -> bool {
    matches!(result, Ok(()) | Err(UsbError::Failed(CONTEXT_STATE_ERROR)))
}

/// Give up what an endpoint has under way: whether its ring and buffer are
/// the kernel's again, and its next transfer is the next one submitted.
pub fn take_back(commands: &mut impl Commands) -> bool {
    if !not_running(&commands.stop()) {
        return false;
    }
    // (One that halted meanwhile takes a new place only after a reset.)
    commands.move_on().is_ok() || commands.reset().is_ok() && commands.move_on().is_ok()
}

/// The same after a transfer that ended with an error, which halted the
/// endpoint as a rule.
pub fn after_error(commands: &mut impl Commands) -> bool {
    commands.reset().is_ok() && commands.move_on().is_ok() || take_back(commands)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum State {
        Running,
        Halted,
        Stopped,
    }

    /// An endpoint with a transfer under way, and how its controller
    /// misbehaves.
    struct Endpoint {
        state: State,
        /// Its next transfer is the old one.
        old: bool,
        /// The commands from this one on (counted) are not answered.
        dead_from: usize,
        asked: Vec<&'static str>,
    }

    impl Endpoint {
        fn new(state: State, dead_from: usize) -> Self {
            Self { state, old: true, dead_from, asked: Vec::new() }
        }

        fn command(&mut self, name: &'static str, allowed: bool, next: State) -> Result<(), UsbError> {
            self.asked.push(name);
            if self.asked.len() > self.dead_from {
                return Err(UsbError::Timeout);
            }
            if !allowed {
                return Err(UsbError::Failed(CONTEXT_STATE_ERROR));
            }
            self.state = next;
            Ok(())
        }
    }

    impl Commands for Endpoint {
        fn stop(&mut self) -> Result<(), UsbError> {
            self.command("stop", self.state == State::Running, State::Stopped)
        }
        fn reset(&mut self) -> Result<(), UsbError> {
            self.command("reset", self.state == State::Halted, State::Stopped)
        }
        fn move_on(&mut self) -> Result<(), UsbError> {
            self.command("move", self.state == State::Stopped, State::Stopped)?;
            self.old = false;
            Ok(())
        }
    }

    #[test]
    fn a_transfer_is_taken_back_from_an_endpoint_in_any_state() {
        for state in [State::Running, State::Halted, State::Stopped] {
            for take in [take_back, after_error] {
                let mut endpoint = Endpoint::new(state, usize::MAX);
                assert!(take(&mut endpoint), "{state:?}");
                assert_eq!((endpoint.state, endpoint.old), (State::Stopped, false));
            }
        }
    }

    #[test]
    fn it_is_never_said_to_be_back_unless_the_endpoint_stopped_and_moved_on() {
        for state in [State::Running, State::Halted, State::Stopped] {
            for dead_from in 0..6 {
                for take in [take_back, after_error] {
                    let mut endpoint = Endpoint::new(state, dead_from);
                    let back = take(&mut endpoint);
                    assert_eq!(back, endpoint.state == State::Stopped && !endpoint.old, "{state:?}, {dead_from} answered: {:?}", endpoint.asked);
                }
            }
        }
    }

    #[test]
    fn a_stop_not_answered_is_not_followed_by_anything() {
        let mut endpoint = Endpoint::new(State::Running, 0);
        assert!(!take_back(&mut endpoint));
        assert_eq!(endpoint.asked, ["stop"]);
        assert!(!not_running(&Err(UsbError::Failed(11))), "a slot that is not there");
    }
}
