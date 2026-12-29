//! A process on the engine: created, resumed and dropped.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Run a program to completion.
pub fn run<'a>(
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

/// A loaded program with its own CPU. [`Process::resume`] runs it until it
/// exits or, when yielding is enabled, until it waits for messages with
/// nothing to do; the next `resume` continues where it stopped.
pub struct Process<'a>(ProcessBackend<'a>);

enum ProcessBackend<'a> {
    X86(X86Process<'a>),
    Arm64(super::cpu_arm64::Process<'a>),
}

pub(super) struct X86Process<'a> {
    pub(super) uc: Unicorn<'a, ()>,
    pub(super) state: Rc<RefCell<RunState<'a>>>,
    pub(super) code_trace: Rc<RefCell<VecDeque<String>>>,
    pub(super) trace_code: bool,
    pub(super) entry: u64,
    pub(super) started: bool,
}

impl Drop for X86Process<'_> {
    fn drop(&mut self) {
        let process = self.state.borrow().process.clone();
        // Threads still parked on host stacks of their own (a process
        // dropped while it runs) leave them first (#489).
        {
            let _hold = super::lock::Hold::new(&process.lock);
            drain_strands(&mut self.uc, &self.state);
        }
        // The subsystem tells what it noticed (`SystemCalls::ended`).
        let subsystem = self.state.borrow().subsystem.clone();
        if let Some(subsystem) = subsystem {
            // With the lock: the other threads still run (#936).
            super::syscall::tell_ended(&process.lock, &*subsystem);
        }
        // The other threads stop; the space forgets this CPU; the host
        // thread gives up the process's lock.
        process.end();
        let _hold = super::lock::Hold::new(&process.lock);
        if let Some(cursor) = self.state.borrow().cursor {
            process.space.detach(cursor);
        }
    }
}

impl<'a> Process<'a> {
    /// Map the program, install the API hooks and run DLL initialisation.
    pub fn new(
        image: &Image,
        syscalls: Rc<dyn SystemCalls>,
        pump: Option<Box<dyn FnMut(bool) + 'a>>,
        can_yield: bool,
    ) -> Result<Self, RunError> {
        if image.main().is_arm64() {
            return super::cpu_arm64::Process::new(image, syscalls, pump, can_yield)
                .map(|p| Self(ProcessBackend::Arm64(p)));
        }
        let process = build(image, syscalls, pump)?;
        process.state.borrow_mut().can_yield = can_yield;
        Ok(Self(ProcessBackend::X86(process)))
    }

    /// Run until the program exits (`Some`) or yields (`None`).
    pub fn resume(&mut self) -> Result<Option<RunResult>, RunError> {
        match &mut self.0 {
            ProcessBackend::X86(process) => process.resume(),
            ProcessBackend::Arm64(process) => process.resume(),
        }
    }
}

impl<'a> X86Process<'a> {
    pub(super) fn resume(&mut self) -> Result<Option<RunResult>, RunError> {
        // In the system for this process (the lock is given up while its
        // guest code runs).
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
            let pc = program_counter(&self.uc, self.state.borrow().x64);
            if pc == YIELD_ADDRESS as u64 {
                self.state.borrow().yield_eip.into()
            } else {
                pc
            }
        } else {
            self.started = true;
            self.entry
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
        // An exception handled in the main program's frames stops emulation
        // from inside a callback; continue at the handler's target.
        loop {
            let resume = {
                let mut run = state.borrow_mut();
                if run.error.is_some() || run.exit_code.is_some() || run.yielded {
                    None
                } else {
                    run.resume.take()
                }
            };
            let Some(resume) = resume else {
                break;
            };
            if let Err(error) = apply_resume_full(uc, &state, &resume) {
                return Err(RunError::Unicorn("resuming after an exception", error));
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
                eprintln!("last instructions before guest emulation error:");
                for line in self.code_trace.borrow().iter() {
                    eprintln!("{line}");
                }
            }
            if std::env::var_os("OTW_TRACE_FAULTS").is_some() {
                let rip = self.uc.pc_read().unwrap_or(0);
                let mut bytes = [0u8; 16];
                let _ = self.uc.mem_read(rip, &mut bytes);
                eprintln!("[eh] {error:?} at {rip:#x}: {bytes:02x?}");
            }
            return Err(RunError::Unicorn("emulating guest code", error));
        }

        let exit_code = if let Some(exit_code) = state.exit_code {
            exit_code
        } else {
            let eip = uc.reg_read(Reg::EIP).unwrap_or(0);
            if self.trace_code {
                eprintln!("last instructions before guest returned without ExitProcess (eip={eip:#010x}):");
                for line in self.code_trace.borrow().iter() {
                    eprintln!("{line}");
                }
            }
            eprintln!("guest stopped without calling ExitProcess (eip={eip:#010x})");
            return Err(RunError::NoExit);
        };
        Ok(Some(RunResult {
            exit_code,
            api_calls: state.api_calls,
        }))
    }
}
