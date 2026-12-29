//! Which of the disks found is the one OTW was started from, and how long
//! the kernel's start waits for USB disks before it decides (#1180).
//!
//! NVMe and SATA disks are there at once. A USB stick is found by its
//! controller's task, after the ports (and hubs' ports) are reset and the
//! stick says it is ready: a second or a few after the kernel starts. A
//! kernel the firmware loaded from a USB disk waits for it; one loaded
//! from an internal disk does not wait at all.
//!
//! The firmware names the partition the kernel came from by its GPT GUID.
//! That is not enough alone: a stick written from the same image as the
//! internal disk carries the same GUIDs. The kind of the device in the
//! firmware's path (USB or not) decides between them.
//!
//! Pure: tested on the host (tests/baremetal_disk.rs).

/// A disk, as far as the choice goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// A USB disk (not NVMe or SATA).
    pub usb: bool,
    /// It has an EFI system partition with the GUID the firmware named.
    pub boot_partition: bool,
    /// It has a drive C: partition that can be read.
    pub drive_c: bool,
}

/// The disks (by index) to take the boot partition and drive C: from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub boot_partition: Option<usize>,
    pub drive_c: Option<usize>,
}

/// How long a kernel loaded from a USB disk waits for it (hubs, a slow
/// stick).
pub const USB_BOOT_MS: u64 = 20_000;
/// How long a kernel that does not know where it came from, and found no
/// drive C: on the internal disks, waits for a USB one.
pub const UNKNOWN_BOOT_MS: u64 = 5_000;
/// How long at most while a USB disk is there but not ready yet.
pub const STARTING_MS: u64 = 40_000;

/// Choose among `disks` (in the order found). `usb_boot`: whether the
/// firmware loaded the kernel from a USB device, if it said.
pub fn choose(usb_boot: Option<bool>, disks: &[Seen]) -> Choice {
    let of_kind = |disk: &Seen| usb_boot.is_none_or(|usb| disk.usb == usb);
    let boot_partition = disks.iter().position(|d| d.boot_partition && of_kind(d)).or_else(|| disks.iter().position(|d| d.boot_partition));
    // Drive C: from the disk the kernel came from; else from one of its
    // kind; else any.
    let drive_c = boot_partition
        .filter(|&i| disks[i].drive_c)
        .or_else(|| disks.iter().position(|d| d.drive_c && of_kind(d)))
        .or_else(|| disks.iter().position(|d| d.drive_c));
    Choice { boot_partition, drive_c }
}

/// Whether the running system may be on disk `index`: what an install
/// must never erase (#15). The chosen disks; and every other disk that
/// has the boot partition's GUID and is of the kind the firmware named.
/// Two sticks written from one image are alike to the kernel, and the
/// one it did not choose may be the one it was started from.
pub fn may_run_from(usb_boot: Option<bool>, disks: &[Seen], choice: Choice, index: usize) -> bool {
    let disk = &disks[index];
    choice.boot_partition == Some(index) || choice.drive_c == Some(index) || disk.boot_partition && usb_boot.is_none_or(|usb| disk.usb == usb)
}

/// Whether to wait longer for USB disks before choosing: `partition_known`
/// (the firmware named the boot partition), `controllers` USB controllers
/// are driven, `starting` USB disks are found but not ready, and
/// `waited_ms` have passed since the controllers were started.
pub fn wait_more(usb_boot: Option<bool>, partition_known: bool, disks: &[Seen], controllers: usize, starting: u32, waited_ms: u64) -> bool {
    if controllers == 0 || usb_boot == Some(false) {
        return false;
    }
    let found = match usb_boot {
        // The stick itself: its boot partition, or (the firmware did not
        // name one) its drive C:.
        Some(_) if partition_known => disks.iter().any(|d| d.usb && d.boot_partition),
        Some(_) => disks.iter().any(|d| d.usb && d.drive_c),
        // Anything to run from.
        None => disks.iter().any(|d| d.drive_c),
    };
    if found {
        return false;
    }
    let limit = if usb_boot == Some(true) { USB_BOOT_MS } else { UNKNOWN_BOOT_MS };
    waited_ms < limit || (starting > 0 && waited_ms < STARTING_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTERNAL: Seen = Seen { usb: false, boot_partition: false, drive_c: false };
    const STICK: Seen = Seen { usb: true, boot_partition: true, drive_c: true };

    #[test]
    fn one_disk_with_both_is_taken_whatever_the_firmware_said() {
        let nvme = Seen { boot_partition: true, drive_c: true, ..INTERNAL };
        for usb_boot in [None, Some(false), Some(true)] {
            assert_eq!(choose(usb_boot, &[nvme]), Choice { boot_partition: Some(0), drive_c: Some(0) });
        }
        assert_eq!(choose(Some(true), &[STICK]), Choice { boot_partition: Some(0), drive_c: Some(0) });
    }

    #[test]
    fn a_stick_written_from_the_same_image_as_the_internal_disk_is_told_apart_by_its_kind() {
        // The same partition GUIDs on both: both "have the boot partition".
        let nvme = Seen { boot_partition: true, drive_c: true, ..INTERNAL };
        let disks = [nvme, STICK];
        assert_eq!(choose(Some(true), &disks), Choice { boot_partition: Some(1), drive_c: Some(1) }, "started from the stick");
        assert_eq!(choose(Some(false), &disks), Choice { boot_partition: Some(0), drive_c: Some(0) }, "started from the internal disk");
        assert_eq!(choose(None, &disks), Choice { boot_partition: Some(0), drive_c: Some(0) }, "not said: the first found");
    }

    #[test]
    fn drive_c_comes_from_the_disk_the_kernel_came_from() {
        // An OTW installed on the internal disk (another image: its boot
        // partition is not the one named), and the stick.
        let other = Seen { drive_c: true, ..INTERNAL };
        assert_eq!(choose(Some(true), &[other, STICK]), Choice { boot_partition: Some(1), drive_c: Some(1) });
        // Even when the firmware did not say what kind of device it was.
        assert_eq!(choose(None, &[other, STICK]), Choice { boot_partition: Some(1), drive_c: Some(1) });
    }

    #[test]
    fn a_boot_disk_without_drive_c_takes_one_of_its_kind_then_any() {
        let kernel_only = Seen { usb: true, boot_partition: true, drive_c: false };
        let other_stick = Seen { usb: true, boot_partition: false, drive_c: true };
        let internal = Seen { drive_c: true, ..INTERNAL };
        assert_eq!(choose(Some(true), &[internal, kernel_only, other_stick]), Choice { boot_partition: Some(1), drive_c: Some(2) });
        assert_eq!(choose(Some(true), &[internal, kernel_only]), Choice { boot_partition: Some(1), drive_c: Some(0) });
        assert_eq!(choose(Some(true), &[kernel_only]), Choice { boot_partition: Some(0), drive_c: None });
    }

    #[test]
    fn the_boot_partition_on_a_disk_of_the_other_kind_is_better_than_none() {
        // The firmware said USB, but only the internal disk has it (after
        // the wait): taken.
        let nvme = Seen { boot_partition: true, drive_c: true, ..INTERNAL };
        assert_eq!(choose(Some(true), &[nvme]), Choice { boot_partition: Some(0), drive_c: Some(0) });
        assert_eq!(choose(None, &[]), Choice::default());
    }

    #[test]
    fn a_disk_otw_may_run_from_is_not_one_to_erase() {
        let may = |usb_boot, disks: &[Seen]| -> Vec<bool> {
            let choice = choose(usb_boot, disks);
            (0..disks.len()).map(|index| may_run_from(usb_boot, disks, choice, index)).collect()
        };
        let clone = Seen { boot_partition: true, drive_c: true, ..INTERNAL };
        let other = Seen { drive_c: true, ..INTERNAL };
        // Two sticks from one image: the first is chosen, either may be it.
        assert_eq!(may(Some(true), &[INTERNAL, STICK, STICK]), [false, true, true]);
        // An internal disk from the stick's image: the firmware said USB,
        // so it can be installed to; it did not say, so it cannot.
        assert_eq!(may(Some(true), &[clone, STICK]), [false, true]);
        assert_eq!(may(None, &[clone, STICK]), [true, true]);
        // Another OTW's disk is not the running one's.
        assert_eq!(may(Some(true), &[other, STICK]), [false, true]);
        // Drive C: from another disk than the boot partition: both.
        let kernel_only = Seen { usb: true, boot_partition: true, drive_c: false };
        assert_eq!(may(Some(true), &[other, kernel_only, INTERNAL]), [true, true, false]);
    }

    #[test]
    fn a_kernel_from_an_internal_disk_never_waits_for_usb() {
        assert!(!wait_more(Some(false), true, &[], 2, 1, 0));
        let nvme = Seen { boot_partition: true, drive_c: true, ..INTERNAL };
        assert!(!wait_more(Some(false), true, &[nvme], 2, 0, 0));
    }

    #[test]
    fn a_kernel_from_a_stick_waits_until_the_stick_is_there() {
        // An internal disk from the same image does not end the wait.
        let nvme = Seen { boot_partition: true, drive_c: true, ..INTERNAL };
        assert!(wait_more(Some(true), true, &[nvme], 1, 0, 0));
        assert!(wait_more(Some(true), true, &[nvme], 1, 0, USB_BOOT_MS - 1));
        assert!(!wait_more(Some(true), true, &[nvme, STICK], 1, 0, 300), "found: no longer");
        // Another stick (not the one started from) does not end it either.
        let other_stick = Seen { usb: true, boot_partition: false, drive_c: true };
        assert!(wait_more(Some(true), true, &[other_stick], 1, 0, 300));
        // The firmware named no partition (not GPT): a stick with drive C:.
        assert!(!wait_more(Some(true), false, &[other_stick], 1, 0, 300));
        assert!(wait_more(Some(true), false, &[nvme], 1, 0, 300));
    }

    #[test]
    fn the_wait_ends() {
        assert!(!wait_more(Some(true), true, &[], 1, 0, USB_BOOT_MS), "the stick never came");
        assert!(wait_more(Some(true), true, &[], 1, 1, USB_BOOT_MS), "one is there, not ready yet: longer");
        assert!(!wait_more(Some(true), true, &[], 1, 1, STARTING_MS), "but not for ever");
        assert!(!wait_more(Some(true), true, &[], 0, 0, 0), "no USB controller: nothing to wait for");
    }

    #[test]
    fn a_kernel_that_does_not_know_where_it_came_from_waits_only_without_a_drive_c() {
        let nvme = Seen { boot_partition: false, drive_c: true, ..INTERNAL };
        assert!(!wait_more(None, false, &[nvme], 1, 0, 0));
        assert!(wait_more(None, false, &[], 1, 0, 0));
        assert!(wait_more(None, false, &[INTERNAL], 1, 0, UNKNOWN_BOOT_MS - 1));
        assert!(!wait_more(None, false, &[INTERNAL], 1, 0, UNKNOWN_BOOT_MS));
        assert!(!wait_more(None, false, &[Seen { usb: true, boot_partition: false, drive_c: true }], 1, 0, 100));
    }
}
