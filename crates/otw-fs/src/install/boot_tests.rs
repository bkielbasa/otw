//! What the user is told about starting an installed OTW.

use super::boot::*;
use super::plan::Mode;

#[test]
fn the_kernel_is_at_the_path_a_firmware_tries_by_itself() {
    assert_eq!(boot_path(), "\\EFI\\BOOT\\BOOTX64.EFI");
    assert_eq!(crate::update::boot::boot_file_for_arch("aarch64"), "EFI/BOOT/BOOTAA64.EFI");
}

#[test]
fn a_whole_disk_starts_by_itself_and_free_space_is_chosen_in_the_boot_menu() {
    let whole = after_install(Mode::WholeDisk).join(" ");
    assert!(whole.contains("starts OTW from this disk by itself"), "{whole}");
    assert!(!whole.contains("BOOTX64"));
    let beside = after_install(Mode::FreeSpace).join(" ");
    assert!(beside.contains("keeps starting first") && beside.contains("\\EFI\\BOOT\\BOOTX64.EFI") && beside.contains("partition named \"OTW\""), "{beside}");
    // No boot entry is promised: none is written.
    assert!(beside.contains("changes neither its boot files nor the computer's list"));
    assert_eq!(restart_steps(Mode::WholeDisk).len(), 1);
    let steps = restart_steps(Mode::FreeSpace);
    assert!(steps[0].contains("take out the USB disk") && steps[1].contains("boot menu"), "{steps:?}");
}
