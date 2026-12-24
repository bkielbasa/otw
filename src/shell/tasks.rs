//! Scheduled tasks in the session: the shell's side of the Task Scheduler
//! (`win32::taskschd::runner`). Each step it says who is logged on; the
//! runs that are due are started as programs the user asked for would be
//! (`take_launch`), as that user.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::launch::LaunchRequest;
use crate::win32::{security::Token, taskschd::runner};

impl super::Shell {
    /// Run scheduled tasks from now on (the desktop's session; tests and
    /// tools without one leave them alone).
    pub fn enable_tasks(&mut self) {
        self.tasks = Some(runner::Runner::new());
    }

    /// Who tasks run for: the user logged on (locked or not), or the
    /// legacy user on a desktop without accounts; None before anyone
    /// logged on.
    pub(super) fn task_user(&self) -> Option<Token> {
        match (&self.user, &self.login) {
            (Some(user), _) => Some(user.clone()),
            (None, None) if self.accounts.is_none() => Some(Token::legacy()),
            _ => None,
        }
    }

    /// Time passed: the runs that are due are queued for the host to
    /// start. Never changes the screen.
    pub(super) fn tick_tasks(&mut self) -> bool {
        let user = self.task_user().map(|t| (t.user.name.clone(), t.user.sid.to_string()));
        let Some(runner) = self.tasks.as_mut() else { return false };
        let now = crate::win32::clock::now_secs();
        for run in runner.tick(user, now) {
            let name = run.program.rsplit('\\').next().unwrap_or(&run.program).to_owned();
            eprintln!("[tasks] {} runs {} {}", run.task, run.program, run.arguments);
            self.task_launches.push_back(LaunchRequest { name, path: run.program, arguments: run.arguments, token: None, start: Default::default() });
        }
        false
    }
}
