//! The kernel's side of the offer to install the Visual C++ runtime a
//! program came with (#2969; what is asked and done: `otw_vm::vc_runtime`).
//! The program that could not start ends as it always did; the questions
//! come from a task of their own.

use super::*;
use core::sync::atomic::{AtomicBool, Ordering};
use otw_vm::vc_runtime::{self, Arch as Runtime, Host};
use otw_vm::win32::dlls::Missing;
use otw_vm::win32::prompt;
use otw_vm::win32::security::{elevation, Token};

/// One offer at a time: a second failure meanwhile says what it always did.
static OPEN: AtomicBool = AtomicBool::new(false);
/// How long a question waits to be answered before it is withdrawn.
const ANSWER_US: u64 = 60 * 60 * 1_000_000;
/// How often the answer is looked for.
const LOOK_US: u64 = 100_000;
/// Where the setup is run from: a folder only administrators may change,
/// so that what was checked is what runs.
const FOLDER: &str = "C:\\ProgramData\\OTW\\runtime-setup";

/// What the program was started with, to start it so again.
struct Start {
    path: String,
    command_line: String,
    directory: Vec<u8>,
    token: Token,
    env: otw_vm::win32::env::State,
    show: Option<u16>,
    link: Option<String>,
}

/// The program at `path` cannot start for `missing`: when the runtime is
/// all it lacks and the user may be asked, see to it and say how the
/// process ends (as it would have, without the message). `None`: the usual
/// message.
pub(super) fn offer(missing: &Missing, path: &str, command_line: &str, directory: &[u8], shared: &Rc<RefCell<SharedState>>) -> Option<Ended> {
    let (start, arch) = {
        let state = shared.borrow();
        let arch = Runtime::of(state.start.missing_runtime?)?;
        if !vc_runtime::may_ask(prompt::host_attached(), &state.token, &state.start, state.error_mode) {
            return None;
        }
        let start = Start {
            path: path.into(),
            command_line: command_line.into(),
            directory: directory.to_vec(),
            token: state.token.clone(),
            env: state.env.clone(),
            show: state.startup_show,
            link: state.startup_link.clone(),
        };
        (start, arch)
    };
    let ended = Some(Ended::Terminated(missing.status()));
    let program = path.rsplit('\\').next().unwrap_or(path);
    log!("OTW kernel: {program}: {missing}");
    let notice = (missing.caption(program), format!("{} {}", missing.text(), vc_runtime::sentence(arch)));
    let candidates = vc_runtime::candidates(path, arch);
    if candidates.is_empty() {
        without_setup(notice, arch);
        return ended;
    }
    if OPEN.swap(true, Ordering::AcqRel) {
        return None;
    }
    crate::sched::spawn(move || {
        let name = display_name(&start.path);
        let mut kernel = Kernel { start, arch, notice, restart: false };
        vc_runtime::offer(&mut kernel, &name, arch, &candidates);
        OPEN.store(false, Ordering::Release);
        if kernel.restart {
            restart(kernel.start);
        }
    });
    ended
}

/// No setup came with the program (or none that is Microsoft's): say
/// what is missing, and have the shell open the Components page (#3051)
/// with the runtime's row ticked. Nothing is downloaded until the user
/// presses Install there.
fn without_setup((title, text): (String, String), arch: Runtime) {
    crate::desktop::notify(title, text);
    if let Some(row) = vc_runtime::component(arch) {
        otw_vm::shell::get_started::components::ask_for(row);
    }
}

/// The program's description, else its file name.
fn display_name(path: &str) -> String {
    let file = path.rsplit('\\').next().unwrap_or(path);
    otw_vm::win32::crt::host_path(path.as_bytes())
        .and_then(|host| elevation::Program::read(path, &host))
        .map_or_else(|| file.into(), |program| program.display_name())
}

/// Wait for `answer`, at most [`ANSWER_US`].
fn wait_for<T>(id: u64, mut answer: impl FnMut() -> Option<T>) -> Option<T> {
    let until = apic::now_us() + ANSWER_US;
    loop {
        if let Some(answer) = answer() {
            return Some(answer);
        }
        if !prompt::is_open(id) || apic::now_us() >= until {
            prompt::withdraw(id);
            return None;
        }
        crate::sched::sleep_us(LOOK_US);
    }
}

struct Kernel {
    start: Start,
    arch: Runtime,
    /// What is said when there is no setup to offer.
    notice: (String, String),
    restart: bool,
}

impl Host for Kernel {
    fn genuine(&mut self, path: &str) -> Option<Vec<u8>> {
        vc_runtime::read_genuine(path, self.arch)
    }

    fn ask(&mut self, title: &str, text: &str, setup: &str) -> bool {
        let id = prompt::post(title, text, "", setup, ["Install", "Not now"]);
        wait_for(id, || prompt::take_answer(id)) == Some(0)
    }

    fn elevate(&mut self, path: &str) -> Option<Token> {
        let host = otw_vm::win32::crt::host_path(path.as_bytes())?;
        let mut program = elevation::Program::read(path, &host)?;
        // (Checked already, with OTW's own roots.)
        program.signer = Some(String::from("Microsoft Corporation"));
        let until = apic::now_us() + ANSWER_US;
        elevation::ask(&self.start.token, path, &program, || {
            crate::sched::sleep_us(LOOK_US);
            apic::now_us() < until
        })
        .ok()
    }

    fn run(&mut self, path: &str, file: Vec<u8>, token: Token) -> Option<u32> {
        let name = path.rsplit('\\').next()?;
        let copy = format!("{FOLDER}\\{name}");
        let folder = otw_vm::win32::crt::host_path(FOLDER.as_bytes())?;
        otw_vm::platform::fs::create_dir_all(&folder).ok()?;
        let host = folder.join(name);
        otw_vm::platform::fs::write(&host, file).ok()?;
        log!("OTW kernel: the runtime's setup {path} runs as {copy}");
        otw_vm::win32::foreground::set_by_user(0, 0);
        // This wait has no limit: the setup shows its own window and may
        // take as long as the machine needs, and nothing here can tell a
        // slow one from one that hangs. Until it ends, OPEN keeps a second
        // offer away and the program is not started again; the user ends
        // a hung setup from the taskbar or the task manager.
        let ended = run_started(&copy, &format!("\"{copy}\""), Some(token), Default::default());
        let _ = otw_vm::platform::fs::remove_file(&host);
        match ended {
            Ended::Exited(code) | Ended::Terminated(code) | Ended::Crashed(code) => {
                log!("OTW kernel: the runtime's setup ended with {code}");
                Some(code)
            }
            Ended::Failed(why) => {
                log!("OTW kernel: the runtime's setup failed: {why}");
                None
            }
            Ended::Missing(missing) => {
                log!("OTW kernel: the runtime's setup cannot run: {missing}");
                None
            }
        }
    }

    fn restart(&mut self) {
        self.restart = true;
    }

    fn tell(&mut self, title: &str, text: &str) {
        crate::desktop::notify(title.into(), text.into());
    }

    fn without_setup(&mut self) {
        without_setup(self.notice.clone(), self.arch);
    }
}

/// Start the program again as it was; it is not offered a setup again.
fn restart(start: Start) {
    let shared = Rc::new(RefCell::new(SharedState::default()));
    let pid = kobj::with(|k| k.new_pid(0, false));
    {
        let mut state = shared.borrow_mut();
        state.token = start.token;
        state.env = start.env;
        state.startup_show = start.show;
        state.startup_link = start.link;
        state.start.asked = true;
        state.clipboard.system = otw_vm::win32::clipboard::session();
        state.pid = pid;
    }
    KernelLauncher::install(&shared);
    otw_vm::win32::foreground::set_by_user(0, 0);
    let (ended, _) = run_process(shared, &start.path, &start.command_line, &start.directory);
    finish_process(pid, &start.path, &ended);
    if let Ended::Exited(code) = ended {
        show_crash(pid, Some(code));
    }
}
