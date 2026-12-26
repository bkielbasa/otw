//! What the user is told about starting an installed OTW.

use super::boot::*;
use super::plan::Mode;

#[test]
fn the_kernel_is_at_the_path_a_firmware_tries_by_itself() {
    assert_eq!(boot_path(), "\\EFI\\BOOT\\BOOTX64.EFI");
    assert_eq!(crate::update::boot::boot_file_for_arch("aarch64"), "EFI/BOOT/BOOTAA64.EFI");
}

#[test]
fn a_whole_disk_starts_by_itself_and_adds_its_boot_entry() {
    let whole = after_install(Mode::WholeDisk, true).join(" ");
    assert!(whole.contains("starts OTW from this disk by itself"), "{whole}");
    assert!(whole.contains("adds itself to the computer's list of systems to start, as \"OTW\", first in it"), "{whole}");
    assert!(!whole.contains("BOOTX64"));
    // The box unticked: the entry is still made, after the others.
    assert!(after_install(Mode::WholeDisk, false).join(" ").contains("as \"OTW\", after the ones that are there"));
    let steps = restart_steps(Mode::WholeDisk, true, true);
    assert!(steps[0].contains("take out the USB disk") && steps[0].contains("adds itself"), "{steps:?}");
    assert_eq!(restart_steps(Mode::WholeDisk, true, false), steps, "the new disk asks for itself either way");
}

#[test]
fn beside_another_system_the_entry_comes_from_one_more_start_of_the_stick() {
    // (#2274: it was the firmware's boot menu at every start.)
    let beside = after_install(Mode::FreeSpace, false).join(" ");
    assert!(beside.contains("changes none of the boot files of the system that is on this disk"), "{beside}");
    assert!(beside.contains("as \"OTW\", after the ones that are there") && beside.contains("leave it in for one more start"), "{beside}");
    assert!(beside.contains("The other system keeps starting first"), "{beside}");
    // A firmware that takes no entry: the file, as before.
    assert!(beside.contains("\\EFI\\BOOT\\BOOTX64.EFI") && beside.contains("partition named \"OTW\""), "{beside}");
    let first = after_install(Mode::FreeSpace, true).join(" ");
    assert!(first.contains("first in it") && first.contains("The computer then starts OTW; the other system is started from the computer's boot menu"), "{first}");
    assert!(!first.contains("keeps starting first"));

    let steps = restart_steps(Mode::FreeSpace, false, true);
    assert!(steps[0].contains("with the USB disk left in") && steps[1].contains("take out the USB disk") && steps[1].contains("choose \"OTW\" in the computer's boot menu"), "{steps:?}");
    assert!(restart_steps(Mode::FreeSpace, true, true)[1].ends_with("The computer then starts OTW by itself."));
    // The stick could not be asked: the file once, then the new OTW
    // adds itself.
    let unasked = restart_steps(Mode::FreeSpace, false, false);
    assert!(unasked[0].contains("could not be left the request") && unasked[1].contains("\\EFI\\BOOT\\BOOTX64.EFI") && unasked[1].contains(", once."), "{unasked:?}");
}
