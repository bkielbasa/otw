//! When OTW looks for updates, and what in a release is new for it.
//!
//! It looks [`FIRST_DELAY`] after someone logs on, then every
//! [`INTERVAL`] while it runs, and when asked (Settings). A look that
//! fails (no network, the server unreachable) is tried again after
//! [`RETRY`], without a word: only Settings' Updates page tells.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::Duration;

use super::manifest::{Manifest, Part};
use super::version::{is_newer, is_offered};
use super::{APP_CENTER, KERNEL};

/// The first look, after logging on.
pub const FIRST_DELAY: Duration = Duration::from_secs(120);
/// Between looks.
pub const INTERVAL: Duration = Duration::from_secs(24 * 3600);
/// After a look that failed.
pub const RETRY: Duration = Duration::from_secs(3600);

/// What is installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub kernel: String,
    /// Whether the App Center is installed (it is not offered otherwise:
    /// someone removed it, or the computer never had it).
    pub app_center_installed: bool,
    /// Its version (its version resource), `None` when it has none.
    pub app_center: Option<String>,
}

/// A part with a newer version in the release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub part: Part,
    /// The version installed, if known.
    pub installed: Option<String>,
}

/// The parts of `manifest` newer than what is installed. Kernel versions
/// in `refused` (they failed to start here) are not offered again; parts
/// this OTW does not know are left alone. `explicit`: someone asked
/// (Settings), which a development build that does not know its release
/// needs before it is offered a kernel ([`is_offered`]).
pub fn offers(manifest: &Manifest, installed: &Installed, refused: &[String], explicit: bool) -> Vec<Offer> {
    let mut found = Vec::new();
    for part in &manifest.parts {
        let current = match part.id.as_str() {
            KERNEL => {
                if !refused.iter().any(|v| v == &part.version) && is_offered(&part.version, &installed.kernel, explicit) {
                    found.push(Offer { part: part.clone(), installed: Some(installed.kernel.clone()) });
                }
                continue;
            }
            APP_CENTER if installed.app_center_installed => installed.app_center.clone(),
            _ => continue,
        };
        if is_newer(&part.version, current.as_deref()) {
            found.push(Offer { part: part.clone(), installed: current });
        }
    }
    found
}

/// When the next look is due, `since_logon` after logging on, the last
/// look (successful or not) `since_last` ago.
pub fn due(since_logon: Duration, last: Option<(Duration, bool)>) -> bool {
    if since_logon < FIRST_DELAY {
        return false;
    }
    match last {
        None => true,
        Some((ago, true)) => ago >= INTERVAL,
        Some((ago, false)) => ago >= RETRY,
    }
}

/// What is kept between starts about looking (`state.txt` in the update
/// folder): when OTW last looked, in Unix seconds, and whether it worked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Saved {
    /// The last look that reached the release.
    pub last_check: Option<u64>,
}

impl Saved {
    pub fn parse(bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes);
        let last_check = text.lines().find_map(|l| l.trim().strip_prefix("last_check=")?.parse().ok());
        Self { last_check }
    }

    pub fn text(&self) -> String {
        match self.last_check {
            Some(at) => format!("last_check={at}\n"),
            None => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::manifest::{self, tests::manifest_text};
    use super::*;

    fn release(kernel: &str, app_center: &str) -> Manifest {
        let text = manifest_text("v9", &[("kernel", kernel, &[("otw-kernel.efi", b"k")]), ("app-center", app_center, &[("app-center.exe", b"a")]), ("future-part", "1.0.0", &[("x.bin", b"x")])]);
        manifest::parse(text.as_bytes()).unwrap()
    }

    fn ids(offers: &[Offer]) -> Vec<&str> {
        offers.iter().map(|o| o.part.id.as_str()).collect()
    }

    #[test]
    fn newer_parts_are_offered() {
        let installed = Installed { kernel: "0.1.0".into(), app_center_installed: true, app_center: Some("0.1.0".into()) };
        assert_eq!(ids(&offers(&release("0.2.0", "0.1.0"), &installed, &[], false)), ["kernel"]);
        assert_eq!(ids(&offers(&release("0.1.0", "0.1.1"), &installed, &[], false)), ["app-center"]);
        assert_eq!(ids(&offers(&release("0.2.0", "0.2.0"), &installed, &[], false)), ["kernel", "app-center"]);
        // Nothing newer: nothing (the unknown part is never offered).
        assert!(offers(&release("0.1.0", "0.1.0"), &installed, &[], false).is_empty());
        assert!(offers(&release("0.0.9", "0.1.0"), &installed, &[], false).is_empty());
        let offer = &offers(&release("0.2.0", "0.1.0"), &installed, &[], false)[0];
        assert_eq!(offer.installed.as_deref(), Some("0.1.0"));
    }

    #[test]
    fn an_app_center_without_a_version_is_offered_one_not_there_is_not() {
        let unknown = Installed { kernel: "0.1.0".into(), app_center_installed: true, app_center: None };
        let found = offers(&release("0.1.0", "0.1.0"), &unknown, &[], false);
        assert_eq!(ids(&found), ["app-center"]);
        assert_eq!(found[0].installed, None);
        let removed = Installed { kernel: "0.1.0".into(), app_center_installed: false, app_center: None };
        assert!(offers(&release("0.1.0", "0.2.0"), &removed, &[], false).is_empty());
    }

    #[test]
    fn a_kernel_that_failed_to_start_is_not_offered_again() {
        let installed = Installed { kernel: "0.1.0".into(), app_center_installed: true, app_center: Some("0.1.0".into()) };
        assert!(offers(&release("0.2.0", "0.1.0"), &installed, &["0.2.0".into()], false).is_empty());
        // A later one is.
        assert_eq!(ids(&offers(&release("0.2.1", "0.1.0"), &installed, &["0.2.0".into()], false)), ["kernel"]);
    }

    #[test]
    fn a_development_build_is_not_offered_the_release_it_came_from() {
        // Issue #98: an image built from master after v0.2.0 was offered
        // v0.2.0.
        let master = Installed { kernel: "0.2.0+dev.15.gabc1234".into(), app_center_installed: false, app_center: None };
        for explicit in [false, true] {
            assert!(offers(&release("0.2.0", "0.1.0"), &master, &[], explicit).is_empty());
            assert!(offers(&release("0.1.0", "0.1.0"), &master, &[], explicit).is_empty());
            assert_eq!(ids(&offers(&release("0.3.0", "0.1.0"), &master, &[], explicit)), ["kernel"]);
        }
        // One built without git does not know its release: only when asked.
        let unknown = Installed { kernel: "0.1.0+dev".into(), ..master };
        assert!(offers(&release("0.2.0", "0.1.0"), &unknown, &[], false).is_empty());
        assert_eq!(ids(&offers(&release("0.2.0", "0.1.0"), &unknown, &[], true)), ["kernel"]);
    }

    #[test]
    fn looks_are_due_after_logon_then_daily_and_retried_hourly() {
        let minutes = |m: u64| Duration::from_secs(m * 60);
        assert!(!due(minutes(1), None));
        assert!(due(minutes(2), None));
        assert!(!due(minutes(30), Some((minutes(10), true))));
        assert!(due(minutes(30), Some((minutes(24 * 60), true))));
        assert!(!due(minutes(30), Some((minutes(59), false))));
        assert!(due(minutes(90), Some((minutes(60), false))));
    }

    #[test]
    fn the_saved_state_round_trips() {
        let saved = Saved { last_check: Some(1_764_400_000) };
        assert_eq!(Saved::parse(saved.text().as_bytes()), saved);
        assert_eq!(Saved::parse(b""), Saved::default());
        assert_eq!(Saved::parse(b"last_check=x"), Saved::default());
    }
}
