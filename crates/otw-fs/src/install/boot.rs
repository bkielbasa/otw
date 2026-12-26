//! How the firmware finds an installed OTW, and what the user is told.
//!
//! The running kernel writes no firmware variable: it calls no firmware
//! service once it has left the boot services (it reads the clock
//! through the runtime services once, before, and keeps neither their
//! table nor their memory mapped), and a SetVariable from a kernel that
//! was never made for it is the one write of an install that could harm
//! a computer beyond its disk. The boot entry (`Boot####` and
//! `BootOrder`, [`super::boot_entry`], #2274) is therefore written by a
//! kernel as it starts, before it leaves the boot services: the install
//! leaves a request on the new boot partition and on the one OTW runs
//! from, and the next start of either carries it out.
//!
//! The kernel itself is `\EFI\BOOT\BOOTX64.EFI` (`BOOTAA64.EFI` on ARM)
//! on an EFI system partition of OTW's own, the path a firmware tries on
//! a disk when no entry names another, and the file the entry names.
//!
//! - The whole disk: OTW's is the disk's only EFI system partition, so
//!   the firmware starts it once the disk is in its boot order, entry or
//!   not; the installed OTW then makes its entry at its first start.
//! - Free space: the other system's EFI system partition is not
//!   written at all — OTW's updater replaces `\EFI\BOOT\BOOTX64.EFI` on
//!   the partition it was started from, which there is the other
//!   system's own fallback loader — so OTW's kernel is on a second EFI
//!   system partition, which a firmware does not try by itself: the
//!   entry is what starts it, made at the next start from the USB disk.
//!   OTW is first in the order only if the user ticked that.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{string::String, vec::Vec};

use super::boot_entry::DESCRIPTION;
use super::plan::{Mode, ESP_NAME};
use crate::update::boot::BOOT_FILE;

/// The kernel's path as a firmware's menus show it:
/// `\EFI\BOOT\BOOTX64.EFI`.
pub fn boot_path() -> String {
    format!("\\{}", BOOT_FILE.replace('/', "\\"))
}

const MENU: &str = "the computer's boot menu (often F12, F9 or Esc as it is turned on)";

/// What the box in the summary says: OTW first among the systems the
/// computer starts.
pub const START_FIRST: &str = "Start OTW first when the computer is turned on";

/// What the summary says about starting OTW after an install of `mode`,
/// OTW first in the firmware's order (`start_first`) or not.
pub fn after_install(mode: Mode, start_first: bool) -> Vec<String> {
    let entry = format!("OTW adds itself to the computer's list of systems to start, as \"{DESCRIPTION}\", {}", if start_first { "first in it" } else { "after the ones that are there" });
    match mode {
        Mode::WholeDisk => vec![
            format!("{entry}: at the next start, from this disk or from the USB disk OTW runs from now."),
            format!("After the restart the computer starts OTW from this disk by itself. If it starts something else, choose \"{DESCRIPTION}\" or this disk in {MENU}."),
        ],
        Mode::FreeSpace => vec![
            "OTW changes none of the boot files of the system that is on this disk.".into(),
            format!("{entry}: at the next start from the USB disk OTW runs from now (leave it in for one more start)."),
            if start_first {
                format!("The computer then starts OTW; the other system is started from {MENU}.")
            } else {
                format!("The other system keeps starting first; OTW is started from {MENU}, as \"{DESCRIPTION}\".")
            },
            format!("Should the computer take no new entry, OTW is the file {} on the partition named \"{ESP_NAME}\" in that menu.", boot_path()),
        ],
    }
}

/// What to do once the install is done: `asked_here` when the system
/// that runs (the USB disk's) holds the request for the boot entry too.
pub fn restart_steps(mode: Mode, start_first: bool, asked_here: bool) -> Vec<String> {
    let then = if start_first { "The computer then starts OTW by itself.".to_string() } else { format!("Then choose \"{DESCRIPTION}\" in {MENU}.") };
    match (mode, asked_here) {
        (Mode::WholeDisk, _) => vec![
            "Restart the computer, and take out the USB disk OTW ran from when the screen goes dark: the computer starts OTW from the new disk, which adds itself to the computer's list of systems to start.".into(),
            "With the USB disk left in, the computer may start from it once more: that start adds OTW to the list as well. Take it out afterwards.".into(),
        ],
        (Mode::FreeSpace, true) => vec![
            "Restart the computer with the USB disk left in, and start from it once more, the way you started it this time: that start adds OTW to the computer's list of systems to start.".into(),
            format!("Then restart again and take out the USB disk when the screen goes dark. {then}"),
        ],
        (Mode::FreeSpace, false) => vec![
            "The USB disk could not be left the request to add OTW to the computer's list of systems to start: the new OTW adds itself the first time it is started.".into(),
            format!("Restart the computer, take out the USB disk when the screen goes dark, and choose the file {} on the partition named \"{ESP_NAME}\" in {MENU}, once. {then}", boot_path()),
        ],
    }
}
