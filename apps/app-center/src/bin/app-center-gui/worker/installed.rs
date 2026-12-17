//! The Installed page's work on threads: reading what is installed, and
//! uninstalling ([`app_center::uninstall`]).

use super::Workers;
use app_center::error::Result;
use app_center::index::Index;
use app_center::ui::app::Event;
use app_center::ui::installed::{Event as InstalledEvent, Listed};
use app_center::uninstall;
use app_center::upgrade::{default_state_file, State};
use app_center::winsys;
use installed_programs::Program;
use std::sync::Arc;

impl Workers {
    /// Reads the installed programs and matches them against the index
    /// (when there is one); `prune`: forgets the App Center's records of
    /// programs no longer installed.
    pub fn list_installed(&self, index: Option<Arc<Index>>, prune: bool) {
        let mailbox = self.mailbox.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<Listed> {
                let programs = winsys::installed_programs();
                let path = default_state_file();
                let mut state = State::load(&path)?;
                if prune && uninstall::forget_gone(&mut state, &programs) {
                    state.save(&path)?;
                }
                Ok(Listed {
                    entries: uninstall::entries(programs, index.as_deref(), &state),
                    matched: index.is_some(),
                })
            })();
            mailbox.send(Event::Installed(InstalledEvent::Listed(result)));
        });
    }

    /// Uninstalls `program`, telling the window each step; when it is
    /// gone, forgets what the App Center recorded of it.
    pub fn uninstall(&self, id: String, program: Program, quiet: bool) {
        let mailbox = self.mailbox.clone();
        std::thread::spawn(move || {
            let mut host = winsys::Uninstaller;
            let result = uninstall::uninstall(&mut host, &program, quiet, &mut |step| {
                mailbox.send(Event::Installed(InstalledEvent::Step {
                    id: id.clone(),
                    step,
                }))
            });
            if result.as_ref().is_ok_and(|v| v.removed()) {
                let path = default_state_file();
                if let Ok(mut state) = State::load(&path) {
                    if uninstall::forget(&mut state, &program.key) {
                        let _ = state.save(&path);
                    }
                }
            }
            mailbox.send(Event::Installed(InstalledEvent::Done { id, result }));
        });
    }
}
