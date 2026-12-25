//! What the desktop says after the restart an update asked for (#2178):
//! a kernel on trial is not told to restart to install itself, a staging
//! left after the install is finished, a staged kernel no start tried is
//! said so and not offered again, and an App Center update that waited
//! for the App Center's background check to close is installed at the
//! next logon instead of being lost and offered at every start.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::{app_center_exe, setup, titles, Setup};
use super::*;
use crate::update::manifest::testing::public;

/// The development build of the report: the App Center's version carries
/// the kernel's build metadata.
const DEV_APP_CENTER: &str = "0.1.0+dev.915.g1228ef80";
const NEW_KERNEL: &[u8] = b"OTW kernel 0.9.0";

/// The desktop after a restart: a new shell's updates, logged on at `at`
/// seconds after the setup's start.
fn restarted(s: &mut Setup, at: u64) {
    let mut again = Updates::new();
    again.logged_on(Some(&s.fake.volume), Some(&s.fake), s.start + Duration::from_secs(at));
    again.repos.list[0].key = public();
    s.updates = again;
}

/// A kernel of this build's version, staged as an update brought it.
fn stage_this_version(s: &Setup) -> Vec<u8> {
    let kernel = format!("OTW kernel {}", releases::VERSION).into_bytes();
    boot::stage(&s.fake.esp, &kernel, releases::VERSION).unwrap();
    kernel
}

#[test]
fn a_kernel_on_trial_is_not_told_to_restart_and_says_when_it_installed_itself() {
    let mut s = setup("trial");
    stage_this_version(&s);
    // The staged kernel started on trial: its desktop is up before it
    // installs itself (10 seconds later).
    restarted(&mut s, 0);
    assert_eq!(s.updates.staged, None);
    assert!(s.updates.installing.is_some());
    let page = view(&s.updates, true, true);
    assert_eq!(page.headline, format!("Finishing the update to OTW {}...", releases::VERSION));
    assert_eq!(page.action, None);
    assert_eq!(s.updates.attention(), None);
    assert!(s.tick_at(1).is_empty());
    // It installed itself (what `desktop_up` does).
    boot::install(&s.fake.esp, releases::VERSION).unwrap();
    assert!(s.tick_at(2).is_empty(), "not looked at again yet");
    assert_eq!(titles(&s.tick_at(5)), [format!("OTW was updated to {}", releases::VERSION)]);
    assert!(s.updates.installing.is_none());
    assert_eq!(s.updates.attention(), None);
    assert_eq!(view(&s.updates, true, true).headline, "OTW has not looked for updates yet.");
}

#[test]
fn a_kernel_on_trial_that_could_not_install_itself_says_so() {
    let mut s = setup("trial-failed");
    stage_this_version(&s);
    restarted(&mut s, 0);
    assert!(s.tick_at(30).is_empty());
    assert_eq!(s.updates.message, None);
    s.tick_at(60);
    let message = s.updates.message.clone().unwrap();
    assert!(message.contains("could not be made the installed version") && message.contains(releases::VERSION), "{message}");
    assert!(view(&s.updates, true, true).message.is_some_and(|m| m == message));
}

#[test]
fn a_staging_left_after_the_install_is_finished_at_logon() {
    let mut s = setup("leftover");
    stage_this_version(&s);
    // Installed (BOOTX64.EFI is the staged kernel), the clean-up not done.
    boot::Files::link(&s.fake.esp, boot::STAGED, boot::BOOT_FILE).unwrap();
    restarted(&mut s, 0);
    assert_eq!((s.updates.staged.as_deref(), s.updates.installing.as_ref()), (None, None));
    assert_eq!(boot::staged(&s.fake.esp), None, "finished");
    assert_eq!(titles(&s.tick_at(1)), [format!("OTW was updated to {}", releases::VERSION)]);
    assert_eq!(s.updates.attention(), None);
}

#[test]
fn a_staged_kernel_no_start_tried_is_said_and_not_offered_again() {
    let mut s = setup("not-tried");
    s.serve("v0.9.0", &[("kernel", "0.9.0", &[("otw-kernel.efi", NEW_KERNEL)])], true);
    s.check_now();
    assert_eq!(titles(&s.install()), ["Restart to finish installing OTW 0.9.0"]);
    // The restart: this kernel's boot path did not try it, and the start
    // refused it (`after_disks`).
    assert_eq!(boot::refuse_untried(&s.fake.esp, releases::VERSION), Ok(Some(String::from("0.9.0"))));
    restarted(&mut s, 0);
    assert_eq!(s.updates.staged, None);
    assert_eq!(titles(&s.tick_at(1)), ["OTW 0.9.0 was not installed"]);
    let message = s.updates.message.clone().unwrap();
    assert!(message.contains("did not try it") && message.contains("will not be offered again"), "{message}");
    s.check_now();
    assert!(s.updates.offers.is_empty());
    assert_eq!(s.updates.attention(), None);
}

#[test]
fn an_app_center_update_held_by_its_background_check_is_installed_at_the_next_logon() {
    // The report: the App Center's background check runs from every logon,
    // so its update waited for it to close, was lost at the restart and
    // was offered again at every start.
    let mut s = setup("background");
    let exe = app_center_exe(DEV_APP_CENTER);
    s.serve("v0.5.0-dev.915.g1228ef80", &[("app-center", DEV_APP_CENTER, &[("app-center.exe", &exe), ("libunwind.dll", b"unwind")])], true);
    s.check_now();
    assert_eq!(view(&s.updates, true, true).headline, "An update for the App Center is available.");
    assert_eq!(s.updates.attention().as_deref(), Some("An update for the App Center is ready to install"));
    s.fake.running.borrow_mut().push(String::from("app-center-gui.exe"));
    assert!(s.install().is_empty());
    assert_eq!(app_center_version(s.volume()), Some(Some(String::from("0.1.0"))));
    // Looking again meanwhile does not offer it again.
    s.check_now();
    assert!(s.updates.offers.is_empty());
    // Restarted: the background check starts after the startup delay.
    s.fake.running.borrow_mut().clear();
    restarted(&mut s, 0);
    assert_eq!(titles(&s.tick_at(1)), [format!("The App Center was updated to {DEV_APP_CENTER}")]);
    assert_eq!(app_center_version(s.volume()), Some(Some(String::from(DEV_APP_CENTER))));
    assert_eq!(s.volume().read(&join(&parse_path(APP_CENTER_DIR), "libunwind.dll")).unwrap(), b"unwind");
    assert!(!s.volume().exists(&join(&dir(), PENDING_LIST)), "the kept files are removed");
    assert!(!s.volume().exists(&join(&join(&dir(), PENDING), "app-center.exe")));
    // Nothing is offered any more, at this start or the next.
    s.check_now();
    assert!(s.updates.offers.is_empty());
    restarted(&mut s, 0);
    assert!(s.updates.waiting.is_none());
    s.check_now();
    assert!(s.updates.offers.is_empty());
}

#[test]
fn a_damaged_kept_app_center_update_is_dropped_and_offered_again() {
    let s = setup("pending-damaged");
    let files = vec![(String::from("app-center.exe"), app_center_exe("0.2.0")), (String::from("otw-update.exe"), b"helper".to_vec())];
    keep_pending(s.volume(), "0.2.0", &files).unwrap();
    assert_eq!(load_pending(s.volume()), Some((String::from("0.2.0"), files.clone())));
    s.volume().write(&join(&join(&dir(), PENDING), "otw-update.exe"), b"another helper").unwrap();
    assert_eq!(load_pending(s.volume()), None);
    assert!(!s.volume().exists(&join(&dir(), PENDING_LIST)));
    assert_eq!(load_pending(s.volume()), None);
    // Names that leave the folder are not kept.
    assert!(keep_pending(s.volume(), "0.2.0", &[(String::from("..\\x.exe"), Vec::new())]).is_err());
}

#[test]
fn an_offer_says_which_part_over_which_version() {
    let mut s = setup("which-part");
    let exe = app_center_exe("0.9.0");
    s.serve("v0.9.0", &[("app-center", "0.9.0", &[("app-center.exe", &exe)])], true);
    let events = s.tick_at(check::FIRST_DELAY.as_secs());
    let [Event::Toast(toast)] = events.as_slice() else { panic!("{events:?}") };
    assert_eq!(toast.text, "App Center 0.9.0 (installed: 0.1.0). Click to install.");
    let page = view(&s.updates, true, true);
    assert_eq!(page.rows[0].0, "App Center 0.9.0");
    assert_eq!(page.rows[0].1, "installed: 0.1.0");
}
