//! The launcher of the programs a program creates (CreateProcess) and what it is asked.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Starts the programs a program creates (`CreateProcess`). The layer that
/// runs programs provides it.
pub trait Launcher {
    /// Start `path` (on drive C:) with `command_line` in `directory`, with
    /// what else `CreateProcess` asked for, to run alongside its parent
    /// (see `spawn`). Returns its process ID at once.
    fn start(&self, parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: LaunchOptions) -> Result<u32, String>;
    /// The exit code of a started program, once it has ended.
    fn exit_code(&self, pid: u32) -> Option<u32> {
        crate::win32::kobj::exit_code(pid)
    }
}

/// What else `CreateProcess` asks for.
#[derive(Clone, Debug, Default)]
pub struct LaunchOptions {
    /// Its environment (`name=value` strings), instead of the defaults.
    pub environment: Option<Vec<String>>,
    /// The handles it inherits: `None` for all inheritable ones (when it
    /// inherits at all, see `inherit`).
    pub handles: Option<Vec<u32>>,
    pub inherit: bool,
    /// Created suspended (its main thread waits for `ResumeThread`).
    pub suspended: bool,
    /// Started by the shell for the program, not as its child (Explorer
    /// asked to open it): it runs on its own, as a program started from
    /// the desktop, and the caller goes on at once.
    pub detached: bool,
    /// A program in its own right, never its parent's helper (see
    /// `spawn::is_helper`): ShellExecute's.
    pub standalone: bool,
    /// Its standard input, output and error (STARTUPINFO's, with
    /// `STARTF_USESTDHANDLES`): `None` for its parent's.
    pub std_handles: Option<[u32; 3]>,
    /// CreateProcess's flags (what it gets of a console: `console`).
    pub creation_flags: u32,
    /// Its window is to be hidden (STARTUPINFO's `SW_HIDE`).
    pub hidden: bool,
    /// The show command its STARTUPINFO gives it (`STARTF_USESHOWWINDOW`
    /// with `wShowWindow`): CreateProcess's caller's, ShellExecute's
    /// nShow (#1829). `None`: none.
    pub show: Option<u16>,
    /// The path of the shortcut (.lnk) it is started from: STARTUPINFO's
    /// lpTitle with STARTF_TITLEISLINKNAME, as Windows' shell gives it
    /// (#1845).
    pub link: Option<String>,
    /// The title of the console window it gets (STARTUPINFO's lpTitle).
    pub title: Option<String>,
    /// Its jobs, desktop and mitigations (`sandbox`).
    pub sandbox: sandbox::Launch,
    /// Whether it is a 64-bit program, when CreateProcess read its file
    /// already (without the lock: `spawn::probe`); `None` for the launcher
    /// to read it.
    pub image64: Option<bool>,
    /// A service's process, started by the service control manager
    /// (`services`): nobody's child, in no job, with no scripted input.
    pub service: bool,
    /// STARTUPINFO's cbReserved2/lpReserved2 bytes: the C runtime's
    /// descriptors its parent hands it (`ucrt::inherit`, #2145).
    pub crt_block: Option<Vec<u8>>,
    /// PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: the HPCON it starts in
    /// (`console_base::pseudo`, #2230).
    pub pseudo_console: Option<u64>,
}

/// A program's [`Launcher`], if it may start others.
#[derive(Clone, Default)]
pub struct LauncherSlot(pub Option<Rc<dyn Launcher>>);

impl std::fmt::Debug for LauncherSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "Launcher" } else { "None" })
    }
}
