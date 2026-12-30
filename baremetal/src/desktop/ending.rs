//! Shutting down, restarting and logging off from the desktop: what asks
//! for it (the shell's menu and Ctrl+Alt+Del screen, a program's
//! ExitWindowsEx, the power button), the programs asked first and ended
//! (`otw_vm::win32::endsession`, its messages delivered across processes),
//! the screens the user sees meanwhile, then `crate::power` (a log off
//! returns to the log-on screen instead).

use alloc::string::String;
use alloc::vec::Vec;

use otw_vm::acpi::Event;
use otw_vm::shell::power::{Choice, Ending, Holding, Screen};
use otw_vm::win32::endsession::{asked, EndSession, Holdup, Messenger, Program, Progress};
use otw_vm::win32::power::{self as win32_power, Action};
use otw_vm::win32::{kobj, procs, xmsg};

use super::{Desktop, RUNNING};
use crate::{apic, log};

/// A session ending.
pub struct Flow {
    ending: Ending,
    session: EndSession,
    /// The programs that hold it up, as last shown.
    shown: Option<Vec<(u32, String, Holdup)>>,
    /// When the programs were ended (the machine goes off once they are
    /// gone, or a while after).
    ended_at: Option<u64>,
    /// The services told to shut down then (SERVICE_CONTROL_SHUTDOWN),
    /// and when their processes were ended (once they stopped, or after
    /// WaitToKillServiceTimeout).
    services: Vec<(String, u64)>,
    services_ended_at: Option<u64>,
}

/// A shutdown a program asked for with a delay: when it is due.
pub struct Delayed {
    ending: Ending,
    force: bool,
    due_us: u64,
}

/// The session's messages, to other processes' windows.
struct Desk;

impl Messenger for Desk {
    fn send(&mut self, pid: u32, hwnd: u32, message: u32, wparam: u32, lparam: u32) -> u64 {
        let message = xmsg::Message { id: 0, high: (0, 0), from: 0, thread: 0, hwnd, message, wparam, lparam, wide: false, kind: xmsg::Kind::Sent, data: None };
        xmsg::deliver_to(pid, message)
    }

    fn answer(&mut self, id: u64) -> Option<u32> {
        // (A window that went before it answered has not said no, #3054.)
        xmsg::take_answer(id).map(|reply| asked::answer(&reply))
    }

    fn abandon(&mut self, pid: u32, id: u64) {
        xmsg::abandon(pid, id);
    }

    fn console_event(&mut self, pid: u32, event: u32) -> bool {
        let raised = otw_vm::win32::console::raise_to(pid, event);
        if raised {
            log!("OTW kernel: ctrl event {event} to process {pid:#x}");
        }
        raised
    }

    fn alive(&mut self, pid: u32) -> bool {
        kobj::with(|k| k.processes.get(&pid).is_some_and(|p| p.exit.is_none() && !p.terminated))
    }

    fn asking(&mut self, pid: u32, hwnd: u32) -> bool {
        procs::window_takes_messages(pid, hwnd, procs::now())
    }

    fn now_ms(&mut self) -> u64 {
        apic::now_us() / 1000
    }
}

/// The programs running, with the windows of theirs that are asked
/// (`endsession::asked`: the top-level ones no window owns, not the
/// message-only ones, the topmost first, #3054); with `only` (a log off),
/// just those of that user.
fn programs(only: Option<&otw_vm::win32::security::Token>) -> Vec<Program> {
    // Services are not the session's: the service control manager shuts
    // them down after it (`services::shutdown_begin`).
    let services = otw_vm::win32::services::service_pids();
    let running = RUNNING.lock().unwrap();
    let mut out: Vec<Program> = Vec::new();
    // Those that keep their locks (#563).
    let mut busy: Vec<u32> = Vec::new();
    for r in &running.0 {
        // (Not a program given up: its state is no one's to look at.)
        if r.lock.abandoned() || only.is_some_and(|user| r.user != user.user.sid) || services.contains(&r.pid) {
            continue;
        }
        if out.iter().any(|p| p.pid == r.pid) {
            continue;
        }
        let windows = match super::look_state(r, super::Look::Other) {
            Some(shared) => asked::of_process(&shared.gui.windows),
            None => {
                busy.push(r.pid);
                Vec::new()
            }
        };
        out.push(Program { pid: r.pid, name: r.name.clone(), windows });
    }
    drop(running);
    // Of one that keeps its lock, the windows the other processes know.
    for program in out.iter_mut().filter(|p| busy.contains(&p.pid)) {
        program.windows = kobj::with(|k| k.top_levels_of(program.pid));
    }
    out
}

fn end_processes(pids: &[u32]) {
    kobj::with(|k| {
        for pid in pids {
            if let Some(process) = k.processes.get_mut(pid) {
                process.terminated = true;
            }
            k.end(*pid, 0);
        }
    });
    kobj::notify();
}

impl Desktop {
    /// Each step: start an ending when asked, and carry one on.
    pub(super) fn power_step(&mut self) {
        if self.ending.is_none() {
            if let Some((ending, force, force_if_hung)) = self.wanted_ending() {
                self.start_ending(ending, force, force_if_hung);
            }
        }
        let Some(flow) = &mut self.ending else { return };
        if let Some(at) = flow.ended_at {
            // The programs were ended; the services told to shut down get
            // WaitToKillServiceTimeout to stop, then their processes end
            // too.
            let now = apic::now_us();
            let at = match flow.services_ended_at {
                Some(at) => at,
                None => {
                    let waited = now - at > otw_vm::win32::services::shutdown_wait_ms() * 1000;
                    if !otw_vm::win32::services::shutdown_done(&flow.services) && !waited {
                        return;
                    }
                    let left = otw_vm::win32::services::service_pids();
                    log!("OTW kernel: services {}; ending {} service processes", if waited { "did not all stop in time" } else { "stopped" }, left.len());
                    end_processes(&left);
                    flow.services_ended_at = Some(now);
                    now
                }
            };
            // Off once they are gone (or after a few seconds in any case).
            let gone = RUNNING.lock().unwrap().0.is_empty();
            if gone || now - at > 3_000_000 {
                match flow.ending {
                    Ending::Restart => crate::power::restart(),
                    _ => crate::power::power_off(),
                }
            }
            return;
        }
        let choice = self.shell.take_power_choice();
        let flow = self.ending.as_mut().unwrap();
        if let Some(choice @ (Choice::Force | Choice::Cancel)) = choice {
            // The screen goes back to "Logging off...": programs that
            // hold the session up after this are shown again, even the
            // same ones.
            flow.shown = None;
            match choice {
                Choice::Force => flow.session.force(&mut Desk),
                _ => flow.session.cancel(&mut Desk),
            }
        }
        match flow.session.step(&mut Desk) {
            Progress::Asking => {}
            Progress::Blocked(holding) => {
                if flow.shown.as_ref() != Some(&holding) {
                    for (pid, name, why) in &holding {
                        log!("OTW kernel: {name} (process {pid:#x}) holds the session up: {why:?}");
                    }
                    let programs = holding.iter().map(|(_, name, why)| (name.clone(), if *why == Holdup::Refused { Holding::Refused } else { Holding::NotResponding })).collect();
                    let ending = flow.ending;
                    flow.shown = Some(holding);
                    self.shell.show_power(Some(Screen::blocked(ending, programs)));
                    self.dirty = true;
                }
            }
            Progress::Ending => {
                let screen = Screen::Ending { ending: flow.ending, programs: 0 };
                if self.shell.power_screen() != Some(&screen) {
                    self.shell.show_power(Some(screen));
                    self.dirty = true;
                }
            }
            Progress::Cancelled => {
                log!("OTW kernel: the session goes on");
                self.ending = None;
                self.shell.show_power(None);
                self.background_stale = true;
                self.dirty = true;
            }
            Progress::Finished(pids) => {
                log!("OTW kernel: the session ended: ending {} programs", pids.len());
                end_processes(&pids);
                if flow.ending == Ending::LogOff {
                    // The machine stays on: back to the log-on screen. The
                    // services keep running.
                    self.ending = None;
                    self.shell.show_power(None);
                    self.shell.log_off();
                    self.background_stale = true;
                } else {
                    // Then the services, as Windows' SCM: SERVICE_CONTROL_SHUTDOWN
                    // to those that accept it (#143).
                    flow.services = otw_vm::win32::services::shutdown_begin();
                    flow.ended_at = Some(apic::now_us());
                    self.shell.show_power(Some(Screen::Ending { ending: flow.ending, programs: 0 }));
                }
                self.dirty = true;
            }
        }
    }

    fn start_ending(&mut self, ending: Ending, force: bool, force_if_hung: bool) {
        // A log off is the user's own: only their programs are asked.
        let user = if ending == Ending::LogOff { self.shell.user().cloned() } else { None };
        let programs = programs(user.as_ref());
        log!(
            "OTW kernel: {:?}: asking {} programs ({})",
            ending,
            programs.len(),
            programs.iter().map(|p| alloc::format!("{} with {} windows", p.name, p.windows.len())).collect::<Vec<_>>().join(", ")
        );
        let session = EndSession::start(programs, ending == Ending::LogOff, force, force_if_hung, &mut Desk);
        // While the programs are asked their windows stay in view (one may
        // ask whether to save first).
        self.ending = Some(Flow { ending, session, shown: None, ended_at: None, services: Vec::new(), services_ended_at: None });
    }

    /// What asks for the session to end: the shell (its menu, the
    /// Ctrl+Alt+Del screen, the log-on screen), a program, the power
    /// button. (ending, force, force if hung)
    fn wanted_ending(&mut self) -> Option<(Ending, bool, bool)> {
        let mut wanted = None;
        if core::mem::take(&mut self.shell.quit) {
            wanted = Some((Ending::ShutDown, false, false));
        }
        if core::mem::take(&mut self.shell.restart) {
            wanted = Some((Ending::Restart, false, false));
        }
        if core::mem::take(&mut self.shell.log_off_requested) {
            wanted = Some((Ending::LogOff, false, false));
        }
        if core::mem::take(&mut self.shell.sleep) {
            self.shell.show_message("Sleep", "This computer cannot sleep yet.");
            self.dirty = true;
        }
        for event in crate::power::take_events() {
            match event {
                // As Windows does by default: the power button shuts down.
                Event::PowerButton => wanted = Some((Ending::ShutDown, false, true)),
                Event::BrightnessUp | Event::BrightnessDown => crate::power::step_brightness(event == Event::BrightnessUp),
                Event::Lid => log!("OTW kernel: the lid is {}", match crate::power::lid_open() { Some(true) => "open", Some(false) => "closed", None => "?" }),
                _ => {}
            }
        }
        while let Some(request) = win32_power::take_request() {
            let ending = match request.action {
                Action::ShutDown => Ending::ShutDown,
                Action::Restart => Ending::Restart,
                // No one logged on: nothing to log off.
                Action::LogOff if self.shell.user().is_none() => continue,
                Action::LogOff => Ending::LogOff,
                Action::Sleep | Action::Hibernate => {
                    log!("OTW kernel: process {:#x} asked to sleep: this computer cannot", request.pid);
                    continue;
                }
            };
            if request.delay_seconds > 0 {
                let text = if request.message.is_empty() {
                    alloc::format!("The computer will {} in {} seconds.", if ending == Ending::Restart { "restart" } else { "shut down" }, request.delay_seconds)
                } else {
                    alloc::format!("{}\n\nThe computer will {} in {} seconds.", request.message, if ending == Ending::Restart { "restart" } else { "shut down" }, request.delay_seconds)
                };
                self.shell.show_message("System Shutdown", &text);
                self.dirty = true;
                self.delayed = Some(Delayed { ending, force: request.force, due_us: apic::now_us() + request.delay_seconds as u64 * 1_000_000 });
                continue;
            }
            wanted = Some((ending, request.force, request.force_if_hung));
        }
        if let Some(delayed) = &self.delayed {
            if !win32_power::shutdown_pending() {
                log!("OTW kernel: the shutdown was called off");
                self.delayed = None;
            } else if apic::now_us() >= delayed.due_us {
                wanted = Some((delayed.ending, delayed.force, true));
                self.delayed = None;
                win32_power::shutdown_done();
            }
        }
        wanted
    }
}
