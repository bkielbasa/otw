//! The worker threads that run an ARM64 process's threads on CPUs in parallel.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

struct SendBox<T>(T);
unsafe impl<T> Send for SendBox<T> {}

impl<T> SendBox<T> {
    pub(super) fn into_inner(self) -> T {
        self.0
    }
}

pub(super) fn spawn_worker(run: &Rc<RefCell<RunState<'_>>>, id: u32, entry: u32, param: u32, sp: u32, teb: u32) -> bool {
    let (process, recipe, dispatcher, thread_return) = {
        let state = run.borrow();
        let Some(recipe) = state.recipe.clone() else { return false };
        (state.process.clone(), recipe, state.dispatcher, state.thread_return)
    };
    let name = format!("{} t{id}", std::thread::current().name().unwrap_or("main"));
    let boxed = SendBox(recipe);
    let worker_process = process.clone();
    process.live_workers.fetch_add(1, Ordering::SeqCst);
    let spawned = std::thread::Builder::new().name(name).stack_size(64 << 20).spawn(move || {
        let recipe = boxed.into_inner();
        run_worker(worker_process, recipe, [id, entry, param, sp, teb, dispatcher, thread_return]);
    });
    match spawned {
        Ok(handle) => {
            process.workers.lock().unwrap_or_else(|p| p.into_inner()).push(handle);
            true
        }
        Err(_) => {
            process.live_workers.fetch_sub(1, Ordering::SeqCst);
            false
        }
    }
}

fn run_worker(process: Arc<ProcessShared>, recipe: Rc<Recipe>, [id, entry, param, sp, teb, dispatcher, thread_return]: [u32; 7]) {
    let made = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN)
        .map_err(|error| RunError::Unicorn("creating an ARM64 worker CPU", error))
        .and_then(|mut uc| {
            uc.reg_write(Reg::CPACR_EL1, CPACR_FPEN_ALL)
                .map_err(|error| RunError::Unicorn("enabling ARM64 FP/NEON", error))?;
            let slot = process
                .space
                .install_dep(&mut uc)
                .map_err(|error| RunError::Unicorn("keeping data from running", error))?;
            Ok((uc, slot))
        })
        .map(|(mut uc, slot)| {
            let cursor = process.space.attach(&mut uc);
            (uc, (cursor, slot))
        });
    // (On the processors it may run on, #2588.)
    let _here = crate::platform::affinity::enter(id);
    let hold = super::lock::Hold::new(&process.lock);
    let outcome = (|| -> Result<(), RunError> {
        let (mut uc, (cursor, denied_fetch)) = made?;
        let state = Rc::new(RefCell::new(RunState::new(process.clone())));
        process.space.register(cursor, uc.get_handle() as usize, state.borrow().flags.clone());
        {
            let mut s = state.borrow_mut();
            s.cursor = Some(cursor);
            s.denied_fetch = denied_fetch;
            s.subsystem = Some(recipe.syscalls.clone());
            s.worker = true;
            s.dispatcher = dispatcher;
            s.thread_return = thread_return;
            s.running = vec![id];
            s.recipe = Some(recipe.clone());
        }
        install_hooks(&mut uc, &state, &recipe.iat, recipe.syscalls.clone(), recipe.thunk_end)?;
        for (register, value) in [
            (Reg::X18, teb as u64),
            (Reg::SP, sp as u64),
            (Reg::X0, param as u64),
            (Reg::X29, 0),
            (Reg::X30, thread_return as u64),
        ] {
            uc.reg_write(register, value)
                .map_err(|error| RunError::Unicorn("initialising an ARM64 thread", error))?;
        }
        let handle = uc.get_handle() as usize;
        process.engines.lock().unwrap_or_else(|p| p.into_inner()).push(handle);
        // Created suspended: its registers at its start kept for
        // GetThreadContext and SetThreadContext (#642).
        let suspended = recipe.syscalls.thread_suspended(id);
        if suspended {
            let mut full = read_full(&uc);
            full.arm64_pc = entry.into();
            super::suspend::park(id, full, false);
        }
        while recipe.syscalls.thread_suspended(id) && !process.ending.load(Ordering::SeqCst) && super::terminate::code_of(id).is_none() {
            // (What other processes ask of its memory meanwhile, #1528.)
            super::emulate::serve_while_held(&mut uc, &state);
            memory::idle_wait(std::time::Duration::from_millis(5));
        }
        let mut begin: u64 = entry.into();
        if let Some(full) = suspended.then(|| super::suspend::unpark(id)).flatten() {
            let teb = process.tib_of(id).unwrap_or(0);
            let _ = write_full(&mut uc, &full, teb);
            begin = full.arm64_pc;
        }
        let result = if process.ending.load(Ordering::SeqCst) {
            Ok(())
        } else if let Some(code) = super::terminate::code_of(id) {
            // Ended by TerminateThread before it ran (#582).
            state.borrow_mut().thread_signal = Some(ThreadSignal::Exit(code));
            Ok(())
        } else {
            emulate(&mut uc, &state, begin, THREAD_STOP, 0, 0)
        };
        let signal = state.borrow_mut().thread_signal.take();
        let (exit_code, error) = {
            let s = state.borrow();
            (s.exit_code, s.error.clone())
        };
        let code = match signal {
            Some(ThreadSignal::Exit(code)) => code,
            _ => 0,
        };
        let failed = error.or_else(|| match (&result, signal, exit_code) {
            (Err(error), None, None) if !process.ending.load(Ordering::SeqCst) => Some(format!("{error:?}")),
            _ => None,
        });
        if let Some(error) = &failed {
            eprintln!("[thread] {id} failed: {error}");
        }
        if let Some(code) = exit_code.or(failed.map(|_| 0xC000_0005)) {
            process.exit_request.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert(code);
            process.ending.store(true, Ordering::SeqCst);
            process.space.interrupt();
        }
        {
            let mut memory = Arm64GuestMemory { uc: &mut uc, run: Some(&state) };
            recipe.syscalls.thread_exited(&mut memory, id, code);
        }
        process.engines.lock().unwrap_or_else(|p| p.into_inner()).retain(|&e| e != handle);
        process.space.detach(cursor);
        process.tibs().retain(|(t, _)| *t != id);
        drop(state);
        drop(uc);
        Ok(())
    })();
    if let Err(error) = outcome {
        eprintln!("[thread] {id} could not run: {error}");
    }
    drop(recipe);
    process.live_workers.fetch_sub(1, Ordering::SeqCst);
    drop(hold);
}
