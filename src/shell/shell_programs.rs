//! Windows' programs that OTW's shell is itself (`explorer`, `taskmgr`,
//! `control`), started by name from the Run dialog or by a program's
//! ShellExecute (#2400): each is the launcher's own command of that name,
//! so there is one list of what the shell can open.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::volume::{self, VolPath};
use super::Shell;
use crate::win32::explorer::{explorer_arguments, Request};

impl Shell {
    /// Open `program` (one of `explorer::SHELL_PROGRAMS`) with
    /// `arguments`: Explorer shows the path it is given (a folder, an item
    /// selected in its folder, a document opened); the others take none.
    pub(super) fn open_shell_program(&mut self, program: &str, arguments: &str) {
        if program == "explorer" {
            let (select, path) = explorer_arguments(arguments);
            if !path.is_empty() {
                return self.explore_named(&path, select);
            }
        }
        self.run_launcher_command(program);
    }

    /// `explorer PATH` and `explorer /select,PATH`.
    fn explore_named(&mut self, path: &str, select: bool) {
        if crate::win32::assoc::url_scheme(path).is_some() {
            return self.open_url(path, false);
        }
        let Some(volume) = self.volume.clone() else { return };
        let at: VolPath = volume::from_guest(path);
        let Some((name, folder)) = at.split_last().filter(|_| select && volume.exists(&at)) else {
            // (What is not there: its message.)
            return self.open_path(at, 0);
        };
        self.show_requested(Request::Folder { path: volume.guest_path(folder), select: vec![name.clone()] });
    }
}
