//! An ARM64 process as the runner drives it: made, resumed and dropped.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub struct Process<'a> {
    pub(super) uc: Unicorn<'a, ()>,
    pub(super) state: Rc<RefCell<RunState<'a>>>,
    pub(super) code_trace: Rc<RefCell<VecDeque<String>>>,
    pub(super) trace_code: bool,
    pub(super) entry: u32,
    pub(super) started: bool,
}

impl Drop for Process<'_> {
    fn drop(&mut self) {
        let process = self.state.borrow().process.clone();
        // Threads still parked on host stacks of their own (a process
        // dropped while it runs) leave them first (#489).
        {
            let _hold = super::lock::Hold::new(&process.lock);
            drain_strands(&mut self.uc, &self.state);
        }
        let subsystem = self.state.borrow().subsystem.clone();
        if let Some(subsystem) = subsystem {
            // With the lock: the other threads still run (#936).
            super::syscall::tell_ended(&process.lock, &*subsystem);
        }
        process.end();
        let _hold = super::lock::Hold::new(&process.lock);
        if let Some(cursor) = self.state.borrow().cursor {
            process.space.detach(cursor);
        }
    }
}

impl<'a> Process<'a> {
    pub fn new(
        image: &Image,
        syscalls: Rc<dyn SystemCalls>,
        pump: Option<Box<dyn FnMut(bool) + 'a>>,
        can_yield: bool,
    ) -> Result<Self, RunError> {
        let process = build(image, syscalls, pump)?;
        process.state.borrow_mut().can_yield = can_yield;
        Ok(process)
    }

    pub fn resume(&mut self) -> Result<Option<RunResult>, RunError> {
        let lock = self.state.borrow().process.lock.clone();
        let _hold = super::lock::Hold::new(&lock);
        // (On the processors its first thread may run on, #2588.)
        let _here = crate::platform::affinity::enter(self.state.borrow().process.first_thread());
        if !self.started {
            if let Some(exit_code) = self.state.borrow().exit_code {
                return Ok(Some(RunResult { exit_code, api_calls: 0 }));
            }
        }
        let begin = if self.started {
            let pc = self.uc.reg_read(Reg::PC).unwrap_or(0);
            if pc == u64::from(YIELD_ADDRESS) {
                u64::from(self.state.borrow().yield_pc)
            } else {
                pc
            }
        } else {
            self.started = true;
            u64::from(self.entry)
        };
        self.state.borrow_mut().yielded = false;
        let state = self.state.clone();
        let uc = &mut self.uc;
        let mut emulation = emulate(
            uc,
            &state,
            begin,
            YIELD_ADDRESS,
            TIMEOUT_SECONDS * SECOND_SCALE,
            MAX_INSTRUCTIONS,
        );
        loop {
            let resume = {
                let mut run = state.borrow_mut();
                if run.error.is_some() || run.exit_code.is_some() || run.yielded {
                    None
                } else {
                    run.resume.take()
                }
            };
            let Some(resume) = resume else { break };
            if let Err(error) = apply_resume_full(uc, &state, &resume) {
                return Err(RunError::Unicorn("resuming after an ARM64 exception", error));
            }
            emulation = emulate(
                uc,
                &state,
                resume.eip.into(),
                YIELD_ADDRESS,
                TIMEOUT_SECONDS * SECOND_SCALE,
                MAX_INSTRUCTIONS,
            );
        }

        // The process ends unless it only yielded: its threads' host
        // stacks end with it, here, while everything they use is whole.
        let ended = {
            let state = state.borrow();
            state.error.is_some() || state.exit_code.is_some() || !state.yielded
        };
        if ended {
            drain_strands(uc, &state);
        }
        let state = state.borrow();
        if let Some(error) = &state.error {
            return Err(RunError::Guest(error.clone()));
        }
        if state.yielded && state.exit_code.is_none() {
            return Ok(None);
        }
        if let Err(error) = emulation {
            if self.trace_code {
                eprintln!("last instructions before ARM64 guest emulation error:");
                for line in self.code_trace.borrow().iter() {
                    eprintln!("{line}");
                }
            }
            return Err(RunError::Unicorn("emulating ARM64 guest code", error));
        }

        let exit_code = if let Some(exit_code) = state.exit_code {
            exit_code
        } else {
            let pc = uc.reg_read(Reg::PC).unwrap_or(0);
            eprintln!("ARM64 guest stopped without calling ExitProcess (pc={pc:#010x})");
            return Err(RunError::NoExit);
        };
        Ok(Some(RunResult {
            exit_code,
            api_calls: state.api_calls,
        }))
    }
}

pub fn run_arm64<'a>(
    image: &Image,
    syscalls: Rc<dyn SystemCalls>,
    pump: Option<Box<dyn FnMut(bool) + 'a>>,
) -> Result<RunResult, RunError> {
    let mut process = Process::new(image, syscalls, pump, false)?;
    loop {
        if let Some(result) = process.resume()? {
            return Ok(result);
        }
    }
}
