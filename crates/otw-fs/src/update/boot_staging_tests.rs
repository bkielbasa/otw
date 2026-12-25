//! What a desktop is told about a staged kernel (#2178): another version
//! waits for a restart; its own version is on trial or installed already,
//! never "restart to finish"; and a staged kernel no start tried is
//! refused with the reason, not left to be "finished" at every start.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::sync::Arc;

use super::tests::Memory;
use super::*;
use crate::fat32::{Fat32FileSystem, MemoryVolume};

const OLD: &[u8] = b"old kernel, version 0.5.0+dev.900.g0000000";
const NEW: &[u8] = b"new kernel, version 0.5.0+dev.915.g1228ef80";
const OLD_VERSION: &str = "0.5.0+dev.900.g0000000";
const NEW_VERSION: &str = "0.5.0+dev.915.g1228ef80";

fn staged_esp() -> Memory {
    let files = Memory::with(&[(BOOT_FILE, OLD)]);
    stage(&files, NEW, NEW_VERSION).unwrap();
    files
}

#[test]
fn a_staged_kernel_waits_for_another_version_and_is_on_trial_for_its_own() {
    let files = staged_esp();
    assert_eq!(staging(&files, OLD_VERSION), Staging::Waiting(NEW_VERSION.into()));
    // The kernel staged, started on trial: BOOTX64.EFI is still the old one.
    assert_eq!(staging(&files, NEW_VERSION), Staging::OnTrial(NEW_VERSION.into()));
    // Installed: nothing staged any more.
    install(&files, NEW_VERSION).unwrap();
    assert_eq!(staging(&files, NEW_VERSION), Staging::Nothing);
    assert_eq!(staging(&Memory::with(&[(BOOT_FILE, OLD)]), OLD_VERSION), Staging::Nothing);
}

#[test]
fn a_staging_left_after_the_kernel_was_installed_is_seen_as_installed() {
    // Installing linked BOOTX64.EFI to the staged kernel, and stopped
    // before the clean-up.
    let files = staged_esp();
    files.link(STAGED, BOOT_FILE).unwrap();
    assert_eq!(staging(&files, NEW_VERSION), Staging::Installed(NEW_VERSION.into()));
    // The same bytes written another way (no link): installed too.
    let copied = staged_esp();
    copied.write(BOOT_FILE, NEW).unwrap();
    assert_eq!(staging(&copied, NEW_VERSION), Staging::Installed(NEW_VERSION.into()));
    // `finish` (what the next start, or the desktop, does) removes it and
    // notes the update.
    finish(&files, NEW_VERSION).unwrap();
    assert_eq!(staging(&files, NEW_VERSION), Staging::Nothing);
    assert_eq!(Notice::take(&files, NEW_VERSION), Some(Notice::Updated(NEW_VERSION.into())));
    assert_eq!(files.get(BOOT_FILE).unwrap(), NEW);
}

#[test]
fn on_fat32_a_linked_kernel_is_installed_and_a_staged_one_on_trial() {
    let esp = Fat32FileSystem::from_volume(Arc::new(MemoryVolume::new(crate::fat32::format(2048, 1, "OTW")))).unwrap();
    esp.create_dir("EFI").unwrap();
    esp.create_dir("EFI/BOOT").unwrap();
    esp.write_file(BOOT_FILE, OLD).unwrap();
    stage(&esp, NEW, NEW_VERSION).unwrap();
    assert_eq!(staging(&esp, OLD_VERSION), Staging::Waiting(NEW_VERSION.into()));
    assert_eq!(staging(&esp, NEW_VERSION), Staging::OnTrial(NEW_VERSION.into()));
    Files::link(&esp, STAGED, BOOT_FILE).unwrap();
    assert_eq!(staging(&esp, NEW_VERSION), Staging::Installed(NEW_VERSION.into()));
    finish(&esp, NEW_VERSION).unwrap();
    assert_eq!(staging(&esp, NEW_VERSION), Staging::Nothing);
    assert_eq!(esp.read_file(BOOT_FILE).unwrap(), NEW);
}

#[test]
fn the_boot_path_tries_any_other_version_staged() {
    // What refuse_untried relies on: with another version staged, the boot
    // path never just boots (it tries, rolls back or cleans up), so a
    // start that did nothing about it never saw it.
    for attempts in 0..=MAX_ATTEMPTS + 1 {
        assert_ne!(decide(OLD_VERSION, false, Some(NEW_VERSION), attempts), Decision::Boot, "{attempts}");
    }
}

#[test]
fn a_staged_kernel_no_start_tried_is_refused_and_the_desktop_told_why() {
    let files = staged_esp();
    // The kernel staged itself (on trial) refuses nothing.
    assert_eq!(refuse_untried(&files, NEW_VERSION), Ok(None));
    assert!(staged(&files).is_some());
    // The old kernel, started again without trying it.
    assert_eq!(refuse_untried(&files, OLD_VERSION), Ok(Some(NEW_VERSION.into())));
    assert_eq!(refused(&files), [NEW_VERSION]);
    assert_eq!(staged(&files), None);
    assert!(!files.has(STAGED) && !files.has(TRIAL));
    assert_eq!(files.get(BOOT_FILE).unwrap(), OLD, "the installed kernel stays");
    assert_eq!(Notice::take(&files, OLD_VERSION), Some(Notice::NotTried(NEW_VERSION.into())));
    // Nothing staged: nothing to do; refused once.
    assert_eq!(refuse_untried(&files, OLD_VERSION), Ok(None));
    stage(&files, NEW, NEW_VERSION).unwrap();
    refuse_untried(&files, OLD_VERSION).unwrap();
    assert_eq!(refused(&files), [NEW_VERSION]);
}

#[test]
fn the_not_tried_notice_round_trips() {
    let notice = Notice::NotTried(NEW_VERSION.into());
    assert_eq!(notice.text(), format!("nottried={NEW_VERSION}\n"));
    assert_eq!(Notice::parse(notice.text().as_bytes()), Some(notice));
}
