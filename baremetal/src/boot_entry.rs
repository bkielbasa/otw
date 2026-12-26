//! The firmware's boot entry for an installed OTW (#2274), the kernel's
//! side (what is written is decided by `otw_vm::install::boot_entry`).
//!
//! An install leaves a request on the boot partition it made and on the
//! one it was run from. Before ExitBootServices, with the firmware's file
//! access and its variable services and no heap ([`at_boot`]), the kernel
//! reads the request from the partition it was loaded from and, when the
//! firmware has a file system on the partition the request names (it is
//! in this computer), writes `Boot####` and `BootOrder`. Once the disks
//! are found ([`after_disks`]) the request is removed, whatever became of
//! it: it is carried out once, not at every start.
//!
//! This is the only place the kernel writes a firmware variable, and it
//! does so while the firmware still runs the machine.

use core::sync::atomic::{AtomicBool, Ordering};

use otw_vm::install::boot_entry::{self, Entry, Read, Request, Variables};

use crate::{log, uefi};

/// A request was read at this start: it is removed once the disks are up.
static SEEN: AtomicBool = AtomicBool::new(false);

/// The firmware's global variables, while its boot services run.
struct Firmware(*mut uefi::SystemTable);

impl Variables for Firmware {
    fn get(&mut self, name: &str, buffer: &mut [u8]) -> Read {
        // SAFETY: before ExitBootServices, with the system table the
        // firmware gave the kernel.
        match unsafe { uefi::global_variable(self.0, name, buffer) } {
            Ok(Some(length)) => Read::Found(length),
            Ok(None) => Read::Missing,
            Err(_) => Read::Failed,
        }
    }

    fn set(&mut self, name: &str, data: &[u8]) -> bool {
        // SAFETY: as in `get`.
        unsafe { uefi::set_global_variable(self.0, name, boot_entry::ATTRIBUTES, data) == uefi::SUCCESS }
    }
}

/// Before ExitBootServices: carry out a request for a boot entry left on
/// the partition the kernel was loaded from. Allocates nothing.
pub unsafe fn at_boot(image: uefi::Handle, system: *mut uefi::SystemTable) {
    // (A kernel on trial was started by the installed one, which looked.)
    if crate::update::on_trial() {
        return;
    }
    let mut text = [0u8; 512];
    let Some(length) = uefi::read_boot_file(image, system, boot_entry::REQUEST_UEFI, &mut text) else {
        return;
    };
    SEEN.store(true, Ordering::SeqCst);
    let Some(request) = Request::parse(&text[..length]) else {
        log!("OTW kernel: boot entry: the request on the boot partition is not understood: dropped");
        return;
    };
    if !uefi::partition_there(system, &request.partition) {
        log!("OTW kernel: boot entry: the firmware has no file system on the partition the request names (it is not in this computer): no entry made");
        return;
    }
    match boot_entry::register(&mut Firmware(system), &request) {
        Ok(done) => log!(
            "OTW kernel: boot entry: Boot{:04X} \"{}\" for {} on partition {} {}; BootOrder {} ({})",
            done.number,
            boot_entry::DESCRIPTION,
            request.path(),
            request.number,
            match done.entry {
                Entry::Made => "made",
                Entry::Rewritten => "written anew",
                Entry::Kept => "was there",
            },
            if done.order_changed { "written" } else { "left as it was" },
            if request.start_first { "OTW first" } else { "OTW not moved to the front" }
        ),
        Err(why) => log!("OTW kernel: boot entry: not made: {why:?}"),
    }
}

/// The disks are found: the request read at this start is removed from
/// the boot partition.
pub fn after_disks() {
    if !SEEN.swap(false, Ordering::SeqCst) {
        return;
    }
    match crate::vga::esp().map(|esp| esp.remove(boot_entry::REQUEST_FILE)) {
        Some(Ok(())) => {}
        Some(Err(why)) => log!("OTW kernel: boot entry: the request could not be removed from the boot partition: {why}"),
        None => log!("OTW kernel: boot entry: the boot partition was not found: the request stays"),
    }
}
