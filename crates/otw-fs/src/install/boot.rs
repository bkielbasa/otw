//! How the firmware finds an installed OTW, and what the user is told.
//!
//! OTW writes no `Boot####` entry and no `BootOrder`: its kernel calls
//! no firmware service once it has left the boot services (it reads the
//! clock through the runtime services once, before, and keeps neither
//! their table nor their memory), and a SetVariable from a kernel that
//! was never made for it is the one write of an install that could harm
//! a computer beyond its disk. So an installed OTW is found the way a
//! USB stick's is: its kernel is `\EFI\BOOT\BOOTX64.EFI` (`BOOTAA64.EFI`
//! on ARM) on an EFI system partition of its own, the path a firmware
//! tries on a disk when no entry names another.
//!
//! - The whole disk: OTW's is the disk's only EFI system partition, so
//!   the firmware starts it once the disk is in its boot order (it is,
//!   on a computer that started from that disk before).
//! - Free space: the other system's EFI system partition is not
//!   written at all — OTW's updater replaces `\EFI\BOOT\BOOTX64.EFI` on
//!   the partition it was started from, which there is the other
//!   system's own fallback loader — so OTW's kernel is on a second EFI
//!   system partition, which a firmware does not try by itself: the
//!   user picks it in the boot menu or adds an entry in the setup.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{string::String, vec::Vec};

use super::plan::{Mode, ESP_NAME};
use crate::update::boot::BOOT_FILE;

/// The kernel's path as a firmware's menus show it:
/// `\EFI\BOOT\BOOTX64.EFI`.
pub fn boot_path() -> String {
    format!("\\{}", BOOT_FILE.replace('/', "\\"))
}

const MENU: &str = "the computer's boot menu (often F12, F9 or Esc as it is turned on)";

/// What the summary says about starting OTW after an install of `mode`.
pub fn after_install(mode: Mode) -> Vec<String> {
    match mode {
        Mode::WholeDisk => vec![format!("After the restart the computer starts OTW from this disk by itself. If it starts something else, choose this disk in {MENU}.")],
        Mode::FreeSpace => vec![
            "The system that is on this disk keeps starting first: OTW changes neither its boot files nor the computer's list of systems to start.".into(),
            format!("To start OTW, choose the file {} on the partition named \"{ESP_NAME}\" in {MENU}, or add it as a boot entry in the firmware's setup.", boot_path()),
        ],
    }
}

/// What to do once the install is done.
pub fn restart_steps(mode: Mode) -> Vec<String> {
    let mut steps = vec!["Restart the computer, and take out the USB disk OTW ran from when the screen goes dark: with it in place the computer may start from it again.".to_string()];
    if mode == Mode::FreeSpace {
        steps.push(format!("Then choose {} on the partition named \"{ESP_NAME}\" in {MENU}.", boot_path()));
    }
    steps
}
